//! Finding a book on Open Library.

use crate::log::Book;
use kobo_json::Value;
use kobo_sdk::Task;

const SEARCH: &str = "https://openlibrary.org/search.json";
/// What the app uses of each result, asked for by name. Without this the
/// answer lists every edition's number and runs to hundreds of kilobytes.
const FIELDS: &str = "key,title,author_name,first_publish_year,number_of_pages_median";
/// Enough to hold the book meant, and little enough to read through.
const RESULTS: usize = 20;
const MAX_ANSWER: u32 = 512 * 1024;
/// Authors named on a result. An old work can carry thirty editors.
const MAX_AUTHORS: usize = 2;

/// A query string value, with everything but plain letters and digits
/// escaped.
fn escaped(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

pub fn search(words: &str) -> Task {
    Task::Fetch {
        url: format!(
            "{SEARCH}?q={}&fields={FIELDS}&limit={RESULTS}",
            escaped(words)
        ),
        offset: 0,
        max_bytes: MAX_ANSWER,
        credential: None,
        headers: Vec::new(),
    }
}

/// The books in an answer, or `None` when it is not one.
pub fn results(bytes: &[u8]) -> Option<Vec<Book>> {
    let root = kobo_json::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    let books = root
        .get("docs")?
        .as_array()?
        .iter()
        .take(RESULTS)
        .filter_map(|entry| {
            let title = entry.get("title").and_then(Value::as_str)?;
            let authors = entry
                .get("author_name")
                .and_then(Value::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(Value::as_str)
                .take(MAX_AUTHORS)
                .collect::<Vec<_>>()
                .join(", ");
            let number = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_i64)
                    .and_then(|number| u16::try_from(number).ok())
                    .filter(|number| *number > 0)
            };
            let mut book = Book::new(title, &authors);
            if let Some(work) = entry
                .get("key")
                .and_then(Value::as_str)
                .and_then(|key| key.strip_prefix("/works/"))
                .filter(|work| {
                    work.len() <= 20 && work.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
            {
                work.clone_into(&mut book.work);
            }
            book.year = number("first_publish_year");
            book.pages = number("number_of_pages_median");
            (!book.title.is_empty()).then_some(book)
        })
        .collect();
    Some(books)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &[u8] = include_bytes!("../fixtures/open-library-piranesi.json");

    #[test]
    fn a_recorded_answer_gives_titles_authors_years_and_pages() {
        let books = results(ANSWER).expect("the recorded answer");
        assert_eq!(books.len(), 6);
        assert_eq!(books[0].title, "Piranesi");
        assert_eq!(books[0].author, "Susanna Clarke");
        assert_eq!(books[0].year, Some(2020));
        assert_eq!(books[0].pages, Some(272));
        assert_eq!(books[0].work, "OL20893680W");
        assert_eq!(
            books[5].author.matches(',').count(),
            2,
            "two names, not thirty"
        );
    }

    #[test]
    fn an_answer_that_is_not_a_result_list_is_told_apart_from_an_empty_one() {
        assert_eq!(results(b"{\"docs\":[]}"), Some(Vec::new()));
        for damaged in [&b"<html>"[..], b"{}", b"[]", b"\xff", b"{\"docs\":3}"] {
            assert_eq!(results(damaged), None);
        }
        assert_eq!(
            results(b"{\"docs\":[{},{\"title\":\"\"},{\"title\":\"Emma\"}]}").map(|b| b.len()),
            Some(1)
        );
    }

    #[test]
    fn a_title_in_any_script_makes_a_plain_address() {
        let Task::Fetch { url, .. } = search("Ána & co #1") else {
            panic!("a search is a fetch");
        };
        assert!(url.contains("q=%C3%81na+%26+co+%231&"), "{url}");
        assert!(url.is_ascii());
    }
}
