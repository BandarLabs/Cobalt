use super::*;
use kobo_inbox::Sent;
use kobo_sdk::clock::{self, ManualClock};
use kobo_sdk::{Chrome, DisplayMetrics, LayoutIssueKind, Node, TaskError, TextScale};
use std::sync::Arc;
use timetable::table::{Table, Turn};

mod timetables;

/// Wednesday 16 December 2026, 11:20 UTC.
const WEDNESDAY: u64 = 1_797_379_200_000 + (11 * 60 + 20) * MINUTE_MS;
const FAMILY: &str = include_str!("../fixtures/family.ics");
const WORK: &str = include_str!("../fixtures/work.ics");
const LINKS: &str = "Family https://calendar.example/private-aaaa/basic.ics\nwebcal://calendar.example/private-bbbb/basic.ics\n";

struct Shared(Arc<ManualClock>);

impl Watch for Shared {
    fn now(&self) -> Result<Snapshot, clock::Error> {
        self.0.now()
    }
}

/// A runtime with a store, a shelf and a network that is told what to answer.
struct Reader {
    runner: AppRunner<CalendarApp>,
    clock: Arc<ManualClock>,
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    /// What a link opens. A link not here is answered as withdrawn.
    network: BTreeMap<String, Vec<u8>>,
    offline: bool,
    /// Whether the store refuses to write.
    full: bool,
    screen: Option<Screen>,
    screens: usize,
    asked: Vec<String>,
    /// Everything the app has said to the runtime, as it would be printed.
    said: String,
}

impl Reader {
    fn new(metrics: DisplayMetrics) -> Self {
        let clock = Arc::new(
            ManualClock::new(Snapshot {
                unix_millis: WEDNESDAY,
                monotonic_millis: 1_000,
                utc_offset_minutes: 0,
            })
            .expect("a real time"),
        );
        let app = CalendarApp::new(Box::new(Shared(clock.clone())));
        Self {
            runner: AppRunner::with_metrics(app, metrics),
            clock,
            store: BTreeMap::new(),
            shelf: BTreeMap::new(),
            network: BTreeMap::new(),
            offline: false,
            full: false,
            screen: None,
            screens: 0,
            asked: Vec::new(),
            said: String::new(),
        }
    }

    fn send(&mut self, title: &str, kind: &str, text: &str) {
        let digit = char::from(b'a' + u8::try_from(self.shelf.len() % 6).unwrap());
        let sha256 = digit.to_string().repeat(64);
        let sent = Sent {
            file: kobo_inbox::file_name(&sha256, kind),
            title: title.to_owned(),
            kind: kind.to_owned(),
            bytes: text.len() as u64,
            sha256,
        };
        let mut waiting = self
            .shelf
            .get(kobo_inbox::MANIFEST)
            .and_then(|list| kobo_inbox::decode(list).ok())
            .unwrap_or_default();
        self.shelf
            .insert(sent.file.clone(), text.as_bytes().to_vec());
        waiting.push(sent);
        self.shelf.insert(
            kobo_inbox::MANIFEST.to_owned(),
            kobo_inbox::encode(&waiting),
        );
    }

    fn start(mut self) -> Self {
        let commands = self.runner.start();
        self.run(commands);
        self
    }

    /// Closes the app and opens it again on the same store and shelf.
    fn reopened(self) -> Self {
        let mut again = Self::new(self.runner.context().metrics());
        again.clock = self.clock.clone();
        again.runner = AppRunner::with_metrics(
            CalendarApp::new(Box::new(Shared(self.clock))),
            self.runner.context().metrics(),
        );
        again.store = self.store;
        again.shelf = self.shelf;
        again.network = self.network;
        again.offline = self.offline;
        again.start()
    }

    fn tap(&mut self, name: &str) {
        let commands = self.runner.action(action_id(name));
        self.run(commands);
    }

    fn tap_action(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.run(commands);
    }

    fn type_text(&mut self, text: &str) {
        let commands = self.runner.type_text(text);
        self.run(commands);
    }

