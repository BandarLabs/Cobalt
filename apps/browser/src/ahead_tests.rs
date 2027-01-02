//! Turns that wait for nothing: screens between two quick ones are left out,
//! and the next one is there before it is asked for.

use super::drag_tests::{act, draw, picture, words};
use super::glass_tests::{glass, painted};
use super::scripted::tests::{BREAKS_OFF, WAITS};
use super::scripted_tests::Reader;
use super::*;
use kobo_sdk::Command;
use kobo_ui::PageTurns;
use std::time::Duration;

const HOME: &str = "https://example.com/";

/// What is sent for this action while so many more of the owner's wait.
fn act_with_more_waiting(reader: &mut Reader, action: ActionId, more: u32) -> Vec<Command> {
    WAITS.set(more);
    let commands = reader.runner.action(action);
    WAITS.set(0);
    commands
}
fn has_ahead(reader: &Reader) -> Option<f32> {
    glass(reader).has_ahead()
}
/// Where the next screen begins.
fn next_top(files: &[(&'static str, &str)], turns: usize) -> f32 {
    let mut reader = painted(files);
    for _ in 0..turns {
        reader.act("next-page");
    }
    glass(&reader).top()
}
/// Lets nothing be painted any more.
fn no_time(reader: &mut Reader) {
    let glass = reader.runner.app_mut().glass.as_mut().unwrap();
    glass.patience = Duration::ZERO;
}

#[test]
fn three_quick_turns_move_three_screens_and_only_the_last_is_painted() {
    let files = [(HOME, &*words())];
    let mut reader = painted(&files);
    let next = action_id(PageTurns::SCROLL_DOWN);
    let mut rest = Vec::new();
    for more in [1, 1] {
        let commands = act_with_more_waiting(&mut reader, next, more);
        assert!(picture(&commands).is_none());
        let shows = |c: &Command| matches!(c, Command::SetScreen(_));
        assert!(!commands.iter().any(shows));
        rest.extend(commands);
    }
    let last = reader.runner.action(next);
    assert!(picture(&last).is_some());
    rest.extend(last);
    let top = glass(&reader).top();
    reader.serve(rest);
    assert!((top - next_top(&files, 3)).abs() < f32::EPSILON);
    assert!((glass(&reader).top() - top).abs() < f32::EPSILON);
}

#[test]
fn a_screen_that_was_left_out_is_shown_even_if_nothing_comes_of_what_waited() {
    let mut reader = painted(&[(HOME, &words())]);
    let commands = act_with_more_waiting(&mut reader, PageTurns::dragged(300), 1);
    assert!(picture(&commands).is_none());
    assert!(reader.runner.app().owes_screen);
    let bar = |reader: &Reader| reader.screen.as_ref().unwrap().page_turns.unwrap().previous;
    let before = bar(&reader);
    reader.serve(commands);
    assert!(!reader.runner.app().owes_screen);
    assert_ne!(bar(&reader), before);
}

#[test]
fn the_next_screen_is_painted_before_it_is_turned_to_and_looks_the_same() {
    let files = [(HOME, &*words())];
    let mut reader = painted(&files);
    assert_eq!(has_ahead(&reader), Some(next_top(&files, 1)));
    let mut other = painted(&files);
    other.runner.app().glass.as_ref().unwrap().drop_ahead();
    no_time(&mut reader);
    let painted_before = picture(&reader.runner.action(action_id("next-page")));
    let painted_now = picture(&other.runner.action(action_id("next-page")));
    assert!(painted_before.is_some(), "there was no time to paint it");
    assert!(painted_before == painted_now);
}

#[test]
fn only_one_screen_is_kept_and_it_is_the_one_that_lies_on_the_way() {
    let files = [(HOME, &*words())];
    let mut reader = painted(&files);
    for turns in 1..4 {
        reader.act("next-page");
        assert_eq!(has_ahead(&reader), Some(next_top(&files, turns + 1)));
    }
    reader.act("previous-page");
    assert_eq!(has_ahead(&reader), Some(next_top(&files, 1)));
    // From anywhere in the page, too.
    draw(&mut reader, 251);
    let next = has_ahead(&reader).expect("there is more below");
    no_time(&mut reader);
    let commands = reader.runner.action(action_id("next-page"));
    assert!(picture(&commands).is_some());
    assert!((glass(&reader).top() - next).abs() < f32::EPSILON);
}

#[test]
fn a_page_that_went_on_changing_shows_nothing_that_was_painted_before() {
    let page = format!(
        "<!doctype html><button id=b>Go</button>{}<script>
         b.onclick = () => document.body.style.background = 'rgb(0, 0, 0)'</script>",
        words()
    );
    let mut reader = painted(&[(HOME, &page)]);
    let button = glass(&reader).scene().targets[0].node;
    assert!(has_ahead(&reader).is_some());
    let commands = reader.runner.action(glass::target_action(button));
    reader.serve(commands);
    let commands = reader.runner.action(action_id("next-page"));
    let dots = picture(&commands).expect("the next screen");
    assert_eq!(dots.last(), Some(&0));
    reader.serve(commands);
    // Enlarged, all of it is another page.
    let before = has_ahead(&reader);
    reader.act("zoom-more");
    reader.wait();
    assert_ne!(has_ahead(&reader), before);
}

#[test]
fn nothing_is_painted_ahead_when_memory_is_short_and_what_was_is_let_go() {
    let mut reader = painted(&[(HOME, &words())]);
    assert!(has_ahead(&reader).is_some());
    room::LEFT.set(Some(30 << 20));
    std::thread::sleep(Duration::from_millis(20));
    draw(&mut reader, 0);
    act(&mut reader, PageTurns::dragged(200));
    assert_eq!(has_ahead(&reader), None);
    reader.wait();
    assert_eq!(has_ahead(&reader), None);
    room::LEFT.set(None);
    reader.act("next-page");
    assert!(has_ahead(&reader).is_some());
}

#[test]
fn whoever_touches_the_glass_does_not_wait_for_a_screen_nobody_has_asked_for() {
    let mut reader = painted(&[(HOME, &words())]);
    let commands = reader.runner.action(action_id("next-page"));
    // By the time it would be painted somebody waits.
    WAITS.set(1000);
    reader.serve(commands);
    WAITS.set(0);
    assert_eq!(has_ahead(&reader), None);
    // It is not given up for good.
    reader.act("next-page");
    assert!(has_ahead(&reader).is_some());
}

/// A photograph, small enough for a test.
const PHOTO: &[u8] = include_bytes!("../tests/images/baseline.jpg");
const FILES: [&str; 2] = ["https://example.com/one.jpg", "https://example.com/two.jpg"];

/// Two pictures with so many lines before each of them.
fn with_pictures(lines: [usize; 2], late: Option<&'static str>) -> Reader {
    let [one, two] = lines.map(|n| "<p>Some words to read</p>".repeat(n));
    let page = format!(
        "<!doctype html><title>-</title>{one}<img loading=lazy src=/one.jpg width=100 height=100>
         {two}<img loading=lazy src=/two.jpg width=100 height=100>{one}{one}"
    );
    let mut reader = Reader::with_shelf(&[(HOME, &page)]);
    for name in FILES {
        reader.files.push((name, PHOTO.to_vec()));
    }
    reader.runner.app_mut().plain = false;
    reader.late = late;
    reader.open(HOME);
    reader
}
/// How many pictures the page is put together with.
fn pictures(reader: &Reader) -> usize {
    glass(reader).scene().pictures.len()
}

#[test]
fn a_picture_on_the_next_screen_is_on_it_when_it_was_painted_ahead() {
    let (mut reader, mut other) = (with_pictures([20, 20], None), with_pictures([20, 20], None));
    for turn in 0..2 {
        assert!(has_ahead(&reader).is_some(), "{turn}");
        glass(&other).drop_ahead();
        let commands = reader.runner.action(action_id("next-page"));
        let now = other.runner.action(action_id("next-page"));
        let (ahead, own) = (picture(&commands).unwrap(), picture(&now).unwrap());
        assert!(ahead == own, "{turn}");
        reader.serve(commands);
        other.serve(now);
    }
    // The pictures are on those screens, or this would say nothing.
    let glass = glass(&reader);
    assert!(glass.scene().targets.is_empty() && glass.top() > 900.0);
    assert_eq!(pictures(&reader), 2);
}

/// A page with two pictures further down that it has just sent for, as it was
/// turned, and of which the first has come.
fn turned_to_pictures() -> Reader {
    let mut reader = with_pictures([60, 0], Some(FILES[1]));
    assert!(!reader.asked.contains(&FILES[0].to_owned()));
    reader.act("next-page");
    assert!(reader.asked.contains(&FILES[0].to_owned()));
    reader
}

#[test]
fn a_page_is_not_put_together_for_pictures_further_down_while_somebody_waits() {
    let mut reader = turned_to_pictures();
    // From here on it is called back only when the test says so.
    reader.interrupts = true;
    WAITS.set(1000);
    reader.come();
    assert_eq!(pictures(&reader), 0);
    WAITS.set(0);
    reader.interrupts = false;
    reader.wait();
    assert_eq!(pictures(&reader), 2);
    assert!(has_ahead(&reader).is_some());
}

#[test]
fn pictures_are_not_lost_when_somebody_breaks_off_putting_them_in() {
    let mut reader = turned_to_pictures();
    BREAKS_OFF.set(3);
    reader.send_late();
    reader.wait();
    assert_eq!(BREAKS_OFF.get(), 0);
    assert_eq!(pictures(&reader), 2);
}
