//! A demo engine that exists to test the host, the chrome and the engine contract without
//! building Servo (`sig` with `--no-default-features --features frontend-gui,engine-demo`).
//!
//! Implements `sighurt_api::engine::EngineRuntime` with CPU drawing through a
//! [`CpuTarget`](sighurt_api::present::CpuTarget) ([`DemoRuntime`]). `sig` binds it to the
//! Wayland host's shared-memory target lease, or to the terminal's CPU target. Its pages, by URL
//! ([`Page`]):
//!
//! - `demo:pattern`: a static pattern. It paints once per size and then does nothing while idle.
//! - `demo:animation`: an animation paced by the host's frame callbacks: after each presented
//!   frame it asks for the next one (`FrameReady`), and the host issues the permit when the
//!   compositor's callback comes. It never runs a timer, and stops while hidden.
//! - `demo:slow`: a slow frame. After each resize (and each click) its frame for the new layout
//!   is ready only [`SLOW_FRAME`] later, longer than the host's resize grace period, so the
//!   host's slow-resize fallback shows. It waits with a pump deadline and never blocks the loop.
//! - `demo:resize`: follows every resize and scale change: a checkerboard of 16-logical-pixel
//!   squares framed by a one-buffer-pixel red border, and crosshairs where the pointer is, with
//!   the pointer's surface-local and buffer positions as status text. A screenshot shows
//!   whether buffer size, scale and input coordinates agree.
//! - `demo:error`: a recoverable error: the navigation fails and the previous page stays.
//! - `demo:crash`: another: a click or key press fails the view (`ViewFailed`), and reloading
//!   recovers it.
//! - `demo:fullscreen`: an element fullscreen, as a video's button asks for it: a click or Enter
//!   reports `FullscreenChanged { fullscreen: true }`, and `ExitFullscreen` leaves it
//!   (`FullscreenChanged { fullscreen: false }`). `demo:fullscreen-unasked` reports `true` as
//!   it commits, with no click: what a page may not do by itself.
//! - `demo:open-sig`: a click asks to open `sig://help` in the page's own view and in a new
//!   tab, as a hostile page would: the browser refuses both.
//! - `demo:ask-alert`, `demo:ask-confirm`, `demo:ask-prompt`, `demo:ask-leave`,
//!   `demo:ask-select`, `demo:ask-credentials`, `demo:ask-permission`: a click, a fresh key
//!   press (not a repeat, not Escape) or activating the button in text mode asks the matching question as a `ServiceRequested`
//!   (`Service::Ask`, or `Service::Permission(Camera)`), at most one in flight per view. The
//!   answer becomes the page's whole title: `answer: yes`, `answer: no`, `answer: text <t>`,
//!   `answer: choice <i>`, `answer: credentials <user> <n>` (`n`: the password's length in
//!   bytes), `answer: granted`, `answer: cancelled` (any error to an `Ask`) or
//!   `answer: denied` (any error to the permission). A new document reports `ServiceCancelled`
//!   for a question still open and ignores a late answer to an old request.
//! - `demo:ask-loop`: each click asks an alert, and every answer asks the next at once, as a
//!   hostile page's alert loop does; the title counts: `answer: alerts <n>`. An error ends it
//!   with `answer: cancelled`.
//! - `demo:ask-later`: a click asks a confirm only [`ASK_LATER`] after, with a pump deadline,
//!   so a test can switch tabs meanwhile.
//!
//! - `demo:hints`: a page of link-hint targets at fixed places ([`HINTS_PAGE`]: three links, two
//!   buttons' worth of controls, a text field, one element half outside a small view and one
//!   below the first 400 logical pixels), painted in flat colours whatever the view's size.
//!   Activating the button counts in the title, the checkbox toggles; one link asks to open
//!   `sig://help`, which the browser refuses. `demo:hints-many` is [`MANY_COUNT`] small links
//!   in a grid, more than one answer to [`EngineCommand::Hints`] may hold. `demo:picture` is a
//!   picture target ([`PICTURE_PNG`] as the `data:` address [`PICTURE_URL`]) and a link, for
//!   `page.hint image`.
//!
//! - `demo:copy-image`: a click asks for a `ClipboardWrite` of one `image/png` item, [`DEMO_PNG`],
//!   as a site's "copy image" button does.
//!
//! `page.paste` (`EngineCommand::Paste`) asks for a `Service::Paste` with files, and reports what
//! the browser answered: the text is typed into the page, a picture or copied files are named
//! (`pasted file <name> <type> <bytes> bytes`) and answered `PasteOutcome::Claimed`.
//!
//! `page.copy` (`EngineCommand::Copy`) asks for a `ClipboardWrite` of the text `demo selection`
//! when the view has a document; a reload that bypasses the cache sets the status text to
//! `reloaded past the cache`; and a wheel or pixel scroll over `demo:resize` sets the status
//! text to `scroll wheel <x>,<y> at <px>,<py>` or `scroll pixels <x>,<y> at <px>,<py>` (every
//! number `{:.0}`), so a test can see what reached the page.
//!
//! With `SIG_DEMO_STATUS_LOG` set in the environment, each of those three also prints a line
//! `demo-status: <text>` on stderr (`copy requested` for a copy, `paste requested` and then
//! `pasted text <text>`, `pasted file ...` or `paste refused` for a paste), so an end-to-end test can read
//! what the engine received where the diagnostics never show page text.
//!
//! Both `demo:page` and `demo://page` name a page; the address bar keeps only the second form as
//! typed (it reads `demo:pattern` as a search, as it does any text without `://`), and routing
//! needs `[routing.demo] schemes = ["demo"]` in the configuration.
//!
//! Every page shows a square in its top-left corner, green while the page has the keyboard, and
//! typing into a page appends the text to its title and shows it in the status line, so a
//! screenshot shows where keys went. Focusing the text field, or setting its value, through a
//! semantic action reports `TextInputChanged`; a new document clears it. `CAPABILITIES.text_input`
//! stays false: that flag is IME composition, which this engine does not do.
//!
//! Find in page searches the page's own text, the strings of its content tree ([`snapshot`]):
//! the matches are counted in order, `Next` and `Previous` walk them and wrap around, and each
//! answers with `FindResult` (found, current and total). Nothing is highlighted, and a new
//! document ends the search.
//!
//! The engine has no history of its own (`history_traversal: false`, so the core gives it a view
//! per page) and no page zoom. Visiting a page records the site name `demo` (a page that fails
//! to load does not). [`EngineRuntime::site_data`] lists those names and forgets them, in
//! memory: a forget answers on the next pump with `durable` false and `profile` true, since
//! the engine has a profile and nothing of it is on disk. Everything happens on the owner
//! thread, synchronously, so it needs no waker; the slow page's deadline comes back from `pump`.
//!
//! Must not own: anything a real engine would not; it goes through the same contract.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod paint;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::mem::{discriminant, Discriminant};
use std::time::{Duration, Instant};

use sighurt_api::engine::{
    EngineCapabilities, EngineCommand, EngineError, EngineRuntime, FindCommand, PresentOutcome,
    PumpStatus, SiteDataKinds, SiteDataRequest, SiteKey, ViewOptions,
};
use sighurt_api::events::{
    Cursor, EngineEvent, NavigationError, OpenDisposition, SiteDataOutcome, SiteEntry, MAX_SITES,
};
use sighurt_api::geometry::{Metrics, SurfacePoint, SurfaceRect};
use sighurt_api::hints::{HintKind, HintTarget, HintTargets, MAX_HINT_TARGETS};
use sighurt_api::ids::{DocumentGeneration, LayoutEpoch, NavigationId, RequestId, ViewId};
use sighurt_api::input::{
    ButtonState, InputKind, Key, PointerEvent, ScrollDelta, TextInputState, TextPurpose,
};
use sighurt_api::present::CpuTarget;
use sighurt_api::prompt::{Answer, Question, SelectOption};
use sighurt_api::semantic::{NodeId, NodeKind, SemanticAction, SemanticNode, SemanticSnapshot};
use sighurt_api::services::{
    ClipboardData, Pasted, Permission, Selection, Service, ServiceReply, ServiceRequest,
    ServiceResult, MAX_PASTE,
};

/// Prints `demo-status: <text>` on stderr when `SIG_DEMO_STATUS_LOG` is set: what the engine
/// received from the three actions the end-to-end tests check. Test-only, and the text is the
/// demo engine's own, never a page's.
fn note(text: &str) {
    if std::env::var_os("SIG_DEMO_STATUS_LOG").is_some() {
        eprintln!("demo-status: {text}");
    }
}

/// The engine's name in the configuration and the registry.
pub const NAME: &str = "demo";

/// What the demo engine supports: content as structure (a small fixed tree, see [`snapshot`]),
/// find in page over that tree's text, cookies and storage in memory
/// ([`EngineRuntime::site_data`]), element fullscreen (`demo:fullscreen`) and link hints (the
/// targets of `demo:hints` and `demo:hints-many`; every other page has none). None of the other
/// optional operations. `text_input` is IME composition, not the text field's focus, which is
/// reported as `TextInputChanged`.
pub const CAPABILITIES: EngineCapabilities = EngineCapabilities {
    history_traversal: false,
    text_input: false,
    accessibility: false,
    screenshots: false,
    find_in_page: true,
    page_zoom: false,
    pointer_lock: false,
    native_popups: false,
    process_per_view: false,
    semantics: true,
    site_data: SiteDataKinds {
        cookies: true,
        storage: true,
        caches: false,
        hsts: false,
    },
    fullscreen: true,
    hints: true,
    copy: true,
    paste: true,
    reload_bypass_cache: true,
};

/// The picture `demo:copy-image` puts on the clipboard: a valid 2 by 2 PNG.
pub const DEMO_PNG: [u8; 73] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x06, 0x00, 0x00, 0x00, 0x72, 0xb6, 0x0d,
    0x24, 0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x0a, 0x21, 0x14, 0x00, 0x45, 0xcc, 0x07, 0xf9, 0x66, 0xcb, 0xff, 0x39, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// How long `demo:slow` takes to have a frame for a new layout: longer than the host's resize
/// grace period (150 ms), so the fallback shows.
pub const SLOW_FRAME: Duration = Duration::from_millis(400);

/// How long `demo:ask-later` waits after a click before it asks.
pub const ASK_LATER: Duration = Duration::from_secs(2);

/// Most events one pump hands over.
const MAX_EVENTS_PER_PUMP: usize = 256;
/// Characters of typed text a page keeps in its title.
const MAX_TYPED: usize = 40;

/// A page of the demo engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// A static pattern.
    Pattern,
    /// An animation paced by frame callbacks.
    Animation,
    /// A page whose frame for each new layout comes [`SLOW_FRAME`] late.
    Slow,
    /// A checkerboard with crosshairs at the pointer.
    Resize,
    /// A page that fails its view when clicked or typed into.
    Crash,
    /// A page whose element goes fullscreen when clicked, or on Enter.
    Fullscreen,
    /// A page whose element goes fullscreen as it commits, unasked.
    FullscreenUnasked,
    /// A page that asks to open `sig://help`, in its own view and in a new tab, when clicked:
    /// what no page may do.
    OpenSig,
    /// `demo:ask-alert`: a click asks an alert.
    AskAlert,
    /// `demo:ask-confirm`: a click asks a confirm.
    AskConfirm,
    /// `demo:ask-prompt`: a click asks for text.
    AskPrompt,
    /// `demo:ask-leave`: a click asks the leave question.
    AskLeave,
    /// `demo:ask-select`: a click opens a select of 12 options.
    AskSelect,
    /// `demo:ask-credentials`: a click asks for HTTP credentials.
    AskCredentials,
    /// `demo:ask-permission`: a click asks for the camera.
    AskPermission,
    /// `demo:ask-loop`: every answer to an alert asks the next.
    AskLoop,
    /// `demo:ask-later`: a click asks a confirm after [`ASK_LATER`].
    AskLater,
    /// A page whose click writes a PNG picture to the clipboard, as a "copy image" button does.
    CopyImage,
    /// A page of link-hint targets at fixed places ([`HINTS_PAGE`]).
    Hints,
    /// [`MANY_COUNT`] small links in a grid.
    HintsMany,
    /// A picture ([`PICTURE_PNG`], as the `data:` address [`PICTURE_URL`]) and a link, for
    /// `page.hint image`.
    Picture,
}

/// What a [`HINTS_PAGE`] item is painted and reported as, in the page's own coordinates.
#[derive(Clone, Copy, Debug)]
pub struct HintItem {
    /// The semantic node's id.
    pub node: u64,
    /// Where it is painted: logical pixels from the top-left of the view, whatever the view's
    /// size.
    pub rect: SurfaceRect,
    /// What it is reported as.
    pub kind: HintKind,
    /// A link's address.
    pub href: Option<&'static str>,
    /// Its flat colour, `0xrrggbb`.
    pub colour: u32,
    /// Its text in the snapshot.
    pub label: &'static str,
}

