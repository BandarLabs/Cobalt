//! Linked and data-URI stylesheet admission must refuse or return text, never panic.
#![no_main]

use kobo_web_document::data_stylesheet;
use kobo_web_document::stylesheet_bytes::{decode_linked, EncodingHint, LinkedContext};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    for protocol in [EncodingHint::Absent, EncodingHint::ConfirmedUtf8, EncodingHint::Unsupported] {
        for environment in [EncodingHint::Absent, EncodingHint::ConfirmedUtf8] {
            if let Ok(decoded) = decode_linked(data, LinkedContext { protocol, environment }) {
                assert!(decoded.text.len() <= data.len());
            }
        }
    }
    if let Ok(uri) = std::str::from_utf8(data) {
        let _ = data_stylesheet::decode(uri);
    }
});
