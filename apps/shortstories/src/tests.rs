//! The application end to end, against a store, a shelf and a network held
//! in memory. The collections are made up here, with the stories of the list
//! standing in them between their own first and last words. The front is a
//! picture, so its words are read from the page it was drawn from.

use super::*;
use kobo_sdk::{
    Chrome as Shell, DiagnosticSeverity, DisplayMetrics, Task, TaskError, TextScale,
    CLARA_BW_METRICS,
};
use std::collections::{BTreeMap, VecDeque};

const SMALL_PANEL: DisplayMetrics = DisplayMetrics {
    width: 758,
    height: 1024,
    pixels_per_inch: 212,
    ..CLARA_BW_METRICS
};

/// Friday 25 December 2026.
const CHRISTMAS_DAY: i64 = 20_812;

thread_local! {
    /// What day it is on the reader of a test.
    static DAY: Cell<i64> = const { Cell::new(CHRISTMAS_DAY) };
}

/// The collection that holds Eveline and Araby.
const DUBLINERS: u32 = 2_814;

fn story(key: &str) -> &'static Story {
    stories::find(key).expect("a story of the list")
}

/// A collection as Project Gutenberg would send it, with every story of the
/// list that is in it.
fn collection(file: u32) -> Vec<u8> {
    let mut out = "*** START OF THE PROJECT GUTENBERG EBOOK ***\r\n\r\nCONTENTS\r\n\r\n".to_owned();
    let line = "the rain had not stopped since the morning and nobody went out\r\n";
    for story in stories::all().iter().filter(|story| story.file == file) {
        out.push_str("\r\n\r\n\r\nA HEADING\r\n\r\n\r\n");
        out.push_str(story.opening);
        out.push_str("\r\n");
        for _ in 0..12 {
            for _ in 0..8 {
                out.push_str(line);
            }
            out.push_str("\r\n");
        }
        out.push_str(line);
        out.push_str(story.closing);
        out.push_str("\r\n\r\n");
    }
    out.push_str("*** END OF THE PROJECT GUTENBERG EBOOK ***\r\n");
    out.into_bytes()
}

/// What outlives one run of the application.
#[derive(Clone, Default)]
struct World {
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    web: BTreeMap<u32, Vec<u8>>,
    /// How many pieces were asked for.
    asked: usize,
    /// How many pieces come before the network goes.
    goes_after: Option<usize>,
    full: bool,
}

struct Bench {
    runner: AppRunner<App>,
    world: World,
    metrics: DisplayMetrics,
    screen: Option<Screen>,
}

impl Bench {
    fn open(world: World) -> Self {
        Self::on(world, CLARA_BW_METRICS)
    }

    fn on(world: World, metrics: DisplayMetrics) -> Self {
        let mut bench = Self {
            runner: AppRunner::with_metrics(
                App {
                    today: || Some(DAY.get()),
                    ..App::default()
                },
                metrics,
            ),
            world,
            metrics,
            screen: None,
        };
        let commands = bench.runner.start();
        bench.serve(commands);
        bench
    }

    /// The same reader with the app opened again.
    fn again(self) -> Self {
        Self::on(self.world, self.metrics)
    }

