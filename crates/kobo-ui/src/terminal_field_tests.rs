//! A terminal drawn in a look other than paper: the field, the tones on it,
//! and that a repaint of one row draws what the whole frame drew.

use super::*;

fn terminal(look: TerminalLook, cursor: Option<Caret>) -> Screen {
    Screen::new(
        1,
        vec![Node::Terminal {
            id: NodeId(1),
            rows: vec!["~ $ ls".into(), "notes  todo.txt".into(), "~ $ ".into()],
            cursor,
            look,
            styles: Vec::new(),
        }],
    )
}

fn paint(screen: &Screen, appearance: Appearance, dirty: Option<Rect>) -> Surface {
    let metrics = CLARA_BW_METRICS;
    let chrome = Chrome::measuring(true).with_appearance(appearance);
    let mut surface = Surface::new(metrics.width as usize, metrics.height as usize);
    render_with(screen, &metrics, &chrome, &mut surface, dirty);
    surface
}

fn node(screen: &Screen, kind: LayoutKind) -> Option<LayoutNode> {
    screen
        .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true))
        .nodes
        .into_iter()
        .find(|node| node.kind == kind)
}

fn grey(surface: &Surface, x: i32, y: i32) -> u8 {
    surface.pixels[y as usize * surface.width + x as usize]
}

fn tones_in(surface: &Surface, rect: Rect, tone: u8) -> usize {
    (rect.y..rect.y + rect.height)
        .flat_map(|y| (rect.x..rect.x + rect.width).map(move |x| (x, y)))
        .filter(|&(x, y)| grey(surface, x, y) == tone)
        .count()
}

/// The field runs edge to edge over exactly the rows, and the grid on it is
/// where it would be on paper, so the size negotiated for one is right for
/// the other.
#[test]
fn the_field_spans_the_panel_and_the_grid_does_not_move() {
    let dark = terminal(TerminalLook::Dark, None);
    let field = node(&dark, LayoutKind::TerminalField(TerminalLook::Dark)).expect("a field");
    let grid = node(&dark, LayoutKind::TerminalGrid).expect("a grid");
    assert_eq!(field.rect.x, 0);
    assert_eq!(field.rect.width, CLARA_BW_METRICS.width);
    assert_eq!(
        (field.rect.y, field.rect.height),
        (grid.rect.y, grid.rect.height)
    );
    let paper = node(
        &terminal(TerminalLook::Paper, None),
        LayoutKind::TerminalGrid,
    )
    .expect("a grid");
    assert_eq!(paper.rect, grid.rect);
    assert!(node(
        &terminal(TerminalLook::Paper, None),
        LayoutKind::TerminalField(TerminalLook::Dark)
    )
    .is_none());
    // Nothing to sit on while the terminal waits for its first output.
    let mut empty = terminal(TerminalLook::Dark, None);
    if let Node::Terminal { rows, .. } = &mut empty.nodes[0] {
        rows.clear();
    }
    assert!(node(&empty, LayoutKind::TerminalField(TerminalLook::Dark)).is_none());
}

/// On a grey panel the field is ink, the characters are paper, and the
/// cursor is a paper block with an ink character in it.
#[test]
fn a_dark_terminal_is_paper_on_ink() {
    let screen = terminal(TerminalLook::Dark, Some(Caret::new(0, 2)));
    let surface = paint(&screen, Appearance::Grey, None);
    let field = node(&screen, LayoutKind::TerminalField(TerminalLook::Dark))
        .expect("a field")
        .rect;
    let grid = node(&screen, LayoutKind::TerminalGrid)
        .expect("a grid")
        .rect;
    // In the margin beside the grid, where only the field is.
    assert_eq!(grey(&surface, 1, field.y + 1), tone::INK);
    assert_eq!(
        grey(&surface, field.width - 2, field.y + field.height - 2),
        tone::INK
    );
    assert!(
        tones_in(&surface, grid, tone::PAPER) > 0,
        "no paper characters"
    );
    let cursor = node(&screen, LayoutKind::TerminalCursor)
        .expect("a cursor")
        .rect;
    let cell = cursor.width * cursor.height;
    assert!(
        tones_in(&surface, cursor, tone::PAPER) * 2 > cell as usize,
        "the cursor is not a paper block"
    );
}

