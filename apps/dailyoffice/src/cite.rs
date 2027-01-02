//! Reading the lectionary's citations, and finding what they name.
//!
//! The table prints a citation the way the Prayer Book does: `Isa
//! 42:(1-9)10-17`, where the verses in parentheses may be left out, or `Phil
//! 3:4b-11`, where the reading begins part of the way through a verse. The
//! translation bundled here is divided into whole verses and nothing smaller,
//! so a letter after a number is read and set aside, and the whole verse is
//! given.

use std::fmt::Write;

/// The appointed readings, and only those: a book opened by `#`, a chapter by
/// `=`, and a verse to a line.
static SCRIPTURE: &str = include_str!("data/scripture.txt");
/// The Prayer Book's Psalter: a psalm opened by `=` with its Latin title, and
/// a verse to a line with `|` between its printed lines. A long psalm is
/// divided, and each part is opened by `%` with a name and a title of its own.
static PSALTER: &str = include_str!("data/psalter.txt");

/// The abbreviations the table uses, with the names a reader is given.
const BOOKS: [(&str, &str); 68] = [
    ("Gen", "Genesis"),
    ("Exod", "Exodus"),
    ("Lev", "Leviticus"),
    ("Num", "Numbers"),
    ("Deut", "Deuteronomy"),
    ("Josh", "Joshua"),
    ("Judg", "Judges"),
    ("Ruth", "Ruth"),
    ("1 Sam", "1 Samuel"),
    ("2 Sam", "2 Samuel"),
    ("1 Kgs", "1 Kings"),
    ("2 Kgs", "2 Kings"),
    ("2 Chr", "2 Chronicles"),
    ("Ezra", "Ezra"),
    ("Neh", "Nehemiah"),
    ("Esth", "Esther"),
    ("Job", "Job"),
    ("Prov", "Proverbs"),
    ("Eccl", "Ecclesiastes"),
    ("Isa", "Isaiah"),
    ("Jer", "Jeremiah"),
    ("Lam", "Lamentations"),
    ("Bar", "Baruch"),
    ("Ezek", "Ezekiel"),
    ("Dan", "Daniel"),
    ("Hos", "Hosea"),
    ("Joel", "Joel"),
    ("Amos", "Amos"),
    ("Obad", "Obadiah"),
    ("Jonah", "Jonah"),
    ("Mic", "Micah"),
    ("Nah", "Nahum"),
    ("Hab", "Habakkuk"),
    ("Zeph", "Zephaniah"),
    ("Hag", "Haggai"),
    ("Zech", "Zechariah"),
    ("Mal", "Malachi"),
    ("2 Esd", "2 Esdras"),
    ("Wis", "Wisdom"),
    ("Sir", "Ecclesiasticus"),
    ("1 Macc", "1 Maccabees"),
    ("Matt", "Matthew"),
    ("Mark", "Mark"),
    ("Luke", "Luke"),
    ("John", "John"),
    ("Acts", "Acts"),
    ("Rom", "Romans"),
    ("1 Cor", "1 Corinthians"),
    ("2 Cor", "2 Corinthians"),
    ("Gal", "Galatians"),
    ("Eph", "Ephesians"),
    ("Phil", "Philippians"),
    ("Col", "Colossians"),
    ("1 Thess", "1 Thessalonians"),
    ("2 Thess", "2 Thessalonians"),
    ("1 Tim", "1 Timothy"),
    ("2 Tim", "2 Timothy"),
    ("Titus", "Titus"),
    ("Phlm", "Philemon"),
    ("Heb", "Hebrews"),
    ("Jas", "James"),
    ("1 Pet", "1 Peter"),
    ("2 Pet", "2 Peter"),
    ("1 John", "1 John"),
    ("2 John", "2 John"),
    ("3 John", "3 John"),
    ("Jude", "Jude"),
    ("Rev", "Revelation"),
];

/// Books of one chapter are cited by verse alone.
const ONE_CHAPTER: [&str; 5] = ["Obad", "Phlm", "2 John", "3 John", "Jude"];

/// A run of verses, from one chapter and verse to another.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Run {
    pub from: (u16, u16),
    pub to: (u16, u16),
}

/// A citation, read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Citation {
    pub book: &'static str,
    /// The table's own abbreviation, which the text is filed under.
    code: &'static str,
    pub runs: Vec<Run>,
}

