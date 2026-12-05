//! One WPE view: its `WebKitWebView` and Sighurt `WPEView`, its target and presentation state,
//! its navigations, the requests it made and its paste under way ([`Paste`]); and the WebKit
//! signals it listens to.
//!
//! The signal handlers only record [`Note`]s (and the replaceable [`Facts`]) in the runtime's
//! [`Inbox`], with what WebKit says at that moment (its address, a [`Snapshot`] of its
//! back-forward list); the runtime turns them into events after WebKit returns. The few
//! decisions taken inside a handler are WebKit's own policy, answered at once: which navigations
//! WebKit performs (web schemes; anything else is refused, and goes to the browser when it is
//! the browser's own or the user started it, as WebKit's user-gesture flag says) and which of
//! the page's it holds for the browser's answer first (`asks`: links and forms the user
//! clicked, as a [`PageNavigation`] that refuses when dropped), that a response it can't
//! show becomes a download (WebKit holds it until the browser names its file, then transfers it
//! itself: `connect_downloads`, `crate::download`), that `window.open` and
//! `target=_blank` make no WebKit view (the browser opens a tab), that context menus are
//! refused, and that a failed load shows no WebKit error page (the browser shows the failure).
//! Script dialogs, option menus and HTTP authentication are questions for the user: a [`Held`]
//! WebKit object against a request, answered once (unanswered, a leave is allowed and the rest
//! refused).
//! The paths of a file chooser's answer are escaped for WebKit, which percent-decodes them
//! (`escape_percent`).
//!
//! Must not own: browser policy (the core decides about every request) or presentation timing
//! (the host's permits).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_int;
use std::rc::Rc;
use std::time::Instant;

use glib::prelude::*;
use glib::translate::*;
use sighurt_api::events::NavigationError;
use sighurt_api::geometry::{BufferSize, SurfaceRect};
use sighurt_api::ids::{DocumentGeneration, LayoutEpoch, RequestId, ViewId};
use sighurt_api::input::SurroundingText;
use sighurt_api::prompt::{Answer as Reply, Question, SelectOption, MAX_CHOICES, MAX_INPUT};
use sighurt_api::services::{
    Permission, PickMode, Service, ServiceReply, ServiceRequest, ServiceResult,
};

use crate::clipboard::ClipboardCall;
use crate::download::{Fact, Pending};
use crate::ffi;
use crate::ime::Ime;
use crate::input::Input;
use crate::navigation::{Navigator, Snapshot};
use crate::platform::{Buffer, View};
use crate::target::{WaylandSlot, WpeTarget};

/// Service requests a view may have outstanding; WebKit's beyond them are refused.
pub const MAX_REQUESTS: usize = 16;

/// Navigations a view holds for the browser's answer; the page's beyond them go ahead without
/// asking.
pub const MAX_HELD: usize = 16;

/// Find operations a view may have unanswered; WebKit's beyond them are not made.
pub const MAX_FIND_ASKED: usize = 64;

/// The most matches WebKit counts for a search; beyond them the total is unknown.
pub const MAX_MATCHES: u32 = 1000;

/// Schemes WebKit loads itself. A navigation of the page's to any other goes to the browser.
const WEB_SCHEMES: [&str; 6] = ["http", "https", "file", "data", "blob", "about"];

/// The `GObject` data key holding a web view's [`ViewId`].
const VIEW_KEY: &str = "sighurt-view";

/// What WebKit said about one view, in order.
pub enum Note {
    Frame(Buffer, Vec<ffi::WPERectangle>),
    /// A document load started.
    Started,
    /// A document load committed at this address.
    Committed(String, Snapshot<glib::Object>),
    /// A document load failed; `provisional` if before it committed.
    Failed {
        provisional: bool,
        error: NavigationError,
    },
    /// The back-forward list changed; `true` if an entry was added.
    ListChanged(bool, Snapshot<glib::Object>),
    /// WebKit's address changed.
    Url(String, Snapshot<glib::Object>),
    /// Loading started (`true`) or stopped, with the address and list then (only when it
    /// stopped: nothing reads them for a start).
    Loading(bool, String, Snapshot<glib::Object>),
    /// A navigation to a URL WebKit doesn't load: the browser's, or the page's.
    Elsewhere(String),
    /// A navigation the page asks for, held for the browser's answer, to this URL.
    Navigation(PageNavigation, String),
    /// WebKit's web process ended, for this reason.
    Terminated(u32),
    /// The page called `window.close()`.
    Close,
    /// The page asks for a new tab with this URL.
    NewView(String),
    /// A permission request, and the permissions it needs (none: refuse it).
    Permission(glib::Object, Vec<Permission>),
    /// A file chooser.
    Files(glib::Object, PickMode, Vec<String>),
    /// A question for the user (a script dialog, an option menu, authentication), with the
    /// WebKit object that waits for the answer.
    Ask(Question, Held),
    /// WebKit ended the question whose object has this address (the page closed its menu, the
    /// load that asked for authentication was cancelled).
    AskEnded(usize),
    /// A download WebKit waits to place: it, its URL and suggested name.
    Download(Pending, String, Option<String>),
    Ime(Ime),
    Script(Result<String, String>),
    /// A semantic script finished.
    Semantic(crate::semantic::Tag, Result<String, String>),
    /// The isolated world's observer saw the DOM change.
    Mutated,
    /// WebKit's find controller answered the oldest find operation not yet answered: the
    /// matches it counted, or none found.
    Find(Option<u32>),
    /// An element of the page is entering (`true`) or leaving element fullscreen
    /// (`enter-fullscreen`, `leave-fullscreen`).
    Fullscreen(bool),
}

/// The replaceable things WebKit said about one view: only the latest matters.
#[derive(Default)]
pub struct Facts {
    pub title: bool,
    pub status: Option<Option<String>>,
    pub cursor: Option<String>,
}

/// What every view's handlers record, for the runtime.
#[derive(Default)]
pub struct Inbox {
    pub notes: Vec<(ViewId, Note)>,
    pub facts: HashMap<ViewId, Facts>,
    /// The clipboard's calls, for the view that had the user's latest input.
    pub clipboard: Vec<ClipboardCall>,
    /// What the signals of the downloads under way said, by download.
    pub downloads: Vec<(RequestId, Fact)>,
}

pub type Shared = Rc<RefCell<Inbox>>;

/// What the focused editable element tells the input method.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextInput {
    pub caret: SurfaceRect,
    pub surrounding: Option<SurroundingText>,
}

/// A service request the view made, until it is answered.
pub struct Request {
    /// The browser's ids for it: one per permission it needs.
    pub ids: Vec<RequestId>,
    pub kind: RequestKind,
}

pub enum RequestKind {
    /// WebKit's permission request, allowed once every id is granted.
    Permission(glib::Object),
    /// WebKit's file chooser request.
    Files(glib::Object),
    /// A question WebKit waits for an answer to.
    Ask(Held),
    /// A paste waiting for the clipboard.
    ClipboardRead,
    /// The user's paste: the rest is the page's [`Page::paste`].
    Paste,
    /// A download WebKit holds until the browser names its file; refused or dropped, it is
    /// cancelled.
    Download(Pending),
    /// Nothing to complete: a clipboard write.
    Done,
}

