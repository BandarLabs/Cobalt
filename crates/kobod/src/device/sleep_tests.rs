use super::{
    called_back, hand_to, input_waiting, Applied, CoverWatch, Event, HeldAnswers, STOPPING,
};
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
fn only_the_button_the_cover_or_a_stop_calls_off_a_sleep_that_has_begun() {
    use kobo_hal::gpio::{Button, GpioEvent};
    let (sender, events) = mpsc::channel();
    let mut cover = CoverWatch {
        sensor: None,
        last: None,
    };
    let press = |button, pressed| Event::Gpio(GpioEvent::Button { button, pressed });
    // A thumb on the glass, the touch controller letting go of it as it is
    // told to sleep, a page button, and the release of the press that asked.
    for ignored in [
        Event::Touch(TouchEvent::Down { x: 40, y: 900 }),
        Event::Touch(TouchEvent::Cancel),
        press(Button::Page193, true),
        press(Button::Power, false),
    ] {
        sender.send(ignored).expect("an open queue");
    }
    sender.send(Event::TaskReady).expect("an open queue");
    assert_eq!(called_back(&events, &sender, &mut cover), None);
    // They are gone, and what was for the loop is still there for it.
    assert!(matches!(events.try_recv(), Ok(Event::TaskReady)));
    assert!(events.try_recv().is_err());

    sender
        .send(press(Button::Power, true))
        .expect("an open queue");
    assert!(called_back(&events, &sender, &mut cover).is_some());
    assert_eq!(called_back(&events, &sender, &mut cover), None);

    sender.send(Event::Stopping(15)).expect("an open queue");
    assert_eq!(called_back(&events, &sender, &mut cover), Some(STOPPING));
    assert!(matches!(events.try_recv(), Ok(Event::Stopping(15))));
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
fn reading_the_card_is_done_beside_the_loop_and_is_not_counted_as_waiting_on_the_network() {
    use super::Beside;
    use kobo_protocol::{DeviceRequest, DeviceResult, UpdateChannel};
    let lookup = DeviceRequest::LookupWord {
        word: "Lantern".to_owned(),
        language: Some("en".to_owned()),
    };
    for request in [DeviceRequest::ListLibrary, lookup] {
        assert_eq!(Beside::of(&request), Beside::Card);
        let work = super::answered_later(&request, UpdateChannel::Stable).expect("work");
        // This computer has no card and no dictionaries, and is told so in
        // the same words the services would use.
        let (answer, refreshed, stop) = work();
        assert!(refreshed.is_none() && stop.is_none());
        match answer {
            DeviceResult::Library { entries, truncated } => {
                assert!(entries.is_empty() && !truncated);
            }
            DeviceResult::Dictionary { word, entries } => {
                assert_eq!(word, "Lantern");
                assert!(entries.is_empty());
            }
            other => panic!("answered with {other:?}"),
        }
    }
    assert_eq!(Beside::of(&DeviceRequest::ReadAppLink), Beside::Network);
    assert_eq!(Beside::of(&DeviceRequest::ReadAppCatalog), Beside::Card);
    assert!(super::answered_later(&DeviceRequest::ReadAppCatalog, UpdateChannel::Stable).is_some());
    // Its answers have to be the state as it is when they are asked for.
    assert!(super::answered_later(&DeviceRequest::ListAudio, UpdateChannel::Stable).is_none());
}

#[test]
fn a_check_that_is_asked_for_is_made_at_once_and_one_that_is_not_waits_until_it_is_due() {
    // Asked on the third look: the wait ends there, long before it is due.
    let mut looks = 0;
    let started = Instant::now();
    let asked = super::wait_for_a_check(
        Duration::from_millis(2),
        || {
            looks += 1;
            looks == 3
        },
        || false,
    );
    assert!(asked);
    assert_eq!(looks, 3);
    assert!(started.elapsed() < Duration::from_secs(30));

    // Never asked: the wait ends when the check is due, and says so.
    let due = Instant::now() + Duration::from_millis(30);
    let asked =
        super::wait_for_a_check(Duration::from_millis(2), || false, || Instant::now() >= due);
    assert!(!asked);
    assert!(Instant::now() >= due);
}

#[test]
fn a_queued_cover_pulse_reaches_the_app_without_requesting_sleep() {
    use kobo_hal::cover::Magnet::{Absent, Present};

    let mut cover = super::CoverSleep::default();
    let now = Instant::now();
    let mut edges = Vec::new();
    let opened = cover
        .observe([Present, Absent].into_iter(), now, |message| {
            let Message::CoverChanged { magnet_present } = message else {
                panic!("expected a cover change");
            };
            edges.push(magnet_present);
            Ok(())
        })
        .unwrap();
    assert!(opened);
    assert_eq!(edges, [true, false]);
    assert_eq!(cover.ready(now + super::STATUS_POLL), None);
    assert_eq!(cover.wait(now), super::STATUS_POLL);
}

#[test]
fn only_a_steady_close_can_request_sleep_and_a_refusal_does_not_spin() {
    use super::{CoverSleep, COVER_SETTLE, STATUS_POLL};
    use kobo_hal::cover::Magnet::{Absent, Present};

    let mut cover = CoverSleep::default();
    let now = Instant::now();
    let almost = COVER_SETTLE - Duration::from_millis(1);
    assert!(!cover
        .observe([Present].into_iter(), now, |_| Ok(()))
        .unwrap());
    assert_eq!(cover.wait(now), COVER_SETTLE);
    assert_eq!(cover.ready(now + almost), None);
    assert_eq!(cover.wait(now + almost), Duration::from_millis(1));
    let again = now + almost;
    assert!(cover
        .observe([Absent, Present].into_iter(), again, |_| Ok(()))
        .unwrap());
    assert_eq!(cover.ready(now + COVER_SETTLE), None);
    assert_eq!(cover.ready(again + COVER_SETTLE), Some(again));
    assert_eq!(cover.wait(again + COVER_SETTLE), STATUS_POLL);
    assert_eq!(cover.ready(again + STATUS_POLL), Some(again));
    cover.clear();
    assert_eq!(cover.ready(again + STATUS_POLL), None);
}

#[test]
fn reopening_during_a_save_cancels_entry_before_the_wallpaper() {
    use kobo_hal::cover::Magnet::{Absent, Present};
    use kobod::power::{Conditions, Effect, Power, SleepReason, State, WakeReason};

    let mut cover = super::CoverSleep::default();
    let now = Instant::now();
    cover
        .observe([Present].into_iter(), now, |_| Ok(()))
        .unwrap();
    assert!(cover.ready(now + super::COVER_SETTLE).is_some());
    let conditions = Conditions {
        charging: false,
        usb_attached: false,
        terminal_open: false,
        keep_awake_until: 0,
        input_quiet: true,
        tasks_idle: true,
        panel_idle: true,
    };
    let mut power = Power::default();
    assert_eq!(
        power.begin(&[7], 0, SleepReason::Cover, conditions),
        Ok(Effect::Prepare { generation: 1 })
    );
    cover.clear();
    power.acknowledge(7, 1, true);
    if cover
        .observe([Absent].into_iter(), now + super::STATUS_POLL, |_| Ok(()))
        .unwrap()
    {
        assert_eq!(
            power.wake(WakeReason::Cover),
            Some(Effect::Resume {
                generation: 1,
                reason: WakeReason::Cover
            })
        );
    }
    assert_eq!(power.poll(25, conditions, true), None);
    assert_eq!(power.state(), State::Awake);
    assert_eq!(cover.ready(now + super::STATUS_POLL), None);
}

#[test]
fn only_returning_from_a_clara_bw_wallpaper_gets_a_clear() {
    use super::{clear_on_wake, Slept};
    use kobo_profile::{CLARA_BW_391, CLARA_BW_395, CLARA_COLOUR_393};

    let elapsed = Duration::from_secs(60);
    for wake in [
        Slept::Woke(elapsed, false),
        Slept::Woke(elapsed, true),
        Slept::Rested(elapsed),
    ] {
        assert!(clear_on_wake(&wake, &CLARA_BW_391));
        assert!(clear_on_wake(&wake, &CLARA_BW_395));
        assert!(!clear_on_wake(&wake, &CLARA_COLOUR_393));
    }
    for other in [
        Slept::Refresh,
        Slept::Wanted(""),
        Slept::Cannot(String::new()),
        Slept::Failed(String::new()),
    ] {
        assert!(!clear_on_wake(&other, &CLARA_BW_391));
    }
}
