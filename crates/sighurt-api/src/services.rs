//! Privileged services a view asks the browser for, and the answers.
//!
//! An engine never performs these itself. It reports a [`ServiceRequest`] as
//! [`EngineEvent::ServiceRequested`](crate::events::EngineEvent::ServiceRequested); the core
//! decides whether the requesting document may have it; the executable performs what was
//! allowed; the answer goes back to the engine as
//! [`EngineCommand::ResolveServiceRequest`](crate::engine::EngineCommand::ResolveServiceRequest),
//! and the adapter completes the engine's own request object with it.
//!
//! - Every request names the view and the [`DocumentGeneration`] it acts for. Once that
//!   document is replaced, its outstanding requests are answered with
//!   [`ServiceError::Cancelled`], and an answer never applies to another document. A decision
//!   the core remembers beyond one document (the Wasm engine used to remember permissions for
//!   the tab's lifetime) is keyed by the request's `origin`, never by view or URL.
//! - Either side can cancel: the engine with
//!   [`EngineEvent::ServiceCancelled`](crate::events::EngineEvent::ServiceCancelled) when the
//!   page no longer wants the result, the browser by answering [`ServiceError::Cancelled`].
//! - Whatever the browser doesn't implement, or doesn't recognise, fails closed with
//!   [`ServiceError::Unsupported`]. Nothing succeeds silently.
//!
//! For downloaded Wasm, the engine enforces the answer at its host-function boundary, so a guest
//! cannot grant itself anything. For in-process native engines the contract is cooperative: it
//! keeps honest code correct, and does not contain an exploited engine.

use std::fmt;
use std::path::PathBuf;

use crate::ids::{DocumentGeneration, PtySession, RequestId, ViewId};
use crate::prompt::{Answer, Question};

/// A view asking for a privileged service.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServiceRequest {
    /// Identifies the request until it is answered or cancelled.
    pub id: RequestId,
    /// The view that asked.
    pub view: ViewId,
    /// The document that asked. An answer is only valid while it is still the view's document.
    pub document: DocumentGeneration,
    /// Who is asking, for the prompt and for remembered decisions, as the adapter's trusted
    /// loading policy defines it, never as the page claims: for the Wasm engine the app origin
    /// of the app's final URL (`app_origin_of`: scheme, host and port, or the containing
    /// directory of a `file://` app); for Servo the committed top-level URL's origin for
    /// clipboard and file requests, and `None` for permission requests, since Servo 0.7 does
    /// not say which frame asks. `None` when the engine can't say: the core then always asks
    /// and never grants from an earlier answer.
    pub origin: Option<String>,
    /// What it asks for.
    pub service: Service,
}

