//! The crash supervisor (`docs/rewrite/recover-2026-11-29.md`): `sig` before it becomes a
//! browser. [`start`] forks; the child returns and is the browser, the parent never returns. The
//! parent waits for the browser and ends as it ended: with its exit code, or by the signal that
//! killed it; after a crash (a signal of [`CRASH_SIGNALS`]) it records the crash in
//! `crashes.log` and starts a new browser, which knows from [`start`]'s value that it follows a
//! crash. The third crash within [`LOOP_WINDOW`], or the third in a row that came before the
//! browser had run for [`QUICK`], ends it, and so does a crash of a browser that had been asked
//! to end ([`decide`]). It forwards [`FORWARDED`] to the browser, so the pid its launcher knows
//! still takes them. For the terminal frontend it puts the terminal back after the browser died
//! by any signal.
//!
//! Whether a crash was quick is not read off the clock when the browser is reaped: the kernel
//! keeps a crashed process until its core dump is written, which can take longer than [`QUICK`].
//! An alarm [`QUICK`] after the fork has the supervisor look once whether the browser is still
//! running ([`running`]).
//!
//! The parent is single-threaded and does little: `fork`, `alarm`, `waitid`/`waitpid` (retried
//! on `EINTR`), `sigaction`, `kill`, `write`, `tcsetattr`, one read of `/proc`; its handlers only
//! `kill` (or note the signal while no browser runs) and touch atomics.
//!
//! Owns: forking the browser, waiting for it, forwarding signals, the decision, `crashes.log`,
//! and the terminal's state as it was before the first browser. Must not own: anything of the
//! browser: Wayland, the session and its lock, engines, the terminal's input.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sighurt_core::AfterCrash;

/// The signals that mean the browser crashed.
pub const CRASH_SIGNALS: [i32; 7] = [
    libc::SIGSEGV,
    libc::SIGABRT,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
    libc::SIGTRAP,
    libc::SIGSYS,
];

/// The signals the supervisor passes on to the browser. Job control's (SIGTSTP, SIGCONT,
/// SIGTTIN, SIGTTOU) keep their default: they reach the whole process group, which holds both.
const FORWARDED: [i32; 6] = [
    libc::SIGTERM,
    libc::SIGINT,
    libc::SIGHUP,
    libc::SIGUSR1,
    libc::SIGUSR2,
    libc::SIGQUIT,
];

/// The third crash within this window is the last: the supervisor gives up.
pub const LOOP_WINDOW: Duration = Duration::from_secs(60);
/// How many crashes within [`LOOP_WINDOW`] end it.
const LOOP_CRASHES: usize = 3;
/// A browser that crashed sooner than this after it started was quick: the next loads no page.
pub const QUICK: Duration = Duration::from_secs(10);
/// Longer than any core dump of `sig` is known to take (the longest seen took 11 s): when the
/// alarm rang but was not looked at in time, only a browser reaped later than [`QUICK`] and this
/// after its fork is known to have outlived [`QUICK`].
const DUMP_ALLOWANCE: Duration = Duration::from_secs(60);
/// The signals that ask `sig` to end: a browser that crashes after one is not started again.
const ENDING: [i32; 4] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
/// `crashes.log` keeps at most this many records...
/// How long the supervisor waits for the terminal to take what it has just written to it.
const DRAIN: Duration = Duration::from_millis(500);
const MAX_RECORDS: usize = 200;
/// ...and at most this many bytes.
const MAX_LOG_BYTES: usize = 64 * 1024;

/// The browser's pid while one runs, else 0: what the handlers forward to.
static BROWSER: AtomicI32 = AtomicI32::new(0);
/// A forwarded signal that came while no browser ran (between a crash and the next), given to
/// the next one.
static PENDING: AtomicI32 = AtomicI32::new(0);
/// Whether a signal of [`ENDING`] came since the supervisor started.
static ASKED_TO_END: AtomicBool = AtomicBool::new(false);
/// Whether the alarm set at the fork has rung and not been looked at.
static ALARM: AtomicBool = AtomicBool::new(false);

