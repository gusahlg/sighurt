//! The hint script embeds its bounds and the shared slot name and parses as JavaScript;
//! `parse_hints` scales, cuts and bounds what the script says; `action_refusal` names why an
//! action script refused; and random input never breaks the parser.

#[path = "../../../tools/fuzz/mod.rs"]
mod fuzz;

use std::time::Duration;

use sighurt_api::geometry::{LogicalSize, SurfaceRect};
use sighurt_api::hints::{HintKind, MAX_HINT_TARGETS};
use sighurt_api::semantic::{NodeId, SemanticAction, MAX_NODES, MAX_STRING_BYTES};
use sighurt_semantic::{
    action_refusal, action_script, hints_script, max_hints_input_bytes, parse_hints, ParseError,
    EXTRACT, HINTS, TIME_BUDGET_MS,
};

fn view(width: u32, height: u32) -> LogicalSize {
    LogicalSize { width, height }
}

fn slot(script: &str) -> &str {
    let marker = "var STATE_KEY = ";
    let start = script.find(marker).expect("script names the state slot") + marker.len();
    let rest = &script[start..];
    &rest[..rest.find(';').expect("assignment ends")]
}

#[test]
fn the_script_embeds_its_bounds_and_the_shared_slot() {
    let src = HINTS.as_str();
    assert!(src.contains(&format!("var MAX_NODES = {MAX_NODES};")));
    assert!(src.contains(&format!("var MAX_STRING_BYTES = {MAX_STRING_BYTES};")));
    assert!(src.contains(&format!("var MAX_HINT_TARGETS = {MAX_HINT_TARGETS};")));
    assert!(src.contains(&format!("var TIME_BUDGET_MS = {TIME_BUDGET_MS};")));
    assert!(!src.contains("__SIGHURT_"));
    assert!(hints_script(500).contains("var TIME_BUDGET_MS = 500;"));
    assert_eq!(slot(src), slot(EXTRACT.as_str()));
    assert_eq!(
        slot(src),
        slot(&action_script(&SemanticAction::Focus(NodeId(1))))
    );
    assert!(src.contains("JSON.stringify"));
    assert!(src.contains("Object.create"));
    assert!(src.contains("new WeakRefCtor("));
}

#[test]
fn the_script_parses_as_javascript_when_node_is_installed() {
    let Some(node) = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join("node"))
            .find(|c| c.is_file())
    }) else {
        eprintln!("node not available; JavaScript syntax was not checked");
        return;
    };
    let path = std::env::temp_dir().join(format!("sighurt-hints-js-{}.js", std::process::id()));
    std::fs::write(&path, HINTS.as_str()).unwrap();
    let output = std::process::Command::new(node)
        .arg("--check")
        .arg(&path)
        .output()
        .expect("running node --check");
    let _ = std::fs::remove_file(&path);
    assert!(
        output.status.success(),
        "node --check rejected the hint script:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn answer(viewport: (f64, f64), targets: &str) -> String {
    format!(
        "{{\"viewport\":[{},{}],\"truncated\":false,\"targets\":[{targets}]}}",
        viewport.0, viewport.1
    )
}

