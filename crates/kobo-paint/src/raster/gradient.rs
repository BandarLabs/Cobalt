//! Colors that change along the way.

use super::area::Space;
use super::cover::of;
use super::surface::tone;
use crate::scene::{Brush, Color};
use std::f32::consts::TAU;

/// What is between two stops that are not at the same place.
struct Piece<const N: usize> {
    from: f32,
    to: f32,
    /// The color at its beginning, multiplied with its alpha, and how much of
    /// it is added on the way.
    color: [f32; N],
    by: [f32; N],
    alpha: [f32; 2],
    /// It has one color all along.
    even: Option<([u8; N], u8)>,
}
impl<const N: usize> Piece<N> {
    fn at(&self, t: f32) -> ([u8; N], u8) {
        if let Some(c) = self.even {
            return c;
        }
        let part = ((t - self.from) / (self.to - self.from)).clamp(0.0, 1.0);
        let color = std::array::from_fn(|k| (self.color[k] + self.by[k] * part + 0.5) as u8);
        let alpha = (self.alpha[0] + self.alpha[1] * part + 0.5) as u8;
        (color, alpha)
    }
}
/// The colors from stop to stop. They are mixed multiplied with their alpha, or
/// a color that ends in nothing would turn grey on its way.
///
/// Each pixel is worked out for itself. A list of so many colors to choose from
/// has the edge between two of them a pixel off where the way is long.
struct Stops<const N: usize> {
    /// Where the first one is.
    first: f32,
    before: ([u8; N], u8),
    after: ([u8; N], u8),
    pieces: Vec<Piece<N>>,
    /// The piece that the last pixel was in, as the next one mostly is.
    last: usize,
}
impl<const N: usize> Stops<N> {
    fn of(stops: &[(f32, Color)]) -> Option<Self> {
        let whole = |c: Color| {
            let [r, g, b, a] = c.0;
            (tone::<N>([r, g, b]).map(|c| of(c, a)), a)
        };
        let parts = |c: Color| {
            let [r, g, b, a] = c.0;
            let share = f32::from(a) / 255.0;
            tone::<N>([r, g, b]).map(|c| f32::from(c) * share)
        };
        let pair = |w: &[(f32, Color)]| {
            let ((from, a), (to, b)) = (w[0], w[1]);
            let (start, end) = (parts(a), parts(b));
            let (first, last) = (f32::from(a.0[3]), f32::from(b.0[3]));
            (to > from).then(|| Piece {
                from,
                to,
                color: start,
                by: std::array::from_fn(|k| end[k] - start[k]),
                alpha: [first, last - first],
                even: (a == b).then(|| whole(a)),
            })
        };
        Some(Stops {
            first: stops.first()?.0,
            before: whole(stops.first()?.1),
            after: whole(stops.last()?.1),
            pieces: stops.windows(2).filter_map(pair).collect(),
            last: 0,
        })
    }
    fn at(&mut self, t: f32) -> ([u8; N], u8) {
        if t < self.first {
            return self.before;
        }
        let is_in = |p: &Piece<N>| p.from <= t && t < p.to;
        if let Some(p) = self.pieces.get(self.last).filter(|p| is_in(p)) {
            return p.at(t);
        }
        let n = self.pieces.partition_point(|p| p.to <= t);
        match self.pieces.get(n) {
            Some(p) if p.from <= t => {
                self.last = n;
                p.at(t)
            }
            // Between two pieces there is no room, but sums are not exact.
            Some(p) => p.at(p.from),
            None => self.after,
        }
    }
}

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
    /// How far the last stop is from the first.
    far: f32,
    repeats: bool,
    is_clear: bool,
    stops: Stops<N>,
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
        Some(Gradient {
            way,
            space,
            first,
            far,
            repeats: *repeats && far > 1e-6,
            is_clear: stops.iter().any(|s| s.1 .0[3] < 255),
            stops: Stops::of(stops)?,
        })
    }
    pub fn is_clear(&self) -> bool {
        self.is_clear
    }
    /// Whether it goes straight across, so that all rows are like the first.
    pub fn is_same_in_each_row(&self) -> bool {
        matches!(self.way, Way::Along { by, .. } if by[1] == 0.0)
    }
    /// The colors of a row of pixels.
    pub fn row(
        &mut self,
        x: i32,
        y: i32,
        color: &mut Vec<[u8; N]>,
        alpha: &mut Vec<u8>,
        count: usize,
    ) {
        color.clear();
        alpha.clear();
        let s = &self.space;
        let py = (y as f32 + 0.5 - s.moved[1]) / s.scale[1];
        let step = 1.0 / s.scale[0];
        let start = (x as f32 + 0.5 - s.moved[0]) * step;
        let (first, far, repeats, is_clear) = (self.first, self.far, self.repeats, self.is_clear);
        let stops = &mut self.stops;
        let mut put = |t: f32| {
            let t = match repeats {
                true => {
                    let round = (t - first) / far;
                    first + (round - round.floor()) * far
                }
                false => t,
            };
            let (c, a) = stops.at(t);
            color.push(c);
            if is_clear {
                alpha.push(a);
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

/// How much of a brush is seen in each pixel of a box that it fills, told row
/// by row.
pub fn alphas(brush: &Brush, [w, h]: [usize; 2], mut tell: impl FnMut(usize, &[u8])) {
    let space = Space {
        scale: [1.0; 2],
        moved: [0.0; 2],
    };
    let all = match brush {
        Brush::Solid(c) => c.0[3],
        _ => 255,
    };
    let mut gradient = Gradient::<1>::new(brush, space).filter(Gradient::is_clear);
    let (mut color, mut alpha) = (Vec::new(), vec![all; w]);
    for y in 0..h {
        if let Some(g) = &mut gradient {
            g.row(0, y as i32, &mut color, &mut alpha, w);
        }
        tell(y, &alpha);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color([255, 0, 0, 255]);
    const BLUE: Color = Color([0, 0, 255, 255]);

    #[test]
    fn a_color_is_the_same_however_far_the_stops_beside_it_go_on() {
        let mut short = Stops::<3>::of(&[(0.0, RED), (0.7, BLUE), (0.7, RED)]).unwrap();
        let mut long = Stops::<3>::of(&[(0.0, RED), (0.7, BLUE), (0.7, RED), (1.0, RED)]).unwrap();
        for i in 0..=1000 {
            let t = i as f32 / 1000.0;
            assert_eq!(short.at(t), long.at(t), "{t}");
        }
        assert_eq!(long.at(0.7), ([255, 0, 0], 255));
    }
    #[test]
    fn a_color_that_fades_keeps_what_it_looks_like() {
        let clear = Color([255, 0, 0, 0]);
        let mut s = Stops::<3>::of(&[(0.0, RED), (1.0, clear)]).unwrap();
        assert_eq!(s.at(0.5), ([128, 0, 0], 128));
        assert_eq!(s.at(-1.0), ([255, 0, 0], 255));
        assert_eq!(s.at(2.0), ([0, 0, 0], 0));
    }
    #[test]
    fn stops_that_are_all_at_one_place_have_two_colors() {
        let mut s = Stops::<3>::of(&[(0.5, RED), (0.5, BLUE)]).unwrap();
        assert_eq!((s.at(0.4).0, s.at(0.5).0), ([255, 0, 0], [0, 0, 255]));
    }
}
