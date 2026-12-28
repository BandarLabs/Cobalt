//! The list of open applications in the simulated runtime: the same module
//! the device host calls, answered from one application's state.

use super::tests::private_temp_dir;
use super::{
    clock, install_typeface, profile_metrics, read_protocol_frame, write_protocol_frame, AppServer,
    AppState, POSE,
};
use kobo_frame_plan::PanelWaveform;
use kobo_hal::keys::KeyEvent;
use kobo_protocol::{Frame, Key, KeyModifiers, KeyPress, Message, VERSION};
use kobo_ui::{ActionId, LayoutKind, NodeId, Screen, TopBar};
use kobod::switcher::{Running, Switcher, GRACE_MILLIS, HOME};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const ALT: KeyModifiers = KeyModifiers {
    alt: true,
    ..KeyModifiers::NONE
};

fn tab(modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::Press(KeyPress {
        key: Key::Tab,
        modifiers,
        repeat: false,
    })
}

fn titled(title: &str) -> Screen {
    let mut screen = Screen::new(1, Vec::new());
    screen.top_bar = Some(TopBar::new(NodeId(1), title));
    screen
}

/// Draft in front of Todo and the launcher, as the runtime's loop would
/// have described them to it, on a clock the test moves.
fn draft_in_front() -> AppState {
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
        runtime_navigation: true,
        time: clock::Time::Manual(clock),
        app_name: "draft".into(),
        ..AppState::default()
    };
    let started = Instant::now();
    state.hosted = vec!["launcher".into(), "todo".into(), "draft".into()];
    state.running = [(1, HOME, 0), (2, "Todo", 1), (3, "Draft", 2)]
        .into_iter()
        .map(|(id, title, used)| Running {
            id,
            title: title.to_owned(),
            used: started + Duration::from_secs(used),
            home: id == 1,
            preview: None,
        })
        .collect();
    state.set_screen(titled("Draft"));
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
    state.tend_switcher(true);
}

fn names(state: &AppState) -> Vec<String> {
    state
        .screen
        .layout_with(&profile_metrics(), &state.chrome)
        .nodes
        .iter()
        .filter(|node| node.kind == LayoutKind::Text)
        .map(|node| node.text_lines.join(" "))
        .collect()
}

fn held_open(state: &mut AppState) {
    let at = now(state);
    assert!(state.keyed(vec![tab(ALT)], at).is_empty());
    pass(state, GRACE_MILLIS);
    assert!(state.listing());
}

#[test]
fn a_press_let_go_inside_the_grace_asks_for_the_last_application_and_draws_nothing() {
    let mut state = draft_in_front();
    let paints = state.paints;
    let at = now(&state);
    let heard = state.keyed(
        vec![
            KeyEvent::Held(ALT),
            tab(ALT),
            KeyEvent::Held(KeyModifiers::NONE),
        ],
        at,
    );
    assert!(heard.is_empty(), "the application hears none of it");
    assert_eq!(state.navigation, ["todo"]);
    assert!(!state.listing());
    assert_eq!(state.paints, paints, "nothing was drawn on the way");
    // The clock running on changes nothing: the choice has been made.
    pass(&mut state, GRACE_MILLIS * 2);
    assert!(!state.listing());
    assert_eq!(state.paints, paints);
}

#[test]
fn a_modifier_still_held_when_the_grace_runs_out_draws_the_list() {
    let mut state = draft_in_front();
    let paints = state.paints;
    let at = now(&state);
    assert!(state.keyed(vec![tab(ALT)], at).is_empty());
    pass(&mut state, GRACE_MILLIS - 1);
    assert!(!state.listing());
    assert_eq!(state.paints, paints);
    pass(&mut state, 1);
    assert!(state.listing());
    assert_eq!(state.paints, paints + 1);
    assert_eq!(names(&state), ["Draft", "Todo", HOME]);
    assert!(
        !state.chrome.back,
        "the list is not a place to go back from"
    );
    assert!(state.chrome.status.is_some());
    assert!(
        state.preview.is_some(),
        "the application under the list had its picture taken"
    );
    assert!(state.navigation.is_empty());
}

#[test]
fn moving_the_selection_is_a_two_level_update_of_two_small_regions() {
    let mut state = draft_in_front();
    held_open(&mut state);
    let at = now(&state);
    assert!(state.keyed(vec![tab(ALT)], at).is_empty());
    let moved = state.panel.last.as_ref().expect("a refresh");
    assert!(!moved.full);
    assert_eq!(moved.regions.len(), 2);
    assert!(moved
        .regions
        .iter()
        .all(|update| update.waveform == PanelWaveform::Du));
}

