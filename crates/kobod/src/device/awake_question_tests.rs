//! The keep-awake question: drawn over the application that asked, answered
//! by the owner's tap, and answered to the application exactly once.

use super::text_field_tests::hosted;
use super::{
    answer_awake, answer_keep_awake, ask_to_keep_awake, session_ceiling, shown_screen, visible,
    Hosted, Tap, AWAKE_CANCEL, AWAKE_OK,
};
use kobo_hal::touch::TouchEvent;
use kobo_policy::{Backends, Capability, Declared, DeviceServices, PowerPolicy};
use kobo_protocol::{DenyReason, DeviceRequest, DeviceResult, Message};
use kobo_ui::{ActionId, Chrome};
use std::path::Path;
use std::time::{Duration, Instant};

/// Taps the centre of what sends `action` on the question as the panel
/// shows it, bar and all, or the top left corner of the panel when `action`
/// is `None`.
fn tap(
    app: &mut Hosted,
    root: &Path,
    holds: &mut kobod::awake::Holds,
    action: Option<ActionId>,
) -> Tap {
    let drawn = visible(app).expect("the question is drawn");
    let chrome = Chrome::for_screen(&drawn, false, None);
    let screen = shown_screen(app, drawn, &chrome);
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
        Some(&screen),
        &chrome,
        kobo_ui::LandscapeTurn::Clockwise,
        root,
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
    assert_eq!(
        tap(&mut app, &root, &mut holds, Some(AWAKE_OK)),
        Tap::Redraw
    );
    assert_eq!(
        answer(&mut client, 7),
        DeviceResult::Granted { seconds: 960 }
    );
    assert!(app.asking_awake.is_none());
    assert!(holds.holds("frame", Instant::now()));
    let _ = std::fs::remove_dir_all(root);
}

/// A clock or a cue sheet fills the panel by choosing a large size of type.
/// The question is Cobalt's, so it is set the same over that page as over any.
#[test]
fn the_question_is_the_same_size_over_a_page_of_large_type() {
    let drawn_over = |scale| {
        let (mut app, _client, root) = hosted("bookclock");
        app.screen = Some(kobo_ui::Screen::new(1, Vec::new()).with_text_scale(scale));
        ask_to_keep_awake(&mut app, 7, 960);
        let screen = visible(&app).expect("the question is drawn");
        let _ = std::fs::remove_dir_all(root);
        let chrome = Chrome::for_screen(&screen, false, None);
        (
            screen.text_scale,
            screen
                .layout_with(&super::metrics_for(&screen), &chrome)
                .rect_of_action(AWAKE_OK),
        )
    };
    let usual = drawn_over(None);
    assert!(usual.1.is_some());
    assert_eq!(drawn_over(Some(kobo_ui::TextScale::Largest)), usual);
}

