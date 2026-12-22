//! The place at the foot of a page, held against the layout that draws it.
//!
//! Run in a process of its own because it installs the real faces, and a face
//! once installed is the face every other test in the same process would be
//! measured in. The reader measures a page in the application and the runtime
//! draws it; this is the check that the two still agree once a line has been
//! taken off the foot of every page, at every size of type a reader can
//! choose and at the smallest and largest sizes the interface can be set to.

use kobo_doc::{Block, Contents, Document};
use kobo_stock_read::{action, Memory, Progress, Reader};
use kobo_ui::{Chrome, DisplayMetrics, LayoutIssueKind, LayoutKind, Screen, TextScale};

/// Two chapters of paragraphs of every length from a line to most of a page,
/// so that pages end part-way through a paragraph, on a short one, and under
/// a heading.
fn novel() -> Document {
    let sentence = "The path follows the water past a low stone wall, and a wooden bench faces the bend where the reeds move. ";
    let chapter = |from: usize| {
        (from..from + 30).map(move |n| Block::Paragraph(sentence.repeat(1 + (n * 7) % 9)))
    };
    let mut blocks = vec![Block::Heading {
        level: 1,
        text: "The Weir".into(),
    }];
    blocks.extend(chapter(0));
    let second = blocks.len();
    blocks.push(Block::Heading {
        level: 1,
        text: "The Mill, and What Was Found Under Its Wheel in the Dry Summer".into(),
    });
    blocks.extend(chapter(3));
    Document {
        contents: vec![
            Contents {
                title: "The Weir".into(),
                block: 0,
                depth: 0,
            },
            Contents {
                title: "The Mill".into(),
                block: second,
                depth: 0,
            },
        ],
        blocks,
        ..Document::default()
    }
}

fn opened(reading: TextScale, interface: TextScale, full_page: bool) -> (Reader, DisplayMetrics) {
    let metrics = DisplayMetrics {
        text_scale: interface,
        ..kobo_ui::CLARA_BW_METRICS
    };
    let memory = Memory {
        scale: reading,
        full_page,
        ..Memory::default()
    };
    (
        in_a_callback(&metrics, || Reader::open(novel(), memory, &metrics)),
        metrics,
    )
}

/// Runs `body` the way the SDK runs every callback of an application: with
/// the interface's own type size in force, which is the size a heading and
/// the place line are measured at while the book is being broken into pages.
fn in_a_callback<T>(metrics: &DisplayMetrics, body: impl FnOnce() -> T) -> T {
    kobo_ui::with_text_scale(metrics.text_scale, body)
}

/// The lowest point any of the book's own words reach on a drawn page.
fn words_end(layout: &kobo_ui::Layout) -> i32 {
    layout
        .nodes
        .iter()
        .filter(|node| {
            matches!(
                node.kind,
                LayoutKind::Text
                    | LayoutKind::RichText(_)
                    | LayoutKind::JustifiedText(..)
                    | LayoutKind::Heading(_)
            )
        })
        .map(|node| node.rect.y + node.rect.height)
        .max()
        .unwrap_or(0)
}

/// The footer as it was drawn: where it is, and what it says.
fn place(layout: &kobo_ui::Layout) -> Option<(kobo_ui::Rect, Vec<String>)> {
    layout
        .nodes
        .iter()
        .rev()
        .find(|node| node.kind == LayoutKind::Secondary)
        .map(|node| (node.rect, node.text_lines.clone()))
}

/// The header as it was drawn, when it is the first thing on the page.
fn head(layout: &kobo_ui::Layout) -> Option<(kobo_ui::Rect, Vec<String>)> {
    layout
        .nodes
        .iter()
        .find(|node| {
            matches!(
                node.kind,
                LayoutKind::Secondary
                    | LayoutKind::Text
                    | LayoutKind::RichText(_)
                    | LayoutKind::JustifiedText(..)
                    | LayoutKind::Heading(_)
            )
        })
        .filter(|node| node.kind == LayoutKind::Secondary)
        .map(|node| (node.rect, node.text_lines.clone()))
}

/// The highest point any of the book's own words reach on a drawn page.
fn words_start(layout: &kobo_ui::Layout) -> i32 {
    layout
        .nodes
        .iter()
        .filter(|node| {
            matches!(
                node.kind,
                LayoutKind::Text
                    | LayoutKind::RichText(_)
                    | LayoutKind::JustifiedText(..)
                    | LayoutKind::Heading(_)
            )
        })
        .map(|node| node.rect.y)
        .min()
        .unwrap_or(i32::MAX)
}

fn lost_nothing(screen: &Screen, metrics: &DisplayMetrics) -> Result<(), String> {
    let lost: Vec<_> = screen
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
        .collect();
    if lost.is_empty() {
        Ok(())
    } else {
        Err(lost.join(", "))
    }
}

