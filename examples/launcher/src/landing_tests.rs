//! The home page: what goes on which page, what is offered, and the menu that
//! holding an app brings up.
use super::landing::{
    abreast, every_app, grid, groups_to_get, missing, to_show, First, Foot, Group, Item, Page, Tile,
};
use super::welcome_tests::{info, panel, Reader};
use super::whats_new::SEEN;
use super::{counted, counts_record, held, launcher, Drawn, Launcher, OPENED, RECENT};
use kobo_sdk::{
    action_id, AppRunner, Command, Context, DeviceRequest, Glyph, KoboApp, PictureHandle,
    TextScale, TilePicture,
};

fn tile(name: &str) -> Tile {
    Tile {
        name: name.to_owned(),
        label: name.to_owned(),
        glyph: Glyph::App,
        badge: None,
    }
}

fn settled(kept: &[(&str, &str)]) -> Reader {
    let mut reader = Reader::on(panel("clara-bw-391", TextScale::Default, false));
    reader.start();
    reader.lists(&["sudoku", "rss", "lichess"]);
    reader.identity();
    let mut kept = kept.to_vec();
    kept.push((SEEN, env!("CARGO_PKG_VERSION")));
    reader.remembers(&kept);
    reader
}

fn removed(reader: &Reader) -> Vec<&str> {
    reader
        .commands
        .iter()
        .filter_map(|command| match command {
            Command::Device(DeviceRequest::UninstallApp { id }) => Some(id.as_str()),
            _ => None,
        })
        .collect()
}

/// The sizes a page comes in, in the units it is laid out in: the smallest
/// reader, the usual one, a seven inch one and a ten inch one, and sideways.
const PAGES: [(i32, i32); 5] = [
    (1060, 1180),
    (1072, 1230),
    (1264, 1440),
    (1850, 2220),
    (1440, 850),
];

fn some(count: usize) -> Vec<Tile> {
    (0..count).map(|nth| tile(&format!("app-{nth}"))).collect()
}

fn offers() -> Vec<Group> {
    groups_to_get(|_| false, &[])
}

#[test]
fn every_app_is_on_the_pages_of_every_app_once_and_under_its_own_kind() {
    for (across, height) in PAGES {
        for count in 0..70 {
            let at = format!("{count} apps, {across} by {height}");
            let mut apps = some(count);
            apps.extend(["sudoku", "rss", "lichess", "gutenbird"].map(tile));
            let mut expected: Vec<String> = apps.iter().map(|app| app.name.clone()).collect();
            let pages = every_app(apps, across, height);
            let mut shown = Vec::new();
            for page in &pages {
                assert!(!page.is_empty(), "{at}");
                for section in page {
                    assert!(!section.tiles.is_empty(), "{at}");
                    for app in &section.tiles {
                        let kind = kobo_bundles::groups::group_of(&app.name);
                        assert_eq!(section.title, kobo_bundles::groups::title(kind), "{at}");
                        shown.push(app.name.clone());
                    }
                }
            }
            shown.sort();
            expected.sort();
            assert_eq!(shown, expected, "{at}");
        }
    }
}

#[test]
fn home_shows_the_first_apps_and_leads_to_the_rest_where_they_do_not_fit() {
    for size in PAGES {
        for count in 1..70 {
            let at = format!("{count} apps, {size:?}");
            let items = grid(some(count), offers(), size, false);
            let wide: usize = items
                .iter()
                .map(|item| if matches!(item, Item::Group(_)) { 2 } else { 1 })
                .sum();
            let apps: Vec<&str> = items
                .iter()
                .filter_map(|item| match item {
                    Item::App(tile) => Some(tile.name.as_str()),
                    _ => None,
                })
                .collect();
            let first: Vec<String> = (0..apps.len()).map(|nth| format!("app-{nth}")).collect();
            assert_eq!(apps, first, "{at}");
            if apps.len() < count {
                assert_eq!(items.last(), Some(&Item::All), "{at}");
                assert_eq!(wide % abreast(size.0), 0, "{at}");
            }
        }
    }
}

#[test]
fn a_group_is_never_cut_in_two_by_the_end_of_a_row() {
    for size in PAGES {
        let columns = abreast(size.0);
        for count in 1..20 {
            let mut used = 0;
            for item in grid(some(count), offers(), size, false) {
                let wide = if matches!(item, Item::Group(_)) { 2 } else { 1 };
                assert!(
                    used % columns + wide <= columns,
                    "{count} apps, {size:?}: a group runs off the page"
                );
                used += wide;
            }
        }
    }
}

