//! The contract every content engine implements, and what the browser tells an engine.
//!
//! The boundary has four parts: control ([`EngineCommand`], [`EngineRuntime::open_view`],
//! [`EngineRuntime::close_view`]), presentation (a host-managed target and frame permits),
//! services ([`crate::services`]) and semantics ([`crate::events`]). A surface is where an
//! engine draws; it is not the whole boundary.
//!
//! Engines are compiled into `sig` and run in its process. One runtime serves every view of its
//! engine kind. Its calls run on the owner thread; work it does elsewhere wakes that thread
//! through an [`EngineWaker`]. Being in-process makes the contract cooperative: it keeps correct
//! engines correct, and is no sandbox against a compromised one.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::events::EngineEvent;
use crate::geometry::Metrics;
use crate::ids::{DocumentGeneration, NavigationId, RequestId, ViewId};
use crate::input::InputEvent;
use crate::semantic::SemanticAction;
use crate::services::{CookieJar, ServiceResult};

/// One engine kind's runtime, serving any number of views.
///
/// The executable binds [`Self::Target`] and [`Self::FramePermit`] to the Wayland host's target
/// lease and frame permit; the core only ever sees ids, commands and events.
///
/// The trait deliberately doesn't require `Send` or `Sync`: Servo and its rendering context
/// are bound to the thread that created them. Don't make an engine `Send` with an unsafe impl.
///
/// Returning `Ok` from [`open_view`](Self::open_view), [`command`](Self::command) or
/// [`site_data`](Self::site_data) means the request was accepted, not that it finished:
/// results arrive as [`EngineEvent`]s. An operation the engine doesn't support returns
/// [`EngineError::Unsupported`]; it never pretends to succeed.
///
/// # Event delivery
///
/// - Events reach the owner only through [`pump`](Self::pump), including those that
///   `open_view`, `command` or `close_view` queued. The owner therefore pumps a runtime in
///   every loop iteration in which it called it, as well as whenever its [`EngineWaker`] fired
///   or its [`PumpStatus`] deadline passed. Work on the engine's own threads wakes the waker.
/// - Events about one view arrive in the order they happened. The one exception is a
///   replaceable event (see [`pump`](Self::pump)), which supersedes an undelivered earlier one
///   of the same kind for the same view: the earlier is dropped, the later keeps its own place.
/// - A view accepts commands from the moment `open_view` returns `Ok`, queueing them itself if
///   it isn't ready; the owner never has to hold them back until
///   [`EngineEvent::ViewReady`].
pub trait EngineRuntime {
    /// Where a view presents: a host-managed target lease.
    type Target;
    /// Permission to present one frame for one view at one layout epoch. Consumed by
    /// [`present`](Self::present), and not `Clone`.
    type FramePermit;

    /// What this engine supports.
    fn capabilities(&self) -> EngineCapabilities;

    /// Starts opening `view`, which presents into `target`. [`EngineEvent::ViewReady`] follows,
    /// or, if opening fails later, [`EngineEvent::ViewFailed`] and [`EngineEvent::ViewClosed`].
    /// `Err` means the view was never opened: the engine has dropped `target`, and no events
    /// follow. Expensive setup happens off the owner thread where the engine allows it.
    ///
    /// The target's metrics may be empty (see [`Metrics`]); opening still succeeds, and the
    /// engine defers what needs a size, such as a GL context, until they are not.
    fn open_view(
        &mut self,
        view: ViewId,
        options: ViewOptions,
        target: Self::Target,
    ) -> Result<(), EngineError>;

    /// Hands `command` to `view`.
    fn command(&mut self, view: ViewId, command: EngineCommand) -> Result<(), EngineError>;

    /// Lists or forgets site data this runtime keeps. It needs no view: a browser can forget a
    /// site while none of its pages are open. `Ok` means the request was accepted. The outcome
    /// arrives later from [`pump`](Self::pump), as [`EngineEvent::SitesListed`] or
    /// [`EngineEvent::SiteDataDone`], carrying the request's id. The default refuses.
    fn site_data(&mut self, _request: SiteDataRequest) -> Result<(), EngineError> {
        Err(EngineError::Unsupported("site data"))
    }

    /// Stops the transfer this runtime carries out for the download `download`
    /// ([`DownloadSource::Engine`](crate::services::DownloadSource::Engine)), whose view may
    /// be gone: it removes what it wrote, and [`EngineEvent::DownloadEnded`] follows from
    /// [`pump`](Self::pump). Stopping one that has ended does nothing. The default refuses: an
    /// engine that starts no such transfer has none to stop.
    fn cancel_download(&mut self, _download: RequestId) -> Result<(), EngineError> {
        Err(EngineError::Unsupported("downloads"))
    }

