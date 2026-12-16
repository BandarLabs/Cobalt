//! Hold classification shared by device input and simulator replay.
use crate::TouchEvent;

/// Existing runtime hold thresholds. Physical calibration is separate from
/// exercising the same policy in a simulator.
pub const HOLD_MILLIS: u64 = 500;
pub const HOLD_SLIP_PIXELS: u32 = 40;

#[derive(Clone, Debug, Default)]
pub struct HoldTracker {
    landed: Option<(u64, u32, u32)>,
}
impl HoldTracker {
    /// Returns true only on a release after an uninterrupted, stationary hold.
    /// Time is supplied by the caller's monotonic clock. A regressing clock
    /// cannot manufacture a hold; cancel and excessive movement clear it.
    pub fn observe(&mut self, event: TouchEvent, monotonic_millis: u64) -> bool {
        match event {
            TouchEvent::Down { x, y } => self.landed = Some((monotonic_millis, x, y)),
            TouchEvent::Move { x, y } => {
                if self.landed.is_some_and(|(_, from_x, from_y)| {
                    x.abs_diff(from_x) > HOLD_SLIP_PIXELS || y.abs_diff(from_y) > HOLD_SLIP_PIXELS
                }) {
                    self.landed = None;
                }
            }
            // Two fingers are never a hold.
            TouchEvent::Cancel | TouchEvent::Pinch { .. } => self.landed = None,
            TouchEvent::Up { .. } => {
                return self.landed.take().is_some_and(|(at, _, _)| {
                    monotonic_millis
                        .checked_sub(at)
                        .is_some_and(|elapsed| elapsed >= HOLD_MILLIS)
                })
            }
        }
        false
    }
}
/// Which way a finger travelled before it lifted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Swipe {
    Left,
    Right,
    Up,
    Down,
}

/// Where the finger now on the panel landed, so its release can tell a tap
/// from a stroke.
#[derive(Clone, Copy, Debug, Default)]
pub struct StrokeTracker {
    landed: Option<(u32, u32)>,
}
impl StrokeTracker {
    /// Where the stroke began, given on its release and at no other time.
    pub fn observe(&mut self, event: TouchEvent) -> Option<(u32, u32)> {
        match event {
            TouchEvent::Down { x, y } => {
                self.landed = Some((x, y));
                None
            }
            TouchEvent::Up { .. } => self.landed.take(),
            // Nor are they a stroke, so a pinch never lifts as a page turn.
            TouchEvent::Cancel | TouchEvent::Pinch { .. } => {
                self.landed = None;
                None
            }
            TouchEvent::Move { .. } => None,
        }
    }
}

/// A finger that travelled `min` pixels or more from where it landed is a
/// swipe along the axis it travelled furthest, never a tap where it lifted.
#[must_use]
pub fn swipe(from: (i32, i32), to: (i32, i32), min: i32) -> Option<Swipe> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if dx.abs().max(dy.abs()) < min {
        return None;
    }
    Some(match (dx.abs() >= dy.abs(), dx < 0, dy < 0) {
        (true, true, _) => Swipe::Left,
        (true, false, _) => Swipe::Right,
        (false, _, true) => Swipe::Up,
        (false, _, false) => Swipe::Down,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_short_slip_is_a_tap_and_a_long_stroke_is_a_swipe_along_its_axis() {
        assert_eq!(swipe((500, 500), (530, 490), 90), None);
        assert_eq!(swipe((500, 500), (300, 540), 90), Some(Swipe::Left));
        assert_eq!(swipe((300, 500), (500, 460), 90), Some(Swipe::Right));
        assert_eq!(swipe((500, 200), (520, 600), 90), Some(Swipe::Down));
        assert_eq!(swipe((500, 600), (480, 200), 90), Some(Swipe::Up));
        let mut strokes = StrokeTracker::default();
        assert_eq!(strokes.observe(TouchEvent::Down { x: 1, y: 2 }), None);
        assert_eq!(strokes.observe(TouchEvent::Move { x: 9, y: 2 }), None);
        assert_eq!(strokes.observe(TouchEvent::Up { x: 9, y: 2 }), Some((1, 2)));
        assert_eq!(strokes.observe(TouchEvent::Up { x: 9, y: 2 }), None);
    }
    #[test]
    fn holds_require_time_and_stationary_uninterrupted_contact() {
        let mut tracker = HoldTracker::default();
        let down = TouchEvent::Down { x: 100, y: 100 };
        let up = TouchEvent::Up { x: 100, y: 100 };
        assert!(!tracker.observe(up, 500));
        tracker.observe(down, 0);
        assert!(!tracker.observe(up, 499));
        tracker.observe(down, 1000);
        assert!(tracker.observe(up, 1500));
        assert!(!tracker.observe(up, 2000));
        tracker.observe(down, 2000);
        tracker.observe(TouchEvent::Move { x: 141, y: 100 }, 2100);
        tracker.observe(TouchEvent::Move { x: 100, y: 100 }, 2300);
        assert!(!tracker.observe(up, 2600));
        tracker.observe(down, 3000);
        tracker.observe(TouchEvent::Cancel, 3100);
        assert!(!tracker.observe(up, 4000));
        tracker.observe(down, 5000);
        assert!(!tracker.observe(up, 4000));
    }
}
