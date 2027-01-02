//! What the components look like, and that looking so costs a page nothing.

use super::tests::PANELS;
use super::*;

const METRICS: DisplayMetrics = CLARA_BW_METRICS;

fn rows(count: u32) -> Node {
    Node::Rows {
        id: NodeId(2),
        rows: (0..count)
            .map(|index| {
                Row::new(
                    ActionId(index + 1),
                    format!("Entry {index}"),
                    String::new(),
                    Glyph::App,
                )
            })
            .collect(),
    }
}

fn section(title: &str, value: Option<&str>) -> Node {
    Node::Section {
        id: NodeId(1),
        title: title.to_owned(),
        value: value.map(str::to_owned),
        link: None,
    }
}

fn toggle(id: u32) -> Node {
    Node::Toggle {
        id: NodeId(id),
        action: ActionId(id),
        label: "Night light".to_owned(),
        summary: String::new(),
        on: false,
        state: ControlState::Enabled,
    }
}

fn tabs(labels: &[&str]) -> Node {
    Node::Tabs {
        id: NodeId(5),
        tabs: labels
            .iter()
            .zip(50..)
            .map(|(label, id)| Chip::new(ActionId(id), *label))
            .collect(),
        selected: 0,
    }
}

fn banner(action: Option<BarAction>) -> Node {
    Node::Banner {
        id: NodeId(6),
        level: BannerLevel::Info,
        text: "The catalogue did not answer. What you had is still here.".to_owned(),
        action,
    }
}

fn page(nodes: Vec<Node>) -> Screen {
    Screen::new(1, nodes)
}

fn of(layout: &Layout, wanted: impl Fn(LayoutKind) -> bool) -> Vec<LayoutNode> {
    layout
        .nodes
        .iter()
        .filter(|node| wanted(node.kind))
        .cloned()
        .collect()
}

/// Where the line after everything else starts, which is what an application
/// counted on when it decided how much to put on a page.
fn end_of(screen: Screen, metrics: &DisplayMetrics) -> i32 {
    let mut screen = screen;
    screen.nodes.push(Node::Divider { id: NodeId(99) });
    of(&screen.layout_for(metrics), |kind| {
        kind == LayoutKind::Divider
    })
    .iter()
    .filter(|node| node.id == NodeId(99))
    .map(|node| node.rect.y)
    .next()
    .expect("the line at the end")
}

#[test]
fn a_component_is_as_tall_as_it_was_for_the_application_that_measured_it() {
    for (panel, metrics) in PANELS {
        for (name, nodes) in [
            (
                "a section over rows",
                vec![section("To do", Some("2")), rows(3)],
            ),
            ("a section alone", vec![section("About", None)]),
            ("switches", vec![toggle(10), toggle(11)]),
            ("tabs", vec![tabs(&["Type", "Quotes", "Marks"])]),
            ("a notice", vec![banner(None)]),
        ] {
            assert_eq!(
                end_of(page(nodes.clone()), &metrics),
                end_of(page(nodes).with_typography(Typography::Quiet), &metrics),
                "{panel}: {name} changed height"
            );
        }
    }
}

#[test]
fn a_heading_over_a_list_stands_on_one_line_as_wide_as_the_list() {
    let layout = page(vec![section("To do", Some("2")), rows(3)]).layout_for(&METRICS);
    let rules = of(&layout, |kind| kind == LayoutKind::RowRule);
    let rows = of(&layout, |kind| matches!(kind, LayoutKind::Row(_)));
    let heading = &of(&layout, |kind| kind == LayoutKind::Section)[0];
    assert_eq!(rules.len(), 3, "one under the heading and two between rows");
    for rule in &rules {
        assert_eq!(
            (rule.rect.x, rule.rect.width),
            (rows[0].rect.x, rows[0].rect.width)
        );
    }
    assert!(rules[0].rect.y >= heading.rect.y + heading.rect.height);
    assert!(rules[0].rect.y + rules[0].rect.height <= rows[0].rect.y);
}

#[test]
fn a_heading_over_a_single_control_is_not_underlined() {
    let layout = page(vec![section("About", None), tabs(&["Type", "Quotes"])]).layout_for(&METRICS);
    assert!(of(&layout, |kind| kind == LayoutKind::RowRule).is_empty());
}

#[test]
fn a_heading_too_long_for_its_line_goes_down_a_size_before_it_loses_a_word() {
    let title = "Controls that have a picture everybody knows";
    let room = with_strong_type(|| measure_text(title, FontSize::Body).0) - 1;
    assert_eq!(
        look::section_title(title, room),
        (title.to_owned(), FontSize::Caption)
    );
}

#[test]
fn tabs_stand_together_at_the_left_and_each_is_still_a_finger_wide() {
    let layout = page(vec![tabs(&["Type", "Quotes", "Marks"])]).layout_for(&METRICS);
    let strip = of(&layout, |kind| matches!(kind, LayoutKind::Tab(..)));
    let rule = &of(&layout, |kind| kind == LayoutKind::TabRule)[0];
    for pair in strip.windows(2) {
        assert_eq!(pair[0].rect.x + pair[0].rect.width, pair[1].rect.x);
    }
    for tab in &strip {
        assert!(tab.rect.width >= METRICS.touch_target_minimum());
        assert!(tab.rect.x >= 0);
    }
    let first = measure_text("Type", FontSize::Caption).0;
    let words = strip[0].rect.x + (strip[0].rect.width - first) / 2;
    assert!(
        (words - rule.rect.x).abs() <= 1,
        "the first name left the margin"
    );
    let last = &strip[2].rect;
    assert!(last.x + last.width < rule.rect.x + rule.rect.width);
}

