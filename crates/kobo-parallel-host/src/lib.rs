//! Lines up two editions of a book, for reading in two languages.
//!
//! Runs on the computer. Two books, each an EPUB or plain text, are cut into
//! chapters and sentences and matched, and what comes out is one file for the
//! Two Languages app: a pair of sentences to a line with a tab between them.
//!
//! Nothing is left out. A preface that only one edition has is kept with
//! nothing beside it, and a sentence that could not be placed stays with its
//! neighbours, so the worst a bad match can do is put a line opposite the
//! wrong one.

pub mod matching;
pub mod sentences;

use kobo_doc::{Block, Document};
use matching::{is_unsure, match_chapters, match_outlines, Outline, Pair, Side};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// The largest book read. A long novel's EPUB with its pictures is well under
/// this.
const MAX_BOOK: u64 = 64 * 1024 * 1024;
/// The largest file the app takes.
const MAX_MADE: usize = 4 * 1024 * 1024;
/// The least text there has to be for the two to be books at all.
const LEAST: usize = 200;

/// What was made.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Produced {
    pub file: PathBuf,
    pub title: String,
    /// How many pairs of sentences there are.
    pub pairs: usize,
    /// How many of them differ so much in length that they may be wrong.
    pub unsure: usize,
}

/// Lines up `first` and `second` and writes the result into the folder `out`.
///
/// # Errors
///
/// Says in a sentence what to do about it when a book cannot be read, has no
/// text in it, or makes a file too large for the reader.
pub fn align(first: &Path, second: &Path, out: &Path) -> Result<Produced, String> {
    let left = Book::open(first)?;
    let right = Book::open(second)?;
    let made = join(&left, &right)?;
    fs::create_dir_all(out)
        .map_err(|error| format!("could not make the folder {}: {error}", out.display()))?;
    let file = out.join(format!("{}.tsv", file_name(&left.title)));
    fs::write(&file, &made.text)
        .map_err(|error| format!("could not write {}: {error}", file.display()))?;
    Ok(Produced {
        file,
        title: left.title,
        pairs: made.pairs,
        unsure: made.unsure,
    })
}

/// A book as chapters of paragraphs.
#[derive(Debug, Default)]
struct Book {
    title: String,
    author: String,
    language: String,
    chapters: Vec<Chapter>,
}

#[derive(Debug, Default)]
struct Chapter {
    title: String,
    paragraphs: Vec<String>,
}

struct Made {
    text: String,
    pairs: usize,
    unsure: usize,
}

impl Book {
    fn open(path: &Path) -> Result<Self, String> {
        let name = path.display();
        let size = fs::metadata(path)
            .map_err(|error| format!("{name} could not be read: {error}"))?
            .len();
        if size > MAX_BOOK {
            return Err(format!(
                "{name} is larger than 64 MB, the most that is read."
            ));
        }
        let bytes = fs::read(path).map_err(|error| format!("{name} could not be read: {error}"))?;
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::read(&stem, &name.to_string(), &bytes)
    }

    fn read(stem: &str, name: &str, bytes: &[u8]) -> Result<Self, String> {
        let document = kobo_doc::read(name, bytes)
            .map_err(|fault| format!("{name} could not be opened: {fault}."))?;
        if document.truncated {
            return Err(format!("{name} is too long to be read whole."));
        }
        let book = Self {
            title: one_line(document.title.as_deref().unwrap_or(stem)),
            author: one_line(document.author.as_deref().unwrap_or_default()),
            language: language(document.language.as_deref().unwrap_or_default()),
            chapters: chapters(&document),
        };
        let length: usize = book
            .chapters
            .iter()
            .flat_map(|chapter| &chapter.paragraphs)
            .map(String::len)
            .sum();
        if length < LEAST {
            return Err(format!(
                "{name} has no text to match. A scanned book is pictures of pages, and a \
                 protected one cannot be read."
            ));
        }
        Ok(book)
    }
}

