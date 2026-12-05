//! Performing the privileged services the core allowed: downloads into the download folder,
//! handing URLs to the desktop, clipboard transfers through the frontend ([`Clipboard`]), and
//! pastes.
//!
//! The clipboard itself belongs to the frontend (the Wayland host, or the terminal).
//! This module decides nothing about selections; it asks the frontend to read, write and
//! cancel, and reports the answer to the core.
//!
//! A paste (`Service::Paste`) is a small state machine, keyed by ids that never leave the
//! runtime (a child read to its paste, a thread's job to its paste). When the core let it carry
//! files it looks for one of [`paste::RICH`]: with a frontend that can tell what is offered
//! ([`Clipboard::offered`], the window) it reads the first on offer through the frontend, once;
//! with one that cannot (the terminal) it asks the system clipboard program on a thread
//! ([`paste::program_paste`]). A picture answers it as one file; a list of local files is read
//! on a thread ([`paste::read_files`]); a list that is not local files gives way to the next
//! rich type on offer; a rich read that fails fails the paste (`TooLarge` and too many files
//! with a notice), and does not read text from a clipboard that may have changed. Log lines say
//! what a paste read and how it ended by kind and size, never a name or content. Otherwise, and for a
//! paste without files, it reads the text through the frontend, starting that read in the pass
//! that has the frontend ([`Services::paste_steps`]). Cancelling it, closing its view and
//! shutting down end every phase: a late read is dropped, a thread is told to stop (its program
//! killed and reaped) and its result discarded. At most [`MAX_PASTES`] run at once; another
//! fails.
//!
//! A download of a URL (`DownloadSource::Url`) is fetched by the browser itself, with the
//! cookies of the engine of the page that asked: it follows redirects by hand (at most 10, to
//! http and https only, every hop a GET) and asks the engine's [`CookieJar`] for each hop's own
//! URL, so a cookie for one site never goes to another; the jar is told whether every hop so far
//! has had the first URL's origin (`strict`, for `SameSite=Strict` cookies). Any host is
//! fetched, loopback and private addresses included: which addresses reach this fetch is the
//! core's and the engines' decision (`page.save` is the shown tab's own address; the Servo
//! adapter hands over only addresses of the asking document's origin). A cookie, and a URL
//! with userinfo, is never logged. The file's name is, in this order: the page's suggested
//! name, the final response's `Content-Disposition` (`filename*` before `filename`), the last
//! segment of the final URL, else its host, else `download`; `.html` is added to the name of an
//! HTML response that has none (`page.save` of an address ending in a slash is `example.com.html`);
//! always through [`sanitize`]. A download of
//! `DownloadSource::Engine` is a transfer the engine carries out itself: the browser makes
//! the folder and an empty file under a free name, answers with that path
//! (`ServiceReply::Destination`) and follows the engine's `DownloadProgress` and
//! `DownloadEnded` ([`Services::transfer_progress`], [`Services::transfer_ended`]; an event of
//! another engine than the transfer's, or for an id it does not know, is ignored). A transfer
//! counts against [`MAX_DOWNLOADS`] with the downloads running here. `download.cancel`
//! ([`Services::cancel_all`]) stops both kinds: an own download ends at once, its file removed
//! and a status line saying it was cancelled, and the engines are told to stop their transfers
//! (the session does that, and at quit too); the empty file a transfer's engine left is removed
//! when it ends, and by [`Services::shutdown`], never a file with content.
//!
//! A picture copy (`page.hint image`, [`Services::copy_picture`]) is a fetch whose destination
//! is the clipboard: the same fetch as a download ([`fetch`]: redirects by hand, the engine's
//! cookies asked per hop, no `Referer`), read into memory instead of a file, at most
//! [`MAX_PASTE`] bytes; a `data:` address is decoded locally. [`crate::picture::to_png`] makes
//! a PNG of it on the same thread. The owner loop takes it back ([`Services::pictures_done`]),
//! writes the clipboard where the frontend is ([`Services::write_picture`]; a terminal hands
//! the PNG to `wl-copy` on another thread) and says what became of it. At most
//! [`MAX_PICTURES`] run at once. Nothing logs the address, a cookie or the bytes.
//!
//! Work that takes time runs off the owner thread (downloads on threads of their own, at most
//! [`MAX_DOWNLOADS`] at once, past which a download fails with a notice; clipboard reads however
//! the frontend carries them out) and reports back with its `RequestId` through a channel that
//! wakes the loop. Downloads report progress as short status lines for the status strip, all of
//! them together at most one per [`PROGRESS_EVERY`], as the old browser did: saved as `name`,
//! `name (1)`, ... in the download folder
//! (`[downloads] directory`, else the desktop's, else `~/Downloads`; made by the download that
//! first needs it), a name that never leads out of the folder, is never a dot file, hides no
//! characters and fits a file system's 255 bytes, and no file left behind by
//! a failed or cancelled download: at quit, the file of a download still waiting on its server
//! is deleted by the owner. A page's file chooser is not performed here: the core holds it for
//! the user's `file.choose <path>`, and [`choose_path`] checks that path (a `stat` on the owner
//! thread, no dialog, no portal, no helper program). Permissions have no implementation yet
//! and fail closed with `ServiceError::Unsupported`, as does anything else.
//!
//! Must not own: the decision whether a service is allowed (the core).

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sighurt_api::ids::RequestId;
use sighurt_api::services::{
    ClipboardData, CookieJar, DownloadSource, Pasted, PickMode, Selection, Service, ServiceError,
    ServiceReply, ServiceResult, MAX_PASTE,
};

use crate::paste;
use crate::picture::{self, Picture};

/// The clipboard, as the frontend's platform provides it.
///
/// Page services reach the clipboard only through this. The frontend carries a read out
/// asynchronously and later hands the bytes back; a write is answered at once.
pub trait Clipboard {
    /// Start reading `selection` in the first of `mime_types` it offers, at most `limit` bytes.
    /// The outcome is not returned here: the frontend delivers it later, tagged with `request`.
    fn read(
        &mut self,
        request: RequestId,
        selection: Selection,
        mime_types: &[String],
        limit: usize,
    );

    /// Replace `selection` with `items`.
    fn write(
        &mut self,
        selection: Selection,
        items: Vec<ClipboardData>,
    ) -> Result<(), ServiceError>;

    /// Abandon the read for `request`. Nothing is reported for it.
    fn cancel(&mut self, request: RequestId);

    /// The types the clipboard offers now, when this frontend can tell (the window: the
    /// selection's offer); `None` when it cannot (a terminal).
    fn offered(&mut self, _selection: Selection) -> Option<Vec<String>> {
        None
    }
}

/// The most pastes carried out at once.
pub const MAX_PASTES: usize = 2;

/// How often the running downloads, all of them together, report their progress.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// The most downloads running at once.
pub const MAX_DOWNLOADS: usize = 8;
/// The most bytes of a download's name, before ` (n)` is added to make it unique.
const MAX_NAME: usize = 200;
/// The most clipboard bytes `sig` reads for anyone.
pub const MAX_CLIPBOARD: usize = 16 * 1024 * 1024;
/// The most bytes of an engine's reason a transfer's failure shows.
const MAX_REASON: usize = 200;
/// The most redirects a download of a URL follows.
const MAX_REDIRECTS: usize = 10;
/// How long a download may take, all of it.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// How long quitting waits for cancelled downloads to delete their files.
const CANCEL_GRACE: Duration = Duration::from_millis(500);

/// Most picture copies under way at once.
pub const MAX_PICTURES: usize = 2;

/// What a picture copy's thread reports.
#[derive(Debug)]
pub enum PictureEvent {
    /// The PNG is made; the clipboard has not been written.
    Ready(Picture),
    /// The clipboard has the picture (the terminal's `wl-copy` finished).
    Copied {
        /// Its width in pixels.
        width: u32,
        /// Its height in pixels.
        height: u32,
    },
    /// It failed; says why, in a few words.
    Failed(String),
}

/// What a picture copy's thread reports, with the request it is for.
type PictureReport = (RequestId, PictureEvent);

/// A picture copy under way.
struct PictureJob {
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// Something a service thread finished or reports.
pub enum Completion {
    /// A line for the status strip.
    Status(String),
    /// A thread is done.
    Finished(u64),
}

/// What a service knows of the page that asked for it.
#[derive(Default)]
pub struct Origin<'a> {
    /// The engine of the requesting view, or `""` when there is none.
    pub engine: &'a str,
    /// Its cookies, for the browser's own fetch of a download.
    pub cookies: Option<Arc<dyn CookieJar>>,
}

/// A transfer an engine carries out itself, into the file the browser made for it.
struct Transfer {
    engine: String,
    /// The empty file the browser made; the engine replaces it.
    path: PathBuf,
    name: String,
    /// `download.cancel` asked the engine to stop it.
    cancelled: bool,
}

/// A running download.
struct Download {
    cancel: Arc<AtomicBool>,
    /// Whether its cancelling has been reported, so its thread does not report it again.
    announced: Arc<AtomicBool>,
    /// What its status lines call it: known from the start, better once the response is.
    name: Arc<Mutex<String>>,
    /// The file it writes, from when it is created until it is complete.
    partial: Partial,
    thread: JoinHandle<()>,
}

/// The file a download is writing, until it is complete.
type Partial = Arc<Mutex<Option<PathBuf>>>;

