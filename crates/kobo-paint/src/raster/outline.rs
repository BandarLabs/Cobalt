//! Boxes with round corners and what is drawn along their edges.

use super::area::{Area, Space};
use super::cover::Cover;
use crate::scene::Shape;

/// A box in whole pixels with the radii of its corners, from the top left one
/// clockwise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    pub area: Area,
    pub radii: [[f32; 2]; 4],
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
        Round { area, radii }.fitting()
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
            let r = [r[0] - by[x], r[1] - by[y]];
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
        let turn = |part: f32| {
            let a = (n as f32 + 2.0 + part) * std::f32::consts::FRAC_PI_2;
            [cx + rx * a.cos(), cy + ry * a.sin()]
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
