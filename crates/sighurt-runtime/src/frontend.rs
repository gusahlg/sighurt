//! What the runtime asks a frontend to do.
//!
//! Effects the runtime cannot carry out itself — a view's target, focus, the chrome and its
//! find field, a page shown as text scrolling itself, the page's cursor and text field, notices, the window's fullscreen, redraws — are handed to the frontend here, one at a
//! time, in the order the core returned them. Opening a target is a handshake: the frontend
//! returns the target or an error, the runtime records the view and asks for a placement, and
//! only then does the engine receive the target. A command for a view is never sent before
//! that. The clipboard is [`crate::services::Clipboard`], which this trait requires, so page
//! services and these effects reach one object.
//!
//! Must not own: browser policy, engine runtimes, or how a frontend draws.

use std::collections::{BTreeMap, VecDeque};
use std::time::Instant;

use sighurt_api::commands::{ScrollAmount, ScrollDirection};
use sighurt_api::engine::FindCommand;
use sighurt_api::events::Cursor;
use sighurt_api::geometry::LogicalSize;
use sighurt_api::ids::{RequestId, TargetId, ViewId};
use sighurt_api::input::{InputEvent, KeyboardFocus, TextInputState};
use sighurt_api::semantic::SemanticSnapshot;
use sighurt_core::BrowserEvent;

use crate::diagnostics::Diagnostics;
use crate::services::Clipboard;
use crate::view::ViewEntry;

/// The frontend the session drives.
///
/// Every method runs to completion before the next effect. `open_target` failing, or the
/// engine then refusing the view, becomes `BrowserEvent::OpenFailed` for the core; the
/// runtime does not send that view any command.
pub trait Frontend: Clipboard {
    /// The engine's `Target`. The Wayland GUI uses the host's target lease.
    type Target: 'static;

    /// The engine's `FramePermit`. The Wayland GUI uses the host's frame permit. A session is
    /// [`Session<Self>`](crate::session::Session), so the registry's target and permit types are
    /// this frontend's pair, not two types that happen to match.
    type Permit: 'static;

    /// Create the view's target. The engine is already started. `Err` means no target exists.
    fn open_target(
        &mut self,
        view: ViewId,
        engine: &str,
    ) -> Result<(TargetId, Self::Target), String>;

    /// The view is recorded in `views`. Place it, so the engine starts with the page area's
    /// metrics. Returns whether the placement changed.
    fn place(&mut self, views: &BTreeMap<ViewId, ViewEntry>, diag: &mut Diagnostics) -> bool;

    /// `view`'s target is being forgotten. Release the keyboard and the input method if they
    /// were on `target`. The runtime has already dropped the view.
    fn forget_target(&mut self, target: TargetId);

    /// The keyboard focus moved. Queue whatever the chrome asks for.
    fn focus(&mut self, focus: KeyboardFocus, queue: &mut VecDeque<BrowserEvent>);

    /// The address line, just focused, holds `text` instead of the address, the caret at its
    /// end, as if typed (`location.focus <text>`). A frontend with no address line ignores it.
    fn line_text(&mut self, text: String, queue: &mut VecDeque<BrowserEvent>) {
        let _ = (text, queue);
    }

    /// The chrome opens its find field holding `text` (`page.find` without text), after the
    /// focus moved to it. Each edit there is `page.find <text>`, an empty one `page.find-stop`;
    /// Enter gives the page the keyboard and keeps the search, Escape ends it. A frontend with
    /// no find field ignores it.
    fn find_field(&mut self, text: String, queue: &mut VecDeque<BrowserEvent>) {
        let _ = (text, queue);
    }

    /// A search in `view`'s page, before its engine is asked. Return `true` to carry it out
    /// here: a frontend that shows the page as text searches that text itself (TUI.md §4),
    /// answering `Search`, `Next` and `Previous` with `BrowserEvent::FindResult` in `queue`.
    /// `false` leaves it to the engine, or, if the engine can't find in page, to the runtime's
    /// answer that nobody can.
    fn find(
        &mut self,
        view: ViewId,
        command: &FindCommand,
        queue: &mut VecDeque<BrowserEvent>,
    ) -> bool {
        let _ = (view, command, queue);
        false
    }

    /// A hint request for `view`'s page (`page.hint`), before its engine is asked. Return
    /// `true` to answer it here: a frontend that shows the page as text lists the links and
    /// controls it shows, with their cells, and answers with `BrowserEvent::HintTargets` in
    /// `queue` (rectangles in its own units). `false` leaves it to the engine, or, if the
    /// engine has no hints, to the runtime's answer that nobody can.
    fn hints(
        &mut self,
        view: ViewId,
        request: RequestId,
        queue: &mut VecDeque<BrowserEvent>,
    ) -> bool {
        let _ = (view, request, queue);
        false
    }

