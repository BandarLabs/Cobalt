//! The battery running out under a session: the warning over the panel, the
//! line on the sleeping picture, and the end, where the session closes its
//! applications, lets go of every hold on sleep, and powers the reader off on
//! a screen that says why.

use super::text_field_tests::hosted;
use super::{
    chrome_for, end_for_battery, power_off_for_battery, sleeping_picture, PowerSteps, StatusSource,
    POWER_OFF_GRACE,
};
use kobo_hal::Rect;
use kobo_ui::{Chrome, Screen};
use std::cell::RefCell;
use std::time::{Duration, Instant};

const CLARA: Rect = Rect {
    x: 0,
    y: 0,
    width: 1072,
    height: 1448,
};

/// Walks a session's battery down the way the loop reads it, and returns the
/// cards it would have put up.
fn cards_on_the_way_down(readings: &[(u8, bool)]) -> Vec<String> {
    let mut watch = kobod::battery::Watch::default();
    let now = Instant::now();
    readings
        .iter()
        .filter_map(
            |(percent, charging)| match watch.observe(*percent, *charging, now) {
                Some(kobod::battery::Call::Warn(percent)) => {
                    let card = kobod::battery::card(percent);
                    Some(format!("{}: {}", card.heading, card.line))
                }
                _ => None,
            },
        )
        .collect()
}

#[test]
fn the_ten_percent_card_shows_once_in_a_session_and_again_at_five_percent() {
    let readings: Vec<(u8, bool)> = (4..=12)
        .rev()
        .flat_map(|percent| [(percent, false); 3])
        .collect();
    assert_eq!(
        cards_on_the_way_down(&readings),
        [
            "Battery 10%: Charge your Kobo soon.",
            "Battery 5%: Charge your Kobo now."
        ]
    );
}

#[test]
fn charging_clears_the_warnings_and_unplugging_low_warns_again() {
    assert_eq!(
        cards_on_the_way_down(&[(10, false), (9, true), (9, false), (9, false)]),
        [
            "Battery 10%: Charge your Kobo soon.",
            "Battery 9%: Charge your Kobo soon."
        ]
    );
}

#[test]
fn the_battery_card_stands_over_a_book_where_news_does_not() {
    let mut status = StatusSource::new();
    let reading = Screen::new(1, Vec::new()).with_reading(true);
    status.notice = Some(kobod::battery::card(10));
    status.battery_card = true;
    let chrome = chrome_for(&reading, false, &mut status, kobo_ui::Appearance::Grey);
    assert_eq!(chrome.notice, Some(kobod::battery::card(10)));
    status.battery_card = false;
    let chrome = chrome_for(&reading, false, &mut status, kobo_ui::Appearance::Grey);
    assert!(chrome.notice.is_none(), "news went over a book");
}

#[test]
fn an_empty_battery_closes_every_application_and_ends_the_hold_that_kept_it_awake() {
    let (frame, _frame_client, frame_root) = hosted("frame");
    let (launcher, _launcher_client, launcher_root) = hosted("launcher");
    let mut apps = vec![launcher, frame];
    let mut holds = kobod::awake::Holds::default();
    let now = Instant::now();
    assert_eq!(
        holds.confirm("frame", 960, now),
        Some(Duration::from_secs(960))
    );
    let summary = end_for_battery(&mut apps, &mut holds, &[], 3);
    assert!(apps.is_empty(), "an application was left running");
    assert!(!holds.holds("frame", now));
    assert_eq!(
        holds.ask("frame", 960, now),
        kobod::awake::Ask::Confirm,
        "the hold outlived the session"
    );
    assert!(summary.starts_with("the battery was at 3% and not charging"));
    assert!(summary.contains("frame closed after 0 screens"));
    assert!(summary.contains("launcher closed after 0 screens"));
    let _ = std::fs::remove_dir_all(frame_root);
    let _ = std::fs::remove_dir_all(launcher_root);
}

/// The line under the title as the panel lays it out at `scale`.
fn empty_line_at(metrics: kobo_ui::DisplayMetrics, scale: kobo_ui::TextScale) -> Vec<String> {
    kobo_ui::with_text_scale(scale, || {
        let metrics = kobo_ui::DisplayMetrics {
            text_scale: scale,
            ..metrics
        };
        let screen = kobod::battery::empty_screen(&metrics);
        assert!(format!("{screen:?}").contains("Battery"), "no battery mark");
        let layout = screen.layout_with(&metrics, &Chrome::with_back(false));
        let title = layout
            .nodes
            .iter()
            .find(|node| node.kind == kobo_ui::LayoutKind::SplashTitle)
            .expect("a title");
        assert_eq!(title.text_lines.join(" "), "Battery empty");
        layout
            .nodes
            .iter()
            .find(|node| node.kind == kobo_ui::LayoutKind::SplashText)
            .expect("a line under the title")
            .text_lines
            .clone()
    })
}

