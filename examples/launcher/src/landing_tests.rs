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
fn home_opens_updates_and_keeps_the_menu_separate_from_search() {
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
    let search = target("search-apps");
    let menu = target(crate::arrange::MENU);
    assert!(search.x + search.width <= menu.x);
    assert!(menu.x + menu.width <= room.across);
    assert!(!places
        .iter()
        .any(|(_, id)| matches!(id.as_str(), "choose-display" | "edit-home")));
    assert!(target(landing::APP_UPDATES).width > 0);
    home.on_action(&mut cx, action_id(landing::APP_UPDATES));
    assert!(cx
        .take_commands()
        .iter()
        .any(|command| matches!(command, Command::Launch(app) if app == "store#updates")));
}

#[test]
fn the_home_menu_dismisses_without_launching_and_both_choices_return_home() {
    let mut reader = settled(&[(crate::arrange::PINS, "rss\nsudoku")]);
    reader.tap(crate::arrange::MENU);
    assert!(reader.words().contains("Add display"));
    assert!(reader.words().contains("Arrange apps"));
    reader.tap("open-rss");
    assert!(!reader.launcher().layout.menu);
    assert!(!reader
        .commands
        .iter()
        .any(|cmd| matches!(cmd, Command::Launch(_))));
    for (action, title) in [
        ("edit-home", "Edit Home"),
        ("choose-display", "Home display"),
    ] {
        reader.tap(crate::arrange::MENU);
        reader.tap(action);
        assert!(reader.words().contains(title), "{}", reader.words());
        reader.press(kobo_sdk::ActionId::BACK);
        assert!(!reader.launcher().layout.menu);
        assert!(!reader.words().contains(title));
    }
}

#[test]
fn browse_leads_default_pins_and_saved_order_wins_even_when_empty() {
    let mut reader = Reader::on(panel("clara-bw-391", TextScale::Default, false));
    reader.start();
    let pins = |reader: &Reader| {
        let (_, Page::Home(h)) = reader.launcher().landing_page(&Context::default(), 0) else {
            panic!()
        };
        h.pins.into_iter().map(|t| t.name).collect::<Vec<_>>()
    };
    reader.lists(&[
        "frame",
        "deck",
        "rss",
        "homepanel",
        "sudoku",
        "todo",
        "browser",
    ]);
    reader.identity();
    reader.remembers(&[(SEEN, env!("CARGO_PKG_VERSION"))]);
    assert_eq!(
        pins(&reader),
        [
            "browser",
            "articles",
            "rss",
            "frame",
            "homepanel",
            "deck",
            "sudoku",
            "todo"
        ]
    );
    for (kept, expected) in [
        ("rss\nbrowser", vec!["rss", "browser"]),
        ("sudoku", vec!["sudoku"]),
        ("", vec![]),
    ] {
        let reader = settled(&[(crate::arrange::PINS, kept)]);
        assert_eq!(pins(&reader), expected);
    }
}

