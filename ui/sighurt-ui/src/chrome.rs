//! The standard chrome's behavior: input, snapshots and commands in; `ChromeState` changes,
//! actions and damage out.
//!
//! [`Model`] ties the pieces together: the browser [`Snapshot`], the [`ChromeState`], the
//! [`Layout`], the configured [`Colors`] and the fonts. Input addressed to the chrome becomes
//! [`ChromeAction`]s: browser commands for the core, tabs to select or close by their identity,
//! focus moves, clipboard requests and input-method state for the host. Everything the chrome
//! does is a command, as in the old UI: buttons and the address line issue [`Command`]s for the
//! core to run. [`crate::standard`] puts the model behind the chrome API.
//!
//! The core owns where the keyboard focus is and which commands move it: the executable hands
//! each of its focus moves (`Effect::Focus`) to [`Model::set_focus`]. The moves the chrome makes
//! itself (a click in the address line or on a page it draws, Escape, a `:command`) come out as
//! [`ChromeAction::Focus`], for the executable to tell the core.
//!
//! The address line doubles as the command line: a line starting with `:` runs the command
//! after it, such as `:tab.close 2`, so every command can be reached without a key binding.
//! Typing an address completes it from the visited pages
//! ([`InlineCompletion`](crate::extension::InlineCompletion)): the rest of
//! the address shows after the caret in the muted text color, and Right or Tab at the end of
//! the line takes it. Its
//! right end shows the keymap's indicator, if the keymap has one ("NORMAL"), and before it the
//! engine of the active tab's page while the line isn't focused, drawn as a button, as each
//! engine page's tab names its engine (`[chrome.standard] engine-label`). A click on that
//! button, exactly on the rectangle that is drawn, runs `page.switch-engine`. Under the pointer
//! it brightens and the cursor is a hand; while held it sinks; while a switch is under way it
//! names the engine being opened and ignores clicks.
//!
//! The find field takes the address line's place while it is open: `page.find` without text
//! opens it ([`Model::find_field`]), with a `/` before the text and the search's state
//! ("3 of 12", [`FindSnapshot::indicator`](crate::FindSnapshot::indicator)) at its right. Each
//! edit runs `page.find <text>`, and one that leaves only whitespace `page.find-stop`. Enter
//! closes it and gives the page the keyboard, keeping the search; Escape closes it and runs
//! `page.find-stop`. The core moving the keyboard, or another tab being selected, closes it
//! and keeps the search. While a search is under way and the field is closed, the line shows
//! its state before the engine button.
//!
//! The page area of `sig://home` is the chrome's own: a card with the heading and a hint, then
//! the sections of [`HomeInfo`] that fit, in this order: Pages, Keys (two columns where there is
//! room), Recently visited, Engines. When the page area is too short for all of them, whole
//! sections are left out, Engines first, then Recently visited, then Keys. A page's or a visited
//! page's name is a link in the accent color (the selection's, opaque): under the pointer it is
//! underlined and the cursor is a hand, and a release on the link the button went down on runs
//! `page.open <url>`, as a button runs its command. Links are not [`Target`]s: they are where the
//! page's text is laid out, so a hit is found in that layout.
//!
//! The chrome marks what needs repainting ([`Damage`]) only after an edit, a hover change, a
//! snapshot change it shows, a configuration change or a layout change: a static chrome needs
//! no tick, and a page animating never repaints it. The caret is steady, so no timer runs.
//!
//! The interface's window tree arranges it ([`Arrangement`]): its one command,
//! `chrome.toggle-tabs` ([`Model::command`]), hides the tabs or shows them again, and a tab
//! list scrolls with the wheel by whole rows.
//!
//! Must not own: key binding policy (the core resolves bindings before the chrome sees a key),
//! or the mouse's side buttons (the core's, through `[input.buttons]`).

use std::fmt;
use std::rc::Rc;

use sighurt_api::commands::{Command, CommandSet, MAX_FIND};
use sighurt_api::events::Cursor;
use sighurt_api::geometry::{LogicalSize, SurfaceRect, WindowPoint, WindowRect};
use sighurt_api::ids::RequestId;
use sighurt_api::input::{
    ButtonState, FocusEvent, Key, KeyEvent, KeyboardFocus, PointerButton, PointerEvent,
    ScrollDelta, TextInputEvent, TextInputState, TextPurpose,
};
use sighurt_api::keymap::Frontend;
use sighurt_api::ui::{Component, Kind, Node, Side};

use crate::extension::{contained, readable_url, ChromeAction, Completion, SurfaceName, TextField};
use crate::hit_test::{hit_test, Target};
use crate::layout::{Arrangement, Layout, Sizing, LABEL_SURFACES};
use crate::prompt::PromptPanel;
use crate::state::{
    is_home, ChromeState, FindField, HomeInfo, Snapshot, TabContent, TabSnapshot,
    MAX_ENGINE_DETAIL, MAX_ENGINE_NAME, MAX_MESSAGE, MAX_STATUS, NO_SUCH_PAGE,
};
use crate::text::{Fonts, ShapedText, TextStyle};

pub use crate::layout::{CHROME, PAGE, STATUS, TABS};
pub use crate::prompt::PROMPT;

/// Space between the address field's border and its text.
const ADDRESS_PADDING: f32 = 12.0;
/// What the find field shows before its text.
const FIND_PROMPT: &str = "/";
/// Rows of the tab list a wheel notch scrolls.
const ROWS_PER_NOTCH: f64 = 3.0;
/// The caret's width in logical pixels.
pub(crate) const CARET_WIDTH: f32 = 2.0;
/// The engine label's text: smaller than the title or address beside it.
pub(crate) const LABEL: TextStyle = TextStyle::XS;

/// A color, with straight (not premultiplied) alpha: sighurt-render's.
pub use sighurt_render::Rgba;

/// The chrome's colors: Sighurt's dark look by default, each overridable from the
/// configuration's `[ui.colors]` by the names in [`Colors::NAMES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    /// Window and page background.
    pub bg: Rgba,
    /// The address field and the home page's card.
    pub surface: Rgba,
    /// Buttons under the pointer.
    pub hover: Rgba,
    /// The selected tab.
    pub tab: Rgba,
    /// Lines between areas.
    pub border: Rgba,
    /// Border of the focused address field.
    pub focus: Rgba,
    /// Text.
    pub text: Rgba,
    /// Secondary text and icons.
    pub text_muted: Rgba,
    /// Hints and disabled buttons.
    pub text_dim: Rgba,
    /// Selected text in the address field.
    pub selection: Rgba,
    /// Error messages.
    pub error: Rgba,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            bg: Rgba::rgb(0x0a0a0b),
            surface: Rgba::rgb(0x18181b),
            hover: Rgba::rgb(0x27272a),
            tab: Rgba::rgb(0x27272a),
            border: Rgba::rgb(0x27272a),
            focus: Rgba::rgb(0xd4d4d8),
            text: Rgba::rgb(0xfafafa),
            text_muted: Rgba::rgb(0xa1a1aa),
            text_dim: Rgba::rgb(0x71717a),
            selection: Rgba::rgb_alpha(0x60a5fa55),
            error: Rgba::rgb(0xdc2626),
        }
    }
}

impl Colors {
    /// The color names `[ui.colors]` accepts.
    pub const NAMES: [&'static str; 11] = [
        "bg",
        "surface",
        "hover",
        "tab",
        "border",
        "focus",
        "text",
        "text_muted",
        "text_dim",
        "selection",
        "error",
    ];

    /// Sets the color called `name` to `value` (`"#rrggbb"` or `"#rrggbbaa"`), as a
    /// `[ui.colors]` entry does. The configuration loader validates every entry this way before
    /// it replaces the active colors.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), ColorError> {
        let field = match name {
            "bg" => &mut self.bg,
            "surface" => &mut self.surface,
            "hover" => &mut self.hover,
            "tab" => &mut self.tab,
            "border" => &mut self.border,
            "focus" => &mut self.focus,
            "text" => &mut self.text,
            "text_muted" => &mut self.text_muted,
            "text_dim" => &mut self.text_dim,
            "selection" => &mut self.selection,
            "error" => &mut self.error,
            _ => return Err(ColorError::Unknown(name.to_owned())),
        };
        *field = Rgba::parse(value).ok_or_else(|| ColorError::Malformed {
            name: name.to_owned(),
            value: value.to_owned(),
        })?;
        Ok(())
    }
}

/// Why a `[ui.colors]` entry was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColorError {
    /// No color has this name.
    Unknown(String),
    /// The value isn't `"#rrggbb"` or `"#rrggbbaa"`.
    Malformed {
        /// The color.
        name: String,
        /// What was given.
        value: String,
    },
}

impl fmt::Display for ColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(name) => write!(f, "unknown color {name:?}"),
            Self::Malformed { name, value } => {
                write!(
                    f,
                    "{name} should be \"#rrggbb\" or \"#rrggbbaa\", not {value:?}"
                )
            }
        }
    }
}

