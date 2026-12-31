//! Keep pairing codes on the reader. Applications only receive the final
//! Bluetooth state and cannot see a code or answer a comparison themselves.

use super::{
    appearance_of, metrics_for, scheme_now, ActionId, Chrome, DisplaySession, Event, GpioEvent,
    Hosted, Painter, Rect, Screen, Surface, TouchEvent,
};
use kobo_hal::bluetooth::{Bluetooth, Pairing};
use kobo_protocol::DeviceResult;
use kobo_ui::{ControlState, Emphasis, Node, NodeId};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

const PAIR: ActionId = ActionId(9101);
const CANCEL: ActionId = ActionId(9102);
const ERASE: ActionId = ActionId(9103);
const FIRST_DIGIT: u32 = 9110;

fn screen(name: &str, prompt: &Pairing<'_>) -> Screen {
    let (heading, instruction) = match prompt {
        Pairing::Enter { digits, .. } => (if digits.is_empty() { "Enter code" } else { digits.as_str() }, "Use the code shown on the device or in its instructions."),
        Pairing::Waiting => ("Pairing…", "Keep the device nearby and turned on."),
        Pairing::Type(pin) => (*pin, "Type this code on the other device and press Return."),
        Pairing::Compare(code) => (*code, "If the device shows a code, check that it matches. If it has no screen, check the device name. Then tap Pair."),
    };
    let mut nodes = vec![
        Node::Flex { id: NodeId(1) },
        Node::Text {
            id: NodeId(2),
            text: name.to_owned(),
            links: Vec::new(),
        },
        Node::Heading {
            id: NodeId(3),
            text: heading.to_owned(),
            level: 1,
        },
        Node::Text {
            id: NodeId(4),
            text: instruction.to_owned(),
            links: Vec::new(),
        },
    ];
    if let Pairing::Enter { .. } = prompt {
        let mut cells: Vec<_> = (1..=9)
            .map(|digit| kobo_ui::Cell::new(ActionId(FIRST_DIGIT + digit), digit.to_string()))
            .collect();
        cells.push(kobo_ui::Cell::new(ERASE, "Erase"));
        cells.push(kobo_ui::Cell::new(ActionId(FIRST_DIGIT), "0"));
        cells.push(kobo_ui::Cell::new(PAIR, "Pair"));
        nodes.push(Node::Grid {
            id: NodeId(5),
            columns: 3,
            square: false,
            cells,
        });
    } else if matches!(prompt, Pairing::Compare(_)) {
        nodes.push(Node::Button {
            id: NodeId(5),
            action: PAIR,
            label: "Pair".to_owned(),
            state: ControlState::Enabled,
            emphasis: Emphasis::Primary,
        });
    }
    nodes.push(Node::Button {
        id: NodeId(6),
        action: CANCEL,
        label: "Cancel".to_owned(),
        state: ControlState::Enabled,
        emphasis: Emphasis::Normal,
    });
    nodes.push(Node::Flex { id: NodeId(7) });
    Screen::new(0, nodes)
}

/// Keep a PIN as text until it is sent. For a printed PIN, 0042 and 42
/// are different codes.
fn edit_digits(prompt: &mut Pairing<'_>, action: Option<ActionId>) -> bool {
    let Pairing::Enter { digits, limit } = prompt else {
        return false;
    };
    if action == Some(ERASE) {
        digits.pop();
        return true;
    }
    if let Some(digit) = action
        .and_then(|id| id.0.checked_sub(FIRST_DIGIT))
        .and_then(|d| char::from_digit(d, 10))
    {
        if digits.len() < *limit {
            digits.push(digit);
        }
        return true;
    }
    action == Some(PAIR) && digits.is_empty()
}