/// The services a view can ask for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    /// Read the clipboard. Answered with [`ServiceReply::Clipboard`] holding the first
    /// available type from `mime_types`.
    ClipboardRead {
        /// Which clipboard.
        selection: Selection,
        /// Acceptable MIME types, most preferred first.
        mime_types: Vec<String>,
        /// The most bytes the engine accepts. The host applies its own cap too; a larger
        /// transfer is abandoned with [`ServiceError::TooLarge`].
        limit: usize,
    },
    /// The user pressed the engine's paste key in the page: what the clipboard gives a paste.
    /// Answered with [`ServiceReply::Paste`]. Only the adapter that saw its engine's paste key
    /// arrive asks for it (never for a read its engine makes by itself, which is
    /// [`Service::ClipboardRead`]), and files never answer anything else. For a
    /// [`Pasted::Files`] answer the adapter reports exactly one
    /// [`EngineEvent::PasteOutcome`](crate::events::EngineEvent::PasteOutcome).
    Paste {
        /// Which clipboard.
        selection: Selection,
        /// The most bytes of text, or of all files together (at most [`MAX_PASTE`]).
        limit: usize,
        /// Whether files may answer. The adapter sets it; the core clears it when its own
        /// conditions do not hold, and the paste is then text.
        files: bool,
    },
    /// Replace the clipboard's contents with `items`, one per MIME type offered. A page's write
    /// keeps only text and HTML items (the core drops the rest). Answered with
    /// [`ServiceReply::Done`], or [`ServiceError::TooLarge`] beyond the host's cap.
    ClipboardWrite {
        /// Which clipboard.
        selection: Selection,
        /// The same content in each offered type.
        items: Vec<ClipboardData>,
    },
    /// Save something to the user's download folder. Answered with [`ServiceReply::Done`]
    /// once the browser has taken the download over.
    Download {
        /// What to save.
        source: DownloadSource,
        /// A file name the page proposes. The browser sanitizes it or picks its own.
        suggested_name: Option<String>,
    },
    /// Let the user pick files or a folder. Answered with [`ServiceReply::Files`], or
    /// [`ServiceError::Cancelled`] when the user dismisses the picker.
    PickFiles {
        /// What to pick.
        mode: PickMode,
        /// Accepted types, as MIME types ("image/png", "image/*") or extensions (".png").
        /// Empty accepts anything.
        filters: Vec<String>,
    },
    /// Hand a URL that no engine should open (`mailto:`, a custom scheme) to the desktop.
    /// Answered with [`ServiceReply::Done`] once handed over.
    OpenExternal {
        /// The URL.
        url: String,
    },
    /// Use a sensitive capability. Answered with [`ServiceReply::Done`] when granted; any
    /// error means not granted.
    Permission(Permission),
    /// Ask the user something: a JavaScript dialog, a `<select>`'s options, HTTP
    /// authentication. Answered with [`ServiceReply::Answer`], or [`ServiceError::Cancelled`]
    /// when it ended without the user's answer ([`Question`] says what that means for each).
    Ask(Question),
    /// What only Sighurt's own pages (`sig://help`, `sig://config`, `sig://terminal`) may ask
    /// for. The core grants it from its own record of which page the view is, fixed when the
    /// view opened, and that page's [`PageGrant`]s; never from the request's `origin` or a URL
    /// the engine reports. Any other view is refused.
    Page(PageRequest),
}

/// What an internal page asks for ([`Service::Page`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageRequest {
    /// Facts about the browser, for the help page and the start screens of the pages that run
    /// a program: answered with [`ServiceReply::Text`] in the form [`PageInfo`] documents.
    /// Never the configuration's text.
    Info(PageInfo),
    /// Start `program` on a new pseudo-terminal of `cols` by `rows` cells: answered with
    /// [`ServiceReply::Pty`], the session, once the program runs. The browser builds the
    /// program's arguments, environment and working directory; the page only chooses from this
    /// closed set. The master side reaches the engine by the session, once, outside this type
    /// (the Wasm engine's `pty::take`); no descriptor is in a service type.
    ///
    /// The core tracks the session (opening, open, closing, closed). Cancelling the request
    /// (the engine's `ServiceCancelled`, or the core when the document ends, the page becomes
    /// a history entry, the tab closes, the setting goes off or `sig` quits) ends the program.
    /// When the program has ended and been reaped, whether by itself or cancelled, the
    /// executable answers the same request a second time with [`ServiceReply::PtyEnded`], which
    /// frees the allowance; the engine gets it too while the document lasts.
    PtyOpen {
        /// What runs.
        program: PtyProgram,
        /// The terminal's width, in cells.
        cols: u16,
        /// The terminal's height, in cells.
        rows: u16,
    },
}

impl PageRequest {
    /// The grant a page needs for this request.
    pub fn grant(&self) -> PageGrant {
        match self {
            Self::Info(PageInfo::Editor) => PageGrant::Editor,
            Self::Info(_) => PageGrant::Info,
            Self::PtyOpen {
                program: PtyProgram::Shell,
                ..
            } => PageGrant::Shell,
            Self::PtyOpen {
                program: PtyProgram::EditConfig,
                ..
            } => PageGrant::Editor,
        }
    }
}

