//! What a page does by a clock that has gone on each time it is read.
//!
//! Some machines count time so coarsely that two readings in a row are often
//! the same, and a comparison of one with the other passes there though it
//! never does on a reader. The clock is one for the whole program, which is
//! why this is a program of its own.

use kobo_page::live::Status;
use kobo_page::net::Offline;
use kobo_page::{LivePage, Options};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// A tenth of a millisecond later than the last time it was asked.
fn moving() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    static READ: AtomicU64 = AtomicU64::new(0);
    let read = READ.fetch_add(1, Ordering::Relaxed);
    *START.get_or_init(Instant::now) + Duration::from_micros(100 * read)
}

#[test]
fn a_page_that_asks_for_idle_moments_gets_them_and_then_rests() {
    kobo_js::clock::replace(moving);
    let mut page = LivePage::new(
        "https://example.com/",
        Options::default(),
        Box::new(Offline::new()),
    );
    page.read(
        "<!doctype html><p>text</p><script>
            var n = 0;
            requestIdleCallback(function again() { if (++n < 5) requestIdleCallback(again); });
        </script>",
    );
    page.end();
    let rested = (0..50_000).any(|_| page.step(Duration::ZERO) == Status::Idle);
    assert_eq!(page.eval("String(n)").as_deref(), Ok("5"));
    assert!(rested, "the page never comes to rest");
}
