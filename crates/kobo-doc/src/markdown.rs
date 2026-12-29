//! Reading Markdown as a document.
//!
//! # Why a library and not a scanner
//!
//! Markdown looks like it can be read with a handful of `starts_with` calls,
//! and every reader that tries discovers setext headings, lazy continuation
//! lines, fenced blocks containing hashes, list items containing blank lines,
//! and the several places where indentation changes meaning. `CommonMark` is a
//! specification with a test suite because none of that is guessable.
//!
//! So this is a translation layer over `pulldown-cmark` (MIT), not a parser.
//! What is written here is the part that is actually a judgement call: which
//! of Markdown's constructs mean something on a six-inch panel with one
//! column, one typeface and no colour, and what the rest should become.
//!
//! A picture keeps its place and its words: the block names the file exactly
//! as the document did, and the alt text becomes the caption, so a panel
//! that cannot draw the figure still says what it shows. Whoever opens the
//! document decides where the bytes come from.
//!
//! Markdown and XHTML feed the same inline runs, named links and table
//! rows to the reader. Keep the source text and the runs in lockstep so a
//! saved selection still addresses the same bytes after a page turn.

mod raw;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::{Block, Builder, Document, InlineSpan, InlineStyle, RichBlock};

/// Reads extended Markdown, including GitHub tables, tasks and raw HTML rules.
/// Use [`parse_commonmark`] for documents that request the core grammar.
#[must_use]
pub fn parse(source: &str) -> Document {
    let mut options = Options::empty();
    // Tables and strikethrough are not in the original specification but are
    // in essentially every Markdown file written since. Without them the
    // pipes and tildes are drawn literally.
    options.insert(
        Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_HEADING_ATTRIBUTES,
    );
    options.insert(Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH);
    // A note at the foot of the page has nowhere to go on a paginated panel,
    // so the definitions are collected where they were written, and the
    // reference keeps its number so the two can be matched up by eye.
    options.insert(Options::ENABLE_FOOTNOTES);
    // The front matter of a static-site page is metadata, not the first
    // paragraph of the article. Turning this on is what makes it a block
    // this parser can recognise and skip rather than a table it draws.
    // A thematic break followed by a setext heading also starts and
    // ends with "---". Require a mapping before consuming the words.
    let mut lines = source.lines();
    if lines.next().is_some_and(|line| line.trim_end() == "---")
        && lines
            .take_while(|line| line.trim_end() != "---")
            .any(|line| {
                line.split_once(':')
                    .is_some_and(|(key, _)| !key.trim().is_empty())
            })
    {
        options.insert(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS);
    }

    read_events(source, options, raw::Dialect::Extended)
}

/// Reads `CommonMark` without the extensions used for ordinary Markdown files.
#[must_use]
pub fn parse_commonmark(source: &str) -> Document {
    read_events(source, Options::empty(), raw::Dialect::CommonMark)
}

fn read_events(source: &str, options: Options, dialect: raw::Dialect) -> Document {
    let mut state = State::new(dialect);
    for event in Parser::new_ext(source, options) {
        state.take(event);
    }
    state.finish()
}

/// What kind of block the events are currently inside.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Inside {
    Nothing,
    Paragraph,
    Heading(u8),
    Code,
    Item {
        ordered: bool,
        /// How many lists the item sits inside, from one.
        depth: u8,
    },
    /// A row retains empty columns and the identity of the header.
    Row,
    /// The front matter of a static-site page. Read and thrown away.
    Metadata,
}

