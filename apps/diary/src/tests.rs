//! The diary run whole, against a store kept in memory.

use super::*;
use kobo_sdk::clock::{Error as ClockError, Snapshot};
use kobo_sdk::{
    AppRunner, Chrome, Command, DeviceRequest, DisplayMetrics, Key, KeyPress, LayoutIssueKind,
    Screen, StoreError, StoreRequest, TextScale, CLARA_BW_METRICS,
};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

/// Friday 25 December 2026, ten in the morning.
const CHRISTMAS: u64 = 1_798_192_800_000;
const A_DAY: u64 = 86_400_000;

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

/// A reader with the diary on it.
struct Reader {
    clock: Hands,
    metrics: DisplayMetrics,
    runner: AppRunner<Diary>,
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    screen: Option<Screen>,
    refuse_writes: bool,
    refuse_list: bool,
    loads: usize,
}

impl Reader {
    fn new() -> Self {
        Self::on(CLARA_BW_METRICS, BTreeMap::new())
    }

    fn on(metrics: DisplayMetrics, store: BTreeMap<String, Vec<u8>>) -> Self {
        let clock = Hands(Arc::new(Mutex::new(CHRISTMAS)));
        let mut reader = Self {
            runner: AppRunner::with_metrics(Diary::with_clock(Box::new(clock.clone())), metrics),
            clock,
            metrics,
            store,
            shelf: BTreeMap::new(),
            screen: None,
            refuse_writes: false,
            refuse_list: false,
            loads: 0,
        };
        reader.start();
        reader
    }

    fn start(&mut self) {
        let commands = self.runner.start();
        self.run(commands);
    }

    /// Stops the diary without a word, as a flat battery does, and opens it
    /// again on what reached the store.
    fn restart(&mut self) {
        self.runner = AppRunner::with_metrics(
            Diary::with_clock(Box::new(self.clock.clone())),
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
                self.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => {
                self.loads += 1;
                StoreResult::Loaded {
                    value: self.store.get(&key).cloned(),
                    key,
                }
            }
            StoreRequest::Forget { key } => {
                self.store.remove(&key);
                StoreResult::Forgotten { key }
            }
            StoreRequest::List if self.refuse_list => StoreResult::Denied(StoreError::Unwritable),
            StoreRequest::List => StoreResult::Keys(self.store.keys().cloned().collect()),
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => match self.shelf.get(&name) {
                Some(bytes) => {
                    let start = usize::try_from(offset).expect("an offset");
                    let end = (start + usize::try_from(length).expect("a length")).min(bytes.len());
                    StoreResult::ShelfRead {
                        offset,
                        bytes: bytes[start..end].to_vec(),
                        size: u32::try_from(bytes.len()).expect("a size"),
                        name,
                    }
                }
                None => StoreResult::Denied(StoreError::Missing),
            },
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            other => panic!("the diary asked for {other:?}"),
        }
    }

    fn tap(&mut self, name: &str) {
        self.act(action_id(name));
    }

    fn act(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.run(commands);
    }

    fn keys(&mut self, text: &str) {
        let commands = self.runner.type_keys(text);
        self.run(commands);
    }

    fn press(&mut self, key: Key) {
        let commands = self.runner.key(KeyPress::plain(key));
        self.run(commands);
    }

    fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen")
    }

    /// Everything drawn, in order. A command is drawn with hyphens that do not
    /// break across lines, and is read here as it would be typed.
    fn says(&self) -> String {
        self.screen()
            .layout_with(&self.metrics, &Chrome::measuring(true))
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect::<Vec<_>>()
            .join(" ")
            .replace('\u{2011}', "-")
    }

    fn write(&mut self, words: &str) {
        self.tap(WRITE);
        self.keys(words);
        self.press(Key::Enter);
    }

    fn view(&self) -> View {
        self.runner.app().view
    }

    /// Fails when something on the screen is cut off or too small to touch.
    fn check(&self, what: &str) {
        let found = self
            .screen()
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
}

