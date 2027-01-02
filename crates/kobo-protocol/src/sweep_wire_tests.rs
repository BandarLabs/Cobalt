use super::*;
use kobo_ui::{
    Accent, ParagraphPresentation, RichTextSpan, TextPresentation, TextSelection, TextSweep,
};

/// The newest protocol from before a held word could be drawn out.
const BEFORE: u8 = SWEEP_VERSION - 1;

/// Where a frame's header says which protocol it is in.
const VERSION_BYTE: usize = 4;

fn frame(version: u8, message: Message) -> Frame {
    Frame {
        version,
        request_id: 5,
        message,
    }
}

/// What arrives of `screen` at the other end. The edition of the type is not
/// sent: it is read off the version, which other tests hold to, so it is set
/// back here and the rest can be compared whole.
fn round_trip(version: u8, screen: &Screen) -> Screen {
    let bytes = encode(&frame(version, Message::SetScreen(screen.clone()))).expect("encodes");
    match decode(&bytes).expect("decodes").message {
        Message::SetScreen(arrived) => arrived.with_typography(screen.typography),
        other => panic!("expected a screen, got {other:?}"),
    }
}

fn page(tint: Option<Accent>) -> Screen {
    let text = "It was the best of times, it was the worst of times.";
    let washed = TextPresentation {
        highlighted: true,
        tint,
        ..TextPresentation::default()
    };
    Screen::new(
        1,
        vec![Node::RichText {
            id: NodeId(1),
            text: text.into(),
            spans: vec![
                RichTextSpan {
                    start: 0,
                    end: 6,
                    presentation: TextPresentation {
                        emphasis: true,
                        ..TextPresentation::default()
                    },
                },
                RichTextSpan {
                    start: 11,
                    end: 24,
                    presentation: washed,
                },
            ],
            links: Vec::new(),
            presentation: ParagraphPresentation::default(),
            selection: Some(TextSelection {
                context: 4,
                offset: 0,
            }),
            formulae: Vec::new(),
        }],
    )
}

fn spans_of(screen: &Screen) -> Vec<RichTextSpan> {
    match &screen.nodes[0] {
        Node::RichText { spans, .. } => spans.clone(),
        other => panic!("expected a paragraph, got {other:?}"),
    }
}

#[test]
fn a_screen_that_takes_sweeps_says_so_and_names_the_colour_of_its_wash() {
    for tint in [None, Some(Accent::Amber), Some(Accent::Purple)] {
        let screen = page(None).with_hold(ActionId(9)).with_sweep(tint);
        assert_eq!(round_trip(SWEEP_VERSION, &screen), screen);
    }
}

#[test]
fn an_older_runtime_is_never_sent_a_sweep_it_could_not_follow() {
    let screen = page(None).with_hold(ActionId(9)).with_sweep(None);
    assert!(encode(&frame(BEFORE, Message::SetScreen(screen))).is_err());
    // And one that only holds is written exactly as it always was.
    let held = page(None).with_hold(ActionId(9));
    let mut newer = encode(&frame(SWEEP_VERSION, Message::SetScreen(held.clone()))).unwrap();
    newer[VERSION_BYTE] = BEFORE;
    assert_eq!(
        encode(&frame(BEFORE, Message::SetScreen(held))).unwrap(),
        newer
    );
}

#[test]
fn the_sweep_bit_is_refused_where_an_older_runtime_reads_it() {
    let screen = page(None).with_hold(ActionId(9)).with_sweep(None);
    let mut bytes = encode(&frame(SWEEP_VERSION, Message::SetScreen(screen))).expect("encodes");
    bytes[VERSION_BYTE] = BEFORE;
    assert!(decode(&bytes).is_err());
}

#[test]
fn a_highlight_carries_its_colour_and_keeps_every_other_style_with_it() {
    let screen = page(Some(Accent::Green));
    let back = round_trip(SWEEP_VERSION, &screen);
    assert_eq!(spans_of(&back), spans_of(&screen));
    assert_eq!(spans_of(&back)[1].presentation.tint, Some(Accent::Green));
}

