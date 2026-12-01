//! What a paste (`Service::Paste`) reads besides the frontend's own clipboard: the files a copied
//! `text/uri-list` names, and the system clipboard program (`wl-paste`) for a frontend that
//! cannot tell what the clipboard offers (a terminal). [`crate::services`] runs the steps; this
//! module holds the rules and the blocking work, which runs on a service thread, never on the
//! owner loop.
//!
//! - A URI list is files only when every entry is a `file:` URI with an empty host or
//!   `localhost` and no query or fragment ([`local_files`]); more than 16 of them fail the paste
//!   ([`TOO_MANY_FILES`]), and a list that is not files gives way to the next rich type on
//!   offer (a picture), then to the text. Each file is looked at first and refused unless it is
//!   a regular file (a FIFO, a device or a directory fails the paste, and is never opened), then
//!   opened without blocking, checked with `fstat` to be that same file, and read from that
//!   descriptor with the paste's remaining budget enforced while reading ([`read_files`]). Symbolic links are followed: the user copied that name. Each
//!   file is named by its base name, contained ([`safe_name`]), with a type from its extension
//!   ([`mime_type`]).
//! - The program is `wl-paste`, found in the absolute directories of `PATH` only, and only while
//!   `WAYLAND_DISPLAY` is set ([`program`]): `wl-paste --list-types`, then `wl-paste --type
//!   <type>` for each rich type it lists in turn, each with `--primary` for the primary
//!   selection, each given [`PROGRAM_WAIT`] to write its output and exit, its output cut past the
//!   limit (`TooLarge`); it is reaped when it exits, and killed first only when it runs out of
//!   time, is cancelled or writes too much. No shell and no argument from a page.
//!
//! - The same directories and session give a picture a way onto the clipboard for a terminal
//!   frontend, which can only write text (OSC 52): `wl-copy --type image/png`, with the PNG on
//!   its standard input ([`copy_program`], [`program_copy`]). It offers one type, so a page's
//!   copy-image replaces the clipboard with the picture alone. Nothing of the page is on its
//!   command line.
//!
//! The files and the programs are Linux's and macOS's; elsewhere there are none, a paste is
//! text and a picture is not copied.
//!
//! Must not own: whether a paste may carry files (the core), the frontend's clipboard, or
//! which step comes next ([`crate::services`]).

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::sync::atomic::Ordering;
use std::time::Duration;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use sighurt_api::services::MAX_PASTED_FILES;
use sighurt_api::services::{Pasted, PastedFile, Selection, ServiceError, MAX_PASTED_NAME};

/// The types that make a paste carry files, most preferred first: copied files, then a picture.
pub const RICH: [&str; 5] = [
    "text/uri-list",
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
];

/// The types a text paste reads, most preferred first.
pub const TEXT: [&str; 2] = ["text/plain;charset=utf-8", "text/plain"];

/// How long each run of the clipboard program may take.
pub const PROGRAM_WAIT: Duration = Duration::from_secs(2);

/// The most bytes of the program's list of types.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const MAX_TYPES: usize = 64 << 10;

/// The types of [`RICH`] that `offered` holds, its case aside, in [`RICH`]'s order.
pub fn rich_offered<S: AsRef<str>>(offered: &[S]) -> Vec<&'static str> {
    RICH.into_iter()
        .filter(|rich| {
            offered
                .iter()
                .any(|o| o.as_ref().eq_ignore_ascii_case(rich))
        })
        .collect()
}

/// Whether `mime_type` is one of [`RICH`]'s pictures.
pub fn is_picture(mime_type: &str) -> bool {
    RICH[1..].iter().any(|p| p.eq_ignore_ascii_case(mime_type))
}

/// A picture from the clipboard, as the one file of a paste: `image.<ext>`.
pub fn picture(mime_type: &str, data: Vec<u8>) -> PastedFile {
    let mime_type = mime_type.to_ascii_lowercase();
    let ext = match mime_type.as_str() {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    };
    PastedFile {
        name: format!("image.{ext}"),
        mime_type,
        data,
    }
}

