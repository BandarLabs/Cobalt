use super::*;

#[test]
fn folio_card_tile_keeps_its_body_label_caption_and_live_value() {
    let screen = Screen::new(
        1,
        vec![Node::TileGrid {
            id: NodeId(1),
            shape: TileShape::Card,
            tiles: vec![Tile::new(ActionId(7), "Store", Glyph::Download)
                .with_caption("Updates")
                .with_value("3")],
        }],
    );
    let layout = screen.layout();
    assert!(layout
        .nodes
        .iter()
        .any(|node| node.kind == LayoutKind::TileValue));
    assert!(layout.nodes.iter().any(|node| {
        node.kind == LayoutKind::TileLabel && node.rect.height >= FontSize::Body.line_height()
    }));
    assert!(screen.validate(&CLARA_BW_METRICS).is_empty());
}

#[test]
fn a_screen_that_hides_its_bar_still_gets_one_back_when_it_is_asked_for() {
    let chrome = Chrome::with_back(true);
    let asking = Screen::new(1, Vec::new()).with_auto_hidden_top_bar(true);

    let hidden = ensure_way_back_revealed(asking.clone(), &chrome, "Birds", TopBarState::Hidden);
    assert!(
        hidden.top_bar.is_none(),
        "hidden means the bar is not drawn"
    );
    let shown = ensure_way_back_revealed(asking, &chrome, "Birds", TopBarState::Shown);
    assert!(
        shown.top_bar.is_some(),
        "asking for it back must produce a bar to leave from"
    );

    // Everything that did not opt in keeps the guarantee unchanged.
    let ordinary = Screen::new(1, Vec::new());
    assert!(
        ensure_way_back_revealed(ordinary, &chrome, "Birds", TopBarState::Hidden)
            .top_bar
            .is_some(),
        "a screen that never asked to hide its bar must never lose it"
    );
}

#[test]
fn the_way_back_the_shell_draws_can_actually_be_reached_by_a_finger() {
    // Composing and hit testing have to be done against the same screen.
    // When they were not, the Back the shell had drawn sat in a place no
    // touch resolved to, and every ordinary application lost its way out
    // while still showing one.
    let metrics = &CLARA_BW_METRICS;
    let chrome = Chrome::with_back(true);
    let drawn = Screen::new(1, Vec::new());

    let shown = ensure_way_back_revealed(drawn.clone(), &chrome, "Books", TopBarState::Shown);
    let layout = shown.layout_with(metrics, &chrome);
    let rect = layout
        .rect_of_action(ActionId::BACK)
        .expect("the drawn way back must have a rectangle");
    assert_eq!(
        layout.hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
        Some(ActionId::BACK),
        "a touch in the middle of the drawn Back must resolve to Back"
    );

    // And the hidden case: nothing to hit, because nothing is drawn.
    let hiding = Screen::new(1, Vec::new()).with_auto_hidden_top_bar(true);
    let hidden = ensure_way_back_revealed(hiding.clone(), &chrome, "Birds", TopBarState::Hidden);
    assert!(hidden
        .layout_with(metrics, &chrome)
        .rect_of_action(ActionId::BACK)
        .is_none());
    // Until it is asked for, and then it is reachable like any other.
    let revealed = ensure_way_back_revealed(hiding, &chrome, "Birds", TopBarState::Shown);
    let layout = revealed.layout_with(metrics, &chrome);
    let rect = layout
        .rect_of_action(ActionId::BACK)
        .expect("asking for the bar back must draw one");
    assert_eq!(
        layout.hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
        Some(ActionId::BACK)
    );
}

/// A page drawn to the top of the panel, with `links` on it.
fn drawn_page(links: Vec<PictureLink>) -> Screen {
    let nodes = vec![Node::Picture {
        id: NodeId(2),
        handle: PictureHandle(1),
        source: (1072, 1448),
        max_height_tenths_mm: 5000,
        framed: false,
        bleed: true,
        links,
    }];
    Screen::new(1, nodes)
        .with_reading(true)
        .with_auto_hidden_top_bar(true)
}

fn part(x: u32, y: u32, width: u32, height: u32) -> PictureLink {
    PictureLink {
        action: ActionId(9),
        x,
        y,
        width,
        height,
    }
}