/// Which facts [`PageRequest::Info`] asks for. Each answer is UTF-8 text, one record per line,
/// its fields separated by tabs (`\t`); a field never holds a tab or a line break (the browser
/// replaces them with spaces). Fields are listed in order; a later version may add fields at
/// the end of a record, and readers ignore what they don't know.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageInfo {
    /// `key, value` records: `version` (sig's version), `license`, `authors`, `frontend`
    /// (`window` or `terminal`), `keymap` (where the keys start from: `example` or `bindings`), `chrome`, `renderer`.
    About,
    /// One record per engine of this build, in descriptor order: `name, enabled, default, web,
    /// capabilities` (`yes`/`no` for the three flags; capabilities a space-separated list of
    /// what the engine supports, such as `history page-zoom find semantics`).
    Engines,
    /// One record per built-in command, in [`crate::commands::DOCS`] order: `name, argument,
    /// description` (`argument` as the command line writes it, `[url]`, `<n>`, or empty).
    Commands,
    /// One record per `[commands]` entry of the configuration: `name, commands` (the commands
    /// it runs, as the configuration writes them, separated by ` ; `).
    UserCommands,
    /// The key engine's bindings for the running frontend
    /// ([`crate::keymap::Keys::describe`]): `mode, keys, action, applies`.
    Keys,
    /// `name, path` records: `config` (the configuration file), `config-dir`, `state-dir`,
    /// `session`, `history`, `downloads`. A path the build has none of is left out.
    Paths,
    /// `setting, value` records: the effective values of the settings a new user asks about
    /// (`home`, `search`, `zoom`, `engines.default`, `engines.enabled`, `input.keymap`,
    /// `ui.chrome`, `ui.renderer`, `session.restore`, `history.remember`, `pages.terminal`,
    /// `tui.mode`, `tui.graphics`).
    Settings,
    /// What [`PtyProgram::EditConfig`] would run now, for `sig://config`'s start screen:
    /// `key, value` records: `enabled` (`yes`/`no`, `[pages.config] enabled`), `editor` (the
    /// command line, its words separated by spaces; empty when no editor was found), `from`
    /// (`setting`, `VISUAL`, `EDITOR`, `PATH` or `none`), `programs` (`no` when this build
    /// starts no program on this system, so no editor was looked for; left out where it does),
    /// `file` (the configuration file), `new` (`yes` when the file does not exist yet), then a
    /// `problem` record for each problem of the file as it is (none when it is valid or new). Needs
    /// [`PageGrant::Editor`], not [`PageGrant::Info`].
    Editor,
}

impl PageInfo {
    /// Every kind, in a fixed order.
    pub const ALL: [PageInfo; 8] = [
        Self::About,
        Self::Engines,
        Self::Commands,
        Self::UserCommands,
        Self::Keys,
        Self::Paths,
        Self::Settings,
        Self::Editor,
    ];

    /// Its name in the `sig` import module's `request` (`info:<name>`).
    pub fn name(self) -> &'static str {
        match self {
            Self::About => "about",
            Self::Engines => "engines",
            Self::Commands => "commands",
            Self::UserCommands => "user-commands",
            Self::Keys => "keys",
            Self::Paths => "paths",
            Self::Settings => "settings",
            Self::Editor => "editor",
        }
    }

    /// The kind named `name`.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// What [`PageRequest::PtyOpen`] runs. The browser decides the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PtyProgram {
    /// The user's shell: `[pages.terminal] command`, else `$SHELL`, else `/bin/sh`, in the home
    /// directory.
    Shell,
    /// The user's editor on the configuration file, in its directory: `[pages.config] editor`,
    /// else `$VISUAL`, else `$EDITOR`, else the first of `nvim`, `vim`, `vi` and `nano` found
    /// on `PATH`.
    EditConfig,
}

