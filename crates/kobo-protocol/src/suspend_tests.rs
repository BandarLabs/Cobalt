use super::*;

#[test]
fn suspend_messages_are_bounded_generation_scoped_and_version_gated() {
    for message in [
        Message::SleepScreen { generation: 9 },
        Message::ScheduledWake { occurrence: 9 },
        Message::PrepareSuspend { generation: 9 },
        Message::SuspendReady {
            generation: 9,
            ready: true,
        },
        Message::Resume {
            generation: 9,
            reason: WakeReason::Scheduled,
        },
    ] {
        let frame = Frame {
            version: VERSION,
            request_id: 0,
            message,
        };
        let bytes = encode(&frame).unwrap();
        assert_eq!(decode(&bytes).unwrap(), frame);
        for length in 0..bytes.len() {
            assert!(decode(&bytes[..length]).is_err());
        }
        for version in [
            crate::DICTIONARY_VERSION,
            LEGACY_VERSION,
            FOLIO_VERSION,
            SELECTED_GRID_VERSION,
        ] {
            assert!(encode(&Frame {
                version,
                ..frame.clone()
            })
            .is_err());
            let mut older = bytes.clone();
            older[4] = version;
            assert!(decode(&older).is_err());
        }
        let mut zero = bytes.clone();
        zero[HEADER_LEN..HEADER_LEN + 8].fill(0);
        assert!(decode(&zero).is_err());
        if matches!(frame.message, Message::SuspendReady { .. }) {
            let mut invalid = bytes;
            *invalid.last_mut().unwrap() = 2;
            assert!(decode(&invalid).is_err());
        }
    }
    assert!(encode(&Frame {
        version: VERSION,
        request_id: 0,
        message: Message::PrepareSuspend { generation: 0 }
    })
    .is_err());
}

#[test]
fn the_book_being_read_round_trips_and_refuses_what_a_panel_could_not_draw() {
    let frame = Frame {
        version: VERSION,
        request_id: 3,
        message: Message::DeviceRequest(DeviceRequest::ReadNow),
    };
    let bytes = encode(&frame).unwrap();
    assert_eq!(decode(&bytes).unwrap(), frame);

    let answer = Frame {
        version: VERSION,
        request_id: 3,
        message: Message::DeviceResult(DeviceResult::ReadingNow(ReadingNow {
            title: "Piranesi".into(),
            author: "Susanna Clarke".into(),
            percent: 42,
        })),
    };
    let bytes = encode(&answer).unwrap();
    assert_eq!(decode(&bytes).unwrap(), answer);

    for (title, author, percent) in [
        (String::new(), String::new(), 0),
        ("x".repeat(MAX_LIBRARY_TITLE_LEN + 1), String::new(), 0),
        (
            "Piranesi".to_owned(),
            "y".repeat(MAX_LIBRARY_TITLE_LEN + 1),
            0,
        ),
        ("Piranesi".to_owned(), String::new(), 101),
    ] {
        let refused = Frame {
            version: VERSION,
            request_id: 3,
            message: Message::DeviceResult(DeviceResult::ReadingNow(ReadingNow {
                title,
                author,
                percent,
            })),
        };
        assert!(
            encode(&refused).is_err(),
            "a reading answer a panel could not draw was encoded"
        );
    }
}
