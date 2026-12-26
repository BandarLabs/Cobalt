//! The application end to end, against a store, a shelf and a network held
//! in memory. The memos are whole ones whose distribution is unlimited.

use super::*;
use kobo_sdk::{
    Chrome as Shell, DenyReason, DeviceRequest, DeviceResult, DiagnosticSeverity, DisplayMetrics,
    Orientation, TaskError, TextScale, CLARA_BW_METRICS,
};
use std::collections::BTreeMap;

const SMALL_PANEL: DisplayMetrics = DisplayMetrics {
    width: 758,
    height: 1024,
    pixels_per_inch: 212,
    ..CLARA_BW_METRICS
};

const DHCP: &[u8] = include_bytes!("../fixtures/shelf/cobalt-sim-data/rfcs/rfc-2131.txt");
const PIGEONS: &[u8] = include_bytes!("../fixtures/shelf/cobalt-sim-data/rfcs/rfc-1149.txt");
const LEVELS: &[u8] = include_bytes!("../fixtures/shelf/cobalt-sim-data/rfcs/rfc-2119.txt");

/// What outlives one run of the application.
#[derive(Clone, Default)]
struct World {
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    web: BTreeMap<String, Vec<u8>>,
    /// Every address asked for.
    asked: Vec<String>,
    full: bool,
}

impl World {
    fn online() -> Self {
        let mut world = Self::default();
        for (number, bytes) in [(2131, DHCP), (1149, PIGEONS), (2119, LEVELS)] {
            world
                .web
                .insert(format!("{}.txt", book::address(number)), bytes.to_vec());
        }
        world
    }
}

struct Bench {
    runner: AppRunner<App>,
    world: World,
    metrics: DisplayMetrics,
    screen: Option<Screen>,
    /// How bright the lamp is, whoever set it.
    lamp: u8,
    /// Everything another application was asked to open.
    launched: Vec<String>,
    orientation: Orientation,
    pictures: BTreeMap<u32, (u32, u32)>,
}

