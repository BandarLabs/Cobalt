//! A keyboard connected to the reader.
//!
//! A Bluetooth keyboard reaches the kernel as an ordinary input node, created
//! when it connects and removed when it sleeps or leaves. The node's number
//! is whatever was free, and a keyboard that reconnects usually comes back
//! under a different one, so nothing here remembers a path: the list of input
//! devices is read again every [`RESCAN`], and any device that can type the
//! alphabet is a keyboard.
//!
//! Like the buttons, a keyboard is read without a grab. Inside a session
//! nothing else is listening, and a grab is one more thing to give back.
//!
//! ## Why the layout is here
//!
//! The kernel reports which key moved, not what it types. The reader has no
//! keymap of its own, so the step from a key to a character happens in
//! [`Decoder`], for every application at once. It knows one layout, the
//! American one, which is also the arrangement the keys drawn on the panel
//! use. A second layout is a second table here and nothing anywhere else.

use crate::gpio::bitmap_has;
use crate::touch::InputEvent32;
use kobo_abi::input::{self, EV_KEY, EV_SYN, SYN_DROPPED, SYN_REPORT};
use kobo_protocol::{Key, KeyModifiers, KeyPress};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// One evdev event is 16 bytes on this 32-bit target.
const EVENT_BYTES: usize = 16;
const READ_CHUNK_EVENTS: usize = 64;

/// How often the list of input devices is read again.
///
/// A keyboard takes several seconds to connect, so a second is not what
/// anybody waits for, and reading one short file once a second is nothing
/// next to drawing the panel.
const RESCAN: Duration = Duration::from_secs(1);

const DEVICES: &str = "/proc/bus/input/devices";

const KEY_ESC: u16 = 1;
const KEY_BACKSPACE: u16 = 14;
const KEY_TAB: u16 = 15;
const KEY_Q: u16 = 16;
const KEY_P: u16 = 25;
const KEY_ENTER: u16 = 28;
const KEY_LEFT_CONTROL: u16 = 29;
const KEY_A: u16 = 30;
const KEY_L: u16 = 38;
const KEY_LEFT_SHIFT: u16 = 42;
const KEY_Z: u16 = 44;
const KEY_M: u16 = 50;
const KEY_RIGHT_SHIFT: u16 = 54;
const KEY_LEFT_ALT: u16 = 56;
const KEY_SPACE: u16 = 57;
const KEY_CAPS_LOCK: u16 = 58;
const KEY_KEYPAD_ENTER: u16 = 96;
const KEY_RIGHT_CONTROL: u16 = 97;
const KEY_RIGHT_ALT: u16 = 100;
const KEY_HOME: u16 = 102;
const KEY_UP: u16 = 103;
const KEY_PAGE_UP: u16 = 104;
const KEY_LEFT: u16 = 105;
const KEY_RIGHT: u16 = 106;
const KEY_END: u16 = 107;
const KEY_DOWN: u16 = 108;
const KEY_PAGE_DOWN: u16 = 109;
const KEY_DELETE: u16 = 111;
const KEY_LEFT_COMMAND: u16 = 125;
const KEY_RIGHT_COMMAND: u16 = 126;

/// What each key types on an American keyboard, alone and with shift.
///
/// Letters are given in lower case; shift and caps lock are applied to them
/// in [`Decoder`], because caps lock raises a letter and leaves a digit alone.
/// The last rows are the number pad, read as its digits whatever num lock
/// says: a pad on a keyboard bought to write with is for numbers.
const LAYOUT: [(u16, char, char); 64] = [
    (2, '1', '!'),
    (3, '2', '@'),
    (4, '3', '#'),
    (5, '4', '$'),
    (6, '5', '%'),
    (7, '6', '^'),
    (8, '7', '&'),
    (9, '8', '*'),
    (10, '9', '('),
    (11, '0', ')'),
    (12, '-', '_'),
    (13, '=', '+'),
    (16, 'q', 'Q'),
    (17, 'w', 'W'),
    (18, 'e', 'E'),
    (19, 'r', 'R'),
    (20, 't', 'T'),
    (21, 'y', 'Y'),
    (22, 'u', 'U'),
    (23, 'i', 'I'),
    (24, 'o', 'O'),
    (25, 'p', 'P'),
    (26, '[', '{'),
    (27, ']', '}'),
    (30, 'a', 'A'),
    (31, 's', 'S'),
    (32, 'd', 'D'),
    (33, 'f', 'F'),
    (34, 'g', 'G'),
    (35, 'h', 'H'),
    (36, 'j', 'J'),
    (37, 'k', 'K'),
    (38, 'l', 'L'),
    (39, ';', ':'),
    (40, '\'', '"'),
    (41, '`', '~'),
    (43, '\\', '|'),
    (44, 'z', 'Z'),
    (45, 'x', 'X'),
    (46, 'c', 'C'),
    (47, 'v', 'V'),
    (48, 'b', 'B'),
    (49, 'n', 'N'),
    (50, 'm', 'M'),
    (51, ',', '<'),
    (52, '.', '>'),
    (53, '/', '?'),
    (KEY_SPACE, ' ', ' '),
    (55, '*', '*'),
    (71, '7', '7'),
    (72, '8', '8'),
    (73, '9', '9'),
    (74, '-', '-'),
    (75, '4', '4'),
    (76, '5', '5'),
    (77, '6', '6'),
    (78, '+', '+'),
    (79, '1', '1'),
    (80, '2', '2'),
    (81, '3', '3'),
    (82, '0', '0'),
    (83, '.', '.'),
    (98, '/', '/'),
    // The key beside the left shift on a keyboard with one more key than the
    // American arrangement. It has no American meaning, so it is given the
    // one its neighbour has rather than typing nothing.
    (86, '\\', '|'),
];

