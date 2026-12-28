use super::*;
use kobo_sdk::{AppRunner, KoboApp};

#[derive(Default)]
struct App {
    view: Option<ComicView>,
}
impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        let view = ComicView::open(
            context,
            include_bytes!("../../../docs/quality/fixtures/original-pages.cbz").to_vec(),
            "A walk in the rain",
        )
        .unwrap();
        context.set_screen(view.screen());
        self.view = Some(view);
    }
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        let view = self.view.as_mut().unwrap();
        assert_ne!(view.act(context, action), Outcome::Elsewhere);
        context.set_screen(view.screen());
    }
}

#[test]
fn controls_pages_numeric_jump_and_pan_fit_supported_profiles_and_scales() {
    for profile in kobo_profile::SUPPORTED_PROFILES {
        for scale in [
            kobo_ui::TextScale::Default,
            kobo_ui::TextScale::Large,
            kobo_ui::TextScale::ExtraLarge,
        ] {
            let metrics = DisplayMetrics::for_panel(
                i32::try_from(profile.width).unwrap(),
                i32::try_from(profile.height).unwrap(),
                i32::from(profile.pixels_per_inch),
                scale,
            );
            kobo_text::install(metrics).unwrap();
            let mut runner = AppRunner::with_metrics(App::default(), metrics);
            runner.start();
            runner.app_mut().view.as_mut().unwrap().notice =
                Some("Saved reading position could not be read. Choose a page to continue.".into());
            runner
                .app_mut()
                .view
                .as_mut()
                .unwrap()
                .set_save_state(SaveState::Failed);
            for action in [
                "comic-controls",
                "comic-details",
                "comic-read",
                "comic-controls",
                "comic-save-retry",
                "comic-pages",
                "comic-thumbs-next",
                "comic-page-0",
                "comic-controls",
                "comic-jump",
                "comic-digit-4",
                "comic-go",
                "comic-controls",
                "comic-pan",
                "comic-up",
                "comic-down",
                "comic-read",
                "comic-controls",
                "comic-options",
                "comic-rotate",
                "comic-controls",
                "comic-pages",
                "comic-read",
                "comic-controls",
                "comic-jump",
            ] {
                let view = runner.app_mut().view.as_ref().unwrap();
                let screen = view.screen();
                let chrome = kobo_ui::Chrome::for_screen(&screen, false, None);
                let layout = screen.layout_with(&view.metrics, &chrome);
                // Next is drawn as unavailable where one row holds every
                // page, as it does on the wider panels.
                if action == "comic-thumbs-next"
                    && view.preview_start + view.thumbs() >= view.reader.comic().pages.len()
                {
                    continue;
                }
                let rect = layout
                    .rect_of_action(action_id(action))
                    .unwrap_or_else(|| panic!("{} {scale:?}: {action} is missing", profile.id));
                assert_eq!(
                    layout.hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
                    Some(action_id(action)),
                    "{} {scale:?}: {action} is unreachable",
                    profile.id
                );
                runner.action(action_id(action));
                let view = runner.app_mut().view.as_ref().unwrap();
                let screen = view.screen();
                let chrome = kobo_ui::Chrome::for_screen(&screen, false, None);
                let diagnostics = screen.diagnostics(&view.metrics, &chrome);
                let serious = diagnostics
                    .issues
                    .iter()
                    .filter(|issue| issue.severity == kobo_ui::DiagnosticSeverity::Error)
                    .collect::<Vec<_>>();
                assert!(
                    serious.is_empty(),
                    "{} {:?} {action}: {serious:?}",
                    profile.id,
                    scale
                );
            }
        }
    }
}