/// The WebKit object of a question, answered exactly once: by [`resolve`](Self::resolve), or,
/// dropped unanswered (the view closed, the document was replaced), by [`dismiss`](Self::dismiss)
/// the way WebKit's own policy answers (a dialog confirms nothing, a leave is allowed).
pub struct Held {
    kind: HeldKind,
    done: bool,
}

enum HeldKind {
    /// A script dialog, holding a reference of ours, and its type.
    Dialog(*mut ffi::WebKitScriptDialog, std::ffi::c_uint),
    /// An option menu, and the item each choice stands for.
    Menu(glib::Object, Vec<usize>),
    /// An authentication request.
    Auth(glib::Object),
}

impl Held {
    /// Holds `dialog` (a reference is taken).
    fn dialog(dialog: *mut ffi::WebKitScriptDialog, kind: std::ffi::c_uint) -> Self {
        unsafe { ffi::webkit_script_dialog_ref(dialog) };
        Self {
            kind: HeldKind::Dialog(dialog, kind),
            done: false,
        }
    }

    fn menu(menu: glib::Object, items: Vec<usize>) -> Self {
        Self {
            kind: HeldKind::Menu(menu, items),
            done: false,
        }
    }

    fn auth(request: glib::Object) -> Self {
        Self {
            kind: HeldKind::Auth(request),
            done: false,
        }
    }

    /// The address of the object whose own signal can end the question, if it has one.
    fn key(&self) -> Option<usize> {
        match &self.kind {
            HeldKind::Dialog(..) => None,
            HeldKind::Menu(object, _) | HeldKind::Auth(object) => Some(object.as_ptr() as usize),
        }
    }

    /// Answers WebKit with the browser's `result`; anything but the answer the question wants
    /// is the user's refusal.
    fn resolve(mut self, result: &ServiceResult) {
        self.done = true;
        let reply = match result {
            Ok(ServiceReply::Answer(reply)) => Some(reply),
            _ => None,
        };
        unsafe {
            match (&self.kind, reply) {
                (HeldKind::Dialog(dialog, kind), reply) => {
                    match *kind {
                        ffi::WEBKIT_SCRIPT_DIALOG_CONFIRM => {
                            ffi::webkit_script_dialog_confirm_set_confirmed(
                                *dialog,
                                (reply == Some(&Reply::Yes)).into_glib(),
                            )
                        }
                        ffi::WEBKIT_SCRIPT_DIALOG_PROMPT => {
                            if let Some(Reply::Text(text)) = reply {
                                if let Ok(text) = std::ffi::CString::new(input_text(text)) {
                                    ffi::webkit_script_dialog_prompt_set_text(
                                        *dialog,
                                        text.as_ptr(),
                                    );
                                }
                            }
                        }
                        // Leaving unless the user said to stay.
                        ffi::WEBKIT_SCRIPT_DIALOG_BEFORE_UNLOAD_CONFIRM => {
                            ffi::webkit_script_dialog_confirm_set_confirmed(
                                *dialog,
                                (reply != Some(&Reply::No)).into_glib(),
                            )
                        }
                        _ => {}
                    }
                    ffi::webkit_script_dialog_close(*dialog);
                }
                (HeldKind::Menu(menu, items), reply) => {
                    let raw = menu.as_ptr().cast();
                    if let Some(&item) = match reply {
                        Some(Reply::Choice(i)) => items.get(*i),
                        _ => None,
                    } {
                        ffi::webkit_option_menu_activate_item(raw, item as std::ffi::c_uint);
                    }
                    ffi::webkit_option_menu_close(raw);
                }
                (HeldKind::Auth(request), Some(Reply::Credentials { user, password })) => {
                    let user = std::ffi::CString::new(user.replace('\0', "")).unwrap_or_default();
                    let password = std::ffi::CString::new(password.expose().replace('\0', ""))
                        .unwrap_or_default();
                    let credential = ffi::webkit_credential_new(
                        user.as_ptr(),
                        password.as_ptr(),
                        ffi::WEBKIT_CREDENTIAL_PERSISTENCE_NONE,
                    );
                    ffi::webkit_authentication_request_authenticate(
                        request.as_ptr().cast(),
                        credential,
                    );
                    ffi::webkit_credential_free(credential);
                }
                (HeldKind::Auth(request), _) => {
                    ffi::webkit_authentication_request_cancel(request.as_ptr().cast())
                }
            }
        }
    }

    /// WebKit ended the question itself: nothing is left to answer.
    fn ended(&mut self) {
        self.done = true;
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        unsafe {
            if !self.done {
                match &self.kind {
                    HeldKind::Dialog(dialog, kind) => {
                        if *kind == ffi::WEBKIT_SCRIPT_DIALOG_BEFORE_UNLOAD_CONFIRM {
                            ffi::webkit_script_dialog_confirm_set_confirmed(
                                *dialog,
                                glib::ffi::GTRUE,
                            );
                        }
                        ffi::webkit_script_dialog_close(*dialog);
                    }
                    HeldKind::Menu(menu, _) => ffi::webkit_option_menu_close(menu.as_ptr().cast()),
                    HeldKind::Auth(request) => {
                        ffi::webkit_authentication_request_cancel(request.as_ptr().cast())
                    }
                }
            }
            if let HeldKind::Dialog(dialog, _) = &self.kind {
                ffi::webkit_script_dialog_unref(*dialog);
            }
        }
    }
}

