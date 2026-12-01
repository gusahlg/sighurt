//! The downloads WebKit transfers itself: the browser makes the file (an empty one under a unique
//! name, [`ServiceReply::Destination`](sighurt_api::services::ServiceReply::Destination)) and
//! WebKit's network process writes the download into it with its own cookies, referrer and
//! authentication. This module owns the download under decision ([`Pending`]), the check of the
//! intermediate file WebKit writes next to the destination, the signals of a transfer under way and the
//! rate of its progress reports.
//!
//! WebKit (2.52's `NetworkDataTaskSoup::download`) writes an http download into
//! `<destination>.wkdownload`, opened with `g_file_replace` and a backup, and moves it over the
//! destination when the transfer is complete; on a failure or a cancel it deletes both paths. A
//! blob or data download it writes into the destination directly. So the adapter starts nothing
//! when a file of the intermediate name exists (nothing of the user's is replaced), and does not
//! make that file itself: replacing an existing file is what makes GLib leave
//! `<name>.wkdownload~` (the backup) and, while the transfer runs, a `.goutputstream-XXXXXX`
//! that a cancel leaves behind. A file that appears under that name between the check and
//! WebKit's open is WebKit's to back up, not to destroy.
//!
//! The signal handlers only queue [`Fact`]s in the runtime's inbox; the runtime turns them into
//! events from `pump`. Must not own: where a download goes (the browser's), or any event.

use std::ffi::CString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use glib::prelude::*;
use sighurt_api::ids::RequestId;

use crate::ffi;
use crate::view::Shared;

/// The least time between two progress reports of one download.
pub const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// The longest failure message reported, in bytes.
pub const MAX_MESSAGE: usize = 200;

/// A WebKit download that waits for its destination. Dropped, it is cancelled: whatever
/// ends the wait (a refused request, a closed view or document, the shutdown) ends the download.
pub struct Pending(Option<glib::Object>);

impl Pending {
    pub fn new(download: glib::Object) -> Self {
        Self(Some(download))
    }

    /// The download, which is now the caller's to cancel.
    pub fn release(mut self) -> glib::Object {
        self.0.take().expect("a pending download holds its object")
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(download) = self.0.take() {
            cancel(&download);
        }
    }
}

/// Asks WebKit to cancel `download`.
pub fn cancel(download: &glib::Object) {
    unsafe { ffi::webkit_download_cancel(download.as_ptr().cast()) };
}

/// What a download's signals said.
#[derive(Debug, PartialEq, Eq)]
pub enum Fact {
    /// More data was written (`received-data`); the length is read when the fact is handled.
    Received,
    /// The transfer failed or was cancelled (`failed`), with WebKit's message.
    Failed(String),
    /// The transfer is over (`finished`).
    Finished,
}

/// A download under way, until it ends.
pub struct Transfer {
    pub object: glib::Object,
    pub handlers: Vec<glib::SignalHandlerId>,
    /// The browser's file.
    pub path: PathBuf,
    /// WebKit's intermediate file, which did not exist when the transfer started.
    pub partial: PathBuf,
    pub throttle: Throttle,
    /// The adapter asked WebKit to cancel it.
    pub cancelled: bool,
}

impl Transfer {
    /// Disconnects the signals.
    pub fn disconnect(&mut self) {
        for handler in self.handlers.drain(..) {
            self.object.disconnect(handler);
        }
    }

    /// The bytes written so far and the size the server announced.
    pub fn progress(&self) -> (u64, Option<u64>) {
        let raw = self.object.as_ptr().cast::<ffi::WebKitDownload>();
        unsafe {
            let received = ffi::webkit_download_get_received_data_length(raw);
            let response = ffi::webkit_download_get_response(raw);
            let total = match response.is_null() {
                true => 0,
                false => ffi::webkit_uri_response_get_content_length(response),
            };
            (received, (total > 0).then_some(total))
        }
    }
}

/// Lets a progress report through at most once per [`PROGRESS_EVERY`].
#[derive(Default)]
pub struct Throttle(Option<Instant>);

impl Throttle {
    pub fn due(&mut self, now: Instant) -> bool {
        match self.0 {
            Some(last) if now.saturating_duration_since(last) < PROGRESS_EVERY => false,
            _ => {
                self.0 = Some(now);
                true
            }
        }
    }
}

/// `message` cut to [`MAX_MESSAGE`] bytes at a character boundary.
pub fn bound_message(message: &str) -> String {
    let mut end = message.len().min(MAX_MESSAGE);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message[..end].to_owned()
}

