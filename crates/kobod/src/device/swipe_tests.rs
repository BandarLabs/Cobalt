//! A finger drawn across an application's screen, as the session loop hears
//! it: which page it turns, and that no control hears of it.

use super::tests::hosted_peer;
use super::{deliver_swipe, takes_swipes, Hosted, Tap};
use kobo_hal::touch::TouchEvent;
use kobo_protocol::{channel::Stream, Message};
use kobo_ui::{
    ActionId, Chrome, ControlState, Emphasis, LandscapeTurn, Node, NodeId, Orientation, Overlay,
    PageTurns, Screen, TopBarState,
};
use kobod::swipe::{Swiper, Travel};
use std::path::PathBuf;
use std::time::Duration;

const PREVIOUS: ActionId = ActionId(11);
const NEXT: ActionId = ActionId(12);
const PRESS: ActionId = ActionId(13);

/// An application on the panel, and the end of the socket it listens on.
struct Reader {
    app: Hosted,
    client: Stream,
    root: PathBuf,
}

impl Reader {
    fn new() -> Self {
        let (app, client, root) = hosted_peer(kobo_protocol::VERSION);
        client
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("a read timeout");
        Self { app, client, root }
    }

    /// Draws a finger across `screen` in panel coordinates and answers with
    /// what the runtime made of it and what the application was told.
    fn draw(
        &mut self,
        screen: &Screen,
        from: (u32, u32),
        to: (u32, u32),
    ) -> (Option<Tap>, Option<Message>) {
        self.draw_for(screen, from, to, 300)
    }
    fn draw_for(
        &mut self,
        screen: &Screen,
        from: (u32, u32),
        to: (u32, u32),
        millis: u64,
    ) -> (Option<Tap>, Option<Message>) {
        let travel = Travel {
            owner: self.app.id,
            from,
            to,
            millis,
            flick: false,
        };
        let turn = self.app.landscape_turn;
        let tap = deliver_swipe(
            &mut self.app,
            travel,
            Some(screen),
            &Chrome::default(),
            turn,
        );
        (tap, self.told())
    }

