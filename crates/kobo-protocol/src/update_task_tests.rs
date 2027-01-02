use super::*;

fn update(method: UpdateMethod) -> Task {
    Task::Update {
        method,
        url: "https://reader.test/v1/entries".into(),
        body: "{\"title\":\"Café\"}".into(),
        content_type: "application/json".into(),
        credential: Some(Credential::in_header("miniflux", "X-Auth-Token")),
        headers: vec![Header::new("Accept", "application/json")],
        max_bytes: 1024,
    }
}

#[test]
fn update_wire_round_trips_and_refuses_unknown_methods_and_old_versions() {
    for method in [UpdateMethod::Put, UpdateMethod::Patch] {
        let frame = Frame {
            version: VERSION,
            request_id: 7,
            message: Message::Spawn {
                task: TaskId(9),
                work: update(method),
            },
        };
        let bytes = encode(&frame).unwrap();
        assert_eq!(decode(&bytes).unwrap(), frame);
        assert_eq!(bytes[HEADER_LEN + 4], 4, "new task tag");
        let mut unknown = bytes.clone();
        unknown[HEADER_LEN + 5] = 2;
        assert!(decode(&unknown).is_err());
        for version in [
            DICTIONARY_VERSION,
            LEGACY_VERSION,
            FOLIO_VERSION,
            SELECTED_GRID_VERSION,
        ] {
            let mut older = frame.clone();
            older.version = version;
            assert!(encode(&older).is_err());
            let mut older_wire = bytes.clone();
            older_wire[4] = version;
            assert!(decode(&older_wire).is_err());
        }
        for end in HEADER_LEN..bytes.len() {
            assert!(decode(&bytes[..end]).is_err(), "truncation {end}");
        }
    }
}

#[test]
fn an_auto_hidden_top_bar_costs_nothing_for_the_screens_that_never_ask() {
    let plain = Screen::new(1, Vec::new());
    let asking = Screen::new(1, Vec::new()).with_auto_hidden_top_bar(true);
    let frame = |screen: Screen, version| Frame {
        version,
        request_id: 3,
        message: Message::SetScreen(screen),
    };
    // The whole point of carrying it in the presence byte: a screen that
    // does not ask encodes the bytes it always did, so nothing published
    // has to be republished for a flag it never sets. The current protocol
    // adds only its accent byte at the very end, zero for a screen with none.
    let current = encode(&frame(plain.clone(), VERSION)).unwrap();
    assert_eq!(
        encode(&frame(plain.clone(), SUSPEND_VERSION)).unwrap()[HEADER_LEN..],
        current[HEADER_LEN..current.len() - 1]
    );
    assert_eq!(current.last(), Some(&0));

    let decoded = decode(&encode(&frame(asking.clone(), VERSION)).unwrap()).unwrap();
    let Message::SetScreen(screen) = decoded.message else {
        panic!("screen");
    };
    assert!(screen.auto_hide_top_bar, "the ask must survive the wire");

    // An older runtime was never told about hiding, so asking it is not
    // encoded at all rather than encoded and silently misread.
    let older = decode(&encode(&frame(asking, SUSPEND_VERSION)).unwrap()).unwrap();
    let Message::SetScreen(screen) = older.message else {
        panic!("screen");
    };
    assert!(
        !screen.auto_hide_top_bar,
        "a protocol that cannot hide a bar must not claim to have hidden one"
    );
}

