//! The app as its players meet it: taps in, screens and saves out.

use super::*;
use face::{Kind, Layout};
use keep::Pace;
use kobo_sdk::{
    AppRunner, Chrome, Command, DisplayMetrics, Lifecycle, Screen, StoreRequest, TextScale,
};
use kobo_ui::Node;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Friday 25 December 2026, 20:00 UTC, when the clock has run for a second.
const EVENING: u64 = 1_798_156_800_000 + 20 * 3_600_000;
const SECOND: u64 = 1_000;

#[derive(Clone)]
struct Fake(Arc<AtomicU64>);

impl Moments for Fake {
    fn ticks(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }

    fn wall(&self) -> Option<Snapshot> {
        Some(Snapshot {
            unix_millis: EVENING + self.ticks(),
            monotonic_millis: self.ticks(),
            utc_offset_minutes: 0,
        })
    }
}

struct Reader {
    runner: AppRunner<ChessClock>,
    time: Fake,
}

fn painted(commands: &[Command]) -> Option<Screen> {
    commands.iter().rev().find_map(|command| match command {
        Command::SetScreen(screen) => Some(screen.clone()),
        _ => None,
    })
}

fn saved(commands: &[Command], wanted: &str) -> Option<Vec<u8>> {
    commands.iter().rev().find_map(|command| match command {
        Command::Store(StoreRequest::Save { key, value }) if key == wanted => Some(value.clone()),
        _ => None,
    })
}

/// The last picture of the clock that was sent.
fn drawn(commands: &[Command]) -> Option<Vec<u8>> {
    commands.iter().rev().find_map(|command| match command {
        Command::PutPicture { handle, pixels, .. } if *handle == screens::FACE => {
            Some(pixels.clone())
        }
        _ => None,
    })
}

impl Reader {
    fn opened_on(
        metrics: DisplayMetrics,
        settings: Option<Vec<u8>>,
        game: Option<Vec<u8>>,
    ) -> Self {
        let time = Fake(Arc::new(AtomicU64::new(SECOND)));
        let app = ChessClock::new(Box::new(time.clone()));
        let mut runner = AppRunner::with_metrics(app, metrics);
        runner.start();
        for (key, value) in [
            (keep::SETTINGS, settings),
            (keep::GAME, game),
            (keep::GAMES, None),
        ] {
            runner.store_result(StoreResult::Loaded {
                key: key.to_owned(),
                value,
            });
        }
        Self { runner, time }
    }

    fn opened(settings: Option<Vec<u8>>, game: Option<Vec<u8>>) -> Self {
        Self::opened_on(kobo_sdk::CLARA_BW_METRICS, settings, game)
    }

    fn pass(&self, ms: u64) {
        self.time.0.fetch_add(ms, Ordering::Relaxed);
    }

    fn press(&mut self, name: &str) -> Vec<Command> {
        self.runner.action(action_id(name))
    }

    fn after(&mut self, ms: u64, name: &str) -> Vec<Command> {
        self.pass(ms);
        self.press(name)
    }

    fn back(&mut self) -> Vec<Command> {
        self.runner.action(ActionId::BACK)
    }

    fn app(&self) -> &ChessClock {
        self.runner.app()
    }

    fn left(&self, player: Player) -> u64 {
        let game = &self.app().record.as_ref().expect("a game").game;
        game.left(player, self.time.ticks()).time
    }

    /// Chooses a chess clock by how it is written and puts it on the board.
    fn set(&mut self, shorthand: &str) -> Vec<Command> {
        let at = presets::chess()
            .iter()
            .position(|clock| presets::shorthand(&clock.control) == shorthand)
            .expect("a preset");
        self.press("group-chess");
        self.press(&screens::plate_name(at));
        self.press("set")
    }

