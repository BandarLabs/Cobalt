use super::{hand_to, input_waiting, Applied, Event, HeldAnswers};
use kobo_hal::touch::TouchEvent;
use kobo_protocol::{Frame, Message, UpdateChannel};
use std::io::Read;
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn told_to_prepare() -> Frame {
    Frame {
        version: kobo_protocol::VERSION,
        request_id: 0,
        message: Message::PrepareSuspend { generation: 1 },
    }
}

#[test]
fn an_application_that_stops_reading_is_closed_and_the_caller_carries_on() {
    let (mut ours, mut theirs) = kobo_protocol::channel::pair().expect("a socket pair");
    ours.set_write_timeout(Some(Duration::from_millis(50)))
        .expect("a write limit");
    let mut look = ours.try_clone().expect("a second handle");
    look.set_read_timeout(Some(Duration::from_millis(1)))
        .expect("a read limit");
    // Nothing reads the other end, so the socket fills and a write times
    // out. From then on the socket is closed, which reads as its end.
    let frame = told_to_prepare();
    let mut closed = false;
    'filling: for _ in 0..2_000 {
        for _ in 0..500 {
            hand_to(&mut ours, "a stuck application", &frame);
        }
        if matches!(look.read(&mut [0_u8; 1]), Ok(0)) {
            closed = true;
            break 'filling;
        }
    }
    assert!(closed, "the socket was never closed");
    // The application's side sees the end too once it has read what was
    // sent, which is what tells the thread reading for it that it has gone.
    theirs
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a read limit");
    let mut sent = Vec::new();
    theirs
        .read_to_end(&mut sent)
        .expect("the end of the stream");
    assert!(!sent.is_empty());
}

#[test]
fn a_message_for_an_application_that_has_gone_ends_nothing() {
    let (mut ours, theirs) = kobo_protocol::channel::pair().expect("a socket pair");
    drop(theirs);
    hand_to(&mut ours, "a gone application", &told_to_prepare());
    hand_to(&mut ours, "a gone application", &told_to_prepare());
}

#[test]
fn looking_for_input_spends_touches_and_keeps_everything_else_for_the_loop() {
    let (sender, events) = mpsc::channel();
    let finished = || {
        Event::Updated(Applied {
            rest: crate::autoupdate::Plan {
                channel: UpdateChannel::Stable,
                apps: vec!["later".to_owned()],
                platform: None,
                asked: false,
            },
            updated: Some("notes".to_owned()),
        })
    };
    sender.send(finished()).expect("an open queue");
    assert!(
        !input_waiting(&events, &sender),
        "a finished update is not the owner"
    );
    sender
        .send(Event::Touch(TouchEvent::Cancel))
        .expect("an open queue");
    assert!(input_waiting(&events, &sender));
    // The touch is gone and the update is still there for the loop.
    assert!(!input_waiting(&events, &sender));
    match events.try_recv() {
        Ok(Event::Updated(applied)) => {
            assert_eq!(applied.updated.as_deref(), Some("notes"));
            assert_eq!(applied.rest.apps, vec!["later".to_owned()]);
        }
        _ => panic!("the finished update was lost"),
    }
}

#[test]
fn a_quick_answer_waits_behind_a_slow_one_and_they_go_out_in_the_order_asked() {
    use kobo_protocol::{DenyReason, DeviceResult};
    let quick = || DeviceResult::Done;
    let slow = || DeviceResult::Denied(DenyReason::Busy);
    let mut held = HeldAnswers::default();
    // With nothing outstanding an answer goes straight out.
    assert_eq!(held.now(1, quick()), Some(quick()));
    // Two slow requests, and a quick one asked after each.
    held.later(2);
    assert_eq!(held.now(3, quick()), None);
    held.later(4);
    assert_eq!(held.now(5, quick()), None);
    // The second slow one finishes first. Nothing may pass the first.
    assert!(held.ready(4, slow()).is_empty());
    // The first finishes, and everything goes in the order it was asked.
    assert_eq!(
        held.ready(2, slow()),
        vec![(2, slow()), (3, quick()), (4, slow()), (5, quick())]
    );
    // And the next answer goes straight out again.
    assert_eq!(held.now(6, quick()), Some(quick()));
}

#[test]
fn a_check_that_is_asked_for_is_made_at_once_and_one_that_is_not_waits_until_it_is_due() {
    // Asked on the third look: the wait ends there, long before it is due.
    let mut looks = 0;
    let started = Instant::now();
    let asked = super::wait_for_a_check(
        started + Duration::from_secs(3600),
        Duration::from_millis(2),
        || {
            looks += 1;
            looks == 3
        },
    );
    assert!(asked);
    assert_eq!(looks, 3);
    assert!(started.elapsed() < Duration::from_secs(30));

    // Never asked: the wait ends when the check is due, and says so.
    let due = Instant::now() + Duration::from_millis(30);
    let asked = super::wait_for_a_check(due, Duration::from_millis(2), || false);
    assert!(!asked);
    assert!(Instant::now() >= due);
}
