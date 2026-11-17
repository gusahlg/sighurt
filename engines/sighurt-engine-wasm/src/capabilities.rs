//! Host capabilities and shared state for WebAssembly guests.
//!
//! This module defines [`HostState`] and the data structures the host and guest share
//! (console, canvas, timers, input, navigation, and more).
//! [`register_host_functions`] attaches the **`oxide`** Wasm import module to a Wasmtime
//! [`Linker`]: every host function that guest modules may call—`api_log`, `api_canvas_*`,
//! `api_storage_*`, `api_navigate`, audio APIs, etc.—is registered there under the
//! import module name `oxide`.
//!
//! Guest code imports these symbols from `oxide`; implementations run on the host and
//! read or mutate the [`HostState`] held in the Wasmtime store attached to the linker.
//!
//! Guests run inside the browser process, so everything a guest can make the host keep is
//! bounded, not only its linear memory: console lines, draw commands and their text, decoded
//! images, timers, hyperlinks, session storage and history entries. Data a host function reads
//! for the guest (a response, a file) goes into the guest's buffer a chunk at a time, once the
//! buffer is known to be inside guest memory ([`read_into_guest`]), so a guest can't make the
//! host hold more than a chunk of it. Network access follows [`crate::net`]'s policy. Native
//! file dialogs open only within [`USER_ACTIVATION`] of a click or key press in the page, one per
//! activation, and never for a worker.

use std::collections::HashMap;
use std::io::{self, Read};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use wasmtime::*;

use crate::engine::{Budget, Limits, Wait, WasmEngine, MAX_MODULE_DEPTH};
use crate::kv::KvStore;
use crate::navigation::{HistoryEntry, NavigationStack};
use crate::net::{DocNet, Net, NetBytes, NetPolicy, HTTP};
use crate::permissions::{PermissionKind, PermissionStatus, PERMISSION_PENDING};
use crate::url::{self as app_url, AppUrl};

/// All shared state between the WASM engine and a guest Wasm module (and dynamically loaded
/// children).
///
/// Most fields are behind [`Arc`] and [`Mutex`] so the same state can be shared across
/// threads and nested module loads. Host code sets fields like [`HostState::memory`] and
/// [`HostState::current_url`] before or during execution; guest imports mutate the rest
/// through the registered `oxide` functions.
#[derive(Clone, Default)]
pub struct HostState {
    /// Console lines for the browser, appended by [`HostState::log`].
    pub console: Arc<Mutex<Vec<ConsoleEntry>>>,
    /// Raster canvas: queued draw commands and decoded images for the current frame.
    pub canvas: Arc<Mutex<CanvasState>>,
    /// In-memory key/value session storage (string keys and values), similar to
    /// `sessionStorage`: it survives same-origin reloads but is cleared when the tab
    /// navigates to a different origin (see [`set_module_origin`]).
    pub storage: Arc<Mutex<HashMap<String, String>>>,
    /// Pending one-shot and interval timers; the host drains these and invokes `on_timer` on the guest.
    pub timers: Arc<Mutex<Vec<TimerEntry>>>,
    /// Pending one-shot animation frame requests. Drained every frame (before timers and
    /// `on_frame`) and fired via the existing `on_timer` export.
    pub animation_requests: Arc<Mutex<Vec<AnimationRequest>>>,
    /// Last id handed out by `api_set_timeout`, `api_set_interval` and
    /// `api_request_animation_frame`.
    pub timer_last_id: Arc<Mutex<u32>>,
    /// Per-origin grants for sensitive APIs (camera, microphone, geolocation, screen capture)
    /// plus the prompt currently awaiting a user decision (drawn by the engine over the page).
    pub permissions: crate::permissions::SharedPermissions,
    /// Manifest of the currently loaded app (`None` when the app ships without one).
    pub manifest: crate::manifest::SharedManifest,
    /// The guest’s linear memory, used to read/write pointers passed to host imports. Set
    /// before the module is instantiated, so it is always there when the guest calls in.
    pub memory: Option<Memory>,
    /// Engine and limits used by `api_load_module` and workers to run more modules.
    pub engine: Option<WasmEngine>,
    /// What the store's calls may spend, and whether the document is still wanted (see
    /// [`Budget`]).
    pub budget: Budget,
    /// Same-document history for `api_push_state`, `api_replace_state` and back/forward: the
    /// document's own entries, which start as its URL, or as the entries it had when the view
    /// traverses back to it. Other documents' entries are the view's.
    pub navigation: Arc<Mutex<NavigationStack>>,
    /// Hit-test regions registered by the guest for link clicks in the canvas area.
    pub hyperlinks: Arc<Mutex<Hyperlinks>>,
    /// Links resolved against the document URL (the first field), by guest URL. Guests
    /// register their links again every frame.
    pub resolved_urls: Arc<Mutex<(String, HashMap<String, String>)>>,
    /// Set by guest `api_navigate`; the engine asks the browser to open it.
    pub pending_navigation: Arc<Mutex<Option<String>>>,
    /// Downloads the guest asked for (`crate::download`); the engine asks the browser for them.
    pub downloads: Arc<Mutex<Vec<crate::download::Download>>>,
    /// The URL of the currently loaded module (set by the host before execution).
    pub current_url: Arc<Mutex<String>>,
    /// Stable origin of the currently loaded module (see [`crate::url::app_origin_of`]).
    ///
    /// Captured once per module load via [`set_module_origin`] and used to scope persistent
    /// KV storage and permissions. Unlike [`HostState::current_url`], this does not change
    /// when the guest calls `push_state` / `replace_state`.
    pub module_origin: Arc<Mutex<String>>,
    /// Input state polled by the guest each frame.
    pub input_state: Arc<Mutex<InputState>>,
    /// Audio playback (started on first use).
    pub audio: Arc<Mutex<Option<crate::audio::AudioEngine>>>,
    /// `Content-Type` of the last `api_audio_play_url` response.
    pub last_audio_url_content_type: Arc<Mutex<String>>,
    /// Video playback, decode, subtitles, and HLS variant metadata (FFmpeg).
    pub video: Arc<Mutex<crate::video::VideoPlaybackState>>,
    /// Camera, microphone, and screen capture (permission prompts + native APIs).
    pub media_capture: Arc<Mutex<crate::media_capture::MediaCaptureState>>,
    /// WebRTC peer connections, data channels, and signaling (started on first use).
    pub rtc: Arc<Mutex<Option<crate::rtc::RtcState>>>,
    /// WebSocket connections (started on first use).
    pub ws: Arc<Mutex<Option<crate::websocket::WsState>>>,
    /// MIDI input/output connections (started on first use).
    pub midi: Arc<Mutex<Option<crate::midi::MidiState>>>,
    /// Streaming / non-blocking fetch state (started on first `api_fetch_begin`).
    pub fetch: Arc<Mutex<Option<crate::fetch::FetchState>>>,
    /// Server-Sent Events streams (started on first `api_sse_open`).
    pub sse: Arc<Mutex<Option<crate::sse::SseState>>>,
    /// Native file and folder picker handles. Paths never cross the sandbox;
    /// guests only see opaque `u32` handles allocated here.
    pub file_picker: Arc<Mutex<crate::file_picker::FilePickerState>>,
    /// Event listeners, queued events, and built-in event detector state
    /// (resize, focus, online/offline, touch, gamepad, drag-drop).
    pub events: Arc<Mutex<crate::events::EventState>>,
    /// Whether the page has keyboard focus, as last reported by the browser. Consumed by the
    /// event system to fire `focus` / `blur` / `visibility_change`.
    pub focused: Arc<AtomicBool>,
    /// Content size and scroll offset of the page.
    pub scroll: Arc<Mutex<Scroll>>,
    /// Background workers spawned by this guest (started on the first `api_spawn_worker`).
    pub workers: Arc<Mutex<Option<crate::worker::WorkerState>>>,
    /// Outbound message queue, present **only** inside a worker's own state.
    /// `api_worker_post` pushes here; the parent drains it via `api_worker_recv`.
    pub worker_outbox: Option<Arc<Mutex<crate::worker::Mailbox>>>,
    /// Message currently being delivered to a worker's `on_message` export,
    /// read by `api_worker_message_read` during the callback.
    pub worker_current_msg: Arc<Mutex<Option<Vec<u8>>>>,
    /// Whether the page was told it has no GPU, which it is only once.
    pub gpu_warned: Arc<AtomicBool>,
    /// What this store's memories and tables may take (see [`Limits`]); counted only in the
    /// store's own copy.
    pub limits: Limits,
    /// The document's network policy and its budget of buffered bytes, shared with its workers
    /// and the modules it loads.
    pub net: Arc<DocNet>,
    /// How deep in `api_load_module` calls this store runs: 0 for a page or a worker.
    pub module_depth: u32,
    /// Modules the document has loaded with `api_load_module`, nested ones included.
    pub modules_loaded: Arc<AtomicUsize>,
    /// The page's last user activation (a click or key press in the view), which a file dialog
    /// needs. Page-level: it carries over to every document of the view.
    pub activation: Arc<UserActivation>,
    /// Set only for a document of one of Sighurt's own pages ([`crate::pages`]): which page, and
    /// what it asked for. The `sig` module is linked only when it is set. Never carried to a
    /// worker or a module the document loads.
    pub internal: Option<Arc<crate::pages::Internal>>,
}

impl HostState {
    /// Appends a line to the console the engine forwards to the browser.
    pub fn log(&self, level: ConsoleLevel, message: impl Into<String>) {
        console_log(&self.console, level, message.into());
    }

    /// What the document's guest may connect to.
    pub fn net_policy(&self) -> NetPolicy {
        self.net.policy()
    }

    /// The budget of bytes the document's connections may hold.
    pub fn net_bytes(&self) -> NetBytes {
        self.net
            .bytes(self.engine.as_ref().map(WasmEngine::net_bytes))
    }

    /// The runtime's shared network resources; `None` without an engine, or when they can't be
    /// started.
    pub fn shared_net(&self) -> Option<Arc<Net>> {
        self.engine.as_ref()?.net()
    }

    /// Whether this state is a worker's.
    pub fn is_worker(&self) -> bool {
        self.worker_outbox.is_some()
    }
}

/// How long after a click or key press in the page it may open a native dialog.
pub const USER_ACTIVATION: Duration = Duration::from_secs(5);

/// When the user last clicked or pressed a key in the page, until a dialog uses it.
#[derive(Debug, Default)]
pub struct UserActivation(Mutex<Option<Instant>>);

impl UserActivation {
    /// The user clicked or pressed a key in the page.
    pub fn activate(&self) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
    }

    /// Takes an activation of the last [`USER_ACTIVATION`], if there is one: each activation
    /// opens at most one dialog.
    pub fn consume(&self) -> bool {
        let mut last = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        last.take()
            .is_some_and(|at| at.elapsed() <= USER_ACTIVATION)
    }
}

/// Whether `state` may open a native file dialog now: not from a worker, and only within
/// [`USER_ACTIVATION`] of the user's click or key press, which it takes. Logs a refusal as `what`.
pub(crate) fn dialog_allowed(state: &HostState, what: &str) -> bool {
    let refusal = if state.is_worker() {
        "workers can't open dialogs"
    } else if !state.activation.consume() {
        "a dialog needs a click or key press in the page first"
    } else {
        return true;
    };
    state.log(ConsoleLevel::Error, format!("[{what}] Refused: {refusal}"));
    false
}

/// A single console log line: severity and message text.
#[derive(Clone, Debug)]
pub struct ConsoleEntry {
    pub level: ConsoleLevel,
    pub message: String,
}

/// Severity level for [`ConsoleEntry`] and [`console_log`].
#[derive(Clone, Copy, Debug)]
pub enum ConsoleLevel {
    Log,
    Warn,
    Error,
}

/// Most console lines kept between two frames; later ones are dropped.
pub const MAX_CONSOLE_LINES: usize = 1000;
/// Longest console line, draw-command text or other guest string the host keeps, in bytes.
pub const MAX_TEXT: usize = 16 * 1024;
/// Longest URL the host keeps from a guest, in bytes (Chrome's limit). Longer ones are refused,
/// since a shortened URL points somewhere else.
pub const MAX_URL: usize = 2 * 1024 * 1024;