    /// Answers everything the application asks for until it asks for nothing.
    fn serve(&mut self, commands: Vec<Command>) {
        let mut waiting: VecDeque<Command> = commands.into();
        let mut steps = 0;
        while let Some(command) = waiting.pop_front() {
            steps += 1;
            assert!(steps < 10_000, "the application never comes to rest");
            match command {
                Command::SetScreen(screen) => self.screen = Some(screen),
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(self.runner.store_result(result));
                }
                Command::Spawn { task, work } => {
                    let outcome = self.fetch(work);
                    waiting.extend(self.runner.task_outcome(task, outcome));
                }
                _ => {}
            }
        }
    }

    fn fetch(&mut self, work: Task) -> TaskOutcome {
        let Task::Fetch {
            url,
            offset,
            max_bytes,
            ..
        } = work
        else {
            return TaskOutcome::Completed(Vec::new());
        };
        if self
            .world
            .goes_after
            .is_some_and(|most| self.world.asked >= most)
        {
            return TaskOutcome::Failed(TaskError::Offline);
        }
        self.world.asked += 1;
        let file = self
            .world
            .web
            .iter()
            .find(|(id, _)| url.ends_with(&format!("/pg{id}.txt")));
        let Some((_, file)) = file else {
            return TaskOutcome::Failed(TaskError::NotFound);
        };
        let from = (offset as usize).min(file.len());
        let to = (from + max_bytes as usize).min(file.len());
        TaskOutcome::Completed(file[from..to].to_vec())
    }

    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        let size = |bytes: &Vec<u8>| u32::try_from(bytes.len()).expect("size");
        match request {
            StoreRequest::Save { key, value } => {
                if self.world.full {
                    return StoreResult::Denied(StoreError::NoRoom);
                }
                self.world.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.world.store.get(&key).cloned(),
                key,
            },
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                ..
            } => {
                if self.world.full {
                    return StoreResult::Denied(StoreError::NoRoom);
                }
                let file = self.world.shelf.entry(name.clone()).or_default();
                file.truncate(offset as usize);
                file.extend(bytes);
                StoreResult::ShelfWritten {
                    name,
                    size: size(file),
                }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => {
                let Some(file) = self.world.shelf.get(&name) else {
                    return StoreResult::Denied(StoreError::Missing);
                };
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
                self.world.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            other => panic!("the application has no use for {other:?}"),
        }
    }

    fn act(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.serve(commands);
    }

    fn tap(&mut self, name: &str) {
        self.act(action_id(name));
    }

    fn choose(&mut self, key: &str) {
        self.tap(&format!("{}{key}", views::STORY));
    }

    /// Goes to a shelf the way the owner does, by way of the page it is on.
    fn open_shelf(&mut self, wanted: Shelf) {
        self.tap(&views::shelf_action(wanted));
        assert_eq!(self.app().here(), Place::Shelf(wanted));
    }

    fn search(&mut self, wanted: &str) {
        self.tap(views::FIND);
        let commands = self.runner.type_text(wanted);
        self.serve(commands);
    }

    fn app(&self) -> &App {
        self.runner.app()
    }

    /// Whether the screen says something, in its own words or in the ones set
    /// on the page it shows.
    fn says(&self, words: &str) -> bool {
        let printed = self
            .app()
            .printed(&self.metrics)
            .is_some_and(|page| page.words.iter().any(|line| line.text.contains(words)));
        printed || format!("{:?}", self.screen.as_ref().expect("a screen")).contains(words)
    }

    /// Turns the pages of the open story until it closes.
    fn read_to_the_end(&mut self) -> usize {
        for pages in 1..400 {
            self.tap(kobo_read::action::FORWARD);
            if self.app().here() != Place::Reading {
                return pages;
            }
        }
        panic!("a story of more than four hundred pages");
    }

    #[track_caller]
    fn assert_fits(&self) {
        let screen = self.screen.as_ref().expect("a screen");
        let chrome = Shell::for_screen(screen, false, Shell::measuring(true).status);
        let errors: Vec<_> = screen
            .diagnostics(&self.metrics, &chrome)
            .issues
            .into_iter()
            .filter(|issue| issue.severity == DiagnosticSeverity::Error)
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
        self.assert_well_set();
    }

    /// That a page set in type has no line off its edges, no two lines set
    /// over each other and nothing to tap that is off the page.
    #[track_caller]
    fn assert_well_set(&self) {
        let Some(page) = self.app().printed(&self.metrics) else {
            return;
        };
        let (width, height) = (
            self.metrics.width,
            i32::try_from(page.height).expect("a height"),
        );
        for (at, line) in page.words.iter().enumerate() {
            assert!(
                line.left >= 0 && line.right <= width && line.top >= 0 && line.foot <= height,
                "{line:?} is off a page of {width} by {height}"
            );
            for other in &page.words[..at] {
                let over = line.left < other.right
                    && other.left < line.right
                    && line.top < other.foot
                    && other.top < line.foot;
                // The large first letter stands beside the lines it opens.
                let first = other.text.chars().count() <= 2 || line.text.chars().count() <= 2;
                assert!(
                    !over || first,
                    "{line:?} is over {other:?}, {:?}",
                    self.metrics
                );
            }
        }
        // A target that hangs over the edge of what may be tapped is dropped
        // without a word, so each of them is looked for on the screen itself.
        let screen = self.screen.as_ref().expect("a screen");
        let layout = screen.layout_with(&self.metrics, &Shell::default());
        for place in &page.places {
            let link = format!("QuietLink({:?})", action_id(&place.action));
            assert!(
                layout
                    .nodes
                    .iter()
                    .any(|node| format!("{:?}", node.kind) == link),
                "{} cannot be tapped at {} to {} of {:?}",
                place.action,
                place.y,
                place.y + place.height,
                layout.content
            );
        }
    }
}

/// A network with one collection in it.
fn world() -> World {
    let mut world = World::default();
    world.web.insert(DUBLINERS, collection(DUBLINERS));
    world
}

