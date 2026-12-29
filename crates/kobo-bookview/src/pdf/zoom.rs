//! A temporary crop of one reading part. The part and the saved place
//! stay the same even when several gestures arrive before a render finishes.
use super::Part;

// Fractions of the original extent, in ten-thousandths. Every other
// step doubles the magnification, up to 8x.
const SPANS: [u32; 7] = [10000, 7071, 5000, 3536, 2500, 1768, 1250];

pub(super) struct Zoom {
    base: Part,
    visible: [u16; 4],
    level: usize,
}

impl Zoom {
    pub fn new(base: Part) -> Self {
        Self {
            base,
            visible: base.edges,
            level: 0,
        }
    }

    pub fn active(&self) -> bool {
        self.level != 0
    }

    pub fn current(&self) -> Part {
        Part {
            edges: self.visible,
            ..self.base
        }
    }

    pub fn base(&self) -> Part {
        self.base
    }

    pub fn pan(&mut self, (dx, dy): (i32, i32), (width, height): (u32, u32)) -> Option<Part> {
        if !self.active() {
            return None;
        }
        let axis = |i: usize, delta: i32, size: u32| {
            let span = self.visible[i + 2] - self.visible[i];
            let offset = i32::from(span) * delta / i32::try_from(size).ok()?;
            let start = (i32::from(self.visible[i]) - offset).clamp(
                i32::from(self.base.edges[i]),
                i32::from(self.base.edges[i + 2] - span),
            );
            let start = u16::try_from(start).ok()?;
            Some((start, start + span))
        };
        let (l, r) = axis(0, dx, width)?;
        let (t, b) = axis(1, dy, height)?;
        let edges = [l, t, r, b];
        if edges == self.visible {
            return None;
        }
        self.visible = edges;
        Some(self.current())
    }

    pub fn step(
        &mut self,
        (x, y): (u32, u32),
        (width, height): (u32, u32),
        zoom_in: bool,
    ) -> Option<Part> {
        if x >= width || y >= height {
            return None;
        }
        let level = if zoom_in {
            (self.level + 1).min(SPANS.len() - 1)
        } else {
            self.level.saturating_sub(1)
        };
        if level == self.level {
            return None;
        }
        // Size comes from the original part, focus from the pixels still on
        // screen. Rounding a succession of small crops would drift on return.
        let axis = |i: usize, point: u32, size: u32| {
            let start = self.base.edges[i];
            let end = self.base.edges[i + 2];
            let span = u16::try_from((u32::from(end - start) * SPANS[level] + 5000) / 10000)
                .ok()?
                .max(1);
            let old = self.visible[i];
            let old_span = self.visible[i + 2] - old;
            // Keep the point at the same fraction of the new span. Clamp
            // only when zooming out would expose paper beyond this part.
            let shift = u32::from(old_span.abs_diff(span)) * point;
            let shift = u16::try_from((shift + size / 2) / size).ok()?;
            let origin = if old_span >= span {
                old + shift
            } else {
                old.saturating_sub(shift)
            };
            let origin = origin.clamp(start, end - span);
            Some((origin, origin + span))
        };
        let (left, right) = axis(0, x, width)?;
        let (top, bottom) = axis(1, y, height)?;
        self.level = level;
        self.visible = [left, top, right, bottom];
        Some(self.current())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_focus_at_the_limit_stays_inside_the_selected_column() {
        let base = Part {
            edges: [5231, 3000, 9100, 6141],
            index: 3,
            count: 6,
        };
        let mut zoom = Zoom::new(base);
        for _ in 0..6 {
            let part = zoom.step((999, 0), (1000, 1024), true).unwrap();
            assert_eq!((part.index, part.count), (3, 6));
            assert_eq!(part.edges[1], 3000);
            assert!(part.edges[2] <= 9100);
        }
        assert!(zoom.step((0, 512), (1000, 1024), true).is_none());
        let mut last = None;
        for _ in 0..6 {
            last = zoom.step((0, 1023), (1000, 1024), false);
        }
        assert_eq!(last, Some(base));
        assert!(!zoom.active());
    }
}
