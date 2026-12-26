//! The bundled quotations, and the code each one is put into.
//!
//! `make/generate.py` writes them after checking every line against the text
//! of the book it comes from. A quotation's code is worked out from its name
//! and is not stored, so the bundled file reads as ordinary quotations.

use std::sync::OnceLock;

const TEXT: &str = include_str!("../assets/quotes.txt");

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Quote {
    /// Taken from the words themselves, so it outlives any reordering.
    pub id: String,
    pub author: String,
    pub work: String,
    /// The year it was first printed, or the translator and the year.
    pub date: String,
    pub text: String,
    /// What it is a line from, such as a novel.
    pub kind: String,
    /// The code letter that stands for each letter from A to Z.
    code: [u8; 26],
}

impl Quote {
    /// What can be said of it before it is solved: what it is a line from, and
    /// the year where the year is that of the book and not of a translation.
    pub fn clue(&self) -> String {
        if self.date.bytes().all(|digit| digit.is_ascii_digit()) {
            format!("{}, {}", self.kind, self.date)
        } else {
            format!("{}, translated", self.kind)
        }
    }

    /// The letters of the quotation in order, each as a number from 0 for A.
    pub fn letters(&self) -> impl Iterator<Item = usize> + '_ {
        self.text
            .bytes()
            .filter(u8::is_ascii_alphabetic)
            .map(|letter| usize::from(letter.to_ascii_uppercase() - b'A'))
    }

    /// The code letters in order, as numbers from 0 for A.
    pub fn coded(&self) -> Vec<usize> {
        self.letters().map(|letter| self.code_for(letter)).collect()
    }

    pub fn code_for(&self, letter: usize) -> usize {
        usize::from(self.code[letter])
    }

    /// What a code letter stands for.
    pub fn meaning(&self, code: usize) -> usize {
        self.code
            .iter()
            .position(|coded| usize::from(*coded) == code)
            .unwrap_or(code)
    }

    /// How often each code letter appears, by its number.
    pub fn counts(&self) -> [usize; 26] {
        let mut counts = [0; 26];
        for code in self.coded() {
            counts[code] += 1;
        }
        counts
    }
}

/// The capital a number from 0 to 25 stands for.
pub fn capital(letter: usize) -> char {
    u8::try_from(letter % 26).map_or('?', |letter| char::from(b'A' + letter))
}

/// The same letter as it is written in the name of an action, which is all
/// small letters.
pub fn small(letter: usize) -> char {
    capital(letter).to_ascii_lowercase()
}

/// A shuffled alphabet in which no letter stands for itself, the same one
/// every time for the same seed.
///
/// Half finished puzzles are saved by code letter, so a change here would
/// scramble every one of them.
fn shuffled(seed: u32) -> [u8; 26] {
    let mut state = u64::from(seed) ^ 0x5DEE_CE66_D1CE_4E5B;
    let mut next = |below: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from((state >> 33) % below).unwrap_or(0)
    };
    loop {
        let mut letters: [u8; 26] = std::array::from_fn(|index| u8::try_from(index).unwrap_or(0));
        for last in (1..letters.len()).rev() {
            letters.swap(last, next(last as u64 + 1));
        }
        if letters
            .iter()
            .zip(0_u8..)
            .all(|(code, letter)| *code != letter)
        {
            return letters;
        }
    }
}

fn quote(line: &str) -> Option<Quote> {
    let mut fields = line.split('|').map(str::to_owned);
    let id = fields.next()?;
    let code = shuffled(u32::from_str_radix(&id, 16).ok()?);
    let quote = Quote {
        author: fields.next()?,
        work: fields.next()?,
        date: fields.next()?,
        text: fields.next()?,
        kind: fields.next()?,
        code,
        id,
    };
    (quote.text.is_ascii() && quote.letters().next().is_some()).then_some(quote)
}

/// Reads the bundled text. A line it cannot follow is left out, and the
/// tests insist that there is none.
fn parse(text: &str) -> Vec<Quote> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(quote)
        .collect()
}

/// Every quotation, the easier ones first.
pub fn all() -> &'static [Quote] {
    static QUOTES: OnceLock<Vec<Quote>> = OnceLock::new();
    QUOTES.get_or_init(|| parse(TEXT))
}