#[test]
fn letting_go_asks_for_the_selected_application_and_escape_asks_for_none() {
    let mut state = draft_in_front();
    held_open(&mut state);
    let at = now(&state);
    // On from Todo to the launcher, then let go.
    state.keyed(vec![tab(ALT), KeyEvent::Held(KeyModifiers::NONE)], at);
    assert_eq!(state.navigation, ["launcher"]);

    let mut state = draft_in_front();
    held_open(&mut state);
    let at = now(&state);
    let heard = state.keyed(vec![KeyEvent::Press(KeyPress::plain(Key::Escape))], at);
    assert!(heard.is_empty());
    assert!(state.switcher.is_none());
    assert!(state.navigation.is_empty());
    assert_eq!(
        state.screen.top_bar.as_ref().map(|bar| bar.title.as_str()),
        Some("Draft"),
        "the application is back on the panel"
    );
}

#[test]
fn choosing_the_application_already_in_front_only_puts_the_list_away() {
    let mut state = draft_in_front();
    held_open(&mut state);
    let at = now(&state);
    let back = KeyModifiers { shift: true, ..ALT };
    state.keyed(vec![tab(back), KeyEvent::Held(KeyModifiers::NONE)], at);
    assert!(state.navigation.is_empty());
    assert!(state.switcher.is_none());
    assert_eq!(
        state.screen.top_bar.as_ref().map(|bar| bar.title.as_str()),
        Some("Draft")
    );
}

#[test]
fn every_key_is_the_lists_while_it_is_open_and_none_reaches_the_application() {
    let mut state = draft_in_front();
    state.listening = true;
    held_open(&mut state);
    let at = now(&state);
    let heard = state.keyed(
        vec![
            KeyEvent::Press(KeyPress::character('x')),
            KeyEvent::Press(KeyPress::plain(Key::Right)),
            KeyEvent::Press(KeyPress::plain(Key::Enter)),
        ],
        at,
    );
    assert!(heard.is_empty());
    assert_eq!(state.navigation, ["launcher"]);
    // With the list gone a key is the application's again.
    let mut state = draft_in_front();
    let heard = state.keyed(vec![KeyEvent::Press(KeyPress::character('x'))], 0);
    assert_eq!(heard, [Message::Key(KeyPress::character('x'))]);
}

#[test]
fn a_finger_on_a_card_asks_for_it_and_a_finger_elsewhere_puts_the_list_away() {
    let mut state = draft_in_front();
    held_open(&mut state);
    let todo = state
        .screen
        .layout_with(&profile_metrics(), &state.chrome)
        .nodes
        .into_iter()
        .find(|node| node.text_lines == ["Todo"])
        .expect("the card")
        .rect;
    let tap = |state: &mut AppState, x: i32, y: i32| {
        let at = now(state);
        let events = state
            .input
            .tap(
                u32::try_from(x).expect("a point"),
                u32::try_from(y).expect("a point"),
                &POSE,
                at,
            )
            .expect("a tap");
        state.touched(events, at)
    };
    assert!(tap(&mut state, todo.x + 20, todo.y - 100).is_empty());
    assert_eq!(state.navigation, ["todo"]);

    let mut state = draft_in_front();
    held_open(&mut state);
    assert!(tap(&mut state, 20, 1_400).is_empty());
    assert!(state.switcher.is_none());
    assert!(state.navigation.is_empty());
}

#[test]
fn a_screen_drawn_under_the_list_is_kept_and_shown_when_the_list_is_put_away() {
    let mut state = draft_in_front();
    held_open(&mut state);
    state.set_screen(titled("Draft, saved"));
    assert_eq!(names(&state), ["Draft", "Todo", HOME]);
    assert!(state.redrawn);
    let at = now(&state);
    state.keyed(vec![KeyEvent::Press(KeyPress::plain(Key::Escape))], at);
    assert_eq!(
        state.screen.top_bar.as_ref().map(|bar| bar.title.as_str()),
        Some("Draft, saved")
    );
}

#[test]
fn the_list_is_put_away_when_an_application_on_it_has_ended() {
    let mut state = draft_in_front();
    held_open(&mut state);
    state.running.remove(1);
    state.hosted.remove(1);
    state.tend_switcher(true);
    assert!(state.switcher.is_none());
    assert!(state.navigation.is_empty());
}