#[test]
fn a_page_that_keeps_its_bar_ends_above_the_place_and_the_place_never_moves() {
    let _ = kobo_text::install(kobo_ui::CLARA_BW_METRICS);
    for (interface, full_page) in [
        (TextScale::Smallest, false),
        (TextScale::Default, false),
        (TextScale::Largest, false),
        (TextScale::Default, true),
        (TextScale::Largest, true),
    ] {
        for reading in TextScale::STEPS {
            let (mut reader, metrics) = opened(reading, interface, full_page);
            let at = format!(
                "type at {}%, interface at {}%, whole page {full_page}",
                reading.percent(),
                interface.percent()
            );
            assert!(
                reader.page_count() > 4,
                "{at}: too short a book to prove much"
            );
            let floor = metrics.height - metrics.screen_margin();
            let mut stands_at = None;
            for page in 1..=reader.page_count() {
                let screen = reader.screen("A Novel");
                if let Err(lost) = lost_nothing(&screen, &metrics) {
                    panic!("{at}: page {page} was measured for more than it shows: {lost}");
                }
                let layout = screen.layout_with(&metrics, &Chrome::with_back(true));
                let (line, said) =
                    place(&layout).unwrap_or_else(|| panic!("{at}: page {page} says no place"));
                assert_eq!(said.len(), 1, "{at}: the place wrapped on page {page}");
                assert!(
                    said[0].ends_with(&format!(" {page} of {}", reader.page_count())),
                    "{at}: page {page} is called {:?}",
                    said[0]
                );
                let (top, named) =
                    head(&layout).unwrap_or_else(|| panic!("{at}: page {page} has no header"));
                assert_eq!(named.len(), 1, "{at}: the header wrapped on page {page}");
                assert!(
                    top.y + top.height <= words_start(&layout),
                    "{at}: the header of page {page} runs into the words under it"
                );
                assert!(
                    words_end(&layout) <= line.y,
                    "{at}: the words of page {page} run into the place under them"
                );
                assert!(
                    line.y + line.height <= floor,
                    "{at}: the place on page {page} hangs past the foot"
                );
                assert_eq!(
                    *stands_at.get_or_insert(line.y),
                    line.y,
                    "{at}: the place stands somewhere else on page {page}"
                );
                in_a_callback(&metrics, || reader.act(action::FORWARD, &metrics));
            }
        }
    }
}

#[test]
fn a_page_that_asks_for_no_line_carries_no_place_and_holds_at_least_as_much() {
    let _ = kobo_text::install(kobo_ui::CLARA_BW_METRICS);
    for reading in TextScale::STEPS {
        let (mut whole, metrics) = opened(reading, TextScale::Default, true);
        in_a_callback(&metrics, || whole.set_progress(Progress::NOTHING, &metrics));
        let (kept, _) = opened(reading, TextScale::Default, false);
        assert!(
            whole.page_count() <= kept.page_count(),
            "a page with a bar and a place held more than one with neither"
        );
        for page in 1..=whole.page_count() {
            let screen = whole.screen("A Novel");
            if let Err(lost) = lost_nothing(&screen, &metrics) {
                panic!("page {page} of the whole page lost {lost}");
            }
            let layout = screen.layout_with(&metrics, &Chrome::with_back(true));
            assert!(
                place(&layout).is_none(),
                "a page that asked for no line said its place"
            );
            in_a_callback(&metrics, || whole.act(action::FORWARD, &metrics));
        }
    }
}

#[test]
fn the_line_is_on_a_bare_page_too_and_unticking_everything_takes_it_away() {
    let _ = kobo_text::install(kobo_ui::CLARA_BW_METRICS);
    let (mut reader, metrics) = opened(TextScale::Default, TextScale::Default, true);
    let said = |reader: &Reader| {
        place(
            &reader
                .screen("A Novel")
                .layout_with(&metrics, &Chrome::with_back(true)),
        )
        .map(|(_, said)| said.join(" "))
    };
    let line = said(&reader).expect("the bare page says its place");
    assert!(line.starts_with("A Novel \u{b7} 1 of "), "{line}");
    reader.act(action::CONTROLS, &metrics);
    reader.act(action::FOOT, &metrics);
    in_a_callback(&metrics, || {
        reader.act("reader-head-off", &metrics);
        reader.act("reader-foot-off", &metrics);
        reader.act(action::PROGRESS_BAR, &metrics);
    });
    assert_eq!(reader.progress(), Progress::NOTHING);
    reader.act(action::BOOK, &metrics);
    assert_eq!(said(&reader), None);
}
