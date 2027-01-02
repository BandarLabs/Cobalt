//! One work found in a file from Project Gutenberg and cleaned for reading.
//!
//! The files follow no format beyond habit. Lines are cut near seventy
//! columns, a blank line ends a paragraph, and more blank lines mean
//! something larger. A [`Cleaner`] is given the first and last words of a
//! work rather than its headings, because headings are the part of a file
//! that volunteers correct and the author's words are not. It is fed the
//! file a piece at a time as the pieces arrive, so the whole file is never
//! held, and it says when it has all it wants so the rest need not be sent.

use crate::cut::{Map, MapBuilder};
use crate::page::{Kind, LINE};
use crate::typeset::{letters, typeset};
use std::collections::VecDeque;

/// Words that start a heading when a number follows.
const DIVISIONS: [&str; 7] = [
    "chapter", "book", "part", "volume", "canto", "stave", "section",
];

/// Words that are a heading by themselves.
const ALONE: [&str; 8] = [
    "prologue",
    "epilogue",
    "prelude",
    "finale",
    "conclusion",
    "introduction",
    "postscript",
    "envoy",
];

const ORDINALS: [&str; 11] = [
    "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth",
    "last",
];

const NUMBERS: [&str; 10] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
];

/// How a passage starts that is about the book and not part of it.
const ASIDES: [&str; 3] = ["[Illustration", "[Picture", "[Footnote"];

/// How many groups of lines are remembered before the opening words turn up,
/// so the heading above them can be kept too.
const HELD: usize = 6;

/// The longest line taken as a heading, all its lines together.
const LONGEST_HEADING: usize = 240;

/// A cleaned work.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cleaned {
    /// The work, one block to a line. See [`crate::page`].
    pub text: String,
    /// Where a reading of it may stop.
    pub map: Map,
}

/// The work is not in the file, or the file ended before the work did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Missing {
    /// The opening words were never found.
    Opening,
    /// The work began and its last words were never found.
    Closing,
}

/// Lines with nothing blank between them.
#[derive(Clone, Debug, Default)]
struct Group {
    /// How many blank lines came before.
    gap: usize,
    lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    /// Before the opening words.
    Seeking,
    /// Inside the work.
    Reading,
    /// The last words have been kept.
    Done,
    /// The file ended first.
    Ended,
}

/// Finds one work in a file and cleans it as the file arrives.
#[derive(Clone, Debug)]
pub struct Cleaner {
    opening: String,
    closing: String,
    state: State,
    /// The end of the last piece, after its last line break.
    tail: Vec<u8>,
    gap: usize,
    group: Group,
    held: VecDeque<Group>,
    /// How far the book's own prose stands in from the left of the file.
    base: usize,
    /// Whether nothing but headings and verse has come since a heading.
    after_heading: bool,
    /// Whether an aside such as `[Illustration: ...` has not closed yet.
    in_aside: bool,
    after_aside: bool,
    last: Option<Kind>,
    /// The latest letters of the work, no more of them than the closing has.
    latest: String,
    text: String,
    map: MapBuilder,
}

impl Cleaner {
    /// Looks for the work that starts and ends with these words.
    ///
    /// Only letters and figures are compared. A dozen words of each are
    /// plenty. The opening words must be the first of a paragraph. The
    /// closing words must end one, and may start in the paragraph before it,
    /// for a story whose last line is a signature.
    #[must_use]
    pub fn new(opening: &str, closing: &str) -> Self {
        Self {
            opening: letters(opening).collect(),
            closing: letters(closing).collect(),
            state: State::Seeking,
            tail: Vec::new(),
            gap: 0,
            group: Group::default(),
            held: VecDeque::new(),
            base: 0,
            after_heading: true,
            in_aside: false,
            after_aside: false,
            last: None,
            latest: String::new(),
            text: String::new(),
            map: MapBuilder::default(),
        }
    }

    /// Whether the rest of the file has nothing more to give.
    #[must_use]
    pub fn is_done(&self) -> bool {
        matches!(self.state, State::Done | State::Ended)
    }

    /// Takes the next piece of the file.
    pub fn feed(&mut self, piece: &[u8]) {
        let mut rest = piece;
        while !self.is_done() {
            let Some(at) = rest.iter().position(|byte| *byte == b'\n') else {
                self.tail.extend_from_slice(rest);
                return;
            };
            if self.tail.is_empty() {
                self.line(&rest[..at]);
            } else {
                let mut line = std::mem::take(&mut self.tail);
                line.extend_from_slice(&rest[..at]);
                self.line(&line);
            }
            rest = &rest[at + 1..];
        }
    }