/// How the browser ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// It exited with this code.
    Exited(i32),
    /// This signal killed it.
    Killed(i32),
}

/// What the supervisor does when the browser has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Exit with the browser's code.
    Exit(i32),
    /// End by the signal that killed the browser, which was not a crash.
    Die(i32),
    /// Record the crash and start a new browser; `quick` when the crashed one lived less than
    /// [`QUICK`].
    Restart { quick: bool },
    /// Record the crash, say so and end by its signal: the third within [`LOOP_WINDOW`], or
    /// (`each_quick`) the third in a row that lived less than [`QUICK`].
    GiveUp { signal: i32, each_quick: bool },
    /// Record the crash and end by its signal, saying nothing: `sig` had been asked to end.
    End(i32),
}

/// What [`decide`] is told about the browser that ended and the ones before it.
#[derive(Clone, Copy, Debug)]
pub struct Run<'a> {
    /// Whether it was gone, or dying, before it had run for [`QUICK`].
    pub quick: bool,
    /// Whether a signal that asks `sig` to end ([`ENDING`]) had come.
    pub asked_to_end: bool,
    /// How many browsers in a row, just before this one, crashed quick.
    pub quick_before: usize,
    /// When the earlier crashes were, on the supervisor's monotonic clock...
    pub crashes: &'a [Duration],
    /// ...and the time now on it.
    pub now: Duration,
}

/// The decision: from how the browser `ended` and what is known of its `run`.
pub fn decide(ended: Ended, run: Run) -> Decision {
    match ended {
        Ended::Exited(code) => Decision::Exit(code),
        Ended::Killed(signal) if !CRASH_SIGNALS.contains(&signal) => Decision::Die(signal),
        Ended::Killed(signal) if run.asked_to_end => Decision::End(signal),
        Ended::Killed(signal) => {
            let recent = (run.crashes.iter())
                .filter(|&&at| at <= run.now && run.now - at < LOOP_WINDOW)
                .count();
            let each_quick = run.quick && run.quick_before + 1 >= LOOP_CRASHES;
            if recent + 1 >= LOOP_CRASHES || each_quick {
                Decision::GiveUp { signal, each_quick }
            } else {
                Decision::Restart { quick: run.quick }
            }
        }
    }
}

