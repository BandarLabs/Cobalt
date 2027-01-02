//! The application end to end, against a store, a shelf and a network held
//! in memory. The papers are whole ones, dedicated to the public or under
//! CC BY; the README names them.

use super::*;
use kobo_sdk::{
    Chrome as Shell, DenyReason, DeviceRequest, DeviceResult, DiagnosticSeverity, DisplayMetrics,
    TaskError, TextScale, CLARA_BW_METRICS,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;

const SMALL_PANEL: DisplayMetrics = DisplayMetrics {
    width: 758,
    height: 1024,
    pixels_per_inch: 212,
    ..CLARA_BW_METRICS
};

const REPLY: &[u8] = include_bytes!("../fixtures/replies/search.json");
const WORM: u32 = 539_064;
const PLANT: u32 = 6_323_098;
const PAPERS: [(u32, &[u8], &[u8]); 2] = [
    (
        WORM,
        include_bytes!("../fixtures/papers/PMC539064.xml"),
        include_bytes!("../fixtures/papers/PMC539064.files.xml"),
    ),
    (
        PLANT,
        include_bytes!("../fixtures/papers/PMC6323098.xml"),
        include_bytes!("../fixtures/papers/PMC6323098.files.xml"),
    ),
];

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
    /// A network where every search finds the same papers.
    fn online() -> Self {
        let mut world = Self::default();
        for query in queries() {
            for order in [Order::Match, Order::Newest] {
                world.web.insert(query.address(order, None), REPLY.to_vec());
            }
        }
        for (number, text, list) in PAPERS {
            world.web.insert(files::list_of(number), list.to_vec());
            let folder = files::read(number, list).expect("a folder");
            world.web.insert(folder.text, text.to_vec());
            world.web.insert(search::about(number), REPLY.to_vec());
        }
        world
    }
}

