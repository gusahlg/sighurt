//! Tests of `paste` that touch files and run programs: Linux and macOS.

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use sighurt_api::services::{Pasted, Selection, ServiceError, MAX_PASTED_FILES};

use super::*;

fn paths(list: &[u8]) -> Option<Vec<PathBuf>> {
    match local_files(list) {
        UriList::Files(paths) => Some(paths),
        UriList::TooMany => panic!("too many"),
        UriList::NotFiles => None,
    }
}

#[test]
fn uri_lists_of_local_files() {
    assert_eq!(
        paths(b"file:///home/a.png"),
        Some(vec![PathBuf::from("/home/a.png")])
    );
    assert_eq!(
        paths(b"file:///a\r\nfile:///b\nfile:///a\n"),
        Some(vec![
            PathBuf::from("/a"),
            PathBuf::from("/b"),
            PathBuf::from("/a")
        ])
    );
    assert_eq!(
        paths(b"# copied\r\n\r\nfile:///x/y\r\n#end"),
        Some(vec![PathBuf::from("/x/y")])
    );
    for empty in [&b"# only a comment\n"[..], b"", b"\r\n\n"] {
        assert_eq!(paths(empty), None);
    }
    assert_eq!(paths(b"FILE:///a"), Some(vec![PathBuf::from("/a")]));
    assert_eq!(
        paths(b"file://LocalHost/a"),
        Some(vec![PathBuf::from("/a")])
    );
    for other in [
        &b"file://example.com/a"[..],
        b"file:/a",
        b"file://",
        b"file://localhost",
        b"https://example.com/a.png",
        b"/home/a.png",
        b" file:///a",
        b"file:///a\nhttps://example.com/\n",
        b"file:///a?x=1",
        b"file:///a#frag",
        b"file:///a\xff",
    ] {
        assert_eq!(paths(other), None, "{:?}", String::from_utf8_lossy(other));
    }
}

#[test]
fn uri_lists_are_percent_decoded() {
    assert_eq!(
        paths(b"file:///home/a%20b.png"),
        Some(vec![PathBuf::from("/home/a b.png")])
    );
    assert_eq!(
        paths(b"file:///%41%7a%2F"),
        Some(vec![PathBuf::from("/Az/")])
    );
    assert_eq!(
        paths(b"file:///r%c3%A4ksm%C3%b6rg%C3%A5s"),
        Some(vec![PathBuf::from("/räksmörgås")])
    );
    assert_eq!(
        paths(b"file:///x%ff").unwrap()[0].as_os_str().as_bytes(),
        b"/x\xff"
    );
    assert_eq!(
        paths(b"file:///a%23b%3Fc"),
        Some(vec![PathBuf::from("/a#b?c")])
    );
    for bad in [
        &b"file:///a%"[..],
        b"file:///a%2",
        b"file:///a%zz",
        b"file:///a%00b",
    ] {
        assert_eq!(paths(bad), None);
    }
}

#[test]
fn uri_lists_hold_at_most_16_files() {
    let line = "file:///f\r\n";
    assert_eq!(
        paths(line.repeat(MAX_PASTED_FILES).as_bytes()).map(|p| p.len()),
        Some(MAX_PASTED_FILES)
    );
    // More files than a paste carries are not a text paste of their names.
    assert_eq!(
        local_files(line.repeat(MAX_PASTED_FILES + 1).as_bytes()),
        UriList::TooMany
    );
    // One entry that is not a local file makes it no list of files, however long.
    let mixed = format!("{}https://a.test/\r\n", line.repeat(MAX_PASTED_FILES + 1));
    assert_eq!(local_files(mixed.as_bytes()), UriList::NotFiles);
}

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn files_are_read_by_their_names_with_types() {
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.PNG");
    let notes = dir.path().join("notes");
    std::fs::write(&shot, b"png").unwrap();
    std::fs::write(&notes, b"text").unwrap();
    // A link is followed: the user copied that name.
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&notes, &link).unwrap();
    let files = read_files(&[shot, notes, link], 100, &no_cancel()).unwrap();
    let got: Vec<_> = files
        .iter()
        .map(|f| (f.name.as_str(), f.mime_type.as_str(), f.data.as_slice()))
        .collect();
    assert_eq!(
        got,
        [
            ("shot.PNG", "image/png", &b"png"[..]),
            ("notes", "application/octet-stream", b"text"),
            ("link.txt", "text/plain", b"text"),
        ]
    );
}

