//! The application as the runtime drives it, with a store and a shelf that
//! answer the way the reader's do.

use super::*;
use crate::day::{Photo, MOST_WORDS};
use kobo_inbox::Sent;
use kobo_sdk::clock::{Error, ManualClock, Snapshot};
use kobo_sdk::{AppRunner, Command, Lifecycle, StoreError, StoreRequest};
use kobo_ui::{Chrome, DisplayMetrics, TextScale, CLARA_BW_METRICS};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// 09:00 on 25 December 2026 at Greenwich.
const MORNING: Snapshot = Snapshot {
    unix_millis: 1_798_189_200_000,
    monotonic_millis: 10_000,
    utc_offset_minutes: 0,
};

const NIA: DisplayMetrics = DisplayMetrics {
    width: 758,
    height: 1024,
    pixels_per_inch: 212,
    text_scale: TextScale::Default,
};

const HOUR: Duration = Duration::from_secs(3_600);

/// A clock the test can move while the application holds it.
struct Hands(Arc<ManualClock>);

impl Clock for Hands {
    fn now(&self) -> Result<Snapshot, Error> {
        self.0.now()
    }
}

struct Reader {
    runner: AppRunner<App>,
    clock: Arc<ManualClock>,
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    /// Set to refuse every save.
    full: bool,
    screen: Option<Screen>,
}

impl Reader {
    fn new(metrics: DisplayMetrics) -> Self {
        let clock = Arc::new(ManualClock::new(MORNING).expect("a valid clock"));
        Self {
            runner: AppRunner::with_metrics(App::new(Box::new(Hands(clock.clone()))), metrics),
            clock,
            store: BTreeMap::new(),
            shelf: BTreeMap::new(),
            full: false,
            screen: None,
        }
    }

    fn open(mut self) -> Self {
        let commands = self.runner.start();
        self.answer(commands);
        self
    }

    /// Opens the app again over what it saved.
    fn again(self) -> Self {
        let mut next = Self::new(CLARA_BW_METRICS);
        next.store = self.store;
        next.shelf = self.shelf;
        next.open()
    }

    fn answer(&mut self, commands: Vec<Command>) {
        let mut waiting: std::collections::VecDeque<Command> = commands.into();
        while let Some(command) = waiting.pop_front() {
            match command {
                Command::SetScreen(screen) => self.screen = Some(screen),
                Command::Store(request) => {
                    let result = self.keep(request);
                    waiting.extend(self.runner.store_result(result));
                }
                _ => {}
            }
        }
    }

    fn keep(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { .. } if self.full => StoreResult::Denied(StoreError::TooFull),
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
                file.extend(bytes);
                StoreResult::ShelfWritten {
                    name,
                    size: file.len() as u32,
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
                        name,
                        offset,
                        bytes: file[from..to].to_vec(),
                        size: file.len() as u32,
                    }
                }
                None => StoreResult::Denied(StoreError::Missing),
            },
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            _ => StoreResult::Denied(StoreError::BadKey),
        }
    }

    fn tap(&mut self, name: &str) {
        let commands = self.runner.action(action_id(name));
        self.answer(commands);
    }

    fn back(&mut self) {
        let commands = self.runner.action(ActionId::BACK);
        self.answer(commands);
    }

    /// Taps Done after long enough for the last tap to have been answered.
    fn done(&mut self) {
        self.clock
            .advance(Duration::from_secs(5))
            .expect("a later moment");
        self.tap("done");
    }

    fn come_back(&mut self) {
        let commands = self.runner.lifecycle(Lifecycle::Foreground);
        self.answer(commands);
    }

    fn type_text(&mut self, text: &str) {
        let commands = self.runner.type_text(text);
        self.answer(commands);
    }

    fn app(&self) -> &App {
        self.runner.app()
    }

    fn saved(&self) -> Book {
        Book::decode(&self.store[SAVED]).expect("a saved book")
    }

    /// Puts a file on the shelf the way the computer does.
    fn send(&mut self, title: &str, digit: char, bytes: &[u8]) -> String {
        let sha256 = digit.to_string().repeat(64);
        let sent = Sent {
            file: kobo_inbox::file_name(&sha256, "png"),
            title: title.to_owned(),
            kind: "png".to_owned(),
            bytes: bytes.len() as u64,
            sha256,
        };
        let name = sent.file.clone();
        self.shelf.insert(name.clone(), bytes.to_vec());
        let mut list = self
            .shelf
            .get(kobo_inbox::MANIFEST)
            .map(|bytes| kobo_inbox::decode(bytes).expect("a list"))
            .unwrap_or_default();
        list.push(sent);
        self.shelf
            .insert(kobo_inbox::MANIFEST.to_owned(), kobo_inbox::encode(&list));
        name
    }

    /// Uses the first saved day, which is Morning.
    fn with_morning(mut self) -> Self {
        self.tap("change-day");
        self.tap("kept");
        self.tap("kept-0");
        self.tap("use-day");
        self.back();
        self
    }
}