    /// Lets time pass while the sleeping tasks wake the app, each of them
    /// `late`, and answers everything that was sent.
    fn wait(&mut self, ms: u64, late: u64) -> Vec<Command> {
        let end = self.time.ticks() + ms;
        let mut sent = Vec::new();
        loop {
            let next = self.app().wakes.iter().min_by_key(|(_, due)| *due).copied();
            let Some((task, due)) = next.filter(|(_, due)| due + late <= end) else {
                break;
            };
            self.time.0.store(due + late, Ordering::Relaxed);
            sent.extend(
                self.runner
                    .task_outcome(task, TaskOutcome::Completed(Vec::new())),
            );
        }
        self.time.0.store(end, Ordering::Relaxed);
        sent
    }
}

// The clock, by way of taps.

#[test]
fn either_half_starts_white_and_each_player_ends_only_their_own_turn() {
    let mut reader = Reader::opened(None, None);
    reader.set("3+2");
    // Black's half, which is the right one.
    let commands = reader.press("side-second");
    assert!(reader.app().running());
    assert!(saved(&commands, keep::GAME).is_some());
    reader.after(4 * SECOND, "side-second");
    assert_eq!(reader.left(Player::White), 178 * SECOND, "not Black's turn");
    let commands = reader.press("side-first");
    assert!(
        saved(&commands, keep::GAME).is_some(),
        "every press is saved"
    );
    assert_eq!(reader.left(Player::White), 180 * SECOND);
    reader.pass(10 * SECOND);
    assert_eq!(reader.left(Player::White), 180 * SECOND);
    assert_eq!(reader.left(Player::Black), 172 * SECOND);
}

#[test]
fn black_starts_at_go() {
    let mut reader = Reader::opened(None, None);
    reader.press("group-go");
    reader.press("set");
    reader.press("side-first");
    let game = &reader.app().record.as_ref().expect("a game").game;
    assert_eq!(game.turn(), Player::Black);
}

#[test]
fn a_wake_that_comes_late_changes_when_a_figure_is_drawn_and_not_the_time() {
    for late in [0, 7, 90, 400] {
        let mut reader = Reader::opened(None, None);
        reader.set("5+0");
        reader.press("side-second");
        reader.wait(200 * SECOND, late);
        assert_eq!(reader.left(Player::White), 100 * SECOND, "{late}");
        reader.after(0, "side-first");
        let game = &reader.app().record.as_ref().expect("a game").game;
        assert_eq!(game.turns(), [(Player::White, 200 * SECOND)]);
    }
}

#[test]
fn every_second_is_shown_below_twenty_minutes_and_few_are_missed_when_wakes_are_late() {
    let mut reader = Reader::opened(None, None);
    reader.set("5+0");
    reader.press("side-second");
    let sent = reader.wait(120 * SECOND, 15);
    let pictures = sent
        .iter()
        .filter(|command| matches!(command, Command::PutPicture { .. }))
        .count();
    assert!((118..=121).contains(&pictures), "{pictures} pictures");
}

#[test]
fn with_plenty_of_time_the_figures_change_every_ten_seconds() {
    let mut reader = Reader::opened(None, None);
    reader.set("90+30");
    reader.press("side-second");
    let sent = reader.wait(300 * SECOND, 10);
    let pictures = sent
        .iter()
        .filter(|command| matches!(command, Command::PutPicture { .. }))
        .count();
    assert!((28..=32).contains(&pictures), "{pictures} pictures");
    assert!(reader.app().wakes.len() <= 2);
}

#[test]
fn a_time_shown_now_and_then_never_goes_up_during_a_turn() {
    let mut reader = Reader::opened(None, None);
    reader.set("90+30");
    reader.press("side-second");
    reader.after(13_700, "side-first");
    reader.after(9_100, "side-second");
    let mut last = u64::MAX;
    for _ in 0..200 {
        reader.pass(333);
        let app = reader.app();
        let game = &app.record.as_ref().expect("a game").game;
        let shown = app.shown(game, Player::White, reader.time.ticks());
        assert!(shown <= last);
        assert!(shown >= reader.left(Player::White));
        assert!(shown - reader.left(Player::White) < 10 * SECOND);
        last = shown;
    }
}

