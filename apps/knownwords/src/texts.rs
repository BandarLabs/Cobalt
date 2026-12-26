//! The texts: the five that come with the app, and the form every text is
//! kept and read in.
//!
//! A text is paragraphs with an empty line between them. A heading begins
//! with a number sign. Everything the owner sends is turned into this once,
//! when it arrives, so opening it again costs nothing but reading it.

use kobo_doc::{Block, Document};
use kobo_gloss::show::is_east_asian;
use kobo_gloss::{Faces, Kind, Paragraph};
use std::ops::Range;

pub struct Sample {
    pub id: &'static str,
    pub language: &'static str,
    pub title: &'static str,
    pub author: &'static str,
    /// What it is and where the text was read off, for its owner to see.
    pub from: &'static str,
    pub text: &'static str,
}

pub static SAMPLES: [Sample; 5] = [
    Sample {
        id: "fr",
        language: "fr",
        title: "La Parure",
        author: "Guy de Maupassant",
        from: "The whole story, from Contes du jour et de la nuit, Paris 1885",
        text: include_str!("../data/fr.txt"),
    },
    Sample {
        id: "es",
        language: "es",
        title: "El rayo de luna",
        author: "Gustavo Adolfo Bécquer",
        from: "The whole legend, first printed in 1862",
        text: include_str!("../data/es.txt"),
    },
    Sample {
        id: "de",
        language: "de",
        title: "Hänsel und Grethel",
        author: "Jacob and Wilhelm Grimm",
        from: "The whole tale, from the seventh edition of 1857, in its spelling",
        text: include_str!("../data/de.txt"),
    },
    Sample {
        id: "it",
        language: "it",
        title: "Le avventure di Pinocchio",
        author: "Carlo Collodi",
        from: "The first four chapters, first printed from 1881 to 1883",
        text: include_str!("../data/it.txt"),
    },
    Sample {
        id: "pt",
        language: "pt",
        title: "A Cartomante",
        author: "Machado de Assis",
        from: "The whole story, from Várias Histórias, Rio de Janeiro 1896",
        text: include_str!("../data/pt.txt"),
    },
];

/// The most of a text that is kept, in bytes. The longest novels are some
/// three million letters; most are under one.
pub const MAX_TEXT: usize = 4 * 1024 * 1024;

/// A paragraph longer than this is cut in two. Prose has none, and a file
/// without line breaks would otherwise be set in one long wait.
const MAX_PARAGRAPH: usize = 6_000;

/// How long a part of a text is, in bytes. A part is set in lines when it is
/// opened, which a slow reader has to do in the time of a page turn. A
/// heading ends a part early once it is long enough to be one.
const PART: usize = 30_000;
const LEAST_PART: usize = 12_000;

/// Lays a document out in the form texts are kept in.
pub fn from_document(document: &Document) -> String {
    let mut out = String::new();
    for block in &document.blocks {
        match block {
            Block::Heading { text, .. } => add(&mut out, text, true),
            Block::Paragraph(text)
            | Block::Quote(text)
            | Block::Item { text, .. }
            | Block::Caption(text) => add(&mut out, text, false),
            // Verse is kept in its lines.
            Block::Preformatted(text) => {
                for line in text.lines() {
                    add(&mut out, line, false);
                }
            }
            Block::Row { cells, .. } => add(&mut out, &cells.join(" "), false),
            _ => {}
        }
        if out.len() > MAX_TEXT {
            break;
        }
    }
    out
}

fn add(out: &mut String, text: &str, heading: bool) {
    let mut line = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + word.len() > MAX_PARAGRAPH {
            push(out, &line, heading);
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        // A soft hyphen is a place to break a word that this page, ragged at
        // the right, never uses.
        line.extend(word.chars().filter(|letter| *letter != '\u{ad}'));
    }
    push(out, &line, heading);
}

fn push(out: &mut String, line: &str, heading: bool) {
    if line.is_empty() {
        return;
    }
    if !out.is_empty() {
        out.push('\n');
    }
    if heading {
        out.push_str("# ");
    } else if line.starts_with("# ") {
        // Not a heading, whatever it begins with.
        out.push('\u{a0}');
    }
    out.push_str(line);
    out.push('\n');
}