#[test]
fn the_front_has_the_story_for_the_evening_and_a_tap_opens_it() {
    let story = nights::tonight(Some(CHRISTMAS_DAY)).expect("a story");
    let mut world = World::default();
    world.web.insert(story.file, collection(story.file));
    let mut bench = Bench::open(world);
    assert!(bench.says("Friday 25 December 2026"));
    assert!(bench.says("Tonight\u{2019}s story"));
    assert!(bench.says(story.author));
    bench.assert_fits();
    bench.choose(story.key);
    assert_eq!(bench.app().here(), Place::Reading);
    bench.act(ActionId::BACK);
    assert_eq!(bench.app().here(), Place::Front);
}

#[test]
fn a_story_is_fetched_with_the_others_of_its_collection_and_opened() {
    let mut bench = Bench::open(world());
    bench.choose("eveline");
    assert_eq!(bench.app().here(), Place::Reading);
    assert!(bench.says("James Joyce"));
    assert!(bench.world.shelf.contains_key("eveline.txt"));
    let kept = bench.world.shelf.len();
    let together: Vec<&Story> = stories::with(story("eveline"));
    assert_eq!(kept, together.len());
    // The others need no network.
    bench.act(ActionId::BACK);
    bench.world.web.clear();
    for story in together {
        bench.choose(story.key);
        assert_eq!(bench.app().here(), Place::Reading);
        bench.act(ActionId::BACK);
    }
}

#[test]
fn going_on_from_the_last_page_marks_the_story_as_read() {
    let mut bench = Bench::open(world());
    bench.choose("araby");
    let pages = bench.read_to_the_end();
    assert!(pages > 1, "{pages}");
    assert_eq!(bench.app().here(), Place::Front);
    assert!(bench.app().saved.read.contains("araby"));
    let mut bench = bench.again();
    assert_eq!(bench.app().here(), Place::Front);
    assert!(bench.app().saved.read.contains("araby"));
    bench.tap(&views::shelf_action(Shelf::Here));
    // Opened again, it starts at its first page.
    bench.choose("araby");
    assert_eq!(bench.app().book.reader().unwrap().page_number(), 1);
}

#[test]
fn a_story_closed_part_way_keeps_its_page_and_is_not_read() {
    let mut bench = Bench::open(world());
    bench.choose("araby");
    bench.tap(kobo_read::action::FORWARD);
    bench.act(ActionId::BACK);
    assert!(!bench.app().saved.read.contains("araby"));
    assert!(bench.app().is_begun(story("araby")));
    // The one that was begun stands first on the shelf of what is here.
    bench.tap(&views::shelf_action(Shelf::Here));
    assert_eq!(bench.app().on_show.borrow()[0].key, "araby");
    assert!(bench.says("James Joyce. Left part way"));
    bench.choose("araby");
    assert_eq!(bench.app().book.reader().unwrap().page_number(), 2);
}

#[test]
fn a_reader_switched_off_in_a_story_opens_at_the_same_page() {
    let mut bench = Bench::open(world());
    bench.choose("araby");
    bench.tap(kobo_read::action::FORWARD);
    let mut bench = bench.again();
    assert_eq!(bench.app().here(), Place::Reading);
    assert_eq!(bench.app().book.reader().unwrap().page_number(), 2);
    bench.act(ActionId::BACK);
    assert_eq!(bench.app().here(), Place::Front);
}

/// What the first version wrote, with a story kept, one read and one open.
#[test]
fn a_reader_that_had_the_first_version_opens_the_story_it_was_left_in() {
    let mut first = Bench::open(world());
    first.choose("araby");
    first.tap(kobo_read::action::FORWARD);
    let mut world = first.world;
    world.store.insert(
        store::KEY.to_owned(),
        b"short stories 1\nshelf 2\nopen araby\nkept araby\nkept eveline\nread eveline\n".to_vec(),
    );
    let bench = Bench::open(world);
    assert_eq!(bench.app().here(), Place::Reading);
    assert_eq!(bench.app().book.reader().unwrap().page_number(), 2);
    assert!(bench.app().saved.read.contains("eveline"));
}

#[test]
fn a_length_shows_the_kinds_there_are_of_it_and_then_only_those_stories() {
    let mut bench = Bench::open(World::default());
    bench.tap(&format!("{}0", views::BAND));
    assert_eq!(bench.app().here(), Place::Kinds(0));
    bench.tap(&views::shelf_action(Shelf::Kind(0, 0)));
    assert!(bench
        .app()
        .on_show
        .borrow()
        .iter()
        .all(|story| story.minutes() <= 10));
    // Another length keeps the kind, and going back goes to the kinds.
    bench.tap(&format!("{}2", views::BAND));
    assert_eq!(bench.app().here(), Place::Shelf(Shelf::Kind(0, 2)));
    assert!(bench
        .app()
        .on_show
        .borrow()
        .iter()
        .all(|story| story.minutes() > 20));
    bench.act(ActionId::BACK);
    assert_eq!(bench.app().here(), Place::Kinds(0));
    bench.act(ActionId::BACK);
    assert_eq!(bench.app().here(), Place::Front);
}