/// Appends a line to a console, for code that holds the console but not the whole state.
pub fn console_log(console: &Mutex<Vec<ConsoleEntry>>, level: ConsoleLevel, message: String) {
    let mut console = console.lock().unwrap();
    if console.len() < MAX_CONSOLE_LINES {
        let message = clamp(message);
        console.push(ConsoleEntry { level, message });
    }
}

/// Longest font family name the host keeps; a longer one names no font and means the default.
pub const MAX_FAMILY: usize = 256;

/// `family`, or the default font's `""` if it is longer than [`MAX_FAMILY`].
pub fn clamp_family(family: String) -> String {
    if family.len() > MAX_FAMILY {
        String::new()
    } else {
        family
    }
}

/// Cuts `text` to at most [`MAX_TEXT`] bytes at a character boundary.
pub fn clamp(mut text: String) -> String {
    if text.len() > MAX_TEXT {
        text.truncate(text.floor_char_boundary(MAX_TEXT));
        text.shrink_to_fit();
    }
    text
}

/// The guest's content size and scroll offset, in canvas pixels.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scroll {
    pub content_width: u32,
    pub content_height: u32,
    pub x: f32,
    pub y: f32,
}

impl Scroll {
    /// Scrolls to `(x, y)`, kept within the content for a `viewport` of the given size.
    pub fn set(&mut self, x: f32, y: f32, (viewport_w, viewport_h): (u32, u32)) {
        let max_x = (self.content_width as f32 - viewport_w as f32).max(0.0);
        let max_y = (self.content_height as f32 - viewport_h as f32).max(0.0);
        self.x = x.clamp(0.0, max_x);
        self.y = y.clamp(0.0, max_y);
    }
}

/// `0xRR, 0xGG, 0xBB, 0xAA`.
pub type Rgba = [u8; 4];

/// A color from guest arguments, which pass each channel as a `u32`.
fn rgba(r: u32, g: u32, b: u32, a: u32) -> Rgba {
    [r as u8, g as u8, b as u8, a as u8]
}

/// Most images [`CanvasState`] keeps decoded per generation, and most bytes they may take with
/// the encoded images they came from; the oldest goes first.
const MAX_DECODED_IMAGES: usize = 32;
const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;
/// Most draw commands one frame may queue; later ones are dropped.
pub const MAX_COMMANDS: usize = 200_000;
/// Most bytes the queued draw commands of one frame may take, text and gradient stops included.
pub const MAX_CANVAS_BYTES: usize = 64 * 1024 * 1024;
/// Most images one frame may draw, and most bytes of pixels they may hold together.
pub const MAX_IMAGES: usize = 4096;
pub const MAX_IMAGE_BYTES: usize = 128 * 1024 * 1024;
/// Longest side of an image, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 8192;
/// Most stops a gradient keeps.
pub const MAX_GRADIENT_STOPS: usize = 256;

/// What the guest has drawn: the commands since the last clear and the images they use.
#[derive(Clone, Debug)]
pub struct CanvasState {
    /// Ordered draw operations accumulated since the last clear.
    pub commands: Vec<DrawCommand>,
    /// Canvas width in pixels.
    pub width: u32,
    /// Canvas height in pixels.
    pub height: u32,
    /// Images [`DrawCommand::Image`] refers to by index.
    pub images: Vec<Arc<DecodedImage>>,
    /// Bumped when the canvas is cleared so the host can detect a full redraw.
    pub generation: u64,
    /// A transform, clip or opacity command is in the list.
    transformed: bool,
    /// Bytes `commands` take, as counted against [`MAX_CANVAS_BYTES`].
    bytes: usize,
    /// Bytes of pixels `images` hold.
    image_bytes: usize,
    /// Commands dropped since the last clear because the canvas was full.
    dropped: usize,
    /// Images decoded from guest bytes (`api_canvas_image`) since the previous clear, with the
    /// bytes they came from. Guests pass the same encoded image every frame; this saves
    /// decoding it again.
    decoded: Vec<(Vec<u8>, Arc<DecodedImage>)>,
    /// Bytes of encoded and decoded images in `decoded`.
    decoded_bytes: usize,
    /// [`CanvasState::decoded`] of the generation before.
    decoded_before: Vec<(Vec<u8>, Arc<DecodedImage>)>,
    /// Commands or images changed since [`CanvasState::take_changed`] last looked.
    changed: bool,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            commands: Vec::new(),
            width: 800,
            height: 600,
            images: Vec::new(),
            generation: 0,
            transformed: false,
            bytes: 0,
            image_bytes: 0,
            dropped: 0,
            decoded: Vec::new(),
            decoded_bytes: 0,
            decoded_before: Vec::new(),
            changed: false,
        }
    }
}

impl CanvasState {
    /// Appends `command`, unless the frame already has [`MAX_COMMANDS`] or [`MAX_CANVAS_BYTES`]
    /// of them; returns whether it was kept. Text is cut to [`MAX_TEXT`] bytes.
    ///
    /// An opaque fill of the whole canvas hides everything drawn before it, which is then
    /// dropped: a guest that repaints its background every frame without clearing would
    /// otherwise grow the list, and the work of every frame, without bound.
    pub fn push(&mut self, mut command: DrawCommand) -> bool {
        if !self.transformed && command.covers(self.width, self.height) {
            self.clear();
        }
        if let DrawCommand::Text { text, .. } | DrawCommand::TextEx { text, .. } = &mut command {
            *text = clamp(std::mem::take(text));
        }
        if let DrawCommand::TextEx { family, .. } = &mut command {
            *family = clamp_family(std::mem::take(family));
        }
        let bytes = command.bytes();
        if self.commands.len() >= MAX_COMMANDS || self.bytes + bytes > MAX_CANVAS_BYTES {
            self.dropped += 1;
            return false;
        }
        self.bytes += bytes;
        self.changed = true;
        self.transformed |= matches!(
            command,
            DrawCommand::Transform { .. } | DrawCommand::Clip { .. } | DrawCommand::Opacity { .. }
        );
        self.commands.push(command);
        true
    }

    /// Drops everything drawn so far.
    pub fn clear(&mut self) {
        self.changed = true;
        self.commands.clear();
        self.images.clear();
        self.generation += 1;
        self.transformed = false;
        self.bytes = 0;
        self.image_bytes = 0;
        self.dropped = 0;
        self.decoded_before = std::mem::take(&mut self.decoded);
        self.decoded_bytes = 0;
    }

    /// Commands dropped since the last clear because the frame was full.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    /// Whether commands or images changed since the last call: a canvas that didn't needs no
    /// new display list at the same size.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Draws `image` into a rectangle, unless the frame already holds [`MAX_IMAGES`] images or
    /// [`MAX_IMAGE_BYTES`] of them; returns whether it was kept.
    pub fn push_image(&mut self, image: Arc<DecodedImage>, x: f32, y: f32, w: f32, h: f32) -> bool {
        let image_id = match self.images.iter().position(|i| Arc::ptr_eq(i, &image)) {
            Some(index) => index,
            None => {
                let bytes = image.pixels.len();
                if self.images.len() >= MAX_IMAGES || self.image_bytes + bytes > MAX_IMAGE_BYTES {
                    self.dropped += 1;
                    return false;
                }
                self.image_bytes += bytes;
                self.changed = true;
                self.images.push(image);
                self.images.len() - 1
            }
        };
        self.push(DrawCommand::Image {
            x,
            y,
            w,
            h,
            image_id,
        })
    }

    /// The image decoded from `bytes` in this run of frames, if any.
    fn cached(&self, bytes: &[u8]) -> Option<Arc<DecodedImage>> {
        self.decoded
            .iter()
            .chain(&self.decoded_before)
            .find(|(encoded, _)| encoded == bytes)
            .map(|(_, image)| image.clone())
    }

    /// Remembers that `bytes` decode to `image`, so the next frames that draw it don't decode
    /// it again.
    fn remember(&mut self, bytes: Vec<u8>, image: &Arc<DecodedImage>) {
        let size = bytes.len() + image.pixels.len();
        let known = self
            .decoded
            .iter()
            .any(|(_, known)| Arc::ptr_eq(known, image));
        if known || size > MAX_DECODED_BYTES {
            return;
        }
        // A guest that draws ever new images without clearing would otherwise keep them all.
        while self.decoded.len() >= MAX_DECODED_IMAGES
            || self.decoded_bytes + size > MAX_DECODED_BYTES
        {
            let (old, image) = self.decoded.remove(0);
            self.decoded_bytes -= old.len() + image.pixels.len();
        }
        self.decoded_bytes += size;
        self.decoded.push((bytes, image.clone()));
    }
}

/// An image decoded to RGBA8 pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    /// Raw RGBA bytes, row-major, `width * height * 4` of them.
    pub pixels: Vec<u8>,
}

impl DecodedImage {
    /// Decodes an image file, refusing images of more than 4096 × 4096 pixels, or with a side
    /// over [`MAX_IMAGE_SIDE`], before decoding them.
    fn decode(bytes: &[u8]) -> Result<Self, String> {
        use image::ImageDecoder;
        const MAX_IMAGE_PIXELS: u32 = 4096 * 4096;
        let decoder = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| format!("Failed to decode: {e}"))?
            .into_decoder()
            .map_err(|e| format!("Failed to decode: {e}"))?;
        let (width, height) = decoder.dimensions();
        if width.saturating_mul(height) > MAX_IMAGE_PIXELS
            || width > MAX_IMAGE_SIDE
            || height > MAX_IMAGE_SIDE
        {
            return Err(format!(
                "Rejected: {width}x{height} exceeds maximum of {MAX_IMAGE_PIXELS} pixels"
            ));
        }
        let rgba = image::DynamicImage::from_decoder(decoder)
            .map_err(|e| format!("Failed to decode: {e}"))?
            .into_rgba8();
        Ok(Self {
            width: rgba.width(),
            height: rgba.height(),
            pixels: rgba.into_raw(),
        })
    }
}

/// A single color stop inside a gradient.
#[derive(Clone, Debug, PartialEq)]
pub struct GradientStop {
    /// Position along the gradient axis, 0.0 to 1.0.
    pub offset: f32,
    pub color: Rgba,
}

/// One canvas drawing operation produced by guest `api_canvas_*` imports.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawCommand {
    /// Fills the entire canvas (see `api_canvas_clear`).
    Clear { color: Rgba },
    /// Axis-aligned filled rectangle.
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Rgba,
    },
    /// Filled circle centered at `(cx, cy)`.
    Circle {
        cx: f32,
        cy: f32,
        radius: f32,
        color: Rgba,
    },
    /// One line of text in the default font: the top of its `size * 1.2` line box is at `y`,
    /// its left edge at `x`.
    Text {
        x: f32,
        y: f32,
        size: f32,
        color: Rgba,
        text: String,
    },
    /// Line from `(x1, y1)` to `(x2, y2)`, `thickness` pixels wide.
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        color: Rgba,
        thickness: f32,
    },
    /// Image `image_id` of [`CanvasState::images`] scaled into the rectangle.
    Image {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        image_id: usize,
    },
    /// Filled rounded rectangle with uniform corner radius.
    RoundedRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: Rgba,
    },
    /// Circular arc stroke from `start_angle` to `end_angle` (radians, CW from +X axis).
    Arc {
        cx: f32,
        cy: f32,
        radius: f32,
        start_angle: f32,
        end_angle: f32,
        color: Rgba,
        thickness: f32,
    },
    /// Cubic Bézier curve stroke from `(x1,y1)` to `(x2,y2)` with two control points.
    Bezier {
        x1: f32,
        y1: f32,
        cp1x: f32,
        cp1y: f32,
        cp2x: f32,
        cp2y: f32,
        x2: f32,
        y2: f32,
        color: Rgba,
        thickness: f32,
    },
    /// Gradient fill over an axis-aligned rectangle.
    Gradient {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        /// 0 = linear, 1 = radial.
        kind: u8,
        /// Gradient axis start (linear) or center (radial), in canvas coordinates.
        ax: f32,
        ay: f32,
        /// Gradient axis end (linear); `by` is the radius of a radial gradient.
        bx: f32,
        by: f32,
        stops: Vec<GradientStop>,
    },
    /// Push the current transform/clip/opacity state onto the stack.
    Save,
    /// Pop and restore the most recently saved state.
    Restore,
    /// Apply a 2D affine transform to subsequent draw commands (column-major: `[a,b,c,d,tx,ty]`).
    Transform {
        a: f32,
        b: f32,
        c: f32,
        d: f32,
        tx: f32,
        ty: f32,
    },
    /// Intersect the current clip with an axis-aligned rectangle.
    Clip { x: f32, y: f32, w: f32, h: f32 },
    /// Set layer opacity for subsequent draw commands (0.0 transparent – 1.0 opaque).
    Opacity { alpha: f32 },
    /// Text with explicit family, weight, style, and alignment. `y` is the top of the line box as
    /// for [`DrawCommand::Text`]; `x` is its left edge, centre or right edge depending on `align`.
    TextEx {
        x: f32,
        y: f32,
        size: f32,
        color: Rgba,
        /// CSS-style family name (e.g. `"Helvetica"`); empty means the system UI font.
        family: String,
        /// Weight in the CSS range `100..=900`.
        weight: u16,
        /// `0` = normal, `1` = italic, `2` = oblique.
        style: u8,
        /// `0` = left (x is left edge), `1` = centre (x is centre), `2` = right (x is right edge).
        align: u8,
        text: String,
    },
}

