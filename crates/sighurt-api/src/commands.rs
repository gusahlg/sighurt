//! Browser commands: everything the user can do, by name.
//!
//! Key bindings and chrome buttons name commands as strings such as `tab.new` or
//! `tab.select 3`: `<area>.<action>`, then an argument after whitespace. Users write these
//! names in their configuration, so they are a public vocabulary; keep them stable. A string
//! is parsed once, into a [`Command`], when the configuration is loaded or the chrome issues
//! it, so unknown names and bad arguments are reported then rather than ignored later.
//! Formatting a [`Command`] gives back its canonical string.
//!
//! A configuration's commands are parsed with a [`CommandSet`]: the built-in commands, the
//! `chrome.<action>` commands of the chrome the configuration selects, and the configuration's
//! own commands, which are bare kebab-case words such as `help` ([`Command::Custom`]): the
//! `[commands]` aliases of the file and the commands of the experience ([`Definition`]). An
//! alias takes no argument; a computed command takes one, the rest of the line
//! ([`CustomCommand`]). The core resolves a configuration's command into the built-in commands
//! it stands for when it runs; the browser itself defines none.
//!
//! [`DOCS`] says what each built-in command does, for help pages; a test holds it to
//! [`Command::NAMES`].

use std::fmt;
use std::num::{NonZeroU16, NonZeroUsize};
use std::str::FromStr;

use crate::input::{ButtonState, Key, KeyCode, KeyEvent, KeyLocation, Modifiers};
use crate::keymap::{Chord, ChordKey};

/// The most bytes `page.find` searches for. A longer argument is refused when the command is
/// parsed, never cut, and the core refuses a longer one made otherwise.
pub const MAX_FIND: usize = 1024;

/// A browser command. Tab numbers count from 1, in tab-strip order.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    /// `tab.new [address]`: open a tab and select it, on the home page, or on `address` as
    /// `page.open` takes it (trimmed, never empty).
    TabNew(Option<String>),
    /// `tab.duplicate`: open a tab right after the selected one, at its address, and select it.
    /// Its history is not copied.
    TabDuplicate,
    /// `tab.move left|right|<n>`: move the selected tab one place (wrapping around), or to
    /// position `n`.
    TabMove(TabMove),
    /// `tab.reopen`: open the tab closed last again, at the end, and select it.
    TabReopen,
    /// `tab.close [n]`: close tab `n`, or the selected tab.
    TabClose(Option<NonZeroUsize>),
    /// `tab.unload [n]`: close the pages of tab `n`, or of every tab but the selected one, and
    /// load them again when shown. Their history, titles and zoom stay.
    TabUnload(Option<NonZeroUsize>),
    /// `tab.next`: select the next tab, wrapping around.
    TabNext,
    /// `tab.previous`: select the previous tab, wrapping around.
    TabPrevious,
    /// `tab.select <n>`: select tab `n`.
    TabSelect(NonZeroUsize),
    /// `tab.last`: select the last tab.
    TabLast,
    /// `page.open <url>`: open a URL, or search for the text, in the selected tab. Holds the
    /// argument as given (trimmed, never empty); the core turns it into a URL.
    PageOpen(String),
    /// `page.open-in <engine> [address]`: open the address, or what the selected tab shows, in
    /// the engine named, whatever routing would choose. Whether the build has the engine is
    /// checked when the command runs.
    PageOpenIn {
        /// The engine's name: lower-case letters, digits and dashes, starting with a letter.
        engine: String,
        /// What to open, as `page.open` takes it (trimmed, never empty); `None` opens the
        /// selected tab's address again.
        address: Option<String>,
    },
    /// `page.switch-engine`: reopen the page shown in the next web engine, wrapping
    /// around. Which engines those are, and whether this page can move, is decided when
    /// the command runs.
    PageSwitchEngine,
    /// `page.reload`.
    PageReload,
    /// `page.reload hard`: reload the page and everything it loads from the network, past the
    /// engine's cache. An engine that can't bypass its cache reloads it normally and the user is
    /// told.
    PageReloadHard,
    /// `page.stop`: stop loading.
    PageStop,
    /// `page.back`.
    PageBack,
    /// `page.forward`.
    PageForward,
    /// `page.zoom-in`.
    PageZoomIn,
    /// `page.zoom-out`.
    PageZoomOut,
    /// `page.zoom-reset`: back to the configured zoom (100 % unless the configuration says
    /// otherwise).
    PageZoomReset,
    /// `page.send-key <key>`: press and release a named key in the page, while the page has
    /// the keyboard: `down`, `pageup`, `shift-space`, ...
    PageSendKey(SentKey),
    /// `page.copy`: copy what is selected in the page shown, as the engine's own copy does (the
    /// page's `copy` event included), in any mode.
    PageCopy,
    /// `page.paste`: paste the clipboard where the page's focus is, as the engine's own paste
    /// key does (pictures and copied files included, as the core's paste rule allows), in any
    /// mode.
    PagePaste,
    /// `page.scroll <direction> [amount]`: scroll the page shown, while the page has the
    /// keyboard: `up`, `down`, `left` or `right` by lines (1 when no amount is given), `half` a
    /// page or a `page`; or to its `top` or `bottom`.
    PageScroll(Scroll),
    /// `page.open-clipboard`: open the clipboard's text in the selected tab as `page.open`
    /// would (an address, or a search).
    PageOpenClipboard,
    /// `tab.open-clipboard`: open the clipboard's text in a new tab as `tab.new <text>` would.
    TabOpenClipboard,
    /// `location.focus [text]`: focus the address line with its address selected; with
    /// `text`, the line holds `text` instead, the caret at its end (`location.focus :` opens
    /// the command line). The text is kept as given (trimmed, never empty).
    LocationFocus(Option<String>),
    /// `input.mode <name>`: switch the key engine to the mode named, at once, in its place
    /// among the commands it runs with. The name is 1 to 32 lower-case letters, digits and
    /// dashes; whether a mode has it is checked when the configuration loads, and a name no
    /// mode has is a notice when the command runs. It moves no focus, and alone it never gives
    /// a page that came to the front by itself its typing back.
    InputMode(String),
    /// `page.find [text]`: find `text` in the page shown, from where it is, wrapping around;
    /// without text, open the chrome's find field. The text is kept as given (trimmed, never
    /// empty), at most [`MAX_FIND`] bytes. Upper case in it makes the search case-sensitive.
    PageFind(Option<String>),
    /// `page.find-next`: the next match of the search.
    PageFindNext,
    /// `page.find-previous`: the previous match of the search.
    PageFindPrevious,
    /// `page.find-stop`: end the search and clear its highlights.
    PageFindStop,
    /// `page.exit-fullscreen`: leave the element fullscreen of the page shown.
    PageExitFullscreen,
    /// `page.hint [follow|tab|copy|image]`: label what one can activate in the visible page; typing
    /// a label follows it (`follow`, the default: as a click would), opens its link in a new
    /// tab (`tab`), copies its link's address (`copy`) or, for a picture, copies the
    /// picture as a PNG (`image`).
    PageHint(HintAction),
    /// `history.clear`: forget every page visited.
    HistoryClear,
    /// `download.cancel`: stop every download in progress and remove what they wrote.
    DownloadCancel,
    /// `page.save`: save the document the page shown has committed, as the server gives it for
    /// its address now, as a download.
    PageSave,
    /// `browser.fullscreen`: put the window in fullscreen, or take it out.
    BrowserFullscreen,
    /// `browser.home`: open the home page in the selected tab.
    BrowserHome,
    /// `browser.quit`.
    BrowserQuit,
    /// `site.forget [host]`: forget that site's cookies and stored data. No argument forgets
    /// the page shown. The argument is a host, as given (trimmed); wildcards are not special
    /// here, and a host that is not one is reported when the command runs.
    SiteForget(Option<String>),
    /// `clipboard.copy <text>`: put the text on the clipboard. The argument is kept as given
    /// (trimmed, never empty); a configuration makes it from what it reads of the browser.
    ClipboardCopy(String),
    /// `file.choose <path>`: answer the file chooser the shown page has open with the file (or,
    /// for a page that asked for a folder, the folder) at `path`: `~` and `~/...` are the home
    /// directory, anything else must be absolute. The whole argument is one path, kept as given
    /// (trimmed, never empty). With no chooser open it is a notice.
    FileChoose(String),
    /// `tab.pick`: ask which tab to select, the tabs as the prompt's choices; typing filters
    /// them by title or address.
    TabPick,
    /// `prompt.accept`: accept the open prompt's selected choice, with its input's text
    /// (`crate::prompt`).
    PromptAccept,
    /// `prompt.cancel`: give the open prompt its Escape answer.
    PromptCancel,
    /// `prompt.next`: select the open prompt's next choice, wrapping around.
    PromptNext,
    /// `prompt.previous`: select the open prompt's previous choice, wrapping around.
    PromptPrevious,
    /// `chrome.<action>`: one of the chrome's own commands, such as `chrome.toggle-tabs`. Holds
    /// the action. Each chrome has its own ([`CommandSet`]); they take no argument.
    Chrome(String),
    /// `<name> [argument]`: a command of the configuration's own (a `[commands]` alias, or a
    /// command of the experience, [`Definition`]), a bare word of 1 to 32 lower-case letters,
    /// digits and dashes with no dot, such as `help`, and its argument: the rest of the line,
    /// its edges trimmed and its inside kept, never empty (`None` when there is none). Only a
    /// [`CommandSet`] that knows the names makes one ([`CommandSet::with_custom`],
    /// [`CommandSet::with_custom_commands`]), and only a computed command takes an argument;
    /// parsing a string alone ([`FromStr`]) calls a bare word unknown, as it always did. The
    /// core runs the built-in commands it stands for, in order, when it gets to it.
    Custom(String, Option<String>),
}

