//! `sig`, the Sighurt browser executable.
//!
//! Process-wide setup and the choice of frontend. Setup follows decision 26, before any engine
//! starts: the panic hook logs and never exits; rustls gets the aws-lc-rs provider; the one
//! `log` logger is Servo's when Servo is compiled in and enabled, `env_logger` otherwise (the
//! frontend's launch does that). SIGUSR1 prints the diagnostics, SIGTERM, SIGINT and SIGHUP quit
//! cleanly (the session is saved; the terminal frontend replaces SIGHUP's handler with its own);
//! their handlers only raise the request's flag and write to a pipe that wakes the loop.
//! SIGXFSZ is caught and does nothing, so a
//! write over the file size limit (`ulimit -f`) fails with EFBIG, as one to a full disk does,
//! instead of killing `sig`; children get the default back at exec. With WPE WebKit
//! compiled in, its JavaScriptCore suspends threads with SIGUSR2 instead of SIGUSR1
//! (`keep_webkit_off_sigusr1`). The one forced exit is the runtime's, after an engine that could
//! not shut down (decision 54), and the frontend is asked to clean up first.
//!
//! Two frontends drive one session machinery: with the `frontend-gui` feature the Wayland window
//! (`sighurt_gui::run`) and with `frontend-tui` the terminal (`sighurt_tui::run`). `--gui` and
//! `--tui` pick one; without either, `sig` opens in the terminal when stdout is one and `TERM`
//! isn't `dumb`, and in a window otherwise (decision 89). A build with one frontend says so when
//! asked for the other. On Windows a console has no `TERM`, so a console on stdout is the
//! terminal there unless `TERM` says `dumb`. Windows has no signals: a console control handler
//! quits cleanly for Ctrl+C, Ctrl+Break and the console closing (a second Ctrl+C or Ctrl+Break
//! while that quit is under way ends the process at once), and setting the named event
//! `Local\sighurt-report-<pid>` asks for the report, as SIGUSR1 does on Unix
//! (docs/rewrite/PORTING.md).
//! On Unix an interactive run forks before any of that (`supervise`): the process started is
//! the crash supervisor, which passes signals on, ends as the browser ended and starts it again
//! after a crash; its child is the browser (`docs/rewrite/recover-2026-11-29.md`).
//! `--tab [ADDRESS...]` first hands the addresses to the `sig` already running, over the socket
//! beside its session lock (`sighurt_runtime::remote`), and ends when that `sig` took them; with
//! none running it goes on as if it had not been given. It runs before the fork, so before
//! any thread, engine, window or terminal.
//! `--dump URL` needs neither: it prints the page as text from a session with no terminal
//! (`sighurt_tui::dump`).
//!
//! The experience is `run`'s argument (docs/rewrite/customization-2026-11-29.md, B): `main`
//! passes the configuration crate's `configure()`, `run` checks it once (`Checked`) and hands
//! it to the frontend. `--check-config` prints what is wrong with it and with the
//! configuration file, for each frontend the build has.
//!
//! Must not own: browser policy (the core), the owner loop (the frontend), drawing (the chrome
//! and the engines), or any engine's internals.
//!
//! Sighurt is based on Oxide by Nikhil Ranjan (<https://github.com/niklabh/oxide>).

// The `#[global_allocator]` is servo-allocator's (jemalloc with `alloc-jemalloc`).
#[cfg(feature = "alloc-jemalloc")]
use servo_allocator as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use sighurt_core::config::DEFAULT_CONFIG;
use sighurt_core::router;
use sighurt_core::OpenRequest;
use sighurt_runtime::registry::Checked;
use sighurt_runtime::signals::Signals;

#[cfg(unix)]
mod supervise;

const USAGE: &str = "\
Usage: sig [OPTIONS] [URL|PATH ...]

