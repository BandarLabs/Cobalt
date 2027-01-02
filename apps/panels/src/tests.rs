#[test]
fn local_import_needs_preview_receipt_and_library_acknowledgements() {
    use kobo_sdk::{Command, Context, KoboApp, StoreError, StoreRequest, StoreResult};
    let mut app = super::Panels {
        library: Some(super::Library::restore(None).unwrap()),
        loaded: true,
        ..super::Panels::default()
    };
    let mut context = Context::default();
    let bytes = include_bytes!("../../../docs/quality/fixtures/original-pages.cbz").to_vec();
    let name = kobo_net::sha256::hex_digest(&bytes);
    let read = |key: &str| StoreResult::ShelfRead {
        name: key.into(),
        offset: 0,
        size: u32::try_from(bytes.len()).unwrap(),
        bytes: bytes.clone(),
    };
    app.load_sideload(&mut context);
    app.on_shelf(&mut context, super::SIDELOAD, read(super::SIDELOAD));
    assert_eq!(
        app.import.as_ref().unwrap().stage(),
        super::ImportStage::Preview
    );
    assert!(app.library_entries().is_empty());
    assert!(!context.take_commands().iter().any(|command| matches!(
        command,
        Command::Store(StoreRequest::Save { .. } | StoreRequest::ShelfWrite { .. })
    )));
    app.on_action(&mut context, action_id("import-confirm"));
    app.on_shelf(&mut context, &name, read(&name)); // Existing verified copy.
    assert_eq!(
        app.import.as_ref().unwrap().stage(),
        super::ImportStage::SavingReceipt
    );
    app.on_save(&mut context, &name, StoreResult::Denied(StoreError::NoRoom));
    assert!(!app.can_suspend());
    app.on_action(&mut context, action_id("import-open"));
    assert!(app.library_entries().is_empty());
    assert!(app.view.is_none());
    app.on_action(&mut context, action_id("import-retry"));
    app.on_save(
        &mut context,
        &name,
        StoreResult::Saved { key: name.clone() },
    );
    assert_eq!(app.library_entries().len(), 1);
    app.on_action(&mut context, action_id("import-open"));
    assert!(app.view.is_none(), "library save is still pending");
    app.on_save(
        &mut context,
        super::LIBRARY,
        StoreResult::Saved {
            key: super::LIBRARY.into(),
        },
    );
    app.on_action(&mut context, action_id("import-open"));
    app.on_load(
        &mut context,
        &super::progress_key(&name),
        StoreResult::Loaded {
            key: super::progress_key(&name),
            value: None,
        },
    );
    app.on_shelf(&mut context, &name, read(&name));
    assert_eq!(app.route, super::Route::Reader);
    assert_eq!(app.library_entries()[0].key, name);
}

#[test]
fn cancelling_source_read_drains_its_answer_before_another_import() {
    use kobo_sdk::{Context, KoboApp, StoreError, StoreResult};
    let mut app = super::Panels {
        library: Some(super::Library::restore(None).unwrap()),
        ..super::Panels::default()
    };
    let mut context = Context::default();
    app.load_sideload(&mut context);
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    app.load_sideload(&mut context);
    assert_eq!(app.route, super::Route::Library);
    app.on_shelf(
        &mut context,
        super::SIDELOAD,
        StoreResult::Denied(StoreError::Missing),
    );
    assert!(app.import.is_none());
    assert!(app.local_load.is_none());
    app.load_sideload(&mut context);
    assert_eq!(app.route, super::Route::Import);
    assert!(app.local_load.is_some());
}

#[test]
fn record_save_refusals_do_not_fail_an_unrelated_comic_transfer() {
    use kobo_sdk::{Context, KoboApp, ShelfUpload, StoreError, StoreResult};
    let mut app = super::Panels {
        upload: Some((
            ShelfUpload::new("pending.cbz", b"archive".to_vec()),
            super::Saving::Complete,
        )),
        ..super::Panels::default()
    };
    let mut context = Context::default();
    app.on_save(
        &mut context,
        "library",
        StoreResult::Denied(StoreError::TooFull),
    );
    assert!(app.upload.is_some());
    app.on_shelf(
        &mut context,
        "another.cbz",
        StoreResult::Denied(StoreError::TooFull),
    );
    assert!(app.upload.is_some());
    app.on_shelf(
        &mut context,
        "pending.cbz",
        StoreResult::Denied(StoreError::TooFull),
    );
    assert!(app.upload.is_none());
    assert!(app.paused);
}

#[test]
fn failed_and_corrupt_library_loads_do_not_become_empty_libraries_or_write_replacements() {
    use kobo_sdk::{Command, Context, KoboApp, StoreError, StoreResult};
    for result in [
        StoreResult::Denied(StoreError::TooFull),
        StoreResult::Loaded {
            key: super::LIBRARY.into(),
            value: Some(b"broken".to_vec()),
        },
    ] {
        let mut app = super::Panels::default();
        let mut context = Context::default();
        app.on_load(&mut context, super::LIBRARY, result);
        assert!(app.library.is_none());
        assert!(app.library_error.is_some());
        assert!(!context
            .take_commands()
            .iter()
            .any(|command| matches!(command, Command::Store(_))));
    }
}