/// Takes the path out of `partial`.
fn take(partial: &Mutex<Option<PathBuf>>) -> Option<PathBuf> {
    partial
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

/// A paste being carried out.
struct Paste {
    selection: Selection,
    /// The most bytes of its text, or of its files together.
    limit: usize,
    phase: Phase,
    /// The rich types on offer after the one being read, in [`paste::RICH`]'s order: a list
    /// that is not local files gives way to them.
    rest: Vec<&'static str>,
}

/// Where a paste is.
enum Phase {
    /// The frontend reads `child` in a type of [`paste::RICH`].
    Rich { child: RequestId, mime_type: String },
    /// The frontend reads `child` as text.
    Text { child: RequestId },
    /// The next read starts in the pass that has the frontend: of this rich type, or of the
    /// text (`None`).
    Next(Option<&'static str>),
    /// A thread works for it: the clipboard program, or reading files.
    Thread {
        job: u64,
        cancel: Arc<AtomicBool>,
        thread: JoinHandle<()>,
    },
}

/// What a paste's thread found: what answers the paste, or `None` for its text.
type Found = Result<Option<Pasted>, ServiceError>;

/// A paste thread's job and what it found.
type Job = (u64, Found);

/// The services in progress.
pub struct Services {
    sender: Sender<Completion>,
    receiver: Receiver<Completion>,
    /// Wakes the owner loop.
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Clipboard reads for pages, which the host answers with `ClipboardRead`.
    clipboard_reads: HashSet<RequestId>,
    downloads: HashMap<u64, Download>,
    /// The engines' transfers, by the request that started them.
    transfers: HashMap<RequestId, Transfer>,
    next: u64,
    /// When a download last reported its progress, shared by all of them.
    progress: Arc<Mutex<Option<Instant>>>,
    /// The pastes under way, by their requests.
    pastes: HashMap<RequestId, Paste>,
    /// The frontend's reads for pastes, to their pastes.
    children: HashMap<RequestId, RequestId>,
    /// The paste threads' jobs, to their pastes.
    jobs: HashMap<u64, RequestId>,
    /// What paste threads found, by job.
    found: (Sender<Job>, Receiver<Job>),
    /// Threads of cancelled pastes, until they end.
    stopping: Vec<JoinHandle<()>>,
    /// The clipboard program a paste asks when the frontend can't tell what is offered.
    pub(crate) program: Box<dyn Fn() -> Option<PathBuf>>,
    /// The picture copies under way, by request.
    pictures: HashMap<RequestId, PictureJob>,
    /// What picture copies reported.
    picture_events: (Sender<PictureReport>, Receiver<PictureReport>),
    /// The program that puts a picture on the system clipboard for a frontend that writes text
    /// only (`wl-copy`).
    pub(crate) copy_program: Box<dyn Fn() -> Option<PathBuf>>,
}

impl Services {
    /// Services whose threads call `wake` when they have something to report.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            sender,
            receiver,
            wake: Arc::new(wake),
            clipboard_reads: HashSet::new(),
            downloads: HashMap::new(),
            transfers: HashMap::new(),
            next: 0,
            progress: Arc::default(),
            pastes: HashMap::new(),
            children: HashMap::new(),
            jobs: HashMap::new(),
            found: mpsc::channel(),
            stopping: Vec::new(),
            pictures: HashMap::new(),
            picture_events: mpsc::channel(),
            program: Box::new(|| paste::program(&std::env::vars_os().collect::<Vec<_>>())),
            copy_program: Box::new(|| {
                paste::copy_program(&std::env::vars_os().collect::<Vec<_>>())
            }),
        }
    }

    /// Performs `service` for `request`, a download into `downloads` if the configuration names
    /// a folder. `Some` is the answer now; `None` means it comes later, through
    /// [`Services::clipboard_read`]. Clipboard work is asked of `clipboard`.
    pub fn perform(
        &mut self,
        clipboard: &mut impl Clipboard,
        request: RequestId,
        service: Service,
        downloads: Option<&Path>,
    ) -> Option<ServiceResult> {
        self.perform_from(clipboard, request, service, downloads, Origin::default())
    }

    /// [`Services::perform`] for a request of the view of `origin`'s engine.
    pub fn perform_from(
        &mut self,
        clipboard: &mut impl Clipboard,
        request: RequestId,
        service: Service,
        downloads: Option<&Path>,
        origin: Origin<'_>,
    ) -> Option<ServiceResult> {
        match service {
            Service::ClipboardRead {
                selection,
                mime_types,
                limit,
            } => {
                self.clipboard_reads.insert(request);
                clipboard.read(request, selection, &mime_types, limit.min(MAX_CLIPBOARD));
                None
            }
            Service::Paste {
                selection,
                limit,
                files,
            } => {
                if self.pastes.len() >= MAX_PASTES {
                    let message = format!("{MAX_PASTES} pastes are under way already");
                    return Some(Err(ServiceError::Failed(message)));
                }
                let limit = limit.min(MAX_PASTE);
                let phase = match files {
                    true => self.rich(clipboard, request, selection, limit),
                    false => Ok(None),
                };
                let (phase, rest) = match phase {
                    Ok(Some(found)) => found,
                    Ok(None) => (
                        self.read_text(clipboard, request, selection, limit),
                        Vec::new(),
                    ),
                    Err(error) => return Some(Err(error)),
                };
                let step = match &phase {
                    Phase::Rich { mime_type, .. } => mime_type.as_str(),
                    Phase::Text { .. } => "text",
                    _ => "the clipboard program",
                };
                log::debug!("paste {request:?} (files: {files}): reads {step}");
                let paste = Paste {
                    selection,
                    limit,
                    phase,
                    rest,
                };
                self.pastes.insert(request, paste);
                None
            }
            Service::ClipboardWrite { selection, items } => {
                // A frontend that can't tell what is offered writes text only (a terminal's
                // OSC 52): a picture goes to the system clipboard through `wl-copy` when there
                // is a Wayland session, and otherwise the text is kept and the user told.
                let terminal = items.iter().any(|i| i.mime_type == "image/png")
                    && clipboard.offered(selection).is_none();
                if terminal {
                    return Some(self.write_with_picture(clipboard, selection, items));
                }
                Some(
                    clipboard
                        .write(selection, items)
                        .map(|()| ServiceReply::Done),
                )
            }
            Service::Download {
                source,
                suggested_name,
            } => Some(folder(downloads).map_err(ServiceError::Failed).and_then(
                |dir| match source {
                    DownloadSource::Engine(url) => {
                        self.transfer(origin.engine, request, &url, suggested_name, &dir)
                    }
                    source => self.download(source, suggested_name, dir, origin.cookies),
                },
            )),
            Service::OpenExternal { url } => Some(open_external(&url)),
            // The core never sends it on: it waits for `file.choose` (`choose_path`).
            Service::PickFiles { .. } => Some(Err(ServiceError::Failed(
                "a file chooser is answered with file.choose".into(),
            ))),
            // The core never hands these over: it answers them itself.
            Service::Permission(_) | Service::Page(_) | Service::Ask(_) => {
                Some(Err(ServiceError::Unsupported))
            }
        }
    }

    /// Starts copying the picture at `url` (`http:`, `https:` or `data:`) for `request`, with
    /// `cookies` (the engine's), on a thread of its own. `Err` says why not (too many under
    /// way, no thread); the outcome is [`PictureEvent::Ready`] or [`PictureEvent::Failed`] from
    /// [`Services::pictures_done`].
    pub fn copy_picture(
        &mut self,
        request: RequestId,
        url: String,
        cookies: Option<Arc<dyn CookieJar>>,
    ) -> Result<(), String> {
        if self.pictures.len() >= MAX_PICTURES {
            return Err("a picture is being copied already".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let (events, report) = (self.picture_events.0.clone(), self.reporter());
        let thread = std::thread::Builder::new()
            .name("sighurt-picture".into())
            .spawn(move || {
                let event = match read_picture(&url, &stop, cookies.as_deref(), &report) {
                    Ok(picture) => PictureEvent::Ready(picture),
                    Err(why) => PictureEvent::Failed(why),
                };
                if events.send((request, event)).is_ok() {
                    (report.wake)();
                }
            })
            .map_err(|e| format!("no thread to fetch it ({e})"))?;
        self.pictures.insert(request, PictureJob { cancel, thread });
        Ok(())
    }

    /// What picture copies reported since the last call, at most `max`.
    pub fn pictures_done(&mut self, max: usize) -> Vec<(RequestId, PictureEvent)> {
        self.picture_events.1.try_iter().take(max).collect()
    }

    /// Puts `picture` on the clipboard for `request`, which `pictures_done` reported ready.
    /// `Some` is the outcome now (a frontend that can tell what is offered, the window, writes
    /// at once); `None` means the outcome comes later as [`PictureEvent::Copied`] or
    /// [`PictureEvent::Failed`] (a terminal gives the PNG to `wl-copy` on a thread). Either way
    /// the copy is over once the outcome is known: call [`Services::picture_ended`].
    pub fn write_picture(
        &mut self,
        clipboard: &mut impl Clipboard,
        request: RequestId,
        picture: Picture,
    ) -> Option<PictureEvent> {
        let Picture { png, width, height } = picture;
        if clipboard.offered(Selection::Clipboard).is_some() {
            let item = ClipboardData {
                mime_type: "image/png".into(),
                data: png,
            };
            return Some(match clipboard.write(Selection::Clipboard, vec![item]) {
                Ok(()) => PictureEvent::Copied { width, height },
                Err(e) => PictureEvent::Failed(format!("the clipboard refused it ({e})")),
            });
        }
        let Some(program) = (self.copy_program)() else {
            return Some(PictureEvent::Failed(
                "no clipboard for pictures here: a terminal needs a Wayland session with wl-copy"
                    .into(),
            ));
        };
        let (events, wake) = (self.picture_events.0.clone(), Arc::clone(&self.wake));
        let spawned = std::thread::Builder::new()
            .name("sighurt-picture-copy".into())
            .spawn(move || {
                let event = match paste::program_copy(&program, Selection::Clipboard, &png) {
                    Ok(()) => PictureEvent::Copied { width, height },
                    Err(why) => PictureEvent::Failed(why),
                };
                if events.send((request, event)).is_ok() {
                    wake();
                }
            });
        match spawned {
            Ok(_) => None,
            Err(e) => Some(PictureEvent::Failed(format!("no thread to copy it ({e})"))),
        }
    }

    /// The copy for `request` is over: its fetch thread is joined. Does nothing for one that
    /// is not under way.
    pub fn picture_ended(&mut self, request: RequestId) {
        if let Some(job) = self.pictures.remove(&request) {
            let _ = job.thread.join();
        }
    }

    /// A page's write with a picture (`image/png`, which the core has checked), for a frontend
    /// that writes text only. With `wl-copy` the picture goes to the clipboard on a service
    /// thread, alone (one type), and its failure is a line for the status strip; without it
    /// the text items are written as they are and the strip says the picture was not copied.
    fn write_with_picture(
        &mut self,
        clipboard: &mut impl Clipboard,
        selection: Selection,
        items: Vec<ClipboardData>,
    ) -> ServiceResult {
        let (pictures, texts): (Vec<_>, Vec<_>) =
            items.into_iter().partition(|i| i.mime_type == "image/png");
        let picture = pictures.into_iter().next().expect("one picture");
        if let Some(program) = (self.copy_program)() {
            let report = self.reporter();
            let name = "copy-picture".to_owned();
            let spawned = std::thread::Builder::new().name(name).spawn(move || {
                if let Err(error) = paste::program_copy(&program, selection, &picture.data) {
                    report.send(Completion::Status(format!(
                        "The picture could not be copied: {error}."
                    )));
                }
            });
            return match spawned {
                Ok(_) => Ok(ServiceReply::Done),
                Err(e) => Err(ServiceError::Failed(format!(
                    "cannot copy the picture: {e}"
                ))),
            };
        }
        self.reporter().send(Completion::Status(
            "The picture could not be copied: a terminal copies text only, and there is no \
             Wayland session with wl-copy here."
                .into(),
        ));
        if texts.is_empty() {
            return Err(ServiceError::Unsupported);
        }
        clipboard
            .write(selection, texts)
            .map(|()| ServiceReply::Done)
    }

    /// The frontend finished a clipboard read: the answer for the page, with the request it
    /// answers, if the read was a page's or a paste's last step (then the paste's request). A paste's read that leads on, and one
    /// of a paste that has ended, give `None`.
    pub fn clipboard_read(
        &mut self,
        request: RequestId,
        result: Result<ClipboardData, ServiceError>,
    ) -> Option<(RequestId, ServiceResult)> {
        // A paste's read answers the paste, not itself.
        let answers = match self.children.get(&request) {
            Some(paste) => *paste,
            None => request,
        };
        self.answer_read(request, result)
            .map(|result| (answers, result))
    }

    /// [`Self::clipboard_read`]'s answer, without the request it answers.
    fn answer_read(
        &mut self,
        request: RequestId,
        result: Result<ClipboardData, ServiceError>,
    ) -> Option<ServiceResult> {
        if self.clipboard_reads.remove(&request) {
            return Some(result.map(ServiceReply::Clipboard));
        }
        let id = self.children.remove(&request)?;
        let mut paste = self.pastes.remove(&id)?;
        match &paste.phase {
            Phase::Text { child } if *child == request => {
                let text = result.and_then(|data| {
                    String::from_utf8(data.data).map_err(|_| {
                        ServiceError::Failed("the clipboard's text is not UTF-8".into())
                    })
                });
                Some(text.map(|text| ServiceReply::Paste(Pasted::Text(text))))
            }
            Phase::Rich { child, mime_type } if *child == request => {
                let data = match result {
                    Ok(data) => data.data,
                    Err(error) => return Some(Err(self.rich_failed(error, paste.limit))),
                };
                if paste::is_picture(mime_type) {
                    let file = paste::picture(mime_type, data);
                    return Some(Ok(ServiceReply::Paste(Pasted::Files(vec![file]))));
                }
                let paths = match paste::local_files(&data) {
                    paste::UriList::Files(paths) => paths,
                    paste::UriList::TooMany => {
                        let error = ServiceError::Failed(paste::TOO_MANY_FILES.into());
                        return Some(Err(self.rich_failed(error, paste.limit)));
                    }
                    paste::UriList::NotFiles => {
                        // Not a list of local files: the next rich type on offer, or the text.
                        let next = (!paste.rest.is_empty()).then(|| paste.rest.remove(0));
                        paste.phase = Phase::Next(next);
                        self.pastes.insert(id, paste);
                        (self.wake)();
                        return None;
                    }
                };
                let limit = paste.limit;
                let work = move |cancel: &AtomicBool| {
                    paste::read_files(&paths, limit, cancel).map(|f| Some(Pasted::Files(f)))
                };
                match self.spawn_paste(id, work) {
                    Ok(phase) => {
                        paste.phase = phase;
                        self.pastes.insert(id, paste);
                        None
                    }
                    Err(error) => Some(Err(error)),
                }
            }
            // A read the paste no longer waits for.
            _ => {
                self.pastes.insert(id, paste);
                None
            }
        }
    }

    /// Carries pastes on, in the pass that has the frontend: takes what their threads found,
    /// and starts the text reads that are due. Returns the pastes it finished, with their
    /// answers.
    pub fn paste_steps(
        &mut self,
        clipboard: &mut impl Clipboard,
    ) -> Vec<(RequestId, ServiceResult)> {
        let mut done = Vec::new();
        let found: Vec<Job> = self.found.1.try_iter().collect();
        for (job, found) in found {
            // A cancelled paste's result is dropped.
            let Some(id) = self.jobs.remove(&job) else {
                continue;
            };
            let Some(mut paste) = self.pastes.remove(&id) else {
                continue;
            };
            if let Phase::Thread { thread, .. } =
                std::mem::replace(&mut paste.phase, Phase::Next(None))
            {
                let _ = thread.join();
            }
            match found {
                Ok(Some(pasted)) => done.push((id, Ok(ServiceReply::Paste(pasted)))),
                Ok(None) => {
                    self.pastes.insert(id, paste);
                }
                Err(error) => done.push((id, Err(self.rich_failed(error, paste.limit)))),
            }
        }
        let due: Vec<(RequestId, Option<&'static str>)> = self
            .pastes
            .iter()
            .filter_map(|(id, paste)| match paste.phase {
                Phase::Next(next) => Some((*id, next)),
                _ => None,
            })
            .collect();
        for (id, next) in due {
            let (selection, limit) = {
                let paste = &self.pastes[&id];
                (paste.selection, paste.limit)
            };
            let phase = match next {
                Some(mime_type) => self.read_rich(clipboard, id, selection, mime_type, limit),
                None => self.read_text(clipboard, id, selection, limit),
            };
            self.pastes.get_mut(&id).expect("due").phase = phase;
        }
        self.stopping.retain(|thread| !thread.is_finished());
        done
    }

    /// Looks for files for paste `request`: the frontend's read of the first rich type on
    /// offer (with the rest on offer, to try after it), or the clipboard program on a thread.
    /// `None` when there is none to look for.
    #[allow(clippy::type_complexity)]
    fn rich(
        &mut self,
        clipboard: &mut impl Clipboard,
        request: RequestId,
        selection: Selection,
        limit: usize,
    ) -> Result<Option<(Phase, Vec<&'static str>)>, ServiceError> {
        match clipboard.offered(selection) {
            Some(types) => {
                let mut rich = paste::rich_offered(&types);
                if rich.is_empty() {
                    return Ok(None);
                }
                let first = rich.remove(0);
                let phase = self.read_rich(clipboard, request, selection, first, limit);
                Ok(Some((phase, rich)))
            }
            None => {
                let Some(program) = (self.program)() else {
                    return Ok(None);
                };
                let work = move |cancel: &AtomicBool| {
                    paste::program_paste(&program, selection, limit, cancel)
                };
                self.spawn_paste(request, work)
                    .map(|phase| Some((phase, Vec::new())))
            }
        }
    }

    /// Starts paste `request`'s read of `mime_type` through the frontend.
    fn read_rich(
        &mut self,
        clipboard: &mut impl Clipboard,
        request: RequestId,
        selection: Selection,
        mime_type: &'static str,
        limit: usize,
    ) -> Phase {
        let child = RequestId::next();
        self.children.insert(child, request);
        clipboard.read(child, selection, &[mime_type.to_owned()], limit);
        let mime_type = mime_type.to_owned();
        Phase::Rich { child, mime_type }
    }

    /// Starts paste `request`'s text read through the frontend.
    fn read_text(
        &mut self,
        clipboard: &mut impl Clipboard,
        request: RequestId,
        selection: Selection,
        limit: usize,
    ) -> Phase {
        let child = RequestId::next();
        self.children.insert(child, request);
        let types = paste::TEXT.map(str::to_owned);
        clipboard.read(child, selection, &types, limit);
        Phase::Text { child }
    }

    /// Runs `work` for paste `request` on a thread of its own.
    fn spawn_paste(
        &mut self,
        request: RequestId,
        work: impl FnOnce(&AtomicBool) -> Found + Send + 'static,
    ) -> Result<Phase, ServiceError> {
        let job = self.next;
        self.next += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let sender = self.found.0.clone();
        let wake = Arc::clone(&self.wake);
        let thread = std::thread::Builder::new()
            .name("sighurt-paste".into())
            .spawn(move || {
                let found = work(&stop);
                if sender.send((job, found)).is_ok() {
                    wake();
                }
            })
            .map_err(|e| ServiceError::Failed(format!("cannot start the paste: {e}")))?;
        self.jobs.insert(job, request);
        Ok(Phase::Thread {
            job,
            cancel,
            thread,
        })
    }

    /// A rich read failed: the paste fails with `error`; a paste too large, or of too many
    /// files, says so.
    fn rich_failed(&self, error: ServiceError, limit: usize) -> ServiceError {
        if matches!(&error, ServiceError::Failed(m) if m == paste::TOO_MANY_FILES) {
            let message = format!("Pasting refused: {}.", paste::TOO_MANY_FILES);
            self.reporter().send(Completion::Status(message));
        }
        if error == ServiceError::TooLarge {
            let limit = match limit >> 20 {
                0 => format!("{limit} bytes"),
                mib => format!("{mib} MiB"),
            };
            self.reporter().send(Completion::Status(format!(
                "Pasting refused: what was copied is over a paste's limit of {limit}. \
                 To give a page bigger files, click its file button and type the path."
            )));
        }
        error
    }

    /// Stops work on `request`; nothing is reported for it.
    pub fn cancel(&mut self, clipboard: &mut impl Clipboard, request: RequestId) {
        if self.clipboard_reads.remove(&request) {
            clipboard.cancel(request);
        }
        if let Some(paste) = self.pastes.remove(&request) {
            self.stop(clipboard, paste.phase);
        }
    }

    /// Ends a paste's `phase`: its read is cancelled, its thread told to stop.
    fn stop(&mut self, clipboard: &mut impl Clipboard, phase: Phase) {
        match phase {
            Phase::Rich { child, .. } | Phase::Text { child } => {
                self.children.remove(&child);
                clipboard.cancel(child);
            }
            Phase::Thread {
                job,
                cancel,
                thread,
            } => {
                self.jobs.remove(&job);
                cancel.store(true, Ordering::Relaxed);
                self.stopping.push(thread);
            }
            Phase::Next(_) => {}
        }
    }

    /// What service threads reported since the last call, at most `max`.
    pub fn completions(&mut self, max: usize) -> Vec<Completion> {
        let mut done: Vec<Completion> = self.receiver.try_iter().take(max).collect();
        done.retain(|completion| match completion {
            Completion::Finished(id) => {
                if let Some(download) = self.downloads.remove(id) {
                    let _ = download.thread.join();
                }
                false
            }
            Completion::Status(_) => true,
        });
        done
    }

    /// Fails, and says so, when [`MAX_DOWNLOADS`] downloads and transfers are under way.
    fn full(&self) -> Result<(), ServiceError> {
        if self.downloads.len() + self.transfers.len() < MAX_DOWNLOADS {
            return Ok(());
        }
        let message =
            format!("A download was refused: {MAX_DOWNLOADS} downloads are running already.");
        self.reporter().send(Completion::Status(message.clone()));
        Err(ServiceError::Failed(message))
    }

    /// Starts saving `source` in `dir`: the browser has taken the download over when this
    /// returns `Ok`. With [`MAX_DOWNLOADS`] running, it fails and says so. `cookies` are the
    /// requesting engine's, for a URL.
    fn download(
        &mut self,
        source: DownloadSource,
        suggested: Option<String>,
        dir: PathBuf,
        cookies: Option<Arc<dyn CookieJar>>,
    ) -> ServiceResult {
        self.full()?;
        let fixed = suggested.is_some();
        let name = match (&source, suggested) {
            (_, Some(name)) => sanitize(&name),
            (DownloadSource::Url(url) | DownloadSource::Engine(url), None) => {
                filename_from_url(url)
            }
            (DownloadSource::Data(_), None) => "download".into(),
        };
        if let DownloadSource::Url(url) = &source {
            let scheme = url::Url::parse(url).map(|u| u.scheme().to_owned());
            if !matches!(scheme.as_deref(), Ok("http" | "https")) {
                return Err(ServiceError::Failed(format!(
                    "{name} can't be downloaded: only http and https downloads are supported"
                )));
            }
        }
        self.spawn_download(source, name, fixed, dir, cookies)
    }

    /// Saves `source` as `name` (or, unless `fixed`, a name the response gives) in `dir` on a
    /// thread of its own.
    fn spawn_download(
        &mut self,
        source: DownloadSource,
        name: String,
        fixed: bool,
        dir: PathBuf,
        cookies: Option<Arc<dyn CookieJar>>,
    ) -> ServiceResult {
        let id = self.next;
        self.next += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let announced = Arc::new(AtomicBool::new(false));
        let shown = Arc::new(Mutex::new(name));
        let report = self.reporter();
        let partial = Partial::default();
        let (stop, said, label, file) = (
            Arc::clone(&cancel),
            Arc::clone(&announced),
            Arc::clone(&shown),
            Arc::clone(&partial),
        );
        let thread = std::thread::Builder::new()
            .name("sighurt-download".into())
            .spawn(move || {
                let control = Control {
                    cancel: &stop,
                    partial: &file,
                    report: &report,
                    cookies: cookies.as_deref(),
                    name: &label,
                    fixed,
                };
                let result = save(source, &dir, &control);
                let name = label.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let last = match result {
                    Ok(path) => Some(format!("Saved {}", path.display())),
                    Err(_) if stop.load(Ordering::Relaxed) => (!said.swap(true, Ordering::Relaxed))
                        .then(|| format!("Download of {name} cancelled")),
                    Err(e) => Some(format!("Download of {name} failed: {e}")),
                };
                if let Some(last) = last {
                    report.send(Completion::Status(last));
                }
                report.send(Completion::Finished(id));
            })
            .map_err(|e| ServiceError::Failed(format!("cannot start the download: {e}")))?;
        self.downloads.insert(
            id,
            Download {
                cancel,
                announced,
                name: shown,
                partial,
                thread,
            },
        );
        Ok(ServiceReply::Done)
    }

    /// Starts a transfer of `url` by `engine`: makes `dir` and an empty file in it under a free
    /// name, and answers with its path, which the engine writes the download to. Fails, and
    /// says so, with [`MAX_DOWNLOADS`] under way. A few small file system calls on the owner
    /// thread.
    pub(crate) fn transfer(
        &mut self,
        engine: &str,
        request: RequestId,
        url: &str,
        suggested: Option<String>,
        dir: &Path,
    ) -> ServiceResult {
        self.full()?;
        let name = match suggested {
            Some(name) => sanitize(&name),
            None => filename_from_url(url),
        };
        std::fs::create_dir_all(dir)
            .map_err(|e| ServiceError::Failed(format!("cannot make {}: {e}", dir.display())))?;
        let (path, file) =
            create_unique(dir, &name).map_err(|e| ServiceError::Failed(e.to_string()))?;
        drop(file);
        self.transfers.insert(
            request,
            Transfer {
                engine: engine.to_owned(),
                path: path.clone(),
                name,
                cancelled: false,
            },
        );
        Ok(ServiceReply::Destination(path))
    }

    /// The engine `engine` reports how the transfer `download` goes: a status line, at most
    /// one every [`PROGRESS_EVERY`] for all downloads together. An unknown id, or an event of
    /// another engine than the transfer's, is ignored.
    pub fn transfer_progress(
        &self,
        engine: &str,
        download: RequestId,
        received: u64,
        total: Option<u64>,
    ) {
        let Some(transfer) = self.transfers.get(&download) else {
            return;
        };
        let report = self.reporter();
        if transfer.engine != engine || !report.progress_due() {
            return;
        }
        let (name, received) = (&transfer.name, format_bytes(received));
        report.send(Completion::Status(match total {
            Some(total) => format!("Downloading {name}: {received} of {}", format_bytes(total)),
            None => format!("Downloading {name}: {received}"),
        }));
    }

    /// The engine `engine` reports that the transfer `download` ended. The line says how; the
    /// empty file the browser made is removed if the engine left it (never one with content).
    /// An unknown id, or an event of another engine, is ignored.
    pub fn transfer_ended(
        &mut self,
        engine: &str,
        download: RequestId,
        result: Result<(), String>,
    ) {
        if self
            .transfers
            .get(&download)
            .is_none_or(|transfer| transfer.engine != engine)
        {
            return;
        }
        let transfer = self.transfers.remove(&download).expect("found above");
        let line = match result {
            Ok(()) => format!("Saved {}", transfer.path.display()),
            Err(_) if transfer.cancelled => {
                remove_if_empty(&transfer.path);
                format!("Download of {} cancelled", transfer.name)
            }
            Err(why) => {
                remove_if_empty(&transfer.path);
                format!(
                    "Download of {} failed: {}",
                    transfer.name,
                    cut(&why, MAX_REASON)
                )
            }
        };
        self.reporter().send(Completion::Status(line));
    }

    /// The transfer `download` can't go on (its engine is gone or can't stop it): ends it as
    /// failed for `why`.
    pub fn abandon_transfer(&mut self, download: RequestId, why: &str) {
        if let Some(transfer) = self.transfers.remove(&download) {
            remove_if_empty(&transfer.path);
            let line = format!(
                "Download of {} failed: {}",
                transfer.name,
                cut(why, MAX_REASON)
            );
            self.reporter().send(Completion::Status(line));
        }
    }

    /// The transfers under way, as their engine and request, for asking the engines to stop
    /// them.
    pub fn transfers(&self) -> Vec<(String, RequestId)> {
        let mut all: Vec<_> = self
            .transfers
            .iter()
            .map(|(&request, t)| (t.engine.clone(), request))
            .collect();
        all.sort_by_key(|&(_, request)| request);
        all
    }

    /// A reporter for a service thread.
    fn reporter(&self) -> Reporter {
        Reporter {
            sender: self.sender.clone(),
            wake: Arc::clone(&self.wake),
            progress: Arc::clone(&self.progress),
        }
    }

    /// Cancels every download: each stops at its next read and deletes its file. The first
    /// step of quitting (plan §20: stop creating work).
    pub fn cancel_downloads(&self) {
        for download in self.downloads.values() {
            download.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// `download.cancel`: stops every download in progress. Each own download ends at once, its
    /// file removed and "cancelled" said, though its thread may be left waiting on its server;
    /// each transfer is marked, and the engines must be asked to stop them (the returned
    /// engine and request of each; the transfer ends with the engine's `DownloadEnded`).
    /// Returns how many were stopped, the transfers among them listed.
    pub fn cancel_all(&mut self) -> (usize, Vec<(String, RequestId)>) {
        let mut count = 0;
        for download in self.downloads.values() {
            if download.cancel.swap(true, Ordering::Relaxed) {
                continue;
            }
            count += 1;
            if let Some(path) = take(&download.partial) {
                let _ = std::fs::remove_file(path);
            }
            if !download.announced.swap(true, Ordering::Relaxed) {
                let name = download.name.lock().unwrap_or_else(PoisonError::into_inner);
                self.reporter()
                    .send(Completion::Status(format!("Download of {name} cancelled")));
            }
        }
        let mut asked = Vec::new();
        for (&request, transfer) in &mut self.transfers {
            if !std::mem::replace(&mut transfer.cancelled, true) {
                count += 1;
                asked.push((transfer.engine.clone(), request));
            }
        }
        asked.sort_by_key(|&(_, request)| request);
        (count, asked)
    }

    /// Cancels every download and paste and waits a moment for them to end. The file of a
    /// download still waiting on its server after that is deleted here, so none is left behind.
    /// A paste's thread stops within a moment (its program killed and reaped); one still
    /// reading a slow file is left to end by itself.
    pub fn shutdown(mut self) {
        self.cancel_downloads();
        let mut threads = std::mem::take(&mut self.stopping);
        for (_, job) in self.pictures.drain() {
            job.cancel.store(true, Ordering::Relaxed);
            threads.push(job.thread);
        }
        for (_, paste) in self.pastes.drain() {
            if let Phase::Thread { cancel, thread, .. } = paste.phase {
                cancel.store(true, Ordering::Relaxed);
                threads.push(thread);
            }
        }
        let until = Instant::now() + CANCEL_GRACE;
        for thread in threads {
            while !thread.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
        for (_, transfer) in self.transfers.drain() {
            remove_if_empty(&transfer.path);
        }
        for (_, download) in self.downloads {
            while !download.thread.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            if download.thread.is_finished() {
                let _ = download.thread.join();
            } else if let Some(path) = take(&download.partial) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// How a service thread reports.
struct Reporter {
    sender: Sender<Completion>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// When a download last reported its progress, shared by all of them.
    progress: Arc<Mutex<Option<Instant>>>,
}

impl Reporter {
    fn send(&self, completion: Completion) {
        if self.sender.send(completion).is_ok() {
            (self.wake)();
        }
    }

    /// Whether a download may report its progress now: no download has in the last
    /// [`PROGRESS_EVERY`]. If so, it counts as having reported.
    fn progress_due(&self) -> bool {
        let mut last = self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if last.is_some_and(|last| now.saturating_duration_since(last) < PROGRESS_EVERY) {
            return false;
        }
        *last = Some(now);
        true
    }
}

/// What `result` is, for a debug line: its kind and size, never its content.
pub(crate) fn what(result: &ServiceResult) -> String {
    match result {
        Ok(ServiceReply::Paste(Pasted::Files(files))) => format!(
            "{} files, {} bytes",
            files.len(),
            files.iter().map(|f| f.data.len()).sum::<usize>()
        ),
        Ok(ServiceReply::Paste(Pasted::Text(text))) => format!("text, {} bytes", text.len()),
        Ok(ServiceReply::Clipboard(data)) => {
            format!("{}, {} bytes", data.mime_type, data.data.len())
        }
        Ok(_) => "another answer".into(),
        Err(error) => format!("error: {}", error.kind()),
    }
}

/// The program that hands a URL to the desktop's default handler: `xdg-open`, or on macOS
/// `/usr/bin/open` (unverified there: docs/rewrite/PORTING.md). Windows uses `ShellExecuteW`.
#[cfg(all(unix, not(target_vendor = "apple")))]
const OPENER: &str = "xdg-open";
#[cfg(target_vendor = "apple")]
const OPENER: &str = "/usr/bin/open";

/// The longest path `file.choose` takes, in bytes.
const MAX_CHOSEN_PATH: usize = 4096;

/// The file (or, for [`PickMode::OpenFolder`], the folder) the user's `typed` names, for the
/// page's file chooser: `~` and `~/...` are `home`, anything else must be absolute. It must
/// exist, and be a regular file (a folder for `OpenFolder`): `stat` follows links and opens
/// nothing, so a named pipe or a device is refused without blocking. The engine opens the path
/// itself; nothing is copied. `Err` says why not, for the user.
pub fn choose_path(mode: PickMode, typed: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    if typed.len() > MAX_CHOSEN_PATH {
        return Err("That path is too long.".into());
    }
    // A newline can come through a `[commands]` alias; engines join paths with one.
    if typed.chars().any(char::is_control) {
        return Err("A path can't hold control characters.".into());
    }
    let path = match typed.strip_prefix('~') {
        Some("") => home.map(Path::to_path_buf),
        Some(rest) if rest.starts_with('/') => home.map(|home| home.join(&rest[1..])),
        Some(_) => return Err(format!("{typed}: only ~ and ~/... are the home directory.")),
        None => Some(PathBuf::from(typed)),
    };
    let Some(path) = path else {
        return Err("The home directory is not known.".into());
    };
    if !path.is_absolute() {
        return Err(format!(
            "{typed} is not an absolute path (start it with / or ~/)."
        ));
    }
    // Engines take paths as text (WebKit and Ladybird through UTF-8): never one they would
    // read as another file.
    if path.to_str().is_none() {
        return Err("That path is not valid UTF-8.".into());
    }
    let meta = std::fs::metadata(&path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => format!("{typed} does not exist."),
        _ => format!("{typed}: {error}."),
    })?;
    match mode {
        PickMode::OpenFolder if !meta.is_dir() => Err(format!("{typed} is not a folder.")),
        PickMode::OpenFolder => Ok(path),
        PickMode::OpenFile | PickMode::OpenFiles if meta.is_dir() => {
            Err(format!("{typed} is a folder, not a file."))
        }
        PickMode::OpenFile | PickMode::OpenFiles if !meta.is_file() => {
            Err(format!("{typed} is not a regular file."))
        }
        PickMode::OpenFile | PickMode::OpenFiles => Ok(path),
    }
}

/// Hands `url` to the desktop's default handler ([`OPENER`]), without waiting for it.
#[cfg(unix)]
fn open_external(url: &str) -> ServiceResult {
    // A parsed URL starts with its scheme, so it can't be taken for an option.
    let url = url::Url::parse(url).map_err(|e| ServiceError::Failed(e.to_string()))?;
    let child = std::process::Command::new(OPENER)
        .arg(url.as_str())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn()
        .map_err(|e| ServiceError::Failed(format!("cannot run {OPENER}: {e}")))?;
    // Reap it when it exits, off the owner thread.
    let _ = std::thread::Builder::new()
        .name("sighurt-xdg-open".into())
        .spawn(move || {
            let mut child = child;
            let _ = child.wait();
        });
    Ok(ServiceReply::Done)
}

/// Hands `url` to the shell's default handler with `ShellExecuteW`, on a thread of its own
/// (it can block). Only `http`, `https` and `mailto` get there: for a `file:` URL or a path the
/// call would run a program. The core has refused the dangerous schemes already; this is the
/// narrower rule of the one system call that would act on any of them.
#[cfg(windows)]
fn open_external(url: &str) -> ServiceResult {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let url = url::Url::parse(url).map_err(|e| ServiceError::Failed(e.to_string()))?;
    if !matches!(url.scheme(), "http" | "https" | "mailto") {
        return Err(ServiceError::Failed(format!(
            "cannot open a {} address outside the browser",
            url.scheme()
        )));
    }
    let wide = |text: &str| -> Vec<u16> {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain([0])
            .collect()
    };
    let (verb, target) = (wide("open"), wide(url.as_str()));
    std::thread::Builder::new()
        .name("sighurt-shell-open".into())
        .spawn(move || {
            // SAFETY: both strings are NUL-terminated and live through the call; the rest is
            // null (no window, no parameters, the default directory).
            let result = unsafe {
                ShellExecuteW(
                    core::ptr::null_mut(),
                    verb.as_ptr(),
                    target.as_ptr(),
                    core::ptr::null(),
                    core::ptr::null(),
                    SW_SHOWNORMAL,
                )
            };
            // A result above 32 is success; below, an error code.
            if (result as usize) <= 32 {
                log::warn!(
                    "the shell could not open an external address (code {})",
                    result as usize
                );
            }
        })
        .map_err(|e| ServiceError::Failed(format!("cannot start the shell: {e}")))?;
    Ok(ServiceReply::Done)
}

/// No external handler on other systems.
#[cfg(not(any(unix, windows)))]
fn open_external(_url: &str) -> ServiceResult {
    Err(ServiceError::Unsupported)
}

/// The download folder: `configured`, else the desktop's, else `~/Downloads`; never the home
/// folder itself, where a file's name could make it a dot file something else reads.
fn folder(configured: Option<&Path>) -> Result<PathBuf, String> {
    configured
        .map(Path::to_owned)
        .or_else(dirs::download_dir)
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
        .ok_or_else(|| "there is no download folder: sig doesn't know the home folder".into())
}

/// What a download's thread shares with the owner while it saves.
struct Control<'a> {
    cancel: &'a AtomicBool,
    /// The file's path while it is incomplete.
    partial: &'a Mutex<Option<PathBuf>>,
    report: &'a Reporter,
    /// The engine's cookies, for a URL.
    cookies: Option<&'a dyn CookieJar>,
    /// What the status lines call the download; for a URL it is replaced by the response's name
    /// unless `fixed`.
    name: &'a Mutex<String>,
    /// The page named the file: the response does not.
    fixed: bool,
}

/// Saves `source` into a new file in `dir`, which is made if it doesn't exist, and returns its
/// path. The file's name is `control.name`, or, for a URL and unless `control.fixed`, the one
/// the final response gives ([`content_disposition_name`], else the URL's last segment). A
/// failed or cancelled download leaves no file behind.
fn save(source: DownloadSource, dir: &Path, control: &Control<'_>) -> Result<PathBuf, String> {
    let Control {
        cancel,
        partial,
        report,
        ..
    } = *control;
    let (mut body, total): (Box<dyn Read>, Option<u64>) = match source {
        DownloadSource::Data(data) => {
            let len = data.len() as u64;
            (Box::new(io::Cursor::new(data)), Some(len))
        }
        DownloadSource::Url(url) => {
            let (response, last) = fetch(&url, control)?;
            if !response.status().is_success() {
                return Err(format!("HTTP {}", response.status()));
            }
            if !control.fixed {
                let header = |name| {
                    response
                        .headers()
                        .get(name)
                        .map(|value| header_text(value.as_bytes()))
                };
                let named = header(reqwest::header::CONTENT_DISPOSITION)
                    .as_deref()
                    .and_then(content_disposition_name);
                let html = header(reqwest::header::CONTENT_TYPE)
                    .as_deref()
                    .is_some_and(is_html);
                let name = response_name(named, last.as_str(), html);
                *control.name.lock().unwrap_or_else(PoisonError::into_inner) = name;
            }
            let total = response.content_length();
            (Box::new(response), total)
        }
        DownloadSource::Engine(_) => return Err("the engine saves this one itself".into()),
    };
    let name = control
        .name
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let name = name.as_str();
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let (path, file) = create_unique(dir, name).map_err(|e| e.to_string())?;
    *partial.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.clone());
    let total = total.map(format_bytes);
    let copy = || -> io::Result<()> {
        let mut writer = BufWriter::new(file);
        let mut buf = vec![0; 64 * 1024];
        let (mut received, started) = (0, Instant::now());
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(io::Error::other("cancelled"));
            }
            let n = body.read(&mut buf)?;
            if n == 0 {
                return writer.flush();
            }
            writer.write_all(&buf[..n])?;
            received += n as u64;
            if started.elapsed() >= PROGRESS_EVERY && report.progress_due() {
                let received = format_bytes(received);
                report.send(Completion::Status(match &total {
                    Some(total) => format!("Downloading {name}: {received} of {total}"),
                    None => format!("Downloading {name}: {received}"),
                }));
            }
        }
    };
    let copied = copy();
    take(partial);
    match copied {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(e.to_string())
        }
    }
}

/// The picture at `url` as a PNG, fetched like a download but into memory: at most [`MAX_PASTE`]
/// bytes of body. `cancel` stops it between reads and hops.
fn read_picture(
    url: &str,
    cancel: &AtomicBool,
    cookies: Option<&dyn CookieJar>,
    report: &Reporter,
) -> Result<Picture, String> {
    if url
        .get(..5)
        .is_some_and(|h| h.eq_ignore_ascii_case("data:"))
    {
        let (mime, bytes) =
            sighurt_core::actions::decode_data(url).ok_or("its data: address is not valid")?;
        return picture::to_png(bytes, Some(&mime));
    }
    let name = Mutex::new(String::new());
    let partial = Mutex::new(None);
    let control = Control {
        cancel,
        partial: &partial,
        report,
        cookies,
        name: &name,
        fixed: true,
    };
    let (response, _) = fetch(url, &control)?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .map(|value| header_text(value.as_bytes()));
    if response
        .content_length()
        .is_some_and(|n| n > MAX_PASTE as u64)
    {
        return Err("too large: over 16 MiB".into());
    }
    let mut body = Vec::new();
    let mut reader = response.take(MAX_PASTE as u64 + 1);
    let mut buf = vec![0; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    if body.len() > MAX_PASTE {
        return Err("too large: over 16 MiB".into());
    }
    picture::to_png(body, content_type.as_deref())
}

/// Fetches `url` with the cookies of `control`'s jar, following redirects by hand: at most
/// [`MAX_REDIRECTS`], to http and https only, each a GET with the cookies the jar gives for
/// that hop's own URL. Returns the final response and its URL. Nothing here logs a cookie or a
/// URL.
fn fetch(
    url: &str,
    control: &Control<'_>,
) -> Result<(reqwest::blocking::Response, url::Url), String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(DOWNLOAD_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("Sighurt/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let first = url::Url::parse(url).map_err(|e| e.to_string())?;
    let mut current = first.clone();
    // Whether every hop so far has had the first URL's origin.
    let mut strict = true;
    for hop in 0..=MAX_REDIRECTS {
        if control.cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        strict &= current.origin() == first.origin();
        let mut request = client.get(current.as_str());
        let cookie = control
            .cookies
            .and_then(|jar| jar.cookie_header(current.as_str(), strict));
        if let Some(cookie) = cookie {
            match reqwest::header::HeaderValue::from_str(&cookie) {
                Ok(mut value) => {
                    value.set_sensitive(true);
                    request = request.header(reqwest::header::COOKIE, value);
                }
                Err(_) => log::warn!("a download's cookies were not a header value: sent none"),
            }
        }
        let response = request.send().map_err(|e| e.without_url().to_string())?;
        if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Ok((response, current));
        }
        if hop == MAX_REDIRECTS {
            return Err(format!("more than {MAX_REDIRECTS} redirects"));
        }
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or("redirected without saying where")?;
        current = current
            .join(location)
            .map_err(|_| "redirected to an address that is not valid".to_owned())?;
        if !matches!(current.scheme(), "http" | "https") {
            return Err("redirected to a non-web address".into());
        }
    }
    unreachable!("the last hop returns")
}

/// A response header's value as text: UTF-8 when it is that, else ISO-8859-1, which every byte
/// string is. Servers send file names raw in either, whatever RFC 6266 says.
fn header_text(value: &[u8]) -> String {
    match std::str::from_utf8(value) {
        Ok(text) => text.to_owned(),
        Err(_) => value.iter().map(|&byte| char::from(byte)).collect(),
    }
}

/// The file name a `Content-Disposition` header value gives (RFC 6266): `filename*` (RFC 5987,
/// UTF-8 or ISO-8859-1) before `filename` (a quoted string or a token), as it was sent. `None`
/// when it gives none, or an empty one. [`sanitize`] is the caller's.
fn content_disposition_name(value: &str) -> Option<String> {
    let (mut plain, mut extended) = (None, None);
    // Parameters, split at the semicolons outside quotes; the first part is the disposition.
    let (mut parts, mut part, mut quoted, mut escaped) = (Vec::new(), String::new(), false, false);
    for c in value.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ';' if !quoted => {
                parts.push(std::mem::take(&mut part));
                continue;
            }
            _ => {}
        }
        part.push(c);
    }
    parts.push(part);
    for parameter in parts.iter().skip(1) {
        let Some((key, text)) = parameter.split_once('=') else {
            continue;
        };
        let text = text.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "filename*" => extended = extended.or_else(|| extended_value(text)),
            "filename" => {
                plain = plain.or_else(|| match text.strip_prefix('"') {
                    Some(quoted) => {
                        let (mut name, mut escaped) = (String::new(), false);
                        for c in quoted.chars() {
                            match c {
                                _ if escaped => {
                                    name.push(c);
                                    escaped = false;
                                }
                                '\\' => escaped = true,
                                '"' => break,
                                _ => name.push(c),
                            }
                        }
                        Some(name)
                    }
                    None => Some(text.to_owned()),
                });
            }
            _ => {}
        }
    }
    extended.or(plain).filter(|name| !name.trim().is_empty())
}

/// An RFC 5987 value, `charset'language'percent-encoded`, in UTF-8 or ISO-8859-1.
fn extended_value(text: &str) -> Option<String> {
    let mut parts = text.splitn(3, '\'');
    let (charset, _language, encoded) = (parts.next()?, parts.next()?, parts.next()?);
    let bytes: Vec<u8> = percent_encoding::percent_decode_str(encoded).collect();
    match charset.to_ascii_lowercase().as_str() {
        "utf-8" => String::from_utf8(bytes).ok(),
        "iso-8859-1" => Some(bytes.into_iter().map(char::from).collect()),
        _ => None,
    }
}

/// Removes `path` if it is an empty regular file: what an engine's transfer left of the file
/// the browser made, never one with content.
fn remove_if_empty(path: &Path) {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == 0) {
        let _ = std::fs::remove_file(path);
    }
}

