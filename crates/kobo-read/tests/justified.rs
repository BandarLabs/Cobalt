//! A justified, hyphenated English book held against the layout that draws
//! it, in the real faces.
//!
//! Run in a process of its own because it installs the real faces. The
//! reader counts a page's lines by filling them one at a time and the
//! runtime sets a page's share of each paragraph again with its lines chosen
//! together, so the two have to agree on how many lines that takes at every
//! size of type, or the last line of a page falls off its foot.

use kobo_doc::{Block, BlockStyle, Document, RichBlock, TextAlignment};
use kobo_read::{action, LineEnds, Memory, Reader};
use kobo_ui::{Chrome, DisplayMetrics, LayoutIssueKind, LayoutKind, Screen, TextScale};
use std::collections::BTreeMap;

const PROSE: &str = "Notwithstanding the extraordinary circumstances surrounding the \
investigation, the commissioners nevertheless recommended a comprehensive reorganization \
of the administrative departments, characterizing the existing arrangements as \
fundamentally unsatisfactory and incomprehensibly complicated for ordinary correspondents. ";

fn book() -> Document {
    let mut blocks = Vec::new();
    let mut rich = BTreeMap::new();
    for chapter in 1..=3 {
        blocks.push(Block::Heading {
            level: 1,
            text: format!("Chapter {chapter}"),
        });
        for paragraph in 0..8 {
            rich.insert(
                blocks.len(),
                RichBlock {
                    spans: Vec::new(),
                    style: BlockStyle {
                        first_line_indent_em: if paragraph == 0 { 0 } else { 150 },
                        alignment: TextAlignment::Start,
                        ..BlockStyle::default()
                    },
                },
            );
            blocks.push(Block::Paragraph(PROSE.repeat(1 + paragraph % 3)));
        }
    }
    Document {
        is_epub: true,
        language: Some("en-US".into()),
        blocks,
        rich,
        ..Document::default()
    }
}

fn lost(screen: &Screen, metrics: &DisplayMetrics) -> Vec<String> {
    screen
        .diagnostics(metrics, &Chrome::with_back(true))
        .issues
        .into_iter()
        .filter(|issue| {
            matches!(
                issue.kind,
                LayoutIssueKind::ContentOverflow { .. }
                    | LayoutIssueKind::Clipped
                    | LayoutIssueKind::TextOverflow
            )
        })
        .map(|issue| format!("{:?}", issue.kind))
        .collect()
}

#[test]
fn every_page_of_a_justified_hyphenated_book_is_drawn_whole_at_every_size_of_type() {
    let _ = kobo_text::install(kobo_ui::CLARA_BW_METRICS);
    let metrics = kobo_ui::CLARA_BW_METRICS;
    let mut hyphens = 0;
    for reading in TextScale::STEPS {
        let memory = Memory {
            scale: reading,
            ..Memory::default()
        };
        let mut reader = kobo_ui::with_text_scale(metrics.text_scale, || {
            Reader::open(book(), memory, &metrics)
        });
        assert_eq!(reader.line_ends(), LineEnds::Justified);
        for page in 1..=reader.page_count() {
            let screen = reader.screen("A book");
            let lost = lost(&screen, &metrics);
            assert!(
                lost.is_empty(),
                "type at {}%, page {page} of {}: {lost:?}",
                reading.percent(),
                reader.page_count()
            );
            let layout = screen.layout_for(&metrics);
            assert!(screen.book_margins);
            for (_, hit) in &layout.text_hits {
                let block = usize::try_from(hit.context).unwrap();
                if let Block::Paragraph(text) = &reader.document().blocks[block] {
                    let before = &text[..hit.start as usize];
                    let after = &text[hit.end as usize..];
                    assert!(!before.ends_with(char::is_alphabetic), "{hit:?}");
                    assert!(!after.starts_with(char::is_alphabetic), "{hit:?}");
                }
            }
            hyphens += layout
                .nodes
                .iter()
                .filter(|node| {
                    matches!(
                        node.kind,
                        LayoutKind::RichText(_) | LayoutKind::JustifiedText(..)
                    )
                })
                .filter(|node| node.text_lines.iter().any(|line| line.ends_with('-')))
                .count();
            kobo_ui::with_text_scale(metrics.text_scale, || reader.act(action::FORWARD, &metrics));
        }
    }
    assert!(hyphens > 0, "no word was broken anywhere in the book");
}