impl DrawCommand {
    /// Whether this paints every pixel of a `width` × `height` canvas opaquely (without a
    /// transform, clip or opacity in effect).
    fn covers(&self, width: u32, height: u32) -> bool {
        let covers_rect = |x: f32, y: f32, w: f32, h: f32| {
            x <= 0.0 && y <= 0.0 && x + w >= width as f32 && y + h >= height as f32
        };
        match self {
            Self::Rect { x, y, w, h, color } => color[3] == 255 && covers_rect(*x, *y, *w, *h),
            Self::Gradient {
                x, y, w, h, stops, ..
            } => {
                !stops.is_empty()
                    && stops.iter().all(|s| s.color[3] == 255)
                    && covers_rect(*x, *y, *w, *h)
            }
            _ => false,
        }
    }

    /// The bytes the command takes, its text and stops included.
    fn bytes(&self) -> usize {
        let heap = match self {
            Self::Text { text, .. } => text.len(),
            Self::TextEx { family, text, .. } => family.len() + text.len(),
            Self::Gradient { stops, .. } => stops.len() * size_of::<GradientStop>(),
            _ => 0,
        };
        size_of::<Self>() + heap
    }
}

/// A scheduled timer: either a one-shot `setTimeout` or repeating `setInterval`.
#[derive(Clone, Debug)]
pub struct TimerEntry {
    /// Host-assigned id returned by `api_set_timeout` / `api_set_interval` for `api_clear_timer`.
    pub id: u32,
    /// Absolute time when this entry should fire next.
    pub fire_at: Instant,
    /// `None` for a one-shot timer; `Some(duration)` for an interval (rescheduled after each fire).
    pub interval: Option<Duration>,
    /// Guest-defined id passed to the exported `on_timer` callback when this timer fires.
    pub callback_id: u32,
}

/// Most timers and most animation frame requests a guest may have pending at once.
pub const MAX_TIMERS: usize = 4096;
/// Most bytes of keys and values session storage keeps.
pub const MAX_STORAGE_BYTES: usize = 10 * 1024 * 1024;
/// Most hyperlinks a guest may register before it clears them, and most bytes of URLs they may
/// hold together.
pub const MAX_HYPERLINKS: usize = 4096;
pub const MAX_HYPERLINK_BYTES: usize = 4 * 1024 * 1024;
/// Largest state a guest may attach to a history entry, in bytes.
pub const MAX_HISTORY_STATE: usize = 1024 * 1024;

/// Takes the first timer that was due at `now` and returns its callback id. An interval timer
/// stays and is rescheduled one interval from the present, so it fires at most once per step.
pub fn next_due_timer(timers: &Mutex<Vec<TimerEntry>>, now: Instant) -> Option<u32> {
    let mut timers = timers.lock().unwrap();
    let index = timers.iter().position(|timer| timer.fire_at <= now)?;
    let callback_id = timers[index].callback_id;
    match timers[index].interval {
        Some(interval) => {
            timers[index].fire_at = Instant::now().max(now + Duration::from_nanos(1)) + interval
        }
        None => {
            timers.remove(index);
        }
    }
    Some(callback_id)
}

/// One-shot animation frame request. Queued by `api_request_animation_frame` and fired through
/// the guest's `on_timer` export at the next frame.
#[derive(Clone, Debug)]
pub struct AnimationRequest {
    /// Host-assigned id (for `cancel_animation_frame`).
    pub id: u32,
    /// Guest-defined id passed to `on_timer(callback_id)` when the frame fires.
    pub callback_id: u32,
}

/// Takes the oldest pending animation frame request and returns its callback id.
pub fn next_animation_frame(requests: &Mutex<Vec<AnimationRequest>>) -> Option<u32> {
    let mut requests = requests.lock().unwrap();
    (!requests.is_empty()).then(|| requests.remove(0).callback_id)
}

/// A clickable axis-aligned rectangle on the canvas that navigates to a URL.
///
/// Populated by `api_register_hyperlink` and cleared with `api_clear_hyperlinks`, in canvas
/// coordinates.
#[derive(Clone, Debug)]
pub struct Hyperlink {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Target URL, resolved against the page URL when registered.
    pub url: String,
}

/// The links a guest registered, within [`MAX_HYPERLINKS`] and [`MAX_HYPERLINK_BYTES`].
#[derive(Debug, Default)]
pub struct Hyperlinks {
    links: Vec<Hyperlink>,
    bytes: usize,
}

impl Hyperlinks {
    /// Adds `link`, unless there is no room for it; returns whether it was added.
    pub fn add(&mut self, link: Hyperlink) -> bool {
        let bytes = self.bytes + link.url.len();
        if self.links.len() >= MAX_HYPERLINKS || bytes > MAX_HYPERLINK_BYTES {
            return false;
        }
        self.bytes = bytes;
        self.links.push(link);
        true
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The URL of the topmost link at (`x`, `y`) in canvas pixels.
    pub fn at(&self, x: f32, y: f32) -> Option<&str> {
        self.links
            .iter()
            .rev()
            .find(|link| x >= link.x && y >= link.y && x <= link.x + link.w && y <= link.y + link.h)
            .map(|link| link.url.as_str())
    }
}

/// Per-frame input snapshot for guest polling via `api_mouse_*`, `api_key_*`, etc.
#[derive(Clone, Debug, Default)]
pub struct InputState {
    /// Pointer position in canvas coordinates.
    pub mouse_x: f32,
    pub mouse_y: f32,
    /// Mouse buttons currently held: index 0 = primary, 1 = secondary, 2 = middle.
    pub mouse_buttons_down: [bool; 3],
    /// Mouse buttons released this frame (same indexing as `mouse_buttons_down`).
    pub mouse_buttons_clicked: [bool; 3],
    /// Key codes currently held (polled by `api_key_down`).
    pub keys_down: Vec<u32>,
    /// Key codes that registered a press this frame (`api_key_pressed`).
    pub keys_pressed: Vec<u32>,
    /// Text typed this frame (`api_text_input`).
    pub text: String,
    pub modifiers_shift: bool,
    pub modifiers_ctrl: bool,
    pub modifiers_alt: bool,
    /// Scroll delta for this frame, positive up / left.
    pub scroll_x: f32,
    pub scroll_y: f32,
}

/// Captures the stable origin for a newly loaded module from its URL.
///
/// Called by the runtime once per load, before `start_app`. When the new origin differs from
/// the previous one, per-origin tab state is dropped: session storage is cleared (like
/// `sessionStorage` across origins in a shared tab) and live media-capture streams are
/// stopped so the new origin can't read camera frames or microphone samples opened under a
/// grant given to the previous origin.
pub fn set_module_origin(state: &HostState, url: &str) {
    let new_origin = crate::url::app_origin_of(url);
    let mut origin = state.module_origin.lock().unwrap();
    if *origin != new_origin {
        state.storage.lock().unwrap().clear();
        state.media_capture.lock().unwrap().reset();
        *origin = new_origin;
    }
}

// ── Helpers for host functions ──────────────────────────────────────────────

/// `len` bytes of guest memory at `ptr`, or `None` when that is outside the memory.
pub(crate) fn guest_bytes(caller: &Caller<'_, HostState>, ptr: u32, len: u32) -> Option<Vec<u8>> {
    let memory = caller.data().memory.expect("memory not set");
    let start = ptr as usize;
    let bytes = memory
        .data(caller)
        .get(start..start.checked_add(len as usize)?)?;
    Some(bytes.to_vec())
}

/// A UTF-8 string in guest memory, or `None` when it is outside the memory or not UTF-8.
pub(crate) fn guest_str(caller: &Caller<'_, HostState>, ptr: u32, len: u32) -> Option<String> {
    String::from_utf8(guest_bytes(caller, ptr, len)?).ok()
}

/// Like [`guest_str`], but reads at most `max` bytes of it, cut at a character boundary, so a
/// guest can't make the host copy more than it keeps.
pub(crate) fn guest_str_prefix(
    caller: &Caller<'_, HostState>,
    ptr: u32,
    len: u32,
    max: usize,
) -> Option<String> {
    let memory = caller.data().memory.expect("memory not set");
    let end = (ptr as usize).checked_add(len as usize)?;
    if end > memory.data_size(caller) {
        return None;
    }
    let bytes = guest_bytes(caller, ptr, len.min(max as u32))?;
    match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        // Cut inside a character: keep what comes before it.
        Err(e) if len as usize > max && e.utf8_error().error_len().is_none() => {
            let valid = e.utf8_error().valid_up_to();
            let mut bytes = e.into_bytes();
            bytes.truncate(valid);
            String::from_utf8(bytes).ok()
        }
        Err(_) => None,
    }
}

/// Copies `bytes` into guest memory at `ptr`. False when that is outside the memory.
pub(crate) fn write_guest(caller: &mut Caller<'_, HostState>, ptr: u32, bytes: &[u8]) -> bool {
    let memory = caller.data().memory.expect("memory not set");
    let start = ptr as usize;
    let Some(end) = start.checked_add(bytes.len()) else {
        return false;
    };
    match memory.data_mut(caller).get_mut(start..end) {
        Some(dest) => {
            dest.copy_from_slice(bytes);
            true
        }
        None => false,
    }
}

/// Copies as much of `bytes` as fits in a `cap`-byte guest buffer at `ptr`. Returns the number
/// of bytes written, or `None` when the buffer is outside guest memory.
pub(crate) fn write_prefix(
    caller: &mut Caller<'_, HostState>,
    ptr: u32,
    cap: u32,
    bytes: &[u8],
) -> Option<u32> {
    let len = bytes.len().min(cap as usize);
    write_guest(caller, ptr, &bytes[..len]).then_some(len as u32)
}

/// Whether the `len` bytes at `ptr` are inside guest memory.
pub(crate) fn guest_range(caller: &Caller<'_, HostState>, ptr: u32, len: u32) -> bool {
    let memory = caller.data().memory.expect("memory not set");
    (ptr as usize)
        .checked_add(len as usize)
        .is_some_and(|end| end <= memory.data_size(caller))
}

/// Bytes a host function reads at a time when it streams data into guest memory.
pub const IO_CHUNK: usize = 64 * 1024;

/// Reads from `reader` into the `cap`-byte guest buffer at `ptr`, [`IO_CHUNK`] at a time, until
/// the buffer is full or `reader` ends; returns the bytes written. Check the buffer with
/// [`guest_range`] first: the host holds a chunk at a time, never the guest's whole `cap`.
pub(crate) fn read_into_guest(
    caller: &mut Caller<'_, HostState>,
    ptr: u32,
    cap: u32,
    reader: &mut impl Read,
) -> io::Result<u32> {
    let mut chunk = vec![0; IO_CHUNK.min(cap as usize)];
    let mut written = 0;
    while written < cap {
        let want = ((cap - written) as usize).min(chunk.len());
        let n = match reader.read(&mut chunk[..want]) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if !write_guest(caller, ptr + written, &chunk[..n]) {
            return Err(io::Error::other("the buffer is outside guest memory"));
        }
        written += n as u32;
    }
    Ok(written)
}

/// Runs `f` on a subsystem that is started on first use, if it has been.
pub(crate) fn with<T, R>(slot: &Mutex<Option<T>>, f: impl FnOnce(&mut T) -> R) -> Option<R> {
    slot.lock().unwrap().as_mut().map(f)
}

