//! The terminal `sig` runs in.
//!
//! Owns: raw mode, the capability probe, the input parser, OSC 52 clipboard
//! bytes, bounded nonblocking output, and restoration, including
//! [`restore_before_forced_exit`]. Must not own: the cell grid, the chrome,
//! page pixels, browser policy, or what a key does.
//!
//! [`Terminal::insert_sources`] registers what wakes the owner loop. On Unix
//! that is [`Terminal::fd`] for readability, and [`Terminal::winch_fd`] as well
//! once [`Terminal::install_handlers`] has run; on Windows it is the console
//! session's two pings (`console.rs`: its input thread's and its writer's),
//! and nothing below about signals applies there.
//! The owner thread is the only writer of terminal bytes. `SIGTSTP` only sets
//! a flag; it and `SIGCONT` wake [`Terminal::winch_fd`]. Call
//! [`Terminal::take_resumed`] every loop turn to restore, stop, and enter
//! again, and [`Terminal::take_hangup`] to learn of `SIGHUP`, which only sets
//! a flag and wakes that fd too. `SIGABRT`, `SIGBUS`, `SIGFPE`, `SIGILL` and `SIGSEGV`
//! (when that signal will kill the process), a panic and
//! [`restore_before_forced_exit`] are the exception: they restore before the
//! process dies, from the wire state published before each output `write`.
//! When either fd is readable, or when
//! [`Terminal::poll_timeout`] elapses, call
//! [`Terminal::read_events`] and [`Terminal::expire_if_due`]. Keys are
//! [`sighurt_api::input::KeyEvent`]s. Legacy terminals report no evdev code
//! (`KeyCode(0)`), synthesize a release after each press, and cannot tell Tab
//! from Ctrl-I or Enter from Ctrl-M: those bytes are Tab and Enter. The enter
//! sequence asks for the kitty keyboard protocol, which keeps them apart.
//! Mouse coordinates are 0-based cells.

pub(crate) mod clipboard;
mod keys;
mod modes;
mod output;
mod parser;
mod probe;
#[cfg(unix)]
mod session;
/// The Windows console in VT mode, with the Unix session's interface.
#[cfg(windows)]
#[path = "console.rs"]
mod session;
pub(crate) mod tmux;

use std::io;
#[cfg(unix)]
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::Duration;

use calloop::{LoopHandle, RegistrationToken};
use sighurt_api::input::{ButtonState, KeyEvent, Modifiers, PointerButton};
use sighurt_api::services::Selection;

pub use modes::{ENTER, KITTY_KEYBOARD_FLAGS, LEAVE, QUERIES};
pub(crate) use modes::{SYNC_BEGIN, SYNC_END};
pub use parser::{Wheel, ESC_TIMEOUT};
pub use probe::{Caps as Capabilities, XtGetTcap, PROBE_DEADLINE};
#[cfg(unix)]
pub use session::{leave, open_pty, termios_matches};
pub use session::{restore_before_forced_exit, INPUT_BYTE_BUDGET, INPUT_EVENT_CAP};

use parser::{Input, MouseButton, Reply};
use probe::Caps;
use session::{Session, Winsize};

/// Cells of the terminal, and the pixel size of one cell.
///
/// `cell_width` and `cell_height` are 0 when neither `CSI 16 t` nor
/// `TIOCGWINSZ` reported a pixel size. A probe answer wins over the ioctl
/// until the ioctl's pixel totals or its derived cell size changes, which
/// drops the cached answer. When the terminal has answered `CSI 16 t`
/// before, that query is sent again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermSize {
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
    /// Pixels across one cell.
    pub cell_width: u16,
    /// Pixels down one cell.
    pub cell_height: u16,
}

/// One SGR mouse report, in 0-based cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    /// Column of the cell, 0-based.
    pub column: u16,
    /// Row of the cell, 0-based.
    pub row: u16,
    /// The button, or `None` for a wheel report.
    pub button: Option<PointerButton>,
    /// Press or release. A wheel report uses the terminal's `M`/`m` byte.
    pub state: ButtonState,
    /// Shift, Alt and Control from the button code.
    pub modifiers: Modifiers,
    /// The motion bit (32) was set.
    pub motion: bool,
    /// Set when the wheel bit (64) was set.
    pub wheel: Option<Wheel>,
}