#[test]
fn nothing_opens_when_there_is_nothing_to_move_to() {
    let mut state = draft_in_front();
    state.running.truncate(1);
    state.hosted.truncate(1);
    state.app_name = "launcher".into();
    assert!(state.keyed(vec![tab(ALT)], 0).is_empty());
    assert!(state.switcher.is_none());
}

#[test]
fn command_with_h_asks_for_the_launcher() {
    let mut state = draft_in_front();
    let home = KeyEvent::Press(KeyPress {
        key: Key::Character('h'),
        modifiers: KeyModifiers {
            command: true,
            ..KeyModifiers::NONE
        },
        repeat: false,
    });
    assert!(state.keyed(vec![home], 0).is_empty());
    assert_eq!(state.navigation, ["launcher"]);
}

#[test]
fn an_application_that_drew_behind_another_has_its_picture_taken_again() {
    let mut state = draft_in_front();
    state.take_picture().expect("a picture");
    let first = state.preview.clone();
    state.lifecycle = kobo_protocol::Lifecycle::Background;
    state.set_screen(titled("Draft, saved"));
    assert!(state.redrawn);
    state.retake_picture();
    assert!(!state.redrawn);
    assert_ne!(state.preview, first, "the picture is of the new screen");
}

/// An application that draws one screen, never asks for keys, and reports
/// the first `count` things it is sent.
fn silent_application(socket: &std::path::Path, count: usize) -> thread::JoinHandle<Vec<Message>> {
    let socket = socket.to_path_buf();
    thread::spawn(move || {
        let frame = |request_id, message| Frame {
            version: VERSION,
            request_id,
            message,
        };
        let mut stream = kobo_protocol::channel::connect(&socket).expect("connect");
        let hello = Message::Hello {
            name: "reader".to_owned(),
        };
        write_protocol_frame(&mut stream, &frame(1, hello)).expect("hello");
        read_protocol_frame(&mut stream).expect("welcome");
        write_protocol_frame(&mut stream, &frame(2, Message::SetScreen(titled("Reader"))))
            .expect("screen");
        (0..count)
            .map(|_| read_protocol_frame(&mut stream).expect("a message").message)
            .collect()
    })
}

#[test]
fn a_screen_that_asked_for_no_keys_is_paged_and_left_from_the_keyboard() {
    let root = private_temp_dir();
    let socket = root.join("app.sock");
    let server = AppServer::bind("127.0.0.1:0", &socket).expect("bind");
    let app = silent_application(&socket, 5);
    let session = server.accept_app().expect("accept");
    let deadline = Instant::now() + Duration::from_secs(5);
    while session.screen().top_bar.is_none() {
        assert!(Instant::now() < deadline, "the screen never arrived");
        thread::sleep(Duration::from_millis(5));
    }
    for key in [
        "press x",
        "press right",
        "press space",
        "press pagedown",
        "press repeat+right",
        "press left",
        "press escape",
    ] {
        session.replay_input(key).expect("pressed");
    }
    assert_eq!(
        app.join().expect("application"),
        [
            Message::PageTurn { forward: true },
            Message::PageTurn { forward: true },
            Message::PageTurn { forward: true },
            Message::PageTurn { forward: false },
            Message::Action {
                action: ActionId::BACK
            },
        ]
    );
    drop(session);
    drop(server);
    std::fs::remove_dir_all(root).ok();
}

/// Where the Todo card stands once the list is drawn over Draft, found on a
/// state of its own so the one under test is left as it was.
fn todo_card() -> (u32, u32) {
    let mut state = draft_in_front();
    held_open(&mut state);
    let name = state
        .screen
        .layout_with(&profile_metrics(), &state.chrome)
        .nodes
        .into_iter()
        .find(|node| node.text_lines == ["Todo"])
        .expect("the card")
        .rect;
    (
        u32::try_from(name.x + 20).expect("a point"),
        u32::try_from(name.y - 100).expect("a point"),
    )
}

/// A finger landing at a point of the panel, and nothing more of its
/// gesture.
fn finger_down(state: &mut AppState, (x, y): (u32, u32)) -> Vec<Message> {
    let (x, y) = POSE.display_to_touch(x, y).expect("a point on the panel");
    let at = now(state);
    let events = state
        .input
        .touch(&format!("3 47 0;3 57 1;3 53 {x};3 54 {y};0 0 0"), &POSE, at)
        .expect("a finger down");
    state.touched(events, at)
}