#[test]
fn a_flag_falls_by_itself_and_the_other_player_wins() {
    let mut reader = Reader::opened(None, None);
    reader.set("1+0");
    reader.press("side-second");
    reader.wait(62 * SECOND, 20);
    let record = reader.app().record.as_ref().expect("a game");
    assert!(record.game.over());
    assert_eq!(record.outcome, Outcome::Won(Player::Black));
    assert!(record.by_flag);
    let title = painted(&reader.press("side-first"));
    assert!(title.is_none(), "a tap after the end changes nothing");
    // An arbiter puts a minute on, and the result goes with the flag.
    reader.press("more");
    reader.press("correct");
    reader.press("give-white");
    let record = reader.app().record.as_ref().expect("a game");
    assert_eq!(record.outcome, Outcome::None);
    assert_eq!(record.game.fell(), None);
}

/// The figures change a moment after the time does, so a player can still see
/// a second on the clock and stop it when there is none.
#[test]
fn stopping_the_clock_as_the_flag_falls_still_settles_the_game() {
    let mut reader = Reader::opened(None, None);
    reader.set("1+0");
    reader.press("side-second");
    let commands = reader.after(61 * SECOND, "button");
    assert!(saved(&commands, keep::GAME).is_some());
    let record = reader.app().record.as_ref().expect("a game");
    assert!(record.game.over());
    assert_eq!(record.outcome, Outcome::Won(Player::Black));
    assert!(record.by_flag);
}

#[test]
fn the_way_out_stops_a_running_clock_before_it_leaves() {
    let mut reader = Reader::opened(None, None);
    reader.set("3+2");
    reader.press("side-second");
    reader.pass(5 * SECOND);
    reader.back();
    assert_eq!(reader.app().page, Page::Board);
    assert!(!reader.app().running());
    reader.pass(500 * SECOND);
    assert_eq!(reader.left(Player::White), 177 * SECOND);
    reader.back();
    assert_eq!(reader.app().page, Page::Home);
    reader.press("go-on");
    reader.press("button");
    assert!(reader.app().running());
}

#[test]
fn leaving_the_app_or_putting_the_reader_to_sleep_stops_the_clock_and_says_so() {
    for slept in [false, true] {
        let mut reader = Reader::opened(None, None);
        reader.set("3+2");
        reader.press("side-second");
        reader.pass(7 * SECOND);
        let commands = if slept {
            reader.runner.suspend()
        } else {
            reader.runner.lifecycle(Lifecycle::Background)
        };
        assert!(saved(&commands, keep::GAME).is_some());
        reader.pass(3_600 * SECOND);
        let commands = if slept {
            reader.runner.resume()
        } else {
            reader.runner.lifecycle(Lifecycle::Foreground)
        };
        assert_eq!(reader.left(Player::White), 175 * SECOND);
        let words = if slept {
            "when the reader slept"
        } else {
            "when the app was left"
        };
        let screen = painted(&commands);
        if let Some(screen) = screen {
            assert!(format!("{:?}", screen.top_bar).contains(words));
        } else {
            assert!(slept, "it was drawn before the reader slept");
        }
    }
}

#[test]
fn a_reader_that_stops_without_warning_loses_ten_seconds_at_the_most() {
    let mut reader = Reader::opened(None, None);
    reader.set("5+0");
    let mut kept = saved(&reader.press("side-second"), keep::GAME);
    for command in reader.wait(37 * SECOND, 30).chunks(1) {
        kept = saved(command, keep::GAME).or(kept);
    }
    let again = Reader::opened(None, kept);
    let app = again.app();
    assert_eq!(app.page, Page::Board);
    assert_eq!(app.stopped, Stopped::Closed);
    assert!(!app.running());
    let left = again.left(Player::White);
    assert!((263 * SECOND..=273 * SECOND).contains(&left), "{left}");
}

#[test]
fn the_reader_is_asked_to_stay_awake_before_the_first_press_and_again_each_minute() {
    let asked = |commands: &[Command]| {
        commands
            .iter()
            .filter(|command| matches!(command, Command::Device(DeviceRequest::KeepAwake { .. })))
            .count()
    };
    let mut reader = Reader::opened(None, None);
    assert_eq!(asked(&reader.set("5+0")), 1);
    assert_eq!(asked(&reader.press("side-second")), 0);
    let commands = reader.wait(185 * SECOND, 5);
    assert_eq!(asked(&commands), 3);
}