const fn item(
    node: u64,
    (x, y, width, height): (i32, i32, u32, u32),
    kind: HintKind,
    href: Option<&'static str>,
    colour: u32,
    label: &'static str,
) -> HintItem {
    HintItem {
        node,
        rect: SurfaceRect {
            x,
            y,
            width,
            height,
        },
        kind,
        href,
        colour,
        label,
    }
}

/// Node of the hints page's text field.
pub const NODE_HINT_FIELD: u64 = 106;
/// Node of the hints page's counting button.
pub const NODE_HINT_BUTTON: u64 = 104;
/// Node of the hints page's checkbox.
pub const NODE_HINT_CHECKBOX: u64 = 105;

/// What `demo:hints` paints and reports, in document order. The geometry is fixed: a layout of
/// 640 by 400 logical pixels that does not follow the view's size. A link to `sig://help`
/// (node 103) asks the browser to open what no page may; the button (104) adds one to the
/// title's count; the checkbox (105) toggles; the field (106) takes focus. Node 107 is half
/// outside a view of 300 by 200 and node 108 is below 400 pixels.
pub const HINTS_PAGE: &[HintItem] = &[
    item(
        101,
        (40, 40, 160, 32),
        HintKind::Link,
        Some("demo:pattern"),
        0xef4444,
        "Pattern link",
    ),
    item(
        102,
        (40, 90, 160, 32),
        HintKind::Link,
        Some("demo:animation"),
        0xf59e0b,
        "Animation link",
    ),
    item(
        103,
        (40, 140, 160, 32),
        HintKind::Link,
        Some("sig://help"),
        0xa855f7,
        "Help link",
    ),
    item(
        104,
        (240, 40, 120, 32),
        HintKind::Button,
        None,
        0x22d3ee,
        "Press",
    ),
    item(
        105,
        (240, 90, 32, 32),
        HintKind::Other,
        None,
        0xfacc15,
        "Toggle",
    ),
    item(
        106,
        (240, 140, 240, 32),
        HintKind::Field,
        None,
        0x84cc16,
        "Name",
    ),
    item(
        107,
        (260, 180, 100, 60),
        HintKind::Link,
        Some("demo:pattern#partial"),
        0xec4899,
        "Partly outside",
    ),
    item(
        108,
        (40, 420, 160, 32),
        HintKind::Link,
        Some("demo:pattern#below"),
        0x3b82f6,
        "Below",
    ),
];

/// The PNG `demo:picture` shows: 8 by 6 pixels.
pub const PICTURE_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 8, 0, 0, 0, 6, 8, 2, 0,
    0, 0, 113, 103, 72, 172, 0, 0, 0, 25, 73, 68, 65, 84, 120, 218, 99, 184, 163, 161, 161, 17,
    112, 7, 147, 100, 192, 42, 10, 36, 25, 232, 160, 3, 0, 149, 149, 60, 1, 77, 128, 239, 145, 0,
    0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
/// [`PICTURE_PNG`] as a `data:` address: what `demo:picture`'s picture target reports.
pub const PICTURE_URL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAIAAABxZ0isAAAAGUlEQVR42mO4o6GhEXAHk2TAKgokGeigAwCVlTwBTYDvkQAAAABJRU5ErkJggg==";
/// Node of `demo:picture`'s picture.
pub const NODE_PICTURE: u64 = 301;
/// Node of `demo:picture`'s link.
pub const NODE_PICTURE_LINK: u64 = 302;
/// Where `demo:picture` paints its picture and its link, in the page's own logical pixels.
pub const PICTURE_RECT: SurfaceRect = SurfaceRect {
    x: 40,
    y: 40,
    width: 160,
    height: 120,
};
/// Where `demo:picture` paints its link.
pub const PICTURE_LINK_RECT: SurfaceRect = SurfaceRect {
    x: 40,
    y: 180,
    width: 160,
    height: 32,
};

/// How many links `demo:hints-many` has.
pub const MANY_COUNT: u64 = 2000;
/// The node of `demo:hints-many`'s first link; the others follow.
pub const MANY_FIRST_NODE: u64 = 1000;
/// Links in one row of `demo:hints-many`.
const MANY_COLUMNS: u64 = 35;

/// Where link `n` (from 0) of `demo:hints-many` is: 16 by 12 logical pixels, 2 apart, 35 to a
/// row from (4, 32).
pub fn many_rect(n: u64) -> SurfaceRect {
    SurfaceRect {
        x: 4 + (n % MANY_COLUMNS) as i32 * 18,
        y: 32 + (n / MANY_COLUMNS) as i32 * 14,
        width: 16,
        height: 12,
    }
}

/// The targets `page` has, in document order, with their whole rectangles.
fn page_targets(page: Page) -> Vec<HintTarget> {
    match page {
        Page::Hints => HINTS_PAGE
            .iter()
            .map(|i| HintTarget {
                node: NodeId(i.node),
                rect: i.rect,
                kind: i.kind,
                href: i.href.map(String::from),
            })
            .collect(),
        Page::HintsMany => (0..MANY_COUNT)
            .map(|n| HintTarget {
                node: NodeId(MANY_FIRST_NODE + n),
                rect: many_rect(n),
                kind: HintKind::Link,
                href: Some(format!("demo:pattern#{n}")),
            })
            .collect(),
        Page::Picture => vec![
            HintTarget {
                node: NodeId(NODE_PICTURE),
                rect: PICTURE_RECT,
                kind: HintKind::Image,
                href: Some(PICTURE_URL.into()),
            },
            HintTarget {
                node: NodeId(NODE_PICTURE_LINK),
                rect: PICTURE_LINK_RECT,
                kind: HintKind::Link,
                href: Some("demo:pattern".into()),
            },
        ],
        _ => Vec::new(),
    }
}

/// The answer to a hint request: the targets of `page` that meet a view of `width` by
/// `height` logical pixels, each cut to it, in document order, at most [`MAX_HINT_TARGETS`].
fn hint_answer(page: Page, width: u32, height: u32) -> HintTargets {
    let (w, h) = (i64::from(width), i64::from(height));
    let mut answer = HintTargets::default();
    for mut target in page_targets(page) {
        let r = target.rect;
        let (x0, y0) = (i64::from(r.x).max(0), i64::from(r.y).max(0));
        let x1 = (i64::from(r.x) + i64::from(r.width)).min(w);
        let y1 = (i64::from(r.y) + i64::from(r.height)).min(h);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        if answer.targets.len() == MAX_HINT_TARGETS {
            answer.truncated = true;
            break;
        }
        target.rect = SurfaceRect {
            x: x0 as i32,
            y: y0 as i32,
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
        };
        answer.targets.push(target);
    }
    answer
}

/// The link a node of `page` is, if it is one: its address.
fn link_href(page: Page, node: u64) -> Option<String> {
    match page {
        Page::Hints => HINTS_PAGE
            .iter()
            .find(|i| i.node == node && i.kind == HintKind::Link)
            .and_then(|i| i.href.map(String::from)),
        Page::HintsMany => (MANY_FIRST_NODE..MANY_FIRST_NODE + MANY_COUNT)
            .contains(&node)
            .then(|| format!("demo:pattern#{}", node - MANY_FIRST_NODE)),
        Page::Picture => (node == NODE_PICTURE_LINK).then(|| "demo:pattern".to_owned()),
        _ => None,
    }
}

/// Whether `page`'s content has a node `node`.
fn has_node(page: Page, node: u64) -> bool {
    match page {
        Page::Hints => {
            matches!(node, 1 | 2)
                || HINTS_PAGE.iter().any(|i| i.node == node)
                || (HINT_PARAGRAPH..HINT_PARAGRAPH + HINTS_PAGE.len() as u64).contains(&node)
        }
        Page::HintsMany => {
            matches!(node, 1 | 2) || (MANY_FIRST_NODE..MANY_FIRST_NODE + MANY_COUNT).contains(&node)
        }
        Page::Picture => matches!(node, 1 | 2 | NODE_PICTURE | NODE_PICTURE_LINK),
        _ => matches!(node, 1..=10 | 20..=25),
    }
}

/// The first of the paragraphs that hold the hints page's controls, one each.
const HINT_PARAGRAPH: u64 = 200;

impl Page {
    /// The page for `url` (`demo:pattern`, `demo://animation`, ...), or why it can't be shown.
    pub fn from_url(url: &str) -> Result<Self, NavigationError> {
        let rest = match url.split_once(':') {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case(NAME) => rest,
            _ => return Err(NavigationError::Load(format!("{url} is not a demo page"))),
        };
        let name = rest.trim_start_matches('/').split(['/', '?', '#']).next();
        match name.unwrap_or_default().to_ascii_lowercase().as_str() {
            "" | "pattern" => Ok(Self::Pattern),
            "animation" => Ok(Self::Animation),
            "slow" => Ok(Self::Slow),
            "resize" => Ok(Self::Resize),
            "crash" => Ok(Self::Crash),
            "fullscreen" => Ok(Self::Fullscreen),
            "fullscreen-unasked" => Ok(Self::FullscreenUnasked),
            "open-sig" => Ok(Self::OpenSig),
            "ask-alert" => Ok(Self::AskAlert),
            "ask-confirm" => Ok(Self::AskConfirm),
            "ask-prompt" => Ok(Self::AskPrompt),
            "ask-leave" => Ok(Self::AskLeave),
            "ask-select" => Ok(Self::AskSelect),
            "ask-credentials" => Ok(Self::AskCredentials),
            "ask-permission" => Ok(Self::AskPermission),
            "ask-loop" => Ok(Self::AskLoop),
            "ask-later" => Ok(Self::AskLater),
            "copy-image" => Ok(Self::CopyImage),
            "hints" => Ok(Self::Hints),
            "hints-many" => Ok(Self::HintsMany),
            "picture" => Ok(Self::Picture),
            "error" => Err(NavigationError::Load(
                "demo:error fails to load on purpose; the previous page stays".into(),
            )),
            other => Err(NavigationError::Load(format!(
                "the demo engine has no page called {other:?}"
            ))),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Pattern => "Demo: pattern",
            Self::Animation => "Demo: animation",
            Self::Slow => "Demo: slow frame",
            Self::Resize => "Demo: resize",
            Self::Crash => "Demo: click to crash",
            Self::Fullscreen => "Demo: click for fullscreen",
            Self::FullscreenUnasked => "Demo: fullscreen, unasked",
            Self::OpenSig => "Demo: click to open sig://help",
            Self::CopyImage => "Demo: click to copy an image",
            Self::Hints => "Hints",
            Self::HintsMany => "Demo: many hints",
            Self::Picture => "Demo: a picture",
            Self::AskAlert => "Demo: click for an alert",
            Self::AskConfirm => "Demo: click for a confirm",
            Self::AskPrompt => "Demo: click for a prompt",
            Self::AskLeave => "Demo: click for a leave question",
            Self::AskSelect => "Demo: click for a select",
            Self::AskCredentials => "Demo: click for credentials",
            Self::AskPermission => "Demo: click for a permission",
            Self::AskLoop => "Demo: click for an alert loop",
            Self::AskLater => "Demo: click for a late confirm",
        }
    }

    /// What the `ask-*` pages ask.
    fn service(self) -> Option<Service> {
        let ask = |question| Some(Service::Ask(question));
        match self {
            Self::AskAlert | Self::AskLoop => ask(Question::Alert {
                message: "Hello from demo".into(),
            }),
            Self::AskConfirm | Self::AskLater => ask(Question::Confirm {
                message: "Delete everything?\nThis cannot be undone.".into(),
            }),
            Self::AskPrompt => ask(Question::Text {
                message: "Your name?".into(),
                default: "Ann".into(),
            }),
            Self::AskLeave => ask(Question::Leave {
                message: String::new(),
            }),
            Self::AskSelect => ask(Question::Select {
                options: (1..=12)
                    .map(|n| SelectOption {
                        label: format!("Option {n}"),
                        group: (n >= 7).then(|| "More".to_owned()),
                        disabled: n == 3,
                    })
                    .collect(),
                selected: Some(0),
            }),
            Self::AskCredentials => ask(Question::Credentials {
                host: "demo.test".into(),
                realm: Some("Demo realm".into()),
                proxy: false,
            }),
            Self::AskPermission => Some(Service::Permission(Permission::Camera)),
            _ => None,
        }
    }
}

