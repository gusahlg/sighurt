//! The chrome API: what a chrome implements so that `sig` can run it in place of the standard
//! one, and what `sig` and a chrome exchange.
//!
//! A chrome is compiled into `sig` and listed in its registry as a [`ChromeKind`]; `[ui]
//! chrome` picks one when `sig` starts. `sig` drives it through the [`Chrome`] trait: events in
//! ([`ChromeEvent`]), actions out ([`ChromeAction`]), a layout of named surfaces
//! ([`ChromeLayout`]) and drawing each surface with a [`Pen`], whose scene the backend `sig`
//! chose (`[ui] renderer`) renders. sighurt-ui's own chrome goes through the same trait
//! ([`crate::standard`]), and its text, editing and drawing helpers ([`crate::Fonts`],
//! [`crate::text_edit::TextEditor`], [`Pen`]) are there for other chromes to use.
//!
//! The contract between `sig` and a chrome:
//!
//! - **The chrome lays out; the host validates.** `sig` keeps one target for each surface name
//!   the chrome has used, at most [`MAX_SURFACES`]. A listed surface is placed at its rectangle,
//!   clipped to the window, and takes pointer input on its [`InputArea`], clipped to it; one
//!   with an empty rectangle has no room and is unmapped. A name the chrome used before but no
//!   longer lists is hidden: unmapped, keeping its last rectangle. Engine views go at
//!   [`ChromeLayout::page`], the chrome's surfaces above them in the chrome's order.
//! - **Drawing is a scene:** [`Chrome::draw`] draws a surface whole with a [`Pen`] (its clear
//!   colour first), in window-logical coordinates; it names no pixel format, buffer or
//!   rasterizer. The fonts are shared: `sig` loads them once and hands the chrome a [`Fonts`]
//!   ([`ChromeKind::new`]) and the backend the same font system. A scene equal to the surface's
//!   last frame, at the same metrics and layout epoch, is not rendered again, provided that
//!   frame was submitted and the surface still shows it (`RenderOutcome::Unchanged`).
//! - **Memory is bounded by the host:** at most 3 buffers per surface at its latest size, plus
//!   ones the compositor has yet to release; a hidden surface keeps its buffers. A surface as
//!   big as the page holds about 30 MB a buffer at 1920 × 1000 and 200 %. A native backend's
//!   swapchain holds 2 to 4 images of the surface's size, the same order.
//! - **Fullscreen keeps the controls reachable:** while `Snapshot::fullscreen` holds, a chrome
//!   lists its surfaces only while it has the keyboard (the address or find field), `status` is
//!   `Some`, or it draws the page area itself; otherwise it lists none and the page is the
//!   whole window.
//! - **The page area when no engine shows** (`sig://home`, errors, a blank tab) is the chrome's
//!   to draw, on a surface of its own at the page's rectangle, listed only while it is needed.
//! - **Damage is the chrome's to report** ([`ChromeAction::Repaint`]): an identical snapshot,
//!   pointer motion within a control and anything the chrome doesn't show report nothing.
//!   `sig` sends a [`ChromeEvent::Snapshot`] only when the core says something the chrome could
//!   show changed, never for a page's frame. Nothing in the API ticks.
//! - **Every string in a snapshot arrives contained** ([`contained`], with the bounds each
//!   field of [`Snapshot`] states). A chrome draws page text only where page text belongs, and
//!   never shows a title as the address. [`readable_url`] decodes an address for showing it, as
//!   far as that is safe.
//! - **A chrome shows `Snapshot::status` whenever it is `Some`**, visibly, cut to fit if it
//!   must: it carries `sig`'s own notices (configuration errors, downloads, refused prompts).
//! - **The core decides where the keyboard is.** The chrome follows [`ChromeEvent::Focus`] and
//!   reports the moves it makes itself ([`ChromeAction::Focus`]). While the chrome has the
//!   keyboard, the host's keyboard focus goes to the surface of its latest [`TextField`], or its
//!   first listed surface; while the page has it and no engine view shows, to the chrome's
//!   surface at the page's rectangle.
//! - **Tabs by identity:** a click on a tab is [`ChromeAction::SelectTab`] or
//!   [`ChromeAction::CloseTab`], never a position, so a tab list that changed since the snapshot
//!   can't make it act on another tab.
//! - **The find field is the chrome's** ([`ChromeEvent::FindField`]): it searches as it is
//!   edited, with `page.find` commands, and shows [`Snapshot::find`] beside it. The core
//!   carries the search out and keeps its state.
//! - **The prompt is the chrome's to show** ([`Snapshot::prompt`]): while it is `Some`, a chrome
//!   lists a surface for it, last so topmost, in fullscreen too, and takes keys, input-method text
//!   and pastes for it while it has the keyboard: Enter, Escape, Down and Tab, Up and Shift+Tab
//!   are `prompt.accept`, `prompt.cancel`, `prompt.next` and `prompt.previous`, any other key
//!   edits the question's input and each change is [`ChromeAction::PromptText`] with the
//!   prompt's id; a click on a choice is [`ChromeAction::PromptPick`]. The asker is drawn on a
//!   line of its own in the chrome's colours, and the question's page text only below it. A
//!   secret input is drawn masked, never copied, and its [`TextField`] is a
//!   [`TextPurpose::Password`](sighurt_api::input::TextPurpose::Password). [`crate::prompt`] does
//!   all of it for a chrome that wants to.
//! - **Chrome commands:** a chrome offers actions ([`ChromeKind::commands`]) that keys and
//!   `:commands` run as `chrome.<action>`; `sig` hands each to the chrome as
//!   [`ChromeEvent::Command`]. They take no argument and carry no identity: like keys, they act
//!   on the chrome as it is.
//! - **Completion is a query, never a snapshot field:** a chrome asks with
//!   [`ChromeAction::Complete`] what the visited pages complete its line's text to, and `sig`
//!   answers at once, from memory, with [`ChromeEvent::Completions`] for that request; it answers
//!   the latest request again, perhaps with nothing, when visited pages are forgotten or
//!   `[history] remember` turns off. A chrome shows only an answer to its latest request for the
//!   text it still has. [`InlineCompletion`] does all of that for a line edited with a
//!   [`TextEditor`]: the rest of the address after the caret ("ghost text"), accepted whole.
//!
//! Chromes are trusted code compiled into `sig`. The API keeps correct code correct; like the
//! in-process engines, it is not a sandbox. There is no stability promise yet: see
//! docs/rewrite/extension-api.md, §2.10, and its changelog; `tests/extension.rs` uses the API
//! from outside the crate.
//!
//! Must not own: browser state (the core's), targets and placement (`sig` and the host), or
//! what a key press does (the keymap's).

