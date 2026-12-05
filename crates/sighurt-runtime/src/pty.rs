//! The programs of `sig://terminal` (the user's shell) and `sig://config` (the user's editor on
//! the configuration file): opening a pseudo-terminal, starting the program on its slave side,
//! ending and reaping it.
//!
//! The core has authorised a `PtyOpen` (the page's grant for that program, its page's setting,
//! a deliberate action in the shown page, the limits) before anything here runs. [`exec`]
//! builds what runs from a closed choice ([`PtyProgram`]): the guest never names a program, an
//! argument, a directory or a variable. The editor is [`editor`]'s choice, made before the fork;
//! a missing configuration directory is made first ([`prepare`]), and the end of an editor is
//! reported as such ([`Ptys::ended`]), for the session to read the file again. [`Ptys::open`] opens the pty with its size
//! set, starts the program as the leader of a new session with the slave as its controlling
//! terminal, and hands the master to the Wasm engine under a new [`PtySession`], which the
//! answer carries; nothing here keeps a copy of it. Every descriptor is close-on-exec from its creation, so no other child of
//! `sig` inherits a master or a slave (on macOS the master is opened as `/dev/ptmx` with
//! `O_CLOEXEC`, which `posix_openpt` does not take, and the watch is a kqueue, which no child
//! inherits).
//!
//! Each program has a watcher thread that holds the unreaped child and a watch of its exit (a
//! pidfd on Linux, a kqueue `EVFILT_PROC`/`NOTE_EXIT` on macOS: [`exit_watch`]). Cancelling
//! ([`Ptys::cancel`]; closing the tab, navigating away, reloading, quitting) wakes it: SIGHUP and
//! SIGCONT to the program's process group, SIGKILL to the group after [`GRACE`], and the program
//! reaped. Signals go out only while the program is unreaped, so its pid, which is also its
//! group's id, cannot have been reused. The program's own exit is reaped the same way. Either
//! way [`Ptys::ended`] reports the end, and the session answers the request a second time
//! (`ServiceReply::PtyEnded`), which ends the core's record of it.
//!
//! What is guaranteed: the program `sig` started is signalled and reaped; no zombie and no child
//! of `sig` remains. What is best effort, as in any terminal: jobs the shell put in process
//! groups of their own, programs that ignore SIGHUP after `disown`, and detached sessions get the
//! kernel's hang-up when the terminal closes and may survive it.
//!
//! The child inherits nothing it was not given: descriptors 0 to 2 (the slave), an empty signal
//! mask, default dispositions, and `sig`'s environment without what `sig` itself set and without
//! the variables that describe the terminal `sig` was started from ([`scrubbed`]).
//!
//! Owns: the child processes until they are reaped. Must not own: the master's bytes (the Wasm
//! engine's `pty` module carries them), the policy (the core's), or what the page shows.

// Without the Wasm engine nothing can take a terminal, so `Ptys::open` refuses and the rest is
// reached only by the tests, which run it in every build.
#![cfg_attr(not(feature = "engine-wasm"), allow(dead_code))]

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{Pid, Signal};
use rustix::termios::{InputModes, OptionalActions, Winsize};
use sighurt_api::ids::{PtySession, RequestId};
use sighurt_api::services::{PtyProgram, ServiceError, ServiceReply, ServiceResult};

/// Whether this build starts programs on this system: it does here (`pty_unsupported.rs` is the
/// module that does not).
pub const RUNS_PROGRAMS: bool = true;
/// Most programs started and not yet reaped in one process. The core holds pages to the same
/// number.
pub const MAX_SESSIONS: usize = 8;
/// How long a program's process group has after SIGHUP before it is killed.
pub const GRACE: Duration = Duration::from_secs(2);
/// How long [`Ptys::shutdown`] waits past [`GRACE`] for killed programs to be reaped before it
/// gives up on them (a process stuck in the kernel cannot die until it leaves it).
const REAP_WAIT: Duration = Duration::from_secs(1);
/// The editors looked for on `PATH`, in order, when neither the configuration nor `VISUAL` or
/// `EDITOR` names one.
pub const EDITORS: [&str; 4] = ["nvim", "vim", "vi", "nano"];
/// What `sig://config` says when it has no editor.
pub const NO_EDITOR: &str = "No editor found: set [pages.config] editor, or $VISUAL or $EDITOR, \
                             or install nvim, vim, vi or nano in a directory of PATH (only \
                             absolute ones are searched).";
/// The shell when neither the configuration nor `SHELL` names one.
const SHELL: &str = "/bin/sh";

/// What a program is started with, from the configuration and the session's paths.
#[derive(Clone, Copy, Debug)]
pub struct Launch<'a> {
    /// `[pages.terminal] command`, if set: the shell to run instead of `$SHELL`.
    pub command: Option<&'a str>,
    /// `[pages.config] editor`, if set: the editor to run instead of `$VISUAL` and the rest.
    pub editor: Option<&'a str>,
    /// The configuration file, for [`PtyProgram::EditConfig`].
    pub config: Option<&'a Path>,
}

/// Where the editor [`editor`] found comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorFrom {
    /// `[pages.config] editor`.
    Setting,
    /// `$VISUAL`.
    Visual,
    /// `$EDITOR`.
    Editor,
    /// The first of [`EDITORS`] on `PATH`.
    Path,
}

impl EditorFrom {
    /// Its name in `PageInfo::Editor`'s `from` record.
    pub fn name(self) -> &'static str {
        match self {
            Self::Setting => "setting",
            Self::Visual => "VISUAL",
            Self::Editor => "EDITOR",
            Self::Path => "PATH",
        }
    }
}

/// The editor `sig://config` runs, without the file: `setting` (`[pages.config] editor`), else
/// `$VISUAL`, else `$EDITOR`, each split at white space with no shell and no quoting; else the
/// full path of the first of [`EDITORS`] found as an executable file in a directory of
/// `$PATH`. `None` when there is none. `vars` is `sig`'s environment.
///
/// Only absolute `PATH` directories are searched: a relative entry, and an empty one (which a
/// shell takes as the current directory), are skipped, never resolved. `sig`'s current
/// directory is wherever it was started, and the program found gets all the user's rights, so a
/// file that happens to be named `nvim` there must not become the editor. With `PATH=.` no
/// editor is found, and [`NO_EDITOR`] says only absolute directories are searched.
pub fn editor(
    setting: Option<&str>,
    vars: &[(OsString, OsString)],
) -> Option<(Vec<OsString>, EditorFrom)> {
    let var = |name: &str| {
        vars.iter()
            .find(|(key, value)| key == name && !value.is_empty())
            .map(|(_, value)| value.clone())
    };
    let words = |line: &OsStr| -> Option<Vec<OsString>> {
        let words: Vec<_> = line
            .to_string_lossy()
            .split_whitespace()
            .map(OsString::from)
            .collect();
        (!words.is_empty()).then_some(words)
    };
    let named = [
        (setting.map(OsString::from), EditorFrom::Setting),
        (var("VISUAL"), EditorFrom::Visual),
        (var("EDITOR"), EditorFrom::Editor),
    ];
    if let Some(found) = named
        .into_iter()
        .find_map(|(line, from)| Some((words(&line?)?, from)))
    {
        return Some(found);
    }
    let path = var("PATH")?;
    EDITORS.iter().find_map(|name| {
        on_path(OsStr::new(name), &path).map(|file| (vec![file.into_os_string()], EditorFrom::Path))
    })
}

/// The executable file called `name` in the first absolute directory of `path` (a `PATH`) that
/// has one. Never the current directory, nor one relative to it (see [`editor`]).
pub(crate) fn on_path(name: &OsStr, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| is_executable(file))
}

fn is_executable(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Makes ready what `program` needs before it starts: for the editor, the configuration's
/// directory, created (mode 0700) when it is missing. The file itself is the editor's to make.
pub fn prepare(program: PtyProgram, launch: Launch<'_>) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    let Some(dir) = launch
        .config
        .filter(|_| program == PtyProgram::EditConfig)
        .and_then(Path::parent)
        .filter(|dir| !dir.as_os_str().is_empty() && !dir.exists())
    else {
        return Ok(());
    };
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))
}

/// A program ready to start: its argument vector, working directory and whole environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exec {
    /// Never empty: [`exec`] makes sure of it.
    pub argv: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
}