fn rect(x: i32, y: i32, width: u32, height: u32) -> SurfaceRect {
    SurfaceRect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn a_target_is_scaled_to_the_view() {
    let json = answer(
        (800.0, 600.0),
        r#"{"id":7,"kind":"link","rect":[10,20,100,30],"href":"https://a.test/"}"#,
    );
    let same = parse_hints(&json, view(800, 600)).unwrap();
    assert_eq!(same.targets.len(), 1);
    let t = &same.targets[0];
    assert_eq!(t.node, NodeId(7));
    assert_eq!(t.kind, HintKind::Link);
    assert_eq!(t.rect, rect(10, 20, 100, 30));
    assert_eq!(t.href.as_deref(), Some("https://a.test/"));
    // Page zoom 2: the page's viewport is half the view's size.
    let zoomed = parse_hints(
        &answer(
            (400.0, 300.0),
            r#"{"id":1,"kind":"button","rect":[10,20,100,30]}"#,
        ),
        view(800, 600),
    )
    .unwrap();
    assert_eq!(zoomed.targets[0].rect, rect(20, 40, 200, 60));
    // Zoom 0.5: and outward rounding of a fractional edge.
    let small = parse_hints(
        &answer(
            (1600.0, 1200.0),
            r#"{"id":1,"kind":"field","rect":[11,21,101,31]}"#,
        ),
        view(800, 600),
    )
    .unwrap();
    assert_eq!(small.targets[0].rect, rect(5, 10, 51, 16));
    assert_eq!(small.targets[0].kind, HintKind::Field);
}

#[test]
fn a_target_is_cut_to_the_view_and_dropped_when_nothing_is_left() {
    let json = answer(
        (100.0, 100.0),
        concat!(
            r#"{"id":1,"kind":"other","rect":[-10,-10,30,30]},"#,
            r#"{"id":2,"kind":"other","rect":[90,90,50,50]},"#,
            r#"{"id":3,"kind":"other","rect":[100,10,5,5]},"#,
            r#"{"id":4,"kind":"other","rect":[200,200,5,5]},"#,
            r#"{"id":5,"kind":"other","rect":[10,10,0,5]},"#,
            r#"{"id":6,"kind":"other","rect":[-50,0,10,10]}"#
        ),
    );
    let got = parse_hints(&json, view(100, 100)).unwrap();
    let ids: Vec<u64> = got.targets.iter().map(|t| t.node.0).collect();
    assert_eq!(ids, [1, 2]);
    assert_eq!(got.targets[0].rect, rect(0, 0, 20, 20));
    assert_eq!(got.targets[1].rect, rect(90, 90, 10, 10));
}

#[test]
fn repeated_ids_bad_kinds_and_bad_targets_are_dropped() {
    let json = answer(
        (100.0, 100.0),
        concat!(
            r#"{"id":1,"kind":"link","rect":[0,0,5,5],"href":"https://first/"},"#,
            r#"{"id":1,"kind":"button","rect":[10,10,5,5]},"#,
            r#"{"id":2,"kind":"menu","rect":[0,0,5,5]},"#,
            r#"{"id":3,"kind":7,"rect":[0,0,5,5]},"#,
            r#"{"id":-4,"kind":"link","rect":[0,0,5,5]},"#,
            r#"{"id":9007199254740993,"kind":"link","rect":[0,0,5,5]},"#,
            r#"{"id":5,"kind":"link","rect":[0,0,5]},"#,
            r#"{"id":6,"kind":"link","rect":[0,0,"a",5]},"#,
            r#"{"kind":"link","rect":[0,0,5,5]},"#,
            r#"17,"#,
            r#"{"id":8,"kind":"link","rect":[1,1,5,5]}"#
        ),
    );
    let got = parse_hints(&json, view(100, 100)).unwrap();
    let ids: Vec<u64> = got.targets.iter().map(|t| t.node.0).collect();
    assert_eq!(ids, [1, 8]);
    assert_eq!(got.targets[0].kind, HintKind::Link);
    assert_eq!(got.targets[0].href.as_deref(), Some("https://first/"));
    assert!(!got.truncated);
}

#[test]
fn a_picture_is_its_address_and_may_share_a_node_with_another_target() {
    let json = answer(
        (100.0, 100.0),
        concat!(
            r#"{"id":1,"kind":"link","rect":[0,0,50,50],"href":"https://a.test/"},"#,
            r#"{"id":1,"kind":"image","rect":[0,0,50,50],"href":"https://a.test/p.png"},"#,
            r#"{"id":1,"kind":"image","rect":[0,0,50,50],"href":"https://a.test/again.png"},"#,
            r#"{"id":2,"kind":"image","rect":[0,0,50,50]},"#,
            r#"{"id":3,"kind":"image","rect":[0,0,50,50],"href":7}"#
        ),
    );
    let got = parse_hints(&json, view(100, 100)).unwrap();
    let kinds: Vec<(u64, HintKind)> = got.targets.iter().map(|t| (t.node.0, t.kind)).collect();
    assert_eq!(kinds, [(1, HintKind::Link), (1, HintKind::Image)]);
    assert_eq!(got.targets[1].href.as_deref(), Some("https://a.test/p.png"));
}

#[test]
fn the_script_labels_pictures_by_their_source() {
    let src = HINTS.as_str();
    assert!(src.contains("\"image\""));
    assert!(src.contains("currentSrc"));
}

#[test]
fn an_overlong_or_non_string_href_leaves_the_target_without_one() {
    let long = "h".repeat(MAX_STRING_BYTES + 1);
    let json = answer(
        (100.0, 100.0),
        &format!(
            concat!(
                r#"{{"id":1,"kind":"link","rect":[0,0,5,5],"href":"{}"}},"#,
                r#"{{"id":2,"kind":"link","rect":[0,0,5,5],"href":12}},"#,
                r#"{{"id":3,"kind":"link","rect":[0,0,5,5],"href":"{}"}}"#
            ),
            long,
            "h".repeat(MAX_STRING_BYTES)
        ),
    );
    let got = parse_hints(&json, view(100, 100)).unwrap();
    assert_eq!(got.targets.len(), 3);
    assert_eq!(got.targets[0].href, None);
    assert_eq!(got.targets[1].href, None);
    assert_eq!(
        got.targets[2].href.as_ref().map(String::len),
        Some(MAX_STRING_BYTES)
    );
    assert_eq!(got.check(), Ok(()));
}

#[test]
fn more_than_the_most_is_cut_and_truncated() {
    let many: Vec<String> = (1..=MAX_HINT_TARGETS + 100)
        .map(|i| format!(r#"{{"id":{i},"kind":"other","rect":[0,0,5,5]}}"#))
        .collect();
    let got = parse_hints(&answer((100.0, 100.0), &many.join(",")), view(100, 100)).unwrap();
    assert_eq!(got.targets.len(), MAX_HINT_TARGETS);
    assert!(got.truncated);
    assert_eq!(got.targets[0].node, NodeId(1));
    let exactly = parse_hints(
        &answer((100.0, 100.0), &many[..MAX_HINT_TARGETS].join(",")),
        view(100, 100),
    )
    .unwrap();
    assert_eq!(exactly.targets.len(), MAX_HINT_TARGETS);
    assert!(!exactly.truncated);
    let said = parse_hints(
        r#"{"viewport":[10,10],"truncated":true,"targets":[]}"#,
        view(10, 10),
    )
    .unwrap();
    assert!(said.truncated && said.targets.is_empty());
}

#[test]
fn a_bad_viewport_or_shape_is_an_error() {
    let v = view(100, 100);
    for json in [
        r#"{"viewport":[0,100],"targets":[]}"#,
        r#"{"viewport":[100,0],"targets":[]}"#,
        r#"{"viewport":[-1,100],"targets":[]}"#,
        r#"{"viewport":[1e999,100],"targets":[]}"#,
        r#"{"viewport":[100],"targets":[]}"#,
        r#"{"viewport":"x","targets":[]}"#,
        r#"{"targets":[]}"#,
        r#"{"viewport":[1,1]}"#,
        r#"{"viewport":[1,1],"targets":{}}"#,
        r#"{"viewport":[1,1],"truncated":1,"targets":[]}"#,
        r#"[]"#,
        r#"null"#,
        "{",
        "",
    ] {
        assert!(parse_hints(json, v).is_err(), "{json}");
    }
}

#[test]
fn input_over_the_bound_is_refused_unparsed() {
    let limit = max_hints_input_bytes();
    let big = format!(
        "{{\"viewport\":[1,1],\"targets\":[],\"pad\":\"{}\"}}",
        "x".repeat(limit)
    );
    assert!(matches!(
        parse_hints(&big, view(1, 1)),
        Err(ParseError::TooLarge { .. })
    ));
}

#[test]
fn refusals_are_one_of_the_fixed_words() {
    let ok = |s: &str| Ok(s.to_owned());
    assert_eq!(action_refusal(&ok(r#"{"ok":true}"#)), None);
    for word in [
        "missing", "detached", "disabled", "readonly", "kind", "range", "threw",
    ] {
        assert_eq!(
            action_refusal(&ok(&format!(r#"{{"ok":false,"why":"{word}"}}"#))),
            Some(word)
        );
    }
    assert_eq!(
        action_refusal(&ok(r#"{"ok":false,"why":"<script>"}"#)),
        Some("threw")
    );
    assert_eq!(action_refusal(&ok(r#"{"ok":false}"#)), Some("threw"));
    assert_eq!(action_refusal(&ok("nonsense")), Some("threw"));
    assert_eq!(action_refusal(&ok("")), Some("threw"));
    assert_eq!(action_refusal(&Err("boom".to_owned())), Some("threw"));
}

const KINDS: &[&str] = &["link", "button", "field", "other", "x", ""];

fn random_target(rng: &mut fuzz::Rng) -> String {
    let id = match rng.below(6) {
        0 => "-1".to_owned(),
        1 => "9007199254740993".to_owned(),
        2 => "1.5".to_owned(),
        _ => rng.below(60).to_string(),
    };
    let num = |rng: &mut fuzz::Rng| match rng.below(8) {
        0 => "-1e9".to_owned(),
        1 => "1e300".to_owned(),
        2 => "\"s\"".to_owned(),
        3 => format!("{}.{}", rng.below(5000), rng.below(100)),
        _ => (rng.below(2000) as i64 - 500).to_string(),
    };
    let href = match rng.below(4) {
        0 => format!(",\"href\":\"{}\"", rng.string(40).replace(['"', '\\'], "")),
        1 => format!(
            ",\"href\":\"{}\"",
            "h".repeat(MAX_STRING_BYTES + rng.below(3))
        ),
        2 => ",\"href\":null".to_owned(),
        _ => String::new(),
    };
    format!(
        "{{\"id\":{id},\"kind\":\"{}\",\"rect\":[{},{},{},{}]{href}}}",
        rng.pick(KINDS),
        num(rng),
        num(rng),
        num(rng),
        num(rng)
    )
}

#[test]
fn fuzz_hints_valid_and_mutated() {
    fuzz::run(
        "hints_valid_and_mutated",
        fuzz::iterations(100),
        Duration::from_secs(10),
        |case| {
            let rng = &mut case.rng;
            let count = if rng.one_in(10) { 700 } else { rng.below(30) };
            let targets: Vec<String> = (0..count).map(|_| random_target(rng)).collect();
            let viewport = match rng.below(6) {
                0 => "[0,0]".to_owned(),
                1 => "[-5,10]".to_owned(),
                _ => format!("[{},{}]", rng.range(1, 3000), rng.range(1, 3000)),
            };
            let mut json = format!(
                "{{\"viewport\":{viewport},\"truncated\":{},\"targets\":[{}]}}",
                rng.one_in(2),
                targets.join(",")
            );
            if rng.one_in(2) {
                json = rng.mutate(&json);
            }
            let size = view(rng.below(4000) as u32, rng.below(4000) as u32);
            case.note(|| format!("{size:?} {json}"));
            if let Ok(got) = parse_hints(&json, size) {
                assert_eq!(got.check(), Ok(()));
                assert!(got.targets.len() <= MAX_HINT_TARGETS);
                for t in &got.targets {
                    let r = t.rect;
                    assert!(r.x >= 0 && r.y >= 0 && r.width > 0 && r.height > 0);
                    assert!(i64::from(r.x) + i64::from(r.width) <= i64::from(size.width));
                    assert!(i64::from(r.y) + i64::from(r.height) <= i64::from(size.height));
                    assert!(t.node.0 <= 1 << 53);
                }
            }
        },
    );
}

#[test]
fn fuzz_hints_arbitrary_bytes() {
    fuzz::run(
        "hints_arbitrary_bytes",
        fuzz::iterations(100),
        Duration::from_secs(10),
        |case| {
            let rng = &mut case.rng;
            let len = rng.below(400);
            let bytes = rng.bytes(len);
            let text = String::from_utf8_lossy(&bytes).into_owned();
            case.note(|| text.clone());
            if let Ok(got) = parse_hints(&text, view(640, 480)) {
                assert_eq!(got.check(), Ok(()));
            }
            let _ = action_refusal(&Ok(text));
        },
    );
}