Opens each URL or file in its own tab, or the home page when none is given. In a terminal
(stdout is one and TERM isn't dumb) sig runs in it, showing pages as kitty graphics; otherwise
it opens a Wayland window.

Options:
      --check-config       Print the experience compiled into sig (the file SIGHURT_EXPERIENCE
                           named when sig was built) and every problem of it and of the
                           configuration file, and exit: 1 when there is one
      --default-config     Print the built-in configuration and exit
      --dump URL           Print URL's page as reflowed text with numbered links on stdout and
                           exit, with no terminal or window (needs an engine that gives page
                           text: Servo, WPE WebKit or the demo engine); exit code 2 on a timeout
      --width N            With --dump, wrap to N columns (default 80)
      --timeout SECS       With --dump, give up after SECS seconds (default 30)
      --diagnostics FILE   Write the diagnostics to FILE as JSON at exit and on SIGUSR1
      --engine ENGINE      The engine this run starts with, overriding [engines] default
      --tab                Hand the addresses to the sig that is already running, which opens
                           them as tabs (no address: one new tab), and exit; when none is
                           running, or --engine is given, start a sig as without --tab. For
                           desktop entries: Exec=sig --tab %U. Not with --dump or --check-config
      --gui                Open a Wayland window, even from a terminal
      --tui                Run in the terminal on stdout. Its log, and anything else written
                           to stderr, goes to $XDG_STATE_HOME/sighurt/tui.log
                           (~/.local/state/sighurt/tui.log); the directory is created
      --no-restart         Don't start sig again after a crash (no supervisor process)
  -h, --help               Print this help and exit
  -V, --version            Print the version and exit

Environment:
  SIG_DIAG=1      Print a diagnostics line for every page frame and chrome paint on stderr
  SIG_AUDIT_GL=1  Count Servo's GL reads of page pixels too (times every GL call; for tests)
  RUST_LOG        Log filter, such as RUST_LOG=debug
  SIG_NO_RESTART  Set (to anything): as --no-restart

Signals: SIGUSR1 prints the diagnostics on stderr; SIGTERM, SIGINT and SIGHUP quit, saving the
tabs.

After a crash (SIGSEGV, SIGABRT, ...) sig starts again with its tabs restored and records the
crash in $XDG_STATE_HOME/sighurt/crashes.log; the third crash within a minute ends it. The process
the shell started supervises the browser and passes signals on to it (not on Windows).
";

/// What the command line asks for.
struct Args {
    /// URLs and paths to open, as the core takes them.
    open: Vec<OpenRequest>,
    /// Where to write the diagnostics as JSON.
    diagnostics: Option<PathBuf>,
    /// The engine this run starts with, overriding `[engines] default`.
    engine: Option<String>,
    /// `--gui` or `--tui`, if given.
    frontend: Option<Choice>,
    /// `--dump URL`, with its `--width` and `--timeout`.
    dump: Option<Dump>,
    /// `--no-restart`: no crash supervisor.
    no_restart: bool,
    /// `--check-config`.
    check_config: bool,
    /// `--tab`: hand the addresses to the running `sig` first.
    tab: bool,
}

/// What `--dump` is asked for. Only the terminal frontend runs it.
#[cfg_attr(not(feature = "frontend-tui"), allow(dead_code))]
struct Dump {
    open: OpenRequest,
    width: u16,
    timeout: u64,
}

/// Which frontend runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Gui,
    Tui,
}

/// The command line: arguments to run with, or the exit code of an option that did its job.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, ExitCode> {
    let mut parsed = Args {
        open: Vec::new(),
        diagnostics: None,
        engine: None,
        frontend: None,
        dump: None,
        no_restart: false,
        check_config: false,
        tab: false,
    };
    let (mut width, mut timeout) = (None, None);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_out(format_args!("{USAGE}"));
                return Err(ExitCode::SUCCESS);
            }
            "-V" | "--version" => {
                print_out(format_args!(
                    "sig {} (Sighurt, based on Oxide by Nikhil Ranjan)\n\
                     License AGPL-3.0-or-later <https://gnu.org/licenses/agpl.html>; \
                     Oxide's code is Apache-2.0. There is NO WARRANTY.\n",
                    env!("CARGO_PKG_VERSION")
                ));
                return Err(ExitCode::SUCCESS);
            }
            "--default-config" => {
                print_out(format_args!("{DEFAULT_CONFIG}"));
                return Err(ExitCode::SUCCESS);
            }
            "--check-config" => parsed.check_config = true,
            "--diagnostics" => match args.next() {
                Some(file) => parsed.diagnostics = Some(file.into()),
                None => return Err(usage_error("--diagnostics needs a file")),
            },
            "--engine" => match args.next() {
                Some(name) => parsed.engine = Some(name),
                None => return Err(usage_error("--engine needs an engine")),
            },
            "--dump" => match args.next() {
                Some(url) => {
                    parsed.dump = Some(Dump {
                        open: open_request(&url),
                        width: 80,
                        timeout: 30,
                    })
                }
                None => return Err(usage_error("--dump needs a URL")),
            },
            "--width" | "--timeout" => {
                let value = args.next().and_then(|v| v.parse::<u64>().ok());
                match (arg.as_str(), value) {
                    ("--width", Some(n @ 1..=1000)) => width = Some(n as u16),
                    ("--timeout", Some(n @ 1..=86_400)) => timeout = Some(n),
                    ("--width", _) => {
                        return Err(usage_error("--width needs a number from 1 to 1000"))
                    }
                    _ => return Err(usage_error("--timeout needs a number of seconds")),
                }
            }
            "--no-restart" => parsed.no_restart = true,
            "--tab" => parsed.tab = true,
            "--gui" | "--tui" => {
                let choice = if arg == "--gui" {
                    Choice::Gui
                } else {
                    Choice::Tui
                };
                if parsed.frontend.is_some_and(|chosen| chosen != choice) {
                    return Err(usage_error("--gui and --tui exclude each other"));
                }
                parsed.frontend = Some(choice);
            }
            option if option.starts_with('-') && option.len() > 1 => {
                return Err(usage_error(&format!("unknown option {option}")))
            }
            _ => parsed.open.push(open_request(&arg)),
        }
    }
    if parsed.tab && (parsed.dump.is_some() || parsed.check_config) {
        return Err(usage_error("--tab excludes --dump and --check-config"));
    }
    if parsed.tab && cfg!(not(unix)) {
        return Err(usage_error("--tab is not available on this system"));
    }
    match &mut parsed.dump {
        Some(_) if parsed.frontend.is_some() => {
            return Err(usage_error("--dump excludes --gui and --tui"))
        }
        Some(dump) => {
            dump.width = width.unwrap_or(dump.width);
            dump.timeout = timeout.unwrap_or(dump.timeout);
            if !parsed.open.is_empty() {
                return Err(usage_error(
                    "--dump takes one URL, and nothing else to open",
                ));
            }
        }
        None if width.is_some() || timeout.is_some() => {
            return Err(usage_error("--width and --timeout are for --dump"))
        }
        None => {}
    }
    Ok(parsed)
}