#[test]
fn failed_position_save_keeps_latest_page_and_retry_acknowledges_that_revision() {
    use kobo_sdk::{AppRunner, Context, KoboApp, StoreError, StoreResult};
    struct Harness(super::Panels);
    impl KoboApp for Harness {
        fn on_start(&mut self, context: &mut Context) {
            self.0.library = Some(super::Library::restore(None).unwrap());
            self.0.open_bytes(
                context,
                include_bytes!("../../../docs/quality/fixtures/original-pages.cbz").to_vec(),
                super::Kept {
                    key: "fixture.cbz".into(),
                    title: "Rain".into(),
                    pages: 4,
                    rtl: false,
                },
                None,
            );
        }
        fn on_action(&mut self, context: &mut Context, action: kobo_sdk::ActionId) {
            self.0.on_action(context, action);
        }
        fn on_store(&mut self, context: &mut Context, result: StoreResult) {
            self.0.on_store(context, result);
        }
        fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
            self.0.on_save(context, key, result);
        }
    }
    let mut runner = AppRunner::new(Harness(super::Panels::default()));
    for command in runner.start() {
        if let kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, .. }) = command {
            runner.store_result(StoreResult::Saved { key });
        }
    }
    runner.action(action_id("comic-next"));
    runner.action(action_id("comic-next")); // Coalesced while page 2 is being saved.
    let key = super::progress_key("fixture.cbz");
    assert!(runner.app_mut().0.progress_active.is_some());
    runner.store_result(StoreResult::Denied(StoreError::TooFull)); // Actual position save.
    let app = &runner.app_mut().0;
    assert_eq!(app.view.as_ref().unwrap().reader().memory().page, 2);
    assert!(matches!(
        app.progress[&key].status(),
        super::DraftStatus::Failed(_)
    ));
    runner.action(action_id("comic-save-retry"));
    let app = &runner.app_mut().0;
    let latest = kobo_comic::reader::Memory::restore(
        Some(app.progress[&key].bytes()),
        app.view.as_ref().unwrap().reader().comic(),
    )
    .unwrap();
    assert_eq!(latest.page, 2);
    runner.store_result(StoreResult::Saved { key: key.clone() });
    assert_eq!(
        runner.app_mut().0.progress[&key].status(),
        super::DraftStatus::Saved
    );
}
use super::{shelf_key, Kept, Panels, Pending};
use kobo_sdk::action_id;
use kobo_ui::{Chrome, CLARA_BW_METRICS};
use std::fmt::Write;

#[test]
fn library_and_pending_transfer_round_trip() {
    let kept = vec![Kept {
        key: "comic.cbz".into(),
        title: "Volume 1".into(),
        pages: 192,
        rtl: true,
    }];
    let mut library = super::Library::restore(None).unwrap();
    library.remember(kept[0].clone()).unwrap();
    assert_eq!(library.entries(), kept);
    let pending = Pending {
        key: "comic.cbz".into(),
        title: "Volume 1".into(),
        url: "https://library/one.cbz".into(),
        pages: None,
    };
    let checkpoint = super::transfer::Checkpoint::new(pending, 0, &[], false);
    assert_eq!(
        super::transfer::Checkpoint::restore(&checkpoint.encode().unwrap()).unwrap(),
        checkpoint
    );
}

#[test]
fn shelf_keys_are_stable_and_do_not_expose_server_paths() {
    assert_eq!(shelf_key("book-1"), shelf_key("book-1"));
    assert_ne!(shelf_key("book-1"), shelf_key("book-2"));
    assert!(!shelf_key("https://private/library").contains("private"));
}

#[test]
fn a_second_open_cannot_relabel_inflight_comic_bytes_and_legacy_position_is_restored() {
    use kobo_sdk::{Command, Context, KoboApp, StoreRequest, StoreResult};
    let mut app = Panels {
        loaded: true,
        library: Some(super::Library::restore(None).unwrap()),
        ..Panels::default()
    };
    let first = Kept {
        key: "one.cbz".into(),
        title: "First".into(),
        pages: 4,
        rtl: false,
    };
    let second = Kept {
        key: "two.cbz".into(),
        title: "Second".into(),
        pages: 4,
        rtl: false,
    };
    let mut context = Context::default();
    app.open_kept(&mut context, &first);
    let requests = context.take_commands();
    assert_eq!(requests.len(), 1);
    app.open_kept(&mut context, &second);
    assert!(context.take_commands().is_empty());
    assert_eq!(app.pending_open.as_ref().unwrap().key, first.key);
    let current_key = super::progress_key(&first.key);
    app.on_load(
        &mut context,
        &current_key,
        StoreResult::Loaded {
            key: current_key.clone(),
            value: None,
        },
    );
    let legacy = super::legacy_progress_key(&first.key).unwrap();
    assert!(context.take_commands().iter().any(
        |command| matches!(command, Command::Store(StoreRequest::Load { key }) if key == &legacy)
    ));
    app.on_load(
        &mut context,
        &legacy,
        StoreResult::Loaded {
            key: legacy.clone(),
            value: Some(b"2".to_vec()),
        },
    );
    let bytes = include_bytes!("../../../docs/quality/fixtures/original-pages.cbz").to_vec();
    app.on_shelf(
        &mut context,
        &first.key,
        StoreResult::ShelfRead {
            name: first.key.clone(),
            offset: 0,
            size: u32::try_from(bytes.len()).unwrap(),
            bytes,
        },
    );
    assert_eq!(app.opened.as_ref().unwrap().key, first.key);
    assert_eq!(app.view.as_ref().unwrap().reader().memory().page, 2);
}