/// Forks the browser and supervises it. Returns in the browser only: `None` for the first
/// (or when no supervisor could be made), what it follows for one started after a crash.
/// `frontend` names the frontend in the record ("gui", "tui"); `terminal` is whether that
/// frontend runs in the terminal on stdout, which is then put back after a death by signal.
pub fn start(frontend: &'static str, terminal: bool) -> Option<AfterCrash> {
    let clock = Instant::now();
    let log = sighurt_runtime::persistence::crash_log_path();
    let saved = terminal.then(Terminal::save).flatten();
    // A launcher that ignored SIGCHLD would have the browser reaped behind waitpid's back.
    // SAFETY: setting a disposition, before any thread exists.
    unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
    // SAFETY: no arguments, no failure.
    let supervisor = unsafe { libc::getpid() };
    let name = own_name();
    let originals = forward_signals();
    let alarm = watch_alarm();
    let mut crashes: Vec<Duration> = Vec::new();
    let mut quick_before = 0;
    let mut after: Option<AfterCrash> = None;
    let mut last_signal = libc::SIGSEGV;
    loop {
        let started = clock.elapsed();
        let forked = Instant::now();
        let browser = match fork_browser(supervisor, &name, &originals, &alarm, after.is_some()) {
            Fork::Browser => return after,
            Fork::Supervisor(pid) => pid,
            // Asked to end between a crash and now: no new browser.
            Fork::AskedToEnd => die(last_signal),
            Fork::Failed(error) if after.is_none() => {
                restore_dispositions(&originals);
                eprintln!("sig: running without a crash supervisor: fork failed: {error}");
                return None;
            }
            Fork::Failed(error) => {
                eprintln!("sig: cannot start sig again after its crash: fork failed: {error}");
                die(last_signal);
            }
        };
        name_supervisor();
        ALARM.store(false, Ordering::SeqCst);
        // SAFETY: plain alarm(2); the handler only sets a flag.
        unsafe { libc::alarm(QUICK.as_secs() as libc::c_uint) };
        let (ended, outlived) = wait(browser, forked);
        // SAFETY: as above; cancels an alarm that has not rung.
        unsafe { libc::alarm(0) };
        let now = clock.elapsed();
        if let (Ended::Killed(_), Some(saved)) = (ended, &saved) {
            saved.restore();
        }
        // Start to reaped, the core dump included: for the record, not for the decision.
        let ran = now.saturating_sub(started);
        let run = Run {
            quick: !outlived,
            asked_to_end: ASKED_TO_END.load(Ordering::SeqCst),
            quick_before,
            crashes: &crashes,
            now,
        };
        let decision = decide(ended, run);
        let record = |restart: &str, signal: i32| {
            let line = record_line(SystemTime::now(), frontend, signal, browser, ran, restart);
            if let Some(log) = &log {
                if let Err(error) = append_record(log, &line) {
                    eprintln!("sig: cannot record the crash in {}: {error}", log.display());
                }
            }
        };
        match decision {
            Decision::Exit(code) => std::process::exit(code),
            Decision::Die(signal) => die(signal),
            Decision::Restart { quick } => {
                let Ended::Killed(signal) = ended else {
                    unreachable!("a restart follows a crash")
                };
                let restart = crashes.len() as u32 + 1;
                record(&restart.to_string(), signal);
                last_signal = signal;
                crashes.push(now);
                quick_before = if quick { quick_before + 1 } else { 0 };
                after = Some(AfterCrash {
                    signal: signal_name(signal),
                    restart,
                    quick,
                    log: log.clone(),
                });
            }
            Decision::GiveUp { signal, each_quick } => {
                record("gave-up", signal);
                let place = match &log {
                    Some(log) => format!("; they are recorded in {}", log.display()),
                    None => String::new(),
                };
                let how = match each_quick {
                    true => format!("each within {} seconds of its start", QUICK.as_secs()),
                    false => format!("within {} seconds", LOOP_WINDOW.as_secs()),
                };
                eprintln!(
                    "sig: crashed {LOOP_CRASHES} times {how} ({}), so it is not started \
                     again{place}",
                    signal_name(signal),
                );
                die(signal);
            }
            Decision::End(signal) => {
                record("asked-to-end", signal);
                die(signal);
            }
        }
    }
}

enum Fork {
    Browser,
    Supervisor(libc::pid_t),
    /// Not forked: this would be a browser after a crash, and `sig` was asked to end.
    AskedToEnd,
    Failed(io::Error),
}

/// Forks with [`FORWARDED`] blocked. The child puts back the dispositions `sig` was started
/// with and its mask, takes back (Linux) the name `sig` was started with, which a browser forked
/// after a crash would otherwise inherit from the renamed supervisor, asks (Linux) for SIGTERM
/// when the supervisor dies, and is the browser; the parent publishes the child's pid, gives it
/// a signal that came while none ran, and unblocks. After a crash (`restart`) nothing is forked
/// when `sig` was asked to end: that is looked at here, behind the block, so that no such signal
/// slips in between the look and the fork.
fn fork_browser(
    supervisor: libc::pid_t,
    name: &Name,
    originals: &[libc::sigaction],
    alarm: &libc::sigaction,
    restart: bool,
) -> Fork {
    // SAFETY: plain sigset and sigprocmask calls on local sets, before any thread exists; fork in
    // a single-threaded process.
    unsafe {
        let mut block: libc::sigset_t = std::mem::zeroed();
        let mut old: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut block);
        for signal in FORWARDED {
            libc::sigaddset(&mut block, signal);
        }
        libc::sigprocmask(libc::SIG_BLOCK, &block, &mut old);
        if restart && asked_to_end() {
            libc::sigprocmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
            return Fork::AskedToEnd;
        }
        match libc::fork() {
            -1 => {
                let error = io::Error::last_os_error();
                libc::sigprocmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
                Fork::Failed(error)
            }
            0 => {
                restore_dispositions(originals);
                libc::sigaction(libc::SIGALRM, alarm, std::ptr::null_mut());
                PENDING.store(0, Ordering::Relaxed);
                BROWSER.store(0, Ordering::Relaxed);
                libc::sigprocmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
                #[cfg(target_os = "linux")]
                {
                    libc::prctl(libc::PR_SET_NAME, name.as_ptr());
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong);
                    // The supervisor died before the call: nothing would send it.
                    if libc::getppid() != supervisor {
                        libc::raise(libc::SIGTERM);
                    }
                }
                #[cfg(not(target_os = "linux"))]
                let _ = (supervisor, name);
                Fork::Browser
            }
            pid => {
                BROWSER.store(pid, Ordering::SeqCst);
                let pending = PENDING.swap(0, Ordering::SeqCst);
                if pending != 0 {
                    libc::kill(pid, pending);
                }
                libc::sigprocmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
                Fork::Supervisor(pid)
            }
        }
    }
}