fn interrupts(event: &Event, foreground: u64) -> bool {
    match event {
        Event::Stopping(_)
        | Event::Gpio(GpioEvent::Button {
            button: super::gpio::Button::Power,
            pressed: true,
        }) => true,
        Event::AppGone(id) => *id == foreground,
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn pair(
    radio: &Bluetooth,
    address: &str,
    app: &Hosted,
    display: &DisplaySession,
    whole: Rect,
    surface: &Surface,
    panel: &mut Painter,
    events: &Receiver<Event>,
    sender: &Sender<Event>,
) -> DeviceResult {
    let chrome = Chrome::with_back(false)
        .with_appearance(appearance_of(display))
        .with_scheme(scheme_now());
    let mut card = Surface::new(surface.width, surface.height);
    let mut held = Vec::new();
    let mut down = None;
    let mut layout = None;
    let mut reset = false;
    let orientation = app.orientation;
    let turn = app.landscape_turn;
    let result = radio.pair(address, |name, mut prompt| {
        let deadline = Instant::now() + Duration::from_secs(25);
        'redraw: loop {
            let needs_answer = matches!(prompt, Pairing::Compare(_) | Pairing::Enter { .. });
            if layout.is_none() || reset || !matches!(prompt, Pairing::Waiting) {
                let page = screen(name, &prompt);
                let metrics = metrics_for(&page);
                kobo_ui::render_oriented_with_turn(
                    &page,
                    &metrics,
                    &chrome,
                    &(),
                    &mut card,
                    None,
                    orientation,
                    turn,
                );
                if panel.paint_waiting(display, whole, &card).is_err() {
                    return false;
                }
                layout = Some(page.layout_with(&metrics.oriented(orientation), &chrome));
                down = None;
                reset = false;
            }
            let hit = |x, y| {
                let (x, y) = kobo_ui::logical_point_with_turn(
                    orientation,
                    turn,
                    crate::device_metrics().width,
                    crate::device_metrics().height,
                    i32::try_from(x).ok()?,
                    i32::try_from(y).ok()?,
                );
                layout.as_ref()?.hit_test(x, y)
            };
            loop {
                if held.len() >= 1024 || Instant::now() >= deadline {
                    return false;
                }
                let event = if needs_answer {
                    let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                        return false;
                    };
                    let Ok(event) = events.recv_timeout(left) else {
                        return false;
                    };
                    event
                } else if let Ok(event) = events.try_recv() {
                    event
                } else {
                    return true;
                };
                match event {
                    Event::Touch(TouchEvent::Down { x, y }, _) => down = hit(x, y),
                    Event::Touch(TouchEvent::Up { x, y }, _) => {
                        let action = down.take().filter(|a| Some(*a) == hit(x, y));
                        if action == Some(CANCEL) {
                            return false;
                        }
                        if edit_digits(&mut prompt, action) {
                            continue 'redraw;
                        }
                        if needs_answer && action == Some(PAIR) {
                            reset = true;
                            return true;
                        }
                    }
                    Event::Touch(TouchEvent::Move { .. }, _) => {}
                    Event::Touch(..) => down = None,
                    other if interrupts(&other, app.id) => {
                        held.push(other);
                        return false;
                    }
                    other => held.push(other),
                }
            }
        }
    });
    for event in held {
        let _ = sender.send(event);
    }
    if layout.is_some() {
        panel.clean_next();
        if panel.paint(display, whole, surface).is_err() {
            panel.clean_next();
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_ui::{DisplayMetrics, Orientation};
    #[test]
    fn a_pin_keeps_zeros_and_can_be_corrected() {
        let mut digits = String::new();
        let mut entry = Pairing::Enter {
            digits: &mut digits,
            limit: 4,
        };
        assert!(edit_digits(&mut entry, Some(PAIR)));
        for key in [0, 0, 4, 1, 9] {
            assert!(edit_digits(&mut entry, Some(ActionId(FIRST_DIGIT + key))));
        }
        assert!(edit_digits(&mut entry, Some(ERASE)));
        assert!(edit_digits(&mut entry, Some(ActionId(FIRST_DIGIT + 2))));
        assert!(!edit_digits(&mut entry, Some(PAIR)));
        assert_eq!(digits, "0042");
    }

    #[test]
    fn the_owner_can_answer_or_cancel_in_either_orientation() {
        let chrome = Chrome::with_back(false);
        for orientation in [Orientation::Portrait, Orientation::Landscape] {
            let metrics = DisplayMetrics::for_panel(1072, 1448, 300, kobo_ui::TextScale::default())
                .oriented(orientation);
            let mut digits = "000123".to_string();
            for prompt in [
                Pairing::Waiting,
                Pairing::Type("001234"),
                Pairing::Compare("001234"),
                Pairing::Enter {
                    digits: &mut digits,
                    limit: 6,
                },
            ] {
                let page = screen("Magic Keyboard", &prompt);
                let result = page.diagnostics(&metrics, &chrome);
                assert!(!result.has_errors(), "{:?}", result.issues);
                assert!(result.layout.rect_of_action(CANCEL).is_some());
                assert_eq!(
                    result.layout.rect_of_action(PAIR).is_some(),
                    matches!(prompt, Pairing::Compare(_) | Pairing::Enter { .. })
                );
            }
        }
    }
}
