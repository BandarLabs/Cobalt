//! Colors that change along the way.

use super::area::Space;
use super::cover::of;
use super::surface::tone;
use crate::scene::{Brush, Color};
use std::f32::consts::TAU;

/// So many colors stand for all those between the first stop and the last.
const STEPS: usize = 1024;

enum Way {
    Along { by: [f32; 2], from: f32 },
    Out { at: [f32; 2], by: [f32; 2] },
    Around { at: [f32; 2], angle: f32 },
}
/// A gradient that knows its color at each pixel.
pub struct Gradient<const N: usize> {
    way: Way,
    space: Space,
    first: f32,
    /// One over how far the last stop is from the first.
    part: f32,
    repeats: bool,
    color: Vec<[u8; N]>,
    alpha: Option<Vec<u8>>,
}
impl<const N: usize> Gradient<N> {
    /// `None` for a brush that has one color only.
    pub fn new(brush: &Brush, space: Space) -> Option<Self> {
        let (way, stops, repeats) = match brush {
            Brush::Solid(_) | Brush::Film(..) => return None,
            Brush::Linear {
                from,
                to,
                stops,
                repeats,
            } => {
                let d = [to[0] - from[0], to[1] - from[1]];
                let long = (d[0] * d[0] + d[1] * d[1]).max(1e-9);
                let by = [d[0] / long, d[1] / long];
                let from = -(from[0] * by[0] + from[1] * by[1]);
                (Way::Along { by, from }, stops, repeats)
            }
            Brush::Radial {
                at,
                radii,
                stops,
                repeats,
            } => {
                let by = radii.map(|r| 1.0 / r.max(1e-4));
                (Way::Out { at: *at, by }, stops, repeats)
            }
            Brush::Conic {
                at,
                angle,
                stops,
                repeats,
            } => (
                Way::Around {
                    at: *at,
                    angle: *angle,
                },
                stops,
                repeats,
            ),
        };
        let (first, last) = (stops.first()?.0, stops.last()?.0);
        let far = last - first;
        // All stops at one place: one color before it and one after.
        let part = if far > 1e-6 { 1.0 / far } else { 1e6 };
        let (color, alpha) = table::<N>(stops, first, far);
        Some(Gradient {
            way,
            space,
            first,
            part,
            repeats: *repeats && far > 1e-6,
            color,
            alpha: alpha.iter().any(|&a| a < 255).then_some(alpha),
        })
    }
    pub fn is_clear(&self) -> bool {
        self.alpha.is_some()
    }
    /// Whether it goes straight across, so that all rows are like the first.
    pub fn is_same_in_each_row(&self) -> bool {
        matches!(self.way, Way::Along { by, .. } if by[1] == 0.0)
    }
    /// The colors of a row of pixels.
    pub fn row(&self, x: i32, y: i32, color: &mut Vec<[u8; N]>, alpha: &mut Vec<u8>, count: usize) {
        color.clear();
        alpha.clear();
        let s = &self.space;
        let py = (y as f32 + 0.5 - s.moved[1]) / s.scale[1];
        let step = 1.0 / s.scale[0];
        let start = (x as f32 + 0.5 - s.moved[0]) * step;
        let mut put = |t: f32| {
            let t = (t - self.first) * self.part;
            let t = if self.repeats { t - t.floor() } else { t };
            let i = (t.clamp(0.0, 1.0) * (STEPS - 1) as f32 + 0.5) as usize;
            color.push(self.color[i]);
            if let Some(a) = &self.alpha {
                alpha.push(a[i]);
            }
        };
        let each = (0..count).map(|i| start + i as f32 * step);
        match self.way {
            Way::Along { by, from } => {
                let base = py * by[1] + from;
                if by[0] == 0.0 {
                    // Straight down a row is all one color.
                    put(base);
                    let last = color[0];
                    color.resize(count, last);
                    let last = alpha.first().copied();
                    alpha.resize(last.map_or(0, |_| count), last.unwrap_or(255));
                    return;
                }
                each.for_each(|px| put(px * by[0] + base));
            }
            Way::Out { at, by } => {
                let b = (py - at[1]) * by[1];
                each.for_each(|px| {
                    let a = (px - at[0]) * by[0];
                    put((a * a + b * b).sqrt());
                });
            }
            Way::Around { at, angle } => each.for_each(|px| {
                let a = (px - at[0]).atan2(at[1] - py) - angle;
                put((a / TAU).rem_euclid(1.0));
            }),
        }
    }
}

/// The colors from the first stop to the last at even steps, multiplied with
/// their alpha. They are mixed that way too, or a color that ends in nothing
/// would turn grey on its way.
fn table<const N: usize>(stops: &[(f32, Color)], first: f32, far: f32) -> (Vec<[u8; N]>, Vec<u8>) {
    let mut next = 0;
    let mixed = (0..STEPS).map(|i| {
        let t = first + far * i as f32 / (STEPS - 1) as f32;
        while next < stops.len() && stops[next].0 <= t {
            next += 1;
        }
        let b = stops[next.min(stops.len() - 1)];
        let a = stops[next.saturating_sub(1)];
        let wide = b.0 - a.0;
        let part = if wide > 0.0 { (t - a.0) / wide } else { 0.0 };
        let (ca, cb) = (a.1 .0.map(f32::from), b.1 .0.map(f32::from));
        let alpha = ca[3] + (cb[3] - ca[3]) * part;
        let rgb: [u8; 3] = std::array::from_fn(|k| {
            let v = ca[k] * ca[3] + (cb[k] * cb[3] - ca[k] * ca[3]) * part;
            (v / alpha.max(1e-3) + 0.5) as u8
        });
        let alpha = (alpha + 0.5) as u8;
        (tone::<N>(rgb).map(|c| of(c, alpha)), alpha)
    });
    mixed.unzip()
}
