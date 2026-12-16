//! Commands from a computer: refused while developer mode is off, turned
//! into the events a finger or a keyboard sends while it is on, and answered
//! over a socket only root can open.

use super::text_field_tests::hosted;
use super::{
    answer_developer, ask_the_loop, bind_for_root, describe_front, describe_shown, serve_developer,
    DeveloperRequest, Event, StatusSource,
};
use kobo_hal::keys::KeyEvent;
use kobo_hal::touch::TouchEvent;
use kobo_protocol::{Key, KeyPress};
use kobo_ui::{ActionId, Chrome, LandscapeTurn, Node, NodeId, Orientation, Screen};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

const PANEL: (u32, u32) = (1072, 1448);

static FIXTURE: AtomicUsize = AtomicUsize::new(0);

/// A stand-in for Cobalt's folder, with the switch as Settings would have
/// left it, or with no switch at all.
fn reader(switch: Option<&str>) -> PathBuf {
    // Short, because a socket's path has to fit in about a hundred bytes
    // and the temporary folder's own name has already spent half of them.
    let root = std::env::temp_dir().join(format!(
        "cdev-{}-{}",
        std::process::id(),
        FIXTURE.fetch_add(1, Ordering::SeqCst)
    ));
    let _ignored = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("state/settings")).expect("scratch reader");
    if let Some(word) = switch {
        std::fs::write(root.join(kobod::developer::DEVELOPER_FILE), word).expect("the switch");
    }
    root
}

fn a_button_and_a_line() -> Screen {
    Screen::new(
        7,
        vec![
            Node::Text {
                id: NodeId(1),
                text: "A line of words".to_owned(),
                links: Vec::new(),
            },
            Node::Button {
                id: NodeId(2),
                action: ActionId(41),
                label: "Open".to_owned(),
                state: kobo_ui::ControlState::Enabled,
                emphasis: kobo_ui::Emphasis::Normal,
            },
        ],
    )
}

#[test]
fn every_command_is_refused_with_how_to_turn_the_mode_on_while_it_is_off() {
    for switch in [None, Some("off"), Some("yes")] {
        let root = reader(switch);
        let (sender, events) = mpsc::channel();
        for line in [
            "tap 10,20",
            "swipe 900,700 200,700",
            "key a",
            "screen",
            "awake 60",
            "nonsense",
            "",
        ] {
            assert_eq!(
                answer_developer(line, &root, PANEL, &sender),
                "error Developer mode is off. Turn it on in Settings, About.\n",
                "{line:?} with the switch at {switch:?}"
            );
        }
        assert!(
            events.try_recv().is_err(),
            "something reached the loop with the switch at {switch:?}"
        );
        let _ignored = std::fs::remove_dir_all(root);
    }
}

