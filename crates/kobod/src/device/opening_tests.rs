//! The way back while an application that was just opened has drawn nothing.

use super::{leaves_underneath, visible, TouchEvent, Underneath};
use kobo_ui::{ActionId, Node, NodeId, Rect, Screen, TopBar};

/// The launcher's page while something starts: a way back, and beside it a
/// button that means something only to the launcher.
fn starting() -> Screen {
    let button = |id, name: &str, label: &str| Node::Button {
        id: NodeId(id),
        action: ActionId::from_name(name),
        label: label.to_owned(),
        state: kobo_ui::ControlState::Enabled,
        emphasis: kobo_ui::Emphasis::Normal,
    };
    let mut screen = Screen::new(
        1,
        vec![button(2, "back", "Back"), button(3, "open-books", "Books")],
    );
    screen.top_bar = Some(TopBar::new(NodeId(1), "Starting"));
    screen
}

fn under(screen: Screen) -> Underneath {
    Underneath {
        screen,
        chrome: kobo_ui::Chrome::with_back(false),
        orientation: kobo_ui::Orientation::Portrait,
        landscape_turn: kobo_ui::LandscapeTurn::Clockwise,
    }
}

fn middle(under: &Underneath, node: u32) -> TouchEvent {
    let layout = under
        .screen
        .layout_shown(&super::metrics_for(&under.screen), &under.chrome);
    let Rect {
        x,
        y,
        width,
        height,
    } = layout
        .nodes
        .iter()
        .find(|laid| laid.id == NodeId(node))
        .expect("the button is on the page")
        .rect;
    TouchEvent::Up {
        x: u32::try_from(x + width / 2).unwrap(),
        y: u32::try_from(y + height / 2).unwrap(),
    }
}

#[test]
fn back_on_the_starting_page_leaves_an_application_that_has_drawn_nothing() {
    let page = under(starting());
    assert!(leaves_underneath(Some(&page), middle(&page, 2)));
}

#[test]
fn nothing_else_on_the_starting_page_is_answered_for_the_application_over_it() {
    let page = under(starting());
    assert!(!leaves_underneath(Some(&page), middle(&page, 3)));
    let TouchEvent::Up { x, y } = middle(&page, 2) else {
        unreachable!()
    };
    assert!(!leaves_underneath(Some(&page), TouchEvent::Down { x, y }));
    assert!(!leaves_underneath(None, middle(&page, 2)));
}

#[test]
fn a_screen_being_kept_is_not_what_a_tap_or_a_repaint_sees() {
    let (mut app, _client, root) = super::text_field_tests::hosted("todo");
    app.screen = None;
    app.opening = kobod::opening::Opening::default();
    app.opening.asked();
    assert!(app
        .opening
        .drew(starting(), std::time::Instant::now())
        .is_none());
    assert!(visible(&app).is_none());
    super::stop_hosted(app);
    let _ignored = std::fs::remove_dir_all(root);
}
