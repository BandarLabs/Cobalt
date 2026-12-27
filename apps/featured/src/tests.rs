//! The app as its owner meets it: a day with Wi-Fi, a day without, an earlier
//! day, and every screen on every panel.

use super::*;
use crate::article::tests::article;
use crate::fetch::tests::{wikipedia, DAY};
use kobo_sdk::{Chrome, DisplayMetrics, StoreRequest, TaskError, TextScale};
use std::collections::{BTreeMap, VecDeque};

/// The supported panel sizes, as width, height and pixels an inch.
const PANELS: [(i32, i32, i32); 3] = [(1072, 1448, 300), (758, 1024, 212), (1264, 1680, 300)];

/// A day long enough ago never to be today.
const EARLIER: Date = Date {
    year: 2020,
    month: 2,
    day: 29,
};

/// A reader whose storage works and whose network says what it is told to.
struct Reader {
    runner: AppRunner<App>,
    values: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    writing: BTreeMap<String, Vec<u8>>,
    /// Set to refuse every write to the shelf.
    full: bool,
    asked: Vec<String>,
}

impl Reader {
    fn new() -> Self {
        Self {
            runner: AppRunner::new(App {
                book: BookView::new().sweeping(),
                ..App::default()
            }),
            values: BTreeMap::new(),
            shelf: BTreeMap::new(),
            writing: BTreeMap::new(),
            full: false,
            asked: Vec::new(),
        }
    }

    /// One with an article from an earlier day already on it.
    fn with_article(place: &str) -> Self {
        let mut reader = Self::new();
        let mut article = article(EARLIER);
        article.lead = None;
        let listed = Listed::of(&article);
        reader.shelf.insert(listed.file(), article.encode());
        reader
            .values
            .insert(KEPT.to_owned(), library::encode(&[listed]));
        reader
            .values
            .insert(PLACE.to_owned(), format!("{place} {EARLIER}").into_bytes());
        reader
    }

    fn open(&mut self, network: &dyn Fn(&str) -> TaskOutcome) {
        let commands = self.runner.start();
        self.settle(commands, network);
    }

    fn tap(&mut self, action: &str, network: &dyn Fn(&str) -> TaskOutcome) {
        let commands = self.runner.action(action_id(action));
        self.settle(commands, network);
    }

    fn view(&mut self) -> View {
        self.runner.app_mut().view
    }

    fn open_day(&mut self) -> Option<Date> {
        self.runner
            .app_mut()
            .open
            .as_ref()
            .map(|open| open.article.date)
    }

    /// Answers everything the app asks for until it asks for nothing more.
    fn settle(&mut self, commands: Vec<Command>, network: &dyn Fn(&str) -> TaskOutcome) {
        let mut waiting: VecDeque<Command> = commands.into();
        let mut turns = 0;
        while let Some(command) = waiting.pop_front() {
            turns += 1;
            assert!(turns < 20_000, "the app never stopped asking");
            let more = match command {
                Command::Store(request) => {
                    let answer = self.answer(request);
                    self.runner.store_result(answer)
                }
                Command::Spawn { task, work } => {
                    let outcome = if let Task::Fetch { url, .. } = work {
                        self.asked.push(url.clone());
                        network(&url)
                    } else {
                        TaskOutcome::Completed(Vec::new())
                    };
                    self.runner.task_outcome(task, outcome)
                }
                _ => continue,
            };
            waiting.extend(more);
        }
    }

    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { key, value } => {
                self.values.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.values.get(&key).cloned(),
                key,
            },
            StoreRequest::Forget { key } => {
                self.values.remove(&key);
                StoreResult::Forgotten { key }
            }
            StoreRequest::List => StoreResult::Keys(self.values.keys().cloned().collect()),
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                last,
            } => {
                if self.full {
                    return StoreResult::Denied(StoreError::NoRoom);
                }
                let blob = self.writing.entry(name.clone()).or_default();
                blob.truncate(offset as usize);
                blob.extend_from_slice(&bytes);
                let size = u32::try_from(blob.len()).expect("a small file");
                if last {
                    let whole = self.writing.remove(&name).unwrap_or_default();
                    self.shelf.insert(name.clone(), whole);
                }
                StoreResult::ShelfWritten { name, size }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => match self.shelf.get(&name) {
                None => StoreResult::Denied(StoreError::Missing),
                Some(blob) => {
                    let from = (offset as usize).min(blob.len());
                    let to = (from + length as usize).min(blob.len());
                    StoreResult::ShelfRead {
                        name,
                        offset,
                        bytes: blob[from..to].to_vec(),
                        size: u32::try_from(blob.len()).expect("a small file"),
                    }
                }
            },
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            StoreRequest::ShelfList => StoreResult::Shelf(Vec::new()),
        }
    }
}

fn offline(_: &str) -> TaskOutcome {
    TaskOutcome::Failed(TaskError::Offline)
}

#[test]
fn opening_the_app_brings_the_days_article_and_keeps_it() {
    let mut reader = Reader::new();
    reader.open(&wikipedia);
    assert_eq!(reader.view(), View::Title);
    let app = reader.runner.app_mut();
    assert!(app.lead.is_some(), "its picture was never drawn");
    assert_eq!(app.kept.len(), 1);
    assert_eq!(reader.shelf.len(), 2, "the words and one picture");
}

#[test]
fn an_article_already_here_is_opened_without_the_network() {
    let mut first = Reader::new();
    first.open(&wikipedia);
    let mut second = Reader::new();
    second.values = first.values;
    second.shelf = first.shelf;
    second.open(&offline);
    assert_eq!(second.view(), View::Title);
    assert!(second.asked.is_empty());
}

