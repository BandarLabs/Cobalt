//! Navigation policy shared by the device host and the multi-app simulator.
use std::time::Duration;

pub const BACK_GRACE_MILLIS: u64 = 2_000;

/// The applications behind the places along the foot of the panel, in the
/// order they are made ready: Library and Articles are the ones gone to most.
///
/// They are small, and a tap on a place is expected to answer the way a tab
/// does. Started from nothing on a single slow core, Books took more than six
/// seconds to its first page, which reads as a tap that did not register.
pub const PLACES: [&str; 3] = ["books", "settings", "audiobook"];

/// How many applications besides the launcher and the places are kept.
pub const MAX_OTHERS: usize = 3;

/// The launcher, the places, and everything else that may be kept with them.
pub const MAX_HOSTED: usize = 1 + PLACES.len() + MAX_OTHERS;

/// What has to be free, in kilobytes, before a place is made ready unasked.
/// Below this the memory is worth more to whatever the owner is using.
pub const FREE_FOR_PLACES: u64 = 120 * 1024;

/// Below this much free, in kilobytes, a place nobody is looking at goes too.
pub const SHORT_OF_MEMORY: u64 = 48 * 1024;

/// How long the panel is left alone before a place is made ready, so the work
/// is done while the owner reads what is on it and not under their next tap.
pub const QUIET_BEFORE_PLACES: Duration = Duration::from_millis(1_500);

#[must_use]
pub fn is_place(name: &str) -> bool {
    PLACES.contains(&name)
}

/// The name of a page without what marks it as one on the way to an
/// application.
fn bare(page: &str) -> &str {
    page.strip_prefix(kobo_protocol::PLACE).unwrap_or(page)
}

/// The bar's name for the place an application's page is, or `None` when it
/// is not one of the places along the foot.
#[must_use]
pub fn place_action(app: &str, page: Option<&str>) -> Option<&'static str> {
    Some(match app {
        "launcher" if page.map(bare) == Some("apps") => "place-apps",
        "launcher" => "place-home",
        "store" if page.is_none() => "place-store",
        "books" if page.is_some_and(|page| page.ends_with("shelf-articles")) => "place-articles",
        // Audiobooks are a part of Library, in an application of their own.
        "books" | "audiobook" => "place-library",
        // The browser is opened by links and from the Store as well, and only
        // from the bar is it one of the places.
        "browser" if page.map(bare) == Some("start") => "place-browse",
        "settings" => "place-settings",
        _ => return None,
    })
}

/// The next place to make ready: one that is neither running nor already
/// tried. One that would not start is not tried again until it is asked for.
pub fn next_place<'a>(
    running: impl Iterator<Item = &'a str>,
    tried: &[&'static str],
) -> Option<&'static str> {
    let running: Vec<&str> = running.collect();
    PLACES
        .into_iter()
        .find(|place| !running.contains(place) && !tried.contains(place))
}

/// Prefer the oldest idle background app, then the oldest busy one. The ones
/// in `kept` are never chosen: the launcher, so eviction cannot remove the
/// owner's way back, and the places while there is memory for them.
#[must_use]
pub fn eviction<T: Copy + Ord>(seen: &[(u64, T, bool)], front: u64, kept: &[u64]) -> Option<usize> {
    seen.iter()
        .enumerate()
        .filter(|(_, (id, _, _))| *id != front && !kept.contains(id))
        .min_by_key(|(_, (_, used, busy))| (*busy, *used))
        .map(|(index, _)| index)
}

/// The applications a chain of tapped links passed through, first to last,
/// so that Back walks out the way the owner walked in.
///
/// One remembered application was enough while links only ever led to the
/// browser. Now a story tapped in a feed can open in the browser, a link on
/// that page in a third application, and "Open page in Browse" there leads
/// back into the browser, so what is remembered is the whole way.
///
/// It belongs to the application on the panel and ends with the visit. An
/// application opened from Home starts with an empty one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Visit(Vec<u64>);

impl Visit {
    /// The visit of `opened`, reached by a link in `sender`, whose own visit
    /// this is.
    ///
    /// Opening an application already on the way is going back to it, not a
    /// step further: the browser reached again from the application it opened
    /// is the browser the owner left. Counting it twice would have Back go
    /// round the two of them and never out.
    #[must_use]
    pub fn onward(&self, sender: u64, opened: u64) -> Self {
        let mut way = self.0.clone();
        way.push(sender);
        if let Some(before) = way.iter().position(|app| *app == opened) {
            way.truncate(before);
        }
        Self(way)
    }

    /// Where Back leads, and the visit to take up there: the nearest
    /// application on the way that is still running. `None` when none is,
    /// which means Home.
    #[must_use]
    pub fn back(&self, running: impl Fn(u64) -> bool) -> Option<(u64, Self)> {
        let at = self.0.iter().rposition(|app| running(*app))?;
        Some((self.0[at], Self(self.0[..at].to_vec())))
    }
}

/// Whether Back from `opened` leads to the application that opened it.
///
/// Somebody who opens a game from its page in the Store expects to come back
/// to that page. The places along the foot are the exception: each is a start
/// of its own, reached from everywhere, and Back from one is Home.
#[must_use]
pub fn comes_back(opened: &str, page: Option<&str>) -> bool {
    place_action(opened, page).is_none()
}

/// Ask over the place that requested Browse, preserving the page on dismissal.
/// Other callers, including older apps, keep the fallback through Home.
#[must_use]
pub fn ask_here(sender: &str, app: &str, page: Option<&str>) -> bool {
    (is_place(sender) || sender == "store") && app == "browser" && page.map(bare) == Some("start")
}

