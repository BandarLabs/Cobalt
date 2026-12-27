use super::*;
use crate::big::Weight;
use crate::notes::Shown;
use crate::time::{ClockFace, ClocksChange, Parts};
use kobo_inbox::Sent;
use kobo_sdk::clock::{self, ManualClock};
use kobo_sdk::{BannerLevel, TextScale};
use kobo_ui::{Chrome, DisplayMetrics};
use std::sync::Arc;

/// Friday 25 December 2026, 10:00 UTC.
const FRIDAY_MORNING: u64 = 1_798_156_800_000 + 10 * 3_600_000;

struct Shared(Arc<ManualClock>);

impl Clock for Shared {
    fn now(&self) -> Result<Snapshot, clock::Error> {
        self.0.now()
    }
}

fn panel(width: i32, height: i32, density: i32, scale: TextScale) -> DisplayMetrics {
    DisplayMetrics::for_panel(width, height, density, scale)
}

fn clara() -> DisplayMetrics {
    panel(1072, 1448, 300, TextScale::Default)
}

struct Reader {
    runner: AppRunner<DayBoard>,
    clock: Arc<ManualClock>,
    commands: Vec<Command>,
}

impl Reader {
    fn opened(metrics: DisplayMetrics, unix_millis: u64, settings: Option<&Settings>) -> Self {
        let clock = Arc::new(
            ManualClock::new(Snapshot {
                unix_millis,
                monotonic_millis: 1_000,
                utc_offset_minutes: 0,
            })
            .expect("a real time"),
        );
        let app = DayBoard::new(Box::new(Shared(clock.clone())));
        let mut reader = Self {
            runner: AppRunner::with_metrics(app, metrics),
            clock,
            commands: Vec::new(),
        };
        reader.commands = reader.runner.start();
        reader.answer(loaded(
            SETTINGS,
            settings.map(|settings| settings.encode().into_bytes()),
        ));
        reader
    }

    /// Answers the list, the calendar and the sent calendar, in the order the
    /// app asked for them.
    fn with(mut self, list: Option<&str>, calendar: Option<&[Note]>) -> Self {
        self.answer(loaded(LIST, list.map(|list| list.as_bytes().to_vec())));
        self.answer(loaded(
            CALENDAR,
            calendar.map(|notes| notes::encode(notes).into_bytes()),
        ));
        self.answer(StoreResult::Denied(StoreError::Missing));
        self
    }

    fn answer(&mut self, result: StoreResult) {
        let commands = self.runner.store_result(result);
        self.commands.extend(commands);
    }

    fn tap(&mut self, name: &str) {
        let commands = self.runner.action(action_id(name));
        self.commands.extend(commands);
    }

    fn back(&mut self) {
        let commands = self.runner.action(ActionId::BACK);
        self.commands.extend(commands);
    }

    fn finish(&mut self, task: TaskId, outcome: TaskOutcome) {
        let commands = self.runner.task_outcome(task, outcome);
        self.commands.extend(commands);
    }

    fn wait(&mut self, minutes: u64) {
        for _ in 0..minutes {
            self.clock
                .advance(Duration::from_secs(60))
                .expect("a later time");
            let tick = self.app().tick.expect("the clock is running");
            self.finish(tick, TaskOutcome::Completed(Vec::new()));
        }
    }

    fn app(&self) -> &DayBoard {
        self.runner.app()
    }

    fn view(&self) -> View {
        self.app().view
    }

    /// The board's words, as they were last drawn.
    fn words(&self) -> Vec<String> {
        self.app()
            .drawn
            .as_ref()
            .expect("the board is drawn")
            .blocks
            .iter()
            .flat_map(|block| block.lines.iter().map(|line| line.words.clone()))
            .collect()
    }

    fn says(&self, words: &str) -> bool {
        self.words().join(" ").contains(words)
    }

    fn screen(&self) -> Screen {
        self.commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen.clone()),
                _ => None,
            })
            .expect("a screen")
    }

    fn count(&self, wanted: impl Fn(&Command) -> bool) -> usize {
        self.commands
            .iter()
            .filter(|command| wanted(command))
            .count()
    }

    fn screens(&self) -> usize {
        self.count(|command| matches!(command, Command::SetScreen(_)))
    }
}

