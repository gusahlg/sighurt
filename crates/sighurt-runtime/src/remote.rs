//! Addresses from other programs: `sig --tab ADDRESS...` hands them to the `sig` that is
//! already running, which opens them as tabs (`BrowserEvent::Opened`).
//!
//! The running `sig` is the one that holds `session.lock` (`persistence`). It binds a Unix
//! socket, `sig.sock`, beside that lock, after it holds it, so replacing a stale file left by a
//! crash cannot race another holder. A `sig` without the lock listens to nothing. The socket
//! takes addresses and nothing else: it is not a command channel. It is mode 0600 and each
//! peer's user id is checked (`SO_PEERCRED`, Linux; elsewhere the mode and the directory's
//! mode 0700 are what keep others out).
//!
//! The protocol is one request per connection, in UTF-8 lines: `sig-tab 1`, then up to
//! [`MAX_ADDRESSES`] lines `open <address>` (at most [`MAX_ADDRESS`] bytes each, no control
//! characters), then optionally one `token <xdg-activation-token>` (at most [`MAX_TOKEN`] bytes
//! of printable ASCII). The client then shuts down its writing side; the answer is `ok\n` or
//! `no <reason>\n`. A request is at most [`MAX_REQUEST`] bytes and must arrive within
//! [`SERVE_TIME`]; at most [`MAX_CONNECTIONS`] connections are served at once and more are
//! closed; at most [`MAX_PENDING`] requests wait for the owner.
//!
//! The accept thread blocks in `accept`: no timer. It only queues requests and calls the wake
//! the owner loop gave; [`Listener::take`] hands them over on the owner thread, where the
//! session turns each into one event. [`Listener::shutdown`] (and drop) sets a flag, connects
//! to the socket to wake `accept`, joins the thread and removes the file.
//!
//! The client half ([`send`], [`socket_path`]) is what `sig --tab` runs before anything else
//! starts. There is no listener and no client on other systems than Unix: [`send`] says so.
//!
//! Owns: the socket, its protocol and its threads. Must not own: what a request does (the
//! core's tab policy), the flag's parsing (`main`), or the window's attention (the frontend's).

use std::path::{Path, PathBuf};

/// Addresses in one request.
pub const MAX_ADDRESSES: usize = 16;
/// Bytes of one address.
pub const MAX_ADDRESS: usize = 8 * 1024;
/// Bytes of an activation token.
pub const MAX_TOKEN: usize = 256;
/// Bytes of a whole request.
pub const MAX_REQUEST: usize = 64 * 1024;
/// Connections served at once.
pub const MAX_CONNECTIONS: usize = 4;
/// Requests accepted and not yet taken by the owner.
pub const MAX_PENDING: usize = 16;
/// How long a client has to send its request.
pub const SERVE_TIME: std::time::Duration = std::time::Duration::from_secs(2);
/// How long `sig --tab` spends in all: connecting, writing and waiting for the answer.
pub const CLIENT_TIME: std::time::Duration = std::time::Duration::from_secs(3);

/// The first line of every request.
const HEADER: &str = "sig-tab 1";

/// What a client asked: addresses to open (none opens one new tab) and the token its desktop
/// gave it to ask the compositor for attention.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// Each as given by the other program.
    pub addresses: Vec<String>,
    /// An `xdg_activation_v1` token, if the client had one.
    pub token: Option<String>,
}

