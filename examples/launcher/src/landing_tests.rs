//! The home page: what goes on which page, what is offered, and the menu that
//! holding an app brings up.
use super::landing::{groups_to_get, missing, spread, to_show, Foot, Group, Item, Row, Tile};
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
fn every_app_is_on_one_page_and_in_the_order_it_came() {
    for (across, height) in PAGES {
        for count in 0..70 {
            let spread = spread(some(count), offers(), across, height);
            let at = format!("{count} apps, {across} by {height}");
            let mut shown = Vec::new();
            for (nth, page) in spread.pages.iter().enumerate() {
                assert!(page.len() <= spread.deep, "{at}");
                let items: Vec<&Item> = page.iter().flat_map(|row| &row.items).collect();
                let last = nth + 1 == spread.pages.len();
                assert_eq!(items.first() == Some(&&Item::Back), nth > 0, "{at}");
                assert_eq!(items.last() == Some(&&Item::More), !last, "{at}");
                let turns = |item: &&&Item| matches!(item, Item::Back | Item::More);
                let turning = items.iter().filter(turns).count();
                assert_eq!(turning, usize::from(nth > 0) + usize::from(!last), "{at}");
                for (row, Row { items, of }) in page.iter().enumerate() {
                    let beside = if nth == 0 && row < 2 { 2 } else { 0 };
                    assert!(*of <= spread.abreast - beside, "{at}");
                    assert!((1..=*of).contains(&items.len()), "{at}");
                }
                shown.extend(items.into_iter().filter_map(|item| match item {
                    Item::App(tile) => Some(tile.name.clone()),
                    _ => None,
                }));
            }
            let expected: Vec<String> = some(count).into_iter().map(|tile| tile.name).collect();
            assert_eq!(shown, expected, "{at}");
        }
    }
}

#[test]
fn a_reader_with_no_apps_is_offered_every_group_and_one_with_many_is_offered_none() {
    let groups = |count| {
        spread(some(count), offers(), 1072, 1230)
            .pages
            .into_iter()
            .flatten()
            .flat_map(|row| row.items)
            .filter(|item| matches!(item, Item::Group(_)))
            .count()
    };
    assert_eq!(groups(1), offers().len());
    assert!(groups(4) > 0);
    assert_eq!(groups(40), 0);
}

#[test]
fn a_larger_reader_shows_more_apps_and_not_only_larger_ones() {
    let holds = |(across, height)| {
        let spread = spread(some(70), Vec::new(), across, height);
        spread.pages[0]
            .iter()
            .map(|row| row.items.len())
            .sum::<usize>()
    };
    assert_eq!(holds(PAGES[1]), 12);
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
                let home = Launcher {
                    catalog: home.catalog.clone(),
                    installed: home.installed.clone(),
                    banner_closed: home.banner_closed,
                    returns,
                    ..Launcher::default()
                };
                match home.landing_pages(context).1.swap_remove(0).foot {
                    Foot::App(app) => app == offered,
                    _ => false,
                }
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
    let fact = |home: &Launcher| home.lead(&home.tiles(&context)).fact;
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
        let lead = launcher.lead(&launcher.tiles(&context));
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

#[test]
fn an_app_with_a_tab_never_has_a_tile_and_the_store_has_the_first_small_one() {
    let context =
        AppRunner::with_metrics(launcher(), panel("clara-bw-391", TextScale::Default, false))
            .context();
    let home = Launcher {
        installed: vec![
            info("browser", "Browse", true),
            info("rss", "Feeds", true),
            info("sudoku", "Sudoku", true),
        ],
        recent: ["browser", "rss", "sudoku"].map(str::to_owned).into(),
        ..Launcher::default()
    };
    let page = home.landing_pages(&context).1.swap_remove(0);
    assert_eq!(page.lead.expect("a large tile").name, "rss");
    let names: Vec<String> = page
        .rows
        .into_iter()
        .flat_map(|row| row.items)
        .filter_map(|item| match item {
            Item::App(tile) => Some(tile.name),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["store", "sudoku", "terminal"]);
}