fn loaded(key: &str, value: Option<Vec<u8>>) -> StoreResult {
    StoreResult::Loaded {
        key: key.to_owned(),
        value,
    }
}

fn ready() -> Settings {
    Settings {
        ready: true,
        ..Settings::default()
    }
}

fn linked() -> Settings {
    Settings {
        link: Some("https://a-rather-long-calendar-host.example.org/private.ics".to_owned()),
        ..ready()
    }
}

#[test]
fn the_first_opening_shows_the_settings_and_later_ones_the_board() {
    let mut reader = Reader::opened(clara(), FRIDAY_MORNING, None).with(None, None);
    assert_eq!(reader.view(), View::Home);
    reader.tap("show-board");
    assert_eq!(reader.view(), View::Board);
    assert_eq!(
        reader.words(),
        ["Friday", "morning", "25 December 2026", "10:00"]
    );
    assert!(reader.app().settings.ready);

    let again = Reader::opened(clara(), FRIDAY_MORNING, Some(&ready())).with(None, None);
    assert_eq!(again.view(), View::Board);
}

#[test]
fn nothing_is_drawn_until_the_notes_are_known() {
    let reader = Reader::opened(clara(), FRIDAY_MORNING, Some(&ready()));
    assert_eq!(reader.screens(), 0);
    let reader = reader.with(Some("2026-12-25 14:00 Sarah is coming"), None);
    assert_eq!(reader.screens(), 1);
    assert!(reader.says("Sarah is coming"));
}

#[test]
fn a_stray_tap_or_a_page_key_changes_nothing_on_the_board() {
    let mut reader = Reader::opened(clara(), FRIDAY_MORNING, Some(&ready())).with(None, None);
    let before = (reader.words(), reader.screens());
    for name in [
        "sideways",
        "remove-link",
        "clock-off",
        "open-link",
        "anything",
    ] {
        reader.tap(name);
    }
    assert_eq!((reader.words(), reader.screens()), before);
    assert_eq!(reader.view(), View::Board);
    assert_eq!(reader.app().settings, ready());
}

#[test]
fn the_board_changes_by_itself_through_the_day() {
    let list = "2026-12-25 12:00-12:30 Lunch with Anna";
    let mut reader = Reader::opened(clara(), FRIDAY_MORNING, Some(&ready())).with(Some(list), None);
    reader.wait(120);
    let words = reader.words();
    assert_eq!(words[1], "afternoon");
    assert_eq!(words[3], "12:00");
    assert!(reader.says("Now, until 12:30"));
    reader.wait(30);
    assert_eq!(reader.words().len(), 4, "the note has gone with its time");
}

#[test]
fn the_small_hours_keep_the_name_of_the_day_before() {
    let two_at_night = FRIDAY_MORNING + 16 * 3_600_000;
    let reader = Reader::opened(clara(), two_at_night, Some(&ready())).with(None, None);
    assert!(reader.says("Friday night 25 December 2026"));
    let midnight = Settings {
        at_midnight: true,
        ..ready()
    };
    let reader = Reader::opened(clara(), two_at_night, Some(&midnight)).with(None, None);
    assert!(reader.says("Saturday night 26 December 2026"));
}

#[test]
fn a_reset_clock_is_not_read_out_as_a_day() {
    let reader = Reader::opened(clara(), 86_400_000, Some(&ready())).with(None, None);
    assert!(reader.says("does not know"));
    assert!(!reader.says("1970"));
}

#[test]
fn a_calendar_that_cannot_be_read_leaves_the_board_as_it_is() {
    let kept = [Note {
        title: "Sarah is coming".to_owned(),
        start: Moment {
            day: Day {
                year: 2026,
                month: 12,
                day: 25,
            },
            minute: 14 * 60,
        },
        end: None,
        all_day: false,
    }];
    let mut reader =
        Reader::opened(clara(), FRIDAY_MORNING, Some(&linked())).with(None, Some(&kept));
    let before = reader.words();
    assert!(reader.says("Sarah is coming"));
    let fetch = reader.app().fetch.expect("the calendar is read");
    reader.finish(fetch, TaskOutcome::Failed(TaskError::NotFound));
    assert_eq!(reader.words(), before);
    assert!(reader.app().fetch.is_none());

    reader.back();
    reader.tap("open-link");
    let warned = reader.screen().nodes.iter().any(|node| {
        matches!(node, Node::Banner { level: BannerLevel::Attention, text, .. }
            if text.contains("no calendar at that link"))
    });
    assert!(warned, "the person who set it up can see why");
    // It is tried again later without anybody asking.
    reader.wait(11);
    assert!(reader.app().fetch.is_some());
}

