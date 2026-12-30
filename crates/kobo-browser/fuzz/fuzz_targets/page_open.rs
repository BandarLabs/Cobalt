//! Any bytes as a page in the engine that shows it: read in two pieces as a
//! site may send them, with its scripts and styles, laid out for two sizes of
//! screen, and touched. Whatever comes of it, the page has to be there after.
#![no_main]

use kobo_page::live::{LivePage, Options};
use kobo_page::net::Offline;
use kobo_paint::FontBook;
use libfuzzer_sys::fuzz_target;
use std::rc::Rc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(1);
/// A build that checks every access is slow to notice that time is up.
const LATE: Duration = Duration::from_secs(8);

thread_local! {
    /// One for all pages. Reading the fonts anew for each takes most of the
    /// time there is, and leaves a few pages a second.
    static BOOK: Rc<FontBook> = Rc::new(FontBook::new());
}

fuzz_target!(|data: &[u8]| {
    let Some((&first, bytes)) = data.split_first() else {
        return;
    };
    let start = Instant::now();
    let options = Options {
        heap: 24 << 20,
        beside: 24 << 20,
        patience: PATIENCE,
        // Without one there is nothing to draw, and nothing is laid out.
        book: Some(BOOK.with(Rc::clone)),
        ..Options::default()
    };
    let mut page = LivePage::new("https://example.org/", options, Box::new(Offline::new()));
    let (head, rest) = bytes.split_at(usize::from(first) * bytes.len() / 256);
    page.read_bytes(head);
    page.read_bytes(rest);
    page.end();
    page.run(Duration::from_millis(50));
    // Only a page that has nothing to show, or was ended for its memory or its
    // time, comes without a scene.
    let _ = page.scene();
    page.tap(u32::from(first) % 16);
    page.resize(320, 480, 2.0);
    page.run(Duration::from_millis(50));
    let _ = (page.scene(), page.snapshot());
    let took = start.elapsed();
    assert!(took < PATIENCE * 6 + LATE, "it took {took:?}");
});
