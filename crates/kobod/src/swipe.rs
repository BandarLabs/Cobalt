//! Telling a finger drawn across the panel from one that taps it.
//!
//! Shared by the device host and the simulator, which must agree on what a
//! finger did for a route recorded on one to mean anything on the other.
//!
//! A touch used to be read only where it lifted, so a finger drawn across a
//! page pressed whatever happened to lie under its end: a swipe over a web
//! page opened a link nobody chose. Here a finger that travels further than a
//! tap may drift is a swipe from then on, and presses nothing, neither what it
//! began on nor what it ended on. A swipe with a clear direction turns the
//! page instead.
//!
//! How far it travelled is measured in panel coordinates, because a finger is
//! the same size whichever way the reader is held. What it meant is read in
//! the screen's own, because "left" is the reader's left.

use kobo_hal::gesture::{HOLD_MILLIS, HOLD_SLIP_PIXELS};
use kobo_hal::TouchEvent;
use kobo_ui::{ActionId, Chrome, DisplayMetrics, Layout, PageTurns, Screen, TopBarState};

/// How far a tap may drift, in tenths of a millimetre.
///
/// Five millimetres. The smallest control is seven across, so a finger that
/// has gone this far from the middle of one is no longer on it, and a tap on a
/// larger one has all the room a rolling fingertip or a jolting train takes.
/// It is also more than a hold may slip, forty pixels, on the coarsest panel
/// Cobalt runs on (4.8 mm at 212 pixels per inch), so nothing is ever
/// slipping out of a hold and swiping at once. A page turn drawn on purpose
/// covers several times as much.
const TAP_DRIFT_TENTH_MM: i32 = 50;

/// The share of a tap's drift a quick finger has to cover to be a flick. Half
/// of it is two and a half millimetres, several times what a fingertip rolls
/// in a tap, and less than anybody means as a swipe but a hurried one.
const FLICK: u32 = 2;

/// Over a page that follows the finger, a finger that was off the glass again
/// within this many milliseconds, and went at least [`THROWN_SPEED`], threw
/// the page rather than drew it along.
///
/// Both are asked. A finger that covers most of the panel in half a second is
/// fast and still puts the page where it wants it, and one that is there only
/// for a moment and hardly moves wants a small step.
const THROWN_MILLIS: u64 = 350;
/// In tenths of a millimetre to a second. On a panel of six inches a finger
/// that takes the page along by a seventh of it in 300 ms goes at three
/// quarters of this, and one that crosses half of it in that time at more than
/// twice as much.
const THROWN_SPEED: u64 = 800;

/// How many times as far along as across a finger must go for its direction to
/// be clear. Twice is within 27 degrees of straight, which leaves a gap
/// between the four directions where a diagonal means nothing: a page turned
/// the wrong way costs the reader their place, and one not turned costs only
/// another try.
const CLEARLY: u64 = 2;

/// How far a tap may drift on this panel, in pixels.
#[must_use]
pub fn tap_drift(metrics: &DisplayMetrics) -> u32 {
    u32::try_from(metrics.tenth_mm(TAP_DRIFT_TENTH_MM)).unwrap_or(1)
}

/// A finger that travelled too far to be a tap: where it landed and where it
/// lifted, in panel coordinates, and whose screen it landed on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Travel {
    pub owner: u64,
    pub from: (u32, u32),
    pub to: (u32, u32),
    /// How long it was on the glass.
    pub millis: u64,
    /// It was quick and went no further than a tap may drift. It is one,
    /// unless it was drawn over a page of tiles: see [`meaning`].
    pub flick: bool,
}

/// Follows one finger from its landing to its lift.
#[derive(Clone, Debug, Default)]
pub struct Swiper {
    landed: Option<(u64, u32, u32)>,
    /// When it landed.
    since: u64,
    travelled: bool,
}

