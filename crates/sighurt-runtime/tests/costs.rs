//! What the runtime's start and reload cost, in a release build (bench/r3, round of 17
//! November 2026): building the experience compiled into `sig`, parsing and checking a
//! configuration against it (what a reload does), and reading a saved session of many tabs.
//! Ignored: timings, run by hand,
//!
//!   tools/cargo test --release -p sighurt-runtime --test costs -- --ignored --nocapture
//!
//! Each prints the median of 50 runs after 3 warm-up ones, in microseconds.

use std::time::{Duration, Instant};

use sighurt_api::engine::EngineCapabilities;
use sighurt_core::config::{Config, RENDERERS};
use sighurt_core::session::Session;
use sighurt_core::Environment;

fn median_us(mut f: impl FnMut()) -> f64 {
    for _ in 0..3 {
        f();
    }
    let mut times: Vec<Duration> = (0..50)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed()
        })
        .collect();
    times.sort_unstable();
    times[times.len() / 2].as_secs_f64() * 1e6
}

fn env() -> Environment {
    let checked = sighurt_runtime::registry::Checked::default();
    let (keys, interface, notices) = (
        checked.keys().clone(),
        checked.interface().clone(),
        checked.notices(),
    );
    let engines =
        ["servo", "wpe", "wasm", "demo"].map(|e| (e.to_owned(), EngineCapabilities::default()));
    Environment {
        engines: engines.into(),
        web_engines: vec!["servo".into(), "wpe".into()],
        keys,
        interface,
        notices,
        renderers: RENDERERS,
        ..Environment::default()
    }
}

/// A user's configuration of the usual size: a few tables of each kind.
const USER: &str = r#"
version = 1
[engines]
default = "servo"
[routing.wpe]
hosts = ["*.google.com", "github.com", "chatgpt.com"]
[commands]
gh = "tab.new https://github.com/"
[keys]
"ctrl-shift-r" = "page.reload"
"g g" = "page.send-key home"
"G" = "page.send-key end"
[keys.mode.normal]
"x" = "tab.close"
"u" = "tab.reopen"
[keys.url."https://github.com"]
"t" = "tab.new https://github.com/new"
[ui]
renderer = "cpu"
[ui.layout]
tabs = "left"
[tui]
fps = 30
[history]
remember = true
"#;

#[test]
#[ignore = "a timing, run by hand"]
fn experience_and_config_costs() {
    let experience = median_us(|| {
        std::hint::black_box(sighurt_runtime::registry::Checked::default());
    });
    let env = env();
    let defaults = median_us(|| {
        std::hint::black_box(Config::parse(None, &env).expect("defaults"));
    });
    let user = median_us(|| {
        std::hint::black_box(Config::parse(Some(USER), &env).expect("user config"));
    });
    eprintln!("costs: experience() {experience:.1} us; Config::parse defaults {defaults:.1} us, a user file {user:.1} us");
}

#[test]
#[ignore = "a timing, run by hand"]
fn session_costs() {
    for tabs in [10, 100, 1000] {
        let mut text = String::from("version = 1\nactive = 0\n");
        for i in 0..tabs {
            text.push_str(&format!(
                "\n[[tabs]]\ncurrent = 0\nzoom = 1.0\n\n[[tabs.segments]]\nengine = \"servo\"\n\
                 entries = [\"https://site{i}.example.com/a\", \"https://site{i}.example.com/b\", \
                 \"https://site{i}.example.com/c\"]\ncurrent = 2\ntitle = \"A typical page title {i}\"\n"
            ));
        }
        let mut session = None;
        let parse = median_us(|| session = Some(Session::parse(&text).expect("a session")));
        let session = session.unwrap();
        assert_eq!(session.tabs.len(), tabs);
        let write = median_us(|| {
            std::hint::black_box(session.to_text());
        });
        eprintln!(
            "costs: session of {tabs} tabs ({} bytes): parse {parse:.1} us, to_text {write:.1} us",
            text.len()
        );
    }
}