/// Splits a citation's numbers into runs, and says of each whether it stood
/// in parentheses.
fn runs(numbers: &str, mut chapter: Option<u16>) -> Option<Vec<(bool, Run)>> {
    let mut found = Vec::new();
    let mut optional = false;
    let mut rest = numbers;
    while !rest.is_empty() {
        let end = rest.find(['(', ')', ',']).unwrap_or(rest.len());
        let (piece, after) = rest.split_at(end);
        if let Some(only_chapter) = piece.strip_suffix(':') {
            // `42:(1-9)10-17`: the chapter stands before the parenthesis.
            chapter = Some(only_chapter.parse().ok()?);
        } else if !piece.is_empty() {
            let (from, to) = piece.split_once('-').unwrap_or((piece, piece));
            let from = place(from, chapter)?;
            let to = place(to, Some(from.0))?;
            if to < from {
                return None;
            }
            chapter = Some(to.0);
            found.push((optional, Run { from, to }));
        }
        rest = match after.chars().next() {
            Some(mark) => {
                match mark {
                    '(' => optional = true,
                    ')' => optional = false,
                    _ => {}
                }
                &after[1..]
            }
            None => "",
        };
    }
    (!found.is_empty()).then_some(found)
}

/// `15:7`, or `7b` in the chapter already named.
fn place(text: &str, chapter: Option<u16>) -> Option<(u16, u16)> {
    let (chapter, verse) = match text.split_once(':') {
        Some((chapter, verse)) => (chapter.parse().ok()?, verse),
        None => (chapter?, text),
    };
    let verse = verse.trim_end_matches(['a', 'b', 'c']).parse().ok()?;
    Some((chapter, verse))
}

/// Keeps the runs that are wanted, and joins those that follow straight on.
fn joined(found: Vec<(bool, Run)>, optional: bool) -> Vec<Run> {
    let mut kept: Vec<Run> = Vec::with_capacity(found.len());
    for (_, run) in found.into_iter().filter(|(extra, _)| optional || !extra) {
        match kept.last_mut() {
            Some(last) if last.to.0 == run.from.0 && last.to.1 + 1 == run.from.1 => {
                last.to = run.to;
            }
            _ => kept.push(run),
        }
    }
    kept
}

/// Writes runs the way a citation is printed: `2:10–13; 3:1, 7–9`.
fn printed(runs: &[Run], one_chapter: bool) -> String {
    let mut text = String::new();
    let mut chapter = None;
    for run in runs {
        let (from, to) = (run.from, run.to);
        if chapter.is_some() {
            text.push_str(if chapter == Some(from.0) { ", " } else { "; " });
        }
        if chapter != Some(from.0) && !one_chapter {
            let _ = write!(text, "{}:", from.0);
        }
        let _ = write!(text, "{}", from.1);
        if to != from {
            text.push('\u{2013}');
            if to.0 != from.0 {
                let _ = write!(text, "{}:", to.0);
            }
            let _ = write!(text, "{}", to.1);
        }
        chapter = Some(to.0);
    }
    text
}

impl Citation {
    /// Reads one, with or without the verses the table marks as optional.
    pub fn read(text: &str, optional: bool) -> Option<Self> {
        let (code, numbers) = text.rsplit_once(' ')?;
        let (code, book) = BOOKS.iter().find(|(known, _)| *known == code).copied()?;
        let one = ONE_CHAPTER.contains(&code).then_some(1);
        let runs = joined(runs(numbers, one)?, optional);
        (!runs.is_empty()).then_some(Self { book, code, runs })
    }

    /// "1 Corinthians 15:1–11".
    pub fn in_full(&self) -> String {
        format!(
            "{} {}",
            self.book,
            printed(&self.runs, ONE_CHAPTER.contains(&self.code))
        )
    }

    /// The verses, a list for each run so that the page can show where the
    /// reading passes over something.
    ///
    /// A few verses that older translations number have no words in this one,
    /// because the manuscripts it follows do not have them. They are simply
    /// not here.
    pub fn verses(&self) -> Vec<Vec<Verse>> {
        let Some(book) = section(SCRIPTURE, '#', self.code) else {
            return Vec::new();
        };
        self.runs
            .iter()
            .map(|run| {
                (run.from.0..=run.to.0)
                    .filter_map(|chapter| {
                        let body = section(book, '=', &chapter.to_string())?;
                        Some(body.lines().filter_map(move |line| {
                            let (number, words) = line.split_once(' ')?;
                            let at = (chapter, number.parse().ok()?);
                            (run.from <= at && at <= run.to).then_some(Verse {
                                number: at.1,
                                words,
                            })
                        }))
                    })
                    .flatten()
                    .collect()
            })
            .collect()
    }
}

/// One verse of a reading. Its words may carry the marks of the page: a
/// pilcrow where a paragraph begins, and a bar where a line of verse does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Verse {
    pub number: u16,
    pub words: &'static str,
}