    /// The work, now that the whole file has been fed.
    ///
    /// # Errors
    ///
    /// When the opening or the closing words were not in the file. What was
    /// read until then is not offered: a novel that stops at an unmarked
    /// place looks finished to somebody reading it.
    pub fn finish(mut self) -> Result<Cleaned, Missing> {
        if !self.is_done() {
            let tail = std::mem::take(&mut self.tail);
            if !tail.is_empty() {
                self.line(&tail);
            }
        }
        if !self.is_done() {
            self.close_group();
        }
        match self.state {
            State::Done => Ok(Cleaned {
                text: self.text,
                map: self.map.finish(),
            }),
            _ if self.text.is_empty() => Err(Missing::Opening),
            _ => Err(Missing::Closing),
        }
    }

    fn line(&mut self, bytes: &[u8]) {
        let line = String::from_utf8_lossy(bytes);
        let line = line.trim_start_matches('\u{feff}').trim_end();
        if line.starts_with("*** START OF") {
            self.held.clear();
            self.group = Group::default();
            self.gap = 0;
            return;
        }
        if line.starts_with("*** END OF") {
            self.close_group();
            if self.state != State::Done {
                self.state = State::Ended;
            }
            return;
        }
        if line.is_empty() {
            self.close_group();
            self.gap += 1;
        } else {
            if self.group.lines.is_empty() {
                self.group.gap = std::mem::take(&mut self.gap);
            }
            self.group.lines.push(line.to_owned());
        }
    }

    fn close_group(&mut self) {
        if self.group.lines.is_empty() {
            return;
        }
        let group = std::mem::take(&mut self.group);
        if self.state == State::Seeking {
            if !starts_with(&group.lines, &self.opening) {
                if self.held.len() == HELD {
                    self.held.pop_front();
                }
                self.held.push_back(group);
                return;
            }
            self.state = State::Reading;
            // The first line of a paragraph may stand further in than the
            // others, so they are asked first.
            let others = usize::from(group.lines.len() > 1);
            self.base = group.lines[others..]
                .iter()
                .map(|line| indent(line))
                .min()
                .unwrap_or(0);
            for heading in self.headings_above() {
                self.keep(&heading);
            }
            self.after_heading = true;
        }
        let last = self.ends_with_closing(&group.lines);
        self.keep(&group);
        if last {
            self.state = State::Done;
        }
    }

    /// Whether the work, with these lines added, ends with the closing.
    fn ends_with_closing(&mut self, lines: &[String]) -> bool {
        self.latest
            .extend(lines.iter().flat_map(|line| letters(line)));
        if self.closing.is_empty() {
            return false;
        }
        let mut cut = self.latest.len().saturating_sub(self.closing.len());
        while !self.latest.is_char_boundary(cut) {
            cut -= 1;
        }
        self.latest.drain(..cut);
        self.latest.ends_with(&self.closing)
    }

    /// The headings that stand directly above the opening words.
    fn headings_above(&mut self) -> Vec<Group> {
        let held: Vec<Group> = std::mem::take(&mut self.held).into();
        let mut from = held.len();
        while from > 0 {
            let group = &held[from - 1];
            // Two blank lines at least. The last entry of a list of contents
            // looks like a heading too, and has only its neighbours' gap.
            if group.gap < 2 {
                break;
            }
            let above = from >= 2 && is_division(held[from - 2].lines[0].trim());
            let heading = group.lines.len() <= 4 && is_division(group.lines[0].trim())
                || group.lines.len() <= 3 && above && is_shouted(&group.lines);
            if !heading {
                break;
            }
            from -= 1;
        }
        held.into_iter().skip(from).collect()
    }