fn photo() -> Vec<u8> {
    let grey: Vec<u8> = (0..300 * 200).map(|place| (place % 200) as u8).collect();
    kobo_image::encode_png_grey(300, 200, &grey).expect("a photo")
}

#[test]
fn a_first_opening_offers_saved_days_and_draws_nothing_for_the_child() {
    let reader = Reader::new(CLARA_BW_METRICS).open();
    assert_eq!(reader.app().page, Page::Child);
    assert!(reader.app().book.day.activities.is_empty());
    assert_eq!(reader.app().book.kept.len(), 3);
    let screen = reader.screen.as_ref().expect("a screen");
    assert!(!screen.reading, "there is no child's page yet");
}

#[test]
fn a_saved_day_becomes_the_childs_page_and_done_walks_through_it() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open().with_morning();
    assert_eq!(reader.app().page, Page::Child);
    let many = reader.app().book.day.activities.len();
    for at in 0..many {
        assert_eq!(reader.app().book.day.at, at);
        reader.done();
    }
    assert!(reader.app().book.day.is_finished());
    assert_eq!(reader.saved().day.at, many);
    reader.done();
    assert_eq!(reader.app().book.day.at, many, "the end stays the end");
}

#[test]
fn a_second_tap_straight_after_the_first_does_not_skip_an_activity() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open().with_morning();
    reader.done();
    reader.tap("done");
    assert_eq!(reader.app().book.day.at, 1);
    reader
        .clock
        .advance(Duration::from_millis(SETTLE_MILLIS))
        .expect("a later moment");
    reader.tap("done");
    assert_eq!(reader.app().book.day.at, 2);
}

#[test]
fn the_childs_page_answers_a_hold_and_its_one_control_and_nothing_else() {
    for metrics in [CLARA_BW_METRICS, NIA] {
        let mut reader = Reader::new(metrics).open().with_morning();
        let screen = reader.screen.clone().expect("a screen");
        assert!(screen.reading && screen.auto_hide_top_bar);
        let mut bare = screen;
        bare.top_bar = None;
        let layout = bare.layout_with(&metrics, &Chrome::with_back(true));
        let (middle, above) = (metrics.width / 2, metrics.height / 3);
        assert_eq!(layout.hit_test(middle, above), None);
        assert_eq!(
            layout.hit_hold(middle, above),
            Some(action_id("change-day"))
        );
        let control = board::control((metrics.width as usize, metrics.height as usize));
        let foot = f32::midpoint(control.top, control.bottom) as i32;
        assert_eq!(layout.hit_test(middle, foot), Some(action_id("done")));
        assert_eq!(layout.hit_hold(middle, foot), None);

        // Nothing an adult's page offers can be reached from here.
        let before = reader.saved();
        for name in ["start-again", "remove", "keep", "activity-0", "make-now"] {
            reader.tap(name);
        }
        assert_eq!(reader.app().page, Page::Child);
        assert_eq!(reader.saved(), before);
    }
}

