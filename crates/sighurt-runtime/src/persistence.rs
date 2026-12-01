//! Files: reading and watching the configuration (`{config_dir}/sighurt/config.toml`), and
//! loading and saving the session (`{state_dir}/sighurt/session.toml`). The history of visited
//! pages beside it (`history.toml`) is [`crate::history`]'s, written with this module's
//! atomic writes under the session's lock.
//!
//! Sighurt's own directories (`{data_dir}/sighurt`, the engines' profiles under it, and
//! `{state_dir}/sighurt`) are mode 0700. An existing directory that is wider is tightened to
//! 0700; a profile is created only by an engine that keeps one; shared XDG parents are not
//! changed. Files this module writes, including
//! `session.toml` and `history.toml`, are mode 0600. On Windows, which has no mode bits, a
//! directory that [`secure_private_dir`] creates gets a protected access list (no inheritance
//! from its parent) that grants full control, inherited by what is created in it, to the
//! current user and to LocalSystem only, and the files written in it take that list. That is
//! equivalent to 0700/0600 in that no other ordinary user can read it and nothing is inherited
//! from the profile; it is not equivalent in that LocalSystem has access and an administrator
//! can take ownership. A directory that already exists gets the same list when its own is wider
//! (not protected, or letting anyone else in, or not inherited by files), as a wider one is
//! tightened to 0700 on Unix; files already in it keep entries of their own. The configuration
//! file is never written
//! here: the user's editor writes it (`sig://config` runs it).
//!
//! The core parses and validates the configuration, against what the build has (its engines,
//! keymaps and chromes, and the chrome's color names: `sighurt_core::Environment`). A file with
//! any problem is not used. At startup that stops `sig` ([`startup_config`]): running with the
//! built-in configuration instead would drop what the file sets, such as an engine's ephemeral
//! storage or `[session] restore = false`. Only a missing file means the built-in
//! configuration. A reload that fails, or finds the file missing, keeps the configuration in
//! use ([`load_config`]).
//! On Linux the configuration's directory is watched with inotify, so a saved file (written in
//! place or renamed over the old one) or a deleted one is read again; nothing polls. On macOS
//! kqueue watches the directory (entries added, removed or renamed) and the file itself while
//! it exists (written, extended, deleted, renamed, attributes changed), the file's watch made
//! again on its current inode after each directory event; besides a file event, a change is the
//! file's identity (existence, device and inode, size, modification time) differing from the
//! last one seen. On Windows a thread of the watch waits on `ReadDirectoryChangesW` for the
//! directory and rings the frontend's wake ([`ConfigWatch::set_wake`]) once a change naming the
//! file (written, created, deleted, renamed to or from) has been followed by 100 ms without
//! another change to it (other files' changes do not count, and a lost batch of changes counts
//! as one to it), so an editor's burst of writes is read once. Other systems have no watch
//! ([`ConfigWatch::new`] says so) and read the file at startup only.
//!
//! Sessions are written atomically (a temporary file in the same directory, synced, then renamed
//! over the old one) by a thread of their own, which writes only the latest snapshot it has been
//! given; at quit the last one is written before `sig` goes on. A write that fails (a full disk,
//! the file size limit) leaves the file as it was; the first failure after a write that worked
//! is handed to the owner loop ([`SessionWriter::take_failure`], with a wake) to tell the user,
//! and a session that can't be written at all says so when `sig` starts ([`session_writer`]).
//! Only one `sig` writes a session
//! file: the writer holds an advisory lock (`session.lock` beside it) until its last write, and
//! the OS releases it if `sig` dies. The history's writer shares that lock
//! ([`SessionWriter::lock`]): one open lock file, held until both writers have finished, so
//! the `sig` that owns the session owns the history too. Another `sig` still restores the session, says once that it
//! won't save it, and never writes it. The owner removes temporary files a crash left behind. A
//! session file that can't be read is kept aside as `session.toml.broken-<seconds>` before
//! anything is saved over it.
//!
//! Must not own: parsing or validating the configuration's contents (the core), or deciding what
//! a reload changes.

#[cfg(target_os = "linux")]
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
#[cfg(target_os = "linux")]
use std::mem::MaybeUninit;
#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;
#[cfg(unix)]
use std::os::fd::{AsFd, BorrowedFd};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(target_os = "linux")]
use rustix::fs::inotify;
use sighurt_core::config::{Config, ConfigError};
use sighurt_core::session::Session;
use sighurt_core::Environment;

/// Where `sig`'s files are.
#[derive(Clone, Debug)]
pub struct Paths {
    /// The configuration file, if there is a configuration directory.
    pub config: Option<PathBuf>,
    /// The session file, if there is a state or data directory.
    pub session: Option<PathBuf>,
}

impl Paths {
    /// The XDG locations (`$XDG_CONFIG_HOME`, `$XDG_STATE_HOME` and their defaults).
    /// Makes Sighurt's data and state directories private before anything reads them.
    pub fn from_env() -> Self {
        let paths = Self {
            config: dirs::config_dir().map(|d| d.join("sighurt").join("config.toml")),
            session: dirs::state_dir()
                .or_else(dirs::data_dir)
                .map(|d| d.join("sighurt").join("session.toml")),
        };
        secure_owned_directories();
        paths
    }
}

/// `{data_dir}/sighurt` and `{state_dir}/sighurt`, each mode 0700, and the engine profiles under
/// the first that already exist. A profile is made (0700) by its engine's configuration when the
/// engine keeps one (`registry`'s `secure_profile`), so an ephemeral engine leaves no directory.
/// Shared XDG parents are created if they are missing and are not chmodded.
fn secure_owned_directories() {
    if let Some(data) = dirs::data_dir() {
        let root = data.join("sighurt");
        secure_quietly(&root);
        for engine in ["wpe", "ladybird", "cef", "servo"] {
            let profile = root.join(engine);
            if profile.is_dir() {
                secure_quietly(&profile);
            }
        }
    }
    if let Some(state) = dirs::state_dir() {
        secure_quietly(&state.join("sighurt"));
    }
}

fn secure_quietly(dir: &Path) {
    if let Err(error) = secure_private_dir(dir) {
        log::warn!("cannot make {} private: {error}", dir.display());
    }
}

/// Creates `dir` at mode 0700, or tightens a wider existing directory to 0700. A narrower
/// existing directory is left as it is. Parents are created with the process umask and not
/// chmodded. On Windows a directory this call creates, or an existing one whose access list is
/// wider, gets a protected access list for the current user and LocalSystem, which is then read
/// back (see the module documentation).
pub(crate) fn secure_private_dir(dir: &Path) -> io::Result<()> {
    if let Some(parent) = dir.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    let created = match builder.create(dir) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
        Err(error) => return Err(error),
    };
    let meta = fs::metadata(dir)?;
    if !meta.is_dir() {
        return Err(io::Error::other(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    #[cfg(not(any(unix, windows)))]
    let _ = created;
    #[cfg(unix)]
    tighten(dir, &meta, created)?;
    // Windows' 0700: the list is given to a directory this call made, and to an existing one
    // whose list is wider, then read back.
    #[cfg(windows)]
    if created || !windows_acl::is_owner_only(dir)? {
        windows_acl::make_owner_only(dir)?;
        if !windows_acl::is_owner_only(dir)? {
            return Err(io::Error::other(format!(
                "{} did not take its private access list",
                dir.display()
            )));
        }
    }
    Ok(())
}

/// Sets `dir` to 0700 when it was just `created` or is wider than that.
#[cfg(unix)]
fn tighten(dir: &Path, meta: &fs::Metadata, created: bool) -> io::Result<()> {
    let perms = meta.permissions().mode() & 0o7777;
    // 0o7077 is setuid, setgid, sticky and group/other: wider than owner rwx. Narrower stays.
    if (created || (perms & 0o7077) != 0) && perms != 0o700 {
        let mut permissions = meta.permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(dir, permissions)?;
    }
    Ok(())
}

/// Why a configuration file can't be used.
pub enum LoadError {
    /// The core's parser found problems.
    Config(ConfigError),
    /// Reading the file failed; for the user.
    Other(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Config(error) => write!(f, "{error}"),
            Self::Other(message) => f.write_str(message),
        }
    }
}

/// The configuration `sig` starts with, for a build with what `env` lists: the file at `path`,
/// or the built-in one when there is no file (or no configuration directory). A file that
/// can't be used is fatal: the built-in configuration in its place would drop what it sets (an
/// engine's ephemeral storage, `[session] restore = false`). `Err` names the file and every
/// problem, for the frontend to stop with before it starts anything.
pub fn startup_config(path: Option<&Path>, env: &Environment) -> Result<Config, String> {
    let text = match read_config(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "cannot read {}: {error}\n{DID_NOT_START}",
                shown(path)
            ))
        }
    };
    Config::parse(text.as_deref(), env)
        .map_err(|error| format!("{}: {error}\n{DID_NOT_START}", shown(path)))
}

