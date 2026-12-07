//! The Servo runtime: owns the `Servo` instance and its views, and implements `EngineRuntime`.
//!
//! [`ServoRuntime::new`] builds Servo on the owner thread (with the preferences the old
//! `sig-servo` chose, and their reasons, from its README; `hard_fail` off) and hooks Servo's
//! event-loop waker to the [`EngineWaker`]. `pump` spins Servo and turns what its delegates
//! queued into `EngineEvent`s after the call returns ([`ServoRuntime::absorb`]). A page crash
//! is `ViewFailed` (the view stays and can be reloaded); a view whose GL context can't be made
//! is `ViewFailed` then `ViewClosed`; losing Servo's backend is `RuntimeFailed`, after which
//! every call fails: Servo can be built only once per process, so web pages need a browser
//! restart, and dropping and rebuilding this wrapper would not reset Servo's global state.
//!
//! The events wait in one queue, which keeps the latest replaceable event per view and kind; a
//! pump hands over at most [`MAX_EVENTS_PER_PUMP`] and spins Servo only while fewer than that
//! are waiting, so a page that floods Servo with commits fills Servo's own channels, not this
//! queue.
//!
//! Before Servo carries out a navigation a page started that it would load itself (a link, a
//! form, a script, of the top-level document or of a frame: Servo doesn't say which), the
//! view asks the browser (`NavigationRequested`) and holds Servo's request until the answer
//! (`AnswerNavigation`), at most [`MAX_ASKED`] per view; beyond them, or without a committed
//! document to ask for, the navigation goes ahead without asking, and so does the browser's own
//! reload, which Servo 0.5 carried out as the page's navigation to its address (kept; see
//! `SERVO-0.7.md`). A new document,
//! a crash, closing the view and shutting down deny what is still held. A navigation Servo
//! doesn't load itself (another scheme; a local file from a web page) is denied and handed to
//! the browser (`OpenRequested`).
//!
//! Servo's paste key (Ctrl+V, [`crate::input::pastes`]) arriving as a fresh press with no paste
//! in flight asks the browser for `Service::Paste { files: true }`; the `get_text` Servo's own
//! paste then makes is held against it ([`crate::view::Paste`]). Text answers that read (or one
//! that comes within [`PASTE_TEXT_WAIT`]); files fail it (Servo's own paste carries only text)
//! and reach the page through `sighurt_semantic::paste`'s script, in the document of the key (its
//! origin, or its URL for an opaque origin, taken when the key started the paste). The view tells
//! the browser what became of the files (`EngineEvent::PasteOutcome`): the script's answer,
//! `Gone` when the document had changed, `Failed` when the script did not answer within
//! `SCRIPT_WAIT`. A read with no paste in flight (a page's `readText`) is `ClipboardRead`: text.
//! While a paste is in flight, the first read Servo makes is taken as its own paste's: a page's
//! `readText` that comes before it (from a key listener or a timer) takes the paste's text, and
//! Servo's own paste then gets none; text answered before any read waits 1 s for one. The user
//! pressed the paste key in that page, so the text is what they pasted there.
//!
//! `Stop` cancels a navigation still queued or still waiting for the view's WebView (see
//! [`crate::view`]), gives up on a top-level load that has shown no sign of life for
//! [`LOAD_WAIT`](crate::view::LOAD_WAIT) (its `NavigationFailed` is `Cancelled`), and stops the
//! document's own loading (`window.stop()`).
//! Servo 0.7 still has no API to cancel a top-level load that is waiting for its response: that
//! one goes on and commits when its response comes.
//!
//! Semantics stay off until `SetSemantics`. While on, the extraction script runs in the page's
//! main world when it is turned on, after a commit of a new document, when loading ends, after
//! an action, and when a new frame arrives at least 250 ms after the last extraction or check
//! started with the document marked dirty. Servo has no script-message channel, so the frame is the
//! trigger and the debounce is a pump deadline, not a timer. An extraction is stamped with the
//! document at its start and dropped when that document is gone or semantics is off. At most
//! one extraction is in flight per view. Action scripts are not logged: `SetValue` carries
//! plaintext. The snapshot is page data and is never logged beyond a short head on failure.
//!
//! Downloads (`crate::download`; Servo 0.7 has none): a top-level document that is Servo's
//! synthesized "Unknown content type" page (checked at `HeadParsed`, at `Complete` and at a
//! commit, acted on once per document, which the check marks; a top-level attachment is made
//! one by the vendored servo-script) becomes `Service::Download` of its address, and, once the
//! browser accepts, the tab goes back to the page before it. A user script installed with the
//! view's user content sees `a[download]` clicks and script-made saves (detached anchors,
//! `dispatchEvent`) and queues them in the page; its `console.debug` hint makes the runtime take
//! the queue and ask `Service::Download` for each item (an address of the document's origin, or
//! the bytes of a blob or data URL). The browser's own fetch asks [`EngineRuntime::cookie_jar`],
//! which sends each request to the owner thread (answered by `pump` with Servo's cookies for
//! that address, `HttpOnly` ones included). What remains: an attachment or unknown content in
//! a frame stays in the frame; the browser fetches an unknown-content address a second time.
//!
//! Servo keeps its profile (cookies, local storage, HSTS) in the directory the executable
//! passes. HTTP authentication stays in memory and is never written. This runtime holds
//! `{profile}/lock` from before Servo is built until Servo has shut down: the profile writer
//! joins during that shutdown, then the lock is released. A second process that finds the lock
//! taken runs Servo without a profile (M0, decision 26). When Servo is leaked (decision 54) the
//! lock is leaked with it and stays held until the process exits.
//!
//! A crashed page's view loads its next navigation in a new WebView on the same context. On
//! Servo 0.5 the crashed site's documents kept going to the dead script thread; that workaround
//! stays until `tests/crash.rs` shows 0.7 can shut down afterwards (see `SERVO-0.7.md`).
//!
//! Timing ([`ServoTiming`]): every submitted frame's paint (`WebView::paint`) and swap, and how
//! long the browser's navigations took to their document's first frame, in
//! [`ServoDiagnostics`], and one line each through the `log` target [`TIMING`] at debug level,
//! which the executable's logger enables (`RUST_LOG=sighurt_engine_servo::timing=debug`):
//!
//! ```text
//! servo-timing frame view=3 w=1280 h=696 paint_ms=1.234 swap_ms=0.210
//! servo-timing first-frame view=3 after_navigate_ms=345.6
//! servo-timing navigation-answered view=3 held_ms=0.412
//! ```
//!
//! On an offscreen target `swap_ms` is the readback into the lent frame. The line stays this
//! shape either way. The Wayland path swaps GL into the subsurface and does not read the page
//! back.
//!
//! The last is how long a navigation the page asked for waited for the browser's answer, from
//! Servo's request to the answer.
//!
//! [`EngineRuntime::shutdown`] closes in the order M1 established: the WebViews, then Servo
//! (which spins until its constellation, WebGL and paint threads are done), then waits for the
//! TLS prewarm thread Servo started and never joins ([`crate::prewarm`]), then each view's
//! GL context, then the EGL display, then the target leases; the host releases its Wayland
//! objects after that. After a page crash or a lost backend, Servo 0.5 never finished shutting
//! down (its constellation waited for the dead script thread's pipelines). The runtime still
//! leaves it running instead of hanging ([`ServoDiagnostics::leaked`]) until that is shown to
//! have changed (see `SERVO-0.7.md`).
//!
//! Must not own: process lifetime, logging or TLS setup, the allocator (the executable): no
//! `process::exit`, `_exit`, panic hook, logger or crypto provider here.

use std::collections::HashMap;
use std::fs::{File, TryLockError};
use std::mem::Discriminant;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use servo::{
    EmbedderControl, EventLoopWaker, JSValue, JavaScriptEvaluationError, LoadStatus, Opts,
    PermissionFeature, PrefValue, Preferences, RenderingContext, Servo, ServoBuilder,
    UserContentManager, WebViewId,
};
use sighurt_api::engine::{
    EngineCapabilities, EngineCommand, EngineError, EngineRuntime, EngineWaker, PresentOutcome,
    PumpStatus, ViewOptions,
};
use sighurt_api::events::{
    EngineEvent, HistoryEffect, NavigationError, OpenDisposition, PasteOutcome,
};
use sighurt_api::ids::{DocumentGeneration, NavigationId, RequestId, ViewId};
use sighurt_api::prompt::Question;
use sighurt_api::services::{
    ClipboardData, CookieJar, DownloadSource, Pasted, Permission, PickMode, Selection, Service,
    ServiceReply, ServiceRequest, ServiceResult, MAX_PASTE,
};
use sighurt_semantic::paste::Expect;
use sighurt_wayland::TargetLease;
use url::Url;

use crate::ask::Held;
use crate::delegate::{contained, Coalescing, Delegate, Note, Scripted};
use crate::download::{self, CookieRequest, Item, ServoCookieJar};
use crate::input::text_input_state;
use crate::navigation::{Navigator, Request};
use crate::presentation::{physical, Egl, GlInfo, OffscreenAdapter, PageSurface, Readbacks};
use crate::prewarm::Started;
use crate::semantic::{self, Tag};
use crate::target::ServoTarget;
use crate::view::{Load, Paste, Pending, View, LEFT_FIELD, PASTE_TEXT_WAIT};

/// Events handed over per pump; the rest wait for the next.
const MAX_EVENTS_PER_PUMP: usize = 256;
/// How long a history change waits for Servo to say whether it was the browser's traversal.
const TRAVERSAL_HOLD: Duration = Duration::from_millis(250);
/// Service requests a view may have outstanding; beyond them Servo's requests are refused here.
const MAX_REQUESTS: usize = 16;
/// Pop-ups a view may have waiting for their first navigation.
const MAX_POPUPS: usize = 4;
/// Navigations a view may hold for the browser's answer; the page's navigations beyond them go
/// ahead without asking.
const MAX_ASKED: usize = 16;
/// The most clipboard text a page reads.
const CLIPBOARD_LIMIT: usize = 4 << 20;
const TEXT_PLAIN: &str = "text/plain;charset=utf-8";
/// How long shutdown waits for the threads Servo started at launch that may still seed aws-lc's
/// random generator ([`crate::prewarm`]).
const PREWARM_WAIT: Duration = Duration::from_secs(5);
/// The `log` target of the timing lines (see the module documentation).
pub const TIMING: &str = "sighurt_engine_servo::timing";

/// What the Servo engine supports, for the executable's registry before the runtime exists.
pub const CAPABILITIES: EngineCapabilities = EngineCapabilities {
    history_traversal: true,
    text_input: true,
    accessibility: false,
    screenshots: false,
    find_in_page: false, // Servo 0.7 has no find API
    page_zoom: true,
    pointer_lock: false,
    native_popups: false,
    process_per_view: false,
    semantics: true,
    site_data: sighurt_api::engine::SiteDataKinds::NONE,
    fullscreen: true,
    hints: true,
    copy: true,
    paste: true,
    // Servo 0.7's reload (`WebView::reload`, the constellation's and the script thread's
    // `Reload`) has no cache mode: a hard reload is a normal one, and the core says so.
    reload_bypass_cache: false,
};

/// What the executable decides for the Servo runtime.
#[derive(Clone, Debug, Default)]
pub struct ServoConfig {
    /// Servo's profile directory: `{data_dir}/sighurt/servo` in `sig`. `None` keeps nothing.
    pub profile: Option<PathBuf>,
    /// The user agent pages see and requests send, process-wide; `None` for the adapter's own,
    /// Servo's with Firefox's `Gecko/20100101` token. It must be a valid HTTP header value:
    /// Servo's network code unwraps its parse.
    pub user_agent: Option<String>,
    /// Counts every `glReadPixels`/`glGetTexImage` WebRender makes, for tests and diagnostics.
    /// It times every GL call, so it is off for normal use; `read_to_image` is always counted.
    pub audit_gl: bool,
    /// Turn on the preferences servoshell enables with
    /// `--enable-experimental-web-platform-features`. `false` is Servo's own default.
    /// Applied after Sighurt's baseline preferences and before [`Self::preferences`].
    pub experimental_features: bool,
    /// Play a wheel notch out as a run of smaller pixel wheel events
    /// ([`SmoothScroll`](crate::input::SmoothScroll)). `false`, the default: a notch is one
    /// wheel event, as Servo 0.7 takes it.
    pub smooth_scroll: bool,
    /// Servo preference overrides, applied last, so one feature can be turned on or off on
    /// its own. Names are Servo 0.7 `Preferences` fields. The core rejects an unknown name
    /// or a value of the wrong type before this is built.
    pub preferences: Vec<(String, ServoPreference)>,
}

/// A Servo preference value. The variants match Servo 0.7's field types.
#[derive(Clone, Debug, PartialEq)]
pub enum ServoPreference {
    /// A `bool` preference.
    Bool(bool),
    /// An `i64` preference.
    Int(i64),
    /// A `u64` preference.
    Uint(u64),
    /// A `String` preference.
    String(String),
    /// `shell_background_color_rgba`.
    Rgba([f64; 4]),
}