/// What [`Terminal::read_events`] hands the owner loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermEvent {
    /// A key press, repeat or release.
    Key(KeyEvent),
    /// An SGR mouse report.
    Mouse(MouseEvent),
    /// Bracketed paste, lossy-decoded as UTF-8.
    Paste(String),
    /// The terminal's cell size changed.
    Resize(TermSize),
    /// `true` when the terminal gained focus (`CSI I`), `false` when it lost it.
    Focus(bool),
    /// An OSC 52 reply. See [`ClipboardReply`].
    Clipboard(ClipboardReply),
}

/// One OSC 52 reply from the terminal.
///
/// `data` is missing when the terminal sent `?`, nothing, or bytes that are not
/// base64. It is also missing when `truncated` is set: the parser's buffer
/// filled, or a timeout discarded the rest of the string, and that is not a
/// clipboard value. `selection` is set when the terminal named `c` or `p`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardReply {
    /// `c` or `p`, when the terminal named one of those.
    pub selection: Option<Selection>,
    /// Decoded bytes, or nothing. Never a prefix of a truncated payload.
    pub data: Option<Vec<u8>>,
    /// The reply is a failure. `data` is not a clipboard value.
    pub truncated: bool,
}

/// Raw mode on one terminal, the probe's answers, and the bytes waiting to go out.
pub struct Terminal {
    session: Session,
    caps: Caps,
    size: TermSize,
    ioctl_cell: Option<(u16, u16)>,
    /// Last `ws_xpixel` and `ws_ypixel`. `None` until the first successful read.
    ioctl_pixels: Option<(u16, u16)>,
    /// The terminal has answered `CSI 16 t` at least once.
    cell_query_ok: bool,
}

impl Terminal {
    /// Put `fd` into raw mode, non-blocking, and send [`ENTER`].
    #[cfg(unix)]
    pub fn enter(fd: OwnedFd) -> io::Result<Self> {
        Self::wrap(Session::enter(fd)?)
    }

    /// [`Self::enter`] with a pending-byte cap of `cap`.
    #[cfg(unix)]
    pub fn enter_with(fd: OwnedFd, cap: usize) -> io::Result<Self> {
        Self::wrap(Session::enter_with(fd, cap)?)
    }

    /// The terminal on stdout, entered with a pending-byte cap of `cap`: on Unix a duplicate
    /// of stdout's descriptor ([`Self::enter_with`]); on Windows the console stdout is in.
    pub fn enter_stdout(cap: usize) -> io::Result<Self> {
        #[cfg(unix)]
        return Self::enter_with(std::io::stdout().as_fd().try_clone_to_owned()?, cap);
        #[cfg(windows)]
        return Self::wrap(Session::enter_with(cap)?);
    }

