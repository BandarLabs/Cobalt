//! Lines of the scripts that run from right to left: Hebrew, Arabic, Syriac
//! and their neighbours.
//!
//! The typeface puts the letters of one piece of text in the order they are
//! seen in. What is left to the layout is where the pieces of a line go, since
//! each word that is set in italics is a piece of its own: the first of them
//! belongs at the right edge, and the next to the left of it.

use super::{measure_run_in, measure_text, Face, FontSize, LayoutNode, PlacedRun, Rect};

/// Whether a letter is written from right to left.
const fn is_from_right(character: char) -> bool {
    matches!(character, '\u{5be}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdfd}' | '\u{fe70}'..='\u{fefc}')
}

/// Whether anything in a line runs from right to left. Such a line is not
/// stretched to the full width, for that draws its words one after the other
/// from the left.
pub(super) fn has_any(line: &str) -> bool {
    line.chars().any(is_from_right)
}

/// Whether a text as a whole reads from right to left, which most of its
/// letters say. A paragraph may begin with a name in Latin, so the first letter
/// says less.
#[must_use]
pub fn reads_from_right(line: &str) -> bool {
    let (mut right, mut left) = (0_usize, 0_usize);
    for character in line.chars() {
        if is_from_right(character) {
            right += 1;
        } else if character.is_alphabetic() {
            left += 1;
        }
    }
    right > 0 && right >= left
}

/// The mark of Unicode that text belongs to a script from right to left. It is
/// not drawn. The typeface sees one piece of a line at a time, and nothing in
/// "(1948)," says on which side its comma goes.
pub const FROM_RIGHT: char = '\u{200f}';

/// A piece of a paragraph that reads from right to left, with the mark if its
/// own letters do not say so.
pub(super) fn within(piece: &str) -> String {
    let mut out = String::with_capacity(piece.len() + 3);
    if !reads_from_right(piece) {
        out.push(FROM_RIGHT);
    }
    out.push_str(piece);
    out
}

/// Puts the pieces of a line that were placed from `line_x` to the right where
/// they go when they run to the left from `edge`.
pub(super) fn turn(line_x: i32, edge: i32, runs: &mut [PlacedRun], nodes: &mut [LayoutNode]) {
    for (run, node) in runs.iter_mut().zip(nodes) {
        run.x = edge
            .saturating_sub(run.x.saturating_sub(line_x))
            .saturating_sub(run.width);
        node.rect.x = run.x;
    }
}

/// Where `offset` falls on such a line: the right edge of what follows it.
pub(super) fn placed_x(
    text: &str,
    placed: &[PlacedRun],
    edge: i32,
    offset: usize,
    face: Face,
) -> i32 {
    let Some(run) = placed.iter().find(|run| offset < run.end) else {
        return placed.last().map_or(edge, |run| run.x);
    };
    let right = run.x.saturating_add(run.width);
    match run.styled {
        Some(styled) if offset > run.start && text.is_char_boundary(offset) => {
            let face = if styled.code { Face::Mono } else { face };
            right.saturating_sub(
                measure_run_in(&text[run.start..offset], FontSize::Body, face, styled)
                    .min(run.width),
            )
        }
        _ => right,
    }
}

/// Where a line of a heading begins: over the text it belongs to, which for a
/// line from right to left is the right end of its room.
pub(super) fn heading_x(line: &str, room: Rect, size: FontSize) -> i32 {
    if !has_any(line) || !reads_from_right(line) {
        return room.x;
    }
    let spare = room.width.saturating_sub(measure_text(line, size).0);
    room.x.saturating_add(spare.max(0))
}