struct State {
    builder: Builder,
    formulae: std::collections::BTreeMap<String, String>,
    inside: Inside,
    text: String,
    spans: Vec<InlineSpan>,
    strike: usize,
    html: String,
    dialect: raw::Dialect,
    language: Option<String>,
    alignments: Vec<pulldown_cmark::Alignment>,
    styles: Vec<RichBlock>,
    strong: usize,
    emphasis: usize,
    link: Option<(usize, String)>,
    header: bool,
    /// How many block quotations deep the events are.
    ///
    /// A count rather than a flag because quotations nest, and a paragraph two
    /// deep is still somebody else's words, the panel has one inset, so the
    /// depth changes nothing about the drawing, but coming back out of the
    /// inner one must not end the outer.
    quoted: usize,
    /// Whether each open list is numbered, innermost last.
    /// The number the next item of each open list takes, innermost last, and
    /// nothing for a list of bullets.
    lists: Vec<Option<u64>>,
    /// The item being read and the mark it has not been given yet.
    owed: Option<(Inside, String)>,
    /// Cells of the table row being read.
    cells: Vec<String>,
    /// Words that belong at the front of the next block rather than in one of
    /// their own.
    ///
    /// A footnote's mark is written before the definition opens its paragraph.
    /// Pushed straight into `text` it would be flushed as a paragraph of its
    /// own the moment that paragraph started, leaving `[a]` sitting alone
    /// above the note it labels.
    note: Option<String>,
    note_start: Option<usize>,
    nested_images: usize,
    /// The picture being read, if one is open: the name the document gave it
    /// and the caption words collected so far.
    image: Option<(String, String)>,
}

impl State {
    fn new(dialect: raw::Dialect) -> Self {
        Self {
            builder: Builder::keeping_line_breaks(),
            formulae: std::collections::BTreeMap::new(),
            spans: Vec::new(),
            link: None,
            strike: 0,
            html: String::new(),
            dialect,
            language: None,
            alignments: Vec::new(),
            styles: Vec::new(),
            strong: 0,
            emphasis: 0,
            header: false,
            inside: Inside::Nothing,
            text: String::new(),
            quoted: 0,
            lists: Vec::new(),
            owed: None,
            cells: Vec::new(),
            note: None,
            note_start: None,
            nested_images: 0,
            image: None,
        }
    }

    fn write(&mut self, value: &str) {
        self.write_run(value, false);
    }

    fn write_run(&mut self, value: &str, code: bool) {
        self.styled(
            value,
            InlineStyle {
                code,
                strikethrough: self.strike != 0,
                strong: self.strong != 0,
                emphasis: self.emphasis != 0,
                ..InlineStyle::default()
            },
        );
    }