    fn wait(&mut self, minutes: u64) {
        for _ in 0..minutes {
            self.clock
                .advance(Duration::from_secs(60))
                .expect("a later time");
            let tick = self.app().tick.expect("the clock is running");
            let commands = self
                .runner
                .task_outcome(tick, TaskOutcome::Completed(Vec::new()));
            self.run(commands);
        }
    }

    fn run(&mut self, commands: Vec<Command>) {
        let mut queue = VecDeque::from(commands);
        while let Some(command) = queue.pop_front() {
            let more = match command {
                Command::SetScreen(screen) => {
                    self.said.push_str(&format!("{screen:?}\n"));
                    self.screen = Some(screen);
                    self.screens += 1;
                    continue;
                }
                Command::Log { message, .. } => {
                    self.said.push_str(&message);
                    continue;
                }
                Command::Store(request) => {
                    let result = self.stored(request);
                    self.runner.store_result(result)
                }
                Command::Spawn { task, work } => match work {
                    Task::Fetch { url, .. } => {
                        self.asked.push(url.clone());
                        let outcome = if self.offline {
                            TaskOutcome::Failed(TaskError::Offline)
                        } else {
                            match self.network.get(&url) {
                                Some(bytes) => TaskOutcome::Completed(bytes.clone()),
                                None => TaskOutcome::Failed(TaskError::NotFound),
                            }
                        };
                        self.runner.task_outcome(task, outcome)
                    }
                    // The minute goes by when a test says so. Any other sleep
                    // is the wait before a second try.
                    Task::Sleep { .. } if self.app().tick == Some(task) => continue,
                    _ => self
                        .runner
                        .task_outcome(task, TaskOutcome::Completed(Vec::new())),
                },
                _ => continue,
            };
            queue.extend(more);
        }
    }

    fn stored(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { .. } if self.full => StoreResult::Denied(StoreError::NoRoom),
            StoreRequest::Save { key, value } => {
                self.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.store.get(&key).cloned(),
                key,
            },
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                ..
            } => {
                let file = self.shelf.entry(name.clone()).or_default();
                file.truncate(offset as usize);
                file.extend_from_slice(&bytes);
                StoreResult::ShelfWritten {
                    size: u32::try_from(file.len()).unwrap(),
                    name,
                }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => match self.shelf.get(&name) {
                Some(file) => {
                    let from = (offset as usize).min(file.len());
                    let to = (from + length as usize).min(file.len());
                    StoreResult::ShelfRead {
                        bytes: file[from..to].to_vec(),
                        size: u32::try_from(file.len()).unwrap(),
                        name,
                        offset,
                    }
                }
                None => StoreResult::Denied(StoreError::Missing),
            },
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            other => panic!("the app has no use for {other:?}"),
        }
    }

    fn app(&self) -> &CalendarApp {
        self.runner.app()
    }

    fn tables(&self) -> &[Table] {
        &self.app().timetable.tables.tables
    }

    /// The timetable on show.
    fn table(&self) -> &Table {
        let shown = self.app().timetable.tables.shown();
        shown.expect("a timetable")
    }

    fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen")
    }

    fn title(&self) -> String {
        self.screen()
            .top_bar
            .as_ref()
            .map(|bar| bar.title.clone())
            .unwrap_or_default()
    }

    fn says(&self, words: &str) -> bool {
        format!("{:?}", self.screen()).contains(words)
    }

    fn pictures(&self) -> usize {
        self.screen()
            .nodes
            .iter()
            .filter(|node| matches!(node, Node::Picture { .. }))
            .count()
    }

    #[track_caller]
    fn assert_fits(&self) {
        let screen = self.screen();
        let metrics = self.runner.context().metrics();
        let chrome = Chrome::for_screen(screen, false, Chrome::measuring(true).status);
        let wrong: Vec<_> = screen
            .diagnostics(&metrics, &chrome)
            .issues
            .into_iter()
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
        assert!(
            wrong.is_empty(),
            "{} at {:?}: {wrong:?}",
            self.title(),
            metrics.text_scale
        );
    }
}

fn clara(text_scale: TextScale) -> DisplayMetrics {
    DisplayMetrics {
        text_scale,
        ..kobo_sdk::CLARA_BW_METRICS
    }
}