/// `text` as a dialog's answer: at most [`MAX_INPUT`] bytes, cut at a character, no NUL.
fn input_text(text: &str) -> String {
    let mut out: String = text.chars().filter(|&c| c != '\0').collect();
    if out.len() > MAX_INPUT {
        let mut end = MAX_INPUT;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    out
}

/// The question of an option menu and the item of each choice: group labels are not choices,
/// they name the group of the items after them.
fn menu_question(menu: *mut ffi::WebKitOptionMenu) -> (Question, Vec<usize>) {
    let mut options = Vec::new();
    let mut items = Vec::new();
    let mut selected = None;
    let mut group = None;
    let n = unsafe { ffi::webkit_option_menu_get_n_items(menu) };
    for i in 0..n {
        if options.len() >= MAX_CHOICES {
            break;
        }
        let item = unsafe { ffi::webkit_option_menu_get_item(menu, i) };
        if item.is_null() {
            continue;
        }
        unsafe {
            let label =
                ffi::string(ffi::webkit_option_menu_item_get_label(item)).unwrap_or_default();
            if ffi::webkit_option_menu_item_is_group_label(item) != 0 {
                group = Some(label);
            } else {
                if ffi::webkit_option_menu_item_is_selected(item) != 0 && selected.is_none() {
                    selected = Some(options.len());
                }
                options.push(SelectOption {
                    label,
                    group: ffi::webkit_option_menu_item_is_group_child(item)
                        .ne(&0)
                        .then(|| group.clone())
                        .flatten(),
                    disabled: ffi::webkit_option_menu_item_is_enabled(item) == 0,
                });
                items.push(i as usize);
            }
            // The item is the menu's (transfer none): never freed here.
        }
    }
    (Question::Select { options, selected }, items)
}

/// The view's find in page. WebKit's find controller answers every search, next and previous
/// with one signal (`found-text` or `failed-to-find-text`), which doesn't say which operation it
/// answers; each operation is one message to the web process, answered in turn, so the answers
/// come in the order the operations were made, and [`asked`](Self::asked) stamps each with the
/// search and document it was made for. (A web process swapped during a navigation could answer
/// out of turn; such an answer is for another document, and dropped, or replaced by the next.)
/// WebKit marks the matches in the document it searched; a new document has none, and
/// `search_finish` at its commit clears those of a document restored from the back-forward
/// cache.
#[derive(Default)]
pub struct Find {
    /// The search moves and stops name, and the document it searches.
    pub current: Option<(RequestId, DocumentGeneration)>,
    /// How many matches the current search's answer counted. A move's answer counts only
    /// itself, so it reports this one.
    total: Option<u32>,
    /// The operations WebKit has not answered yet, oldest first: their search, document, and
    /// whether each is a search (rather than a move).
    asked: VecDeque<(RequestId, DocumentGeneration, bool)>,
    /// Whether the view ever searched: its documents may hold WebKit's marks.
    pub searched: bool,
}

/// A find answer for the browser: the search, its document, found, and the total.
pub type Found = (RequestId, DocumentGeneration, bool, Option<u32>);

impl Find {
    /// Notes an operation of `search` in `document` before WebKit is asked; false (WebKit is
    /// not asked) when [`MAX_FIND_ASKED`] are unanswered.
    pub fn ask(
        &mut self,
        search: RequestId,
        document: DocumentGeneration,
        is_search: bool,
    ) -> bool {
        if self.asked.len() >= MAX_FIND_ASKED {
            return false;
        }
        self.asked.push_back((search, document, is_search));
        if is_search {
            self.current = Some((search, document));
            self.total = None;
            self.searched = true;
        }
        true
    }

    /// Whether moves and stops naming `search` act: it is the current search.
    pub fn is_current(&self, search: RequestId) -> bool {
        self.current.is_some_and(|(s, _)| s == search)
    }

    /// WebKit's answer (`matches`, or none found) to the oldest unanswered operation, for the
    /// browser when that operation's search is still the current one in `document`, the view's.
    pub fn answer(
        &mut self,
        matches: Option<u32>,
        document: Option<DocumentGeneration>,
    ) -> Option<Found> {
        let (search, searched, is_search) = self.asked.pop_front()?;
        if self.current != Some((search, searched)) || document != Some(searched) {
            return None;
        }
        // WebKit says "more than the maximum" with the largest count.
        let total = match (is_search, matches) {
            (true, Some(n)) => (n <= MAX_MATCHES).then_some(n),
            (false, Some(_)) => self.total,
            (_, None) => None,
        };
        if is_search {
            self.total = total;
        }
        Some((search, searched, matches.is_some(), total))
    }
}

/// WebKit's decision about a navigation the page asks for (`asks`), until the browser
/// answers. Dropped unanswered (with its note, its view, its document or the runtime), it is
/// ignored: WebKit would let it go ahead.
pub struct PageNavigation(Option<glib::Object>);

impl PageNavigation {
    /// Lets it go ahead.
    pub fn allow(mut self) {
        if let Some(decision) = self.0.take() {
            unsafe { ffi::webkit_policy_decision_use(decision.as_ptr().cast()) };
        }
    }
}

impl Drop for PageNavigation {
    fn drop(&mut self) {
        if let Some(decision) = self.0.take() {
            unsafe { ffi::webkit_policy_decision_ignore(decision.as_ptr().cast()) };
        }
    }
}

/// The page's paste (`Service::Paste`), from its paste key until its text is pasted or its
/// grant passes, or its files' script has answered. Paste keys pressed meanwhile start nothing.
/// Dropped with its document.
pub struct Paste {
    /// The browser's request.
    pub request: RequestId,
    /// The browser answered it.
    pub answered: bool,
    /// The document it is for.
    pub document: DocumentGeneration,
    /// The document the files may go to, as it was when the key started the paste: the origin
    /// the request carried, or the URL of an opaque one. Never what the view shows later.
    pub expect: sighurt_semantic::paste::Expect,
    /// WebKit's own paste read the clipboard and found nothing granted (`Wanted`).
    pub wanted: bool,
    /// When the text it was answered with stops being readable: WebKit had not read yet.
    pub granted: Option<Instant>,
    /// Its files' script runs, until this time.
    pub script: Option<Instant>,
}

impl Paste {
    pub fn new(
        request: RequestId,
        document: DocumentGeneration,
        expect: sighurt_semantic::paste::Expect,
    ) -> Self {
        Self {
            request,
            answered: false,
            document,
            expect,
            wanted: false,
            granted: None,
            script: None,
        }
    }

    /// The script that gives `files` to the page, when `current`, the view's document now, is
    /// still the one the paste was for; `None` (the files are dropped) otherwise. Whatever the
    /// view's address says now, the script expects the document of the key.
    pub fn files_script(
        &self,
        current: Option<DocumentGeneration>,
        files: &[sighurt_api::services::PastedFile],
    ) -> Option<String> {
        (current == Some(self.document))
            .then(|| sighurt_semantic::paste::script(&self.expect, files))
    }
}

/// What an answer asks of the runtime.
pub enum Answer {
    /// Nothing more.
    None,
    /// Paste this text.
    Paste(String),
    /// The user's paste was answered with this.
    Pasted(ServiceResult),
    /// Withdraw these requests of the same WebKit request.
    Withdraw(Vec<RequestId>),
    /// The download's answer: its file, or `None` when the browser gave none.
    Download(Pending, Option<std::path::PathBuf>),
}

/// The frame a view submitted last, which it can submit again. At most one per view, dropped
/// with it.
pub enum Shown {
    /// WebKit's DMA-BUF, attached to the surface. WebKit gets it back (`released`) once a newer
    /// frame replaced it and the compositor released it, not before: until then its pixels are
    /// the page's.
    Dmabuf(Buffer),
    /// Our `wl_shm` buffer, of this size, holding the last frame copied (the shared-memory
    /// fallback). WebKit's own buffer went back at once.
    Shm(crate::present::BufferKey, (u32, u32)),
    /// WebKit's shared-memory frame last copied into a CPU target. Rendered, and released once
    /// a newer frame replaced it.
    Cpu(Buffer),
}

/// Damage rectangles kept before collapsing to full-buffer damage.
pub const MAX_DAMAGE_RECTS: usize = 16;

/// Damage accumulated across WebKit frames that arrived before a host permit could show them.
///
/// Replacing an unshown frame must keep its damage so compositors with output damage tracking
/// never leave pixels from the dropped frame dark or stale until the next interaction.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PendingDamage {
    #[default]
    None,
    Full,
    Rects(Vec<ffi::WPERectangle>),
}