/// Why a text cannot be read here, if it cannot.
pub fn fault(text: &str, faces: &Faces) -> Option<String> {
    let (mut letters, mut missing, mut spaces) = (0_usize, 0_usize, 0_usize);
    for letter in text.chars().take(200_000) {
        spaces += usize::from(letter.is_whitespace());
        if letter.is_alphabetic() {
            letters += 1;
            missing += usize::from(!faces.holds(letter));
        }
    }
    if letters == 0 {
        return Some("There are no words in it.".to_owned());
    }
    if missing * 20 > letters {
        return Some(
            "It is written in letters this app cannot print. Those it has are the Latin and \
             the Cyrillic."
                .to_owned(),
        );
    }
    if spaces * 40 < letters {
        return Some(
            "It has no spaces between its words, so they cannot be told apart.".to_owned(),
        );
    }
    None
}

/// One part of a text and what to call it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    pub range: Range<usize>,
    /// Its first heading, or its first words.
    pub title: String,
}

/// Divides a text into parts at its headings and, where a chapter is long,
/// between two paragraphs.
pub fn parts(text: &str) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut from = 0;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let long = at - from;
        let ends = if line.starts_with("# ") {
            long >= LEAST_PART
        } else {
            long >= PART && line.trim().len() > 1
        };
        if ends {
            out.push(part(text, from..at));
            from = at;
        }
        at += line.len();
    }
    if from < at || out.is_empty() {
        out.push(part(text, from..at));
    }
    out
}

fn part(text: &str, range: Range<usize>) -> Part {
    let here = &text[range.clone()];
    let headings = here
        .lines()
        .take(8)
        .filter_map(|line| line.strip_prefix("# "));
    let mut title = headings.collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        let words: Vec<&str> = here.split_whitespace().take(9).collect();
        title = format!("{}…", words.join(" "));
    }
    Part {
        range,
        title: clipped(&title, 80),
    }
}

/// The start of a title, cut after a whole letter. Chinese, Japanese and
/// Korean letters are left out: no text here can be in those languages, and
/// the runtime would draw a Japanese name with Chinese shapes.
pub fn clipped(title: &str, most: usize) -> String {
    title
        .chars()
        .filter(|letter| !letter.is_control() && !is_east_asian(*letter))
        .take(most)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The paragraphs of a part, with their words found.
pub fn paragraphs(text: &str) -> Vec<Paragraph> {
    let mut out: Vec<Paragraph> = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (kind, line) = line
            .strip_prefix("# ")
            .map_or((Kind::Body, line), |line| (Kind::Heading, line));
        // White above a heading and under it.
        let after = out.last().map(|paragraph| paragraph.kind);
        if after.is_some_and(|after| (after == Kind::Heading) != (kind == Kind::Heading)) {
            out.push(Paragraph {
                kind: Kind::Blank,
                ..Paragraph::default()
            });
        }
        let mut paragraph = Paragraph::plain(line.trim().to_owned(), kind);
        if kind == Kind::Heading {
            // The number of a chapter is not a word of the language.
            let numbers: Vec<bool> = paragraph
                .words
                .iter()
                .map(|word| is_roman(paragraph.word(word)))
                .collect();
            let mut number = numbers.into_iter();
            paragraph.words.retain(|_| !number.next().unwrap_or(false));
        }
        out.push(paragraph);
    }
    out
}

fn is_roman(word: &str) -> bool {
    word.chars().all(|letter| "IVXLCDM".contains(letter))
}