#[test]
fn taps_to_the_edge_survive_the_wire_and_leave_an_older_runtime_with_a_hidden_bar() {
    let frame = |screen: kobo_ui::Screen, version: u8| Frame {
        version,
        request_id: 0,
        message: Message::SetScreen(screen),
    };
    let bare = kobo_ui::Screen::new(1, Vec::new()).with_auto_hidden_top_bar(true);
    let barred = bare
        .clone()
        .with_top_bar(kobo_ui::TopBar::new(kobo_ui::NodeId(2), "Clock"));
    for plain in [bare, barred] {
        let asking = plain.clone().with_taps_to_the_edge(true);
        let there = |screen: &kobo_ui::Screen, version| {
            let bytes = encode(&frame(screen.clone(), version)).unwrap();
            match decode(&bytes).unwrap().message {
                Message::SetScreen(screen) => (screen, bytes),
                _ => panic!("screen"),
            }
        };
        assert_eq!(there(&asking, EDGE_TAPS_VERSION).0, asking);
        let (older, bytes) = there(&asking, EDGE_TAPS_VERSION - 1);
        assert!(older.auto_hide_top_bar && !older.taps_to_the_edge);
        assert_eq!(bytes, there(&plain, EDGE_TAPS_VERSION - 1).1);
        // The byte that an older runtime was never told of is refused there.
        let mut claimed = there(&asking, EDGE_TAPS_VERSION).1;
        claimed[4] = EDGE_TAPS_VERSION - 1;
        assert!(decode(&claimed).is_err());
    }
    // A bar that never hides has no edge to give.
    let shown = kobo_ui::Screen::new(1, Vec::new()).with_taps_to_the_edge(true);
    let bytes = encode(&frame(shown, VERSION)).unwrap();
    let Message::SetScreen(back) = decode(&bytes).unwrap().message else {
        panic!("screen");
    };
    assert!(!back.taps_to_the_edge);
}

#[test]
fn suspend_still_reaches_an_application_built_before_this_protocol() {
    // Suspend arrived at protocol 14, and the guard that admits it was
    // written as "the current version". Moving the current version left
    // every published application unable to be told the cover had closed.
    for message in [
        Message::PrepareSuspend { generation: 4 },
        Message::SuspendReady {
            generation: 4,
            ready: true,
        },
    ] {
        let frame = Frame {
            version: SUSPEND_VERSION,
            request_id: 2,
            message,
        };
        assert_eq!(
            decode(&encode(&frame).unwrap()).unwrap(),
            frame,
            "a protocol 14 application must still be suspendable"
        );
    }
}

#[test]
fn an_application_published_before_this_protocol_still_speaks_to_it() {
    // The case that must never break: a reader updates, and every
    // application already installed on it carries on. Those binaries were
    // built against protocol 14 and will never be rebuilt, so 14 has to
    // keep working in a runtime that has moved on to 15.
    let screen = Screen::new(
        7,
        vec![Node::Heading {
            id: NodeId(1),
            level: 1,
            text: "Chapter".into(),
        }],
    )
    .with_top_bar(TopBar::new(NodeId(2), "Books"))
    .with_reading(true)
    .with_typography(kobo_ui::Typography::Folio);
    let frame = Frame {
        version: SUSPEND_VERSION,
        request_id: 5,
        message: Message::SetScreen(screen),
    };
    assert_eq!(
        decode(&encode(&frame).unwrap()).unwrap(),
        frame,
        "a protocol 14 screen must survive a protocol 15 runtime unchanged"
    );

    // The handshake decides the session, and the runtime answers in the
    // version the application opened with rather than its own newest.
    let hello = Frame {
        version: SUSPEND_VERSION,
        request_id: 1,
        message: Message::Hello {
            name: "books".into(),
        },
    };
    let decoded = decode(&encode(&hello).unwrap()).unwrap();
    assert_eq!(
        decoded.version, SUSPEND_VERSION,
        "the runtime must keep speaking the version the application opened with"
    );
}

#[test]
fn a_bar_hidden_by_a_protocol_that_has_no_such_flag_is_refused() {
    // Byte 4 is the version and the presence byte follows the screen id.
    // A payload that sets the auto-hide bit while naming protocol 14 is
    // malformed: granting it would let a crafted frame take the way out
    // off a screen on a runtime that cannot give it back.
    let frame = Frame {
        version: VERSION,
        request_id: 1,
        message: Message::SetScreen(Screen::new(1, Vec::new()).with_auto_hidden_top_bar(true)),
    };
    let mut bytes = encode(&frame).unwrap();
    assert_eq!(bytes[HEADER_LEN + 4], 2, "an auto-hidden bar with no bar");
    bytes[4] = SUSPEND_VERSION;
    assert!(decode(&bytes).is_err());
}