impl PendingDamage {
    /// Accumulates `rects` from a newly rendered WebKit frame. An empty slice (WebKit's signal
    /// for full-buffer damage), degenerate non-positive rects alone, or more than
    /// [`MAX_DAMAGE_RECTS`] rectangles collapses to [`PendingDamage::Full`].
    pub fn add(&mut self, mut rects: Vec<ffi::WPERectangle>) {
        if matches!(self, Self::Full) {
            return;
        }
        rects.retain(|r| r.width > 0 && r.height > 0);
        if rects.is_empty() {
            *self = Self::Full;
            return;
        }
        match self {
            Self::None => {
                if rects.len() > MAX_DAMAGE_RECTS {
                    *self = Self::Full;
                } else {
                    *self = Self::Rects(rects);
                }
            }
            Self::Rects(existing) => {
                if existing.len() + rects.len() > MAX_DAMAGE_RECTS {
                    *self = Self::Full;
                } else {
                    existing.extend(rects);
                }
            }
            Self::Full => {}
        }
    }

    /// Forces full-buffer damage on the next commit (initial map, remap, resize, crash, stale).
    pub fn mark_full(&mut self) {
        *self = Self::Full;
    }

    /// Resets accumulated damage after a frame has been committed to the compositor.
    pub fn clear(&mut self) {
        *self = Self::None;
    }

    /// Damage rectangles to pass to `present::damage` (`&[]` means whole buffer).
    pub fn as_slice(&self) -> &[ffi::WPERectangle] {
        match self {
            Self::Rects(rects) => rects,
            Self::None | Self::Full => &[],
        }
    }
}

/// One view. `close` drops WebKit's objects first and the target last; the field order is not
/// that sequence.
pub struct Page<T: WpeTarget> {
    pub id: ViewId,
    pub web_view: glib::Object,
    pub view: View,
    pub input: Input,
    /// The latest frame WebKit rendered that is not yet shown.
    pub pending: Option<Buffer>,
    /// Union of damage rects across all unshown frames since the last commit.
    pub pending_damage: PendingDamage,
    /// The epoch of the frame last submitted.
    pub presented: Option<LayoutEpoch>,
    /// The frame last submitted, kept to submit again when the view is shown again: WebKit
    /// renders a static page once, and a target shown again waits for a frame.
    pub(crate) shown: Option<Shown>,
    /// Shown again with nothing new pending: the next permit submits [`shown`](Self::shown).
    pub(crate) reshow: bool,
    pub navigator: Navigator<glib::Object>,
    pub loading: bool,
    pub requests: Vec<Request>,
    /// The user's paste, while it is under way.
    pub paste: Option<Paste>,
    /// Navigations the committed document asked for, waiting for the browser's answer, with
    /// when each was asked.
    pub held: Vec<(RequestId, PageNavigation, Instant)>,
    /// The focused editable element, while there is one.
    pub text_input: Option<TextInput>,
    /// What the frontend asked of the view's semantic snapshots.
    pub semantics: crate::semantic::Semantics,
    /// Find in page.
    pub find: Find,
    /// The document last reported in element fullscreen, until it is reported out of it.
    pub fullscreen: Option<DocumentGeneration>,
    /// The layout epoch last applied. A CPU permit must name it. A Wayland permit does not.
    pub(crate) epoch: LayoutEpoch,
    /// The buffer size of [`epoch`](Self::epoch).
    pub(crate) buffer: BufferSize,
    /// The logical size of [`epoch`](Self::epoch): what link hints' rectangles are scaled to.
    pub(crate) logical: sighurt_api::geometry::LogicalSize,
    /// Wayland surface and shared-memory buffers. None when the target has no display.
    pub(crate) slot: Option<WaylandSlot>,
    /// Dropped after WebKit's objects and, on Wayland, after `slot`.
    pub(crate) target: T,
}

impl<T: WpeTarget> Page<T> {
    pub fn wpe(&self) -> *mut ffi::WPEView {
        self.view.as_ptr()
    }

    pub fn web(&self) -> *mut ffi::WebKitWebView {
        self.web_view.as_ptr().cast()
    }

    /// Reports that the page left element fullscreen, if it was reported in it.
    pub fn left_fullscreen(&mut self) -> Option<sighurt_api::events::EngineEvent> {
        let document = self.fullscreen.take()?;
        Some(sighurt_api::events::EngineEvent::FullscreenChanged {
            view: self.id,
            document,
            fullscreen: false,
        })
    }

    /// WebKit's find controller of the view (owned by the web view).
    pub fn find_controller(&self) -> *mut ffi::WebKitFindController {
        unsafe { ffi::webkit_web_view_get_find_controller(self.web()) }
    }

    /// The origin of the committed page, for service requests: scheme, host and port.
    pub fn origin(&self) -> Option<String> {
        let url = url::Url::parse(self.navigator.url()?).ok()?;
        let origin = url.origin();
        origin.is_tuple().then(|| origin.ascii_serialization())
    }

    /// The service requests for `services`, made for the committed document as one request of
    /// `kind`; `None` without a document or beyond [`MAX_REQUESTS`], which refuses it.
    pub fn ask(
        &mut self,
        services: Vec<Service>,
        kind: RequestKind,
    ) -> Option<Vec<ServiceRequest>> {
        let document = self.navigator.document()?;
        let outstanding: usize = self.requests.iter().map(|r| r.ids.len()).sum();
        if services.is_empty() || outstanding + services.len() > MAX_REQUESTS {
            return None;
        }
        let requests: Vec<ServiceRequest> = services
            .into_iter()
            .map(|service| ServiceRequest {
                id: RequestId::next(),
                view: self.id,
                document,
                origin: self.origin(),
                service,
            })
            .collect();
        self.requests.push(Request {
            ids: requests.iter().map(|r| r.id).collect(),
            kind,
        });
        Some(requests)
    }