/// The MIME type of a file by its name's extension: a small table, `application/octet-stream`
/// for anything else.
pub fn mime_type(name: &str) -> &'static str {
    let extension = match name.rfind('.') {
        Some(dot) if dot > 0 => &name[dot + 1..],
        _ => "",
    };
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// A file name to hand a page, made from `name`, which may be a whole path: its last part,
/// without control characters, at most [`MAX_PASTED_NAME`] bytes, cut at a character; `file`
/// when nothing is left, or only `.` or `..`. It passes [`PastedFile::valid_name`].
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut out = String::new();
    for c in base.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > MAX_PASTED_NAME {
            break;
        }
        out.push(c);
    }
    if out.is_empty() || out == "." || out == ".." {
        return "file".to_owned();
    }
    out
}

/// What a `text/uri-list` is to a paste ([`local_files`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UriList {
    /// Local files, 1 to [`MAX_PASTED_FILES`](sighurt_api::services::MAX_PASTED_FILES).
    Files(Vec<PathBuf>),
    /// Local files, more than a paste carries: the paste fails with [`TOO_MANY_FILES`].
    TooMany,
    /// Not a list of local files: the paste tries the next type.
    NotFiles,
}

/// Why a paste of more files than it carries fails; the user is told it too.
pub const TOO_MANY_FILES: &str = "more than 16 files were copied, and a paste carries at most 16";

/// What a `text/uri-list` (RFC 2483) names: local files, or [`UriList::NotFiles`] when an entry
/// is not a `file:` URI of this machine, has a query or a fragment, or has an escape that is not
/// two hex digits or decodes to NUL, or when there is no entry, or the text is not UTF-8.
/// Comments (`#`) and empty lines are skipped. Touches no file.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn local_files(list: &[u8]) -> UriList {
    let Ok(list) = std::str::from_utf8(list) else {
        return UriList::NotFiles;
    };
    let mut files = Vec::new();
    for line in list.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match local_file(line) {
            Some(file) => files.push(file),
            None => return UriList::NotFiles,
        }
    }
    match files.len() {
        0 => UriList::NotFiles,
        n if n > MAX_PASTED_FILES => UriList::TooMany,
        _ => UriList::Files(files),
    }
}

/// No local files elsewhere: a paste there is text.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn local_files(_list: &[u8]) -> UriList {
    UriList::NotFiles
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn local_file(uri: &str) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let scheme = uri.get(..7)?;
    if !scheme.eq_ignore_ascii_case("file://") || uri.contains(['?', '#']) {
        return None;
    }
    let rest = &uri[7..];
    let slash = rest.find('/')?;
    let (host, path) = rest.split_at(slash);
    if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut raw = path.bytes();
    while let Some(byte) = raw.next() {
        let byte = if byte == b'%' {
            let hex = [raw.next()?, raw.next()?];
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
        } else {
            byte
        };
        if byte == 0 {
            return None;
        }
        bytes.push(byte);
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

/// Reads `paths` as the files of a paste, together at most `limit` bytes. `cancel` stops it
/// between reads. Each path is looked at first (`stat`, following links) and refused unless it
/// is a regular file, so no device or FIFO is ever opened; then it is opened without blocking,
/// and the descriptor must be that same regular file (`fstat`: device and inode). Fails on the
/// first file that is refused, cannot be read, or does not fit; an error names a file by its
/// base name, never its path.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn read_files(
    paths: &[PathBuf],
    limit: usize,
    cancel: &AtomicBool,
) -> Result<Vec<PastedFile>, ServiceError> {
    use std::fs::OpenOptions;
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let mut files = Vec::with_capacity(paths.len());
    let mut total = 0;
    for path in paths {
        let name = safe_name(&path.to_string_lossy());
        let failed =
            |why: String| ServiceError::Failed(format!("{name} could not be pasted: {why}"));
        let not_regular = || failed("it is not a regular file".into());
        // Opening a device can do something by itself (a serial line, a watchdog): only a
        // regular file is opened.
        let looked = std::fs::metadata(path).map_err(|e| failed(e.to_string()))?;
        if !looked.is_file() {
            return Err(not_regular());
        }
        // Without blocking, should it have become a FIFO since; no controlling terminal.
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)
            .map_err(|e| failed(e.to_string()))?;
        let metadata = file.metadata().map_err(|e| failed(e.to_string()))?;
        let same = metadata.dev() == looked.dev() && metadata.ino() == looked.ino();
        if !metadata.is_file() || !same {
            return Err(not_regular());
        }
        let mut data = Vec::new();
        let mut chunk = vec![0; 64 << 10];
        let mut file = file;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(ServiceError::Cancelled);
            }
            match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) if total + data.len() + n > limit => return Err(ServiceError::TooLarge),
                Ok(n) => data.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(failed(e.to_string())),
            }
        }
        total += data.len();
        files.push(PastedFile {
            mime_type: mime_type(&name).to_owned(),
            name,
            data,
        });
    }
    Ok(files)
}