/// What runs for `program`. `launch.command` is split at white space with no shell and no
/// quoting; the editor is [`editor`]'s, with the configuration file as an argument of its own;
/// `vars` is `sig`'s environment. A program named without a directory is found in the absolute
/// directories of `PATH`, or the launch fails saying so. The working directory is `HOME` (`/` without one), and the
/// directory of the configuration file for `EditConfig`, which fails without a file or an
/// editor.
pub fn exec(
    program: PtyProgram,
    launch: Launch<'_>,
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Result<Exec, String> {
    let vars: Vec<_> = vars.into_iter().collect();
    let var = |name: &str| {
        vars.iter()
            .find(|(key, value)| key == name && !value.is_empty())
            .map(|(_, value)| value.clone())
    };
    let words = |line: &OsStr| -> Vec<OsString> {
        line.to_string_lossy()
            .split_whitespace()
            .map(OsString::from)
            .collect()
    };
    let home = var("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let (argv, cwd) = match program {
        PtyProgram::Shell => {
            let configured = launch.command.map(|line| words(OsStr::new(line)));
            let argv = configured
                .filter(|argv| !argv.is_empty())
                .or_else(|| var("SHELL").map(|shell| vec![shell]))
                .unwrap_or_else(|| vec![SHELL.into()]);
            (argv, home)
        }
        PtyProgram::EditConfig => {
            let config = launch
                .config
                .ok_or("this build has no configuration file")?;
            let (mut argv, _) = editor(launch.editor, &vars).ok_or(NO_EDITOR)?;
            argv.push(config.as_os_str().to_owned());
            let cwd = config
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .map_or(home, Path::to_path_buf);
            (argv, cwd)
        }
    };
    // A program named without a directory is looked up here, by the rule of `editor`: left to
    // the child's `execvp`, a relative or empty `PATH` entry would be searched too.
    let mut argv = argv;
    if !argv[0].as_encoded_bytes().contains(&b'/') {
        let found = var("PATH").and_then(|path| on_path(&argv[0], &path));
        argv[0] = found
            .ok_or_else(|| {
                format!(
                    "{} is not in a directory of PATH (only absolute ones are searched).",
                    argv[0].to_string_lossy()
                )
            })?
            .into_os_string();
    }
    Ok(Exec {
        argv,
        cwd,
        env: scrubbed(vars),
    })
}

/// `vars` without what `sig`'s `main` set for WebKit (`JSC_*`, `WEBKIT_GST_DISABLE_GL_SINK`,
/// `WEBKIT_A11Y_BUS_ADDRESS`), `sig`'s own (`SIG_*`, `SIGHURT_*`) and what describes the
/// terminal `sig` itself may run in (tmux's, screen's, kitty's, WezTerm's, VTE's, the X window,
/// a stale size in `LINES` and `COLUMNS`, a `TERMCAP` override), with `TERM=xterm-256color` and
/// `COLORTERM=truecolor`, which is what the page's emulator is. Hygiene, not isolation: the
/// user's credentials, agent sockets and startup files stay theirs, as in any terminal.
pub fn scrubbed(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
    const PREFIXES: &[&str] = &[
        "JSC_",
        "SIG_",
        "SIGHURT_",
        "TMUX",
        "KITTY_",
        "TERM_PROGRAM",
        "WEZTERM_",
    ];
    const NAMES: &[&str] = &[
        "STY",
        "VTE_VERSION",
        "WINDOWID",
        "TERM",
        "COLORTERM",
        "WEBKIT_GST_DISABLE_GL_SINK",
        "WEBKIT_A11Y_BUS_ADDRESS",
        "WEBKIT_SKIA_ENABLE_CPU_RENDERING",
        "LINES",
        "COLUMNS",
        "TERMCAP",
    ];
    let mut env: Vec<_> = vars
        .into_iter()
        .filter(|(key, _)| {
            let key = key.to_string_lossy();
            !NAMES.contains(&&*key) && !PREFIXES.iter().any(|prefix| key.starts_with(prefix))
        })
        .collect();
    env.push(("TERM".into(), "xterm-256color".into()));
    env.push(("COLORTERM".into(), "truecolor".into()));
    env
}

/// Programs that ended and were reaped, with their exit status (`None` for a signal), for
/// [`Ptys::ended`].
type Ended = Arc<Mutex<Vec<(RequestId, Option<i32>)>>>;

/// The programs running, by the request that started each, counted against [`MAX_SESSIONS`]
/// from before the spawn until they are reaped.
pub struct Ptys {
    live: Arc<AtomicUsize>,
    sessions: HashMap<RequestId, Session>,
    /// How the programs [`Ptys::cancel`] ended will have ended, until [`Ptys::ended`] reports
    /// them: [`Ptys::shutdown`] waits for these too, or a program that ignores SIGHUP would
    /// outlive `sig`, its watcher gone before the SIGKILL.
    cancelled: HashMap<RequestId, Arc<Exit>>,
    /// What each program [`Ptys::open`] started is, until [`Ptys::ended`] reports it.
    programs: HashMap<RequestId, PtyProgram>,
    ended: Ended,
    /// Wakes the owner loop when a program has ended.
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for Ptys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ptys")
            .field("live", &self.live)
            .field("sessions", &self.sessions)
            .finish_non_exhaustive()
    }
}

impl Ptys {
    /// No programs. `wake` wakes the owner loop when a program has ended.
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            live: Arc::default(),
            sessions: HashMap::new(),
            cancelled: HashMap::new(),
            programs: HashMap::new(),
            ended: Ended::default(),
            wake,
        }
    }

    /// Starts `program` on a new terminal of `cols` by `rows` cells for `request`:
    /// `ServiceReply::Pty` with a new session, its master handed to the engine
    /// (`sighurt_engine_wasm::pty::hand_over`). Fails, having started nothing and kept nothing
    /// open, when [`MAX_SESSIONS`] programs are live, `request` has one already, the program
    /// cannot be started, or the build has no Wasm engine to take the terminal.
    pub fn open(
        &mut self,
        request: RequestId,
        program: PtyProgram,
        cols: u16,
        rows: u16,
        launch: Launch<'_>,
    ) -> ServiceResult {
        #[cfg(feature = "engine-wasm")]
        {
            let exec = exec(program, launch, std::env::vars_os()).map_err(ServiceError::Failed)?;
            prepare(program, launch).map_err(ServiceError::Failed)?;
            let deliver = sighurt_engine_wasm::pty::hand_over;
            self.open_exec(request, program, &exec, (cols, rows), deliver)
        }
        #[cfg(not(feature = "engine-wasm"))]
        {
            let _ = (request, program, cols, rows, launch);
            Err(ServiceError::Unsupported)
        }
    }

    /// [`Ptys::open`] for `program`, prepared as `exec`, on a terminal of `(cols, rows)`,
    /// giving the master to `deliver`.
    fn open_exec(
        &mut self,
        request: RequestId,
        program: PtyProgram,
        exec: &Exec,
        (cols, rows): (u16, u16),
        deliver: impl FnOnce(PtySession, OwnedFd),
    ) -> ServiceResult {
        if self.sessions.contains_key(&request) {
            return Err(ServiceError::Failed("this terminal is open already".into()));
        }
        let (master, session) = self
            .start(request, exec, cols, rows)
            .map_err(ServiceError::Failed)?;
        let pty = session.pty;
        deliver(pty, master);
        self.sessions.insert(request, session);
        self.programs.insert(request, program);
        Ok(ServiceReply::Pty(pty))
    }

    /// Ends the program `request` started, if it is one of these, without waiting: SIGHUP, then
    /// SIGKILL after [`GRACE`]. Whether it was one. Its end comes through [`Ptys::ended`].
    pub fn cancel(&mut self, request: RequestId) -> bool {
        let Some(session) = self.sessions.remove(&request) else {
            return false;
        };
        self.cancelled.insert(request, Arc::clone(&session.exit));
        true
    }

    /// The programs that ended and were reaped since the last call, with their exit status
    /// (`None` when a signal ended them) and what they were, whether they ended by themselves
    /// or were cancelled.
    pub fn ended(&mut self) -> Vec<(RequestId, Option<i32>, PtyProgram)> {
        let ended = std::mem::take(&mut *self.ended.lock().unwrap_or_else(PoisonError::into_inner));
        ended
            .into_iter()
            .map(|(request, status)| {
                self.sessions.remove(&request);
                self.cancelled.remove(&request);
                let program = self.programs.remove(&request).unwrap_or(PtyProgram::Shell);
                (request, status, program)
            })
            .collect()
    }

    /// Ends every program and waits until they are reaped, those cancelled before included, at
    /// most [`GRACE`] and a second: for quitting, before the engines shut down.
    pub fn shutdown(&mut self) {
        let exits: Vec<_> = self
            .sessions
            .drain()
            .map(|(_, session)| session.exit.clone())
            .chain(self.cancelled.drain().map(|(_, exit)| exit))
            .collect();
        let deadline = Instant::now() + GRACE + REAP_WAIT;
        for exit in exits {
            exit.wait_until(deadline);
        }
    }

    /// Programs started and not yet reaped.
    #[cfg(test)]
    fn live(&self) -> usize {
        self.live.load(Ordering::Acquire)
    }

    /// Opens a pty and starts `exec` on it, counted in [`Ptys::live`] until it is reaped, when
    /// its end is reported as `request`'s.
    fn start(
        &self,
        request: RequestId,
        exec: &Exec,
        cols: u16,
        rows: u16,
    ) -> Result<(OwnedFd, Session), String> {
        if self
            .live
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |live| {
                (live < MAX_SESSIONS).then_some(live + 1)
            })
            .is_err()
        {
            return Err(format!("{MAX_SESSIONS} terminal programs are running"));
        }
        let counted = Counted(self.live.clone());
        let failed = |err: io::Error| {
            let program = exec.argv[0].to_string_lossy();
            format!("could not start {program}: {err}")
        };
        let (master, mut child) = spawn(exec, cols, rows).map_err(failed)?;
        // The child cannot be reaped before the watcher waits for it, so its pid is its own.
        let pid = Pid::from_child(&child);
        let (exits, wake) = match exit_watch::new(&child) {
            Ok(watch) => watch,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed(err));
            }
        };
        let exit = Arc::new(Exit::default());
        let (watched, ended, owner) = (exit.clone(), self.ended.clone(), self.wake.clone());
        let watcher = std::thread::Builder::new()
            .name("sighurt-pty-watch".into())
            .spawn(move || {
                let status = watch(child, &exits);
                // The place is given back and the end recorded before the exit is told: whoever
                // waits for the exit (`Ptys::shutdown`) then finds the place free and the end
                // in `ended`.
                drop(counted);
                let mut ended = ended.lock().unwrap_or_else(PoisonError::into_inner);
                ended.push((request, status.code()));
                drop(ended);
                watched.set(status);
                owner();
            });
        if let Err(err) = watcher {
            // The closure owned the child and dropped it unreaped, so its pid is still its own:
            // kill it, though it stays a zombie until sig exits.
            let _ = rustix::process::kill_process(pid, Signal::KILL);
            return Err(format!("could not watch the program: {err}"));
        }
        let session = Session {
            _wake: wake,
            exit,
            pty: PtySession::next(),
        };
        Ok((master, session))
    }
}

