//! The WPE runtime: one per process, serving every WPE view behind `EngineRuntime`.
//!
//! The default target is the host's lease and frame permit. [`Offscreen`](crate::Offscreen) is
//! the other: any [`CpuTarget`](sighurt_api::present::CpuTarget), with no Wayland connection.
//! WebKit then renders shared-memory frames, and each one is copied into the lent frame only
//! when `present` holds a permit. A frame is acknowledged when it is presented or discarded, so
//! withholding permits is what bounds WebKit's rendering.
//!
//! WebKit runs its pages in its own web and network processes; that is WebKit's architecture,
//! not Sighurt IPC. Its UI-process side lives here, on the owner thread: GLib's default context
//! ([`GlibLoop`]), Sighurt's WPE platform ([`Display`], one [`View`] per page) and the presenter
//! ([`Wayland`]). The first view decides the transport: DMA-BUF when the compositor offers
//! `zwp_linux_dmabuf_v1` version 4 with a DRM device WebKit can render on, shared memory
//! otherwise (or with [`WpeConfig::force_shm`]); WebKit's web processes learn it from the
//! primary display when they start.
//!
//! [`WpeRuntime::new`] opens WebKit's library ([`ffi::load`]: nothing of WebKit is mapped
//! before), keeps JavaScriptCore in this process off signals (decision 66) and takes GLib's
//! default context, whose watch thread wakes the owner through the [`EngineWaker`] (decision
//! 64). The views share a `WebKitWebContext` made with the first and ended with the last, so no
//! web process outlives the last WPE page (`WebContext`; decision 84).
//!
//! WebKit's callbacks only record notes ([`crate::view`]), which each runtime entry turns into
//! events after WebKit returns. A crashed web process is `ViewFailed`: the view stays, and a
//! reload or navigation starts a new process. A broken connection to the compositor on the
//! presenter's queue is `RuntimeFailed`, after which every call fails.
//!
//! A link or a GET form the user clicked in a page (WebKit's user-gesture flag and navigation
//! type, `view::asks`) is held as WebKit's policy decision and asked about with
//! `NavigationRequested` for the committed document, at most [`view::MAX_HELD`] per view (beyond
//! them, or before a document commits, it goes ahead). The browser's `AnswerNavigation` uses or
//! ignores it; a new document, a crash, closing the view and shutdown ignore what is still held.
//! `RUST_LOG=sighurt_engine_wpe::timing=debug` logs how long each waited ([`TIMING`]).
//!
//! A navigation to an address WebKit doesn't load (`mailto:`, `tel:`, a custom scheme) is
//! refused in WebKit. The browser's own request for it fails; the page's goes to the browser
//! (`OpenRequested` in the current view), whose activation rule decides whether it reaches the
//! desktop (`sighurt_core::actions`) and tells the user when it doesn't. The browser's request that WebKit
//! never starts ends with `NavigationFailed`: refused, stopped, or gone nowhere (see
//! [`crate::navigation`]).
//!
//! WebKit paces animations with the display's screen ([`crate::screen`]): the runtime gives its
//! observer the refresh rate of the outputs the views' windows are on (the lease's, 60 Hz
//! without one), read again at every pump before WebKit's context runs, so a window that moved
//! to another output changes the rate whether or not anything paints; the observer ticks in the
//! owner's GLib dispatch, and the runtime ends it at shutdown, before the display is dropped.
//!
//! Semantics stay off until `SetSemantics`. While on, the extraction script runs in the isolated
//! world `sighurt` after a commit, when loading ends, after an action, and at least 250 ms after
//! that world's `MutationObserver` posts a change. An extraction is stamped with the document at
//! its start and dropped when that document or the view is gone. At most one extraction is in
//! flight per view. Action scripts are not logged: `SetValue` carries plaintext.
//!
//! The profile (cookies, storage, caches) is a persistent `WebKitNetworkSession` in the
//! configured directory, held with `{profile}/lock` for the runtime's life; a second process
//! that finds it locked, or no directory, gets an ephemeral session. A persistent session
//! stores non-session cookies in `{profile}/cookies.sqlite`, accepts no third-party cookies
//! and keeps HTTP credentials in memory. [`WpeConfig::user_agent`] replaces WebKit's user
//! agent in every view's settings. The browser's own fetches (`page.save`) ask
//! [`EngineRuntime::cookie_jar`], which `pump` answers from the session's cookie manager
//! ([`crate::cookies`]); before the first view there is no session, and no cookie.
//!
//! [`EngineRuntime::shutdown`] closes every view (WebKit's view, its buffers and our
//! `wl_buffer`s, our surface proxy and SHM buffers, then the lease), lets GLib finish WebKit's
//! teardown, and drops the session, the display and presenter, and GLib's context, in that
//! order. A runtime dropped without it is shut down then, with an error logged.
//!
//! Must not own: tabs, routing or history policy (the core), surfaces (the host), process-wide
//! setup other than WebKit's own (the executable).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_uint, c_void, CString};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glib::prelude::*;
use glib::translate::*;
use sighurt_api::engine::{
    EngineCapabilities, EngineCommand, EngineError, EngineRuntime, EngineWaker, FindCommand,
    PresentOutcome, PumpStatus, ViewOptions,
};
use sighurt_api::events::{Cursor, EngineEvent, NavigationError, OpenDisposition, PasteOutcome};
use sighurt_api::geometry::{Metrics, SurfaceRect};
use sighurt_api::ids::{DocumentGeneration, LayoutEpoch, NavigationId, RequestId, ViewId};
use sighurt_api::input::{
    ButtonState, FocusEvent, InputKind, PointerEvent, TextInputState, TextPurpose,
};
use sighurt_api::services::{
    DownloadSource, Pasted, Selection, Service, ServiceReply, ServiceRequest, ServiceResult,
    MAX_PASTE,
};
use sighurt_wayland::TargetLease;

use crate::clipboard::{self, ClipboardCall};
use crate::cookies::{self, CookieRequest, WpeCookieJar};
use crate::download::{self, Fact, Transfer};
use crate::ffi;
use crate::glib_loop::GlibLoop;
use crate::ime::Ime;
use crate::input::Input;
use crate::navigation::Commit;
use crate::platform::{Buffer, Call, Display, View};
use crate::present::{self, BufferKey, PresentStats, Wayland};
use crate::screen::{VblankStats, DEFAULT_REFRESH_MHZ};
use crate::semantic::{self, Tag};
use crate::target::WpeTarget;
use crate::view::{self, Answer, Note, Page, PendingDamage, RequestKind, Shared, Shown, TextInput};

/// What the WPE engine supports, for the executable's registry before the runtime exists.
pub const CAPABILITIES: EngineCapabilities = EngineCapabilities {
    history_traversal: true,
    text_input: true,
    accessibility: false,
    screenshots: false,
    find_in_page: true, // the total only: WebKit's signals don't say which match is selected
    page_zoom: true,
    pointer_lock: false,
    native_popups: false,
    process_per_view: true,
    semantics: true,
    site_data: sighurt_api::engine::SiteDataKinds::NONE,
    fullscreen: true,
    hints: true,
    copy: true,
    paste: true,
    reload_bypass_cache: true,
};

/// The `log` target of the timing lines: `RUST_LOG=sighurt_engine_wpe::timing=debug`.
pub const TIMING: &str = "sighurt_engine_wpe::timing";

/// The screen's size (logical pixels) when the first view opens before it has any room.
const FALLBACK_SCREEN: (i32, i32) = (1280, 720);

/// The most clipboard text a page reads.
const CLIPBOARD_LIMIT: usize = 4 << 20;

/// Whether a WPE runtime was started in this process: WebKit's UI-process state is global and
/// the display is its primary one, so there is one.
static STARTED: AtomicBool = AtomicBool::new(false);

/// What the executable decides for the WPE runtime.
#[derive(Clone, Debug, Default)]
pub struct WpeConfig {
    /// WebKit's profile directory (`{data_dir}/sighurt/wpe` in `sig`): non-session cookies in
    /// `cookies.sqlite`, storage, and caches under `cache/`. `None` keeps nothing. The
    /// directory is mode 0700 while this runtime holds it.
    pub profile: Option<PathBuf>,
    /// What WebKit's requests send and its pages see as the user agent, instead of WebKit's own.
    pub user_agent: Option<String>,
    /// Shared memory even where DMA-BUF works: the fallback path, for testing it.
    pub force_shm: bool,
    /// Lets JavaScriptCore in this process install its signal handlers, as WebKit does by
    /// default: only to reproduce the clash it causes (experiments/wpe-coexist). Never in `sig`.
    pub jsc_signal_handlers: bool,
}

/// How WebKit's frames reach the compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// WebKit's GPU buffers, attached as they are: no CPU copy.
    Dmabuf,
    /// WebKit's shared-memory frames, copied once into ours: the diagnosed fallback.
    Shm,
}

/// What the runtime can tell about itself.
#[derive(Clone, Debug, Default)]
pub struct Diagnostics {
    pub transport: Option<Transport>,
    /// The DRM render node WebKit renders on, with DMA-BUF.
    pub device: Option<String>,
    /// That device's kernel driver ("nvidia", "amdgpu", ...).
    pub driver: Option<String>,
    /// DMA-BUF format and modifier pairs the compositor imports on that device.
    pub formats: usize,
    pub present: PresentStats,
    /// DMA-BUF imports the compositor refused.
    pub failed_imports: u64,
    /// Times GLib's context dispatched sources.
    pub glib_dispatches: u64,
    /// Frames of an old geometry, dropped as stale.
    pub stale_frames: u64,
    /// Frames one pixel off the host's buffer size in a dimension, shown anyway: WebKit floors
    /// `logical × scale` where the host rounds half away from zero, and the host's viewport
    /// scales the buffer to the logical size whatever its size.
    pub rounded_frames: u64,
    /// Open views.
    pub views: usize,
    /// Navigations the views' pages asked for that wait for the browser's answer.
    pub asked: usize,
    /// The profile in use, or `None`: none was configured, or another process holds it.
    pub profile: Option<PathBuf>,
    /// The longest and the total time `present` took for submitted frames.
    pub max_present: Duration,
    pub total_present: Duration,
    /// Frames WebKit handed over, including ones still held for a permit.
    pub produced: u64,
    /// The longest and the total time a CPU-target copy took. The Wayland path's copy is part
    /// of `total_present` and is not split out.
    pub max_copy: Duration,
    pub total_copy: Duration,
    /// The target has no Wayland connection: every frame is a shared-memory copy.
    pub offscreen: bool,
    /// Set in this process when the first view opened, just before WebKit starts its processes,
    /// which inherit the environment. `None` when unset. Servo sets one of them only while it
    /// makes a context, on the same thread, and restores it.
    pub libgl_always_software: Option<String>,
    pub dri_prime: Option<String>,
    /// The vblank observer WebKit paces animations with (see [`crate::screen`]).
    pub vblank: VblankStats,
    /// The rate it ticks at (mHz): the output's. WebKit is told 60 Hz ([`crate::screen`]).
    pub refresh_mhz: Option<u32>,
}

impl Diagnostics {
    /// Frames submitted to the compositor.
    pub fn frames(&self) -> u64 {
        self.present.dmabuf_frames + self.present.shm_copies
    }

    /// How WebKit's pages reach the screen, for the browser's diagnostics: "WebKit, DMA-BUF on
    /// DEVICE (DRIVER)", or the shared-memory fallback, which copies every frame.
    pub fn renderer(&self) -> Option<String> {
        Some(match self.transport? {
            Transport::Dmabuf => format!(
                "WebKit, DMA-BUF on {} ({})",
                self.device.as_deref().unwrap_or("?"),
                self.driver.as_deref().unwrap_or("?")
            ),
            Transport::Shm if self.offscreen => {
                "WebKit, shared memory, no display: one CPU copy per frame".into()
            }
            Transport::Shm => "WebKit, SHARED-MEMORY FALLBACK: one CPU copy per frame".into(),
        })
    }
}

/// The display and presenter, made with the first view.
struct Platform {
    wayland: Option<Wayland>,
    display: Display,
    session: glib::Object,
    /// The views' web context, while there are views.
    context: Option<WebContext>,
    /// Our handlers on WebKit's objects that may outlive the runtime (WebKit may hold them
    /// after we drop ours), disconnected at shutdown.
    handlers: Vec<(glib::Object, glib::SignalHandlerId)>,
    transport: Transport,
    device: Option<String>,
    driver: Option<String>,
    formats: usize,
}