/// No files to read elsewhere ([`local_files`] finds none there).
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn read_files(
    _paths: &[PathBuf],
    _limit: usize,
    _cancel: &AtomicBool,
) -> Result<Vec<PastedFile>, ServiceError> {
    Err(ServiceError::Unsupported)
}

/// The clipboard program to ask, given `sig`'s environment `vars`: `wl-paste` in an absolute
/// directory of `PATH`, while `WAYLAND_DISPLAY` is set. `None` otherwise, and on systems
/// without one.
pub fn program(vars: &[(std::ffi::OsString, std::ffi::OsString)]) -> Option<PathBuf> {
    let var = |name: &str| {
        vars.iter()
            .find(|(key, value)| key == name && !value.is_empty())
            .map(|(_, value)| value.as_os_str())
    };
    var("WAYLAND_DISPLAY")?;
    on_path("wl-paste", var("PATH")?)
}

/// The program that puts a picture on the clipboard: `wl-copy`, found as [`program`] finds
/// `wl-paste`.
pub fn copy_program(vars: &[(std::ffi::OsString, std::ffi::OsString)]) -> Option<PathBuf> {
    let var = |name: &str| {
        vars.iter()
            .find(|(key, value)| key == name && !value.is_empty())
            .map(|(_, value)| value.as_os_str())
    };
    var("WAYLAND_DISPLAY")?;
    on_path("wl-copy", var("PATH")?)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn on_path(name: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    crate::pty::on_path(std::ffi::OsStr::new(name), path)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn on_path(_name: &str, _path: &std::ffi::OsStr) -> Option<PathBuf> {
    None
}

/// Gives `png` to `program` (`wl-copy`) as the content of `selection`, in type `image/png`:
/// `wl-copy --type image/png [--primary]`, no shell, the picture on its standard input. It
/// takes [`PROGRAM_WAIT`] to read it and go to the background; it is killed and reaped when it
/// does not. Blocking: it runs on a service thread, never on the owner loop.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn program_copy(program: &Path, selection: Selection, png: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let mut args = vec!["--type", "image/png"];
    if selection == Selection::Primary {
        args.push("--primary");
    }
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run wl-copy: {e}"))?;
    let mut stdin = child.stdin.take().expect("piped");
    // A writer thread, so a program that never reads is still given up on at the deadline.
    let data = png.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&data));
    let deadline = Instant::now() + PROGRAM_WAIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() >= deadline => {
                break Err("wl-copy did not answer in time".to_owned())
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => break Err(format!("wl-copy: {e}")),
        }
    };
    match status {
        Ok(status) => {
            let wrote = writer
                .join()
                .map_err(|_| "wl-copy: its input failed".to_owned())?;
            match (status.success(), wrote) {
                (true, Ok(())) => Ok(()),
                (true, Err(e)) => Err(format!("wl-copy: {e}")),
                (false, _) => Err("wl-copy failed".into()),
            }
        }
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = writer.join();
            Err(error)
        }
    }
}

/// No program elsewhere ([`copy_program`] finds none there).
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn program_copy(
    _program: &std::path::Path,
    _selection: Selection,
    _png: &[u8],
) -> Result<(), String> {
    Err("no clipboard program here".into())
}