/// What the runtime reports about itself.
#[derive(Clone, Debug, Default)]
pub struct ServoDiagnostics {
    /// The first view's GL context: the actual renderer, and whether it is a software fallback.
    pub gl: Option<GlInfo>,
    /// The profile in use, or `None`: none was configured, or another process holds it.
    pub profile: Option<PathBuf>,
    /// Page readbacks to the CPU. On the Wayland path this is `RenderingContext::read_to_image`
    /// and stays 0. On an offscreen target each successful `glReadPixels` into a
    /// [`CpuTarget`](sighurt_api::present::CpuTarget) frame counts once here.
    pub read_to_image: u64,
    /// `glReadPixels`/`glGetTexImage` calls WebRender makes, with [`ServoConfig::audit_gl`].
    /// The offscreen present reads through glow, so it is not counted here. 0 on the display
    /// path.
    pub gl_reads: Option<u64>,
    /// Frames submitted into targets.
    pub frames: u64,
    /// Open views.
    pub views: usize,
    /// Navigations the views' pages asked for that wait for the browser's answer.
    pub asked: usize,
    /// How long painting and navigating took. On an offscreen target [`ServoTiming::swap`] is
    /// the readback.
    pub timing: ServoTiming,
    /// The surfaceless adapter the first offscreen context asked for. `None` when views present
    /// straight into Wayland subsurfaces.
    pub offscreen_adapter: Option<OffscreenAdapter>,
    /// Servo was left running when the runtime shut down (after a page crash or a lost
    /// backend, it can't shut down): its threads outlive the runtime, the profile lock stays
    /// held until the process exits, and the executable should end the process without
    /// running exit handlers. A periodic cookie commit may already be on disk; the writer
    /// may still be running.
    pub leaked: bool,
}

/// Paint and swap times of the frames submitted so far, and how long the browser's latest
/// navigation took to show (the baseline's `SIG_SERVO_TIMING`). A Wayland swap never waits
/// (swap interval 0), so it measures the driver's submission, not the display. On an offscreen
/// target [`Self::swap`] is the `glReadPixels` into the lent frame, logged as `swap_ms`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServoTiming {
    /// `WebView::paint` of the last frame submitted: WebRender drawing the frame.
    pub paint: Duration,
    /// The swap of the last frame submitted, or the offscreen readback.
    pub swap: Duration,
    /// The longest paint and swap so far.
    pub max_paint: Duration,
    pub max_swap: Duration,
    /// All paints and swaps so far, over [`ServoDiagnostics::frames`] frames.
    pub total_paint: Duration,
    pub total_swap: Duration,
    /// From the browser's latest `Navigate` that has shown to its document's first submitted
    /// frame.
    pub first_frame: Option<Duration>,
}

/// Who a Servo WebView is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    View(ViewId),
    /// A hidden pop-up the view's document opened, until its first navigation.
    Popup(ViewId, DocumentGeneration),
}

/// The events a pump hands over, keeping only the latest replaceable event per view and kind.
type Events = Coalescing<(Option<ViewId>, Discriminant<EngineEvent>), EngineEvent>;

fn push(events: &mut Events, event: EngineEvent) {
    let key = replaceable(&event).then(|| (event.view(), std::mem::discriminant(&event)));
    events.push(key, event);
}

fn replaceable(event: &EngineEvent) -> bool {
    matches!(
        event,
        EngineEvent::TitleChanged { .. }
            | EngineEvent::StatusTextChanged { .. }
            | EngineEvent::CursorChanged { .. }
            | EngineEvent::LoadingChanged { .. }
            | EngineEvent::HistoryChanged { .. }
            | EngineEvent::TextInputChanged { .. }
            | EngineEvent::FrameReady { .. }
            | EngineEvent::SemanticsChanged { .. }
    )
}

fn cancelled(view: ViewId, navigation: NavigationId) -> EngineEvent {
    EngineEvent::NavigationFailed {
        view,
        navigation,
        error: NavigationError::Cancelled,
    }
}

/// Whether the note `notes` holds after a history change of `webview` says the change was a
/// browser traversal: Servo's constellation reports a traversal's history change and then, at
/// once, its completion, so the next history note or completion of the WebView tells.
enum Traversal {
    /// It was this traversal of the browser's.
    Of(NavigationId),
    /// It wasn't one.
    No,
    /// The completion may not have arrived yet.
    Unknown,
}

/// The one Servo runtime of the process. See the module documentation.
///
/// `T` is the presentation target. It defaults to the Wayland host's [`TargetLease`]: GL goes
/// straight into the subsurface and nothing is read back. [`crate::Offscreen`] is a
/// [`CpuTarget`](sighurt_api::present::CpuTarget) with no display connection. [`Self::new`] is
/// the constructor for both; the target kind is the type of the targets passed to `open_view`.
pub struct ServoRuntime<T: ServoTarget = TargetLease> {
    /// `None` once shut down.
    servo: Option<Servo>,
    delegate: Rc<Delegate>,
    waker: EngineWaker,
    views: HashMap<ViewId, View<T>>,
    owners: HashMap<WebViewId, Owner>,
    /// Views closed while something still held their context: kept, with their target, until
    /// it is released.
    closing: Vec<View<T>>,
    /// The view whose WebView this runtime last gave system focus. Servo 0.7's focus is
    /// per WebView and does not clear the others; a new WebView starts focused.
    servo_focus: Option<ViewId>,
    events: Events,
    /// Notes of WebViews held for the next absorb, in order. The flag is whether a `Started`
    /// or `HeadParsed` was already counted with the history change it belongs to.
    held: Vec<(WebViewId, Note, bool)>,
    /// How long a history change with a browser load waiting, and no `Started` yet, is held
    /// back. Servo 0.7 often delivers `HeadParsed` a few spins later; an immediate re-spin
    /// (this batch also queued a title or a frame) would otherwise commit too soon.
    history_hold: HashMap<WebViewId, Instant>,
    readbacks: Readbacks,
    /// [`ServoConfig::smooth_scroll`], for the views opened.
    smooth_scroll: bool,
    gl: Option<GlInfo>,
    /// Set from the first offscreen context. Stays `None` on the Wayland path.
    offscreen_adapter: Option<OffscreenAdapter>,
    egl: Option<Egl>,
    frames: u64,
    timing: ServoTiming,
    profile: Option<PathBuf>,
    /// Held from before Servo is built until it has shut down.
    profile_lock: Option<File>,
    failed: Option<String>,
    /// A page's script thread panicked. On Servo 0.5 the constellation then never finished
    /// shutting down (it waited for the dead thread's pipelines). Shutdown still leaks Servo
    /// rather than hang; see `SERVO-0.7.md`.
    page_crashed: bool,
    leaked: bool,
    /// User styles for every WebView. Holds a `Servo` clone, so it is dropped before
    /// [`Self::servo`] in [`Self::shutdown`].
    user_content: Option<Rc<UserContentManager>>,
    /// The threads that appeared while Servo was built: shutdown waits for its TLS prewarm.
    started: Started,
    /// The cookie jar the browser's downloads ask, and the requests it sends. The queue is
    /// dropped at shutdown, which answers every later request `None`.
    cookie_jar: Arc<ServoCookieJar>,
    cookie_requests: Option<Receiver<CookieRequest>>,
}

impl<T: ServoTarget> ServoRuntime<T> {
    /// Builds Servo, which can happen once per process. Its threads start in the background;
    /// pages cost their script threads when they open. `waker` wakes the owner loop for
    /// Servo's work.
    ///
    /// # Panics
    ///
    /// If Servo was built before in this process ("Already initialized").
    pub fn new(config: ServoConfig, waker: EngineWaker) -> Self {
        let prefs = preferences(&config);
        let profile_lock = config.profile.as_deref().and_then(lock_profile);
        let profile = profile_lock.as_ref().and(config.profile);
        let readbacks = Readbacks {
            read_to_image: Rc::default(),
            gl_reads: config.audit_gl.then(Rc::default),
        };
        let before = Started::threads();
        let servo = ServoBuilder::default()
            .opts(Opts {
                // Page panics are `notify_crashed`, never a process exit.
                hard_fail: false,
                config_dir: profile.clone(),
                ..Opts::default()
            })
            .preferences(prefs)
            .event_loop_waker(Box::new(Waker(waker.clone())))
            .build();
        let started = Started::since(&before);
        let delegate = Rc::new(Delegate::default());
        servo.set_delegate(Rc::clone(&delegate) as _);
        // Installed before the first WebView, so each script thread copies it. Servo has no
        // top layer: without this, `<dialog>.showModal()` stays in normal flow and a later
        // sibling with a z-index covers it. User origin plus `!important` beats author styles.
        let user_content = Rc::new(UserContentManager::new(&servo));
        user_content.add_stylesheet(Rc::new(servo::user_contents::UserStyleSheet::new(
            DIALOG_USER_CSS.to_owned(),
            Url::parse("sighurt://user/dialog.css").expect("dialog user stylesheet url"),
        )));
        user_content.add_script(Rc::new(servo::UserScript::new(
            download::hook_script().to_owned(),
            None,
        )));
        // What Servo 0.7 lacks that pages count on (a move's `movementX` and `movementY`, a
        // range input that follows the pointer): `compat.js` says what and why.
        user_content.add_script(Rc::new(servo::UserScript::new(
            include_str!("compat.js").to_owned(),
            None,
        )));
        let (cookie_jar, cookie_requests) = ServoCookieJar::new(waker.clone());
        Self {
            servo: Some(servo),
            delegate,
            waker,
            views: HashMap::new(),
            owners: HashMap::new(),
            closing: Vec::new(),
            servo_focus: None,
            events: Events::default(),
            held: Vec::new(),
            history_hold: HashMap::new(),
            readbacks,
            smooth_scroll: config.smooth_scroll,
            gl: None,
            offscreen_adapter: None,
            egl: None,
            frames: 0,
            timing: ServoTiming::default(),
            profile,
            profile_lock,
            failed: None,
            page_crashed: false,
            leaked: false,
            user_content: Some(user_content),
            started,
            cookie_jar: Arc::new(cookie_jar),
            cookie_requests: Some(cookie_requests),
        }
    }

    /// Installs Servo's logger as the process's `log` logger: the only way script-thread
    /// panics reach Servo (decision 26). The executable calls it once, before anything logs;
    /// it panics if a logger is installed already.
    pub fn setup_logging(&self) {
        if let Some(servo) = &self.servo {
            servo.setup_logging();
        }
    }

    pub fn diagnostics(&self) -> ServoDiagnostics {
        ServoDiagnostics {
            gl: self.gl.clone(),
            profile: self.profile.clone(),
            read_to_image: self.readbacks.read_to_image.get(),
            gl_reads: self.readbacks.gl_reads.as_ref().map(|reads| reads.get()),
            frames: self.frames,
            views: self.views.len(),
            asked: self.views.values().map(|view| view.asked.len()).sum(),
            timing: self.timing,
            offscreen_adapter: self.offscreen_adapter,
            leaked: self.leaked,
        }
    }

    fn alive(&self) -> Result<&Servo, EngineError> {
        match (&self.failed, &self.servo) {
            (None, Some(servo)) => Ok(servo),
            (Some(message), _) => Err(EngineError::Runtime(message.clone())),
            (None, None) => Err(EngineError::Runtime(
                "the Servo engine was shut down".into(),
            )),
        }
    }

    /// Spins Servo once and takes in what its delegates queued.
    /// Answers the browser's downloads' requests for cookies: Servo's own for that address.
    /// The callbacks run in a later spin; a request that can't be asked is dropped, which
    /// answers `None`.
    fn serve_cookies(&mut self) {
        let Some(requests) = &self.cookie_requests else {
            return;
        };
        while let Ok(CookieRequest { url, strict, reply }) = requests.try_recv() {
            let Some(servo) = self.servo.as_ref().filter(|_| self.failed.is_none()) else {
                continue;
            };
            servo.site_data_manager().cookies_for_url_async(
                url,
                servo::CookieSource::HTTP,
                move |cookies| {
                    let _ = reply.send(download::cookie_header(&cookies, strict));
                },
            );
        }
    }

    fn spin(&mut self) {
        if let Some(servo) = &self.servo {
            servo.spin_event_loop();
        }
        self.absorb();
    }

    /// Makes `view`'s GL context and WebView when it can have them. A context that can't be
    /// made fails the view.
    fn start(&mut self, id: ViewId) -> Result<(), String> {
        let servo = self.servo.clone().expect("checked by the caller");
        let user_content = self.user_content.clone();
        let view = self.views.get_mut(&id).expect("checked by the caller");
        let had_context = view.context.is_some();
        view.ensure_context(&self.readbacks)?;
        if let (false, Some(context)) = (had_context, &view.context) {
            if self.egl.is_none() {
                // The context is current: its display is the one every view shares.
                let egl = Egl::load()?;
                let info = context.gl_info(&egl);
                if let Some(adapter) = context.offscreen_adapter() {
                    log::info!("servo: offscreen {adapter} adapter");
                    self.offscreen_adapter = Some(adapter);
                }
                log::info!(
                    "servo: GL {} ({}; {}), EGL {}",
                    info.renderer,
                    info.vendor,
                    info.version,
                    info.egl
                );
                if info.software {
                    log::warn!(
                        "servo: SOFTWARE FALLBACK: {} renders the pages, not the GPU path",
                        info.renderer
                    );
                }
                self.gl = Some(info);
                self.egl = Some(egl);
            }
        }
        if let Some(webview) = view.ensure_webview(&servo, &self.delegate, user_content) {
            self.owners.insert(webview.id(), Owner::View(id));
            if !std::mem::replace(&mut view.ready, true) {
                push(&mut self.events, EngineEvent::ViewReady { view: id });
            }
            self.apply_focus(id);
        }
        Ok(())
    }

