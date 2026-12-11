//! What a terminal draws beyond letters: shapes that fill their cells, and
//! runs in the colours and styles a program asked for.

use super::*;

fn screen(rows: &[&str], styles: Vec<Vec<TerminalRun>>, look: TerminalLook) -> Screen {
    Screen::new(
        1,
        vec![Node::Terminal {
            id: NodeId(1),
            rows: rows.iter().map(|row| (*row).to_owned()).collect(),
            cursor: None,
            look,
            styles,
        }],
    )
}

fn paint(screen: &Screen, appearance: Appearance) -> Surface {
    let metrics = CLARA_BW_METRICS;
    let chrome = Chrome::measuring(true).with_appearance(appearance);
    let mut surface = Surface::new(metrics.width as usize, metrics.height as usize);
    render_with(screen, &metrics, &chrome, &mut surface, None);
    surface
}

fn grid(screen: &Screen) -> Rect {
    screen
        .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        .nodes
        .into_iter()
        .find(|node| node.kind == LayoutKind::TerminalGrid)
        .expect("a grid")
        .rect
}

fn grey(surface: &Surface, x: i32, y: i32) -> u8 {
    surface.pixels[y as usize * surface.width + x as usize]
}

fn cell(grid: Rect, row: i32, column: i32) -> Rect {
    let (width, height) = mono_cell(TERMINAL_SIZE);
    Rect {
        x: grid.x + column * width,
        y: grid.y + row * height,
        width,
        height,
    }
}

fn run(start: u16, length: u16, style: TerminalStyle) -> TerminalRun {
    TerminalRun {
        start,
        length,
        style,
    }
}

/// A banner built of full blocks is one solid shape: down through two rows
/// and across two columns there is no pixel of paper, where a font's block
/// glyph would leave a stripe between the rows.
#[test]
fn full_blocks_fill_their_cells_with_no_gap_between_rows() {
    let blocks = screen(&["██", "██"], Vec::new(), TerminalLook::Paper);
    let surface = paint(&blocks, Appearance::Grey);
    let area = grid(&blocks);
    let first = cell(area, 0, 0);
    for y in first.y..first.y + first.height * 2 {
        for x in first.x..first.x + first.width * 2 {
            assert_eq!(grey(&surface, x, y), tone::INK, "paper at {x},{y}");
        }
    }
}

/// Half and quadrant blocks cover the part of the cell they name and leave
/// the rest, which is what a logo drawn in them is made of.
#[test]
fn half_and_quadrant_blocks_cover_the_part_they_name() {
    let blocks = screen(&["▀▐▘"], Vec::new(), TerminalLook::Paper);
    let surface = paint(&blocks, Appearance::Grey);
    let area = grid(&blocks);
    let upper = cell(area, 0, 0);
    assert_eq!(grey(&surface, upper.x + 1, upper.y + 1), tone::INK);
    assert_eq!(
        grey(&surface, upper.x + 1, upper.y + upper.height - 2),
        tone::PAPER
    );
    let right = cell(area, 0, 1);
    assert_eq!(grey(&surface, right.x + 1, right.y + 1), tone::PAPER);
    assert_eq!(
        grey(&surface, right.x + right.width - 2, right.y + 1),
        tone::INK
    );
    let corner = cell(area, 0, 2);
    assert_eq!(grey(&surface, corner.x + 1, corner.y + 1), tone::INK);
    assert_eq!(
        grey(
            &surface,
            corner.x + corner.width - 2,
            corner.y + corner.height - 2
        ),
        tone::PAPER
    );
}

