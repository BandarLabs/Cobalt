//! Keys for a terminal, where a keystroke is sent the instant it happens.
//!
//! The text keyboard in [`crate::keyboard`] accumulates a string and hands it
//! over when the reader says so, which is right for a search query and wrong
//! for a shell: `Ctrl-C` has to arrive while the program is still running, and
//! a program reading a password is waiting on each byte. So this shares the
//! letters, the shift and the symbol layer, and sends rather than collects.
//!
//! It is a composite like the keyboard is: no node was added to the wire
//! format, the layout engine or the renderer. It is rows of tappable cells and
//! a small state machine deciding what each one means right now.

use crate::keyboard::{key_name, Keyboard, Layer, BACKSPACE, ENTER, LAYER, SHIFT, SPACE};
use crate::ScreenBuilder;
use kobo_protocol::{Key, KeyPress};
use kobo_ui::ActionId;

/// What a tap on the terminal keys produced.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Typed {
    /// Bytes for the program. Send them and expect output back.
    Send(Vec<u8>),
    /// A modifier moved. The labels changed, so repaint; send nothing.
    Changed,
}

/// The on-screen keys of a terminal.
#[derive(Clone, Debug, Default)]
pub struct TerminalKeys {
    keyboard: Keyboard,
    control: bool,
}

impl TerminalKeys {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn is_control(&self) -> bool {
        self.control
    }

    #[must_use]
    pub const fn keyboard(&self) -> &Keyboard {
        &self.keyboard
    }

    /// Applies `action` if it belongs to the terminal keys.
    ///
    /// Returns `None` for anything else, so an application passes every action
    /// here first and handles its own afterwards without having to know which
    /// identifiers were claimed.
    pub fn press(&mut self, action: ActionId) -> Option<Typed> {
        if action == crate::action_id(CONTROL) {
            self.control = !self.control;
            return Some(Typed::Changed);
        }
        for (name, bytes) in SPECIALS {
            if action == crate::action_id(name) {
                return Some(Typed::Send(bytes.to_vec()));
            }
        }
        if let Some(character) = self.keyboard.resolves(action) {
            // A control modifier applies to one key and then releases, the
            // same as shift. Leaving it latched would mean reading the panel
            // before every key to find out what it is about to do, and the key
            // it is about to do it to might be `Ctrl-D`.
            let control = std::mem::take(&mut self.control);
            // Pressed for its effect on the modifiers, not for its text: the
            // shift has to release exactly as it does when typing.
            let _ignored = self.keyboard.press(action);
            self.keyboard.clear();
            return Some(Typed::Send(encode(character, control)));
        }
        // Shift and the symbol layer, which change what every key means
        // without sending anything themselves.
        let _moved = self.keyboard.press(action)?;
        self.keyboard.clear();
        Some(Typed::Changed)
    }
}

/// Turns one character into the bytes a terminal expects for it.
///
/// The control encoding is not a lookup table by accident: `Ctrl` clears the
/// two high bits of the character's code, which is why `Ctrl-C` is 3, `Ctrl-D`
/// is 4 and `Ctrl-[` is escape. Encoding it as arithmetic rather than a list
/// means every key gets the right answer, including the ones nobody thought to
/// put in the list.
fn encode(character: char, control: bool) -> Vec<u8> {
    if !control {
        let mut bytes = [0u8; 4];
        return character.encode_utf8(&mut bytes).as_bytes().to_vec();
    }
    let upper = character.to_ascii_uppercase();
    if upper.is_ascii() && (b'@'..=b'_').contains(&(upper as u8)) {
        return vec![(upper as u8) & 0x1f];
    }
    // A control combination this terminal has no code for. The plain character
    // is sent rather than nothing, because swallowing a keystroke silently
    // looks exactly like a device that has stopped responding.
    let mut bytes = [0u8; 4];
    character.encode_utf8(&mut bytes).as_bytes().to_vec()
}

const CONTROL: &str = "term.ctrl";

/// Keys that always mean one fixed sequence.
///
/// The arrows are the `vt100` cursor sequences rather than the application-mode
/// ones, matching the `TERM` the runtime sets. This device has no terminfo
/// database at all, so a program looks its keys up in whatever it compiled in
/// for `vt100` and these are what it will be expecting.
const SPECIALS: [(&str, &[u8]); 9] = [
    ("term.esc", b"\x1b"),
    ("term.tab", b"\t"),
    ("term.up", b"\x1b[A"),
    ("term.down", b"\x1b[B"),
    ("term.left", b"\x1b[D"),
    ("term.right", b"\x1b[C"),
    // The three keys the shared keyboard already draws, given terminal
    // meanings. Return is a carriage return and not a newline, because that is
    // what a terminal's return key sends; a shell given 0x0a is still waiting
    // for a line that never ended.
    ("kb.enter", b"\r"),
    ("kb.space", b" "),
    // Every terminal since the VT220 sends delete for the key above return. A
    // shell given an actual backspace moves the cursor left instead of
    // erasing, which reads as a keyboard that has stopped working.
    ("kb.backspace", b"\x7f"),
];