    /// The cookies of this runtime's pages, for the browser's own fetch of a download one of
    /// them asked for ([`DownloadSource::Url`](crate::services::DownloadSource::Url)). The
    /// default has none: such a fetch sends no cookie.
    fn cookie_jar(&self) -> Option<Arc<dyn CookieJar>> {
        None
    }

    /// Does a bounded slice of the work that is due and appends what happened to `events`.
    /// Returns whether more work is pending, so the owner loop knows when to call again and
    /// when it may sleep: with work left over, the engine stops and returns
    /// `Pending { deadline: None }`, so the owner handles input before pumping again. The loop
    /// cannot preempt a pump, so a runtime keeps each one short.
    ///
    /// Replaceable events, which state the latest value of something, are coalesced: an engine
    /// keeps only the latest [`TitleChanged`](EngineEvent::TitleChanged),
    /// [`StatusTextChanged`](EngineEvent::StatusTextChanged),
    /// [`CursorChanged`](EngineEvent::CursorChanged),
    /// [`LoadingChanged`](EngineEvent::LoadingChanged),
    /// [`HistoryChanged`](EngineEvent::HistoryChanged),
    /// [`TextInputChanged`](EngineEvent::TextInputChanged),
    /// [`SemanticsChanged`](EngineEvent::SemanticsChanged),
    /// [`FindResult`](EngineEvent::FindResult) and
    /// [`FrameReady`](EngineEvent::FrameReady) per view until it is delivered, so a page
    /// changing its title in a loop adds one event, not millions. Every other event, including
    /// a site-data report and [`FullscreenChanged`](EngineEvent::FullscreenChanged) (entering
    /// and leaving both matter), is ordered and delivered, none dropped.
    fn pump(&mut self, events: &mut Vec<EngineEvent>) -> PumpStatus;

    /// Paints and submits `view`'s latest frame, if it has one for the permit's layout epoch.
    fn present(
        &mut self,
        view: ViewId,
        permit: Self::FramePermit,
    ) -> Result<PresentOutcome, EngineError>;

    /// Closes `view`: it stops presenting and accepting commands, drops its pending service
    /// requests, and releases its resources on the owner thread, graphics contexts before the
    /// target they draw to. [`EngineEvent::ViewClosed`] follows. Closing an unknown view does
    /// nothing.
    fn close_view(&mut self, view: ViewId);

    /// Shuts the runtime down, on the owner thread, before returning: closes every view still
    /// open (their graphics contexts first), releases every target lease, then shuts the engine
    /// itself down. This is the explicit order the host relies on; nothing native is left for
    /// `Drop`. The browser is exiting, so no events are reported for it. The executable calls
    /// it for every runtime before releasing the Wayland host.
    ///
    /// Afterwards [`open_view`](Self::open_view), [`command`](Self::command) and
    /// [`present`](Self::present) return [`EngineError::Runtime`], [`pump`](Self::pump)
    /// returns [`PumpStatus::Idle`], and calling `shutdown` again does nothing.
    fn shutdown(&mut self);
}

/// The optional operations an engine supports. The core uses these to decide what to do, the
/// chrome to explain what is unavailable. The default supports nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EngineCapabilities {
    /// Back and forward within the engine's own session history.
    pub history_traversal: bool,
    /// Input-method composition (preedit and commit), beyond plain key events.
    pub text_input: bool,
    /// An accessibility tree for its content.
    pub accessibility: bool,
    /// Screenshots of a view's content.
    pub screenshots: bool,
    /// Find in page ([`EngineCommand::Find`]).
    pub find_in_page: bool,
    /// Page zoom ([`EngineCommand::SetZoom`]).
    pub page_zoom: bool,
    /// Pointer lock.
    pub pointer_lock: bool,
    /// Requests for native popups (select menus, context menus, dialogs) for the host to show.
    /// The API has no requests for these yet (deferred to M4), so engines report `false`.
    pub native_popups: bool,
    /// Each view runs in an operating-system process of its own (WebKit's web process), so a
    /// view kept alive while hidden, such as a page in a tab's history, costs that process. Not
    /// an operation: the core keeps fewer such views alive.
    pub process_per_view: bool,
    /// Snapshots of a document's content as structure, and actions on its nodes
    /// ([`crate::semantic`]; [`EngineCommand::SetSemantics`], [`EngineCommand::Semantic`]).
    pub semantics: bool,
    /// Cookies, storage, caches and HSTS this engine can list and forget per site
    /// ([`EngineRuntime::site_data`]). All false means it keeps none, and the core does not
    /// ask it.
    pub site_data: SiteDataKinds,
    /// A document can show an element fullscreen inside the view, reported as
    /// [`EngineEvent::FullscreenChanged`] and left with [`EngineCommand::ExitFullscreen`].
    pub fullscreen: bool,
    /// Link hints ([`EngineCommand::Hints`]): the things one can activate in the viewport, with
    /// the nodes [`EngineCommand::Semantic`] takes. Only an engine with
    /// [`semantics`](Self::semantics) can have it.
    pub hints: bool,
    /// Copying the document's selection with the engine's own copy ([`EngineCommand::Copy`]).
    pub copy: bool,
    /// Pasting the clipboard where the document's focus is, as the engine's own paste key does
    /// ([`EngineCommand::Paste`]).
    pub paste: bool,
    /// Reloading past the engine's HTTP cache ([`EngineCommand::Reload`] with `bypass_cache`).
    pub reload_bypass_cache: bool,
}

