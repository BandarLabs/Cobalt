//! Whole pixels, and how lengths of the page become them.

use crate::scene::Rect;

/// Farther out than any page goes. Sums of a few of these still fit.
const FAR: f32 = 1.0e7;

/// Pixels from the left and top edge up to but without the right and bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Area {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Area {
            left,
            top,
            right,
            bottom,
        }
    }
    pub fn width(&self) -> usize {
        (self.right - self.left).max(0) as usize
    }
    pub fn height(&self) -> usize {
        (self.bottom - self.top).max(0) as usize
    }
    /// How many pixels these are.
    pub fn pixels(&self) -> usize {
        self.width().saturating_mul(self.height())
    }
    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }
    #[must_use]
    pub fn and(&self, other: &Area) -> Area {
        Area {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }
    #[must_use]
    /// The smallest one with both in it.
    pub fn with(&self, other: &Area) -> Area {
        Area {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
    pub fn grown(&self, by: i32) -> Area {
        Area::new(
            self.left - by,
            self.top - by,
            self.right + by,
            self.bottom + by,
        )
    }
    #[must_use]
    pub fn moved(&self, x: i32, y: i32) -> Area {
        Area::new(self.left + x, self.top + y, self.right + x, self.bottom + y)
    }
}

/// From lengths of the page to pixels: a size of its own for each direction
/// and a way to go. Layers that are turned get pixels of their own first, so
/// nothing else has to know about turning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub scale: [f32; 2],
    pub moved: [f32; 2],
}
/// The whole part of a number that is not too large for a page.
pub fn whole(v: f32) -> i32 {
    v.clamp(-FAR, FAR) as i32
}
impl Space {
    pub fn x(&self, v: f32) -> f32 {
        v * self.scale[0] + self.moved[0]
    }
    pub fn y(&self, v: f32) -> f32 {
        v * self.scale[1] + self.moved[1]
    }
    pub fn point(&self, p: [f32; 2]) -> [f32; 2] {
        [self.x(p[0]), self.y(p[1])]
    }
    /// The size of lengths that have no direction.
    pub fn even(&self) -> f32 {
        (self.scale[0] * self.scale[1]).sqrt()
    }
    /// The pixels a rectangle takes. Edges go to the nearest pixel, so that
    /// boxes which touch on the page touch here too, and what is there at all
    /// takes at least one.
    pub fn snap(&self, r: &Rect) -> Area {
        let side = |from: f32, length: f32, scale: f32, moved: f32| {
            let a = whole((from * scale + moved).round());
            // A vanishing share of flexible space can leave a positive
            // remainder even though both edges are at the same position.
            let end = from + length;
            let b = whole((end * scale + moved).round());
            (a, if end > from { b.max(a + 1) } else { a })
        };
        let (left, right) = side(r.at[0], r.size[0], self.scale[0], self.moved[0]);
        let (top, bottom) = side(r.at[1], r.size[1], self.scale[1], self.moved[1]);
        Area::new(left, top, right, bottom)
    }
    /// All pixels that a rectangle touches.
    pub fn around(&self, r: &Rect) -> Area {
        let [x, y] = self.point(r.at);
        let right = self.x(r.at[0] + r.size[0]);
        let bottom = self.y(r.at[1] + r.size[1]);
        Area::new(
            whole(x.floor()) - 1,
            whole(y.floor()) - 1,
            whole(right.ceil()) + 1,
            whole(bottom.ceil()) + 1,
        )
    }
    /// This space with a matrix applied first, unless that turns, slants or
    /// mirrors.
    pub fn with(&self, m: &[f32; 6]) -> Option<Space> {
        let still = m[1].abs() < 1e-5 && m[2].abs() < 1e-5 && m[0] > 0.0 && m[3] > 0.0;
        still.then(|| Space {
            scale: [self.scale[0] * m[0], self.scale[1] * m[3]],
            moved: [
                self.scale[0] * m[4] + self.moved[0],
                self.scale[1] * m[5] + self.moved[1],
            ],
        })
    }
}

#[test]
fn a_collapsed_edge_is_empty_but_a_hairline_still_paints() {
    let space = Space {
        scale: [1.0; 2],
        moved: [0.0; 2],
    };
    let snap = |size| {
        space.snap(&Rect {
            at: [108.0, 50.0],
            size,
        })
    };
    assert!(snap([3e-6, 100.0]).is_empty());
    assert!(snap([100.0, 1e-6]).is_empty());
    assert_eq!(snap([0.1, 0.25]), Area::new(108, 50, 109, 51));
}
