//! The log used through its screens, as the runtime drives it.

use super::*;
use kobo_sdk::{
    AppRunner, Chrome, Command, DisplayMetrics, StoreError, StoreRequest, TaskError, TextScale,
    CLARA_BW_METRICS,
};
use std::collections::BTreeMap;

const ANSWER: &[u8] = include_bytes!("../fixtures/open-library-piranesi.json");
const EXPORT: &[u8] = include_bytes!("../fixtures/goodreads-sample.csv");

/// A reader's store and shelf, answering in the order it is asked.
#[derive(Default)]
struct Reader {
    state: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    full: bool,
    /// What the app last drew.
    screen: Option<kobo_sdk::Screen>,
    /// Every key written, in order.
    written: Vec<String>,
}

impl Reader {
    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.state.get(&key).cloned(),
                key,
            },
            StoreRequest::Save { key, value } => {
                if self.full {
                    return StoreResult::Denied(StoreError::NoRoom);
                }
                self.written.push(key.clone());
                self.state.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::List => StoreResult::Keys(self.state.keys().cloned().collect()),
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => match self.shelf.get(&name) {
                None => StoreResult::Denied(StoreError::Missing),
                Some(whole) => {
                    let from = usize::try_from(offset).unwrap().min(whole.len());
                    let to = whole.len().min(from + usize::try_from(length).unwrap());
                    StoreResult::ShelfRead {
                        name,
                        offset,
                        bytes: whole[from..to].to_vec(),
                        size: u32::try_from(whole.len()).unwrap(),
                    }
                }
            },
            StoreRequest::ShelfRemove { name } => {
                self.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            other => panic!("this test did not expect {other:?}"),
        }
    }

    /// Answers everything the app asks for until it asks for nothing more,
    /// and returns the last task it started.
    fn settle(
        &mut self,
        runner: &mut AppRunner<App>,
        commands: Vec<Command>,
    ) -> Option<(TaskId, kobo_sdk::Task)> {
        let mut waiting: std::collections::VecDeque<Command> = commands.into();
        let mut task = None;
        while let Some(command) = waiting.pop_front() {
            match command {
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(runner.store_result(result));
                }
                Command::Spawn { task: id, work } => task = Some((id, work)),
                Command::SetScreen(screen) => self.screen = Some(screen),
                _ => {}
            }
        }
        task
    }

    fn send(&mut self, bytes: &[u8]) {
        let sha256 = "0123456789abcdef".repeat(4);
        let file = kobo_inbox::file_name(&sha256, "csv");
        let sent = kobo_inbox::Sent {
            file: file.clone(),
            title: "goodreads_library_export".into(),
            kind: "csv".into(),
            bytes: u64::try_from(bytes.len()).unwrap(),
            sha256,
        };
        self.shelf.insert(file, bytes.to_vec());
        self.shelf
            .insert(kobo_inbox::MANIFEST.into(), kobo_inbox::encode(&[sent]));
    }
}

fn opened(reader: &mut Reader, metrics: DisplayMetrics) -> AppRunner<App> {
    let mut runner = AppRunner::with_metrics(App::default(), metrics);
    let commands = runner.start();
    reader.settle(&mut runner, commands);
    assert_eq!(runner.app().load, Load::Ready);
    runner
}

fn tap(reader: &mut Reader, runner: &mut AppRunner<App>, name: &str) {
    let commands = runner.action(action_id(name));
    reader.settle(runner, commands);
}

fn sample_log() -> Log {
    let mut log = Log::default();
    let wordy = "The Life and Strange Surprizing Adventures of Robinson Crusoe, of York, Mariner";
    for index in 0..40_u16 {
        let mut book = Book::new(
            if index % 7 == 0 { wordy } else { "Middlemarch" },
            if index % 5 == 0 { "" } else { "George Eliot" },
        );
        book.shelf = Shelf::ALL[usize::from(index % 4)];
        book.pages = (index % 3 > 0).then_some(200 + index * 30);
        book.added = Day::new(2020, 1, 2);
        if index % 4 > 0 {
            book.readings.push(Reading {
                started: Day::new(2023, 12, 3),
                finished: (index % 4 > 1).then(|| Day::new(2024, 5, 0).expect("a month")),
            });
        }
        book.rating = if index % 4 == 2 { 18 } else { 0 };
        log.add(book);
    }
    log
}

