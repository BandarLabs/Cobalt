//! The battery running out under a session: the warning over the panel, the
//! line on the sleeping picture, and the end, where the session asks its
//! applications to save, closes them, lets go of every hold on sleep, and
//! powers the reader off on a screen that says why.

use super::text_field_tests::hosted;
use super::{
    chrome_for, end_for_battery, keeps_its_own_screen, noted_screen, power_off_for_battery,
    sleeping_picture, Event, PowerSteps, StatusSource, BATTERY_SAVE_GRACE, POWER_OFF_GRACE,
};
use kobo_hal::Rect;
use kobo_protocol::{Frame, Message, StoreRequest, StoreResult};
use kobo_ui::{Chrome, Screen};
use std::cell::RefCell;
use std::sync::mpsc;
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
    // Nothing can answer on a channel whose sending end is already gone, so
    // the question to save is asked and the closing follows at once.
    let (_, events) = mpsc::channel::<Event>();
    let summary = end_for_battery(&mut apps, &mut holds, &events, 4, &[], 3);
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

/// Plays an application that keeps its words in memory and writes them only
/// when it is asked to save, the way Draft holds the half of a word it has
/// not finished. Its frames reach the session the way a real one's do, on
/// the channel the session reads, and its answer comes only once the store
/// has said the write landed.
fn saves_only_when_asked(
    mut client: std::os::unix::net::UnixStream,
    id: u64,
    events: mpsc::Sender<Event>,
    words: &'static str,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let send = |request_id, message| {
            let frame = Frame {
                version: kobo_protocol::TEXT_ENTRY_VERSION,
                request_id,
                message,
            };
            let _ = events.send(Event::App(id, Box::new(frame)));
        };
        let Ok(asked) = kobo_protocol::read_from(&mut client) else {
            return;
        };
        let Message::PrepareSuspend { generation } = asked.message else {
            return;
        };
        send(
            7,
            Message::StoreRequest(StoreRequest::Save {
                key: "page".into(),
                value: words.as_bytes().to_vec(),
            }),
        );
        let Ok(stored) = kobo_protocol::read_from(&mut client) else {
            return;
        };
        if matches!(
            stored.message,
            Message::StoreResult(StoreResult::Saved { .. })
        ) {
            send(
                0,
                Message::SuspendReady {
                    generation,
                    ready: true,
                },
            );
        }
    })
}

/// What the application's own store holds under `page`, read from the disk
/// after the session has let it go.
fn stored_page(root: &std::path::Path) -> Option<Vec<u8>> {
    let store = kobo_policy::store::Store::new(root.join("state"));
    match store.handle(&StoreRequest::Load { key: "page".into() }) {
        StoreResult::Loaded { value, .. } => value,
        other => panic!("the store did not answer a load: {other:?}"),
    }
}

#[test]
fn an_application_that_saves_only_when_asked_has_its_words_on_disk_before_the_power_off() {
    let (draft, client, root) = hosted("draft");
    let (sender, events) = mpsc::channel();
    let application = saves_only_when_asked(client, draft.id, sender, "Yesterday afternoon");
    let mut apps = vec![draft];
    let mut holds = kobod::awake::Holds::default();
    let started = Instant::now();
    let summary = end_for_battery(&mut apps, &mut holds, &events, 4, &[], 3);
    let took = started.elapsed();
    application.join().expect("the application stand-in");
    assert!(apps.is_empty(), "an application was left running");
    assert_eq!(
        stored_page(&root).as_deref(),
        Some(&b"Yesterday afternoon"[..]),
        "the words held in memory were lost"
    );
    assert!(
        took < BATTERY_SAVE_GRACE,
        "the session waited out the deadline for an application that had answered: {took:?}"
    );
    assert!(!summary.contains("deadline"), "{summary}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_application_that_never_answers_holds_the_power_off_only_until_the_deadline() {
    let (draft, draft_client, draft_root) = hosted("draft");
    let (mut silent, _silent_client, silent_root) = hosted("frame");
    silent.id = 2;
    // The session holds a sender of its own for as long as it runs, so the
    // channel stays open after the application that answered has gone.
    let (sender, events) = mpsc::channel();
    let application = saves_only_when_asked(
        draft_client,
        draft.id,
        sender.clone(),
        "Yesterday afternoon",
    );
    let mut apps = vec![draft, silent];
    let mut holds = kobod::awake::Holds::default();
    let started = Instant::now();
    let summary = end_for_battery(&mut apps, &mut holds, &events, 4, &[], 3);
    let took = started.elapsed();
    application.join().expect("the application stand-in");
    assert!(apps.is_empty(), "an application was left running");
    assert!(
        took >= BATTERY_SAVE_GRACE,
        "the silent application was not given the whole interval: {took:?}"
    );
    assert!(
        took < BATTERY_SAVE_GRACE + Duration::from_secs(2),
        "the silent application held the power off past the deadline: {took:?}"
    );
    assert_eq!(
        stored_page(&draft_root).as_deref(),
        Some(&b"Yesterday afternoon"[..]),
        "the application that answered lost its words to the one that did not"
    );
    assert!(
        summary.contains("frame had not saved by the deadline"),
        "{summary}"
    );
    let _ = std::fs::remove_dir_all(draft_root);
    let _ = std::fs::remove_dir_all(silent_root);
}

#[test]
fn the_battery_line_goes_over_a_screen_the_application_kept_only_when_it_has_one() {
    let battery = |percent, charging| Some(kobo_hal::battery::Battery { percent, charging });
    let kept = kobo_ui::Surface::new(
        usize::try_from(CLARA.width).unwrap_or(0),
        usize::try_from(CLARA.height).unwrap_or(0),
    );
    assert!(
        noted_screen(&kept, battery(50, false)).is_none(),
        "a full battery drew over an application's screen"
    );
    assert!(
        noted_screen(&kept, battery(8, true)).is_none(),
        "a reader on the charger was told to charge"
    );
    assert!(noted_screen(&kept, None).is_none());
    let (noted, damage) = noted_screen(&kept, battery(8, false)).expect("the line at 8%");
    assert_eq!(
        damage,
        kobo_ui::Rect {
            x: 0,
            y: damage.y,
            width: i32::try_from(CLARA.width).unwrap_or(0),
            height: damage.height,
        },
        "the line is not a band across the panel"
    );
    assert!(damage.y > 0 && damage.y + damage.height == i32::try_from(CLARA.height).unwrap_or(0));
    // Only the band is refreshed: everything above it is the application's own
    // picture, which is already on the panel and is not written again.
    let above = usize::try_from(damage.y)
        .unwrap_or(0)
        .saturating_mul(kept.width);
    assert_eq!(
        noted.pixels[..above],
        kept.pixels[..above],
        "the screen above the band was redrawn"
    );
    assert_ne!(
        noted.pixels[above..],
        kept.pixels[above..],
        "the band was not drawn"
    );
}

#[test]
fn an_application_keeps_its_screen_only_in_the_attempt_it_marked_and_never_over_the_owners() {
    assert!(keeps_its_own_screen(Some(4), 4, false));
    assert!(
        !keeps_its_own_screen(Some(3), 4, false),
        "a frame from an attempt that has ended kept the screen"
    );
    assert!(!keeps_its_own_screen(None, 4, false));
    assert!(
        !keeps_its_own_screen(Some(4), 4, true),
        "the application's screen won over the picture the owner chose"
    );
}