#[test]
fn update_tasks_enforce_existing_body_and_header_bounds() {
    let mut work = update(UpdateMethod::Put);
    assert!(work.is_sendable());
    if let Task::Update { body, .. } = &mut work {
        *body = "x".repeat(MAX_POST_BODY_LEN + 1);
    }
    assert!(!work.is_sendable());
    assert!(encoded_task_len(&work).is_err());
    let mut work = update(UpdateMethod::Patch);
    if let Task::Update { headers, .. } = &mut work {
        headers.push(Header::new("Bad\r\nHeader", "value"));
    }
    assert!(!work.is_sendable());
    assert!(encoded_task_len(&work).is_err());
}

#[test]
fn a_change_keeps_to_the_shorter_address_whatever_its_headers_say() {
    let mut change = update(UpdateMethod::Put);
    for (length, arrives) in [(MAX_URL_LEN, true), (MAX_URL_LEN + 1, false)] {
        if let Task::Update { url, headers, .. } = &mut change {
            *url = format!("https://example.org/{}", "x".repeat(length - 20));
            *headers = vec![Header::new(EXCHANGE_HEADER, "framed")];
        }
        assert_eq!(change.is_sendable(), arrives);
        let sent = encode(&Frame {
            version: VERSION,
            request_id: 1,
            message: Message::Spawn {
                task: TaskId(1),
                work: change.clone(),
            },
        })
        .expect("strings of this length can be written");
        assert_eq!(decode(&sent).is_ok(), arrives, "both ends must agree");
    }
}

#[test]
fn only_a_request_written_out_in_full_may_ask_for_a_long_answer() {
    let limit = |headers: &[(&str, &str)]| {
        let work = Task::Post {
            url: "https://example.org/".into(),
            body: String::new(),
            content_type: "text/plain".into(),
            credential: None,
            headers: headers.iter().map(|h| Header::new(h.0, h.1)).collect(),
            max_bytes: u32::MAX,
        };
        let expected = work.answer_limit();
        let sent = encode(&Frame {
            version: VERSION,
            request_id: 1,
            message: Message::Spawn {
                task: TaskId(1),
                work,
            },
        })
        .unwrap();
        let Message::Spawn {
            work: Task::Post { max_bytes, .. },
            ..
        } = decode(&sent).unwrap().message
        else {
            panic!("not a post");
        };
        assert_eq!(max_bytes, expected);
        max_bytes
    };
    let (framed, long) = (("X-Cobalt-Exchange", "framed"), (LARGE_ANSWER_HEADER, "1"));
    assert_eq!(limit(&[]), MAX_TASK_BYTES_U32);
    assert_eq!(limit(&[long]), MAX_TASK_BYTES_U32);
    assert_eq!(limit(&[framed]), MAX_TASK_BYTES_U32);
    assert_eq!(limit(&[framed, long]), MAX_LARGE_ANSWER);
}

#[test]
fn what_a_site_was_sent_and_what_it_answered_is_not_written_about() {
    let secret = "session=0123";
    let work = Task::Post {
        url: "https://example.org/".into(),
        body: format!("\0Cobalt-Request GET\ncookie: {secret}\n\n"),
        content_type: "application/x-cobalt-request".into(),
        credential: None,
        headers: vec![Header::new(EXCHANGE_HEADER, "framed")],
        max_bytes: 100,
    };
    let answer = format!("\0Cobalt-Exchange 200 https://example.org/\nset-cookie: {secret}\n\n");
    let outcome = TaskOutcome::Completed(answer.clone().into_bytes());
    let bytes = format!("{:?}", answer.as_bytes());
    for written in [
        format!("{work:?}"),
        format!("{outcome:?}"),
        format!(
            "{:?}",
            Message::TaskOutcome {
                task: TaskId(1),
                outcome
            }
        ),
        format!(
            "{:#?}",
            Message::Spawn {
                task: TaskId(1),
                work
            }
        ),
    ] {
        assert!(!written.contains(secret), "{written}");
        assert!(!written.contains(&bytes[1..40]), "{written}");
    }
}
