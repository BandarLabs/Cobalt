//! The clock run whole, with its hands set by the test.

use super::*;
use kobo_sdk::clock::{Error as ClockError, Snapshot};
use kobo_sdk::{
    AppRunner, Chrome, Command, DisplayMetrics, LayoutIssueKind, Screen, StoreError, StoreRequest,
    TextScale, CLARA_BW_METRICS,
};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Hands(Arc<Mutex<Option<u64>>>);

impl Clock for Hands {
    fn now(&self) -> Result<Snapshot, ClockError> {
        let seconds = self
            .0
            .lock()
            .expect("a clock")
            .ok_or(ClockError::Unavailable)?;
        Ok(Snapshot {
            // A day in 2026, so that the lines of some day are told.
            unix_millis: (20_812 * 86_400 + seconds) * 1000,
            monotonic_millis: 0,
            utc_offset_minutes: 0,
        })
    }
}

/// A reader with the clock open on it.
struct Reader {
    hands: Hands,
    metrics: DisplayMetrics,
    runner: AppRunner<BookClock>,
    screen: Option<Screen>,
    commands: Vec<Command>,
}

impl Reader {
    fn at(hour: u64, minute: u64) -> Self {
        Self::on(CLARA_BW_METRICS, hour, minute, None)
    }

    fn on(metrics: DisplayMetrics, hour: u64, minute: u64, saved: Option<Vec<u8>>) -> Self {
        let hands = Hands(Arc::new(Mutex::new(Some((hour * 60 + minute) * 60 + 20))));
        let mut reader = Self {
            runner: AppRunner::with_metrics(
                BookClock::with_clock(Box::new(hands.clone())),
                metrics,
            ),
            hands,
            metrics,
            screen: None,
            commands: Vec::new(),
        };
        let commands = reader.runner.start();
        reader.take(commands);
        let commands = reader.runner.store_result(StoreResult::Loaded {
            key: SETTINGS_KEY.to_owned(),
            value: saved,
        });
        reader.take(commands);
        reader
    }

    fn take(&mut self, commands: Vec<Command>) {
        for command in &commands {
            if let Command::SetScreen(screen) = command {
                self.screen = Some(screen.clone());
            }
        }
        self.commands = commands;
    }

    fn tap(&mut self, name: &str) {
        self.act(action_id(name));
    }

    fn act(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.take(commands);
    }

    /// Lets the wait for the minute end `seconds` after it began.
    fn pass(&mut self, seconds: u64) {
        if let Some(now) = self.hands.0.lock().expect("a clock").as_mut() {
            *now += seconds;
        }
        let tick = self.runner.app().tick.expect("waiting for the minute");
        let commands = self
            .runner
            .task_outcome(tick, TaskOutcome::Completed(Vec::new()));
        self.take(commands);
    }

