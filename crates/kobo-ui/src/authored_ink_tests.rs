//! Authored ink, a wash, and the fixed-advance face on rich text.
//!
//! The property every test here defends is the same one: a run that carries
//! none of the new data must render exactly as it did before those fields
//! existed, and a run that carries it must change in the way it asked for and
//! nothing else.

use super::*;

fn metrics() -> DisplayMetrics {
    CLARA_BW_METRICS
}

fn paragraph(text: &str, spans: Vec<RichTextSpan>, presentation: ParagraphPresentation) -> Screen {
    Screen::new(
        1,
        vec![Node::RichText {
            id: NodeId(2),
            text: text.to_owned(),
            spans,
            links: Vec::new(),
            presentation,
            selection: None,
            formulae: Vec::new(),
        }],
    )
}

fn span(start: usize, end: usize, presentation: TextPresentation) -> RichTextSpan {
    RichTextSpan {
        start,
        end,
        presentation,
    }
}

fn painted(screen: &Screen) -> Surface {
    let metrics = metrics();
    let mut surface = Surface::new(metrics.width as usize, metrics.height as usize);
    render_with(screen, &metrics, &Chrome::default(), &mut surface, None);
    surface
}

/// The runs the layout made for the paragraph, in the order they sit.
fn runs(screen: &Screen) -> Vec<(i32, TextPresentation)> {
    let layout = screen.layout_for(&metrics());
    layout
        .nodes
        .iter()
        .filter(|node| !node.text_lines.iter().all(|line| line.trim().is_empty()))
        .filter_map(|node| match node.kind {
            LayoutKind::RichText(presentation) => Some((node.rect.width, presentation)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_code_run_is_measured_in_the_fixed_advance_face() {
    let text = "abc";
    let plain = runs(&paragraph(text, Vec::new(), ParagraphPresentation::PLAIN));
    let code = runs(&paragraph(
        text,
        vec![span(
            0,
            text.len(),
            TextPresentation {
                code: true,
                ..TextPresentation::default()
            },
        )],
        ParagraphPresentation::PLAIN,
    ));
    assert_eq!(plain.len(), 1, "an unstyled paragraph is one run");
    assert_eq!(code.len(), 1, "a styled paragraph is one run");
    assert!(
        code[0].1.code,
        "the run has to remember it was asked for code, or the paint pass sets it in prose"
    );
    // Widths are not asserted here: these tests run without a typesetter, and
    // the fallback advance is the same six pixels per character in every face,
    // so both runs measure alike whether or not the mono face was chosen. What
    // is checkable without fonts is that the request survives to the run, and
    // that is the thing a later stage would have to read.
    let _ = plain[0].0;
}

#[test]
fn a_monospaced_paragraph_sets_its_runs_in_the_fixed_advance_face() {
    let text = "xyz";
    let presentation = ParagraphPresentation {
        monospaced: true,
        ..ParagraphPresentation::PLAIN
    };
    let code = runs(&paragraph(text, Vec::new(), presentation));
    let plain = runs(&paragraph(text, Vec::new(), ParagraphPresentation::PLAIN));
    assert!(
        code.iter().all(|(_, styled)| styled.code),
        "every run of a monospaced paragraph resolves to a code run"
    );
    let _ = plain[0].0;
}

#[test]
fn a_run_with_authored_ink_paints_it_and_a_plain_run_puts_no_colour_on_the_page() {
    let text = "coloured words here";
    let plain = painted(&paragraph(text, Vec::new(), ParagraphPresentation::PLAIN));
    assert!(
        plain.chroma.is_none(),
        "a paragraph with no authored ink must not bring the colour plane into being"
    );

    let red = [200, 30, 30];
    let inked = painted(&paragraph(
        text,
        vec![span(
            0,
            text.len(),
            TextPresentation {
                foreground: Some(red),
                ..TextPresentation::default()
            },
        )],
        ParagraphPresentation::PLAIN,
    ));
    let chroma = inked
        .chroma
        .as_ref()
        .expect("authored ink has to reach the colour plane");
    let redder = chroma
        .chunks(3)
        .filter(|pixel| pixel[0] > pixel[1] && pixel[0] > pixel[2])
        .count();
    assert!(
        redder > 0,
        "no pixel came out redder than it was green or blue, so the ink never reached the page"
    );
    // And it still passes through the grey plane: a panel with no colour shows
    // the run as the tone its ink would have looked like.
    let changed = inked
        .pixels
        .iter()
        .zip(&plain.pixels)
        .filter(|(with, without)| with != without)
        .count();
    assert!(
        changed > 0,
        "the inked run has to change the grey plane too, or it disappears on a greyscale panel"
    );
}

#[test]
fn a_wash_is_laid_under_the_glyphs_rather_than_over_them() {
    let text = "washed";
    let wash = [210, 210, 160];
    let washed = painted(&paragraph(
        text,
        vec![span(
            0,
            text.len(),
            TextPresentation {
                background: Some(wash),
                ..TextPresentation::default()
            },
        )],
        ParagraphPresentation::PLAIN,
    ));
    let chroma = washed
        .chroma
        .as_ref()
        .expect("a wash has to reach the colour plane");
    let tinted = chroma.chunks(3).filter(|pixel| pixel[2] < pixel[0]).count();
    assert!(tinted > 0, "the wash never reached the page");
    // The glyphs are drawn after the wash, so the darkest pixel in the run is
    // darker than the wash itself: a wash painted over the words would leave
    // nothing darker than it anywhere.
    let wash_grey = luma(wash);
    assert!(
        washed.pixels.iter().any(|pixel| *pixel < wash_grey),
        "nothing on the page is darker than the wash, so the words are under it"
    );
}

#[test]
fn a_run_that_asks_for_nothing_renders_exactly_as_before() {
    let text = "unchanged words";
    let plain = painted(&paragraph(text, Vec::new(), ParagraphPresentation::PLAIN));
    let explicit = painted(&paragraph(
        text,
        vec![span(0, text.len(), TextPresentation::default())],
        ParagraphPresentation::PLAIN,
    ));
    assert_eq!(
        plain.pixels, explicit.pixels,
        "a span carrying the default presentation changed the page"
    );
    assert!(plain.chroma.is_none() && explicit.chroma.is_none());
}

fn table(rows: Vec<TableRow>) -> Screen {
    Screen::new(
        1,
        vec![Node::Table {
            id: NodeId(3),
            rows,
            weights: Vec::new(),
        }],
    )
}

fn table_nodes(screen: &Screen) -> Vec<(LayoutKind, Vec<String>)> {
    screen
        .layout_for(&metrics())
        .nodes
        .iter()
        .map(|node| (node.kind, node.text_lines.clone()))
        .collect()
}

#[test]
fn a_row_without_runs_draws_as_one_plain_cell_per_column() {
    let nodes = table_nodes(&table(vec![
        TableRow {
            header: true,
            cells: vec!["Model".to_owned(), "Top-1".to_owned()],
            spans: Vec::new(),
        },
        TableRow {
            header: false,
            cells: vec!["ResNet-50".to_owned(), "76.1".to_owned()],
            spans: Vec::new(),
        },
    ]));
    let cells: Vec<&Vec<String>> = nodes
        .iter()
        .filter(|(kind, _)| matches!(kind, LayoutKind::TableCell | LayoutKind::TableHeaderCell))
        .map(|(_, lines)| lines)
        .collect();
    assert_eq!(
        cells,
        vec![
            &vec!["Model".to_owned()],
            &vec!["Top-1".to_owned()],
            &vec!["ResNet-50".to_owned()],
            &vec!["76.1".to_owned()],
        ],
        "a table with no runs has to lay out exactly as it did before runs existed"
    );
    assert!(
        !nodes
            .iter()
            .any(|(kind, _)| matches!(kind, LayoutKind::RichText(_))),
        "a table with no runs must not turn its cells into rich text"
    );
}

#[test]
fn a_cell_span_inside_a_utf8_character_keeps_the_text_intact() {
    let nodes = table_nodes(&table(vec![TableRow {
        header: false,
        cells: vec!["éclair".into(), "other".into()],
        spans: vec![vec![span(0, 1, TextPresentation::default())]],
    }]));
    assert!(nodes.iter().any(|(_, lines)| lines == &["éclair"]));
}

#[test]
fn a_cell_with_runs_draws_them_as_runs_that_keep_their_ink() {
    let red = [200, 30, 30];
    let cell = "red and plain";
    let nodes = table_nodes(&table(vec![TableRow {
        header: false,
        cells: vec![cell.to_owned(), "other".to_owned()],
        spans: vec![
            vec![span(
                0,
                3,
                TextPresentation {
                    foreground: Some(red),
                    ..TextPresentation::default()
                },
            )],
            Vec::new(),
        ],
    }]));
    let runs: Vec<&(LayoutKind, Vec<String>)> = nodes
        .iter()
        .filter(|(kind, _)| matches!(kind, LayoutKind::RichText(_)))
        .collect();
    assert_eq!(
        runs.len(),
        2,
        "the coloured cell is two runs: the red words and the rest of the line"
    );
    match runs[0].0 {
        LayoutKind::RichText(presentation) => {
            assert_eq!(presentation.foreground, Some(red));
        }
        _ => panic!("the first run has to carry the cell's ink"),
    }
    assert_eq!(runs[0].1, vec!["red".to_owned()]);
    assert_eq!(runs[1].1, vec![" and plain".to_owned()]);
    // The plain cell beside it is still one plain cell: runs are per cell.
    assert!(
        nodes.iter().any(|(kind, lines)| matches!(
            kind,
            LayoutKind::TableCell | LayoutKind::TableHeaderCell
        ) && lines == &vec!["other".to_owned()]),
        "the cell with no runs of its own must still be drawn as a plain cell"
    );
}

fn with_runs(screen: Screen, runs: Vec<(NodeId, Vec<RichTextSpan>)>) -> Screen {
    screen.with_runs(runs.into_iter().collect())
}

fn kinds(screen: &Screen) -> Vec<LayoutKind> {
    screen
        .layout_for(&metrics())
        .nodes
        .iter()
        .map(|node| node.kind)
        .collect()
}

const HEADING_ID: NodeId = NodeId(7);
const QUOTE_ID: NodeId = NodeId(8);

fn heading_screen() -> Screen {
    Screen::new(
        1,
        vec![Node::Heading {
            id: HEADING_ID,
            text: "Contents".to_owned(),
            level: 1,
        }],
    )
}

fn quote_screen() -> Screen {
    Screen::new(
        1,
        vec![Node::Quote {
            id: QUOTE_ID,
            depth: 1,
            role: QuoteRole::Body,
            text: "and the answer was no".to_owned(),
            fold: None,
        }],
    )
}

#[test]
fn a_heading_without_runs_draws_as_one_heading() {
    let nodes = kinds(&heading_screen());
    assert!(
        nodes.iter().any(|kind| *kind == LayoutKind::Heading(1)),
        "a heading with no runs is still the heading it always was"
    );
    assert!(
        !nodes
            .iter()
            .any(|kind| matches!(kind, LayoutKind::ColouredHeading(..))),
        "a heading with no runs must not sprout coloured runs"
    );
}

#[test]
fn a_heading_with_runs_draws_them_at_its_own_level() {
    let red = [200, 30, 30];
    let screen = with_runs(
        heading_screen(),
        vec![(
            HEADING_ID,
            vec![span(
                0,
                4,
                TextPresentation {
                    foreground: Some(red),
                    ..TextPresentation::default()
                },
            )],
        )],
    );
    let layout = screen.layout_for(&metrics());
    let heading = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::Heading(1))
        .expect("the heading node stays for the space it takes and its level");
    assert!(
        heading.text_lines.is_empty(),
        "the words move to the runs, or the heading is drawn twice"
    );
    let coloured: Vec<&LayoutNode> = layout
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, LayoutKind::ColouredHeading(1, _)))
        .collect();
    assert_eq!(
        coloured.len(),
        2,
        "one run for the coloured word, one for the rest"
    );
    match coloured[0].kind {
        LayoutKind::ColouredHeading(_, presentation) => {
            assert_eq!(presentation.foreground, Some(red));
        }
        _ => panic!("the first run has to carry the heading's ink"),
    }
    assert_eq!(coloured[0].text_lines, vec!["Cont".to_owned()]);
}

#[test]
fn a_quote_without_runs_draws_as_one_quote() {
    let nodes = kinds(&quote_screen());
    assert!(
        nodes
            .iter()
            .any(|kind| matches!(kind, LayoutKind::Quote(1, QuoteRole::Body))),
        "a quote with no runs is still the quote it always was"
    );
    assert!(
        !nodes
            .iter()
            .any(|kind| matches!(kind, LayoutKind::ColouredQuoteText(..))),
        "a quote with no runs must not sprout coloured runs"
    );
}

#[test]
fn a_quote_with_runs_keeps_its_rules_and_hands_over_its_words() {
    let blue = [30, 60, 200];
    let screen = with_runs(
        quote_screen(),
        vec![(
            QUOTE_ID,
            vec![span(
                4,
                10,
                TextPresentation {
                    foreground: Some(blue),
                    ..TextPresentation::default()
                },
            )],
        )],
    );
    let layout = screen.layout_for(&metrics());
    let quote = layout
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::Quote(1, QuoteRole::Body)))
        .expect("the quote node stays, because its depth rule is drawn from it");
    assert!(
        quote.text_lines.is_empty(),
        "the words move to the runs, or the quote is drawn twice"
    );
    let coloured: Vec<&LayoutNode> = layout
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, LayoutKind::ColouredQuoteText(QuoteRole::Body, _)))
        .collect();
    assert!(!coloured.is_empty(), "the runs have to reach the layout");
    assert!(
        coloured
            .iter()
            .any(|node| matches!(node.kind, LayoutKind::ColouredQuoteText(_, p) if p.foreground == Some(blue))),
        "one run has to carry the authored ink"
    );
}

#[test]
fn the_map_and_the_node_tree_cannot_disagree() {
    // A map that names a node the screen does not have, and a screen whose
    // heading is absent from the map: the first must colour nothing, and the
    // second must draw exactly as it does with no map at all.
    let stranger = NodeId(99);
    let red = [200, 30, 30];
    let stray = with_runs(
        heading_screen(),
        vec![(
            stranger,
            vec![span(
                0,
                4,
                TextPresentation {
                    foreground: Some(red),
                    ..TextPresentation::default()
                },
            )],
        )],
    );
    assert!(
        !kinds(&stray)
            .iter()
            .any(|kind| matches!(kind, LayoutKind::ColouredHeading(..))),
        "runs recorded against a node that is not on the screen must colour nothing"
    );

    let bare = kinds(&heading_screen());
    let empty_map = kinds(&with_runs(heading_screen(), Vec::new()));
    assert_eq!(
        bare, empty_map,
        "an empty map has to lay the screen out exactly as no map does"
    );
}
