use super::*;

fn round_trip(version: u8, screen: &Screen) -> Screen {
    let frame = Frame {
        version,
        request_id: 3,
        message: Message::SetScreen(screen.clone()),
    };
    let bytes = encode(&frame).expect("encodes");
    match decode(&bytes).expect("decodes").message {
        Message::SetScreen(screen) => screen,
        other => panic!("expected a screen, got {other:?}"),
    }
}

fn terminal(look: TerminalLook, cursor: Option<Caret>) -> Screen {
    Screen::new(
        7,
        vec![Node::Terminal {
            id: NodeId(4),
            rows: vec!["~ $ uptime".into()],
            cursor,
            look,
            styles: Vec::new(),
        }],
    )
}

/// Every look arrives as sent, with and without a cursor.
#[test]
fn every_terminal_look_survives_the_wire() {
    for cursor in [None, Some(Caret::new(0, 10))] {
        for look in TerminalLook::ALL {
            let screen = terminal(look, cursor);
            assert_eq!(round_trip(VERSION, &screen), screen);
        }
    }
}

/// A paper terminal is written exactly as it was before looks existed, so a
/// runtime that predates them reads it.
#[test]
fn a_paper_terminal_is_written_as_it_always_was() {
    let frame = Frame {
        version: VERSION,
        request_id: 3,
        message: Message::SetScreen(terminal(TerminalLook::Paper, Some(Caret::new(0, 10)))),
    };
    let bytes = encode(&frame).expect("encodes");
    // The cursor flag sits just before the cursor's two u16s at the end of
    // the node; nothing else follows a lone terminal but the screen's tail.
    let flag_at = bytes
        .windows(5)
        .rposition(|window| window == [1, 0, 0, 0, 10])
        .expect("the cursor is written");
    assert_eq!(bytes[flag_at], 1);
}

/// A runtime from before looks is sent paper rather than a flag it cannot
/// read, and keeps the cursor.
#[test]
fn an_older_runtime_is_sent_paper() {
    let cursor = Some(Caret::new(0, 10));
    for look in TerminalLook::ALL {
        let older = round_trip(TERMINAL_LOOK_VERSION - 1, &terminal(look, cursor));
        assert_eq!(older.nodes, terminal(TerminalLook::Paper, cursor).nodes);
    }
}

fn styled(look: TerminalLook, cursor: Option<Caret>) -> Screen {
    let red_on_default = TerminalStyle {
        foreground: TerminalColour::Indexed(1),
        background: TerminalColour::Default,
        flags: TerminalStyle::BOLD,
    };
    let selected = TerminalStyle {
        foreground: TerminalColour::Rgb([0x11, 0x22, 0x33]),
        background: TerminalColour::Rgb([0xEE, 0xDD, 0xCC]),
        flags: TerminalStyle::INVERSE | TerminalStyle::UNDERLINE | TerminalStyle::DIM,
    };
    Screen::new(
        7,
        vec![Node::Terminal {
            id: NodeId(4),
            rows: vec!["error: no such file".into(), String::new(), "> open".into()],
            cursor,
            look,
            styles: vec![
                vec![TerminalRun {
                    start: 0,
                    length: 5,
                    style: red_on_default,
                }],
                Vec::new(),
                vec![TerminalRun {
                    start: 0,
                    length: 40,
                    style: selected,
                }],
            ],
        }],
    )
}

/// Styled runs arrive as sent, every colour kind and flag, beside every look
/// and with or without a cursor.
#[test]
fn styled_runs_survive_the_wire() {
    for cursor in [None, Some(Caret::new(2, 6))] {
        for look in TerminalLook::ALL {
            let screen = styled(look, cursor);
            assert_eq!(round_trip(VERSION, &screen), screen);
        }
    }
}

/// A runtime from before styles is sent the rows plain, which it can draw,
/// rather than runs it would refuse the screen for.
#[test]
fn an_older_runtime_is_sent_plain_rows() {
    let cursor = Some(Caret::new(2, 6));
    let older = round_trip(
        TERMINAL_LOOK_VERSION - 1,
        &styled(TerminalLook::Dark, cursor),
    );
    let Node::Terminal { styles, rows, .. } = &older.nodes[0] else {
        panic!("a terminal");
    };
    assert!(styles.is_empty());
    assert_eq!(rows.len(), 3);
}

/// A style flag this build does not know is refused rather than drawn as
/// something it is not.
#[test]
fn an_unknown_style_flag_is_refused() {
    let mut screen = styled(TerminalLook::Paper, None);
    if let Node::Terminal { styles, .. } = &mut screen.nodes[0] {
        styles[0][0].style.flags = 0x80;
    }
    let frame = Frame {
        version: VERSION,
        request_id: 3,
        message: Message::SetScreen(screen),
    };
    let bytes = encode(&frame).expect("encodes");
    assert!(decode(&bytes).is_err());
}
