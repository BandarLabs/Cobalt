//! A keyboard connected to the simulated reader: who hears its keys.

use super::tests::private_temp_dir;
use super::{read_protocol_frame, write_protocol_frame, AppServer, AppSession};
use kobo_protocol::{
    DeviceRequest, DeviceResult, Frame, Key, KeyPress, Message, TextOutcome, VERSION,
};
use kobo_ui::{FieldKind, NodeId, Screen, TopBar};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

fn frame(request_id: u32, message: Message) -> Frame {
    Frame {
        version: VERSION,
        request_id,
        message,
    }
}

/// An application that draws one screen, says whether it wants keys, and
/// then reports everything it is sent up to and including a page turn.
fn application(socket: &Path, listening: Option<bool>) -> thread::JoinHandle<Vec<Message>> {
    let socket = socket.to_path_buf();
    thread::spawn(move || {
        let mut stream = kobo_protocol::channel::connect(&socket).expect("connect");
        let hello = Message::Hello {
            name: "typist".to_owned(),
        };
        write_protocol_frame(&mut stream, &frame(1, hello)).expect("hello");
        read_protocol_frame(&mut stream).expect("welcome");
        if let Some(listening) = listening {
            write_protocol_frame(&mut stream, &frame(2, Message::ListenForKeys { listening }))
                .expect("listen");
        }
        let mut screen = Screen::new(1, Vec::new());
        screen.top_bar = Some(TopBar::new(NodeId(1), "Typist"));
        write_protocol_frame(&mut stream, &frame(3, Message::SetScreen(screen))).expect("screen");
        let mut heard = Vec::new();
        loop {
            let message = read_protocol_frame(&mut stream).expect("a message").message;
            let last = matches!(message, Message::PageTurn { .. });
            heard.push(message);
            if last {
                return heard;
            }
        }
    })
}