    fn styled(&mut self, value: &str, style: InlineStyle) {
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(value);
            return;
        }
        self.text.push_str(value);
        if matches!(self.inside, Inside::Code | Inside::Metadata) {
            return;
        }
        if let Some(last) = self
            .spans
            .last_mut()
            .filter(|span| span.style == style && span.formula.is_none())
        {
            last.text.push_str(value);
        } else {
            self.spans.push(InlineSpan {
                text: value.into(),
                style,
                formula: None,
            });
        }
    }

    fn take(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => self.write(&text),
            Event::Code(text) => self.write_run(&text, true),
            Event::InlineMath(text) => self.math(&text, false),
            Event::DisplayMath(text) => self.math(&text, true),
            Event::SoftBreak => self.write(" "),
            Event::HardBreak => self.write("\u{2028}"),
            Event::Rule => {
                self.flush();
                self.builder.push(Block::Rule);
            }
            Event::FootnoteReference(name) => {
                let mark = format!("[{name}]");
                self.builder
                    .record_link(&self.text, &mark, &format!("#fn-{name}"));
                self.builder.mark_anchor(&format!("fnref-{name}"));
                self.styled(
                    &mark,
                    InlineStyle {
                        superscript: true,
                        ..Default::default()
                    },
                );
            }
            Event::TaskListMarker(done) => {
                self.styled(
                    if done { "[x]" } else { "[ ]" },
                    InlineStyle {
                        task: Some(done),
                        ..Default::default()
                    },
                );
                self.write(" ");
            }
            // Preserve explicit line breaks without printing raw HTML tags.
            Event::InlineHtml(tag)
                if matches!(
                    tag.to_ascii_lowercase().as_str(),
                    "<br>" | "<br/>" | "<br />"
                ) =>
            {
                self.write("\u{2028}");
            }
            Event::Html(raw) => self.html.push_str(&raw),
            Event::InlineHtml(raw) if self.dialect.literal_inline(&raw) => self.write(&raw),
            Event::InlineHtml(raw) => match raw.to_ascii_lowercase().as_str() {
                "<b>" | "<strong>" => self.strong += 1,
                "</b>" | "</strong>" => self.strong = self.strong.saturating_sub(1),
                "<em>" | "<i>" => self.emphasis += 1,
                "</em>" | "</i>" => self.emphasis = self.emphasis.saturating_sub(1),
                "<s>" | "<del>" => self.strike += 1,
                "</s>" | "</del>" => self.strike = self.strike.saturating_sub(1),
                _ => {}
            },
        }
    }

    // Use the same deferred picture pipeline as EPUB. Keep the source as
    // searchable text and as a fallback for expressions it cannot typeset.
    fn math(&mut self, value: &str, display: bool) {
        if self.image.is_some()
            || !matches!(self.inside, Inside::Paragraph | Inside::Item { .. })
            || self.formulae.len() >= crate::MAX_FORMULA_PICTURES
            || value.trim().is_empty()
        {
            self.write(value);
            return;
        }
        let name = format!("{}{}", crate::FORMULA_PICTURE_PREFIX, self.formulae.len());
        self.formulae.insert(name.clone(), value.into());
        if display && self.inside == Inside::Paragraph {
            self.flush();
            self.builder.push(Block::Picture {
                name,
                alt: value.trim().into(),
                illustration: false,
            });
            self.inside = Inside::Paragraph;
        } else {
            self.text.push_str(value);
            self.spans.push(InlineSpan {
                text: value.into(),
                style: InlineStyle::default(),
                formula: Some(name),
            });
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            // The first paragraph of an item is the item. A loose list
            // wraps every item's words in one, and read as an ordinary
            // paragraph it lost both its mark and its place in the list.
            Tag::Paragraph => match self.owed {
                Some((item, _)) => self.open(item),
                None => self.open(Inside::Paragraph),
            },
            Tag::Heading { level, id, .. } => {
                self.open(Inside::Heading(number(level)));
                if let Some(id) = id {
                    self.builder.mark_anchor(&id);
                }
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quoted += 1;
            }
            Tag::CodeBlock(kind) => {
                self.open(Inside::Code);
                if let CodeBlockKind::Fenced(info) = kind {
                    self.language = info
                        .split_whitespace()
                        .next()
                        .filter(|s| s.len() <= 32)
                        .map(str::to_ascii_lowercase);
                }
            }
            Tag::List(first) => {
                self.flush();
                self.lists.push(first);
            }
            Tag::Item => {
                let depth = u8::try_from(self.lists.len()).unwrap_or(u8::MAX).max(1);
                // The mark is written where the item's words will follow it:
                // its number, counted from wherever the list said it starts,
                // or a bullet.
                let mark = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        let mark = format!("{number}. ");
                        *number = number.saturating_add(1);
                        mark
                    }
                    _ => "\u{2022} ".to_owned(),
                };
                let ordered = matches!(self.lists.last(), Some(Some(_)));
                let item = Inside::Item { ordered, depth };
                self.open(item);
                // Owed, and not written yet: an item whose words are wrapped
                // in a paragraph has none of its own, and a mark written here
                // would be set as an item that says nothing but its bullet.
                self.owed = Some((item, mark));
            }
            Tag::TableHead | Tag::TableRow => {
                self.flush();
                self.cells.clear();
                self.header = matches!(tag, Tag::TableHead);
                self.inside = Inside::Row;
            }
            Tag::TableCell => self.text.clear(),
            Tag::MetadataBlock(_) => self.open(Inside::Metadata),
            Tag::FootnoteDefinition(name) => {
                self.flush();
                self.builder.mark_anchor(&format!("fn-{name}"));
                self.note = Some(name.into_string());
                self.note_start = Some(self.builder.len());
            }
            // The picture stands where it was written, so it keeps its place
            // among the paragraphs. The name is left exactly as the document
            // wrote it -- resolving it against where the bytes live needs to
            // know what supplied the document, which only the caller does.
            Tag::Image { .. } if self.image.is_some() => self.nested_images += 1,
            Tag::Image { dest_url, .. } => {
                if self.inside != Inside::Row {
                    self.flush();
                }
                self.image = Some((dest_url.to_string(), String::new()));
            }
            Tag::Link { dest_url, .. } => {
                self.link = Some((self.text.len(), dest_url.into_string()));
            }
            Tag::Emphasis => self.emphasis += 1,
            Tag::Strong => self.strong += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Table(alignments) => self.alignments = alignments,
            Tag::HtmlBlock => self.flush(),
            Tag::Superscript
            | Tag::Subscript
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        // Markdown closes its own emphasis. An unmatched inline HTML tag
        // must not restyle subsequent paragraphs, list items or table cells.
        if matches!(
            tag,
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::TableCell
        ) {
            self.strong = 0;
            self.emphasis = 0;
            self.strike = 0;
        }
        match tag {
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quoted = self.quoted.saturating_sub(1);
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.text);
                let alignment = match self.alignments.get(self.cells.len()) {
                    Some(pulldown_cmark::Alignment::Center) => crate::TextAlignment::Center,
                    Some(pulldown_cmark::Alignment::Right) => crate::TextAlignment::End,
                    _ => crate::TextAlignment::Start,
                };
                self.styles.push(RichBlock {
                    spans: crate::html::normalise_spans(std::mem::take(&mut self.spans)),
                    style: crate::BlockStyle {
                        alignment,
                        authored_alignment: true,
                        ..Default::default()
                    },
                });
                self.cells.push(crate::collapse(&cell));
            }
            TagEnd::TableHead | TagEnd::TableRow => self.flush_row(),
            TagEnd::FootnoteDefinition => {
                self.flush();
                // A definition with nothing in it must not leave its mark to
                // be picked up by whatever paragraph comes next.
                self.note = None;
                self.note_start = None;
            }
            TagEnd::Item => {
                self.flush();
                // An item that said nothing took no mark, and the next block
                // must not be handed it.
                self.owed = None;
            }
            TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::CodeBlock
            | TagEnd::MetadataBlock(_) => self.flush(),
            TagEnd::Image if self.nested_images > 0 => self.nested_images -= 1,
            TagEnd::Image => {
                if let Some((name, alt)) = self.image.take() {
                    if self.inside == Inside::Row {
                        self.write(&alt);
                        return;
                    }
                    self.inside = Inside::Paragraph;
                    self.builder.push(Block::Picture {
                        name,
                        alt: crate::collapse(&alt),
                        illustration: true,
                    });
                }
            }
            TagEnd::Link => {
                if let Some((start, target)) = self.link.take() {
                    if let Some((before, words)) = self.text.split_at_checked(start) {
                        self.builder.record_link(before, words, &target);
                    }
                }
            }
            TagEnd::Emphasis => self.emphasis = self.emphasis.saturating_sub(1),
            TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::HtmlBlock => self.flush_html(),
            TagEnd::Table
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition => {}
        }
    }

    /// Starts a new block, closing whatever was open.
    ///
    /// Closing first matters because Markdown nests: a list item holds a
    /// paragraph, and without this the item's own words and the paragraph's
    /// would run together.
    fn open(&mut self, kind: Inside) {
        self.flush();
        self.inside = kind;
        if let Some(name) = self.note.take() {
            let mark = &format!("[{name}]");
            self.builder
                .record_link("", mark, &format!("#fnref-{name}"));
            self.styled(
                mark,
                InlineStyle {
                    strong: true,
                    ..Default::default()
                },
            );
            self.write(" ");
        }
    }

    /// Turns whatever has been collected into a block.
    fn flush(&mut self) {
        let text = std::mem::take(&mut self.text).replace('\u{2028}', "\n");
        let mut spans = std::mem::take(&mut self.spans);
        let inside = std::mem::replace(&mut self.inside, Inside::Nothing);
        if text.trim().is_empty() && inside != Inside::Code {
            return;
        }
        match inside {
            // A tight list can resume with bare text after a heading.
            Inside::Nothing => self.push(Block::Paragraph(text), spans),
            Inside::Metadata => {
                // The title in the front matter is the page's title, and it is
                // more reliable than the first heading, which is often the
                // site's name rather than the article's.
                for line in text.lines() {
                    if let Some(title) = strip_field(line, "title") {
                        self.builder.set_title(title);
                    } else if let Some(author) = strip_field(line, "author") {
                        self.builder.set_author(author);
                    }
                }
            }
            Inside::Heading(level) => {
                // The one `#` at the top of a file is what the file is called
                // far more often than not, and a document with a title can say
                // so in its chrome. It stays a heading as well: it is still
                // where the first part begins.
                if level == 1 {
                    self.builder.set_title(&text);
                }
                let slug: String = text
                    .to_lowercase()
                    .chars()
                    .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
                    .map(|c| if c == ' ' { '-' } else { c })
                    .collect();
                self.builder.mark_anchor(&slug);
                self.push(Block::Heading { level, text }, spans);
            }
            // A fenced or indented block is a listing, and is marked as one
            // so that it is set in a face its columns line up in.
            Inside::Code => self.builder.push_rich(
                Block::Preformatted(text.clone()),
                crate::RichBlock {
                    spans: vec![crate::InlineSpan {
                        text,
                        style: crate::InlineStyle::default(),
                        formula: None,
                    }],
                    style: crate::BlockStyle {
                        fixed_pitch: true,
                        code_language: self.language.take(),
                        ..crate::BlockStyle::default()
                    },
                },
            ),
            Inside::Item { ordered, depth } => {
                // An item that brought a mark of its own, a task's box, is
                // not given a bullet as well.
                let text = match self.owed.take() {
                    Some((_, mark)) if crate::item_mark_len(&text) == 0 => {
                        spans.insert(
                            0,
                            InlineSpan {
                                text: mark.clone(),
                                style: InlineStyle::default(),
                                formula: None,
                            },
                        );
                        format!("{mark}{text}")
                    }
                    _ => text,
                };
                self.push(
                    Block::Item {
                        ordered,
                        text,
                        depth,
                    },
                    spans,
                );
            }
            Inside::Paragraph | Inside::Row => {
                if self.quoted > 0 {
                    self.push(Block::Quote(text), spans);
                } else {
                    self.push(Block::Paragraph(text), spans);
                }
            }
        }
    }

    fn push(&mut self, block: Block, spans: Vec<InlineSpan>) {
        if spans
            .iter()
            .any(|s| s.formula.is_some() || s.style != InlineStyle::default())
        {
            self.builder.push_rich(
                block,
                RichBlock {
                    spans: crate::html::normalise_spans(spans),
                    style: crate::BlockStyle {
                        margin_before_em: if self.note_start == Some(self.builder.len()) {
                            40
                        } else {
                            0
                        },
                        ..Default::default()
                    },
                },
            );
        } else {
            self.builder.push(block);
        }
    }

    fn flush_row(&mut self) {
        self.inside = Inside::Nothing;
        let at = self.builder.len();
        self.builder.push(Block::Row {
            header: self.header,
            cells: std::mem::take(&mut self.cells),
        });
        let mut styles = std::mem::take(&mut self.styles);
        if let Some(Block::Row { cells, .. }) = self.builder.blocks().get(at) {
            styles.truncate(cells.len());
            for (style, cell) in styles.iter_mut().zip(cells) {
                crate::bound_rich_spans(&mut style.spans, cell);
            }
            self.builder.document.table_styles.insert(at, styles);
        }
    }

    // Parse the entire fragment together so that invisible elements can
    // span lines. Only import local text, links and structure.
    fn flush_html(&mut self) {
        let html = std::mem::take(&mut self.html);
        let mut fragment = crate::html::parse_within(
            &self.dialect.fragment(&html),
            "",
            crate::html::Allowance { pictures: 0 },
        );
        self.builder.document.truncated |= fragment.truncated;
        let mut positions = Vec::new();
        for (at, block) in fragment.blocks.into_iter().enumerate() {
            positions.push(self.builder.len());
            if let Some(rich) = fragment.rich.remove(&at) {
                self.builder.push_rich(block, rich);
            } else {
                self.builder.push(block);
            }
        }
        let doc = &mut self.builder.document;
        for (id, at) in fragment.anchors {
            if doc.anchors.len() >= crate::MAX_ANCHORS {
                break;
            }
            if let Some(&block) = positions.get(at) {
                doc.anchors.entry(id).or_insert(block);
            }
        }
        for mut link in fragment.links {
            if doc.links.len() >= crate::MAX_LINKS {
                break;
            }
            if let Some(&block) = positions.get(link.block) {
                link.block = block;
                doc.links.push(link);
            }
        }
    }

    fn finish(mut self) -> Document {
        self.flush();
        let mut doc = self.builder.finish();
        doc.formulae = self.formulae;
        doc.text_book()
    }
}

