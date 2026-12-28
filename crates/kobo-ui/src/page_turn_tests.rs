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
fn the_blank_paper_at_the_foot_of_the_page_turns_it_too() {
    // The thumb of the hand holding the reader rests there. It used to be
    // no part of the page, so a tap on it did nothing at all.
    for (name, metrics) in super::tests::PANELS {
        let layout = paged().layout_for(&metrics);
        let foot = metrics.height - 1;
        assert!(foot > layout.content.y + layout.content.height, "{name}");
        assert_eq!(
            layout.hit_test(metrics.width - 1, foot),
            Some(ActionId(20)),
            "{name} did not go on"
        );
        assert_eq!(
            layout.hit_test(0, foot),
            Some(ActionId(10)),
            "{name} did not go back"
        );
    }
}

#[test]
fn the_foot_of_a_page_with_a_menu_has_the_same_three_columns_as_the_page() {
    let mut screen = paged();
    screen.page_turns = Some(PageTurns::new(ActionId(10), ActionId(20)).with_menu(ActionId(30)));
    let layout = screen.layout_for(&CLARA_BW_METRICS);
    let (width, foot) = (CLARA_BW_METRICS.width, CLARA_BW_METRICS.height - 1);
    for (x, action) in [(width / 8, 10), (width / 2, 30), (width * 7 / 8, 20)] {
        assert_eq!(layout.hit_test(x, foot), Some(ActionId(action)));
    }
}

#[test]
fn a_button_pinned_to_the_foot_keeps_the_foot_to_itself() {
    let screen = paged().with_bottom_action(BottomAction::new(
        NodeId(4),
        BarAction::new(ActionId(99), "Continue"),
    ));
    let layout = screen.layout_for(&CLARA_BW_METRICS);
    for x in [1, CLARA_BW_METRICS.width / 2, CLARA_BW_METRICS.width - 2] {
        let hit = layout.hit_test(x, CLARA_BW_METRICS.height - 2);
        assert!(hit.is_none() || hit == Some(ActionId(99)), "{hit:?}");
    }
}

#[test]
fn a_screen_that_did_not_ask_for_them_has_none() {
    let layout = Screen::new(1, vec![]).layout();
    assert_eq!(layout.hit_test(10, 500), None);
}
