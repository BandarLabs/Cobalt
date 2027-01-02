//! Turns the pieces of a memo into a document the reader can set.
//!
//! The memos refer to each other and to their own sections in plain words:
//! "RFC 2119", "see Section 4.2", "as in [HTTP]". Those words are made into
//! links here. One to another memo leaves this document, and the application
//! opens that memo; one to a section or a reference stays in it.

use crate::layout::Piece;
use crate::line::{indent, numbered, squeezed};
use kobo_doc::{Block, BlockStyle, Contents, Document, InlineSpan, InlineStyle, Link, RichBlock};
use std::collections::BTreeSet;

/// Where a memo is published, which is also how a link to one is written.
const WEB: &str = "https://www.rfc-editor.org/rfc/rfc";

/// How many pieces one step sets.
const PIECES_A_STEP: usize = 300;

/// How long the numbered sections have to be, on average, before each starts
/// a page. A memo of two pages with a page to every section is mostly white.
const LONG_SECTION: usize = 6_000;

/// The address of a memo.
pub fn address(number: u32) -> String {
    format!("{WEB}{number}")
}

/// The memo an address names, when it names one.
pub fn number_in(address: &str) -> Option<u32> {
    let rest = address.strip_prefix(WEB)?;
    rest.parse().ok()
}

/// The name a figure goes by in the document.
pub fn figure_name(index: usize) -> String {
    format!("figure-{index}")
}

/// A memo ready to be read, with the lines of its figures beside it.
#[derive(Clone, Debug, Default)]
pub struct Book {
    pub document: Document,
    pub figures: Vec<Vec<String>>,
}

/// A document part way through being made.
pub struct Binder {
    number: u32,
    pieces: std::vec::IntoIter<Piece>,
    left: usize,
    total: usize,
    book: Book,
    /// Section numbers and reference labels this memo has.
    here: BTreeSet<String>,
    /// Whether the top sections are long enough to be chapters.
    chapters: bool,
    /// Whether the first numbered section has been reached.
    begun: bool,
}

impl Binder {
    pub fn new(number: u32, title: Option<&str>, pieces: Vec<Piece>) -> Self {
        let mut here = BTreeSet::new();
        let (mut sections, mut length, mut printed) = (0_usize, 0_usize, None);
        for piece in &pieces {
            match piece {
                Piece::Title(text) => printed = Some(text.clone()),
                Piece::Heading { level, text } => {
                    if let Some(section) = section_of(text) {
                        sections += usize::from(*level == 1);
                        here.insert(anchor("section", &section));
                    }
                }
                Piece::Term { text, .. } => {
                    if let Some(label) = label_of(text) {
                        here.insert(anchor("reference", label));
                    }
                }
                Piece::Paragraph { text, .. } | Piece::Item { text, .. } => length += text.len(),
                Piece::Figure(rows) => length += rows.len() * 60,
                _ => {}
            }
        }
        let title = title
            .map(str::to_owned)
            .or(printed)
            .unwrap_or_else(|| format!("RFC {number}"));
        let mut book = Book::default();
        book.document.title = Some(title.clone());
        book.document.language = Some("en-US".to_owned());
        book.document.contents.push(Contents {
            title: title.clone(),
            block: 0,
            depth: 0,
        });
        book.document.blocks.push(Block::Heading {
            level: 1,
            text: title,
        });
        Self {
            number,
            left: pieces.len(),
            total: pieces.len(),
            pieces: pieces.into_iter(),
            book,
            here,
            chapters: sections > 1 && length / sections >= LONG_SECTION,
            begun: false,
        }
    }

    /// Sets a few more pieces, and says whether there is nothing left to do.
    pub fn step(&mut self) -> bool {
        for _ in 0..PIECES_A_STEP {
            let Some(piece) = self.pieces.next() else {
                return true;
            };
            self.left -= 1;
            self.bind(piece);
        }
        false
    }

    /// How far along it is, in hundredths.
    pub fn progress(&self) -> u8 {
        u8::try_from((self.total - self.left) * 100 / self.total.max(1)).unwrap_or(100)
    }

    pub fn finish(self) -> Book {
        self.book
    }

