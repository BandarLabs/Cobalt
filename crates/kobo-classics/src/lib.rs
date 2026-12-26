//! Public-domain books found, fetched and cut into readings.
//!
//! Project Gutenberg keeps each book as one plain text file: a licence, a
//! title page, a list of contents, the book, and more licence. Lines are cut
//! at seventy columns, italics are written between underscores and a new
//! chapter is a few blank lines. This crate turns that into something a
//! reader would call a book, and keeps only the part asked for:
//!
//! - [`fetch`] brings the file over in pieces small enough for the reader,
//! - [`clean`] finds one work in it by its first and last words, joins its
//!   lines and tells headings, verse, letters and prose apart,
//! - [`typeset`] gives it the quotation marks and dashes print would have,
//! - [`cut`] lists the places a reading may stop and plans readings of a
//!   chosen length over them,
//! - [`page`] turns a stretch of the kept text into a document to read.
//!
//! The rules were worked out against the real files, with the scripts in
//! `apps/instalments/make`, which follow the same steps in Python.

pub mod clean;
pub mod cut;
pub mod fetch;
pub mod page;
pub mod typeset;

pub use clean::{Cleaned, Cleaner, Missing};
pub use cut::{Joint, JointKind, Map, Plan};
pub use fetch::{Download, Progress};
pub use page::{Block, Front, Kind};

/// How many words a minute a reading is planned at.
///
/// Studies of adults reading English prose silently put the average near
/// this. It is a round figure to plan by and no measure of the reader.
pub const WORDS_A_MINUTE: u32 = 240;

/// How long some words take to read, in whole minutes and never none.
#[must_use]
pub const fn minutes(words: u32) -> u32 {
    let whole = (words + WORDS_A_MINUTE / 2) / WORDS_A_MINUTE;
    if whole == 0 {
        1
    } else {
        whole
    }
}

#[cfg(test)]
mod tests {
    use super::minutes;

    #[test]
    fn minutes_are_rounded_and_a_short_piece_still_takes_one() {
        assert_eq!(minutes(0), 1);
        assert_eq!(minutes(100), 1);
        assert_eq!(minutes(359), 1);
        assert_eq!(minutes(360), 2);
        assert_eq!(minutes(4_800), 20);
    }
}