use std::borrow::Cow;
use std::fmt;

use sighurt_api::commands::Command;
use sighurt_api::events::Cursor;
use sighurt_api::geometry::{LogicalSize, SurfaceRect, WindowRect};
use sighurt_api::ids::{PromptId, RequestId, TabId};
use sighurt_api::input::{
    FocusEvent, KeyEvent, KeyboardFocus, PointerEvent, TextInputEvent, TextInputState,
};
use sighurt_api::prompt::Secret;
use sighurt_api::settings::Table;
use sighurt_api::ui::Interface;

use sighurt_render::Pen;

use crate::chrome::Colors;
use crate::state::Snapshot;
use crate::text::{Fonts, DEFAULT_FONT_SIZE};
use crate::text_edit::TextEditor;

/// A chrome's own name for one of its surfaces ("chrome", "page").
pub type SurfaceName = &'static str;

/// The most surfaces a chrome may use: the interface's 7, the page area's and the prompt's.
/// `sig` refuses a tenth name, with a diagnostic.
pub const MAX_SURFACES: usize = 9;

/// A chrome: the window's tab list, address line and whatever else it shows, drawn as scenes on
/// the surfaces it lays out.
pub trait Chrome {
    /// Handles one event and returns what the executable should do, in order.
    fn handle(&mut self, event: ChromeEvent) -> Vec<ChromeAction>;

