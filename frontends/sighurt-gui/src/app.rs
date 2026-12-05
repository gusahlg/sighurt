//! The Wayland owner loop, built on calloop, and the wiring of the host, the chrome and the
//! session.
//!
//! Its sources are the Wayland connection (calloop-wayland-source's prepare-read, read,
//! dispatch and flush cycle, inside the host), one ping that engine wakers and service threads
//! share, the signal pipe, the configuration watch, and the host's own timers (key repeat,
//! layout grace periods, clipboard transfers). Pump deadlines and the session's save delay are
//! the loop's wait timeout, not timers of their own.
//!
//! One iteration, after the loop wakes (plan §19):
//!
//! 1. Collect ready input and completions: at most [`MAX_HOST_EVENTS`] host events a pass, with
//!    consecutive pointer motion over the same target coalesced to the latest; key transitions
//!    and everything else keep their order.
//! 2. Hand them to the core (`sighurt_core::update`, inside the session) and carry out its
//!    effects.
//! 3. Deliver engine commands (as effects) and pump every runtime that was called, woke, or
//!    whose deadline passed.
//! 4. Hand their events to the core after the pumps return.
//! 5. Rebuild the chrome's snapshot only when the core said the chrome changed; invalidate only
//!    the chrome surfaces it asks to repaint; apply a placement only when it differs from the
//!    last (or answers a configure).
//! 6. Present whatever the host has permits for: the chrome draws a surface's scene and the
//!    renderer renders it (a scene equal to the surface's last frame commits nothing), engines
//!    present their views. Presenting is a call, so the runtimes are pumped again; steps 1–6
//!    repeat until a pass does nothing, at most [`MAX_PASSES`] times.
//! 7. Flush, and sleep until an event or a real deadline. With work left over, the next
//!    iteration starts without sleeping.
//!
//! The host-event and permit lists, the placement and the buffer-peak sample are reused across
//! passes, so a steady frame does not allocate them. The placement is built only when a view,
//! the window's size or the chrome's layout changed (and while a retiring target is listed), and
//! the keyboard focus worked out only when the core's focus, the shown view or the chrome
//! changed; the last placement applied is still compared before applying one. A snapshot reuses
//! the contained strings of tabs that did not change ([`SnapshotCache`]).
//!
//! Nothing ticks at a fixed rate: an idle browser sleeps until the compositor, an engine, a
//! service or a signal wakes it. Downloads and session writes run on threads of their own.
//!
//! The chrome is the one `[ui] chrome` names when `sig` starts ([`chrome::CHROMES`]), driven
//! through `sighurt_ui::extension::Chrome`: its surfaces are targets by name
//! ([`ChromeTargets`](crate::chrome::ChromeTargets)), created when it first lists them and
//! presenting as the renderer does. The renderer is the one `[ui] renderer` names when `sig`
//! starts ([`crate::render`]); the fonts are loaded once and shared by the chrome (which shapes)
//! and the renderer (which rasterizes). A surface the placement hides is unbound from a pixel
//! renderer, which forgets its last frame: the host detaches a hidden SHM surface's buffer.
//! The chrome's `ChromeAction::Complete` is answered in the same pass, from the runtime's
//! history in memory ([`Session::complete`]), as `ChromeEvent::Completions`; the latest request
//! is answered again when the history forgets or drops visits, so a completion shown can't
//! outlive them.
//!
//! A native renderer (wgpu) binds each chrome target when it is created, keeps the binding across
//! hides (forgetting the last frame, which the host no longer counts as shown), and renders and
//! presents once per permit (`FramePermit::finish`); a frame it puts off invalidates the target
//! for a new permit 16 ms later (a one-shot retry, part of the loop's wait timeout, never a
//! present of its own). A lost surface is bound again once; after that, or when the renderer's
//! first bind or its device fails, the CPU renderer replaces it for the whole window: every chrome
//! surface is unbound, the renderer dropped, and every chrome target retired and made again in
//! shared memory, with the cursor, keyboard focus and text field following (docs/rewrite/RENDER.md
//! §14.4, §15). `SIG_RENDER_FAIL=device` or `=surface` injects such a failure after the native
//! renderer's second frame, for tests; a list (`surface,surface`, `surface,device`) injects the
//! next one two frames after the last, on the same surface (the second `surface` is then the
//! one that falls back).
//!
//! While hint mode shows the engine's labels (`sighurt_core::BrowserState::hints`), the host owns
//! one more target, the hints overlay ([`HintOverlay`]): shared memory over the page area, above
//! every view and chrome surface but the prompt's (which the core never shows with it), taking
//! no pointer input, transparent where no label is. It is
//! drawn by `sighurt_ui::hints::draw` with a CPU backend of its own, whatever `[ui] renderer` is
//! (only shared memory can be transparent), again only when its labels, typed part or page
//! rectangle change; when hint mode ends the target and the backend are dropped, so nothing of
//! it is kept. It never invalidates a chrome surface. A page area or scale that changes while
//! hint mode is on is `BrowserEvent::PageAreaChanged`, which ends it. Its diagnostics role is
//! `hints`.
//!
//! A view's target outlives the view while its engine still holds the lease (Servo keeps a
//! closing view until its GL context is free, and every lease after a crash). The host refuses
//! a placement that leaves out a live target, so such a target is placed hidden until its lease
//! drops (`place_retiring`).
//!
//! Shutdown (plan §20): stop taking input, cancel downloads, write the session (at once, whole),
//! close every view and shut every runtime down (each releases its target leases), wait a moment
//! for the downloads (deleting the files of those still waiting on a server), delete what
//! engines kept only for this run (`storage = "ephemeral"`), unbind every chrome surface from the
//! renderer and drop it, retire the chrome's leases, close the window, and only then drop the
//! host. If a runtime could not shut down (Servo after a crash, decision 54), the frontend is
//! asked to clean up and the process ends with `_exit`, releasing nothing that runtime may still
//! use. With `[session] restore` off, the session is neither read nor written.
//!
//! Must not own: browser policy (the core) or which effect runs (the session). Drawing belongs
//! to the chrome and the engines.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use calloop::generic::Generic;
use calloop::ping::make_ping;
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use sighurt_api::commands::{ScrollAmount, ScrollDirection};
use sighurt_api::engine::{EngineCommand, EngineWaker, PresentOutcome};
use sighurt_api::events::Cursor;
use sighurt_api::geometry::{LogicalSize, Scale, WindowRect};
use sighurt_api::ids::{RequestId, SeatId, TargetId, ViewId, WindowId};
use sighurt_api::input::{InputEvent, InputKind, KeyboardFocus, PointerButton, PointerEvent};
use sighurt_api::services::{ClipboardData, Selection, ServiceError};
use sighurt_core::tabs::{Content, TabSummary};
use sighurt_core::{BrowserEvent, BrowserState, OpenRequest};
use sighurt_render::{
    Backend, CpuBackend, FontSystemHandle, Output, Pen, PixelBuffer, Presents, RenderError,
    RenderOutcome, SurfaceKey,
};
use sighurt_runtime::diagnostics::{
    Diagnostics, FindReport, RendererReport, Report, TabReport, TargetReport,
};
use sighurt_runtime::frontend::Frontend;
use sighurt_runtime::persistence::{self, ConfigWatch, Paths};
use sighurt_runtime::services::{Clipboard, Services};
use sighurt_runtime::session::{Session, SHUTDOWN_BOUND};
use sighurt_runtime::signals::{Request, Signals};
use sighurt_runtime::view::ViewEntry;
use sighurt_ui::extension::{
    contained, Chrome, ChromeAction, ChromeEvent, Completion, SurfaceName, TextField,
    MAX_COMPLETION_TITLE, MAX_COMPLETION_URL, MAX_SURFACES,
};
use sighurt_ui::hints::HintColors;
use sighurt_ui::{Colors, Fonts, HomeInfo, Snapshot};
use sighurt_wayland::{
    FramePermit, Host, HostEvent, InputRegion, Placement, PresentMode, TargetLease,
    TargetPlacement, WindowOptions,
};

use crate::chrome::{self, ChromeTargets, Placing, SnapshotCache};
use crate::{engines, render};

/// Longest page title, in bytes, the window title carries.
const MAX_WINDOW_TITLE: usize = 256;
/// Most host events handled in one pass.
pub const MAX_HOST_EVENTS: usize = 256;
/// Most passes of steps 1–6 in one iteration before the loop goes round without sleeping.
pub const MAX_PASSES: usize = 8;
/// How long after a chrome frame the renderer put off the target asks for a new permit.
const DEFERRED_RETRY: Duration = Duration::from_millis(16);
/// How long a notice of `sig`'s own comes before the page's status text in the status strip.
const NOTICE_FIRST: Duration = Duration::from_secs(5);
/// The most clipboard text the address line takes.
const MAX_PASTE: usize = 1024 * 1024;
/// Clipboard types for text, most preferred first.
const TEXT_TYPES: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];

/// What the command line asks the window to do.
pub struct Options {
    /// URLs and paths to open, as the core takes them.
    pub open: Vec<OpenRequest>,
    /// Where to write the diagnostics as JSON.
    pub diagnostics: Option<PathBuf>,
    /// Set when this browser follows one that crashed (`sig`'s supervisor started it again):
    /// the core's [`sighurt_core::Environment::after_crash`].
    pub after_crash: Option<sighurt_core::AfterCrash>,
    /// The experience `sig` runs, built and checked once by the executable.
    pub experience: sighurt_runtime::registry::Checked,
}

/// What the window checks a configuration against, running `experience`: for `sig
/// --check-config`. Nothing starts.
pub fn environment(experience: sighurt_runtime::registry::Checked) -> sighurt_core::Environment {
    let (mut registry, _) = engines::build();
    registry.use_experience(experience);
    registry.environment(chrome::checks_all(), &Colors::NAMES)
}