/// Cuts a book where its own list of contents does, or where its headings and
/// files do when it has none.
fn chapters(document: &Document) -> Vec<Chapter> {
    let mut starts: Vec<(usize, String)> = if document.contents.len() > 1 {
        document
            .contents
            .iter()
            .map(|entry| (entry.block, entry.title.clone()))
            .collect()
    } else {
        document
            .parts()
            .into_iter()
            .map(|start| {
                let title = document.part_title(start).unwrap_or_default();
                (start, title.to_owned())
            })
            .collect()
    };
    starts.sort_by_key(|(start, _)| *start);
    starts.dedup_by_key(|(start, _)| *start);
    if starts.first().is_none_or(|(start, _)| *start > 0) {
        starts.insert(0, (0, String::new()));
    }
    let mut out: Vec<Chapter> = Vec::new();
    for (index, (start, title)) in starts.iter().enumerate() {
        let end = starts
            .get(index + 1)
            .map_or(document.blocks.len(), |(next, _)| *next);
        let title = one_line(title);
        let mut chapter = Chapter {
            title,
            paragraphs: Vec::new(),
        };
        for block in document.blocks.get(*start..end).unwrap_or_default() {
            let words = words_of(block);
            // The heading a chapter is named after is its title already.
            if words.is_empty() || (chapter.paragraphs.is_empty() && words == chapter.title) {
                continue;
            }
            chapter.paragraphs.push(words);
        }
        if !chapter.paragraphs.is_empty() {
            out.push(chapter);
        }
    }
    out
}