    /// Where the page goes and where the chrome's surfaces are. Read after every `handle`.
    fn layout(&self) -> &ChromeLayout;

    /// Draws `surface` with `pen`, whole: the surface's clear colour first ([`Pen::clear`]),
    /// then everything it shows. The pen's rectangle is the surface's, where the latest layout
    /// placed it ([`Pen::rect`]), window-logical like everything drawn.
    fn draw(&mut self, surface: SurfaceName, pen: &mut Pen);
}

/// What happens to a chrome.
// A snapshot, which now holds the open prompt, is the one big variant: events are made, handed to
// the chrome and dropped, never stored, and boxing it would change every frontend's call.
#[allow(clippy::large_enum_variant)]
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum ChromeEvent {
    /// The shared look (`[ui]`, with the interface's trees) and the chrome's own
    /// `[chrome.<name>]`, which its kind's check accepted. Comes first of all, and after every
    /// valid reload of the configuration.
    Configure {
        /// `[ui]`.
        theme: Theme,
        /// `[chrome.<name>]`, empty when the configuration has none.
        settings: Table,
    },
    /// The window's size; before the first drawing and on every change.
    Resize(LogicalSize),
    /// What the browser shows now, after every change the core made that a chrome could show.
    /// Never sent because a page drew a frame.
    Snapshot(Snapshot),
    /// The core moved the keyboard. `Chrome`: focus the line with its text selected. `Page`:
    /// leave the line and drop an edit.
    Focus(KeyboardFocus),
    /// Right after `Focus(Chrome)` (`location.focus <text>`): the line holds this text instead
    /// of the address, as if typed over it, the caret at its end. A line keeps no more of it
    /// than it would of typing. A chrome whose line does not have the keyboard ignores it.
    LineText(String),
    /// Right after `Focus(Chrome)` (`page.find` without text): open the find field, holding
    /// this text (the search under way, or nothing), ready to type over. Each edit there runs
    /// `page.find <text>`, an edit that leaves only whitespace `page.find-stop`; Enter closes
    /// the field and gives the page the keyboard ([`ChromeAction::Focus`]), keeping the search;
    /// Escape closes it the same way and runs `page.find-stop`. A `Focus` from the core, or
    /// another tab, closes it and keeps the search. A chrome with no find field, or whose line
    /// does not have the keyboard, ignores it. [`Snapshot::find`] says what the search found.
    FindField(String),
    /// The window gained or lost the keyboard.
    WindowFocus(FocusEvent),
    /// Pointer input on one of the chrome's surfaces, in its coordinates. The mouse's side
    /// buttons never come here: they run the commands of `[input.buttons]`, wherever the
    /// pointer is.
    Pointer {
        /// The surface.
        surface: SurfaceName,
        /// The event.
        event: PointerEvent,
    },
    /// A key the keymap didn't take, while the chrome has the keyboard.
    Key(KeyEvent),
    /// Input-method text, while the chrome has the keyboard.
    TextInput(TextInputEvent),
    /// The clipboard's text for [`ChromeAction::Paste`] with `request`.
    Pasted {
        /// The request.
        request: RequestId,
        /// The text.
        text: String,
    },
    /// `chrome.<action>` ran: `action` is one of the kind's [`ChromeKind::commands`].
    Command(String),
    /// What the visited pages complete the text of [`ChromeAction::Complete`] with `request`
    /// to: at most [`MAX_COMPLETIONS`], the most recently visited first, each an address that
    /// text starts ([`completion_suffix`]). Comes right after the request, and again for the
    /// latest request when visited pages were forgotten or `[history] remember` turned off.
    Completions {
        /// The request.
        request: RequestId,
        /// The addresses, possibly none.
        matches: Vec<Completion>,
    },
}