/// A file name from untrusted text: its last path component, without control or invisible
/// formatting characters (Unicode's format characters: bidi controls, zero-width ones) and
/// without dots or whitespace at either end, so it is never hidden or a dot file; or
/// `"download"`. As Firefox and Chromium clean the names they save. At most [`MAX_NAME`] bytes,
/// cut at a character and keeping a short extension, so ` (n)` still fits in a file system's
/// 255.
fn sanitize(name: &str) -> String {
    let clean = sanitize_generic(name);
    if cfg!(windows) {
        windows_safe(&clean)
    } else {
        clean
    }
}

/// What Windows adds to the rules of [`sanitize`]: the characters it forbids in a name become
/// `_`, a name does not end in a dot or a space, and a device name (`CON`, `PRN`, `AUX`, `NUL`,
/// `COM1`-`COM9`, `LPT1`-`LPT9`, in any case and with any extension) gets a `_` in front. Applied
/// to a name [`sanitize_generic`] made; the result is at most [`MAX_NAME`] bytes and stays as it
/// is if cleaned again. Compiled everywhere, used only on Windows.
fn windows_safe(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let stem = replaced.split('.').next().unwrap_or_default().trim_end();
    let upper = stem.to_ascii_uppercase();
    let device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'));
    let named = if device {
        format!("_{replaced}")
    } else {
        replaced
    };
    let kept = cut(&named, MAX_NAME).trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if kept.is_empty() {
        "download".to_string()
    } else {
        kept.to_string()
    }
}

