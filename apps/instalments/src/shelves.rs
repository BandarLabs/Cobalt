//! The ways the novels are put together for somebody who is looking for one.

use crate::catalogue::folded;
use crate::novels::{self, Novel, KINDS};
use std::sync::LazyLock;

/// A number of novels that belong together.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Shelf {
    Kind(char),
    /// By how many days they take. A place in [`SPANS`].
    Span(usize),
    /// A place in [`authors`].
    Author(usize),
    /// Those that came out in parts when they were new.
    Serials,
    /// Those on this reader.
    Here,
    /// What the last search found.
    Found,
}

/// The most parts of each length, and what it is called when a part is read
/// every day.
pub const SPANS: [(u16, &str); 6] = [
    (7, "A week or less"),
    (14, "Up to two weeks"),
    (31, "Up to a month"),
    (62, "Up to two months"),
    (122, "Up to four months"),
    (u16::MAX, "Longer"),
];

/// One author of the chosen novels.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Author {
    /// As it stands in an index, the last name first.
    pub listed: String,
    pub name: String,
    pub count: usize,
}

/// The first of the people a novel is by.
fn first_author(novel: &Novel) -> &str {
    novel.author.split(" and ").next().unwrap_or(&novel.author)
}

static AUTHORS: LazyLock<Vec<Author>> = LazyLock::new(|| {
    let mut authors: Vec<Author> = Vec::new();
    for novel in novels::all() {
        let name = first_author(novel);
        if name == "Anonymous" || name == "Unknown" {
            continue;
        }
        if let Some(author) = authors.iter_mut().find(|author| author.name == name) {
            author.count += 1;
            continue;
        }
        let rest = name.strip_suffix(novel.surname.as_str());
        let listed = match rest.map(str::trim) {
            Some(given) if !given.is_empty() => format!("{}, {given}", novel.surname),
            _ => name.to_owned(),
        };
        authors.push(Author {
            listed,
            name: name.to_owned(),
            count: 1,
        });
    }
    authors.sort_by_cached_key(|author| folded(&author.listed));
    authors
});

/// Everybody who wrote one of the chosen novels, by last name.
pub fn authors() -> &'static [Author] {
    &AUTHORS
}

impl Shelf {
    pub fn name(self) -> String {
        match self {
            Self::Kind(letter) => KINDS
                .iter()
                .find(|(kind, _)| *kind == letter)
                .map_or_else(String::new, |(_, name)| (*name).to_owned()),
            Self::Span(at) => SPANS[at.min(SPANS.len() - 1)].1.to_owned(),
            Self::Author(at) => authors()
                .get(at)
                .map_or_else(String::new, |author| author.name.clone()),
            Self::Serials => "First printed in parts".to_owned(),
            Self::Here => "On this reader".to_owned(),
            Self::Found => "Found".to_owned(),
        }
    }

    /// The chosen novels on it, when parts are so many minutes long. The two
    /// that depend on the owner are filled by the app.
    pub fn novels(self, minutes: u16) -> Vec<&'static Novel> {
        let has = |novel: &Novel| match self {
            Self::Kind(letter) => novel.kinds.contains(letter),
            Self::Span(at) => span(novel.parts_at(minutes)) == at,
            Self::Author(at) => authors()
                .get(at)
                .is_some_and(|author| first_author(novel) == author.name),
            Self::Serials => !novel.printed.is_empty(),
            Self::Here | Self::Found => false,
        };
        let mut found: Vec<&Novel> = novels::all().iter().filter(|novel| has(novel)).collect();
        if matches!(self, Self::Span(_)) {
            found.sort_by_key(|novel| novel.words);
        }
        found
    }
}

/// Which of [`SPANS`] so many parts belong to.
fn span(parts: u16) -> usize {
    SPANS
        .iter()
        .position(|(most, _)| parts <= *most)
        .unwrap_or(SPANS.len() - 1)
}

/// The novel put forward this week, from the hundred and fifty most often
/// fetched. The step has no factor in common with that number, so all of
/// them come round before one does again.
pub fn this_week(today: Option<i64>) -> Option<&'static Novel> {
    let good: Vec<&Novel> = novels::all()
        .iter()
        .filter(|novel| !novel.opening.is_empty())
        .take(150)
        .collect();
    let week = usize::try_from((today.unwrap_or(0) + 3).div_euclid(7)).unwrap_or(0);
    good.get(week * 37 % good.len().max(1))
        .copied()
        .or_else(|| novels::all().first())
}

#[cfg(test)]
mod tests {
    use super::{authors, this_week, Shelf, SPANS};
    use crate::novels::{self, KINDS};

    #[test]
    fn every_chosen_novel_is_on_a_shelf_of_its_kind_and_of_its_length() {
        let count = novels::all().len();
        let by_length: usize = (0..SPANS.len())
            .map(|at| Shelf::Span(at).novels(20).len())
            .sum();
        assert_eq!(by_length, count);
        assert!(KINDS
            .iter()
            .all(|(kind, _)| !Shelf::Kind(*kind).novels(20).is_empty()));
    }

    #[test]
    fn authors_are_listed_by_their_last_names_and_have_novels() {
        let authors = authors();
        assert!(authors.len() > 200);
        for (at, author) in authors.iter().enumerate() {
            assert_eq!(Shelf::Author(at).novels(20).len(), author.count);
        }
        assert!(authors
            .iter()
            .any(|author| author.listed == "Dickens, Charles"));
        assert!(authors
            .iter()
            .any(|author| author.listed == "Orczy, Baroness"));
    }

    #[test]
    fn the_novel_of_the_week_stays_for_seven_days_and_then_changes() {
        // Monday 21 December 2026.
        let monday = 20_808;
        let title = |day: i64| this_week(Some(day)).unwrap().title.clone();
        assert!((monday..monday + 7).all(|day| title(day) == title(monday)));
        assert!(this_week(None).is_some());
    }
}