/// A horizontal rule drawn in box characters is one line across the cells
/// it spans, so a frame round a panel has no breaks at the cell edges.
#[test]
fn a_box_rule_runs_unbroken_across_its_cells() {
    let rule = screen(&["┌──┐", "│  │"], Vec::new(), TerminalLook::Paper);
    let surface = paint(&rule, Appearance::Grey);
    let area = grid(&rule);
    let first = cell(area, 0, 0);
    let middle = first.y + first.height / 2;
    let from = first.x + first.width / 2 + 1;
    let to = cell(area, 0, 3).x + first.width / 2 - 1;
    for x in from..to {
        assert_eq!(grey(&surface, x, middle), tone::INK, "a break at {x}");
    }
    // And the corner's down arm meets the side below it.
    let centre = first.x + first.width / 2;
    for y in middle..first.y + first.height * 2 {
        assert_eq!(grey(&surface, centre, y), tone::INK, "a break at row {y}");
    }
}

/// Braille cells draw only their raised dots.
#[test]
fn braille_draws_only_its_raised_dots() {
    // Dot 1 alone: the top left.
    let dots = screen(&["\u{2801}"], Vec::new(), TerminalLook::Paper);
    let surface = paint(&dots, Appearance::Grey);
    let area = cell(grid(&dots), 0, 0);
    let ink = |rect: Rect| {
        (rect.y..rect.y + rect.height)
            .flat_map(|y| (rect.x..rect.x + rect.width).map(move |x| (x, y)))
            .filter(|&(x, y)| grey(&surface, x, y) == tone::INK)
            .count()
    };
    let half = Rect {
        width: area.width / 2,
        height: area.height / 4,
        ..area
    };
    assert!(ink(half) > 0, "dot 1 is missing");
    let rest = Rect {
        y: area.y + area.height / 4,
        height: area.height - area.height / 4,
        ..area
    };
    assert_eq!(ink(rest), 0, "a dot that was not raised");
}

/// A terminal with no styles draws exactly the frame it drew before styles
/// existed, and an empty list of runs is no styles at all.
#[test]
fn plain_rows_draw_the_same_frame_with_or_without_empty_styles() {
    let rows = ["~ $ ls", "notes  todo.txt"];
    let plain = paint(
        &screen(&rows, Vec::new(), TerminalLook::Paper),
        Appearance::Grey,
    );
    let empty = paint(
        &screen(&rows, vec![Vec::new(), Vec::new()], TerminalLook::Paper),
        Appearance::Grey,
    );
    assert!(plain.pixels == empty.pixels);
}

/// Inverse on paper is an ink band with paper letters: the mark a menu puts
/// on the line it means.
#[test]
fn an_inverse_run_is_an_ink_band_with_paper_letters() {
    let style = TerminalStyle {
        flags: TerminalStyle::INVERSE,
        ..TerminalStyle::default()
    };
    let menu = screen(
        &["> open  ", "  close"],
        vec![vec![run(0, 8, style)]],
        TerminalLook::Paper,
    );
    let surface = paint(&menu, Appearance::Grey);
    let band = cell(grid(&menu), 0, 7);
    assert_eq!(grey(&surface, band.x + 1, band.y + 1), tone::INK);
    let letters = Rect {
        width: band.width * 6,
        x: band.x - band.width * 6,
        ..band
    };
    let paper = (letters.y..letters.y + letters.height)
        .flat_map(|y| (letters.x..letters.x + letters.width).map(move |x| (x, y)))
        .filter(|&(x, y)| grey(&surface, x, y) == tone::PAPER)
        .count();
    assert!(paper > 0, "no paper letters in the band");
}

/// On a grey panel a coloured field is the nearest grey, and the letters on
/// it are ink or paper, never a grey that would sink into it.
#[test]
fn a_grey_panel_turns_a_coloured_field_grey_and_keeps_letters_ink_or_paper() {
    let blue = TerminalStyle {
        foreground: TerminalColour::Indexed(11),
        background: TerminalColour::Indexed(4),
        flags: 0,
    };
    let painted = terminal_cells::resolve(
        blue,
        false,
        Paint::Grey(tone::INK),
        Paint::Grey(tone::PAPER),
    );
    let Some(Paint::Grey(field)) = painted.field else {
        panic!("a grey field: {painted:?}");
    };
    assert_eq!(field % PANEL_LEVEL, 0, "not one of the panel's greys");
    assert_eq!(
        painted.ink,
        Paint::Grey(tone::PAPER),
        "dark field, paper letters"
    );
    let light = TerminalStyle {
        background: TerminalColour::Indexed(7),
        ..blue
    };
    let painted = terminal_cells::resolve(
        light,
        false,
        Paint::Grey(tone::INK),
        Paint::Grey(tone::PAPER),
    );
    assert_eq!(
        painted.ink,
        Paint::Grey(tone::INK),
        "light field, ink letters"
    );
}

