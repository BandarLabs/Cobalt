//! The wooden parts: the box, its floor and the blocks in it.
//!
//! The grain is worked out rather than stored. Lines run the length of a
//! board, wander a little, and part round a knot where there is one. No two
//! blocks in a box have the same grain, and a block keeps its own wherever it
//! slides.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
use super::canvas::{Area, Canvas, FINE, INK, PAPER};
use super::puzzles::{EXIT_ROW, SIDE};
use std::collections::BTreeMap;
use std::f32::consts::TAU;

/// The greys of one piece of wood.
#[derive(Clone, Copy)]
struct Tones {
    face: u8,
    grain: u8,
    /// The heart of a knot.
    knot: u8,
    /// The edges towards the light and away from it.
    lit: u8,
    dark: u8,
}

const PALE: Tones = Tones {
    face: 221,
    grain: 187,
    knot: 153,
    lit: 238,
    dark: 119,
};
/// A block in hand is the lightest thing in the box.
const HELD: Tones = Tones {
    face: 255,
    grain: 204,
    knot: 170,
    lit: 255,
    dark: 153,
};
const EBONY: Tones = Tones {
    face: 34,
    grain: 68,
    knot: 85,
    lit: 102,
    dark: 0,
};
const EBONY_HELD: Tones = Tones {
    face: 68,
    grain: 102,
    knot: 119,
    lit: 153,
    dark: 34,
};
const BOX: Tones = Tones {
    face: 85,
    grain: 51,
    knot: 34,
    lit: 136,
    dark: 34,
};
/// Where the walls of the box shade its floor.
const SHADE: u8 = 221;

/// A few numbers that look like chance and are the same every time.
struct Chance(u32);

impl Chance {
    fn new(seed: usize) -> Self {
        let mut chance = Self((seed as u32).wrapping_mul(2_654_435_761) ^ 0x5bd1_e995);
        chance.next();
        chance
    }

    /// Between nought and one.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 % 4096) as f32 / 4096.0
    }
}

/// A board with its grain running across the canvas.
fn grain(width: i32, height: i32, seed: usize, spacing: f32, tones: Tones) -> Canvas {
    let mut chance = Chance::new(seed);
    let mut canvas = Canvas::new(width, height);
    let (wide, tall) = (width as f32, height as f32);
    let knot_x = wide * (0.2 + 0.6 * chance.next());
    let knot_y = tall * (0.3 + 0.4 * chance.next());
    let knot = tall * (0.12 + 0.06 * chance.next());
    // Two boards in three have a knot, which is what tells them apart.
    let knotted = chance.next() < 0.66;
    let (first, second) = (chance.next() * TAU, chance.next() * TAU);
    let tilt = (chance.next() - 0.5) * 0.05;
    // What depends on the column alone is worked out once for each, and the
    // same for rows, so the thousands of pixels cost a sum apiece.
    let columns: Vec<(f32, f32)> = (0..width)
        .map(|x| {
            let x = x as f32 + 0.5;
            let along = x / tall;
            let wander = tilt * (x - wide / 2.0)
                + tall * 0.035 * (along * 1.5 + first).sin()
                + tall * 0.018 * (along * 3.7 + second).sin();
            let near = (x - knot_x) / (knot * 2.6);
            (wander, knot * 1.1 * (-near * near).exp())
        })
        .collect();
    let blend = |cover: f32| {
        let mixed = f32::from(tones.face) * (1.0 - cover) + f32::from(tones.grain) * cover;
        mixed.round() as u8
    };
    for y in 0..height {
        let down = y as f32 + 0.5;
        let part = if knotted {
            ((knot_y - down) / (knot * 0.5)).tanh() * (-(down - knot_y).abs() / (tall * 0.35)).exp()
        } else {
            0.0
        };
        let from_knot = (down - knot_y) / (knot * 0.45);
        for x in 0..width {
            let (wander, parting) = columns[usize::try_from(x).unwrap_or(0)];
            let across = (x as f32 + 0.5 - knot_x) / (knot * 0.8);
            let heart = across * across + from_knot * from_knot;
            let tone = if knotted && heart < 0.35 {
                tones.knot
            } else if knotted && heart < 1.0 {
                tones.grain
            } else {
                let line = (down + wander + part * parting) / spacing;
                let off = (line - line.floor() - 0.5).abs() * spacing * 2.0;
                blend((1.6 - off).clamp(0.0, 1.0))
            };
            canvas.set(x, y, tone);
        }
    }
    canvas
}

