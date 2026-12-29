//! Boxes with round corners and what is drawn along their edges.

use super::area::{Area, Space};
use super::cover::Cover;
use crate::scene::{Bend, Shape};

/// A box in whole pixels with the radii of its corners, from the top left one
/// clockwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    pub area: Area,
    pub radii: [[f32; 2]; 4],
    pub bends: [Bend; 4],
}
impl Round {
    pub fn new(shape: &Shape, space: &Space) -> Self {
        let area = space.snap(&shape.rect);
        let radii = shape.radii.map(|r| {
            let r = [r[0] * space.scale[0], r[1] * space.scale[1]];
            // A corner that goes no way in one direction is not round.
            if r[0] > 0.25 && r[1] > 0.25 {
                r
            } else {
                [0.0; 2]
            }
        });
        let bends = shape.bends;
        Round { area, radii, bends }.fitting()
    }
    /// Radii that do not fit beside each other get smaller, all by the same.
    pub fn fitting(mut self) -> Self {
        // Corners may be larger than their box by any number, which must not
        // be too large to add up.
        let r = self.radii.map(|r| {
            let r = r.map(|v| v.min(1.0e8));
            if r[0] > 0.0 && r[1] > 0.0 {
                r
            } else {
                [0.0; 2]
            }
        });
        self.radii = r;
        let (w, h) = (self.area.width() as f32, self.area.height() as f32);
        let sides = [
            (w, r[0][0] + r[1][0]),
            (h, r[1][1] + r[2][1]),
            (w, r[2][0] + r[3][0]),
            (h, r[3][1] + r[0][1]),
        ];
        let least = sides
            .iter()
            .filter(|s| s.1 > s.0)
            .map(|s| s.0 / s.1)
            .fold(1.0, f32::min);
        if least < 1.0 {
            self.radii = r.map(|c| c.map(|v| v * least));
        }
        self
    }
    pub fn is_square(&self) -> bool {
        self.radii == [[0.0; 2]; 4]
    }
    /// Whether any corner that is round reaches into an area.
    pub fn is_square_in(&self, a: &Area) -> bool {
        let b = &self.area;
        let at = [
            (b.left, b.top, 1, 1),
            (b.right, b.top, -1, 1),
            (b.right, b.bottom, -1, -1),
            (b.left, b.bottom, 1, -1),
        ];
        self.radii.iter().zip(at).all(|(r, (x, y, dx, dy))| {
            if r[0] == 0.0 {
                return true;
            }
            let (x1, y1) = (x + dx * r[0].ceil() as i32, y + dy * r[1].ceil() as i32);
            Area::new(x.min(x1), y.min(y1), x.max(x1), y.max(y1))
                .and(a)
                .is_empty()
        })
    }
    /// The box that is left when each side goes in by so much. Sides that go
    /// in by less than nothing go out, and corners that are round grow with
    /// them.
    #[must_use]
    pub fn inside(&self, by: [f32; 4]) -> Edge {
        let a = &self.area;
        let of = [[3, 0], [1, 0], [1, 2], [3, 2]];
        let mut n = 0;
        let radii = self.radii.map(|r| {
            let [x, y] = of[n];
            n += 1;
            if r[0] == 0.0 {
                return r;
            }
            let k = self.bends[n - 1].shrinks();
            let r = [r[0] - by[x] * k, r[1] - by[y] * k];
            if r[0] > 0.0 && r[1] > 0.0 {
                r
            } else {
                [0.0; 2]
            }
        });
        Edge {
            sides: [
                a.top as f32 + by[0],
                a.right as f32 - by[1],
                a.bottom as f32 - by[2],
                a.left as f32 + by[3],
            ],
            radii,
            bends: self.bends,
        }
    }
    pub fn edge(&self) -> Edge {
        self.inside([0.0; 4])
    }
    pub fn cover(&self, within: Area) -> Cover {
        let mut c = Cover::new(self.area.and(&within));
        c.polygon(&self.edge().around());
        c
    }
}

