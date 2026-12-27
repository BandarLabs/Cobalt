use crate::lighten::Greys;
use crate::pdf::layout::{blocks, text, Block, Hyphens, Line, Run, Sheet};
use crate::pdf::page_in_view;
use crate::pdf::wrapping::{lay, Ink, Word};
use crate::piece::Rect;

/// A line of ten-point type in a column from 100 to 500.
fn line(words: &str, y: f64) -> Line {
    at(words, y, 100.0, 500.0)
}

fn at(words: &str, y: f64, left: f64, right: f64) -> Line {
    let run = Run {
        text: words.to_owned(),
        ..Run::default()
    };
    Line {
        runs: vec![run],
        size: 10.0,
        frame: Rect::new(left, y, right - left, 9.5),
        ..Line::default()
    }
}

fn sheet(lines: Vec<Line>) -> Sheet {
    Sheet {
        lines,
        width: 600.0,
        height: 800.0,
        ..Sheet::default()
    }
}

/// A few of the words a computer's own list has.
fn knows(word: &str) -> bool {
    ["self", "attention", "move", "movement"].contains(&word)
}

fn read(sheets: &[Sheet]) -> Vec<Block> {
    blocks(sheets, &knows)
}

fn words(block: &Block) -> String {
    match block {
        Block::Heading(_, runs)
        | Block::Paragraph(runs)
        | Block::Item(runs)
        | Block::Caption(runs)
        | Block::Note(runs) => text(runs),
        Block::Picture { .. } | Block::Typeset { .. } => String::new(),
    }
}

#[test]
fn lines_of_one_paragraph_are_joined_and_a_broken_word_is_mended() {
    let blocks = read(&[sheet(vec![
        line(
            "The kingfisher sits by the water and waits for the smallest sign of move-",
            200.0,
        ),
        at(
            "ment under the surface before it dives.",
            212.0,
            100.0,
            320.0,
        ),
        line(
            "Then it goes back to the same branch, and it waits there all over again",
            224.0,
        ),
        at("until the light has gone.", 236.0, 100.0, 220.0),
    ])]);
    assert_eq!(blocks.len(), 2);
    assert!(words(&blocks[0]).contains("sign of movement under"));
}

#[test]
fn a_hyphen_that_belongs_to_the_word_is_kept() {
    let sheets = [sheet(vec![line(
        "a state-of-the-art and self-attention",
        1.0,
    )])];
    let hyphens = Hyphens::new(&sheets, &knows);
    assert!(hyphens.keeps("self", "attention"));
    assert!(!hyphens.keeps("atten", "tion"));
}

#[test]
fn a_sentence_cut_by_the_page_and_a_figure_is_closed_up() {
    let first = "The bird was seen on the river every morning of that long winter, and it";
    let mut second = sheet(vec![
        at("Figure 1: The river in winter.", 260.0, 100.0, 300.0),
        line(
            "was still there in the spring when the water had gone down again.",
            300.0,
        ),
    ]);
    second.pictures = vec![Rect::new(100.0, 80.0, 400.0, 170.0)];
    let blocks = read(&[sheet(vec![line(first, 600.0)]), second]);
    assert!(words(&blocks[0]).contains("winter, and it was still there"));
    let is_figure = matches!(
        blocks[1],
        Block::Picture {
            page: 1,
            is_formula: false,
            ..
        }
    );
    assert!(is_figure, "the figure comes after the sentence");
    assert_eq!(words(&blocks[2]), "Figure 1: The river in winter.");
}

#[test]
fn what_every_page_says_at_its_head_belongs_to_the_page() {
    let pages: Vec<Sheet> = (1..=4)
        .map(|number| {
            let mut head = at(&format!("Notes on the River {number}"), 30.0, 100.0, 240.0);
            head.size = 9.0;
            let own = format!(
                "Page {number} has a sentence of its own that is long enough to be read here."
            );
            sheet(vec![
                head,
                line(&own, 200.0),
                at(&number.to_string(), 770.0, 295.0, 305.0),
            ])
        })
        .collect();
    let all: Vec<String> = read(&pages).iter().map(words).collect();
    let all = all.join("\n");
    assert!(!all.contains("Notes on the River"));
    assert!(all.contains("Page 3 has a sentence"));
}

#[test]
fn a_numbered_bold_line_is_a_heading_of_its_depth() {
    let mut heading = at("3.2 Where it nests", 180.0, 100.0, 210.0);
    heading.runs[0].is_bold = true;
    let nest = "The nest is a tunnel in the bank with a chamber at the end of it for eggs.";
    let blocks = read(&[sheet(vec![heading, line(nest, 200.0)])]);
    assert!(matches!(blocks[0], Block::Heading(3, _)));
}