    /// Completes WebKit's request with the browser's answer to `id`.
    pub fn answer(&mut self, id: RequestId, result: ServiceResult) -> Answer {
        let Some(index) = self.requests.iter().position(|r| r.ids.contains(&id)) else {
            return Answer::None;
        };
        let request = &mut self.requests[index];
        request.ids.retain(|&i| i != id);
        if matches!(request.kind, RequestKind::Download(_)) {
            let RequestKind::Download(pending) =
                std::mem::replace(&mut request.kind, RequestKind::Done)
            else {
                unreachable!("matched above")
            };
            self.requests.remove(index);
            return Answer::Download(
                pending,
                match result {
                    Ok(ServiceReply::Destination(path)) => Some(path),
                    _ => None,
                },
            );
        }
        match (&request.kind, result) {
            (RequestKind::Permission(_), Ok(_)) if !request.ids.is_empty() => Answer::None,
            (RequestKind::Permission(object), Ok(_)) => {
                unsafe { ffi::webkit_permission_request_allow(object.as_ptr().cast()) };
                self.requests.remove(index);
                Answer::None
            }
            (RequestKind::Permission(object), Err(_)) => {
                unsafe { ffi::webkit_permission_request_deny(object.as_ptr().cast()) };
                Answer::Withdraw(self.requests.remove(index).ids)
            }
            (RequestKind::Files(object), Ok(ServiceReply::Files(paths))) => {
                let paths: Vec<std::ffi::CString> = paths
                    .iter()
                    .filter_map(|p| {
                        std::ffi::CString::new(escape_percent(p.as_os_str().as_encoded_bytes()))
                            .ok()
                    })
                    .collect();
                let mut pointers: Vec<*const std::ffi::c_char> =
                    paths.iter().map(|p| p.as_ptr()).collect();
                pointers.push(std::ptr::null());
                unsafe {
                    ffi::webkit_file_chooser_request_select_files(
                        object.as_ptr().cast(),
                        pointers.as_ptr(),
                    )
                };
                self.requests.remove(index);
                Answer::None
            }
            (RequestKind::Files(object), _) => {
                unsafe { ffi::webkit_file_chooser_request_cancel(object.as_ptr().cast()) };
                self.requests.remove(index);
                Answer::None
            }
            (RequestKind::Ask(_), result) => {
                if let RequestKind::Ask(held) = self.requests.remove(index).kind {
                    held.resolve(&result);
                }
                Answer::None
            }
            (RequestKind::ClipboardRead, Ok(ServiceReply::Clipboard(data))) => {
                self.requests.remove(index);
                match String::from_utf8(data.data) {
                    Ok(text) => Answer::Paste(text),
                    Err(_) => Answer::None,
                }
            }
            (RequestKind::Paste, result) => {
                self.requests.remove(index);
                Answer::Pasted(result)
            }
            (RequestKind::ClipboardRead | RequestKind::Done | RequestKind::Download(_), _) => {
                self.requests.remove(index);
                Answer::None
            }
        }
    }

    /// WebKit ended the question whose object has this address: the request, if still held.
    pub fn ask_ended(&mut self, key: usize) -> Option<RequestId> {
        let index = self
            .requests
            .iter()
            .position(|r| matches!(&r.kind, RequestKind::Ask(held) if held.key() == Some(key)))?;
        let mut request = self.requests.remove(index);
        if let RequestKind::Ask(held) = &mut request.kind {
            held.ended();
        }
        request.ids.first().copied()
    }

    /// Whether a paste already waits for the clipboard.
    pub fn reading_clipboard(&self) -> bool {
        self.requests
            .iter()
            .any(|r| matches!(r.kind, RequestKind::ClipboardRead))
    }
}

/// The view a web view belongs to, from the data [`connect`] gave it.
pub fn view_of(web_view: &glib::Object) -> Option<ViewId> {
    unsafe { web_view.data::<ViewId>(VIEW_KEY).map(|v| *v.as_ref()) }
}

/// WebKit's back-forward list of `web_view`, oldest entry first.
pub fn snapshot(web_view: &glib::Object) -> Snapshot<glib::Object> {
    let list = unsafe { ffi::webkit_web_view_get_back_forward_list(web_view.as_ptr().cast()) };
    let count = |glist: *mut glib::ffi::GList| unsafe {
        let n = glib::ffi::g_list_length(glist);
        glib::ffi::g_list_free(glist);
        n as c_int
    };
    let back = count(unsafe { ffi::webkit_back_forward_list_get_back_list(list) });
    let forward = count(unsafe { ffi::webkit_back_forward_list_get_forward_list(list) });
    let mut snapshot = Snapshot::default();
    for index in -back..=forward {
        let item = unsafe { ffi::webkit_back_forward_list_get_nth_item(list, index) };
        if item.is_null() {
            continue;
        }
        if index == 0 {
            snapshot.current = Some(snapshot.items.len());
        }
        let url = unsafe { ffi::string(ffi::webkit_back_forward_list_item_get_uri(item)) };
        snapshot.urls.push(url.unwrap_or_default());
        snapshot
            .items
            .push(unsafe { from_glib_none(item.cast::<glib::gobject_ffi::GObject>()) });
    }
    snapshot
}

/// WebKit's address of `web_view`.
pub fn address(web_view: &glib::Object) -> String {
    unsafe { ffi::string(ffi::webkit_web_view_get_uri(web_view.as_ptr().cast())) }
        .unwrap_or_default()
}

/// The value of an enum-typed signal argument.
fn enum_arg(value: &glib::Value) -> u32 {
    unsafe { glib::gobject_ffi::g_value_get_enum(value.to_glib_none().0) as u32 }
}

/// The object of an object-typed signal argument (transfer none), or null.
fn object_arg<T>(value: &glib::Value) -> *mut T {
    unsafe { glib::gobject_ffi::g_value_get_object(value.to_glib_none().0).cast() }
}

/// The pointer of a boxed signal argument (transfer none).
fn boxed_arg<T>(value: &glib::Value) -> *mut T {
    unsafe { glib::gobject_ffi::g_value_get_boxed(value.to_glib_none().0).cast() }
}

