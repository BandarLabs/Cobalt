//! A grey sheet and one way of putting ink on it: filling an outline.
//!
//! Lines, arcs, dots and letters are all outlines by the time they arrive, so
//! this is the only drawing there is. Work is done along the rows an outline
//! covers and no others, which is what keeps a page of thin lines quick on a
//! slow reader.

/// How many levels each row of dots is measured at. Along the row the
/// coverage is exact, so four are enough for an even edge.
const LEVELS: u8 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Paint {
    /// Covers what is there with this grey.
    Ink(u8),
    /// Darkens what is there as a wash of the first grey would, but not past
    /// the second.
    Shade(u8, u8),
}

#[derive(Clone, Debug)]
pub struct Canvas {
    width: usize,
    height: usize,
    grey: Vec<u8>,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            grey: vec![255; width * height],
        }
    }

    pub const fn width(&self) -> usize {
        self.width
    }

    pub const fn height(&self) -> usize {
        self.height
    }

    pub fn finish(self) -> Vec<u8> {
        self.grey
    }

    /// Fills the space inside `rings`. A ring inside another is a hole.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )]
    pub fn fill(&mut self, rings: &[Vec<(f32, f32)>], paint: Paint) {
        let corners = || rings.iter().flatten();
        let top = corners().map(|at| at.1).fold(f32::MAX, f32::min);
        let foot = corners().map(|at| at.1).fold(f32::MIN, f32::max);
        if !(top.is_finite() && foot.is_finite() && top < foot) {
            return;
        }
        let first = top.floor().max(0.0) as usize;
        let last = (foot.ceil().max(0.0) as usize).min(self.height);
        let mut cover = vec![0.0_f32; self.width];
        let mut crossings = Vec::new();
        for row in first..last {
            let (mut left, mut right) = (self.width, 0);
            for level in 0..LEVELS {
                let y = row as f32 + (f32::from(level) + 0.5) / f32::from(LEVELS);
                crossings.clear();
                for ring in rings {
                    let mut before = ring.last().copied().unwrap_or_default();
                    for &at in ring {
                        if (before.1 > y) != (at.1 > y) {
                            let share = (y - before.1) / (at.1 - before.1);
                            crossings.push(before.0 + (at.0 - before.0) * share);
                        }
                        before = at;
                    }
                }
                crossings.sort_unstable_by(f32::total_cmp);
                for pair in crossings.chunks_exact(2) {
                    let from = pair[0].clamp(0.0, self.width as f32);
                    let to = pair[1].clamp(0.0, self.width as f32);
                    if from >= to {
                        continue;
                    }
                    let (start, end) = (from as usize, (to.ceil() as usize).min(self.width));
                    left = left.min(start);
                    right = right.max(end);
                    for (dot, cover) in cover[start..end].iter_mut().enumerate() {
                        let edge = (start + dot) as f32;
                        *cover += to.min(edge + 1.0) - from.max(edge);
                    }
                }
            }
            if left < right {
                let line = row * self.width;
                let grey = &mut self.grey[line + left..line + right];
                for (grey, cover) in grey.iter_mut().zip(&mut cover[left..right]) {
                    let share = (*cover / f32::from(LEVELS)).clamp(0.0, 1.0);
                    *cover = 0.0;
                    let was = f32::from(*grey);
                    let now = match paint {
                        Paint::Ink(ink) => f32::from(ink),
                        Paint::Shade(wash, darkest) => {
                            (was * f32::from(wash) / 255.0).max(f32::from(darkest).min(was))
                        }
                    };
                    *grey = (was + (now - was) * share).round() as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(from: f32, to: f32) -> Vec<(f32, f32)> {
        vec![(from, from), (to, from), (to, to), (from, to)]
    }

    #[test]
    fn a_square_covers_its_own_dots_and_half_covers_the_ones_it_cuts() {
        let mut canvas = Canvas::new(6, 6);
        canvas.fill(&[square(1.0, 3.5)], Paint::Ink(0));
        let grey = canvas.finish();
        assert_eq!(grey[6 + 1], 0);
        assert_eq!(grey[2 * 6 + 2], 0);
        assert_eq!(grey[2 * 6 + 3], 128);
        assert_eq!(grey[2 * 6 + 4], 255);
        assert_eq!(grey[0], 255);
    }

    #[test]
    fn a_ring_inside_another_is_a_hole() {
        let mut canvas = Canvas::new(8, 8);
        canvas.fill(&[square(0.0, 8.0), square(2.0, 6.0)], Paint::Ink(0));
        let grey = canvas.finish();
        assert_eq!(grey[8 + 1], 0);
        assert_eq!(grey[4 * 8 + 4], 255);
    }

    #[test]
    fn washes_darken_each_other_down_to_a_floor() {
        let mut canvas = Canvas::new(2, 2);
        for expected in [218, 190, 190] {
            canvas.fill(&[square(0.0, 2.0)], Paint::Shade(218, 190));
            assert_eq!(canvas.grey[0], expected);
        }
    }

    #[test]
    fn a_shape_off_the_sheet_leaves_it_alone() {
        let mut canvas = Canvas::new(4, 4);
        canvas.fill(&[square(-9.0, -2.0)], Paint::Ink(0));
        canvas.fill(&[square(9.0, 12.0)], Paint::Ink(0));
        canvas.fill(&[Vec::new()], Paint::Ink(0));
        assert!(canvas.finish().iter().all(|&grey| grey == 255));
    }
}