/// The Wayland window: the host, the chrome and the targets. The session is beside it, so the
/// two can be borrowed apart.
struct Gui {
    host: Host,
    window: WindowId,
    chrome: Box<dyn Chrome>,
    /// The chrome's name: the configuration's `[ui] chrome` when `sig` started.
    chrome_name: &'static str,
    /// What renders the chrome's scenes: `[ui] renderer` when `sig` started, or the CPU
    /// renderer after a fallback.
    backend: Box<dyn Backend>,
    /// The font system the chrome shapes with, for a renderer started later (a fallback).
    fonts: FontSystemHandle,
    /// What the renderer can't keep itself: its fallbacks, and what a replaced one counted.
    render_history: RenderHistory,
    /// Whether the renderer's description was reported after its first bind (a native
    /// renderer names its adapter only then).
    described: bool,
    /// Chrome targets bound again once after their surface was lost.
    rebound: BTreeSet<TargetId>,
    /// `SIG_RENDER_FAIL`: failures to inject, in order, for tests; the frame count the next
    /// waits for, and the surface the first one hit.
    render_fail: Vec<RenderFail>,
    render_fail_after: u64,
    render_fail_target: Option<TargetId>,
    /// Chrome targets whose frame the renderer put off, and when to ask the host for a new
    /// permit: a bounded one-shot retry, so a renderer that keeps putting frames off can't
    /// spin the loop (RENDER.md §14.4).
    deferred: Vec<(TargetId, Instant)>,
    /// Presented frames' submission-to-display times taken from the host, reused each
    /// iteration.
    presentations: Vec<(TargetId, Duration)>,
    /// The chrome's surfaces as targets, and their leases by name.
    chrome_targets: ChromeTargets,
    leases: BTreeMap<SurfaceName, TargetLease>,
    /// The chrome's latest text field for the input method, and the target it was set on.
    chrome_text: Option<TextField>,
    chrome_text_target: Option<TargetId>,
    /// The pointer's shape over the chrome, for targets made later.
    chrome_cursor: Cursor,
    /// How each engine's views present. Built with the registry, so the two name the same engines.
    modes: Vec<(&'static str, PresentMode)>,
    /// The window's size, from its latest configure.
    size: Option<LogicalSize>,
    /// The placement last applied, and whether the next must be applied even if equal.
    placed: Option<Placement>,
    /// Built when `place_dirty` and compared with `placed`. Cloned only when a placement is
    /// applied.
    placement_buf: Placement,
    /// The chrome half of `placement_buf`, reused each refresh.
    placing_buf: Placing,
    place_now: bool,
    /// What the placement is built from changed: a view was opened, shown, hidden or forgotten,
    /// or the chrome handled an event (its layout is read after each). The placement is built
    /// only then, and while a retiring target is listed (its lease drops unannounced).
    place_dirty: bool,
    /// The core's focus, the shown view's target and the chrome's text target the keyboard
    /// focus was last given from. `None` when it must be worked out again.
    focus_from: Option<(KeyboardFocus, Option<TargetId>, Option<TargetId>)>,
    snapshot_dirty: bool,
    /// The latest notice or download status, for the status strip.
    notice: Option<String>,
    /// Until when that notice comes before the page's own status text.
    notice_first: Option<Instant>,
    /// The chrome's clipboard read in flight.
    paste: Option<RequestId>,
    /// The chrome's latest `ChromeAction::Complete`, not answered yet.
    complete: Option<(RequestId, String)>,
    /// The latest one answered, to answer again when the history forgets visits.
    completed: Option<(RequestId, String)>,
    /// [`Session::history_generation`] when the chrome was last answered.
    history_seen: u64,
    keyboard_target: Option<TargetId>,
    /// The target whose text field the input method has.
    page_text_target: Option<TargetId>,
    /// Targets of forgotten views whose leases their engines still hold, placed hidden.
    retiring: Vec<TargetId>,
    /// Each live view's target, for [`Frontend::scroll`].
    view_targets: BTreeMap<ViewId, TargetId>,
    /// The title the window was last given.
    title: String,
    /// The hints overlay, while there are labels to show.
    hints: Option<HintOverlay>,
    /// The page area and scale hint mode started with (or the last time they were looked at),
    /// while it is on.
    hints_area: Option<(WindowRect, Scale)>,
}

/// The host-owned surface that shows the hint labels, and what it needs to draw them.
struct HintOverlay {
    /// Its target: shared memory, placed over the page area, last in the placement.
    lease: TargetLease,
    /// The CPU renderer of its own: the overlay is transparent, which the chrome's renderer
    /// need not be able to draw.
    backend: CpuBackend,
    /// Shapes the labels' text with the shared font system.
    fonts: Fonts,
    /// What was last asked to be shown: drawn again only when this changes.
    labels: chrome::HintLabels,
}

/// The chrome renderer's fallbacks, kept by the frontend so replacing the renderer doesn't
/// erase them.
#[derive(Default)]
struct RenderHistory {
    fallbacks: u64,
    why: Option<String>,
    /// The renderer replaced, and the frames it rendered.
    replaced: Option<(&'static str, u64)>,
}

/// A renderer failure `SIG_RENDER_FAIL` injects, after the native renderer's second frame:
/// `device` (the renderer is replaced by the CPU one) or `surface` (the surface is bound again,
/// or, the second time on one surface, the renderer is replaced).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RenderFail {
    Device,
    Surface,
}

/// The owner loop's state: the window and the session, and what the loop's sources report.
struct App {
    gui: Gui,
    session: Session<Gui>,
    config_changed: bool,
    signals: Vec<Request>,
    /// Permits for this pass. Reused so a steady frame does not allocate the list.
    permits: Vec<FramePermit>,
    /// Host events for this pass. Reused, like the permits.
    host_events: Vec<HostEvent>,
    /// Buffer peaks sampled after a presentation. Reused.
    buffer_scratch: Vec<(usize, usize, bool)>,
    /// The tabs of the last snapshot, contained, for the next.
    snapshot_cache: SnapshotCache,
    /// What `sig://home` says, contained ([`chrome::home_info`]), and the
    /// `Session::home_generation` it was made from.
    home: Option<(u64, HomeInfo)>,
}

/// Runs the Wayland frontend until it quits.
pub fn run(options: Options, signals: Signals) -> Result<ExitCode, String> {
    let mut event_loop: EventLoop<'static, App> =
        EventLoop::try_new().map_err(|e| format!("cannot create the event loop: {e}"))?;
    let handle = event_loop.handle();
    let host = Host::new(&handle, |app: &mut App| &mut app.gui.host).map_err(|e| e.to_string())?;
    let (ping, wake_source) = make_ping().map_err(|e| e.to_string())?;
    handle
        .insert_source(wake_source, |(), &mut (), _| {})
        .map_err(|e| e.error.to_string())?;
    let mut app = App::new(host, ping, options)?;
    // From here on every way out goes through `App::shutdown`, which releases in §20's order.
    match watch(&handle, signals, app.session.paths()) {
        Ok(()) => app.start(),
        Err(error) => app.fail(error),
    }
    let mut busy = true;
    while !app.session.has_quit() {
        let timeout = if busy {
            Some(Duration::ZERO)
        } else {
            app.timeout()
        };
        if let Err(error) = event_loop.dispatch(timeout, &mut app) {
            app.fail(format!("the event loop failed: {error}"));
            break;
        }
        if timeout != Some(Duration::ZERO) {
            app.session.diagnostics_mut().counters.wakeups += 1;
        }
        busy = app.iterate();
    }
    let code = app.shutdown();
    drop(event_loop);
    Ok(code)
}

/// Adds the signal pipe and the configuration watch to the loop.
fn watch(handle: &LoopHandle<'static, App>, signals: Signals, paths: &Paths) -> Result<(), String> {
    let source = Generic::new(signals, Interest::READ, Mode::Level);
    handle
        .insert_source(source, |_, signals, app| {
            app.signals.extend(signals.take());
            Ok(PostAction::Continue)
        })
        .map_err(|e| e.error.to_string())?;
    let Some(config) = &paths.config else {
        return Ok(());
    };
    match ConfigWatch::new(config) {
        Ok(watch) => {
            let source = Generic::new(watch, Interest::READ, Mode::Level);
            handle
                .insert_source(source, |_, watch, app| {
                    app.config_changed |= watch.changed();
                    Ok(PostAction::Continue)
                })
                .map_err(|e| e.error.to_string())?;
        }
        // No directory yet: the file is read at startup only.
        Err(error) => log::info!("not watching {}: {error}", config.display()),
    }
    Ok(())
}

impl Clipboard for Gui {
    fn read(
        &mut self,
        request: RequestId,
        selection: Selection,
        mime_types: &[String],
        limit: usize,
    ) {
        self.host
            .clipboard_read(request, selection, mime_types, limit);
    }

    fn write(
        &mut self,
        selection: Selection,
        items: Vec<ClipboardData>,
    ) -> Result<(), ServiceError> {
        self.host.clipboard_write(selection, items)
    }

    fn cancel(&mut self, request: RequestId) {
        self.host.clipboard_cancel(request);
    }

    fn offered(&mut self, selection: Selection) -> Option<Vec<String>> {
        Some(self.host.clipboard_offered(selection))
    }
}

impl Frontend for Gui {
    type Target = TargetLease;
    type Permit = FramePermit;

    fn open_target(
        &mut self,
        view: ViewId,
        engine: &str,
    ) -> Result<(TargetId, TargetLease), String> {
        let mode = self
            .modes
            .iter()
            .find(|(name, _)| *name == engine)
            .map(|(_, mode)| *mode)
            .ok_or_else(|| format!("the {engine} engine is not part of this build"))?;
        let lease = self
            .host
            .create_target(self.window, mode, Some(view))
            .map_err(|e| e.to_string())?;
        let id = lease.id();
        self.view_targets.insert(view, id);
        self.layout_changed();
        Ok((id, lease))
    }

    fn place(&mut self, views: &BTreeMap<ViewId, ViewEntry>, diag: &mut Diagnostics) -> bool {
        if !(self.place_dirty || self.place_now || !self.retiring.is_empty()) {
            return false;
        }
        self.place_dirty = false;
        let started = Instant::now();
        if self.fill_placement(views, diag).is_none() {
            self.place_dirty = true;
            return false;
        }
        let same = self.placed.as_ref() == Some(&self.placement_buf);
        diag.placement_built(started.elapsed());
        if !self.place_now && same {
            return false;
        }
        let placement = self.placement_buf.clone();
        match self.host.apply_placement(placement) {
            Ok(()) => {
                diag.counters.placements += 1;
                if let Some(placed) = &mut self.placed {
                    placed.window = self.placement_buf.window;
                    placed.size = self.placement_buf.size;
                    placed.targets.clone_from(&self.placement_buf.targets);
                } else {
                    self.placed = Some(self.placement_buf.clone());
                }
                self.place_now = false;
                true
            }
            Err(error) => {
                // A stale size means a newer configure is queued; it brings its own placement.
                // Until then it is tried again each pass, as it is built again.
                self.place_dirty = true;
                diag.counters.placement_errors += 1;
                diag.error(format!("placement refused: {error}"));
                false
            }
        }
    }

