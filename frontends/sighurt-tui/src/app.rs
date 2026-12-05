//! The terminal owner loop, built on calloop, and the [`Frontend`] the session drives.
//!
//! Its sources are the terminal (readable for input; writable only while bytes wait in the
//! bounded output), the `SIGWINCH` pipe (resize, and the wake after `SIGCONT`), one ping that
//! engine wakers and service threads share, the signal pipe from `sig` (SIGUSR1 diagnostics,
//! SIGTERM and SIGINT quit, and SIGHUP until the terminal's handler takes it over; that handler
//! only sets a flag and wakes the `SIGWINCH` pipe, and the loop quits the same way) and the
//! configuration watch.
//!
//! One iteration, after the loop wakes, as in the Wayland loop: terminal input (at most
//! [`MAX_EVENTS`] events a pass, each handed to the core), service completions, the layout's
//! metrics to the engines, engine pumps, then one write to the terminal: the chrome if the core
//! said it changed (or the terminal was resized or resumed), and at most one page frame. Passes
//! repeat until one does nothing, at most [`MAX_PASSES`] times; then the loop sleeps until an
//! event or a real deadline: an engine pump, the session save, a notice giving way, a partial
//! escape sequence, a clipboard read, a held pointer motion (at most one per
//! [`MOTION_INTERVAL`] reaches the core), or the next frame's time while a frame is waiting.
//! Nothing ticks.
//!
//! The clipboard is the terminal's OSC 52. One unsent write is kept, and a newer write
//! replaces it. A write over [`MAX_CLIPBOARD`], or whose sequence does not fit the output
//! cap, is refused before any of it is queued; a write that was queued is not dropped or
//! cut short by a later frame. One read at a time waits up to a second. A read that is
//! cancelled or times out is given up, and the next read is sent at once: a terminal that
//! ignores OSC 52 reads (tmux with `set-clipboard off` or no paste buffer, Alacritty) fails
//! each read after its second and never blocks the next. OSC 52 replies carry no id, so a
//! reply goes to the read waiting when it arrives, if that read named its selection, and is
//! dropped when none waits. A late reply (kitty answers after its permission prompt) is the
//! same clipboard, which the waiting read was allowed to have. A reply that names no
//! selection (tmux) answers the waiting read. A reply for the address line belongs to that
//! line and is dropped when the line closes or is replaced.
//!
//! The address line completes what is typed from the visited pages: after each pass the loop
//! asks the runtime's history ([`Session::complete`]) about the line's text, while the cursor is
//! at its end, nothing is selected, the text is not the address the line opened with and is not
//! a `:command`, and the line is not the find field; the rest of the first address it completes to shows in grey after the cursor,
//! and Right or Tab takes that address, exactly. Any change of the line, or the history
//! forgetting visits, asks again.
//!
//! Find in page (TUI.md §4): `page.find` without text opens the find field on the bottom line
//! (the address line's editor behind a `/`); each edit runs `page.find <text>`, an empty one
//! `page.find-stop`; Enter keeps the search and gives the page the keyboard, Escape ends it, and
//! the core moving the focus closes it and keeps the search. In text mode every search of the
//! shown view is the frontend's ([`Frontend::find`]): it searches the page's text and answers
//! the core with `BrowserEvent::FindResult`, as an engine would; in graphics mode the engine
//! searches. A search made before the page's first snapshot is answered when it comes. Changing
//! the mode ends every search, with one notice: the shown page's at once, a hidden tab's when it
//! is shown (`page.find-stop` acts on the tab shown), its moves going nowhere until then. What
//! the search found, from the core, is right-aligned on the bottom line.
//!
//! Text mode (TUI.md §4, [`crate::text`]): `[tui] mode`, or `chrome.toggle-mode` for the run,
//! decides whether the page rows show pixels or the page's text. In text mode the shown view's
//! engine is asked for snapshots ([`Session::set_semantics`]), the others' are not, and the
//! keys the keymap left for the page, and the mouse, act on the text: scrolling is the
//! frontend's, an activation goes to the core as `BrowserEvent::Semantic`. Text mode tells the
//! core `BrowserEvent::PageTyping(false)`, so a focused field does not swallow character
//! bindings; graphics tells it `true`. A press in the page in graphics mode captures the
//! pointer until that button is released. A paste goes to the address line while it is open,
//! to text mode's field editor while it is open, else to the page's text field only while the
//! core offers the host one (`Frontend::page_text_input`, which is `None` while the keymap gives
//! the page no text); text mode opens a field's editor only while the keymap gives the page
//! text, and shows a notice otherwise. sig's own pages (`sig://config`) have no text: while the
//! page rows don't show their pixels, they get no input but releases ([`Tui::page_input`]).
//!
//! Page frames (TUI.md §2 and §8.6): a permit only for the shown view, only when its engine has
//! a new frame, at most `[tui] fps` a second (sixel at most 5), or `[tui] input-fps` (never
//! slower) for [`INPUT_WINDOW`] after the last input that reached the page (a key, mouse event
//! or paste the page got, not one the address line took) or a tab brought to the front, so
//! the frame that answers it is not held to the page's own pace (in text mode at most
//! [`TEXT_FPS`], and only when
//! that engine gives page text), and only once every byte written before has left the output
//! buffer: nothing is written while any is waiting, so at most one encoded frame is ever
//! pending, no write is cut short, and a terminal (or tmux) slower than the pace sets it. The engine paints into its view's [`TermTarget`] and the
//! frame is encoded as a kitty or sixel image over the page rows. Text mode takes the frame and
//! does not encode it, so switching back to graphics shows the latest one. A resize is a new
//! layout epoch: output queued for the old layout is discarded, and a kitty upload the cut
//! interrupted is ended with an empty `m=0` chunk (through tmux inside the cut passthrough;
//! the output layer's abort, which a second resize does not undo). Bytes the kernel already
//! accepted cannot be unsent. At most one image is written per frame interval, a frame sent
//! again for a tab just shown included, and a hidden or closed view's image is deleted or
//! written over only once the last image has been up for its interval and at least
//! [`MIN_IMAGE_LIFE`], counted from when its last byte left the output (Rio frees an image's
//! GPU texture at once, and lost its device when that came a moment after the upload);
//! the loop wakes when that time comes. Kitty then deletes it by id; a sixel, which has no id,
//! is written over: with the shown view's frame when it has one for this place and layout.
//! While the shown view has no frame yet (a new document's view, another engine's, a tab not
//! shown before) and the page rows have nothing to say instead, the old picture stays until
//! that frame comes, as a browser keeps the old page until the new one paints; only then, or
//! when the rows must say something, are they blanked. A resize, a mode switch or a redraw
//! (`chrome.refresh`, SIGCONT) clears the screen at once. A sixel frame for the place and
//! layout of the one already on the page rows is written over it with nothing in between, and
//! not at all when it is the same picture: tmux frees a stored image when a cell is written on
//! it and then redraws the whole pane, so any blank shows the page black for a moment
//! (decision 133). Nothing else is written on the page rows while a picture is placed: the
//! chrome's lines are the top and bottom rows. tmux keeps the sixels written over each other
//! (at most 20 in the server) and sends them all again when it redraws the pane; that replay
//! is the price of never blanking.
//!
//! The prompt (`docs/rewrite/prompt-2026-11-29.md` §7, [`crate::prompt`]): after every turn of
//! the core ([`App::sync_prompt`]) the loop takes the core's open question as its own. While one
//! is open the chrome's keyboard is the prompt's (the keys no binding took become `prompt.*`
//! commands or edits of its input, reported as `BrowserEvent::PromptText`), a paste goes into
//! its input, a click on its rows picks a choice and no mouse event over them reaches the page,
//! and the address line the core opened is not drawn as editing. The prompt's rows are drawn
//! last over the bottom of the page rows, in text mode and in graphics. No view is resized for
//! it (a resize can close a `<select>` in the engine): the picture is cut above its rows by
//! showing the top rows of the same frame (no copy, `TargetHandle::with_frame_top`) in a
//! smaller place, and shown again whole, in its old place, when the prompt ends or changes
//! height (`Tui::prompt_cover`; a sixel is blanked and written over as for any new place).
//! Nothing is drawn if the page has no rows at all.
//!
//! Logs go to `{state_dir}/sighurt/tui.log` before any engine starts. The terminal's modes are
//! turned off before the engines shut down (its images are deleted first, while the alternate
//! screen is up), and restored on every other way out: error, panic (the terminal's hook) and
//! [`Frontend::before_forced_exit`]; SIGTSTP suspends and SIGCONT redraws everything. SIGHUP
//! (the terminal closed, or a `kill -HUP`) quits like SIGTERM, saving the session and the
//! history; a hung-up terminal fails each write at once (EIO), so its restore cannot wait.
//!
//! Must not own: browser policy (the core) or which effect runs (the session).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use calloop::ping::make_ping;
use calloop::{EventLoop, LoopHandle, RegistrationToken};
use sighurt_api::commands::{Command, CommandSet, ScrollAmount, ScrollDirection, MAX_FIND};
use sighurt_api::engine::{EngineCommand, EngineWaker, FindCommand, PresentOutcome};
use sighurt_api::events::Cursor;
use sighurt_api::geometry::{LogicalSize, Metrics, Scale, SurfacePoint, WindowRect};
use sighurt_api::ids::{DocumentGeneration, LayoutEpoch, RequestId, SeatId, TargetId, ViewId};
use sighurt_api::input::{
    ButtonState, FocusEvent, InputEvent, InputKind, Key, KeyEvent, KeyboardFocus, PointerButton,
    PointerEvent, ScrollDelta, TextInputEvent, TextInputState,
};
use sighurt_api::semantic::SemanticSnapshot;
use sighurt_api::services::{ClipboardData, Selection, ServiceError};
use sighurt_api::settings::Table;
use sighurt_api::ui::Node;
use sighurt_core::config::{GraphicsProtocol, TuiConfig, TuiMode, TERMINAL_CHROME_COMMANDS};
use sighurt_core::hints::HintSource;
use sighurt_core::tabs::{Content, Find, LoadError, TabSummary};
use sighurt_core::{
    BrowserEvent, BrowserState, ChromeChecks, Frontend as FrontendKind, OpenRequest,
};
use sighurt_runtime::diagnostics::{Diagnostics, FindReport, Report, TabReport, TargetReport};
use sighurt_runtime::frontend::Frontend;
use sighurt_runtime::history;
use sighurt_runtime::persistence::{self, Paths};
use sighurt_runtime::services::{Clipboard, Services, MAX_CLIPBOARD};
use sighurt_runtime::session::{Session, SHUTDOWN_BOUND};
use sighurt_runtime::signals::{Request, Signals};
use sighurt_runtime::view::ViewEntry;

use crate::chrome::{
    ChromeState, Cursor as CellCursor, LineEditor, PageArea, TabLine, MODE_GRAPHICS, MODE_TEXT,
};
use crate::grid::{Attrs, Color, Grid};
use crate::hints;
use crate::home::HomePage;
use crate::input::{
    cell_to_page_offset, cell_to_page_pixel, CellPixels, PageCells, PointerCapture, Release,
};
use crate::kitty::{self, CellRect};
use crate::prompt::{Click, Open};
use crate::sanitize::sanitize;
use crate::sixel;
use crate::target::{TargetHandle, TermPermit, TermTarget};
use crate::term::tmux::{self, Passthrough};
use crate::term::{
    clipboard, ClipboardReply, MouseEvent, TermEvent, TermSize, Terminal, Wheel, PROBE_DEADLINE,
    SYNC_BEGIN, SYNC_END,
};
use crate::text::{Act, Count, Query, Step, TextPages};
use crate::textmode::Area;

/// Most terminal events handled in one pass; the rest wait for the next.
pub const MAX_EVENTS: usize = 256;
/// Most passes in one iteration before the loop goes round without sleeping.
pub const MAX_PASSES: usize = 8;
/// How long a notice of `sig`'s own comes before the page's status text.
const NOTICE_FIRST: Duration = Duration::from_secs(5);
/// The most bytes one write may leave waiting for the terminal: the bound on an encoded frame
/// (8 Mpx of RGBA, compressed, in base64, fits unless the page is noise).
const OUTPUT_CAP: usize = 16 * 1024 * 1024;
/// How often text mode takes a frame. Still at most `[tui] fps`. The frame is taken so a page
/// keeps drawing and graphics shows the latest one, not so it can be read back at `[tui] fps`.
const TEXT_FPS: u32 = 2;
/// The least time an image stays on the screen before a tab switch deletes it or writes over
/// it, from when its last byte left the output. Rio 0.5.28 frees an image's GPU texture at
/// once, and lost its Vulkan device when that came a moment after the upload (decision 133);
/// a page's own frames, which replace each other at `[tui] fps`, did not do that. A
/// mitigation, not a guarantee: the pty (or tmux) taking the bytes is not the terminal having
/// drawn them, and a terminal that stalls can still get the upload and the delete together.
const MIN_IMAGE_LIFE: Duration = Duration::from_millis(250);
/// How long after the last input the page got (or a tab brought to the front) page frames
/// come at `[tui] input-fps` rather than `[tui] fps`. Long enough for what an input sets off
/// (a smooth scroll, a menu that opens) to be drawn at that pace too.
const INPUT_WINDOW: Duration = Duration::from_secs(1);
/// An empty last chunk. Ends a kitty image upload a resize cut after its `m=1`.
const KITTY_UPLOAD_END: &[u8] = b"\x1b_Gq=2,m=0;\x1b\\";
/// The least time between two pointer motions handed to the core. Terminals report motion
/// per cell; a motion inside the interval waits, and a newer one replaces it.
const MOTION_INTERVAL: Duration = Duration::from_millis(16);
/// The most pasted text the address line or a page's field takes, and the most text
/// `location.focus <text>` puts in the line.
const MAX_PASTE: usize = 1024 * 1024;

/// Cuts `text` to at most `max` bytes, at a character boundary.
fn cut(text: &mut String, max: usize) {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}
/// How long an OSC 52 read waits for the terminal.
const CLIPBOARD_WAIT: Duration = Duration::from_secs(1);
/// What a read reports. The terminal's clipboard is text.
const CLIPBOARD_TYPE: &str = "text/plain;charset=utf-8";
/// The page rows' message when the terminal shows no images.
const NO_GRAPHICS: &str =
    "This terminal can't show graphics; chrome.text-mode shows the page as text";
/// The page rows' message in text mode when the shown page's engine gives no page text. The
/// keys are the built-in `[tui.keys]` ones.
const NO_SEMANTICS: &str = "No page text from this engine: e switches engine, m shows graphics";
/// The page rows' message in text mode until the first snapshot of the page arrives.
const READING: &str = "Reading the page…";
/// Lines a wheel notch scrolls in text mode.
const WHEEL_LINES: isize = 3;
/// The page rows' message when the page area has more pixels than an image may.
const TOO_BIG: &str = "The page area is too big for an image";
/// The page rows' message for a `sig:` address that names no page. The home page's rows show
/// home ([`crate::home`]).
const NO_SUCH_PAGE: &str = "sig has no such page: sig://help lists its pages";

/// Whether a `sig:` URL names the home page (`sig:home`, `SIG://Home/` and the like too).
fn is_home(url: &str) -> bool {
    let rest = url.split_once(':').map_or("", |(_, rest)| rest);
    let name = rest.trim_start_matches('/').split(['/', '?', '#']).next();
    name.is_some_and(|name| name.eq_ignore_ascii_case("home"))
}
/// The page rows' message for one of sig's own pages (`sig://help`) where no image can show:
/// they are drawn, with no text to show instead, and while they are not drawn they get no input
/// ([`Tui::page_input`]).
const PAGE_NEEDS_GRAPHICS: &str =
    "sig's pages need graphics (kitty, sixel or sig --gui) and get no input here";
/// The page rows' message for one of sig's own pages in text mode, before the keys that show
/// graphics ([`App::graphics_keys`]).
const PAGE_HAS_NO_TEXT: &str = "sig's pages have no text and get no input here:";
/// The most characters of an address the page rows' loading message shows.
const MESSAGE_URL: usize = 256;
/// The chromes the window has, by name. The terminal ignores `[ui] chrome` and `[chrome.*]`,
/// but one configuration file serves both frontends, so it accepts what the window would.
/// The window checks those tables; here they are taken as they are.
const WINDOW_CHROMES: [&str; 2] = ["standard", "line"];
/// The color names `[ui.colors]` takes: `sighurt_ui::Colors::NAMES`, which this crate can't
/// name (it never depends on sighurt-ui). The terminal chrome doesn't use them yet.
pub(crate) const COLOR_NAMES: &[&str] = &[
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

/// What the command line asks the terminal to do.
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

/// What the terminal checks a configuration against, running `experience`: for `sig
/// --check-config`. Nothing starts.
pub fn environment(experience: sighurt_runtime::registry::Checked) -> sighurt_core::Environment {
    let mut registry = crate::engines::build();
    registry.use_experience(experience);
    let mut env = registry.environment(chrome_checks(), COLOR_NAMES);
    env.frontend = FrontendKind::Terminal;
    env
}

/// `{state_dir}/sighurt/tui.log` (or the data directory's, as for the session file), where the
/// terminal frontend sends stderr.
pub(crate) fn log_path() -> PathBuf {
    dirs::state_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("sighurt")
        .join("tui.log")
}

/// Which image protocol the current layout uses. Chosen in [`Tui::relayout`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protocol {
    /// Text, or graphics the terminal cannot show.
    None,
    /// Kitty graphics protocol.
    Kitty,
    /// Sixel. Full frame, the page's own at most 5 a second.
    Sixel,
    /// Kitty graphics through tmux's passthrough (`allow-passthrough all`), shown by Unicode
    /// placeholder cells in the page rows that tmux keeps and redraws like text: one image in
    /// the outer terminal, written over like a sixel, never re-encoded by tmux.
    KittyTmux,
}

impl Protocol {
    /// One picture on the page rows, which the next is written over (kitty deletes by id).
    fn written_over(self) -> bool {
        matches!(self, Self::Sixel | Self::KittyTmux)
    }
}

/// The kitty image id this `sig` uses through tmux, and the lock that keeps it its own.
#[derive(Debug)]
struct TmuxImage {
    id: u32,
    /// The locked file that claims the id, held until the process ends.
    _claim: Option<std::fs::File>,
}

/// The most lock files one `sig` tries for its kitty image id through tmux.
const MAX_TMUX_CLAIMS: usize = 1024;

/// The numbers [`kitty::tmux_image_id`] takes, in the order a `sig` with process id `pid` tries
/// them: from its own place among 1 to 255 (ids whose cells need no third diacritic) round to
/// it, then 256 and up; never 31, the probe's.
fn tmux_image_numbers(pid: u32) -> impl Iterator<Item = u16> {
    let start = u16::try_from(1 + pid % 255).expect("1 to 255");
    (start..=255)
        .chain(1..start)
        .chain(256..=u16::MAX)
        .filter(|&number| number != 31)
}

/// Where `sig`s claim their kitty image ids through tmux: `sighurt-kitty-images` in
/// `$XDG_RUNTIME_DIR`, else `sighurt-kitty-images-<uid>` in the temporary directory, made if it
/// is not there, and used only when it is the user's own private directory ([`private_dir`]):
/// anyone else who could make or open those files could hold an id this `sig` thinks it has.
/// `None` when neither is.
fn tmux_claims() -> Option<std::path::PathBuf> {
    let runtime = dirs::runtime_dir().map(|dir| dir.join("sighurt-kitty-images"));
    #[cfg(unix)]
    let fallback = {
        let uid = rustix::process::geteuid().as_raw();
        Some(std::env::temp_dir().join(format!("sighurt-kitty-images-{uid}")))
    };
    #[cfg(not(unix))]
    let fallback = None;
    runtime
        .into_iter()
        .chain(fallback)
        .find(|dir| private_dir(dir))
}

/// Makes `dir` (mode 0700) if it is not there, and says whether it is a directory, not a
/// symbolic link, owned by this user and closed to everyone else.
fn private_dir(dir: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        if let Err(error) = builder.create(dir) {
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return false;
            }
        }
        let Ok(meta) = std::fs::symlink_metadata(dir) else {
            return false;
        };
        meta.is_dir()
            && meta.uid() == rustix::process::geteuid().as_raw()
            && meta.mode() & 0o077 == 0
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir).is_ok() && dir.is_dir()
    }
}

/// Claims the kitty image id a `sig` with process id `pid` uses through tmux, for as long as it
/// runs: the first of [`tmux_image_numbers`] whose file in `dir` (`<number>.lock`) it can lock
/// (`flock`, which the kernel lets go when the process ends, crashed or not). So no two `sig`s
/// of one user on one machine share an id, whichever terminal they are in. The files stay:
/// removing one on the way out could let two `sig`s lock two files of one name. `None` without
/// `dir`, when a file can't be opened or when no lock is taken in [`MAX_TMUX_CLAIMS`] tries:
/// an id not claimed is never used (another `sig` could be drawing with it).
fn claim_tmux_image(dir: Option<&std::path::Path>, pid: u32) -> Option<TmuxImage> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let dir = dir?;
    for number in tmux_image_numbers(pid).take(MAX_TMUX_CLAIMS) {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        options.mode(0o600);
        let file = options.open(dir.join(format!("{number}.lock"))).ok()?;
        // `flock` on Unix, as before; an exclusive lock of the file on Windows.
        if file.try_lock().is_ok() {
            return Some(TmuxImage {
                id: kitty::tmux_image_id(number).expect("not 0"),
                _claim: Some(file),
            });
        }
    }
    None
}

/// One write that has not finished leaving the output buffer.
struct Outbound {
    /// The write's length. Bytes still queued are its suffix.
    len: usize,
    /// A chunked kitty upload in that write, if it has an `m=1` chunk.
    kitty: Option<ChunkedSpan>,
    /// Where a kitty image through tmux sits in that write.
    tmux: Option<(usize, usize)>,
}

/// Where a kitty upload that started with `m=1` sits in a write.
///
/// `open_at` is the first byte after that `m=1`. `close_at` is the first byte after the `m=0`
/// chunk, or the write's length when the upload does not finish in it. A resize whose
/// already-sent prefix sits in `[open_at, close_at)` ends the upload, or the terminal waits.
struct ChunkedSpan {
    open_at: usize,
    close_at: usize,
}

impl ChunkedSpan {
    /// `sent` bytes of the write have already been accepted, and the cut is inside the upload.
    fn cut(self, sent: usize) -> bool {
        sent >= self.open_at && sent < self.close_at
    }
}

/// One OSC 52 read waiting for the terminal. A page's is answered through the session; the
/// address line's is inserted when the reply comes, and only into the line that asked
/// ([`PendingRead::line_gen`]).
struct PendingRead {
    request: RequestId,
    /// When the read fails if the terminal has not answered.
    deadline: Instant,
    /// The address line asked, rather than a page.
    for_line: bool,
    /// [`Tui::line_gen`] when the line asked. A page read leaves this unused.
    line_gen: u64,
    /// The selection the query named. The reply has to name it too.
    selection: Selection,
    /// The most bytes a page accepts. The line also caps at [`MAX_PASTE`].
    limit: usize,
}

/// Whether a reply that named `named` answers a read of `asked`. A reply that names no
/// selection (tmux leaves the field empty) answers whatever was asked.
fn answers(named: Option<Selection>, asked: Selection) -> bool {
    named.is_none_or(|named| named == asked)
}

/// What hint labels line up with: the page rows, the page target's size, the mode, and in text
/// mode the view's scroll. Any change means the labels no longer sit on their targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HintBasis {
    view: ViewId,
    page: (u16, u16, u16),
    pixels: (u32, u32),
    text: bool,
    scroll: Option<usize>,
}

/// One view's target as the loop sees it.
struct Pixels {
    /// The kitty image id, from 1, never reused. Sixel does not use it.
    image: u32,
    handle: TargetHandle,
    /// The engine has a new frame for the current layout.
    ready: bool,
    /// The terminal shows this view's frame for the current layout.
    on_screen: bool,
    /// The page rows show a picture of this view's, perhaps older than its latest frame
    /// (`on_screen` goes false when a newer frame is presented, before it is written). Hiding
    /// the view holds that picture for [`Tui::drop_due`] like any other.
    on_rows: bool,
    permits: u64,
    presented: u64,
    dropped: u64,
}

/// The terminal, the page targets and the chrome's state: the [`Frontend`].
struct Tui {
    terminal: Terminal,
    grid: Grid,
    seat: SeatId,
    settings: TuiConfig,
    /// The interface's terminal tree: where the summary and the command line are, and the
    /// page's rows between them ([`crate::chrome::arrange`]).
    layout: Node,
    /// The configuration's own commands (`[commands]`), by name, which the command line runs.
    commands: Vec<sighurt_api::commands::CustomCommand>,
    /// The page rows show images.
    graphics: bool,
    /// The protocol [`Self::relayout`] chose for this layout.
    protocol: Protocol,
    /// The picture on the page rows that the next one is written over (a sixel, or a kitty
    /// image through tmux and its placeholder cells): where it was written, for which layout,
    /// and a fingerprint of its bytes. `None` once the rows were blanked, cleared or drawn as
    /// text.
    placed: Option<(CellRect, LayoutEpoch, u64)>,
    /// The picture on the page rows is a view's that is no longer shown. The first write once
    /// [`Self::drop_due`] has passed puts the shown view's frame over it, or blanks the rows.
    stale: bool,
    /// tmux's `allow-passthrough` for this pane, asked once when `[tui] graphics = "kitty"`
    /// first wants it inside tmux. `None` until then, and outside tmux.
    passthrough: Option<Passthrough>,
    /// The kitty image id this `sig` uses through tmux ([`kitty::tmux_image_id`]: the
    /// placeholder cells carry it), claimed when kitty graphics through tmux are first chosen
    /// ([`claim_tmux_image`]), so no other `sig` of the user's shares it. One image for the
    /// page rows, written over, as a sixel is. Without a claim there are no kitty graphics
    /// through tmux ([`Self::tmux_claimed`]).
    tmux_image: Option<TmuxImage>,
    /// The claim was tried and none was had: said once, and not tried again.
    tmux_unclaimed: bool,
    /// The terminal may have lost the image through tmux (a client attached): the next frame
    /// is sent even when it is the picture already sent.
    resend: bool,
    /// A kitty image may be stored in the terminal outside tmux: a clear, a protocol change
    /// and leaving delete it.
    tmux_stored: bool,
    /// Where the kitty image through tmux sits in the write being made, for
    /// [`Self::note_outbound`]: a resize that cuts it ends tmux's passthrough string.
    tmux_span: Option<(usize, usize)>,
    /// Kitty images of views no longer shown, deleted once [`Self::drop_due`] has passed.
    held_deletes: Vec<u32>,
    /// When the last image's last byte was taken by the terminal (tmux, or the pty of the
    /// terminal). The next is not written before its frame interval has passed
    /// ([`Self::image_due`]); a frame sent again (a tab shown) counts.
    image_written: Option<Instant>,
    /// An image is in the output still: [`Self::image_written`] is set once it has left.
    image_queued: bool,
    /// When the user last gave the page input (a key, a mouse event or a paste it gets) or
    /// brought a tab to the front: the frame interval is `[tui] input-fps`'s for
    /// [`INPUT_WINDOW`] after it ([`Self::interval`]). Typing in the address line is not.
    input_at: Option<Instant>,
    /// The page rows.
    page: PageArea,
    /// The page rows show pages as text.
    text_mode: bool,
    /// The last `PageTyping` sent to the core. `None` until the first.
    typing_told: Option<bool>,
    /// `chrome.toggle-mode`'s choice for this run (true: text), over `[tui] mode`.
    mode_override: Option<bool>,
    /// Each view's page as text, and the field editor over it.
    text: TextPages,
    /// `sig://home`, laid out for the page rows.
    home: HomePage,
    /// The page rows show home now: keys and clicks that reach the page are its.
    home_drawn: bool,
    /// The views whose engines were asked for page content.
    semantic_on: HashSet<ViewId>,
    /// The view and button of a press in the page, until that button is released.
    capture: PointerCapture,
    /// Releases of captures ended by the frontend, for the app to send.
    releases: Vec<Release>,
    /// What every view is given: the page rows' pixels (a default area in text mode with no pixel
    /// size), or nothing when no page is shown that way.
    metrics: Metrics,
    /// `metrics` changed and the views have not been told.
    metrics_due: bool,
    targets: HashMap<TargetId, Pixels>,
    /// Each view's target, for the core's show and hide.
    views: HashMap<ViewId, TargetId>,
    next_image: u32,
    /// The address line, while `location.focus` has it, or the find field.
    editing: Option<LineEditor>,
    /// The question the core holds open, as [`App::sync_prompt`] last saw it, with the input's
    /// editor ([`crate::prompt`]). While it is `Some` the chrome's keyboard is the prompt's, and
    /// the command line is not drawn as editing.
    prompt: Option<Open>,
    /// How many of the page rows' last rows the prompt covers now: the page image is cut above
    /// them ([`Tui::image_page`]). A change shows the picture again, in its new place.
    prompt_cover: u16,
    /// [`Self::editing`] is the find field (`page.find` without text).
    finding: bool,
    /// The find field's text as last searched for, trimmed: an edit that leaves it searches
    /// nothing again.
    find_sent: String,
    /// Each view's search, as the core last started it ([`Frontend::find`] sees every one).
    searches: HashMap<ViewId, Query>,
    /// Hidden views whose search began before the mode last changed, so the finder of the
    /// mode now (the engine, or the page's text) never got it. Its moves go nowhere, and it
    /// ends (`page.find-stop`) when its view is shown again.
    orphaned: HashSet<ViewId>,
    /// Events for the core from outside an effect: what the find field typed, a search that
    /// found anew in a new snapshot, the stop a mode change makes. [`App::run_core`] sends them.
    find_events: Vec<BrowserEvent>,
    /// Hint labels are on the page picture (graphics mode): kitty then places the picture
    /// below the cells that have a background, and a picture written over the cells is
    /// followed by the labels again ([`App::sync_hints`], [`hints`]).
    hint_layer: bool,
    /// What the labels drawn last were (view, typed, count), so a change redraws the chrome.
    hint_seen: Option<(ViewId, String, usize)>,
    /// What the labels were laid against when first seen; a change of it ends hint mode.
    hint_basis: Option<HintBasis>,
    /// The link each view's text has focused, as the core was last told (`LinkFocused`); a view
    /// with none has no entry.
    link_told: HashMap<ViewId, (DocumentGeneration, String)>,
    /// The terminal's title as last written (`OSC 2`), `None` before the first.
    title_sent: Option<String>,
    /// Whether `sig` runs in a tmux pane ([`tmux::inside`]), asked once.
    in_tmux: bool,
    /// The view the core shows, as [`Frontend::show`] last said.
    shown_view: Option<ViewId>,
    /// Bumped when the address line opens or closes. A paste in flight names the line it
    /// asked, and a reply for another line is dropped.
    line_gen: u64,
    /// The address line opened during this run of the core and nothing was typed into it yet:
    /// it starts from the active tab's address as the run left it (`tab.new` opens it).
    editing_fresh: bool,
    /// The active tab's address when the core last ran, for the address line to start from.
    active_url: String,
    /// The text the history was last asked to complete, if the line could take one.
    completed_for: Option<String>,
    /// The visited address the line's text completes to, and that text.
    ghost: Option<(String, String)>,
    /// The text of a command the line held that doesn't parse, and why: shown while the line
    /// still holds that text.
    line_error: Option<(String, String)>,
    /// `Session::history_generation` when the history was last asked.
    history_seen: u64,
    notice: Option<String>,
    notice_first: Option<Instant>,
    /// The shown page has a text field: a paste goes there.
    page_text: bool,
    /// When the last page frame was presented. The next is not presented before its frame
    /// interval has passed ([`Self::next_frame`]).
    presented_at: Option<Instant>,
    /// The OSC 52 read waiting for the terminal's answer, if there is one.
    outstanding: Option<PendingRead>,
    /// Reads that failed before a query was sent. The next pass answers them.
    failed_reads: Vec<(RequestId, ServiceError)>,
    /// One OSC 52 write not yet accepted by the terminal. A newer write replaces it.
    clipboard_out: Option<Vec<u8>>,
    /// Bytes for the next write, before the chrome: mode changes and image deletions.
    control: Vec<u8>,
    chrome_dirty: bool,
    /// The next write clears the screen and its images and draws everything again.
    clear: bool,
    cursor_shown: bool,
    mouse_on: bool,
    /// The last write still draining, so a resize can see whether it cut a kitty upload.
    outbound: Option<Outbound>,
    /// Images were deleted on the way out. A later [`Self::leave`] only restores again.
    left: bool,
}