/// A reader with both calendars in from their files.
fn with_files(metrics: DisplayMetrics) -> Reader {
    let mut reader = Reader::new(metrics);
    reader.send("family", "ics", FAMILY);
    reader.send("work", "ics", WORK);
    reader.start()
}

/// A reader with both calendars in from their links.
fn with_links() -> Reader {
    let mut reader = Reader::new(clara(TextScale::Default));
    for (link, text) in [("private-aaaa", FAMILY), ("private-bbbb", WORK)] {
        reader.network.insert(
            format!("https://calendar.example/{link}/basic.ics"),
            text.as_bytes().to_vec(),
        );
    }
    reader.send("calendars", "txt", LINKS);
    reader.start()
}

#[test]
fn the_first_opening_says_there_are_no_calendars_and_still_shows_the_month() {
    let mut reader = Reader::new(clara(TextScale::Default)).start();
    assert_eq!(reader.title(), "Wednesday 16 December");
    assert!(reader.says("No calendars yet"));
    for way in ["Add a calendar", "Add a timetable"] {
        assert!(reader.says(way), "{way}");
    }
    reader.tap("month");
    assert_eq!(reader.title(), "December 2026");
    assert_eq!(reader.pictures(), 6);
    reader.tap("calendars");
    // The hyphens of a command are of the kind that does not break a line.
    assert!(reader.says("kobo send FILE"));
}

#[test]
fn a_sent_list_of_links_is_read_fetched_and_deleted() {
    let reader = with_links();
    let names: Vec<String> = reader
        .app()
        .book
        .sources
        .iter()
        .map(state::Source::title)
        .collect();
    assert_eq!(names, ["Family", "Work"]);
    assert_eq!(reader.app().calendars.len(), 2);
    assert_eq!(reader.asked.len(), 2);
    let left: Vec<&String> = reader.shelf.keys().collect();
    assert_eq!(left, ["cal-1-0.ics", "cal-2-0.ics", kobo_inbox::MANIFEST]);
}

#[test]
fn no_part_of_a_link_is_ever_drawn_or_logged() {
    let mut reader = with_links();
    for name in ["week", "month", "calendars", "calendar-1", "refresh"] {
        reader.tap(name);
    }
    reader.offline = true;
    reader.tap("refresh");
    reader.offline = false;
    reader.network.clear();
    reader.tap("refresh");
    assert!(reader.says("no longer opens the calendar"));
    reader.send(
        "more",
        "txt",
        "https://user:hush@calendar.example/private-cccc/x.ics",
    );
    reader.tap("add");
    reader.tap("look");
    assert!(reader.says("Line 1 of more has a user name in its link"));
    for secret in ["private-", "calendar.example", "hush"] {
        assert!(!reader.said.contains(secret), "{secret} was said");
    }
    // The files are named by number, so a listing of them says nothing.
    assert!(reader.shelf.keys().all(|name| !name.contains("private")));
}

#[test]
fn the_copies_are_there_without_a_network_and_say_how_old_they_are() {
    let mut reader = with_links();
    reader.offline = true;
    reader
        .clock
        .advance(Duration::from_secs(24 * 3600))
        .expect("a later time");
    let mut reader = reader.reopened();
    assert_eq!(reader.title(), "Thursday 17 December");
    assert!(reader.pictures() > 2);
    assert!(reader.says("Last copy yesterday at 11:20. The reader is not on a network."));
    // It is asked for again by itself once there is a network.
    reader.offline = false;
    reader.wait(11);
    assert!(reader.says("Last copy today at 11:30."));
}

#[test]
fn a_new_copy_replaces_the_old_file_only_after_it_is_written() {
    let mut reader = with_links();
    reader.network.insert(
        "https://calendar.example/private-aaaa/basic.ics".to_owned(),
        FAMILY.replace("Swimming", "Diving").into_bytes(),
    );
    reader.tap("calendars");
    reader.tap("refresh");
    let family = &reader.app().book.sources[0];
    assert_eq!(family.slot, Some(1));
    assert!(reader.shelf.contains_key("cal-1-1.ics"));
    assert!(!reader.shelf.contains_key("cal-1-0.ics"));
    // The other calendar said nothing new, so its file was left alone.
    assert_eq!(reader.app().book.sources[1].slot, Some(0));
}