/// The lines under one heading, up to the next heading of the same kind.
fn section(text: &'static str, mark: char, name: &str) -> Option<&'static str> {
    let heading = format!("{mark}{name}\n");
    let start = if text.starts_with(&heading) {
        0
    } else {
        text.find(&format!("\n{heading}"))? + 1
    };
    let body = &text[start + heading.len()..];
    let end = body.find(&format!("\n{mark}")).unwrap_or(body.len());
    Some(&body[..end])
}

/// A psalm, or the part of one, that a day appoints.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Psalm {
    pub number: u16,
    /// The verses wanted, or none for the whole psalm.
    runs: Vec<Run>,
}

impl Psalm {
    pub const fn whole(number: u16) -> Self {
        Self {
            number,
            runs: Vec::new(),
        }
    }

    /// Reads one entry of the table: `119:1-24`, `21:1-7(8-14)` or `95`.
    fn read(text: &str, optional: bool) -> Option<Self> {
        let Some((number, verses)) = text.split_once(':') else {
            return Some(Self::whole(text.parse().ok()?));
        };
        let number = number.parse().ok()?;
        let runs = joined(runs(verses, Some(number))?, optional);
        Some(Self { number, runs })
    }

    /// "119:1–24", or only the number when the whole psalm is said.
    pub fn in_full(&self) -> String {
        if self.runs.is_empty() {
            self.number.to_string()
        } else {
            format!("{}:{}", self.number, printed(&self.runs, true))
        }
    }

    pub fn latin(&self) -> &'static str {
        self.entry()
            .and_then(|entry| entry.lines().next())
            .unwrap_or_default()
    }

    /// The parts of a long psalm that begin among the verses wanted: the verse
    /// each begins at, its name and its Latin title.
    ///
    /// The Psalter gives such a psalm no title as a whole, only its parts.
    pub fn parts(&self) -> Vec<(u16, &'static str, &'static str)> {
        let Some(entry) = self.entry() else {
            return Vec::new();
        };
        let mut found = Vec::new();
        let mut lines = entry.lines().skip(1).peekable();
        while let Some(line) = lines.next() {
            let Some((name, latin)) = line
                .strip_prefix('%')
                .and_then(|heading| heading.split_once('\t'))
            else {
                continue;
            };
            let first = lines
                .peek()
                .and_then(|next| next.split_once('\t')?.0.parse().ok());
            if let Some(first) = first.filter(|first| self.wants(*first)) {
                found.push((first, name, latin));
            }
        }
        found
    }

    fn wants(&self, verse: u16) -> bool {
        self.runs.is_empty()
            || self
                .runs
                .iter()
                .any(|run| (run.from.1..=run.to.1).contains(&verse))
    }

    /// The verses, each with the lines the Psalter prints it on.
    pub fn verses(&self) -> Vec<(u16, &'static str)> {
        let Some(entry) = self.entry() else {
            return Vec::new();
        };
        entry
            .lines()
            .skip(1)
            .filter_map(|line| {
                let (number, words) = line.split_once('\t')?;
                Some((number.parse::<u16>().ok()?, words))
            })
            .filter(|(verse, _)| self.wants(*verse))
            .collect()
    }

    /// The psalm's Latin title and its verses.
    fn entry(&self) -> Option<&'static str> {
        let heading = format!("={}\t", self.number);
        let start = if PSALTER.starts_with(&heading) {
            0
        } else {
            PSALTER.find(&format!("\n{heading}"))? + 1
        };
        let body = &PSALTER[start + heading.len()..];
        let end = body.find("\n=").unwrap_or(body.len());
        Some(&body[..end])
    }
}

/// The psalms of one office, from its column in the table.
///
/// A psalm in brackets may be left out. Where the table prints a bracketed
/// psalm with another after `|`, the second is what is said in its place, so
/// an office is never left without a psalm. Between two that are both plain,
/// the first is taken.
pub fn psalms(column: &str, optional: bool) -> Vec<Psalm> {
    let mut choice = column;
    if let Some((first, second)) = column.split_once('|') {
        choice = if first.starts_with('[') && !optional {
            second
        } else {
            first
        };
    }
    let mut found = Vec::new();
    let mut bracketed = false;
    for piece in choice.split(',') {
        let opened = piece.starts_with('[');
        bracketed |= opened;
        if optional || !bracketed {
            found.extend(Psalm::read(
                piece.trim_start_matches('[').trim_end_matches(']'),
                optional,
            ));
        }
        if piece.ends_with(']') {
            bracketed = false;
        }
    }
    found
}