#[test]
fn an_article_half_read_is_opened_where_it_was_left_and_todays_waits_behind_it() {
    let mut reader = Reader::with_article("reading");
    reader.open(&wikipedia);
    assert_eq!(reader.view(), View::Reading);
    assert_eq!(reader.open_day(), Some(EARLIER));
    assert_eq!(reader.runner.app_mut().kept.len(), 2);
    reader.tap("today", &wikipedia);
    assert_eq!(reader.view(), View::Reading, "a page has no such button");
}

#[test]
fn a_day_without_wifi_says_so_and_offers_what_is_here() {
    let mut reader = Reader::with_article("title");
    reader.open(&offline);
    assert_eq!(reader.view(), View::Fetching);
    assert!(matches!(
        reader.runner.app_mut().trouble,
        Some(Trouble::Unreached(_))
    ));
    reader.tap("read-kept", &offline);
    assert_eq!(reader.view(), View::Title);
    assert_eq!(reader.open_day(), Some(EARLIER));
}

#[test]
fn turning_past_the_last_page_ends_the_article() {
    let mut reader = Reader::new();
    reader.open(&wikipedia);
    reader.tap("read", &wikipedia);
    assert_eq!(reader.view(), View::Reading);
    for _ in 0..100 {
        reader.tap(kobo_read::action::FORWARD, &wikipedia);
        if reader.view() == View::End {
            break;
        }
    }
    assert_eq!(reader.view(), View::End);
    reader.tap("end-next", &wikipedia);
    assert_eq!(reader.view(), View::End, "there is nothing after the end");
    reader.tap("end-previous", &wikipedia);
    assert_eq!(reader.view(), View::Reading);
}

#[test]
fn an_earlier_day_is_found_by_its_date() {
    let mut reader = Reader::new();
    reader.open(&wikipedia);
    reader.tap("kept", &wikipedia);
    reader.tap("day", &wikipedia);
    assert_eq!(reader.view(), View::Day);
    reader.tap("year-less", &wikipedia);
    reader.tap("day-1", &wikipedia);
    assert_eq!(reader.view(), View::Title);
    let open = reader.open_day().expect("an article");
    let now = today().expect("a date");
    assert_eq!(
        (open.year, open.month, open.day),
        (now.year - 1, now.month, 1)
    );
    let asked = format!("/{:04}/{:02}/01", open.year, open.month);
    assert!(reader.asked.iter().any(|url| url.ends_with(&asked)));
}

#[test]
fn a_reader_with_no_room_still_shows_the_article_and_keeps_nothing_of_it() {
    let mut reader = Reader::new();
    reader.full = true;
    reader.open(&wikipedia);
    assert_eq!(reader.view(), View::Title);
    let app = reader.runner.app_mut();
    assert!(app.note.is_some());
    assert!(app.kept.is_empty());
    assert!(reader.shelf.is_empty());
}

#[test]
fn an_article_whose_file_is_gone_is_fetched_again() {
    let mut reader = Reader::with_article("reading");
    reader.shelf.clear();
    reader.open(&wikipedia);
    assert_eq!(reader.open_day(), Some(EARLIER));
    assert!(reader
        .shelf
        .keys()
        .any(|name| name.contains(&EARLIER.to_string())));
}

#[test]
fn a_place_is_read_back_only_when_it_is_whole() {
    assert_eq!(
        read_place(b"reading 2020-02-29"),
        Some(("reading".to_owned(), EARLIER))
    );
    assert_eq!(read_place(b"reading"), None);
    assert_eq!(read_place(&[0xff, 0xfe]), None);
}

/// The app with an article open and the shelf as full as it gets.
fn furnished(title: &str) -> App {
    let mut article = article(DAY);
    title.clone_into(&mut article.title);
    article.opening = "The opening of an article runs to several sentences. ".repeat(12);
    article.tables = 3;
    let listed = Listed::of(&article);
    App {
        kept: vec![listed; library::KEPT],
        lead: Some(TilePicture::new(LEAD, 900, 700)),
        open: Some(Arrived {
            article,
            pictures: Vec::new(),
        }),
        month: Some(Month {
            year: 2024,
            month: 1,
        }),
        ..App::default()
    }
}

#[test]
fn every_screen_fits_every_panel_at_every_size_of_text() {
    let views = [
        View::Shelf,
        View::Fetching,
        View::Title,
        View::End,
        View::Kept,
        View::Day,
    ];
    let titles = [
        "Okapi",
        "History of the invented harbour and of the light at its mouth, from the first fire to the present day",
    ];
    for (width, height, pixels_per_inch) in PANELS {
        for text_scale in [TextScale::Smallest, TextScale::Default, TextScale::Largest] {
            let metrics = DisplayMetrics {
                width,
                height,
                pixels_per_inch,
                text_scale,
            };
            for view in views {
                for title in titles {
                    let mut context = AppRunner::with_metrics(App::default(), metrics).context();
                    let mut app = furnished(title);
                    app.view = view;
                    app.page = 1;
                    app.show(&mut context);
                    let screen = context
                        .take_commands()
                        .into_iter()
                        .find_map(|command| match command {
                            Command::SetScreen(screen) => Some(screen),
                            _ => None,
                        })
                        .expect("a screen was drawn");
                    let found = screen.diagnostics(&metrics, &Chrome::measuring(true));
                    assert!(
                        !found.has_errors(),
                        "{width}x{height} {text_scale:?} {view:?} {title}: {:?}",
                        found.issues
                    );
                }
            }
        }
    }
}