    /// Loads `url` for `navigation` in a new WebView, after the page crashed. On Servo 0.5 the
    /// crashed site's documents kept going to the dead script thread ("crash page crashed"), so
    /// the old WebView is not reused (see `SERVO-0.7.md`). The new one shares the view's context
    /// and target, and its history starts with this navigation.
    fn restart(&mut self, id: ViewId, navigation: NavigationId, url: Url) {
        let view = self.views.get_mut(&id).expect("checked by the caller");
        let old = view.webview.take();
        for popup in view.popups.drain(..) {
            self.owners.remove(&popup.id());
        }
        view.crashed = false;
        view.queued = None;
        view.load = None;
        view.traversals.clear();
        view.navigator = Navigator::default();
        // The old page's scripts are gone with its WebView. `on` stays, so the new document
        // extracts. A callback still in flight names the old WebView, which no longer has an
        // owner, and is dropped.
        view.semantics.reset_page();
        view.navigator.request(navigation, Request::Navigate);
        view.first = Some((navigation, url));
        view.requests.clear();
        view.paste = None;
        // The crash cleared the field already, unless one was focused since.
        if view.ime.take().is_some() {
            push(
                &mut self.events,
                EngineEvent::TextInputChanged {
                    view: id,
                    state: None,
                },
            );
        }
        view.composition.reset();
        view.loading = false;
        if self.servo_focus == Some(id) {
            self.servo_focus = None;
        }
        let started = self.start(id);
        // Dropped after the new WebView took over Servo's painter for the context.
        if let Some(old) = old {
            self.owners.remove(&old.id());
        }
        if let Err(message) = started {
            self.fail_view(id, message);
        }
    }

    /// `view` couldn't continue: it is closed, reported as failed and closed.
    fn fail_view(&mut self, id: ViewId, message: String) {
        push(
            &mut self.events,
            EngineEvent::ViewFailed { view: id, message },
        );
        self.close_view(id);
    }