/// What one internal page may ask for, per operation. Each page is given a fixed set at build
/// time (the `PAGES` table of `sighurt-pages`: help has `Info`, config `Editor`, terminal
/// `Shell`); the Wasm engine checks it at every `sig` host function and the core again from
/// its record of the view's page. A terminal's program is the page's grant, not its choice:
/// `sig://config` and `sig://terminal` run the same module, and each may start only its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageGrant {
    /// [`PageRequest::Info`].
    Info,
    /// [`PageRequest::PtyOpen`] of [`PtyProgram::Shell`].
    Shell,
    /// [`PageRequest::PtyOpen`] of [`PtyProgram::EditConfig`], and [`PageInfo::Editor`].
    Editor,
    /// [`Service::ClipboardWrite`] and [`Service::ClipboardRead`], under their usual rules (a
    /// click or key press in the page, which a read uses up).
    Clipboard,
}

/// Which clipboard: Wayland keeps the ordinary clipboard and the primary selection apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Selection {
    /// The clipboard of copy and paste.
    Clipboard,
    /// The primary selection: the last selected text, pasted with the middle button.
    Primary,
}

/// Clipboard content in one MIME type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClipboardData {
    /// Its type, such as "text/plain;charset=utf-8".
    pub mime_type: String,
    /// The content.
    pub data: Vec<u8>,
}

/// The most bytes one paste carries: its text, or all of its files together.
pub const MAX_PASTE: usize = 16 << 20;

/// The most files one paste carries.
pub const MAX_PASTED_FILES: usize = 16;

/// The most bytes of a pasted file's name.
pub const MAX_PASTED_NAME: usize = 255;

/// What a paste carries: files or text, never both.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pasted {
    /// The clipboard's text.
    Text(String),
    /// A picture from the clipboard, or the copied files: 1 to [`MAX_PASTED_FILES`].
    Files(Vec<PastedFile>),
}

/// One file a paste hands a page. The engine never sees a path and reads no file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PastedFile {
    /// A file name, never a path ([`PastedFile::valid_name`]).
    pub name: String,
    /// Its type, such as "image/png".
    pub mime_type: String,
    /// Its content.
    pub data: Vec<u8>,
}

impl PastedFile {
    /// Whether `name` may name a pasted file: not empty, not `.` or `..`, no path separator
    /// (`/` or `\`), no control character, at most [`MAX_PASTED_NAME`] bytes.
    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= MAX_PASTED_NAME
            && name != "."
            && name != ".."
            && !name
                .chars()
                .any(|c| c == '/' || c == '\\' || c.is_control())
    }
}

/// What a download saves.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DownloadSource {
    /// A resource the browser fetches, with the cookies the engine's [`CookieJar`] gives for
    /// each request of it, if the engine has one.
    Url(String),
    /// Bytes the page produced.
    Data(Vec<u8>),
    /// A transfer of this URL that the engine has started and carries out itself, with its own
    /// cookies, referrer and authentication, into the file the browser makes for it and
    /// answers with ([`ServiceReply::Destination`]): the engine never chooses the path. The
    /// engine reports how it goes under the request's id
    /// ([`EngineEvent::DownloadProgress`](crate::events::EngineEvent::DownloadProgress), then
    /// once [`EngineEvent::DownloadEnded`](crate::events::EngineEvent::DownloadEnded)), and
    /// stops it when the browser asks
    /// ([`EngineRuntime::cancel_download`](crate::engine::EngineRuntime::cancel_download)).
    /// An answer that is not `Destination` means the engine drops the transfer.
    Engine(String),
}