/// The owner loop's state.
struct App {
    tui: Tui,
    session: Session<Tui>,
    /// Terminal events read and not yet handled.
    input: VecDeque<TermEvent>,
    readable: bool,
    config_changed: bool,
    signals: Vec<Request>,
    /// The terminal's write source, enabled only while bytes are waiting.
    writable: Option<RegistrationToken>,
    /// The latest pointer motion not yet handled, held until `motion_due`.
    motion: Option<MouseEvent>,
    /// The earliest time the next pointer motion is handled: at most one per
    /// [`MOTION_INTERVAL`].
    motion_due: Option<Instant>,
}

/// Runs the terminal frontend until it quits.
///
/// Stdout must be a terminal. Stderr goes to [`log_path`] before anything else happens, and
/// comes back if this fails, so the caller can say why.
pub fn run(options: Options, signals: Signals) -> Result<ExitCode, String> {
    if !std::io::stdout().is_terminal() {
        return Err("the terminal frontend needs a terminal on stdout".into());
    }
    let saved = redirect_stderr(&log_path())?;
    let result = run_redirected(options, signals);
    if result.is_err() {
        crate::sys::restore_stderr(&saved);
    }
    result
}

fn run_redirected(options: Options, signals: Signals) -> Result<ExitCode, String> {
    let mut event_loop: EventLoop<'static, App> =
        EventLoop::try_new().map_err(|e| format!("cannot create the event loop: {e}"))?;
    let handle = event_loop.handle();
    let (ping, wake_source) = make_ping().map_err(|e| e.to_string())?;
    handle
        .insert_source(wake_source, |(), &mut (), _| {})
        .map_err(|e| e.error.to_string())?;
    // From here on the terminal is raw; dropping `app` restores it.
    let mut app = App::new(ping, options)?;
    if let Err(error) = watch(&handle, signals, &mut app) {
        app.fail(error);
    } else {
        app.start();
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
        app.watch_writes(&handle);
    }
    let code = app.shutdown();
    drop(event_loop);
    Ok(code)
}

/// Points stderr at `path`, creating its directory. Returns the previous stderr.
pub(crate) fn redirect_stderr(path: &Path) -> Result<crate::sys::SavedStderr, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let saved =
        crate::sys::point_stderr_at(&file).map_err(|e| format!("cannot redirect stderr: {e}"))?;
    let _ = writeln!(
        std::io::stderr(),
        "---- sig --tui, pid {} ----",
        std::process::id()
    );
    Ok(saved)
}

/// Adds the signal pipe, the terminal, its resize pipe, its write source (disabled) and the
/// configuration watch to the loop. A system with no watch says so in a notice.
fn watch(handle: &LoopHandle<'static, App>, signals: Signals, app: &mut App) -> Result<(), String> {
    crate::sys::insert_signals(handle, signals, |app: &mut App, requests| {
        app.signals.extend(requests)
    })?;
    let token = app
        .tui
        .terminal
        .insert_sources(handle, |app: &mut App| app.readable = true)?;
    app.writable = Some(token);
    let Some(config) = &app.session.paths().config else {
        return Ok(());
    };
    let notice = crate::sys::insert_config_watch(handle, config, |app: &mut App, changed| {
        app.config_changed |= changed
    })?;
    if let Some(notice) = notice {
        app.tui.show_notice(notice);
    }
    Ok(())
}

/// The window's chromes, accepted with whatever tables they have (see [`WINDOW_CHROMES`]).
pub(crate) fn chrome_checks() -> Vec<ChromeChecks> {
    fn accept(_: &Table) -> Vec<String> {
        Vec::new()
    }
    WINDOW_CHROMES
        .into_iter()
        .map(|name| ChromeChecks {
            name,
            check: accept,
            // Not used: in the terminal, `chrome.<action>` is checked against the terminal's.
            commands: &[],
        })
        .collect()
}

