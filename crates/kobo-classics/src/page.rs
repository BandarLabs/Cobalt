//! The form a cleaned book is kept in, and a stretch of it as a document.
//!
//! A kept book is plain text with one block to a line. The first character of
//! the line says what the block is and the rest is its words, so a reading
//! can be taken out of the middle of a book by its place in bytes without
//! reading what comes before it.

use kobo_doc::{Block as DocBlock, BlockStyle, Document, InlineSpan, InlineStyle, RichBlock};
use kobo_doc::{TextAlignment, MAX_BLOCK_TEXT};

/// Between two lines of verse, which share one line of the kept text.
pub const LINE: char = '\t';

/// What a block of a book is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// Where a book, part or chapter starts: "Chapter IV", or a bare "IV".
    Division,
    /// What that part is called.
    Title,
    /// The first paragraph under a heading, set without an indent.
    First,
    /// A paragraph.
    Paragraph,
    /// The first paragraph after a gap the author left between scenes.
    Scene,
    /// A letter, a notice or another passage set in from the margin.
    Quote,
    /// Lines that are kept as they were cut: verse, an address, a signature.
    Verse,
    /// A row of stars between scenes.
    Rule,
}

impl Kind {
    /// The character a line of the kept text starts with.
    #[must_use]
    pub const fn mark(self) -> char {
        match self {
            Self::Division => '1',
            Self::Title => '2',
            Self::First => 'F',
            Self::Paragraph => 'P',
            Self::Scene => 'S',
            Self::Quote => 'Q',
            Self::Verse => 'V',
            Self::Rule => 'R',
        }
    }

    const fn from_mark(mark: char) -> Option<Self> {
        Some(match mark {
            '1' => Self::Division,
            '2' => Self::Title,
            'F' => Self::First,
            'P' => Self::Paragraph,
            'S' => Self::Scene,
            'Q' => Self::Quote,
            'V' => Self::Verse,
            'R' => Self::Rule,
            _ => return None,
        })
    }

    /// Whether this is a paragraph of the book's own prose.
    #[must_use]
    pub const fn is_prose(self) -> bool {
        matches!(self, Self::First | Self::Paragraph | Self::Scene)
    }

    /// Whether this is a heading of either sort.
    #[must_use]
    pub const fn is_heading(self) -> bool {
        matches!(self, Self::Division | Self::Title)
    }
}

/// One block of a kept text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Block<'a> {
    pub kind: Kind,
    pub text: &'a str,
}

/// The blocks of a kept text in order.
///
/// A line that starts with no known mark is passed over: a file written by a
/// later version may hold a kind this one has not heard of.
pub fn blocks(kept: &str) -> impl Iterator<Item = Block<'_>> {
    kept.lines().filter_map(|line| {
        let mark = line.chars().next()?;
        Some(Block {
            kind: Kind::from_mark(mark)?,
            text: &line[mark.len_utf8()..],
        })
    })
}

/// What stands above and below a reading and is not part of the book.
#[derive(Clone, Copy, Debug, Default)]
pub struct Front<'a> {
    /// The title of the whole work, for copies and notes made from it.
    pub title: &'a str,
    pub author: &'a str,
    /// The language the text is in, such as `en-GB`, for breaking words.
    pub language: &'a str,
    /// The heading at the top of the first page.
    pub heading: &'a str,
    /// Lines under that heading: a date, a length, an author.
    pub facts: &'a [String],
    /// Lines after the last words, under a rule.
    pub ending: &'a [String],
}

/// A stretch of a kept text as a document the reader can page through.
#[must_use]
pub fn document(kept: &str, front: &Front<'_>) -> Document {
    let mut page = Page::default();
    if !front.heading.is_empty() {
        page.heading(1, front.heading);
    }
    for fact in front.facts {
        page.note(fact);
    }
    let mut after_heading = true;
    for block in blocks(kept) {
        page.block(block, after_heading);
        after_heading = block.kind.is_heading();
    }
    if !front.ending.is_empty() {
        // A reading that stops at a row of stars already ends with a rule.
        if page.blocks.last() != Some(&DocBlock::Rule) {
            page.blocks.push(DocBlock::Rule);
        }
        for line in front.ending {
            page.note(line);
        }
    }
    Document {
        is_epub: true,
        title: some(front.title),
        author: some(front.author),
        language: some(front.language),
        blocks: page.blocks,
        rich: page.rich,
        ..Document::default()
    }
}