#[test]
fn an_owner_who_wants_the_reader_to_sleep_is_told_what_follows_and_not_asked_again() {
    let mut reader = Reader::opened(None, None);
    reader.set("5+0");
    let commands = reader
        .runner
        .device_result(DeviceResult::Denied(DenyReason::PolicyRejected));
    let screen = painted(&commands).expect("a new title");
    assert!(format!("{:?}", screen.top_bar).contains("Stops if the reader sleeps."));
    reader.press("side-second");
    let commands = reader.wait(180 * SECOND, 5);
    assert!(!commands
        .iter()
        .any(|command| matches!(command, Command::Device(DeviceRequest::KeepAwake { .. }))));
}

#[test]
fn page_buttons_press_for_whoever_is_to_move_once_they_are_asked_to() {
    let mut reader = Reader::opened(None, None);
    reader.set("3+2");
    reader.runner.page_turn(true);
    assert!(!reader.app().running());
    let settings = Settings {
        buttons: true,
        ..Settings::default()
    };
    let mut reader = Reader::opened(keep::write_settings(&settings), None);
    reader.set("3+2");
    reader.runner.page_turn(true);
    assert!(reader.app().running());
    for forward in [false, true] {
        reader.pass(3 * SECOND);
        reader.runner.page_turn(forward);
    }
    let game = &reader.app().record.as_ref().expect("a game").game;
    assert_eq!(game.turns().len(), 2);
}

#[test]
fn a_game_ends_with_a_result_and_is_kept_and_can_be_brought_back() {
    let mut reader = Reader::opened(None, None);
    reader.set("3+2");
    reader.press("side-second");
    for (at, side) in ["side-first", "side-second", "side-first"]
        .iter()
        .enumerate()
    {
        reader.after((at as u64 + 2) * SECOND, side);
    }
    reader.press("more");
    assert!(!reader.app().running(), "opening the page stops the clock");
    reader.press("end");
    reader.press("won-draw");
    let commands = reader.press("done");
    assert!(saved(&commands, keep::GAMES).is_some());
    assert!(reader.app().record.is_none());
    reader.press("games");
    reader.press("game-0");
    reader.press("won-black");
    assert_eq!(
        reader.app().games[0].outcome,
        Outcome::Won(Player::Black),
        "a result can be put right later"
    );
    reader.press("remove");
    assert!(reader.app().games.is_empty());
    reader.press("put-back");
    assert_eq!(reader.app().games.len(), 1);
}

#[test]
fn undo_and_take_back_lead_to_the_clock_ready_to_go_on() {
    let mut reader = Reader::opened(None, None);
    reader.set("5+0");
    reader.press("side-second");
    reader.after(10 * SECOND, "side-first");
    reader.after(5 * SECOND, "more");
    reader.press("undo");
    assert_eq!(reader.app().page, Page::Board);
    assert_eq!(reader.left(Player::White), 285 * SECOND);
    reader.press("button");
    reader.after(SECOND, "side-first");
    reader.press("more");
    reader.press("take-back");
    assert_eq!(reader.left(Player::White), 300 * SECOND);
    assert_eq!(reader.left(Player::Black), 300 * SECOND);
}

#[test]
fn a_clock_of_ones_own_is_made_changed_removed_and_put_back() {
    let mut reader = Reader::opened(None, None);
    reader.press("group-own");
    let given = presets::examples();
    reader.press(&screens::plate_name(given.len()));
    reader.press("both-more");
    reader.press("edit-1");
    reader.press("method-1");
    reader.press("each-more");
    reader.press("edit-2");
    reader.press("name-clock");
    reader.runner.type_text("Tuesday");
    let commands = reader.press("keep-clock");
    let kept = keep::read_settings(saved(&commands, keep::SETTINGS).as_deref());
    assert_eq!(kept.own.len(), given.len() + 1);
    assert_eq!(kept.own[4].name, "Tuesday");
    assert_eq!(presets::shorthand(&kept.own[4].control), "11 d6");
    reader.press("change");
    reader.press("delete-clock");
    assert_eq!(reader.app().settings.own, given);
    reader.press("put-back");
    assert_eq!(reader.app().settings.own, kept.own);
}

