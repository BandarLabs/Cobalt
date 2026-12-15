//! Which books are new to the card since Books last looked.
//!
//! Recent was the books opened lately and nothing else, and the Library puts
//! opened books first and the rest by title. So a book sent to the reader a
//! minute ago stood wherever its title put it among everything never opened,
//! and its owner went to Recent for it, did not find it, and paged through
//! the Library instead. A book that has just arrived is recent in the sense
//! they meant.
//!
//! The listing does not say when a file arrived, and asking it to would be a
//! change to the wire for every application. Books can tell without it: it
//! keeps a mark for every book it has been shown, and one it has no mark for
//! is new. The marks are a hash of each identifier and not the identifiers
//! themselves, so two thousand books are sixteen bytes a line and the record
//! stays one small value in the store.

use std::collections::BTreeSet;
use std::fmt::Write as _;

/// Store key for the marks of every book Books has been shown.
pub const SEEN: &str = "seen-v1";

/// How many books that arrived and have not been opened stand in Recent.
///
/// They are kept apart from the count of opened books, so a folder of five
/// hundred copied over at once cannot push out the book being read.
pub const KEPT: usize = 8;

/// What Books knows of the books it was shown before.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Seen {
    /// The store has not answered yet. Nothing is concluded from a listing.
    Unread,
    /// The store holds no record: Books has never kept one. Everything on
    /// the card is taken as seen, or the first start after this arrived
    /// would call a whole library new.
    Never,
    /// The marks of the books in the last listings.
    Known(BTreeSet<u64>),
}

/// The three things that have to be in hand before a book is called new.
///
/// They arrive in no fixed order, the listing from the card and the other
/// two from the store, so each is noted as it lands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Watch {
    /// The books Books has been shown before.
    pub seen: Seen,
    /// Whether the store has answered for the recent books. New ones are
    /// not added before it has, or its answer would replace the list they
    /// were put in.
    pub recent_read: bool,
    /// Whether a listing of the card has landed since Books started.
    pub listed: bool,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            seen: Seen::Unread,
            recent_read: false,
            listed: false,
        }
    }
}

/// The mark kept for a book: FNV-1a over its identifier.
#[must_use]
pub fn mark(id: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in id.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[must_use]
pub fn encode(marks: &BTreeSet<u64>) -> Vec<u8> {
    let mut out = String::with_capacity(marks.len() * 17);
    for mark in marks {
        let _ = writeln!(out, "{mark:016x}");
    }
    out.into_bytes()
}

/// Reads [`encode`] back. A line that is not a mark is skipped: the book it
/// stood for is called new once, which is the mild way to be wrong.
#[must_use]
pub fn decode(bytes: &[u8]) -> BTreeSet<u64> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| u64::from_str_radix(line.trim(), 16).ok())
        .collect()
}

/// The books in `listed` that `seen` has no mark for, in the listing's
/// order, and the marks to keep from now on.
///
/// `whole` says the listing reached every folder. A partial one only adds
/// marks: a book it missed is still on the card, and forgetting its mark
/// would announce it as new the next time the listing is whole.
#[must_use]
pub fn since<'a>(
    seen: &BTreeSet<u64>,
    listed: impl IntoIterator<Item = &'a str>,
    whole: bool,
) -> (Vec<&'a str>, BTreeSet<u64>) {
    let mut new = Vec::new();
    let mut marks = BTreeSet::new();
    for id in listed {
        let mark = mark(id);
        if !seen.contains(&mark) && marks.insert(mark) {
            new.push(id);
        } else {
            marks.insert(mark);
        }
    }
    if !whole {
        marks.extend(seen.iter().copied());
    }
    (new, marks)
}

#[cfg(test)]
mod tests {
    use super::{decode, encode, mark, since};
    use std::collections::BTreeSet;

    #[test]
    fn marks_survive_being_written_and_read_back_and_a_damaged_line_is_skipped() {
        let marks: BTreeSet<u64> = ["0/a.epub", "0/Books/b.epub", "2/c.txt"]
            .into_iter()
            .map(mark)
            .collect();
        assert_eq!(marks.len(), 3);
        let mut bytes = encode(&marks);
        assert_eq!(decode(&bytes), marks);
        bytes.extend_from_slice(b"not a mark\n");
        assert_eq!(decode(&bytes), marks);
    }

    #[test]
    fn a_book_with_no_mark_is_new_once_and_in_the_order_it_was_listed() {
        let seen: BTreeSet<u64> = [mark("0/old.epub")].into();
        let (new, marks) = since(&seen, ["0/b.epub", "0/old.epub", "0/a.epub"], true);
        assert_eq!(new, ["0/b.epub", "0/a.epub"]);
        let (again, _) = since(&marks, ["0/b.epub", "0/old.epub", "0/a.epub"], true);
        assert!(again.is_empty());
    }

    #[test]
    fn a_book_taken_off_the_card_and_put_back_is_new_again() {
        let seen: BTreeSet<u64> = [mark("0/a.epub"), mark("0/b.epub")].into();
        let (_, without) = since(&seen, ["0/a.epub"], true);
        let (new, _) = since(&without, ["0/a.epub", "0/b.epub"], true);
        assert_eq!(new, ["0/b.epub"]);
    }

    #[test]
    fn a_listing_that_did_not_reach_every_folder_forgets_no_book_it_missed() {
        let seen: BTreeSet<u64> = [mark("0/a.epub"), mark("0/far/b.epub")].into();
        let (new, kept) = since(&seen, ["0/a.epub"], false);
        assert!(new.is_empty());
        let (new, _) = since(&kept, ["0/a.epub", "0/far/b.epub"], true);
        assert!(
            new.is_empty(),
            "a book a partial listing missed came back as new"
        );
    }
}