/// Which kinds of site data an engine keeps, and can list or forget.
///
/// The default is none. An engine reports the kinds a forget actually covered in
/// [`SiteDataOutcome`](crate::events::SiteDataOutcome); a kind it has no per-site API for stays
/// false there even when this says the engine keeps it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SiteDataKinds {
    /// Cookies.
    pub cookies: bool,
    /// Web storage: local storage, session storage, and whatever else of the engine's storage
    /// a per-site forget reaches (IndexedDB, where the engine's API includes it).
    pub storage: bool,
    /// HTTP caches.
    pub caches: bool,
    /// HSTS state.
    pub hsts: bool,
}

impl SiteDataKinds {
    /// No kind. What an engine that keeps no site data reports, and the default.
    pub const NONE: Self = Self {
        cookies: false,
        storage: false,
        caches: false,
        hsts: false,
    };

    /// Whether any kind is set.
    pub const fn any(self) -> bool {
        self.cookies || self.storage || self.caches || self.hsts
    }
}

/// Whose site data a request names: the browser's key, not an engine's own grouping.
///
/// A host is the string `url`'s `Host` displays: lower-case ASCII (IDNA), an IPv4 address, or
/// an IPv6 address in brackets (`[::1]`). The core parses what the user typed; an engine maps
/// the key onto its own records and reports those names back.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SiteKey {
    /// A host, in the form above.
    Host(String),
    /// `file:` pages, which share one jar.
    LocalFiles,
}

/// A runtime-level request about site data. It addresses the runtime, not a view.
///
/// `Ok` from [`EngineRuntime::site_data`] means it was accepted. The answer is an event from
/// a later [`EngineRuntime::pump`], carrying [`Self::request`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteDataRequest {
    /// List the sites that have data. Answered by [`EngineEvent::SitesListed`].
    List {
        /// Identifies the answer.
        request: RequestId,
    },
    /// Forget one site's data. Answered by [`EngineEvent::SiteDataDone`].
    Forget {
        /// Identifies the outcome.
        request: RequestId,
        /// Which site.
        site: SiteKey,
    },
    /// Forget every site's data. Answered by [`EngineEvent::SiteDataDone`].
    ForgetAll {
        /// Identifies the outcome.
        request: RequestId,
    },
}

impl SiteDataRequest {
    /// The id the answer carries.
    pub fn request(&self) -> RequestId {
        match self {
            Self::List { request } | Self::Forget { request, .. } | Self::ForgetAll { request } => {
                *request
            }
        }
    }
}

/// How a view starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewOptions {
    /// Whether the view starts visible. A hidden view, such as a background tab, keeps its
    /// state but presents nothing until [`EngineCommand::SetVisibility`] shows it. It still has
    /// the page area's non-empty metrics: hiding is not an empty rectangle (see [`Metrics`]).
    pub visible: bool,
    /// Page zoom to start with, as a factor: 1.0 is 100 %. A tab keeps its zoom when it
    /// switches engines.
    pub zoom: f64,
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            visible: true,
            zoom: 1.0,
        }
    }
}

