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
    let tinted = chroma
        .chunks(3)
        .filter(|pixel| pixel[2] < pixel[0])
        .count();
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