#[test]
fn colour_page_larger_than_wire_budget_is_resized_without_losing_its_channels() {
    struct ColourApp;
    impl KoboApp for ColourApp {
        fn on_action(&mut self, _context: &mut Context, _action: ActionId) {}
        fn on_start(&mut self, context: &mut Context) {
            let picture =
                kobo_image::Picture::from_rgb(1500, 1500, [210, 40, 90].repeat(1500 * 1500))
                    .unwrap();
            assert!(put_page(context, PAGE, picture).is_some());
        }
    }
    let commands = AppRunner::new(ColourApp).start();
    let (width, height, pixels) = commands
        .iter()
        .find_map(|command| match command {
            kobo_sdk::Command::PutPicture {
                width,
                height,
                pixels,
                format: kobo_sdk::PictureFormat::Rgb,
                ..
            } => Some((*width, *height, pixels)),
            _ => None,
        })
        .expect("RGB picture sent");
    assert_eq!(width, height);
    assert!(width < 1500);
    assert!(pixels.len() <= kobo_sdk::MAX_PICTURE_BYTES);
    assert!(pixels.chunks_exact(3).all(|pixel| pixel == [210, 40, 90]));
}

/// Every control the comic draws has to be one it answers.
///
/// `act` matches the incoming identifier against a hand-kept list of names,
/// and a control whose name is missing from it is simply not recognised: the
/// arm that would have handled it is never reached and the tap does nothing at
/// all. Nothing else catches that, because a screen is free to draw any name
/// it likes, and the harness above turns an unanswered tap into a failure.
#[test]
fn every_control_the_comic_draws_is_one_it_answers() {
    let metrics = DisplayMetrics {
        width: 1072,
        height: 1448,
        pixels_per_inch: 300,
        text_scale: kobo_ui::TextScale::Default,
    };
    kobo_text::install(metrics).unwrap();
    let mut runner = AppRunner::with_metrics(App::default(), metrics);
    runner.start();

    let drawn_on = |runner: &AppRunner<App>| {
        let screen = runner.app().view.as_ref().unwrap().screen();
        screen
            .layout_with(&metrics, &kobo_ui::Chrome::with_back(true))
            .nodes
            .iter()
            .filter_map(|node| match node.kind {
                kobo_ui::LayoutKind::Button(action, ..)
                | kobo_ui::LayoutKind::Cell(action, ..)
                | kobo_ui::LayoutKind::BarAction(action, ..) => Some(action),
                _ => None,
            })
            .filter(|action| *action != ActionId::BACK)
            .collect::<Vec<_>>()
    };

    for opener in ["comic-controls", "comic-options"] {
        runner.action(action_id(opener));
        for control in drawn_on(&runner) {
            // A fresh reader for each one. A control that navigates leaves a
            // different screen behind it, and walking back from wherever it
            // went would test the walk rather than the control.
            let mut probe = AppRunner::with_metrics(App::default(), metrics);
            probe.start();
            probe.action(action_id(opener));
            probe.action(control);
        }
    }
}

#[test]
fn the_reading_controls_set_the_fit_as_a_choice_and_the_zoom_as_a_number() {
    let mut runner = AppRunner::new(App::default());
    runner.start();
    runner.action(action_id("comic-controls"));
    let view = runner.app_mut().view.as_ref().unwrap();
    let screen = view.screen();
    let layout = screen.layout_with(&view.metrics, &kobo_ui::Chrome::default());
    let kinds = |wanted: &str| {
        layout.nodes.iter().find_map(|node| match node.kind {
            kobo_ui::LayoutKind::Chip(action, selected) if action == action_id(wanted) => {
                Some(Some(selected))
            }
            kobo_ui::LayoutKind::Button(action, ..) if action == action_id(wanted) => Some(None),
            _ => None,
        })
    };
    // The fit is a choice of two with the current one filled, not two
    // commands that look like the rest.
    assert_eq!(kinds("comic-fit-page"), Some(Some(true)));
    assert_eq!(kinds("comic-fit-width"), Some(Some(false)));
    assert!(format!("{screen:?}").contains("Zoom 100%"));
    let buttons = layout
        .nodes
        .iter()
        .filter(|node| {
            matches!(node.kind, kobo_ui::LayoutKind::Button(action, ..)
                if action != action_id("comic-read"))
        })
        .count();
    assert_eq!(buttons, 4, "four commands besides the way back, not eight");
    runner.action(action_id("comic-zoom-in"));
    let screen = runner.app_mut().view.as_ref().unwrap().screen();
    assert!(format!("{screen:?}").contains("Zoom 125%"));
}