#[test]
fn a_tenth_clock_is_refused_and_the_nine_stay() {
    let settings = Settings {
        own: presets::chess(),
        group: Group::Chess,
        ..Settings::default()
    };
    let mut reader = Reader::opened(keep::write_settings(&settings), None);
    reader.press("change");
    reader.press("keep-clock");
    assert_eq!(reader.app().page, Page::Edit);
    assert_eq!(reader.app().settings.own, presets::chess());
}

// What is written down.

#[test]
fn settings_and_games_come_back_as_they_were() {
    let settings = Settings {
        layout: Layout::Above,
        kind: Kind::Dials,
        pace: Pace::Minute,
        freeze: false,
        warn: 30_000,
        moves: false,
        whole: true,
        buttons: true,
        white_second: true,
        names: ["Zoë".to_owned(), "Женя".to_owned()],
        own: [presets::chess(), presets::go()].concat()[4..13].to_vec(),
        group: Group::Go,
        chosen: [1, 2, 3],
    };
    let bytes = keep::write_settings(&settings).expect("a record");
    assert_eq!(keep::read_settings(Some(&bytes)), settings);
}

#[test]
fn damaged_records_open_a_working_clock() {
    let mut reader = Reader::opened(None, None);
    reader.set("3+2");
    let good = saved(&reader.press("side-second"), keep::GAME).expect("a record");
    let settings = keep::write_settings(&Settings::default()).expect("a record");
    for cut in (0..good.len()).step_by(9) {
        let mut reader = Reader::opened(
            Some(settings[..cut.min(settings.len())].to_vec()),
            Some(good[..cut].to_vec()),
        );
        assert_eq!(reader.app().page, Page::Home);
        reader.set("3+2");
        reader.press("side-first");
        assert!(reader.app().running());
    }
    // A number changed for another must be read as a game or not at all.
    for at in 0..good.len() {
        for byte in *b"9-x\"" {
            let mut odd = good.clone();
            odd[at] = byte;
            let _ = keep::read_game(Some(&odd));
        }
    }
}

#[test]
fn the_oldest_games_give_way_when_there_is_no_room_for_all() {
    let mut reader = Reader::opened(None, None);
    reader.set("3+2");
    reader.press("side-second");
    let mut record = reader.app().record.clone().expect("a game");
    let events = vec![game::Event::Press(1_234_567); game::MOST_EVENTS];
    record.game = Game::restored(
        record.clock.control.clone(),
        Player::White,
        false,
        events,
        true,
        0,
    )
    .expect("a long game");
    let games = vec![record; MOST_GAMES];
    let bytes = keep::write_games(&games).expect("as many as fit");
    let read = keep::read_games(Some(&bytes)).len();
    assert!((5..MOST_GAMES).contains(&read), "{read}");
}

// What is seen.

/// Every panel there is, once, at the ordinary text size and at the largest.
fn panels() -> Vec<DisplayMetrics> {
    let mut panels: Vec<DisplayMetrics> = Vec::new();
    for profile in kobo_profile::SUPPORTED_PROFILES {
        for text_scale in [TextScale::Default, TextScale::Largest] {
            let panel = DisplayMetrics {
                width: i32::try_from(profile.width).expect("width"),
                height: i32::try_from(profile.height).expect("height"),
                pixels_per_inch: i32::from(profile.pixels_per_inch),
                text_scale,
            };
            if !panels.contains(&panel) {
                panels.push(panel);
            }
        }
    }
    panels
}

fn is_sound(screen: &Screen, metrics: DisplayMetrics, what: &str) {
    let found = screen.diagnostics(&metrics, &Chrome::measuring(true));
    assert!(
        !found.has_errors(),
        "{what} on {metrics:?}: {:#?}",
        found.issues
    );
}