impl Command {
    /// Every command name. The chrome's commands, `chrome.<action>`, depend on the chrome.
    pub const NAMES: [&'static str; 48] = [
        "tab.new",
        "tab.duplicate",
        "tab.move",
        "tab.reopen",
        "tab.close",
        "tab.unload",
        "tab.next",
        "tab.previous",
        "tab.select",
        "tab.last",
        "tab.open-clipboard",
        "page.open",
        "page.open-in",
        "page.switch-engine",
        "page.reload",
        "page.stop",
        "page.back",
        "page.forward",
        "page.zoom-in",
        "page.zoom-out",
        "page.zoom-reset",
        "page.send-key",
        "page.copy",
        "page.paste",
        "page.scroll",
        "page.open-clipboard",
        "page.find",
        "page.find-next",
        "page.find-previous",
        "page.find-stop",
        "page.exit-fullscreen",
        "page.hint",
        "location.focus",
        "input.mode",
        "history.clear",
        "download.cancel",
        "page.save",
        "browser.home",
        "browser.fullscreen",
        "browser.quit",
        "site.forget",
        "clipboard.copy",
        "file.choose",
        "tab.pick",
        "prompt.accept",
        "prompt.cancel",
        "prompt.next",
        "prompt.previous",
    ];

    /// The command's name, without its argument; `chrome` for every `chrome.<action>` and
    /// `custom` for every command of `[commands]` ([`Self::Custom`]).
    pub fn name(&self) -> &'static str {
        match self {
            Self::TabNew(_) => "tab.new",
            Self::TabDuplicate => "tab.duplicate",
            Self::TabMove(_) => "tab.move",
            Self::TabReopen => "tab.reopen",
            Self::TabClose(_) => "tab.close",
            Self::TabUnload(_) => "tab.unload",
            Self::TabNext => "tab.next",
            Self::TabPrevious => "tab.previous",
            Self::TabSelect(_) => "tab.select",
            Self::TabLast => "tab.last",
            Self::TabOpenClipboard => "tab.open-clipboard",
            Self::PageOpen(_) => "page.open",
            Self::PageOpenIn { .. } => "page.open-in",
            Self::PageSwitchEngine => "page.switch-engine",
            Self::PageReload | Self::PageReloadHard => "page.reload",
            Self::PageStop => "page.stop",
            Self::PageBack => "page.back",
            Self::PageForward => "page.forward",
            Self::PageZoomIn => "page.zoom-in",
            Self::PageZoomOut => "page.zoom-out",
            Self::PageZoomReset => "page.zoom-reset",
            Self::PageSendKey(_) => "page.send-key",
            Self::PageCopy => "page.copy",
            Self::PagePaste => "page.paste",
            Self::PageScroll(_) => "page.scroll",
            Self::PageOpenClipboard => "page.open-clipboard",
            Self::PageFind(_) => "page.find",
            Self::PageFindNext => "page.find-next",
            Self::PageFindPrevious => "page.find-previous",
            Self::PageFindStop => "page.find-stop",
            Self::PageExitFullscreen => "page.exit-fullscreen",
            Self::PageHint(_) => "page.hint",
            Self::LocationFocus(_) => "location.focus",
            Self::InputMode(_) => "input.mode",
            Self::HistoryClear => "history.clear",
            Self::DownloadCancel => "download.cancel",
            Self::PageSave => "page.save",
            Self::BrowserHome => "browser.home",
            Self::BrowserFullscreen => "browser.fullscreen",
            Self::BrowserQuit => "browser.quit",
            Self::SiteForget(_) => "site.forget",
            Self::ClipboardCopy(_) => "clipboard.copy",
            Self::FileChoose(_) => "file.choose",
            Self::TabPick => "tab.pick",
            Self::PromptAccept => "prompt.accept",
            Self::PromptCancel => "prompt.cancel",
            Self::PromptNext => "prompt.next",
            Self::PromptPrevious => "prompt.previous",
            Self::Chrome(_) => "chrome",
            Self::Custom(..) => "custom",
        }
    }
}

/// The areas of the built-in commands (`tab.new` is in `tab`). None of them is a name of
/// `[commands]`, so `chrome` alone stays the unknown command it always was.
pub const AREAS: [&str; 12] = [
    "tab",
    "page",
    "location",
    "input",
    "history",
    "download",
    "browser",
    "site",
    "clipboard",
    "file",
    "prompt",
    "chrome",
];

/// Whether `name` can name a command of `[commands]`: 1 to 32 lower-case ASCII letters, digits
/// and dashes in kebab-case, no dot, and not one of [`AREAS`].
pub fn is_custom_name(name: &str) -> bool {
    is_action(name) && !AREAS.contains(&name)
}

/// What one built-in command does, for a help page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandDoc {
    /// Its name, as in [`Command::NAMES`].
    pub name: &'static str,
    /// Its argument as the command line writes it: `<url>` when it needs one, `[n]` when it
    /// may take one, empty when it takes none.
    pub argument: &'static str,
    /// What it does, in one line.
    pub description: &'static str,
}

const fn doc(name: &'static str, argument: &'static str, description: &'static str) -> CommandDoc {
    CommandDoc {
        name,
        argument,
        description,
    }
}