impl App {
    fn new(ping: calloop::ping::Ping, options: Options) -> Result<Self, String> {
        let mut terminal = Terminal::enter_stdout(OUTPUT_CAP)
            .map_err(|e| format!("cannot take the terminal: {e}"))?;
        // Before the probe, which waits for the terminal's answer: a `sig` that crashed while
        // it waited had no handler yet and left the terminal in the alternate screen.
        terminal
            .install_handlers()
            .map_err(|e| format!("cannot handle the terminal's signals: {e}"))?;
        terminal
            .probe(PROBE_DEADLINE)
            .map_err(|e| format!("cannot ask the terminal what it supports: {e}"))?;

        let paths = Paths::from_env();
        let mut registry = crate::engines::build();
        registry.use_experience(options.experience);
        let mut env = registry.environment(chrome_checks(), COLOR_NAMES);
        env.frontend = FrontendKind::Terminal;
        env.after_crash = options.after_crash.clone();
        // A configuration file that can't be used stops sig before anything starts.
        let config = persistence::startup_config(paths.config.as_deref(), &env)?;
        let servo_wake = ping.clone();
        registry.start_at_launch(&config, || EngineWaker::new(move || servo_wake.ping()));
        // Servo's logger, if it started; otherwise env_logger. Either writes to the log file.
        sighurt_runtime::registry::install_logger();
        let writer_wake = ping.clone();
        let (session_writer, writer_notice) =
            persistence::session_writer(paths.session.as_deref(), move || writer_wake.ping());
        let services_wake = ping.clone();
        let services = Services::new(move || services_wake.ping());
        let wake = std::sync::Arc::new(move || ping.ping());
        let settings = *config.tui();
        let layout = config.interface().terminal.clone();
        let commands = config.custom_commands();
        let mut session = Session::new(
            BrowserState::new(config, env.clone()),
            env,
            registry,
            services,
            paths,
            session_writer,
            Diagnostics::new(options.diagnostics),
            wake,
        );
        session.queue_mut().push_back(BrowserEvent::Start {
            session: None,
            open: options.open,
        });
        let size = terminal.size();
        let mut tui = Tui {
            grid: Grid::new(size.cols, size.rows),
            terminal,
            seat: SeatId::next(),
            settings,
            layout: layout.clone(),
            graphics: false,
            protocol: Protocol::None,
            placed: None,
            stale: false,
            passthrough: None,
            tmux_image: None,
            tmux_unclaimed: false,
            resend: false,
            tmux_stored: false,
            tmux_span: None,
            held_deletes: Vec::new(),
            image_written: None,
            image_queued: false,
            input_at: None,
            text_mode: false,
            typing_told: None,
            mode_override: None,
            text: TextPages::new(size.cols, page_area(size, &layout).rows),
            home: HomePage::new(),
            home_drawn: false,
            semantic_on: HashSet::new(),
            capture: PointerCapture::default(),
            releases: Vec::new(),
            page: page_area(size, &layout),
            metrics: empty_metrics(),
            metrics_due: false,
            targets: HashMap::new(),
            views: HashMap::new(),
            next_image: 1,
            editing: None,
            prompt: None,
            prompt_cover: 0,
            finding: false,
            find_sent: String::new(),
            searches: HashMap::new(),
            orphaned: HashSet::new(),
            find_events: Vec::new(),
            hint_layer: false,
            hint_seen: None,
            hint_basis: None,
            link_told: HashMap::new(),
            title_sent: None,
            in_tmux: tmux::inside(
                std::env::var_os("TERM").as_deref(),
                std::env::var_os("TMUX").as_deref(),
            ),
            shown_view: None,
            line_gen: 0,
            editing_fresh: false,
            active_url: String::new(),
            completed_for: None,
            ghost: None,
            line_error: None,
            history_seen: 0,
            notice: None,
            notice_first: None,
            page_text: false,
            presented_at: None,
            outstanding: None,
            failed_reads: Vec::new(),
            clipboard_out: None,
            control: Vec::new(),
            chrome_dirty: true,
            clear: false,
            cursor_shown: false,
            // The terminal's enter sequence turns the mouse on.
            mouse_on: true,
            outbound: None,
            left: false,
            commands,
        };
        tui.adopt(settings);
        if let Some(notice) = writer_notice {
            tui.show_notice(notice);
        }
        Ok(Self {
            tui,
            session,
            input: VecDeque::new(),
            readable: false,
            config_changed: false,
            signals: Vec::new(),
            writable: None,
            motion: None,
            motion_due: None,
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
                self.tui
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
        self.run_core();
    }

    /// Hands the queued events to the core. An address line they opened starts from the active
    /// tab's address as they left it, unless something was typed into it meanwhile.
    fn run_core(&mut self) {
        self.tui.active_url = active_url(self.session.core());
        self.flush_find();
        self.session.run_core(&mut self.tui);
        // A mode the core changed (`m`) ended a search: the stop goes in this turn.
        while self.flush_find() {
            self.session.run_core(&mut self.tui);
        }
        if std::mem::take(&mut self.tui.editing_fresh) {
            let url = active_url(self.session.core());
            if url != self.tui.active_url {
                self.tui.active_url = url;
                self.tui.open_address();
                self.tui.editing_fresh = false;
            }
        }
        // A view the core just hid: its captured buttons are released in this turn.
        if !self.tui.releases.is_empty() {
            self.flush_releases();
        }
        self.sync_prompt();
    }

    /// Takes the core's open prompt as this frontend's: opened, ended, or changed (a new id
    /// starts the input again). It runs after every turn of the core, so a key handled next
    /// is the prompt's.
    fn sync_prompt(&mut self) {
        let view = self.session.core().prompt();
        match (&mut self.tui.prompt, view) {
            (None, None) => {}
            (None, Some(view)) => {
                self.tui.prompt = Some(Open::new(view));
                self.tui.chrome_dirty = true;
            }
            (Some(_), None) => {
                self.tui.prompt = None;
                self.tui.chrome_dirty = true;
            }
            (Some(open), Some(view)) => {
                if open.view() != &view {
                    open.update(view);
                    self.tui.chrome_dirty = true;
                }
            }
        }
    }

    /// Queues for the core what the find field typed and what [`Tui::find_events`] holds.
    /// Returns whether there was anything.
    fn flush_find(&mut self) -> bool {
        let mut events = std::mem::take(&mut self.tui.find_events);
        events.extend(self.tui.find_query().map(BrowserEvent::Command));
        let any = !events.is_empty();
        self.session.queue_mut().extend(events);
        any
    }

    /// One iteration of the loop, after it woke. Returns whether work is left that shouldn't
    /// wait.
    fn iterate(&mut self) -> bool {
        self.session.diagnostics_mut().counters.iterations += 1;
        if self.tui.terminal.take_resumed() {
            self.resumed();
        }
        if self.tui.terminal.take_hangup() {
            self.signals.push(Request::Quit);
        }
        self.handle_signals();
        // The watch saw the file change.
        if std::mem::take(&mut self.config_changed) {
            self.reload_config();
        }
        if self
            .tui
            .notice_first
            .is_some_and(|until| until <= Instant::now())
        {
            self.tui.notice_first = None;
            self.tui.chrome_dirty = true;
        }
        if let Some((request, result)) = self.tui.expire_clipboard(Instant::now()) {
            self.session.clipboard_done(request, result);
            self.run_core();
        }
        let mut busy = true;
        for _ in 0..MAX_PASSES {
            let mut worked = self.drain_input();
            worked |= self.deliver_clipboard_failures();
            worked |= self.session.service_completions(&mut self.tui);
            self.sync_prompt();
            // sig://config's editor ended, which the watch misses for a linked target: read
            // the file in this pass, since nothing may wake the loop again.
            if self.session.take_config_edited() {
                self.reload_config();
                worked = true;
            }
            worked |= self.send_metrics();
            self.tui.active_url = active_url(self.session.core());
            worked |= self.session.pump(&mut self.tui);
            self.sync_prompt();
            // After the pump, which may have opened a view: nothing is drawn for it before the
            // engine is asked for its text.
            worked |= self.sync_semantics();
            worked |= self.sync_hints();
            worked |= self.sync_completion();
            // A focus a click, a new snapshot or a mode change moved.
            if self.tui.link_changes(self.session.queue_mut()) {
                self.run_core();
                worked = true;
            }
            // A snapshot that found the search anew, a mode change that ended it.
            if !self.tui.find_events.is_empty() {
                self.run_core();
                worked = true;
            }
            // Startup in text mode, a resize that loses images, a reload of `[tui] mode`.
            // `chrome_command` already told the core when `m` changed the mode.
            let mut typing = VecDeque::new();
            if self.tui.sync_typing(&mut typing) {
                self.session.queue_mut().extend(typing);
                self.run_core();
                worked = true;
            }
            worked |= self.write();
            if !worked {
                busy = false;
                break;
            }
            if self.session.has_quit() {
                break;
            }
        }
        self.session.write_due();
        if let Err(error) = self.tui.terminal.write_frame(&[]) {
            self.fail(format!("writing to the terminal failed: {error}"));
        }
        self.tui.note_drained();
        busy && !self.session.has_quit()
    }

    /// Asks the history what the address line's text completes to, when the text changed or the
    /// history forgot visits since it last asked (see the module's documentation). Returns
    /// whether the completion changed.
    fn sync_completion(&mut self) -> bool {
        let generation = self.session.history_generation();
        let forgot = std::mem::replace(&mut self.tui.history_seen, generation) != generation;
        let opened_with = self.tui.active_url.as_str();
        let editing = self.tui.editing.as_ref().filter(|_| !self.tui.finding);
        let wanted = editing.and_then(|editor| {
            let text = editor.text();
            let takes = editor.at_end()
                && !editor.selected()
                && !text.is_empty()
                && !text.trim_start().starts_with(':')
                && text != opened_with;
            takes.then(|| text.to_owned())
        });
        if wanted == self.tui.completed_for && !forgot {
            return false;
        }
        let ghost = wanted.as_ref().and_then(|text| {
            let found = self
                .session
                .complete(text)
                .into_iter()
                .map(|found| found.url);
            let mut found =
                found.filter(|url| history::suffix(text, url).is_some_and(|rest| !rest.is_empty()));
            Some((text.clone(), found.next()?))
        });
        self.tui.completed_for = wanted;
        let changed = ghost != self.tui.ghost;
        self.tui.ghost = ghost;
        self.tui.chrome_dirty |= changed;
        changed
    }

    /// Enables the terminal's write source while bytes are waiting, and disables it otherwise.
    fn watch_writes(&self, handle: &LoopHandle<'static, App>) {
        if let Some(token) = &self.writable {
            let _ = match self.tui.terminal.pending_len() {
                0 => handle.disable(token),
                _ => handle.enable(token),
            };
        }
    }

    /// How long the loop may sleep.
    fn timeout(&self) -> Option<Duration> {
        let now = Instant::now();
        let pump = match self.session.registry().next_pump() {
            Some(None) => return Some(Duration::ZERO),
            Some(Some(at)) => Some(at),
            None => None,
        };
        // A waiting frame needs its time and an empty output buffer, which the write source
        // wakes the loop for.
        let frame = self
            .tui
            .next_frame(now)
            .filter(|_| self.frame_waiting() && self.tui.terminal.pending_len() == 0);
        // A frame the engine already gave, or a hidden view's image, waits for the image
        // interval. Only a time still to come: one that has passed was handled in the pass.
        let image = match self.tui.holding() {
            true => self.tui.drop_due(),
            false => self.tui.image_due(now).filter(|_| self.image_waiting()),
        };
        let image = image.filter(|&at| at > now && self.tui.terminal.pending_len() == 0);
        let escape = self.tui.terminal.poll_timeout().map(|wait| now + wait);
        [
            pump,
            self.session.writes_due(),
            self.tui.notice_first,
            self.tui.clipboard_deadline(),
            self.motion_due.filter(|_| self.motion.is_some()),
            frame,
            image,
            escape,
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|at| at.saturating_duration_since(now))
    }

    /// The shown view has a frame the terminal could show.
    fn frame_waiting(&self) -> bool {
        let Some((view, target)) = self.shown() else {
            return false;
        };
        takes_frames(
            self.tui.graphics,
            self.tui.text_mode,
            self.tui.semantic_on.contains(&view),
        ) && self
            .tui
            .targets
            .get(&target)
            .is_some_and(|pixels| pixels.ready)
    }

    /// The page rows show images and the shown view has a frame for this layout that the
    /// terminal does not show yet.
    fn image_waiting(&self) -> bool {
        let Some((_, target)) = self.shown() else {
            return false;
        };
        self.tui.graphics
            && self.tui.targets.get(&target).is_some_and(|pixels| {
                !pixels.on_screen
                    && pixels
                        .handle
                        .with_frame(self.tui.metrics.epoch(), |_| ())
                        .is_some()
            })
    }

    /// The shown view's frame goes over the hidden view's picture (a sixel, or the kitty image
    /// through tmux) in this write: it is waiting, its time has come, and it is for the place
    /// and layout of the picture on the page rows.
    fn replaces_now(&self) -> bool {
        self.tui.protocol.written_over()
            && self
                .tui
                .image_due(Instant::now())
                .is_none_or(|at| at <= Instant::now())
            && self.tui.drop_due().is_none_or(|at| at <= Instant::now())
            && self.tui.placed.is_some_and(|(at, epoch, _)| {
                at == self.tui.image_place() && epoch == self.tui.metrics.epoch()
            })
            && self.image_waiting()
    }

    /// The shown view has no frame for this layout yet, and the page rows have nothing to
    /// say instead: a hidden view's picture stays until that frame comes (its engine wakes
    /// the loop with it), rather than the rows going blank in between.
    fn awaiting_first_frame(&self) -> bool {
        let Some((_, target)) = self.shown() else {
            return false;
        };
        self.tui.graphics
            && self.page_message().is_none()
            && self.tui.targets.get(&target).is_some_and(|pixels| {
                pixels
                    .handle
                    .with_frame(self.tui.metrics.epoch(), |_| ())
                    .is_none()
            })
    }

    /// `sig` can't go on: reports `error` and quits with a failure.
    fn fail(&mut self, error: String) {
        self.session.diagnostics_mut().error(error);
        self.session.set_quit(ExitCode::FAILURE);
    }

    fn handle_signals(&mut self) {
        for request in std::mem::take(&mut self.signals) {
            match request {
                Request::Report => report(&self.tui, &mut self.session, false),
                // SIGHUP comes as a quit from `sig`'s pipe before the terminal's handler is
                // installed, and from that handler's flag after.
                Request::Quit => {
                    self.session
                        .queue_mut()
                        .push_back(BrowserEvent::Command(Command::BrowserQuit));
                    self.run_core();
                }
            }
        }
    }

    /// SIGCONT entered the terminal again: what was waiting is dropped and everything is drawn
    /// again, mouse reporting as configured.
    fn resumed(&mut self) {
        // The span belonged to the screen `SIGCONT` already left.
        self.tui.outbound = None;
        self.tui.abort_output();
        self.tui.mouse_on = true;
        // The leave popped the title, and the enter pushed the terminal's own again.
        self.tui.title_sent = None;
        let settings = self.tui.settings;
        self.tui.adopt(settings);
        self.tui.redraw_all();
    }

    /// Reads the terminal if it woke the loop, and hands at most [`MAX_EVENTS`] events to the
    /// core, one at a time. Returns whether there were any.
    fn drain_input(&mut self) -> bool {
        // One read can hold more events than a pass handles. The terminal is read again only
        // once those are handled, so the queue stays within one read's bound.
        if self.input.is_empty() && std::mem::take(&mut self.readable) {
            match self.tui.terminal.read_events() {
                Ok(events) => self.input.extend(events),
                Err(error) => {
                    self.fail(format!("reading the terminal failed: {error}"));
                    return false;
                }
            }
        }
        if self.input.is_empty() {
            self.input.extend(self.tui.terminal.expire_if_due());
        }
        let now = Instant::now();
        let motion_due = self.motion.is_some() && self.motion_due.is_none_or(|due| due <= now);
        if motion_due {
            self.flush_motion(now);
            self.run_core();
        }
        let peaks = &mut self.session.diagnostics_mut().peaks;
        peaks.max_host_queue = peaks.max_host_queue.max(self.input.len() as u64);
        let count = self.input.len().min(MAX_EVENTS);
        for event in self.input.drain(..count).collect::<Vec<_>>() {
            self.event(event);
            self.run_core();
        }
        // Read again next pass, in case the terminal had more than one read took.
        self.readable |= count > 0;
        self.flush_releases();
        count > 0 || motion_due
    }

    /// Hands one terminal event on. Pointer motion is paced: one per [`MOTION_INTERVAL`], the
    /// latest kept meanwhile. Any other event first hands on the motion held before it, so the
    /// order is kept (a drag's last motion before its release).
    fn event(&mut self, event: TermEvent) {
        let now = Instant::now();
        if let TermEvent::Mouse(mouse) = &event {
            if mouse.motion && mouse.wheel.is_none() {
                if self.motion_due.is_some_and(|due| due > now) {
                    self.motion = Some(mouse.clone());
                    return;
                }
                self.motion = None;
                self.motion_due = Some(now + MOTION_INTERVAL);
                self.handle(event);
                return;
            }
        }
        self.flush_motion(now);
        self.handle(event);
    }

    /// Hands on the held pointer motion, if there is one, as of `now`.
    fn flush_motion(&mut self, now: Instant) {
        if let Some(mouse) = self.motion.take() {
            self.motion_due = Some(now + MOTION_INTERVAL);
            self.handle(TermEvent::Mouse(mouse));
        }
    }

    fn handle(&mut self, event: TermEvent) {
        let at = Instant::now();
        let seat = self.tui.seat;
        let keyboard = |kind| BrowserEvent::Keyboard {
            event: InputEvent { seat, kind },
            at,
        };
        // A pointer held when the terminal loses focus will not be released where we see it.
        if event == TermEvent::Focus(false) {
            self.tui.release_pointer(None);
        }
        if event == TermEvent::Focus(true) {
            self.tui.focus_in();
        }
        let event = match event {
            TermEvent::Clipboard(data) => {
                if let Some((request, result)) = self.tui.clipboard_reply(data) {
                    self.session.clipboard_done(request, result);
                }
                return;
            }
            TermEvent::Resize(_) => {
                // The queued bytes are the old layout's. A kitty upload already begun is ended
                // so the terminal does not wait for the rest of it.
                self.tui.abort_output();
                self.tui.relayout();
                return self.tui.redraw_all();
            }
            // A field being edited in text mode or an option being chosen has the keyboard: the
            // keymap never sees these, so typing `q` into a field is typing.
            TermEvent::Key(key) if self.tui.text.prompting() && self.tui.prompt.is_none() => {
                self.tui.chrome_dirty = true;
                for act in self.tui.text.prompt_key(&key) {
                    self.session.queue_mut().push_back(semantic_event(act, at));
                }
                return;
            }
            TermEvent::Key(key) => keyboard(InputKind::Key(key)),
            TermEvent::Focus(inside) => keyboard(InputKind::Focus(match inside {
                true => FocusEvent::Activated,
                false => FocusEvent::Deactivated,
            })),
            TermEvent::Paste(text) => match self.paste(text) {
                Some(event) => keyboard(event),
                None => return,
            },
            TermEvent::Mouse(mouse) => match self.mouse(mouse, at) {
                Some(event) => event,
                None => return,
            },
        };
        self.session.diagnostics_mut().counters.input_events += 1;
        self.session.queue_mut().push_back(event);
    }

    /// A pasted text: the address line's while it is open, the page's if it has a text field,
    /// and otherwise nobody's.
    fn paste(&mut self, mut text: String) -> Option<InputKind> {
        cut(&mut text, MAX_PASTE);
        // The question has the keyboard: a paste is its input's (a password's too).
        if let Some(open) = self.tui.prompt.as_mut() {
            let events = open.paste(&text);
            self.session.queue_mut().extend(events);
            self.tui.chrome_dirty = true;
            return None;
        }
        if self.tui.text.paste(&text) {
            self.tui.chrome_dirty = true;
            return None;
        }
        if let Some(editor) = &mut self.tui.editing {
            editor.paste(&text);
            self.tui.editing_fresh = false;
            self.tui.chrome_dirty = true;
            return None;
        }
        self.tui.page_text.then(|| {
            InputKind::TextInput(TextInputEvent {
                commit: Some(text),
                paste: true,
                ..TextInputEvent::default()
            })
        })
    }

    /// Mouse input, when `[tui] mouse` is on: the side buttons go to the core wherever they are
    /// (`[input.buttons]`), and the rest to the shown page while over its rows, as positions on
    /// it. The chrome's rows take no mouse input: they show no tab list to click.
    fn mouse(&mut self, mouse: MouseEvent, at: Instant) -> Option<BrowserEvent> {
        if !self.tui.settings.mouse {
            return None;
        }
        let point = self.page_point(&mouse);
        let view = point.and(self.shown()).map(|(view, _)| view);
        let modifiers = mouse.modifiers;
        let seat = self.tui.seat;
        let pointer = |kind| InputEvent {
            seat,
            kind: InputKind::Pointer(kind),
        };
        if let (Some(button @ (PointerButton::Back | PointerButton::Forward)), None, false) =
            (mouse.button, mouse.wheel, mouse.motion)
        {
            let event = pointer(PointerEvent::Button {
                button,
                state: mouse.state,
                position: point.unwrap_or_default(),
                modifiers,
            });
            return Some(BrowserEvent::Button { view, event, at });
        }
        // The prompt's rows are drawn over the page: they take every mouse event over them, and
        // a left press on a choice picks it.
        if let Some(open) = &self.tui.prompt {
            let press = mouse.state == ButtonState::Pressed
                && mouse.button == Some(PointerButton::Left)
                && !mouse.motion
                && mouse.wheel.is_none();
            if let Click::Inside(pick) = open.click(mouse.column, mouse.row, press) {
                return pick;
            }
        }
        if let Some(event) = self.home_mouse(&mouse) {
            return event;
        }
        if self.tui.text_mode {
            return self.text_mouse(&mouse, at);
        }
        // A button pressed over the page owns the pointer until it is released, wherever the
        // pointer goes: the engine would otherwise stay in a drag.
        if mouse.wheel.is_none() {
            if let Some(captured) = self.tui.capture.held() {
                if !self.session.views().contains_key(&captured) {
                    self.tui.capture.forget(captured);
                } else if let Some((captured, held)) =
                    self.tui
                        .capture
                        .route(mouse.button, mouse.motion, mouse.state)
                {
                    let position = self.page_offset(&mouse)?;
                    self.tui.capture.moved(position);
                    let kind = if mouse.motion {
                        PointerEvent::Motion {
                            position,
                            modifiers,
                        }
                    } else {
                        PointerEvent::Button {
                            button: held,
                            state: mouse.state,
                            position,
                            modifiers,
                        }
                    };
                    let event = pointer(kind);
                    return Some(BrowserEvent::Pointer {
                        view: captured,
                        event,
                        at,
                    });
                }
            }
        }
        let (view, position) = (view?, point?);
        self.tui.capture.moved(position);
        let kind = if let Some(wheel) = mouse.wheel {
            let (x, y) = match wheel {
                Wheel::Up => (0, -120),
                Wheel::Down => (0, 120),
                Wheel::Left => (-120, 0),
                Wheel::Right => (120, 0),
            };
            PointerEvent::Scroll {
                delta: ScrollDelta::Wheel { x, y },
                position,
                modifiers,
            }
        } else if mouse.motion {
            PointerEvent::Motion {
                position,
                modifiers,
            }
        } else {
            let button = mouse.button?;
            if mouse.state == ButtonState::Pressed {
                self.tui.capture.press(view, button);
            }
            PointerEvent::Button {
                button,
                state: mouse.state,
                position,
                modifiers,
            }
        };
        let event = pointer(kind);
        Some(BrowserEvent::Pointer { view, event, at })
    }

    /// Sends the releases of pointer captures the frontend ended (see [`Tui::release_pointer`]).
    fn flush_releases(&mut self) {
        let releases = std::mem::take(&mut self.tui.releases);
        let (seat, at) = (self.tui.seat, Instant::now());
        for release in releases {
            let event = InputEvent {
                seat,
                kind: InputKind::Pointer(PointerEvent::Button {
                    button: release.button,
                    state: ButtonState::Released,
                    position: release.position,
                    modifiers: Default::default(),
                }),
            };
            let view = release.view;
            self.session
                .queue_mut()
                .push_back(BrowserEvent::PointerRelease { view, event, at });
        }
        self.run_core();
    }

    /// Text mode's mouse: the wheel scrolls the page, a left press focuses and activates the
    /// link or control under it. Side buttons were the core's already.
    fn text_mouse(&mut self, mouse: &MouseEvent, at: Instant) -> Option<BrowserEvent> {
        let (view, _) = self.shown()?;
        let page = self.tui.page;
        let inside =
            (page.row..page.row + page.rows).contains(&mouse.row) && mouse.column < page.cols;
        if !inside || !self.tui.semantic_on.contains(&view) || self.tui.text.prompting() {
            return None;
        }
        if let Some(wheel) = mouse.wheel {
            let lines = match wheel {
                Wheel::Up => -WHEEL_LINES,
                Wheel::Down => WHEEL_LINES,
                Wheel::Left | Wheel::Right => 0,
            };
            self.tui.text.wheel(view, lines);
            self.tui.chrome_dirty = true;
            return None;
        }
        if mouse.motion
            || mouse.state != ButtonState::Pressed
            || mouse.button != Some(PointerButton::Left)
        {
            return None;
        }
        self.tui.chrome_dirty = true;
        // A click in the page's text while a prompt is open gives the page the keyboard, which
        // ends the prompt, as a click in the page does in graphics mode; it acts on nothing.
        if self.tui.prompt.is_some() {
            return Some(BrowserEvent::Focus(KeyboardFocus::Page));
        }
        let act = self.tui.text.click(
            view,
            mouse.column,
            mouse.row - page.row,
            self.session.core().page_takes_text(),
        )?;
        Some(semantic_event(act, at))
    }

    /// Where the mouse's cell is relative to the page's top-left, in pixels, also when it is off
    /// the page.
    fn page_offset(&self, mouse: &MouseEvent) -> Option<SurfacePoint> {
        let size = self.tui.terminal.size();
        let page = PageCells {
            column: 0,
            row: self.tui.page.row,
            columns: self.tui.page.cols,
            rows: self.tui.page.rows,
        };
        let cell = CellPixels {
            width: size.cell_width,
            height: size.cell_height,
        };
        let (x, y) = cell_to_page_offset(mouse.column, mouse.row, page, cell)?;
        Some(SurfacePoint {
            x: x as f64,
            y: y as f64,
        })
    }

    /// Asks the engines for page content where text mode shows it (the shown view, if its
    /// engine has it), and stops where it no longer does. Returns whether it changed any.
    fn sync_semantics(&mut self) -> bool {
        let views = self.session.views();
        self.tui.semantic_on.retain(|view| views.contains_key(view));
        // Only a visible view in text mode wants its text, so only the views asked before and
        // the visible ones can change: hidden tabs cost nothing here.
        let wants: Vec<(ViewId, bool)> = views
            .iter()
            .filter(|(view, entry)| {
                (self.tui.text_mode && entry.visible) || self.tui.semantic_on.contains(view)
            })
            .map(|(&view, entry)| {
                let has = self
                    .session
                    .registry()
                    .engine(&entry.engine)
                    .is_some_and(|engine| engine.capabilities.semantics);
                (view, self.tui.text_mode && entry.visible && has)
            })
            .collect();
        let mut changed = false;
        for (view, want) in wants {
            if want == self.tui.semantic_on.contains(&view) {
                continue;
            }
            self.session.set_semantics(view, want);
            if want {
                self.tui.semantic_on.insert(view);
            } else {
                self.tui.semantic_on.remove(&view);
                self.tui.text.forget(view);
            }
            self.tui.chrome_dirty = true;
            changed = true;
        }
        changed
    }

    /// Where on the page the mouse's cell is, in the page's pixels.
    fn page_point(&self, mouse: &MouseEvent) -> Option<SurfacePoint> {
        let size = self.tui.terminal.size();
        let page = PageCells {
            column: 0,
            row: self.tui.page.row,
            columns: self.tui.page.cols,
            rows: self.tui.page.rows,
        };
        let cell = CellPixels {
            width: size.cell_width,
            height: size.cell_height,
        };
        let (x, y) = cell_to_page_pixel(mouse.column, mouse.row, page, cell)?;
        Some(SurfacePoint {
            x: f64::from(x),
            y: f64::from(y),
        })
    }

    /// The shown view and its target.
    fn shown(&self) -> Option<(ViewId, TargetId)> {
        self.session
            .shown_view()
            .map(|(view, entry)| (view, entry.target))
    }

    /// Answers clipboard reads that failed before a query was sent, and hands those answers to
    /// the core in this pass.
    fn deliver_clipboard_failures(&mut self) -> bool {
        let failed = std::mem::take(&mut self.tui.failed_reads);
        let worked = !failed.is_empty();
        for (request, error) in failed {
            self.session.clipboard_done(request, Err(error));
        }
        if worked {
            self.run_core();
        }
        worked
    }

    /// Gives every view the page area's metrics, if they changed.
    fn send_metrics(&mut self) -> bool {
        if !std::mem::take(&mut self.tui.metrics_due) {
            return false;
        }
        let metrics = self.tui.metrics;
        for pixels in self.tui.targets.values_mut() {
            pixels.handle.set_metrics(metrics);
            pixels.ready = false;
            pixels.on_screen = false;
        }
        let views: Vec<ViewId> = self.session.views().keys().copied().collect();
        for &view in &views {
            self.session
                .engine_command(view, EngineCommand::SetMetrics(metrics), false);
        }
        !views.is_empty()
    }

    /// Writes what changed: a clipboard sequence on its own, then control bytes, the chrome,
    /// and at most one page frame. Nothing new goes out while bytes are still waiting, except
    /// a clipboard write replacing one that has not started. Returns whether it wrote.
    /// Appends `OSC 2` to `out` if the shown tab's title changed since the last one written,
    /// where a title is written at all ([`Tui::titled`]). Nothing is redrawn for it. tmux takes
    /// the pane title from the same plain sequence.
    fn write_title(&mut self, out: &mut Vec<u8>) {
        if !self.tui.titled() {
            return;
        }
        let core = self.session.core();
        let shown = core.tabs().nth(core.active());
        let page = shown.as_ref().and_then(|tab| tab.page_title).unwrap_or("");
        let title = window_title(page);
        if self.tui.title_sent.as_deref() != Some(title.as_str()) {
            out.extend_from_slice(b"\x1b]2;");
            out.extend_from_slice(title.as_bytes());
            out.extend_from_slice(b"\x1b\\");
            self.tui.title_sent = Some(title);
        }
    }

    fn write(&mut self) -> bool {
        // What the terminal takes now of what was waiting.
        if let Err(error) = self.tui.terminal.write_frame(&[]) {
            self.fail(format!("writing to the terminal failed: {error}"));
        }
        self.tui.note_drained();
        if self.tui.terminal.pending_len() == 0 {
            self.tui.outbound = None;
        }
        let mut wrote = false;
        if let Some(osc) = self.tui.clipboard_out.take() {
            match self.tui.terminal.write_reliable(&osc) {
                Ok(true) => wrote = true,
                // The queue is busy with something else, or this does not fit. Leave it
                // unsent. An oversized sequence was refused before it was stored here.
                Ok(false) => self.tui.clipboard_out = Some(osc),
                Err(error) => {
                    self.tui.clipboard_out = Some(osc);
                    self.fail(format!("writing to the terminal failed: {error}"));
                }
            }
        }
        if self.tui.terminal.pending_len() > 0 {
            return wrote;
        }
        let mut out = std::mem::take(&mut self.tui.control);
        self.write_title(&mut out);
        if std::mem::take(&mut self.tui.clear) {
            out.extend_from_slice(b"\x1b[H\x1b[2J");
            // Also when the images were just turned off.
            if self.tui.terminal.capabilities().kitty_graphics_ok == Some(true) {
                out.extend_from_slice(kitty::DELETE_ALL);
            }
            if std::mem::take(&mut self.tui.tmux_stored) {
                out.extend(self.tui.tmux_delete());
            }
            let size = self.tui.terminal.size();
            self.tui.grid = Grid::new(size.cols, size.rows);
            self.tui.cursor_shown = false;
            self.tui.chrome_dirty = true;
            for pixels in self.tui.targets.values_mut() {
                pixels.on_screen = false;
                pixels.on_rows = false;
            }
            self.tui.forget_placed();
            self.tui.stale = false;
            // Deleted with all the others.
            self.tui.held_deletes.clear();
        }
        // A hidden view's image stays until the last image's frame interval is over: Rio frees
        // an image's GPU texture as soon as it is deleted or covered, and lost its device when
        // that came a moment after the upload (tabs switched at key repeat, decision 133).
        // While the shown view has no frame yet and the rows have nothing to say, the old
        // picture stays: its frame goes over it when it comes, with no blank in between.
        let due = self.tui.drop_due().is_none_or(|at| at <= Instant::now())
            && !self.awaiting_first_frame();
        if due {
            let deletes = std::mem::take(&mut self.tui.held_deletes);
            // What the page rows show instead (home) is drawn now that the image goes.
            self.tui.chrome_dirty |= !deletes.is_empty();
            for image in deletes {
                out.extend(kitty::delete(image));
            }
            // The shown view's frame goes over a hidden view's sixel in this write if it can
            // (no blank: under tmux a blank is a black flash); otherwise the rows are blanked
            // now, before the chrome.
            if self.tui.stale && !self.replaces_now() {
                self.tui.stale = false;
                self.tui.blank_placed(&mut out);
            }
        }
        if std::mem::take(&mut self.tui.chrome_dirty) {
            self.draw_chrome(&mut out);
        }
        self.frame(&mut out);
        // The frame did not go over it after all (it failed, or was not presented): the next
        // pass blanks the rows, and draws the chrome again for its cursor.
        if due && std::mem::take(&mut self.tui.stale) {
            let mut blank = std::mem::take(&mut self.tui.control);
            self.tui.blank_placed(&mut blank);
            self.tui.control = blank;
            self.tui.chrome_dirty = true;
            wrote = true;
        }
        if out.is_empty() {
            return wrote;
        }
        if let Err(error) = self.tui.terminal.write_frame(&out) {
            self.fail(format!("writing to the terminal failed: {error}"));
        }
        self.tui.note_outbound(&out);
        self.tui.note_drained();
        true
    }

    /// Draws the chrome and the page rows' message into the grid, and the difference into
    /// `out`, with the cursor at the address line's while it is open.
    fn draw_chrome(&mut self, out: &mut Vec<u8>) {
        self.session.diagnostics_mut().counters.chrome_paints += 1;
        let mut state = self.chrome_state();
        state.contain();
        let area = state.draw_tree(&mut self.tui.grid, &self.tui.layout);
        self.tui.page = area;
        let message = self.page_message();
        for row in area.row..area.row + area.rows {
            self.tui.grid.clear_row(row);
        }
        if let Some(message) = &message {
            let message = crate::sanitize::sanitize(message);
            let width = unicode_width::UnicodeWidthStr::width(message.as_str());
            let column = usize::from(area.cols).saturating_sub(width) / 2;
            let row = area.row + area.rows / 2;
            if area.rows > 0 {
                let (fg, bg) = (Color::Default, Color::Default);
                let column = u16::try_from(column).unwrap_or(0);
                self.tui
                    .grid
                    .put_text(column, row, &message, fg, bg, Attrs::default());
            }
        }
        // Home is drawn once a hidden view's picture may go (decision 133): until then the rows
        // keep it, and the loop wakes to blank it and draw home.
        let held = self.tui.holding() && self.tui.drop_due().is_some_and(|at| at > Instant::now());
        self.tui.home_drawn = message.is_none() && !held && self.shows_home();
        if self.tui.home_drawn {
            self.draw_home(area);
        }
        if message.is_some() || self.tui.text_mode || self.tui.home_drawn {
            // The page rows hold text now, not the picture. Through tmux the picture is its
            // placeholder cells, which only spaces take away; a sixel goes when text is written
            // on it.
            if self.tui.protocol == Protocol::KittyTmux && self.tui.placed.is_some() {
                self.tui.blank_placed(out);
            }
            self.tui.forget_placed();
        }
        let mut cursor = area.cursor;
        if self.tui.text_mode {
            if let Some((view, _)) = self.shown() {
                let text_area = Area {
                    col: 0,
                    row: area.row,
                    cols: area.cols,
                    rows: area.rows,
                };
                let edit = self.tui.text.draw(view, &mut self.tui.grid, text_area);
                cursor = cursor.or(edit.map(|(column, row)| CellCursor { column, row }));
            }
        }
        if message.is_none() && !self.tui.home_drawn {
            let badges = self.hint_badges(area);
            hints::draw(&mut self.tui.grid, &badges, 0, area.row);
        }
        // The prompt goes last, over the bottom of the page rows and any hint badge (a picture is
        // cut above it).
        let mut covered = 0;
        if let Some(open) = self.tui.prompt.as_mut() {
            let drawn = open.draw(&mut self.tui.grid, area);
            covered = drawn.rows;
            cursor = drawn.cursor.map(|(column, row)| CellCursor { column, row });
        }
        if covered != self.tui.prompt_cover {
            self.tui.prompt_cover = covered;
            // The picture goes again, cut or whole as the prompt now leaves it.
            for pixels in self.tui.targets.values_mut() {
                pixels.on_screen = false;
            }
        }
        out.extend(self.tui.grid.diff());
        match cursor {
            Some(cursor) => {
                let (row, column) = (cursor.row + 1, cursor.column + 1);
                out.extend(format!("\x1b[{row};{column}H\x1b[?25h").into_bytes());
                self.tui.grid.forget_cursor();
                self.tui.cursor_shown = true;
            }
            None if self.tui.cursor_shown => {
                out.extend_from_slice(b"\x1b[?25l");
                self.tui.cursor_shown = false;
            }
            None => {}
        }
    }

    /// The labels of hint mode as badges for the page rows `area`: the matching ones, once
    /// the answer came, for the shown view, in the units of whoever answered. Text mode draws
    /// its own answer and graphics mode an engine's; the other mix (the mode changed since) is
    /// drawn as nothing.
    fn hint_badges(&self, area: PageArea) -> Vec<hints::Badge> {
        let Some(hints) = self.session.core().hints() else {
            return Vec::new();
        };
        if self.shown().map(|(view, _)| view) != Some(hints.view()) {
            return Vec::new();
        }
        let pixels = match hints.source() {
            Some(HintSource::Frontend) if self.tui.text_mode => None,
            Some(HintSource::Engine) if self.tui.graphics && !self.tui.text_mode => {
                let rect = self.tui.metrics.rect();
                Some((rect.width, rect.height))
            }
            _ => return Vec::new(),
        };
        hints::badges(
            hints
                .matching()
                .map(|label| (label.text.as_str(), label.target.rect)),
            hints.typed().chars().count(),
            pixels,
            (area.cols, area.rows),
        )
    }

    /// Follows hint mode: redraws the chrome when its labels changed, puts the page picture
    /// under or back over the labels when they come and go, and ends hint mode
    /// (`PageAreaChanged`) when the page rows, the page target, the mode or text mode's scroll
    /// changed, since the labels no longer sit on their targets. Returns whether it did
    /// anything.
    fn sync_hints(&mut self) -> bool {
        let state = self.session.core().hints().and_then(|h| {
            Some((
                h.view(),
                h.source()?,
                h.typed().to_owned(),
                h.matching().count(),
            ))
        });
        let seen = state
            .as_ref()
            .map(|(view, _, typed, count)| (*view, typed.clone(), *count));
        let mut worked = false;
        if seen != self.tui.hint_seen {
            self.tui.hint_seen = seen;
            self.tui.chrome_dirty = true;
        }
        let layer = state.as_ref().is_some_and(|(_, source, ..)| {
            *source == HintSource::Engine && self.tui.graphics && !self.tui.text_mode
        });
        if layer != self.tui.hint_layer {
            self.tui.hint_layer = layer;
            self.tui.chrome_dirty = true;
            // The picture is sent again: kitty's below the labels' cells, or, when they are
            // gone, as it was. A sixel is written over the cells the labels were in, and the
            // placeholder cells of kitty through tmux were written over by them.
            if let Some((_, target)) = self.shown() {
                if let Some(pixels) = self.tui.targets.get_mut(&target) {
                    pixels.on_screen = false;
                }
            }
            if !layer {
                match self.tui.protocol {
                    Protocol::Sixel => self.tui.resend = true,
                    Protocol::KittyTmux => self.tui.forget_placed(),
                    Protocol::Kitty | Protocol::None => {}
                }
            }
            worked = true;
        }
        let Some((view, ..)) = state else {
            self.tui.hint_basis = None;
            return worked;
        };
        let rect = self.tui.metrics.rect();
        let page = self.tui.page;
        let basis = HintBasis {
            view,
            page: (page.row, page.rows, page.cols),
            pixels: (rect.width, rect.height),
            text: self.tui.text_mode,
            scroll: self.tui.text.place(view).map(|(scroll, _)| scroll),
        };
        match self.tui.hint_basis.replace(basis) {
            Some(before) if before != basis => {
                self.session
                    .queue_mut()
                    .push_back(BrowserEvent::PageAreaChanged);
                self.run_core();
                true
            }
            _ => worked,
        }
    }

    /// Whether the active tab shows `sig://home`, with no error to say instead.
    fn shows_home(&self) -> bool {
        let core = self.session.core();
        core.tabs().nth(core.active()).is_some_and(|tab| {
            tab.error.is_none() && matches!(tab.content, Content::Internal(url) if is_home(url))
        })
    }

    /// Draws home into the page rows `area`, laid out again only when what it says or the rows'
    /// size changed.
    fn draw_home(&mut self, area: PageArea) {
        let (cols, rows) = (area.cols, area.rows);
        // Built anew only when something it says changed (`Session::home`).
        self.session.home();
        let generation = self.session.home_generation();
        if !self.tui.home.is(generation, cols, rows) {
            let home = self.session.home();
            self.tui.home.lay_out(home, generation, cols, rows);
        }
        let area = Area {
            col: 0,
            row: area.row,
            cols,
            rows,
        };
        self.tui.home.draw(&mut self.tui.grid, area);
    }

    /// The mouse over the page rows while they show home: the wheel scrolls it, a left press
    /// queues `BrowserEvent::ChromePagePress`, and one on a link opens its address. `None` when
    /// home is not shown or the mouse is elsewhere.
    fn home_mouse(&mut self, mouse: &MouseEvent) -> Option<Option<BrowserEvent>> {
        let page = self.tui.page;
        let inside =
            (page.row..page.row + page.rows).contains(&mouse.row) && mouse.column < page.cols;
        if !self.tui.home_drawn || !inside {
            return None;
        }
        if let Some(wheel) = mouse.wheel {
            let lines = match wheel {
                Wheel::Up => -WHEEL_LINES,
                Wheel::Down => WHEEL_LINES,
                Wheel::Left | Wheel::Right => 0,
            };
            self.tui.home.wheel(lines);
            self.tui.chrome_dirty = true;
            return Some(None);
        }
        let press = !mouse.motion
            && mouse.state == ButtonState::Pressed
            && mouse.button == Some(PointerButton::Left);
        if !press {
            return Some(None);
        }
        self.tui.chrome_dirty = true;
        // The user took the page, on a link or not (it lifts the input hold): before the link's
        // command, which the caller queues after this.
        self.session
            .queue_mut()
            .push_back(BrowserEvent::ChromePagePress);
        let url = self.tui.home.click(mouse.column, mouse.row - page.row);
        Some(url.map(|url| BrowserEvent::Command(Command::PageOpen(url))))
    }

    /// What the page rows say instead of showing an image, if anything.
    fn page_message(&self) -> Option<String> {
        enum Kind {
            Blank,
            /// The home page: nothing to say.
            Home,
            /// A `sig:` address that names no page.
            Internal,
            /// One of sig's own pages: a view, drawn.
            Page,
            View,
        }
        let (kind, error, loading) = {
            let core = self.session.core();
            let tab = core.tabs().nth(core.active())?;
            let error = tab.error.map(error_line);
            let loading = match (tab.loading, tab.requested) {
                (true, Some(url)) => Some(url.chars().take(MESSAGE_URL).collect::<String>()),
                _ => None,
            };
            let kind = match tab.content {
                Content::Blank => Kind::Blank,
                Content::Internal(url) if is_home(url) => Kind::Home,
                Content::Internal(_) => Kind::Internal,
                Content::View(view) if core.view(view).is_some_and(|v| v.page().is_some()) => {
                    Kind::Page
                }
                Content::View(_) => Kind::View,
            };
            (kind, error, loading)
        };
        match kind {
            Kind::Blank => match (error, loading) {
                (Some(error), _) => Some(error),
                // A new tab's first page, until it has something to show.
                (None, Some(url)) => Some(format!("Loading {url}…")),
                (None, None) => None,
            },
            Kind::Home => error,
            Kind::Internal => Some(error.unwrap_or_else(|| NO_SUCH_PAGE.into())),
            // sig's own pages are drawn: they have no text mode.
            Kind::Page if self.tui.text_mode && self.tui.images_possible() => {
                Some(error.unwrap_or_else(|| {
                    format!("{PAGE_HAS_NO_TEXT} {} shows graphics", self.graphics_keys())
                }))
            }
            Kind::Page if !self.tui.images_possible() => {
                Some(error.unwrap_or_else(|| PAGE_NEEDS_GRAPHICS.into()))
            }
            Kind::Page if self.shown_has_frame() => None,
            Kind::Page => error,
            // The page's text covers these rows once its first snapshot is in.
            Kind::View if self.tui.text_mode => {
                let view = self.shown().map(|(view, _)| view)?;
                if self.tui.text.has(view) {
                    return None;
                }
                let reading = self.tui.semantic_on.contains(&view);
                Some(error.unwrap_or_else(|| if reading { READING } else { NO_SEMANTICS }.into()))
            }
            // A frame covers these rows. With none, they would be empty: say what failed.
            Kind::View if self.tui.graphics && self.shown_has_frame() => None,
            Kind::View if self.tui.graphics => error,
            Kind::View => Some(error.unwrap_or_else(|| {
                match self.tui.images_possible() {
                    true => TOO_BIG,
                    false => NO_GRAPHICS,
                }
                .into()
            })),
        }
    }

    /// The keys the keymap in use binds to showing graphics (`chrome.toggle-mode` or
    /// `chrome.graphics-mode`), its first mode's first; the command to type in the address
    /// line when it binds none.
    fn graphics_keys(&self) -> String {
        let shows = |action: &str| matches!(action, "chrome.toggle-mode" | "chrome.graphics-mode");
        self.session
            .core()
            .describe_keys()
            .into_iter()
            .find(|binding| shows(&binding.action))
            .map_or_else(|| ":chrome.graphics-mode".into(), |binding| binding.keys)
    }

    /// Whether the shown view has a frame for this layout, so the page rows are not empty.
    fn shown_has_frame(&self) -> bool {
        let Some((_, target)) = self.shown() else {
            return false;
        };
        let Some(pixels) = self.tui.targets.get(&target) else {
            return false;
        };
        pixels
            .handle
            .with_frame(self.tui.metrics.epoch(), |_| ())
            .is_some()
    }

    /// The chrome's lines, from the same facts the window's snapshot has. Contained by the
    /// caller. The top line draws only the active tab, so only its title, address and engine
    /// are copied, and only as many characters as the line could show (an address may be
    /// 2 MiB); the other tabs are counted.
    fn chrome_state(&self) -> ChromeState {
        let core = self.session.core();
        let active = core.active();
        let room = usize::from(self.tui.terminal.size().cols).saturating_mul(4);
        // Only the active tab's line says more than whether it loads: no other tab's summary
        // is made, so a draw does not cost more with every tab open in the background.
        let tabs = (0..core.tabs().len())
            .map(
                |index| match (index == active).then(|| core.tabs().nth(index)).flatten() {
                    Some(tab) => TabLine {
                        engine: tab_engine(core, &tab).map(str::to_owned),
                        title: tab.title.chars().take(room).collect(),
                        // What it is loading until something commits: a new tab's first page.
                        url: tab
                            .url
                            .or(tab.requested)
                            .unwrap_or_default()
                            .chars()
                            .take(room)
                            .collect(),
                        loading: tab.loading,
                    },
                    None => TabLine {
                        title: String::new(),
                        url: String::new(),
                        loading: core.tab_loading(index),
                        engine: None,
                    },
                },
            )
            .collect();
        let error_text = core
            .tabs()
            .nth(active)
            .and_then(|tab| tab_error(&tab).map(error_line));
        let status = core.tabs().nth(active).and_then(|tab| {
            status_line(
                self.tui.notice.as_deref(),
                self.tui.notice_first.is_some(),
                tab.status,
                error_text.as_deref(),
            )
        });
        let (notice, status) = match status {
            Some(("notice", text)) => (Some(text.to_owned()), None),
            other => (None, other.map(|(_, text)| text.to_owned())),
        };
        let find = core.tabs().nth(active).and_then(|tab| {
            let engine = tab_engine(core, &tab);
            tab.find
                .and_then(|find| find_indicator(find, engine, self.tui.finding))
        });
        ChromeState {
            tabs,
            active,
            // The prompt has the keyboard (the core moved it to the chrome): the line is not
            // drawn as the one editing.
            address_editing: self
                .tui
                .editing
                .clone()
                .filter(|_| self.tui.prompt.is_none()),
            address_ghost: self
                .tui
                .ghost_suffix()
                .filter(|_| self.tui.prompt.is_none())
                .map(str::to_owned),
            finding: self.tui.finding,
            find,
            error: self.tui.line_error().map(str::to_owned),
            mode_label: match self.tui.text_mode {
                true => MODE_TEXT,
                false => MODE_GRAPHICS,
            }
            .into(),
            keymap_indicator: core.keymap_indicator().map(str::to_owned),
            notice,
            status,
            labels: core.labels().to_vec(),
        }
    }

    /// Presents the shown view if its engine has a new frame and its time has come, or sends
    /// its last frame again if the screen lost it, as an image into `out`.
    fn frame(&mut self, out: &mut Vec<u8>) {
        let Some((view, target)) = self.shown() else {
            return;
        };
        let metrics = self.tui.metrics;
        let page = self.tui.image_page();
        let protocol = self.tui.protocol;
        let (cell_width, cell_height) = {
            let size = self.tui.terminal.size();
            (size.cell_width, size.cell_height)
        };
        let takes = takes_frames(
            self.tui.graphics,
            self.tui.text_mode,
            self.tui.semantic_on.contains(&view),
        );
        let now = Instant::now();
        let frame_due = self.tui.next_frame(now).is_none_or(|at| at <= now);
        let image_later = self.tui.image_due(now).is_some_and(|at| at > now);
        let Some(pixels) = self.tui.targets.get_mut(&target).filter(|_| takes) else {
            return;
        };
        if pixels.ready && frame_due {
            pixels.ready = false;
            pixels.permits += 1;
            let permit = TermPermit {
                epoch: metrics.epoch(),
                size: metrics.buffer(),
            };
            let outcome = self.session.present(view, permit, metrics.buffer());
            let Some(pixels) = self.tui.targets.get_mut(&target) else {
                return;
            };
            match outcome {
                Some(Ok(PresentOutcome::Submitted)) => {
                    pixels.presented += 1;
                    pixels.on_screen = false;
                    self.tui.presented_at = Some(now);
                }
                Some(Ok(PresentOutcome::NotReady | PresentOutcome::Unchanged)) => {}
                // The session counted and logged it.
                Some(Err(_)) | None => {
                    pixels.dropped += 1;
                    self.session.diagnostics_mut().counters.frames_dropped += 1;
                    return;
                }
            }
        }
        // At most one image per frame interval, a frame sent again (a tab shown) included, and
        // a hidden view's image is not deleted or written over before [`Tui::drop_due`]: the
        // terminal uploads each image to its GPU, and Rio lost its Vulkan device while tabs
        // were switched at key repeat (decision 133). The loop wakes for it ([`App::timeout`]).
        let held = self.tui.holding() && self.tui.drop_due().is_some_and(|at| at > now);
        let tmux_image = match self.tui.protocol {
            Protocol::KittyTmux => self.tui.tmux_image(),
            _ => 0,
        };
        let Some(pixels) = self.tui.targets.get_mut(&target) else {
            return;
        };
        // Text mode takes the frame and shows none of it.
        if pixels.on_screen || !self.tui.graphics {
            return;
        }
        if held || image_later {
            return;
        }
        let place = page_place(page);
        if page.rows == 0 {
            // The prompt covers every page row: no picture, and none left under it (kitty's
            // draws above text; a sixel or the placeholder cells are written over by the
            // prompt's text).
            match protocol {
                Protocol::Kitty => out.extend(kitty::delete(pixels.image)),
                Protocol::KittyTmux => out.extend(kitty::wrap_tmux(&kitty::delete(tmux_image))),
                Protocol::Sixel | Protocol::None => {}
            }
            self.tui.placed = None;
            pixels.on_screen = true;
            return;
        }
        // A sixel for the place and layout of the one on the page rows goes over it as it
        // is. Blanking first would make tmux free its stored image and redraw the pane, which
        // shows the rows black until the new image has arrived: a flicker on every frame.
        // tmux keeps the images written over each other (at most 20 in all, the oldest
        // freed) and draws them in order when it redraws the pane, the newest last.
        let placed = self.tui.placed;
        let replaces = placed.is_some_and(|(at, epoch, _)| at == place && epoch == metrics.epoch());
        // The blank and its synchronized update sit outside the encoder, so the image
        // itself still has to fit in what remains of the output cap.
        let mut prefix = Vec::new();
        if protocol == Protocol::Sixel && !replaces {
            prefix.extend_from_slice(SYNC_BEGIN);
            blank_page(&mut prefix, page);
            prefix.extend_from_slice(SYNC_END);
        }
        // Through tmux, a new layout's image is followed by its placeholder cells, which show
        // it: written once, over every page cell, in a synchronized update after the image (the
        // image is in the outer terminal by then, and the cells appear at once). The page's
        // later frames go into the same image and touch no cell.
        let mut suffix = Vec::new();
        if protocol == Protocol::KittyTmux && !replaces {
            match kitty::placeholders(tmux_image, place) {
                Ok(cells) => {
                    suffix.extend_from_slice(SYNC_BEGIN);
                    suffix.extend(cells);
                    suffix.extend_from_slice(SYNC_END);
                }
                Err(error) => {
                    let diag = self.session.diagnostics_mut();
                    diag.counters.frames_dropped += 1;
                    diag.error(format!("a page frame was not sent: {error}"));
                    pixels.dropped += 1;
                    pixels.on_screen = true;
                    return;
                }
            }
        }
        let max = OUTPUT_CAP
            .saturating_sub(out.len())
            .saturating_sub(prefix.len())
            .saturating_sub(suffix.len());
        let image = pixels.image;
        let layer = self.tui.hint_layer;
        let Some(encoded) = pixels.handle.with_frame_top(
            metrics.epoch(),
            Some((page.rows, self.tui.page.rows)),
            |frame| match protocol {
                Protocol::Kitty => kitty::encode(frame, image, place, max)
                    .map(|bytes| match layer {
                        true => kitty::below_backgrounds(bytes),
                        false => bytes,
                    })
                    .map_err(|e| e.to_string()),
                Protocol::Sixel => sixel::encode(frame, place, cell_width, cell_height, max)
                    .map_err(|e| e.to_string()),
                Protocol::KittyTmux => {
                    kitty::encode_tmux(frame, tmux_image, place, max).map_err(|e| e.to_string())
                }
                Protocol::None => Err("no graphics protocol".into()),
            },
        ) else {
            // No frame for this layout yet: the engine's next one brings it.
            return;
        };
        let diag = self.session.diagnostics_mut();
        match encoded {
            Ok(bytes) => {
                diag.counters.encoded_bytes += bytes.len() as u64;
                if protocol.written_over() {
                    let print = fingerprint(&bytes);
                    // The same picture is on the page rows already: nothing to send.
                    let same = replaces
                        && !self.tui.resend
                        && placed.is_some_and(|(.., sent)| sent == print);
                    if !same {
                        // When the rows held another layout's image (or none), spaces first:
                        // they update tmux's grid, which drops what it stored there. The
                        // image comes after the synchronized update that holds them: tmux
                        // 3.8 writes a sixel through at once but holds a synchronized
                        // pane's lines until the update ends, and then redraws them over
                        // the image, which erases it in the outer terminal. The cursor
                        // save inside the sixel restores the position after the spaces,
                        // not the grid's cursor.
                        out.extend_from_slice(&prefix);
                        let start = out.len();
                        out.extend(bytes);
                        if protocol == Protocol::KittyTmux {
                            self.tui.tmux_span = Some((start, out.len()));
                            self.tui.tmux_stored = true;
                        }
                        out.extend_from_slice(&suffix);
                        self.tui.grid.forget_cursor();
                        self.tui.grid.forget_pen();
                        // The cells the labels were in, which the picture has covered, are
                        // written again with the next chrome.
                        if layer && (protocol == Protocol::Sixel || !replaces) {
                            self.tui.grid.blanked(page.row, page.rows);
                            self.tui.chrome_dirty = true;
                        }
                        self.tui.placed = Some((place, metrics.epoch(), print));
                        self.tui.image_queued = true;
                        self.tui.resend = false;
                    }
                    // A hidden view's picture is under this one, or was this very picture.
                    self.tui.stale = false;
                } else {
                    out.extend(bytes);
                    self.tui.image_queued = true;
                }
                pixels.on_screen = true;
                // The page rows show this view's picture now, and no other's.
                for (&id, pixels) in self.tui.targets.iter_mut() {
                    pixels.on_rows = id == target;
                }
            }
            Err(error) => {
                diag.counters.frames_dropped += 1;
                diag.error(format!("a page frame was not sent: {error}"));
                pixels.dropped += 1;
                // Not again until the engine has another frame.
                pixels.on_screen = true;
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
                let settings = *config.tui();
                let layout = config.interface().terminal.clone();
                self.tui.commands = config.custom_commands();
                self.session
                    .queue_mut()
                    .push_back(BrowserEvent::ConfigReloaded(Ok(Box::new(config))));
                if !same {
                    self.tui.notice_first = None;
                    self.tui.notice = None;
                }
                self.tui.change_layout(layout);
                self.tui.adopt(settings);
            }
            Err(persistence::LoadError::Config(error)) => {
                log::warn!("the configuration in use stays: {error}");
                self.session
                    .queue_mut()
                    .push_back(BrowserEvent::ConfigReloaded(Err(error)));
            }
            Err(persistence::LoadError::Other(message)) => {
                log::warn!("the configuration in use stays: {message}");
                self.tui
                    .show_notice(format!("{message} The configuration in use stays."));
            }
        }
        self.tui.chrome_dirty = true;
        self.run_core();
    }

    /// Turns the terminal's modes off, then shuts the engines down ([`Session::shutdown`]).
    /// Images are deleted while the alternate screen is still up. Servo can take a while, and
    /// raw mode would leave the quit key's release in the tty for the shell. The second
    /// restore discards input that arrived during shutdown. If an engine could not shut down,
    /// the session restores through [`Frontend::before_forced_exit`] and ends the process.
    fn shutdown(mut self) -> ExitCode {
        self.tui.leave();
        // A page can keep Servo from ever shutting down; the terminal is already given back.
        self.session.set_shutdown_bound(SHUTDOWN_BOUND);
        let code = self
            .session
            .shutdown(&mut self.tui, |session, tui| report(tui, session, true));
        self.tui.leave();
        code
    }
}

impl Tui {
    /// Takes the interface's terminal tree. A changed one moves the page's rows even at the
    /// same terminal size, so it goes the way a resize goes: the output queued for the old
    /// rows is dropped, the page laid out again and everything drawn again.
    fn change_layout(&mut self, layout: Node) {
        if layout == self.layout {
            return;
        }
        self.abort_output();
        self.layout = layout;
        self.relayout();
        self.redraw_all();
    }

    /// Takes `[tui]`'s settings: the mouse, and the layout they imply.
    fn adopt(&mut self, settings: TuiConfig) {
        if settings.mouse != self.mouse_on {
            self.control.extend_from_slice(match settings.mouse {
                // As in the terminal's enter and leave sequences (`term::modes`).
                true => b"\x1b[?1000h\x1b[?1002h\x1b[?1006h",
                false => b"\x1b[?1006l\x1b[?1002l\x1b[?1000l",
            });
            self.mouse_on = settings.mouse;
            if !settings.mouse {
                self.release_pointer(None);
            }
        }
        if settings.mode != self.settings.mode {
            self.mode_override = None;
        }
        self.settings = settings;
        self.relayout();
    }

    /// The page rows the picture covers: all of them, less those the prompt covers at the
    /// bottom. The prompt's rows are text; the picture is cut above them rather than the view
    /// resized (a resize can close a `<select>` in the engine), by showing the top rows of the
    /// same frame ([`crate::target::TargetHandle::with_frame_top`]).
    fn image_page(&self) -> PageArea {
        PageArea {
            rows: self.page.rows.saturating_sub(self.prompt_cover),
            ..self.page
        }
    }

    /// Where the picture goes: [`Self::image_page`]'s cells.
    fn image_place(&self) -> CellRect {
        page_place(self.image_page())
    }

    /// The page rows hold no sixel: blanked, cleared or drawn as text, so tmux keeps none.
    fn forget_placed(&mut self) {
        self.placed = None;
    }

    /// A hidden view's image is waiting to be deleted or written over.
    fn holding(&self) -> bool {
        self.stale || !self.held_deletes.is_empty()
    }

    /// When a hidden view's image may be deleted or written over: the last image has been on
    /// the screen for its frame interval, and for at least [`MIN_IMAGE_LIFE`], counted from
    /// when its last byte left the output (not yet while it is still there).
    fn drop_due(&self) -> Option<Instant> {
        let now = Instant::now();
        let life = self.interval(now).max(MIN_IMAGE_LIFE);
        if self.image_queued {
            return Some(now + life);
        }
        self.image_written.map(|at| at + life)
    }

    /// The time between two page frames, and between two images, as of `now`: `[tui]
    /// input-fps`'s while the user gave input in the last [`INPUT_WINDOW`], otherwise `[tui]
    /// fps`'s (sixel at most 5 a second); text mode at most [`TEXT_FPS`]. Taken anew at each
    /// decision, so a key pressed while a page animates shortens the wait for the frame that
    /// answers it, and the settings apply at once.
    fn interval(&self, now: Instant) -> Duration {
        let input = self
            .input_at
            .is_some_and(|at| now.saturating_duration_since(at) < INPUT_WINDOW);
        frame_interval(self.settings, self.pace_sixel(), self.text_mode, input)
    }

    /// The earliest time the next page frame may be presented.
    fn next_frame(&self, now: Instant) -> Option<Instant> {
        self.presented_at.map(|at| at + self.interval(now))
    }

    /// The end of the last image's frame interval: the next image is not written before it.
    fn image_due(&self, now: Instant) -> Option<Instant> {
        if self.image_queued {
            return Some(now + self.interval(now));
        }
        self.image_written.map(|at| at + self.interval(now))
    }

    /// The page's own sixel frames are capped at 5 fps. Text mode on a sixel terminal is not.
    fn pace_sixel(&self) -> bool {
        self.graphics && self.protocol == Protocol::Sixel
    }

    /// Tells the core, as `LinkFocused`, which link each view's text has focused now, for the
    /// views whose focus changed since it was last told. A view that left text mode (or whose
    /// focus left its links) is told `None` if it had one. Returns whether it queued any.
    fn link_changes(&mut self, queue: &mut VecDeque<BrowserEvent>) -> bool {
        let mut views: Vec<ViewId> = self.link_told.keys().copied().collect();
        if self.text_mode {
            views.extend(self.shown_view.filter(|v| !self.link_told.contains_key(v)));
        }
        let before = queue.len();
        for view in views {
            let now = (self.text_mode && self.semantic_on.contains(&view))
                .then(|| self.text.focused_link(view))
                .flatten();
            let told = self.link_told.get(&view).cloned();
            let (document, link) = match (now, &told) {
                (Some((document, link)), _) => (document, link),
                (None, Some((document, _))) => (*document, None),
                (None, None) => continue,
            };
            if told == link.clone().map(|link| (document, link)) {
                continue;
            }
            match &link {
                Some(link) => self.link_told.insert(view, (document, link.clone())),
                None => self.link_told.remove(&view),
            };
            queue.push_back(BrowserEvent::LinkFocused {
                view,
                document,
                link,
            });
        }
        queue.len() > before
    }

    /// Tells the core whether a focused field takes character keys. Text mode shows the page
    /// itself, so it does not. Idempotent: nothing is queued when the core was already told.
    /// Returns whether it queued `PageTyping`.
    fn sync_typing(&mut self, queue: &mut VecDeque<BrowserEvent>) -> bool {
        let typing = !self.text_mode;
        if self.typing_told == Some(typing) {
            return false;
        }
        self.typing_told = Some(typing);
        queue.push_back(BrowserEvent::PageTyping(typing));
        true
    }

    /// Remember `frame` while any of it is still queued, so a resize can tell a cut kitty
    /// upload from one the terminal has not started.
    fn note_outbound(&mut self, frame: &[u8]) {
        let pending = self.terminal.pending_len();
        let tmux = self.tmux_span.take();
        // A queued terminator from an earlier sequence makes `pending` not a suffix of `frame`.
        self.outbound = (pending > 0 && pending <= frame.len()).then(|| Outbound {
            len: frame.len(),
            // Through tmux the chunks are tmux's passthrough strings, never bare APCs.
            kitty: if tmux.is_some() {
                None
            } else {
                chunked_kitty_span(frame)
            },
            tmux,
        });
    }

    /// Drops output queued for the layout (or the screen) being left, through the one abort
    /// path ([`Terminal::abort`]): what the bytes already accepted left open is ended, a kitty
    /// transfer through tmux inside its passthrough with the upload's end. Two cuts need
    /// more, kept through later aborts: a plain kitty upload cut after its `m=1` gets an empty
    /// `m=0` chunk, and so does a transfer through tmux long enough for several passthroughs
    /// ([`kitty::TMUX_PASSTHROUGH_MAX`]), which may be cut between two of them.
    fn abort_output(&mut self) {
        let extra = self.outbound.take().map_or_else(Vec::new, |out| {
            let sent = out.len.saturating_sub(self.terminal.pending_len());
            let tmux_cut = out.tmux.is_some_and(|(start, end)| {
                end - start > kitty::TMUX_PASSTHROUGH_MAX && sent > start && sent < end
            });
            if out.kitty.is_some_and(|span| span.cut(sent)) {
                KITTY_UPLOAD_END.to_vec()
            } else if tmux_cut {
                kitty::wrap_tmux(KITTY_UPLOAD_END)
            } else {
                Vec::new()
            }
        });
        self.terminal.abort(&extra);
    }

    /// The terminal said it has the focus again. Through tmux that is also how a client that
    /// attached shows (tmux tells the pane's focus when a client attaches or detaches, whatever
    /// `focus-events` says): it draws the placeholder cells it stores, but that terminal never
    /// got the image. So the shown page's frame is sent again, even when it is the picture
    /// already sent. A client attached while another stays attached gives no focus change, and
    /// stays without the image until the page draws again or `chrome.refresh`.
    fn focus_in(&mut self) {
        if self.protocol != Protocol::KittyTmux || !self.graphics || self.placed.is_none() {
            return;
        }
        self.resend = true;
        let shown = self
            .shown_view
            .and_then(|view| self.views.get(&view).copied());
        if let Some(pixels) = shown.and_then(|target| self.targets.get_mut(&target)) {
            pixels.on_screen = false;
        }
    }

    /// Kitty graphics through tmux have an image id that is this `sig`'s alone: claimed now if
    /// it was not, and `false` (with a notice, once) when none can be claimed.
    fn tmux_claimed(&mut self) -> bool {
        if self.tmux_image.is_some() {
            return true;
        }
        if self.tmux_unclaimed {
            return false;
        }
        match claim_tmux_image(tmux_claims().as_deref(), std::process::id()) {
            Some(image) => {
                self.tmux_image = Some(image);
                true
            }
            None => {
                self.tmux_unclaimed = true;
                self.show_notice(
                    "kitty graphics through tmux need an image id no other sig uses, claimed \
                     in a private directory ($XDG_RUNTIME_DIR, else the temporary one), and \
                     none could be claimed: the page is not kitty graphics"
                        .to_owned(),
                );
                false
            }
        }
    }

    /// When the last image has left the output, the time it did: the image's life (and
    /// [`MIN_IMAGE_LIFE`]) starts there, not when it was encoded.
    fn note_drained(&mut self) {
        if self.image_queued && self.terminal.pending_len() == 0 {
            self.image_queued = false;
            self.image_written = Some(Instant::now());
        }
    }

    /// The kitty image id this `sig` uses through tmux: claimed when that protocol was chosen
    /// ([`Self::tmux_claimed`]).
    fn tmux_image(&self) -> u32 {
        self.tmux_image.as_ref().map_or(0, |image| image.id)
    }

    /// What deletes this `sig`'s image through tmux and nothing else: the image and all its
    /// placements, the virtual one included, by its id (`d=I`), in tmux's passthrough. Nothing
    /// before an id was claimed.
    fn tmux_delete(&self) -> Vec<u8> {
        self.tmux_image
            .as_ref()
            .map_or_else(Vec::new, |image| kitty::wrap_tmux(&kitty::delete(image.id)))
    }

    /// Drops the image a shown view left on the page, once the last image's frame interval is
    /// over. Kitty deletes by id. A sixel, which has no id, is written over: with the shown
    /// view's frame, or spaces.
    fn drop_placed(&mut self, image: u32) {
        match self.protocol {
            Protocol::Kitty => self.held_deletes.push(image),
            Protocol::Sixel | Protocol::KittyTmux => self.stale = true,
            Protocol::None => {}
        }
    }

    /// Writes spaces over the page rows into `out`, so tmux drops the sixel it is holding
    /// there and the terminal shows no picture.
    fn blank_placed(&mut self, out: &mut Vec<u8>) {
        blank_page(out, self.page);
        self.forget_placed();
        for pixels in self.targets.values_mut() {
            pixels.on_rows = false;
        }
        self.grid.forget_cursor();
        self.grid.forget_pen();
        // The rows are blank on the terminal now: what the grid holds there (home's text) is
        // written again.
        self.grid.blanked(self.page.row, self.page.rows);
        self.chrome_dirty = true;
    }

    /// Whether the page rows are text: what `chrome.toggle-mode` chose, else `[tui] mode`, which
    /// `auto` leaves to whether the terminal can show images.
    fn wants_text(&self) -> bool {
        self.mode_override.unwrap_or(match self.settings.mode {
            TuiMode::Text => true,
            TuiMode::Graphics => false,
            TuiMode::Auto => !self.images_possible(),
        })
    }

    /// Whether the terminal can show images the way `[tui] graphics` asks, at a known cell size.
    fn images_possible(&self) -> bool {
        let size = self.terminal.size();
        self.protocol != Protocol::None && size.cell_width > 0 && size.cell_height > 0
    }

    /// The page rows and their pixels for the terminal's size. A changed size is a new layout
    /// epoch, which the views are told of on the next pass.
    fn relayout(&mut self) {
        let (kitty_ok, sixel_ok) = {
            let caps = self.terminal.capabilities();
            (caps.kitty_graphics_ok, caps.sixel)
        };
        let size = self.terminal.size();
        let page = page_area(size, &self.layout);
        // Kitty graphics through tmux need `[tui] graphics = "kitty"`, tmux passing them on
        // (`allow-passthrough all`) and page rows the placeholder cells can number.
        // Rows the diacritics can't number get sixel.
        let mut asked = self.settings.graphics;
        let tmux_kitty = asked == GraphicsProtocol::Kitty
            && self.tmux_passthrough() == Passthrough::All
            && self.tmux_claimed();
        let numbered =
            page.cols <= kitty::MAX_PLACEHOLDER_CELLS && page.rows <= kitty::MAX_PLACEHOLDER_CELLS;
        if tmux_kitty && !numbered {
            asked = GraphicsProtocol::Sixel;
        }
        let protocol = choose_protocol(asked, kitty_ok, sixel_ok, tmux_kitty && numbered);
        // Sixel has no id to delete, and a kitty image would be the wrong picture.
        if protocol != self.protocol && self.graphics {
            self.clear = true;
        }
        self.protocol = protocol;
        let width = u32::from(page.cols) * u32::from(size.cell_width);
        let height = u32::from(page.rows) * u32::from(size.cell_height);
        let fits = u64::from(width) * u64::from(height) <= kitty::MAX_PIXELS;
        let text = self.wants_text();
        let graphics = !text && self.images_possible() && fits && width > 0 && height > 0;
        // Text mode shows no pixels but still gives the engine a real page area and takes its
        // frames (decision 105): pages that draw or commit only for a view whose frames are
        // taken give no text at none. A terminal without a pixel size gets a desktop's.
        let (width, height) = if graphics {
            (width, height)
        } else if text {
            match fits && width > 0 && height > 0 {
                true => (width, height),
                false => TEXT_AREA,
            }
        } else {
            (0, 0)
        };
        if graphics != self.graphics || text != self.text_mode {
            // Every search was the other mode's finder's. The shown page's ends now; a hidden
            // one's when its tab is shown, since `page.find-stop` acts on the tab shown. Said
            // once.
            if text != self.text_mode && !self.searches.is_empty() {
                let shown = self.shown_view;
                let shown_search = shown.is_some_and(|view| self.searches.contains_key(&view));
                if shown_search {
                    self.find_events
                        .push(BrowserEvent::Command(Command::PageFindStop));
                }
                let hidden = self.searches.keys().filter(|&&view| Some(view) != shown);
                self.orphaned.extend(hidden);
                let now = if text { "as text" } else { "as graphics" };
                self.show_notice(format!(
                    "Searches in pages ended: pages are shown {now} now."
                ));
            }
            self.graphics = graphics;
            self.text_mode = text;
            self.clear = true;
            // The press was in the other mode's page: its release would not reach it now.
            self.release_pointer(None);
        }
        self.text.set_area(page.cols, page.rows);
        let rect = self.metrics.rect();
        if (rect.width, rect.height) != (width, height) {
            let rect = WindowRect {
                x: 0,
                y: 0,
                width,
                height,
            };
            self.metrics = Metrics::new(LayoutEpoch::next(), rect, Scale::ONE);
            self.metrics_due = true;
        }
        self.page = page;
        self.chrome_dirty = true;
    }

    /// Whether the terminal's title follows the shown page. Not in a tmux pane whose pages are
    /// sixel pictures: tmux 3.8 answers a changed pane title by drawing its stored sixels again,
    /// as many as 20 of them, so every tab switch, reload and navigation sent twenty pictures
    /// to the outer terminal, where the page rows went blank for a frame (1 December 2026,
    /// `real-terminals.sh rio-tmux-sixel`: 8670 sixels where 616 are sent without the title).
    fn titled(&self) -> bool {
        !(self.in_tmux && self.protocol == Protocol::Sixel)
    }

    /// tmux's `allow-passthrough` for this pane, asked the first time `[tui] graphics = "kitty"`
    /// wants it inside tmux; [`Passthrough::Off`] outside tmux. When it is not `all`, a notice
    /// says why the page is not kitty graphics.
    fn tmux_passthrough(&mut self) -> Passthrough {
        if let Some(passthrough) = self.passthrough {
            return passthrough;
        }
        if !self.in_tmux {
            return Passthrough::Off;
        }
        let passthrough = tmux::passthrough();
        self.passthrough = Some(passthrough);
        if passthrough != Passthrough::All {
            let set = match passthrough {
                Passthrough::On => "on, which drops images while the window is not shown",
                _ => "off",
            };
            self.show_notice(format!(
                "tmux's allow-passthrough is {set}: kitty graphics need \"set -g \
                 allow-passthrough all\" in tmux.conf and a restart of sig"
            ));
        }
        passthrough
    }

    /// Clears the screen and draws the chrome and the shown page again.
    fn redraw_all(&mut self) {
        self.clear = true;
    }

    /// Ends the pointer captures of `view` (all of them for `None`) whose release will not come
    /// from the user: the mode changed, the view hid, the mouse turned off or focus left. The
    /// releases are sent on the next pass.
    fn release_pointer(&mut self, view: Option<ViewId>) {
        let cancelled = self.capture.cancel(view);
        self.releases.extend(cancelled);
    }

    /// `chrome.text-mode` and `chrome.graphics-mode`: this run's mode over `[tui] mode`.
    fn set_mode(&mut self, text: bool) {
        if !text && !self.images_possible() {
            return self.show_notice("This terminal can't show graphics".into());
        }
        self.mode_override = Some(text);
        self.relayout();
    }

    fn show_notice(&mut self, message: String) {
        self.notice = Some(message);
        self.notice_first = Some(Instant::now() + NOTICE_FIRST);
        self.chrome_dirty = true;
    }

    /// `location.focus`: opens the address line on the active tab's address, selected.
    fn open_address(&mut self) {
        self.finding = false;
        self.line_gen = self.line_gen.wrapping_add(1);
        let mut editor = LineEditor::from_text(self.active_url.as_str());
        editor.select_all();
        self.editing = Some(editor);
        self.editing_fresh = true;
        self.chrome_dirty = true;
    }

    fn close_address(&mut self) {
        self.editing_fresh = false;
        self.finding = false;
        self.line_error = None;
        if self.editing.take().is_some() {
            self.line_gen = self.line_gen.wrapping_add(1);
            self.chrome_dirty = true;
        }
    }

    /// A key for the address line, as the window's address bar takes it.
    fn edit_key(&mut self, event: &KeyEvent, queue: &mut VecDeque<BrowserEvent>) {
        if self.editing.is_none() || event.state == ButtonState::Released {
            return;
        }
        if self.clipboard_keys(event) {
            return;
        }
        // Right or Tab at the end of the line takes the completion shown, exactly.
        let takes = matches!(&event.key, Key::Named(name) if name == "ArrowRight" || name == "Tab");
        let plain = !(event.modifiers.shift || event.modifiers.control || event.modifiers.alt);
        if takes && plain && self.ghost_suffix().is_some() {
            if let Some((_, url)) = self.ghost.take() {
                self.editing = Some(LineEditor::from_text(url));
                self.editing_fresh = false;
                self.chrome_dirty = true;
                return;
            }
        }
        let Some(editor) = self.editing.as_mut() else {
            return;
        };
        self.editing_fresh = false;
        // Control as a modifier, not as a key the layout used to make a character.
        let word = event.modifiers.control && !event.consumed.control;
        // Alt the same way: a shortcut the core didn't bind types nothing.
        let alt = event.modifiers.alt && !event.consumed.alt;
        match &event.key {
            Key::Named(name) => match name.as_str() {
                // The find field: Escape ends the search, Enter keeps it for the page.
                "Escape" | "Enter" if self.finding => {
                    let stop = name == "Escape";
                    self.close_address();
                    queue.push_back(BrowserEvent::Focus(KeyboardFocus::Page));
                    if stop {
                        queue.push_back(BrowserEvent::Command(Command::PageFindStop));
                    }
                    return;
                }
                "Escape" => {
                    self.close_address();
                    queue.push_back(BrowserEvent::Focus(KeyboardFocus::Page));
                    return;
                }
                "Enter" => return self.submit(queue),
                "ArrowLeft" if word => editor.word_left(),
                "ArrowRight" if word => editor.word_right(),
                "ArrowLeft" => editor.left(),
                "ArrowRight" => editor.right(),
                "Home" => editor.home(),
                "End" => editor.end(),
                "Backspace" | "Delete" if word => editor.delete_word(name == "Delete"),
                "Backspace" => editor.backspace(),
                "Delete" => editor.delete(),
                _ => return,
            },
            Key::Character(letter) if word => match letter.as_str() {
                "a" | "A" => editor.select_all(),
                _ => return,
            },
            _ => match event.text.as_deref().filter(|_| !alt && !word) {
                Some(text) => editor.insert(text),
                None => return,
            },
        }
        self.chrome_dirty = true;
    }

    /// Why the command the line holds doesn't run, while it still holds the text that failed.
    fn line_error(&self) -> Option<&str> {
        let editor = self.editing.as_ref().filter(|_| !self.finding)?;
        let (text, error) = self.line_error.as_ref()?;
        (editor.text() == text).then_some(error.as_str())
    }

    /// The rest of the visited address the line completes to, while the line has the text it
    /// was found for, its cursor at the end and nothing selected.
    fn ghost_suffix(&self) -> Option<&str> {
        let editor = self.editing.as_ref().filter(|_| !self.finding)?;
        let (text, url) = self.ghost.as_ref()?;
        if editor.text() != text || !editor.at_end() || editor.selected() {
            return None;
        }
        history::suffix(text, url).filter(|rest| !rest.is_empty())
    }

    /// What the find field's text asks of the core since it last asked: `page.find <text>`, or
    /// `page.find-stop` for text that is empty or only whitespace. `None` when the field is
    /// closed or its text, trimmed, is what was last searched for.
    fn find_query(&mut self) -> Option<Command> {
        if !self.finding {
            return None;
        }
        let mut text = self.editing.as_ref()?.text().trim().to_owned();
        cut(&mut text, MAX_FIND);
        let text = text.trim_end().to_owned();
        if text == self.find_sent {
            return None;
        }
        self.find_sent.clone_from(&text);
        Some(match text.is_empty() {
            true => Command::PageFindStop,
            false => Command::PageFind(Some(text)),
        })
    }

    /// Ctrl+C copies the line, Ctrl+X copies it and clears it, Ctrl+V asks the terminal.
    /// Ctrl+A is not one of these: the editor selects the line itself. The terminal's own
    /// bracketed paste still arrives as [`TermEvent::Paste`].
    fn clipboard_keys(&mut self, event: &KeyEvent) -> bool {
        if !(event.modifiers.control && !event.consumed.control) {
            return false;
        }
        let Key::Character(letter) = &event.key else {
            return false;
        };
        match letter.as_str() {
            "c" | "C" => self.copy_line(false),
            "x" | "X" => self.copy_line(true),
            "v" | "V" => self.paste_line(),
            _ => return false,
        }
        true
    }

    /// OSC 52 of the whole line. The editor's selection is the whole line or nothing, so a copy
    /// with nothing selected is the line. `cut` clears it only when the copy was accepted.
    fn copy_line(&mut self, cut: bool) {
        let Some(text) = self.editing.as_ref().map(|editor| editor.text().to_owned()) else {
            return;
        };
        if self
            .queue_clipboard(Selection::Clipboard, text.as_bytes())
            .is_err()
        {
            return;
        }
        self.editing_fresh = false;
        if !cut {
            return;
        }
        if let Some(editor) = &mut self.editing {
            editor.select_all();
            editor.backspace();
        }
        self.chrome_dirty = true;
    }

    /// Ask the terminal for the clipboard and insert the answer into the line. A read that is
    /// already waiting is left alone: one query at a time.
    fn paste_line(&mut self) {
        self.editing_fresh = false;
        if self.outstanding.is_some() {
            return;
        }
        self.control.extend(clipboard::query(Selection::Clipboard));
        self.outstanding = Some(PendingRead {
            request: RequestId::next(),
            deadline: Instant::now() + CLIPBOARD_WAIT,
            for_line: true,
            line_gen: self.line_gen,
            selection: Selection::Clipboard,
            limit: MAX_PASTE,
        });
    }

    /// The terminal answered the waiting read, or one given up on (see the module's
    /// documentation): either way the reply is the terminal's clipboard now.
    ///
    /// A reply with nothing waiting is dropped. A reply for another selection leaves the
    /// waiting read waiting. A truncated reply is a failure, not a prefix. A page's answer goes
    /// back to the session. The line's is inserted only when `line_gen` is still the line that
    /// asked.
    fn clipboard_reply(
        &mut self,
        reply: ClipboardReply,
    ) -> Option<(RequestId, Result<ClipboardData, ServiceError>)> {
        let pending = self
            .outstanding
            .take_if(|pending| answers(reply.selection, pending.selection))?;
        if reply.truncated {
            if pending.for_line {
                return None;
            }
            return Some((
                pending.request,
                Err(ServiceError::Failed(
                    "the clipboard reply was cut short".into(),
                )),
            ));
        }
        if pending.for_line {
            if pending.line_gen == self.line_gen {
                self.insert_clipboard(reply.data, pending.limit);
            }
            None
        } else {
            Some((pending.request, clipboard_result(reply.data, pending.limit)))
        }
    }

    /// `now` is past the waiting read. A page's fails; the line's is dropped, with no notice
    /// (the open line would hide one). Either way the read is given up, and the next one may
    /// be sent at once.
    fn expire_clipboard(
        &mut self,
        now: Instant,
    ) -> Option<(RequestId, Result<ClipboardData, ServiceError>)> {
        let pending = self
            .outstanding
            .take_if(|pending| pending.deadline <= now)?;
        if pending.for_line {
            return None;
        }
        Some((
            pending.request,
            Err(ServiceError::Failed("the terminal didn't answer".into())),
        ))
    }

    /// When the waiting read must be finished. `None` when nothing is waiting.
    fn clipboard_deadline(&self) -> Option<Instant> {
        self.outstanding.as_ref().map(|pending| pending.deadline)
    }

    /// Queue one OSC 52 write, or refuse it before any byte is queued.
    ///
    /// Over [`MAX_CLIPBOARD`], or a sequence that does not fit the output cap, is
    /// [`ServiceError::TooLarge`]. A newer write replaces one not yet given to the terminal.
    fn queue_clipboard(&mut self, selection: Selection, data: &[u8]) -> Result<(), ServiceError> {
        if data.len() > MAX_CLIPBOARD || clipboard::set_len(data.len()) > self.terminal.output_cap()
        {
            return Err(ServiceError::TooLarge);
        }
        let bytes = clipboard::set(selection, data);
        debug_assert_eq!(bytes.len(), clipboard::set_len(data.len()));
        self.clipboard_out = Some(bytes);
        Ok(())
    }

    /// Insert a clipboard reply into the address line. Empty text is left out: inserting it
    /// would clear a selected line.
    fn insert_clipboard(&mut self, data: Option<Vec<u8>>, limit: usize) {
        let Some(bytes) = data else {
            return;
        };
        let owned = String::from_utf8_lossy(&bytes).into_owned();
        let mut end = limit.min(MAX_PASTE).min(owned.len());
        while end > 0 && !owned.is_char_boundary(end) {
            end -= 1;
        }
        if end == 0 {
            return;
        }
        let Some(editor) = &mut self.editing else {
            return;
        };
        editor.insert(&owned[..end]);
        self.editing_fresh = false;
        self.chrome_dirty = true;
    }

    /// Enter: open what was typed, or run it as a command after a `:`. The window's address
    /// bar does the same: a command that doesn't parse leaves the line open with what was
    /// typed, and its error beside it until the text changes.
    fn submit(&mut self, queue: &mut VecDeque<BrowserEvent>) {
        let text = self
            .editing
            .as_ref()
            .map_or("", |editor| editor.text())
            .to_owned();
        let line = text.trim().to_owned();
        if line.is_empty() {
            self.close_address();
            queue.push_back(BrowserEvent::Focus(KeyboardFocus::Page));
        } else if let Some(command) = line.strip_prefix(':') {
            match CommandSet::ANY
                .with_custom_commands(&self.commands)
                .parse(command)
            {
                Ok(parsed) => {
                    self.close_address();
                    queue.push_back(BrowserEvent::Focus(KeyboardFocus::Page));
                    queue.push_back(BrowserEvent::Command(parsed));
                }
                Err(error) => {
                    self.line_error = Some((text, format!(":{}: {error}", command.trim())));
                    self.chrome_dirty = true;
                }
            }
        } else {
            // The core gives the page the keyboard, which closes the line.
            queue.push_back(BrowserEvent::Command(Command::PageOpen(line)));
        }
    }

    /// Deletes every image, once, and gives the terminal back. Bytes still waiting are dropped:
    /// what they would have drawn is left behind with the alternate screen. A later call only
    /// restores again, which discards input queued since the first.
    fn leave(&mut self) {
        if !self.left {
            self.left = true;
            self.abort_output();
            if self.graphics {
                match self.protocol {
                    Protocol::Kitty => {
                        let _ = self.terminal.write_frame(kitty::DELETE_ALL);
                    }
                    // The alternate screen's images are not dropped by leaving it.
                    Protocol::Sixel | Protocol::KittyTmux => {
                        let _ = self.terminal.write_frame(b"\x1b[H\x1b[2J");
                    }
                    Protocol::None => {}
                }
            }
            if std::mem::take(&mut self.tmux_stored) {
                let delete = self.tmux_delete();
                let _ = self.terminal.write_frame(&delete);
            }
        }
        let _ = self.terminal.restore();
    }
}

/// A page's clipboard: text, or too much of it, or an empty clipboard when the terminal sent none.
fn clipboard_result(data: Option<Vec<u8>>, limit: usize) -> Result<ClipboardData, ServiceError> {
    match data {
        Some(bytes) if bytes.len() > limit => Err(ServiceError::TooLarge),
        Some(data) => Ok(ClipboardData {
            mime_type: CLIPBOARD_TYPE.into(),
            data,
        }),
        None => Ok(ClipboardData {
            mime_type: CLIPBOARD_TYPE.into(),
            data: Vec::new(),
        }),
    }
}

impl Clipboard for Tui {
    /// One OSC 52 query at a time. A second read fails at once while the first waits; one
    /// started after a cancel or a timeout is sent at once. A read that asks
    /// for no `text/*` type is unsupported. The answer comes later, as [`Tui::clipboard_reply`]
    /// or [`Tui::expire_clipboard`].
    fn read(
        &mut self,
        request: RequestId,
        selection: Selection,
        mime_types: &[String],
        limit: usize,
    ) {
        if !mime_types.iter().any(|mime| clipboard::is_text(mime)) {
            self.failed_reads.push((request, ServiceError::Unsupported));
            return;
        }
        if self.outstanding.is_some() {
            self.failed_reads.push((
                request,
                ServiceError::Failed("another clipboard read is waiting".into()),
            ));
            return;
        }
        self.control.extend(clipboard::query(selection));
        self.outstanding = Some(PendingRead {
            request,
            deadline: Instant::now() + CLIPBOARD_WAIT,
            for_line: false,
            line_gen: self.line_gen,
            selection,
            limit,
        });
    }

    /// The first `text/*` item, as one OSC 52. Anything else is unsupported. A payload over
    /// [`MAX_CLIPBOARD`], or whose sequence does not fit the output cap, is refused before it
    /// is queued.
    fn write(
        &mut self,
        selection: Selection,
        items: Vec<ClipboardData>,
    ) -> Result<(), ServiceError> {
        let Some(item) = items
            .into_iter()
            .find(|item| clipboard::is_text(&item.mime_type))
        else {
            return Err(ServiceError::Unsupported);
        };
        self.queue_clipboard(selection, &item.data)
    }

    /// A read that is still waiting for `request` is given up: nothing is reported for it,
    /// and the next read is sent at once. A failure not yet delivered is dropped too.
    fn cancel(&mut self, request: RequestId) {
        self.outstanding
            .take_if(|pending| pending.request == request);
        self.failed_reads.retain(|(id, _)| *id != request);
    }
}

impl Frontend for Tui {
    type Target = TermTarget;
    type Permit = TermPermit;

    fn open_target(
        &mut self,
        view: ViewId,
        _engine: &str,
    ) -> Result<(TargetId, TermTarget), String> {
        let (target, handle) = TermTarget::new(self.metrics);
        let id = TargetId::next();
        let image = self.next_image;
        self.next_image = self
            .next_image
            .checked_add(1)
            .ok_or("no kitty image ids left")?;
        self.targets.insert(
            id,
            Pixels {
                image,
                handle,
                ready: false,
                on_screen: false,
                on_rows: false,
                permits: 0,
                presented: 0,
                dropped: 0,
            },
        );
        self.views.insert(view, id);
        Ok((id, target))
    }

    /// The target was made with the current metrics; a later change reaches every view as
    /// `SetMetrics` on the next pass.
    fn place(&mut self, _views: &BTreeMap<ViewId, ViewEntry>, _diag: &mut Diagnostics) -> bool {
        false
    }

    fn forget_target(&mut self, target: TargetId) {
        let gone: Vec<ViewId> = self
            .views
            .iter()
            .filter(|&(_, &kept)| kept == target)
            .map(|(&view, _)| view)
            .collect();
        for view in gone {
            self.searches.remove(&view);
            self.orphaned.remove(&view);
            self.shown_view.take_if(|shown| *shown == view);
            self.text.forget(view);
            self.link_told.remove(&view);
            self.semantic_on.remove(&view);
            self.capture.forget(view);
        }
        self.views.retain(|_, &mut kept| kept != target);
        if let Some(pixels) = self.targets.remove(&target) {
            if self.protocol == Protocol::Kitty || pixels.on_screen || pixels.on_rows {
                self.drop_placed(pixels.image);
            }
        }
    }

    fn focus(&mut self, focus: KeyboardFocus, _queue: &mut VecDeque<BrowserEvent>) {
        match focus {
            KeyboardFocus::Chrome => self.open_address(),
            KeyboardFocus::Page => self.close_address(),
        }
    }

    fn line_text(&mut self, mut text: String, _queue: &mut VecDeque<BrowserEvent>) {
        if let Some(editor) = &mut self.editing {
            cut(&mut text, MAX_PASTE);
            editor.select_all();
            editor.insert(&text);
            self.editing_fresh = false;
            self.chrome_dirty = true;
        }
    }

    fn chrome_input(&mut self, event: InputEvent, queue: &mut VecDeque<BrowserEvent>) {
        // The question has the keyboard: its keys, never the address line's or home's.
        if let Some(open) = self.prompt.as_mut() {
            match event.kind {
                InputKind::Key(key) => queue.extend(open.key(&key)),
                InputKind::TextInput(TextInputEvent {
                    commit: Some(text), ..
                }) => queue.extend(open.insert(&text)),
                _ => {}
            }
            self.chrome_dirty = true;
            return;
        }
        match event.kind {
            // A key for the page while it shows home (passed, or `page.send-key`): home's, as
            // text mode's keys are a page's.
            InputKind::Key(key) if self.editing.is_none() && self.home_drawn => {
                let (took, url) = self.home.key(&key);
                self.chrome_dirty |= took;
                queue.extend(url.map(|url| BrowserEvent::Command(Command::PageOpen(url))));
            }
            InputKind::Key(key) => self.edit_key(&key, queue),
            InputKind::TextInput(TextInputEvent {
                commit: Some(text), ..
            }) => {
                if let Some(editor) = &mut self.editing {
                    editor.insert(&text);
                    self.editing_fresh = false;
                    self.chrome_dirty = true;
                }
            }
            _ => {}
        }
        // An edit of the find field searches before the next key is handled.
        queue.extend(self.find_query().map(BrowserEvent::Command));
    }

    /// `page.find` without text: the address line, just opened, becomes the find field holding
    /// `text`, selected, so typing replaces it.
    fn find_field(&mut self, text: String, _queue: &mut VecDeque<BrowserEvent>) {
        let mut editor = LineEditor::from_text(text);
        editor.select_all();
        self.find_sent = editor.text().trim().to_owned();
        self.editing = Some(editor);
        self.finding = true;
        self.editing_fresh = false;
        self.chrome_dirty = true;
    }

    /// In text mode the shown page's searches are the frontend's: it searches the page's text
    /// and answers as an engine would. In graphics mode the engine searches. A stop also goes
    /// to the engine, which ignores one for a search it does not have.
    fn find(
        &mut self,
        view: ViewId,
        command: &FindCommand,
        queue: &mut VecDeque<BrowserEvent>,
    ) -> bool {
        let (search, step) = match command {
            FindCommand::Search {
                search,
                text,
                case_sensitive,
                ..
            } => {
                let query = Query {
                    search: *search,
                    text: text.clone(),
                    case_sensitive: *case_sensitive,
                };
                self.searches.insert(view, query);
                self.orphaned.remove(&view);
                (*search, Step::Start)
            }
            FindCommand::Next { search } => (*search, Step::Next),
            FindCommand::Previous { search } => (*search, Step::Previous),
            FindCommand::Stop { search } => {
                if self
                    .searches
                    .get(&view)
                    .is_some_and(|q| q.search == *search)
                {
                    self.searches.remove(&view);
                    self.orphaned.remove(&view);
                    self.text.stop_find(view);
                    self.chrome_dirty = true;
                }
                return false;
            }
        };
        // A search neither finder of this mode got: its moves go nowhere until it ends.
        if self.orphaned.contains(&view) {
            return true;
        }
        if !self.text_mode || !self.semantic_on.contains(&view) {
            return false;
        }
        // A move in a search that is not the view's does nothing, as in an engine. Before the
        // page's first snapshot there is nothing to search: the snapshot answers.
        let query = self.searches.get(&view).filter(|q| q.search == search);
        if let Some(query) = query.filter(|_| self.text.has(view)) {
            let count = self.text.find(view, query, step);
            queue.push_back(find_result(view, count));
            self.chrome_dirty = true;
        }
        true
    }

    /// In text mode the shown page's hint targets are the links and controls its text shows,
    /// in cells of the page rows. In graphics mode the engine finds them.
    fn hints(
        &mut self,
        view: ViewId,
        request: RequestId,
        queue: &mut VecDeque<BrowserEvent>,
    ) -> bool {
        if !self.text_mode || !self.semantic_on.contains(&view) {
            return false;
        }
        // Before the page's first snapshot there is nothing to label.
        let targets = self.text.hint_targets(view).unwrap_or_default();
        queue.push_back(BrowserEvent::HintTargets {
            view,
            request,
            targets: Some(targets),
        });
        true
    }

    fn chrome_command(&mut self, action: String, queue: &mut VecDeque<BrowserEvent>) {
        match action.as_str() {
            "toggle-mode" => self.set_mode(!self.text_mode),
            "text-mode" => self.set_mode(true),
            "graphics-mode" => self.set_mode(false),
            "refresh" => self.redraw_all(),
            other => {
                let has = TERMINAL_CHROME_COMMANDS.join(", chrome.");
                self.show_notice(format!(
                    "The terminal's chrome has no command chrome.{other}; it has chrome.{has}."
                ));
            }
        }
        // `m` then `q` in one read: this queue is drained before the next key is handled.
        self.sync_typing(queue);
    }

    /// A terminal has no pointer shapes.
    fn page_cursor(&mut self, _target: Option<TargetId>, _cursor: Cursor) {}

    fn page_text_input(&mut self, shown: Option<TargetId>, state: Option<TextInputState>) {
        self.page_text = shown.is_some() && state.is_some();
    }

    fn notice(&mut self, message: String) {
        self.show_notice(message);
    }

    fn withdraw_notice(&mut self, message: &str) {
        if self.notice.as_deref() == Some(message) {
            self.notice = None;
            self.notice_first = None;
            self.chrome_dirty = true;
        }
    }

    fn redraw(&mut self) {
        self.chrome_dirty = true;
    }

    /// A shown view's last frame is sent again if it is still the layout's, or its next one
    /// is; a hidden view's image is deleted.
    fn show(&mut self, view: ViewId, visible: bool) {
        if visible {
            // A tab brought to the front changes what the page rows show, as input does. Not
            // the view shown at startup, before any frame: nothing was asked of it.
            if self.presented_at.is_some() {
                self.input_at = Some(Instant::now());
            }
            self.shown_view = Some(view);
            // Its search began in the other mode: it ends now that its tab is shown.
            if self.orphaned.remove(&view) {
                self.find_events
                    .push(BrowserEvent::Command(Command::PageFindStop));
            }
        } else {
            self.release_pointer(Some(view));
            self.shown_view.take_if(|shown| *shown == view);
        }
        let Some(&target) = self.views.get(&view) else {
            return;
        };
        let placed = self
            .targets
            .get(&target)
            .map(|pixels| (pixels.image, pixels.on_screen || pixels.on_rows));
        let Some((image, on_rows)) = placed else {
            return;
        };
        // Its picture may still be on the rows when a newer frame was presented and not yet
        // written: held all the same.
        if !visible && on_rows {
            self.drop_placed(image);
        }
        if let Some(pixels) = self.targets.get_mut(&target) {
            if !visible {
                pixels.on_rows = false;
            }
            pixels.on_screen = false;
            pixels.ready &= visible;
        }
        self.chrome_dirty = true;
    }

    fn frame_ready(&mut self, target: TargetId) {
        if let Some(pixels) = self.targets.get_mut(&target) {
            pixels.ready = true;
        }
    }

    fn before_forced_exit(&mut self) {
        self.leave();
    }

    /// In text mode the shown page's keys scroll, focus and activate its text; nothing reaches
    /// the engine (TUI.md §8.11).
    ///
    /// sig's own pages are drawn. While the page rows show a message instead (text mode, a
    /// terminal without graphics or a page area too big for an image), nothing reaches them that
    /// could start a program or type into one: no key press or repeat, whether typed or made by
    /// `page.send-key`, no text or paste, and no pointer motion, press or scroll. A program
    /// already running keeps running and gets input again once graphics show the page. Key and
    /// button releases still go, so nothing stays held in the page.
    /// `page.scroll`: in text mode the text scrolls here; in graphics the runtime sends the
    /// engine a wheel event sized from the page's logical size. A page the terminal does not
    /// draw (a message in its rows, home, an internal page with no graphics) gets none.
    fn scroll(
        &mut self,
        view: ViewId,
        direction: ScrollDirection,
        amount: ScrollAmount,
    ) -> Option<LogicalSize> {
        if self.text_mode || !self.graphics || self.home_drawn {
            if self.text_mode && self.semantic_on.contains(&view) {
                let down = match direction {
                    ScrollDirection::Down => Some(true),
                    ScrollDirection::Up => Some(false),
                    ScrollDirection::Left | ScrollDirection::Right => None,
                };
                if let Some(down) = down {
                    if self.text.scroll(view, down, amount) {
                        self.input_at = Some(Instant::now());
                        self.chrome_dirty = true;
                    }
                }
            }
            return None;
        }
        if !self.views.contains_key(&view) {
            return None;
        }
        Some(self.metrics.rect().size())
    }

    fn page_input(
        &mut self,
        view: ViewId,
        event: &InputEvent,
        activation: Option<Instant>,
        takes_text: bool,
        page: bool,
        queue: &mut VecDeque<BrowserEvent>,
    ) -> bool {
        if page && !self.graphics {
            let release = matches!(
                &event.kind,
                InputKind::Key(KeyEvent {
                    state: ButtonState::Released,
                    ..
                }) | InputKind::Pointer(PointerEvent::Button {
                    state: ButtonState::Released,
                    ..
                })
            );
            return !release;
        }
        // Input that reaches the page (or moves its text): its frames come at `[tui]
        // input-fps` for a while. A key the chrome took (the address line) did not.
        self.input_at = Some(Instant::now());
        let InputKind::Key(key) = &event.kind else {
            return false;
        };
        if !self.text_mode || !self.semantic_on.contains(&view) {
            return false;
        }
        self.chrome_dirty = true;
        // An action takes the user's activation along only if the core took this key as the
        // user's: a key a command made (`:page.send-key enter`) scrolls and focuses but follows
        // nothing.
        if let Some(act) = self.text.page_key(view, key, takes_text) {
            if let Some(at) = activation {
                queue.push_back(semantic_event(act, at));
            }
        }
        self.link_changes(queue);
        true
    }

    fn semantics_changed(&mut self, view: ViewId, snapshot: Box<SemanticSnapshot>) {
        if self.semantic_on.contains(&view) {
            // The same document found anew, or a search that waited for the page: the core
            // hears the new count.
            let mut count = self.text.snapshot(view, snapshot);
            if count.is_none() {
                let query = self
                    .searches
                    .get(&view)
                    .filter(|_| !self.orphaned.contains(&view));
                count = query.and_then(|query| self.text.resume(view, query));
            }
            if let Some(count) = count {
                self.find_events.push(find_result(view, count));
            }
            self.chrome_dirty = true;
        }
    }
}

/// The most characters of a page's title the terminal's title holds.
const TITLE_CHARS: usize = 128;

/// The terminal's title for a tab titled `page`: `<page> — Sighurt`, or `Sighurt` when the
/// tab has no title worth showing. `page` is untrusted: controls and escapes are removed and it
/// is cut to [`TITLE_CHARS`] characters.
fn window_title(page: &str) -> String {
    let page = sanitize(page);
    let page = page.trim();
    if page.is_empty() {
        return "Sighurt".into();
    }
    let cut: String = page.chars().take(TITLE_CHARS).collect();
    format!("{cut} \u{2014} Sighurt")
}

/// Where a page image goes: all of the page rows.
fn page_place(page: PageArea) -> CellRect {
    CellRect {
        column: 0,
        row: page.row,
        columns: page.cols,
        rows: page.rows,
    }
}

/// The page rows for a terminal of `size` with the chrome's lines where `layout` puts them,
/// as [`ChromeState::draw_tree`] leaves them.
fn page_area(size: TermSize, layout: &Node) -> PageArea {
    crate::chrome::arrange(layout, size.rows, size.cols).1
}

/// The core's event for what a search in a page's text found.
fn find_result(view: ViewId, count: Count) -> BrowserEvent {
    BrowserEvent::FindResult {
        view,
        search: count.search,
        found: count.total > 0,
        current: count.current,
        total: Some(count.total),
        supported: true,
    }
}

/// The most characters of a search's text the bottom line shows beside what it found.
const FIND_TEXT: usize = 16;

/// What the bottom line says of a search: "3 of 12", "12 matches", "no matches", or that the
/// page's engine can't find, after the search's text (cut) when the find field is closed.
/// Nothing while a search waits for its first result with the field open.
fn find_indicator(find: &Find, engine: Option<&str>, field_open: bool) -> Option<String> {
    let result = match (find.supported, find.found, find.current, find.total) {
        (false, ..) => Some(format!(
            "not supported by {}",
            engine.unwrap_or("this page")
        )),
        (true, None, ..) => None,
        (true, Some(false), ..) => Some("no matches".to_owned()),
        (true, Some(true), Some(current), Some(total)) => Some(format!("{current} of {total}")),
        (true, Some(true), _, Some(1)) => Some("1 match".to_owned()),
        (true, Some(true), _, Some(total)) => Some(format!("{total} matches")),
        (true, Some(true), ..) => Some("found".to_owned()),
    };
    if field_open {
        return result;
    }
    let mut text: String = find.text.chars().take(FIND_TEXT).collect();
    if find.text.chars().nth(FIND_TEXT).is_some() {
        text.push('…');
    }
    Some(match result {
        Some(result) => format!("/{text} {result}"),
        None => format!("/{text}"),
    })
}

/// The core's event for an action the user chose in the page's text.
fn semantic_event(act: Act, at: Instant) -> BrowserEvent {
    BrowserEvent::Semantic {
        view: act.view,
        document: act.document,
        action: act.action,
        link: act.link,
        at,
    }
}

/// The page area in text mode when the terminal reports no pixel size.
const TEXT_AREA: (u32, u32) = (1280, 800);

fn empty_metrics() -> Metrics {
    Metrics::new(LayoutEpoch::next(), WindowRect::default(), Scale::ONE)
}

/// A fingerprint of an encoded frame, to tell the picture on the page rows from a new one.
fn fingerprint(bytes: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::hash::DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

/// The time between two page frames. `input`: the user gave the page input in the last
/// [`INPUT_WINDOW`], so frames come at `[tui] input-fps`, whatever the protocol: the frame that
/// answers a key, a scroll or a drag is not held back by the page's own pace. Otherwise
/// `[tui] fps`, at most 5 a second for sixel (tmux decodes and encodes each sixel again).
/// Input never slows frames: an `input-fps` below that is the page's rate, so a wait computed
/// in the input window is never longer than the one after it, and the window's end needs no
/// wake of its own. Text mode reads no pixels and takes at most [`TEXT_FPS`] either way.
fn frame_interval(settings: TuiConfig, sixel: bool, text: bool, input: bool) -> Duration {
    let page = match sixel {
        true => settings.fps.clamp(1, 5),
        false => settings.fps.max(1),
    };
    let mut fps = match input {
        true => settings.input_fps.max(page),
        false => page,
    };
    if text {
        fps = fps.min(TEXT_FPS);
    }
    Duration::from_secs(1) / fps
}

/// Graphics always takes frames. Text mode takes them only for an engine that gives page text:
/// nothing else reads the pixels.
fn takes_frames(graphics: bool, text_mode: bool, semantics: bool) -> bool {
    graphics || (text_mode && semantics)
}

#[cfg(all(test, unix))]
/// Whether `sent` bytes of `frame` already began a chunked kitty upload and have not finished it.
fn resize_discard_tail(frame: &[u8], sent: usize) -> bool {
    chunked_kitty_span(frame).is_some_and(|span| span.cut(sent))
}

/// The first `m=1` kitty chunk in `frame` through its `m=0` chunk, if the upload is chunked.
fn chunked_kitty_span(frame: &[u8]) -> Option<ChunkedSpan> {
    let mut index = 0;
    let mut open_at = None;
    while let Some(at) = frame[index..]
        .windows(3)
        .position(|window| window == b"\x1b_G")
    {
        let body = index + at + 3;
        let rest = &frame[body..];
        let semi = rest.iter().position(|byte| *byte == b';');
        let st = rest.windows(2).position(|window| window == b"\x1b\\");
        // The control is the keys before `;`. A chunk with no `;` stops at `ST`, so a later
        // chunk's `m=1` is not read as this one's.
        let control_end = match (semi, st) {
            (Some(semi), Some(st)) => semi.min(st),
            (Some(semi), None) => semi,
            (None, Some(st)) => st,
            (None, None) => rest.len(),
        };
        let control = &rest[..control_end];
        let chunk_end = st.map_or(frame.len(), |at| body + at + 2);
        if open_at.is_none() {
            open_at = control
                .windows(3)
                .position(|window| window == b"m=1")
                .map(|at| body + at + 3);
        }
        if let Some(open_at) = open_at {
            if control.windows(3).any(|window| window == b"m=0") {
                return Some(ChunkedSpan {
                    open_at,
                    close_at: chunk_end,
                });
            }
        }
        if chunk_end <= body {
            break;
        }
        index = chunk_end;
        if index >= frame.len() {
            break;
        }
    }
    open_at.map(|open_at| ChunkedSpan {
        open_at,
        close_at: frame.len(),
    })
}

/// Kitty where the terminal answered the graphics query and `[tui] graphics` allows it, kitty
/// through tmux where `[tui] graphics = "kitty"` asks for it and tmux passes it on
/// (`tmux_kitty`: tmux hands the pane none of the terminal's replies, so nothing else can
/// tell), otherwise sixel where DA1 lists it and the setting allows it, otherwise none.
fn choose_protocol(
    graphics: GraphicsProtocol,
    kitty_ok: Option<bool>,
    sixel: bool,
    tmux_kitty: bool,
) -> Protocol {
    if graphics == GraphicsProtocol::Kitty && tmux_kitty {
        return Protocol::KittyTmux;
    }
    if matches!(graphics, GraphicsProtocol::Auto | GraphicsProtocol::Kitty)
        && kitty_ok == Some(true)
    {
        return Protocol::Kitty;
    }
    if matches!(graphics, GraphicsProtocol::Auto | GraphicsProtocol::Sixel) && sixel {
        return Protocol::Sixel;
    }
    Protocol::None
}

/// Spaces over every page row. tmux drops a sixel when a character is written on its
/// cells; erasing a row that is already blank does not. The spaces are written with plain
/// attributes, so the caller makes the grid forget its pen.
fn blank_page(out: &mut Vec<u8>, page: PageArea) {
    if page.cols == 0 || page.rows == 0 {
        return;
    }
    out.extend_from_slice(b"\x1b[0m");
    for row in 0..page.rows {
        let line = u32::from(page.row) + u32::from(row) + 1;
        let _ = write!(out, "\x1b[{line};1H");
        out.extend(std::iter::repeat_n(b' ', usize::from(page.cols)));
    }
}

/// The active tab's address, or what it is loading, for the address line.
fn active_url(core: &BrowserState) -> String {
    core.tabs()
        .nth(core.active())
        .and_then(|tab| tab.url.or(tab.requested))
        .unwrap_or_default()
        .to_owned()
}

/// The engine `tab`'s page runs in: its view's, and none for `sig:` pages (the chrome's and the
/// internal pages) and blank tabs.
fn tab_engine<'a>(core: &'a BrowserState, tab: &TabSummary<'_>) -> Option<&'a str> {
    match tab.content {
        Content::View(view) => core
            .view(view)
            .filter(|view| view.page().is_none())
            .map(|view| view.engine()),
        Content::Internal(_) | Content::Blank => None,
    }
}

/// Why `tab`'s navigation failed, for the bottom line: unless the page rows say it, as they do
/// for a tab with nothing else to show ([`App::page_message`]), as the window's page area does.
fn tab_error<'a>(tab: &TabSummary<'a>) -> Option<&'a LoadError> {
    tab.error.filter(|_| !matches!(tab.content, Content::Blank))
}

/// The error, and the address that failed when the message does not already name it.
pub(crate) fn error_line(error: &LoadError) -> String {
    match error.url.as_deref() {
        Some(url) if !url.is_empty() && !error.message.contains(url) => {
            let url: String = url.chars().take(MESSAGE_URL).collect();
            format!("{} ({url})", error.message)
        }
        _ => error.message.clone(),
    }
}

/// What the bottom line shows, and where it comes from, as the window's status strip: a notice
/// of `sig`'s own while it is `fresh`; then the page's status text, then why a navigation failed
/// while the page stayed; then an older notice.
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

/// The diagnostics report. Called on SIGUSR1 and, from [`Session::shutdown`], at exit.
fn report(tui: &Tui, session: &mut Session<Tui>, at_exit: bool) {
    let buffer = tui.metrics.buffer();
    session.account_readbacks(u64::from(buffer.width) * u64::from(buffer.height) * 4);
    let targets = session
        .views()
        .iter()
        .filter_map(|(&view, entry)| {
            let pixels = tui.targets.get(&entry.target)?;
            let (engine, tab) = session.view_report(view);
            let rect = tui.metrics.rect();
            Some(TargetReport {
                role: "view",
                engine: Some(engine),
                tab,
                width: rect.width,
                height: rect.height,
                buffer_width: buffer.width,
                buffer_height: buffer.height,
                scale: tui.metrics.scale().numerator(),
                mapped: tui.graphics,
                shown: entry.visible,
                awaiting_callback: false,
                permits: pixels.permits,
                submissions: pixels.presented,
                frame_callbacks: 0,
                releases: 0,
                presented: pixels.presented,
                discarded: pixels.dropped,
                late: 0,
                buffers: usize::from(pixels.handle.buffer_bytes() > 0),
                buffer_bytes: pixels.handle.buffer_bytes(),
                retiring_generations: 0,
                retiring_bytes: 0,
            })
        })
        .collect();
    let core = session.core();
    let tabs = core
        .tabs()
        .map(|tab| TabReport {
            loading: tab.loading,
            can_go_back: tab.can_go_back,
            can_go_forward: tab.can_go_forward,
            reloads: tab.reloads,
            error: tab.error.is_some(),
            engine: tab_engine(core, &tab).map(str::to_owned),
            find: tab.find.map(FindReport::from),
        })
        .collect();
    let active_tab = core.active() + 1;
    let status = core.tabs().nth(core.active()).and_then(|tab| {
        let error_text = tab_error(&tab).map(error_line);
        status_line(
            tui.notice.as_deref(),
            tui.notice_first.is_some(),
            tab.status,
            error_text.as_deref(),
        )
        .map(|(from, _)| from)
    });
    let size = tui.terminal.size();
    let graphics = match (tui.graphics, tui.protocol) {
        (true, Protocol::Sixel) => "sixel",
        (true, Protocol::Kitty) => "kitty",
        (true, Protocol::KittyTmux) => "kitty-tmux",
        _ => "none",
    };
    // What the top line shows of the keymap's mode, as the window's report has it.
    let indicator = session.core().keymap_indicator().map(str::to_owned);
    session.diagnostics_mut().keymap_indicator = indicator;
    let report = Report {
        counters: session.diagnostics().counters.clone(),
        peaks: session.diagnostics().peaks.clone(),
        targets,
        engines: session.engine_reports(),
        renderer: None,
        tabs,
        active_tab,
        status,
        fullscreen: session.core().fullscreen().into(),
        capabilities: format!(
            "terminal graphics={graphics} cells={}x{} cell={}x{}",
            size.cols, size.rows, size.cell_width, size.cell_height
        ),
        pending_host_events: 0,
        last_error: session.diagnostics().last_error(),
    };
    session.diagnostics_mut().report(&report, at_exit);
}

// The terminal in these tests is a pty (Unix's).
#[cfg(all(test, unix))]
mod tests {
    use sighurt_api::input::{KeyCode, Modifiers};

