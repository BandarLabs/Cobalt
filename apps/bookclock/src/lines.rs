//! The lines, and which of them tells a given minute.
//!
//! `data/lines.tsv` has a line for each passage, in order of the clock: the
//! time on a twelve hour face, which half of the day the book says it is, the
//! book, and the passage with its time between braces. `data/books.tsv` has
//! the books and the letter each is shelved under. Both are written by `tools/build.py` and proved against the
//! books by `tools/check.py`.

use std::ops::Range;

const LINES: &str = include_str!("../data/lines.tsv");
const BOOKS: &str = include_str!("../data/books.tsv");

/// The minutes of a day, and of one turn of the clock.
pub const DAY: u16 = 24 * 60;
pub const FACE: u16 = 12 * 60;

/// Which half of the day a passage is about, as far as its book says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Half {
    Morning,
    Afternoon,
    /// The book does not say, so the passage serves both.
    Either,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Book {
    /// Its number at Project Gutenberg.
    pub number: u32,
    pub title: &'static str,
    pub author: &'static str,
    /// The capital its author's surname starts with.
    pub letter: char,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Line {
    /// Minutes past twelve on the face of a clock.
    pub face: u16,
    pub half: Half,
    /// Where its book is in [`Lines::books`].
    pub book: usize,
    marked: &'static str,
}

impl Line {
    /// The words, and where in them the time is.
    #[must_use]
    pub fn words(&self) -> (String, Range<usize>) {
        let (before, rest) = self.marked.split_once('{').unwrap_or((self.marked, ""));
        let (time, after) = rest.split_once('}').unwrap_or((rest, ""));
        let start = before.len();
        (format!("{before}{time}{after}"), start..start + time.len())
    }

    /// The minute of the day this line is listed under: its own half of the
    /// day when the book says which, and `half` when it does not.
    #[must_use]
    pub fn minute(&self, half: Half) -> u16 {
        match (self.half, half) {
            (Half::Afternoon, _) | (Half::Either, Half::Afternoon) => self.face + FACE,
            _ => self.face,
        }
    }

    fn tells(&self, half: Half) -> bool {
        self.half == Half::Either || self.half == half
    }
}

/// The line for a minute.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Told {
    /// Which line, as a place in [`Lines::all`].
    pub line: usize,
    /// The minute of the day it names. Earlier than the one asked for when
    /// no book names that one.
    pub minute: u16,
    /// How many lines there are to choose from.
    pub of: usize,
}

#[derive(Debug)]
pub struct Lines {
    all: Vec<Line>,
    books: Vec<Book>,
}

impl Default for Lines {
    fn default() -> Self {
        Self::read(LINES, BOOKS)
    }
}

fn read_line(row: &'static str, books: usize) -> Option<Line> {
    let mut fields = row.splitn(4, '\t');
    let face = fields.next()?.parse().ok().filter(|face| *face < FACE)?;
    let half = match fields.next()? {
        "am" => Half::Morning,
        "pm" => Half::Afternoon,
        "either" => Half::Either,
        _ => return None,
    };
    let book = fields.next()?.parse().ok().filter(|book| *book < books)?;
    Some(Line {
        face,
        half,
        book,
        marked: fields.next()?,
    })
}

fn read_book(row: &'static str) -> Option<Book> {
    let mut fields = row.splitn(4, '\t');
    Some(Book {
        number: fields.next()?.parse().ok()?,
        title: fields.next()?,
        author: fields.next()?,
        letter: fields.next()?.chars().next()?,
    })
}

/// The half of the day `minute` is in.
#[must_use]
pub const fn half_of(minute: u16) -> Half {
    if minute % DAY < FACE {
        Half::Morning
    } else {
        Half::Afternoon
    }
}

impl Lines {
    fn read(lines: &'static str, books: &'static str) -> Self {
        let books = books.lines().filter_map(read_book).collect::<Vec<_>>();
        let mut all = lines
            .lines()
            .filter_map(|row| read_line(row, books.len()))
            .collect::<Vec<_>>();
        // They are written in order. Finding one by its minute leans on that,
        // so it is not left to the file.
        all.sort_by_key(|line| line.face);
        Self { all, books }
    }

    #[must_use]
    pub fn all(&self) -> &[Line] {
        &self.all
    }

    #[must_use]
    pub fn books(&self) -> &[Book] {
        &self.books
    }

    #[must_use]
    pub fn book_of(&self, line: &Line) -> Book {
        self.books[line.book]
    }

    /// The lines that name exactly `minute` of the day.
    fn at(&self, minute: u16) -> Vec<usize> {
        let face = minute % FACE;
        let half = half_of(minute);
        let start = self.all.partition_point(|line| line.face < face);
        self.all[start..]
            .iter()
            .take_while(|line| line.face == face)
            .enumerate()
            .filter(|(_, line)| line.tells(half))
            .map(|(offset, _)| start + offset)
            .collect()
    }

    /// The line for `minute` of the day, or for the last minute before it
    /// that some book names.
    ///
    /// `turn` picks among several, so that a minute is not told by the same
    /// book every day.
    #[must_use]
    pub fn tell(&self, minute: u16, turn: usize) -> Option<Told> {
        (0..DAY).find_map(|back| {
            let minute = (minute % DAY + DAY - back) % DAY;
            let lines = self.at(minute);
            (!lines.is_empty()).then(|| Told {
                line: lines[turn % lines.len()],
                minute,
                of: lines.len(),
            })
        })
    }