/// Whether a signal of [`ENDING`] has come, or is waiting while they are blocked.
fn asked_to_end() -> bool {
    if ASKED_TO_END.load(Ordering::SeqCst) {
        return true;
    }
    // SAFETY: plain sigset calls on a local set.
    unsafe {
        let mut waiting: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut waiting);
        libc::sigpending(&mut waiting) == 0
            && ENDING
                .iter()
                .any(|&signal| libc::sigismember(&waiting, signal) == 1)
    }
}

/// Installs the forwarding handler for [`FORWARDED`]; returns the dispositions they had.
fn forward_signals() -> Vec<libc::sigaction> {
    FORWARDED
        .iter()
        .map(|&signal| {
            // SAFETY: a zeroed sigaction is a valid value; the handler is async-signal-safe
            // (`forward`).
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = forward as extern "C" fn(libc::c_int) as libc::sighandler_t;
                action.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut action.sa_mask);
                for other in FORWARDED {
                    libc::sigaddset(&mut action.sa_mask, other);
                }
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(signal, &action, &mut old);
                old
            }
        })
        .collect()
}

/// Puts back the dispositions [`forward_signals`] replaced.
fn restore_dispositions(originals: &[libc::sigaction]) {
    for (&signal, original) in FORWARDED.iter().zip(originals) {
        // SAFETY: a disposition read from sigaction earlier.
        unsafe { libc::sigaction(signal, original, std::ptr::null_mut()) };
    }
}

/// The handler: passes `signal` on to the browser, or keeps it for the next one. Only atomics
/// and `kill`, with `errno` kept.
extern "C" fn forward(signal: libc::c_int) {
    let errno = errno_location();
    // SAFETY: the thread's errno.
    let saved = unsafe { *errno };
    if ENDING.contains(&signal) {
        ASKED_TO_END.store(true, Ordering::SeqCst);
    }
    match BROWSER.load(Ordering::SeqCst) {
        0 => PENDING.store(signal, Ordering::SeqCst),
        // SAFETY: kill is async-signal-safe.
        pid => unsafe {
            libc::kill(pid, signal);
        },
    }
    // SAFETY: as above.
    unsafe { *errno = saved };
}

#[cfg(target_os = "linux")]
fn errno_location() -> *mut libc::c_int {
    // SAFETY: always valid for the calling thread.
    unsafe { libc::__errno_location() }
}

#[cfg(target_vendor = "apple")]
fn errno_location() -> *mut libc::c_int {
    // SAFETY: always valid for the calling thread.
    unsafe { libc::__error() }
}

#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn errno_location() -> *mut libc::c_int {
    // SAFETY: always valid for the calling thread.
    unsafe { libc::__errno_location() }
}

/// A process name as the kernel keeps it: at most 15 bytes and a NUL.
type Name = [libc::c_char; 16];

/// The name this process was started with (Linux; empty elsewhere, where nothing is renamed).
fn own_name() -> Name {
    #[allow(unused_mut)]
    let mut name: Name = [0; 16];
    #[cfg(target_os = "linux")]
    // SAFETY: PR_GET_NAME writes at most 16 bytes, the NUL included.
    unsafe {
        libc::prctl(libc::PR_GET_NAME, name.as_mut_ptr());
    }
    name
}