fn fits(screen: &Screen, metrics: DisplayMetrics, what: &str) {
    is_sound(screen, metrics, what);
    let chrome = Chrome::measuring(true);
    let layout = screen.layout_with(&metrics, &chrome);
    assert!(
        layout.content_used() <= layout.content.height,
        "{what} runs past the foot on {metrics:?}: {} of {}",
        layout.content_used(),
        layout.content.height
    );
}

/// A page as the runtime lays it out. One that hides its bar is a reading
/// page, and has neither the bar nor the band above it.
fn placed(screen: &Screen, metrics: &DisplayMetrics) -> kobo_ui::Layout {
    if !screen.auto_hide_top_bar {
        return screen.layout_with(metrics, &Chrome::measuring(true));
    }
    let mut bare = screen.clone();
    bare.top_bar = None;
    bare.layout_with(metrics, &Chrome::with_back(true))
}

/// The clock is drawn pixel for pixel, or its edges turn grey and every
/// update takes longer.
fn is_whole(screen: &Screen, metrics: DisplayMetrics, what: &str) {
    let source = screen.nodes.iter().find_map(|node| match node {
        Node::Picture { handle, source, .. } if *handle == screens::FACE => Some(*source),
        _ => None,
    });
    let source = source.expect("a clock");
    let layout = placed(screen, &metrics);
    let place = layout
        .nodes
        .iter()
        .find(|node| matches!(node.kind, kobo_ui::LayoutKind::Picture(_)))
        .expect("the picture is placed")
        .rect;
    let whole = |side: i32| u32::try_from(side).expect("a size");
    assert!(place.y + place.height <= metrics.height, "{what}");
    assert_eq!((whole(place.width), whole(place.height)), source, "{what}");
    // Every part of a half answers for that half, into its corners.
    for (at, name) in screens::SIDES.into_iter().enumerate() {
        let side = layout.rect_of_action(action_id(name)).expect("a half");
        let (x, y) = if at == 0 {
            (side.x + 1, side.y + 1)
        } else {
            (place.x + place.width - 2, place.y + place.height - 2)
        };
        assert!(side.contains(x, y), "{what}");
        assert_eq!(layout.hit_test(x, y), Some(action_id(name)), "{what}");
    }
    // The button lies over the halves, and a tap on it is not a press.
    let button = layout
        .rect_of_action(action_id("button"))
        .unwrap_or_else(|| panic!("{what} on {metrics:?} has no button: {:#?}", screen.nodes));
    let (x, y) = (button.x + button.width / 2, button.y + button.height / 2);
    assert_eq!(
        layout.hit_test(x, y),
        Some(action_id("button")),
        "{what} on {metrics:?}"
    );
    assert!(button.width >= metrics.touch_target_minimum());
}

#[test]
fn every_way_the_clock_lies_fits_every_panel_in_black_and_white() {
    for metrics in panels() {
        for layout in [Layout::Between, Layout::Beside, Layout::Above] {
            for kind in [Kind::Figures, Kind::Dials] {
                let settings = Settings {
                    layout,
                    kind,
                    names: ["Maximiliana Featherstone".to_owned(), String::new()],
                    ..Settings::default()
                };
                let bytes = keep::write_settings(&settings);
                let mut reader = Reader::opened_on(metrics, bytes, None);
                let held = if layout.sideways() {
                    metrics.oriented(Orientation::Landscape)
                } else {
                    metrics
                };
                let what = format!("{layout:?} {kind:?}");
                let ready = painted(&reader.set("40/90+30")).expect("a page");
                is_sound(&ready, held, &what);
                let commands = reader.press("side-second");
                let screen = painted(&commands).expect("a page");
                is_sound(&screen, held, &what);
                is_whole(&screen, held, &what);
                let pixels = drawn(&commands).expect("a picture");
                assert!(pixels.iter().all(|tone| [0, 255].contains(tone)));
                let stopped = painted(&reader.after(SECOND, "button")).expect("a page");
                is_sound(&stopped, held, &what);
            }
        }
    }
}

