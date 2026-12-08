//! The keep-awake question: drawn over the application that asked, answered
//! by the owner's tap, and answered to the application exactly once.

use super::text_field_tests::hosted;
use super::{answer_awake, ask_to_keep_awake, visible, Hosted, Tap, AWAKE_CANCEL, AWAKE_OK};
use kobo_hal::touch::TouchEvent;
use kobo_protocol::{DenyReason, DeviceResult, Message};
use kobo_ui::{ActionId, Chrome};
use std::time::Instant;

/// Taps the centre of what sends `action` on the question, or the top left
/// corner of the panel when `action` is `None`.
fn tap(app: &mut Hosted, holds: &mut kobod::awake::Holds, action: Option<ActionId>) -> Tap {
    let screen = visible(app).expect("the question is drawn");
    let chrome = Chrome::for_screen(&screen, false, None);
    let (x, y) = action.map_or((4, 4), |action| {
        let rect = screen
            .layout_with(&super::metrics_for(&screen), &chrome)
            .rect_of_action(action)
            .expect("the answer is drawn");
        (rect.x + rect.width / 2, rect.y + rect.height / 2)
    });
    let event = TouchEvent::Up {
        x: u32::try_from(x).expect("on the panel"),
        y: u32::try_from(y).expect("on the panel"),
    };
    answer_awake(
        app,
        event,
        &chrome,
        kobo_ui::LandscapeTurn::Clockwise,
        holds,
    )
    .expect("the tap is routed")
}

fn answer(client: &mut std::os::unix::net::UnixStream, request_id: u32) -> DeviceResult {
    let frame = kobo_protocol::read_from(client).expect("an answer");
    assert_eq!(
        frame.request_id, request_id,
        "answers the request it was asked"
    );
    let Message::DeviceResult(result) = frame.message else {
        panic!("a device answer: {:?}", frame.message)
    };
    result
}

#[test]
fn ok_lets_the_application_keep_the_reader_awake_and_answers_it_once() {
    let (mut app, mut client, root) = hosted("frame");
    let mut holds = kobod::awake::Holds::default();
    ask_to_keep_awake(&mut app, 7, 960);
    let drawn = format!("{:?}", visible(&app));
    assert!(drawn.contains("Turn off auto-sleep?"));
    assert!(drawn.contains("Auto-sleep will be off while Frame is in use."));
    assert_eq!(tap(&mut app, &mut holds, Some(AWAKE_OK)), Tap::Redraw);
    assert_eq!(
        answer(&mut client, 7),
        DeviceResult::Granted { seconds: 960 }
    );
    assert!(app.asking_awake.is_none());
    assert!(holds.holds("frame", Instant::now()));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cancel_leaves_sleep_as_it_was_and_says_no_to_the_application() {
    let (mut app, mut client, root) = hosted("tailscale");
    let mut holds = kobod::awake::Holds::default();
    ask_to_keep_awake(&mut app, 3, 3600);
    assert_eq!(tap(&mut app, &mut holds, Some(AWAKE_CANCEL)), Tap::Redraw);
    assert_eq!(
        answer(&mut client, 3),
        DeviceResult::Denied(DenyReason::PolicyRejected)
    );
    assert!(!holds.holds("tailscale", Instant::now()));
    assert!(app.asking_awake.is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_tap_beside_the_answers_leaves_the_question_up() {
    let (mut app, _client, root) = hosted("birds");
    let mut holds = kobod::awake::Holds::default();
    ask_to_keep_awake(&mut app, 5, 60);
    assert_eq!(tap(&mut app, &mut holds, None), Tap::Handled);
    assert!(app.asking_awake.is_some());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn asks_renewed_while_the_question_is_up_join_it_and_share_the_answer() {
    let (mut app, mut client, root) = hosted("birds");
    let mut holds = kobod::awake::Holds::default();
    ask_to_keep_awake(&mut app, 1, 60);
    let first = format!("{:?}", visible(&app));
    ask_to_keep_awake(&mut app, 2, 90);
    assert_eq!(
        format!("{:?}", visible(&app)),
        first,
        "the question stays put"
    );
    assert_eq!(tap(&mut app, &mut holds, Some(AWAKE_OK)), Tap::Redraw);
    assert_eq!(
        answer(&mut client, 1),
        DeviceResult::Granted { seconds: 90 }
    );
    assert_eq!(
        answer(&mut client, 2),
        DeviceResult::Granted { seconds: 90 }
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_two_answers_sit_side_by_side_with_ok_trailing() {
    let (mut app, _client, root) = hosted("frame");
    ask_to_keep_awake(&mut app, 1, 60);
    let screen = visible(&app).expect("the question is drawn");
    let chrome = Chrome::for_screen(&screen, false, None);
    let layout = screen.layout_with(&super::metrics_for(&screen), &chrome);
    let ok = layout.rect_of_action(AWAKE_OK).expect("OK");
    let cancel = layout.rect_of_action(AWAKE_CANCEL).expect("Cancel");
    assert_eq!(ok.y, cancel.y, "one row");
    assert!(
        cancel.x + cancel.width < ok.x,
        "a gap between them, Cancel first"
    );
    let _ = std::fs::remove_dir_all(root);
}