/// Every built-in command, in [`Command::NAMES`] order, with what it does.
pub const DOCS: [CommandDoc; 48] = [
    doc(
        "tab.new",
        "[address]",
        "Open a tab on the home page, or on the address",
    ),
    doc(
        "tab.duplicate",
        "",
        "Open the selected tab's address again in a tab after it",
    ),
    doc(
        "tab.move",
        "<left|right|n>",
        "Move the selected tab one place, or to position n",
    ),
    doc("tab.reopen", "", "Open the tab closed last again"),
    doc("tab.close", "[n]", "Close tab n, or the selected tab"),
    doc(
        "tab.unload",
        "[n]",
        "Unload tab n, or every tab but the selected one: its page closes and loads again when shown",
    ),
    doc("tab.next", "", "Select the next tab"),
    doc("tab.previous", "", "Select the previous tab"),
    doc("tab.select", "<n>", "Select tab n (tabs count from 1)"),
    doc("tab.last", "", "Select the last tab"),
    doc(
        "tab.open-clipboard",
        "",
        "Open the clipboard's text (an address, or a search) in a new tab",
    ),
    doc(
        "page.open",
        "<address>",
        "Open an address, or search for the text, in this tab",
    ),
    doc(
        "page.open-in",
        "<engine> [address]",
        "Open the address, or this page, in the engine named",
    ),
    doc(
        "page.switch-engine",
        "",
        "Open this page again in the next web engine",
    ),
    doc(
        "page.reload",
        "[hard]",
        "Reload the page (hard: past the engine's cache)",
    ),
    doc("page.stop", "", "Stop loading"),
    doc("page.back", "", "Go back"),
    doc("page.forward", "", "Go forward"),
    doc("page.zoom-in", "", "Zoom in"),
    doc("page.zoom-out", "", "Zoom out"),
    doc("page.zoom-reset", "", "Back to the configured zoom"),
    doc(
        "page.send-key",
        "<key>",
        "Press a named key in the page: down, pageup, shift-space, ...",
    ),
    doc("page.copy", "", "Copy what is selected in the page"),
    doc(
        "page.paste",
        "",
        "Paste the clipboard (text, a picture or copied files) into the page",
    ),
    doc(
        "page.scroll",
        "<up|down|left|right [n|half|page]|top|bottom>",
        "Scroll the page by n lines (1), half a page or a page, or to its top or bottom",
    ),
    doc(
        "page.open-clipboard",
        "",
        "Open the clipboard's text (an address, or a search) in this tab",
    ),
    doc(
        "page.find",
        "[text]",
        "Find the text in the page, or open the find field",
    ),
    doc("page.find-next", "", "The next match"),
    doc("page.find-previous", "", "The previous match"),
    doc("page.find-stop", "", "End the search"),
    doc(
        "page.exit-fullscreen",
        "",
        "Leave the fullscreen of an element of the page",
    ),
    doc(
        "page.hint",
        "[follow|tab|copy|image]",
        "Label what you can click in the page; type a label to follow it, open it in a tab, copy its address, or copy a picture",
    ),
    doc(
        "location.focus",
        "[text]",
        "Focus the address line, or put the text in it (: opens the command line)",
    ),
    doc(
        "input.mode",
        "<name>",
        "Switch the keys to the mode named (normal, insert, ...)",
    ),
    doc("history.clear", "", "Forget every page visited"),
    doc(
        "download.cancel",
        "",
        "Stop every download in progress and remove what it wrote",
    ),
    doc("page.save", "", "Save the page shown into the download folder"),
    doc("browser.home", "", "Open the home page in this tab"),
    doc(
        "browser.fullscreen",
        "",
        "Put the window in fullscreen, or take it out",
    ),
    doc("browser.quit", "", "Quit sig"),
    doc(
        "site.forget",
        "[host]",
        "Forget a site's cookies and stored data, or this page's",
    ),
    doc("clipboard.copy", "<text>", "Put the text on the clipboard"),
    doc(
        "file.choose",
        "<path>",
        "Give the page's file chooser the file at the path (~ is home)",
    ),
    doc(
        "tab.pick",
        "",
        "Choose a tab from a list; typing filters it by title or address",
    ),
    doc(
        "prompt.accept",
        "",
        "Accept the open question's selected answer",
    ),
    doc("prompt.cancel", "", "Dismiss the open question"),
    doc("prompt.next", "", "Select the open question's next answer"),
    doc(
        "prompt.previous",
        "",
        "Select the open question's previous answer",
    ),
];

impl FromStr for Command {
    type Err = CommandError;

    /// Parses `"name"` or `"name argument"`. Surrounding whitespace is ignored, as is the
    /// whitespace between name and argument; whitespace inside the argument is kept.
    fn from_str(text: &str) -> Result<Self, CommandError> {
        let text = text.trim();
        let (name, argument) = match text.split_once(char::is_whitespace) {
            Some((name, argument)) => (name, argument.trim()),
            None => (text, ""),
        };
        let tab_number = || {
            argument
                .parse()
                .map_err(|_| CommandError::InvalidTabNumber(argument.to_owned()))
        };
        let required = |command: &'static str| match argument {
            "" => Err(CommandError::MissingArgument(command)),
            argument => Ok(argument),
        };
        if let Some(action) = name.strip_prefix("chrome.") {
            return match is_action(action) && argument.is_empty() {
                true => Ok(Self::Chrome(action.to_owned())),
                false => Err(CommandError::InvalidChromeAction(text.to_owned())),
            };
        }
        let command = match name {
            "" => return Err(CommandError::Empty),
            "tab.close" if argument.is_empty() => return Ok(Self::TabClose(None)),
            "tab.close" => return Ok(Self::TabClose(Some(tab_number()?))),
            "tab.unload" if argument.is_empty() => return Ok(Self::TabUnload(None)),
            "tab.unload" => return Ok(Self::TabUnload(Some(tab_number()?))),
            "site.forget" if argument.is_empty() => return Ok(Self::SiteForget(None)),
            "site.forget" => return Ok(Self::SiteForget(Some(argument.to_owned()))),
            "tab.new" if argument.is_empty() => return Ok(Self::TabNew(None)),
            "tab.new" => return Ok(Self::TabNew(Some(argument.to_owned()))),
            "location.focus" if argument.is_empty() => return Ok(Self::LocationFocus(None)),
            "location.focus" => return Ok(Self::LocationFocus(Some(argument.to_owned()))),
            "tab.move" => {
                return match required("tab.move")? {
                    "left" => Ok(Self::TabMove(TabMove::Left)),
                    "right" => Ok(Self::TabMove(TabMove::Right)),
                    n => n
                        .parse()
                        .map(|n| Self::TabMove(TabMove::To(n)))
                        .map_err(|_| CommandError::InvalidTabMove(n.to_owned())),
                };
            }
            "input.mode" => {
                let name = required("input.mode")?;
                return match is_mode_name(name) {
                    true => Ok(Self::InputMode(name.to_owned())),
                    false => Err(CommandError::InvalidMode(name.to_owned())),
                };
            }
            "page.find" if argument.is_empty() => return Ok(Self::PageFind(None)),
            "page.find" if argument.len() > MAX_FIND => {
                return Err(CommandError::TooLong {
                    command: "page.find",
                    max: MAX_FIND,
                })
            }
            "page.find" => return Ok(Self::PageFind(Some(argument.to_owned()))),
            "tab.select" => {
                required("tab.select")?;
                return Ok(Self::TabSelect(tab_number()?));
            }
            "page.open" => return Ok(Self::PageOpen(required("page.open")?.to_owned())),
            "clipboard.copy" => {
                return Ok(Self::ClipboardCopy(required("clipboard.copy")?.to_owned()))
            }
            "file.choose" => return Ok(Self::FileChoose(required("file.choose")?.to_owned())),
            "page.open-in" => {
                let argument = required("page.open-in")?;
                let (engine, address) = match argument.split_once(char::is_whitespace) {
                    Some((engine, address)) => (engine, Some(address.trim().to_owned())),
                    None => (argument, None),
                };
                return match is_engine_name(engine) {
                    true => Ok(Self::PageOpenIn {
                        engine: engine.to_owned(),
                        address,
                    }),
                    false => Err(CommandError::InvalidEngine(engine.to_owned())),
                };
            }
            "page.send-key" => {
                let key = required("page.send-key")?.parse();
                return key.map(Self::PageSendKey).map_err(CommandError::InvalidKey);
            }
            "page.scroll" => {
                let scroll = required("page.scroll")?.parse();
                return scroll
                    .map(Self::PageScroll)
                    .map_err(CommandError::InvalidScroll);
            }
            "page.reload" if argument == "hard" => return Ok(Self::PageReloadHard),
            "page.reload" if !argument.is_empty() => {
                return Err(CommandError::InvalidReload(argument.to_owned()))
            }
            "tab.duplicate" => Self::TabDuplicate,
            "tab.reopen" => Self::TabReopen,
            "tab.next" => Self::TabNext,
            "tab.previous" => Self::TabPrevious,
            "tab.last" => Self::TabLast,
            "tab.open-clipboard" => Self::TabOpenClipboard,
            "page.copy" => Self::PageCopy,
            "page.paste" => Self::PagePaste,
            "page.open-clipboard" => Self::PageOpenClipboard,
            "page.reload" => Self::PageReload,
            "page.stop" => Self::PageStop,
            "page.back" => Self::PageBack,
            "page.forward" => Self::PageForward,
            "page.zoom-in" => Self::PageZoomIn,
            "page.zoom-out" => Self::PageZoomOut,
            "page.zoom-reset" => Self::PageZoomReset,
            "page.switch-engine" => Self::PageSwitchEngine,
            "page.find-next" => Self::PageFindNext,
            "page.find-previous" => Self::PageFindPrevious,
            "page.find-stop" => Self::PageFindStop,
            "page.exit-fullscreen" => Self::PageExitFullscreen,
            "page.hint" => {
                return match argument {
                    "" | "follow" => Ok(Self::PageHint(HintAction::Follow)),
                    "tab" => Ok(Self::PageHint(HintAction::Tab)),
                    "copy" => Ok(Self::PageHint(HintAction::Copy)),
                    "image" => Ok(Self::PageHint(HintAction::Image)),
                    other => Err(CommandError::InvalidHintAction(other.to_owned())),
                };
            }
            "history.clear" => Self::HistoryClear,
            "download.cancel" => Self::DownloadCancel,
            "page.save" => Self::PageSave,
            "browser.home" => Self::BrowserHome,
            "browser.fullscreen" => Self::BrowserFullscreen,
            "browser.quit" => Self::BrowserQuit,
            "tab.pick" => Self::TabPick,
            "prompt.accept" => Self::PromptAccept,
            "prompt.cancel" => Self::PromptCancel,
            "prompt.next" => Self::PromptNext,
            "prompt.previous" => Self::PromptPrevious,
            unknown => return Err(CommandError::Unknown(unknown.to_owned())),
        };
        // The rest take no argument.
        match argument {
            "" => Ok(command),
            _ => Err(CommandError::UnexpectedArgument(command.name())),
        }
    }
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Custom(name, argument) = self {
            f.write_str(name)?;
            return match argument {
                Some(argument) => write!(f, " {argument}"),
                None => Ok(()),
            };
        }
        f.write_str(self.name())?;
        match self {
            Self::TabClose(Some(n)) | Self::TabUnload(Some(n)) | Self::TabSelect(n) => {
                write!(f, " {n}")
            }
            Self::PageOpen(input)
            | Self::ClipboardCopy(input)
            | Self::FileChoose(input)
            | Self::PageFind(Some(input))
            | Self::TabNew(Some(input))
            | Self::LocationFocus(Some(input))
            | Self::InputMode(input) => write!(f, " {input}"),
            Self::TabMove(to) => write!(f, " {to}"),
            Self::PageOpenIn { engine, address } => match address {
                Some(address) => write!(f, " {engine} {address}"),
                None => write!(f, " {engine}"),
            },
            Self::PageSendKey(key) => write!(f, " {key}"),
            Self::PageHint(HintAction::Follow) => Ok(()),
            Self::PageHint(action) => write!(f, " {action}"),
            Self::PageScroll(scroll) => write!(f, " {scroll}"),
            Self::PageReloadHard => f.write_str(" hard"),
            Self::SiteForget(Some(host)) => write!(f, " {host}"),
            Self::Chrome(action) => write!(f, ".{action}"),
            _ => Ok(()),
        }
    }
}