#[test]
fn a_control_drawn_under_a_hidden_bar_keeps_its_own_taps() {
    let metrics = &CLARA_BW_METRICS;
    let chrome = Chrome::with_back(true);
    let page = drawn_page(vec![part(560, 14, 180, 126), part(0, 150, 1072, 600)]);
    let asked = |at| top_bar_touch_at(&page, metrics, &chrome, TopBarState::Hidden, at);
    assert_eq!(asked((650, 70)), None, "the control was tapped");
    assert_eq!(asked((900, 70)), Some(TopBarState::Shown), "bare page");
    assert_eq!(
        asked((650, 155)),
        Some(TopBarState::Shown),
        "a cover that begins under the bar is not a control of it"
    );
    assert_eq!(asked((650, 400)), None, "below the band");
}

#[test]
fn no_page_can_keep_the_way_out_from_coming_back() {
    let metrics = &CLARA_BW_METRICS;
    let chrome = Chrome::with_back(true);
    let greedy = drawn_page(vec![part(0, 0, 1072, 150)]);
    for x in [0, 60, 200, 420] {
        assert_eq!(
            top_bar_touch_at(&greedy, metrics, &chrome, TopBarState::Hidden, (x, 40)),
            Some(TopBarState::Shown),
            "{x}"
        );
    }
}

#[test]
fn a_page_that_reaches_its_edge_has_its_bar_drawn_down_and_not_tapped() {
    let metrics = &CLARA_BW_METRICS;
    let page = Screen::new(1, Vec::new())
        .with_auto_hidden_top_bar(true)
        .with_taps_to_the_edge(true);
    let chrome = Chrome::with_back(true);
    let far = metrics.tenth_mm(100);
    let (hidden, shown) = (TopBarState::Hidden, TopBarState::Shown);
    assert_eq!(top_bar_touch(&page, metrics, &chrome, hidden, 10), None);
    let drawn =
        |screen, state, from, to| top_bar_drawn_down(screen, metrics, &chrome, state, from, to);
    assert!(drawn(&page, hidden, 10, 10 + far));
    assert!(!drawn(&page, hidden, 10, 9 + far), "no further than a tap");
    assert!(!drawn(&page, hidden, 700, 1_200), "not from the edge");
    assert!(!drawn(&page, hidden, 10 + far, 10), "upwards");
    assert!(!drawn(&page, shown, 10, 10 + far), "it is there already");
    // Once it is there it is put away as any other.
    let below = metrics.top_bar_height() + 1;
    assert_eq!(
        top_bar_touch(&page, metrics, &chrome, shown, below),
        Some(hidden)
    );
    let other = page.clone().with_taps_to_the_edge(false);
    assert!(!drawn(&other, hidden, 10, 10 + far));
}

#[test]
fn a_page_that_reaches_its_edges_answers_in_its_margins_but_not_under_a_called_bar() {
    let metrics = &CLARA_BW_METRICS;
    let (width, height) = (1_072, 1_448);
    let mut page = Screen::new(1, Vec::new())
        .with_auto_hidden_top_bar(true)
        .with_reading(true);
    page.nodes.push(Node::Picture {
        id: NodeId(1),
        handle: PictureHandle(1),
        source: (width, height),
        max_height_tenths_mm: 10_000,
        framed: false,
        bleed: true,
        links: vec![PictureLink {
            action: ActionId(9),
            x: 0,
            y: 0,
            width,
            height,
        }],
    });
    let chrome = Chrome::with_back(true);
    let corners = [(1, 1), (1_070, 1), (1, 1_446), (1_070, 1_446)];
    let hits = |screen: &Screen| {
        let layout = screen.layout_with(metrics, &chrome);
        corners.map(|(x, y)| layout.hit_test(x, y))
    };
    assert_eq!(hits(&page), [None; 4]);
    let page = page.with_taps_to_the_edge(true);
    assert_eq!(hits(&page), [Some(ActionId(9)); 4]);
    let errors = |screen: &Screen| screen.diagnostics(metrics, &chrome).has_errors();
    assert!(!errors(&page));
    let called = page.with_top_bar(TopBar::new(NodeId(2), "Clock"));
    // Under the bar nothing is the page's. Its lower corners still are.
    let found = hits(&called);
    assert!(!found[..2].contains(&Some(ActionId(9))));
    assert_eq!(found[2..], [Some(ActionId(9)); 2]);
    assert!(!errors(&called));
}