#[test]
fn home_only_lists_unread_deliveries_that_can_still_open() {
    use kobo_sdk::{Notice, NoticeList, NoticeTarget};
    let entries = [
        (false, NoticeTarget::Ready),
        (true, NoticeTarget::Gone),
        (true, NoticeTarget::Nothing),
        (true, NoticeTarget::Ready),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (unread, target))| Notice {
        unread,
        target,
        id: i as u64,
        heading: "Article arrived".into(),
        detail: "example.org".into(),
        ..Notice::default()
    })
    .collect();
    let home = Launcher {
        notices: Some(NoticeList {
            entries,
            open: false,
        }),
        ..Launcher::default()
    };
    let (_, Page::Home(page)) = home.landing_page(&Context::default(), 0) else {
        panic!()
    };
    assert_eq!(page.sent.len(), 1);
    assert_eq!(page.sent[0].action, "notice-3");
    assert_eq!(page.sent[0].state, "example.org");
    assert!(page.sent[0].author.is_empty());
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
fn a_display_is_chosen_with_one_tap_and_can_be_opened_and_removed() {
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
    for a in [crate::arrange::MENU, "choose-display", "display-novel"] {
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
    for a in [crate::arrange::MENU, "choose-display", "remove-display"] {
        home.on_action(&mut cx, action_id(a));
    }
    assert!(!visible(&home, &cx));
}

#[test]
fn compact_home_preserves_updates_and_unread_count() {
    for (size, sideways) in [(TextScale::Large, false), (TextScale::Default, true)] {
        let cx =
            AppRunner::with_metrics(launcher(), panel("clara-bw-391", size, sideways)).context();
        let mut home = Launcher {
            updates: 3,
            notices: Some(kobo_sdk::NoticeList {
                entries: vec![kobo_sdk::Notice {
                    unread: true,
                    ..Default::default()
                }],
                open: false,
            }),
            ..Default::default()
        };
        let screen = home.compact_pins(&cx).unwrap();
        let words = format!("{screen:?}");
        assert!(words.contains("TileGrid"));
        let metrics = panel("clara-bw-391", size, sideways);
        let issues = screen
            .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(false))
            .issues;
        assert!(issues.is_empty(), "{issues:?}");
        let mut reader = Reader::with_launcher(
            metrics,
            Launcher {
                updates: 3,
                notices: home.notices.clone(),
                ..Default::default()
            },
        );
        reader.start();
        reader.paint(if sideways {
            "home-sideways"
        } else {
            "home-large"
        });
        assert!(
            words.contains("App updates") && words.contains("1 new"),
            "{words}"
        );
        home.newer = Some(Newer::Published("1.2.3".into()));
        assert!(format!("{:?}", home.compact_pins(&cx).unwrap()).contains("Update to Cobalt"));
    }
}

#[test]
fn the_display_picker_collects_replies_before_repainting() {
    let mut home = Launcher {
        installed: vec![info("todo", "Todo", true), info("sudoku", "Sudoku", true)],
        ..Default::default()
    };
    let mut cx = Context::default();
    home.on_action(&mut cx, action_id("choose-display"));
    let _ = cx.take_commands();
    for app in ["todo", "sudoku"] {
        let key = kobo_sdk::on_home::display_key(app).unwrap();
        home.on_load(
            &mut cx,
            &key,
            kobo_sdk::StoreResult::Loaded {
                key: key.clone(),
                value: Some(kobo_sdk::HomeDisplay::new(app, "Example", "").encode()),
            },
        );
        assert_eq!(
            cx.take_commands()
                .iter()
                .any(|c| matches!(c, Command::SetScreen(_))),
            app == "sudoku"
        );
    }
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
    reader.tap(crate::arrange::MENU);
    reader.tap("edit-home");
    reader.tap("pin-browser");
    reader.tap("done-edit");
    assert!(reader.words().contains("Browse"));
    reader.tap(crate::arrange::MENU);
    reader.tap("edit-home");
    reader.tap("pin-sudoku");
    reader.tap("done-edit");
    assert!(!reader.words().contains("sudoku"));
}