    fn forget_target(&mut self, target: TargetId) {
        // Listed, hidden, until the engine drops the lease.
        self.retiring.push(target);
        self.view_targets.retain(|_, t| *t != target);
        self.layout_changed();
        if self.page_text_target == Some(target) {
            self.host.set_text_input(self.window, target, None);
            self.page_text_target = None;
        }
        if self.keyboard_target == Some(target) {
            self.host.set_keyboard_focus(self.window, None);
            self.keyboard_target = None;
        }
    }

    fn focus(&mut self, focus: KeyboardFocus, queue: &mut VecDeque<BrowserEvent>) {
        self.chrome_event(queue, ChromeEvent::Focus(focus));
    }

    fn line_text(&mut self, text: String, queue: &mut VecDeque<BrowserEvent>) {
        self.chrome_event(queue, ChromeEvent::LineText(text));
    }

    fn find_field(&mut self, text: String, queue: &mut VecDeque<BrowserEvent>) {
        self.chrome_event(queue, ChromeEvent::FindField(text));
    }

    fn chrome_input(&mut self, event: InputEvent, queue: &mut VecDeque<BrowserEvent>) {
        let event = match event.kind {
            InputKind::Key(key) => ChromeEvent::Key(key),
            InputKind::TextInput(text) => ChromeEvent::TextInput(text),
            // Window focus reached the chrome already, whoever has the keyboard.
            InputKind::Focus(_) | InputKind::Pointer(_) => return,
        };
        self.chrome_event(queue, event);
    }

    fn chrome_command(&mut self, action: String, queue: &mut VecDeque<BrowserEvent>) {
        match chrome::command(&chrome::chrome(self.chrome_name), action) {
            Ok(event) => self.chrome_event(queue, event),
            Err(notice) => self.show_notice(notice),
        }
    }

    fn page_cursor(&mut self, target: Option<TargetId>, cursor: Cursor) {
        if let Some(target) = target {
            self.host.set_cursor(target, cursor);
        }
    }

    fn page_text_input(
        &mut self,
        shown: Option<TargetId>,
        state: Option<sighurt_api::input::TextInputState>,
    ) {
        let target = match &state {
            Some(_) => shown,
            None => self.page_text_target,
        };
        if let Some(target) = target {
            self.host.set_text_input(self.window, target, state.clone());
            self.page_text_target = state.map(|_| target);
        }
    }

    fn notice(&mut self, message: String) {
        self.show_notice(message);
    }

    fn withdraw_notice(&mut self, message: &str) {
        if self.notice.as_deref() == Some(message) {
            self.notice = None;
            self.notice_first = None;
            self.snapshot_dirty = true;
        }
    }

    fn fullscreen(&mut self, on: bool) {
        // The compositor answers with a configure, which `WindowConfigured` reports.
        self.host.set_fullscreen(self.window, on);
    }

    fn activate(&mut self, token: &str) {
        self.host.activate(self.window, token);
    }

    fn redraw(&mut self) {
        self.snapshot_dirty = true;
    }

    fn scroll(
        &mut self,
        view: ViewId,
        _direction: ScrollDirection,
        _amount: ScrollAmount,
    ) -> Option<LogicalSize> {
        // Every view's target is placed at the page rectangle.
        let size = self.placing_buf.page.size();
        (self.view_targets.contains_key(&view) && !size.is_empty()).then_some(size)
    }

    fn show(&mut self, _view: ViewId, _visible: bool) {
        // `ViewEntry::visible` is already updated. The next `place` maps or unmaps the target,
        // which is when the core's show and hide took effect before.
        self.layout_changed();
    }

    fn frame_ready(&mut self, target: TargetId) {
        self.host.invalidate(target);
    }

    fn before_forced_exit(&mut self) {
        // Wayland is released by dropping the host, and a leaked engine cannot allow that
        // (decision 54): its threads may still use the connection. Nothing to restore. The
        // terminal frontend restores the terminal here, before `_exit` skips destructors.
    }
}

impl Gui {
    /// Shows `message` in the status strip until another replaces it, for [`NOTICE_FIRST`]
    /// before anything the page says there. Not logged: notices can hold page data (an origin,
    /// a URL, a downloaded file's name).
    fn show_notice(&mut self, message: String) {
        self.notice = Some(message);
        self.notice_first = Some(Instant::now() + NOTICE_FIRST);
        self.snapshot_dirty = true;
    }

    /// Hands `event` to the chrome and carries out what it asks for. Its layout is read after
    /// every event, so the placement is built again.
    fn chrome_event(&mut self, queue: &mut VecDeque<BrowserEvent>, event: ChromeEvent) {
        let actions = self.chrome.handle(event);
        self.layout_changed();
        self.chrome_actions(queue, actions);
    }

    /// What the placement and the keyboard focus are worked out from changed.
    fn layout_changed(&mut self) {
        self.place_dirty = true;
        self.focus_from = None;
    }

    /// Carries out what the chrome asks for.
    fn chrome_actions(&mut self, queue: &mut VecDeque<BrowserEvent>, actions: Vec<ChromeAction>) {
        for action in actions {
            match action {
                ChromeAction::Command(command) => queue.push_back(BrowserEvent::Command(command)),
                ChromeAction::SelectTab(tab) => queue.push_back(BrowserEvent::SelectTab(tab)),
                ChromeAction::CloseTab(tab) => queue.push_back(BrowserEvent::CloseTab(tab)),
                ChromeAction::Focus(focus) => queue.push_back(BrowserEvent::Focus(focus)),
                // The text may be a password: it goes to the core and nowhere else.
                ChromeAction::PromptText { prompt, text } => {
                    queue.push_back(BrowserEvent::PromptText { prompt, text })
                }
                ChromeAction::PromptPick { prompt, choice } => {
                    queue.push_back(BrowserEvent::PromptPick { prompt, choice })
                }
                ChromeAction::Copy(text) => {
                    let item = ClipboardData {
                        mime_type: TEXT_TYPES[0].into(),
                        data: text.into_bytes(),
                    };
                    if let Err(error) = self.host.clipboard_write(Selection::Clipboard, vec![item])
                    {
                        self.show_notice(format!("Copying failed: {error}"));
                    }
                }
                ChromeAction::Paste(request) => {
                    if let Some(old) = self.paste.replace(request) {
                        self.host.clipboard_cancel(old);
                    }
                    let types = TEXT_TYPES.map(String::from);
                    self.host
                        .clipboard_read(request, Selection::Clipboard, &types, MAX_PASTE);
                }
                ChromeAction::TextInput(field) => {
                    self.chrome_text = field;
                    self.sync_chrome_text();
                }
                ChromeAction::Cursor(cursor) => {
                    self.chrome_cursor = cursor;
                    for lease in self.leases.values() {
                        self.host.set_cursor(lease.id(), cursor);
                    }
                }
                ChromeAction::Repaint(surface) => {
                    if let Some(target) = self.target_of(surface) {
                        self.host.invalidate(target);
                    }
                }
                // Answered by the loop, which has the history ([`App::answer_completions`]).
                ChromeAction::Complete { request, prefix } => {
                    self.complete = Some((request, prefix));
                }
            }
        }
    }

    /// Gives the host the chrome's text field, on its surface's target once that has one, and
    /// takes it from the target it was on before.
    fn sync_chrome_text(&mut self) {
        let wanted = self
            .chrome_text
            .as_ref()
            .and_then(|field| self.target_of(field.surface));
        if let Some(old) = self.chrome_text_target.filter(|&old| Some(old) != wanted) {
            self.host.set_text_input(self.window, old, None);
        }
        if let Some(target) = wanted {
            let state = self.chrome_text.as_ref().map(|field| field.state.clone());
            self.host.set_text_input(self.window, target, state);
        }
        self.chrome_text_target = wanted;
    }

    /// Binds the native chrome target `lease` to the renderer; after the renderer's first
    /// bind, reports what it runs on (a native renderer chooses its adapter then).
    fn bind(&mut self, lease: &TargetLease, diag: &mut Diagnostics) -> Result<(), RenderError> {
        // SAFETY: a chrome lease's binding is unbound before the lease is dropped: on a rebind
        // (`App::paint_native`), on a fallback (`Gui::fall_back`) and at shutdown
        // (`App::shutdown`); a lease whose bind failed is dropped unbound.
        let handles = unsafe { lease.gl_handles() }
            .ok_or_else(|| RenderError::Output("not a native target".into()))?;
        // SAFETY: as above.
        unsafe { self.backend.bind(surface_key(lease.id()), &handles) }?;
        for notice in self.backend.take_notices() {
            self.show_notice(notice);
        }
        if !self.described {
            self.described = true;
            diag.chrome_renderer(self.backend.name(), &self.backend.describe());
        }
        Ok(())
    }

    /// Replaces the renderer with the CPU one (RENDER.md §14.4): unbinds every chrome surface,
    /// drops the renderer, and retires every chrome target, so the next placement makes them
    /// again as shared-memory targets, with the cursor, the keyboard and the text field moved
    /// to them.
    fn fall_back(&mut self, why: &str, diag: &mut Diagnostics) {
        let from = self.backend.name();
        for lease in self.leases.values() {
            self.backend.unbind(surface_key(lease.id()));
        }
        let frames = self.backend.stats().frames;
        let cpu: Box<dyn Backend> = Box::new(CpuBackend::new(self.fonts.clone()));
        drop(std::mem::replace(&mut self.backend, cpu));
        self.render_history.fallbacks += 1;
        self.render_history.why = Some(why.to_owned());
        self.render_history.replaced = Some((from, frames));
        diag.renderer_fallback(from, self.backend.name(), why);
        diag.chrome_renderer(self.backend.name(), &self.backend.describe());
        self.described = true;
        self.chrome_targets.set_presents(Presents::Pixels);
        let retiring: Vec<TargetId> = self.leases.values().map(TargetLease::id).collect();
        if let Some(target) = self.chrome_text_target.take() {
            self.host.set_text_input(self.window, target, None);
        }
        if self.keyboard_target.is_some_and(|t| retiring.contains(&t)) {
            self.host.set_keyboard_focus(self.window, None);
            self.keyboard_target = None;
        }
        self.leases.clear();
        self.rebound.clear();
        self.deferred.clear();
        self.place_now = true;
        // The chrome's targets are new: the keyboard focus is worked out again.
        self.layout_changed();
    }

