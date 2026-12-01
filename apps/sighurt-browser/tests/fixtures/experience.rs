//! The experience `tests/tui.rs`'s `a_compiled_in_experience_*` test runs against: the default
//! with a computed command and a mode by address. Compiled in only on purpose, in a target
//! directory of its own (that test says how); every other build of `sig` leaves
//! `SIGHURT_EXPERIENCE` unset.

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
    sig
}
