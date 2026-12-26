//! The log as a CSV file in the columns of a Goodreads export.
//!
//! Most reading trackers can import that layout, whatever else they read, so
//! it is the one that lets a log leave. The columns this app has nothing for,
//! such as the average rating, are there and empty: importers look for the
//! whole heading.

use crate::day::Day;
use crate::log::{Book, Log, Shelf};

pub const HEADING: [&str; 24] = [
    "Book Id",
    "Title",
    "Author",
    "Author l-f",
    "Additional Authors",
    "ISBN",
    "ISBN13",
    "My Rating",
    "Average Rating",
    "Publisher",
    "Binding",
    "Number of Pages",
    "Year Published",
    "Original Publication Year",
    "Date Read",
    "Date Added",
    "Bookshelves",
    "Bookshelves with positions",
    "Exclusive Shelf",
    "My Review",
    "Spoiler",
    "Private Notes",
    "Read Count",
    "Owned Copies",
];

/// What follows a comma in one person's name, rather than being another's.
const SUFFIXES: [&str; 8] = ["Jr", "Jr.", "Sr", "Sr.", "II", "III", "Ph.D.", "M.D."];

/// The first author, and the rest as they were listed.
fn authors(book: &Book) -> (String, String) {
    let mut names = book.author.split(", ");
    let mut first = names.next().unwrap_or_default().to_owned();
    let mut rest = Vec::new();
    for name in names {
        if rest.is_empty() && SUFFIXES.contains(&name) {
            first.push_str(", ");
            first.push_str(name);
        } else {
            rest.push(name);
        }
    }
    rest.extend((!book.others.is_empty()).then_some(book.others.as_str()));
    (first, rest.join(", "))
}

/// "George Eliot" as "Eliot, George".
fn last_first(name: &str) -> String {
    let (whole, suffix) = name.split_once(", ").unwrap_or((name, ""));
    let Some((first, last)) = whole.rsplit_once(' ') else {
        return name.to_owned();
    };
    if suffix.is_empty() {
        format!("{last}, {first}")
    } else {
        format!("{last}, {first}, {suffix}")
    }
}

/// A number written so that a spreadsheet leaves its first nought and its
/// last figures alone, as the services write it.
fn figures(isbn: &str) -> String {
    format!("=\"{isbn}\"")
}

/// A date as far as it is known. A month with no day stays one: a made-up
/// day would be read back as a fact.
fn date(day: Option<Day>) -> String {
    day.map(|day| day.kept().replace('-', "/"))
        .unwrap_or_default()
}

/// The rating in whole stars, which is all this layout has. Halves go up,
/// and no book the owner rated becomes one they did not.
fn stars(rating: u8) -> u8 {
    if rating == 0 {
        0
    } else {
        ((rating + 2) / 4).max(1)
    }
}

fn number(value: Option<u16>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

fn exclusive(shelf: Shelf) -> &'static str {
    match shelf {
        Shelf::ToRead => "to-read",
        Shelf::Reading => "currently-reading",
        Shelf::Finished => "read",
        Shelf::Aside => "did-not-finish",
    }
}

fn row(log: &Log, book: &Book) -> [String; 24] {
    let (author, others) = authors(book);
    let empty = String::new;
    [
        book.outside.get("goodreads").cloned().unwrap_or_default(),
        book.title.clone(),
        author.clone(),
        last_first(&author),
        others,
        figures(&book.isbn10),
        figures(&book.isbn),
        stars(book.rating).to_string(),
        empty(),
        empty(),
        book.binding.clone(),
        number(book.pages),
        empty(),
        number(book.year),
        date(book.last_finished()),
        date(book.added),
        book.shelves.join(", "),
        empty(),
        exclusive(book.shelf).to_owned(),
        log.reviews.get(book.id).unwrap_or_default().to_owned(),
        if log.reviews.is_spoiler(book.id) {
            "true".to_owned()
        } else {
            empty()
        },
        book.note.clone(),
        book.times_read().to_string(),
        empty(),
    ]
}

