//! Signs that pages put on buttons and before lines of text, drawn as wide as
//! they are elsewhere, or in the shape of a sign that a common face has. The
//! faces that have them otherwise are packed, and a button should not wait.

use super::{bundled, Pen};
use tiny_skia::{Path, PathBuilder, Rect, Transform};

enum Shape {
    /// The shape of another sign, from a file, as high as this.
    Of(char, usize, f32),
    /// A small letter in a circle.
    Ring(char),
    /// Bars from left, top, right and bottom.
    Bars(&'static [[f32; 4]]),
    Dots,
    /// Two sheets, one over the other.
    Sheets,
}
use Shape::{Bars, Dots, Of, Ring, Sheets};

const SANS: usize = 0;
const SERIF: usize = 6;
const MONO: usize = 7;

/// Each with its width in units of the em, as it is elsewhere.
static SIGNS: &[(char, f32, Shape)] = &[
    (
        '\u{2630}',
        0.88,
        Bars(&[
            [0.16, -0.62, 0.72, -0.54],
            [0.16, -0.39, 0.72, -0.31],
            [0.16, -0.16, 0.72, -0.08],
        ]),
    ),
    ('\u{22ee}', 0.41, Dots),
    ('\u{23f5}', 0.5, Of('\u{25b6}', MONO, 0.5)),
    (
        '\u{23f8}',
        0.63,
        Bars(&[[0.08, -0.6, 0.25, -0.1], [0.38, -0.6, 0.55, -0.1]]),
    ),
    ('\u{23f9}', 0.63, Of('\u{25a0}', MONO, 0.5)),
    ('\u{27f3}', 0.68, Of('\u{21bb}', MONO, 0.55)),
    ('\u{2139}', 0.66, Of('i', SERIF, 0.72)),
    ('\u{29c9}', 0.8, Sheets),
];

/// Shapes with a number from here on are signs, and boxes are below.
pub const FIRST: u16 = 40_000;
/// Letters and numbers in circles come after those of the table.
const RINGS: u16 = FIRST + 1000;

/// The number of a sign and how wide it is.
pub fn number(c: char) -> Option<(u16, f32)> {
    if let Some(n) = SIGNS.iter().position(|s| s.0 == c) {
        return Some((FIRST + n as u16, SIGNS[n].1));
    }
    let n = u32::from(c).checked_sub(0x2460)?;
    in_ring(n).map(|_| (RINGS + n as u16, 1.0))
}
/// What stands in a circle, counted from the first number in one.
fn in_ring(n: u32) -> Option<char> {
    let from = |first: char, by: u32| char::from_u32(u32::from(first) + n - by);
    match n {
        0..=8 => from('1', 0),
        0x56..=0x6f => from('A', 0x56),
        0x70..=0x89 => from('a', 0x70),
        _ => None,
    }
}

/// In units of the em, standing on the line at 0 with y pointing down.
pub fn outline(id: u16) -> Option<Path> {
    if let Some(n) = id.checked_sub(RINGS) {
        return draw(&Ring(in_ring(n.into())?), 1.0);
    }
    let (_, width, shape) = SIGNS.get(usize::from(id - FIRST))?;
    draw(shape, *width)
}

/// Where the middle of a sign is above the line.
const MIDDLE: f32 = -0.35;

fn draw(shape: &Shape, width: f32) -> Option<Path> {
    let mut pen = PathBuilder::new();
    match shape {
        Of(c, file, height) => return letter(*c, *file, *height, [width / 2.0, MIDDLE]),
        Ring(c) => {
            ring(&mut pen, [0.5, MIDDLE], 0.45, 0.04)?;
            // Small letters are as large beside each other as capitals are.
            let height = if c.is_ascii_lowercase() { 0.42 } else { 0.5 };
            pen.push_path(&letter(*c, SANS, height, [0.5, MIDDLE])?);
        }
        Bars(all) => {
            for [l, t, r, b] in *all {
                pen.push_rect(Rect::from_ltrb(*l, *t, *r, *b)?);
            }
        }
        Dots => {
            for y in [-0.6, MIDDLE, -0.1] {
                pen.push_circle(width / 2.0, y, 0.055);
            }
        }
        Sheets => {
            for (x, y) in [(0.08, -0.7), (0.24, -0.54)] {
                pen.push_rect(Rect::from_xywh(x, y, 0.48, 0.05)?);
                pen.push_rect(Rect::from_xywh(x, y + 0.43, 0.48, 0.05)?);
                pen.push_rect(Rect::from_xywh(x, y + 0.05, 0.05, 0.38)?);
                pen.push_rect(Rect::from_xywh(x + 0.43, y + 0.05, 0.05, 0.38)?);
            }
        }
    }
    pen.finish()
}
fn ring(pen: &mut PathBuilder, [x, y]: [f32; 2], radius: f32, line: f32) -> Option<()> {
    pen.push_circle(x, y, radius);
    let hole = PathBuilder::from_circle(0.0, 0.0, radius - line)?;
    // The hole goes around the other way.
    pen.push_path(&hole.transform(Transform::from_row(-1.0, 0.0, 0.0, 1.0, x, y))?);
    Some(())
}
/// A letter as high as is wanted, with its middle at a place.
fn letter(c: char, file: usize, height: f32, middle: [f32; 2]) -> Option<Path> {
    let face = ttf_parser::Face::parse(bundled::file(file).bytes, 0).ok()?;
    let mut pen = Pen(PathBuilder::new());
    face.outline_glyph(face.glyph_index(c)?, &mut pen);
    let path = pen.0.finish()?;
    let b = path.bounds();
    // By the higher or the wider side, so that flat ones do not grow.
    let by = height / b.height().max(b.width());
    let (x, y) = ((b.left() + b.right()) / 2.0, (b.top() + b.bottom()) / 2.0);
    let [mx, my] = middle;
    path.transform(Transform::from_row(
        by,
        0.0,
        0.0,
        -by,
        mx - x * by,
        my + y * by,
    ))
}