    fn bind(&mut self, piece: Piece) {
        match piece {
            Piece::Masthead(lines) => {
                let (facts, people) = masthead(&lines);
                for text in [people, facts].into_iter().filter(|text| !text.is_empty()) {
                    let at = self.push(Block::Paragraph(text), None);
                    self.book.document.rich.entry(at).or_default().style = BlockStyle {
                        small_print: true,
                        ..BlockStyle::default()
                    };
                }
            }
            // Said already, at the head of the page.
            Piece::Title(_) => {}
            Piece::Heading { level, text } => self.heading(level, text),
            Piece::Caption(text) => {
                self.push(Block::Caption(text), None);
            }
            Piece::Quote(text) => self.linked(Block::Quote(text.clone()), &text),
            Piece::Item { depth, mark, text } => {
                let mark = match mark.as_str() {
                    "o" | "*" | "-" | "+" | "--" => "\u{2022}",
                    other => other,
                };
                let ordered = mark.starts_with(|c: char| c.is_ascii_digit());
                let whole = format!("{mark} {text}");
                self.linked(
                    Block::Item {
                        ordered,
                        text: whole.clone(),
                        depth,
                    },
                    &whole,
                );
            }
            Piece::Term { depth, text } => {
                let label = label_of(&text).map(|label| anchor("reference", label));
                let span = InlineSpan {
                    text: text.clone(),
                    style: InlineStyle {
                        strong: true,
                        ..InlineStyle::default()
                    },
                    formula: None,
                };
                let at = self.push(set_in(depth, text), label);
                self.book.document.rich.insert(
                    at,
                    RichBlock {
                        spans: vec![span],
                        style: BlockStyle::default(),
                    },
                );
            }
            Piece::Paragraph { depth, text } => self.linked(set_in(depth, text.clone()), &text),
            Piece::Lines { rows, .. } => {
                let text = rows.join("\n");
                self.linked(Block::Preformatted(text.clone()), &text);
            }
            Piece::Figure(rows) => {
                let index = self.book.figures.len();
                self.push(
                    Block::Picture {
                        name: figure_name(index),
                        // Seen only if the figure could not be drawn.
                        alt: format!("A figure of {} lines.", rows.len()),
                        illustration: false,
                    },
                    None,
                );
                self.book.figures.push(rows);
            }
        }
    }

    fn push(&mut self, block: Block, anchor: Option<String>) -> usize {
        let at = self.book.document.blocks.len();
        self.book.document.blocks.push(block);
        if let Some(anchor) = anchor {
            self.book.document.anchors.entry(anchor).or_insert(at);
        }
        at
    }

    fn heading(&mut self, level: u8, text: String) {
        let section = section_of(&text);
        self.begun |= section.is_some();
        // The status and copyright notices before the first section are not
        // chapters, whatever they are called.
        let chapter = self.chapters && self.begun && level == 1;
        let shown = if chapter { 1 } else { level.max(1) + 1 };
        let anchor = section.map(|section| anchor("section", &section));
        let at = self.push(
            Block::Heading {
                level: shown,
                text: text.clone(),
            },
            anchor,
        );
        self.book.document.contents.push(Contents {
            title: text,
            block: at,
            depth: if chapter { 0 } else { level.min(3) },
        });
    }

    fn linked(&mut self, block: Block, text: &str) {
        let at = self.push(block, None);
        let mut seen = BTreeSet::new();
        for (words, target) in references(text) {
            let target = match target {
                Target::Memo(number) if number != self.number && number > 0 => address(number),
                Target::Here(name) if self.here.contains(&name) => name,
                Target::Memo(_) | Target::Here(_) => continue,
            };
            if seen.insert(words) {
                self.book.document.links.push(Link {
                    block: at,
                    text: words.to_owned(),
                    at: None,
                    target,
                });
            }
        }
    }
}

/// A paragraph, or one set in from the margin.
fn set_in(depth: u8, text: String) -> Block {
    if depth == 0 {
        Block::Paragraph(text)
    } else {
        Block::Item {
            ordered: false,
            text,
            depth,
        }
    }
}

fn anchor(kind: &str, name: &str) -> String {
    format!("{kind}-{}", name.to_lowercase())
}

/// The number a heading is known by: "4.2" of "4.2. Title", "B" of
/// "Appendix B. Title".
fn section_of(heading: &str) -> Option<String> {
    let mut words = heading.split(' ');
    let first = words.next()?;
    let number = if first.eq_ignore_ascii_case("appendix") {
        words.next()?
    } else if numbered(heading) > 0 {
        first
    } else {
        return None;
    };
    let number = number.trim_end_matches(['.', ':', ')']);
    (!number.is_empty()).then(|| number.to_owned())
}

/// The label of a reference: "HTTP" of "[HTTP]".
fn label_of(term: &str) -> Option<&str> {
    let label = term.strip_prefix('[')?.split(']').next()?;
    (!label.is_empty() && !label.contains(' ')).then_some(label)
}