fn kept(log: &Log) -> Reader {
    let mut reader = Reader::default();
    let place = Place {
        records: log.records(),
        ..Place::default()
    };
    reader
        .state
        .insert(PLACE_KEY.into(), place.encode().expect("a place"));
    for record in 0..log.records() {
        reader.state.insert(
            Record::Books(record).key(),
            log.encode_record(record).expect("a record"),
        );
    }
    reader
}

#[test]
fn a_book_found_by_title_goes_from_search_to_the_shelf_and_is_there_next_time() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "add");
    let commands = runner.type_text("piranesi clarke");
    let (task, _) = reader.settle(&mut runner, commands).expect("one search");
    assert!(matches!(runner.app().answer, Answer::Asked(_)));
    let commands = runner.task_outcome(task, TaskOutcome::Completed(ANSWER.to_vec()));
    reader.settle(&mut runner, commands);
    tap(&mut reader, &mut runner, "found-0");
    tap(&mut reader, &mut runner, "new-reading");
    let book = runner.app().log.books()[0].clone();
    assert_eq!(
        (book.title.as_str(), book.shelf, book.pages),
        ("Piranesi", Shelf::Reading, Some(272))
    );
    let again = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(again.app().log.books(), [book]);
    assert_eq!(
        *again.app().view(),
        View::Book(0),
        "opens where it was left"
    );
}

#[test]
fn a_search_that_fails_says_so_and_still_lets_the_book_be_written_in() {
    let mut reader = Reader::default();
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "add");
    let commands = runner.type_text("Grandmother's recipes");
    let (task, _) = reader.settle(&mut runner, commands).expect("one search");
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Offline));
    reader.settle(&mut runner, commands);
    assert!(matches!(runner.app().answer, Answer::Failed(_)));
    tap(&mut reader, &mut runner, "by-hand");
    tap(&mut reader, &mut runner, "hand-next");
    tap(&mut reader, &mut runner, "new-to-read");
    assert_eq!(runner.app().log.books()[0].title, "Grandmother's recipes");
    assert_eq!(runner.app().log.books()[0].shelf, Shelf::ToRead);
}

#[test]
fn a_sent_export_is_shown_first_and_deleted_only_after_its_books_are_kept() {
    let mut reader = Reader::default();
    reader.send(EXPORT);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(*runner.app().view(), View::Sent);
    assert_eq!(runner.app().log.len(), 0, "nothing is added unasked");
    assert_eq!(reader.shelf.len(), 2);
    reader.full = true;
    tap(&mut reader, &mut runner, "sent-add");
    assert!(runner.app().log.len() > 0);
    assert_eq!(reader.shelf.len(), 2, "the file stays while a save fails");
    assert!(!runner.app().can_suspend());
    reader.full = false;
    tap(&mut reader, &mut runner, "save-again");
    assert_eq!(reader.shelf.len(), 1, "only the list is left");
    assert!(runner.app().can_suspend());
    let books = runner.app().log.books().to_vec();
    let again = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(again.app().log.books(), books);
    assert_eq!(
        *again.app().view(),
        View::Shelf,
        "a file already taken is not news"
    );
}

#[test]
fn a_file_put_off_stays_on_the_reader_and_can_be_brought_up_again() {
    let mut reader = Reader::default();
    reader.send(EXPORT);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "sent-later");
    assert_eq!(*runner.app().view(), View::Shelf);
    assert_eq!(reader.shelf.len(), 2);
    tap(&mut reader, &mut runner, "bring");
    assert!(runner.app().sent.wants_an_answer());
    tap(&mut reader, &mut runner, "sent-remove");
    assert_eq!(reader.shelf.len(), 1);
    assert_eq!(runner.app().log.len(), 0);
}

