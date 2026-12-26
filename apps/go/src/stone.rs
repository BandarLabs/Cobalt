//! What the stones look like.
//!
//! Slate is not quite black and shell is not quite flat. A stone here has the
//! broad dull light that slate has, or the thin edge and faint grain of shell,
//! and a little shadow where it touches the board. All of it is worked out
//! once for the size a board is drawn at and then only laid down, since a
//! board can hold three hundred and sixty-one of them.
//!
//! The panel has sixteen greys. Between two of the darkest the steps show as
//! rings, so the light on a black stone is broken up into fine grain. Every
//! other tone is one the panel has.

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a stone is less than two hundred pixels across"
)]

use crate::letters::{portion, Canvas};
use crate::rules::Stone;

/// One of the panel's sixteen greys.
const fn grey(step: u8) -> f32 {
    (step * 17) as f32
}

/// Below this many pixels across, the grain of shell is only dirt.
const GRAINED: i32 = 60;
/// How many different grains there are, so that no two stones side by side
/// were cut from the same place.
const GRAINS: usize = 6;

/// A small picture with a share for how much of each pixel it covers.
#[derive(Clone, Debug)]
struct Sprite {
    /// How far it reaches either side of its middle.
    half: i32,
    tones: Vec<u8>,
    shares: Vec<u8>,
}

impl Sprite {
    /// Works out each pixel from how far it is from the middle, in pixels.
    fn new(half: i32, mut at: impl FnMut(f32, f32) -> (f32, f32)) -> Self {
        let size = usize::try_from((2 * half + 1) * (2 * half + 1)).unwrap_or(0);
        let (mut tones, mut shares) = (Vec::with_capacity(size), Vec::with_capacity(size));
        for down in -half..=half {
            for across in -half..=half {
                let (tone, share) = at(across as f32, down as f32);
                tones.push(tone.clamp(0.0, 255.0) as u8);
                shares.push(portion(share));
            }
        }
        Self {
            half,
            tones,
            shares,
        }
    }

    /// Lays the picture down with its middle on a pixel, `strength` parts of
    /// 255 as strongly as it was drawn.
    fn lay(&self, canvas: &mut Canvas, (x, y): (i32, i32), strength: u8) {
        let wide = 2 * self.half + 1;
        for row in 0..wide {
            let left = x - self.half;
            // Clipped here once, so that the pixels need no check each.
            let from = (-left).clamp(0, wide);
            let to = (canvas.width - left).clamp(from, wide);
            let span = |at: i32| usize::try_from(row * wide + at).unwrap_or(0);
            let (tones, shares) = (
                &self.tones[span(from)..span(to)],
                &self.shares[span(from)..span(to)],
            );
            let under = canvas.row(y - self.half + row, left + from, left + to);
            for ((pixel, &tone), &share) in under.iter_mut().zip(tones).zip(shares) {
                if share == 0 {
                    continue;
                }
                let share = if strength == 255 {
                    u32::from(share)
                } else {
                    u32::from(share) * u32::from(strength) / 255
                };
                *pixel = if share == 255 {
                    tone
                } else {
                    let mixed = u32::from(tone) * share + u32::from(*pixel) * (255 - share);
                    ((mixed + 127) / 255) as u8
                };
            }
        }
    }
}

/// The stones and their shadow at one size.
#[derive(Clone, Debug)]
pub struct Stones {
    across: i32,
    black: Sprite,
    white: Vec<Sprite>,
    shadow: Sprite,
}

impl Stones {
    /// Stones for a board with lines `across` pixels apart. They all but
    /// touch, as they do on a board.
    #[must_use]
    pub fn new(across: i32) -> Self {
        let across = across.max(6);
        let radius = across as f32 * 0.487;
        let half = across / 2 + 1;
        let grains = if across >= GRAINED { GRAINS } else { 1 };
        Self {
            across,
            black: Sprite::new(half, |x, y| (slate(x, y, radius), cover(x, y, radius))),
            white: (0..grains)
                .map(|cut| {
                    let grained = across >= GRAINED;
                    Sprite::new(half, |x, y| {
                        (shell(x, y, radius, cut, grained), cover(x, y, radius))
                    })
                })
                .collect(),
            shadow: Sprite::new(half + 3 + across / 20, |x, y| {
                let off = (across as f32 * 0.032).max(1.2);
                let far = (x - off).hypot(y - off);
                let share = (radius + off * 0.6 - far) / (off * 1.2) + 0.5;
                (grey(2), share.clamp(0.0, 1.0) * 0.42)
            }),
        }
    }

    #[must_use]
    pub const fn across(&self) -> i32 {
        self.across
    }

    /// Shadows go down before any stone does, so that none falls on another.
    pub fn shade(&self, canvas: &mut Canvas, at: (i32, i32)) {
        self.shadow.lay(canvas, at, 255);
    }

    /// Lays a stone down. `cut` picks its grain.
    pub fn lay(&self, canvas: &mut Canvas, at: (i32, i32), stone: Stone, cut: usize) {
        self.sprite(stone, cut).lay(canvas, at, 255);
    }