    /// Registers what wakes the owner loop with `handle`: `readable` runs when the terminal
    /// has input or a new size (or on Unix after `SIGCONT`, `SIGTSTP` or `SIGHUP`). Returns
    /// the write source, registered disabled: enable it while bytes wait to go out, and it
    /// wakes the loop when more can be written.
    pub fn insert_sources<D: 'static>(
        &mut self,
        handle: &LoopHandle<'static, D>,
        readable: fn(&mut D),
    ) -> Result<RegistrationToken, String> {
        let inserted = |e: calloop::InsertError<_>| e.error.to_string();
        #[cfg(unix)]
        let token = {
            use calloop::generic::Generic;
            use calloop::{Interest, Mode, PostAction};
            let watch = |e: io::Error| format!("cannot watch the terminal: {e}");
            for fd in [self.try_clone_fd(), self.winch_fd().try_clone_to_owned()] {
                let source = Generic::new(fd.map_err(watch)?, Interest::READ, Mode::Level);
                handle
                    .insert_source(source, move |_, _, data| {
                        readable(data);
                        Ok(PostAction::Continue)
                    })
                    .map_err(inserted)?;
            }
            let fd = self.try_clone_fd().map_err(watch)?;
            // Draining happens in the owner's turn; waking is all this does.
            handle
                .insert_source(Generic::new(fd, Interest::WRITE, Mode::Level), |_, _, _| {
                    Ok(PostAction::Continue)
                })
                .map_err(inserted)?
        };
        #[cfg(windows)]
        let token = {
            let Some((input, output)) = self.session.take_wakes() else {
                return Err("the console's sources are already registered".into());
            };
            handle
                .insert_source(input, move |(), &mut (), data| readable(data))
                .map_err(inserted)?;
            handle
                .insert_source(output, |(), &mut (), _| {})
                .map_err(inserted)?
        };
        handle.disable(&token).map_err(|e| e.to_string())?;
        Ok(token)
    }

    fn wrap(session: Session) -> io::Result<Self> {
        let mut terminal = Self {
            session,
            caps: Caps::default(),
            size: TermSize {
                cols: 1,
                rows: 1,
                cell_width: 0,
                cell_height: 0,
            },
            ioctl_cell: None,
            ioctl_pixels: None,
            cell_query_ok: false,
        };
        terminal.note_winsize();
        Ok(terminal)
    }

    /// The terminal file descriptor. Register it for readability.
    #[cfg(unix)]
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.session.fd()
    }

    /// Read end of the pipe [`Self::install_handlers`] writes on `SIGWINCH`.
    #[cfg(unix)]
    pub fn winch_fd(&self) -> BorrowedFd<'_> {
        self.session.winch_fd()
    }

    /// Duplicate of [`Self::fd`]. The duplicate shares non-blocking mode.
    #[cfg(unix)]
    pub fn try_clone_fd(&self) -> io::Result<OwnedFd> {
        self.session.try_clone_fd()
    }

    /// Answers collected so far. Missing fields were not answered.
    pub fn capabilities(&self) -> &Capabilities {
        &self.caps
    }

    /// Cells, and pixels per cell. See [`TermSize`].
    pub fn size(&self) -> TermSize {
        self.size
    }

    /// Send the startup queries and collect replies until DA1 or `deadline`.
    ///
    /// A reply that arrives later stays a reply: the next [`Self::read_events`]
    /// folds it into [`Self::capabilities`] and does not report it as a key.
    /// A late reply that changes graphics support or the cell's pixel size is
    /// also a [`TermEvent::Resize`], so the owner relayouts.
    pub fn probe(&mut self, deadline: Duration) -> io::Result<&Capabilities> {
        self.caps = self.session.probe(deadline)?;
        if self.caps.cell_pixels.is_some() {
            self.cell_query_ok = true;
        }
        self.note_winsize();
        Ok(&self.caps)
    }

    /// Read whatever the terminal has already buffered.
    ///
    /// One call parses at most [`INPUT_BYTE_BUDGET`] and returns at most about
    /// [`INPUT_EVENT_CAP`] events. [`Self::input_pending`] is then set, and
    /// [`Self::poll_timeout`] is zero, so the owner reads again without sleeping.
    pub fn read_events(&mut self) -> io::Result<Vec<TermEvent>> {
        self.session.drain_winch();
        let inputs = self.session.read_input()?;
        let mut events = Vec::with_capacity(inputs.len());
        for input in inputs {
            if let Some(event) = self.take_input(input) {
                events.push(event);
            }
        }
        self.push_resize(&mut events);
        Ok(events)
    }

    /// Time until a partial escape sequence should be expired.
    ///
    /// [`Duration::ZERO`] when [`Self::input_pending`] is set.
    pub fn poll_timeout(&self) -> Option<Duration> {
        self.session.poll_timeout()
    }

    /// [`Self::read_events`] stopped while the terminal still had input.
    pub fn input_pending(&self) -> bool {
        self.session.input_pending()
    }

    /// Expire a partial sequence whose timer has elapsed, and notice a resize.
    pub fn expire_if_due(&mut self) -> Vec<TermEvent> {
        let inputs = self.session.expire_if_due();
        let mut events = Vec::with_capacity(inputs.len());
        for input in inputs {
            if let Some(event) = self.take_input(input) {
                events.push(event);
            }
        }
        self.push_resize(&mut events);
        events
    }

    /// Queue `frame`. Does not block when the terminal stops reading. A frame
    /// that does not fit in the cap is dropped and counted by [`Self::dropped_frames`].
    pub fn write_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        self.session.write_frame(frame)
    }

    /// Queue `bytes` whole, or not at all.
    ///
    /// `Ok(false)` means nothing was written and nothing was queued: `bytes`
    /// do not fit in [`Self::output_cap`], or the queue holds a frame or a
    /// reliable sequence that has already started. A wholly unsent reliable
    /// sequence is replaced. A later frame drop does not cut bytes this accepted.
    pub fn write_reliable(&mut self, bytes: &[u8]) -> io::Result<bool> {
        self.session.write_reliable(bytes)
    }

    /// The most unsent bytes the output queue keeps.
    pub fn output_cap(&self) -> usize {
        self.session.output_cap()
    }

    /// Drop bytes not yet written (a resize, leaving, a resume: `SIGCONT` already sent
    /// [`ENTER`], so the tail of a sequence cut off by the suspension would show as text), and
    /// end what the written ones left open: inside tmux the passthrough too, and the kitty
    /// upload a cut one began. Then `extra`. What this leaves queued is written whole: a
    /// later abort keeps it. The one abort path, as the fatal-signal restore's terminator is
    /// the same.
    pub fn abort(&mut self, extra: &[u8]) {
        self.session.abort(extra);
    }

    /// [`Self::abort`] with nothing to add.
    pub fn discard_pending(&mut self) {
        self.abort(&[]);
    }

    /// Bytes still waiting in the output cap.
    pub fn pending_len(&self) -> usize {
        self.session.pending_len()
    }

    /// Frames discarded because the reader was not taking them.
    pub fn dropped_frames(&self) -> u64 {
        self.session.dropped_frames()
    }

    /// `SIGWINCH` wakes [`Self::winch_fd`]. `SIGTSTP` only requests a stop;
    /// [`Self::take_resumed`] restores, stops, and enters again after
    /// `SIGCONT`. `SIGHUP` sets the flag [`Self::take_hangup`] reads.
    pub fn install_handlers(&mut self) -> io::Result<()> {
        self.session.install_handlers()
    }

    /// Whether `SIGHUP` arrived since the last call. The owner loop calls this every turn and
    /// quits when it did, restoring and saving as on any other quit.
    pub fn take_hangup(&self) -> bool {
        self.session.take_hangup()
    }

    /// Performs a pending `SIGTSTP` and reports whether `SIGCONT` has
    /// re-entered since the last call. The owner loop calls this every turn.
    pub fn take_resumed(&self) -> bool {
        self.session.take_resumed()
    }

    /// Restore the termios and file flags captured at [`Self::enter`], and send
    /// [`LEAVE`]. A second call after that succeeded writes nothing. When the
    /// reset bytes cannot be written, this returns an error instead of blocking.
    pub fn restore(&mut self) -> io::Result<()> {
        self.session.restore()
    }

    fn take_input(&mut self, input: Input) -> Option<TermEvent> {
        match input {
            Input::Reply(Reply::Clipboard {
                selection,
                data,
                truncated,
            }) => Some(TermEvent::Clipboard(ClipboardReply {
                selection: selection.and_then(selection_of),
                data,
                truncated,
            })),
            Input::Reply(reply) => {
                let before = self.caps.clone();
                let reply = Input::Reply(reply);
                probe::absorb(&mut self.caps, &reply);
                if self.caps.cell_pixels.is_some() {
                    self.cell_query_ok = true;
                }
                self.apply_cells();
                if probe::affects_layout(&before, &self.caps) {
                    Some(TermEvent::Resize(self.size))
                } else {
                    None
                }
            }
            Input::Key(key) => Some(TermEvent::Key(keys::to_api(key))),
            Input::Mouse(mouse) => Some(TermEvent::Mouse(to_mouse(mouse))),
            Input::Paste(text) => Some(TermEvent::Paste(text)),
            Input::Focus(inside) => Some(TermEvent::Focus(inside)),
        }
    }

    fn note_winsize(&mut self) {
        let Ok(ws) = self.session.winsize() else {
            return;
        };
        (self.size.cols, self.size.rows) = cells(&ws);
        self.remember_ioctl(&ws);
        self.apply_cells();
    }

    fn push_resize(&mut self, out: &mut Vec<TermEvent>) {
        let Ok(ws) = self.session.winsize() else {
            return;
        };
        let before = self.size;
        let (cols, rows) = cells(&ws);
        let raw = (ws.ws_xpixel, ws.ws_ypixel);
        let derived = cell_from_winsize(&ws);
        let pixels_changed = self.ioctl_pixels.is_some_and(|prev| prev != raw);
        // A cached `CSI 16 t` answer is for the old font. Drop it when the
        // window's pixel totals change, or when the derived cell size
        // (pixels/cols, pixels/rows) changes: a font zoom keeps the totals
        // and still changes the cell. Ask again when the terminal has
        // answered that query before.
        let cell_changed = self.ioctl_pixels.is_some() && self.ioctl_cell != derived;
        let drop_report = (pixels_changed || cell_changed) && self.caps.cell_pixels.is_some();
        if drop_report {
            self.caps.cell_pixels = None;
        }
        self.remember_ioctl(&ws);
        self.size.cols = cols;
        self.size.rows = rows;
        self.apply_cells();
        // A new cell pixel size with the same rows and columns is still a
        // resize: the page's pixel buffer changes.
        if self.size != before {
            out.push(TermEvent::Resize(self.size));
        }
        if drop_report && self.cell_query_ok {
            let _ = self.session.write_frame(b"\x1b[16t");
        }
    }

    fn remember_ioctl(&mut self, ws: &Winsize) {
        self.ioctl_cell = cell_from_winsize(ws);
        self.caps.winsize_cell = self.ioctl_cell;
        self.ioctl_pixels = Some((ws.ws_xpixel, ws.ws_ypixel));
    }

    fn apply_cells(&mut self) {
        if let Some((height, width)) = self.caps.cell_pixels {
            self.size.cell_width = u16::try_from(width).unwrap_or(u16::MAX);
            self.size.cell_height = u16::try_from(height).unwrap_or(u16::MAX);
        } else if let Some((width, height)) = self.ioctl_cell {
            self.size.cell_width = width;
            self.size.cell_height = height;
        }
    }
}

