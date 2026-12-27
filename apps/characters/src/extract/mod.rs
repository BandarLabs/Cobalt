//! Finds the people in a novel by reading it.
//!
//! Nothing here writes a word of its own. A person is a name the book uses, a
//! chapter it is first used in, how often it comes in each chapter after
//! that, and a sentence of the book itself. So a list made this way can be
//! wrong about who somebody is, but it cannot tell a reader anything that was
//! not already on a page they have turned.
//!
//! The work is cut into steps, because the reader this runs on is slow and an
//! app that is busy does not answer a tap. The same code read the novels the
//! app comes with.

pub mod chapters;
mod people;
mod quote;
mod scan;
mod words;

pub use chapters::{paragraphs, Paragraph, Part};
use people::Joiner;
use scan::Scan;
use std::fmt::Write as _;

/// Somebody in the book.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Found {
    /// Every name, the best one first, with the chapter it is first in.
    pub names: Vec<(u16, String)>,
    /// The book's own words, with the chapter they are from.
    pub quotes: Vec<(u16, String)>,
    /// How often they are named in each chapter, from the first.
    pub seen: Vec<u16>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Novel {
    pub parts: Vec<Part>,
    pub people: Vec<Found>,
    /// Chapter headings that were expected and not found.
    pub gaps: usize,
    pub words: usize,
    /// The longest chapter, in words, about.
    pub longest: usize,
    /// The book has no chapters to count by, and is counted in tenths.
    pub tenths: bool,
}

/// Fewer people than this are no list.
const FEWEST_PEOPLE: usize = 3;

#[derive(Debug, Default)]
enum Stage {
    #[default]
    Cutting,
    /// The span being read, and the paragraph in it.
    Reading(usize, usize),
    Joining,
    Done,
}

/// A book being read.
#[derive(Debug, Default)]
pub struct Reading {
    paragraphs: Vec<Paragraph>,
    chapters: chapters::Chapters,
    scan: Scan,
    stage: Stage,
    novel: Novel,
}

/// About how much of the book one step reads.
const STEP: usize = 24 * 1024;
/// The most people a list made here has.
pub const MOST_PEOPLE: usize = 90;

impl Reading {
    pub fn new(paragraphs: Vec<Paragraph>) -> Self {
        Self {
            paragraphs,
            ..Self::default()
        }
    }

    /// Does a little of the work. Returns how much is done, in a hundred, or
    /// nothing when it is finished.
    pub fn step(&mut self) -> Option<u8> {
        match self.stage {
            Stage::Cutting => {
                self.chapters = chapters::chapters(&self.paragraphs);
                self.stage = Stage::Reading(0, 0);
                Some(3)
            }
            Stage::Reading(span, offset) => {
                let Some(&(from, to, chapter)) = self.chapters.spans.get(span) else {
                    self.stage = Stage::Joining;
                    return Some(90);
                };
                let mut at = from + offset;
                let mut read = 0;
                while at < to && read < STEP {
                    let text = &self.paragraphs[at].text;
                    // The heading itself is all in capitals or is a title,
                    // and a title names people the chapter has yet to.
                    let is_title = !self.chapters.tenths && at == from
                        || !self.chapters.tenths
                            && at == from + 1
                            && text.len() < 90
                            && !text.ends_with(['.', '!', '?', '\u{201d}', '"']);
                    if !is_title && !self.paragraphs[at].heading {
                        self.scan
                            .read(u32::try_from(at).unwrap_or(0), chapter, text);
                    }
                    read += text.len();
                    at += 1;
                }
                self.stage = if at < to {
                    Stage::Reading(span, at - from)
                } else {
                    Stage::Reading(span + 1, 0)
                };
                let done = span * 85 / self.chapters.spans.len().max(1);
                Some(5 + u8::try_from(done).unwrap_or(85))
            }
            Stage::Joining => {
                self.finish();
                self.stage = Stage::Done;
                None
            }
            Stage::Done => None,
        }
    }

    /// What was found, once [`Self::step`] has returned nothing.
    pub fn take(self) -> Novel {
        self.novel
    }

