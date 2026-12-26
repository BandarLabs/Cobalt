//! What is written down between one opening and the next.
//!
//! One small file in lines of plain text. A line this version cannot read is
//! passed over, so a file from another version still gives back the rest. The
//! first version also wrote down which of its three shelves was open.

use crate::stories;
use std::collections::BTreeSet;

/// The key it is kept under.
pub const KEY: &str = "stories-v1";

/// Where a record that could not be read is put by.
pub const UNREAD_KEY: &str = "stories-v1.unread";

const HEADER: &str = "short stories 1";

/// Which stories are on the reader, which have been read, and where the
/// owner was.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Saved {
    /// The story that was open.
    pub open: Option<&'static str>,
    pub kept: BTreeSet<&'static str>,
    pub read: BTreeSet<&'static str>,
}

impl Saved {
    pub fn encode(&self) -> Vec<u8> {
        use std::fmt::Write as _;
        let mut out = format!("{HEADER}\n");
        if let Some(key) = self.open {
            let _ = writeln!(out, "open {key}");
        }
        for key in &self.kept {
            let _ = writeln!(out, "kept {key}");
        }
        for key in &self.read {
            let _ = writeln!(out, "read {key}");
        }
        out.into_bytes()
    }

    /// Reads the file back, or nothing if it is some other file.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(bytes);
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let mut saved = Self::default();
        for line in lines {
            let Some((kind, value)) = line.split_once(' ') else {
                continue;
            };
            // A story a later version took off the list is no use to this one.
            let Some(story) = stories::find(value) else {
                continue;
            };
            match kind {
                "open" => saved.open = Some(story.key),
                "kept" => {
                    saved.kept.insert(story.key);
                }
                "read" => {
                    saved.read.insert(story.key);
                }
                _ => {}
            }
        }
        Some(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::Saved;

    fn saved() -> Saved {
        Saved {
            open: Some("the-bet"),
            kept: ["misery", "the-bet"].into(),
            read: ["misery"].into(),
        }
    }

    #[test]
    fn what_is_saved_comes_back_as_it_was() {
        assert_eq!(Saved::decode(&saved().encode()), Some(saved()));
        let empty = Saved::default();
        assert_eq!(Saved::decode(&empty.encode()), Some(empty));
    }

    #[test]
    fn a_file_written_by_the_first_version_still_opens() {
        let file = b"short stories 1\nshelf 1\nopen the-bet\nkept misery\nkept the-bet\n\
                     read misery\n";
        assert_eq!(Saved::decode(file), Some(saved()));
    }

    #[test]
    fn lines_that_mean_nothing_here_are_passed_over() {
        let file = b"short stories 1\nshelf 9\nopen a-story-of-tomorrow\nnonsense\n\
                     liked misery\nkept misery\n\xff\xfe\n";
        let read = Saved::decode(file).unwrap();
        assert_eq!(read.open, None);
        assert_eq!(read.kept, ["misery"].into());
        assert!(read.read.is_empty());
    }

    #[test]
    fn a_file_that_is_something_else_is_refused() {
        assert_eq!(Saved::decode(b""), None);
        assert_eq!(Saved::decode(b"instalments 1\n"), None);
        assert_eq!(Saved::decode(&[0xff, 0x00]), None);
    }
}