impl Swiper {
    /// Takes in one event and, on the lift of a finger that travelled further
    /// than `drift` pixels, says from where to where. `None` on any other
    /// lift, which is a tap or a hold and is read as it always was.
    ///
    /// The furthest point counts and not only the last one: a finger that
    /// went out and came back to where it landed was not tapping.
    ///
    /// A finger that lifted sooner than a hold, at `millis` on a clock that
    /// only goes forward, and some way from where it landed is told of too,
    /// as a flick.
    pub fn observe(
        &mut self,
        owner: u64,
        event: TouchEvent,
        drift: u32,
        millis: u64,
    ) -> Option<Travel> {
        match event {
            TouchEvent::Down { x, y } => {
                self.landed = Some((owner, x, y));
                self.since = millis;
                self.travelled = false;
                None
            }
            TouchEvent::Move { x, y } => {
                self.reached(x, y, drift);
                None
            }
            // The controller may send the last position and the lift in one
            // report, with no move between them.
            TouchEvent::Up { x, y } => {
                self.reached(x, y, drift);
                let travelled = std::mem::take(&mut self.travelled);
                let (owner, from_x, from_y) = self.landed.take()?;
                let millis = millis.saturating_sub(self.since);
                let quick = millis < HOLD_MILLIS;
                let flick = !travelled
                    && quick
                    && x.abs_diff(from_x).max(y.abs_diff(from_y)) > drift / FLICK;
                (travelled || flick).then_some(Travel {
                    owner,
                    from: (from_x, from_y),
                    to: (x, y),
                    millis,
                    flick,
                })
            }
            TouchEvent::Cancel | TouchEvent::Pinch { .. } => {
                *self = Self::default();
                None
            }
        }
    }

    /// Leaves the finger now down alone until it lifts, because it landed on
    /// something used by sliding along it: see [`follows_the_finger`]. Settled
    /// on the landing, on the screen the finger was aimed at, because the
    /// screen may have changed by the lift.
    pub fn excuse(&mut self) {
        *self = Self::default();
    }

    /// Whether the finger now down has already travelled too far to tap, so
    /// that a control drawn pressed under it can be let go.
    #[must_use]
    pub const fn travelling(&self) -> bool {
        self.travelled
    }

    fn reached(&mut self, x: u32, y: u32, drift: u32) {
        let Some((_, from_x, from_y)) = self.landed else {
            return;
        };
        let (across, down) = (x.abs_diff(from_x), y.abs_diff(from_y));
        // A hold is allowed its slip on each axis by itself, so on a coarse
        // panel one slipping diagonally may go a little further than a tap
        // may drift. It is still a hold.
        let slipped = across > HOLD_SLIP_PIXELS || down > HOLD_SLIP_PIXELS;
        let squared = |length: u32| u64::from(length) * u64::from(length);
        self.travelled |= slipped && squared(across).saturating_add(squared(down)) > squared(drift);
    }
}

/// A finger that travelled, with its two ends in the screen's own coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Way {
    pub from: (i32, i32),
    pub to: (i32, i32),
    /// How long it was on the glass.
    pub millis: u64,
}

/// What a finger that travelled asks for on the screen it was drawn over.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Meaning {
    /// A touch after all, to be read where it lifted, as it always was.
    Touch,
    /// The top bar that hides itself is to be shown or put away.
    Bar(TopBarState),
    /// The page is to be turned, forward or back.
    Turn { forward: bool },
    /// The page is to move by as much as the finger went.
    Scroll(ActionId),
    /// Drag the enlarged picture, including diagonally.
    Pan(ActionId),
    /// Nothing at all.
    Nothing,
}