#[test]
fn a_sent_file_that_is_not_an_export_is_explained_and_adds_nothing() {
    let mut reader = Reader::default();
    reader.send(b"Name,Price\nTea,3\n");
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    assert!(matches!(
        runner.app().sent.stage,
        sent::Stage::Broken { .. }
    ));
    tap(&mut reader, &mut runner, "sent-remove");
    assert_eq!(reader.shelf.len(), 1);
}

#[test]
fn changing_one_book_writes_one_record() {
    let mut log = sample_log();
    while log.len() < 250 {
        log.add(Book::new("Another", ""));
    }
    let mut reader = kept(&log);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "tab-to-read");
    tap(&mut reader, &mut runner, "book-240");
    reader.written.clear();
    tap(&mut reader, &mut runner, "shelf-finished");
    assert_eq!(reader.written, ["books-004"]);
}

#[test]
fn a_damaged_record_is_left_alone_and_the_rest_of_the_log_opens() {
    let mut log = Log::default();
    for _ in 0..150 {
        log.add(Book::new("Emma", "Jane Austen"));
    }
    let mut reader = kept(&log);
    reader
        .state
        .insert("books-000".into(), b"half a rec".to_vec());
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(runner.app().log.len(), 100);
    tap(&mut reader, &mut runner, "add");
    let commands = runner.type_text("Persuasion");
    reader.settle(&mut runner, commands);
    tap(&mut reader, &mut runner, "by-hand");
    tap(&mut reader, &mut runner, "hand-next");
    tap(&mut reader, &mut runner, "new-reading");
    assert_eq!(runner.app().log.len(), 101);
    assert_eq!(reader.state["books-000"], b"half a rec");
}

#[test]
fn a_damaged_place_costs_no_books() {
    let mut reader = kept(&sample_log());
    reader.state.insert(PLACE_KEY.into(), b"{".to_vec());
    let runner = opened(&mut reader, CLARA_BW_METRICS);
    assert_eq!(runner.app().log.len(), 40);
}

#[test]
fn a_log_from_a_newer_version_is_not_opened_and_not_written_over() {
    let newer = br#"{"schema":"reading-log","version":2,"payload":{"records":1}}"#;
    let mut reader = Reader::default();
    reader.state.insert(PLACE_KEY.into(), newer.to_vec());
    let mut runner = AppRunner::new(App::default());
    let commands = runner.start();
    reader.settle(&mut runner, commands);
    assert!(matches!(runner.app().load, Load::Refused(_)));
    tap(&mut reader, &mut runner, "add");
    assert_eq!(reader.state[PLACE_KEY], newer);
    assert_eq!(reader.written, Vec::<String>::new());
}

#[test]
fn a_finish_before_the_start_is_refused_and_nothing_is_changed() {
    let mut log = Log::default();
    let mut book = Book::new("Emma", "Jane Austen");
    book.shelf = Shelf::Finished;
    book.readings.push(Reading {
        started: Day::new(2024, 5, 10),
        finished: Day::new(2024, 5, 10),
    });
    log.add(book);
    let mut reader = kept(&log);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "tab-finished");
    tap(&mut reader, &mut runner, "book-0");
    tap(&mut reader, &mut runner, "finished");
    tap(&mut reader, &mut runner, "day-less");
    tap(&mut reader, &mut runner, "when-save");
    assert!(matches!(runner.app().view(), View::When(when) if when.refused));
    assert_eq!(
        runner.app().log.books()[0].last_finished(),
        Day::new(2024, 5, 10)
    );
    tap(&mut reader, &mut runner, "day-more");
    tap(&mut reader, &mut runner, "day-more");
    tap(&mut reader, &mut runner, "when-save");
    assert_eq!(
        runner.app().log.books()[0].last_finished(),
        Day::new(2024, 5, 11)
    );
}

#[test]
fn a_goal_is_only_there_when_the_owner_sets_one() {
    let mut reader = kept(&sample_log());
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    assert!(runner.app().place.goals.is_empty());
    tap(&mut reader, &mut runner, "tab-years");
    tap(&mut reader, &mut runner, "year-2024");
    tap(&mut reader, &mut runner, "goal");
    let commands = runner.type_text("30");
    reader.settle(&mut runner, commands);
    assert_eq!(runner.app().place.goals.get(&2024), Some(&30));
    tap(&mut reader, &mut runner, "no-goal");
    assert!(runner.app().place.goals.is_empty());
}

