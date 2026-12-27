//! What is kept between openings: where the reader stopped, and which
//! propositions they have worked through.
//!
//! A few lines of plain text. A line this version does not know is passed
//! over, so a later version can add to the record and an earlier one can still
//! read it, and anything damaged costs only itself.

use crate::text::Number;
use std::collections::BTreeSet;
use std::fmt::Write as _;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Saved {
    /// The proposition and the step of it that was on the screen.
    pub at: Option<(Number, usize)>,
    /// The first proposition on the page of the list, when that was showing.
    pub list: Option<Number>,
    pub read: BTreeSet<Number>,
}

impl Saved {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::from("euclid 1\n");
        if let Some((number, step)) = self.at {
            let _ = writeln!(out, "at {} {step}", number.key());
        }
        if let Some(number) = self.list {
            let _ = writeln!(out, "list {}", number.key());
        }
        if !self.read.is_empty() {
            out.push_str("read");
            for number in &self.read {
                let _ = write!(out, " {}", number.key());
            }
            out.push('\n');
        }
        out.into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let mut saved = Self::default();
        for line in text.lines() {
            let mut words = line.split_ascii_whitespace();
            match words.next() {
                Some("at") => {
                    let number = words.next().and_then(Number::parse);
                    let step = words.next().and_then(|step| step.parse().ok());
                    saved.at = number.map(|number| (number, step.unwrap_or(0)));
                }
                Some("list") => saved.list = words.next().and_then(Number::parse),
                Some("read") => saved.read.extend(words.filter_map(Number::parse)),
                _ => {}
            }
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(book: u16, at: u16) -> Number {
        Number { book, at }
    }

    #[test]
    fn what_is_saved_is_what_is_read_back() {
        let saved = Saved {
            at: Some((number(1, 47), 6)),
            list: Some(number(2, 9)),
            read: [number(1, 1), number(3, 20)].into(),
        };
        assert_eq!(Saved::decode(&saved.encode()), saved);
        assert_eq!(Saved::decode(&Saved::default().encode()), Saved::default());
    }

    #[test]
    fn a_record_with_less_or_more_in_it_than_this_version_writes_is_still_read() {
        let older = Saved::decode(b"at 2.11\n");
        assert_eq!(older.at, Some((number(2, 11), 0)));
        let later = Saved::decode(b"euclid 2\nnotes 1.1 hello\nread 1.1\n");
        assert_eq!(later.read, [number(1, 1)].into());
    }

    #[test]
    fn a_damaged_record_loses_only_the_damaged_part() {
        let saved = Saved::decode(b"\xff\xfe\nat x.y 3\nread 1.1 1. .2 nine 1.5\n");
        assert_eq!(saved.at, None);
        assert_eq!(saved.read, [number(1, 1), number(1, 5)].into());
    }
}