#[test]
fn a_running_clock_fills_the_panel_and_takes_a_press_up_to_its_edges() {
    for metrics in panels() {
        for layout in [Layout::Between, Layout::Beside, Layout::Above] {
            let settings = Settings {
                layout,
                ..Settings::default()
            };
            let mut reader = Reader::opened_on(metrics, keep::write_settings(&settings), None);
            let held = if layout.sideways() {
                metrics.oriented(Orientation::Landscape)
            } else {
                metrics
            };
            let halves = |screen: &Screen| {
                let laid = placed(screen, &held);
                screens::SIDES.map(|name| laid.rect_of_action(action_id(name)).expect("a half"))
            };
            let ready = painted(&reader.set("5+0")).expect("a page");
            assert!(!ready.auto_hide_top_bar);
            // A tap on the button before the start sets nothing going.
            reader.press("button");
            let running = painted(&reader.press("side-second")).expect("a page");
            assert!(running.reading && running.auto_hide_top_bar);
            let stopped = painted(&reader.after(SECOND, "button")).expect("a page");
            assert!(!stopped.auto_hide_top_bar);
            assert_eq!(halves(&ready), halves(&stopped), "{layout:?} {metrics:?}");
            let [first, second] = halves(&running);
            assert_eq!(first.y, 0, "{layout:?} {metrics:?}");
            assert_eq!(first.x, 0, "{layout:?} {metrics:?}");
            let end = (second.x + second.width, second.y + second.height);
            assert_eq!(end, (held.width, held.height), "{layout:?} {metrics:?}");
            assert!(
                first.height * first.width > halves(&ready)[0].width * halves(&ready)[0].height
            );
            // A touch at the very edge is a press and does not call the bar.
            let called = |y| {
                kobo_ui::top_bar_touch(
                    &running,
                    &held,
                    &Chrome::default(),
                    kobo_ui::TopBarState::Hidden,
                    y,
                )
            };
            assert!(called(1).is_none());
            assert_eq!(
                placed(&running, &held).hit_test(first.width / 2, 1),
                Some(action_id(screens::SIDES[0])),
                "{layout:?} {metrics:?}"
            );
        }
    }
}

#[test]
fn the_button_leaves_nothing_behind_when_the_clock_starts() {
    let tools = face::Tools::open().expect("the fonts every reader has");
    for layout in [Layout::Between, Layout::Beside, Layout::Above] {
        for kind in [Kind::Figures, Kind::Dials] {
            let look = |state| face::Look {
                state,
                fallen: false,
                time: "10:05".to_owned(),
                tenths: None,
                hands: 605_000,
                name: "White".to_owned(),
                white: true,
                note: String::new(),
                warned: false,
                whole: false,
            };
            let looks = || [look(face::State::Waiting), look(face::State::Waiting)];
            let open = || face::Face::new(layout, kind, (1_000, 900), 11.8);
            let mut started = open();
            for button in [face::Button::Pause, face::Button::None] {
                started.show(&tools, looks(), button);
            }
            let mut plain = open();
            plain.show(&tools, looks(), face::Button::None);
            assert!(started.pixels() == plain.pixels(), "{layout:?} {kind:?}");
        }
    }
}

#[test]
fn a_passing_second_changes_a_small_part_of_the_picture() {
    let mut reader = Reader::opened(None, None);
    reader.set("5+0");
    let mut before = drawn(&reader.press("side-second")).expect("a picture");
    for _ in 0..9 {
        let after = drawn(&reader.wait(SECOND, 0)).expect("a picture");
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        assert!(changed > 0);
        assert!(changed * 12 < after.len(), "{changed} of {}", after.len());
        before = after;
    }
}

#[test]
fn a_press_changes_a_small_part_of_the_picture_unless_the_whole_half_turns() {
    for (whole, share) in [(false, 5), (true, 2)] {
        let settings = Settings {
            whole,
            ..Settings::default()
        };
        let mut reader = Reader::opened(keep::write_settings(&settings), None);
        reader.set("5+0");
        let before = drawn(&reader.press("side-second")).expect("a picture");
        let after = drawn(&reader.after(400, "side-first")).expect("a picture");
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        assert!(changed * share < after.len() * if whole { 3 } else { 1 });
        assert_eq!(whole, changed * share > after.len());
    }
}