fn queries() -> Vec<Query> {
    let subjects = (0..search::SUBJECTS.len()).map(Query::Subject);
    subjects.chain([Query::Words("worm".to_owned())]).collect()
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
            assert!(steps < 100_000, "the application never comes to rest");
            match command {
                Command::SetScreen(screen) => self.screen = Some(screen),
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

    /// Opens a paper by its number and starts to read it.
    fn read(&mut self, number: u32) {
        self.ask(&name_of(number));
        assert_eq!(self.here(), Place::Paper(number));
        self.tap(READ);
    }

    fn app(&self) -> &App {
        self.runner.app()
    }

    fn here(&self) -> Place {
        self.app().trail.here()
    }

    fn says(&self, words: &str) -> bool {
        format!("{:?}", self.screen.as_ref().expect("a screen")).contains(words)
    }

    /// Everything about a paper fits, whether it takes one page or two, and
    /// its licence is always there to be read.
    #[track_caller]
    fn assert_about_fits(&mut self) {
        self.assert_fits();
        if !self.says("Licence") {
            self.tap(LATER);
            self.tap(LATER);
            assert!(self.says("Licence"));
            self.assert_fits();
            self.tap(EARLIER);
            assert!(!self.says("Licence"));
        }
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
        let cut: Vec<_> = screen
            .layout_with(&self.metrics, &chrome)
            .nodes
            .into_iter()
            .filter(|node| format!("{:?}", node.kind) == "FactLabel")
            .flat_map(|node| node.text_lines)
            .filter(|line| line.contains('\u{2026}'))
            .collect();
        assert!(cut.is_empty(), "names of facts are cut: {cut:?}");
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

/// A paper with so many of everything that nothing fits without being cut.
fn long_reply(count: usize, cursor: &str) -> Vec<u8> {
    let mut out = format!(
        "{{\"hitCount\":5000,\"nextCursorMark\":\"{cursor}\",\"resultList\":{{\"result\":["
    );
    for at in 0..count {
        let number = cursor.len() * 1_000 + at + 1;
        let _ = write!(
            out,
            "{}{{\"pmcid\":\"PMC{number}\",\"title\":\"{}\",\"authorString\":\"{}\",\
             \"journalInfo\":{{\"journal\":{{\"title\":\"{}\"}}}},\"license\":\"cc by\",\
             \"firstPublicationDate\":\"2026-09-30\",\"abstractText\":\"{}\",\
             \"pubTypeList\":{{\"pubType\":[\"Retracted Publication\"]}}}}",
            if at == 0 { "" } else { "," },
            "Randomised comparison of hydroxychloroquine ".repeat(9),
            "Featherstonehaugh-Cholmondeley AB, ".repeat(30),
            "Proceedings of the Society of Long Journal Names ".repeat(3),
            "Methylenetetrahydrofolate was measured in every participant. ".repeat(80),
        );
    }
    out.push_str("]}}");
    out.into_bytes()
}

#[test]
fn every_list_and_paper_fits_at_every_size() {
    for metrics in panels() {
        let mut bench = Bench::open(World::online(), metrics);
        bench.assert_fits();
        for at in 0..search::SUBJECTS.len() {
            bench.act(ActionId::BACK);
            bench.tap(&format!("{SUBJECT}{at}"));
            assert_eq!(bench.here(), Place::Found);
            bench.assert_fits();
        }
        let numbers: Vec<u32> = bench
            .app()
            .found
            .iter()
            .flatten()
            .map(|paper| paper.number)
            .collect();
        for number in numbers {
            bench.tap(&format!("{OPEN}{number}"));
            assert_eq!(bench.here(), Place::Paper(number));
            bench.assert_about_fits();
            bench.act(ActionId::BACK);
        }
        bench.tap(LIBRARY);
        bench.assert_fits();
        bench.ask("worm");
        bench.assert_fits();
    }
}

#[test]
fn a_paper_with_too_much_of_everything_still_fits() {
    let address = Query::Words("worm".to_owned()).address(Order::Match, None);
    for metrics in panels() {
        let mut world = World::default();
        world.web.insert(address.clone(), long_reply(25, "ab"));
        let mut bench = Bench::open(world, metrics);
        bench.ask("worm");
        bench.assert_fits();
        let first = bench.app().found.iter().flatten().next().map(|p| p.number);
        let first = first.expect("a paper");
        bench.tap(&format!("{OPEN}{first}"));
        assert!(bench.says("Retracted"));
        bench.assert_about_fits();
    }
}

#[test]
fn every_page_of_a_paper_with_a_table_and_figures_fits() {
    for metrics in [CLARA_BW_METRICS, SMALL_PANEL] {
        let mut bench = Bench::open(World::online(), metrics);
        bench.read(PLANT);
        assert_eq!(bench.app().open, Some(PLANT));
        for _ in 0..40 {
            bench.assert_fits();
            bench.tap(kobo_read::action::FORWARD);
        }
    }
}

#[test]
fn turning_past_the_last_result_fetches_the_next_ones_once() {
    let query = Query::Words("worm".to_owned());
    let mut world = World::default();
    world
        .web
        .insert(query.address(Order::Match, None), long_reply(25, "a"));
    world
        .web
        .insert(query.address(Order::Match, Some("a")), long_reply(3, "bb"));
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    bench.ask("worm");
    for _ in 0..40 {
        bench.tap(LATER);
        bench.assert_fits();
    }
    assert_eq!(bench.app().found.iter().flatten().count(), 28);
    assert_eq!(bench.world.asked.len(), 2);
    bench.tap(EARLIER);
    bench.assert_fits();
}

#[test]
fn a_page_of_results_that_does_not_come_leaves_the_last_one_on_the_panel() {
    let query = Query::Words("worm".to_owned());
    let mut world = World::default();
    world
        .web
        .insert(query.address(Order::Match, None), long_reply(25, "a"));
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    bench.ask("worm");
    while bench.app().trouble.is_none() {
        bench.tap(LATER);
    }
    assert_eq!(bench.app().found.iter().flatten().count(), 25);
    bench.assert_fits();
    let next = query.address(Order::Match, Some("a"));
    bench.world.web.insert(next, long_reply(3, "bb"));
    bench.tap(RETRY);
    assert_eq!(bench.app().found.iter().flatten().count(), 28);
}

#[test]
fn a_paper_is_set_with_its_licence_and_its_figure_and_opens_again_with_no_network() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.read(WORM);
    assert_eq!(bench.app().open, Some(WORM));
    let (_, text) = bench.app().page.as_ref().expect("a page");
    assert!(text.html.contains("CC BY 4.0"));
    assert!(text.html.contains("<img src=\"pbio.0030030.g001.jpg\""));
    assert!(bench
        .world
        .asked
        .iter()
        .any(|url| url.ends_with("/PMC539064.1/pbio.0030030.g001.jpg")));
    bench.tap(kobo_read::action::FORWARD);
    let left = bench.app().view.memory().map(|memory| memory.at);
    let mut world = bench.world.clone();
    world.web.clear();
    let bench = Bench::open(world, CLARA_BW_METRICS);
    assert_eq!(bench.here(), Place::Reading(WORM));
    assert_eq!(bench.app().open, Some(WORM));
    assert_eq!(bench.app().view.memory().map(|memory| memory.at), left);
}

#[test]
fn a_paper_whose_licence_forbids_changes_is_shown_and_not_opened() {
    for (told, stated) in [("cc by-nc-nd", "by/4.0"), ("cc by", "by-nc/4.0")] {
        let mut world = World::online();
        let reply = String::from_utf8(REPLY.to_vec()).expect("text");
        let reply = reply.replacen(
            "\"license\": \"cc by\"",
            &format!("\"license\": \"{told}\""),
            1,
        );
        assert!(reply.contains(told));
        world.web.insert(search::about(WORM), reply.into_bytes());
        for (url, bytes) in &mut world.web {
            if url.ends_with("PMC539064.1.xml") {
                let text = String::from_utf8(bytes.clone()).expect("text");
                *bytes = text
                    .replace("licenses/by/4.0", &format!("licenses/{stated}"))
                    .into_bytes();
            }
        }
        let mut bench = Bench::open(world, CLARA_BW_METRICS);
        bench.ask(&name_of(WORM));
        bench.assert_fits();
        bench.tap(READ);
        assert_eq!(bench.app().open, None, "{told} {stated}");
        assert!(bench.says("does not allow it"), "{told} {stated}");
        assert!(bench.world.shelf.is_empty());
    }
}

#[test]
fn a_paper_cited_opens_here_and_back_returns_to_the_page_left() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    let page = "<h1>One</h1><p>See <a href=\"https://europepmc.org/article/PMC/PMC6323098\">\
                PMC6323098</a> and <a href=\"https://example.org/\">this</a>.</p>";
    bench.ask(&name_of(WORM));
    bench.runner.app_mut().page = Some((
        WORM,
        Text {
            origin: "https://example.org/".to_owned(),
            html: page.to_owned(),
        },
    ));
    bench.tap(READ);
    // The runtime takes the web links off a screen before it is drawn and
    // answers them itself, so what a tap does is what can be seen of them.
    bench.tap("https://example.org/");
    assert_eq!(bench.launched, ["https://example.org/"]);
    assert_eq!(bench.here(), Place::Reading(WORM));
    bench.tap(&reference::address(PLANT));
    assert_eq!(bench.launched.len(), 1);
    assert_eq!(bench.here(), Place::Paper(PLANT));
    assert!(bench.says("PhytoKeys"));
    bench.act(ActionId::BACK);
    assert_eq!(bench.here(), Place::Reading(WORM));
    assert_eq!(bench.app().open, Some(WORM));
}

#[test]
fn keeping_a_paper_puts_its_pictures_with_it_and_removing_it_leaves_nothing() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask(&name_of(WORM));
    bench.tap(KEEP);
    assert_eq!(bench.here(), Place::Paper(WORM));
    assert!(bench.app().keeper.is_kept("PMC539064"));
    assert!(bench.app().library.get(WORM).is_some_and(|held| held.kept));
    assert!(bench.app().landing.is_empty());
    // The copy without pictures gave way to the one with them.
    assert_eq!(bench.world.shelf.len(), 1);
    bench.assert_fits();
    let mut world = bench.world.clone();
    world.web.clear();
    let mut again = Bench::open(world, CLARA_BW_METRICS);
    again.tap(CONTINUE);
    assert_eq!(again.app().open, Some(WORM));
    // Removed with no network, its own page still says what it is.
    again.act(ActionId::BACK);
    again.tap(LIBRARY);
    again.tap(&format!("{OPEN}{WORM}"));
    again.tap(REMOVE);
    assert!(again.app().library.is_empty());
    assert!(again.says("Licence"));
    bench.tap(REMOVE);
    assert!(bench.app().library.is_empty());
    assert!(bench.world.shelf.is_empty());
}