/// Writes `text` to stdout. `print!` panics when stdout is a closed pipe
/// (`sig --default-config | head`); what does not arrive there is the reader's choice.
fn print_out(text: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let _ = std::io::stdout().lock().write_fmt(text);
}

fn usage_error(message: &str) -> ExitCode {
    eprint!("sig: {message}\n\n{USAGE}");
    ExitCode::from(2)
}

/// A path that exists becomes an absolute `file:` URL; anything else is left for the core to
/// read as an address or a search.
fn open_request(arg: &str) -> OpenRequest {
    let path = Path::new(arg);
    let input = match path.exists() {
        true => router::file_url(&std::path::absolute(path).unwrap_or_else(|_| path.into())),
        false => arg.to_owned(),
    };
    OpenRequest {
        input,
        engine: None,
    }
}

/// The frontend to run (decision 89): the one asked for, else the terminal when stdout is one
/// (`terminal`) and `term` (`TERM`) names a terminal that isn't `dumb`, else the window. The
/// terminal needs the `frontend-tui` feature and a terminal, the window the `frontend-gui`
/// feature; asking for one without what it needs is an error saying which.
fn choose(asked: Option<Choice>, terminal: bool, term: Option<&str>) -> Result<Choice, String> {
    let (gui, tui) = (
        cfg!(feature = "frontend-gui"),
        cfg!(feature = "frontend-tui"),
    );
    let no_gui = "this sig was built without the window (feature frontend-gui)";
    match asked {
        Some(Choice::Gui) if !gui => Err(no_gui.into()),
        Some(Choice::Tui) if !tui => {
            Err("this sig was built without the terminal frontend (feature frontend-tui)".into())
        }
        Some(Choice::Tui) if !terminal => {
            Err("--tui needs a terminal, and stdout isn't one".into())
        }
        Some(choice) => Ok(choice),
        None if tui && terminal && names_a_terminal(term) => Ok(Choice::Tui),
        None if gui => Ok(Choice::Gui),
        None if tui => Err(format!(
            "{no_gui}; run it in a terminal (stdout one, and TERM set and not dumb)"
        )),
        None => {
            Err("this sig was built with no frontend (features frontend-gui, frontend-tui)".into())
        }
    }
}

/// Whether `TERM` names a terminal the frontend can use: set and not `dumb`. A Windows console
/// sets none, so there no `TERM` is a terminal too.
fn names_a_terminal(term: Option<&str>) -> bool {
    match term {
        Some(term) => !term.is_empty() && term != "dumb",
        None => cfg!(windows),
    }
}

/// The panic hook of decision 26: the default report, logged too, and never an exit. A
/// function of the experience that panics inside its guard (`sighurt_core::guard`) is caught,
/// and its payload may hold page text: only that it panicked is logged.
fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if sighurt_core::guard::guarded() {
            log::error!(
                "a guarded call panicked (a function of the experience, or a picture's decoder); \
                 sig carries on (see the notice)"
            );
            return;
        }
        // Panics Servo catches itself (image decoding).
        #[cfg(feature = "engine-servo")]
        if sighurt_engine_servo::should_panic_hook_suppress_termination() {
            return;
        }
        // Servo turns a script thread's logged panic into `notify_crashed`.
        log::error!("panic: {info}");
        default(info);
    }));
}

/// Gives WebKit's JavaScriptCore SIGUSR2 for suspending threads (`JSC_SIGNAL_FOR_GC`), unless
/// the environment names a signal already. Its default is SIGUSR1, `sig`'s diagnostics signal:
/// WebKit's handler would replace `sig`'s, and a SIGUSR1 sent to `sig` would suspend the thread
/// that took it, for good (decision 78). Changes the environment, so it runs before any thread.
#[cfg(feature = "engine-wpe")]
fn keep_webkit_off_sigusr1() {
    if std::env::var_os("JSC_SIGNAL_FOR_GC").is_none() {
        std::env::set_var("JSC_SIGNAL_FOR_GC", libc::SIGUSR2.to_string());
    }
}

