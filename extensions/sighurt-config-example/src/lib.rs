//! `sighurt-config-example`: the configuration compiled into `sig`
//! (docs/rewrite/customization-2026-11-29.md, B). [`configure`] returns the experience `sig`
//! runs: `experience()` of the file `SIGHURT_EXPERIENCE` names when `sig` is built
//! (`SIGHURT_EXPERIENCE=/absolute/path/experience.rs`), or of this crate's own
//! `src/experience.rs`, the default experience with commented examples of each kind of change.
//!
//! `sig` checks the experience once when it starts: its keys go to the core, which applies the
//! configuration file's `[keys]` over them when `[input] keymap` is `example` (the default). An
//! experience with any problem (a bad key or command, a mode that doesn't exist, two bindings
//! where one starts the other) is not used at all: `sig` says what is wrong and runs the
//! default. `sig --check-config` prints the problems.
//!
//! [`configure`] is the crate's only export `sig` needs: a build may replace this file with
//! one of its own that defines it.
//!
//! Must not own: anything at run time. It is data and the pure functions it names.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// The build script writes `#[path = "<the file>"] mod experience;` when `SIGHURT_EXPERIENCE`
// names one, and sets this cfg.
#[cfg(sighurt_experience)]
include!(concat!(env!("OUT_DIR"), "/experience.rs"));
#[cfg(not(sighurt_experience))]
mod experience;

/// The experience `sig` runs.
pub fn configure() -> sighurt_config::Experience {
    experience::experience()
}
