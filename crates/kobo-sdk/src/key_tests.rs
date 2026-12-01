//! A connected keyboard as an application meets it, and the page a writing
//! application measures for.

use crate::keyboard::Keyboard;
use crate::{
    ActionId, AppRunner, Chrome, Command, Context, Key, KeyModifiers, KeyPress, KoboApp, Node,
    Orientation, ParagraphPresentation, Screen, ScreenBuilder, TextScale, CLARA_BW_METRICS,
};

#[derive(Default)]
struct Typist {
    heard: Vec<KeyPress>,
    text: String,
}

impl KoboApp for Typist {
    fn on_start(&mut self, context: &mut Context) {
        context.listen_for_keys(true);
    }
    fn on_action(&mut self, _: &mut Context, _: ActionId) {}
    fn on_key(&mut self, context: &mut Context, press: KeyPress) {
        self.heard.push(press);
        match press.typed() {
            Some(character) => self.text.push(character),
            None if press.key == Key::Enter => self.text.push('\n'),
            None => {}
        }
        context.set_screen(ScreenBuilder::new("typist").text(self.text.clone()).build());
    }
}

#[test]
fn an_application_asks_for_keys_and_is_handed_each_one() {
    let mut runner = AppRunner::new(Typist::default());
    assert_eq!(runner.start(), [Command::ListenForKeys(true)]);
    let drawn = runner.key(KeyPress::character('a'));
    assert!(matches!(drawn.as_slice(), [Command::SetScreen(_)]));
    let shortcut = KeyPress {
        modifiers: KeyModifiers {
            command: true,
            ..KeyModifiers::NONE
        },
        ..KeyPress::character('s')
    };
    runner.key(shortcut);
    assert_eq!(runner.app().text, "a", "a shortcut is not the letter");
    assert_eq!(runner.app().heard.len(), 2, "but the application hears it");
}

#[test]
fn typing_in_a_test_presses_every_key_and_returns_everything_asked_for() {
    let mut runner = AppRunner::new(Typist::default());
    runner.start();
    let asked = runner.type_keys("Hi\nyou");
    assert_eq!(runner.app().text, "Hi\nyou");
    assert_eq!(asked.len(), 6, "one screen for each of six keys");
    assert_eq!(runner.app().heard[2], KeyPress::plain(Key::Enter));
}

#[test]
fn an_application_that_does_nothing_with_keys_ignores_them() {
    struct Quiet;
    impl KoboApp for Quiet {
        fn on_start(&mut self, _: &mut Context) {}
        fn on_action(&mut self, _: &mut Context, _: ActionId) {}
    }
    let mut runner = AppRunner::new(Quiet);
    assert!(runner.start().is_empty());
    assert!(runner.key(KeyPress::character('a')).is_empty());
}

#[test]
fn an_application_that_watches_is_told_how_the_reader_is_held() {
    #[derive(Default)]
    struct Turner {
        told: Vec<Option<Orientation>>,
    }
    impl KoboApp for Turner {
        fn on_start(&mut self, context: &mut Context) {
            context.watch_orientation(true);
        }
        fn on_action(&mut self, _: &mut Context, _: ActionId) {}
        fn on_held(&mut self, context: &mut Context, orientation: Option<Orientation>) {
            self.told.push(orientation);
            // Being told turns nothing. The application asks for the turn.
            if let Some(orientation) = orientation {
                context.set_orientation(orientation);
            }
        }
    }
    let mut runner = AppRunner::new(Turner::default());
    assert_eq!(runner.start(), [Command::WatchOrientation(true)]);
    assert!(runner.held(None).is_empty());
    assert_eq!(
        runner.held(Some(Orientation::Landscape)),
        [Command::SetOrientation(Orientation::Landscape)]
    );
    assert_eq!(runner.app().told, [None, Some(Orientation::Landscape)]);
}

const PROSE: &str = "The light came up over the water, grey and then pearl and then, all at \
                     once, gold. Nobody on the quay looked up. The gulls had the morning to \
                     themselves, and the nets lay where the night had left them.";

/// A page as a writing application draws it: prose, then whatever stands at
/// the foot, on a reading screen with its bar hidden.
fn page(paragraphs: &[(u32, String)], foot: Option<&Keyboard>, scale: Option<TextScale>) -> Screen {
    let mut screen = ScreenBuilder::new("page").top_bar("Page");
    for (_, text) in paragraphs {
        screen = screen.rich_text(text.clone(), Vec::new(), ParagraphPresentation::PLAIN);
    }
    if let Some(keyboard) = foot {
        screen = screen.keyboard(keyboard, "Enter");
    }
    screen
        .build()
        .with_reading(true)
        .with_auto_hidden_top_bar(true)
        .with_text_scale(scale)
}