    /// Works out what a group of lines is and keeps it.
    fn keep(&mut self, group: &Group) {
        let gap = if std::mem::take(&mut self.after_aside) {
            group.gap.min(1)
        } else {
            group.gap
        };
        let mut lines: Vec<(usize, &str)> = group
            .lines
            .iter()
            .map(|line| (indent(line).saturating_sub(self.base), bare(line)))
            .collect();
        let whole = joined(&lines);
        if self.is_aside(&whole) {
            self.after_aside = true;
            return;
        }
        if !whole.chars().any(char::is_alphanumeric) {
            if self.last.is_some_and(|last| last != Kind::Rule) && !self.after_heading {
                self.put(Kind::Rule, "");
            }
            return;
        }
        lines.retain(|(_, line)| {
            line.chars().any(char::is_alphanumeric) && !matches!(*line, "/c" | "c/" | "/c/")
        });
        if lines.is_empty() {
            return;
        }
        let whole = joined(&lines);
        if lines.len() <= 4 && whole.len() <= LONGEST_HEADING && is_division(lines[0].1) {
            self.put(Kind::Division, &typeset(lines[0].1));
            if lines.len() > 1 {
                self.put(Kind::Title, &typeset(&joined(&lines[1..])));
            }
            self.after_heading = true;
            return;
        }
        let texts: Vec<&str> = lines.iter().map(|(_, line)| *line).collect();
        let opens_a_letter =
            whole.starts_with(['"', '\u{201c}']) || whole.ends_with([':', '\u{2014}', '-']);
        if self.after_heading && lines.len() <= 3 && is_shouted(&texts) && !opens_a_letter {
            self.put(Kind::Title, &typeset(&whole));
            return;
        }
        let kind = self.prose_kind(&lines, &texts, &whole, gap);
        if kind.is_prose() {
            self.after_heading = false;
        }
        if kind == Kind::Verse {
            let verse = verse(&lines);
            self.put(kind, &verse);
        } else {
            self.put(kind, &typeset(&whole));
        }
    }

    fn prose_kind(&self, lines: &[(usize, &str)], texts: &[&str], whole: &str, gap: usize) -> Kind {
        let wrapped = is_wrapped(texts);
        if lines.iter().all(|(indent, _)| *indent >= 2) {
            return if wrapped { Kind::Quote } else { Kind::Verse };
        }
        let short = lines.len() >= 2
            && texts[..texts.len() - 1]
                .iter()
                .all(|line| line.chars().count() <= 52);
        if short && !wrapped {
            return Kind::Verse;
        }
        if self.after_heading {
            return Kind::First;
        }
        // Some files put extra blank lines round a letter or a notice too.
        // What follows those is seldom a new scene, and a signature or the
        // end of a broken sentence never is.
        let scene = gap >= 2
            && self.last.is_some_and(Kind::is_prose)
            && whole.chars().count() >= 24
            && !whole
                .starts_with(|first: char| first.is_lowercase() || "\u{2014}-".contains(first))
            && !is_shouted(texts);
        if scene {
            Kind::Scene
        } else {
            Kind::Paragraph
        }
    }

    /// Whether these lines describe a picture the plain file has not got, or
    /// are a note that belonged at the foot of a printed page.
    fn is_aside(&mut self, whole: &str) -> bool {
        let plate = whole.strip_suffix('m').is_some_and(|number| {
            matches!(number.len(), 4 | 5) && number.bytes().all(|byte| byte.is_ascii_digit())
        });
        if plate {
            return true;
        }
        if !self.in_aside && !ASIDES.iter().any(|aside| whole.starts_with(aside)) {
            return false;
        }
        let opened = whole.matches('[').count() + usize::from(self.in_aside);
        self.in_aside = opened > whole.matches(']').count();
        true
    }

    fn put(&mut self, kind: Kind, words: &str) {
        let before = self.text.len();
        self.text.push(kind.mark());
        self.text.push_str(words);
        self.text.push('\n');
        self.map.push(kind, words, self.text.len() - before);
        self.last = Some(kind);
    }
}

/// How many spaces a line starts with.
fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// A line without its indent or the sides of a box drawn round it.
fn bare(line: &str) -> &str {
    line.trim().trim_matches('|').trim()
}

fn joined(lines: &[(usize, &str)]) -> String {
    let mut out = String::new();
    for (_, line) in lines {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
    }
    out
}

/// Lines of verse as one line of kept text, their steps kept as spaces.
fn verse(lines: &[(usize, &str)]) -> String {
    let least = lines.iter().map(|(indent, _)| *indent).min().unwrap_or(0);
    let mut out = String::new();
    for (at, (indent, line)) in lines.iter().enumerate() {
        if at > 0 {
            out.push(LINE);
        }
        // An em for every two columns, and never so many that the words of a
        // centred line are pushed off a narrow panel.
        for _ in 0..((indent - least) / 2).min(6) {
            out.push('\u{2003}');
        }
        out.push_str(&typeset(line));
    }
    out
}

/// Whether the words of these lines begin with the opening.
fn starts_with(lines: &[String], opening: &str) -> bool {
    if opening.is_empty() {
        return false;
    }
    let mut words = lines.iter().flat_map(|line| letters(line));
    opening
        .chars()
        .all(|character| words.next() == Some(character))
}