/// What the clipboard program gives a paste of at most `limit` bytes from `selection`:
/// `Some` files when it lists a type of [`RICH`] whose content is a picture or a list of local
/// files, `None` when it lists none (or none can be listed, or the list is not of local files):
/// the paste is then text. A failure to read a listed type fails the paste.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn program_paste(
    program: &Path,
    selection: Selection,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<Option<Pasted>, ServiceError> {
    let primary = selection == Selection::Primary;
    let mut args = vec!["--list-types"];
    if primary {
        args.push("--primary");
    }
    let (listed, types) = run(program, &args, MAX_TYPES, cancel)?;
    if !listed {
        return Ok(None);
    }
    let types = String::from_utf8_lossy(&types);
    let types: Vec<&str> = types.lines().map(str::trim).collect();
    // Each rich type listed, in order, until one answers: a list that is not local files
    // gives way to a picture.
    for chosen in rich_offered(&types) {
        let mut args = vec!["--no-newline", "--type", chosen];
        if primary {
            args.push("--primary");
        }
        let (read, data) = run(program, &args, limit, cancel)?;
        if !read {
            return Err(ServiceError::Failed(
                "wl-paste could not read the clipboard".into(),
            ));
        }
        if is_picture(chosen) {
            return Ok(Some(Pasted::Files(vec![picture(chosen, data)])));
        }
        match local_files(&data) {
            UriList::Files(paths) => {
                return read_files(&paths, limit, cancel).map(|files| Some(Pasted::Files(files)))
            }
            UriList::TooMany => return Err(ServiceError::Failed(TOO_MANY_FILES.into())),
            UriList::NotFiles => {}
        }
    }
    Ok(None)
}

/// No program elsewhere ([`program`] finds none there): the paste is text.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn program_paste(
    _program: &std::path::Path,
    _selection: Selection,
    _limit: usize,
    _cancel: &AtomicBool,
) -> Result<Option<Pasted>, ServiceError> {
    Ok(None)
}