    /// A stone that is not there yet, or no longer: the board shows through.
    pub fn hint(&self, canvas: &mut Canvas, at: (i32, i32), stone: Stone, cut: usize) {
        let strength = match stone {
            Stone::Black => 145,
            Stone::White => 175,
        };
        self.sprite(stone, cut).lay(canvas, at, strength);
    }

    fn sprite(&self, stone: Stone, cut: usize) -> &Sprite {
        match stone {
            Stone::Black => &self.black,
            Stone::White => &self.white[cut % self.white.len()],
        }
    }
}

/// How much of a pixel a round stone covers.
fn cover(x: f32, y: f32, radius: f32) -> f32 {
    radius - x.hypot(y) + 0.5
}

/// Slate: nearly black, with a broad dull light from the upper left.
fn slate(x: f32, y: f32, radius: f32) -> f32 {
    let (across, down) = (x / radius + 0.30, y / radius + 0.36);
    let light = (-(across * across + down * down) / (2.0 * 0.42 * 0.42)).exp();
    let tone = 10.0 + 40.0 * light;
    // A fine even noise, a little different at every pixel, decides which of
    // the two nearest greys each gets.
    let noise =
        (52.982_918 * (0.067_110_56 * (x + 200.0) + 0.005_837_15 * (y + 200.0)).fract()).fract();
    grey(((tone / 17.0 + noise) as u8).min(3))
}

/// Shell: white, with an edge that is finest where the light comes from.
fn shell(x: f32, y: f32, radius: f32, cut: usize, grained: bool) -> f32 {
    let (across, down) = (x / radius, y / radius);
    let mut tone = grey(15);
    if grained {
        // Lines of growth: nearly straight, a little bent, and gone before
        // they reach the edge.
        let angle = [0.35_f32, -0.5, 1.1, 2.0, -1.2, 2.7][cut % GRAINS];
        let (sine, cosine) = angle.sin_cos();
        let along = across * cosine + down * sine;
        let over = down * cosine - across * sine;
        let bent = along + 0.13 * over * over + [0.03, 0.0, 0.06][cut % 3];
        let gap = 0.21;
        let off = ((bent / gap).rem_euclid(1.0) - 0.5).abs() * gap * radius;
        let fade = ((0.86 - across.hypot(down)) / 0.25).clamp(0.0, 1.0);
        if (1.0 - off).clamp(0.0, 1.0) * fade > 0.42 {
            tone = grey(14);
        }
    }
    // The far side turns away from the light.
    let turned = (((across + 0.14).hypot(down + 0.14) - 0.86) / 0.25).clamp(0.0, 1.0);
    tone -= (turned * 3.0).round() * 17.0;
    let slope = f32::midpoint((across + down) / std::f32::consts::SQRT_2, 1.0);
    let edge = radius * 0.028 + 0.55 + slope * radius * 0.040;
    let ring = (x.hypot(y) - (radius - edge) + 0.5).clamp(0.0, 1.0);
    tone * (1.0 - ring) + grey(4) * ring
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(across: i32, stone: Stone) -> Canvas {
        let mut canvas = Canvas::new(across + 20, across + 20, 0xdd);
        let middle = (across / 2 + 10, across / 2 + 10);
        Stones::new(across).lay(&mut canvas, middle, stone, 2);
        canvas
    }

    #[test]
    fn stones_side_by_side_all_but_touch_and_do_not_overlap() {
        for across in [40, 54, 79, 112, 130] {
            let canvas = drawn(across, Stone::Black);
            let mut middle = canvas
                .grey
                .chunks(usize::try_from(canvas.width).expect("width"));
            let row = middle
                .nth(usize::try_from(across / 2 + 10).expect("row"))
                .expect("row");
            let wide = row.iter().filter(|&&grey| grey < 0x80).count();
            let wide = i32::try_from(wide).expect("small");
            assert!(wide <= across, "{wide} of {across}");
            assert!(wide >= across - across / 25 - 2, "{wide} of {across}");
        }
    }

    #[test]
    fn black_is_dark_and_white_is_the_brightest_thing_on_the_board() {
        for across in [54, 112] {
            let middle = |stone| {
                let canvas = drawn(across, stone);
                let at = (across / 2 + 14) * canvas.width + across / 2 + 14;
                canvas.grey[usize::try_from(at).expect("inside")]
            };
            assert!(middle(Stone::Black) <= 0x33);
            assert!(middle(Stone::White) >= 0xee);
        }
    }

    #[test]
    fn a_stone_over_the_edge_of_the_picture_is_cut_off_there() {
        let stones = Stones::new(54);
        let mut canvas = Canvas::new(40, 30, 0xdd);
        for at in [(0, 0), (39, 29), (-20, 10), (60, 40), (-90, -90)] {
            stones.shade(&mut canvas, at);
            stones.lay(&mut canvas, at, Stone::White, 0);
            stones.hint(&mut canvas, at, Stone::Black, 0);
        }
        assert_eq!(canvas.grey.len(), 1_200);
    }
}
