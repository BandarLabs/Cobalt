//! Pages drawn along by a finger, as an owner does it and as an older Cobalt,
//! which knows of no such thing, leaves it.

use super::glass_tests::{finger, glass, painted, tap};
use super::scripted_tests::Reader;
use super::*;
use kobo_paint::scene::TargetKind;
use kobo_sdk::Command;
use kobo_ui::PageTurns;

const HOME: &str = "https://example.com/";

/// Dots to a CSS pixel on the reader of these tests.
const DOTS: f32 = 2.0;

pub(super) fn act(reader: &mut Reader, action: ActionId) {
    let commands = reader.runner.action(action);
    reader.serve(commands);
}
pub(super) fn draw(reader: &mut Reader, dots: i32) {
    act(reader, PageTurns::dragged(dots));
}
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn slide(reader: &mut Reader, fraction: f32) {
    let step = (fraction * f32::from(u16::MAX)) as u32;
    act(reader, ActionId(0x7ffc_0000 + step));
}
fn is_at(reader: &Reader, dots: f32) -> bool {
    (glass(reader).top() * DOTS - dots).abs() < 0.6
}
/// The dots of the page that these commands send.
pub(super) fn picture(commands: &[Command]) -> Option<Vec<u8>> {
    commands.iter().rev().find_map(|command| match command {
        Command::PutPicture { handle, pixels, .. } if *handle == page_mode::HANDLE => {
            Some(pixels.clone())
        }
        _ => None,
    })
}
pub(super) fn words() -> String {
    let words = (0..200).map(|n| format!("<p>Paragraph {n} has some words to read</p>"));
    words.collect::<Vec<_>>().concat()
}

#[test]
fn a_page_drawn_by_a_seventh_of_the_panel_moves_by_that_and_not_by_a_screen() {
    let mut reader = painted(&[(HOME, &words())]);
    let screen = reader.screen.as_ref().expect("a page");
    assert!(screen.follows_a_drag());
    draw(&mut reader, 217);
    assert!(is_at(&reader, 217.0), "{}", glass(&reader).top());
    draw(&mut reader, 100);
    assert!(is_at(&reader, 317.0));
    draw(&mut reader, -400);
    assert!(is_at(&reader, 0.0));
    draw(&mut reader, 30_000);
    let end = glass(&reader).scene().size[1];
    assert!((glass(&reader).bottom() - end).abs() < 0.6);
    draw(&mut reader, 300);
    assert!((glass(&reader).bottom() - end).abs() < 0.6);
}

#[test]
fn a_drawn_page_shows_the_same_dots_so_much_higher() {
    let mut reader = painted(&[(HOME, &words())]);
    // Away from the top first, where nothing stays on the glass.
    draw(&mut reader, 501);
    let before = reader.runner.action(PageTurns::dragged(100));
    let old = picture(&before).expect("it has moved");
    reader.serve(before);
    let after = reader.runner.action(PageTurns::dragged(217));
    let new = picture(&after).expect("it has moved");
    reader.serve(after);
    let wide = usize::try_from(kobo_ui::CLARA_BW_METRICS.width).unwrap();
    let kept = old.len() - 217 * wide;
    assert!(old[217 * wide..] == new[..kept]);
}

#[test]
fn page_buttons_and_flicks_still_turn_a_whole_screen_from_wherever_the_page_lies() {
    let mut reader = painted(&[(HOME, &words())]);
    let screen = glass(&reader).bottom();
    draw(&mut reader, 217);
    for name in ["next-page", PageTurns::SCROLL_DOWN] {
        let top = glass(&reader).top();
        reader.act(name);
        let went = glass(&reader).top() - top;
        assert!(went > screen * 0.75 && went <= screen, "{name}: {went}");
    }
    for back in [action_id("previous-page"), PageTurns::scroll_up(9)] {
        let top = glass(&reader).top();
        act(&mut reader, back);
        let went = top - glass(&reader).top();
        assert!(went > screen * 0.75 && went <= screen, "{went}");
    }
}

#[test]
fn an_older_cobalt_goes_on_turning_and_a_spread_still_enlarges() {
    let mut reader = painted(&[(HOME, &words())]);
    let screen = reader.screen.clone().expect("a page");
    // This is all that one makes of the screen.
    let (pinch, turns) = (screen.pinch.unwrap(), screen.page_turns.unwrap());
    act(&mut reader, turns.next);
    assert!(glass(&reader).top() > 100.0);
    act(&mut reader, turns.previous);
    assert!(is_at(&reader, 0.0));
    act(&mut reader, pinch.zoom_in);
    assert_eq!(reader.runner.app().zoom, 125);
    act(&mut reader, pinch.zoom_out);
    assert_eq!(reader.runner.app().zoom, 100);
}

#[test]
fn a_page_shown_as_text_does_not_ask_to_be_drawn() {
    let mut reader = painted(&[(HOME, &words())]);
    reader.runner.app_mut().plain = true;
    reader.act("browser-more");
    reader.act("browser-more");
    let screen = reader.screen.as_ref().expect("a page");
    assert!(!reader.runner.app().on_glass());
    assert!(!screen.follows_a_drag());
}

