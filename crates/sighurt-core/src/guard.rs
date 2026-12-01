//! Calling a function of the experience so that its panic is a notice, not a crash
//! (docs/rewrite/customization-2026-11-29.md, C): [`guard`], and [`guarded`] for the process's
//! panic hooks.
//!
//! The contract is narrow. Only the call is caught: the caller gets `Err` and goes on with an
//! ordinary outcome (a key taken with no commands, a command that runs nothing, an empty label),
//! finishing its own bookkeeping. State the function captured (a lock it poisoned, a counter it
//! changed) is not rolled back. A destructor that panics while the panic unwinds, or a panic in
//! a panic hook, still aborts the process, as Rust does. The payload is dropped here, never
//! shown: it may hold page text the function read.
//!
//! While a guarded call runs, [`guarded`] is true on its thread, and the process's panic hooks
//! honour it: the terminal's (`sighurt-tui`'s sessions) leave the terminal as it is, since the
//! loop carries on in it, and `sig`'s logs only that a guarded call panicked, never the payload.
//!
//! The runtime guards one more kind of call the same way: a picture's decoder, third-party code
//! fed a page's bytes (`sighurt_runtime::picture`), whose panic is that picture's failure.
//!
//! Must not own: what the caller does after a panic, or the notice's wording beyond
//! [`Panicked`]'s.

use std::cell::Cell;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    /// How many guarded calls this thread is inside.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// A guarded function panicked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panicked {
    /// The function's description, as the experience gave it.
    pub describe: String,
}

impl fmt::Display for Panicked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the experience's function \"{}\" panicked; sig did nothing for it and carries on",
            self.describe
        )
    }
}

/// Calls `f`, a function of the experience described as `describe`, catching its panic.
pub fn guard<R>(describe: &str, f: impl FnOnce() -> R) -> Result<R, Panicked> {
    /// Leaves the marked region however the call ends.
    struct Mark;
    impl Drop for Mark {
        fn drop(&mut self) {
            DEPTH.with(|depth| depth.set(depth.get() - 1));
        }
    }
    DEPTH.with(|depth| depth.set(depth.get() + 1));
    let mark = Mark;
    // `AssertUnwindSafe`: what `f` shares is not rolled back (the module's contract).
    let result = catch_unwind(AssertUnwindSafe(f));
    drop(mark);
    result.map_err(|payload| {
        // A payload whose destructor panics is let go rather than dropped.
        if let Err(again) = catch_unwind(AssertUnwindSafe(move || drop(payload))) {
            std::mem::forget(again);
        }
        Panicked {
            describe: describe.to_owned(),
        }
    })
}

/// Whether this thread is inside a [`guard`]ed call now: for panic hooks.
pub fn guarded() -> bool {
    DEPTH.with(|depth| depth.get() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_is_caught_marked_and_named() {
        assert!(!guarded());
        assert_eq!(guard("fine", || 7), Ok(7));
        let seen = std::sync::Mutex::new(Vec::new());
        let result = guard("copy the title", || {
            seen.lock().unwrap().push(guarded());
            // A multibyte title cut in a character: the classic.
            let title = "ä";
            let _ = &title[..1];
        });
        assert_eq!(
            result,
            Err(Panicked {
                describe: "copy the title".into()
            })
        );
        assert_eq!(*seen.lock().unwrap(), [true]);
        assert!(!guarded(), "the mark ends with the call");
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("\"copy the title\" panicked"));
        // Nested calls keep the mark until the outer one ends.
        let _ = guard("outer", || {
            let _ = guard("inner", || panic!("inner"));
            assert!(guarded());
        });
        assert!(!guarded());
    }
}
