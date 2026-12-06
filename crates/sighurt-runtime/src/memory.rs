//! Handing memory back to the system when a view has closed.
//!
//! glibc's allocator keeps the pages a closed page's memory was in: what Servo reports as
//! allocated stayed level over ten visits of one page in one tab (467 and 449 MiB at the third
//! and the eighth), while what the allocator held of the system grew by about 75 MiB a visit
//! and `sig`'s resident size with it, from 544 MiB to 1 518 MiB (louise-pc, 6 December 2026,
//! decision 180). `malloc_trim` gives the free pages of every arena back: with it the same ten
//! visits end at 1 042 MiB and stay there. An engine has freed a view's memory when it reports
//! the view closed, so that is when it is called: about a second later, so that the threads
//! that were the page have ended, once however many views closed meanwhile, and on a thread
//! of its own, since it walks the whole heap.
//!
//! It owns that one short-lived thread and the call. It does not own what is freed or when a
//! view closes, and it does nothing where the C library is not glibc.

/// An engine reported a view closed: its memory is free, and the allocator may hand the pages
/// back.
pub fn view_closed() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    glibc::trim_soon();
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod glibc {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// A trim is on its way: one thread sleeps or trims.
    static PENDING: AtomicBool = AtomicBool::new(false);
    /// How long after a view closed the heap is trimmed.
    const SETTLE: Duration = Duration::from_secs(1);

    pub(super) fn trim_soon() {
        if PENDING.swap(true, Ordering::AcqRel) {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("sig-trim".into())
            .spawn(|| {
                std::thread::sleep(SETTLE);
                // A view that closes from here on gets a trim of its own.
                PENDING.store(false, Ordering::Release);
                // SAFETY: `malloc_trim` may be called from any thread; it takes each arena's
                // lock in turn.
                unsafe { libc::malloc_trim(0) };
            });
        if spawned.is_err() {
            PENDING.store(false, Ordering::Release);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn views_closing_together_share_one_trim_and_a_later_one_gets_its_own() {
            trim_soon();
            assert!(PENDING.load(Ordering::Acquire));
            // A second view closing meanwhile starts nothing more.
            trim_soon();
            let until = std::time::Instant::now() + SETTLE + Duration::from_secs(5);
            while PENDING.load(Ordering::Acquire) {
                assert!(std::time::Instant::now() < until, "the trim never ran");
                std::thread::sleep(Duration::from_millis(20));
            }
            trim_soon();
            assert!(PENDING.load(Ordering::Acquire));
        }
    }
}