#[test]
fn nothing_is_drawn_while_the_panel_settles_after_a_press() {
    let mut reader = Reader::opened(None, None);
    reader.set("5+0");
    reader.press("side-second");
    reader.wait(4_800, 0);
    reader.press("side-first");
    let sent = reader.wait(600, 0);
    assert!(drawn(&sent).is_none(), "a tick fell due and was put off");
    let sent = reader.wait(1_400, 0);
    assert!(drawn(&sent).is_some());
}

#[test]
fn a_press_is_drawn_before_it_is_written_down() {
    let mut reader = Reader::opened(None, None);
    reader.set("5+0");
    let commands = reader.press("side-second");
    let drawn = commands
        .iter()
        .position(|command| matches!(command, Command::SetScreen(_)));
    let saved = commands
        .iter()
        .position(|command| matches!(command, Command::Store(StoreRequest::Save { .. })));
    assert!(drawn.expect("a screen") < saved.expect("a save"));
}

#[test]
fn every_other_page_fits_every_panel() {
    for metrics in panels() {
        let settings = Settings {
            names: [
                "Maximiliana Featherstone".to_owned(),
                "Wolfgang Hollingsworth".to_owned(),
            ],
            own: [presets::chess(), presets::go()].concat()[4..12].to_vec(),
            ..Settings::default()
        };
        let mut reader = Reader::opened_on(metrics, keep::write_settings(&settings), None);
        let check = |reader: &mut Reader, names: &[&str]| {
            for name in names {
                let commands = reader.press(name);
                if let Some(screen) = painted(&commands) {
                    if reader.app().page != Page::Board {
                        fits(&screen, metrics, name);
                    }
                }
            }
        };
        check(
            &mut reader,
            &[
                "group-chess",
                "plate-8",
                "group-go",
                "plate-5",
                "group-own",
                "plate-1",
            ],
        );
        // Every part of the page where a clock is made.
        check(&mut reader, &["plate-8", "stage", "odds", "edit-1"]);
        for place in 0..edit::METHODS.len() {
            check(&mut reader, &[&format!("method-{place}")]);
        }
        check(&mut reader, &["edit-2"]);
        reader.back();
        check(
            &mut reader,
            &[
                "settings",
                "dials",
                "lie-above",
                "lie-beside",
                "tab-play",
                "tab-players",
            ],
        );
        reader.back();
        reader.set("40/90+30");
        reader.press("side-second");
        for turn in 0..60_u64 {
            let side = if turn % 2 == 0 {
                "side-first"
            } else {
                "side-second"
            };
            reader.after(2_000 + turn * 1_777, side);
        }
        check(&mut reader, &["more", "correct"]);
        reader.back();
        check(&mut reader, &["end", "won-white"]);
        reader.back();
        reader.back();
        reader.back();
        check(&mut reader, &["group-chess", "group-own"]);
        reader.press("go-on");
        reader.press("more");
        reader.press("end");
        check(&mut reader, &["done"]);
        let record = reader.app().games[0].clone();
        reader.runner.app_mut().games = vec![record; MOST_GAMES];
        check(
            &mut reader,
            &["games", "next", "previous", "game-1", "remove"],
        );
        reader.back();
        assert_eq!(reader.app().page, Page::Home, "{metrics:?}");
    }
}

#[test]
fn a_name_in_letters_the_page_cannot_draw_does_not_stop_the_app() {
    let settings = Settings {
        names: ["\u{1f600} \u{4e2d}".to_owned(), "\u{5d0}\u{5d1}".to_owned()],
        ..Settings::default()
    };
    let mut reader = Reader::opened(keep::write_settings(&settings), None);
    reader.press("settings");
    reader.press("tab-players");
    reader.back();
    reader.set("3+2");
    reader.press("side-second");
    reader.after(SECOND, "side-first");
    for name in ["more", "correct"] {
        reader.press(name);
    }
    reader.back();
    reader.press("end");
    reader.press("won-white");
    reader.press("done");
    reader.press("games");
}