/// WebKit settings its web processes inherit, unless the environment sets them already: no GL
/// video sink, which paints H.264 and AV1 from software decoders solid green (it imports their
/// YU12 DMA-BUFs; `experiments/wpe-issues/REPORT.md`), no accessibility bus, which `sig`
/// doesn't provide (each web process warned that it couldn't connect), and on NVIDIA DRM
/// drivers, Skia CPU tile painting (`WEBKIT_SKIA_ENABLE_CPU_RENDERING=1`). WebKit's GPU tiles
/// come out black, without a word, when the GPU's memory is nearly full, and are painted only
/// as the page is scrolled or touched: with a language model holding 7.6 of an RTX 4060's
/// 8.2 GB, seven of eight sites were 94 to 99 % black, and none with CPU tiles (6 December
/// 2026, decision 180). The price, measured the same day: the same frames, and about 31 % more
/// CPU in the web process while a page scrolls. Presentation stays zero-copy DMA-BUF and WebGL
/// stays on the GPU. `WEBKIT_SKIA_ENABLE_CPU_RENDERING=0` in the environment keeps GPU tiles.
/// Changes the environment, so it runs before any thread.
#[cfg(feature = "engine-wpe")]
fn webkit_environment() {
    for (name, value) in [
        ("WEBKIT_GST_DISABLE_GL_SINK", "1"),
        ("WEBKIT_A11Y_BUS_ADDRESS", ""),
    ] {
        if std::env::var_os(name).is_none() {
            std::env::set_var(name, value);
        }
    }
    if std::env::var_os("WEBKIT_SKIA_ENABLE_CPU_RENDERING").is_none() && has_nvidia_drm() {
        std::env::set_var("WEBKIT_SKIA_ENABLE_CPU_RENDERING", "1");
    }
}

/// Whether any DRM device on this host is bound to the `nvidia` kernel driver.
#[cfg(feature = "engine-wpe")]
fn has_nvidia_drm() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        if !name.starts_with("card") || name.contains('-') {
            return false;
        }
        std::fs::read_link(entry.path().join("device/driver"))
            .ok()
            .and_then(|link| link.file_name().map(|f| f == "nvidia"))
            .unwrap_or(false)
    })
}

/// The signals `sig` handles: each handler raises its request's flag, then writes a byte to a
/// pipe to wake the loop (`sighurt_runtime::signals`). SIGXFSZ gets a handler that does
/// nothing: the write that went over the limit then fails with EFBIG.
#[cfg(unix)]
fn install_signal_handlers() -> std::io::Result<Signals> {
    use sighurt_runtime::signals::{request_for, Pending};
    use std::sync::Arc;
    // SAFETY: the action does nothing.
    unsafe { signal_hook_registry::register(libc::SIGXFSZ, || {})? };
    let (read, write) = signal_pipe()?;
    let write = Arc::new(write);
    let pending = Arc::new(Pending::default());
    for signal in [libc::SIGUSR1, libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        let write = Arc::clone(&write);
        let pending = Arc::clone(&pending);
        let request = request_for(signal).expect("each of these asks for something");
        // SAFETY: the action stores to an atomic flag (lock-free) and calls write(2) on a
        // non-blocking pipe, both async-signal-safe; it allocates nothing and takes no lock. A
        // full pipe loses the byte, not the request: the flag holds it, and the full pipe
        // wakes the loop anyway.
        unsafe {
            signal_hook_registry::register(signal, move || {
                pending.raise(request);
                let _ = rustix::io::write(&*write, &[signal as u8]);
            })?;
        }
    }
    Ok(Signals::from_pipe(read, pending))
}

/// A close-on-exec, non-blocking pipe.
#[cfg(all(unix, not(target_vendor = "apple")))]
fn signal_pipe() -> std::io::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use rustix::pipe::{pipe_with, PipeFlags};
    Ok(pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?)
}

/// A close-on-exec, non-blocking pipe. macOS has no `pipe2`; nothing can fork between the two
/// steps, since `main` makes it before any thread starts.
#[cfg(target_vendor = "apple")]
fn signal_pipe() -> std::io::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    let (read, write) = rustix::pipe::pipe()?;
    for end in [&read, &write] {
        rustix::io::fcntl_setfd(end, rustix::io::FdFlags::CLOEXEC)?;
        rustix::io::ioctl_fionbio(end, true)?;
    }
    Ok((read, write))
}