/// The keys that edit and move, which no character stands for.
const NAMED: [(u16, Key); 14] = [
    (KEY_ENTER, Key::Enter),
    (KEY_KEYPAD_ENTER, Key::Enter),
    (KEY_BACKSPACE, Key::Backspace),
    (KEY_DELETE, Key::Delete),
    (KEY_TAB, Key::Tab),
    (KEY_ESC, Key::Escape),
    (KEY_LEFT, Key::Left),
    (KEY_RIGHT, Key::Right),
    (KEY_UP, Key::Up),
    (KEY_DOWN, Key::Down),
    (KEY_HOME, Key::Home),
    (KEY_END, Key::End),
    (KEY_PAGE_UP, Key::PageUp),
    (KEY_PAGE_DOWN, Key::PageDown),
];

/// What a keyboard tells the runtime.
///
/// Wider than what an application is told, which is only ever a press. A
/// shortcut that is held, such as the one that moves between applications,
/// ends when its modifier is let go, and a keyboard that sleeps with one down
/// never sends that release at all. Both are the runtime's to act on and
/// neither is anything an application has a reading for, so they travel
/// beside the presses here and stop at the host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyEvent {
    /// A key that types or edits went down, or repeated.
    Press(KeyPress),
    /// Which modifiers are held now, said each time that changes.
    ///
    /// The whole set rather than the one key that moved, so a host that
    /// missed an event is put right by the next one, and so the two keys of
    /// a pair read as one: the second shift going down changes nothing.
    /// From [`Keyboards`] it is what is held on any keyboard, for the reason
    /// [`Together`] gives.
    Held(KeyModifiers),
    /// A keyboard went away with a shortcut's modifier held on it, so the
    /// release that would have ended the shortcut is not coming.
    Gone,
}

/// What is held on every connected keyboard, as one account for the host.
///
/// Each keyboard knows only its own keys, and a host that heard each of them
/// separately would take Shift pressed on a second keyboard for the first
/// one letting go of Alt, and a second keyboard switching off for the first
/// one leaving. So what the host hears is held is what is held on any of
/// them, and it hears that a keyboard has gone only when the keyboard was
/// holding Alt or Command, the two a shortcut is held open with. One that
/// leaves with nothing of the kind down takes nothing with it.
///
/// What a press carries is untouched by this: a letter is still raised only
/// by the Shift of the keyboard it was typed on.
#[derive(Debug, Default)]
pub struct Together {
    /// Each keyboard that has said anything, by the number its reader was
    /// given, with what it last said it holds.
    held: Vec<(u64, KeyModifiers)>,
}

impl Together {
    /// Takes one keyboard's account of what it holds, and returns what the
    /// host is to be told: what is held across all of them, if that changed.
    pub fn held(&mut self, keyboard: u64, modifiers: KeyModifiers) -> Option<KeyEvent> {
        let before = self.all();
        match self.held.iter_mut().find(|(known, _)| *known == keyboard) {
            Some((_, held)) => *held = modifiers,
            None => self.held.push((keyboard, modifiers)),
        }
        let after = self.all();
        (after != before).then_some(KeyEvent::Held(after))
    }

    /// Forgets a keyboard that went away, and returns what the host is to be
    /// told of it: that it went, if it took a shortcut's modifier with it,
    /// and otherwise what is still held if its going changed that.
    pub fn gone(&mut self, keyboard: u64) -> Option<KeyEvent> {
        let before = self.all();
        let own = self
            .held
            .iter()
            .position(|(known, _)| *known == keyboard)
            .map_or(KeyModifiers::NONE, |index| self.held.swap_remove(index).1);
        if own.alt || own.command {
            return Some(KeyEvent::Gone);
        }
        let after = self.all();
        (after != before).then_some(KeyEvent::Held(after))
    }