fn leaf(month: u8, day: u8) -> Leaf {
    Leaf::new(month, day).expect("a day of the year")
}

/// A store holding `entries`, as the diary writes it.
fn kept(entries: &[(u16, Leaf, &str)]) -> BTreeMap<String, Vec<u8>> {
    let mut book = Book::default();
    for (year, leaf, words) in entries {
        assert!(book.write(*year, *leaf, words));
    }
    book.all()
        .map(|month| (month.key(), book.record(month).expect("a record")))
        .collect()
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
fn a_new_diary_opens_on_today_and_says_what_it_will_hold() {
    let reader = Reader::new();
    let says = reader.says();
    assert!(says.contains("25 December"), "{says}");
    assert!(says.contains("Today, Friday"), "{says}");
    assert!(says.contains("2030"), "{says}");
    assert!(says.contains("kobo send FILE --to diary"), "{says}");
}

#[test]
fn an_entry_is_kept_through_a_flat_battery() {
    let mut reader = Reader::new();
    reader.write("Snow at last. Walked to the mill and back.");
    assert!(reader.says().contains("Snow at last."));
    assert!(!reader.says().contains("kobo send"));
    reader.restart();
    assert!(reader.says().contains("Walked to the mill and back."));
}

#[test]
fn a_word_is_safe_as_soon_as_it_ends() {
    let mut reader = Reader::new();
    reader.tap(WRITE);
    reader.keys("Snow at la");
    reader.restart();
    assert_eq!(
        reader.runner.app().book.entry(2026, leaf(12, 25)),
        Some("Snow at")
    );
}

#[test]
fn the_keys_on_the_panel_write_the_same_entry() {
    let mut reader = Reader::new();
    reader.tap(WRITE);
    for key in [
        "kb.r1c1",
        "kb.r2c5",
        "kb.r0c8",
        "kb.r0c1",
        "kb.r1c1",
        "kb.backspace",
    ] {
        reader.tap(key);
    }
    reader.tap("kb.enter");
    assert_eq!(reader.view(), View::Day);
    assert_eq!(
        reader.runner.app().book.entry(2026, leaf(12, 25)),
        Some("snow")
    );
}

#[test]
fn typing_on_todays_page_starts_the_entry_without_a_tap() {
    let mut reader = Reader::new();
    reader.keys("Snow.");
    assert_eq!(reader.view(), View::Writing);
    assert!(!reader.runner.app().writing.as_ref().expect("writing").keys);
    reader.tap(KEYS);
    assert!(reader.runner.app().writing.as_ref().expect("writing").keys);
    reader.press(Key::Escape);
    assert!(reader.says().contains("Snow."));
}

#[test]
fn an_entry_stops_at_the_length_five_years_can_be_read_together_at() {
    let mut reader = Reader::new();
    reader.tap(WRITE);
    reader.keys(&"word ".repeat(120));
    let writing = reader.runner.app().writing.as_ref().expect("writing");
    assert_eq!(writing.text.chars().count(), MAX_TYPED);
    assert!(reader.says().contains("0 left"));
}

#[test]
fn rubbing_everything_out_leaves_no_entry() {
    let mut reader = Reader::new();
    reader.write("Snow");
    reader.tap(WRITE);
    for _ in 0..4 {
        reader.press(Key::Backspace);
    }
    reader.press(Key::Enter);
    assert!(reader.runner.app().book.is_empty());
    assert!(!reader.store.contains_key("m2026-12"));
}

#[test]
fn the_same_day_of_other_years_is_on_the_page() {
    let mut reader = Reader::on(
        CLARA_BW_METRICS,
        kept(&[
            (2024, leaf(12, 25), "Rain, and a fallen tree."),
            (2025, leaf(12, 25), "Everyone here for lunch."),
            (2025, leaf(12, 26), "Quiet."),
        ]),
    );
    let says = reader.says();
    let tree = says.find("a fallen tree").expect("2024");
    let lunch = says.find("Everyone here").expect("2025");
    assert!(tree < lunch, "{says}");
    assert!(!says.contains("Quiet."));
    reader.tap(DAY_AFTER);
    assert!(reader.says().contains("Quiet."));
    assert!(reader.says().contains("26 December"));
}

#[test]
fn moving_to_the_next_day_of_a_month_reads_nothing_again() {
    let mut reader = Reader::on(
        CLARA_BW_METRICS,
        kept(&[(2025, leaf(12, 24), "a"), (2025, leaf(12, 25), "b")]),
    );
    let before = reader.loads;
    reader.tap(DAY_BEFORE);
    reader.tap(DAY_AFTER);
    assert_eq!(reader.loads, before);
}

#[test]
fn after_five_years_this_year_stays_on_the_page_with_the_four_before_it() {
    let entries = (2020..=2026)
        .map(|year| (year, leaf(12, 25), "Something."))
        .collect::<Vec<_>>();
    let mut reader = Reader::on(CLARA_BW_METRICS, kept(&entries));
    assert_eq!(
        reader.runner.app().years(leaf(12, 25)),
        [2022, 2023, 2024, 2025, 2026]
    );
    reader.tap(MORE);
    assert!(reader.says().contains("Years before 2022"));
    reader.tap(EARLIER_YEARS);
    assert_eq!(
        reader.runner.app().years(leaf(12, 25)),
        [2020, 2021, 2022, 2023, 2024]
    );
    reader.tap(TODAY);
    assert!(reader.runner.app().on_today());
}

#[test]
fn a_leap_day_shows_only_the_years_that_had_one() {
    let mut reader = Reader::on(
        CLARA_BW_METRICS,
        kept(&[(2024, leaf(2, 29), "An extra day.")]),
    );
    reader.tap(DATES);
    reader.tap(MONTH_AFTER);
    reader.tap(MONTH_AFTER);
    assert!(reader
        .says()
        .contains("Shaded dates have something written."));
    reader.tap("date-29");
    assert_eq!(reader.runner.app().years(leaf(2, 29)), [2024, 2028]);
    assert!(reader.says().contains("An extra day."));
}

#[test]
fn a_past_year_is_written_from_the_menu_and_a_day_to_come_is_not() {
    let mut reader = Reader::on(CLARA_BW_METRICS, kept(&[(2025, leaf(1, 1), "First.")]));
    reader.tap(DAY_AFTER);
    reader.tap(OTHER_YEAR);
    // The 26th has come in 2025 and not yet in 2026.
    assert_eq!(reader.runner.app().choices(Choosing::Write), [2025]);
    reader.tap("year-2025");
    reader.keys("Remembered late.");
    reader.press(Key::Enter);
    assert_eq!(
        reader.runner.app().book.entry(2025, leaf(12, 26)),
        Some("Remembered late.")
    );
}

#[test]
fn an_entry_is_deleted_only_after_it_is_asked_about() {
    let mut reader = Reader::new();
    reader.write("Snow");
    reader.tap(DELETE);
    reader.tap("year-2026");
    assert!(reader.says().contains("Delete this entry?"));
    reader.tap(DELETE_NO);
    assert!(reader.says().contains("Snow"));
    reader.tap(DELETE);
    reader.tap("year-2026");
    reader.tap(DELETE_YES);
    assert!(!reader.says().contains("Snow"));
    assert!(!reader.store.contains_key("m2026-12"));
}

#[test]
fn a_month_that_cannot_be_read_is_said_and_never_written_over() {
    let mut store = kept(&[(2025, leaf(12, 25), "Fine.")]);
    store.insert("m2026-12".to_owned(), b"\x00damaged".to_vec());
    let mut reader = Reader::on(CLARA_BW_METRICS, store);
    assert!(reader
        .says()
        .contains("December 2026 could not be read. It has been left as it is."));
    reader.tap(WRITE);
    reader.keys("over it");
    assert_eq!(reader.view(), View::Day);
    assert_eq!(
        reader.store.get("m2026-12").map(Vec::as_slice),
        Some(&b"\x00damaged"[..])
    );
}

#[test]
fn a_store_that_will_not_say_what_it_holds_opens_nothing() {
    let mut reader = Reader::new();
    reader.refuse_list = true;
    reader.restart();
    assert!(reader.says().contains("Your diary could not be opened"));
    reader.check("the closed diary");
    reader.refuse_list = false;
    reader.tap(TRY_AGAIN);
    assert_eq!(reader.view(), View::Day);
}

#[test]
fn a_failed_write_is_said_and_tried_again() {
    let mut reader = Reader::new();
    reader.refuse_writes = true;
    reader.write("Snow");
    assert!(reader.says().contains("could not be saved"));
    reader.refuse_writes = false;
    reader.tap(SAVE_AGAIN);
    assert!(!reader.says().contains("could not be saved"));
    reader.restart();
    assert!(reader.says().contains("Snow"));
}

#[test]
fn a_reader_that_has_lost_the_date_is_not_written_on() {
    let mut reader = Reader::new();
    *reader.clock.0.lock().expect("a clock") = 0;
    reader.restart();
    assert!(
        reader.says().contains("date is 1 January 1970"),
        "{}",
        reader.says()
    );
    reader.tap(WRITE);
    assert_eq!(reader.view(), View::Day);
}

#[test]
fn a_diary_left_open_overnight_wakes_on_the_new_day() {
    let mut reader = Reader::new();
    let commands = reader.runner.suspend();
    reader.run(commands);
    *reader.clock.0.lock().expect("a clock") += A_DAY;
    let commands = reader.runner.resume();
    reader.run(commands);
    assert!(reader.says().contains("26 December"));
}

#[test]
fn the_page_left_open_comes_back_the_same_day_and_today_the_next() {
    let mut reader = Reader::new();
    reader.write("Snow");
    reader.tap(DAY_BEFORE);
    reader.tap(DAY_BEFORE);
    reader.restart();
    assert_eq!(reader.runner.app().leaf, leaf(12, 23));
    *reader.clock.0.lock().expect("a clock") += A_DAY;
    reader.restart();
    assert_eq!(reader.runner.app().leaf, leaf(12, 26));
}

#[test]
fn a_place_from_an_older_version_or_a_damaged_one_opens_on_today() {
    for bytes in [&b"12-01"[..], b"{\"month\":12,\"day\":1}", b""] {
        assert_eq!(decode_place(Some(bytes)), None);
    }
    assert_eq!(decode_place(None), None);
    assert_eq!(
        decode_place(Some(&encode_place(leaf(2, 29), 20_000))),
        Some((leaf(2, 29), 20_000))
    );
}

#[test]
fn a_word_is_found_in_any_year_newest_first() {
    let mut reader = Reader::on(
        CLARA_BW_METRICS,
        kept(&[
            (2024, leaf(3, 1), "Planted the Mint by the wall."),
            (2025, leaf(6, 9), "Rain."),
            (2026, leaf(5, 2), "The mint has taken over."),
        ]),
    );
    reader.tap(FIND);
    let commands = reader.runner.type_text("mint");
    reader.run(commands);
    let says = reader.says();
    assert!(says.contains("In 2 entries."), "{says}");
    let newer = says.find("has taken over").expect("2026");
    let older = says.find("Planted the Mint").expect("2024");
    assert!(newer < older, "{says}");
    reader.tap("hit-1");
    assert_eq!(reader.runner.app().leaf, leaf(3, 1));
    assert!(reader.says().contains("by the wall"));
    reader.act(ActionId::BACK);
    assert_eq!(reader.view(), View::Found);
    reader.act(ActionId::BACK);
    assert_eq!(reader.view(), View::Day);
}

#[test]
fn the_words_round_a_find_start_and_end_at_words() {
    let long = "The morning was dull but by the afternoon the whole harbour was out on the water \
                in boats of every size and nobody wanted to go in for tea until it was dark";
    let shown = around(long, "HARBOUR").expect("a find");
    assert!(shown.starts_with("…"), "{shown}");
    assert!(shown.contains("harbour"), "{shown}");
    for word in shown.trim_matches('…').split(' ') {
        assert!(long.split_whitespace().any(|real| real == word), "{word}");
    }
    assert_eq!(around("Rain.", "snow"), None);
    assert_eq!(around("İstanbul", "istanbul").as_deref(), Some("İstanbul"));
}

#[test]
fn a_sent_diary_goes_in_and_its_file_is_removed() {
    let mut reader = Reader::new();
    reader.write("Mine.");
    let text = b"### 25 December 2025\n\nLast year.\n\n### 25 December 2026\n\nTheirs.\n".to_vec();
    let sha256 = "a".repeat(64);
    let sent = kobo_inbox::Sent {
        file: kobo_inbox::file_name(&sha256, "md"),
        title: "Old diary".to_owned(),
        kind: "md".to_owned(),
        bytes: u64::try_from(text.len()).expect("a size"),
        sha256,
    };
    reader.shelf.insert(sent.file.clone(), text);
    reader.shelf.insert(
        kobo_inbox::MANIFEST.to_owned(),
        kobo_inbox::encode(std::slice::from_ref(&sent)),
    );
    let commands = reader.runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
    reader.run(commands);
    let says = reader.says();
    assert!(says.contains("Added 1 entry from Old diary."), "{says}");
    assert!(says.contains("Last year."), "{says}");
    assert!(says.contains("Mine."), "{says}");
    assert!(!reader.shelf.contains_key(&sent.file));
    reader.restart();
    assert!(!reader.says().contains("Added"));
    assert!(reader.says().contains("Last year."));
}

#[test]
fn a_copy_is_offered_with_every_entry_in_it() {
    let mut reader = Reader::new();
    reader.write("Snow");
    reader.tap(COPY);
    assert_eq!(reader.view(), View::Copy);
    assert!(reader.says().contains("Save copy"));
    reader.check("the copy");
}

#[test]
fn every_screen_fits_every_reader_at_its_own_and_the_largest_type() {
    let long = "The whole harbour was out on the water in boats of every size. ".repeat(7);
    let long = long.trim_end();
    let full = (2022..=2026)
        .flat_map(|year| (1..=31).map(move |day| (year, Leaf::new(12, day).expect("a day"), long)))
        .collect::<Vec<_>>();
    let full = kept(&full);
    let short = kept(&[(2025, leaf(12, 25), "Rain."), (2026, leaf(12, 25), "Snow.")]);
    for metrics in panels() {
        let reader = Reader::on(metrics, BTreeMap::new());
        reader.check("a new diary");
        for store in [&short, &full] {
            let mut reader = Reader::on(metrics, store.clone());
            let mut pages = 0;
            while reader.runner.app().leaf == leaf(12, 25) && pages < 40 {
                reader.check("a day");
                reader.tap(TURN_ON);
                pages += 1;
            }
            assert!(pages < 40, "the day never ended on {metrics:?}");
            reader.tap(TODAY);
            reader.tap(MORE);
            reader.check("the menu");
            reader.tap(MORE);
            reader.tap(WRITE);
            reader.check("writing with the keys");
            reader.keys("a");
            reader.check("writing with a keyboard");
            reader.press(Key::Enter);
            reader.tap(OTHER_YEAR);
            reader.check("choosing a year");
            reader.act(ActionId::BACK);
            reader.tap(DATES);
            reader.check("the dates");
            reader.act(ActionId::BACK);
            reader.tap(FIND);
            let commands = reader.runner.type_text("a");
            reader.run(commands);
            reader.check("what was found");
        }
    }
}

#[test]
fn the_keyboard_asked_for_a_word_is_the_readers_own() {
    let mut reader = Reader::new();
    reader.write("Snow");
    let commands = reader.runner.action(action_id(FIND));
    assert!(commands
        .iter()
        .any(|command| matches!(command, Command::Device(DeviceRequest::TypeText { .. }))));
}