/// Runs `f` on a subsystem that is started on first use, starting it with `start` if needed.
/// `None` when it cannot be started.
pub(crate) fn with_started<T, R>(
    slot: &Mutex<Option<T>>,
    start: impl FnOnce() -> Option<T>,
    f: impl FnOnce(&mut T) -> R,
) -> Option<R> {
    let mut slot = slot.lock().unwrap();
    if slot.is_none() {
        *slot = start();
    }
    slot.as_mut().map(f)
}

/// Checks the per-origin grant for `kind`.
///
/// Returns `None` when granted, or the code the host API should return: `-1` when the user
/// blocked it (or the app's manifest doesn't declare the permission),
/// [`PERMISSION_PENDING`] while the in-browser prompt is awaiting a decision.
pub(crate) fn permission_gate(state: &HostState, kind: PermissionKind) -> Option<i32> {
    if !crate::manifest::manifest_allows(&state.manifest, kind) {
        state.log(
            ConsoleLevel::Warn,
            format!(
                "[PERMISSIONS] '{}' is not declared in the app manifest — denied",
                kind.name()
            ),
        );
        return Some(-1);
    }
    let origin = state.module_origin.lock().unwrap().clone();
    match crate::permissions::check_or_request(&state.permissions, &origin, kind) {
        PermissionStatus::Granted => None,
        PermissionStatus::Denied => Some(-1),
        PermissionStatus::Pending => Some(PERMISSION_PENDING),
    }
}

/// How long a blocking request of a guest (`api_fetch`, a module, a sound) may take.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// A response body, its `Content-Type`, and the address it came from.
pub(crate) type Fetched = (Vec<u8>, Option<String>, Option<IpAddr>);

/// A blocking HTTP GET of `url` under `policy`, with [`REQUEST_TIMEOUT`]. A body of more than
/// `max` bytes is an error.
pub(crate) fn http_get(
    url: &str,
    accept: &str,
    max: u64,
    policy: &NetPolicy,
) -> Result<Fetched, String> {
    let url = policy.check(url, HTTP)?;
    let mut request = crate::net::blocking_client(policy)?
        .get(url)
        .header("Accept", accept)
        .timeout(REQUEST_TIMEOUT);
    if let Some(origin) = policy.origin() {
        request = request.header("Origin", origin);
    }
    let response = request.send().map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let served_from = response.remote_addr().map(|addr| addr.ip());
    let too_large = || format!("response larger than {max} bytes");
    if response.content_length().is_some_and(|len| len > max) {
        return Err(too_large());
    }
    // Content-Length can be absent or wrong: read at most one byte past the limit.
    let mut body = Vec::new();
    response
        .take(max.saturating_add(1))
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    if body.len() as u64 > max {
        return Err(too_large());
    }
    Ok((body, content_type, served_from))
}

/// Resolves `raw` against the document URL, or returns it as is when either doesn't parse.
fn resolve_url(state: &HostState, raw: &str) -> String {
    let base = state.current_url.lock().unwrap();
    let mut cache = state.resolved_urls.lock().unwrap();
    let (cached_base, urls) = &mut *cache;
    if *cached_base != *base {
        cached_base.clone_from(&base);
        urls.clear();
    }
    if let Some(url) = urls.get(raw) {
        return url.clone();
    }
    let url = AppUrl::parse(&base)
        .and_then(|base| base.join(raw))
        .map_or_else(|_| raw.to_string(), |url| url.as_str().to_string());
    // A guest can make up any number of URLs, of any length; only remember a page's worth.
    if may_cache_url(urls.len(), raw, &url) {
        urls.insert(raw.to_string(), url.clone());
    }
    url
}

/// Whether `resolve_url` may remember `raw` and its resolution `url`, given `cached` entries:
/// both are kept, so both are bounded (a resolution can be as long as the page's URL).
fn may_cache_url(cached: usize, raw: &str, url: &str) -> bool {
    cached < 1024 && raw.len() <= 1024 && url.len() <= 4096
}

/// The guest handle after `last`: handles count up from 1 and skip 0, which guests read as
/// failure.
pub(crate) fn next_handle(last: &mut u32) -> u32 {
    *last = last.wrapping_add(1).max(1);
    *last
}

/// The id for a new timer or animation frame request.
fn next_timer_id(state: &HostState) -> u32 {
    next_handle(&mut state.timer_last_id.lock().unwrap())
}

/// Queues `command` on the canvas. The first command a full frame drops is reported on the
/// console.
fn draw(caller: &Caller<'_, HostState>, command: DrawCommand) {
    let mut canvas = caller.data().canvas.lock().unwrap();
    let kept = canvas.push(command);
    warn_if_full(caller, canvas, kept);
}

/// Reports on the console when `kept` says the first command of a full frame was dropped.
fn warn_if_full(
    caller: &Caller<'_, HostState>,
    canvas: std::sync::MutexGuard<'_, CanvasState>,
    kept: bool,
) {
    if !kept && canvas.dropped() == 1 {
        drop(canvas);
        caller.data().log(
            ConsoleLevel::Warn,
            format!(
                "[CANVAS] Frame full ({MAX_COMMANDS} commands, {MAX_CANVAS_BYTES} bytes or \
                 {MAX_IMAGES} images): later draw commands are dropped"
            ),
        );
    }
}

/// Clamp a guest-supplied font weight to the CSS `100..=900` range. A value of
/// `0` means "use the default" and maps to `400` (normal).
fn clamp_weight(weight: u32) -> u16 {
    if weight == 0 {
        400
    } else {
        weight.clamp(100, 900) as u16
    }
}

fn getrandom(buf: &mut [u8]) {
    ::getrandom::getrandom(buf).expect("OS random number generator unavailable");
}

/// Packs two 32-bit values into the `u64` results of `api_*_position`-style imports.
pub(crate) fn pack(hi: u32, lo: u32) -> u64 {
    (u64::from(hi) << 32) | u64::from(lo)
}