    /// Gives or takes Servo's system focus for `id`: the view has it while it has the
    /// browser's focus, is shown and the window is active. Servo 0.7's `set_focused` is per
    /// WebView and does not clear the others. A new WebView starts focused, in the embedder
    /// and in the constellation, so one that should not have focus is unfocused even when this
    /// runtime never focused it. `set_focused` sends nothing when the flag is already right.
    fn apply_focus(&mut self, id: ViewId) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        let Some(webview) = view.webview.clone() else {
            return;
        };
        let wanted = view.focused && view.visible && view.active;
        if wanted && self.servo_focus != Some(id) {
            webview.set_focused(true);
            self.servo_focus = Some(id);
        } else if !wanted {
            if self.servo_focus == Some(id) {
                // A composition in the focused field ends there, then the keys go up.
                let mut events: Vec<_> = view.composition.abandon().into_iter().collect();
                events.extend(view.keys.release_all());
                view.send(events);
                self.servo_focus = None;
            }
            webview.set_focused(false);
        }
    }

    /// Asks the browser for `service` on behalf of `view`'s current document, keeping `pending`
    /// until the answer. Without a document, or with too many requests outstanding, `pending`
    /// is dropped, which answers Servo "no".
    ///
    /// Servo 0.7 says neither which frame asks nor enforces Permissions-Policy (its
    /// `allowed_to_use_feature` allows everything), so a permission request carries no origin:
    /// a third-party frame could be asking, and the core then reuses no grant for it and always
    /// prompts. The other services need the user's activation in the page, and carry the
    /// top-level document's origin.
    fn request(&mut self, id: ViewId, service: Service, pending: Pending) {
        if let Some(view) = self.views.get_mut(&id) {
            ask(view, &mut self.events, service, pending);
        }
    }

    /// Turns what Servo's delegates queued into events and view state.
    fn absorb(&mut self) {
        if self.delegate.backend_lost() && self.failed.is_none() {
            let message = "Servo lost its backend; web pages need a browser restart".to_string();
            log::error!("servo: {message}");
            push(
                &mut self.events,
                EngineEvent::RuntimeFailed {
                    message: message.clone(),
                },
            );
            self.failed = Some(message);
        }
        // Each note, and whether it is a `Started` or `HeadParsed` already counted with the
        // history change it belongs to: the two arrive on different channels, so within one
        // batch the history change may come first, and on 0.7 it often comes in the batch
        // before. Notes held back last time come first.
        let fresh = self.delegate.take().into_iter().map(|(w, n)| (w, n, false));
        let mut notes: Vec<_> = std::mem::take(&mut self.held)
            .into_iter()
            .chain(fresh)
            .map(Some)
            .collect();
        let mut holding = Vec::new();
        for index in 0..notes.len() {
            let Some((webview, note, counted)) = notes[index].take() else {
                continue;
            };
            if holding.contains(&webview) {
                self.held.push((webview, note, counted));
                continue;
            }
            match self.owners.get(&webview).copied() {
                Some(Owner::View(view)) => {
                    let mut traversal = None;
                    let mut started_later = false;
                    if matches!(note, Note::History(..)) {
                        match self.traversal(view, webview, &notes[index + 1..]) {
                            Traversal::Of(navigation) => traversal = Some(navigation),
                            Traversal::No => {}
                            Traversal::Unknown => {
                                // Its completion usually comes with Servo's next batch: this
                                // note and the WebView's later ones wait for it, in order, for
                                // at most `TRAVERSAL_HOLD`. To an entry whose document Servo
                                // evicted, the completion comes only once that document has
                                // loaded from the network; the frames, title and loading of
                                // that wait are not held for it. The change is then the
                                // traversal it fits, if one does.
                                let now = Instant::now();
                                let until = *self
                                    .history_hold
                                    .entry(webview)
                                    .or_insert(now + TRAVERSAL_HOLD);
                                if now < until {
                                    holding.push(webview);
                                    self.held.push((webview, note, counted));
                                    continue;
                                }
                                if let (Note::History(entries, current), Some(v)) =
                                    (&note, self.views.get(&view))
                                {
                                    traversal = v.traversal_landing(entries.len(), *current);
                                }
                            }
                        }
                        let later = notes[index + 1..].iter_mut().flatten().find(|(id, n, c)| {
                            *id == webview && !*c && matches!(n, Note::Load(LoadStatus::Started))
                        });
                        if let Some((_, _, counted)) = later {
                            *counted = true;
                            started_later = true;
                        }
                        // Servo 0.7 drops `Started` while the WebView is still `Started`. The
                        // new document's `HeadParsed` then arrives with this change, or in the
                        // next batch. A head that is followed by another history change belongs
                        // to that one.
                        if !started_later
                            && traversal.is_none()
                            && self
                                .views
                                .get(&view)
                                .is_some_and(|v| v.navigator.pending_load_needs_evidence())
                        {
                            let mut head = None;
                            let mut history_after = false;
                            for (offset, slot) in notes[index + 1..].iter().enumerate() {
                                let Some((id, n, counted)) = slot else {
                                    continue;
                                };
                                if *id != webview {
                                    continue;
                                }
                                if matches!(n, Note::History(..)) {
                                    if head.is_some() {
                                        history_after = true;
                                    }
                                    break;
                                }
                                if head.is_none()
                                    && !*counted
                                    && matches!(n, Note::Load(LoadStatus::HeadParsed))
                                {
                                    head = Some(offset);
                                }
                            }
                            if let Some(offset) = head.filter(|_| !history_after) {
                                if let Some((_, _, counted)) = notes[index + 1 + offset].as_mut() {
                                    *counted = true;
                                    started_later = true;
                                }
                            }
                        }
                        if !started_later
                            && traversal.is_none()
                            && self
                                .views
                                .get(&view)
                                .is_some_and(|v| v.navigator.pending_load_needs_evidence())
                        {
                            // An immediate re-spin still has no `HeadParsed`. Keep the change
                            // until it arrives, or until this window passes (a same-document
                            // commit while a load is pending). `pump` wakes at `until`.
                            let now = Instant::now();
                            let until = *self
                                .history_hold
                                .entry(webview)
                                .or_insert(now + Duration::from_millis(100));
                            if now < until {
                                holding.push(webview);
                                self.held.push((webview, note, counted));
                                continue;
                            }
                        }
                        self.history_hold.remove(&webview);
                    }
                    self.view_note(view, note, started_later || counted, traversal);
                }
                Some(Owner::Popup(parent, document)) => {
                    self.popup_note(parent, document, webview, note)
                }
                // A WebView being closed; what it says no longer matters.
                None => {
                    self.history_hold.remove(&webview);
                }
            }
        }
    }

    /// Whether the history change of `webview` before `rest` is a browser traversal of `view`,
    /// and which (see [`Traversal`]).
    fn traversal(
        &self,
        view: ViewId,
        webview: WebViewId,
        rest: &[Option<(WebViewId, Note, bool)>],
    ) -> Traversal {
        let Some(view) = self.views.get(&view).filter(|v| !v.traversals.is_empty()) else {
            return Traversal::No;
        };
        let next = rest.iter().flatten().find(|(id, note, _)| {
            *id == webview && matches!(note, Note::History(..) | Note::TraversalComplete(_))
        });
        match next {
            Some((_, Note::TraversalComplete(done), _)) => view
                .traversals
                .iter()
                .find(|(t, _)| t == done)
                .map_or(Traversal::No, |&(_, navigation)| Traversal::Of(navigation)),
            Some(_) => Traversal::No,
            None => Traversal::Unknown,
        }
    }

    /// `counted`: for a history change, a `Started` that belongs to it comes later in the
    /// batch; for a `Started`, it was counted with its history change already. `traversal`: the
    /// browser's traversal a history change carried out.
    fn view_note(
        &mut self,
        id: ViewId,
        note: Note,
        counted: bool,
        traversal: Option<NavigationId>,
    ) {
        // Before the view is borrowed: the result may start another script on it.
        if let Note::Semantic(tag, result) = note {
            self.semantic_done(id, tag, result);
            return;
        }
        let user_content = self.user_content.clone();
        let delegate = Rc::clone(&self.delegate);
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        let events = &mut self.events;
        match note {
            Note::FrameReady => {
                view.frame_ready = true;
                // A new frame is the only sign Servo gives that the DOM may have changed.
                if view.semantics.note_frame(Instant::now()) {
                    begin_check(view, &delegate);
                }
            }
            Note::Title(title) => push(events, EngineEvent::TitleChanged { view: id, title }),
            Note::Status(text) => push(events, EngineEvent::StatusTextChanged { view: id, text }),
            Note::Cursor(cursor) => push(
                events,
                EngineEvent::CursorChanged {
                    view: id,
                    cursor: crate::input::cursor(cursor),
                },
            ),
            Note::Load(status) => {
                let started = status == LoadStatus::Started;
                view.navigator.load_status(started, counted);
                if status == LoadStatus::HeadParsed {
                    view.navigator.head_parsed(counted);
                }
                if status == LoadStatus::Complete {
                    view.navigator.load_completed();
                    begin_extract(view, &delegate);
                }
                // The synthesized "unknown content" document exists once the head is parsed,
                // before a slow body ends; whichever comes first is acted on, once.
                if matches!(status, LoadStatus::HeadParsed | LoadStatus::Complete) {
                    begin_unknown_check(view, &delegate);
                }
                if let (true, Some(load)) = (started, &mut view.load) {
                    // Its document is on its way: the commit follows.
                    load.since = Instant::now();
                }
                let loading = status != LoadStatus::Complete;
                if loading != view.loading {
                    view.loading = loading;
                    push(events, EngineEvent::LoadingChanged { view: id, loading });
                }
            }
            Note::History(entries, current) => {
                let entries: Vec<String> = entries.into_iter().map(String::from).collect();
                let before = view.document();
                if let Some(navigation) = traversal {
                    view.traversals.retain(|&(_, n)| n != navigation);
                }
                let commit = view
                    .navigator
                    .history_changed(entries, current, counted, traversal);
                if let Some(commit) = commit {
                    if let Some((navigation, _, committed)) = &mut view.navigated {
                        *committed |= *navigation == commit.navigation;
                    }
                    // A document that was fullscreen is gone: Servo says nothing of it, so the
                    // browser hears it here, before the new document commits.
                    if Some(commit.document) != before {
                        if let Some(left) = view.left_fullscreen() {
                            push(events, left);
                        }
                    }
                    let loaded = commit.history != Some(HistoryEffect::Traverse);
                    push(
                        events,
                        EngineEvent::NavigationCommitted {
                            view: id,
                            navigation: commit.navigation,
                            url: commit.url,
                            document: commit.document,
                            history: commit.history,
                        },
                    );
                    if view.document() != before {
                        // Nothing asked for by the old document carries over; the browser
                        // cancels its requests itself, and its navigations are denied.
                        view.requests.clear();
                        view.paste = None;
                        view.downloads.taking = false;
                        view.downloads.again = false;
                        view.asked.clear();
                        view.reloading = false;
                        // A scroll in flight was the old document's.
                        view.scroll.clear();
                        for popup in view.popups.drain(..) {
                            self.owners.remove(&popup.id());
                        }
                        if view.ime.take().is_some() {
                            view.composition.reset();
                            push(
                                events,
                                EngineEvent::TextInputChanged {
                                    view: id,
                                    state: None,
                                },
                            );
                        }
                        // A field of the old document that Servo reports from here on is
                        // not this one's (`View::ime_left`).
                        view.ime_left = view
                            .ime_last
                            .take()
                            .map(|control| (control, Instant::now()));
                        if loaded {
                            // The load Servo had in flight brought this document (a traversal
                            // doesn't end one): the navigation waiting for it goes now.
                            view.load = None;
                            if let Some(given_up) = view.send_queued(Instant::now()) {
                                push(events, cancelled(id, given_up));
                            }
                        }
                        begin_extract(view, &delegate);
                        begin_unknown_check(view, &delegate);
                    }
                }
                push(
                    events,
                    EngineEvent::HistoryChanged {
                        view: id,
                        entries: view.navigator.entries().to_vec(),
                        current,
                    },
                );
                view.keep_throttled();
            }
            Note::TraversalComplete(done) => {
                // Still waiting: the traversal changed nothing, Servo found no entry there.
                let index = view.traversals.iter().position(|(t, _)| *t == done);
                if let Some(index) = index {
                    let (_, navigation) = view.traversals.remove(index);
                    view.navigator.forget(navigation);
                    push(events, cancelled(id, navigation));
                }
            }
            Note::Crashed(reason) => {
                if let Some(left) = view.left_fullscreen() {
                    push(events, left);
                }
                view.crashed = true;
                view.semantics.reset_page();
                view.asked.clear();
                self.page_crashed = true;
                // The focused field went with the page: the input method (perhaps holding a
                // password field's state) is told before the error page shows.
                if view.ime.take().is_some() {
                    view.composition.reset();
                    push(
                        events,
                        EngineEvent::TextInputChanged {
                            view: id,
                            state: None,
                        },
                    );
                }
                push(
                    events,
                    EngineEvent::ViewFailed {
                        view: id,
                        message: format!("The page crashed: {reason}"),
                    },
                );
            }
            Note::Fullscreen(true) => {
                // Servo says so again for a second request: one report per entry.
                if let (None, Some(document)) = (view.fullscreen, view.document()) {
                    view.fullscreen = Some(document);
                    push(
                        events,
                        EngineEvent::FullscreenChanged {
                            view: id,
                            document,
                            fullscreen: true,
                        },
                    );
                }
            }
            Note::Fullscreen(false) => {
                if let Some(left) = view.left_fullscreen() {
                    push(events, left);
                }
            }
            Note::InputHandled(event) => view.scroll.handled(event, Instant::now()),
            Note::Closed => {
                if let Some(document) = view.document() {
                    push(events, EngineEvent::CloseRequested { view: id, document });
                }
            }
            Note::Navigation(navigation) => {
                let url = navigation.url().to_string();
                if view.loads_itself(navigation.url()) {
                    let reload = view.reloading && view.navigator.url() == Some(url.as_str());
                    match view.document() {
                        Some(document) if !reload && view.asked.len() < MAX_ASKED => {
                            let request = RequestId::next();
                            view.asked.push((request, navigation));
                            push(
                                events,
                                EngineEvent::NavigationRequested {
                                    view: id,
                                    document,
                                    request,
                                    url,
                                },
                            );
                        }
                        // The browser's reload, or nothing to ask for, or too much asked.
                        _ => {
                            if reload {
                                view.reloading = false;
                            }
                            if let Some(given_up) = view.allow(navigation) {
                                push(events, cancelled(id, given_up));
                            }
                        }
                    }
                    return;
                }
                // Denied, and handed to the browser.
                drop(navigation);
                if let Some(document) = view.document() {
                    push(
                        events,
                        EngineEvent::OpenRequested {
                            view: id,
                            document,
                            url,
                            disposition: OpenDisposition::CurrentView,
                        },
                    );
                }
            }
            Note::CreateNew(request) => {
                let (Some(context), Some(document)) = (view.context.clone(), view.document())
                else {
                    return;
                };
                if view.popups.len() >= MAX_POPUPS {
                    return;
                }
                let context: Rc<dyn RenderingContext> = context;
                let mut builder = request
                    .builder(context)
                    .delegate(Rc::clone(&self.delegate) as _)
                    .clipboard_delegate(Rc::clone(&self.delegate) as _);
                if let Some(manager) = user_content {
                    builder = builder.user_content_manager(manager);
                }
                let popup = builder.build();
                // It shares the page's rendering context and must never paint over it. A new
                // WebView also starts with system focus; this one is not the focused view.
                popup.hide();
                popup.set_focused(false);
                self.owners.insert(popup.id(), Owner::Popup(id, document));
                view.popups.push(popup);
            }
            Note::Permission(request) => {
                let permission = match request.feature() {
                    PermissionFeature::Geolocation => Permission::Geolocation,
                    PermissionFeature::Camera => Permission::Camera,
                    PermissionFeature::Microphone => Permission::Microphone,
                    // Nothing else is in the API: refused.
                    _ => return request.deny(),
                };
                self.request(
                    id,
                    Service::Permission(permission),
                    Pending::Permission(request),
                );
            }
            Note::Control(EmbedderControl::InputMethod(control)) => {
                let control_id = control.id();
                // A field of the document the view has left, reported after the commit: the
                // browser would take the new document for one with a text field focused,
                // for as long as it is shown (keys bound outside fields did nothing).
                if view.ime_left.is_some_and(|(left, since)| {
                    left.pipeline_id == control_id.pipeline_id && since.elapsed() < LEFT_FIELD
                }) {
                    log::debug!("servo: a text field of the document that was left: not reported");
                    return;
                }
                view.ime = Some(control_id);
                view.ime_last = Some(control_id);
                let state = text_input_state(
                    control.input_method_type(),
                    &control.text(),
                    control.insertion_point(),
                    control.position(),
                    control.multiline(),
                    &view.metrics,
                );
                push(
                    events,
                    EngineEvent::TextInputChanged {
                        view: id,
                        state: Some(state),
                    },
                );
            }
            Note::Control(EmbedderControl::FilePicker(picker)) => {
                let mode = match picker.allow_select_multiple() {
                    true => PickMode::OpenFiles,
                    false => PickMode::OpenFile,
                };
                let filters = picker
                    .filter_patterns()
                    .iter()
                    .map(|pattern| format!(".{}", pattern.0))
                    .collect();
                self.request(
                    id,
                    Service::PickFiles { mode, filters },
                    Pending::Files(picker),
                );
            }
            Note::Control(control @ EmbedderControl::SimpleDialog(_)) => {
                let control_id = control.id();
                let EmbedderControl::SimpleDialog(dialog) = control else {
                    return;
                };
                let question = crate::ask::dialog_question(&dialog);
                self.request(
                    id,
                    Service::Ask(question),
                    Pending::Ask(Held::Dialog(control_id, dialog)),
                );
            }
            Note::Control(EmbedderControl::SelectElement(select)) => {
                // A `<select multiple>` is not asked: the prompt picks one option. It is
                // submitted unchanged at once.
                if select.allow_select_multiple() {
                    select.submit();
                    return;
                }
                let (options, ids) = crate::ask::flatten(select.options());
                let selected = crate::ask::selected_index(&select.selected_options(), &ids);
                let control_id = select.id();
                self.request(
                    id,
                    Service::Ask(Question::Select { options, selected }),
                    Pending::Ask(Held::Select(control_id, select, ids)),
                );
            }
            Note::Unload(request) => {
                self.request(
                    id,
                    Service::Ask(Question::Leave {
                        message: String::new(),
                    }),
                    Pending::Ask(Held::Unload(request)),
                );
            }
            Note::Authentication(request) => {
                let question = Question::Credentials {
                    host: request.url().host_str().unwrap_or_default().to_owned(),
                    realm: None,
                    proxy: request.for_proxy(),
                };
                self.request(
                    id,
                    Service::Ask(question),
                    Pending::Ask(Held::Authentication(request)),
                );
            }
            // Only input methods, file pickers, dialogs and selects are queued (see `delegate`).
            Note::Control(_) => {}
            Note::HideControl(control) => {
                if view.ime == Some(control) {
                    view.ime = None;
                    view.composition.reset();
                    push(
                        events,
                        EngineEvent::TextInputChanged {
                            view: id,
                            state: None,
                        },
                    );
                }
                // The page withdrew a file picker, dialog or select: dropped, and the browser told.
                let picker = view.requests.iter().position(|(_, pending)| match pending {
                    Pending::Files(p) => p.id() == control,
                    Pending::Ask(held) => held.control() == Some(control),
                    _ => false,
                });
                if let Some(index) = picker {
                    let (request, _) = view.requests.remove(index);
                    push(events, EngineEvent::ServiceCancelled { view: id, request });
                }
            }
            // The read of Servo's own paste, while the user's paste is under way, is held
            // against it. Any other read (a page's `readText`) is a clipboard read: text.
            Note::ClipboardRead(request) => match page_read(view.paste.is_some()) {
                None => {
                    if view.paste.as_mut().is_some_and(|paste| paste.read(request)) {
                        view.paste = None;
                    }
                }
                Some(service) => self.request(id, service, Pending::ClipboardRead(request)),
            },
            Note::ClipboardWrite(text) => {
                let items = text
                    .map(|text| ClipboardData {
                        mime_type: TEXT_PLAIN.into(),
                        data: text.into_bytes(),
                    })
                    .into_iter()
                    .collect();
                self.request(
                    id,
                    Service::ClipboardWrite {
                        selection: Selection::Clipboard,
                        items,
                    },
                    Pending::ClipboardWrite,
                );
            }
            Note::DownloadHint => {
                if view.downloads.taking {
                    view.downloads.again = true;
                } else {
                    begin_take(view, &delegate);
                }
            }
            Note::Download(Scripted::Take, document, result) => {
                view.downloads.taking = false;
                if view.document() == Some(document) && !view.crashed {
                    if let Ok(value) = result {
                        for item in download::parse_items(value) {
                            let (source, name) = match item {
                                // Only the document's own origin: the browser fetches it
                                // with Servo's cookies for that address.
                                Item::Url { url, .. }
                                    if !download::same_origin(&url, view.navigator.url()) =>
                                {
                                    continue;
                                }
                                Item::Url { url, name } => (DownloadSource::Url(url), name),
                                Item::Data { bytes, name } => (DownloadSource::Data(bytes), name),
                                Item::Failed => {
                                    log::info!("servo: a page's download could not be read");
                                    continue;
                                }
                            };
                            let service = Service::Download {
                                source,
                                suggested_name: name,
                            };
                            ask(view, events, service, Pending::Download { leave: false });
                        }
                    }
                }
                if std::mem::take(&mut view.downloads.again) {
                    begin_take(view, &delegate);
                }
            }
            Note::Download(Scripted::Unknown, document, result) => {
                // The check answers an address once per document (it marks the document), so
                // a document is handed over once however many checks ran.
                let address = result.ok().and_then(|v| download::unknown_address(&v));
                if let (Some(url), true) =
                    (address, view.document() == Some(document) && !view.crashed)
                {
                    // Servo showed nothing of it: the browser fetches the address itself.
                    let service = Service::Download {
                        source: DownloadSource::Url(url),
                        suggested_name: None,
                    };
                    ask(view, events, service, Pending::Download { leave: true });
                }
            }
            Note::Stopped => {
                if view.loading {
                    view.loading = false;
                    push(
                        events,
                        EngineEvent::LoadingChanged {
                            view: id,
                            loading: false,
                        },
                    );
                }
            }
            // Taken above, before the view is borrowed.
            Note::Semantic(..) => unreachable!("handled above"),
        }
    }

    /// A semantic script finished. A result for a document that is no longer current, for a
    /// view that has since closed, or after semantics was turned off, is dropped. The action's
    /// script is not logged.
    fn semantic_done(&mut self, id: ViewId, tag: Tag, result: Result<String, String>) {
        // A paste's script answered: the view's paste is over, if it is still that one, and
        // the browser is told what became of the files. A late answer (the paste ran out of
        // time, or its document went) is dropped: that was reported already, or the core knows.
        if let Tag::Paste(document) = tag {
            let Some(view) = self.views.get_mut(&id) else {
                return;
            };
            let ours = view
                .paste
                .as_ref()
                .filter(|p| p.script.is_some() && p.document == document);
            if let Some(request) = ours.map(|p| p.request) {
                view.paste = None;
                let outcome = sighurt_semantic::paste::outcome(&result);
                log::debug!("servo: paste {request:?}: {outcome:?}");
                push(
                    &mut self.events,
                    EngineEvent::PasteOutcome {
                        view: id,
                        request,
                        outcome,
                    },
                );
            }
            return;
        }
        let delegate = Rc::clone(&self.delegate);
        let (deliver, extract_again) = {
            let Some(view) = self.views.get_mut(&id) else {
                return;
            };
            let current = view.document();
            let on = view.semantics.on;
            let crashed = view.crashed;
            let mut deliver = None;
            let mut extract_again = false;
            match tag {
                Tag::Action(document, node) => {
                    if current == Some(document) && !crashed {
                        if let Some(why) = sighurt_semantic::action_refusal(&result) {
                            log::debug!("semantic action refused: {why}");
                            push(
                                &mut self.events,
                                EngineEvent::SemanticRefused {
                                    view: id,
                                    document,
                                    node,
                                    why,
                                },
                            );
                        }
                    }
                    if current == Some(document) && on && !crashed {
                        extract_again = true;
                    }
                }
                Tag::Hints { document, request } => {
                    // The answer always comes for the current document, empty when the script
                    // failed: the core then says there is nothing to click.
                    if current == Some(document) && !crashed {
                        let size = view.metrics.rect().size();
                        let targets = result
                            .map_err(|message| contained(&message, 160))
                            .and_then(|json| {
                                sighurt_semantic::parse_hints(&json, size)
                                    .map_err(|error| error.to_string())
                            })
                            .unwrap_or_else(|why| {
                                log::debug!("link hints failed: {why}");
                                sighurt_api::hints::HintTargets::default()
                            });
                        push(
                            &mut self.events,
                            EngineEvent::HintTargets {
                                view: id,
                                document,
                                request,
                                targets,
                            },
                        );
                    }
                }
                Tag::Extract { document, token } => {
                    // A result from before a page reset changes nothing.
                    if let Some(again) = view.semantics.end_extract(token) {
                        if current == Some(document) && on && !crashed {
                            deliver = Some((document, result));
                        }
                        extract_again = again && on && !crashed;
                    }
                }
                Tag::Check(token) => {
                    if view.semantics.check_token == token {
                        view.semantics.checking = false;
                        match &result {
                            Ok(value) if on && !crashed && value == "true" => extract_again = true,
                            Err(message) => {
                                let head = contained(message, 160);
                                log::debug!("semantic change check failed: {head}");
                            }
                            _ => {}
                        }
                    }
                }
                // Taken above.
                Tag::Paste(_) => {}
            }
            (deliver, extract_again)
        };
        if let Some((document, result)) = deliver {
            deliver_snapshot(&mut self.events, id, document, result);
        }
        if extract_again {
            if let Some(view) = self.views.get_mut(&id) {
                begin_extract(view, &delegate);
            }
        }
    }

    /// Runs dirty-flag checks that a frame asked for and that have waited out
    /// [`semantic::DEBOUNCE`].
    fn kick_semantic(&mut self) {
        let now = Instant::now();
        let due: Vec<ViewId> = self
            .views
            .iter()
            .filter(|(_, view)| view.semantics.check_due(now))
            .map(|(id, _)| *id)
            .collect();
        let delegate = Rc::clone(&self.delegate);
        for id in due {
            if let Some(view) = self.views.get_mut(&id) {
                begin_check(view, &delegate);
            }
        }
    }

    /// A pop-up's first navigation goes to the browser as a new tab, on behalf of the
    /// `document` that opened it, and the pop-up closes. Nothing else it asks for is granted.
    fn popup_note(
        &mut self,
        parent: ViewId,
        document: DocumentGeneration,
        popup: WebViewId,
        note: Note,
    ) {
        let url = match note {
            // Denied when dropped.
            Note::Navigation(navigation) => navigation.url().clone(),
            Note::History(entries, current) => match entries.into_iter().nth(current) {
                Some(url) => url,
                None => return,
            },
            // Dropping a request object refuses it.
            _ => return,
        };
        if url.as_str() == "about:blank" {
            return;
        }
        self.owners.remove(&popup);
        let Some(view) = self.views.get_mut(&parent) else {
            return;
        };
        view.popups.retain(|p| p.id() != popup);
        push(
            &mut self.events,
            EngineEvent::OpenRequested {
                view: parent,
                document,
                url: url.into(),
                disposition: OpenDisposition::NewView,
            },
        );
    }

    /// Drops what Servo made for a view, then the context, then the target. Returns the view
    /// back if something still holds the context, so its target isn't dropped under it.
    fn release(&mut self, mut view: View<T>) -> Option<View<T>> {
        // Denied while their WebView still exists.
        view.asked.clear();
        for popup in view.popups.drain(..) {
            self.owners.remove(&popup.id());
        }
        if let Some(webview) = view.webview.take() {
            let id = webview.id();
            self.owners.remove(&id);
            self.history_hold.remove(&id);
        }
        view.requests.clear();
        view.paste = None;
        if let Some(context) = view.context.take() {
            match Rc::try_unwrap(context) {
                Ok(context) => drop(context),
                Err(context) => {
                    view.context = Some(context);
                    return Some(view);
                }
            }
        }
        None
    }

    /// Retries views whose context was still held when they closed.
    fn release_closing(&mut self) {
        for view in std::mem::take(&mut self.closing) {
            let id = view.id;
            match self.release(view) {
                Some(view) => self.closing.push(view),
                None => push(&mut self.events, EngineEvent::ViewClosed { view: id }),
            }
        }
    }

    /// Whether `view` can show a frame for `permit`: a visible page, a bound surface, and a
    /// permit that is still the current layout.
    fn can_show(view: &View<T>, permit: &T::Permit) -> bool {
        matches!(
            (&view.webview, &view.context),
            (Some(_), Some(context))
                if view.visible
                    && context.surface_is_bound()
                    && T::permit_is_current(permit, view.metrics.epoch())
        )
    }

    /// Paints `id`'s frame at `size`. The caller delivers it (a swap, or one readback).
    fn draw(&mut self, id: ViewId, size: dpi::PhysicalSize<u32>) -> Duration {
        let view = self.views.get_mut(&id).expect("present checked the view");
        let (Some(webview), Some(context)) = (&view.webview, &view.context) else {
            return Duration::ZERO;
        };
        if context.size() != size {
            webview.resize(size);
        }
        let start = Instant::now();
        webview.paint();
        start.elapsed()
    }

    /// Records a submitted frame. `swap` is the Wayland swap or the offscreen readback.
    fn account_frame(
        &mut self,
        id: ViewId,
        size: dpi::PhysicalSize<u32>,
        paint: Duration,
        swap: Duration,
    ) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        self.frames += 1;
        let t = &mut self.timing;
        t.paint = paint;
        t.swap = swap;
        t.max_paint = t.max_paint.max(paint);
        t.max_swap = t.max_swap.max(swap);
        t.total_paint += paint;
        t.total_swap += swap;
        let serial = id.serial();
        log::debug!(
            target: TIMING,
            "servo-timing frame view={serial} w={} h={} paint_ms={:.3} swap_ms={:.3}",
            size.width,
            size.height,
            paint.as_secs_f64() * 1e3,
            swap.as_secs_f64() * 1e3
        );
        if let Some((_, asked, true)) = view.navigated.take_if(|&mut (_, _, shown)| shown) {
            let after = asked.elapsed();
            t.first_frame = Some(after);
            log::debug!(
                target: TIMING,
                "servo-timing first-frame view={serial} after_navigate_ms={:.1}",
                after.as_secs_f64() * 1e3
            );
        }
    }
}