/// Whether a line is the heading of a book, a part or a chapter.
fn is_division(line: &str) -> bool {
    let mut words = line
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let Some(first) = words.next() else {
        return false;
    };
    let is = |word: &str, list: &[&str]| list.iter().any(|one| word.eq_ignore_ascii_case(one));
    let Some(second) = words.next() else {
        return is_roman(first)
            || is(first, &ALONE)
            || (first.len() <= 2 && first.bytes().all(|byte| byte.is_ascii_digit()));
    };
    if is(first, &DIVISIONS) {
        return is_roman(second)
            || second.bytes().all(|byte| byte.is_ascii_digit())
            || is(second, &NUMBERS);
    }
    if words.next().is_some() {
        return false;
    }
    is(first, &ORDINALS) && is(second, &["period", "narrative", "part", "book"])
        || first.eq_ignore_ascii_case("the") && second.eq_ignore_ascii_case("story")
}

fn is_roman(word: &str) -> bool {
    word.len() <= 8 && word.bytes().all(|byte| b"IVXLC".contains(&byte))
}

/// Whether every letter of these lines is a capital.
fn is_shouted(lines: &[impl AsRef<str>]) -> bool {
    let mut count = 0;
    for character in lines.iter().flat_map(|line| line.as_ref().chars()) {
        if character.is_lowercase() {
            return false;
        }
        count += usize::from(character.is_alphabetic());
    }
    count >= 2
}

/// Whether lines were cut only because they were full.
///
/// Prose breaks a line when the next word will not fit, so the first word of
/// each line would have made the line before it the longest. Verse breaks
/// where it likes.
fn is_wrapped(lines: &[&str]) -> bool {
    if lines.len() < 2 {
        return false;
    }
    let length = |line: &str| line.chars().count();
    let widest = lines.iter().map(|line| length(line)).max().unwrap_or(0);
    // Two short lines say little. They may be a couplet of any width.
    let telling = if lines.len() > 2 { 36 } else { 44 };
    if widest < telling {
        return false;
    }
    lines.windows(2).all(|pair| {
        let word = pair[1].split_whitespace().next().unwrap_or_default();
        length(pair[0]) + 1 + length(word) > widest
    })
}

#[cfg(test)]
mod tests {
    use super::{is_division, Cleaner, Missing};
    use crate::page::{blocks, Kind};

    const FILE: &str = "\u{feff}The Project Gutenberg eBook of A Small Book\r\n\r\n\
        *** START OF THE PROJECT GUTENBERG EBOOK A SMALL BOOK ***\r\n\r\n\
        A SMALL BOOK\r\n\r\nCONTENTS\r\n\r\n CHAPTER I.\r\n CHAPTER II.\r\n\r\n\r\n\r\n\r\n\
        CHAPTER I.\r\nTHE LETTER\r\n\r\n\r\n\
        It was a wet evening in November when the letter came, and there was\r\n\
        nobody in the house but Martha, who could not read it.[1]\r\n\r\n\
        \"Leave it on the shelf,\" said her brother from the yard--he had come\r\n\
        in by the back.\r\n\r\n\
        [Illustration: The shelf]\r\n\r\n\
        \u{20}   Dear Martha, the house is sold and we must be out of it before the\r\n\
        \u{20}   month is gone. Say nothing to the boy.\r\n\r\n\
        \u{20}     O western wind, when wilt thou blow,\r\n\
        \u{20}       The small rain down can rain?\r\n\r\n\
        * * * * *\r\n\r\n\
        They left on a Friday.\r\n\r\n\r\n\r\n\r\n\
        CHAPTER II.\r\n\r\n\r\n\
        _Nobody_ asked after them, and by the spring there was grass in the\r\n\
        yard as high as a man's knee.\r\n\r\n\r\n\r\n\
        NOTES\r\n\r\n [1] She learned later.\r\n\r\n\
        *** END OF THE PROJECT GUTENBERG EBOOK A SMALL BOOK ***\r\nLicence\r\n";

    const OPENING: &str = "It was a wet evening in November";
    const CLOSING: &str = "as high as a man’s knee.";

    fn clean(piece: usize) -> super::Cleaned {
        let mut cleaner = Cleaner::new(OPENING, CLOSING);
        for bytes in FILE.as_bytes().chunks(piece) {
            cleaner.feed(bytes);
        }
        cleaner.finish().unwrap()
    }

