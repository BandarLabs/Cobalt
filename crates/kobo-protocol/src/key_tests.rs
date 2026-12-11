use super::*;

fn frame(press: KeyPress) -> Frame {
    Frame {
        version: VERSION,
        request_id: 0,
        message: Message::Key(press),
    }
}

fn every_named_key() -> [Key; 13] {
    [
        Key::Enter,
        Key::Backspace,
        Key::Delete,
        Key::Tab,
        Key::Escape,
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
    ]
}

#[test]
fn every_key_arrives_as_the_key_that_was_pressed() {
    let characters = ['a', 'Z', '5', '%', ' ', 'é', 'ß', '€', '字'];
    let keys = characters
        .into_iter()
        .map(Key::Character)
        .chain(every_named_key());
    for key in keys {
        let sent = frame(KeyPress::plain(key));
        let bytes = encode(&sent).expect("encode");
        assert_eq!(decode(&bytes).expect("decode"), sent);
        for length in 0..bytes.len() {
            assert!(decode(&bytes[..length]).is_err(), "{key:?} cut to {length}");
        }
    }
}

#[test]
fn what_was_held_and_whether_the_key_repeated_survive_the_wire() {
    for bits in 0_u8..32 {
        let press = KeyPress {
            key: Key::Character('s'),
            modifiers: KeyModifiers {
                shift: bits & 1 != 0,
                control: bits & 2 != 0,
                alt: bits & 4 != 0,
                command: bits & 8 != 0,
            },
            repeat: bits & 16 != 0,
        };
        let sent = frame(press);
        assert_eq!(
            decode(&encode(&sent).expect("encode")).expect("decode"),
            sent
        );
    }
}

#[test]
fn a_control_character_is_never_carried_as_something_to_type() {
    for character in ['\n', '\r', '\t', '\u{8}', '\u{1b}', '\u{7f}', '\0'] {
        assert!(
            encode(&frame(KeyPress::character(character))).is_err(),
            "{character:?} was encoded"
        );
    }
    // The same refusal on the way in, for a sender that does not check.
    let mut bytes = encode(&frame(KeyPress::character('a'))).expect("encode");
    let codepoint = HEADER_LEN + 1;
    bytes[codepoint..codepoint + 4].copy_from_slice(&u32::from('\n').to_be_bytes());
    assert!(decode(&bytes).is_err());
    // A surrogate is not a character at all.
    bytes[codepoint..codepoint + 4].copy_from_slice(&0xD800_u32.to_be_bytes());
    assert!(decode(&bytes).is_err());
}

#[test]
fn a_key_or_a_flag_this_protocol_does_not_name_is_refused() {
    let mut unknown_key = encode(&frame(KeyPress::plain(Key::Enter))).expect("encode");
    unknown_key[HEADER_LEN] = 14;
    assert!(decode(&unknown_key).is_err());

    let mut unknown_flag = encode(&frame(KeyPress::plain(Key::Enter))).expect("encode");
    unknown_flag[HEADER_LEN + 1] = 1 << 5;
    assert!(decode(&unknown_flag).is_err());
}

#[test]
fn a_key_cannot_be_sent_at_a_protocol_from_before_keyboards() {
    let bytes = encode(&frame(KeyPress::character('a'))).expect("encode");
    for version in ACCEPTED_VERSIONS {
        if version >= KEYBOARD_VERSION {
            continue;
        }
        let older = Frame {
            version,
            ..frame(KeyPress::character('a'))
        };
        assert!(encode(&older).is_err(), "encoded at {version}");
        let mut relabelled = bytes.clone();
        relabelled[4] = version;
        assert!(decode(&relabelled).is_err(), "decoded at {version}");
    }
}

#[test]
fn an_application_asks_for_the_keys_and_can_stop_asking() {
    for listening in [true, false] {
        let sent = Frame {
            version: VERSION,
            request_id: 0,
            message: Message::ListenForKeys { listening },
        };
        let bytes = encode(&sent).expect("encode");
        assert_eq!(decode(&bytes).expect("decode"), sent);
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        let mut neither = bytes.clone();
        neither[HEADER_LEN] = 2;
        assert!(decode(&neither).is_err());
        let older = Frame {
            version: QUIET_TYPE_VERSION,
            ..sent
        };
        assert!(encode(&older).is_err());
        let mut relabelled = bytes;
        relabelled[4] = QUIET_TYPE_VERSION;
        assert!(decode(&relabelled).is_err());
    }
}

#[test]
fn a_shortcut_is_not_mistaken_for_the_letter_it_is_made_with() {
    assert_eq!(KeyPress::character('s').typed(), Some('s'));
    let shifted = KeyPress {
        modifiers: KeyModifiers {
            shift: true,
            ..KeyModifiers::NONE
        },
        ..KeyPress::character('S')
    };
    assert_eq!(shifted.typed(), Some('S'));
    for modifiers in [
        KeyModifiers {
            control: true,
            ..KeyModifiers::NONE
        },
        KeyModifiers {
            alt: true,
            ..KeyModifiers::NONE
        },
        KeyModifiers {
            command: true,
            ..KeyModifiers::NONE
        },
    ] {
        let press = KeyPress {
            modifiers,
            ..KeyPress::character('s')
        };
        assert_eq!(press.typed(), None);
    }
    assert_eq!(KeyPress::plain(Key::Enter).typed(), None);
}

#[test]
fn an_application_asks_how_the_reader_is_held_and_is_told_each_answer() {
    let messages = [
        Message::WatchOrientation { watching: true },
        Message::WatchOrientation { watching: false },
        Message::Held { orientation: None },
        Message::Held {
            orientation: Some(Orientation::Portrait),
        },
        Message::Held {
            orientation: Some(Orientation::Landscape),
        },
    ];
    for message in messages {
        let sent = Frame {
            version: VERSION,
            request_id: 0,
            message,
        };
        let bytes = encode(&sent).expect("encode");
        assert_eq!(decode(&bytes).expect("decode"), sent);
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        let older = Frame {
            version: QUIET_TYPE_VERSION,
            ..sent.clone()
        };
        assert!(encode(&older).is_err(), "{older:?}");
        let mut relabelled = bytes.clone();
        relabelled[4] = QUIET_TYPE_VERSION;
        assert!(decode(&relabelled).is_err());
        // A way of being held this protocol has no name for is refused.
        let mut unknown = bytes;
        unknown[HEADER_LEN] = 3;
        assert!(decode(&unknown).is_err(), "{sent:?}");
    }
}

#[test]
fn an_application_says_which_way_its_sideways_page_lies() {
    for turn in [
        kobo_ui::LandscapeTurn::Clockwise,
        kobo_ui::LandscapeTurn::CounterClockwise,
    ] {
        let sent = Frame {
            version: VERSION,
            request_id: 0,
            message: Message::TurnSideways { turn },
        };
        let bytes = encode(&sent).expect("encode");
        assert_eq!(decode(&bytes).expect("decode"), sent);
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        let older = Frame {
            version: QUIET_TYPE_VERSION,
            ..sent.clone()
        };
        assert!(encode(&older).is_err(), "{older:?}");
        let mut unknown = bytes;
        unknown[HEADER_LEN] = 2;
        assert!(decode(&unknown).is_err(), "a third way is refused");
    }
}
