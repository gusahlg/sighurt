//! Random-input tests of the `sig --tab` protocol's parser ([`super::parse`]) and of the
//! request the client encodes. Seeded; see `tools/fuzz/mod.rs`.

#[allow(clippy::duplicate_mod)]
#[path = "../../../tools/fuzz/mod.rs"]
mod fuzz;

use std::time::Duration;

use fuzz::{iterations, run, Rng};

use super::{encode, parse, MAX_ADDRESS, MAX_ADDRESSES, MAX_REQUEST, MAX_TOKEN};

const PIECES: &[&str] = &[
    "sig-tab 1\n",
    "sig-tab 2\n",
    "sig-tab 1",
    "open ",
    "open",
    "token ",
    "token",
    "\n",
    "\r\n",
    "\r",
    "\0",
    "\t",
    " ",
    "https://example.com/",
    "demo://pattern",
    "a b",
    "é",
    "😀",
    "\u{202e}",
    "\u{7f}",
    "\u{85}",
    "XDG-1234_abc",
];

fn text(rng: &mut Rng) -> String {
    let mut out = String::new();
    if rng.one_in(2) {
        out.push_str("sig-tab 1\n");
    }
    for _ in 0..rng.range(0, 24) {
        match rng.below(8) {
            0 => out.push_str(&rng.string(10)),
            1 => out.push_str(&format!("open {}\n", rng.string(30))),
            2 => out.push_str(&format!("token {}\n", rng.string_from(PIECES, 3))),
            _ => out.push_str(rng.pick(PIECES)),
        }
    }
    match rng.below(40) {
        0 => out.push_str(&format!(
            "open {}\n",
            "a".repeat(rng.range(MAX_ADDRESS - 3, MAX_ADDRESS + 3))
        )),
        1 => out.push_str(&format!(
            "token {}\n",
            "T".repeat(rng.range(MAX_TOKEN - 2, MAX_TOKEN + 3))
        )),
        2 => {
            for _ in 0..rng.range(MAX_ADDRESSES - 1, MAX_ADDRESSES + 3) {
                out.push_str("open x\n");
            }
        }
        _ => {}
    }
    out
}

/// A request that parses holds every bound, and encodes back to itself.
fn check(bytes: &[u8]) {
    let Ok(request) = parse(bytes) else {
        return;
    };
    assert!(bytes.len() <= MAX_REQUEST);
    assert!(request.addresses.len() <= MAX_ADDRESSES);
    for address in &request.addresses {
        assert!(!address.is_empty() && address.len() <= MAX_ADDRESS);
        assert!(!address.chars().any(char::is_control));
    }
    if let Some(token) = &request.token {
        assert!(!token.is_empty() && token.len() <= MAX_TOKEN);
        assert!(token.bytes().all(|b| b.is_ascii_graphic()));
    }
    let encoded = encode(&request.addresses, request.token.as_deref()).expect("encodes");
    assert_eq!(parse(&encoded).as_ref(), Ok(&request));
}

#[test]
fn fuzz_remote_parse_text() {
    run(
        "fuzz_remote_parse_text",
        iterations(100) * 2,
        Duration::from_secs(2),
        |case| {
            let input = text(&mut case.rng);
            case.note(|| format!("{input:?}"));
            check(input.as_bytes());
        },
    );
}

#[test]
fn fuzz_remote_parse_bytes() {
    run(
        "fuzz_remote_parse_bytes",
        iterations(100),
        Duration::from_secs(2),
        |case| {
            let base = text(&mut case.rng);
            let input = if case.rng.one_in(2) {
                let len = case.rng.range(0, 200);
                case.rng.bytes(len)
            } else {
                case.rng.mutate_bytes(base.as_bytes())
            };
            case.note(|| format!("{input:?}"));
            check(&input);
        },
    );
}

#[test]
fn fuzz_remote_encode() {
    run(
        "fuzz_remote_encode",
        iterations(100),
        Duration::from_secs(2),
        |case| {
            let addresses: Vec<String> = (0..case.rng.range(0, 20))
                .map(|_| case.rng.string(40))
                .collect();
            let token = case.rng.one_in(2).then(|| case.rng.string(20));
            case.note(|| format!("{addresses:?} {token:?}"));
            // Whatever it encodes to, it parses to the same; whatever it refuses, it refuses.
            if let Ok(bytes) = encode(&addresses, token.as_deref()) {
                let request = parse(&bytes).expect("parses");
                assert_eq!(request.addresses, addresses);
                assert_eq!(request.token, token);
            }
        },
    );
}