/// What a chrome asks the executable to do.
#[derive(Clone, Debug, PartialEq)]
pub enum ChromeAction {
    /// Run this command: a button, Enter in the address line, a `:command`.
    Command(Command),
    /// Select this tab: a click on it.
    SelectTab(TabId),
    /// Close this tab: its close button.
    CloseTab(TabId),
    /// The chrome moved the keyboard itself: tell the core. The move is done, so it doesn't
    /// come back as [`ChromeEvent::Focus`].
    Focus(KeyboardFocus),
    /// Put this text on the clipboard.
    Copy(String),
    /// Read the clipboard and hand its text back as [`ChromeEvent::Pasted`] with this request,
    /// which the chrome made with `RequestId::next`.
    Paste(RequestId),
    /// The text field the chrome edits changed, for the input method; `None` turns it off.
    TextInput(Option<TextField>),
    /// Show this pointer over the chrome's surfaces.
    Cursor(Cursor),
    /// This surface shows something new: draw it again.
    Repaint(SurfaceName),
    /// The input of prompt `prompt` ([`Snapshot::prompt`]) holds `text` now: reported after
    /// every edit of it, so the core filters the choices and has the text to accept. A
    /// password too: the chrome keeps no copy of it outside its editor.
    PromptText {
        /// The prompt's id.
        prompt: PromptId,
        /// What the input holds.
        text: Secret,
    },
    /// A click on the choice shown at `choice` of prompt `prompt`: the core selects it and
    /// accepts it, if that prompt is still open.
    PromptPick {
        /// The prompt's id.
        prompt: PromptId,
        /// Its index among the prompt's choices.
        choice: usize,
    },
    /// Ask what the visited pages complete `prefix`, the line's text, to; the answer is
    /// [`ChromeEvent::Completions`] with `request`, which the chrome made with
    /// `RequestId::next`. A newer request makes older ones stale.
    Complete {
        /// The request.
        request: RequestId,
        /// The line's text.
        prefix: String,
    },
}

/// The most completions [`ChromeEvent::Completions`] carries.
pub const MAX_COMPLETIONS: usize = 8;
/// The longest address a [`Completion`] carries, in bytes: what a [`TextEditor`] holds.
pub const MAX_COMPLETION_URL: usize = crate::text_edit::MAX_TEXT;
/// The most characters of a [`Completion`]'s title.
pub const MAX_COMPLETION_TITLE: usize = 200;

/// A visited address the line's text completes to.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// The exact address, to put in the line as it is when the user accepts it: printable
    /// ASCII, at most [`MAX_COMPLETION_URL`] bytes. Not page text to contain: changing it would
    /// change where it goes.
    pub url: String,
    /// Its page's title as last seen, [`contained`], at most [`MAX_COMPLETION_TITLE`]
    /// characters; empty when it had none.
    pub title: String,
}

impl Completion {
    /// A completion to `url`, titled `title`.
    pub fn new(url: String, title: String) -> Self {
        Self { url, title }
    }
}

/// What `typed` completes `url` with: the rest of `url` after it, when `typed` starts `url`,
/// or `url` without its `https://` or `http://`, or without that and `www.`, ignoring ASCII
/// case. `None` when it starts none of them, so a typed scheme must be `url`'s. The rule
/// `sig`'s history matches by.
pub fn completion_suffix<'a>(typed: &str, url: &'a str) -> Option<&'a str> {
    let schemeless = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let hostname = schemeless.and_then(|rest| rest.strip_prefix("www."));
    [Some(url), schemeless, hostname]
        .into_iter()
        .flatten()
        .find_map(|form| {
            let head = form.get(..typed.len())?;
            head.eq_ignore_ascii_case(typed)
                .then(|| &form[typed.len()..])
        })
}

