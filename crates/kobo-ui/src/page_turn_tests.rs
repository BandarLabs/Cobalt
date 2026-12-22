use super::*;

fn paged() -> Screen {
    Screen::new(
        1,
        vec![Node::Text {
            id: NodeId(2),
            text: "A page of a book.".to_owned(),
            links: Vec::new(),
        }],
    )
    .with_top_bar(TopBar::new(NodeId(3), "Reading"))
    .with_page_turns(ActionId(10), ActionId(20))
}

#[test]
fn the_left_of_the_page_goes_back_and_the_rest_goes_on() {
    // The gesture every Kobo has had since the first one.
    for (name, metrics) in super::tests::PANELS {
        let layout = paged().layout_for(&metrics);
        let middle = metrics.height / 2;
        assert_eq!(
            layout.hit_test(metrics.width / 8, middle),
            Some(ActionId(10)),
            "{name} did not go back"
        );
        assert_eq!(
            layout.hit_test(metrics.width * 7 / 8, middle),
            Some(ActionId(20)),
            "{name} did not go on"
        );
    }
}

#[test]
fn a_control_always_beats_the_zone_underneath_it() {
    // The failure this covers is the worst one available: tapping a button
    // and turning the page instead.
    let screen = Screen::new(
        1,
        vec![Node::Button {
            id: NodeId(2),
            action: ActionId(99),
            label: "Press me".to_owned(),
            state: ControlState::Enabled,
            emphasis: Emphasis::Normal,
        }],
    )
    .with_page_turns(ActionId(10), ActionId(20));
    let layout = screen.layout();
    let button = layout
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::Button(..)))
        .expect("a button");
    let (x, y) = (
        button.rect.x + button.rect.width / 2,
        button.rect.y + button.rect.height / 2,
    );
    assert_eq!(layout.hit_test(x, y), Some(ActionId(99)));
}

#[test]
fn the_bars_are_never_page_turns() {
    // Back and the navigation are the two controls a reader must be able
    // to hit without aiming.
    let screen = paged().with_nav_bar(NavBar::new(
        NodeId(4),
        vec![
            BarAction::new(ActionId(5), "One"),
            BarAction::new(ActionId(6), "Two"),
        ],
        Some(0),
    ));
    let layout = screen.layout_with(&CLARA_BW_METRICS, &Chrome::with_back(true));
    assert_eq!(layout.hit_page_turn(CLARA_BW_METRICS.width / 8, 10), None);
    assert_eq!(
        layout.hit_page_turn(
            CLARA_BW_METRICS.width / 8,
            CLARA_BW_METRICS.height - CLARA_BW_METRICS.nav_bar_height() / 2
        ),
        None
    );
}

#[test]
fn a_screen_that_did_not_ask_for_them_has_none() {
    let layout = Screen::new(1, vec![]).layout();
    assert_eq!(layout.hit_test(10, 500), None);
}

/// The four tap-zone layouts and the three ways of turning, each tap on a
/// reading page with a menu column, on every panel.
#[test]
fn every_tap_zone_layout_sends_each_part_of_the_page_where_it_says() {
    const BACK: Option<ActionId> = Some(ActionId(10));
    const ON: Option<ActionId> = Some(ActionId(20));
    const MENU: Option<ActionId> = Some(ActionId(30));
    let style = |zones, by| TurnStyle {
        zones,
        by,
        keys_swapped: false,
    };
    // Left, middle and right across the middle of the page, then the middle
    // of the page at its top and bottom.
    let cases = [
        (
            TapZones::Standard,
            TurnBy::TapsAndSwipes,
            [BACK, MENU, ON, MENU, MENU],
        ),
        (
            TapZones::LeftHanded,
            TurnBy::TapsAndSwipes,
            [ON, MENU, BACK, MENU, MENU],
        ),
        (
            TapZones::TopAndBottom,
            TurnBy::TapsAndSwipes,
            [MENU, MENU, MENU, BACK, ON],
        ),
        (
            TapZones::ForwardAnywhere,
            TurnBy::Taps,
            [ON, MENU, ON, MENU, MENU],
        ),
        (
            TapZones::Standard,
            TurnBy::Swipes,
            [None, MENU, None, MENU, MENU],
        ),
    ];
    for (name, metrics) in super::tests::PANELS {
        for (zones, by, expected) in cases {
            let mut screen = paged();
            screen.page_turns = screen
                .page_turns
                .map(|turns| turns.with_menu(ActionId(30)).with_style(style(zones, by)));
            let layout = screen.layout_for(&metrics);
            let content = layout.content;
            let (top, middle) = (
                content.y + content.height / 8,
                content.y + content.height / 2,
            );
            let bottom = content.y + content.height * 3 / 4;
            let (left, centre) = (content.x + content.width / 8, content.x + content.width / 2);
            let right = content.x + content.width * 7 / 8;
            let got = [
                layout.hit_page_turn(left, middle),
                layout.hit_page_turn(centre, middle),
                layout.hit_page_turn(right, middle),
                layout.hit_page_turn(centre, top),
                layout.hit_page_turn(centre, bottom),
            ];
            assert_eq!(got, expected, "{name}: {zones:?} by {by:?}");
        }
    }
}

#[test]
fn the_page_turn_settings_survive_a_byte() {
    for zones in TurnStyle::ZONES {
        for by in TurnStyle::BY {
            for keys_swapped in [false, true] {
                let style = TurnStyle {
                    zones,
                    by,
                    keys_swapped,
                };
                assert_eq!(TurnStyle::from_bits(style.bits()), style);
            }
        }
    }
    assert_eq!(TurnStyle::from_bits(0), TurnStyle::default());
}