/// What `page.hint` does with the target the user picks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HintAction {
    /// `follow`: activate it as a click would: a link is followed, a button pressed, a
    /// checkbox toggled; a text field is focused.
    #[default]
    Follow,
    /// `tab`: open a link's address in a new tab. Only links are labelled.
    Tab,
    /// `copy`: put a link's address on the clipboard. Only links are labelled.
    Copy,
    /// `image`: put a picture on the clipboard as a PNG. Only pictures (`<img>` with an
    /// `http:`, `https:` or `data:` source) are labelled.
    Image,
}

impl fmt::Display for HintAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Follow => "follow",
            Self::Tab => "tab",
            Self::Copy => "copy",
            Self::Image => "image",
        })
    }
}

/// Where `tab.move` moves the selected tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabMove {
    /// `left`: one place towards the start; the first tab goes to the end.
    Left,
    /// `right`: one place towards the end; the last tab goes to the start.
    Right,
    /// `<n>`: to position `n`, counting from 1; past the end is the end.
    To(NonZeroUsize),
}

impl fmt::Display for TabMove {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Left => f.write_str("left"),
            Self::Right => f.write_str("right"),
            Self::To(n) => write!(f, "{n}"),
        }
    }
}

/// Why a string is not a command.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CommandError {
    /// The string was empty or only whitespace.
    Empty,
    /// No command has this name.
    Unknown(String),
    /// The command needs an argument and got none.
    MissingArgument(&'static str),
    /// The command takes no argument but got one.
    UnexpectedArgument(&'static str),
    /// The argument should be a tab number (1 or more) but isn't.
    InvalidTabNumber(String),
    /// `tab.move`'s argument is not `left`, `right` or a tab number.
    InvalidTabMove(String),
    /// The argument is longer than the command takes (`page.find`: [`MAX_FIND`] bytes).
    TooLong {
        /// The command.
        command: &'static str,
        /// The most bytes it takes.
        max: usize,
    },
    /// `page.send-key`'s argument is not a key it can press; says why.
    InvalidKey(String),
    /// `page.open-in`'s engine is not an engine's name.
    InvalidEngine(String),
    /// `page.scroll`'s argument is not a direction and amount; says why.
    InvalidScroll(String),
    /// `page.reload`'s argument is not `hard`.
    InvalidReload(String),
    /// `input.mode`'s argument is not a mode's name.
    InvalidMode(String),
    /// `page.hint`'s argument is not `follow`, `tab`, `copy` or `image`.
    InvalidHintAction(String),
    /// A `chrome.<action>` command whose action isn't 1 to 32 lower-case letters, digits and
    /// dashes, or that has an argument: chrome commands take none.
    InvalidChromeAction(String),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty command"),
            Self::Unknown(name) => write!(f, "unknown command {name:?}"),
            Self::MissingArgument(name) => write!(f, "{name} needs an argument"),
            Self::UnexpectedArgument(name) => write!(f, "{name} takes no argument"),
            Self::InvalidTabNumber(argument) => {
                write!(f, "{argument:?} is not a tab number (tabs count from 1)")
            }
            Self::InvalidHintAction(argument) => {
                write!(
                    f,
                    "page.hint takes follow, tab, copy or image, not {argument:?}"
                )
            }
            Self::InvalidTabMove(argument) => write!(
                f,
                "tab.move takes left, right or a tab number (from 1), not {argument:?}"
            ),
            Self::TooLong { command, max } => {
                write!(f, "{command} takes at most {max} bytes of text")
            }
            Self::InvalidKey(why) | Self::InvalidScroll(why) => f.write_str(why),
            Self::InvalidReload(argument) => {
                write!(f, "page.reload takes nothing or hard, not {argument:?}")
            }
            Self::InvalidEngine(name) => write!(
                f,
                "{name:?} is not an engine's name (lower-case letters, digits and dashes, \
                 starting with a letter)"
            ),
            Self::InvalidMode(name) => write!(
                f,
                "{name:?} is not a mode's name (1 to 32 lower-case letters, digits and dashes)"
            ),
            Self::InvalidChromeAction(text) => write!(
                f,
                "{text:?} is not a chrome command (chrome.<action>, in lower-case letters, \
                 digits and dashes, with no argument)"
            ),
        }
    }
}

impl std::error::Error for CommandError {}

/// Whether `action` can name a chrome's command: kebab-case ASCII, 1 to 32 characters.
fn is_action(action: &str) -> bool {
    let words = |word: &str| {
        !word.is_empty()
            && word
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    action.len() <= 32 && action.split('-').all(words)
}

/// Whether `name` can name a key mode: 1 to 32 lower-case ASCII letters, digits and dashes.
pub fn is_mode_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Whether `name` can name an engine: lower-case ASCII letters, digits and dashes, starting
/// with a letter, as in the configuration.
fn is_engine_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The key `page.send-key` presses: a named key, such as `down`, `pageup`, `enter` or `f5`, or
/// `space`, with the modifiers held (`shift-space`). It is written as a keystroke of the
/// configuration (`sighurt_api::keymap::Chord`), but never a character, whose meaning depends
/// on the layout, and never a physical key (`code:`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SentKey {
    /// The modifiers it is pressed with.
    pub modifiers: Modifiers,
    /// What it means: a W3C key name ("ArrowDown", "PageUp", "F5"), or " " for space.
    pub key: Key,
    /// The physical key that means it: the one whose W3C code is the key's name, or Space.
    pub code: KeyCode,
}

/// The space bar's evdev code (`KEY_SPACE`).
const SPACE: KeyCode = KeyCode(57);

impl SentKey {
    /// The key going down or up, as the keyboard would report it. Only the press of space
    /// types something (" "), unless Control or Super is held.
    pub fn event(&self, state: ButtonState) -> KeyEvent {
        let m = self.modifiers;
        let types = state == ButtonState::Pressed && self.code == SPACE && !(m.control || m.logo);
        KeyEvent {
            code: self.code,
            key: self.key.clone(),
            state,
            repeat: false,
            modifiers: m,
            consumed: Modifiers::default(),
            text: types.then(|| " ".to_owned()),
        }
    }
}

/// Whether the key at `code` is a named key: not one that types a character on common layouts
/// (the main block's letters, digits and punctuation, Space, the ISO and JIS extra keys), and
/// not one of a pair (Shift, Control, Alt, Super) or of the keypad.
fn is_named(code: KeyCode) -> bool {
    let prints = matches!(code.0, 2..=13 | 16..=27 | 30..=41 | 43..=53 | 57 | 86 | 89 | 124);
    code.location() == KeyLocation::Standard && !prints
}

