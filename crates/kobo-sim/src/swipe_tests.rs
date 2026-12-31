//! A finger drawn across a page in the simulated runtime, which has to come
//! out as it does on a reader: the same rules, replayed from raw events.

use super::{install_typeface, AppState, POSE};
use kobo_protocol::Message;
use kobo_ui::{ActionId, ControlState, Emphasis, Node, NodeId, PageTurns, Screen};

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

/// Has the finger lie on the glass for as long as this.
fn drawn_for(state: &mut AppState, from: (u32, u32), to: (u32, u32), millis: u64) -> Vec<Message> {
    let (x, y) = POSE.display_to_touch(from.0, from.1).expect("on the panel");
    let (to_x, to_y) = POSE.display_to_touch(to.0, to.1).expect("on the panel");
    let mut said = Vec::new();
    for (source, at) in [
        (format!("3 47 0;3 57 1;3 53 {x};3 54 {y};0 0 0"), 0),
        (format!("3 53 {to_x};3 54 {to_y};0 0 0"), millis),
        ("3 57 -1;0 0 0".to_owned(), millis),
    ] {
        let events = state.input.touch(&source, &POSE, at).expect("a touch");
        said.extend(state.touched(events, at));
    }
    said
}

#[test]
fn a_web_page_moves_by_as_much_as_a_finger_draws_it_and_turns_when_it_is_thrown() {
    let page = |zoom_in: &str| {
        buttons()
            .with_page_turns(
                PageTurns::scroll_up(0),
                ActionId::from_name(PageTurns::SCROLL_DOWN),
            )
            .with_pinch_zoom(ActionId::from_name(zoom_in), ActionId(41))
    };
    let tells = |action| [Message::Action { action }];
    let next = ActionId::from_name(PageTurns::SCROLL_DOWN);
    let (from, to) = ((500, 900), (500, 683));
    let mut state = showing(page(PageTurns::ZOOM_IN_AND_DRAG));
    let mut draw = |from, to, millis| drawn_for(&mut state, from, to, millis);
    assert_eq!(draw(from, to, 300), tells(PageTurns::dragged(217)));
    assert_eq!(draw(to, from, 900), tells(PageTurns::dragged(-217)));
    assert_eq!(draw(from, (500, 300), 200), tells(next));
    let mut older = showing(page("zoom-more"));
    assert_eq!(drawn_for(&mut older, from, to, 900), tells(next));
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

#[test]
fn a_picture_can_follow_a_spread_before_lift_and_pan_instead_of_turning() {
    let page = Screen::new(
        3,
        vec![Node::Picture {
            id: NodeId(1),
            handle: kobo_ui::PictureHandle(1),
            source: (1072, 1448),
            max_height_tenths_mm: 3000,
            framed: false,
            bleed: true,
            links: Vec::new(),
        }],
    )
    .with_reading(true)
    .with_auto_hidden_top_bar(true)
    .with_page_turns(PREVIOUS, NEXT);
    let mut state = showing(page.clone().with_picture_pinch(false));
    let mut steps = Vec::new();
    for radius in [70, 83, 102, 122, 148] {
        let (a, b) = POSE.display_to_touch(400 - radius, 500).unwrap();
        let (c, d) = POSE.display_to_touch(400 + radius, 500).unwrap();
        for message in replay(
            &mut state,
            &format!("3 57 0;3 53 {a};3 54 {b};0 2 0;3 57 1;3 53 {c};3 54 {d};0 2 0;0 0 0"),
        ) {
            let Message::Action { action } = message else {
                panic!("unexpected message")
            };
            steps.push(action.picture_pinch().unwrap());
            state.set_screen(page.clone().with_picture_pinch(true));
        }
    }
    assert_eq!(steps, [(400, 500, true); 2]);
    assert!(replay(&mut state, "1 330 0;0 0 0").is_empty());
    let drag = drawn(&mut state, (800, 750), (400, 400));
    let [Message::Action { action }] = drag.as_slice() else {
        panic!("expected one pan")
    };
    assert_eq!(action.picture_pan(), Some((-400, -350)));
    state.set_screen(page.with_picture_pinch(false));
    assert_eq!(
        drawn(&mut state, (800, 750), (400, 750)),
        [Message::Action { action: NEXT }]
    );
}