    /// The lines of one hour of the day, in the order of their minutes.
    #[must_use]
    pub fn hour(&self, hour: u16) -> Vec<usize> {
        (0..60)
            .flat_map(|minute| self.at(hour * 60 + minute))
            .collect()
    }

    /// The letters there are books under, in order.
    #[must_use]
    pub fn letters(&self) -> Vec<char> {
        let mut letters = self
            .books
            .iter()
            .map(|book| book.letter)
            .collect::<Vec<_>>();
        letters.sort_unstable();
        letters.dedup();
        letters
    }

    /// The books under one letter, by author.
    #[must_use]
    pub fn shelf(&self, letter: char) -> Vec<usize> {
        (0..self.books.len())
            .filter(|book| self.books[*book].letter == letter)
            .collect()
    }

    /// The lines from one book.
    #[must_use]
    pub fn lines_of(&self, book: usize) -> Vec<usize> {
        (0..self.all.len())
            .filter(|line| self.all[*line].book == book)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const FEW_BOOKS: &str = "1\tFirst\tA. Writer\tW\n2\tSecond\tB. Author\tA\n";
    const FEW: &str = "\
0\teither\t0\tThe clocks struck {twelve o’clock}.
15\tam\t0\tIt was {a quarter past twelve} in the morning.
15\teither\t1\tIt was {a quarter past twelve}.
700\tpm\t1\tIt was {twenty minutes to twelve} at night.
";

    #[test]
    fn a_minute_is_told_by_a_line_of_its_own_half_of_the_day() {
        let lines = Lines::read(FEW, FEW_BOOKS);
        assert_eq!(lines.tell(15, 0).map(|told| told.of), Some(2));
        let after_noon = lines.tell(FACE + 15, 0).expect("a line");
        assert_eq!((after_noon.of, after_noon.line), (1, 2));
        assert_eq!(after_noon.minute, FACE + 15);
    }

    #[test]
    fn a_minute_no_book_names_is_told_by_the_last_one_before_it() {
        let lines = Lines::read(FEW, FEW_BOOKS);
        let told = lines.tell(FACE + 40, 0).expect("a line");
        assert_eq!(told.minute, FACE + 15);
        // Twenty to twelve belongs to the night, so the morning goes back
        // past it to a quarter past twelve.
        assert_eq!(lines.tell(705, 0).map(|told| told.minute), Some(15));
        assert_eq!(
            lines.tell(FACE + 705, 0).map(|told| told.minute),
            Some(FACE + 700)
        );
    }

    #[test]
    fn the_first_minutes_of_the_day_go_back_past_midnight() {
        let few = "700\tpm\t1\tIt was {twenty minutes to twelve} at night.\n";
        let lines = Lines::read(few, FEW_BOOKS);
        assert_eq!(lines.tell(3, 0).map(|told| told.minute), Some(FACE + 700));
        assert_eq!(Lines::read("", FEW_BOOKS).tell(3, 0), None);
    }

    #[test]
    fn another_day_brings_another_line() {
        let lines = Lines::read(FEW, FEW_BOOKS);
        let days = (0..4)
            .map(|day| lines.tell(15, day).expect("a line").line)
            .collect::<Vec<_>>();
        assert_eq!(days, [1, 2, 1, 2]);
    }

    #[test]
    fn a_damaged_row_is_left_out_and_the_rest_are_read() {
        let damaged = "x\tam\t0\tBad\n15\tnoon\t0\tBad\n15\tam\t9\tBad\n720\tam\t0\tBad\n15\tam\n30\tam\t0\tIt was {half past twelve}.\n";
        assert_eq!(Lines::read(damaged, FEW_BOOKS).all().len(), 1);
    }

    #[test]
    fn books_are_shelved_under_the_letters_there_are_books_for() {
        let lines = Lines::read(FEW, FEW_BOOKS);
        assert_eq!(lines.letters(), ['A', 'W']);
        assert_eq!(lines.shelf('A'), [1]);
        assert!(lines.shelf('B').is_empty());
    }

    #[test]
    fn the_time_is_marked_in_the_words() {
        let lines = Lines::read(FEW, FEW_BOOKS);
        let (words, time) = lines.all()[0].words();
        assert_eq!(words, "The clocks struck twelve o’clock.");
        assert_eq!(&words[time], "twelve o’clock");
    }

    #[test]
    fn every_line_that_comes_with_the_app_is_whole_and_in_order() {
        let lines = Lines::default();
        assert_eq!(lines.all().len(), LINES.lines().count());
        assert_eq!(lines.books().len(), BOOKS.lines().count());
        let mut used = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for (line, row) in lines.all().iter().zip(LINES.lines()) {
            let (words, time) = line.words();
            assert!(!time.is_empty(), "{row}");
            assert!(!words.contains(['{', '}', '\t']), "{row}");
            assert!((20..=340).contains(&words.chars().count()), "{row}");
            assert!(row.starts_with(&format!("{}\t", line.face)), "{row}");
            assert!(seen.insert(words), "twice: {row}");
            used.insert(line.book);
        }
        assert_eq!(used.len(), lines.books().len(), "a book with no line");
        let letters = lines.letters();
        assert!(letters.iter().all(char::is_ascii_uppercase), "{letters:?}");
    }

    #[test]
    fn every_hour_of_the_day_has_lines_of_its_own() {
        let lines = Lines::default();
        for hour in 0..24 {
            assert!(!lines.hour(hour).is_empty(), "nothing at {hour}");
        }
    }
}
