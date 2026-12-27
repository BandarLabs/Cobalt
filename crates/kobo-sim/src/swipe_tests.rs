//! A finger drawn across a page in the simulated runtime, which has to come
//! out as it does on a reader: the same rules, replayed from raw events.

use super::{install_typeface, AppState, POSE};
use kobo_protocol::Message;
use kobo_ui::{ActionId, ControlState, Emphasis, Node, NodeId, Screen};

const PREVIOUS: ActionId = ActionId(11);
const NEXT: ActionId = ActionId(12);
const PRESS: ActionId = ActionId(13);

fn showing(screen: Screen) -> AppState {
    install_typeface();
    let mut state = AppState::default();
    state.set_screen(screen);
    state
}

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

fn replay(state: &mut AppState, source: &str) -> Vec<Message> {
    let events = state.input.touch(source, &POSE, 0).expect("a touch");
    state.touched(events, 0)
}

fn drawn(state: &mut AppState, from: (u32, u32), to: (u32, u32)) -> Vec<Message> {
    let (x, y) = POSE.display_to_touch(from.0, from.1).expect("on the panel");
    assert!(replay(state, &format!("3 47 0;3 57 1;3 53 {x};3 54 {y};0 0 0")).is_empty());
    let (x, y) = POSE.display_to_touch(to.0, to.1).expect("on the panel");
    assert!(replay(state, &format!("3 53 {x};3 54 {y};0 0 0")).is_empty());
    replay(state, "3 57 -1;0 0 0")
}

#[test]
fn a_finger_drawn_over_buttons_presses_none_of_them_and_turns_the_page() {
    let mut state = showing(buttons().with_page_turns(PREVIOUS, NEXT));
    let turn = |action| [Message::Action { action }];
    assert_eq!(drawn(&mut state, (500, 700), (500, 300)), turn(NEXT));
    assert_eq!(drawn(&mut state, (500, 300), (500, 700)), turn(PREVIOUS));
    assert_eq!(drawn(&mut state, (500, 700), (500, 720)), turn(PRESS));
    assert!(drawn(&mut state, (700, 700), (400, 400)).is_empty());
}

#[test]
fn a_screen_without_page_turns_hears_a_swipe_as_a_page_key() {
    let mut state = showing(buttons());
    assert_eq!(
        drawn(&mut state, (800, 700), (200, 700)),
        [Message::PageTurn { forward: true }]
    );
}

#[test]
fn a_finger_that_slides_along_a_keyboard_types_the_key_it_lifts_on() {
    let keyboard = kobo_ui::keyboard::Keyboard::new();
    let mut state = showing(Screen::new(
        1,
        keyboard
            .keys("Go")
            .iter()
            .zip(1..)
            .map(|(row, id)| Node::Grid {
                id: NodeId(id),
                columns: u8::try_from(row.len()).unwrap(),
                square: false,
                cells: row.iter().map(kobo_ui::keyboard::Key::cell).collect(),
            })
            .collect(),
    ));
    let layout = state
        .screen
        .layout_with(&super::profile_metrics(), &state.chrome);
    let key = |column| {
        let action = ActionId::from_name(&kobo_ui::keyboard::key_name(0, column));
        let rect = layout.rect_of_action(action).expect("a key");
        let middle = (
            u32::try_from(rect.x + rect.width / 2).unwrap(),
            u32::try_from(rect.y + rect.height / 2).unwrap(),
        );
        (middle, action)
    };
    let ((from, _), (to, last)) = (key(2), key(4));
    assert_eq!(
        drawn(&mut state, from, to),
        [Message::Action { action: last }]
    );
}