/// The cookies an engine's pages would send, for the browser's own fetch of a download one of
/// them asked for ([`DownloadSource::Url`]). The browser asks again for every request of the
/// fetch, a redirect's too, so a cookie never follows a redirect to another site.
pub trait CookieJar: Send + Sync {
    /// The `Cookie` header's value the engine would send with a request to `url`, an http or
    /// https URL, or `None` for no cookie: the cookies whose domain, path and `Secure` match
    /// `url`, `HttpOnly` ones included (the request is the browser's). With `strict` false the
    /// cookies marked `SameSite=Strict` are left out (the request was started from another
    /// origin). Called on the download's own thread, which it may block briefly while the
    /// engine answers on the owner thread; never called on the owner thread.
    fn cookie_header(&self, url: &str, strict: bool) -> Option<String>;
}

/// What a file picker picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PickMode {
    /// One existing file.
    OpenFile,
    /// Any number of existing files.
    OpenFiles,
    /// One folder.
    OpenFolder,
}

/// A sensitive capability that needs the user's grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
    /// The camera.
    Camera,
    /// The microphone.
    Microphone,
    /// The user's location.
    Geolocation,
    /// Capturing the screen.
    ScreenCapture,
}

/// The answer to a [`ServiceRequest`].
pub type ServiceResult = Result<ServiceReply, ServiceError>;

/// A successful answer. Which one a service gets is documented on [`Service`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ServiceReply {
    /// Done or granted, with nothing to return.
    Done,
    /// Clipboard content that was read.
    Clipboard(ClipboardData),
    /// Files or a folder the user picked. The engine decides what its content may see of them:
    /// the Wasm engine hands guests opaque handles, never paths.
    Files(Vec<PathBuf>),
    /// The file the browser made, empty, for a download the engine transfers itself
    /// ([`DownloadSource::Engine`]): the engine writes the download there, replacing it.
    Destination(PathBuf),
    /// What a paste carries ([`Service::Paste`]).
    Paste(Pasted),
    /// Text an internal page asked for ([`PageRequest`]).
    Text(String),
    /// The user's answer to [`Service::Ask`].
    Answer(Answer),
    /// The terminal an internal page started runs ([`PageRequest::PtyOpen`]): its session.
    Pty(PtySession),
    /// The program of an answered [`PageRequest::PtyOpen`] has ended and was reaped: its exit
    /// status, or `None` when a signal ended it. The second and last answer of that request.
    PtyEnded {
        /// The exit status, if it exited.
        status: Option<i32>,
    },
}

/// Why a service request did not succeed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ServiceError {
    /// Policy or the user said no.
    Denied,
    /// Withdrawn, dismissed, or its document was replaced.
    Cancelled,
    /// The browser doesn't implement this request.
    Unsupported,
    /// The data exceeded the size limit.
    TooLarge,
    /// Allowed, but performing it failed. The message is for the user.
    Failed(String),
}

impl ServiceError {
    /// Its kind, without its message: for a log line, which may not hold what a message names.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Denied => "denied",
            Self::Cancelled => "cancelled",
            Self::Unsupported => "not supported",
            Self::TooLarge => "too large",
            Self::Failed(_) => "failed",
        }
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied => f.write_str("denied"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Unsupported => f.write_str("not supported"),
            Self::TooLarge => f.write_str("too large"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ServiceError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_file_names_are_names_never_paths() {
        for name in [
            "image.png",
            "räksmörgås.txt",
            ".hidden",
            "...",
            "a b",
            &"a".repeat(255),
        ] {
            assert!(PastedFile::valid_name(name), "{name:?}");
        }
        for name in [
            "",
            ".",
            "..",
            "a/b",
            "/etc/passwd",
            "a\\b",
            "a\nb",
            "a\u{0}b",
            "\u{85}",
            &"a".repeat(256),
            // 128 two-byte characters are 256 bytes.
            &"ä".repeat(128),
        ] {
            assert!(!PastedFile::valid_name(name), "{name:?}");
        }
        assert_eq!(MAX_PASTE, 16 * 1024 * 1024);
        assert_eq!(MAX_PASTED_FILES, 16);
    }
}