    use super::*;

    #[test]
    fn a_fresh_notice_comes_before_the_page_and_errors_show() {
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
        assert_eq!(status_line(None, false, None, None), None);
    }

    #[test]
    fn blanking_the_page_resets_attributes_and_the_chrome_sends_its_own_again() {
        let mut grid = Grid::new(20, 6);
        let state = ChromeState::default();
        let page = state.draw(&mut grid);
        let first = grid.diff();
        assert!(!first.is_empty());
        let mut blank = Vec::new();
        blank_page(&mut blank, page);
        assert!(blank.starts_with(b"\x1b[0m"));
        grid.forget_cursor();
        grid.forget_pen();
        // A redraw that changes a chrome cell must not rely on the pen before the blank.
        grid.put_cluster(0, 0, "Z", Color::Default, Color::Default, Attrs::default());
        let diff = grid.diff();
        assert!(diff.windows(4).any(|w| w == b"\x1b[0m"), "{diff:?}");
    }

    #[test]
    fn the_page_is_between_the_chrome_lines() {
        let size = |rows| TermSize {
            cols: 80,
            rows,
            cell_width: 10,
            cell_height: 20,
        };
        let standard = Node::terminal();
        let area = |rows, layout: &Node| {
            let page = page_area(size(rows), layout);
            (page.row, page.rows)
        };
        assert_eq!(area(24, &standard), (1, 22));
        assert_eq!(area(2, &standard), (0, 0));
        let mut grid = Grid::new(80, 24);
        let drawn = ChromeState::default().draw(&mut grid);
        assert_eq!((drawn.row, drawn.rows, drawn.cols), (1, 22, 80));
        // `[tui.layout] summary = "bottom"`: both lines below the page, and `"hidden"`: the
        // page from the first row.
        use sighurt_api::ui::{Component, Kind};
        let leaf = |kind| Node::Leaf(Component::new(kind));
        let bottom = Node::Column(vec![
            leaf(Kind::PageView),
            leaf(Kind::Summary),
            leaf(Kind::CommandLine),
        ]);
        assert_eq!(area(24, &bottom), (0, 22));
        let hidden = Node::Column(vec![leaf(Kind::PageView), leaf(Kind::CommandLine)]);
        assert_eq!(area(24, &hidden), (0, 23));
        assert_eq!(area(1, &hidden), (0, 0));
    }

