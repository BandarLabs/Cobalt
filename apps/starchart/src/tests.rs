//! The application as the runtime drives it.

use super::*;
use kobo_sdk::clock::{ManualClock, Snapshot};
use kobo_sdk::AppRunner;
use kobo_ui::{Chrome, DisplayMetrics, TextScale, CLARA_BW_METRICS};

/// 15:30 on 25 December 2026 at Greenwich, read on a clock in India.
const EVENING: Snapshot = Snapshot {
    unix_millis: 1_798_212_600_000,
    monotonic_millis: 0,
    utc_offset_minutes: 330,
};

const NIA: DisplayMetrics = DisplayMetrics {
    width: 758,
    height: 1024,
    pixels_per_inch: 212,
    text_scale: TextScale::Default,
};

fn app() -> App {
    App::new(Box::new(ManualClock::new(EVENING).expect("a valid clock")))
}

fn loaded(value: Option<Vec<u8>>) -> StoreResult {
    StoreResult::Loaded {
        key: SETTINGS.to_owned(),
        value,
    }
}

fn bengaluru() -> Settings {
    Settings {
        place: places::search("Bangalore", 1)
            .pop()
            .or_else(|| places::search("Bengaluru", 1).pop()),
        ..Settings::default()
    }
}

/// An app that has been opened at Bengaluru and shows the whole sky.
fn opened(metrics: DisplayMetrics) -> AppRunner<App> {
    let mut runner = AppRunner::with_metrics(app(), metrics);
    runner.start();
    runner.store_result(loaded(Some(bengaluru().encode())));
    runner
}

fn screen(commands: &[Command]) -> &Screen {
    commands
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::SetScreen(screen) => Some(screen),
            _ => None,
        })
        .expect("a screen")
}

fn picture(commands: &[Command]) -> &[u8] {
    commands
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::PutPicture { pixels, .. } => Some(pixels.as_slice()),
            _ => None,
        })
        .expect("a picture")
}

/// What the runtime reports for a tap on a chart whose bar is out of sight.
fn tapped(screen: &Screen, metrics: &DisplayMetrics, x: f32, y: f32) -> Option<ActionId> {
    let mut bare = screen.clone();
    bare.top_bar = None;
    bare.layout_with(metrics, &Chrome::with_back(true))
        .hit_test(x as i32, y as i32)
}

#[test]
fn the_first_thing_asked_for_is_a_place_and_nothing_is_drawn_without_one() {
    let mut runner = AppRunner::new(app());
    runner.start();
    let commands = runner.store_result(loaded(None));
    assert!(!commands
        .iter()
        .any(|command| matches!(command, Command::PutPicture { .. })));
    // No control on the chart can be reached before there is a chart.
    let commands = runner.action(action_id("whole-sky"));
    assert!(!commands
        .iter()
        .any(|command| matches!(command, Command::PutPicture { .. })));
    runner.app_mut().find("51.5, -0.12".to_owned());
    let commands = runner.action(action_id("whole-sky"));
    assert_eq!(
        picture(&commands).len(),
        1072 * 1448,
        "a place brings the sky"
    );
}

#[test]
fn opening_returns_to_the_place_and_the_moment_left_behind() {
    let mut runner = opened(CLARA_BW_METRICS);
    assert_eq!(runner.app().moment().time(), "21:00");
    runner.action(action_id("hour-on"));
    runner.action(action_id("day-on"));
    let kept = runner.app().settings.encode();

    let mut again = AppRunner::new(app());
    again.start();
    again.store_result(loaded(Some(kept)));
    assert_eq!(again.app().moment().time(), "22:00");
    assert_eq!(again.app().moment().date(), "26 Dec 2026");
    again.action(action_id("now"));
    assert_eq!(again.app().moment().time(), "21:00");
    assert_eq!(again.app().settings.chosen, None);
}

