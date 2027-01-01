//! Home, application discovery and editing.
use super::landing::{self, Page};
use super::welcome_tests::{info, panel, Reader};
use super::whats_new::SEEN;
use super::{counted, counts_record, held, launcher, Drawn, Launcher, Newer, RECENT};
use kobo_sdk::{
    action_id, AppRunner, Command, Context, DeviceRequest, KoboApp, PictureHandle, TextScale,
    TilePicture,
};
// Only tests that inspect the whole catalogue need to collect every page.
impl Launcher {
    fn landing_pages(&self, context: &Context) -> (kobo_sdk::Room, Vec<Page>) {
        let (room, home) = self.landing_page(context, 0);
        let (_, first) = self.landing_page(context, 1);
        let Page::Apps { of, .. } = first else {
            panic!()
        };
        let mut pages = vec![home, first];
        pages.extend((2..=of).map(|i| self.landing_page(context, i).1));
        (room, pages)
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

#[test]
fn the_button_for_a_newer_cobalt_closes_it_or_goes_where_it_is_installed_from() {
    let tapped = |newer: Newer, part: &str| {
        let mut context =
            AppRunner::with_metrics(launcher(), panel("clara-bw-391", TextScale::Default, false))
                .context();
        let mut home = Launcher {
            installed: vec![info("rss", "Feeds", true)],
            newer: Some(newer),
            ..Launcher::default()
        };
        let (size, mut pages) = home.landing_pages(&context);
        home.drawn = Some(Drawn {
            page: pages.swap_remove(0),
            size,
            picture: TilePicture::new(PictureHandle(1), 1, 1),
            links: Vec::new(),
        });
        home.on_action(&mut context, action_id(part));
        context.take_commands()
    };
    let version = "9.9.9".to_owned();
    assert!(tapped(Newer::Ready(version.clone()), landing::RESTART)
        .iter()
        .any(|command| matches!(command, Command::Exit)));
    assert!(tapped(Newer::Published(version), landing::UPDATE)
        .iter()
        .any(|command| matches!(command, Command::Launch(app) if app == "settings#update")));
}

#[test]
fn the_count_of_openings_reads_back_as_it_was_written() {
    let kept = counted("3\tsudoku\nnonsense\nmany\trss\n12\tlichess");
    assert_eq!(kept.len(), 2);
    assert_eq!(counted(&counts_record(&kept)), kept);
}

#[test]
fn holding_a_pin_can_move_it_without_opening_the_settings_list() {
    let mut reader = settled(&[(crate::arrange::PINS, "sudoku\nrss")]);
    reader.tap(&held::holding("rss"));
    assert!(reader.words().contains("Move on Home"));
    reader.tap("held-move");
    reader.tap("position-sudoku");
    let app = reader.launcher();
    let (_, pages) = app.landing_pages(&Context::default());
    let Page::Home(home) = &pages[0] else {
        panic!()
    };
    assert_eq!(home.pins[0].name, "rss");
}

#[test]
fn holding_an_app_sends_removal_to_the_store_for_confirmation() {
    let mut reader = settled(&[(RECENT, "rss")]);
    reader.tap(&held::holding("sudoku"));
    for word in ["Open", "App info", "Remove"] {
        assert!(reader.words().contains(word), "{}", reader.words());
    }
    reader.press(kobo_sdk::ActionId::BACK);
    assert!(!reader.words().contains("Remove"));
    reader.tap(&held::holding("sudoku"));
    reader.tap("held-remove");
    assert!(removed(&reader).is_empty());
    assert!(reader
        .commands
        .iter()
        .any(|command| matches!(command, Command::Launch(app) if app == "store#remove-sudoku")));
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
fn a_fresh_reader_can_send_find_apps_and_get_books() {
    kobo_text::install(panel("clara-bw-391", TextScale::Default, false)).unwrap();
    let mut home = Launcher::default();
    let mut cx = Context::default();
    let (room, pages) = home.landing_pages(&cx);
    let mut drawing = kobo_sdk::Drawing::new(room, false).unwrap();
    let places = landing::draw(&mut drawing, &pages[0], &landing::Covers::new());
    for name in [kobo_sdk::places::SEND_GUIDE, "open-store", "place-library"] {
        assert!(places.iter().any(|(_, action)| action == name), "{name}");
    }
    home.on_action(&mut cx, action_id(kobo_sdk::places::SEND_GUIDE));
    assert!(cx
        .take_commands()
        .iter()
        .any(|c| matches!(c, Command::Launch(id) if id == "settings#send-guide")));
}

#[test]
fn home_opens_the_updates_tab_and_pads_both_sides_of_add_display() {
    kobo_text::install(panel("clara-bw-391", TextScale::Default, false)).unwrap();
    let mut home = Launcher {
        updates: 1,
        ..Launcher::default()
    };
    let mut cx = Context::default();
    let (room, pages) = home.landing_pages(&cx);
    let mut drawing = kobo_sdk::Drawing::new(room, false).unwrap();
    let places = landing::draw(&mut drawing, &pages[0], &landing::Covers::new());
    let target = |name: &str| places.iter().find(|(_, id)| id == name).unwrap().0;
    let add = target("choose-display");
    let edit = target("edit-home");
    let width = |text: &str| drawing.width(text, kobo_sdk::Letters::Plain, 30);
    assert_eq!(
        add.width - width("+ Add display"),
        edit.width - width("Edit")
    );
    assert!(add.x + add.width < edit.x);
    assert!(target(landing::APP_UPDATES).width > 0);
    home.on_action(&mut cx, action_id(landing::APP_UPDATES));
    assert!(cx
        .take_commands()
        .iter()
        .any(|command| matches!(command, Command::Launch(app) if app == "store#updates")));
}

#[test]
fn home_stays_an_app_launcher_with_a_book_open() {
    let mut home = Launcher {
        installed: vec![info("rss", "Feeds", true), info("sudoku", "Sudoku", true)],
        ..Launcher::default()
    };
    let context = Context::default();
    let (_, pages) = home.landing_pages(&context);
    let Page::Home(before) = &pages[0] else {
        panic!()
    };
    assert!(before.display.is_none());
    assert!(before.pins.iter().any(|a| a.name == "articles"));
    assert!(before.pins.iter().any(|a| a.name == "browser"));
    home.left = crate::left::Left::with_book(Some(335));
    home.recent = vec!["sudoku".into()];
    let (_, pages) = home.landing_pages(&context);
    let Page::Home(after) = &pages[0] else {
        panic!()
    };
    assert_eq!(before.pins, after.pins);
    assert_eq!(after.recent[0].title, "Emma");
}

#[test]
fn wider_launchers_fit_more_icons_and_keep_the_same_page_boundaries_for_taps() {
    for (profile, pins, columns) in [
        ("clara-bw-391", 4, 3),
        ("clara-colour-393", 4, 3),
        ("libra-2-388", 5, 4),
        ("libra-colour-390", 5, 4),
        ("elipsa-2e-389", 8, 6),
    ] {
        let metrics = panel(profile, TextScale::Default, false);
        let context = AppRunner::with_metrics(launcher(), metrics).context();
        let home = Launcher {
            installed: (0..80)
                .map(|i| info(&format!("x{i}"), &format!("Test {i}"), true))
                .collect(),
            ..Launcher::default()
        };
        let (room, pages) = home.landing_pages(&context);
        assert_eq!(landing::pin_columns(room.across), pins, "{profile}");
        assert_eq!(landing::app_columns(room.across), columns, "{profile}");
        let mut seen = std::collections::BTreeSet::new();
        for page in pages.iter().skip(1) {
            let mut drawing = kobo_sdk::Drawing::new(room, false).unwrap();
            let places = landing::draw(&mut drawing, page, &landing::Covers::new());
            let Page::Apps { tiles, at, of, .. } = page else {
                panic!()
            };
            if at + 1 < *of {
                assert_eq!(tiles.len(), columns * landing::app_rows(room.down()));
            }
            for tile in tiles {
                let action = super::opening(&tile.name);
                let area = places.iter().find(|(_, name)| *name == action).unwrap().0;
                assert!(area.x >= 0 && area.x + area.width <= room.across);
                assert!(area.y >= 0 && area.y + area.height <= room.down());
                assert!(seen.insert(action));
            }
        }
        assert_eq!(seen.len(), 83);
        // A swipe beyond the last page stays there, even when the last
        // row has a single icon.
        assert_eq!(
            &home.landing_page(&context, pages.len()).1,
            pages.last().unwrap()
        );
        let mut fewer = home;
        fewer.installed.clear();
        let (_, page) = fewer.landing_page(&context, pages.len() - 1);
        assert!(matches!(
            page,
            Page::Apps {
                at: 0,
                of: 1,
                count: 3,
                ..
            }
        ));
    }
}

#[test]
fn every_installed_app_has_one_alphabetical_place() {
    let home = Launcher {
        installed: (0..50)
            .rev()
            .map(|i| info(&format!("x{i}"), &format!("Title {i}"), true))
            .collect(),
        ..Launcher::default()
    };
    let (_, pages) = home.landing_pages(&Context::default());
    let mut names = Vec::new();
    for p in pages.iter().skip(1) {
        let Page::Apps { tiles, .. } = p else {
            panic!()
        };
        names.extend(tiles.iter().map(|a| a.label.to_lowercase()));
    }
    assert_eq!(names.len(), 53);
    assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
}
#[test]
fn a_display_can_be_previewed_pinned_opened_and_removed() {
    let mut home = Launcher {
        installed: vec![info("novel", "Custom app", true)],
        ..Launcher::default()
    };
    let mut cx = Context::default();
    let key = kobo_sdk::on_home::display_key("novel").unwrap();
    home.on_load(
        &mut cx,
        &key,
        kobo_sdk::StoreResult::Loaded {
            key: key.clone(),
            value: Some(
                kobo_sdk::HomeDisplay::new("Sensor", "24", "Last reading")
                    .at("sensor-4")
                    .encode(),
            ),
        },
    );
    for a in ["choose-display", "display-novel", "pin-display"] {
        home.on_action(&mut cx, action_id(a));
    }
    let visible = |home: &Launcher, cx: &Context| matches!(&home.landing_pages(cx).1[0],Page::Home(h) if h.display.is_some());
    assert!(visible(&home, &cx));
    home.on_action(&mut cx, action_id("open-display"));
    assert!(cx
        .take_commands()
        .iter()
        .any(|c| matches!(c,Command::Launch(id) if id=="novel#sensor-4")));
    home.on_background(&mut cx);
    let installed = std::mem::take(&mut home.installed);
    assert!(!visible(&home, &cx));
    home.installed = installed;
    for a in ["choose-display", "remove-display"] {
        home.on_action(&mut cx, action_id(a));
    }
    assert!(!visible(&home, &cx));
}

#[test]
fn larger_text_keeps_the_drawer_and_saved_pins_reachable() {
    let mut reader = Reader::on(panel("clara-bw-391", TextScale::Large, false));
    reader.start();
    reader.lists(&["sudoku", "rss"]);
    reader.identity();
    reader.remembers(&[
        (SEEN, env!("CARGO_PKG_VERSION")),
        (crate::arrange::PINS, "sudoku"),
    ]);
    assert!(reader.words().contains("sudoku"), "{}", reader.words());
    assert!(!reader.words().contains("Browse"));
    reader.tap("place-apps");
    assert!(reader.words().contains("Browse"), "{}", reader.words());
    reader.tap("open-browser");
    assert!(reader.words().contains("Get Browse?"));
    reader.tap("browse-later");
    assert!(reader.words().contains("Browse"));
    reader.tap("place-home");
    reader.tap("edit-home");
    reader.tap("pin-browser");
    reader.tap("done-edit");
    assert!(reader.words().contains("Browse"));
    reader.tap("edit-home");
    reader.tap("pin-sudoku");
    reader.tap("done-edit");
    assert!(!reader.words().contains("sudoku"));
}

#[test]
fn last_app_skips_removed_apps_and_never_launches_on_a_default_start() {
    let recent = (RECENT, "gone\nlichess\nsudoku");
    let launches = |reader: &Reader| {
        let app = reader.launcher();
        match app.view {
            crate::View::Starting(i) => Some(app.entry_name(i).to_owned()),
            _ => None,
        }
    };
    assert_eq!(launches(&settled(&[recent])), None);
    assert_eq!(
        launches(&settled(&[recent, (crate::START_PAGE, "last")])),
        Some("lichess".into())
    );
    assert_eq!(
        launches(&settled(&[(RECENT, "gone"), (crate::START_PAGE, "last")])),
        None
    );
}

#[test]
fn search_from_home_opens_filtered_apps_and_back_clears_the_filter() {
    let app = Launcher {
        installed: vec![
            info("sudoku", "Sudoku", true),
            info("lichess", "Lichess", true),
        ],
        drawn_in_tests: true,
        ..Launcher::default()
    };
    let mut runner = AppRunner::with_metrics(app, panel("clara-bw-391", TextScale::Default, false));
    runner.start();
    runner.action(action_id("search-apps"));
    runner.answer_text(kobo_sdk::TextOutcome::Typed("su".into()));
    let context = runner.context();
    let app = runner.app();
    assert_eq!(app.page, 1);
    let (_, pages) = app.landing_pages(&context);
    let Page::Apps { tiles, .. } = &pages[1] else {
        panic!()
    };
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].name, "sudoku");
    runner.action(kobo_sdk::ActionId::BACK);
    let app = runner.app();
    assert_eq!(app.page, 0);
    let (_, pages) = app.landing_pages(&context);
    let Page::Apps { tiles, .. } = &pages[1] else {
        panic!()
    };
    assert!(tiles.iter().any(|tile| tile.name == "lichess"));
}

#[test]
fn moving_or_replacing_a_pin_changes_only_the_chosen_slot_and_keeps_the_others_in_order() {
    let ids = [
        "rss",
        "sudoku",
        "lichess",
        "todo",
        "draft",
        "habits",
        "deck",
        "frame",
        "nonograms",
    ];
    let mut home = Launcher {
        installed: ids.iter().map(|id| info(id, id, true)).collect(),
        ..Launcher::default()
    };
    let mut cx = Context::default();
    let key = crate::arrange::PINS;
    home.on_load(
        &mut cx,
        key,
        kobo_sdk::StoreResult::Loaded {
            key: key.to_owned(),
            value: Some(ids[..8].join("\n").into_bytes()),
        },
    );
    let mut edit = |actions: &[&str]| {
        for name in actions {
            home.on_action(&mut cx, action_id(name));
        }
        let (_, pages) = home.landing_pages(&cx);
        let Page::Home(page) = &pages[0] else {
            panic!()
        };
        page.pins
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(
        edit(&["edit-home", "move-lichess", "cancel-move", "done-edit"]),
        ids[..8].join(" ")
    );
    assert_eq!(
        edit(&["edit-home", "move-lichess", "position-rss", "done-edit"]),
        "lichess rss sudoku todo draft habits deck frame"
    );
    assert_eq!(
        edit(&["edit-home", "move-lichess", "position-sudoku", "done-edit"]),
        ids[..8].join(" ")
    );
    assert_eq!(
        edit(&["edit-home", "pin-nonograms", "position-sudoku", "done-edit"]),
        "rss nonograms lichess todo draft habits deck frame"
    );
}