#[test]
fn only_a_hidden_bar_extends_its_reach_below_the_visible_controls() {
    let metrics = &CLARA_BW_METRICS;
    let asking = Screen::new(1, Vec::new()).with_auto_hidden_top_bar(true);
    let bar = metrics.top_bar_height();
    let bare = Chrome::with_back(true);

    assert_eq!(
        top_bar_touch(&asking, metrics, &bare, TopBarState::Hidden, bar / 2),
        Some(TopBarState::Shown),
        "touching where the bar would be asks for it back"
    );
    let limit = metrics.tenth_mm(149);
    for y in [92, 95, 99, 125, limit - 1] {
        assert_eq!(
            top_bar_touch(&asking, metrics, &bare, TopBarState::Hidden, y),
            Some(TopBarState::Shown),
            "missed a tap at y={y}"
        );
    }
    for y in [-1, limit, 808, 981] {
        assert_eq!(
            top_bar_touch(&asking, metrics, &bare, TopBarState::Hidden, y),
            None
        );
    }
    assert_eq!(
        top_bar_touch(&asking, metrics, &bare, TopBarState::Shown, bar + 1),
        Some(TopBarState::Hidden),
        "carrying on elsewhere puts it away"
    );
    assert_eq!(
        top_bar_touch(&asking, metrics, &bare, TopBarState::Shown, bar / 2),
        None,
        "a touch on a bar that is showing belongs to the bar, so Back works"
    );

    let ordinary = Screen::new(1, Vec::new());
    assert_eq!(
        top_bar_touch(&ordinary, metrics, &bare, TopBarState::Hidden, bar / 2),
        None,
        "a screen that never asked must not have its top edge taken"
    );

    // With a status band the bar is not at the top of the panel, so the
    // band is not claimed and the bar is never hidden in the first place.
    let with_status = Chrome::with_back(true).with_status(Status::default());
    assert_eq!(
        top_bar_touch(&asking, metrics, &with_status, TopBarState::Hidden, bar / 2),
        None,
        "the top edge belongs to the status band when there is one"
    );
    assert!(
        ensure_way_back_revealed(
            Screen::new(1, Vec::new()).with_auto_hidden_top_bar(true),
            &with_status,
            "Birds",
            TopBarState::Hidden
        )
        .top_bar
        .is_some(),
        "a bar under a status band stays drawn rather than hiding out of reach"
    );
}

#[test]
fn folio_section_link_is_a_caption_sized_control() {
    let action = ActionId(8);
    let screen = Screen::new(
        1,
        vec![Node::Section {
            id: NodeId(1),
            title: "Featured".into(),
            value: None,
            link: Some(BarAction::new(action, "View all ↗")),
        }],
    );
    let layout = screen.layout();
    let link = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::SectionLink(action))
        .expect("section link is laid out");
    assert!(link.rect.height >= CLARA_BW_METRICS.touch_target_minimum());
}

#[test]
fn short_section_links_stay_in_bounds_and_reserve_their_touch_height() {
    let action = ActionId(8);
    let following = NodeId(2);
    let screen = Screen::new(
        1,
        vec![
            Node::Section {
                id: NodeId(1),
                title: "Featured".into(),
                value: None,
                link: Some(BarAction::new(action, "All")),
            },
            Node::Secondary {
                id: following,
                text: "Following content".into(),
            },
        ],
    );
    let layout = screen.layout();
    let link = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::SectionLink(action))
        .expect("section link");
    let next = layout
        .nodes
        .iter()
        .find(|node| node.id == following)
        .expect("following node");
    assert!(link.rect.x >= layout.content.x);
    assert!(
        link.rect.x.saturating_add(link.rect.width)
            <= layout.content.x.saturating_add(layout.content.width)
    );
    assert!(link.rect.y.saturating_add(link.rect.height) <= next.rect.y);
}

