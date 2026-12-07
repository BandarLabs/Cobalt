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
use kobod::switcher::{Running, GRACE_MILLIS, HOME};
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
    state.tend_switcher();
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
        state.touched(events)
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
    state.tend_switcher();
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