impl std::error::Error for ColorError {}

/// Which parts the chrome draws need repainting since [`Model::take_damage`] last ran.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Damage {
    /// The chrome surface: [`Layout::chrome`].
    pub chrome: bool,
    /// The tab list: [`Layout::tab_list`].
    pub tabs: bool,
    /// The status line: [`Layout::status`].
    pub status: bool,
    /// The label surfaces, by place in [`LABEL_SURFACES`].
    pub labels: [bool; 3],
    /// The page area, while the chrome draws a page there ([`Model::draws_page`]).
    pub page: bool,
}

impl Damage {
    const ALL: Damage = Damage {
        chrome: true,
        tabs: true,
        status: true,
        labels: [true; 3],
        page: true,
    };

    /// Whether anything needs repainting.
    pub fn any(self) -> bool {
        self.chrome || self.tabs || self.status || self.labels.contains(&true) || self.page
    }

    /// The surfaces that need repainting: [`CHROME`], [`TABS`], [`STATUS`], the label surfaces
    /// and [`PAGE`].
    pub fn surfaces(self) -> impl Iterator<Item = SurfaceName> {
        let surfaces = [
            (self.chrome, CHROME),
            (self.tabs, TABS),
            (self.status, STATUS),
            (self.labels[0], LABEL_SURFACES[0]),
            (self.labels[1], LABEL_SURFACES[1]),
            (self.labels[2], LABEL_SURFACES[2]),
            (self.page, PAGE),
        ];
        surfaces
            .into_iter()
            .filter_map(|(damaged, surface)| damaged.then_some(surface))
    }
}

/// A page the chrome draws in the page area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InternalPage<'a> {
    Home(&'a HomeInfo),
    Error { url: &'a str, message: &'a str },
}

/// The shade of a piece of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Text,
    Muted,
    Dim,
    Error,
    /// A link: the accent color.
    Link,
}

/// One block of text on a page the chrome draws, placed in window-logical coordinates.
pub(crate) struct PageText {
    pub shaped: Rc<ShapedText>,
    pub x: f32,
    pub y: f32,
    pub tone: Tone,
    pub heading: bool,
}

/// A link on a page the chrome draws: its text's rectangle in window-logical coordinates
/// (x, y, width, height) and the address a click opens.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PageLink {
    pub rect: [f32; 4],
    pub url: String,
}

/// A page the chrome draws: a card with text, centred in the page area.
pub(crate) struct PageLayout {
    /// The card: x, y, width, height.
    pub card: [f32; 4],
    pub texts: Vec<PageText>,
    pub links: Vec<PageLink>,
}

/// Part of a page the chrome draws, laid out from its own top: its texts and links, and how
/// tall it is.
#[derive(Default)]
struct Block {
    texts: Vec<PageText>,
    links: Vec<PageLink>,
    height: f32,
}

impl Block {
    /// Puts `shaped` at `x`, `y`; returns its height.
    fn text(&mut self, shaped: Rc<ShapedText>, (x, y): (f32, f32), tone: Tone) -> f32 {
        let height = shaped.height;
        let heading = false;
        self.texts.push(PageText {
            shaped,
            x,
            y,
            tone,
            heading,
        });
        height
    }

    /// Puts `shaped` at `x`, `y` as a link to `url`; returns its height.
    fn link(&mut self, shaped: Rc<ShapedText>, (x, y): (f32, f32), url: &str) -> f32 {
        let rect = [x, y, shaped.width, shaped.height];
        self.links.push(PageLink {
            rect,
            url: url.to_owned(),
        });
        self.text(shaped, (x, y), Tone::Link)
    }

    /// Adds `other` below what this holds, `gap` under it.
    fn append(&mut self, other: Block, gap: f32) {
        let top = self.height + gap;
        for mut text in other.texts {
            text.y += top;
            self.texts.push(text);
        }
        for mut link in other.links {
            link.rect[1] += top;
            self.links.push(link);
        }
        self.height = top + other.height;
    }
}

/// The parts of the home page below its heading, in the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeSection {
    Pages,
    Keys,
    Recent,
    Engines,
}

/// The sections a short page area leaves out first: Engines, then Recently visited, then Keys.
/// Pages always stays.
const DROPPED_FIRST: [HomeSection; 3] =
    [HomeSection::Engines, HomeSection::Recent, HomeSection::Keys];

/// The address line as drawn: its shaped text and where things are, in window coordinates.
pub(crate) struct AddressView {
    pub shaped: Rc<ShapedText>,
    /// Where the text's origin (its left edge, the top of its line) is.
    pub x: f32,
    pub y: f32,
    /// The visible text area: left, right.
    pub clip: (f32, f32),
    pub caret: Option<f32>,
    pub selection: Option<(f32, f32)>,
    pub preedit: Option<(f32, f32)>,
    /// The rest of a completed address after the text, and where it starts.
    pub ghost: Option<(Rc<ShapedText>, f32)>,
    /// The keymap's indicator at the field's right end, and where it starts.
    pub indicator: Option<(Rc<ShapedText>, f32)>,
    /// The active tab's engine button before the indicator.
    pub engine: Option<EngineButton>,
    /// The find field's prompt, and where it starts, while the field is open.
    pub prompt: Option<(Rc<ShapedText>, f32)>,
    /// The search's state ("3 of 12") before the engine button, and where it starts.
    pub find: Option<(Rc<ShapedText>, f32)>,
}

/// The engine button at the address field's right end, in window coordinates: its engine's
/// name and a symbol (two arrows to switch, one while switching) and, while switching, the
/// engine it switches to. The rectangle is what is drawn and what a click hits.
pub(crate) struct EngineButton {
    /// Left, top, width, height.
    pub rect: [f32; 4],
    /// Whether a switch is under way: the button shows it and ignores clicks.
    pub busy: bool,
    /// Where the text's lines start vertically.
    pub text_y: f32,
    /// The engine the tab shows, and its origin's x.
    pub name: (Rc<ShapedText>, f32),
    /// The symbol's left edge; it is [`BUTTON_ICON`] wide.
    pub icon_x: f32,
    /// The engine being switched to, with its "…", and its origin's x.
    pub target: Option<(Rc<ShapedText>, f32)>,
}

impl EngineButton {
    /// Whether `point` (window pixels) is in the button: half-open, like the other rectangles.
    pub fn contains(&self, (px, py): (f32, f32)) -> bool {
        let [x, y, w, h] = self.rect;
        px >= x && py >= y && px < x + w && py < y + h
    }
}

/// The engine button's inner padding on the left and right.
pub(crate) const BUTTON_PAD: f32 = 7.0;
/// The space between its parts.
pub(crate) const BUTTON_GAP: f32 = 4.0;
/// The width of its symbol.
pub(crate) const BUTTON_ICON: f32 = 11.0;
/// The space above and below the button inside the address field.
const BUTTON_MARGIN: f32 = 5.0;

/// The standard chrome: its state, layout and fonts, and what it does with input.
pub struct Model {
    fonts: Fonts,
    colors: Colors,
    /// As configured; [`Model::command`] can hide or show the tabs on top of it.
    arrangement: Arrangement,
    snapshot: Snapshot,
    state: ChromeState,
    layout: Layout,
    damage: Damage,
    /// What the executable was last told, so only changes are reported.
    text_input: Option<TextField>,
    /// The surface the pointer event being handled came on, when it is one of the layout's.
    receiving: Option<SurfaceName>,
    cursor: Cursor,
    /// The question the snapshot holds, as the chrome shows it ([`crate::prompt`]).
    prompt: PromptPanel,
    /// The prompt's surface needs repainting; [`Damage`] has no field for it.
    prompt_damage: bool,
}

impl Model {
    /// A chrome with `fonts` and `colors`, for a window of no size yet: call
    /// [`Model::resize`] and [`Model::set_snapshot`] before painting.
    pub fn new(fonts: Fonts, colors: Colors, arrangement: impl Into<Arrangement>) -> Self {
        let arrangement = arrangement.into();
        let layout = Layout::from_tree(
            LogicalSize::default(),
            &[],
            &arrangement.tree,
            arrangement.sizing(),
            0,
        );
        Self {
            fonts,
            colors,
            arrangement,
            snapshot: Snapshot::default(),
            state: ChromeState::default(),
            layout,
            damage: Damage::ALL,
            text_input: None,
            receiving: None,
            cursor: Cursor::Default,
            prompt: PromptPanel::new(),
            prompt_damage: false,
        }
    }

    /// Where everything goes: the placement snapshot for the host and the widget rectangles.
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// The browser state the chrome shows.
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// The chrome's interaction state.
    pub fn state(&self) -> &ChromeState {
        &self.state
    }

    /// The colors in use.
    pub fn colors(&self) -> &Colors {
        &self.colors
    }