/// The WPE engine's runtime. See the module documentation.
///
/// `T` defaults to the Wayland host's [`TargetLease`]. [`crate::Offscreen`] is any
/// [`CpuTarget`](sighurt_api::present::CpuTarget), with no display connection.
pub struct WpeRuntime<T: WpeTarget = TargetLease> {
    config: WpeConfig,
    waker: EngineWaker,
    glib: Option<GlibLoop>,
    platform: Option<Platform>,
    pages: HashMap<ViewId, Page<T>>,
    /// The downloads WebKit transfers, by the request that started each. They outlive their
    /// views.
    downloads: HashMap<RequestId, Transfer>,
    inbox: Shared,
    events: Vec<EngineEvent>,
    /// Our DMA-BUF `wl_buffer`s the compositor holds, with the WebKit buffer to release.
    in_flight: HashMap<BufferKey, (ViewId, Buffer)>,
    stats: PresentStats,
    stale_frames: u64,
    rounded_frames: u64,
    max_present: Duration,
    total_present: Duration,
    produced: u64,
    max_copy: Duration,
    total_copy: Duration,
    libgl_always_software: Option<String>,
    dri_prime: Option<String>,
    /// The refresh rate (mHz) the display's screen has been given.
    refresh_mhz: u32,
    scripts: Vec<(ViewId, Result<String, String>)>,
    /// The view whose page last got a click or key press: the one the clipboard acts for.
    last_input: Option<ViewId>,
    profile: Option<PathBuf>,
    /// Held while the profile is in use.
    profile_lock: Option<File>,
    failed: Option<String>,
    shut_down: bool,
    /// The cookie jar the browser's own fetches ask, and the requests it sends (answered in
    /// `pump`); the queue is dropped at shutdown.
    cookie_jar: Arc<WpeCookieJar>,
    cookie_requests: Option<Receiver<CookieRequest>>,
}

impl<T: WpeTarget> WpeRuntime<T> {
    /// Starts the runtime on the owner thread: loads WPE WebKit's library ([`ffi::load`]), keeps
    /// JavaScriptCore off signals and takes GLib's default context, which WebKit's UI-process
    /// side will use. WebKit itself starts with the first view. Fails if a WPE runtime was started
    /// in this process before, or the library can't be loaded.
    pub fn new(config: WpeConfig, waker: EngineWaker) -> Result<Self, EngineError> {
        if STARTED.swap(true, Ordering::SeqCst) {
            return Err(EngineError::Runtime(
                "WebKit runs once per process: a WPE runtime was started already".into(),
            ));
        }
        ffi::load().map_err(EngineError::Runtime)?;
        if !config.jsc_signal_handlers {
            keep_jsc_off_signals()?;
        }
        let glib = GlibLoop::new(waker.clone()).map_err(EngineError::Runtime)?;
        let profile_lock = config.profile.as_deref().and_then(lock_profile);
        let profile = profile_lock.as_ref().and(config.profile.clone());
        let (cookie_jar, cookie_requests) = WpeCookieJar::new(waker.clone());
        Ok(Self {
            config,
            waker,
            glib: Some(glib),
            platform: None,
            pages: HashMap::new(),
            inbox: Shared::default(),
            events: Vec::new(),
            downloads: HashMap::new(),
            in_flight: HashMap::new(),
            stats: PresentStats::default(),
            stale_frames: 0,
            rounded_frames: 0,
            max_present: Duration::ZERO,
            total_present: Duration::ZERO,
            produced: 0,
            max_copy: Duration::ZERO,
            total_copy: Duration::ZERO,
            libgl_always_software: None,
            dri_prime: None,
            refresh_mhz: DEFAULT_REFRESH_MHZ,
            scripts: Vec::new(),
            last_input: None,
            profile,
            profile_lock,
            failed: None,
            shut_down: false,
            cookie_jar: Arc::new(cookie_jar),
            cookie_requests: Some(cookie_requests),
        })
    }

    /// Answers the browser's fetches' requests for cookies: WebKit's own for that address.
    /// Before the first view there is no network session, so no cookie.
    fn serve_cookies(&mut self) {
        let Some(requests) = &self.cookie_requests else {
            return;
        };
        while let Ok(request) = requests.try_recv() {
            match &self.platform {
                Some(platform) if self.failed.is_none() => unsafe {
                    let session = platform.session.as_ptr();
                    let manager = ffi::webkit_network_session_get_cookie_manager(session);
                    cookies::ask(manager, request);
                },
                _ => {
                    let _ = request.reply.send(None);
                }
            }
        }
    }

    pub fn diagnostics(&self) -> Diagnostics {
        let platform = self.platform.as_ref();
        let (imports, failed_imports) = platform
            .and_then(|p| p.wayland.as_ref())
            .map_or((0, 0), |wayland| wayland.imports());
        Diagnostics {
            transport: platform.map(|p| p.transport),
            device: platform.and_then(|p| p.device.clone()),
            driver: platform.and_then(|p| p.driver.clone()),
            formats: platform.map_or(0, |p| p.formats),
            present: PresentStats {
                dmabuf_imports: imports,
                ..self.stats
            },
            failed_imports,
            glib_dispatches: self.glib.as_ref().map_or(0, |g| g.dispatches),
            stale_frames: self.stale_frames,
            rounded_frames: self.rounded_frames,
            views: self.pages.len(),
            asked: self.pages.values().map(|page| page.held.len()).sum(),
            profile: self.profile.clone(),
            max_present: self.max_present,
            total_present: self.total_present,
            produced: self.produced,
            max_copy: self.max_copy,
            total_copy: self.total_copy,
            offscreen: platform.is_some_and(|p| p.wayland.is_none()),
            libgl_always_software: self.libgl_always_software.clone(),
            dri_prime: self.dri_prime.clone(),
            vblank: platform
                .map(|p| p.display.screen().stats())
                .unwrap_or_default(),
            refresh_mhz: platform.map(|p| p.display.screen().refresh_mhz()),
        }
    }

    /// Runs `script` in `view`'s main frame; its result (as a string) arrives in
    /// [`take_script_results`](Self::take_script_results) after a later pump. For tests and
    /// diagnostics: the browser never runs scripts in pages.
    pub fn evaluate(&mut self, view: ViewId, script: &str) -> Result<(), EngineError> {
        let page = self
            .pages
            .get(&view)
            .ok_or(EngineError::UnknownView(view))?;
        run_script(page, &self.inbox, script, None, Tag::Test)
    }

    /// Script results that arrived, oldest first.
    pub fn take_script_results(&mut self) -> Vec<(ViewId, Result<String, String>)> {
        std::mem::take(&mut self.scripts)
    }

    /// Ends `view`'s web process, as a crash would: for tests of crash recovery.
    pub fn terminate_web_process(&mut self, view: ViewId) -> Result<(), EngineError> {
        let page = self
            .pages
            .get(&view)
            .ok_or(EngineError::UnknownView(view))?;
        unsafe { ffi::webkit_web_view_terminate_web_process(page.web()) };
        self.handle_notes();
        Ok(())
    }

    fn alive(&self) -> Result<(), EngineError> {
        match (&self.failed, self.shut_down) {
            (Some(message), _) => Err(EngineError::Runtime(message.clone())),
            (None, true) => Err(EngineError::Runtime("the WPE runtime was shut down".into())),
            (None, false) => Ok(()),
        }
    }

    /// Makes the display and network session from the first view. A Wayland `display` also makes
    /// the presenter on that connection. `None` is the CPU path: `Display::new` with no DMA-BUF
    /// device, so WebKit's frames are shared memory and nothing here connects to Wayland.
    fn platform(
        &mut self,
        display: Option<NonNull<c_void>>,
        mhz: u32,
        screen: (i32, i32),
    ) -> Result<&mut Platform, EngineError> {
        if self.platform.is_none() {
            let runtime = |e: String| EngineError::Runtime(e);
            let (wayland, dmabuf) = match display {
                Some(display) => {
                    // SAFETY: the presenter's objects (our queue, buffers and surface proxies)
                    // are destroyed before the leases go (`close`, `shutdown`).
                    let wayland = unsafe { Wayland::new(display) }.map_err(runtime)?;
                    let dmabuf = wayland.dmabuf().filter(|_| !self.config.force_shm);
                    (Some(wayland), dmabuf)
                }
                None => (None, None),
            };
            let transport = match dmabuf {
                Some(_) => Transport::Dmabuf,
                None => Transport::Shm,
            };
            let device = dmabuf.as_ref().map(|d| {
                let node = d.render.as_ref().unwrap_or(&d.primary);
                node.to_string_lossy().into_owned()
            });
            let driver = dmabuf
                .as_ref()
                .and_then(|_| wayland.as_ref().and_then(Wayland::driver));
            let formats = dmabuf.as_ref().map_or(0, |d| d.formats.len());
            // WebKit's processes inherit this process's environment. Record it before the first
            // web view, which is what spawns them. Servo puts these two back after its own
            // context; if they are still set here, the web process gets them.
            let libgl = std::env::var("LIBGL_ALWAYS_SOFTWARE").ok();
            let dri = std::env::var("DRI_PRIME").ok();
            if libgl.is_some() || dri.is_some() {
                log::warn!(
                    "wpe: LIBGL_ALWAYS_SOFTWARE={libgl:?} DRI_PRIME={dri:?} are set as WebKit's \
                     processes start, and those processes inherit this environment"
                );
            }
            self.libgl_always_software = libgl;
            self.dri_prime = dri;
            let inbox = Rc::downgrade(&self.inbox);
            let clipboard = Rc::new(move |call| {
                if let Some(inbox) = inbox.upgrade() {
                    inbox.borrow_mut().clipboard.push(call);
                }
            });
            let wpe_display =
                Display::new(dmabuf, clipboard, mhz, screen).map_err(|e| runtime(e.to_string()))?;
            let session = network_session(self.profile.as_deref());
            let downloads = view::connect_downloads(&session, &self.inbox);
            match (wayland.is_some(), transport) {
                (_, Transport::Dmabuf) => {}
                (true, Transport::Shm) => {
                    log::warn!(
                        "wpe: SHARED-MEMORY FALLBACK: no DMA-BUF{}; every frame is copied on the CPU",
                        if self.config.force_shm {
                            " (forced)"
                        } else {
                            " from the compositor"
                        }
                    )
                }
                (false, Transport::Shm) => {
                    log::info!(
                        "wpe: no display connection: shared-memory frames, one CPU copy each"
                    );
                }
            }
            self.platform = Some(Platform {
                wayland,
                display: wpe_display,
                handlers: vec![(session.clone(), downloads)],
                session,
                context: None,
                transport,
                device,
                driver,
                formats,
            });
        }
        Ok(self.platform.as_mut().expect("made above"))
    }

    fn push(&mut self, event: EngineEvent) {
        push(&mut self.events, event);
    }

    /// Gives the display's screen the highest refresh rate among the views' outputs, when it
    /// changed: WebKit paces animations at the screen's rate. A view on no known output
    /// leaves it as it was. Called at every pump, before WebKit's context runs, and when a
    /// view opens or presents: the host changes the lease's rate when the window enters another
    /// output, which needs no frame.
    fn sync_refresh(&mut self) {
        let Some(platform) = self.platform.as_ref() else {
            return;
        };
        let rate = self
            .pages
            .values()
            .filter_map(|p| p.target.refresh_mhz())
            .max();
        if let Some(mhz) = rate.filter(|&mhz| mhz != self.refresh_mhz) {
            log::debug!("wpe: the screen's refresh rate is {mhz} mHz");
            platform.display.screen().set_refresh_mhz(mhz);
            self.refresh_mhz = mhz;
        }
    }

    /// Turns what WebKit's callbacks recorded into events and view state.
    fn handle_notes(&mut self) {
        loop {
            let (notes, facts, clipboard, downloads) = {
                let mut inbox = self.inbox.borrow_mut();
                (
                    std::mem::take(&mut inbox.notes),
                    std::mem::take(&mut inbox.facts),
                    std::mem::take(&mut inbox.clipboard),
                    std::mem::take(&mut inbox.downloads),
                )
            };
            if notes.is_empty() && facts.is_empty() && clipboard.is_empty() && downloads.is_empty()
            {
                return;
            }
            for (id, fact) in downloads {
                self.download_fact(id, fact);
            }
            for (view, note) in notes {
                self.handle(view, note);
            }
            for (view, facts) in facts {
                self.facts(view, facts);
            }
            for call in clipboard {
                self.clipboard(call);
            }
        }
    }

    /// Carries out the browser's answer to a download request: WebKit transfers it into the
    /// file the browser made, or is cancelled.
    fn start_download(
        &mut self,
        id: RequestId,
        pending: download::Pending,
        destination: Option<PathBuf>,
    ) {
        let Some(path) = destination else {
            return; // dropped: cancelled
        };
        if self.shut_down {
            return;
        }
        match download::start(pending.release(), id, path, &self.inbox) {
            Ok(transfer) => {
                self.downloads.insert(id, transfer);
            }
            Err(message) => self.push(EngineEvent::DownloadEnded {
                download: id,
                result: Err(message),
            }),
        }
    }

