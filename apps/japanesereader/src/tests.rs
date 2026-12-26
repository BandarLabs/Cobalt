//! The app as a whole: opening, reading, looking up and coming back.

use super::*;
use crate::faces::MINCHO;
use crate::kanji::is_kanji;
use crate::saved::SIZES;
use crate::stories::Bundled;
use kobo_gloss::show::{all_drawn, left_to_the_runtime};
use kobo_gloss::Faces;
use kobo_sdk::{DisplayMetrics, PictureLink, CLARA_BW_METRICS};
use kobo_ui::TextScale;

/// The two panels an app has to suit: a six inch one at 300 pixels to the
/// inch, and the small one at 212.
pub fn panels() -> [DisplayMetrics; 2] {
    [
        CLARA_BW_METRICS,
        DisplayMetrics {
            width: 758,
            height: 1024,
            pixels_per_inch: 212,
            text_scale: TextScale::Default,
        },
    ]
}

/// The day the tests run on.
pub const TODAY: i64 = 20_800;

/// The app on a given day, with its two records as the store gives them.
pub fn opened_on(
    metrics: DisplayMetrics,
    day: i64,
    places: Option<Vec<u8>>,
    learned: Option<Vec<u8>>,
) -> AppRunner<Reader> {
    let mut reader = Reader::default();
    reader.study.fixed_day = Some(day);
    let mut runner = AppRunner::with_metrics(reader, metrics);
    runner.start();
    for (key, value) in [(saved::KEY, places), (learned::KEY, learned)] {
        runner.store_result(StoreResult::Loaded {
            key: key.to_owned(),
            value,
        });
    }
    runner
}

fn opened(metrics: DisplayMetrics, places: Option<Vec<u8>>) -> AppRunner<Reader> {
    opened_on(metrics, TODAY, places, None)
}

pub fn shown(runner: &mut AppRunner<Reader>) -> Screen {
    let mut context = runner.context();
    let app = runner.app_mut();
    app.refresh(&mut context);
    let screen = app.screen(&mut context);
    assert_eq!(
        left_to_the_runtime(&screen),
        "",
        "drawn with Chinese shapes"
    );
    screen
}

/// Every page of what is open, each checked to be drawn whole.
pub fn pages(runner: &mut AppRunner<Reader>, metrics: &DisplayMetrics, what: &str) -> usize {
    let mut last = None;
    for count in 0..40 {
        let screen = shown(runner);
        assert!(all_drawn(&screen, metrics), "{what}, page {count}");
        if last.as_ref() == Some(&screen) {
            return count;
        }
        last = Some(screen);
        runner.page_turn(true);
    }
    panic!("{what} has no last page");
}

/// The story on the screen.
fn story(runner: &AppRunner<Reader>) -> &Open {
    match runner.app().trail.last().map(|over| &over.layer) {
        Some(Layer::Story(open)) => open,
        _ => panic!("no story is on the screen"),
    }
}

fn entry(runner: &AppRunner<Reader>) -> &Shown {
    match runner.app().trail.last().map(|over| &over.layer) {
        Some(Layer::Entry(shown)) => shown,
        _ => panic!("no entry is on the screen"),
    }
}

/// The kanji whose page is on the screen.
pub fn kanji(runner: &AppRunner<Reader>) -> Option<char> {
    match runner.app().trail.last().map(|over| &over.layer) {
        Some(Layer::Kanji(at)) => Some(runner.app().study.book.kanji[*at].letter),
        _ => None,
    }
}

fn links(screen: &Screen) -> Vec<Vec<PictureLink>> {
    screen
        .nodes
        .iter()
        .filter_map(|node| match node {
            Node::Picture { links, .. } => Some(links.clone()),
            _ => None,
        })
        .collect()
}

fn pictures_sent(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|command| matches!(command, Command::PutPicture { .. }))
        .count()
}

/// The first word of the open page.
fn first_word(runner: &AppRunner<Reader>) -> (usize, usize) {
    let open = story(runner);
    open.leaf.words(&open.paragraphs)[0]
}

fn word_action((paragraph, word): (usize, usize)) -> ActionId {
    action_id(&format!("word-{paragraph}-{word}"))
}