    fn says(&self) -> String {
        self.screen
            .as_ref()
            .expect("a screen")
            .layout_with(&self.metrics, &Chrome::measuring(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn check(&self, what: &str) {
        let found = self
            .screen
            .as_ref()
            .expect("a screen")
            .diagnostics(&self.metrics, &Chrome::measuring(true));
        let wrong = found
            .issues
            .iter()
            .filter(|issue| {
                matches!(
                    issue.kind,
                    LayoutIssueKind::ContentOverflow { .. }
                        | LayoutIssueKind::Clipped
                        | LayoutIssueKind::InteractiveOffscreen
                        | LayoutIssueKind::TouchTargetTooSmall { .. }
                        | LayoutIssueKind::TextOverflow
                )
            })
            .collect::<Vec<_>>();
        assert!(wrong.is_empty(), "{what} on {:?}: {wrong:#?}", self.metrics);
    }

    /// The line the clock is telling, whatever the page is doing.
    fn telling(&self) -> (u16, Told) {
        let app = self.runner.app();
        let minute = app.minute.expect("a time");
        (minute, app.told(minute).expect("a line"))
    }
}

/// A minute of the day that some line names, and one after it that none does.
fn named_and_unnamed() -> (u16, u16) {
    let lines = Lines::default();
    let unnamed = (1..DAY)
        .find(|minute| {
            lines
                .tell(*minute, 0)
                .is_some_and(|told| told.minute != *minute)
                && lines
                    .tell(minute - 1, 0)
                    .is_some_and(|told| told.minute == minute - 1)
        })
        .expect("a minute no book names");
    (unnamed - 1, unnamed)
}

fn at(minute: u16) -> Reader {
    Reader::at(u64::from(minute / 60), u64::from(minute % 60))
}

fn panels() -> Vec<DisplayMetrics> {
    kobo_profile::SUPPORTED_PROFILES
        .iter()
        .flat_map(|profile| {
            [TextScale::Default, TextScale::Largest].map(|text_scale| {
                DisplayMetrics::for_panel(
                    i32::try_from(profile.width).expect("a width"),
                    i32::try_from(profile.height).expect("a height"),
                    i32::from(profile.pixels_per_inch),
                    text_scale,
                )
            })
        })
        .collect()
}

#[test]
fn a_minute_a_book_names_is_told_by_the_book_alone() {
    let (named, _) = named_and_unnamed();
    let reader = at(named);
    let (minute, told) = reader.telling();
    assert_eq!(told.minute, minute);
    let says = reader.says();
    let line = reader.runner.app().lines.all()[told.line];
    let book = reader.runner.app().lines.book_of(&line);
    assert!(says.contains(book.author), "{says}");
    let figures = reader.runner.app().figures_for(minute);
    assert!(!says.contains(&figures), "{figures} in {says}");
}

#[test]
fn a_minute_no_book_names_is_shown_in_figures_over_the_last_line() {
    let (named, unnamed) = named_and_unnamed();
    let reader = at(unnamed);
    let (minute, told) = reader.telling();
    assert_eq!((minute, told.minute), (unnamed, named));
    let figures = reader.runner.app().figures_for(unnamed);
    assert!(reader.says().contains(&figures), "{}", reader.says());
}

#[test]
fn the_figures_are_right_on_both_kinds_of_clock() {
    let mut app = Reader::at(0, 0);
    let clock = app.runner.app_mut();
    let shown = [
        (0, "12:00 am"),
        (605, "10:05 am"),
        (720, "12:00 pm"),
        (1439, "11:59 pm"),
    ];
    for (minute, figures) in shown {
        assert_eq!(clock.figures_for(minute), figures);
    }
    clock.twenty_four = true;
    for (minute, figures) in [
        (0, "00:00"),
        (605, "10:05"),
        (720, "12:00"),
        (1439, "23:59"),
    ] {
        assert_eq!(clock.figures_for(minute), figures);
    }
}

#[test]
fn the_page_changes_when_the_minute_does_and_waits_for_the_next() {
    let mut reader = Reader::at(16, 0);
    // Opened twenty seconds into the minute.
    reader.pass(40);
    assert_eq!(reader.runner.app().minute, Some(16 * 60 + 1));
    assert!(reader
        .commands
        .iter()
        .any(|command| matches!(command, Command::SetScreen(_))));
    assert!(reader.commands.iter().any(|command| matches!(
        command,
        Command::Spawn {
            work: Task::Sleep { seconds: 60 },
            ..
        }
    )));
}

#[test]
fn a_wait_that_ends_early_does_not_draw_the_same_minute_again() {
    let mut reader = Reader::at(16, 0);
    reader.pass(39);
    assert_eq!(reader.runner.app().minute, Some(16 * 60));
    assert!(!reader
        .commands
        .iter()
        .any(|command| matches!(command, Command::SetScreen(_))));
    assert!(reader.commands.iter().any(|command| matches!(
        command,
        Command::Spawn {
            work: Task::Sleep { seconds: 1 },
            ..
        }
    )));
}

#[test]
fn the_reader_is_asked_to_stay_awake_every_minute_and_let_go_afterwards() {
    let asked = |commands: &[Command]| {
        commands
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::KeepAwake { .. })))
    };
    let mut reader = Reader::at(16, 0);
    reader.pass(40);
    assert!(asked(&reader.commands));
    let commands = reader.runner.lifecycle(kobo_sdk::Lifecycle::Background);
    assert!(commands
        .iter()
        .any(|command| { matches!(command, Command::Device(DeviceRequest::AllowSleep)) }));
    assert!(!asked(&commands));
    assert_eq!(reader.runner.app().tick, None);
    let commands = reader.runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
    assert!(asked(&commands));
    assert!(reader.runner.app().tick.is_some());
}

#[test]
fn a_reader_that_sleeps_shows_the_right_minute_when_it_wakes() {
    let mut reader = Reader::at(16, 0);
    let commands = reader.runner.suspend();
    reader.take(commands);
    *reader.hands.0.lock().expect("a clock") = Some(9 * 3600);
    let commands = reader.runner.resume();
    reader.take(commands);
    assert_eq!(reader.runner.app().minute, Some(9 * 60));
    assert!(reader.runner.app().tick.is_some());
}

#[test]
fn a_reader_that_will_not_stay_awake_is_explained_in_the_menu() {
    let mut reader = Reader::at(16, 0);
    reader.tap(MENU);
    assert!(!reader.says().contains("goes to sleep"));
    let mut context = reader.runner.context();
    reader.runner.app_mut().on_device_result(
        &mut context,
        DeviceRequest::KeepAwake { seconds: 150 },
        DeviceResult::Denied(DenyReason::WithheldForBattery),
    );
    reader.tap(MENU);
    assert!(
        reader.says().contains("battery is low"),
        "{}",
        reader.says()
    );
    reader.check("the menu with a note");
}

#[test]
fn a_reader_with_no_time_says_so_and_can_be_asked_again() {
    let mut reader = Reader::at(16, 0);
    *reader.hands.0.lock().expect("a clock") = None;
    reader.tap(TRY_AGAIN);
    assert!(reader.says().contains("The reader gave no time"));
    reader.check("a reader with no time");
    *reader.hands.0.lock().expect("a clock") = Some(16 * 3600);
    reader.tap(TRY_AGAIN);
    assert_eq!(reader.telling().0, 16 * 60);
}

