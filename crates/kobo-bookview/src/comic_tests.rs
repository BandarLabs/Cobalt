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
                "comic-more",
                "comic-details",
                "comic-read",
                "comic-settings",
                "comic-save-retry",
                "comic-tab-1",
                "comic-pan",
                "comic-up",
                "comic-down",
                "comic-read",
                "comic-controls",
                "comic-pages",
                "comic-thumbs-next",
                "comic-page-0",
                "comic-controls",
                "comic-jump",
                "comic-digit-4",
                "comic-go",
                "comic-rotate",
                "comic-settings",
                "comic-tab-0",
                "comic-controls",
                "comic-previous",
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
                // The menu is the middle of the page, a gesture rather than a
                // control, as in the stock reader.
                if action != "comic-controls" {
                    let rect = layout
                        .rect_of_action(action_id(action))
                        .unwrap_or_else(|| panic!("{} {scale:?}: {action} is missing", profile.id));
                    assert_eq!(
                        layout.hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
                        Some(action_id(action)),
                        "{} {scale:?}: {action} is unreachable",
                        profile.id
                    );
                }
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

    for opener in ["comic-controls", "comic-options", "comic-progress"] {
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
    runner.action(action_id("comic-settings"));
    runner.action(action_id("comic-tab-1"));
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
    // Every other setting on the layout tab is a choice like the fit: the
    // commands left are moving the page and turning it.
    assert_eq!(buttons, 2, "move and rotate besides the way back");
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
            "comic-settings",
            "comic-tab-1",
            "comic-rotate",
            "comic-settings",
            "comic-tab-1",
        ] {
            runner.action(action_id(action));
        }
        let view = runner.app().view.as_ref().unwrap();
        assert!(view.metrics.width > view.metrics.height);
        assert!(serious(view).is_empty(), "{scale:?}: {:?}", serious(view));
        let screen = view.screen();
        let layout = screen.layout_with(&view.metrics, &measured_chrome(&screen));
        for name in ["comic-pan", "comic-rotate", "comic-read"] {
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

#[test]
fn a_change_to_the_look_is_kept_in_the_profile_and_a_profile_brings_its_own() {
    let mut runner = garden(kobo_ui::CLARA_BW_METRICS);
    for action in ["comic-controls", "comic-tab-1", "comic-rtl"] {
        runner.action(action_id(action));
    }
    let view = runner.app_mut().view.as_mut().unwrap();
    let kept = view.take_profiles().expect("the change was kept");
    assert!(kept.looks[kept.active].right_to_left);
    assert!(view.take_profiles().is_none(), "kept once");
    // Webtoon reads left to right, fitted to the width.
    runner.action(action_id("comic-tab-2"));
    runner.action(action_id("comic-profile-2"));
    let view = runner.app().view.as_ref().unwrap();
    assert!(!view.reader.memory().right_to_left);
    assert_eq!(view.reader.memory().viewport.fit, Fit::Width);
    assert!(serious(view).is_empty());
}

#[test]
fn on_a_colour_panel_grey_pages_are_smoothed_unless_asked_for_sharp() {
    for scale in kobo_ui::TextScale::STEPS {
        let metrics = DisplayMetrics {
            width: 1264,
            height: 1680,
            pixels_per_inch: 300,
            text_scale: scale,
        };
        let mut runner = garden(metrics);
        runner
            .app_mut()
            .view
            .as_mut()
            .unwrap()
            .reader
            .set_colour(true);
        for action in ["comic-settings", "comic-tab-1"] {
            runner.action(action_id(action));
        }
        let view = runner.app().view.as_ref().unwrap();
        assert!(format!("{:?}", view.screen()).contains("Smooth tones"));
        assert!(serious(view).is_empty(), "{scale:?}: {:?}", serious(view));
        assert!(view.reader.memory().smooth);
        runner.action(action_id("comic-sharp"));
        let view = runner.app_mut().view.as_mut().unwrap();
        assert!(!view.reader.memory().smooth);
        let kept = view.take_profiles().expect("kept");
        assert!(!kept.look().smooth);
    }
}

#[test]
fn the_header_and_footer_say_where_the_comic_is_and_fit_at_every_size() {
    let captions = |view: &ComicView| {
        view.screen()
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_ui::Node::Caption { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for scale in kobo_ui::TextScale::STEPS {
        let metrics = DisplayMetrics {
            text_scale: scale,
            ..kobo_ui::CLARA_BW_METRICS
        };
        let mut runner = garden(metrics);
        let view = runner.app_mut().view.as_mut().unwrap();
        // A comic kept before there was a header, with the bar and the page.
        view.reader.memory_mut().foot = 3;
        assert_eq!(
            view.progress(),
            Progress {
                foot: Measure::Pages,
                bar: true,
                ..Progress::NOTHING
            }
        );
        for action in [
            "comic-controls",
            "comic-tab-0",
            "comic-progress",
            "comic-head-percent",
            "comic-foot-time",
            "comic-read",
        ] {
            runner.action(action_id(action));
        }
        let view = runner.app().view.as_ref().unwrap();
        let said = captions(view);
        assert_eq!(said.len(), 2, "{scale:?}: {said:?}");
        assert!(said[0].ends_with('%'), "{scale:?}: {said:?}");
        assert!(
            said[1].ends_with("Timing your reading\u{2026}"),
            "{scale:?}: {said:?}"
        );
        assert!(serious(view).is_empty(), "{scale:?}: {:?}", serious(view));
        // A tap on the foot steps the footer on.
        runner.action(action_id("comic-foot"));
        let view = runner.app().view.as_ref().unwrap();
        assert_eq!(view.progress().foot, Measure::Pages);
        assert!(serious(view).is_empty(), "{scale:?}: {:?}", serious(view));
    }
}

#[test]
fn the_reading_progress_fits_and_reaches_the_header_and_footer_on_every_reader() {
    for profile in kobo_profile::SUPPORTED_PROFILES {
        for scale in [kobo_ui::TextScale::Default, kobo_ui::TextScale::ExtraLarge] {
            let metrics = DisplayMetrics::for_panel(
                i32::try_from(profile.width).unwrap(),
                i32::try_from(profile.height).unwrap(),
                i32::from(profile.pixels_per_inch),
                scale,
            );
            kobo_text::install(metrics).unwrap();
            let mut runner = AppRunner::with_metrics(App::default(), metrics);
            runner.start();
            for action in [
                "comic-controls",
                "comic-tab-0",
                "comic-progress",
                "comic-head-shown",
            ] {
                runner.action(action_id(action));
            }
            let view = runner.app().view.as_ref().unwrap();
            assert_eq!(view.progress().head, Measure::Pages);
            let screen = view.screen();
            let chrome = kobo_ui::Chrome::for_screen(&screen, false, None);
            let serious: Vec<_> = screen
                .diagnostics(&view.metrics, &chrome)
                .issues
                .into_iter()
                .filter(|issue| issue.severity == kobo_ui::DiagnosticSeverity::Error)
                .collect();
            assert!(serious.is_empty(), "{} {scale:?}: {serious:?}", profile.id);
            let layout = screen.layout_with(&view.metrics, &chrome);
            for action in [
                "comic-head-shown",
                "comic-head-time",
                "comic-head-clock",
                "comic-foot-off",
                "comic-progress-bar",
            ] {
                let rect = layout
                    .rect_of_action(action_id(action))
                    .unwrap_or_else(|| panic!("{} {scale:?}: {action} is missing", profile.id));
                assert_eq!(
                    layout.hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
                    Some(action_id(action)),
                    "{} {scale:?}: {action} is unreachable",
                    profile.id
                );
            }
        }
    }
}