/// The left and right columns at the head of a memo, each as one line: what
/// the memo is, and who wrote it when.
fn masthead(lines: &[String]) -> (String, String) {
    let (mut facts, mut people) = (String::new(), String::new());
    for line in lines {
        let start = indent(line);
        let text = &line[start..];
        let (left, right) = if start > 40 {
            ("", text)
        } else {
            match text.find("   ") {
                Some(at) => (&text[..at], text[at..].trim_matches(' ')),
                None => (text, ""),
            }
        };
        for (whole, part, turned) in [(&mut facts, left, start > 0), (&mut people, right, false)] {
            let part = squeezed(part);
            if part.is_empty() {
                continue;
            }
            if !whole.is_empty() {
                // A list of numbers too long for its column goes on below.
                whole.push_str(if whole.ends_with(',') || turned {
                    " "
                } else {
                    ", "
                });
            }
            whole.push_str(&part);
        }
    }
    (facts, people)
}

/// Where some words point.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    Memo(u32),
    /// The anchor of a section or a reference of this memo.
    Here(String),
}

/// Every place in a paragraph that points somewhere, in order.
pub fn references(text: &str) -> Vec<(&str, Target)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let starts_word = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
        let step = match bytes[at] {
            b'[' => bracketed(text, at, &mut found),
            b'R' if starts_word => memos(text, at, &mut found),
            b'S' | b's' | b'A' | b'a' if starts_word => section(text, at, &mut found),
            _ => None,
        };
        at = step.unwrap_or(at + 1);
    }
    found
}

fn digits(text: &str) -> usize {
    text.bytes().take_while(u8::is_ascii_digit).count()
}

/// "[RFC2119]" is that memo; "[HTTP]" is an entry in the references.
fn bracketed<'a>(text: &'a str, at: usize, found: &mut Vec<(&'a str, Target)>) -> Option<usize> {
    let rest = &text[at + 1..];
    let end = rest.find(']').filter(|end| (1..=32).contains(end))?;
    let label = &rest[..end];
    if label.contains(' ') {
        return None;
    }
    let past = at + end + 2;
    let target = match label.strip_prefix("RFC").map(|n| (digits(n), n)) {
        Some((count, n)) if count > 0 && count == n.len() => Target::Memo(n.parse().ok()?),
        _ => Target::Here(anchor("reference", label)),
    };
    found.push((&text[at..past], target));
    Some(past)
}

/// "RFC 2119", "RFC2119", and every number of "RFCs 2818, 7231, and 7232".
fn memos<'a>(text: &'a str, at: usize, found: &mut Vec<(&'a str, Target)>) -> Option<usize> {
    let rest = &text[at..];
    let after = rest.strip_prefix("RFC")?;
    let several = after.starts_with("s ");
    let lead = after.trim_start_matches('s');
    let lead = lead
        .strip_prefix([' ', '-', '\u{a0}'])
        .unwrap_or(lead)
        .trim_start_matches(['#', ' ']);
    let mut start = text.len() - lead.len();
    let mut first = true;
    loop {
        let count = digits(&text[start..]);
        let end = start + count;
        let whole = !text[end..].starts_with(|c: char| c.is_alphanumeric());
        // A second number in the list has to look like a memo's, so that
        // "RFCs 2818, 7231 and 12 others" does not open RFC 12.
        if count == 0 || count > 5 || !whole || (!first && count < 3) {
            return (!first).then_some(start);
        }
        let from = if first && !several { at } else { start };
        found.push((
            &text[from..end],
            Target::Memo(text[start..end].parse().ok()?),
        ));
        first = false;
        if !several {
            return Some(end);
        }
        let more = &text[end..];
        let between = [", and ", ", ", " and "]
            .iter()
            .find(|between| more.starts_with(**between));
        match between {
            Some(between) => start = end + between.len(),
            None => return Some(end),
        }
    }
}

/// "Section 4.2" and "Appendix B.1" of this memo, but not of another.
fn section<'a>(text: &'a str, at: usize, found: &mut Vec<(&'a str, Target)>) -> Option<usize> {
    let rest = &text[at..];
    let word = ["Section ", "section ", "Appendix ", "appendix "]
        .iter()
        .find(|word| rest.starts_with(**word))?;
    let number = &rest[word.len()..];
    let end = number
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .unwrap_or(number.len());
    let name = number[..end].trim_end_matches('.');
    let plain = name.split('.').enumerate().all(|(part, text)| {
        let count = digits(text);
        (count > 0 && count == text.len())
            || (part == 0 && text.len() == 1 && text.starts_with(|c: char| c.is_ascii_uppercase()))
    });
    if name.is_empty() || !plain {
        return None;
    }
    let past = at + word.len() + name.len();
    let next = &text[past..];
    let elsewhere = [" of [", " of RFC", " in [", " in RFC"]
        .iter()
        .any(|of| next.starts_with(of));
    if !elsewhere {
        found.push((&text[at..past], Target::Here(anchor("section", name))));
    }
    Some(past)
}