    fn all(&self) -> KeyModifiers {
        self.held
            .iter()
            .fold(KeyModifiers::NONE, |all, (_, held)| KeyModifiers {
                shift: all.shift || held.shift,
                control: all.control || held.control,
                alt: all.alt || held.alt,
                command: all.command || held.command,
            })
    }
}

/// Turns the keys a keyboard reports into what was typed.
///
/// One per keyboard, because what is held is the keyboard's own state: shift
/// down on one keyboard does not capitalise a letter typed on another.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per physical modifier key, each either down or up"
)]
pub struct Decoder {
    left_shift: bool,
    right_shift: bool,
    left_control: bool,
    right_control: bool,
    left_alt: bool,
    right_alt: bool,
    left_command: bool,
    right_command: bool,
    caps_lock: bool,
    lost: Lost,
}

/// Whether the kernel has said it threw events away, and how far the
/// recovery from that has got.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Lost {
    /// Nothing is missing.
    #[default]
    Nothing,
    /// Events were dropped, and what follows up to the end of the report is
    /// the tail of something whose start was not seen.
    Dropping,
    /// The report has ended. What is held is not known until it is asked
    /// for, and nothing is typed until it has been.
    Unknown,
}

impl Decoder {
    /// Takes one raw event and returns what it tells the runtime, if
    /// anything.
    ///
    /// A modifier going down or up changes what the next key means, and is
    /// reported only when it changes which modifiers are held. The release
    /// of any other key produces nothing. A key the layout has no meaning
    /// for is dropped rather than guessed at.
    pub fn push(&mut self, event: InputEvent32) -> Option<KeyEvent> {
        // The kernel keeps a queue for each reader and says so when it has
        // had to throw some of it away. A release lost that way would leave
        // shift or control held for ever, so nothing is believed from there
        // until the caller has asked what is really held.
        if (event.kind, event.code) == (EV_SYN, SYN_DROPPED) {
            self.lost = Lost::Dropping;
            return None;
        }
        if (event.kind, event.code) == (EV_SYN, SYN_REPORT) && self.lost == Lost::Dropping {
            self.lost = Lost::Unknown;
            return None;
        }
        if self.lost != Lost::Nothing || event.kind != EV_KEY {
            return None;
        }
        let down = event.value != 0;
        let before = self.modifiers();
        let held = match event.code {
            KEY_LEFT_SHIFT => Some(&mut self.left_shift),
            KEY_RIGHT_SHIFT => Some(&mut self.right_shift),
            KEY_LEFT_CONTROL => Some(&mut self.left_control),
            KEY_RIGHT_CONTROL => Some(&mut self.right_control),
            KEY_LEFT_ALT => Some(&mut self.left_alt),
            KEY_RIGHT_ALT => Some(&mut self.right_alt),
            KEY_LEFT_COMMAND => Some(&mut self.left_command),
            KEY_RIGHT_COMMAND => Some(&mut self.right_command),
            _ => None,
        };
        if let Some(held) = held {
            *held = down;
            let after = self.modifiers();
            return (after != before).then_some(KeyEvent::Held(after));
        }
        if event.code == KEY_CAPS_LOCK {
            // Toggled on the press and left alone by the release and by the
            // repeats of a key held too long.
            if event.value == 1 {
                self.caps_lock = !self.caps_lock;
            }
            return None;
        }
        // One is a press and two is the keyboard repeating a held key.
        // Anything else is a release, or a value this kernel does not send.
        let repeat = match event.value {
            1 => false,
            2 => true,
            _ => return None,
        };
        let modifiers = self.modifiers();
        let key = NAMED
            .iter()
            .find(|(code, _)| *code == event.code)
            .map(|(_, key)| *key)
            .or_else(|| {
                LAYOUT
                    .iter()
                    .find(|(code, _, _)| *code == event.code)
                    .map(|(_, plain, shifted)| {
                        // Caps lock raises letters only, and shift under caps
                        // lock lowers them again, as it does on a computer.
                        let raised = if plain.is_ascii_lowercase() {
                            modifiers.shift != self.caps_lock
                        } else {
                            modifiers.shift
                        };
                        Key::Character(if raised { *shifted } else { *plain })
                    })
            })?;
        Some(KeyEvent::Press(KeyPress {
            key,
            modifiers,
            repeat,
        }))
    }

    /// Whether events were lost and what is held has to be asked for before
    /// anything more is typed. See [`Self::resynchronize`].
    #[must_use]
    pub fn needs_resynchronization(&self) -> bool {
        self.lost == Lost::Unknown
    }

