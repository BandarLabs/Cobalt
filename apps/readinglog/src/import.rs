//! Reading lists exported from Goodreads and `StoryGraph`.
//!
//! Both services give an owner their books as a CSV file. The columns are
//! found by name, because Goodreads has added and dropped some over the years
//! and an owner may have deleted others.

use crate::csv::Csv;
use crate::day::Day;
use crate::log::{Book, Log, Reading, Shelf};
use std::collections::HashMap;

/// The heading a Goodreads export has now, for the tests and the README.
#[cfg(test)]
pub const GOODREADS_HEADING: &str = "Book Id,Title,Author,Author l-f,Additional Authors,ISBN,ISBN13,My Rating,Average Rating,Publisher,Binding,Number of Pages,Year Published,Original Publication Year,Date Read,Date Added,Bookshelves,Bookshelves with positions,Exclusive Shelf,My Review,Spoiler,Private Notes,Read Count,Owned Copies";
#[cfg(test)]
pub const STORYGRAPH_HEADING: &str = "Title,Authors,Contributors,ISBN/UID,Format,Read Status,Date Added,Last Date Read,Dates Read,Read Count,Moods,Pace,Character- or Plot-Driven?,Strong Character Development?,Loveable Characters?,Diverse Characters?,Flawed Characters?,Star Rating,Review,Content Warnings,Content Warning Description,Tags,Owned?";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Goodreads,
    StoryGraph,
}

#[derive(Clone, Debug)]
struct Columns {
    source: Source,
    by_name: HashMap<String, usize>,
}

impl Columns {
    fn read(heading: &[String]) -> Option<Self> {
        let by_name: HashMap<String, usize> = heading
            .iter()
            .enumerate()
            .map(|(index, name)| (name.trim().to_lowercase(), index))
            .collect();
        let has = |names: &[&str]| names.iter().all(|name| by_name.contains_key(*name));
        let source = if has(&["title", "authors", "read status"]) {
            Source::StoryGraph
        } else if has(&["title", "author", "exclusive shelf"]) {
            Source::Goodreads
        } else {
            return None;
        };
        Some(Self { source, by_name })
    }

    fn get<'a>(&self, row: &'a [String], name: &str) -> &'a str {
        self.by_name
            .get(name)
            .and_then(|index| row.get(*index))
            .map_or("", |field| field.trim())
    }
}

/// One line of an export.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    pub book: Book,
    /// Whether it was read on paper, as far as the export says. A line with
    /// no format is taken for a paper book.
    pub paper: bool,
    /// Whether it came from a shelf of the owner's own naming, whose
    /// meaning only the owner knows.
    pub own_shelf: bool,
    /// What the owner wrote about it, word for word.
    pub review: String,
    /// Whether they marked the review as giving the story away.
    pub spoiler: bool,
}

/// `="9780141439549"`, as a spreadsheet is told to leave the figures alone,
/// down to the number. Anything that is not an ISBN comes back empty.
fn isbn(text: &str) -> String {
    let number: String = text
        .chars()
        .filter(|character| !matches!(character, '=' | '"' | '-' | ' '))
        .collect();
    let figures = number
        .strip_suffix(['X', 'x'])
        .filter(|rest| rest.len() == 9)
        .unwrap_or(&number);
    let real = matches!(number.len(), 10 | 13) && figures.bytes().all(|byte| byte.is_ascii_digit());
    if real {
        number.to_uppercase()
    } else {
        String::new()
    }
}

/// Puts a number where its length says it belongs.
fn take_isbn(book: &mut Book, number: String) {
    match number.len() {
        13 => book.isbn = number,
        10 => book.isbn10 = number,
        _ => {}
    }
}

/// Shelves every Goodreads list has, which say what the exclusive shelf has
/// said already.
const SERVICE_SHELVES: [&str; 3] = ["read", "currently-reading", "to-read"];

fn number(text: &str) -> Option<u16> {
    text.parse().ok().filter(|number| *number > 0)
}