/// The parts of the list. The quotations are in order of how much there is to
/// go on, so each part is harder than the one before it.
pub const PARTS: [&str; 3] = ["Easier", "Middling", "Harder"];

/// One part of the list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Part {
    pub index: usize,
    pub start: usize,
    pub end: usize,
}

impl Part {
    /// The part that holds one quotation of `count`.
    pub fn holding(quote: usize, count: usize) -> Self {
        let index = quote * PARTS.len() / count.max(1);
        Self::at(index.min(PARTS.len() - 1), count)
    }

    pub fn at(index: usize, count: usize) -> Self {
        Self {
            index,
            start: (index * count).div_ceil(PARTS.len()),
            end: ((index + 1) * count).div_ceil(PARTS.len()),
        }
    }
}

/// The commonest letters in all the quotations together, commonest first,
/// which is the first thing to hold a count of code letters against.
pub fn commonest(quotes: &[Quote], many: usize) -> Vec<char> {
    let mut counts: Vec<(usize, usize)> = (0..26).map(|letter| (0, letter)).collect();
    for letter in quotes.iter().flat_map(Quote::letters) {
        counts[letter].0 += 1;
    }
    counts.sort_by_key(|(count, letter)| (std::cmp::Reverse(*count), *letter));
    counts
        .into_iter()
        .take(many)
        .map(|(_, letter)| capital(letter))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_bundled_line_is_a_whole_quotation() {
        let lines = TEXT
            .lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .count();
        assert_eq!(all().len(), lines);
        let ids: BTreeSet<_> = all().iter().map(|quote| &quote.id).collect();
        assert_eq!(ids.len(), lines, "two quotations share a name");
        for quote in all() {
            assert!(quote.kind.starts_with(['A', 'P', 'S']), "{}", quote.kind);
            assert!(!quote.author.is_empty() && !quote.work.is_empty() && !quote.date.is_empty());
            let letters = quote.letters().count();
            assert!((36..=100).contains(&letters), "{letters}: {}", quote.text);
            assert!(
                quote
                    .text
                    .chars()
                    .all(|mark| mark.is_ascii_alphabetic() || " '.,;:?!-".contains(mark)),
                "{}",
                quote.text
            );
        }
    }

    #[test]
    fn no_letter_ever_stands_for_itself_and_every_code_can_be_undone() {
        for quote in all() {
            let used: BTreeSet<u8> = quote.code.iter().copied().collect();
            assert_eq!(used.len(), 26);
            for letter in 0..26 {
                assert_ne!(quote.code_for(letter), letter, "{}", quote.id);
                assert_eq!(quote.meaning(quote.code_for(letter)), letter);
            }
        }
    }

    #[test]
    fn a_code_is_the_same_in_every_release_because_saved_letters_depend_on_it() {
        let code: String = shuffled(0x0012_3456)
            .iter()
            .map(|letter| capital(usize::from(*letter)))
            .collect();
        assert_eq!(code, "SPZRUHFKMCTBYAEGJIOXQWDNLV");
    }

    #[test]
    fn a_damaged_line_is_left_out() {
        let text = "# note\nzz|A|B|1800|Not a number\n12|A|B|1800\n0a|A|B|1800|Good words|A novel\n0b|A|B|1800|No kind\n";
        let quotes = parse(text);
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].text, "Good words");
    }

    #[test]
    fn e_is_the_commonest_letter_in_the_quotations() {
        assert_eq!(commonest(all(), 1), ['E']);
        assert_eq!(commonest(all(), 9).len(), 9);
    }

    #[test]
    fn the_parts_of_the_list_hold_every_quotation_once() {
        let count = all().len();
        let parts: Vec<Part> = (0..PARTS.len()).map(|at| Part::at(at, count)).collect();
        assert_eq!((parts[0].start, parts[2].end), (0, count));
        for quote in 0..count {
            let part = Part::holding(quote, count);
            assert!((part.start..part.end).contains(&quote), "{quote}: {part:?}");
        }
        assert_eq!(parts[0].end, parts[1].start);
        assert_eq!(parts[1].end, parts[2].start);
    }

    #[test]
    fn a_clue_never_names_the_work_or_the_author() {
        for quote in all() {
            let clue = quote.clue();
            assert!(!clue.contains(&quote.author) && !clue.contains(&quote.work));
            assert!(clue.chars().count() <= 26, "{clue}");
        }
    }
}
