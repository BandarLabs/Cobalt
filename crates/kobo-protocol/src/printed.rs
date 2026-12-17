//! The list of documents printed to the reader, as the runtime writes it and
//! Books reads it.
//!
//! The runtime receives printed pages and keeps each document as one file in
//! a folder of its own. Books cannot look in a folder, so the runtime also
//! keeps this list there, and Books is given a read-only view of the folder
//! through its shelf. The list is the only place a document's name is kept:
//! the files are named by when they arrived.
//!
//! Plain lines rather than a structured format, because both ends are small
//! and this crate, which is the one thing they share, parses nothing else. A
//! line that cannot be read is passed over, so one bad entry costs one
//! document its place in the list and not the owner the whole pile.

use super::is_valid_key;

/// The prefix a printed document's file, and this list, carry on Books'
/// shelf.
pub const WINDOW: &str = "printed.";
/// The list's name in the folder.
pub const INDEX: &str = "index";
/// What every document's file name ends with. The pages are pictures in an
/// archive, the form the page-picture reader already opens.
pub const SUFFIX: &str = ".cbz";
/// The most documents kept. Printed pages are read and done with, and the
/// card they sit on is shared with the owner's library, so the oldest go
/// when a new one would make more than this.
pub const MAX_DOCUMENTS: usize = 40;
/// The longest name a document is listed under, in bytes.
pub const MAX_TITLE_LEN: usize = 120;
/// The largest list read back: every entry at its longest, with room.
pub const MAX_INDEX_BYTES: usize = 16 * 1024;
/// The largest document kept, which is the largest archive the page-picture
/// reader opens and the largest file a shelf hands over.
pub const MAX_DOCUMENT_BYTES: usize = 32 * 1024 * 1024;

/// The folder the documents and this list are kept in, from the card's
/// root. A notice that a document arrived names its file by this path, and
/// Books is handed that path to open when the notice is tapped.
pub const FOLDER: &str = ".adds/cobalt/data/printer";

/// The key Settings keeps the printer's switch under in its own saved
/// state, where the runtime reads it: `on` or `off`, and off when nothing
/// is kept.
pub const SWITCH: &str = "printer";

const HEADING: &str = "cobalt-printed 1";

/// The file a path the runtime handed over names, when the path is one of a
/// printed document. The path is a library identifier in form, with the
/// card's place in front, and names nothing the library lists.
#[must_use]
pub fn file_of(path: &str) -> Option<&str> {
    let file = path
        .split_once('/')
        .map_or(path, |(_, rest)| rest)
        .strip_prefix(FOLDER)?
        .strip_prefix('/')?;
    (file.ends_with(SUFFIX) && is_valid_key(file)).then_some(file)
}

/// One printed document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Document {
    /// Its file in the folder, without the shelf prefix.
    pub file: String,
    /// The name the sender gave the print, or the reader's own word for one
    /// that came with none.
    pub title: String,
    pub pages: u16,
    /// When it arrived, in milliseconds since 1970 by the reader's clock.
    pub printed_at: u64,
}

impl Document {
    /// The name Books asks its shelf for to read this document.
    #[must_use]
    pub fn shelf_name(&self) -> String {
        format!("{WINDOW}{}", self.file)
    }

    fn sound(&self) -> bool {
        self.file.ends_with(SUFFIX)
            && is_valid_key(&self.file)
            && is_valid_key(&self.shelf_name())
            && self.pages > 0
            && !self.title.is_empty()
            && self.title.len() <= MAX_TITLE_LEN
            && !self.title.chars().any(char::is_control)
    }
}

/// A title made fit for the list: one line, no control characters, cut to
/// [`MAX_TITLE_LEN`] on a character boundary. `None` when nothing is left.
#[must_use]
pub fn plain_title(title: &str) -> Option<String> {
    let mut plain = String::new();
    for character in title.trim().chars() {
        let character = if character.is_control() {
            ' '
        } else {
            character
        };
        if plain.len() + character.len_utf8() > MAX_TITLE_LEN {
            break;
        }
        plain.push(character);
    }
    let plain = plain.trim().to_owned();
    (!plain.is_empty()).then_some(plain)
}

/// The file a document that arrived at `printed_at` is kept as. `again`
/// tells apart two that arrived in the same millisecond.
#[must_use]
pub fn file_name(printed_at: u64, again: u32) -> String {
    format!("p{printed_at:012x}-{again}{SUFFIX}")
}

