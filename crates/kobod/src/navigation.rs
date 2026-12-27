//! Navigation policy shared by the device host and the multi-app simulator.
use std::time::Duration;

pub const BACK_GRACE_MILLIS: u64 = 2_000;
pub const MAX_HOSTED: usize = 4;

/// Prefer the oldest idle background app, then the oldest busy one. Keep the
/// launcher resident so eviction cannot remove the owner's way back.
#[must_use]
pub fn eviction<T: Copy + Ord>(
    seen: &[(u64, T, bool)],
    front: u64,
    home: Option<u64>,
) -> Option<usize> {
    seen.iter()
        .enumerate()
        .filter(|(_, (id, _, _))| *id != front && Some(*id) != home)
        .min_by_key(|(_, (_, used, busy))| (*busy, *used))
        .map(|(index, _)| index)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackRoute {
    Deliver,
    Offer,
    Leave,
}

/// Overlays receive Back even over a root screen, so their close control can
/// reach the application. Every offer retains the same bounded response window.
#[must_use]
pub const fn route(is_back: bool, owns_back: bool, has_overlay: bool) -> BackRoute {
    if !is_back {
        BackRoute::Deliver
    } else if owns_back || has_overlay {
        BackRoute::Offer
    } else {
        BackRoute::Leave
    }
}

/// One pending offer, measured in monotonic milliseconds. Repeated presses do
/// not extend the first deadline. Only that application's screen answers it.
#[derive(Clone, Debug, Default)]
pub struct BackOffer(Option<(u64, u64)>);

impl BackOffer {
    pub fn offer(&mut self, app: u64, now: u64) {
        if self.0.is_none_or(|(waiting, _)| waiting != app) {
            self.0 = Some((app, now));
        }
    }
    pub fn answer(&mut self, app: u64) {
        if self.0.is_some_and(|(waiting, _)| waiting == app) {
            self.clear();
        }
    }
    pub fn clear(&mut self) {
        self.0 = None;
    }
    /// Whether a Back from `app`'s overlay only says again what the last one
    /// said.
    ///
    /// The overlay stays on the panel until the application draws without it,
    /// and an application in the middle of something takes a moment to. A
    /// second tap beside a menu in that moment is aimed at the same menu.
    /// Delivered, it reached an application whose menu was already shut,
    /// which took it as Back from the page and closed the paper being read.
    #[must_use]
    pub fn repeats(&self, app: u64, has_overlay: bool) -> bool {
        has_overlay && self.0.is_some_and(|(waiting, _)| waiting == app)
    }
    #[must_use]
    pub fn remaining(&self, now: u64) -> Option<Duration> {
        self.0.map(|(_, start)| {
            Duration::from_millis(BACK_GRACE_MILLIS.saturating_sub(now.saturating_sub(start)))
        })
    }
    pub fn take_expired(&mut self, front: u64, now: u64) -> bool {
        let Some((app, start)) = self.0 else {
            return false;
        };
        if app != front {
            self.clear();
            return false;
        }
        if now.saturating_sub(start) < BACK_GRACE_MILLIS {
            return false;
        }
        self.clear();
        true
    }
}

/// How often a home screen that died is started again.
///
/// Every way back in a session leads to the home screen, so a session without
/// one is over. It is a program like any other, though, and the kernel may
/// pick it when the reader runs out of memory because of something else. That
/// is worth a second start. One that dies as often as it is started is not:
/// the session would never end and the owner would never get the reader back.
#[derive(Clone, Debug, Default)]
pub struct HomeRestarts(Vec<u64>);

impl HomeRestarts {
    pub const MOST: usize = 3;
    pub const WITHIN_MILLIS: u64 = 5 * 60 * 1_000;

    /// Whether it may be started once more at `now`, in monotonic
    /// milliseconds. A yes is counted.
    pub fn allow(&mut self, now: u64) -> bool {
        self.0
            .retain(|then| now.saturating_sub(*then) < Self::WITHIN_MILLIS);
        if self.0.len() >= Self::MOST {
            return false;
        }
        self.0.push(now);
        true
    }
}

/// What one verdict from the reader's orientation sensor says about how it
/// is held: upright or on its side.
///
/// `None` for a reader lying flat, face up or face down, which is not a way
/// up. A page that turned itself round because the reader was put down on a
/// table would be turning for nobody, so flat leaves things as they were.
/// Which of the two sideways poses it is decides which way the image is
/// turned, and is the runtime's business rather than an application's.
#[must_use]
pub const fn held(way: kobo_hal::gpio::Orientation) -> Option<kobo_ui::Orientation> {
    use kobo_hal::gpio::Orientation as Way;
    match way {
        Way::PortraitUp | Way::PortraitDown => Some(kobo_ui::Orientation::Portrait),
        Way::LandscapeLeft | Way::LandscapeRight => Some(kobo_ui::Orientation::Landscape),
        Way::FaceUp | Way::FaceDown => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reader_is_held_upright_or_on_its_side_and_lying_flat_is_neither() {
        use kobo_hal::gpio::Orientation as Way;
        use kobo_ui::Orientation;
        for way in [Way::PortraitUp, Way::PortraitDown] {
            assert_eq!(held(way), Some(Orientation::Portrait));
        }
        for way in [Way::LandscapeLeft, Way::LandscapeRight] {
            assert_eq!(held(way), Some(Orientation::Landscape));
        }
        for way in [Way::FaceUp, Way::FaceDown] {
            assert_eq!(held(way), None);
        }
    }

    #[test]
    fn a_home_screen_that_dies_is_started_again_but_not_for_ever() {
        let mut restarts = HomeRestarts::default();
        assert!(restarts.allow(1_000));
        assert!(restarts.allow(2_000));
        assert!(restarts.allow(3_000));
        assert!(!restarts.allow(4_000));
        // The first of them is long enough ago by now to count no more.
        assert!(restarts.allow(1_000 + HomeRestarts::WITHIN_MILLIS));
        assert!(!restarts.allow(1_001 + HomeRestarts::WITHIN_MILLIS));
    }

    #[test]
    fn back_ownership_and_deadline_cannot_be_extended_by_repeated_taps() {
        assert_eq!(route(false, false, false), BackRoute::Deliver);
        assert_eq!(route(true, false, false), BackRoute::Leave);
        assert_eq!(route(true, true, false), BackRoute::Offer);
        let mut offer = BackOffer::default();
        offer.offer(1, 100);
        offer.offer(1, 1_000);
        offer.answer(2);
        assert!(!offer.take_expired(1, 2_099));
        assert_eq!(offer.remaining(2_099), Some(Duration::from_millis(1)));
        assert!(offer.take_expired(1, 2_100));
        assert!(!offer.take_expired(1, 2_101));
        offer.offer(1, 3_000);
        offer.answer(1);
        assert!(!offer.take_expired(1, 9_000));
        offer.offer(1, 10_000);
        assert!(!offer.take_expired(2, 12_000));
        assert_eq!(offer.remaining(12_000), None);
    }

    #[test]
    fn a_second_back_from_a_menu_the_application_has_not_put_away_yet_is_the_same_one() {
        let mut offer = BackOffer::default();
        assert!(!offer.repeats(1, true), "the first Back was dropped");
        offer.offer(1, 100);
        assert!(offer.repeats(1, true));
        assert!(!offer.repeats(2, true), "another application's Back");
        assert!(
            !offer.repeats(1, false),
            "a page with nothing over it has history to go back through"
        );
        // Drawn again, with the menu gone or with another one up: the next
        // Back is about what is there now.
        offer.answer(1);
        assert!(!offer.repeats(1, true));
    }

    #[test]
    fn overlays_offer_back_without_changing_root_ownership() {
        for owns_back in [false, true] {
            assert_eq!(route(false, owns_back, true), BackRoute::Deliver);
            assert_eq!(route(true, owns_back, true), BackRoute::Offer);
        }
        assert_eq!(route(true, false, false), BackRoute::Leave);
        assert_eq!(route(true, true, false), BackRoute::Offer);
    }

    #[test]
    fn eviction_keeps_the_launcher_and_foreground_and_prefers_idle_work() {
        let seen = [(1, 0, false), (2, 10, true), (3, 20, false), (4, 30, false)];
        assert_eq!(eviction(&seen, 4, Some(1)), Some(2));
        assert_eq!(eviction(&seen[..2], 2, Some(1)), None);
    }
}