/// The configuration file at `path` checked as [`startup_config`] would, for `sig
/// --check-config`: its notices, or every problem; a file that can't be read is one problem.
/// No path, or no file there, is the built-in configuration.
pub fn check_config(path: Option<&Path>, env: &Environment) -> Result<Vec<String>, Vec<String>> {
    let text = match read_config(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(vec![format!("cannot read {}: {error}", shown(path))]),
    };
    match Config::parse(text.as_deref(), env) {
        Ok(config) => Ok(config.notices().to_vec()),
        Err(error) => Err(error.problems().to_vec()),
    }
}

/// The last line of a [`startup_config`] error. The executable exits with status 2 (a usage
/// error, as for bad arguments) when a start fails with this line, and 1 for any other failure.
pub const DID_NOT_START: &str =
    "sig did not start. Fix the file, or move it away to start with the built-in configuration.";

/// Reads and checks the configuration at `path` again, for a reload (none: the built-in one),
/// for a build with what `env` lists. A missing file is an error too, so the configuration in
/// use stays: an editor that moves the old file away before it writes the new one would
/// otherwise reset everything for a moment.
pub fn load_config(path: Option<&Path>, env: &Environment) -> Result<Config, LoadError> {
    let text = read_config(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => LoadError::Other(format!("{} is missing.", shown(path))),
        _ => LoadError::Other(format!("cannot read {}: {error}", shown(path))),
    })?;
    Config::parse(text.as_deref(), env).map_err(LoadError::Config)
}

/// The text of the file at `path`; none without a path.
fn read_config(path: Option<&Path>) -> io::Result<Option<String>> {
    path.map(fs::read_to_string).transpose()
}

/// `path` for the user.
fn shown(path: Option<&Path>) -> String {
    path.map_or_else(
        || "the built-in configuration".into(),
        |path| path.display().to_string(),
    )
}

/// Watches the configuration file for being written, replaced or deleted. On Linux: inotify on
/// its directory. On macOS: kqueue on its directory and, while it exists, on the file itself
/// (see [`kqueue_watch`]). On Windows: `ReadDirectoryChangesW` on its directory, on a thread
/// (see [`windows_watch`]). Nowhere else.
pub struct ConfigWatch {
    #[cfg(target_os = "linux")]
    fd: OwnedFd,
    #[cfg(target_os = "linux")]
    name: OsString,
    #[cfg(target_vendor = "apple")]
    kqueue: kqueue_watch::Watch,
    #[cfg(windows)]
    thread: windows_watch::Watch,
    /// Nothing can be watched here: a watch is never made.
    #[cfg(not(any(target_os = "linux", target_vendor = "apple", windows)))]
    never: std::convert::Infallible,
}

impl ConfigWatch {
    /// Watches `path`, whose directory must exist.
    #[cfg(target_os = "linux")]
    pub fn new(path: &Path) -> io::Result<Self> {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io::Error::other("the configuration has no directory"));
        };
        let fd = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
        // Not IN_CREATE: an editor that creates the file writes it afterwards, and its
        // IN_CLOSE_WRITE follows; reading at creation would report an empty or partial file.
        let flags = inotify::WatchFlags::CLOSE_WRITE
            | inotify::WatchFlags::MOVED_TO
            | inotify::WatchFlags::MOVED_FROM
            | inotify::WatchFlags::DELETE;
        inotify::add_watch(&fd, dir, flags)?;
        Ok(Self {
            fd,
            name: name.to_owned(),
        })
    }

    /// Watches `path`, whose directory must exist; the file may not exist yet.
    #[cfg(target_vendor = "apple")]
    pub fn new(path: &Path) -> io::Result<Self> {
        Ok(Self {
            kqueue: kqueue_watch::Watch::new(path)?,
        })
    }

    /// Watches `path`, whose directory must exist; the file may not exist yet. Nothing wakes
    /// the loop until [`ConfigWatch::set_wake`].
    #[cfg(windows)]
    pub fn new(path: &Path) -> io::Result<Self> {
        Ok(Self {
            thread: windows_watch::Watch::new(path)?,
        })
    }

    /// Fails: watching needs inotify, kqueue or `ReadDirectoryChangesW`, which this system does
    /// not have. The configuration is read at startup only.
    #[cfg(not(any(target_os = "linux", target_vendor = "apple", windows)))]
    pub fn new(_path: &Path) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "watching the configuration needs inotify, kqueue or ReadDirectoryChangesW, which \
             only Linux, macOS and Windows have",
        ))
    }

    /// What the watch's thread calls when the file changed (a calloop ping's `ping`). A change
    /// seen before this is set rings it at once.
    #[cfg(windows)]
    pub fn set_wake(&self, wake: impl Fn() + Send + 'static) {
        self.thread.set_wake(Box::new(wake));
    }

    /// Reads every pending event; whether one was about the configuration file.
    #[cfg(target_os = "linux")]
    pub fn changed(&self) -> bool {
        let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
        let mut reader = inotify::Reader::new(&self.fd, &mut buffer);
        let mut changed = false;
        while let Ok(event) = reader.next() {
            let name = event.file_name().map(|n| n.to_bytes());
            changed |= name == Some(self.name.as_encoded_bytes());
        }
        changed
    }

    /// Reads every pending event, without blocking; whether the file changed.
    #[cfg(target_vendor = "apple")]
    pub fn changed(&self) -> bool {
        self.kqueue.changed()
    }

    /// Whether the file changed since the last call.
    #[cfg(windows)]
    pub fn changed(&self) -> bool {
        self.thread.changed()
    }

    /// Never called: there is no watch here.
    #[cfg(not(any(target_os = "linux", target_vendor = "apple", windows)))]
    pub fn changed(&self) -> bool {
        match self.never {}
    }
}

#[cfg(unix)]
impl AsFd for ConfigWatch {
    /// The descriptor to wait on.
    fn as_fd(&self) -> BorrowedFd<'_> {
        #[cfg(target_os = "linux")]
        return self.fd.as_fd();
        #[cfg(target_vendor = "apple")]
        return self.kqueue.as_fd();
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
        match self.never {}
    }
}