/// Whether a word is the first of a sentence, where its capital says nothing
/// about how it is written elsewhere.
pub fn opens_sentence(paragraph: &Paragraph, start: usize) -> bool {
    let before = paragraph.text.get(..start).unwrap_or("");
    let before = before.trim_end_matches(|letter: char| !letter.is_alphanumeric());
    let between = &paragraph.text[before.len()..start];
    // An elided word before this one belongs to the same sentence.
    before.is_empty()
        || between.contains(['.', '!', '?', '…', ':', '—', '«', '“', '„', '"', '¿', '¡'])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faces() -> Faces {
        crate::print().expect("the faces")
    }

    #[test]
    fn the_samples_are_whole_and_every_letter_of_them_can_be_printed() {
        let faces = faces();
        for sample in &SAMPLES {
            assert!(sample.text.len() > 12_000, "{}", sample.title);
            assert_eq!(fault(sample.text, &faces), None);
            for letter in sample.text.chars().filter(|letter| !letter.is_whitespace()) {
                assert!(faces.holds(letter), "{} {letter:?}", sample.title);
            }
            let words: usize = paragraphs(sample.text)
                .iter()
                .map(|paragraph| paragraph.words.len())
                .sum();
            assert!(words > 2_500, "{} has {words} words", sample.title);
        }
    }

    #[test]
    fn a_text_in_letters_that_cannot_be_printed_is_refused_with_the_reason() {
        let faces = faces();
        let refused = |text: &str| fault(text, &faces).unwrap_or_default();
        assert!(refused("むかしむかしあるところに").contains("letters"));
        assert!(refused("Μιὰ φορὰ κι ἕναν καιρό").contains("letters"));
        assert!(refused("1 2 3").contains("no words"));
        assert!(refused(&"abcdefghij".repeat(30)).contains("spaces"));
        assert_eq!(refused("Жили-были старик со старухой"), "");
    }

    #[test]
    fn a_file_is_kept_as_paragraphs_and_headings() {
        let document = Document {
            blocks: vec![
                Block::Heading {
                    level: 1,
                    text: "Un".to_owned(),
                },
                Block::Paragraph("Il  était\nune fois.".to_owned()),
                Block::Preformatted("un vers\nun autre".to_owned()),
            ],
            ..Document::default()
        };
        let text = from_document(&document);
        assert_eq!(text, "# Un\n\nIl était une fois.\n\nun vers\n\nun autre\n");
        let paragraphs = paragraphs(&text);
        assert_eq!(paragraphs[0].kind, Kind::Heading);
        assert_eq!(paragraphs[1].kind, Kind::Blank);
        assert_eq!(paragraphs[2].text, "Il était une fois.");
        assert_eq!(paragraphs.len(), 5);
    }

    #[test]
    fn a_long_text_is_divided_between_paragraphs_and_nothing_is_lost() {
        let mut text = String::new();
        for chapter in 0..6 {
            add(&mut text, &format!("Chapter {chapter}"), true);
            for _ in 0..90 {
                add(&mut text, &"une phrase assez longue ".repeat(8), false);
            }
        }
        let parts = parts(&text);
        assert_eq!(parts.len(), 6);
        assert_eq!(parts[3].title, "Chapter 3");
        assert_eq!(parts[0].range.start, 0);
        assert_eq!(parts[5].range.end, text.len());
        for pair in parts.windows(2) {
            assert_eq!(pair[0].range.end, pair[1].range.start);
        }
        let mut plain = String::new();
        add(&mut plain, &"mot ".repeat(30_000), false);
        let cut = super::parts(&plain);
        assert!(cut.len() >= 3);
        assert!(cut[1].title.starts_with("mot mot"));
        assert_eq!(super::parts("").len(), 1);
    }

    #[test]
    fn the_number_of_a_chapter_is_not_a_word() {
        let paragraphs = paragraphs("# IV\n\n# Le civil\n\nMIDI.\n");
        assert!(paragraphs[0].words.is_empty());
        assert_eq!(paragraphs[1].words.len(), 2);
        assert_eq!(paragraphs[3].words.len(), 1);
    }

    #[test]
    fn the_first_word_of_a_sentence_is_known_for_one() {
        let paragraph = Paragraph::plain(
            "Das Haus. Der Wald, sagte Hans: „Komm her“".to_owned(),
            Kind::Body,
        );
        let first: Vec<&str> = paragraph
            .words
            .iter()
            .filter(|word| opens_sentence(&paragraph, word.start))
            .map(|word| paragraph.word(word))
            .collect();
        assert_eq!(first, ["Das", "Der", "Komm"]);
    }

    #[test]
    fn a_line_that_only_looks_like_a_heading_stays_a_paragraph() {
        let mut text = String::new();
        add(&mut text, "# 5 est un nombre", false);
        assert_eq!(paragraphs(&text)[0].kind, Kind::Body);
    }
}