    fn told(&mut self) -> Option<Message> {
        kobo_protocol::read_from(&mut self.client)
            .ok()
            .map(|frame| frame.message)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.app.child.process.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A screen that is one tall column of buttons, so that a finger drawn over
/// it begins and ends on controls.
fn buttons() -> Screen {
    Screen::new(
        1,
        (1..=8)
            .map(|id| Node::Button {
                id: NodeId(id),
                action: PRESS,
                label: "Open".to_owned(),
                state: ControlState::Enabled,
                emphasis: Emphasis::Normal,
            })
            .collect(),
    )
}

fn told_to(action: ActionId) -> (Option<Tap>, Option<Message>) {
    (Some(Tap::Handled), Some(Message::Action { action }))
}

#[test]
fn a_finger_drawn_from_one_button_to_another_presses_neither_and_turns_the_declared_page() {
    let mut reader = Reader::new();
    let screen = buttons().with_page_turns(PREVIOUS, NEXT);
    let layout = screen.layout_with(&super::metrics_for(&screen), &Chrome::default());
    let ends = [(500, 700), (500, 200)];
    for (x, y) in ends {
        assert_eq!(
            layout.hit_test(x, y),
            Some(PRESS),
            "the finger is meant to be over buttons"
        );
    }
    let up = reader.draw(&screen, (500, 700), (500, 200));
    assert_eq!(up, told_to(NEXT));
    let down = reader.draw(&screen, (500, 200), (500, 700));
    assert_eq!(down, told_to(PREVIOUS));
    let left = reader.draw(&screen, (900, 700), (200, 700));
    assert_eq!(left, told_to(NEXT));
    let right = reader.draw(&screen, (200, 700), (900, 700));
    assert_eq!(right, told_to(PREVIOUS));
    assert_eq!(reader.told(), None, "one swipe is one page");
}

#[test]
fn a_screen_that_declares_no_page_turns_hears_what_a_page_key_would_send() {
    let mut reader = Reader::new();
    let left = reader.draw(&buttons(), (900, 700), (200, 700));
    let forward = Message::PageTurn { forward: true };
    assert_eq!(left, (Some(Tap::Handled), Some(forward)));
    let right = reader.draw(&buttons(), (200, 700), (900, 700));
    let back = Message::PageTurn { forward: false };
    assert_eq!(right, (Some(Tap::Handled), Some(back)));
}

/// The same as a compact browser asks for it, whose page follows a finger.
fn web_page(zoom_in: &str) -> Screen {
    buttons()
        .with_page_turns(
            PageTurns::scroll_up(0),
            ActionId::from_name(PageTurns::SCROLL_DOWN),
        )
        .with_pinch_zoom(ActionId::from_name(zoom_in), ActionId(41))
}

#[test]
fn a_web_page_is_told_how_far_it_was_drawn_and_turned_when_it_was_thrown() {
    let mut reader = Reader::new();
    let page = web_page(PageTurns::ZOOM_IN_AND_DRAG);
    let next = ActionId::from_name(PageTurns::SCROLL_DOWN);
    let (from, to) = ((500, 900), (500, 683));
    assert_eq!(
        reader.draw_for(&page, from, to, 300),
        told_to(PageTurns::dragged(217))
    );
    assert_eq!(
        reader.draw_for(&page, to, from, 900),
        told_to(PageTurns::dragged(-217))
    );
    assert_eq!(reader.draw_for(&page, from, (500, 300), 200), told_to(next));
    // One that does not know of this goes on as it did.
    let older = web_page("zoom-more");
    assert_eq!(reader.draw_for(&older, from, to, 300), told_to(next));
    assert_eq!(reader.draw_for(&older, from, to, 3_000), told_to(next));
}

#[test]
fn a_web_page_under_a_dialog_does_not_follow_a_finger() {
    let mut reader = Reader::new();
    let page = web_page(PageTurns::ZOOM_IN_AND_DRAG).with_overlay(Overlay::modal(
        NodeId(40),
        "Leave?",
        vec![Node::Button {
            id: NodeId(41),
            action: ActionId(6),
            label: "Leave".to_owned(),
            state: ControlState::Enabled,
            emphasis: Emphasis::Primary,
        }],
    ));
    assert_eq!(
        reader.draw_for(&page, (500, 900), (500, 683), 900),
        (Some(Tap::Handled), None)
    );
}

#[test]
fn a_finger_drawn_aslant_presses_nothing_and_turns_nothing() {
    let mut reader = Reader::new();
    let screen = buttons().with_page_turns(PREVIOUS, NEXT);
    assert_eq!(
        reader.draw(&screen, (800, 700), (400, 300)),
        (Some(Tap::Handled), None)
    );
}

#[test]
fn a_finger_drawn_across_a_dialog_neither_answers_it_nor_turns_the_page_under_it() {
    let mut reader = Reader::new();
    let screen = buttons()
        .with_page_turns(PREVIOUS, NEXT)
        .with_overlay(Overlay::modal(
            NodeId(40),
            "Leave?",
            vec![Node::Button {
                id: NodeId(41),
                action: ActionId(6),
                label: "Leave".to_owned(),
                state: ControlState::Enabled,
                emphasis: Emphasis::Primary,
            }],
        ));
    assert_eq!(
        reader.draw(&screen, (900, 700), (200, 700)),
        (Some(Tap::Handled), None)
    );
}

#[test]
fn left_is_the_readers_left_on_a_screen_turned_either_way() {
    let mut reader = Reader::new();
    let screen = buttons().with_page_turns(PREVIOUS, NEXT);
    reader.app.orientation = Orientation::Landscape;
    let physical = crate::device_metrics();
    for turn in [LandscapeTurn::Clockwise, LandscapeTurn::CounterClockwise] {
        reader.app.landscape_turn = turn;
        for (from, to) in [
            ((500, 900), (500, 300)),
            ((500, 300), (500, 900)),
            ((800, 700), (200, 700)),
            ((200, 700), (800, 700)),
        ] {
            let logical = |(x, y): (u32, u32)| {
                kobo_ui::logical_point_with_turn(
                    Orientation::Landscape,
                    turn,
                    physical.width,
                    physical.height,
                    i32::try_from(x).unwrap(),
                    i32::try_from(y).unwrap(),
                )
            };
            let (start, end) = (logical(from), logical(to));
            let forward = end.0 < start.0 || end.1 < start.1;
            assert_eq!(
                reader.draw(&screen, from, to),
                told_to(if forward { NEXT } else { PREVIOUS }),
                "{turn:?} {from:?} {to:?}"
            );
        }
        // Along the long side of the panel is across the turned page.
        let (start, end) = match turn {
            LandscapeTurn::Clockwise => ((500, 900), (500, 300)),
            LandscapeTurn::CounterClockwise => ((500, 300), (500, 900)),
        };
        assert_eq!(
            reader.draw(&screen, start, end),
            told_to(NEXT),
            "{turn:?}: drawn to the reader's left"
        );
    }
}

#[test]
fn a_swipe_puts_a_shown_top_bar_away_and_the_application_is_not_told() {
    let mut reader = Reader::new();
    let screen = buttons()
        .with_page_turns(PREVIOUS, NEXT)
        .with_auto_hidden_top_bar(true);
    reader.app.top_bar = TopBarState::Shown;
    assert_eq!(
        reader.draw(&screen, (900, 700), (200, 700)),
        (Some(Tap::TopBar(TopBarState::Hidden)), None)
    );
}

#[test]
fn a_finger_that_landed_on_an_application_no_longer_in_front_does_nothing_to_the_next() {
    let mut reader = Reader::new();
    let screen = buttons().with_page_turns(PREVIOUS, NEXT);
    let travel = Travel {
        owner: reader.app.id + 1,
        from: (900, 700),
        to: (200, 700),
        millis: 300,
        flick: false,
    };
    let turn = reader.app.landscape_turn;
    let tap = deliver_swipe(
        &mut reader.app,
        travel,
        Some(&screen),
        &Chrome::default(),
        turn,
    );
    assert_eq!(tap, Some(Tap::Handled));
    assert_eq!(reader.told(), None);
}

#[test]
fn a_text_field_the_runtime_holds_takes_its_touches_where_they_lift() {
    let mut reader = Reader::new();
    assert!(takes_swipes(&reader.app));
    reader.app.typing = Some(super::TextField::Answered(buttons()));
    assert!(!takes_swipes(&reader.app));
}

#[test]
fn the_swipe_a_developer_command_draws_is_one() {
    let (from, to) = ((900, 700), (200, 700));
    let contacts = kobod::developer::Command::Swipe {
        from,
        to,
        millis: 300,
    }
    .contacts();
    let drift = kobod::swipe::tap_drift(&crate::device_metrics());
    let mut swiper = Swiper::default();
    let mut ended = None;
    for (_, event) in contacts {
        let travel = swiper.observe(1, event, drift, 0);
        if matches!(event, TouchEvent::Up { .. }) {
            ended = travel;
        }
    }
    assert_eq!(
        ended,
        Some(Travel {
            owner: 1,
            from,
            to,
            millis: 0,
            flick: false
        })
    );
}