/// Connects `web_view`'s signals to `inbox` for `view`.
pub fn connect(web_view: &glib::Object, inbox: &Shared, view: ViewId) {
    unsafe { web_view.set_data(VIEW_KEY, view) };
    let weak = Rc::downgrade(inbox);
    let note = move |note: Note| {
        if let Some(inbox) = weak.upgrade() {
            inbox.borrow_mut().notes.push((view, note));
        }
    };
    let weak = Rc::downgrade(inbox);
    let fact = move |set: &dyn Fn(&mut Facts)| {
        if let Some(inbox) = weak.upgrade() {
            set(inbox.borrow_mut().facts.entry(view).or_default());
        }
    };
    let raw = |object: &glib::Object| object.as_ptr().cast::<ffi::WebKitWebView>();

    let n = note.clone();
    web_view.connect_local("load-changed", false, move |args| {
        let web: glib::Object = args[0].get().ok()?;
        match enum_arg(&args[1]) {
            ffi::WEBKIT_LOAD_STARTED => n(Note::Started),
            ffi::WEBKIT_LOAD_COMMITTED => n(Note::Committed(address(&web), snapshot(&web))),
            _ => {}
        }
        None
    });
    let n = note.clone();
    web_view.connect_local("load-failed", false, move |args| {
        let provisional = matches!(
            enum_arg(&args[1]),
            ffi::WEBKIT_LOAD_STARTED | ffi::WEBKIT_LOAD_REDIRECTED
        );
        let error = match args[3].get::<glib::Error>() {
            Ok(e) if is_cancellation(&e) => NavigationError::Cancelled,
            Ok(e) => NavigationError::Load(e.message().to_owned()),
            Err(_) => NavigationError::Load("the page could not be loaded".into()),
        };
        n(Note::Failed { provisional, error });
        // Handled: no WebKit error page; the browser shows the failure.
        Some(true.to_value())
    });
    let n = note.clone();
    web_view.connect_notify_local(Some("uri"), move |web, _| {
        n(Note::Url(address(web), snapshot(web)));
    });
    let n = note.clone();
    web_view.connect_notify_local(Some("is-loading"), move |web, _| {
        let loading = unsafe { ffi::webkit_web_view_is_loading(raw(web)) } != 0;
        let note = match loading {
            true => Note::Loading(true, String::new(), Snapshot::default()),
            false => Note::Loading(false, address(web), snapshot(web)),
        };
        n(note);
    });
    let list: glib::Object = unsafe {
        from_glib_none(
            ffi::webkit_web_view_get_back_forward_list(raw(web_view))
                .cast::<glib::gobject_ffi::GObject>(),
        )
    };
    let n = note.clone();
    let web = web_view.downgrade();
    list.connect_local("changed", false, move |args| {
        let added = !object_arg::<glib::gobject_ffi::GObject>(&args[1]).is_null();
        if let Some(web) = web.upgrade() {
            n(Note::ListChanged(added, snapshot(&web)));
        }
        None
    });
    let n = note.clone();
    web_view.connect_local("decide-policy", false, move |args| {
        let decision: *mut ffi::WebKitPolicyDecision = object_arg(&args[1]);
        match enum_arg(&args[2]) {
            ffi::WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION => {
                let action = unsafe {
                    ffi::webkit_navigation_policy_decision_get_navigation_action(decision)
                };
                let request = unsafe { ffi::webkit_navigation_action_get_request(action) };
                let url = unsafe { ffi::string(ffi::webkit_uri_request_get_uri(request)) }
                    .unwrap_or_default();
                if !loads_itself(&url) {
                    // Noted first: ignoring it may end the browser's request at once. The
                    // browser's activation rule decides what becomes of the page's.
                    n(Note::Elsewhere(url));
                    unsafe { ffi::webkit_policy_decision_ignore(decision) };
                    return Some(true.to_value());
                }
                if !asks(action, request) {
                    return Some(false.to_value()); // WebKit's own: it goes ahead.
                }
                let decision: glib::Object = args[1].get().ok()?;
                n(Note::Navigation(PageNavigation(Some(decision)), url));
                Some(true.to_value())
            }
            ffi::WEBKIT_POLICY_DECISION_TYPE_RESPONSE => {
                let (supported, status) = unsafe {
                    let response = ffi::webkit_response_policy_decision_get_response(decision);
                    (
                        ffi::webkit_response_policy_decision_is_mime_type_supported(decision) != 0,
                        ffi::webkit_uri_response_get_status_code(response),
                    )
                };
                if supported || status == ffi::HTTP_NO_CONTENT {
                    // WebKit's own: show it, or download an attachment.
                    return Some(false.to_value());
                }
                // Content WebKit can't show is a download (WebKit's default ignores it).
                unsafe { ffi::webkit_policy_decision_download(decision) };
                Some(true.to_value())
            }
            _ => Some(false.to_value()),
        }
    });
    let n = note.clone();
    let web_type: glib::Type = unsafe { from_glib(ffi::webkit_web_view_get_type()) };
    web_view.connect_local("create", false, move |args| {
        let action: *mut ffi::WebKitNavigationAction = boxed_arg(&args[1]);
        let url = unsafe {
            ffi::string(ffi::webkit_uri_request_get_uri(
                ffi::webkit_navigation_action_get_request(action),
            ))
        };
        if let Some(url) = url.filter(|u| !u.is_empty()) {
            n(Note::NewView(url));
        }
        // No WebKit view: the browser opens the tab.
        Some(glib::Value::from_type(web_type))
    });
    let n = note.clone();
    web_view.connect_local("close", false, move |_| {
        n(Note::Close);
        None
    });
    let n = note.clone();
    web_view.connect_local("permission-request", false, move |args| {
        let request: glib::Object = args[1].get().ok()?;
        n(Note::Permission(request.clone(), permissions(&request)));
        Some(true.to_value())
    });
    let n = note.clone();
    web_view.connect_local("run-file-chooser", false, move |args| {
        let request: glib::Object = args[1].get().ok()?;
        let raw = request.as_ptr().cast::<ffi::WebKitFileChooserRequest>();
        let multiple = unsafe { ffi::webkit_file_chooser_request_get_select_multiple(raw) } != 0;
        let mode = if multiple {
            PickMode::OpenFiles
        } else {
            PickMode::OpenFile
        };
        let mut filters = Vec::new();
        let types = unsafe { ffi::webkit_file_chooser_request_get_mime_types(raw) };
        if !types.is_null() {
            for i in 0.. {
                match unsafe { ffi::string(*types.add(i)) } {
                    Some(t) => filters.push(t),
                    None => break,
                }
            }
        }
        n(Note::Files(request, mode, filters));
        Some(true.to_value())
    });
    let n = note.clone();
    web_view.connect_local("authenticate", false, move |args| {
        let request: glib::Object = args[1].get().ok()?;
        let raw = request.as_ptr().cast::<ffi::WebKitAuthenticationRequest>();
        let host = unsafe { ffi::string(ffi::webkit_authentication_request_get_host(raw)) };
        let realm = unsafe { ffi::string(ffi::webkit_authentication_request_get_realm(raw)) }
            .filter(|r| !r.is_empty());
        let proxy = unsafe { ffi::webkit_authentication_request_is_for_proxy(raw) } != 0;
        let key = request.as_ptr() as usize;
        let ended = n.clone();
        request.connect_local("cancelled", false, move |_| {
            ended(Note::AskEnded(key));
            None
        });
        let question = Question::Credentials {
            host: host.unwrap_or_default(),
            realm,
            proxy,
        };
        n(Note::Ask(question, Held::auth(request)));
        Some(true.to_value())
    });
    let n = note.clone();
    web_view.connect_local("show-option-menu", false, move |args| {
        let menu: glib::Object = args[1].get().ok()?;
        let (question, items) = menu_question(menu.as_ptr().cast());
        if items.is_empty() {
            unsafe { ffi::webkit_option_menu_close(menu.as_ptr().cast()) };
            return Some(true.to_value());
        }
        let key = menu.as_ptr() as usize;
        let ended = n.clone();
        menu.connect_local("close", false, move |_| {
            ended(Note::AskEnded(key));
            None
        });
        n(Note::Ask(question, Held::menu(menu, items)));
        Some(true.to_value())
    });
    web_view.connect_local("context-menu", false, |_| Some(true.to_value()));
    let n = note.clone();
    web_view.connect_local("script-dialog", false, move |args| {
        let dialog: *mut ffi::WebKitScriptDialog = boxed_arg(&args[1]);
        let kind = unsafe { ffi::webkit_script_dialog_get_dialog_type(dialog) };
        let message = unsafe { ffi::string(ffi::webkit_script_dialog_get_message(dialog)) }
            .unwrap_or_default();
        let question = match kind {
            ffi::WEBKIT_SCRIPT_DIALOG_ALERT => Question::Alert { message },
            ffi::WEBKIT_SCRIPT_DIALOG_CONFIRM => Question::Confirm { message },
            ffi::WEBKIT_SCRIPT_DIALOG_PROMPT => Question::Text {
                message,
                default: unsafe {
                    ffi::string(ffi::webkit_script_dialog_prompt_get_default_text(dialog))
                }
                .unwrap_or_default(),
            },
            _ => Question::Leave { message },
        };
        n(Note::Ask(question, Held::dialog(dialog, kind)));
        Some(true.to_value())
    });
    let f = fact.clone();
    web_view.connect_notify_local(Some("title"), move |_, _| f(&|facts| facts.title = true));
    let f = fact.clone();
    web_view.connect_local("mouse-target-changed", false, move |args| {
        let hit: *mut ffi::WebKitHitTestResult = object_arg(&args[1]);
        let link = unsafe {
            (ffi::webkit_hit_test_result_context_is_link(hit) != 0)
                .then(|| ffi::string(ffi::webkit_hit_test_result_get_link_uri(hit)))
                .flatten()
        };
        f(&|facts| facts.status = Some(link.clone()));
        None
    });
    let find: glib::Object = unsafe {
        from_glib_none(
            ffi::webkit_web_view_get_find_controller(raw(web_view))
                .cast::<glib::gobject_ffi::GObject>(),
        )
    };
    let n = note.clone();
    find.connect_local("found-text", false, move |args| {
        n(Note::Find(Some(args[1].get::<u32>().unwrap_or(0))));
        None
    });
    let n = note.clone();
    find.connect_local("failed-to-find-text", false, move |_| {
        n(Note::Find(None));
        None
    });
    // Element fullscreen. Not handled (false): WebKit asks the view's toplevel, whose state
    // the runtime sets when it takes the note in, which completes WebKit's transition.
    let n = note.clone();
    web_view.connect_local("enter-fullscreen", false, move |_| {
        n(Note::Fullscreen(true));
        Some(false.to_value())
    });
    let n = note.clone();
    web_view.connect_local("leave-fullscreen", false, move |_| {
        n(Note::Fullscreen(false));
        Some(false.to_value())
    });
    web_view.connect_local("web-process-terminated", false, move |args| {
        note(Note::Terminated(enum_arg(&args[1])));
        None
    });
}