/// macOS's configuration watch: one kqueue, which can be waited on like any descriptor, with
/// a watch on the directory and one on the file. Owns the descriptors and what the file looked
/// like at the last event; decides nothing about the file's contents.
#[cfg(target_vendor = "apple")]
mod kqueue_watch {
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};
    use std::time::Duration;

    use rustix::buffer::spare_capacity;
    use rustix::event::kqueue::{kevent, kqueue, Event, EventFilter, EventFlags, VnodeEvents};

    /// `udata` of the directory's events and of the file's.
    const DIR: usize = 1;
    const FILE: usize = 2;

    /// What the file was when last looked at: none if it did not exist, else device, inode,
    /// size and modification time (seconds and nanoseconds).
    type Identity = Option<(u64, u64, u64, i64, i64)>;

    pub(super) struct Watch {
        kqueue: OwnedFd,
        path: PathBuf,
        /// Held open for its watch: closing a descriptor removes its events.
        _dir: File,
        state: Mutex<State>,
    }

    struct State {
        /// The file as opened when its watch was made; none while it does not exist.
        file: Option<File>,
        seen: Identity,
    }

    /// Opens `path` only to watch it (`O_EVTONLY`: no read access, and it does not keep a
    /// volume from being unmounted).
    fn open_for_events(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_EVTONLY | libc::O_CLOEXEC)
            .open(path)
    }

    fn identity(path: &Path) -> Identity {
        let meta = fs::metadata(path).ok()?;
        Some((
            meta.dev(),
            meta.ino(),
            meta.size(),
            meta.mtime(),
            meta.mtime_nsec(),
        ))
    }

    fn register(
        kqueue: &OwnedFd,
        file: &File,
        events: VnodeEvents,
        udata: usize,
    ) -> io::Result<()> {
        let event = Event::new(
            EventFilter::Vnode {
                vnode: file.as_raw_fd(),
                flags: events,
            },
            EventFlags::ADD | EventFlags::CLEAR,
            udata as *mut _,
        );
        let mut none: Vec<Event> = Vec::new();
        // SAFETY: `file` is open and stays open as long as its event is registered: the
        // caller keeps it in the `Watch` and a closed descriptor drops its event.
        unsafe { kevent(kqueue, &[event], &mut none, Some(Duration::ZERO))? };
        Ok(())
    }

    const DIR_EVENTS: VnodeEvents = VnodeEvents::WRITE;
    fn file_events() -> VnodeEvents {
        VnodeEvents::WRITE
            | VnodeEvents::EXTEND
            | VnodeEvents::DELETE
            | VnodeEvents::RENAME
            | VnodeEvents::ATTRIBUTES
            | VnodeEvents::REVOKE
    }

    impl Watch {
        pub(super) fn new(path: &Path) -> io::Result<Self> {
            let Some(dir_path) = path.parent() else {
                return Err(io::Error::other("the configuration has no directory"));
            };
            let kqueue = kqueue()?;
            let dir = open_for_events(dir_path)?;
            register(&kqueue, &dir, DIR_EVENTS, DIR)?;
            let file = Self::watch_file(&kqueue, path);
            let seen = identity(path);
            Ok(Self {
                kqueue,
                path: path.to_owned(),
                _dir: dir,
                state: Mutex::new(State { file, seen }),
            })
        }

        /// A watch on whatever is at `path` now; none if nothing is (or it can't be watched).
        fn watch_file(kqueue: &OwnedFd, path: &Path) -> Option<File> {
            let file = open_for_events(path).ok()?;
            register(kqueue, &file, file_events(), FILE).ok()?;
            Some(file)
        }

        pub(super) fn changed(&self) -> bool {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let (mut dir_event, mut file_event, mut file_gone) = (false, false, false);
            let mut events: Vec<Event> = Vec::with_capacity(16);
            loop {
                events.clear();
                // SAFETY: no change list, so no descriptor is named. Into the spare capacity:
                // a `&mut Vec` is a buffer of its length, here none, so the events would stay
                // queued, the kqueue readable and the owner loop awake for ever.
                let buffer = spare_capacity(&mut events);
                let count = match unsafe { kevent(&self.kqueue, &[], buffer, Some(Duration::ZERO)) }
                {
                    Ok(count) => count,
                    Err(_) => break,
                };
                if count == 0 {
                    break;
                }
                for event in &events {
                    match event.udata() as usize {
                        DIR => dir_event = true,
                        FILE => {
                            file_event = true;
                            if let EventFilter::Vnode { flags, .. } = event.filter() {
                                file_gone |= flags.intersects(
                                    VnodeEvents::DELETE | VnodeEvents::RENAME | VnodeEvents::REVOKE,
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            // The file's identity is compared at every call, not only after a directory event:
            // a note may reach the queue a moment after the change that caused it, and the
            // comparison is one `stat`. A rename over the file replaces its inode: watch the
            // one there now, and let go of the old one (closing it removes its event).
            let now = identity(&self.path);
            let differs = now != state.seen;
            if dir_event || file_gone || differs {
                state.file = Self::watch_file(&self.kqueue, &self.path);
            }
            state.seen = now;
            file_event || differs
        }
    }

    impl AsFd for Watch {
        fn as_fd(&self) -> BorrowedFd<'_> {
            self.kqueue.as_fd()
        }
    }
}

/// Windows' configuration watch: a thread that waits on `ReadDirectoryChangesW` for the
/// directory (overlapped, with a stop event, so dropping the watch ends it at once), and a flag
/// it raises when a change names the file. Owns the directory handle, the thread and the flag;
/// decides nothing about the file's contents.
#[cfg(windows)]
mod windows_watch {
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{
        ERROR_NOTIFY_ENUM_DIR, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
        FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

    /// How long a change waits for the next one before the loop is woken.
    const QUIET_MS: u32 = 100;
    /// The notifications one read takes (a full buffer is reported as an overflow: a change).
    const BUFFER_BYTES: usize = 16 * 1024;

    type Wake = Box<dyn Fn() + Send>;

    pub(super) struct Watch {
        shared: Arc<Shared>,
        stop: Arc<Event>,
        thread: Option<JoinHandle<()>>,
    }

    struct Shared {
        changed: AtomicBool,
        wake: Mutex<Option<Wake>>,
    }

    impl Shared {
        fn ring(&self) {
            let wake = self.wake.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(wake) = wake.as_ref() {
                wake();
            }
        }
    }

    /// A manual-reset event.
    struct Event(OwnedHandle);

    impl Event {
        fn new() -> io::Result<Self> {
            // SAFETY: no attributes, no name.
            let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a handle just created and owned by nothing else.
            Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle) }))
        }

        fn raw(&self) -> HANDLE {
            self.0.as_raw_handle() as HANDLE
        }
    }

    /// The directory, open for its notifications only. Handles may be used from any thread.
    struct Directory(OwnedHandle);

    impl Directory {
        fn raw(&self) -> HANDLE {
            self.0.as_raw_handle() as HANDLE
        }
    }

    impl Watch {
        pub(super) fn new(path: &Path) -> io::Result<Self> {
            let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(io::Error::other("the configuration has no directory"));
            };
            let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: a NUL-terminated name; the handle is checked below.
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a handle just opened and owned by nothing else.
            let directory = Directory(unsafe { OwnedHandle::from_raw_handle(handle) });
            let shared = Arc::new(Shared {
                changed: AtomicBool::new(false),
                wake: Mutex::new(None),
            });
            let stop = Arc::new(Event::new()?);
            let io = Event::new()?;
            let name = name.to_string_lossy().to_lowercase();
            let (theirs, stopped) = (shared.clone(), stop.clone());
            let thread = std::thread::Builder::new()
                .name("sighurt-config-watch".into())
                .spawn(move || watch(&directory, &io, &stopped, &name, &theirs))?;
            Ok(Self {
                shared,
                stop,
                thread: Some(thread),
            })
        }

        pub(super) fn set_wake(&self, wake: Wake) {
            *self
                .shared
                .wake
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(wake);
            if self.shared.changed.load(Ordering::Acquire) {
                self.shared.ring();
            }
        }

        pub(super) fn changed(&self) -> bool {
            self.shared.changed.swap(false, Ordering::AcqRel)
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            // SAFETY: an event this watch owns.
            unsafe { SetEvent(self.stop.raw()) };
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// The thread: reads the directory's changes until `stop` is set or a read fails for good. A
    /// change naming `name` (lowercase: the file system ignores case) raises the flag and moves
    /// the wake's deadline to [`QUIET_MS`] later; changes to other files move nothing, so a
    /// busy directory (the session and the history are written there) never holds a reload
    /// back. The wake rings when the deadline passes. `stop` comes first in every wait (the
    /// lowest signalled handle wins), so a storm of changes cannot keep the thread from seeing
    /// it, and is looked at again before each read. Changes lost to an overflow
    /// (`ERROR_NOTIFY_ENUM_DIR`, or a read with no bytes) count as a change to the file.
    fn watch(directory: &Directory, io: &Event, stop: &Event, name: &str, shared: &Shared) {
        // u32s, for the alignment the notifications need.
        let mut buffer = vec![0u32; BUFFER_BYTES / 4];
        let filter =
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        let mut due: Option<Instant> = None;
        let changed = |due: &mut Option<Instant>| {
            shared.changed.store(true, Ordering::Release);
            *due = Some(Instant::now() + Duration::from_millis(u64::from(QUIET_MS)));
        };
        let stopped = || {
            // SAFETY: a live event handle; no wait.
            unsafe { WaitForSingleObject(stop.raw(), 0) == WAIT_OBJECT_0 }
        };
        let gave_up = |error: io::Error| {
            log::warn!("the configuration is no longer watched: {error}");
        };
        loop {
            if stopped() {
                return;
            }
            // SAFETY: zeroed is a valid OVERLAPPED; the event is this thread's.
            let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
            overlapped.hEvent = io.raw();
            // SAFETY: the buffer and `overlapped` outlive the read: it is waited for, or cancelled
            // and waited for, before either is touched again.
            let started = unsafe {
                ResetEvent(io.raw());
                ReadDirectoryChangesW(
                    directory.raw(),
                    buffer.as_mut_ptr().cast(),
                    BUFFER_BYTES as u32,
                    0,
                    filter,
                    std::ptr::null_mut(),
                    &mut overlapped,
                    None,
                )
            };
            if started == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_NOTIFY_ENUM_DIR as i32) {
                    changed(&mut due);
                    continue;
                }
                return gave_up(error);
            }
            let handles = [stop.raw(), io.raw()];
            // The read stays pending while the wake waits for its deadline.
            let woke = loop {
                let timeout = due.map_or(INFINITE, |due| {
                    let left = due.saturating_duration_since(Instant::now());
                    u32::try_from(left.as_millis()).unwrap_or(u32::MAX)
                });
                // SAFETY: two live event handles.
                let woke = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout) };
                if due.is_some_and(|due| Instant::now() >= due) {
                    due = None;
                    shared.ring();
                }
                if woke != WAIT_TIMEOUT {
                    break woke;
                }
            };
            if woke != WAIT_OBJECT_0 + 1 {
                // Stopped (or the wait failed): the read is cancelled and waited for, so the
                // buffer is free when the thread ends.
                let mut bytes = 0;
                // SAFETY: the read started above on this handle with this `overlapped`.
                unsafe {
                    CancelIoEx(directory.raw(), &overlapped);
                    GetOverlappedResult(directory.raw(), &overlapped, &mut bytes, 1);
                }
                return;
            }
            let mut bytes = 0;
            // SAFETY: the read completed (its event is set).
            if unsafe { GetOverlappedResult(directory.raw(), &overlapped, &mut bytes, 0) } == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_NOTIFY_ENUM_DIR as i32) {
                    changed(&mut due);
                    continue;
                }
                return gave_up(error);
            }
            // No bytes: more changed than the buffer held, the file perhaps among them.
            if bytes == 0 || names(&buffer, bytes as usize).any(|changed| changed == name) {
                changed(&mut due);
            }
        }
    }

    /// The file names, lowercase, of the notifications in the first `len` bytes of `buffer`.
    fn names(buffer: &[u32], len: usize) -> impl Iterator<Item = String> + '_ {
        let bytes = &bytemuck_bytes(buffer)[..len.min(buffer.len() * 4)];
        let header = std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName);
        let mut at = Some(0usize);
        std::iter::from_fn(move || {
            let start = at?;
            let field = |offset: usize| {
                let b = bytes.get(start + offset..start + offset + 4)?;
                Some(u32::from_ne_bytes(b.try_into().ok()?) as usize)
            };
            let (next, length) = (field(0)?, field(8)?);
            let units = bytes.get(start + header..start + header + length)?;
            let wide: Vec<u16> = units
                .chunks_exact(2)
                .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
                .collect();
            at = (next != 0).then_some(start + next);
            Some(
                std::ffi::OsString::from_wide(&wide)
                    .to_string_lossy()
                    .to_lowercase(),
            )
        })
    }

    fn bytemuck_bytes(words: &[u32]) -> &[u8] {
        // SAFETY: u32s are plain bytes, and the slice covers exactly their memory.
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), std::mem::size_of_val(words)) }
    }
}