/// On a colour panel the field is the navy, and the characters stay paper.
#[test]
fn a_colour_panel_draws_the_field_navy() {
    let screen = terminal(TerminalLook::Dark, None);
    let surface = paint(&screen, Appearance::Colour, None);
    let field = node(&screen, LayoutKind::TerminalField(TerminalLook::Dark))
        .expect("a field")
        .rect;
    let index = (field.y + 1) as usize * surface.width + 1;
    assert_eq!(surface.rgb_at(index), Some(colour::TERMINAL_NAVY));
    let grid = node(&screen, LayoutKind::TerminalGrid)
        .expect("a grid")
        .rect;
    assert!(
        tones_in(&surface, grid, tone::PAPER) > 0,
        "no paper characters"
    );
}

/// A repaint of one row, as the runtime sends when a line of output changes,
/// lands exactly the pixels a whole frame has there. A repaint that cleared to
/// paper and forgot the field would leave a white stripe across the terminal.
#[test]
fn a_repainted_row_matches_the_whole_frame() {
    let screen = terminal(TerminalLook::Dark, Some(Caret::new(2, 4)));
    let whole = paint(&screen, Appearance::Grey, None);
    let field = node(&screen, LayoutKind::TerminalField(TerminalLook::Dark))
        .expect("a field")
        .rect;
    let (_, cell_height) = mono_cell(TERMINAL_SIZE);
    let row = Rect {
        x: 0,
        y: field.y + cell_height,
        width: field.width,
        height: cell_height,
    };
    let mut repainted = Surface::new(whole.width, whole.height);
    repainted.pixels.fill(tone::PAPER);
    let metrics = CLARA_BW_METRICS;
    render_with(
        &screen,
        &metrics,
        &Chrome::measuring(true),
        &mut repainted,
        Some(row),
    );
    for y in row.y..row.y + row.height {
        for x in row.x..row.x + row.width {
            assert_eq!(grey(&repainted, x, y), grey(&whole, x, y), "({x}, {y})");
        }
    }
}

/// Sand and bottle green on a colour panel: each its own field, sand with
/// ink characters and green with paper ones, and never a coloured character.
#[test]
fn a_colour_panel_draws_sand_and_bottle_green() {
    for (look, field_colour, characters) in [
        (TerminalLook::Sand, colour::TERMINAL_SAND, tone::INK),
        (TerminalLook::Green, colour::TERMINAL_GREEN, tone::PAPER),
    ] {
        let screen = terminal(look, None);
        let surface = paint(&screen, Appearance::Colour, None);
        let field = node(&screen, LayoutKind::TerminalField(look))
            .expect("a field")
            .rect;
        let index = (field.y + 1) as usize * surface.width + 1;
        assert_eq!(surface.rgb_at(index), Some(field_colour), "{look:?}");
        let grid = node(&screen, LayoutKind::TerminalGrid)
            .expect("a grid")
            .rect;
        assert!(
            tones_in(&surface, grid, characters) > 0,
            "{look:?}: no characters in their tone"
        );
    }
}

/// A grey panel has two answers: sand is drawn as paper and bottle green as
/// ink, each with characters that read on it.
#[test]
fn a_grey_panel_draws_the_colour_looks_as_paper_and_dark() {
    for (look, field_tone, characters) in [
        (TerminalLook::Sand, tone::PAPER, tone::INK),
        (TerminalLook::Green, tone::INK, tone::PAPER),
    ] {
        let screen = terminal(look, None);
        let surface = paint(&screen, Appearance::Grey, None);
        let field = node(&screen, LayoutKind::TerminalField(look))
            .expect("a field")
            .rect;
        assert_eq!(grey(&surface, 1, field.y + 1), field_tone, "{look:?}");
        let grid = node(&screen, LayoutKind::TerminalGrid)
            .expect("a grid")
            .rect;
        assert!(tones_in(&surface, grid, characters) > 0, "{look:?}");
    }
}
