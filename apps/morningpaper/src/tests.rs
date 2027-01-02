//! The app as its owner meets it: a first morning, an ordinary one, a morning
//! without Wi-Fi, and every screen on every panel.

use super::*;
use crate::paper::tests::paper;
use kobo_sdk::{Chrome, StoreRequest, TaskError, TextScale};
use std::collections::{BTreeMap, VecDeque};

/// The other supported panel sizes, as width, height and pixels an inch.
const PANELS: [(i32, i32, i32); 3] = [(1072, 1448, 300), (758, 1024, 212), (1264, 1680, 300)];

/// A paper from before any day these tests can be run on.
fn old_paper() -> Paper {
    Paper {
        date: Date {
            year: 2026,
            month: 12,
            day: 1,
        },
        ..paper()
    }
}

fn panel((width, height, pixels_per_inch): (i32, i32, i32), scale: TextScale) -> DisplayMetrics {
    DisplayMetrics {
        width,
        height,
        pixels_per_inch,
        text_scale: scale,
    }
}

/// A reader whose storage works and whose network says what it is told to.
struct Reader {
    runner: AppRunner<Paperboy>,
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
            runner: AppRunner::new(Paperboy {
                book: BookView::new().sweeping(),
                ..Paperboy::default()
            }),
            values: BTreeMap::new(),
            shelf: BTreeMap::new(),
            writing: BTreeMap::new(),
            full: false,
            asked: Vec::new(),
        }
    }

    /// One that already has a paper from an earlier day, and an owner who has
    /// made their choices.
    fn with_paper(paper: &Paper) -> Self {
        let mut reader = Self::new();
        let choices = Choices {
            settled: true,
            pictures: false,
            ..Choices::default()
        };
        reader.values.insert(CHOICES.to_owned(), choices.encode());
        reader
            .values
            .insert(PAPERS.to_owned(), paper::encode_list(&[paper.listed()]));
        reader.shelf.insert(paper.listed().file(), paper.encode());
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

/// Every feed answers with one story of its own. A story with no date is
/// taken to be new, so these are printed whatever day the test is run.
fn one_story_each(url: &str) -> TaskOutcome {
    let words = vec!["word"; 600].join(" ");
    TaskOutcome::Completed(
        format!(
            "<rss><channel><title>A feed</title><item><title>News from {url}</title>\
             <link>{url}/1</link><description><![CDATA[<p>{words}.</p>]]></description>\
             </item></channel></rss>"
        )
        .into_bytes(),
    )
}

#[test]
fn the_first_morning_asks_what_to_print_and_then_prints_it() {
    let mut reader = Reader::new();
    reader.open(&one_story_each);
    assert_eq!(reader.view(), View::Choose);
    assert!(
        reader.asked.is_empty(),
        "nothing is fetched before a choice"
    );
    reader.tap("make", &one_story_each);
    assert_eq!(reader.view(), View::Front);
    let app = reader.runner.app_mut();
    let open = app.open.as_ref().expect("a paper");
    assert_eq!(open.paper.stories.len(), 6, "one from each ticked feed");
    assert!(app.front.is_some(), "the front page was never set");
    assert_eq!(app.papers.len(), 1);
    assert_eq!(app.printed.len(), 6);
}

#[test]
fn a_paper_is_made_once_a_day_and_not_again() {
    let mut reader = Reader::new();
    reader.open(&one_story_each);
    reader.tap("make", &one_story_each);
    let asked = reader.asked.len();
    let commands = reader.runner.resume();
    reader.settle(commands, &one_story_each);
    reader.tap("contents", &one_story_each);
    reader.tap("front", &one_story_each);
    assert_eq!(reader.asked.len(), asked, "a feed was asked twice in a day");
}

#[test]
fn a_morning_without_wifi_keeps_the_last_paper_and_says_why_there_is_no_new_one() {
    let mut reader = Reader::with_paper(&old_paper());
    reader.open(&offline);
    assert_eq!(reader.view(), View::Making);
    let app = reader.runner.app_mut();
    assert!(matches!(app.trouble, Some(Trouble::Unreached(_))));
    assert_eq!(app.papers.len(), 1);
    reader.tap("read-kept", &offline);
    assert_eq!(reader.view(), View::Front);
    let app = reader.runner.app_mut();
    assert_eq!(
        app.open.as_ref().map(|open| open.paper.date),
        Some(old_paper().date)
    );
}

#[test]
fn turning_past_the_last_page_ends_the_paper() {
    let mut reader = Reader::with_paper(&old_paper());
    reader.open(&offline);
    reader.tap("read-kept", &offline);
    reader.tap("front-next", &offline);
    assert_eq!(reader.view(), View::Reading);
    for _ in 0..200 {
        reader.tap(kobo_read::action::FORWARD, &offline);
        if reader.view() == View::Last {
            break;
        }
    }
    assert_eq!(reader.view(), View::Last);
    reader.tap("last-next", &offline);
    assert_eq!(reader.view(), View::Last, "there is nothing after the end");
    reader.tap("last-previous", &offline);
    assert_eq!(reader.view(), View::Reading);
}

#[test]
fn a_story_opened_from_the_contents_begins_at_its_first_line() {
    let mut reader = Reader::with_paper(&old_paper());
    reader.open(&offline);
    reader.tap("read-kept", &offline);
    reader.tap("contents", &offline);
    reader.tap("story-2", &offline);
    let app = reader.runner.app_mut();
    let start = app.open.as_ref().expect("a paper").starts[2];
    let at = app.book.memory().expect("a book").at as usize;
    // The name of its section may be printed over the headline.
    assert!(at <= start && start - at <= 1, "{at} is not {start}");
}

#[test]
fn a_reader_with_no_room_still_shows_the_paper_and_keeps_nothing_of_it() {
    let mut reader = Reader::new();
    reader.full = true;
    reader.open(&one_story_each);
    reader.tap("make", &one_story_each);
    assert_eq!(reader.view(), View::Contents);
    let app = reader.runner.app_mut();
    assert!(app.note.is_some());
    assert!(app.papers.is_empty());
    assert!(reader.shelf.is_empty());
}

#[test]
fn a_list_of_papers_naming_a_file_that_is_gone_is_put_right() {
    let mut reader = Reader::with_paper(&old_paper());
    reader.shelf.clear();
    reader.open(&offline);
    let app = reader.runner.app_mut();
    assert!(app.papers.is_empty());
    assert_ne!(app.view, View::Opening);
}

#[test]
fn damaged_choices_begin_again_at_the_first_screen() {
    let mut reader = Reader::with_paper(&old_paper());
    reader
        .values
        .insert(CHOICES.to_owned(), b"{\"start".to_vec());
    reader.open(&offline);
    assert_eq!(reader.view(), View::Choose);
}

#[test]
fn feeds_sent_from_a_computer_are_added_and_the_file_is_removed() {
    let mut reader = Reader::with_paper(&old_paper());
    let list = br#"<opml version="2.0"><body><outline type="rss" text="Harbour Notes" xmlUrl="https://harbour.example/feed"/></body></opml>"#;
    let digest = "0".repeat(64);
    let file = kobo_inbox::file_name(&digest, "opml");
    reader.shelf.insert(file.clone(), list.to_vec());
    reader.shelf.insert(
        kobo_inbox::MANIFEST.to_owned(),
        kobo_inbox::encode(&[kobo_inbox::Sent {
            file: file.clone(),
            title: "feeds".to_owned(),
            kind: "opml".to_owned(),
            bytes: list.len() as u64,
            sha256: digest,
        }]),
    );
    reader.open(&offline);
    let app = reader.runner.app_mut();
    assert_eq!(app.choices.own.len(), 1);
    assert_eq!(app.choices.own[0].name, "Harbour Notes");
    assert!(app.note.is_some());
    assert!(!reader.shelf.contains_key(&file));
}

#[test]
fn a_place_is_read_back_only_when_it_is_whole() {
    let date = old_paper().date;
    assert_eq!(
        read_place(b"reading 2026-12-01"),
        Some(("reading".to_owned(), date))
    );
    assert_eq!(read_place(b"reading"), None);
    assert_eq!(read_place(b"reading yesterday"), None);
    assert_eq!(read_place(&[0xff, 0xfe]), None);
}

/// The app with an open paper, a full list of feeds and a week of papers.
fn furnished() -> Paperboy {
    let paper = paper();
    let mut app = Paperboy {
        papers: vec![paper.listed(); 8],
        ..Paperboy::default()
    };
    for number in 0..12 {
        app.choices.own.push(sources::Own {
            name: format!("A feed of the owner\u{2019}s with a long name, number {number}"),
            url: format!("https://feed-{number}.example/rss"),
            on: number % 3 != 0,
        });
    }
    let (_, starts) = paper.document(&[]);
    app.open = Some(Open {
        paper,
        photos: Vec::new(),
        starts,
    });
    app
}

#[test]
fn every_screen_fits_every_panel_at_every_size_of_text() {
    let views = [
        View::Opening,
        View::Choose,
        View::Making,
        View::Contents,
        View::Last,
        View::Earlier,
        View::Settings,
        View::Feeds,
        View::Own,
    ];
    for size in PANELS {
        for scale in [TextScale::Smallest, TextScale::Default, TextScale::Largest] {
            let metrics = panel(size, scale);
            for view in views {
                for page in 0..3 {
                    let mut context =
                        AppRunner::with_metrics(Paperboy::default(), metrics).context();
                    let mut app = furnished();
                    app.view = view;
                    app.page = page;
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
                        "{size:?} {scale:?} {view:?} page {page}: {:?}",
                        found.issues
                    );
                }
            }
        }
    }
}