    /// Disjoint borrows of read-only chrome state and mutable fonts, so painting does not clone
    /// layouts, tab snapshots or label spans.
    pub(crate) fn paint_parts(
        &mut self,
    ) -> (&Layout, &Snapshot, &ChromeState, &Colors, &mut Fonts) {
        (
            &self.layout,
            &self.snapshot,
            &self.state,
            &self.colors,
            &mut self.fonts,
        )
    }

    /// Whether the chrome draws the page area itself (`sig://home`, error pages), rather than
    /// an engine view showing there.
    pub fn draws_page(&self) -> bool {
        internal_page(&self.snapshot).is_some()
    }

    /// What needs repainting since the last call, which clears it.
    pub fn take_damage(&mut self) -> Damage {
        std::mem::take(&mut self.damage)
    }

    /// Whether the prompt's surface ([`PROMPT`]) needs repainting since the last call, which
    /// clears it: the prompt, its input, the pointer over its choices or its scroll changed.
    /// Apart from [`Damage`], which stays as it was.
    pub fn take_prompt_damage(&mut self) -> bool {
        self.prompt.take_dirty() | std::mem::take(&mut self.prompt_damage)
    }

    /// Where the prompt's surface goes: empty while no question is open, and when the page area
    /// has no room for it. List it last, above the others.
    pub fn prompt_rect(&self) -> WindowRect {
        self.prompt.rect()
    }

    /// Whether a question is open and the chrome has the keyboard: keys and text go to it.
    fn in_prompt_mode(&self) -> bool {
        self.state.focused && self.prompt.is_open()
    }

    /// Draws the prompt's surface ([`PROMPT`]) with `pen`.
    pub(crate) fn draw_prompt(&mut self, pen: &mut crate::Pen) {
        let active = self.state.window_active;
        self.prompt.draw(pen, &mut self.fonts, &self.colors, active);
    }

    /// Tells the prompt panel what the snapshot holds and where the page area is (the whole
    /// window in fullscreen).
    fn sync_prompt(&mut self) {
        let layout = &self.layout;
        let fullscreen = self.snapshot.fullscreen && !self.draws_page();
        let page = match fullscreen {
            true => WindowRect {
                x: 0,
                y: 0,
                width: layout.window.width,
                height: layout.window.height,
            },
            false => layout.page,
        };
        let size = layout.sizing.font_size;
        self.prompt.sync(self.snapshot.prompt.as_ref(), page, size);
    }

    /// Lays the chrome out for a window of `window` size.
    pub fn resize(&mut self, window: LogicalSize) -> Vec<ChromeAction> {
        self.relayout(window);
        self.finish(Vec::new())
    }

    /// Changes what the layout includes and how big it is, as when the configuration is
    /// reloaded. Tabs hidden or shown by `chrome.toggle-tabs` stay so.
    pub fn set_options(&mut self, arrangement: impl Into<Arrangement>) -> Vec<ChromeAction> {
        self.arrangement = arrangement.into();
        self.relayout(self.layout.window);
        self.finish(Vec::new())
    }

    /// Changes the colors, as when the configuration is reloaded.
    pub fn set_colors(&mut self, colors: Colors) {
        if colors != self.colors {
            self.colors = colors;
            self.damage = Damage::ALL;
            self.prompt.invalidate();
        }
    }

    /// Sets the text in `family` (`[ui] font`), or in the family the fonts were made with. A
    /// family that isn't installed falls back to that one ([`Fonts::set_family`]).
    pub fn set_font(&mut self, family: Option<&str>) {
        let before = self.fonts.family().map(str::to_owned);
        self.fonts.set_family(family);
        if self.fonts.family() != before.as_deref() {
            self.damage = Damage::ALL;
            self.prompt.invalidate();
        }
    }

    /// Runs the chrome's own command `chrome.<action>`: `toggle-tabs` hides the tabs, or shows
    /// them where `[chrome.standard] tabs` puts them, at the top if that is nowhere. Other
    /// actions do nothing.
    pub fn command(&mut self, action: &str) -> Vec<ChromeAction> {
        if action == "toggle-tabs" {
            self.state.tabs_toggled = !self.state.tabs_toggled;
            self.relayout(self.layout.window);
        }
        self.finish(Vec::new())
    }