#[test]
fn the_scroll_bar_stays_where_it_was_let_go() {
    let mut reader = painted(&[(HOME, &words())]);
    let (_, bottom) = (glass(&reader).top(), glass(&reader).bottom());
    let lowest = glass(&reader).scene().size[1] - bottom;
    for part in [0.1, 0.33, 0.5, 0.721] {
        slide(&mut reader, part);
        let top = glass(&reader).top();
        assert!((top - lowest * part).abs() < 0.6, "{part}: {top}");
        let turns = reader.screen.as_ref().unwrap().page_turns.unwrap();
        let said = PageTurns::scroll_fraction(turns.previous).expect("a scroll bar");
        assert!((f32::from(said) / f32::from(u16::MAX) - part).abs() < 0.001);
    }
    slide(&mut reader, 1.0);
    assert!((glass(&reader).top() - lowest).abs() < 0.6);
    slide(&mut reader, 0.0);
    assert!(is_at(&reader, 0.0));
}

#[test]
fn scripts_hear_of_a_drag_once_with_the_place_it_ended_at() {
    let page = format!(
        "<!doctype html><title>-</title>{}<script>let heard = [];
         addEventListener('scroll', () => {{ heard.push(scrollY); document.title = heard.join() }})
         </script>",
        words()
    );
    let mut reader = painted(&[(HOME, &page)]);
    let title = |reader: &mut Reader| {
        let page = reader.runner.app_mut().scripted.as_mut().unwrap();
        page.title().unwrap_or_default()
    };
    draw(&mut reader, 218);
    reader.wait();
    assert_eq!(title(&mut reader), "109");
    // At an end there is nothing to be told.
    draw(&mut reader, -300);
    draw(&mut reader, -300);
    reader.wait();
    assert_eq!(title(&mut reader), "109,0");
}

#[test]
fn a_link_is_under_the_finger_that_sees_it_on_a_drawn_page() {
    let page = format!(
        "<!doctype html><body style='margin:0'><div style='height:60px'>First</div>
         <a href=/next style='display:block;height:60px'>Next</a>{}",
        words()
    );
    let next = "https://example.com/next";
    let mut reader = painted(&[(HOME, &page), (next, "<h1>Arrived</h1>")]);
    let node = glass(&reader).scene().targets[0].node;
    // Half of it is over the edge.
    draw(&mut reader, 180);
    finger(&mut reader, &format!("glass-{node}"));
    assert!(reader.text().contains("Arrived"), "{}", reader.text());
}

#[test]
fn a_field_opens_and_closes_without_moving_a_page_that_was_drawn() {
    let page = format!(
        "<!doctype html>{0}<form><input name=q style='display:block;height:38px'></form>{0}",
        "<p>Some words to read</p>".repeat(20)
    );
    let mut reader = painted(&[(HOME, &page)]);
    draw(&mut reader, 317);
    tap(&mut reader, TargetKind::Entry);
    assert!(reader.runner.app().filling.is_some());
    reader.act("fill-close");
    assert!(is_at(&reader, 317.0), "{}", glass(&reader).top());
}

#[test]
fn a_page_that_changes_itself_stays_where_it_was_drawn_to() {
    let page = format!(
        "<!doctype html>{}<script>addEventListener('scroll', () => {{
         document.body.append('one line more') }})</script>",
        words()
    );
    let mut reader = painted(&[(HOME, &page)]);
    let height = glass(&reader).scene().size[1];
    draw(&mut reader, 333);
    reader.wait();
    assert!(glass(&reader).scene().size[1] > height);
    assert!(is_at(&reader, 333.0), "{}", glass(&reader).top());
}

#[test]
fn a_bar_that_stays_at_the_top_leaves_a_page_that_was_drawn() {
    let page = format!(
        "<!doctype html><body style='margin:0'>
         <a href=/top style='position:sticky;top:0;display:block;height:40px'>Top</a>
         <a href=/fixed style='position:fixed;bottom:0;display:block;height:40px'>Low</a>{}",
        words()
    );
    let mut reader = painted(&[(HOME, &page)]);
    let is_there = |reader: &Reader| {
        let glass = glass(reader);
        let targets = &glass.scene().targets;
        let all = targets.iter().map(|t| glass::target_action(t.node));
        all.filter(|action| glass.target(*action).is_some()).count()
    };
    assert_eq!(is_there(&reader), 2);
    draw(&mut reader, 120);
    assert_eq!(is_there(&reader), 0, "as on every screen but the first");
    draw(&mut reader, -120);
    assert_eq!(is_there(&reader), 2);
}

#[test]
fn a_drawn_page_that_is_enlarged_shows_what_it_showed() {
    let mut reader = painted(&[(HOME, &words())]);
    draw(&mut reader, 1501);
    let part = glass(&reader).part();
    reader.act("zoom-more");
    reader.wait();
    assert!((glass(&reader).part() - part).abs() < 0.03);
    let top = glass(&reader).top();
    draw(&mut reader, 250);
    // Two and a half dots to a pixel now.
    assert!((glass(&reader).top() - top - 100.0).abs() < 0.6);
}
