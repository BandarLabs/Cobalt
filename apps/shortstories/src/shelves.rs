//! The ways the stories are put together for somebody who is looking for one.

use crate::stories::{self, Story, BANDS, KINDS};
use std::sync::LazyLock;

/// Some stories that belong together.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Shelf {
    /// A place in [`KINDS`] or [`EVERY_KIND`], and one in [`BANDS`] or
    /// [`ANY_LENGTH`].
    Kind(usize, usize),
    /// A place in [`authors`].
    Author(usize),
    /// Those on this reader.
    Here,
    /// What the last search found.
    Found,
}

/// Stands for all the kinds and for all the lengths.
pub const EVERY_KIND: usize = KINDS.len();
pub const ANY_LENGTH: usize = BANDS.len();

/// The most stories a search gives back.
const MOST_FOUND: usize = 60;

/// One author of the list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Author {
    /// As it stands in an index, the last name first.
    pub listed: String,
    pub name: &'static str,
    pub count: usize,
}

/// Names that are not "given names, then a last name", as they are listed.
const LISTED: [(&str, &str); 7] = [
    ("Honoré de Balzac", "Balzac, Honoré de"),
    ("Guy de Maupassant", "Maupassant, Guy de"),
    ("Machado de Assis", "Machado de Assis"),
    ("Pu Songling", "Pu Songling"),
    ("Mrs. Oliphant", "Oliphant, Mrs."),
    ("Verner von Heidenstam", "Heidenstam, Verner von"),
    ("Medeiros e Albuquerque", "Medeiros e Albuquerque"),
];

/// Last names of two words.
const TWO_WORDS: [&str; 5] = [
    "Le Fanu",
    "Pardo Bazán",
    "Sui Sin Far",
    "De Amicis",
    "de Alarcón",
];

/// A name as it stands in an index.
fn listed(name: &str) -> String {
    if let Some((_, listed)) = LISTED.iter().find(|(known, _)| *known == name) {
        return (*listed).to_owned();
    }
    let last = TWO_WORDS
        .iter()
        .copied()
        .find(|last| name.ends_with(last))
        .or_else(|| name.rsplit(' ').next())
        .unwrap_or(name);
    match name.strip_suffix(last).map(str::trim) {
        Some(given) if !given.is_empty() => format!("{last}, {given}"),
        _ => name.to_owned(),
    }
}

static AUTHORS: LazyLock<Vec<Author>> = LazyLock::new(|| {
    let mut authors: Vec<Author> = Vec::new();
    for story in stories::all() {
        if let Some(author) = authors.iter_mut().find(|known| known.name == story.author) {
            author.count += 1;
        } else {
            authors.push(Author {
                listed: listed(story.author),
                name: story.author,
                count: 1,
            });
        }
    }
    authors.sort_by_cached_key(|author| folded(&author.listed));
    authors
});

/// Everybody who wrote one of the stories, by last name.
pub fn authors() -> &'static [Author] {
    &AUTHORS
}

/// Every shelf there is.
pub fn every() -> impl Iterator<Item = Shelf> {
    (0..=EVERY_KIND)
        .flat_map(|kind| (0..=ANY_LENGTH).map(move |band| Shelf::Kind(kind, band)))
        .chain((0..authors().len()).map(Shelf::Author))
        .chain([Shelf::Here, Shelf::Found])
}

impl Shelf {
    pub fn name(self) -> &'static str {
        match self {
            Self::Kind(kind, _) => KINDS.get(kind).map_or("Every kind", |(_, name)| name),
            Self::Author(at) => authors().get(at).map_or("", |author| author.name),
            Self::Here => "On this reader",
            Self::Found => "Found",
        }
    }

    /// The stories on it. The two that depend on the owner are filled by the
    /// app.
    pub fn stories(self) -> Vec<&'static Story> {
        stories::all()
            .iter()
            .filter(|story| match self {
                Self::Kind(kind, band) => {
                    (band == ANY_LENGTH || story.band() == band)
                        && KINDS.get(kind).is_none_or(|(marks, _)| story.is(marks))
                }
                Self::Author(at) => authors()
                    .get(at)
                    .is_some_and(|author| author.name == story.author),
                Self::Here | Self::Found => false,
            })
            .collect()
    }
}