    /// `page.scroll` by `amount` in `direction` in `view`'s page, before its engine is asked.
    /// A frontend that shows the page as text scrolls that text itself and returns `None`;
    /// otherwise it returns the logical size of the view's target, which the runtime sizes the
    /// wheel event it sends the engine from (`sighurt_core::actions::scroll_delta`). `None` from
    /// a frontend with no such view sends nothing.
    fn scroll(
        &mut self,
        view: ViewId,
        direction: ScrollDirection,
        amount: ScrollAmount,
    ) -> Option<LogicalSize> {
        let _ = (view, direction, amount);
        None
    }

    /// Keyboard input for the chrome. Pointer and window-focus input are not chrome input;
    /// ignore them.
    fn chrome_input(&mut self, event: InputEvent, queue: &mut VecDeque<BrowserEvent>);

    /// The chrome's own `chrome.<action>`. An unknown action is a notice.
    fn chrome_command(&mut self, action: String, queue: &mut VecDeque<BrowserEvent>);

    /// The pointer's shape over the page. `target` is the shown view's, if there is one.
    fn page_cursor(&mut self, target: Option<TargetId>, cursor: Cursor);

    /// The focused page's text field. `shown` is the visible view's target; `None` in `state`
    /// clears the field previously set.
    fn page_text_input(&mut self, shown: Option<TargetId>, state: Option<TextInputState>);

    /// Tell the user something. Not logged: a notice can hold page data.
    fn notice(&mut self, message: String);

    /// Take back the notice `message` if it is still the one shown, wherever it shows; a newer
    /// notice stays. A frontend that keeps no notice ignores it.
    fn withdraw_notice(&mut self, message: &str) {
        let _ = message;
    }

    /// Ask for the window to be fullscreen, or not. What it becomes is reported to the core as
    /// `BrowserEvent::Fullscreen`, when the compositor says; nothing may assume the request
    /// succeeded. A frontend without a window ignores it (the core sends it only to the window).
    fn fullscreen(&mut self, on: bool) {
        let _ = on;
    }

    /// Another program handed `sig` addresses (`sig --tab`) and an `xdg_activation_v1` token
    /// from its desktop: ask the compositor to give the window attention with it, if it can.
    /// Called before the tabs open. The terminal has no window and ignores it.
    fn activate(&mut self, token: &str) {
        let _ = token;
    }

    /// Something the chrome shows changed.
    fn redraw(&mut self);

    /// The core showed or hid `view`. The view entry is already updated; the next placement
    /// is what maps or unmaps the target.
    fn show(&mut self, view: ViewId, visible: bool);

    /// The engine has a new frame for the view that owns `target`.
    fn frame_ready(&mut self, target: TargetId);

    /// Called once, immediately before a forced [`crate::exit_now`] (decision 54, TUI.md
    /// §8.8). The terminal frontend restores the terminal here. Destructors do not run after
    /// this returns.
    fn before_forced_exit(&mut self);

    /// Input the core is about to send `view`'s engine (a key the keymap did not take, or one
    /// `page.send-key` made). Return `true` to keep it from the engine: a frontend that shows the
    /// page as text scrolls and activates its own view instead (TUI.md §4). Events it wants the
    /// core to see go to `queue`. Called for the keys of both states, so a press and its release
    /// can be taken together.
    ///
    /// `activation` is when the user's own key press activated the page, if the event being
    /// handled is that press (or a binding of it) and the core counted it as the user's: `None`
    /// for input a command made (the command line, a button), which the core does not count as a
    /// key press in the page. An action the frontend derives from this input may claim the user's
    /// activation only with this time. `takes_text` is the core's
    /// `BrowserState::page_takes_text` after this event: while it is `false` the frontend types
    /// nothing into the page itself either (it opens no editor for a field). `page` is whether
    /// the view shows one of sig's own pages (`sig://help`, `sig://config`): a frontend that
    /// can't draw them at the moment keeps their input from them.
    fn page_input(
        &mut self,
        view: ViewId,
        event: &InputEvent,
        activation: Option<Instant>,
        takes_text: bool,
        page: bool,
        queue: &mut VecDeque<BrowserEvent>,
    ) -> bool {
        let _ = (view, event, activation, takes_text, page, queue);
        false
    }

    /// A view's content as structure, after the frontend turned it on
    /// ([`Session::set_semantics`](crate::session::Session::set_semantics)). The runtime has
    /// checked its bounds and shape ([`SemanticSnapshot::check`]); its strings are still page
    /// data. A snapshot may be of a document the core has just replaced: an action on it is
    /// dropped by the core and the engine, and the new document's snapshot follows. A frontend
    /// that shows pixels ignores it.
    fn semantics_changed(&mut self, view: ViewId, snapshot: Box<SemanticSnapshot>) {
        let _ = (view, snapshot);
    }
}