#[test]
fn row_holds_accelerate_the_visible_overflow_without_replacing_taps() {
    let open = ActionId(7);
    let menu = ActionId(8);
    let screen = Screen::new(
        1,
        vec![Node::Rows {
            id: NodeId(1),
            rows: vec![Row::new(open, "Article", "Summary", Glyph::Note).with_menu(menu)],
        }],
    );
    let layout = screen.layout();
    let row = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::Row(open))
        .expect("row");
    let x = row.rect.x + row.rect.width / 2;
    let y = row.rect.y + row.rect.height / 2;
    assert_eq!(layout.hit_test(x, y), Some(open));
    assert_eq!(layout.hit_hold(x, y), Some(menu));
    let overflow = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::RowMenu(menu))
        .expect("visible overflow");
    assert_eq!(
        layout.hit_test(
            overflow.rect.x + overflow.rect.width / 2,
            overflow.rect.y + overflow.rect.height / 2,
        ),
        Some(menu)
    );
}

#[test]
fn tile_holds_share_a_visible_details_action_and_leave_taps_immediate() {
    let open = ActionId(7);
    let details = ActionId(8);
    let screen = Screen::new(
        1,
        vec![
            Node::Section {
                id: NodeId(1),
                title: "Featured".into(),
                value: None,
                link: Some(BarAction::new(details, "Details")),
            },
            Node::TileGrid {
                id: NodeId(2),
                shape: TileShape::Card,
                tiles: vec![Tile::new(open, "Article", Glyph::Note).with_menu(details)],
            },
        ],
    );
    let layout = screen.layout();
    let tile = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::Tile(open, ControlState::Enabled))
        .expect("tile");
    let x = tile.rect.x + tile.rect.width / 2;
    let y = tile.rect.y + tile.rect.height / 2;
    assert_eq!(layout.hit_test(x, y), Some(open));
    assert_eq!(layout.hit_hold(x, y), Some(details));
    assert!(layout
        .nodes
        .iter()
        .any(|node| node.kind == LayoutKind::SectionLink(details)));
}

#[test]
fn folio_page_rail_is_passive_and_absent_for_one_page() {
    let rail = |of| {
        Screen::new(
            1,
            vec![Node::PageRail {
                id: NodeId(1),
                page: 1,
                of,
            }],
        )
        .layout()
    };
    assert!(rail(3)
        .nodes
        .iter()
        .any(|node| matches!(node.kind, LayoutKind::PageRail { page: 1, of: 3 })));
    assert!(!rail(1)
        .nodes
        .iter()
        .any(|node| matches!(node.kind, LayoutKind::PageRail { .. })));
}

#[test]
fn page_rail_reserves_a_gutter_for_the_collection_it_precedes() {
    let screen = Screen::new(
        1,
        vec![
            Node::PageRail {
                id: NodeId(1),
                page: 0,
                of: 2,
            },
            Node::TileGrid {
                id: NodeId(2),
                shape: TileShape::Card,
                tiles: vec![Tile::new(ActionId(2), "Focused", Glyph::App)],
            },
        ],
    );
    let layout = screen.layout();
    let rail = layout
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::PageRail { .. }))
        .expect("rail");
    assert!(layout
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, LayoutKind::Tile(..)))
        .all(|tile| tile.rect.x + tile.rect.width <= rail.rect.x));
}

#[test]
fn ordinary_buttons_are_centered_content_width_on_supported_panels_and_scales() {
    let panels = [
        CLARA_BW_METRICS,
        DisplayMetrics {
            width: 758,
            height: 1024,
            pixels_per_inch: 212,
            text_scale: TextScale::Default,
        },
    ];
    for mut metrics in panels {
        for scale in TextScale::STEPS {
            metrics.text_scale = scale;
            let screen = Screen::new(
                1,
                vec![Node::Button {
                    id: NodeId(1),
                    action: ActionId(1),
                    label: "Try again".into(),
                    state: ControlState::Enabled,
                    emphasis: Emphasis::Normal,
                }],
            );
            let layout = screen.layout_for(&metrics);
            let button = layout
                .nodes
                .iter()
                .find(|node| matches!(node.kind, LayoutKind::Button(..)))
                .expect("button");
            assert!(button.rect.width >= metrics.touch_target_minimum());
            assert!(button.rect.height >= metrics.touch_target_minimum());
            assert!(button.rect.width < layout.content.width);
            assert_eq!(
                button.rect.x,
                layout.content.x + (layout.content.width - button.rect.width) / 2
            );
        }
    }
}

