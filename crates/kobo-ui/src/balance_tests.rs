use super::*;

const PROSE: &str = "Notwithstanding the extraordinary circumstances surrounding \
the investigation, the commissioners nevertheless recommended comprehensive \
reorganization of the administrative departments, characterizing the existing \
arrangements as fundamentally unsatisfactory and incomprehensibly complicated \
for ordinary correspondents attempting straightforward communication.";

fn presentation(wrapping: Wrapping) -> ParagraphPresentation {
    ParagraphPresentation {
        alignment: ParagraphAlignment::Justify,
        wrapping,
        ..ParagraphPresentation::default()
    }
}

fn lines(wrapping: Wrapping, width: i32) -> Vec<(usize, usize)> {
    rich_text_lines(
        PROSE,
        &[],
        &[],
        presentation(wrapping),
        width,
        Face::Reading,
        40,
        0,
    )
    .0
}

/// How far each word space of the loosest line but the last has to grow to
/// fill the column, in pixels per space: what a reader sees as a gap.
fn loosest(ranges: &[(usize, usize)], width: i32, language: Option<Hyphenation>) -> i32 {
    let hyphen = measure_text_in("-", FontSize::Body, Face::Reading).0;
    ranges[..ranges.len() - 1]
        .iter()
        .map(|&(from, to)| {
            let drawn =
                measure_rich_range(PROSE, from, to, FontSize::Body, Face::Reading, &[], &[], 40)
                    + if balance::hyphenated_at(PROSE, to, language) {
                        hyphen
                    } else {
                        0
                    };
            assert!(
                drawn <= width,
                "{:?} is wider than the column",
                &PROSE[from..to]
            );
            let gaps = i32::try_from(PROSE[from..to].matches(' ').count()).unwrap_or(1);
            (width - drawn) / gaps.max(1)
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn a_paragraph_chosen_whole_is_never_looser_than_the_same_paragraph_filled_line_by_line() {
    for width in [720, 860, 1000] {
        let filled = loosest(&lines(Wrapping::LineByLine, width), width, None);
        let chosen = loosest(&lines(Wrapping::WholeParagraph, width), width, None);
        assert!(chosen <= filled, "at {width}: {chosen} against {filled}");
    }
}

#[test]
fn hyphenation_makes_the_loosest_line_tighter_still_and_every_line_still_fits() {
    let language = Some(Hyphenation::UsEnglish);
    for width in [720, 860] {
        let whole = loosest(&lines(Wrapping::WholeParagraph, width), width, None);
        let ranges = lines(Wrapping::Hyphenated(Hyphenation::UsEnglish), width);
        let hyphenated = loosest(&ranges, width, language);
        assert!(
            hyphenated <= whole,
            "at {width}: {hyphenated} against {whole}"
        );
        assert!(
            ranges
                .iter()
                .any(|&(_, to)| balance::hyphenated_at(PROSE, to, language)),
            "at {width} no word was broken"
        );
    }
}

#[test]
fn the_lines_of_a_hyphenated_paragraph_put_back_together_are_the_paragraph() {
    let ranges = lines(Wrapping::Hyphenated(Hyphenation::UsEnglish), 720);
    let mut rebuilt = String::new();
    for &(from, to) in &ranges {
        // A line that starts inside a word goes on from where the last
        // one broke it; every other line was broken at a space.
        if !rebuilt.is_empty() && !PROSE[..from].ends_with(char::is_alphabetic) {
            rebuilt.push(' ');
        }
        rebuilt.push_str(&PROSE[from..to]);
    }
    assert_eq!(rebuilt, PROSE);
}

#[test]
fn a_paragraph_that_does_not_ask_is_broken_exactly_as_it_always_was() {
    let before = wrap_indented_ranges(PROSE, 420, 0, FontSize::Body, Face::Reading, &[], &[], 40);
    assert_eq!(lines(Wrapping::LineByLine, 420), before);
}

#[test]
fn a_word_broken_at_the_end_of_a_line_is_drawn_with_its_hyphen() {
    let mut screen = Screen::new(
        1,
        vec![Node::RichText {
            id: NodeId(1),
            text: PROSE.repeat(2),
            spans: Vec::new(),
            links: Vec::new(),
            presentation: presentation(Wrapping::Hyphenated(Hyphenation::UsEnglish)),
            selection: Some(TextSelection {
                context: 42,
                offset: 0,
            }),
            formulae: Vec::new(),
        }],
    );
    screen.reading = true;
    let layout = screen.layout_for(&CLARA_BW_METRICS);
    let drawn: Vec<&str> = layout
        .nodes
        .iter()
        .filter(|node| {
            matches!(
                node.kind,
                LayoutKind::RichText(_) | LayoutKind::JustifiedText(..)
            )
        })
        .filter_map(|node| node.text_lines.first().map(String::as_str))
        .collect();
    assert!(drawn.len() > 3, "{drawn:?}");
    let broken: Vec<&&str> = drawn.iter().filter(|line| line.ends_with('-')).collect();
    for line in &broken {
        let before = line.trim_end_matches('-');
        assert!(before.ends_with(char::is_alphabetic), "{line:?}");
    }
    let text = PROSE.repeat(2);
    let mut splits = 0;
    for pair in layout.text_hits.windows(2) {
        let [(first, left), (second, right)] = pair else {
            unreachable!()
        };
        if first.y != second.y && left.start == right.start {
            assert_eq!(left.end, right.end);
            splits += 1;
        }
        assert!(!text[..left.start as usize].ends_with(char::is_alphabetic));
        assert!(!text[left.end as usize..].starts_with(char::is_alphabetic));
    }
    assert_eq!(splits, broken.len());
    assert!(!broken.is_empty() || drawn.len() < 4, "{drawn:?}");
}

#[test]
fn only_a_place_the_patterns_allow_counts_as_a_broken_word() {
    let text = "hyphenation table";
    let language = Some(Hyphenation::UsEnglish);
    assert!(balance::hyphenated_at(text, 2, language));
    assert!(!balance::hyphenated_at(text, 3, language));
    assert!(!balance::hyphenated_at(text, 11, language));
    assert!(!balance::hyphenated_at(text, 2, None));
}

/// A reader counts a page's lines by filling them one at a time and sends
/// its share of a paragraph to be set again, so a paragraph chosen whole
/// taking a line more would lose its last line off the foot of the page.
#[test]
fn a_paragraph_chosen_whole_never_takes_more_lines_than_one_filled_line_by_line() {
    for width in (360..=1000).step_by(20) {
        let filled = lines(Wrapping::LineByLine, width).len();
        assert!(
            lines(Wrapping::WholeParagraph, width).len() <= filled,
            "at {width}"
        );
        assert!(
            lines(Wrapping::Hyphenated(Hyphenation::UsEnglish), width).len() <= filled,
            "at {width}"
        );
        assert!(
            lines(Wrapping::Hyphenated(Hyphenation::BritishEnglish), width).len() <= filled,
            "at {width}"
        );
    }
}