/// The stories whose title or author has words that start with every word
/// looked for. Titles that start with the whole of it come first.
pub fn search(wanted: &str) -> Vec<&'static Story> {
    let wanted = folded(wanted);
    let words: Vec<&str> = wanted.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let has = |text: &str, word: &str| text.split(' ').any(|known| known.starts_with(word));
    let mut found: Vec<(bool, &Story)> = stories::all()
        .iter()
        .filter_map(|story| {
            let (title, author) = (folded(story.title), folded(story.author));
            let is_found = words
                .iter()
                .all(|word| has(&title, word) || has(&author, word));
            let bare = title.strip_prefix("the ").unwrap_or(&title);
            let is_near = title.starts_with(&wanted) || bare.starts_with(&wanted);
            is_found.then_some((!is_near, story))
        })
        .collect();
    found.sort_by_key(|(is_far, _)| *is_far);
    found
        .into_iter()
        .map(|(_, story)| story)
        .take(MOST_FOUND)
        .collect()
}

/// Text in small letters without its accents and signs, one space between
/// words, so Mérimée is found by somebody whose keyboard has no é.
pub fn folded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for sign in text.chars() {
        let plain = match sign {
            '\'' | '\u{2019}' | '\u{2018}' | '.' => continue,
            'à'..='å' | 'À'..='Å' | 'ā' => "a",
            'æ' | 'Æ' => "ae",
            'ç' | 'Ç' => "c",
            'è'..='ë' | 'È'..='Ë' | 'ē' => "e",
            'ì'..='ï' | 'Ì'..='Ï' | 'ī' => "i",
            'ñ' | 'Ñ' => "n",
            'ò'..='ö' | 'ø' | 'Ò'..='Ö' | 'Ø' | 'ō' | 'Ō' => "o",
            'ù'..='ü' | 'Ù'..='Ü' | 'ū' => "u",
            'ł' | 'Ł' => "l",
            'ż' | 'Ż' | 'ź' => "z",
            _ => "",
        };
        if plain.is_empty() && !sign.is_alphanumeric() {
            gap = !out.is_empty();
            continue;
        }
        if std::mem::take(&mut gap) {
            out.push(' ');
        }
        if plain.is_empty() {
            out.extend(sign.to_lowercase());
        } else {
            out.push_str(plain);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{authors, folded, listed, search, Shelf, ANY_LENGTH, EVERY_KIND};
    use crate::stories::{self, BANDS};
    use std::collections::BTreeSet;

    #[test]
    fn every_story_has_one_length_and_one_author_in_the_index() {
        let total = stories::all().len();
        let by_length: usize = (0..BANDS.len())
            .map(|at| Shelf::Kind(EVERY_KIND, at).stories().len())
            .sum();
        assert_eq!(by_length, total);
        assert_eq!(Shelf::Kind(EVERY_KIND, ANY_LENGTH).stories().len(), total);
        let by_author: usize = authors().iter().map(|author| author.count).sum();
        assert_eq!(by_author, total);
        for (at, author) in authors().iter().enumerate() {
            assert_eq!(Shelf::Author(at).stories().len(), author.count);
        }
    }

    /// A shelf that opened with a page of one person would hide the others.
    #[test]
    fn the_first_stories_of_every_kind_are_by_different_people() {
        for kind in 0..EVERY_KIND {
            let first: BTreeSet<&str> = Shelf::Kind(kind, ANY_LENGTH)
                .stories()
                .iter()
                .take(8)
                .map(|story| story.author)
                .collect();
            assert!(first.len() >= 4, "{first:?}");
        }
    }

    #[test]
    fn authors_are_listed_by_their_last_names() {
        assert_eq!(listed("Guy de Maupassant"), "Maupassant, Guy de");
        assert_eq!(
            listed("Joseph Sheridan Le Fanu"),
            "Le Fanu, Joseph Sheridan"
        );
        assert_eq!(listed("O. Henry"), "Henry, O.");
        assert_eq!(listed("Saki"), "Saki");
        let names: Vec<String> = authors()
            .iter()
            .map(|author| folded(&author.listed))
            .collect();
        assert!(names.is_sorted(), "{names:?}");
    }

    #[test]
    fn a_story_is_found_by_its_title_or_its_author_without_accents() {
        assert_eq!(search("monkeys paw")[0].key, "monkeys-paw");
        assert_eq!(search("the monkey")[0].key, "monkeys-paw");
        assert!(search("merimee")
            .iter()
            .all(|story| story.author == "Prosper Mérimée"));
        assert!(!search("merimee").is_empty());
        assert_eq!(search("chekhov lady dog")[0].key, "lady-with-the-dog");
        assert!(search("  ").is_empty());
        assert!(search("zzzz").is_empty());
    }
}
