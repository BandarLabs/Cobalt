//! The application end to end, against a store, a shelf and a network held
//! in memory. The novel is made up here and stands in the file of a real one,
//! between the first and last words that one is found by.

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
const FRIDAY: i64 = 20_812;

const HOUND: u32 = 2_852;

thread_local! {
    /// The day it is for the test on this thread.
    static DAY: Cell<i64> = const { Cell::new(FRIDAY) };
}

fn set_day(day: i64) {
    DAY.set(day);
}

#[allow(
    clippy::unnecessary_wraps,
    reason = "a reader that knows the date is one of the two answers the app allows for"
)]
fn day() -> Option<i64> {
    Some(DAY.get())
}

fn no_day() -> Option<i64> {
    None
}

/// A file as Project Gutenberg would send it, with twelve chapters that take
/// about ten minutes each, after enough front matter to need a second piece.
fn file(id: u32) -> Vec<u8> {
    let novel = novels::find(id).expect("a novel of the table");
    let (opening, closing) = novel.marks.expect("a novel found by its words");
    file_of(&novel.title, opening, closing)
}

fn file_of(title: &str, opening: &str, closing: &str) -> Vec<u8> {
    let mut out = format!(
        "The Project Gutenberg eBook of {title}\r\n\r\n*** START OF THE PROJECT GUTENBERG EBOOK \
         ***\r\n\r\nCONTENTS\r\n\r\n CHAPTER I.\r\n\r\n\r\n"
    );
    for _ in 0..350 {
        out.push_str(
            &"A note on the volunteers who typed this book and read it twice.\r\n".repeat(10),
        );
        out.push_str("\r\n");
    }
    let line = "the rain had not stopped since the morning and nobody went out\r\n";
    for chapter in [
        "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII",
    ] {
        out.push_str(&format!("\r\n\r\n\r\nCHAPTER {chapter}.\r\n\r\n\r\n"));
        for paragraph in 0..16 {
            if chapter == "I" && paragraph == 0 {
                out.push_str(opening);
                out.push_str("\r\n");
            }
            for _ in 0..12 {
                out.push_str(line);
            }
            if chapter == "XII" && paragraph == 15 {
                out.push_str(closing);
                out.push_str("\r\n");
            }
            out.push_str("\r\n");
        }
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
        Self::on(world, CLARA_BW_METRICS, day)
    }

    fn on(world: World, metrics: DisplayMetrics, today: fn() -> Option<i64>) -> Self {
        let app = App {
            today,
            ..App::default()
        };
        let mut bench = Self {
            runner: AppRunner::with_metrics(app, metrics),
            world,
            metrics,
            screen: None,
        };
        let commands = bench.runner.start();
        bench.serve(commands);
        bench
    }

    /// A reader with the made up novel started and its first part open.
    fn started() -> Self {
        set_day(FRIDAY);
        let mut world = World::default();
        world.web.insert(HOUND, file(HOUND));
        let mut bench = Self::open(world);
        bench.choose(HOUND);
        bench.tap(views::START);
        bench
    }

    /// The same reader with the app opened again.
    fn again(self) -> Self {
        Self::on(self.world, self.metrics, day)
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

    /// Opens the page of one of the chosen novels, from the front.
    fn choose(&mut self, id: u32) {
        let novel = novels::find(id).expect("a chosen novel");
        let kind = novel.kinds.chars().next().expect("a kind");
        self.tap(&views::shelf_action(Shelf::Kind(kind)));
        self.tap(&format!("{}{id}", views::NOVEL));
        assert_eq!(self.app().here(), Place::Novel(id));
    }

    fn app(&self) -> &App {
        self.runner.app()
    }

    fn says(&self, words: &str) -> bool {
        let printed = self.app().printed(&self.metrics);
        let page = printed.map_or_else(String::new, |page| {
            let lines: Vec<String> = page.words.into_iter().map(|line| line.text).collect();
            lines.join(" ")
        });
        page.contains(words)
            || format!("{:?}", self.screen.as_ref().expect("a screen")).contains(words)
    }

    /// Turns the pages of the open part until it closes.
    fn read_to_the_end(&mut self) -> usize {
        for pages in 1..400 {
            self.tap(kobo_read::action::FORWARD);
            if self.app().here() != Place::Reading {
                return pages;
            }
        }
        panic!("a part of more than four hundred pages");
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
        assert!(
            errors.is_empty(),
            "{errors:#?} on {:?}, {screen:#?}",
            self.metrics
        );
        self.assert_well_set();
    }

    /// Whether a drawn page has every line inside its margins, no two lines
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
        let layout = screen.layout_with(&self.metrics, &kobo_sdk::Chrome::default());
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

#[test]
fn choosing_a_novel_fetches_it_and_opens_the_first_part() {
    let bench = Bench::started();
    assert_eq!(bench.app().here(), Place::Reading);
    assert!(bench.says("Part 1 of 6"));
    assert!(bench.says("Friday 25 December"));
    assert!(bench.world.shelf.contains_key("pg2852.txt"));
    assert!(bench.world.shelf.contains_key("pg2852.map"));
    // More than one piece, so the joining of pieces is under test here too.
    assert!(bench.world.asked >= 2, "{}", bench.world.asked);
}

#[test]
fn reading_to_the_last_page_ends_the_day() {
    let mut bench = Bench::started();
    let pages = bench.read_to_the_end();
    assert!(pages > 5, "{pages}");
    assert_eq!(bench.app().here(), Place::Today);
    assert!(bench.says("Part 2 of 6"));
    assert!(bench.says("Saturday 26 December"));
    assert!(bench.says("Read it now"));
    // Opened again the same day, it is still finished with.
    let bench = bench.again();
    assert_eq!(bench.app().here(), Place::Today);
    // The next day opens on the next part, which starts with its own words.
    set_day(FRIDAY + 1);
    let mut bench = bench.again();
    assert_eq!(bench.app().here(), Place::Today);
    assert!(bench.says("the rain had not stopped"));
    bench.tap(views::READ);
    assert_eq!(bench.app().here(), Place::Reading);
    assert!(bench.says("Part 2 of 6"));
}

#[test]
fn a_part_left_in_the_middle_opens_at_the_same_page() {
    let mut bench = Bench::started();
    for _ in 0..3 {
        bench.tap(kobo_read::action::FORWARD);
    }
    let page = bench.app().book.reader().unwrap().page_number();
    assert_eq!(page, 4);
    let mut bench = bench.again();
    assert_eq!(bench.app().here(), Place::Reading);
    assert_eq!(bench.app().book.reader().unwrap().page_number(), page);
    bench.act(ActionId::BACK);
    assert_eq!(bench.app().here(), Place::Today);
    assert!(bench.says("Go on reading"));
    assert!(bench.app().current().unwrap().past.is_empty());
}

#[test]
fn a_part_can_be_marked_as_read_without_turning_its_pages() {
    let mut bench = Bench::started();
    bench.tap(kobo_read::action::FORWARD);
    bench.act(ActionId::BACK);
    bench.tap(views::MARK_READ);
    assert_eq!(bench.app().current().unwrap().past.len(), 1);
    assert!(bench.says("Part 2 of 6"));
}

#[test]
fn a_week_away_leaves_one_part_to_read() {
    let mut bench = Bench::started();
    bench.read_to_the_end();
    set_day(FRIDAY + 9);
    let mut bench = bench.again();
    bench.tap(views::READ);
    assert_eq!(bench.app().here(), Place::Reading);
    assert!(bench.says("Part 2 of 6"));
    assert!(bench.says("Sunday 3 January"));
    bench.read_to_the_end();
    assert!(bench.says("Part 3 of 6"));
    assert!(bench.says("Monday 4 January"));
}

#[test]
fn a_day_that_is_not_chosen_opens_on_the_date_of_the_next_part() {
    let mut bench = Bench::started();
    bench.read_to_the_end();
    bench.tap(views::SCHEDULE);
    for weekend in [5, 6] {
        bench.tap(&format!("{}{weekend}", views::WEEKDAY));
    }
    set_day(FRIDAY + 1);
    let mut bench = bench.again();
    assert_eq!(bench.app().here(), Place::Today);
    assert!(bench.says("Monday 28 December"));
    bench.tap(views::READ);
    assert_eq!(bench.app().here(), Place::Reading);
}

#[test]
fn a_new_length_cuts_the_parts_that_are_left() {
    let mut bench = Bench::started();
    bench.read_to_the_end();
    bench.tap(views::SCHEDULE);
    bench.tap(&format!("{}10", views::LENGTH));
    bench.act(ActionId::BACK);
    assert!(bench.says("Part 2 of 11"));
}

#[test]
fn an_old_part_opens_again_and_does_not_count_twice() {
    let mut bench = Bench::started();
    bench.read_to_the_end();
    bench.tap(views::PARTS);
    bench.tap(&format!("{}1", views::PART));
    assert_eq!(bench.app().here(), Place::Reading);
    // It was read to the end, and starts from the beginning again.
    assert_eq!(bench.app().book.reader().unwrap().page_number(), 1);
    // A reader switched off in the middle of it comes back to it.
    let mut bench = bench.again();
    assert!(bench.says("Part 1 of 6"));
    bench.read_to_the_end();
    assert_eq!(bench.app().current().unwrap().past.len(), 1);
}

#[test]
fn going_on_to_a_later_part_asks_first_and_leaves_out_those_between() {
    let mut bench = Bench::started();
    bench.act(ActionId::BACK);
    bench.tap(views::PARTS);
    bench.tap(&format!("{}4", views::PART));
    assert!(bench.says("Parts 1 to 3 are marked as left out."));
    bench.tap("no");
    assert_eq!(bench.app().here(), Place::Parts);
    bench.tap(&format!("{}4", views::PART));
    bench.tap(views::YES);
    assert_eq!(bench.app().here(), Place::Reading);
    assert!(bench.says("Part 4 of 6"));
}

#[test]
fn the_last_part_ends_the_novel() {
    let mut bench = Bench::started();
    for day in 1..=6 {
        assert_eq!(bench.app().here(), Place::Reading);
        bench.read_to_the_end();
        set_day(FRIDAY + day);
        bench = bench.again();
        if day < 6 {
            bench.tap(views::READ);
        }
    }
    assert_eq!(bench.app().here(), Place::Today);
    assert!(bench.says("All parts read"));
    assert!(bench.says("Wednesday 30 December"));
    bench.tap(views::AGAIN);
    bench.tap(views::YES);
    assert_eq!(bench.app().here(), Place::Reading);
    assert!(bench.says("Part 1 of 6"));
}

#[test]
fn a_reader_that_does_not_know_the_date_shows_none() {
    let mut world = World::default();
    world.web.insert(HOUND, file(HOUND));
    let mut bench = Bench::on(world, CLARA_BW_METRICS, no_day);
    bench.choose(HOUND);
    assert!(!bench.says("December"));
    bench.tap(views::START);
    assert_eq!(bench.app().here(), Place::Reading);
    bench.read_to_the_end();
    assert!(bench.says("Part 2 of 6"));
    assert!(!bench.says("1970"));
}

#[test]
fn a_network_that_goes_half_way_is_picked_up_where_it_stopped() {
    set_day(FRIDAY);
    let mut world = World {
        goes_after: Some(1),
        ..World::default()
    };
    world.web.insert(HOUND, file(HOUND));
    let mut bench = Bench::open(world);
    bench.choose(HOUND);
    bench.tap(views::START);
    assert_eq!(bench.app().here(), Place::Fetching(HOUND));
    assert!(bench.says("Wi-Fi"));
    bench.assert_fits();
    bench.world.goes_after = None;
    bench.tap(views::RETRY);
    assert_eq!(bench.app().here(), Place::Reading);
    assert_eq!(
        bench.world.asked,
        file(HOUND).len().div_ceil(256 * 1024),
        "a piece was fetched twice"
    );
}

#[test]
fn a_file_without_the_novel_in_it_says_so_and_keeps_nothing() {
    let mut world = World::default();
    world.web.insert(HOUND, b"Another book.\r\n\r\n".to_vec());
    let mut bench = Bench::open(world);
    bench.choose(HOUND);
    bench.tap(views::START);
    assert!(bench.says("has changed"));
    assert!(bench.world.shelf.is_empty());
    bench.act(ActionId::BACK);
    assert_eq!(bench.app().here(), Place::Novel(HOUND));
}

#[test]
fn a_full_reader_says_so_and_can_be_tried_again() {
    let mut world = World {
        full: true,
        ..World::default()
    };
    world.web.insert(HOUND, file(HOUND));
    let mut bench = Bench::open(world);
    bench.choose(HOUND);
    bench.tap(views::START);
    assert!(bench.says("not enough room"));
    bench.assert_fits();
    bench.world.full = false;
    bench.tap(views::RETRY);
    assert_eq!(bench.app().here(), Place::Reading);
}

#[test]
fn a_text_that_is_not_whole_is_offered_again_and_the_place_is_kept() {
    let mut bench = Bench::started();
    bench.read_to_the_end();
    set_day(FRIDAY + 1);
    bench
        .world
        .shelf
        .get_mut("pg2852.txt")
        .unwrap()
        .truncate(9_000);
    let mut bench = bench.again();
    assert_eq!(bench.app().here(), Place::Today);
    assert!(bench.says("no longer whole"));
    bench.assert_fits();
    bench.tap(views::FETCH_AGAIN);
    assert_eq!(bench.app().here(), Place::Reading);
    assert!(bench.says("Part 2 of 6"));
}

#[test]
fn a_novel_that_is_removed_leaves_nothing_behind() {
    let mut bench = Bench::started();
    bench.act(ActionId::BACK);
    bench.tap(views::NOVELS);
    bench.choose(HOUND);
    bench.tap(views::REMOVE);
    bench.tap(views::YES);
    // Back to the list it was chosen from.
    assert!(matches!(bench.app().here(), Place::Shelf(_)));
    assert!(bench.world.shelf.is_empty());
    let bench = bench.again();
    assert_eq!(bench.app().here(), Place::Novels);
}

#[test]
fn a_damaged_record_is_put_by_and_said_once() {
    let mut world = World::default();
    world
        .store
        .insert(store::KEY.to_owned(), b"\x00\x01 nothing".to_vec());
    let mut bench = Bench::open(world);
    assert!(bench.says("damaged"));
    assert_eq!(
        bench.world.store.get(store::UNREAD_KEY).map(Vec::as_slice),
        Some(b"\x00\x01 nothing".as_slice())
    );
    bench.choose(HOUND);
    assert!(!bench.says("damaged"));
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
        set_day(FRIDAY);
        let mut world = World::default();
        world.web.insert(HOUND, file(HOUND));
        let mut bench = Bench::on(world, metrics, day);
        bench.assert_fits();
        for way in [views::SPANS, views::AUTHORS, views::ABOUT] {
            bench.tap(way);
            bench.assert_fits();
            bench.tap(views::LATER);
            bench.assert_fits();
            bench.act(ActionId::BACK);
        }
        for shelf in [Shelf::Serials, Shelf::Here, Shelf::Kind('S')] {
            bench.tap(&views::shelf_action(shelf));
            bench.assert_fits();
            bench.tap(views::LATER);
            bench.assert_fits();
            bench.act(ActionId::BACK);
        }
        // The titles hardest to set: the longest, and the longest word.
        let mut hard: Vec<&Novel> = novels::all().iter().collect();
        hard.sort_by_key(|novel| {
            let longest = novel.title.split(' ').map(str::len).max().unwrap_or(0);
            std::cmp::Reverse(novel.title.len() + 4 * longest)
        });
        for novel in hard.into_iter().take(12) {
            bench.choose(novel.id);
            bench.assert_fits();
            bench.tap(views::SCHEDULE);
            // The longest that the days can be written.
            bench.assert_fits();
            bench.tap(&format!("{}1", views::WEEKDAY));
            bench.assert_fits();
            bench.tap(&format!("{}1", views::WEEKDAY));
            bench.act(ActionId::BACK);
            bench.act(ActionId::BACK);
            bench.act(ActionId::BACK);
        }
        bench.choose(HOUND);
        bench.tap(views::START);
        assert_eq!(bench.app().here(), Place::Reading);
        for _ in 0..4 {
            bench.assert_fits();
            bench.tap(kobo_read::action::FORWARD);
        }
        bench.act(ActionId::BACK);
        bench.assert_fits();
        bench.tap(views::PARTS);
        bench.assert_fits();
        bench.tap(&format!("{}5", views::PART));
        bench.assert_fits();
        bench.tap("no");
        bench.act(ActionId::BACK);
        bench.tap(views::MARK_READ);
        bench.assert_fits();
        bench.tap(views::NOVELS);
        bench.choose(HOUND);
        bench.assert_fits();
        bench.tap(views::REMOVE);
        bench.assert_fits();
    }
}

#[test]
fn the_front_of_every_week_of_two_years_is_well_set() {
    for metrics in panels() {
        for week in (0..104).step_by(if metrics.text_scale == TextScale::Default {
            1
        } else {
            9
        }) {
            set_day(FRIDAY + week * 7);
            Bench::on(World::default(), metrics, day).assert_fits();
        }
    }
}

#[test]
fn a_novel_found_by_a_search_is_fetched_cut_and_still_known_the_next_day() {
    set_day(FRIDAY);
    let mut world = World::default();
    // Not one of those the app came with, so nothing is known of its words.
    let novel = Catalogue::open()
        .search("bobbsey twins at school")
        .into_iter()
        .find(|novel| novels::find(novel.id).is_none())
        .expect("a novel of the catalogue");
    world.web.insert(
        novel.id,
        file_of(&novel.title, "It began to rain.", "It stopped."),
    );
    let mut bench = Bench::open(world);
    bench.tap(views::FIND);
    bench.assert_fits();
    let commands = bench.runner.type_text("bobbsey twins at school");
    bench.serve(commands);
    assert_eq!(bench.app().here(), Place::Shelf(Shelf::Found));
    bench.assert_fits();
    bench.tap(&format!("{}{}", views::NOVEL, novel.id));
    bench.assert_fits();
    bench.tap(views::START);
    assert_eq!(bench.app().here(), Place::Reading, "{:?}", bench.screen);
    assert!(bench.says("Part 1 of "));
    bench.read_to_the_end();
    set_day(FRIDAY + 1);
    let bench = bench.again();
    assert!(bench.says("Bobbsey"));
    assert!(bench.says("Part 2 of "));
}

#[test]
fn a_book_that_was_sent_waits_on_its_own_page_and_its_file_goes() {
    set_day(FRIDAY);
    let text = String::from_utf8(file_of(
        "The Slow River",
        "It began to rain.",
        "It stopped.",
    ))
    .unwrap()
    .replace("Project Gutenberg", "Our Own Press");
    let sha256 = "0a1b2c3d".repeat(8);
    let sent = kobo_inbox::Sent {
        file: kobo_inbox::file_name(&sha256, "txt"),
        title: "The Slow River".to_owned(),
        kind: "txt".to_owned(),
        bytes: text.len() as u64,
        sha256: sha256.clone(),
    };
    let mut world = World::default();
    world.shelf.insert(sent.file.clone(), text.into_bytes());
    world.shelf.insert(
        kobo_inbox::MANIFEST.to_owned(),
        kobo_inbox::encode(std::slice::from_ref(&sent)),
    );
    let mut bench = Bench::open(world);
    let id = own::number(&sha256);
    assert_eq!(bench.app().here(), Place::Novel(id), "{:?}", bench.screen);
    assert!(bench.says("The Slow River"));
    assert!(!bench.world.shelf.contains_key(&sent.file));
    bench.assert_fits();
    bench.tap(views::START);
    assert_eq!(bench.app().here(), Place::Reading);
    bench.act(ActionId::BACK);
    let mut bench = bench.again();
    assert!(bench.says("The Slow River"));
    bench.tap(views::NOVELS);
    bench.tap(&views::shelf_action(Shelf::Here));
    bench.assert_fits();
    bench.tap(&format!("{}{id}", views::NOVEL));
    bench.tap(views::REMOVE);
    assert!(bench.says("send it again"));
    bench.assert_fits();
    bench.tap(views::YES);
    assert!(!bench.world.shelf.contains_key(&novels::text_name(id)));
}

#[test]
fn a_sent_file_that_is_no_book_is_named_and_let_go_of() {
    let sha256 = "00112233".repeat(8);
    let sent = kobo_inbox::Sent {
        file: kobo_inbox::file_name(&sha256, "epub"),
        title: "Holiday".to_owned(),
        kind: "epub".to_owned(),
        bytes: 9,
        sha256,
    };
    let mut world = World::default();
    world.shelf.insert(sent.file.clone(), b"PK not it".to_vec());
    world.shelf.insert(
        kobo_inbox::MANIFEST.to_owned(),
        kobo_inbox::encode(std::slice::from_ref(&sent)),
    );
    let mut bench = Bench::open(world);
    assert!(bench.says("Holiday"));
    bench.assert_fits();
    assert!(!bench.world.shelf.contains_key(&sent.file));
    bench.tap(views::ABOUT);
    assert!(!bench.says("Holiday"));
}