#[test]
fn an_older_runtime_is_sent_a_coloured_highlight_as_the_grey_one_it_draws() {
    let back = round_trip(BEFORE, &page(Some(Accent::Green)));
    assert_eq!(spans_of(&back), spans_of(&page(None)));
    // Byte for byte what a highlight with no colour has always been.
    assert_eq!(
        encode(&frame(
            BEFORE,
            Message::SetScreen(page(Some(Accent::Green)))
        ))
        .unwrap(),
        encode(&frame(BEFORE, Message::SetScreen(page(None)))).unwrap()
    );
}

#[test]
fn a_colour_on_a_run_with_no_highlight_is_not_written() {
    let mut screen = page(None);
    if let Node::RichText { spans, .. } = &mut screen.nodes[0] {
        spans[0].presentation.tint = Some(Accent::Red);
    }
    let back = round_trip(SWEEP_VERSION, &screen);
    assert_eq!(spans_of(&back)[0].presentation.tint, None);
}

#[test]
fn a_colour_byte_that_names_no_accent_is_refused() {
    let bytes = encode(&frame(
        SWEEP_VERSION,
        Message::SetScreen(page(Some(Accent::Teal))),
    ))
    .expect("encodes");
    let teal = Accent::Teal.wire_value();
    let at = bytes
        .windows(2)
        .position(|pair| pair == [0x80 | 32, teal])
        .expect("the tinted run's style and colour");
    let mut broken = bytes.clone();
    broken[at + 1] = 0;
    assert!(decode(&broken).is_err());
    let mut older = bytes;
    older[VERSION_BYTE] = BEFORE;
    assert!(decode(&older).is_err());
}

#[test]
fn a_sweep_round_trips_within_a_paragraph_and_across_two() {
    let within = TextSweep {
        start: TextSelection {
            context: 4,
            offset: 3,
        },
        end: TextSelection {
            context: 4,
            offset: 17,
        },
    };
    let across = TextSweep {
        start: TextSelection {
            context: 4,
            offset: 30,
        },
        end: TextSelection {
            context: 5,
            offset: 2,
        },
    };
    for sweep in [within, across] {
        let message = Message::TextSweep {
            action: ActionId(9),
            sweep,
        };
        let sent = frame(SWEEP_VERSION, message);
        assert_eq!(decode(&encode(&sent).unwrap()).unwrap(), sent);
    }
}

#[test]
fn a_sweep_that_selects_nothing_or_reaches_an_older_application_is_refused() {
    let empty = TextSweep {
        start: TextSelection {
            context: 4,
            offset: 9,
        },
        end: TextSelection {
            context: 4,
            offset: 9,
        },
    };
    let message = Message::TextSweep {
        action: ActionId(9),
        sweep: empty,
    };
    assert!(encode(&frame(SWEEP_VERSION, message)).is_err());
    let sweep = TextSweep {
        end: TextSelection {
            context: 4,
            offset: 12,
        },
        ..empty
    };
    let message = Message::TextSweep {
        action: ActionId(9),
        sweep,
    };
    assert!(encode(&frame(BEFORE, message.clone())).is_err());
    let mut bytes = encode(&frame(SWEEP_VERSION, message)).unwrap();
    bytes[VERSION_BYTE] = BEFORE;
    assert!(decode(&bytes).is_err());
}

#[test]
fn new_dictionaries_fall_back_to_balanced_whole_words_on_older_readers() {
    let mut book = page(None);
    let Node::RichText { presentation, .. } = &mut book.nodes[0] else {
        panic!()
    };
    presentation.wrapping = kobo_ui::Wrapping::Hyphenated(kobo_ui::Hyphenation::French);
    assert_eq!(round_trip(BOOK_TYPE_VERSION, &book), book);
    let prior = round_trip(BOOK_TYPE_VERSION - 1, &book);
    let Node::RichText { presentation, .. } = &prior.nodes[0] else {
        panic!()
    };
    assert_eq!(presentation.wrapping, kobo_ui::Wrapping::WholeParagraph);
}

