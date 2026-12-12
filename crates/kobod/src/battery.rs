//! What the runtime says, and does, as the battery runs out.
//!
//! Cobalt runs in place of the stock reader, so the stock reader's warnings
//! and its own shutdown at an empty battery never run while a session is up.
//! Without these the battery simply stopped: a Clara BW held awake by a photo
//! frame went flat with the last photo on the panel, which E Ink keeps with no
//! power at all, and the power button then did nothing. From the owner's
//! chair it looked bricked. So the runtime warns twice on the way down, and at
//! the bottom it ends the session itself, while there is still charge to do
//! it cleanly, and leaves a screen that says why the reader will not wake.
//!
//! Shared by the device runtime and the simulator, so a route that sets the
//! simulator's battery sees exactly what the panel would.

use kobo_ui::{Chrome, DisplayMetrics, Glyph, LayoutKind, Node, NodeId, NoticeCard, Screen};
use std::time::{Duration, Instant};

/// The first warning, on battery alone. Ten percent is where the stock
/// reader's own warning comes, so an owner used to that one is warned at the
/// point they expect; on the Clara BW it is still an evening of reading, and
/// well under an hour of a reader held awake.
pub const LOW: u8 = 10;

/// The second and last warning before the end.
pub const VERY_LOW: u8 = 5;

/// At or under this, on battery alone, the session ends and the reader is
/// powered off.
///
/// The Clara BW that ran flat on 2026-12-12 stopped somewhere around one
/// percent, and the gauge moves fastest at the bottom: the last points are
/// counted against a cell whose voltage is falling away, so the reading is
/// at its least exact just where it matters. Ending the session takes some
/// seconds of work of its own, the applications saving and the radios being
/// let go, and a power off that the battery cuts short is the very thing
/// this exists to prevent. Three leaves two points of margin over where the
/// reader was seen to die, which covers the gauge's error there, and costs the
/// owner only the last few minutes a reader would have run.
pub const EMPTY: u8 = 3;

/// How long an empty reading has to stand before the session is ended on it.
///
/// A gauge read in the first second after a wake can still hold the value it
/// had before the sleep, and one passing reading is not worth powering a
/// reader off for. Long enough for the band's reading to be taken again a
/// few times, short enough to cost nothing at the bottom of the battery.
pub const EMPTY_STANDS_FOR: Duration = Duration::from_secs(6);

/// What a battery reading calls for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Call {
    /// Warn the owner, at this percentage.
    Warn(u8),
    /// The battery is empty: end the session and power the reader off.
    Empty,
}

/// What the battery has already been said to have done this session.
///
/// Each warning is given once on the way down. The battery wobbles a point
/// either side of a line as the load changes, and a warning repeated every
/// time it crossed back would be a card every few minutes for the rest of the
/// charge. A charger clears them, so a reader unplugged again before it got
/// far is warned again on the way back down.
#[derive(Debug, Default)]
pub struct Watch {
    /// The lowest line warned at, [`LOW`] or [`VERY_LOW`].
    warned: Option<u8>,
    /// When the battery was first read at or under [`EMPTY`], unbroken since.
    empty_since: Option<Instant>,
}

impl Watch {
    /// Takes one reading of the battery at `now`, and says what it calls for.
    ///
    /// A session that starts below a line is warned once, at the lower line
    /// it is under, not once for each line already passed. One that starts
    /// at or under [`EMPTY`] is not warned at all: it is ended a few seconds
    /// later, and the screen it ends on says more than a card would.
    pub fn observe(&mut self, percent: u8, charging: bool, now: Instant) -> Option<Call> {
        if charging {
            self.warned = None;
            self.empty_since = None;
            return None;
        }
        if percent <= EMPTY {
            let since = *self.empty_since.get_or_insert(now);
            return (now.saturating_duration_since(since) >= EMPTY_STANDS_FOR)
                .then_some(Call::Empty);
        }
        self.empty_since = None;
        let line = if percent <= VERY_LOW {
            VERY_LOW
        } else if percent <= LOW {
            LOW
        } else {
            return None;
        };
        if self.warned.is_some_and(|warned| warned <= line) {
            return None;
        }
        self.warned = Some(line);
        Some(Call::Warn(percent))
    }
}