/// Names this process `sig-supervisor` (Linux), so `pkill -x sig` reaches only the browser.
fn name_supervisor() {
    #[cfg(target_os = "linux")]
    // SAFETY: a NUL-terminated name of at most 16 bytes.
    unsafe {
        libc::prctl(libc::PR_SET_NAME, c"sig-supervisor".as_ptr());
    }
}

/// Installs the handler of the alarm that rings [`QUICK`] after a fork: it only sets [`ALARM`],
/// and without `SA_RESTART`, so that [`wait`] comes back to look. Returns the disposition
/// SIGALRM had, which the browser gets back.
fn watch_alarm() -> libc::sigaction {
    // SAFETY: a zeroed sigaction is a valid value; the handler is async-signal-safe.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = rang as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::sigemptyset(&mut action.sa_mask);
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(libc::SIGALRM, &action, &mut old);
        old
    }
}

/// The alarm's handler.
extern "C" fn rang(_: libc::c_int) {
    ALARM.store(true, Ordering::SeqCst);
}

/// Whether `browser` is running, as opposed to dying: on Linux a process whose core is being
/// dumped says so in `/proc/<pid>/status` (`CoreDumping: 1`, since Linux 4.15). Elsewhere, and
/// where that cannot be read, a process not yet reaped counts as running.
fn running(browser: libc::pid_t) -> bool {
    #[cfg(target_os = "linux")]
    if let Ok(status) = fs::read_to_string(format!("/proc/{browser}/status")) {
        let dumping = (status.lines())
            .filter_map(|line| line.strip_prefix("CoreDumping:"))
            .any(|value| value.trim() == "1");
        let zombie = (status.lines())
            .filter_map(|line| line.strip_prefix("State:"))
            .any(|value| value.trim_start().starts_with('Z'));
        return !dumping && !zombie;
    }
    let _ = browser;
    true
}

/// Waits for the browser, forked at `forked`, to end; says also whether it outlived [`QUICK`]:
/// whether it was still running when the alarm set at its fork rang (`false` when it had ended,
/// or was dying). The alarm is looked at when it interrupts the wait. One that rang between two
/// calls (the supervisor was stopped just then) interrupts nothing: the browser is then known to
/// have outlived [`QUICK`] only when it is reaped later than [`QUICK`] and [`DUMP_ALLOWANCE`]
/// after its fork, and otherwise counts as quick, which errs towards loading no page. It is
/// first waited for without being reaped, so its pid stays taken until the handlers have
/// stopped forwarding to it.
fn wait(browser: libc::pid_t, forked: Instant) -> (Ended, bool) {
    let mut outlived = false;
    let mut looked = false;
    loop {
        // SAFETY: a zeroed siginfo_t is a valid out value.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: waits for our own child, without reaping it.
        let r = unsafe {
            libc::waitid(
                libc::P_PID,
                browser as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if r == 0 {
            break;
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            break;
        }
        if ALARM.swap(false, Ordering::SeqCst) && !looked {
            outlived = running(browser);
            looked = true;
        }
    }
    if !looked && ALARM.swap(false, Ordering::SeqCst) {
        outlived = forked.elapsed() >= QUICK + DUMP_ALLOWANCE;
    }
    BROWSER.store(0, Ordering::SeqCst);
    loop {
        let mut status = 0;
        // SAFETY: reaps our own child.
        let r = unsafe { libc::waitpid(browser, &mut status, 0) };
        if r == browser {
            if libc::WIFEXITED(status) {
                return (Ended::Exited(libc::WEXITSTATUS(status)), outlived);
            }
            if libc::WIFSIGNALED(status) {
                return (Ended::Killed(libc::WTERMSIG(status)), outlived);
            }
            continue;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            eprintln!("sig: lost the browser (waitpid: {error})");
            return (Ended::Exited(1), outlived);
        }
    }
}

/// Ends this process by `signal`, as the browser ended, without a core dump of its own (the
/// browser's is the one that matters).
fn die(signal: i32) -> ! {
    // SAFETY: plain process-wide calls on local values; nothing else runs.
    unsafe {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &none);
        #[cfg(target_os = "linux")]
        libc::prctl(libc::PR_SET_DUMPABLE, 0 as libc::c_ulong);
        libc::signal(signal, libc::SIG_DFL);
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, signal);
        libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
        libc::raise(signal);
    }
    std::process::exit(128 + signal)
}

