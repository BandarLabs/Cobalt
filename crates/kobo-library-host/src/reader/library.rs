//! One pack that is open, and as much of it as is in memory.

use super::files::Source;
use crate::pack::{Block, Entry, Header, Kind, Meta, Title};
use kobo_inbox::Sent;

/// How many blocks of titles are kept. A page of a list spans two at most,
/// and one more is the page before or after it.
const KEPT_BLOCKS: usize = 3;

/// A pack on the shelf that can be opened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Shelved {
    pub title: String,
    pub kind: Kind,
    pub source: Source,
}

impl Shelved {
    pub(crate) fn kept_as(&self) -> String {
        self.kind.kept_as(&self.title)
    }
}

/// The packs that are really there: those on the list a computer wrote whose
/// files arrived whole.
pub(crate) fn shelved(sent: &[Sent], files: &[(String, u32)]) -> Vec<Shelved> {
    sent.iter()
        .filter_map(|sent| {
            let kind = Kind::of_extension(&sent.kind)?;
            let (name, size) = files.iter().find(|(name, _)| *name == sent.file)?;
            Some(Shelved {
                title: sent.title.clone(),
                kind,
                source: Source::Shelf(name.clone(), *size),
            })
        })
        .collect()
}

pub(crate) struct Library {
    pub source: Source,
    pub header: Header,
    pub meta: Meta,
    pub index: Vec<Block>,
    pub contents: Vec<Entry>,
    /// The last chunk of articles unpacked, because the next page of a manual
    /// is usually in it, and so is the same page at another text size.
    pub chunk: Option<(u32, String)>,
    titles: Vec<(usize, Vec<Title>)>,
}

impl Library {
    pub(crate) fn new(
        source: Source,
        header: Header,
        meta: Meta,
        index: Vec<Block>,
        contents: Vec<Entry>,
    ) -> Self {
        Self {
            source,
            header,
            meta,
            index,
            contents,
            chunk: None,
            titles: Vec::new(),
        }
    }

    pub(crate) const fn kind(&self) -> Kind {
        self.header.kind()
    }

    pub(crate) fn kept_as(&self) -> String {
        self.kind().kept_as(&self.meta.title)
    }

    /// The block that holds the title at `place` in the whole list.
    fn block_of(&self, place: u32) -> Option<usize> {
        self.index
            .partition_point(|block| block.first <= place)
            .checked_sub(1)
    }

    pub(crate) fn title(&self, place: u32) -> Option<&Title> {
        if place >= self.meta.titles {
            return None;
        }
        let at = self.block_of(place)?;
        let first = self.index.get(at)?.first;
        let (_, titles) = self.titles.iter().find(|(block, _)| *block == at)?;
        titles.get((place - first) as usize)
    }

    /// The first block between two places that is not in memory.
    pub(crate) fn missing(&self, from: u32, to: u32) -> Option<usize> {
        let last = self.meta.titles.checked_sub(1)?;
        let from = self.block_of(from.min(last))?;
        let to = self.block_of(to.min(last))?;
        (from..=to).find(|block| !self.holds(*block))
    }

    pub(crate) fn holds(&self, block: usize) -> bool {
        self.titles.iter().any(|(held, _)| *held == block)
    }

    pub(crate) fn keep(&mut self, block: usize, titles: Vec<Title>) {
        self.titles.retain(|(held, _)| *held != block);
        self.titles.insert(0, (block, titles));
        self.titles.truncate(KEPT_BLOCKS);
    }

    /// The block to look in for the first title at or after `key`.
    pub(crate) fn block_for(&self, key: &str) -> usize {
        self.index
            .partition_point(|block| block.key.as_str() < key)
            .saturating_sub(1)
    }

    /// The place of the first title at or after `key`, once the block
    /// [`Self::block_for`] names is in memory.
    pub(crate) fn place_for(&self, key: &str) -> u32 {
        let block = self.block_for(key);
        let first = self.index.get(block).map_or(0, |block| block.first);
        let before =
            self.titles
                .iter()
                .find(|(held, _)| *held == block)
                .map_or(0, |(_, titles)| {
                    titles.partition_point(|title| crate::pack::fold(&title.title).as_str() < key)
                });
        first.saturating_add(u32::try_from(before).unwrap_or(u32::MAX))
    }

    /// The entries of the contents directly under `parent`, or the first
    /// level of all.
    pub(crate) fn under(&self, parent: Option<usize>) -> Vec<usize> {
        let (start, floor) = match parent {
            Some(at) => match self.contents.get(at) {
                Some(entry) => (at + 1, Some(entry.depth)),
                None => return Vec::new(),
            },
            None => (0, None),
        };
        let mut level = u8::MAX;
        let mut out = Vec::new();
        for (at, entry) in self.contents.iter().enumerate().skip(start) {
            if floor.is_some_and(|floor| entry.depth <= floor) {
                break;
            }
            // A level may be skipped on the way down, never on the way up.
            if entry.depth <= level {
                level = entry.depth;
                out.push(at);
            }
        }
        out
    }

    pub(crate) fn has_under(&self, at: usize) -> bool {
        match (self.contents.get(at), self.contents.get(at + 1)) {
            (Some(entry), Some(next)) => next.depth > entry.depth,
            _ => false,
        }
    }

    /// The entry of the contents that `at` is under.
    pub(crate) fn parent(&self, at: usize) -> Option<usize> {
        let depth = self.contents.get(at)?.depth;
        self.contents[..at]
            .iter()
            .rposition(|entry| entry.depth < depth)
    }