/// Two shades on the edges of a block or a board, met at the corners.
fn bevel(canvas: &mut Canvas, area: Area, width: i32, tones: Tones) {
    for step in 0..width {
        let ring = area.inset(step);
        let foot = Area::new(ring.x, ring.y + ring.height - 1, ring.width, 1);
        let right = Area::new(ring.x + ring.width - 1, ring.y, 1, ring.height);
        canvas.fill(foot, tones.dark);
        canvas.fill(right, tones.dark);
        canvas.fill(Area::new(ring.x, ring.y, ring.width - 1, 1), tones.lit);
        canvas.fill(Area::new(ring.x, ring.y, 1, ring.height - 1), tones.lit);
    }
}

/// A block lying across, `length` squares long. The black one is block
/// nought, and has an arrow for the way it leaves by.
fn block(cell: i32, length: i32, seed: usize, held: bool) -> Canvas {
    let gap = gap(cell);
    let (width, height) = (cell * length - gap * 2, cell - gap * 2);
    let tones = match (seed == 0, held) {
        (false, false) => PALE,
        (false, true) => HELD,
        (true, false) => EBONY,
        (true, true) => EBONY_HELD,
    };
    let edge = if held { cell / 18 } else { cell / 40 }.max(1);
    let slope = (cell / 18).max(2);
    let mut board = grain(width, height, seed, (cell as f32 / 9.0).max(6.0), tones);
    bevel(
        &mut board,
        Area::new(0, 0, width, height).inset(edge),
        slope,
        tones,
    );
    board.frame(Area::new(0, 0, width, height), edge, INK);
    if seed == 0 {
        arrow(&mut board, width, height);
    }
    round_off(&mut board, (cell / 14).max(2), edge);
    board
}

/// Takes the corners off a block: paper outside the curve, a line along it.
fn round_off(canvas: &mut Canvas, radius: i32, edge: i32) {
    let (width, height) = canvas.size();
    let radius = radius.min(width / 2).min(height / 2);
    let mut corner = Canvas::new(width, height);
    corner.rounded(Area::new(0, 0, width, height), radius, INK);
    let inner = (radius - edge).max(0);
    let mut core = Canvas::new(width, height);
    core.rounded(Area::new(0, 0, width, height).inset(edge), inner, INK);
    for y in (0..radius).chain(height - radius..height) {
        for x in (0..radius).chain(width - radius..width) {
            // What the inner curve leaves uncovered is ink, and what the
            // outer one leaves uncovered is the floor.
            canvas.ink(x, y, INK, core.at(x, y));
            canvas.ink(x, y, PAPER, corner.at(x, y));
        }
    }
}

/// A white arrow along the black block, pointing at the way out.
fn arrow(canvas: &mut Canvas, width: i32, height: i32) {
    let (x, y) = (width * FINE / 2, height * FINE / 2);
    let reach = height * FINE * 36 / 100;
    let head = height * FINE * 19 / 100;
    let thick = (height * FINE / 13).max(FINE);
    let tip = (x + reach, y);
    canvas.stroke((x - reach, y), tip, thick, PAPER);
    canvas.stroke((tip.0 - head, y - head), tip, thick, PAPER);
    canvas.stroke((tip.0 - head, y + head), tip, thick, PAPER);
}

/// The white round a block, which is less than half of a square's.
pub fn gap(cell: i32) -> i32 {
    (cell / 40).max(1)
}

