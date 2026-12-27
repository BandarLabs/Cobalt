//! The pack file: what every part of it looks like, written and read.
//!
//! Nothing here opens a file. The writer hands these functions values and
//! gets bytes, and the reader hands them the bytes of one slice and gets
//! values, so the two sides cannot come to disagree about the layout. The
//! crate's own documentation describes the format as a whole.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The first eight bytes of every pack.
pub const MAGIC: [u8; 8] = *b"COBLIB1\n";
/// The version written, and the only one read.
pub const VERSION: u32 = 1;
/// The fixed header's length.
pub const HEADER: usize = 96;
/// The bytes of the header its checksum covers.
const CHECKED: usize = 80;
/// The largest pack made. The shelf holds 256 MB for one application, and a
/// pack that took all of it would leave no room for a second one.
pub const MAX_PACK: u64 = 200 * 1024 * 1024;
/// How much article text is gathered into one chunk before it is packed.
/// Smaller chunks open faster and pack worse, and this is about where both
/// stop mattering on a slow core.
pub const CHUNK_TARGET: usize = 64 * 1024;
/// The most one article record holds. A longer article is written as several
/// that follow one another, because parsing a page is one uninterrupted piece
/// of work and has to end long before the runtime gives up on it.
pub const MAX_BODY: usize = 160 * 1024;
/// The most one chunk unpacks to.
pub const MAX_CHUNK: usize = CHUNK_TARGET + MAX_BODY + 4096;
/// How much of the title list is packed as one block.
pub const TITLE_BLOCK: usize = 32 * 1024;
/// The most one title block unpacks to.
pub const MAX_TITLE_BLOCK: usize = TITLE_BLOCK + 4096;
/// The most the facts about a pack unpack to.
pub const MAX_META: usize = 64 * 1024;
/// The most the title list's own index unpacks to.
pub const MAX_INDEX: usize = 8 * 1024 * 1024;
/// The most a contents list unpacks to.
pub const MAX_CONTENTS: usize = 4 * 1024 * 1024;
/// The most entries a contents list keeps.
pub const MAX_CONTENTS_ENTRIES: usize = 20_000;
/// The longest title kept, in bytes.
pub const MAX_TITLE: usize = 240;
/// The most index letters a pack carries. A script with thousands of first
/// letters is better served by the search field.
pub const MAX_LETTERS: usize = 48;
/// The length of one article record.
pub const ARTICLE_RECORD: usize = 16;
/// The length of one picture record.
pub const PICTURE_RECORD: usize = 8;
/// The same two, as the offsets in a header are counted.
const ARTICLE_STEP: u32 = 16;
const PICTURE_STEP: u32 = 8;

const DAMAGED: &str = "This file is damaged. Make it again on the computer and send it.";

/// The two kinds of pack. One layout serves both, and only a manual has
/// contents.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Kind {
    /// Articles entered by looking a title up.
    #[default]
    Library,
    /// Pages entered by their contents.
    Manual,
}

impl Kind {
    /// The extension of its files, which is also the kind it is sent as.
    ///
    /// They differ because a file sent under the title and kind of an older
    /// one takes its place: a manual called Python must not remove the
    /// library of that name.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Library => "pack",
            Self::Manual => "manual",
        }
    }

    /// The kind a file with this extension is.
    #[must_use]
    pub fn of_extension(extension: &str) -> Option<Self> {
        [Self::Library, Self::Manual]
            .into_iter()
            .find(|kind| kind.extension() == extension)
    }
}

/// The parts of a pack, in the order the header lists them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Section {
    Meta = 0,
    Articles = 1,
    Chunks = 2,
    Index = 3,
    Contents = 4,
    Pictures = 5,
}

/// Where one part of the file is.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Slice {
    pub offset: u32,
    pub length: u32,
}

impl Slice {
    /// The first byte after this part, when it can be counted at all.
    #[must_use]
    pub const fn end(self) -> Option<u32> {
        self.offset.checked_add(self.length)
    }
}

/// The fixed part at the front of a pack.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub total: u32,
    sections: [Slice; 8],
}

impl Header {
    #[must_use]
    pub const fn new(total: u32, sections: [Slice; 8]) -> Self {
        Self { total, sections }
    }

