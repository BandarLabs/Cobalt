//! Boxes at the side that others go around.

use crate::style::{Clear, Float};

#[derive(Clone, Copy, Debug)]
struct Shape {
    top: f32,
    bottom: f32,
    /// How far it reaches in from the side.
    edge: f32,
}
/// The floats in one place where lines go around them. Measured across lines
/// from its top, and along them from the left.
#[derive(Debug, Default)]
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
    /// What is free between the floats from `y` on for `height`, as where it
    /// begins and where it ends.
    pub fn free(&self, y: f32, height: f32, left: f32, right: f32) -> (f32, f32) {
        if !self.reaches(y) {
            return (left, right);
        }
        let until = y + height.max(0.01);
        let hits = |s: &&Shape| s.bottom > y && s.top < until;
        let l = self.left.iter().filter(hits).map(|s| s.edge);
        let r = self.right.iter().filter(hits).map(|s| s.edge);
        (l.fold(left, f32::max), r.fold(right, f32::min))
    }
    /// The next place further down where there is more room.
    pub fn next(&self, y: f32) -> Option<f32> {
        let all = self.left.iter().chain(&self.right);
        all.map(|s| s.bottom).filter(|&b| b > y).reduce(f32::min)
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
        side: Float,
        mut y: f32,
        [width, height]: [f32; 2],
        left: f32,
        right: f32,
    ) -> (f32, f32) {
        if !self.is_empty() {
            y = y.max(self.last_top);
        }
        loop {
            let (l, r) = self.free(y, height, left, right);
            let fits = r - l >= width - 0.01 || (l <= left && r >= right);
            match self.next(y).filter(|_| !fits) {
                Some(next) => y = next,
                None => {
                    let x = if side == Float::Right { r - width } else { l };
                    self.last_top = y;
                    if height > 0.0 {
                        self.lowest = self.lowest.max(y + height);
                        let (to, edge) = match side {
                            Float::Right => (&mut self.right, x),
                            _ => (&mut self.left, x + width),
                        };
                        to.push(Shape {
                            top: y,
                            bottom: y + height,
                            edge,
                        });
                    }
                    return (x, y);
                }
            }
        }
    }
}