    #[test]
    fn a_file_is_cut_down_to_the_book_and_its_blocks_told_apart() {
        let cleaned = clean(usize::MAX);
        let read: Vec<_> = blocks(&cleaned.text)
            .map(|block| (block.kind, block.text))
            .collect();
        assert_eq!(
            read,
            [
                (Kind::Division, "CHAPTER I."),
                (Kind::Title, "THE LETTER"),
                (
                    Kind::First,
                    "It was a wet evening in November when the letter came, and there was \
                     nobody in the house but Martha, who could not read it."
                ),
                (
                    Kind::Paragraph,
                    "“Leave it on the shelf,” said her brother from the yard—he had come in \
                     by the back."
                ),
                (
                    Kind::Quote,
                    "Dear Martha, the house is sold and we must be out of it before the month \
                     is gone. Say nothing to the boy."
                ),
                (
                    Kind::Verse,
                    "O western wind, when wilt thou blow,\t\u{2003}The small rain down can rain?"
                ),
                (Kind::Rule, ""),
                (Kind::Paragraph, "They left on a Friday."),
                (Kind::Division, "CHAPTER II."),
                (
                    Kind::First,
                    "_Nobody_ asked after them, and by the spring there was grass in the yard \
                     as high as a man’s knee."
                ),
            ]
        );
    }

    #[test]
    fn the_size_of_the_pieces_a_file_arrives_in_changes_nothing() {
        let whole = clean(usize::MAX);
        for piece in [1, 7, 64, 500] {
            assert_eq!(clean(piece), whole);
        }
    }

    #[test]
    fn a_cleaner_stops_wanting_the_file_once_it_has_the_last_words() {
        let mut cleaner = Cleaner::new(OPENING, CLOSING);
        let end = FILE.find("NOTES").unwrap();
        cleaner.feed(&FILE.as_bytes()[..end]);
        assert!(cleaner.is_done());
        cleaner.feed(b"anything\n\n");
        assert!(cleaner.finish().is_ok());
    }

    #[test]
    fn a_closing_may_start_in_the_paragraph_before_the_last() {
        // "Jimmy" alone also ends the first paragraph.
        let file =
            "\n\nThe man at the door was Jimmy.\n\nHe left a note there.\n\nJIMMY.\n\nMore.\n";
        let mut cleaner = Cleaner::new("The man at the door", "a note there. Jimmy");
        cleaner.feed(file.as_bytes());
        let work = cleaner.finish().unwrap();
        assert_eq!(blocks(&work.text).count(), 3);
    }

    #[test]
    fn a_file_without_the_opening_words_is_refused() {
        let mut cleaner = Cleaner::new("Call me Ishmael", CLOSING);
        cleaner.feed(FILE.as_bytes());
        assert_eq!(cleaner.finish(), Err(Missing::Opening));
    }

    #[test]
    fn a_file_cut_short_is_refused() {
        let mut cleaner = Cleaner::new(OPENING, CLOSING);
        cleaner.feed(&FILE.as_bytes()[..FILE.find("* * *").unwrap()]);
        assert_eq!(cleaner.finish(), Err(Missing::Closing));
    }

    #[test]
    fn a_file_that_is_not_text_is_refused_without_harm() {
        let mut cleaner = Cleaner::new(OPENING, CLOSING);
        let noise: Vec<u8> = (0..=250_u8).cycle().step_by(31).take(20_000).collect();
        cleaner.feed(&noise);
        assert_eq!(cleaner.finish(), Err(Missing::Opening));
    }

    #[test]
    fn the_map_measures_the_text_it_was_made_with() {
        let cleaned = clean(64);
        assert_eq!(cleaned.map.length() as usize, cleaned.text.len());
        let counted: u32 = blocks(&cleaned.text)
            .map(|block| crate::typeset::words(block.text))
            .sum();
        assert_eq!(cleaned.map.words(), counted);
        for joint in cleaned.map.joints() {
            assert!(cleaned.text.is_char_boundary(joint.at as usize));
            assert!(joint.at == 0 || cleaned.text[..joint.at as usize].ends_with('\n'));
        }
    }

    #[test]
    fn headings_are_known_by_their_shape_and_sentences_are_not_headings() {
        for heading in [
            "CHAPTER XII.",
            "Chapter 5. The Marriage Feast",
            "PART ONE--The Old Buccaneer",
            "BOOK III.",
            "IV",
            "12",
            "PRELUDE.",
            "SECOND NARRATIVE.",
            "THE STORY",
        ] {
            assert!(is_division(heading), "{heading}");
        }
        for sentence in [
            "",
            "Part of the house was shut.",
            "Books were everywhere.",
            "I went.",
            "The story of my life",
            "First narrative of the voyage",
            "1849",
        ] {
            assert!(!is_division(sentence), "{sentence}");
        }
    }
}