/// That finger lifting where it landed. Returns how many events of it were
/// left to act on, and what they sent the application.
fn finger_up(state: &mut AppState) -> (usize, Vec<Message>) {
    let at = now(state);
    let events = state
        .input
        .touch("3 57 -1;0 0 0", &POSE, at)
        .expect("a finger up");
    (events.len(), state.touched(events, at))
}

fn raw_keys(state: &mut AppState, source: &str) -> Vec<KeyEvent> {
    state.input.keys(source).expect("keys")
}

#[test]
fn a_finger_that_lands_inside_the_grace_takes_the_list_away_before_it_is_drawn() {
    let card = todo_card();
    let mut state = draft_in_front();
    let at = now(&state);
    assert!(state.keyed(vec![tab(ALT)], at).is_empty());
    assert!(state.switcher.is_some());

    assert!(finger_down(&mut state, card).is_empty());
    assert!(
        state.switcher.is_none(),
        "the list gives way as the finger lands, not when it lifts"
    );
    // The grace running out with the finger still down draws nothing, so
    // the lift has no card under it to choose.
    pass(&mut state, GRACE_MILLIS);
    assert!(!state.listing());
    let (left, _) = finger_up(&mut state);
    assert_eq!(left, 1, "the lift is the application's own");
    assert!(state.navigation.is_empty());
}

#[test]
fn a_modifier_let_go_after_another_application_came_forward_is_not_left_held() {
    let mut draft = draft_in_front();
    let mut todo = AppState {
        runtime_navigation: true,
        app_name: "todo".into(),
        ..AppState::default()
    };
    // Three requests, as a keyboard sends them: Alt and Tab down, Enter,
    // and only then Alt up, by which time Todo is in front.
    let events = raw_keys(&mut draft, "1 56 1;1 15 1;1 15 0");
    assert_eq!(events, [KeyEvent::Held(ALT), tab(ALT)]);
    let at = now(&draft);
    assert!(draft.keyed(events, at).is_empty());
    let events = raw_keys(&mut draft, "1 28 1;1 28 0");
    assert!(draft.keyed(events, at).is_empty());
    assert_eq!(draft.navigation, ["todo"]);
    draft.hand_over(&mut todo);

    // The release reaches the decoder that saw Alt go down.
    assert_eq!(
        raw_keys(&mut todo, "1 56 0"),
        [KeyEvent::Held(KeyModifiers::NONE)]
    );
    assert_eq!(
        raw_keys(&mut todo, "1 30 1;1 30 0"),
        [KeyEvent::Press(KeyPress::character('a'))]
    );
    // And Draft, brought back, does not find Alt where it left it.
    todo.hand_over(&mut draft);
    assert_eq!(
        raw_keys(&mut draft, "1 30 1;1 30 0"),
        [KeyEvent::Press(KeyPress::character('a'))]
    );
}

#[test]
fn a_turn_that_found_a_request_waiting_holds_the_list_off_for_one_more_grace() {
    let mut state = draft_in_front();
    let paints = state.paints;
    let at = now(&state);
    assert!(state.keyed(vec![tab(ALT)], at).is_empty());
    state
        .time
        .change(&format!("advance {GRACE_MILLIS}"))
        .expect("a later time");
    // Something was waiting to be read, and it may be the release.
    state.tend_switcher(false);
    assert!(!state.listing());
    let at = now(&state);
    state.keyed(vec![KeyEvent::Held(KeyModifiers::NONE)], at);
    assert_eq!(state.navigation, ["todo"]);
    assert_eq!(state.paints, paints, "the list was never drawn");

    // Requests that are not the release cannot hold it off for ever.
    let mut state = draft_in_front();
    let at = now(&state);
    assert!(state.keyed(vec![tab(ALT)], at).is_empty());
    state
        .time
        .change(&format!("advance {}", 2 * GRACE_MILLIS - 1))
        .expect("a later time");
    state.tend_switcher(false);
    assert!(!state.listing());
    state.time.change("advance 1").expect("a later time");
    state.tend_switcher(false);
    assert!(state.listing());
}

