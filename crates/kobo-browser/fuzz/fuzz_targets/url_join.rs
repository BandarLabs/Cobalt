//! Joining a reference onto a base yields a URL that survives a serialize and parse round trip.
#![no_main]

use kobo_web_document::Url;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let (base, reference) = text.split_once('\n').unwrap_or(("https://example.com/a/b/c.html?q#f", text));
    let Ok(base) = Url::parse(base) else {
        return;
    };
    if let Ok(joined) = base.join(reference) {
        let again = Url::parse(&joined.to_string());
        assert_eq!(again.as_ref(), Ok(&joined));
    }
});