/// Register every `oxide` import on `linker` so guest modules can link against them.
///
/// Each closure reads the [`HostState`] of the calling store: guest pointers are resolved
/// through [`HostState::memory`], and shared handles (`Arc<Mutex<…>>`) are updated in place.
/// Children loaded with `api_load_module` and workers get the same imports.
pub fn register_host_functions(linker: &mut Linker<HostState>) -> Result<()> {
    // ── Console ──────────────────────────────────────────────────────
    for (name, level) in [
        ("api_log", ConsoleLevel::Log),
        ("api_warn", ConsoleLevel::Warn),
        ("api_error", ConsoleLevel::Error),
    ] {
        linker.func_wrap(
            "oxide",
            name,
            move |caller: Caller<'_, HostState>, ptr: u32, len: u32| {
                let msg = guest_str(&caller, ptr, len).unwrap_or_default();
                caller.data().log(level, msg);
            },
        )?;
    }

    // ── Geolocation ──────────────────────────────────────────────────
    linker.func_wrap(
        "oxide",
        "api_get_location",
        // Returns bytes written (>= 0), `-1` when blocked (by the user or an undeclared
        // manifest permission), or `PERMISSION_PENDING` while the prompt awaits a decision.
        |mut caller: Caller<'_, HostState>, out_ptr: u32, out_cap: u32| -> i32 {
            if let Some(code) = permission_gate(caller.data(), PermissionKind::Geolocation) {
                return code;
            }
            let location = "37.7749,-122.4194"; // mock: San Francisco
            write_prefix(&mut caller, out_ptr, out_cap, location.as_bytes()).unwrap_or(0) as i32
        },
    )?;

    // ── File Picker ──────────────────────────────────────────────────
    // Returns the name's and the data's lengths packed, the data cut to `data_cap`; 0 when the
    // user cancelled, a buffer is outside guest memory, or no dialog may open (see
    // `dialog_allowed`).
    linker.func_wrap(
        "oxide",
        "api_upload_file",
        |mut caller: Caller<'_, HostState>,
         name_ptr: u32,
         name_cap: u32,
         data_ptr: u32,
         data_cap: u32|
         -> u64 {
            if !guest_range(&caller, name_ptr, name_cap)
                || !guest_range(&caller, data_ptr, data_cap)
            {
                return 0;
            }
            if !dialog_allowed(caller.data(), "UPLOAD") {
                return 0;
            }
            let picked = caller.data().budget.wait(Wait::User, || {
                rfd::FileDialog::new()
                    .set_title("Sighurt: Select a file to upload")
                    .pick_file()
            });
            let Some(path) = picked.flatten() else {
                return 0;
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let name_len = write_prefix(&mut caller, name_ptr, name_cap, name.as_bytes());
            let data_len = std::fs::File::open(&path)
                .and_then(|mut file| read_into_guest(&mut caller, data_ptr, data_cap, &mut file));
            pack(name_len.unwrap_or(0), data_len.unwrap_or(0))
        },
    )?;

    // ── Canvas Drawing ───────────────────────────────────────────────
    linker.func_wrap(
        "oxide",
        "api_canvas_clear",
        |caller: Caller<'_, HostState>, r: u32, g: u32, b: u32, a: u32| {
            let mut canvas = caller.data().canvas.lock().unwrap();
            canvas.clear();
            canvas.push(DrawCommand::Clear {
                color: rgba(r, g, b, a),
            });
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_rect",
        |caller: Caller<'_, HostState>,
         x: f32,
         y: f32,
         w: f32,
         h: f32,
         r: u32,
         g: u32,
         b: u32,
         a: u32| {
            let color = rgba(r, g, b, a);
            draw(&caller, DrawCommand::Rect { x, y, w, h, color });
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_circle",
        |caller: Caller<'_, HostState>,
         cx: f32,
         cy: f32,
         radius: f32,
         r: u32,
         g: u32,
         b: u32,
         a: u32| {
            let color = rgba(r, g, b, a);
            draw(
                &caller,
                DrawCommand::Circle {
                    cx,
                    cy,
                    radius,
                    color,
                },
            );
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_text",
        |caller: Caller<'_, HostState>,
         x: f32,
         y: f32,
         size: f32,
         r: u32,
         g: u32,
         b: u32,
         a: u32,
         txt_ptr: u32,
         txt_len: u32| {
            let text = guest_str(&caller, txt_ptr, txt_len).unwrap_or_default();
            let color = rgba(r, g, b, a);
            draw(
                &caller,
                DrawCommand::Text {
                    x,
                    y,
                    size,
                    color,
                    text,
                },
            );
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_text_ex",
        |caller: Caller<'_, HostState>,
         x: f32,
         y: f32,
         size: f32,
         r: u32,
         g: u32,
         b: u32,
         a: u32,
         fam_ptr: u32,
         fam_len: u32,
         weight: u32,
         style: u32,
         align: u32,
         txt_ptr: u32,
         txt_len: u32| {
            let family = guest_str(&caller, fam_ptr, fam_len).unwrap_or_default();
            let text = guest_str(&caller, txt_ptr, txt_len).unwrap_or_default();
            draw(
                &caller,
                DrawCommand::TextEx {
                    x,
                    y,
                    size,
                    color: rgba(r, g, b, a),
                    family,
                    weight: clamp_weight(weight),
                    style: style.min(2) as u8,
                    align: align.min(2) as u8,
                    text,
                },
            );
        },
    )?;

    // Synchronous text measurement. Writes 3 × f32 (width, ascent, descent) in
    // pixels to `out_ptr` and returns 1 on success; returns 0 if the out buffer
    // is invalid.
    linker.func_wrap(
        "oxide",
        "api_canvas_measure_text",
        |mut caller: Caller<'_, HostState>,
         size: f32,
         fam_ptr: u32,
         fam_len: u32,
         weight: u32,
         style: u32,
         txt_ptr: u32,
         txt_len: u32,
         out_ptr: u32|
         -> u32 {
            // Measured as it would be drawn: text cut to `MAX_TEXT`, and an overlong family
            // name (no font has one) meaning the default font.
            let family = guest_str_prefix(&caller, fam_ptr, fam_len, MAX_FAMILY + 1);
            let family = family.map(clamp_family).unwrap_or_default();
            let text = guest_str_prefix(&caller, txt_ptr, txt_len, MAX_TEXT);
            let text = text.unwrap_or_default();
            let metrics =
                crate::text::measure(&text, size, &family, clamp_weight(weight), style != 0);
            let mut buf = [0u8; 12];
            for (out, value) in buf.as_chunks_mut::<4>().0.iter_mut().zip(metrics) {
                *out = value.to_le_bytes();
            }
            u32::from(write_guest(&mut caller, out_ptr, &buf))
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_line",
        |caller: Caller<'_, HostState>,
         x1: f32,
         y1: f32,
         x2: f32,
         y2: f32,
         r: u32,
         g: u32,
         b: u32,
         a: u32,
         thickness: f32| {
            let color = rgba(r, g, b, a);
            draw(
                &caller,
                DrawCommand::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                    thickness,
                },
            );
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_dimensions",
        |caller: Caller<'_, HostState>| -> u64 {
            let canvas = caller.data().canvas.lock().unwrap();
            pack(canvas.width, canvas.height)
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_set_content_size",
        |caller: Caller<'_, HostState>, w: u32, h: u32| {
            let mut scroll = caller.data().scroll.lock().unwrap();
            scroll.content_width = w;
            scroll.content_height = h;
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_get_scroll_position",
        |caller: Caller<'_, HostState>| -> u64 {
            let scroll = caller.data().scroll.lock().unwrap();
            pack(scroll.x.to_bits(), scroll.y.to_bits())
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_set_scroll_position",
        |caller: Caller<'_, HostState>, x: f32, y: f32| {
            let viewport = {
                let canvas = caller.data().canvas.lock().unwrap();
                (canvas.width, canvas.height)
            };
            caller.data().scroll.lock().unwrap().set(x, y, viewport);
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_rounded_rect",
        |caller: Caller<'_, HostState>,
         x: f32,
         y: f32,
         w: f32,
         h: f32,
         radius: f32,
         r: u32,
         g: u32,
         b: u32,
         a: u32| {
            let color = rgba(r, g, b, a);
            draw(
                &caller,
                DrawCommand::RoundedRect {
                    x,
                    y,
                    w,
                    h,
                    radius,
                    color,
                },
            );
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_arc",
        |caller: Caller<'_, HostState>,
         cx: f32,
         cy: f32,
         radius: f32,
         start_angle: f32,
         end_angle: f32,
         r: u32,
         g: u32,
         b: u32,
         a: u32,
         thickness: f32| {
            let color = rgba(r, g, b, a);
            draw(
                &caller,
                DrawCommand::Arc {
                    cx,
                    cy,
                    radius,
                    start_angle,
                    end_angle,
                    color,
                    thickness,
                },
            );
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_bezier",
        |caller: Caller<'_, HostState>,
         x1: f32,
         y1: f32,
         cp1x: f32,
         cp1y: f32,
         cp2x: f32,
         cp2y: f32,
         x2: f32,
         y2: f32,
         r: u32,
         g: u32,
         b: u32,
         a: u32,
         thickness: f32| {
            let color = rgba(r, g, b, a);
            draw(
                &caller,
                DrawCommand::Bezier {
                    x1,
                    y1,
                    cp1x,
                    cp1y,
                    cp2x,
                    cp2y,
                    x2,
                    y2,
                    color,
                    thickness,
                },
            );
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_canvas_gradient",
        |caller: Caller<'_, HostState>,
         x: f32,
         y: f32,
         w: f32,
         h: f32,
         kind: u32,
         ax: f32,
         ay: f32,
         bx: f32,
         by: f32,
         stops_ptr: u32,
         stops_len: u32| {
            let bytes = guest_bytes(&caller, stops_ptr, stops_len).unwrap_or_default();
            // Each stop is 8 bytes: f32 offset + u8 r + u8 g + u8 b + u8 a (packed).
            let stops = bytes
                .as_chunks::<8>()
                .0
                .iter()
                .take(MAX_GRADIENT_STOPS)
                .map(|s| GradientStop {
                    offset: f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                    color: [s[4], s[5], s[6], s[7]],
                })
                .collect();
            draw(
                &caller,
                DrawCommand::Gradient {
                    x,
                    y,
                    w,
                    h,
                    kind: kind as u8,
                    ax,
                    ay,
                    bx,
                    by,
                    stops,
                },
            );
        },
    )?;

    // ── Canvas State (transform / clip / opacity) ──────────────────────
    linker.func_wrap(
        "oxide",
        "api_canvas_save",
        |caller: Caller<'_, HostState>| draw(&caller, DrawCommand::Save),
    )?;
    linker.func_wrap(
        "oxide",
        "api_canvas_restore",
        |caller: Caller<'_, HostState>| draw(&caller, DrawCommand::Restore),
    )?;
    linker.func_wrap(
        "oxide",
        "api_canvas_transform",
        |caller: Caller<'_, HostState>, a: f32, b: f32, c: f32, d: f32, tx: f32, ty: f32| {
            draw(&caller, DrawCommand::Transform { a, b, c, d, tx, ty })
        },
    )?;
    linker.func_wrap(
        "oxide",
        "api_canvas_clip",
        |caller: Caller<'_, HostState>, x: f32, y: f32, w: f32, h: f32| {
            draw(&caller, DrawCommand::Clip { x, y, w, h })
        },
    )?;
    linker.func_wrap(
        "oxide",
        "api_canvas_opacity",
        |caller: Caller<'_, HostState>, alpha: f32| draw(&caller, DrawCommand::Opacity { alpha }),
    )?;

    // ── Canvas Image ─────────────────────────────────────────────────
    linker.func_wrap(
        "oxide",
        "api_canvas_image",
        |caller: Caller<'_, HostState>,
         x: f32,
         y: f32,
         w: f32,
         h: f32,
         data_ptr: u32,
         data_len: u32| {
            let raw = guest_bytes(&caller, data_ptr, data_len).unwrap_or_default();
            let cached = caller.data().canvas.lock().unwrap().cached(&raw);
            // Decoding takes a while; the canvas stays unlocked meanwhile.
            let image = match cached {
                Some(image) => Ok(image),
                None => DecodedImage::decode(&raw).map(Arc::new),
            };
            match image {
                Ok(image) => {
                    let mut canvas = caller.data().canvas.lock().unwrap();
                    let kept = canvas.push_image(image.clone(), x, y, w, h);
                    if kept {
                        canvas.remember(raw, &image);
                    }
                    warn_if_full(&caller, canvas, kept);
                }
                Err(e) => caller
                    .data()
                    .log(ConsoleLevel::Error, format!("[IMAGE] {e}")),
            }
        },
    )?;

    // ── Local Storage ────────────────────────────────────────────────
    linker.func_wrap(
        "oxide",
        "api_storage_set",
        |caller: Caller<'_, HostState>, key_ptr: u32, key_len: u32, val_ptr: u32, val_len: u32| {
            let key = guest_str(&caller, key_ptr, key_len).unwrap_or_default();
            let val = guest_str(&caller, val_ptr, val_len).unwrap_or_default();
            let mut storage = caller.data().storage.lock().unwrap();
            let others: usize = storage
                .iter()
                .filter(|(k, _)| **k != key)
                .map(|(k, v)| k.len() + v.len())
                .sum();
            if others + key.len() + val.len() > MAX_STORAGE_BYTES {
                drop(storage);
                caller.data().log(
                    ConsoleLevel::Error,
                    format!("[STORAGE] Session storage is full ({MAX_STORAGE_BYTES} bytes)"),
                );
                return;
            }
            storage.insert(key, val);
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_storage_get",
        |mut caller: Caller<'_, HostState>,
         key_ptr: u32,
         key_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> u32 {
            let key = guest_str(&caller, key_ptr, key_len).unwrap_or_default();
            let val = caller.data().storage.lock().unwrap().get(&key).cloned();
            let val = val.unwrap_or_default();
            write_prefix(&mut caller, out_ptr, out_cap, val.as_bytes()).unwrap_or(0)
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_storage_remove",
        |caller: Caller<'_, HostState>, key_ptr: u32, key_len: u32| {
            let key = guest_str(&caller, key_ptr, key_len).unwrap_or_default();
            caller.data().storage.lock().unwrap().remove(&key);
        },
    )?;

    // ── Clipboard ────────────────────────────────────────────────────
    // Nothing grants clipboard access to a page, so both directions are refused.
    linker.func_wrap(
        "oxide",
        "api_clipboard_write",
        |caller: Caller<'_, HostState>, _ptr: u32, _len: u32| {
            caller.data().log(
                ConsoleLevel::Warn,
                "[CLIPBOARD] Write blocked — clipboard access not permitted",
            );
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_clipboard_read",
        |caller: Caller<'_, HostState>, _out_ptr: u32, _out_cap: u32| -> u32 {
            caller.data().log(
                ConsoleLevel::Warn,
                "[CLIPBOARD] Read blocked — clipboard access not permitted",
            );
            0
        },
    )?;

    // ── Time and timers ──────────────────────────────────────────────
    // Timers fire via the guest-exported `on_timer(callback_id)` function,
    // which the host calls from the frame loop for each expired timer.
    linker.func_wrap("oxide", "api_time_now_ms", || -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    })?;

    for (name, repeat) in [("api_set_timeout", false), ("api_set_interval", true)] {
        linker.func_wrap(
            "oxide",
            name,
            // Returns the timer's id, or 0 when the guest already has `MAX_TIMERS` timers.
            move |caller: Caller<'_, HostState>, callback_id: u32, delay_ms: u32| -> u32 {
                let mut timers = caller.data().timers.lock().unwrap();
                if timers.len() >= MAX_TIMERS {
                    return 0;
                }
                let id = next_timer_id(caller.data());
                let delay = Duration::from_millis(u64::from(delay_ms));
                timers.push(TimerEntry {
                    id,
                    fire_at: Instant::now() + delay,
                    interval: repeat.then_some(delay),
                    callback_id,
                });
                id
            },
        )?;
    }

    linker.func_wrap(
        "oxide",
        "api_clear_timer",
        |caller: Caller<'_, HostState>, timer_id: u32| {
            let mut timers = caller.data().timers.lock().unwrap();
            timers.retain(|t| t.id != timer_id);
        },
    )?;

    // One-shot per request (call again from inside `on_timer` to continue). Returns 0 when the
    // guest already has `MAX_TIMERS` requests pending.
    linker.func_wrap(
        "oxide",
        "api_request_animation_frame",
        |caller: Caller<'_, HostState>, callback_id: u32| -> u32 {
            let mut requests = caller.data().animation_requests.lock().unwrap();
            if requests.len() >= MAX_TIMERS {
                return 0;
            }
            let id = next_timer_id(caller.data());
            requests.push(AnimationRequest { id, callback_id });
            id
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_cancel_animation_frame",
        |caller: Caller<'_, HostState>, request_id: u32| {
            let mut requests = caller.data().animation_requests.lock().unwrap();
            requests.retain(|r| r.id != request_id);
        },
    )?;

    // ── Random ───────────────────────────────────────────────────────
    linker.func_wrap("oxide", "api_random", || -> u64 {
        let mut buf = [0u8; 8];
        getrandom(&mut buf);
        u64::from_le_bytes(buf)
    })?;

    // ── Notification (writes to console as a "notification") ─────────
    linker.func_wrap(
        "oxide",
        "api_notify",
        |caller: Caller<'_, HostState>,
         title_ptr: u32,
         title_len: u32,
         body_ptr: u32,
         body_len: u32| {
            let title = guest_str(&caller, title_ptr, title_len).unwrap_or_default();
            let body = guest_str(&caller, body_ptr, body_len).unwrap_or_default();
            let message = format!("[NOTIFICATION] {title}: {body}");
            caller.data().log(ConsoleLevel::Log, message);
        },
    )?;

    // ── HTTP Fetch ───────────────────────────────────────────────────
    // Blocks the guest until the response is in, for at most 30 s; `api_fetch_begin` streams
    // instead. Only as much of the body as fits the guest's buffer is read, straight into it.
    // Returns `status << 32 | length`, or -1 when the URL or method is refused, the buffer is
    // outside guest memory or the request failed.
    linker.func_wrap(
        "oxide",
        "api_fetch",
        |mut caller: Caller<'_, HostState>,
         method_ptr: u32,
         method_len: u32,
         url_ptr: u32,
         url_len: u32,
         ct_ptr: u32,
         ct_len: u32,
         body_ptr: u32,
         body_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> i64 {
            let method = guest_str(&caller, method_ptr, method_len).unwrap_or_default();
            let url = guest_str(&caller, url_ptr, url_len).unwrap_or_default();
            let content_type = guest_str(&caller, ct_ptr, ct_len).unwrap_or_default();
            let body = guest_bytes(&caller, body_ptr, body_len).unwrap_or_default();
            caller
                .data()
                .log(ConsoleLevel::Log, format!("[FETCH] {method} {url}"));
            if !guest_range(&caller, out_ptr, out_cap) {
                return -1;
            }
            let policy = caller.data().net_policy();
            let request = policy.check(&url, HTTP).and_then(|url| {
                let method = request_method(&method)?;
                let client = crate::net::blocking_client(&policy)?;
                let mut request = client.request(method, url).timeout(REQUEST_TIMEOUT);
                if let Some(origin) = policy.origin() {
                    request = request.header("Origin", origin);
                }
                if !content_type.is_empty() {
                    request = request.header("Content-Type", &content_type);
                }
                if !body.is_empty() {
                    request = request.body(body);
                }
                Ok(request)
            });
            let budget = caller.data().budget.clone();
            let result = request.map_err(anyhow::Error::msg).and_then(|request| {
                let result = budget.wait(Wait::Host, || {
                    let mut response = request.send()?;
                    let status = response.status().as_u16();
                    let len = read_into_guest(&mut caller, out_ptr, out_cap, &mut response)?;
                    Ok::<_, anyhow::Error>((status, len))
                });
                result.unwrap_or_else(|| Err(anyhow::anyhow!("cancelled")))
            });
            match result {
                Ok((status, len)) => (i64::from(status) << 32) | i64::from(len),
                Err(e) => {
                    let message = format!("[FETCH ERROR] {e}");
                    caller.data().log(ConsoleLevel::Error, message);
                    -1
                }
            }
        },
    )?;

    // ── Dynamic Module Loading ───────────────────────────────────────
    // Fetches another .wasm module and runs its `start_app` against the same canvas,
    // console, and storage — like a <script> tag loading code into the same page. At most
    // `MAX_MODULE_DEPTH` deep and `MAX_MODULE_LOADS` per document; -1 past either.
    linker.func_wrap(
        "oxide",
        "api_load_module",
        |caller: Caller<'_, HostState>, url_ptr: u32, url_len: u32| -> i32 {
            let url = guest_str(&caller, url_ptr, url_len).unwrap_or_default();
            let state = caller.data();
            let Some(engine) = state.engine.clone() else {
                return -1;
            };
            if state.module_depth >= MAX_MODULE_DEPTH {
                let message = format!("[LOAD ERROR] Modules nest at most {MAX_MODULE_DEPTH} deep");
                state.log(ConsoleLevel::Error, message);
                return -1;
            }
            let loads = state.modules_loaded.fetch_add(1, Ordering::AcqRel);
            if loads >= MAX_MODULE_LOADS {
                let message =
                    format!("[LOAD ERROR] A document loads at most {MAX_MODULE_LOADS} modules");
                state.log(ConsoleLevel::Error, message);
                return -1;
            }
            state.log(ConsoleLevel::Log, format!("[LOAD] Fetching module: {url}"));
            let Some((code, message)) = load_module(&engine, state, &url) else {
                return -1;
            };
            let level = if code == 0 {
                ConsoleLevel::Log
            } else {
                ConsoleLevel::Error
            };
            state.log(level, message);
            code
        },
    )?;

    // ── Hashing and randomness ───────────────────────────────────────
    linker.func_wrap(
        "oxide",
        "api_hash_sha256",
        |mut caller: Caller<'_, HostState>, data_ptr: u32, data_len: u32, out_ptr: u32| -> u32 {
            use sha2::{Digest, Sha256};
            let data = guest_bytes(&caller, data_ptr, data_len).unwrap_or_default();
            let hash = Sha256::digest(&data);
            write_guest(&mut caller, out_ptr, &hash);
            hash.len() as u32
        },
    )?;

    // Writes the 64-byte SHA-512 digest to out_ptr. Returns 64.
    linker.func_wrap(
        "oxide",
        "api_hash_sha512",
        |mut caller: Caller<'_, HostState>, data_ptr: u32, data_len: u32, out_ptr: u32| -> u32 {
            use sha2::{Digest, Sha512};
            let data = guest_bytes(&caller, data_ptr, data_len).unwrap_or_default();
            let hash = Sha512::digest(&data);
            write_guest(&mut caller, out_ptr, &hash);
            hash.len() as u32
        },
    )?;

    // Writes the 32-byte HMAC-SHA256 tag to out_ptr. Returns 32.
    linker.func_wrap(
        "oxide",
        "api_hmac_sha256",
        |mut caller: Caller<'_, HostState>,
         key_ptr: u32,
         key_len: u32,
         data_ptr: u32,
         data_len: u32,
         out_ptr: u32|
         -> u32 {
            use hmac::{Hmac, Mac};
            let key = guest_bytes(&caller, key_ptr, key_len).unwrap_or_default();
            let data = guest_bytes(&caller, data_ptr, data_len).unwrap_or_default();
            let mut mac = Hmac::<sha2::Sha256>::new_from_slice(&key)
                .expect("HMAC accepts keys of any length");
            mac.update(&data);
            let tag = mac.finalize().into_bytes();
            write_guest(&mut caller, out_ptr, &tag);
            tag.len() as u32
        },
    )?;

    // Fills `len` bytes (capped at 64 KiB per call) with OS-grade randomness.
    // Returns the number of bytes written.
    linker.func_wrap(
        "oxide",
        "api_random_bytes",
        |mut caller: Caller<'_, HostState>, out_ptr: u32, len: u32| -> u32 {
            const MAX_RANDOM_BYTES: u32 = 64 * 1024;
            let mut buf = vec![0u8; len.min(MAX_RANDOM_BYTES) as usize];
            getrandom(&mut buf);
            write_prefix(&mut caller, out_ptr, len, &buf).unwrap_or(0)
        },
    )?;

    // Writes a random RFC 4122 version-4 UUID as a 36-char lowercase
    // hyphenated string. Returns bytes written (36, or 0 if out_cap < 36).
    linker.func_wrap(
        "oxide",
        "api_uuid_v4",
        |mut caller: Caller<'_, HostState>, out_ptr: u32, out_cap: u32| -> u32 {
            let mut bytes = [0u8; 16];
            getrandom(&mut bytes);
            bytes[6] = (bytes[6] & 0x0F) | 0x40; // version 4
            bytes[8] = (bytes[8] & 0x3F) | 0x80; // RFC 4122 variant
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            let uuid = [
                &hex[..8],
                &hex[8..12],
                &hex[12..16],
                &hex[16..20],
                &hex[20..],
            ]
            .join("-");
            if out_cap < 36 || !write_guest(&mut caller, out_ptr, uuid.as_bytes()) {
                return 0;
            }
            36
        },
    )?;

    // ── Base64 Encoding / Decoding ───────────────────────────────────
    linker.func_wrap(
        "oxide",
        "api_base64_encode",
        |mut caller: Caller<'_, HostState>,
         data_ptr: u32,
         data_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> u32 {
            use base64::Engine;
            let data = guest_bytes(&caller, data_ptr, data_len).unwrap_or_default();
            let encoded = base64::engine::general_purpose::STANDARD.encode(&data);
            write_prefix(&mut caller, out_ptr, out_cap, encoded.as_bytes()).unwrap_or(0)
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_base64_decode",
        |mut caller: Caller<'_, HostState>,
         data_ptr: u32,
         data_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> u32 {
            use base64::Engine;
            let encoded = guest_str(&caller, data_ptr, data_len).unwrap_or_default();
            match base64::engine::general_purpose::STANDARD.decode(&encoded) {
                Ok(decoded) => write_prefix(&mut caller, out_ptr, out_cap, &decoded).unwrap_or(0),
                Err(_) => 0,
            }
        },
    )?;

    // ── Persistent Key-Value Store ───────────────────────────────────
    // Files under the host's data directory, one directory per origin (see `crate::kv`).
    // The guest never sees them.
    linker.func_wrap(
        "oxide",
        "api_kv_store_set",
        |caller: Caller<'_, HostState>,
         key_ptr: u32,
         key_len: u32,
         val_ptr: u32,
         val_len: u32|
         -> i32 {
            let key = guest_str(&caller, key_ptr, key_len).unwrap_or_default();
            let val = guest_bytes(&caller, val_ptr, val_len).unwrap_or_default();
            match kv_store(caller.data()).and_then(|kv| kv.set(&key, &val)) {
                Ok(()) => 0,
                Err(e) => {
                    let message = format!("[KV] set failed: {e}");
                    caller.data().log(ConsoleLevel::Error, message);
                    -1
                }
            }
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_kv_store_get",
        |mut caller: Caller<'_, HostState>,
         key_ptr: u32,
         key_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> i32 {
            let key = guest_str(&caller, key_ptr, key_len).unwrap_or_default();
            match kv_store(caller.data()).and_then(|kv| kv.get(&key)) {
                Ok(Some(val)) => {
                    write_prefix(&mut caller, out_ptr, out_cap, &val).unwrap_or(0) as i32
                }
                Ok(None) => -1,
                Err(e) => {
                    let message = format!("[KV] get failed: {e}");
                    caller.data().log(ConsoleLevel::Error, message);
                    -2
                }
            }
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_kv_store_delete",
        |caller: Caller<'_, HostState>, key_ptr: u32, key_len: u32| -> i32 {
            let key = guest_str(&caller, key_ptr, key_len).unwrap_or_default();
            match kv_store(caller.data()).and_then(|kv| kv.delete(&key)) {
                Ok(()) => 0,
                Err(e) => {
                    let message = format!("[KV] delete failed: {e}");
                    caller.data().log(ConsoleLevel::Error, message);
                    -1
                }
            }
        },
    )?;

    // ── Navigation ──────────────────────────────────────────────────
    linker.func_wrap(
        "oxide",
        "api_navigate",
        |caller: Caller<'_, HostState>, url_ptr: u32, url_len: u32| -> i32 {
            let raw_url = guest_str(&caller, url_ptr, url_len).unwrap_or_default();
            let state = caller.data();
            let resolved = resolve_url(state, &raw_url);
            if resolved.len() > MAX_URL || AppUrl::parse(&resolved).is_err() {
                state.log(
                    ConsoleLevel::Error,
                    format!("[NAV] invalid URL: {resolved}"),
                );
                return -1;
            }
            state.log(ConsoleLevel::Log, format!("[NAV] navigate → {resolved}"));
            *state.pending_navigation.lock().unwrap() = Some(resolved);
            0
        },
    )?;

    // `push_state` and `replace_state` take (state, title, url); the title is not used. State
    // over `MAX_HISTORY_STATE` bytes, or a URL over `MAX_URL`, is refused.
    for (name, replace) in [("api_push_state", false), ("api_replace_state", true)] {
        linker.func_wrap(
            "oxide",
            name,
            move |caller: Caller<'_, HostState>,
                  state_ptr: u32,
                  state_len: u32,
                  _title_ptr: u32,
                  _title_len: u32,
                  url_ptr: u32,
                  url_len: u32| {
                let data = guest_bytes(&caller, state_ptr, state_len).unwrap_or_default();
                let url = guest_str(&caller, url_ptr, url_len).unwrap_or_default();
                let state = caller.data();
                let url = if url.is_empty() {
                    state.current_url.lock().unwrap().clone()
                } else {
                    resolve_url(state, &url)
                };
                if data.len() > MAX_HISTORY_STATE || url.len() > MAX_URL {
                    state.log(
                        ConsoleLevel::Error,
                        format!("[NAV] {name}: state or URL too long"),
                    );
                    return;
                }
                // The address bar shows these URLs: another origin's would be a lie.
                if app_url::app_origin_of(&url) != *state.module_origin.lock().unwrap() {
                    state.log(
                        ConsoleLevel::Error,
                        format!("[NAV] {name}: {url} is not of this app's origin"),
                    );
                    return;
                }
                let entry = HistoryEntry::new(&url).with_state(data);
                let mut navigation = state.navigation.lock().unwrap();
                if replace {
                    navigation.replace_current(entry);
                } else {
                    navigation.push(entry);
                }
                *state.current_url.lock().unwrap() = url;
            },
        )?;
    }

    linker.func_wrap(
        "oxide",
        "api_get_url",
        |mut caller: Caller<'_, HostState>, out_ptr: u32, out_cap: u32| -> u32 {
            let url = caller.data().current_url.lock().unwrap().clone();
            write_prefix(&mut caller, out_ptr, out_cap, url.as_bytes()).unwrap_or(0)
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_get_state",
        |mut caller: Caller<'_, HostState>, out_ptr: u32, out_cap: u32| -> i32 {
            let state = {
                let nav = caller.data().navigation.lock().unwrap();
                nav.current()
                    .filter(|entry| !entry.state.is_empty())
                    .map(|entry| entry.state.clone())
            };
            match state {
                Some(state) => {
                    write_prefix(&mut caller, out_ptr, out_cap, &state).unwrap_or(0) as i32
                }
                None => -1,
            }
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_history_length",
        |caller: Caller<'_, HostState>| -> u32 {
            caller.data().navigation.lock().unwrap().len() as u32
        },
    )?;

    // Every entry in `navigation` belongs to the current document (other documents' entries
    // are the view's), so moving through it is a same-document traversal: no module reload.
    for (name, forward) in [("api_history_back", false), ("api_history_forward", true)] {
        linker.func_wrap("oxide", name, move |caller: Caller<'_, HostState>| -> i32 {
            i32::from(traverse(caller.data(), forward))
        })?;
    }

    // ── Hyperlinks ──────────────────────────────────────────────────
    linker.func_wrap(
        "oxide",
        "api_register_hyperlink",
        |caller: Caller<'_, HostState>,
         x: f32,
         y: f32,
         w: f32,
         h: f32,
         url_ptr: u32,
         url_len: u32|
         -> i32 {
            let raw_url = guest_str(&caller, url_ptr, url_len).unwrap_or_default();
            let url = resolve_url(caller.data(), &raw_url);
            let mut links = caller.data().hyperlinks.lock().unwrap();
            if url.len() > MAX_URL || !links.add(Hyperlink { x, y, w, h, url }) {
                return -1;
            }
            0
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_clear_hyperlinks",
        |caller: Caller<'_, HostState>| {
            caller.data().hyperlinks.lock().unwrap().clear();
        },
    )?;

    // ── URL Utilities ───────────────────────────────────────────────
    linker.func_wrap(
        "oxide",
        "api_url_resolve",
        |mut caller: Caller<'_, HostState>,
         base_ptr: u32,
         base_len: u32,
         rel_ptr: u32,
         rel_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> i32 {
            let base = guest_str(&caller, base_ptr, base_len).unwrap_or_default();
            let rel = guest_str(&caller, rel_ptr, rel_len).unwrap_or_default();
            let Ok(base) = AppUrl::parse(&base) else {
                return -1;
            };
            let Ok(resolved) = base.join(&rel) else {
                return -2;
            };
            let resolved = resolved.as_str().as_bytes();
            write_prefix(&mut caller, out_ptr, out_cap, resolved).unwrap_or(0) as i32
        },
    )?;

    for (name, convert) in [
        (
            "api_url_encode",
            app_url::percent_encode as fn(&str) -> String,
        ),
        ("api_url_decode", app_url::percent_decode),
    ] {
        linker.func_wrap(
            "oxide",
            name,
            move |mut caller: Caller<'_, HostState>,
                  input_ptr: u32,
                  input_len: u32,
                  out_ptr: u32,
                  out_cap: u32|
                  -> u32 {
                let input = guest_str(&caller, input_ptr, input_len).unwrap_or_default();
                let output = convert(&input);
                write_prefix(&mut caller, out_ptr, out_cap, output.as_bytes()).unwrap_or(0)
            },
        )?;
    }

    // ── Input Polling ────────────────────────────────────────────────
    fn input<R>(caller: &Caller<'_, HostState>, f: impl FnOnce(&InputState) -> R) -> R {
        f(&caller.data().input_state.lock().unwrap())
    }

    linker.func_wrap(
        "oxide",
        "api_mouse_position",
        |caller: Caller<'_, HostState>| -> u64 {
            input(&caller, |i| pack(i.mouse_x.to_bits(), i.mouse_y.to_bits()))
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_mouse_button_down",
        |caller: Caller<'_, HostState>, button: u32| -> u32 {
            input(&caller, |i| {
                u32::from(i.mouse_buttons_down.get(button as usize) == Some(&true))
            })
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_mouse_button_clicked",
        |caller: Caller<'_, HostState>, button: u32| -> u32 {
            input(&caller, |i| {
                u32::from(i.mouse_buttons_clicked.get(button as usize) == Some(&true))
            })
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_key_down",
        |caller: Caller<'_, HostState>, key: u32| -> u32 {
            input(&caller, |i| u32::from(i.keys_down.contains(&key)))
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_key_pressed",
        |caller: Caller<'_, HostState>, key: u32| -> u32 {
            input(&caller, |i| u32::from(i.keys_pressed.contains(&key)))
        },
    )?;

    // Writes the UTF-8 text typed since the previous frame, cut at a character boundary if it
    // does not fit in `out_cap`. Returns bytes written.
    linker.func_wrap(
        "oxide",
        "api_text_input",
        |mut caller: Caller<'_, HostState>, out_ptr: u32, out_cap: u32| -> u32 {
            let text = input(&caller, |i| i.text.clone());
            let len = text.floor_char_boundary(out_cap as usize);
            write_prefix(&mut caller, out_ptr, len as u32, text.as_bytes()).unwrap_or(0)
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_scroll_delta",
        |caller: Caller<'_, HostState>| -> u64 {
            input(&caller, |i| {
                pack(i.scroll_x.to_bits(), i.scroll_y.to_bits())
            })
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_modifiers",
        |caller: Caller<'_, HostState>| -> u32 {
            input(&caller, |i| {
                u32::from(i.modifiers_shift)
                    | (u32::from(i.modifiers_ctrl) << 1)
                    | (u32::from(i.modifiers_alt) << 2)
            })
        },
    )?;

    // ── GPU ──────────────────────────────────────────────────────────
    // The Wasm engine has no GPU: nothing a guest renders or computes there could be shown or read
    // back. Every call answers the way it does on a machine without a GPU adapter, which
    // guests already handle.
    linker.func_wrap(
        "oxide",
        "api_gpu_create_buffer",
        |caller: Caller<'_, HostState>, _: u32, _: u32, _: u32| -> u32 {
            let state = caller.data();
            if !state.gpu_warned.swap(true, Ordering::Relaxed) {
                state.log(ConsoleLevel::Error, "[GPU] No suitable GPU adapter found");
            }
            0
        },
    )?;
    linker.func_wrap("oxide", "api_gpu_create_texture", |_: u32, _: u32| 0u32)?;
    linker.func_wrap("oxide", "api_gpu_create_shader", |_: u32, _: u32| 0u32)?;
    linker.func_wrap(
        "oxide",
        "api_gpu_create_render_pipeline",
        |_: u32, _: u32, _: u32, _: u32, _: u32| 0u32,
    )?;
    linker.func_wrap(
        "oxide",
        "api_gpu_create_compute_pipeline",
        |_: u32, _: u32, _: u32| 0u32,
    )?;
    linker.func_wrap(
        "oxide",
        "api_gpu_write_buffer",
        |_: u32, _: u32, _: u32, _: u32, _: u32| 0u32,
    )?;
    linker.func_wrap("oxide", "api_gpu_draw", |_: u32, _: u32, _: u32, _: u32| {
        0u32
    })?;
    linker.func_wrap(
        "oxide",
        "api_gpu_dispatch_compute",
        |_: u32, _: u32, _: u32, _: u32| 0u32,
    )?;
    linker.func_wrap("oxide", "api_gpu_destroy_buffer", |_: u32| 0u32)?;
    linker.func_wrap("oxide", "api_gpu_destroy_texture", |_: u32| 0u32)?;

    crate::audio::register_audio_functions(linker)?;
    crate::video::register_video_functions(linker)?;
    crate::media_capture::register_media_capture_functions(linker)?;
    crate::rtc::register_rtc_functions(linker)?;
    crate::websocket::register_ws_functions(linker)?;
    crate::midi::register_midi_functions(linker)?;
    crate::fetch::register_fetch_functions(linker)?;
    crate::sse::register_sse_functions(linker)?;
    crate::events::register_event_functions(linker)?;
    crate::file_picker::register_file_picker_functions(linker)?;
    crate::worker::register_worker_functions(linker)?;
    crate::compression::register_compression_functions(linker)?;
    crate::system::register_system_functions(linker)?;
    crate::download::register_download_functions(linker)?;
    Ok(())
}