/// Runs `program` with `args`, no shell, and returns whether it succeeded and its output, cut
/// past `limit` bytes (`TooLarge`). Gives it [`PROGRAM_WAIT`]; `cancel` stops it. It is killed
/// and reaped on every way out.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn run(
    program: &Path,
    args: &[&str],
    limit: usize,
    cancel: &AtomicBool,
) -> Result<(bool, Vec<u8>), ServiceError> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use rustix::event::{PollFd, PollFlags, Timespec};

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| ServiceError::Failed(format!("cannot run wl-paste: {e}")))?;
    let mut stdout = child.stdout.take().expect("piped");
    let deadline = Instant::now() + PROGRAM_WAIT;
    let mut out = Vec::new();
    let mut chunk = vec![0; 64 << 10];
    let read = (|| -> Result<std::process::ExitStatus, ServiceError> {
        rustix::io::ioctl_fionbio(&stdout, true)
            .map_err(|e| ServiceError::Failed(format!("wl-paste: {e}")))?;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(ServiceError::Cancelled);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(ServiceError::Failed(
                    "wl-paste did not answer in time".into(),
                ));
            }
            // Short waits, so a cancel is seen soon.
            let wait = (deadline - now).min(Duration::from_millis(50));
            let timeout = Timespec::try_from(wait).ok();
            let mut fds = [PollFd::new(&stdout, PollFlags::IN)];
            match rustix::event::poll(&mut fds, timeout.as_ref()) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(ServiceError::Failed(format!("wl-paste: {e}"))),
            }
            match stdout.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) if out.len() + n > limit => return Err(ServiceError::TooLarge),
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(ServiceError::Failed(format!("wl-paste: {e}"))),
            }
        }
        // Its output ended: it exits by itself, within the time it has.
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(ServiceError::Cancelled);
            }
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) if Instant::now() >= deadline => {
                    return Err(ServiceError::Failed(
                        "wl-paste did not answer in time".into(),
                    ))
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => return Err(ServiceError::Failed(format!("wl-paste: {e}"))),
            }
        }
    })();
    drop(stdout);
    match read {
        Ok(status) => Ok((status.success(), out)),
        // Killed only when it did not end as it should; reaped either way.
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_types_come_in_their_order() {
        assert_eq!(rich_offered(&["text/plain", "image/png"]), ["image/png"]);
        assert_eq!(
            rich_offered(&["IMAGE/GIF", "text/uri-list", "image/png"]),
            ["text/uri-list", "image/png", "image/gif"]
        );
        assert_eq!(
            rich_offered(&["image/webp", "image/jpeg"]),
            ["image/jpeg", "image/webp"]
        );
        assert!(rich_offered(&["text/plain", "image/bmp"]).is_empty());
        assert!(rich_offered::<&str>(&[]).is_empty());
        assert_eq!(picture("image/jpeg", vec![1]).name, "image.jpg");
        assert_eq!(picture("IMAGE/PNG", vec![1]).mime_type, "image/png");
        assert!(is_picture("image/webp") && !is_picture("text/uri-list"));
    }

    #[test]
    fn types_by_extension() {
        let cases = [
            ("a.png", "image/png"),
            ("a.jpg", "image/jpeg"),
            ("a.JPEG", "image/jpeg"),
            ("a.gif", "image/gif"),
            ("a.webp", "image/webp"),
            ("a.svg", "image/svg+xml"),
            ("a.bmp", "image/bmp"),
            ("a.pdf", "application/pdf"),
            ("a.txt", "text/plain"),
            ("a.md", "text/markdown"),
            ("a.csv", "text/csv"),
            ("a.json", "application/json"),
            ("a.htm", "text/html"),
            ("a.tar.Zip", "application/zip"),
            ("archive.tar.gz", "application/octet-stream"),
            ("README", "application/octet-stream"),
            (".png", "application/octet-stream"),
            ("a.png.", "application/octet-stream"),
            (".config.json", "application/json"),
        ];
        for (name, wanted) in cases {
            assert_eq!(mime_type(name), wanted, "{name}");
        }
    }

    #[test]
    fn names_are_contained_base_names() {
        let cases = [
            ("/home/u/shot.png", "shot.png"),
            ("C:\\Users\\u\\a.txt", "a.txt"),
            ("a\nb\tc\u{7f}d\u{0}e.png", "abcde.png"),
            ("r\u{e4}k \u{1f980}.png", "r\u{e4}k \u{1f980}.png"),
            ("", "file"),
            ("/home/u/", "file"),
            ("..", "file"),
            ("/a/..", "file"),
            ("\n\t", "file"),
            ("...", "..."),
            (".hidden", ".hidden"),
        ];
        for (path, wanted) in cases {
            assert_eq!(safe_name(path), wanted, "{path:?}");
            assert!(PastedFile::valid_name(&safe_name(path)), "{path:?}");
        }
        assert_eq!(safe_name(&"a".repeat(300)), "a".repeat(255));
        // 'ä' is two bytes: 128 of them are 256 bytes, so 127 fit.
        assert_eq!(safe_name(&"\u{e4}".repeat(128)), "\u{e4}".repeat(127));
        let mixed = format!("{}\n{}", "c".repeat(200), "d".repeat(100));
        assert_eq!(
            safe_name(&mixed),
            format!("{}{}", "c".repeat(200), "d".repeat(55))
        );
    }

    #[test]
    fn the_program_needs_wayland_and_an_absolute_path() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("wl-paste");
        std::fs::write(&fake, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let vars = |pairs: &[(&str, &std::ffi::OsStr)]| -> Vec<_> {
            pairs
                .iter()
                .map(|(k, v)| (std::ffi::OsString::from(k), v.to_os_string()))
                .collect()
        };
        let path = dir.path().as_os_str();
        let display = std::ffi::OsStr::new("wayland-1");
        let found = program(&vars(&[("WAYLAND_DISPLAY", display), ("PATH", path)]));
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            assert_eq!(found, Some(fake));
        } else {
            assert_eq!(found, None);
        }
        assert_eq!(program(&vars(&[("PATH", path)])), None);
        let empty = std::ffi::OsStr::new("");
        assert_eq!(
            program(&vars(&[("WAYLAND_DISPLAY", empty), ("PATH", path)])),
            None
        );
        let relative = std::ffi::OsStr::new(".");
        assert_eq!(
            program(&vars(&[("WAYLAND_DISPLAY", display), ("PATH", relative)])),
            None
        );
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "paste_tests.rs"]
mod unix_tests;
