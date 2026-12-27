//! What the computer finds out about a PDF score before sending it.
//!
//! The reader draws the pages. The computer only makes sure the file is a PDF
//! and counts its pages, so that the library can say how long a score is
//! before anybody has opened it. The reader's own count is the one it turns
//! pages by, so a file that hides its count from here is sent all the same.

use std::io::Read as _;

/// How far into a file its first line may be. Mail programs and scanners put
/// a few lines of their own in front of it.
const HEADER_WITHIN: usize = 1024;
/// The most one packed stream may open to. A list of pages is far smaller.
const MOST_UNPACKED: u64 = 32 * 1024 * 1024;

pub(super) fn is_pdf(bytes: &[u8]) -> bool {
    find(&bytes[..bytes.len().min(HEADER_WITHIN)], b"%PDF-").is_some()
}

/// How many pages the PDF says it has.
///
/// Its pages hang from a tree whose every branch counts the pages under it,
/// so the largest count in any branch is the whole. Files since PDF 1.5 may
/// keep the tree inside a packed stream of objects.
pub(super) fn pages(bytes: &[u8]) -> Option<u32> {
    let mut most = largest_count(bytes);
    let mut from = 0;
    while let Some(found) = find(&bytes[from..], b"/ObjStm") {
        let at = from + found;
        from = at + 1;
        let Some(start) = find(&bytes[at..], b"stream").map(|start| at + start + 6) else {
            break;
        };
        let packed = bytes[start..]
            .strip_prefix(b"\r\n")
            .or_else(|| bytes[start..].strip_prefix(b"\n"))
            .unwrap_or(&bytes[start..]);
        let mut objects = Vec::new();
        // One that will not open is passed over; what came out of it before
        // it stopped is still read.
        let _ = flate2::read::ZlibDecoder::new(packed)
            .take(MOST_UNPACKED)
            .read_to_end(&mut objects);
        most = most.max(largest_count(&objects));
    }
    most.filter(|count| *count > 0)
}

fn find(bytes: &[u8], what: &[u8]) -> Option<usize> {
    bytes.windows(what.len()).position(|window| window == what)
}

/// The largest `/Count` of a dictionary whose `/Type` is `/Pages`.
///
/// Follows the brackets, so that a count is only ever read from the same
/// dictionary as the type. An outline has a count too, and is not pages.
fn largest_count(bytes: &[u8]) -> Option<u32> {
    let mut open: Vec<(bool, Option<u32>)> = Vec::new();
    let mut most = None;
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if rest.starts_with(b"<<") {
            open.push((false, None));
            at += 2;
        } else if rest.starts_with(b">>") {
            if let Some((true, count)) = open.pop() {
                most = most.max(count);
            }
            at += 2;
        } else if rest.starts_with(b"endobj") {
            // Whatever a picture's bytes looked like, the next object starts
            // outside every bracket.
            open.clear();
            at += 6;
        } else if let Some(value) = after(rest, b"/Type") {
            if let Some(dictionary) = open.last_mut() {
                let pages = value.strip_prefix(b"/Pages");
                dictionary.0 |= pages.is_some_and(|after| {
                    after
                        .first()
                        .is_none_or(|next| !next.is_ascii_alphanumeric())
                });
            }
            at += 5;
        } else if let Some(value) = after(rest, b"/Count") {
            let digits = value
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            if let Some(dictionary) = open.last_mut() {
                dictionary.1 = std::str::from_utf8(&value[..digits])
                    .ok()
                    .and_then(|digits| digits.parse().ok());
            }
            at += 6;
        } else {
            at += 1;
        }
    }
    most
}

/// What follows `name` and the space after it, when `bytes` begin with it.
fn after<'a>(bytes: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    bytes.strip_prefix(name).map(<[u8]>::trim_ascii_start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    const TREE: &[u8] = b"<</Type/Catalog/Pages 2 0 R/Outlines 9 0 R>>\
<</Type/Outlines/Count 40>><</Type /Pages/Kids[3 0 R 4 0 R]/Count 6>>\
<</Type/Pages/Parent 2 0 R/Resources<</Font<</F 5 0 R>>>>/Count 4>>";

    #[test]
    fn the_pages_of_the_whole_tree_are_counted_and_an_outline_is_not() {
        let mut file = b"%PDF-1.4\n2 0 obj".to_vec();
        file.extend_from_slice(TREE);
        file.extend_from_slice(b"endobj");
        assert!(is_pdf(&file));
        assert_eq!(pages(&file), Some(6));
    }

    #[test]
    fn a_tree_packed_into_a_stream_of_objects_is_counted_too() {
        let mut packed =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        packed.write_all(TREE).expect("pack");
        let packed = packed.finish().expect("pack");
        let mut file = b"%PDF-1.5\n7 0 obj<</Type/ObjStm/N 3/First 0/Length 9>>stream\r\n".to_vec();
        file.extend_from_slice(&packed);
        file.extend_from_slice(b"\nendstream endobj");
        assert_eq!(pages(&file), Some(6));
    }

    #[test]
    fn a_count_that_cannot_be_found_is_none_and_a_web_page_is_not_a_pdf() {
        assert_eq!(pages(b"%PDF-1.7 << /Type /Page /Count 3 >>"), None);
        assert_eq!(pages(b"%PDF-1.7 >> /Type/ObjStm stream\nnot packed"), None);
        assert!(!is_pdf(b"<html>Sign in to download</html>"));
    }
}
