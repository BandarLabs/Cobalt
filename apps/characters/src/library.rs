//! The novels the app comes with, packed.
//!
//! There are about a thousand lists, which unpacked would be more than the
//! reader should hold, so each is a block of its own and only the ones being
//! read are opened. The table at the front has what finding a novel needs: its
//! title, its author and how many chapters it has, best known first.
//! `make/pack.py` writes the file.

use crate::cast::{folded, read, Cast};
use std::fmt;

/// The bundled novels.
pub const BYTES: &[u8] = include_bytes!("../data/novels.bin");

const MAGIC: &[u8] = b"COBCAST1";
/// The most the table may unpack to, and the most one list may. The real ones
/// are far smaller; a damaged length must not be able to ask for more.
const TABLE_LIMIT: usize = 1024 * 1024;
const LIST_LIMIT: usize = 256 * 1024;

/// A novel as the table lists it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Novel {
    pub id: String,
    pub title: String,
    pub author: String,
    /// The author's name as it is looked up: "Austen, Jane".
    pub filed: String,
    /// Nought for a novel that is not divided into chapters.
    pub chapters: u16,
    at: usize,
    packed: usize,
}

/// Somebody who wrote some of them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Author {
    pub filed: String,
    pub novels: usize,
}

/// The file could not be read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Damaged;

impl fmt::Display for Damaged {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the novels in the app are damaged")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    /// Best known first.
    pub novels: Vec<Novel>,
    blocks: &'static [u8],
}

fn number(bytes: &[u8], at: usize) -> Option<usize> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes(four.try_into().ok()?)).ok()
}

fn unpacked(bytes: &[u8], most: usize) -> Option<String> {
    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(bytes, most).ok()?;
    String::from_utf8(raw).ok()
}

impl Library {
    /// The novels this app was built with.
    ///
    /// # Errors
    ///
    /// Only when the file is not whole.
    pub fn bundled() -> Result<Self, Damaged> {
        Self::open(BYTES)
    }

    /// Reads the table. Every length in it is checked here, so opening a list
    /// later cannot reach outside the file.
    pub fn open(bytes: &'static [u8]) -> Result<Self, Damaged> {
        Self::read_table(bytes).ok_or(Damaged)
    }

    fn read_table(bytes: &'static [u8]) -> Option<Self> {
        let rest = bytes.strip_prefix(MAGIC)?;
        let length = number(rest, 0)?;
        let table = unpacked(rest.get(4..4usize.checked_add(length)?)?, TABLE_LIMIT)?;
        let blocks = rest.get(4 + length..)?;
        let mut novels = Vec::new();
        let mut at = 0_usize;
        for line in table.lines() {
            let mut fields = line.split('\t').map(str::to_owned);
            let mut field = || fields.next();
            let novel = Novel {
                id: field()?,
                title: field()?,
                author: field()?,
                filed: field()?,
                chapters: field()?.parse().ok()?,
                at,
                packed: field()?.parse().ok()?,
            };
            at = at.checked_add(novel.packed)?;
            novels.push(novel);
        }
        (at <= blocks.len() && !novels.is_empty()).then_some(Self { novels, blocks })
    }

    pub fn novel(&self, id: &str) -> Option<&Novel> {
        self.novels.iter().find(|novel| novel.id == id)
    }

    /// The whole list of one novel.
    pub fn list(&self, id: &str) -> Option<Cast> {
        let novel = self.novel(id)?;
        let packed = self.blocks.get(novel.at..novel.at + novel.packed)?;
        read(&unpacked(packed, LIST_LIMIT)?).ok()
    }

    /// The novels with these words in the title or the author's name. The
    /// ones that begin with them come first, and the best known before the
    /// rest.
    pub fn search(&self, words: &str) -> Vec<&Novel> {
        let words = folded(words.trim());
        if words.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(u8, &Novel)> = self
            .novels
            .iter()
            .filter_map(|novel| {
                let title = folded(&novel.title);
                let begins = |text: &str| text.split(' ').any(|word| word.starts_with(&words));
                let rank = if title == words || filed_title(&novel.title).starts_with(&words) {
                    0
                } else if folded(&novel.filed).starts_with(&words) {
                    1
                } else if begins(&title) || begins(&folded(&novel.author)) {
                    2
                } else if title.contains(&words)
                    || folded(&novel.author).contains(&words)
                    || folded(&novel.filed).contains(&words)
                {
                    3
                } else {
                    return None;
                };
                Some((rank, novel))
            })
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, novel)| novel).collect()
    }

    /// Everybody who wrote one of them, by surname.
    pub fn authors(&self) -> Vec<Author> {
        let mut filed: Vec<&str> = self
            .novels
            .iter()
            .map(|novel| novel.filed.as_str())
            .collect();
        filed.sort_by_cached_key(|name| folded(name));
        let mut authors: Vec<Author> = Vec::new();
        for name in filed {
            match authors.last_mut() {
                Some(last) if last.filed == name => last.novels += 1,
                _ => authors.push(Author {
                    filed: name.to_owned(),
                    novels: 1,
                }),
            }
        }
        authors
    }

    /// One author's novels, best known first.
    pub fn by(&self, filed: &str) -> Vec<&Novel> {
        self.novels
            .iter()
            .filter(|novel| novel.filed == filed)
            .collect()
    }

    /// All of them by title.
    pub fn by_title(&self) -> Vec<&Novel> {
        let mut novels: Vec<&Novel> = self.novels.iter().collect();
        novels.sort_by_cached_key(|novel| filed_title(&novel.title));
        novels
    }
}