    /// The page after `article` in the order of the contents, or before it.
    ///
    /// Entries that are only a heading in the same page are passed over: the
    /// page they are in has just been read.
    pub(crate) fn beside(&self, article: u32, forward: bool) -> Option<u32> {
        let first = self
            .contents
            .iter()
            .position(|entry| entry.article == Some(article))?;
        if forward {
            self.contents[first..]
                .iter()
                .filter_map(|entry| entry.article)
                .find(|next| *next != article)
        } else {
            self.contents[..first]
                .iter()
                .rev()
                .filter_map(|entry| entry.article)
                .find(|next| *next != article)
        }
    }
}

/// Whether a title has a word that begins with `query`, which is already
/// folded.
pub(crate) fn has_word(title: &str, query: &str) -> bool {
    let title = crate::pack::fold(title);
    title
        .match_indices(query)
        .any(|(at, _)| at == 0 || title[..at].ends_with(' '))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{fold, Slice};

    fn library(titles: &[&[&str]], contents: &[(u8, Option<u32>)]) -> Library {
        let mut first = 0;
        let index = titles
            .iter()
            .map(|block| {
                let made = Block {
                    slice: Slice::default(),
                    first,
                    key: fold(block[0]),
                };
                first += u32::try_from(block.len()).expect("it is short");
                made
            })
            .collect();
        let contents = contents
            .iter()
            .map(|(depth, article)| Entry {
                depth: *depth,
                article: *article,
                ..Entry::default()
            })
            .collect();
        let meta = Meta {
            titles: first,
            ..Meta::default()
        };
        Library::new(
            Source::Built(&[]),
            Header::new(96, [Slice::default(); 8]),
            meta,
            index,
            contents,
        )
    }

    fn hold(library: &mut Library, block: usize, titles: &[&str]) {
        let titles = titles
            .iter()
            .map(|title| Title {
                title: (*title).to_owned(),
                ..Title::default()
            })
            .collect();
        library.keep(block, titles);
    }

    #[test]
    fn a_title_is_found_across_the_edge_of_two_blocks() {
        let blocks: [&[&str]; 3] = [&["Anchor", "Bend"], &["Bend", "Bowline"], &["Knot"]];
        let mut library = library(&blocks, &[]);
        assert_eq!(library.missing(0, 9), Some(0));
        assert_eq!(library.block_for("bend"), 0, "the first of two the same");
        hold(&mut library, 0, blocks[0]);
        assert_eq!(library.place_for("bend"), 1);
        assert_eq!(library.missing(1, 2), Some(1));
        hold(&mut library, 1, blocks[1]);
        assert_eq!(library.missing(0, 3), None);
        assert_eq!(
            library.title(3).map(|title| title.title.as_str()),
            Some("Bowline")
        );
        assert_eq!(library.title(4), None, "that block is not in memory");
        assert_eq!(library.title(5), None, "there is no such title");
        assert_eq!(library.block_for("c"), 1);
        assert_eq!(library.place_for("c"), 4, "the first of the next block");
        assert_eq!(library.block_for(""), 0);
    }

    #[test]
    fn the_contents_are_walked_a_level_at_a_time() {
        let library = library(
            &[&["A"]],
            &[
                (0, Some(0)),
                (0, None),
                (1, Some(1)),
                (3, Some(2)),
                (1, Some(3)),
                (0, Some(4)),
            ],
        );
        assert_eq!(library.under(None), [0, 1, 5]);
        assert_eq!(library.under(Some(1)), [2, 4]);
        assert_eq!(library.under(Some(2)), [3]);
        assert!(library.under(Some(5)).is_empty() && library.under(Some(99)).is_empty());
        assert!(library.has_under(1) && !library.has_under(4) && !library.has_under(5));
        assert_eq!(library.parent(3), Some(2));
        assert_eq!(library.parent(2), Some(1));
        assert_eq!(library.parent(0), None);
        assert_eq!(
            library.beside(0, true),
            Some(1),
            "a name alone is passed over"
        );
        assert_eq!(library.beside(4, true), None);
        assert_eq!(library.beside(4, false), Some(3));
        assert_eq!(library.beside(9, true), None);
    }

    #[test]
    fn a_word_inside_a_title_is_found_from_its_beginning() {
        assert!(has_word("Double fisherman's knot", "fish"));
        assert!(has_word("Knot", "knot"));
        assert!(!has_word("Unknotting problem", "knot"));
        assert!(has_word("Unknotting a knot", "knot"));
    }

    #[test]
    fn only_packs_that_arrived_are_listed() {
        let sent = |file: &str, kind: &str| Sent {
            file: file.to_owned(),
            title: "T".to_owned(),
            kind: kind.to_owned(),
            bytes: 5,
            sha256: String::new(),
        };
        let listed = shelved(
            &[
                sent("a.pack", "pack"),
                sent("b.pack", "pack"),
                sent("c.txt", "txt"),
                sent("d.manual", "manual"),
            ],
            &[
                ("a.pack".to_owned(), 5),
                ("c.txt".to_owned(), 5),
                ("d.manual".to_owned(), 5),
            ],
        );
        let kinds: Vec<Kind> = listed.iter().map(|pack| pack.kind).collect();
        assert_eq!(kinds, [Kind::Library, Kind::Manual]);
        assert_eq!(listed[0].source, Source::Shelf("a.pack".to_owned(), 5));
        assert_ne!(
            listed[0].kept_as(),
            listed[1].kept_as(),
            "the same title is not the same book"
        );
    }
}
