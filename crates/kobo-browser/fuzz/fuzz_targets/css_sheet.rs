//! Any stylesheet bytes against a fixed document: the CSS parser and cascade finish.
#![no_main]

use kobo_web_document::{parse_style_tree, Limits};
use libfuzzer_sys::fuzz_target;

const HTML: &[u8] = b"<!doctype html><html><head><title>t</title></head><body class=\"a b\" id=main><div class=a style=\"color:red\"><p id=p1>text <a href=\"/x\">link</a> <em>em</em></p><ul><li>one<li>two</ul><table><tr><td>c</table></div></body></html>";

fuzz_target!(|data: &[u8]| {
    let _ = parse_style_tree(HTML, &[data.to_vec()], &Limits::DEFAULT);
});