impl<T: ServoTarget> EngineRuntime for ServoRuntime<T> {
    type Target = T;
    type FramePermit = T::Permit;

    fn capabilities(&self) -> EngineCapabilities {
        CAPABILITIES
    }

    fn open_view(
        &mut self,
        view: ViewId,
        options: ViewOptions,
        target: T,
    ) -> Result<(), EngineError> {
        self.alive()?;
        if let Some(reason) = target.unsupported() {
            return Err(EngineError::Unsupported(reason));
        }
        if self.views.contains_key(&view) {
            return Err(EngineError::View {
                view,
                message: "this view is open already".into(),
            });
        }
        self.views
            .insert(view, View::new(view, options, target, self.smooth_scroll));
        if let Err(message) = self.start(view) {
            if let Some(v) = self.views.remove(&view) {
                // Nothing was made from the lease, or the context would have been kept.
                drop(self.release(v));
            }
            return Err(EngineError::View { view, message });
        }
        Ok(())
    }

    fn command(&mut self, id: ViewId, command: EngineCommand) -> Result<(), EngineError> {
        self.alive()?;
        let delegate = Rc::clone(&self.delegate);
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::UnknownView(id))?;
        let now = Instant::now();
        match command {
            EngineCommand::Navigate { navigation, url } => {
                let url = match Url::parse(&url) {
                    Ok(url) => url,
                    Err(error) => {
                        push(
                            &mut self.events,
                            EngineEvent::NavigationFailed {
                                view: id,
                                navigation,
                                error: NavigationError::Load(format!(
                                    "Not a valid address: {error}"
                                )),
                            },
                        );
                        return Ok(());
                    }
                };
                push(
                    &mut self.events,
                    EngineEvent::NavigationStarted {
                        view: id,
                        navigation,
                        url: url.to_string(),
                    },
                );
                view.navigated = Some((navigation, now, false));
                if view.crashed {
                    self.restart(id, navigation, url);
                    return Ok(());
                }
                if view.webview.is_none() {
                    view.navigator.request(navigation, Request::Navigate);
                    view.first = Some((navigation, url));
                    if let Err(message) = self.start(id) {
                        self.fail_view(id, message);
                    }
                    return Ok(());
                }
                if let Some((old, _)) = view.queued.replace((navigation, url)) {
                    push(&mut self.events, cancelled(id, old));
                }
                if let Some(given_up) = view.send_queued(now) {
                    push(&mut self.events, cancelled(id, given_up));
                }
            }
            EngineCommand::Reload { navigation, .. } => match &view.webview {
                Some(_) if view.crashed => {
                    match view.navigator.url().and_then(|url| Url::parse(url).ok()) {
                        Some(url) => self.restart(id, navigation, url),
                        None => push(&mut self.events, cancelled(id, navigation)),
                    }
                }
                Some(webview) if view.navigator.url().is_some() => {
                    view.navigator.request(navigation, Request::Reload);
                    webview.reload();
                    view.reloading = true;
                    view.load = Some(Load::new(Some(navigation)));
                    if !view.loading {
                        view.loading = true;
                        push(
                            &mut self.events,
                            EngineEvent::LoadingChanged {
                                view: id,
                                loading: true,
                            },
                        );
                    }
                }
                _ => push(&mut self.events, cancelled(id, navigation)),
            },
            EngineCommand::Stop => {
                if let Some((old, _)) = view.queued.take() {
                    push(&mut self.events, cancelled(id, old));
                }
                // The navigation still waiting for its WebView (no room yet, or a crashed
                // page's) is never loaded.
                if view.webview.is_none() {
                    if let Some((first, _)) = view.first.take() {
                        view.navigator.forget(first);
                        push(&mut self.events, cancelled(id, first));
                    }
                }
                // Servo 0.7 still can't cancel a top-level load awaiting its response (there is
                // no public stop, and `load_url` still drops a load while one is in flight).
                // One that has shown no sign of life for `LOAD_WAIT` is given up.
                if view.load.is_some_and(|load| !load.alive(now)) {
                    if let Some(given_up) = view.give_up_load() {
                        push(&mut self.events, cancelled(id, given_up));
                    }
                }
                // The document's own loading. `Window` is a [Global] interface, so `stop` is the
                // window's own property, not the prototype's (`Window.prototype.stop` is
                // undefined); a page that replaces it keeps loading, as it could by starting
                // new fetches.
                if let Some(webview) = &view.webview {
                    let delegate = Rc::clone(&self.delegate);
                    let webview_id = webview.id();
                    webview.evaluate_javascript("window.stop()", move |result| {
                        if result.is_ok() {
                            delegate.stopped(webview_id);
                        }
                    });
                }
            }
            EngineCommand::Traverse { navigation, delta } => {
                match (&view.webview, view.navigator.can_traverse(delta)) {
                    (Some(webview), true) if !view.crashed => {
                        view.navigator.request(navigation, Request::Traverse(delta));
                        let steps = delta.unsigned_abs() as usize;
                        let traversal = if delta < 0 {
                            webview.go_back(steps)
                        } else {
                            webview.go_forward(steps)
                        };
                        view.traversals.push((traversal, navigation));
                    }
                    _ => push(&mut self.events, cancelled(id, navigation)),
                }
            }
            EngineCommand::SetMetrics(metrics) => {
                view.set_metrics(metrics);
                if let Err(message) = self.start(id) {
                    self.fail_view(id, message);
                }
            }
            EngineCommand::SetVisibility(visible) => {
                if let Err(message) = view.set_visible(visible) {
                    self.fail_view(id, message);
                    return Ok(());
                }
                self.apply_focus(id);
            }
            EngineCommand::SetFocus(focused) => {
                view.focused = focused;
                if !focused {
                    let releases = view.keys.release_all();
                    view.send(releases);
                }
                self.apply_focus(id);
            }
            EngineCommand::SetZoom(zoom) => {
                view.zoom = zoom;
                if let Some(webview) = &view.webview {
                    webview.set_page_zoom(zoom as f32);
                }
            }
            EngineCommand::Input(event) => {
                // Servo's paste key starts the user's paste, which may carry files; what
                // Servo's own paste then reads is held against it.
                if crate::input::pastes(&event) {
                    start_paste(view, &mut self.events);
                }
                let events = view.translate(&event);
                view.send(events);
                if matches!(event.kind, sighurt_api::input::InputKind::Focus(_)) {
                    self.apply_focus(id);
                }
            }
            EngineCommand::ResolveServiceRequest { request, result } => {
                let index = view.requests.iter().position(|(r, _)| *r == request);
                if let Some(index) = index {
                    match view.requests.remove(index) {
                        (_, Pending::Paste) => {
                            pasted(view, &mut self.events, &delegate, request, result)
                        }
                        // The unknown-content page was handed over: back to the page before.
                        (_, Pending::Download { leave }) => {
                            if leave && result.is_ok() {
                                view.leave_document();
                            }
                        }
                        (_, pending) => resolve(pending, result),
                    }
                }
            }
            EngineCommand::AnswerNavigation { request, allow } => {
                let index = view.asked.iter().position(|(r, _)| *r == request);
                if let Some(index) = index {
                    let (_, navigation) = view.asked.remove(index);
                    log::debug!(
                        target: TIMING,
                        "servo-timing navigation-answered view={} held_ms={:.3}",
                        id.serial(),
                        navigation.since.elapsed().as_secs_f64() * 1e3
                    );
                    match allow {
                        true => {
                            if let Some(given_up) = view.allow(navigation) {
                                push(&mut self.events, cancelled(id, given_up));
                            }
                        }
                        false => drop(navigation),
                    }
                }
            }
            EngineCommand::SetSemantics(on) => {
                view.semantics.on = on;
                view.semantics.again = false;
                view.semantics.due = None;
                if !on {
                    // A check still in flight must not clear, or act for, a later one.
                    view.semantics.checking = false;
                    view.semantics.check_token = view.semantics.check_token.wrapping_add(1);
                }
                if on {
                    begin_extract(view, &delegate);
                }
            }
            EngineCommand::Semantic { document, action } => {
                // An action for another document is dropped here: its nodes are gone. The script
                // is not logged: SetValue carries plaintext.
                if view.document() == Some(document) {
                    if let Some(webview) = view.webview.as_ref() {
                        let script = sighurt_semantic::action_script(&action);
                        let delegate = Rc::clone(&delegate);
                        let webview_id = webview.id();
                        let node = action.node();
                        webview.evaluate_javascript(&script, move |result| {
                            delegate.script_finished(
                                webview_id,
                                Tag::Action(document, node),
                                js_outcome(result),
                            );
                        });
                    }
                }
            }
            EngineCommand::Find(_) => return Err(EngineError::Unsupported("find in page")),
            EngineCommand::Hints { request, document } => {
                // A request for another document is dropped: the core has ended its hint mode.
                // The script runs in the main world, where the extraction keeps its node ids.
                if view.document() == Some(document) {
                    if let Some(webview) = view.webview.as_ref() {
                        let delegate = Rc::clone(&delegate);
                        let webview_id = webview.id();
                        webview.evaluate_javascript(
                            sighurt_semantic::HINTS.as_str(),
                            move |result| {
                                delegate.script_finished(
                                    webview_id,
                                    Tag::Hints { document, request },
                                    js_outcome(result),
                                );
                            },
                        );
                    }
                }
            }
            // Servo's own copy: the page's `copy` event, then the selection through the
            // clipboard delegate (`Note::ClipboardWrite`), a request like any of the page's.
            EngineCommand::Copy => {
                if let Some(webview) = &view.webview {
                    webview.notify_input_event(servo::InputEvent::EditingAction(
                        servo::ClipboardAction::Copy,
                    ));
                }
            }
            // What Servo's paste key does: the user's paste starts as the key starts it, and
            // Servo's own paste (the page's `paste` event, then `get_text`) is held against it.
            EngineCommand::Paste => {
                if view.webview.is_some() {
                    start_paste(view, &mut self.events);
                }
                if let Some(webview) = &view.webview {
                    webview.notify_input_event(servo::InputEvent::EditingAction(
                        servo::ClipboardAction::Paste,
                    ));
                }
            }
            EngineCommand::ExitFullscreen => {
                // Servo's page leaves it and says so; with nothing fullscreen, nothing to do.
                if let (Some(_), Some(webview)) = (view.fullscreen, &view.webview) {
                    webview.exit_fullscreen();
                }
            }
        }
        Ok(())
    }

    fn pump(&mut self, events: &mut Vec<EngineEvent>) -> PumpStatus {
        let mut deadline: Option<Instant> = None;
        let now = Instant::now();
        // A console window that closed while the loop slept: the summary has no page text.
        self.delegate.flush_console_logs(now);
        self.serve_cookies();
        if self.servo.is_some() && self.failed.is_none() {
            // With a backlog, what Servo has next waits in its own channels.
            if self.events.len() < MAX_EVENTS_PER_PUMP {
                self.spin();
            }
            self.release_closing();
            let now = Instant::now();
            // A smooth scroll that no frame stepped for a while, or that waited for Servo to
            // answer a wheel event for another point (the answers came with the spin), steps
            // now; the runtime is pumped again at the next step's time, and with nothing in
            // flight, no deadline.
            for view in self.views.values_mut() {
                let step = view.scroll.fallback(now);
                view.send(step);
                if let Some(due) = view.scroll.deadline() {
                    deadline = Some(deadline.map_or(due, |d| d.min(due)));
                }
            }
            for view in self.views.values_mut() {
                // Text Servo's own paste did not read in time; a script that did not answer in
                // time: the paste is over, and its files may not have arrived.
                let due = view.paste.as_ref().and_then(|p| match (&p.text, p.script) {
                    (Some((_, until)), _) => Some((*until, None)),
                    (None, Some(until)) => Some((until, Some(p.request))),
                    (None, None) => None,
                });
                match due {
                    Some((until, request)) if until <= now => {
                        view.paste = None;
                        if let Some(request) = request {
                            log::debug!("servo: paste {request:?}: the script did not answer");
                            let outcome = PasteOutcome::Failed;
                            let view = view.id;
                            push(
                                &mut self.events,
                                EngineEvent::PasteOutcome {
                                    view,
                                    request,
                                    outcome,
                                },
                            );
                        }
                    }
                    Some((until, _)) => deadline = Some(deadline.map_or(until, |d| d.min(until))),
                    None => {}
                }
                if let Some(given_up) = view.send_queued(now) {
                    push(&mut self.events, cancelled(view.id, given_up));
                }
                if let (Some(_), Some(load)) = (&view.queued, view.load) {
                    let due = load.deadline();
                    deadline = Some(deadline.map_or(due, |d| d.min(due)));
                }
                let wants = view.frame_ready || view.needs_submit || view.driver.is_waiting();
                if wants && view.visible && view.webview.is_some() && !view.frame_requested {
                    view.frame_requested = true;
                    push(&mut self.events, EngineEvent::FrameReady { view: view.id });
                }
            }
            self.kick_semantic();
            for view in self.views.values() {
                if let Some(due) = view.semantics.deadline() {
                    deadline = Some(deadline.map_or(due, |d| d.min(due)));
                }
            }
        }
        // A held history change has no engine event yet. Without this deadline `pump` returns
        // `Idle` and the change waits for unrelated Servo activity. Closed WebViews are dropped.
        deadline = fold_hold_deadline(
            &mut self.history_hold,
            |id| self.owners.contains_key(id),
            deadline,
        );
        if let Some(due) = self.delegate.console_log_deadline(Instant::now()) {
            deadline = Some(deadline.map_or(due, |d| d.min(due)));
        }
        let count = self.events.len().min(MAX_EVENTS_PER_PUMP);
        events.extend(std::iter::from_fn(|| self.events.pop()).take(count));
        pump_status(self.events.len(), deadline)
    }

    fn present(&mut self, id: ViewId, permit: T::Permit) -> Result<PresentOutcome, EngineError> {
        self.alive()?;
        let view = self.views.get(&id).ok_or(EngineError::UnknownView(id))?;
        if !T::permit_is_for(&permit, id) {
            return Err(EngineError::View {
                view: id,
                message: "a frame permit for another view's target".into(),
            });
        }
        let driver = Rc::clone(&view.driver);
        let spun = driver.is_waiting();
        if spun {
            // The host issues a permit once the last frame's callback has come: the frame
            // Servo waits for starts now, and its content is usually built already.
            driver.start_frame();
            self.spin();
        }
        let ready = {
            let view = self
                .views
                .get_mut(&id)
                .ok_or(EngineError::UnknownView(id))?;
            view.frame_requested = false;
            let epoch = T::permit_epoch(&permit);
            Self::can_show(view, &permit)
                && (view.frame_ready || view.needs_submit || view.presented != Some(epoch))
        };
        if !ready {
            let view = self.views.get(&id).ok_or(EngineError::UnknownView(id))?;
            let outcome = if Self::can_show(view, &permit) {
                PresentOutcome::Unchanged
            } else {
                PresentOutcome::NotReady
            };
            T::dismiss(permit, outcome);
            if spun && !self.events.is_empty() {
                self.waker.wake();
            }
            return Ok(outcome);
        }
        // At a new size this is WebRender's current scene at that size: Servo lays the page
        // out again asynchronously and gives no sign when it has (decision 56).
        let (size, context, previous) = {
            let view = self
                .views
                .get_mut(&id)
                .ok_or(EngineError::UnknownView(id))?;
            let epoch = T::permit_epoch(&permit);
            view.frame_ready = false;
            view.needs_submit = false;
            let previous = view.presented.replace(epoch);
            let size = physical(T::permit_buffer(&permit, view.metrics.buffer()));
            let context = Rc::clone(view.context.as_ref().expect("present found a context"));
            (size, context, previous)
        };
        let paint = self.draw(id, size);
        let view = self.views.get_mut(&id).expect("present checked the view");
        match view.target.deliver(&context, permit) {
            Ok(swap) => {
                // A smooth scroll in flight takes its next step for the next frame.
                let step = view.scroll.frame(Instant::now());
                view.send(step);
                self.account_frame(id, size, paint, swap);
                if spun && !self.events.is_empty() {
                    self.waker.wake();
                }
                Ok(PresentOutcome::Submitted)
            }
            Err(message) => {
                if let Some(view) = self.views.get_mut(&id) {
                    view.presented = previous;
                    view.needs_submit = true;
                }
                Err(EngineError::View { view: id, message })
            }
        }
    }

    fn close_view(&mut self, id: ViewId) {
        let Some(mut view) = self.views.remove(&id) else {
            return;
        };
        if let Some(left) = view.left_fullscreen() {
            push(&mut self.events, left);
        }
        if self.servo_focus == Some(id) {
            self.servo_focus = None;
        }
        match self.release(view) {
            Some(view) => self.closing.push(view),
            None => push(&mut self.events, EngineEvent::ViewClosed { view: id }),
        }
    }

    fn cookie_jar(&self) -> Option<Arc<dyn CookieJar>> {
        Some(Arc::clone(&self.cookie_jar) as Arc<dyn CookieJar>)
    }

    fn shutdown(&mut self) {
        // Every later request of the browser's fetch answers `None` at once.
        self.cookie_requests = None;
        if self.servo.is_some() {
            // The manager holds a Servo clone. Drop it while this runtime still holds one,
            // so it is never the last clone: the crash path below forgets that clone rather
            // than wait for a constellation that will not exit.
            self.user_content.take();
        }
        let Some(servo) = self.servo.take() else {
            return;
        };
        let mut views: Vec<View<T>> = self.views.drain().map(|(_, view)| view).collect();
        views.append(&mut self.closing);
        for view in &mut views {
            view.asked.clear();
            view.popups.clear();
            view.webview = None;
            view.requests.clear();
            view.paste = None;
        }
        self.owners.clear();
        self.history_hold.clear();
        // Navigations in notes not taken in yet are denied with them.
        self.held.clear();
        drop(self.delegate.take());
        if self.failed.is_some() || self.page_crashed {
            // Servo's `Drop` spins until its constellation says it has exited, which neither a
            // lost backend nor, after a page crash, a constellation waiting for the dead
            // script thread's pipelines ever does: leak Servo, and with it every context and
            // lease it may still use, rather than hang the browser's exit.
            log::error!("servo: Servo can't shut down after a crash; leaving it running");
            std::mem::forget(servo);
            std::mem::forget(views);
            // The writer may still commit. Keep the advisory lock until the process exits
            // so another process does not open this profile (decision 54).
            std::mem::forget(self.profile_lock.take());
            self.leaked = true;
            return;
        }
        // Servo shuts down only in `Drop`: it tells the constellation to exit and spins until
        // the constellation, WebGL and paint threads are done, releasing its clones of the
        // rendering contexts. The profile writer joins during that Drop, then the lock below
        // is released.
        drop(servo);
        // Servo never joins its TLS prewarm thread; the process must not exit while it may
        // still seed aws-lc's random generator (`crate::prewarm`).
        self.started.wait(PREWARM_WAIT);
        let mut contexts_leaked = false;
        let mut leases = Vec::new();
        for mut view in views {
            if let Some(context) = view.context.take() {
                match Rc::try_unwrap(context) {
                    Ok(context) => drop(context),
                    Err(context) => {
                        log::error!("servo: a page context outlived Servo; leaking its surface");
                        std::mem::forget(context);
                        std::mem::forget(view);
                        contexts_leaked = true;
                        continue;
                    }
                }
            }
            leases.push(view);
        }
        if let (Some(egl), false) = (self.egl.take(), contexts_leaked) {
            if let Err(error) = egl.terminate() {
                log::warn!("servo: {error}");
            }
        }
        // The leases last: the display is gone, and nothing made from their surfaces is left.
        drop(leases);
        self.profile_lock = None;
        self.events.clear();
    }
}