/// The list as it is written, newest first as given.
#[must_use]
pub fn encode(documents: &[Document]) -> Vec<u8> {
    let mut text = String::from(HEADING);
    text.push('\n');
    for document in documents.iter().filter(|document| document.sound()) {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            document.file, document.pages, document.printed_at, document.title
        ));
    }
    text.into_bytes()
}

/// Reads the list back. Empty for a list that is too large, is not this
/// format, or is from a version this does not know.
#[must_use]
pub fn decode(bytes: &[u8]) -> Vec<Document> {
    if bytes.len() > MAX_INDEX_BYTES {
        return Vec::new();
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    let mut lines = text.lines();
    if lines.next() != Some(HEADING) {
        return Vec::new();
    }
    lines
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let document = Document {
                file: fields.next()?.to_owned(),
                pages: fields.next()?.parse().ok()?,
                printed_at: fields.next()?.parse().ok()?,
                title: fields.next()?.to_owned(),
            };
            document.sound().then_some(document)
        })
        .take(MAX_DOCUMENTS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(title: &str, at: u64) -> Document {
        Document {
            file: file_name(at, 0),
            title: title.to_owned(),
            pages: 3,
            printed_at: at,
        }
    }

    #[test]
    fn documents_keep_their_names_pages_and_order_through_the_list() {
        let documents = vec![
            document("Boarding pass", 1_765_800_000_000),
            document("Recipe: flatbread, 2 pages", 1_765_700_000_000),
        ];
        assert_eq!(decode(&encode(&documents)), documents);
    }

    #[test]
    fn a_file_name_is_one_a_shelf_will_hand_over_under_the_window() {
        let document = document("Map", u64::MAX);
        assert!(is_valid_key(&document.file));
        assert!(is_valid_key(&document.shelf_name()));
        assert!(document.shelf_name().starts_with(WINDOW));
    }

    #[test]
    fn a_line_that_cannot_be_read_costs_only_its_own_document() {
        let good = document("Tickets", 1_765_800_000_000);
        let mut text = String::from_utf8(encode(std::slice::from_ref(&good))).expect("text");
        text.push_str("../escape.cbz\t1\t5\tOut of the folder\n");
        text.push_str("p1-0.cbz\tmany\t5\tNo page count\n");
        text.push_str("p2-0.cbz\t0\t5\tNo pages\n");
        text.push_str("p3-0.epub\t2\t5\tNot a printed document\n");
        text.push_str("half a line\n");
        assert_eq!(decode(text.as_bytes()), [good]);
    }

    #[test]
    fn a_list_from_another_version_or_past_the_limit_reads_as_empty() {
        assert!(decode(b"cobalt-printed 2\np1-0.cbz\t1\t5\tLater\n").is_empty());
        assert!(decode(&vec![b'x'; MAX_INDEX_BYTES + 1]).is_empty());
        assert!(decode(&[0xff, 0xfe]).is_empty());
    }

    #[test]
    fn a_path_names_a_printed_document_only_inside_the_printed_folder() {
        let file = file_name(1_765_800_000_000, 0);
        assert_eq!(file_of(&format!("0/{FOLDER}/{file}")), Some(file.as_str()));
        assert_eq!(file_of(&format!("0/Articles/{file}")), None);
        assert_eq!(file_of(&format!("0/{FOLDER}/deeper/{file}")), None);
        assert_eq!(file_of(&format!("0/{FOLDER}/../{file}")), None);
        assert_eq!(file_of(&format!("0/{FOLDER}/{INDEX}")), None);
    }

    #[test]
    fn a_title_is_made_one_plain_line_and_an_empty_one_is_no_title() {
        assert_eq!(
            plain_title("  Minutes\tof the\nmeeting  ").as_deref(),
            Some("Minutes of the meeting")
        );
        assert_eq!(plain_title(" \n "), None);
        let long = "é".repeat(MAX_TITLE_LEN);
        let cut = plain_title(&long).expect("a title");
        assert!(cut.len() <= MAX_TITLE_LEN);
        assert!(cut.chars().all(|character| character == 'é'));
    }

    #[test]
    fn a_title_with_a_tab_or_a_line_break_is_never_written() {
        let mut odd = document("Two\tfields", 5);
        assert!(!String::from_utf8(encode(&[odd.clone()]))
            .expect("text")
            .contains("Two"));
        odd.title = "Two\nlines".to_owned();
        assert_eq!(encode(&[odd]), format!("{HEADING}\n").into_bytes());
    }
}