    /// Review 13: the page's image follows a tree change at an unchanged terminal size. The
    /// summary moved below the page: the page keeps its size (so the engine's frame and its
    /// metrics stay), and kitty and sixel put the image one row up, where the page is now, and
    /// a sixel already on the rows is not taken for this place (it is blanked and written
    /// again).
    #[test]
    fn the_page_image_follows_a_tree_change_at_the_same_size() {
        use sighurt_api::geometry::BufferSize;
        use sighurt_api::present::Frame;
        use sighurt_api::ui::{Component, Kind};
        let leaf = |kind| Node::Leaf(Component::new(kind));
        let size = TermSize {
            cols: 80,
            rows: 24,
            cell_width: 10,
            cell_height: 20,
        };
        let before = page_area(size, &Node::terminal());
        let bottom = Node::Column(vec![
            leaf(Kind::PageView),
            leaf(Kind::Summary),
            leaf(Kind::CommandLine),
        ]);
        let after = page_area(size, &bottom);
        assert_eq!((before.row, after.row), (1, 0));
        assert_eq!((before.rows, before.cols), (after.rows, after.cols));
        let (old, new) = (page_place(before), page_place(after));
        assert_ne!(old, new, "a sixel on the old rows is not written over");
        let mut pixels = vec![0x80u8; 8 * 8 * 4];
        let frame = Frame {
            pixels: &mut pixels,
            size: BufferSize {
                width: 8,
                height: 8,
            },
            stride: 8 * 4,
        };
        let contains = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
        let kitty_old = kitty::encode(&frame, 7, old, 1 << 20).unwrap();
        let kitty_new = kitty::encode(&frame, 7, new, 1 << 20).unwrap();
        assert!(contains(&kitty_old, b"\x1b[2;1H"), "kitty at the old row");
        assert!(contains(&kitty_new, b"\x1b[H") && !contains(&kitty_new, b"\x1b[2;1H"));
        let sixel_old = sixel::encode(&frame, old, 10, 20, 1 << 20).unwrap();
        let sixel_new = sixel::encode(&frame, new, 10, 20, 1 << 20).unwrap();
        assert!(contains(&sixel_old, b"\x1b[2;1H"), "sixel at the old row");
        assert!(contains(&sixel_new, b"\x1b[H") && !contains(&sixel_new, b"\x1b[2;1H"));
        // The summary hidden: one more row for the page (`relayout` gives text mode the
        // new area, as a resize does).
        let hidden = Node::Column(vec![leaf(Kind::PageView), leaf(Kind::CommandLine)]);
        let more = page_area(size, &hidden);
        assert_eq!((more.row, more.rows), (0, 23));
    }