#[cfg(unix)]
impl AsFd for Terminal {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd()
    }
}

/// The most columns and rows drawn: a larger terminal is drawn in its top left corner. The
/// kernel takes any size (`stty cols 65535 rows 65535`), and the grid keeps two cells per
/// position, so an unbounded size would be an allocation the process cannot survive.
const MAX_COLS: u16 = 2048;
const MAX_ROWS: u16 = 1024;

/// The columns and rows `ws` gives, at least 1 and at most [`MAX_COLS`] and [`MAX_ROWS`].
fn cells(ws: &Winsize) -> (u16, u16) {
    (ws.ws_col.clamp(1, MAX_COLS), ws.ws_row.clamp(1, MAX_ROWS))
}

fn cell_from_winsize(ws: &Winsize) -> Option<(u16, u16)> {
    if ws.ws_col == 0 || ws.ws_row == 0 || ws.ws_xpixel == 0 || ws.ws_ypixel == 0 {
        return None;
    }
    Some((ws.ws_xpixel / ws.ws_col, ws.ws_ypixel / ws.ws_row))
}

fn to_mouse(event: parser::MouseEvent) -> MouseEvent {
    let button = match event.button {
        MouseButton::Left => Some(PointerButton::Left),
        MouseButton::Middle => Some(PointerButton::Middle),
        MouseButton::Right => Some(PointerButton::Right),
        MouseButton::Back => Some(PointerButton::Back),
        MouseButton::Forward => Some(PointerButton::Forward),
        MouseButton::None => None,
    };
    let state = match event.state {
        keys::ButtonState::Pressed => ButtonState::Pressed,
        keys::ButtonState::Released => ButtonState::Released,
    };
    MouseEvent {
        column: event.column.saturating_sub(1),
        row: event.row.saturating_sub(1),
        button,
        state,
        modifiers: keys::to_api_modifiers(event.modifiers),
        motion: event.motion,
        wheel: event.wheel,
    }
}