#[test]
fn content_addressed_comics_have_bounded_position_keys_and_legacy_keys_remain_readable() {
    let first = "a".repeat(64);
    let second = format!("{}b", "a".repeat(63));
    let key = super::progress_key(&first);
    assert!(kobo_sdk::is_valid_key(&key));
    assert_ne!(key, super::progress_key(&second));
    assert_eq!(
        super::legacy_progress_key("volume.cbz").as_deref(),
        Some("place-volume.cbz")
    );
    assert!(super::legacy_progress_key(&first).is_none());
}

#[test]
fn a_full_comic_shelf_keeps_every_title_and_action_reachable() {
    use kobo_sdk::AppRunner;
    for (width, height, pixels_per_inch) in [(1072, 1448, 300), (1448, 1072, 300), (758, 1024, 212)]
    {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                width,
                height,
                pixels_per_inch,
                text_scale,
            };
            let mut context = AppRunner::with_metrics(Panels::default(), metrics).context();
            let mut library = super::Library::restore(None).unwrap();
            for index in 0..super::library::MAX_BOOKS {
                library
                    .remember(Kept {
                        key: format!("book-{index}"),
                        title: format!("The lantern beside the old station · Volume {index}"),
                        pages: 128,
                        rtl: index % 2 == 1,
                    })
                    .unwrap();
            }
            let mut app = Panels {
                library: Some(library),
                loaded: true,
                notice: Some(
                    "The last download was interrupted. Your saved comics are available.".into(),
                ),
                ..Panels::default()
            };
            let bytes = include_bytes!("../assets/a-small-garden.cbz");
            let cover =
                super::previews::from_comic(bytes, &kobo_comic::inspect(bytes).unwrap(), false)
                    .unwrap();
            let comics = app.library_entries().to_vec();
            for comic in [&comics[0], comics.last().unwrap()] {
                app.previews.staged = Some((comic.key.clone(), cover.clone()));
                app.previews.publish(&mut context, &comic.key);
                app.previews
                    .saved_position(&super::progress_key(&comic.key), b"2", &comics);
            }
            let pages = app.library_pages(&context);
            assert_eq!(
                pages.iter().flatten().copied().collect::<Vec<_>>(),
                (0..super::library::MAX_BOOKS).collect::<Vec<_>>()
            );
            for page in [0, pages.len().saturating_sub(1)] {
                app.library_page = page;
                let diagnostics = app
                    .library_screen(&context)
                    .diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{metrics:?}: {:?}",
                    diagnostics.issues
                );
                assert!(diagnostics
                    .layout
                    .rect_of_action(action_id("load-sideload"))
                    .is_some());
                for &index in &pages[page] {
                    assert!(diagnostics
                        .layout
                        .rect_of_action(action_id(&format!(
                            "kept-{}",
                            app.library_entries()[index].key
                        )))
                        .is_some());
                }
            }
        }
    }
}

#[test]
fn primary_library_controls_fit_the_actual_panel() {
    let app = Panels {
        loaded: true,
        library: Some(super::Library::restore(None).unwrap()),
        ..Panels::default()
    };
    let screen = app.library_screen(&kobo_sdk::Context::default());
    let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::default());
    assert!(layout.rect_of_action(action_id("load-sideload")).is_some());
    assert!(screen
        .diagnostics(&CLARA_BW_METRICS, &Chrome::default())
        .issues
        .is_empty());
}

#[test]
fn configured_server_must_return_a_catalog_before_browsing_opens() {
    use kobo_json::ObjectBuilder;
    use kobo_sdk::{Command, Context, KoboApp, StoreResult, TaskOutcome};
    let mut app = Panels::default();
    let mut context = Context::default();
    let record = kobo_state::record::Schema::new("panels.server", 1, 2048)
        .unwrap()
        .encode(
            &ObjectBuilder::new()
                .set("address", "https://library.example/comics")
                .build(),
        )
        .unwrap();
    app.on_load(
        &mut context,
        super::server::KEY,
        StoreResult::Loaded {
            key: super::server::KEY.into(),
            value: Some(record),
        },
    );
    app.on_action(&mut context, action_id("browse-komga"));
    assert_eq!(app.route, super::Route::Server);
    for valid in [false, true] {
        app.on_action(&mut context, action_id(kobo_sdk::provider::TEST));
        let (id, url) = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::Spawn {
                    task,
                    work: kobo_sdk::Task::Fetch { url, .. },
                } => Some((task, url)),
                _ => None,
            })
            .expect("connection check");
        assert_eq!(url, "https://library.example/comics/opds/v1.2/catalog");
        app.on_task(&mut context, id, TaskOutcome::Completed(if valid {
            br#"<feed xmlns="http://www.w3.org/2005/Atom"><title>My comics</title><entry><title>Rain</title><link rel="http://opds-spec.org/acquisition/open-access" href="rain.cbz" type="application/x-cbz"/></entry></feed>"#.to_vec()
        } else { b"<html>Sign in to this server</html>".to_vec() }));
        assert_eq!(app.server.setup.is_connected(), valid);
        assert_eq!(
            app.route,
            if valid {
                super::Route::Catalog
            } else {
                super::Route::Server
            }
        );
    }
    assert_eq!(app.catalog.as_ref().unwrap().publications[0].title, "Rain");
}