/// Gives back a program's place in [`Ptys::live`] when it has been reaped.
#[derive(Debug)]
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A program the watcher thread holds. Dropping it drops `_wake`, which tells the watcher to
/// end the program, and closes the master if the engine never took it.
#[derive(Debug)]
struct Session {
    _wake: exit_watch::Dropped,
    exit: Arc<Exit>,
    pty: PtySession,
}

impl Drop for Session {
    fn drop(&mut self) {
        #[cfg(feature = "engine-wasm")]
        sighurt_engine_wasm::pty::forget(self.pty);
    }
}

/// The watcher: waits for the program to exit or for the session to be dropped; on the latter,
/// SIGHUP and SIGCONT to its process group, SIGKILL after [`GRACE`]. Then reaps it.
fn watch(mut child: Child, exits: &exit_watch::Watch) -> ExitStatus {
    let group = Pid::from_child(&child);
    let mut kill_at: Option<Instant> = None;
    let mut killed = false;
    loop {
        let timeout = kill_at
            .filter(|_| !killed)
            .map(|at| at.saturating_duration_since(Instant::now()));
        let woke = match exits.wait(kill_at.is_none(), timeout) {
            Ok(woke) => woke,
            Err(Errno::INTR) => Woke::default(),
            // Nothing to wait with: end it now.
            Err(_) => {
                kill_at = Some(Instant::now());
                Woke::default()
            }
        };
        if woke.exited {
            break;
        }
        if woke.dropped {
            let _ = rustix::process::kill_process_group(group, Signal::HUP);
            let _ = rustix::process::kill_process_group(group, Signal::CONT);
            kill_at = Some(Instant::now() + GRACE);
        }
        if !killed && kill_at.is_some_and(|at| Instant::now() >= at) {
            let _ = rustix::process::kill_process_group(group, Signal::KILL);
            // In case it left its group.
            exits.kill();
            killed = true;
        }
    }
    loop {
        match child.wait() {
            Ok(status) => return status,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            // Only ECHILD: someone else reaped it. Report it as killed.
            Err(_) => return ExitStatus::from_raw(libc::SIGKILL),
        }
    }
}

/// What a watcher's wait saw.
#[derive(Clone, Copy, Debug, Default)]
struct Woke {
    /// The program exited (it is not reaped yet).
    exited: bool,
    /// The session was dropped.
    dropped: bool,
}

/// What a watcher waits on: the program's exit, and its session dropped. On Linux a pidfd, and a
/// pipe whose write end the session holds ([`Dropped`]).
#[cfg(target_os = "linux")]
mod exit_watch {
    use std::io;
    use std::os::fd::OwnedFd;
    use std::process::Child;
    use std::time::Duration;

    use rustix::event::{PollFd, PollFlags, Timespec};
    use rustix::io::Errno;
    use rustix::pipe::PipeFlags;
    use rustix::process::{Pid, PidfdFlags, Signal};

    use super::Woke;

    pub(super) struct Watch {
        pidfd: OwnedFd,
        woken: OwnedFd,
    }

    /// The session's end of the pipe: dropping it wakes the watcher.
    #[derive(Debug)]
    pub(super) struct Dropped(#[allow(dead_code)] OwnedFd);

    /// Watches `child`, which must not have been reaped.
    pub(super) fn new(child: &Child) -> io::Result<(Watch, Dropped)> {
        let (woken, wake) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC)?;
        let pidfd = rustix::process::pidfd_open(Pid::from_child(child), PidfdFlags::empty())?;
        Ok((Watch { pidfd, woken }, Dropped(wake)))
    }

    impl Watch {
        /// Waits for the program's exit and, if `dropped`, for the session's end, at most
        /// `timeout` (`None`: as long as it takes).
        pub(super) fn wait(&self, dropped: bool, timeout: Option<Duration>) -> Result<Woke, Errno> {
            let mut fds = vec![PollFd::new(&self.pidfd, PollFlags::IN)];
            if dropped {
                fds.push(PollFd::new(&self.woken, PollFlags::IN));
            }
            let timeout = timeout.and_then(|left| Timespec::try_from(left).ok());
            rustix::event::poll(&mut fds, timeout.as_ref())?;
            Ok(Woke {
                exited: fds[0]
                    .revents()
                    .intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR),
                // The session's end of the pipe closed.
                dropped: fds.get(1).is_some_and(|fd| !fd.revents().is_empty()),
            })
        }

        /// SIGKILL to the program itself.
        pub(super) fn kill(&self) {
            let _ = rustix::process::pidfd_send_signal(&self.pidfd, Signal::KILL);
        }
    }
}

/// What a watcher waits on: the program's exit, and its session dropped. On macOS one kqueue,
/// with the program's `EVFILT_PROC`/`NOTE_EXIT` and an `EVFILT_USER` event that the session
/// triggers when it is dropped ([`Dropped`]). No child inherits a kqueue, so no program `sig`
/// starts can hold the session's end open, as one could a pipe made without `pipe2`.
#[cfg(target_os = "macos")]
mod exit_watch {
    use std::io;
    use std::os::fd::OwnedFd;
    use std::process::Child;
    use std::ptr::null_mut;
    use std::sync::Arc;
    use std::time::Duration;

