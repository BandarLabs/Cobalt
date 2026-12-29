//! Boxes at the side that others go around.

use crate::style::{Clear, Float};
use crate::Id;

#[derive(Clone, Debug)]
struct Shape {
    id: Id,
    top: f32,
    bottom: f32,
    /// How far it reaches in from the side.
    edge: f32,
    /// One that takes no room along lines only says how far down what goes
    /// below it is.
    is_thin: bool,
    /// Lines go around this and not around the box.
    form: Option<Box<Form>>,
}
/// The corners of what lines go around, one after another, and how far they
/// stay away from it.
#[derive(Clone, Debug)]
pub(crate) struct Form {
    pub corners: Vec<[f32; 2]>,
    pub margin: f32,
}
impl Form {
    /// How far it reaches to the left and to the right between two heights.
    fn reach(&self, from: f32, to: f32) -> Option<[f32; 2]> {
        let by = self.margin;
        let mut out: Option<[f32; 2]> = None;
        let mut add = |x: f32| {
            let [l, r] = out.unwrap_or([x, x]);
            out = Some([l.min(x), r.max(x)]);
        };
        for (i, &a) in self.corners.iter().enumerate() {
            let b = self.corners[(i + 1) % self.corners.len()];
            // The room around a corner is round.
            let off = (from - a[1]).max(a[1] - to).max(0.0);
            // Touching the end of a line alone takes none of its room.
            if off < by || (from >= to && off <= by) {
                let x = (by * by - off * off).sqrt();
                add(a[0] - x);
                add(a[0] + x);
            }
            // And that around an edge is as wide everywhere.
            let [x, y] = [b[0] - a[0], b[1] - a[1]];
            let long = x.hypot(y);
            let aside = match by > 0.0 && long > 0.0 {
                true => [y * by / long, -x * by / long],
                false => [0.0; 2],
            };
            for s in [1.0, -1.0] {
                let a = [a[0] + s * aside[0], a[1] + s * aside[1]];
                let b = [a[0] + x, a[1] + y];
                let (a, b) = if a[1] <= b[1] { (a, b) } else { (b, a) };
                let touches = from < to && (b[1] == from || a[1] == to);
                if b[1] < from || a[1] > to || touches {
                    continue;
                }
                let at = |y: f32| match b[1] > a[1] {
                    true => a[0] + (b[0] - a[0]) * ((y - a[1]) / (b[1] - a[1])).clamp(0.0, 1.0),
                    false => a[0],
                };
                add(at(from));
                add(if b[1] > a[1] { at(to) } else { b[0] });
            }
        }
        out
    }
}
impl Shape {
    /// How far lines between two heights stay away from the side.
    fn edge_at(&self, from: f32, to: f32, is_left: bool) -> f32 {
        let Some(f) = &self.form else {
            return self.edge;
        };
        match (f.reach(from, to), is_left) {
            // It never counts for more than the box.
            (Some([_, r]), true) => r.min(self.edge),
            (Some([l, _]), false) => l.max(self.edge),
            (None, true) => f32::MIN,
            (None, false) => f32::MAX,
        }
    }
}
/// The floats in one place where lines go around them. Measured across lines
/// from its top, and along them from the left.
#[derive(Clone, Debug, Default)]
pub(crate) struct Floats {
    left: Vec<Shape>,
    right: Vec<Shape>,
    /// No float goes higher than the one before.
    last_top: f32,
    /// One of the tallest of them ends here.
    lowest: f32,
}
impl Floats {
    pub fn is_empty(&self) -> bool {
        self.left.is_empty() && self.right.is_empty()
    }
    /// Whether any reaches further down than this.
    pub fn reaches(&self, y: f32) -> bool {
        !self.is_empty() && self.lowest > y
    }
    pub fn bottom(&self) -> Option<f32> {
        (!self.is_empty()).then_some(self.lowest)
    }
    /// Takes all of them away, as columns do with those in them. Gives where the
    /// lowest one ends after moving each margin box into its column.
    pub fn take(&mut self, end: impl Fn(Id, f32, f32) -> f32) -> Option<f32> {
        let all = std::mem::take(self);
        let ends = all.left.iter().chain(&all.right);
        ends.map(|s| end(s.id, s.top, s.bottom)).reduce(f32::max)
    }
    /// What is free between the floats from `y` on for `height`, as where it
    /// begins and where it ends.
    pub fn free(&self, y: f32, height: f32, left: f32, right: f32) -> (f32, f32) {
        self.room(y, height, [left, right], true)
    }
    fn room(&self, y: f32, height: f32, [left, right]: [f32; 2], formed: bool) -> (f32, f32) {
        if !self.reaches(y) {
            return (left, right);
        }
        let until = y + height.max(0.01);
        let hits = |s: &&Shape| s.bottom > y && s.top < until && !s.is_thin;
        let edge = |s: &Shape, is_left| match formed {
            true => s.edge_at(y, until, is_left),
            false => s.edge,
        };
        let l = self.left.iter().filter(hits).map(|s| edge(s, true));
        let r = self.right.iter().filter(hits).map(|s| edge(s, false));
        (l.fold(left, f32::max), r.fold(right, f32::min))
    }
    /// The next place further down where there is more room for a line.
    pub fn next(&self, y: f32) -> Option<f32> {
        self.after(y, true)
    }
    fn after(&self, y: f32, formed: bool) -> Option<f32> {
        /// So far down a line is tried again beside a slope, and not more often
        /// than so many times beside one, however high it is.
        const STEP: f32 = 1.0;
        const TIMES: f32 = 200.0;
        let all = self.left.iter().chain(&self.right);
        let all = all.filter(|s| s.bottom > y && !s.is_thin);
        let next = |s: &Shape| {
            if !formed || s.form.is_none() {
                return s.bottom;
            }
            let step = STEP.max((s.bottom - s.top) / TIMES);
            let next = s.bottom.min(y.max(s.top - step) + step);
            // Far down a page a step may be too small to be counted.
            if next > y {
                next
            } else {
                s.bottom
            }
        };
        all.map(next).reduce(f32::min)
    }
    /// The first place below the floats of these sides.
    pub fn below(&self, c: Clear) -> Option<f32> {
        let left = self.left.iter().filter(|_| c.left);
        let right = self.right.iter().filter(|_| c.right);
        left.chain(right).map(|s| s.bottom).reduce(f32::max)
    }
    /// Finds a place no higher than `y` for a box of this size, and gives its
    /// left upper corner.
    pub fn put(
        &mut self,
        id: Id,
        side: Float,
        mut y: f32,
        [width, height]: [f32; 2],
        [left, right]: [f32; 2],
        form: Option<Form>,
    ) -> (f32, f32) {
        if !self.is_empty() {
            y = y.max(self.last_top);
        }
        loop {
            // Those at the side go around each other as boxes.
            let (l, r) = self.room(y, height, [left, right], false);
            let fits = r - l >= width - 0.01 || (l <= left && r >= right);
            match self.after(y, false).filter(|_| !fits) {
                Some(next) => y = next,
                None => {
                    let x = if side == Float::Right { r - width } else { l };
                    self.last_top = y;
                    if height >= 0.0 {
                        self.lowest = self.lowest.max(y + height);
                        let (to, edge) = match side {
                            Float::Right => (&mut self.right, x),
                            _ => (&mut self.left, x + width),
                        };
                        to.push(Shape {
                            id,
                            top: y,
                            bottom: y + height,
                            edge,
                            is_thin: width <= 0.0,
                            form: form.map(|mut f| {
                                for c in &mut f.corners {
                                    *c = [c[0] + x, c[1] + y];
                                }
                                Box::new(f)
                            }),
                        });
                    }
                    return (x, y);
                }
            }
        }
    }
}
