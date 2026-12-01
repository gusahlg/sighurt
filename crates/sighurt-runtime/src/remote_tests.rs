//! The `sig --tab` protocol's parser and encoder, and the listener against a temporary
//! directory.

use super::*;

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn a_request_is_read_back() {
    let bytes = encode(&strings(&["a.test", "b c"]), Some("tok-1")).unwrap();
    assert_eq!(
        bytes,
        b"sig-tab 1\nopen a.test\nopen b c\ntoken tok-1\n".to_vec()
    );
    assert_eq!(
        parse(&bytes).unwrap(),
        Request {
            addresses: strings(&["a.test", "b c"]),
            token: Some("tok-1".into())
        }
    );
    // No address is a request for one new tab; the last newline is optional.
    assert_eq!(parse(b"sig-tab 1").unwrap().addresses.len(), 0);
    assert_eq!(parse(b"sig-tab 1\n").unwrap().token, None);
}

#[test]
fn every_bound_holds() {
    let open = |n: usize| format!("sig-tab 1\n{}", "open x\n".repeat(n));
    assert!(parse(open(MAX_ADDRESSES).as_bytes()).is_ok());
    assert!(parse(open(MAX_ADDRESSES + 1).as_bytes()).is_err());
    let long = |n: usize| format!("sig-tab 1\nopen {}\n", "a".repeat(n));
    assert!(parse(long(MAX_ADDRESS).as_bytes()).is_ok());
    assert!(parse(long(MAX_ADDRESS + 1).as_bytes()).is_err());
    let token = |n: usize| format!("sig-tab 1\ntoken {}\n", "T".repeat(n));
    assert!(parse(token(MAX_TOKEN).as_bytes()).is_ok());
    assert!(parse(token(MAX_TOKEN + 1).as_bytes()).is_err());
    assert!(parse(&vec![b'a'; MAX_REQUEST + 1]).is_err());
}

#[test]
fn garbage_opens_nothing() {
    for bad in [
        &b""[..],
        b"\n",
        b"sig-tab 2\n",
        b"sig-tab 1\nopen\n",
        b"sig-tab 1\nopen \n",
        b"sig-tab 1\nopen a\x07\n",
        b"sig-tab 1\nopen a\r\n",
        b"sig-tab 1\nopen a\n\n",
        b"sig-tab 1\nopen \xff\n",
        b"sig-tab 1\nclose 1\n",
        b"sig-tab 1\ntoken a b\n",
        b"sig-tab 1\ntoken \xc3\xa9\n",
        b"sig-tab 1\ntoken a\ntoken b\n",
        b"sig-tab 1\ntoken a\nopen b\n",
        b"open a\n",
    ] {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
    assert!(encode(&strings(&["a\nb"]), None).is_err());
    assert!(encode(&vec!["x".to_owned(); MAX_ADDRESSES + 1], None).is_err());
}

#[test]
fn the_socket_is_beside_the_session() {
    assert_eq!(
        socket_for(Path::new("/s/sighurt/session.toml")),
        Path::new("/s/sighurt/sig.sock")
    );
}

#[cfg(unix)]
mod listener {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn counting() -> (Arc<AtomicUsize>, Arc<dyn Fn() + Send + Sync>) {
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        (
            count,
            Arc::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
            }),
        )
    }

    /// Writes `bytes`, shuts the writing side and reads the answer.
    fn ask(path: &Path, bytes: &[u8]) -> String {
        let mut stream = UnixStream::connect(path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(bytes).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    #[test]
    fn a_request_arrives_and_the_owner_is_woken() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sig.sock");
        let (count, wake) = counting();
        let mut listener = Listener::bind(&path, wake).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        send(&path, &strings(&["a.test", "b.test"]), Some("tok")).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(
            listener.take(),
            vec![Request {
                addresses: strings(&["a.test", "b.test"]),
                token: Some("tok".into())
            }]
        );
        assert!(listener.take().is_empty());
        // A refused request is answered and queued nowhere.
        assert!(ask(&path, b"sig-tab 1\nopen a\nbogus\n").starts_with("no "));
        assert!(listener.take().is_empty());
        listener.shutdown();
    }

    #[test]
    fn shutdown_ends_the_thread_and_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sig.sock");
        let mut listener = Listener::bind(&path, counting().1).unwrap();
        let began = Instant::now();
        listener.shutdown();
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(!path.exists());
        assert!(UnixStream::connect(&path).is_err());
        // Dropping after a shutdown, and shutting down twice, do nothing more.
        listener.shutdown();
        // Dropping alone does it too.
        let listener = Listener::bind(&path, counting().1).unwrap();
        drop(listener);
        assert!(!path.exists());
    }

    #[test]
    fn a_stale_socket_is_replaced_and_a_file_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sig.sock");
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists(), "the crash left the file");
        assert!(send(&path, &[], None).is_err(), "nobody listens");
        let listener = Listener::bind(&path, counting().1).unwrap();
        send(&path, &[], None).unwrap();
        assert_eq!(listener.take().len(), 1);
        drop(listener);
        std::fs::write(&path, "mine").unwrap();
        assert!(Listener::bind(&path, counting().1).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    }

    #[test]
    fn a_path_too_long_for_a_socket_gives_no_listener() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d".repeat(120)).join("sig.sock");
        let error = Listener::bind(&path, counting().1).unwrap_err();
        assert!(error.contains("too long"), "{error}");
        assert!(send(&path, &[], None).is_err());
    }

    #[test]
    fn too_many_addresses_are_refused_by_the_listener_too() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sig.sock");
        let listener = Listener::bind(&path, counting().1).unwrap();
        let request = format!("sig-tab 1\n{}", "open x\n".repeat(MAX_ADDRESSES + 1));
        assert_eq!(ask(&path, request.as_bytes()), "no too many addresses\n");
        let huge = vec![b'a'; MAX_REQUEST * 2];
        assert!(ask(&path, &huge).starts_with("no "));
        assert!(listener.take().is_empty());
    }

    #[test]
    fn a_slow_client_times_out_and_too_many_clients_are_closed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sig.sock");
        let listener = Listener::bind(&path, counting().1).unwrap();
        let slow = UnixStream::connect(&path).unwrap();
        slow.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
        let began = Instant::now();
        let mut answer = String::new();
        (&slow).read_to_string(&mut answer).unwrap();
        assert_eq!(answer, "no timed out\n");
        let waited = began.elapsed();
        assert!(
            waited >= Duration::from_millis(1500) && waited < Duration::from_secs(4),
            "{waited:?}"
        );
        // Four silent connections fill the table; the fifth is closed unanswered.
        let held: Vec<UnixStream> = (0..MAX_CONNECTIONS)
            .map(|_| UnixStream::connect(&path).unwrap())
            .collect();
        std::thread::sleep(Duration::from_millis(200));
        let mut extra = UnixStream::connect(&path).unwrap();
        extra
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut buffer = Vec::new();
        assert_eq!(extra.read_to_end(&mut buffer).unwrap(), 0);
        drop(held);
        drop(listener);
    }

    #[test]
    fn the_client_without_a_socket_says_why() {
        let dir = tempfile::tempdir().unwrap();
        assert!(send(&dir.path().join("none.sock"), &[], None).is_err());
    }
}