#[test]
fn a_publisher_heading_keeps_its_alignment_and_face_on_the_device() {
    let id = NodeId(5);
    let plain = Screen::new(
        1,
        vec![Node::Heading {
            id,
            text: "The sea".into(),
            level: 2,
        }],
    );
    let mut styled = plain.clone();
    styled.runs.insert(
        id,
        vec![RichTextSpan {
            start: 0,
            end: 7,
            presentation: TextPresentation {
                cell_alignment: kobo_ui::ParagraphAlignment::Center,
                book_font: Some(FontHandle(2)),
                ..Default::default()
            },
        }],
    );
    assert_eq!(round_trip(BOOK_TYPE_VERSION, &styled), styled);
    assert_eq!(round_trip(BOOK_TYPE_VERSION - 1, &styled), plain);
}

#[test]
fn publisher_cuts_and_small_capitals_travel_with_the_selected_words() {
    let original = page(Some(Accent::Amber));
    let mut book = original.clone();
    if let Node::RichText {
        spans,
        presentation,
        ..
    } = &mut book.nodes[0]
    {
        presentation.monospaced = true;
        presentation.right_to_left = Some(true);
        spans[0].presentation.code = true;
        spans[1].presentation.book_font = Some(FontHandle(12));
        spans[1].presentation.small_caps = true;
    }
    assert_eq!(round_trip(BOOK_TYPE_VERSION, &book), book);
    assert_eq!(round_trip(SWEEP_VERSION, &book), original);
}

#[test]
fn book_runs_and_listings_survive_the_wire_and_downgrade_to_plain_cells() {
    let screen = Screen::new(
        1,
        vec![
            Node::Table {
                id: NodeId(1),
                weights: vec![300],
                rows: vec![kobo_ui::TableRow {
                    header: false,
                    cells: vec!["[x] tide".into()],
                    spans: vec![vec![
                        RichTextSpan {
                            start: 0,
                            end: 3,
                            presentation: TextPresentation {
                                task: Some(true),
                                cell_alignment: kobo_ui::ParagraphAlignment::End,
                                ..Default::default()
                            },
                        },
                        RichTextSpan {
                            start: 4,
                            end: 8,
                            presentation: TextPresentation {
                                strikethrough: true,
                                ..Default::default()
                            },
                        },
                    ]],
                }],
            },
            Node::Quote {
                id: NodeId(2),
                depth: 0,
                role: kobo_ui::QuoteRole::Listing(kobo_ui::CodeSyntax::Script),
                text: "return 42".into(),
                fold: None,
            },
        ],
    );
    assert_eq!(round_trip(BOOK_TYPE_VERSION, &screen), screen);
    let old = round_trip(BOOK_TYPE_VERSION - 1, &screen);
    assert!(
        matches!(&old.nodes[0],Node::Table { rows, .. } if rows[0].spans.is_empty() && rows[0].cells[0] == "[x] tide")
    );
    assert!(matches!(
        &old.nodes[1],
        Node::Quote {
            role: kobo_ui::QuoteRole::Command,
            ..
        }
    ));
}

#[test]
fn vertical_readings_are_bounded_and_optional_on_older_readers() {
    use kobo_ui::book::{Axis, Format, Ruby};
    let original = page(None);
    let mut styled = original.clone();
    let id = NodeId(1);
    styled.book.insert(
        id,
        Format {
            axis: Axis::Rl,
            under: true,
            lane: true,
            duplex: true,
            ruby: vec![
                Ruby {
                    start: 0,
                    end: 2,
                    reading: "yarn".into(),
                    under: false,
                },
                Ruby {
                    start: 0,
                    end: 2,
                    reading: "いと".into(),
                    under: true,
                },
            ],
            ..Default::default()
        },
    );
    assert_eq!(round_trip(BOOK_TYPE_VERSION, &styled), styled);
    assert_eq!(round_trip(BOOK_TYPE_VERSION - 1, &styled), original);
    styled.book.get_mut(&id).unwrap().ruby[0].end = 999;
    assert!(encode(&frame(BOOK_TYPE_VERSION, Message::SetScreen(styled))).is_err());
}