    /// Shows a new browser snapshot, as after every update of the core. Parts that show
    /// nothing different aren't repainted.
    pub fn set_snapshot(&mut self, snapshot: Snapshot) -> Vec<ChromeAction> {
        if snapshot != self.snapshot {
            let old = std::mem::replace(&mut self.snapshot, snapshot);
            let new = &self.snapshot;
            let tabs = old.tabs != new.tabs;
            // The toolbar shows where the active tab can go, whether it loads, its engine,
            // whether that engine is being switched, and the keymap's indicator.
            let active = |snapshot: &Snapshot| {
                let tab = snapshot.active();
                tab.map(|tab| {
                    (
                        tab.id,
                        tab.loading,
                        tab.engine_label(),
                        tab.switching_label(),
                    )
                })
            };
            let toolbar = old.can_go_back != new.can_go_back
                || old.can_go_forward != new.can_go_forward
                || active(&old) != active(new)
                || old.keymap != new.keymap
                || old.find != new.find;
            let status = old.status != new.status;
            let page = internal_page(&old) != internal_page(new);
            let (damage, layout) = (&mut self.damage, &self.layout);
            // A label's surface is damaged when what its label says changed (or it was added
            // or removed).
            let says = |snapshot: &'_ Snapshot, id: u16| {
                snapshot
                    .labels
                    .iter()
                    .find(|(label, _)| *label == id)
                    .map(|(_, spans)| spans.clone())
            };
            let ids = old.labels.iter().chain(&new.labels).map(|(id, _)| *id);
            for id in ids.filter(|&id| says(&old, id) != says(new, id)) {
                let place = layout
                    .label_surface(id)
                    .and_then(|name| LABEL_SURFACES.iter().position(|&n| n == name));
                if let Some(place) = place {
                    damage.labels[place] = true;
                }
            }
            for (kind, changed) in [
                (Kind::AddressBar, toolbar),
                (Kind::TabBar, tabs),
                (Kind::StatusBar, status),
            ] {
                if changed {
                    mark(damage, layout, kind);
                }
            }
            self.damage.page |= page;
            if page {
                // Its links may be gone: the pointer's next move finds the one under it.
                self.state.link_hover = None;
                self.state.link_pressed = None;
            }
            if old.active().map(|tab| tab.id) != new.active().map(|tab| tab.id) {
                self.reveal_active();
            }
            self.relayout(self.layout.window);
            // A button that just became disabled, or a closed tab, is no longer hovered.
            self.state.hover = self.state.hover.filter(|&target| self.enabled(target));
        }
        // Even an unchanged snapshot settles a line opened with Enter whose load never started.
        self.sync_address();
        self.finish(Vec::new())
    }

    /// Moves the keyboard focus where the core put it (its `Effect::Focus`), after a command or
    /// a click in the page. [`KeyboardFocus::Chrome`] focuses the address line with its text
    /// selected, ready to type over. [`KeyboardFocus::Page`] leaves it and drops what was
    /// typed, except a line just opened with Enter: that stays until its tab commits another
    /// address, stops loading or is switched away from. Reports no focus action, since the move
    /// is done.
    pub fn set_focus(&mut self, focus: KeyboardFocus) -> Vec<ChromeAction> {
        // The find field closes, and the search stays.
        self.close_find();
        match focus {
            KeyboardFocus::Chrome => self.focus_address(),
            KeyboardFocus::Page => self.page_takes_focus(),
        }
        self.finish(Vec::new())
    }

    /// The focused address line holds `text` instead, as if typed over its selected address,
    /// the caret at its end (`location.focus <text>`). Cut to what the editor holds. Ignored
    /// while the line doesn't have the keyboard.
    pub fn line_text(&mut self, text: &str) -> Vec<ChromeAction> {
        if self.state.focused {
            let before = self.state.address.clone();
            self.state.address.select_all();
            self.state.address.insert(text);
            self.edited(&before);
        }
        self.finish(Vec::new())
    }

    /// Opens the find field in the address line's place, holding `text` selected, ready to
    /// type over (`page.find` without text, right after the core focused the line). Ignored
    /// while the line doesn't have the keyboard. Opening it searches nothing: `text` is the
    /// search already under way, if any.
    pub fn find_field(&mut self, text: &str) -> Vec<ChromeAction> {
        if self.state.focused {
            let searched = text.trim().to_owned();
            if self.state.find.is_none() {
                let address = std::mem::take(&mut self.state.address);
                self.state.find = Some(FindField { address, searched });
            } else if let Some(field) = &mut self.state.find {
                field.searched = searched;
            }
            self.state.address.set_text(text);
            self.state.address.select_all();
            self.clear_error();
            self.mark(Kind::AddressBar);
        }
        self.finish(Vec::new())
    }

    /// The window gained or lost keyboard focus.
    pub fn window_focus(&mut self, event: FocusEvent) -> Vec<ChromeAction> {
        self.state.window_active = event == FocusEvent::Activated;
        // The prompt's caret and selection show only while the window is active.
        self.prompt.invalidate();
        if !self.state.window_active {
            self.state.pressed = None;
            self.state.selecting = false;
            // A held engine button sinks; losing the window cancels that, so it has to be drawn
            // again.
            self.mark_if(Kind::AddressBar, self.state.label_pressed);
            self.state.label_pressed = false;
            self.state.link_pressed = None;
        }
        // Only the focused address line looks different: its caret and selection show while
        // the window is active.
        self.mark_if(Kind::AddressBar, self.state.focused);
        self.finish(Vec::new())
    }

    /// Pointer input on a chrome surface placed at `surface` (the chrome, the tab list, the
    /// status line or the page area while the chrome draws it), with the event's positions
    /// local to it. The wheel scrolls the tab list.
    pub fn pointer(&mut self, surface: WindowRect, event: &PointerEvent) -> Vec<ChromeAction> {
        // The prompt's surface is the panel's, and covers what is under it.
        if self.prompt.is_open() && surface == self.prompt.rect() {
            let actions = self.prompt.pointer(surface, event);
            return self.finish(actions);
        }
        let layout = &self.layout;
        let listed = layout.surfaces.iter().find(|s| s.rect == surface);
        self.receiving = match listed {
            Some(listed) => Some(listed.name),
            None => (surface == layout.page).then_some(PAGE),
        };
        let mut actions = Vec::new();
        match *event {
            PointerEvent::Enter { position } | PointerEvent::Motion { position, .. } => {
                self.motion(surface.to_window(position));
            }
            PointerEvent::Leave => {
                self.leave_label();
                self.set_hover(None);
                self.set_link_hover(None);
            }
            PointerEvent::Button {
                button,
                state,
                position,
                modifiers,
            } => {
                let point = surface.to_window(position);
                match (button, state) {
                    (PointerButton::Left, ButtonState::Pressed) => {
                        self.press(point, modifiers.shift, &mut actions)
                    }
                    (PointerButton::Left, ButtonState::Released) => {
                        self.release(point, &mut actions)
                    }
                    _ => {}
                }
            }
            PointerEvent::Scroll {
                delta, position, ..
            } => {
                if self.layout.tab_list.contains(surface.to_window(position)) {
                    self.scroll_tabs(delta);
                }
            }
        }
        self.finish(actions)
    }

    /// A key the core didn't bind, while the chrome has logical focus.
    pub fn key(&mut self, event: &KeyEvent) -> Vec<ChromeAction> {
        let mut actions = Vec::new();
        if self.in_prompt_mode() {
            actions = self.prompt.key(event);
        } else if self.state.focused && event.state == ButtonState::Pressed {
            let before = self.state.address.clone();
            self.edit_key(event, &mut actions);
            self.edited(&before);
        }
        self.finish(actions)
    }

    /// An update from the input method, while the chrome has logical focus.
    pub fn text_input(&mut self, event: &TextInputEvent) -> Vec<ChromeAction> {
        if self.in_prompt_mode() {
            let actions = self.prompt.text_input(event);
            return self.finish(actions);
        }
        if self.state.focused {
            let before = self.state.address.clone();
            self.state.address.input_method(event);
            self.edited(&before);
        }
        self.finish(Vec::new())
    }

    /// The clipboard's text for the [`ChromeAction::Paste`] with `request`. Only the latest request
    /// is answered, once, and only while the line has kept focus and its tab since it asked: a
    /// late answer for a request the user left behind is ignored.
    pub fn paste(&mut self, request: RequestId, text: &str) -> Vec<ChromeAction> {
        if self.prompt.expects(request) {
            let actions = self.prompt.paste(request, text);
            return self.finish(actions);
        }
        if self.state.paste == Some(request) {
            self.state.paste = None;
            let before = self.state.address.clone();
            self.state.address.paste(text);
            self.edited(&before);
        }
        self.finish(Vec::new())
    }

    /// What the visited pages complete the line's text to, for the latest
    /// [`ChromeAction::Complete`] (`request`). An answer to an older request, or for text the
    /// line no longer has, is ignored.
    pub fn completions(&mut self, request: RequestId, matches: &[Completion]) -> Vec<ChromeAction> {
        let state = &mut self.state;
        if state.completion.answer(request, matches, &state.address) {
            self.mark(Kind::AddressBar);
        }
        self.finish(Vec::new())
    }

    /// The tree as configured, with the tabs hidden or shown at the top by
    /// `chrome.toggle-tabs`.
    fn shown_tree(&self) -> Node {
        let mut tree = self.arrangement.tree.clone();
        if self.state.tabs_toggled {
            // Neither can fail on a tree that passed the check: the window's trees have one
            // address bar or command line, and a tab bar fits at the top of any.
            let shown = tree.has(Kind::TabBar);
            let _ = tree.change(Frontend::Gui, |tree| match shown {
                true => tree.remove(Kind::TabBar),
                false => tree.place(Component::new(Kind::TabBar), Side::Top),
            });
        }
        tree
    }

    fn relayout(&mut self, window: LogicalSize) {
        let tabs: Vec<_> = self.snapshot.tabs.iter().map(|tab| tab.id).collect();
        let tree = self.shown_tree();
        let sizing = self.arrangement.sizing();
        let layout = Layout::from_tree(window, &tabs, &tree, sizing, self.state.first_row);
        self.state.first_row = layout.first_row;
        if layout == self.layout {
            self.sync_prompt();
            return;
        }
        let old = std::mem::replace(&mut self.layout, layout);
        let new = &self.layout;
        // Anything but the tabs moving moves every surface's contents.
        let still = |layout: &Layout| Layout {
            tabs: Vec::new(),
            new_tab: WindowRect::default(),
            first_row: 0,
            rows: 0,
            ..layout.clone()
        };
        let resized = still(&old) != still(new);
        let tabs_moved = old.tabs != new.tabs || old.new_tab != new.new_tab;
        self.mark_if(Kind::TabBar, tabs_moved);
        if resized {
            self.damage = Damage::ALL;
        }
        self.sync_prompt();
    }

    /// Scrolls the tab list's first row so the active tab is in view, as after a switch.
    fn reveal_active(&mut self) {
        let active = self.snapshot.tabs.iter().position(|tab| tab.active);
        let (Some(active), rows) = (active, self.layout.rows) else {
            return;
        };
        let first = &mut self.state.first_row;
        if active < *first {
            *first = active;
        } else if rows > 0 && active >= *first + rows {
            *first = active + 1 - rows;
        }
    }

    /// Scrolls the tab list by `delta`, a row at a time: a wheel notch is
    /// [`ROWS_PER_NOTCH`] rows, and smooth scrolling moves a row for each row's height.
    fn scroll_tabs(&mut self, delta: ScrollDelta) {
        let pitch = f64::from(self.layout.row_pitch());
        self.state.scrolled += match delta {
            ScrollDelta::Wheel { y, .. } => f64::from(y) / 120.0 * ROWS_PER_NOTCH * pitch,
            ScrollDelta::Pixels { y, .. } => y,
        };
        let rows = (self.state.scrolled / pitch).trunc();
        self.state.scrolled -= rows * pitch;
        let before = self.layout.first_row;
        self.state.first_row = (before as f64 + rows).max(0.0) as usize;
        self.relayout(self.layout.window);
        if self.layout.first_row != before {
            // Other rows are under the pointer now; the next motion finds which.
            self.set_hover(None);
            self.leave_label();
        }
    }

    /// Shows the active tab's committed address ([`readable_url`]), unless the user is editing
    /// it or it shows a line opened with Enter whose tab is still loading from the same
    /// committed address. Switching tabs drops both, and a pending paste.
    fn sync_address(&mut self) {
        // The find field holds the search, not the address; another tab closes it.
        if self.state.find.is_some() {
            if self.snapshot.active().map(|tab| tab.id) == self.state.address_tab {
                return;
            }
            self.close_find();
        }
        let active = self.snapshot.active();
        let tab = active.map(|tab| tab.id);
        let url = active.map_or("", |tab| tab.url.as_str());
        let loading = active.is_some_and(|tab| tab.loading);
        let switched = tab != self.state.address_tab;
        self.state.address_tab = tab;
        if switched {
            self.state.paste = None;
            if self.state.completion.clear() {
                mark(&mut self.damage, &self.layout, Kind::AddressBar);
            }
        }
        let opened = self.state.opened.as_deref();
        let settled = opened.is_some_and(|from| switched || !loading || from != url);
        if settled {
            self.state.opened = None;
        }
        let editor = &self.state.address;
        let editing = editor.is_modified() || editor.preedit().is_some();
        let shown = readable_url(url);
        if (switched || settled || !editing) && (editor.text() != shown || editing) {
            self.state.address.set_text(&shown);
            self.clear_error();
            self.mark(Kind::AddressBar);
        }
    }

    /// Drops what was typed: the line shows the committed address again.
    fn discard_edit(&mut self) {
        let url = self.snapshot.active().map_or("", |tab| tab.url.as_str());
        let shown = readable_url(url);
        if self.state.address.is_modified() || self.state.address.text() != shown {
            self.state.address.set_text(&shown);
            self.mark(Kind::AddressBar);
        }
        self.state.opened = None;
        self.clear_error();
    }

    /// Closes the find field, if it is open: the address line comes back as it was. The search
    /// stays.
    fn close_find(&mut self) {
        if let Some(field) = self.state.find.take() {
            self.state.address = field.address;
            self.mark(Kind::AddressBar);
        }
    }

    fn clear_error(&mut self) {
        if self.state.command_error.take().is_some() {
            self.mark(Kind::AddressBar);
            self.mark(Kind::StatusBar);
        }
    }

    /// Focuses the address line with its text selected.
    fn focus_address(&mut self) {
        self.sync_address();
        let before = self.state.address.clone();
        self.state.address.select_all();
        self.edited(&before);
        self.mark_if(Kind::AddressBar, !self.state.focused);
        self.state.focused = true;
    }

    /// Gives the page focus, if the chrome has it, keeping the line as it is.
    fn leave(&mut self, actions: &mut Vec<ChromeAction>) {
        if self.state.focused {
            self.unfocus();
            actions.push(ChromeAction::Focus(KeyboardFocus::Page));
        }
    }

    /// The page takes focus: what was typed is dropped, unless it was just opened.
    fn page_takes_focus(&mut self) {
        if self.state.opened.is_none() {
            self.discard_edit();
        }
        self.unfocus();
    }

    fn unfocus(&mut self) {
        self.state.paste = None;
        if self.state.focused {
            self.state.focused = false;
            self.state.selecting = false;
            self.state.address.clear_preedit();
            self.mark(Kind::AddressBar);
        }
    }

    /// Notes an editor change since `before`: a repaint, and a changed line is an edit again
    /// (not the line opened last) and drops a command error.
    fn edited(&mut self, before: &crate::text_edit::TextEditor) {
        if self.state.address != *before {
            self.mark(Kind::AddressBar);
            if self.state.address.text() != before.text() {
                self.state.opened = None;
                self.clear_error();
            }
        }
    }

    fn edit_key(&mut self, event: &KeyEvent, actions: &mut Vec<ChromeAction>) {
        let select = event.modifiers.shift;
        // Control as a modifier, not as a key the layout used to make a character.
        let word = event.modifiers.control && !event.consumed.control;
        // Alt the same way: a shortcut the core didn't bind types nothing, as in the old URL bar.
        let alt = event.modifiers.alt && !event.consumed.alt;
        // Right or Tab at the end of the line takes the completion shown.
        let plain = !select && !word && !alt;
        let takes = matches!(&event.key, Key::Named(name) if name == "ArrowRight" || name == "Tab");
        let state = &mut self.state;
        if plain && takes && state.completion.accept(&mut state.address) {
            return;
        }
        let editor = &mut self.state.address;
        match &event.key {
            Key::Named(name) => match name.as_str() {
                "Escape" if self.state.find.is_some() => {
                    self.close_find();
                    self.discard_edit();
                    self.leave(actions);
                    actions.push(ChromeAction::Command(Command::PageFindStop));
                }
                "Escape" => {
                    self.discard_edit();
                    self.leave(actions);
                }
                "Enter" => self.submit(actions),
                "ArrowLeft" | "ArrowRight" if word => {
                    editor.move_word(name == "ArrowRight", select)
                }
                "ArrowLeft" | "ArrowRight" => editor.move_grapheme(name == "ArrowRight", select),
                "Home" => editor.move_to(0, select),
                "End" => editor.move_to(editor.text().len(), select),
                "Backspace" | "Delete" if word => editor.delete_word(name == "Delete"),
                "Backspace" | "Delete" => editor.delete_grapheme(name == "Delete"),
                _ => {}
            },
            _ if word => match shortcut_letter(event) {
                Some('a') => editor.select_all(),
                Some(letter @ ('c' | 'x')) => {
                    if let Some(text) = editor.selected_text() {
                        actions.push(ChromeAction::Copy(text.to_owned()));
                        if letter == 'x' {
                            editor.insert("");
                        }
                    }
                }
                Some('v') => {
                    let request = RequestId::next();
                    self.state.paste = Some(request);
                    actions.push(ChromeAction::Paste(request));
                }
                _ => {}
            },
            _ => {
                if let Some(text) = event.text.as_deref().filter(|_| !alt) {
                    editor.insert(text);
                }
            }
        }
    }

    /// Enter: open what was typed, or run it as a command after a `:`.
    fn submit(&mut self, actions: &mut Vec<ChromeAction>) {
        // The find field: the current match is the one wanted; the search stays.
        if self.state.find.is_some() {
            self.close_find();
            self.discard_edit();
            self.leave(actions);
            return;
        }
        let line = self.state.address.text().trim();
        if let Some(command) = line.strip_prefix(':') {
            let commands = CommandSet::ANY.with_custom_commands(&self.snapshot.commands);
            match commands.parse(command) {
                Ok(command) => {
                    self.discard_edit();
                    self.leave(actions);
                    actions.push(ChromeAction::Command(command));
                }
                Err(error) => {
                    self.state.command_error = Some(format!(":{}: {error}", command.trim()));
                    self.mark(Kind::AddressBar);
                    self.mark(Kind::StatusBar);
                }
            }
        } else if line.is_empty() {
            self.discard_edit();
            self.leave(actions);
        } else {
            // The core gives the page focus; the line keeps showing what is being opened.
            let url = self.snapshot.active().map_or("", |tab| tab.url.as_str());
            self.state.opened = Some(url.to_owned());
            actions.push(ChromeAction::Command(Command::PageOpen(line.to_owned())));
        }
    }

    fn motion(&mut self, point: WindowPoint) {
        let link = self.link_at(point);
        self.set_link_hover(link);
        let over = self.on_engine_label(point);
        if over != self.state.label_hover {
            self.state.label_hover = over;
            self.mark(Kind::AddressBar);
        }
        let target =
            hit_test(&self.layout, point).filter(|&t| self.enabled(t) && self.on_receiving(t));
        self.set_hover(target.filter(|_| !over));
        if self.state.selecting {
            let offset = self.address_offset(point.x as f32);
            let before = self.state.address.clone();
            self.state.address.move_to(offset, true);
            self.edited(&before);
        }
    }

    /// The address of the link at `point` on the page the chrome draws, if one is there.
    fn link_at(&mut self, point: WindowPoint) -> Option<String> {
        let on_page = self.receiving.is_none_or(|surface| surface == PAGE);
        if !on_page || !self.layout.page.contains(point) {
            return None;
        }
        let (x, y) = (point.x as f32, point.y as f32);
        let layout = self.page_layout()?;
        let link = layout.links.into_iter().find(|link| {
            let [left, top, width, height] = link.rect;
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        });
        link.map(|link| link.url)
    }

    /// The pointer is over the link to `url`, or over none.
    fn set_link_hover(&mut self, url: Option<String>) {
        if url != self.state.link_hover {
            self.state.link_hover = url;
            self.damage.page = true;
        }
    }

    /// The pointer is not over the engine button any more.
    fn leave_label(&mut self) {
        if std::mem::take(&mut self.state.label_hover) {
            self.mark(Kind::AddressBar);
        }
    }

    fn set_hover(&mut self, target: Option<Target>) {
        if target != self.state.hover {
            let old = std::mem::replace(&mut self.state.hover, target);
            for target in [old, target].into_iter().flatten() {
                self.damage_target(target);
            }
        }
    }

    /// Marks the surface `target` is drawn on for repainting.
    fn damage_target(&mut self, target: Target) {
        self.mark(owner(target));
    }

    /// Marks the surface the layout puts `kind` on for repainting: the ownership map is the
    /// one place that says where a component is drawn. Tabs that aren't shown mark the tabs'
    /// surface, as before trees, which lists nothing then.
    fn mark(&mut self, kind: Kind) {
        mark(&mut self.damage, &self.layout, kind);
    }

    /// [`Model::mark`], if `changed`.
    fn mark_if(&mut self, kind: Kind, changed: bool) {
        if changed {
            self.mark(kind);
        }
    }

    /// Whether `target` is drawn on the surface the pointer event came on: a covered control
    /// on another surface is never hit through this one.
    fn on_receiving(&self, target: Target) -> bool {
        let owner = self.layout.surface_of(owner(target));
        self.receiving.is_none() || owner == self.receiving
    }

    fn press(&mut self, point: WindowPoint, extend: bool, actions: &mut Vec<ChromeAction>) {
        if self.on_engine_label(point) {
            // A press on a busy button is swallowed: it doesn't focus the address line, and its
            // release runs nothing.
            self.state.label_pressed = !self.engine_busy();
            self.state.pressed = None;
            self.mark(Kind::AddressBar);
            return;
        }
        self.state.label_pressed = false;
        self.state.link_pressed = self.link_at(point);
        let target =
            hit_test(&self.layout, point).filter(|&t| self.enabled(t) && self.on_receiving(t));
        self.state.pressed = target;
        match target {
            // The first click selects everything, ready to type over; later ones place the
            // cursor, and dragging selects.
            Some(Target::Address) if !self.state.focused => {
                self.focus_address();
                actions.push(ChromeAction::Focus(KeyboardFocus::Chrome));
            }
            Some(Target::Address) => {
                let offset = self.address_offset(point.x as f32);
                let before = self.state.address.clone();
                self.state.address.move_to(offset, extend);
                self.state.selecting = !extend;
                self.edited(&before);
            }
            // A click on a page the chrome draws gives the page focus, as the core does for a
            // click on an engine's page.
            None if self.layout.page.contains(point) && self.state.focused => {
                self.page_takes_focus();
                actions.push(ChromeAction::Focus(KeyboardFocus::Page));
            }
            _ => {}
        }
    }

    fn release(&mut self, point: WindowPoint, actions: &mut Vec<ChromeAction>) {
        self.state.selecting = false;
        let on_label = std::mem::take(&mut self.state.label_pressed);
        if on_label {
            self.mark(Kind::AddressBar);
            if self.on_engine_label(point) && !self.engine_busy() {
                actions.push(ChromeAction::Command(Command::PageSwitchEngine));
            }
            return;
        }
        // A link opens when the button comes up on the link it went down on.
        if let Some(url) = self.state.link_pressed.take() {
            if self.link_at(point).as_ref() == Some(&url) {
                actions.push(ChromeAction::Command(Command::PageOpen(url)));
            }
            return;
        }
        let pressed = self.state.pressed.take();
        let target =
            hit_test(&self.layout, point).filter(|&t| self.enabled(t) && self.on_receiving(t));
        if pressed.is_none() || pressed != target {
            return;
        }
        let action = match target {
            Some(Target::Tab(id)) => ChromeAction::SelectTab(id),
            Some(Target::CloseTab(id)) => ChromeAction::CloseTab(id),
            Some(Target::NewTab) => ChromeAction::Command(Command::TabNew(None)),
            Some(Target::Back) => ChromeAction::Command(Command::PageBack),
            Some(Target::Forward) => ChromeAction::Command(Command::PageForward),
            Some(Target::ReloadOrStop) => match self.snapshot.active().is_some_and(|t| t.loading) {
                true => ChromeAction::Command(Command::PageStop),
                false => ChromeAction::Command(Command::PageReload),
            },
            Some(Target::Address) | None => return,
        };
        actions.push(action);
    }

    /// Whether `point` lies in the engine button: the rectangle that is drawn, and nothing
    /// around it. Half-open, like the chrome's other rectangles. The button is not a hover
    /// [`Target`]; see [`ChromeState::label_hover`].
    fn on_engine_label(&mut self, point: WindowPoint) -> bool {
        let editor = Some(self.editor_surface());
        if self.receiving.is_some() && self.receiving != editor {
            return false;
        }
        let point = (point.x as f32, point.y as f32);
        let button = self.address_view().engine;
        button.is_some_and(|button| button.contains(point))
    }

    /// Whether the engine button is drawn and a switch is already under way.
    fn engine_busy(&mut self) -> bool {
        self.address_view().engine.is_some_and(|button| button.busy)
    }

    /// Whether `target` reacts now: back and forward only when there is somewhere to go, and
    /// tabs while they exist.
    fn enabled(&self, target: Target) -> bool {
        match target {
            Target::Back => self.snapshot.can_go_back,
            Target::Forward => self.snapshot.can_go_forward,
            Target::Tab(id) | Target::CloseTab(id) => self.layout.tab(id).is_some(),
            _ => true,
        }
    }

    /// The editor offset nearest to window position `x`.
    fn address_offset(&mut self, x: f32) -> usize {
        if self.state.address.preedit().is_some() {
            return self.state.address.cursor();
        }
        let view = self.address_view();
        view.shaped.offset_at(x - view.x)
    }

    /// Scrolls the address line to its caret, asks for completions of what was typed, and
    /// reports what the host needs to know.
    fn finish(&mut self, mut actions: Vec<ChromeAction>) -> Vec<ChromeAction> {
        // The find field searches as it is edited.
        if let Some(field) = &mut self.state.find {
            let text = cut(self.state.address.text().trim(), MAX_FIND);
            if text != field.searched {
                field.searched = text.to_owned();
                actions.push(ChromeAction::Command(match text.is_empty() {
                    true => Command::PageFindStop,
                    false => Command::PageFind(Some(text.to_owned())),
                }));
            }
        }
        // An address typed completes; a command line or the find field never does.
        let state = &mut self.state;
        let completes = state.focused && state.find.is_none();
        actions.extend(state.completion.update(&state.address, completes));
        let before = self.state.address.scroll();
        if self.state.focused {
            let view = self.address_view();
            let field = (view.clip.1 - view.clip.0).max(0.0);
            let caret = view.caret.map_or(0.0, |x| x - view.x);
            let width = view.shaped.width;
            self.state
                .address
                .scroll_to_caret(caret, CARET_WIDTH, width, field);
        } else {
            self.state.address.reset_scroll();
        }
        if self.state.address.scroll() != before {
            self.mark(Kind::AddressBar);
        }

        let surface = self.editor_surface();
        // While a question is open the keyboard is its: its input's field, or none.
        let field = match self.in_prompt_mode() {
            true => self.prompt.text_field(&mut self.fonts),
            false => (self.state.focused).then(|| TextField::new(surface, self.text_input_state())),
        };
        if field != self.text_input {
            self.text_input = field.clone();
            actions.push(ChromeAction::TextInput(field));
        }
        let idle_button = self.address_view().engine.map(|button| !button.busy);
        let on_button = self.state.label_hover && idle_button == Some(true);
        let on_link = self.state.link_hover.is_some();
        let cursor = match self.state.hover {
            _ if on_button || on_link || self.prompt.hovering() => Cursor::Pointer,
            Some(Target::Address) => Cursor::Text,
            Some(_) => Cursor::Pointer,
            None => Cursor::Default,
        };
        if cursor != self.cursor {
            self.cursor = cursor;
            actions.push(ChromeAction::Cursor(cursor));
        }
        actions
    }

    fn text_input_state(&mut self) -> TextInputState {
        let view = self.address_view();
        let surface = self.editor_surface();
        let chrome = self
            .layout
            .surface(surface)
            .map_or(self.layout.chrome, |s| s.rect);
        let x = view.caret.unwrap_or(view.x) - chrome.x as f32;
        TextInputState {
            caret: SurfaceRect {
                x: x.round() as i32,
                y: view.y as i32 - chrome.y,
                width: CARET_WIDTH as u32,
                height: self.layout.sizing.text(TextStyle::SM).line_height.into(),
            },
            surrounding: Some(self.state.address.surrounding()),
            purpose: match self.state.find {
                Some(_) => TextPurpose::Normal,
                None => TextPurpose::Url,
            },
            multiline: false,
        }
    }

    /// The surface the editor (the address line) is drawn on, from the ownership map.
    fn editor_surface(&self) -> SurfaceName {
        self.layout.surface_of(Kind::AddressBar).unwrap_or(CHROME)
    }

    /// The address line as drawn now.
    pub(crate) fn address_view(&mut self) -> AddressView {
        let editor = &self.state.address;
        let display = editor.display();
        let sizing = self.layout.sizing;
        let bar = self.layout.address_bar.clone().unwrap_or_default();
        let style = sizing.text(TextStyle::SM);
        let shaped = self.fonts.line(&display.text, style);
        let field = self.layout.address;
        let padding = sizing.scaled(ADDRESS_PADDING);
        let right = field.x as f32 + field.width as f32 - padding;
        // The keymap's indicator ("NORMAL") takes up to a third of the field, on its right.
        let indicator = self
            .snapshot
            .keymap
            .as_deref()
            .filter(|text| bar.indicator && !text.is_empty());
        let indicator = indicator.map(|text| {
            let shaped = self.fonts.fitted(text, style, field.width as f32 / 3.0);
            let x = right - shaped.width;
            (shaped, x)
        });
        let label_right = indicator.as_ref().map_or(right, |(_, x)| x - padding);
        // The engine of the active tab's page as a button, before the indicator, if it fits in a
        // third of the field, while the line isn't being edited.
        let active = self.snapshot.active().filter(|_| !self.state.focused);
        let engine = active.filter(|_| bar.engine_button).and_then(|tab| {
            engine_button_text(&mut self.fonts, sizing, tab, field.width as f32 / 3.0)
        });
        let find_right = engine
            .as_ref()
            .map_or(label_right, |button| label_right - button.width - padding);
        // The search's state before them, in the find field and while the line isn't edited.
        let finding = self.state.find.is_some();
        let find = self
            .snapshot
            .find
            .as_ref()
            .filter(|_| bar.find_state && (finding || !self.state.focused));
        let engine_name = self.snapshot.active().and_then(TabSnapshot::engine_label);
        let find = find
            .map(|find| find.indicator(engine_name.as_deref()))
            .filter(|text| !text.is_empty())
            .map(|text| {
                let shaped = self.fonts.fitted(&text, style, field.width as f32 / 3.0);
                let x = find_right - shaped.width;
                (shaped, x)
            });
        let text_right = find.as_ref().map_or(find_right, |(_, x)| x - padding);
        // The find field's prompt, where the text would start.
        let left = field.x as f32 + padding;
        let prompt = finding.then(|| (self.fonts.line(FIND_PROMPT, style), left));
        let text_left = prompt
            .as_ref()
            .map_or(left, |(shaped, x)| x + shaped.width + sizing.scaled(4.0));
        let clip = (text_left, text_right.max(text_left));
        let x = clip.0 - editor.scroll();
        // On a whole logical pixel, as the input method's caret rectangle is.
        let y =
            field.y as f32 + ((field.height as f32 - f32::from(style.line_height)) / 2.0).floor();
        let engine = engine.map(|text| {
            let k = |px| sizing.scaled(px);
            let label_line = f32::from(sizing.text(LABEL).line_height);
            let height = (field.height as f32 - 2.0 * k(BUTTON_MARGIN)).max(label_line + 2.0);
            let top = field.y as f32 + ((field.height as f32 - height) / 2.0).floor();
            let width = text.width.ceil();
            let left = (label_right - width).floor();
            let text_y = top + ((height - label_line) / 2.0).floor();
            let name_x = left + k(BUTTON_PAD);
            let icon_x = name_x + text.name.width + k(BUTTON_GAP);
            let target = text
                .target
                .map(|shaped| (shaped, icon_x + k(BUTTON_ICON) + k(BUTTON_GAP)));
            EngineButton {
                rect: [left, top, width, height],
                busy: target.is_some(),
                text_y,
                name: (text.name, name_x),
                icon_x,
                target,
            }
        });
        let span = |range: &std::ops::Range<usize>| {
            let (a, b) = (shaped.x_at(range.start), shaped.x_at(range.end));
            (x + a.min(b), x + a.max(b))
        };
        let ghost = self
            .state
            .completion
            .ghost(editor)
            .filter(|_| self.state.focused);
        let ghost = ghost.map(|rest| (self.fonts.line(rest, style), x + shaped.width));
        AddressView {
            caret: display.caret.map(|offset| x + shaped.x_at(offset)),
            selection: (!display.selection.is_empty()).then(|| span(&display.selection)),
            preedit: display.preedit.as_ref().map(span),
            ghost,
            shaped,
            x,
            y,
            clip,
            indicator,
            engine,
            prompt,
            find,
        }
    }

    /// The status line and its tone: a command error, else the snapshot's status (a hovered
    /// link's address reads decoded, as in the address line).
    pub(crate) fn status_line(&self) -> Option<(String, Tone)> {
        match (&self.state.command_error, &self.snapshot.status) {
            (Some(error), _) => Some((contained(error, MAX_STATUS), Tone::Error)),
            (None, Some(status)) => {
                let status = contained(&readable_url(status), MAX_STATUS);
                Some((status, Tone::Muted))
            }
            (None, None) => None,
        }
    }

    /// Whether the label `id` says anything now.
    pub(crate) fn label_says(&self, id: u16) -> bool {
        self.snapshot
            .labels
            .iter()
            .any(|(label, spans)| *label == id && !spans.is_empty())
    }

    /// The page the chrome draws in the page area, laid out, if it draws one.
    pub(crate) fn page_layout(&mut self) -> Option<PageLayout> {
        let page = self.layout.page;
        let sizing = self.layout.sizing;
        let (k, style) = (|px| sizing.scaled(px), |style| sizing.text(style));
        let card_width = (page.width as f32 - k(32.0)).min(k(560.0));
        if card_width < k(80.0) || page.height == 0 {
            return None;
        }
        let inner = card_width - k(40.0);
        let fonts = &mut self.fonts;
        let mut texts = Vec::new();
        let mut links = Vec::new();
        let mut y = 0.0;
        let mut add = |shaped: Rc<ShapedText>, x: f32, top: f32, tone, heading| {
            let height = shaped.height;
            texts.push(PageText {
                shaped,
                x,
                y: top,
                tone,
                heading,
            });
            height
        };
        match internal_page(&self.snapshot)? {
            InternalPage::Home(home) => {
                // The room the card's text has without leaving the page area.
                let room = page.height as f32 - k(32.0) - k(40.0);
                let block = home_page(fonts, sizing, home, inner, room);
                texts.extend(block.texts);
                links = block.links;
                y += block.height;
            }
            InternalPage::Error { url, message } => {
                let heading = fonts.line("Can't show this address", style(TextStyle::HEADING));
                y += add(heading, 0.0, y, Tone::Text, true);
                y += k(8.0);
                let url = contained(&readable_url(url), 1000);
                y += add(
                    fonts.wrapped(&url, style(TextStyle::XS), inner),
                    0.0,
                    y,
                    Tone::Dim,
                    false,
                );
                y += k(12.0);
                let message = contained(message, MAX_MESSAGE);
                let message = fonts.wrapped(&message, style(TextStyle::SM), inner);
                y += add(message, 0.0, y, Tone::Muted, false);
            }
        }
        let card_height = y + k(40.0);
        let card_x = (page.x as f32 + (page.width as f32 - card_width) / 2.0).round();
        let top = ((page.height as f32 - card_height) / 2.0).max(k(16.0));
        let card_y = page.y as f32 + top.round();
        for text in &mut texts {
            text.x += card_x + k(20.0);
            text.y += card_y + k(20.0);
        }
        for link in &mut links {
            link.rect[0] += card_x + k(20.0);
            link.rect[1] += card_y + k(20.0);
        }
        Some(PageLayout {
            card: [card_x, card_y, card_width, card_height],
            texts,
            links,
        })
    }
}