#[test]
fn a_calendar_that_is_read_is_kept_only_when_it_changed() {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:1\r\n\
                DTSTART:20261225T140000Z\r\nDTEND:20261225T150000Z\r\n\
                SUMMARY:Sarah is coming\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let mut reader = Reader::opened(clara(), FRIDAY_MORNING, Some(&linked())).with(None, None);
    for _ in 0..2 {
        let fetch = reader.app().fetch.expect("the calendar is read");
        reader.finish(fetch, TaskOutcome::Completed(text.as_bytes().to_vec()));
        assert!(reader.says("Sarah is coming"));
        reader.wait(30);
    }
    let saves = reader.count(|command| {
        matches!(command, Command::Store(StoreRequest::Save { key, .. }) if key == CALENDAR)
    });
    assert_eq!(saves, 1);
}

#[test]
fn the_settings_put_the_board_back_when_nobody_touches_them() {
    let mut reader = Reader::opened(clara(), FRIDAY_MORNING, Some(&ready())).with(None, None);
    reader.back();
    assert_eq!(reader.view(), View::Home);
    reader.wait(1);
    assert_eq!(reader.view(), View::Board);
    reader.back();
    reader.tap("open-looks");
    reader.wait(4);
    assert_eq!(reader.view(), View::Looks);
    reader.wait(1);
    assert_eq!(reader.view(), View::Board);
}

#[test]
fn back_from_the_settings_closes_the_app() {
    let mut reader = Reader::opened(clara(), FRIDAY_MORNING, Some(&ready())).with(None, None);
    reader.back();
    reader.back();
    assert_eq!(reader.count(|command| matches!(command, Command::Exit)), 1);
}

#[test]
fn staying_awake_is_asked_for_only_once_the_board_is_up() {
    let asked = |reader: &Reader| {
        reader.count(|command| {
            matches!(
                command,
                Command::Device(DeviceRequest::KeepAwake { seconds: 900 })
            )
        })
    };
    let mut reader = Reader::opened(clara(), FRIDAY_MORNING, None).with(None, None);
    assert_eq!(asked(&reader), 0);
    reader.tap("show-board");
    assert_eq!(asked(&reader), 1);
    reader.wait(9);
    assert_eq!(asked(&reader), 1);
    reader.wait(1);
    assert_eq!(asked(&reader), 2);
}

fn sent(kind: &str, bytes: &[u8]) -> Sent {
    let sha256 = "a".repeat(64);
    Sent {
        file: kobo_inbox::file_name(&sha256, kind),
        title: "For Mum".to_owned(),
        kind: kind.to_owned(),
        bytes: bytes.len() as u64,
        sha256,
    }
}

fn whole(name: &str, bytes: &[u8]) -> StoreResult {
    StoreResult::ShelfRead {
        name: name.to_owned(),
        offset: 0,
        bytes: bytes.to_vec(),
        size: u32::try_from(bytes.len()).expect("a small file"),
    }
}

/// Opens a ready board to which one file has been sent.
fn receiving(kept: Option<&str>, bytes: &[u8]) -> (Reader, Sent) {
    let file = sent("txt", bytes);
    let mut reader = Reader::opened(clara(), FRIDAY_MORNING, Some(&ready())).with(kept, None);
    reader.answer(whole(
        kobo_inbox::MANIFEST,
        &kobo_inbox::encode(std::slice::from_ref(&file)),
    ));
    reader.answer(whole(&file.file, bytes));
    (reader, file)
}

#[test]
fn a_sent_list_is_deleted_only_after_it_has_been_kept() {
    let (mut reader, file) = receiving(None, b"2026-12-25 14:00 Sarah is coming");
    assert!(reader.says("Sarah is coming"));
    let removed = |reader: &Reader| {
        reader.count(|command| {
            matches!(command, Command::Store(StoreRequest::ShelfRemove { name }) if *name == file.file)
        })
    };
    assert_eq!(removed(&reader), 0);
    reader.answer(StoreResult::Saved {
        key: LIST.to_owned(),
    });
    assert_eq!(removed(&reader), 1);
}