#[test]
fn every_letter_the_app_draws_is_in_its_typeface() {
    let japanese = Faces::new(&[MINCHO, kobo_text::SERIF_FONT]).expect("the faces");
    let roman = Faces::new(&[kobo_text::SERIF_FONT]).expect("the faces");
    let missing = |faces: &Faces, text: &str| {
        text.chars()
            .find(|letter| !letter.is_whitespace() && !faces.holds(*letter))
    };
    for story in &STORIES {
        let card = story.card();
        assert_eq!(missing(&japanese, &card.title.text), None, "{}", story.id);
        assert_eq!(missing(&roman, card.english), None);
        assert_eq!(missing(&roman, card.author), None);
        for line in &card.sources {
            assert_eq!(missing(&japanese, line), None, "{line}");
        }
        for paragraph in story.paragraphs() {
            assert_eq!(missing(&japanese, &paragraph.text), None, "{}", story.id);
            for ruby in &paragraph.ruby {
                assert_eq!(missing(&japanese, &ruby.reading), None);
            }
        }
    }
    let dictionary = Dictionary::default();
    for number in 0..u32::try_from(dictionary.count()).expect("a small number") {
        let entry = dictionary.entry(number).expect("an entry");
        assert_eq!(missing(&japanese, entry.head), None, "{}", entry.head);
        assert_eq!(missing(&japanese, &entry.beside()), None, "{}", entry.head);
        for sense in &entry.senses {
            assert_eq!(missing(&roman, sense.meaning), None, "{}", sense.meaning);
        }
    }
    let forms = (0..kobo_gloss::UPRIGHT.chars().count())
        .filter_map(|at| char::from_u32(0xe000 + u32::try_from(at).ok()?));
    for form in forms {
        assert!(japanese.holds(form), "{:x}", u32::from(form));
    }
}

#[test]
fn every_screen_is_drawn_whole_on_both_panels_and_at_every_size() {
    for panel in panels() {
        for text_scale in [TextScale::Smallest, TextScale::Default, TextScale::Huge] {
            let metrics = DisplayMetrics {
                text_scale,
                ..panel
            };
            let mut runner = opened(metrics, None);
            let list = shown(&mut runner);
            assert!(all_drawn(&list, &metrics), "the list at {text_scale:?}");
            runner.action(action_id("sources"));
            pages(&mut runner, &metrics, "the sources");
            runner.action(ActionId::BACK);
            runner.action(action_id("story-0"));
            for down in [false, true] {
                for size in SIZES {
                    runner.app_mut().saved.down = down;
                    runner.app_mut().saved.size = size;
                    let context = runner.context();
                    runner.app_mut().set_type(&context);
                    let screen = shown(&mut runner);
                    assert!(
                        all_drawn(&screen, &metrics),
                        "a page at {size}, down {down}, {text_scale:?}"
                    );
                }
            }
            runner.action(action_id("origin"));
            let screen = shown(&mut runner);
            assert!(all_drawn(&screen, &metrics), "the origin at {text_scale:?}");
        }
    }
}

#[test]
fn a_tap_on_a_word_costs_two_pictures_and_a_second_tap_closes_its_entry() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    let all = pictures_sent(&runner.action(action_id("story-0")));
    assert!(all > 2);
    let word = first_word(&runner);
    let commands = runner.action(word_action(word));
    assert_eq!(pictures_sent(&commands), 2);
    assert_eq!(story(&runner).chosen, Some(word));
    let commands = runner.action(word_action(word));
    assert_eq!(pictures_sent(&commands), 2);
    assert_eq!(story(&runner).chosen, None);
}

#[test]
fn the_entry_on_the_page_opens_the_whole_entry_and_back_returns_a_step_at_a_time() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    runner.action(action_id("story-0"));
    let word = first_word(&runner);
    runner.action(word_action(word));
    let screen = shown(&mut runner);
    let card = links(&screen)
        .last()
        .and_then(|links| links.last().copied());
    runner.action(card.expect("the entry").action);
    entry(&runner);
    let screen = shown(&mut runner);
    assert!(all_drawn(&screen, &CLARA_BW_METRICS));
    runner.action(ActionId::BACK);
    assert_eq!(story(&runner).chosen, Some(word));
    runner.action(ActionId::BACK);
    assert_eq!(story(&runner).chosen, None);
    runner.action(ActionId::BACK);
    assert!(runner.app().trail.is_empty());
}