/// Session files whose lock another `sig` held when [`SessionWriter::new`] asked for it. This
/// process restores them but never writes them.
static OWNED_ELSEWHERE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// What a `sig` that doesn't own the session says about it, once.
const NOT_SAVED: &str = "Another sig owns the saved tabs; this one won't save its tabs.";

/// Reads the saved session: `Ok(None)` when there is none, `Err` when it can't be read. What
/// reading it left out is in its notices. A file that can't be read is kept aside as
/// `<file>.broken-<seconds>`, unless another `sig` owns it, so the next save doesn't replace it.
/// In a `sig` that doesn't own the session, the session says so in its notices.
pub fn load_session(path: &Path) -> Result<Option<Session>, String> {
    let elsewhere = OWNED_ELSEWHERE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|owned| owned == path);
    let read = match fs::read_to_string(path) {
        Ok(text) => Session::parse(&text).map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    };
    match read {
        Ok(session) if elsewhere => {
            let mut session = session.unwrap_or_else(|| Session {
                version: sighurt_core::session::VERSION,
                active: 0,
                tabs: Vec::new(),
                notices: Vec::new(),
            });
            session.notices.push(NOT_SAVED.into());
            Ok(Some(session))
        }
        Ok(session) => Ok(session),
        Err(error) if elsewhere => Err(format!("{}: {error}", path.display())),
        Err(error) => Err(match keep_aside(path) {
            Ok(kept) => format!(
                "{}: {error}\nIt is kept as {}.",
                path.display(),
                kept.display()
            ),
            Err(failed) => format!(
                "{}: {error}\nIt can't be kept aside ({failed}), and saving will replace it.",
                path.display()
            ),
        }),
    }
}

/// Renames the session or history file at `path` to `<path>.broken-<seconds since 1970>`,
/// never over another file, and returns the new path.
pub(crate) fn keep_aside(path: &Path) -> io::Result<PathBuf> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    for n in 0..100 {
        let mut kept = path.as_os_str().to_owned();
        kept.push(format!(".broken-{seconds}"));
        if n > 0 {
            kept.push(format!("-{n}"));
        }
        let kept = PathBuf::from(kept);
        // Only the owner of the session renames it, so nothing races this check.
        if fs::symlink_metadata(&kept).is_err() {
            fs::rename(path, &kept)?;
            return Ok(kept);
        }
    }
    Err(io::Error::other("too many kept files"))
}

/// Whether another `sig` held the lock of the session at `path` when this one asked for it
/// ([`SessionWriter::new`]): that `sig` owns the session and the history beside it.
pub(crate) fn owned_elsewhere(path: &Path) -> bool {
    OWNED_ELSEWHERE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|owned| owned == path)
}

/// `crashes.log`, where `sig`'s crash supervisor records each crash: beside the session file
/// (`{state_dir}/sighurt`, else the data directory's), or `None` without either directory.
/// Computes the path only; creates and secures nothing.
pub fn crash_log_path() -> Option<PathBuf> {
    dirs::state_dir()
        .or_else(dirs::data_dir)
        .map(|d| d.join("sighurt").join("crashes.log"))
}

/// The history file beside the session at `path`: `history.toml`.
pub fn history_path(session: &Path) -> PathBuf {
    session.with_file_name("history.toml")
}

/// The lock file of the session at `path`: `session.lock` beside `session.toml`.
fn lock_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}.lock"))
}

/// The session's lock, held while this is. Dropping it unlocks at once: closing alone would
/// not while a child this process has just forked shares the open file (until it execs, and
/// every spawn forks first), and another `sig` starting then would find the session owned.
#[derive(Debug)]
pub struct SessionLock(pub(crate) fs::File);