#[test]
fn another_line_for_the_minute_comes_with_a_page_turn() {
    // On the hour there is always more than one.
    let mut reader = Reader::at(16, 0);
    let (_, first) = reader.telling();
    assert!(first.of > 1);
    let commands = reader.runner.page_turn(true);
    reader.take(commands);
    assert_ne!(reader.telling().1.line, first.line);
    reader.pass(40);
    assert_eq!(reader.runner.app().turned, 0);
}

#[test]
fn the_settings_are_kept_and_a_damaged_record_is_a_new_clocks() {
    let mut reader = Reader::at(16, 0);
    reader.tap(MENU);
    reader.tap(SETTINGS);
    reader.tap(TWENTY_FOUR);
    reader.tap(FIGURES);
    let saved = reader
        .commands
        .iter()
        .find_map(|command| match command {
            Command::Store(StoreRequest::Save { value, .. }) => Some(value.clone()),
            _ => None,
        })
        .expect("a save");
    let reader = Reader::on(CLARA_BW_METRICS, 16, 0, Some(saved));
    assert!(reader.says().contains("16:00"));
    for damaged in [&b"true"[..], b"", b"{\"twenty_four\":true}"] {
        assert_eq!(decode_settings(Some(damaged)), (false, false));
    }
}

#[test]
fn settings_that_cannot_be_saved_are_said() {
    let mut reader = Reader::at(16, 0);
    reader.tap(SETTINGS);
    reader.tap(FIGURES);
    let commands = reader
        .runner
        .store_result(StoreResult::Denied(StoreError::NoRoom));
    reader.take(commands);
    assert!(reader.says().contains("could not be saved"));
    reader.check("settings that were not saved");
}

#[test]
fn every_page_of_every_list_goes_back_the_way_it_came() {
    let mut reader = Reader::at(16, 0);
    reader.tap(MENU);
    reader.tap(HOURS);
    reader.tap("hour-16");
    reader.tap("line-0");
    assert_eq!(reader.runner.app().view, View::Line(Of::Hour(16), 0));
    reader.tap(NEXT_PAGE);
    assert_eq!(reader.runner.app().view, View::Line(Of::Hour(16), 1));
    for view in [
        View::Lines(Of::Hour(16)),
        View::Hours,
        View::Menu,
        View::Clock,
    ] {
        reader.act(ActionId::BACK);
        assert_eq!(reader.runner.app().view, view);
    }
    // The letter with the most books has more than a page of them.
    let lines = Lines::default();
    let letter = lines
        .letters()
        .into_iter()
        .max_by_key(|letter| lines.shelf(*letter).len())
        .expect("a letter");
    reader.tap(BOOKS);
    reader.tap(&format!("letter-{}", letter.to_ascii_lowercase()));
    reader.tap(NEXT_PAGE);
    assert_eq!(reader.runner.app().page, 1);
    reader.tap("book-0");
    reader.act(ActionId::BACK);
    assert_eq!(reader.runner.app().view, View::Shelf(letter));
    assert_eq!(reader.runner.app().page, 1);
    reader.act(ActionId::BACK);
    assert_eq!(reader.runner.app().view, View::Books);
}

#[test]
fn the_minute_passes_behind_a_list_without_drawing_over_it() {
    let mut reader = Reader::at(16, 0);
    reader.tap(BOOKS);
    reader.pass(40);
    assert_eq!(reader.runner.app().view, View::Books);
    assert!(!reader
        .commands
        .iter()
        .any(|command| matches!(command, Command::SetScreen(_))));
}

#[test]
fn every_screen_fits_every_reader_at_its_own_and_the_largest_type() {
    let lines = Lines::default();
    // The longest passages with the longest titles are the hardest to fit.
    let mut hardest = (0..lines.all().len()).collect::<Vec<_>>();
    hardest.sort_by_key(|line| {
        let line = lines.all()[*line];
        std::cmp::Reverse(line.words().0.len() + 2 * lines.book_of(&line).title.len())
    });
    for metrics in panels() {
        let mut reader = Reader::on(metrics, 16, 0, None);
        reader.check("the clock");
        for line in hardest.iter().take(12) {
            let of = Of::Book(lines.all()[*line].book);
            let place = lines
                .lines_of(lines.all()[*line].book)
                .iter()
                .position(|listed| listed == line)
                .expect("a listed line");
            let screen = reader.runner.app().line_screen(&metrics, of, place);
            reader.screen = Some(screen);
            reader.check("a long line");
        }
        reader.tap(MENU);
        reader.check("the menu");
        reader.tap(SETTINGS);
        reader.check("the settings");
        reader.tap(HOURS);
        reader.check("the hours");
        reader.tap("hour-16");
        reader.check("the lines of an hour");
        reader.tap(BOOKS);
        reader.check("the letters");
        let letter = lines.letters()[0];
        reader.tap(&format!("letter-{}", letter.to_ascii_lowercase()));
        reader.check("the books");
        reader.tap("book-0");
        reader.check("the lines of a book");
    }
}
