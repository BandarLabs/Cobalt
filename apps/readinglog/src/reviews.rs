//! What the owner wrote about a book at length.
//!
//! A review can run to many pages, so reviews are kept apart from the books:
//! rating a book does not write its review again, and one long review does
//! not crowd the books beside it out of a record. They are kept word for word,
//! with the formatting a service put in them, because the copy that goes back
//! to a computer should be the one that came.

use kobo_json::Value;
use kobo_state::record::{Error, Schema};
use std::collections::{BTreeMap, BTreeSet};

/// The longest review kept, in bytes. The services stop an owner at twenty
/// thousand characters, and this holds that many in any script.
pub const MAX_REVIEW: usize = 80 * 1024;
/// Bytes of reviews in one record. Quotation marks take two bytes once
/// written, so this leaves room for a review of nothing else.
const ROOM: usize = 120 * 1024;
/// Records of reviews. With the records of books and the rest, the store's
/// limit on names is not reached.
pub const MAX_RECORDS: u32 = 60;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Kept {
    record: u32,
    text: String,
    spoiler: bool,
}

#[derive(Debug, Default)]
pub struct Reviews {
    kept: BTreeMap<u32, Kept>,
    /// How many bytes of reviews each record holds.
    sizes: BTreeMap<u32, usize>,
    /// Records that could not be read, and are not written over.
    closed: BTreeSet<u32>,
    changed: BTreeSet<u32>,
}

fn schema() -> Schema {
    Schema::new("reading-log.reviews", 1, 256 * 1024).expect("a valid record name and limit")
}

impl Reviews {
    pub fn get(&self, book: u32) -> Option<&str> {
        self.kept.get(&book).map(|kept| kept.text.as_str())
    }

    pub fn is_spoiler(&self, book: u32) -> bool {
        self.kept.get(&book).is_some_and(|kept| kept.spoiler)
    }

    pub fn is_missing_some(&self) -> bool {
        !self.closed.is_empty()
    }

    /// Keeps a review. Returns whether there was room for the whole of it.
    pub fn set(&mut self, book: u32, text: &str, spoiler: bool) -> bool {
        let text: String = text
            .trim()
            .chars()
            .filter(|character| *character == '\n' || !character.is_control())
            .collect();
        if text.is_empty() {
            self.remove(book);
            return true;
        }
        if text.len() > MAX_REVIEW {
            return false;
        }
        let before = self.kept.get(&book).cloned();
        self.remove(book);
        let size = |record: &u32| self.sizes.get(record).copied().unwrap_or(0);
        let Some(record) = (0..MAX_RECORDS)
            .find(|record| !self.closed.contains(record) && size(record) + text.len() <= ROOM)
        else {
            // A longer version that does not fit must not cost the owner the
            // one they had.
            if let Some(old) = before {
                *self.sizes.entry(old.record).or_default() += old.text.len();
                self.kept.insert(book, old);
            }
            return false;
        };
        *self.sizes.entry(record).or_default() += text.len();
        self.changed.insert(record);
        self.kept.insert(
            book,
            Kept {
                record,
                text,
                spoiler,
            },
        );
        true
    }

    pub fn remove(&mut self, book: u32) {
        if let Some(old) = self.kept.remove(&book) {
            if let Some(size) = self.sizes.get_mut(&old.record) {
                *size = size.saturating_sub(old.text.len());
            }
            self.changed.insert(old.record);
        }
    }

    /// The records changed since this was last asked.
    pub fn take_changed(&mut self) -> BTreeSet<u32> {
        std::mem::take(&mut self.changed)
    }

    pub fn close(&mut self, record: u32) {
        self.closed.insert(record);
    }

    /// How many records there are to load next time.
    pub fn records(&self) -> u32 {
        self.sizes
            .keys()
            .chain(&self.closed)
            .max()
            .map_or(0, |last| last + 1)
    }

    /// # Errors
    ///
    /// Refuses a record larger than the store takes, which the room given to
    /// each keeps out of reach.
    pub fn encode(&self, record: u32) -> Result<Vec<u8>, Error> {
        let reviews = self
            .kept
            .iter()
            .filter(|(_, kept)| kept.record == record)
            .map(|(book, kept)| {
                Value::Array(vec![
                    Value::from(*book),
                    Value::from(kept.text.as_str()),
                    Value::from(kept.spoiler),
                ])
            })
            .collect();
        schema().encode(&Value::Array(reviews))
    }