    /// The next failure `SIG_RENDER_FAIL` asks for, for a render of `target`: the first after
    /// the native renderer's second frame, each other two frames after the last, on the target
    /// the first hit.
    fn injected_failure(&mut self, target: TargetId) -> Option<RenderError> {
        let &fail = self.render_fail.first()?;
        let frames = self.backend.stats().frames;
        if self.backend.presents() != Presents::Native
            || frames < self.render_fail_after
            || self.render_fail_target.is_some_and(|first| first != target)
        {
            return None;
        }
        self.render_fail.remove(0);
        self.render_fail_after = frames + 2;
        self.render_fail_target = Some(target);
        Some(match fail {
            RenderFail::Device => RenderError::Device("SIG_RENDER_FAIL=device".into()),
            RenderFail::Surface => RenderError::Surface("SIG_RENDER_FAIL=surface".into()),
        })
    }

    /// The window's layout for the host: every view (only the shown one visible) at the page
    /// rectangle, the targets of forgotten views still leased (hidden), the chrome's surfaces
    /// above them in its order. A surface name the chrome hasn't used before gets a target here.
    /// Fills `placement_buf` from `views` and the chrome. `None` until the window has a size.
    fn fill_placement(
        &mut self,
        views: &BTreeMap<ViewId, ViewEntry>,
        diag: &mut Diagnostics,
    ) -> Option<()> {
        let size = self.size?;
        let window = self.window;
        self.chrome_targets
            .place_into(self.chrome.layout(), size, &mut self.placing_buf);
        for &name in &self.placing_buf.refused {
            diag.error(format!(
                "the chrome uses more than {MAX_SURFACES} surfaces: {name} is not shown"
            ));
        }
        let page = self.placing_buf.page;
        self.placement_buf.window = window;
        self.placement_buf.size = size;
        self.placement_buf.targets.clear();
        for entry in views.values() {
            self.placement_buf.targets.push(TargetPlacement {
                target: entry.target,
                rect: page,
                visible: entry.visible,
                input: InputRegion::Whole,
            });
        }
        let host = &self.host;
        place_retiring(
            &mut self.retiring,
            |target| host.is_live(target),
            page,
            &mut self.placement_buf.targets,
        );
        let surfaces = self.placing_buf.surfaces.len();
        let mut created = false;
        for index in 0..surfaces {
            let name = self.placing_buf.surfaces[index].name;
            let rect = self.placing_buf.surfaces[index].rect;
            let visible = self.placing_buf.surfaces[index].visible;
            let input = self.placing_buf.surfaces[index].input.clone();
            let target = match self.leases.get(name) {
                Some(lease) => lease.id(),
                None => match self
                    .host
                    .create_target(self.window, self.chrome_targets.mode(), None)
                {
                    Ok(lease) => {
                        if lease.mode() == PresentMode::Native {
                            if let Err(error) = self.bind(&lease, diag) {
                                // Never bound: nothing of the renderer refers to it.
                                drop(lease);
                                let why = format!("binding the chrome's {name}: {error}");
                                self.fall_back(&why, diag);
                                return self.fill_placement(views, diag);
                            }
                        }
                        let target = lease.id();
                        self.host.set_cursor(target, self.chrome_cursor);
                        // Its first frame, whatever the chrome asked to repaint before.
                        self.host.invalidate(target);
                        self.leases.insert(name, lease);
                        created = true;
                        target
                    }
                    Err(error) => {
                        diag.error(format!("no target for the chrome's {name}: {error}"));
                        // Tried again next time, as before.
                        self.place_dirty = true;
                        continue;
                    }
                },
            };
            if !visible || rect.size().is_empty() {
                if self.backend.presents() == Presents::Pixels {
                    // The host detaches a hidden SHM surface's buffer: its next frame is drawn
                    // anew.
                    self.backend.unbind(surface_key(target));
                } else {
                    // A native binding stays across a hide (RENDER.md §15), but the host maps
                    // the target shown again only once a new frame is submitted.
                    self.backend.forget_frame(surface_key(target));
                }
            }
            self.placement_buf.targets.push(TargetPlacement {
                target,
                rect,
                visible,
                input,
            });
        }
        if let Some(overlay) = &self.hints {
            // Above every view and chrome surface but the prompt's: a question is above the
            // labels (the core never has both: a prompt ends hint mode).
            let placement = chrome::overlay_placement(overlay.lease.id(), page);
            let prompt = self.leases.get(sighurt_ui::prompt::PROMPT).map(|l| l.id());
            let targets = &mut self.placement_buf.targets;
            match targets.iter().position(|p| Some(p.target) == prompt) {
                Some(at) => targets.insert(at, placement),
                None => targets.push(placement),
            }
        }
        if created {
            self.sync_chrome_text();
        }
        Some(())
    }

    /// Gives the host's logical keyboard focus to whatever the core says has the keyboard: the
    /// chrome's surface with its text field (or its first surface), the shown view, or the
    /// chrome's surface at the page's rectangle while it draws the page.
    fn sync_keyboard_focus(&mut self, focus: KeyboardFocus, shown: Option<TargetId>) {
        let chrome_text = self.chrome_text_target;
        let from = Some((focus, shown, chrome_text));
        if self.focus_from == from {
            return;
        }
        self.focus_from = from;
        let wanted = {
            let layout = self.chrome.layout();
            let leases = &self.leases;
            let listed = |rect: Option<WindowRect>| {
                layout
                    .surfaces
                    .iter()
                    .filter(|surface| rect.is_none_or(|rect| surface.rect == rect))
                    .find_map(|surface| leases.get(surface.name).map(TargetLease::id))
            };
            match focus {
                KeyboardFocus::Chrome => chrome_text.or_else(|| listed(None)),
                KeyboardFocus::Page => shown.or_else(|| {
                    let page = layout.page;
                    listed(Some(page).filter(|page| !page.size().is_empty()))
                }),
            }
        };
        if wanted != self.keyboard_target {
            self.keyboard_target = wanted;
            self.host.set_keyboard_focus(self.window, wanted);
        }
    }

    /// What the status strip shows for `tab`, and where it comes from. A tab's error is shown
    /// there unless the page area shows it (a tab with nothing else to show). While the window
    /// is `fullscreen`, only a fresh notice: the chrome shows itself for it alone, and hides
    /// again when the notice gives way.
    fn status<'a>(
        &'a self,
        tab: &TabSummary<'a>,
        fullscreen: bool,
    ) -> Option<(&'static str, &'a str)> {
        if fullscreen {
            let notice = self
                .notice
                .as_deref()
                .filter(|_| self.notice_first.is_some());
            return notice.map(|text| ("notice", text));
        }
        let error = tab
            .error
            .filter(|_| !matches!(tab.content, Content::Blank))
            .map(|e| e.message.as_str());
        status_line(
            self.notice.as_deref(),
            self.notice_first.is_some(),
            tab.status,
            error,
        )
    }

    /// The chrome's surface that `target` is.
    fn surface_of(&self, target: TargetId) -> Option<SurfaceName> {
        self.leases
            .iter()
            .find(|(_, lease)| lease.id() == target)
            .map(|(&name, _)| name)
    }

    /// Whether `target` is the hints overlay's.
    fn is_hints(&self, target: TargetId) -> bool {
        self.hints
            .as_ref()
            .is_some_and(|overlay| overlay.lease.id() == target)
    }

    /// The target of the chrome's surface `surface`, once it has one.
    fn target_of(&self, surface: SurfaceName) -> Option<TargetId> {
        self.leases.get(surface).map(TargetLease::id)
    }
}

impl App {
    fn new(mut host: Host, ping: calloop::ping::Ping, options: Options) -> Result<Self, String> {
        let paths = Paths::from_env();
        let (mut registry, modes) = engines::build();
        registry.use_experience(options.experience);
        let mut env = registry.environment(chrome::checks_all(), &Colors::NAMES);
        env.after_crash = options.after_crash.clone();
        // A configuration file that can't be used stops sig before anything starts.
        let config = persistence::startup_config(paths.config.as_deref(), &env)?;
        let servo_wake = ping.clone();
        registry.start_at_launch(&config, || EngineWaker::new(move || servo_wake.ping()));
        // Servo's logger, if it started; otherwise env_logger. The ping's clones, in the
        // wakers below, are what keep it alive.
        sighurt_runtime::registry::install_logger();
        let kind = chrome::chrome(config.chrome());
        let fonts = Fonts::system();
        let font_system = fonts.handle();
        let (backend, renderer_notice) = render::start(config.renderer(), &font_system);
        if let Some(why) = &renderer_notice {
            log::warn!("{why}");
        }
        let mut chrome = (kind.new)(fonts);
        let window = WindowId::next();
        let bg = chrome::theme(&config).colors.bg;
        host.create_window(
            window,
            WindowOptions {
                title: "Sighurt".into(),
                app_id: "sighurt".into(),
                background: [bg.r, bg.g, bg.b],
                ..WindowOptions::default()
            },
        );
        let configured = chrome.handle(chrome::configure(&config, kind.name));
        let writer_wake = ping.clone();
        let (session_writer, writer_notice) =
            persistence::session_writer(paths.session.as_deref(), move || writer_wake.ping());
        let services_wake = ping.clone();
        let services = Services::new(move || services_wake.ping());
        let wake = std::sync::Arc::new(move || ping.ping());
        let diag = Diagnostics::new(options.diagnostics);
        diag.chrome_renderer(backend.name(), &backend.describe());
        let mut session = Session::new(
            BrowserState::new(config, env.clone()),
            env,
            registry,
            services,
            paths,
            session_writer,
            diag,
            wake,
        );
        let mut gui = Gui {
            host,
            window,
            chrome,
            chrome_name: kind.name,
            chrome_targets: ChromeTargets::new(backend.presents()),
            described: backend.presents() == Presents::Pixels,
            backend,
            fonts: font_system,
            render_history: RenderHistory::default(),
            rebound: BTreeSet::new(),
            deferred: Vec::new(),
            presentations: Vec::new(),
            render_fail: std::env::var("SIG_RENDER_FAIL")
                .unwrap_or_default()
                .split(',')
                .filter_map(|fail| match fail {
                    "device" => Some(RenderFail::Device),
                    "surface" => Some(RenderFail::Surface),
                    _ => None,
                })
                .collect(),
            render_fail_after: 2,
            render_fail_target: None,
            leases: BTreeMap::new(),
            chrome_text: None,
            chrome_text_target: None,
            chrome_cursor: Cursor::Default,
            modes,
            size: None,
            placed: None,
            placement_buf: Placement {
                window,
                size: LogicalSize::default(),
                targets: Vec::new(),
            },
            placing_buf: Placing::default(),
            place_now: false,
            place_dirty: true,
            focus_from: None,
            snapshot_dirty: true,
            notice: None,
            notice_first: None,
            paste: None,
            complete: None,
            completed: None,
            history_seen: 0,
            keyboard_target: None,
            page_text_target: None,
            retiring: Vec::new(),
            hints: None,
            hints_area: None,
            view_targets: BTreeMap::new(),
            title: "Sighurt".into(),
        };
        gui.chrome_actions(session.queue_mut(), configured);
        session.queue_mut().push_back(BrowserEvent::Start {
            session: None,
            open: options.open,
        });
        for notice in [writer_notice, renderer_notice].into_iter().flatten() {
            gui.show_notice(notice);
        }
        Ok(Self {
            gui,
            session,
            config_changed: false,
            signals: Vec::new(),
            permits: Vec::new(),
            host_events: Vec::new(),
            buffer_scratch: Vec::new(),
            snapshot_cache: SnapshotCache::default(),
            home: None,
        })
    }