impl Bench {
    fn open(world: World, metrics: DisplayMetrics) -> Self {
        let mut bench = Self {
            runner: AppRunner::with_metrics(App::default(), metrics),
            world,
            metrics,
            screen: None,
            lamp: 37,
            launched: Vec::new(),
            orientation: Orientation::Portrait,
            pictures: BTreeMap::new(),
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
                Command::SetOrientation(orientation) => self.orientation = orientation,
                Command::PutPicture {
                    handle,
                    width,
                    height,
                    ..
                } => {
                    self.pictures.insert(handle.0, (width, height));
                }
                Command::DropPicture(handle) => {
                    self.pictures.remove(&handle.0);
                }
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(self.runner.store_result(result));
                }
                Command::Spawn { task, work } => {
                    let outcome = match work {
                        Task::Fetch { url, .. } => {
                            self.world.asked.push(url.clone());
                            match self.world.web.get(&url) {
                                Some(bytes) => TaskOutcome::Completed(bytes.clone()),
                                None => TaskOutcome::Failed(TaskError::NotFound),
                            }
                        }
                        _ => TaskOutcome::Completed(Vec::new()),
                    };
                    waiting.extend(self.runner.task_outcome(task, outcome));
                }
                Command::Device(request) => {
                    let result = match request {
                        DeviceRequest::ReadFrontlight => {
                            DeviceResult::Frontlight { percent: self.lamp }
                        }
                        DeviceRequest::SetFrontlight { percent } => {
                            self.lamp = percent;
                            DeviceResult::Done
                        }
                        _ => DeviceResult::Denied(DenyReason::Unsupported),
                    };
                    waiting.extend(self.runner.device_result(result));
                }
                Command::Launch(address) => self.launched.push(address),
                _ => {}
            }
        }
    }

    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        let size = |bytes: &Vec<u8>| u32::try_from(bytes.len()).expect("size");
        match request {
            StoreRequest::Save { key, value } => {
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
                file.truncate(usize::try_from(offset).expect("offset"));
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
                let from = usize::try_from(offset).expect("offset").min(file.len());
                let to = (from + usize::try_from(length).expect("length")).min(file.len());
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

    fn ask(&mut self, words: &str) {
        self.tap(SEARCH);
        let commands = self.runner.type_text(words);
        self.serve(commands);
    }

    fn here(&self) -> Place {
        self.runner.app().trail.here()
    }

    fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen")
    }

    fn says(&self, words: &str) -> bool {
        format!("{:?}", self.screen()).contains(words)
    }

    #[track_caller]
    fn assert_fits(&self) {
        let screen = self.screen();
        let chrome = Shell::for_screen(screen, false, Shell::measuring(true).status);
        let errors: Vec<_> = screen
            .diagnostics(&self.metrics.oriented(self.orientation), &chrome)
            .issues
            .into_iter()
            .filter(|issue| issue.severity == DiagnosticSeverity::Error)
            .collect();
        assert!(
            errors.is_empty(),
            "{:?} at {:?} on {} wide: {errors:#?}",
            self.here(),
            self.metrics.text_scale,
            self.metrics.width
        );
        let cut: Vec<_> = screen
            .layout_with(&self.metrics.oriented(self.orientation), &chrome)
            .nodes
            .into_iter()
            .filter(|node| format!("{:?}", node.kind) == "FactLabel")
            .flat_map(|node| node.text_lines)
            .filter(|line| line.contains('\u{2026}'))
            .collect();
        assert!(cut.is_empty(), "names of facts are cut: {cut:?}");
        // Whatever is on the panel, its pictures have been handed over at
        // the size the screen says.
        for node in &screen.nodes {
            if let Node::Picture { handle, source, .. } = node {
                assert_eq!(self.pictures.get(&handle.0), Some(source));
            }
        }
    }

    /// Turns pages until one has a figure on it.
    fn turn_to_a_figure(&mut self) -> usize {
        for _ in 0..80 {
            let figure = self.screen().nodes.iter().find_map(|node| match node {
                Node::Picture { handle, .. } => Plates::index_of(*handle),
                _ => None,
            });
            if let Some(index) = figure {
                return index;
            }
            self.tap(kobo_read::action::FORWARD);
        }
        panic!("no figure in eighty pages");
    }
}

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
fn every_list_and_memo_page_fits_at_every_size() {
    for metrics in panels() {
        let mut world = World::online();
        world
            .shelf
            .insert(LIST_FILE.to_owned(), include_bytes!("picks.txt").to_vec());
        let mut bench = Bench::open(world, metrics);
        bench.assert_fits();
        for at in 0..picks::SHELVES.len() {
            bench.tap(&format!("{SUBJECT}{at}"));
            assert_eq!(bench.here(), Place::Subject(at));
            bench.assert_fits();
            bench.act(ActionId::BACK);
        }
        for memo in picks::SHELVES.iter().flat_map(|shelf| shelf.memos) {
            bench.ask(&memo.to_string());
            assert_eq!(bench.here(), Place::Memo(*memo));
            bench.assert_fits();
            let title = bench.runner.app().entry(*memo).title;
            assert!(bench.says(&title), "the title of RFC {memo} is cut");
            if !bench.says("Published") {
                bench.tap(LATER);
                bench.tap(LATER);
                assert!(bench.says("Published"));
                bench.assert_fits();
                bench.tap(EARLIER);
                assert!(bench.says(&title));
            }
            bench.act(ActionId::BACK);
        }
        bench.ask("protocol");
        assert_eq!(bench.here(), Place::Found);
        bench.assert_fits();
        bench.tap(LATER);
        bench.assert_fits();
        bench.act(ActionId::BACK);
        bench.tap(LIBRARY);
        bench.assert_fits();
    }
}

#[test]
fn every_page_of_a_memo_with_tables_and_diagrams_fits() {
    for metrics in [CLARA_BW_METRICS, SMALL_PANEL] {
        let mut bench = Bench::open(World::online(), metrics);
        bench.ask("RFC 2131");
        assert_eq!(bench.here(), Place::Memo(2131));
        bench.tap(READ);
        assert_eq!(bench.runner.app().open, Some(2131));
        assert!(!bench.runner.app().figures.is_empty());
        for _ in 0..40 {
            bench.assert_fits();
            bench.tap(kobo_read::action::FORWARD);
        }
    }
}

#[test]
fn a_figure_opens_on_its_side_and_goes_back_to_its_page() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask("2131");
    bench.tap(READ);
    let index = bench.turn_to_a_figure();
    let place = bench.runner.app().view.memory().cloned();
    bench.tap(&book::figure_name(index));
    assert_eq!(bench.here(), Place::Figure(index));
    assert_eq!(bench.orientation, Orientation::Landscape);
    bench.assert_fits();
    bench.tap(PUT_AWAY);
    assert_eq!(bench.orientation, Orientation::Portrait);
    assert_eq!(bench.here(), Place::Reading(2131));
    assert_eq!(bench.runner.app().view.memory().cloned(), place);
}