#[test]
fn an_answer_that_is_not_a_calendar_keeps_the_copy_there_was() {
    let mut reader = with_links();
    for bytes in reader.network.values_mut() {
        *bytes = b"<html>Sign in</html>".to_vec();
    }
    reader.tap("calendars");
    reader.tap("refresh");
    assert_eq!(reader.app().calendars.len(), 2);
    reader.tap("calendar-1");
    assert!(reader.says("a page that is not a calendar"));
}

#[test]
fn a_copy_damaged_on_the_shelf_is_reported_and_fetched_again() {
    let mut reader = with_links();
    reader
        .shelf
        .insert("cal-1-0.ics".to_owned(), b"BEGIN:VCALENDAR\r\n".to_vec());
    let reader = reader.reopened();
    assert_eq!(reader.app().calendars.len(), 2);
    assert!(reader.app().failures.is_empty());
}

#[test]
fn a_file_that_cannot_be_read_is_said_to_be_so_and_not_kept() {
    let mut reader = Reader::new(clara(TextScale::Default));
    reader.send("holiday", "ics", "This is a letter.");
    let reader = reader.start();
    assert!(reader.says("holiday: This is not a calendar file."));
    assert!(reader.app().book.sources.is_empty());
    assert_eq!(reader.shelf.len(), 1);
}

#[test]
fn the_same_file_sent_again_brings_its_calendar_up_to_date() {
    let mut reader = with_files(clara(TextScale::Default));
    reader.send("family", "ics", &FAMILY.replace("Swimming", "Diving"));
    reader.tap("calendars");
    reader.tap("add");
    reader.tap("look");
    assert_eq!(reader.app().book.sources.len(), 2);
    assert!(reader.says("brought up to date"));
}

#[test]
fn checking_for_a_file_that_has_not_come_gives_an_answer() {
    let mut reader = Reader::new(clara(TextScale::Default)).start();
    reader.tap("add");
    reader.tap("look");
    assert!(reader.says("No new file has come from the computer."));
}

#[test]
fn a_day_opened_from_a_month_goes_back_to_that_month() {
    let mut reader = with_files(clara(TextScale::Default));
    reader.tap("month");
    reader.tap("later");
    assert_eq!(reader.title(), "January 2027");
    let day = Day::new(2027, 1, 5).expect("a real day");
    reader.tap_action(diary::day_action(day));
    assert_eq!(reader.title(), "Tuesday 5 January 2027");
    reader.tap("later");
    assert_eq!(reader.title(), "Wednesday 6 January 2027");
    reader.tap_action(ActionId::BACK);
    assert_eq!(reader.title(), "January 2027");
    // The name of the page already on show leads back to the present.
    reader.tap("month");
    assert_eq!(reader.title(), "December 2026");
}

#[test]
fn an_event_opens_with_all_that_is_known_of_it() {
    let mut reader = with_files(clara(TextScale::Default));
    let at = reader
        .app()
        .agenda
        .as_ref()
        .expect("the events")
        .on(Day::new(2026, 12, 16).expect("a real day"))
        .iter()
        .position(|item| item.event.title == "School play")
        .expect("the play");
    reader.tap_action(diary::event_action(at));
    for words in [
        "School play",
        "15:30 to 16:45",
        "School hall",
        "Bring a coat",
        "Family",
    ] {
        assert!(reader.says(words), "{words}");
    }
    let reader = reader.reopened();
    assert!(reader.says("School play"), "it opens where it was left");
}

#[test]
fn opening_the_app_the_next_morning_shows_the_new_day() {
    let mut reader = with_files(clara(TextScale::Default));
    reader.tap("week");
    assert_eq!(reader.title(), "14 to 20 December 2026");
    reader
        .clock
        .advance(Duration::from_secs(6 * 24 * 3600))
        .expect("a later time");
    let reader = reader.reopened();
    assert_eq!(reader.title(), "21 to 27 December 2026");
}