#[test]
fn putting_the_reader_down_locks_the_day_again() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open().with_morning();
    reader.tap("change-day");
    reader.tap("activity-2");
    reader.tap("rename");
    assert_eq!(reader.app().page, Page::Renaming(2));
    reader.come_back();
    assert_eq!(reader.app().page, Page::Child);
    assert!(!reader.app().entry.is_open());
}

#[test]
fn opening_again_the_same_day_keeps_the_place_and_a_new_morning_begins_again() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open().with_morning();
    reader.done();
    reader.done();
    let mut reader = reader.again();
    assert_eq!(reader.app().book.day.at, 2);
    // Two in the night is still the same day.
    reader.clock.advance(HOUR * 17).expect("a later moment");
    reader.come_back();
    assert_eq!(reader.app().book.day.at, 2);
    reader.clock.advance(HOUR * 3).expect("a later moment");
    reader.come_back();
    assert_eq!(reader.app().book.day.at, 0);
    assert_eq!(reader.saved().day.at, 0);
}

#[test]
fn a_day_told_not_to_begin_again_keeps_its_place_over_night() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open().with_morning();
    reader.done();
    reader.tap("change-day");
    reader.tap("options");
    reader.tap("each-morning");
    reader.back();
    reader.back();
    reader.clock.advance(HOUR * 48).expect("a later moment");
    reader.come_back();
    assert_eq!(reader.app().book.day.at, 1);
}

#[test]
fn pictures_are_added_in_the_order_they_are_tapped() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open();
    reader.tap("change-day");
    reader.tap("add");
    reader.tap("group-0");
    reader.tap("symbol-toilet");
    reader.tap("symbol-bathe");
    let words = |reader: &Reader| -> Vec<String> {
        let activities = &reader.app().book.day.activities;
        activities.iter().map(|one| one.words.clone()).collect()
    };
    assert_eq!(words(&reader), ["Toilet", "Bath"]);
    assert_eq!(
        reader.app().notice.as_deref(),
        Some("Bath is number 2 in the day.")
    );
    reader.tap("to-day");
    reader.tap("activity-0");
    reader.tap("add-after");
    reader.tap("group-0");
    reader.tap("symbol-wash_hands");
    reader.tap("symbol-dry_hair");
    assert_eq!(words(&reader), ["Toilet", "Wash hands", "Dry hair", "Bath"]);
    assert_eq!(reader.saved().day.activities.len(), 4);
}

#[test]
fn an_activity_can_be_renamed_marked_moved_and_removed() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open().with_morning();
    reader.tap("change-day");
    reader.tap("activity-1");
    reader.tap("rename");
    reader.type_text("Downstairs toilet");
    assert_eq!(reader.app().page, Page::Activity(1));
    assert_eq!(reader.saved().day.activities[1].words, "Downstairs toilet");
    reader.tap("is-change");
    assert!(reader.saved().day.activities[1].change);
    reader.tap("later");
    assert_eq!(reader.app().page, Page::Activity(2));
    reader.tap("make-now");
    assert_eq!(reader.saved().day.at, 2);
    reader.tap("activity-2");
    reader.tap("remove");
    let saved = reader.saved();
    assert!(saved
        .day
        .activities
        .iter()
        .all(|activity| activity.words != "Downstairs toilet"));
}

#[test]
fn an_unsaved_day_is_not_replaced_without_asking() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open().with_morning();
    reader.tap("change-day");
    reader.tap("activity-0");
    reader.tap("remove");
    let mine = reader.app().book.day.clone();
    reader.tap("kept");
    reader.tap("kept-2");
    reader.tap("use-day");
    assert_eq!(reader.app().asking, Some(Question::UseDay));
    reader.tap("no");
    assert_eq!(reader.app().book.day, mine);
    reader.back();
    reader.tap("keep");
    reader.type_text("Short morning");
    assert_eq!(reader.app().page, Page::Kept);
    assert_eq!(reader.saved().kept.len(), 4);
    reader.tap("kept-2");
    reader.tap("use-day");
    assert_eq!(reader.app().asking, None, "nothing would be lost");
    assert_eq!(reader.app().book.day.name, "Bedtime");
}