    /// Restores the session, unless `[session] restore` is off, and opens the command line's
    /// pages.
    fn start(&mut self) {
        let restore = self.session.core().config().restore_session();
        let path = self.session.paths().session.as_deref().filter(|_| restore);
        let restored = match path.map(persistence::load_session) {
            Some(Ok(session)) => session,
            Some(Err(error)) => {
                self.gui
                    .show_notice(format!("The saved tabs can't be restored: {error}"));
                None
            }
            None => None,
        };
        if let Some(BrowserEvent::Start { session: slot, .. }) =
            self.session.queue_mut().front_mut()
        {
            *slot = restored;
        }
        self.session.run_core(&mut self.gui);
    }

    /// One iteration of the loop, after it woke. Returns whether work is left that shouldn't
    /// wait: the next iteration then starts at once.
    fn iterate(&mut self) -> bool {
        self.session.diagnostics_mut().counters.iterations += 1;
        self.handle_signals();
        self.record_presentations();
        // The watch saw the file change.
        if std::mem::take(&mut self.config_changed) {
            self.reload_config();
        }
        let now = Instant::now();
        let host = &mut self.gui.host;
        self.gui.deferred.retain(|&(target, at)| {
            let due = at <= now;
            if due {
                host.invalidate(target);
            }
            !due
        });
        if self
            .gui
            .notice_first
            .is_some_and(|until| until <= Instant::now())
        {
            self.gui.notice_first = None;
            self.gui.snapshot_dirty = true;
        }
        let mut busy = true;
        for _ in 0..MAX_PASSES {
            let mut worked = self.drain_host_events();
            worked |= self.session.service_completions(&mut self.gui);
            // sig://config's editor ended, which the watch misses for a linked target: read
            // the file in this pass, since nothing may wake the loop again.
            if self.session.take_config_edited() {
                self.reload_config();
                worked = true;
            }
            worked |= self.session.pump(&mut self.gui);
            worked |= self.answer_completions();
            worked |= self.refresh_chrome();
            worked |= self.present();
            if !worked {
                busy = false;
                break;
            }
            if self.session.has_quit() {
                break;
            }
        }
        self.session.write_due();
        self.gui.host.flush();
        busy && !self.session.has_quit()
    }

    /// Answers the chrome's latest `ChromeAction::Complete` from the history, or the one
    /// answered last again when the history forgot or dropped visits since. Returns whether it
    /// answered.
    fn answer_completions(&mut self) -> bool {
        let generation = self.session.history_generation();
        let forgot = std::mem::replace(&mut self.gui.history_seen, generation) != generation;
        let asked = match self.gui.complete.take() {
            Some(asked) => asked,
            None if forgot => match self.gui.completed.take() {
                Some(asked) => asked,
                None => return false,
            },
            None => return false,
        };
        // The address goes as it is, so only one that needs no containing; the title is page
        // text.
        let matches = self
            .session
            .complete(&asked.1)
            .into_iter()
            .filter(|found| {
                let printable = found.url.bytes().all(|b| (0x21..0x7f).contains(&b));
                printable && found.url.len() <= MAX_COMPLETION_URL
            })
            .map(|found| {
                let title = contained(&found.title, MAX_COMPLETION_TITLE);
                Completion::new(found.url, title)
            })
            .collect();
        let request = asked.0;
        self.gui.completed = Some(asked);
        let queue = self.session.queue_mut();
        self.gui
            .chrome_event(queue, ChromeEvent::Completions { request, matches });
        true
    }

    /// How long the loop may sleep: until the earliest pump deadline, session or history save,
    /// or notice giving way to the page's status, or until something happens.
    fn timeout(&self) -> Option<Duration> {
        let now = Instant::now();
        let pump = match self.session.registry().next_pump() {
            Some(None) => return Some(Duration::ZERO),
            Some(Some(at)) => Some(at),
            None => None,
        };
        let retry = self.gui.deferred.iter().map(|&(_, at)| at).min();
        let next = [
            pump,
            self.session.writes_due(),
            self.gui.notice_first,
            retry,
        ]
        .into_iter()
        .flatten()
        .min();
        next.map(|at| at.saturating_duration_since(now))
    }

    /// `sig` can't go on: reports `error` and quits with a failure.
    fn fail(&mut self, error: String) {
        self.session.diagnostics_mut().error(error);
        self.session.set_quit(ExitCode::FAILURE);
    }

    fn handle_signals(&mut self) {
        for request in std::mem::take(&mut self.signals) {
            match request {
                Request::Report => report(&self.gui, &mut self.session, false),
                Request::Quit => {
                    self.session.queue_mut().push_back(BrowserEvent::Command(
                        sighurt_api::commands::Command::BrowserQuit,
                    ));
                    self.session.run_core(&mut self.gui);
                }
            }
        }
    }

    /// Handles the host's events, at most [`MAX_HOST_EVENTS`]. Returns whether there were any.
    fn drain_host_events(&mut self) -> bool {
        let mut batch = std::mem::take(&mut self.host_events);
        while batch.len() < MAX_HOST_EVENTS {
            let Some(event) = self.gui.host.next_event() else {
                break;
            };
            if push_coalesced(&mut batch, event) {
                self.session.diagnostics_mut().counters.motions_coalesced += 1;
            }
        }
        let peaks = &mut self.session.diagnostics_mut().peaks;
        peaks.max_host_queue = peaks.max_host_queue.max(batch.len() as u64);
        let worked = !batch.is_empty();
        for event in batch.drain(..) {
            self.host_event(event);
            self.session.run_core(&mut self.gui);
        }
        self.host_events = batch;
        worked
    }

    fn host_event(&mut self, event: HostEvent) {
        let at = Instant::now();
        match event {
            HostEvent::WindowConfigured {
                size, fullscreen, ..
            } => {
                self.gui.size = Some(size);
                let queue = self.session.queue_mut();
                self.gui.chrome_event(queue, ChromeEvent::Resize(size));
                queue.push_back(BrowserEvent::Fullscreen(fullscreen));
                self.gui.place_now = true;
            }
            HostEvent::CloseRequested { .. } => self.session.queue_mut().push_back(
                BrowserEvent::Command(sighurt_api::commands::Command::BrowserQuit),
            ),
            HostEvent::MetricsChanged { target, metrics } => {
                if let Some(view) = self.session.view_of(target) {
                    self.session
                        .engine_command(view, EngineCommand::SetMetrics(metrics), false);
                }
            }
            HostEvent::Input { target, event, .. } => {
                self.session.diagnostics_mut().counters.input_events += 1;
                self.input(target, event, at);
            }
            HostEvent::ClipboardRead { request, result } => {
                if self.gui.paste == Some(request) {
                    self.gui.paste = None;
                    if let Ok(data) = result {
                        let text = String::from_utf8_lossy(&data.data).into_owned();
                        let queue = self.session.queue_mut();
                        self.gui
                            .chrome_event(queue, ChromeEvent::Pasted { request, text });
                    }
                } else {
                    self.session.clipboard_done(request, result);
                }
            }
            HostEvent::ConnectionLost { error } => {
                self.fail(format!("the Wayland connection is gone: {error}"))
            }
        }
    }

    /// Routes input: pointer input to the chrome surface or page it is over, except the mouse's
    /// side buttons, which go to the core wherever the pointer is (`[input.buttons]`); keys,
    /// input-method text and window focus to the core, which binds keys and hands the rest to
    /// the page or the chrome.
    fn input(&mut self, target: Option<TargetId>, event: InputEvent, at: Instant) {
        match &event.kind {
            InputKind::Pointer(pointer) => {
                let side = matches!(
                    pointer,
                    PointerEvent::Button {
                        button: PointerButton::Back | PointerButton::Forward,
                        ..
                    }
                );
                if side {
                    let view = target.and_then(|t| self.session.view_of(t));
                    self.session
                        .queue_mut()
                        .push_back(BrowserEvent::Button { view, event, at });
                } else if let Some(surface) = target.and_then(|t| self.gui.surface_of(t)) {
                    let event = pointer.clone();
                    let queue = self.session.queue_mut();
                    self.gui
                        .chrome_event(queue, ChromeEvent::Pointer { surface, event });
                } else if let Some(view) = target.and_then(|t| self.session.view_of(t)) {
                    self.session
                        .queue_mut()
                        .push_back(BrowserEvent::Pointer { view, event, at });
                }
            }
            InputKind::Focus(focus) => {
                let queue = self.session.queue_mut();
                self.gui
                    .chrome_event(queue, ChromeEvent::WindowFocus(*focus));
                self.session
                    .queue_mut()
                    .push_back(BrowserEvent::Keyboard { event, at });
            }
            InputKind::Key(_) | InputKind::TextInput(_) => self
                .session
                .queue_mut()
                .push_back(BrowserEvent::Keyboard { event, at }),
        }
    }