/// "4.25" in quarters of a star.
fn quarters(text: &str) -> u8 {
    let mut parts = text.split('.');
    let whole: u8 = parts
        .next()
        .and_then(|whole| whole.parse().ok())
        .unwrap_or(0)
        .min(5);
    let quarter = match parts.next().unwrap_or("0").trim_end_matches('0') {
        "25" => 1,
        "5" => 2,
        "75" => 3,
        _ => 0,
    };
    (whole * 4 + quarter).min(crate::log::FULL_RATING)
}

fn goodreads(columns: &Columns, row: &[String]) -> Option<Line> {
    let get = |name: &str| columns.get(row, name);
    let mut book = Book::new(get("title"), get("author"));
    if book.title.is_empty() {
        return None;
    }
    let finished = Day::parse(get("date read"));
    let read_before = number(get("read count")).is_some();
    let (shelf, own_shelf) = match get("exclusive shelf") {
        "read" => (Shelf::Finished, false),
        "currently-reading" => (Shelf::Reading, false),
        "to-read" | "" => (Shelf::ToRead, false),
        "dnf" | "did-not-finish" | "abandoned" | "on-hold" | "paused" => (Shelf::Aside, false),
        _ if finished.is_some() || read_before => (Shelf::Finished, true),
        _ => (Shelf::ToRead, true),
    };
    book.shelf = shelf;
    book.added = Day::parse(get("date added"));
    book.pages = number(get("number of pages"));
    book.year = number(get("original publication year")).or_else(|| number(get("year published")));
    for number in [isbn(get("isbn13")), isbn(get("isbn"))] {
        take_isbn(&mut book, number);
    }
    book.set_outside("goodreads", get("book id"));
    book.set_others(get("additional authors"));
    book.set_binding(get("binding"));
    book.times = number(get("read count")).unwrap_or(0);
    for name in get("bookshelves").split(',').map(str::trim) {
        if !SERVICE_SHELVES.contains(&name) {
            book.put_on(name);
        }
    }
    if own_shelf {
        book.put_on(get("exclusive shelf"));
    }
    book.rating = quarters(get("my rating"));
    book.set_note(get("private notes"));
    if finished.is_some() {
        book.readings.push(Reading {
            started: None,
            finished,
        });
    }
    let binding = get("binding").to_lowercase();
    let paper = !["kindle", "ebook", "nook", "audio", "audible", "mp3"]
        .iter()
        .any(|kind| binding.contains(kind));
    Some(Line {
        book,
        paper,
        own_shelf,
        review: get("my review").to_owned(),
        spoiler: get("spoiler").eq_ignore_ascii_case("true"),
    })
}

/// "2025/02/01-2025/03/31, 2026/01/09" as readings, oldest first.
fn storygraph_dates(text: &str) -> Vec<Reading> {
    let mut readings: Vec<Reading> = text
        .split(',')
        .map(str::trim)
        .filter(|range| !range.is_empty())
        .filter_map(|range| match range.split_once('-') {
            Some((started, finished)) => {
                let reading = Reading {
                    started: Day::parse(started),
                    finished: Day::parse(finished),
                };
                (reading != Reading::default()).then_some(reading)
            }
            // One date alone is the day it was finished.
            None => Day::parse(range).map(|finished| Reading {
                started: None,
                finished: Some(finished),
            }),
        })
        .collect();
    readings.sort_by_key(|reading| {
        (
            reading.finished.is_none(),
            reading.finished,
            reading.started,
        )
    });
    readings
}

fn storygraph(columns: &Columns, row: &[String]) -> Option<Line> {
    let get = |name: &str| columns.get(row, name);
    let mut book = Book::new(get("title"), get("authors"));
    if book.title.is_empty() {
        return None;
    }
    let (shelf, own_shelf) = match get("read status") {
        "read" => (Shelf::Finished, false),
        "currently-reading" => (Shelf::Reading, false),
        "to-read" | "" => (Shelf::ToRead, false),
        "did-not-finish" | "paused" => (Shelf::Aside, false),
        _ => (Shelf::ToRead, true),
    };
    book.shelf = shelf;
    book.added = Day::parse(get("date added"));
    let isbn = isbn(get("isbn/uid"));
    if isbn.is_empty() {
        // The service gives a number of its own to a book that has none.
        book.set_outside("storygraph", get("isbn/uid"));
    }
    take_isbn(&mut book, isbn);
    book.set_others(get("contributors"));
    book.set_binding(get("format"));
    book.times = number(get("read count")).unwrap_or(0);
    for tag in get("tags").split(',') {
        book.put_on(tag);
    }
    book.rating = quarters(get("star rating"));
    book.readings = storygraph_dates(get("dates read"));
    if book.readings.is_empty() {
        if let Some(finished) = Day::parse(get("last date read")) {
            book.readings.push(Reading {
                started: None,
                finished: Some(finished),
            });
        }
    }
    let format = get("format").to_lowercase();
    let paper = !(format.contains("digital") || format.contains("audio"));
    Some(Line {
        book,
        paper,
        own_shelf,
        review: get("review").to_owned(),
        spoiler: false,
    })
}