/// Drops holds for WebViews `live` rejects, then the earliest remaining instant, folded into
/// `deadline`.
fn fold_hold_deadline<K, F>(
    holds: &mut HashMap<K, Instant>,
    mut live: F,
    mut deadline: Option<Instant>,
) -> Option<Instant>
where
    K: Eq + std::hash::Hash,
    F: FnMut(&K) -> bool,
{
    holds.retain(|id, _| live(id));
    for hold in holds.values() {
        deadline = Some(deadline.map_or(*hold, |due| due.min(*hold)));
    }
    deadline
}

/// Starts an extraction when semantics is on and the view has a document. The document
/// generation is the one at the start. One already in flight is followed by another when it
/// ends (`again`). The result carries the extraction's token, so one that a page reset
/// superseded is ignored. Nothing is left due when there is nothing to extract: a due
/// instant would make every pump runnable.
fn begin_extract<T: ServoTarget>(view: &mut View<T>, delegate: &Rc<Delegate>) {
    if !view.semantics.on {
        view.semantics.due = None;
        return;
    }
    let Some(document) = view.document() else {
        view.semantics.due = None;
        return;
    };
    let webview = view.webview.clone();
    let Some(webview) = webview else {
        view.semantics.due = None;
        return;
    };
    if view.semantics.inflight {
        view.semantics.again = true;
        return;
    }
    let token = view.semantics.begin_extract(Instant::now());
    let script = semantic::extraction_script();
    let delegate = Rc::clone(delegate);
    let webview_id = webview.id();
    webview.evaluate_javascript(script, move |result| {
        delegate.script_finished(
            webview_id,
            Tag::Extract { document, token },
            js_outcome(result),
        );
    });
}