    use rustix::buffer::spare_capacity;
    use rustix::event::kqueue::{
        kevent, kqueue, Event, EventFilter, EventFlags, ProcessEvents, UserDefinedFlags, UserFlags,
    };
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, WaitId, WaitIdOptions};

    use super::Woke;

    /// The `EVFILT_USER` event's identifier.
    const DROPPED: isize = 1;

    pub(super) struct Watch {
        kqueue: Arc<OwnedFd>,
        pid: Pid,
        /// The program had exited when the watch was made.
        gone: bool,
    }

    /// Triggers the watcher's `EVFILT_USER` event when dropped.
    #[derive(Debug)]
    pub(super) struct Dropped(Arc<OwnedFd>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            let trigger = user(UserFlags::TRIGGER, EventFlags::empty());
            let _ = change(&self.0, trigger);
        }
    }

    fn user(flags: UserFlags, action: EventFlags) -> Event {
        let filter = EventFilter::User {
            ident: DROPPED,
            flags,
            user_flags: UserDefinedFlags::new(0),
        };
        Event::new(filter, action, null_mut())
    }

    fn change(kqueue: &OwnedFd, event: Event) -> Result<(), Errno> {
        let mut none: Vec<Event> = Vec::new();
        // SAFETY: neither event names a descriptor.
        unsafe { kevent(kqueue, &[event], &mut none, Some(Duration::ZERO)) }.map(drop)
    }

    /// Watches `child`, which must not have been reaped.
    pub(super) fn new(child: &Child) -> io::Result<(Watch, Dropped)> {
        let kqueue = Arc::new(kqueue()?);
        let pid = Pid::from_child(child);
        change(
            &kqueue,
            user(UserFlags::empty(), EventFlags::ADD | EventFlags::CLEAR),
        )?;
        let exit = Event::new(
            EventFilter::Proc {
                pid,
                flags: ProcessEvents::EXIT,
            },
            EventFlags::ADD | EventFlags::ONESHOT,
            null_mut(),
        );
        let gone = match change(&kqueue, exit) {
            // An exit before the watch would never be told: a zombie is looked for.
            Ok(()) => rustix::process::waitid(
                WaitId::Pid(pid),
                WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
            )?
            .is_some(),
            // Exiting, or a zombie (unreaped, so the pid is still the child's).
            Err(Errno::SRCH) => true,
            Err(err) => return Err(err.into()),
        };
        let dropped = Dropped(kqueue.clone());
        Ok((Watch { kqueue, pid, gone }, dropped))
    }

    impl Watch {
        /// Waits for the program's exit and, if `dropped`, for the session's end, at most
        /// `timeout` (`None`: as long as it takes).
        pub(super) fn wait(&self, dropped: bool, timeout: Option<Duration>) -> Result<Woke, Errno> {
            if self.gone {
                return Ok(Woke {
                    exited: true,
                    dropped: false,
                });
            }
            let mut events: Vec<Event> = Vec::with_capacity(2);
            // SAFETY: neither event names a descriptor. Into the spare capacity: a `&mut Vec`
            // is a buffer of its length, which would ask for no events and wait for none.
            unsafe { kevent(&*self.kqueue, &[], spare_capacity(&mut events), timeout)? };
            let mut woke = Woke::default();
            for event in &events {
                match event.filter() {
                    EventFilter::Proc { .. } => woke.exited = true,
                    // Triggered while not asked for (after the SIGHUP): nothing new.
                    EventFilter::User { .. } => woke.dropped = dropped,
                    _ => {}
                }
            }
            Ok(woke)
        }

        /// SIGKILL to the program itself (unreaped, so the pid is still its own).
        pub(super) fn kill(&self) {
            let _ = rustix::process::kill_process(self.pid, Signal::KILL);
        }
    }

    #[cfg(test)]
    mod tests {
        use std::process::Command;

        use super::*;

        #[test]
        fn the_watch_sees_an_exit_and_the_session_dropped() {
            let mut child = Command::new("/bin/sh")
                .args(["-c", "sleep 0.3; exit 3"])
                .spawn()
                .unwrap();
            let (watch, _dropped) = new(&child).unwrap();
            eprintln!("gone when watched: {}", watch.gone);
            let woke = watch.wait(true, Some(Duration::from_secs(5)));
            eprintln!("the exit: {woke:?}");
            assert!(woke.is_ok_and(|woke| woke.exited), "{woke:?}");
            assert_eq!(child.wait().unwrap().code(), Some(3));

            let mut child = Command::new("/bin/sleep").arg("10").spawn().unwrap();
            let (watch, dropped) = new(&child).unwrap();
            eprintln!("gone when watched: {}", watch.gone);
            drop(dropped);
            let woke = watch.wait(true, Some(Duration::from_secs(5)));
            eprintln!("the drop: {woke:?}");
            assert!(
                woke.is_ok_and(|woke| woke.dropped && !woke.exited),
                "{woke:?}"
            );
            watch.kill();
            let woke = watch.wait(false, Some(Duration::from_secs(5)));
            eprintln!("the kill: {woke:?}");
            assert!(woke.is_ok_and(|woke| woke.exited), "{woke:?}");
            let _ = child.wait();
        }
    }
}

/// How a program ended, once it has: filled in by the watcher that reaped it.
#[derive(Debug, Default)]
struct Exit {
    status: Mutex<Option<ExitStatus>>,
    gone: Condvar,
}

impl Exit {
    /// The status, if the program has ended and been reaped.
    #[cfg(test)]
    fn status(&self) -> Option<ExitStatus> {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until the program has been reaped or `deadline` has passed; whether it was.
    fn wait_until(&self, deadline: Instant) -> bool {
        let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        while status.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            status = self
                .gone
                .wait_timeout(status, left)
                .map_or_else(|poisoned| poisoned.into_inner().0, |(status, _)| status);
        }
        true
    }

    fn set(&self, status: ExitStatus) {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = Some(status);
        self.gone.notify_all();
    }
}

