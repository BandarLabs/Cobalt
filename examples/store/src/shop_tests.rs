//! The drawn Store, on every shape of reader, with the apps the catalog has.

use super::shop::{Busy, NEWEST};
use super::*;
use kobo_sdk::{AppRunner, Chrome, Command, DisplayMetrics, Surface};
use kobo_ui::{PictureCache, Status};
use std::collections::BTreeSet;

/// What comes with Cobalt.
const SHIPPED: [&str; 11] = [
    "audiobook",
    "todo",
    "brief",
    "chat",
    "gutenbird",
    "gallery",
    "tictactoe",
    "magnet",
    "hn",
    "rss",
    "sidekick",
];

/// Every app there is, as the catalog describes it, and the parts of Cobalt
/// a reader lists beside them.
fn catalog(installed: &dyn Fn(&str) -> bool) -> Vec<AppInfo> {
    let apps = kobo_catalog::bundled().expect("a catalog");
    let parts = ["books", "settings", "terminal"].map(|id| AppInfo {
        id: id.to_owned(),
        title: id.to_owned(),
        label: id.to_owned(),
        summary: "A part of Cobalt.".to_owned(),
        version: "1.0.0".to_owned(),
        minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
        glyph: Glyph::Book,
        capabilities: Vec::new(),
        installed_version: Some("1.0.0".to_owned()),
    });
    apps.into_iter()
        .map(|app| AppInfo {
            installed_version: installed(&app.id).then(|| app.version.clone()),
            glyph: Glyph::ALL
                .into_iter()
                .find(|glyph| {
                    let wanted = app.glyph.replace('-', "");
                    format!("{glyph:?}").eq_ignore_ascii_case(&wanted)
                })
                .unwrap_or_default(),
            id: app.id,
            title: app.title,
            label: app.label,
            summary: app.summary,
            version: app.version,
            minimum_cobalt_version: env!("CARGO_PKG_VERSION").to_owned(),
            capabilities: app.capabilities,
        })
        .chain(parts)
        .collect()
}

#[test]
fn every_catalog_app_has_a_distinct_mark_at_row_size() {
    kobo_text::install(panels()[0]).unwrap();
    let mut seen = std::collections::BTreeMap::new();
    let room = kobo_sdk::Room {
        width: 48,
        height: 48,
        across: 48,
    };
    for app in catalog(&ships)
        .into_iter()
        .take(kobo_catalog::bundled().unwrap().len())
    {
        let mut icon = kobo_sdk::Drawing::new(room, false).unwrap();
        icon.app_mark((0, 0), &app.id, app.glyph, 48, [0; 3]);
        let grey = icon.finish().unwrap().into_planes().0;
        assert!(grey.iter().any(|&shade| shade < 100), "{}", app.id);
        if let Some(previous) = seen.insert(grey, app.id.clone()) {
            panic!("{} and {previous} have the same app icon", app.id);
        }
    }
}

fn panels() -> Vec<DisplayMetrics> {
    [
        (1072, 1448, 300),
        (758, 1024, 212),
        (1264, 1680, 300),
        (1440, 1920, 300),
        (1404, 1872, 227),
    ]
    .into_iter()
    .map(|(width, height, dots)| {
        let scale = kobo_sdk::CLARA_BW_METRICS.text_scale;
        DisplayMetrics::for_panel(width, height, dots, scale)
    })
    .collect()
}

struct Reader {
    runner: AppRunner<Store>,
    metrics: DisplayMetrics,
    pictures: PictureCache,
    screen: Option<Screen>,
    commands: Vec<Command>,
    colour: bool,
    /// The clock that asks how far a download is.
    clock: Option<TaskId>,
}

impl Reader {
    fn on(metrics: DisplayMetrics, entries: &[AppInfo]) -> Self {
        Self::showing(metrics, entries, false)
    }

    fn showing(metrics: DisplayMetrics, entries: &[AppInfo], colour: bool) -> Self {
        let mut store = Store::default();
        store.shop.drawn_in_tests = true;
        let mut reader = Self {
            runner: AppRunner::with_metrics(store, metrics).showing_colour(colour),
            metrics,
            pictures: PictureCache::default(),
            screen: None,
            commands: Vec::new(),
            colour,
            clock: None,
        };
        let commands = reader.runner.start();
        reader.take(commands);
        // The kept catalog, what is installed, and the catalog read afresh.
        while reader.runner.outstanding_requests() > 0 {
            let entries = entries.to_vec();
            reader.answer(DeviceResult::Apps { entries });
        }
        reader
    }

    fn with(installed: &dyn Fn(&str) -> bool) -> Self {
        Self::on(panels()[0], &catalog(installed))
    }

