//! Making a list out of a novel the owner sends.
//!
//! The novel is read here, on the reader, a little between one answer and the
//! next, so that the app goes on answering taps. The text is let go when the
//! list is made: what is kept is names, chapters, counts and a few sentences.

use crate::cast::{clean, read, Cast, MAX_NAME};
use crate::extract::{paragraphs, Paragraph, Reading};
use kobo_doc::{Block, Document};

/// The longest file taken, which the manifest promises the computer.
pub const MAX_FILE: usize = 8 * 1024 * 1024;
/// How much is read before the app looks up. About a fifth of a second on
/// the slowest reader.
const STEPS: usize = 2;

const NO_PEOPLE: &str = "Too few people are named in it to make a list of.";
const NOT_TEXT: &str = "It is not a book this app can read. Send an EPUB or a plain text file \
                        with no copy protection.";

/// A novel being read.
#[derive(Debug, Default)]
pub struct Work {
    title: String,
    author: String,
    reading: Reading,
    done: u8,
}

/// The words of a book as paragraphs, without what Project Gutenberg puts
/// before and after them.
fn words_of(document: &Document) -> Vec<Paragraph> {
    let mark = |text: &str| text.trim_start().starts_with("***");
    let text_of = |block: &Block| -> Option<(String, bool)> {
        match block {
            Block::Heading { text, .. } => Some((text.clone(), true)),
            Block::Paragraph(text) | Block::Quote(text) | Block::Preformatted(text) => {
                Some((text.clone(), false))
            }
            _ => None,
        }
    };
    let whole: Vec<(String, bool)> = document.blocks.iter().filter_map(text_of).collect();
    let marked = |words: &str| {
        whole
            .iter()
            .position(|(text, _)| mark(text) && text.to_uppercase().contains(words))
    };
    let from = marked("START OF").map_or(0, |at| at + 1);
    let to = marked("END OF").unwrap_or(whole.len()).max(from);
    whole[from..to]
        .iter()
        .filter(|(text, _)| !text.trim().is_empty())
        .map(|(text, heading)| Paragraph {
            text: if *heading {
                chapter_in(text)
            } else {
                text.trim().to_owned()
            },
            heading: *heading,
        })
        .collect()
}

/// A heading without the caption of the picture set into it: "He rode a black
/// horse. CHAPTER III." is chapter 3. A few editions leave no room between the
/// word and its number.
fn chapter_in(heading: &str) -> String {
    const WORD: &str = "CHAPTER";
    let heading = heading.trim();
    let Some(at) = heading.rfind(WORD) else {
        return heading.to_owned();
    };
    let number = heading[at + WORD.len()..].trim();
    let is_number = !number.is_empty()
        && number
            .trim_end_matches('.')
            .chars()
            .all(|letter| letter.is_ascii_digit() || "IVXLC".contains(letter));
    if is_number {
        format!("{WORD} {number}")
    } else {
        heading.to_owned()
    }
}

/// What a plain text says of itself on its first lines.
fn said(text: &str, what: &str) -> Option<String> {
    text.lines()
        .take(60)
        .find_map(|line| line.strip_prefix(what)?.strip_prefix(':'))
        .map(|value| clean(value, MAX_NAME))
        .filter(|value| !value.is_empty())
}

impl Work {
    /// Opens a file. `name` is what the owner's computer called it.
    ///
    /// # Errors
    ///
    /// Says what is the matter with a file that is not a book.
    pub fn open(name: &str, kind: &str, bytes: &[u8]) -> Result<Self, String> {
        let plain = std::str::from_utf8(bytes).ok().filter(|_| kind == "txt");
        let (title, author, words) = if let Some(text) = plain {
            (said(text, "Title"), said(text, "Author"), paragraphs(text))
        } else {
            let document =
                kobo_doc::read(&format!("novel.{kind}"), bytes).map_err(|_| NOT_TEXT.to_owned())?;
            let words = words_of(&document);
            (document.title, document.author, words)
        };
        if words.is_empty() {
            return Err(NOT_TEXT.to_owned());
        }
        let title = title.map_or_else(String::new, |title| clean(&title, MAX_NAME));
        Ok(Self {
            title: if title.is_empty() {
                clean(name, MAX_NAME)
            } else {
                title
            },
            author: clean(&author.unwrap_or_default(), MAX_NAME),
            reading: Reading::new(words),
            done: 0,
        })
    }

    /// How much is read, in a hundred.
    pub const fn done(&self) -> u8 {
        self.done
    }

    /// Reads a little more. Returns the list once there is one.
    pub fn read_on(&mut self) -> Option<Result<Cast, String>> {
        for _ in 0..STEPS {
            match self.reading.step() {
                Some(done) => self.done = done,
                None => return Some(self.list()),
            }
        }
        None
    }