    #[must_use]
    pub const fn section(&self, section: Section) -> Slice {
        self.sections[section as usize]
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.total.to_le_bytes());
        for section in self.sections {
            out.extend_from_slice(&section.offset.to_le_bytes());
            out.extend_from_slice(&section.length.to_le_bytes());
        }
        let sum = checksum(&out);
        out.extend_from_slice(&sum.to_le_bytes());
        out.resize(HEADER, 0);
        out
    }

    /// Reads the header, given how long the file really is.
    ///
    /// # Errors
    ///
    /// Says what is wrong with the file when it is not a pack, is from a
    /// newer version, was cut short, or names parts outside itself.
    pub fn decode(bytes: &[u8], size: u32) -> Result<Self, String> {
        if bytes.len() < HEADER || bytes[..MAGIC.len()] != MAGIC {
            return Err(
                "This is not a library made by kobo. Make it on the computer and send it.".into(),
            );
        }
        if number(bytes, 8) != Some(VERSION) {
            return Err("This file was made by a newer version of kobo. Update this app.".into());
        }
        if number(bytes, CHECKED) != Some(checksum(&bytes[..CHECKED])) {
            return Err(DAMAGED.into());
        }
        let total = number(bytes, 12).ok_or(DAMAGED)?;
        if total != size {
            return Err(
                "Part of this file is missing. Send it again from the computer.".to_owned(),
            );
        }
        let mut sections = [Slice::default(); 8];
        for (index, section) in sections.iter_mut().enumerate() {
            let slice = Slice {
                offset: number(bytes, 16 + index * 8).ok_or(DAMAGED)?,
                length: number(bytes, 20 + index * 8).ok_or(DAMAGED)?,
            };
            if slice.end().is_none_or(|end| end > total) {
                return Err(DAMAGED.into());
            }
            *section = slice;
        }
        Ok(Self { total, sections })
    }

    /// Whether this is a library or a manual, whatever its file is called.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        if self.section(Section::Contents).length == 0 {
            Kind::Library
        } else {
            Kind::Manual
        }
    }

    /// How many article records there are, continued parts included.
    #[must_use]
    pub fn records(&self) -> u32 {
        self.section(Section::Articles).length / ARTICLE_STEP
    }

    #[must_use]
    pub fn chunks(&self) -> u32 {
        (self.section(Section::Chunks).length / 4).saturating_sub(1)
    }

    #[must_use]
    pub fn pictures(&self) -> u32 {
        self.section(Section::Pictures).length / PICTURE_STEP
    }

    /// Where the record of one article is.
    #[must_use]
    pub fn article(&self, article: u32) -> Option<Slice> {
        (article < self.records()).then(|| Slice {
            offset: self.section(Section::Articles).offset + article * ARTICLE_STEP,
            length: ARTICLE_STEP,
        })
    }

    /// Where the two offsets that bound one chunk are.
    #[must_use]
    pub fn chunk(&self, chunk: u32) -> Option<Slice> {
        (chunk < self.chunks()).then(|| Slice {
            offset: self.section(Section::Chunks).offset + chunk * 4,
            length: 8,
        })
    }

    /// Where the record of one picture is.
    #[must_use]
    pub fn picture(&self, picture: u32) -> Option<Slice> {
        (picture < self.pictures()).then(|| Slice {
            offset: self.section(Section::Pictures).offset + picture * PICTURE_STEP,
            length: PICTURE_STEP,
        })
    }
}

/// One article: which chunk it is in, where in that chunk's text, and the
/// record its text goes on in, when it was too long for one.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Article {
    pub chunk: u32,
    pub start: u32,
    pub length: u32,
    /// Zero when the article ends here. Record zero is never a continuation,
    /// because the continuations are all written after the articles.
    pub next: u32,
}

impl Article {
    #[must_use]
    pub fn encode(self) -> [u8; ARTICLE_RECORD] {
        let mut out = [0; ARTICLE_RECORD];
        for (at, value) in [self.chunk, self.start, self.length, self.next]
            .into_iter()
            .enumerate()
        {
            out[at * 4..at * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        out
    }

    /// # Errors
    ///
    /// Refuses a record that is not whole or claims more than a chunk holds.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let article = Self {
            chunk: number(bytes, 0).ok_or(DAMAGED)?,
            start: number(bytes, 4).ok_or(DAMAGED)?,
            length: number(bytes, 8).ok_or(DAMAGED)?,
            next: number(bytes, 12).ok_or(DAMAGED)?,
        };
        let end = u64::from(article.start) + u64::from(article.length);
        if end > MAX_CHUNK as u64 {
            return Err(DAMAGED.into());
        }
        Ok(article)
    }