#[test]
fn a_reader_with_no_apps_is_offered_groups_and_one_with_many_is_offered_none() {
    let groups = |count| {
        grid(some(count), offers(), PAGES[1], false)
            .iter()
            .filter(|item| matches!(item, Item::Group(_)))
            .count()
    };
    assert_eq!(groups(1), 3);
    assert!(groups(4) > 0);
    assert_eq!(groups(40), 0);
}

#[test]
fn a_larger_reader_shows_more_apps_and_not_only_larger_ones() {
    let holds = |size| grid(some(70), Vec::new(), size, false).len();
    assert_eq!(holds(PAGES[1]), 8);
    assert!(holds(PAGES[2]) > holds(PAGES[1]));
    assert!(holds(PAGES[3]) > 2 * holds(PAGES[2]));
}

#[test]
fn an_app_of_the_stores_is_shown_now_and_then_until_it_is_put_away() {
    let mut context =
        AppRunner::with_metrics(launcher(), panel("clara-bw-391", TextScale::Default, false))
            .context();
    let offered = info("crossword", "Crossword", false);
    let mut home = Launcher {
        catalog: vec![offered.clone(), info("rss", "Feeds", true)],
        installed: vec![info("rss", "Feeds", true)],
        ..Launcher::default()
    };
    let shown = |home: &Launcher, context: &Context| -> Vec<bool> {
        (0..6)
            .map(|returns| {
                let mut home = Launcher {
                    catalog: home.catalog.clone(),
                    installed: home.installed.clone(),
                    banner_closed: home.banner_closed,
                    returns,
                    ..Launcher::default()
                };
                matches!(
                    home.landing_pages(context).1.swap_remove(0),
                    Page::Home { foot: Foot::App(app), .. } if app == offered
                )
            })
            .collect()
    };
    let sometimes = [false, false, true, false, false, true];
    assert_eq!(shown(&home, &context), sometimes);
    let (size, mut pages) = home.landing_pages(&context);
    home.drawn = Some(Drawn {
        page: pages.swap_remove(0),
        size,
        picture: TilePicture::new(PictureHandle(1), 1, 1),
        links: Vec::new(),
    });
    home.on_action(&mut context, action_id("landing-close"));
    assert_eq!(shown(&home, &context), [false; 6]);
    // Somebody with nothing yet is offered whole groups instead.
    home = Launcher {
        catalog: vec![info("crossword", "Crossword", false)],
        ..Launcher::default()
    };
    assert_eq!(shown(&home, &context), [false; 6]);
}

#[test]
fn an_app_chosen_at_the_first_start_is_new_until_it_is_opened() {
    let mut context =
        AppRunner::with_metrics(launcher(), panel("clara-bw-391", TextScale::Default, false))
            .context();
    let mut home = Launcher {
        installed: vec![info("rss", "Feeds", true)],
        ..Launcher::default()
    };
    home.finish_setup(&mut context, vec!["rss".to_owned()]);
    let fact = |home: &Launcher| home.lead(&home.tiles()).fact;
    assert_eq!(fact(&home), "New");
    home.counts.insert("rss".to_owned(), 1);
    assert_eq!(fact(&home), "Opened last");
    // A reader from before openings were counted knows only the order.
    home.counts.clear();
    assert_eq!(fact(&home), "Opened last");
}

#[test]
fn what_the_catalog_does_not_carry_is_not_offered() {
    let all = missing("puzzles", |_| false, &[]);
    assert!(all.len() > 1);
    let only = missing("puzzles", |_| false, &[info(all[1].id, "One", false)]);
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].id, all[1].id);
}

#[test]
fn the_app_at_the_foot_changes_and_is_never_one_that_is_here() {
    let catalog = [
        info("sudoku", "Sudoku", false),
        info("rss", "Feeds", true),
        info("lichess", "Lichess", false),
        info("crossword", "Crossword", false),
    ];
    let shown = |turn| to_show(&catalog, |id| id == "sudoku", turn).map(|app| app.id.as_str());
    assert_eq!(shown(0), Some("lichess"));
    assert_eq!(shown(1), Some("crossword"));
    assert_eq!(shown(2), Some("lichess"));
    assert_eq!(to_show(&catalog, |_| true, 7), None);
}