    /// Brings the chrome, the placement and the keyboard focus up to date. Returns whether
    /// anything changed.
    fn refresh_chrome(&mut self) -> bool {
        let mut worked = false;
        // The chrome's actions can change the core, which can change the snapshot again.
        for _ in 0..4 {
            if !std::mem::take(&mut self.gui.snapshot_dirty) {
                break;
            }
            let started = Instant::now();
            let snapshot = self.snapshot();
            let built = started.elapsed();
            self.session.diagnostics_mut().snapshot_built(built);
            let queue = self.session.queue_mut();
            self.gui
                .chrome_event(queue, ChromeEvent::Snapshot(snapshot));
            self.session.run_core(&mut self.gui);
            worked = true;
            // A navigation whose tab the user left is no longer waited for.
            self.session.release_inactive_navigations();
        }
        worked |= self.sync_hints();
        if worked {
            self.update_title();
        }
        worked |= self.session.place(&mut self.gui);
        let shown = self.session.shown_view().map(|(_, entry)| entry.target);
        let focus = self.session.core().focus();
        self.gui.sync_keyboard_focus(focus, shown);
        worked
    }

    /// Brings the hints overlay up to date with the core's hint mode: made when there are labels
    /// to show, redrawn (a new frame asked for) when they, what is typed or the page rectangle
    /// change, dropped when there are none. A page area or scale that changed since hint mode
    /// started is `PageAreaChanged`, which ends it. Returns whether anything changed.
    fn sync_hints(&mut self) -> bool {
        let gui = &mut self.gui;
        let Some(size) = gui.size else {
            return false;
        };
        let page = chrome::page_rect(gui.chrome.layout(), size);
        let scale = gui
            .leases
            .values()
            .next()
            .map(|lease| lease.metrics().scale());
        let core = self.session.core();
        let on = core.hints().is_some();
        let mut wanted = core
            .hints()
            .and_then(|hints| chrome::hint_labels_of(hints, page));
        let mut worked = false;
        match (on, scale) {
            (true, Some(scale)) => {
                if let Some(started) = gui.hints_area.replace((page, scale)) {
                    if started != (page, scale) {
                        self.session
                            .queue_mut()
                            .push_back(BrowserEvent::PageAreaChanged);
                        self.session.run_core(&mut self.gui);
                        // Hint mode has ended: its labels no longer line up.
                        wanted = None;
                        worked = true;
                    }
                }
            }
            (true, None) => {}
            (false, _) => gui.hints_area = None,
        }
        let gui = &mut self.gui;
        match (wanted, gui.hints.as_mut()) {
            (None, None) => {}
            (None, Some(_)) => {
                // Nothing of it is kept: no target, no buffers, no glyphs.
                gui.hints = None;
                gui.layout_changed();
                worked = true;
            }
            (Some(labels), Some(overlay)) => {
                if overlay.labels != labels {
                    if overlay.labels.page != labels.page {
                        gui.place_dirty = true;
                    }
                    overlay.labels = labels;
                    gui.host.invalidate(overlay.lease.id());
                    worked = true;
                }
            }
            (Some(labels), None) => {
                match gui.host.create_target(gui.window, PresentMode::Shm, None) {
                    Ok(lease) => {
                        gui.host.invalidate(lease.id());
                        gui.hints = Some(HintOverlay {
                            lease,
                            backend: CpuBackend::new(gui.fonts.clone()),
                            fonts: Fonts::new(gui.fonts.clone()),
                            labels,
                        });
                        gui.layout_changed();
                        worked = true;
                    }
                    Err(error) => self
                        .session
                        .diagnostics_mut()
                        .error(format!("no target for the hints overlay: {error}")),
                }
            }
        }
        worked
    }

    /// Draws the hints overlay for `permit`: its labels on a transparent scene, rendered by its
    /// own CPU backend into the permit's buffer.
    fn paint_hints(&mut self, permit: FramePermit) {
        let Some(mut overlay) = self.gui.hints.take() else {
            return;
        };
        let metrics = permit.metrics();
        let mut frame = match permit.shm_frame() {
            Ok(frame) => frame,
            Err(error) => {
                self.session
                    .diagnostics_mut()
                    .error(format!("no buffer for the hints overlay: {error}"));
                self.gui.hints = Some(overlay);
                return;
            }
        };
        let started = Instant::now();
        let mut pen = Pen::new(metrics.rect());
        let page = metrics.rect();
        let colors = HintColors::default();
        sighurt_ui::hints::draw(
            &mut pen,
            &mut overlay.fonts,
            &colors,
            page,
            &overlay.labels.labels,
        );
        let scene = pen.finish();
        let drawn = started.elapsed();
        let (size, stride) = (frame.size(), frame.stride());
        let buffer = PixelBuffer {
            data: frame.pixels(),
            width: size.width,
            height: size.height,
            stride,
        };
        let rendering = Instant::now();
        let key = surface_key(overlay.lease.id());
        let rendered = overlay
            .backend
            .render(key, &metrics, &scene, Output::Pixels(buffer));
        let diag = self.session.diagnostics_mut();
        match rendered {
            Ok(RenderOutcome::Submitted) => {
                frame.submit();
                diag.chrome("hints", drawn, rendering.elapsed());
            }
            Ok(RenderOutcome::Unchanged) => {
                frame.unchanged();
                diag.chrome_unchanged(drawn);
            }
            Ok(RenderOutcome::Deferred) => diag
                .error("the CPU renderer put off the hints overlay, which it never should".into()),
            Err(error) => diag.error(format!("rendering the hints overlay failed: {error}")),
        }
        self.gui.hints = Some(overlay);
    }

    /// Gives the window the shown tab's title, `<title> — Sighurt`, when it changed. Only the
    /// title request is sent: nothing is committed or redrawn. The title is the page's own, with no
    /// address fallback (`TabSummary::page_title`). Untrusted: control
    /// characters dropped, at most 256 bytes.
    fn update_title(&mut self) {
        let core = self.session.core();
        let Some(tab) = core.tabs().nth(core.active()) else {
            return;
        };
        let mut page: String = tab
            .page_title
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        if page.len() > MAX_WINDOW_TITLE {
            let mut end = MAX_WINDOW_TITLE;
            while !page.is_char_boundary(end) {
                end -= 1;
            }
            page.truncate(end);
        }
        let page = page.trim();
        let title = if page.is_empty() {
            "Sighurt".to_owned()
        } else {
            format!("{page} \u{2014} Sighurt")
        };
        if title != self.gui.title {
            self.gui.host.set_title(self.gui.window, &title);
            self.gui.title = title;
        }
    }

    /// What the chrome shows: the core's tabs, the status line and the home page, contained.
    fn snapshot(&mut self) -> Snapshot {
        let home = self.home_info();
        let gui = &self.gui;
        let fullscreen = self.session.core().fullscreen().window;
        let status =
            |tab: &TabSummary<'_>| gui.status(tab, fullscreen).map(|(_, text)| text.to_owned());
        let cache = &mut self.snapshot_cache;
        chrome::snapshot(self.session.core(), home, status, cache)
    }

    /// What `sig://home` says, while the active tab shows it; nothing otherwise. Contained
    /// once each time the session builds it anew (`Session::home`), not for every snapshot.
    fn home_info(&mut self) -> HomeInfo {
        let core = self.session.core();
        let shows_home = core.tabs().nth(core.active()).is_some_and(
            |tab| matches!(tab.content, Content::Internal(url) if sighurt_ui::state::is_home(url)),
        );
        if !shows_home {
            return HomeInfo::default();
        }
        // Built anew only if something it says changed.
        self.session.home();
        let generation = self.session.home_generation();
        match &self.home {
            Some((made, info)) if *made == generation => info.clone(),
            _ => {
                let info = chrome::home_info(self.session.home());
                self.home = Some((generation, info.clone()));
                info
            }
        }
    }

    /// Hands each permit the host issues to its presenter. Returns whether there were any.
    fn present(&mut self) -> bool {
        let mut permits = std::mem::take(&mut self.permits);
        self.gui.host.fill_permits(&mut permits);
        let worked = !permits.is_empty();
        for permit in permits.drain(..) {
            let target = permit.target();
            if let Some(surface) = self.gui.surface_of(target) {
                self.paint_chrome(surface, permit);
            } else if self.gui.is_hints(target) {
                self.paint_hints(permit);
            } else if let Some(view) = self.session.view_of(target) {
                let size = permit.metrics().buffer();
                let _ = self.session.present(view, permit, size);
            }
            // Otherwise the target is being retired: dropping the permit presents nothing.
        }
        self.permits = permits;
        if worked {
            // What was committed goes to the compositor now, not after the iteration's later
            // passes (a Servo paint, a GLib turn). Servo's own swaps flush themselves.
            self.gui.host.flush_requests();
            // Buffers are allocated while presenting, so this sees every peak.
            self.record_buffers();
        }
        worked
    }

    /// Counts the frames the compositor displayed since the last iteration, with their
    /// submission-to-display times (a `presented` line each with `SIG_DIAG=1`).
    fn record_presentations(&mut self) {
        let mut presentations = std::mem::take(&mut self.gui.presentations);
        self.gui.host.take_presentations(&mut presentations);
        for (target, latency) in presentations.drain(..) {
            let (role, engine) = match (self.gui.surface_of(target), self.session.view_of(target)) {
                (None, _) if self.gui.is_hints(target) => ("hints", None),
                (Some(surface), _) => (surface, None),
                (None, Some(view)) => ("view", Some(self.session.view_report(view).0)),
                (None, None) => ("retiring", None),
            };
            self.session
                .diagnostics_mut()
                .presented(role, engine.as_deref(), latency);
        }
        self.gui.presentations = presentations;
    }

    /// Samples each target's buffer peaks into the reused scratch list.
    fn record_buffers(&mut self) {
        self.buffer_scratch.clear();
        let mut bytes = 0usize;
        let leases = &self.gui.leases;
        let hints = self.gui.hints.as_ref().map(|overlay| overlay.lease.id());
        let scratch = &mut self.buffer_scratch;
        self.gui.host.for_each_buffer(|id, stats| {
            let chrome = leases.values().any(|lease| lease.id() == id) || hints == Some(id);
            scratch.push((stats.buffers, stats.retiring_generations, chrome));
            bytes += stats.bytes;
        });
        self.session
            .diagnostics_mut()
            .buffers(self.buffer_scratch.iter().copied(), bytes);
    }