#[test]
fn missing_file_opens_the_guide_and_sample_waits_for_confirmation() {
    use kobo_sdk::{Context, KoboApp, StoreError, StoreResult};
    let mut app = Panels {
        loaded: true,
        library: Some(super::Library::restore(None).unwrap()),
        ..Panels::default()
    };
    let mut context = Context::default();
    app.load_sideload(&mut context);
    let _commands = context.take_commands();
    app.on_shelf(
        &mut context,
        super::SIDELOAD,
        StoreResult::Denied(StoreError::Missing),
    );
    assert_eq!(app.route, super::Route::ImportHelp);
    assert_eq!(app.import_help_page, 0);
    app.on_action(&mut context, action_id("import-help-next"));
    assert_eq!(app.import_help_page, 1);
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    assert_eq!(app.import_help_page, 0);
    let _commands = context.take_commands();
    app.load_sample(false);
    assert_eq!(
        app.import.as_ref().unwrap().stage(),
        super::ImportStage::Preview
    );
    assert_eq!(app.import_entry.as_ref().unwrap().title, "A small garden");
    assert_eq!(app.import_entry.as_ref().unwrap().pages, 4);
    assert!(app.library_entries().is_empty());
    assert!(context.take_commands().is_empty());
    app.cancel_import();
    assert!(app.library_entries().is_empty());
}

#[test]
fn first_run_and_import_guide_fit_portrait_text_sizes() {
    use kobo_sdk::AppRunner;
    for (width, height, pixels_per_inch) in [(1072, 1448, 300), (758, 1024, 212)] {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                width,
                height,
                pixels_per_inch,
                text_scale,
            };
            let context = AppRunner::with_metrics(Panels::default(), metrics).context();
            let mut app = Panels {
                loaded: true,
                library: Some(super::Library::restore(None).unwrap()),
                ..Panels::default()
            };
            for page in 0..4 {
                app.import_help_page = page;
                let screen = app.import_help_screen();
                let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "page {page}, {metrics:?}: {:?}",
                    diagnostics.issues
                );
            }
            assert!(app
                .library_screen(&context)
                .diagnostics(&metrics, &Chrome::measuring(true))
                .issues
                .is_empty());
        }
    }
}

fn large_catalog() -> kobo_opds::Feed {
    let mut source = String::from(
        r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>The garden library</title><link rel="next" href="next"/>"#,
    );
    for index in 0..128 {
        let _ = write!(
            source,
            r#"<entry><id>volume-{index}</id><title>Garden {index}: notes from a long summer beside the river</title><author><name>A. Gardener</name></author><link rel="http://opds-spec.org/acquisition" type="application/zip" href="{index}.cbz"/></entry>"#
        );
    }
    source.push_str("</feed>");
    super::komga::parse(source.as_bytes(), "https://library.example/catalog").unwrap()
}

#[test]
fn catalog_pages_keep_all_original_actions_reachable_at_every_text_size() {
    use kobo_sdk::AppRunner;
    let feed = large_catalog();
    assert_eq!(feed.publications.len(), 128);
    for (width, height, pixels_per_inch) in [(1072, 1448, 300), (1448, 1072, 300), (758, 1024, 212)]
    {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                width,
                height,
                pixels_per_inch,
                text_scale,
            };
            let context = AppRunner::with_metrics(Panels::default(), metrics).context();
            let mut app = Panels {
                catalog: Some(feed.clone()),
                notice: Some("Your saved comics are still available offline.".into()),
                ..Panels::default()
            };
            let rows = app.catalog_rows();
            let pages = app.catalog_pages(&context);
            assert_eq!(
                pages.iter().flatten().copied().collect::<Vec<_>>(),
                (0..128).collect::<Vec<_>>()
            );
            for page in [0, pages.len() - 1] {
                app.catalog_page = page;
                let diagnostics = app
                    .catalog_screen(&context)
                    .diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{metrics:?}: {:?}",
                    diagnostics.issues
                );
                for &row in &pages[page] {
                    assert!(diagnostics
                        .layout
                        .rect_of_action(action_id(&rows[row].action))
                        .is_some());
                }
            }
            app.query = "Garden 127:".into();
            assert_eq!(app.catalog_rows()[0].action, "volume-127");
        }
    }
}