/// One view: its target and what its page shows.
struct View<T: CpuTarget> {
    target: T,
    metrics: Metrics,
    visible: bool,
    focused: bool,
    /// The committed page and its URL.
    page: Option<(Page, String)>,
    /// The view's document failed (`demo:crash`); reloading recovers it.
    failed: bool,
    typed: String,
    /// The text field has focus, as a semantic `Focus` or `SetValue` left it.
    field: bool,
    pointer: Option<SurfacePoint>,
    /// The animation's clock.
    started: Instant,
    /// `demo:slow`: the layout whose frame is ready, and when the next one will be.
    rendered: Option<LayoutEpoch>,
    ready_at: Option<(LayoutEpoch, Instant)>,
    /// Something new to paint, reported as `FrameReady` at the next pump.
    dirty: bool,
    /// The committed document, which semantic actions must name.
    document: Option<DocumentGeneration>,
    /// The frontend asked for content snapshots.
    semantics: bool,
    /// The demo form's state: the checkbox and the select's choice.
    agreed: bool,
    colour: u32,
    /// The search in the page: its id, how many matches it has and which one is selected
    /// (from 1; 0 with none).
    find: Option<(RequestId, u32, u32)>,
    /// The page's element is fullscreen (`demo:fullscreen`).
    fullscreen: bool,
    /// The `ask-*` request the core has not answered.
    asking: Option<RequestId>,
    /// `demo:ask-later`: when it asks.
    ask_at: Option<Instant>,
    /// What the last answer was, shown as the whole title.
    answer: Option<String>,
    /// `demo:ask-loop`: alerts answered.
    alerts: u32,
    /// A question of this view ended without an answer since the last pump: the click that
    /// ended it (the browser hands it on to the page) asks nothing, as a click outside an open
    /// dropdown does not open it again.
    dismissed: bool,
    /// `demo:hints`: how often its button was pressed (its checkbox is `agreed`).
    presses: u32,
}

impl<T: CpuTarget> View<T> {
    fn new(target: T, options: ViewOptions) -> Self {
        Self {
            metrics: target.metrics(),
            target,
            visible: options.visible,
            focused: false,
            page: None,
            failed: false,
            typed: String::new(),
            field: false,
            pointer: None,
            started: Instant::now(),
            rendered: None,
            ready_at: None,
            dirty: false,
            document: None,
            semantics: false,
            agreed: false,
            colour: 0,
            find: None,
            fullscreen: false,
            asking: None,
            ask_at: None,
            answer: None,
            alerts: 0,
            dismissed: false,
            presses: 0,
        }
    }

    /// Asks the page's question, unless one is in flight or waiting.
    fn ask(&mut self, id: ViewId, queue: &mut Vec<EngineEvent>) {
        if self.asking.is_some() || self.ask_at.is_some() {
            return;
        }
        self.request(id, queue);
    }

    fn request(&mut self, id: ViewId, queue: &mut Vec<EngineEvent>) {
        let (Some(page), Some(document)) = (self.page(), self.document) else {
            return;
        };
        let Some(service) = page.service() else {
            return;
        };
        let request = RequestId::next();
        self.asking = Some(request);
        queue.push(EngineEvent::ServiceRequested(ServiceRequest {
            id: request,
            view: id,
            document,
            origin: None,
            service,
        }));
    }

    /// The core's answer to `request`; a late one for an old document is ignored.
    fn resolve(
        &mut self,
        id: ViewId,
        request: RequestId,
        result: ServiceResult,
        queue: &mut Vec<EngineEvent>,
    ) {
        if self.asking != Some(request) {
            return;
        }
        self.asking = None;
        self.dismissed = result.is_err();
        let permission = self.page() == Some(Page::AskPermission);
        let looping = self.page() == Some(Page::AskLoop);
        let ok = result.is_ok();
        let text = match result {
            Ok(ServiceReply::Done) if permission => "granted".to_owned(),
            Ok(ServiceReply::Answer(answer)) => match answer {
                Answer::Yes => "yes".to_owned(),
                Answer::No => "no".to_owned(),
                Answer::Text(text) => format!("text {text}"),
                Answer::Choice(index) => format!("choice {index}"),
                Answer::Credentials { user, password } => {
                    format!("credentials {user} {}", password.len())
                }
            },
            Err(_) if permission => "denied".to_owned(),
            _ => "cancelled".to_owned(),
        };
        if looping && ok {
            self.alerts += 1;
            self.answer = Some(format!("alerts {}", self.alerts));
            self.request(id, queue);
        } else {
            self.answer = Some(text);
        }
        queue.push(EngineEvent::TitleChanged {
            view: id,
            title: self.title(),
        });
    }

    /// The page's content as the frontend asked for it, if it did and there is a page.
    fn snapshot_event(&self, id: ViewId) -> Option<EngineEvent> {
        let document = self.document.filter(|_| self.semantics)?;
        let snapshot = self.snapshot_of(document)?;
        Some(EngineEvent::SemanticsChanged {
            view: id,
            snapshot: Box::new(snapshot),
        })
    }

    /// The page's content for `document`.
    fn snapshot_of(&self, document: DocumentGeneration) -> Option<SemanticSnapshot> {
        let title = self.base_title()?;
        Some(match self.page()? {
            Page::Hints => hints_snapshot(document, &title, &self.typed, self.agreed),
            Page::HintsMany => many_snapshot(document, &title),
            _ => snapshot(document, &title, &self.typed, self.agreed, self.colour),
        })
    }

    /// The page's title before what was typed: `demo:hints` shows its state in it.
    fn base_title(&self) -> Option<String> {
        Some(match self.page()? {
            Page::Hints => format!(
                "Hints: pressed {}, {}",
                self.presses,
                if self.agreed { "checked" } else { "unchecked" }
            ),
            page => page.title().to_owned(),
        })
    }

    fn page(&self) -> Option<Page> {
        self.page.as_ref().map(|(page, _)| *page)
    }

    /// Carries out a search command. A move or stop for another search does nothing.
    fn find(&mut self, id: ViewId, command: FindCommand, queue: &mut Vec<EngineEvent>) {
        let (search, current) = match command {
            FindCommand::Search {
                search,
                document,
                text,
                case_sensitive,
            } => {
                if self.document != Some(document) {
                    return;
                }
                let Some(snapshot) = self.snapshot_of(document) else {
                    return;
                };
                let total = count_matches(&snapshot, &text, case_sensitive);
                self.find = Some((search, total, u32::from(total > 0)));
                (search, u32::from(total > 0))
            }
            FindCommand::Next { search } | FindCommand::Previous { search } => {
                let next = matches!(command, FindCommand::Next { .. });
                let Some((_, total, current)) = self.find.as_mut().filter(|(s, ..)| *s == search)
                else {
                    return;
                };
                if *total > 0 {
                    *current = match next {
                        true => *current % *total + 1,
                        false => (*current + *total - 2) % *total + 1,
                    };
                }
                (search, *current)
            }
            FindCommand::Stop { search } => {
                if self.find.is_some_and(|(s, ..)| s == search) {
                    self.find = None;
                }
                return;
            }
        };
        let (Some(document), Some((_, total, _))) = (self.document, self.find) else {
            return;
        };
        queue.push(EngineEvent::FindResult {
            view: id,
            document,
            search,
            found: total > 0,
            current: (total > 0).then_some(current),
            total: Some(total),
        });
    }

    fn title(&self) -> Option<String> {
        if let Some(answer) = &self.answer {
            return Some(format!("answer: {answer}"));
        }
        let title = self.base_title()?;
        Some(match self.typed.is_empty() {
            true => title,
            false => format!("{title} · {}", self.typed),
        })
    }

    /// The status line: on `demo:resize` where the pointer is, elsewhere what was typed.
    fn status(&self) -> Option<String> {
        match self.page()? {
            Page::Resize => self.pointer.map(|p| {
                let b = self.metrics.to_buffer(p);
                format!(
                    "demo:resize: pointer at {:.1}, {:.1} on the page, buffer pixel {:.1}, {:.1}",
                    p.x, p.y, b.x, b.y
                )
            }),
            _ if self.typed.is_empty() => None,
            _ => Some(format!("Typed into the page: {}", self.typed)),
        }
    }

    /// Reports a change of what was typed: in the title, and in the status line.
    fn typed_changed(&self, id: ViewId, queue: &mut Vec<EngineEvent>) {
        queue.push(EngineEvent::TitleChanged {
            view: id,
            title: self.title(),
        });
        queue.push(EngineEvent::StatusTextChanged {
            view: id,
            text: self.status(),
        });
    }

    /// `demo:slow` starts rendering a frame for its current layout.
    fn start_slow_frame(&mut self, now: Instant) {
        if self.page() == Some(Page::Slow) && !self.metrics.is_empty() {
            self.rendered = None;
            self.ready_at = Some((self.metrics.epoch(), now + SLOW_FRAME));
        }
    }
}

/// The demo engine's runtime: every demo view of the browser.
///
/// Views present into `T`: the Wayland host's shared-memory target lease in the window, the
/// terminal's CPU target in the terminal.
pub struct DemoRuntime<T: CpuTarget> {
    views: BTreeMap<ViewId, View<T>>,
    /// Events not handed over yet, in order.
    queue: Vec<EngineEvent>,
    /// Hosts whose pages stored something. Visiting a demo page adds `demo`.
    sites: BTreeSet<String>,
    /// Site-data requests accepted and not yet answered. The next pump answers them.
    site_jobs: Vec<SiteDataRequest>,
    /// Pastes asked for and not yet answered, by request.
    pastes: BTreeMap<RequestId, ViewId>,
    shut_down: bool,
}

impl<T: CpuTarget> Default for DemoRuntime<T> {
    fn default() -> Self {
        Self {
            views: BTreeMap::new(),
            queue: Vec::new(),
            sites: BTreeSet::new(),
            site_jobs: Vec::new(),
            pastes: BTreeMap::new(),
            shut_down: false,
        }
    }
}

impl<T: CpuTarget> DemoRuntime<T> {
    /// A runtime with no views.
    pub fn new() -> Self {
        Self::default()
    }

    fn running(&self) -> Result<(), EngineError> {
        match self.shut_down {
            true => Err(EngineError::Runtime("the demo engine was shut down".into())),
            false => Ok(()),
        }
    }

    /// Loads `url` into `view` as `navigation`: it commits at once, or fails.
    fn navigate(&mut self, id: ViewId, navigation: NavigationId, url: String) {
        let page = Page::from_url(&url);
        let view = self.views.get_mut(&id).expect("checked by the caller");
        let queue = &mut self.queue;
        queue.push(EngineEvent::NavigationStarted {
            view: id,
            navigation,
            url: url.clone(),
        });
        queue.push(EngineEvent::LoadingChanged {
            view: id,
            loading: true,
        });
        match page {
            Ok(page) => {
                self.sites.insert("demo".into());
                view.page = Some((page, url.clone()));
                view.failed = false;
                view.typed.clear();
                view.field = false;
                view.pointer = None;
                view.started = Instant::now();
                view.dirty = true;
                view.start_slow_frame(Instant::now());
                let document = DocumentGeneration::next();
                view.document = Some(document);
                view.find = None;
                view.agreed = false;
                view.presses = 0;
                view.colour = 0;
                // The old document's element went with it.
                view.fullscreen = page == Page::FullscreenUnasked;
                // A question the core has not answered ends with its document.
                if let Some(request) = view.asking.take() {
                    queue.push(EngineEvent::ServiceCancelled { view: id, request });
                }
                view.ask_at = None;
                view.answer = None;
                view.alerts = 0;
                queue.push(EngineEvent::NavigationCommitted {
                    view: id,
                    navigation,
                    url,
                    document,
                    history: None,
                });
                if view.fullscreen {
                    queue.push(EngineEvent::FullscreenChanged {
                        view: id,
                        document,
                        fullscreen: true,
                    });
                }
                queue.push(EngineEvent::TitleChanged {
                    view: id,
                    title: view.title(),
                });
                let cursor = match page {
                    Page::Resize => Cursor::Crosshair,
                    Page::Crash | Page::Fullscreen | Page::CopyImage => Cursor::Pointer,
                    _ => Cursor::Default,
                };
                queue.push(EngineEvent::CursorChanged { view: id, cursor });
                queue.push(EngineEvent::StatusTextChanged {
                    view: id,
                    text: None,
                });
                queue.push(EngineEvent::TextInputChanged {
                    view: id,
                    state: None,
                });
                queue.extend(view.snapshot_event(id));
            }
            Err(error) => queue.push(EngineEvent::NavigationFailed {
                view: id,
                navigation,
                error,
            }),
        }
        queue.push(EngineEvent::LoadingChanged {
            view: id,
            loading: false,
        });
    }