#[test]
fn a_saved_day_is_removed_only_after_yes() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open();
    reader.tap("change-day");
    reader.tap("kept");
    reader.tap("kept-1");
    reader.tap("remove-day");
    reader.back();
    assert_eq!(reader.app().page, Page::KeptDay(1), "back answers no");
    reader.tap("remove-day");
    reader.tap("yes");
    let names: Vec<String> = reader
        .saved()
        .kept
        .into_iter()
        .map(|kept| kept.name)
        .collect();
    assert_eq!(names, ["Morning", "Bedtime"]);
}

#[test]
fn a_sent_photo_is_kept_checked_and_the_sent_file_let_go() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    let sent = reader.send("grandmas_house", 'a', &photo());
    let mut reader = reader.open();
    let id = "a".repeat(16);
    assert_eq!(
        reader.saved().photos,
        [Photo {
            id: id.clone(),
            words: "Grandmas house".to_owned()
        }]
    );
    assert!(!reader.shelf.contains_key(&sent));
    assert!(reader.shelf.contains_key(&format!("photo-{id}.png")));

    reader.tap("change-day");
    reader.tap("add");
    reader.tap("photos");
    reader.tap(&format!("photo-{id}"));
    assert_eq!(reader.saved().day.activities[0].art, Art::Photo(id.clone()));

    // The picture is read back from the shelf when the app is opened again.
    let mut reader = reader.again();
    assert!(reader.app().album.picture(&id).is_some());

    // Sent a second time, it is let go and not added twice.
    let sent = reader.send("grandmas_house", 'a', &photo());
    reader.come_back();
    assert!(!reader.shelf.contains_key(&sent));
    assert_eq!(reader.app().book.photos.len(), 1);
}

#[test]
fn a_photo_is_removed_after_asking_and_its_activity_keeps_its_words() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.send("Our car", 'b', &photo());
    let mut reader = reader.open();
    let id = "b".repeat(16);
    reader.tap("change-day");
    reader.tap("add");
    reader.tap("photos");
    reader.tap(&format!("photo-{id}"));
    reader.tap("start-removing");
    reader.tap(&format!("photo-{id}"));
    assert_eq!(
        reader.app().asking,
        Some(Question::RemovePhoto { index: 0, uses: 1 })
    );
    reader.tap("yes");
    let saved = reader.saved();
    assert!(saved.photos.is_empty());
    assert_eq!(saved.day.activities[0].words, "Our car");
    assert!(!reader.shelf.contains_key(&format!("photo-{id}.png")));
}

#[test]
fn a_file_that_is_no_picture_is_told_to_the_adult_and_not_to_the_child() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    let sent = reader.send("Notes", 'c', b"nothing to see");
    let mut reader = reader.open();
    assert!(!reader.shelf.contains_key(&sent));
    assert!(reader.app().book.photos.is_empty());
    let notice = reader.app().notice.clone().expect("a notice");
    assert!(notice.starts_with("Notes is not a JPEG or PNG"));
    reader.tap("change-day");
    assert_eq!(reader.app().notice, Some(notice), "it is there to be read");
}

#[test]
fn a_change_the_reader_would_not_save_is_said_on_the_adults_page() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open().with_morning();
    reader.tap("change-day");
    reader.full = true;
    reader.tap("activity-0");
    reader.tap("is-change");
    reader.back();
    assert_eq!(reader.app().news().as_deref(), Some(STORE_FAILED));
    reader.full = false;
    reader.tap("start-again");
    assert_eq!(reader.app().news(), None);
}