#[test]
fn primary_and_narrow_button_fallbacks_remain_full_width() {
    let primary = Node::Button {
        id: NodeId(1),
        action: ActionId(1),
        label: "Install update".into(),
        state: ControlState::Enabled,
        emphasis: Emphasis::Primary,
    };
    let narrow = Node::Button {
            id: NodeId(2),
            action: ActionId(2),
            label: "A deliberately long action label that must use the complete available width on this narrow panel".into(),
            state: ControlState::Enabled,
            emphasis: Emphasis::Normal,
        };
    let screen = Screen::new(1, vec![primary, narrow]);
    let layout = screen.layout();
    for node in layout
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, LayoutKind::Button(..)))
    {
        assert_eq!(
            node.rect.width,
            CLARA_BW_METRICS.width - 2 * CLARA_BW_METRICS.screen_margin()
        );
    }
}

#[test]
fn legacy_screens_keep_pre_folio_button_and_tile_geometry() {
    let nodes = vec![
        Node::Button {
            id: NodeId(1),
            action: ActionId(1),
            label: "Back".into(),
            state: ControlState::Enabled,
            emphasis: Emphasis::Normal,
        },
        Node::TileGrid {
            id: NodeId(2),
            shape: TileShape::Square,
            tiles: vec![Tile::new(ActionId(2), "Existing", Glyph::App)],
        },
    ];
    let modern = Screen::new(1, nodes.clone()).layout();
    let legacy = Screen::new(1, nodes).with_legacy_typography(true).layout();
    let modern_button = modern
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::Button(..)))
        .expect("modern button");
    let legacy_button = legacy
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::Button(..)))
        .expect("legacy button");
    // Both take the column now; the legacy column is the wider of the two.
    assert!(legacy_button.rect.width >= modern_button.rect.width);
    let modern_glyph = modern
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::TileGlyph(_)))
        .expect("modern glyph");
    let legacy_glyph = legacy
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::TileGlyph(_)))
        .expect("legacy glyph");
    assert!(legacy_glyph.rect.width > modern_glyph.rect.width);

    let long_label =
        "A deliberately long legacy action whose wrapping must keep the old pixel inset";
    let legacy_long = Screen::new(
        2,
        vec![Node::Button {
            id: NodeId(3),
            action: ActionId(3),
            label: long_label.into(),
            state: ControlState::Enabled,
            emphasis: Emphasis::Normal,
        }],
    )
    .with_legacy_typography(true)
    .layout();
    let legacy_long_button = legacy_long
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::Button(..)))
        .expect("long legacy button");
    assert_eq!(
        legacy_long_button.text_lines,
        wrap_text(
            long_label,
            legacy_long_button.rect.width - 32,
            FontSize::Body
        )
    );

    let legacy_splash = Screen::new(
        3,
        vec![Node::Splash {
            id: NodeId(4),
            glyph: Some(Glyph::App),
            title: "Existing app".into(),
            summary: String::new(),
        }],
    )
    .with_legacy_typography(true)
    .layout();
    let legacy_splash_glyph = legacy_splash
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::SplashGlyph(_)))
        .expect("legacy splash glyph");
    assert_eq!(
        legacy_splash_glyph.rect.width,
        CLARA_BW_METRICS.tenth_mm(140)
    );
}

#[test]
fn legacy_section_values_keep_the_full_pre_folio_measure() {
    let value = "A deliberately long section value that needs more than half the available measure";
    let layout = Screen::new(
        1,
        vec![Node::Section {
            id: NodeId(1),
            title: "Status".into(),
            value: Some(value.into()),
            link: None,
        }],
    )
    .with_legacy_typography(true)
    .layout();
    let section = layout
        .nodes
        .iter()
        .find(|node| node.kind == LayoutKind::Section)
        .expect("legacy section");
    let expected = with_legacy_typography(true, || {
        one_line(value, section.rect.width, FontSize::Caption)
    });
    let half_width = with_legacy_typography(true, || {
        one_line(value, section.rect.width / 2, FontSize::Caption)
    });
    assert_ne!(
        expected, half_width,
        "fixture must distinguish the measures"
    );
    assert_eq!(section.text_lines.get(1), Some(&expected));
}