    /// A semantic action on the demo page's fixed tree ([`snapshot`]).
    fn act(&mut self, id: ViewId, action: SemanticAction) -> Result<(), EngineError> {
        let view = self.views.get_mut(&id).expect("checked by the caller");
        let document = view.document.expect("checked by the caller");
        if view.page().is_some_and(|p| !has_node(p, action.node().0)) {
            self.queue.push(EngineEvent::SemanticRefused {
                view: id,
                document,
                node: action.node(),
                why: "missing",
            });
            // Refused, as the contract says: reported, never a failure of the view.
            return Ok(());
        }
        if let (SemanticAction::Activate(NodeId(node)), Some(page)) = (&action, view.page()) {
            if let Some(url) = link_href(page, *node) {
                self.queue.push(EngineEvent::OpenRequested {
                    view: id,
                    document,
                    url,
                    disposition: OpenDisposition::CurrentView,
                });
                return Ok(());
            }
        }
        match action {
            SemanticAction::Activate(NodeId(NODE_HINT_BUTTON))
                if view.page() == Some(Page::Hints) =>
            {
                view.presses += 1;
                view.dirty = true;
                view.typed_changed(id, &mut self.queue);
            }
            SemanticAction::Activate(NodeId(NODE_HINT_CHECKBOX))
                if view.page() == Some(Page::Hints) =>
            {
                view.agreed = !view.agreed;
                view.dirty = true;
                view.typed_changed(id, &mut self.queue);
            }
            SemanticAction::SetValue {
                node: NodeId(NODE_HINT_FIELD),
                value,
            } if view.page() == Some(Page::Hints) => {
                view.typed = value;
                keep_last_chars(&mut view.typed, MAX_TYPED);
                view.field = true;
                view.typed_changed(id, &mut self.queue);
                self.queue.push(EngineEvent::TextInputChanged {
                    view: id,
                    state: Some(text_field_state()),
                });
            }
            SemanticAction::Focus(NodeId(NODE_HINT_FIELD)) if view.page() == Some(Page::Hints) => {
                if !view.field {
                    view.field = true;
                    self.queue.push(EngineEvent::TextInputChanged {
                        view: id,
                        state: Some(text_field_state()),
                    });
                }
                return Ok(());
            }
            _ => return self.act_base(id, action),
        }
        self.queue.extend(view.snapshot_event(id));
        Ok(())
    }

    /// A semantic action on the content every other demo page has.
    fn act_base(&mut self, id: ViewId, action: SemanticAction) -> Result<(), EngineError> {
        let view = self.views.get_mut(&id).expect("checked by the caller");
        match action {
            SemanticAction::Activate(NodeId(node @ (NODE_LINK_ANIMATION | NODE_LINK_RESIZE))) => {
                let url = match node {
                    NODE_LINK_ANIMATION => "demo:animation",
                    _ => "demo:resize",
                };
                self.queue.push(EngineEvent::OpenRequested {
                    view: id,
                    document: view.document.expect("checked by the caller"),
                    url: url.into(),
                    disposition: OpenDisposition::CurrentView,
                });
                return Ok(());
            }
            SemanticAction::Activate(NodeId(NODE_CHECKBOX)) => view.agreed = !view.agreed,
            // On an `ask-*` page the button asks, as a click in the page does: text mode's way.
            SemanticAction::Activate(NodeId(NODE_BUTTON)) => match view.page() {
                Some(Page::AskLater) => {
                    if view.asking.is_none() && view.ask_at.is_none() {
                        view.ask_at = Some(Instant::now() + ASK_LATER);
                    }
                }
                Some(page) if page.service().is_some() => view.ask(id, &mut self.queue),
                _ => {
                    view.typed = "pressed".into();
                    view.typed_changed(id, &mut self.queue);
                }
            },
            SemanticAction::SetValue {
                node: NodeId(NODE_FIELD),
                value,
            } => {
                view.typed = value;
                keep_last_chars(&mut view.typed, MAX_TYPED);
                view.field = true;
                view.typed_changed(id, &mut self.queue);
                self.queue.push(EngineEvent::TextInputChanged {
                    view: id,
                    state: Some(text_field_state()),
                });
            }
            SemanticAction::SelectOption {
                node: NodeId(NODE_SELECT),
                index,
            } if index < 3 => view.colour = index,
            SemanticAction::Focus(NodeId(node)) => {
                let focused = node == NODE_FIELD;
                if view.field != focused {
                    view.field = focused;
                    self.queue.push(EngineEvent::TextInputChanged {
                        view: id,
                        state: focused.then(text_field_state),
                    });
                }
                return Ok(());
            }
            SemanticAction::ScrollIntoView(_) => return Ok(()),
            _ => {
                return Err(EngineError::View {
                    view: id,
                    message: "the demo page has no such control".into(),
                })
            }
        }
        self.queue.extend(view.snapshot_event(id));
        Ok(())
    }

    /// A paste's answer: text is typed into the page; files are named and claimed.
    fn pasted(&mut self, id: ViewId, request: RequestId, result: ServiceResult) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        match result {
            Ok(ServiceReply::Paste(Pasted::Text(text))) => {
                note(&format!("pasted text {text}"));
                view.typed.push_str(&text);
                keep_last_chars(&mut view.typed, MAX_TYPED);
                view.typed_changed(id, &mut self.queue);
            }
            Ok(ServiceReply::Paste(Pasted::Files(files))) => {
                for file in &files {
                    note(&format!(
                        "pasted file {} {} {} bytes",
                        file.name,
                        file.mime_type,
                        file.data.len()
                    ));
                }
                self.queue.push(EngineEvent::PasteOutcome {
                    view: id,
                    request,
                    outcome: sighurt_api::events::PasteOutcome::Claimed,
                });
            }
            _ => note("paste refused"),
        }
    }

    fn input(&mut self, id: ViewId, kind: InputKind) {
        let view = self.views.get_mut(&id).expect("checked by the caller");
        let queue = &mut self.queue;
        let mut activated = false;
        let (mut enter, mut pressed, mut fresh) = (false, false, false);
        let mut scrolled = None;
        match kind {
            InputKind::Pointer(pointer) => match pointer {
                PointerEvent::Enter { position } | PointerEvent::Motion { position, .. } => {
                    view.pointer = Some(position);
                }
                PointerEvent::Leave => view.pointer = None,
                PointerEvent::Button {
                    state: ButtonState::Pressed,
                    position,
                    ..
                } => {
                    view.pointer = Some(position);
                    activated = true;
                    pressed = true;
                    fresh = !std::mem::take(&mut view.dismissed);
                }
                PointerEvent::Button { .. } => {}
                PointerEvent::Scroll {
                    delta, position, ..
                } => {
                    if view.page() == Some(Page::Resize) {
                        let (kind, x, y) = match delta {
                            ScrollDelta::Wheel { x, y } => ("wheel", f64::from(x), f64::from(y)),
                            ScrollDelta::Pixels { x, y } => ("pixels", x, y),
                        };
                        let text = format!(
                            "scroll {kind} {x:.0},{y:.0} at {:.0},{:.0}",
                            position.x, position.y
                        );
                        note(&text);
                        scrolled = Some(text);
                    }
                }
            },
            InputKind::Key(key) if key.state == ButtonState::Pressed => {
                // An Alt shortcut nobody bound types nothing, as in the chrome's address line,
                // unless the layout used Alt to make the character.
                let shortcut = key.modifiers.alt && !key.consumed.alt;
                let typed = match (&key.key, key.text) {
                    (Key::Named(name), _) if name == "Backspace" => view.typed.pop().is_some(),
                    (_, Some(text)) if !shortcut => {
                        view.typed.push_str(&text);
                        true
                    }
                    _ => false,
                };
                if typed {
                    keep_last_chars(&mut view.typed, MAX_TYPED);
                    view.typed_changed(id, queue);
                }
                enter = matches!(&key.key, Key::Named(name) if name == "Enter");
                fresh = !key.repeat && !matches!(&key.key, Key::Named(name) if name == "Escape");
                activated = true;
            }
            InputKind::TextInput(text) => {
                if let Some(commit) = text.commit {
                    view.typed.push_str(&commit);
                    keep_last_chars(&mut view.typed, MAX_TYPED);
                    view.typed_changed(id, queue);
                }
            }
            InputKind::Key(_) | InputKind::Focus(_) => {}
        }
        match view.page() {
            Some(Page::Resize) => {
                view.dirty = true;
                let text = scrolled.or_else(|| view.status());
                queue.push(EngineEvent::StatusTextChanged { view: id, text });
            }
            Some(Page::Slow) if activated => view.start_slow_frame(Instant::now()),
            Some(Page::Fullscreen) if (pressed || enter) && !view.fullscreen => {
                view.fullscreen = true;
                queue.push(EngineEvent::FullscreenChanged {
                    view: id,
                    document: view.document.expect("a page has a document"),
                    fullscreen: true,
                });
            }
            Some(Page::OpenSig) if pressed => {
                let document = view.document.expect("a page has a document");
                for disposition in [OpenDisposition::CurrentView, OpenDisposition::NewView] {
                    queue.push(EngineEvent::OpenRequested {
                        view: id,
                        document,
                        url: "sig://help".into(),
                        disposition,
                    });
                }
            }
            Some(Page::AskLater) if fresh => {
                if view.asking.is_none() && view.ask_at.is_none() {
                    view.ask_at = Some(Instant::now() + ASK_LATER);
                }
            }
            Some(page) if fresh && page.service().is_some() => view.ask(id, queue),
            Some(Page::CopyImage) if pressed => {
                let document = view.document.expect("a page has a document");
                queue.push(EngineEvent::ServiceRequested(ServiceRequest {
                    id: RequestId::next(),
                    view: id,
                    document,
                    origin: None,
                    service: Service::ClipboardWrite {
                        selection: Selection::Clipboard,
                        items: vec![ClipboardData {
                            mime_type: "image/png".into(),
                            data: DEMO_PNG.to_vec(),
                        }],
                    },
                }));
            }
            Some(Page::Crash) if activated && !view.failed => {
                view.failed = true;
                view.dirty = true;
                queue.push(EngineEvent::ViewFailed {
                    view: id,
                    message: "demo:crash crashed on purpose; reload to recover".into(),
                });
            }
            _ => {}
        }
    }
}

const NODE_LINK_ANIMATION: u64 = 5;
const NODE_LINK_RESIZE: u64 = 6;
const NODE_FIELD: u64 = 7;
const NODE_CHECKBOX: u64 = 8;
const NODE_SELECT: u64 = 9;
const NODE_BUTTON: u64 = 10;

/// The content every demo page reports: a heading, a paragraph, two links to other demo pages, a
/// text field holding `typed`, a checkbox, a select and a button. Node ids are fixed, so actions
/// name them.
fn snapshot(
    document: DocumentGeneration,
    title: &str,
    typed: &str,
    agreed: bool,
    colour: u32,
) -> SemanticSnapshot {
    let node = |id: u64, kind: NodeKind| SemanticNode {
        id: NodeId(id),
        kind,
        ..SemanticNode::default()
    };
    let text = |id: u64, kind: NodeKind, text: &str| SemanticNode {
        text: Some(text.into()),
        ..node(id, kind)
    };
    let link = |id: u64, label: &str, href: &str| SemanticNode {
        href: Some(href.into()),
        ..text(id, NodeKind::Link, label)
    };
    let mut root = node(1, NodeKind::Document);
    // Each control sits in a paragraph of its own (ids 20 to 25), so each is a line.
    root.children = [2, 3, 20, 21, 22, 23, 24, 25].map(NodeId).to_vec();
    let mut paragraph = node(3, NodeKind::Paragraph);
    paragraph.children = vec![NodeId(4)];
    let mut field = node(NODE_FIELD, NodeKind::TextField);
    field.label = Some("Name".into());
    field.value = Some(typed.into());
    let mut checkbox = node(NODE_CHECKBOX, NodeKind::Checkbox);
    checkbox.label = Some("Agree".into());
    checkbox.checked = Some(agreed);
    let mut select = node(NODE_SELECT, NodeKind::Select);
    select.label = Some("Colour".into());
    select.options = ["red", "green", "blue"].map(String::from).to_vec();
    select.selected = Some(colour.min(2));
    SemanticSnapshot {
        document,
        root: NodeId(1),
        nodes: vec![
            root,
            text(2, NodeKind::Heading(1), title),
            paragraph,
            text(4, NodeKind::Text, "This page has content for text mode."),
            link(NODE_LINK_ANIMATION, "Animation page", "demo:animation"),
            link(NODE_LINK_RESIZE, "Resize page", "demo:resize"),
            field,
            checkbox,
            select,
            text(NODE_BUTTON, NodeKind::Button, "Press me"),
        ]
        .into_iter()
        .chain((20..26).map(|id| {
            let mut line = node(id, NodeKind::Paragraph);
            line.children = vec![NodeId(id - 15)];
            line
        }))
        .collect(),
        focus: None,
        truncated: false,
    }
}