#[test]
fn cancel_leaves_sleep_as_it_was_and_says_no_to_the_application() {
    let (mut app, mut client, root) = hosted("tailscale");
    let mut holds = kobod::awake::Holds::default();
    ask_to_keep_awake(&mut app, 3, 3600);
    assert_eq!(
        tap(&mut app, &root, &mut holds, Some(AWAKE_CANCEL)),
        Tap::Redraw
    );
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
    assert_eq!(tap(&mut app, &root, &mut holds, None), Tap::Handled);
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
    assert_eq!(
        tap(&mut app, &root, &mut holds, Some(AWAKE_OK)),
        Tap::Redraw
    );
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

#[test]
fn a_question_asked_before_the_application_drew_answers_where_its_buttons_are_drawn() {
    // Birds asks as it opens, before its first screen, so the question goes
    // up over a bare page that the shell gives a bar. The bar moves the
    // question down the panel, and the tap has to find OK where it is drawn.
    let (mut app, mut client, root) = hosted("birds");
    assert!(app.screen.is_none(), "nothing drawn yet");
    let mut holds = kobod::awake::Holds::default();
    ask_to_keep_awake(&mut app, 4, 60);
    let drawn = visible(&app).expect("the question is drawn");
    let chrome = Chrome::for_screen(&drawn, false, None);
    let shown = shown_screen(&app, drawn.clone(), &chrome);
    assert!(
        drawn.top_bar.is_none() && shown.top_bar.is_some(),
        "the shell adds a bar"
    );
    let at = |screen: &kobo_ui::Screen| {
        screen
            .layout_with(&super::metrics_for(screen), &chrome)
            .rect_of_action(AWAKE_OK)
            .expect("OK is drawn")
    };
    let (bare, on_panel) = (at(&drawn), at(&shown));
    assert!(on_panel.y > bare.y, "the bar moves the question down");
    // The lowest third of OK as drawn, which the bare layout put outside it.
    let x = u32::try_from(on_panel.x + on_panel.width / 2).expect("on the panel");
    let y = u32::try_from(on_panel.y + on_panel.height * 5 / 6).expect("on the panel");
    let tapped = answer_awake(
        &mut app,
        TouchEvent::Up { x, y },
        Some(&shown),
        &chrome,
        kobo_ui::LandscapeTurn::Clockwise,
        &root,
        &mut holds,
    )
    .expect("the tap is routed");
    assert_eq!(tapped, Tap::Redraw);
    assert_eq!(
        answer(&mut client, 4),
        DeviceResult::Granted { seconds: 60 }
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cancel_is_remembered_so_the_next_renewal_does_not_ask_again() {
    let (mut app, mut client, root) = hosted("birds");
    let mut holds = kobod::awake::Holds::default();
    ask_to_keep_awake(&mut app, 2, 60);
    assert_eq!(
        tap(&mut app, &root, &mut holds, Some(AWAKE_CANCEL)),
        Tap::Redraw
    );
    assert_eq!(
        answer(&mut client, 2),
        DeviceResult::Denied(DenyReason::PolicyRejected)
    );
    assert_eq!(
        holds.ask("birds", 60, Instant::now()),
        kobod::awake::Ask::Refused
    );
    let _ = std::fs::remove_dir_all(root);
}

/// The services as the runtime builds them on a reader. They are never told
/// the battery here, as on a reader where no application reads it, so what
/// the battery does to a hold comes from the holds alone.
fn services() -> DeviceServices {
    DeviceServices::new(
        Declared::all(),
        PowerPolicy::DEFAULT,
        Backends::with([Capability::KeepAwake]),
    )
}

/// Frame asks, as it does with every photo, and is answered at once.
fn renew(
    app: &mut Hosted,
    client: &mut std::os::unix::net::UnixStream,
    root: &Path,
    holds: &mut kobod::awake::Holds,
    request_id: u32,
    now: Instant,
) -> DeviceResult {
    let result = answer_keep_awake(
        app,
        request_id,
        &DeviceRequest::KeepAwake { seconds: 960 },
        &services(),
        root,
        holds,
        now,
    )
    .expect("a renewal is answered without the owner");
    app.answer(request_id, result);
    answer(client, request_id)
}

/// Frame opened at 23 percent and the owner said yes.
fn frame_held_at_23_percent() -> (
    Hosted,
    std::os::unix::net::UnixStream,
    std::path::PathBuf,
    kobod::awake::Holds,
) {
    let (mut app, mut client, root) = hosted("frame");
    let mut holds = kobod::awake::Holds::default();
    assert_eq!(holds.observe_battery(23, false), None);
    assert_eq!(
        answer_keep_awake(
            &mut app,
            1,
            &DeviceRequest::KeepAwake { seconds: 960 },
            &services(),
            &root,
            &mut holds,
            Instant::now(),
        ),
        None,
        "the owner is asked first"
    );
    assert_eq!(
        tap(&mut app, &root, &mut holds, Some(AWAKE_OK)),
        Tap::Redraw
    );
    assert_eq!(
        answer(&mut client, 1),
        DeviceResult::Granted { seconds: 960 }
    );
    (app, client, root, holds)
}

#[test]
fn a_hold_granted_at_23_percent_ends_at_the_floor_on_battery_and_the_app_is_told_at_its_next_ask() {
    let (mut app, mut client, root, mut holds) = frame_held_at_23_percent();
    let now = Instant::now();
    assert_eq!(holds.observe_battery(15, false), None);
    assert!(holds.holds("frame", now), "15 percent is still allowed");
    assert_eq!(
        holds.observe_battery(14, false),
        Some(kobod::awake::Turn::Ended)
    );
    assert!(!holds.holds("frame", now), "auto-sleep counts again");
    assert_eq!(
        renew(&mut app, &mut client, &root, &mut holds, 2, now),
        DeviceResult::Denied(DenyReason::WithheldForBattery),
        "told as a request refused for the battery is, which is what Frame's low battery line reads"
    );
    assert!(app.asking_awake.is_none(), "the owner is not asked again");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_hold_ended_for_the_battery_comes_back_when_charging_starts_and_the_app_is_told_without_a_question(
) {
    let (mut app, mut client, root, mut holds) = frame_held_at_23_percent();
    let now = Instant::now();
    let _ = holds.observe_battery(14, false);
    assert_eq!(
        renew(&mut app, &mut client, &root, &mut holds, 2, now),
        DeviceResult::Denied(DenyReason::WithheldForBattery)
    );
    assert_eq!(
        holds.observe_battery(13, true),
        Some(kobod::awake::Turn::Restored)
    );
    assert!(holds.holds("frame", now));
    assert_eq!(
        renew(&mut app, &mut client, &root, &mut holds, 3, now),
        DeviceResult::Granted { seconds: 960 }
    );
    assert!(app.asking_awake.is_none(), "no second question");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_session_limit_counts_again_from_when_the_battery_ends_the_hold() {
    let (_app, _client, root, mut holds) = frame_held_at_23_percent();
    let limit = Duration::from_secs(2 * 60 * 60);
    let opened = Instant::now();
    let mut ceiling = opened + limit;
    let mut now = opened;
    // Three hours of a frame renewing its hold with every photo, the loop
    // turning every two seconds, and nobody touching the reader.
    let ended = opened + Duration::from_secs(3 * 60 * 60);
    while now < ended {
        assert!(matches!(
            holds.ask("frame", 960, now),
            kobod::awake::Ask::Granted(_)
        ));
        ceiling = session_ceiling(ceiling, now, holds.holds("frame", now), limit);
        assert!(now < ceiling, "the hold keeps the session open");
        now += Duration::from_secs(2);
    }
    let _ = holds.observe_battery(14, false);
    // The loop goes on turning, and Frame goes on asking.
    let last_held = ceiling;
    while now < ended + limit {
        let _ = holds.ask("frame", 960, now);
        ceiling = session_ceiling(ceiling, now, holds.holds("frame", now), limit);
        now += Duration::from_secs(2);
    }
    assert_eq!(ceiling, last_held, "nothing moved it after the hold ended");
    // Set by the last turn that held, one turn before the battery ended it.
    let last_turn = ended
        .checked_sub(Duration::from_secs(2))
        .expect("after the reader started");
    assert_eq!(ceiling, last_turn + limit);
    assert!(now >= ceiling, "the session limit is reached two hours on");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn letting_go_on_a_low_battery_is_honoured_so_a_charger_does_not_bring_the_hold_back() {
    let (mut app, mut client, root, mut holds) = frame_held_at_23_percent();
    let now = Instant::now();
    let _ = holds.observe_battery(14, false);
    let result = answer_keep_awake(
        &mut app,
        2,
        &DeviceRequest::AllowSleep,
        &services(),
        &root,
        &mut holds,
        now,
    )
    .expect("answered at once");
    app.answer(2, result);
    assert_eq!(answer(&mut client, 2), DeviceResult::Done);
    let _ = holds.observe_battery(14, true);
    assert!(!holds.holds("frame", now));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_first_ask_below_the_floor_is_refused_for_the_battery_without_asking_the_owner() {
    let (mut app, mut client, root) = hosted("frame");
    let mut holds = kobod::awake::Holds::default();
    let _ = holds.observe_battery(13, false);
    assert_eq!(
        renew(&mut app, &mut client, &root, &mut holds, 1, Instant::now()),
        DeviceResult::Denied(DenyReason::WithheldForBattery)
    );
    assert!(app.asking_awake.is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_yes_tapped_after_the_battery_fell_is_answered_as_a_low_battery_and_kept_for_the_charger() {
    let (mut app, mut client, root) = hosted("frame");
    let mut holds = kobod::awake::Holds::default();
    let _ = holds.observe_battery(16, false);
    ask_to_keep_awake(&mut app, 1, 960);
    let _ = holds.observe_battery(14, false);
    assert_eq!(
        tap(&mut app, &root, &mut holds, Some(AWAKE_OK)),
        Tap::Redraw
    );
    assert_eq!(
        answer(&mut client, 1),
        DeviceResult::Denied(DenyReason::WithheldForBattery)
    );
    let _ = holds.observe_battery(14, true);
    assert!(holds.holds("frame", Instant::now()));
    let _ = std::fs::remove_dir_all(root);
}

/// The application's first ask since it was opened, as the runtime answers
/// it: at once, or `None` when the owner has to be asked.
fn first_ask(
    app: &mut Hosted,
    root: &Path,
    holds: &mut kobod::awake::Holds,
) -> Option<DeviceResult> {
    answer_keep_awake(
        app,
        9,
        &DeviceRequest::KeepAwake { seconds: 960 },
        &services(),
        root,
        holds,
        Instant::now(),
    )
}

#[test]
fn an_application_the_owner_said_yes_to_is_not_asked_about_when_it_is_opened_again() {
    let (mut app, mut client, root) = hosted("frame");
    let mut holds = kobod::awake::Holds::default();
    assert_eq!(first_ask(&mut app, &root, &mut holds), None);
    assert_eq!(
        tap(&mut app, &root, &mut holds, Some(AWAKE_OK)),
        Tap::Redraw
    );
    let _ = answer(&mut client, 9);
    // Closed, and the whole session with it.
    holds.forget("frame");
    let mut holds = kobod::awake::Holds::default();
    assert_eq!(
        first_ask(&mut app, &root, &mut holds),
        Some(DeviceResult::Granted { seconds: 960 })
    );
    assert!(app.asking_awake.is_none(), "nothing covers the page");
    assert!(holds.holds("frame", Instant::now()));
    // A yes to one application is no yes to another.
    let (mut other, _other_client, other_root) = hosted("birds");
    assert_eq!(first_ask(&mut other, &root, &mut holds), None);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(other_root);
}

#[test]
fn cancel_is_not_written_down_so_the_next_time_it_is_opened_the_owner_can_say_yes() {
    let (mut app, mut client, root) = hosted("frame");
    let mut holds = kobod::awake::Holds::default();
    assert_eq!(first_ask(&mut app, &root, &mut holds), None);
    let _ = tap(&mut app, &root, &mut holds, Some(AWAKE_CANCEL));
    let _ = answer(&mut client, 9);
    assert!(kobod::awake::agreed(&root).is_empty());
    holds.forget("frame");
    assert_eq!(first_ask(&mut app, &root, &mut holds), None);
    assert!(app.asking_awake.is_some());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_yes_that_is_written_down_still_waits_for_the_battery() {
    let (mut app, _client, root) = hosted("frame");
    kobod::awake::agree(&root, "frame", "Frame").expect("written down");
    let mut holds = kobod::awake::Holds::default();
    let _ = holds.observe_battery(13, false);
    assert_eq!(
        first_ask(&mut app, &root, &mut holds),
        Some(DeviceResult::Denied(DenyReason::WithheldForBattery))
    );
    assert!(!holds.holds("frame", Instant::now()));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_yes_taken_back_in_settings_ends_the_hold_of_an_application_that_is_still_open() {
    let (mut app, mut client, root) = hosted("frame");
    let mut holds = kobod::awake::Holds::default();
    assert_eq!(first_ask(&mut app, &root, &mut holds), None);
    let _ = tap(&mut app, &root, &mut holds, Some(AWAKE_OK));
    let _ = answer(&mut client, 9);
    assert!(holds.holds("frame", Instant::now()));
    // Settings writes the list without it.
    holds.settle(&[]);
    assert!(!holds.holds("frame", Instant::now()));
    let _ = std::fs::remove_dir_all(root);
}