#[test]
fn every_entry_is_drawn_whole_with_its_parts_and_each_part_opens() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    runner.action(action_id("story-0"));
    let long = STORIES
        .iter()
        .flat_map(Bundled::paragraphs)
        .flat_map(|paragraph| paragraph.words)
        .filter(|word| !word.in_parts && word.entries.len() > 2)
        .take(12);
    for word in long {
        runner.app_mut().put_over(Layer::Entry(Shown {
            entry: word.entries[0],
            parts: word.entries[1..].to_vec(),
        }));
        pages(&mut runner, &CLARA_BW_METRICS, "an entry");
        runner.action(action_id("piece-1"));
        assert_eq!(entry(&runner).entry, word.entries[2]);
        runner.action(ActionId::BACK);
        assert_eq!(entry(&runner).entry, word.entries[0]);
        runner.action(ActionId::BACK);
    }
}

#[test]
fn a_story_opens_again_on_the_page_it_was_left_at() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    runner.action(action_id("story-2"));
    for _ in 0..3 {
        runner.page_turn(true);
    }
    let place = story(&runner).book.place(3);
    let saved = runner.app().saved.encode();
    let again = opened(CLARA_BW_METRICS, Some(saved));
    let open = story(&again);
    assert_eq!(open.page, 3);
    assert_eq!(open.book.place(open.page), place);
}

#[test]
fn trying_a_larger_size_and_going_back_loses_no_place() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    runner.action(action_id("story-2"));
    for _ in 0..4 {
        runner.action(action_id("next"));
    }
    let place = runner.app().saved.place("gon").cloned();
    runner.action(action_id("menu"));
    for _ in 0..5 {
        runner.action(action_id("larger"));
    }
    for name in ["readings", "down", "readings", "across"] {
        runner.action(action_id(name));
    }
    for _ in 0..5 {
        runner.action(action_id("smaller"));
    }
    for _ in 0..2 {
        runner.action(action_id("larger"));
    }
    assert_eq!(runner.app().saved.size, 100);
    assert_eq!(runner.app().saved.place("gon").cloned(), place);
    assert_eq!(story(&runner).page, 4);
}

#[test]
fn the_first_and_last_pages_do_not_turn_further() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    runner.action(action_id("story-1"));
    assert!(runner.page_turn(false).is_empty());
    let pages = story(&runner).book.pages();
    for _ in 1..pages {
        assert!(!runner.page_turn(true).is_empty());
    }
    assert!(runner.page_turn(true).is_empty());
    assert_eq!(
        runner
            .app()
            .saved
            .place("yamanashi")
            .map(|place| place.read),
        Some(100)
    );
}

#[test]
fn a_place_past_the_end_of_a_story_opens_its_last_page() {
    let damaged = b"open\tkumo\nplace\tkumo\t999999\t999999\t40\n".to_vec();
    let runner = opened(CLARA_BW_METRICS, Some(damaged));
    let open = story(&runner);
    assert_eq!(open.page + 1, open.book.pages());
}

/// Opens the entry of the first word of a story that has a kanji taught here,
/// and returns the word, the page it is on and the kanji.
fn entry_with_a_kanji(runner: &mut AppRunner<Reader>) -> (open::Spot, usize, usize) {
    for _ in 0..9 {
        let open = story(runner);
        let page = open.page;
        for spot in open.leaf.words(&open.paragraphs) {
            let word = &open.paragraphs[spot.0].words[spot.1];
            if word.in_parts {
                continue;
            }
            let entry = runner.app().dictionary.entry(word.entries[0]);
            let head = entry.expect("an entry").head;
            let taught = head
                .chars()
                .find_map(|letter| runner.app().study.book.place(letter));
            if let Some(at) = taught {
                runner.action(word_action(spot));
                runner.action(action_id("card-0"));
                return (spot, page, at);
            }
        }
        runner.page_turn(true);
    }
    panic!("no such word in nine pages");
}

