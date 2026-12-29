//! A title leaf has one display title, even when every line is an HTML heading.

use crate::{action, fits_with, index_of, Kind, Locator, Piece, Reader};
use kobo_doc::{Block, Document};
use kobo_sdk::ScreenBuilder;
use kobo_ui::{
    BandAlign, Chrome, DisplayMetrics, FontSize, Glyph, ParagraphAlignment, ParagraphPresentation,
    ProseArea, RichTextSpan, SlotWidth, Space, TextPresentation,
};
use std::collections::{BTreeMap, BTreeSet};

impl Reader {
    pub(super) fn title_leaf(
        &self,
        screen: &ScreenBuilder,
        pieces: &[Piece],
    ) -> Option<ScreenBuilder> {
        if pieces.iter().any(|p| {
            self.document
                .rich
                .get(&crate::index_of(p.block))
                .is_some_and(|r| r.style.vertical.is_some() || !r.style.readings.is_empty())
        }) {
            return None;
        }

        let range = self.document.title_page.as_ref()?;
        let pieces = match pieces {
            [body @ .., rule] if rule.kind == Kind::Rule => body,
            _ => pieces,
        };
        // Large type or a short landscape panel may already have split it.
        // Use ordinary flow in that case, keeping every line and its place.
        if self.problem.is_some()
            || pieces.len() != range.len()
            || !pieces.iter().zip(range.clone()).all(|(p, i)| {
                index_of(p.block) == i
                    && self.document.blocks.get(i).and_then(kobo_doc::Block::text)
                        == Some(p.text.as_str())
            })
        {
            return None;
        }
        let (title, rest) = pieces.split_first()?;
        let mut leaf = screen.clone().fill().heading(&title.text);
        let credit = |piece: &Piece| {
            piece
                .text
                .split_whitespace()
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case("by"))
                || self
                    .document
                    .author
                    .as_ref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(&piece.text))
        };
        let centered = ParagraphPresentation {
            alignment: ParagraphAlignment::Center,
            ..ParagraphPresentation::PLAIN
        };
        // Supplement an exact main title only when there is no other
        // candidate for the subtitle in the published text.
        if self.document.title.as_ref() == Some(&title.text) && rest.iter().all(credit) {
            if let Some(subtitle) = &self.document.subtitle {
                leaf = leaf.rich_text(subtitle, emphasis(subtitle), centered);
            }
        }
        for (i, piece) in rest.iter().enumerate() {
            let byline = credit(piece);
            if byline {
                type Slot = fn(ScreenBuilder) -> ScreenBuilder;
                leaf = leaf
                    .spacer(Space::Large)
                    .band(
                        BandAlign::Middle,
                        [
                            (SlotWidth::Fill, std::convert::identity as Slot),
                            (SlotWidth::Fixed(140), ScreenBuilder::divider),
                            (SlotWidth::Fill, std::convert::identity),
                        ],
                    )
                    .spacer(Space::Medium);
            }
            let mut line = piece.clone();
            line.presentation = centered;
            if !byline && i == 0 {
                line.spans = emphasis(&line.text);
            }
            leaf = self.prose(leaf, &line);
        }
        // Slightly above optical centre. A pinned footer already has a fill.
        leaf = leaf.fill();
        if self.memory.full_page {
            leaf = leaf.fill();
        }
        let mut check = self
            .with_place(leaf.clone())
            .build()
            .with_auto_hidden_top_bar(self.memory.full_page);
        check.book_margins = true;
        fits_with(&check, &self.panel, &Chrome::with_back(true)).then_some(leaf)
    }
}

