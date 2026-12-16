//! The battery running out in the simulator, by the device's rules: the
//! warning over the application, and the empty battery screen it ends on.

use super::AppState;
use kobo_ui::{Node, NodeId, Screen};
use std::time::{Duration, Instant};

fn state_at(percent: u8, charging: bool) -> AppState {
    let state = AppState::default();
    AppState {
        drawn_screen: Screen::new(
            1,
            vec![Node::Heading {
                id: NodeId(1),
                text: "Frame".into(),
                level: 1,
            }],
        ),
        hardware: kobo_policy::DeviceState {
            battery_percent: percent,
            charging,
            ..state.hardware
        },
        ..state
    }
}

fn card_up(state: &AppState) -> Option<String> {
    state
        .notice
        .as_ref()
        .filter(|(_, opens, _)| *opens == kobod::notices::Opens::Battery)
        .map(|(_, _, card)| format!("{}: {}", card.heading, card.line))
}

#[test]
fn the_ten_percent_warning_goes_over_the_application_once_and_charging_takes_it_away() {
    let mut state = state_at(10, false);
    let now = Instant::now();
    let _ = state.tend_notices(now);
    assert_eq!(
        card_up(&state).as_deref(),
        Some("Battery 10%: Charge your Kobo soon.")
    );
    let gone = now + Duration::from_millis(kobod::notices::SHOWN_FOR_MS);
    let _ = state.tend_notices(gone);
    assert_eq!(card_up(&state), None);
    let _ = state.tend_notices(gone);
    assert_eq!(
        card_up(&state),
        None,
        "the warning came back at the same line"
    );
    state.hardware.battery_percent = 5;
    let _ = state.tend_notices(gone);
    assert_eq!(
        card_up(&state).as_deref(),
        Some("Battery 5%: Charge your Kobo now.")
    );
    state.hardware.charging = true;
    let _ = state.tend_notices(gone);
    let _ = state.tend_notices(gone);
    assert_eq!(card_up(&state), None, "a charger left the warning up");
}

#[test]
fn an_empty_battery_ends_the_session_on_the_empty_battery_screen() {
    let mut state = state_at(3, false);
    let now = Instant::now();
    let _ = state.tend_notices(now);
    assert!(
        !state.notice_chores.powered_off,
        "one reading powered it off"
    );
    let _ = state.tend_notices(now + kobod::battery::EMPTY_STANDS_FOR);
    assert!(state.notice_chores.powered_off);
    assert!(state
        .logs
        .iter()
        .any(|line| line.contains("the session ended and the reader powered off")));
}