#[test]
fn a_kanji_of_a_word_opens_from_its_entry_and_back_returns_to_the_word_in_the_story() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    runner.action(action_id("story-0"));
    runner.page_turn(true);
    let (word, page, at) = entry_with_a_kanji(&mut runner);
    let name = action_id(&format!("kanji-{at}"));
    let screen = shown(&mut runner);
    let tapped = links(&screen)
        .iter()
        .flatten()
        .filter(|link| link.action == name)
        .count();
    assert_eq!(tapped, 2, "on the word itself and under it");
    runner.action(name);
    assert_eq!(
        kanji(&runner),
        Some(runner.app().study.book.kanji[at].letter)
    );
    pages(&mut runner, &CLARA_BW_METRICS, "a kanji");
    runner.action(ActionId::BACK);
    entry(&runner);
    let commands = runner.action(ActionId::BACK);
    let open = story(&runner);
    assert_eq!((open.page, open.chosen), (page, Some(word)));
    // The runtime may have let go of the pictures of the page by now, so all
    // of them are sent, each once.
    assert_eq!(pictures_sent(&commands), open.pictures.len());
    assert!(open.pictures.iter().all(Option::is_some));
}

#[test]
fn a_kanji_that_is_not_taught_is_shown_in_the_entry_and_leads_nowhere() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    let dictionary = Dictionary::default();
    let spider = (0..u32::try_from(dictionary.count()).expect("a small number"))
        .find(|number| {
            dictionary
                .entry(*number)
                .is_some_and(|entry| entry.head.starts_with('蜘') || entry.kanji.starts_with('蜘'))
        })
        .expect("the spider of a story");
    runner.app_mut().put_over(Layer::Entry(Shown {
        entry: spider,
        parts: Vec::new(),
    }));
    let screen = shown(&mut runner);
    assert!(all_drawn(&screen, &CLARA_BW_METRICS));
    assert!(links(&screen).iter().all(Vec::is_empty));
}

#[test]
fn every_kanji_of_a_headword_is_either_taught_or_said_not_to_be() {
    let dictionary = Dictionary::default();
    let book = kanji::data::Book::default();
    for kanji in &book.kanji {
        assert!(is_kanji(kanji.letter), "{}", kanji.letter);
    }
    let heads = (0..u32::try_from(dictionary.count()).expect("a small number"))
        .filter_map(|number| dictionary.entry(number));
    for letter in heads.flat_map(|entry| entry.head.chars()) {
        let kana = matches!(letter, '\u{3040}'..='\u{30ff}' | '々' | '〆' | '〇');
        assert!(is_kanji(letter) || kana || letter.is_ascii(), "{letter}");
    }
}

#[test]
fn a_story_opened_from_a_kanji_shows_the_word_and_leaves_the_place_kept_in_it() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    runner.action(action_id("story-2"));
    for _ in 0..5 {
        runner.page_turn(true);
    }
    runner.action(ActionId::BACK);
    let kept = runner.app().saved.clone();
    runner.action(action_id("tab-kanji"));
    // The hand is in every one of the first stories.
    let hand = runner.app().study.book.place('手').expect("a common kanji");
    runner.action(action_id(&format!("kanji-{hand}")));
    runner.action(action_id("met-2"));
    let open = story(&runner);
    let (paragraph, word) = open.chosen.expect("the word");
    let text = &open.paragraphs[paragraph];
    assert!(text.word(&text.words[word]).contains('手'));
    assert!(open
        .leaf
        .words(&open.paragraphs)
        .contains(&(paragraph, word)));
    let screen = shown(&mut runner);
    assert!(all_drawn(&screen, &CLARA_BW_METRICS));
    let card = action_id("card-0");
    assert!(links(&screen)
        .iter()
        .flatten()
        .any(|link| link.action == card));
    runner.page_turn(true);
    assert_eq!(runner.app().saved.place("gon"), kept.place("gon"));
    assert_eq!(runner.app().saved.open, None);
    runner.action(ActionId::BACK);
    assert_eq!(kanji(&runner), Some('手'));
    // One step back leaves a story opened to show a word.
    runner.action(action_id("met-2"));
    runner.action(ActionId::BACK);
    assert_eq!(kanji(&runner), Some('手'));
}