#[test]
fn turning_past_the_last_cover_asks_the_server_for_more_and_back_still_leaves_the_section() {
    use kobo_sdk::{action_id, Command, Context, KoboApp, TaskOutcome};
    let feed = |title: &str, links: &str| {
        format!(
            r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>{title}</title>{links}<entry><id>1</id><title>{title} volume</title><link rel="http://opds-spec.org/image/thumbnail" type="image/jpeg" href="/thumbnail/{title}"/><link rel="http://opds-spec.org/image" type="image/jpeg" href="/full/{title}"/><link rel="http://opds-spec.org/acquisition" type="application/zip" href="1.cbz"/></entry></feed>"#
        )
    };
    let asked = |context: &mut Context| {
        context
            .take_commands()
            .into_iter()
            .filter_map(|command| match command {
                Command::Spawn {
                    task,
                    work: kobo_sdk::Task::Fetch { url, .. },
                } => Some((task, url)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let here = "https://home.test/opds/series";
    let first = feed("one", r#"<link rel="next" href="/opds/series?page=1"/>"#);
    let second = feed("two", r#"<link rel="previous" href="/opds/series"/>"#);
    let mut app = Panels {
        route: super::Route::Catalog,
        loaded: true,
        catalog: Some(super::komga::parse(first.as_bytes(), here).unwrap()),
        catalog_url: here.into(),
        ..Default::default()
    };
    let mut context = Context::default();
    app.show(&mut context);
    let covers = asked(&mut context);
    assert_eq!(covers[0].1, "https://home.test/thumbnail/one");

    app.on_action(&mut context, action_id("catalog-page-next"));
    let more = asked(&mut context);
    assert_eq!(more[0].1, "https://home.test/opds/series?page=1");
    app.on_task(
        &mut context,
        more[0].0,
        TaskOutcome::Completed(second.into_bytes()),
    );
    assert_eq!(app.catalog_rows()[0].action, "volume-0");
    assert_eq!(asked(&mut context)[0].1, "https://home.test/thumbnail/two");
    let count = |app: &Panels, context: &Context| {
        app.catalog_screen(context)
            .page_turns
            .and_then(|turns| turns.position)
    };
    assert_eq!(count(&app, &context), Some((2, 2)));
    app.on_action(&mut context, action_id("catalog-page-back"));
    let back = asked(&mut context);
    assert_eq!(back[0].1, "https://home.test/opds/series");
    app.on_task(
        &mut context,
        back[0].0,
        TaskOutcome::Completed(first.into_bytes()),
    );
    assert_eq!(count(&app, &context), Some((1, 2)), "and there is more");
    assert!(app.history.is_empty(), "turning pages is not going deeper");

    // A search that finds nothing here still leads on to the next results.
    let mut context = Context::default();
    app.query = "nowhere".into();
    assert!(app.catalog_rows().is_empty());
    assert_eq!(count(&app, &context), Some((1, 2)));
    app.on_action(&mut context, action_id("catalog-page-next"));
    assert!(app.task.is_some() && app.query.is_empty());
}

/// Two screens of the results before, the last of which is the one left.
#[test]
fn a_page_turned_back_to_opens_at_its_end_after_a_failure_too() {
    use kobo_sdk::{action_id, Context, KoboApp, TaskError, TaskOutcome};
    let here = "https://home.test/opds/series?page=1";
    let entries: Vec<String> = (0..9)
        .map(|at| {
            format!(
                r#"<entry><id>{at}</id><title>Volume {at}</title><link rel="http://opds-spec.org/acquisition" type="application/zip" href="1.cbz"/></entry>"#
            )
        })
        .collect();
    let entries = entries.concat();
    let earlier = format!(
        r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>All</title><link rel="next" href="/opds/series?page=1"/>{entries}</feed>"#
    );
    let empty = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>All</title><link rel="previous" href="/opds/series"/></feed>"#;
    let mut app = Panels {
        route: super::Route::Catalog,
        loaded: true,
        catalog: Some(super::komga::parse(empty.as_bytes(), here).unwrap()),
        catalog_url: here.into(),
        catalog_before: 2,
        ..Default::default()
    };
    let mut context = Context::default();
    app.on_action(&mut context, action_id("catalog-page-back"));
    let task = app.task.as_ref().unwrap().0;
    app.on_task(
        &mut context,
        task,
        TaskOutcome::Failed(TaskError::Unreachable),
    );
    app.on_action(&mut context, action_id("retry-catalog"));
    let task = app.task.as_ref().unwrap().0;
    app.on_task(
        &mut context,
        task,
        TaskOutcome::Completed(earlier.into_bytes()),
    );
    assert_eq!(app.catalog_pages(&context).len(), 2);
    assert_eq!((app.catalog_page, app.catalog_before), (1, 0));
}

#[test]
fn catalog_back_restores_the_selected_local_page_and_query() {
    use kobo_sdk::{Context, KoboApp};
    let mut app = Panels {
        catalog: Some(large_catalog()),
        catalog_page: 4,
        catalog_url: "https://library.example/catalog".into(),
        query: "Garden".into(),
        route: super::Route::Catalog,
        ..Panels::default()
    };
    let mut context = Context::default();
    app.follow_catalog(&mut context, "https://library.example/next".into());
    assert_eq!(app.catalog_page, 0);
    assert!(app.query.is_empty());
    let task = app.task.as_ref().map(|(task, _)| *task).unwrap();
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    app.on_task(
        &mut context,
        task,
        kobo_sdk::TaskOutcome::Completed(
            br#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Late response</title></feed>"#
                .to_vec(),
        ),
    );
    assert_eq!(app.catalog_page, 4);
    assert_eq!(app.query, "Garden");
    assert_eq!(app.catalog.as_ref().unwrap().publications.len(), 128);
}

#[test]
fn download_recovery_controls_fit_every_portrait_text_size() {
    for (width, height, pixels_per_inch) in [(1072, 1448, 300), (758, 1024, 212)] {
        for text_scale in kobo_ui::TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                width,
                height,
                pixels_per_inch,
                text_scale,
            };
            // A runner installs the face the runtime measures with. Without
            // one, this test measured in the built-in fallback type whenever
            // it ran before any other test had made one.
            let _runner = kobo_sdk::AppRunner::with_metrics(Panels::default(), metrics);
            for notice in [
                "This paused download could not be opened. Retry, or remove it and download the comic again.",
                "The comic on your server has changed. Remove this download and start again.",
                "Download complete. Add it to your shelf, even while offline.",
            ] {
                let app = Panels {
                    pending: Some(Pending { key: "comic.cbz".into(), title: "The lantern beside the old station and its garden ".repeat(5), url: "https://example.com/comic.cbz".into(), pages: None }),
                    notice: Some(notice.into()), paused: true, ..Panels::default()
                };
                let diagnostics = app.download_screen().diagnostics(&metrics, &Chrome::measuring(true));
                assert!(diagnostics.issues.is_empty(), "{metrics:?}: {:?}", diagnostics.issues);
                assert!(diagnostics.layout.rect_of_action(action_id("retry")).is_some());
                assert!(diagnostics.layout.rect_of_action(action_id("cancel-download")).is_some());
            }
        }
    }
}

#[test]
fn shelf_summary_reports_the_acknowledged_page_while_a_newer_page_is_pending() {
    use kobo_sdk::{Context, KoboApp, StoreResult};
    let kept = Kept {
        key: "fixture.cbz".into(),
        title: "Garden".into(),
        pages: 3,
        rtl: false,
    };
    let mut app = Panels {
        library: Some(super::Library::restore(None).unwrap()),
        loaded: true,
        ..Panels::default()
    };
    let mut context = Context::default();
    app.open_bytes(
        &mut context,
        include_bytes!("../../../docs/quality/fixtures/original-pages.cbz").to_vec(),
        kept.clone(),
        None,
    );
    app.on_save(
        &mut context,
        super::LIBRARY,
        StoreResult::Saved {
            key: super::LIBRARY.into(),
        },
    );
    app.on_action(&mut context, action_id("comic-next"));
    app.on_action(&mut context, action_id("comic-next"));
    let key = super::progress_key(&kept.key);
    app.on_save(&mut context, &key, StoreResult::Saved { key: key.clone() });
    assert_eq!(app.previews.summary(&kept), "Saved page 2 of 3");
    assert_eq!(app.progress[&key].status(), super::DraftStatus::Saving);
    app.on_save(&mut context, &key, StoreResult::Saved { key: key.clone() });
    assert_eq!(app.previews.summary(&kept), "Saved page 3 of 3");
}

fn sent_comic(title: &str, bytes: &[u8]) -> kobo_comic::inbox::Sent {
    let sha256 = kobo_net::sha256::hex_digest(bytes);
    kobo_comic::inbox::Sent {
        file: kobo_comic::inbox::file_name(&sha256),
        title: title.to_owned(),
        pages: 4,
        sha256,
    }
}

fn shelf_read(name: &str, bytes: &[u8]) -> kobo_sdk::StoreResult {
    kobo_sdk::StoreResult::ShelfRead {
        name: name.into(),
        offset: 0,
        size: u32::try_from(bytes.len()).unwrap(),
        bytes: bytes.to_vec(),
    }
}

#[test]
fn comics_pushed_while_panels_was_away_start_going_on_the_shelf_when_it_comes_back() {
    use kobo_sdk::{AppRunner, StoreResult};
    let garden = include_bytes!("../assets/a-small-garden.cbz");
    let pages = include_bytes!("../../../docs/quality/fixtures/original-pages.cbz");
    let mut runner = AppRunner::new(super::Panels::default());
    runner.start();
    // Library, partial download, server, then the list of sent comics.
    runner.store_result(StoreResult::Loaded {
        key: super::LIBRARY.into(),
        value: None,
    });
    runner.store_result(StoreResult::Loaded {
        key: super::PARTIAL_META.into(),
        value: None,
    });
    runner.store_result(StoreResult::Loaded {
        key: super::server::KEY.into(),
        value: None,
    });
    runner.store_result(StoreResult::Denied(kobo_sdk::StoreError::Missing));
    assert!(runner.app().sent.is_empty());
    runner.resume();
    let first = sent_comic("The Small Garden", garden);
    let list = kobo_comic::inbox::encode(&[first.clone(), sent_comic("Original Pages", pages)]);
    runner.store_result(shelf_read(kobo_comic::inbox::MANIFEST, &list));
    assert_eq!(runner.app().sent.len(), 2);
    assert_eq!(runner.app().waiting(), 2);
    assert!(runner.app().adding, "the first sent comic is being added");
    assert_eq!(runner.app().route, super::Route::Import);
    assert_eq!(
        runner
            .app()
            .local_load
            .as_ref()
            .map(|load| load.name().to_owned()),
        Some(first.file.clone())
    );
    // Both stay listed under their own titles on the Add comic list.
    let shown = format!("{:?}", runner.app().sent_screen(&runner.context()));
    assert!(shown.contains("Original Pages") && shown.contains("The Small Garden"));
    assert!(runner
        .app()
        .sent_screen(&runner.context())
        .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
        .issues
        .is_empty());
}

#[test]
fn a_sent_comic_that_cannot_be_read_stops_the_run_and_is_not_tried_again() {
    use kobo_sdk::{Context, KoboApp};
    let broken = b"not a comic at all".to_vec();
    let sent = sent_comic("Broken", &broken);
    let mut app = super::Panels {
        library: Some(super::Library::restore(None).unwrap()),
        loaded: true,
        sent: vec![sent.clone()],
        ..super::Panels::default()
    };
    let mut context = Context::default();
    app.add_waiting(&mut context);
    assert!(app.adding);
    app.on_shelf(&mut context, &sent.file, shelf_read(&sent.file, &broken));
    assert!(!app.adding);
    assert_eq!(app.route, super::Route::Library);
    assert!(app.add_failed.contains(&sent.sha256));
    app.add_waiting(&mut context);
    assert!(
        !app.adding,
        "a comic that failed is not tried again this session"
    );
    assert_eq!(app.waiting(), 1, "it stays listed for the owner to see");
}

#[test]
fn comics_pushed_while_a_comic_is_open_are_added_once_the_reader_goes_back_to_the_shelf() {
    use kobo_sdk::{Context, KoboApp};
    let garden = include_bytes!("../assets/a-small-garden.cbz");
    let sent = sent_comic("The Small Garden", garden);
    let mut app = super::Panels {
        library: Some(super::Library::restore(None).unwrap()),
        loaded: true,
        route: super::Route::Reader,
        ..super::Panels::default()
    };
    let mut context = Context::default();
    // The list arrives on a return to Panels while the comic is still open.
    app.sent = vec![sent.clone()];
    app.add_waiting(&mut context);
    assert!(!app.adding, "reading is not interrupted");
    assert_eq!(app.route, super::Route::Reader);
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    assert!(app.adding, "the shelf takes up the comic that was waiting");
    assert_eq!(app.route, super::Route::Import);
    assert_eq!(
        app.local_load.as_ref().map(|load| load.name().to_owned()),
        Some(sent.file.clone())
    );
    // Cancelling the add is final: the shelf does not start it again.
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    assert_eq!(app.route, super::Route::Library);
    assert!(!app.adding);
    app.on_action(&mut context, action_id("shelf-next"));
    assert!(
        !app.adding,
        "a cancelled add is not restarted by the next shelf screen"
    );
}

#[test]
fn a_sent_comic_without_comic_info_keeps_the_title_it_was_sent_with() {
    use kobo_sdk::{Context, KoboApp};
    let bytes = include_bytes!("../../../docs/quality/fixtures/original-pages.cbz").to_vec();
    let sent = sent_comic("Original Pages, sent by name", &bytes);
    let mut app = super::Panels {
        library: Some(super::Library::restore(None).unwrap()),
        loaded: true,
        sent: vec![sent.clone()],
        ..super::Panels::default()
    };
    let mut context = Context::default();
    app.load_sideload(&mut context);
    app.on_action(&mut context, action_id("sent-0"));
    assert_eq!(app.route, super::Route::Import);
    app.on_shelf(&mut context, &sent.file, shelf_read(&sent.file, &bytes));
    let import = app.import.as_ref().expect("previewed");
    let expected = kobo_comic::inspect(&bytes)
        .unwrap()
        .metadata
        .title
        .unwrap_or_else(|| sent.title.clone());
    assert_eq!(import.receipt().title, expected);
    assert_ne!(import.receipt().title, "Added comic");
}

#[test]
fn a_sent_comic_already_on_the_shelf_opens_instead_of_importing_again() {
    use kobo_sdk::{Context, KoboApp};
    let bytes = include_bytes!("../assets/a-small-garden.cbz");
    let sent = sent_comic("A small garden", bytes);
    let mut library = super::Library::restore(None).unwrap();
    library
        .remember(super::Kept {
            key: sent.sha256.clone(),
            title: sent.title.clone(),
            pages: 4,
            rtl: false,
        })
        .unwrap();
    let mut app = super::Panels {
        library: Some(library),
        loaded: true,
        sent: vec![sent],
        ..super::Panels::default()
    };
    assert_eq!(app.waiting(), 0);
    assert!(app.waiting_notice().is_none());
    let mut context = Context::default();
    app.load_sideload(&mut context);
    app.on_action(&mut context, action_id("sent-0"));
    assert!(app.import.is_none());
    assert!(app.pending_open.is_some(), "the shelf copy is opening");
}

#[test]
fn a_search_is_typed_on_the_readers_keyboard_and_back_lets_go_of_it_before_the_page() {
    use kobo_sdk::{keyboard::testing, ActionId, AppRunner};
    let mut runner = AppRunner::new(Panels {
        catalog: Some(large_catalog()),
        catalog_url: "https://library.example/catalog".into(),
        route: super::Route::Catalog,
        ..Panels::default()
    });
    let opened = runner.action(action_id("search"));
    assert!(
        testing::asked(&opened).is_some(),
        "the reader's keyboard was not asked for"
    );
    runner.type_text("Garden 12");
    assert_eq!(runner.app().query, "Garden 12");
    assert_eq!(runner.app().route, super::Route::Catalog);
    let reopened = runner.action(action_id("search"));
    let Some(kobo_sdk::DeviceRequest::TypeText { initial, .. }) = testing::asked(&reopened) else {
        panic!("the field did not open again");
    };
    assert_eq!(
        initial, "Garden 12",
        "the search was not put back to refine"
    );
    runner.cancel_text();
    assert_eq!(
        runner.app().query,
        "Garden 12",
        "backing out lost the search"
    );
    runner.action(ActionId::BACK);
    assert!(runner.app().query.is_empty(), "Back kept the search");
    assert_eq!(
        runner.app().route,
        super::Route::Catalog,
        "Back left the page along with its search"
    );
}

#[test]
fn reading_order_is_a_switch_that_fits_beside_a_volume_at_every_text_size() {
    use kobo_sdk::{AppRunner, Node};
    let publication = large_catalog().publications[0].clone();
    for text_scale in kobo_ui::TextScale::STEPS {
        let metrics = kobo_ui::DisplayMetrics {
            text_scale,
            ..CLARA_BW_METRICS
        };
        let mut runner = AppRunner::with_metrics(
            Panels {
                selected: Some(publication.clone()),
                route: super::Route::Detail,
                ..Panels::default()
            },
            metrics,
        );
        let switch = |app: &Panels, context: &kobo_sdk::Context| {
            app.detail_screen(context)
                .nodes
                .iter()
                .find_map(|node| match node {
                    Node::Toggle { on, .. } => Some(*on),
                    _ => None,
                })
                .expect("reading order is not a switch")
        };
        let context = runner.context();
        assert!(!switch(runner.app(), &context));
        let diagnostics = runner
            .app()
            .detail_screen(&context)
            .diagnostics(&metrics, &Chrome::measuring(true));
        assert!(
            diagnostics.issues.is_empty(),
            "{text_scale:?}: {:?}",
            diagnostics.issues
        );
        runner.action(action_id("detail-rtl"));
        assert!(switch(runner.app(), &runner.context()));
    }
}

#[test]
fn check_for_comic_with_no_file_copied_says_so_on_the_guides_last_page() {
    use kobo_sdk::{Context, KoboApp, StoreError, StoreResult};
    let mut app = Panels {
        loaded: true,
        library: Some(super::Library::restore(None).unwrap()),
        route: super::Route::ImportHelp,
        import_help_page: 3,
        ..Panels::default()
    };
    let mut context = Context::default();
    app.on_action(&mut context, action_id("load-sideload"));
    assert_eq!(app.route, super::Route::Import);
    app.on_shelf(
        &mut context,
        super::SIDELOAD,
        StoreResult::Denied(StoreError::Missing),
    );
    assert_eq!(app.route, super::Route::ImportHelp);
    assert_eq!(app.import_help_page, 3, "the guide stays on its last page");
    let shown = format!("{:?}", app.import_help_screen());
    assert!(shown.contains(super::sideload::MISSING_VOLUME), "{shown}");
    assert!(app
        .import_help_screen()
        .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(true))
        .issues
        .is_empty());
    // Moving on through the guide lets go of the answer.
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    assert!(app.notice.is_none());
}

#[test]
fn back_from_the_first_page_of_the_guide_returns_to_the_sent_list_it_was_opened_from() {
    use kobo_sdk::{Context, KoboApp};
    let bytes = include_bytes!("../assets/a-small-garden.cbz");
    let mut app = Panels {
        loaded: true,
        library: Some(super::Library::restore(None).unwrap()),
        sent: vec![sent_comic("A small garden", bytes)],
        ..Panels::default()
    };
    let mut context = Context::default();
    app.load_sideload(&mut context);
    assert_eq!(app.route, super::Route::Sent);
    app.on_action(&mut context, action_id("usb-help"));
    assert_eq!(app.route, super::Route::ImportHelp);
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    assert_eq!(app.route, super::Route::Sent);
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    assert_eq!(app.route, super::Route::Library);
}

#[test]
fn a_reading_direction_changed_in_the_reader_is_on_the_shelf_as_soon_as_the_reader_leaves() {
    use kobo_sdk::Context;
    let bytes = include_bytes!("../assets/a-small-garden.cbz");
    let mut app = Panels {
        loaded: true,
        library: Some(super::Library::restore(None).unwrap()),
        ..Panels::default()
    };
    let mut context = Context::default();
    let kept = super::Kept {
        key: "garden".into(),
        title: "A small garden".into(),
        pages: 4,
        rtl: false,
    };
    assert!(app.open_bytes(&mut context, bytes.to_vec(), kept, None));
    let summary = |app: &Panels| app.previews.summary(&app.library_entries()[0]);
    assert!(!summary(&app).contains("right to left"));
    let view = app.view.as_mut().expect("an open comic");
    view.act(&mut context, action_id("comic-direction"));
    app.save_reading_state(&mut context);
    assert!(app.library_entries()[0].rtl);
    assert!(summary(&app).contains("right to left"));
    let view = app.view.as_mut().expect("an open comic");
    view.act(&mut context, action_id("comic-direction"));
    app.save_reading_state(&mut context);
    assert!(!app.library_entries()[0].rtl);
    assert!(!summary(&app).contains("right to left"));
}
