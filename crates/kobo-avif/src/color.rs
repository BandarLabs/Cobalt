//! From the numbers of a picture to colors.
//!
//! They stand for a brightness and how far a color is off it, in one of a
//! handful of ways that differ in how much of each color the brightness has.

use crate::boxes::Meaning;
use heifer_av1_dec::{NativePicture, SamplePlanes};

/// Puts a row of one tile behind what is there.
pub fn lay(from: &NativePicture, part: usize, y: usize, to: &mut Vec<u16>) {
    let half = usize::from(from.subsampling_x && part > 0);
    let wide = (from.width as usize + half) >> half;
    let own = y * wide..(y + 1) * wide;
    match &from.planes {
        SamplePlanes::U8(p) => {
            let own = p.get(part).and_then(|p| p.get(own));
            to.extend(own.unwrap_or_default().iter().map(|v| u16::from(*v)));
        }
        SamplePlanes::U16(p) => {
            let own = p.get(part).and_then(|p| p.get(own));
            to.extend(own.unwrap_or_default());
        }
    }
}
pub fn has_colors(of: &NativePicture) -> bool {
    let count = match &of.planes {
        SamplePlanes::U8(p) => p.len(),
        SamplePlanes::U16(p) => p.len(),
    };
    count >= 3
}

/// How to get at the colors of numbers of so many bits.
pub struct Mix {
    how: How,
    /// What nothing is, and by how much each number counts for the 255 of a
    /// color, times 65536.
    black: i32,
    bright: i32,
    mid: i32,
    tint: i32,
    top: i32,
}
enum How {
    /// The parts of red and blue in the brightness, times 65536.
    Parts {
        red: i32,
        green_blue: i32,
        green_red: i32,
        blue: i32,
    },
    /// Green, blue and red as they are.
    Plain,
    /// Two differences and a mean.
    Lifted,
}
const ONE: f64 = 65536.0;

impl Mix {
    pub fn new(means: Meaning, bits: u8) -> Mix {
        let bits = bits.clamp(8, 12);
        let top = (1 << bits) - 1;
        let step = 1 << (bits - 8);
        // Not all of the numbers are used, from the days of television.
        let (black, bright, tint) = match means.full {
            true => (0, top, top),
            false => (16 * step, 219 * step, 224 * step),
        };
        let of = |all: i32| (255.0 * ONE / f64::from(all)).round() as i32;
        let parts = |red: f64, blue: f64| {
            let green = 1.0 - red - blue;
            let n = |v: f64| (v * 4096.0).round() as i32;
            How::Parts {
                red: n(2.0 * (1.0 - red)),
                blue: n(2.0 * (1.0 - blue)),
                green_red: n(2.0 * (1.0 - red) * red / green),
                green_blue: n(2.0 * (1.0 - blue) * blue / green),
            }
        };
        Mix {
            how: match means.matrix {
                0 => How::Plain,
                1 => parts(0.2126, 0.0722),
                4 => parts(0.30, 0.11),
                7 => parts(0.212, 0.087),
                8 => How::Lifted,
                9 | 10 => parts(0.2627, 0.0593),
                // What is not said is taken for this too.
                _ => parts(0.299, 0.114),
            },
            black,
            bright: of(bright),
            mid: 1 << (bits - 1),
            tint: of(tint),
            top,
        }
    }
    /// A brightness alone.
    pub fn grey(&self, v: u16) -> u8 {
        level((i32::from(v).min(self.top) - self.black) * self.bright)
    }
    /// Whether the brightness alone is what the picture looks like without
    /// its colors.
    pub fn is_bright(&self) -> bool {
        !matches!(self.how, How::Plain)
    }
    pub fn color(&self, v: [u16; 3]) -> [u8; 3] {
        let [y, u, v] = v.map(|v| i32::from(v).min(self.top));
        if matches!(self.how, How::Plain) {
            return [v, y, u].map(|c| level((c - self.black) * self.bright));
        }
        let y = (y - self.black) * self.bright;
        let [u, v] = [u, v].map(|c| (c - self.mid) * self.tint);
        match self.how {
            How::Parts {
                red,
                green_blue,
                green_red,
                blue,
            } => {
                // Kept within the 32 bits that the reader is quick with.
                let of = |c: i32, by: i32| (c >> 6) * by / 64;
                [
                    y + of(v, red),
                    y - of(u, green_blue) - of(v, green_red),
                    y + of(u, blue),
                ]
                .map(level)
            }
            _ => [y - u + v, y + u, y - u - v].map(level),
        }
    }
}
fn level(v: i32) -> u8 {
    ((v + 32768) >> 16).clamp(0, 255) as u8
}
