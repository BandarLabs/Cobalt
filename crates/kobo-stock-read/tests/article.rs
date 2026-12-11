//! A web article as the reader sets it, held against the layout that draws
//! it, in the real faces.
//!
//! Run in a process of its own for the reason the test of the foot of a
//! page is: it installs the real faces. An article is where the reader and
//! the runtime are most likely to disagree about a page, because it holds
//! everything a novel does not: small print over the headline, a table whose
//! cells are file names with nowhere to break, a table too wide for columns,
//! a listing in fixed pitch, and an address in the middle of a sentence.
//! Each of those once measured in one face and drew in another, and the
//! runtime refused the page. This is the check that every page of such a
//! book is one the runtime draws, at every size of type a reader can choose.

use std::collections::BTreeMap;

use kobo_doc::{Block, BlockStyle, Document, RichBlock};
use kobo_stock_read::{action, Memory, Reader};
use kobo_ui::{Chrome, DisplayMetrics, LayoutIssueKind, Screen, TextScale};

fn row(header: bool, cells: &[&str]) -> Block {
    Block::Row {
        header,
        cells: cells.iter().map(|cell| (*cell).to_owned()).collect(),
    }
}

fn styled(style: BlockStyle) -> RichBlock {
    RichBlock {
        spans: Vec::new(),
        style,
    }
}

/// A table of too many columns for the panel, which the reader stacks.
fn wide_table() -> Vec<Block> {
    let wide = [
        "Maker",
        "Model",
        "Intro year",
        "Screen size",
        "Self-lit",
        "Touch screen",
        "Wireless",
        "Notes",
    ];
    let mut rows = vec![row(true, &wide)];
    for number in 0..6 {
        rows.push(row(
            false,
            &[
                "A maker",
                &format!("Model {number}"),
                "2026",
                "6 in",
                "Yes",
                "Yes",
                "802.11b/g/n",
                "Supersedes_the_previous_model_without_changing_its_name_or_its_case",
            ],
        ));
    }
    rows
}

/// The opening of an article, then every kind of block that has tripped the
/// layout, each between paragraphs so that pages end in different places as
/// the type grows.
fn article() -> Document {
    let sentence = "The quay was rebuilt in the dry summer, a course at a time, by the people who moor against it. ";
    let prose = |times: usize| Block::Paragraph(sentence.repeat(times));
    let mut small = Vec::new();
    let mut fixed = Vec::new();
    let mut blocks = Vec::new();
    small.push(blocks.len());
    blocks.push(Block::Paragraph("The Estuary Post".into()));
    blocks.push(Block::Heading {
        level: 1,
        text: "How the quay was rebuilt, and what it cost the people who did it".into(),
    });
    blocks.push(Block::Paragraph(
        "A standfirst of two lines, saying what the story is about.".into(),
    ));
    small.push(blocks.len());
    blocks.push(Block::Paragraph("By A Writer, 4 March 2026".into()));
    blocks.push(Block::Rule);
    blocks.push(prose(3));
    blocks.push(Block::Paragraph(
        "The drawings are kept at https://archive.example.org/harbour/quay/1987/drawings/sheet-0042-revision-c-as-built-with-amendments.pdf and nowhere else."
            .into(),
    ));
    blocks.push(prose(2));
    // Columns that fit, with cells that have no place to break.
    blocks.push(row(true, &["File", "Purpose", "Size"]));
    blocks.push(row(
        false,
        &[
            "/usr/local/share/harbour/tide-tables/2026/january-to-june.csv",
            "Predicted_heights_at_the_bar_in_metres_above_chart_datum",
            "1048576",
        ],
    ));
    blocks.push(row(
        false,
        &["survey/soundings-north-channel.dat", "Soundings", "32768"],
    ));
    blocks.push(Block::Paragraph("What it took:".into()));
    for item in [
        "Stone from the old mole",
        "Lime, burnt on the foreshore",
        "Two summers",
    ] {
        blocks.push(Block::Item {
            ordered: false,
            text: format!("\u{2022} {item}"),
            depth: 0,
        });
    }
    blocks.push(Block::Heading {
        level: 3,
        text: "The second summer".into(),
    });
    blocks.push(prose(4));
    fixed.push(blocks.len());
    blocks.push(Block::Preformatted(
        (1..=30)
            .map(|line| format!("    let course_{line} = lay(stone, mortar, level + {line}); // and one more comment to run this line long"))
            .collect::<Vec<_>>()
            .join("\n"),
    ));
    blocks.push(prose(2));
    blocks.extend(wide_table());
    blocks.push(prose(3));
    blocks.push(Block::Rule);
    small.push(blocks.len());
    blocks.push(Block::Paragraph(
        "Saved from estuarypost.example.org/harbour/how-the-quay-was-rebuilt-and-what-it-cost"
            .into(),
    ));
    let mut rich = BTreeMap::new();
    for at in small {
        rich.insert(
            at,
            styled(BlockStyle {
                small_print: true,
                ..BlockStyle::default()
            }),
        );
    }
    for at in fixed {
        rich.insert(
            at,
            styled(BlockStyle {
                fixed_pitch: true,
                ..BlockStyle::default()
            }),
        );
    }
    Document {
        blocks,
        rich,
        ..Document::default()
    }
}

fn in_a_callback<T>(metrics: &DisplayMetrics, body: impl FnOnce() -> T) -> T {
    kobo_ui::with_text_scale(metrics.text_scale, body)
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
fn every_page_of_an_article_is_one_the_runtime_draws_at_every_size_of_type() {
    let _ = kobo_text::install(kobo_ui::CLARA_BW_METRICS);
    let metrics = kobo_ui::CLARA_BW_METRICS;
    for reading in TextScale::STEPS {
        for full_page in [false, true] {
            let memory = Memory {
                scale: reading,
                full_page,
                ..Memory::default()
            };
            let mut reader = in_a_callback(&metrics, || Reader::open(article(), memory, &metrics));
            assert!(reader.page_count() > 3, "too short a book to prove much");
            for page in 1..=reader.page_count() {
                let screen = reader.screen("An article");
                let lost = lost(&screen, &metrics);
                assert!(
                    lost.is_empty(),
                    "type at {}%, page {page} of {}: {lost:?}",
                    reading.percent(),
                    reader.page_count()
                );
                in_a_callback(&metrics, || reader.act(action::FORWARD, &metrics));
            }
        }
    }
}