/// Reads a `flick`, as [`meaning`] reads a swipe.
///
/// Only a page of tiles is read this way. They cover it from edge to edge, so
/// whatever a short swipe began on is something that would open, and that
/// costs far more than a page turned by mistake. Anywhere else, and when it
/// went no clear way, it is the tap it always was. So it is over a page that
/// follows the finger, which is a picture from edge to edge too: most of it is
/// text, where a tap that slipped turned the page, and whoever wants a small
/// step there can draw the finger a little further.
#[must_use]
pub fn flicked(
    screen: &Screen,
    layout: &Layout,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    top_bar: TopBarState,
    Way { from, to, .. }: Way,
) -> Meaning {
    let tiles = screen.page_turns.is_some()
        && !screen.follows_a_drag()
        && chrome.notice.is_none()
        && screen.overlay.is_none()
        && (layout.on_picture(from.0, from.1) || layout.on_tile(from.0, from.1))
        && !layout.pans_picture()
        && kobo_ui::top_bar_touch_at(screen, metrics, chrome, top_bar, from).is_none();
    tiles
        .then(|| direction(from, to, tap_drift(metrics) / FLICK))
        .flatten()
        .map_or(Meaning::Touch, |(_, forward)| Meaning::Turn { forward })
}

/// Reads a swipe on the layout the panel is showing.
///
/// Over a page that [follows](Screen::follows_a_drag) the finger, one drawn up
/// or down takes the page along by as much as it went. One that was thrown
/// turns a whole screen there too, and so does one drawn across, where the
/// page has nowhere to go.
#[must_use]
pub fn meaning(
    screen: &Screen,
    layout: &Layout,
    metrics: &DisplayMetrics,
    chrome: &Chrome,
    top_bar: TopBarState,
    way: Way,
) -> Meaning {
    let Way { from, to, .. } = way;
    // The card lies over the page, so a finger that landed on it was not on
    // the page. It opens as it always did when the finger also lifted on it.
    if chrome.notice.is_some() {
        let on_card = |(x, y)| layout.hit_test(x, y) == Some(ActionId::NOTICE);
        if on_card(from) {
            return if on_card(to) {
                Meaning::Touch
            } else {
                Meaning::Nothing
            };
        }
    }
    let asked = |at| kobo_ui::top_bar_touch_at(screen, metrics, chrome, top_bar, at);
    let bar = match top_bar {
        // A finger drawn up the page may well end where the bar hides. Only
        // one that stayed there was asking for it.
        TopBarState::Hidden => asked(from).and(asked(to)),
        // Once shown, going on with the page puts it away.
        TopBarState::Shown => asked(from).or(asked(to)),
    };
    if let Some(state) = bar {
        return Meaning::Bar(state);
    }
    if layout.pans_picture() {
        return layout
            .hit_pan(from, to)
            .map_or(Meaning::Nothing, Meaning::Pan);
    }
    match direction(from, to, tap_drift(metrics)) {
        Some((Axis::Upright, _)) if screen.follows_a_drag() && !is_thrown(way, metrics) => {
            Meaning::Scroll(PageTurns::dragged(from.1 - to.1))
        }
        Some((_, forward)) => Meaning::Turn { forward },
        None => Meaning::Nothing,
    }
}

/// Whether a finger drawn up or down threw the page. See [`THROWN_MILLIS`].
fn is_thrown(Way { from, to, millis }: Way, metrics: &DisplayMetrics) -> bool {
    let pixels = u64::from(from.1.abs_diff(to.1));
    // An inch is 254 tenths of a millimetre. Multiplied out, so that a lift in
    // the same millisecond divides by nothing.
    let went = pixels * 1000 * 254;
    let least = THROWN_SPEED * millis * u64::try_from(metrics.pixels_per_inch).unwrap_or(1);
    millis <= THROWN_MILLIS && went >= least
}