/// An export being read, and what it held once it has been.
#[derive(Debug, Default)]
pub struct Import {
    csv: Csv,
    columns: Option<Columns>,
    refused: bool,
    pub lines: Vec<Line>,
    /// Lines with no title in them.
    pub skipped: usize,
}

impl Import {
    pub fn source(&self) -> Option<Source> {
        self.columns.as_ref().map(|columns| columns.source)
    }

    /// Whether the file turned out to be something else.
    pub const fn is_refused(&self) -> bool {
        self.refused
    }

    fn take(&mut self, rows: Vec<Vec<String>>) {
        for row in rows {
            if self.refused {
                return;
            }
            let Some(columns) = &self.columns else {
                self.columns = Columns::read(&row);
                self.refused = self.columns.is_none();
                continue;
            };
            let line = match columns.source {
                Source::Goodreads => goodreads(columns, &row),
                Source::StoryGraph => storygraph(columns, &row),
            };
            match line {
                Some(line) => self.lines.push(line),
                None => self.skipped += 1,
            }
        }
    }

    pub fn feed(&mut self, piece: &[u8]) {
        let rows = self.csv.feed(piece);
        self.take(rows);
    }

    pub fn finish(&mut self) {
        let rows = self.csv.finish();
        self.take(rows);
        // An empty file never got as far as a heading.
        self.refused |= self.columns.is_none();
    }

    fn wanted(&self, paper_only: bool) -> impl Iterator<Item = &Line> {
        self.lines
            .iter()
            .filter(move |line| line.paper || !paper_only)
    }

    /// What the file would do to the log, for the owner to see first.
    pub fn count(&self, log: &Log, paper_only: bool) -> Count {
        let known: std::collections::HashSet<String> =
            log.books().iter().flat_map(Book::identities).collect();
        let mut count = Count {
            not_paper: self.lines.iter().filter(|line| !line.paper).count(),
            ..Count::default()
        };
        for line in self.wanted(paper_only) {
            count.total += 1;
            count.own_shelves += usize::from(line.own_shelf);
            count.known += usize::from(line.book.identities().iter().any(|id| known.contains(id)));
            count.reviews += usize::from(!line.review.is_empty());
            match line.book.shelf {
                Shelf::ToRead => count.to_read += 1,
                Shelf::Reading => count.reading += 1,
                Shelf::Finished => count.finished += 1,
                Shelf::Aside => count.aside += 1,
            }
        }
        count
    }

    /// Puts the books in the log. A book already there takes what the file
    /// knows about it instead of being listed twice.
    ///
    /// A review in the file takes the place of the one in the log. Reviews are
    /// not written on the reader, so the file's is the later of the two.
    pub fn apply(&self, log: &mut Log, paper_only: bool) -> Applied {
        let mut known: HashMap<String, u32> = log
            .books()
            .iter()
            .flat_map(|book| {
                let id = book.id;
                book.identities().into_iter().map(move |name| (name, id))
            })
            .collect();
        let mut applied = Applied::default();
        for line in self.wanted(paper_only) {
            let names = line.book.identities();
            let same = names.iter().find_map(|name| known.get(name).copied());
            let id = if let Some(id) = same {
                if let Some(book) = log.get_mut(id) {
                    book.fill_from(&line.book);
                }
                id
            } else if let Some(id) = log.add(line.book.clone()) {
                id
            } else {
                applied.left_out += 1;
                continue;
            };
            for name in names {
                known.entry(name).or_insert(id);
            }
            if !line.review.is_empty()
                && log.reviews.get(id) != Some(line.review.as_str())
                && !log.reviews.set(id, &line.review, line.spoiler)
            {
                applied.reviews_left_out += 1;
            }
            applied.changed.insert(crate::log::record_of(id));
        }
        applied
    }
}