#[test]
fn a_tap_reaches_the_loop_as_a_finger_down_and_then_up_at_that_point() {
    let root = reader(Some("on"));
    let (sender, events) = mpsc::channel();
    assert_eq!(
        answer_developer("tap 10,20\n", &root, PANEL, &sender),
        "ok\n"
    );
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Touch(TouchEvent::Down { x: 10, y: 20 }))
    ));
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Touch(TouchEvent::Up { x: 10, y: 20 }))
    ));
    assert!(events.try_recv().is_err());
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn a_swipe_reaches_the_loop_as_one_finger_that_lands_moves_and_lifts() {
    let root = reader(Some("on"));
    let (sender, events) = mpsc::channel();
    assert_eq!(
        answer_developer("swipe 900,700 200,700 50", &root, PANEL, &sender),
        "ok\n"
    );
    let contacts: Vec<TouchEvent> = events
        .try_iter()
        .map(|event| match event {
            Event::Touch(contact) => contact,
            _ => panic!("a swipe sent something that is not a touch"),
        })
        .collect();
    assert_eq!(contacts.first(), Some(&TouchEvent::Down { x: 900, y: 700 }));
    assert_eq!(contacts.last(), Some(&TouchEvent::Up { x: 200, y: 700 }));
    assert!(contacts[1..contacts.len() - 1]
        .iter()
        .all(|contact| matches!(contact, TouchEvent::Move { y: 700, .. })));
    assert!(contacts.len() > 3);
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn a_key_reaches_the_loop_as_the_press_a_keyboard_would_have_sent() {
    let root = reader(Some("on"));
    let (sender, events) = mpsc::channel();
    assert_eq!(
        answer_developer("key h enter", &root, PANEL, &sender),
        "ok\n"
    );
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Key(KeyEvent::Press(press))) if press == KeyPress::character('h')
    ));
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Key(KeyEvent::Press(press))) if press == KeyPress::plain(Key::Enter)
    ));
    assert!(events.try_recv().is_err());
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn a_command_that_makes_no_sense_is_told_why_and_sends_nothing() {
    let root = reader(Some("on"));
    let (sender, events) = mpsc::channel();
    assert_eq!(
        answer_developer("tap 5000,20", &root, PANEL, &sender),
        "error 5000,20 is off the panel, which is 1072 by 1448.\n"
    );
    assert!(answer_developer("press a", &root, PANEL, &sender).starts_with("error "));
    assert!(events.try_recv().is_err());
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn turning_the_mode_off_stops_the_very_next_command() {
    let root = reader(Some("on"));
    let (sender, events) = mpsc::channel();
    assert_eq!(answer_developer("key a", &root, PANEL, &sender), "ok\n");
    std::fs::write(root.join(kobod::developer::DEVELOPER_FILE), "off").expect("the switch");
    assert!(answer_developer("key a", &root, PANEL, &sender).starts_with("error Developer mode"));
    std::fs::write(root.join(kobod::developer::DEVELOPER_FILE), "on").expect("the switch");
    assert_eq!(answer_developer("key a", &root, PANEL, &sender), "ok\n");
    assert_eq!(events.try_iter().count(), 2);
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn a_question_goes_to_the_loop_and_its_answer_comes_back() {
    let root = reader(Some("on"));
    let (sender, events) = mpsc::channel();
    let the_loop = std::thread::spawn(move || {
        let mut asked = Vec::new();
        for event in events {
            let Event::Developer(request, reply) = event else {
                panic!("a question arrived as something else");
            };
            asked.push(request);
            let _ = reply.send(format!("ok {request:?}\n"));
        }
        asked
    });
    assert_eq!(
        answer_developer("screen", &root, PANEL, &sender),
        "ok Screen\n"
    );
    assert_eq!(
        answer_developer("awake 600", &root, PANEL, &sender),
        "ok Awake(600)\n"
    );
    drop(sender);
    assert_eq!(
        the_loop.join().expect("the loop"),
        [DeveloperRequest::Screen, DeveloperRequest::Awake(600)]
    );
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn a_question_the_reader_drops_unanswered_says_it_is_asleep_and_a_gone_session_says_closing() {
    let (sender, events) = mpsc::channel();
    let resting = std::thread::spawn(move || {
        // What a resting reader does with everything sent to it.
        drop(events.recv());
        events
    });
    assert_eq!(
        ask_the_loop(&sender, DeveloperRequest::Screen).as_deref(),
        Some("error The reader is asleep and did not answer.\n")
    );
    drop(resting.join().expect("the resting loop"));
    assert_eq!(ask_the_loop(&sender, DeveloperRequest::Screen), None);
    let root = reader(Some("on"));
    assert_eq!(
        answer_developer("screen", &root, PANEL, &sender),
        "error Cobalt is closing.\n"
    );
    assert_eq!(
        answer_developer("tap 1,1", &root, PANEL, &sender),
        "error Cobalt is closing.\n"
    );
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn the_socket_is_roots_alone_from_the_moment_it_can_be_found_and_replaces_a_stale_one() {
    let root = reader(None);
    let path = root.join("d.sock");
    // What a session that ended without tidying leaves behind.
    std::fs::write(&path, "stale").expect("a stale file");
    let listener = bind_for_root(&path).expect("the socket");
    let mode = std::fs::metadata(&path)
        .expect("the socket's file")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "others may open the socket");
    assert!(
        !path.with_extension("binding").exists(),
        "the folder it was made in was left behind"
    );
    // Moving it did not unbind it.
    let client = std::os::unix::net::UnixStream::connect(&path).expect("a connection");
    assert!(listener.accept().is_ok());
    drop(client);
    // A second session binds over the first one's leftovers.
    drop(listener);
    assert!(bind_for_root(&path).is_ok());
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn a_command_sent_over_the_socket_gets_its_answer_back_on_the_same_connection() {
    let root = reader(Some("on"));
    let path = root.join("d.sock");
    let listener = bind_for_root(&path).expect("the socket");
    let (sender, events) = mpsc::channel();
    let serving = {
        let root = root.clone();
        std::thread::spawn(move || {
            for _ in 0..3 {
                let (stream, _) = listener.accept().expect("a connection");
                serve_developer(&stream, &root, PANEL, &sender);
            }
        })
    };
    let ask = |line: &[u8]| {
        let mut client = std::os::unix::net::UnixStream::connect(&path).expect("a connection");
        client
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("a read timeout");
        client.write_all(line).expect("the command");
        let mut answer = String::new();
        client.read_to_string(&mut answer).expect("the answer");
        answer
    };
    assert_eq!(ask(b"tap 10,20\n"), "ok\n");
    assert_eq!(
        ask(b"tap 10 20\n"),
        "error tap takes one point written X,Y, such as tap 540,720.\n"
    );
    // A line far longer than any command is refused without being taken
    // for the keys at the front of it.
    let long = format!("key {}\n", "a ".repeat(4096));
    assert_eq!(
        ask(long.as_bytes()),
        "error That is too long to be a command.\n"
    );
    serving.join().expect("the serving thread");
    assert_eq!(events.try_iter().count(), 2);
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn the_application_in_front_is_described_by_name_with_what_a_tap_would_reach() {
    let (mut app, _client, root) = hosted("todo");
    let mut status = StatusSource::new();
    let home = root.join("launcher");
    assert_eq!(
        describe_front(
            std::slice::from_ref(&app),
            app.id,
            &home,
            &mut status,
            kobo_ui::Appearance::Grey
        ),
        "error todo has not drawn a screen yet.\n"
    );
    app.screen = Some(a_button_and_a_line());
    let answer = describe_front(
        std::slice::from_ref(&app),
        app.id,
        &home,
        &mut status,
        kobo_ui::Appearance::Grey,
    );
    let said = kobod::developer::read_answer(&answer).expect("a whole answer");
    let metrics = crate::device_metrics();
    assert_eq!(
        said.lines().next(),
        Some(
            format!(
                "screen 7 of todo, panel {} by {}",
                metrics.width, metrics.height
            )
            .as_str()
        )
    );
    assert!(
        said.lines().any(|line| line.ends_with(" 41 Open")),
        "{said}"
    );
    assert!(
        said.lines()
            .any(|line| line.ends_with(" - A line of words")),
        "{said}"
    );
    // The way back the runtime drew for an application that is not the
    // launcher is on the panel too, and so is in the answer.
    assert!(
        said.lines()
            .any(|line| line.split(' ').nth(2) == Some("back")),
        "{said}"
    );
    assert_eq!(
        describe_front(
            std::slice::from_ref(&app),
            app.id + 1,
            &home,
            &mut status,
            kobo_ui::Appearance::Grey
        ),
        "error Nothing is on the panel.\n"
    );
    let _ignored = std::fs::remove_dir_all(root);
}

#[test]
fn a_tap_in_the_middle_of_a_described_rectangle_lands_on_it_however_the_reader_is_held() {
    let screen = a_button_and_a_line();
    let chrome = Chrome::with_back(true);
    let physical = super::metrics_for(&screen);
    for (orientation, turn) in [
        (Orientation::Portrait, LandscapeTurn::Clockwise),
        (Orientation::Landscape, LandscapeTurn::Clockwise),
        (Orientation::Landscape, LandscapeTurn::CounterClockwise),
    ] {
        let answer = describe_shown("todo", &screen, &chrome, orientation, turn);
        let said = kobod::developer::read_answer(&answer).expect("a whole answer");
        let line = said
            .lines()
            .find(|line| line.ends_with(" 41 Open"))
            .unwrap_or_else(|| panic!("no button in {said}"));
        let rect: Vec<i32> = line
            .split(' ')
            .nth(1)
            .expect("a rectangle")
            .split(',')
            .map(|number| number.parse().expect("a number"))
            .collect();
        let (x, y) = (rect[0] + rect[2] / 2, rect[1] + rect[3] / 2);
        // The point is on the panel, so the command that taps it is taken.
        assert!(
            x >= 0 && x < physical.width && y >= 0 && y < physical.height,
            "{line} is off the panel held {orientation:?} {turn:?}"
        );
        // And it is resolved the way the loop resolves a finger there.
        let (logical_x, logical_y) = kobo_ui::logical_point_with_turn(
            orientation,
            turn,
            physical.width,
            physical.height,
            x,
            y,
        );
        let layout = screen.layout_with(&physical.oriented(orientation), &chrome);
        assert_eq!(
            layout.hit_test(logical_x, logical_y),
            Some(ActionId(41)),
            "held {orientation:?} {turn:?}"
        );
    }
}