    /// Cuts this article's title and page out of its unpacked chunk.
    ///
    /// # Errors
    ///
    /// Refuses a record that points outside the chunk or into the middle of a
    /// character.
    pub fn body(self, chunk: &str) -> Result<(&str, &str), String> {
        let start = self.start as usize;
        let text = chunk
            .get(start..start + self.length as usize)
            .ok_or(DAMAGED)?;
        text.split_once('\n').ok_or_else(|| DAMAGED.to_owned())
    }
}

/// Reads the two offsets that bound a chunk, and says where it is.
///
/// # Errors
///
/// Refuses offsets that run backwards or outside the file.
pub fn chunk_slice(bytes: &[u8], header: &Header) -> Result<Slice, String> {
    let from = number(bytes, 0).ok_or(DAMAGED)?;
    let to = number(bytes, 4).ok_or(DAMAGED)?;
    let length = to.checked_sub(from).ok_or(DAMAGED)?;
    if to > header.total || length as usize > MAX_CHUNK + 1024 {
        return Err(DAMAGED.into());
    }
    Ok(Slice {
        offset: from,
        length,
    })
}

/// Reads where a picture is.
///
/// # Errors
///
/// Refuses a picture outside the file or too large to have been written.
pub fn picture_slice(bytes: &[u8], header: &Header) -> Result<Slice, String> {
    let slice = Slice {
        offset: number(bytes, 0).ok_or(DAMAGED)?,
        length: number(bytes, 4).ok_or(DAMAGED)?,
    };
    if slice.end().is_none_or(|end| end > header.total) || slice.length > 4 * 1024 * 1024 {
        return Err(DAMAGED.into());
    }
    Ok(slice)
}

/// Packs one part. Level 9: the packing happens once, on a fast machine.
#[must_use]
pub fn pack(bytes: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(bytes, 9)
}

/// Unpacks one part as text.
///
/// The stream carries its own checksum, so a part that comes back at all is
/// the part that was written.
///
/// # Errors
///
/// Refuses damaged bytes, bytes that unpack to more than `most`, and
/// anything that is not text.
pub fn unpack(bytes: &[u8], most: usize) -> Result<String, String> {
    let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, most)
        .map_err(|_| DAMAGED.to_owned())?;
    String::from_utf8(out).map_err(|_| DAMAGED.to_owned())
}

/// Reads the little-endian number at `at`.
#[must_use]
pub fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}

/// FNV-1a over the header, enough to notice one that was damaged.
fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |sum, byte| {
        (sum ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

/// What a pack says about itself.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Meta {
    pub title: String,
    pub language: String,
    pub date: String,
    /// Who wrote it, as the source says.
    pub creator: String,
    /// Who put the source file together, as it says.
    pub publisher: String,
    pub licence: String,
    /// The site or folder it was made from.
    pub source: String,
    pub description: String,
    /// How many articles there are, not counting continued parts.
    pub articles: u32,
    /// How many titles can be looked up, other names of an article included.
    pub titles: u32,
    /// The article the source opens on.
    pub front: Option<u32>,
    /// The first letters titles begin with, and where each begins in the
    /// list. Empty when there are too many to show.
    pub letters: Vec<(String, u32)>,
}

impl Meta {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = String::new();
        for (key, value) in [
            ("title", &self.title),
            ("language", &self.language),
            ("date", &self.date),
            ("creator", &self.creator),
            ("publisher", &self.publisher),
            ("licence", &self.licence),
            ("source", &self.source),
            ("description", &self.description),
        ] {
            if !value.is_empty() {
                out.push_str(&format!("{key}\t{}\n", one_line(value)));
            }
        }
        out.push_str(&format!("articles\t{}\n", self.articles));
        out.push_str(&format!("titles\t{}\n", self.titles));
        if let Some(front) = self.front {
            out.push_str(&format!("front\t{front}\n"));
        }
        for (letter, first) in &self.letters {
            out.push_str(&format!("letter\t{letter}\t{first}\n"));
        }
        out.into_bytes()
    }

    /// Reads the facts back. A key this version does not know is passed over,
    /// so a later one can say more without breaking the reader.
    ///
    /// # Errors
    ///
    /// Refuses facts with no title or with counts that are not numbers.
    pub fn decode(text: &str) -> Result<Self, String> {
        let mut meta = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('\t') else {
                continue;
            };
            let count = || value.parse::<u32>().map_err(|_| DAMAGED.to_owned());
            match key {
                "title" => value.clone_into(&mut meta.title),
                "language" => value.clone_into(&mut meta.language),
                "date" => value.clone_into(&mut meta.date),
                "creator" => value.clone_into(&mut meta.creator),
                "publisher" => value.clone_into(&mut meta.publisher),
                "licence" => value.clone_into(&mut meta.licence),
                "source" => value.clone_into(&mut meta.source),
                "description" => value.clone_into(&mut meta.description),
                "articles" => meta.articles = count()?,
                "titles" => meta.titles = count()?,
                "front" => meta.front = Some(count()?),
                "letter" if meta.letters.len() < MAX_LETTERS => {
                    let (letter, first) = value.split_once('\t').ok_or(DAMAGED)?;
                    let first = first.parse().map_err(|_| DAMAGED.to_owned())?;
                    meta.letters.push((letter.to_owned(), first));
                }
                _ => {}
            }
        }
        if meta.title.is_empty() {
            return Err(DAMAGED.into());
        }
        Ok(meta)
    }
}