#[test]
fn a_finger_already_down_when_the_list_is_drawn_chooses_nothing_as_it_lifts() {
    let card = todo_card();
    let mut state = draft_in_front();
    assert!(finger_down(&mut state, card).is_empty());
    held_open(&mut state);

    let (left, heard) = finger_up(&mut state);
    assert_eq!(left, 0, "the rest of that gesture is dropped");
    assert!(heard.is_empty());
    assert!(state.listing(), "the list is still up");
    assert!(state.navigation.is_empty());

    // The next finger is a new gesture and chooses as any does.
    assert!(finger_down(&mut state, card).is_empty());
    let (left, _) = finger_up(&mut state);
    assert_eq!(left, 1);
    assert_eq!(state.navigation, ["todo"]);
}

#[test]
fn a_finger_down_when_a_key_changes_application_does_not_land_on_the_next_one() {
    let mut draft = draft_in_front();
    let mut todo = AppState {
        runtime_navigation: true,
        app_name: "todo".into(),
        ..AppState::default()
    };
    assert!(finger_down(&mut draft, (300, 700)).is_empty());
    let at = now(&draft);
    draft.keyed(
        vec![
            KeyEvent::Held(ALT),
            tab(ALT),
            KeyEvent::Held(KeyModifiers::NONE),
        ],
        at,
    );
    assert_eq!(draft.navigation, ["todo"]);
    draft.hand_over(&mut todo);

    let (left, heard) = finger_up(&mut todo);
    assert_eq!(left, 0, "the lift was aimed at the screen that has gone");
    assert!(heard.is_empty());
    assert!(finger_down(&mut todo, (300, 700)).is_empty());
    assert_eq!(finger_up(&mut todo).0, 1, "the next gesture is whole");
}

#[test]
fn a_finger_down_when_a_key_puts_the_list_away_does_not_land_on_what_was_under_it() {
    let mut state = draft_in_front();
    held_open(&mut state);
    assert!(finger_down(&mut state, (300, 700)).is_empty());
    let at = now(&state);
    state.keyed(vec![KeyEvent::Press(KeyPress::plain(Key::Escape))], at);
    assert!(state.switcher.is_none());
    assert_eq!(finger_up(&mut state).0, 0);

    // Moving along the list is the same screen, so a finger on it stays
    // one that chooses.
    let card = todo_card();
    let mut state = draft_in_front();
    held_open(&mut state);
    assert!(finger_down(&mut state, card).is_empty());
    let at = now(&state);
    state.keyed(vec![tab(ALT)], at);
    assert_eq!(finger_up(&mut state).0, 1);
    assert_eq!(state.navigation, ["todo"]);
}

#[test]
fn down_and_up_move_between_the_rows_of_four_cards() {
    let mut state = draft_in_front();
    // Used after Todo and before Draft.
    let used = state.running[1].used + Duration::from_millis(500);
    state.hosted.push("books".into());
    state.running.push(Running {
        id: 4,
        title: "Books".to_owned(),
        used,
        home: false,
        preview: None,
    });
    held_open(&mut state);
    // Draft in front, then Books and Todo by when they were used, then the
    // launcher: two rows of two on the upright panel.
    assert_eq!(names(&state), ["Draft", "Books", "Todo", HOME]);
    let selected = |state: &AppState| state.switcher.as_ref().map(Switcher::selected);
    assert_eq!(selected(&state), Some(4));

    let at = now(&state);
    let paints = state.paints;
    state.keyed(vec![KeyEvent::Press(KeyPress::plain(Key::Down))], at);
    assert_eq!(selected(&state), Some(1), "the launcher, under Books");
    assert_eq!(state.paints, paints + 1);
    let moved = state.panel.last.as_ref().expect("a refresh");
    assert!(!moved.full);
    assert!(moved
        .regions
        .iter()
        .all(|update| update.waveform == PanelWaveform::Du));

    state.keyed(vec![KeyEvent::Press(KeyPress::plain(Key::Down))], at);
    assert_eq!(selected(&state), Some(1), "there is no row below");
    assert_eq!(state.paints, paints + 1);
    state.keyed(
        vec![
            KeyEvent::Press(KeyPress::plain(Key::Left)),
            KeyEvent::Press(KeyPress::plain(Key::Up)),
        ],
        at,
    );
    assert_eq!(selected(&state), Some(3), "Draft, over Todo");
}

#[test]
fn the_page_lets_go_only_when_neither_alt_nor_command_is_still_down() {
    // The browser says on a key coming up which modifiers are still held,
    // and the page posts a release only when it says neither of the two.
    assert!(super::SHELL.contains(
        r#"(event.key!=="Alt"&&event.key!=="Meta")||event.altKey||event.metaKey)return;typing=typing.then(()=>post("/input","release"))"#
    ));
}
