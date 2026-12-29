//! Bounded synthetic evdev replay through Cobalt's real HAL decoders.
use kobo_abi::input as ev;
use kobo_hal::{gesture::HoldTracker, gpio, keys, InputEvent32, TouchDecoder, TouchEvent};
use kobo_profile::PanelPose;
use kobo_protocol::{Key, KeyModifiers, KeyPress};
use std::io;

#[derive(Clone, Debug)]
pub struct Replay {
    decoder: TouchDecoder,
    holds: HoldTracker,
    /// The one simulated keyboard, so a shift replayed in one step is still
    /// down in the next, as it is on a keyboard somebody is holding.
    keyboard: keys::Decoder,
    forward_is_194: bool,
    /// Upright or on its side, once an orientation event has been replayed.
    /// Nothing until then, as on a reader whose sensor has not spoken.
    way_up: Option<kobo_ui::Orientation>,
    raw_events: u64,
    /// Whether a replayed gesture has begun and not ended.
    finger_down: bool,
    /// Set by [`Self::drop_gesture`] until that gesture ends.
    dropping: bool,
}
impl Replay {
    pub fn new(pose: &PanelPose<'_>) -> Self {
        Self {
            decoder: TouchDecoder::default().with_pinches(),
            holds: HoldTracker::default(),
            keyboard: keys::Decoder::default(),
            way_up: None,
            forward_is_194: pose.rotation() % 4 == pose.profile().reference_rotation % 4,
            raw_events: 0,
            finger_down: false,
            dropping: false,
        }
    }
    pub fn set_pinch_steps(&mut self, enabled: bool) {
        self.decoder.set_pinch_steps(enabled);
    }