/// The home page's text, `inner` wide: its heading and hint, then the sections that fit in
/// `room` (see [`DROPPED_FIRST`]). An empty section is not shown.
fn home_page(fonts: &mut Fonts, sizing: Sizing, home: &HomeInfo, inner: f32, room: f32) -> Block {
    let (k, style) = (|px| sizing.scaled(px), |style| sizing.text(style));
    let mut top = Block::default();
    let heading = fonts.line("Sighurt", style(TextStyle::HEADING));
    let heading_width = heading.width;
    top.height = top.text(heading, (0.0, 0.0), Tone::Text);
    top.texts[0].heading = true;
    if !home.version.is_empty() {
        let version = contained(&home.version, 64);
        let version_style = style(TextStyle::XS);
        let y = fonts.baseline(style(TextStyle::HEADING)) - fonts.baseline(version_style);
        let version = fonts.fitted(&version, version_style, (inner - heading_width).max(0.0));
        top.text(version, (heading_width + k(8.0), y), Tone::Dim);
    }
    let file = match home.config_path.as_str() {
        "" => "its configuration file".to_owned(),
        path => contained(path, 1000),
    };
    let hint = format!(
        "Type an address or a search above, or a command after a colon, such as :tab.new. \
         Engines, search, keys and colors are set in {file}."
    );
    let mut hint_block = Block::default();
    hint_block.height = hint_block.text(
        fonts.wrapped(&hint, style(TextStyle::SM), inner),
        (0.0, 0.0),
        Tone::Muted,
    );
    top.append(hint_block, k(8.0));

    let mut sections: Vec<(HomeSection, Block)> = [
        HomeSection::Pages,
        HomeSection::Keys,
        HomeSection::Recent,
        HomeSection::Engines,
    ]
    .into_iter()
    .filter_map(|section| Some((section, home_section(fonts, sizing, home, section, inner)?)))
    .collect();
    let gap = k(16.0);
    let height = |sections: &[(HomeSection, Block)]| {
        top.height + sections.iter().map(|(_, b)| gap + b.height).sum::<f32>()
    };
    for dropped in DROPPED_FIRST {
        if height(&sections) <= room {
            break;
        }
        sections.retain(|(section, _)| *section != dropped);
    }
    for (_, block) in sections {
        top.append(block, gap);
    }
    top
}

