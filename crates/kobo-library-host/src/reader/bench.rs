//! A reader held in memory, for the tests of the application.
//!
//! It answers what an application asks of the store, the shelf and the clock,
//! keeps the last screen drawn, and can be put down and picked up again with
//! everything that was saved.

use super::{App, Sample, View, Words};
use crate::pack::{Header, Kind};
use kobo_inbox::{Sent, MANIFEST};
use kobo_sdk::{
    action_id, ActionId, AppRunner, Chrome, Command, DenyReason, DeviceRequest, DeviceResult,
    DiagnosticSeverity, DisplayMetrics, Lifecycle, Screen, StoreError, StoreRequest, StoreResult,
    Task, TaskId, TaskOutcome,
};
use std::collections::{BTreeMap, VecDeque};

/// What outlives one run of an application.
#[derive(Clone, Debug, Default)]
pub struct Kept {
    pub store: BTreeMap<String, Vec<u8>>,
    pub shelf: BTreeMap<String, Vec<u8>>,
}

impl Kept {
    /// Puts packs on the shelf the way a computer does. Each is a title and
    /// the bytes of its file. One that is damaged goes as a library.
    ///
    /// # Panics
    ///
    /// When there are more than a list can hold.
    #[must_use]
    pub fn sent(packs: &[(&str, &[u8])]) -> Self {
        let mut kept = Self::default();
        let mut list = Vec::new();
        for (at, (title, bytes)) in packs.iter().enumerate() {
            // Any name will do that no other file has. One sent again is a
            // new file, so its place in the list is part of it.
            let digest = bytes.iter().fold(at as u64 + 1, |sum, byte| {
                (sum ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
            });
            let sha256 = format!("{digest:016x}{:048x}", 0);
            let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
            let kind = Header::decode(bytes, size)
                .map_or(Kind::Library, |header| header.kind())
                .extension();
            let file = kobo_inbox::file_name(&sha256, kind);
            list.push(Sent {
                file: file.clone(),
                title: (*title).to_owned(),
                kind: kind.to_owned(),
                bytes: bytes.len() as u64,
                sha256,
            });
            kept.shelf.insert(file, bytes.to_vec());
        }
        kept.shelf
            .insert(MANIFEST.to_owned(), kobo_inbox::encode(&list));
        kept
    }
}

pub struct Bench {
    runner: AppRunner<App>,
    pub kept: Kept,
    metrics: DisplayMetrics,
    screen: Option<Screen>,
    /// The longest run of bytes asked of a pack at once. The list of files
    /// is small and is read by the SDK, which asks for the most there may be.
    pub longest_read: u32,
    /// The seconds each request to stay awake asked for, and nothing for one
    /// that lets the reader sleep.
    pub awake: Vec<u32>,
    /// What a request to stay awake is refused for, when it is.
    pub refuses: Option<DenyReason>,
    /// The wait that only [`Self::wait`] ends.
    waiting: Option<TaskId>,
}

impl Bench {
    /// Opens the application and answers it until it rests.
    #[must_use]
    pub fn open(words: &'static Words, kept: Kept, metrics: DisplayMetrics) -> Self {
        let mut bench = Self {
            runner: AppRunner::with_metrics(App::new(words), metrics),
            kept,
            metrics,
            screen: None,
            longest_read: 0,
            awake: Vec::new(),
            refuses: None,
            waiting: None,
        };
        let commands = bench.runner.start();
        bench.serve(commands);
        bench
    }

    /// Answers everything the application asks for until it asks for nothing.
    fn serve(&mut self, commands: Vec<Command>) {
        let mut waiting: VecDeque<Command> = commands.into();
        let mut steps = 0;
        while let Some(command) = waiting.pop_front() {
            steps += 1;
            assert!(steps < 200_000, "the application never comes to rest");
            match command {
                Command::SetScreen(screen) => self.screen = Some(screen),
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(self.runner.store_result(result));
                }
                // Answered in turn, or the answer to one request would be
                // taken for the answer to another.
                Command::Device(DeviceRequest::TypeText { .. }) => {}
                Command::Device(request) => {
                    let result = self.device(&request);
                    waiting.extend(self.runner.device_result(result));
                }
                Command::Spawn {
                    task,
                    work: Task::Sleep { seconds: 1.. },
                } => self.waiting = Some(task),
                Command::Cancel(task) if self.waiting == Some(task) => self.waiting = None,
                Command::Spawn { task, .. } => {
                    let outcome = TaskOutcome::Completed(Vec::new());
                    waiting.extend(self.runner.task_outcome(task, outcome));
                }
                _ => {}
            }
        }
    }