impl Drop for SessionLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Takes the session at `path` for this process: the lock, held as long as the value returned
/// lives, and released by the OS when the process ends however it ends. When another `sig`
/// holds it, records that and fails.
fn lock_session(path: &Path) -> io::Result<SessionLock> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no directory"))?;
    secure_private_dir(dir)?;
    let lock = private_file()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path(path))?;
    let mut elsewhere = OWNED_ELSEWHERE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    elsewhere.retain(|owned| owned != path);
    match lock.try_lock() {
        Ok(()) => Ok(SessionLock(lock)),
        Err(fs::TryLockError::WouldBlock) => {
            elsewhere.push(path.to_owned());
            Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "another sig owns the session, so this one won't save it",
            ))
        }
        Err(fs::TryLockError::Error(error)) => Err(error),
    }
}

/// Removes the temporary files [`write_atomically`] left beside `path` when a `sig` died
/// before renaming one: they hold URLs and titles. Called with the session's lock held, when
/// no other `sig` writes there.
pub(crate) fn remove_temporaries(path: &Path) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    for entry in entries.flatten() {
        let file = entry.file_name();
        let pid = file
            .to_str()
            .and_then(|file| file.strip_prefix(&prefix)?.strip_suffix(".tmp"));
        if pid.is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())) {
            if let Err(error) = fs::remove_file(entry.path()) {
                log::warn!("cannot remove {}: {error}", entry.path().display());
            }
        }
    }
}