fn wait_until(session: &AppSession, what: &str, ready: impl Fn(&AppSession) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if ready(session) {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("{what} never happened: {:?}", session.screen());
}

fn drawn(session: &AppSession) -> bool {
    session
        .screen()
        .top_bar
        .as_ref()
        .is_some_and(|bar| bar.title == "Typist")
}

#[test]
fn an_application_that_listens_hears_each_key_as_the_character_it_types() {
    let root = private_temp_dir();
    let socket = root.join("app.sock");
    let server = AppServer::bind("127.0.0.1:0", &socket).expect("bind");
    let app = application(&socket, Some(true));
    let session = server.accept_app().expect("accept");
    wait_until(&session, "the screen", drawn);
    wait_until(&session, "listening", |session| {
        session.state.lock().expect("state").listening
    });
    session.replay_input("keys Hi!").expect("typed");
    session
        .replay_input("press ctrl+backspace")
        .expect("pressed");
    // Shift held across two steps of raw events, then the letter.
    session.replay_input("key 1 42 1").expect("shift down");
    session
        .replay_input("key 1 30 1;1 30 0;1 42 0")
        .expect("a and shift up");
    session.replay_input("page next").expect("page key");
    let heard = app.join().expect("application");
    let keys = heard
        .iter()
        .filter_map(|message| match message {
            Message::Key(press) => Some(*press),
            _ => None,
        })
        .collect::<Vec<_>>();
    let typed = keys.iter().filter_map(KeyPress::typed).collect::<String>();
    assert_eq!(typed, "Hi!A");
    assert_eq!(keys.len(), 5);
    assert_eq!(keys[3].key, Key::Backspace);
    assert!(keys[3].modifiers.control);
    assert!(keys[0].modifiers.shift, "the capital was typed with shift");
    drop(session);
    drop(server);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn an_application_that_never_asked_or_stopped_asking_is_sent_no_key() {
    for listening in [None, Some(false)] {
        let root = private_temp_dir();
        let socket = root.join("app.sock");
        let server = AppServer::bind("127.0.0.1:0", &socket).expect("bind");
        let app = application(&socket, listening);
        let session = server.accept_app().expect("accept");
        wait_until(&session, "the screen", drawn);
        session.replay_input("keys overheard").expect("typed");
        session.replay_input("press enter").expect("pressed");
        session.replay_input("page next").expect("page key");
        let heard = app.join().expect("application");
        assert_eq!(
            heard,
            [Message::PageTurn { forward: true }],
            "{listening:?}"
        );
        drop(session);
        drop(server);
        std::fs::remove_dir_all(root).ok();
    }
}

#[test]
fn a_connected_keyboard_types_into_the_runtime_field_of_an_application_that_never_asked() {
    let root = private_temp_dir();
    let socket = root.join("app.sock");
    let server = AppServer::bind("127.0.0.1:0", &socket).expect("bind");
    let socket_for_app = socket.clone();
    let app = thread::spawn(move || {
        let mut stream = kobo_protocol::channel::connect(&socket_for_app).expect("connect");
        let hello = Message::Hello {
            name: "todo".to_owned(),
        };
        write_protocol_frame(&mut stream, &frame(1, hello)).expect("hello");
        read_protocol_frame(&mut stream).expect("welcome");
        let ask = DeviceRequest::TypeText {
            prompt: "New item".into(),
            hint: String::new(),
            initial: String::new(),
            submit: "Add".into(),
            kind: FieldKind::Text,
            save_as: None,
        };
        write_protocol_frame(&mut stream, &frame(2, Message::DeviceRequest(ask))).expect("ask");
        let mut screen = Screen::new(1, Vec::new());
        screen.top_bar = Some(TopBar::new(NodeId(1), "Typist"));
        write_protocol_frame(&mut stream, &frame(3, Message::SetScreen(screen))).expect("screen");
        loop {
            let answer = read_protocol_frame(&mut stream).expect("an answer");
            // A key reaching the application would be a frame it never
            // asked for.
            assert!(!matches!(answer.message, Message::Key(_)));
            if let Message::DeviceResult(result) = answer.message {
                return result;
            }
        }
    });
    let session = server.accept_app().expect("accept");
    wait_until(&session, "the field", |session| {
        drawn(session) && format!("{:?}", session.screen()).contains("New item")
    });
    session.replay_input("keys Milk, 2 pints").expect("typed");
    // What was typed is on the panel and not in the log, whichever way it
    // was typed: the next field may be a password.
    session.replay_input("press x").expect("pressed");
    session.replay_input("key 1 30 1;1 30 0").expect("raw");
    session.replay_input("press backspace").expect("pressed");
    session.replay_input("press backspace").expect("pressed");
    let log = session.state.lock().expect("state").logs.join("\n");
    assert!(log.contains("input: keys, 13 keys"), "{log}");
    assert!(!log.contains("Milk") && !log.contains("press x"), "{log}");
    assert!(!log.contains("1 30 1"), "{log}");
    assert!(
        format!("{:?}", session.screen()).contains("Milk, 2 pints"),
        "the field shows what the keyboard typed"
    );
    session.replay_input("press backspace").expect("pressed");
    session.replay_input("press enter").expect("pressed");
    assert_eq!(
        app.join().expect("application"),
        DeviceResult::Text(TextOutcome::Typed("Milk, 2 pint".into()))
    );
    drop(session);
    drop(server);
    std::fs::remove_dir_all(root).ok();
}

/// An application that draws one screen, may ask how the reader is held,
/// and reports everything it is sent up to and including a page turn.
fn turning_application(socket: &Path, watching: bool) -> thread::JoinHandle<Vec<Message>> {
    let socket = socket.to_path_buf();
    thread::spawn(move || {
        let mut stream = kobo_protocol::channel::connect(&socket).expect("connect");
        let hello = Message::Hello {
            name: "typist".to_owned(),
        };
        write_protocol_frame(&mut stream, &frame(1, hello)).expect("hello");
        read_protocol_frame(&mut stream).expect("welcome");
        if watching {
            write_protocol_frame(
                &mut stream,
                &frame(2, Message::WatchOrientation { watching }),
            )
            .expect("watch");
        }
        let mut screen = Screen::new(1, Vec::new());
        screen.top_bar = Some(TopBar::new(NodeId(1), "Typist"));
        write_protocol_frame(&mut stream, &frame(3, Message::SetScreen(screen))).expect("screen");
        let mut heard = Vec::new();
        loop {
            let message = read_protocol_frame(&mut stream).expect("a message").message;
            let last = matches!(message, Message::PageTurn { .. });
            heard.push(message);
            if last {
                return heard;
            }
        }
    })
}

#[test]
fn an_application_that_watches_is_told_how_the_reader_is_held_and_each_time_it_turns() {
    use kobo_ui::Orientation;
    let root = private_temp_dir();
    let socket = root.join("app.sock");
    let server = AppServer::bind("127.0.0.1:0", &socket).expect("bind");
    let app = turning_application(&socket, true);
    let session = server.accept_app().expect("accept");
    wait_until(&session, "the screen", drawn);
    wait_until(&session, "watching", |session| {
        session.state.lock().expect("state").watching_hold
    });
    // On its side, on its side again, flat on the table, upright.
    for event in ["4 3 25", "4 3 26", "4 3 28", "4 3 24"] {
        session
            .replay_input(&format!("gpio {event}"))
            .expect("an orientation event");
    }
    session.replay_input("page next").expect("page key");
    let heard = app.join().expect("application");
    assert_eq!(
        heard,
        [
            // The answer to asking, from a reader that has not yet said.
            Message::Held { orientation: None },
            Message::Held {
                orientation: Some(Orientation::Landscape)
            },
            Message::Held {
                orientation: Some(Orientation::Portrait)
            },
            Message::PageTurn { forward: true },
        ]
    );
    drop(session);
    drop(server);
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn an_application_that_does_not_watch_is_not_told_the_reader_turned() {
    let root = private_temp_dir();
    let socket = root.join("app.sock");
    let server = AppServer::bind("127.0.0.1:0", &socket).expect("bind");
    let app = turning_application(&socket, false);
    let session = server.accept_app().expect("accept");
    wait_until(&session, "the screen", drawn);
    session.replay_input("gpio 4 3 25").expect("turned");
    session.replay_input("page next").expect("page key");
    assert_eq!(
        app.join().expect("application"),
        [Message::PageTurn { forward: true }]
    );
    drop(session);
    drop(server);
    std::fs::remove_dir_all(root).ok();
}