/// What adding a file did.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Applied {
    /// The records of books that changed.
    pub changed: std::collections::BTreeSet<u32>,
    /// Books there was no room for.
    pub left_out: usize,
    /// Reviews there was no room for, of books that are in the log.
    pub reviews_left_out: usize,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Count {
    pub total: usize,
    pub to_read: usize,
    pub reading: usize,
    pub finished: usize,
    pub aside: usize,
    pub not_paper: usize,
    pub known: usize,
    pub own_shelves: usize,
    pub reviews: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Import {
        let mut import = Import::default();
        import.feed(text.as_bytes());
        import.finish();
        import
    }

    #[test]
    fn a_goodreads_export_keeps_dates_shelves_and_numbers() {
        let import = read(&format!(
            "{GOODREADS_HEADING}\n{}\n{}\n{}\n{}\n",
            r#"246035,An Enemy of the People,Henrik Ibsen,"Ibsen, Henrik",,"=""1595406441""","=""9781595406446""",4,3.86,1st World Library,Paperback,160,2004,1882,2024/01/28,2024/01/20,,,read,"Loved it, ""all"" of it.",,Lent to Ana,1,0"#,
            r#"1,Emma,Jane Austen,"Austen, Jane",,"=""""","=""""",0,4.05,Penguin,Kindle Edition,474,2003,1815,,2023/02/03,to-read,to-read (#4),to-read,,,,0,0"#,
            r#"2,Middlemarch,George Eliot,"Eliot, George",,"=""""","=""""",0,4.05,Penguin,Hardcover,,,1871,,2023/02/03,,,currently-reading,,,,1,0"#,
            r#"3,Atlas,Nobody,"Nobody",,"=""""","=""""",0,4.05,,,,,,,2023/02/03,,,favourites-kept,,,,0,0"#,
        ));
        assert_eq!(import.source(), Some(Source::Goodreads));
        assert_eq!(import.lines.len(), 4);
        let ibsen = &import.lines[0].book;
        assert_eq!(ibsen.title, "An Enemy of the People");
        assert_eq!(ibsen.isbn, "9781595406446");
        assert_eq!(ibsen.isbn10, "1595406441");
        assert_eq!(ibsen.outside["goodreads"], "246035");
        assert_eq!(import.lines[0].review, r#"Loved it, "all" of it."#);
        assert_eq!(ibsen.rating, 16);
        assert_eq!(ibsen.pages, Some(160));
        assert_eq!(ibsen.year, Some(1882), "the year of the work, not the copy");
        assert_eq!(ibsen.note, "Lent to Ana");
        assert_eq!(ibsen.last_finished(), Day::parse("2024/01/28"));
        assert_eq!(import.lines[1].book.shelf, Shelf::ToRead);
        assert!(!import.lines[1].paper);
        assert_eq!(import.lines[1].book.isbn, "");
        assert_eq!(import.lines[2].book.shelf, Shelf::Reading);
        assert_eq!(import.lines[2].book.pages, None);
        assert!(import.lines[3].own_shelf);
        assert_eq!(import.lines[3].book.shelves, ["favourites-kept"]);
        assert!(import.lines[1].book.shelves.is_empty(), "only their own");
    }

    #[test]
    fn a_storygraph_export_keeps_every_time_a_book_was_read() {
        let import = read(&format!(
            "{STORYGRAPH_HEADING}\n{}\n{}\n{}\n{}\n",
            r#"Emma,Jane Austen,"",9780141439587,paperback,read,2021/01/02,2024/03/31,"2024/02/01-2024/03/31, 2021/07",2,"funny",slow,,,,,,4.25,"<div>Good</div>","","","",Yes"#,
            r#"Dune,Frank Herbert,"",9780441172719,audio,did-not-finish,2021/01/02,"","",0,"",,,,,,,,"","","","",No"#,
            r#"Piranesi,Susanna Clarke,"",5f1ab2c0-aaaa-bbbb-cccc-000000000000,hardcover,read,2021/01/02,2022/05/06,"",1,"",,,,,,,5.0,"","","","",Yes"#,
            r#""",Nobody,"","",hardcover,read,2021/01/02,"","",0,"",,,,,,,,"","","","",No"#,
        ));
        assert_eq!(import.source(), Some(Source::StoryGraph));
        assert_eq!(import.skipped, 1);
        let emma = &import.lines[0].book;
        assert_eq!(emma.rating, 17);
        assert_eq!(emma.times, 2);
        assert_eq!(import.lines[0].review, "<div>Good</div>");
        assert_eq!(emma.readings.len(), 2);
        assert_eq!(emma.readings[0].finished, Day::parse("2021/07"));
        assert_eq!(emma.readings[1].started, Day::parse("2024/02/01"));
        assert_eq!(import.lines[1].book.shelf, Shelf::Aside);
        assert!(!import.lines[1].paper);
        let piranesi = &import.lines[2].book;
        assert_eq!(piranesi.isbn, "", "an identifier that is not an ISBN");
        assert_eq!(
            piranesi.outside["storygraph"],
            "5f1ab2c0-aaaa-bbbb-cccc-000000000000"
        );
        assert_eq!(piranesi.last_finished(), Day::parse("2022/05/06"));
    }

    #[test]
    fn columns_are_found_by_name_whatever_order_they_are_in() {
        let import = read("Exclusive Shelf,Author,Title\nread,Jane Austen,Emma\n");
        assert_eq!(import.lines[0].book.title, "Emma");
        assert_eq!(import.lines[0].book.shelf, Shelf::Finished);
        assert_eq!(import.lines[0].book.last_finished(), None);
    }

    #[test]
    fn a_file_that_is_neither_export_is_refused() {
        for text in ["", "\n\n", "Name,Price\nTea,3\n", "\u{0}\u{1}\u{2}"] {
            let import = read(text);
            assert!(import.is_refused(), "{text:?}");
            assert!(import.lines.is_empty());
        }
        assert!(
            !read(GOODREADS_HEADING).is_refused(),
            "an export with no books in it is still an export"
        );
    }

    #[test]
    fn adding_the_same_export_twice_changes_nothing_the_second_time() {
        let import = read(&format!(
            "{GOODREADS_HEADING}\n{}\n{}\n",
            r#"1,"Dune (Dune, #1)",Frank Herbert,"Herbert, Frank",,"=""""","=""""",5,4.2,Ace,Paperback,612,2005,1965,2024/01/28,2024/01/20,,,read,,,,1,0"#,
            r#"2,Emma,Jane Austen,"Austen, Jane",,"=""""","=""""",0,4.05,Penguin,Kindle Edition,474,2003,1815,,2023/02/03,,,to-read,,,,0,0"#,
        ));
        let mut log = Log::default();
        log.add(Book::new("Dune", "Frank Herbert"));
        let count = import.count(&log, true);
        assert_eq!(
            (count.total, count.known, count.not_paper, count.finished),
            (1, 1, 1, 1)
        );
        let applied = import.apply(&mut log, true);
        assert_eq!(applied.changed.into_iter().collect::<Vec<_>>(), [0]);
        assert_eq!((applied.left_out, applied.reviews_left_out), (0, 0));
        assert_eq!(log.len(), 1, "the ebook was left out, Dune was filled in");
        assert_eq!(log.books()[0].shelf, Shelf::Finished);
        let before = log.books().to_vec();
        log.reviews.take_changed();
        import.apply(&mut log, true);
        assert_eq!(log.books(), before);
        assert!(log.reviews.take_changed().is_empty());
        import.apply(&mut log, false);
        assert_eq!(log.len(), 2);
    }

    #[test]
    fn star_ratings_are_read_to_the_quarter() {
        for (text, expected) in [
            ("", 0),
            ("0", 0),
            ("3", 12),
            ("4.0", 16),
            ("4.25", 17),
            ("4.5", 18),
            ("4.75", 19),
            ("5.0", 20),
            ("9", 20),
            ("no", 0),
        ] {
            assert_eq!(quarters(text), expected, "{text}");
        }
    }
}