/// A title is filed without its article.
pub fn filed_title(title: &str) -> String {
    let title = folded(title);
    ["the ", "a ", "an "]
        .iter()
        .find_map(|article| title.strip_prefix(article))
        .unwrap_or(&title)
        .to_owned()
}

/// The letter something is filed under, or nothing for a number.
pub fn letter(filed: &str) -> Option<char> {
    folded(filed)
        .chars()
        .find(|letter| letter.is_alphanumeric())
        .filter(char::is_ascii_alphabetic)
        .map(|letter| letter.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_novel_in_the_app_opens_and_has_people_in_it() {
        let library = Library::bundled().expect("a whole file");
        assert!(library.novels.len() >= 600, "{}", library.novels.len());
        for novel in &library.novels {
            let list = library.list(&novel.id).expect("a list");
            // Fewer are listed only where somebody read the novel and wrote
            // who is in it, which shows in every person being described.
            let end = list.last_chapter();
            let written = list
                .people
                .iter()
                .all(|person| person.known(end).is_some_and(|known| known.about.is_some()));
            assert!(list.people.len() >= 5 || written, "{}", novel.title);
            if novel.id.starts_with("pg") {
                assert_eq!(list.title, novel.title);
                assert_eq!(list.author, novel.author);
                let chapters = if list.tenths { 0 } else { list.last_chapter() };
                assert_eq!(chapters, novel.chapters);
            }
            assert!(kobo_sdk::is_valid_key(&crate::books::record_key(&novel.id)));
        }
        let mut ids: Vec<&str> = library.novels.iter().map(|novel| &*novel.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), library.novels.len(), "every id is its own");
    }

    #[test]
    fn famous_novels_with_few_names_are_here_with_people_called_by_what_they_are() {
        let library = Library::bundled().expect("a whole file");
        for (id, name, chapter) in [
            ("pg289", "The Mole", 1),
            ("pg219", "The harlequin", 2),
            ("pg521", "Friday", 14),
            ("pg35", "The Time Traveller", 1),
            ("pg36", "The curate", 13),
            ("pg73", "The youth", 1),
        ] {
            let list = library.list(id).expect("a list");
            let person = list
                .people
                .iter()
                .find(|person| person.key() == name)
                .expect(name);
            assert!(
                person.known(chapter - 1).is_none(),
                "{name} is met too soon"
            );
            assert!(person
                .known(chapter)
                .is_some_and(|known| known.about.is_some()));
        }
    }

    #[test]
    fn nobody_in_any_novel_is_known_from_a_sentence_later_than_the_reader_is() {
        let library = Library::bundled().expect("a whole file");
        for novel in &library.novels {
            let list = library.list(&novel.id).expect("a list");
            let end = list.last_chapter();
            for read in [0, 1, end / 4, end / 2, end] {
                for person in &list.people {
                    let Some(known) = person.known(read) else {
                        continue;
                    };
                    assert!(known.met <= read && read > 0);
                    assert!(known.quotes.iter().all(|(chapter, _)| *chapter <= read));
                    assert!(known.seen.len() <= usize::from(read));
                }
            }
        }
    }

    #[test]
    fn a_novel_is_found_by_its_title_its_author_and_a_part_of_either() {
        let library = Library::bundled().expect("a whole file");
        let first = |words: &str| library.search(words).first().map(|novel| &*novel.title);
        assert_eq!(first("emma"), Some("Emma"));
        assert_eq!(first("Les Miser"), Some("Les Mis\u{e9}rables"));
        assert!(library.search("bronte").len() >= 3);
        assert!(library.search("jane austen").len() >= 5);
        assert!(library.search("  ").is_empty());
        assert!(library.search("zzyzx").is_empty());
    }

    #[test]
    fn a_damaged_file_is_refused_whole() {
        for damaged in [
            &b""[..],
            b"COBCAST1",
            b"COBCAST1\xff\xff\xff\xff",
            b"COBCAST1\x04\x00\x00\x00abcd",
            &BYTES[..BYTES.len() / 2],
        ] {
            assert_eq!(Library::open(damaged).err(), Some(Damaged));
        }
    }

    #[test]
    fn titles_are_filed_without_the_article_and_names_by_their_letter() {
        assert_eq!(filed_title("The Idiot"), "idiot");
        assert_eq!(letter("\u{c9}mile"), Some('E'));
        assert_eq!(letter("813"), None);
    }
}