    fn list(&mut self) -> Result<Cast, String> {
        let novel = std::mem::take(&mut self.reading).take();
        if !novel.has_people() {
            return Err(NO_PEOPLE.to_owned());
        }
        read(&novel.list(&self.title, &self.author)).map_err(|fault| fault.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_of(mut work: Work) -> Result<Cast, String> {
        loop {
            if let Some(list) = work.read_on() {
                return list;
            }
        }
    }

    /// A short novel with a chapter to each of these names.
    fn novel(names: &[&str]) -> String {
        let mut text = String::from("Title: The Lodgers\nAuthor: A. Writer\n\n*** START OF THE PROJECT GUTENBERG EBOOK THE LODGERS ***\n\n");
        for (number, name) in names.iter().enumerate() {
            text.push_str(&format!("CHAPTER {}\n\n", number + 1));
            for _ in 0..6 {
                text.push_str(&format!(
                    "Mr. {name} was a tall man with a grey beard who kept the shop at the corner. \
                     \u{201c}Good morning,\u{201d} said Mr. {name}, and he took off his hat to the \
                     street. Nobody answered him, and Mr. {name} went in again.\n\n"
                ));
            }
        }
        text.push_str(
            "*** END OF THE PROJECT GUTENBERG EBOOK THE LODGERS ***\n\nMr. Licence of the terms.\n",
        );
        text
    }

    #[test]
    fn a_novel_in_plain_text_becomes_a_list_by_chapter() {
        let text = novel(&["Harker", "Pettigrew", "Osgood", "Lamb"]);
        let work = Work::open("sent", "txt", text.as_bytes()).expect("a book");
        let list = all_of(work).expect("a list");
        assert_eq!((&*list.title, &*list.author), ("The Lodgers", "A. Writer"));
        assert_eq!(list.last_chapter(), 4);
        let met = |read: u16| -> Vec<&str> {
            let known = list.people.iter().filter_map(|person| person.known(read));
            known.map(|known| known.name).collect()
        };
        assert!(met(0).is_empty());
        assert_eq!(met(1), ["Mr. Harker"]);
        assert_eq!(met(3), ["Mr. Harker", "Mr. Pettigrew", "Mr. Osgood"]);
        let harker = list.people[0].known(1).expect("met");
        assert!(harker
            .told()
            .expect("words")
            .contains("tall man with a grey beard"));
        assert_eq!(harker.seen, [18]);
    }

    #[test]
    fn a_whole_novel_sent_as_an_epub_gives_its_people_in_order() {
        let bytes = include_bytes!("../fixtures/alice.epub");
        let work = Work::open("alice", "epub", bytes).expect("a book");
        let list = all_of(work).expect("a list");
        assert_eq!(list.title, "Alice's Adventures in Wonderland");
        assert_eq!(list.author, "Lewis Carroll");
        assert_eq!(list.last_chapter(), 12);
        let met = |read: u16| -> Vec<&str> {
            let known = list.people.iter().filter_map(|person| person.known(read));
            known.map(|known| known.name).collect()
        };
        assert!(met(1).contains(&"Alice"));
        assert!(!met(5).contains(&"Hatter"));
        assert!(met(6).contains(&"Hatter"));
    }

    #[test]
    fn a_caption_in_a_heading_does_not_hide_the_chapter() {
        for (heading, chapter) in [
            ("He rode a black horse. CHAPTER III.", "CHAPTER III."),
            (
                "\u{201c}On the Stairs.\u{201d} CHAPTERXXVII.",
                "CHAPTER XXVII.",
            ),
            ("CHAPTER 4", "CHAPTER 4"),
            ("CHAPTER V. The Letter", "CHAPTER V. The Letter"),
            ("Preface", "Preface"),
        ] {
            assert_eq!(chapter_in(heading), chapter);
        }
    }

    #[test]
    fn a_book_with_no_chapters_is_counted_in_tenths_and_one_with_nobody_in_it_is_refused() {
        let whole = "Mr. Harker was a tall man. He spoke to Mr. Pettigrew, and Mr. Osgood \
                     answered.\n\n"
            .repeat(400);
        let work = Work::open("sent", "txt", whole.as_bytes()).expect("a book");
        let list = all_of(work).expect("a list");
        assert!(list.tenths);
        assert_eq!(list.place(3), "30%");
        let empty = novel(&["Harker", "Pettigrew", "Osgood"]).replace("Mr. ", "the ");
        let empty = empty
            .replace("Harker", "wind")
            .replace("Pettigrew", "rain")
            .replace("Osgood", "sea");
        let work = Work::open("sent", "txt", empty.as_bytes()).expect("a book");
        assert_eq!(all_of(work), Err(NO_PEOPLE.to_owned()));
    }

    #[test]
    fn a_file_that_is_not_a_book_says_what_to_send() {
        for (kind, bytes) in [("epub", &b"PK\x03\x04 cut short"[..]), ("txt", b"")] {
            assert_eq!(
                Work::open("sent", kind, bytes).err().as_deref(),
                Some(NOT_TEXT)
            );
        }
    }
}