/// Inline completion for an address line a [`TextEditor`] edits: after each change the chrome
/// calls [`InlineCompletion::update`], which asks for completions while the line could take
/// one, and hands it the answers ([`InlineCompletion::answer`]); [`InlineCompletion::ghost`] is
/// the rest of the address to draw after the caret, and [`InlineCompletion::accept`] (Right or
/// Tab at the end of the line) replaces the line with that exact address.
///
/// The line can take a completion while it has the keyboard, holds text the user typed (not
/// the address it was focused with), has the caret at its end with nothing selected and no
/// input-method composition, and is not a `:command`. Anything else drops the completion and
/// the request waiting, and so does a changed text, which asks again; the chrome calls
/// [`InlineCompletion::clear`] when the line changes tabs. An answer counts only for the latest
/// request and the text it asked about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlineCompletion {
    /// The latest request, and the text it asked about.
    asked: Option<(RequestId, String)>,
    /// The address its answer completes that text to.
    candidate: Option<String>,
}

impl InlineCompletion {
    /// Follows a change of `editor`, or of whether the line has the keyboard (`focused`):
    /// drops what no longer applies, and returns the request to make when the line's text has
    /// none yet.
    pub fn update(&mut self, editor: &TextEditor, focused: bool) -> Option<ChromeAction> {
        let text = editor.text();
        if !(focused && Self::takes(editor)) {
            self.clear();
            return None;
        }
        if self.asked.as_ref().is_some_and(|(_, asked)| asked == text) {
            return None;
        }
        self.candidate = None;
        let request = RequestId::next();
        self.asked = Some((request, text.to_owned()));
        Some(ChromeAction::Complete {
            request,
            prefix: text.to_owned(),
        })
    }

    /// The answer to `request`: the first match the line's text completes becomes the
    /// completion, if `request` is the latest and `editor` still has its text. Returns whether
    /// the completion changed.
    pub fn answer(
        &mut self,
        request: RequestId,
        matches: &[Completion],
        editor: &TextEditor,
    ) -> bool {
        let Some((latest, text)) = &self.asked else {
            return false;
        };
        if *latest != request || text != editor.text() {
            return false;
        }
        let candidate = matches
            .iter()
            .filter(|m| m.url.len() <= MAX_COMPLETION_URL)
            .find(|m| completion_suffix(text, &m.url).is_some_and(|rest| !rest.is_empty()))
            .map(|m| m.url.clone());
        let changed = candidate != self.candidate;
        self.candidate = candidate;
        changed
    }

    /// The rest of the completed address, to draw after the caret, while `editor` is as it
    /// was asked about.
    pub fn ghost(&self, editor: &TextEditor) -> Option<&str> {
        let (_, text) = self.asked.as_ref()?;
        let url = self.candidate.as_deref()?;
        if text != editor.text() || !Self::takes(editor) {
            return None;
        }
        completion_suffix(text, url).filter(|rest| !rest.is_empty())
    }

    /// Replaces the line with the completed address, exactly, the caret at its end, if there
    /// is a completion to show. Returns whether it did.
    pub fn accept(&mut self, editor: &mut TextEditor) -> bool {
        if self.ghost(editor).is_none() {
            return false;
        }
        let url = self.candidate.take().expect("shown above");
        editor.select_all();
        editor.insert(&url);
        self.asked = None;
        true
    }

    /// Drops the completion and the request waiting. Returns whether there was a completion.
    pub fn clear(&mut self) -> bool {
        self.asked = None;
        self.candidate.take().is_some()
    }

    /// Whether `editor` could take a completion (see the type's documentation), focus aside.
    fn takes(editor: &TextEditor) -> bool {
        let text = editor.text();
        editor.is_modified()
            && editor.preedit().is_none()
            && editor.selection().is_empty()
            && editor.cursor() == text.len()
            && !text.is_empty()
            && !text.trim_start().starts_with(':')
    }
}