/// The path of WebKit's intermediate file, `<path>.wkdownload`, which must not exist: WebKit
/// would replace it.
pub fn intermediate(path: &Path) -> Result<PathBuf, String> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".wkdownload");
    let partial = PathBuf::from(partial);
    match std::fs::symlink_metadata(&partial) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(partial),
        Ok(_) => {
            let name = partial
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Err(bound_message(&format!("a file named {name} is in the way")))
        }
        Err(e) => Err(bound_message(&format!("can't prepare the download: {e}"))),
    }
}

/// Gives `download` its destination `path` and starts watching it, as `id`. On `Err` nothing is
/// connected and the download is cancelled.
pub fn start(
    download: glib::Object,
    id: RequestId,
    path: PathBuf,
    inbox: &Shared,
) -> Result<Transfer, String> {
    let pending = Pending::new(download);
    let text = match path.to_str().filter(|_| path.is_absolute()) {
        Some(text) => CString::new(text).map_err(|_| "the destination has a NUL".to_owned())?,
        None => return Err("the destination is not an absolute UTF-8 path".into()),
    };
    let partial = intermediate(&path)?;
    let object = pending.release();
    let handlers = connect(&object, id, inbox);
    let raw = object.as_ptr().cast::<ffi::WebKitDownload>();
    unsafe {
        ffi::webkit_download_set_allow_overwrite(raw, glib::ffi::GTRUE);
        ffi::webkit_download_set_destination(raw, text.as_ptr());
    }
    Ok(Transfer {
        object,
        handlers,
        path,
        partial,
        throttle: Throttle::default(),
        cancelled: false,
    })
}

fn connect(object: &glib::Object, id: RequestId, inbox: &Shared) -> Vec<glib::SignalHandlerId> {
    let queue = move |inbox: &Shared, fact: Fact| {
        let mut inbox = inbox.borrow_mut();
        if fact == Fact::Received
            && inbox
                .downloads
                .iter()
                .any(|(i, f)| *i == id && *f == Fact::Received)
        {
            return;
        }
        inbox.downloads.push((id, fact));
    };
    let weak = Rc::downgrade(inbox);
    let received = object.connect_local("received-data", false, {
        let weak = weak.clone();
        move |_| {
            if let Some(inbox) = weak.upgrade() {
                queue(&inbox, Fact::Received);
            }
            None
        }
    });
    let failed = object.connect_local("failed", false, {
        let weak = weak.clone();
        move |args| {
            let message = args
                .get(1)
                .and_then(|v| v.get::<glib::Error>().ok())
                .map_or_else(
                    || "the download failed".to_owned(),
                    |e| e.message().to_owned(),
                );
            if let Some(inbox) = weak.upgrade() {
                queue(&inbox, Fact::Failed(bound_message(&message)));
            }
            None
        }
    });
    let finished = object.connect_local("finished", false, move |_| {
        if let Some(inbox) = weak.upgrade() {
            queue(&inbox, Fact::Finished);
        }
        None
    });
    vec![received, failed, finished]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sig-wpe-dl-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn progress_is_reported_every_quarter_second() {
        let mut throttle = Throttle::default();
        let t = Instant::now();
        assert!(throttle.due(t));
        assert!(!throttle.due(t + Duration::from_millis(100)));
        assert!(!throttle.due(t + Duration::from_millis(249)));
        assert!(throttle.due(t + Duration::from_millis(250)));
        assert!(!throttle.due(t + Duration::from_millis(300)));
    }

    #[test]
    fn a_message_is_cut_at_a_character_boundary() {
        assert_eq!(bound_message("short"), "short");
        let long = "ä".repeat(150);
        let cut = bound_message(&long);
        assert_eq!(cut.len(), 200);
        let odd = format!("x{}", "ä".repeat(150));
        let cut = bound_message(&odd);
        assert_eq!(cut.len(), 199);
        assert!(odd.starts_with(&cut));
    }

    #[test]
    fn an_existing_intermediate_file_stops_the_download_and_none_is_made() {
        let dir = dir("intermediate");
        let path = dir.join("file.bin");
        std::fs::write(&path, b"").unwrap();
        let partial = intermediate(&path).unwrap();
        assert_eq!(partial, dir.join("file.bin.wkdownload"));
        assert!(!partial.exists());
        std::fs::write(&partial, b"the user's").unwrap();
        let error = intermediate(&path).unwrap_err();
        assert!(error.contains("file.bin.wkdownload"), "{error}");
        assert_eq!(std::fs::read(&partial).unwrap(), b"the user's");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