/// One title that can be looked up.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Title {
    pub article: u32,
    /// The heading inside the article this title names, or nothing.
    pub fragment: String,
    /// The article a heading belongs to, or the article another name leads
    /// to. Shown under the title.
    pub context: String,
    pub title: String,
}

impl Title {
    pub fn write(&self, out: &mut String) {
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            self.article,
            one_line(&self.fragment),
            clipped(&one_line(&self.context)),
            clipped(&one_line(&self.title)),
        ));
    }

    fn read(line: &str) -> Option<Self> {
        let mut parts = line.splitn(4, '\t');
        Some(Self {
            article: parts.next()?.parse().ok()?,
            fragment: parts.next()?.to_owned(),
            context: parts.next()?.to_owned(),
            title: parts.next()?.to_owned(),
        })
    }
}

/// Reads one block of the title list.
///
/// # Errors
///
/// Refuses a block with a line that is not a title.
pub fn titles(text: &str) -> Result<Vec<Title>, String> {
    text.lines()
        .map(|line| Title::read(line).ok_or_else(|| DAMAGED.to_owned()))
        .collect()
}

/// One block of the title list, as the index over them knows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Block {
    pub slice: Slice,
    /// The place in the whole list of this block's first title.
    pub first: u32,
    /// What the first title is sorted under.
    pub key: String,
}

#[must_use]
pub fn encode_index(blocks: &[Block]) -> Vec<u8> {
    let mut out = String::new();
    for block in blocks {
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            block.slice.offset, block.slice.length, block.first, block.key
        ));
    }
    out.into_bytes()
}

/// # Errors
///
/// Refuses an index whose blocks are out of order or outside the file.
pub fn decode_index(text: &str, header: &Header) -> Result<Vec<Block>, String> {
    let mut blocks: Vec<Block> = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(4, '\t');
        let mut count = || parts.next().and_then(|part| part.parse::<u32>().ok());
        let (offset, length, first) = (
            count().ok_or(DAMAGED)?,
            count().ok_or(DAMAGED)?,
            count().ok_or(DAMAGED)?,
        );
        let slice = Slice { offset, length };
        let ordered = blocks.last().is_none_or(|last| last.first < first);
        if !ordered
            || slice.end().is_none_or(|end| end > header.total)
            || length as usize > MAX_TITLE_BLOCK + 1024
        {
            return Err(DAMAGED.into());
        }
        blocks.push(Block {
            slice,
            first,
            key: parts.next().unwrap_or_default().to_owned(),
        });
    }
    Ok(blocks)
}

/// One line of a manual's contents.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Entry {
    pub depth: u8,
    /// The article it opens. A part of a manual that is only a name over the
    /// pages under it opens nothing.
    pub article: Option<u32>,
    pub fragment: String,
    pub title: String,
}

