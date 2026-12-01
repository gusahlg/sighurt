//! The default experience's keys, as the help page lists them in both frontends, held to
//! `defaults.keys` beside this file: rewriting `defaults.rs` must not change them. With
//! `SIG_BLESS=1` the test writes the file instead.

use sighurt_config::prelude::*;

#[test]
fn the_default_experiences_keys_are_the_ones_written_down() {
    let sig = Experience::default();
    let commands: Vec<String> = (sig.commands.value().iter())
        .map(|(name, definition)| format!("command\t{name}\t{}\n", definition.describe()))
        .collect();
    let (keys, _) = sig.finish();
    let mut text = format!("initial\t{}\n", keys.initial);
    for mode in &keys.modes {
        text.push_str(&format!(
            "mode\t{}\t{:?}\t{}\t{:?}\t{:?}\n",
            mode.name, mode.indicator, mode.page_text, mode.unmatched, mode.auto_on
        ));
    }
    text.extend(commands);
    for frontend in [Frontend::Gui, Frontend::Terminal] {
        for b in keys.describe(frontend) {
            text.push_str(&format!(
                "{frontend:?}\t{}\t{}\t{}\t{}\n",
                b.mode, b.keys, b.action, b.applies
            ));
        }
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/defaults.keys");
    if std::env::var_os("SIG_BLESS").is_some() {
        std::fs::write(path, &text).unwrap();
    }
    let written = std::fs::read_to_string(path).unwrap();
    assert_eq!(text, written, "the default experience's keys changed");
}