    /// # Errors
    ///
    /// Says why the record could not be read.
    pub fn restore(&mut self, record: u32, bytes: &[u8]) -> Result<(), Error> {
        let restored = schema()
            .restore(Some(bytes), |_, _| Err(Error::MigrationUnavailable))?
            .ok_or(Error::Corrupt)?;
        let mut found = Vec::new();
        for review in restored.payload.as_array().ok_or(Error::Corrupt)? {
            let book = review
                .index(0)
                .and_then(Value::as_i64)
                .and_then(|book| u32::try_from(book).ok())
                .ok_or(Error::Corrupt)?;
            let text = review
                .index(1)
                .and_then(Value::as_str)
                .ok_or(Error::Corrupt)?;
            let spoiler = review.index(2).and_then(Value::as_bool).unwrap_or(false);
            found.push((book, text.to_owned(), spoiler));
        }
        for (book, text, spoiler) in found {
            *self.sizes.entry(record).or_default() += text.len();
            self.kept.insert(
                book,
                Kept {
                    record,
                    text,
                    spoiler,
                },
            );
        }
        Ok(())
    }
}

/// A review as it reads on the page, without the tags the services write
/// their line breaks and italics in.
pub fn readable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['<', '&']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with('<') {
            // A "less than" with no tag after it is part of what was said.
            let tag = rest.find('>').map(|end| &rest[1..end]).filter(|tag| {
                tag.trim_start_matches('/')
                    .starts_with(|first: char| first.is_ascii_alphabetic())
            });
            let Some(tag) = tag else {
                out.push('<');
                rest = &rest[1..];
                continue;
            };
            let name = tag
                .trim_start_matches('/')
                .split(|end: char| !end.is_ascii_alphanumeric())
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if name == "br" || (tag.starts_with('/') && matches!(name.as_str(), "p" | "div")) {
                out.push('\n');
            }
            rest = &rest[tag.len() + 2..];
        } else {
            let known = [
                ("&amp;", "&"),
                ("&lt;", "<"),
                ("&gt;", ">"),
                ("&quot;", "\""),
                ("&#39;", "'"),
                ("&nbsp;", " "),
            ]
            .into_iter()
            .find(|(written, _)| rest.starts_with(written));
            let (written, said) = known.unwrap_or(("&", "&"));
            out.push_str(said);
            rest = &rest[written.len()..];
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_comes_back_word_for_word() {
        let mut reviews = Reviews::default();
        let long = "\"Really\"?<br/>\n漢 ".repeat(2000);
        assert!(reviews.set(3, &long, true));
        assert!(reviews.set(4, "Short.", false));
        assert_eq!(reviews.take_changed(), BTreeSet::from([0]));
        let bytes = reviews.encode(0).expect("under the limit");
        let mut back = Reviews::default();
        back.restore(0, &bytes).expect("the same record");
        assert_eq!(back.get(3), Some(long.trim()));
        assert!(back.is_spoiler(3) && !back.is_spoiler(4));
        assert_eq!(back.records(), 1);
    }

    #[test]
    fn reviews_spread_over_records_and_a_change_writes_only_its_own() {
        let mut reviews = Reviews::default();
        let long = "\"".repeat(MAX_REVIEW);
        for book in 0..3 {
            assert!(reviews.set(book, &long, false));
        }
        assert_eq!(reviews.records(), 3);
        for record in 0..3 {
            assert!(reviews.encode(record).is_ok(), "all quotation marks");
        }
        reviews.take_changed();
        reviews.set(1, "Changed my mind.", false);
        assert!(reviews.take_changed().contains(&1));
        assert!(!reviews.set(9, &"x".repeat(MAX_REVIEW + 1), false));
        reviews.remove(1);
        assert_eq!(reviews.get(1), None);
    }

    #[test]
    fn a_damaged_record_is_left_alone() {
        let mut reviews = Reviews::default();
        for damaged in [
            &b"{"[..],
            br#"{"schema":"reading-log.reviews","version":1,"payload":[[1]]}"#,
        ] {
            assert!(reviews.restore(0, damaged).is_err());
        }
        reviews.close(0);
        assert!(reviews.set(1, "New", false));
        assert_eq!(reviews.take_changed(), BTreeSet::from([1]));
    }

    #[test]
    fn a_review_is_read_without_its_tags() {
        assert_eq!(
            readable("<div>Good &amp; <em>long</em>.<br/>3 < 4 &c</div>"),
            "Good & long.\n3 < 4 &c"
        );
        assert_eq!(readable("a <"), "a <");
    }
}