#[test]
fn a_reference_opens_the_other_memo_and_back_returns_to_the_page_left() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask("2131");
    bench.tap(READ);
    bench.tap(kobo_read::action::FORWARD);
    let left = bench.runner.app().view.memory().cloned();
    let link = bench.runner.app().view.reader().expect("a memo").document();
    let target = link
        .links
        .iter()
        .filter_map(|link| book::number_in(&link.target))
        .find(|number| *number != 2131)
        .expect("a reference to another memo");
    bench.tap(&book::address(target));
    assert_eq!(bench.here(), Place::Memo(target));
    bench.act(ActionId::BACK);
    assert_eq!(bench.here(), Place::Reading(2131));
    assert_eq!(bench.runner.app().view.memory().cloned(), left);
}

#[test]
fn no_link_to_a_memo_is_handed_to_the_browser() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask("2131");
    bench.tap(READ);
    for _ in 0..12 {
        let links = &bench.screen().web_links;
        assert!(links.iter().all(|(_, url)| book::number_in(url).is_none()));
        bench.tap(kobo_read::action::FORWARD);
    }
}

#[test]
fn a_memo_is_reopened_at_its_page_with_no_network() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask("2131");
    bench.tap(READ);
    for _ in 0..5 {
        bench.tap(kobo_read::action::FORWARD);
    }
    let left = bench.runner.app().view.memory().map(|memory| memory.at);
    let mut world = bench.world.clone();
    world.web.clear();
    world.asked.clear();
    let bench = Bench::open(world, CLARA_BW_METRICS);
    assert_eq!(bench.here(), Place::Reading(2131));
    assert_eq!(bench.runner.app().open, Some(2131));
    let now = bench.runner.app().view.memory().map(|memory| memory.at);
    assert_eq!(now, left);
    assert!(bench.world.asked.is_empty());
}

#[test]
fn a_memo_that_cannot_be_fetched_says_so_and_can_be_tried_again() {
    let mut bench = Bench::open(World::default(), CLARA_BW_METRICS);
    bench.ask("1149");
    bench.tap(READ);
    assert!(bench.runner.app().trouble.is_some());
    bench.assert_fits();
    bench.world.web = World::online().web;
    bench.tap(RETRY);
    assert_eq!(bench.runner.app().open, Some(1149));
}

#[test]
fn a_page_sent_in_place_of_a_memo_is_not_set_as_one() {
    let mut world = World::default();
    let page = format!("<html>{}</html>", "sign in ".repeat(100));
    world
        .web
        .insert(format!("{}.txt", book::address(1149)), page.into_bytes());
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    bench.ask("1149");
    bench.tap(READ);
    assert_eq!(bench.runner.app().open, None);
    assert!(bench.says("sent something other than"));
    assert!(bench.world.shelf.is_empty());
}

#[test]
fn a_shelf_copy_that_is_missing_or_cut_short_is_fetched_again() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask("1149");
    bench.tap(READ);
    for damaged in [None, Some(b"cut".to_vec())] {
        let mut world = bench.world.clone();
        world.asked.clear();
        world.shelf.remove("rfc-1149.txt");
        if let Some(bytes) = damaged {
            world.shelf.insert("rfc-1149.txt".to_owned(), bytes);
        }
        let again = Bench::open(world, CLARA_BW_METRICS);
        assert_eq!(again.runner.app().open, Some(1149));
        assert_eq!(again.world.asked.len(), 1);
    }
}

#[test]
fn a_full_reader_still_shows_the_memo_and_does_not_claim_to_have_kept_it() {
    let mut world = World::online();
    world.full = true;
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    bench.ask("1149");
    bench.tap(READ);
    assert_eq!(bench.runner.app().open, Some(1149));
    assert!(bench.runner.app().library.get(1149).is_none());
}

#[test]
fn keeping_a_memo_fetches_it_and_removing_it_takes_the_file_away() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask("1149");
    bench.tap(KEEP);
    let held = bench.runner.app().library.get(1149).cloned();
    assert!(held.is_some_and(|held| held.kept));
    assert!(bench.world.shelf.contains_key("rfc-1149.txt"));
    assert_eq!(bench.here(), Place::Memo(1149));
    bench.assert_fits();
    bench.tap(REMOVE);
    assert!(bench.runner.app().library.get(1149).is_none());
    assert!(!bench.world.shelf.contains_key("rfc-1149.txt"));
}