/// The persistent store of the guest's origin, under the runtime's key-value root.
fn kv_store(state: &HostState) -> std::io::Result<KvStore> {
    let engine = state.engine.as_ref().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::Unsupported, "no key-value store")
    })?;
    Ok(KvStore::new(
        engine.kv(),
        &state.module_origin.lock().unwrap(),
    ))
}

/// The method of a guest's request: any HTTP method but those browsers forbid (`CONNECT`,
/// `TRACE`, `TRACK`); an unparsable one is `GET`, as it always was.
pub(crate) fn request_method(method: &str) -> Result<reqwest::Method, String> {
    let parsed = method.parse().unwrap_or(reqwest::Method::GET);
    if ["CONNECT", "TRACE", "TRACK"].contains(&parsed.as_str().to_ascii_uppercase().as_str()) {
        return Err(format!("{parsed} requests are not allowed"));
    }
    Ok(parsed)
}

/// Most modules one document may load with `api_load_module`, nested ones included.
pub const MAX_MODULE_LOADS: usize = 256;

/// Moves one same-document history entry back or forward. Returns false at either end.
pub fn traverse(state: &HostState, forward: bool) -> bool {
    let mut nav = state.navigation.lock().unwrap();
    let entry = if forward {
        nav.go_forward()
    } else {
        nav.go_back()
    };
    let Some(entry) = entry else {
        return false;
    };
    *state.current_url.lock().unwrap() = entry.url.clone();
    true
}