#[must_use]
pub fn encode_contents(entries: &[Entry]) -> Vec<u8> {
    let mut out = String::new();
    for entry in entries.iter().take(MAX_CONTENTS_ENTRIES) {
        let article = entry
            .article
            .map_or_else(String::new, |article| article.to_string());
        out.push_str(&format!(
            "{}\t{article}\t{}\t{}\n",
            entry.depth,
            one_line(&entry.fragment),
            clipped(&one_line(&entry.title)),
        ));
    }
    out.into_bytes()
}

/// # Errors
///
/// Refuses contents with a line that is not an entry.
pub fn decode_contents(text: &str) -> Result<Vec<Entry>, String> {
    text.lines()
        .take(MAX_CONTENTS_ENTRIES)
        .map(|line| -> Result<Entry, String> {
            let mut parts = line.splitn(4, '\t');
            let depth = parts.next().and_then(|part| part.parse().ok());
            let article = parts.next().ok_or(DAMAGED)?;
            Ok(Entry {
                depth: depth.ok_or(DAMAGED)?,
                article: if article.is_empty() {
                    None
                } else {
                    Some(article.parse().map_err(|_| DAMAGED.to_owned())?)
                },
                fragment: parts.next().ok_or(DAMAGED)?.to_owned(),
                title: parts.next().ok_or(DAMAGED)?.to_owned(),
            })
        })
        .collect()
}