fn sanitize_generic(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|&c| {
            !c.is_control() && !is_format(c) && !(cfg!(target_vendor = "apple") && not_for_apfs(c))
        })
        .collect();
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    match last.trim_matches(|c: char| c == '.' || c.is_whitespace()) {
        "" => "download".to_string(),
        name if name.len() <= MAX_NAME => name.to_string(),
        name => {
            let ext = match name.rfind('.') {
                Some(dot) if dot > 0 && name.len() - dot <= 16 => &name[dot..],
                _ => "",
            };
            let stem = &name[..name.len() - ext.len()];
            // The cut may land after a dot or a space: those are not left at the end of the name.
            let kept = cut(stem, MAX_NAME - ext.len());
            let kept = match ext {
                "" => kept.trim_end_matches(|c: char| c == '.' || c.is_whitespace()),
                _ => kept,
            };
            format!("{kept}{ext}")
        }
    }
}

/// The longest start of `text` of at most `max` bytes that ends at a character.
fn cut(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Whether macOS's file system may refuse `c` in a name (`EILSEQ`): Unicode noncharacters
/// (U+FDD0..U+FDEF and the last two code points of each plane), private-use characters, and
/// everything above plane 3 (planes 4 to 13 have no characters, 14 holds tags and variation
/// selectors, 15 and 16 are private use). APFS refused an unassigned U+8A15E on GitHub's
/// macos-latest (run 43826803295), and an unassigned U+D7FF too (run 43830229164), which only
/// Unicode's tables tell: `create_unique` falls back to an ASCII name for those. Dropped from
/// names on Apple systems only.
fn not_for_apfs(c: char) -> bool {
    let c = c as u32;
    matches!(c, 0xfdd0..=0xfdef | 0xe000..=0xf8ff | 0x4_0000..=0x10_ffff) || c & 0xfffe == 0xfffe
}

/// Whether `c` is a Unicode format character (general category Cf, Unicode 16).
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'
        | '\u{891}' | '\u{8e2}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
        | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
}

/// A reasonable filename from a URL: its last path segment, else its host (a page's address
/// ends in a slash or has no path), else `"download"`. The name never leads out of the download
/// folder, whatever the URL's escapes decode to.
fn filename_from_url(url: &str) -> String {
    let parsed = url::Url::parse(url).ok();
    let last_segment = parsed
        .as_ref()
        .and_then(|u| Some(u.path_segments()?.next_back()?.to_string()))
        .filter(|segment| !segment.is_empty());
    let decoded = match (last_segment, parsed.as_ref().and_then(url::Url::host_str)) {
        (Some(segment), _) => percent_encoding::percent_decode_str(&segment)
            .decode_utf8_lossy()
            .into_owned(),
        (None, Some(host)) => host.to_owned(),
        (None, None) => String::new(),
    };
    sanitize(&decoded)
}

/// Whether a `Content-Type` value is an HTML document's.
fn is_html(content_type: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or("").trim();
    essence.eq_ignore_ascii_case("text/html")
        || essence.eq_ignore_ascii_case("application/xhtml+xml")
}

/// The name for a response: the `Content-Disposition` name (`named`), else the final URL's
/// ([`filename_from_url`]), with `.html` added when the response is HTML and the name has no
/// extension (a host name's `.com` is not one).
fn response_name(named: Option<String>, last: &str, html: bool) -> String {
    let from_host = named.is_none()
        && url::Url::parse(last).is_ok_and(|u| {
            u.path_segments()
                .and_then(|mut s| s.next_back().map(str::is_empty))
                .unwrap_or(true)
        });
    let name = named.unwrap_or_else(|| filename_from_url(last));
    let has_extension = !from_host
        && std::path::Path::new(&name)
            .extension()
            .is_some_and(|e| !e.is_empty());
    if html && !has_extension {
        sanitize(&format!("{name}.html"))
    } else {
        sanitize(&name)
    }
}