    fn device(&mut self, request: &DeviceRequest) -> DeviceResult {
        let seconds = match request {
            DeviceRequest::KeepAwake { seconds } => *seconds,
            DeviceRequest::AllowSleep => 0,
            _ => return DeviceResult::Done,
        };
        self.awake.push(seconds);
        match self.refuses {
            Some(reason) if seconds > 0 => DeviceResult::Denied(reason),
            _ => DeviceResult::Granted { seconds },
        }
    }

    /// Lets the wait the application is in come to its end. Returns whether
    /// it was in one.
    pub fn wait(&mut self) -> bool {
        let Some(task) = self.waiting.take() else {
            return false;
        };
        let outcome = TaskOutcome::Completed(Vec::new());
        let commands = self.runner.task_outcome(task, outcome);
        self.serve(commands);
        true
    }

    /// Puts another application in front, or this one again.
    pub fn put(&mut self, lifecycle: Lifecycle) {
        let commands = self.runner.lifecycle(lifecycle);
        self.serve(commands);
    }

    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        let size = |bytes: &Vec<u8>| u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        match request {
            StoreRequest::Save { key, value } => {
                self.kept.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.kept.store.get(&key).cloned(),
                key,
            },
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => {
                let Some(file) = self.kept.shelf.get(&name) else {
                    return StoreResult::Denied(StoreError::Missing);
                };
                if name != MANIFEST {
                    self.longest_read = self.longest_read.max(length);
                }
                let from = (offset as usize).min(file.len());
                let to = (from + length as usize).min(file.len());
                StoreResult::ShelfRead {
                    name,
                    offset,
                    bytes: file[from..to].to_vec(),
                    size: size(file),
                }
            }
            StoreRequest::ShelfRemove { name } => {
                self.kept.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            StoreRequest::ShelfList => StoreResult::Shelf(
                self.kept
                    .shelf
                    .iter()
                    .map(|(name, bytes)| (name.clone(), size(bytes)))
                    .collect(),
            ),
            _ => StoreResult::Denied(StoreError::Unwritable),
        }
    }

    pub fn act(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.serve(commands);
    }

    /// Taps a control by its name.
    pub fn tap(&mut self, name: &str) {
        self.act(action_id(name));
    }

    pub fn back(&mut self) {
        self.act(ActionId::BACK);
    }

    pub fn turn(&mut self, forward: bool) {
        let commands = self.runner.page_turn(forward);
        self.serve(commands);
    }

    /// Looks something up, as the owner does.
    pub fn look_up(&mut self, words: &str) {
        self.tap("search");
        let commands = self.runner.type_text(words);
        self.serve(commands);
    }

    /// Taps the row of the list that shows `title`.
    ///
    /// # Panics
    ///
    /// When no row of the screen does.
    #[track_caller]
    pub fn tap_row(&mut self, title: &str) {
        let action = self
            .screen()
            .nodes
            .iter()
            .find_map(|node| match node {
                kobo_ui::Node::Rows { rows, .. } => rows
                    .iter()
                    .find(|row| row.title == title)
                    .map(|row| row.action),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no row says {title:?}: {:?}", self.titles()));
        self.act(action);
    }

    /// The titles of the rows on the screen.
    #[must_use]
    pub fn titles(&self) -> Vec<String> {
        self.screen()
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_ui::Node::Rows { rows, .. } => Some(rows),
                _ => None,
            })
            .flatten()
            .map(|row| row.title.clone())
            .collect()
    }

    /// Follows the first link of the article that leads to another one.
    ///
    /// # Panics
    ///
    /// When the article has none.
    #[track_caller]
    pub fn follow(&mut self) {
        let action = self
            .runner
            .app()
            .reading
            .as_ref()
            .and_then(|reading| reading.links.first())
            .map(|(action, _)| *action)
            .expect("the article has a link");
        self.act(action);
    }

