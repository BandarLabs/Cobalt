//! How a page moves that somebody scrolls: a little with each picture of the
//! display, so that the eye can follow.

use std::time::Instant;

/// How much of the way is left after a second. With this a turn of the wheel is
/// almost over after a tenth of one.
const WHEEL: f64 = 22.0;
/// How fast a page that was pushed comes to rest, as elsewhere on the desktop.
const PUSH: f64 = 4.0;
/// Nobody sees less than this, in pixels and in those in a second.
const NEAR: f64 = 0.5;
const SLOW: f64 = 30.0;

#[derive(Clone, Copy, Debug)]
enum Way {
    /// To a place.
    To(f64),
    /// With that speed, in pixels in a second.
    On(f64),
}
#[derive(Debug, Default)]
pub struct Glide(Option<(Way, Instant)>);
impl Glide {
    pub fn is_on(&self) -> bool {
        self.0.is_some()
    }
    pub fn ends(&mut self) {
        self.0 = None;
    }
    /// The wheel was turned while the page is at `from`. Turns add up.
    pub fn turns(&mut self, from: f64, by: f64, end: f64, now: Instant) {
        let (to, since) = match self.0 {
            // One that goes the other way begins where the page is.
            Some((Way::To(to), since)) if (to - from) * by >= 0.0 => (to, since),
            _ => (from, now),
        };
        self.0 = Some((Way::To((to + by).clamp(0.0, end)), since));
    }
    /// Fingers that moved it have left it.
    pub fn is_pushed(&mut self, speed: f64, now: Instant) {
        self.0 = (speed.abs() > SLOW).then_some((Way::On(speed), now));
    }
    /// Where it is now, if it was at `from`.
    pub fn at(&mut self, from: f64, end: f64, now: Instant) -> Option<f64> {
        let (way, since) = self.0?;
        let t = now.saturating_duration_since(since).as_secs_f64().min(0.1);
        // The page may have become shorter meanwhile.
        let way = match way {
            Way::To(to) => Way::To(to.clamp(0.0, end)),
            way => way,
        };
        let (to, next) = match way {
            Way::To(to) if (to - from).abs() <= NEAR => (to, None),
            Way::To(to) => (to + (from - to) * (-WHEEL * t).exp(), Some(way)),
            Way::On(speed) => {
                let left = speed * (-PUSH * t).exp();
                let to = from + (speed - left) / PUSH;
                let goes_on = left.abs() > SLOW && (0.0..=end).contains(&to);
                (to, goes_on.then_some(Way::On(left)))
            }
        };
        self.0 = next.map(|n| (n, now));
        Some(to.clamp(0.0, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Where it is with each picture of a display until it rests.
    fn goes(g: &mut Glide, mut at: f64, hertz: u32) -> Vec<f64> {
        let (from, mut all) = (Instant::now(), Vec::new());
        for n in 1..2000 {
            let Some(to) = g.at(at, 5000.0, from + Duration::from_secs(1) / hertz * n) else {
                break;
            };
            at = to;
            all.push(at);
        }
        all
    }

    #[test]
    fn a_turn_of_the_wheel_arrives_soon_and_never_goes_too_far() {
        for hertz in [60, 144] {
            let mut g = Glide::default();
            g.turns(100.0, 60.0, 5000.0, Instant::now());
            g.turns(100.0, 60.0, 5000.0, Instant::now());
            let way = goes(&mut g, 100.0, hertz);
            assert_eq!(way.last(), Some(&220.0));
            assert!(way.windows(2).all(|w| w[1] >= w[0]));
            assert!(way.len() < hertz as usize / 3, "{}", way.len());
            let soon = way[hertz as usize / 10];
            assert!(soon > 200.0, "{soon}");
            assert!(!g.is_on());
        }
    }
    #[test]
    fn the_wheel_turned_back_does_not_first_go_on() {
        let (mut g, now) = (Glide::default(), Instant::now());
        g.turns(100.0, 600.0, 5000.0, now);
        let at = g
            .at(100.0, 5000.0, now + Duration::from_millis(16))
            .unwrap();
        g.turns(at, -60.0, 5000.0, now);
        let way = goes(&mut g, at, 60);
        assert!(way.iter().all(|y| *y <= at) && way.last() == Some(&(at - 60.0)));
    }
    #[test]
    fn a_push_comes_to_rest_at_the_same_place_on_every_display() {
        let ends: Vec<f64> = [60, 144]
            .iter()
            .map(|hertz| {
                let mut g = Glide::default();
                g.is_pushed(2000.0, Instant::now());
                *goes(&mut g, 100.0, *hertz).last().unwrap()
            })
            .collect();
        assert!(
            (ends[0] - ends[1]).abs() < 5.0 && ends[0] > 580.0,
            "{ends:?}"
        );
        let mut g = Glide::default();
        g.is_pushed(-9000.0, Instant::now());
        assert_eq!(goes(&mut g, 100.0, 60).last(), Some(&0.0));
        g.is_pushed(5.0, Instant::now());
        assert!(!g.is_on());
    }
    #[test]
    fn nothing_goes_beyond_the_end() {
        let mut g = Glide::default();
        g.turns(4990.0, 600.0, 5000.0, Instant::now());
        assert_eq!(goes(&mut g, 4990.0, 60).last(), Some(&5000.0));
        // Not even if the page ends sooner than when the wheel was turned.
        g.turns(4990.0, 600.0, 9000.0, Instant::now());
        assert_eq!(goes(&mut g, 4990.0, 60).last(), Some(&5000.0));
        assert!(!g.is_on());
    }
}