/// The text field a chrome edits, for the input method. The caret is in `surface`'s
/// coordinates.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct TextField {
    /// The surface the field is on.
    pub surface: SurfaceName,
    /// The field, as the input method sees it.
    pub state: TextInputState,
}

impl TextField {
    /// A field on `surface`.
    pub fn new(surface: SurfaceName, state: TextInputState) -> Self {
        Self { surface, state }
    }
}

/// Where the page and the chrome's surfaces go, in window-logical coordinates.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChromeLayout {
    /// Where the shown view goes. Empty when there is no room.
    pub page: WindowRect,
    /// The surfaces the chrome shows now, bottom to top, all above the page.
    pub surfaces: Vec<ChromeSurface>,
}

impl ChromeLayout {
    /// A layout.
    pub fn new(page: WindowRect, surfaces: Vec<ChromeSurface>) -> Self {
        Self { page, surfaces }
    }
}

/// One surface of a chrome.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromeSurface {
    /// Its name.
    pub name: SurfaceName,
    /// Where it is in the window. Empty when the layout has no room for it.
    pub rect: WindowRect,
    /// Where it takes pointer input.
    pub input: InputArea,
}

impl ChromeSurface {
    /// A surface at `rect` that takes input on all of it.
    pub fn new(name: SurfaceName, rect: WindowRect) -> Self {
        Self {
            name,
            rect,
            input: InputArea::Whole,
        }
    }
}

/// Where a chrome surface takes pointer input. A transparent pixel alone doesn't let input
/// through to what is below.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum InputArea {
    /// All of it.
    #[default]
    Whole,
    /// These rectangles, in the surface's coordinates. None at all: no input.
    Rects(Vec<SurfaceRect>),
}

/// The look every chrome shares: `[ui]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// `[ui.colors]` over the defaults.
    pub colors: Colors,
    /// `[ui] font`: a family to set the chrome's text in. It need not be installed.
    pub font: Option<String>,
    /// `[ui] font-size`, in logical pixels.
    pub font_size: u16,
    /// The interface: the window's tree, which the standard chrome lays out, and its density.
    /// One that passes `Interface::check`. A chrome of its own may ignore it.
    pub interface: Interface,
}

impl Default for Theme {
    /// The default colors and size, no font named, and the standard interface.
    fn default() -> Self {
        Self {
            colors: Colors::default(),
            font: None,
            font_size: DEFAULT_FONT_SIZE,
            interface: Interface::standard(),
        }
    }
}

/// A chrome a build can offer. Each chrome crate exports one, as `KIND`. Printed by its name.
#[derive(Clone, Copy)]
pub struct ChromeKind {
    /// Its name in `[ui] chrome`.
    pub name: &'static str,
    /// Everything wrong with `[chrome.<name>]`, one line each; empty if the table is valid.
    pub check: fn(&Table) -> Vec<String>,
    /// The actions it takes as `chrome.<action>` commands, which take no argument.
    pub commands: &'static [&'static str],
    /// A new chrome shaping its text with `fonts` (the font system `sig` shares with its
    /// renderer), which is configured before anything else.
    pub new: fn(Fonts) -> Box<dyn Chrome>,
}

impl fmt::Debug for ChromeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChromeKind({})", self.name)
    }
}

/// Untrusted text made safe to show on one line: control characters and the line and
/// paragraph separators (U+2028, U+2029, which a text shaper breaks a line at) become spaces;
/// bidi embedding, override and isolate controls are dropped, so the text can't reorder what
/// follows it; at most `max_chars` characters are kept.
pub fn contained(text: &str, max_chars: usize) -> String {
    if is_contained(text, max_chars) {
        return text.to_owned();
    }
    text.chars()
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .take(max_chars)
        .collect()
}

