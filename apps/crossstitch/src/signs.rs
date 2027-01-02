//! The signs that stand for threads.
//!
//! A chart file says which thread goes in a square, and names a sign from a
//! typeface this reader does not have. So each thread is given a sign from
//! here, in the order of the key. The first ones are the plainest and the
//! least alike, because most charts need only those.

use std::collections::BTreeMap;

/// Letters and digits that cannot be taken for one another, or for one of
/// the drawn signs, at two millimetres high.
const LETTERS: &[u8] = b"ABCEFHJKLMNPRTUWYZ34679";
const DRAWN: usize = 28;
/// Every sign once on paper and once in white on black.
const PLAIN: usize = DRAWN + LETTERS.len();
const _: () = assert!(crate::chart::MOST_THREADS <= 2 * PLAIN);

/// One sign at one size: how much ink there is in each pixel, 0 to 255.
pub struct Sign {
    pub ink: Vec<u8>,
    /// Whether it is drawn in paper on a square of ink.
    pub reversed: bool,
}

/// The signs drawn so far. A chart uses the same few hundreds of times over.
#[derive(Default)]
pub struct Signs {
    drawn: BTreeMap<(u8, u16), Sign>,
}

impl Signs {
    /// The sign for a thread, counted from 1, in a square `size` across.
    pub fn sign(&mut self, thread: u8, size: u16) -> &Sign {
        // Two sizes are in use at a time, so a few hundred is every sign a
        // chart has and the ones left from the text size before.
        if self.drawn.len() > 400 {
            self.drawn.clear();
        }
        self.drawn
            .entry((thread, size))
            .or_insert_with(|| draw(usize::from(thread.max(1)) - 1, size))
    }
}

fn draw(index: usize, size: u16) -> Sign {
    let shape = index % PLAIN;
    let ink = if shape < DRAWN {
        drawn(shape, size)
    } else {
        letter(char::from(LETTERS[shape - DRAWN]), size)
    };
    Sign {
        ink,
        reversed: index % (2 * PLAIN) >= PLAIN,
    }
}

/// A drawn sign, each pixel looked at in nine places so its edges are smooth.
fn drawn(shape: usize, size: u16) -> Vec<u8> {
    let edge = usize::from(size);
    let mut ink = Vec::with_capacity(edge * edge);
    let middle = f32::from(size) / 2.0;
    // The sign fills three quarters of the square, leaving the grid clear.
    let reach = f32::from(size) * 0.375;
    for row in 0..size {
        for column in 0..size {
            let mut hits = 0_u16;
            for down in [0.17, 0.5, 0.83] {
                for across in [0.17, 0.5, 0.83] {
                    let x = (f32::from(column) + across - middle) / reach;
                    let y = (f32::from(row) + down - middle) / reach;
                    hits += u16::from(inside(shape, x, y));
                }
            }
            ink.push(u8::try_from(hits * 255 / 9).unwrap_or(255));
        }
    }
    ink
}