    fn take(&mut self, commands: Vec<Command>) {
        for command in &commands {
            match command {
                Command::PutPicture {
                    handle,
                    width,
                    height,
                    format,
                    pixels,
                } => {
                    let pixels = pixels.clone();
                    self.pictures
                        .put_report_with(*handle, *width, *height, *format, pixels);
                }
                Command::Spawn { task, .. } => self.clock = Some(*task),
                Command::Cancel(_) => self.clock = None,
                Command::SetScreen(screen) => self.screen = Some(screen.clone()),
                _ => {}
            }
        }
        self.commands = commands;
    }

    fn answer(&mut self, result: DeviceResult) {
        let commands = self.runner.device_result(result);
        self.take(commands);
    }

    fn press(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.take(commands);
    }

    fn tap(&mut self, name: &str) {
        let action = action_id(name);
        assert!(self.offers(name), "{name} is not on the page");
        self.press(action);
    }

    fn store(&self) -> &Store {
        self.runner.app()
    }

    fn screen(&self) -> &Screen {
        self.screen.as_ref().expect("a screen was sent")
    }

    /// What a finger in the middle of each place on the page gets.
    fn reached(&self) -> BTreeSet<ActionId> {
        let screen = self.screen();
        let layout = screen.layout_with(&self.metrics, &Chrome::measuring(true));
        let mut at: Vec<(i32, i32)> = layout
            .nodes
            .iter()
            .map(|node| node.rect)
            .map(|rect| (rect.x + rect.width / 2, rect.y + rect.height / 2))
            .collect();
        for (link, place) in self.places() {
            let _ = link;
            at.push(place);
        }
        at.into_iter()
            .filter_map(|(x, y)| layout.hit_test(x, y))
            .collect()
    }

    /// Every place on the drawn page with the middle of it.
    fn places(&self) -> Vec<(ActionId, (i32, i32))> {
        let screen = self.screen();
        let Some(kobo_ui::Node::Picture { source, links, .. }) = screen.nodes.first() else {
            return Vec::new();
        };
        let whole = |side: u32| i32::try_from(side).expect("a side");
        let layout = screen.layout_with(&self.metrics, &Chrome::measuring(true));
        let at = layout
            .nodes
            .iter()
            .map(|node| node.rect)
            .find(|rect| (rect.width, rect.height) == (whole(source.0), whole(source.1)))
            .expect("the page at its own size");
        links
            .iter()
            .filter(|link| {
                ![ActionId::PICTURE_TURNS, ActionId::PICTURE_KEEPS].contains(&link.action)
            })
            .map(|link| {
                let x = at.x + whole(link.x + link.width / 2);
                let y = at.y + whole(link.y + link.height / 2);
                (link.action, (x, y))
            })
            .collect()
    }

    fn offers(&self, name: &str) -> bool {
        self.reached().contains(&action_id(name))
    }

    /// Whether the page has a button for this. The margins of a page turn it
    /// too, on every page, so [`Self::offers`] cannot say where a list ends.
    fn shows(&self, name: &str) -> bool {
        let action = action_id(name);
        self.places().iter().any(|(link, _)| *link == action)
    }