/// The content of `demo:hints`: a heading and one paragraph for each of [`HINTS_PAGE`]'s items,
/// as a link, a button, a checkbox or a text field holding `typed`.
fn hints_snapshot(
    document: DocumentGeneration,
    title: &str,
    typed: &str,
    agreed: bool,
) -> SemanticSnapshot {
    let node = |id: u64, kind: NodeKind| SemanticNode {
        id: NodeId(id),
        kind,
        ..SemanticNode::default()
    };
    let mut nodes = vec![node(1, NodeKind::Document), node(2, NodeKind::Heading(1))];
    nodes[1].text = Some(title.into());
    let mut children = vec![NodeId(2)];
    for (i, item) in HINTS_PAGE.iter().enumerate() {
        let paragraph = HINT_PARAGRAPH + i as u64;
        let mut control = match item.kind {
            HintKind::Link => node(item.node, NodeKind::Link),
            HintKind::Button => node(item.node, NodeKind::Button),
            HintKind::Field => node(item.node, NodeKind::TextField),
            HintKind::Other => node(item.node, NodeKind::Checkbox),
            HintKind::Image => node(item.node, NodeKind::Image),
        };
        match control.kind {
            NodeKind::TextField => {
                control.label = Some(item.label.into());
                control.value = Some(typed.into());
            }
            NodeKind::Checkbox => {
                control.label = Some(item.label.into());
                control.checked = Some(agreed);
            }
            _ => control.text = Some(item.label.into()),
        }
        control.href = item.href.map(String::from);
        let mut line = node(paragraph, NodeKind::Paragraph);
        line.children = vec![control.id];
        children.push(line.id);
        nodes.push(line);
        nodes.push(control);
    }
    nodes[0].children = children;
    SemanticSnapshot {
        document,
        root: NodeId(1),
        nodes,
        focus: None,
        truncated: false,
    }
}

/// The content of `demo:hints-many`: a heading and its [`MANY_COUNT`] links.
fn many_snapshot(document: DocumentGeneration, title: &str) -> SemanticSnapshot {
    let mut nodes = vec![
        SemanticNode {
            id: NodeId(1),
            kind: NodeKind::Document,
            children: vec![NodeId(2)],
            ..SemanticNode::default()
        },
        SemanticNode {
            id: NodeId(2),
            kind: NodeKind::Heading(1),
            text: Some(title.into()),
            ..SemanticNode::default()
        },
    ];
    for n in 0..MANY_COUNT {
        let id = NodeId(MANY_FIRST_NODE + n);
        nodes[0].children.push(id);
        nodes.push(SemanticNode {
            id,
            kind: NodeKind::Link,
            text: Some(format!("link {n}")),
            href: Some(format!("demo:pattern#{n}")),
            ..SemanticNode::default()
        });
    }
    SemanticSnapshot {
        document,
        root: NodeId(1),
        nodes,
        focus: None,
        truncated: false,
    }
}

/// How many times `text` occurs, without overlapping, in the strings of `snapshot`: its nodes'
/// text, labels, values and options. Without `case_sensitive`, case does not matter.
fn count_matches(snapshot: &SemanticSnapshot, text: &str, case_sensitive: bool) -> u32 {
    let fold = |s: &str| match case_sensitive {
        true => s.to_owned(),
        false => s.to_lowercase(),
    };
    let needle = fold(text);
    if needle.is_empty() {
        return 0;
    }
    let strings = snapshot.nodes.iter().flat_map(|node| {
        let own = [&node.text, &node.label, &node.value];
        own.into_iter().flatten().chain(&node.options)
    });
    let count: usize = strings.map(|s| fold(s).matches(&needle).count()).sum();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The text field's input state. The caret is unused: the terminal has no input method.
fn text_field_state() -> TextInputState {
    TextInputState {
        caret: SurfaceRect::default(),
        surrounding: None,
        purpose: TextPurpose::Normal,
        multiline: false,
    }
}

/// Keeps the last `max` characters of `text`.
fn keep_last_chars(text: &mut String, max: usize) {
    let count = text.chars().count();
    if count > max {
        let cut = text.char_indices().nth(count - max).map_or(0, |(i, _)| i);
        text.drain(..cut);
    }
}

/// Drops every replaceable event that a later one of the same kind for the same view
/// supersedes; the later keeps its place.
fn coalesce(events: &mut Vec<EngineEvent>) {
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
                | EngineEvent::FindResult { .. }
        )
    }
    let mut seen: HashSet<(Discriminant<EngineEvent>, Option<ViewId>)> = HashSet::new();
    let mut keep: Vec<bool> = events
        .iter()
        .rev()
        .map(|event| !replaceable(event) || seen.insert((discriminant(event), event.view())))
        .collect();
    keep.reverse();
    let mut keep = keep.into_iter();
    events.retain(|_| keep.next().unwrap_or(true));
}

impl<T: CpuTarget> EngineRuntime for DemoRuntime<T> {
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
        self.running()?;
        if self.views.contains_key(&view) {
            return Err(EngineError::View {
                view,
                message: "this view is already open".into(),
            });
        }
        self.views.insert(view, View::new(target, options));
        self.queue.push(EngineEvent::ViewReady { view });
        Ok(())
    }

    fn command(&mut self, id: ViewId, command: EngineCommand) -> Result<(), EngineError> {
        self.running()?;
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::UnknownView(id))?;
        match command {
            EngineCommand::Navigate { navigation, url } => self.navigate(id, navigation, url),
            EngineCommand::Reload {
                navigation,
                bypass_cache,
            } => match view.page.clone() {
                Some((_, url)) => {
                    self.navigate(id, navigation, url);
                    if bypass_cache {
                        note("reloaded past the cache");
                        self.queue.push(EngineEvent::StatusTextChanged {
                            view: id,
                            text: Some("reloaded past the cache".into()),
                        });
                    }
                }
                None => self.queue.push(EngineEvent::NavigationFailed {
                    view: id,
                    navigation,
                    error: NavigationError::Load("there is nothing to reload".into()),
                }),
            },
            // Every navigation commits or fails at once: there is never anything to stop.
            EngineCommand::Stop => {}
            EngineCommand::Traverse { .. } => {
                return Err(EngineError::Unsupported("history traversal"))
            }
            EngineCommand::SetZoom(_) => return Err(EngineError::Unsupported("page zoom")),
            EngineCommand::SetMetrics(metrics) => {
                view.metrics = metrics;
                view.dirty = true;
                view.start_slow_frame(Instant::now());
            }
            EngineCommand::SetVisibility(visible) => {
                view.visible = visible;
                view.dirty |= visible;
            }
            EngineCommand::SetFocus(focused) => {
                view.dirty |= view.focused != focused;
                view.focused = focused;
            }
            EngineCommand::Input(event) => self.input(id, event.kind),
            // The demo engine has no links, so there is no navigation to answer.
            EngineCommand::AnswerNavigation { .. } => {}
            // A paste's answer, or an `ask-*` page's (the copy's request needs none).
            EngineCommand::ResolveServiceRequest { request, result } => {
                if let Some(view) = self.pastes.remove(&request) {
                    self.pasted(view, request, result);
                } else {
                    view.resolve(id, request, result, &mut self.queue);
                }
            }
            EngineCommand::SetSemantics(on) => {
                view.semantics = on;
                self.queue.extend(view.snapshot_event(id).filter(|_| on));
            }
            EngineCommand::Semantic { document, action } => {
                // An action on a replaced document is dropped.
                if view.document == Some(document) {
                    self.act(id, action)?;
                }
            }
            EngineCommand::Find(command) => view.find(id, command, &mut self.queue),
            EngineCommand::Hints { request, document } => {
                // A request for another document is dropped, as a semantic action is.
                if let (Some(page), true) = (view.page(), view.document == Some(document)) {
                    let size = view.target.metrics().rect();
                    self.queue.push(EngineEvent::HintTargets {
                        view: id,
                        document,
                        request,
                        targets: hint_answer(page, size.width, size.height),
                    });
                }
            }
            EngineCommand::Copy => {
                if let Some(document) = view.document {
                    note("copy requested");
                    self.queue
                        .push(EngineEvent::ServiceRequested(ServiceRequest {
                            id: RequestId::next(),
                            view: id,
                            document,
                            origin: None,
                            service: Service::ClipboardWrite {
                                selection: Selection::Clipboard,
                                items: vec![ClipboardData {
                                    mime_type: "text/plain;charset=utf-8".into(),
                                    data: b"demo selection".to_vec(),
                                }],
                            },
                        }));
                }
            }
            // The paste key's work: the user's paste, which may carry files, reported when it
            // is answered. At most 16 wait.
            EngineCommand::Paste => {
                if let (Some(document), true) = (view.document, self.pastes.len() < 16) {
                    note("paste requested");
                    let request = RequestId::next();
                    self.pastes.insert(request, id);
                    self.queue
                        .push(EngineEvent::ServiceRequested(ServiceRequest {
                            id: request,
                            view: id,
                            document,
                            origin: None,
                            service: Service::Paste {
                                selection: Selection::Clipboard,
                                limit: MAX_PASTE,
                                files: true,
                            },
                        }));
                }
            }
            EngineCommand::ExitFullscreen => {
                if std::mem::take(&mut view.fullscreen) {
                    self.queue.push(EngineEvent::FullscreenChanged {
                        view: id,
                        document: view.document.expect("a page has a document"),
                        fullscreen: false,
                    });
                }
            }
        }
        Ok(())
    }

    fn site_data(&mut self, request: SiteDataRequest) -> Result<(), EngineError> {
        self.running()?;
        self.site_jobs.push(request);
        Ok(())
    }

    fn pump(&mut self, events: &mut Vec<EngineEvent>) -> PumpStatus {
        if self.shut_down {
            return PumpStatus::Idle;
        }
        for view in self.views.values_mut() {
            view.dismissed = false;
        }
        let jobs = std::mem::take(&mut self.site_jobs);
        let mut answers = Vec::with_capacity(jobs.len());
        for job in jobs {
            answers.push(self.answer_site(job));
        }
        self.queue.extend(answers);
        let now = Instant::now();
        let mut deadline: Option<Instant> = None;
        for (&id, view) in &mut self.views {
            if let Some(at) = view.ask_at {
                if at <= now {
                    view.ask_at = None;
                    view.request(id, &mut self.queue);
                } else {
                    deadline = Some(deadline.map_or(at, |d| d.min(at)));
                }
            }
            if let Some((epoch, at)) = view.ready_at {
                if at <= now {
                    view.ready_at = None;
                    view.rendered = Some(epoch);
                    view.dirty = true;
                } else {
                    deadline = Some(deadline.map_or(at, |d| d.min(at)));
                }
            }
            // A hidden or empty view paints nothing; showing it or giving it room marks it
            // dirty again.
            if std::mem::take(&mut view.dirty)
                && view.visible
                && view.page.is_some()
                && !view.metrics.is_empty()
            {
                self.queue.push(EngineEvent::FrameReady { view: id });
            }
        }
        coalesce(&mut self.queue);
        let count = self.queue.len().min(MAX_EVENTS_PER_PUMP);
        events.extend(self.queue.drain(..count));
        match (self.queue.is_empty(), deadline) {
            (false, _) => PumpStatus::Pending { deadline: None },
            (true, Some(at)) => PumpStatus::Pending { deadline: Some(at) },
            (true, None) => PumpStatus::Idle,
        }
    }

    fn present(&mut self, id: ViewId, permit: T::Permit) -> Result<PresentOutcome, EngineError> {
        self.running()?;
        let view = self
            .views
            .get_mut(&id)
            .ok_or(EngineError::UnknownView(id))?;
        let Some(page) = view.page() else {
            return Ok(PresentOutcome::NotReady);
        };
        // The permit is for one layout epoch. `demo:slow` shows nothing until its frame for
        // that epoch is ready; dropping the permit presents nothing.
        if page == Page::Slow && view.rendered != Some(T::permit_epoch(&permit)) {
            return Ok(PresentOutcome::NotReady);
        }
        // The host issues the permit for the target's current metrics. `SetMetrics` for that
        // layout can still be queued, so the view's copy may be one layout behind.
        let metrics = view.target.metrics();
        let scene = paint::Scene {
            page,
            failed: view.failed,
            focused: view.focused,
            pointer: view.pointer,
            elapsed: view.started.elapsed(),
        };
        view.target
            .submit(permit, &mut |frame| {
                paint::paint(frame, &scene, metrics);
                Ok(())
            })
            .map_err(|message| EngineError::View { view: id, message })?;
        // An animation asks for its next frame as soon as this one is submitted; the host's
        // frame callback paces it.
        view.dirty |= page == Page::Animation && !view.failed;
        Ok(PresentOutcome::Submitted)
    }

    fn close_view(&mut self, id: ViewId) {
        // Dropping the view drops its target. A Wayland lease retires the host's target.
        if self.views.remove(&id).is_some() {
            self.queue.retain(|event| event.view() != Some(id));
            self.queue.push(EngineEvent::ViewClosed { view: id });
        }
    }

    fn shutdown(&mut self) {
        self.views.clear();
        self.queue.clear();
        self.site_jobs.clear();
        self.shut_down = true;
    }
}

impl<T: CpuTarget> DemoRuntime<T> {
    /// The kinds a forget or a list reports: cookies and storage, in memory.
    fn stored_kinds() -> SiteDataKinds {
        CAPABILITIES.site_data
    }

