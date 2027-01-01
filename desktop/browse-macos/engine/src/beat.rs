//! The page moves in step with the display.
//!
//! A clock of its own that is as fast as the display drifts against it. Then
//! now and again two frames come to one picture of the display and none to the
//! next, and what should glide trembles. The window says when the display shows
//! something new, and the frames of the page begin just then. So each has the
//! same time to be there for the next one.

use crate::wire::Msg;
use nix::time::{clock_gettime, ClockId};
use std::time::{Duration, Instant};

/// Of a window that says nothing of its display.
const USUAL: Duration = Duration::from_micros(16_667);
/// What displays there are.
const KNOWN: std::ops::RangeInclusive<Duration> =
    Duration::from_millis(2)..=Duration::from_millis(50);
/// The clock that both processes and the display have.
#[cfg(target_os = "macos")]
const CLOCK: ClockId = ClockId::from_raw(libc::CLOCK_UPTIME_RAW);
#[cfg(not(target_os = "macos"))]
const CLOCK: ClockId = ClockId::CLOCK_MONOTONIC;

pub struct Beat {
    /// Between two frames of the page.
    pub every: Duration,
    /// When the display has shown something new.
    from: Option<Instant>,
    last: Option<Instant>,
}
impl Default for Beat {
    fn default() -> Self {
        Beat {
            every: USUAL,
            from: None,
            last: None,
        }
    }
}
impl Beat {
    /// The window says how long the display shows a picture, and when one of
    /// them came, in billionths of a second.
    pub fn hears(&mut self, m: &Msg) {
        let refresh = Duration::from_nanos(m.get(0));
        let now = clock_gettime(CLOCK).map(Duration::from);
        let ago = now
            .ok()
            .and_then(|n| n.checked_sub(Duration::from_nanos(m.get(1))));
        if let Some(from) = ago.and_then(|a| Instant::now().checked_sub(a)) {
            self.is(refresh, from);
        }
    }
    fn is(&mut self, refresh: Duration, from: Instant) {
        if KNOWN.contains(&refresh) {
            (self.every, self.from) = (refresh * times(refresh), Some(from));
        }
    }
    /// The time that a frame is taken to have begun, if that is not when it has.
    pub fn puts_right(&mut self, began: Instant) -> Option<Instant> {
        if self.last == Some(began) {
            return None;
        }
        let right = self.from.and_then(|from| nearest(from, self.every, began));
        self.last = right.or(Some(began));
        right.filter(|r| *r != began)
    }
}
/// How many pictures of the display a frame lasts. About sixty a second are
/// enough for the eye, and twice as many would take twice as much of the
/// battery.
fn times(refresh: Duration) -> u32 {
    let a_second = 1.0 / refresh.as_secs_f64();
    ((a_second / 60.0).round() as u32).max(1)
}
fn nearest(from: Instant, every: Duration, to: Instant) -> Option<Instant> {
    let since = to.checked_duration_since(from)?.as_nanos();
    let every = every.as_nanos();
    let count = (since + every / 2) / every;
    from.checked_add(Duration::from_nanos(u64::try_from(count * every).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_lasts_for_whole_pictures_of_the_display() {
        for (hertz, frames) in [(60, 60), (50, 50), (30, 30), (75, 75), (120, 60), (144, 72)] {
            let mut b = Beat::default();
            b.is(Duration::from_secs(1) / hertz, Instant::now());
            let a_second = (1.0 / b.every.as_secs_f64()).round();
            assert_eq!(a_second, f64::from(frames), "{hertz}");
        }
        // No display is like that.
        for refresh in [
            Duration::ZERO,
            Duration::from_micros(1),
            Duration::from_secs(3),
        ] {
            let mut b = Beat::default();
            b.is(refresh, Instant::now());
            assert_eq!((b.every, b.from), (USUAL, None));
        }
    }
    #[test]
    fn frames_begin_when_the_display_shows_something_new() {
        let (from, ms) = (Instant::now(), Duration::from_millis);
        let mut b = Beat::default();
        // Nothing is known of the display.
        assert_eq!(b.puts_right(from + ms(5)), None);
        b.is(ms(20), from);
        assert_eq!(b.puts_right(from + ms(103)), Some(from + ms(100)));
        // Nothing has changed since, and then a frame is right by itself.
        assert_eq!(b.puts_right(from + ms(100)), None);
        assert_eq!(b.puts_right(from + ms(120)), None);
        // One that began too early is the next one's.
        assert_eq!(b.puts_right(from + ms(138)), Some(from + ms(140)));
    }
    #[test]
    fn the_window_and_the_page_have_the_same_clock() {
        let now = Duration::from(clock_gettime(CLOCK).unwrap());
        let mut b = Beat::default();
        let ago = now - Duration::from_secs(2);
        let m = Msg::new(b';', 1).num(8_333_333).num(ago.as_nanos());
        b.hears(&m);
        let from = b.from.unwrap().elapsed().as_secs_f64();
        assert!((1.99..2.5).contains(&from), "{from}");
        assert_eq!(b.every, Duration::from_nanos(16_666_666));
    }
}