/// On a colour panel the program's colours are kept, on the panel's 4096,
/// and a pale text colour is darkened until it reads on paper.
#[test]
fn a_colour_panel_keeps_the_colours_on_its_levels_and_readable() {
    let yellow_text = TerminalStyle {
        foreground: TerminalColour::Rgb([250, 240, 120]),
        background: TerminalColour::Default,
        flags: 0,
    };
    let painted = terminal_cells::resolve(
        yellow_text,
        true,
        Paint::Grey(tone::INK),
        Paint::Grey(tone::PAPER),
    );
    let Paint::Colour(rgb) = painted.ink else {
        panic!("coloured letters: {painted:?}");
    };
    assert!(
        rgb.iter().all(|channel| channel % PANEL_LEVEL == 0),
        "{rgb:?}"
    );
    assert!(luma(rgb) <= 0x70, "too pale to read on paper: {rgb:?}");
    assert!(rgb[0] > rgb[2], "no longer yellow: {rgb:?}");
    let field = TerminalStyle {
        background: TerminalColour::Indexed(2),
        ..TerminalStyle::default()
    };
    let painted = terminal_cells::resolve(
        field,
        true,
        Paint::Grey(tone::INK),
        Paint::Grey(tone::PAPER),
    );
    assert!(
        matches!(painted.field, Some(Paint::Colour(rgb)) if rgb.iter().all(|c| c % PANEL_LEVEL == 0))
    );
}

/// The numbered colours are the ones every 256-colour terminal computes:
/// the cube's corners and the grey ramp's ends.
#[test]
fn numbered_colours_follow_the_shared_cube_and_ramp() {
    assert_eq!(indexed_rgb(16), [0, 0, 0]);
    assert_eq!(indexed_rgb(196), [255, 0, 0]);
    assert_eq!(indexed_rgb(231), [255, 255, 255]);
    assert_eq!(indexed_rgb(232), [8, 8, 8]);
    assert_eq!(indexed_rgb(255), [238, 238, 238]);
}

/// The marks a coding assistant starts its answers with are newer than the
/// face, so they are set as the nearest it has rather than as nothing.
#[test]
fn marks_the_face_lacks_have_stand_ins() {
    assert_eq!(terminal_cells::stand_in('\u{23FA}'), '\u{25CF}');
    assert_eq!(terminal_cells::stand_in('\u{23BF}'), '\u{2514}');
    assert!(terminal_cells::is_shape('\u{2514}'));
}

/// A logo drawn in a pale colour keeps that colour on a colour panel, while
/// letters in the same colour are darkened to read on paper.
#[test]
fn blocks_keep_a_pale_colour_that_letters_give_up() {
    let salmon = TerminalStyle {
        foreground: TerminalColour::Indexed(174),
        ..TerminalStyle::default()
    };
    let painted = terminal_cells::resolve(
        salmon,
        true,
        Paint::Grey(tone::INK),
        Paint::Grey(tone::PAPER),
    );
    let (Paint::Colour(letters), Paint::Colour(blocks)) = (painted.ink, painted.solid) else {
        panic!("colours: {painted:?}");
    };
    assert_eq!(blocks, [0xDD, 0x88, 0x88]);
    assert!(luma(letters) < luma(blocks));
    let grey = terminal_cells::resolve(
        salmon,
        false,
        Paint::Grey(tone::INK),
        Paint::Grey(tone::PAPER),
    );
    assert_eq!(
        grey.solid, grey.ink,
        "a grey panel draws blocks as it draws letters"
    );
}
