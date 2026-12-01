//! A key pressed on a keyboard connected to the reader, and how it travels.
//!
//! The runtime owns the keyboard as it owns the touch panel: it reads the raw
//! codes, keeps track of what is held, applies the layout, and tells the one
//! application in front what was typed. An application never sees a scancode,
//! so a layout fixed in the runtime is fixed for every application at once.
//!
//! Everything here is on a tag of its own inside protocol 18, so no existing
//! frame changes shape. See [`crate::KEYBOARD_VERSION`] for who is sent one.

use super::{ProtocolError, Reader};

/// What one press of a key means.
///
/// A character is already the character: shift, caps lock and the layout have
/// been applied, so `Shift` and `5` arrive as `%` and nothing else. The named
/// keys are the ones that edit and move, which no character stands for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    /// Something to type. Never a control character: Enter and Tab are keys
    /// of their own, so an application that inserts every character it is
    /// handed cannot be made to insert a line break it did not mean to.
    Character(char),
    Enter,
    Backspace,
    /// Forward delete, where a keyboard has one.
    Delete,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

/// What was held down while the key was pressed.
///
/// Shift is reported even though a character already has it applied, because
/// Shift with an arrow or with Enter is a different request from the key
/// alone, and only the application knows what it means there.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "four independent keys, each either held or not"
)]
pub struct KeyModifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    /// The key between Control and Alt: Command, Windows or Super, by
    /// whichever name the keyboard prints on it.
    pub command: bool,
}

impl KeyModifiers {
    /// Nothing held.
    pub const NONE: Self = Self {
        shift: false,
        control: false,
        alt: false,
        command: false,
    };

    /// Whether the press is a shortcut rather than something to type.
    ///
    /// Shift alone is not: it is how a capital is typed.
    #[must_use]
    pub const fn is_shortcut(self) -> bool {
        self.control || self.alt || self.command
    }
}

/// One press of one key.
///
/// Releases are not sent. Nothing an application does on this panel waits for
/// a finger to lift, and half the frames would say nothing it could act on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyPress {
    pub key: Key,
    pub modifiers: KeyModifiers,
    /// Whether this is the keyboard repeating a key that is being held,
    /// rather than a press of its own. A panel that takes a tenth of a second
    /// to draw a letter falls behind a held key, so an application may treat
    /// repeats differently from presses, or ignore them.
    pub repeat: bool,
}

impl KeyPress {
    /// A press of `key` with nothing held.
    #[must_use]
    pub const fn plain(key: Key) -> Self {
        Self {
            key,
            modifiers: KeyModifiers::NONE,
            repeat: false,
        }
    }

    /// A press of the key that types `character`, with nothing held.
    #[must_use]
    pub const fn character(character: char) -> Self {
        Self::plain(Key::Character(character))
    }

    /// The character this press types, when it types one.
    ///
    /// `None` for the named keys and for a shortcut, so `Control` and `S`
    /// is never mistaken for the letter.
    #[must_use]
    pub const fn typed(&self) -> Option<char> {
        match self.key {
            Key::Character(character) if !self.modifiers.is_shortcut() => Some(character),
            _ => None,
        }
    }
}

const SHIFT: u8 = 1;
const CONTROL: u8 = 1 << 1;
const ALT: u8 = 1 << 2;
const COMMAND: u8 = 1 << 3;
const REPEAT: u8 = 1 << 4;
const KNOWN_FLAGS: u8 = SHIFT | CONTROL | ALT | COMMAND | REPEAT;

const fn key_tag(key: Key) -> u8 {
    match key {
        Key::Character(_) => 0,
        Key::Enter => 1,
        Key::Backspace => 2,
        Key::Delete => 3,
        Key::Tab => 4,
        Key::Escape => 5,
        Key::Left => 6,
        Key::Right => 7,
        Key::Up => 8,
        Key::Down => 9,
        Key::Home => 10,
        Key::End => 11,
        Key::PageUp => 12,
        Key::PageDown => 13,
    }
}

/// Whether `character` is one a key press may carry.
fn typeable(character: char) -> bool {
    !character.is_control()
}

/// How many bytes `press` takes on the wire.
pub(super) fn encoded_len(press: &KeyPress) -> Result<usize, ProtocolError> {
    match press.key {
        Key::Character(character) if !typeable(character) => {
            Err(ProtocolError::InvalidValue("key character"))
        }
        Key::Character(_) => Ok(6),
        _ => Ok(2),
    }
}

pub(super) fn push(output: &mut Vec<u8>, press: &KeyPress) {
    output.push(key_tag(press.key));
    if let Key::Character(character) = press.key {
        output.extend_from_slice(&u32::from(character).to_be_bytes());
    }
    let mut flags = 0;
    for (held, bit) in [
        (press.modifiers.shift, SHIFT),
        (press.modifiers.control, CONTROL),
        (press.modifiers.alt, ALT),
        (press.modifiers.command, COMMAND),
        (press.repeat, REPEAT),
    ] {
        if held {
            flags |= bit;
        }
    }
    output.push(flags);
}

pub(super) fn read(reader: &mut Reader<'_>) -> Result<KeyPress, ProtocolError> {
    let key = match reader.u8()? {
        0 => {
            let character = char::from_u32(reader.u32()?)
                .filter(|character| typeable(*character))
                .ok_or(ProtocolError::InvalidValue("key character"))?;
            Key::Character(character)
        }
        1 => Key::Enter,
        2 => Key::Backspace,
        3 => Key::Delete,
        4 => Key::Tab,
        5 => Key::Escape,
        6 => Key::Left,
        7 => Key::Right,
        8 => Key::Up,
        9 => Key::Down,
        10 => Key::Home,
        11 => Key::End,
        12 => Key::PageUp,
        13 => Key::PageDown,
        _ => return Err(ProtocolError::InvalidValue("key")),
    };
    let flags = reader.u8()?;
    if flags & !KNOWN_FLAGS != 0 {
        return Err(ProtocolError::InvalidValue("key flags"));
    }
    Ok(KeyPress {
        key,
        modifiers: KeyModifiers {
            shift: flags & SHIFT != 0,
            control: flags & CONTROL != 0,
            alt: flags & ALT != 0,
            command: flags & COMMAND != 0,
        },
        repeat: flags & REPEAT != 0,
    })
}