#[test]
fn a_page_measured_for_writing_is_drawn_whole_with_and_without_keys_either_way_up() {
    let keyboard = Keyboard::new();
    let paragraphs = (0..40).map(|_| PROSE).collect::<Vec<_>>();
    let tagged = (0_u32..)
        .zip(&paragraphs)
        .map(|(index, text)| (index, *text))
        .collect::<Vec<_>>();
    for orientation in [Orientation::Portrait, Orientation::Landscape] {
        for keys in [false, true] {
            for scale in [None, Some(TextScale::Smallest), Some(TextScale::Largest)] {
                let context = AppRunner::new(Typist::default()).context();
                let measuring = context.measuring(orientation);
                let foot = keys.then(|| {
                    ScreenBuilder::new("page")
                        .keyboard(&keyboard, "Enter")
                        .build()
                });
                let pages = measuring.paginate_page(&tagged, foot.as_ref(), scale);
                let shape = format!("{orientation:?}, keys {keys}, {scale:?}");
                assert!(pages.len() > 2, "{shape}: {} pages", pages.len());
                let metrics = CLARA_BW_METRICS.oriented(orientation);
                for (number, paragraphs) in pages.iter().enumerate() {
                    let screen = page(paragraphs, keys.then_some(&keyboard), scale);
                    let chrome = Chrome::for_screen(&screen, false, None);
                    let report =
                        kobo_ui::with_reading_scale(scale.unwrap_or(metrics.text_scale), || {
                            screen.diagnostics(&metrics, &chrome)
                        });
                    assert!(
                        !report.has_errors(),
                        "{shape}, page {number}: {:?}",
                        report.issues
                    );
                }
                // Nothing was lost between the pages, and every piece says
                // which paragraph it came from.
                let words = pages
                    .iter()
                    .flatten()
                    .map(|(_, text)| text.split_whitespace().count())
                    .sum::<usize>();
                assert_eq!(words, 40 * PROSE.split_whitespace().count(), "{shape}");
                assert!(pages
                    .iter()
                    .flatten()
                    .all(|(tag, text)| PROSE.contains(text.as_str()) && *tag < 40));
            }
        }
    }
}

#[test]
fn a_run_longer_than_a_line_is_broken_to_fit_the_page_it_is_set_on() {
    // An address, or a key held down: nothing in it for a line to break at.
    let run = "unbroken".repeat(40);
    let text = format!("Before it. {run} After it.");
    let context = AppRunner::new(Typist::default()).context();
    for orientation in [Orientation::Portrait, Orientation::Landscape] {
        for scale in [None, Some(TextScale::Largest)] {
            let pages =
                context
                    .measuring(orientation)
                    .paginate_page(&[(0, text.as_str())], None, scale);
            let metrics = CLARA_BW_METRICS.oriented(orientation);
            for paragraphs in &pages {
                let screen = page(paragraphs, None, scale);
                let chrome = Chrome::for_screen(&screen, false, None);
                let report =
                    kobo_ui::with_reading_scale(scale.unwrap_or(metrics.text_scale), || {
                        screen.diagnostics(&metrics, &chrome)
                    });
                assert!(
                    !report.has_errors(),
                    "{orientation:?}, {scale:?}: {:?}",
                    report.issues
                );
            }
            // Every letter of it is on a page.
            let letters = pages
                .iter()
                .flatten()
                .flat_map(|(_, text)| text.chars())
                .filter(|character| !character.is_whitespace())
                .count();
            assert_eq!(letters, text.chars().filter(|c| !c.is_whitespace()).count());
        }
    }
}

#[test]
fn keys_at_the_foot_leave_the_page_less_room_and_a_turned_page_is_wider() {
    let context = AppRunner::new(Typist::default()).context();
    let tagged = [(0, PROSE)];
    let keyboard = Keyboard::new();
    let foot = ScreenBuilder::new("page")
        .keyboard(&keyboard, "Enter")
        .build();
    let long = (0..30).map(|index| (index, PROSE)).collect::<Vec<_>>();
    let bare = context.paginate_page(&long, None, None).len();
    let with_keys = context.paginate_page(&long, Some(&foot), None).len();
    assert!(
        with_keys > bare,
        "{with_keys} pages with keys, {bare} without"
    );
    // The fill that pushes the keys down is not part of what they take.
    assert!(foot
        .nodes
        .iter()
        .any(|node| matches!(node, Node::Flex { .. })));
    let upright = context.paginate_page(&tagged, None, None);
    let turned = context
        .measuring(Orientation::Landscape)
        .paginate_page(&tagged, None, None);
    assert_eq!(upright.len(), 1);
    assert_eq!(turned.len(), 1);
    // A measuring context only measures.
    let mut measuring = context.measuring(Orientation::Landscape);
    measuring.set_screen(ScreenBuilder::new("nowhere").build());
    assert_eq!(context.metrics().width, CLARA_BW_METRICS.width);
    assert_eq!(measuring.metrics().width, CLARA_BW_METRICS.height);
}