    /// The title of the article being read.
    #[must_use]
    pub fn reading(&self) -> Option<&str> {
        let app = self.runner.app();
        (app.view == View::Article)
            .then_some(app.reading.as_ref())
            .flatten()
            .map(|reading| reading.title.as_str())
    }

    /// The block at the top of the page being read.
    #[must_use]
    pub fn at(&self) -> Option<u32> {
        let reading = self.runner.app().reading.as_ref()?;
        Some(reading.view.memory()?.at)
    }

    /// # Panics
    ///
    /// When nothing has been drawn.
    #[must_use]
    pub fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("something is drawn")
    }

    #[must_use]
    pub fn says(&self, words: &str) -> bool {
        format!("{:?}", self.screen()).contains(words)
    }

    /// The application, put down and picked up again.
    #[must_use]
    pub fn reopened(self, words: &'static Words) -> Self {
        Self::open(words, self.kept, self.metrics)
    }

    /// # Panics
    ///
    /// When something on the screen has no room.
    #[track_caller]
    pub fn assert_fits(&self) {
        let screen = self.screen();
        let chrome = Chrome::for_screen(screen, false, Chrome::measuring(true).status);
        let errors: Vec<_> = kobo_ui::with_text_scale(self.metrics.text_scale, || {
            screen
                .diagnostics(&self.metrics, &chrome)
                .issues
                .into_iter()
                .filter(|issue| issue.severity == DiagnosticSeverity::Error)
                .collect()
        });
        assert!(errors.is_empty(), "{errors:?} on {screen:?}");
    }
}

/// Goes through every kind of screen of one sample, on one panel at one text
/// size.
///
/// The samples share their screens and differ in what is on them: long
/// contents in a manual, a search field and an alphabet in a library.
///
/// # Panics
///
/// When a screen does not fit, or does not come up.
#[track_caller]
pub fn assert_every_screen_fits(
    words: &'static Words,
    metrics: DisplayMetrics,
    sample: &Sample,
    query: &str,
) {
    let mut bench = Bench::open(words, Kept::default(), metrics);
    assert!(bench.says("kobo send"), "the first page says what to send");
    for way in words.ways {
        for _ in 0..4 {
            bench.assert_fits();
            if !bench.says(&way.command.replace('-', "\u{2011}")) {
                bench.turn(true);
            }
        }
        assert!(bench.says(&way.command.replace('-', "\u{2011}")));
    }
    for _ in 0..4 {
        bench.turn(true);
        bench.assert_fits();
    }
    let last = words.samples.last().map(|sample| sample.title);
    assert_eq!(bench.titles().last().map(String::as_str), last);
    let kept = Kept::sent(&[("One that was sent", sample.bytes), ("Damaged", &[0; 200])]);
    let mut bench = Bench::open(words, kept, metrics);
    bench.assert_fits();
    bench.tap("pack-1");
    assert!(bench.says("could not be opened"));
    bench.assert_fits();
    for _ in 0..4 {
        if !bench.says("kobo send") {
            bench.turn(true);
            bench.assert_fits();
        }
    }
    assert!(bench.says("kobo send"), "how to add one is still there");
    bench.tap("pack-0");
    for tab in ["tab-start", "tab-letters", "tab-recent"] {
        bench.tap(tab);
        bench.assert_fits();
    }
    bench.tap("tab-letters");
    bench.tap("letter-0");
    bench.assert_fits();
    bench.turn(true);
    bench.assert_fits();
    bench.back();
    bench.look_up(query);
    bench.assert_fits();
    bench.tap("inside");
    bench.assert_fits();
    bench.back();
    bench.look_up("zzzz");
    assert!(bench.says("No title has a word"));
    bench.assert_fits();
    bench.back();
    bench.tap("about");
    bench.assert_fits();
    bench.tap("remove");
    bench.assert_fits();
    bench.tap("keep");
    bench.back();
    bench.look_up(query);
    let first = bench.titles().first().cloned().expect("something is found");
    bench.tap_row(&first);
    assert!(bench.reading().is_some());
    for _ in 0..3 {
        bench.assert_fits();
        bench.turn(true);
    }
    bench.back();
    bench.back();
    bench.tap("tab-recent");
    assert!(!bench.titles().is_empty());
    bench.assert_fits();
}
