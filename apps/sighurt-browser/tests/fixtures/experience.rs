//! The experience the end-to-end tests that need one of their own run against: the default
//! with a computed command and a mode by address (`tests/tui.rs`'s `a_compiled_in_experience_*`)
//! and the labels (`tests/tui.rs`'s `a_label_line_*` and `headless.sh labels`). Compiled in only
//! on purpose, in a target directory of its own (those tests say how); every other build of
//! `sig` leaves `SIGHURT_EXPERIENCE` unset.

use sighurt_config::prelude::*;

/// The experience.
pub fn experience() -> Experience {
    let mut sig = Experience::default();
    // `:demo resize` opens demo://resize: a computed command and its argument.
    sig.commands
        .define_fn("demo", "a demo page", |page, _| {
            vec![Command::PageOpen(format!("demo://{page}"))]
        });
    // The resize page starts a mode of its own; `:` still opens the line there.
    sig.keys
        .add_mode(Mode::new("resizing").indicator("RESIZING"));
    sig.keys
        .mode("resizing")
        .auto_on("demo://resize")
        .bind(":", "location.focus :");
    // The labels: in both trees a bottom line with the tab's place, the mode and the zoom, and
    // in the window a fixed line at the top and the mode over the page's top-right corner while
    // it is `insert`.
    let place = label("place, mode and zoom", |b| {
        let zoom = b.active().map_or(1.0, |tab| tab.zoom);
        vec![
            Span::new(
                format!("[{}/{}] ", b.active_tab() + 1, b.tab_count()),
                Tone::Dim,
            ),
            Span::new(b.mode().to_uppercase(), Tone::Accent),
            Span::new(format!(" {:.0}%", zoom * 100.0), Tone::Muted),
        ]
    });
    let insert = label("the insert mode", |b| match b.mode() {
        "insert" => vec![Span::new("typing goes to the page", Tone::Error)],
        _ => Vec::new(),
    });
    sig.ui.label(Side::Bottom, place.clone());
    sig.ui.label(Side::Top, "labels test");
    sig.ui.overlay_label(Anchor::TopRight, insert);
    sig.ui.terminal.label(Side::Bottom, place);
    sig
}