/// A runner on the sample comic the Panels app offers, whose pages are a
/// real size rather than a few pixels.
fn garden(metrics: DisplayMetrics) -> AppRunner<Garden> {
    kobo_text::install(metrics).unwrap();
    let mut runner = AppRunner::with_metrics(Garden::default(), metrics);
    runner.start();
    runner
}

#[derive(Default)]
struct Garden {
    view: Option<ComicView>,
}
impl KoboApp for Garden {
    fn on_start(&mut self, context: &mut Context) {
        let view = ComicView::open(
            context,
            include_bytes!("../../../apps/panels/assets/a-small-garden.cbz").to_vec(),
            "A small garden",
        )
        .unwrap();
        context.set_screen(view.screen());
        self.view = Some(view);
    }
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        let view = self.view.as_mut().unwrap();
        view.act(context, action);
        context.set_screen(view.screen());
    }
}

fn serious(view: &ComicView) -> Vec<kobo_ui::LayoutIssue> {
    let screen = view.screen();
    screen
        .diagnostics(&view.metrics, &measured_chrome(&screen))
        .issues
        .into_iter()
        .filter(|issue| issue.severity == kobo_ui::DiagnosticSeverity::Error)
        .collect()
}

#[test]
fn moving_a_zoomed_page_that_has_the_panel_to_itself_keeps_its_arrows_on_the_panel() {
    for scale in kobo_ui::TextScale::STEPS {
        let metrics = DisplayMetrics {
            text_scale: scale,
            ..kobo_ui::CLARA_BW_METRICS
        };
        let mut runner = garden(metrics);
        runner
            .app_mut()
            .view
            .as_mut()
            .unwrap()
            .reader
            .memory_mut()
            .full_page = true;
        for action in [
            "comic-controls",
            "comic-fit-width",
            "comic-zoom-in",
            "comic-pan",
        ] {
            runner.action(action_id(action));
        }
        let view = runner.app().view.as_ref().unwrap();
        assert_eq!(view.mode, Mode::Pan);
        assert!(serious(view).is_empty(), "{scale:?}: {:?}", serious(view));
    }
}

#[test]
fn the_controls_of_a_rotated_page_fit_and_still_offer_the_way_to_turn_it_back() {
    for scale in kobo_ui::TextScale::STEPS {
        let metrics = DisplayMetrics {
            text_scale: scale,
            ..kobo_ui::CLARA_BW_METRICS
        };
        let mut runner = garden(metrics);
        for action in [
            "comic-controls",
            "comic-options",
            "comic-rotate",
            "comic-controls",
        ] {
            runner.action(action_id(action));
        }
        let view = runner.app().view.as_ref().unwrap();
        assert!(view.metrics.width > view.metrics.height);
        assert!(serious(view).is_empty(), "{scale:?}: {:?}", serious(view));
        let screen = view.screen();
        let layout = screen.layout_with(&view.metrics, &measured_chrome(&screen));
        for name in ["comic-pan", "comic-options", "comic-read"] {
            assert!(
                layout.rect_of_action(action_id(name)).is_some(),
                "{scale:?}: {name} is not drawn"
            );
        }
    }
}

#[test]
fn a_page_number_past_the_end_is_refused_on_the_keypad_it_was_typed_on() {
    let mut runner = garden(kobo_ui::CLARA_BW_METRICS);
    for action in ["comic-controls", "comic-jump", "comic-digit-9", "comic-go"] {
        runner.action(action_id(action));
    }
    let view = runner.app().view.as_ref().unwrap();
    assert_eq!(view.mode, Mode::Jump);
    let words = format!("{:?}", view.screen());
    assert!(words.contains("Choose a page from 1 to"), "{words}");
    runner.action(action_id("comic-digit-2"));
    let words = format!("{:?}", runner.app().view.as_ref().unwrap().screen());
    assert!(!words.contains("Choose a page from 1 to"), "{words}");
}