    /// The answer to `request`, from the sites visited so far.
    fn answer_site(&mut self, request: SiteDataRequest) -> EngineEvent {
        let kinds = Self::stored_kinds();
        match request {
            SiteDataRequest::List { request } => {
                let mut sites: Vec<SiteEntry> = self
                    .sites
                    .iter()
                    .map(|name| SiteEntry {
                        name: name.clone(),
                        kinds,
                    })
                    .collect();
                let more = sites.len() > MAX_SITES;
                sites.truncate(MAX_SITES);
                EngineEvent::SitesListed {
                    request,
                    sites,
                    more,
                }
            }
            SiteDataRequest::Forget { request, site } => EngineEvent::SiteDataDone {
                request,
                result: Ok(self.forget(site)),
            },
            SiteDataRequest::ForgetAll { request } => {
                let removed: Vec<String> = self.sites.iter().cloned().collect();
                self.sites.clear();
                EngineEvent::SiteDataDone {
                    request,
                    result: Ok(SiteDataOutcome {
                        removed,
                        kinds,
                        durable: false,
                        profile: true,
                    }),
                }
            }
        }
    }

    /// Forgets `site` and says what went. Nothing is on disk; the engine still has a profile.
    fn forget(&mut self, site: SiteKey) -> SiteDataOutcome {
        let host = match site {
            SiteKey::Host(host) => Some(host),
            SiteKey::LocalFiles => None,
        };
        let removed: Vec<String> = self
            .sites
            .iter()
            .filter(|name| host.as_ref().is_some_and(|host| site_covers(name, host)))
            .cloned()
            .collect();
        for name in &removed {
            self.sites.remove(name);
        }
        SiteDataOutcome {
            removed,
            kinds: Self::stored_kinds(),
            durable: false,
            profile: true,
        }
    }
}

/// `name` is `host`, or a name under it (`www.example.com` under `example.com`).
fn site_covers(name: &str, host: &str) -> bool {
    !host.is_empty()
        && (name == host
            || name
                .strip_suffix(host)
                .is_some_and(|rest| rest.ends_with('.')))
}

#[cfg(test)]
mod tests {
    use sighurt_api::ids::RequestId;

    use super::*;

    #[test]
    fn urls_name_pages() {
        assert_eq!(Page::from_url("demo:pattern"), Ok(Page::Pattern));
        assert_eq!(Page::from_url("demo://animation"), Ok(Page::Animation));
        assert_eq!(Page::from_url("DEMO:Slow?x#y"), Ok(Page::Slow));
        assert_eq!(Page::from_url("demo:"), Ok(Page::Pattern));
        assert_eq!(Page::from_url("demo://fullscreen"), Ok(Page::Fullscreen));
        assert_eq!(
            Page::from_url("demo:fullscreen-unasked"),
            Ok(Page::FullscreenUnasked)
        );
        assert!(matches!(
            Page::from_url("demo:error"),
            Err(NavigationError::Load(_))
        ));
        assert!(matches!(
            Page::from_url("demo:nope"),
            Err(NavigationError::Load(_))
        ));
        assert!(Page::from_url("https://demo.test/").is_err());
    }

    #[test]
    fn replaceable_events_keep_only_the_latest_per_view() {
        let (a, b) = (ViewId::next(), ViewId::next());
        let title = |view, title: &str| EngineEvent::TitleChanged {
            view,
            title: Some(title.into()),
        };
        let mut events = vec![
            title(a, "1"),
            EngineEvent::ViewReady { view: a },
            title(b, "b"),
            title(a, "2"),
            EngineEvent::FrameReady { view: a },
            EngineEvent::FrameReady { view: a },
        ];
        coalesce(&mut events);
        assert_eq!(
            events,
            vec![
                EngineEvent::ViewReady { view: a },
                title(b, "b"),
                title(a, "2"),
                EngineEvent::FrameReady { view: a },
            ]
        );
    }

    #[test]
    fn the_demo_tree_is_well_formed() {
        let snapshot = snapshot(DocumentGeneration::next(), "t", "x", true, 1);
        assert_eq!(snapshot.check(), Ok(()));
    }

    #[test]
    fn typed_text_is_bounded() {
        let mut text = "åäö".repeat(30);
        keep_last_chars(&mut text, MAX_TYPED);
        assert_eq!(text.chars().count(), MAX_TYPED);
        assert!(text.ends_with("åäö"));
    }

    /// A target that is never presented. The field's focus does not need pixels.
    struct Mem {
        metrics: Metrics,
    }

    struct Permit {
        epoch: LayoutEpoch,
    }

    impl CpuTarget for Mem {
        type Permit = Permit;

        fn metrics(&self) -> Metrics {
            self.metrics
        }

        fn permit_epoch(permit: &Self::Permit) -> LayoutEpoch {
            permit.epoch
        }

        fn submit(
            &mut self,
            _: Self::Permit,
            _: &mut dyn FnMut(sighurt_api::present::Frame<'_>) -> Result<(), String>,
        ) -> Result<(), String> {
            Ok(())
        }
    }

    fn pump_all(runtime: &mut DemoRuntime<Mem>) -> Vec<EngineEvent> {
        let mut all = Vec::new();
        loop {
            let mut batch = Vec::new();
            let status = runtime.pump(&mut batch);
            all.extend(batch);
            match status {
                PumpStatus::Pending { deadline: None } => {}
                PumpStatus::Idle | PumpStatus::Pending { deadline: Some(_) } => break,
            }
        }
        all
    }

    fn last_text_input(events: &[EngineEvent]) -> Option<bool> {
        events.iter().rev().find_map(|event| match event {
            EngineEvent::TextInputChanged { state, .. } => Some(state.is_some()),
            _ => None,
        })
    }