    /// How long the longest chapter is, in words of six letters.
    fn longest(&self) -> usize {
        self.chapters
            .spans
            .iter()
            .map(|(from, to, _)| {
                self.paragraphs[*from..*to]
                    .iter()
                    .map(|paragraph| paragraph.text.len())
                    .sum::<usize>()
                    / 6
            })
            .max()
            .unwrap_or(0)
    }

    fn finish(&mut self) {
        let last = self
            .chapters
            .parts
            .iter()
            .map(|part| usize::from(part.chapters))
            .sum::<usize>();
        let mut joiner = Joiner::new(&self.scan);
        joiner.join();
        // Somebody named four times in a long novel is not somebody a reader
        // loses track of, or is not somebody at all.
        let fewest = (self.scan.length / 40_000 + 3).clamp(4, 9);
        let mut kept: Vec<_> = joiner
            .people
            .iter()
            .filter(|person| joiner.is_person(person, fewest))
            .collect();
        kept.sort_by_key(|person| std::cmp::Reverse(person.count));
        kept.truncate(MOST_PEOPLE);
        let mut people: Vec<Found> = kept
            .into_iter()
            .filter_map(|person| {
                quote::describe(&self.scan, &self.paragraphs, &joiner.forms, person, last)
            })
            .filter_map(|mut person| {
                person.names.retain(|(_, name)| is_one_name(name));
                (!person.names.is_empty()).then_some(person)
            })
            .collect();
        people.sort_by_key(|person| person.names.iter().map(|(chapter, _)| *chapter).min());
        self.novel = Novel {
            parts: std::mem::take(&mut self.chapters.parts),
            people,
            gaps: self.chapters.gaps,
            words: self.scan.length,
            longest: self.longest(),
            tenths: self.chapters.tenths,
        };
    }
}

/// "Wilding--Mr. Anthony Wilding" is somebody corrected in the middle of a
/// name, the Misses Mould are two people, and Dean Street is a street.
fn is_one_name(name: &str) -> bool {
    let is_place = ["H\u{f4}tel ", "Ch\u{e2}teau "]
        .iter()
        .any(|start| name.starts_with(start))
        || !name.starts_with('M')
            && [" Street", " Castle", " College"]
                .iter()
                .any(|end| name.ends_with(end))
        || name == "Mother Church";
    !is_place
        && !name.starts_with("Misses ")
        && !name.contains("--")
        && !name.contains(['\u{2014}', '\u{201c}', '\u{201d}', '"', '?', '!'])
}

impl Novel {
    /// Whether anybody to speak of was found.
    pub fn has_people(&self) -> bool {
        self.people.len() >= FEWEST_PEOPLE
    }

    /// The list as `cast.rs` reads it, under this title.
    pub fn list(&self, title: &str, author: &str) -> String {
        let mut out = format!("title: {title}\nauthor: {author}\n");
        if self.tenths {
            out.push_str("tenths: yes\n");
        }
        for part in self.parts.iter().filter(|_| !self.tenths) {
            let _ = writeln!(out, "part: {} = {}", part.label, part.chapters);
        }
        for person in &self.people {
            out.push('\n');
            for (index, (chapter, name)) in person.names.iter().enumerate() {
                let mark = if index == 0 { "" } else { "= " };
                let _ = writeln!(out, "{chapter} {mark}{name}");
            }
            for (chapter, quote) in &person.quotes {
                let _ = writeln!(out, "{chapter} \" {quote}");
            }
            out.push_str("0 +");
            for count in &person.seen {
                let _ = write!(out, " {count}");
            }
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::is_one_name;

    #[test]
    fn what_names_two_people_or_a_street_is_not_a_name() {
        for name in [
            "Anthony Wilding",
            "Mr. O'Riley",
            "Mr. Castle",
            "Saint-Aignan",
        ] {
            assert!(is_one_name(name), "{name}");
        }
        for name in [
            "Misses Mould",
            "Wilding--Mr. Anthony Wilding",
            "Jasper?",
            "Dean Street",
        ] {
            assert!(!is_one_name(name), "{name}");
        }
    }
}