/// Asks whether the document is Servo's "unknown content" page (`download::UNKNOWN_CHECK`).
/// Stamped with the document at the start; a result for another is dropped.
fn begin_unknown_check<T: ServoTarget>(view: &mut View<T>, delegate: &Rc<Delegate>) {
    let (Some(webview), Some(document)) = (view.webview.clone(), view.document()) else {
        return;
    };
    if view.crashed {
        return;
    }
    let delegate = Rc::clone(delegate);
    let webview_id = webview.id();
    webview.evaluate_javascript(download::UNKNOWN_CHECK, move |result| {
        delegate.download_finished(webview_id, Scripted::Unknown, document, js_value(result));
    });
}

/// Takes what the download script queued in the document (`download::TAKE`).
fn begin_take<T: ServoTarget>(view: &mut View<T>, delegate: &Rc<Delegate>) {
    let (Some(webview), Some(document)) = (view.webview.clone(), view.document()) else {
        return;
    };
    if view.crashed {
        return;
    }
    view.downloads.taking = true;
    let delegate = Rc::clone(delegate);
    let webview_id = webview.id();
    webview.evaluate_javascript(download::TAKE, move |result| {
        delegate.download_finished(webview_id, Scripted::Take, document, js_value(result));
    });
}

/// The script's value, or a short error with no page text.
fn js_value(result: Result<JSValue, JavaScriptEvaluationError>) -> Result<JSValue, String> {
    result.map_err(|error| format!("{error:?}").chars().take(160).collect())
}

/// Reads and clears the document's dirty flag. At most one check is in flight. The token is
/// the view's `check_token` at the start, so a result from a check that was superseded does
/// not clear the one running now.
fn begin_check<T: ServoTarget>(view: &mut View<T>, delegate: &Rc<Delegate>) {
    if !view.semantics.on || view.semantics.inflight || view.semantics.checking {
        return;
    }
    if view.semantics.started.is_none() {
        return;
    }
    let webview = view.webview.clone();
    let Some(webview) = webview else {
        // Nothing to ask. Leaving `due` set would make every pump runnable.
        view.semantics.due = None;
        return;
    };
    view.semantics.check_token = view.semantics.check_token.wrapping_add(1);
    let token = view.semantics.check_token;
    view.semantics.checking = true;
    view.semantics.checked = Some(Instant::now());
    view.semantics.due = None;
    let script = semantic::dirty_script();
    let delegate = Rc::clone(delegate);
    let webview_id = webview.id();
    webview.evaluate_javascript(script, move |result| {
        delegate.script_finished(webview_id, Tag::Check(token), js_outcome(result));
    });
}

/// The script's value as text, or a short error. A string is kept whole: it is the snapshot
/// JSON. Anything else that succeeded is not formatted: an object can be page data. An error's
/// `Debug` is cut here so the note never holds a stack.
fn js_outcome(result: Result<JSValue, JavaScriptEvaluationError>) -> Result<String, String> {
    match result {
        Ok(JSValue::String(value)) => Ok(value),
        Ok(JSValue::Boolean(value)) => Ok(value.to_string()),
        Ok(JSValue::Undefined | JSValue::Null) => Err("no value".into()),
        Ok(
            JSValue::Number(_)
            | JSValue::Element(_)
            | JSValue::ShadowRoot(_)
            | JSValue::Frame(_)
            | JSValue::Window(_)
            | JSValue::Array(_)
            | JSValue::Object(_),
        ) => Err("unexpected value".into()),
        Err(error) => Err(format!("{error:?}").chars().take(160).collect()),
    }
}

/// Parses an extraction and pushes the snapshot. A failure is a debug line with a short head
/// of the JSON or the error, contained like console text, and nothing else: the snapshot is
/// page data.
fn deliver_snapshot(
    events: &mut Events,
    view: ViewId,
    document: DocumentGeneration,
    result: Result<String, String>,
) {
    match result {
        Ok(json) => match sighurt_semantic::parse(&json, document) {
            Ok(snapshot) => push(
                events,
                EngineEvent::SemanticsChanged {
                    view,
                    snapshot: Box::new(snapshot),
                },
            ),
            Err(error) => {
                let (error, head) = (contained(&error.to_string(), 240), contained(&json, 120));
                log::debug!("semantic snapshot dropped: {error}; {head}");
            }
        },
        Err(message) => {
            let head = contained(&message, 160);
            log::debug!("semantic extraction failed: {head}");
        }
    }
}

/// What `pump` returns once the events for this call have been handed over.
fn pump_status(remaining: usize, deadline: Option<Instant>) -> PumpStatus {
    match (remaining, deadline) {
        (0, None) => PumpStatus::Idle,
        (0, deadline) => PumpStatus::Pending { deadline },
        _ => PumpStatus::Pending { deadline: None },
    }
}

/// Starts the user's paste in `view` (its paste key's, or `page.paste`), unless one is in flight:
/// asks the browser for `Service::Paste { files: true }` and holds Servo's own read against it.
fn start_paste<T: ServoTarget>(view: &mut View<T>, events: &mut Events) {
    if view.paste.is_some() {
        return;
    }
    let service = Service::Paste {
        selection: Selection::Clipboard,
        limit: MAX_PASTE,
        files: true,
    };
    // The document the files may go to, as the request names it now.
    let expect = Expect::of(view.origin(), view.navigator.url());
    let asked = expect.and_then(|expect| {
        let (request, document) = ask(view, events, service, Pending::Paste)?;
        Some(Paste::new(request, document, expect))
    });
    if let Some(paste) = asked {
        log::debug!("servo: a paste starts as paste {:?}", paste.request);
        view.paste = Some(paste);
    }
}

/// Asks the browser for `service` for `view`'s committed document, waiting as `pending`. `None`
/// (refused: Servo's request object, dropped, answers "no") without a document or beyond
/// [`MAX_REQUESTS`].
fn ask<T: ServoTarget>(
    view: &mut View<T>,
    events: &mut Events,
    service: Service,
    pending: Pending,
) -> Option<(RequestId, DocumentGeneration)> {
    let document = view.document()?;
    if view.requests.len() >= MAX_REQUESTS {
        return None;
    }
    let request = RequestId::next();
    view.requests.push((request, pending));
    let origin = match service {
        Service::Permission(_) => None,
        _ => view.origin(),
    };
    push(
        events,
        EngineEvent::ServiceRequested(ServiceRequest {
            id: request,
            view: view.id,
            document,
            origin,
            service,
        }),
    );
    Some((request, document))
}

/// What a clipboard read Servo makes asks the browser: with no paste in flight, a clipboard read
/// of text, as it always was; with one, nothing (the read is held against the paste). A read is
/// never a paste, so it never gets files.
fn page_read(paste_in_flight: bool) -> Option<Service> {
    (!paste_in_flight).then(|| Service::ClipboardRead {
        selection: Selection::Clipboard,
        mime_types: vec![TEXT_PLAIN.into()],
        limit: CLIPBOARD_LIMIT,
    })
}

/// The user's paste in `view` was answered with `result`: text for Servo's own read (now, or
/// when it comes within [`PASTE_TEXT_WAIT`]), or files through the paste script, in the
/// document the paste was for. Servo's own read gets nothing then: its paste carries only
/// text.
fn pasted<T: ServoTarget>(
    view: &mut View<T>,
    events: &mut Events,
    delegate: &Rc<Delegate>,
    request: RequestId,
    result: ServiceResult,
) {
    // The view's document now, for the adapter's own check of the files' document.
    let current = view.document().filter(|_| !view.crashed);
    let Some(paste) = view
        .paste
        .as_mut()
        .filter(|p| p.request == request && !p.answered)
    else {
        return;
    };
    paste.answered = true;
    let held = paste.read.is_some();
    match &result {
        Ok(ServiceReply::Paste(Pasted::Files(files))) => {
            log::debug!(
                "servo: paste {request:?}: {} files (read held: {held})",
                files.len()
            )
        }
        Ok(_) => log::debug!("servo: paste {request:?}: text (read held: {held})"),
        Err(error) => log::debug!(
            "servo: paste {request:?}: {} (read held: {held})",
            error.kind()
        ),
    }
    match result {
        Ok(ServiceReply::Paste(Pasted::Text(text))) => match paste.read.take() {
            Some(read) => {
                read.success(text);
                view.paste = None;
            }
            None => paste.text = Some((text, Instant::now() + PASTE_TEXT_WAIT)),
        },
        Ok(ServiceReply::Paste(Pasted::Files(files))) => {
            if let Some(read) = paste.read.take() {
                read.failure("the paste carries files".into());
            }
            let document = paste.document;
            // The adapter's own check first; the script checks again, in the page's realm,
            // against the document of the key.
            let script = paste.files_script(current, &files);
            drop(files);
            let (Some(webview), Some(script)) = (view.webview.as_ref(), script) else {
                view.paste = None;
                let outcome = PasteOutcome::Gone;
                let view = view.id;
                push(
                    events,
                    EngineEvent::PasteOutcome {
                        view,
                        request,
                        outcome,
                    },
                );
                return;
            };
            let delegate = Rc::clone(delegate);
            let webview_id = webview.id();
            webview.evaluate_javascript(&script, move |result| {
                delegate.script_finished(webview_id, Tag::Paste(document), js_outcome(result));
            });
            if let Some(paste) = view.paste.as_mut() {
                paste.script = Some(Instant::now() + sighurt_semantic::paste::SCRIPT_WAIT);
            }
        }
        result => {
            if let Some(read) = paste.read.take() {
                let error = result.err().map_or("not a paste", |e| e.kind());
                read.failure(error.into());
            }
            view.paste = None;
        }
    }
}

/// Completes Servo's request object with the browser's answer.
fn resolve(pending: Pending, result: ServiceResult) {
    match (pending, result) {
        (Pending::ClipboardRead(request), Ok(ServiceReply::Clipboard(data))) => {
            match String::from_utf8(data.data) {
                Ok(text) => request.success(text),
                Err(_) => request.failure("the clipboard text isn't UTF-8".into()),
            }
        }
        (Pending::ClipboardRead(request), Err(error)) => request.failure(error.to_string()),
        (Pending::Permission(request), Ok(ServiceReply::Done)) => request.allow(),
        (Pending::Ask(held), result) => held.resolve(result),
        (Pending::Files(mut picker), Ok(ServiceReply::Files(paths))) => {
            picker.select(&paths);
            picker.submit();
        }
        // Anything else is a refusal (or, for a clipboard write, nothing to complete):
        // dropping Servo's request object answers it "no".
        _ => {}
    }
}

/// Servo has no top layer. This user stylesheet makes `<dialog>.showModal()` cover the page.
/// The UA rule already sets `position: fixed` on `dialog:modal`; repeating it here is the same
/// origin and importance as an author `position`, so the author wins and the dialog leaves the
/// top. `z-index` stays `!important`. Servo never generates a `::backdrop` box, so a backdrop
/// rule would not dim the page. A `box-shadow` dim is left out until a click on the dialog in
/// `experiments/servo-input/pages/modal.html` shows it does not take the hit target.
const DIALOG_USER_CSS: &str = "\
dialog:modal { z-index: 2147483647 !important; }
";

/// Preferences servoshell turns on with `--enable-experimental-web-platform-features`.
///
/// Servo 0.7, `ports/servoshell/prefs.rs` `EXPERIMENTAL_PREFS`, at the published crate's
/// commit `aac43a3f31a259f04a574f5ec4e959c943ad7cc7`. Each is a bool field Servo leaves
/// false. Copy it again from that list when Servo is upgraded;
/// `experimental_preferences_are_documented` checks the docs name every one.
/// `layout_grid_enabled` is not in this set; the baseline below turns it on by itself.
const EXPERIMENTAL_PREFS: &[&str] = &[
    "dom_async_clipboard_enabled",
    "dom_exec_command_enabled",
    "dom_fontface_enabled",
    "dom_indexeddb_enabled",
    "dom_intersection_observer_enabled",
    "dom_navigator_protocol_handlers_enabled",
    "dom_notification_enabled",
    "dom_offscreen_canvas_enabled",
    "dom_permissions_enabled",
    "dom_sanitizer_enabled",
    "dom_storage_manager_api_enabled",
    "dom_webgl2_enabled",
    "dom_webgpu_enabled",
    "layout_css_ellipse_corners_enabled",
    "layout_css_progress_function_enabled",
    "layout_columns_enabled",
    "layout_container_queries_enabled",
    "layout_variable_fonts_enabled",
];