/// `api_load_module`: runs the module at `url` in a child store that shares `parent`'s canvas,
/// console, storage and the rest of its state, one level deeper. Returns the guest's result
/// code and a line for the console, or `None` when the parent was cancelled.
///
/// Fetching it is a wait of the parent's call. Compiling and running it are not: the parent's
/// time limit goes on counting, and bounds the child's calls too ([`Budget::nested`]), as does
/// the child's own budget of `start_app`.
fn load_module(engine: &WasmEngine, parent: &HostState, url: &str) -> Option<(i32, String)> {
    let page_url = parent.current_url.lock().unwrap().clone();
    let policy = parent.net_policy();
    let fetched = parent.budget.wait(Wait::Host, || {
        crate::runtime::fetch_module(url, &page_url, &policy)
    })?;
    let bytes = match fetched {
        Ok((bytes, _)) => bytes,
        Err(e) => return Some((-1, format!("[LOAD ERROR] {e:#}"))),
    };
    let module = match engine.compile_module(&bytes) {
        Ok(module) => module,
        Err(e) => return Some((-2, format!("[LOAD ERROR] Compile: {e}"))),
    };
    let child = HostState {
        memory: None,
        budget: parent.budget.nested(),
        module_depth: parent.module_depth + 1,
        // A loaded module is never an internal page, whoever loads it.
        internal: None,
        ..parent.clone()
    };
    let (mut store, instance) = match crate::runtime::instantiate(engine, child, &module) {
        Ok(instance) => instance,
        Err(e) => return Some((-6, format!("[LOAD ERROR] Instantiate: {e:#}"))),
    };
    let Ok(start_app) = instance.get_typed_func::<(), ()>(&mut store, "start_app") else {
        return Some((-7, "[LOAD ERROR] Module missing start_app".into()));
    };
    Some(
        match engine.start(&mut store, |store| start_app.call(store, ())) {
            Ok(()) => (0, format!("[LOAD] Module {url} executed successfully")),
            Err(e) => (
                -8,
                format!(
                    "[LOAD ERROR] {}",
                    crate::runtime::guest_error("start_app", &e)
                ),
            ),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_urls_are_cached_only_when_small() {
        assert!(may_cache_url(0, "a", "https://x/a"));
        assert!(!may_cache_url(1024, "a", "https://x/a"));
        assert!(!may_cache_url(0, &"a".repeat(1025), "https://x/a"));
        assert!(may_cache_url(0, "a", &"b".repeat(4096)));
        assert!(!may_cache_url(0, "a", &"b".repeat(4097)));
    }

    #[test]
    fn registers_the_guest_api() {
        let engine = Engine::default();
        let mut linker = Linker::new(&engine);
        register_host_functions(&mut linker).unwrap();
        let mut store = Store::new(&engine, HostState::default());
        for name in [
            "api_canvas_rect",
            "api_text_input",
            "api_camera_open",
            "api_rtc_create_peer",
            "api_gpu_draw",
            "api_audio_play",
            "api_video_render",
            "api_video_set_pip",
            "api_download_url",
        ] {
            assert!(linker.get(&mut store, "oxide", name).is_some(), "{name}");
        }
        // Guests draw their own widgets.
        assert!(linker.get(&mut store, "oxide", "api_ui_button").is_none());
    }

    #[test]
    fn module_origin_ignores_path_changes() {
        let state = HostState::default();
        set_module_origin(&state, "https://example.com/apps/a.wasm");
        let first = state.module_origin.lock().unwrap().clone();
        // Same origin, different path (e.g. after navigating to a sibling module).
        set_module_origin(&state, "https://example.com/other/b.wasm");
        assert_eq!(*state.module_origin.lock().unwrap(), first);
    }

    #[test]
    fn session_storage_survives_same_origin_reload() {
        let state = HostState::default();
        set_module_origin(&state, "https://example.com/app.wasm");
        state
            .storage
            .lock()
            .unwrap()
            .insert("k".to_string(), "v".to_string());
        set_module_origin(&state, "https://example.com/app.wasm");
        assert_eq!(
            state.storage.lock().unwrap().get("k").map(String::as_str),
            Some("v")
        );
    }

    #[test]
    fn session_storage_cleared_on_cross_origin_navigation() {
        let state = HostState::default();
        set_module_origin(&state, "https://a.com/app.wasm");
        state
            .storage
            .lock()
            .unwrap()
            .insert("k".to_string(), "v".to_string());
        set_module_origin(&state, "https://b.com/app.wasm");
        assert!(state.storage.lock().unwrap().is_empty());
    }

    #[test]
    fn local_apps_in_different_directories_have_different_origins() {
        let state = HostState::default();
        set_module_origin(&state, "file:///tmp/app-one/index.wasm");
        let one = state.module_origin.lock().unwrap().clone();
        set_module_origin(&state, "file:///tmp/app-two/index.wasm");
        assert_ne!(*state.module_origin.lock().unwrap(), one);
    }

    #[test]
    fn links_resolve_against_the_current_url() {
        let state = HostState::default();
        assert_eq!(resolve_url(&state, "b.wasm"), "b.wasm");
        *state.current_url.lock().unwrap() = "https://a.test/apps/a.wasm".into();
        assert_eq!(resolve_url(&state, "b.wasm"), "https://a.test/apps/b.wasm");
        assert_eq!(resolve_url(&state, "b.wasm"), "https://a.test/apps/b.wasm");
        // `push_state` moved the document: the cached result must not be reused.
        *state.current_url.lock().unwrap() = "https://a.test/other/".into();
        assert_eq!(resolve_url(&state, "b.wasm"), "https://a.test/other/b.wasm");
        assert_eq!(resolve_url(&state, "ftp://x"), "ftp://x");
    }

    #[test]
    fn timers_fire_once_and_intervals_repeat() {
        let timers = Mutex::new(Vec::new());
        let now = Instant::now();
        let timer = |id, interval| TimerEntry {
            id,
            fire_at: now,
            interval,
            callback_id: id * 10,
        };
        timers.lock().unwrap().extend([
            timer(1, None),
            timer(2, Some(Duration::from_secs(60))),
            TimerEntry {
                fire_at: now + Duration::from_secs(60),
                ..timer(3, None)
            },
        ]);
        let due = |step| std::iter::from_fn(|| next_due_timer(&timers, step)).collect::<Vec<_>>();
        assert_eq!(due(now), [10, 20]);
        assert_eq!(due(now), Vec::<u32>::new());
        let ids: Vec<_> = timers.lock().unwrap().iter().map(|t| t.id).collect();
        assert_eq!(ids, [2, 3]);
    }

    #[test]
    fn a_zero_interval_fires_once_per_step() {
        let timers = Mutex::new(vec![TimerEntry {
            id: 1,
            fire_at: Instant::now(),
            interval: Some(Duration::ZERO),
            callback_id: 7,
        }]);
        let step = Instant::now();
        assert_eq!(next_due_timer(&timers, step), Some(7));
        assert_eq!(next_due_timer(&timers, step), None);
        assert_eq!(next_due_timer(&timers, Instant::now()), Some(7));
    }

    #[test]
    fn the_console_keeps_a_bounded_number_of_short_lines() {
        let console = Mutex::new(Vec::new());
        for _ in 0..MAX_CONSOLE_LINES + 10 {
            console_log(&console, ConsoleLevel::Log, "x".repeat(MAX_TEXT + 1));
        }
        let console = console.into_inner().unwrap();
        assert_eq!(console.len(), MAX_CONSOLE_LINES);
        assert!(console.iter().all(|line| line.message.len() == MAX_TEXT));
    }

    #[test]
    fn a_full_frame_drops_later_commands() {
        let mut canvas = CanvasState::default();
        for i in 0..MAX_COMMANDS {
            assert!(canvas.push(rect(i as f32, 1.0, 255)));
        }
        assert!(!canvas.push(rect(0.0, 1.0, 255)));
        assert_eq!(canvas.commands.len(), MAX_COMMANDS);
        assert_eq!(canvas.dropped(), 1);
        canvas.clear();
        assert_eq!(canvas.dropped(), 0);

        // Text counts against the byte budget too, after being cut to MAX_TEXT.
        let text = |n| DrawCommand::Text {
            x: 0.0,
            y: 0.0,
            size: 12.0,
            color: [0; 4],
            text: "é".repeat(n),
        };
        assert!(canvas.push(text(MAX_TEXT)));
        let DrawCommand::Text { text: kept, .. } = &canvas.commands[0] else {
            panic!("expected text");
        };
        assert_eq!(kept.len(), MAX_TEXT);
        while canvas.push(text(MAX_TEXT)) {}
        assert!(canvas.bytes <= MAX_CANVAS_BYTES);
        assert!(canvas.commands.len() < MAX_COMMANDS);
    }

    fn rect(x: f32, w: f32, alpha: u8) -> DrawCommand {
        DrawCommand::Rect {
            x,
            y: 0.0,
            w,
            h: 600.0,
            color: [1, 2, 3, alpha],
        }
    }

    #[test]
    fn an_opaque_fill_of_the_canvas_replaces_what_it_hides() {
        let mut canvas = CanvasState::default();
        canvas.push(rect(10.0, 10.0, 255));
        // Translucent, or not covering the canvas: kept on top of what is there.
        canvas.push(rect(0.0, 800.0, 254));
        canvas.push(rect(1.0, 800.0, 255));
        assert_eq!(canvas.commands.len(), 3);
        canvas.push(rect(0.0, 800.0, 255));
        assert_eq!(canvas.commands, [rect(0.0, 800.0, 255)]);
        assert_eq!(canvas.generation, 1);

        // Under a transform the fill may not cover the canvas.
        canvas.push(DrawCommand::Transform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 5.0,
            ty: 0.0,
        });
        canvas.push(rect(0.0, 800.0, 255));
        assert_eq!(canvas.commands.len(), 3);
        canvas.clear();
        canvas.push(rect(0.0, 800.0, 255));
        assert_eq!(canvas.commands.len(), 1);
    }

    /// What `api_canvas_image` does with `bytes`, minus the drawing.
    fn decode(canvas: &mut CanvasState, bytes: &[u8]) -> Result<Arc<DecodedImage>, String> {
        let image = match canvas.cached(bytes) {
            Some(image) => image,
            None => Arc::new(DecodedImage::decode(bytes)?),
        };
        canvas.remember(bytes.to_vec(), &image);
        Ok(image)
    }

    #[test]
    fn images_are_decoded_once_while_they_are_drawn() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 1, image::Rgba([9, 8, 7, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut canvas = CanvasState::default();
        let first = decode(&mut canvas, &png).unwrap();
        assert_eq!((first.width, first.height), (2, 1));
        assert_eq!(first.pixels, [9, 8, 7, 255, 9, 8, 7, 255]);
        // Drawn twice in a frame: one image.
        canvas.push_image(first.clone(), 0.0, 0.0, 1.0, 1.0);
        let again = decode(&mut canvas, &png).unwrap();
        canvas.push_image(again, 5.0, 0.0, 1.0, 1.0);
        assert_eq!(canvas.images.len(), 1);
        // The next frames reuse it; a frame without it forgets it.
        canvas.clear();
        assert!(Arc::ptr_eq(&decode(&mut canvas, &png).unwrap(), &first));
        canvas.clear();
        canvas.clear();
        assert!(!Arc::ptr_eq(&decode(&mut canvas, &png).unwrap(), &first));
        assert!(decode(&mut canvas, b"not an image").is_err());
    }

    #[test]
    fn decoded_images_are_kept_up_to_a_limit() {
        let png = |shade: u8| {
            let mut png = Vec::new();
            image::RgbaImage::from_pixel(1, 1, image::Rgba([shade, 0, 0, 255]))
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
            png
        };
        let mut canvas = CanvasState::default();
        let first = decode(&mut canvas, &png(0)).unwrap();
        for shade in 1..=MAX_DECODED_IMAGES as u8 {
            decode(&mut canvas, &png(shade)).unwrap();
        }
        assert_eq!(canvas.decoded.len(), MAX_DECODED_IMAGES);
        // The oldest went first.
        assert!(!Arc::ptr_eq(&decode(&mut canvas, &png(0)).unwrap(), &first));
    }

    #[test]
    fn the_decode_cache_is_bounded_in_bytes() {
        let big = |shade: u8| {
            let pixels = vec![shade; 16 * 1024 * 1024];
            Arc::new(DecodedImage {
                width: 2048,
                height: 2048,
                pixels,
            })
        };
        let mut canvas = CanvasState::default();
        for shade in 0..8 {
            canvas.remember(vec![shade; 1024], &big(shade));
            assert!(canvas.decoded_bytes <= MAX_DECODED_BYTES);
        }
        assert_eq!(canvas.decoded.len(), 3);
        // One that alone is over the limit isn't kept at all.
        let huge = Arc::new(DecodedImage {
            width: 1,
            height: 1,
            pixels: vec![0; MAX_DECODED_BYTES + 1],
        });
        canvas.remember(vec![9], &huge);
        assert!(canvas.cached(&[9]).is_none());
    }

    #[test]
    fn hyperlinks_are_bounded_in_bytes() {
        let link = |url: String| Hyperlink {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            url,
        };
        let mut links = Hyperlinks::default();
        let long = "a".repeat(MAX_HYPERLINK_BYTES / 4);
        for _ in 0..4 {
            assert!(links.add(link(long.clone())));
        }
        assert!(!links.add(link("b".into())));
        assert_eq!(links.at(0.5, 0.5), Some(long.as_str()));
        links.clear();
        for _ in 0..MAX_HYPERLINKS {
            assert!(links.add(link("b".into())));
        }
        assert!(!links.add(link("b".into())));
    }

    #[test]
    fn the_network_runtime_does_not_wait_for_its_tasks() {
        let net = Net::new().unwrap();
        // Like a DNS lookup that takes its time.
        net.runtime()
            .spawn_blocking(|| std::thread::sleep(Duration::from_secs(5)));
        let started = Instant::now();
        drop(net);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_dialog_needs_a_recent_activation_and_uses_it() {
        let state = HostState::default();
        assert!(!dialog_allowed(&state, "TEST"));
        state.activation.activate();
        assert!(dialog_allowed(&state, "TEST"));
        assert!(!dialog_allowed(&state, "TEST"), "one dialog per activation");
        *state.activation.0.lock().unwrap() = Some(Instant::now() - USER_ACTIVATION * 2);
        assert!(!dialog_allowed(&state, "TEST"), "too long ago");
        let worker = HostState {
            worker_outbox: Some(Arc::default()),
            ..HostState::default()
        };
        worker.activation.activate();
        assert!(!dialog_allowed(&worker, "TEST"));
    }

    #[test]
    fn browsers_forbidden_methods_are_refused() {
        assert_eq!(request_method("POST").unwrap(), reqwest::Method::POST);
        assert_eq!(request_method("").unwrap(), reqwest::Method::GET);
        for method in ["CONNECT", "TRACE", "TRACK"] {
            assert!(request_method(method).is_err(), "{method}");
        }
    }
}