/// The card a warning puts over whatever is on the panel.
#[must_use]
pub fn card(percent: u8) -> NoticeCard {
    NoticeCard {
        glyph: Glyph::Battery,
        heading: format!("Battery {percent}%"),
        line: if percent <= VERY_LOW {
            "Charge your Kobo now."
        } else {
            "Charge your Kobo soon."
        }
        .to_owned(),
    }
}

/// The line the sleeping picture carries under its word, when the reader
/// goes to sleep low on battery and not charging.
///
/// A reader asleep keeps its picture for days, and one that runs flat asleep
/// keeps it for good. With this on it, a reader that will not wake says why.
#[must_use]
pub fn sleep_note(percent: u8, charging: bool) -> Option<String> {
    (!charging && percent <= LOW).then(|| format!("Battery {percent}%. Charge your Kobo soon."))
}

/// The title of the screen a reader powers off on when its battery is empty.
pub const EMPTY_TITLE: &str = "Battery empty";

/// The line under it, which is what to do: the reader does not come back by
/// itself once charged, and an owner who sees a still screen on a charger
/// will otherwise wait for it to.
pub const EMPTY_LINE: &str = "Charge your Kobo, then turn it on.";

/// The same line set as two, broken after the comma, for a panel and a text
/// size where it does not fit on one. Left to wrap where it ran out of room,
/// it stranded a word or two on a line of their own under the rest.
pub const EMPTY_LINES: &str = "Charge your Kobo,\nthen turn it on.";

/// The screen a reader powers off on when its battery is empty, laid out for
/// `metrics`.
///
/// The same kind of screen as the notice before a restart, a mark, a title
/// and one line, because it is the same kind of moment: the last thing the
/// runtime draws, left on the panel after the runtime has gone. The line is
/// one line where it fits, which it does at the usual text sizes on every
/// supported panel, and two even halves where it does not. Whether it fits
/// is asked of the layout itself, so the answer is the one the panel draws.
#[must_use]
pub fn empty_screen(metrics: &DisplayMetrics) -> Screen {
    let one = splash(EMPTY_LINE);
    let wraps = one
        .layout_with(metrics, &Chrome::with_back(false))
        .nodes
        .iter()
        .any(|node| node.kind == LayoutKind::SplashText && node.text_lines.len() > 1);
    if wraps {
        splash(EMPTY_LINES)
    } else {
        one
    }
}

