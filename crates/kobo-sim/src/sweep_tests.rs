//! A held word drawn out across a page in the simulated runtime: the same
//! rules the device host follows, answered from one application's state.

use super::{clock, install_typeface, profile_metrics, AppState, POSE};
use kobo_protocol::Message;
use kobo_ui::{
    Accent, ActionId, Node, NodeId, ParagraphPresentation, Screen, TextSelection, TextSweep,
};
use std::sync::Arc;

const HOLD: ActionId = ActionId(9);
const FIRST: &str =
    "It was the best of times, it was the worst of times, it was the age of wisdom.";
const SECOND: &str = "It was the epoch of belief, it was the epoch of incredulity.";

fn page(sweeps: bool) -> Screen {
    let paragraph = |id: u32, context: u64, text: &str| Node::RichText {
        id: NodeId(id),
        text: text.into(),
        spans: Vec::new(),
        links: Vec::new(),
        presentation: ParagraphPresentation::default(),
        selection: Some(TextSelection { context, offset: 0 }),
        formulae: Vec::new(),
    };
    let screen =
        Screen::new(1, vec![paragraph(1, 0, FIRST), paragraph(2, 1, SECOND)]).with_hold(HOLD);
    if sweeps {
        screen.with_sweep(Some(Accent::Amber))
    } else {
        screen
    }
}

fn reading(sweeps: bool) -> AppState {
    install_typeface();
    let clock = Arc::new(
        kobo_policy::clock::ManualClock::new(kobo_policy::clock::Snapshot {
            unix_millis: 0,
            monotonic_millis: 0,
            utc_offset_minutes: 0,
        })
        .expect("a clock"),
    );
    let mut state = AppState {
        time: clock::Time::Manual(clock),
        ..AppState::default()
    };
    state.set_screen(page(sweeps));
    state
}

fn now(state: &AppState) -> u64 {
    state.time.now().expect("the time").monotonic_millis
}

fn pass(state: &mut AppState, millis: u64) {
    state
        .time
        .change(&format!("advance {millis}"))
        .expect("a later time");
}

/// The middle of a word on the panel, found by where it starts in its
/// paragraph.
fn word(state: &AppState, context: u64, start: u32) -> (u32, u32) {
    let layout = state.screen.layout_with(&profile_metrics(), &state.chrome);
    let (rect, _) = layout
        .text_hits
        .iter()
        .find(|(_, hit)| hit.context == context && hit.start == start)
        .expect("the word is on the page");
    (
        u32::try_from(rect.x + rect.width / 2).expect("a point"),
        u32::try_from(rect.y + rect.height / 2).expect("a point"),
    )
}

fn replay(state: &mut AppState, source: &str) -> Vec<Message> {
    let at = now(state);
    let events = state.input.touch(source, &POSE, at).expect("a touch");
    state.touched(events, at)
}

fn down(state: &mut AppState, (x, y): (u32, u32)) -> Vec<Message> {
    let (x, y) = POSE.display_to_touch(x, y).expect("a point on the panel");
    replay(state, &format!("3 47 0;3 57 1;3 53 {x};3 54 {y};0 0 0"))
}

fn moved(state: &mut AppState, (x, y): (u32, u32)) -> Vec<Message> {
    let (x, y) = POSE.display_to_touch(x, y).expect("a point on the panel");
    replay(state, &format!("3 53 {x};3 54 {y};0 0 0"))
}

fn up(state: &mut AppState) -> Vec<Message> {
    replay(state, "3 57 -1;0 0 0")
}

#[test]
fn a_finger_held_on_a_word_and_drawn_on_sends_the_run_it_was_drawn_across() {
    let mut state = reading(true);
    let at = word(&state, 0, 11);
    assert!(down(&mut state, at).is_empty());
    pass(&mut state, 600);
    let at = word(&state, 1, 7);
    assert!(moved(&mut state, at).is_empty());
    let run = TextSweep {
        start: TextSelection {
            context: 0,
            offset: 11,
        },
        end: TextSelection {
            context: 1,
            offset: 10,
        },
    };
    assert_eq!(state.wash, Some(run), "the words are washed as it moves");
    assert_eq!(
        up(&mut state),
        [Message::TextSweep {
            action: HOLD,
            sweep: run
        }]
    );
    // The wash stays until the application draws again, so a page that
    // keeps the run is the frame already on the panel.
    assert_eq!(state.wash, Some(run));
    state.set_screen(page(true));
    assert_eq!(state.wash, None);
}

#[test]
fn a_hold_that_never_leaves_its_word_is_still_the_held_word() {
    let mut state = reading(true);
    let at = word(&state, 0, 11);
    down(&mut state, at);
    pass(&mut state, 600);
    assert_eq!(
        up(&mut state),
        [Message::TextHold {
            action: HOLD,
            context: 0,
            start: 11,
            end: 15
        }]
    );
}

