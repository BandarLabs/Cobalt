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

fn with_band(beside: Option<BarAction>) -> Screen {
    let first = BarAction::new(ActionId(11), "Any time").with_glyph(Glyph::Filter);
    let mut band = BottomAction::new(NodeId(5), first);
    if let Some(beside) = beside {
        band = band.with_beside(beside);
    }
    Screen::new(7, Vec::new()).with_bottom_action(band)
}

/// Two controls in the bottom band arrive as two, in order.
#[test]
fn a_second_control_in_the_bottom_band_survives_the_wire() {
    let paired = with_band(Some(BarAction::new(ActionId(12), "Sort: Newest")));
    assert_eq!(round_trip(VERSION, &paired), paired);
    // A band of one is written as it always was.
    let alone = with_band(None);
    assert_eq!(round_trip(VERSION, &alone), alone);
}

/// A runtime from before the pair is sent the first control alone rather
/// than a flag it cannot read.
#[test]
fn an_older_runtime_is_sent_the_first_control_alone() {
    let paired = with_band(Some(BarAction::new(ActionId(12), "Sort: Newest")));
    let older = round_trip(BOTTOM_PAIR_VERSION - 1, &paired);
    assert_eq!(older.bottom_action, with_band(None).bottom_action);
}