/// What the browser tells a view. Closing is [`EngineRuntime::close_view`].
#[derive(Clone, Debug, PartialEq)]
pub enum EngineCommand {
    /// Load `url`.
    Navigate {
        /// Identifies this navigation in the events it causes.
        navigation: NavigationId,
        /// An absolute URL the core has validated.
        url: String,
    },
    /// Reload the current document.
    Reload {
        /// Identifies the reload in the events it causes.
        navigation: NavigationId,
        /// Fetch the document and what it loads again from the network, past the engine's
        /// cache ([`EngineCapabilities::reload_bypass_cache`]). The core sets it only for an
        /// engine that declares it; one that gets it anyway reloads normally.
        bypass_cache: bool,
    },
    /// Stop loading.
    Stop,
    /// Move through the engine's own session history.
    Traverse {
        /// Identifies the traversal in the events it causes.
        navigation: NavigationId,
        /// Entries to move: -1 is back, 1 is forward.
        delta: i32,
    },
    /// The view's target has new metrics; render at them from now on.
    SetMetrics(Metrics),
    /// Show or hide the view. A hidden view presents nothing and keeps its metrics; what else
    /// it stops (timers, audio, network) is the engine's documented background policy.
    SetVisibility(bool),
    /// Give or take the view's logical focus: the address bar taking focus blurs the page.
    ///
    /// Losing focus releases every key the view received as pressed, modifiers included: the
    /// engine delivers the key-ups to its content itself and stops auto-repeat, exactly as for
    /// [`FocusEvent::Deactivated`](crate::input::FocusEvent::Deactivated). The real releases
    /// go to whoever has focus by then (Ctrl+L: the page got Ctrl down, the address bar gets
    /// Ctrl up). Pointer buttons are unaffected: they stay with the pointer's target until
    /// released.
    SetFocus(bool),
    /// Set page zoom, as a factor: 1.0 is 100 %. Separate from the display scale.
    SetZoom(f64),
    /// Input for the view, with positions surface-local to its target.
    Input(InputEvent),
    /// The answer to one of the view's service requests.
    ResolveServiceRequest {
        /// The request being answered.
        request: RequestId,
        /// The answer.
        result: ServiceResult,
    },
    /// Start or stop reporting the view's content as
    /// [`SemanticsChanged`](crate::events::EngineEvent::SemanticsChanged) snapshots. Off when a
    /// view opens; nothing is extracted while it is off. Turning it on reports the current
    /// document's content.
    SetSemantics(bool),
    /// Act on a node of `document`'s content. The engine drops the action if `document` is no
    /// longer the view's, and refuses it on a node that is gone or doesn't take it; either way it
    /// reports nothing but the snapshots that follow what did happen.
    Semantic {
        /// The document of the snapshot the action was chosen in.
        document: DocumentGeneration,
        /// The action.
        action: SemanticAction,
    },
    /// The answer to the view's
    /// [`NavigationRequested`](crate::events::EngineEvent::NavigationRequested) `request`:
    /// `allow` lets the engine perform the navigation; `false` drops it, and the browser may
    /// open the URL elsewhere. An answer for a request the engine no longer holds does nothing,
    /// and an engine that never asks never gets one.
    AnswerNavigation {
        /// The request being answered.
        request: RequestId,
        /// Whether the engine may perform the navigation.
        allow: bool,
    },
    /// Find in the view's document ([`EngineCapabilities::find_in_page`]). One search per
    /// view: a new [`FindCommand::Search`] replaces the last, and its highlights. Results
    /// arrive as [`EngineEvent::FindResult`]. A move or stop for a search that is not the
    /// view's current one does nothing. An engine without the capability refuses it, and the
    /// core never sends it one.
    Find(FindCommand),
    /// Report what one can activate in the view's viewport now
    /// ([`EngineCapabilities::hints`]), as [`EngineEvent::HintTargets`] with `request` and
    /// `document`: an answer always comes, empty when the document has nothing visible to
    /// activate. Dropped if `document` is no longer the view's. Works whether semantics are
    /// on or off ([`EngineCommand::SetSemantics`]); the nodes it names are the ones
    /// [`EngineCommand::Semantic`] acts on. An engine without the capability refuses it.
    Hints {
        /// Identifies the request in its answer.
        request: RequestId,
        /// The document to look in.
        document: DocumentGeneration,
    },
    /// Leave element fullscreen ([`EngineCapabilities::fullscreen`]);
    /// [`EngineEvent::FullscreenChanged`] with `fullscreen: false` follows. An engine without
    /// the capability refuses it.
    ExitFullscreen,
    /// Copy the document's selection as the engine's own copy does: the page's `copy` event,
    /// then its clipboard write, asked for as a [`Service::ClipboardWrite`](crate::services::Service::ClipboardWrite)
    /// like any of the page's ([`EngineCapabilities::copy`]). With nothing selected the engine
    /// writes nothing. An engine without the capability refuses it.
    Copy,
    /// Paste the clipboard where the document's focus is, as the engine's own paste key does:
    /// the page's `paste` event, then the clipboard through the browser's
    /// [`Service::Paste`](crate::services::Service::Paste) (or the read that engine's key makes),
    /// asked for as the key would ask. The core has counted the command as the user's key press
    /// ([`EngineCapabilities::paste`]). An engine without the capability refuses it.
    Paste,
}

