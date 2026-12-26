//! What is known about a novel, and the two lists of them the app carries.
//!
//! Twelve novels are in a table with the first and last words of each, and
//! those are found in their files by those words. Several hundred more are
//! chosen for the front of the app, with their opening words taken from the
//! files. The rest of the novels in English at Project Gutenberg are in
//! `catalogue`, where they can be looked for by title and author.

use std::sync::LazyLock;

/// One novel and what is needed to fetch it, name it and say how long it is.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Novel {
    /// Its number at Project Gutenberg, or one made from the file itself for
    /// a book the owner sent.
    pub id: u32,
    /// The files it is in, in order. Several for a novel whose volumes are
    /// kept apart, and none for a book the owner sent.
    pub files: Vec<u32>,
    pub title: String,
    pub author: String,
    /// What the author is looked up under.
    pub surname: String,
    /// Empty for a novel written in English, and for one whose translator
    /// the catalogue does not name.
    pub translator: String,
    /// Where it first came out in parts, and when. Empty when it did not, or
    /// when nothing was found that says so.
    pub printed: String,
    /// The language of the text, for breaking words at the ends of lines.
    pub language: String,
    /// The first and the last words, for those found by them.
    pub marks: Option<(&'static str, &'static str)>,
    pub words: u32,
    /// Whether the words were counted, or worked out from the size of the
    /// file.
    pub counted: bool,
    /// How many thousands of bytes come over.
    pub thousands: u32,
    /// How many parts it makes at each of the lengths in [`LENGTHS`], where
    /// that was worked out beforehand.
    pub parts: Option<[u16; 3]>,
    /// The letters of the kinds it is of. See [`KINDS`].
    pub kinds: String,
    /// The words it opens with.
    pub opening: String,
}

/// The lengths a part can be, in minutes.
pub const LENGTHS: [u16; 3] = [10, 20, 30];

/// The smallest number a book sent by its owner can have. Project Gutenberg
/// is at eighty thousand.
pub const FIRST_SENT: u32 = 1_000_000_000;

/// The kinds the chosen novels are put in.
pub const KINDS: [(char, &str); 10] = [
    ('A', "Adventure and the sea"),
    ('D', "Crime and detection"),
    ('G', "Ghosts and horror"),
    ('L', "Love"),
    ('C', "Comedy"),
    ('S', "Town and country"),
    ('F', "Other worlds"),
    ('H', "History"),
    ('W', "War"),
    ('Y', "For the young"),
];

static KNOWN: LazyLock<Vec<Novel>> = LazyLock::new(|| {
    include_str!("novels.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(known)
        .collect()
});

static CHOSEN: LazyLock<Vec<Novel>> = LazyLock::new(|| {
    let text = unpacked(include_bytes!("chosen.z"));
    let mut novels: Vec<Novel> = text.lines().filter_map(chosen).collect();
    for novel in KNOWN.iter() {
        if let Some(found) = novels.iter_mut().find(|found| found.id == novel.id) {
            let from_list = std::mem::take(found);
            *found = Novel {
                kinds: from_list.kinds,
                opening: from_list.opening,
                surname: from_list.surname,
                ..novel.clone()
            };
        } else {
            novels.push(novel.clone());
        }
    }
    novels
});

/// The novels found by their first and last words.
#[cfg(test)]
pub fn known_by_their_words() -> &'static [Novel] {
    &KNOWN
}

/// The novels chosen for the front, the most often fetched first.
pub fn all() -> &'static [Novel] {
    &CHOSEN
}

/// The chosen novel with this number.
pub fn find(id: u32) -> Option<&'static Novel> {
    CHOSEN.iter().find(|novel| novel.id == id)
}

/// A list packed by `make/catalogue.py`.
pub fn unpacked(packed: &[u8]) -> String {
    let bytes = miniz_oxide::inflate::decompress_to_vec(packed).unwrap_or_default();
    String::from_utf8(bytes).unwrap_or_default()
}

/// How many words there are in so many thousands of bytes of a file from
/// Project Gutenberg, less the licence that takes up nineteen of them.
pub const fn words_in(thousands: u32) -> u32 {
    thousands.saturating_sub(20) * 1_000 / 57 * 10
}

fn known(line: &'static str) -> Option<Novel> {
    let mut fields = line.split('\t');
    let mut text = || fields.next();
    let id = text()?.parse().ok()?;
    let (title, author, translator) = (text()?, text()?, text()?);
    let (printed, language) = (text()?, text()?);
    let marks = (text()?, text()?);
    let words = text()?.parse().ok()?;
    let thousands = text()?.parse().ok()?;
    let mut counts = text()?.split(' ').map(|count| count.parse().ok());
    let mut count = || counts.next().flatten();
    let parts = [count()?, count()?, count()?];
    Some(Novel {
        id,
        files: vec![id],
        title: title.to_owned(),
        author: author.to_owned(),
        surname: author.rsplit(' ').next().unwrap_or(author).to_owned(),
        translator: translator.to_owned(),
        printed: printed.to_owned(),
        language: language.to_owned(),
        marks: Some(marks),
        words,
        counted: true,
        thousands,
        parts: Some(parts),
        ..Novel::default()
    })
}