    /// Draws the chrome's `surface` and has the renderer render it for `permit`.
    fn paint_chrome(&mut self, surface: SurfaceName, permit: FramePermit) {
        let metrics = permit.metrics();
        let key = surface_key(permit.target());
        if self.gui.backend.presents() == Presents::Native {
            self.paint_native(surface, permit);
            return;
        }
        let mut frame = match permit.shm_frame() {
            Ok(frame) => frame,
            Err(error) => {
                self.session
                    .diagnostics_mut()
                    .error(format!("no buffer for the chrome's {surface}: {error}"));
                return;
            }
        };
        let started = Instant::now();
        let mut pen = Pen::new(metrics.rect());
        self.gui.chrome.draw(surface, &mut pen);
        let scene = pen.finish();
        let drawn = started.elapsed();
        let (size, stride) = (frame.size(), frame.stride());
        let buffer = PixelBuffer {
            data: frame.pixels(),
            width: size.width,
            height: size.height,
            stride,
        };
        let rendering = Instant::now();
        let rendered = self
            .gui
            .backend
            .render(key, &metrics, &scene, Output::Pixels(buffer));
        let diag = self.session.diagnostics_mut();
        match rendered {
            Ok(RenderOutcome::Submitted) => {
                frame.submit();
                diag.chrome(surface, drawn, rendering.elapsed());
            }
            Ok(RenderOutcome::Unchanged) => {
                frame.unchanged();
                diag.chrome_unchanged(drawn);
            }
            // The buffer goes back unsubmitted. A pixel renderer has nothing to wait for.
            Ok(RenderOutcome::Deferred) => diag.error(format!(
                "the renderer put off the chrome's {surface}, which it never should"
            )),
            Err(error) => diag.error(format!("rendering the chrome's {surface} failed: {error}")),
        }
    }

    /// Draws the chrome's `surface` and has the native renderer render and present it for
    /// `permit`: one render per permit. A frame put off invalidates the target after
    /// [`DEFERRED_RETRY`], so the host issues a new permit then; nothing presents on its own
    /// clock (RENDER.md §15). A
    /// lost surface is bound again once; after that, and when the device fails, the CPU
    /// renderer replaces the native one for every surface.
    fn paint_native(&mut self, surface: SurfaceName, permit: FramePermit) {
        let metrics = permit.metrics();
        let target = permit.target();
        let key = surface_key(target);
        let started = Instant::now();
        let mut pen = Pen::new(metrics.rect());
        self.gui.chrome.draw(surface, &mut pen);
        let scene = pen.finish();
        let drawn = started.elapsed();
        let rendering = Instant::now();
        let rendered = match self.gui.injected_failure(target) {
            Some(error) => Err(error),
            // The backend presents inside `render`, after drawing; the mark is taken before it
            // starts, so the latency includes the render. A frame it puts off clears the mark.
            None => {
                permit.submitting();
                self.gui
                    .backend
                    .render(key, &metrics, &scene, Output::Native)
            }
        };
        let diag = self.session.diagnostics_mut();
        match rendered {
            Ok(RenderOutcome::Submitted) => {
                permit.finish(PresentOutcome::Submitted);
                diag.chrome(surface, drawn, rendering.elapsed());
            }
            Ok(RenderOutcome::Unchanged) => {
                permit.finish(PresentOutcome::Unchanged);
                diag.chrome_unchanged(drawn);
            }
            Ok(RenderOutcome::Deferred) => {
                permit.finish(PresentOutcome::NotReady);
                if !self.gui.deferred.iter().any(|&(t, _)| t == target) {
                    let at = Instant::now() + DEFERRED_RETRY;
                    self.gui.deferred.push((target, at));
                }
                diag.chrome_deferred();
            }
            Err(RenderError::Output(why)) => {
                permit.finish(PresentOutcome::NotReady);
                diag.error(format!("rendering the chrome's {surface} failed: {why}"));
            }
            Err(RenderError::Surface(why)) if self.gui.rebound.insert(target) => {
                drop(permit);
                diag.error(format!(
                    "the chrome's {surface} lost its surface ({why}); binding it again"
                ));
                self.gui.backend.unbind(key);
                let lease = self
                    .gui
                    .leases
                    .remove(surface)
                    .expect("a chrome surface's lease");
                match self.gui.bind(&lease, diag) {
                    Ok(()) => {
                        self.gui.leases.insert(surface, lease);
                        self.gui.host.invalidate(target);
                    }
                    Err(error) => {
                        // The failed bind kept nothing; the fallback retires it with the rest.
                        self.gui.leases.insert(surface, lease);
                        let why = format!("binding the chrome's {surface} again: {error}");
                        self.gui.fall_back(&why, diag);
                    }
                }
            }
            Err(error) => {
                drop(permit);
                let why = format!("rendering the chrome's {surface}: {error}");
                self.gui.fall_back(&why, diag);
            }
        }
    }

    fn reload_config(&mut self) {
        self.session.diagnostics_mut().counters.config_reloads += 1;
        match persistence::load_config(
            self.session.paths().config.as_deref(),
            self.session.environment(),
        ) {
            Ok(config) => {
                // Saving the session again: the tabs as they are now go to the file soon.
                if config.restore_session() && !self.session.core().config().restore_session() {
                    self.session.session_changed();
                }
                // The configuration in use already (nothing changed, or the watch saw it): the core says
                // nothing about it again, so what it said when it took it stays shown.
                let same = config == *self.session.core().config();
                let configure = chrome::configure(&config, self.gui.chrome_name);
                let queue = self.session.queue_mut();
                self.gui.chrome_event(queue, configure);
                self.session
                    .queue_mut()
                    .push_back(BrowserEvent::ConfigReloaded(Ok(Box::new(config))));
                if !same {
                    self.gui.notice_first = None;
                    if self.gui.notice.take().is_some() {
                        self.gui.snapshot_dirty = true;
                    }
                }
            }
            Err(persistence::LoadError::Config(error)) => {
                log::warn!("the configuration in use stays: {error}");
                self.session
                    .queue_mut()
                    .push_back(BrowserEvent::ConfigReloaded(Err(error)));
            }
            Err(persistence::LoadError::Other(message)) => {
                log::warn!("the configuration in use stays: {message}");
                self.gui
                    .show_notice(format!("{message}\nThe configuration in use stays."))
            }
        }
        self.gui.snapshot_dirty = true;
        self.session.run_core(&mut self.gui);
    }

    /// Shuts down in the order of plan §20 and returns the exit code. [`Session::shutdown`]
    /// cancels downloads, writes the session, writes the final report, closes the views, shuts
    /// the engines and services down and deletes scratch. If an engine could not shut down
    /// (decision 54), that ends the process with `_exit` after this window is asked to clean
    /// up, and the rest of this function does not run: dropping the window would release
    /// Wayland objects the engine may still use. Otherwise this window drops its leases, closes
    /// itself and drops the host.
    fn shutdown(mut self) -> ExitCode {
        // A page can keep Servo from ever shutting down; the window must not stay up for it.
        self.session.set_shutdown_bound(SHUTDOWN_BOUND);
        let code = self
            .session
            .shutdown(&mut self.gui, |session, gui| report(gui, session, true));
        let Gui {
            mut host,
            window,
            leases,
            mut backend,
            hints,
            ..
        } = self.gui;
        // The overlay's own renderer and target go first.
        drop(hints);
        // What the renderer made from the targets dies before the targets do, and the renderer
        // (its device and instance) before the host (RENDER.md §14.16).
        for lease in leases.values() {
            backend.unbind(surface_key(lease.id()));
        }
        drop(backend);
        drop(leases);
        host.close_window(window);
        host.flush();
        drop(host);
        code
    }
}

/// Lists the `retiring` targets that are still `live` in `out`, hidden at the page rectangle,
/// and forgets the others. A view's target can outlive the view: Servo keeps a closing view's
/// lease until its GL context is free, and leaks every lease after a crash. The host refuses a
/// placement without a live target, so each stays listed, hidden (unmapped, never waited
/// for), until its lease drops; leaving it out would refuse every placement until then.
fn place_retiring(
    retiring: &mut Vec<TargetId>,
    live: impl Fn(TargetId) -> bool,
    page: WindowRect,
    out: &mut Vec<TargetPlacement>,
) {
    retiring.retain(|&target| live(target));
    out.extend(retiring.iter().map(|&target| TargetPlacement {
        target,
        rect: page,
        visible: false,
        input: InputRegion::Whole,
    }));
}