#[test]
fn only_regular_files_are_read_and_a_fifo_does_not_block() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("fifo");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let started = Instant::now();
    let failed = read_files(&[fifo], 100, &no_cancel());
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(
        matches!(&failed, Err(ServiceError::Failed(m)) if m.contains("not a regular file")),
        "{failed:?}"
    );
    let failed = read_files(&[dir.path().to_owned()], 100, &no_cancel());
    assert!(
        matches!(&failed, Err(ServiceError::Failed(m)) if m.contains("not a regular file")),
        "{failed:?}"
    );
    let failed = read_files(&[PathBuf::from("/dev/null")], 100, &no_cancel());
    assert!(
        matches!(&failed, Err(ServiceError::Failed(_))),
        "{failed:?}"
    );
    let missing = dir.path().join("secret").join("missing.txt");
    let failed = read_files(&[missing], 100, &no_cancel());
    // The error names the file, not its directory.
    assert!(
        matches!(&failed, Err(ServiceError::Failed(m)) if m.starts_with("missing.txt") && !m.contains("secret")),
        "{failed:?}"
    );
}

#[test]
fn the_budget_holds_for_all_files_while_reading() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    std::fs::write(&a, [1; 60]).unwrap();
    std::fs::write(&b, [2; 40]).unwrap();
    assert_eq!(
        read_files(&[a.clone(), b.clone()], 100, &no_cancel())
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        read_files(&[a.clone(), b.clone()], 99, &no_cancel()),
        Err(ServiceError::TooLarge)
    );
    assert_eq!(
        read_files(&[a], 0, &no_cancel()),
        Err(ServiceError::TooLarge)
    );
    assert_eq!(
        read_files(&[b], 40, &AtomicBool::new(true)),
        Err(ServiceError::Cancelled)
    );
}

/// A regular file whose `fstat` size (0) is not its length: the limit counts what is read.
#[cfg(target_os = "linux")]
#[test]
fn a_file_longer_than_its_fstat_size_is_cut_at_the_limit() {
    let maps = PathBuf::from("/proc/self/maps");
    assert_eq!(std::fs::metadata(&maps).unwrap().len(), 0);
    assert_eq!(
        read_files(&[maps], 10, &no_cancel()),
        Err(ServiceError::TooLarge)
    );
}

/// A fake `wl-paste` in a private directory that writes its arguments to `log` and runs `body`.
/// It is run here once, with `--ready`, until the kernel lets it be run: a test on another
/// thread that forks while this file is being written keeps it open for writing in its child
/// until that child's exec, and running the file meanwhile fails ("Text file busy").
fn fake_program(dir: &Path, body: &str) -> (PathBuf, PathBuf) {
    let log = dir.join("log");
    let program = dir.join("wl-paste");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = --ready ] && exit 0\necho \"$*\" >> '{}'\n{body}\n",
        log.display()
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    for _ in 0..200 {
        match std::process::Command::new(&program).arg("--ready").status() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => break,
        }
    }
    (program, log)
}

const LISTS_A_PICTURE: &str = r#"case "$*" in
  *--list-types*) printf 'text/plain\nimage/png\nimage/jpeg\n' ;;
  *) printf 'PNGDATA' ;;
esac"#;

#[test]
fn the_program_gives_the_first_rich_type_it_lists() {
    let dir = tempfile::tempdir().unwrap();
    let (program, log) = fake_program(dir.path(), LISTS_A_PICTURE);
    let pasted = program_paste(&program, Selection::Clipboard, 100, &no_cancel()).unwrap();
    let Some(Pasted::Files(files)) = pasted else {
        panic!("{pasted:?}")
    };
    assert_eq!(
        (
            files[0].name.as_str(),
            files[0].mime_type.as_str(),
            &files[0].data[..]
        ),
        ("image.png", "image/png", &b"PNGDATA"[..])
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "--list-types\n--no-newline --type image/png\n"
    );
    // The primary selection is asked for as such, both times.
    std::fs::remove_file(&log).unwrap();
    program_paste(&program, Selection::Primary, 100, &no_cancel()).unwrap();
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "--list-types --primary\n--no-newline --type image/png --primary\n"
    );
    // Over the limit.
    assert_eq!(
        program_paste(&program, Selection::Clipboard, 6, &no_cancel()),
        Err(ServiceError::TooLarge)
    );
}

#[test]
fn the_program_lists_nothing_rich_or_nothing_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let (program, _) = fake_program(dir.path(), "printf 'text/plain\\nUTF8_STRING\\n'");
    assert_eq!(
        program_paste(&program, Selection::Clipboard, 100, &no_cancel()),
        Ok(None)
    );
    // wl-paste fails with nothing copied: a text paste.
    let (program, _) = fake_program(dir.path(), "echo 'Nothing is copied' >&2; exit 1");
    assert_eq!(
        program_paste(&program, Selection::Clipboard, 100, &no_cancel()),
        Ok(None)
    );
}