#[test]
fn the_empty_battery_screen_says_what_to_do_on_one_line_at_the_usual_size() {
    let _ = kobo_text::install(kobo_ui::CLARA_BW_METRICS);
    assert_eq!(
        empty_line_at(kobo_ui::CLARA_BW_METRICS, kobo_ui::TextScale::Default),
        ["Charge your Kobo, then turn it on."]
    );
}

#[test]
fn the_empty_battery_line_never_leaves_a_word_alone_at_any_text_size_or_panel() {
    let _ = kobo_text::install(kobo_ui::CLARA_BW_METRICS);
    let panels = [(1072, 1448, 300), (758, 1024, 212), (1264, 1680, 300)];
    for (width, height, pixels_per_inch) in panels {
        let metrics = kobo_ui::DisplayMetrics::for_panel(
            width,
            height,
            pixels_per_inch,
            kobo_ui::TextScale::Default,
        );
        for scale in kobo_ui::TextScale::STEPS {
            let lines = empty_line_at(metrics, scale);
            assert!(
                lines == ["Charge your Kobo, then turn it on."]
                    || lines == ["Charge your Kobo,", "then turn it on."],
                "{width}x{height} at {scale:?}: {lines:?}"
            );
        }
    }
}

/// Records the steps of a power off instead of taking them.
#[derive(Default)]
struct Recorded {
    steps: RefCell<Vec<String>>,
    refuse_shutdown: bool,
}

impl PowerSteps for Recorded {
    fn sync(&self) -> Result<(), String> {
        self.steps.borrow_mut().push("sync".into());
        Ok(())
    }

    fn clear_wake_alarm(&self) {
        self.steps.borrow_mut().push("clear the wake alarm".into());
    }

    fn power_off(&self, forced: bool) -> Result<(), String> {
        self.steps.borrow_mut().push(
            if forced {
                "power off, forced"
            } else {
                "power off"
            }
            .into(),
        );
        if self.refuse_shutdown && !forced {
            Err("no poweroff command".into())
        } else {
            Ok(())
        }
    }

    fn wait(&self, span: Duration) {
        assert_eq!(span, POWER_OFF_GRACE);
        self.steps.borrow_mut().push("wait".into());
    }
}

#[test]
fn powering_off_syncs_first_asks_the_system_and_forces_it_only_if_the_reader_is_still_up() {
    let steps = Recorded::default();
    assert!(
        power_off_for_battery(&steps).is_err(),
        "a reader that stayed up said it was off"
    );
    assert_eq!(
        *steps.steps.borrow(),
        [
            "clear the wake alarm",
            "sync",
            "power off",
            "wait",
            "sync",
            "power off, forced",
            "wait"
        ]
    );
}

#[test]
fn a_shutdown_that_cannot_be_asked_for_is_forced_at_once_after_a_second_sync() {
    let steps = Recorded {
        refuse_shutdown: true,
        ..Recorded::default()
    };
    let error = power_off_for_battery(&steps).expect_err("still running");
    assert!(error.contains("no poweroff command"));
    assert_eq!(
        *steps.steps.borrow(),
        [
            "clear the wake alarm",
            "sync",
            "power off",
            "sync",
            "power off, forced",
            "wait"
        ]
    );
}

#[test]
fn the_sleeping_picture_gets_the_battery_line_only_when_low_and_off_the_charger() {
    let battery = |percent, charging| Some(kobo_hal::battery::Battery { percent, charging });
    let plain = sleeping_picture(CLARA, false, battery(50, false));
    let low = sleeping_picture(CLARA, false, battery(8, false));
    let charging = sleeping_picture(CLARA, false, battery(8, true));
    let no_gauge = sleeping_picture(CLARA, false, None);
    assert_ne!(plain.pixels, low.pixels, "the low line was not drawn");
    assert_eq!(
        plain.pixels, charging.pixels,
        "a charging reader was told to charge"
    );
    assert_eq!(plain.pixels, no_gauge.pixels);
    assert_ne!(
        sleeping_picture(CLARA, false, battery(10, false)).pixels,
        plain.pixels,
        "the line is missing at the threshold itself"
    );
    assert_eq!(
        sleeping_picture(CLARA, false, battery(11, false)).pixels,
        plain.pixels
    );
}