/// Windows' stand-in for mode 0700: an access list on a directory. Owns that and nothing else.
#[cfg(windows)]
mod windows_acl {
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::Path;

    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetNamedSecurityInfoW, SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        AclSizeInformation, GetAce, GetAclInformation, GetSecurityDescriptorControl,
        GetSecurityDescriptorDacl, GetTokenInformation, TokenUser, ACCESS_ALLOWED_ACE, ACE_HEADER,
        ACL, ACL_SIZE_INFORMATION, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION,
        OBJECT_INHERIT_ACE, PROTECTED_DACL_SECURITY_INFORMATION, PSID, SE_DACL_PROTECTED,
        TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    pub(super) fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    /// Frees a `LocalAlloc`ed pointer when dropped.
    struct Local(*mut core::ffi::c_void);
    impl Drop for Local {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: allocated by the system for us, freed once.
                unsafe { LocalFree(self.0) };
            }
        }
    }

    /// The current user's SID as a string (`S-1-5-21-...`), from the process token.
    fn current_user_sid() -> io::Result<String> {
        let mut token: HANDLE = core::ptr::null_mut();
        // SAFETY: `token` is a valid out pointer.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = (|| {
            let mut needed = 0u32;
            // SAFETY: a size query: no buffer.
            unsafe { GetTokenInformation(token, TokenUser, core::ptr::null_mut(), 0, &mut needed) };
            if needed == 0 {
                return Err(io::Error::last_os_error());
            }
            // u64 words: the TOKEN_USER in it is aligned.
            let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
            // SAFETY: the buffer is at least `needed` bytes.
            if unsafe {
                GetTokenInformation(
                    token,
                    TokenUser,
                    buffer.as_mut_ptr().cast(),
                    needed,
                    &mut needed,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: filled in by the call above; the SID it points to is in the buffer.
            let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
            // SAFETY: the SID is in `buffer`, which lives through the call.
            unsafe { sid_text(sid) }
        })();
        // SAFETY: opened above.
        unsafe { CloseHandle(token) };
        result
    }

    /// `sid` as a string (`S-1-5-...`). Safety: `sid` points to a valid SID.
    unsafe fn sid_text(sid: PSID) -> io::Result<String> {
        let mut text: *mut u16 = core::ptr::null_mut();
        // SAFETY: a valid SID (the caller's promise) and out pointer.
        if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _free = Local(text.cast());
        let mut len = 0;
        // SAFETY: NUL-terminated by the call.
        while unsafe { *text.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: `len` units were just read.
        let units = unsafe { core::slice::from_raw_parts(text, len) };
        Ok(std::ffi::OsString::from_wide(units)
            .to_string_lossy()
            .into_owned())
    }

    /// LocalSystem's SID.
    const SYSTEM: &str = "S-1-5-18";
    /// `ACCESS_ALLOWED_ACE_TYPE` (winnt.h).
    const ALLOWED: u8 = 0;

    /// One entry of an access list: its type, its flags and whom it is for.
    pub(super) struct Entry {
        pub(super) kind: u8,
        pub(super) flags: u8,
        pub(super) sid: String,
    }

    /// The access list of `path`: whether it is protected (inherits nothing from the parent),
    /// and its entries; `None` for a null list, which lets everyone in. An entry other than an
    /// allowing one has an empty `sid`.
    pub(super) fn entries(path: &Path) -> io::Result<(bool, Option<Vec<Entry>>)> {
        let name = wide(path);
        let mut acl: *mut ACL = core::ptr::null_mut();
        let mut descriptor = core::ptr::null_mut();
        // SAFETY: NUL-terminated name and valid out pointers; the owner, group and SACL are not
        // asked for.
        let status = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                &mut acl,
                core::ptr::null_mut(),
                &mut descriptor,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        // The list is inside the descriptor, freed last.
        let _free = Local(descriptor);
        let (mut control, mut revision) = (0u16, 0u32);
        // SAFETY: the descriptor was just returned.
        if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let protected = control & SE_DACL_PROTECTED != 0;
        if acl.is_null() {
            return Ok((protected, None));
        }
        let mut size = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        // SAFETY: `size` is the structure this class fills in.
        if unsafe {
            GetAclInformation(
                acl,
                core::ptr::from_mut(&mut size).cast(),
                core::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut found = Vec::new();
        for index in 0..size.AceCount {
            let mut ace = core::ptr::null_mut();
            // SAFETY: `index` is below the list's count.
            if unsafe { GetAce(acl, index, &mut ace) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: every entry starts with its header.
            let header = unsafe { *ace.cast::<ACE_HEADER>() };
            let sid = match header.AceType {
                // SAFETY: an allowing entry is an ACCESS_ALLOWED_ACE, its SID at `SidStart`.
                ALLOWED => unsafe {
                    sid_text(
                        core::ptr::addr_of_mut!((*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart)
                            .cast(),
                    )?
                },
                _ => String::new(),
            };
            found.push(Entry {
                kind: header.AceType,
                flags: header.AceFlags,
                sid,
            });
        }
        Ok((protected, Some(found)))
    }

    /// Whether `dir` has the list [`make_owner_only`] gives, or a narrower one: protected, and
    /// only entries that allow the current user or LocalSystem in and are inherited by files and
    /// subdirectories (so what is made in it takes them).
    pub(super) fn is_owner_only(dir: &Path) -> io::Result<bool> {
        let user = current_user_sid()?;
        let inherited = (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE) as u8;
        Ok(match entries(dir)? {
            (true, Some(entries)) => {
                !entries.is_empty()
                    && entries.iter().all(|entry| {
                        entry.kind == ALLOWED
                            && entry.flags & inherited == inherited
                            && (entry.sid == user || entry.sid == SYSTEM)
                    })
            }
            _ => false,
        })
    }

    /// Whether only the current user and LocalSystem are let into `file`, as a file made in a
    /// directory [`is_owner_only`] accepts is.
    #[cfg(test)]
    pub(super) fn only_owner_in(file: &Path) -> io::Result<bool> {
        let user = current_user_sid()?;
        Ok(match entries(file)? {
            (_, Some(entries)) => {
                !entries.is_empty()
                    && entries.iter().all(|entry| {
                        entry.kind == ALLOWED && (entry.sid == user || entry.sid == SYSTEM)
                    })
            }
            (_, None) => false,
        })
    }

    /// Gives `dir` a protected access list: full control, inherited by files and
    /// subdirectories, for the current user and LocalSystem, and for nobody else.
    pub(super) fn make_owner_only(dir: &Path) -> io::Result<()> {
        let sddl = format!("D:P(A;OICI;FA;;;{})(A;OICI;FA;;;SY)", current_user_sid()?);
        let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        let mut descriptor = core::ptr::null_mut();
        // SAFETY: NUL-terminated string and valid out pointers (the size is not wanted).
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                core::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let _free = Local(descriptor);
        let (mut present, mut defaulted) = (0, 0);
        let mut acl = core::ptr::null_mut();
        // SAFETY: the descriptor was just made; the ACL it yields lives as long as it does.
        if unsafe { GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted) }
            == 0
            || present == 0
        {
            return Err(io::Error::other("the access list has no DACL"));
        }
        let name = wide(dir);
        // SAFETY: `name` is NUL-terminated; the owner, group and SACL are not set.
        let status = unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                acl,
                core::ptr::null(),
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(())
    }
}

/// Options that create a file at mode 0600 (where there are modes).
fn private_file() -> fs::OpenOptions {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    options
}

/// Moves `from` over `to`, replacing it.
#[cfg(not(windows))]
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

/// Moves `from` over `to`, replacing it, with `MoveFileExW` and write-through. Antivirus
/// software and indexers hold files open for a moment, which fails the move with a sharing
/// violation, access denied or a lock violation; those are tried again, up to 5 times, after
/// 10, 20, 40 and 80 ms.
#[cfg(windows)]
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let (from, to) = (windows_acl::wide(from), windows_acl::wide(to));
    let mut delay = 10;
    for attempt in 1..=5 {
        // SAFETY: both are NUL-terminated and live through the call.
        let moved = unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if moved != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        let busy = error.raw_os_error().is_some_and(|code| {
            [
                ERROR_SHARING_VIOLATION,
                ERROR_ACCESS_DENIED,
                ERROR_LOCK_VIOLATION,
            ]
            .contains(&(code as u32))
        });
        if !busy || attempt == 5 {
            return Err(error);
        }
        std::thread::sleep(std::time::Duration::from_millis(delay));
        delay *= 2;
    }
    unreachable!("the last attempt returns")
}

/// Writes `text` to `path` atomically: readers see the old file or the new one, whole.
pub fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no directory"))?;
    secure_private_dir(dir)?;
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    let result = (|| {
        let mut file = private_file()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temporary)?;
        #[cfg(unix)]
        {
            let mut permissions = file.metadata()?.permissions();
            if (permissions.mode() & 0o777) != 0o600 {
                permissions.set_mode(0o600);
                file.set_permissions(permissions)?;
            }
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        replace_file(&temporary, path)?;
        // The rename itself is durable once the directory is. Windows opens no directory as a
        // file; what makes its rename durable there is unverified (docs/rewrite/PORTING.md).
        #[cfg(unix)]
        fs::File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// The writer of the session at `path` (none without a path), and the notice for the user when
/// there is none: the tabs won't be saved. A session another `sig` owns says so when it is
/// restored ([`load_session`]), so that case has no notice here. `wake` is the owner loop's,
/// for [`SessionWriter::take_failure`].
pub fn session_writer(
    path: Option<&Path>,
    wake: impl Fn() + Send + 'static,
) -> (Option<SessionWriter>, Option<String>) {
    let Some(path) = path else {
        return (None, None);
    };
    match SessionWriter::new(path.to_owned(), wake) {
        Ok(writer) => (Some(writer), None),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
            log::warn!("cannot save the session: {error}");
            (None, None)
        }
        Err(error) => {
            log::warn!("cannot save the session: {error}");
            let notice = format!("The tabs won't be saved to {}: {error}", path.display());
            (None, Some(notice))
        }
    }
}

/// Writes session snapshots on a thread of its own, the latest one only. It owns the session:
/// its thread holds the session's lock until it has written the last snapshot.
pub struct SessionWriter {
    /// The session's lock, which the thread holds too. The history's writer takes a share
    /// ([`SessionWriter::lock`]).
    lock: Arc<SessionLock>,
    sender: Option<Sender<String>>,
    thread: Option<JoinHandle<()>>,
    /// A failed write the owner has not taken yet.
    failure: Arc<Mutex<Option<String>>>,
}

impl SessionWriter {
    /// A writer to `path`, which takes the session's lock and removes the temporary files a
    /// crash left. Fails when another `sig` owns the session: this `sig` then restores it
    /// ([`load_session`] says it won't save it) and saves nothing. `wake` is called when a
    /// write failed after one that worked (or the first write failed).
    pub fn new(path: PathBuf, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let lock = Arc::new(lock_session(&path)?);
        remove_temporaries(&path);
        let (sender, receiver) = mpsc::channel::<String>();
        let failure = Arc::new(Mutex::new(None));
        let failed = Arc::clone(&failure);
        let held = Arc::clone(&lock);
        let thread = std::thread::Builder::new()
            .name("sighurt-session".into())
            .spawn(move || {
                write_latest(&path, receiver, |message| {
                    *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(message);
                    wake();
                });
                drop(held);
            })?;
        Ok(Self {
            lock,
            sender: Some(sender),
            thread: Some(thread),
            failure,
        })
    }

    /// A share of the session's lock, for the history's writer, which holds it until it has
    /// written its last snapshot. The lock is released when every share is dropped.
    pub fn lock(&self) -> Arc<SessionLock> {
        Arc::clone(&self.lock)
    }

    /// The failure to report since the last call, for the user: once when writes start
    /// failing, not again until one has worked.
    pub fn take_failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Queues `text` to be written; an older snapshot not written yet is skipped.
    pub fn save(&self, text: String) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(text);
        }
    }

    /// Writes what is queued and stops the thread.
    pub fn finish(mut self) {
        self.sender = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Writes the latest snapshot `receiver` has, until it closes. `failed` hears of the first
/// failure after a write that worked.
fn write_latest(path: &Path, receiver: Receiver<String>, failed: impl Fn(String)) {
    let mut failing = false;
    while let Ok(mut text) = receiver.recv() {
        while let Ok(newer) = receiver.try_recv() {
            text = newer;
        }
        match write_atomically(path, &text) {
            Ok(()) => failing = false,
            Err(error) => {
                log::warn!("cannot save the session to {}: {error}", path.display());
                if !failing {
                    failing = true;
                    failed(format!(
                        "The tabs can't be saved to {}: {error}",
                        path.display()
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_the_built_in_configuration_at_startup_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let env = Environment::default();
        assert_eq!(startup_config(Some(&path), &env), Ok(Config::default()));
        assert_eq!(startup_config(None, &env), Ok(Config::default()));
        // Reloaded, it keeps the configuration in use: the file may be on its way back.
        let reloaded = load_config(Some(&path), &env);
        assert!(matches!(reloaded, Err(LoadError::Other(m)) if m.ends_with("is missing.")));
    }

    #[test]
    fn a_file_that_cant_be_used_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let env = Environment::default();
        fs::write(&path, "version = 1\nbogus = 1\n").unwrap();
        let error = startup_config(Some(&path), &env).unwrap_err();
        assert!(
            error.starts_with(&format!("{}: ", path.display())),
            "{error}"
        );
        assert!(
            error.contains("bogus") && error.contains("sig did not start"),
            "{error}"
        );
        assert!(matches!(
            load_config(Some(&path), &env),
            Err(LoadError::Config(_))
        ));
        fs::write(&path, "version = 1\n").unwrap();
        assert_eq!(startup_config(Some(&path), &env), Ok(Config::default()));
    }

    /// Windows' watch reports from a thread, after a quiet moment: each change is waited for.
    #[cfg(windows)]
    #[test]
    fn the_watch_sees_the_file_written_or_replaced_and_nothing_else() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let watch = ConfigWatch::new(&path).unwrap();
        let rung = Arc::new(AtomicUsize::new(0));
        let count = rung.clone();
        watch.set_wake(move || {
            count.fetch_add(1, Ordering::AcqRel);
        });
        let seen = |watch: &ConfigWatch| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(5) {
                if watch.changed() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        fs::write(dir.path().join("other.toml"), "x").unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(!watch.changed(), "another file is not the configuration");
        assert_eq!(rung.load(Ordering::Acquire), 0);
        fs::write(&path, "version = 1\n").unwrap();
        assert!(seen(&watch), "written");
        // The flag goes up at the change, the wake rings once the directory has been quiet.
        let start = Instant::now();
        while rung.load(Ordering::Acquire) == 0 {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "the wake did not ring"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        write_atomically(&path, "version = 1\n").unwrap();
        assert!(seen(&watch), "replaced");
        fs::remove_file(&path).unwrap();
        assert!(seen(&watch), "deleted");
        drop(watch);
    }

    /// Windows' watch in a busy directory: another file written every 20 ms holds back neither
    /// the configuration's wake nor dropping the watch.
    #[cfg(windows)]
    #[test]
    fn a_busy_directory_holds_back_neither_the_wake_nor_the_end() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let watch = ConfigWatch::new(&path).unwrap();
        let rung = Arc::new(AtomicUsize::new(0));
        let count = rung.clone();
        watch.set_wake(move || {
            count.fetch_add(1, Ordering::AcqRel);
        });
        let busy = Arc::new(AtomicBool::new(true));
        let noise = {
            let (busy, other) = (busy.clone(), dir.path().join("session.toml"));
            std::thread::spawn(move || {
                let mut n = 0u64;
                while busy.load(Ordering::Acquire) {
                    let _ = fs::write(&other, n.to_string());
                    n += 1;
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
        };
        std::thread::sleep(Duration::from_millis(300));
        fs::write(&path, "version = 1\n").unwrap();
        let start = Instant::now();
        while rung.load(Ordering::Acquire) == 0 {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "the wake did not ring while another file kept changing"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(watch.changed());
        // A storm: as many writes as the disk takes, while the watch is dropped.
        let storm = {
            let (busy, dir) = (busy.clone(), dir.path().to_owned());
            std::thread::spawn(move || {
                let mut n = 0u64;
                while busy.load(Ordering::Acquire) {
                    let _ = fs::write(dir.join(format!("storm{}", n % 64)), "x");
                    n += 1;
                }
            })
        };
        std::thread::sleep(Duration::from_millis(300));
        let (dropped, done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(watch);
            let _ = dropped.send(());
        });
        let ended = done.recv_timeout(Duration::from_secs(5));
        busy.store(false, Ordering::Release);
        noise.join().unwrap();
        storm.join().unwrap();
        assert!(
            ended.is_ok(),
            "dropping the watch hung in a storm of changes"
        );
    }

    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    #[test]
    fn the_watch_sees_the_file_written_or_replaced_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let watch = ConfigWatch::new(&path).unwrap();
        // What the owner loop waits on: once `changed` has read the events, nothing is left,
        // or the loop would wake for ever (macOS's watch did, reading into an empty buffer).
        // A note may come a moment late: what comes within a second is read too.
        let quiet = |watch: &ConfigWatch| {
            use rustix::event::{poll, PollFd, PollFlags, Timespec};
            (0..20).any(|_| {
                let mut fds = [PollFd::new(watch, PollFlags::IN)];
                if poll(&mut fds, Some(&Timespec::default())).unwrap() == 0 {
                    return true;
                }
                watch.changed();
                std::thread::sleep(std::time::Duration::from_millis(50));
                false
            })
        };
        assert!(!watch.changed());
        fs::write(dir.path().join("other.toml"), "x").unwrap();
        assert!(!watch.changed());
        assert!(quiet(&watch), "events left after another file");
        fs::write(&path, "version = 1\n").unwrap();
        assert!(watch.changed());
        assert!(quiet(&watch), "events left after a write");
        write_atomically(&path, "version = 1\n").unwrap();
        assert!(watch.changed());
        fs::remove_file(&path).unwrap();
        assert!(watch.changed());
        assert!(quiet(&watch), "events left after a removal");
    }

    /// The access list keeps another user out, tried as one: on GitHub's runners only (the test
    /// adds a local user, logs on as it and removes it), in a directory under `C:\` that any user
    /// may read, beside a file there that the other user can read.
    #[cfg(windows)]
    #[test]
    fn another_user_cannot_read_a_private_directory() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::Security::{
            ImpersonateLoggedOnUser, LogonUserW, RevertToSelf, LOGON32_LOGON_NETWORK,
            LOGON32_PROVIDER_DEFAULT,
        };
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            eprintln!(
                "skipped: this test adds a Windows user, so it runs only on GitHub's runners"
            );
            return;
        }
        let wide = |text: &str| -> Vec<u16> {
            std::ffi::OsStr::new(text)
                .encode_wide()
                .chain([0])
                .collect()
        };
        let user = format!("sigacl{}", std::process::id() % 100_000);
        // At most 14 characters, or `net user` asks whether to go on.
        let password = "Sig-acl-T-1937";
        let net = |args: &[&str]| {
            std::process::Command::new("net")
                .args(args)
                .output()
                .unwrap()
        };
        let added = net(&["user", &user, password, "/add", "/y"]);
        assert!(added.status.success(), "net user /add: {added:?}");
        let root = std::path::PathBuf::from(format!("C:\\sig-acl-{}", std::process::id()));
        let private = root.join("private");
        fs::create_dir_all(&root).unwrap();
        secure_private_dir(&private).unwrap();
        fs::write(private.join("history.toml"), "secret").unwrap();
        fs::write(root.join("open.txt"), "open").unwrap();
        let mut token = std::ptr::null_mut();
        // SAFETY: NUL-terminated strings and a valid out pointer.
        let logged_on = unsafe {
            LogonUserW(
                wide(&user).as_ptr(),
                wide(".").as_ptr(),
                wide(password).as_ptr(),
                LOGON32_LOGON_NETWORK,
                LOGON32_PROVIDER_DEFAULT,
                &mut token,
            )
        };
        let logon_error = std::io::Error::last_os_error();
        let (open, secret) = if logged_on != 0 {
            // SAFETY: the token just returned; this thread only, reverted at once.
            unsafe { ImpersonateLoggedOnUser(token) };
            let open = fs::read_to_string(root.join("open.txt"));
            let secret = fs::read_to_string(private.join("history.toml"));
            // SAFETY: as above.
            unsafe {
                RevertToSelf();
                CloseHandle(token);
            }
            (Some(open), Some(secret))
        } else {
            (None, None)
        };
        let _ = net(&["user", &user, "/delete"]);
        let _ = fs::remove_dir_all(&root);
        assert_ne!(logged_on, 0, "LogonUserW: {logon_error}");
        let open = open.unwrap();
        assert_eq!(
            open.as_deref().ok(),
            Some("open"),
            "the other user reads a shared file"
        );
        let secret = secret.unwrap();
        assert_eq!(
            secret.as_ref().map_err(io::Error::kind).err(),
            Some(io::ErrorKind::PermissionDenied),
            "the other user read the private file: {secret:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_fresh_private_directory_has_a_protected_list_of_two_and_files_replace() {
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows_sys::Win32::Security::{
            AclSizeInformation, GetAclInformation, GetSecurityDescriptorControl,
            ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION, SE_DACL_PROTECTED,
        };

        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("private");
        secure_private_dir(&dir).unwrap();
        let name = windows_acl::wide(&dir);
        let mut acl = std::ptr::null_mut();
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: NUL-terminated name and valid out pointers.
        let status = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut acl,
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(status, 0);
        let (mut control, mut revision) = (0u16, 0u32);
        // SAFETY: the descriptor was just returned.
        assert_ne!(
            unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) },
            0
        );
        assert_ne!(control & SE_DACL_PROTECTED, 0, "the list is not protected");
        let mut size = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        // SAFETY: `size` is the structure this class fills in.
        assert_ne!(
            unsafe {
                GetAclInformation(
                    acl,
                    std::ptr::from_mut(&mut size).cast(),
                    std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                    AclSizeInformation,
                )
            },
            0
        );
        assert_eq!(size.AceCount, 2);
        // SAFETY: allocated by GetNamedSecurityInfoW.
        unsafe { LocalFree(descriptor) };

        assert!(windows_acl::is_owner_only(&dir).unwrap());

        let path = dir.join("session.toml");
        write_atomically(&path, "one").unwrap();
        write_atomically(&path, "two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(names(&dir), ["session.toml"]);
        // The file replaced into place took the directory's list (finding 3 of review C).
        assert!(windows_acl::only_owner_in(&path).unwrap());

        // An existing directory, with the temporary directory's inherited list (the user,
        // SYSTEM and the administrators), is made private too, and so is what is written in it.
        let existing = parent.path().join("existing");
        fs::create_dir(&existing).unwrap();
        assert!(!windows_acl::is_owner_only(&existing).unwrap());
        let path = existing.join("history.toml");
        write_atomically(&path, "visits").unwrap();
        assert!(windows_acl::is_owner_only(&existing).unwrap());
        assert!(windows_acl::only_owner_in(&path).unwrap());
    }

    #[test]
    fn sessions_are_written_whole_and_the_latest_wins() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("session.toml");
        let writer = SessionWriter::new(path.clone(), || {}).unwrap();
        let text = |n: usize| {
            Session {
                version: sighurt_core::session::VERSION,
                active: 0,
                tabs: Vec::new(),
                notices: Vec::new(),
            }
            .to_text()
                + &"#\n".repeat(n)
        };
        for n in 0..50 {
            writer.save(text(n));
        }
        writer.finish();
        assert_eq!(fs::read_to_string(&path).unwrap(), text(49));
        assert_eq!(load_session(&path).unwrap().unwrap().tabs.len(), 0);
        // Only the session and its lock are left in the directory: no temporary file.
        assert_eq!(
            names(path.parent().unwrap()),
            ["session.lock", "session.toml"]
        );
        assert_eq!(load_session(&dir.path().join("none")), Ok(None));
    }

    #[test]
    fn a_session_that_cant_be_read_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        for text in ["version = 7\n", "not toml ["] {
            fs::write(&path, text).unwrap();
            let error = load_session(&path).unwrap_err();
            assert!(error.contains("It is kept as"), "{error}");
            assert!(!path.exists());
        }
        let kept = names(dir.path());
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert!(kept
            .iter()
            .all(|name| name.starts_with("session.toml.broken-")));
        let contents: Vec<_> = kept
            .iter()
            .map(|name| fs::read_to_string(dir.path().join(name)).unwrap())
            .collect();
        assert!(
            contents.contains(&"version = 7\n".to_owned()),
            "{contents:?}"
        );
        // A damaged tab doesn't make the file unreadable.
        fs::write(&path, "version = 1\nactive = 0\n[[tabs]]\nzoom = \"x\"\n").unwrap();
        let session = load_session(&path).unwrap().unwrap();
        assert_eq!((session.tabs.len(), session.notices.len()), (0, 1));
        assert!(path.exists());
    }

    #[test]
    fn one_sig_owns_the_session_and_the_other_only_restores_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        // What a sig that crashed while writing left.
        fs::write(dir.path().join("session.toml.4242.tmp"), "tabs").unwrap();
        fs::write(dir.path().join("session.toml.x.tmp"), "not ours").unwrap();
        let owner = SessionWriter::new(path.clone(), || {}).unwrap();
        assert_eq!(
            names(dir.path()),
            ["session.lock", "session.toml.x.tmp"],
            "the temporary file is gone"
        );
        owner.save(empty_session());
        // The lock is per open file, so a second writer in this process stands for another sig.
        let error = SessionWriter::new(path.clone(), || {}).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        owner.finish();
        let session = load_session(&path).unwrap().unwrap();
        assert_eq!(session.notices, [NOT_SAVED]);
        // Broken or not, the file is the owner's: it stays.
        fs::write(&path, "not toml [").unwrap();
        assert!(load_session(&path).is_err());
        assert!(path.exists());
        // The owner let go when it finished: now this one owns the session. A program another
        // test of this binary forks (the pty tests) holds every descriptor of the process, the
        // lock's too, from its fork to its exec: the lock can stay taken for that moment.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let writer = loop {
            match SessionWriter::new(path.clone(), || {}) {
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                other => break other.unwrap(),
            }
        };
        writer.finish();
        let error = load_session(&path).unwrap_err();
        assert!(error.contains("It is kept as"), "{error}");
    }

    /// A child another thread forks while the session is held shares the lock's open file
    /// until it execs (its spawn returns only then); the session is still free the moment its
    /// writer is done.
    #[cfg(unix)]
    #[test]
    fn the_session_is_free_once_finished_while_a_forked_child_has_not_execd() {
        use std::os::unix::process::CommandExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        let writer = SessionWriter::new(path.clone(), || {}).unwrap();
        let spawning = std::thread::spawn(|| {
            let mut child = std::process::Command::new("true");
            // SAFETY: usleep is async-signal-safe; nothing else runs in the child before exec.
            unsafe {
                child.pre_exec(|| {
                    libc::usleep(800_000);
                    Ok(())
                });
            }
            child.spawn().unwrap().wait().unwrap();
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        writer.finish();
        SessionWriter::new(path.clone(), || {}).unwrap().finish();
        spawning.join().unwrap();
    }

    #[test]
    fn a_failed_write_is_reported_once_until_one_works_and_the_file_stays() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        let wakes = Arc::new(AtomicUsize::new(0));
        let woken = Arc::clone(&wakes);
        let writer = SessionWriter::new(path.clone(), move || {
            woken.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        let until = |done: &dyn Fn() -> bool| {
            for _ in 0..500 {
                if done() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("timed out");
        };
        // A directory where the file goes: renaming over it fails.
        fs::create_dir_all(path.join("x")).unwrap();
        writer.save(empty_session());
        until(&|| wakes.load(Ordering::SeqCst) == 1);
        let failure = writer.take_failure().unwrap();
        assert!(
            failure.starts_with(&format!("The tabs can't be saved to {}: ", path.display())),
            "{failure}"
        );
        assert_eq!(writer.take_failure(), None, "taken");
        writer.save(empty_session());
        fs::remove_dir_all(&path).unwrap();
        writer.save(empty_session());
        until(&|| path.is_file());
        assert_eq!(
            wakes.load(Ordering::SeqCst),
            1,
            "a failure goes on unreported"
        );
        // A save still queued may write the file once more before the directory is there.
        until(&|| {
            let _ = fs::remove_file(&path);
            fs::create_dir_all(path.join("x")).is_ok()
        });
        writer.save(empty_session());
        writer.finish();
        assert_eq!(
            wakes.load(Ordering::SeqCst),
            2,
            "failing again after a write that worked is reported"
        );
        assert!(path.join("x").is_dir(), "what was there stays");
        assert_eq!(
            names(dir.path()),
            ["session.lock", "session.toml"],
            "no temporary file"
        );
    }

    fn empty_session() -> String {
        Session {
            version: sighurt_core::session::VERSION,
            active: 0,
            tabs: Vec::new(),
            notices: Vec::new(),
        }
        .to_text()
    }

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    #[test]
    fn private_directories_are_0700_and_session_files_are_0600() {
        let root = tempfile::tempdir().unwrap();
        let parent = root.path().join("share");
        fs::create_dir(&parent).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
        let dir = parent.join("sighurt");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();

        secure_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700, "a wider directory is tightened");
        assert_eq!(mode(&parent), 0o755, "a shared parent is not chmodded");
        secure_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);

        let fresh = parent.join("fresh");
        secure_private_dir(&fresh).unwrap();
        assert_eq!(mode(&fresh), 0o700, "a new directory is created private");
        assert_eq!(mode(&parent), 0o755);

        let path = dir.join("session.toml");
        write_atomically(&path, "version = 1\n").unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&parent), 0o755);
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }
}