/// The edge of a box, which need not be on whole pixels.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    /// Top, right, bottom and left.
    pub sides: [f32; 4],
    pub radii: [[f32; 2]; 4],
    pub bends: [Bend; 4],
}
impl Edge {
    /// The points of a corner from one part of its bow to another, the whole
    /// of it going from 0 to 1, clockwise around the box.
    fn corner(&self, n: usize, from: f32, to: f32, out: &mut Vec<[f32; 2]>) {
        let [top, right, bottom, left] = self.sides;
        let [rx, ry] = self.radii[n];
        let (x, y) = [(left, top), (right, top), (right, bottom), (left, bottom)][n];
        if rx == 0.0 {
            out.push([x, y]);
            return;
        }
        let (cx, cy) = (
            if x == left { x + rx } else { x - rx },
            if y == top { y + ry } else { y - ry },
        );
        // No point is more than a hundredth of a pixel off.
        let steps = ((rx.max(ry) * 25.0).sqrt() * (to - from).abs()).ceil();
        let bend = self.bends[n];
        let is_usual = bend == Bend::default();
        // A bent one is sharp somewhere.
        let steps = if is_usual {
            steps
        } else {
            (steps * 2.0).max(8.0)
        };
        let turn = |part: f32| {
            if is_usual {
                let a = (n as f32 + 2.0 + part) * std::f32::consts::FRAC_PI_2;
                return [cx + rx * a.cos(), cy + ry * a.sin()];
            }
            // Clockwise, the corners at the top left and the bottom right
            // begin at their upright sides, and the others at the level ones.
            let [across, down] = bend.at(if n % 2 == 0 { part } else { 1.0 - part });
            [cx + (x - cx) * across, cy + (y - cy) * down]
        };
        for i in 0..=steps as usize {
            out.push(turn(from + (to - from) * i as f32 / steps.max(1.0)));
        }
    }
    /// All of the edge, clockwise.
    pub fn around(&self) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        (0..4).for_each(|n| self.corner(n, 0.0, 1.0, &mut out));
        out
    }
    /// The points of a short way along the edge that begins at `part` of a
    /// corner and goes on clockwise, or that ends there if not `on`.
    pub fn past(&self, n: usize, part: f32, on: bool, far: f32) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        let r = self.radii[n];
        if r[0] > 0.0 {
            let by = far / r[0].max(r[1]);
            let (from, to) = match on {
                true => (part, (part + by).min(1.0)),
                false => ((part - by).max(0.0), part),
            };
            self.corner(n, from, to, &mut out);
            return out;
        }
        self.corner(n, 0.0, 1.0, &mut out);
        let Some(&[x, y]) = out.first() else {
            return out;
        };
        let [top, right, bottom, left] = self.sides;
        // Along the side that begins here, or back along the one that ends.
        let way = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
        let [dx, dy]: [f32; 2] = match on {
            true => way[n],
            false => way[(n + 3) % 4].map(|v| -v),
        };
        let (across, down) = (
            far.min((right - left).max(0.0)),
            far.min((bottom - top).max(0.0)),
        );
        let there = [x + dx * across, y + dy * down];
        out.insert(if on { 1 } else { 0 }, there);
        out
    }
    /// The points of one side from the middle of one corner to that of the
    /// next, where `parts` says for each corner where its middle is.
    pub fn side(&self, n: usize, parts: &[f32; 4]) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        self.corner(n, parts[n], 1.0, &mut out);
        let next = (n + 1) % 4;
        self.corner(next, 0.0, parts[next], &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_corner_goes_the_way_it_is_bent_and_ends_where_the_sides_begin() {
        let corner = |power: f32| {
            let edge = Edge {
                sides: [0.0, 100.0, 100.0, 0.0],
                radii: [[40.0; 2]; 4],
                bends: [Bend::new(power); 4],
            };
            let mut all = Vec::new();
            edge.corner(0, 0.0, 1.0, &mut all);
            all
        };
        // How far its middle is from the corner of the box, along one side.
        for (power, middle) in [
            (f32::NEG_INFINITY, 40.0),
            (-1.0, 28.28),
            (0.0, 20.0),
            (1.0, 11.72),
            (2.0, 6.36),
            (f32::INFINITY, 0.0),
        ] {
            let all = corner(power);
            let near = |a: &[f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 0.3;
            assert!(near(&all[0], [0.0, 40.0]), "{power} {all:?}");
            assert!(near(&all[all.len() - 1], [40.0, 0.0]), "{power}");
            let closest = |p: &[f32; 2]| (p[0] - p[1]).abs();
            let mid = all.iter().min_by(|a, b| closest(a).total_cmp(&closest(b)));
            let mid = mid.expect("there are some");
            assert!(
                (mid[0] + mid[1] - 2.0 * middle).abs() < 1.5,
                "{power} {mid:?}"
            );
        }
    }
}