impl FromStr for SentKey {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let chord: Chord = text.parse().map_err(|e| format!("{text:?}: {e}"))?;
        let (key, code) = match chord.key {
            ChordKey::Character(c) if c == " " => (Key::Character(c), SPACE),
            ChordKey::Named(name) => {
                let code = (0..=255)
                    .map(KeyCode)
                    .find(|&code| code.w3c_code() == Some(name.as_str()) && is_named(code));
                let Some(code) = code else {
                    return Err(format!(
                        "page.send-key can't press {name:?}: it presses named keys such as \
                         down, pageup, enter, escape or f5"
                    ));
                };
                (Key::Named(name), code)
            }
            ChordKey::Character(_) => {
                return Err(format!(
                    "page.send-key presses named keys such as down or pageup, not {text:?}: \
                     to type text, type it"
                ))
            }
            ChordKey::Code(_) => {
                return Err(format!(
                    "page.send-key names a key such as down or pageup, not a key code \
                     ({text:?})"
                ))
            }
        };
        let modifiers = chord.mods.modifiers();
        Ok(Self {
            modifiers,
            key,
            code,
        })
    }
}

impl fmt::Display for SentKey {
    /// As a keystroke: `shift-space`, `ctrl-ArrowDown`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.modifiers;
        let names = [
            (m.control, "ctrl-"),
            (m.alt, "alt-"),
            (m.shift, "shift-"),
            (m.logo, "super-"),
            (m.alt_graph, "altgr-"),
        ];
        for (_, name) in names.iter().filter(|(held, _)| *held) {
            f.write_str(name)?;
        }
        match &self.key {
            Key::Named(name) => f.write_str(name),
            _ => f.write_str("space"),
        }
    }
}

/// Where `page.scroll` scrolls the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scroll {
    /// `up`, `down`, `left` or `right`, by `amount`.
    By {
        /// Which way.
        direction: ScrollDirection,
        /// How far.
        amount: ScrollAmount,
    },
    /// `top`: to the start of the page.
    Top,
    /// `bottom`: to its end.
    Bottom,
}

/// A way `page.scroll` scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollDirection {
    /// `up`.
    Up,
    /// `down`.
    Down,
    /// `left`.
    Left,
    /// `right`.
    Right,
}

/// How far `page.scroll` scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollAmount {
    /// `<n>` lines, 1 to [`MAX_SCROLL_LINES`]: a third of a wheel notch each in a page shown as
    /// pixels, a row in a page shown as text.
    Lines(NonZeroU16),
    /// `half`: half the page area's height (or width, scrolling sideways).
    Half,
    /// `page`: the page area's height (or width).
    Page,
}

/// The most lines one `page.scroll` scrolls.
pub const MAX_SCROLL_LINES: u16 = 1000;

impl FromStr for Scroll {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let mut words = text.split_whitespace();
        let (direction, amount) = (words.next().unwrap_or(""), words.next());
        let direction = match direction {
            "top" | "bottom" if amount.is_some() => {
                return Err(format!("page.scroll {direction} takes no amount"))
            }
            "top" => return Ok(Self::Top),
            "bottom" => return Ok(Self::Bottom),
            "up" => ScrollDirection::Up,
            "down" => ScrollDirection::Down,
            "left" => ScrollDirection::Left,
            "right" => ScrollDirection::Right,
            other => {
                return Err(format!(
                    "page.scroll scrolls up, down, left, right, top or bottom, not {other:?}"
                ))
            }
        };
        if words.next().is_some() {
            return Err(format!(
                "page.scroll takes a direction and an amount, not {text:?}"
            ));
        }
        let amount = match amount {
            None => ScrollAmount::Lines(NonZeroU16::MIN),
            Some("half") => ScrollAmount::Half,
            Some("page") => ScrollAmount::Page,
            Some(n) => match n.parse::<NonZeroU16>() {
                Ok(n) if n.get() <= MAX_SCROLL_LINES => ScrollAmount::Lines(n),
                _ => {
                    return Err(format!(
                        "page.scroll scrolls 1 to {MAX_SCROLL_LINES} lines, half or page, not \
                         {n:?}"
                    ))
                }
            },
        };
        Ok(Self::By { direction, amount })
    }
}

impl fmt::Display for Scroll {
    /// `down`, `down 3`, `left half`, `top`: one line is written without its amount.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (direction, amount) = match self {
            Self::Top => return f.write_str("top"),
            Self::Bottom => return f.write_str("bottom"),
            Self::By { direction, amount } => (direction, amount),
        };
        f.write_str(match direction {
            ScrollDirection::Up => "up",
            ScrollDirection::Down => "down",
            ScrollDirection::Left => "left",
            ScrollDirection::Right => "right",
        })?;
        match amount {
            ScrollAmount::Lines(n) if n.get() == 1 => Ok(()),
            ScrollAmount::Lines(n) => write!(f, " {n}"),
            ScrollAmount::Half => f.write_str(" half"),
            ScrollAmount::Page => f.write_str(" page"),
        }
    }
}

/// The commands a configuration may bind: every built-in command, the `chrome.<action>`
/// commands of the chrome the configuration selects, and the configuration's own
/// (`[commands]`, [`Command::Custom`]).
#[derive(Clone, Copy, Debug)]
pub struct CommandSet<'a> {
    /// The chrome's name, for messages.
    chrome: &'a str,
    /// The chrome's actions; `None` leaves them unchecked.
    actions: Option<&'a [&'static str]>,
    /// The configuration's own commands; `None` takes any name of their form, with or without
    /// an argument, unchecked.
    custom: Option<Customs<'a>>,
}

/// The configuration's own commands a [`CommandSet`] knows.
#[derive(Clone, Copy, Debug)]
enum Customs<'a> {
    /// Names, each taking no argument (`[commands]` aliases, as they always were).
    Names(&'a [String]),
    /// Names, each saying whether it takes an argument.
    Described(&'a [CustomCommand]),
}

/// A command of the configuration's own as a parser knows it: its name, and whether it takes
/// an argument (a computed command of the experience does; an alias does not).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CustomCommand {
    /// Its name.
    pub name: String,
    /// Whether it takes an argument.
    pub argument: bool,
}

/// The most commands an experience defines ([`Definition`]), as `[commands]` may.
pub const MAX_DEFINED: usize = 64;
/// The most built-in commands a [`Definition::Alias`] runs, as a `[commands]` alias.
pub const MAX_ALIAS_STEPS: usize = 8;
/// The most built-in commands a [`Definition::Computed`] may return.
pub const MAX_COMPUTED: usize = 64;

/// The function of a [`Definition::Computed`]: the built-in commands to run for the argument
/// (empty when none was given), from what the browser shows when the command runs.
pub type CommandFn = dyn Fn(&str, &dyn crate::keymap::Browser) -> Vec<Command> + Send + Sync;

/// What a command of the configuration's own runs.
#[derive(Clone)]
pub enum Definition {
    /// These built-in commands, in order (1 to [`MAX_ALIAS_STEPS`]): what a `[commands]` alias
    /// writes. It takes no argument.
    Alias(Vec<Command>),
    /// Built-in commands computed when the command runs, from its argument and what the
    /// browser shows then: a question the browser asks, answered with data. Described as
    /// `describe` on the help page. It does no I/O; a panic in it is a notice.
    Computed {
        /// What it does, for the help page.
        describe: String,
        /// The function.
        run: std::sync::Arc<CommandFn>,
    },
}

impl Definition {
    /// A computed command described as `describe`.
    pub fn computed(
        describe: impl Into<String>,
        run: impl Fn(&str, &dyn crate::keymap::Browser) -> Vec<Command> + Send + Sync + 'static,
    ) -> Self {
        Self::Computed {
            describe: describe.into(),
            run: std::sync::Arc::new(run),
        }
    }

    /// Whether it takes an argument.
    pub fn takes_argument(&self) -> bool {
        matches!(self, Self::Computed { .. })
    }

    /// What it runs, for the help page: the commands as written, or the description.
    pub fn describe(&self) -> String {
        match self {
            Self::Alias(commands) => {
                let texts: Vec<String> = commands.iter().map(ToString::to_string).collect();
                texts.join(" ; ")
            }
            Self::Computed { describe, .. } => describe.clone(),
        }
    }
}

impl fmt::Debug for Definition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Alias(commands) => f.debug_tuple("Alias").field(commands).finish(),
            Self::Computed { describe, .. } => write!(f, "Computed({describe:?})"),
        }
    }
}