fn chosen(line: &str) -> Option<Novel> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [files, kinds, words, thousands, title, author, surname, translator, printed, opening] =
        fields[..]
    else {
        return None;
    };
    let files: Vec<u32> = files
        .split('+')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let counted: u32 = words.parse().ok()?;
    let thousands: u32 = thousands.parse().ok()?;
    Some(Novel {
        id: *files.first()?,
        files,
        title: title.to_owned(),
        author: author.to_owned(),
        surname: surname.to_owned(),
        translator: translator.to_owned(),
        printed: printed.to_owned(),
        language: "en".to_owned(),
        words: if counted > 0 {
            counted
        } else {
            words_in(thousands)
        },
        counted: counted > 0,
        thousands,
        kinds: kinds.to_owned(),
        opening: opening.to_owned(),
        ..Novel::default()
    })
}

impl Novel {
    /// How many parts it makes at a length. A novel already on the reader is
    /// counted from its own text instead.
    pub fn parts_at(&self, minutes: u16) -> u16 {
        let known = self.parts.and_then(|parts| {
            let at = LENGTHS.iter().position(|length| *length == minutes)?;
            Some(parts[at])
        });
        known.unwrap_or_else(|| {
            let whole = kobo_classics::minutes(self.words);
            let each = u32::from(minutes.max(1));
            u16::try_from((whole + each / 2) / each).map_or(u16::MAX, |parts| parts.max(1))
        })
    }

    /// Whether it was sent to the reader by its owner.
    pub const fn is_sent(&self) -> bool {
        self.id >= FIRST_SENT
    }

    /// Who wrote it, and who put it into English.
    pub fn by(&self) -> String {
        if self.translator.is_empty() {
            self.author.clone()
        } else {
            format!("{}, translated by {}", self.author, self.translator)
        }
    }

    /// How long the whole of it takes to read.
    pub fn hours(&self) -> String {
        let minutes = kobo_classics::minutes(self.words);
        match (minutes + 30) / 60 {
            0 | 1 if minutes < 50 => format!("{} minutes", minutes.max(1)),
            0 | 1 => "1 hour".to_owned(),
            hours => format!("{hours} hours"),
        }
    }

    /// How much comes over the network, as a size people read.
    pub fn size(&self) -> String {
        if self.thousands < 1_000 {
            format!("{} KB", self.thousands)
        } else {
            let tenths = (self.thousands + 50) / 100;
            format!("{}.{} MB", tenths / 10, tenths % 10)
        }
    }
}

/// The names a novel's text and the map of it are kept under.
pub fn text_name(id: u32) -> String {
    format!("pg{id}.txt")
}

pub fn map_name(id: u32) -> String {
    format!("pg{id}.map")
}

#[cfg(test)]
mod tests {
    use super::{all, find, known_by_their_words, KINDS, LENGTHS};
    use std::collections::HashSet;

    #[test]
    fn every_line_of_the_table_is_a_novel() {
        assert_eq!(known_by_their_words().len(), 12);
        for novel in known_by_their_words() {
            let (opening, closing) = novel.marks.unwrap();
            assert!(!novel.title.is_empty() && !novel.author.is_empty());
            assert!(novel.printed.contains("18") || novel.printed.contains("19"));
            assert!(opening.split(' ').count() >= 4, "{}", novel.title);
            assert!(closing.split(' ').count() >= 3, "{}", novel.title);
            assert!(novel.words > 50_000);
            assert!(novel.parts.unwrap().is_sorted_by(|a, b| a > b));
        }
    }

    #[test]
    fn hundreds_of_novels_are_chosen_and_each_is_of_a_kind() {
        let novels = all();
        assert!(novels.len() >= 700, "{}", novels.len());
        let numbers: HashSet<u32> = novels.iter().map(|novel| novel.id).collect();
        assert_eq!(numbers.len(), novels.len(), "one is there twice");
        for novel in novels {
            assert!(!novel.title.is_empty() && !novel.author.is_empty());
            assert!(!novel.surname.is_empty(), "{}", novel.title);
            assert!(!novel.kinds.is_empty(), "{}", novel.title);
            assert!(
                novel
                    .kinds
                    .chars()
                    .all(|kind| KINDS.iter().any(|known| known.0 == kind)),
                "{}",
                novel.title
            );
        }
        for (kind, name) in KINDS {
            let count = novels
                .iter()
                .filter(|novel| novel.kinds.contains(kind))
                .count();
            assert!(count >= 10, "only {count} of {name}");
        }
    }

    #[test]
    fn the_parts_of_the_table_come_out_near_the_lengths_they_are_for() {
        for novel in known_by_their_words() {
            for (length, parts) in LENGTHS.into_iter().zip(novel.parts.unwrap()) {
                let each = novel.words / 240 / u32::from(parts);
                let length = u32::from(length);
                assert!(
                    each * 10 >= length * 7 && each * 10 <= length * 13,
                    "{} comes to {each} minutes a part at {length}",
                    novel.title
                );
            }
        }
    }

    #[test]
    fn sizes_and_hours_are_written_the_way_people_say_them() {
        let hound = find(2852).unwrap();
        assert_eq!(hound.size(), "388 KB");
        assert_eq!(hound.hours(), "4 hours");
        let crime = find(2554).unwrap();
        assert_eq!(crime.size(), "1.2 MB");
        assert_eq!(
            crime.by(),
            "Fyodor Dostoevsky, translated by Constance Garnett"
        );
        assert!(find(1).is_none());
    }
}