fn splash(line: &str) -> Screen {
    Screen::new(
        0,
        vec![Node::Splash {
            id: NodeId(1),
            glyph: Some(Glyph::Battery),
            title: EMPTY_TITLE.to_owned(),
            summary: line.to_owned(),
        }],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_warning_comes_once_at_ten_percent_however_long_it_stays_there() {
        let mut watch = Watch::default();
        let now = Instant::now();
        assert_eq!(watch.observe(11, false, now), None);
        assert_eq!(watch.observe(10, false, now), Some(Call::Warn(10)));
        assert_eq!(watch.observe(10, false, now), None);
        assert_eq!(watch.observe(9, false, now), None);
        assert_eq!(watch.observe(6, false, now), None);
    }

    #[test]
    fn a_second_warning_comes_at_five_percent_and_then_no_more() {
        let mut watch = Watch::default();
        let now = Instant::now();
        let _ = watch.observe(10, false, now);
        assert_eq!(watch.observe(5, false, now), Some(Call::Warn(5)));
        assert_eq!(watch.observe(4, false, now), None);
        assert_eq!(watch.observe(5, false, now), None);
    }

    #[test]
    fn a_battery_wobbling_across_a_line_is_not_warned_twice() {
        let mut watch = Watch::default();
        let now = Instant::now();
        assert_eq!(watch.observe(10, false, now), Some(Call::Warn(10)));
        assert_eq!(watch.observe(11, false, now), None);
        assert_eq!(watch.observe(10, false, now), None);
    }

    #[test]
    fn a_session_that_starts_low_is_warned_once_at_the_line_it_is_under() {
        let mut watch = Watch::default();
        let now = Instant::now();
        assert_eq!(watch.observe(4, false, now), Some(Call::Warn(4)));
        assert_eq!(watch.observe(4, false, now), None);
    }

    #[test]
    fn charging_clears_the_warnings_so_unplugging_low_warns_again() {
        let mut watch = Watch::default();
        let now = Instant::now();
        let _ = watch.observe(10, false, now);
        let _ = watch.observe(5, false, now);
        assert_eq!(watch.observe(6, true, now), None);
        assert_eq!(watch.observe(7, false, now), Some(Call::Warn(7)));
        assert_eq!(watch.observe(5, false, now), Some(Call::Warn(5)));
    }

    #[test]
    fn nothing_is_said_on_a_charger_however_low_the_battery() {
        let mut watch = Watch::default();
        let now = Instant::now();
        assert_eq!(watch.observe(8, true, now), None);
        assert_eq!(watch.observe(1, true, now + EMPTY_STANDS_FOR * 2), None);
    }

    #[test]
    fn the_battery_is_empty_only_once_a_reading_at_three_percent_has_stood() {
        let mut watch = Watch::default();
        let now = Instant::now();
        assert_eq!(watch.observe(4, false, now), Some(Call::Warn(4)));
        assert_eq!(watch.observe(3, false, now), None);
        assert_eq!(
            watch.observe(3, false, now + (EMPTY_STANDS_FOR - Duration::from_secs(1))),
            None
        );
        assert_eq!(
            watch.observe(2, false, now + EMPTY_STANDS_FOR),
            Some(Call::Empty)
        );
    }

    #[test]
    fn a_reading_that_climbs_back_or_a_charger_starts_the_empty_wait_again() {
        let mut watch = Watch::default();
        let now = Instant::now();
        let _ = watch.observe(3, false, now);
        let _ = watch.observe(4, false, now + Duration::from_secs(5));
        assert_eq!(watch.observe(3, false, now + EMPTY_STANDS_FOR), None);
        let _ = watch.observe(3, true, now + EMPTY_STANDS_FOR);
        assert_eq!(watch.observe(3, false, now + EMPTY_STANDS_FOR * 2), None);
        assert_eq!(
            watch.observe(3, false, now + EMPTY_STANDS_FOR * 3),
            Some(Call::Empty)
        );
    }

    #[test]
    fn the_card_names_the_battery_and_says_what_to_do() {
        let first = card(10);
        assert_eq!(first.glyph, Glyph::Battery);
        assert_eq!(first.heading, "Battery 10%");
        assert_eq!(first.line, "Charge your Kobo soon.");
        assert_eq!(card(5).line, "Charge your Kobo now.");
    }

    #[test]
    fn the_sleeping_picture_carries_the_line_only_low_and_off_the_charger() {
        assert_eq!(
            sleep_note(9, false).as_deref(),
            Some("Battery 9%. Charge your Kobo soon.")
        );
        assert_eq!(sleep_note(11, false), None);
        assert_eq!(sleep_note(9, true), None);
    }

    #[test]
    fn the_empty_screen_says_what_happened_and_what_to_do() {
        let drawn = format!("{:?}", empty_screen(&kobo_ui::CLARA_BW_METRICS));
        assert!(drawn.contains("Battery empty"));
        assert!(drawn.contains("Charge your Kobo"));
        assert!(drawn.contains("Battery"));
    }
}