/// Equal when they run the same commands, or are the same function with the same description.
impl PartialEq for Definition {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Alias(a), Self::Alias(b)) => a == b,
            (
                Self::Computed { describe, run },
                Self::Computed {
                    describe: other_describe,
                    run: other_run,
                },
            ) => describe == other_describe && std::sync::Arc::ptr_eq(run, other_run),
            _ => false,
        }
    }
}

impl Eq for Definition {}

impl<'a> CommandSet<'a> {
    /// Every command, with no chrome and no `[commands]` to check against: for reading a table
    /// again that a check with the configuration's set accepted, and for tables built into
    /// `sig` whose commands are checked when the configuration loads.
    pub const ANY: CommandSet<'static> = CommandSet {
        chrome: "",
        actions: None,
        custom: None,
    };

    /// The built-in commands and the chrome `chrome`'s `actions`, and no command of
    /// `[commands]` until [`Self::with_custom`] names them.
    pub fn new(chrome: &'a str, actions: &'a [&'static str]) -> Self {
        Self {
            chrome,
            actions: Some(actions),
            custom: Some(Customs::Names(&[])),
        }
    }

    /// This set, with the configuration's own commands named `names`, none taking an argument
    /// (`[commands]` aliases): a bare word among them is a [`Command::Custom`]; any other stays
    /// an unknown command.
    pub fn with_custom(self, names: &'a [String]) -> Self {
        Self {
            custom: Some(Customs::Names(names)),
            ..self
        }
    }

    /// This set, with the configuration's own commands `commands`, each saying whether it
    /// takes an argument: a word among them is a [`Command::Custom`], with the rest of the text
    /// as its argument where it takes one; any other stays an unknown command.
    pub fn with_custom_commands(self, commands: &'a [CustomCommand]) -> Self {
        Self {
            custom: Some(Customs::Described(commands)),
            ..self
        }
    }

    /// `text` as a command, or why it can't be bound here: an unknown name, a bad argument, a
    /// chrome action the selected chrome doesn't have ("the standard chrome has no command
    /// chrome.toggle-tab; it has chrome.toggle-tabs"), or a name `[commands]` doesn't have.
    pub fn parse(&self, text: &str) -> Result<Command, String> {
        let command = match text.parse() {
            Err(CommandError::Unknown(name)) if self.custom_command(&name).is_some() => {
                let takes_argument = self.custom_command(&name) == Some(true);
                // The argument as `FromStr` takes one: after the name, edges trimmed.
                let argument = text.trim()[name.len()..].trim();
                return match (argument, takes_argument) {
                    ("", _) => Ok(Command::Custom(name, None)),
                    (argument, true) => Ok(Command::Custom(name, Some(argument.to_owned()))),
                    (_, false) => Err(format!("{name} takes no argument")),
                };
            }
            parsed => parsed.map_err(|error: CommandError| error.to_string())?,
        };
        if let (Command::Chrome(action), Some(actions)) = (&command, self.actions) {
            if !actions.contains(&action.as_str()) {
                let has = match actions {
                    [] => "it has none".to_owned(),
                    _ => format!("it has chrome.{}", actions.join(", chrome.")),
                };
                return Err(format!(
                    "the {} chrome has no command {command}; {has}",
                    self.chrome
                ));
            }
        }
        Ok(command)
    }

    /// Whether `name` is a command of the configuration's own here, and if so whether it
    /// takes an argument.
    fn custom_command(&self, name: &str) -> Option<bool> {
        if !is_custom_name(name) {
            return None;
        }
        match self.custom {
            None => Some(true),
            Some(Customs::Names(names)) => names.iter().any(|known| known == name).then_some(false),
            Some(Customs::Described(commands)) => commands
                .iter()
                .find(|command| command.name == name)
                .map(|command| command.argument),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<Command, CommandError> {
        text.parse()
    }

    fn tab(n: usize) -> NonZeroUsize {
        NonZeroUsize::new(n).unwrap()
    }

    #[test]
    fn every_name_parses_or_asks_for_its_argument() {
        for name in Command::NAMES {
            match parse(name) {
                Ok(command) => assert_eq!(command.name(), name),
                Err(error) => assert_eq!(error, CommandError::MissingArgument(name)),
            }
        }
    }

    #[test]
    fn arguments() {
        assert_eq!(parse("tab.close"), Ok(Command::TabClose(None)));
        assert_eq!(parse("tab.close 2"), Ok(Command::TabClose(Some(tab(2)))));
        assert_eq!(parse("tab.unload"), Ok(Command::TabUnload(None)));
        assert_eq!(parse("tab.unload 3"), Ok(Command::TabUnload(Some(tab(3)))));
        assert_eq!(parse("tab.select 3"), Ok(Command::TabSelect(tab(3))));
        assert_eq!(
            parse(" page.open \t https://a.b "),
            Ok(Command::PageOpen("https://a.b".into()))
        );
        assert_eq!(
            parse("page.open rust  borrow checker"),
            Ok(Command::PageOpen("rust  borrow checker".into()))
        );
        assert_eq!(parse("site.forget"), Ok(Command::SiteForget(None)));
        assert_eq!(
            parse(" site.forget  example.com "),
            Ok(Command::SiteForget(Some("example.com".into())))
        );
        // A wildcard is still the command: the core says it is not a host when it runs.
        assert_eq!(
            parse("site.forget *.example.com"),
            Ok(Command::SiteForget(Some("*.example.com".into())))
        );
        assert_eq!(
            parse("clipboard.copy"),
            Err(CommandError::MissingArgument("clipboard.copy"))
        );
        assert_eq!(
            parse("clipboard.copy  a  b "),
            Ok(Command::ClipboardCopy("a  b".into()))
        );
        // The whole argument is one path, spaces and all.
        assert_eq!(
            parse("file.choose"),
            Err(CommandError::MissingArgument("file.choose"))
        );
        assert_eq!(
            parse(" file.choose  ~/My  Files/a b.txt "),
            Ok(Command::FileChoose("~/My  Files/a b.txt".into()))
        );
    }

    #[test]
    fn display_gives_the_canonical_string_back() {
        for text in [
            "tab.new",
            "tab.close",
            "tab.close 4",
            "tab.unload",
            "tab.unload 4",
            "file.choose /tmp/a b.txt",
            "tab.select 12",
            "page.open https://example.com/a b",
            "page.open-in wpe",
            "page.open-in wasm https://example.com/app.wasm?x y",
            "page.switch-engine",
            "page.zoom-reset",
            "page.send-key ArrowDown",
            "page.send-key shift-space",
            "page.send-key ctrl-alt-F5",
            "page.reload",
            "page.reload hard",
            "page.copy",
            "page.paste",
            "page.scroll down",
            "page.scroll up 3",
            "page.scroll left half",
            "page.scroll right page",
            "page.scroll top",
            "page.scroll bottom",
            "page.open-clipboard",
            "tab.open-clipboard",
            "location.focus",
            "location.focus :",
            "location.focus /",
            "input.mode insert",
            "input.mode resize-2",
            "tab.new demo://pattern",
            "tab.new rust borrow checker",
            "tab.duplicate",
            "tab.move left",
            "tab.move right",
            "tab.move 3",
            "tab.reopen",
            "page.find",
            "page.find Hello  world",
            "page.exit-fullscreen",
            "page.hint",
            "page.hint tab",
            "page.hint copy",
            "page.hint image",
            "page.find-next",
            "page.find-previous",
            "page.find-stop",
            "history.clear",
            "download.cancel",
            "page.save",
            "browser.fullscreen",
            "browser.quit",
            "site.forget",
            "site.forget example.com",
            "clipboard.copy https://a.b/x y",
            "chrome.toggle-tabs",
        ] {
            let command = parse(text).unwrap();
            assert_eq!(command.to_string(), text);
            assert_eq!(parse(&command.to_string()), Ok(command));
        }
    }

    #[test]
    fn bad_commands_are_errors() {
        use CommandError::*;
        assert_eq!(parse(""), Err(Empty));
        assert_eq!(parse("  "), Err(Empty));
        assert_eq!(parse("tab.explode"), Err(Unknown("tab.explode".into())));
        assert_eq!(parse("Tab.New"), Err(Unknown("Tab.New".into())));
        assert_eq!(
            parse("appearance.theme dark"),
            Err(Unknown("appearance.theme".into()))
        );
        assert_eq!(parse("tab.reopen 2"), Err(UnexpectedArgument("tab.reopen")));
        assert_eq!(
            parse("history.clear all"),
            Err(UnexpectedArgument("history.clear"))
        );
        assert_eq!(
            parse("download.cancel 1"),
            Err(UnexpectedArgument("download.cancel"))
        );
        assert_eq!(
            parse("page.switch-engine wpe"),
            Err(UnexpectedArgument("page.switch-engine"))
        );
        assert_eq!(parse("tab.select"), Err(MissingArgument("tab.select")));
        assert_eq!(parse("page.open  "), Err(MissingArgument("page.open")));
        assert_eq!(parse("tab.select 0"), Err(InvalidTabNumber("0".into())));
        assert_eq!(parse("tab.close -1"), Err(InvalidTabNumber("-1".into())));
        assert_eq!(parse("tab.select two"), Err(InvalidTabNumber("two".into())));
    }

    #[test]
    fn tab_commands_take_their_arguments() {
        assert_eq!(parse("tab.new"), Ok(Command::TabNew(None)));
        assert_eq!(
            parse(" tab.new  gh rust "),
            Ok(Command::TabNew(Some("gh rust".into())))
        );
        assert_eq!(parse("tab.move left"), Ok(Command::TabMove(TabMove::Left)));
        assert_eq!(
            parse("tab.move  right "),
            Ok(Command::TabMove(TabMove::Right))
        );
        assert_eq!(
            parse("tab.move 12"),
            Ok(Command::TabMove(TabMove::To(tab(12))))
        );
        assert_eq!(
            parse("tab.move"),
            Err(CommandError::MissingArgument("tab.move"))
        );
        for bad in ["0", "-1", "up", "Left", "1 2"] {
            let error = parse(&format!("tab.move {bad}")).unwrap_err();
            assert_eq!(error, CommandError::InvalidTabMove(bad.into()));
            assert!(error.to_string().contains("left, right"), "{error}");
        }
        assert_eq!(parse("location.focus"), Ok(Command::LocationFocus(None)));
        assert_eq!(
            parse("location.focus  :"),
            Ok(Command::LocationFocus(Some(":".into())))
        );
    }

    #[test]
    fn input_mode_names_a_mode() {
        assert_eq!(
            parse(" input.mode  normal "),
            Ok(Command::InputMode("normal".into()))
        );
        assert_eq!(
            parse("input.mode"),
            Err(CommandError::MissingArgument("input.mode"))
        );
        for bad in ["Normal", "a b", "x_y", &"m".repeat(33)] {
            assert_eq!(
                parse(&format!("input.mode {bad}")),
                Err(CommandError::InvalidMode(bad.to_owned())),
                "{bad}"
            );
        }
        // `input` is an area: no command of `[commands]` is called that.
        assert!(!is_custom_name("input"));
    }

    #[test]
    fn find_text_over_the_limit_is_refused() {
        assert_eq!(parse("page.find"), Ok(Command::PageFind(None)));
        assert_eq!(
            parse(" page.find  Hello  World "),
            Ok(Command::PageFind(Some("Hello  World".into())))
        );
        let at_limit = "é".repeat(MAX_FIND / 2);
        assert_eq!(
            parse(&format!("page.find {at_limit}")),
            Ok(Command::PageFind(Some(at_limit.clone())))
        );
        let error = parse(&format!("page.find {at_limit}a")).unwrap_err();
        assert_eq!(
            error,
            CommandError::TooLong {
                command: "page.find",
                max: MAX_FIND
            }
        );
        assert_eq!(
            error.to_string(),
            "page.find takes at most 1024 bytes of text"
        );
    }

    #[test]
    fn open_in_names_an_engine_and_may_take_an_address() {
        let open_in = |engine: &str, address: Option<&str>| Command::PageOpenIn {
            engine: engine.into(),
            address: address.map(Into::into),
        };
        assert_eq!(parse("page.open-in wpe"), Ok(open_in("wpe", None)));
        assert_eq!(
            parse(" page.open-in  servo-2 \t räksmörgås  i  Göteborg "),
            Ok(open_in("servo-2", Some("räksmörgås  i  Göteborg")))
        );
        assert_eq!(
            parse("page.open-in"),
            Err(CommandError::MissingArgument("page.open-in"))
        );
        // Only the form of the name: whether the build has the engine is the core's to say.
        for bad in ["WPE", "9x", "-x", "w_p", "wpé"] {
            let error = parse(&format!("page.open-in {bad} https://a.test/")).unwrap_err();
            assert_eq!(error, CommandError::InvalidEngine(bad.into()));
            assert!(
                error.to_string().contains("not an engine's name"),
                "{error}"
            );
        }
    }

    #[test]
    fn chrome_commands_are_kebab_case_and_take_no_argument() {
        assert_eq!(
            parse("chrome.toggle-tabs"),
            Ok(Command::Chrome("toggle-tabs".into()))
        );
        assert_eq!(parse("chrome.toggle-tabs").unwrap().name(), "chrome");
        assert_eq!(parse(" chrome.a1 "), Ok(Command::Chrome("a1".into())));
        let longest = format!("chrome.{}", "a".repeat(32));
        assert!(parse(&longest).is_ok());
        for bad in [
            "chrome.",
            "chrome.Toggle-tabs",
            "chrome.toggle tabs",
            "chrome.toggle-tabs now",
            "chrome.toggle--tabs",
            "chrome.-tabs",
            "chrome.toggle_tabs",
            &format!("{longest}a"),
        ] {
            let error = parse(bad).unwrap_err();
            assert_eq!(error, CommandError::InvalidChromeAction(bad.trim().into()));
            assert!(error.to_string().contains("no argument"), "{error}");
        }
        assert_eq!(parse("chrome"), Err(CommandError::Unknown("chrome".into())));
    }

    #[test]
    fn bare_words_are_commands_only_of_a_set_that_names_them() {
        // Alone, a bare word is unknown, as it always was.
        assert_eq!(parse("help"), Err(CommandError::Unknown("help".into())));
        let names = ["help".to_owned(), "open-2".to_owned()];
        let set = CommandSet::new("standard", &[]).with_custom(&names);
        assert_eq!(
            set.parse(" help "),
            Ok(Command::Custom("help".into(), None))
        );
        assert_eq!(
            set.parse("open-2"),
            Ok(Command::Custom("open-2".into(), None))
        );
        assert_eq!(set.parse("help").unwrap().name(), "custom");
        assert_eq!(set.parse("help").unwrap().to_string(), "help");
        assert_eq!(set.parse("help keys"), Err("help takes no argument".into()));
        assert_eq!(set.parse("nope"), Err("unknown command \"nope\"".into()));
        assert_eq!(
            CommandSet::new("standard", &[]).parse("help"),
            Err("unknown command \"help\"".into())
        );
        // Unchecked: any name of the form, for tables checked at load.
        assert_eq!(
            CommandSet::ANY.parse("nope"),
            Ok(Command::Custom("nope".into(), None))
        );
        // Areas, dots, upper case and other forms are never one.
        for bad in [
            "tab", "page", "chrome", "Help", "he_lp", "a.b", "-x", "x-", "a--b",
        ] {
            assert!(CommandSet::ANY.parse(bad).is_err(), "{bad}");
        }
        assert!(CommandSet::ANY.parse(&"a".repeat(33)).is_err());
        assert!(CommandSet::ANY.parse(&"a".repeat(32)).is_ok());
    }

    #[test]
    fn a_computed_command_takes_the_rest_of_the_line_an_alias_nothing() {
        let custom = |name: &str, argument| CustomCommand {
            name: name.into(),
            argument,
        };
        let known = [custom("help", false), custom("gh", true)];
        let set = CommandSet::new("standard", &[]).with_custom_commands(&known);
        let gh =
            |argument: Option<&str>| Ok(Command::Custom("gh".into(), argument.map(Into::into)));
        assert_eq!(set.parse("gh"), gh(None));
        assert_eq!(set.parse(" gh   "), gh(None), "an empty argument is none");
        assert_eq!(
            set.parse("gh  a/b  c "),
            gh(Some("a/b  c")),
            "the inside is kept"
        );
        assert_eq!(
            set.parse("gh räksmörgås ; tab.new"),
            gh(Some("räksmörgås ; tab.new"))
        );
        assert_eq!(set.parse("help"), Ok(Command::Custom("help".into(), None)));
        assert_eq!(set.parse("help keys"), Err("help takes no argument".into()));
        assert_eq!(set.parse("nope x"), Err("unknown command \"nope\"".into()));
        // Built-ins first, and areas are never one, whatever the set says.
        let shadow = [custom("tab", true)];
        let set = CommandSet::ANY.with_custom_commands(&shadow);
        assert_eq!(set.parse("tab.new"), Ok(Command::TabNew(None)));
        assert!(set.parse("tab x").is_err());
        // Round trip through `Display` with the same set: what `Keys::check` does.
        let set = CommandSet::ANY.with_custom_commands(&known);
        for text in ["gh", "gh a  b", "gh ä", "help"] {
            let command = set.parse(text).unwrap();
            assert_eq!(command.to_string(), text);
            assert_eq!(set.parse(&command.to_string()), Ok(command));
        }
        // Unchecked, any name of the form takes an argument.
        assert_eq!(
            CommandSet::ANY.parse("up 2"),
            Ok(Command::Custom("up".into(), Some("2".into())))
        );
    }

    #[test]
    fn a_definition_says_what_it_runs_and_whether_it_takes_an_argument() {
        let alias = Definition::Alias(vec![Command::TabNew(Some("sig://help".into()))]);
        assert!(!alias.takes_argument());
        assert_eq!(alias.describe(), "tab.new sig://help");
        let computed = Definition::computed("a repository", |argument, _| {
            vec![Command::PageOpen(argument.into())]
        });
        assert!(computed.takes_argument());
        assert_eq!(computed.describe(), "a repository");
        assert_eq!(computed, computed.clone());
        assert_ne!(
            computed,
            Definition::computed("a repository", |_, _| Vec::new())
        );
    }

    #[test]
    fn every_command_has_its_documentation_in_order() {
        let names: Vec<&str> = DOCS.iter().map(|doc| doc.name).collect();
        assert_eq!(names, Command::NAMES);
        for doc in DOCS {
            assert!(!doc.description.is_empty() && !doc.description.contains(['\t', '\n']));
            // A command that needs its argument says so with <...>; one that takes none, none.
            match parse(doc.name) {
                Err(CommandError::MissingArgument(_)) => {
                    assert!(doc.argument.starts_with('<'), "{}", doc.name)
                }
                Ok(_) => assert!(!doc.argument.starts_with('<'), "{}", doc.name),
                Err(e) => panic!("{}: {e}", doc.name),
            }
        }
    }

    #[test]
    fn send_key_presses_named_keys() {
        let sent = |text: &str| match parse(&format!("page.send-key {text}")) {
            Ok(Command::PageSendKey(key)) => key,
            other => panic!("{text}: {other:?}"),
        };
        // Lower-case names and W3C names are the same key, with its evdev code.
        let down = sent("down");
        assert_eq!(down, sent("ArrowDown"));
        assert_eq!(
            (down.key.clone(), down.code),
            (Key::Named("ArrowDown".into()), KeyCode(108))
        );
        assert_eq!(down.modifiers, Modifiers::default());
        for (text, code) in [
            ("pageup", 104),
            ("pagedown", 109),
            ("home", 102),
            ("end", 107),
            ("enter", 28),
            ("escape", 1),
            ("tab", 15),
            ("f1", 59),
            ("F24", 194),
            ("BrowserBack", 158),
        ] {
            assert_eq!(sent(text).code, KeyCode(code), "{text}");
        }
        // Space types a space, unless Control or Super is held; the release types nothing.
        let space = sent("shift-space");
        assert_eq!(space.key, Key::Character(" ".into()));
        assert!(space.modifiers.shift);
        let press = space.event(ButtonState::Pressed);
        assert_eq!(
            (press.code, press.text.as_deref()),
            (KeyCode(57), Some(" "))
        );
        assert_eq!(space.event(ButtonState::Released).text, None);
        assert_eq!(sent("ctrl-space").event(ButtonState::Pressed).text, None);
        let end = sent("end").event(ButtonState::Pressed);
        assert_eq!(
            (end.key, end.text, end.repeat),
            (Key::Named("End".into()), None, false)
        );

        // Characters depend on the layout, codes on the keyboard: neither is a key to send.
        for (text, why) in [
            ("j", "to type text, type it"),
            ("shift-j", "to type text, type it"),
            ("ctrl-a", "to type text, type it"),
            ("code:KeyJ", "not a key code"),
            ("code:ArrowDown", "not a key code"),
            ("KeyJ", "can't press \"KeyJ\""),
            ("Space", "can't press"),
            ("ShiftLeft", "can't press"),
            ("Numpad1", "can't press"),
            ("Shift", "can't press"),
            ("hyper-down", "unknown modifier"),
            ("down down", "not supported"),
        ] {
            let error = parse(&format!("page.send-key {text}")).unwrap_err();
            assert!(
                matches!(&error, CommandError::InvalidKey(e) if e.contains(why)),
                "{text}: {error:?}"
            );
        }
        assert_eq!(
            parse("page.send-key"),
            Err(CommandError::MissingArgument("page.send-key"))
        );
    }

    #[test]
    fn scroll_takes_a_direction_and_an_amount() {
        let by = |direction, amount| Command::PageScroll(Scroll::By { direction, amount });
        let lines = |n| ScrollAmount::Lines(NonZeroU16::new(n).unwrap());
        use ScrollDirection::*;
        assert_eq!(parse("page.scroll down"), Ok(by(Down, lines(1))));
        assert_eq!(parse(" page.scroll  up  12 "), Ok(by(Up, lines(12))));
        assert_eq!(
            parse("page.scroll down half"),
            Ok(by(Down, ScrollAmount::Half))
        );
        assert_eq!(
            parse("page.scroll right page"),
            Ok(by(Right, ScrollAmount::Page))
        );
        assert_eq!(
            parse("page.scroll top"),
            Ok(Command::PageScroll(Scroll::Top))
        );
        assert_eq!(
            parse("page.scroll bottom"),
            Ok(Command::PageScroll(Scroll::Bottom))
        );
        assert_eq!(
            parse("page.scroll down 1").unwrap().to_string(),
            "page.scroll down"
        );
        assert_eq!(parse("page.scroll down 1000"), Ok(by(Down, lines(1000))));
        assert_eq!(
            parse("page.scroll"),
            Err(CommandError::MissingArgument("page.scroll"))
        );
        for bad in [
            "sideways",
            "Down",
            "down 0",
            "down -1",
            "down 1001",
            "down two",
            "down 3 4",
            "top 2",
            "bottom page",
            "half",
        ] {
            let error = parse(&format!("page.scroll {bad}")).unwrap_err();
            assert!(
                matches!(error, CommandError::InvalidScroll(_)),
                "{bad}: {error:?}"
            );
            assert!(error.to_string().starts_with("page.scroll"), "{error}");
        }
    }

    #[test]
    fn reload_may_be_hard() {
        assert_eq!(parse("page.reload"), Ok(Command::PageReload));
        assert_eq!(parse(" page.reload  hard "), Ok(Command::PageReloadHard));
        assert_eq!(parse("page.reload hard").unwrap().name(), "page.reload");
        for bad in ["Hard", "soft", "hard now"] {
            assert_eq!(
                parse(&format!("page.reload {bad}")),
                Err(CommandError::InvalidReload(bad.into()))
            );
        }
        assert_eq!(
            parse("page.copy x"),
            Err(CommandError::UnexpectedArgument("page.copy"))
        );
    }

    #[test]
    fn a_command_set_names_what_its_chrome_lacks() {
        let standard = CommandSet::new("standard", &["toggle-tabs"]);
        assert_eq!(
            standard.parse(" tab.close 2"),
            Ok(Command::TabClose(Some(tab(2))))
        );
        assert_eq!(
            standard.parse("chrome.toggle-tab"),
            Err(
                "the standard chrome has no command chrome.toggle-tab; it has \
                 chrome.toggle-tabs"
                    .into()
            )
        );
        let line = CommandSet::new("line", &[]);
        let error = line.parse("chrome.toggle-tabs").unwrap_err();
        assert!(error.ends_with("it has none"), "{error}");
        assert_eq!(
            line.parse("tab.nope"),
            Err("unknown command \"tab.nope\"".into())
        );
        assert_eq!(CommandSet::ANY.parse("tab.new"), Ok(Command::TabNew(None)));
        // The chrome's own command, and any with no chrome to check against; a malformed one
        // is a syntax error whichever chrome runs.
        let toggle = Command::Chrome("toggle-tabs".into());
        assert_eq!(standard.parse("chrome.toggle-tabs"), Ok(toggle));
        assert_eq!(
            CommandSet::ANY.parse("chrome.zoom"),
            Ok(Command::Chrome("zoom".into()))
        );
        assert!(standard
            .parse("chrome.Toggle")
            .unwrap_err()
            .contains("not a chrome command"));
    }
}