/// What [`EngineCommand::Find`] does. Each names the search it belongs to, so the engine can
/// drop one for a search it no longer has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindCommand {
    /// Start a search, or replace the view's search: select the first match from the view's
    /// current position. Dropped if `document` is no longer the view's.
    Search {
        /// Identifies this search in its [`EngineEvent::FindResult`]s.
        search: RequestId,
        /// The document to search.
        document: DocumentGeneration,
        /// What to find: not empty, at most [`MAX_FIND`](crate::commands::MAX_FIND) bytes.
        text: String,
        /// Whether case matters.
        case_sensitive: bool,
    },
    /// Move to the next match of `search`, wrapping around.
    Next {
        /// The search.
        search: RequestId,
    },
    /// Move to the previous match of `search`, wrapping around.
    Previous {
        /// The search.
        search: RequestId,
    },
    /// End `search` and clear its highlights.
    Stop {
        /// The search.
        search: RequestId,
    },
}

/// Whether a runtime has more work after [`EngineRuntime::pump`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PumpStatus {
    /// Nothing to do until the engine's waker fires.
    Idle,
    /// More work is pending.
    Pending {
        /// When to pump again; `None` means as soon as possible.
        deadline: Option<Instant>,
    },
}

/// What [`EngineRuntime::present`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresentOutcome {
    /// A frame for the permit's layout epoch was submitted to the target. Not evidence that it
    /// has been displayed.
    Submitted,
    /// Nothing changed since the last submission, so nothing was submitted.
    Unchanged,
    /// The view has no frame for the permit's layout epoch yet (it is still rendering at a new
    /// size, say). Nothing was submitted; the host applies its resize fallback.
    NotReady,
}

/// Why an engine call failed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EngineError {
    /// No such view: never opened, or already closed.
    UnknownView(ViewId),
    /// The engine doesn't support this operation (see [`EngineCapabilities`]).
    Unsupported(&'static str),
    /// This view failed; the runtime's other views are unaffected.
    View {
        /// The failed view.
        view: ViewId,
        /// What happened, for the user.
        message: String,
    },
    /// The whole runtime failed.
    Runtime(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownView(view) => write!(f, "no such view: {view:?}"),
            Self::Unsupported(operation) => write!(f, "{operation} is not supported"),
            Self::View { view, message } => write!(f, "{view:?} failed: {message}"),
            Self::Runtime(message) => write!(f, "engine failed: {message}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Wakes the owner loop, from any thread, so it pumps the engine.
///
/// Wakes coalesce: only the first [`wake`](Self::wake) after the owner's
/// [`take`](Self::take) calls the notify function. The owner calls `take` before it pumps, so
/// a wake that arrives during the pump notifies again and is never lost.
#[derive(Clone)]
pub struct EngineWaker(Arc<WakerState>);

struct WakerState {
    pending: AtomicBool,
    notify: Box<dyn Fn() + Send + Sync>,
}

impl EngineWaker {
    /// A waker that calls `notify` to get the owner loop's attention, such as pinging its
    /// event source.
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(WakerState {
            pending: AtomicBool::new(false),
            notify: Box::new(notify),
        }))
    }

    /// Asks for the engine to be pumped. Engines call this.
    pub fn wake(&self) {
        if !self.0.pending.swap(true, Ordering::AcqRel) {
            (self.0.notify)();
        }
    }

    /// Clears the request and returns whether there was one. The owner loop calls this right
    /// before pumping.
    pub fn take(&self) -> bool {
        self.0.pending.swap(false, Ordering::AcqRel)
    }
}

impl fmt::Debug for EngineWaker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineWaker")
            .field("pending", &self.0.pending.load(Ordering::Relaxed))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    fn counting_waker() -> (EngineWaker, Arc<AtomicUsize>) {
        let notified = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&notified);
        let waker = EngineWaker::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        (waker, notified)
    }

    #[test]
    fn wakes_coalesce_until_taken() {
        let (waker, notified) = counting_waker();
        let engine_thread = waker.clone();
        waker.wake();
        engine_thread.wake();
        assert_eq!(notified.load(Ordering::SeqCst), 1);
        assert!(waker.take());
        assert!(!waker.take());
    }

    #[test]
    fn a_wake_during_the_pump_is_not_lost() {
        let (waker, notified) = counting_waker();
        waker.wake();
        assert!(waker.take()); // The owner is about to pump.
        waker.wake(); // The engine finds more work while being pumped.
        assert_eq!(notified.load(Ordering::SeqCst), 2);
        assert!(waker.take());
    }
}