/// Connects the network session's downloads to `inbox`: WebKit holds each at its destination
/// (`decide-destination` answers true and sets none) and it is offered to the browser as a
/// download request of its view, as a [`Note::Download`]. One whose view is unknown is
/// cancelled. Returns the handler, for `disconnect`.
pub fn connect_downloads(session: &glib::Object, inbox: &Shared) -> glib::SignalHandlerId {
    let weak = Rc::downgrade(inbox);
    session.connect_local("download-started", false, move |args| {
        let download: glib::Object = args[1].get().ok()?;
        let weak = weak.clone();
        download.connect_local("decide-destination", false, move |args| {
            let download: glib::Object = args[0].get().ok()?;
            let raw = download.as_ptr().cast::<ffi::WebKitDownload>();
            let name = args[1].get::<String>().ok().filter(|n| !n.is_empty());
            let (web, url) = unsafe {
                let response = ffi::webkit_download_get_response(raw);
                let url = match response.is_null() {
                    false => ffi::string(ffi::webkit_uri_response_get_uri(response)),
                    true => ffi::string(ffi::webkit_uri_request_get_uri(
                        ffi::webkit_download_get_request(raw),
                    )),
                };
                (ffi::webkit_download_get_web_view(raw), url)
            };
            let web: Option<glib::Object> = (!web.is_null())
                .then(|| unsafe { from_glib_none(web.cast::<glib::gobject_ffi::GObject>()) });
            // Cancelled when dropped: an unknown view, or no inbox.
            let pending = Pending::new(download);
            if let (Some(view), Some(url), Some(inbox)) =
                (web.as_ref().and_then(view_of), url, weak.upgrade())
            {
                inbox
                    .borrow_mut()
                    .notes
                    .push((view, Note::Download(pending, url, name)));
            }
            Some(true.to_value())
        });
        None
    })
}

/// Keeps WebKit from finding the user's position itself (GeoClue over D-Bus) for `context`'s
/// pages: the browser has no position service yet, so a page the browser granted geolocation
/// hears that none is available. Returns WebKit's manager and the handler, for `disconnect`.
pub fn refuse_positions(context: &glib::Object) -> (glib::Object, glib::SignalHandlerId) {
    let manager: glib::Object = unsafe {
        from_glib_none(ffi::webkit_web_context_get_geolocation_manager(
            context.as_ptr(),
        ))
    };
    let handler = manager.connect_local("start", false, |args| {
        let manager: glib::Object = args[0].get().ok()?;
        let message = c"Sighurt has no position service";
        unsafe { ffi::webkit_geolocation_manager_failed(manager.as_ptr(), message.as_ptr()) };
        Some(true.to_value())
    });
    (manager, handler)
}

/// Whether the browser is asked before WebKit performs `action`, a navigation it would load
/// itself: a link the user clicked or a form the user sent with GET, as WebKit's user-gesture
/// flag and navigation type say, and not a redirect. WebKit's policy decision doesn't say which
/// frame navigates, and a click-made frame loads as a script's navigation would ("other" with a
/// gesture), so neither scripts nor frames loading are asked about, even after a click; they go
/// ahead in WebKit, as the browser's own loads, reloads and traversals do (no gesture). A link
/// clicked inside a frame is asked about like any other. A form sent with POST isn't, since
/// another engine would get only its address.
fn asks(action: *mut ffi::WebKitNavigationAction, request: *mut ffi::WebKitURIRequest) -> bool {
    let (kind, gesture, redirect) = unsafe {
        (
            ffi::webkit_navigation_action_get_navigation_type(action),
            ffi::webkit_navigation_action_is_user_gesture(action) != 0,
            ffi::webkit_navigation_action_is_redirect(action) != 0,
        )
    };
    let get = || {
        let method = unsafe { ffi::string(ffi::webkit_uri_request_get_http_method(request)) };
        method.is_none_or(|m| m.eq_ignore_ascii_case("GET"))
    };
    gesture
        && !redirect
        && match kind {
            ffi::WEBKIT_NAVIGATION_TYPE_LINK_CLICKED => true,
            ffi::WEBKIT_NAVIGATION_TYPE_FORM_SUBMITTED => get(),
            _ => false,
        }
}

/// Whether WebKit loads `url` itself rather than handing it to the browser.
fn loads_itself(url: &str) -> bool {
    url.split_once(':')
        .is_some_and(|(scheme, _)| WEB_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()))
}

/// A cancelled or superseded load, or one that became a download: nothing to show.
fn is_cancellation(error: &glib::Error) -> bool {
    let domain = |name: &str| glib::Quark::from_str(name) == error.domain();
    (domain("WebKitNetworkError") && error.code() == ffi::WEBKIT_NETWORK_ERROR_CANCELLED)
        || (domain("WebKitPolicyError")
            && error.code() == ffi::WEBKIT_POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE)
}