#[test]
fn a_sent_list_with_no_dates_is_refused_and_the_old_one_stays() {
    let (reader, _) = receiving(Some("2026-12-25 15:00 Tea"), b"Sarah is coming");
    assert!(reader.says("Tea"));
    assert_eq!(
        reader.app().trouble.as_deref(),
        Some("For Mum: no line in it begins with a date.")
    );
}

#[test]
fn a_sent_file_with_only_a_link_sets_the_calendar() {
    let (reader, _) = receiving(None, b"webcal://calendar.example/family.ics\n");
    assert_eq!(
        reader.app().settings.link.as_deref(),
        Some("https://calendar.example/family.ics")
    );
    assert!(reader.app().fetch.is_some());
}

#[test]
fn white_letters_at_night_reverse_the_whole_picture() {
    let settings = Settings {
        white: WhiteLetters::AtNight,
        ..ready()
    };
    let white = |time: u64| {
        let reader = Reader::opened(clara(), time, Some(&settings)).with(None, None);
        reader.app().drawn.as_ref().map(|drawn| drawn.white)
    };
    assert_eq!(white(FRIDAY_MORNING), Some(false));
    assert_eq!(white(FRIDAY_MORNING + 13 * 3_600_000), Some(true));
}

fn shown(when: &str, what: &str) -> Shown {
    Shown {
        when: when.to_owned(),
        what: what.to_owned(),
    }
}

fn board_fits(faces: &Faces, room: Room, face: &board::Face) {
    let blocks = board::blocks(faces, room, face);
    let tall = board::tall(&blocks);
    assert!(tall <= room.height, "{room:?}: {tall} for {face:?}");
    let largest = blocks[0].lines[0].size;
    assert_eq!(blocks[1].lines[0].size.to_bits(), largest.to_bits());
    for line in blocks.iter().flat_map(|block| &block.lines) {
        let wide = faces.width(&line.words, line.size, line.weight);
        assert!(
            wide <= room.width - 1.9 * room.margin(),
            "{} runs off {room:?}",
            line.words
        );
        assert!(line.size <= largest);
    }
}

#[test]
fn every_board_stays_inside_the_panel_and_the_day_is_the_biggest_thing_on_it() {
    let faces = Faces::open().expect("the built-in faces");
    let notes = [
        shown(
            "Tomorrow afternoon at 12:30",
            "The district nurse is coming to change the dressing on your left leg and will ring",
        ),
        shown("Now, until 7:00 tomorrow", "Maria is here for the night"),
        shown(
            "Until 30 September",
            "Donaudampfschifffahrtsgesellschaftskapit\u{e4}nsm\u{fc}tze",
        ),
    ];
    for (width, height) in [
        (1072.0, 1448.0),
        (1448.0, 1072.0),
        (758.0, 1024.0),
        (1024.0, 758.0),
        (1404.0, 1872.0),
    ] {
        let room = Room { width, height };
        for part in ["morning", "afternoon", "evening", "night"] {
            for clock in [None, Some("12:40".to_owned())] {
                for count in 0..=board::most_notes(width > height) {
                    let face = board::Face {
                        day: "Wednesday".to_owned(),
                        part: part.to_owned(),
                        date: "September 30, 2026".to_owned(),
                        clock: clock.clone(),
                        notes: notes[..count].to_vec(),
                    };
                    board_fits(&faces, room, &face);
                }
            }
        }
        assert!(board::tall(&board::unknown(&faces, room)) <= height);
    }
}

#[test]
fn the_day_stands_in_the_same_place_whatever_day_it_is() {
    let faces = Faces::open().expect("the built-in faces");
    let room = Room {
        width: 1072.0,
        height: 1448.0,
    };
    let first = |day: &str| {
        let face = board::Face {
            day: day.to_owned(),
            part: "morning".to_owned(),
            date: "25 December 2026".to_owned(),
            clock: None,
            notes: vec![shown("Today", "Tea")],
        };
        let block = board::blocks(&faces, room, &face).remove(0);
        (block.above.to_bits(), block.lines[0].size.to_bits())
    };
    assert_eq!(first("Wednesday"), first("Friday"));
    // Capitals ten millimetres tall on a six inch panel.
    let size = f32::from_bits(first("Friday").1);
    assert!(size * 0.668 / 300.0 * 25.4 > 9.5);
}