#[test]
fn the_large_tile_is_for_what_is_opened_most_then_last_then_the_app_store() {
    let context =
        AppRunner::with_metrics(launcher(), panel("clara-bw-391", TextScale::Default, false))
            .context();
    let of = |launcher: &Launcher| {
        let lead = launcher.lead(&launcher.tiles());
        (lead.name, lead.fact)
    };
    let lead = |kept: &[(&str, &str)]| of(settled(kept).launcher());
    let said = |name: &str, fact: &str| (name.to_owned(), fact.to_owned());
    let recent = (RECENT, "rss\nsudoku");
    let often = (OPENED, "1\trss\n4\tsudoku\n9\tno-longer-here");
    assert_eq!(lead(&[recent, often]), said("sudoku", "Opened most"));
    // Once is not often.
    let once = (OPENED, "1\tsudoku");
    assert_eq!(lead(&[recent, once]), said("rss", "Opened last"));
    assert_eq!(of(&Launcher::default()), said("store", ""));
}

#[test]
fn the_count_of_openings_reads_back_as_it_was_written() {
    let kept = counted("3\tsudoku\nnonsense\nmany\trss\n12\tlichess");
    assert_eq!(kept.len(), 2);
    assert_eq!(counted(&counts_record(&kept)), kept);
}

#[test]
fn an_app_held_is_removed_only_once_that_has_been_agreed_to() {
    let mut reader = settled(&[(RECENT, "rss")]);
    reader.tap(&held::holding("sudoku"));
    for word in ["Open", "App info", "Remove"] {
        assert!(reader.words().contains(word), "{}", reader.words());
    }
    reader.tap("held-remove");
    assert!(reader.words().contains("Remove sudoku?"));
    assert!(removed(&reader).is_empty());
    reader.tap("held-keep");
    assert!(removed(&reader).is_empty());
    assert!(!reader.words().contains("Remove"));
    reader.tap(&held::holding("sudoku"));
    reader.tap("held-remove");
    reader.tap("held-confirm");
    assert_eq!(removed(&reader), ["sudoku"]);
}

#[test]
fn what_comes_with_cobalt_can_be_opened_from_the_menu_and_not_removed() {
    let mut reader = settled(&[(RECENT, "rss")]);
    reader.tap(&held::holding("store"));
    assert!(reader.words().contains("Open"));
    assert!(!reader.words().contains("Remove"));
    assert!(!reader.words().contains("App info"));
}

/// What Home leads with, and the apps under it.
fn home_of(home: &mut Launcher) -> (First, Vec<String>) {
    let context =
        AppRunner::with_metrics(launcher(), panel("clara-bw-391", TextScale::Default, false))
            .context();
    match home.landing_pages(&context).1.swap_remove(0) {
        Page::Home { first, items, .. } => (
            first,
            items
                .into_iter()
                .filter_map(|item| match item {
                    Item::App(tile) => Some(tile.name),
                    _ => None,
                })
                .collect(),
        ),
        Page::Apps { .. } => panic!("the first page is Home"),
    }
}

#[test]
fn the_app_that_leads_is_not_shown_twice_and_the_store_and_browse_keep_their_places() {
    let mut home = Launcher {
        installed: vec![
            info("browser", "Browse", true),
            info("rss", "Feeds", true),
            info("sudoku", "Sudoku", true),
        ],
        recent: ["rss", "sudoku"].map(str::to_owned).into(),
        ..Launcher::default()
    };
    let (first, apps) = home_of(&mut home);
    assert!(matches!(first, First::App(lead) if lead.name == "rss"));
    assert_eq!(apps[..3], ["store", "browser", "sudoku"]);
}

#[test]
fn a_reader_nothing_was_opened_on_leads_with_the_audiobook_that_comes_with_it() {
    let (first, apps) = home_of(&mut Launcher::default());
    assert!(matches!(first, First::Book(thing) if thing.title == "The Gift of the Magi"));
    assert_eq!(
        apps,
        ["store"],
        "a terminal is not the first thing to offer"
    );
}

#[test]
fn a_terminal_that_is_used_stands_among_the_other_apps() {
    let mut home = Launcher {
        recent: ["store", "terminal"].map(str::to_owned).into(),
        ..Launcher::default()
    };
    assert!(home_of(&mut home).1.contains(&"terminal".to_owned()));
}