/// Creates `dir/name`, or `name (1)`, `name (2)`, ... if it exists: the first free one when
/// the names in use run without gaps. Creating and checking are one step, so downloads running
/// side by side never share a file. Finding the number takes a logarithmic number of looks,
/// not one for each name in use.
fn create_unique(dir: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    match create_unique_as(dir, name) {
        // The file system refuses a character of the name (APFS: one Unicode has not
        // assigned, which only its tables tell): every character but ASCII's becomes `_`.
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::EILSEQ) => {
            let ascii: String = name
                .chars()
                .map(|c| if c.is_ascii() { c } else { '_' })
                .collect();
            create_unique_as(dir, &ascii)
        }
        found => found,
    }
}

fn create_unique_as(dir: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    let stem = Path::new(name)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    let ext = Path::new(name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let path = |i: u32| match i {
        0 => dir.join(name),
        i => dir.join(format!("{stem} ({i}){ext}")),
    };
    let taken = |i: u32| std::fs::symlink_metadata(path(i)).is_ok();
    // The highest number known to be in use.
    let mut used = None::<u32>;
    loop {
        let free = match used {
            None => 0,
            Some(used) => {
                // Doubling steps past the names in use, then halving back to the first free one.
                let (mut low, mut step) = (used, 1u32);
                while taken(low.saturating_add(step)) {
                    low = low.saturating_add(step);
                    step = step.saturating_mul(2);
                }
                let mut high = low.saturating_add(step);
                while high - low > 1 {
                    let middle = low + (high - low) / 2;
                    match taken(middle) {
                        true => low = middle,
                        false => high = middle,
                    }
                }
                high
            }
        };
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path(free))
        {
            Ok(file) => return Ok((path(free), file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && free < u32::MAX => {
                used = Some(free);
            }
            Err(e) => return Err(e),
        }
    }
}

/// Formats a byte count for display: "1.2 MB", "340 KB", etc.
fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use std::io::BufRead;
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn filename_extraction() {
        assert_eq!(
            filename_from_url("https://github.com/robots.txt"),
            "robots.txt"
        );
        assert_eq!(
            filename_from_url("https://example.com/path/to/file.zip"),
            "file.zip"
        );
        assert_eq!(filename_from_url("https://example.com/"), "example.com");
        assert_eq!(filename_from_url("https://example.com"), "example.com");
        assert_eq!(filename_from_url("data:text/plain,x"), "download");
        assert_eq!(
            filename_from_url("https://example.com/hello%20world.pdf"),
            "hello world.pdf"
        );
        // Escaped separators can't reach outside the download folder.
        assert_eq!(
            filename_from_url("https://example.com/..%2F.config%2Fautostart%2Fx.desktop"),
            "x.desktop"
        );
        assert_eq!(filename_from_url("https://example.com/a%5C..%5Cb"), "b");
        assert_eq!(filename_from_url("https://example.com/x%2F.."), "download");
        assert_eq!(sanitize("../../etc/passwd"), "passwd");
        assert_eq!(sanitize("a\nb.txt"), "ab.txt");
    }

    #[test]
    fn names_are_never_dot_files_or_hide_characters() {
        let cases = [
            (".zshenv", "zshenv"),
            ("a/../.profile", "profile"),
            ("/home/me/.ssh/authorized_keys", "authorized_keys"),
            ("..", "download"),
            (" . ", "download"),
            ("name.", "name"),
            ("  report.pdf  ", "report.pdf"),
            // A right-to-left override would show "invoice_exe.pdf" for this name.
            ("invoice_\u{202e}fdp.exe", "invoice_fdp.exe"),
            ("a\u{200b}b\u{feff}c\u{2066}d.txt", "abcd.txt"),
            ("\u{e0041}tag.txt", "tag.txt"),
            ("räksmörgås.txt", "räksmörgås.txt"),
        ];
        for (name, saved) in cases {
            assert_eq!(sanitize(name), saved, "{name:?}");
        }
        assert_eq!(filename_from_url("https://a.test/..%2F.zshenv"), "zshenv");
        assert_eq!(
            filename_from_url("https://a.test/%E2%80%AEfdp.exe"),
            "fdp.exe"
        );
    }

    #[test]
    fn names_never_collide() {
        let dir = tempfile::tempdir().unwrap();
        let (first, _) = create_unique(dir.path(), "test.txt").unwrap();
        let (second, _) = create_unique(dir.path(), "test.txt").unwrap();
        let (third, _) = create_unique(dir.path(), "test.txt").unwrap();
        assert_eq!(first, dir.path().join("test.txt"));
        assert_eq!(second, dir.path().join("test (1).txt"));
        assert_eq!(third, dir.path().join("test (2).txt"));
    }

    #[test]
    fn long_names_are_cut_to_bytes_at_a_character_keeping_the_extension() {
        let cjk = "漢".repeat(150);
        let name = sanitize(&format!("{cjk}.pdf"));
        assert!(name.len() <= MAX_NAME && name.ends_with(".pdf"), "{name}");
        assert_eq!(name, format!("{}.pdf", "漢".repeat(65)));
        assert_eq!(sanitize(&"é".repeat(150)), "é".repeat(100));
        // A long "extension" is part of the name.
        let dotted = format!("a.{}", "b".repeat(300));
        assert_eq!(sanitize(&dotted), dotted[..MAX_NAME]);
        // The numbered copies of the longest name still fit a file system's 255 bytes.
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..3 {
            let (path, _) = create_unique(dir.path(), &name).unwrap();
            assert!(path.file_name().unwrap().len() <= 255);
        }
    }

    #[test]
    fn names_skip_a_long_run_of_copies_in_few_looks() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..40 {
            create_unique(dir.path(), "a.txt").unwrap();
        }
        let (path, _) = create_unique(dir.path(), "a.txt").unwrap();
        assert_eq!(path, dir.path().join("a (40).txt"));
        // A gap the steps pass over stays a gap: any free name will do.
        std::fs::remove_file(dir.path().join("a (32).txt")).unwrap();
        let (path, _) = create_unique(dir.path(), "a.txt").unwrap();
        assert_eq!(path, dir.path().join("a (41).txt"));
        std::fs::remove_file(dir.path().join("a (1).txt")).unwrap();
        let (path, _) = create_unique(dir.path(), "a.txt").unwrap();
        assert_eq!(path, dir.path().join("a (1).txt"));
    }

    #[test]
    fn at_most_max_downloads_run_at_once() {
        // Accepts connections and never answers.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x.bin", listener.local_addr().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let mut services = Services::new(|| {});
        let mut start = || {
            services.download(
                DownloadSource::Url(url.clone()),
                None,
                dir.path().into(),
                None,
            )
        };
        for _ in 0..MAX_DOWNLOADS {
            assert!(start().is_ok());
        }
        assert!(matches!(start(), Err(ServiceError::Failed(m)) if m.contains("refused")));
        let lines: Vec<String> = services
            .completions(16)
            .into_iter()
            .filter_map(|completion| match completion {
                Completion::Status(line) => Some(line),
                Completion::Finished(_) => None,
            })
            .collect();
        assert_eq!(lines.len(), 1, "{lines:?}");
        services.shutdown();
    }

    #[test]
    fn progress_is_reported_at_most_every_250_ms_by_all_downloads_together() {
        let (sender, _receiver) = mpsc::channel();
        let shared = Arc::default();
        let reporter = || Reporter {
            sender: sender.clone(),
            wake: Arc::new(|| {}),
            progress: Arc::clone(&shared),
        };
        let (a, b) = (reporter(), reporter());
        assert!(a.progress_due());
        assert!(!b.progress_due() && !a.progress_due());
        std::thread::sleep(PROGRESS_EVERY);
        assert!(b.progress_due());
        assert!(!a.progress_due());
    }

    #[test]
    fn format_bytes_display() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1 KB");
        assert_eq!(format_bytes(1_500_000), "1.4 MB");
        assert_eq!(format_bytes(2_000_000_000), "1.9 GB");
    }

    /// Serves `responses` to one connection each, on a local port, and returns its address
    /// and the request headers it received.
    fn serve(responses: &'static [&'static str]) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (requests, received) = mpsc::channel();
        std::thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = String::new();
                let mut reader = io::BufReader::new(&stream);
                // Up to the empty line that ends the headers.
                while reader.read_line(&mut request).unwrap() > 2 {}
                let _ = requests.send(request);
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        (address, received)
    }

    /// Runs `source` to its end in `dir` and returns its last status line. `name` is the page's
    /// (fixed) name.
    fn finish(source: DownloadSource, dir: &Path, name: &str) -> String {
        finish_with(source, dir, Some(name), None)
    }

    /// [`finish`] with the name optional (unfixed: the response names the file, else the URL
    /// does) and the engine's cookies.
    fn finish_with(
        source: DownloadSource,
        dir: &Path,
        name: Option<&str>,
        cookies: Option<&dyn CookieJar>,
    ) -> String {
        let (sender, receiver) = mpsc::channel();
        let report = Reporter {
            sender,
            wake: Arc::new(|| {}),
            progress: Arc::default(),
        };
        let (partial, cancel) = (Mutex::default(), AtomicBool::new(false));
        let shown = Mutex::new(match (name, &source) {
            (Some(name), _) => name.to_owned(),
            (None, DownloadSource::Url(url)) => filename_from_url(url),
            (None, _) => "download".into(),
        });
        let control = Control {
            cancel: &cancel,
            partial: &partial,
            report: &report,
            cookies,
            name: &shown,
            fixed: name.is_some(),
        };
        let result = save(source, dir, &control);
        let name = shown.lock().unwrap().clone();
        drop(receiver);
        match result {
            Ok(path) => format!("Saved {}", path.display()),
            Err(e) => format!("Download of {name} failed: {e}"),
        }
    }

    #[test]
    fn saves_downloads_under_free_names() {
        const OK: &str = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";
        let (address, requests) = serve(&[OK, OK]);
        let dir = tempfile::tempdir().unwrap();
        let url = format!("{address}/files/hello.txt");

        let saved = dir.path().join("hello.txt");
        let last = finish(DownloadSource::Url(url.clone()), dir.path(), "hello.txt");
        assert_eq!(last, format!("Saved {}", saved.display()));
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), "hello");
        let request = requests.recv().unwrap().to_ascii_lowercase();
        assert!(request.contains("user-agent: sighurt/"), "{request}");

        let last = finish(DownloadSource::Url(url), dir.path(), "hello.txt");
        assert!(last.ends_with("hello (1).txt"), "{last}");
        let last = finish(
            DownloadSource::Data(b"data".to_vec()),
            dir.path(),
            "hello.txt",
        );
        assert!(last.ends_with("hello (2).txt"), "{last}");
    }

    #[test]
    fn the_characters_apfs_may_refuse_are_recognised() {
        for c in [
            '\u{fdd0}',
            '\u{fffe}',
            '\u{ffff}',
            '\u{1fffe}',
            '\u{10ffff}',
            '\u{e000}',
            '\u{f0000}',
        ] {
            assert!(not_for_apfs(c), "{c:?}");
        }
        for c in ['a', 'é', '😀', '\u{fffd}', '\u{10000}', '\u{fdcf}'] {
            assert!(!not_for_apfs(c), "{c:?}");
        }
    }

    #[test]
    fn windows_file_names_are_plain_names() {
        for (given, saved) in [
            ("a:b*c?.txt", "a_b_c_.txt"),
            ("say \"hi\"<1>|2", "say _hi__1__2"),
            ("con", "_con"),
            ("CON.txt", "_CON.txt"),
            ("Lpt9.tar.gz", "_Lpt9.tar.gz"),
            ("nul ", "_nul"),
            ("com0", "com0"),
            ("console.txt", "console.txt"),
            ("report.", "report"),
            ("a. . ", "a"),
        ] {
            let clean = windows_safe(&sanitize_generic(given));
            assert_eq!(clean, saved, "{given:?}");
            assert_eq!(windows_safe(&clean), clean, "idempotent: {given:?}");
        }
        let long = windows_safe(&format!("con.{}", "x".repeat(300)));
        assert!(long.len() <= MAX_NAME && long.starts_with("_con."));
    }

    #[test]
    fn failed_downloads_leave_nothing_behind() {
        const MISSING: &str =
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        // Promises more than it sends.
        const CUT: &str = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nhalf";
        let (address, _requests) = serve(&[MISSING, CUT]);
        let dir = tempfile::tempdir().unwrap();

        let last = finish(
            DownloadSource::Url(format!("{address}/a.zip")),
            dir.path(),
            "a.zip",
        );
        assert_eq!(last, "Download of a.zip failed: HTTP 404 Not Found");
        let last = finish(
            DownloadSource::Url(format!("{address}/b.zip")),
            dir.path(),
            "b.zip",
        );
        assert!(last.starts_with("Download of b.zip failed"), "{last}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn downloads_go_to_the_configured_folder_made_when_first_needed() {
        let dir = tempfile::tempdir().unwrap();
        let configured = dir.path().join("Hämtade filer").join("sig");
        assert_eq!(folder(Some(&configured)), Ok(configured.clone()));
        // Never the home folder itself.
        let desktops = dirs::download_dir().or_else(|| Some(dirs::home_dir()?.join("Downloads")));
        assert_eq!(folder(None).ok(), desktops);
        assert_ne!(folder(None).ok(), dirs::home_dir());
        assert!(!configured.exists());
        let last = finish(
            DownloadSource::Data(b"hej".to_vec()),
            &folder(Some(&configured)).unwrap(),
            "a.txt",
        );
        let saved = configured.join("a.txt");
        assert_eq!(last, format!("Saved {}", saved.display()));
        assert_eq!(std::fs::read_to_string(saved).unwrap(), "hej");
    }

    #[test]
    fn a_folder_that_cant_be_made_fails_the_download_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a file");
        std::fs::write(&file, "").unwrap();
        let last = finish(
            DownloadSource::Data(b"hej".to_vec()),
            &file.join("sub"),
            "a.txt",
        );
        assert!(
            last.starts_with(&format!(
                "Download of a.txt failed: cannot make {}",
                file.join("sub").display()
            )),
            "{last}"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(std::fs::read(&file).unwrap(), b"");
    }

    #[test]
    fn a_cancelled_download_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let (sender, _receiver) = mpsc::channel();
        let report = Reporter {
            sender,
            wake: Arc::new(|| {}),
            progress: Arc::default(),
        };
        let control = Control {
            cancel: &AtomicBool::new(true),
            partial: &Mutex::default(),
            report: &report,
            cookies: None,
            name: &Mutex::new("x.bin".into()),
            fixed: true,
        };
        let result = save(DownloadSource::Data(vec![0; 1024]), dir.path(), &control);
        assert!(result.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// Serves forever on a local port: `handler` gets each request's head and returns the
    /// whole response. The heads are sent to the returned channel.
    fn serve_with(
        handler: impl Fn(&str) -> String + Send + 'static,
    ) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (requests, received) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut head = String::new();
                let mut reader = io::BufReader::new(&stream);
                while reader.read_line(&mut head).unwrap_or(0) > 2 {}
                let response = handler(&head);
                let _ = requests.send(head);
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (address, received)
    }

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn redirect(status: &str, to: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    }

    /// A jar that gives `sid=1` for URLs under `host` and records what it was asked.
    struct Jar {
        host: String,
        asked: Mutex<Vec<(String, bool)>>,
    }

    impl Jar {
        fn new(address: &str) -> Arc<Jar> {
            Arc::new(Jar {
                host: address.to_owned(),
                asked: Mutex::default(),
            })
        }
    }

    impl CookieJar for Jar {
        fn cookie_header(&self, url: &str, strict: bool) -> Option<String> {
            self.asked.lock().unwrap().push((url.to_owned(), strict));
            url.starts_with(&self.host).then(|| "sid=1".to_owned())
        }
    }

    fn needs_cookie(head: &str, body: &str) -> String {
        let has = head.to_ascii_lowercase().contains("cookie: sid=1");
        match has {
            true => ok(body),
            false => "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_owned(),
        }
    }

    #[test]
    fn cookies_follow_a_redirect_on_the_same_origin() {
        let (address, requests) = serve_with(|head| match head.split(' ').nth(1).unwrap() {
            "/start" => redirect("302 Found", "/file"),
            _ => needs_cookie(head, "secret"),
        });
        let jar = Jar::new(&address);
        let dir = tempfile::tempdir().unwrap();
        let last = finish_with(
            DownloadSource::Url(format!("{address}/start")),
            dir.path(),
            None,
            Some(&*jar),
        );
        assert_eq!(last, format!("Saved {}", dir.path().join("file").display()));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("file")).unwrap(),
            "secret"
        );
        assert_eq!(
            *jar.asked.lock().unwrap(),
            [
                (format!("{address}/start"), true),
                (format!("{address}/file"), true)
            ]
        );
        assert!(requests.recv().unwrap().starts_with("GET /start"));
    }

    #[test]
    fn a_cookie_never_follows_a_redirect_to_another_origin() {
        let (b, b_requests) = serve_with(|_| ok("from b"));
        let target = format!("{b}/file.bin");
        let (a, _a_requests) = serve_with(move |_| redirect("307 Temporary Redirect", &target));
        let jar = Jar::new(&a);
        let dir = tempfile::tempdir().unwrap();
        let last = finish_with(
            DownloadSource::Url(format!("{a}/start")),
            dir.path(),
            None,
            Some(&*jar),
        );
        assert!(last.starts_with("Saved "), "{last}");
        let head = b_requests.recv().unwrap().to_ascii_lowercase();
        assert!(!head.contains("cookie"), "{head}");
        assert_eq!(
            jar.asked.lock().unwrap().last().unwrap(),
            &(format!("{b}/file.bin"), false)
        );
    }

    #[test]
    fn without_a_jar_a_download_that_needs_a_cookie_fails_and_leaves_nothing() {
        let (address, _requests) = serve_with(|head| needs_cookie(head, "secret"));
        let dir = tempfile::tempdir().unwrap();
        let last = finish_with(
            DownloadSource::Url(format!("{address}/file")),
            dir.path(),
            None,
            None,
        );
        assert_eq!(last, "Download of file failed: HTTP 403 Forbidden");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn redirects_are_bounded_and_stay_on_the_web() {
        let (address, _requests) = serve_with(|head| match head.split(' ').nth(1).unwrap() {
            "/ftp" => redirect("301 Moved Permanently", "ftp://example.com/x"),
            "/file" => redirect("302 Found", "file:///etc/passwd"),
            _ => redirect("302 Found", "/loop"),
        });
        let dir = tempfile::tempdir().unwrap();
        let last = |path: &str| {
            finish_with(
                DownloadSource::Url(format!("{address}{path}")),
                dir.path(),
                None,
                None,
            )
        };
        assert!(last("/ftp").ends_with("failed: redirected to a non-web address"));
        assert!(last("/file").ends_with("failed: redirected to a non-web address"));
        assert!(last("/loop").ends_with("failed: more than 10 redirects"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// Serves `handler`'s whole responses (bytes) forever on a local port.
    fn serve_bytes(
        handler: impl Fn(&str) -> Vec<u8> + Send + 'static,
    ) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (requests, received) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut head = String::new();
                let mut reader = io::BufReader::new(&stream);
                while reader.read_line(&mut head).unwrap_or(0) > 2 {}
                let response = handler(&head);
                let _ = requests.send(head);
                let _ = stream.write_all(&response);
            }
        });
        (address, received)
    }

    fn with_body(status: &str, content_type: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn picture_of(url: &str, cookies: Option<&dyn CookieJar>) -> Result<Picture, String> {
        let (sender, _receiver) = mpsc::channel();
        let report = Reporter {
            sender,
            wake: Arc::new(|| {}),
            progress: Arc::default(),
        };
        read_picture(url, &AtomicBool::new(false), cookies, &report)
    }

    fn tiny(format: image::ImageFormat) -> Vec<u8> {
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(6, 4, |x, y| {
            image::Rgb([x as u8 * 30, y as u8 * 40, 99])
        }));
        let mut out = Vec::new();
        image
            .write_to(&mut io::Cursor::new(&mut out), format)
            .unwrap();
        out
    }

    #[test]
    fn a_picture_is_fetched_with_the_cookie_through_a_redirect_and_a_png_passes_through() {
        let png = tiny(image::ImageFormat::Png);
        let body = png.clone();
        let (address, requests) = serve_bytes(move |head| match head.split(' ').nth(1).unwrap() {
            "/start" => redirect("302 Found", "/p.png").into_bytes(),
            _ if head.to_ascii_lowercase().contains("cookie: sid=1") => {
                with_body("200 OK", "image/png", &body)
            }
            _ => with_body("403 Forbidden", "text/plain", b"no"),
        });
        let jar = Jar::new(&address);
        let picture = picture_of(&format!("{address}/start"), Some(&*jar)).unwrap();
        assert_eq!(picture.png, png);
        assert_eq!((picture.width, picture.height), (6, 4));
        let head = requests.recv().unwrap().to_ascii_lowercase();
        assert!(!head.contains("referer"));
        assert_eq!(
            *jar.asked.lock().unwrap(),
            [
                (format!("{address}/start"), true),
                (format!("{address}/p.png"), true)
            ]
        );
    }

    #[test]
    fn a_jpeg_over_http_becomes_a_png() {
        let jpeg = tiny(image::ImageFormat::Jpeg);
        let (address, _requests) = serve_bytes(move |_| with_body("200 OK", "image/jpeg", &jpeg));
        let picture = picture_of(&format!("{address}/p.jpg"), None).unwrap();
        assert!(sighurt_core::permissions::is_png(&picture.png));
        assert_eq!((picture.width, picture.height), (6, 4));
    }

    #[test]
    fn a_picture_that_is_refused_too_large_or_not_a_picture_fails_with_its_reason() {
        let (address, _requests) = serve_bytes(|head| match head.split(' ').nth(1).unwrap() {
            "/403" => with_body("403 Forbidden", "text/html", b"<p>no</p>"),
            "/svg" => with_body("200 OK", "image/svg+xml", b"<svg xmlns='x'/>"),
            "/big" => with_body("200 OK", "image/png", &vec![0; MAX_PASTE + 1]),
            _ => with_body("404 Not Found", "text/plain", b""),
        });
        assert_eq!(
            picture_of(&format!("{address}/403"), None).unwrap_err(),
            "HTTP 403"
        );
        assert_eq!(
            picture_of(&format!("{address}/svg"), None).unwrap_err(),
            "not a picture sig can copy (image/svg+xml)"
        );
        assert!(picture_of(&format!("{address}/big"), None)
            .unwrap_err()
            .starts_with("too large"));
    }

    #[test]
    fn a_body_without_a_length_is_cut_at_the_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut head = String::new();
                let mut reader = io::BufReader::new(&stream);
                while reader.read_line(&mut head).unwrap_or(0) > 2 {}
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
                let chunk = vec![0u8; 1 << 20];
                for _ in 0..(MAX_PASTE >> 20) + 2 {
                    if stream.write_all(&chunk).is_err() {
                        return;
                    }
                }
            }
        });
        let error = picture_of(&format!("{address}/endless"), None).unwrap_err();
        assert!(error.starts_with("too large"), "{error}");
    }

    #[test]
    fn a_data_address_is_decoded_locally() {
        let png = tiny(image::ImageFormat::Png);
        let mut url = String::from("data:image/png;base64,");
        let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for chunk in png.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
            for i in 0..4 {
                if i <= chunk.len() {
                    url.push(table[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    url.push('=');
                }
            }
        }
        let picture = picture_of(&url, None).unwrap();
        assert_eq!(picture.png, png);
        assert!(picture_of("data:text/plain,hello", None)
            .unwrap_err()
            .contains("text/plain"));
    }

    #[test]
    fn a_header_sent_raw_is_read_as_utf8_or_latin1() {
        let name = |value: &[u8]| content_disposition_name(&header_text(value));
        let utf8 = "attachment; filename=\"räkning.txt\"".as_bytes();
        assert_eq!(name(utf8), Some("räkning.txt".into()));
        let latin1 = b"attachment; filename=\"r\xe4kning.txt\"";
        assert_eq!(name(latin1), Some("räkning.txt".into()));
        assert_eq!(header_text(b"text/html"), "text/html");
    }

    #[test]
    fn content_disposition_names() {
        let name = content_disposition_name;
        assert_eq!(
            name("attachment; filename=\"a b.txt\""),
            Some("a b.txt".into())
        );
        assert_eq!(name("attachment; filename=a.txt"), Some("a.txt".into()));
        assert_eq!(
            name("attachment;filename = \"x;y.txt\" ; size=3"),
            Some("x;y.txt".into())
        );
        assert_eq!(
            name("attachment; filename=\"a\\\"b.txt\""),
            Some("a\"b.txt".into())
        );
        assert_eq!(
            name("attachment; filename*=UTF-8''%C3%A5%20b.txt"),
            Some("å b.txt".into())
        );
        assert_eq!(
            name("attachment; filename=\"plain.txt\"; filename*=utf-8''better.txt"),
            Some("better.txt".into())
        );
        assert_eq!(
            name("attachment; filename*=iso-8859-1'en'%E5.txt"),
            Some("å.txt".into())
        );
        assert_eq!(name("attachment"), None);
        assert_eq!(name("inline"), None);
        assert_eq!(name("attachment; filename=\"\""), None);
        assert_eq!(name("attachment; filename*=UTF-8''%FF.txt"), None);
        assert_eq!(name("attachment; filename*=klingon''x"), None);
        assert_eq!(name(";;=;\"\"; filename"), None);
        assert_eq!(name(""), None);
        // Garbage in the name is the sanitiser's.
        assert_eq!(
            sanitize(&name("attachment; filename=\"../../x.sh\"").unwrap()),
            "x.sh"
        );
    }

    #[test]
    fn a_response_names_the_file_unless_the_page_did() {
        let (address, _requests) = serve_with(|head| {
            match head.split(' ').nth(1).unwrap() {
            "/named" => "HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=\"../report.pdf\"\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx".into(),
            "/bare" => "HTTP/1.1 200 OK\r\nContent-Disposition: attachment\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx".into(),
            "/final/last.zip" => ok("x"),
            _ => redirect("302 Found", "/final/last.zip"),
        }
        });
        let dir = tempfile::tempdir().unwrap();
        let get = |path: &str, name: Option<&str>| {
            finish_with(
                DownloadSource::Url(format!("{address}{path}")),
                dir.path(),
                name,
                None,
            )
        };
        assert!(get("/named", None).ends_with("report.pdf"));
        assert!(get("/named", Some("mine.pdf")).ends_with("mine.pdf"));
        assert!(get("/bare", None).ends_with("bare"));
        // The final URL's segment, not the first's.
        assert!(get("/go", None).ends_with("last.zip"));
    }

    #[test]
    fn a_page_saves_under_a_name_that_says_what_it_is() {
        let name = response_name;
        // The server's name, else the last segment, else the host; `.html` for an HTML response
        // with no extension (a host's `.com` is not one).
        assert_eq!(name(None, "https://a.test/docs/intro", true), "intro.html");
        assert_eq!(name(None, "https://a.test/page.php", true), "page.php");
        assert_eq!(name(None, "https://example.com/", true), "example.com.html");
        assert_eq!(name(None, "https://example.com", true), "example.com.html");
        assert_eq!(name(None, "https://a.test/intro", false), "intro");
        assert_eq!(name(None, "https://example.com/", false), "example.com");
        assert_eq!(name(None, "https://a.test/pic.png", true), "pic.png");
        assert_eq!(
            name(Some("a report".into()), "https://a.test/x.pdf", true),
            "a report.html"
        );
        assert_eq!(
            name(Some("r.pdf".into()), "https://a.test/x", true),
            "r.pdf"
        );
        assert_eq!(
            name(Some("../.htaccess".into()), "https://a.test/", true),
            "htaccess.html"
        );
        assert!(is_html("text/html; charset=utf-8"));
        assert!(is_html("Application/XHTML+xml"));
        assert!(!is_html("text/plain"));
        assert!(!is_html("image/png"));
    }

    #[test]
    fn a_saved_page_is_named_by_its_response() {
        let html = |body: &str| {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };
        let (address, _requests) = serve_with(move |head| match head.split(' ').nth(1).unwrap() {
            "/" | "/intro" => html("<p>hi</p>"),
            _ => ok("x"),
        });
        let dir = tempfile::tempdir().unwrap();
        let get = |path: &str| {
            finish_with(
                DownloadSource::Url(format!("{address}{path}")),
                dir.path(),
                None,
                None,
            )
        };
        assert!(get("/intro").ends_with("intro.html"));
        assert!(get("/").ends_with("127.0.0.1.html"));
        assert!(get("/plain").ends_with("plain"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("intro.html")).unwrap(),
            "<p>hi</p>"
        );
    }

    fn transfer(
        services: &mut Services,
        engine: &str,
        dir: &Path,
        url: &str,
        suggested: Option<&str>,
    ) -> (RequestId, ServiceResult) {
        let request = RequestId::next();
        let result = services.transfer(engine, request, url, suggested.map(Into::into), dir);
        (request, result)
    }

    fn lines(services: &mut Services) -> Vec<String> {
        services
            .completions(64)
            .into_iter()
            .filter_map(|c| match c {
                Completion::Status(line) => Some(line),
                Completion::Finished(_) => None,
            })
            .collect()
    }

    #[test]
    fn an_engine_transfer_gets_an_empty_file_under_a_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("made");
        let mut services = Services::new(|| {});
        let url = "https://a.test/files/x.tar.gz";
        let (_, first) = transfer(&mut services, "wpe", &folder, url, None);
        let (_, second) = transfer(&mut services, "wpe", &folder, url, None);
        let (_, named) = transfer(&mut services, "wpe", &folder, url, Some("../b.txt"));
        let Ok(ServiceReply::Destination(first)) = first else {
            panic!("{first:?}")
        };
        let Ok(ServiceReply::Destination(second)) = second else {
            panic!("{second:?}")
        };
        let Ok(ServiceReply::Destination(named)) = named else {
            panic!("{named:?}")
        };
        assert_eq!(first, folder.join("x.tar.gz"));
        assert_eq!(second, folder.join("x.tar (1).gz"));
        assert_eq!(named, folder.join("b.txt"));
        for path in [&first, &second, &named] {
            assert_eq!(std::fs::metadata(path).unwrap().len(), 0);
        }
        services.shutdown();
        // Quitting removes what no engine filled.
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[test]
    fn an_engine_transfer_reports_and_ends() {
        let dir = tempfile::tempdir().unwrap();
        let mut services = Services::new(|| {});
        let (ok, result) = transfer(
            &mut services,
            "wpe",
            dir.path(),
            "https://a.test/a.bin",
            None,
        );
        let Ok(ServiceReply::Destination(saved)) = result else {
            panic!()
        };
        std::fs::write(&saved, "done").unwrap();
        services.transfer_progress("wpe", ok, 2048, Some(4096));
        assert_eq!(lines(&mut services), ["Downloading a.bin: 2 KB of 4 KB"]);
        // Another engine's event, and a stale id, are ignored.
        services.transfer_ended("servo", ok, Err("x".into()));
        services.transfer_ended("wpe", RequestId::next(), Ok(()));
        assert!(lines(&mut services).is_empty());
        services.transfer_ended("wpe", ok, Ok(()));
        assert_eq!(lines(&mut services), [format!("Saved {}", saved.display())]);
        assert!(saved.exists());
        services.transfer_progress("wpe", ok, 1, None);
        services.transfer_ended("wpe", ok, Err("again".into()));
        assert!(lines(&mut services).is_empty());

        // A failure removes the empty file, and never one with content.
        let (bad, result) = transfer(
            &mut services,
            "wpe",
            dir.path(),
            "https://a.test/b.bin",
            None,
        );
        let Ok(ServiceReply::Destination(empty)) = result else {
            panic!()
        };
        services.transfer_ended("wpe", bad, Err("é".repeat(300)));
        let said = lines(&mut services);
        assert!(
            said[0].starts_with("Download of b.bin failed: é"),
            "{said:?}"
        );
        assert!(said[0].len() < 260);
        assert!(!empty.exists());
        let (kept, result) = transfer(
            &mut services,
            "wpe",
            dir.path(),
            "https://a.test/c.bin",
            None,
        );
        let Ok(ServiceReply::Destination(full)) = result else {
            panic!()
        };
        std::fs::write(&full, "partial").unwrap();
        services.transfer_ended("wpe", kept, Err("network down".into()));
        assert_eq!(
            lines(&mut services),
            ["Download of c.bin failed: network down"]
        );
        assert!(full.exists());
        services.shutdown();
    }

    #[test]
    fn transfers_count_against_the_most_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let mut services = Services::new(|| {});
        for i in 0..MAX_DOWNLOADS {
            let (_, result) = transfer(
                &mut services,
                "wpe",
                dir.path(),
                &format!("https://a.test/{i}"),
                None,
            );
            assert!(result.is_ok());
        }
        let (_, result) = transfer(
            &mut services,
            "wpe",
            dir.path(),
            "https://a.test/more",
            None,
        );
        assert!(matches!(result, Err(ServiceError::Failed(m)) if m.contains("refused")));
        let own = services.download(DownloadSource::Data(vec![1]), None, dir.path().into(), None);
        assert!(own.is_err());
        services.shutdown();
    }

    #[test]
    fn cancelling_stops_every_download_and_removes_what_it_wrote() {
        // Sends half of the body, then nothing, with the connection open.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/stalled.bin", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = io::BufReader::new(&stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let head = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhalf";
            stream.write_all(head.as_bytes()).unwrap();
            std::thread::sleep(Duration::from_secs(30));
        });
        let dir = tempfile::tempdir().unwrap();
        let mut services = Services::new(|| {});
        assert_eq!(services.cancel_all(), (0, Vec::new()));
        let started = services.spawn_download(
            DownloadSource::Url(url),
            "stalled.bin".into(),
            true,
            dir.path().into(),
            None,
        );
        assert!(started.is_ok());
        let (moving, result) = transfer(
            &mut services,
            "wpe",
            dir.path(),
            "https://a.test/m.bin",
            None,
        );
        assert!(result.is_ok());
        let file = dir.path().join("stalled.bin");
        let until = Instant::now() + Duration::from_secs(5);
        while !file.exists() {
            assert!(
                Instant::now() < until,
                "the download never created its file"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let (count, asked) = services.cancel_all();
        assert_eq!(
            (count, asked.clone()),
            (2, vec![("wpe".to_owned(), moving)])
        );
        assert!(!file.exists());
        assert_eq!(lines(&mut services), ["Download of stalled.bin cancelled"]);
        // Asked once, and the engine's answer says it was cancelled.
        assert_eq!(services.cancel_all().0, 0);
        services.transfer_ended("wpe", moving, Err("Cancelled by the user".into()));
        assert_eq!(lines(&mut services), ["Download of m.bin cancelled"]);
        assert!(!dir.path().join("m.bin").exists());
        services.shutdown();
    }

    #[test]
    fn a_transfer_its_engine_cant_stop_ends_as_failed() {
        let dir = tempfile::tempdir().unwrap();
        let mut services = Services::new(|| {});
        let (moving, result) = transfer(
            &mut services,
            "wpe",
            dir.path(),
            "https://a.test/m.bin",
            None,
        );
        assert!(result.is_ok());
        let (_, asked) = services.cancel_all();
        assert_eq!(asked.len(), 1);
        services.abandon_transfer(moving, "its engine is gone");
        assert_eq!(
            lines(&mut services),
            ["Download of m.bin failed: its engine is gone"]
        );
        assert!(!dir.path().join("m.bin").exists());
        assert!(services.transfers().is_empty());
        services.shutdown();
    }

    #[test]
    fn quitting_deletes_a_download_its_server_keeps_waiting() {
        // Sends half of the body, then nothing, with the connection open.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/stalled.bin", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = io::BufReader::new(&stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            let head = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhalf";
            stream.write_all(head.as_bytes()).unwrap();
            std::thread::sleep(Duration::from_secs(30));
        });
        let dir = tempfile::tempdir().unwrap();
        let mut services = Services::new(|| {});
        let started = services.spawn_download(
            DownloadSource::Url(url),
            "stalled.bin".into(),
            true,
            dir.path().into(),
            None,
        );
        assert!(started.is_ok());
        let file = dir.path().join("stalled.bin");
        let until = Instant::now() + Duration::from_secs(5);
        while !file.exists() {
            assert!(
                Instant::now() < until,
                "the download never created its file"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let quitting = Instant::now();
        services.shutdown();
        assert!(quitting.elapsed() < CANCEL_GRACE + Duration::from_millis(200));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod paste_tests {
    use std::path::Path;

    use sighurt_api::services::PastedFile;

    use super::*;

    /// A frontend's clipboard that records what it is asked.
    #[derive(Default)]
    struct Fake {
        offered: Option<Vec<String>>,
        reads: Vec<(RequestId, Selection, Vec<String>, usize)>,
        cancelled: Vec<RequestId>,
        written: Vec<(Selection, Vec<ClipboardData>)>,
    }

    impl Clipboard for Fake {
        fn read(
            &mut self,
            request: RequestId,
            selection: Selection,
            types: &[String],
            limit: usize,
        ) {
            self.reads.push((request, selection, types.to_vec(), limit));
        }
        fn write(
            &mut self,
            selection: Selection,
            items: Vec<ClipboardData>,
        ) -> Result<(), ServiceError> {
            self.written.push((selection, items));
            Ok(())
        }
        fn cancel(&mut self, request: RequestId) {
            self.cancelled.push(request);
        }
        fn offered(&mut self, _: Selection) -> Option<Vec<String>> {
            self.offered.clone()
        }
    }

    fn window(types: &[&str]) -> Fake {
        Fake {
            offered: Some(types.iter().map(|t| t.to_string()).collect()),
            ..Fake::default()
        }
    }

    fn services(program: Option<PathBuf>) -> Services {
        let mut services = Services::new(|| {});
        services.program = Box::new(move || program.clone());
        services
    }

    fn paste(files: bool) -> Service {
        Service::Paste {
            selection: Selection::Clipboard,
            limit: 100,
            files,
        }
    }

    fn data(mime_type: &str, data: &[u8]) -> Result<ClipboardData, ServiceError> {
        Ok(ClipboardData {
            mime_type: mime_type.into(),
            data: data.to_vec(),
        })
    }

    fn text_types() -> Vec<String> {
        paste::TEXT.map(str::to_owned).to_vec()
    }

    fn files(result: Option<ServiceResult>) -> Vec<PastedFile> {
        match result {
            Some(Ok(ServiceReply::Paste(Pasted::Files(files)))) => files,
            other => panic!("{other:?}"),
        }
    }

    /// Runs `paste_steps` until something is answered, for at most 5 s.
    fn steps(services: &mut Services, clipboard: &mut Fake) -> Vec<(RequestId, ServiceResult)> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let done = services.paste_steps(clipboard);
            if !done.is_empty() || Instant::now() > until {
                return done;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A fake `wl-paste` that runs `body`. It is run here once, with `--ready`, until the
    /// kernel lets it be run: a test on another thread that forks while this file is being
    /// written keeps it open for writing in its child until that child's exec, and running the
    /// file meanwhile fails ("Text file busy"; as `paste_tests`' `fake_program`).
    fn program(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("wl-paste");
        let script = format!("#!/bin/sh\n[ \"$1\" = --ready ] && exit 0\n{body}\n");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        for _ in 0..200 {
            match std::process::Command::new(&path).arg("--ready").status() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => break,
            }
        }
        path
    }

    fn picture_write(text: bool) -> Service {
        let mut items = vec![ClipboardData {
            mime_type: "image/png".into(),
            data: b"\x89PNG fake".to_vec(),
        }];
        if text {
            items.push(ClipboardData {
                mime_type: "text/plain".into(),
                data: b"alt".to_vec(),
            });
        }
        Service::ClipboardWrite {
            selection: Selection::Clipboard,
            items,
        }
    }

    #[test]
    fn a_window_offers_the_picture_beside_the_text() {
        let mut services = services(None);
        services.copy_program = Box::new(|| panic!("a window needs no program"));
        let mut clipboard = window(&[]);
        let result = services.perform(&mut clipboard, RequestId::next(), picture_write(true), None);
        assert_eq!(result, Some(Ok(ServiceReply::Done)));
        let [(Selection::Clipboard, items)] = &clipboard.written[..] else {
            panic!("{:?}", clipboard.written)
        };
        let types: Vec<_> = items.iter().map(|i| i.mime_type.as_str()).collect();
        assert_eq!(types, ["image/png", "text/plain"]);
    }

    #[test]
    fn a_terminal_gives_the_picture_to_wl_copy_alone() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let args = dir.path().join("args");
        let body = format!(
            "echo \"$@\" > {args}\ncat > {out}",
            args = args.display(),
            out = out.display()
        );
        let copy = program(dir.path(), &body);
        let mut services = services(None);
        services.copy_program = Box::new(move || Some(copy.clone()));
        let mut clipboard = Fake::default();
        let result = services.perform(&mut clipboard, RequestId::next(), picture_write(true), None);
        assert_eq!(result, Some(Ok(ServiceReply::Done)));
        // The picture alone: the text is not written over it.
        assert!(clipboard.written.is_empty(), "{:?}", clipboard.written);
        let until = Instant::now() + Duration::from_secs(5);
        while std::fs::read(&out).map_or(true, |data| data.is_empty()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read(&out).unwrap(), b"\x89PNG fake");
        assert_eq!(
            std::fs::read_to_string(&args).unwrap().trim(),
            "--type image/png"
        );
    }

    /// A server that accepts and never answers.
    fn serve_hold() -> (String, std::sync::mpsc::Sender<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (release, held) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let mut open = Vec::new();
            while let Ok((stream, _)) = listener.accept() {
                open.push(stream);
                if held.try_recv().is_ok() {
                    return;
                }
            }
        });
        (address, release)
    }

    fn a_picture() -> Picture {
        Picture {
            png: b"\x89PNG fake".to_vec(),
            width: 7,
            height: 5,
        }
    }

    #[test]
    fn a_copied_picture_is_one_png_item_in_a_window() {
        let mut services = services(None);
        services.copy_program = Box::new(|| panic!("a window needs no program"));
        let mut clipboard = window(&[]);
        let outcome = services.write_picture(&mut clipboard, RequestId::next(), a_picture());
        assert!(matches!(
            outcome,
            Some(PictureEvent::Copied {
                width: 7,
                height: 5
            })
        ));
        let [(Selection::Clipboard, items)] = &clipboard.written[..] else {
            panic!("{:?}", clipboard.written)
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].mime_type, "image/png");
        assert_eq!(items[0].data, b"\x89PNG fake");
    }

    #[test]
    fn a_terminal_copies_the_picture_through_wl_copy_and_reports_once() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let copy = program(dir.path(), &format!("cat > {}", out.display()));
        let mut services = services(None);
        services.copy_program = Box::new(move || Some(copy.clone()));
        let mut clipboard = Fake::default();
        let request = RequestId::next();
        assert!(services
            .write_picture(&mut clipboard, request, a_picture())
            .is_none());
        let until = Instant::now() + Duration::from_secs(5);
        let done = loop {
            let done = services.pictures_done(8);
            if !done.is_empty() || Instant::now() >= until {
                break done;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let [(
            got,
            PictureEvent::Copied {
                width: 7,
                height: 5,
            },
        )] = &done[..]
        else {
            panic!("{done:?}")
        };
        assert_eq!(*got, request);
        assert!(clipboard.written.is_empty());
        assert_eq!(std::fs::read(&out).unwrap(), b"\x89PNG fake");
    }

    #[test]
    fn a_terminal_without_wl_copy_says_pictures_have_no_clipboard() {
        let mut services = services(None);
        services.copy_program = Box::new(|| None);
        let mut clipboard = Fake::default();
        let outcome = services.write_picture(&mut clipboard, RequestId::next(), a_picture());
        let Some(PictureEvent::Failed(why)) = outcome else {
            panic!("{outcome:?}")
        };
        assert!(why.contains("no clipboard for pictures"), "{why}");
        assert!(clipboard.written.is_empty());
    }

    #[test]
    fn at_most_two_picture_copies_run() {
        let (address, _requests) = serve_hold();
        let mut services = services(None);
        for _ in 0..MAX_PICTURES {
            services
                .copy_picture(RequestId::next(), format!("{address}/slow"), None)
                .unwrap();
        }
        let refused = services.copy_picture(RequestId::next(), format!("{address}/slow"), None);
        assert!(refused.is_err());
        services.shutdown();
    }

    #[test]
    fn a_terminal_without_wl_copy_keeps_the_text_and_says_so() {
        let mut services = services(None);
        services.copy_program = Box::new(|| None);
        let mut clipboard = Fake::default();
        let result = services.perform(&mut clipboard, RequestId::next(), picture_write(true), None);
        assert_eq!(result, Some(Ok(ServiceReply::Done)));
        let [(_, items)] = &clipboard.written[..] else {
            panic!("{:?}", clipboard.written)
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].mime_type, "text/plain");
        let Ok(Completion::Status(line)) = services.receiver.try_recv() else {
            panic!("no notice")
        };
        assert!(line.contains("picture could not be copied"), "{line}");
        // A picture alone has nothing else to keep.
        let result = services.perform(
            &mut clipboard,
            RequestId::next(),
            picture_write(false),
            None,
        );
        assert_eq!(result, Some(Err(ServiceError::Unsupported)));
    }

    #[test]
    fn a_failing_wl_copy_is_a_line_for_the_status_strip() {
        let dir = tempfile::tempdir().unwrap();
        let copy = program(dir.path(), "cat > /dev/null\nexit 3");
        let mut services = services(None);
        services.copy_program = Box::new(move || Some(copy.clone()));
        let mut clipboard = Fake::default();
        services.perform(
            &mut clipboard,
            RequestId::next(),
            picture_write(false),
            None,
        );
        let line = services
            .receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("a notice");
        assert!(matches!(line, Completion::Status(l) if l.contains("wl-copy failed")));
    }

    #[test]
    fn a_picture_on_offer_is_read_once_and_is_the_paste() {
        let mut services = services(None);
        let mut clipboard = window(&["text/plain", "image/jpeg", "image/png"]);
        let request = RequestId::next();
        assert!(services
            .perform(&mut clipboard, request, paste(true), None)
            .is_none());
        let [(child, Selection::Clipboard, types, 100)] = &clipboard.reads[..] else {
            panic!("{:?}", clipboard.reads)
        };
        assert_eq!(types, &["image/png"]);
        let (answers, got) = services
            .clipboard_read(*child, data("image/png", b"png"))
            .unwrap();
        // The paste's request is answered, not its read.
        assert_eq!(answers, request);
        let got = files(Some(got));
        assert_eq!(
            (got[0].name.as_str(), &got[0].data[..]),
            ("image.png", &b"png"[..])
        );
        assert!(services.pastes.is_empty() && services.children.is_empty());
    }

    #[test]
    fn without_files_or_a_rich_type_the_paste_is_text() {
        for (offered, files) in [
            (&["image/png"][..], false),
            (&["text/plain", "UTF8_STRING"], true),
        ] {
            let mut services = services(None);
            let mut clipboard = window(offered);
            let request = RequestId::next();
            assert!(services
                .perform(&mut clipboard, request, paste(files), None)
                .is_none());
            let [(child, _, types, _)] = &clipboard.reads[..] else {
                panic!("{:?}", clipboard.reads)
            };
            assert_eq!(types, &text_types());
            let got = services.answer_read(*child, data("text/plain", "hej".as_bytes()));
            assert_eq!(
                got,
                Some(Ok(ServiceReply::Paste(Pasted::Text("hej".into()))))
            );
        }
        // Text that is not UTF-8 is not pasted.
        let mut services = services(None);
        let mut clipboard = window(&[]);
        services.perform(&mut clipboard, RequestId::next(), paste(true), None);
        let child = clipboard.reads[0].0;
        let got = services.answer_read(child, data("text/plain", b"\xff"));
        assert!(matches!(got, Some(Err(ServiceError::Failed(_)))), "{got:?}");
    }

    #[test]
    fn a_terminal_without_the_program_reads_text() {
        let mut services = services(None);
        let mut clipboard = Fake::default();
        services.perform(&mut clipboard, RequestId::next(), paste(true), None);
        assert_eq!(clipboard.reads.len(), 1);
        assert_eq!(clipboard.reads[0].2, text_types());
    }

    #[test]
    fn a_terminal_asks_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let png = r#"case "$*" in *--list-types*) echo image/png ;; *) printf PNG ;; esac"#;
        let mut services = services(Some(program(dir.path(), png)));
        let mut clipboard = Fake::default();
        let request = RequestId::next();
        services.perform(&mut clipboard, request, paste(true), None);
        assert!(clipboard.reads.is_empty());
        let done = steps(&mut services, &mut clipboard);
        let [(id, result)] = &done[..] else {
            panic!("{done:?}")
        };
        assert_eq!(*id, request);
        assert_eq!(files(Some(result.clone()))[0].data, b"PNG");
        // Nothing rich listed: the frontend reads the text.
        let mut services = self::services(Some(program(dir.path(), "echo text/plain")));
        services.perform(&mut clipboard, request, paste(true), None);
        let until = Instant::now() + Duration::from_secs(5);
        while clipboard.reads.is_empty() && Instant::now() < until {
            assert!(services.paste_steps(&mut clipboard).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(clipboard.reads[0].2, text_types());
    }

    #[test]
    fn copied_files_are_read_off_the_loop() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.png"), b"one").unwrap();
        std::fs::write(dir.path().join("b c.pdf"), b"two").unwrap();
        let list = format!(
            "file://{0}/a.png\r\nfile://{0}/b%20c.pdf\r\n",
            dir.path().display()
        );
        let mut services = services(None);
        let mut clipboard = window(&["image/png", "text/uri-list"]);
        let request = RequestId::next();
        services.perform(&mut clipboard, request, paste(true), None);
        let child = clipboard.reads[0].0;
        assert_eq!(clipboard.reads[0].2, ["text/uri-list"]);
        assert_eq!(
            services.answer_read(child, data("text/uri-list", list.as_bytes())),
            None
        );
        let done = steps(&mut services, &mut clipboard);
        let got = files(Some(done[0].1.clone()));
        let got: Vec<_> = got
            .iter()
            .map(|f| (f.name.as_str(), f.mime_type.as_str()))
            .collect();
        assert_eq!(
            got,
            [("a.png", "image/png"), ("b c.pdf", "application/pdf")]
        );
        // A list that is not of local files is not files: the text is read, in the next pass.
        let mut clipboard = window(&["text/uri-list"]);
        services.perform(&mut clipboard, request, paste(true), None);
        let child = clipboard.reads[0].0;
        let web = data("text/uri-list", b"https://a.test/x.png");
        assert_eq!(services.answer_read(child, web), None);
        assert_eq!(clipboard.reads.len(), 1);
        assert!(services.paste_steps(&mut clipboard).is_empty());
        assert_eq!(clipboard.reads[1].2, text_types());
        // ... unless a picture is on offer too: that is read next.
        let mut clipboard = window(&["image/png", "text/uri-list", "text/plain"]);
        services.perform(&mut clipboard, request, paste(true), None);
        assert_eq!(clipboard.reads[0].2, ["text/uri-list"]);
        let child = clipboard.reads[0].0;
        let web = data("text/uri-list", b"https://a.test/x.png");
        assert_eq!(services.answer_read(child, web), None);
        assert!(services.paste_steps(&mut clipboard).is_empty());
        assert_eq!(clipboard.reads[1].2, ["image/png"]);
        let child = clipboard.reads[1].0;
        let got = files(services.answer_read(child, data("image/png", b"png")));
        assert_eq!(got[0].name, "image.png");
        // More files than a paste carries fail it, and the user is told why.
        let mut clipboard = window(&["text/uri-list", "image/png"]);
        services.perform(&mut clipboard, request, paste(true), None);
        let child = clipboard.reads[0].0;
        let many = "file:///f\r\n".repeat(17);
        let got = services.answer_read(child, data("text/uri-list", many.as_bytes()));
        assert_eq!(
            got,
            Some(Err(ServiceError::Failed(paste::TOO_MANY_FILES.into())))
        );
        assert_eq!(clipboard.reads.len(), 1);
        let told: Vec<String> = services
            .completions(8)
            .into_iter()
            .filter_map(|c| match c {
                Completion::Status(line) => Some(line),
                Completion::Finished(_) => None,
            })
            .collect();
        assert!(
            told.len() == 1 && told[0].contains("at most 16"),
            "{told:?}"
        );
    }

    #[test]
    fn cancelling_or_quitting_while_files_are_read_drops_them() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.png"), vec![1; 1 << 20]).unwrap();
        let list = format!("file://{}/a.png\r\n", dir.path().display());
        for quit in [false, true] {
            let mut services = services(None);
            let mut clipboard = window(&["text/uri-list"]);
            let request = RequestId::next();
            services.perform(&mut clipboard, request, paste(true), None);
            let child = clipboard.reads[0].0;
            let read = services.answer_read(child, data("text/uri-list", list.as_bytes()));
            assert_eq!(read, None);
            assert_eq!(services.jobs.len(), 1);
            if quit {
                let quitting = Instant::now();
                services.shutdown();
                assert!(quitting.elapsed() < CANCEL_GRACE);
                continue;
            }
            services.cancel(&mut clipboard, request);
            assert!(services.pastes.is_empty() && services.jobs.is_empty());
            // Whatever the thread found is dropped, and the thread ends.
            let until = Instant::now() + Duration::from_secs(5);
            while !services.stopping.is_empty() {
                assert!(Instant::now() < until);
                assert!(services.paste_steps(&mut clipboard).is_empty());
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(services.paste_steps(&mut clipboard).is_empty());
        }
    }

    #[test]
    fn a_rich_read_that_fails_fails_the_paste() {
        let mut services = services(None);
        let mut clipboard = window(&["image/png", "text/plain"]);
        services.perform(&mut clipboard, RequestId::next(), paste(true), None);
        let child = clipboard.reads[0].0;
        let got = services.answer_read(child, Err(ServiceError::TooLarge));
        assert_eq!(got, Some(Err(ServiceError::TooLarge)));
        // No text read after it; the user is told what to do.
        assert_eq!(clipboard.reads.len(), 1);
        let told: Vec<String> = services
            .completions(8)
            .into_iter()
            .filter_map(|c| match c {
                Completion::Status(line) => Some(line),
                Completion::Finished(_) => None,
            })
            .collect();
        assert!(
            told.len() == 1 && told[0].contains("100 bytes") && told[0].contains("file button"),
            "{told:?}"
        );
        let failed = Err(ServiceError::Failed(
            "the clipboard's owner did not answer in time".into(),
        ));
        services.perform(&mut clipboard, RequestId::next(), paste(true), None);
        let child = clipboard.reads[1].0;
        assert_eq!(
            services.answer_read(child, failed.clone()),
            Some(failed.map(|_| unreachable!()))
        );
        assert_eq!(clipboard.reads.len(), 2);
    }

    #[test]
    fn cancelling_ends_every_phase() {
        let dir = tempfile::tempdir().unwrap();
        // The frontend's rich read, then its text read.
        let mut services = services(None);
        let mut clipboard = window(&["image/png"]);
        for files in [true, false] {
            let request = RequestId::next();
            services.perform(&mut clipboard, request, paste(files), None);
            let child = clipboard.reads.last().unwrap().0;
            services.cancel(&mut clipboard, request);
            assert_eq!(clipboard.cancelled.last(), Some(&child));
            // A late answer is dropped.
            assert_eq!(services.answer_read(child, data("image/png", b"x")), None);
        }
        // Waiting for the next pass.
        let mut clipboard = window(&["text/uri-list"]);
        let request = RequestId::next();
        services.perform(&mut clipboard, request, paste(true), None);
        let child = clipboard.reads[0].0;
        services.answer_read(child, data("text/uri-list", b"https://a.test/"));
        services.cancel(&mut clipboard, request);
        assert!(services.paste_steps(&mut clipboard).is_empty());
        assert_eq!(clipboard.reads.len(), 1);
        // A thread: its program is stopped, its result dropped.
        let mut services = self::services(Some(program(dir.path(), "exec sleep 30")));
        let mut clipboard = Fake::default();
        let request = RequestId::next();
        services.perform(&mut clipboard, request, paste(true), None);
        services.cancel(&mut clipboard, request);
        let until = Instant::now() + Duration::from_secs(1);
        while !services.stopping.is_empty() {
            assert!(Instant::now() < until, "the paste's thread did not stop");
            assert!(services.paste_steps(&mut clipboard).is_empty());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(services.pastes.is_empty() && services.jobs.is_empty());
        assert!(clipboard.reads.is_empty());
    }

    #[test]
    fn at_most_two_pastes_run_and_shutdown_stops_them() {
        let dir = tempfile::tempdir().unwrap();
        let pids = dir.path().join("pids");
        let body = format!("echo $$ >> '{}'; exec sleep 30", pids.display());
        let mut services = services(Some(program(dir.path(), &body)));
        let mut clipboard = Fake::default();
        for _ in 0..MAX_PASTES {
            assert!(services
                .perform(&mut clipboard, RequestId::next(), paste(true), None)
                .is_none());
        }
        let third = services.perform(&mut clipboard, RequestId::next(), paste(true), None);
        assert!(
            matches!(third, Some(Err(ServiceError::Failed(_)))),
            "{third:?}"
        );
        // Both programs run.
        let until = Instant::now() + Duration::from_secs(5);
        let running = || std::fs::read_to_string(&pids).unwrap_or_default();
        while running().lines().count() < MAX_PASTES {
            assert!(Instant::now() < until, "the programs did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        let quitting = Instant::now();
        services.shutdown();
        assert!(
            quitting.elapsed() < CANCEL_GRACE,
            "{:?}",
            quitting.elapsed()
        );
        // Killed and reaped: no process is left, not even a zombie.
        for pid in running().lines() {
            assert!(
                !Path::new(&format!("/proc/{pid}")).exists(),
                "{pid} is left"
            );
        }
    }

    #[test]
    fn a_chosen_path_is_a_file_or_folder_that_exists_by_the_mode() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let file = home.join("a%2fb.txt");
        std::fs::write(&file, b"x").unwrap();
        std::fs::create_dir(home.join("sub dir")).unwrap();
        let file_mode = |typed: &str| choose_path(PickMode::OpenFile, typed, Some(home));
        // `~` and `~/...` are the home directory; the name is kept as typed, `%` and all.
        assert_eq!(file_mode("~/a%2fb.txt"), Ok(file.clone()));
        assert_eq!(file_mode(file.to_str().unwrap()), Ok(file.clone()));
        assert_eq!(
            choose_path(PickMode::OpenFiles, "~/a%2fb.txt", Some(home)),
            Ok(file)
        );
        // Anything else but an absolute path is refused, whatever exists there.
        assert!(file_mode("a%2fb.txt").unwrap_err().contains("absolute"));
        assert!(file_mode("./a%2fb.txt").unwrap_err().contains("absolute"));
        assert!(file_mode("~root/x").unwrap_err().contains("home"));
        assert!(choose_path(PickMode::OpenFile, "~/x", None)
            .unwrap_err()
            .contains("home directory"));
        // Missing, a folder for a file, a file for the folder mode.
        assert!(file_mode("~/missing")
            .unwrap_err()
            .contains("does not exist"));
        assert!(file_mode("~/sub dir").unwrap_err().contains("is a folder"));
        assert!(file_mode("~").unwrap_err().contains("is a folder"));
        let folder = |typed: &str| choose_path(PickMode::OpenFolder, typed, Some(home));
        assert_eq!(folder("~/sub dir"), Ok(home.join("sub dir")));
        assert_eq!(folder("~"), Ok(home.to_path_buf()));
        assert!(folder("~/a%2fb.txt").unwrap_err().contains("not a folder"));
        assert!(folder("~/missing").unwrap_err().contains("does not exist"));
        // Silly input is refused, not passed on.
        assert!(file_mode(&"a".repeat(5000)).is_err());
        assert!(file_mode("/tmp/a\0b").is_err());
        assert!(file_mode("/tmp/a\nb").unwrap_err().contains("control"));
        assert!(file_mode("/tmp/a\tb").unwrap_err().contains("control"));
    }

    #[cfg(unix)]
    #[test]
    fn a_home_that_is_not_utf8_gives_no_path() {
        use std::os::unix::ffi::OsStrExt;
        let home = Path::new(std::ffi::OsStr::from_bytes(b"/home/\xffu"));
        let error = choose_path(PickMode::OpenFile, "~/x", Some(home)).unwrap_err();
        assert!(error.contains("UTF-8"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn a_chosen_pipe_is_refused_without_opening_it() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if made.is_ok_and(|status| status.success()) {
            let typed = fifo.to_str().unwrap();
            let error = choose_path(PickMode::OpenFile, typed, None).unwrap_err();
            assert!(error.contains("not a regular file"), "{error}");
        }
    }
}

#[cfg(test)]
#[path = "services_fuzz.rs"]
mod fuzz_tests;