/// One section of the home page, `inner` wide: its label and rows. `None` when it has none.
fn home_section(
    fonts: &mut Fonts,
    sizing: Sizing,
    home: &HomeInfo,
    section: HomeSection,
    inner: f32,
) -> Option<Block> {
    let (k, style) = (|px| sizing.scaled(px), |style| sizing.text(style));
    let (name, rows) = match section {
        HomeSection::Pages => ("PAGES", home.pages.len()),
        HomeSection::Keys => ("KEYS", home.keys.len()),
        HomeSection::Recent => ("RECENTLY VISITED", home.recent.len()),
        HomeSection::Engines => ("ENGINES", home.engines.len()),
    };
    if rows == 0 {
        return None;
    }
    let mut block = Block::default();
    let label = fonts.line(name, style(TextStyle::XS.weight(600)));
    block.height = block.text(label, (0.0, 0.0), Tone::Dim);
    let text = style(TextStyle::SM);
    let strong = style(TextStyle::SM.weight(600));
    let row_gap = k(6.0);
    match section {
        HomeSection::Pages => {
            let column = k(112.0);
            let width = (inner - column).max(1.0);
            for page in &home.pages {
                let y = block.height + row_gap;
                let title = contained(&page.title, MAX_ENGINE_NAME);
                let title = fonts.fitted(&title, text, column - k(8.0));
                let row = block.link(title, (0.0, y), &page.url);
                let detail = contained(&page.detail, MAX_ENGINE_DETAIL);
                let detail = fonts.wrapped(&detail, text, width);
                block.height = y + row.max(block.text(detail, (column, y), Tone::Muted));
            }
        }
        HomeSection::Keys => {
            // Two columns where they fit, the first half of the keys down the left one.
            let columns = if inner >= k(400.0) { 2 } else { 1 };
            let gutter = k(20.0);
            let width = (inner - gutter * (columns - 1) as f32) / columns as f32;
            let keys_width = k(76.0);
            let rows = home.keys.len().div_ceil(columns);
            // Down each column in turn, so the text reads in order; a row is one line in both.
            let top = block.height;
            let mut bottom = top;
            for (index, key) in home.keys.iter().enumerate() {
                let (column, row) = (index / rows, index % rows);
                if row == 0 {
                    block.height = top;
                }
                let (x, y) = (column as f32 * (width + gutter), block.height + row_gap);
                let keys = contained(&key.keys, 64);
                let keys = fonts.fitted(&keys, strong, keys_width - k(8.0));
                let action = contained(&key.action, MAX_ENGINE_NAME);
                let action = fonts.fitted(&action, text, (width - keys_width).max(1.0));
                let height = block.text(keys, (x, y), Tone::Text);
                let height = height.max(block.text(action, (x + keys_width, y), Tone::Muted));
                block.height = y + height;
                bottom = bottom.max(block.height);
            }
            block.height = bottom;
        }
        HomeSection::Recent => {
            for visit in &home.recent {
                let y = block.height + row_gap;
                let address = contained(&readable_url(&visit.url), 1000);
                let title = contained(visit.title.trim(), MAX_ENGINE_NAME);
                let (name, rest) = match title.is_empty() {
                    true => (address, None),
                    false => (title, Some(address)),
                };
                let name = fonts.fitted(&name, text, inner * 0.6);
                let after = name.width + k(12.0);
                let row = block.link(name, (0.0, y), &visit.url);
                if let Some(rest) = rest.filter(|_| inner - after >= k(48.0)) {
                    let rest = fonts.fitted(&rest, text, inner - after);
                    block.text(rest, (after, y), Tone::Dim);
                }
                block.height = y + row;
            }
        }
        HomeSection::Engines => {
            let column = k(76.0);
            let width = (inner - column).max(1.0);
            for engine in &home.engines {
                let y = block.height + row_gap;
                let name = contained(&engine.name, MAX_ENGINE_NAME);
                let name = fonts.fitted(&name, strong, k(64.0));
                let tone = match engine.available {
                    true => Tone::Muted,
                    false => Tone::Error,
                };
                let detail = contained(&engine.detail, MAX_ENGINE_DETAIL);
                let detail = fonts.wrapped(&detail, text, width);
                let row = block.text(name, (0.0, y), Tone::Text);
                block.height = y + row.max(block.text(detail, (column, y), tone));
            }
        }
    }
    Some(block)
}