#[test]
fn the_page_list_offers_previous_only_where_there_is_a_page_before() {
    let mut runner = garden(kobo_ui::CLARA_BW_METRICS);
    for action in ["comic-controls", "comic-pages"] {
        runner.action(action_id(action));
    }
    let view = runner.app().view.as_ref().unwrap();
    let screen = view.screen();
    let layout = screen.layout_with(&view.metrics, &measured_chrome(&screen));
    assert!(
        layout.nodes.iter().any(|node| matches!(
            node.kind,
            kobo_ui::LayoutKind::Button(action, kobo_ui::ControlState::Disabled, _)
                if action == action_id("comic-thumbs-previous")
        )),
        "Previous answers on the first set"
    );
}

/// Opens the shared fixture and hands each callback to a test.
fn in_a_comic(run: impl FnOnce(&mut Context, &mut ComicView)) {
    let mut context = Context::default();
    let mut view = ComicView::open(&mut context, fixture(), "A walk in the rain").unwrap();
    run(&mut context, &mut view);
}

fn fixture() -> Vec<u8> {
    include_bytes!("../../../docs/quality/fixtures/original-pages.cbz").to_vec()
}

/// The page on the panel, worked out from nothing but the reading position.
fn from_scratch(view: &ComicView) -> Picture {
    let mut fresh = Reader::open(fixture()).unwrap();
    *fresh.memory_mut() = view.reader().memory().clone();
    fresh.render(view.target()).unwrap()
}

/// Lets up to `steps` of the wakes the view asked for arrive, as they do
/// while a page is being read. Returns how many did.
fn read_for(context: &mut Context, view: &mut ComicView, steps: usize) -> usize {
    for taken in 0..steps {
        let Some(Preparing::Decode(wake) | Preparing::Draw(wake)) =
            view.coming.as_ref().map(|coming| &coming.step)
        else {
            return taken;
        };
        let wake = *wake;
        assert!(view.woke(context, wake, &TaskOutcome::Completed(Vec::new())));
        assert!(
            !view.woke(context, wake, &TaskOutcome::Completed(Vec::new())),
            "a wake is answered once"
        );
    }
    steps
}

/// A page prepared while the one before it was read is the page a reader
/// who had just opened the comic there would be given, whichever way they
/// got to it.
#[test]
fn a_page_prepared_ahead_is_the_page_drawn_from_nothing() {
    in_a_comic(|context, view| {
        let first = from_scratch(view);
        assert_eq!(view.kept[0].1, first);
        view.reader.jump(1);
        assert_ne!(from_scratch(view), first, "pages that can be told apart");
        view.reader.jump(0);
        view.paint(context);
        // Turned to before anything was prepared, once it was decoded, and
        // once it was drawn.
        let mut seen = [false; 3];
        for (steps, forward) in [
            (2, true),
            (1, true),
            (0, false),
            (2, false),
            (0, true),
            (2, true),
            (1, false),
            (2, true),
        ] {
            view.stop_preparing(context);
            *context = Context::default();
            view.paint(context);
            let taken = read_for(context, view, steps);
            seen[taken] = true;
            assert_eq!(
                taken == 2,
                view.coming
                    .as_ref()
                    .is_some_and(|coming| matches!(coming.step, Preparing::Ready(_)))
            );
            if view.turn(context, forward) {
                assert_eq!(view.kept[0].1, from_scratch(view), "page after a turn");
            }
            assert_eq!(view.kept[0].0, view.reader.drawn(view.target()));
        }
        assert_eq!(seen, [true; 3], "every way of arriving was tried");
        view.reader.jump(0);
        view.act(context, action_id("comic-zoom-in"));
        assert_eq!(view.kept[0].1, from_scratch(view), "zoomed");
        view.act(context, action_id("comic-pan"));
        view.act(context, action_id("comic-down"));
        assert_eq!(view.kept[0].1, from_scratch(view), "moved");
        assert!(view.turn(context, true));
        assert_eq!(view.kept[0].1, from_scratch(view), "turned while zoomed");
    });
}