    /// Takes what is held from the keyboard itself, after events were lost.
    ///
    /// `held` answers for one key code. Caps lock is a state and not a key
    /// that is held, so it is left as it was: a press of it lost in the
    /// gap is a capital the writer will see and undo, where a shift stuck
    /// down is every letter capital with nothing on the keyboard to say why.
    ///
    /// Returns what is held when that is not what was held before the loss.
    /// A release among the lost events is otherwise one the runtime never
    /// hears of, and a shortcut it was holding open would stay open.
    pub fn resynchronize(&mut self, held: impl Fn(u16) -> bool) -> Option<KeyEvent> {
        let before = self.modifiers();
        self.left_shift = held(KEY_LEFT_SHIFT);
        self.right_shift = held(KEY_RIGHT_SHIFT);
        self.left_control = held(KEY_LEFT_CONTROL);
        self.right_control = held(KEY_RIGHT_CONTROL);
        self.left_alt = held(KEY_LEFT_ALT);
        self.right_alt = held(KEY_RIGHT_ALT);
        self.left_command = held(KEY_LEFT_COMMAND);
        self.right_command = held(KEY_RIGHT_COMMAND);
        self.lost = Lost::Nothing;
        let after = self.modifiers();
        (after != before).then_some(KeyEvent::Held(after))
    }

    /// Forgets everything held.
    ///
    /// For a keyboard that went away with a key down: its release never
    /// arrives, and a shift remembered from before would capitalise the first
    /// thing typed when it comes back.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    const fn modifiers(&self) -> KeyModifiers {
        KeyModifiers {
            shift: self.left_shift || self.right_shift,
            control: self.left_control || self.right_control,
            alt: self.left_alt || self.right_alt,
            command: self.left_command || self.right_command,
        }
    }
}

/// The raw events that type `press` on an American keyboard, as
/// `(code, value)` pairs in order: shift down if it is needed, the key down
/// and up, shift up.
///
/// The inverse of [`Decoder`], for the simulator and for tests, which type by
/// replaying events through the decoder the reader uses rather than by
/// handing an application a character it never had to earn. `None` for a
/// character no key of this layout types.
#[must_use]
pub fn events_for(key: Key) -> Option<Vec<(u16, i32)>> {
    let (code, shift) = match key {
        Key::Character(character) => LAYOUT.iter().find_map(|(code, plain, shifted)| {
            if *plain == character {
                Some((*code, false))
            } else if *shifted == character {
                Some((*code, true))
            } else {
                None
            }
        })?,
        named => (
            NAMED
                .iter()
                .find(|(_, key)| *key == named)
                .map(|(code, _)| *code)?,
            false,
        ),
    };
    let mut events = Vec::with_capacity(4);
    if shift {
        events.push((KEY_LEFT_SHIFT, 1));
    }
    events.push((code, 1));
    events.push((code, 0));
    if shift {
        events.push((KEY_LEFT_SHIFT, 0));
    }
    Some(events)
}

/// The code of a modifier key, by the name a script would use for it.
#[must_use]
pub fn modifier_code(name: &str) -> Option<u16> {
    match name {
        "shift" => Some(KEY_LEFT_SHIFT),
        "ctrl" | "control" => Some(KEY_LEFT_CONTROL),
        "alt" | "option" => Some(KEY_LEFT_ALT),
        "cmd" | "command" | "super" => Some(KEY_LEFT_COMMAND),
        _ => None,
    }
}

/// Whether a device with this key bitmap can type the alphabet.
///
/// Every letter, space and Enter. The reader's own button node reports a few
/// keys and one of them shares a code with a letter, and a page-turn remote
/// reports arrows and little else; neither is something to write with, and
/// neither has all of these.
fn types_the_alphabet(bitmap: &str, word_bits: u32) -> bool {
    (KEY_Q..=KEY_P)
        .chain(KEY_A..=KEY_L)
        .chain(KEY_Z..=KEY_M)
        .chain([KEY_SPACE, KEY_ENTER])
        .all(|code| bitmap_has(bitmap, code, word_bits))
}

/// The event node of every keyboard in the kernel's device list.
fn keyboards_from(content: &str, word_bits: u32) -> Vec<PathBuf> {
    content
        .split("\n\n")
        .filter_map(|block| {
            let bitmap = block
                .lines()
                .find_map(|line| line.strip_prefix("B: KEY="))?;
            if !types_the_alphabet(bitmap, word_bits) {
                return None;
            }
            let event = block
                .lines()
                .find_map(|line| line.strip_prefix("H: Handlers="))?
                .split_whitespace()
                .find(|handler| handler.starts_with("event"))?;
            Some(Path::new("/dev/input").join(event))
        })
        .collect()
}

/// The Clara reports a Bluetooth address in reverse byte order in UHID's
/// Uniq field. Match the actual typing node, even with two keyboards nearby.
#[cfg(feature = "device-write")]
pub(crate) fn bluetooth_keyboard(address: &str) -> bool {
    std::fs::read_to_string(DEVICES)
        .is_ok_and(|devices| keyboard_present(&devices, address, usize::BITS))
}