/// Whether [`contained`] would return `text` unchanged: printable ASCII within `max_chars`
/// (a byte scan; text with any other character takes the slow path).
pub(crate) fn is_contained(text: &str, max_chars: usize) -> bool {
    text.len() <= max_chars && text.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// A committed address as an address line shows it: percent-encoded UTF-8 in its path, query
/// and fragment decoded, as browsers show it (`/R%C3%A4ksm%C3%B6rg%C3%A5s#K%C3%A4llor` reads
/// `/Räksmörgås#Källor`). What could hide or fake part of the address stays encoded: every
/// ASCII character (`%2F` stays `%2F`, `%20` stays `%20`), and whitespace, control, bidi and
/// invisible formatting characters and padlocks; so does anything that isn't UTF-8. The scheme
/// and host stay as they are (an internationalized host keeps its `xn--` form).
///
/// Typed back into the line, the shown form opens the same address: a URL parser encodes those
/// characters back to the same bytes (in upper-case hex, which servers treat the same).
pub fn readable_url(url: &str) -> Cow<'_, str> {
    let Some(start) = path_start(url) else {
        return Cow::Borrowed(url);
    };
    let (head, mut rest) = url.split_at(start);
    if !rest.contains('%') {
        return Cow::Borrowed(url);
    }
    let mut shown = String::with_capacity(url.len());
    shown.push_str(head);
    while let Some(percent) = rest.find('%') {
        shown.push_str(&rest[..percent]);
        rest = &rest[percent..];
        // The run of escapes from here, as bytes.
        let bytes: Vec<u8> = rest
            .as_bytes()
            .chunks(3)
            .map_while(|escape| match escape {
                [b'%', high, low] => Some(hex(*high)? << 4 | hex(*low)?),
                _ => None,
            })
            .collect();
        if bytes.is_empty() {
            shown.push('%');
            rest = &rest[1..];
            continue;
        }
        let mut i = 0;
        while i < bytes.len() {
            match decoded(&bytes[i..]) {
                Some((c, len)) if shows_safely(c) => {
                    shown.push(c);
                    i += len;
                }
                _ => {
                    shown.push_str(&rest[i * 3..i * 3 + 3]);
                    i += 1;
                }
            }
        }
        rest = &rest[bytes.len() * 3..];
    }
    shown.push_str(rest);
    Cow::Owned(shown)
}

/// Where the part of `url` after its scheme and host starts, if it starts with a scheme.
fn path_start(url: &str) -> Option<usize> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    let first = scheme.chars().next()?;
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.');
    if !first.is_ascii_alphabetic() || !scheme.chars().all(valid) {
        return None;
    }
    let after = colon + 1;
    Some(match url[after..].strip_prefix("//") {
        Some(authority) => after + 2 + authority.find(['/', '?', '#']).unwrap_or(authority.len()),
        None => after,
    })
}

/// The value of an ASCII hex digit.
fn hex(digit: u8) -> Option<u8> {
    char::from(digit).to_digit(16).map(|value| value as u8)
}