#[test]
fn the_program_reads_a_list_of_local_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a b.txt");
    std::fs::write(&file, b"hej").unwrap();
    let body = format!(
        r#"case "$*" in
  *--list-types*) printf 'text/uri-list\nimage/png\n' ;;
  *) printf 'file://{}\r\n' ;;
esac"#,
        // printf's own escape for the URI's.
        dir.path()
            .join("a%20b.txt")
            .display()
            .to_string()
            .replace('%', "%%")
    );
    let (program, _) = fake_program(dir.path(), &body);
    let pasted = program_paste(&program, Selection::Clipboard, 100, &no_cancel()).unwrap();
    let Some(Pasted::Files(files)) = pasted else {
        panic!("{pasted:?}")
    };
    assert_eq!(
        (files[0].name.as_str(), &files[0].data[..]),
        ("a b.txt", &b"hej"[..])
    );
    // A list that is not of local files is not files: the paste is text.
    let body = r#"case "$*" in
  *--list-types*) printf 'text/uri-list\n' ;;
  *) printf 'https://example.com/a.png\r\n' ;;
esac"#;
    let (program, _) = fake_program(dir.path(), body);
    assert_eq!(
        program_paste(&program, Selection::Clipboard, 100, &no_cancel()),
        Ok(None)
    );
    // ... but a picture listed after it is.
    let body = r#"case "$*" in
  *--list-types*) printf 'text/uri-list\nimage/png\n' ;;
  *uri-list*) printf 'https://example.com/a.png\r\n' ;;
  *) printf PNG ;;
esac"#;
    let (program, _) = fake_program(dir.path(), body);
    let pasted = program_paste(&program, Selection::Clipboard, 100, &no_cancel()).unwrap();
    let Some(Pasted::Files(files)) = pasted else {
        panic!("{pasted:?}")
    };
    assert_eq!(
        (files[0].name.as_str(), &files[0].data[..]),
        ("image.png", &b"PNG"[..])
    );
    // Seventeen files fail the paste, saying why.
    let body = r#"case "$*" in
  *--list-types*) printf 'text/uri-list\n' ;;
  *) for i in $(seq 17); do printf 'file:///f%s\r\n' $i; done ;;
esac"#;
    let (program, _) = fake_program(dir.path(), body);
    assert_eq!(
        program_paste(&program, Selection::Clipboard, 1000, &no_cancel()),
        Err(ServiceError::Failed(TOO_MANY_FILES.into()))
    );
}

/// A program that closes its output and exits a moment later is waited for, not killed.
#[test]
fn a_program_is_reaped_after_its_output_ends_not_killed() {
    let dir = tempfile::tempdir().unwrap();
    let body = r#"case "$*" in
  *--list-types*) printf 'image/png\n'; exec 1>&-; sleep 0.3 ;;
  *) printf PNG; exec 1>&-; sleep 0.3 ;;
esac"#;
    let (program, _) = fake_program(dir.path(), body);
    let pasted = program_paste(&program, Selection::Clipboard, 100, &no_cancel()).unwrap();
    assert!(matches!(pasted, Some(Pasted::Files(_))), "{pasted:?}");
    // Its failure is still a failure.
    let body = r#"case "$*" in
  *--list-types*) printf 'image/png\n' ;;
  *) exec 1>&-; sleep 0.2; exit 1 ;;
esac"#;
    let (program, _) = fake_program(dir.path(), body);
    let failed = program_paste(&program, Selection::Clipboard, 100, &no_cancel());
    assert!(matches!(failed, Err(ServiceError::Failed(_))), "{failed:?}");
}

#[test]
fn a_slow_program_is_given_two_seconds_and_killed() {
    let dir = tempfile::tempdir().unwrap();
    let (program, _) = fake_program(dir.path(), "exec sleep 30");
    let started = Instant::now();
    let result = program_paste(&program, Selection::Clipboard, 100, &no_cancel());
    let took = started.elapsed();
    assert!(
        matches!(&result, Err(ServiceError::Failed(m)) if m.contains("in time")),
        "{result:?}"
    );
    assert!(
        took >= PROGRAM_WAIT && took < PROGRAM_WAIT + Duration::from_secs(1),
        "{took:?}"
    );
    // Cancelled, it stops at once.
    let cancel = AtomicBool::new(true);
    let started = Instant::now();
    assert_eq!(
        program_paste(&program, Selection::Clipboard, 100, &cancel),
        Err(ServiceError::Cancelled)
    );
    assert!(started.elapsed() < Duration::from_secs(1));
}