#[cfg(feature = "device-write")]
fn keyboard_present(devices: &str, address: &str, bits: u32) -> bool {
    let reversed = address.rsplit(':').collect::<Vec<_>>().join(":");
    devices.split("\n\n").any(|block| {
        block.lines().any(|line| {
            line.strip_prefix("U: Uniq=").is_some_and(|id| {
                id.eq_ignore_ascii_case(address) || id.eq_ignore_ascii_case(&reversed)
            })
        }) && !keyboards_from(block, bits).is_empty()
    })
}

#[cfg(all(test, feature = "device-write"))]
#[test]
fn the_clara_keyboard_belongs_to_the_selected_device() {
    let node = "U: Uniq=FF:EE:DD:CC:BB:AA\nH: Handlers=sysrq leds event3 perfmgr \nB: KEY=7 1 0 0 800 e080ffdf 1cfffff ffffffff fffffffe";
    assert!(keyboard_present(node, "aa:bb:cc:dd:ee:ff", 32));
    assert!(keyboard_present(node, "ff:ee:dd:cc:bb:aa", 32));
    assert!(!keyboard_present(node, "00:bb:cc:dd:ee:ff", 32));
    assert!(!keyboard_present(
        &node.replace("event3", ""),
        "aa:bb:cc:dd:ee:ff",
        32
    ));
}

/// Every keyboard connected right now, and every one that connects later.
///
/// Opened once for the session and never closed: the watcher thread ends
/// with the process, and a reader thread ends when its keyboard goes away.
pub struct Keyboards {
    events: Option<Receiver<KeyEvent>>,
}

impl Keyboards {
    /// Starts watching for keyboards.
    ///
    /// Cannot fail. A reader with no keyboard, or one whose kernel never
    /// creates a node for one, is a reader on which no key ever arrives.
    #[must_use]
    pub fn watch() -> Self {
        let (sender, events) = mpsc::channel();
        let open: Arc<Mutex<BTreeSet<PathBuf>>> = Arc::default();
        let together: Arc<Mutex<Together>> = Arc::default();
        thread::spawn(move || {
            // A number for each keyboard as it is found, because a path is
            // given again to whatever connects next.
            let mut found_so_far = 0_u64;
            loop {
                let found = std::fs::read_to_string(DEVICES)
                    .map(|content| keyboards_from(&content, usize::BITS))
                    .unwrap_or_default();
                for path in found {
                    let fresh = open
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(path.clone());
                    if fresh {
                        found_so_far += 1;
                        read_keyboard(&path, found_so_far, &sender, &open, &together);
                    }
                }
                thread::sleep(RESCAN);
            }
        });
        Self {
            events: Some(events),
        }
    }

    /// Hands the stream of events to a caller that multiplexes several
    /// sources. Returns `None` if it was already taken.
    pub fn take_events(&mut self) -> Option<Receiver<KeyEvent>> {
        self.events.take()
    }
}