/// The non-ASCII character `bytes` start with, and its length, if they start with one in UTF-8.
fn decoded(bytes: &[u8]) -> Option<(char, usize)> {
    let len = match bytes.first()? {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    let c = std::str::from_utf8(bytes.get(..len)?)
        .ok()?
        .chars()
        .next()?;
    Some((c, len))
}

/// Whether `c` can be shown decoded in an address: not whitespace, a control character or one
/// that is invisible or reorders text, nor a padlock that could pass for the browser's own.
fn shows_safely(c: char) -> bool {
    let hidden = matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{1f50f}' | '\u{1f510}' | '\u{1f512}' | '\u{1f513}'
        | '\u{e0000}'..='\u{e0fff}');
    !hidden && !c.is_control() && !c.is_whitespace()
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_ascii_fast_path_agrees_with_containing() {
        for text in [
            "plain https://x.test/a%20b",
            "tab\there",
            "del\u{7f}",
            "bidi\u{202e}x",
            "ä",
            "",
        ] {
            for max in [0, 3, 100] {
                let slow: String = text
                    .chars()
                    .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .take(max)
                    .collect();
                assert_eq!(contained(text, max), slow, "{text:?} {max}");
                if is_contained(text, max) {
                    assert_eq!(slow, text);
                }
            }
        }
    }
    use super::*;

    #[test]
    fn addresses_read_decoded() {
        let cases = [
            (
                "https://sv.wikipedia.org/wiki/R%C3%A4ksm%C3%B6rg%C3%A5s#K%C3%A4llor",
                "https://sv.wikipedia.org/wiki/Räksmörgås#Källor",
            ),
            ("demo://slow?%C3%A5%C3%A4%C3%B6", "demo://slow?åäö"),
            (
                "https://a.example/?q=%E6%97%A5%E6%9C%AC",
                "https://a.example/?q=日本",
            ),
            ("https://a.example/#%F0%9F%A6%80", "https://a.example/#🦀"),
            // Lower-case hex too, and a character between two that stay encoded.
            ("https://a.example/%c3%a5", "https://a.example/å"),
            (
                "https://a.example/%20%C3%A5%2F",
                "https://a.example/%20å%2F",
            ),
            // Without a host.
            ("data:text/plain,%C3%A5", "data:text/plain,å"),
            // Only the incomplete character stays encoded.
            ("https://a.example/%C3%A5%C3", "https://a.example/å%C3"),
        ];
        for (url, shown) in cases {
            assert_eq!(readable_url(url), shown, "{url}");
        }
    }

    #[test]
    fn what_could_hide_or_fake_the_address_stays_encoded() {
        for url in [
            // ASCII, whatever it means here: a space, a slash, a percent sign, a letter.
            "https://a.example/a%20b%2Fc%25d%41%3F%23",
            // Bidi controls, which could reorder what follows.
            "https://a.example/%E2%80%AEexe.txt",
            "https://a.example/%E2%81%A6x%D8%9C",
            // Whitespace that could push the rest out of view, and invisible characters.
            "https://a.example/%C2%A0%E3%80%80%E2%80%8B%C2%AD%EF%BB%BF%E2%A0%80%C2%85",
            // A padlock, which could pass for the browser's own.
            "https://a.example/%F0%9F%94%92",
            // Control characters, and what isn't UTF-8 (Latin-1, an overlong "/", a lone byte).
            "https://a.example/%C2%80%7F%E5%C0%AF%A5%C3%28",
            // Hosts stay as they are, internationalized or percent-encoded.
            "http://xn--rksmrgs-5wao1o.example/",
            "foo://h%C3%A5st/",
            // Not an address at all.
            "r%C3%A4k: no scheme",
            "%C3%A5",
        ] {
            assert_eq!(readable_url(url), url, "{url}");
        }
    }

    /// The shown form, typed back, is the same address, and nothing in it is anything
    /// `contained` would change.
    #[test]
    fn the_shown_form_opens_the_same_address() {
        for url in [
            "https://sv.wikipedia.org/wiki/R%C3%A4ksm%C3%B6rg%C3%A5s#K%C3%A4llor",
            "https://a.example/s%C3%B6k?q=bl%C3%A5b%C3%A4r%20sylt&x=%E2%80%AE#%C3%A5%20%C3%A4",
            "https://a.example/%E6%97%A5%2F%25%F0%9F%94%92%F0%9F%A6%80",
            "demo://slow?%C3%A5%C3%A4%C3%B6",
            "file:///home/anv%C3%A4ndare/r%C3%A4k.html",
            "data:text/plain,%C3%A5%E5",
        ] {
            let shown = readable_url(url);
            assert_ne!(shown, url, "something decodes in {url}");
            let parsed = url::Url::parse(&shown).unwrap();
            assert_eq!(parsed.as_str(), url, "{shown}");
            assert_eq!(contained(&shown, usize::MAX), shown);
        }
    }
}