/// The page to open instead when `app` could not be opened at `page`.
///
/// Browse has a place on the bar and the audiobooks one in Library, and both
/// are fetched from the Store. A tap on either before then would do nothing
/// at all, so Home is opened and offers to get the one, and the Store at the
/// page of the other. Asked for in any other way they are refused like
/// anything else.
#[must_use]
pub fn instead(app: &str, page: Option<&str>) -> Option<(&'static str, &'static str)> {
    match app {
        "browser" if page.map(bare) == Some("start") => Some(("launcher", "place:get-browser")),
        "audiobook" if page.is_some() => Some(("store", "place:app-audiobook")),
        _ => None,
    }
}

/// How long after a tap reaches an application a link it asks for is still
/// taken to be that tap's doing. Generous, because a reader with one core can
/// be seconds behind a finger, and it is spent on the first link either way.
pub const TAP_LASTS: Duration = Duration::from_secs(10);

/// The last tap an application was given and has not yet spent on a link.
///
/// Another application is opened only by a person. A page that redirects,
/// refreshes itself or runs a script gets no tap, so whatever it does is left
/// in the browser.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tap(Option<u64>);

impl Tap {
    pub fn given(&mut self, now_millis: u64) {
        self.0 = Some(now_millis);
    }

    /// Whether a tap stands behind what the application asks now. One tap
    /// answers for one link.
    pub fn spend(&mut self, now_millis: u64) -> bool {
        self.0.take().is_some_and(|given| {
            Duration::from_millis(now_millis.saturating_sub(given)) <= TAP_LASTS
        })
    }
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
    fn an_app_leads_back_to_the_one_that_opened_it_and_a_place_leads_home() {
        for app in ["flashcards", "gutenbird"] {
            assert!(comes_back(app, None), "{app}");
        }
        assert!(comes_back("store", Some("app-lichess")));
        assert_eq!(
            place_action("launcher", Some("place:apps")),
            Some("place-apps")
        );
        for place in PLACES.into_iter().chain(["launcher", "store"]) {
            assert!(!comes_back(place, None), "{place}");
        }
        assert!(comes_back("browser", None), "a link opened in Browse");
        assert!(
            !comes_back("browser", Some("place:start")),
            "its place on the bar"
        );
    }

    #[test]
    fn a_place_on_the_bar_that_was_never_installed_leads_to_where_it_is_got() {
        assert_eq!(
            instead("browser", Some("place:start")),
            Some(("launcher", "place:get-browser"))
        );
        assert_eq!(
            instead("audiobook", Some("place:shelf-audio")),
            Some(("store", "place:app-audiobook"))
        );
        for sender in ["books", "audiobook", "store", "settings"] {
            assert!(ask_here(sender, "browser", Some("place:start")));
            assert!(!ask_here(sender, "browser", None));
        }
        assert!(!ask_here("launcher", "browser", Some("place:start")));
        // Any other application that is missing is only missing.
        assert_eq!(instead("browser", None), None);
        assert_eq!(instead("sudoku", None), None);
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
    fn back_walks_out_through_every_app_a_chain_of_links_came_through() {
        let all = |_| true;
        // A feed (2) opens the browser (3), which opens a third app (4).
        let browser = Visit::default().onward(2, 3);
        let third = browser.onward(3, 4);
        let (to, visit) = third.back(all).unwrap();
        assert_eq!((to, &visit), (3, &browser));
        let (to, visit) = visit.back(all).unwrap();
        assert_eq!((to, &visit), (2, &Visit::default()));
        assert_eq!(visit.back(all), None);
    }

    #[test]
    fn opening_the_page_in_the_browser_after_all_does_not_make_back_go_round() {
        let browser = Visit::default().onward(2, 3);
        let third = browser.onward(3, 4);
        assert_eq!(third.onward(4, 3), browser);
        // Reached from Home instead, the app is a step on the way back.
        let browser = Visit::default().onward(4, 3);
        assert_eq!(browser.back(|_| true), Some((4, Visit::default())));
    }

    #[test]
    fn an_app_stopped_on_the_way_is_stepped_over() {
        let visit = Visit::default().onward(2, 3).onward(3, 4);
        assert_eq!(visit.back(|app| app != 3), Some((2, Visit::default())));
        assert_eq!(visit.back(|_| false), None);
    }

    #[test]
    fn one_tap_answers_for_one_link_and_not_for_long() {
        let mut tap = Tap::default();
        assert!(!tap.spend(0));
        tap.given(1_000);
        assert!(tap.spend(1_500));
        assert!(!tap.spend(1_500));
        tap.given(1_000);
        assert!(!tap.spend(11_001));
    }

    #[test]
    fn eviction_keeps_the_launcher_and_foreground_and_prefers_idle_work() {
        let seen = [(1, 0, false), (2, 10, true), (3, 20, false), (4, 30, false)];
        assert_eq!(eviction(&seen, 4, &[1]), Some(2));
        assert_eq!(eviction(&seen[..2], 2, &[1]), None);
        assert_eq!(eviction(&seen, 4, &[1, 3]), Some(1));
    }

    #[test]
    fn each_place_is_made_ready_once_and_one_that_failed_is_left_alone() {
        assert_eq!(next_place(["launcher"].into_iter(), &[]), Some("books"));
        assert_eq!(
            next_place(["launcher", "books"].into_iter(), &["settings"]),
            Some("audiobook")
        );
        assert_eq!(next_place(PLACES.into_iter(), &[]), None);
        assert_eq!(next_place(std::iter::empty(), &PLACES), None);
    }
}
