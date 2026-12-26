//! The app used through its screens, against a store and a clock kept in
//! memory.

use super::*;
use kobo_sdk::clock::{Error as ClockError, Snapshot};
use kobo_sdk::{
    AppRunner, Chrome, Command, DisplayMetrics, LayoutIssueKind, Screen, StoreError, StoreRequest,
    TextScale, CLARA_BW_METRICS,
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Friday 25 December 2026, ten in the morning.
const CHRISTMAS: u64 = 1_798_192_800_000;
const AN_HOUR: u64 = 3_600_000;
const A_DAY: u64 = 24 * AN_HOUR;

#[derive(Clone)]
struct Hands(Arc<Mutex<u64>>);

impl Clock for Hands {
    fn now(&self) -> Result<Snapshot, ClockError> {
        Ok(Snapshot {
            unix_millis: *self.0.lock().expect("a clock"),
            monotonic_millis: 0,
            utc_offset_minutes: 0,
        })
    }
}

/// A reader with the app on it.
struct Reader {
    clock: Hands,
    metrics: DisplayMetrics,
    runner: AppRunner<DailyOffice>,
    kept: Option<Vec<u8>>,
    screen: Option<Screen>,
    refuse_writes: bool,
    refuse_reads: bool,
}

impl Reader {
    fn new() -> Self {
        Self::on(CLARA_BW_METRICS, CHRISTMAS, None)
    }

    fn on(metrics: DisplayMetrics, time: u64, kept: Option<Vec<u8>>) -> Self {
        let mut reader = Self::unopened(metrics, time, kept);
        reader.start();
        reader
    }

    fn unopened(metrics: DisplayMetrics, time: u64, kept: Option<Vec<u8>>) -> Self {
        let clock = Hands(Arc::new(Mutex::new(time)));
        Self {
            runner: AppRunner::with_metrics(
                DailyOffice::with_clock(Box::new(clock.clone())),
                metrics,
            ),
            clock,
            metrics,
            kept,
            screen: None,
            refuse_writes: false,
            refuse_reads: false,
        }
    }

    fn start(&mut self) {
        let commands = self.runner.start();
        self.run(commands);
    }

    /// Stops the app without a word, as a flat battery does, and opens it
    /// again on what reached the store.
    fn restart(&mut self) {
        self.runner = AppRunner::with_metrics(
            DailyOffice::with_clock(Box::new(self.clock.clone())),
            self.metrics,
        );
        self.screen = None;
        self.start();
    }

    fn run(&mut self, commands: Vec<Command>) {
        let mut queue = VecDeque::from(commands);
        while let Some(command) = queue.pop_front() {
            match command {
                Command::SetScreen(screen) => self.screen = Some(screen),
                Command::Store(request) => {
                    let result = self.answer(request);
                    queue.extend(self.runner.store_result(result));
                }
                // The office is paginated a slice at a time, each slice on
                // the end of a sleep of no length.
                Command::Spawn { task, .. } => queue.extend(
                    self.runner
                        .task_outcome(task, TaskOutcome::Completed(Vec::new())),
                ),
                _ => {}
            }
        }
    }

    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { .. } if self.refuse_writes => {
                StoreResult::Denied(StoreError::NoRoom)
            }
            StoreRequest::Save { key, value } => {
                self.kept = Some(value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { .. } if self.refuse_reads => {
                StoreResult::Denied(StoreError::NoRoom)
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.kept.clone(),
                key,
            },
            other => panic!("the app asked for {other:?}"),
        }
    }

    fn tap(&mut self, name: &str) {
        self.act(action_id(name));
    }

    fn act(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.run(commands);
    }

    fn turn(&mut self, forward: bool) {
        let commands = self.runner.page_turn(forward);
        self.run(commands);
    }

    fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen")
    }

    /// Everything drawn, in order.
    fn says(&self) -> String {
        self.screen()
            .layout_with(&self.metrics, &Chrome::measuring(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn view(&self) -> View {
        self.runner.app().view
    }

    /// The block and the byte the open page begins at.
    fn place(&self) -> (u32, u32) {
        let memory = self.runner.app().book.memory().expect("an open office");
        (memory.at, memory.within)
    }

    fn day(&self) -> Day {
        self.runner.app().day
    }

    /// Fails when something on the screen is cut off or too small to touch.
    ///
    /// Measured with the strip the runtime itself would put over this screen.
    /// A page being read has none, and its text runs into where it would be.
    fn check(&self, what: &str) {
        let screen = self.screen();
        let chrome = Chrome::for_screen(screen, false, Chrome::measuring(true).status);
        let found = screen.diagnostics(&self.metrics, &chrome);
        let wrong: Vec<_> = found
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
            .collect();
        assert!(wrong.is_empty(), "{what} on {:?}: {wrong:#?}", self.metrics);
    }
}

fn on(year: i32, month: u8, day: u8) -> Day {
    Day::new(year, month, day).expect("a real date")
}

impl Tab {
    /// How many things there are to show under it.
    const fn pieces(self) -> usize {
        match self {
            Self::Readings => 3,
            Self::Prayers | Self::Sources => 4,
        }
    }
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
fn the_app_opens_on_today_with_what_is_appointed() {
    let reader = Reader::new();
    let says = reader.says();
    assert_eq!(reader.view(), View::Today);
    assert_eq!(reader.day(), on(2026, 12, 25));
    for words in [
        "Christmas Day",
        "December 25, 2026",
        "Christmas, Year One",
        "2, 85",
        "Zechariah 2:10",
        "John 3:31",
        "Morning Prayer",
        "Evening Prayer",
    ] {
        assert!(says.contains(words), "{words} is not in: {says}");
    }
}

#[test]
fn an_office_is_read_and_taken_up_again_where_it_was_left() {
    let mut reader = Reader::new();
    reader.tap("morning");
    assert_eq!(reader.view(), View::Office(Office::Morning));
    assert!(reader.says().contains("Christmas Day"), "{}", reader.says());
    for _ in 0..4 {
        reader.turn(true);
    }
    let left = reader.place();
    assert!(left > (0, 0), "{left:?}");
    // The battery goes flat, and the same page comes back.
    reader.restart();
    assert_eq!(reader.view(), View::Office(Office::Morning));
    assert_eq!(reader.place(), left);
    reader.act(ActionId::BACK);
    assert_eq!(reader.view(), View::Today);
    assert!(reader.says().contains("Continue Morning Prayer"));
    reader.tap("morning");
    assert_eq!(reader.place(), left);
}

#[test]
fn a_look_at_another_day_keeps_the_place_in_this_one() {
    let mut reader = Reader::new();
    reader.tap("morning");
    reader.turn(true);
    reader.turn(true);
    reader.act(ActionId::BACK);
    reader.tap("day-after");
    assert_eq!(reader.day(), on(2026, 12, 26));
    assert!(reader.says().contains("Saint Stephen"));
    assert!(!reader.says().contains("Continue"));
    reader.tap("today");
    assert!(reader.says().contains("Continue Morning Prayer"));
}

#[test]
fn the_page_buttons_turn_days_and_months() {
    let mut reader = Reader::new();
    reader.turn(false);
    assert_eq!(reader.day(), on(2026, 12, 24));
    reader.turn(true);
    reader.tap("calendar");
    assert_eq!(reader.view(), View::Calendar(2026, 12));
    reader.turn(true);
    assert_eq!(reader.view(), View::Calendar(2027, 1));
    reader.tap("this-month");
    reader.tap("month-before");
    assert_eq!(reader.view(), View::Calendar(2026, 11));
    reader.tap(&screens::day_name(on(2026, 11, 1)));
    assert_eq!(reader.view(), View::Today);
    assert!(reader.says().contains("All Saints"));
}

#[test]
fn a_new_day_opens_on_itself_and_not_on_yesterday() {
    let mut reader = Reader::new();
    reader.tap("evening");
    reader.turn(true);
    let kept = reader.kept.clone();
    let mut later = Reader::on(CLARA_BW_METRICS, CHRISTMAS + A_DAY, kept);
    assert_eq!(later.view(), View::Today);
    assert_eq!(later.day(), on(2026, 12, 26));
    assert!(!later.says().contains("Continue"));
    // Left open past midnight, it moves on when it is next looked at.
    *later.clock.0.lock().expect("a clock") += A_DAY;
    let commands = later.runner.resume();
    later.run(commands);
    assert_eq!(later.day(), on(2026, 12, 27));
}

#[test]
fn an_office_begun_before_midnight_is_not_taken_away_at_midnight() {
    let mut reader = Reader::on(CLARA_BW_METRICS, CHRISTMAS + 13 * AN_HOUR, None);
    reader.tap("evening");
    *reader.clock.0.lock().expect("a clock") += 2 * AN_HOUR;
    let commands = reader.runner.resume();
    reader.run(commands);
    assert_eq!(reader.view(), View::Office(Office::Evening));
    assert_eq!(reader.day(), on(2026, 12, 25));
    reader.act(ActionId::BACK);
    assert_eq!(reader.day(), on(2026, 12, 26));
}

#[test]
fn a_changed_setting_is_kept_and_changes_what_is_appointed() {
    let mut reader = Reader::new();
    reader.tap("day-before");
    reader.tap("day-before");
    // On Wednesday, December 23, the Gospel is read in the evening alone.
    let gospels = |reader: &Reader| reader.says().matches("Luke 1:26").count();
    assert_eq!(gospels(&reader), 1, "{}", reader.says());
    reader.tap("settings");
    reader.tap("all");
    reader.tap("numbers");
    reader.tap("tab-prayers");
    reader.tap("contemporary");
    reader.act(ActionId::BACK);
    assert_eq!(gospels(&reader), 2, "{}", reader.says());
    reader.restart();
    let settings = reader.runner.app().settings;
    assert_eq!(settings.sharing, Sharing::All);
    assert!(!settings.numbers);
    assert!(settings.contemporary);
    assert_eq!(reader.day(), on(2026, 12, 23));
}

#[test]
fn a_store_that_cannot_be_used_is_said_plainly_and_the_office_still_opens() {
    let mut reader = Reader::unopened(CLARA_BW_METRICS, CHRISTMAS, None);
    reader.refuse_reads = true;
    reader.start();
    assert!(reader.says().contains("Your settings could not be read"));
    reader.refuse_writes = true;
    reader.tap("day-after");
    assert!(reader.says().contains("Free some space"));
    reader.tap("evening");
    assert_eq!(reader.view(), View::Office(Office::Evening));
    // Once there is room, the next change is written and the notice goes.
    reader.refuse_writes = false;
    reader.act(ActionId::BACK);
    assert!(reader.kept.is_some());
    assert!(!reader.says().contains("Free some space"));
}

#[test]
fn a_reader_that_has_lost_the_date_says_so_and_can_still_choose_one() {
    let mut reader = Reader::on(CLARA_BW_METRICS, 0, None);
    assert!(reader.says().contains("lost the date"), "{}", reader.says());
    reader.check("a lost date");
    reader.tap("calendar");
    reader.check("a month without a date");
    let day = reader.day().plus(3);
    reader.tap(&screens::day_name(day));
    assert_eq!(reader.day(), day);
    reader.tap("morning");
    assert_eq!(reader.view(), View::Office(Office::Morning));
}

#[test]
fn a_record_from_an_older_version_opens() {
    let kept = b"office 1\nreadings four\nday 20812\nclock 20812\nplace evening\n".to_vec();
    let reader = Reader::on(CLARA_BW_METRICS, CHRISTMAS, Some(kept));
    assert_eq!(reader.runner.app().settings.sharing, Sharing::Four);
    assert_eq!(reader.day(), on(2026, 12, 25));
    assert_eq!(reader.view(), View::Office(Office::Evening));
}

#[test]
fn every_screen_fits_every_panel() {
    for metrics in panels() {
        // A feast with the longest name, a Sunday with two titles, a day
        // whose evening is an eve and Ash Wednesday with its many psalms.
        for day in [
            on(2026, 12, 25),
            on(2026, 10, 23),
            on(2026, 1, 11),
            on(2026, 5, 17),
            on(2026, 2, 1),
            on(2026, 2, 18),
        ] {
            let time = u64::try_from(day.number()).expect("a day") * A_DAY + 10 * AN_HOUR;
            let mut reader = Reader::on(metrics, time, None);
            assert_eq!(reader.day(), day);
            reader.check("today");
            reader.tap("settings");
            for sharing in Sharing::ALL {
                reader.tap(sharing.name());
                reader.check("the readings settings");
            }
            for tab in Tab::ALL {
                reader.tap(tab.name());
                // Every page of it, and each setting on one of them.
                let leaves = reader.runner.app().settings_leaves(tab, &metrics);
                for _ in &leaves {
                    reader.check(tab.name());
                    reader.turn(true);
                }
                assert_eq!(leaves.last().map(|leaf| leaf.end), Some(tab.pieces()));
            }
            // Three readings at each office, the fullest the page can be.
            reader.act(ActionId::BACK);
            reader.check("today with every reading");
            reader.tap("calendar");
            reader.check("the calendar");
            for _ in 0..12 {
                reader.tap("month-after");
                reader.check("a month");
            }
            reader.act(ActionId::BACK);
        }
    }
}

#[test]
fn every_page_of_an_office_fits_every_panel() {
    for metrics in panels() {
        for (day, office) in [
            // A long psalm in parts, and prose with lines of verse in it.
            (on(2026, 6, 12), Office::Morning),
            (on(2026, 2, 18), Office::Morning),
            (on(2026, 12, 25), Office::Evening),
        ] {
            let time = u64::try_from(day.number()).expect("a day") * A_DAY + 10 * AN_HOUR;
            let mut reader = Reader::on(metrics, time, None);
            reader.tap(office.name());
            let mut pages = 0;
            let mut last = None;
            while last != Some(reader.place()) {
                last = Some(reader.place());
                reader.check(&format!("{} from {last:?}", office.title()));
                reader.turn(true);
                pages += 1;
            }
            assert!(pages > 5, "{pages} pages on {metrics:?}");
        }
    }
}