/// The box: four boards mitred at the corners, a paper floor, and a cut
/// through the right-hand board the height of one square.
fn empty_box(side: i32, frame: i32, cell: i32) -> Canvas {
    let mut canvas = Canvas::new(side, side);
    let line = (cell / 50).max(1);
    let slope = (frame / 10).max(1);
    let spacing = (frame as f32 / 6.0).max(4.0);
    for board in 0..4_usize {
        let mut plank = grain(side, frame, 50 + board, spacing, BOX);
        // The light comes from above and the left, so the top and left
        // boards are lit on the outside and the others on the inside.
        plank.fill(Area::new(0, line, side, slope), BOX.lit);
        plank.fill(Area::new(0, frame - line - slope, side, slope), BOX.dark);
        plank.fill(Area::new(0, 0, side, line), INK);
        plank.fill(Area::new(0, frame - line, side, line), INK);
        let upright = board % 2 == 1;
        let far = board >= 2;
        for y in 0..frame {
            // Each board is cut back along the mitre as it goes in.
            let cut = if far { frame - 1 - y } else { y };
            for x in cut..side - cut {
                let tone = plank.at(x, y);
                let y = if far { side - frame + y } else { y };
                if upright {
                    canvas.set(y, x, tone);
                } else {
                    canvas.set(x, y, tone);
                }
            }
        }
    }
    let (near, far) = (frame * FINE, (side - frame) * FINE);
    let edge = side * FINE;
    for (from, to) in [
        ((0, 0), (near, near)),
        ((edge, 0), (far, near)),
        ((0, edge), (near, far)),
        ((edge, edge), (far, far)),
    ] {
        canvas.stroke(from, to, line * FINE, INK);
    }
    let floor = Area::new(frame, frame, side - frame * 2, side - frame * 2);
    canvas.fill(floor, PAPER);
    let shade = (cell / 22).max(1);
    canvas.fill(Area::new(floor.x, floor.y, floor.width, shade), SHADE);
    canvas.fill(Area::new(floor.x, floor.y, shade, floor.height), SHADE);
    let top = frame + i32::try_from(EXIT_ROW).unwrap_or(0) * cell;
    let cut = Area::new(side - frame, top, frame, cell);
    canvas.fill(cut, PAPER);
    canvas.fill(Area::new(cut.x, top - line, frame, line), INK);
    canvas.fill(Area::new(cut.x, top + cell, frame, line), INK);
    canvas
}

/// Every piece already made at one size of square. Working out grain is the
/// slow part of drawing a board, and after the first look at a puzzle nothing
/// is left of it but laying the pieces down.
#[derive(Default)]
pub struct Workshop {
    size: (i32, i32),
    empty: Option<Canvas>,
    /// By block, length, whether it stands upright and whether it is in hand.
    blocks: BTreeMap<(usize, i32, bool, bool), Canvas>,
}

impl Workshop {
    /// The box with nothing in it.
    pub fn empty(&mut self, frame: i32, cell: i32) -> Canvas {
        if self.size != (frame, cell) {
            *self = Self {
                size: (frame, cell),
                ..Self::default()
            };
        }
        let side = frame * 2 + cell * i32::try_from(SIDE).unwrap_or(0);
        self.empty
            .get_or_insert_with(|| empty_box(side, frame, cell))
            .clone()
    }

    pub fn block(&mut self, index: usize, length: i32, across: bool, held: bool) -> &Canvas {
        let cell = self.size.1;
        self.blocks
            .entry((index, length, across, held))
            .or_insert_with(|| {
                let lying = block(cell, length, index, held);
                if across {
                    lying
                } else {
                    lying.turned()
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_of_one_length_have_different_grain_and_each_keeps_its_own() {
        let made = |index| block(140, 2, index, false).into_picture().2;
        for index in 1..13 {
            assert_eq!(made(index), made(index));
            assert!((index + 1..13).all(|other| made(index) != made(other)));
        }
    }

    #[test]
    fn the_black_block_is_far_darker_than_the_rest_in_hand_or_not() {
        let grey = |index, held| {
            let pixels = block(140, 2, index, held).into_picture().2;
            pixels
                .iter()
                .map(|&pixel| usize::from(pixel))
                .sum::<usize>()
                / pixels.len()
        };
        for held in [false, true] {
            assert!(grey(0, held) + 90 < grey(5, held));
        }
    }

    #[test]
    fn the_box_is_open_only_on_the_right_in_the_row_of_the_black_block() {
        let (frame, cell) = (50, 140);
        let drawn = empty_box(frame * 2 + cell * 6, frame, cell);
        let side = drawn.size().0;
        for row in 0..6 {
            let y = frame + row * cell + cell / 2;
            assert!(drawn.at(frame / 2, y) < 160);
            assert_eq!(drawn.at(side - frame / 2, y) == PAPER, row == 2, "{row}");
            assert!(drawn.at(y, frame / 2) < 160 && drawn.at(y, side - frame / 2) < 160);
        }
    }
}