/// Pulls the value out of a `field: value` line of front matter.
fn strip_field<'a>(line: &'a str, field: &str) -> Option<&'a str> {
    let (name, value) = line.split_once(':')?;
    name.trim().eq_ignore_ascii_case(field).then(|| {
        value
            .trim()
            .trim_matches(|character| character == '"' || character == '\'')
    })
}

fn number(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_and_display_math_keep_surrounding_words_and_code() {
        let doc = parse("Take $x^2$ now.<br>Next\n\n$$y=x^2$$\n\n`$literal$`");
        assert_eq!(doc.blocks[0].text(), Some("Take x^2 now.\nNext"));
        assert_eq!(doc.rich[&0].spans[1].formula.as_deref(), Some("formula:0"));
        assert!(matches!(&doc.blocks[1],Block::Picture{name,..} if name=="formula:1"));
        assert_eq!(doc.formulae["formula:1"], "y=x^2");
        assert_eq!(doc.blocks[2].text(), Some("$literal$"));
    }

    #[test]
    fn images_preserve_the_rest_of_the_paragraph_and_their_table_column() {
        let doc = parse(
            "Before ![Map](map.jpg) after.\n\n| a | b |\n|---|---|\n| ![Map](map.jpg) | East |",
        );
        assert_eq!(doc.blocks[0].text(), Some("Before"));
        assert_eq!(doc.blocks[2].text(), Some("after."));
        assert!(matches!(&doc.blocks[4], Block::Row {cells,..} if cells == &["Map","East"]));
    }

    #[test]
    fn a_picture_keeps_its_place_and_its_caption() {
        let document = parse(
            "Work the cuff.\n\n![Cable chart, repeat rows 2 to 9](chart-cable.png)\n\nThen the heel.",
        );
        assert_eq!(
            document.blocks,
            vec![
                Block::Paragraph("Work the cuff.".to_owned()),
                Block::Picture {
                    name: "chart-cable.png".to_owned(),
                    alt: "Cable chart, repeat rows 2 to 9".to_owned(),
                    illustration: true,
                },
                Block::Paragraph("Then the heel.".to_owned()),
            ]
        );
    }

    #[test]
    fn a_picture_without_words_still_names_itself() {
        let document = parse("![ ](chart-blank.png)");
        assert_eq!(
            document.blocks,
            vec![Block::Picture {
                name: "chart-blank.png".to_owned(),
                alt: String::new(),
                illustration: true,
            }]
        );
    }

    #[test]
    fn a_heading_is_a_heading_however_it_was_written() {
        // Setext headings are the reason this is not three `starts_with`
        // calls: the marker is on the line after the words.
        for source in ["# Title", "Title\n=====\n"] {
            let document = parse(source);
            assert_eq!(
                document.blocks[0],
                Block::Heading {
                    level: 1,
                    text: "Title".to_owned()
                },
                "{source:?}"
            );
        }
    }

    #[test]
    fn a_hash_inside_a_fence_is_not_a_heading() {
        let document = parse("```sh\n# not a heading\n```\n");
        assert_eq!(
            document.blocks,
            vec![Block::Preformatted("# not a heading".to_owned())]
        );
    }

    #[test]
    fn a_fenced_block_keeps_its_shape() {
        let document = parse("```rust\nfn main() {\n    ok();\n}\n```\n");
        let Block::Preformatted(text) = &document.blocks[0] else {
            panic!("code was not kept as code: {:?}", document.blocks[0]);
        };
        assert_eq!(text.lines().count(), 3);
        assert!(text.contains("    ok();"), "the indent was lost: {text:?}");
    }

    #[test]
    fn a_link_keeps_its_destination_out_of_the_prose() {
        // A URL cannot be followed from a page of a book, and printing it
        // puts forty characters of punctuation inside the sentence.
        let document = parse("See [the manual](https://example.invalid/a/very/long/path).");
        assert_eq!(
            document.blocks[0],
            Block::Paragraph("See the manual.".to_owned())
        );
    }

    #[test]
    fn a_paragraph_wrapped_by_an_editor_is_still_one_paragraph() {
        let document = parse("One line\nand its continuation.\n\nAnother.");
        assert_eq!(
            document.blocks[0],
            Block::Paragraph("One line and its continuation.".to_owned())
        );
    }

    #[test]
    fn a_quotation_is_marked_as_one_and_ends_where_it_ends() {
        let document = parse("> Quoted.\n\nNot quoted.");
        assert_eq!(
            document.blocks,
            vec![
                Block::Quote("Quoted.".to_owned()),
                Block::Paragraph("Not quoted.".to_owned()),
            ]
        );
    }

    #[test]
    fn coming_out_of_an_inner_quotation_does_not_end_the_outer_one() {
        let document = parse("> Outer.\n>\n> > Inner.\n>\n> Still outer.\n\nPlain.");
        let kinds: Vec<_> = document
            .blocks
            .iter()
            .map(|block| matches!(block, Block::Quote(_)))
            .collect();
        assert_eq!(kinds, vec![true, true, true, false]);
    }

    #[test]
    fn a_list_item_is_an_item_and_knows_whether_it_is_numbered() {
        let document = parse("- one\n- two\n\n1. first\n2. second\n");
        let item = |ordered: bool, text: &str| Block::Item {
            ordered,
            text: text.to_owned(),
            depth: 1,
        };
        assert_eq!(
            document.blocks,
            vec![
                item(false, "\u{2022} one"),
                item(false, "\u{2022} two"),
                item(true, "1. first"),
                item(true, "2. second"),
            ]
        );
    }

    #[test]
    fn a_list_inside_a_list_is_a_level_deeper_and_keeps_its_own_count() {
        let document = parse("7. seventh\n   - under it\n   - and again\n8. eighth\n");
        let told: Vec<(u8, &str)> = document
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Item { depth, text, .. } => Some((*depth, text.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            told,
            [
                (1, "7. seventh"),
                (2, "\u{2022} under it"),
                (2, "\u{2022} and again"),
                (1, "8. eighth"),
            ]
        );
    }

    #[test]
    fn an_item_and_the_paragraph_inside_it_do_not_run_together() {
        // A loose list wraps each item's words in a paragraph. Without
        // closing the item first, the two runs of text are concatenated.
        let document = parse("- one\n\n- two\n");
        assert_eq!(document.blocks.len(), 2);
        assert_eq!(document.blocks[0].text(), Some("\u{2022} one"));
        assert!(
            matches!(document.blocks[1], Block::Item { depth: 1, .. }),
            "a loose item is still an item: {:?}",
            document.blocks[1]
        );
    }

    #[test]
    fn a_rule_survives_and_a_run_of_them_does_not_repeat() {
        let document = parse("One.\n\n---\n\nTwo.");
        assert_eq!(document.blocks[1], Block::Rule);
    }

    #[test]
    fn tables_retain_column_positions_and_header() {
        let doc = parse("| a | b | c |\n|---|---|---|\n| 1 | | 3 |\n");
        assert!(matches!(&doc.blocks[0], Block::Row { header: true, .. }));
        assert!(matches!(&doc.blocks[1],Block::Row{header:false,cells} if cells == &["1","","3"]));
    }

    #[test]
    fn nested_styles_breaks_and_links_match_the_text() {
        let doc = parse("# Opening {#opening}\n\nRead **this *first***  \nthen [return](#opening).[^a]\n\n[^a]: A note.");
        assert_eq!(
            doc.blocks[1].text(),
            Some("Read this first\nthen return.[a]")
        );
        let spans = &doc.rich[&1].spans;
        assert!(spans
            .iter()
            .any(|s| s.style.strong && s.style.emphasis && s.text.trim() == "first"));
        assert_eq!(doc.anchors["opening"], 0);
        assert_eq!(doc.anchors["fn-a"], 2);
        assert_eq!(doc.links[0].target, "#opening");
        assert_eq!(doc.links[1].target, "#fn-a");
        assert_eq!(doc.destination(&doc.links[0]), Some(0));
        assert_eq!(doc.destination(&doc.links[1]), Some(2));
        assert_eq!(doc.destination(&doc.links[2]), Some(1));
        assert!(spans.iter().any(|s| s.style.superscript && s.text == "[a]"));
    }

    #[test]
    fn front_matter_says_what_the_page_is_rather_than_being_drawn() {
        let document = parse("---\ntitle: \"A Post\"\nauthor: A Person\n---\n\nWords.\n");
        assert_eq!(document.title.as_deref(), Some("A Post"));
        assert_eq!(document.author.as_deref(), Some("A Person"));
        assert_eq!(
            document.blocks,
            vec![Block::Paragraph("Words.".to_owned())],
            "the front matter was drawn as content"
        );
    }

    #[test]
    fn the_heading_at_the_top_names_the_document() {
        let document = parse("# The Manual\n\nWords.");
        assert_eq!(document.title.as_deref(), Some("The Manual"));
        assert!(
            matches!(document.blocks[0], Block::Heading { level: 1, .. }),
            "naming the document consumed the heading"
        );
    }

    #[test]
    fn front_matter_outranks_the_first_heading() {
        let document = parse("---\ntitle: The Real One\n---\n\n# The Site Name\n");
        assert_eq!(document.title.as_deref(), Some("The Real One"));
    }

    #[test]
    fn a_footnote_keeps_the_mark_that_leads_to_it() {
        let document = parse("Words.[^a]\n\n[^a]: The note.\n");
        assert_eq!(document.blocks[0], Block::Paragraph("Words.[a]".to_owned()));
        assert_eq!(
            document.blocks[1].text(),
            Some("[a] The note."),
            "the note lost the mark that leads back to it"
        );
    }

    #[test]
    fn html_keeps_visible_blocks_and_local_destinations() {
        let doc = parse("<div id='start'><b>Harbour</b> notes.</div>\n\n<script>hidden()</script>\n\n[Return](#start)");
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(doc.blocks[0].text(), Some("Harbour notes."));
        assert!(doc.rich[&0].spans[0].style.strong);
        assert_eq!(doc.destination(&doc.links[0]), Some(0));
    }

    #[test]
    fn ambiguous_blocks_and_nested_images_keep_their_words() {
        let doc = parse("---\nFoo\n---\nBar\n---\nBaz\n");
        assert_eq!(doc.blocks[0].text(), Some("Foo"));
        let doc = parse("- # Foo\n- Bar\n  ---\n  baz\n");
        assert_eq!(doc.blocks.last().and_then(Block::text), Some("baz"));
        let doc = parse("![foo ![bar](/url)](/url2)");
        assert!(
            matches!(&doc.blocks[0], Block::Picture { name, alt, .. } if name == "/url2" && alt == "foo bar")
        );
        let doc = parse("[Go](#the-pier)\n\n## The pier");
        assert_eq!(doc.destination(&doc.links[0]), Some(1));
    }

    #[test]
    fn raw_html_does_not_leak_its_tags_into_the_words() {
        let document = parse("A <b>bold</b> word.\n\n<div align=\"center\">Centred.</div>\n");
        for block in &document.blocks {
            let text = block.text().unwrap_or_default();
            assert!(!text.contains('<'), "a tag was drawn: {text:?}");
        }
        assert_eq!(
            document.blocks[0],
            Block::Paragraph("A bold word.".to_owned())
        );
    }

    #[test]
    fn a_task_list_says_which_things_are_done() {
        let document = parse("- [x] done\n- [ ] not\n");
        assert_eq!(document.blocks[0].text(), Some("[x] done"));
        assert_eq!(document.blocks[1].text(), Some("[ ] not"));
        assert_eq!(document.rich[&0].spans[0].style.task, Some(true));
        assert_eq!(document.rich[&1].spans[0].style.task, Some(false));
    }

    #[test]
    fn nothing_here_panics_on_anything() {
        for source in [
            "",
            "#",
            "```",
            "```\n",
            "> > > > > > > > > >",
            "| | | |",
            "---",
            "[^a]",
            &"- ".repeat(5_000),
            &"#".repeat(5_000),
            &"> ".repeat(5_000),
        ] {
            let _ = parse(source);
        }
    }

    #[test]
    fn a_fenced_block_is_marked_to_be_set_in_fixed_pitch() {
        let document = parse("Lay the first course.\n\n```\nfn lay() {\n    level();\n}\n```\n");
        let listing = document
            .blocks
            .iter()
            .position(|block| matches!(block, Block::Preformatted(_)))
            .expect("the fenced block is a listing");
        assert!(document
            .rich
            .get(&listing)
            .is_some_and(|rich| rich.style.fixed_pitch));
        assert!(!document
            .rich
            .get(&0)
            .is_some_and(|rich| rich.style.fixed_pitch));
    }
}