/// The page prepared is the one the next turn asks for, following the way
/// the reader is going, and nothing is prepared past either end.
#[test]
fn the_next_page_is_prepared_the_way_the_reader_is_going() {
    in_a_comic(|context, view| {
        let last = view.reader.comic().pages.len() - 1;
        assert!(last >= 3, "the fixture has pages to turn");
        for page in 0..last {
            *context = Context::default();
            view.stop_preparing(context);
            view.paint(context);
            let next = view.reader.drawn_after(true, view.target()).unwrap();
            assert_eq!(view.coming.as_ref().unwrap().drawn, next, "on page {page}");
            assert_eq!(read_for(context, view, 9), 2, "decoded, then drawn");
            assert_eq!(view.reader.cached_pages(), 2, "this page and the next");
            assert_eq!(view.reader.memory().page, page, "nothing was turned");
            assert!(view.turn(context, true));
        }
        assert!(view.coming.is_none(), "nothing after the last page");

        // The page before is still here, so the one before that is prepared.
        assert!(view.turn(context, false));
        let before = view.reader.drawn_after(false, view.target()).unwrap();
        assert_eq!(view.coming.as_ref().unwrap().drawn, before);

        // Sleep and a closed comic both end the wait, and a late wake is
        // somebody else's.
        let Preparing::Decode(wake) = view.coming.as_ref().unwrap().step else {
            panic!("not started yet");
        };
        assert!(view.woke(context, wake, &TaskOutcome::Cancelled));
        assert!(view.coming.is_none());
        view.paint(context);
        view.close(context);
        assert!(view.coming.is_none());
    });
}

/// Pages turned one after another keep one wake waiting between them, so the
/// application's few tasks are there for its other work.
#[test]
fn turning_quickly_gives_back_the_wake_each_page_asked_for() {
    in_a_comic(|context, view| {
        let _ = context.take_commands();
        view.stop_preparing(context);
        view.paint(context);
        while view.turn(context, true) {}
        let (mut waiting, mut cancelled) = (Vec::new(), Vec::new());
        for command in context.take_commands() {
            match command {
                kobo_sdk::Command::Spawn { task, .. } => waiting.push(task),
                kobo_sdk::Command::Cancel(task) => cancelled.push(task),
                _ => {}
            }
        }
        assert!(waiting.len() > 1, "each page asked");
        waiting.retain(|task| !cancelled.contains(task));
        assert!(waiting.len() <= 1, "still waiting: {waiting:?}");
    });
}

/// Opening at a saved place draws that page and no other, with the direction
/// and the colour already settled.
#[test]
fn opening_at_a_saved_place_draws_only_the_page_that_was_left() {
    let mut reader = Reader::open(fixture()).unwrap();
    reader.jump(2);
    let saved = reader.memory().encode(reader.comic()).unwrap();
    let mut context = Context::default();
    let view = ComicView::open_at(
        &mut context,
        fixture(),
        "A walk in the rain",
        &Opening {
            colour: true,
            right_to_left: Some(true),
            memory: Some(&saved),
        },
    )
    .unwrap();
    assert_eq!(view.reader().memory().page, 2);
    assert_eq!(view.kept.len(), 1);
    assert_eq!(view.reader().cached_pages(), 1, "one page was decoded");
    assert!(view.notice.is_none());

    let damaged = ComicView::open_at(
        &mut context,
        fixture(),
        "A walk in the rain",
        &Opening {
            memory: Some(b"{}"),
            ..Opening::default()
        },
    )
    .unwrap();
    assert_eq!(damaged.reader().memory().page, 0);
    assert!(damaged.notice.is_some(), "a lost place is still said");
}