    fn installs(&self) -> Vec<String> {
        self.commands
            .iter()
            .filter_map(|command| match command {
                Command::Device(DeviceRequest::InstallApp { id }) => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    fn stops(&self) -> bool {
        self.commands
            .iter()
            .any(|command| matches!(command, Command::Device(DeviceRequest::StopAppInstall)))
    }

    fn busy(&self) -> Option<&Busy> {
        self.store().shop.busy.as_ref()
    }

    /// Says the clock that asks how far a download is has ticked, and
    /// answers with `done` of `total`.
    fn arrived(&mut self, done: u32, total: u32) {
        let task = self.clock.take().expect("a clock is running");
        let outcome = TaskOutcome::Completed(Vec::new());
        let commands = self.runner.task_outcome(task, outcome);
        self.take(commands);
        let asks = Command::Device(DeviceRequest::ReadAppInstall);
        assert!(self.commands.contains(&asks), "it asks how far it is");
        self.answer(DeviceResult::AppInstall { done, total });
    }

    /// Writes the panel to `STORE_OUT`, for a person to look at.
    fn paint(&self, name: &str) {
        let Ok(out) = std::env::var("STORE_OUT") else {
            return;
        };
        let screen = self.screen().clone();
        let status = Status::standard(
            "09:06",
            Some(kobo_ui::Percent::new(72)),
            false,
            kobo_ui::Signal::Strong,
            false,
        );
        let chrome = Chrome::for_screen(&screen, screen.is_a_place(), Some(status))
            .with_appearance(if self.colour {
                kobo_ui::Appearance::Colour
            } else {
                kobo_ui::Appearance::Grey
            })
            .with_scheme(if std::env::var("DARK").is_ok() {
                kobo_ui::Scheme::Dark
            } else {
                kobo_ui::Scheme::Light
            });
        let screen = kobo_ui::ensure_way_back(screen, &chrome, "store");
        let width = u32::try_from(self.metrics.width).expect("a width");
        let height = u32::try_from(self.metrics.height).expect("a height");
        let mut surface = Surface::new(width as usize, height as usize);
        kobo_ui::render_all(
            &screen,
            &self.metrics,
            &chrome,
            &self.pictures,
            &mut surface,
            None,
        );
        let png = if surface.has_colour() {
            let rgb: Vec<u8> = surface
                .pixels
                .iter()
                .enumerate()
                .flat_map(|(at, &grey)| surface.rgb_at(at).unwrap_or([grey; 3]))
                .collect();
            kobo_image::encode_png_rgb(width, height, &rgb)
        } else {
            kobo_image::encode_png_grey(width, height, &surface.pixels)
        }
        .expect("a picture");
        std::fs::create_dir_all(&out).expect("a folder");
        std::fs::write(format!("{out}/{name}.png"), png).expect("written");
    }
}

/// The rest of the pages of the list that is up, by the button that says so.
fn turn(reader: &mut Reader, name: &str, each: &mut dyn FnMut(&Reader, &str)) {
    let mut page = 1;
    while reader.shows(NEXT) {
        reader.tap(NEXT);
        page += 1;
        each(reader, &format!("{name}-{page}"));
    }
    assert!(page > 1 && reader.shows(PREVIOUS), "{name} is on one page");
}

/// Every page there is, one after another, with a name for each.
fn walk(metrics: DisplayMetrics, colour: bool, each: &mut dyn FnMut(&Reader, &str)) {
    let ships = |id: &str| SHIPPED.contains(&id);
    let mut reader = Reader::showing(metrics, &catalog(&ships), colour);
    each(&reader, "front");
    turn(&mut reader, "all", each);
    reader.tap(Filter::Every.action());
    each(&reader, "named");
    turn(&mut reader, "named", each);
    reader.tap(Filter::Installed.action());
    each(&reader, "here");
    reader.tap(Filter::Updates.action());
    each(&reader, "no-updates");
    reader.tap(REFRESH);
    each(&reader, "looking");
    reader.answer(DeviceResult::Failed(DeviceError::Backend));
    each(&reader, "not-looked");
    reader.tap(Filter::All.action());
    reader.tap("store-categories");
    each(&reader, "categories");
    reader.tap(Filter::All.action());
    reader.tap(NEXT);
    reader.tap(&shop::group_action(NEWEST));
    each(&reader, "new");
    reader.press(ActionId::BACK);
    for group in kobo_bundles::groups::GROUPS {
        let commands = reader.runner.app_mut();
        commands.lead = (group != kobo_bundles::groups::TOOLS).then_some(group);
        reader.press(action_id(&shop::group_action(group)));
        each(&reader, &format!("group-{group}"));
        if group == "puzzles" {
            reader.tap("store-choose");
            each(&reader, "choosing");
            while reader.shows(NEXT) {
                reader.tap(NEXT);
            }
            reader.tap("store-get-chosen");
            each(&reader, "group-getting");
            reader.arrived(600_000, 1_000_000);
            each(&reader, "group-halfway");
            reader.press(ActionId::BACK);
            each(&reader, "front-getting");
            reader.runner.app_mut().shop.waiting.clear();
            reader.runner.app_mut().shop.busy = None;
            continue;
        }
        reader.press(ActionId::BACK);
    }
    let ids: Vec<String> = reader
        .store()
        .entries
        .iter()
        .map(|entry| entry.id.clone())
        .collect();
    for id in ids {
        reader.press(action_id(&app_action(&id)));
        each(&reader, &format!("app-{id}"));
        if id == "crossword" {
            reader.tap(&install_action(&id));
            reader.arrived(300_000, 1_000_000);
            each(&reader, "app-getting");
            reader.runner.app_mut().shop.busy = None;
            reader.runner.app_mut().notice =
                Some(Notice::retry(app_failure(DeviceError::Backend), id.clone()));
            let context = &mut reader.runner.context();
            reader.runner.app_mut().show(context);
        }
        reader.press(ActionId::BACK);
    }
    for (typed, name) in [
        ("chess", "found"),
        ("zebra", "found-none"),
        ("e", "found-many"),
    ] {
        reader.runner.app_mut().shop.typed = typed.to_owned();
        reader.runner.app_mut().view = View::Search;
        reader.press(action_id(PREVIOUS));
        each(&reader, name);
    }
    // Two updates, every app, and all but two.
    let mut old = catalog(&|_| true);
    for entry in &mut old {
        if ["sudoku", "crossword", "rss"].contains(&entry.id.as_str()) {
            entry.installed_version = Some("0.0.9".to_owned());
        }
    }
    let mut reader = Reader::showing(metrics, &old, colour);
    each(&reader, "front-all-here");
    reader.tap(Filter::Updates.action());
    each(&reader, "updates");
    reader.tap(UPDATE_ALL);
    reader.arrived(500_000, 1_000_000);
    each(&reader, "updating");
    let two = catalog(&|id| !["mirror", "stash"].contains(&id));
    let reader = Reader::showing(metrics, &two, colour);
    each(&reader, "front-two-left");
}

#[test]
#[ignore = "draws the pages for a person to look at"]
fn paints_every_page() {
    let colour = std::env::var("COLOUR").is_ok();
    let nth: usize = std::env::var("PANEL").map_or(0, |nth| nth.parse().expect("a number"));
    walk(panels()[nth], colour, &mut |reader, name| {
        reader.paint(name);
    });
}

fn ships(id: &str) -> bool {
    SHIPPED.contains(&id)
}

/// Every action a page draws a place for is what a finger there gets, and
/// every place is large enough for one.
fn each_place_answers(nth: usize) {
    let mut pages = 0;
    walk(panels()[nth], false, &mut |reader, name| {
        pages += 1;
        let chrome = Chrome::for_screen(reader.screen(), reader.screen().is_a_place(), None);
        assert!(!chrome.back, "{name} is given a bar over its own");
        let places = reader.places();
        assert!(places.len() >= 3, "{name} has nothing to tap");
        let reached = reader.reached();
        for (action, at) in places {
            // The clear mark stands on the field, which is reached beside it.
            assert!(
                action.is_reserved()
                    || action == action_id("store-search")
                    || reached.contains(&action),
                "{name}: the place at {at:?} is under another"
            );
        }
    });
    assert!(pages > 70, "only {pages} pages were walked");
}

#[test]
fn every_place_answers_on_a_clara() {
    each_place_answers(0);
}

#[test]
fn every_place_answers_on_a_nia() {
    each_place_answers(1);
}

#[test]
fn every_place_answers_on_a_libra() {
    each_place_answers(2);
}

#[test]
fn every_place_answers_on_a_sage() {
    each_place_answers(3);
}

#[test]
fn every_place_answers_on_an_elipsa() {
    each_place_answers(4);
}

#[test]
fn new_is_the_three_newest_that_are_not_here_and_fills_up_as_they_are_got() {
    let mut reader = Reader::with(&ships);
    reader.tap(NEXT);
    for id in ["mirror", "stash", "browser"] {
        assert!(reader.offers(&app_action(id)), "{id} is new");
    }
    reader.runner.app_mut().lead = Some("puzzles");
    reader.tap(Filter::All.action());
    reader.tap(NEXT);
    assert!(!reader.offers(&app_action("linkwarden")));
    // Stash asks for nothing, and one tap gets it.
    reader.tap(&install_action("stash"));
    assert_eq!(reader.installs(), ["stash"]);
    assert_eq!(reader.busy().map(|busy| busy.id.as_str()), Some("stash"));
    reader.answer(DeviceResult::Done);
    assert!(!reader.offers(&app_action("stash")), "it is here now");
    assert!(
        reader.offers(&app_action("linkwarden")),
        "the next one is in"
    );
}

#[test]
fn each_project_opens_the_right_app_before_installing_anything() {
    for id in ["frame", "homepanel", "deck", "paperterm"] {
        let mut reader = Reader::with(&ships);
        reader.tap(&app_action(id));
        assert_eq!(reader.store().view, View::Detail(id.to_owned()));
        assert!(reader.installs().is_empty());
        reader.tap("store-leave");
        assert!(reader.offers(&app_action("frame")));
    }
}

#[test]
fn an_app_that_asks_for_something_is_read_about_before_it_is_got() {
    let mut reader = Reader::with(&ships);
    reader.tap(NEXT);
    assert!(!reader.offers(&install_action("browser")));
    let get = reader
        .places()
        .iter()
        .filter(|(action, _)| *action == action_id(&app_action("browser")))
        .count();
    assert_eq!(get, 2, "its picture and its Get both open its page");
    reader.tap(&app_action("browser"));
    assert_eq!(reader.store().view, View::Detail("browser".to_owned()));
    reader.tap(&install_action("browser"));
    assert_eq!(reader.installs(), ["browser"]);
}

#[test]
fn somebody_with_every_app_sees_what_changed_last() {
    let mut reader = Reader::with(&|_| true);
    reader.tap(NEXT);
    assert!(reader.offers(&open_action("mirror")), "the newest, to open");
    assert!(
        !reader.offers(&open_action("books")),
        "Books is not an app to try"
    );
    assert!(!reader.offers(&shop::group_action(NEWEST)));
    let mut kept = "sudoku rss\n".to_owned();
    for app in kobo_catalog::bundled().expect("a catalog") {
        let version = if app.id == "verses" {
            "0.0.1"
        } else {
            &app.version
        };
        kept.push_str(&format!("{} {version}\n", app.id));
    }
    let commands = reader.runner.store_result(kobo_sdk::StoreResult::Loaded {
        key: shop::SEEN.to_owned(),
        value: Some(kept.into_bytes()),
    });
    reader.take(commands);
    assert_eq!(reader.store().shop.lately, ["verses", "sudoku", "rss"]);
    for id in ["verses", "sudoku", "rss"] {
        assert!(reader.offers(&open_action(id)), "{id} changed lately");
    }
    let saved = reader.commands.iter().any(|command| {
        matches!(command, Command::Store(kobo_sdk::StoreRequest::Save { key, .. }) if key == shop::SEEN)
    });
    assert!(saved, "what changed is kept for the next time");
}

#[test]
fn a_whole_group_is_got_in_turn_and_one_can_be_left_out() {
    let mut reader = Reader::with(&ships);
    reader.runner.app_mut().lead = Some("puzzles");
    reader.tap(NEXT);
    reader.tap("store-choose-puzzles");
    reader.tap("tick-inkling");
    reader.tap("store-get-chosen");
    assert_eq!(reader.installs(), ["sudoku"]);
    let waiting = &reader.store().shop.waiting;
    assert_eq!(waiting, &["crossword", "nonograms", "logicpack"]);
    reader.tap("stop-nonograms");
    assert!(!reader.stops(), "one that waits has nothing to stop");
    let mut got = vec!["sudoku".to_owned()];
    while reader.busy().is_some() {
        reader.answer(DeviceResult::Done);
        got.extend(reader.installs());
    }
    assert_eq!(got, ["sudoku", "crossword", "logicpack"]);
    assert_eq!(reader.store().view, View::Bundle("puzzles"));
    assert!(reader.offers(&install_action("inkling")), "still to be got");
}

#[test]
fn an_app_that_needs_setting_up_is_not_ticked_for_you() {
    let mut reader = Reader::with(&ships);
    reader.press(action_id(&shop::group_action("news")));
    reader.tap("store-choose");
    let leaving = reader.store().shop.leaving.as_ref().expect("choosing");
    assert!(leaving.contains("linkwarden") && leaving.contains("readeck"));
    assert!(!leaving.contains("browser") && !leaving.contains("stash"));
    reader.tap("store-leave");
    assert!(reader.store().shop.leaving.is_none(), "back in the group");
    assert_eq!(reader.store().view, View::Bundle("news"));
}

#[test]
fn a_download_says_how_far_it_is_and_stopping_it_says_nothing_more() {
    let mut reader = Reader::with(&ships);
    reader.tap(NEXT);
    reader.tap(&app_action("stash"));
    reader.tap(&install_action("stash"));
    let redrawn = |reader: &Reader| {
        let drew = |command: &Command| matches!(command, Command::PutPicture { .. });
        reader.commands.iter().any(drew)
    };
    reader.arrived(0, 1_000_000);
    assert!(!redrawn(&reader), "nothing has moved");
    reader.arrived(400_000, 1_000_000);
    assert!(redrawn(&reader), "the bar has");
    reader.arrived(410_000, 1_000_000);
    assert!(!redrawn(&reader), "not far enough to see");
    reader.tap("stop-stash");
    assert!(reader.stops());
    reader.answer(DeviceResult::Failed(DeviceError::Backend));
    assert!(reader.store().notice.is_none(), "it is what was asked for");
    assert!(
        reader.offers(&install_action("stash")),
        "and can be got again"
    );
}

#[test]
fn an_install_that_fails_says_why_and_what_waited_is_let_go() {
    let mut reader = Reader::with(&ships);
    reader.tap(NEXT);
    reader.tap(&app_action("stash"));
    reader.tap(&install_action("stash"));
    reader.runner.app_mut().shop.waiting = vec!["sudoku".to_owned()];
    reader.answer(DeviceResult::Failed(DeviceError::Backend));
    let notice = reader.store().notice.as_ref().expect("it says why");
    assert_eq!(notice.retry.as_deref(), Some("stash"));
    assert!(reader.store().shop.waiting.is_empty());
    reader.tap(&install_action("stash"));
    assert_eq!(reader.installs(), ["stash"]);
    assert!(reader.store().notice.is_none());
}

#[test]
fn categories_go_straight_to_each_group_and_back_to_the_index() {
    for installed in [false, true] {
        let mut reader = Reader::with(&|_| installed);
        reader.tap("store-categories");
        for group in kobo_bundles::groups::GROUPS {
            assert!(!reader.offers("app-frame"));
            reader.tap(&shop::group_action(group));
            assert_eq!(reader.store().view, View::Bundle(group));
            reader.tap("store-leave");
            assert_eq!(reader.store().filter, Filter::Categories);
        }
    }
}

#[test]
fn back_goes_the_way_that_was_come_and_leaves_from_the_front() {
    let mut reader = Reader::with(&ships);
    reader.tap(NEXT);
    reader.press(action_id(NEXT));
    reader.tap(&app_action("sudoku"));
    reader.tap(&app_action("crossword"));
    reader.tap(&shop::group_action("puzzles"));
    for expected in [
        View::Detail("crossword".to_owned()),
        View::Detail("sudoku".to_owned()),
        View::Catalog,
    ] {
        reader.tap("store-leave");
        assert_eq!(reader.store().view, expected);
    }
    assert_eq!(reader.store().page, 2, "on the page it was left on");
    reader.tap("place-home");
    let home = |command: &Command| matches!(command, Command::Launch(app) if app == "launcher");
    assert!(reader.commands.iter().any(home));
}

#[test]
fn an_app_another_one_asked_for_leads_back_to_it() {
    let mut reader = Reader::with(&ships);
    let commands = reader
        .runner
        .open_document(format!("{}app-sudoku", "place:"));
    reader.take(commands);
    assert_eq!(reader.store().view, View::Detail("sudoku".to_owned()));
    reader.tap("store-leave");
    assert!(reader.commands.contains(&Command::Exit));
}

#[test]
fn first_install_leads_to_categories_and_disappears_after_a_download() {
    for panel in panels() {
        let mut reader = Reader::on(panel, &catalog(&|_| false));
        reader.tap(Filter::Installed.action());
        assert!(reader.offers("app-settings") && reader.offers("app-terminal"));
        reader.tap("store-explore");
        assert_eq!(reader.store().filter, Filter::Categories);
        reader.tap("group-puzzles");
        assert!(reader.offers("app-sudoku"));

        let mut reader = Reader::on(panel, &catalog(&|id| id == "sudoku"));
        reader.tap(Filter::Installed.action());
        assert!(reader.offers("app-sudoku"));
        assert!(!reader.shows("store-explore"));
    }
}

#[test]
fn no_search_results_keeps_the_query_editable() {
    let mut reader = Reader::with(&ships);
    reader.tap("store-search");
    let commands = reader.runner.type_text("zzyyxx");
    reader.take(commands);
    assert_eq!(reader.store().view, View::Search);
    reader.tap("store-search");
    let commands = reader.runner.type_text("sudoku");
    reader.take(commands);
    assert!(reader.offers("app-sudoku"));
}

#[test]
fn search_finds_an_app_by_what_it_is_for_and_its_name_comes_first() {
    let mut reader = Reader::with(&ships);
    reader.tap("store-search");
    let commands = reader.runner.type_text("Puzzle");
    reader.take(commands);
    assert_eq!(reader.store().view, View::Search);
    for id in ["sudoku", "nonograms", "crossword"] {
        assert!(reader.offers(&app_action(id)), "{id} is one");
    }
    assert!(!reader.offers(&app_action("rss")));
    reader.tap("store-clear");
    assert_eq!(reader.store().view, View::Catalog);
    reader.tap("store-search");
    let commands = reader.runner.type_text("draft");
    reader.take(commands);
    let first = reader.places().into_iter().map(|(action, _)| action);
    let first = first.filter(|action| {
        let named = |entry: &AppInfo| *action == action_id(&app_action(&entry.id));
        reader.store().entries.iter().any(named)
    });
    assert_eq!(first.last(), Some(action_id(&app_action("draft"))));
}

#[test]
fn uninstalling_asks_first_and_the_app_can_be_got_again() {
    let mut reader = Reader::with(&ships);
    reader.tap(Filter::Installed.action());
    reader.press(action_id(&app_action("todo")));
    reader.tap(&remove_action("todo"));
    let chrome = Chrome::for_screen(reader.screen(), reader.screen().is_a_place(), None);
    assert!(!chrome.back, "the question stands on the page as it is");
    reader.paint("asking");
    reader.press(ActionId::BACK);
    assert_eq!(reader.store().view, View::Detail("todo".to_owned()));
    reader.tap(&remove_action("todo"));
    reader.tap(CONFIRM_REMOVE);
    let removes = |command: &Command| matches!(command, Command::Device(DeviceRequest::UninstallApp { id }) if id == "todo");
    assert!(reader.commands.iter().any(removes));
    assert!(!reader.places().is_empty(), "still on its page");
    assert!(!reader.offers(&open_action("todo")));
    reader.paint("removing");
    reader.answer(DeviceResult::Done);
    reader.paint("removed");
    assert_eq!(reader.store().view, View::Detail("todo".to_owned()));
    assert!(reader.offers(&install_action("todo")), "to be got again");
    assert!(!reader
        .store()
        .entries
        .iter()
        .any(|entry| entry.id == "todo" && entry.is_installed()));
}

#[test]
fn all_apps_are_in_one_list_by_name_and_none_is_left_out() {
    let mut reader = Reader::with(&ships);
    reader.tap(Filter::Every.action());
    let every: Vec<String> = reader
        .store()
        .entries
        .iter()
        .map(|app| app.id.clone())
        .collect();
    let mut seen: Vec<String> = Vec::new();
    loop {
        let here = every.iter().filter(|id| reader.offers(&app_action(id)));
        seen.extend(here.cloned());
        if !reader.shows(NEXT) {
            break;
        }
        reader.tap(NEXT);
    }
    assert_eq!(seen, every, "each once, in the order of their names");
    for _ in 0..20 {
        if reader.shows(PREVIOUS) {
            reader.tap(PREVIOUS);
        }
    }
    assert!(
        !reader.shows(PREVIOUS) && reader.shows(NEXT),
        "the first page"
    );
}

#[test]
fn a_download_goes_on_under_another_page() {
    let mut reader = Reader::with(&ships);
    reader.tap(NEXT);
    reader.tap(&install_action("stash"));
    reader.tap(Filter::Installed.action());
    reader.tap(Filter::All.action());
    reader.tap(NEXT);
    assert!(reader.offers("stop-stash"));
    reader.tap(&shop::group_action(NEWEST));
    assert!(reader.offers("stop-stash"));
}

/// The Store on a reader Cobalt can play nothing on.
fn silent(drawn: bool) -> Reader {
    let mut reader = Reader::with(&ships_without_audio);
    let entries = catalog(&ships_without_audio);
    let mut store = Store::default();
    store.shop.drawn_in_tests = drawn;
    reader.runner = AppRunner::with_metrics(store, reader.metrics).playing_audio(false);
    let commands = reader.runner.start();
    reader.take(commands);
    while reader.runner.outstanding_requests() > 0 {
        reader.answer(DeviceResult::Apps {
            entries: entries.clone(),
        });
    }
    reader
}

fn ships_without_audio(id: &str) -> bool {
    id != "audiobook" && ships(id)
}

#[test]
fn an_app_that_only_plays_sound_is_shown_but_not_offered_where_there_is_none() {
    for drawn in [true, false] {
        let mut reader = silent(drawn);
        reader.press(action_id(&app_action("audiobook")));
        assert_eq!(reader.store().view, View::Detail("audiobook".to_owned()));
        assert!(!reader.offers(&install_action("audiobook")), "{drawn}");
        let page = format!("{:?}", reader.screen());
        if drawn {
            reader.paint("without-sound");
        } else {
            assert!(page.contains(shop::NOT_HERE));
        }
        // The press of a button that is not there gets nothing either.
        reader.press(action_id(&install_action("audiobook")));
        assert!(reader.installs().is_empty(), "{drawn}");
        // The browser asks to play sound and is of use without it.
        reader.press(ActionId::BACK);
        reader.press(action_id(&app_action("browser")));
        assert!(reader.offers(&install_action("browser")), "{drawn}");
    }
}

#[test]
fn a_reader_with_sound_is_offered_every_app() {
    let mut reader = Reader::with(&ships_without_audio);
    reader.press(action_id(&app_action("audiobook")));
    assert!(reader.offers(&install_action("audiobook")));
}

#[test]
fn asked_for_from_home_browse_is_got_at_once_and_opens_when_it_is_here() {
    let mut reader = Reader::with(&ships_without_audio);
    let commands = reader
        .runner
        .open_document(format!("{}get-browser", "place:"));
    reader.take(commands);
    assert_eq!(reader.store().view, View::Detail("browser".to_owned()));
    assert_eq!(reader.installs(), ["browser"]);
}

#[test]
fn a_removal_from_home_still_needs_confirmation_in_the_store() {
    let mut reader = Reader::with(&ships);
    let commands = reader.runner.open_document("place:remove-todo".into());
    reader.take(commands);
    assert_eq!(reader.store().view, View::ConfirmUninstall("todo".into()));
    assert!(!reader
        .commands
        .iter()
        .any(|command| matches!(command, Command::Device(DeviceRequest::UninstallApp { .. }))));
    reader.tap(CONFIRM_REMOVE);
    let removes = |command: &Command| {
        matches!(command,
        Command::Device(DeviceRequest::UninstallApp { id }) if id == "todo")
    };
    assert!(reader.commands.iter().any(removes));
    reader.answer(DeviceResult::Failed(DeviceError::Backend));
    assert!(reader.store().notice.is_some());
    assert!(reader.offers(&open_action("todo")));
}

#[test]
fn search_returns_to_the_page_the_app_was_on() {
    let mut reader = Reader::with(&ships);
    reader.tap("store-search");
    let commands = reader.runner.type_text("a");
    reader.take(commands);
    reader.tap(NEXT);
    assert_eq!(reader.store().bundle_page, 1);
    let id = reader
        .store()
        .entries
        .iter()
        .find(|e| reader.offers(&app_action(&e.id)))
        .unwrap()
        .id
        .clone();
    reader.tap(&app_action(&id));
    reader.tap("store-leave");
    assert_eq!(reader.store().view, View::Search);
    assert_eq!(reader.store().bundle_page, 1);
    assert!(reader.offers(&app_action(&id)));
}

#[test]
fn get_browse_installs_and_opens_at_every_size_and_orientation() {
    for scale in kobo_ui::TextScale::STEPS {
        for sideways in [false, true] {
            let mut m = panels()[0];
            m.text_scale = scale;
            if sideways {
                std::mem::swap(&mut m.width, &mut m.height);
            }
            let mut reader = Reader::on(m, &catalog(&ships));
            let commands = reader.runner.open_document("place:get-browser".into());
            reader.take(commands);
            assert_eq!(reader.installs(), ["browser"]);
            reader.answer(DeviceResult::Done);
            assert!(reader
                .commands
                .contains(&Command::Launch("browser#start".into())));
        }
    }
}

#[test]
fn stopping_browse_prevents_a_late_success_from_opening_it() {
    let mut reader = Reader::with(&ships);
    let commands = reader.runner.open_document("place:get-browser".into());
    reader.take(commands);
    reader.tap("stop-browser");
    assert!(reader.stops());
    reader.answer(DeviceResult::Done);
    assert!(!reader
        .commands
        .iter()
        .any(|command| matches!(command, Command::Launch(_))));
}

#[test]
fn every_page_of_get_all_is_reviewed_before_installing() {
    let mut reader = Reader::with(&ships);
    reader.runner.app_mut().lead = Some("habits");
    reader.tap(NEXT);
    reader.tap("store-choose-habits");
    assert!(reader.shows(NEXT));
    assert!(!reader.offers("tick-needles"));
    reader.paint("review-group");
    reader.tap("store-get-chosen");
    assert!(reader.installs().is_empty());
    assert!(reader.shows(PREVIOUS));
    assert!(reader.offers("tick-needles"));
    reader.paint("review-last");
    reader.tap("tick-needles");
    reader.tap("store-get-chosen");
    assert!(!reader.installs().is_empty());
    assert!(!reader.store().shop.waiting.contains(&"needles".to_owned()));
}

#[test]
fn returning_from_app_info_keeps_installing_the_group() {
    let mut r = Reader::with(&ships);
    r.runner.app_mut().lead = Some("puzzles");
    r.tap(NEXT);
    r.tap("store-choose-puzzles");
    r.tap("store-get-chosen");
    assert!(r.busy().is_some());
    r.runner.lifecycle(kobo_sdk::Lifecycle::Background);
    r.runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
    let commands = r.runner.open_document("place:app-todo".to_owned());
    r.take(commands);
    r.tap("store-leave");
    assert!(!r.commands.contains(&Command::Exit));
    assert!(r.commands.contains(&Command::Launch("launcher".into())));
    let waiting = r.store().shop.waiting[0].clone();
    r.answer(DeviceResult::Done);
    assert_eq!(r.installs(), [waiting]);
}