fn write_field(out: &mut String, field: &str) {
    if field.contains([',', '"', '\n', '\r']) || field.starts_with(' ') || field.ends_with(' ') {
        out.push('"');
        out.push_str(&field.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(field);
    }
}

fn write_row<'a>(out: &mut String, fields: impl Iterator<Item = &'a str>) {
    for (index, field) in fields.enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_field(out, field);
    }
    out.push('\n');
}

pub fn csv(log: &Log) -> String {
    let mut out = String::new();
    write_row(&mut out, HEADING.into_iter());
    for book in log.books() {
        write_row(&mut out, row(log, book).iter().map(String::as_str));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{Import, Source, GOODREADS_HEADING};

    const SAMPLE: &[u8] = include_bytes!("../fixtures/goodreads-sample.csv");

    fn imported(bytes: &[u8]) -> (Import, Log) {
        let mut import = Import::default();
        import.feed(bytes);
        import.finish();
        let mut log = Log::default();
        import.apply(&mut log, false);
        (import, log)
    }

    #[test]
    fn the_heading_is_the_one_a_real_export_has() {
        assert_eq!(HEADING.join(","), GOODREADS_HEADING);
    }

    #[test]
    fn a_list_brought_in_and_sent_out_again_has_lost_nothing_of_the_owners() {
        let (_, log) = imported(SAMPLE);
        assert!(log.len() > 10);
        let (import, back) = imported(csv(&log).as_bytes());
        assert_eq!(import.source(), Some(Source::Goodreads));
        assert_eq!(import.skipped, 0);
        assert_eq!(back.len(), log.len());
        assert_eq!(back.books(), log.books());
        assert!(log
            .books()
            .iter()
            .any(|book| log.reviews.get(book.id).is_some()));
        for book in log.books() {
            assert_eq!(back.reviews.get(book.id), log.reviews.get(book.id));
        }
    }

    #[test]
    fn quotes_commas_and_lines_in_a_review_survive() {
        let mut log = Log::default();
        let mut book = Book::new("So, \"Emma\"", "Jane Austen");
        book.isbn = "9780141439587".into();
        book.put_on("re-read");
        book.put_on("green covers");
        let id = log.add(book).expect("room");
        let review = "Good, \"very\" good.\n\nTwice.";
        assert!(log.reviews.set(id, review, true));
        let text = csv(&log);
        assert!(text.contains("\"So, \"\"Emma\"\"\""), "{text}");
        assert!(text.contains("\"=\"\"9780141439587\"\"\""), "{text}");
        let (_, back) = imported(text.as_bytes());
        assert_eq!(back.books()[0].title, "So, \"Emma\"");
        assert_eq!(back.books()[0].isbn, "9780141439587");
        assert_eq!(back.books()[0].shelves, ["re-read", "green covers"]);
        assert_eq!(back.reviews.get(0), Some(review));
        assert!(back.reviews.is_spoiler(0));
    }

    #[test]
    fn a_date_that_is_partly_known_is_not_made_up() {
        assert_eq!(date(Day::parse("2025/12/03")), "2025/12/03");
        assert_eq!(date(Day::parse("2025/12")), "2025/12");
        assert_eq!(date(None), "");
    }

    #[test]
    fn stars_are_rounded_to_whole_ones_and_a_rated_book_stays_rated() {
        for (quarters, whole) in [(0, 0), (1, 1), (4, 1), (13, 3), (14, 4), (18, 5), (20, 5)] {
            assert_eq!(stars(quarters), whole, "{quarters}");
        }
    }

    #[test]
    fn authors_are_told_from_the_letters_after_a_name() {
        let split = |author: &str| authors(&Book::new("A", author));
        assert_eq!(
            split("Neil Gaiman, Terry Pratchett"),
            ("Neil Gaiman".into(), "Terry Pratchett".into())
        );
        assert_eq!(
            split("Kurt Vonnegut, Jr."),
            ("Kurt Vonnegut, Jr.".into(), String::new())
        );
        assert_eq!(last_first("Kurt Vonnegut, Jr."), "Vonnegut, Kurt, Jr.");
        assert_eq!(last_first("Homer"), "Homer");
    }
}