/// Where a link inside a pack leads: `@12` or `@12#knots`.
#[must_use]
pub fn link_target(target: &str) -> Option<(u32, &str)> {
    let rest = target.strip_prefix('@')?;
    let (article, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    Some((article.parse().ok()?, fragment))
}

/// What a title is sorted and looked up under: small letters, no accents, no
/// apostrophes, and a single space for any other mark.
///
/// The computer sorts by this and the reader searches by it, so changing it
/// changes the format.
#[must_use]
pub fn fold(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut space = false;
    let mut push = |out: &mut String, letters: &str| {
        if letters == " " {
            // Held back until a letter follows, so that marks beside each
            // other leave one space and those at the end leave none.
            space = true;
            return;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push_str(letters);
    };
    for character in title.chars() {
        match character {
            'a'..='z' | '0'..='9' => push(&mut out, character.encode_utf8(&mut [0; 4])),
            'A'..='Z' => push(
                &mut out,
                character.to_ascii_lowercase().encode_utf8(&mut [0; 4]),
            ),
            '\'' | '`' | '\u{2018}' | '\u{2019}' | '\u{2bc}' | '\u{300}'..='\u{36f}' => {}
            _ if character.is_ascii() => push(&mut out, " "),
            _ => {
                if let Some(plain) = plain_letters().get(&character) {
                    push(&mut out, plain);
                } else if character.is_alphanumeric() {
                    for lower in character.to_lowercase() {
                        push(&mut out, lower.encode_utf8(&mut [0; 4]));
                    }
                } else {
                    push(&mut out, " ");
                }
            }
        }
    }
    if out.is_empty() {
        // A title made of marks alone, such as "=", still has to sort
        // somewhere and be found when it is typed whole.
        return title.trim().to_lowercase();
    }
    out
}

/// The heading a title is listed under in the letters.
#[must_use]
pub fn letter(key: &str) -> String {
    match key.chars().next() {
        Some(first) if first.is_alphabetic() => first.to_uppercase().collect(),
        _ => "#".to_owned(),
    }
}

fn plain_letters() -> &'static HashMap<char, &'static str> {
    static LETTERS: OnceLock<HashMap<char, &'static str>> = OnceLock::new();
    LETTERS.get_or_init(|| {
        include_str!("folds.txt")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once(' '))
            .flat_map(|(plain, accented)| accented.chars().map(move |character| (character, plain)))
            .collect()
    })
}

/// Words with every run of white space as one space, so that no value can
/// hold the tab or line break that ends it.
#[must_use]
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A title cut to what a pack keeps, at a whole character.
#[must_use]
pub fn clipped(text: &str) -> &str {
    if text.len() <= MAX_TITLE {
        return text;
    }
    let end = (0..=MAX_TITLE)
        .rev()
        .find(|at| text.is_char_boundary(*at))
        .unwrap_or(0);
    text[..end].trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_reads_back_as_it_was_written() {
        let mut sections = [Slice::default(); 8];
        sections[1] = Slice {
            offset: 96,
            length: 32,
        };
        let header = Header::new(200, sections);
        let read = Header::decode(&header.encode(), 200).expect("it is a header");
        assert_eq!(read, header);
        assert_eq!(read.records(), 2);
        assert_eq!(read.article(1).map(|slice| slice.offset), Some(112));
        assert_eq!(read.article(2), None);
    }

    #[test]
    fn a_header_that_was_damaged_or_cut_short_is_refused() {
        let header = Header::new(96, [Slice::default(); 8]).encode();
        assert!(Header::decode(&header[..40], 96).is_err());
        assert!(Header::decode(b"not a pack", 10).is_err());
        assert!(Header::decode(&header, 95).is_err_and(|error| error.contains("missing")));
        let mut flipped = header.clone();
        flipped[20] ^= 1;
        assert!(Header::decode(&flipped, 96).is_err_and(|error| error.contains("damaged")));
        let mut newer = header;
        newer[8] = 9;
        assert!(Header::decode(&newer, 96).is_err_and(|error| error.contains("newer")));
    }

    #[test]
    fn a_section_outside_the_file_is_refused() {
        let mut sections = [Slice::default(); 8];
        sections[2] = Slice {
            offset: u32::MAX,
            length: 8,
        };
        assert!(Header::decode(&Header::new(96, sections).encode(), 96).is_err());
    }

    #[test]
    fn titles_are_looked_up_without_case_accents_or_marks() {
        assert_eq!(fold("Éric's  Über-Café (film)"), "erics uber cafe film");
        assert_eq!(fold("Ægir"), "aegir");
        assert_eq!(fold("e\u{301}tude"), "etude");
        assert_eq!(fold("  Москва "), "москва");
        assert_eq!(fold("="), "=");
        assert_eq!(letter("etude"), "E");
        assert_eq!(letter("7 wonders"), "#");
    }

    #[test]
    fn an_article_is_cut_out_of_its_chunk() {
        let article = Article {
            chunk: 3,
            start: 4,
            length: 9,
            next: 0,
        };
        let read = Article::decode(&article.encode()).expect("it is a record");
        assert_eq!(read, article);
        assert_eq!(read.body("xxxxÉt\n<p>é"), Ok(("Ét", "<p>é")));
        assert!(read.body("xxxx").is_err());
    }

    #[test]
    fn facts_titles_and_contents_read_back() {
        let meta = Meta {
            title: "Knots".into(),
            licence: "CC BY-SA 4.0".into(),
            articles: 2,
            titles: 3,
            front: Some(1),
            letters: vec![("#".into(), 0), ("A".into(), 1)],
            ..Meta::default()
        };
        let text = String::from_utf8(meta.encode()).expect("facts are text");
        assert_eq!(Meta::decode(&text), Ok(meta));
        assert!(Meta::decode("articles\t2\n").is_err());

        let title = Title {
            article: 7,
            fragment: "uses".into(),
            context: "Bowline".into(),
            title: "Uses".into(),
        };
        let mut line = String::new();
        title.write(&mut line);
        assert_eq!(titles(&line), Ok(vec![title]));
        assert!(titles("seven\tuses\n").is_err());

        let entries = vec![
            Entry {
                depth: 0,
                article: None,
                fragment: String::new(),
                title: "Part one".into(),
            },
            Entry {
                depth: 1,
                article: Some(4),
                fragment: "top".into(),
                title: "A\tpage".into(),
            },
        ];
        let text = String::from_utf8(encode_contents(&entries)).expect("contents are text");
        let read = decode_contents(&text).expect("they read back");
        assert_eq!(read[0], entries[0]);
        assert_eq!(read[1].title, "A page");
    }

    #[test]
    fn links_inside_a_pack_name_an_article_and_a_heading() {
        assert_eq!(link_target("@12"), Some((12, "")));
        assert_eq!(link_target("@12#on use"), Some((12, "on use")));
        assert_eq!(link_target("https://example.org"), None);
        assert_eq!(link_target("@twelve"), None);
    }

    #[test]
    fn a_long_title_is_cut_at_a_whole_character() {
        let title = "é".repeat(200);
        assert_eq!(clipped(&title).len(), MAX_TITLE);
    }
}