#[test]
fn a_kept_file_that_is_damaged_is_fetched_again() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask(&name_of(WORM));
    bench.tap(KEEP);
    let mut world = bench.world.clone();
    for bytes in world.shelf.values_mut() {
        bytes.truncate(100);
    }
    let mut again = Bench::open(world, CLARA_BW_METRICS);
    again.tap(READ);
    assert_eq!(again.app().open, Some(WORM));
}

#[test]
fn the_older_way_to_a_text_is_used_when_the_store_has_none() {
    let mut world = World::online();
    let empty = b"<ListBucketResult></ListBucketResult>".to_vec();
    world.web.insert(files::list_of(WORM), empty);
    let text = PAPERS[0].1.to_vec();
    world.web.insert(files::without_pictures(WORM).text, text);
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    bench.read(WORM);
    assert_eq!(bench.app().open, Some(WORM));
    let (_, text) = bench.app().page.as_ref().expect("a page");
    assert!(!text.html.contains("<img"));
    assert!(text.html.contains("no copy of this picture"));
}

#[test]
fn what_goes_wrong_is_said_and_can_be_tried_again() {
    let mut bench = Bench::open(World::default(), CLARA_BW_METRICS);
    bench.ask("worm");
    assert!(bench.app().trouble.is_some());
    bench.assert_fits();
    // The service is down and says so with a page of its own.
    let address = Query::Words("worm".to_owned()).address(Order::Match, None);
    let sorry = b"<html>Unavailable</html>".to_vec();
    bench.world.web.insert(address, sorry);
    bench.tap(RETRY);
    assert!(bench.says("did not send a list"));
    bench.assert_fits();
    bench.world.web = World::online().web;
    bench.tap(RETRY);
    assert!(bench.app().found.is_some());
    bench.tap(&format!("{OPEN}{WORM}"));
    bench.world.web.clear();
    bench.tap(READ);
    assert!(bench.app().trouble.is_some());
    bench.assert_fits();
    bench.world.web = World::online().web;
    bench.tap(RETRY);
    assert_eq!(bench.app().open, Some(WORM));
}