/// The terminal on stdout as it was before the first browser: its `termios` and file flags.
/// Read and written with rustix's calls, as the terminal frontend does: the C library's
/// `tcgetattr` and `tcsetattr` translate the speeds, and their round trip need not give the
/// kernel back what it had.
struct Terminal {
    termios: rustix::termios::Termios,
    flags: rustix::fs::OFlags,
}

impl Terminal {
    fn save() -> Option<Self> {
        let stdout = std::io::stdout();
        let termios = rustix::termios::tcgetattr(&stdout).ok()?;
        let flags = rustix::fs::fcntl_getfl(&stdout).ok()?;
        Some(Self { termios, flags })
    }

    /// Writes the terminal frontend's leave sequences, puts the saved state back, and waits
    /// for the terminal to take what was written.
    fn restore(&self) {
        #[cfg(feature = "frontend-tui")]
        use std::os::fd::AsFd;
        let stdout = std::io::stdout();
        #[cfg(feature = "frontend-tui")]
        sighurt_tui::term::leave(stdout.as_fd());
        let _ = rustix::termios::tcsetattr(
            &stdout,
            rustix::termios::OptionalActions::Now,
            &self.termios,
        );
        let _ = rustix::fs::fcntl_setfl(&stdout, self.flags);
        drain();
    }
}