/// Whether a point is in a sign. The sign reaches from -1 to 1 both ways,
/// with `y` growing downwards.
fn inside(shape: usize, x: f32, y: f32) -> bool {
    /// How far from the middle of a stroke its edge is.
    const PEN: f32 = 0.17;
    let (across, down) = (x.abs(), y.abs());
    let square = across.max(down);
    if square > 1.0 {
        return false;
    }
    let round = x.hypot(y);
    let diamond = across + down;
    // A triangle standing on its base, and how far outside its sides a
    // point is.
    let up = (2.0 * across - (y + 1.0)).max(y - 0.8);
    let hung = (2.0 * across - (1.0 - y)).max(-y - 0.8);
    let falling = (x - y).abs() / std::f32::consts::SQRT_2;
    let rising = (x + y).abs() / std::f32::consts::SQRT_2;
    match shape {
        // A cross.
        0 => falling < PEN || rising < PEN,
        // A disc.
        1 => round < 0.85,
        // An empty square.
        2 => square > 1.0 - 1.6 * PEN,
        // A triangle.
        3 => up < 0.0,
        // An upright cross.
        4 => across < PEN || down < PEN,
        // An empty circle.
        5 => round < 1.0 && round > 1.0 - 2.0 * PEN,
        // A diamond.
        6 => diamond < 1.0,
        // Upright bars.
        7 => across < PEN || (across > 0.6 && across < 0.6 + 2.0 * PEN),
        // A square.
        8 => square < 0.8,
        // A rising stroke.
        9 => rising < 1.3 * PEN,
        // A triangle hanging from its base.
        10 => hung < 0.0,
        // A small point.
        11 => round < 0.38,
        // An empty diamond.
        12 => diamond < 1.0 && diamond > 1.0 - 3.0 * PEN,
        // Level bars.
        13 => down < PEN || (down > 0.6 && down < 0.6 + 2.0 * PEN),
        // A square with a point in it.
        14 => square > 1.0 - 1.6 * PEN || round < 0.32,
        // A half disc.
        15 => (round < 0.95 && x < 0.0) || (round < 1.0 && round > 0.75),
        // A falling stroke.
        16 => falling < 1.3 * PEN,
        // A circle with a point in it.
        17 => (round < 1.0 && round > 1.0 - 1.6 * PEN) || round < 0.32,
        // An empty triangle.
        18 => up < 0.0 && up > -0.42,
        // A star of eight strokes.
        19 => square < 1.0 && (across < 0.1 || down < 0.1 || falling < 0.1 || rising < 0.1),
        // A roof.
        20 => (y - across + 0.45).abs() < 0.32,
        // A square cut in two from corner to corner.
        21 => x + y < 0.0 && square < 0.85,
        // An hourglass.
        22 => across < down && down < 0.9,
        // An empty triangle hanging from its base.
        23 => hung < 0.0 && hung > -0.42,
        // Four small squares.
        24 => across > 0.22 && down > 0.22 && square < 0.85,
        // A half disc, lower half filled.
        25 => (round < 0.95 && y > 0.0) || (round < 1.0 && round > 0.75),
        // A square crossed corner to corner.
        26 => square > 1.0 - 1.2 * PEN || falling < 0.1 || rising < 0.1,
        // A thick bar.
        _ => down < 0.4,
    }
}

/// A capital or a digit, centred in the square.
fn letter(character: char, size: u16) -> Vec<u8> {
    let edge = usize::from(size);
    let mut ink = vec![0; edge * edge];
    let tall = u32::from(size) * 7 / 10;
    let Some((width, height, grey)) = kobo_text::display_letter(character, tall) else {
        return ink;
    };
    let (width, height) = (
        usize::try_from(width).unwrap_or(0),
        usize::try_from(height).unwrap_or(0),
    );
    // Only the ink is placed. The box it comes in leaves room under the
    // letter for a tail none of these have.
    let drawn = |row: usize| {
        grey[row * width..(row + 1) * width]
            .iter()
            .any(|grey| *grey < 200)
    };
    let Some(top) = (0..height).find(|row| drawn(*row)) else {
        return ink;
    };
    let foot = (top..height).rev().find(|row| drawn(*row)).unwrap_or(top);
    let shown = foot + 1 - top;
    for row in 0..shown.min(edge) {
        let to_row = row + edge.saturating_sub(shown) / 2;
        for column in 0..width {
            // Both edges are cut alike when the box is wider than the square.
            let to_column = column + edge / 2;
            if to_column < width / 2 || to_column - width / 2 >= edge {
                continue;
            }
            ink[to_row * edge + to_column - width / 2] = 255 - grey[(top + row) * width + column];
        }
    }
    ink
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(ink: &[u8]) -> usize {
        ink.iter().map(|ink| usize::from(*ink)).sum::<usize>() * 100 / (ink.len() * 255)
    }

    #[test]
    fn every_sign_has_ink_and_leaves_paper_at_every_size_in_use() {
        for size in [20, 31, 64, 90, 118] {
            for index in 0..PLAIN {
                let sign = draw(index, size);
                assert_eq!(sign.ink.len(), usize::from(size) * usize::from(size));
                let share = share(&sign.ink);
                assert!((4..70).contains(&share), "sign {index} at {size}: {share}%");
                assert!(!sign.reversed);
                assert!(draw(index + PLAIN, size).reversed);
            }
        }
    }

    #[test]
    fn no_two_signs_look_alike_at_the_smallest_size() {
        let signs: Vec<Vec<u8>> = (0..PLAIN).map(|index| draw(index, 26).ink).collect();
        for (one, first) in signs.iter().enumerate() {
            for (other, second) in signs.iter().enumerate().skip(one + 1) {
                let apart: usize = first
                    .iter()
                    .zip(second)
                    .map(|(first, second)| usize::from(first.abs_diff(*second)))
                    .sum::<usize>()
                    / 255;
                // Of 676 pixels.
                assert!(apart >= 25, "signs {one} and {other} differ by {apart}");
            }
        }
    }
}