fn selection_of(byte: u8) -> Option<Selection> {
    match byte {
        b'c' => Some(Selection::Clipboard),
        b'p' => Some(Selection::Primary),
        _ => None,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::fd::AsFd;
    use std::thread;
    use std::time::{Duration, Instant};

    use rustix::fs::OFlags;
    use rustix::io::Errno;
    use rustix::termios::{tcsetwinsize, Winsize};
    use sighurt_api::services::Selection;

    use super::*;

    fn write_all(fd: &impl AsFd, mut bytes: &[u8]) {
        let start = Instant::now();
        while !bytes.is_empty() {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "pty write stalled"
            );
            match rustix::io::write(fd, bytes) {
                Ok(0) => panic!("pty write returned 0"),
                Ok(n) => bytes = &bytes[n..],
                Err(Errno::INTR) | Err(Errno::AGAIN) => thread::sleep(Duration::from_millis(1)),
                Err(err) => panic!("pty write: {err}"),
            }
        }
    }

    fn read_soon(terminal: &mut Terminal, master: &impl AsFd, bytes: &[u8]) -> Vec<TermEvent> {
        write_all(master, bytes);
        let start = Instant::now();
        let mut got = Vec::new();
        while start.elapsed() < Duration::from_secs(2) {
            got.extend(terminal.read_events().expect("read"));
            if !got.is_empty() {
                return got;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("no events for {bytes:?}");
    }

    #[test]
    fn focus_and_resize_are_events() {
        let (master, slave) = open_pty().expect("openpty");
        let initial = Winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        tcsetwinsize(&slave, initial).expect("initial size");
        let mut terminal = Terminal::enter(slave).expect("enter");
        assert_eq!(terminal.size().cols, 80);
        assert_eq!(terminal.size().rows, 24);

        let focus = read_soon(&mut terminal, &master, b"\x1b[I\x1b[O");
        assert_eq!(focus, vec![TermEvent::Focus(true), TermEvent::Focus(false)]);

        let fd = terminal.try_clone_fd().expect("dup");
        tcsetwinsize(
            &fd,
            Winsize {
                ws_row: 12,
                ws_col: 40,
                ws_xpixel: 400,
                ws_ypixel: 240,
            },
        )
        .expect("resize");
        let events = terminal.read_events().expect("read after resize");
        assert!(
            events.iter().any(|event| matches!(
                event,
                TermEvent::Resize(size)
                    if size.cols == 40
                        && size.rows == 12
                        && size.cell_width == 10
                        && size.cell_height == 20
            )),
            "{events:?} size {:?}",
            terminal.size()
        );
        terminal.restore().expect("restore");
    }

    #[test]
    fn a_huge_size_is_bounded() {
        let (_master, slave) = open_pty().expect("openpty");
        let huge = Winsize {
            ws_row: u16::MAX,
            ws_col: u16::MAX,
            ws_xpixel: u16::MAX,
            ws_ypixel: u16::MAX,
        };
        tcsetwinsize(&slave, huge).expect("initial size");
        let mut terminal = Terminal::enter(slave).expect("enter");
        assert_eq!(
            (terminal.size().cols, terminal.size().rows),
            (MAX_COLS, MAX_ROWS)
        );
        let fd = terminal.try_clone_fd().expect("dup");
        tcsetwinsize(
            &fd,
            Winsize {
                ws_row: 0,
                ws_col: 0,
                ..huge
            },
        )
        .expect("resize");
        let events = terminal.read_events().expect("read after resize");
        assert!(
            events.iter().any(|event| matches!(
                event,
                TermEvent::Resize(size) if size.cols == 1 && size.rows == 1
            )),
            "{events:?}"
        );
        terminal.restore().expect("restore");
    }

    #[test]
    fn a_cell_pixel_change_is_a_resize() {
        let (_master, slave) = open_pty().expect("openpty");
        tcsetwinsize(
            &slave,
            Winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )
        .expect("initial size");
        let mut terminal = Terminal::enter(slave).expect("enter");
        assert_eq!(terminal.size().cell_width, 0);
        let fd = terminal.try_clone_fd().expect("dup");
        tcsetwinsize(
            &fd,
            Winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 800,
                ws_ypixel: 480,
            },
        )
        .expect("pixel size");
        let events = terminal.read_events().expect("read");
        assert!(
            events.iter().any(|event| matches!(
                event,
                TermEvent::Resize(size)
                    if size.cols == 80
                        && size.rows == 24
                        && size.cell_width == 10
                        && size.cell_height == 20
            )),
            "{events:?} size {:?}",
            terminal.size()
        );
        terminal.restore().expect("restore");
    }

    #[test]
    fn a_cached_cell_report_does_not_hide_an_ioctl_pixel_change() {
        let (master, slave) = open_pty().expect("openpty");
        let flags = rustix::fs::fcntl_getfl(&master).expect("getfl");
        rustix::fs::fcntl_setfl(&master, flags | OFlags::NONBLOCK).expect("nonblock");
        tcsetwinsize(
            &slave,
            Winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 800,
                ws_ypixel: 480,
            },
        )
        .expect("initial size");
        let mut terminal = Terminal::enter(slave).expect("enter");
        assert_eq!(terminal.size().cell_width, 10);
        assert_eq!(terminal.size().cell_height, 20);
        let _ = drain_master(&master);

        let reply = read_soon(&mut terminal, &master, b"\x1b[6;30;15t");
        assert!(
            reply
                .iter()
                .any(|event| matches!(event, TermEvent::Resize(_))),
            "{reply:?}"
        );
        assert_eq!(terminal.size().cell_width, 15);
        assert_eq!(terminal.size().cell_height, 30);
        assert_eq!(
            terminal.capabilities().cell_pixels,
            Some((30, 15)),
            "the CSI report is cached"
        );

        let fd = terminal.try_clone_fd().expect("dup");
        tcsetwinsize(
            &fd,
            Winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 1600,
                ws_ypixel: 960,
            },
        )
        .expect("pixel change");
        let events = terminal.read_events().expect("read");
        assert!(
            events.iter().any(|event| matches!(
                event,
                TermEvent::Resize(size)
                    if size.cols == 80
                        && size.rows == 24
                        && size.cell_width == 20
                        && size.cell_height == 40
            )),
            "cached report hid the ioctl change: {events:?} size {:?}",
            terminal.size()
        );
        assert_eq!(terminal.capabilities().cell_pixels, None);
        let output = drain_master(&master);
        assert!(
            output.windows(5).any(|window| window == b"\x1b[16t"),
            "cell size was not queried again: {output:?}"
        );

        let again = read_soon(&mut terminal, &master, b"\x1b[6;44;22t");
        assert!(
            again.iter().any(|event| matches!(
                event,
                TermEvent::Resize(size)
                    if size.cell_width == 22 && size.cell_height == 44
            )),
            "{again:?} size {:?}",
            terminal.size()
        );
        assert_eq!(terminal.capabilities().cell_pixels, Some((44, 22)));
        terminal.restore().expect("restore");
    }

    #[test]
    fn a_font_zoom_in_a_fixed_window_drops_the_cached_cell() {
        let (master, slave) = open_pty().expect("openpty");
        let flags = rustix::fs::fcntl_getfl(&master).expect("getfl");
        rustix::fs::fcntl_setfl(&master, flags | OFlags::NONBLOCK).expect("nonblock");
        tcsetwinsize(
            &slave,
            Winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 800,
                ws_ypixel: 480,
            },
        )
        .expect("initial size");
        let mut terminal = Terminal::enter(slave).expect("enter");
        assert_eq!(terminal.size().cols, 80);
        assert_eq!(terminal.size().rows, 24);
        assert_eq!(terminal.size().cell_width, 10);
        assert_eq!(terminal.size().cell_height, 20);
        let _ = drain_master(&master);

        // Cache a report that matches the ioctl cell. The window's pixel
        // totals stay 800×480; only the grid changes.
        let reply = read_soon(&mut terminal, &master, b"\x1b[6;20;10t");
        assert!(
            reply
                .iter()
                .any(|event| matches!(event, TermEvent::Resize(_)))
                || terminal.capabilities().cell_pixels == Some((20, 10)),
            "{reply:?}"
        );
        assert_eq!(terminal.size().cell_width, 10);
        assert_eq!(terminal.size().cell_height, 20);
        assert_eq!(terminal.capabilities().cell_pixels, Some((20, 10)));
        let _ = drain_master(&master);

        let fd = terminal.try_clone_fd().expect("dup");
        tcsetwinsize(
            &fd,
            Winsize {
                ws_row: 12,
                ws_col: 40,
                ws_xpixel: 800,
                ws_ypixel: 480,
            },
        )
        .expect("font zoom");
        let events = terminal.read_events().expect("read");
        assert!(
            events.iter().any(|event| matches!(
                event,
                TermEvent::Resize(size)
                    if size.cols == 40
                        && size.rows == 12
                        && size.cell_width == 20
                        && size.cell_height == 40
            )),
            "cached cell hid the zoom: {events:?} size {:?}",
            terminal.size()
        );
        assert_eq!(terminal.capabilities().cell_pixels, None);
        let output = drain_master(&master);
        assert!(
            output.windows(5).any(|window| window == b"\x1b[16t"),
            "cell size was not queried again: {output:?}"
        );
        terminal.restore().expect("restore");
    }

    fn drain_master(master: &impl AsFd) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            match rustix::io::read(master, &mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(Errno::AGAIN) | Err(Errno::INTR) => break,
                Err(err) => panic!("drain: {err}"),
            }
        }
        out
    }

    #[test]
    fn mouse_motion_keeps_only_the_latest() {
        let (master, slave) = open_pty().expect("openpty");
        let mut terminal = Terminal::enter(slave).expect("enter");
        write_all(
            &master,
            b"\x1b[<32;5;6M\x1b[<32;8;9M\x1b[<32;3;4M\x1b[<0;1;1M\x1b[<32;2;2M",
        );
        let events = terminal.read_events().expect("read");
        let mice: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                TermEvent::Mouse(mouse) => Some(mouse),
                _ => None,
            })
            .collect();
        assert_eq!(mice.len(), 3, "{events:?}");
        assert!(mice[0].motion && mice[0].column == 2 && mice[0].row == 3);
        assert!(!mice[1].motion && mice[1].column == 0 && mice[1].row == 0);
        assert!(mice[2].motion && mice[2].column == 1 && mice[2].row == 1);
        terminal.restore().expect("restore");
    }

    #[test]
    fn an_osc52_reply_is_a_clipboard_event() {
        let (master, slave) = open_pty().expect("openpty");
        let mut terminal = Terminal::enter(slave).expect("enter");
        let events = read_soon(
            &mut terminal,
            &master,
            b"\x1b]52;c;aGVq\x1b\\\x1b]52;c;?\x1b\\",
        );
        assert!(events.iter().any(|event| matches!(
            event,
            TermEvent::Clipboard(reply)
                if reply.selection == Some(Selection::Clipboard)
                    && reply.data.as_deref() == Some(b"hej".as_slice())
                    && !reply.truncated
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            TermEvent::Clipboard(reply)
                if reply.data.is_none() && !reply.truncated
        )));
        terminal.restore().expect("restore");
    }

    #[test]
    fn forced_exit_restore_is_idempotent() {
        let (_master, slave) = open_pty().expect("openpty");
        let original = rustix::termios::tcgetattr(&slave).expect("original");
        let mut terminal = Terminal::enter(slave).expect("enter");
        let fd = terminal.try_clone_fd().expect("dup");
        restore_before_forced_exit();
        restore_before_forced_exit();
        assert!(termios_matches(
            &rustix::termios::tcgetattr(&fd).expect("restored"),
            &original
        ));
        terminal.restore().expect("second restore");
        assert!(termios_matches(
            &rustix::termios::tcgetattr(&fd).expect("still restored"),
            &original
        ));
    }
}