#[test]
fn tabs_that_need_the_whole_width_share_it_equally() {
    let long = [
        "Recently added to the catalogue",
        "Everything by this author",
        "Downloaded to this reader",
    ];
    let layout = page(vec![tabs(&long)]).layout_for(&METRICS);
    let strip = of(&layout, |kind| matches!(kind, LayoutKind::Tab(..)));
    let rule = &of(&layout, |kind| kind == LayoutKind::TabRule)[0];
    assert_eq!(strip[0].rect.x, rule.rect.x);
    let last = &strip[2].rect;
    assert_eq!(last.x + last.width, rule.rect.x + rule.rect.width);
}

#[test]
fn a_notice_begins_where_the_page_does_and_its_button_ends_where_the_page_does() {
    let layout = page(vec![banner(Some(BarAction::new(
        ActionId(7),
        "Check again",
    )))])
    .layout_for(&METRICS);
    let band = &of(&layout, |kind| matches!(kind, LayoutKind::Banner(_)))[0].rect;
    let words = &of(&layout, |kind| matches!(kind, LayoutKind::BannerWords(..)))[0];
    let button = &of(&layout, |kind| matches!(kind, LayoutKind::BannerAction(_)))[0].rect;
    assert_eq!(words.rect.x, band.x);
    assert_eq!(button.x + button.width, band.x + band.width);
    for line in &words.text_lines {
        let end = words.rect.x + notice_column(&METRICS) + measure_text(line, FontSize::Body).0;
        assert!(end < button.x, "{line:?} runs under the button");
    }
}

#[test]
fn the_space_bar_is_the_widest_key_and_the_row_still_fills_the_keyboard() {
    for (panel, metrics) in PANELS {
        let width = metrics.width - 2 * metrics.screen_margin();
        let [layer, space, done] = look::foot_keys(width, metrics.space(Space::Tight));
        assert_eq!(layer.0, 0, "{panel}");
        assert!(layer.0 + layer.1 < space.0 && space.0 + space.1 < done.0);
        assert_eq!(done.0 + done.1, width);
        assert!(space.1 > done.1 && done.1 > layer.1);
        assert!(layer.1 >= metrics.touch_target_minimum());
    }
}

#[test]
fn text_in_a_box_begins_at_the_edge_of_the_box_on_every_panel() {
    for (panel, metrics) in PANELS {
        let layout = page(vec![Node::Card {
            id: NodeId(1),
            children: vec![Node::Text {
                id: NodeId(2),
                text: "call the dentist".to_owned(),
                links: Vec::new(),
            }],
        }])
        .layout_for(&metrics);
        let card = &of(&layout, |kind| kind == LayoutKind::Card)[0].rect;
        let text = layout.nodes.iter().find(|node| node.id == NodeId(2));
        assert_eq!(
            text.expect("the text").rect.x,
            card.x + metrics.space(Space::Small),
            "{panel}"
        );
    }
}

#[test]
fn a_dialog_gives_up_its_air_before_it_gives_up_a_word() {
    let content = (
        METRICS.screen_margin(),
        METRICS.width - METRICS.screen_margin(),
    );
    let is_cut = |words: usize, roomy: bool| {
        let node = Node::Text {
            id: NodeId(2),
            text: "harbour ".repeat(words),
            links: Vec::new(),
        };
        let overlay = Overlay::modal(NodeId(1), "Read this", vec![node]);
        let mut layout = Layout::default();
        let outer = CUT_SHORT.with(|cut| cut.replace(false));
        layout_overlay_with(
            &overlay,
            &METRICS,
            Face::Text,
            content,
            None,
            false,
            roomy,
            &mut layout,
        );
        CUT_SHORT.with(|cut| cut.replace(outer))
    };
    with_typography(Typography::Fine, || {
        let fits = (1..600).rfind(|&words| !is_cut(words, false));
        let fits = fits.expect("a dialog that holds its words");
        assert!(fits < 599, "no dialog was long enough to be cut");
        for words in fits.saturating_sub(60)..=fits {
            assert!(!is_cut(words, true), "{words} of {fits} words");
        }
    });
}

#[test]
fn a_sheet_of_an_older_application_keeps_its_corner_and_its_thin_edge() {
    let corner = |typography| with_typography(typography, look::sheet_radius);
    assert_eq!(corner(Typography::Quiet), 15);
    assert_eq!(corner(Typography::Fine), 20);
    let edge = |typography| {
        with_typography(typography, || {
            let mut surface = Surface::new(200, 200);
            let rect = Rect {
                x: 20,
                y: 20,
                width: 160,
                height: 160,
            };
            let all = Rect {
                x: 0,
                y: 0,
                width: 200,
                height: 200,
            };
            draw_sheet(&mut surface, rect, &METRICS, all, true);
            (20..100)
                .take_while(|&x| surface.pixels[100 * 200 + x] == tone::INK)
                .count()
        })
    };
    let as_wide = |width: i32| usize::try_from(width).unwrap();
    assert_eq!(edge(Typography::Quiet), as_wide(METRICS.hairline()));
    assert_eq!(edge(Typography::Fine), as_wide(METRICS.button_border()));
}