#[test]
fn every_setting_is_there_on_the_smallest_panel_in_the_largest_text() {
    let metrics = panel((758, 1024, 212), TextScale::Largest);
    let mut drawn = String::new();
    for page in 0..2 {
        let mut context = AppRunner::with_metrics(Paperboy::default(), metrics).context();
        let mut app = furnished();
        app.view = View::Settings;
        app.page = page;
        app.show(&mut context);
        drawn.push_str(&format!("{:?}", context.take_commands()));
    }
    for words in ["ticked", "Longest paper", "Photographs", "Printed", "List"] {
        assert!(drawn.contains(words), "{words}");
    }
}

#[test]
fn every_place_on_the_front_page_opens_what_is_printed_there() {
    for size in PANELS {
        for scale in [TextScale::Smallest, TextScale::Default, TextScale::Largest] {
            let metrics = panel(size, scale);
            let mut context = AppRunner::with_metrics(Paperboy::default(), metrics).context();
            let mut app = furnished();
            app.view = View::Front;
            for _ in 0..4 {
                if app.front.is_none() {
                    app.set_more(&mut context);
                }
            }
            let places = app.front.as_ref().expect("a front page").places.clone();
            assert!(places.iter().any(|place| place.target == Target::Contents));
            // The bars are out of sight on this page, the status bar with them.
            let layout = app.front_screen().with_own_back(false).layout_with(
                &metrics,
                &Chrome {
                    status: None,
                    ..Chrome::measuring(false)
                },
            );
            for place in places {
                let middle = |start: u32, length: u32| i32::try_from(start + length / 2).unwrap();
                assert_eq!(
                    layout.hit_test(middle(place.x, place.width), middle(place.y, place.height)),
                    Some(action_id(&place_action(place.target))),
                    "{size:?} {scale:?} {place:?}"
                );
            }
        }
    }
}