#[test]
fn legacy_two_line_tile_labels_render_with_caption_metrics() {
    let width = usize::try_from(CLARA_BW_METRICS.width).expect("positive width");
    let height = usize::try_from(CLARA_BW_METRICS.height).expect("positive height");
    let clip = Rect {
        x: 0,
        y: 0,
        width: CLARA_BW_METRICS.width,
        height: CLARA_BW_METRICS.height,
    };
    for shape in [TileShape::Square, TileShape::Portrait] {
        let screen = Screen::new(
            1,
            vec![Node::TileGrid {
                id: NodeId(1),
                shape,
                tiles: vec![Tile::new(
                    ActionId(1),
                    "A deliberately long existing destination label",
                    Glyph::App,
                )],
            }],
        )
        .with_legacy_typography(true);
        let layout = screen.layout();
        let label = layout
            .nodes
            .iter()
            .find(|node| node.kind == LayoutKind::TileLabel)
            .expect("legacy tile label");
        assert_eq!(label.text_lines.len(), 2);

        let mut rendered = Surface::new(width, height);
        render_with(
            &screen,
            &CLARA_BW_METRICS,
            &Chrome::default(),
            &mut rendered,
            None,
        );
        let mut expected = Surface::new(width, height);
        with_legacy_typography(true, || {
            draw_centered(
                &mut expected,
                &label.text_lines,
                label.rect,
                FontSize::Caption,
                tone::INK,
                clip,
            );
        });

        for y in label.rect.y..label.rect.y + label.rect.height {
            for x in label.rect.x..label.rect.x + label.rect.width {
                let index = usize::try_from(y * CLARA_BW_METRICS.width + x).expect("inside");
                assert_eq!(
                    rendered.pixels[index], expected.pixels[index],
                    "{shape:?} legacy tile label differs at ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn legacy_nav_glyph_is_half_a_touch_target() {
    let rect = Rect {
        x: 20,
        y: 10,
        width: 120,
        height: 100,
    };
    let clip = Rect {
        x: 0,
        y: 0,
        width: 160,
        height: 120,
    };
    let mut rendered = Surface::new(160, 120);
    let mut expected = Surface::new(160, 120);
    with_legacy_typography(true, || {
        draw_nav_label(
            &mut rendered,
            &[],
            rect,
            &CLARA_BW_METRICS,
            NavLabel::Destination,
            Some(Glyph::App),
            Palette::grey(),
            clip,
        );
        let line = FontSize::Caption.line_height();
        let gap = CLARA_BW_METRICS.space(Space::Tight);
        let side = min(
            CLARA_BW_METRICS.touch_target_minimum() / 2,
            max(0, rect.height - line - gap * 2),
        );
        let block = side + gap + line;
        let top = rect.y + max(0, rect.height - block) / 2;
        draw_vector(
            &mut expected,
            &vector::shapes(Glyph::App),
            Rect {
                x: rect.x + (rect.width - side) / 2,
                y: top,
                width: side,
                height: side,
            },
            clip,
            tone::INK,
        );
    });
    assert_eq!(rendered, expected);
}

#[test]
fn a_hidden_bar_stays_drawn_over_the_page_while_a_panel_hangs_from_it() {
    // A reading page opens its type panel from a control in the bar. With
    // the bar put away the panel pointed at nothing, and with the bar laid
    // out above the page the page moved down and lost its last lines.
    let metrics = &CLARA_BW_METRICS;
    let chrome = Chrome::with_back(true);
    let words = Node::Text {
        id: NodeId(2),
        text: "A page of a book.".into(),
        links: Vec::new(),
    };
    let open = Screen::new(1, vec![words.clone()])
        .with_top_bar(TopBar::new(NodeId(3), "Alice").action(ActionId(9), "Aa"))
        .with_overlay(Overlay {
            id: NodeId(4),
            kind: OverlayKind::Popover {
                anchor: ActionId(9),
            },
            title: String::new(),
            nodes: Vec::new(),
        })
        .with_auto_hidden_top_bar(true);
    assert!(bar_holds_open_panel(&open));
    let drawn = ensure_way_back_revealed(open.clone(), &chrome, "Books", TopBarState::Hidden);
    assert!(drawn.top_bar.is_some(), "the panel's control was put away");
    let layout = drawn.layout_with(metrics, &chrome);
    let bare = Screen::new(1, vec![words]).layout_with(metrics, &chrome);
    let top = |layout: &Layout| {
        layout
            .nodes
            .iter()
            .find(|node| {
                node.text_lines
                    .first()
                    .is_some_and(|line| line.starts_with("A page"))
            })
            .map(|node| node.rect.y)
    };
    assert_eq!(top(&layout), top(&bare), "the bar pushed the page down");
    assert_eq!(
        top_bar_touch(&open, metrics, &chrome, TopBarState::Hidden, 1),
        None,
        "a touch on the bar while its panel is open is the bar's own"
    );
}

/// Whether a row of a rendered panel carries any ink.
fn inked(surface: &Surface, y: usize) -> bool {
    surface.pixels[y * surface.width..(y + 1) * surface.width]
        .iter()
        .any(|&grey| grey != tone::PAPER && grey != tone::SURFACE)
}

#[test]
fn a_bar_called_up_over_the_page_leaves_no_line_half_showing_under_it() {
    // The bar is drawn over the page so the page never moves, and its foot
    // used to fall through a heading or across a line's descenders, leaving
    // half of it under the rule. Every line under the bar is now whole or
    // gone, wherever the page happens to put one.
    let metrics = &CLARA_BW_METRICS;
    let chrome = Chrome::with_back(true);
    let foot = usize::try_from(metrics.top_bar_height() + metrics.rule_thickness())
        .expect("a bar on the panel");
    let mut cut = 0;
    for level in [None, Some(1), Some(2), Some(3)] {
        let mut nodes = Vec::new();
        if let Some(level) = level {
            nodes.push(Node::Heading {
                id: NodeId(1),
                text: "Winter socks".into(),
                level,
            });
        }
        nodes.extend((0..6).map(|index| Node::Text {
            id: NodeId(index + 2),
            text: "What the video posted does not show is that the flag is buried deep.".into(),
            links: Vec::new(),
        }));
        let page = Screen::new(1, nodes).with_auto_hidden_top_bar(true);
        let render = |state| {
            let shown = ensure_way_back_revealed(page.clone(), &chrome, "Article", state);
            let mut surface = Surface::new(metrics.width as usize, metrics.height as usize);
            render_with(&shown, metrics, &chrome, &mut surface, None);
            surface
        };
        let bare = render(TopBarState::Hidden);
        let barred = render(TopBarState::Shown);
        // The run of inked rows the bar's foot falls in, if it falls in one.
        let mut end = foot;
        while end < bare.height && inked(&bare, end) {
            end += 1;
        }
        if end > foot && inked(&bare, foot - 1) {
            cut += 1;
            for y in foot..end {
                assert!(!inked(&barred, y), "row {y} of a cut line still shows");
            }
        } else {
            // A line that only starts at the foot was not cut, and stays.
            end = foot;
        }
        // A repaint of only the strip under the bar draws what a whole
        // frame draws there, so the cut line does not come back.
        let shown = ensure_way_back_revealed(page.clone(), &chrome, "Article", TopBarState::Shown);
        let mut repainted = barred.clone();
        let strip = Rect {
            x: 0,
            y: i32::try_from(foot).expect("on the panel"),
            width: metrics.width,
            height: metrics.space(Space::Large) * 4,
        };
        render_with(&shown, metrics, &chrome, &mut repainted, Some(strip));
        assert!(
            repainted.pixels == barred.pixels,
            "a repaint of the strip under the bar differs from the whole frame"
        );
        // Everything below the cut line is the page as it was.
        for y in end..bare.height {
            let row = y * bare.width..(y + 1) * bare.width;
            assert_eq!(
                bare.pixels[row.clone()],
                barred.pixels[row],
                "row {y} moved"
            );
        }
    }
    assert!(cut > 0, "no page here put a line under the bar's foot");
}

#[test]
fn a_line_that_starts_at_the_bars_foot_is_left_whole() {
    // The bar clears a line it cut through. A line whose first inked row is
    // the first row under the rule was not cut, and clearing it would hide a
    // whole line of the page for nothing.
    let mut page = Surface::new(40, 20);
    let top = 10;
    for y in 10..16 {
        for x in 5..30 {
            page.pixels[y * 40 + x] = tone::INK;
        }
    }
    let whole = Rect {
        x: 0,
        y: 0,
        width: 40,
        height: 20,
    };
    assert!(
        !bar_cuts_a_line(&page, 10, whole, true),
        "a line starting at the foot was cut"
    );
    // The same line one row higher runs under the rule: that one was cut.
    for x in 5..30 {
        page.pixels[9 * 40 + x] = tone::INK;
    }
    assert!(bar_cuts_a_line(&page, top, whole, false));
    // A repaint that did not draw the row above the foot has only the
    // layout to go by.
    let strip = Rect {
        x: 0,
        y: 10,
        width: 40,
        height: 10,
    };
    assert!(bar_cuts_a_line(&page, top, strip, true));
    assert!(!bar_cuts_a_line(&page, top, strip, false));
}

/// Drawn with nothing but greys under a status row, as home is.
///
/// Mixing the row's ground in as a colour gave the whole surface a colour
/// plane, and the page after it was then drawn a pixel at a time.
#[test]
fn a_grey_page_under_the_status_row_leaves_the_surface_grey() {
    let metrics = &CLARA_BW_METRICS;
    let (across, band) = (metrics.width, metrics.status_band_height());
    let down = metrics.height - band;
    let size = usize::try_from(across * down).expect("a panel");
    let mut shown = Screen {
        reading: false,
        auto_hide_top_bar: false,
        ..drawn_page(Vec::new())
    };
    if let Some(Node::Picture { source, .. }) = shown.nodes.first_mut() {
        *source = (across.unsigned_abs(), down.unsigned_abs());
    }
    let chrome = Chrome::with_back(false).with_status(Status::default());
    for ground in [255_u8, 0, 120] {
        let mut pictures = PictureCache::default();
        let (wide, high) = (across.unsigned_abs(), down.unsigned_abs());
        assert!(pictures.put(PictureHandle(1), wide, high, vec![ground; size]));
        let mut surface = Surface::new(
            usize::try_from(across).expect("a width"),
            usize::try_from(metrics.height).expect("a height"),
        );
        surface.clear(tone::PAPER);
        render_all(&shown, metrics, &chrome, &pictures, &mut surface, None);
        assert!(surface.chroma.is_none(), "{ground}");
        assert_eq!(surface.grey_at(2, 2), Some(ground), "the row's ground");
        assert_eq!(surface.grey_at(2, band + 2), Some(ground), "the page's");
    }
}

/// Rows are copied when a picture is as large as its place. What that gives is
/// what working out every pixel gives.
#[test]
fn a_colour_page_copied_by_the_row_is_the_page_drawn_by_the_pixel() {
    let (width, height) = (9_i32, 7_i32);
    let rgb: Vec<u8> = (0..9 * 7 * 3).map(|n| (n * 37 % 251) as u8).collect();
    let grey: Vec<u8> = (0..9 * 7).map(|n| (n * 11 % 251) as u8).collect();
    let place = Rect {
        x: 2,
        y: 1,
        width,
        height,
    };
    let clip = Rect {
        x: 4,
        y: 0,
        width: 5,
        height: 6,
    };
    for colour in [true, false] {
        let mut cache = PictureCache::new(4096);
        let handle = PictureHandle(1);
        assert!(cache.put(handle, 9, 7, grey.clone()));
        if colour {
            assert!(cache
                .put_report_with(handle, 9, 7, PictureFormat::Rgb, rgb.clone())
                .is_some());
        }
        let mut copied = Surface::new(12, 10);
        copied.blend_colour(0, 0, [200, 10, 10], 255);
        let mut by_pixel = copied.clone();
        let held = cache.get(handle).expect("held");
        draw_picture(&mut copied, place, held, clip);
        for y in 1..6 {
            for x in 4..9 {
                let at = usize::try_from((y - 1) * 9 + (x - 2)).expect("inside");
                let ink = if colour {
                    [rgb[at * 3], rgb[at * 3 + 1], rgb[at * 3 + 2]]
                } else {
                    [grey[at]; 3]
                };
                by_pixel.blend_colour(x, y, ink, 255);
            }
        }
        assert!(copied.chroma == by_pixel.chroma, "colour {colour}");
        assert!(copied.pixels == by_pixel.pixels, "grey {colour}");
    }
}