#[test]
fn every_story_can_be_reached_by_turning_the_pages_of_its_shelf() {
    let mut bench = Bench::open(World::default());
    for shelf in [
        Shelf::Kind(shelves::EVERY_KIND, 3),
        Shelf::Kind(7, shelves::ANY_LENGTH),
        Shelf::Author(3),
    ] {
        bench.open_shelf(shelf);
        let mut left: BTreeSet<&str> = shelf.stories().iter().map(|story| story.key).collect();
        for _ in 0..bench.app().listed.get().1 {
            for story in bench.app().on_show.borrow().iter() {
                left.remove(story.key);
            }
            bench.tap(views::LATER);
        }
        assert!(left.is_empty(), "{left:?}");
        bench.act(ActionId::BACK);
    }
}

#[test]
fn a_story_is_looked_for_by_its_title_or_its_author() {
    let mut bench = Bench::open(World::default());
    bench.search("zzzz");
    assert!(bench.says("No story on the list has zzzz"));
    bench.assert_fits();
    bench.search("chekhov dog");
    assert_eq!(bench.app().on_show.borrow()[0].key, "lady-with-the-dog");
    assert!(bench.says("Constance Garnett"));
    // The second search took the place of the first.
    bench.act(ActionId::BACK);
    assert_eq!(bench.app().here(), Place::Front);
}

/// Opens a shelf of a kind with every file its first page needs on the web.
fn shelf_with_its_files(goes_after: Option<usize>) -> (Bench, usize) {
    let mut bench = Bench::open(World::default());
    bench.open_shelf(Shelf::Kind(0, 0));
    let files = gather::by_file(&bench.app().not_kept());
    for file in &files {
        let number = file[0].file;
        bench.world.web.insert(number, collection(number));
    }
    bench.world.goes_after = goes_after;
    (bench, files.len())
}

#[test]
fn the_stories_of_a_page_are_fetched_only_after_asking_and_one_file_at_a_time() {
    let (mut bench, files) = shelf_with_its_files(None);
    let count = bench.app().not_kept().len();
    bench.tap(views::KEEP_SHELF);
    assert!(bench.says(&format!(
        "{count} stories on this page are not on this reader."
    )));
    bench.assert_fits();
    assert_eq!(bench.world.asked, 0);
    bench.tap("no");
    assert_eq!(bench.world.asked, 0);
    bench.tap(views::KEEP_SHELF);
    bench.tap(views::YES);
    assert_eq!(bench.app().here(), Place::Shelf(Shelf::Kind(0, 0)));
    assert!(bench.app().not_kept().is_empty());
    assert!(bench.app().notice.is_none());
    assert_eq!(bench.world.shelf.len(), count);
    assert!(bench.world.asked >= files);
    // Nothing is left to fetch, so nothing is offered.
    bench.tap(views::KEEP_SHELF);
    assert!(!bench.app().asking);
}

#[test]
fn a_page_cut_short_by_the_network_goes_on_with_the_file_it_stopped_at() {
    let (mut bench, _) = shelf_with_its_files(Some(2));
    bench.tap(views::KEEP_SHELF);
    bench.tap(views::YES);
    assert_eq!(bench.app().here(), Place::Fetching);
    assert!(bench.says("Wi-Fi"));
    bench.world.goes_after = None;
    bench.tap(views::RETRY);
    assert_eq!(bench.app().here(), Place::Shelf(Shelf::Kind(0, 0)));
    assert!(bench.app().not_kept().is_empty());
}

#[test]
fn a_file_without_the_story_in_it_says_so_and_keeps_nothing() {
    let mut world = World::default();
    world
        .web
        .insert(DUBLINERS, b"Another book.\r\n\r\n".to_vec());
    let mut bench = Bench::open(world);
    bench.choose("araby");
    assert!(bench.says("has changed"));
    assert!(bench.world.shelf.is_empty());
    bench.act(ActionId::BACK);
    assert_eq!(bench.app().here(), Place::Front);
}

