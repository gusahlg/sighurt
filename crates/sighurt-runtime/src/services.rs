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
    ClipboardData, DownloadSource, Pasted, PickMode, Selection, Service, ServiceError,
    ServiceReply, ServiceResult, MAX_PASTE,
};

use crate::paste;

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
/// How long a download may take, all of it.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// How long quitting waits for cancelled downloads to delete their files.
const CANCEL_GRACE: Duration = Duration::from_millis(500);

/// Something a service thread finished or reports.
pub enum Completion {
    /// A line for the status strip.
    Status(String),
    /// A thread is done.
    Finished(u64),
}

/// A running download.
struct Download {
    cancel: Arc<AtomicBool>,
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
            next: 0,
            progress: Arc::default(),
            pastes: HashMap::new(),
            children: HashMap::new(),
            jobs: HashMap::new(),
            found: mpsc::channel(),
            stopping: Vec::new(),
            program: Box::new(|| paste::program(&std::env::vars_os().collect::<Vec<_>>())),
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
            Service::ClipboardWrite { selection, items } => Some(
                clipboard
                    .write(selection, items)
                    .map(|()| ServiceReply::Done),
            ),
            Service::Download {
                source,
                suggested_name,
            } => Some(
                folder(downloads)
                    .map_err(ServiceError::Failed)
                    .and_then(|dir| self.download(source, suggested_name, dir)),
            ),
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

    /// Starts saving `source` in `dir`: the browser has taken the download over when this
    /// returns `Ok`. With [`MAX_DOWNLOADS`] running, it fails and says so.
    fn download(
        &mut self,
        source: DownloadSource,
        suggested: Option<String>,
        dir: PathBuf,
    ) -> ServiceResult {
        if self.downloads.len() >= MAX_DOWNLOADS {
            let message = format!(
                "A page's download was refused: {MAX_DOWNLOADS} downloads are running already."
            );
            self.reporter().send(Completion::Status(message.clone()));
            return Err(ServiceError::Failed(message));
        }
        let name = match (&source, suggested) {
            (_, Some(name)) => sanitize(&name),
            (DownloadSource::Url(url), None) => filename_from_url(url),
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
        self.spawn_download(source, name, dir)
    }

    /// Saves `source` as `name` in `dir` on a thread of its own.
    fn spawn_download(
        &mut self,
        source: DownloadSource,
        name: String,
        dir: PathBuf,
    ) -> ServiceResult {
        let id = self.next;
        self.next += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let report = self.reporter();
        let stop = Arc::clone(&cancel);
        let partial = Partial::default();
        let file = Arc::clone(&partial);
        let thread = std::thread::Builder::new()
            .name("sighurt-download".into())
            .spawn(move || {
                let last = match save(source, &dir, &name, &stop, &file, &report) {
                    Ok(path) => format!("Saved {}", path.display()),
                    Err(e) => format!("Download of {name} failed: {e}"),
                };
                report.send(Completion::Status(last));
                report.send(Completion::Finished(id));
            })
            .map_err(|e| ServiceError::Failed(format!("cannot start the download: {e}")))?;
        self.downloads.insert(
            id,
            Download {
                cancel,
                partial,
                thread,
            },
        );
        Ok(ServiceReply::Done)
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

    /// Cancels every download and paste and waits a moment for them to end. The file of a
    /// download still waiting on its server after that is deleted here, so none is left behind.
    /// A paste's thread stops within a moment (its program killed and reaped); one still
    /// reading a slow file is left to end by itself.
    pub fn shutdown(mut self) {
        self.cancel_downloads();
        let mut threads = std::mem::take(&mut self.stopping);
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

/// Saves `source` into a new file named after `name` in `dir`, which is made if it doesn't
/// exist, and returns its path. A failed or cancelled download leaves no file behind. `partial`
/// holds the file's path while it is incomplete.
fn save(
    source: DownloadSource,
    dir: &Path,
    name: &str,
    cancel: &AtomicBool,
    partial: &Mutex<Option<PathBuf>>,
    report: &Reporter,
) -> Result<PathBuf, String> {
    let (mut body, total): (Box<dyn Read>, Option<u64>) = match source {
        DownloadSource::Data(data) => {
            let len = data.len() as u64;
            (Box::new(io::Cursor::new(data)), Some(len))
        }
        DownloadSource::Url(url) => {
            let client = reqwest::blocking::Client::builder()
                .timeout(DOWNLOAD_TIMEOUT)
                .user_agent(concat!("Sighurt/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|e| e.to_string())?;
            let response = client.get(url).send().map_err(|e| e.to_string())?;
            if !response.status().is_success() {
                return Err(format!("HTTP {}", response.status()));
            }
            let total = response.content_length();
            (Box::new(response), total)
        }
    };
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

/// A reasonable filename from a URL, falling back to `"download"`. The name never leads out of
/// the download folder, whatever the URL's escapes decode to.
fn filename_from_url(url: &str) -> String {
    let last_segment = url::Url::parse(url)
        .ok()
        .and_then(|u| Some(u.path_segments()?.next_back()?.to_string()));
    let decoded = last_segment
        .map(|name| {
            percent_encoding::percent_decode_str(&name)
                .decode_utf8_lossy()
                .into_owned()
        })
        .unwrap_or_default();
    sanitize(&decoded)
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
        assert_eq!(filename_from_url("https://example.com/"), "download");
        assert_eq!(filename_from_url("https://example.com"), "download");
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
        let mut start =
            || services.download(DownloadSource::Url(url.clone()), None, dir.path().into());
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

    /// Runs `source` to its end in `dir` and returns its last status line.
    fn finish(source: DownloadSource, dir: &Path, name: &str) -> String {
        let (sender, receiver) = mpsc::channel();
        let report = Reporter {
            sender,
            wake: Arc::new(|| {}),
            progress: Arc::default(),
        };
        let partial = Mutex::default();
        let last = match save(
            source,
            dir,
            name,
            &AtomicBool::new(false),
            &partial,
            &report,
        ) {
            Ok(path) => format!("Saved {}", path.display()),
            Err(e) => format!("Download of {name} failed: {e}"),
        };
        drop(receiver);
        last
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
        let result = save(
            DownloadSource::Data(vec![0; 1024]),
            dir.path(),
            "x.bin",
            &AtomicBool::new(true),
            &Mutex::default(),
            &report,
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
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
            dir.path().into(),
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
        fn write(&mut self, _: Selection, _: Vec<ClipboardData>) -> Result<(), ServiceError> {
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

    /// A fake `wl-paste` that runs `body`.
    fn program(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("wl-paste");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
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