/// Reads one keyboard on a thread of its own until it goes away.
fn read_keyboard(
    path: &Path,
    number: u64,
    sender: &Sender<KeyEvent>,
    open: &Arc<Mutex<BTreeSet<PathBuf>>>,
    together: &Arc<Mutex<Together>>,
) {
    // A node listed a moment before it can be opened is tried again at the
    // next scan, which is why a failure forgets the path rather than
    // keeping it.
    let Ok(mut device) = File::open(path) else {
        open.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(path);
        return;
    };
    let sender = sender.clone();
    let open = Arc::clone(open);
    let together = Arc::clone(together);
    let path = path.to_path_buf();
    thread::spawn(move || {
        let mut decoder = Decoder::default();
        let mut buffer = [0_u8; EVENT_BYTES * READ_CHUNK_EVENTS];
        // The read fails when the keyboard disconnects and its node is
        // removed. The path is then free to be found again, by this keyboard
        // or by another that is given the same number.
        while let Ok(read @ 1..) = device.read(&mut buffer) {
            for chunk in buffer[..read].chunks_exact(EVENT_BYTES) {
                let mut event = InputEvent32::decode(chunk).and_then(|event| decoder.push(event));
                if decoder.needs_resynchronization() {
                    // A keyboard that cannot be asked is taken to have
                    // nothing held, which is what it has almost always.
                    event = decoder.resynchronize(|code| {
                        input::key_is_pressed(&device, code).unwrap_or(false)
                    });
                }
                let sent = match event {
                    None => continue,
                    // Sent with the account still held, so two keyboards
                    // changing at once are heard in the order they were
                    // counted.
                    Some(KeyEvent::Held(modifiers)) => {
                        let mut together = together.lock().unwrap_or_else(PoisonError::into_inner);
                        together
                            .held(number, modifiers)
                            .map_or(Ok(()), |event| sender.send(event))
                    }
                    Some(event) => sender.send(event),
                };
                if sent.is_err() {
                    return;
                }
            }
        }
        open.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&path);
        // Said last: the release of a key that was down when the keyboard
        // slept is not coming.
        let mut together = together.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(event) = together.gone(number) {
            let _ignored = sender.send(event);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: u16, value: i32) -> InputEvent32 {
        InputEvent32 {
            kind: EV_KEY,
            code,
            value,
        }
    }

    fn typed(decoder: &mut Decoder, events: &[(u16, i32)]) -> Vec<KeyPress> {
        events
            .iter()
            .filter_map(|(code, value)| match decoder.push(key(*code, *value)) {
                Some(KeyEvent::Press(press)) => Some(press),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_letter_is_typed_on_the_press_and_not_again_on_the_release() {
        let mut decoder = Decoder::default();
        assert_eq!(
            typed(&mut decoder, &[(KEY_A, 1), (KEY_A, 0)]),
            vec![KeyPress::character('a')]
        );
    }

    #[test]
    fn shift_types_the_upper_row_and_says_that_it_was_held() {
        let mut decoder = Decoder::default();
        let presses = typed(
            &mut decoder,
            &[
                (KEY_LEFT_SHIFT, 1),
                (KEY_A, 1),
                (KEY_A, 0),
                (6, 1),
                (6, 0),
                (KEY_LEFT_SHIFT, 0),
                (6, 1),
            ],
        );
        let shifted = KeyModifiers {
            shift: true,
            ..KeyModifiers::NONE
        };
        assert_eq!(
            presses,
            vec![
                KeyPress {
                    key: Key::Character('A'),
                    modifiers: shifted,
                    repeat: false
                },
                KeyPress {
                    key: Key::Character('%'),
                    modifiers: shifted,
                    repeat: false
                },
                KeyPress::character('5'),
            ]
        );
    }

    #[test]
    fn caps_lock_raises_letters_and_leaves_digits_and_shift_lowers_them_again() {
        let mut decoder = Decoder::default();
        let presses = typed(
            &mut decoder,
            &[
                (KEY_CAPS_LOCK, 1),
                (KEY_CAPS_LOCK, 0),
                (KEY_A, 1),
                (2, 1),
                (KEY_RIGHT_SHIFT, 1),
                (KEY_A, 1),
                (KEY_RIGHT_SHIFT, 0),
                (KEY_CAPS_LOCK, 1),
                (KEY_A, 1),
            ],
        );
        let characters = presses.iter().map(|press| press.key).collect::<Vec<_>>();
        assert_eq!(
            characters,
            vec![
                Key::Character('A'),
                Key::Character('1'),
                Key::Character('a'),
                Key::Character('a'),
            ]
        );
    }

    #[test]
    fn a_held_key_repeats_and_says_that_it_is_repeating() {
        let mut decoder = Decoder::default();
        let presses = typed(
            &mut decoder,
            &[(KEY_BACKSPACE, 1), (KEY_BACKSPACE, 2), (KEY_BACKSPACE, 2)],
        );
        assert_eq!(
            presses.iter().map(|press| press.repeat).collect::<Vec<_>>(),
            vec![false, true, true]
        );
        assert!(presses.iter().all(|press| press.key == Key::Backspace));
    }

    #[test]
    fn control_alt_and_command_make_a_shortcut_rather_than_a_letter() {
        for (code, expected) in [
            (
                KEY_LEFT_CONTROL,
                KeyModifiers {
                    control: true,
                    ..KeyModifiers::NONE
                },
            ),
            (
                KEY_RIGHT_ALT,
                KeyModifiers {
                    alt: true,
                    ..KeyModifiers::NONE
                },
            ),
            (
                KEY_LEFT_COMMAND,
                KeyModifiers {
                    command: true,
                    ..KeyModifiers::NONE
                },
            ),
        ] {
            let mut decoder = Decoder::default();
            let presses = typed(
                &mut decoder,
                &[(code, 1), (31, 1), (31, 0), (code, 0), (31, 1)],
            );
            assert_eq!(presses[0].modifiers, expected);
            assert_eq!(presses[0].typed(), None);
            assert_eq!(presses[1].typed(), Some('s'));
        }
    }

    #[test]
    fn the_keys_that_edit_and_move_arrive_by_name() {
        let mut decoder = Decoder::default();
        for (code, expected) in NAMED {
            assert_eq!(
                decoder.push(key(code, 1)),
                Some(KeyEvent::Press(KeyPress::plain(expected))),
                "code {code}"
            );
        }
    }

    #[test]
    fn a_key_the_layout_has_no_meaning_for_types_nothing() {
        let mut decoder = Decoder::default();
        // F1, volume up and the reader's own page key.
        for code in [59, 115, 193] {
            assert_eq!(decoder.push(key(code, 1)), None);
        }
        // Something that is not a key at all.
        assert_eq!(
            decoder.push(InputEvent32 {
                kind: 4,
                code: 4,
                value: 0x7_0004
            }),
            None
        );
    }

    #[test]
    fn a_keyboard_that_left_with_shift_down_comes_back_without_it() {
        let mut decoder = Decoder::default();
        decoder.push(key(KEY_LEFT_SHIFT, 1));
        decoder.reset();
        assert_eq!(
            decoder.push(key(KEY_A, 1)),
            Some(KeyEvent::Press(KeyPress::character('a')))
        );
    }

    #[test]
    fn a_release_lost_with_dropped_events_does_not_leave_shift_held() {
        let syn = |code| InputEvent32 {
            kind: EV_SYN,
            code,
            value: 0,
        };
        let mut decoder = Decoder::default();
        decoder.push(key(KEY_LEFT_SHIFT, 1));
        // The queue overflows. The release of shift is among what was lost,
        // and the tail of the report that follows is not to be believed.
        assert_eq!(decoder.push(syn(SYN_DROPPED)), None);
        assert_eq!(decoder.push(key(KEY_A, 1)), None);
        assert!(!decoder.needs_resynchronization());
        assert_eq!(decoder.push(syn(SYN_REPORT)), None);
        assert!(decoder.needs_resynchronization());
        // Nothing is typed until the keyboard has been asked.
        assert_eq!(decoder.push(key(KEY_A, 1)), None);
        assert_eq!(
            decoder.resynchronize(|_| false),
            Some(KeyEvent::Held(KeyModifiers::NONE))
        );
        assert!(!decoder.needs_resynchronization());
        assert_eq!(
            decoder.push(key(KEY_A, 1)),
            Some(KeyEvent::Press(KeyPress::character('a')))
        );

        // And a shift that really is still held is still held.
        decoder.push(syn(SYN_DROPPED));
        decoder.push(syn(SYN_REPORT));
        assert!(decoder
            .resynchronize(|code| code == KEY_RIGHT_SHIFT)
            .is_some());
        assert_eq!(
            typed(&mut decoder, &[(KEY_A, 1)])
                .first()
                .map(|press| press.key),
            Some(Key::Character('A'))
        );
        // An ordinary end of report, with nothing dropped, changes nothing.
        decoder.push(syn(SYN_REPORT));
        assert!(!decoder.needs_resynchronization());
    }

    #[test]
    fn every_character_of_the_layout_is_typed_by_the_events_made_for_it() {
        for (_, plain, shifted) in LAYOUT {
            for character in [plain, shifted] {
                let events = events_for(Key::Character(character)).expect("a key for it");
                let mut decoder = Decoder::default();
                let presses = typed(&mut decoder, &events);
                assert_eq!(presses.len(), 1, "{character:?}");
                assert_eq!(presses[0].key, Key::Character(character));
                assert_eq!(decoder, Decoder::default(), "{character:?} left a key down");
            }
        }
        assert_eq!(events_for(Key::Character('é')), None);
        assert_eq!(
            events_for(Key::Enter),
            Some(vec![(KEY_ENTER, 1), (KEY_ENTER, 0)])
        );
    }

    #[test]
    fn a_modifier_is_reported_when_it_changes_what_is_held_and_not_otherwise() {
        let command = KeyModifiers {
            command: true,
            ..KeyModifiers::NONE
        };
        let mut decoder = Decoder::default();
        assert_eq!(
            decoder.push(key(KEY_LEFT_COMMAND, 1)),
            Some(KeyEvent::Held(command))
        );
        // The keyboard repeating a held modifier, and the second key of the
        // pair, leave the same modifiers held.
        assert_eq!(decoder.push(key(KEY_LEFT_COMMAND, 2)), None);
        assert_eq!(decoder.push(key(KEY_RIGHT_COMMAND, 1)), None);
        assert_eq!(decoder.push(key(KEY_LEFT_COMMAND, 0)), None);
        assert_eq!(
            decoder.push(key(KEY_TAB, 1)),
            Some(KeyEvent::Press(KeyPress {
                key: Key::Tab,
                modifiers: command,
                repeat: false,
            }))
        );
        // The release of a key that types is still nothing.
        assert_eq!(decoder.push(key(KEY_TAB, 0)), None);
        assert_eq!(
            decoder.push(key(KEY_RIGHT_COMMAND, 0)),
            Some(KeyEvent::Held(KeyModifiers::NONE))
        );
    }

    #[test]
    fn a_modifier_let_go_among_lost_events_is_reported_once_the_keyboard_is_asked() {
        let syn = |code| InputEvent32 {
            kind: EV_SYN,
            code,
            value: 0,
        };
        let mut decoder = Decoder::default();
        decoder.push(key(KEY_LEFT_ALT, 1));
        decoder.push(syn(SYN_DROPPED));
        decoder.push(syn(SYN_REPORT));
        assert_eq!(
            decoder.resynchronize(|_| false),
            Some(KeyEvent::Held(KeyModifiers::NONE))
        );
        // One still held is no news, and is not said twice.
        decoder.push(key(KEY_LEFT_ALT, 1));
        decoder.push(syn(SYN_DROPPED));
        decoder.push(syn(SYN_REPORT));
        assert_eq!(decoder.resynchronize(|code| code == KEY_LEFT_ALT), None);
    }

    /// A keyboard, the reader's own buttons and a page-turn remote, in the
    /// shape the kernel lists them. The bitmaps are written for this test:
    /// thirty-two bit words, most significant first.
    const LISTING: &str = "\
I: Bus=0019 Vendor=0001 Product=0001 Version=0100
N: Name=\"gpio-keys\"
H: Handlers=kbd event0
B: EV=3
B: KEY=8 0 0 0 100000 0 0 8 0

I: Bus=0005 Vendor=05ac Product=024f Version=011b
N: Name=\"Travel Keyboard\"
H: Handlers=sysrq kbd event4
B: EV=120013
B: KEY=10000 0 0 0 1007b 1007 ff9f207a c14057ff febeffdf ffefffff ffffffff fffffffe

I: Bus=0005 Vendor=2717 Product=0040 Version=0001
N: Name=\"Page Remote\"
H: Handlers=kbd event5
B: EV=13
B: KEY=1680 0 0 10000000
";

    #[test]
    fn only_a_device_that_can_type_the_alphabet_is_a_keyboard() {
        assert_eq!(
            keyboards_from(LISTING, 32),
            vec![PathBuf::from("/dev/input/event4")]
        );
    }

    #[test]
    fn a_reader_with_no_keyboard_connected_has_none() {
        let without = LISTING
            .split("\n\n")
            .filter(|block| !block.contains("Travel Keyboard"))
            .collect::<Vec<_>>()
            .join("\n\n");
        assert!(keyboards_from(&without, 32).is_empty());
        assert!(keyboards_from("", 32).is_empty());
    }

    const ALT: KeyModifiers = KeyModifiers {
        alt: true,
        ..KeyModifiers::NONE
    };
    const SHIFT: KeyModifiers = KeyModifiers {
        shift: true,
        ..KeyModifiers::NONE
    };

    #[test]
    fn shift_on_a_second_keyboard_does_not_let_go_of_alt_held_on_the_first() {
        let mut together = Together::default();
        assert_eq!(together.held(1, ALT), Some(KeyEvent::Held(ALT)));

        let both = KeyModifiers { shift: true, ..ALT };
        assert_eq!(together.held(2, SHIFT), Some(KeyEvent::Held(both)));
        assert_eq!(
            together.held(2, KeyModifiers::NONE),
            Some(KeyEvent::Held(ALT))
        );

        assert_eq!(
            together.held(1, KeyModifiers::NONE),
            Some(KeyEvent::Held(KeyModifiers::NONE))
        );
    }

    #[test]
    fn a_modifier_already_held_on_another_keyboard_is_not_news() {
        let mut together = Together::default();
        assert_eq!(together.held(1, ALT), Some(KeyEvent::Held(ALT)));
        assert_eq!(together.held(2, ALT), None);
        assert_eq!(together.held(1, KeyModifiers::NONE), None);
        assert_eq!(
            together.held(2, KeyModifiers::NONE),
            Some(KeyEvent::Held(KeyModifiers::NONE))
        );
    }

    #[test]
    fn a_keyboard_that_leaves_holding_no_shortcut_takes_nothing_with_it() {
        let mut together = Together::default();
        assert_eq!(together.held(1, ALT), Some(KeyEvent::Held(ALT)));

        // One that never said anything, and one that had Shift down: the
        // first is no news at all and the second only that Shift is up.
        assert_eq!(together.gone(2), None);
        let both = KeyModifiers { shift: true, ..ALT };
        assert_eq!(together.held(3, SHIFT), Some(KeyEvent::Held(both)));
        assert_eq!(together.gone(3), Some(KeyEvent::Held(ALT)));
    }

    #[test]
    fn a_keyboard_that_leaves_holding_alt_or_command_is_said_to_have_gone() {
        let command = KeyModifiers {
            command: true,
            ..KeyModifiers::NONE
        };
        for held in [ALT, command] {
            let mut together = Together::default();
            let _ = together.held(1, held);
            let _ = together.held(2, SHIFT);
            assert_eq!(together.gone(1), Some(KeyEvent::Gone));
            // What it held went with it.
            assert_eq!(
                together.held(2, KeyModifiers::NONE),
                Some(KeyEvent::Held(KeyModifiers::NONE))
            );
        }
    }
}