fn some(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

/// How far the first line of a paragraph stands in, in hundredths of an em.
const INDENT: i16 = 130;

/// The room above a new scene, in hundredths of a line.
const SCENE_GAP: u16 = 100;

#[derive(Default)]
struct Page {
    blocks: Vec<DocBlock>,
    rich: std::collections::BTreeMap<usize, RichBlock>,
}

impl Page {
    fn heading(&mut self, level: u8, text: &str) {
        self.blocks.push(DocBlock::Heading {
            level,
            text: plain(text),
        });
    }

    /// A line about the reading, set small and in the middle.
    fn note(&mut self, text: &str) {
        self.push_rich(
            DocBlock::Paragraph(text.to_owned()),
            vec![InlineSpan {
                text: text.to_owned(),
                ..InlineSpan::default()
            }],
            BlockStyle {
                alignment: TextAlignment::Center,
                small_print: true,
                ..BlockStyle::default()
            },
        );
    }

    fn block(&mut self, block: Block<'_>, after_heading: bool) {
        match block.kind {
            Kind::Division => self.heading(2, block.text),
            Kind::Title => self.heading(3, block.text),
            Kind::First | Kind::Paragraph | Kind::Scene => self.prose(block, after_heading),
            Kind::Quote => self.blocks.push(DocBlock::Quote(plain(block.text))),
            Kind::Verse => self.verse(block.text),
            // A rule needs something above it. Left at the top of a reading
            // it would divide the words from nothing.
            Kind::Rule if after_heading => {}
            Kind::Rule => self.blocks.push(DocBlock::Rule),
        }
    }

    fn prose(&mut self, block: Block<'_>, after_heading: bool) {
        let flush = after_heading || !matches!(block.kind, Kind::Paragraph);
        let style = BlockStyle {
            alignment: TextAlignment::Justify,
            first_line_indent_em: if flush { 0 } else { INDENT },
            margin_before_em: if block.kind == Kind::Scene && !after_heading {
                SCENE_GAP
            } else {
                0
            },
            ..BlockStyle::default()
        };
        for (at, piece) in pieces(block.text).into_iter().enumerate() {
            let spans = emphasised(piece);
            let text = joined(&spans);
            let mut style = style.clone();
            if at > 0 {
                style.first_line_indent_em = 0;
                style.margin_before_em = 0;
            }
            self.push_rich(DocBlock::Paragraph(text), spans, style);
        }
    }

    fn verse(&mut self, text: &str) {
        let lines = text.replace(LINE, "\n");
        let spans = emphasised(&lines);
        let text = joined(&spans);
        self.push_rich(
            DocBlock::Preformatted(text),
            spans,
            BlockStyle {
                margin_before_em: 50,
                margin_after_em: 50,
                ..BlockStyle::default()
            },
        );
    }

    fn push_rich(&mut self, block: DocBlock, spans: Vec<InlineSpan>, style: BlockStyle) {
        self.rich
            .insert(self.blocks.len(), RichBlock { spans, style });
        self.blocks.push(block);
    }
}

fn joined(spans: &[InlineSpan]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

/// A paragraph longer than a block may be, cut at a space.
///
/// No book here has one. A damaged file with its line ends lost would.
fn pieces(text: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while rest.len() > MAX_BLOCK_TEXT {
        let mut end = MAX_BLOCK_TEXT;
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let end = rest[..end].rfind(' ').filter(|at| *at > 0).unwrap_or(end);
        pieces.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    pieces.push(rest);
    pieces
}

/// Text with the underscores that stood for italics turned into italics.
///
/// An underscore with no partner before the end of the paragraph is dropped:
/// the typist forgot one, and a stray underscore is worse than plain type.
fn emphasised(text: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut push = |text: &str, emphasis: bool| {
        if !text.is_empty() {
            spans.push(InlineSpan {
                text: text.to_owned(),
                style: InlineStyle {
                    emphasis,
                    ..InlineStyle::default()
                },
                formula: None,
            });
        }
    };
    let mut parts = text.split('_').peekable();
    let mut inside = false;
    while let Some(part) = parts.next() {
        push(part, inside && parts.peek().is_some());
        inside = !inside;
    }
    spans
}

/// Text with no trace of italics, for what is drawn in one face.
#[must_use]
pub fn plain(text: &str) -> String {
    text.replace('_', "")
}

#[cfg(test)]
mod tests {
    use super::{blocks, document, emphasised, pieces, Front, Kind};
    use kobo_doc::{Block, MAX_BLOCK_TEXT};

    const KEPT: &str = "1Chapter I.\n2A Beginning\nFIt was _late_ when he came.\n\
        PNobody spoke.\nQDear Sir, come at once.\nVOne line\tand another\nR\nPThen morning.\n";

    #[test]
    fn a_kept_text_reads_back_as_the_blocks_it_was_written_from() {
        let read: Vec<_> = blocks(KEPT).map(|block| block.kind).collect();
        assert_eq!(
            read,
            [
                Kind::Division,
                Kind::Title,
                Kind::First,
                Kind::Paragraph,
                Kind::Quote,
                Kind::Verse,
                Kind::Rule,
                Kind::Paragraph,
            ]
        );
        for block in blocks(KEPT) {
            assert_eq!(Kind::from_mark(block.kind.mark()), Some(block.kind));
        }
    }

    #[test]
    fn a_line_with_an_unknown_mark_is_passed_over() {
        let read: Vec<_> = blocks("ZSomething new\nPKnown\n\n")
            .map(|block| block.text)
            .collect();
        assert_eq!(read, ["Known"]);
    }

    #[test]
    fn a_reading_has_its_heading_first_and_its_ending_last() {
        let facts = ["Friday 25 December".to_owned()];
        let ending = ["End of part 3".to_owned()];
        let document = document(
            KEPT,
            &Front {
                title: "A Book",
                heading: "Part 3",
                facts: &facts,
                ending: &ending,
                ..Front::default()
            },
        );
        assert_eq!(document.title.as_deref(), Some("A Book"));
        assert_eq!(document.author, None);
        assert_eq!(document.blocks[0].text(), Some("Part 3"));
        assert_eq!(document.blocks[1].text(), Some("Friday 25 December"));
        assert_eq!(
            document.blocks.last().and_then(Block::text),
            Some("End of part 3")
        );
        assert!(document.rich.keys().all(|at| *at < document.blocks.len()));
    }

    #[test]
    fn only_a_paragraph_that_follows_another_is_indented() {
        let document = document("FOne.\nPTwo.\nSThree.\n", &Front::default());
        let indents: Vec<_> = document
            .rich
            .values()
            .map(|block| block.style.first_line_indent_em)
            .collect();
        assert_eq!(indents, [0, super::INDENT, 0]);
        assert_eq!(document.rich[&2].style.margin_before_em, super::SCENE_GAP);
    }

    #[test]
    fn a_reading_that_opens_in_the_middle_of_a_chapter_opens_flush() {
        let document = document("PTwo.\nPThree.\n", &Front::default());
        assert_eq!(document.rich[&0].style.first_line_indent_em, 0);
        assert_eq!(document.rich[&1].style.first_line_indent_em, super::INDENT);
    }

    #[test]
    fn underscores_become_italics_and_a_lone_one_disappears() {
        let spans = emphasised("It was _very_ late");
        assert_eq!(spans.len(), 3);
        assert!(spans[1].style.emphasis);
        assert_eq!(spans[1].text, "very");
        let spans = emphasised("It was _very late");
        assert!(spans.iter().all(|span| !span.style.emphasis));
        assert_eq!(super::joined(&spans), "It was very late");
    }

    #[test]
    fn the_words_of_a_block_are_the_words_of_its_spans() {
        let document = document(KEPT, &Front::default());
        for (at, rich) in &document.rich {
            assert_eq!(
                document.blocks[*at].text(),
                Some(super::joined(&rich.spans).as_str())
            );
        }
    }

    #[test]
    fn a_paragraph_too_long_for_one_block_is_cut_at_a_space() {
        let text = "word ".repeat(MAX_BLOCK_TEXT / 4);
        let cut = pieces(&text);
        assert!(cut.len() > 1);
        assert!(cut.iter().all(|piece| piece.len() <= MAX_BLOCK_TEXT));
        assert!(cut.iter().all(|piece| !piece.starts_with(' ')));
    }
}