    #[test]
    fn find_counts_the_pages_text_and_walks_the_matches_around() {
        use sighurt_api::geometry::{Scale, WindowRect};

        let mut runtime = DemoRuntime::new();
        let view = ViewId::next();
        let metrics = Metrics::new(
            LayoutEpoch::next(),
            WindowRect {
                x: 0,
                y: 0,
                width: 80,
                height: 40,
            },
            Scale::ONE,
        );
        runtime
            .open_view(view, ViewOptions::default(), Mem { metrics })
            .unwrap();
        let navigate = |runtime: &mut DemoRuntime<Mem>| {
            runtime
                .command(
                    view,
                    EngineCommand::Navigate {
                        navigation: NavigationId::next(),
                        url: "demo://pattern".into(),
                    },
                )
                .unwrap();
            pump_all(runtime)
                .iter()
                .find_map(|event| match event {
                    EngineEvent::NavigationCommitted { document, .. } => Some(*document),
                    _ => None,
                })
                .expect("committed")
        };
        let document = navigate(&mut runtime);
        let find = |runtime: &mut DemoRuntime<Mem>, command| {
            runtime.command(view, EngineCommand::Find(command)).unwrap();
            pump_all(runtime)
                .into_iter()
                .filter_map(|event| match event {
                    EngineEvent::FindResult {
                        document: d,
                        found,
                        current,
                        total,
                        ..
                    } => Some((d, found, current, total)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let search = RequestId::next();
        let start = |text: &str, case_sensitive| FindCommand::Search {
            search,
            document,
            text: text.into(),
            case_sensitive,
        };
        // "page": the paragraph and both links.
        let three = (document, true, Some(1), Some(3));
        assert_eq!(find(&mut runtime, start("page", false)), [three]);
        assert_eq!(
            find(&mut runtime, start("PAGE", false)),
            [three],
            "case does not matter"
        );
        assert_eq!(
            find(&mut runtime, start("PAGE", true)),
            [(document, false, None, Some(0))],
            "unless asked"
        );
        find(&mut runtime, start("page", false));
        let next = FindCommand::Next { search };
        let previous = FindCommand::Previous { search };
        assert_eq!(find(&mut runtime, next.clone())[0].2, Some(2));
        assert_eq!(find(&mut runtime, next.clone())[0].2, Some(3));
        assert_eq!(find(&mut runtime, next.clone())[0].2, Some(1), "wraps");
        assert_eq!(find(&mut runtime, previous.clone())[0].2, Some(3), "back");
        // Another search's move does nothing.
        let other = RequestId::next();
        assert!(find(&mut runtime, FindCommand::Next { search: other }).is_empty());
        // A new document ends the search.
        navigate(&mut runtime);
        assert!(find(&mut runtime, next.clone()).is_empty());
        // A search for an old document is dropped.
        assert!(find(&mut runtime, start("page", false)).is_empty());
        // Stop ends it.
        let document = navigate(&mut runtime);
        let start = FindCommand::Search {
            search,
            document,
            text: "Press".into(),
            case_sensitive: true,
        };
        assert_eq!(find(&mut runtime, start)[0].3, Some(1));
        assert!(find(&mut runtime, FindCommand::Stop { search }).is_empty());
        assert!(find(&mut runtime, previous).is_empty());
    }

    #[test]
    fn focusing_the_field_reports_text_input_and_a_new_document_clears_it() {
        use sighurt_api::engine::EngineRuntime;
        use sighurt_api::geometry::{Scale, WindowRect};

        let mut runtime = DemoRuntime::new();
        let view = ViewId::next();
        let metrics = Metrics::new(
            LayoutEpoch::next(),
            WindowRect {
                x: 0,
                y: 0,
                width: 80,
                height: 40,
            },
            Scale::ONE,
        );
        runtime
            .open_view(view, ViewOptions::default(), Mem { metrics })
            .unwrap();
        runtime
            .command(
                view,
                EngineCommand::Navigate {
                    navigation: NavigationId::next(),
                    url: "demo://pattern".into(),
                },
            )
            .unwrap();
        let events = pump_all(&mut runtime);
        assert_eq!(last_text_input(&events), Some(false));
        let document = events
            .iter()
            .find_map(|event| match event {
                EngineEvent::NavigationCommitted { document, .. } => Some(*document),
                _ => None,
            })
            .expect("committed");

        let semantic = |action| EngineCommand::Semantic { document, action };
        runtime
            .command(view, semantic(SemanticAction::Focus(NodeId(NODE_FIELD))))
            .unwrap();
        assert_eq!(last_text_input(&pump_all(&mut runtime)), Some(true));
        runtime
            .command(
                view,
                semantic(SemanticAction::SetValue {
                    node: NodeId(NODE_FIELD),
                    value: "zq".into(),
                }),
            )
            .unwrap();
        assert_eq!(last_text_input(&pump_all(&mut runtime)), Some(true));
        runtime
            .command(
                view,
                semantic(SemanticAction::Focus(NodeId(NODE_LINK_ANIMATION))),
            )
            .unwrap();
        assert_eq!(last_text_input(&pump_all(&mut runtime)), Some(false));
        runtime
            .command(view, semantic(SemanticAction::Focus(NodeId(NODE_FIELD))))
            .unwrap();
        runtime
            .command(
                view,
                EngineCommand::Navigate {
                    navigation: NavigationId::next(),
                    url: "demo://animation".into(),
                },
            )
            .unwrap();
        assert_eq!(last_text_input(&pump_all(&mut runtime)), Some(false));
    }

    fn open_page(runtime: &mut DemoRuntime<Mem>, url: &str) -> ViewId {
        use sighurt_api::geometry::{Scale, WindowRect};
        let view = ViewId::next();
        let metrics = Metrics::new(
            LayoutEpoch::next(),
            WindowRect {
                x: 0,
                y: 0,
                width: 80,
                height: 40,
            },
            Scale::ONE,
        );
        runtime
            .open_view(view, ViewOptions::default(), Mem { metrics })
            .unwrap();
        runtime
            .command(
                view,
                EngineCommand::Navigate {
                    navigation: NavigationId::next(),
                    url: url.into(),
                },
            )
            .unwrap();
        view
    }

    fn site_events(events: &[EngineEvent]) -> Vec<&EngineEvent> {
        events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    EngineEvent::SitesListed { .. } | EngineEvent::SiteDataDone { .. }
                )
            })
            .collect()
    }

    #[test]
    fn visiting_a_page_stores_demo_and_a_forget_answers_on_the_next_pump() {
        let mut runtime = DemoRuntime::new();
        let view = open_page(&mut runtime, "demo://pattern");
        // Accepted, and not answered until the pump.
        let request = RequestId::next();
        runtime
            .site_data(SiteDataRequest::Forget {
                request,
                site: SiteKey::Host("demo".into()),
            })
            .unwrap();
        let events = pump_all(&mut runtime);
        let reports = site_events(&events);
        assert_eq!(reports.len(), 1, "{events:?}");
        match reports[0] {
            EngineEvent::SiteDataDone {
                request: id,
                result: Ok(outcome),
            } => {
                assert_eq!(*id, request);
                assert_eq!(outcome.removed, ["demo"]);
                assert!(!outcome.durable);
                assert!(outcome.profile);
                assert!(outcome.kinds.cookies && outcome.kinds.storage);
                assert!(!outcome.kinds.caches && !outcome.kinds.hsts);
            }
            other => panic!("{other:?}"),
        }

        // A second visit does not store the name twice, and the first forget took it.
        open_page(&mut runtime, "demo://animation");
        let again = RequestId::next();
        runtime
            .site_data(SiteDataRequest::Forget {
                request: again,
                site: SiteKey::Host("demo".into()),
            })
            .unwrap();
        // Two forgets queued before one pump both arrive: the reports are not replaceable.
        let other = RequestId::next();
        runtime
            .site_data(SiteDataRequest::Forget {
                request: other,
                site: SiteKey::Host("other.test".into()),
            })
            .unwrap();
        let events = pump_all(&mut runtime);
        let dones: Vec<_> = site_events(&events)
            .into_iter()
            .filter_map(|event| match event {
                EngineEvent::SiteDataDone {
                    request,
                    result: Ok(outcome),
                } => Some((*request, outcome.removed.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            dones,
            vec![(again, vec!["demo".into()]), (other, Vec::new())]
        );

        // Closing the view keeps the record; a failed page never adds one.
        runtime.close_view(view);
        let _ = pump_all(&mut runtime);
        let mut fresh = DemoRuntime::new();
        open_page(&mut fresh, "demo:error");
        let list = RequestId::next();
        fresh
            .site_data(SiteDataRequest::List { request: list })
            .unwrap();
        let events = pump_all(&mut fresh);
        assert!(
            matches!(
                site_events(&events).as_slice(),
                [EngineEvent::SitesListed { sites, more: false, .. }] if sites.is_empty()
            ),
            "{events:?}"
        );

        fresh.shutdown();
        let error = fresh.site_data(SiteDataRequest::List {
            request: RequestId::next(),
        });
        assert!(matches!(error, Err(EngineError::Runtime(_))), "{error:?}");
    }

    #[test]
    fn list_names_the_stored_site_and_forget_all_clears_it() {
        let mut runtime = DemoRuntime::new();
        open_page(&mut runtime, "demo:pattern");
        let _ = pump_all(&mut runtime);
        let list = RequestId::next();
        runtime
            .site_data(SiteDataRequest::List { request: list })
            .unwrap();
        let events = pump_all(&mut runtime);
        match site_events(&events).as_slice() {
            [EngineEvent::SitesListed {
                request,
                sites,
                more: false,
            }] => {
                assert_eq!(*request, list);
                assert_eq!(sites.len(), 1);
                assert_eq!(sites[0].name, "demo");
                assert_eq!(sites[0].kinds, CAPABILITIES.site_data);
            }
            other => panic!("{other:?}"),
        }
        runtime
            .site_data(SiteDataRequest::ForgetAll {
                request: RequestId::next(),
            })
            .unwrap();
        let events = pump_all(&mut runtime);
        assert!(
            matches!(
                site_events(&events).as_slice(),
                [EngineEvent::SiteDataDone { result: Ok(outcome), .. }]
                    if outcome.removed == ["demo"] && !outcome.durable && outcome.profile
            ),
            "{events:?}"
        );
        runtime
            .site_data(SiteDataRequest::List {
                request: RequestId::next(),
            })
            .unwrap();
        let events = pump_all(&mut runtime);
        assert!(
            matches!(
                site_events(&events).as_slice(),
                [EngineEvent::SitesListed { sites, more: false, .. }] if sites.is_empty()
            ),
            "{events:?}"
        );
    }

    // The `ask-*` pages.

    fn click(runtime: &mut DemoRuntime<Mem>, view: ViewId) {
        use sighurt_api::geometry::SurfacePoint;
        use sighurt_api::ids::SeatId;
        use sighurt_api::input::{InputEvent, Modifiers, PointerButton};
        runtime
            .command(
                view,
                EngineCommand::Input(InputEvent {
                    seat: SeatId::next(),
                    kind: InputKind::Pointer(PointerEvent::Button {
                        button: PointerButton::Left,
                        state: ButtonState::Pressed,
                        position: SurfacePoint { x: 5.0, y: 5.0 },
                        modifiers: Modifiers::default(),
                    }),
                }),
            )
            .unwrap();
    }

    fn press(runtime: &mut DemoRuntime<Mem>, view: ViewId, name: &str, repeat: bool) {
        use sighurt_api::ids::SeatId;
        use sighurt_api::input::{InputEvent, KeyCode, KeyEvent, Modifiers};
        runtime
            .command(
                view,
                EngineCommand::Input(InputEvent {
                    seat: SeatId::next(),
                    kind: InputKind::Key(KeyEvent {
                        code: KeyCode(30),
                        key: Key::Named(name.into()),
                        state: ButtonState::Pressed,
                        repeat,
                        modifiers: Modifiers::default(),
                        consumed: Modifiers::default(),
                        text: None,
                    }),
                }),
            )
            .unwrap();
    }

    fn requests(events: &[EngineEvent]) -> Vec<ServiceRequest> {
        events
            .iter()
            .filter_map(|event| match event {
                EngineEvent::ServiceRequested(request) => Some(request.clone()),
                _ => None,
            })
            .collect()
    }

    fn last_title(events: &[EngineEvent]) -> Option<String> {
        events.iter().rev().find_map(|event| match event {
            EngineEvent::TitleChanged { title, .. } => title.clone(),
            _ => None,
        })
    }

    fn answer(
        runtime: &mut DemoRuntime<Mem>,
        view: ViewId,
        request: &ServiceRequest,
        result: ServiceResult,
    ) {
        runtime
            .command(
                view,
                EngineCommand::ResolveServiceRequest {
                    request: request.id,
                    result,
                },
            )
            .unwrap();
    }

    /// Opens `url`, clicks once and returns the one request it asks.
    fn asked(runtime: &mut DemoRuntime<Mem>, url: &str) -> (ViewId, ServiceRequest) {
        let view = open_page(runtime, url);
        pump_all(runtime);
        click(runtime, view);
        let mut asked = requests(&pump_all(runtime));
        assert_eq!(asked.len(), 1, "{url}");
        (view, asked.remove(0))
    }

    #[test]
    fn the_click_that_dismissed_a_question_asks_nothing() {
        let mut runtime = DemoRuntime::new();
        let (view, request) = asked(&mut runtime, "demo:ask-select");
        // The browser cancels the question for a click in the page, then hands the click on.
        runtime
            .command(
                view,
                EngineCommand::ResolveServiceRequest {
                    request: request.id,
                    result: Err(sighurt_api::services::ServiceError::Cancelled),
                },
            )
            .unwrap();
        click(&mut runtime, view);
        assert!(requests(&pump_all(&mut runtime)).is_empty());
        // A later click asks again.
        click(&mut runtime, view);
        assert_eq!(requests(&pump_all(&mut runtime)).len(), 1);
    }

    #[test]
    fn each_ask_page_asks_its_question_once_per_click() {
        let secret = |q: Question| Service::Ask(q);
        let cases: Vec<(&str, Service)> = vec![
            (
                "demo:ask-alert",
                secret(Question::Alert {
                    message: "Hello from demo".into(),
                }),
            ),
            (
                "demo:ask-confirm",
                secret(Question::Confirm {
                    message: "Delete everything?\nThis cannot be undone.".into(),
                }),
            ),
            (
                "demo:ask-prompt",
                secret(Question::Text {
                    message: "Your name?".into(),
                    default: "Ann".into(),
                }),
            ),
            (
                "demo:ask-leave",
                secret(Question::Leave {
                    message: String::new(),
                }),
            ),
            (
                "demo:ask-credentials",
                secret(Question::Credentials {
                    host: "demo.test".into(),
                    realm: Some("Demo realm".into()),
                    proxy: false,
                }),
            ),
            (
                "demo:ask-permission",
                Service::Permission(Permission::Camera),
            ),
        ];
        for (url, service) in cases {
            let mut runtime = DemoRuntime::<Mem>::new();
            let (view, request) = asked(&mut runtime, url);
            assert_eq!(request.service, service, "{url}");
            assert_eq!(request.view, view);
            assert_eq!(request.origin, None);
            // A second click while it is unanswered asks nothing.
            click(&mut runtime, view);
            assert!(requests(&pump_all(&mut runtime)).is_empty(), "{url}");
        }
    }

    #[test]
    fn the_select_has_twelve_options_with_a_disabled_one_and_a_group() {
        let mut runtime = DemoRuntime::<Mem>::new();
        let (_, request) = asked(&mut runtime, "demo:ask-select");
        let Service::Ask(Question::Select { options, selected }) = request.service else {
            panic!("not a select");
        };
        assert_eq!(selected, Some(0));
        assert_eq!(options.len(), 12);
        assert_eq!(options[0].label, "Option 1");
        assert_eq!(options[11].label, "Option 12");
        assert!(options
            .iter()
            .enumerate()
            .all(|(i, o)| o.disabled == (i == 2)));
        assert!(options
            .iter()
            .enumerate()
            .all(|(i, o)| (o.group.as_deref() == Some("More")) == (i >= 6)));
    }

    #[test]
    fn a_key_press_asks_but_a_repeat_and_escape_do_not() {
        let mut runtime = DemoRuntime::<Mem>::new();
        let view = open_page(&mut runtime, "demo:ask-alert");
        pump_all(&mut runtime);
        press(&mut runtime, view, "Escape", false);
        press(&mut runtime, view, "a", true);
        assert!(requests(&pump_all(&mut runtime)).is_empty());
        press(&mut runtime, view, "a", false);
        assert_eq!(requests(&pump_all(&mut runtime)).len(), 1);
    }

    #[test]
    fn answers_become_the_title() {
        use sighurt_api::prompt::Secret;
        use sighurt_api::services::ServiceError;
        let cases: Vec<(&str, ServiceResult, &str)> = vec![
            (
                "demo:ask-alert",
                Ok(ServiceReply::Answer(Answer::Yes)),
                "answer: yes",
            ),
            (
                "demo:ask-confirm",
                Ok(ServiceReply::Answer(Answer::No)),
                "answer: no",
            ),
            (
                "demo:ask-prompt",
                Ok(ServiceReply::Answer(Answer::Text("Bo b".into()))),
                "answer: text Bo b",
            ),
            (
                "demo:ask-select",
                Ok(ServiceReply::Answer(Answer::Choice(4))),
                "answer: choice 4",
            ),
            (
                "demo:ask-credentials",
                Ok(ServiceReply::Answer(Answer::Credentials {
                    user: "ann".into(),
                    password: Secret::new("hunter22".into()),
                })),
                "answer: credentials ann 8",
            ),
            (
                "demo:ask-permission",
                Ok(ServiceReply::Done),
                "answer: granted",
            ),
            (
                "demo:ask-permission",
                Err(ServiceError::Denied),
                "answer: denied",
            ),
            (
                "demo:ask-leave",
                Err(ServiceError::Cancelled),
                "answer: cancelled",
            ),
            (
                "demo:ask-confirm",
                Err(ServiceError::Denied),
                "answer: cancelled",
            ),
        ];
        for (url, result, title) in cases {
            let mut runtime = DemoRuntime::<Mem>::new();
            let (view, request) = asked(&mut runtime, url);
            answer(&mut runtime, view, &request, result);
            let events = pump_all(&mut runtime);
            assert_eq!(last_title(&events).as_deref(), Some(title), "{url}");
            // Answered, it can ask again.
            click(&mut runtime, view);
            assert_eq!(requests(&pump_all(&mut runtime)).len(), 1, "{url}");
        }
    }

    #[test]
    fn a_late_answer_and_a_new_document_are_handled() {
        let mut runtime = DemoRuntime::<Mem>::new();
        let (view, old) = asked(&mut runtime, "demo:ask-confirm");
        runtime
            .command(
                view,
                EngineCommand::Reload {
                    navigation: NavigationId::next(),
                    bypass_cache: false,
                },
            )
            .unwrap();
        let events = pump_all(&mut runtime);
        assert!(events.iter().any(|e| matches!(
            e,
            EngineEvent::ServiceCancelled { request, .. } if *request == old.id
        )));
        answer(
            &mut runtime,
            view,
            &old,
            Ok(ServiceReply::Answer(Answer::Yes)),
        );
        let events = pump_all(&mut runtime);
        assert_eq!(last_title(&events), None);
        // An answered question is not cancelled by the next document.
        click(&mut runtime, view);
        let new = requests(&pump_all(&mut runtime)).remove(0);
        assert_ne!(new.document, old.document);
        answer(
            &mut runtime,
            view,
            &new,
            Ok(ServiceReply::Answer(Answer::Yes)),
        );
        pump_all(&mut runtime);
        runtime
            .command(
                view,
                EngineCommand::Reload {
                    navigation: NavigationId::next(),
                    bypass_cache: false,
                },
            )
            .unwrap();
        let events = pump_all(&mut runtime);
        assert!(!events
            .iter()
            .any(|e| matches!(e, EngineEvent::ServiceCancelled { .. })));
        assert_eq!(
            last_title(&events).as_deref(),
            Some("Demo: click for a confirm")
        );
    }

    #[test]
    fn the_loop_asks_again_after_each_answer_and_counts() {
        use sighurt_api::services::ServiceError;
        let mut runtime = DemoRuntime::<Mem>::new();
        let (view, mut request) = asked(&mut runtime, "demo:ask-loop");
        for n in 1..=3 {
            answer(
                &mut runtime,
                view,
                &request,
                Ok(ServiceReply::Answer(Answer::Yes)),
            );
            let events = pump_all(&mut runtime);
            assert_eq!(last_title(&events), Some(format!("answer: alerts {n}")));
            let mut next = requests(&events);
            assert_eq!(next.len(), 1);
            request = next.remove(0);
        }
        answer(&mut runtime, view, &request, Err(ServiceError::Cancelled));
        let events = pump_all(&mut runtime);
        assert!(requests(&events).is_empty());
        assert_eq!(last_title(&events).as_deref(), Some("answer: cancelled"));
    }

    #[test]
    fn ask_later_asks_only_after_its_delay_with_a_deadline() {
        let mut runtime = DemoRuntime::<Mem>::new();
        let view = open_page(&mut runtime, "demo:ask-later");
        pump_all(&mut runtime);
        click(&mut runtime, view);
        let mut events = Vec::new();
        let status = runtime.pump(&mut events);
        assert!(requests(&events).is_empty());
        let PumpStatus::Pending { deadline: Some(at) } = status else {
            panic!("{status:?}");
        };
        assert!(at > Instant::now());
        // A second click while it waits changes nothing.
        click(&mut runtime, view);
        // Make it due without sleeping.
        runtime.views.get_mut(&view).unwrap().ask_at = Some(Instant::now());
        let asked = requests(&pump_all(&mut runtime));
        assert_eq!(asked.len(), 1);
        assert!(matches!(
            asked[0].service,
            Service::Ask(Question::Confirm { .. })
        ));
    }
    /// A runtime with one view of `width` by `height` logical pixels on `url`: it and the
    /// committed document, with the events so far taken.
    fn hints_view(
        url: &str,
        width: u32,
        height: u32,
    ) -> (DemoRuntime<Mem>, ViewId, DocumentGeneration) {
        use sighurt_api::geometry::{Scale, WindowRect};

        let mut runtime = DemoRuntime::new();
        let view = ViewId::next();
        let metrics = Metrics::new(
            LayoutEpoch::next(),
            WindowRect {
                x: 0,
                y: 0,
                width,
                height,
            },
            Scale::ONE,
        );
        runtime
            .open_view(view, ViewOptions::default(), Mem { metrics })
            .unwrap();
        runtime
            .command(
                view,
                EngineCommand::Navigate {
                    navigation: NavigationId::next(),
                    url: url.into(),
                },
            )
            .unwrap();
        let document = pump_all(&mut runtime)
            .iter()
            .find_map(|event| match event {
                EngineEvent::NavigationCommitted { document, .. } => Some(*document),
                _ => None,
            })
            .expect("committed");
        (runtime, view, document)
    }

    fn hint_answers(
        runtime: &mut DemoRuntime<Mem>,
        view: ViewId,
        document: DocumentGeneration,
    ) -> Vec<HintTargets> {
        let request = RequestId::next();
        runtime
            .command(view, EngineCommand::Hints { request, document })
            .unwrap();
        pump_all(runtime)
            .into_iter()
            .filter_map(|event| match event {
                EngineEvent::HintTargets {
                    request: r,
                    document: d,
                    targets,
                    ..
                } => {
                    assert_eq!((r, d), (request, document));
                    Some(targets)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_hints_page_answers_its_table_in_a_large_view() {
        let (mut runtime, view, document) = hints_view("demo:hints", 800, 600);
        let answers = hint_answers(&mut runtime, view, document);
        assert_eq!(answers.len(), 1);
        let answer = &answers[0];
        assert_eq!(answer.check(), Ok(()));
        assert!(!answer.truncated);
        let expected: Vec<_> = HINTS_PAGE
            .iter()
            .map(|i| (i.node, i.rect, i.kind, i.href.map(String::from)))
            .collect();
        let got: Vec<_> = answer
            .targets
            .iter()
            .map(|t| (t.node.0, t.rect, t.kind, t.href.clone()))
            .collect();
        assert_eq!(got, expected);
    }

    #[test]
    fn a_small_view_cuts_and_drops() {
        let (mut runtime, view, document) = hints_view("demo://hints", 300, 200);
        let answer = hint_answers(&mut runtime, view, document).remove(0);
        let ids: Vec<u64> = answer.targets.iter().map(|t| t.node.0).collect();
        assert_eq!(
            ids,
            [101, 102, 103, 104, 105, 106, 107],
            "108 is below the view"
        );
        let by = |id: u64| answer.targets.iter().find(|t| t.node.0 == id).unwrap().rect;
        let rect = |x, y, width, height| SurfaceRect {
            x,
            y,
            width,
            height,
        };
        assert_eq!(by(106), rect(240, 140, 60, 32), "cut at the right edge");
        assert_eq!(by(107), rect(260, 180, 40, 20), "cut at both edges");
        assert_eq!(by(101), rect(40, 40, 160, 32), "whole");
    }

    #[test]
    fn a_stale_document_gets_no_answer() {
        let (mut runtime, view, document) = hints_view("demo:hints", 800, 600);
        assert!(hint_answers(&mut runtime, view, DocumentGeneration::next()).is_empty());
        assert_eq!(hint_answers(&mut runtime, view, document).len(), 1);
    }

    #[test]
    fn a_page_without_targets_answers_an_empty_list() {
        let (mut runtime, view, document) = hints_view("demo:pattern", 800, 600);
        assert_eq!(
            hint_answers(&mut runtime, view, document),
            [HintTargets::default()]
        );
    }

    #[test]
    fn many_links_are_cut_at_the_most_an_answer_holds() {
        let (mut runtime, view, document) = hints_view("demo:hints-many", 800, 800);
        let answers = hint_answers(&mut runtime, view, document);
        let answer = &answers[0];
        assert_eq!(answer.targets.len(), MAX_HINT_TARGETS);
        assert!(answer.truncated);
        assert_eq!(answer.check(), Ok(()));
        assert_eq!(answer.targets[0].href.as_deref(), Some("demo:pattern#0"));
        assert_eq!(answer.targets[0].rect, many_rect(0));
    }

    #[test]
    fn pressing_the_hints_button_counts_in_the_title() {
        let (mut runtime, view, document) = hints_view("demo:hints", 800, 600);
        runtime
            .command(
                view,
                EngineCommand::Semantic {
                    document,
                    action: SemanticAction::Activate(NodeId(NODE_HINT_BUTTON)),
                },
            )
            .unwrap();
        let events = pump_all(&mut runtime);
        let title = events.iter().rev().find_map(|event| match event {
            EngineEvent::TitleChanged { title, .. } => title.clone(),
            _ => None,
        });
        assert_eq!(title.as_deref(), Some("Hints: pressed 1, unchecked"));
        assert!(events
            .iter()
            .any(|e| matches!(e, EngineEvent::FrameReady { .. })));
        runtime
            .command(
                view,
                EngineCommand::Semantic {
                    document,
                    action: SemanticAction::Activate(NodeId(NODE_HINT_CHECKBOX)),
                },
            )
            .unwrap();
        let events = pump_all(&mut runtime);
        assert!(events.iter().any(|e| matches!(
            e,
            EngineEvent::TitleChanged { title: Some(t), .. } if t == "Hints: pressed 1, checked"
        )));
    }

    #[test]
    fn activating_a_link_asks_to_open_its_address() {
        let (mut runtime, view, document) = hints_view("demo:hints", 800, 600);
        for (node, url) in [(101, "demo:pattern"), (103, "sig://help")] {
            runtime
                .command(
                    view,
                    EngineCommand::Semantic {
                        document,
                        action: SemanticAction::Activate(NodeId(node)),
                    },
                )
                .unwrap();
            assert!(pump_all(&mut runtime).iter().any(|e| matches!(
                e,
                EngineEvent::OpenRequested { url: u, disposition: OpenDisposition::CurrentView, .. }
                    if u == url
            )));
        }
    }

    #[test]
    fn an_action_on_a_missing_node_is_refused() {
        let (mut runtime, view, document) = hints_view("demo:hints", 800, 600);
        let result = runtime.command(
            view,
            EngineCommand::Semantic {
                document,
                action: SemanticAction::Activate(NodeId(NODE_LINK_ANIMATION)),
            },
        );
        assert!(result.is_ok());
        let events = pump_all(&mut runtime);
        assert!(events.contains(&EngineEvent::SemanticRefused {
            view,
            document,
            node: NodeId(NODE_LINK_ANIMATION),
            why: "missing",
        }));
        assert!(!events
            .iter()
            .any(|e| matches!(e, EngineEvent::OpenRequested { .. })));
    }

    #[test]
    fn the_hints_snapshots_are_well_formed() {
        let hints = hints_snapshot(DocumentGeneration::next(), "t", "x", true);
        assert_eq!(hints.check(), Ok(()));
        for item in HINTS_PAGE {
            let node = hints.nodes.iter().find(|n| n.id.0 == item.node).unwrap();
            assert_eq!(node.href.as_deref(), item.href);
        }
        let many = many_snapshot(DocumentGeneration::next(), "t");
        assert_eq!(many.check(), Ok(()));
    }

    /// A runtime with one view showing `url`, its events drained.
    fn shown(url: &str) -> (DemoRuntime<Mem>, ViewId) {
        use sighurt_api::geometry::{Scale, WindowRect};

        let mut runtime = DemoRuntime::new();
        let view = ViewId::next();
        let metrics = Metrics::new(
            LayoutEpoch::next(),
            WindowRect {
                x: 0,
                y: 0,
                width: 80,
                height: 40,
            },
            Scale::ONE,
        );
        runtime
            .open_view(view, ViewOptions::default(), Mem { metrics })
            .unwrap();
        if !url.is_empty() {
            runtime
                .command(
                    view,
                    EngineCommand::Navigate {
                        navigation: NavigationId::next(),
                        url: url.into(),
                    },
                )
                .unwrap();
        }
        pump_all(&mut runtime);
        (runtime, view)
    }

    fn last_status(events: &[EngineEvent]) -> Option<String> {
        events.iter().rev().find_map(|event| match event {
            EngineEvent::StatusTextChanged { text, .. } => text.clone(),
            _ => None,
        })
    }

    #[test]
    fn copy_asks_for_a_clipboard_write_of_the_demo_selection() {
        let (mut runtime, view) = shown("demo://pattern");
        runtime.command(view, EngineCommand::Copy).unwrap();
        let events = pump_all(&mut runtime);
        let [EngineEvent::ServiceRequested(request)] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(request.view, view);
        assert!(matches!(
            &request.service,
            Service::ClipboardWrite { selection: Selection::Clipboard, items }
                if items.len() == 1
                    && items[0].mime_type == "text/plain;charset=utf-8"
                    && items[0].data == b"demo selection"
        ));
        runtime
            .command(
                view,
                EngineCommand::ResolveServiceRequest {
                    request: request.id,
                    result: Ok(sighurt_api::services::ServiceReply::Done),
                },
            )
            .unwrap();
        // No document, nothing to copy.
        let (mut empty, view) = shown("");
        empty.command(view, EngineCommand::Copy).unwrap();
        assert!(pump_all(&mut empty).is_empty());
    }

    #[test]
    fn a_reload_past_the_cache_says_so() {
        let (mut runtime, view) = shown("demo://pattern");
        let reload = |runtime: &mut DemoRuntime<Mem>, bypass_cache| {
            runtime
                .command(
                    view,
                    EngineCommand::Reload {
                        navigation: NavigationId::next(),
                        bypass_cache,
                    },
                )
                .unwrap();
            pump_all(runtime)
        };
        let events = reload(&mut runtime, true);
        assert!(events
            .iter()
            .any(|e| matches!(e, EngineEvent::NavigationCommitted { .. })));
        assert_eq!(
            last_status(&events).as_deref(),
            Some("reloaded past the cache")
        );
        let events = reload(&mut runtime, false);
        assert_eq!(last_status(&events), None);
    }

    #[test]
    fn scrolling_the_resize_page_shows_what_arrived() {
        use sighurt_api::ids::SeatId;
        use sighurt_api::input::{InputEvent, Modifiers};

        let (mut runtime, view) = shown("demo://resize");
        let mut scroll = |delta| {
            runtime
                .command(
                    view,
                    EngineCommand::Input(InputEvent {
                        seat: SeatId::next(),
                        kind: InputKind::Pointer(PointerEvent::Scroll {
                            delta,
                            position: SurfacePoint { x: 10.4, y: 20.6 },
                            modifiers: Modifiers::default(),
                        }),
                    }),
                )
                .unwrap();
            last_status(&pump_all(&mut runtime))
        };
        assert_eq!(
            scroll(ScrollDelta::Wheel { x: -40, y: 0 }).as_deref(),
            Some("scroll wheel -40,0 at 10,21")
        );
        assert_eq!(
            scroll(ScrollDelta::Pixels { x: 0.0, y: 20.0 }).as_deref(),
            Some("scroll pixels 0,20 at 10,21")
        );
    }
}