/// The label naming `tab`'s engine ([`TabSnapshot::engine_label`]), if it fits whole in
/// `width`: none when the tab names no engine. A cut engine name says little, so a label that
/// doesn't fit gives its room back to the text beside it.
pub(crate) fn engine_label(
    fonts: &mut Fonts,
    sizing: Sizing,
    tab: &TabSnapshot,
    width: f32,
) -> Option<Rc<ShapedText>> {
    let text = tab.engine_label()?;
    let shaped = fonts.line(&text, sizing.text(LABEL));
    (shaped.width <= width).then_some(shaped)
}

/// The pieces of the engine button's text, before it is placed.
pub(crate) struct ButtonText {
    name: Rc<ShapedText>,
    target: Option<Rc<ShapedText>>,
    /// The button's width: the pieces, the symbol and the padding.
    width: f32,
}

/// The engine button's text for `tab` ([`TabSnapshot::engine_label`], and while switching the
/// engine it switches to), if the button fits whole in `width`: none when the tab names no
/// engine.
pub(crate) fn engine_button_text(
    fonts: &mut Fonts,
    sizing: Sizing,
    tab: &TabSnapshot,
    width: f32,
) -> Option<ButtonText> {
    let text = tab.engine_label()?;
    let style = sizing.text(LABEL);
    let name = fonts.line(&text, style);
    let target = tab
        .switching_label()
        .map(|target| fonts.line(&format!("{target}\u{2026}"), style));
    let k = |px| sizing.scaled(px);
    let mut total = 2.0 * k(BUTTON_PAD) + name.width + k(BUTTON_GAP) + k(BUTTON_ICON);
    if let Some(target) = &target {
        total += k(BUTTON_GAP) + target.width;
    }
    (total.ceil() <= width).then_some(ButtonText {
        name,
        target,
        width: total,
    })
}

