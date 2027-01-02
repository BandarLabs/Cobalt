//! The two books that come with the application, and how a book's contents
//! page is made from the games in it.

use crate::index::{self, Entry};
use crate::pgn;
use crate::tree::Game;

#[derive(Clone, Copy, Debug)]
pub struct Book {
    /// What the book is remembered by in the owner's saved place.
    pub key: &'static str,
    pub title: &'static str,
    pub author: &'static str,
    pub year: u16,
    pub source: &'static str,
    text: &'static [u8],
}

pub static BOOKS: [Book; 2] = [
    Book {
        key: "book-fundamentals",
        title: "Chess Fundamentals",
        author: "Jos\u{e9} Ra\u{fa}l Capablanca",
        year: 1921,
        source: "From the Project Gutenberg text. The moves were turned into modern notation and played through by a program.",
        text: include_bytes!("../assets/fundamentals.pgn"),
    },
    Book {
        key: "book-common-sense",
        title: "Common Sense in Chess",
        author: "Emanuel Lasker",
        year: 1910,
        source: "Games and endings chosen from a scan of the book. The moves were turned into modern notation and played through by a program.",
        text: include_bytes!("../assets/common-sense.pgn"),
    },
];

impl Book {
    pub fn named(key: &str) -> Option<&'static Self> {
        BOOKS.iter().find(|book| book.key == key)
    }

    pub fn entries(&self) -> Vec<Entry> {
        let mut entries = index::whole(self.text);
        for entry in &mut entries {
            // The file names the book where there is no event, and a list
            // inside the book does not have to say which book it is.
            if entry.event == self.title {
                entry.event.clear();
            }
        }
        entries
    }

    pub fn game(&self, entry: &Entry) -> Game {
        let start = usize::try_from(entry.offset).unwrap_or(0);
        let length = usize::try_from(entry.length).unwrap_or(0);
        let bytes = self
            .text
            .get(start..start.saturating_add(length))
            .unwrap_or_default();
        pgn::read(bytes)
    }
}

/// One row of a contents page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Item {
    /// Set on the first row of a part of the book.
    pub heading: Option<String>,
    pub title: String,
    pub facts: String,
    /// The first game the row stands for, and how many follow it.
    pub first: usize,
    pub count: usize,
    /// Whether the row is one game, rather than a part of the book.
    pub game: bool,
}

/// The contents of a book. A section of small examples is one row, because
/// they are read one after another; a game has a row of its own.
pub fn contents(entries: &[Entry]) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut chapter = "";
    let mut start = 0;
    while start < entries.len() {
        let section = &entries[start].section;
        let count = entries[start..]
            .iter()
            .take_while(|entry| entry.section == *section)
            .count()
            .max(1);
        let part = &entries[start..start + count];
        let named = !section.is_empty() && part.iter().any(|entry| !is_example(entry));
        let mut heading = (part[0].chapter != chapter).then(|| part[0].chapter.clone());
        chapter = &part[0].chapter;
        if named {
            for (index, entry) in part.iter().enumerate() {
                items.push(Item {
                    heading: (index == 0).then(|| section.clone()),
                    title: entry.name(),
                    facts: entry.facts(),
                    first: start + index,
                    count: 1,
                    game: true,
                });
            }
        } else {
            items.push(Item {
                heading: heading.take().filter(|heading| !heading.is_empty()),
                title: section.clone(),
                facts: examples(part),
                first: start,
                count,
                game: false,
            });
        }
        start += count;
    }
    items
}

fn is_example(entry: &Entry) -> bool {
    entry.title.starts_with("Example") || entry.title == "Introduction"
}

/// "Examples 7 to 10", or who played when the section is about one game.
fn examples(part: &[Entry]) -> String {
    let numbers = part
        .iter()
        .filter_map(|entry| entry.title.strip_prefix("Example "))
        .map(|rest| rest.split(',').next().unwrap_or(rest))
        .collect::<Vec<_>>();
    if let [only] = numbers.as_slice() {
        if let Some(players) = part.iter().find_map(Entry::players) {
            return format!("Example {only} \u{b7} {players}");
        }
    }
    match (numbers.first(), numbers.last()) {
        (Some(first), Some(last)) if first != last => {
            let next = |number: &str| number.parse::<u32>().ok().map(|number| number + 1);
            if next(first).is_some() && next(first) == last.parse().ok() {
                format!("Examples {first} and {last}")
            } else {
                format!("Examples {first} to {last}")
            }
        }
        (Some(first), _) => format!("Example {first}"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Note;

    /// Every game or line in the book that the reader had to give up on. A
    /// line without a single legal move is kept as words that begin with a
    /// bracket and a number.
    fn problems(book: &Book) -> Vec<String> {
        let given_up = |words: &str| {
            words
                .strip_prefix('(')
                .is_some_and(|rest| rest.starts_with(|letter: char| letter.is_ascii_digit()))
        };
        book.entries()
            .iter()
            .filter(|entry| {
                let game = book.game(entry);
                game.problem.is_some()
                    || game
                        .nodes
                        .iter()
                        .flat_map(|node| &node.notes)
                        .any(|note| matches!(note, Note::Words(words) if given_up(words)))
            })
            .map(Entry::name)
            .collect()
    }

    #[test]
    fn every_move_in_the_books_is_legal_to_the_end() {
        for book in &BOOKS {
            assert_eq!(problems(book), Vec::<String>::new(), "{}", book.title);
        }
    }

    #[test]
    fn the_books_hold_what_the_shelf_says_they_hold() {
        let [fundamentals, common_sense] = &BOOKS;
        let entries = fundamentals.entries();
        assert_eq!(entries.len(), 123);
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.title.starts_with("Game "))
                .count(),
            14
        );
        assert_eq!(common_sense.entries().len(), 33);
        let moves = |book: &Book| {
            book.entries()
                .iter()
                .map(|entry| book.game(entry).moves().len())
                .sum::<usize>()
        };
        assert_eq!(moves(fundamentals), 2548);
        assert_eq!(moves(common_sense), 1103);
    }

    #[test]
    fn a_contents_page_covers_every_game_once_and_in_order() {
        for book in &BOOKS {
            let entries = book.entries();
            let items = contents(&entries);
            let mut next = 0;
            for item in &items {
                assert_eq!(item.first, next, "{}", item.title);
                assert!(!item.title.is_empty());
                next += item.count;
            }
            assert_eq!(next, entries.len());
        }
    }

    #[test]
    fn examples_share_a_row_and_games_have_their_own() {
        let [fundamentals, common_sense] = &BOOKS;
        let items = contents(&fundamentals.entries());
        let mates = items
            .iter()
            .find(|item| item.title == "1. Some simple mates")
            .expect("the first section");
        assert_eq!(mates.facts, "Examples 1 to 4");
        assert!(items
            .iter()
            .any(|item| item.title == "Game 14" && item.count == 1));
        assert!(contents(&common_sense.entries())
            .iter()
            .all(|item| item.count == 1));
    }

    #[test]
    fn a_file_with_no_sections_still_makes_a_list() {
        assert!(contents(&[]).is_empty());
        let items = contents(&[Entry::default(), Entry::default()]);
        assert_eq!(items.iter().map(|item| item.count).sum::<usize>(), 2);
    }
}