#[test]
fn a_visited_story_can_be_read_on_from_where_it_was_opened() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    runner.action(action_id("story-0"));
    let (_, _, at) = entry_with_a_kanji(&mut runner);
    runner.action(action_id(&format!("kanji-{at}")));
    let letter = kanji(&runner).expect("the kanji");
    let met = stories::met(letter, &Dictionary::default());
    let other = met
        .iter()
        .find(|met| met.story != 0)
        .expect("another story");
    let id = STORIES[other.story].id;
    runner.action(action_id(&format!("met-{}", other.story)));
    assert_eq!(runner.app().saved.open.as_deref(), Some("tebukuro"));
    runner.action(action_id("menu"));
    let screen = shown(&mut runner);
    assert!(all_drawn(&screen, &CLARA_BW_METRICS));
    runner.action(action_id("read-on"));
    assert_eq!(runner.app().saved.open.as_deref(), Some(id));
    assert!(runner.app().saved.place(id).is_some());
    // Closed here, it opens here. Left, the first story is being read again.
    let again = opened(CLARA_BW_METRICS, Some(runner.app().saved.encode()));
    assert_eq!(story(&again).index, other.story);
    runner.app_mut().story_mut().expect("the story").chosen = None;
    runner.action(ActionId::BACK);
    assert_eq!(kanji(&runner), Some(letter));
    assert_eq!(runner.app().saved.open.as_deref(), Some("tebukuro"));
}

#[test]
fn going_round_from_story_to_kanji_never_piles_up_without_end() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    runner.action(action_id("story-0"));
    let hand = runner.app().study.book.place('手').expect("a common kanji");
    for _ in 0..20 {
        runner.app_mut().put_over(Layer::Kanji(hand));
        runner.action(action_id("met-0"));
    }
    assert_eq!(runner.app().trail.len(), DEEPEST);
    for _ in 1..DEEPEST {
        runner.action(ActionId::BACK);
    }
    assert_eq!(story(&runner).index, 0);
}

#[test]
fn the_first_screen_after_a_break_is_the_one_that_was_left() {
    let mut runner = opened(CLARA_BW_METRICS, None);
    assert_eq!(runner.app().saved.tab, Tab::Stories);
    runner.action(action_id("tab-learn"));
    runner.action(action_id("study"));
    let places = runner.app().saved.encode();
    let learned = runner.app().study.saved.encode();
    let mut again = opened_on(
        CLARA_BW_METRICS,
        TODAY,
        Some(places.clone()),
        Some(learned.clone()),
    );
    assert!(again.app().study.saved.studying);
    again.action(ActionId::BACK);
    assert!(!again.app().study.saved.studying);
    assert_eq!(again.app().saved.tab, Tab::Learn);
}

#[test]
fn a_record_that_cannot_be_read_is_never_written_over_and_the_other_is_still_kept() {
    for (lost, fine) in [(saved::KEY, learned::KEY), (learned::KEY, saved::KEY)] {
        let mut runner = AppRunner::with_metrics(Reader::default(), CLARA_BW_METRICS);
        runner.start();
        for key in [saved::KEY, learned::KEY] {
            assert!(!runner.app().loaded());
            runner.store_result(if key == lost {
                StoreResult::Denied(StoreError::Unwritable)
            } else {
                StoreResult::Loaded {
                    key: key.to_owned(),
                    value: None,
                }
            });
        }
        let screen = shown(&mut runner);
        assert!(all_drawn(&screen, &CLARA_BW_METRICS));
        assert!(format!("{screen:?}").contains("could not be read"));
        let mut written = Vec::new();
        for name in ["story-0", "next"] {
            written.extend(runner.action(action_id(name)));
        }
        runner.action(ActionId::BACK);
        for name in ["tab-learn", "study", "met"] {
            written.extend(runner.action(action_id(name)));
        }
        let written = format!(
            "{:?}",
            written
                .iter()
                .filter(|command| matches!(command, Command::Store(..)))
                .collect::<Vec<_>>()
        );
        assert!(!written.contains(&format!("key: {lost:?}")), "{written}");
        assert!(written.contains(&format!("key: {fine:?}")), "{written}");
    }
}