#[test]
fn a_review_that_was_sent_is_kept_shown_and_goes_out_again() {
    let mut reader = Reader::default();
    reader.send(EXPORT);
    let mut runner = opened(&mut reader, CLARA_BW_METRICS);
    tap(&mut reader, &mut runner, "paper-only");
    tap(&mut reader, &mut runner, "sent-add");
    assert!(reader.state.contains_key("reviews-000"));
    assert_eq!(reader.shelf.len(), 1, "taken once the reviews are kept too");
    let mut again = opened(&mut reader, CLARA_BW_METRICS);
    let (id, review) = again
        .app()
        .log
        .books()
        .iter()
        .find_map(|book| Some((book.id, again.app().log.reviews.get(book.id)?.to_owned())))
        .expect("a review in the sample");
    tap(&mut reader, &mut again, "tab-finished");
    tap(&mut reader, &mut again, &format!("book-{id}"));
    tap(&mut reader, &mut again, "review");
    assert_eq!(*again.app().view(), View::Review(id));
    assert!(columns::csv(&again.app().log).contains(&review.replace('"', "\"\"")));
    reader.written.clear();
    let commands = again.action(ActionId::BACK);
    reader.settle(&mut again, commands);
    tap(&mut reader, &mut again, "remove");
    tap(&mut reader, &mut again, "remove-yes");
    assert!(
        reader.written.contains(&"reviews-000".to_owned()),
        "a review goes with its book"
    );
}

/// Every supported panel, at every text size a reader can be set to.
fn panels() -> Vec<DisplayMetrics> {
    let mut panels = Vec::new();
    for text_scale in TextScale::STEPS {
        for (width, height, ppi) in [(1072, 1448, 300), (1072, 1448, 391), (758, 1024, 212)] {
            panels.push(DisplayMetrics::for_panel(width, height, ppi, text_scale));
        }
    }
    panels
}

#[test]
fn every_screen_fits_every_panel_at_every_text_size() {
    for metrics in panels() {
        let mut reader = Reader::default();
        let mut runner = opened(&mut reader, metrics);
        let look = |reader: &Reader, name: &str| {
            let screen = reader.screen.clone().expect("a screen");
            let chrome = Chrome::for_screen(&screen, false, Chrome::measuring(true).status);
            let found = screen.diagnostics(&metrics, &chrome);
            assert!(!found.has_errors(), "{name} at {metrics:?}: {found:?}");
        };
        look(&reader, "an empty log");
        tap(&mut reader, &mut runner, "bring");
        look(&reader, "how to bring a list in");
        let mut reader = Reader::default();
        reader.send(EXPORT);
        let mut runner = opened(&mut reader, metrics);
        tap(&mut reader, &mut runner, "sent-add");
        tap(&mut reader, &mut runner, "tab-finished");
        let reviewed = runner
            .app()
            .log
            .books()
            .iter()
            .find(|book| runner.app().log.reviews.get(book.id).is_some())
            .expect("a review in the sample")
            .id;
        tap(&mut reader, &mut runner, &format!("book-{reviewed}"));
        look(&reader, "a book with a review");
        for _ in 1..runner.app().page_count {
            tap(&mut reader, &mut runner, "next");
            look(&reader, "a book with a review, a later page");
        }
        tap(&mut reader, &mut runner, "review");
        look(&reader, "a review");
        let mut reader = kept(&sample_log());
        reader.send(EXPORT);
        let mut runner = opened(&mut reader, metrics);
        look(&reader, "sent");
        for (step, name) in [
            ("sent-later", "reading"),
            ("tab-to-read", "to read"),
            ("tab-finished", "finished"),
            ("next", "finished, second page"),
            ("menu", "menu"),
            ("tab-years", "years"),
            ("year-2024", "year"),
            ("tab-finished", "finished again"),
            ("book-14", "a book with a long title"),
            ("finished", "date"),
            ("tab-reading", "reading again"),
            ("copy", "which copy"),
        ] {
            tap(&mut reader, &mut runner, step);
            look(&reader, name);
        }
    }
}