#[test]
fn a_finger_drawn_off_the_text_turns_no_page_when_it_lifts() {
    let mut state = reading(true);
    let at = word(&state, 0, 11);
    down(&mut state, at);
    pass(&mut state, 600);
    let edge = u32::try_from(profile_metrics().width - 4).expect("a point");
    let level = word(&state, 1, 7).1;
    moved(&mut state, (edge, level));
    let sent = up(&mut state);
    assert!(
        sent.iter()
            .all(|message| matches!(message, Message::TextSweep { .. })),
        "{sent:?}"
    );
}

#[test]
fn a_screen_that_takes_no_sweeps_reads_a_hold_on_the_lift_as_it_always_did() {
    let mut state = reading(false);
    let at = word(&state, 0, 11);
    down(&mut state, at);
    pass(&mut state, 600);
    assert_eq!(state.wash, None, "nothing is drawn while the finger rests");
    assert_eq!(
        up(&mut state),
        [Message::TextHold {
            action: HOLD,
            context: 0,
            start: 11,
            end: 15
        }]
    );
}

#[test]
fn a_finger_that_slides_before_its_hold_is_due_sweeps_nothing() {
    let mut state = reading(true);
    let at = word(&state, 0, 11);
    down(&mut state, at);
    let at = word(&state, 1, 7);
    moved(&mut state, at);
    pass(&mut state, 600);
    let at = word(&state, 1, 11);
    moved(&mut state, at);
    assert_eq!(state.wash, None);
    assert!(up(&mut state).iter().all(|message| !matches!(
        message,
        Message::TextSweep { .. } | Message::TextHold { .. }
    )));
}

#[test]
fn tapping_a_kept_highlight_reopens_it_but_a_search_hit_does_not() {
    let mut state = reading(true);
    let run = TextSweep {
        start: TextSelection {
            context: 0,
            offset: 11,
        },
        end: TextSelection {
            context: 0,
            offset: 15,
        },
    };
    state.set_screen(page(true).swept(run));
    let at = word(&state, 0, 11);
    down(&mut state, at);
    assert_eq!(
        up(&mut state),
        [Message::TextHold {
            action: HOLD,
            context: 0,
            start: 11,
            end: 15
        }]
    );
    state.set_screen(page(true).with_sweep(None).swept(run));
    down(&mut state, at);
    assert!(up(&mut state).is_empty());
}

#[test]
fn a_handle_moves_without_waiting_and_even_one_word_is_an_adjustment() {
    let mut state = reading(true);
    let mut screen = page(true);
    let Node::RichText { links, .. } = &mut screen.nodes[0] else {
        unreachable!()
    };
    links.push(kobo_ui::TextLink {
        start: 11,
        end: 24,
        action: HOLD,
    });
    screen.overlay = Some(Box::new(kobo_ui::Overlay::popover(
        NodeId(5),
        HOLD,
        vec![Node::Button {
            id: NodeId(6),
            label: "Add note".into(),
            action: ActionId(8),
            state: kobo_ui::ControlState::Enabled,
            emphasis: kobo_ui::Emphasis::Normal,
        }],
    )));
    state.set_screen(screen);
    let layout = state.screen.layout_with(&profile_metrics(), &state.chrome);
    let handles = layout.selection_handles.unwrap();
    let (first, start) = layout.text_hits[handles.first];
    let (last, end) = layout.text_hits[handles.last];
    assert_eq!((start.start, end.end), (11, 24));
    let point = |x: i32, y: i32| (u32::try_from(x).unwrap(), u32::try_from(y).unwrap());
    for (x, y, to, hit) in [
        (last.x + last.width, last.y + last.height, first, start),
        (first.x, first.y, last, end),
    ] {
        assert!(down(&mut state, point(x, y)).is_empty());
        assert!(state.sweeper.is_drawing());
        let (_, _, dy) = layout.selection_handle(x, y).unwrap();
        moved(
            &mut state,
            point(to.x + to.width / 2, to.y + to.height / 2 - dy),
        );
        assert_eq!(state.wash, Some(TextSweep::of(hit)));
        assert_eq!(
            up(&mut state),
            [Message::TextSweep {
                action: HOLD,
                sweep: TextSweep::of(hit)
            }]
        );
    }
    let button = layout.rect_of_action(ActionId(8)).unwrap();
    down(
        &mut state,
        point(button.x + button.width / 2, button.y + button.height / 2),
    );
    assert_eq!(
        up(&mut state),
        [Message::Action {
            action: ActionId(8)
        }]
    );
}

#[test]
fn the_last_word_can_arrive_in_the_release_report() {
    let mut state = reading(true);
    let start = word(&state, 0, 11);
    down(&mut state, start);
    pass(&mut state, 500);
    let at = now(&state);
    state.ripen(at);
    assert_eq!(state.wash.unwrap().end.offset, 15);
    let (x, y) = word(&state, 1, 7);
    let (x, y) = POSE.display_to_touch(x, y).unwrap();
    let sent = replay(&mut state, &format!("3 53 {x};3 54 {y};3 57 -1;0 0 0"));
    assert!(
        matches!(&sent[..], [Message::TextSweep{action:HOLD,sweep}]
        if sweep.start.offset==11 && sweep.end.context==1 && sweep.end.offset==10),
        "{sent:?}"
    );
}