#[test]
fn last_app_skips_removed_apps_and_never_launches_on_a_default_start() {
    for (id, link) in [
        ("books", "books#shelf-library"),
        ("browser", "browser#start"),
    ] {
        let mut reader = Reader::on(panel("clara-bw-391", TextScale::Default, false));
        reader.start();
        reader.remembers(&[
            (RECENT, &format!("{id}\nsudoku")),
            (crate::START_PAGE, "last"),
            (SEEN, env!("CARGO_PKG_VERSION")),
        ]);
        // The last startup reply issues the launch. Deliver the catalogue
        // last so unrelated store replies cannot replace its command list.
        reader.lists(&["browser", "sudoku"]);
        assert!(
            reader
                .commands
                .iter()
                .any(|c| matches!(c,Command::Launch(target) if target==link)),
            "{link}"
        );
    }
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
    for letter in "su".chars() {
        runner.action(action_id(&key(letter)));
    }
    runner.action(action_id(kobo_ui::keyboard::ENTER));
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

#[test]
fn a_pinned_display_gets_the_save_that_finished_after_foreground() {
    use kobo_sdk::{on_home, HomeDisplay, StoreRequest, StoreResult};
    let mut home = Launcher {
        installed: vec![info("todo", "Todo", true)],
        ..Default::default()
    };
    let mut cx = Context::default();
    let key = on_home::display_key("todo").unwrap();
    let load = |k: &str, value| StoreResult::Loaded {
        key: k.into(),
        value: Some(value),
    };
    home.on_load(
        &mut cx,
        on_home::SELECTED,
        load(on_home::SELECTED, b"todo".to_vec()),
    );
    home.on_load(
        &mut cx,
        &key,
        load(&key, HomeDisplay::new("Tasks", "1", "").encode()),
    );
    home.on_foreground(&mut cx);
    let _ = cx.take_commands();
    home.on_open_place(&mut cx, &format!("{}todo", on_home::CHANGED));
    assert!(cx.take_commands().is_empty());
    home.on_load(
        &mut cx,
        &key,
        load(&key, HomeDisplay::new("Tasks", "1", "").encode()),
    );
    assert!(cx
        .take_commands()
        .iter()
        .any(|cmd| matches!(cmd,Command::Store(StoreRequest::Load{key:k}) if k==&key)));
    home.on_load(
        &mut cx,
        &key,
        load(&key, HomeDisplay::new("Tasks", "2", "").encode()),
    );
    assert!(
        matches!(&home.landing_pages(&cx).1[0],Page::Home(h) if h.display.as_ref().unwrap().1.value=="2")
    );
}

#[test]
fn a_first_display_can_arrive_after_home_returns_and_only_retries_once() {
    use kobo_sdk::{HomeDisplay, StoreRequest, StoreResult};
    let key = kobo_sdk::on_home::display_key("todo").unwrap();
    let answer = |value| StoreResult::Loaded {
        key: key.clone(),
        value,
    };
    for ready in [true, false] {
        let mut home = Launcher {
            installed: vec![info("todo", "Todo", true)],
            ..Launcher::default()
        };
        let mut cx = Context::default();
        let reads = |cx: &mut Context| {
            cx.take_commands()
                .iter()
                .filter(|command| matches!(command, Command::Store(StoreRequest::Load { key: k }) if *k == key))
                .count()
        };
        home.on_action(&mut cx, action_id(crate::arrange::MENU));
        home.on_action(&mut cx, action_id("choose-display"));
        assert_eq!(reads(&mut cx), 1);
        home.on_load(&mut cx, &key, answer(None));
        home.on_action(&mut cx, action_id("display-todo"));
        home.on_background(&mut cx);
        home.on_foreground(&mut cx);
        assert_eq!(reads(&mut cx), 1);
        home.on_load(&mut cx, &key, answer(None));
        assert_eq!(reads(&mut cx), 1);
        let saved = ready.then(|| HomeDisplay::new("Tasks", "2 open", "").encode());
        home.on_load(&mut cx, &key, answer(saved));
        assert_eq!(reads(&mut cx), 0);
        if ready {
            // It was opened to be chosen, so it is on Home with nothing more
            // to confirm.
            assert!(matches!(&home.landing_pages(&cx).1[0], Page::Home(h) if h.display.is_some()));
        } else {
            home.on_action(&mut cx, action_id("display-todo"));
            assert!(cx
                .take_commands()
                .iter()
                .any(|c| matches!(c, Command::Launch(id) if id == "todo#home-display")));
        }
    }
}

/// The name of a letter's key.
fn key(letter: char) -> String {
    let rows = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
    let at = |row: &str| row.find(letter);
    let (row, column) = (0..)
        .zip(rows)
        .find_map(|(row, letters)| Some((row, at(letters)?)))
        .expect("a letter");
    kobo_ui::keyboard::key_name(row, column)
}

/// A reader with these apps, whose search is up.
fn searching(typed: &str) -> Reader {
    let mut reader = Reader::on(panel("clara-bw-391", TextScale::Default, false));
    reader.start();
    reader.lists(&["sudoku", "rss", "lichess", "nonograms", "habits"]);
    reader.identity();
    reader.remembers(&[(RECENT, "rss\nlichess"), (SEEN, env!("CARGO_PKG_VERSION"))]);
    reader.tap("search-apps");
    for letter in typed.chars() {
        reader.tap(&key(letter));
    }
    reader
}

#[test]
fn the_apps_that_are_meant_are_listed_with_each_letter_and_open_with_one_tap() {
    let reader = searching("");
    assert!(
        reader.words().contains("Recently used"),
        "{}",
        reader.words()
    );
    reader.paint("search-empty");
    let mut reader = searching("sud");
    reader.paint("search-sud");
    let words = reader.words();
    assert!(words.contains("sudoku"), "{words}");
    assert!(
        !words.contains("lichess") && !words.contains("rss"),
        "{words}"
    );
    reader.tap(&crate::opening("sudoku"));
    assert!(reader
        .commands
        .iter()
        .any(|command| matches!(command, Command::Launch(app) if app == "sudoku")));
}

#[test]
fn a_word_that_no_app_has_says_so_and_back_leaves_the_search() {
    let mut reader = searching("zz");
    reader.paint("search-none");
    assert!(reader.words().contains("No app on this reader"));
    reader.press(kobo_sdk::ActionId::BACK);
    assert!(!reader.words().contains("No app on this reader"));
    assert_eq!(reader.launcher().page, 0);
}

#[test]
fn the_search_fits_every_panel_and_size_of_letters() {
    for id in ["clara-bw-391", "nia-382", "libra-2-388", "elipsa-2e-389"] {
        for scale in [TextScale::Default, TextScale::Large, TextScale::ExtraLarge] {
            let metrics = panel(id, scale, false);
            let mut runner = AppRunner::with_metrics(launcher(), metrics);
            runner.start();
            let apps = ["sudoku", "rss", "lichess", "nonograms", "habits", "deck"];
            runner.app_mut().installed = apps.iter().map(|id| info(id, id, true)).collect();
            runner.action(action_id("search-apps"));
            let back = kobo_ui::keyboard::BACKSPACE.to_owned();
            for name in [key('s'), back, key('i')] {
                let commands = runner.action(action_id(&name));
                for command in commands {
                    if let Command::SetScreen(screen) = command {
                        let chrome = kobo_sdk::Chrome::measuring(true);
                        let found = screen.diagnostics(&metrics, &chrome);
                        assert!(!found.has_errors(), "{id} {scale:?} {found:?}");
                    }
                }
            }
        }
    }
}

/// A reader whose apps have shown Home these, at the page where one is chosen.
fn choosing(scale: TextScale, chosen: &str) -> Reader {
    use kobo_sdk::{on_home, HomeDisplay, Part, StoreResult};
    let mut reader = Reader::on(panel("clara-bw-391", scale, false));
    reader.start();
    reader.lists(&["sudoku", "rss", "lichess", "todo", "habits", "browser"]);
    reader.identity();
    reader.remembers(&[
        (on_home::SELECTED, chosen),
        (SEEN, env!("CARGO_PKG_VERSION")),
    ]);
    reader.tap(crate::arrange::MENU);
    reader.tap("choose-display");
    let board = |on: &mut kobo_sdk::Drawing| {
        for at in 0..64 {
            if (at % 8 + at / 8) % 2 == 1 {
                on.fill(Part::new(at % 8 * 40, at / 8 * 40, 40, 40), [175; 3]);
            }
        }
    };
    for (app, shown) in [
        (
            "lichess",
            HomeDisplay::new("Chess puzzle", "White to move", "").illustrated(board),
        ),
        (
            "todo",
            HomeDisplay::new("Call the library about the card", "3 open", "1 due today"),
        ),
        ("rss", HomeDisplay::new("12 unread", "Feeds", "")),
    ] {
        let key = on_home::display_key(app).unwrap();
        reader.answers(StoreResult::Loaded {
            key,
            value: Some(shown.encode()),
        });
    }
    reader.remembers(&[]);
    reader
}

#[test]
fn each_display_is_seen_before_it_is_chosen() {
    let reader = choosing(TextScale::Default, "lichess");
    reader.paint("displays");
    let screen = reader.screen();
    assert!(
        screen.bottom_action.is_some(),
        "the one there is can be removed"
    );
    for app in ["lichess", "todo", "rss", "sudoku"] {
        assert!(reader.links(&format!("display-{app}")), "{app}");
    }
    // Large letters have the same as a list.
    let reader = choosing(TextScale::Large, "");
    reader.paint("displays-large");
    let words = reader.words();
    assert!(words.contains("Call the library"), "{words}");
    assert!(words.contains("Open to set up"), "{words}");
}

#[test]
fn an_app_from_before_there_were_displays_is_sent_to_its_update() {
    let mut reader = choosing(TextScale::Default, "");
    let mut old = info("sudoku", "Sudoku", true);
    old.installed_version = Some("0.0.1".into());
    reader.launcher_mut().installed = vec![old];
    reader.tap("display-sudoku");
    assert!(reader
        .commands
        .iter()
        .any(|command| matches!(command, Command::Launch(app) if app == "sudoku#home-display")));
    reader.comes_back();
    reader.remembers(&[]);
    reader.remembers(&[]);
    reader.paint("display-in-vain");
    reader.tap("display-sudoku");
    assert!(
        reader
            .commands
            .iter()
            .any(|command| matches!(command, Command::Launch(app) if app == "store#app-sudoku")),
        "{:?}",
        reader.commands
    );
}

/// The answer to a read of what `app` shows on Home.
fn display_of(app: &str, shown: Option<&kobo_sdk::HomeDisplay>) -> kobo_sdk::StoreResult {
    kobo_sdk::StoreResult::Loaded {
        key: kobo_sdk::on_home::display_key(app).unwrap(),
        value: shown.map(kobo_sdk::HomeDisplay::encode),
    }
}

#[test]
fn a_display_saved_after_both_reads_still_goes_on_home() {
    use kobo_sdk::{on_home, HomeDisplay};
    let shown = HomeDisplay::new("Sudoku", "Half done", "");
    for leaves in [false, true] {
        let mut reader = choosing(TextScale::Default, "");
        reader.tap("display-sudoku");
        reader.comes_back();
        reader.answers(display_of("sudoku", None));
        reader.answers(display_of("sudoku", None));
        if leaves {
            reader.press(kobo_sdk::ActionId::BACK);
        }
        reader.is_told(&format!("{}sudoku", on_home::CHANGED));
        reader.answers(display_of("sudoku", Some(&shown)));
        assert_eq!(reader.words().contains("Half done"), !leaves);
    }
}

#[test]
fn a_real_keyboard_types_into_the_search_and_is_given_back_after_it() {
    use kobo_sdk::Key;
    let asked = |reader: &Reader| -> Vec<bool> {
        let asks = reader.commands.iter().filter_map(|command| match command {
            Command::ListenForKeys(listening) => Some(*listening),
            _ => None,
        });
        asks.collect()
    };
    let mut reader = searching("");
    assert_eq!(asked(&reader), [true]);
    for letter in "sud".chars() {
        reader.types(Key::Character(letter));
    }
    assert!(!reader.words().contains("lichess"), "{}", reader.words());
    reader.types(Key::Escape);
    assert_eq!(asked(&reader), [false]);
}