/// Servo's preferences: its defaults with the changes the old `sig-servo` made, for the
/// reasons its README records (`gpui-baseline:sighurt-engine-servo/README.md`), then the
/// experimental set when asked, then `preferences` last so one feature can be set on its own.
fn preferences(config: &ServoConfig) -> Preferences {
    let mut prefs = Preferences::default();
    prefs.user_agent = match config.user_agent.as_deref() {
        Some(agent) => agent.to_owned(),
        None => firefox_user_agent(&prefs.user_agent),
    };
    // Web platform features common sites use. Several were off by default in Servo 0.5;
    // setting them keeps that set on 0.7 even where a default has flipped. Without grid,
    // sites like mozilla.org and theguardian.com lose their layout.
    prefs.dom_exec_command_enabled = true;
    prefs.dom_fontface_enabled = true;
    prefs.dom_indexeddb_enabled = true;
    prefs.dom_offscreen_canvas_enabled = true;
    prefs.dom_permissions_enabled = true;
    prefs.dom_storage_manager_api_enabled = true;
    prefs.dom_webgl2_enabled = true;
    prefs.dom_intersection_observer_enabled = true;
    // `document.adoptedStyleSheets` and constructed style sheets, which pages made of web
    // components style themselves with: without it archive.org is a blank page under its
    // header and github.com's home page script stops at its first line. Off in Servo, and
    // off here while it panicked Servo 0.5's layout (microsoft.com); on 0.7 it did not once in
    // the 40-site corpus and ten more sites (6 December 2026, decision 180). A preference can
    // turn it off.
    prefs.dom_adoptedstylesheet_enabled = true;
    prefs.layout_columns_enabled = true;
    prefs.layout_container_queries_enabled = true;
    prefs.layout_grid_enabled = true;
    prefs.layout_variable_fonts_enabled = true;
    // On by default. Servo 0.5 spun on reddit.com and microsoft.com (fixed in
    // servo/servo#47693). On 0.7, bench/compat one rep each (2026-10-21, louise-pc): with it
    // off, reddit-rust 1.74s CPU / 16 frames, microsoft 9.39s / 44, github-servo 2.42s / 7;
    // with it on, reddit-rust 3.27s / 411, microsoft 9.52s / 53, github-servo 2.66s / 38.
    // All six classified OK. None spun, so the baseline turns it on. A preference can turn
    // it off. Web animations (`Element.animate`) and `requestIdleCallback` are not in the
    // experimental set; only the first has a preference (`dom_web_animations_enabled`).
    //
    // Off, and not in the experimental set, so the flag does not turn it back on: a page's
    // shared worker never exits, so Servo can't shut down (x.com) and the browser's exit would
    // wait forever on it (M0, open problem 5).
    prefs.dom_sharedworker_enabled = false;
    // With Servo's default of 3, parallel styling races and panics a style thread on
    // developer.mozilla.org in ~40% of loads (14 of 36), and the page stops rendering. With 2 it
    // didn't happen in 30 loads. A preference can set it afterwards.
    prefs.layout_threads = 2;
    if config.experimental_features {
        for name in EXPERIMENTAL_PREFS {
            prefs.set_value(name, PrefValue::Bool(true));
        }
    }
    for (name, value) in &config.preferences {
        prefs.set_value(name, pref_value(value));
    }
    prefs
}

/// `value` as Servo's `PrefValue`. The core has already checked the type.
fn pref_value(value: &ServoPreference) -> PrefValue {
    match value {
        ServoPreference::Bool(value) => PrefValue::Bool(*value),
        ServoPreference::Int(value) => PrefValue::Int(*value),
        ServoPreference::Uint(value) => PrefValue::UInt(*value),
        ServoPreference::String(value) => PrefValue::Str(value.clone()),
        ServoPreference::Rgba(value) => PrefValue::from(*value),
    }
}

/// Servo's user agent with its `Servo/<version>` token replaced by Firefox's `Gecko/20100101`.
/// Servo 0.7's default claims Firefox 153 and still includes a `Servo/` token. Some sites turn
/// away a user agent that isn't exactly Firefox's: web.whatsapp.com asks for "Firefox 115+"
/// instead of showing its login.
fn firefox_user_agent(servo: &str) -> String {
    let tokens = servo.split(' ').map(|token| {
        if token.starts_with("Servo/") {
            "Gecko/20100101"
        } else {
            token
        }
    });
    tokens.collect::<Vec<_>>().join(" ")
}

/// Takes `{dir}/lock` for this process's Servo. The directory itself is mode 0700 before
/// Servo reads it; parent directories are left as they are. `None` if the directory can't be
/// made or restricted, or another process holds the lock: Servo then runs without a profile
/// rather than race the other's writes.
fn lock_profile(dir: &Path) -> Option<File> {
    if let Err(error) = std::fs::create_dir_all(dir) {
        log::warn!("servo: no profile: cannot use {}: {error}", dir.display());
        return None;
    }
    let mut perms = match std::fs::metadata(dir) {
        Ok(meta) => meta.permissions(),
        Err(error) => {
            log::warn!("servo: no profile: cannot use {}: {error}", dir.display());
            return None;
        }
    };
    perms.set_mode(0o700);
    if let Err(error) = std::fs::set_permissions(dir, perms) {
        log::warn!(
            "servo: no profile: cannot restrict {}: {error}",
            dir.display()
        );
        return None;
    }
    let file = match File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("lock"))
    {
        Ok(file) => file,
        Err(error) => {
            log::warn!("servo: no profile: cannot use {}: {error}", dir.display());
            return None;
        }
    };
    match file.try_lock() {
        Ok(()) => Some(file),
        Err(TryLockError::WouldBlock) => {
            log::warn!(
                "servo: no profile: another process uses {}; nothing is read or saved",
                dir.display()
            );
            None
        }
        Err(TryLockError::Error(error)) => {
            log::warn!("servo: no profile: cannot lock {}: {error}", dir.display());
            None
        }
    }
}

/// Servo's event-loop waker, waking the owner loop through the engine waker.
#[derive(Clone)]
struct Waker(EngineWaker);

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        self.0.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read Servo makes with no paste in flight is a clipboard read of text, never a paste;
    /// with one in flight it asks nothing (it is held against the paste).
    #[test]
    fn a_read_is_never_a_paste() {
        match page_read(false) {
            Some(Service::ClipboardRead { mime_types, .. }) => {
                assert_eq!(mime_types, [TEXT_PLAIN])
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(page_read(true), None);
    }

    #[test]
    fn user_agent_is_firefox() {
        assert_eq!(
            firefox_user_agent(
                "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Servo/0.5.0 Firefox/140.0"
            ),
            "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0"
        );
        let default = firefox_user_agent(&Preferences::default().user_agent);
        assert!(default.contains(" Gecko/20100101 Firefox/"), "{default}");
        assert_eq!(preferences(&ServoConfig::default()).user_agent, default);
        // The executable's, as it is, unless a preference overrides it afterwards.
        let agent = "Mozilla/5.0 (X11; Linux x86_64) Sighurt/0.1";
        let config = ServoConfig {
            user_agent: Some(agent.into()),
            ..ServoConfig::default()
        };
        assert_eq!(preferences(&config).user_agent, agent);
        let config = ServoConfig {
            user_agent: Some(agent.into()),
            preferences: vec![(
                "user_agent".into(),
                ServoPreference::String("FromPref".into()),
            )],
            ..ServoConfig::default()
        };
        assert_eq!(preferences(&config).user_agent, "FromPref");
    }

    #[test]
    fn smooth_scrolling_is_off_unless_configured() {
        assert!(!ServoConfig::default().smooth_scroll);
    }

    #[test]
    fn experimental_features_set_servos_experimental_preferences() {
        let off = preferences(&ServoConfig::default());
        assert!(off.dom_intersection_observer_enabled);
        assert!(!off.dom_async_clipboard_enabled);
        assert!(off.dom_adoptedstylesheet_enabled);
        assert!(!off.dom_web_animations_enabled);
        assert!(off.layout_grid_enabled);
        assert!(off.dom_indexeddb_enabled);
        assert!(!off.dom_sharedworker_enabled);
        assert_eq!(off.layout_threads, 2);

        let on = preferences(&ServoConfig {
            experimental_features: true,
            ..ServoConfig::default()
        });
        for name in EXPERIMENTAL_PREFS {
            assert_eq!(on.get_value(name), PrefValue::Bool(true), "{name}");
        }
        // Not in servoshell's set, so the flag leaves them as the baseline did.
        assert!(on.dom_adoptedstylesheet_enabled);
        assert!(!on.dom_web_animations_enabled);
        assert!(!on.dom_sharedworker_enabled);
        assert_eq!(on.layout_threads, 2);

        let config = ServoConfig {
            experimental_features: true,
            preferences: vec![
                (
                    "dom_intersection_observer_enabled".into(),
                    ServoPreference::Bool(false),
                ),
                (
                    "dom_adoptedstylesheet_enabled".into(),
                    ServoPreference::Bool(false),
                ),
                (
                    "dom_web_animations_enabled".into(),
                    ServoPreference::Bool(true),
                ),
                ("layout_threads".into(), ServoPreference::Int(4)),
                ("layout_grid_enabled".into(), ServoPreference::Bool(false)),
            ],
            ..ServoConfig::default()
        };
        let prefs = preferences(&config);
        assert!(!prefs.dom_intersection_observer_enabled);
        assert!(!prefs.dom_adoptedstylesheet_enabled);
        assert!(prefs.dom_web_animations_enabled);
        assert_eq!(prefs.layout_threads, 4);
        assert!(!prefs.layout_grid_enabled);
        assert!(!prefs.dom_sharedworker_enabled);
    }

    #[test]
    fn experimental_preferences_are_documented() {
        let readme = include_str!("../README.md");
        let config = include_str!("../../../crates/sighurt-core/src/default-config.toml");
        for name in EXPERIMENTAL_PREFS {
            assert!(
                readme.contains(name),
                "{name} missing from the engine README"
            );
            assert!(
                config.contains(name),
                "{name} missing from default-config.toml"
            );
        }
    }

    /// Servo's constellation can't be killed from outside, so this reports its loss the way
    /// Servo does, through `ServoDelegate::notify_error`, to a real Servo. (Servo initializes
    /// once per process: this is the only unit test that builds one.)
    #[test]
    fn losing_servos_backend_fails_the_runtime_once() {
        use servo::{ServoDelegate, ServoError};
        use sighurt_api::engine::EngineCommand;

        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let mut runtime: ServoRuntime =
            ServoRuntime::new(ServoConfig::default(), EngineWaker::new(|| {}));
        let mut events = Vec::new();
        assert_eq!(runtime.pump(&mut events), PumpStatus::Idle);
        assert!(events.is_empty());

        runtime
            .delegate
            .notify_error(ServoError::LostConnectionWithBackend);
        runtime.pump(&mut events);
        assert!(
            matches!(events[..], [EngineEvent::RuntimeFailed { .. }]),
            "{events:?}"
        );
        events.clear();
        runtime.pump(&mut events);
        assert!(events.is_empty(), "reported once");
        let command = runtime.command(ViewId::next(), EngineCommand::Stop);
        assert!(
            matches!(command, Err(EngineError::Runtime(_))),
            "{command:?}"
        );
        // A failed Servo is leaked, not waited on: shutting down returns.
        runtime.shutdown();
        assert!(runtime.diagnostics().leaked);
        runtime.shutdown();
        assert!(matches!(
            runtime.command(ViewId::next(), EngineCommand::Stop),
            Err(EngineError::Runtime(_))
        ));
    }

    #[test]
    fn a_held_history_change_wakes_at_the_earliest_live_deadline() {
        let due = Instant::now() + Duration::from_millis(100);
        let later = due + Duration::from_secs(5);
        let sooner = due - Duration::from_millis(40);
        let mut holds =
            std::collections::HashMap::from([(1u64, later), (2u64, due), (3u64, sooner)]);
        let deadline = fold_hold_deadline(&mut holds, |id| *id != 3, None);
        assert_eq!(deadline, Some(due));
        assert_eq!(holds.len(), 2, "a closed WebView's hold is dropped");
        assert!(matches!(
            pump_status(0, deadline),
            PumpStatus::Pending { deadline: Some(got) } if got == due
        ));
        let earlier = due - Duration::from_millis(10);
        let folded = fold_hold_deadline(&mut holds, |_| true, Some(earlier));
        assert_eq!(folded, Some(earlier));
        holds.clear();
        assert_eq!(fold_hold_deadline(&mut holds, |_| true, None), None);
        assert!(matches!(pump_status(0, None), PumpStatus::Idle));
        assert!(matches!(
            pump_status(1, Some(due)),
            PumpStatus::Pending { deadline: None }
        ));
    }

    #[test]
    fn a_second_process_gets_no_profile() {
        let dir = std::env::temp_dir().join(format!("sighurt-profile-{}", std::process::id()));
        let first = lock_profile(&dir).expect("the first lock");
        // Another open file description conflicts like another process would.
        assert!(lock_profile(&dir).is_none());
        drop(first);
        assert!(lock_profile(&dir).is_some(), "free again once released");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replaceable_events_keep_only_the_latest_per_view_in_place() {
        let (a, b) = (ViewId::next(), ViewId::next());
        let mut events = Events::default();
        push(
            &mut events,
            EngineEvent::TitleChanged {
                view: a,
                title: Some("1".into()),
            },
        );
        push(&mut events, EngineEvent::ViewReady { view: a });
        push(
            &mut events,
            EngineEvent::TitleChanged {
                view: b,
                title: Some("b".into()),
            },
        );
        push(
            &mut events,
            EngineEvent::TitleChanged {
                view: a,
                title: Some("2".into()),
            },
        );
        push(&mut events, EngineEvent::ViewReady { view: a });
        let got: Vec<_> = std::iter::from_fn(|| events.pop()).collect();
        assert_eq!(
            got,
            [
                EngineEvent::ViewReady { view: a },
                EngineEvent::TitleChanged {
                    view: b,
                    title: Some("b".into())
                },
                EngineEvent::TitleChanged {
                    view: a,
                    title: Some("2".into())
                },
                EngineEvent::ViewReady { view: a },
            ]
        );
    }
}