fn emphasis(text: &str) -> Vec<RichTextSpan> {
    vec![RichTextSpan {
        start: 0,
        end: text.len(),
        presentation: TextPresentation {
            emphasis: true,
            ..TextPresentation::default()
        },
    }]
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ContentsRow {
    pub(super) target: Locator,
    prefix: Option<usize>,
}

/// Gutenberg sets many printed contents lists as one link per table row.
/// Only convert a complete run of such rows. A linked value in an ordinary
/// table still belongs under its column heading.
pub(super) fn contents_rows(
    document: &Document,
    chapters: &BTreeSet<usize>,
) -> BTreeMap<usize, ContentsRow> {
    if !(document.is_epub || document.is_text_book) || document.links.is_empty() {
        return BTreeMap::new();
    }
    let mut rows = BTreeMap::new();
    let mut ambiguous = BTreeSet::new();

    for link in &document.links {
        let Some(block @ (Block::Paragraph(_) | Block::Item { .. } | Block::Row { .. })) =
            document.blocks.get(link.block)
        else {
            continue;
        };
        let Some(at) = document.destination(link) else {
            ambiguous.insert(link.block);
            continue;
        };

        let chapter = chapters.contains(&at);
        let full_label = match block {
            Block::Row {
                header: false,
                cells,
            } => {
                (chapter || matches!(document.blocks.get(at), Some(Block::Heading { .. })))
                    && (1..=2).contains(&cells.len())
                    && cells.contains(&link.text)
                    && (cells.len() == 1 || (chapter && cells[0].chars().count() <= 24))
            }
            // A nav list retains its original levels. Only accept whole
            // labels pointing into the book's declared chapter tree.
            Block::Item { text, .. } => chapter && text == &link.text,
            Block::Paragraph(text) => {
                document
                    .rich
                    .get(&link.block)
                    .is_some_and(|rich| rich.style.contents_entry)
                    && text.trim() == link.text.trim()
            }
            _ => false,
        };
        if !full_label {
            ambiguous.insert(link.block);
            continue;
        }
        if let Ok(target) = Locator::try_from(at) {
            if rows
                .insert(link.block, target)
                .is_some_and(|previous| previous != target)
            {
                ambiguous.insert(link.block);
            }
        }
    }
    for link in &document.outside {
        rows.remove(&link.block);
    }
    rows.retain(|block, _| !ambiguous.contains(block));
    let mut next = 0;
    while let Some((&first, _)) = rows.range(next..).next() {
        // Explicitly labelled paragraphs can be interleaved with part
        // names or ornaments. Only tables need the whole-run check.
        if matches!(document.blocks[first], Block::Paragraph(_)) {
            next = first + 1;
            continue;
        }
        let same_kind = |b: &Block| {
            std::mem::discriminant(b) == std::mem::discriminant(&document.blocks[first])
        };
        let mut start = first;
        while start > 0 && same_kind(&document.blocks[start - 1]) {
            start -= 1;
        }
        next = first
            + document.blocks[first..]
                .iter()
                .take_while(|b| same_kind(b))
                .count();
        if next - start < 2 || rows.range(start..next).count() != next - start {
            for i in start..next {
                rows.remove(&i);
            }
        }
    }
    numbered_rows(document, rows)
}

// A run-in index like "Chapter: I., II., III." shares its label across
// entries. Keep the source intact and repeat that label only on screen.
fn numbered_rows(
    document: &Document,
    rows: BTreeMap<usize, Locator>,
) -> BTreeMap<usize, ContentsRow> {
    let mut prefix = None;
    let mut next = 0;
    rows.into_iter()
        .map(|(index, target)| {
            if index != next {
                prefix = None;
            }
            next = index + 1;
            if let Block::Paragraph(text) = &document.blocks[index] {
                let label = text.trim_end_matches([',', ';', '.']);
                let (name, number) = label.split_once(':').unwrap_or(("", label));
                let number = number.trim();
                if number.is_empty()
                    || !number
                        .chars()
                        .all(|c| c.is_numeric() || "IVXLCDMivxlcdm".contains(c))
                {
                    prefix = None;
                } else if !name.is_empty() {
                    prefix = (name.len() <= 48).then_some(index);
                }
            } else {
                prefix = None;
            }
            (index, ContentsRow { target, prefix })
        })
        .collect()
}

impl ContentsRow {
    fn label(self, document: &Document, text: &str) -> String {
        let label = text.trim_end_matches([',', ';']);
        if let Some((prefix, _)) = self
            .prefix
            .and_then(|i| document.blocks[i].text())
            .and_then(|first| first.split_once(':'))
        {
            let number = label.split_once(':').map_or(label, |(_, n)| n.trim());
            return format!("{} {number}", prefix.trim());
        }
        label.to_owned()
    }
}

pub(super) fn entry(
    block: &Block,
    document: &Document,
    row: ContentsRow,
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Option<(String, i32)> {
    let (title, depth) = match block {
        Block::Row { cells, .. } => (cells.join("  "), 0),
        Block::Paragraph(text) => (row.label(document, text), 0),
        Block::Item { text, depth, .. } => (text.clone(), depth.saturating_sub(1).min(3)),
        _ => return None,
    };
    // Reserve the largest page number before the book has been counted.
    // The label can appear when layout finishes without moving any chapter.
    let width = kobo_ui::row_title_width(metrics, area, "88888", false);
    let inset = (i32::from(depth) * FontSize::Body.line_height_in(area.face)).min(width / 3);
    let lines = kobo_ui::wrap_text_in(&title, width - inset, FontSize::Body, area.face);
    let height = i32::try_from(lines.len())
        .unwrap_or(i32::MAX)
        .saturating_mul(FontSize::Body.line_height_in(area.face))
        .saturating_add(2 * metrics.tenth_mm(2));
    let label = "\u{2003}".repeat(usize::from(depth)) + &title;
    Some((label, height.max(metrics.touch_target_minimum())))
}

impl Reader {
    pub(super) fn contents_on_paper(
        &self,
        screen: ScreenBuilder,
        entries: &[Piece],
    ) -> ScreenBuilder {
        screen.rows_with_trailing(entries.iter().map_while(|piece| {
            let Kind::Contents(target) = piece.kind else {
                return None;
            };
            let page = if self.layout_pending() {
                String::new()
            } else {
                (self.page_holding(target) + 1).to_string()
            };
            Some((
                format!("{}{target}", action::LINK),
                &piece.text,
                "",
                Glyph::Next,
                page,
            ))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Memory, Outcome};
    use kobo_ui::{ActionId, LayoutKind, CLARA_BW_METRICS};

    fn linked_table() -> Document {
        let mut doc = kobo_doc::html::parse(
            r##"<h2>Contents</h2>
            <table><tr><td><a href="#one">One</a></td></tr>
            <tr><td><a href="#two">Two</a></td></tr></table>
            <h2 id="one">One</h2><p>The first chapter.</p>
            <h2 id="two">Two</h2><p>The second chapter.</p>"##,
        );
        doc.is_epub = true;
        for link in &doc.links {
            let block = if link.text == "One" { 3 } else { 5 };
            doc.anchors.insert(link.target.clone(), block);
            doc.contents.push(kobo_doc::Contents {
                title: link.text.clone(),
                block,
                depth: 0,
            });
        }
        doc
    }

    #[test]
    fn numbered_rows_repeat_only_the_label_of_their_own_list() {
        let doc = kobo_doc::html::parse("<p>Part: I.,</p><p>II.,</p><p>Other</p><p>III.</p>");
        let rows = numbered_rows(&doc, BTreeMap::from([(0, 4), (1, 5), (3, 6)]));
        assert_eq!(rows[&0].label(&doc, "Part: I.,"), "Part I.");
        assert_eq!(rows[&1].label(&doc, "II.,"), "Part II.");
        assert_eq!(rows[&3].label(&doc, "III."), "III.");
    }

    #[test]
    fn the_contents_label_after_credits_and_its_rows_stay_inside_the_panel() {
        use std::fmt::Write as _;
        let mut html =
            String::from(r#"<p>Editors</p><nav class="toc"><p><strong>Contents</strong></p><ol>"#);
        for i in 0..25 {
            write!(html, r##"<li><a href="#c{i}">Section {i}</a></li>"##).unwrap();
        }
        html.push_str("</ol></nav>");
        for i in 0..25 {
            write!(html, r#"<h2 id="c{i}">Section {i}</h2>"#).unwrap();
        }
        let mut doc = kobo_doc::html::parse(&html);
        doc.is_epub = true;
        for (i, link) in doc.links.iter().enumerate() {
            let block = 27 + i;
            doc.anchors.insert(link.target.clone(), block);
            doc.contents.push(kobo_doc::Contents {
                title: link.text.clone(),
                block,
                depth: 0,
            });
        }
        let panel = CLARA_BW_METRICS;
        let mut reader = Reader::open(doc, Memory::default(), &panel);
        reader.go_to(1, &panel);
        assert_eq!(reader.page()[0].text, "Contents");
        let mut rows = 0;
        loop {
            let screen = reader.screen("Book");
            assert!(crate::shows_whole(&screen, &panel));
            let layout = screen.layout_with(&panel, &Chrome::with_back(true));
            rows += layout
                .nodes
                .iter()
                .filter(|n| matches!(n.kind, LayoutKind::Row(_)))
                .count();
            if rows >= 25 || !reader.forward() {
                break;
            }
        }
        assert_eq!(rows, 25);
    }

    #[test]
    fn the_whole_contents_row_jumps_and_back_returns_to_it() {
        let panel = CLARA_BW_METRICS;
        let mut reader = Reader::open(linked_table(), Memory::default(), &panel);
        let screen = reader.screen("A Book");
        let layout = screen.layout_with(&panel, &Chrome::with_back(true));
        let mut reached = Vec::new();
        for node in &layout.nodes {
            if let LayoutKind::Row(action) = node.kind {
                let hit = layout.hit_test(
                    node.rect.x + node.rect.width / 2,
                    node.rect.y + node.rect.height / 2,
                );
                assert_eq!(hit, Some(action));
                assert_eq!(reader.act_on(action, &panel), Outcome::Save);
                reached.push(reader.page()[0].text.clone());
                assert_eq!(reader.act_on(ActionId::BACK, &panel), Outcome::Save);
                assert_eq!(reader.page_number(), 1);
            }
        }
        assert_eq!(reached, ["One", "Two"]);
    }

    #[test]
    fn a_chapter_number_and_title_can_share_one_destination() {
        let mut doc = linked_table();
        if let Block::Row { cells, .. } = &mut doc.blocks[1] {
            cells.insert(0, "I.".to_owned());
        }
        let chapters = crate::chapter_starts_of(&doc);
        assert_eq!(contents_rows(&doc, &chapters).len(), 2);
        let mut other = doc.links[1].clone();
        other.block = 1;
        other.text = "I.".to_owned();
        doc.links.push(other);
        assert!(contents_rows(&doc, &chapters).is_empty());
    }

    #[test]
    fn an_unresolved_or_partial_table_stays_a_table() {
        let mut doc = linked_table();
        doc.links.pop();
        assert!(contents_rows(&doc, &BTreeSet::new()).is_empty());
    }

    #[test]
    fn a_refined_subtitle_appears_once_on_the_title_page() {
        for printed in [false, true] {
            let panel = CLARA_BW_METRICS;
            let mut doc = kobo_doc::html::parse(if printed {
                "<h1>Waves</h1><h3>A Study</h3><h2>by J. Smith</h2>"
            } else {
                "<h1>Waves</h1><h2>by J. Smith</h2>"
            });
            doc.is_epub = true;
            doc.title = Some("Waves".into());
            doc.subtitle = Some("A Study".into());
            doc.title_page = Some(0..doc.blocks.len());
            let reader = Reader::open(doc, Memory::default(), &panel);
            let layout = reader
                .screen("Waves")
                .layout_with(&panel, &Chrome::with_back(true));
            assert_eq!(
                layout
                    .nodes
                    .iter()
                    .flat_map(|node| &node.text_lines)
                    .filter(|s| s.as_str() == "A Study")
                    .count(),
                1
            );
        }
    }

    #[test]
    fn layout_controls_leave_the_current_page_in_place() {
        for (width, height, dpi) in [(758, 1024, 212), (1072, 1448, 300), (1448, 1072, 300)] {
            for scale in kobo_ui::TextScale::STEPS {
                let panel = DisplayMetrics::for_panel(width, height, dpi, scale);
                let mut reader = Reader::open(linked_table(), Memory::default(), &panel);
                reader.forward();
                for action in [action::CONTROLS, action::APPEARANCE, action::APPEARANCE] {
                    assert_eq!(
                        reader.act_on(kobo_sdk::action_id(action), &panel),
                        Outcome::Repaint
                    );
                    let screen = reader.screen("A Book");
                    let issues = screen.diagnostics(&panel, &Chrome::with_back(true)).issues;
                    assert!(issues.is_empty(), "{panel:?} {action} {issues:?}");
                    assert_eq!(reader.page_number(), 2);
                }
            }
        }
    }
}