impl ScreenBuilder {
    /// Draws a terminal keyboard with its fixed keys beside the usual letters.
    ///
    /// Keeping the function keys in the four familiar keyboard rows leaves the
    /// majority of a landscape panel to the terminal instead of spending a
    /// fifth row on a separate strip. `Ctrl` shows its state in its label,
    /// since on a panel with no hover and no colour there is nowhere else to
    /// put it. It sits in the bottom row with the other modifiers rather than
    /// after the home row: the symbol page's home row is already ten keys, and
    /// an eleventh pushed `Ctrl` onto a row of its own, grew the keyboard and
    /// hid the prompt it was meant to type into.
    #[must_use]
    pub fn terminal_keys(self, keys: &TerminalKeys) -> Self {
        let control = if keys.is_control() { "CTRL" } else { "ctrl" };
        let keyboard = keys.keyboard();
        let shifted = keyboard.is_shifted();
        let row = |row, characters: &str| {
            characters
                .chars()
                .enumerate()
                .map(|(column, character)| {
                    (
                        key_name(row, column),
                        if shifted {
                            character.to_ascii_uppercase().to_string()
                        } else {
                            character.to_string()
                        },
                    )
                })
                .collect::<Vec<_>>()
        };
        let [top, home, bottom] = keyboard.rows();
        let top = row(0, top);
        let home = row(1, home);
        let bottom = row(2, bottom);

        let mut lower = Vec::with_capacity(bottom.len() + 3);
        lower.push((
            SHIFT.to_string(),
            if keys.keyboard().is_shifted() {
                "SHIFT".to_string()
            } else {
                "shift".to_string()
            },
        ));
        lower.extend(bottom);
        lower.push((BACKSPACE.to_string(), "back".to_string()));

        self.fill()
            .grid(u8::try_from(top.len()).unwrap_or(u8::MAX), false, top)
            .grid(u8::try_from(home.len()).unwrap_or(u8::MAX), false, home)
            .grid(u8::try_from(lower.len()).unwrap_or(u8::MAX), false, lower)
            // Esc leads the last row rather than ending the third. The
            // symbols layer has eight keys on that row where the letters have
            // seven, and with esc there it wrapped onto a row of its own.
            .grid(
                10,
                false,
                [
                    ("term.esc".to_string(), "esc".to_string()),
                    ("term.tab".to_string(), "tab".to_string()),
                    (CONTROL.to_string(), control.to_string()),
                    (
                        LAYER.to_string(),
                        match keys.keyboard().layer() {
                            Layer::Letters => "?123".to_string(),
                            Layer::Symbols => "abc".to_string(),
                        },
                    ),
                    (SPACE.to_string(), "space".to_string()),
                    (ENTER.to_string(), "enter".to_string()),
                    ("term.up".to_string(), "up".to_string()),
                    ("term.down".to_string(), "down".to_string()),
                    ("term.left".to_string(), "left".to_string()),
                    ("term.right".to_string(), "right".to_string()),
                ],
            )
    }
}

/// The bytes a terminal sends for a key pressed on a keyboard connected to
/// the reader, or `None` for a press a terminal has no bytes for.
///
/// The on-screen keys above send what [`SPECIALS`] says. A real keyboard has
/// every key those have and more, and sends what xterm sends for them, since
/// a streamed session runs under `TERM=xterm-256color` and a program there
/// looks its keys up in xterm's table: Delete, Home, End and the page keys,
/// Shift with Tab, and an arrow with a modifier held. The keys the screen
/// draws send the same bytes either way, so a habit learned on one works on
/// the other.
///
/// Control with a letter is the letter's control character, as on every
/// terminal: `Ctrl-C` is 0x03. Alt sends Escape before the key, which is what
/// a shell's word motions and Emacs's meta bindings listen for. The Command
/// key sends nothing: no terminal gives it a meaning, and a shortcut the
/// owner meant for the reader should never reach a shell as stray text.
#[must_use]
pub fn bytes_for_key(press: KeyPress) -> Option<Vec<u8>> {
    let held = press.modifiers;
    if held.command {
        return None;
    }
    // xterm's modifier parameter: 1 plus shift 1, alt 2, control 4.
    let parameter = 1 + u8::from(held.shift) + 2 * u8::from(held.alt) + 4 * u8::from(held.control);
    let cursor = |last: char| {
        if parameter == 1 {
            format!("\x1b[{last}").into_bytes()
        } else {
            format!("\x1b[1;{parameter}{last}").into_bytes()
        }
    };
    let tilde = |number: u8| {
        if parameter == 1 {
            format!("\x1b[{number}~").into_bytes()
        } else {
            format!("\x1b[{number};{parameter}~").into_bytes()
        }
    };
    let bytes = match press.key {
        Key::Character(character) if held.control => vec![control_byte(character)?],
        Key::Character(character) => character.to_string().into_bytes(),
        Key::Enter => b"\r".to_vec(),
        // Delete, as the on-screen key sends, and as every terminal since the
        // VT220 has. Control with it is the old backspace, which some
        // programs take as "erase a word".
        Key::Backspace if held.control => vec![0x08],
        Key::Backspace => vec![0x7f],
        Key::Tab if held.shift => b"\x1b[Z".to_vec(),
        Key::Tab => b"\t".to_vec(),
        Key::Escape => vec![0x1b],
        Key::Up => cursor('A'),
        Key::Down => cursor('B'),
        Key::Right => cursor('C'),
        Key::Left => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
    };
    // Alt is a prefix on what the key types. On a key that already sent a
    // sequence with the modifier inside it, the prefix would say it twice.
    let sequence = bytes.first() == Some(&0x1b) && bytes.len() > 1;
    if held.alt && !sequence {
        let mut prefixed = vec![0x1b];
        prefixed.extend(bytes);
        return Some(prefixed);
    }
    Some(bytes)
}