/// The words of a block on one line, with a mark where a verse is broken.
fn words_of(block: &Block) -> String {
    let joined;
    let text = match block {
        Block::Heading { text, .. }
        | Block::Paragraph(text)
        | Block::Quote(text)
        | Block::Preformatted(text)
        | Block::Item { text, .. }
        | Block::Caption(text) => text,
        Block::Row { cells, .. } => {
            joined = cells.join(" ");
            &joined
        }
        _ => return String::new(),
    };
    text.lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ¦ ")
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The name of the language an EPUB says it is in, for the ones most often
/// read this way. Another is shown by its own tag.
fn language(tag: &str) -> String {
    let short = tag.split(['-', '_']).next().unwrap_or_default();
    let name = match short.to_ascii_lowercase().as_str() {
        "en" | "eng" => "English",
        "fr" | "fra" | "fre" => "French",
        "de" | "deu" | "ger" => "German",
        "es" | "spa" => "Spanish",
        "it" | "ita" => "Italian",
        "pt" | "por" => "Portuguese",
        "nl" | "nld" | "dut" => "Dutch",
        "sv" | "swe" => "Swedish",
        "da" | "dan" => "Danish",
        "no" | "nb" | "nn" | "nor" => "Norwegian",
        "fi" | "fin" => "Finnish",
        "pl" | "pol" => "Polish",
        "cs" | "ces" | "cze" => "Czech",
        "hu" | "hun" => "Hungarian",
        "ro" | "ron" | "rum" => "Romanian",
        "el" | "ell" | "gre" => "Greek",
        "ru" | "rus" => "Russian",
        "uk" | "ukr" => "Ukrainian",
        "tr" | "tur" => "Turkish",
        "la" | "lat" => "Latin",
        "ca" | "cat" => "Catalan",
        "eo" | "epo" => "Esperanto",
        _ => return one_line(tag),
    };
    name.to_owned()
}

/// Matches the chapters, then the sentences in them, and writes the file.
fn join(left: &Book, right: &Book) -> Result<Made, String> {
    let outline = |book: &Book| -> Vec<Outline> {
        book.chapters
            .iter()
            .map(|chapter| Outline::new(&chapter.paragraphs))
            .collect()
    };
    let together = match_outlines(&outline(left), &outline(right));
    let gather = |book: &Book, (from, to): (usize, usize)| -> (String, Vec<String>) {
        let mut title = String::new();
        let mut paragraphs = Vec::new();
        for (place, chapter) in book.chapters[from..to].iter().enumerate() {
            if title.is_empty() {
                title.clone_from(&chapter.title);
            } else if place > 0 && !chapter.title.is_empty() {
                paragraphs.push(chapter.title.clone());
            }
            paragraphs.extend(chapter.paragraphs.iter().cloned());
        }
        (title, paragraphs)
    };
    let mut titles = Vec::new();
    let mut sides = Vec::new();
    for pair in &together {
        let (one, first) = gather(left, pair.left);
        let (two, second) = gather(right, pair.right);
        titles.push((one, two));
        sides.push((Side::new(&first), Side::new(&second)));
    }
    let (matched, ratio) = match_chapters(&sides);

    let mut made = Made {
        text: String::new(),
        pairs: 0,
        unsure: 0,
    };
    header(&mut made.text, left, right);
    for (((one, two), (first, second)), pairs) in titles.iter().zip(&sides).zip(&matched) {
        let _ = writeln!(made.text, "\n#chapter\t{one}\t{two}");
        chapter(&mut made.text, first, second, pairs);
        made.pairs += pairs.len();
        // A chapter only one edition has is not a doubtful match. It is plain
        // to see that there is nothing beside it.
        if !first.text.is_empty() && !second.text.is_empty() {
            made.unsure += pairs
                .iter()
                .filter(|pair| is_unsure(first, second, pair, ratio))
                .count();
        }
    }
    if made.text.len() > MAX_MADE {
        return Err(
            "The two together are more than 4 MB of text, which is the most the app takes. \
             Send them in parts."
                .to_owned(),
        );
    }
    Ok(made)
}

fn header(out: &mut String, left: &Book, right: &Book) {
    let _ = writeln!(out, "#title\t{}\t{}", left.title, right.title);
    if !left.author.is_empty() || !right.author.is_empty() {
        let author = if left.author.is_empty() {
            &right.author
        } else {
            &left.author
        };
        let _ = writeln!(out, "#author\t{author}");
    }
    if !left.language.is_empty() || !right.language.is_empty() {
        let _ = writeln!(out, "#languages\t{}\t{}", left.language, right.language);
    }
}

/// One chapter's pairs. A blank line is a new paragraph in both editions, and
/// a pilcrow in front of a sentence a new paragraph in that one alone.
fn chapter(out: &mut String, first: &Side, second: &Side, pairs: &[Pair]) {
    let opens = |side: &Side, index: usize| index == 0 || side.ends[index - 1];
    for pair in pairs {
        let empty = |(from, to): (usize, usize)| from == to;
        let left_opens = !empty(pair.left) && opens(first, pair.left.0);
        let right_opens = !empty(pair.right) && opens(second, pair.right.0);
        let both = (left_opens || empty(pair.left)) && (right_opens || empty(pair.right));
        if both {
            out.push('\n');
        }
        let words = |side: &Side, (from, to): (usize, usize)| {
            let mut words = String::new();
            for index in from..to {
                if index > from {
                    words.push(' ');
                }
                let starts = opens(side, index);
                if starts && !(both && index == from) {
                    words.push('¶');
                }
                words.push_str(&side.text[index]);
            }
            words
        };
        let _ = writeln!(
            out,
            "{}\t{}",
            words(first, pair.left),
            words(second, pair.right)
        );
    }
}

/// A title as a file name every system here can hold.
fn file_name(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|character| {
            if character.is_control() || "/\\:*?\"<>|".contains(character) {
                ' '
            } else {
                character
            }
        })
        .take(80)
        .collect();
    let name = one_line(name.trim_matches(['.', ' ']));
    if name.is_empty() {
        "Two editions".to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(title: &str, chapters: &[(&str, &[&str])]) -> Book {
        Book {
            title: title.to_owned(),
            chapters: chapters
                .iter()
                .map(|(title, paragraphs)| Chapter {
                    title: (*title).to_owned(),
                    paragraphs: paragraphs.iter().map(|text| (*text).to_owned()).collect(),
                })
                .collect(),
            ..Book::default()
        }
    }

    const FRENCH: &[(&str, &[&str])] = &[
        (
            "Un",
            &[
                "Phileas Fogg vivait à Londres. Il ne voyageait jamais.",
                "Son domestique Passepartout était français.",
            ],
        ),
        (
            "Deux",
            &["Le détective Fix attendait le navire à Suez depuis longtemps déjà."],
        ),
    ];
    const ENGLISH: &[(&str, &[&str])] = &[
        (
            "One",
            &[
                "Phileas Fogg lived in London. He never travelled.",
                "His servant Passepartout was French.",
            ],
        ),
        (
            "Two",
            &["The detective Fix had been waiting for the ship at Suez for a long time."],
        ),
    ];

    #[test]
    fn two_editions_come_out_as_chapters_of_facing_sentences() {
        let made = join(&book("Le tour", FRENCH), &book("The tour", ENGLISH)).expect("a file");
        assert_eq!(made.pairs, 4);
        assert_eq!(made.unsure, 0);
        assert!(made.text.starts_with("#title\tLe tour\tThe tour\n"));
        assert!(made.text.contains("#chapter\tDeux\tTwo\n"));
        assert!(made
            .text
            .contains("\n\nPhileas Fogg vivait à Londres.\tPhileas Fogg lived in London.\n"));
        assert!(made
            .text
            .contains("\nIl ne voyageait jamais.\tHe never travelled.\n"));
    }

    #[test]
    fn a_preface_only_one_edition_has_is_kept_with_nothing_beside_it() {
        let mut english = book("The tour", ENGLISH);
        english.chapters.insert(
            0,
            Chapter {
                title: "Note".to_owned(),
                paragraphs: vec![
                    "The translator thanks nobody in particular and begs indulgence.".to_owned(),
                ],
            },
        );
        let made = join(&book("Le tour", FRENCH), &english).expect("a file");
        assert!(made.text.contains("#chapter\t\tNote\n"));
        assert!(made.text.contains("\n\tThe translator thanks nobody"));
        assert!(made.text.contains("#chapter\tDeux\tTwo\n"));
    }

    #[test]
    fn every_sentence_of_both_editions_is_in_the_file() {
        let made = join(&book("Le tour", FRENCH), &book("The tour", ENGLISH)).expect("a file");
        for (_, paragraphs) in FRENCH.iter().chain(ENGLISH) {
            for sentence in paragraphs
                .iter()
                .flat_map(|text| sentences::sentences(text))
            {
                assert!(made.text.contains(sentence), "{sentence}");
            }
        }
    }

    #[test]
    fn a_paragraph_that_starts_on_one_side_only_is_marked() {
        let first = Side::new(&["One. Two.".to_owned()]);
        let second = Side::new(&["Un.".to_owned(), "Deux.".to_owned()]);
        let pairs = [
            Pair {
                left: (0, 1),
                right: (0, 1),
            },
            Pair {
                left: (1, 2),
                right: (1, 2),
            },
        ];
        let mut out = String::new();
        chapter(&mut out, &first, &second, &pairs);
        assert_eq!(out, "\nOne.\tUn.\nTwo.\t¶Deux.\n");
    }

    #[test]
    fn a_plain_text_book_is_read_and_written_where_it_was_asked_for() {
        let folder =
            std::env::temp_dir().join(format!("kobo-parallel-host-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        let line = "Phileas Fogg and Passepartout went from London to Suez that day.";
        let text = format!("CHAPTER I\n\n{line}\n\n{line}\n\nCHAPTER II\n\n{line}\n\n{line}\n");
        for name in ["first.txt", "second.txt"] {
            fs::write(folder.join(name), &text).expect("a book");
        }
        let made = align(
            &folder.join("first.txt"),
            &folder.join("second.txt"),
            &folder.join("made"),
        )
        .expect("a file");
        assert_eq!(
            made.file.extension().and_then(|end| end.to_str()),
            Some("tsv")
        );
        assert_eq!(made.unsure, 0);
        assert!(fs::read_to_string(&made.file)
            .expect("the file")
            .contains(&format!("{line}\t{line}")));
        fs::remove_dir_all(&folder).expect("the folder goes");
    }

    #[test]
    fn a_book_that_is_missing_or_empty_is_refused_by_name() {
        let missing = Book::open(Path::new("no-such-book.epub")).expect_err("no file");
        assert!(missing.contains("no-such-book.epub"));
        let empty = Book::read("empty", "empty.txt", b"Hello.\n").expect_err("no text");
        assert!(empty.contains("empty.txt has no text"));
        assert!(Book::read("bad", "bad.epub", b"PK\x03\x04 not really").is_err());
    }

    #[test]
    fn a_title_becomes_a_name_that_any_system_takes() {
        assert_eq!(file_name("Faust: Part One?"), "Faust Part One");
        assert_eq!(file_name(" ... "), "Two editions");
    }
}