    pub fn touch(
        &mut self,
        source: &str,
        pose: &PanelPose<'_>,
        millis: u64,
    ) -> io::Result<Vec<(TouchEvent, bool)>> {
        let events = parse(source)?;
        let mut next = self.clone();
        let decoded = events
            .iter()
            .filter_map(|event| {
                next.raw_events = next.raw_events.saturating_add(1);
                let event = next.decoder.push(*event, pose)?;
                let held = next.holds.observe(event, millis);
                let ended = match event {
                    TouchEvent::Up { .. } | TouchEvent::Cancel => true,
                    TouchEvent::Pinch { .. } => next.decoder.is_quiescent(),
                    _ => false,
                };
                next.finger_down = !ended;
                if next.dropping {
                    next.dropping = !ended;
                    return None;
                }
                Some((event, held))
            })
            .collect::<Vec<_>>();
        if decoded
            .iter()
            .filter(|(event, _)| matches!(event, TouchEvent::Up { .. } | TouchEvent::Pinch { .. }))
            .count()
            > 1
        {
            return Err(io::Error::other(
                "split separate gestures into separate input steps so app callbacks can settle",
            ));
        }
        *self = next;
        Ok(decoded)
    }
    /// Drops the rest of the gesture under way, if there is one, through the
    /// finger lifting. For a key that put a different screen on the panel
    /// while a finger was down: the finger was aimed at the screen that has
    /// gone, and its lift is not a tap on the one that replaced it.
    pub fn drop_gesture(&mut self) {
        self.dropping = self.finger_down;
    }
    /// Replays raw keyboard events through the decoder the reader uses, and
    /// returns what they typed and what they left held, in order.
    pub fn keys(&mut self, source: &str) -> io::Result<Vec<keys::KeyEvent>> {
        let events = parse(source)?;
        let mut next = self.clone();
        let decoded = events
            .iter()
            .filter_map(|event| {
                next.raw_events = next.raw_events.saturating_add(1);
                let decoded = next.keyboard.push(*event);
                // The simulated keyboard has nothing to ask, so after a
                // replayed overflow it is taken to have nothing held, and
                // says so if that is news, as the reader's does.
                if next.keyboard.needs_resynchronization() {
                    return next.keyboard.resynchronize(|_| false);
                }
                decoded
            })
            .collect();
        *self = next;
        Ok(decoded)
    }
    /// Lets go of everything held on the simulated keyboard, and says that
    /// nothing is held.
    ///
    /// Said whether or not the decoder had anything down, because a key
    /// pressed by name never went through it: `press alt+tab` holds Alt as
    /// far as the runtime is concerned, and this is how a script or a browser
    /// lets go of it.
    pub fn release_keys(&mut self) -> keys::KeyEvent {
        let _ = self.keyboard.resynchronize(|_| false);
        keys::KeyEvent::Held(KeyModifiers::NONE)
    }
    /// Types `text` on the simulated keyboard, a key at a time: the events
    /// an American keyboard sends for each character, through the same
    /// decoder. A character that layout has no key for is refused, and
    /// nothing before it is typed.
    pub fn type_keys(&mut self, text: &str) -> io::Result<Vec<keys::KeyEvent>> {
        if text.is_empty() || text.chars().count() > 256 {
            return Err(io::Error::other("keys takes 1 to 256 characters"));
        }
        let mut next = self.clone();
        let mut presses = Vec::new();
        for character in text.chars() {
            let events = keys::events_for(Key::Character(character)).ok_or_else(|| {
                io::Error::other(format!(
                    "no key of the simulated keyboard types {character:?}"
                ))
            })?;
            for (code, value) in events {
                next.raw_events = next.raw_events.saturating_add(1);
                presses.extend(next.keyboard.push(InputEvent32 {
                    kind: ev::EV_KEY,
                    code,
                    value,
                }));
            }
        }
        *self = next;
        Ok(presses)
    }
    pub fn gpio(&mut self, source: &str) -> io::Result<Option<bool>> {
        let events = parse(source)?;
        if events.len() != 1 {
            return Err(io::Error::other("one GPIO event per step"));
        }
        self.raw_events = self.raw_events.saturating_add(1);
        if let Some(gpio::GpioEvent::Orientation(way)) = gpio::decode(events[0]) {
            self.way_up = kobod::navigation::held(way).or(self.way_up);
        }
        Ok(match gpio::decode(events[0]) {
            Some(gpio::GpioEvent::Button {
                button: button @ (gpio::Button::Page193 | gpio::Button::Page194),
                pressed: true,
            }) => Some((button == gpio::Button::Page194) == self.forward_is_194),
            Some(gpio::GpioEvent::Orientation(gpio::Orientation::PortraitUp)) => {
                self.forward_is_194 = true;
                None
            }
            Some(gpio::GpioEvent::Orientation(gpio::Orientation::PortraitDown)) => {
                self.forward_is_194 = false;
                None
            }
            _ => None,
        })
    }
    /// How the simulated reader is held, as its replayed events have said.
    pub const fn way_up(&self) -> Option<kobo_ui::Orientation> {
        self.way_up
    }
    pub fn resynchronize(&mut self, state: &str) -> io::Result<()> {
        let snapshot = match state {
            "released" => Some(ev::TouchSnapshot {
                slot: Some(0),
                active: false,
            }),
            "active" => Some(ev::TouchSnapshot {
                slot: Some(0),
                active: true,
            }),
            "unknown" => None,
            _ => {
                return Err(io::Error::other(
                    "resync expects released, active or unknown",
                ))
            }
        };
        if !self.decoder.needs_resynchronization() {
            return Err(io::Error::other(
                "resync needs a report boundary after lost input",
            ));
        }
        self.decoder.resynchronize(snapshot);
        Ok(())
    }
    pub fn tap(
        &mut self,
        x: u32,
        y: u32,
        pose: &PanelPose<'_>,
        millis: u64,
    ) -> io::Result<Vec<(TouchEvent, bool)>> {
        if !self.decoder.is_quiescent() {
            return Err(io::Error::other(
                "finish or resynchronize the active raw gesture before tapping",
            ));
        }
        let (x, y) = pose
            .display_to_touch(x, y)
            .ok_or_else(|| io::Error::other("touch is outside the selected profile"))?;
        self.touch(
            &format!("3 47 0;3 57 1;3 53 {x};3 54 {y};0 0 0;3 57 -1;0 0 0"),
            pose,
            millis,
        )
    }
    /// Independently authored fixture coordinate, not a device event capture.
    pub fn fixture_tap(
        &mut self,
        pose: &PanelPose<'_>,
        millis: u64,
    ) -> io::Result<Vec<(TouchEvent, bool)>> {
        self.tap(pose.width() / 4, pose.height() / 3, pose, millis)
    }
    pub fn is_quiescent(&self) -> bool {
        self.decoder.is_quiescent()
    }
    pub fn json(&self) -> kobo_json::Value {
        kobo_json::ObjectBuilder::new()
            .set("source", "synthetic evdev replay")
            .set("rawEvents", self.raw_events.to_string())
            .set("quiescent", self.decoder.is_quiescent())
            .set(
                "needsResynchronization",
                self.decoder.needs_resynchronization(),
            )
            .set(
                "forwardKey",
                if self.forward_is_194 {
                    194_u32
                } else {
                    193_u32
                },
            )
            .build()
    }
}
/// Reads one key press written by name, such as `a`, `enter` or
/// `ctrl+backspace`.
///
/// For the browser, whose own keyboard has already applied its layout, so
/// there are no raw events to replay: `shift+a` is not accepted for `A`,
/// because the browser reports the character that was typed.
pub fn parse_press(spec: &str) -> io::Result<KeyPress> {
    let refused = || {
        io::Error::other(
            "press expects a character or a key name (enter, backspace, delete, tab, escape, \
             space, left, right, up, down, home, end, pageup, pagedown), after any of ctrl+, \
             alt+, cmd+, shift+ and repeat+",
        )
    };
    let mut modifiers = KeyModifiers::NONE;
    let mut repeat = false;
    let mut rest = spec;
    // A lone `+` is the plus key, so a prefix is only taken when something
    // follows it.
    while let Some((name, after)) = rest.split_once('+').filter(|(_, after)| !after.is_empty()) {
        match name {
            "shift" => modifiers.shift = true,
            "ctrl" => modifiers.control = true,
            "alt" => modifiers.alt = true,
            "cmd" => modifiers.command = true,
            // A key the browser says is being held, so an application
            // that treats a held key differently is shown one.
            "repeat" => repeat = true,
            _ => return Err(refused()),
        }
        rest = after;
    }
    let mut characters = rest.chars();
    let key = match (characters.next(), characters.next()) {
        (Some(character), None) if !character.is_control() => Key::Character(character),
        _ => match rest {
            "space" => Key::Character(' '),
            "enter" => Key::Enter,
            "backspace" => Key::Backspace,
            "delete" => Key::Delete,
            "tab" => Key::Tab,
            "escape" => Key::Escape,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            _ => return Err(refused()),
        },
    };
    Ok(KeyPress {
        key,
        modifiers,
        repeat,
    })
}
fn parse(source: &str) -> io::Result<Vec<InputEvent32>> {
    if source.len() > 4096 {
        return Err(io::Error::other("input step exceeds 4096 bytes"));
    }
    let mut events = Vec::new();
    for record in source.split(';') {
        if events.len() == 64 {
            return Err(io::Error::other("input step exceeds 64 events"));
        }
        let values = record.split_whitespace().collect::<Vec<_>>();
        let event = match values.as_slice() {
            [kind, code, value] => kind
                .parse()
                .ok()
                .zip(code.parse().ok())
                .zip(value.parse().ok())
                .map(|((kind, code), value)| InputEvent32 { kind, code, value }),
            _ => None,
        }
        .ok_or_else(|| {
            io::Error::other("input events use TYPE CODE VALUE, separated by semicolons")
        })?;
        events.push(event);
    }
    Ok(events)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_taps_reach_same_display_position_on_three_profile_poses() {
        for id in ["clara-hd-376", "libra-h2o-384", "libra-2-388"] {
            let profile = kobo_profile::SUPPORTED_PROFILES
                .iter()
                .copied()
                .find(|p| p.id == id)
                .unwrap();
            let pose = PanelPose::reference(profile);
            let mut replay = Replay::new(&pose);
            let events = replay.fixture_tap(&pose, 0).unwrap();
            assert_eq!(
                events.last(),
                Some(&(
                    TouchEvent::Up {
                        x: pose.width() / 4,
                        y: pose.height() / 3
                    },
                    false
                ))
            );
            assert!(replay.is_quiescent());
        }
    }
    #[test]
    fn real_decoder_handles_taps_holds_lost_input_and_explicit_recovery() {
        let pose = &super::super::POSE;
        let mut replay = Replay::new(pose);
        let tap = replay.tap(100, 200, pose, 0).unwrap();
        assert!(matches!(
            tap.as_slice(),
            [
                (TouchEvent::Down { .. }, false),
                (TouchEvent::Up { .. }, false)
            ]
        ));
        let (x, y) = pose.display_to_touch(100, 200).unwrap();
        replay
            .touch(&format!("3 47 0;3 57 2;3 53 {x};3 54 {y};0 0 0"), pose, 0)
            .unwrap();
        assert!(matches!(
            replay.touch("3 57 -1;0 0 0", pose, 500).unwrap().as_slice(),
            [(TouchEvent::Up { .. }, true)]
        ));
        let dropped = replay.touch("0 3 0;0 0 0", pose, 1000).unwrap();
        assert_eq!(dropped, vec![(TouchEvent::Cancel, false)]);
        assert!(replay.tap(100, 200, pose, 1000).is_err());
        replay.resynchronize("active").unwrap();
        assert!(replay.tap(100, 200, pose, 1000).is_err());
        replay.touch("0 0 0", pose, 1000).unwrap();
        replay.resynchronize("released").unwrap();
        assert_eq!(replay.tap(100, 200, pose, 1000).unwrap().len(), 2);
    }
    #[test]
    fn replayed_keys_are_typed_by_the_readers_own_decoder_and_shift_holds_across_steps() {
        let mut replay = Replay::new(&super::super::POSE);
        // Shift goes down in one step and the letter arrives in the next.
        let shift = KeyModifiers {
            shift: true,
            ..KeyModifiers::NONE
        };
        assert_eq!(
            replay.keys("1 42 1").unwrap(),
            [keys::KeyEvent::Held(shift)],
            "nothing is typed, and the runtime hears what is held"
        );
        let typed = replay.keys("1 30 1;1 30 0;1 42 0;1 30 1;1 30 0").unwrap();
        assert_eq!(
            typed,
            [
                keys::KeyEvent::Press(KeyPress {
                    key: Key::Character('A'),
                    modifiers: shift,
                    repeat: false,
                }),
                keys::KeyEvent::Held(KeyModifiers::NONE),
                keys::KeyEvent::Press(KeyPress::character('a')),
            ]
        );
        let before = replay.json();
        assert!(replay.keys("1 30 1;invalid").is_err());
        assert_eq!(replay.json(), before);
    }
    #[test]
    fn a_sentence_is_typed_a_key_at_a_time_and_an_untypeable_one_types_nothing() {
        let mut replay = Replay::new(&super::super::POSE);
        let typed = replay.type_keys("Tea, 2 cups?").unwrap();
        let text = typed
            .iter()
            .filter_map(|event| match event {
                keys::KeyEvent::Press(press) => press.typed(),
                _ => None,
            })
            .collect::<String>();
        assert_eq!(text, "Tea, 2 cups?");
        let before = replay.json();
        assert!(replay.type_keys("caf\u{e9}").is_err());
        assert!(replay.type_keys("").is_err());
        assert_eq!(replay.json(), before);
    }
    #[test]
    fn the_reader_is_held_the_way_its_last_orientation_event_said() {
        let mut replay = Replay::new(&super::super::POSE);
        assert_eq!(replay.way_up(), None, "a sensor that has not spoken");
        replay.gpio("4 3 25").unwrap(); // On its side.
        assert_eq!(replay.way_up(), Some(kobo_ui::Orientation::Landscape));
        replay.gpio("4 3 28").unwrap(); // Put down face up: no change.
        assert_eq!(replay.way_up(), Some(kobo_ui::Orientation::Landscape));
        replay.gpio("4 3 24").unwrap(); // Upright.
        assert_eq!(replay.way_up(), Some(kobo_ui::Orientation::Portrait));
        // A page key is not an orientation.
        replay.gpio("1 194 1").unwrap();
        assert_eq!(replay.way_up(), Some(kobo_ui::Orientation::Portrait));
    }
    #[test]
    fn a_press_written_by_name_is_the_key_it_names() {
        assert_eq!(parse_press("a").unwrap(), KeyPress::character('a'));
        assert_eq!(parse_press("+").unwrap(), KeyPress::character('+'));
        assert_eq!(parse_press("é").unwrap(), KeyPress::character('é'));
        assert_eq!(parse_press("space").unwrap(), KeyPress::character(' '));
        assert_eq!(parse_press("enter").unwrap(), KeyPress::plain(Key::Enter));
        let word_back = parse_press("ctrl+backspace").unwrap();
        assert_eq!(word_back.key, Key::Backspace);
        assert!(word_back.modifiers.control && !word_back.modifiers.shift);
        let plus = parse_press("cmd+shift++").unwrap();
        assert_eq!(plus.key, Key::Character('+'));
        assert!(plus.modifiers.command && plus.modifiers.shift);
        let held = parse_press("repeat+shift+M").unwrap();
        assert!(held.repeat && held.modifiers.shift);
        assert_eq!(held.key, Key::Character('M'));
        assert!(!parse_press("m").unwrap().repeat);
        for refused in ["", "enterr", "hyper+a", "ctrl+", "\n"] {
            assert!(parse_press(refused).is_err(), "{refused:?}");
        }
    }
    #[test]
    fn page_keys_use_hal_edges_and_portrait_mapping_and_bad_records_do_not_mutate() {
        let mut replay = Replay::new(&super::super::POSE);
        replay.gpio("4 3 24").unwrap(); // HAL PortraitUp.
        assert_eq!(replay.gpio("1 194 1").unwrap(), Some(true));
        assert_eq!(replay.gpio("1 194 0").unwrap(), None);
        assert_eq!(replay.gpio("1 194 2").unwrap(), None);
        replay.gpio("4 3 23").unwrap();
        assert_eq!(replay.gpio("1 194 1").unwrap(), Some(false));
        let before = replay.json();
        assert!(replay
            .touch("3 47 0;invalid", &super::super::POSE, 0)
            .is_err());
        assert_eq!(replay.json(), before);
    }
}