/// Where a line in the label's style starts so that its baseline is that of a line in `style`
/// starting at `top`.
pub(crate) fn label_top(fonts: &mut Fonts, sizing: Sizing, style: TextStyle, top: f32) -> f32 {
    top + fonts.baseline(style) - fonts.baseline(sizing.text(LABEL))
}

/// The page the chrome draws for the active tab, if it draws one.
pub(crate) fn internal_page(snapshot: &Snapshot) -> Option<InternalPage<'_>> {
    let tab = snapshot.active()?;
    match &tab.content {
        TabContent::Internal if is_home(&tab.url) => Some(InternalPage::Home(&snapshot.home)),
        TabContent::Internal => Some(InternalPage::Error {
            url: &tab.url,
            message: NO_SUCH_PAGE,
        }),
        TabContent::Error(message) => Some(InternalPage::Error {
            url: &tab.url,
            message,
        }),
        TabContent::Blank | TabContent::Engine => None,
    }
}

/// Marks in `damage` the surface `layout` puts `kind` on ([`Model::mark`]).
fn mark(damage: &mut Damage, layout: &Layout, kind: Kind) {
    match layout.surface_of(kind) {
        Some(CHROME) => damage.chrome = true,
        Some(TABS) => damage.tabs = true,
        Some(STATUS) => damage.status = true,
        Some(name) if LABEL_SURFACES.contains(&name) => {
            for (flag, label) in damage.labels.iter_mut().zip(LABEL_SURFACES) {
                *flag |= label == name;
            }
        }
        Some(PAGE) => damage.page = true,
        Some(_) => {}
        None if kind == Kind::TabBar => damage.tabs = true,
        None => {}
    }
}

/// The component `target` is part of.
fn owner(target: Target) -> Kind {
    match target {
        Target::Tab(_) | Target::CloseTab(_) | Target::NewTab => Kind::TabBar,
        Target::Back | Target::Forward | Target::ReloadOrStop | Target::Address => Kind::AddressBar,
    }
}

/// The letter of a Ctrl shortcut: the key's character, or for layouts without Latin letters
/// (Cyrillic, Greek, ...) the physical key's, so Ctrl+C copies on every layout.
/// `text` cut to at most `max` bytes at a character boundary.
fn cut(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(crate) fn shortcut_letter(event: &KeyEvent) -> Option<char> {
    if let Key::Character(text) = &event.key {
        let mut chars = text.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_alphabetic() {
                return Some(c.to_ascii_lowercase());
            }
        }
    }
    let code = event.code.w3c_code()?.strip_prefix("Key")?;
    code.chars().next().map(|c| c.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_from_the_configuration() {
        let mut colors = Colors::default();
        colors.set("bg", "#000000").unwrap();
        colors.set("selection", "#ff000080").unwrap();
        assert_eq!(colors.bg, Rgba::rgb(0x000000));
        assert_eq!(
            colors.selection,
            Rgba {
                r: 255,
                g: 0,
                b: 0,
                a: 0x80
            }
        );
        assert_eq!(
            colors.set("nope", "#123456"),
            Err(ColorError::Unknown("nope".into()))
        );
        assert!(matches!(
            colors.set("text", "white"),
            Err(ColorError::Malformed { .. })
        ));
        // A rejected value changes nothing.
        assert_eq!(colors.text, Colors::default().text);
        for name in Colors::NAMES {
            assert_eq!(colors.set(name, "#0a0a0b"), Ok(()), "{name}");
        }
    }
}
