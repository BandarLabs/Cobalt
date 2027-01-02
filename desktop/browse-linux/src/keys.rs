//! What the engine calls the keys.

use gtk::gdk::{Key, ModifierType};

/// The name of a key that writes nothing.
pub fn name(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::Return | Key::KP_Enter | Key::ISO_Enter => "Enter",
        Key::Tab | Key::ISO_Left_Tab | Key::KP_Tab => "Tab",
        Key::BackSpace => "Backspace",
        Key::Escape => "Escape",
        Key::Delete | Key::KP_Delete => "Delete",
        Key::Home | Key::KP_Home => "Home",
        Key::End | Key::KP_End => "End",
        Key::Page_Up | Key::KP_Page_Up => "PageUp",
        Key::Page_Down | Key::KP_Page_Down => "PageDown",
        Key::Left | Key::KP_Left => "ArrowLeft",
        Key::Right | Key::KP_Right => "ArrowRight",
        Key::Up | Key::KP_Up => "ArrowUp",
        Key::Down | Key::KP_Down => "ArrowDown",
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F12 => "F12",
        _ => return None,
    })
}
/// Which others are held.
pub fn held(state: ModifierType) -> String {
    let all = [
        (ModifierType::SHIFT_MASK, 's'),
        (ModifierType::CONTROL_MASK, 'c'),
        (ModifierType::ALT_MASK, 'a'),
        (ModifierType::SUPER_MASK, 'm'),
    ];
    let held = all.into_iter().filter(|(m, _)| state.contains(*m));
    held.map(|(_, c)| c).collect()
}
/// What a letter means together with Ctrl. The engine knows the keys for
/// editing as they are with its command key.
pub fn with_ctrl(key: Key, state: ModifierType) -> Option<(String, String)> {
    let letter = key.to_unicode().filter(|c| !c.is_control())?;
    let letter = letter.to_lowercase().to_string();
    let held = held(state);
    Some(match "acxz".contains(&*letter) {
        true => (letter, held.replace('c', "m")),
        false => (letter, held),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capital_letter_is_no_function_key() {
        assert_eq!(name(Key::F), None);
        assert_eq!(name(Key::F5), Some("F5"));
        assert_eq!(name(Key::ISO_Left_Tab), Some("Tab"));
    }
    #[test]
    fn ctrl_edits_as_the_command_key_does_elsewhere() {
        let ctrl = ModifierType::CONTROL_MASK;
        let of = |key, state| with_ctrl(key, state).unwrap();
        assert_eq!(of(Key::c, ctrl), ("c".into(), "m".into()));
        assert_eq!(
            of(Key::Z, ctrl | ModifierType::SHIFT_MASK),
            ("z".into(), "sm".into())
        );
        assert_eq!(of(Key::b, ctrl), ("b".into(), "c".into()));
        assert_eq!(with_ctrl(Key::Control_L, ctrl), None);
    }
}