/// Whether what lies at this point is used by sliding along it: the scrollbar,
/// which is dragged, and a keyboard, where a hurried finger slides off one key
/// and the letter has always been the one it lifted on.
#[must_use]
pub fn follows_the_finger(layout: &Layout, x: i32, y: i32) -> bool {
    layout.hit_test(x, y).is_some_and(|action| {
        crate::text_entry::is_keyboard_key(action) || action.browser_scroll().is_some()
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Axis {
    Across,
    Upright,
}

/// Which way a finger turns the page: up or left goes forward, as if the page
/// were being pushed out of the way, down or right goes back. `None` when it
/// went no clear way, or came back to about where it began. Says along which
/// side of the page it went too.
fn direction(from: (i32, i32), to: (i32, i32), drift: u32) -> Option<(Axis, bool)> {
    let (across, down) = (from.0.abs_diff(to.0), from.1.abs_diff(to.1));
    let clear =
        |along: u32, aside: u32| along > drift && u64::from(along) >= CLEARLY * u64::from(aside);
    if clear(across, down) {
        Some((Axis::Across, to.0 < from.0))
    } else if clear(down, across) {
        Some((Axis::Upright, to.1 < from.1))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::{BarAction, BarStyle, Glyph, NavBar, Node, NodeId, CLARA_BW_METRICS};

    const PREVIOUS: ActionId = ActionId(11);
    const NEXT: ActionId = ActionId(12);

    /// One finger that lands on the first point, passes the ones between and
    /// lifts on the last, and whether it went further than a tap may drift.
    fn drawn(points: &[(u32, u32)], drift: u32) -> Option<Travel> {
        let mut swiper = Swiper::default();
        let (&(x, y), rest) = points.split_first().expect("a landing");
        assert_eq!(swiper.observe(7, TouchEvent::Down { x, y }, drift, 0), None);
        let (&(to_x, to_y), between) = rest.split_last().expect("a lift");
        for &(x, y) in between {
            assert_eq!(swiper.observe(7, TouchEvent::Move { x, y }, drift, 0), None);
        }
        swiper
            .observe(7, TouchEvent::Up { x: to_x, y: to_y }, drift, 0)
            .filter(|travel| !travel.flick)
    }

    fn page() -> Screen {
        Screen::new(1, Vec::new()).with_page_turns(PREVIOUS, NEXT)
    }

    fn read(screen: &Screen, bar: TopBarState, from: (i32, i32), to: (i32, i32)) -> Meaning {
        read_in(screen, bar, from, to, 0)
    }

    fn read_in(
        screen: &Screen,
        bar: TopBarState,
        from: (i32, i32),
        to: (i32, i32),
        millis: u64,
    ) -> Meaning {
        let chrome = Chrome::default();
        meaning(
            screen,
            &screen.layout_with(&CLARA_BW_METRICS, &chrome),
            &CLARA_BW_METRICS,
            &chrome,
            bar,
            Way { from, to, millis },
        )
    }

    #[test]
    fn a_tap_may_drift_five_millimetres_on_every_panel_and_always_further_than_a_hold_may_slip() {
        assert_eq!(tap_drift(&CLARA_BW_METRICS), 59);
        for pixels_per_inch in [212, 227, 300] {
            let metrics = DisplayMetrics {
                pixels_per_inch,
                ..CLARA_BW_METRICS
            };
            assert!(tap_drift(&metrics) > HOLD_SLIP_PIXELS, "{pixels_per_inch}");
            // From the middle of the smallest control, that is off it.
            let half = metrics.touch_target_minimum() / 2;
            assert!(tap_drift(&metrics) > u32::try_from(half).unwrap());
        }
    }

    #[test]
    fn a_finger_that_drifts_no_further_than_a_tap_may_is_still_a_tap() {
        assert_eq!(drawn(&[(500, 700), (500, 700)], 59), None);
        assert_eq!(drawn(&[(500, 700), (530, 720), (559, 700)], 59), None);
    }

    #[test]
    fn a_finger_that_drifts_further_is_a_swipe_from_where_it_landed_to_where_it_lifted() {
        let travel = Some(Travel {
            owner: 7,
            from: (900, 700),
            to: (200, 690),
            millis: 0,
            flick: false,
        });
        assert_eq!(drawn(&[(900, 700), (500, 710), (200, 690)], 59), travel);
        // The last position and the lift can come in one report.
        assert_eq!(drawn(&[(900, 700), (200, 690)], 59), travel);
    }

    #[test]
    fn a_finger_that_goes_out_and_comes_back_is_no_tap_and_turns_nothing() {
        let travel = drawn(&[(500, 700), (800, 700), (503, 700)], 59).expect("no tap");
        assert_eq!(travel.to, (503, 700));
        assert_eq!(
            read(&page(), TopBarState::Hidden, (500, 700), (503, 700)),
            Meaning::Nothing
        );
    }

    #[test]
    fn a_hold_that_slips_as_far_as_a_hold_may_is_not_a_swipe_on_the_coarsest_panel() {
        let drift = tap_drift(&DisplayMetrics {
            pixels_per_inch: 212,
            ..CLARA_BW_METRICS
        });
        assert_eq!(drawn(&[(500, 700), (540, 740), (540, 740)], drift), None);
        assert!(drawn(&[(500, 700), (541, 740), (541, 740)], drift).is_some());
    }

    #[test]
    fn two_fingers_or_a_broken_gesture_leave_nothing_behind_for_the_next_lift() {
        for ending in [
            TouchEvent::Cancel,
            TouchEvent::Pinch {
                x: 5,
                y: 5,
                zoom_in: true,
            },
        ] {
            let mut swiper = Swiper::default();
            swiper.observe(7, TouchEvent::Down { x: 100, y: 100 }, 59, 0);
            swiper.observe(7, TouchEvent::Move { x: 400, y: 100 }, 59, 0);
            assert!(swiper.travelling());
            assert_eq!(swiper.observe(7, ending, 59, 0), None);
            assert!(!swiper.travelling());
            assert_eq!(
                swiper.observe(7, TouchEvent::Up { x: 900, y: 9 }, 59, 0),
                None
            );
        }
    }

    #[test]
    fn up_or_left_turns_forward_and_down_or_right_turns_back() {
        let middle = (500, 700);
        for (to, forward) in [
            ((200, 700), true),
            ((500, 400), true),
            ((800, 700), false),
            ((500, 1000), false),
            // Twice as far along as across is just clear enough.
            ((200, 850), true),
            ((650, 1000), false),
        ] {
            assert_eq!(
                read(&page(), TopBarState::Hidden, middle, to),
                Meaning::Turn { forward },
                "{to:?}"
            );
        }
    }

    #[test]
    fn a_finger_drawn_aslant_turns_nothing() {
        for to in [(200, 1000), (800, 400), (200, 851), (651, 1000)] {
            assert_eq!(
                read(&page(), TopBarState::Hidden, (500, 700), to),
                Meaning::Nothing,
                "{to:?}"
            );
        }
    }

    #[test]
    fn a_hidden_bar_comes_only_for_a_finger_that_stayed_where_it_hides() {
        let screen = page().with_auto_hidden_top_bar(true);
        let read = |from, to| read(&screen, TopBarState::Hidden, from, to);
        assert_eq!(read((200, 40), (800, 60)), Meaning::Bar(TopBarState::Shown));
        // Up the page, ending where the bar hides, and down out of it.
        assert_eq!(read((500, 900), (500, 40)), Meaning::Turn { forward: true });
        assert_eq!(
            read((500, 40), (500, 900)),
            Meaning::Turn { forward: false }
        );
    }

    #[test]
    fn going_on_with_the_page_puts_a_shown_bar_away_whichever_end_touched_it() {
        let screen = page().with_auto_hidden_top_bar(true);
        for (from, to) in [
            ((900, 700), (200, 700)),
            ((500, 900), (500, 40)),
            ((500, 40), (500, 900)),
        ] {
            assert_eq!(
                read(&screen, TopBarState::Shown, from, to),
                Meaning::Bar(TopBarState::Hidden),
                "{from:?} {to:?}"
            );
        }
    }

    #[test]
    fn a_notice_card_opens_only_for_a_finger_that_landed_and_lifted_on_it() {
        let screen = page();
        let chrome = Chrome::default().with_notice(Some(kobo_ui::NoticeCard {
            glyph: Glyph::Book,
            heading: "Article arrived".to_owned(),
            line: "How the river found its way".to_owned(),
        }));
        let layout = screen.layout_with(&CLARA_BW_METRICS, &chrome);
        let card = layout
            .nodes
            .iter()
            .find(|node| node.kind == kobo_ui::LayoutKind::Notice)
            .expect("the card is drawn")
            .rect;
        let read = |from, to| {
            meaning(
                &screen,
                &layout,
                &CLARA_BW_METRICS,
                &chrome,
                TopBarState::Hidden,
                Way {
                    from,
                    to,
                    millis: 0,
                },
            )
        };
        let middle = card.y + card.height / 2;
        let left = (card.x + 20, middle);
        let right = (card.x + card.width - 20, middle);
        let page = (card.x + 20, card.y + card.height + 400);
        assert_eq!(read(right, left), Meaning::Touch);
        assert_eq!(read(left, page), Meaning::Nothing);
        assert_eq!(read(page, left), Meaning::Turn { forward: true });
    }

    #[test]
    fn a_finger_that_lands_on_the_scrollbar_or_a_key_is_followed_and_never_a_swipe() {
        let mut bar = NavBar::new(
            NodeId(90),
            (0..5)
                .map(|index| BarAction::new(ActionId(20 + index), "Tab"))
                .collect(),
            None,
        );
        bar.style = BarStyle::BrowserCompact;
        let web = Screen::new(1, Vec::new())
            .with_nav_bar(bar)
            .with_page_turns(
                PageTurns::scroll_up(0),
                ActionId::from_name(PageTurns::SCROLL_DOWN),
            );
        let layout = web.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(true));
        let rail = layout
            .nodes
            .iter()
            .find(|node| matches!(node.kind, kobo_ui::LayoutKind::BrowserScroll { .. }))
            .expect("a scrollbar")
            .rect;
        let (x, y) = (rail.x + rail.width / 2, rail.y + rail.height / 2);
        assert!(follows_the_finger(&layout, x, y));
        assert!(!follows_the_finger(&layout, rail.x - 200, y));

        let keyboard = kobo_ui::keyboard::Keyboard::new();
        let keys = Screen::new(
            2,
            keyboard
                .keys("Go")
                .iter()
                .zip(1..)
                .map(|(row, id)| Node::Grid {
                    id: NodeId(id),
                    columns: u8::try_from(row.len()).unwrap(),
                    square: false,
                    cells: row.iter().map(kobo_ui::keyboard::Key::cell).collect(),
                })
                .collect(),
        );
        let layout = keys.layout_with(&CLARA_BW_METRICS, &Chrome::default());
        let key = layout
            .rect_of_action(ActionId::from_name(kobo_ui::keyboard::SPACE))
            .expect("a space bar");
        assert!(follows_the_finger(
            &layout,
            key.x + key.width / 2,
            key.y + key.height / 2
        ));

        let mut swiper = Swiper::default();
        swiper.observe(7, TouchEvent::Down { x: 1000, y: 200 }, 59, 0);
        swiper.excuse();
        swiper.observe(7, TouchEvent::Move { x: 1000, y: 900 }, 59, 0);
        assert!(!swiper.travelling());
        assert_eq!(
            swiper.observe(7, TouchEvent::Up { x: 300, y: 900 }, 59, 0),
            None
        );
    }

    /// A page of tiles: one picture with something to tap at every point.
    fn tiles() -> Screen {
        let (width, height) = (1072, 1448);
        let picture = Node::Picture {
            id: NodeId(1),
            handle: kobo_ui::PictureHandle(1),
            source: (width, height),
            max_height_tenths_mm: 5_000,
            bleed: true,
            framed: false,
            links: vec![kobo_ui::PictureLink {
                action: ActionId(40),
                x: 0,
                y: 0,
                width,
                height,
            }],
        };
        Screen::new(1, vec![picture])
    }

    fn flick(screen: &Screen, from: (i32, i32), to: (i32, i32)) -> Meaning {
        let chrome = Chrome::default();
        flicked(
            screen,
            &screen.layout_with(&CLARA_BW_METRICS, &chrome),
            &CLARA_BW_METRICS,
            &chrome,
            TopBarState::Hidden,
            Way {
                from,
                to,
                millis: 0,
            },
        )
    }

    #[test]
    fn a_quick_finger_that_moves_a_little_is_a_flick_and_a_slow_or_still_one_a_tap() {
        let lifts = |to: u32, millis: u64| {
            let mut swiper = Swiper::default();
            swiper.observe(7, TouchEvent::Down { x: 500, y: 700 }, 59, 1_000);
            swiper.observe(7, TouchEvent::Up { x: to, y: 700 }, 59, 1_000 + millis)
        };
        assert_eq!(lifts(529, 90), None);
        assert!(lifts(530, 90).is_some_and(|travel| travel.flick));
        assert_eq!(lifts(550, HOLD_MILLIS), None);
        // Further than that it is a swipe, however long it takes.
        assert!(lifts(560, 5_000).is_some_and(|travel| !travel.flick));
    }

    #[test]
    fn short_flicks_turn_an_ordinary_launcher_grid_but_taps_still_open_tiles() {
        let action = ActionId(40);
        let grid = Screen::new(
            1,
            vec![Node::TileGrid {
                id: NodeId(1),
                shape: kobo_ui::TileShape::Square,
                tiles: vec![kobo_ui::Tile::new(
                    action,
                    "Todo",
                    kobo_ui::Glyph::Checklist,
                )],
            }],
        )
        .with_page_turns(PREVIOUS, NEXT);
        let layout = grid.layout_with(&CLARA_BW_METRICS, &Chrome::default());
        let tile = layout.rect_of_action(action).unwrap();
        let (x, y) = (tile.x + tile.width / 2, tile.y + tile.height / 2);
        assert_eq!(layout.hit_test(x, y), Some(action));
        for dx in [42, 46, -42, -46] {
            assert_eq!(
                flick(&grid, (x, y), (x + dx, y)),
                Meaning::Turn { forward: dx < 0 }
            );
        }
        for dx in [0, 12, 25] {
            assert_eq!(flick(&grid, (x, y), (x + dx, y)), Meaning::Touch);
        }
    }

    #[test]
    fn a_flick_over_a_page_of_tiles_turns_it_and_opens_nothing() {
        let page = tiles().with_page_turns(PREVIOUS, NEXT);
        let from = (500, 700);
        assert_eq!(
            flick(&page, from, (460, 705)),
            Meaning::Turn { forward: true }
        );
        assert_eq!(
            flick(&page, from, (540, 690)),
            Meaning::Turn { forward: false }
        );
        assert_eq!(
            flick(&page, from, (505, 660)),
            Meaning::Turn { forward: true }
        );
        // No clear way is the tap it always was.
        assert_eq!(flick(&page, from, (535, 735)), Meaning::Touch);
    }

    #[test]
    fn a_flick_is_a_tap_where_there_are_no_tiles_or_no_page_to_turn() {
        assert_eq!(flick(&tiles(), (500, 700), (460, 700)), Meaning::Touch);
        assert_eq!(flick(&page(), (500, 700), (460, 700)), Meaning::Touch);
    }
    /// A page of tiles that a compact browser shows, which moves by as much as
    /// a finger draws it.
    fn follows() -> Screen {
        web(PageTurns::ZOOM_IN_AND_DRAG)
    }
    fn web(zoom_in: &str) -> Screen {
        tiles()
            .with_page_turns(
                PageTurns::scroll_up(9),
                ActionId::from_name(PageTurns::SCROLL_DOWN),
            )
            .with_pinch_zoom(ActionId::from_name(zoom_in), ActionId(41))
    }
    fn over(screen: &Screen, from: (i32, i32), to: (i32, i32), millis: u64) -> Meaning {
        read_in(screen, TopBarState::Hidden, from, to, millis)
    }

    #[test]
    fn a_page_that_follows_the_finger_moves_by_as_much_as_it_went() {
        let page = follows();
        // Fifteen in a hundred of the panel, slowly and at the pace of a
        // developer's swipe.
        for millis in [300, 1_000, 4_000] {
            assert_eq!(
                over(&page, (500, 900), (500, 683), millis),
                Meaning::Scroll(PageTurns::dragged(217)),
                "{millis}"
            );
            assert_eq!(
                over(&page, (500, 683), (480, 900), millis),
                Meaning::Scroll(PageTurns::dragged(-217)),
                "{millis}"
            );
        }
        // Most of the panel, but at leisure.
        assert_eq!(
            over(&page, (500, 1200), (500, 400), 700),
            Meaning::Scroll(PageTurns::dragged(800))
        );
        assert_eq!(PageTurns::dragged(800).browser_drag(), Some(800));
        assert_eq!(PageTurns::dragged(-800).browser_drag(), Some(-800));
        assert_eq!(
            PageTurns::dragged(99_999).browser_drag(),
            Some(i32::from(i16::MAX))
        );
        assert_eq!(PageTurns::scroll_up(0).browser_drag(), None);
    }

    #[test]
    fn a_page_that_follows_the_finger_is_turned_by_one_that_throws_it_or_goes_across() {
        let page = follows();
        for (to, millis) in [
            // Half of the panel in a moment, and a short quick one.
            ((500, 200), 300),
            ((500, 760), 120),
            // Across, at any pace.
            ((200, 900), 300),
            ((200, 900), 2_000),
        ] {
            assert_eq!(
                over(&page, (500, 900), to, millis),
                Meaning::Turn { forward: true },
                "{to:?} {millis}"
            );
        }
        assert_eq!(
            over(&page, (500, 200), (500, 900), 250),
            Meaning::Turn { forward: false }
        );
        assert_eq!(over(&page, (500, 900), (200, 600), 900), Meaning::Nothing);
    }

    #[test]
    fn a_tap_that_slips_a_little_turns_no_page_that_follows_the_finger() {
        // Fifty pixels in 300 ms is a flick anywhere else.
        for to in [(500, 650), (500, 750), (450, 700)] {
            assert_eq!(flick(&follows(), (500, 700), to), Meaning::Touch, "{to:?}");
            assert_ne!(
                flick(&web("zoom-more"), (500, 700), to),
                Meaning::Touch,
                "{to:?}"
            );
        }
    }

    #[test]
    fn a_page_that_does_not_say_so_turns_whole_screens_however_slowly_it_is_drawn() {
        let not_a_browser = tiles().with_page_turns(PREVIOUS, NEXT).with_pinch_zoom(
            ActionId::from_name(PageTurns::ZOOM_IN_AND_DRAG),
            ActionId(41),
        );
        for screen in [page(), web("zoom-more"), not_a_browser] {
            assert!(!screen.follows_a_drag());
            for millis in [0, 300, 4_000] {
                assert_eq!(
                    over(&screen, (500, 900), (500, 683), millis),
                    Meaning::Turn { forward: true }
                );
            }
        }
    }

    #[test]
    fn how_long_a_finger_was_on_the_glass_is_told_with_where_it_went() {
        let mut swiper = Swiper::default();
        swiper.observe(7, TouchEvent::Down { x: 500, y: 900 }, 59, 1_000);
        swiper.observe(7, TouchEvent::Move { x: 500, y: 700 }, 59, 1_200);
        let travel = swiper.observe(7, TouchEvent::Up { x: 500, y: 600 }, 59, 1_450);
        assert_eq!(travel.map(|travel| travel.millis), Some(450));
    }
}