#[test]
fn something_that_is_not_a_paper_is_not_set_as_one() {
    let mut world = World::online();
    for (url, bytes) in &mut world.web {
        if url.ends_with("PMC539064.1.xml") {
            *bytes = b"<html><p>Sign in</p></html>".to_vec();
        }
    }
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    bench.read(WORM);
    assert_eq!(bench.app().open, None);
    assert!(bench.says("is not a paper"));
    assert!(bench.world.shelf.is_empty());
}

#[test]
fn a_full_reader_shows_the_paper_and_does_not_claim_to_have_it() {
    let mut world = World::online();
    world.full = true;
    let mut bench = Bench::open(world, CLARA_BW_METRICS);
    bench.read(WORM);
    assert_eq!(bench.app().open, Some(WORM));
    assert!(bench.app().library.get(WORM).is_none());
}

#[test]
fn a_search_can_be_forgotten() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.ask("worm");
    let stored = |bench: &Bench| {
        let bytes = bench.world.store.get(SEARCHES_KEY).cloned();
        String::from_utf8(bytes.unwrap_or_default()).expect("text")
    };
    assert!(stored(&bench).contains("worm"));
    bench.tap(FORGET);
    assert!(!stored(&bench).contains("worm"));
    assert_eq!(bench.here(), Place::Home);
}

#[test]
fn records_that_make_no_sense_open_the_first_screen() {
    let mut world = World::default();
    for key in [
        LIBRARY_KEY,
        TRAIL_KEY,
        SEARCHES_KEY,
        INDEX_KEY,
        positions::KEY,
    ] {
        world
            .store
            .insert(key.to_owned(), b"\xff\x00nonsense\n".to_vec());
    }
    let bench = Bench::open(world, CLARA_BW_METRICS);
    assert_eq!(bench.here(), Place::Home);
    assert!(bench.app().started);
    bench.assert_fits();
}

#[test]
fn the_light_panel_begins_at_the_lamp_and_not_at_the_level_last_read_by() {
    let mut bench = Bench::open(World::online(), CLARA_BW_METRICS);
    bench.read(WORM);
    let level = |bench: &Bench| bench.app().view.reader().and_then(kobo_read::Reader::light);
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
    bench.read(WORM);
    assert_eq!((level(&bench), bench.lamp), (Some(12), 12));
}