#[test]
fn two_columns_are_read_one_after_the_other() {
    let column = |side: &str, left: f64| {
        let mut y = 188.0;
        (0..6)
            .map(|row| {
                y += 12.0;
                let words = format!("{side} {row} words that run the whole width of it");
                at(&words, y, left, left + 240.0)
            })
            .collect::<Vec<_>>()
    };
    let lines = [column("left", 50.0), column("right", 310.0)].concat();
    let blocks = read(&[sheet(lines)]);
    assert_eq!(blocks.len(), 1);
    assert!(words(&blocks[0]).starts_with("left 0"));
    assert!(words(&blocks[0]).contains("left 5 words that run the whole width of it right 0"));
}

#[test]
fn numbers_written_before_all_their_items_go_back_in_front_of_them() {
    let first = "New payments are sent to everybody who is keeping the record of them.";
    let second = "Each of them gathers the payments it hears about into a block of them.";
    let blocks = read(&[sheet(vec![
        at("1)", 200.0, 100.0, 108.0),
        at("2)", 212.0, 100.0, 108.0),
        at(first, 200.0, 118.0, 500.0),
        at(second, 212.0, 118.0, 500.0),
    ])]);
    assert_eq!(blocks.len(), 2);
    assert!(words(&blocks[0]).starts_with("1) New payments"));
    assert!(words(&blocks[1]).starts_with("2) Each of them"));
}

#[test]
fn a_table_is_the_ground_between_its_rules() {
    let before = "The table under this line says how many were seen in each of the years.";
    let after = "They have been more common since the water was cleaned a few years ago.";
    let mut page = sheet(vec![
        line(before, 200.0),
        at("Year   Seen", 306.0, 130.0, 300.0),
        at("2024   14", 330.0, 130.0, 300.0),
        at("2025   19", 350.0, 130.0, 300.0),
        line(after, 420.0),
    ]);
    page.strokes = [300.0, 320.0, 380.0]
        .map(|y| Rect::new(120.0, y, 360.0, 0.5))
        .to_vec();
    let said: Vec<String> = read(&[page]).iter().map(words).collect();
    assert_eq!(said, [before, "", after]);
}

#[test]
fn a_scanned_page_is_a_picture_of_itself() {
    let mut page = sheet(Vec::new());
    page.is_scanned = true;
    let whole = Block::Picture {
        page: 0,
        area: Rect::new(0.0, 0.0, 600.0, 800.0),
        is_formula: false,
    };
    assert_eq!(read(&[page]), [whole]);
}

#[test]
fn both_halves_of_a_broken_word_stay_on_one_line() {
    let word = |at: usize, wide: usize, joins: bool| Word {
        across: at..at + wide,
        down: 0..20,
        line: 18,
        joins,
    };
    let words = [word(0, 60, false), word(70, 30, true), word(0, 30, false)];
    let laid = lay(&words, 110, 8, 30);
    let lefts: Vec<usize> = laid.words.iter().map(|(_, x, _)| *x).collect();
    assert_eq!(lefts, [0, 0, 30]);
    assert_eq!(laid.words[1].2, laid.words[2].2);
}

#[test]
fn the_stroke_at_the_end_of_a_half_word_is_taken_off_and_nothing_else() {
    // An upright letter with a hyphen touching it.
    let mut greys = Greys {
        bytes: vec![255; 30 * 20],
        width: 30,
        height: 20,
    };
    for y in 2..18 {
        greys.bytes[y * 30 + 2..y * 30 + 6].fill(0);
    }
    for y in 9..11 {
        greys.bytes[y * 30 + 6..y * 30 + 16].fill(0);
    }
    let left = Ink(&greys).without_hyphen(&(0..20), &(0..20), 4);
    assert!((6..=8).contains(&left.end), "{left:?}");
}

#[test]
fn the_page_somebody_is_at_is_read_from_the_title_of_the_window() {
    assert_eq!(page_in_view("Report.pdf (3 of 12)"), Some(2));
    assert_eq!(page_in_view("Report.pdf (3/12)"), Some(2));
    assert_eq!(page_in_view("Report.pdf"), None);
    assert_eq!(page_in_view("Meeting 12 of 3"), None);
}

#[test]
fn a_document_says_its_headings_and_the_start_of_its_paragraphs() {
    use crate::pdf::Paper;
    let long = "Herons stand still for so long that anybody who watches them forgets why.";
    let paper = Paper {
        written: crate::Written {
            html: format!("<h1>Herons &amp; reeds</h1>\n<p>{long}</p>"),
            paragraphs: vec![long.to_owned()],
            ..crate::Written::default()
        },
        title: String::new(),
        file: std::path::PathBuf::new(),
        folder: std::path::PathBuf::new(),
        opening: None,
    };
    assert!(paper.says("Herons & reeds"));
    assert!(paper.says("Herons  stand still for so long that anybody at all"));
    assert!(!paper.says("Written since it was last saved"));
}
