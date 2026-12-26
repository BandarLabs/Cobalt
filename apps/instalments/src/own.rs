//! A book the owner sent, an EPUB or a text file, put into the same form as
//! one from Project Gutenberg.
//!
//! A text file goes through the same rules as a file from there. An EPUB
//! says itself where its chapters are, in its headings and its list of
//! contents, so nothing has to be guessed.

use crate::novels::{Novel, FIRST_SENT};
use crate::whole::{self, clean, front_matter, keep, Refused, Whole};
use kobo_classics::typeset::typeset;
use kobo_classics::Kind;
use kobo_doc::Document;
use std::collections::BTreeMap;

/// The kinds of file that can be sent.
pub const KINDS: [&str; 2] = ["epub", "txt"];

/// How many words after a heading make it the start of something and not a
/// line of a title page.
const A_BEGINNING: usize = 150;

/// The number a sent book is known by, from the digest of its file. The same
/// file sent twice is then the same book.
pub fn number(sha256: &str) -> u32 {
    let digits = sha256.get(..7).unwrap_or("0");
    FIRST_SENT + u32::from_str_radix(digits, 16).unwrap_or(0)
}

/// Reads a sent file.
///
/// # Errors
///
/// The words to put in front of the owner when there is no book in it.
pub fn read(id: u32, name: &str, kind: &str, bytes: &[u8]) -> Result<(Novel, Whole), &'static str> {
    let (whole, title, author, language) = if kind == "epub" {
        let document = kobo_doc::read("book.epub", bytes)
            .map_err(|_| "is not an EPUB this reader can open. It may be locked to one shop.")?;
        let whole = keep(&blocks_of(&document));
        (whole, document.title, document.author, document.language)
    } else {
        let text = decoded(bytes);
        let title = named_in(&text, "Title:");
        let known = title.clone().unwrap_or_else(|| name.to_owned());
        let whole = clean(std::slice::from_ref(&text), &known);
        (whole, title, named_in(&text, "Author:"), None)
    };
    let whole = whole.map_err(|refused| match refused {
        Refused::Copyright => {
            "came from Project Gutenberg and is marked as under copyright there, so it was not \
             kept."
        }
        Refused::TooShort => "has too few words in it to be read in parts.",
    })?;
    let clear = |text: Option<String>| {
        text.map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|text| !text.is_empty())
    };
    let language = language.unwrap_or_default();
    let novel = Novel {
        id,
        title: clear(title).unwrap_or_else(|| name.replace('_', " ")),
        author: clear(author).unwrap_or_default(),
        language: language.split(['-', '_']).next().unwrap_or("").to_owned(),
        words: whole.map.words(),
        counted: true,
        opening: whole::opening(&whole.text),
        ..Novel::default()
    };
    Ok((novel, whole))
}