/// The control character Control with `character` types, as xterm types
/// it, or `None` where it types none.
const fn control_byte(character: char) -> Option<u8> {
    match character {
        'a'..='z' => Some(character as u8 - b'a' + 1),
        'A'..='Z' => Some(character as u8 - b'A' + 1),
        ' ' | '@' | '2' => Some(0x00),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{TerminalKeys, Typed};

    use super::{bytes_for_key, SPECIALS};
    use kobo_protocol::{Key, KeyModifiers, KeyPress};

    fn pressed(key: Key, shift: bool, control: bool, alt: bool) -> Option<Vec<u8>> {
        bytes_for_key(KeyPress {
            key,
            modifiers: KeyModifiers {
                shift,
                control,
                alt,
                command: false,
            },
            repeat: false,
        })
    }

    #[test]
    fn a_real_keyboard_types_what_xterm_types() {
        let plain = |key| bytes_for_key(KeyPress::plain(key));
        assert_eq!(plain(Key::Character('q')), Some(b"q".to_vec()));
        assert_eq!(plain(Key::Character('é')), Some("é".as_bytes().to_vec()));
        assert_eq!(plain(Key::Enter), Some(b"\r".to_vec()));
        assert_eq!(plain(Key::Backspace), Some(vec![0x7f]));
        assert_eq!(plain(Key::Tab), Some(b"\t".to_vec()));
        assert_eq!(plain(Key::Escape), Some(vec![0x1b]));
        assert_eq!(plain(Key::Up), Some(b"\x1b[A".to_vec()));
        assert_eq!(plain(Key::Left), Some(b"\x1b[D".to_vec()));
        assert_eq!(plain(Key::Home), Some(b"\x1b[H".to_vec()));
        assert_eq!(plain(Key::End), Some(b"\x1b[F".to_vec()));
        assert_eq!(plain(Key::Delete), Some(b"\x1b[3~".to_vec()));
        assert_eq!(plain(Key::PageUp), Some(b"\x1b[5~".to_vec()));
        assert_eq!(plain(Key::PageDown), Some(b"\x1b[6~".to_vec()));
    }

    #[test]
    fn control_with_a_letter_is_its_control_character_in_either_case() {
        assert_eq!(
            pressed(Key::Character('c'), false, true, false),
            Some(vec![0x03])
        );
        assert_eq!(
            pressed(Key::Character('D'), true, true, false),
            Some(vec![0x04])
        );
        assert_eq!(
            pressed(Key::Character('['), false, true, false),
            Some(vec![0x1b])
        );
        assert_eq!(
            pressed(Key::Character(' '), false, true, false),
            Some(vec![0x00])
        );
        assert_eq!(
            pressed(Key::Backspace, false, true, false),
            Some(vec![0x08])
        );
        // A control character xterm has none for sends nothing rather than
        // the plain digit, which would be typed into the shell.
        assert_eq!(pressed(Key::Character('1'), false, true, false), None);
    }

    #[test]
    fn alt_is_escape_first_and_a_modifier_inside_a_sequence() {
        assert_eq!(
            pressed(Key::Character('b'), false, false, true),
            Some(b"\x1bb".to_vec())
        );
        assert_eq!(
            pressed(Key::Backspace, false, false, true),
            Some(b"\x1b\x7f".to_vec())
        );
        assert_eq!(
            pressed(Key::Right, false, false, true),
            Some(b"\x1b[1;3C".to_vec())
        );
        assert_eq!(
            pressed(Key::Left, false, true, false),
            Some(b"\x1b[1;5D".to_vec())
        );
        assert_eq!(
            pressed(Key::Up, true, false, false),
            Some(b"\x1b[1;2A".to_vec())
        );
        assert_eq!(
            pressed(Key::Delete, false, true, false),
            Some(b"\x1b[3;5~".to_vec())
        );
        assert_eq!(
            pressed(Key::Tab, true, false, false),
            Some(b"\x1b[Z".to_vec())
        );
    }

    #[test]
    fn the_command_key_never_reaches_the_shell() {
        let press = KeyPress {
            key: Key::Character('c'),
            modifiers: KeyModifiers {
                command: true,
                ..KeyModifiers::NONE
            },
            repeat: false,
        };
        assert_eq!(bytes_for_key(press), None);
    }

    #[test]
    fn a_real_key_and_the_key_drawn_for_it_send_the_same_bytes() {
        for (name, key) in [
            ("kb.enter", Key::Enter),
            ("kb.backspace", Key::Backspace),
            ("term.esc", Key::Escape),
            ("term.tab", Key::Tab),
            ("term.up", Key::Up),
            ("term.down", Key::Down),
            ("term.left", Key::Left),
            ("term.right", Key::Right),
        ] {
            let drawn = SPECIALS
                .iter()
                .find(|(special, _)| *special == name)
                .map(|(_, bytes)| bytes.to_vec());
            assert_eq!(bytes_for_key(KeyPress::plain(key)), drawn, "{name}");
        }
    }
    use crate::action_id;
    use kobo_ui::{
        mono_cell, render_with, terminal_grid, Caret, Chrome, ControlState, DisplayMetrics,
        FontSize, LayoutIssueKind, LayoutKind, Orientation, Surface, TextScale,
    };
    use unicode_width::UnicodeWidthStr;

    fn tap(keys: &mut TerminalKeys, name: &str) -> Option<Typed> {
        keys.press(action_id(name))
    }

    fn paperterm_rows() -> Vec<String> {
        let mut rows = vec![String::new(); 35];
        for (index, line) in [
            "PAPERTERM PHYSICAL E2E",
            "status=LIVE",
            "pty=100x35",
            "tick=0095",
            "last_input=none",
            "Touch an arrow, Enter, then Ctrl-C.",
        ]
        .into_iter()
        .enumerate()
        {
            rows[index] = line.into();
        }
        rows
    }

    fn terminal_controls_screen(
        rows: &[String],
        cursor: Option<Caret>,
        legacy: bool,
    ) -> kobo_ui::Screen {
        crate::ScreenBuilder::new("paperterm")
            .top_bar("Paperterm")
            .top_bar_action("pairing", "Pairing")
            .terminal(rows.iter().cloned(), cursor)
            .fill()
            .secondary("The shell remains on your computer.")
            .grid(
                3,
                false,
                [("up", "↑"), ("enter", "Enter"), ("ctrl-c", "Ctrl-C")],
            )
            .build()
            .with_legacy_typography(legacy)
    }

    fn bordered(content: &str, columns: usize) -> String {
        let inner = columns.saturating_sub(2);
        let width = UnicodeWidthStr::width(content);
        assert!(width <= inner);
        format!("│{content}{}│", " ".repeat(inner - width))
    }

    fn claude_code_tui(columns: usize, rows: usize) -> (Vec<String>, usize) {
        assert!(columns >= 24 && rows >= 9);
        let inner = columns - 2;
        let wide_prefix = "Wide glyph: ";
        let wide_padding = inner - UnicodeWidthStr::width(wide_prefix) - 2;
        let wide_column = 1 + UnicodeWidthStr::width(wide_prefix) + wide_padding;
        let wide = format!("{wide_prefix}{}界", " ".repeat(wide_padding));
        let mut screen = vec![
            format!("╭{}╮", "─".repeat(inner)),
            bordered(" Claude Code", columns),
            bordered(" ❯ Implement responsive terminal layout", columns),
            format!("├{}┤", "─".repeat(inner)),
            bordered(" ⏺ Read(crates/kobo-ui/src/lib.rs)", columns),
            bordered(&wide, columns),
            format!("{}界", "x".repeat(columns - 1)),
            bordered(" ⎿ Updated SDK layout invariants", columns),
        ];
        while screen.len() + 1 < rows {
            screen.push(bordered("", columns));
        }
        screen.push(format!("╰{}╯", "─".repeat(inner)));
        screen.push("VERTICALLY CLIPPED".into());
        screen.push("ALSO CLIPPED".into());
        (screen, wide_column)
    }

    #[test]
    fn a_letter_is_sent_the_moment_it_is_tapped() {
        // Not collected. A shell is waiting on the byte, not on a submission.
        let mut keys = TerminalKeys::new();
        assert_eq!(tap(&mut keys, "kb.r0c0"), Some(Typed::Send(b"q".to_vec())));
    }

    #[test]
    fn control_c_is_the_byte_a_program_is_actually_watching_for() {
        // The whole reason a terminal needs its own key layer: this has to
        // arrive while the program is still running.
        let mut keys = TerminalKeys::new();
        assert_eq!(tap(&mut keys, "term.ctrl"), Some(Typed::Changed));
        assert!(keys.is_control());
        // `c` is the third key of the bottom letter row.
        assert_eq!(tap(&mut keys, "kb.r2c2"), Some(Typed::Send(vec![0x03])));
    }

    #[test]
    fn control_applies_to_one_key_and_then_releases() {
        let mut keys = TerminalKeys::new();
        tap(&mut keys, "term.ctrl");
        tap(&mut keys, "kb.r2c2");
        assert!(!keys.is_control());
        assert_eq!(tap(&mut keys, "kb.r2c2"), Some(Typed::Send(b"c".to_vec())));
    }

    #[test]
    fn control_d_ends_a_shell_and_control_l_clears_it() {
        for (key, byte) in [("kb.r1c2", 0x04u8), ("kb.r1c8", 0x0c)] {
            let mut keys = TerminalKeys::new();
            tap(&mut keys, "term.ctrl");
            assert_eq!(tap(&mut keys, key), Some(Typed::Send(vec![byte])));
        }
    }

    #[test]
    fn return_sends_a_carriage_return_rather_than_a_newline() {
        // A terminal's return key is 0x0d. Sending 0x0a instead leaves a shell
        // waiting for a line that, as far as it is concerned, never ended.
        let mut keys = TerminalKeys::new();
        assert_eq!(
            tap(&mut keys, "kb.enter"),
            Some(Typed::Send(b"\r".to_vec()))
        );
    }

    #[test]
    fn backspace_sends_delete_because_that_is_what_terminals_send() {
        // Every terminal since the VT220 sends 0x7f for the key above return.
        // A shell given an actual 0x08 moves the cursor left instead of
        // erasing, which looks like a keyboard that has stopped working.
        let mut keys = TerminalKeys::new();
        assert_eq!(
            tap(&mut keys, "kb.backspace"),
            Some(Typed::Send(vec![0x7f]))
        );
    }

    #[test]
    fn a_modifier_changes_the_keys_without_sending_anything() {
        let mut keys = TerminalKeys::new();
        assert_eq!(tap(&mut keys, "kb.shift"), Some(Typed::Changed));
        assert_eq!(tap(&mut keys, "kb.layer"), Some(Typed::Changed));
    }

    /// The grid a terminal is given has to leave room for the keys under it.
    ///
    /// `terminal_grid_for` measured the leftover space with the layout engine,
    /// which was right, but with the default chrome, which was not: an
    /// application is never told the clock or the battery, and the status band
    /// is drawn above everything. So the terminal came back two rows taller
    /// than the panel could hold and the bottom key row -- space, enter, the
    /// layer switch -- was drawn off the edge of the screen.
    #[test]
    fn the_keys_under_a_terminal_stay_on_the_panel() {
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let portrait = kobo_ui::DisplayMetrics::for_panel(
                i32::try_from(profile.width).expect("profile width fits layout"),
                i32::try_from(profile.height).expect("profile height fits layout"),
                i32::from(profile.pixels_per_inch),
                kobo_ui::TextScale::Default,
            );
            for (orientation, metrics) in [
                ("portrait", portrait),
                (
                    "landscape",
                    kobo_ui::DisplayMetrics {
                        width: portrait.height,
                        height: portrait.width,
                        ..portrait
                    },
                ),
            ] {
                let keys = TerminalKeys::new();
                let compose = |rows: Vec<String>| {
                    crate::ScreenBuilder::new("terminal")
                        .top_bar("Terminal")
                        .terminal(rows, None)
                        .terminal_keys(&keys)
                        .build()
                };
                let (columns, rows) = kobo_ui::terminal_grid_for(&compose(Vec::new()), &metrics);
                assert!(
                    columns > 0 && rows > 0,
                    "{} {orientation}: a terminal was given no grid",
                    profile.id
                );
                let full = compose(vec!["x".repeat(columns as usize); rows as usize]);
                let layout = full.layout_with(&metrics, &kobo_ui::Chrome::measuring(true));
                for node in &layout.nodes {
                    assert!(
                        node.rect.x >= 0
                            && node.rect.y >= 0
                            && node.rect.x + node.rect.width <= metrics.width
                            && node.rect.y + node.rect.height <= metrics.height,
                        "{} {orientation}: {:?} left the panel",
                        profile.id,
                        node.kind
                    );
                    if node.kind.acts_on().is_some() {
                        assert!(
                            node.rect.width >= metrics.touch_target_minimum()
                                && node.rect.height >= metrics.touch_target_minimum(),
                            "{} {orientation}: {:?} is smaller than a touch target",
                            profile.id,
                            node.kind
                        );
                    }
                }
            }
        }
    }

    /// A terminal on a reading screen that hides its top bar is given the
    /// rows the bar and the band gave back, and a grid that size fits the
    /// panel whether the bar is out of sight or called back over the page.
    #[test]
    fn a_terminal_under_a_hidden_top_bar_is_given_the_whole_panel() {
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let portrait = kobo_ui::DisplayMetrics::for_panel(
                i32::try_from(profile.width).expect("profile width fits layout"),
                i32::try_from(profile.height).expect("profile height fits layout"),
                i32::from(profile.pixels_per_inch),
                kobo_ui::TextScale::Default,
            );
            for metrics in [portrait, portrait.oriented(Orientation::Landscape)] {
                let compose = |rows: Vec<String>, hidden: bool| {
                    crate::ScreenBuilder::new("terminal")
                        .top_bar("Terminal")
                        .terminal(rows, None)
                        .build()
                        .with_reading(hidden)
                        .with_auto_hidden_top_bar(hidden)
                };
                let pinned = kobo_ui::terminal_grid_for(&compose(Vec::new(), false), &metrics);
                let (columns, rows) =
                    kobo_ui::terminal_grid_for(&compose(Vec::new(), true), &metrics);
                assert_eq!(columns, pinned.0, "{}", profile.id);
                // More rows, unless the pinned screen already had all a
                // terminal may have.
                assert!(
                    rows > pinned.1 || usize::from(rows) == kobo_ui::MAX_TERMINAL_ROWS,
                    "{}: {rows} rows under a hidden bar, {} under a pinned one",
                    profile.id,
                    pinned.1
                );
                let full = compose(vec!["x".repeat(columns as usize); rows as usize], true);
                let mut bare = full.clone();
                bare.top_bar = None;
                for (shown, screen) in [("bar called back", &full), ("bar hidden", &bare)] {
                    let layout = screen.layout_with(&metrics, &kobo_ui::Chrome::with_back(true));
                    let grid = layout
                        .nodes
                        .iter()
                        .find(|node| node.kind == kobo_ui::LayoutKind::TerminalGrid)
                        .expect("a terminal");
                    assert_eq!(
                        grid.text_lines.len(),
                        rows as usize,
                        "{} {shown}: rows were cut",
                        profile.id
                    );
                    assert!(
                        grid.rect.y + grid.rect.height <= metrics.height,
                        "{} {shown}: the grid left the panel",
                        profile.id
                    );
                }
            }
        }
    }

    /// A look changes the tones and nothing else: the grid negotiated
    /// for a terminal is the same either way, on every reader and both ways
    /// up, so an owner who switches never resizes the session.
    #[test]
    fn every_terminal_look_negotiates_the_same_grid() {
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let portrait = kobo_ui::DisplayMetrics::for_panel(
                i32::try_from(profile.width).expect("profile width fits layout"),
                i32::try_from(profile.height).expect("profile height fits layout"),
                i32::from(profile.pixels_per_inch),
                kobo_ui::TextScale::Default,
            );
            for metrics in [portrait, portrait.oriented(Orientation::Landscape)] {
                let rows = vec!["x".repeat(20); 3];
                let paper = crate::ScreenBuilder::new("terminal")
                    .top_bar("Terminal")
                    .terminal(rows.clone(), None)
                    .build();
                for look in kobo_ui::TerminalLook::ALL {
                    let drawn = crate::ScreenBuilder::new("terminal")
                        .top_bar("Terminal")
                        .terminal_in(rows.clone(), None, look)
                        .build();
                    assert_eq!(
                        kobo_ui::terminal_grid_for(&drawn, &metrics),
                        kobo_ui::terminal_grid_for(&paper, &metrics),
                        "{} {look:?}",
                        profile.id
                    );
                }
            }
        }
    }

    #[test]
    fn paperterm_landscape_hidden_and_open_grids_match_rich_terminal_layout() {
        let metrics = kobo_ui::CLARA_BW_METRICS.oriented(Orientation::Landscape);
        let keys = TerminalKeys::new();
        let compose = |rows: Vec<String>, cursor: Option<Caret>, open: bool| {
            let screen = crate::ScreenBuilder::new("paperterm")
                .top_bar("Paperterm")
                .top_bar_action("pairing", "Pairing")
                .top_bar_action(
                    "toggle-keyboard",
                    if open { "Close keys" } else { "Keyboard" },
                )
                .terminal(rows, cursor);
            if open {
                screen.terminal_keys(&keys)
            } else {
                screen
            }
            .build()
        };
        let hidden = kobo_ui::terminal_grid_for(&compose(Vec::new(), None, false), &metrics);
        let open = kobo_ui::terminal_grid_for(&compose(Vec::new(), None, true), &metrics);
        assert_eq!(hidden.0, open.0);
        assert!(hidden.1 > open.1);

        for (name, grid, keyboard_open) in [("hidden", hidden, false), ("open", open, true)] {
            let (rows, wide_column) = claude_code_tui(usize::from(grid.0), usize::from(grid.1));
            let screen = compose(
                rows,
                Some(Caret::new(
                    5,
                    u16::try_from(wide_column).expect("wide cursor column"),
                )),
                keyboard_open,
            );
            let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
            let terminal = layout
                .nodes
                .iter()
                .find(|node| node.kind == LayoutKind::TerminalGrid)
                .expect("terminal");
            assert_eq!(
                terminal_grid(terminal.rect.width, terminal.rect.height),
                grid,
                "{name}"
            );
            assert!(layout
                .rect_of_action(action_id("toggle-keyboard"))
                .is_some());
            assert_eq!(
                layout.rect_of_action(action_id("kb.r0c0")).is_some(),
                keyboard_open,
                "{name}"
            );
            assert!(layout
                .nodes
                .iter()
                .any(|node| node.kind == LayoutKind::TerminalCursor));
        }
    }

    #[test]
    fn paperterm_status_and_controls_remain_visible_below_a_full_terminal() {
        let rows = paperterm_rows();

        for profile in kobo_profile::SUPPORTED_PROFILES {
            let portrait = DisplayMetrics::for_panel(
                i32::try_from(profile.width).expect("profile width fits layout"),
                i32::try_from(profile.height).expect("profile height fits layout"),
                i32::from(profile.pixels_per_inch),
                TextScale::Default,
            );
            for (orientation, metrics) in [
                ("portrait", portrait),
                (
                    "landscape",
                    DisplayMetrics {
                        width: portrait.height,
                        height: portrait.width,
                        ..portrait
                    },
                ),
            ] {
                for legacy in [false, true] {
                    let screen = terminal_controls_screen(&rows, None, legacy);
                    let chrome = Chrome::measuring(false);
                    let diagnostics = screen.diagnostics(&metrics, &chrome);
                    assert!(
                        !diagnostics.issues.iter().any(|issue| matches!(
                            issue.kind,
                            LayoutIssueKind::InteractiveOffscreen
                                | LayoutIssueKind::Clipped
                                | LayoutIssueKind::TextOverflow
                        )),
                        "{} {orientation} legacy={legacy}: {:?}",
                        profile.id,
                        diagnostics.issues
                    );

                    let content = diagnostics.layout.content;
                    let controls = diagnostics
                        .layout
                        .nodes
                        .iter()
                        .filter(|node| matches!(node.kind, LayoutKind::Cell(..)))
                        .collect::<Vec<_>>();
                    assert_eq!(
                        controls.len(),
                        3,
                        "{} {orientation} legacy={legacy}",
                        profile.id
                    );
                    for control in controls {
                        assert!(
                            control.rect.x >= content.x
                                && control.rect.y >= content.y
                                && control.rect.x + control.rect.width <= content.x + content.width
                                && control.rect.y + control.rect.height
                                    <= content.y + content.height,
                            "{} {orientation} legacy={legacy}: {:?} is outside {:?}",
                            profile.id,
                            control.rect,
                            content
                        );
                        assert!(
                        control.rect.width >= metrics.touch_target_minimum()
                            && control.rect.height >= metrics.touch_target_minimum(),
                        "{} {orientation} legacy={legacy}: control is smaller than a touch target",
                        profile.id
                    );
                    }

                    for node in &diagnostics.layout.nodes {
                        let enabled = node.kind.acts_on().is_some()
                            && !matches!(
                                node.kind,
                                LayoutKind::Button(_, ControlState::Disabled, _)
                                    | LayoutKind::Tile(_, ControlState::Disabled)
                                    | LayoutKind::StepperControl(_, ControlState::Disabled, _)
                            );
                        if enabled {
                            assert!(
                                node.rect.x >= 0
                                    && node.rect.y >= 0
                                    && node.rect.x + node.rect.width <= metrics.width
                                    && node.rect.y + node.rect.height <= metrics.height,
                                "{} {orientation} legacy={legacy}: {:?} is offscreen at {:?}",
                                profile.id,
                                node.kind,
                                node.rect
                            );
                        }
                    }
                }
            }
        }
    }

    fn assert_terminal_controls_and_render(
        name: &str,
        metrics: DisplayMetrics,
        screen: &kobo_ui::Screen,
        chrome: &Chrome,
        layout: &kobo_ui::Layout,
        terminal: kobo_ui::Rect,
    ) {
        let controls = layout
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::Cell(..)))
            .collect::<Vec<_>>();
        assert_eq!(controls.len(), 3);
        for (index, control) in controls.iter().enumerate() {
            assert!(control.rect.x >= layout.content.x, "{name}");
            assert!(control.rect.y >= layout.content.y, "{name}");
            assert!(
                control.rect.x + control.rect.width <= layout.content.x + layout.content.width,
                "{name}"
            );
            assert!(
                control.rect.y + control.rect.height <= layout.content.y + layout.content.height,
                "{name}"
            );
            assert!(terminal.intersection(control.rect).is_none(), "{name}");
            for other in &controls[index + 1..] {
                assert!(control.rect.intersection(other.rect).is_none(), "{name}");
            }
        }
        for secondary in layout
            .nodes
            .iter()
            .filter(|node| node.kind == LayoutKind::Secondary)
        {
            assert!(terminal.intersection(secondary.rect).is_none(), "{name}");
            assert!(controls
                .iter()
                .all(|control| secondary.rect.intersection(control.rect).is_none()));
        }

        let mut surface = Surface::new(
            usize::try_from(metrics.width).expect("positive profile width"),
            usize::try_from(metrics.height).expect("positive profile height"),
        );
        render_with(screen, &metrics, chrome, &mut surface, None);
        assert!(surface
            .pixels
            .iter()
            .any(|pixel| *pixel != kobo_ui::tone::PAPER));
    }

    fn assert_claude_terminal(name: &str, metrics: DisplayMetrics) {
        let chrome = Chrome::measuring(false);
        let template = terminal_controls_screen(&[], None, false);
        let negotiated = kobo_ui::terminal_grid_for(&template, &metrics);
        assert!(negotiated.0 >= 24 && negotiated.1 >= 9, "{name}");
        let bare = crate::ScreenBuilder::new("terminal")
            .top_bar("Terminal")
            .terminal(Vec::<String>::new(), None)
            .build();
        let bare_grid = kobo_ui::terminal_grid_for(&bare, &metrics);
        assert_eq!(
            bare_grid.0, negotiated.0,
            "{name}: controls changed columns"
        );
        assert!(bare_grid.1 >= negotiated.1, "{name}: controls gained rows");
        if bare_grid.1 == negotiated.1 {
            assert_eq!(
                usize::from(negotiated.1),
                kobo_ui::MAX_TERMINAL_ROWS,
                "{name}: optional controls reserved no rows before the grid cap"
            );
        }

        let (source, wide_column) =
            claude_code_tui(usize::from(negotiated.0), usize::from(negotiated.1));
        let screen = terminal_controls_screen(
            &source,
            Some(Caret::new(
                5,
                u16::try_from(wide_column).expect("wide column"),
            )),
            false,
        );
        let diagnostics = screen.diagnostics(&metrics, &chrome);
        assert!(
            !diagnostics.issues.iter().any(|issue| matches!(
                issue.kind,
                LayoutIssueKind::InteractiveOffscreen
                    | LayoutIssueKind::Clipped
                    | LayoutIssueKind::TextOverflow
            )),
            "{name}: {:?}",
            diagnostics.issues
        );
        let layout = &diagnostics.layout;
        let terminal = layout
            .nodes
            .iter()
            .find(|node| node.kind == LayoutKind::TerminalGrid)
            .expect("terminal grid");
        let (cell_width, cell_height) = mono_cell(FontSize::Terminal);
        assert_eq!(
            terminal_grid(terminal.rect.width, terminal.rect.height),
            negotiated,
            "{name}: negotiated and rendered grids differ"
        );
        assert_eq!(terminal.rect.width, i32::from(negotiated.0) * cell_width);
        assert_eq!(terminal.rect.height, i32::from(negotiated.1) * cell_height);
        assert_eq!(terminal.text_lines.len(), usize::from(negotiated.1));
        assert!(!terminal
            .text_lines
            .iter()
            .any(|line| line.contains("CLIPPED")));
        assert!(terminal
            .text_lines
            .iter()
            .all(|line| UnicodeWidthStr::width(line.as_str()) <= usize::from(negotiated.0)));
        assert_eq!(
            terminal.text_lines[6],
            "x".repeat(usize::from(negotiated.0) - 1),
            "{name}: a wide glyph was split across the right edge"
        );
        for &line in &[0, 1, 2, 3, 4, 5, 7, terminal.text_lines.len() - 1] {
            assert_eq!(
                UnicodeWidthStr::width(terminal.text_lines[line].as_str()),
                usize::from(negotiated.0),
                "{name}: box row {line} lost cell alignment"
            );
        }
        let cursor = layout
            .nodes
            .iter()
            .find(|node| node.kind == LayoutKind::TerminalCursor)
            .expect("wide cursor");
        let wide_column = i32::try_from(wide_column).expect("wide column fits layout");
        assert_eq!(cursor.rect.x, terminal.rect.x + wide_column * cell_width);
        assert_eq!(cursor.rect.width, 2 * cell_width);
        assert_eq!(cursor.rect.height, cell_height);
        assert_terminal_controls_and_render(name, metrics, &screen, &chrome, layout, terminal.rect);
    }

    #[test]
    fn rich_claude_terminal_keeps_its_grid_with_optional_controls() {
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let portrait = DisplayMetrics::for_panel(
                i32::try_from(profile.width).expect("profile width fits layout"),
                i32::try_from(profile.height).expect("profile height fits layout"),
                i32::from(profile.pixels_per_inch),
                TextScale::Default,
            );
            assert_claude_terminal(&format!("{} portrait", profile.id), portrait);
            assert_claude_terminal(
                &format!("{} landscape", profile.id),
                DisplayMetrics {
                    width: portrait.height,
                    height: portrait.width,
                    ..portrait
                },
            );
        }
    }

    fn assert_dense_terminal_keyboard(name: &str, metrics: DisplayMetrics, landscape: bool) {
        let keys = TerminalKeys::new();
        let compose = |rows: Vec<String>| {
            crate::ScreenBuilder::new("terminal")
                .top_bar("Terminal")
                .terminal(rows, None)
                .terminal_keys(&keys)
                .build()
        };
        let negotiated = kobo_ui::terminal_grid_for(&compose(Vec::new()), &metrics);
        let screen = compose(vec![
            "Claude Code responsive terminal".into();
            usize::from(negotiated.1)
        ]);
        let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
        let terminal = layout
            .nodes
            .iter()
            .find(|node| node.kind == LayoutKind::TerminalGrid)
            .expect("terminal");
        let keys = layout
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::Cell(..)))
            .collect::<Vec<_>>();
        let mut row_tops = keys.iter().map(|key| key.rect.y).collect::<Vec<_>>();
        row_tops.sort_unstable();
        row_tops.dedup();
        assert_eq!(row_tops.len(), 4, "{name}: keyboard rows");
        let expected_height = if landscape {
            metrics.touch_target_minimum()
        } else {
            metrics.touch_target_default()
        };
        for (index, key) in keys.iter().enumerate() {
            assert_eq!(key.rect.height, expected_height, "{name}: key density");
            assert!(key.rect.x >= layout.content.x && key.rect.y >= layout.content.y);
            assert!(
                key.rect.x + key.rect.width <= layout.content.x + layout.content.width,
                "{name}: key left the content width"
            );
            assert!(
                key.rect.y + key.rect.height <= layout.content.y + layout.content.height,
                "{name}: key left the content height"
            );
            assert!(key.rect.width >= metrics.touch_target_minimum(), "{name}");
            assert_eq!(
                layout.hit_test(
                    key.rect.x + key.rect.width / 2,
                    key.rect.y + key.rect.height / 2
                ),
                key.kind.acts_on(),
                "{name}: key centre is not reachable"
            );
            assert!(terminal.rect.intersection(key.rect).is_none(), "{name}");
            for other in &keys[index + 1..] {
                assert!(key.rect.intersection(other.rect).is_none(), "{name}");
            }
        }
        if landscape {
            assert!(
                terminal.rect.height * 2 > layout.content.height,
                "{name}: terminal kept only {} of {} content pixels",
                terminal.rect.height,
                layout.content.height
            );
        }
    }

    #[test]
    fn terminal_keyboard_density_is_profile_and_orientation_driven() {
        for profile in kobo_profile::SUPPORTED_PROFILES {
            let portrait = DisplayMetrics::for_panel(
                i32::try_from(profile.width).expect("profile width fits layout"),
                i32::try_from(profile.height).expect("profile height fits layout"),
                i32::from(profile.pixels_per_inch),
                TextScale::Default,
            );
            assert_dense_terminal_keyboard(&format!("{} portrait", profile.id), portrait, false);
            assert_dense_terminal_keyboard(
                &format!("{} landscape", profile.id),
                DisplayMetrics {
                    width: portrait.height,
                    height: portrait.width,
                    ..portrait
                },
                true,
            );
        }
    }

    #[test]
    fn the_arrows_send_the_vt100_sequences_the_runtime_promised() {
        let mut keys = TerminalKeys::new();
        assert_eq!(
            tap(&mut keys, "term.up"),
            Some(Typed::Send(b"\x1b[A".to_vec()))
        );
        assert_eq!(
            tap(&mut keys, "term.left"),
            Some(Typed::Send(b"\x1b[D".to_vec()))
        );
    }

    #[test]
    fn both_layers_of_keys_take_the_same_rows_so_neither_hides_the_prompt() {
        // The symbols layer had eleven keys on its third row and wrapped
        // onto a fifth, which covered the newest output and the prompt.
        let metrics = kobo_ui::CLARA_BW_METRICS;
        let key_rows = |keys: &TerminalKeys| {
            let screen = crate::ScreenBuilder::new("terminal")
                .terminal_keys(keys)
                .build();
            let mut tops: Vec<i32> = screen
                .layout_with(&metrics, &kobo_ui::Chrome::measuring(true))
                .nodes
                .iter()
                .filter(|node| matches!(node.kind, LayoutKind::Cell(..)))
                .map(|node| node.rect.y)
                .collect();
            tops.sort_unstable();
            tops.dedup();
            tops
        };
        let mut keys = TerminalKeys::new();
        let letters = key_rows(&keys);
        tap(&mut keys, "kb.layer");
        let symbols = key_rows(&keys);
        assert_eq!(letters.len(), 4);
        assert_eq!(letters, symbols);
    }

    #[test]
    fn the_symbol_layer_reaches_the_characters_a_shell_needs() {
        let mut keys = TerminalKeys::new();
        tap(&mut keys, "kb.layer");
        assert_eq!(tap(&mut keys, "kb.r1c1"), Some(Typed::Send(b"/".to_vec())));
    }

    #[test]
    fn shift_on_the_symbol_layer_reaches_pipes_and_home_directories() {
        // Without these a shell on the reader could not run `ls | wc`,
        // `cd ~` or `echo $HOME`.
        let mut keys = TerminalKeys::new();
        tap(&mut keys, "kb.layer");
        for (key, sent) in [("kb.r1c7", "|"), ("kb.r1c8", "~"), ("kb.r0c3", "$")] {
            tap(&mut keys, "kb.shift");
            assert_eq!(tap(&mut keys, key), Some(Typed::Send(sent.into())));
        }
    }

    #[test]
    fn every_character_the_keys_send_is_drawn_on_the_key_that_sends_it() {
        // The keys are drawn here and decoded by the keyboard, and shift on
        // the symbol layer changes every label at once, so a page drawn from
        // the wrong rows would send one character from under another.
        const PAGES: [&[&str]; 4] = [&[], &["kb.shift"], &["kb.layer"], &["kb.layer", "kb.shift"]];
        for page in PAGES {
            let mut keys = TerminalKeys::new();
            for name in page {
                tap(&mut keys, name);
            }
            let drawn = crate::ScreenBuilder::new("terminal")
                .terminal_keys(&keys)
                .build()
                .nodes
                .into_iter()
                .flat_map(|node| match node {
                    kobo_ui::Node::Grid { cells, .. } => cells,
                    _ => Vec::new(),
                })
                .map(|cell| (cell.action, cell.label))
                .collect::<Vec<_>>();
            for row in 0..3 {
                for column in 0..16 {
                    let action = action_id(&format!("kb.r{row}c{column}"));
                    let Some(Typed::Send(bytes)) = keys.clone().press(action) else {
                        continue;
                    };
                    let sent = String::from_utf8(bytes).expect("a key sends text");
                    assert!(
                        drawn.contains(&(action, sent.clone())),
                        "{page:?}: {sent:?} is sent by a key that is not drawn"
                    );
                }
            }
        }
    }

    #[test]
    fn shift_reaches_capitals_here_too() {
        let mut keys = TerminalKeys::new();
        tap(&mut keys, "kb.shift");
        assert_eq!(tap(&mut keys, "kb.r0c0"), Some(Typed::Send(b"Q".to_vec())));
    }

    #[test]
    fn an_action_that_is_not_a_key_is_left_for_the_application() {
        let mut keys = TerminalKeys::new();
        assert_eq!(tap(&mut keys, "app.something.else"), None);
    }

    #[test]
    fn nothing_is_accumulated_between_keystrokes() {
        // The text keyboard's buffer would otherwise grow forever on a
        // terminal that is never submitted.
        let mut keys = TerminalKeys::new();
        for name in ["kb.r0c0", "kb.r0c1", "kb.r0c2"] {
            tap(&mut keys, name);
        }
        assert!(keys.keyboard().is_empty());
    }
}