/// The permissions WebKit's `request` needs; none for requests the api has no permission for.
fn permissions(request: &glib::Object) -> Vec<Permission> {
    let raw = request.as_ptr().cast::<ffi::WebKitPermissionRequest>();
    match unsafe { ffi::type_name(raw) }.as_str() {
        "WebKitGeolocationPermissionRequest" => vec![Permission::Geolocation],
        "WebKitUserMediaPermissionRequest" => unsafe {
            if ffi::webkit_user_media_permission_is_for_display_device(raw) != 0 {
                return vec![Permission::ScreenCapture];
            }
            let mut needs = Vec::new();
            if ffi::webkit_user_media_permission_is_for_video_device(raw) != 0 {
                needs.push(Permission::Camera);
            }
            if ffi::webkit_user_media_permission_is_for_audio_device(raw) != 0 {
                needs.push(Permission::Microphone);
            }
            needs
        },
        _ => Vec::new(),
    }
}

/// `path` as `webkit_file_chooser_request_select_files` must be given it: that call
/// percent-decodes its paths, so a literal `%` is written `%25` or a file named `a%2fb.txt`
/// would select `a/b.txt`.
fn escape_percent(path: &[u8]) -> Vec<u8> {
    let mut escaped = Vec::with_capacity(path.len());
    for &byte in path {
        match byte {
            b'%' => escaped.extend_from_slice(b"%25"),
            byte => escaped.push(byte),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_chosen_paths_percent_signs_are_escaped_for_webkit() {
        use super::escape_percent;
        // WebKit percent-decodes what `select_files` is given: `%` must arrive as `%25`.
        assert_eq!(escape_percent(b"/home/u/a%2fb.txt"), b"/home/u/a%252fb.txt");
        assert_eq!(escape_percent(b"100%"), b"100%25");
        assert_eq!(escape_percent(b"%%"), b"%25%25");
        assert_eq!(
            escape_percent(b"/plain path/\xff.txt"),
            b"/plain path/\xff.txt"
        );
        assert_eq!(escape_percent(b""), b"");
    }

    use super::*;

    /// The address the view shows changes between the key and the answer: the files still go
    /// only to the document of the key, which the script checks in the page.
    #[test]
    fn a_pastes_files_expect_the_document_of_its_key() {
        use sighurt_semantic::paste::Expect;
        let document = DocumentGeneration::next();
        let expect = Expect::of(Some("https://a.test".into()), Some("https://a.test/chat"));
        let paste = Paste::new(RequestId::next(), document, expect.unwrap());
        let files = [sighurt_api::services::PastedFile {
            name: "image.png".into(),
            mime_type: "image/png".into(),
            data: b"png".to_vec(),
        }];
        let script = paste.files_script(Some(document), &files).unwrap();
        assert!(
            script.contains("location.origin !== \"https://a.test\")"),
            "{script}"
        );
        assert_eq!(
            paste.files_script(Some(DocumentGeneration::next()), &files),
            None
        );
        // An opaque origin: the URL of the key.
        let expect = Expect::of(None, Some("data:text/html,x")).unwrap();
        let paste = Paste::new(RequestId::next(), document, expect);
        let script = paste.files_script(Some(document), &files).unwrap();
        assert!(
            script.contains("location.href !== \"data:text/html,x\")"),
            "{script}"
        );
    }

    #[test]
    fn find_answers_are_stamped_in_turn_and_dropped_when_stale() {
        let (doc, other) = (DocumentGeneration::next(), DocumentGeneration::next());
        let (one, two) = (RequestId::next(), RequestId::next());
        let mut find = Find::default();
        // A search, a move: answered in turn; the move reports the search's total.
        assert!(find.ask(one, doc, true) && find.ask(one, doc, false));
        assert_eq!(
            find.answer(Some(3), Some(doc)),
            Some((one, doc, true, Some(3)))
        );
        assert_eq!(
            find.answer(Some(1), Some(doc)),
            Some((one, doc, true, Some(3)))
        );
        // A search replaced before its answer: the old answer is dropped, not given the new id.
        assert!(find.ask(one, doc, true) && find.ask(two, doc, true));
        assert!(!find.is_current(one) && find.is_current(two));
        assert_eq!(find.answer(Some(5), Some(doc)), None);
        assert_eq!(find.answer(None, Some(doc)), Some((two, doc, false, None)));
        // More than WebKit counts: found, total unknown.
        assert!(find.ask(two, doc, true));
        assert_eq!(
            find.answer(Some(u32::MAX), Some(doc)),
            Some((two, doc, true, None))
        );
        // An answer for another document, or with nothing asked, is dropped.
        assert!(find.ask(two, doc, false));
        assert_eq!(find.answer(Some(1), Some(other)), None);
        assert_eq!(find.answer(Some(1), Some(doc)), None);
        // Bounded.
        for _ in 0..MAX_FIND_ASKED {
            assert!(find.ask(two, doc, false));
        }
        assert!(!find.ask(two, doc, false));
    }

    #[test]
    fn webkit_loads_web_schemes_and_hands_over_the_rest() {
        for url in [
            "https://a.test/",
            "HTTP://a.test",
            "file:///tmp/x",
            "data:,x",
            "about:blank",
        ] {
            assert!(loads_itself(url), "{url}");
        }
        for url in [
            "mailto:a@b.test",
            "sig://home",
            "tel:123",
            "javascript-ish",
            "",
        ] {
            assert!(!loads_itself(url), "{url}");
        }
    }

    #[test]
    fn pending_damage_unions_dropped_frames_and_preserves_full_damage() {
        let rect = |x, y, width, height| ffi::WPERectangle {
            x,
            y,
            width,
            height,
        };
        let mut damage = PendingDamage::None;
        // Full frame followed by a small partial frame must stay Full (empty slice = full buffer).
        damage.add(Vec::new());
        damage.add(vec![rect(10, 20, 30, 40)]);
        assert_eq!(damage, PendingDamage::Full);
        assert!(damage.as_slice().is_empty());

        // Clearing resets so subsequent partial frames stay partial and accumulate cleanly.
        damage.clear();
        assert_eq!(damage, PendingDamage::None);
        damage.add(vec![rect(0, 0, 50, 50)]);
        damage.add(vec![rect(100, 100, 20, 20)]);
        assert_eq!(
            damage.as_slice(),
            &[rect(0, 0, 50, 50), rect(100, 100, 20, 20)]
        );

        // Exceeding MAX_DAMAGE_RECTS collapses to Full.
        for i in 0..MAX_DAMAGE_RECTS {
            damage.add(vec![rect(i as i32, 0, 1, 1)]);
        }
        assert_eq!(damage, PendingDamage::Full);

        // Non-positive degenerate rectangles collapse to Full rather than zero damage.
        damage.clear();
        damage.add(vec![rect(0, 0, 0, 10), rect(0, 0, 10, -5)]);
        assert_eq!(damage, PendingDamage::Full);

        // mark_full overrides accumulated partial damage (remap/resize/stale).
        damage.clear();
        damage.add(vec![rect(1, 2, 3, 4)]);
        damage.mark_full();
        assert_eq!(damage, PendingDamage::Full);
    }
}