/// Waits, at most [`DRAIN`], until the terminal on stdout has taken everything written to it.
/// After the last crash the supervisor ends right after it has put the terminal back, and it is
/// the last to hold the terminal: on macOS what a terminal has not yet taken when its last
/// holder goes is thrown away, the leave sequences with it, and the terminal stayed in the
/// alternate screen (Linux keeps it for the reader).
fn drain() {
    let start = Instant::now();
    loop {
        let mut queued: libc::c_int = 0;
        // SAFETY: TIOCOUTQ writes one int, the bytes still queued for the terminal.
        let known =
            unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCOUTQ as _, &mut queued) } == 0;
        if !known || queued <= 0 || start.elapsed() >= DRAIN {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A signal's name ("SIGSEGV").
pub fn signal_name(signal: i32) -> String {
    let name = match signal {
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGABRT => "SIGABRT",
        libc::SIGBUS => "SIGBUS",
        libc::SIGILL => "SIGILL",
        libc::SIGFPE => "SIGFPE",
        libc::SIGTRAP => "SIGTRAP",
        libc::SIGSYS => "SIGSYS",
        libc::SIGKILL => "SIGKILL",
        libc::SIGTERM => "SIGTERM",
        libc::SIGINT => "SIGINT",
        libc::SIGHUP => "SIGHUP",
        libc::SIGQUIT => "SIGQUIT",
        libc::SIGUSR1 => "SIGUSR1",
        libc::SIGUSR2 => "SIGUSR2",
        libc::SIGPIPE => "SIGPIPE",
        libc::SIGALRM => "SIGALRM",
        libc::SIGXCPU => "SIGXCPU",
        libc::SIGXFSZ => "SIGXFSZ",
        other => return format!("signal {other}"),
    };
    name.to_owned()
}

/// One record of `crashes.log`: the time (UTC), sig's version, the frontend, the signal, the
/// browser's pid, how long it ran (to when it was reaped, its core dump included), and which
/// restart this is (`gave-up` when the supervisor gave up, `asked-to-end` when `sig` had been
/// asked to end). Nothing of any page.
fn record_line(
    at: SystemTime,
    frontend: &str,
    signal: i32,
    pid: libc::pid_t,
    ran: Duration,
    restart: &str,
) -> String {
    let secs = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!(
        "{} sig {} frontend={frontend} signal={} pid={pid} ran={:.1}s restart={restart}\n",
        utc(secs),
        env!("CARGO_PKG_VERSION"),
        signal_name(signal),
        ran.as_secs_f64(),
    )
}

/// `secs` since the epoch as `YYYY-MM-DDTHH:MM:SSZ`.
fn utc(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Howard Hinnant's civil_from_days.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// `existing` with `line` added, keeping the last [`MAX_RECORDS`] records within
/// [`MAX_LOG_BYTES`]. An unfinished last line (a write cut off) is dropped.
pub fn bound_log(existing: &str, line: &str) -> String {
    let complete = match existing.rfind('\n') {
        Some(end) => &existing[..=end],
        None => "",
    };
    let mut records: Vec<&str> = complete.split_inclusive('\n').collect();
    records.push(line);
    let mut start = records.len().saturating_sub(MAX_RECORDS);
    let mut size: usize = records[start..].iter().map(|r| r.len()).sum();
    while size > MAX_LOG_BYTES && start + 1 < records.len() {
        size -= records[start].len();
        start += 1;
    }
    records[start..].concat()
}

/// Adds `line` to the log at `path`, bounded ([`bound_log`]): the whole file written to a
/// temporary one (mode 0600) and renamed over it. The directory is made (0700) if missing.
fn append_record(path: &Path, line: &str) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no directory"))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let existing = match fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let text = bound_log(&existing, line);
    let temporary: PathBuf = path.with_extension("log.tmp");
    let _ = fs::remove_file(&temporary);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    /// A run that was not quick, of a `sig` nobody asked to end, after `crashes`.
    fn run(crashes: &[Duration], now: Duration) -> Run<'_> {
        Run {
            quick: false,
            asked_to_end: false,
            quick_before: 0,
            crashes,
            now,
        }
    }

    #[test]
    fn an_exit_passes_its_code_on() {
        for code in [0, 1, 2, 101, 255] {
            assert_eq!(
                decide(Ended::Exited(code), run(&[], S * 5)),
                Decision::Exit(code)
            );
            // Earlier crashes change nothing about an exit, nor does a wish to end.
            let earlier = [S, S * 2];
            let asked = Run {
                asked_to_end: true,
                ..run(&earlier, S * 3)
            };
            assert_eq!(decide(Ended::Exited(code), asked), Decision::Exit(code));
        }
    }

    #[test]
    fn a_signal_that_is_no_crash_ends_the_supervisor_by_it() {
        for signal in [
            libc::SIGKILL,
            libc::SIGTERM,
            libc::SIGINT,
            libc::SIGHUP,
            libc::SIGQUIT,
            libc::SIGUSR1,
            libc::SIGUSR2,
            libc::SIGPIPE,
            libc::SIGXCPU,
        ] {
            assert_eq!(
                decide(Ended::Killed(signal), run(&[S, S], S * 3)),
                Decision::Die(signal),
                "{}",
                signal_name(signal)
            );
        }
    }

    #[test]
    fn every_crash_signal_restarts_until_the_third_within_a_minute() {
        for signal in CRASH_SIGNALS {
            let now = S * 1000;
            let ended = Ended::Killed(signal);
            let gave_up = Decision::GiveUp {
                signal,
                each_quick: false,
            };
            assert_eq!(
                decide(ended, run(&[], now)),
                Decision::Restart { quick: false }
            );
            assert_eq!(
                decide(ended, run(&[now - S * 30], now)),
                Decision::Restart { quick: false }
            );
            assert_eq!(
                decide(ended, run(&[now - S * 50, now - S * 20], now)),
                gave_up
            );
            // One of the two earlier crashes fell out of the window: a restart.
            assert_eq!(
                decide(ended, run(&[now - S * 60, now - S * 20], now)),
                Decision::Restart { quick: false }
            );
            assert_eq!(
                decide(ended, run(&[now - S * 61, now - S * 59], now)),
                Decision::Restart { quick: false }
            );
            // Many old crashes don't count.
            let old: Vec<_> = (100..200).map(|n| S * n).collect();
            assert_eq!(
                decide(ended, run(&old, now)),
                Decision::Restart { quick: false }
            );
        }
    }

    #[test]
    fn a_quick_crash_is_said_so_and_the_third_in_a_row_is_the_last() {
        let ended = Ended::Killed(libc::SIGSEGV);
        let quick = |quick_before, crashes, now| Run {
            quick: true,
            quick_before,
            ..run(crashes, now)
        };
        assert_eq!(
            decide(ended, quick(0, &[], S)),
            Decision::Restart { quick: true }
        );
        // Slow core dumps keep the crashes more than a minute apart: the clock's rule would
        // start a fourth browser, and a fifth.
        let apart = [S * 100, S * 200];
        assert_eq!(
            decide(ended, quick(1, &apart[..1], S * 200)),
            Decision::Restart { quick: true }
        );
        assert_eq!(
            decide(ended, quick(2, &apart, S * 300)),
            Decision::GiveUp {
                signal: libc::SIGSEGV,
                each_quick: true
            }
        );
        // A crash that was not quick breaks the row.
        assert_eq!(
            decide(ended, run(&apart, S * 300)),
            Decision::Restart { quick: false }
        );
        // Quick or not, the third within the window gives up.
        assert_eq!(
            decide(ended, quick(0, &[S * 10, S * 15], S * 16)),
            Decision::GiveUp {
                signal: libc::SIGSEGV,
                each_quick: false
            }
        );
    }

    #[test]
    fn a_browser_asked_to_end_is_not_started_again_after_its_crash() {
        for signal in CRASH_SIGNALS {
            let asked = Run {
                asked_to_end: true,
                ..run(&[], S * 5)
            };
            assert_eq!(decide(Ended::Killed(signal), asked), Decision::End(signal));
        }
    }

    #[test]
    fn the_log_keeps_the_last_200_records_within_64_kib() {
        let line = |n: usize| format!("record {n}\n");
        let mut log = String::new();
        for n in 0..250 {
            log = bound_log(&log, &line(n));
        }
        let records: Vec<_> = log.lines().collect();
        assert_eq!(records.len(), MAX_RECORDS);
        assert_eq!(records[0], "record 50");
        assert_eq!(records[199], "record 249");
        // Long records: the bytes bound first.
        let long = |n: usize| format!("{n:04}{}\n", "x".repeat(995));
        let mut log = String::new();
        for n in 0..100 {
            log = bound_log(&log, &long(n));
        }
        assert!(log.len() <= MAX_LOG_BYTES, "{}", log.len());
        assert_eq!(log.len(), 65 * 1000);
        assert!(log.ends_with(&long(99)));
        assert!(log.starts_with("0035"));
        // A torn last line is dropped; the new one always stays, even alone over the bound.
        assert_eq!(bound_log("a\nb", "c\n"), "a\nc\n");
        let huge = "y".repeat(MAX_LOG_BYTES * 2) + "\n";
        assert_eq!(bound_log("a\n", &huge), huge);
    }

    #[test]
    fn a_record_says_when_what_and_how_long_and_nothing_of_a_page() {
        let at = UNIX_EPOCH + Duration::from_secs(1_795_960_987);
        let line = record_line(
            at,
            "tui",
            libc::SIGSEGV,
            4242,
            Duration::from_millis(12_345),
            "2",
        );
        assert_eq!(
            line,
            format!(
                "2026-11-29T14:03:07Z sig {} frontend=tui signal=SIGSEGV pid=4242 ran=12.3s \
                 restart=2\n",
                env!("CARGO_PKG_VERSION")
            )
        );
        let line = record_line(at, "gui", libc::SIGABRT, 1, S, "gave-up");
        assert!(line.ends_with("signal=SIGABRT pid=1 ran=1.0s restart=gave-up\n"));
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(signal_name(64), "signal 64");
    }

    #[test]
    fn the_log_is_private_and_bounded_on_disk() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("crashes.log");
        for n in 0..210 {
            append_record(&path, &format!("r{n}\n")).unwrap();
        }
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), MAX_RECORDS);
        assert!(text.starts_with("r10\n"));
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["crashes.log"]);
    }
}