/// The diagnostics report. Called on SIGUSR1 and, from [`Session::shutdown`], at exit, while
/// the runtimes can still say how they render.
fn report(gui: &Gui, session: &mut Session<Gui>, at_exit: bool) {
    // Readbacks made since the engines' last frames, each as big as the page area.
    let scale = gui
        .leases
        .values()
        .next()
        .map(|lease| lease.metrics().scale());
    let page = scale.map(|scale| scale.buffer_size(gui.chrome.layout().page.size()));
    let page_bytes = page.map_or(0, |b| u64::from(b.width) * u64::from(b.height) * 4);
    session.account_readbacks(page_bytes);
    let host = gui.host.diagnostics();
    let targets = host
        .targets
        .iter()
        .map(|t| {
            let (role, engine, tab) = match (gui.surface_of(t.target), session.view_of(t.target)) {
                (None, _) if gui.is_hints(t.target) => ("hints", None, None),
                (Some(surface), _) => (surface, None, None),
                (None, Some(view)) => {
                    let (engine, tab) = session.view_report(view);
                    ("view", Some(engine), tab)
                }
                (None, None) => ("retiring", None, None),
            };
            let (rect, buffer) = (t.metrics.rect(), t.metrics.buffer());
            TargetReport {
                role,
                engine,
                tab,
                width: rect.width,
                height: rect.height,
                buffer_width: buffer.width,
                buffer_height: buffer.height,
                scale: t.metrics.scale().numerator(),
                mapped: t.mapped,
                shown: t.shown,
                awaiting_callback: t.awaiting_callback,
                permits: t.stats.permits,
                submissions: t.stats.submissions,
                frame_callbacks: t.stats.frame_callbacks,
                releases: t.stats.releases,
                presented: t.stats.presented,
                discarded: t.stats.discarded,
                late: t.stats.late,
                buffers: t.buffers.buffers,
                buffer_bytes: t.buffers.bytes,
                retiring_generations: t.buffers.retiring_generations,
                retiring_bytes: t.buffers.retiring_bytes,
            }
        })
        .collect();
    let engines = session.engine_reports();
    let stats = gui.backend.stats();
    let history = &gui.render_history;
    let atlas = stats.atlas;
    let renderer = Some(RendererReport {
        name: gui.backend.name(),
        describe: gui.backend.describe(),
        frames: stats.frames,
        unchanged: stats.unchanged,
        deferred: stats.deferred,
        max_render_us: stats.max_render_us,
        last_render_us: stats.last_render_us,
        glyphs: stats.glyphs,
        glyph_bytes: stats.glyph_bytes,
        glyph_resets: stats.glyph_resets,
        surfaces: stats.surfaces,
        atlas_mask_size: atlas.map(|a| a.mask_size),
        atlas_color_size: atlas.map(|a| a.color_size),
        atlas_bytes: atlas.map(|a| a.bytes),
        atlas_grows: atlas.map(|a| a.grows),
        atlas_resets: atlas.map(|a| a.resets),
        atlas_overflows: atlas.map(|a| a.overflows),
        swapchain_images: stats.swapchain_images,
        device_bytes: stats.device_bytes,
        configures: stats.configures,
        max_bind_us: stats.max_bind_us,
        max_configure_us: stats.max_configure_us,
        max_unbind_us: stats.max_unbind_us,
        fallbacks: history.fallbacks,
        fallback: history.why.clone(),
        replaced: history.replaced.map(|(name, _)| name),
        replaced_frames: history.replaced.map_or(0, |(_, frames)| frames),
    });
    let tabs = {
        let core = session.core();
        core.tabs()
            .map(|tab| TabReport {
                loading: tab.loading,
                can_go_back: tab.can_go_back,
                can_go_forward: tab.can_go_forward,
                reloads: tab.reloads,
                error: tab.error.is_some(),
                engine: chrome::engine(core, &tab).map(str::to_owned),
                find: tab.find.map(FindReport::from),
            })
            .collect()
    };
    let active_tab = session.core().active() + 1;
    let status = {
        let core = session.core();
        let fullscreen = core.fullscreen().window;
        let index = core.active();
        core.tabs()
            .nth(index)
            .and_then(|tab| gui.status(&tab, fullscreen).map(|(from, _)| from))
    };
    let counters = session.diagnostics().counters.clone();
    let peaks = session.diagnostics().peaks.clone();
    let last_error = session.diagnostics().last_error();
    let indicator = session.core().keymap_indicator().map(str::to_owned);
    session.diagnostics_mut().keymap_indicator = indicator;
    let report = Report {
        counters,
        peaks,
        targets,
        engines,
        renderer,
        tabs,
        active_tab,
        status,
        fullscreen: session.core().fullscreen().into(),
        capabilities: format!("{:?}", host.capabilities),
        pending_host_events: host.pending_events,
        last_error,
    };
    session.diagnostics_mut().report(&report, at_exit);
}

/// The renderer's key for the chrome surface on `target`.
fn surface_key(target: TargetId) -> SurfaceKey {
    SurfaceKey(target.serial())
}

/// What the status strip shows, and where it comes from: a notice of `sig`'s own while it is
/// `fresh`, so no page can hide it; then the page's status text (its hovered link), then why a
/// navigation failed while the page stayed, then an older notice.
fn status_line<'a>(
    notice: Option<&'a str>,
    fresh: bool,
    page: Option<&'a str>,
    error: Option<&'a str>,
) -> Option<(&'static str, &'a str)> {
    let notice = notice.map(|text| ("notice", text));
    let rest = page
        .map(|text| ("page", text))
        .or(error.map(|text| ("error", text)));
    if fresh {
        notice.or(rest)
    } else {
        rest.or(notice)
    }
}

/// Adds `event` to `batch`, or replaces the batch's last event with it when both are pointer
/// motion over the same target from the same seat (step 1 of plan §19): only the latest
/// position matters. Anything else, a button or key in between included, keeps its place and
/// order. Returns whether it replaced an event.
fn push_coalesced(batch: &mut Vec<HostEvent>, event: HostEvent) -> bool {
    if let (Some(last), Some(motion)) = (batch.last_mut(), motion_of(&event)) {
        if motion_of(last) == Some(motion) {
            *last = event;
            return true;
        }
    }
    batch.push(event);
    false
}

/// The target and seat of a pointer motion event, for coalescing.
fn motion_of(event: &HostEvent) -> Option<(Option<TargetId>, SeatId)> {
    match event {
        HostEvent::Input {
            target,
            event:
                InputEvent {
                    seat,
                    kind: InputKind::Pointer(PointerEvent::Motion { .. }),
                },
            ..
        } => Some((*target, *seat)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use sighurt_api::geometry::SurfacePoint;
    use sighurt_api::input::{ButtonState, Key, KeyCode, KeyEvent, Modifiers, PointerButton};

    use super::*;

    fn input(target: TargetId, seat: SeatId, pointer: PointerEvent) -> HostEvent {
        HostEvent::Input {
            window: WindowId::next(),
            target: Some(target),
            event: InputEvent {
                seat,
                kind: InputKind::Pointer(pointer),
            },
        }
    }

    fn motion(target: TargetId, seat: SeatId, x: f64) -> HostEvent {
        let position = SurfacePoint { x, y: 0.0 };
        let modifiers = Modifiers::default();
        input(
            target,
            seat,
            PointerEvent::Motion {
                position,
                modifiers,
            },
        )
    }

    fn press(target: TargetId, seat: SeatId) -> HostEvent {
        input(
            target,
            seat,
            PointerEvent::Button {
                button: PointerButton::Left,
                state: ButtonState::Pressed,
                position: SurfacePoint::default(),
                modifiers: Modifiers::default(),
            },
        )
    }

    /// The x of each motion in `batch`, and `None` for anything else.
    fn xs(batch: &[HostEvent]) -> Vec<Option<f64>> {
        batch
            .iter()
            .map(|event| match event {
                HostEvent::Input {
                    event:
                        InputEvent {
                            kind: InputKind::Pointer(PointerEvent::Motion { position, .. }),
                            ..
                        },
                    ..
                } => Some(position.x),
                _ => None,
            })
            .collect()
    }

    fn coalesce(events: Vec<HostEvent>) -> (Vec<HostEvent>, usize) {
        let mut batch = Vec::new();
        let dropped = events
            .into_iter()
            .map(|event| push_coalesced(&mut batch, event))
            .filter(|&replaced| replaced)
            .count();
        (batch, dropped)
    }

    #[test]
    fn a_forgotten_views_target_stays_placed_hidden_until_its_lease_drops() {
        let (closing, dropped) = (TargetId::next(), TargetId::next());
        let page = WindowRect {
            x: 0,
            y: 40,
            width: 800,
            height: 560,
        };
        let mut retiring = vec![closing, dropped];
        let mut out = Vec::new();
        // Servo parked `closing` with its lease; the other engine dropped its lease at once.
        place_retiring(&mut retiring, |t| t == closing, page, &mut out);
        assert_eq!(retiring, vec![closing]);
        assert_eq!(
            out,
            vec![TargetPlacement {
                target: closing,
                rect: page,
                visible: false,
                input: InputRegion::Whole,
            }]
        );
        // Its lease dropped: it leaves the placement.
        out.clear();
        place_retiring(&mut retiring, |_| false, page, &mut out);
        assert!(retiring.is_empty() && out.is_empty());
    }

    #[test]
    fn motion_over_one_target_collapses_to_the_latest() {
        let (a, seat) = (TargetId::next(), SeatId::next());
        let (batch, dropped) = coalesce((1..=5).map(|x| motion(a, seat, x.into())).collect());
        assert_eq!((xs(&batch), dropped), (vec![Some(5.0)], 4));
    }

    #[test]
    fn a_button_between_motions_keeps_its_place() {
        let (a, seat) = (TargetId::next(), SeatId::next());
        let events = vec![
            motion(a, seat, 1.0),
            motion(a, seat, 2.0),
            press(a, seat),
            motion(a, seat, 3.0),
            motion(a, seat, 4.0),
        ];
        let (batch, dropped) = coalesce(events);
        assert_eq!(xs(&batch), [Some(2.0), None, Some(4.0)]);
        assert_eq!(dropped, 2);
    }

    #[test]
    fn a_key_between_motions_keeps_its_place() {
        let (a, seat) = (TargetId::next(), SeatId::next());
        let key = HostEvent::Input {
            window: WindowId::next(),
            target: None,
            event: InputEvent {
                seat,
                kind: InputKind::Key(KeyEvent {
                    code: KeyCode(30),
                    key: Key::Character("a".into()),
                    state: ButtonState::Pressed,
                    repeat: false,
                    modifiers: Modifiers::default(),
                    consumed: Modifiers::default(),
                    text: Some("a".into()),
                }),
            },
        };
        let (batch, _) = coalesce(vec![motion(a, seat, 1.0), key, motion(a, seat, 2.0)]);
        assert_eq!(xs(&batch), [Some(1.0), None, Some(2.0)]);
    }

    #[test]
    fn other_targets_and_seats_are_not_merged() {
        let (a, b, seat, other) = (
            TargetId::next(),
            TargetId::next(),
            SeatId::next(),
            SeatId::next(),
        );
        let events = vec![
            motion(a, seat, 1.0),
            motion(b, seat, 2.0),
            motion(b, other, 3.0),
            motion(a, seat, 4.0),
        ];
        let (batch, dropped) = coalesce(events);
        assert_eq!(xs(&batch), [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]);
        assert_eq!(dropped, 0);
    }

    #[test]
    fn a_fresh_notice_comes_before_the_page() {
        let (notice, page, error) = (Some("bad config"), Some("typed x"), Some("failed"));
        assert_eq!(
            status_line(notice, true, page, error),
            Some(("notice", "bad config"))
        );
        assert_eq!(
            status_line(notice, false, page, error),
            Some(("page", "typed x"))
        );
        assert_eq!(
            status_line(notice, false, None, error),
            Some(("error", "failed"))
        );
        assert_eq!(
            status_line(notice, false, None, None),
            Some(("notice", "bad config"))
        );
        assert_eq!(
            status_line(None, true, page, error),
            Some(("page", "typed x"))
        );
        assert_eq!(status_line(None, false, None, None), None);
    }
}