/// Text in UTF-8, or in the older Western encoding when it is not that.
fn decoded(bytes: &[u8]) -> String {
    let text = std::str::from_utf8(bytes).map_or_else(
        |_| bytes.iter().map(|byte| western(*byte)).collect(),
        str::to_owned,
    );
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// The marks that the older encoding has where Unicode has controls. The
/// rest of it is the same as Unicode.
fn western(byte: u8) -> char {
    match byte {
        0x85 => '\u{2026}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201c}',
        0x94 => '\u{201d}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x80..=0x9f => ' ',
        other => char::from(other),
    }
}

/// What a file from Project Gutenberg says in its first lines.
fn named_in(text: &str, field: &str) -> Option<String> {
    text.lines()
        .take(40)
        .find_map(|line| line.trim_start_matches('\u{feff}').strip_prefix(field))
        .map(|value| value.trim().to_owned())
}

/// The words of a block with underscores round what is in italics, which is
/// how a kept text marks them.
fn marked(document: &Document, at: usize, plain: &str) -> String {
    let Some(rich) = document.rich.get(&at) else {
        return plain.replace('_', " ");
    };
    let mut out = String::new();
    for span in &rich.spans {
        let text = span.text.replace('_', " ");
        let inside = text.trim();
        if span.style.emphasis && !inside.is_empty() {
            let from = text.find(inside).unwrap_or(0);
            out.push_str(&text[..from]);
            out.push('_');
            out.push_str(inside);
            out.push('_');
            out.push_str(&text[from + inside.len()..]);
        } else {
            out.push_str(&text);
        }
    }
    if out.trim().is_empty() {
        plain.replace('_', " ")
    } else {
        out
    }
}

/// An EPUB as blocks, from its first chapter to its last.
fn blocks_of(document: &Document) -> Vec<whole::Block> {
    let mut starts: BTreeMap<usize, &str> = BTreeMap::new();
    for entry in &document.contents {
        starts.entry(entry.block).or_insert(&entry.title);
    }
    let mut out: Vec<whole::Block> = Vec::new();
    let mut after_heading = false;
    for (at, block) in document.blocks.iter().enumerate() {
        // A chapter that has a line in the contents and no heading of its
        // own is given that line.
        let heading = matches!(block, kobo_doc::Block::Heading { .. });
        let mut named = |after_heading: &mut bool, out: &mut Vec<whole::Block>| {
            let title = starts.remove(&at).filter(|title| !title.trim().is_empty());
            if let Some(title) = title.filter(|_| !heading && !*after_heading) {
                out.push((Kind::Division, typeset(title)));
                *after_heading = true;
            }
        };
        named(&mut after_heading, &mut out);
        let (kind, text) = match block {
            kobo_doc::Block::Heading { text, .. } => {
                let kind = if after_heading {
                    Kind::Title
                } else {
                    Kind::Division
                };
                (kind, text.replace('_', " "))
            }
            kobo_doc::Block::Paragraph(text) if after_heading => {
                (Kind::First, marked(document, at, text))
            }
            kobo_doc::Block::Paragraph(text) | kobo_doc::Block::Item { text, .. } => {
                (Kind::Paragraph, marked(document, at, text))
            }
            kobo_doc::Block::Quote(text) => (Kind::Quote, marked(document, at, text)),
            kobo_doc::Block::Preformatted(text) => {
                let lines: Vec<String> = text
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .map(typeset)
                    .collect();
                (Kind::Verse, lines.join("\t"))
            }
            kobo_doc::Block::Row { cells, .. } => (Kind::Paragraph, cells.join("  ")),
            kobo_doc::Block::Rule => {
                if !after_heading && out.last().is_some_and(|(kind, _)| kind.is_prose()) {
                    out.push((Kind::Rule, String::new()));
                }
                continue;
            }
            kobo_doc::Block::Caption(_)
            | kobo_doc::Block::Picture { .. }
            | kobo_doc::Block::Break => continue,
        };
        let text = if kind == Kind::Verse {
            text
        } else {
            typeset(&text)
        };
        if text.contains("*** START OF TH") {
            out.clear();
            after_heading = false;
            continue;
        }
        if text.contains("*** END OF TH") {
            break;
        }
        if text.trim().is_empty() {
            continue;
        }
        after_heading = kind.is_heading();
        out.push((kind, text));
    }
    let from = beginning(&out);
    out.split_off(from)
}

/// The first heading with a chapter's worth of words after it that is not
/// over a preface or a list, or the start when no heading is.
fn beginning(blocks: &[whole::Block]) -> usize {
    let heads: Vec<usize> = (0..blocks.len())
        .filter(|at| blocks[*at].0.is_heading() && (*at == 0 || !blocks[*at - 1].0.is_heading()))
        .collect();
    heads
        .iter()
        .enumerate()
        .find(|(number, at)| {
            let next = heads.get(number + 1).copied().unwrap_or(blocks.len());
            let words: usize = blocks[**at..next]
                .iter()
                .filter(|(kind, _)| kind.is_prose())
                .map(|(_, text)| text.split_whitespace().count())
                .sum();
            words >= A_BEGINNING && !front_matter(&blocks[**at].1)
        })
        .map_or(0, |(_, at)| *at)
}

#[cfg(test)]
mod tests {
    use super::{blocks_of, decoded, number, read};
    use crate::novels::FIRST_SENT;
    use kobo_classics::Kind;
    use kobo_doc::{Block, Contents, Document};

    #[test]
    fn the_same_file_is_always_the_same_book() {
        let digest = "0123456789abcdef".repeat(4);
        assert_eq!(number(&digest), number(&digest));
        assert!(number(&digest) >= FIRST_SENT);
        assert!(number(&"f".repeat(64)) > FIRST_SENT);
        assert_eq!(number(""), FIRST_SENT);
    }

    #[test]
    fn a_text_file_is_read_whatever_wrote_it() {
        assert_eq!(
            decoded(b"It\x92s late\r\nand dark"),
            "It\u{2019}s late\nand dark"
        );
        // One line to a paragraph and no blank lines, as a word processor
        // saves it.
        let mut text = String::from("My Winter\nChapter 1\n");
        for _ in 0..30 {
            text.push_str(&"The snow lay on the road all that week. ".repeat(10));
            text.push('\n');
        }
        text.push_str("Chapter 2\n");
        for _ in 0..30 {
            text.push_str(&"Then it thawed and the river rose. ".repeat(10));
            text.push('\n');
        }
        let (novel, whole) = read(7, "My_Winter", "txt", text.as_bytes()).unwrap();
        assert_eq!(novel.title, "My Winter");
        assert_eq!(whole.chapters, 2, "{}", &whole.text[..200]);
        assert!(novel.opening.starts_with("The snow lay"));
    }

    #[test]
    fn an_epub_starts_at_its_first_chapter_and_names_those_without_a_heading() {
        let long = "It rained on the roofs of the town. ".repeat(60);
        let document = Document {
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: "Rain".to_owned(),
                },
                Block::Paragraph("For M.".to_owned()),
                Block::Break,
                Block::Heading {
                    level: 1,
                    text: "Preface".to_owned(),
                },
                Block::Paragraph(long.clone()),
                Block::Break,
                Block::Paragraph(long.clone()),
                Block::Break,
                Block::Heading {
                    level: 1,
                    text: "Two".to_owned(),
                },
                Block::Paragraph(long),
            ],
            contents: vec![Contents {
                title: "One".to_owned(),
                block: 6,
                depth: 0,
            }],
            ..Document::default()
        };
        let blocks = blocks_of(&document);
        assert_eq!(blocks[0], (Kind::Division, "One".to_owned()));
        assert_eq!(blocks[1].0, Kind::First);
        assert_eq!(blocks[2], (Kind::Division, "Two".to_owned()));
        assert_eq!(blocks.len(), 4);
    }

    #[test]
    fn a_damaged_epub_is_refused_with_words_to_show() {
        for bytes in [&b"PK\x03\x04"[..], b"", b"not a book", &[0; 400]] {
            let refused = read(7, "A", "epub", bytes).unwrap_err();
            assert!(refused.ends_with('.'), "{refused}");
        }
    }
}
