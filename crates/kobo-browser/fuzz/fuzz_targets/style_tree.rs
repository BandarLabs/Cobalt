//! Any HTML plus any linked sheet: the style arena builds within limits.
#![no_main]

use kobo_web_document::{parse_coloured_document, parse_style_tree, Limits, Url};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&first, rest)) = data.split_first() else {
        return;
    };
    let cut = if rest.is_empty() { 0 } else { usize::from(first) % (rest.len() + 1) };
    let (html, sheet) = rest.split_at(cut);
    let _ = parse_style_tree(html, &[sheet.to_vec()], &Limits::DEFAULT);
    if let Ok(base) = Url::parse("https://example.com/a/page.html") {
        let _ = parse_coloured_document(html, &base, &Limits::DEFAULT);
    }
});