#[test]
fn a_full_reader_says_so_and_can_be_tried_again() {
    let mut full = world();
    full.full = true;
    let mut bench = Bench::open(full);
    bench.choose("araby");
    assert!(bench.says("not enough room"));
    bench.assert_fits();
    bench.world.full = false;
    bench.tap(views::RETRY);
    assert_eq!(bench.app().here(), Place::Reading);
}

#[test]
fn a_story_that_is_gone_from_the_shelf_waits_to_be_asked_for() {
    let mut bench = Bench::open(world());
    bench.choose("araby");
    bench.act(ActionId::BACK);
    let asked = bench.world.asked;
    bench.world.shelf.remove("araby.txt");
    bench.choose("araby");
    assert_eq!(bench.app().here(), Place::Front);
    assert!(bench.says("no longer whole"));
    assert_eq!(bench.world.asked, asked);
    bench.assert_fits();
    bench.choose("araby");
    assert_eq!(bench.app().here(), Place::Reading);
}

#[test]
fn a_damaged_record_is_put_by_under_another_name() {
    let mut world = World::default();
    world
        .store
        .insert(store::KEY.to_owned(), b"\x00 nothing".to_vec());
    let bench = Bench::open(world);
    assert!(bench.says("damaged"));
    bench.assert_fits();
    assert_eq!(
        bench.world.store.get(store::UNREAD_KEY).map(Vec::as_slice),
        Some(b"\x00 nothing".as_slice())
    );
}

/// Every supported panel at the smallest, the usual and the largest text.
fn panels() -> impl Iterator<Item = DisplayMetrics> {
    [CLARA_BW_METRICS, SMALL_PANEL]
        .into_iter()
        .flat_map(|panel| {
            [TextScale::Smallest, TextScale::Default, TextScale::Largest]
                .into_iter()
                .map(move |text_scale| DisplayMetrics {
                    text_scale,
                    ..panel
                })
        })
}

#[test]
fn every_screen_fits_on_every_panel_at_every_size() {
    for metrics in panels() {
        let mut bench = Bench::on(world(), metrics);
        bench.assert_fits();
        for place in [
            views::KINDS,
            views::AUTHORS,
            views::ABOUT,
            "here",
            views::FIND,
        ] {
            bench.tap(place);
            bench.assert_fits();
            bench.act(ActionId::BACK);
        }
        for band in 0..stories::BANDS.len() {
            bench.tap(&format!("{}{band}", views::BAND));
            bench.assert_fits();
            bench.act(ActionId::BACK);
            bench.open_shelf(Shelf::Kind(shelves::EVERY_KIND, band));
            for _ in 0..bench.app().listed.get().1.min(9) {
                bench.assert_fits();
                bench.tap(views::LATER);
            }
            bench.tap(views::KEEP_SHELF);
            bench.assert_fits();
            bench.tap("no");
            bench.act(ActionId::BACK);
        }
        bench.search("the");
        bench.assert_fits();
        bench.act(ActionId::BACK);
        bench.world.goes_after = Some(0);
        bench.choose("araby");
        assert_eq!(bench.app().here(), Place::Fetching);
        bench.assert_fits();
        bench.world.goes_after = None;
        bench.tap(views::RETRY);
        assert_eq!(bench.app().here(), Place::Reading);
        while bench.app().here() == Place::Reading {
            bench.assert_fits();
            bench.tap(kobo_read::action::FORWARD);
        }
        bench.assert_fits();
    }
}

/// The front of evenings all through a year, whatever the length of the title and
/// of the names under it.
#[test]
fn every_story_of_an_evening_makes_a_front_that_is_well_set() {
    for metrics in [
        CLARA_BW_METRICS,
        DisplayMetrics {
            text_scale: TextScale::Largest,
            ..SMALL_PANEL
        },
    ] {
        let mut bench = Bench::on(World::default(), metrics);
        for night in (0..366).step_by(6) {
            DAY.set(CHRISTMAS_DAY + night);
            bench.tap(views::KINDS);
            bench.act(ActionId::BACK);
            bench.assert_fits();
        }
        DAY.set(CHRISTMAS_DAY);
    }
}

#[test]
fn the_longest_titles_and_names_fit_above_a_story() {
    let mut long: Vec<&Story> = stories::all().iter().collect();
    long.sort_by_key(|story| std::cmp::Reverse(story.title.len() + story.by().len()));
    for metrics in panels() {
        for story in long.iter().take(12) {
            let mut world = World::default();
            world.web.insert(story.file, collection(story.file));
            let mut bench = Bench::on(world, metrics);
            bench.choose(story.key);
            assert_eq!(bench.app().here(), Place::Reading, "{}", story.key);
            bench.assert_fits();
        }
    }
}