/// Opens the pty, sets its size and starts the program on it. The parent's copies of the slave
/// are closed before this returns, so the master reads end-of-file once the session has closed
/// its side.
fn spawn(exec: &Exec, cols: u16, rows: u16) -> io::Result<(OwnedFd, Child)> {
    #[cfg(target_os = "linux")]
    let master = rustix::pty::openpt(
        rustix::pty::OpenptFlags::RDWR
            | rustix::pty::OpenptFlags::NOCTTY
            | rustix::pty::OpenptFlags::CLOEXEC,
    )?;
    // `posix_openpt` is `open` of `/dev/ptmx` there, and takes no `O_CLOEXEC`: open it so,
    // close-on-exec from the start.
    #[cfg(target_os = "macos")]
    let master = rustix::fs::open(
        "/dev/ptmx",
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    rustix::pty::grantpt(&master)?;
    rustix::pty::unlockpt(&master)?;
    let name = rustix::pty::ptsname(&master, Vec::new())?;
    let slave = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    rustix::termios::tcsetwinsize(
        &slave,
        Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )?;
    // A new pty starts with the kernel's default modes (cooked, echo, signals, Backspace as
    // DEL), whatever the terminal sig runs in is set to. Add UTF-8 line editing, so Backspace in
    // a cooked read removes a whole character.
    let mut termios = rustix::termios::tcgetattr(&slave)?;
    termios.input_modes |= InputModes::IUTF8;
    rustix::termios::tcsetattr(&slave, OptionalActions::Now, &termios)?;

    let mut command = Command::new(&exec.argv[0]);
    command
        .args(&exec.argv[1..])
        .env_clear()
        .envs(exec.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&exec.cwd)
        // `try_clone` duplicates with close-on-exec; std puts them on 0 to 2 in the child.
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    // macOS has no close_range: the child marks each descriptor below `top`, found here before
    // the fork, close-on-exec.
    #[cfg(target_os = "macos")]
    let top = descriptors_end();
    // SAFETY: the closure runs in the child between fork and exec, where only async-signal-safe
    // functions may be called. Everything it needs was prepared before the fork (std builds argv,
    // the environment and the directory as C strings first); it calls only setsid, ioctl,
    // tcsetpgrp, getpid, sigaction (through `signal`), sigprocmask and close_range (a raw
    // syscall; fcntl on macOS), all async-signal-safe; it allocates nothing, logs nothing and
    // takes no lock. `io::Error::last_os_error` only reads errno.
    unsafe {
        command.pre_exec(move || {
            // A session of its own: no controlling terminal yet, and signals to its group
            // reach nothing of sig's.
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            // Std has put the slave on 0 to 2: make it the controlling terminal, with this
            // process's group in the foreground.
            if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1
                || libc::tcsetpgrp(0, libc::getpid()) == -1
            {
                return Err(io::Error::last_os_error());
            }
            // Ignored dispositions survive exec (Rust ignores SIGPIPE; std resets only that
            // one); handlers are reset by exec anyway. The errors are the signals that cannot
            // be changed (SIGKILL, SIGSTOP, those the C library keeps).
            for signal in 1..65 {
                libc::signal(signal, libc::SIG_DFL);
            }
            let mut empty = std::mem::zeroed::<libc::sigset_t>();
            libc::sigemptyset(&mut empty);
            libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());
            // Seal every other descriptor: mark, don't close, so std's pipe that reports a
            // failed exec survives until the exec. A kernel that can't (before 5.11) fails the
            // launch.
            #[cfg(target_os = "linux")]
            {
                let sealed = libc::syscall(
                    libc::SYS_close_range,
                    3u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                );
                if sealed == -1 {
                    return Err(io::Error::last_os_error());
                }
            }
            // One by one below `top`: EBADF for those not open.
            #[cfg(target_os = "macos")]
            for fd in 3..top {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            Ok(())
        });
    }
    let child = command.spawn()?;
    // `command` holds the slave descriptors; drop them now, not at the end of the scope.
    drop(command);
    Ok((master, child))
}

/// One past the highest descriptor that can be open in this process from now until a fork that
/// follows: the soft limit of open files (`getdtablesize`), or above it the highest one open now
/// (`/dev/fd`). A descriptor opened later takes the lowest free number, which is below the
/// limit, so only those opened before the limit was lowered can be above it, and they are open
/// now. Read before the fork: listing a directory allocates.
#[cfg(target_os = "macos")]
fn descriptors_end() -> i32 {
    // SAFETY: getdtablesize(3) reads the process's limit.
    let limit = unsafe { libc::getdtablesize() };
    let highest = std::fs::read_dir("/dev/fd")
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok())
                .max()
                .unwrap_or(0)
        })
        // No list (it never fails while /dev is mounted): OPEN_MAX of <sys/syslimits.h>.
        .unwrap_or(10240);
    limit.max(highest.saturating_add(1))
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd;

    use rustix::event::{PollFd, PollFlags, Timespec};
    use rustix::process::WaitOptions;

    use super::*;

    /// The tests count this process's descriptors and children: one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A private home, and the environment of a test child.
    fn home() -> (tempfile::TempDir, Vec<(OsString, OsString)>) {
        let home = tempfile::Builder::new()
            .prefix("sig-pty-home")
            .tempdir()
            .unwrap();
        let vars = vec![
            ("HOME".into(), home.path().into()),
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
            ("SHELL".into(), "/bin/sh".into()),
            ("TMUX".into(), "/tmp/tmux-1000/default,1,0".into()),
            ("TMUX_PANE".into(), "%1".into()),
            ("JSC_SIGNAL_FOR_GC".into(), "12".into()),
            ("SIGHURT_CEF_PREFIX".into(), "/x".into()),
            ("SIG_DIAG".into(), "1".into()),
            ("KITTY_WINDOW_ID".into(), "3".into()),
            ("TERM".into(), "tmux-256color".into()),
            ("TERM_PROGRAM".into(), "tmux".into()),
            ("STY".into(), "1.pts".into()),
            ("WINDOWID".into(), "7".into()),
            ("VTE_VERSION".into(), "7000".into()),
            ("WEZTERM_PANE".into(), "1".into()),
            ("LINES".into(), "24".into()),
            ("COLUMNS".into(), "80".into()),
            ("KEEP_ME".into(), "yes".into()),
        ];
        (home, vars)
    }

    /// `/bin/sh -c script` as the page's shell would run (`exec` splits a configured command at
    /// white space, so the script is put in afterwards).
    fn sh(script: &str, vars: &[(OsString, OsString)]) -> Exec {
        let no_config = Launch {
            command: None,
            editor: None,
            config: None,
        };
        let mut exec = exec(PtyProgram::Shell, no_config, vars.iter().cloned()).unwrap();
        exec.argv = vec!["/bin/sh".into(), "-c".into(), script.into()];
        exec
    }

    fn ptys() -> Ptys {
        Ptys::new(Arc::new(|| {}))
    }

    fn start(ptys: &Ptys, exec: &Exec, cols: u16, rows: u16) -> (OwnedFd, Session, Arc<Exit>) {
        let (master, session) = ptys.start(RequestId::next(), exec, cols, rows).unwrap();
        let exit = session.exit.clone();
        (master, session, exit)
    }

    /// Opens `exec` for `request` as a page would, keeping the master in `masters`.
    fn open(
        ptys: &mut Ptys,
        request: RequestId,
        exec: &Exec,
        masters: &mut Vec<OwnedFd>,
    ) -> ServiceResult {
        ptys.open_exec(request, PtyProgram::Shell, exec, (80, 24), |_, master| {
            masters.push(master)
        })
    }

    /// The number a shell shows for an exit: the code, or 128 plus the signal.
    fn exit_code(status: ExitStatus) -> i32 {
        status
            .code()
            .or_else(|| status.signal().map(|signal| 128 + signal))
            .unwrap()
    }

    /// The ends `ptys` reports within `limit`, at least `count` of them.
    fn ends(ptys: &mut Ptys, count: usize, limit: Duration) -> Vec<(RequestId, Option<i32>)> {
        let ends = ends_of(ptys, count, limit);
        ends.into_iter()
            .map(|(request, status, _)| (request, status))
            .collect()
    }

    /// [`ends`] with what each program was.
    fn ends_of(
        ptys: &mut Ptys,
        count: usize,
        limit: Duration,
    ) -> Vec<(RequestId, Option<i32>, PtyProgram)> {
        let deadline = Instant::now() + limit;
        let mut ends = Vec::new();
        while ends.len() < count {
            assert!(Instant::now() < deadline, "{ends:?}");
            ends.extend(ptys.ended());
            std::thread::sleep(Duration::from_millis(10));
        }
        ends
    }

    /// How the program ended, within `limit`.
    fn exited(exit: &Exit, limit: Duration) -> ExitStatus {
        assert!(exit.wait_until(Instant::now() + limit), "not reaped");
        exit.status().unwrap()
    }

    /// Reads from the master until `want` appears, or end-of-file with `want` empty.
    fn read_until(master: &impl AsFd, want: &str, limit: Duration) -> String {
        let deadline = Instant::now() + limit;
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let text = String::from_utf8_lossy(&out).into_owned();
            if !want.is_empty() && text.contains(want) {
                return text;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "waiting for {want:?}: {text}");
            let mut fds = [PollFd::new(master, PollFlags::IN)];
            match rustix::event::poll(&mut fds, Some(&Timespec::try_from(left).unwrap())) {
                Ok(0) | Err(Errno::INTR) => continue,
                Ok(_) => {}
                Err(err) => panic!("poll: {err}"),
            }
            match rustix::io::read(master, &mut buf) {
                Ok(0) | Err(Errno::IO) if want.is_empty() => return text,
                Ok(0) | Err(Errno::IO) => panic!("end of file waiting for {want:?}: {text}"),
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(Errno::INTR | Errno::AGAIN) => {}
                Err(err) => panic!("read: {err}"),
            }
        }
    }

    /// Everything until end-of-file.
    fn read_all(master: &impl AsFd) -> String {
        read_until(master, "", Duration::from_secs(10))
    }

    /// The pid the script printed as `pid=<n>`.
    fn pid_in(text: &str) -> i32 {
        let at = text.find("pid=").expect("no pid") + 4;
        text[at..]
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }

    /// Whether `pid` is neither alive nor a zombie of this process.
    fn gone(pid: i32) -> bool {
        let pid = Pid::from_raw(pid).unwrap();
        let reaped = matches!(
            rustix::process::waitpid(Some(pid), WaitOptions::NOHANG),
            Err(Errno::CHILD)
        );
        #[cfg(target_os = "linux")]
        let gone = !Path::new(&format!("/proc/{}", pid.as_raw_nonzero())).exists();
        #[cfg(target_os = "macos")]
        let gone = rustix::process::test_kill_process(pid) == Err(Errno::SRCH);
        reaped && gone
    }

    #[test]
    fn the_program_comes_from_a_closed_choice() {
        let config = Path::new("/home/u/.config/sighurt/config.toml");
        let vars = |extra: &[(&str, &str)]| -> Vec<(OsString, OsString)> {
            [("HOME", "/home/u"), ("SHELL", "/bin/zsh")]
                .iter()
                .chain(extra)
                .map(|(k, v)| (k.into(), v.into()))
                .collect()
        };
        let run = |program, command, extra: &[(&str, &str)]| {
            let launch = Launch {
                command,
                editor: None,
                config: Some(config),
            };
            exec(program, launch, vars(extra)).unwrap()
        };
        let shell = run(PtyProgram::Shell, None, &[]);
        assert_eq!(shell.argv, ["/bin/zsh"]);
        assert_eq!(shell.cwd, Path::new("/home/u"));
        let configured = run(PtyProgram::Shell, Some(" /usr/bin/fish  -l "), &[]);
        assert_eq!(configured.argv, ["/usr/bin/fish", "-l"]);
        let blank = run(PtyProgram::Shell, Some("  "), &[]);
        assert_eq!(blank.argv, ["/bin/zsh"]);
        let none = Launch {
            command: None,
            editor: None,
            config: None,
        };
        let bare = exec(PtyProgram::Shell, none, Vec::new()).unwrap();
        assert_eq!(
            (bare.argv, bare.cwd),
            (vec![OsString::from("/bin/sh")], "/".into())
        );

        // The editor is split into words, never given to a shell; the path is one argument of
        // its own, spaces and all.
        let spaced = Path::new("/home/u/my config/sighurt/config.toml");
        let edit = exec(
            PtyProgram::EditConfig,
            Launch {
                command: Some("fish"),
                editor: None,
                config: Some(spaced),
            },
            vars(&[("EDITOR", "/bin/nano"), ("VISUAL", "/bin/nvim -u NONE")]),
        )
        .unwrap();
        assert_eq!(
            edit.argv,
            ["/bin/nvim", "-u", "NONE", spaced.to_str().unwrap()]
        );
        assert_eq!(edit.cwd, Path::new("/home/u/my config/sighurt"));
        let editor = run(PtyProgram::EditConfig, None, &[("EDITOR", "/bin/nano")]);
        assert_eq!(editor.argv, ["/bin/nano", config.to_str().unwrap()]);
        assert!(exec(PtyProgram::EditConfig, none, vars(&[])).is_err());
    }

    /// A directory of fake programs: executables `names`, and `vi.txt`, which is not one.
    fn programs(names: &[&str]) -> tempfile::TempDir {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            let path = dir.path().join(name);
            std::fs::write(&path, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(dir.path().join("vim"), "not executable").unwrap();
        dir
    }

    #[test]
    fn only_absolute_path_directories_are_searched_for_an_editor() {
        // A relative entry that leads to an editor: the current directory's parents up to the
        // root, then the directory's own path.
        let here = programs(&["nvim"]);
        let mut relative = PathBuf::new();
        for _ in std::env::current_dir().unwrap().components().skip(1) {
            relative.push("..");
        }
        relative.push(here.path().strip_prefix("/").unwrap());
        assert!(relative.is_relative() && is_executable(&relative.join("nvim")));
        let bin = programs(&["nano"]);
        let path = |entries: &[&Path]| {
            vec![(
                OsString::from("PATH"),
                std::env::join_paths(entries).unwrap(),
            )]
        };
        let nano = || {
            Some((
                vec![bin.path().join("nano").into_os_string()],
                EditorFrom::Path,
            ))
        };
        // nvim comes before nano, but not from a relative or empty entry.
        assert_eq!(editor(None, &path(&[&relative, bin.path()])), nano());
        assert_eq!(editor(None, &path(&[Path::new("."), bin.path()])), nano());
        assert_eq!(editor(None, &path(&[Path::new(""), bin.path()])), nano());
        assert_eq!(editor(None, &path(&[&relative])), None);
        assert_eq!(editor(None, &path(&[Path::new(".")])), None);
        // And the page says why.
        let launch = Launch {
            command: None,
            editor: None,
            config: Some(Path::new("/c/config.toml")),
        };
        let refused = exec(PtyProgram::EditConfig, launch, path(&[&relative])).unwrap_err();
        assert!(
            refused.contains("only absolute ones are searched"),
            "{refused}"
        );
    }

    #[test]
    fn the_editor_is_the_setting_then_visual_then_editor_then_one_on_path() {
        let bin = programs(&["nano", "vi"]);
        let more = programs(&["nvim"]);
        let path = std::env::join_paths([bin.path(), more.path()]).unwrap();
        let vars = |extra: &[(&str, &str)]| -> Vec<(OsString, OsString)> {
            let mut vars = vec![(OsString::from("PATH"), path.clone())];
            vars.extend(extra.iter().map(|(k, v)| (k.into(), v.into())));
            vars
        };
        let found = |setting, extra: &[(&str, &str)]| editor(setting, &vars(extra));
        let words = |words: &[&str]| words.iter().map(OsString::from).collect::<Vec<_>>();
        let all = [("VISUAL", "code --wait"), ("EDITOR", "nano -w")];
        assert_eq!(
            found(Some("hx  --vsplit"), &all),
            Some((words(&["hx", "--vsplit"]), EditorFrom::Setting))
        );
        assert_eq!(
            found(None, &all),
            Some((words(&["code", "--wait"]), EditorFrom::Visual))
        );
        assert_eq!(
            found(Some("  "), &[("VISUAL", ""), ("EDITOR", "nano -w")]),
            Some((words(&["nano", "-w"]), EditorFrom::Editor)),
            "blank ones don't count"
        );
        // On PATH: nvim first, though its directory comes later; vim is not executable.
        let nvim = more.path().join("nvim").into_os_string();
        assert_eq!(found(None, &[]), Some((vec![nvim], EditorFrom::Path)));
        let only = programs(&["nano", "vi"]);
        let vars = vec![(OsString::from("PATH"), only.path().into())];
        let vi = only.path().join("vi").into_os_string();
        assert_eq!(editor(None, &vars), Some((vec![vi], EditorFrom::Path)));
        // None at all.
        let empty = programs(&[]);
        let vars = vec![(OsString::from("PATH"), empty.path().into())];
        assert_eq!(editor(None, &vars), None);
        assert_eq!(editor(None, &[]), None);
        let launch = Launch {
            command: None,
            editor: None,
            config: Some(Path::new("/c/config.toml")),
        };
        assert_eq!(
            exec(PtyProgram::EditConfig, launch, vars),
            Err(NO_EDITOR.into())
        );
        // The file is the last argument, whatever the editor's own.
        let launch = Launch {
            editor: Some("/bin/nvim -u NONE"),
            ..launch
        };
        let edit = exec(PtyProgram::EditConfig, launch, Vec::new()).unwrap();
        assert_eq!(edit.argv, ["/bin/nvim", "-u", "NONE", "/c/config.toml"]);
        assert_eq!(edit.cwd, Path::new("/c"));
    }

    #[test]
    fn a_program_named_without_a_directory_is_found_in_absolute_path_directories_only() {
        let bin = programs(&["fish", "ed"]);
        let path = |entries: &str| vec![(OsString::from("PATH"), OsString::from(entries))];
        let absolute = bin.path().to_str().unwrap().to_owned();
        let shell = |vars| {
            let launch = Launch {
                command: Some("fish -l"),
                editor: None,
                config: None,
            };
            exec(PtyProgram::Shell, launch, vars)
        };
        // The name becomes the file found; a relative or empty entry before it is skipped.
        let found = shell(path(&format!(".::bin:{absolute}"))).unwrap();
        assert_eq!(
            found.argv,
            [bin.path().join("fish").as_os_str(), "-l".as_ref()]
        );
        // The editor named by the setting or the environment goes the same way.
        let launch = Launch {
            command: None,
            editor: Some("ed -s"),
            config: Some(Path::new("/c/config.toml")),
        };
        let edit = exec(PtyProgram::EditConfig, launch, path(&absolute)).unwrap();
        assert_eq!(edit.argv[0], bin.path().join("ed").as_os_str());
        // Nowhere absolute: the launch fails and says why; nothing is left to `execvp`.
        for entries in [".", "", "bin:./x"] {
            let error = shell(path(entries)).unwrap_err();
            assert!(
                error.starts_with("fish is not in a directory of PATH"),
                "{error}"
            );
        }
        assert!(shell(Vec::new()).is_err(), "no PATH at all");
    }

    #[test]
    fn a_missing_configuration_directory_is_made_private_and_the_file_left_to_the_editor() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("config/sighurt/config.toml");
        let launch = Launch {
            command: None,
            editor: None,
            config: Some(file.as_path()),
        };
        prepare(PtyProgram::Shell, launch).unwrap();
        assert!(!file.parent().unwrap().exists(), "only for the editor");
        prepare(PtyProgram::EditConfig, launch).unwrap();
        let dir = file.parent().unwrap();
        let mode = std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert!(!file.exists());
        // An existing directory is left as it is.
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        prepare(PtyProgram::EditConfig, launch).unwrap();
        let mode = std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[test]
    fn an_editors_end_is_reported_as_the_editors() {
        let _serial = serial();
        let (_home, vars) = home();
        let mut ptys = ptys();
        let mut masters = Vec::new();
        let (shell, edit) = (RequestId::next(), RequestId::next());
        open(&mut ptys, shell, &sh("exit 0", &vars), &mut masters).unwrap();
        let deliver = |_, master| masters.push(master);
        ptys.open_exec(
            edit,
            PtyProgram::EditConfig,
            &sh("exit 0", &vars),
            (80, 24),
            deliver,
        )
        .unwrap();
        let mut ended = ends_of(&mut ptys, 2, Duration::from_secs(5));
        ended.sort_by_key(|(request, ..)| *request != shell);
        assert_eq!(
            ended,
            [
                (shell, Some(0), PtyProgram::Shell),
                (edit, Some(0), PtyProgram::EditConfig)
            ]
        );
    }

    #[test]
    fn the_environment_is_scrubbed() {
        let (_home, vars) = home();
        let env = scrubbed(vars);
        let names: Vec<_> = env.iter().map(|(k, _)| k.to_str().unwrap()).collect();
        assert_eq!(
            names,
            ["HOME", "PATH", "SHELL", "KEEP_ME", "TERM", "COLORTERM"],
            "{env:?}"
        );
        assert!(env.contains(&("TERM".into(), "xterm-256color".into())));
        assert!(env.contains(&("COLORTERM".into(), "truecolor".into())));
    }

    #[test]
    fn the_child_has_a_tty_its_fds_its_environment_and_default_signals() {
        let _serial = serial();
        let (home, vars) = home();
        let ptys = ptys();
        #[cfg(target_os = "linux")]
        let script = "ls /proc/self/fd | tr '\\n' ' '; echo; \
                      env | sort | tr '\\n' ' '; echo; \
                      echo \"$(tty)\"; pwd; \
                      grep -E '^Sig(Ign|Blk)' /proc/self/status | tr '\\n' ' '; echo; \
                      [ -t 0 ] && [ -t 1 ] && [ -t 2 ] && echo all-ttys";
        // No /proc: the descriptors the shell has open are those a builtin can duplicate (`:
        // <&N` fails for a closed one; ls(1) would add its own), and Python, exec'd so that it
        // is the shell's own heir, says whether SIGUSR2 is ignored and which signals are
        // blocked (ps(1) there shows no ignored signals).
        #[cfg(target_os = "macos")]
        let script =
            "for fd in 0 1 2 3 4 5 6 7 8 9; do (: <&$fd) 2>/dev/null && printf '%s ' $fd; done; \
                      echo; \
                      env | sort | tr '\\n' ' '; echo; \
                      echo \"$(tty)\"; pwd; \
                      [ -t 0 ] && [ -t 1 ] && [ -t 2 ] && echo all-ttys; \
                      exec python3 -c 'import signal; print(\"ignored\", \
                      signal.getsignal(signal.SIGUSR2) == signal.SIG_IGN, \"blocked\", \
                      len(signal.pthread_sigmask(signal.SIG_BLOCK, [])))'";
        // As sig ignores and blocks signals, so does this test while it starts the child: an
        // ignored disposition and the forking thread's mask would otherwise be inherited. A
        // stray descriptor without close-on-exec, too.
        let stray = std::fs::File::open("/dev/null").unwrap();
        rustix::io::fcntl_setfd(&stray, rustix::io::FdFlags::empty()).unwrap();
        // SAFETY: plain libc calls on this thread's mask and on a signal no test uses.
        let (ignored, mask) = unsafe {
            let ignored = libc::signal(libc::SIGUSR2, libc::SIG_IGN);
            let mut block = std::mem::zeroed::<libc::sigset_t>();
            libc::sigemptyset(&mut block);
            libc::sigaddset(&mut block, libc::SIGUSR1);
            let mut mask = std::mem::zeroed::<libc::sigset_t>();
            libc::pthread_sigmask(libc::SIG_BLOCK, &block, &mut mask);
            (ignored, mask)
        };
        let (master, _session, exit) = start(&ptys, &sh(script, &vars), 80, 24);
        // SAFETY: restores what the block above changed.
        unsafe {
            libc::signal(libc::SIGUSR2, ignored);
            libc::pthread_sigmask(libc::SIG_SETMASK, &mask, std::ptr::null_mut());
        }
        drop(stray);
        let out = read_all(&master);
        let lines: Vec<_> = out.lines().map(str::trim).collect();
        // `tty` is in `$(…)` and echoed: uutils' `tty` (Ubuntu 26.04's) prints no newline.
        // `ls` itself opens its directory: 0, 1, 2 and that one. On macOS the shell's own
        // descriptors: 0, 1 and 2 only.
        let fds: Vec<_> = lines[0].split_whitespace().collect();
        #[cfg(target_os = "linux")]
        assert_eq!(fds.len(), 4, "{out}");
        #[cfg(target_os = "macos")]
        assert_eq!(fds.len(), 3, "{out}");
        assert_eq!(&fds[..3], ["0", "1", "2"], "{out}");
        let env = lines[1];
        assert!(env.contains("TERM=xterm-256color"), "{env}");
        assert!(env.contains("COLORTERM=truecolor"), "{env}");
        assert!(env.contains("KEEP_ME=yes"), "{env}");
        for gone in [
            "TMUX",
            "JSC_",
            "SIGHURT_",
            "SIG_DIAG",
            "KITTY_",
            "TERM_PROGRAM",
            "STY=",
            "LINES=",
            "COLUMNS=",
        ] {
            assert!(!env.contains(gone), "{gone} in {env}");
        }
        #[cfg(target_os = "linux")]
        assert!(lines[2].starts_with("/dev/pts/"), "{out}");
        #[cfg(target_os = "macos")]
        assert!(lines[2].starts_with("/dev/ttys"), "{out}");
        assert_eq!(
            Path::new(lines[3]),
            home.path().canonicalize().unwrap(),
            "{out:?}"
        );
        #[cfg(target_os = "linux")]
        {
            // What `grep`, the shell's child, inherited.
            assert!(lines[4].contains("SigIgn:\t0000000000000000"), "{out}");
            assert!(lines[4].contains("SigBlk:\t0000000000000000"), "{out}");
            assert_eq!(lines[5], "all-ttys", "{out}");
        }
        #[cfg(target_os = "macos")]
        {
            assert_eq!(lines[4], "all-ttys", "{out}");
            // What Python, which took the shell's place, inherited: SIGUSR2 not ignored,
            // nothing blocked.
            assert_eq!(lines[5], "ignored False blocked 0", "{out}");
        }
        assert_eq!(exit_code(exited(&exit, Duration::from_secs(5))), 0);
        assert_eq!(ptys.live(), 0);
    }

    /// A descriptor without close-on-exec above the soft limit of open files (one opened before
    /// the limit was lowered) does not reach the program: `close_range` on Linux, the sweep up
    /// to the highest open descriptor on macOS.
    #[test]
    fn a_descriptor_above_a_lowered_limit_does_not_reach_the_program() {
        let _serial = serial();
        let (_home, vars) = home();
        let ptys = ptys();
        const HIGH: i32 = 3000;
        let mut saved = std::mem::MaybeUninit::<libc::rlimit>::uninit();
        // SAFETY: getrlimit, setrlimit, fcntl and close on this process, restored below.
        let saved = unsafe {
            assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, saved.as_mut_ptr()), 0);
            saved.assume_init()
        };
        let set = |soft: libc::rlim_t| {
            let limit = libc::rlimit {
                rlim_cur: soft,
                rlim_max: saved.rlim_max,
            };
            // SAFETY: as above.
            assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);
        };
        set(4096.min(saved.rlim_max));
        let null = std::fs::File::open("/dev/null").unwrap();
        // SAFETY: F_DUPFD (no close-on-exec) at or above HIGH.
        let high =
            unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&null), libc::F_DUPFD, HIGH) };
        assert!(high >= HIGH, "{}", io::Error::last_os_error());
        set(256);
        let script = format!("[ -e /dev/fd/{high} ] && echo leaked || echo sealed");
        let (master, _session, exit) = start(&ptys, &sh(&script, &vars), 80, 24);
        set(saved.rlim_cur);
        // SAFETY: the descriptor dup'd above.
        unsafe { libc::close(high) };
        let out = read_all(&master);
        assert!(out.contains("sealed"), "{out}");
        assert_eq!(exit_code(exited(&exit, Duration::from_secs(5))), 0);
    }

    #[test]
    fn the_program_leads_its_own_session_in_the_foreground_of_its_tty() {
        let _serial = serial();
        let (_home, vars) = home();
        let ptys = ptys();
        #[cfg(target_os = "linux")]
        let script = "echo pid=$$; cat /proc/self/stat; exec </dev/tty && echo ctty";
        // ps(1) on the shell: its group, the terminal's foreground group, its state (`s` leads
        // its session, `+` is in the foreground) and its terminal.
        #[cfg(target_os = "macos")]
        let script = "echo pid=$$; ps -o pgid=,tpgid=,stat=,tt= -p $$; exec </dev/tty && echo ctty";
        let (master, _session, _exit) = start(&ptys, &sh(script, &vars), 80, 24);
        let out = read_all(&master);
        #[cfg(target_os = "macos")]
        {
            let pid = pid_in(&out).to_string();
            let fields: Vec<_> = out.lines().nth(1).unwrap().split_whitespace().collect();
            assert_eq!(fields.len(), 4, "{out}");
            assert_eq!(
                (fields[0], fields[1]),
                (pid.as_str(), pid.as_str()),
                "{out}"
            );
            assert!(fields[2].contains('s') && fields[2].contains('+'), "{out}");
            assert_ne!(fields[3], "??", "a controlling tty: {out}");
        }
        #[cfg(target_os = "linux")]
        {
            let stat = out.lines().nth(1).unwrap();
            let fields: Vec<_> = stat
                .rsplit_once(')')
                .unwrap()
                .1
                .split_whitespace()
                .collect();
            // `cat` is the shell's child: its group and session are the shell's pid, and its
            // group is the terminal's foreground group (tpgid).
            let pid = pid_in(&out).to_string();
            assert_eq!(
                (fields[2], fields[3], fields[5]),
                (pid.as_str(), pid.as_str(), pid.as_str()),
                "{stat}"
            );
            assert_ne!(fields[4], "0", "a controlling tty: {stat}");
        }
        assert!(out.contains("ctty"), "{out}");
    }

    #[test]
    fn the_size_and_a_resize_reach_the_program() {
        let _serial = serial();
        let (_home, vars) = home();
        let ptys = ptys();
        let (master, _session, exit) =
            start(&ptys, &sh("stty size; read x; stty size", &vars), 91, 37);
        read_until(&master, "37 91", Duration::from_secs(10));
        rustix::termios::tcsetwinsize(
            &master,
            Winsize {
                ws_row: 50,
                ws_col: 132,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .unwrap();
        rustix::io::write(&master, b"\n").unwrap();
        assert!(read_all(&master).contains("50 132"));
        assert_eq!(exit_code(exited(&exit, Duration::from_secs(5))), 0);
    }

    #[test]
    fn the_exit_status_is_reported() {
        let _serial = serial();
        let (_home, vars) = home();
        let woken = Arc::new(AtomicUsize::new(0));
        let count = woken.clone();
        let mut ptys = Ptys::new(Arc::new(move || {
            count.fetch_add(1, Ordering::AcqRel);
        }));
        let mut masters = Vec::new();
        let (seven, killed) = (RequestId::next(), RequestId::next());
        open(&mut ptys, seven, &sh("exit 7", &vars), &mut masters).unwrap();
        open(&mut ptys, killed, &sh("kill -TERM $$", &vars), &mut masters).unwrap();
        let mut ends = ends(&mut ptys, 2, Duration::from_secs(5));
        ends.sort_by_key(|(request, _)| *request != seven);
        assert_eq!(
            ends,
            [(seven, Some(7)), (killed, None)],
            "a signal is no status"
        );
        assert_eq!(woken.load(Ordering::Acquire), 2, "each end woke the owner");
        assert!(!ptys.cancel(seven), "an ended program is forgotten");
        assert_eq!(ptys.live(), 0);
    }

    #[test]
    fn cancelling_kills_a_program_that_ignores_sighup_after_the_grace() {
        let _serial = serial();
        let (_home, vars) = home();
        let ptys = ptys();
        let script = "trap '' HUP; echo pid=$$; exec sleep 1000";
        let (master, session, exit) = start(&ptys, &sh(script, &vars), 80, 24);
        let pid = pid_in(&read_until(&master, "pid=", Duration::from_secs(10)));
        // Not ended, though its terminal is still open.
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        drop(session);
        let status = exited(&exit, GRACE + Duration::from_secs(3));
        assert!(started.elapsed() >= GRACE - Duration::from_millis(100));
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        assert!(gone(pid));
        assert_eq!(ptys.live(), 0);
    }

    #[test]
    fn a_program_that_obeys_sighup_ends_at_once() {
        let _serial = serial();
        let (_home, vars) = home();
        let mut ptys = ptys();
        let request = RequestId::next();
        let mut masters = Vec::new();
        let script = sh("echo pid=$$; exec sleep 1000", &vars);
        let reply = open(&mut ptys, request, &script, &mut masters);
        assert!(matches!(reply, Ok(ServiceReply::Pty(_))), "{reply:?}");
        let pid = pid_in(&read_until(&masters[0], "pid=", Duration::from_secs(10)));
        let started = Instant::now();
        ptys.shutdown();
        assert!(started.elapsed() < GRACE, "{:?}", started.elapsed());
        assert_eq!(ptys.ended(), [(request, None, PtyProgram::Shell)]);
        assert!(gone(pid));
        assert_eq!(ptys.live(), 0);
    }

    #[test]
    fn cancelling_at_once_after_the_spawn_still_reaps() {
        let _serial = serial();
        let (_home, vars) = home();
        let mut ptys = ptys();
        // The reply never reaches a page: the request is cancelled as soon as it is answered.
        let mut requests = Vec::new();
        for _ in 0..20 {
            let request = RequestId::next();
            let mut masters = Vec::new();
            open(
                &mut ptys,
                request,
                &sh("exec sleep 1000", &vars),
                &mut masters,
            )
            .unwrap();
            assert!(ptys.cancel(request));
            drop(masters);
            requests.push(request);
        }
        let mut ends = ends(&mut ptys, 20, GRACE + Duration::from_secs(3));
        ends.sort_by_key(|(request, _)| requests.iter().position(|r| r == request));
        assert_eq!(ends.iter().map(|(r, _)| *r).collect::<Vec<_>>(), requests);
        assert_eq!(ptys.live(), 0);
    }

    #[test]
    fn shutdown_waits_for_a_cancelled_program_that_ignores_sighup() {
        let _serial = serial();
        let (_home, vars) = home();
        let mut ptys = ptys();
        let mut masters = Vec::new();
        let script = sh(
            "trap '' HUP TERM; echo pid=$$; while :; do sleep 1; done",
            &vars,
        );
        let request = RequestId::next();
        open(&mut ptys, request, &script, &mut masters).unwrap();
        read_until(&masters[0], "pid=", Duration::from_secs(10));
        // Cancelled (the tab closed, or the core ending it at quit), then shut down at once:
        // the watcher's SIGKILL is waited for.
        assert!(ptys.cancel(request));
        let started = Instant::now();
        ptys.shutdown();
        assert!(started.elapsed() >= GRACE - Duration::from_millis(200));
        assert_eq!(ptys.live(), 0, "reaped before shutdown returned");
        let ends = ptys.ended();
        assert_eq!(ends.len(), 1);
        assert_eq!(ends[0].1, None, "killed: {ends:?}");
    }

    #[test]
    fn shutdown_kills_what_ignores_sighup_within_the_grace() {
        let _serial = serial();
        let (_home, vars) = home();
        let mut ptys = ptys();
        let mut masters = Vec::new();
        let script = sh(
            "trap '' HUP TERM; echo pid=$$; while :; do sleep 1; done",
            &vars,
        );
        for _ in 0..3 {
            open(&mut ptys, RequestId::next(), &script, &mut masters).unwrap();
        }
        // Their terminals stay open: the masters are held here.
        for master in &masters {
            read_until(master, "pid=", Duration::from_secs(10));
        }
        let started = Instant::now();
        ptys.shutdown();
        assert!(started.elapsed() < GRACE + REAP_WAIT);
        let ends = ptys.ended();
        assert_eq!(ends.len(), 3);
        assert!(
            ends.iter().all(|(_, status, _)| status.is_none()),
            "killed: {ends:?}"
        );
        assert_eq!(ptys.live(), 0);
    }

    #[test]
    fn eight_programs_at_most_counted_until_reaped() {
        let _serial = serial();
        let (_home, vars) = home();
        let mut ptys = ptys();
        let mut masters = Vec::new();
        let mut requests = Vec::new();
        let sleep = sh("exec sleep 1000", &vars);
        for _ in 0..MAX_SESSIONS {
            let request = RequestId::next();
            open(&mut ptys, request, &sleep, &mut masters).unwrap();
            requests.push(request);
        }
        assert_eq!(ptys.live(), MAX_SESSIONS);
        let refused = open(&mut ptys, RequestId::next(), &sleep, &mut masters);
        assert!(matches!(refused, Err(ServiceError::Failed(m)) if m.contains("8 terminal")));
        // A cancelled program holds its place until it is reaped.
        let first = requests.remove(0);
        assert!(ptys.cancel(first));
        let deadline = Instant::now() + GRACE + Duration::from_secs(2);
        while ptys.live() == MAX_SESSIONS {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        open(&mut ptys, RequestId::next(), &sleep, &mut masters).unwrap();
        let again = open(&mut ptys, requests[0], &sleep, &mut masters);
        assert!(again.is_err(), "one per request");
        ptys.shutdown();
        assert_eq!(ptys.live(), 0);
    }

    #[test]
    fn a_program_that_does_not_exist_starts_nothing_and_leaks_nothing() {
        let _serial = serial();
        let (_home, vars) = home();
        let ptys = ptys();
        // Other tests of the crate open descriptors meanwhile, so look for this test's own: no
        // pty is left open, and failing many times leaves no pipes behind.
        #[cfg(target_os = "linux")]
        let fds = |what: &str| {
            std::fs::read_dir("/proc/self/fd")
                .unwrap()
                .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
                .filter(|target| target.to_string_lossy().starts_with(what))
                .count()
        };
        // No /proc: each descriptor below the table's size, a pipe by its type and the rest by
        // its path (F_GETPATH).
        #[cfg(target_os = "macos")]
        let fds = |what: &str| {
            // SAFETY: getdtablesize(3), fstat(2) and fcntl(2) with buffers that outlive them.
            (0..unsafe { libc::getdtablesize() })
                .filter(|&fd| unsafe {
                    let mut stat = std::mem::zeroed::<libc::stat>();
                    if libc::fstat(fd, &mut stat) != 0 {
                        return false;
                    }
                    if what == "pipe:" {
                        return stat.st_mode & libc::S_IFMT == libc::S_IFIFO;
                    }
                    let mut path = [0 as libc::c_char; libc::PATH_MAX as usize];
                    libc::fcntl(fd, libc::F_GETPATH, path.as_mut_ptr()) == 0
                        && std::ffi::CStr::from_ptr(path.as_ptr())
                            .to_string_lossy()
                            .starts_with(what)
                })
                .count()
        };
        let pipes = fds("pipe:");
        let mut exec = sh("", &vars);
        exec.argv = vec!["/nonexistent/program".into()];
        for _ in 0..50 {
            let err = ptys.start(RequestId::next(), &exec, 80, 24).unwrap_err();
            assert!(err.contains("/nonexistent/program"), "{err}");
        }
        #[cfg(target_os = "linux")]
        assert_eq!(fds("/dev/ptmx") + fds("/dev/pts/"), 0);
        #[cfg(target_os = "macos")]
        assert_eq!(fds("/dev/ptmx") + fds("/dev/pty") + fds("/dev/ttys"), 0);
        assert!(
            fds("pipe:") < pipes + 50,
            "{} pipes, {pipes} before",
            fds("pipe:")
        );
        assert_eq!(ptys.live(), 0);
    }

    #[test]
    fn the_master_reads_end_of_file_once_the_session_is_gone() {
        let _serial = serial();
        let (_home, vars) = home();
        let ptys = ptys();
        let (master, _session, _exit) = start(&ptys, &sh("echo bye", &vars), 80, 24);
        // read_all panics without end-of-file: no copy of the slave stays open in sig.
        assert!(read_all(&master).contains("bye"));
    }
}