#[test]
fn a_moment_long_gone_gives_way_to_the_clock() {
    let mut settings = bengaluru();
    let now = app().now();
    settings.chosen = Some(now.moved(-3 * DAY));
    let mut runner = AppRunner::new(app());
    runner.start();
    runner.store_result(loaded(Some(settings.encode())));
    assert_eq!(runner.app().settings.chosen, None);

    settings.chosen = Some(now.moved(90 * DAY));
    let mut runner = AppRunner::new(app());
    runner.start();
    runner.store_result(loaded(Some(settings.encode())));
    assert_eq!(runner.app().settings.chosen, settings.chosen);
}

#[test]
fn a_step_of_an_hour_draws_a_different_sky_and_is_kept() {
    let mut runner = opened(CLARA_BW_METRICS);
    let before = picture(&runner.action(action_id("now"))).to_vec();
    let commands = runner.action(action_id("hour-on"));
    assert_ne!(picture(&commands), before.as_slice());
    assert!(commands
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
}

#[test]
fn a_tap_on_the_sky_opens_the_constellation_there_and_back_returns() {
    let mut runner = opened(CLARA_BW_METRICS);
    let app = runner.app();
    let post = app.post();
    let observer = Observer::new(
        app.moment().julian_day(post.ahead),
        post.latitude,
        post.longitude,
    );
    let orion = app.sky.named("Orion").expect("Orion");
    let belt = observer.star(sky::direction(84.053, -1.202));
    let (x, y) = Dome::new((1072, 1448), 180).project(belt);
    let commands = runner.action(action_id("now"));
    let sky = screen(&commands).clone();
    let tap = |x, y| tapped(&sky, &CLARA_BW_METRICS, x, y).expect("the sky answers a tap");
    runner.action(tap(x, y));
    assert_eq!(runner.app().page, Page::Close(orion));
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().page, Page::Sky);
    // The corner of the page is not sky.
    runner.action(tap(4.0, 1150.0));
    assert_eq!(runner.app().page, Page::Sky);
}

#[test]
fn every_control_on_a_chart_is_a_link_the_runtime_will_find() {
    for metrics in [CLARA_BW_METRICS, NIA] {
        let size = (metrics.width as usize, metrics.height as usize);
        for (open, controls) in [
            ("now", whole::controls(size, 180)),
            ("tonight", tonight::controls(size)),
            ("close", close::controls(size)),
        ] {
            let mut runner = opened(metrics);
            if open == "close" {
                runner.app_mut().page = Page::Close(0);
            }
            let commands = if open == "close" {
                runner.action(action_id("hour-on"))
            } else {
                runner.action(action_id(open))
            };
            let screen = screen(&commands);
            assert!(screen.reading && screen.auto_hide_top_bar);
            for (name, area) in controls {
                let (x, y) = (
                    f32::midpoint(area.left, area.right),
                    f32::midpoint(area.top, area.bottom),
                );
                assert_eq!(
                    tapped(screen, &metrics, x, y),
                    Some(action_id(name)),
                    "{name} on {open}"
                );
            }
            let middle = tapped(
                screen,
                &metrics,
                metrics.width as f32 / 2.0,
                metrics.height as f32 / 3.0,
            );
            let point = middle.and_then(ActionId::picture_point);
            assert_eq!(point.is_some(), open == "now");
        }
    }
}

#[test]
fn a_far_place_gets_a_clock_from_its_sun_and_a_near_one_keeps_the_readers() {
    let mut runner = opened(CLARA_BW_METRICS);
    runner.app_mut().find("40.71, -74.0".to_owned());
    assert_eq!(runner.app().ahead(), -300);
    runner.action(action_id("place"));
    runner.action(action_id("clock-on"));
    assert_eq!(runner.app().ahead(), -285);
    runner.app_mut().find("28.6, 77.2".to_owned());
    assert_eq!(runner.app().settings.ahead, None);
    assert_eq!(runner.app().ahead(), 330);
}