    /// What a download's signals said: its progress, or its end.
    fn download_fact(&mut self, id: RequestId, fact: Fact) {
        let Some(transfer) = self.downloads.get_mut(&id) else {
            return;
        };
        let result = match fact {
            Fact::Received => {
                if transfer.throttle.due(Instant::now()) {
                    let (received, total) = transfer.progress();
                    self.events.push(EngineEvent::DownloadProgress {
                        download: id,
                        received,
                        total,
                    });
                }
                return;
            }
            Fact::Failed(_) if transfer.cancelled => Err("cancelled".to_owned()),
            Fact::Failed(message) => Err(message),
            Fact::Finished if transfer.cancelled => Err("cancelled".to_owned()),
            Fact::Finished => Ok(()),
        };
        let mut transfer = self.downloads.remove(&id).expect("looked up above");
        transfer.disconnect();
        if result.is_err() {
            let _ = std::fs::remove_file(&transfer.partial);
        }
        self.events.push(EngineEvent::DownloadEnded {
            download: id,
            result,
        });
    }

    fn handle(&mut self, id: ViewId, note: Note) {
        if let Note::Script(result) = note {
            self.scripts.push((id, result));
            return;
        }
        if let Note::Semantic(tag, result) = note {
            self.semantic_done(id, tag, result);
            return;
        }
        let Some(page) = self.pages.get_mut(&id) else {
            return;
        };
        let events = &mut self.events;
        let mut resample = false;
        match note {
            Note::Frame(buffer, damage) => {
                self.produced += 1;
                page.pending_damage.add(damage);
                if let Some(old) = page.pending.replace(buffer) {
                    self.stats.dropped += 1;
                    finish_unshown(page.wpe(), &old);
                }
                push(events, EngineEvent::FrameReady { view: id });
            }
            Note::Started => {
                let (navigation, browsers) = page.navigator.started();
                if browsers {
                    let url = view::address(&page.web_view);
                    push(
                        events,
                        EngineEvent::NavigationStarted {
                            view: id,
                            navigation,
                            url,
                        },
                    );
                }
            }
            Note::Committed(url, history) => {
                let commit = page.navigator.committed(url, history);
                committed(page, events, commit);
                resample = true;
            }
            Note::Failed { provisional, error } => {
                if let Some(navigation) = provisional.then(|| page.navigator.failed()).flatten() {
                    push(
                        events,
                        EngineEvent::NavigationFailed {
                            view: id,
                            navigation,
                            error,
                        },
                    );
                }
            }
            Note::ListChanged(added, history) => {
                if let Some(commit) = page.navigator.list_changed(added, history) {
                    committed(page, events, commit);
                }
            }
            Note::Url(url, history) => {
                if let Some(commit) = page.navigator.url_changed(url, history) {
                    committed(page, events, commit);
                }
            }
            Note::Loading(loading, url, history) => {
                if let Some(commit) = (!loading)
                    .then(|| page.navigator.loading_stopped(url, history))
                    .flatten()
                {
                    committed(page, events, commit);
                }
                resample |= !loading;
                if loading != page.loading {
                    page.loading = loading;
                    push(events, EngineEvent::LoadingChanged { view: id, loading });
                }
            }
            Note::Elsewhere(url) => match page.navigator.refused(&url) {
                // The browser asked for it: the core routed a URL here that WebKit can't load.
                Some(navigation) => push(
                    events,
                    EngineEvent::NavigationFailed {
                        view: id,
                        navigation,
                        error: NavigationError::Load(format!(
                            "WebKit doesn't open {} addresses",
                            url.split(':').next().unwrap_or_default()
                        )),
                    },
                ),
                // The page's: handed to the browser, whose activation rule decides (a link for
                // another program goes to the desktop only after a click or key press in the
                // page, and the user is told otherwise), with or without WebKit's user-gesture
                // flag, as for every engine.
                None => {
                    if let Some(document) = page.navigator.document() {
                        let disposition = OpenDisposition::CurrentView;
                        push(
                            events,
                            EngineEvent::OpenRequested {
                                view: id,
                                document,
                                url,
                                disposition,
                            },
                        );
                    }
                }
            },
            Note::Navigation(navigation, url) => match page.navigator.document() {
                Some(document) if page.held.len() < view::MAX_HELD => {
                    let request = RequestId::next();
                    page.held.push((request, navigation, Instant::now()));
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
                // Nothing to ask for, or too much asked.
                _ => navigation.allow(),
            },
            Note::NewView(url) => {
                if let Some(document) = page.navigator.document() {
                    let disposition = OpenDisposition::NewView;
                    push(
                        events,
                        EngineEvent::OpenRequested {
                            view: id,
                            document,
                            url,
                            disposition,
                        },
                    );
                }
            }
            Note::Close => {
                if let Some(document) = page.navigator.document() {
                    push(events, EngineEvent::CloseRequested { view: id, document });
                }
            }
            Note::Terminated(reason) => {
                page.pending_damage.mark_full();
                if let Some(frame) = page.pending.take() {
                    finish_unshown(page.wpe(), &frame);
                }
                for navigation in page.navigator.crashed() {
                    push(events, cancelled(id, navigation));
                }
                page.requests.clear();
                page.paste = None;
                page.held.clear();
                if let Some(left) = page.left_fullscreen() {
                    push(events, left);
                }
                // Its find answers, its documents and their marks are gone with it.
                page.find = view::Find::default();
                if page.text_input.take().is_some() {
                    push(
                        events,
                        EngineEvent::TextInputChanged {
                            view: id,
                            state: None,
                        },
                    );
                }
                let why = match reason {
                    ffi::WEBKIT_WEB_PROCESS_CRASHED => "crashed",
                    ffi::WEBKIT_WEB_PROCESS_EXCEEDED_MEMORY_LIMIT => "exceeded its memory limit",
                    _ => "was terminated",
                };
                push(
                    events,
                    EngineEvent::ViewFailed {
                        view: id,
                        message: format!("The page's web process {why}; reload to start it again"),
                    },
                );
            }
            Note::Permission(request, permissions) => {
                let services = permissions.into_iter().map(Service::Permission).collect();
                match page.ask(services, RequestKind::Permission(request.clone())) {
                    Some(requests) => push_requests(events, requests),
                    None => unsafe { ffi::webkit_permission_request_deny(request.as_ptr().cast()) },
                }
            }
            Note::Files(request, mode, filters) => {
                let service = Service::PickFiles { mode, filters };
                match page.ask(vec![service], RequestKind::Files(request.clone())) {
                    Some(requests) => push_requests(events, requests),
                    None => unsafe {
                        ffi::webkit_file_chooser_request_cancel(request.as_ptr().cast())
                    },
                }
            }
            Note::Ask(question, held) => {
                // Refused (dropped, so WebKit's own answer) beyond the view's request limit or
                // without a document.
                if let Some(requests) =
                    page.ask(vec![Service::Ask(question)], RequestKind::Ask(held))
                {
                    push_requests(events, requests);
                }
            }
            Note::AskEnded(key) => {
                if let Some(request) = page.ask_ended(key) {
                    push(events, EngineEvent::ServiceCancelled { view: id, request });
                }
            }
            Note::Download(pending, url, suggested_name) => {
                let service = Service::Download {
                    source: DownloadSource::Engine(url),
                    suggested_name,
                };
                // Refused (no document, too many requests): `ask` drops it, which cancels it.
                if let Some(requests) = page.ask(vec![service], RequestKind::Download(pending)) {
                    push_requests(events, requests);
                }
            }
            Note::Ime(ime) => {
                let before = page.text_input.clone();
                match ime {
                    Ime::Focus(true) => {
                        page.text_input.get_or_insert_with(TextInput::default);
                    }
                    Ime::Focus(false) => page.text_input = None,
                    Ime::Caret(caret) => {
                        if let Some(input) = &mut page.text_input {
                            input.caret = caret;
                        }
                    }
                    Ime::Surrounding(surrounding) => {
                        if let Some(input) = &mut page.text_input {
                            input.surrounding = Some(surrounding);
                        }
                    }
                }
                // A field is reported once WebKit has said where its caret is, with its text:
                // what an input method gets when it is enabled is what it works with (wlroots
                // latches the features of a text-input session at enable).
                let placed = |input: &Option<TextInput>| {
                    input
                        .as_ref()
                        .is_some_and(|i| i.caret != SurfaceRect::default())
                };
                if page.text_input != before && (placed(&page.text_input) || placed(&before)) {
                    let state = text_input_state(page);
                    push(events, EngineEvent::TextInputChanged { view: id, state });
                }
            }
            Note::Mutated => page.semantics.note_mutation(Instant::now()),
            Note::Fullscreen(true) => {
                // WebKit's transition completes when the toplevel is fullscreen. Reported once,
                // for the document shown.
                set_toplevel(page.wpe(), ffi::WPE_TOPLEVEL_STATE_FULLSCREEN, true);
                if let (None, Some(document)) = (page.fullscreen, page.navigator.document()) {
                    page.fullscreen = Some(document);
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
                set_toplevel(page.wpe(), ffi::WPE_TOPLEVEL_STATE_FULLSCREEN, false);
                if let Some(left) = page.left_fullscreen() {
                    push(events, left);
                }
            }
            Note::Find(matches) => {
                if let Some((search, document, found, total)) =
                    page.find.answer(matches, page.navigator.document())
                {
                    push(
                        events,
                        EngineEvent::FindResult {
                            view: id,
                            document,
                            search,
                            found,
                            current: None, // WebKit's signals don't say which match.
                            total,
                        },
                    );
                }
            }
            Note::Script(_) | Note::Semantic(..) => unreachable!("handled above"),
        }
        if resample {
            self.extract(id);
        }
    }

    /// Connects the view's mutation channel once, before any observer can post.
    fn listen(&mut self, view: ViewId) {
        let manager_ptr = {
            let Some(page) = self.pages.get(&view) else {
                return;
            };
            if page.semantics.listening {
                return;
            }
            let manager_ptr = unsafe { ffi::webkit_web_view_get_user_content_manager(page.web()) };
            if manager_ptr.is_null() {
                return;
            }
            manager_ptr
        };
        let manager: glib::Object =
            unsafe { from_glib_none(manager_ptr.cast::<glib::gobject_ffi::GObject>()) };
        let inbox = Rc::downgrade(&self.inbox);
        // Connected before the handler is registered, so a post cannot arrive with nobody listening.
        manager.connect_local("script-message-received::sighurt", false, move |_| {
            if let Some(inbox) = inbox.upgrade() {
                inbox.borrow_mut().notes.push((view, Note::Mutated));
            }
            None
        });
        let registered = unsafe {
            ffi::webkit_user_content_manager_register_script_message_handler(
                manager_ptr,
                semantic::HANDLER.as_ptr(),
                semantic::WORLD.as_ptr(),
            )
        };
        if let Some(page) = self.pages.get_mut(&view) {
            page.semantics.listening = true;
        }
        if registered == 0 {
            log::debug!("semantic mutation channel was not registered");
        }
    }

    /// Starts an extraction for `view` if it has semantics on and a document. The document
    /// generation is the one at the start. One already in flight is followed by another when it
    /// ends. The script installs the observer and then walks; nothing here waits for it.
    fn extract(&mut self, view: ViewId) {
        let Some(page) = self.pages.get_mut(&view) else {
            return;
        };
        if !page.semantics.on {
            page.semantics.due = None;
            return;
        }
        let Some(document) = page.navigator.document() else {
            // Nothing to extract. Leaving `due` set would make every pump runnable.
            page.semantics.due = None;
            return;
        };
        if page.semantics.inflight {
            page.semantics.again = true;
            return;
        }
        page.semantics.inflight = true;
        page.semantics.again = false;
        // This walk covers the changes queued so far. A change after it starts posts again.
        page.semantics.due = None;
        let script = semantic::extraction_script();
        if run_script(
            page,
            &self.inbox,
            script,
            Some(semantic::WORLD),
            Tag::Extract(document),
        )
        .is_err()
        {
            page.semantics.inflight = false;
        }
    }

    /// A semantic script finished. A result for a document that is no longer current, or for a
    /// view that has since closed, is dropped. The action's script is not logged.
    fn semantic_done(&mut self, view: ViewId, tag: Tag, result: Result<String, String>) {
        let Some(page) = self.pages.get_mut(&view) else {
            return;
        };
        // A paste's script answered: the page's paste is over, if it is still that one, and the
        // browser is told what became of the files. A late answer is dropped.
        if let Tag::Paste(document) = tag {
            let ours = page
                .paste
                .as_ref()
                .filter(|p| p.script.is_some() && p.document == document);
            if let Some(request) = ours.map(|p| p.request) {
                page.paste = None;
                let outcome = sighurt_semantic::paste::outcome(&result);
                log::debug!("wpe: paste {request:?}: {outcome:?}");
                self.push(EngineEvent::PasteOutcome {
                    view,
                    request,
                    outcome,
                });
            }
            return;
        }
        let current = page.navigator.document();
        let on = page.semantics.on;
        let mut deliver = None;
        let mut extract_again = false;
        // An event for the browser once `page` is no longer borrowed.
        let mut refused = None;
        match tag {
            Tag::Test | Tag::Paste(_) => {}
            Tag::Action(document, node) => {
                if current == Some(document) {
                    if let Some(why) = sighurt_semantic::action_refusal(&result) {
                        log::debug!("semantic action refused: {why}");
                        refused = Some(EngineEvent::SemanticRefused {
                            view,
                            document,
                            node,
                            why,
                        });
                    }
                }
                if current == Some(document) && on {
                    extract_again = true;
                }
            }
            // The answer always comes for the current document, empty when the script failed:
            // the core then says there is nothing to click.
            Tag::Hints { document, request } => {
                if current == Some(document) {
                    let targets = result
                        .map_err(|message| contained(&message, 160))
                        .and_then(|json| {
                            sighurt_semantic::parse_hints(&json, page.logical)
                                .map_err(|error| error.to_string())
                        })
                        .unwrap_or_else(|why| {
                            log::debug!("link hints failed: {why}");
                            sighurt_api::hints::HintTargets::default()
                        });
                    refused = Some(EngineEvent::HintTargets {
                        view,
                        document,
                        request,
                        targets,
                    });
                }
            }
            Tag::Extract(document) => {
                page.semantics.inflight = false;
                let again = std::mem::take(&mut page.semantics.again);
                if current == Some(document) && on {
                    deliver = Some((document, result));
                }
                extract_again = again && on;
            }
        }
        if let Some(event) = refused {
            self.push(event);
        }
        if let Some((document, result)) = deliver {
            match result {
                Ok(json) => match sighurt_semantic::parse(&json, document) {
                    Ok(snapshot) => self.push(EngineEvent::SemanticsChanged {
                        view,
                        snapshot: Box::new(snapshot),
                    }),
                    Err(error) => {
                        let (error, head) =
                            (contained(&error.to_string(), 240), contained(&json, 120));
                        log::debug!("semantic snapshot dropped: {error}; {head}");
                    }
                },
                Err(message) => {
                    let head = contained(&message, 160);
                    log::debug!("semantic extraction failed: {head}");
                }
            }
        }
        if extract_again {
            self.extract(view);
        }
    }

    /// Runs the mutation extractions that have waited out [`semantic::DEBOUNCE`].
    fn kick_mutations(&mut self) {
        let now = Instant::now();
        let due: Vec<ViewId> = self
            .pages
            .iter()
            .filter(|(_, page)| page.semantics.mutation_due(now))
            .map(|(id, _)| *id)
            .collect();
        for view in due {
            if let Some(page) = self.pages.get_mut(&view) {
                page.semantics.due = None;
            }
            self.extract(view);
        }
    }

    fn facts(&mut self, id: ViewId, facts: view::Facts) {
        let Some(page) = self.pages.get(&id) else {
            return;
        };
        if facts.title {
            let title = unsafe { ffi::string(ffi::webkit_web_view_get_title(page.web())) };
            self.push(EngineEvent::TitleChanged { view: id, title });
        }
        if let Some(text) = facts.status {
            self.push(EngineEvent::StatusTextChanged { view: id, text });
        }
        if let Some(name) = facts.cursor {
            self.push(EngineEvent::CursorChanged {
                view: id,
                cursor: cursor(&name),
            });
        }
    }

    /// A copy or a paste, for the view with the user's latest input.
    fn clipboard(&mut self, call: ClipboardCall) {
        let Some(page) = self.last_input.and_then(|id| self.pages.get_mut(&id)) else {
            return;
        };
        let request = match call {
            ClipboardCall::Written(items) => {
                let service = Service::ClipboardWrite {
                    selection: Selection::Clipboard,
                    items,
                };
                page.ask(vec![service], RequestKind::Done)
            }
            // WebKit's own paste found nothing granted while the user's paste is under way:
            // what that paste is answered with decides (text is pasted again, files go
            // through the script).
            ClipboardCall::Wanted if page.paste.is_some() => {
                if let Some(paste) = page.paste.as_mut() {
                    paste.wanted = true;
                }
                None
            }
            ClipboardCall::Wanted if !page.reading_clipboard() => {
                let service = page_read(false).expect("no paste in flight");
                page.ask(vec![service], RequestKind::ClipboardRead)
            }
            ClipboardCall::Wanted => None,
        };
        if let Some(requests) = request {
            push_requests(&mut self.events, requests);
        }
    }

    /// Gives WebKit back the buffers the compositor released. A CPU runtime has no compositor
    /// queue, so this is a no-op there.
    fn release_buffers(&mut self) {
        let dispatched = {
            let Some(wayland) = self.platform.as_mut().and_then(|p| p.wayland.as_mut()) else {
                return;
            };
            wayland.dispatch()
        };
        let released = match dispatched {
            Ok(released) => released,
            Err(error) => return self.fail(format!("the compositor connection failed: {error}")),
        };
        for key in released {
            self.stats.releases += 1;
            if let Some((view, buffer)) = self.in_flight.remove(&key) {
                // The frame the view shows last stays ours, to submit again when the view is
                // shown again; it goes back when a newer one replaces it (`replace_shown`).
                let shown = |page: &Page<T>| matches!(&page.shown, Some(Shown::Dmabuf(b)) if b.as_ptr() == buffer.as_ptr());
                if let Some(page) = self.pages.get(&view).filter(|page| !shown(page)) {
                    unsafe { ffi::wpe_view_buffer_released(page.wpe(), buffer.as_ptr()) };
                }
            } else if let Some((&view, page)) = self.pages.iter_mut().find_map(|(view, page)| {
                let released = page.slot.as_mut().is_some_and(|slot| slot.shm.release(key));
                released.then_some((view, page))
            }) {
                // A frame that waited for a free SHM buffer can be shown now.
                if page.pending.is_some() {
                    push(&mut self.events, EngineEvent::FrameReady { view });
                }
            }
        }
    }

    /// The whole runtime failed: reported once; every call fails from now on.
    fn fail(&mut self, message: String) {
        if self.failed.is_none() {
            self.push(EngineEvent::RuntimeFailed {
                message: message.clone(),
            });
            self.failed = Some(message);
        }
    }

    fn apply_metrics(&mut self, view: ViewId, metrics: Metrics) {
        let Some(page) = self.pages.get_mut(&view) else {
            return;
        };
        if metrics.is_empty() {
            // No room: keep the last size and its epoch, so a CPU permit for this empty layout
            // is not the view's current one (plan §11).
            return;
        }
        page.epoch = metrics.epoch();
        page.buffer = metrics.buffer();
        let size = metrics.rect().size();
        page.logical = size;
        let (width, height) = (size.width as i32, size.height as i32);
        if let Some(platform) = self.platform.as_ref() {
            platform.display.screen().set_size((width, height));
        }
        unsafe {
            let toplevel = toplevel(page.wpe());
            ffi::wpe_toplevel_scale_changed(toplevel, metrics.scale().factor());
            ffi::wpe_toplevel_resized(toplevel, width, height);
            ffi::wpe_view_resized(page.wpe(), width, height);
        }
        // A frame of the old geometry would never be shown: WebKit may render the new one now.
        page.pending_damage.mark_full();
        let buffer = metrics.buffer();
        if page
            .pending
            .as_ref()
            .is_some_and(|frame| frame.size() != (buffer.width, buffer.height))
        {
            let frame = page.pending.take().expect("checked");
            self.stats.dropped += 1;
            finish_unshown(page.wpe(), &frame);
        }
    }

    /// The user's paste in `view` was answered with `result`. Text is granted to WebKit and,
    /// when its paste read already and found nothing, pasted again (a page that cancelled its
    /// paste event read nothing and gets nothing); otherwise WebKit's read finds it within
    /// [`clipboard::GRANT`]. Files go to the page through the paste script in the isolated
    /// world, in the document the paste was for; nothing is granted, and no picture type is ever
    /// announced to WebKit, which would paste it a second time.
    fn pasted(&mut self, view: ViewId, request: RequestId, result: ServiceResult) {
        let Some(page) = self.pages.get_mut(&view) else {
            return;
        };
        let Some(paste) = page
            .paste
            .as_mut()
            .filter(|p| p.request == request && !p.answered)
        else {
            return;
        };
        paste.answered = true;
        let wanted = paste.wanted;
        match &result {
            Ok(ServiceReply::Paste(Pasted::Files(files))) => {
                log::debug!(
                    "wpe: paste {request:?}: {} files (wanted: {wanted})",
                    files.len()
                )
            }
            Ok(_) => log::debug!("wpe: paste {request:?}: text (wanted: {wanted})"),
            Err(error) => {
                log::debug!(
                    "wpe: paste {request:?}: {} (wanted: {wanted})",
                    error.kind()
                )
            }
        }
        match result {
            Ok(ServiceReply::Paste(Pasted::Text(text))) => {
                let Some(clipboard) = self.platform.as_ref().and_then(|p| p.display.clipboard())
                else {
                    page.paste = None;
                    return;
                };
                clipboard.grant(text);
                if paste.wanted {
                    page.paste = None;
                    unsafe {
                        ffi::webkit_web_view_execute_editing_command(page.web(), c"Paste".as_ptr())
                    };
                } else {
                    paste.granted = Some(Instant::now() + clipboard::GRANT);
                }
            }
            Ok(ServiceReply::Paste(Pasted::Files(files))) => {
                let document = paste.document;
                // The adapter's own check first; the script checks again, in the page, against
                // the document of the key.
                let script = paste.files_script(page.navigator.document(), &files);
                drop(files);
                let world = Some(crate::semantic::WORLD);
                let outcome = match script {
                    None => Some(PasteOutcome::Gone),
                    Some(script) => {
                        match run_script(page, &self.inbox, &script, world, Tag::Paste(document)) {
                            Ok(()) => None,
                            Err(_) => Some(PasteOutcome::Failed),
                        }
                    }
                };
                match outcome {
                    None => {
                        if let Some(paste) = page.paste.as_mut() {
                            let until = Instant::now() + sighurt_semantic::paste::SCRIPT_WAIT;
                            paste.script = Some(until);
                        }
                    }
                    Some(outcome) => {
                        page.paste = None;
                        self.push(EngineEvent::PasteOutcome {
                            view,
                            request,
                            outcome,
                        });
                    }
                }
            }
            // An error, or no answer a paste takes: WebKit's paste stays empty.
            _ => page.paste = None,
        }
    }

    /// `view` has the user's latest input (a click or a key press): the clipboard acts for it,
    /// and text granted to another view's paste is no longer readable.
    fn note_input(&mut self, view: ViewId) {
        if self.last_input.replace(view) != Some(view) {
            self.revoke_clipboard();
        }
    }

    fn revoke_clipboard(&self) {
        if let Some(clipboard) = self.platform.as_ref().and_then(|p| p.display.clipboard()) {
            clipboard.revoke();
        }
    }

    /// Starts the user's paste in `view` (its paste key's, or `page.paste`), unless one is in
    /// flight: asks the browser for `Service::Paste { files: true }`, against which WebKit's own
    /// read of the clipboard is held.
    fn start_paste(&mut self, view: ViewId) {
        let Some(page) = self.pages.get_mut(&view) else {
            return;
        };
        if page.paste.is_some() {
            return;
        }
        let service = Service::Paste {
            selection: Selection::Clipboard,
            limit: MAX_PASTE,
            files: true,
        };
        // The document the files may go to, as the request names it now.
        let expect = sighurt_semantic::paste::Expect::of(page.origin(), page.navigator.url());
        let requests =
            expect.and_then(|expect| Some((expect, page.ask(vec![service], RequestKind::Paste)?)));
        if let Some((expect, requests)) = requests {
            let first = &requests[0];
            log::debug!("wpe: a paste starts as paste {:?}", first.id);
            page.paste = Some(view::Paste::new(first.id, first.document, expect));
            push_requests(&mut self.events, requests);
        }
    }

    fn input(&mut self, view: ViewId, kind: InputKind) {
        if !self.pages.contains_key(&view) {
            return;
        }
        let pressed = match &kind {
            InputKind::Pointer(PointerEvent::Button { state, .. }) => {
                *state == ButtonState::Pressed
            }
            InputKind::Key(event) => event.state == ButtonState::Pressed,
            _ => false,
        };
        if pressed {
            self.note_input(view);
        }
        // WebKit's paste keys start the user's paste, which may carry files; WebKit's own read
        // of the clipboard (`Wanted`) is then held against it.
        if matches!(&kind, InputKind::Key(key) if crate::input::pastes(key)) {
            self.start_paste(view);
        }
        let page = self.pages.get_mut(&view).expect("checked above");
        let wpe = page.wpe();
        let events = match kind {
            InputKind::Pointer(event) => {
                page.input.pointer(&page.view, &event).into_iter().collect()
            }
            InputKind::Key(event) => page.input.key(&page.view, &event).into_iter().collect(),
            InputKind::Focus(FocusEvent::Activated) => {
                set_toplevel(wpe, ffi::WPE_TOPLEVEL_STATE_ACTIVE, true);
                Vec::new()
            }
            InputKind::Focus(FocusEvent::Deactivated) => {
                set_toplevel(wpe, ffi::WPE_TOPLEVEL_STATE_ACTIVE, false);
                page.input.release_keys(&page.view)
            }
            InputKind::TextInput(event) => {
                if let Some(context) = page.view.input_method() {
                    let surrounding = page
                        .text_input
                        .as_ref()
                        .and_then(|t| t.surrounding.as_ref());
                    context.apply(&event, surrounding);
                }
                Vec::new()
            }
        };
        for event in events {
            unsafe {
                ffi::wpe_view_event(wpe, event);
                ffi::wpe_event_unref(event);
            }
        }
    }

    fn close(&mut self, view: ViewId) -> bool {
        let Some(page) = self.pages.remove(&view) else {
            return false;
        };
        // A web process stuck in a page's script never reads WebKit's request to close the
        // page: it would outlive the tab, and sig (louise-pc's race: 14 of 60 quits with such a
        // page left it running). When WebKit has seen it stop answering, end it.
        if !page.web_view.property::<bool>("is-web-process-responsive") {
            unsafe { ffi::webkit_web_view_terminate_web_process(page.web()) };
        }
        page.view.set_sink(None);
        if let Some(frame) = &page.pending {
            finish_unshown(page.wpe(), frame);
        }
        self.in_flight.retain(|_, (v, _)| *v != view);
        if self.last_input == Some(view) {
            self.last_input = None;
            self.revoke_clipboard();
        }
        // WebKit's requests first (dropping them refuses them), then WebKit's view and its
        // buffers (and our wl_buffers in them), then our surface proxy and SHM buffers, then the
        // lease (sighurt-wayland's targets.rs, "Destruction order").
        let Page {
            web_view,
            view: wpe_view,
            slot,
            target,
            requests,
            held,
            navigator,
            shown,
            ..
        } = page;
        drop(held);
        drop(requests);
        drop(navigator);
        // The frame kept to submit again: WebKit's buffer (and our `wl_buffer` on it) before
        // WebKit's view, which takes the rest of its buffers.
        drop(shown);
        drop(wpe_view);
        drop(web_view);
        if let Some(slot) = slot {
            drop(slot.shm);
            drop(slot.surface);
        }
        target.retire();
        // The last view takes the web context with it (`WebContext`). At shutdown on a CPU
        // target, GLib runs between those drops here, since the owner loop will not run it
        // again: otherwise the web and network processes stay up (experiments/wpe-cpu). While
        // the runtime lives, the owner loop's pumps do that.
        if self.pages.is_empty() {
            let drain = self.shut_down
                && self
                    .platform
                    .as_ref()
                    .is_some_and(|platform| platform.wayland.is_none());
            if drain {
                self.drain_glib(Duration::from_millis(400));
            }
            if let Some(context) = self
                .platform
                .as_mut()
                .and_then(|platform| platform.context.take())
            {
                context.end();
            }
            // With the last page gone, a web process still below this one is one WebKit kept
            // of a page a view left: it would end only when it has taken that page apart
            // (`processes`). It is ended now, as a view's own is at shutdown.
            crate::processes::end_web_processes();
            if drain {
                self.drain_glib(Duration::from_millis(400));
            }
        }
        true
    }

    /// Runs GLib until `total` has passed, so WebKit's teardown timeouts can fire. A turn that
    /// has nothing ready sleeps until the next source, at most 50 ms.
    fn drain_glib(&mut self, total: Duration) {
        let end = Instant::now() + total;
        while Instant::now() < end {
            let next = self.glib.as_mut().and_then(GlibLoop::iterate);
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let pause = match next {
                Some(at) => at.saturating_duration_since(Instant::now()).min(left),
                None => left.min(Duration::from_millis(20)),
            };
            if !pause.is_zero() {
                std::thread::sleep(pause.min(Duration::from_millis(50)));
            }
        }
    }

    /// Attaches a DMA-BUF, or copies shared memory into a `wl_shm` buffer. A frame more than one
    /// pixel off the permit's buffer is stale and not shown. One pixel off is shown: WebKit
    /// floors `logical × scale` where the host rounds half away from zero. A frame that can't be
    /// imported or copied is given back to WebKit unshown, so it renders the next.
    fn present_wayland(
        &mut self,
        view: ViewId,
        permit: T::Permit,
        epoch: LayoutEpoch,
        unchanged: PresentOutcome,
        start: Instant,
    ) -> Result<PresentOutcome, EngineError> {
        let page = self.pages.get_mut(&view).expect("present checked the view");
        let frame = page.pending.take().expect("checked");
        let buffer = T::permit_buffer(&permit, page.buffer);
        let size = (buffer.width, buffer.height);
        let (width, height) = frame.size();
        if width.abs_diff(size.0) > 1 || height.abs_diff(size.1) > 1 {
            self.stale_frames += 1;
            self.stats.dropped += 1;
            page.pending_damage.mark_full();
            finish_unshown(page.wpe(), &frame);
            T::dismiss(permit, unchanged);
            return Ok(unchanged);
        }
        if (width, height) != size {
            self.rounded_frames += 1;
        }
        let size = (width, height);
        let imported = if frame.is_dma_buf() {
            self.platform
                .as_mut()
                .expect("a page has a platform")
                .wayland
                .as_mut()
                .expect("a Wayland view has a presenter")
                .dmabuf_buffer(&frame)
                .map(|buffer| Some((buffer, false)))
        } else {
            let platform = self.platform.as_mut().expect("a page has a platform");
            let wayland = platform
                .wayland
                .as_mut()
                .expect("a Wayland view has a presenter");
            page.slot
                .as_mut()
                .expect("a Wayland view")
                .shm
                .copy(wayland, &frame)
                .map(|buffer| buffer.map(|buffer| (buffer, true)))
        };
        let imported = match imported {
            Ok(imported) => imported,
            Err(message) => {
                self.stats.dropped += 1;
                finish_unshown(page.wpe(), &frame);
                T::dismiss(permit, unchanged);
                return Err(EngineError::View { view, message });
            }
        };
        let Some(((wl_buffer, key), copied)) = imported else {
            // Every SHM buffer of ours is still with the compositor: keep the frame.
            page.pending = Some(frame);
            T::dismiss(permit, unchanged);
            return Ok(unchanged);
        };
        let surface = &page.slot.as_ref().expect("a Wayland view").surface;
        let full = copied
            || page.presented != Some(epoch)
            || page.reshow
            || matches!(page.pending_damage, PendingDamage::Full);
        let damage = if full {
            &[]
        } else {
            page.pending_damage.as_slice()
        };
        surface.attach(Some(&wl_buffer), 0, 0);
        present::damage(surface, damage, size);
        T::submitting(&permit);
        surface.commit();
        page.pending_damage.clear();
        page.presented = Some(epoch);
        page.reshow = false;
        unsafe { ffi::wpe_view_buffer_rendered(page.wpe(), frame.as_ptr()) };
        if copied {
            self.stats.shm_copies += 1;
            self.stats.shm_bytes += u64::from(size.0) * u64::from(size.1) * 4;
            unsafe { ffi::wpe_view_buffer_released(page.wpe(), frame.as_ptr()) };
            replace_shown(page, &self.in_flight, Shown::Shm(key, size));
        } else {
            self.stats.dmabuf_frames += 1;
            replace_shown(page, &self.in_flight, Shown::Dmabuf(frame.clone()));
            self.in_flight.insert(key, (view, frame));
        }
        T::dismiss(permit, PresentOutcome::Submitted);
        self.account_present(start);
        Ok(PresentOutcome::Submitted)
    }

    /// Copies the held shared-memory frame into the lent CPU frame, then acknowledges it. The
    /// size must match the view's buffer exactly. A mismatch is acknowledged and not shown, so
    /// WebKit can render the new size. The copy consumes the permit. A frame that can't be
    /// copied is acknowledged unshown too, so WebKit renders the next.
    fn present_cpu(
        &mut self,
        view: ViewId,
        permit: T::Permit,
        epoch: LayoutEpoch,
        unchanged: PresentOutcome,
        start: Instant,
    ) -> Result<PresentOutcome, EngineError> {
        let page = self.pages.get_mut(&view).expect("present checked the view");
        let frame = page.pending.take().expect("checked");
        if frame.is_dma_buf() {
            finish_unshown(page.wpe(), &frame);
            T::dismiss(permit, PresentOutcome::NotReady);
            return Err(EngineError::View {
                view,
                message: "a DMA-BUF frame on a CPU target".into(),
            });
        }
        let (width, height) = frame.size();
        let buffer = T::permit_buffer(&permit, page.buffer);
        if width != buffer.width || height != buffer.height {
            self.stale_frames += 1;
            self.stats.dropped += 1;
            finish_unshown(page.wpe(), &frame);
            T::dismiss(permit, unchanged);
            return Ok(unchanged);
        }
        match page.target.copy_shm(permit, &frame) {
            Ok(took) => {
                self.max_copy = self.max_copy.max(took);
                self.total_copy += took;
                self.stats.shm_copies += 1;
                self.stats.shm_bytes += u64::from(width) * u64::from(height) * 4;
                page.pending_damage.clear();
                page.presented = Some(epoch);
                page.reshow = false;
                // Released once a newer frame replaces it: shown again, it is copied again.
                unsafe { ffi::wpe_view_buffer_rendered(page.wpe(), frame.as_ptr()) };
                replace_shown(page, &self.in_flight, Shown::Cpu(frame));
                self.account_present(start);
                Ok(PresentOutcome::Submitted)
            }
            Err(message) => {
                self.stats.dropped += 1;
                finish_unshown(page.wpe(), &frame);
                Err(EngineError::View { view, message })
            }
        }
    }

    /// Submits the view's last frame again, for a target shown again ([`Page::reshow`]): our
    /// `wl_buffer` attached again (no copy, no WebKit), or the CPU frame copied again (that copy
    /// is the frame). A frame of another size than the permit's is not shown: WebKit renders the
    /// new size.
    fn present_again(
        &mut self,
        view: ViewId,
        permit: T::Permit,
        epoch: LayoutEpoch,
        unchanged: PresentOutcome,
        start: Instant,
    ) -> Result<PresentOutcome, EngineError> {
        let page = self.pages.get_mut(&view).expect("present checked the view");
        page.reshow = false;
        let buffer = T::permit_buffer(&permit, page.buffer);
        let size = (buffer.width, buffer.height);
        let near = |(w, h): (u32, u32)| w.abs_diff(size.0) <= 1 && h.abs_diff(size.1) <= 1;
        let wayland = self.platform.as_mut().and_then(|p| p.wayland.as_mut());
        let attach = match (&page.shown, page.slot.as_mut(), wayland) {
            (Some(Shown::Dmabuf(frame)), Some(_), Some(wayland)) if near(frame.size()) => {
                // Imported already: the `wl_buffer` is kept on WebKit's buffer.
                match wayland.dmabuf_buffer(frame) {
                    Ok((wl_buffer, key)) => {
                        self.in_flight.insert(key, (view, frame.clone()));
                        Some((wl_buffer, frame.size()))
                    }
                    Err(_) => None,
                }
            }
            (Some(Shown::Shm(key, shm_size)), Some(slot), Some(_)) if near(*shm_size) => {
                slot.shm.again(*key, *shm_size).map(|b| (b, *shm_size))
            }
            (Some(Shown::Cpu(frame)), None, None) if frame.size() == size => {
                let frame = frame.clone();
                return match page.target.copy_shm(permit, &frame) {
                    Ok(took) => {
                        self.max_copy = self.max_copy.max(took);
                        self.total_copy += took;
                        self.stats.shm_copies += 1;
                        self.stats.shm_bytes += u64::from(size.0) * u64::from(size.1) * 4;
                        page.presented = Some(epoch);
                        self.account_present(start);
                        Ok(PresentOutcome::Submitted)
                    }
                    Err(message) => Err(EngineError::View { view, message }),
                };
            }
            _ => None,
        };
        let Some((wl_buffer, size)) = attach else {
            T::dismiss(permit, unchanged);
            return Ok(unchanged);
        };
        let surface = &page.slot.as_ref().expect("a Wayland view").surface;
        surface.attach(Some(&wl_buffer), 0, 0);
        present::damage(surface, &[], size);
        T::submitting(&permit);
        surface.commit();
        page.pending_damage.clear();
        page.presented = Some(epoch);
        T::dismiss(permit, PresentOutcome::Submitted);
        self.account_present(start);
        Ok(PresentOutcome::Submitted)
    }

    fn account_present(&mut self, start: Instant) {
        let took = start.elapsed();
        self.max_present = self.max_present.max(took);
        self.total_present += took;
        self.handle_notes();
        // Events reach the owner only through `pump`: ask for one.
        if !self.events.is_empty() {
            self.waker.wake();
        }
    }
}

/// Makes `shown` the view's last frame. The one it replaces goes back to WebKit when it is
/// WebKit's and the compositor no longer holds it (a DMA-BUF it still holds goes back on its
/// release, in `release_buffers`).
fn replace_shown<T: WpeTarget>(
    page: &mut Page<T>,
    in_flight: &HashMap<BufferKey, (ViewId, Buffer)>,
    shown: Shown,
) {
    let old = match page.shown.replace(shown) {
        Some(Shown::Dmabuf(old)) => old,
        Some(Shown::Cpu(old)) => old,
        _ => return,
    };
    let same = |b: &Buffer| b.as_ptr() == old.as_ptr();
    let still = match &page.shown {
        Some(Shown::Dmabuf(new) | Shown::Cpu(new)) if same(new) => true,
        _ => in_flight.values().any(|(_, b)| same(b)),
    };
    if !still {
        unsafe { ffi::wpe_view_buffer_released(page.wpe(), old.as_ptr()) };
    }
}

/// The executable shuts every runtime down before it releases the host. A runtime dropped
/// without that (a test, a panic's unwinding) is shut down here, in the order `shutdown`
/// keeps; the fields' own drop order would release the platform before the views.
impl<T: WpeTarget> Drop for WpeRuntime<T> {
    fn drop(&mut self) {
        if !self.shut_down {
            log::error!("wpe: the runtime was dropped without shutdown; shutting down now");
            self.shutdown();
        }
    }
}

/// Reports `commit`: the navigation and the history after it. A new document's requests and
/// held navigations end with the old one: dropping WebKit's objects refuses them.
fn committed<T: WpeTarget>(page: &mut Page<T>, events: &mut Vec<EngineEvent>, commit: Commit) {
    let view = page.id;
    if commit.new_document {
        page.requests.clear();
        page.paste = None;
        page.held.clear();
        // A document that was fullscreen is gone: reported before the new one commits, and
        // WebKit's view is asked to leave if it hasn't.
        if let Some(left) = page.left_fullscreen() {
            push(events, left);
            set_toplevel(page.wpe(), ffi::WPE_TOPLEVEL_STATE_FULLSCREEN, false);
        }
        // The search ends with its document. WebKit's marks went with it, but a document
        // restored from the back-forward cache keeps those it had: cleared now it is shown.
        page.find.current = None;
        if page.find.searched {
            unsafe { ffi::webkit_find_controller_search_finish(page.find_controller()) };
        }
    }
    push(
        events,
        EngineEvent::NavigationCommitted {
            view,
            navigation: commit.navigation,
            url: commit.url,
            document: commit.document,
            history: commit.history,
        },
    );
    if let Some((entries, current)) = commit.entries {
        push(
            events,
            EngineEvent::HistoryChanged {
                view,
                entries,
                current,
            },
        );
    }
}

/// Page text for a debug line: its first `chars` characters, with control, format and other
/// unprintable characters escaped.
fn contained(text: &str, chars: usize) -> String {
    text.chars()
        .take(chars)
        .flat_map(char::escape_debug)
        .collect()
}

fn push_requests(events: &mut Vec<EngineEvent>, requests: Vec<ServiceRequest>) {
    for request in requests {
        events.push(EngineEvent::ServiceRequested(request));
    }
}

fn cancelled(view: ViewId, navigation: NavigationId) -> EngineEvent {
    EngineEvent::NavigationFailed {
        view,
        navigation,
        error: NavigationError::Cancelled,
    }
}

/// The input method's view of `page`'s focused field. A password's text never leaves.
fn text_input_state<T: WpeTarget>(page: &Page<T>) -> Option<TextInputState> {
    let input = page.text_input.as_ref()?;
    let purpose = page
        .view
        .input_method()
        .map_or(TextPurpose::Normal, |context| context.purpose());
    Some(TextInputState {
        caret: input.caret,
        surrounding: input
            .surrounding
            .clone()
            .filter(|_| purpose != TextPurpose::Password),
        purpose,
        // WebKit's input-method state doesn't say.
        multiline: false,
    })
}

/// Keeps JavaScriptCore in this process away from signals. WebKit runs JavaScriptCore in the
/// UI process too (it holds the values scripts return), and once a VM exists there it installs
/// SIGSEGV and SIGBUS handlers that block every signal while they chain to the next handler.
/// Wasmtime leaves its handler with `longjmp`, which keeps that mask: after one Wasmtime trap
/// under JavaScriptCore's handler, the thread's next trap is a blocked SIGILL that kills the
/// process (docs/rewrite/WPE.md, "Signals"). So this process's JavaScriptCore polls for its VM
/// traps and has no Wasm fault handler; the web processes, where pages run, keep theirs. Must
/// run before WebKit is first used; options are frozen once JavaScriptCore initializes.
fn keep_jsc_off_signals() -> Result<(), EngineError> {
    for (option, value) in [
        (c"usePollingTraps", true),
        (c"useWasmFaultSignalHandler", false),
    ] {
        let mut now = 0;
        let ok = unsafe {
            ffi::jsc_options_set_boolean(option.as_ptr(), i32::from(value)) != 0
                && ffi::jsc_options_get_boolean(option.as_ptr(), &mut now) != 0
        };
        if !ok || (now != 0) != value {
            let message = format!("JavaScriptCore's option {option:?} is not {value}");
            return Err(EngineError::Runtime(message));
        }
    }
    Ok(())
}

/// Takes `{profile}/lock`, creating the directory at mode 0700. An existing directory that
/// grants more than its owner is tightened to 0700 once this process holds the lock. `None`
/// if another process holds it or the directory can't be made private, and then WebKit keeps
/// nothing. Parents are not chmodded.
fn lock_profile(profile: &Path) -> Option<File> {
    if !profile.is_dir() {
        if let Err(error) = private_dir(profile) {
            log::warn!("wpe: cannot make {}: {error}", profile.display());
            return None;
        }
    }
    let lock = File::create(profile.join("lock")).ok()?;
    match lock.try_lock() {
        Ok(()) => {
            if let Err(error) = private_dir(profile) {
                log::warn!("wpe: cannot make {} private: {error}", profile.display());
                return None;
            }
            Some(lock)
        }
        Err(TryLockError::WouldBlock) => {
            log::warn!(
                "wpe: another process uses the profile {}; this one keeps nothing",
                profile.display()
            );
            None
        }
        Err(TryLockError::Error(_)) => None,
    }
}

/// Creates `dir` at mode 0700, or tightens a wider existing directory to 0700. A narrower
/// existing directory is left as it is. Parents are created with the process umask and not
/// chmodded: a shared directory above the profile stays shared.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::io::ErrorKind;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if let Some(parent) = dir.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let created = match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => true,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
        Err(error) => return Err(error),
    };
    let meta = std::fs::metadata(dir)?;
    if !meta.is_dir() {
        return Err(std::io::Error::other(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    let perms = meta.permissions().mode() & 0o7777;
    // 0o7077 is setuid, setgid, sticky and group/other: wider than owner rwx. Narrower stays.
    if (created || (perms & 0o7077) != 0) && perms != 0o700 {
        let mut permissions = meta.permissions();
        permissions.set_mode(0o700);
        std::fs::set_permissions(dir, permissions)?;
    }
    Ok(())
}

/// The views' `WebKitWebContext`, made with the first view and ended with the last, so no web
/// process outlives the last WPE page: WebKit's default context keeps a closed page's web
/// process for up to 30 minutes in case its site is opened again (its process cache, for the
/// web-browser cache model), and after a page has switched processes for another site it keeps a
/// spare one started for the next (prewarming), which only the end of its context shuts down.
/// WPE is the engine for a few sites here, so a process lives as long as a page needs it.
struct WebContext {
    context: glib::Object,
    /// Our handler on its geolocation manager ([`view::refuse_positions`]).
    positions: (glib::Object, glib::SignalHandlerId),
}

impl WebContext {
    /// A context with the document-browser cache model, which leaves out the process cache.
    /// WebKit sizes that cache when a context is made, from the model set then, so the model is
    /// set first (through the default context, which `set_cache_model` doesn't otherwise use).
    fn new() -> Self {
        let context: glib::Object = unsafe {
            ffi::webkit_web_context_set_cache_model(
                ffi::webkit_web_context_get_default(),
                ffi::WEBKIT_CACHE_MODEL_DOCUMENT_BROWSER,
            );
            glib::Object::from_glib_full(ffi::webkit_web_context_new())
        };
        let positions = view::refuse_positions(&context);
        Self { context, positions }
    }

    /// Drops our handler and our reference: WebKit ends the context, and its spare processes,
    /// once its views are gone.
    fn end(self) {
        let (manager, handler) = self.positions;
        manager.disconnect(handler);
    }
}

/// WebKit's network session. Persistent: non-session cookies in `{profile}/cookies.sqlite`,
/// no third-party cookies, HTTP credentials not stored. Ephemeral: nothing is stored.
///
/// Intelligent Tracking Prevention stays at WebKit's default, which is off on WPE
/// (`WebsiteDataStore::defaultTrackingPreventionEnabled` returns false off Cocoa, in 2.52.6).
/// Enabling it would make WebKit ignore `WEBKIT_COOKIE_POLICY_ACCEPT_NO_THIRD_PARTY` and
/// accept every cookie. Called before the first view is created.
fn network_session(profile: Option<&Path>) -> glib::Object {
    let session = match profile.and_then(|profile| {
        let data = CString::new(profile.as_os_str().as_encoded_bytes()).ok()?;
        let cache = CString::new(profile.join("cache").as_os_str().as_encoded_bytes()).ok()?;
        let cookies = CString::new(
            profile
                .join("cookies.sqlite")
                .as_os_str()
                .as_encoded_bytes(),
        )
        .ok()?;
        Some((data, cache, cookies))
    }) {
        Some((data, cache, cookies)) => unsafe {
            let session = ffi::webkit_network_session_new(data.as_ptr(), cache.as_ptr());
            let manager = ffi::webkit_network_session_get_cookie_manager(session);
            ffi::webkit_cookie_manager_set_persistent_storage(
                manager,
                cookies.as_ptr(),
                ffi::WEBKIT_COOKIE_PERSISTENT_STORAGE_SQLITE,
            );
            ffi::webkit_cookie_manager_set_accept_policy(
                manager,
                ffi::WEBKIT_COOKIE_POLICY_ACCEPT_NO_THIRD_PARTY,
            );
            ffi::webkit_network_session_set_persistent_credential_storage_enabled(
                session,
                glib::ffi::GFALSE,
            );
            session
        },
        None => unsafe { ffi::webkit_network_session_new_ephemeral() },
    };
    unsafe { glib::Object::from_glib_full(session) }
}

/// `push`, keeping only the latest replaceable event of a kind for a view.
fn push(events: &mut Vec<EngineEvent>, event: EngineEvent) {
    let replaceable = matches!(
        event,
        EngineEvent::FrameReady { .. }
            | EngineEvent::TitleChanged { .. }
            | EngineEvent::StatusTextChanged { .. }
            | EngineEvent::LoadingChanged { .. }
            | EngineEvent::CursorChanged { .. }
            | EngineEvent::HistoryChanged { .. }
            | EngineEvent::TextInputChanged { .. }
            | EngineEvent::SemanticsChanged { .. }
            | EngineEvent::FindResult { .. }
    );
    if replaceable {
        let kind = std::mem::discriminant(&event);
        events.retain(|e| std::mem::discriminant(e) != kind || e.view() != event.view());
    }
    events.push(event);
}

/// Tells WebKit a frame it will never see shown is done and free.
fn finish_unshown(view: *mut ffi::WPEView, frame: &Buffer) {
    unsafe {
        ffi::wpe_view_buffer_rendered(view, frame.as_ptr());
        ffi::wpe_view_buffer_released(view, frame.as_ptr());
    }
}

fn toplevel(view: *mut ffi::WPEView) -> *mut ffi::WPEToplevel {
    let view: glib::Object = unsafe { from_glib_none(view.cast::<glib::gobject_ffi::GObject>()) };
    let toplevel: glib::Object = view.property("toplevel");
    toplevel.as_ptr().cast()
}

/// Sets or clears `bits` of the view's toplevel state, keeping the others. WebKit's view follows
/// its toplevel: FULLSCREEN set completes WebKit's entering element fullscreen, cleared completes
/// its leaving, and cleared while an element is fullscreen asks the page to leave.
fn set_toplevel(view: *mut ffi::WPEView, bits: c_uint, on: bool) {
    let toplevel = toplevel(view);
    let state = unsafe { ffi::wpe_toplevel_get_state(toplevel) };
    let state = if on { state | bits } else { state & !bits };
    unsafe { ffi::wpe_toplevel_state_changed(toplevel, state) };
}

/// A CSS cursor name as the api's cursor.
fn cursor(name: &str) -> Cursor {
    const ALL: [Cursor; 35] = [
        Cursor::Default,
        Cursor::None,
        Cursor::ContextMenu,
        Cursor::Help,
        Cursor::Pointer,
        Cursor::Progress,
        Cursor::Wait,
        Cursor::Cell,
        Cursor::Crosshair,
        Cursor::Text,
        Cursor::VerticalText,
        Cursor::Alias,
        Cursor::Copy,
        Cursor::Move,
        Cursor::NoDrop,
        Cursor::NotAllowed,
        Cursor::Grab,
        Cursor::Grabbing,
        Cursor::EResize,
        Cursor::NResize,
        Cursor::NeResize,
        Cursor::NwResize,
        Cursor::SResize,
        Cursor::SeResize,
        Cursor::SwResize,
        Cursor::WResize,
        Cursor::EwResize,
        Cursor::NsResize,
        Cursor::NeswResize,
        Cursor::NwseResize,
        Cursor::ColResize,
        Cursor::RowResize,
        Cursor::AllScroll,
        Cursor::ZoomIn,
        Cursor::ZoomOut,
    ];
    ALL.into_iter()
        .find(|c| c.css_name() == name)
        .unwrap_or_default()
}

/// What WebKit's read of the clipboard (`Wanted`) asks the browser: with no paste in flight, a
/// clipboard read of text, as it always was; with one, nothing (the read is held against the
/// paste). A read is never a paste, so it never gets files.
fn page_read(paste_in_flight: bool) -> Option<Service> {
    (!paste_in_flight).then(|| Service::ClipboardRead {
        selection: Selection::Clipboard,
        mime_types: clipboard::TEXT
            .iter()
            .map(|t| t.to_string_lossy().into_owned())
            .collect(),
        limit: CLIPBOARD_LIMIT,
    })
}

/// Evaluates `script` in `page`'s main frame, in the isolated `world` if one is named (the main
/// world otherwise). The result comes back as a note tagged `tag`; nothing waits for it.
fn run_script<T: WpeTarget>(
    page: &Page<T>,
    inbox: &Shared,
    script: &str,
    world: Option<&std::ffi::CStr>,
    tag: Tag,
) -> Result<(), EngineError> {
    let script = CString::new(script).map_err(|_| EngineError::Unsupported("NUL in a script"))?;
    let data = Box::into_raw(Box::new((Rc::downgrade(inbox), page.id, tag)));
    unsafe {
        ffi::webkit_web_view_evaluate_javascript(
            page.web(),
            script.as_ptr(),
            -1,
            world.map_or(std::ptr::null(), |w| w.as_ptr()),
            std::ptr::null(),
            std::ptr::null_mut(),
            Some(script_done),
            data.cast(),
        );
    }
    Ok(())
}

unsafe extern "C" fn script_done(
    source: *mut glib::gobject_ffi::GObject,
    result: *mut ffi::GAsyncResult,
    data: glib::ffi::gpointer,
) {
    let data = unsafe { Box::from_raw(data.cast::<(Weak<RefCell<view::Inbox>>, ViewId, Tag)>()) };
    let (inbox, view, tag) = *data;
    let mut error = std::ptr::null_mut();
    let value = unsafe {
        ffi::webkit_web_view_evaluate_javascript_finish(source.cast(), result, &mut error)
    };
    let outcome = if value.is_null() {
        let error: glib::Error = unsafe { from_glib_full(error) };
        Err(error.message().to_owned())
    } else {
        // NULL when converting the value threw: a panic here would cross into C.
        let text = unsafe { ffi::jsc_value_to_string(value) };
        let outcome = if text.is_null() {
            Err("the script's result has no string form".to_owned())
        } else {
            let text: glib::GString = unsafe { from_glib_full(text) };
            Ok(text.to_string())
        };
        unsafe { glib::gobject_ffi::g_object_unref(value.cast()) };
        outcome
    };
    let note = match tag {
        Tag::Test => Note::Script(outcome),
        tag => Note::Semantic(tag, outcome),
    };
    if let Some(inbox) = inbox.upgrade() {
        inbox.borrow_mut().notes.push((view, note));
    }
}

impl<T: WpeTarget> EngineRuntime for WpeRuntime<T> {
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
        if self.pages.contains_key(&view) {
            return Err(EngineError::Runtime(format!("{view:?} is open already")));
        }
        if let Some(reason) = target.unsupported() {
            return Err(EngineError::Unsupported(reason));
        }
        let display = target.wayland_display()?;
        let inbox = Rc::clone(&self.inbox);
        // The screen WebKit's pages see (before the first page starts): the output's rate, and
        // the view's size, or a stand-in until the first placement gives it room.
        let size = target.metrics().rect().size();
        let screen = match (size.width as i32, size.height as i32) {
            (w, h) if w > 0 && h > 0 => (w, h),
            _ => FALLBACK_SCREEN,
        };
        let mhz = target.refresh_mhz().unwrap_or(DEFAULT_REFRESH_MHZ);
        let platform = self.platform(display, mhz, screen)?;
        let slot = match platform.wayland.is_some() {
            true => Some(
                target
                    .open_slot(platform.wayland.as_ref().expect("a Wayland presenter"))
                    .map_err(EngineError::Runtime)?,
            ),
            false => None,
        };
        let web_view =
            glib::Object::builder_with_type(unsafe { from_glib(ffi::webkit_web_view_get_type()) })
                .property("display", platform.display.clone())
                .property(
                    "web-context",
                    &platform.context.get_or_insert_with(WebContext::new).context,
                )
                .property("network-session", platform.session.clone())
                .build();
        let settings: glib::Object =
            unsafe { from_glib_none(ffi::webkit_web_view_get_settings(web_view.as_ptr().cast())) };
        // Camera and microphone reach the page only through the browser's permission service;
        // element fullscreen is reported to the browser (`FullscreenChanged`), which decides.
        settings.set_property("enable-media-stream", true);
        settings.set_property("enable-fullscreen", true);
        if let Some(agent) = &self.config.user_agent {
            settings.set_property("user-agent", agent);
        }
        let wpe: *mut ffi::WPEView =
            unsafe { ffi::webkit_web_view_get_wpe_view(web_view.as_ptr().cast()) };
        let wpe_view: View =
            unsafe { glib::Object::from_glib_none(wpe.cast::<glib::gobject_ffi::GObject>()) }
                .downcast()
                .map_err(|_| {
                    EngineError::Runtime("WebKit made a view of another platform".into())
                })?;
        let sink = Rc::downgrade(&inbox);
        wpe_view.set_sink(Some(Rc::new(move |call| {
            let Some(inbox) = sink.upgrade() else {
                return;
            };
            let mut inbox = inbox.borrow_mut();
            match call {
                Call::Frame(buffer, damage) => {
                    inbox.notes.push((view, Note::Frame(buffer, damage)))
                }
                Call::Cursor(name) => inbox.facts.entry(view).or_default().cursor = Some(name),
                Call::Ime(ime) => inbox.notes.push((view, Note::Ime(ime))),
            }
        })));
        view::connect(&web_view, &inbox, view);
        unsafe { ffi::webkit_web_view_set_zoom_level(web_view.as_ptr().cast(), options.zoom) };
        let metrics = target.metrics();
        self.pages.insert(
            view,
            Page {
                id: view,
                web_view,
                view: wpe_view,
                input: Input::default(),
                pending: None,
                pending_damage: PendingDamage::Full,
                presented: None,
                shown: None,
                reshow: false,
                navigator: Default::default(),
                loading: false,
                requests: Vec::new(),
                paste: None,
                held: Vec::new(),
                text_input: None,
                semantics: Default::default(),
                find: Default::default(),
                fullscreen: None,
                epoch: metrics.epoch(),
                buffer: metrics.buffer(),
                logical: metrics.rect().size(),
                slot,
                target,
            },
        );
        self.apply_metrics(view, metrics);
        self.sync_refresh();
        let wpe = self.pages[&view].wpe();
        unsafe {
            match options.visible {
                true => ffi::wpe_view_map(wpe),
                false => ffi::wpe_view_unmap(wpe),
            }
        }
        self.push(EngineEvent::ViewReady { view });
        self.handle_notes();
        Ok(())
    }

    fn command(&mut self, view: ViewId, command: EngineCommand) -> Result<(), EngineError> {
        self.alive()?;
        // The browser's copy is the user's act on this view: WebKit's clipboard write that
        // follows is this view's, as after a key press in it (`clipboard`).
        if command == EngineCommand::Copy && self.pages.contains_key(&view) {
            self.note_input(view);
        }
        // The browser's paste is the user's act on this view, as its paste key is: the paste
        // starts as the key starts it, and WebKit's own paste (the page's `paste` event, then
        // its read of the clipboard) is held against it.
        if command == EngineCommand::Paste {
            if !self.pages.contains_key(&view) {
                return Err(EngineError::UnknownView(view));
            }
            self.note_input(view);
            self.start_paste(view);
            let web = self.pages[&view].web();
            unsafe { ffi::webkit_web_view_execute_editing_command(web, c"Paste".as_ptr()) };
            return Ok(());
        }
        let page = self
            .pages
            .get_mut(&view)
            .ok_or(EngineError::UnknownView(view))?;
        let web = page.web();
        // Done after the match, once `page` is no longer borrowed: both call back into the runtime.
        enum Then {
            Nothing,
            Watch,
            Act(String, sighurt_api::semantic::NodeId),
            Hints(DocumentGeneration, RequestId),
        }
        let mut then = Then::Nothing;
        match command {
            EngineCommand::Navigate { navigation, url } => {
                let address = CString::new(url.clone())
                    .map_err(|_| EngineError::Unsupported("NUL in a URL"))?;
                page.navigator.load(navigation, url);
                unsafe { ffi::webkit_web_view_load_uri(web, address.as_ptr()) };
            }
            EngineCommand::Reload {
                navigation,
                bypass_cache,
            } => {
                if page.navigator.document().is_none() {
                    // Nothing to reload: WebKit would do nothing.
                    self.push(cancelled(view, navigation));
                    return Ok(());
                }
                page.navigator.request(navigation);
                match bypass_cache {
                    true => unsafe { ffi::webkit_web_view_reload_bypass_cache(web) },
                    false => unsafe { ffi::webkit_web_view_reload(web) },
                }
            }
            EngineCommand::Stop => {
                unsafe { ffi::webkit_web_view_stop_loading(web) };
                // A load WebKit started fails by itself; a request it hasn't started yet
                // never will.
                if let Some(navigation) = page.navigator.stopped() {
                    self.push(cancelled(view, navigation));
                }
            }
            EngineCommand::Traverse { navigation, delta } => {
                let item = unsafe {
                    let list = ffi::webkit_web_view_get_back_forward_list(web);
                    match delta {
                        0 => std::ptr::null_mut(),
                        delta => ffi::webkit_back_forward_list_get_nth_item(list, delta),
                    }
                };
                if item.is_null() {
                    self.push(cancelled(view, navigation));
                    return Ok(());
                }
                page.navigator.request(navigation);
                unsafe { ffi::webkit_web_view_go_to_back_forward_list_item(web, item) };
            }
            EngineCommand::SetMetrics(metrics) => self.apply_metrics(view, metrics),
            EngineCommand::SetVisibility(visible) => {
                unsafe {
                    match visible {
                        true => ffi::wpe_view_map(page.wpe()),
                        false => ffi::wpe_view_unmap(page.wpe()),
                    }
                }
                // Hiding unmaps the subsurface; its next commit after remapping must damage the
                // whole buffer even when a newer partial-damage frame arrived in the meantime.
                page.pending_damage.mark_full();
                // A target shown again waits for a frame, and a static page renders none: the
                // last one is submitted again unless a newer one waits.
                page.reshow = visible && page.pending.is_none() && page.shown.is_some();
                if visible && (page.pending.is_some() || page.reshow) {
                    self.push(EngineEvent::FrameReady { view });
                }
            }
            EngineCommand::SetFocus(focused) => {
                let wpe = page.wpe();
                if focused {
                    unsafe { ffi::wpe_view_focus_in(wpe) };
                } else {
                    for event in page.input.release_keys(&page.view) {
                        unsafe {
                            ffi::wpe_view_event(wpe, event);
                            ffi::wpe_event_unref(event);
                        }
                    }
                    unsafe { ffi::wpe_view_focus_out(wpe) };
                }
            }
            EngineCommand::SetZoom(zoom) => unsafe {
                ffi::webkit_web_view_set_zoom_level(web, zoom)
            },
            EngineCommand::Input(event) => self.input(view, event.kind),
            EngineCommand::AnswerNavigation { request, allow } => {
                if let Some(index) = page.held.iter().position(|(r, ..)| *r == request) {
                    let (_, navigation, since) = page.held.remove(index);
                    log::debug!(
                        target: TIMING,
                        "wpe-timing navigation-answered view={} held_ms={:.3}",
                        view.serial(),
                        since.elapsed().as_secs_f64() * 1e3
                    );
                    if allow {
                        navigation.allow();
                    }
                }
            }
            EngineCommand::ResolveServiceRequest { request, result } => {
                match page.answer(request, result) {
                    Answer::None => {}
                    Answer::Paste(text) => {
                        if let Some(clipboard) =
                            self.platform.as_ref().and_then(|p| p.display.clipboard())
                        {
                            clipboard.grant(text);
                            unsafe {
                                ffi::webkit_web_view_execute_editing_command(web, c"Paste".as_ptr())
                            };
                        }
                    }
                    Answer::Withdraw(requests) => {
                        for request in requests {
                            self.push(EngineEvent::ServiceCancelled { view, request });
                        }
                    }
                    Answer::Pasted(result) => self.pasted(view, request, result),
                    Answer::Download(pending, destination) => {
                        self.start_download(request, pending, destination)
                    }
                }
            }
            EngineCommand::SetSemantics(on) => {
                page.semantics.on = on;
                page.semantics.again = false;
                page.semantics.due = None;
                if on {
                    then = Then::Watch;
                }
            }
            EngineCommand::Semantic { document, action } => {
                // An action for another document is dropped here: its nodes are gone. The script
                // is not logged.
                if page.navigator.document() == Some(document) {
                    then = Then::Act(sighurt_semantic::action_script(&action), action.node());
                }
            }
            EngineCommand::Find(find) => {
                let controller = page.find_controller();
                match find {
                    FindCommand::Search {
                        search,
                        document,
                        text,
                        case_sensitive,
                    } => {
                        let text = CString::new(text)
                            .map_err(|_| EngineError::Unsupported("NUL in find text"))?;
                        // A search for another document is dropped: it is gone.
                        if page.navigator.document() == Some(document)
                            && page.find.ask(search, document, true)
                        {
                            let mut options = ffi::WEBKIT_FIND_OPTIONS_WRAP_AROUND;
                            if !case_sensitive {
                                options |= ffi::WEBKIT_FIND_OPTIONS_CASE_INSENSITIVE;
                            }
                            unsafe {
                                ffi::webkit_find_controller_search(
                                    controller,
                                    text.as_ptr(),
                                    options,
                                    view::MAX_MATCHES,
                                )
                            };
                        }
                    }
                    FindCommand::Next { search } | FindCommand::Previous { search } => {
                        // A move of a search the view no longer has does nothing.
                        let current = page.find.current.filter(|&(s, _)| s == search);
                        if let Some((_, document)) = current {
                            if page.find.ask(search, document, false) {
                                let forward = matches!(find, FindCommand::Next { .. });
                                unsafe {
                                    match forward {
                                        true => ffi::webkit_find_controller_search_next(controller),
                                        false => {
                                            ffi::webkit_find_controller_search_previous(controller)
                                        }
                                    }
                                }
                            }
                        }
                    }
                    FindCommand::Stop { search } => {
                        if page.find.is_current(search) {
                            page.find.current = None;
                            unsafe { ffi::webkit_find_controller_search_finish(controller) };
                        }
                    }
                }
            }
            EngineCommand::Hints { request, document } => {
                // A request for another document is dropped: the core has ended its hint mode.
                if page.navigator.document() == Some(document) {
                    then = Then::Hints(document, request);
                }
            }
            // WebKit's own copy: the page's `copy` event, then the selection through its
            // clipboard (`ClipboardCall::Written`), a request like any of the page's.
            EngineCommand::Copy => unsafe {
                ffi::webkit_web_view_execute_editing_command(web, c"Copy".as_ptr())
            },
            EngineCommand::Paste => unreachable!("handled before the page is borrowed"),
            EngineCommand::ExitFullscreen => {
                // The toplevel leaving fullscreen asks the page to leave; `leave-fullscreen`
                // reports it. With nothing fullscreen, nothing to do.
                if page.fullscreen.is_some() {
                    set_toplevel(page.wpe(), ffi::WPE_TOPLEVEL_STATE_FULLSCREEN, false);
                }
            }
        }
        match then {
            Then::Nothing => {}
            Then::Watch => {
                self.listen(view);
                self.extract(view);
            }
            Then::Act(script, node) => {
                if let Some(page) = self.pages.get(&view) {
                    if let Some(document) = page.navigator.document() {
                        run_script(
                            page,
                            &self.inbox,
                            &script,
                            Some(semantic::WORLD),
                            Tag::Action(document, node),
                        )?;
                    }
                }
            }
            // In the extraction's isolated world, where its node ids are. WebKit keeps a named
            // world only while something holds it: without the message handler registered in it
            // (semantics off, as in the window), the world and the hint ids would be gone before
            // the action that follows a label looks them up ("missing").
            Then::Hints(document, request) => {
                self.listen(view);
                if let Some(page) = self.pages.get(&view) {
                    run_script(
                        page,
                        &self.inbox,
                        sighurt_semantic::HINTS.as_str(),
                        Some(semantic::WORLD),
                        Tag::Hints { document, request },
                    )?;
                }
            }
        }
        self.handle_notes();
        Ok(())
    }

    fn pump(&mut self, events: &mut Vec<EngineEvent>) -> PumpStatus {
        if self.shut_down {
            return PumpStatus::Idle;
        }
        let mut next = None;
        if self.failed.is_none() {
            self.sync_refresh();
            self.release_buffers();
            self.serve_cookies();
            next = self.glib.as_mut().and_then(GlibLoop::iterate);
            self.handle_notes();
            self.kick_mutations();
            let now = Instant::now();
            for page in self.pages.values_mut() {
                if let Some(navigation) = page.navigator.expire(now) {
                    push(&mut self.events, cancelled(page.id, navigation));
                }
            }
            let semantic = self
                .pages
                .values()
                .filter_map(|p| {
                    p.semantics
                        .deadline()
                        .into_iter()
                        .chain(p.navigator.deadline())
                        .min()
                })
                .min();
            next = match (next, semantic) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            if let Some(clipboard) = self.platform.as_ref().and_then(|p| p.display.clipboard()) {
                clipboard.expire();
            }
            // A paste whose text WebKit did not read while it was granted is over; one whose
            // script did not answer in time too, and its files may not have arrived.
            for page in self.pages.values_mut() {
                let due = page
                    .paste
                    .as_ref()
                    .and_then(|p| match (p.granted, p.script) {
                        (Some(until), _) => Some((until, None)),
                        (None, Some(until)) => Some((until, Some(p.request))),
                        (None, None) => None,
                    });
                match due {
                    Some((until, request)) if until <= now => {
                        page.paste = None;
                        if let Some(request) = request {
                            log::debug!("wpe: paste {request:?}: the script did not answer");
                            self.events.push(EngineEvent::PasteOutcome {
                                view: page.id,
                                request,
                                outcome: PasteOutcome::Failed,
                            });
                        }
                    }
                    Some((until, _)) => next = Some(next.map_or(until, |n| n.min(until))),
                    None => {}
                }
            }
        }
        events.append(&mut self.events);
        match next {
            None => PumpStatus::Idle,
            Some(at) if at <= Instant::now() => PumpStatus::Pending { deadline: None },
            Some(at) => PumpStatus::Pending { deadline: Some(at) },
        }
    }

    fn present(&mut self, view: ViewId, permit: T::Permit) -> Result<PresentOutcome, EngineError> {
        self.alive()?;
        let start = Instant::now();
        self.sync_refresh();
        self.release_buffers();
        self.alive()?;
        let page = self
            .pages
            .get_mut(&view)
            .ok_or(EngineError::UnknownView(view))?;
        let epoch = T::permit_epoch(&permit);
        let unchanged = match page.presented == Some(epoch) {
            true => PresentOutcome::Unchanged,
            false => PresentOutcome::NotReady,
        };
        // A retired Wayland permit keeps the old outcome: Unchanged when that epoch was
        // submitted. A CPU permit names one layout; one for a layout the view has left is
        // not ready, even when that layout was shown.
        let current = T::permit_is_current(&permit, page.epoch);
        if current && page.pending.is_none() && page.reshow {
            return self.present_again(view, permit, epoch, unchanged, start);
        }
        if !current || page.pending.is_none() {
            let outcome = if current || page.slot.is_some() {
                unchanged
            } else {
                PresentOutcome::NotReady
            };
            T::dismiss(permit, outcome);
            return Ok(outcome);
        }
        if page.slot.is_some() {
            self.present_wayland(view, permit, epoch, unchanged, start)
        } else {
            self.present_cpu(view, permit, epoch, unchanged, start)
        }
    }

    fn cookie_jar(&self) -> Option<Arc<dyn sighurt_api::services::CookieJar>> {
        Some(Arc::clone(&self.cookie_jar) as Arc<dyn sighurt_api::services::CookieJar>)
    }

    fn cancel_download(&mut self, download: RequestId) -> Result<(), EngineError> {
        if let Some(transfer) = self.downloads.get_mut(&download) {
            transfer.cancelled = true;
            download::cancel(&transfer.object);
            self.handle_notes();
        }
        Ok(())
    }

    fn close_view(&mut self, view: ViewId) {
        if let Some(left) = self.pages.get_mut(&view).and_then(Page::left_fullscreen) {
            self.push(left);
        }
        if self.close(view) {
            self.push(EngineEvent::ViewClosed { view });
        }
    }

    fn shutdown(&mut self) {
        if self.shut_down {
            return;
        }
        self.shut_down = true;
        self.cookie_requests = None;
        let views: Vec<ViewId> = self.pages.keys().copied().collect();
        for view in views {
            // A web process busy in a page's script (a loop, a huge DOM, a canvas filled each
            // frame) never reads WebKit's request to end, and outlived sig, its CPU with it.
            // Nothing of the session is in a web process: end each, as a crash would.
            if let Some(page) = self.pages.get(&view) {
                unsafe { ffi::webkit_web_view_terminate_web_process(page.web()) };
            }
            self.close(view);
        }
        self.in_flight.clear();
        // Transfers end with the runtime, silently; WebKit's intermediate file goes with them
        // (the browser removes its own files).
        for (_, mut transfer) in self.downloads.drain() {
            transfer.disconnect();
            download::cancel(&transfer.object);
            let _ = std::fs::remove_file(&transfer.partial);
        }
        // Let WebKit finish tearing its views down (their buffers hold our wl_buffers).
        if let Some(glib) = self.glib.as_mut() {
            for _ in 0..8 {
                glib.iterate();
            }
        }
        // Dropped after the borrow ends: the notes hold WebKit objects, and a signal their
        // release emits would borrow the inbox again (a panic in a C callback aborts).
        let notes = std::mem::take(&mut *self.inbox.borrow_mut());
        drop(notes);
        self.events.clear();
        let offscreen = self
            .platform
            .as_ref()
            .is_some_and(|platform| platform.wayland.is_none());
        if let Some(platform) = self.platform.as_mut() {
            // No tick after this: the observer's timeout goes before the display does.
            platform.display.screen().shutdown();
            for (object, handler) in platform.handlers.drain(..) {
                object.disconnect(handler);
            }
        }
        self.platform = None;
        if offscreen {
            // The network process exits when the session is gone, after this loop runs.
            self.drain_glib(Duration::from_millis(300));
        }
        self.glib = None;
        self.profile_lock = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WebKit's read with no paste in flight is a clipboard read of text, never a paste; with
    /// one in flight it asks nothing (it is held against the paste).
    #[test]
    fn a_read_is_never_a_paste() {
        match page_read(false) {
            Some(Service::ClipboardRead { mime_types, .. }) => {
                assert_eq!(mime_types, ["text/plain;charset=utf-8", "text/plain"])
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(page_read(true), None);
    }

    #[test]
    fn css_cursor_names_map_onto_the_apis() {
        assert_eq!(cursor("pointer"), Cursor::Pointer);
        assert_eq!(cursor("ew-resize"), Cursor::EwResize);
        assert_eq!(cursor("zoom-out"), Cursor::ZoomOut);
        assert_eq!(cursor("no-such-cursor"), Cursor::Default);
    }

    #[test]
    fn replaceable_events_keep_only_the_latest_per_view() {
        let (a, b) = (ViewId::next(), ViewId::next());
        let mut events = Vec::new();
        let title = |view, t: &str| EngineEvent::TitleChanged {
            view,
            title: Some(t.into()),
        };
        push(&mut events, title(a, "1"));
        push(&mut events, EngineEvent::ViewReady { view: a });
        push(&mut events, title(b, "x"));
        push(&mut events, title(a, "2"));
        assert_eq!(
            events,
            [
                EngineEvent::ViewReady { view: a },
                title(b, "x"),
                title(a, "2")
            ]
        );
    }
}