/// Reads a request. The error is the reason the answer gives: one line of ASCII.
pub fn parse(bytes: &[u8]) -> Result<Request, String> {
    if bytes.len() > MAX_REQUEST {
        return Err("request too large".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8".to_owned())?;
    let mut lines = text.strip_suffix('\n').unwrap_or(text).split('\n');
    if lines.next() != Some(HEADER) {
        return Err("expected sig-tab 1".into());
    }
    let mut request = Request {
        addresses: Vec::new(),
        token: None,
    };
    for line in lines {
        if request.token.is_some() {
            return Err("nothing follows the token".into());
        }
        if let Some(address) = line.strip_prefix("open ") {
            if request.addresses.len() == MAX_ADDRESSES {
                return Err("too many addresses".into());
            }
            if address.is_empty() || address.len() > MAX_ADDRESS {
                return Err("bad address length".into());
            }
            if address.chars().any(char::is_control) {
                return Err("control character in an address".into());
            }
            request.addresses.push(address.to_owned());
        } else if let Some(token) = line.strip_prefix("token ") {
            if token.is_empty() || token.len() > MAX_TOKEN {
                return Err("bad token length".into());
            }
            if !token.bytes().all(|b| b.is_ascii_graphic()) {
                return Err("bad token".into());
            }
            request.token = Some(token.to_owned());
        } else {
            return Err("unknown line".into());
        }
    }
    Ok(request)
}

/// The bytes of a request, or why it cannot be one: the client then starts `sig` itself.
pub fn encode(addresses: &[String], token: Option<&str>) -> Result<Vec<u8>, String> {
    let mut text = format!("{HEADER}\n");
    for address in addresses {
        text.push_str("open ");
        text.push_str(address);
        text.push('\n');
    }
    if let Some(token) = token {
        text.push_str("token ");
        text.push_str(token);
        text.push('\n');
    }
    parse(text.as_bytes())?;
    Ok(text.into_bytes())
}

/// The socket of the session at `session` (`session.toml`): `sig.sock` beside it.
pub fn socket_for(session: &Path) -> PathBuf {
    session.with_file_name("sig.sock")
}

/// The socket of the state directory this run would use. Computes the path only: nothing is
/// created or secured.
pub fn socket_path() -> Option<PathBuf> {
    dirs::state_dir()
        .or_else(dirs::data_dir)
        .map(|d| d.join("sighurt").join("sig.sock"))
}

#[cfg(unix)]
pub use unix::{send, Listener};

/// Nothing listens off Unix: it never binds and never has a request.
#[cfg(not(unix))]
#[derive(Debug)]
pub struct Listener(());

#[cfg(not(unix))]
impl Listener {
    /// Always an error: there is no listener on this system.
    pub fn bind(_: &Path, _: std::sync::Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        Err("--tab is not available on this system".into())
    }

    /// Nothing ever arrives.
    pub fn take(&self) -> Vec<Request> {
        Vec::new()
    }

    /// Nothing to end.
    pub fn shutdown(&mut self) {}
}

/// `sig --tab` needs Unix sockets.
#[cfg(not(unix))]
pub fn send(_: &Path, _: &[String], _: Option<&str>) -> Result<(), String> {
    Err("--tab is not available on this system".into())
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::collections::VecDeque;
    use std::io::{Read, Write};
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    struct Shared {
        queue: Mutex<VecDeque<Request>>,
        stop: AtomicBool,
        live: AtomicUsize,
        wake: Arc<dyn Fn() + Send + Sync>,
    }

    /// The bound socket and the thread that accepts on it.
    pub struct Listener {
        path: PathBuf,
        shared: Arc<Shared>,
        thread: Option<JoinHandle<()>>,
    }

    impl std::fmt::Debug for Listener {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Listener")
                .field("path", &self.path)
                .finish_non_exhaustive()
        }
    }

    impl Listener {
        /// Binds `path` (the caller holds the session lock: an old socket file there is a
        /// dead sig's and is replaced) and starts accepting. `wake` is called, from the
        /// accept thread's connections, when a request is waiting. The error says why there
        /// is no listener.
        pub fn bind(path: &Path, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
            if path.as_os_str().as_bytes().len() >= 108 {
                return Err("its path is too long for a socket".into());
            }
            match std::fs::symlink_metadata(path) {
                Ok(meta) if meta.file_type().is_socket() => {
                    std::fs::remove_file(path).map_err(|e| e.to_string())?;
                }
                Ok(_) => return Err("something else is at its path".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
            let listener = UnixListener::bind(path).map_err(|e| e.to_string())?;
            if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
                let _ = std::fs::remove_file(path);
                return Err(e.to_string());
            }
            let shared = Arc::new(Shared {
                queue: Mutex::new(VecDeque::new()),
                stop: AtomicBool::new(false),
                live: AtomicUsize::new(0),
                wake,
            });
            let accepting = Arc::clone(&shared);
            let thread = std::thread::Builder::new()
                .name("sighurt-remote".into())
                .spawn(move || accept(listener, accepting))
                .map_err(|e| {
                    let _ = std::fs::remove_file(path);
                    e.to_string()
                })?;
            Ok(Self {
                path: path.to_owned(),
                shared,
                thread: Some(thread),
            })
        }

        /// The requests that arrived since the last call, oldest first.
        pub fn take(&self) -> Vec<Request> {
            let mut queue = self
                .shared
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            queue.drain(..).collect()
        }

        /// Ends the accept thread and removes the socket file. Idempotent.
        pub fn shutdown(&mut self) {
            let Some(thread) = self.thread.take() else {
                return;
            };
            self.shared.stop.store(true, Ordering::Release);
            // `accept` blocks: a connection of our own wakes it.
            let _ = UnixStream::connect(&self.path);
            let _ = thread.join();
            let _ = std::fs::remove_file(&self.path);
        }
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn accept(listener: UnixListener, shared: Arc<Shared>) {
        for incoming in listener.incoming() {
            if shared.stop.load(Ordering::Acquire) {
                break;
            }
            let stream = match incoming {
                Ok(stream) => stream,
                Err(_) => {
                    // Out of descriptors or the like: do not spin.
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
            };
            if shared.live.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                shared.live.fetch_sub(1, Ordering::AcqRel);
                continue;
            }
            let serving = Arc::clone(&shared);
            let spawned = std::thread::Builder::new()
                .name("sighurt-remote-conn".into())
                .spawn(move || {
                    serve(stream, &serving);
                    serving.live.fetch_sub(1, Ordering::AcqRel);
                });
            if spawned.is_err() {
                shared.live.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    fn serve(mut stream: UnixStream, shared: &Shared) {
        let answer = match read_request(&mut stream) {
            Ok(bytes) => match parse(&bytes) {
                Ok(request) => {
                    let mut queue = shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
                    if shared.stop.load(Ordering::Acquire) {
                        "no shutting down\n".to_owned()
                    } else if queue.len() >= MAX_PENDING {
                        "no busy\n".to_owned()
                    } else {
                        queue.push_back(request);
                        drop(queue);
                        (shared.wake)();
                        "ok\n".to_owned()
                    }
                }
                Err(reason) => format!("no {reason}\n"),
            },
            Err(reason) => format!("no {reason}\n"),
        };
        let _ = stream.set_write_timeout(Some(SERVE_TIME));
        let _ = stream.write_all(answer.as_bytes());
    }

    /// The peer's request: at most [`MAX_REQUEST`] bytes, up to the end of its writing side,
    /// within [`SERVE_TIME`], from a process of this user.
    fn read_request(stream: &mut UnixStream) -> Result<Vec<u8>, String> {
        if !same_user(stream) {
            return Err("not your socket".into());
        }
        let deadline = Instant::now() + SERVE_TIME;
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let left = deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
                .ok_or("timed out")?;
            stream
                .set_read_timeout(Some(left))
                .map_err(|e| e.to_string())?;
            match stream.read(&mut chunk) {
                Ok(0) => return Ok(bytes),
                Ok(n) => {
                    bytes.extend_from_slice(&chunk[..n]);
                    if bytes.len() > MAX_REQUEST {
                        return Err("request too large".into());
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Err("timed out".into())
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    /// Whether the peer is this user's. Where the system does not say, the socket's mode is
    /// what keeps others out.
    #[cfg(target_os = "linux")]
    fn same_user(stream: &UnixStream) -> bool {
        use std::os::fd::AsRawFd;
        let mut cred = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: `cred` and `len` are valid for the call and `len` is its size.
        let status = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        };
        // SAFETY: `geteuid` has no preconditions.
        status == 0 && cred.uid == unsafe { libc::geteuid() }
    }

    #[cfg(not(target_os = "linux"))]
    fn same_user(_: &UnixStream) -> bool {
        true
    }

    /// Hands `addresses` (and `token`) to the `sig` listening on `socket`, within
    /// [`CLIENT_TIME`]. `Ok` means it answered `ok`; anything else, the reason, and the caller
    /// starts `sig` itself. Starts no thread.
    pub fn send(socket: &Path, addresses: &[String], token: Option<&str>) -> Result<(), String> {
        let request = encode(addresses, token)?;
        let deadline = Instant::now() + CLIENT_TIME;
        let mut stream = connect(socket)?;
        let left = |deadline: Instant| {
            deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
                .ok_or_else(|| "timed out".to_owned())
        };
        stream
            .set_write_timeout(Some(left(deadline)?))
            .map_err(|e| e.to_string())?;
        stream.write_all(&request).map_err(|e| e.to_string())?;
        stream
            .shutdown(std::net::Shutdown::Write)
            .map_err(|e| e.to_string())?;
        let mut answer = Vec::new();
        let mut chunk = [0u8; 256];
        loop {
            stream
                .set_read_timeout(Some(left(deadline)?))
                .map_err(|e| e.to_string())?;
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    answer.extend_from_slice(&chunk[..n]);
                    if answer.len() > 1024 {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        match answer.as_slice() {
            b"ok\n" => Ok(()),
            other => Err(String::from_utf8_lossy(other).trim().to_owned()),
        }
    }

    /// A connection that never blocks: a socket nobody accepts on (a full backlog) is
    /// `EAGAIN`, an error like any other.
    fn connect(socket: &Path) -> Result<UnixStream, String> {
        let bytes = socket.as_os_str().as_bytes();
        // SAFETY: an all-zero `sockaddr_un` is a valid value.
        let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        if bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
            return Err("the socket's path is too long".into());
        }
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        for (to, from) in addr.sun_path.iter_mut().zip(bytes) {
            *to = *from as libc::c_char;
        }
        // SAFETY: plain system calls; the descriptor is owned by `OwnedFd` at once.
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // SAFETY: `fd` is a new descriptor nothing else owns.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let raw = std::os::fd::AsRawFd::as_raw_fd(&fd);
        // SAFETY: `fcntl` on the descriptor just made. (Not `SOCK_NONBLOCK` and
        // `SOCK_CLOEXEC`: macOS has neither. Nothing forks between.)
        let set = unsafe {
            let flags = libc::fcntl(raw, libc::F_GETFL);
            libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) == 0
                && flags >= 0
                && libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
        };
        if !set {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // SAFETY: `addr` is a valid `sockaddr_un` of the size given.
        let status = unsafe {
            libc::connect(
                raw,
                (&addr as *const libc::sockaddr_un).cast(),
                std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
            )
        };
        if status != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let stream = UnixStream::from(fd);
        stream.set_nonblocking(false).map_err(|e| e.to_string())?;
        Ok(stream)
    }
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "remote_fuzz.rs"]
mod fuzz_tests;