    #[test]
    fn frames_are_paced_by_fps() {
        let fps = |fps| TuiConfig {
            fps,
            ..TuiConfig::default()
        };
        let ms = Duration::from_millis;
        assert_eq!(frame_interval(fps(10), false, false, false), ms(100));
        assert_eq!(
            frame_interval(fps(0), false, false, false),
            Duration::from_secs(1)
        );
        // The page's own sixel frames are capped at 5 a second.
        assert_eq!(frame_interval(fps(10), true, false, false), ms(200));
        assert_eq!(frame_interval(fps(5), true, false, false), ms(200));
        assert_eq!(frame_interval(fps(4), true, false, false), ms(250));
        assert_eq!(
            frame_interval(fps(0), true, false, false),
            Duration::from_secs(1)
        );
        // Text mode is at most TEXT_FPS, and still at most the sixel cap.
        assert_eq!(frame_interval(fps(10), false, true, false), ms(500));
        assert_eq!(frame_interval(fps(2), false, true, false), ms(500));
        assert_eq!(
            frame_interval(fps(1), false, true, false),
            Duration::from_secs(1)
        );
        assert_eq!(
            frame_interval(fps(0), false, true, false),
            Duration::from_secs(1)
        );
        assert_eq!(frame_interval(fps(10), true, true, false), ms(500));
    }

    #[test]
    fn input_paces_frames_by_input_fps_for_kitty_and_sixel() {
        let config = |fps, input_fps| TuiConfig {
            fps,
            input_fps,
            ..TuiConfig::default()
        };
        let ms = Duration::from_millis;
        assert_eq!(TuiConfig::default().input_fps, 30);
        // Sixel is not held to 5 a second while the user gives input.
        assert_eq!(
            frame_interval(config(10, 30), true, false, true),
            Duration::from_secs(1) / 30
        );
        assert_eq!(frame_interval(config(10, 50), false, false, true), ms(20));
        // Finding 11 of review B: input-fps below fps used to slow input's frames, and that
        // slower wait outlasted the input window. Input never slows frames now.
        assert_eq!(
            frame_interval(config(30, 10), false, false, true),
            Duration::from_secs(1) / 30
        );
        assert_eq!(
            frame_interval(config(10, 1), false, false, true),
            frame_interval(config(10, 1), false, false, false)
        );
        assert_eq!(frame_interval(config(10, 0), true, false, true), ms(200));
        // Text mode reads no pixels: TEXT_FPS either way.
        assert_eq!(frame_interval(config(10, 30), true, true, true), ms(500));
    }

    #[test]
    fn the_interval_follows_the_last_input_and_a_hidden_image_is_held_as_long() {
        let (_master, mut tui) = on_pty();
        tui.graphics = true;
        tui.protocol = Protocol::Sixel;
        let now = Instant::now();
        assert_eq!(tui.interval(now), Duration::from_millis(200));
        tui.input_at = Some(now);
        assert_eq!(tui.interval(now), Duration::from_secs(1) / 30);
        assert_eq!(
            tui.interval(now + INPUT_WINDOW - Duration::from_millis(1)),
            Duration::from_secs(1) / 30
        );
        assert_eq!(tui.interval(now + INPUT_WINDOW), Duration::from_millis(200));
        // A frame presented before the key may be followed at input-fps's pace.
        tui.presented_at = Some(now);
        tui.image_written = Some(now);
        assert_eq!(tui.next_frame(now), Some(now + Duration::from_secs(1) / 30));
        assert_eq!(tui.image_due(now), Some(now + Duration::from_secs(1) / 30));
        // A hidden tab's image still stays up MIN_IMAGE_LIFE (decision 133).
        let held = tui.drop_due().unwrap();
        assert!(held >= now + MIN_IMAGE_LIFE, "{:?}", held - now);
    }

    /// Finding 11 of review B: `fps = 60`, `input-fps = 1`, input at 0 and a frame at 0.9 s
    /// gave a wait until 1.9 s, past the input window's end at 1 s. A wait taken during the
    /// window is never longer than the one after it now.
    #[test]
    fn a_wait_taken_in_the_input_window_does_not_outlast_it() {
        let (_master, mut tui) = on_pty();
        tui.graphics = true;
        tui.protocol = Protocol::KittyTmux;
        tui.settings.fps = 60;
        tui.settings.input_fps = 1;
        let start = Instant::now();
        tui.input_at = Some(start);
        tui.presented_at = Some(start + Duration::from_millis(900));
        let during = tui.next_frame(start + Duration::from_millis(900)).unwrap();
        let after = tui.next_frame(start + INPUT_WINDOW).unwrap();
        assert!(
            during <= after,
            "{:?} after {:?}",
            during - start,
            after - start
        );
        assert_eq!(
            after,
            start + Duration::from_millis(900) + Duration::from_secs(1) / 60
        );
    }

    /// Finding 4 of review B: the 250 ms hold started when the image was encoded, so an
    /// upload that drained slowly could be deleted as soon as its last byte left. It starts
    /// when that byte has left the output now.
    #[cfg(unix)]
    #[test]
    fn an_images_hold_starts_when_its_last_byte_has_left() {
        let (master, mut tui) = on_pty();
        rustix::io::ioctl_fionbio(&master, true).expect("non-blocking");
        // The image before was written long ago; this one fills the pty and waits.
        tui.image_written = Some(Instant::now() - Duration::from_secs(10));
        tui.terminal
            .write_frame(&vec![b'x'; 200 * 1024])
            .expect("write");
        assert!(tui.terminal.pending_len() > 0, "the pty is full");
        tui.image_queued = true;
        tui.note_drained();
        let due = tui.drop_due().expect("held");
        assert!(due > Instant::now() + MIN_IMAGE_LIFE - Duration::from_millis(50));
        // The terminal reads it all; only then does the image's life start.
        let mut buf = vec![0u8; 1 << 16];
        let started = Instant::now();
        while tui.terminal.pending_len() > 0 {
            assert!(started.elapsed() < Duration::from_secs(10), "never drained");
            let _ = rustix::io::read(&master, &mut buf);
            tui.terminal.write_frame(&[]).expect("drain");
        }
        let drained = Instant::now();
        tui.note_drained();
        assert!(!tui.image_queued);
        assert!(tui.drop_due().expect("held") >= drained + MIN_IMAGE_LIFE);
    }

    /// A changed pane title makes tmux send every sixel it stores again: no title is written
    /// in a tmux pane whose pages are sixel pictures, and one is everywhere else.
    #[test]
    fn no_title_is_written_in_a_tmux_pane_of_sixel_pictures() {
        let (_master, mut tui) = on_pty();
        assert!(tui.titled());
        tui.protocol = Protocol::Sixel;
        assert!(tui.titled(), "a sixel terminal outside tmux has its title");
        tui.in_tmux = true;
        assert!(!tui.titled());
        tui.protocol = Protocol::KittyTmux;
        assert!(tui.titled(), "tmux stores no kitty image");
        tui.protocol = Protocol::None;
        assert!(tui.titled(), "text mode");
    }

    /// Finding 6 of review B: a focus in through tmux (a client attached) sends the picture
    /// again, even unchanged; nothing else does that, and nothing does it outside tmux.
    #[test]
    fn a_focus_in_through_tmux_resends_the_picture() {
        let (_master, mut tui) = on_pty();
        tui.graphics = true;
        tui.protocol = Protocol::KittyTmux;
        tui.focus_in();
        assert!(!tui.resend, "nothing placed yet");
        tui.placed = Some((page_place(tui.page), tui.metrics.epoch(), 7));
        tui.focus_in();
        assert!(tui.resend);
        tui.resend = false;
        tui.protocol = Protocol::Sixel;
        tui.focus_in();
        assert!(!tui.resend, "tmux keeps its sixels");
    }

    #[test]
    fn text_mode_takes_frames_only_when_the_engine_gives_page_text() {
        assert!(takes_frames(true, false, false));
        assert!(takes_frames(true, true, false));
        assert!(takes_frames(true, false, true));
        assert!(takes_frames(false, true, true));
        assert!(!takes_frames(false, true, false));
        assert!(!takes_frames(false, false, true));
        assert!(!takes_frames(false, false, false));
    }

    #[test]
    fn a_resize_ends_a_chunked_kitty_upload_only_when_the_cut_is_inside_it() {
        let chunk = |control: &str, payload: &str| {
            let mut out = b"\x1b_G".to_vec();
            out.extend_from_slice(control.as_bytes());
            out.push(b';');
            out.extend_from_slice(payload.as_bytes());
            out.extend_from_slice(b"\x1b\\");
            out
        };
        let first = chunk("a=T,q=2,m=1", "AAAA");
        let last = chunk("q=2,m=0", "BBBB");
        let mut frame = first.clone();
        frame.extend_from_slice(&last);
        let after_m1 = frame
            .windows(3)
            .position(|window| window == b"m=1")
            .unwrap()
            + 3;
        assert!(!resize_discard_tail(&frame, 0), "nothing sent");
        assert!(
            !resize_discard_tail(&frame, frame.len()),
            "the m=0 chunk was sent"
        );
        assert!(!resize_discard_tail(&frame, after_m1 - 1));
        assert!(resize_discard_tail(&frame, after_m1));
        assert!(resize_discard_tail(&frame, first.len()), "between chunks");
        assert!(resize_discard_tail(&frame, frame.len() - 1));

        let mut prefixed = b"\x1b[H\x1b[2J".to_vec();
        let prefix = prefixed.len();
        prefixed.extend_from_slice(&frame);
        assert!(!resize_discard_tail(&prefixed, prefix), "chrome only");
        assert!(resize_discard_tail(&prefixed, prefix + after_m1));

        let mut with_cursor = frame.clone();
        let close = with_cursor.len();
        with_cursor.extend_from_slice(b"\x1b[u");
        assert!(!resize_discard_tail(&with_cursor, close));
        assert!(resize_discard_tail(&with_cursor, close - 1));

        let one = chunk("a=T,q=2,m=0", "AAAA");
        assert!(!resize_discard_tail(&one, 0));
        assert!(!resize_discard_tail(&one, one.len() / 2));
        assert!(!resize_discard_tail(&one, one.len()));
    }

    #[test]
    fn graphics_protocol_follows_the_terminal_and_the_setting() {
        use GraphicsProtocol::{Auto, Kitty, None as NoGraphics, Sixel};
        assert_eq!(
            choose_protocol(Auto, Some(true), true, false),
            Protocol::Kitty
        );
        assert_eq!(
            choose_protocol(Auto, Some(false), true, false),
            Protocol::Sixel
        );
        assert_eq!(choose_protocol(Auto, None, true, false), Protocol::Sixel);
        assert_eq!(choose_protocol(Auto, None, false, false), Protocol::None);
        assert_eq!(
            choose_protocol(Kitty, Some(true), true, false),
            Protocol::Kitty
        );
        assert_eq!(choose_protocol(Kitty, None, true, false), Protocol::None);
        assert_eq!(
            choose_protocol(Sixel, Some(true), true, false),
            Protocol::Sixel
        );
        assert_eq!(choose_protocol(Sixel, None, false, false), Protocol::None);
        assert_eq!(
            choose_protocol(NoGraphics, Some(true), true, false),
            Protocol::None
        );
        // Through tmux only when asked for by name and tmux passes it on.
        assert_eq!(
            choose_protocol(Kitty, None, true, true),
            Protocol::KittyTmux
        );
        assert_eq!(choose_protocol(Auto, None, true, true), Protocol::Sixel);
        assert_eq!(choose_protocol(Sixel, None, true, true), Protocol::Sixel);
        assert_eq!(choose_protocol(Kitty, None, true, false), Protocol::None);
    }

    #[test]
    fn tmux_image_numbers_start_at_the_pids_place_and_skip_the_probes() {
        for pid in [0, 1, 29, 30, 253, 254, 255, 1_000_000, u32::MAX] {
            let numbers: Vec<u16> = tmux_image_numbers(pid).collect();
            assert!((1..=255).contains(&numbers[0]), "{pid}");
            assert!(!numbers.contains(&31));
            assert!(!numbers.contains(&0));
            // Every number once, the 255 that need no third diacritic first.
            assert_eq!(numbers.len(), usize::from(u16::MAX) - 1);
            assert!(numbers[..254].iter().all(|&n| n < 256));
            let unique: HashSet<u16> = numbers.iter().copied().collect();
            assert_eq!(unique.len(), numbers.len());
        }
        assert_eq!(tmux_image_numbers(29).next(), Some(30));
        assert_eq!(tmux_image_numbers(30).next(), Some(32));
    }