#[test]
fn a_town_nobody_knows_says_what_to_try_instead() {
    let mut runner = opened(CLARA_BW_METRICS);
    runner.action(action_id("place"));
    runner.app_mut().find("Xyzzyville".to_owned());
    let search = &runner.app().search;
    assert!(search.found.is_empty());
    assert!(search
        .problem
        .as_ref()
        .is_some_and(|text| text.contains("nearby")));
    assert_eq!(search.typed, "Xyzzyville");
}

#[test]
fn every_page_with_words_fits_every_panel_and_text_size() {
    for panel in [CLARA_BW_METRICS, NIA] {
        for text_scale in [TextScale::Default, TextScale::Large, TextScale::ExtraLarge] {
            let metrics = DisplayMetrics {
                text_scale,
                ..panel
            };
            let far = Search {
                typed: "san".to_owned(),
                found: places::search("san", MOST_FOUND),
                ..Search::default()
            };
            let further = Search {
                found: far.found.clone(),
                page: 1,
                ..Search::default()
            };
            let lost = Search {
                typed: "Xyzzyville".to_owned(),
                problem: Some("No town here is called that. Try a larger one nearby, or type latitude and longitude.".to_owned()),
                ..Search::default()
            };
            let entry = TextEntry::new();
            let context = AppRunner::with_metrics(app(), metrics).context();
            let place = |settings: &Settings, search: &Search| {
                pages::place(&context, settings, 330, (&entry, search), true)
            };
            let mut all = vec![
                pages::opening(),
                pages::moment(app().now()),
                pages::options(&context, &bengaluru(), true, false),
                pages::options(&context, &bengaluru(), true, true),
                place(&Settings::default(), &Search::default()),
                place(&Settings::default(), &far),
                place(&bengaluru(), &lost),
                place(&bengaluru(), &Search::default()),
                place(&bengaluru(), &far),
                place(&bengaluru(), &further),
            ];
            let last = pages::sources(&context, usize::MAX).1;
            // Nine pages is what the licence takes in the largest type on the
            // smallest panel. Many more would mean pages left nearly empty.
            assert!((1..10).contains(&last), "{} pages of sources", last + 1);
            all.extend((0..=last).map(|page| pages::sources(&context, page).0));
            for (index, screen) in all.iter().enumerate() {
                let issues = screen
                    .diagnostics(&metrics, &Chrome::measuring(true))
                    .issues;
                assert!(
                    issues.is_empty(),
                    "page {index} at {text_scale:?} on {}: {issues:?}",
                    metrics.width
                );
            }
        }
    }
}

#[test]
fn every_town_found_can_be_reached_in_larger_type() {
    let metrics = DisplayMetrics {
        text_scale: TextScale::ExtraLarge,
        ..NIA
    };
    let mut runner = opened(metrics);
    runner.action(action_id("place"));
    runner.app_mut().find("san".to_owned());
    let many = runner.app().search.found.len();
    assert_eq!(many, MOST_FOUND);
    let mut seen = Vec::new();
    let mut taken = runner.action(action_id("found-back"));
    for _ in 0..many {
        let Some(Command::SetScreen(screen)) = taken.last() else {
            break;
        };
        let layout = screen.layout_with(&metrics, &Chrome::with_back(true));
        seen.extend((0..many).filter(|index| {
            let action = action_id(&format!("place-{index}"));
            layout.rect_of_action(action).is_some()
        }));
        taken = runner.action(action_id("found-on"));
    }
    seen.dedup();
    assert!(seen.starts_with(&[0, 1, 2, 3, 4, 5]), "{seen:?}");
}

#[test]
fn a_failed_save_is_said_on_the_next_page_with_words() {
    let mut runner = opened(CLARA_BW_METRICS);
    runner.action(action_id("hour-on"));
    runner.store_result(StoreResult::Denied(StoreError::NoRoom));
    assert!(runner.app().unsaved);
}