#[test]
fn a_memo_just_removed_is_still_called_by_its_title() {
    // One that is on none of the lists, so that only its own text names it.
    const NUMBER: u32 = 5_000;
    let mut world = World::online();
    let address = format!("{}.txt", book::address(NUMBER));
    world.web.insert(address, LEVELS.to_vec());
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    assert!(bench.runner.app().picks.entry(NUMBER).is_none());
    bench.ask(&NUMBER.to_string());
    bench.tap(READ);
    while bench.here() != Place::Memo(NUMBER) {
        bench.act(ActionId::BACK);
    }
    let title = bench.runner.app().entry(NUMBER).title;
    assert!(!title.is_empty() && bench.says(&title));
    bench.tap(KEEP);
    bench.tap(REMOVE);
    assert!(bench.runner.app().library.get(NUMBER).is_none());
    assert!(bench.says(&title));
}

#[test]
fn the_list_is_fetched_once_and_searched_from_the_shelf_after_that() {
    let mut world = World::online();
    let mut list = String::from("CREATED ON: 12/24/2026.\n\n");
    for number in 1..=150 {
        use std::fmt::Write as _;
        let _ = writeln!(
            list,
            "{number:04} Pigeon number {number}. A. Author. May 1999. (Format: TXT, HTML) \
             (Status: INFORMATIONAL) (DOI: 10.17487/RFC{number:04})\n"
        );
    }
    let address = format!("{SITE}/rfc-index.txt");
    world.web.insert(address.clone(), list.into_bytes());
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    bench.ask("pigeon");
    assert_eq!(bench.runner.app().found.len(), 150);
    bench.assert_fits();
    let mut world = bench.world.clone();
    world.web.clear();
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    bench.ask("author pigeon");
    assert_eq!(bench.runner.app().found.len(), 150);
    let fetched = bench.world.asked.iter().filter(|url| **url == address);
    assert_eq!(fetched.count(), 1);
}

#[test]
fn a_search_with_no_list_and_no_network_offers_to_try_again() {
    let mut bench = Bench::open(World::default(), CLARA_BW_METRICS);
    bench.ask("pigeon");
    assert_eq!(bench.here(), Place::Found);
    assert!(bench.runner.app().trouble.is_some());
    bench.assert_fits();
}

#[test]
fn records_that_make_no_sense_open_the_first_screen() {
    let mut world = World::default();
    for key in [LIBRARY_KEY, TRAIL_KEY, positions::KEY] {
        world
            .store
            .insert(key.to_owned(), b"\xff\x00nonsense\n".to_vec());
    }
    let bench = Bench::open(world, CLARA_BW_METRICS);
    assert_eq!(bench.here(), Place::Home);
    bench.assert_fits();
}

#[test]
fn a_number_is_read_the_ways_people_write_it() {
    for words in [
        "9110",
        " RFC 9110 ",
        "rfc9110",
        "RFC-9110",
        "rfc #9110",
        "09110",
    ] {
        assert_eq!(typed_number(words), Some(9110), "{words}");
    }
    for words in ["", "0", "http", "rfc", "9110 http", "12345678", "réf 9"] {
        assert_eq!(typed_number(words), None, "{words}");
    }
}

#[test]
fn larger_type_draws_the_figures_again_at_their_new_size() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask("2131");
    bench.tap(READ);
    bench.turn_to_a_figure();
    bench.tap(kobo_read::action::CONTROLS);
    bench.tap(kobo_read::action::LARGER);
    let app = bench.runner.app();
    let scale = app.view.memory().expect("a memo").scale;
    assert_ne!(scale, TextScale::Default);
    assert_eq!(app.scale, scale);
    bench.act(ActionId::BACK);
    bench.assert_fits();
}

#[test]
fn the_light_panel_begins_at_the_lamp_and_not_at_the_level_last_read_by() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask("2131");
    bench.tap(READ);
    let level = |bench: &Bench| {
        bench
            .runner
            .app()
            .view
            .reader()
            .and_then(kobo_read::Reader::light)
    };
    assert_eq!((level(&bench), bench.lamp), (Some(37), 37));
    bench.tap(kobo_read::action::LIGHT);
    bench.assert_fits();
    bench.tap(kobo_read::action::BRIGHTER);
    assert_eq!((level(&bench), bench.lamp), (Some(47), 47));
    bench.act(ActionId::BACK);
    while matches!(bench.here(), Place::Reading(_)) {
        bench.act(ActionId::BACK);
    }
    // Another evening, with the lamp turned down somewhere else since.
    let mut bench = Bench::open(bench.world.clone(), CLARA_BW_METRICS);
    bench.lamp = 12;
    bench.ask("2131");
    bench.tap(READ);
    assert_eq!((level(&bench), bench.lamp), (Some(12), 12));
}