    #[test]
    fn two_sigs_never_claim_the_same_tmux_image() {
        let dir = std::env::temp_dir().join(format!("sighurt-tui-claims-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let first = claim_tmux_image(Some(&dir), 6).expect("claimed");
        assert_eq!(first.id, 7);
        assert!(first._claim.is_some());
        // Another `sig` whose process id gives the same place takes the next number.
        let second = claim_tmux_image(Some(&dir), 6 + 255).expect("claimed");
        assert_eq!(second.id, 8);
        // Once the first has ended, its id is free again.
        drop(first);
        assert_eq!(claim_tmux_image(Some(&dir), 6).unwrap().id, 7);
        drop(second);
        let _ = std::fs::remove_dir_all(&dir);
        // Finding 5 of review B: with nowhere to claim, or a file that can't be opened, no id
        // at all, where an unclaimed one used to be used.
        assert!(claim_tmux_image(None, 6).is_none());
        assert!(claim_tmux_image(Some(&dir.join("missing")), 6).is_none());
    }

    /// Finding 6 of review C: macOS has no runtime directory, and the claims go in a private
    /// directory of the user's own temporary one (`$TMPDIR`), so an id is still claimed there.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn macos_claims_in_the_temporary_directory() {
        assert!(dirs::runtime_dir().is_none());
        let dir = tmux_claims().expect("a claim directory");
        assert!(dir.starts_with(std::env::temp_dir()), "{}", dir.display());
        let claim = claim_tmux_image(Some(&dir), std::process::id()).expect("an id");
        assert!(claim._claim.is_some());
    }

    /// The claim directory is used only when it is the user's own and closed to others.
    #[cfg(unix)]
    #[test]
    fn claims_are_made_only_in_a_private_directory() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("sighurt-tui-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("base");
        let made = base.join("made");
        assert!(private_dir(&made));
        assert_eq!(
            std::fs::metadata(&made).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let open = base.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!private_dir(&open));
        let link = base.join("link");
        std::os::unix::fs::symlink(&made, &link).unwrap();
        assert!(!private_dir(&link));
        let file = base.join("file");
        std::fs::write(&file, b"").unwrap();
        assert!(!private_dir(&file));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_cleanup_through_tmux_deletes_sigs_image_by_id_and_nothing_else() {
        let (_master, mut tui) = on_pty();
        assert_eq!(tui.tmux_delete(), Vec::<u8>::new());
        tui.tmux_image = Some(TmuxImage {
            id: kitty::tmux_image_id(0x0207).unwrap(),
            _claim: None,
        });
        assert_eq!(
            tui.tmux_delete(),
            b"\x1bPtmux;\x1b\x1b_Ga=d,d=I,i=33554439,q=2\x1b\x1b\\\x1b\\"
        );
    }

    fn bare_tui(terminal: Terminal) -> Tui {
        let size = terminal.size();
        let layout = Node::terminal();
        Tui {
            terminal,
            grid: Grid::new(size.cols, size.rows),
            seat: SeatId::next(),
            settings: TuiConfig::default(),
            layout: layout.clone(),
            graphics: false,
            protocol: Protocol::None,
            placed: None,
            stale: false,
            passthrough: None,
            tmux_image: None,
            tmux_unclaimed: false,
            resend: false,
            tmux_stored: false,
            tmux_span: None,
            held_deletes: Vec::new(),
            image_written: None,
            image_queued: false,
            input_at: None,
            page: page_area(size, &layout),
            text_mode: false,
            typing_told: None,
            mode_override: None,
            text: TextPages::new(size.cols, page_area(size, &layout).rows),
            home: HomePage::new(),
            home_drawn: false,
            semantic_on: HashSet::new(),
            capture: PointerCapture::default(),
            releases: Vec::new(),
            metrics: empty_metrics(),
            metrics_due: false,
            targets: HashMap::new(),
            views: HashMap::new(),
            next_image: 1,
            editing: None,
            prompt: None,
            prompt_cover: 0,
            finding: false,
            find_sent: String::new(),
            searches: HashMap::new(),
            orphaned: HashSet::new(),
            find_events: Vec::new(),
            hint_layer: false,
            hint_seen: None,
            hint_basis: None,
            link_told: HashMap::new(),
            title_sent: None,
            in_tmux: false,
            shown_view: None,
            line_gen: 0,
            editing_fresh: false,
            active_url: String::new(),
            completed_for: None,
            ghost: None,
            line_error: None,
            history_seen: 0,
            notice: None,
            notice_first: None,
            page_text: false,
            presented_at: None,
            outstanding: None,
            failed_reads: Vec::new(),
            clipboard_out: None,
            control: Vec::new(),
            chrome_dirty: false,
            clear: false,
            cursor_shown: false,
            mouse_on: true,
            outbound: None,
            left: false,
            commands: Vec::new(),
        }
    }

    fn on_pty() -> (std::os::fd::OwnedFd, Tui) {
        let (master, slave) = crate::term::open_pty().expect("pty");
        rustix::termios::tcsetwinsize(
            &slave,
            rustix::termios::Winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .expect("winsize");
        let terminal = Terminal::enter(slave).expect("enter");
        (master, bare_tui(terminal))
    }

    fn ctrl(letter: &str) -> KeyEvent {
        KeyEvent {
            code: KeyCode(0),
            key: Key::Character(letter.into()),
            state: ButtonState::Pressed,
            repeat: false,
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            consumed: Modifiers::default(),
            text: None,
        }
    }

    fn text_item(mime: &str, data: &[u8]) -> ClipboardData {
        ClipboardData {
            mime_type: mime.into(),
            data: data.to_vec(),
        }
    }

    fn clip_reply(data: Option<Vec<u8>>) -> ClipboardReply {
        ClipboardReply {
            selection: Some(Selection::Clipboard),
            data,
            truncated: false,
        }
    }

    #[test]
    fn write_sends_osc52_for_text_and_refuses_other_types() {
        let (_master, mut tui) = on_pty();
        let refused = tui.write(
            Selection::Clipboard,
            vec![text_item("image/png", &[1, 2, 3])],
        );
        assert_eq!(refused, Err(ServiceError::Unsupported));
        assert!(tui.control.is_empty());
        assert!(tui.clipboard_out.is_none());
        tui.write(
            Selection::Clipboard,
            vec![
                text_item("image/png", &[1]),
                text_item("text/plain", b"hej"),
            ],
        )
        .expect("text");
        assert!(tui.control.is_empty());
        assert_eq!(tui.terminal.pending_len(), 0);
        assert_eq!(
            tui.clipboard_out.as_deref(),
            Some(clipboard::set(Selection::Clipboard, b"hej").as_slice())
        );
    }

    /// A9: a command that doesn't parse keeps the line open, with what was typed and the error
    /// the window's chromes give, until the text changes; one that parses closes it and runs.
    #[test]
    fn a_command_that_does_not_parse_leaves_the_line_open_with_its_error() {
        let (_master, mut tui) = on_pty();
        tui.commands = vec![sighurt_api::commands::CustomCommand {
            name: "help".into(),
            argument: false,
        }];
        let mut queue = VecDeque::new();
        for (typed, why) in [
            (":hlep", "unknown command \"hlep\""),
            (":help unexpected", ""),
        ] {
            tui.editing = Some(LineEditor::from_text(typed));
            tui.edit_key(&named("Enter"), &mut queue);
            assert_eq!(tui.editing.as_ref().map(LineEditor::text), Some(typed));
            assert!(queue.is_empty(), "{typed}: {queue:?}");
            let error = tui.line_error().expect(typed);
            assert!(error.starts_with(&format!("{typed}: {why}")), "{error}");
        }
        // The error goes with the text it was about.
        tui.edit_key(&named("Backspace"), &mut queue);
        assert_eq!(tui.line_error(), None);
        assert!(tui.editing.is_some());
        tui.editing = Some(LineEditor::from_text(":page.reload"));
        tui.edit_key(&named("Enter"), &mut queue);
        assert!(tui.editing.is_none());
        assert_eq!(commands(&queue), ["page.reload"]);
        assert!(matches!(
            queue.front(),
            Some(BrowserEvent::Focus(KeyboardFocus::Page))
        ));
    }

    #[test]
    fn an_oversized_clipboard_write_is_refused_before_it_is_queued() {
        let (_master, mut tui) = on_pty();
        let cap = tui.terminal.output_cap();
        let big = vec![b'x'; cap];
        assert!(clipboard::set_len(big.len()) > cap);
        let refused = tui.write(Selection::Clipboard, vec![text_item("text/plain", &big)]);
        assert_eq!(refused, Err(ServiceError::TooLarge));
        assert!(tui.clipboard_out.is_none());
        assert!(tui.control.is_empty());
        assert_eq!(tui.terminal.pending_len(), 0);

        let text = "x".repeat(cap);
        tui.editing = Some(LineEditor::from_text(&text));
        tui.chrome_dirty = false;
        let mut queue = VecDeque::new();
        tui.edit_key(&ctrl("x"), &mut queue);
        assert_eq!(tui.editing.as_ref().unwrap().text(), text);
        assert!(tui.clipboard_out.is_none());
        assert!(tui.control.is_empty());
        assert_eq!(tui.terminal.pending_len(), 0);
        assert!(!tui.chrome_dirty);
    }

    #[test]
    fn a_newer_clipboard_write_replaces_an_unsent_one() {
        let (_master, mut tui) = on_pty();
        tui.write(Selection::Clipboard, vec![text_item("text/plain", b"one")])
            .expect("one");
        tui.write(Selection::Clipboard, vec![text_item("text/plain", b"two")])
            .expect("two");
        assert_eq!(
            tui.clipboard_out.as_deref(),
            Some(clipboard::set(Selection::Clipboard, b"two").as_slice())
        );
        assert!(tui.control.is_empty());
        assert_eq!(tui.terminal.pending_len(), 0);
    }

    #[test]
    fn a_second_read_fails_while_one_waits() {
        let (_master, mut tui) = on_pty();
        let first = RequestId::next();
        let second = RequestId::next();
        tui.read(first, Selection::Clipboard, &["text/plain".into()], 1024);
        assert_eq!(tui.control, clipboard::query(Selection::Clipboard));
        tui.read(second, Selection::Clipboard, &["text/plain".into()], 1024);
        assert_eq!(
            tui.failed_reads,
            vec![(
                second,
                ServiceError::Failed("another clipboard read is waiting".into())
            )]
        );
        assert_eq!(tui.control, clipboard::query(Selection::Clipboard));
        let pending = tui
            .outstanding
            .as_ref()
            .expect("the first read still waits");
        assert_eq!(pending.request, first);
        assert!(!pending.for_line);
        assert_eq!(pending.selection, Selection::Clipboard);
        let left = pending.deadline.saturating_duration_since(Instant::now());
        assert!(left > Duration::from_millis(500) && left <= CLIPBOARD_WAIT);
        let image = RequestId::next();
        tui.read(image, Selection::Clipboard, &["image/png".into()], 8);
        assert_eq!(tui.failed_reads[1], (image, ServiceError::Unsupported));
        assert!(matches!(
            &tui.outstanding,
            Some(read) if read.request == first
        ));
        // A reply for another selection does not satisfy this read.
        assert!(tui
            .clipboard_reply(ClipboardReply {
                selection: Some(Selection::Primary),
                data: Some(b"no".to_vec()),
                truncated: false,
            })
            .is_none());
        assert!(matches!(
            &tui.outstanding,
            Some(read) if read.request == first
        ));
    }

    #[test]
    fn a_read_past_its_deadline_is_answered_failed() {
        let (_master, mut tui) = on_pty();
        let request = RequestId::next();
        tui.read(request, Selection::Clipboard, &["text/plain".into()], 2);
        assert!(tui.expire_clipboard(Instant::now()).is_none());
        let (id, result) = tui
            .expire_clipboard(Instant::now() + Duration::from_secs(2))
            .expect("due");
        assert_eq!(id, request);
        assert_eq!(
            result,
            Err(ServiceError::Failed("the terminal didn't answer".into()))
        );
        assert!(tui.outstanding.is_none());
        assert!(tui
            .expire_clipboard(Instant::now() + Duration::from_secs(2))
            .is_none());
        // A late reply with nothing waiting is dropped.
        assert!(tui
            .clipboard_reply(clip_reply(Some(b"late".to_vec())))
            .is_none());

        // The next read is sent at once, and takes the next reply.
        let next = RequestId::next();
        tui.control.clear();
        tui.read(next, Selection::Clipboard, &["text/plain".into()], 2);
        assert!(tui.failed_reads.is_empty());
        assert_eq!(tui.control, clipboard::query(Selection::Clipboard));
        let (id, result) = tui
            .clipboard_reply(clip_reply(Some(b"hej".to_vec())))
            .expect("over the limit");
        assert_eq!(id, next);
        assert_eq!(result, Err(ServiceError::TooLarge));
        tui.read(
            RequestId::next(),
            Selection::Clipboard,
            &["text/plain".into()],
            8,
        );
        let (_, result) = tui.clipboard_reply(clip_reply(None)).expect("empty reply");
        assert_eq!(
            result,
            Ok(ClipboardData {
                mime_type: CLIPBOARD_TYPE.into(),
                data: Vec::new(),
            })
        );
        let waiting = RequestId::next();
        tui.read(waiting, Selection::Clipboard, &["text/plain".into()], 8);
        tui.cancel(waiting);
        assert!(tui.outstanding.is_none());
        assert!(tui
            .clipboard_reply(clip_reply(Some(b"hej".to_vec())))
            .is_none());
    }

    /// A terminal that ignores OSC 52 reads (tmux with `set-clipboard off` or no paste
    /// buffer, Alacritty) fails each read after its wait, and never blocks the next one.
    #[test]
    fn a_terminal_that_never_answers_fails_each_read_and_keeps_asking() {
        let (_master, mut tui) = on_pty();
        let mut at = Instant::now();
        for _ in 0..12 {
            let request = RequestId::next();
            tui.control.clear();
            tui.read(request, Selection::Clipboard, &["text/plain".into()], 64);
            assert!(tui.failed_reads.is_empty());
            assert_eq!(tui.control, clipboard::query(Selection::Clipboard));
            at += Duration::from_secs(2);
            let (id, result) = tui.expire_clipboard(at).expect("due");
            assert_eq!(id, request);
            assert_eq!(
                result,
                Err(ServiceError::Failed("the terminal didn't answer".into()))
            );
        }
        // The terminal starts answering (tmux has a paste buffer now): the read that asked
        // gets it.
        let request = RequestId::next();
        tui.read(request, Selection::Clipboard, &["text/plain".into()], 64);
        let (id, result) = tui
            .clipboard_reply(clip_reply(Some(b"ok".to_vec())))
            .expect("answered");
        assert_eq!(id, request);
        assert_eq!(
            result,
            Ok(ClipboardData {
                mime_type: CLIPBOARD_TYPE.into(),
                data: b"ok".to_vec(),
            })
        );
    }

    /// tmux answers with an empty selection field, which names no selection: it answers the
    /// read that is waiting.
    #[test]
    fn a_reply_naming_no_selection_answers_the_read() {
        let (_master, mut tui) = on_pty();
        let request = RequestId::next();
        tui.read(request, Selection::Clipboard, &["text/plain".into()], 64);
        let (id, result) = tui
            .clipboard_reply(ClipboardReply {
                selection: None,
                data: Some(b"tmux".to_vec()),
                truncated: false,
            })
            .expect("answered");
        assert_eq!(id, request);
        assert_eq!(
            result,
            Ok(ClipboardData {
                mime_type: CLIPBOARD_TYPE.into(),
                data: b"tmux".to_vec(),
            })
        );
        assert!(tui.outstanding.is_none());
    }

    /// A reply with no id: after a cancel, the next read is sent at once and takes the next
    /// reply of its selection, which is the terminal's clipboard whichever query it answers.
    #[test]
    fn after_a_cancel_the_next_read_is_sent_and_answered() {
        let (_master, mut tui) = on_pty();
        let first = RequestId::next();
        tui.read(first, Selection::Clipboard, &["text/plain".into()], 64);
        tui.cancel(first);
        assert!(tui.outstanding.is_none());
        let second = RequestId::next();
        tui.control.clear();
        tui.read(second, Selection::Clipboard, &["text/plain".into()], 64);
        assert!(tui.failed_reads.is_empty());
        assert_eq!(tui.control, clipboard::query(Selection::Clipboard));
        // Another selection's reply answers neither.
        assert!(tui
            .clipboard_reply(ClipboardReply {
                selection: Some(Selection::Primary),
                data: Some(b"no".to_vec()),
                truncated: false,
            })
            .is_none());
        assert!(matches!(&tui.outstanding, Some(read) if read.request == second));
        let (id, result) = tui
            .clipboard_reply(clip_reply(Some(b"ok".to_vec())))
            .expect("the new read");
        assert_eq!(id, second);
        assert_eq!(
            result,
            Ok(ClipboardData {
                mime_type: CLIPBOARD_TYPE.into(),
                data: b"ok".to_vec(),
            })
        );
    }

    #[test]
    fn a_truncated_reply_fails_the_read() {
        let (_master, mut tui) = on_pty();
        let request = RequestId::next();
        tui.read(request, Selection::Clipboard, &["text/plain".into()], 1024);
        let (id, result) = tui
            .clipboard_reply(ClipboardReply {
                selection: Some(Selection::Clipboard),
                data: Some(vec![b'A'; 8]),
                truncated: true,
            })
            .expect("the read fails");
        assert_eq!(id, request);
        assert_eq!(
            result,
            Err(ServiceError::Failed(
                "the clipboard reply was cut short".into()
            ))
        );
        assert!(tui.outstanding.is_none());

        tui.editing = Some(LineEditor::from_text("ab"));
        let mut queue = VecDeque::new();
        tui.edit_key(&ctrl("v"), &mut queue);
        assert!(tui
            .clipboard_reply(ClipboardReply {
                selection: Some(Selection::Clipboard),
                data: Some(b"xy".to_vec()),
                truncated: true,
            })
            .is_none());
        assert_eq!(tui.editing.as_ref().unwrap().text(), "ab");
        assert!(tui.outstanding.is_none());
    }

    #[test]
    fn the_line_copies_the_whole_line_and_cut_clears_it() {
        let (_master, mut tui) = on_pty();
        let line = "https://example.test/a";
        tui.editing = Some(LineEditor::from_text(line));
        let mut queue = VecDeque::new();
        let mut release = ctrl("c");
        release.state = ButtonState::Released;
        tui.edit_key(&release, &mut queue);
        assert!(tui.control.is_empty());
        assert!(tui.clipboard_out.is_none());
        tui.edit_key(&ctrl("c"), &mut queue);
        assert_eq!(tui.editing.as_ref().unwrap().text(), line);
        assert!(!tui.editing.as_ref().unwrap().selected());
        assert!(tui.control.is_empty());
        assert_eq!(
            tui.clipboard_out.as_deref(),
            Some(clipboard::set(Selection::Clipboard, line.as_bytes()).as_slice())
        );
        assert!(!tui.editing_fresh);
        tui.clipboard_out = None;
        tui.edit_key(&ctrl("a"), &mut queue);
        assert!(tui.editing.as_ref().unwrap().selected());
        assert!(tui.control.is_empty());
        assert!(tui.clipboard_out.is_none());
        tui.edit_key(&ctrl("x"), &mut queue);
        assert_eq!(tui.editing.as_ref().unwrap().text(), "");
        assert!(tui.control.is_empty());
        assert_eq!(
            tui.clipboard_out.as_deref(),
            Some(clipboard::set(Selection::Clipboard, line.as_bytes()).as_slice())
        );
        assert!(tui.chrome_dirty);
    }

    #[test]
    fn location_focus_with_text_types_it_over_the_address() {
        let (_master, mut tui) = on_pty();
        let mut queue = VecDeque::new();
        // No line open: nothing to fill.
        tui.line_text(":".into(), &mut queue);
        assert!(tui.editing.is_none());
        tui.active_url = "https://example.test/a".into();
        tui.focus(KeyboardFocus::Chrome, &mut queue);
        tui.chrome_dirty = false;
        tui.line_text("/".into(), &mut queue);
        let editor = tui.editing.as_ref().unwrap();
        assert_eq!((editor.text(), editor.selected()), ("/", false));
        assert_eq!(editor.before_cursor(), "/");
        // Typed, so the address of a page the run opened does not replace it.
        assert!(!tui.editing_fresh);
        assert!(tui.chrome_dirty);
        assert!(queue.is_empty());
    }

    #[test]
    fn the_line_pastes_the_terminals_reply() {
        let (_master, mut tui) = on_pty();
        tui.editing = Some(LineEditor::from_text("ab"));
        let mut queue = VecDeque::new();
        tui.edit_key(&ctrl("v"), &mut queue);
        let pending = tui.outstanding.as_ref().expect("waiting");
        assert!(pending.for_line);
        assert_eq!(pending.line_gen, tui.line_gen);
        assert_eq!(tui.control, clipboard::query(Selection::Clipboard));
        let again = tui.control.clone();
        tui.edit_key(&ctrl("v"), &mut queue);
        assert_eq!(tui.control, again);
        assert!(tui
            .clipboard_reply(clip_reply(Some(b"xy".to_vec())))
            .is_none());
        assert_eq!(tui.editing.as_ref().unwrap().text(), "abxy");
        let mut selected = LineEditor::from_text("ab");
        selected.select_all();
        tui.editing = Some(selected);
        tui.edit_key(&ctrl("v"), &mut queue);
        assert!(tui.clipboard_reply(clip_reply(None)).is_none());
        assert_eq!(tui.editing.as_ref().unwrap().text(), "ab");
        assert!(tui.editing.as_ref().unwrap().selected());
        let due = Instant::now() + Duration::from_secs(2);
        tui.edit_key(&ctrl("v"), &mut queue);
        assert!(tui.expire_clipboard(due).is_none());
        assert!(tui.outstanding.is_none());
        // A paste after the timeout asks again, and the reply is pasted.
        tui.control.clear();
        tui.edit_key(&ctrl("v"), &mut queue);
        assert_eq!(tui.control, clipboard::query(Selection::Clipboard));
        assert!(tui
            .clipboard_reply(clip_reply(Some(b"yes".to_vec())))
            .is_none());
        assert!(tui.outstanding.is_none());
        // The line was selected, so the paste replaces it. A second reply has no read.
        assert_eq!(tui.editing.as_ref().unwrap().text(), "yes");
        assert!(tui
            .clipboard_reply(clip_reply(Some(b"nope".to_vec())))
            .is_none());
        assert_eq!(tui.editing.as_ref().unwrap().text(), "yes");
    }

    #[test]
    fn a_line_reply_is_dropped_when_the_line_closes() {
        let (_master, mut tui) = on_pty();
        tui.active_url = "https://one.test".into();
        tui.open_address();
        let asked = tui.line_gen;
        let mut queue = VecDeque::new();
        tui.edit_key(&ctrl("v"), &mut queue);
        assert!(matches!(
            &tui.outstanding,
            Some(pending) if pending.for_line && pending.line_gen == asked
        ));
        tui.close_address();
        tui.active_url = "https://two.test".into();
        tui.open_address();
        assert_ne!(tui.line_gen, asked);
        assert!(tui
            .clipboard_reply(clip_reply(Some(b"secret".to_vec())))
            .is_none());
        assert_eq!(tui.editing.as_ref().unwrap().text(), "https://two.test");
        assert!(tui.editing.as_ref().unwrap().selected());
        assert!(tui.outstanding.is_none());
    }

    #[cfg(feature = "engine-demo")]
    const DEMO_CONFIG: &str = "\
version = 1
[engines]
default = \"demo\"
[routing.demo]
schemes = [\"demo\"]
";

    /// The pty master stays open for as long as the app does. Closing it would drop the terminal.
    #[cfg(feature = "engine-demo")]
    struct DemoApp {
        _master: std::os::fd::OwnedFd,
        app: App,
    }

    #[cfg(feature = "engine-demo")]
    fn demo_app() -> DemoApp {
        demo_app_with(Paths {
            config: None,
            session: None,
        })
    }

    #[cfg(feature = "engine-demo")]
    fn demo_app_with(paths: Paths) -> DemoApp {
        let (master, slave) = crate::term::open_pty().expect("pty");
        rustix::termios::tcsetwinsize(
            &slave,
            rustix::termios::Winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .expect("winsize");
        let terminal = Terminal::enter(slave).expect("enter");
        let registry = crate::engines::build();
        let mut env = registry.environment(chrome_checks(), COLOR_NAMES);
        env.frontend = FrontendKind::Terminal;
        let config = sighurt_core::config::Config::parse(Some(DEMO_CONFIG), &env)
            .unwrap_or_else(|error| panic!("config: {error}"));
        let session = Session::new(
            BrowserState::new(config, env.clone()),
            env,
            registry,
            Services::new(|| {}),
            paths,
            None,
            Diagnostics::new(None),
            std::sync::Arc::new(|| {}),
        );
        DemoApp {
            _master: master,
            app: App {
                tui: bare_tui(terminal),
                session,
                input: VecDeque::new(),
                readable: false,
                config_changed: false,
                signals: Vec::new(),
                writable: None,
                motion: None,
                motion_due: None,
            },
        }
    }

    /// The grid's row `row` as text, trimmed.
    #[cfg(all(feature = "engine-demo", feature = "engine-wasm"))]
    fn grid_row(app: &App, row: u16) -> String {
        let grid = &app.tui.grid;
        let text: String = (0..grid.cols())
            .filter_map(|col| grid.cell(col, row))
            .map(|cell| cell.grapheme.clone())
            .collect();
        text.trim_end().to_owned()
    }

    /// Review 13's acceptance test: a tree change at an unchanged terminal size takes the
    /// resize path. The summary moves below the page, so the page's rows keep their number
    /// and move up one: the output queued for the old rows is dropped, everything is drawn
    /// again, home's text follows the page's origin and its links are hit where they are
    /// drawn now, and the editor's cursor is on the command line wherever the tree puts it.
    // Home's links are the internal pages, which the Wasm engine runs.
    #[cfg(all(feature = "engine-demo", feature = "engine-wasm"))]
    #[test]
    fn a_tree_change_at_the_same_size_moves_the_page_and_all_on_it() {
        use sighurt_api::ui::{Component, Kind};
        let leaf = |kind| Node::Leaf(Component::new(kind));
        let mut held = demo_app();
        let app = &mut held.app;
        app.tui.relayout();
        app.session.queue_mut().push_back(BrowserEvent::Start {
            session: None,
            open: Vec::new(),
        });
        app.run_core();
        for _ in 0..50 {
            app.write();
            if app.tui.home_drawn {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(app.tui.home_drawn, "{}", page_debug(app));
        let before = app.tui.page;
        assert_eq!((before.row, before.rows), (1, 22));
        let home_rows: Vec<String> = (1..23).map(|row| grid_row(app, row)).collect();
        // A link's place on the page, in page rows.
        let link = (0..before.rows).find_map(|row| {
            (0..before.cols).find_map(|col| app.tui.home.click(col, row).map(|url| (col, row, url)))
        });
        let (link_col, link_row, url) = link.expect("home has a link");
        // Output queued for the old rows, more than the pty takes at once.
        let _ = app.tui.terminal.write_frame(&vec![b'x'; 1 << 20]);

        let bottom = Node::Column(vec![
            leaf(Kind::PageView),
            leaf(Kind::Summary),
            leaf(Kind::CommandLine),
        ]);
        let metrics = app.tui.metrics.rect();
        app.tui.change_layout(bottom.clone());
        assert_eq!(
            app.tui.terminal.pending_len(),
            0,
            "the old rows' output is dropped"
        );
        assert!(app.tui.clear, "everything is drawn again");
        let after = app.tui.page;
        assert_eq!((after.row, after.rows, after.cols), (0, 22, 80));
        assert_eq!(
            app.tui.metrics.rect(),
            metrics,
            "the page's pixels are the same size"
        );
        // The same tree again changes nothing.
        app.tui.clear = false;
        app.tui.change_layout(bottom);
        assert!(!app.tui.clear);

        let mut out = Vec::new();
        app.draw_chrome(&mut out);
        let moved: Vec<String> = (0..22).map(|row| grid_row(app, row)).collect();
        assert_eq!(moved, home_rows, "home's text one row up");
        assert!(
            grid_row(app, 22).starts_with("[1/1]"),
            "{:?}",
            grid_row(app, 22)
        );
        // The link is hit where it is drawn now: the same page row, one terminal row up.
        assert_eq!(app.tui.home.click(link_col, link_row), Some(url));

        // The editor's cursor is on the command line: the last row, then the first.
        let open = "location.focus".parse::<Command>().unwrap();
        app.session
            .queue_mut()
            .push_back(BrowserEvent::Command(open));
        app.run_core();
        let mut out = Vec::new();
        app.draw_chrome(&mut out);
        assert_eq!(app.tui.page.cursor.map(|cursor| cursor.row), Some(23));
        app.tui.change_layout(Node::Column(vec![
            leaf(Kind::CommandLine),
            leaf(Kind::PageView),
        ]));
        let mut out = Vec::new();
        app.draw_chrome(&mut out);
        assert_eq!(app.tui.page.cursor.map(|cursor| cursor.row), Some(0));
        assert_eq!((app.tui.page.row, app.tui.page.rows), (1, 23));
        // Home's text was laid out again for the page's new height (text reflows).
        let generation = app.session.home_generation();
        assert!(app.tui.home.is(generation, 80, 23));
        assert!(grid_row(app, 0).starts_with('→'), "{:?}", grid_row(app, 0));
    }

    #[cfg(feature = "engine-demo")]
    fn shown_document(app: &App) -> Option<sighurt_api::ids::DocumentGeneration> {
        let view = app.session.shown_view().map(|(view, _)| view)?;
        app.session.core().view(view)?.document()
    }

    #[cfg(feature = "engine-demo")]
    fn settle_document(app: &mut App) -> sighurt_api::ids::DocumentGeneration {
        for _ in 0..8 {
            app.run_core();
            let _ = app.session.pump(&mut app.tui);
            if let Some(document) = shown_document(app) {
                return document;
            }
        }
        panic!("demo://pattern did not commit: {}", page_debug(app));
    }

    #[cfg(feature = "engine-demo")]
    fn page_debug(app: &mut App) -> String {
        let queued = app
            .session
            .queue_mut()
            .iter()
            .map(|event| format!("{event:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let core = app.session.core();
        let tab = core.tabs().nth(core.active());
        format!(
            "tabs={} url={:?} error={:?} views={} queue={queued}",
            core.tabs().len(),
            tab.as_ref().and_then(|tab| tab.url),
            tab.as_ref().and_then(|tab| tab.error),
            core.views().count(),
        )
    }

    #[cfg(feature = "engine-demo")]
    fn press_page(app: &mut App, letter: &str) {
        let seat = app.tui.seat;
        app.session.queue_mut().push_back(BrowserEvent::Keyboard {
            event: InputEvent {
                seat,
                kind: InputKind::Key(KeyEvent {
                    code: KeyCode(0),
                    key: Key::Character(letter.into()),
                    state: ButtonState::Pressed,
                    repeat: false,
                    modifiers: Modifiers::default(),
                    consumed: Modifiers::default(),
                    text: Some(letter.into()),
                }),
            },
            at: Instant::now(),
        });
        app.run_core();
    }

    #[cfg(feature = "engine-demo")]
    fn request_clipboard(
        app: &mut App,
        document: sighurt_api::ids::DocumentGeneration,
    ) -> RequestId {
        let view = app.session.shown_view().expect("shown").0;
        let request = RequestId::next();
        app.session.queue_mut().push_back(BrowserEvent::Engine {
            engine: "demo".into(),
            event: sighurt_api::events::EngineEvent::ServiceRequested(
                sighurt_api::services::ServiceRequest {
                    id: request,
                    view,
                    document,
                    origin: Some("demo://pattern".into()),
                    service: sighurt_api::services::Service::ClipboardRead {
                        selection: Selection::Clipboard,
                        mime_types: vec!["text/plain".into()],
                        limit: 1024,
                    },
                },
            ),
            at: Instant::now(),
        });
        app.tui.control.clear();
        app.run_core();
        request
    }

    #[cfg(feature = "engine-demo")]
    #[test]
    fn a_page_read_reaches_clipboard_done() {
        let mut held = demo_app();
        let app = &mut held.app;
        app.session.queue_mut().push_back(BrowserEvent::Start {
            session: None,
            open: vec![OpenRequest {
                input: "demo://pattern".into(),
                engine: Some("demo".into()),
            }],
        });
        let document = settle_document(app);
        // A key the user pressed in the page: `j`, which NORMAL sends the page as a key of its
        // own (an unbound key would be taken, and activate nothing).
        press_page(app, "j");
        let request = request_clipboard(app, document);
        let control = app.tui.control.clone();
        let query = clipboard::query(Selection::Clipboard);
        if control != query {
            panic!(
                "the read never asked the terminal: {} bytes={control:?}",
                page_debug(app)
            );
        }
        let (id, result) = app
            .tui
            .expire_clipboard(Instant::now() + Duration::from_secs(2))
            .expect("the read is due");
        assert_eq!(id, request);
        app.session.clipboard_done(id, result);
        let failed = clipboard_answer(app, request);
        assert_eq!(
            failed,
            Some(Err(ServiceError::Failed(
                "the terminal didn't answer".into()
            )))
        );
        app.run_core();
        press_page(app, "j");
        // The timed-out read is given up, so the page may ask again at once.
        let request = request_clipboard(app, document);
        assert_eq!(app.tui.control, clipboard::query(Selection::Clipboard));
        app.event(TermEvent::Clipboard(clip_reply(Some(b"hej".to_vec()))));
        assert_eq!(
            clipboard_answer(app, request),
            Some(Ok(sighurt_api::services::ServiceReply::Clipboard(
                ClipboardData {
                    mime_type: CLIPBOARD_TYPE.into(),
                    data: b"hej".to_vec(),
                }
            )))
        );
    }

    /// One pointer motion per [`MOTION_INTERVAL`]: the latest waits, and goes before the next
    /// event of another kind, or once its time has come.
    #[cfg(feature = "engine-demo")]
    #[test]
    fn pointer_motion_is_paced_and_keeps_its_order() {
        let mut held = demo_app();
        let app = &mut held.app;
        let mouse = |column, motion, state| MouseEvent {
            column,
            row: 5,
            button: Some(PointerButton::Left),
            state,
            modifiers: Modifiers::default(),
            motion,
            wheel: None,
        };
        app.event(TermEvent::Mouse(mouse(1, false, ButtonState::Pressed)));
        assert!(app.motion.is_none() && app.motion_due.is_none());
        app.event(TermEvent::Mouse(mouse(1, true, ButtonState::Pressed)));
        assert!(app.motion.is_none());
        let due = app.motion_due.expect("paced");
        assert!(due <= Instant::now() + MOTION_INTERVAL);
        // Far enough ahead that a slow machine does not reach it during the test.
        let due = Instant::now() + Duration::from_secs(60);
        app.motion_due = Some(due);
        app.event(TermEvent::Mouse(mouse(2, true, ButtonState::Pressed)));
        app.event(TermEvent::Mouse(mouse(3, true, ButtonState::Pressed)));
        assert_eq!(app.motion, Some(mouse(3, true, ButtonState::Pressed)));
        assert_eq!(app.motion_due, Some(due));
        // The release hands the held motion on first.
        app.event(TermEvent::Mouse(mouse(3, false, ButtonState::Released)));
        assert!(app.motion.is_none());
        // A held motion goes once its time has come, with no other event.
        app.motion_due = Some(due);
        app.event(TermEvent::Mouse(mouse(4, true, ButtonState::Pressed)));
        assert!(app.motion.is_some());
        app.motion_due = Some(Instant::now());
        assert!(app.drain_input());
        assert!(app.motion.is_none());
    }

    /// Home that came to the front by itself (a page's tab closed itself) gets no keys until
    /// the user takes it: in INSERT, Tab is dropped, and after a left press in its rows off any link
    /// (`BrowserEvent::ChromePagePress`) Tab focuses its first link. Home's links are sig's own
    /// pages, which need the Wasm engine: with the demo engine alone home has none (this failed
    /// that way on Linux as on macOS, run 43830229164).
    #[cfg(all(feature = "engine-demo", feature = "engine-wasm"))]
    #[test]
    fn a_press_in_home_off_its_links_lifts_the_input_hold() {
        use sighurt_api::events::{EngineEvent, OpenDisposition};
        let mut held = demo_app();
        let app = &mut held.app;
        app.session.queue_mut().push_back(BrowserEvent::Start {
            session: None,
            open: vec![OpenRequest {
                input: "demo://pattern".into(),
                engine: Some("demo".into()),
            }],
        });
        let document = settle_document(app);
        let command = |app: &mut App, text: &str| {
            let command = text.parse::<Command>().expect("command");
            app.session
                .queue_mut()
                .push_back(BrowserEvent::Command(command));
            app.run_core();
        };
        command(app, "tab.new");
        command(app, "tab.select 1");
        // INSERT, where the keymap gives the page every key.
        let seat = app.tui.seat;
        for state in [ButtonState::Pressed, ButtonState::Released] {
            let key = KeyEvent {
                code: KeyCode(1),
                state,
                ..named("Escape")
            };
            let event = InputEvent {
                seat,
                kind: InputKind::Key(key),
            };
            let at = Instant::now();
            app.session
                .queue_mut()
                .push_back(BrowserEvent::Keyboard { event, at });
            app.run_core();
        }
        // A click in the page, which opens a tab of its own; that tab closes itself.
        let first = app.session.shown_view().expect("shown").0;
        for state in [ButtonState::Pressed, ButtonState::Released] {
            let event = InputEvent {
                seat,
                kind: InputKind::Pointer(PointerEvent::Button {
                    button: PointerButton::Left,
                    state,
                    position: SurfacePoint { x: 10.0, y: 10.0 },
                    modifiers: Modifiers::default(),
                }),
            };
            let at = Instant::now();
            let queue = app.session.queue_mut();
            queue.push_back(BrowserEvent::Pointer {
                view: first,
                event,
                at,
            });
            app.run_core();
        }
        let engine = |app: &mut App, event| {
            app.session.queue_mut().push_back(BrowserEvent::Engine {
                engine: "demo".into(),
                event,
                at: Instant::now(),
            });
            app.run_core();
        };
        engine(
            app,
            EngineEvent::OpenRequested {
                view: first,
                document,
                url: "demo://pattern".into(),
                disposition: OpenDisposition::NewView,
            },
        );
        let tabs = app.session.core().tabs().len();
        assert_eq!(tabs, 3, "{}", page_debug(app));
        let popup = app
            .session
            .core()
            .tabs()
            .position(|tab| matches!(tab.content, Content::Blank))
            .expect("the page's new tab, loading")
            + 1;
        command(app, &format!("tab.select {popup}"));
        let popup_document = settle_document(app);
        let popup = app.session.shown_view().expect("shown").0;
        assert_ne!(popup, first);
        engine(
            app,
            EngineEvent::CloseRequested {
                view: popup,
                document: popup_document,
            },
        );
        let home = app.shows_home();
        assert!(home, "{}", page_debug(app));
        let notice = app.tui.notice.clone().unwrap_or_default();
        assert!(notice.contains("came to the front by itself"), "{notice:?}");
        for _ in 0..50 {
            app.write();
            if app.tui.home_drawn {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(app.tui.home_drawn, "home is not drawn");
        let tab = |app: &mut App| {
            let key = KeyEvent {
                code: KeyCode(15),
                ..named("Tab")
            };
            for state in [ButtonState::Pressed, ButtonState::Released] {
                let event = InputEvent {
                    seat,
                    kind: InputKind::Key(KeyEvent {
                        state,
                        ..key.clone()
                    }),
                };
                let at = Instant::now();
                app.session
                    .queue_mut()
                    .push_back(BrowserEvent::Keyboard { event, at });
                app.run_core();
            }
        };
        tab(app);
        assert_eq!(app.tui.home.focused_url(), None, "Tab reached home");
        // The heading's row: no link there.
        let page = app.tui.page;
        for state in [ButtonState::Pressed, ButtonState::Released] {
            app.event(TermEvent::Mouse(MouseEvent {
                column: page.cols - 1,
                row: page.row,
                button: Some(PointerButton::Left),
                state,
                modifiers: Modifiers::default(),
                motion: false,
                wheel: None,
            }));
            app.run_core();
        }
        assert_eq!(app.tui.home.focused_url(), None, "a link was pressed");
        tab(app);
        assert!(
            app.tui.home.focused_url().is_some(),
            "Tab did not reach home after the press: {}",
            page_debug(app)
        );
    }

    #[cfg(feature = "engine-demo")]
    fn clipboard_answer(
        app: &mut App,
        request: RequestId,
    ) -> Option<Result<sighurt_api::services::ServiceReply, ServiceError>> {
        app.session
            .queue_mut()
            .iter()
            .find_map(|event| match event {
                BrowserEvent::ServiceDone {
                    request: id,
                    result,
                } if *id == request => Some(result.clone()),
                _ => None,
            })
    }

    fn typed(text: &str) -> KeyEvent {
        KeyEvent {
            code: KeyCode(0),
            key: Key::Character(text.into()),
            state: ButtonState::Pressed,
            repeat: false,
            modifiers: Modifiers::default(),
            consumed: Modifiers::default(),
            text: Some(text.into()),
        }
    }

    fn named(name: &str) -> KeyEvent {
        KeyEvent {
            key: Key::Named(name.into()),
            text: None,
            ..typed("x")
        }
    }

    fn commands(queue: &VecDeque<BrowserEvent>) -> Vec<String> {
        queue
            .iter()
            .filter_map(|event| match event {
                BrowserEvent::Command(command) => Some(command.to_string()),
                _ => None,
            })
            .collect()
    }

    /// What is typed in the address line completes from the history: the rest of the address
    /// shows while the cursor is at the end, Tab takes the exact address, and neither the
    /// address the line opened with, a command line nor the find field completes.
    #[cfg(feature = "engine-demo")]
    #[test]
    fn the_address_line_completes_from_the_history() {
        const URL: &str = "https://www.example.com/page";
        let dir = std::env::temp_dir().join(format!("sighurt-tui-history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let seeded = format!(
            "version = 1\n[[visits]]\nurl = \"{URL}\"\ntitle = \"Example\"\nlast = {now}\ncount = 2\n"
        );
        std::fs::write(dir.join("history.toml"), seeded).unwrap();
        let mut demo = demo_app_with(Paths {
            config: None,
            session: Some(dir.join("session.toml")),
        });
        let app = &mut demo.app;
        // The file is read on a thread; the loop takes it as it would.
        let started = Instant::now();
        while app.session.history_generation() == 0 {
            app.session.service_completions(&mut app.tui);
            assert!(started.elapsed() < Duration::from_secs(5), "never read");
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut queue = VecDeque::new();
        let key = |app: &mut App, key: KeyEvent, queue: &mut VecDeque<BrowserEvent>| {
            let event = InputEvent {
                seat: app.tui.seat,
                kind: InputKind::Key(key),
            };
            app.tui.chrome_input(event, queue);
            app.sync_completion();
        };
        app.tui.focus(KeyboardFocus::Chrome, &mut queue);
        assert!(
            !app.sync_completion(),
            "the address it opened with is not typed"
        );
        for letter in ["e", "x", "a"] {
            key(app, typed(letter), &mut queue);
        }
        assert_eq!(app.tui.ghost_suffix(), Some("mple.com/page"));
        key(app, named("ArrowLeft"), &mut queue);
        assert_eq!(app.tui.ghost_suffix(), None, "the cursor is off the end");
        key(app, named("ArrowRight"), &mut queue);
        assert_eq!(
            app.tui.editing.as_ref().unwrap().text(),
            "exa",
            "Right only moved"
        );
        assert_eq!(app.tui.ghost_suffix(), Some("mple.com/page"));
        key(app, named("Tab"), &mut queue);
        assert_eq!(app.tui.editing.as_ref().unwrap().text(), URL);
        assert_eq!(app.tui.ghost_suffix(), None);
        key(app, named("Enter"), &mut queue);
        assert_eq!(commands(&queue), [format!("page.open {URL}")]);
        queue.clear();

        // A command line, and the find field, never complete.
        app.tui.focus(KeyboardFocus::Chrome, &mut queue);
        for letter in [":", "e", "x"] {
            key(app, typed(letter), &mut queue);
        }
        assert_eq!(app.tui.ghost_suffix(), None);
        app.tui.find_field(String::new(), &mut queue);
        for letter in ["e", "x"] {
            key(app, typed(letter), &mut queue);
        }
        assert!(app.tui.finding);
        assert_eq!(app.tui.ghost_suffix(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_find_field_searches_as_it_is_typed_and_enter_and_escape_close_it() {
        let (_master, mut tui) = on_pty();
        let mut queue = VecDeque::new();
        tui.focus(KeyboardFocus::Chrome, &mut queue);
        tui.find_field("old".into(), &mut queue);
        assert!(tui.finding);
        let editor = tui.editing.as_ref().unwrap();
        assert_eq!((editor.text(), editor.selected()), ("old", true));
        assert!(queue.is_empty(), "opening searches nothing");
        let key = |tui: &mut Tui, key: KeyEvent, queue: &mut VecDeque<BrowserEvent>| {
            let event = InputEvent {
                seat: tui.seat,
                kind: InputKind::Key(key),
            };
            tui.chrome_input(event, queue);
        };
        // Typing replaces the selected text and searches each edit.
        key(&mut tui, typed("p"), &mut queue);
        key(&mut tui, typed("a"), &mut queue);
        assert_eq!(commands(&queue), ["page.find p", "page.find pa"]);
        queue.clear();
        // A space at the end searches nothing new; motion neither.
        key(&mut tui, typed(" "), &mut queue);
        key(&mut tui, named("ArrowLeft"), &mut queue);
        assert!(queue.is_empty(), "{queue:?}");
        // Emptied: the search stops.
        for _ in 0..3 {
            key(&mut tui, named("Backspace"), &mut queue);
        }
        assert_eq!(commands(&queue), ["page.find p", "page.find-stop"]);
        queue.clear();
        // Enter keeps the search and gives the page the keyboard.
        key(&mut tui, typed("q"), &mut queue);
        key(&mut tui, named("Enter"), &mut queue);
        assert_eq!(commands(&queue), ["page.find q"]);
        assert!(queue.contains(&BrowserEvent::Focus(KeyboardFocus::Page)));
        assert!(tui.editing.is_none() && !tui.finding);
        queue.clear();
        // Escape ends it.
        tui.focus(KeyboardFocus::Chrome, &mut queue);
        tui.find_field("q".into(), &mut queue);
        key(&mut tui, named("Escape"), &mut queue);
        assert_eq!(
            queue.iter().collect::<Vec<_>>(),
            [
                &BrowserEvent::Focus(KeyboardFocus::Page),
                &BrowserEvent::Command(Command::PageFindStop)
            ]
        );
        assert!(tui.editing.is_none() && !tui.finding);
        queue.clear();
        // The core moving the focus closes it and keeps the search; location.focus is the
        // address line again.
        tui.focus(KeyboardFocus::Chrome, &mut queue);
        tui.find_field("q".into(), &mut queue);
        tui.focus(KeyboardFocus::Page, &mut queue);
        assert!(tui.editing.is_none() && !tui.finding && queue.is_empty());
        tui.focus(KeyboardFocus::Chrome, &mut queue);
        tui.find_field("q".into(), &mut queue);
        tui.focus(KeyboardFocus::Chrome, &mut queue);
        assert!(tui.editing.is_some() && !tui.finding);
        assert!(queue.is_empty());
    }

    #[cfg(feature = "engine-demo")]
    #[test]
    fn text_mode_finds_in_the_pages_text_and_a_mode_change_ends_the_search() {
        let mut held = demo_app();
        let app = &mut held.app;
        app.tui.relayout();
        assert!(app.tui.text_mode, "a pty without pixels is text");
        app.session.queue_mut().push_back(BrowserEvent::Start {
            session: None,
            open: vec![OpenRequest {
                input: "demo://pattern".into(),
                engine: Some("demo".into()),
            }],
        });
        settle_document(app);
        let view = app.session.shown_view().expect("shown").0;
        for _ in 0..8 {
            app.sync_semantics();
            let _ = app.session.pump(&mut app.tui);
            app.run_core();
            if app.tui.text.has(view) {
                break;
            }
        }
        assert!(app.tui.text.has(view), "{}", page_debug(app));
        let find = |app: &mut App, command: &str| {
            let command = command.parse::<Command>().unwrap();
            app.session
                .queue_mut()
                .push_back(BrowserEvent::Command(command));
            app.run_core();
            let core = app.session.core();
            let tab = core.tabs().nth(core.active()).unwrap();
            let engine = tab_engine(core, &tab);
            tab.find.and_then(|find| find_indicator(find, engine, true))
        };
        // "page": the paragraph and the two links' labels.
        assert_eq!(find(app, "page.find page").as_deref(), Some("1 of 3"));
        assert_eq!(find(app, "page.find-next").as_deref(), Some("2 of 3"));
        assert_eq!(find(app, "page.find-previous").as_deref(), Some("1 of 3"));
        assert_eq!(find(app, "page.find-previous").as_deref(), Some("3 of 3"));
        assert_eq!(find(app, "page.find Page").as_deref(), Some("no matches"));
        assert_eq!(find(app, "page.find PAGE").as_deref(), Some("no matches"));
        assert_eq!(find(app, "page.find pAge").as_deref(), Some("no matches"));
        assert_eq!(find(app, "page.find text").as_deref(), Some("1 of 1"));
        // The match is drawn: the bottom line and the highlight.
        let mut out = Vec::new();
        app.draw_chrome(&mut out);
        let rows = app.tui.grid.rows();
        let bottom: String = (0..app.tui.grid.cols())
            .filter_map(|col| app.tui.grid.cell(col, rows - 1))
            .map(|cell| cell.grapheme.clone())
            .collect();
        assert!(bottom.trim_end().ends_with("/text 1 of 1"), "{bottom}");
        let reversed: String = (0..rows)
            .flat_map(|row| (0..app.tui.grid.cols()).map(move |col| (col, row)))
            .filter_map(|(col, row)| app.tui.grid.cell(col, row))
            .filter(|cell| cell.attrs.reverse)
            .map(|cell| cell.grapheme.clone())
            .collect();
        assert_eq!(reversed, "text");
        // Leaving text mode ends the search and says so.
        app.tui.mode_override = Some(false);
        app.tui.relayout();
        assert!(!app.tui.text_mode);
        assert!(app
            .tui
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("Searches in pages ended")));
        app.run_core();
        let core = app.session.core();
        assert!(core.tabs().nth(core.active()).unwrap().find.is_none());
    }

    /// The text page of the shown view, once its snapshot came.
    #[cfg(feature = "engine-demo")]
    fn wait_for_page(app: &mut App) -> ViewId {
        let view = app.session.shown_view().expect("shown").0;
        for _ in 0..8 {
            app.sync_semantics();
            let _ = app.session.pump(&mut app.tui);
            app.run_core();
            if app.tui.text.has(view) {
                break;
            }
        }
        assert!(app.tui.text.has(view), "{}", page_debug(app));
        view
    }

    /// The active tab's search as the bottom line says it with the field open.
    #[cfg(feature = "engine-demo")]
    fn found(app: &App) -> Option<String> {
        let core = app.session.core();
        let tab = core.tabs().nth(core.active()).unwrap();
        let engine = tab_engine(core, &tab);
        tab.find.and_then(|find| find_indicator(find, engine, true))
    }

    #[cfg(feature = "engine-demo")]
    fn run(app: &mut App, command: &str) {
        let command = command.parse::<Command>().unwrap();
        app.session
            .queue_mut()
            .push_back(BrowserEvent::Command(command));
        app.run_core();
    }

    #[cfg(feature = "engine-demo")]
    fn start_demo(app: &mut App, pages: &[&str]) {
        app.tui.relayout();
        assert!(app.tui.text_mode, "a pty without pixels is text");
        app.session.queue_mut().push_back(BrowserEvent::Start {
            session: None,
            open: pages
                .iter()
                .map(|page| OpenRequest {
                    input: (*page).into(),
                    engine: Some("demo".into()),
                })
                .collect(),
        });
        settle_document(app);
    }

    #[cfg(feature = "engine-demo")]
    #[test]
    fn a_search_before_the_pages_text_is_answered_when_the_text_comes() {
        let mut held = demo_app();
        let app = &mut held.app;
        start_demo(app, &["demo://pattern"]);
        let view = app.session.shown_view().expect("shown").0;
        assert!(!app.tui.text.has(view), "no snapshot yet");
        run(app, "page.find page");
        assert_eq!(found(app), None, "nothing is said before the text comes");
        wait_for_page(app);
        assert_eq!(found(app).as_deref(), Some("1 of 3"));
        // A new snapshot of the same document with other matches is answered again.
        run(app, "page.find pressed");
        assert_eq!(found(app).as_deref(), Some("no matches"));
        let document = app.session.core().view(view).unwrap().document().unwrap();
        let semantic = |action| BrowserEvent::Semantic {
            view,
            document,
            action,
            link: None,
            at: Instant::now(),
        };
        app.session.queue_mut().push_back(semantic(
            sighurt_api::semantic::SemanticAction::Activate(sighurt_api::semantic::NodeId(10)),
        ));
        app.run_core();
        for _ in 0..4 {
            let _ = app.session.pump(&mut app.tui);
            app.run_core();
        }
        assert_eq!(
            found(app).as_deref(),
            Some("1 of 1"),
            "the field says pressed"
        );
    }

    #[cfg(feature = "engine-demo")]
    #[test]
    fn a_mode_change_ends_every_search_and_a_hidden_tabs_moves_go_nowhere() {
        let mut held = demo_app();
        let app = &mut held.app;
        start_demo(app, &["demo://pattern", "demo://resize"]);
        let first = wait_for_page(app);
        run(app, "page.find page");
        assert_eq!(found(app).as_deref(), Some("1 of 3"));
        let search = app.tui.searches[&first].search;
        // The second tab, then graphics: the hidden first tab's search was the text finder's.
        run(app, "tab.select 2");
        settle_document(app);
        app.tui.mode_override = Some(false);
        app.tui.relayout();
        assert!(app
            .tui
            .notice
            .as_deref()
            .is_some_and(|notice| notice.contains("Searches in pages ended")));
        app.run_core();
        // Its moves reach neither finder.
        let mut queue = VecDeque::new();
        assert!(app
            .tui
            .find(first, &FindCommand::Next { search }, &mut queue));
        assert!(queue.is_empty());
        // Shown again, it ends.
        run(app, "tab.select 1");
        settle_document(app);
        app.run_core();
        assert_eq!(found(app), None);
        assert!(app.session.core().view(first).unwrap().find().is_none());
        assert!(!app.tui.searches.contains_key(&first));
        assert!(!app.tui.orphaned.contains(&first));
        // A new search there is the engine's now, and works.
        run(app, "page.find page");
        for _ in 0..4 {
            let _ = app.session.pump(&mut app.tui);
            app.run_core();
        }
        assert_eq!(found(app).as_deref(), Some("1 of 3"));
    }

    /// A snapshot of a paragraph and a link.
    fn link_snapshot(document: sighurt_api::ids::DocumentGeneration) -> Box<SemanticSnapshot> {
        use sighurt_api::semantic::{NodeId, NodeKind, SemanticNode};
        let node = |id, kind| SemanticNode {
            id: NodeId(id),
            kind,
            ..SemanticNode::default()
        };
        let mut root = node(1, NodeKind::Document);
        let mut p = node(2, NodeKind::Paragraph);
        p.text = Some("hello".into());
        let mut link = node(3, NodeKind::Link);
        link.text = Some("go".into());
        link.href = Some("https://x.test/".into());
        root.children.extend([p.id, link.id]);
        Box::new(SemanticSnapshot {
            document,
            root: NodeId(1),
            nodes: vec![root, p, link],
            focus: None,
            truncated: false,
        })
    }

    fn named_key(tui: &Tui, name: &str, shift: bool) -> InputEvent {
        InputEvent {
            seat: tui.seat,
            kind: InputKind::Key(KeyEvent {
                code: KeyCode(0),
                key: sighurt_api::input::Key::Named(name.into()),
                state: ButtonState::Pressed,
                repeat: false,
                modifiers: Modifiers {
                    shift,
                    ..Modifiers::default()
                },
                consumed: Modifiers::default(),
                text: None,
            }),
        }
    }

    #[test]
    fn the_focused_link_is_told_to_the_core_only_when_it_changes() {
        let (_master, mut tui) = on_pty();
        let (view, document) = (ViewId::next(), sighurt_api::ids::DocumentGeneration::next());
        tui.text_mode = true;
        tui.semantic_on.insert(view);
        tui.shown_view = Some(view);
        tui.text.snapshot(view, link_snapshot(document));
        let mut queue = VecDeque::new();
        // Nothing focused: nothing to say.
        assert!(!tui.link_changes(&mut queue));
        // Tab focuses the link, through the page's input.
        let tab = named_key(&tui, "Tab", false);
        assert!(tui.page_input(view, &tab, None, false, false, &mut queue));
        assert_eq!(
            queue.pop_front(),
            Some(BrowserEvent::LinkFocused {
                view,
                document,
                link: Some("https://x.test/".into()),
            })
        );
        assert!(queue.is_empty());
        // The same focus is not told again.
        assert!(!tui.link_changes(&mut queue));
        // Shift-Tab leaves the link for nothing: told `None`, once.
        let back = named_key(&tui, "Tab", true);
        tui.page_input(view, &back, None, false, false, &mut queue);
        tui.page_input(view, &back, None, false, false, &mut queue);
        let told: Vec<_> = queue.drain(..).collect();
        assert!(
            told.iter().all(|e| matches!(
                e,
                BrowserEvent::LinkFocused { link, .. } if link.as_deref().is_none_or(|l| l == "https://x.test/")
            )),
            "{told:?}"
        );
        // Focus the link again, then leave text mode: the core is told `None`.
        let mut queue = VecDeque::new();
        tui.page_input(view, &tab, None, false, false, &mut queue);
        tui.page_input(view, &tab, None, false, false, &mut queue);
        queue.clear();
        tui.link_changes(&mut queue);
        let focused = tui.link_told.contains_key(&view);
        tui.text_mode = false;
        assert!(tui.link_changes(&mut queue) || !focused);
        assert!(!tui.link_told.contains_key(&view));
        if focused {
            assert_eq!(
                queue.pop_back(),
                Some(BrowserEvent::LinkFocused {
                    view,
                    document,
                    link: None,
                })
            );
        }
    }

    #[test]
    fn page_scroll_moves_the_text_and_graphics_gets_the_target_size() {
        use sighurt_api::commands::{ScrollAmount, ScrollDirection};
        use std::num::NonZeroU16;
        let (_master, mut tui) = on_pty();
        let (view, document) = (ViewId::next(), sighurt_api::ids::DocumentGeneration::next());
        // Text mode: 24 rows of terminal; make the document longer than the page.
        tui.text_mode = true;
        tui.semantic_on.insert(view);
        tui.text.set_area(40, 10);
        tui.text.snapshot(view, long_snapshot(document));
        let place = |tui: &Tui| tui.text.place(view).unwrap().0;
        assert_eq!(place(&tui), 0);
        let down = ScrollDirection::Down;
        assert_eq!(tui.scroll(view, down, ScrollAmount::Half), None);
        assert_eq!(place(&tui), 5);
        let three = ScrollAmount::Lines(NonZeroU16::new(3).unwrap());
        assert_eq!(tui.scroll(view, down, three), None);
        assert_eq!(place(&tui), 8);
        assert_eq!(tui.scroll(view, ScrollDirection::Up, three), None);
        assert_eq!(place(&tui), 5);
        assert_eq!(tui.scroll(view, ScrollDirection::Right, three), None);
        assert_eq!(place(&tui), 5);
        // Graphics mode: the target's logical size goes to the runtime.
        tui.text_mode = false;
        tui.graphics = true;
        assert_eq!(
            tui.scroll(view, down, ScrollAmount::Half),
            None,
            "no target"
        );
        let (target, handle) = TermTarget::new(tui.metrics);
        let id = TargetId::next();
        drop(target);
        drop(handle);
        tui.views.insert(view, id);
        let size = tui.metrics.rect().size();
        assert_eq!(tui.scroll(view, down, ScrollAmount::Half), Some(size));
    }

    fn long_snapshot(document: sighurt_api::ids::DocumentGeneration) -> Box<SemanticSnapshot> {
        use sighurt_api::semantic::{NodeId, NodeKind, SemanticNode};
        let node = |id, kind| SemanticNode {
            id: NodeId(id),
            kind,
            ..SemanticNode::default()
        };
        let mut root = node(1, NodeKind::Document);
        let mut nodes = vec![];
        for i in 0..40u64 {
            let mut p = node(100 + i, NodeKind::Paragraph);
            p.text = Some(format!("paragraph {i}"));
            root.children.push(p.id);
            nodes.push(p);
        }
        nodes.insert(0, root);
        Box::new(SemanticSnapshot {
            document,
            root: NodeId(1),
            nodes,
            focus: None,
            truncated: false,
        })
    }

    #[test]
    fn the_terminal_title_is_the_page_title_made_safe() {
        assert_eq!(window_title("Example"), "Example \u{2014} Sighurt");
        assert_eq!(window_title(""), "Sighurt");
        assert_eq!(
            window_title("a\x1b]0;evil\x07b\u{9b}c\x7f"),
            "ab \u{2014} Sighurt"
        );
        let long = window_title(&"\u{e9}".repeat(500));
        assert_eq!(
            long.chars().count(),
            128 + " \u{2014} Sighurt".chars().count()
        );
    }
}