#[test]
fn a_page_left_open_moves_on_at_midnight_and_is_not_redrawn_before() {
    let mut reader = with_files(clara(TextScale::Default));
    reader.said.clear();
    reader.wait(60 * 3);
    // Budget review ended at 12:00 and began before; nothing else changed.
    assert_eq!(reader.said.lines().count(), 1);
    reader.wait(60 * 10);
    assert_eq!(reader.title(), "Thursday 17 December");
}

#[test]
fn weeks_can_begin_on_sunday() {
    let mut reader = with_files(clara(TextScale::Default));
    reader.tap("calendars");
    reader.tap("settings");
    reader.tap("sunday");
    reader.tap("week");
    assert_eq!(reader.title(), "13 to 19 December 2026");
}

#[test]
fn a_hidden_calendar_leaves_the_pages_and_a_removed_one_the_reader() {
    let mut reader = with_files(clara(TextScale::Default));
    reader.tap("calendars");
    reader.tap("calendar-2");
    reader.tap("show");
    reader.tap("week");
    assert!(reader
        .app()
        .agenda
        .as_ref()
        .is_some_and(|agenda| agenda.items.iter().all(|item| item.source == 1)));
    reader.tap("calendars");
    reader.tap("calendar-2");
    reader.tap("remove");
    assert!(reader.says("Remove Work?"));
    reader.tap("remove-now");
    assert_eq!(reader.app().book.sources.len(), 1);
    assert!(!reader.shelf.contains_key("cal-2-0.ics"));
}

#[test]
fn the_page_is_kept_on_show_only_when_asked() {
    let mut reader = with_files(clara(TextScale::Default));
    assert_eq!(reader.app().awake_asked, None);
    reader.tap("calendars");
    reader.tap("settings");
    let commands = reader.runner.action(action_id("stay"));
    assert!(commands.iter().any(|command| matches!(
        command,
        Command::Device(DeviceRequest::KeepAwake { seconds: 900 })
    )));
}

#[test]
fn a_reader_that_has_lost_the_date_says_so() {
    let reader = Reader::new(clara(TextScale::Default));
    reader.clock.set_wall(86_400_000, 0).expect("a real time");
    let reader = reader.start();
    assert!(reader.says("The reader does not know the date"));
}

#[test]
fn every_screen_fits_at_every_text_size() {
    for scale in TextScale::STEPS {
        let mut reader = Reader::new(clara(scale)).start();
        reader.assert_fits();
        for name in ["week", "month", "calendars"] {
            reader.tap(name);
            reader.assert_fits();
        }
        for _ in 0..3 {
            reader.tap(screens::PAGE_NEXT);
            reader.assert_fits();
        }

        let mut reader = with_files(clara(scale));
        reader.assert_fits();
        for name in [
            "later",
            "week",
            "later",
            "month",
            "later",
            "calendars",
            "settings",
            "stay",
            screens::PAGE_NEXT,
            "calendars",
            "add",
            screens::PAGE_NEXT,
            "calendars",
            "calendar-1",
            screens::PAGE_NEXT,
            "remove",
        ] {
            reader.tap(name);
            reader.assert_fits();
        }
        reader.tap("keep");
        reader.tap("today");
        for at in 0..4 {
            reader.tap_action(diary::event_action(at));
            reader.assert_fits();
            reader.tap(screens::PAGE_NEXT);
            reader.assert_fits();
            reader.tap_action(ActionId::BACK);
        }
    }
}

#[test]
fn a_date_at_the_top_is_shortened_and_never_cut_off() {
    for scale in TextScale::STEPS {
        let mut reader = with_files(clara(scale));
        for name in ["today", "later", "week", "later", "month"] {
            reader.tap(name);
            let metrics = reader.runner.context().metrics();
            let layout = reader
                .screen()
                .layout_with(&metrics, &Chrome::measuring(true));
            let drawn = layout
                .nodes
                .iter()
                .find(|node| node.kind == kobo_ui::LayoutKind::TopBarTitle)
                .expect("a title");
            assert_eq!(drawn.text_lines, [reader.title()], "{scale:?}");
        }
    }
}
