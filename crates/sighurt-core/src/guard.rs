//! Calling a function of the experience (a label's, for now) so that its panic does not take
//! the browser down: [`call`] catches the panic of that one invocation, and while it runs a
//! thread-local marker ([`guarded`]) tells the process's panic hooks that a panic here is
//! recovered from: the terminal's hooks leave the terminal as it is, and `main`'s logs only
//! that the function (by its description) panicked, never the payload, which can hold page
//! text the function read.
//!
//! The contract is narrow: only the invocation is caught, and the caller gives its ordinary
//! "nothing" outcome; whatever the function captured and changed is not rolled back; a
//! destructor that panics while unwinding, or a panicking hook, still aborts. It needs
//! unwinding panics, which every profile of the native browser keeps.
//!
//! Must not own: what the caller does with a failure (the notice, disabling the function).

use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};

thread_local! {
    /// The description of the function being called on this thread, while one is.
    static GUARDED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Runs `f`, the experience's function described as `describe`: `Some` of what it returned,
/// or `None` when it panicked. The payload is dropped unread.
pub fn call<R>(describe: &str, f: impl FnOnce() -> R) -> Option<R> {
    let previous = GUARDED.with(|g| g.replace(Some(describe.to_owned())));
    let result = catch_unwind(AssertUnwindSafe(f));
    GUARDED.with(|g| *g.borrow_mut() = previous);
    result.ok()
}

/// The description of the experience's function this thread is calling through [`call`], if
/// it is in one: a panic hook that sees `Some` is seeing a recovered panic.
pub fn guarded() -> Option<String> {
    GUARDED.with(|g| g.try_borrow().ok().and_then(|g| g.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_is_none_and_the_marker_is_scoped() {
        assert_eq!(guarded(), None);
        assert_eq!(call("ok", || 1 + 1), Some(2));
        let seen = call("outer", || {
            let inner = call("inner", guarded);
            (inner, guarded())
        });
        assert_eq!(
            seen,
            Some((Some(Some("inner".into())), Some("outer".into())))
        );
        // The test harness's hook prints this one; the browser's hooks would not.
        let caught: Option<()> = call("boom", || panic!("a panic of the test's"));
        assert_eq!(caught, None);
        assert_eq!(guarded(), None);
    }
}