#[test]
fn a_save_that_cannot_be_read_is_set_aside_and_a_refused_one_is_not_touched() {
    let mut reader = Reader::new(CLARA_BW_METRICS);
    reader.store.insert(SAVED.to_owned(), b"{broken".to_vec());
    let reader = reader.open();
    assert_eq!(reader.store[SET_ASIDE], b"{broken");
    // The date is set as the day is opened, and is not part of what is saved
    // for a first opening.
    let (book, first) = (&reader.app().book, Book::first());
    assert_eq!(book.kept, first.kept);
    assert!(book.day.activities.is_empty() && book.photos.is_empty());
    assert_eq!(book.options, first.options);

    let mut runner = AppRunner::new(App::new(Box::new(
        ManualClock::new(MORNING).expect("a valid clock"),
    )));
    runner.start();
    let commands = runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    assert!(!commands
        .iter()
        .any(|command| matches!(command, Command::Store(StoreRequest::Save { .. }))));
    assert_eq!(runner.app().state, State::Unreadable);
    runner.action(action_id("try-again"));
    runner.store_result(StoreResult::Loaded {
        key: SAVED.to_owned(),
        value: None,
    });
    assert_eq!(runner.app().state, State::Ready);
}

#[test]
fn every_page_an_adult_sees_fits_every_panel_and_text_size() {
    for panel in [CLARA_BW_METRICS, NIA] {
        for text_scale in [TextScale::Default, TextScale::Large, TextScale::ExtraLarge] {
            let metrics = DisplayMetrics {
                text_scale,
                ..panel
            };
            let mut reader = Reader::new(metrics);
            reader.send("Our car", 'b', &photo());
            let mut reader = reader.open().with_morning();
            reader.tap("change-day");
            let long = "Speech and language therapy with Harriet".to_owned();
            assert_eq!(long.len(), MOST_WORDS);
            reader.runner.app_mut().book.day.activities[1].words = long;
            reader.runner.app_mut().book.day.activities[1].change = true;
            let walk: [&[&str]; 9] = [
                &["start-again"],
                &["activity-1", "earlier"],
                &["add"],
                &["add", "group-2"],
                &["add", "group-2", "page-on"],
                &["add", "photos"],
                &["kept"],
                &["kept", "kept-0", "remove-day"],
                &["options"],
            ];
            for steps in walk {
                for step in steps {
                    reader.tap(step);
                }
                let screen = reader.screen.as_ref().expect("a screen");
                let issues = screen
                    .diagnostics(&metrics, &Chrome::measuring(true))
                    .issues;
                assert!(
                    issues.is_empty(),
                    "{steps:?} at {text_scale:?} on {}: {issues:?}",
                    metrics.width
                );
                while reader.app().page != Page::Day {
                    reader.back();
                }
            }
            for screen in [pages::no_day(), pages::no_photos(None), pages::sources()] {
                let issues = screen
                    .diagnostics(&metrics, &Chrome::measuring(true))
                    .issues;
                assert!(
                    issues.is_empty(),
                    "{text_scale:?} on {}: {issues:?}",
                    metrics.width
                );
            }
        }
    }
}

#[test]
fn every_symbol_can_be_reached_by_turning_the_pages_of_its_group() {
    let mut reader = Reader::new(CLARA_BW_METRICS).open();
    reader.tap("change-day");
    reader.tap("add");
    for group in 0..symbols::groups().count() {
        reader.tap(&format!("group-{group}"));
        let group = symbols::in_group(group);
        let mut seen = Vec::new();
        loop {
            let screen = reader.screen.as_ref().expect("a screen");
            assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
            let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
            let shown: Vec<usize> = group
                .iter()
                .copied()
                .filter(|index| {
                    let action = action_id(&format!("symbol-{}", symbols::get(*index).key));
                    layout.rect_of_action(action).is_some()
                })
                .collect();
            // Turning on from the last page stays there.
            if shown.iter().all(|index| seen.contains(index)) {
                break;
            }
            seen.extend(shown);
            reader.tap("page-on");
        }
        assert_eq!(seen, group);
        reader.back();
    }
}