/// The console control handler, which sends a quit for Ctrl+C, Ctrl+Break, and the console
/// closing, the user logging off or the system shutting down. For the last three Windows ends
/// the process when the handler returns, so it does not return: the owner loop quits and
/// `main` returns, which ends the process with the session saved (Windows allows 5 s after a
/// close). A second Ctrl+C or Ctrl+Break is left to the default handler, which ends the process
/// at once. And Windows' SIGUSR1: a thread that sends a report each time the auto-reset event
/// [`report_event_name`] is set, at most one a second. The event has the default security of
/// the user's token, so only the user (and the system) can set it, as only they can signal `sig`
/// on Unix. An event of that name that already exists is not `sig`'s (another process made it,
/// perhaps set and manual-reset, which would ask for a report on every wait): it is let go, and
/// this `sig` takes no report requests.
#[cfg(windows)]
fn install_signal_handlers() -> std::io::Result<Signals> {
    use sighurt_runtime::signals::{Request, Sender};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;
    use windows_sys::core::BOOL;
    use windows_sys::Win32::System::Console::{
        SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT, CTRL_LOGOFF_EVENT,
        CTRL_SHUTDOWN_EVENT,
    };

    static SENDER: OnceLock<Sender> = OnceLock::new();
    static QUITTING: AtomicBool = AtomicBool::new(false);

    unsafe extern "system" fn handler(event: u32) -> BOOL {
        let Some(sender) = SENDER.get() else {
            return 0;
        };
        match event {
            CTRL_C_EVENT | CTRL_BREAK_EVENT => {
                if QUITTING.swap(true, Ordering::AcqRel) {
                    return 0;
                }
                sender.send(Request::Quit);
                1
            }
            CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT => {
                QUITTING.store(true, Ordering::Release);
                sender.send(Request::Quit);
                loop {
                    std::thread::park();
                }
            }
            _ => 0,
        }
    }

    let (sender, signals) = Signals::channel();
    let _ = SENDER.set(sender.clone());
    // SAFETY: the handler only reads statics and sends on a queue; it runs on a thread of its
    // own that Windows starts.
    if unsafe { SetConsoleCtrlHandler(Some(handler), 1) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // Before any logger: on stderr, which is still the console's (or the dump's) here.
    if let Err(error) = report_requests(sender) {
        eprintln!("sig: no report requests: {error}");
    }
    Ok(signals)
}

/// The name of the event that asks this process for a report: `Local\sighurt-report-<pid>`.
#[cfg(windows)]
fn report_event_name(pid: u32) -> String {
    format!("Local\\sighurt-report-{pid}")
}

/// Starts the thread that sends a report each time this process's report event is set.
#[cfg(windows)]
fn report_requests(sender: sighurt_runtime::signals::Sender) -> std::io::Result<()> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};

    let name: Vec<u16> = report_event_name(std::process::id())
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: an auto-reset event, not set, with the token's default security and a
    // NUL-terminated name.
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
    if event.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: read at once after the call that set it.
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // SAFETY: a handle just returned, owned by nothing else; dropped (closed) if not ours.
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    if existed {
        return Err(std::io::Error::other(format!(
            "{} already exists, made by another process",
            report_event_name(std::process::id())
        )));
    }
    std::thread::Builder::new()
        .name("sighurt-report".into())
        .spawn(move || loop {
            // SAFETY: the event this thread owns.
            if unsafe { WaitForSingleObject(event.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0 {
                return;
            }
            sender.send(sighurt_runtime::signals::Request::Report);
            // Requests set meanwhile wait (an auto-reset event holds one): one a second at most.
            std::thread::sleep(std::time::Duration::from_secs(1));
        })?;
    Ok(())
}

/// No signal reaches the loop here (see the module documentation).
#[cfg(not(any(unix, windows)))]
fn install_signal_handlers() -> std::io::Result<Signals> {
    Ok(Signals::none())
}

/// `--tab`: gives `open` to the `sig` listening in this run's state directory. Whether it took
/// them; if not, the caller starts `sig` itself. The activation token the desktop gave this
/// process goes along when it is one the protocol takes.
fn hand_over(open: &[OpenRequest]) -> bool {
    let Some(socket) = sighurt_runtime::remote::socket_path() else {
        return false;
    };
    let addresses: Vec<String> = open.iter().map(|o| o.input.clone()).collect();
    let token = std::env::var("XDG_ACTIVATION_TOKEN")
        .ok()
        .filter(|t| !t.is_empty() && t.len() <= sighurt_runtime::remote::MAX_TOKEN)
        .filter(|t| t.bytes().all(|b| b.is_ascii_graphic()));
    match sighurt_runtime::remote::send(&socket, &addresses, token.as_deref()) {
        Ok(()) => true,
        Err(why) => {
            log::debug!("--tab: no running sig took the addresses: {why}");
            false
        }
    }
}

fn main() -> ExitCode {
    run(sighurt_config_example::configure())
}

// With no frontend every arm of the frontend's match is unreachable, and so is what follows it.
#[cfg_attr(
    not(any(feature = "frontend-gui", feature = "frontend-tui")),
    allow(unreachable_code, unused_variables)
)]
fn run(experience: sighurt_config::Experience) -> ExitCode {
    #[cfg(feature = "engine-wpe")]
    {
        keep_webkit_off_sigusr1();
        webkit_environment();
    }
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(code) => return code,
    };
    // Before anything starts: the running `sig`, if there is one, takes the addresses.
    if args.tab && args.engine.is_none() && hand_over(&args.open) {
        return ExitCode::SUCCESS;
    }
    // Built and checked once, for both frontends.
    let experience = Checked::new(experience);
    // Like `--dump`, never supervised: it starts nothing and ends here.
    if args.check_config {
        let config = sighurt_runtime::persistence::Paths::from_env().config;
        let (report, fine) = check_config(&experience, config.as_deref());
        print_out(format_args!("{report}"));
        return if fine {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let terminal = std::io::IsTerminal::is_terminal(&std::io::stdout());
    let term = std::env::var("TERM").ok();
    // `--dump` runs neither frontend (parse_args refuses it with --gui or --tui), so a build
    // without the window can dump with stdout redirected.
    let chosen = match args.dump {
        Some(_) => Ok(Choice::Tui),
        None => choose(args.frontend, terminal, term.as_deref()),
    };
    let frontend = match chosen {
        Ok(frontend) => frontend,
        Err(error) => {
            eprintln!("sig: {error}");
            return ExitCode::from(2);
        }
    };
    // Before any thread, engine, window or terminal: the crash supervisor forks here, and only
    // the browser comes back (docs/rewrite/recover-2026-11-29.md).
    #[cfg(unix)]
    let after_crash = match args.dump.is_none()
        && !args.no_restart
        && std::env::var_os("SIG_NO_RESTART").is_none()
    {
        true => supervise::start(
            if frontend == Choice::Tui {
                "tui"
            } else {
                "gui"
            },
            frontend == Choice::Tui,
        ),
        false => None,
    };
    #[cfg(not(unix))]
    let after_crash: Option<sighurt_core::AfterCrash> = None;
    install_panic_hook();
    if rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .is_err()
    {
        log::warn!("a TLS provider was already installed");
    }
    let signals = match install_signal_handlers() {
        Ok(signals) => signals,
        Err(error) => {
            eprintln!("sig: cannot handle signals: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(dump) = args.dump {
        return run_dump(dump, args.engine, experience, signals);
    }
    // The core applies this on top of the configuration, including every reload. It has to be
    // set on this thread: that is the thread that reads the configuration.
    sighurt_core::set_starting_engine(args.engine);
    // Typed: a build with no frontend has only unreachable arms.
    let result: Result<ExitCode, String> = match frontend {
        #[cfg(feature = "frontend-gui")]
        Choice::Gui => {
            let options = sighurt_gui::Options {
                open: args.open,
                diagnostics: args.diagnostics,
                after_crash,
                experience,
            };
            sighurt_gui::run(options, signals).map_err(|error| {
                let no_display = std::env::var_os("WAYLAND_DISPLAY").is_none();
                match no_display && cfg!(feature = "frontend-tui") {
                    true => format!("{error} (no WAYLAND_DISPLAY; in a terminal, try sig --tui)"),
                    false => error,
                }
            })
        }
        #[cfg(feature = "frontend-tui")]
        Choice::Tui => {
            let options = sighurt_tui::Options {
                open: args.open,
                diagnostics: args.diagnostics,
                after_crash,
                experience,
            };
            sighurt_tui::run(options, signals)
        }
        #[cfg(not(feature = "frontend-gui"))]
        Choice::Gui => unreachable!("`choose` refuses the window without frontend-gui"),
        #[cfg(not(feature = "frontend-tui"))]
        Choice::Tui => unreachable!("`choose` refuses the terminal without frontend-tui"),
    };
    match result {
        Ok(code) => code,
        Err(error) => failed(&error),
    }
}

/// Prints a failure to start or run and gives the exit status: 2 when the configuration file
/// stopped the start (`sighurt_runtime::persistence::DID_NOT_START`, a usage error like bad
/// arguments), 1 otherwise.
fn failed(error: &str) -> ExitCode {
    eprintln!("sig: {error}");
    if error.ends_with(sighurt_runtime::persistence::DID_NOT_START) {
        ExitCode::from(2)
    } else {
        ExitCode::FAILURE
    }
}

/// `--dump`: the page as text on stdout, in a session with no terminal and no window. `engine`
/// is `--engine`; without it, the engine the routing names when that one gives page text, else
/// one that does (WPE WebKit first).
#[cfg(feature = "frontend-tui")]
fn run_dump(dump: Dump, engine: Option<String>, experience: Checked, signals: Signals) -> ExitCode {
    let mut open = dump.open;
    open.engine = engine;
    let options = sighurt_tui::DumpOptions {
        open,
        width: dump.width,
        timeout: std::time::Duration::from_secs(dump.timeout),
        experience,
    };
    match sighurt_tui::dump(options, &signals) {
        Ok(code) => code,
        Err(error) => failed(&error),
    }
}

#[cfg(not(feature = "frontend-tui"))]
fn run_dump(_: Dump, _: Option<String>, _: Checked, _: Signals) -> ExitCode {
    eprintln!("sig: this sig was built without the terminal frontend (feature frontend-tui)");
    ExitCode::from(2)
}

/// Which experience this `sig` was built with: the file `SIGHURT_EXPERIENCE` named when it was
/// built, or the configuration crate's own (which a build may have patched).
fn experience_source() -> String {
    match option_env!("SIGHURT_EXPERIENCE") {
        Some(file) if !file.is_empty() => format!("{file} (SIGHURT_EXPERIENCE)"),
        _ => "sighurt-config-example's configure()".into(),
    }
}

/// `--check-config`: what is wrong with `experience` and with the configuration file at
/// `config` (none: the built-in one), for each frontend this build has, and whether nothing is.
#[cfg_attr(
    not(any(feature = "frontend-gui", feature = "frontend-tui")),
    allow(unused_variables, unused_mut)
)]
#[allow(clippy::vec_init_then_push)]
fn check_config(experience: &Checked, config: Option<&Path>) -> (String, bool) {
    use std::fmt::Write;
    let mut report = format!("experience: {}\n", experience_source());
    let listed = |report: &mut String, problems: &[String]| {
        for problem in problems {
            let _ = writeln!(report, "  - {problem}");
        }
    };
    let mut fine = experience.problems().is_empty();
    match fine {
        true => report.push_str("experience: no problems\n"),
        false => {
            let _ = writeln!(
                report,
                "experience: {} problems (sig would run its default experience instead):",
                experience.problems().len()
            );
            listed(&mut report, experience.problems());
        }
    }
    let file = match config {
        Some(path) if path.exists() => path.display().to_string(),
        Some(path) => format!(
            "the built-in configuration ({} does not exist)",
            path.display()
        ),
        None => "the built-in configuration".to_owned(),
    };
    // One push per frontend the build has: each is behind its feature.
    let mut frontends: Vec<(&str, sighurt_core::Environment)> = Vec::new();
    #[cfg(feature = "frontend-gui")]
    frontends.push(("window", sighurt_gui::environment(experience.clone())));
    #[cfg(feature = "frontend-tui")]
    frontends.push(("terminal", sighurt_tui::environment(experience.clone())));
    let ours = experience.notices();
    for (name, env) in frontends {
        match sighurt_runtime::persistence::check_config(config, &env) {
            Ok(notices) => {
                let notices: Vec<String> =
                    notices.into_iter().filter(|n| !ours.contains(n)).collect();
                let _ = writeln!(report, "{file}, in the {name}: no problems");
                listed(&mut report, &notices);
            }
            Err(problems) => {
                fine = false;
                let _ = writeln!(
                    report,
                    "{file}, in the {name}: {} problems:",
                    problems.len()
                );
                listed(&mut report, &problems);
            }
        }
    }
    (report, fine)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, ExitCode> {
        parse_args(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn paths_become_file_urls_and_the_rest_stays() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("page.html");
        std::fs::write(&file, "").unwrap();
        let parsed = args(&[file.to_str().unwrap(), "example.com", "demo:pattern"])
            .ok()
            .unwrap();
        let inputs: Vec<_> = parsed.open.iter().map(|r| r.input.as_str()).collect();
        assert_eq!(
            inputs,
            [
                // Windows' drive path is `/C:/…`, with forward slashes.
                format!(
                    "file://{}{}",
                    if cfg!(windows) { "/" } else { "" },
                    file.display()
                        .to_string()
                        .replace(std::path::MAIN_SEPARATOR, "/")
                )
                .as_str(),
                "example.com",
                "demo:pattern"
            ]
        );
    }

    #[test]
    fn options() {
        let parsed = args(&["--diagnostics", "/tmp/d.json", "x"]).ok().unwrap();
        assert_eq!(parsed.diagnostics, Some(PathBuf::from("/tmp/d.json")));
        assert_eq!(parsed.open.len(), 1);
        assert!(args(&["--diagnostics"]).is_err());
        assert!(args(&["--frobnicate"]).is_err());
        assert!(args(&["--version"]).is_err());
    }

    #[test]
    fn engine_is_the_engine_this_run_starts_with() {
        let parsed = args(&["--engine", "wpe", "example.com"]).ok().unwrap();
        assert_eq!(parsed.engine.as_deref(), Some("wpe"));
        assert_eq!(parsed.open.len(), 1);
        assert_eq!(parsed.open[0].input, "example.com");
        assert!(args(&["--engine"]).is_err());
        assert!(args(&["--nope"]).is_err());
        assert!(USAGE.contains("--engine ENGINE"));
    }

    #[test]
    fn dump_takes_a_url_a_width_and_a_timeout() {
        let parsed = args(&["--dump", "example.com", "--width", "100"])
            .ok()
            .unwrap();
        let dump = parsed.dump.unwrap();
        assert_eq!(
            (dump.open.input.as_str(), dump.width, dump.timeout),
            ("example.com", 100, 30)
        );
        let parsed = args(&["--timeout", "5", "--dump", "x"]).ok().unwrap();
        assert_eq!(parsed.dump.map(|d| (d.width, d.timeout)), Some((80, 5)));
        assert!(args(&["--dump"]).is_err());
        assert!(args(&["--dump", "x", "--width", "0"]).is_err());
        assert!(args(&["--dump", "x", "--width", "wide"]).is_err());
        assert!(args(&["--dump", "x", "--tui"]).is_err());
        assert!(args(&["--dump", "x", "y"]).is_err());
        assert!(args(&["--width", "20"]).is_err());
        assert!(USAGE.contains("--dump URL"));
    }

    #[cfg(unix)]
    #[test]
    fn tab_keeps_its_addresses_and_excludes_dump_and_check_config() {
        let parsed = args(&["--tab", "demo://pattern", "example.com"])
            .ok()
            .unwrap();
        assert!(parsed.tab);
        assert_eq!(parsed.open.len(), 2);
        assert!(!args(&["x"]).ok().unwrap().tab);
        assert!(args(&["--tab"]).ok().unwrap().open.is_empty());
        assert!(args(&["--tab", "--dump", "x"]).is_err());
        assert!(args(&["--tab", "--check-config"]).is_err());
        assert!(args(&["--tab", "--tui", "x"]).is_ok());
        assert!(USAGE.contains("--tab"));
    }

    #[test]
    fn no_restart_turns_the_supervisor_off() {
        assert!(!args(&["x"]).ok().unwrap().no_restart);
        let parsed = args(&["--no-restart", "--tui", "x"]).ok().unwrap();
        assert!(parsed.no_restart);
        assert_eq!(parsed.open.len(), 1);
        assert!(
            args(&["--dump", "x", "--no-restart"])
                .ok()
                .unwrap()
                .no_restart
        );
        assert!(USAGE.contains("--no-restart") && USAGE.contains("SIG_NO_RESTART"));
    }

    #[test]
    fn check_config_reports_the_experience_and_the_file() {
        assert!(args(&["--check-config"]).ok().unwrap().check_config);
        assert!(USAGE.contains("--check-config"));
        let frontends = cfg!(feature = "frontend-gui") || cfg!(feature = "frontend-tui");
        let good = Checked::default();
        let (report, fine) = check_config(&good, None);
        assert!(fine, "{report}");
        assert!(report.starts_with("experience: "), "{report}");
        assert!(report.contains("experience: no problems"), "{report}");
        // A faulty experience: its own problems, though a start would run the default.
        let mut faulty = sighurt_config::Experience::default();
        faulty.keys.normal().bind("r", "input.mode nowhere");
        let (report, fine) = check_config(&Checked::new(faulty), None);
        assert!(!fine);
        assert!(report.contains("experience: 1 problems"), "{report}");
        assert!(report.contains("no mode \"nowhere\""), "{report}");
        // A faulty file, in every frontend the build has.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "version = 1\n[ui]\nnope = 1\n").unwrap();
        let (report, fine) = check_config(&good, Some(&file));
        assert_eq!(fine, !frontends, "{report}");
        if frontends {
            assert!(report.contains("nope"), "{report}");
        }
        // A file that names a command the experience lacks but the file defines is fine.
        std::fs::write(
            &file,
            "version = 1\n[commands]\nup = \"page.back\"\n[keys]\n\"g u\" = \"up\"\n",
        )
        .unwrap();
        let (report, fine) = check_config(&good, Some(&file));
        assert!(fine, "{report}");
    }

    #[test]
    fn gui_and_tui_pick_the_frontend_and_exclude_each_other() {
        assert_eq!(
            args(&["--tui", "x"]).ok().unwrap().frontend,
            Some(Choice::Tui)
        );
        assert_eq!(args(&["--gui"]).ok().unwrap().frontend, Some(Choice::Gui));
        assert_eq!(
            args(&["--gui", "--gui"]).ok().unwrap().frontend,
            Some(Choice::Gui)
        );
        assert!(args(&["--gui", "--tui"]).is_err());
        assert!(USAGE.contains("--tui") && USAGE.contains("tui.log"));
    }

    #[test]
    fn a_terminal_runs_the_terminal_frontend_unless_dumb() {
        let (gui, built) = (
            cfg!(feature = "frontend-gui"),
            cfg!(feature = "frontend-tui"),
        );
        // The window where one is built; an error saying it isn't otherwise.
        let window = |chosen: Result<Choice, String>| match gui {
            true => assert_eq!(chosen, Ok(Choice::Gui)),
            false => assert!(chosen.unwrap_err().contains("frontend-gui")),
        };
        match built {
            true => assert_eq!(choose(None, true, Some("xterm-kitty")), Ok(Choice::Tui)),
            false => window(choose(None, true, Some("xterm-kitty"))),
        }
        window(choose(None, true, Some("dumb")));
        match built && cfg!(windows) {
            true => assert_eq!(choose(None, true, None), Ok(Choice::Tui)),
            false => window(choose(None, true, None)),
        }
        window(choose(None, false, Some("xterm-kitty")));
        window(choose(Some(Choice::Gui), true, Some("xterm")));
        let asked = choose(Some(Choice::Tui), false, Some("xterm"));
        assert!(asked.is_err());
        if built {
            assert_eq!(
                choose(Some(Choice::Tui), true, Some("dumb")),
                Ok(Choice::Tui)
            );
        } else {
            assert!(asked.unwrap_err().contains("frontend-tui"));
        }
    }
}