#[test]
fn letters_leave_ink_on_the_page_and_the_margin_bare() {
    let faces = Faces::open().expect("the built-in faces");
    let block = Block {
        lines: vec![big::Line {
            // The last letter is Cyrillic, from the third face.
            words: "Friday \u{416}".to_owned(),
            size: 100.0,
            weight: Weight::Bold,
        }],
        above: 0.0,
    };
    let grey = faces.page(&[block], (600, 120), 10.0);
    assert_eq!(grey.len(), 72_000);
    assert!(grey.contains(&0) && grey.contains(&255));
    assert!(grey
        .chunks(600)
        .all(|row| row[..8].iter().all(|ink| *ink == 255)));
}

fn settings_screens_fit(metrics: DisplayMetrics, sideways: bool) {
    let settings = Settings {
        sideways,
        change: ClocksChange::NorthAmerica,
        ..linked()
    };
    let list = "2026-12-25 14:00-16:00 Sarah is coming for tea and to help with the garden\n\
                every day 08:00 Anna comes to help\nno date here\n2026-12-25 to 2026-12-30 Tom";
    let mut reader =
        Reader::opened(metrics, FRIDAY_MORNING, Some(&settings)).with(Some(list), None);
    let oriented = metrics.oriented(reader.app().orientation());
    let app = reader.runner.app_mut();
    app.awake_refused = Some(DenyReason::PolicyRejected);
    app.trouble = Some("For Mum: no line in it begins with a date.".to_owned());
    app.reading = Reading::Failed(said_of(TaskError::NotFound));
    reader.back();
    for view in [
        &[][..],
        &["open-notes"],
        &["open-notes", "open-sending"],
        &["open-link"],
        &["open-looks"],
        &["open-parts"],
        &["open-change"],
    ] {
        for step in view {
            reader.tap(step);
        }
        for page in 0..40 {
            assert_eq!(reader.app().page, page);
            let issues = reader
                .screen()
                .diagnostics(&oriented, &Chrome::measuring(true))
                .issues;
            assert!(
                issues.is_empty(),
                "{oriented:?} {view:?} {page}: {issues:?}"
            );
            reader.tap(pages::NEXT);
            if reader.app().page == page {
                break;
            }
        }
        for _ in view {
            reader.back();
        }
        assert_eq!(reader.view(), View::Home);
    }
}

#[test]
fn every_settings_screen_fits_a_clara_and_a_nia_at_every_text_size() {
    for scale in TextScale::STEPS {
        for sideways in [false, true] {
            settings_screens_fit(panel(1072, 1448, 300, scale), sideways);
            settings_screens_fit(panel(758, 1024, 212, scale), sideways);
        }
    }
}

#[test]
fn a_choice_on_the_settings_is_kept_at_once() {
    let mut reader = Reader::opened(clara(), FRIDAY_MORNING, Some(&ready())).with(None, None);
    reader.back();
    reader.tap("open-parts");
    reader.tap("morning-more");
    reader.tap("night-less");
    let parts = reader.app().settings.parts;
    assert_eq!((parts.morning, parts.night), (6 * 60 + 30, 21 * 60 + 30));
    for _ in 0..20 {
        reader.tap("morning-less");
    }
    assert_eq!(reader.app().settings.parts.morning, Parts::MORNING.0);
    reader.back();
    reader.tap("open-looks");
    reader.tap("clock-24");
    reader.tap("sideways");
    assert_eq!(reader.app().settings.clock, ClockFace::TwentyFour);
    let saved = reader
        .commands
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) if key == SETTINGS => {
                Settings::decode(&String::from_utf8_lossy(value))
            }
            _ => None,
        });
    assert_eq!(saved.as_ref(), Some(&reader.app().settings));
    let turned =
        |command: &Command| matches!(command, Command::SetOrientation(Orientation::Landscape));
    assert_eq!(reader.count(turned), 1);
}
