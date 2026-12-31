use crate::style::{Clear, Display, Float, Overflow, Position};
use crate::{Average, Flow, Id, Kind, Len, Look, Style};
use std::rc::Rc;

fn block(height: f32) -> Style {
    Style {
        display: Display::Block,
        size: [Len::Auto, Len::Px(height)],
        ..Style::default()
    }
}

fn columns(n: u16, height: Len, fills: bool) -> (Flow, Id) {
    let mut flow = Flow::new(Rc::new(Average));
    flow.set_view([300.0, 500.0]);
    let root = flow.add(
        Kind::Box,
        Look::new(Style {
            columns: Some((Some(n), None)),
            gap: [Len::ZERO; 2],
            fills,
            size: [Len::Px(f32::from(n) * 100.0), height],
            ..block(0.)
        }),
    );
    flow.set_root(Some(root));
    (flow, root)
}

fn add(flow: &mut Flow, parent: Id, style: Style) -> Id {
    let mut kids = flow.kids(parent).to_vec();
    let id = flow.add(Kind::Box, Look::new(style));
    kids.push(id);
    flow.set_kids(parent, kids);
    id
}

#[test]
fn a_grid_items_first_margin_stays_with_its_first_line() {
    let (mut flow, root) = columns(2, Len::Px(100.), true);
    add(&mut flow, root, block(90.));
    let grid = add(
        &mut flow,
        root,
        Style {
            display: Display::Grid,
            ..Style::default()
        },
    );
    let item = add(
        &mut flow,
        grid,
        Style {
            display: Display::Block,
            ..Style::default()
        },
    );
    let heading = add(
        &mut flow,
        item,
        Style {
            margin: [Len::Px(20.), Len::ZERO, Len::ZERO, Len::ZERO],
            ..block(20.)
        },
    );
    let text = flow.add(Kind::Text("Title".into()), Look::new(Style::default()));
    flow.set_kids(heading, vec![text]);
    flow.lay_out();
    assert_eq!(flow.origin(grid), [100., 0.]);
    assert_eq!(flow.origin(heading), [100., 20.]);
}

#[test]
fn positioned_child_can_reach_a_column_before_its_unsplit_holder() {
    let (mut flow, root) = columns(2, Len::Px(100.), true);
    add(&mut flow, root, block(100.));
    let holder = add(
        &mut flow,
        root,
        Style {
            position: Position::Relative,
            ..block(40.)
        },
    );
    let child = add(
        &mut flow,
        holder,
        Style {
            position: Position::Absolute,
            inset: [Len::Px(-20.), Len::Auto, Len::Auto, Len::ZERO],
            ..block(20.)
        },
    );
    flow.lay_out();
    assert_eq!(flow.origin(holder), [100., 0.]);
    assert!(flow.column_pieces(holder).is_empty());
    assert_eq!(flow.origin(child), [0., 80.]);
    assert!(flow.column_pieces(child).is_empty());
}

#[test]
fn a_positioned_stack_above_the_first_column_keeps_the_column_breaks() {
    let (mut flow, root) = columns(2, Len::Px(100.), true);
    let holder = add(
        &mut flow,
        root,
        Style {
            position: Position::Relative,
            overflow: [Overflow::Visible, Overflow::Clip],
            ..block(200.)
        },
    );
    add(&mut flow, holder, block(150.));
    let stack = add(
        &mut flow,
        holder,
        Style {
            position: Position::Absolute,
            inset: [Len::Px(-100.), Len::Auto, Len::Auto, Len::ZERO],
            size: [Len::Px(100.), Len::Px(300.)],
            ..block(300.)
        },
    );
    add(&mut flow, stack, block(100.));
    let middle = add(&mut flow, stack, block(200.));
    add(&mut flow, stack, block(200.));
    add(&mut flow, holder, block(1000.));
    flow.lay_out();
    assert_eq!(flow.origin(stack), [0., -100.]);
    assert_eq!(flow.origin(middle), [0., 0.]);
    assert_eq!(
        flow.column_pieces(middle),
        [[0., 0., 100.], [100., 0., 100.]]
    );
}

#[test]
fn forced_breaks_can_produce_more_columns_than_requested() {
    for fills in [false, true] {
        let (mut f, root) = columns(2, Len::Auto, fills);
        let mut ids = vec![];
        for h in [20., 40., 100.] {
            let text = f.add(Kind::Text("\n ".into()), Look::new(Style::default()));
            let mut kids = f.kids(root).to_vec();
            kids.push(text);
            f.set_kids(root, kids);
            ids.push(add(
                &mut f,
                root,
                Style {
                    column_breaks: [true, false],
                    ..block(h)
                },
            ));
        }
        f.lay_out();
        assert_eq!(f.place(root).size[1], 100.);
        assert_eq!(f.origin(ids[1]), [100., 0.]);
        assert_eq!(f.origin(ids[2]), [200., 0.]);
    }
}

#[test]
fn forced_breaks_inside_blocks_use_the_column_sets_coordinates() {
    for after in [false, true] {
        let (mut f, root) = columns(2, Len::Px(100.), true);
        add(&mut f, root, block(10.));
        let wrapper = add(&mut f, root, block(60.));
        let inner = add(&mut f, wrapper, block(60.));
        let a = add(
            &mut f,
            inner,
            Style {
                column_breaks: [false, after],
                ..block(30.)
            },
        );
        let b = add(
            &mut f,
            inner,
            Style {
                column_breaks: [!after, false],
                ..block(30.)
            },
        );
        f.lay_out();
        assert_eq!(f.origin(a), [0., 10.]);
        assert_eq!(f.origin(b), [100., 0.]);
    }
}

#[test]
fn float_fragments_leave_space_for_clearing_content() {
    for (fills, height) in [(true, 100.), (false, 85.)] {
        let (mut f, root) = columns(3, Len::Px(100.), fills);
        let wrapper = add(&mut f, root, block(0.));
        let float = add(
            &mut f,
            wrapper,
            Style {
                size: [Len::Px(15.), Len::Px(250.)],
                float: Float::Right,
                ..block(0.)
            },
        );
        let cleared = add(
            &mut f,
            root,
            Style {
                clear: Clear {
                    left: false,
                    right: true,
                },
                ..block(0.)
            },
        );
        let bar = add(&mut f, cleared, block(5.));
        f.lay_out();
        let tail = 250. - 2. * height;
        assert_eq!(
            f.column_pieces(float),
            [[0., 0., height], [100., 0., height], [200., 0., tail]]
        );
        assert_eq!(f.origin(bar), [200., tail]);
    }
}

#[test]
fn clearance_of_a_monolithic_overflowing_child_can_exceed_the_ancestor_height() {
    let (mut f, root) = columns(2, Len::Px(60.), true);
    let wrapper = add(&mut f, root, block(100.));
    let contained = |h| Style {
        ignores_contents: [true; 2],
        ..block(h)
    };
    add(&mut f, wrapper, contained(300.));
    let second = add(&mut f, wrapper, contained(100.));
    f.lay_out();
    assert!(f.column_pieces(wrapper).is_empty());
    assert_eq!(f.origin(second), [100., 0.]);
}

#[test]
fn absolute_overflow_extends_its_holders_column_series() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let holder = add(
        &mut f,
        root,
        Style {
            position: Position::Relative,
            ..block(160.)
        },
    );
    let absolute = add(
        &mut f,
        holder,
        Style {
            position: Position::Absolute,
            inset: [Len::ZERO; 4],
            ..block(400.)
        },
    );
    f.lay_out();
    assert_eq!(f.column_pieces(holder).len(), 2);
    assert_eq!(
        f.column_pieces(absolute),
        [
            [0., 0., 100.],
            [100., 0., 100.],
            [200., 0., 100.],
            [300., 0., 100.]
        ]
    );
}

#[test]
fn a_column_break_moves_before_the_border() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    add(&mut f, root, block(95.));
    let second = add(
        &mut f,
        root,
        Style {
            border: [10.; 4],
            ..block(80.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(second), [100., 0.]);
    assert!(f.column_pieces(second).is_empty());
}

#[test]
fn a_break_discards_the_collapsed_margin_before_an_empty_sibling() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let mut first = block(100.);
    first.margin[2] = Len::Px(50.);
    add(&mut f, root, first);
    add(
        &mut f,
        root,
        Style {
            column_breaks: [false, true],
            ..block(0.)
        },
    );
    let last = add(&mut f, root, block(100.));
    f.lay_out();
    assert_eq!(f.origin(last), [100., 0.]);
}

#[test]
fn the_only_content_of_nested_blocks_can_span_all_columns() {
    let (mut f, root) = columns(3, Len::Auto, false);
    let auto = Style {
        display: Display::Block,
        ..Style::default()
    };
    let wrapper = add(&mut f, root, auto.clone());
    let inner = add(&mut f, wrapper, auto);
    let span = add(
        &mut f,
        inner,
        Style {
            column_span_all: true,
            ..block(100.)
        },
    );
    f.lay_out();
    assert_eq!(f.place(span).size, [300., 100.]);
    assert_eq!(f.place(root).size[1], 100.);
}

#[test]
fn avoiding_a_break_preserves_a_minimum_size_taller_than_the_column() {
    for vertical in [false, true] {
        let mode = crate::style::Mode {
            vertical,
            from_right: vertical,
            reversed: false,
        };
        let (mut f, root) = columns(3, Len::Px(30.0), true);
        let mut root_style = f.look(root).style.clone();
        root_style.mode = mode;
        if vertical {
            root_style.size.swap(0, 1);
        }
        f.set_look(root, Look::new(root_style));
        let mut style = Style {
            mode,
            display: Display::Block,
            unbroken: true,
            ..Style::default()
        };
        style.min[mode.block()] = Len::Px(40.0);
        let first = add(&mut f, root, style.clone());
        let second = add(&mut f, root, style);
        f.lay_out();
        let expected = if vertical {
            [[10.0, 0.0, 30.0], [30.0, 100.0, 10.0]]
        } else {
            [[0.0, 0.0, 30.0], [100.0, 0.0, 10.0]]
        };
        assert_eq!(f.column_pieces(first), expected);
        assert_eq!(f.column_pieces(second), expected);
        assert_eq!(f.origin(second)[mode.line()], 200.0);
    }
}

#[test]
fn a_collapsed_trailing_margin_can_leave_an_avoid_block_in_the_first_column() {
    let (mut f, root) = columns(2, Len::Px(100.0), true);
    add(&mut f, root, block(50.0));
    let parent = add(
        &mut f,
        root,
        Style {
            display: Display::Block,
            unbroken: true,
            ..Style::default()
        },
    );
    let mut child = block(50.0);
    child.margin[2] = Len::Px(10.0);
    add(&mut f, parent, child);
    add(&mut f, parent, block(0.0));
    let last = add(&mut f, root, block(100.0));
    f.lay_out();
    assert_eq!(f.origin(parent), [0.0, 50.0]);
    assert_eq!(f.origin(last), [100.0, 0.0]);
}

#[test]
fn a_parallel_flow_continues_even_when_the_in_flow_cursor_stops_early() {
    let (mut f, root) = columns(2, Len::Px(100.0), true);
    let wrapper = add(&mut f, root, block(0.0));
    add(&mut f, wrapper, block(100.0));
    let second = add(&mut f, wrapper, block(100.0));
    let last = add(&mut f, root, block(75.0));
    f.lay_out();
    assert_eq!(f.origin(second), [100.0, 0.0]);
    assert_eq!(f.origin(last), [0.0, 0.0]);
}

#[test]
fn inner_fragments_do_not_force_a_break_in_the_outer_column() {
    let (mut f, root) = columns(2, Len::Px(120.0), true);
    let nested = add(
        &mut f,
        root,
        Style {
            columns: Some((Some(2), None)),
            gap: [Len::ZERO; 2],
            fills: true,
            padding: [Len::Px(10.0); 4],
            ..block(100.0)
        },
    );
    let content = add(&mut f, nested, block(400.0));
    f.lay_out();
    assert_eq!(f.origin(content), [10.0, 10.0]);
    assert_eq!(f.column_pieces(content).len(), 4);
    assert!(f.between_columns(root).is_empty());
}

#[test]
fn a_transform_keeps_the_spanner_inside_the_column_flow() {
    let (mut f, root) = columns(2, Len::Px(100.0), true);
    let wrapper = add(
        &mut f,
        root,
        Style {
            display: Display::Block,
            holds_fixed: true,
            ..Style::default()
        },
    );
    let child = add(
        &mut f,
        wrapper,
        Style {
            column_span_all: true,
            ..block(200.0)
        },
    );
    f.lay_out();
    assert_eq!(f.place(child).size, [100.0, 200.0]);
    assert_eq!(
        f.column_pieces(child),
        [[0.0, 0.0, 100.0], [100.0, 0.0, 100.0]]
    );
}

#[test]
fn the_last_column_rule_extends_beyond_its_balanced_content() {
    let (mut f, root) = columns(2, Len::Px(160.0), false);
    add(&mut f, root, block(100.0));
    add(
        &mut f,
        root,
        Style {
            column_span_all: true,
            ..block(20.0)
        },
    );
    let last = add(&mut f, root, block(100.0));
    f.lay_out();
    assert_eq!(f.origin(last), [0.0, 70.0]);
    assert_eq!(
        f.between_columns(root),
        [[100.0, 0.0, 50.0], [100.0, 70.0, 90.0]]
    );
}

#[test]
fn a_cloned_border_stays_with_the_first_monolithic_child() {
    for float in [Float::None, Float::Left] {
        let (mut f, root) = columns(1, Len::Px(100.0), true);
        let holder = add(
            &mut f,
            root,
            Style {
                display: Display::FlowRoot,
                clones: true,
                border: [20.0; 4],
                ..Style::default()
            },
        );
        let child = add(
            &mut f,
            holder,
            Style {
                float,
                ignores_contents: [true; 2],
                ..block(100.0)
            },
        );
        f.lay_out();
        assert_eq!(f.origin(child), [20.0, 20.0]);
    }
}

#[test]
fn a_tall_line_does_not_override_a_break_after_its_containing_block() {
    let (mut f, root) = columns(2, Len::Px(50.0), true);
    let first = add(
        &mut f,
        root,
        Style {
            line_height: Some(200.0),
            ..block(100.0)
        },
    );
    let line = f.add(
        Kind::Break,
        Look::new(Style {
            line_height: Some(200.0),
            ..Style::default()
        }),
    );
    f.set_kids(first, vec![line]);
    let last = add(
        &mut f,
        root,
        Style {
            column_breaks: [true, false],
            ..block(100.0)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(last), [100.0, 0.0]);
    assert!(f.column_pieces(first).is_empty());
}

#[test]
fn a_pushed_item_displaces_the_following_items_in_its_track() {
    use crate::style::{FlexDirection, Tracks};
    for (display, direction) in [
        (Display::Grid, FlexDirection::Column),
        (Display::Flex, FlexDirection::Column),
        (Display::Flex, FlexDirection::ColumnReverse),
    ] {
        let (mut f, root) = columns(2, Len::Px(100.0), true);
        let parent = add(
            &mut f,
            root,
            Style {
                display,
                tracks: Some(Rc::new(Tracks {
                    direction,
                    ..Tracks::default()
                })),
                ..Style::default()
            },
        );
        let item = |h| Style {
            ignores_contents: [true; 2],
            ..block(h)
        };
        let first = add(&mut f, parent, item(80.0));
        let pushed = add(&mut f, parent, item(40.0));
        let last = add(&mut f, parent, item(20.0));
        if direction == FlexDirection::ColumnReverse {
            f.set_kids(parent, vec![last, pushed, first]);
        }
        f.lay_out();
        assert_eq!(f.origin(pushed), [100.0, 0.0], "{display:?}");
        assert_eq!(f.origin(last), [100.0, 40.0], "{display:?}");
    }
}

#[test]
fn positioned_fragments_follow_the_column_set_direction() {
    for reversed in [false, true] {
        let (mut f, root) = columns(2, Len::Px(100.0), true);
        let mut root_style = f.look(root).style.clone();
        root_style.mode.reversed = reversed;
        let mode = root_style.mode;
        f.set_look(root, Look::new(root_style));
        let holder = add(
            &mut f,
            root,
            Style {
                mode,
                position: Position::Relative,
                ..block(160.0)
            },
        );
        let child = add(
            &mut f,
            holder,
            Style {
                mode: crate::style::Mode {
                    reversed: !reversed,
                    ..mode
                },
                position: Position::Absolute,
                inset: [Len::ZERO; 4],
                ..block(160.0)
            },
        );
        f.lay_out();
        let dx = if reversed { -100.0 } else { 100.0 };
        assert_eq!(f.column_pieces(child), [[0.0, 0.0, 100.0], [dx, 0.0, 60.0]]);
    }
}

#[test]
fn preserved_newlines_prevent_promoting_a_wrapper_to_a_spanner() {
    for (collapse, keep_breaks, expected) in [
        (true, false, 200.0),
        (false, true, 100.0),
        (true, true, 100.0),
    ] {
        let (mut f, root) = columns(2, Len::Px(100.0), true);
        let wrapper = add(
            &mut f,
            root,
            Style {
                display: Display::Block,
                ..Style::default()
            },
        );
        let newline = f.add(
            Kind::Text("\n".into()),
            Look::new(Style {
                space: crate::style::Space {
                    collapse,
                    keep_breaks,
                    ..Default::default()
                },
                ..Style::default()
            }),
        );
        f.set_kids(wrapper, vec![newline]);
        add(
            &mut f,
            wrapper,
            Style {
                column_span_all: true,
                ..block(30.0)
            },
        );
        f.lay_out();
        assert_eq!(f.place(wrapper).size[0], expected);
    }
}

#[test]
fn oversized_items_in_one_track_extend_their_container_fragments() {
    use crate::style::{FlexDirection, Tracks};
    for display in [Display::Grid, Display::Flex] {
        for height in [Len::Auto, Len::Px(200.0)] {
            let (mut f, root) = columns(2, Len::Px(60.0), true);
            let parent = add(
                &mut f,
                root,
                Style {
                    display,
                    size: [Len::Auto, height],
                    tracks: Some(Rc::new(Tracks {
                        direction: FlexDirection::Column,
                        ..Tracks::default()
                    })),
                    ..Style::default()
                },
            );
            for _ in 0..2 {
                let item = add(
                    &mut f,
                    parent,
                    Style {
                        ignores_contents: [true; 2],
                        ..block(100.0)
                    },
                );
                add(&mut f, item, block(60.0));
            }
            f.lay_out();
            assert_eq!(f.column_pieces(parent), [[0., 0., 100.], [100., 0., 100.]]);
            assert_eq!(f.origin(f.kids(parent)[1]), [100., 0.]);
        }
    }
}

#[test]
fn unconstrained_wrapped_rows_size_each_set_independently() {
    let (mut f, root) = columns(2, Len::Auto, false);
    f.set_look(
        root,
        Look::new(Style {
            columns: Some((Some(2), None)),
            column_wrap: Some(true),
            gap: [Len::Px(10.), Len::ZERO],
            size: [Len::Px(200.), Len::Auto],
            ..block(0.)
        }),
    );
    let ids = [20., 20., 50., 50., 10., 10.].map(|height| {
        add(
            &mut f,
            root,
            Style {
                column_breaks: [false, true],
                ..block(height)
            },
        )
    });
    f.lay_out();
    assert_eq!(f.place(root).size[1], 100.);
    assert_eq!(f.origin(ids[2]), [0., 30.]);
    assert_eq!(f.origin(ids[5]), [100., 90.]);
}

#[test]
fn forced_breaks_preserve_the_following_margin() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    add(&mut f, root, block(90.));
    let next = add(
        &mut f,
        root,
        Style {
            column_breaks: [true, false],
            margin: [Len::Px(30.), Len::ZERO, Len::ZERO, Len::ZERO],
            display: Display::FlowRoot,
            ..block(70.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(next), [100., 30.]);
}

#[test]
fn an_avoiding_float_leaves_room_at_its_start() {
    let (mut f, root) = columns(4, Len::Px(100.), true);
    add(&mut f, root, block(70.));
    let float = add(
        &mut f,
        root,
        Style {
            float: Float::Left,
            size: [Len::Px(100.), Len::Px(150.)],
            unbroken: true,
            ..block(0.)
        },
    );
    let next = add(
        &mut f,
        root,
        Style {
            display: Display::FlowRoot,
            size: [Len::Px(100.), Len::Px(180.)],
            ..block(0.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(float), [100., 0.]);
    assert_eq!(f.origin(next), [0., 70.]);
    assert_eq!(
        f.column_pieces(next),
        [[0., 0., 30.], [200., -20., 50.], [300., -70., 100.]]
    );
}

#[test]
fn the_last_enclosed_margin_ends_at_the_break() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let wrapper = add(
        &mut f,
        root,
        Style {
            display: Display::FlowRoot,
            size: [Len::Auto; 2],
            ..block(0.)
        },
    );
    add(
        &mut f,
        wrapper,
        Style {
            margin: [Len::ZERO, Len::ZERO, Len::Px(50.), Len::ZERO],
            ..block(70.)
        },
    );
    let next = add(
        &mut f,
        root,
        Style {
            column_breaks: [true, false],
            ..block(100.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(next), [100., 0.]);
    // It ends with the column, so there is nothing to divide.
    assert_eq!(f.place(wrapper).size[1], 100.);
    assert!(f.column_pieces(wrapper).is_empty());
}

#[test]
fn a_flex_gutter_does_not_fill_an_extra_column() {
    use crate::style::{FlexWrap, Tracks};
    let (mut f, root) = columns(2, Len::Px(100.), true);
    add(&mut f, root, block(25.));
    let parent = add(
        &mut f,
        root,
        Style {
            display: Display::Flex,
            size: [Len::Auto; 2],
            gap: [Len::Px(100.), Len::ZERO],
            tracks: Some(Rc::new(Tracks {
                wrap: FlexWrap::Wrap,
                ..Tracks::default()
            })),
            ..block(0.)
        },
    );
    for _ in 0..2 {
        add(
            &mut f,
            parent,
            Style {
                ignores_contents: [true; 2],
                size: [Len::Px(100.), Len::Px(50.)],
                ..block(0.)
            },
        );
    }
    f.lay_out();
    assert_eq!(f.origin(f.kids(parent)[1]), [100., 0.]);
    assert_eq!(f.column_pieces(parent), [[0., 0., 75.], [100., -25., 50.]]);
}

#[test]
fn balancing_respects_an_avoided_break_only_at_a_flex_row_edge() {
    use crate::style::{FlexWrap, Tracks};
    let layout = |heights: [f32; 4], avoid: [bool; 3], height, force| {
        let (mut f, root) = columns(2, height, false);
        let parent = add(
            &mut f,
            root,
            Style {
                display: Display::Flex,
                tracks: Some(Rc::new(Tracks {
                    wrap: FlexWrap::Wrap,
                    ..Tracks::default()
                })),
                ..Style::default()
            },
        );
        let item = |width, height, avoid_column_before, forced| Style {
            size: [Len::Px(width), Len::Px(height)],
            avoid_column_before,
            column_breaks: [forced, false],
            ..block(0.)
        };
        add(&mut f, parent, item(100., heights[0], false, false));
        add(&mut f, parent, item(100., heights[1], avoid[0], false));
        add(&mut f, parent, item(50., 5., false, false));
        let third = add(&mut f, parent, item(50., heights[2], avoid[1], force));
        add(&mut f, parent, item(100., heights[3], avoid[2], false));
        f.lay_out();
        (f.place(root).size[1], f.origin(third))
    };
    let rows = [25., 50., 25., 50.];
    for earlier in [false, true] {
        assert_eq!(
            layout(rows, [earlier, false, false], Len::Auto, false),
            (75., [150., 0.])
        );
        assert_eq!(
            layout(rows, [earlier, true, false], Len::Auto, false),
            (100., [50., 75.])
        );
    }
    let protect = [false, true, false];
    // A split just inside a row is still allowed. A forced break wins.
    assert_eq!(
        layout([25., 50., 25., 51.], protect, Len::Auto, false).0,
        75.5
    );
    assert_eq!(layout(rows, protect, Len::Auto, true), (75., [150., 0.]));
    assert_eq!(
        layout(rows, [true; 3], Len::Px(75.), false),
        (75., [150., 0.])
    );
    assert_eq!(
        layout([5., 95., 20., 10.], protect, Len::Auto, false).0,
        65.
    );
    assert_eq!(
        layout([10., 65., 25., 50.], protect, Len::Auto, false).0,
        90.
    );
    assert_eq!(layout(rows, [true; 3], Len::Auto, false).0, 150.);
}

#[test]
fn forced_flex_row_break_paints_to_the_balanced_column_edge() {
    use crate::style::{FlexWrap, Tracks};
    let (mut f, root) = columns(2, Len::Auto, false);
    let parent = add(
        &mut f,
        root,
        Style {
            display: Display::Flex,
            tracks: Some(Rc::new(Tracks {
                wrap: FlexWrap::Wrap,
                ..Tracks::default()
            })),
            ..block(50.)
        },
    );
    let row = |height, before| Style {
        size: [Len::Px(100.), Len::Px(height)],
        column_breaks: [before, false],
        ..block(0.)
    };
    add(&mut f, parent, row(10., false));
    let second = add(&mut f, parent, row(40., true));
    f.lay_out();
    // The taller row sets the height of both columns. The container
    // fills the first one, and the second row reaches out of what is left of it.
    assert_eq!(f.origin(second), [100., 0.]);
    assert_eq!(f.column_pieces(parent), [[0., 0., 40.], [100., 0., 10.]]);
}

fn unbroken(height: f32) -> Style {
    Style {
        unbroken: true,
        ..block(height)
    }
}

fn of_kind(display: Display) -> Style {
    Style {
        display,
        ..Style::default()
    }
}

#[test]
fn a_grid_gets_longer_by_what_its_rows_leave_empty_at_the_end_of_a_column() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let grid = add(&mut f, root, of_kind(Display::Grid));
    let first = add(&mut f, grid, unbroken(60.));
    let second = add(&mut f, grid, unbroken(60.));
    let next = add(&mut f, root, block(10.));
    f.lay_out();
    assert_eq!(f.origin(first), [0., 0.]);
    assert_eq!(f.origin(second), [100., 0.]);
    assert_eq!(f.origin(next), [100., 60.]);
    assert_eq!(f.column_pieces(grid), [[0., 0., 100.], [100., 0., 60.]]);
}

#[test]
fn a_flexible_row_is_as_high_as_its_longest_item_is_between_columns() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let flex = add(&mut f, root, of_kind(Display::Flex));
    let item = Style {
        size: [Len::Px(50.), Len::Auto],
        ..block(0.)
    };
    let long = add(&mut f, flex, item.clone());
    add(&mut f, flex, item);
    add(&mut f, long, unbroken(60.));
    let pushed = add(&mut f, long, unbroken(60.));
    let next = add(&mut f, root, block(10.));
    f.lay_out();
    assert_eq!(f.origin(pushed), [100., 0.]);
    assert_eq!(f.origin(next), [100., 60.]);
    assert_eq!(f.column_pieces(flex), [[0., 0., 100.], [100., 0., 60.]]);
}

#[test]
fn a_row_of_a_grid_goes_on_in_the_column_that_one_of_its_items_asks_for() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let grid = add(&mut f, root, of_kind(Display::Grid));
    add(&mut f, grid, block(20.));
    let asking = add(
        &mut f,
        grid,
        Style {
            column_breaks: [true, false],
            ..block(20.)
        },
    );
    let next = add(&mut f, root, block(10.));
    f.lay_out();
    assert_eq!(f.origin(asking), [100., 0.]);
    assert_eq!(f.origin(next), [100., 20.]);
}

#[test]
fn a_cell_gets_higher_with_what_goes_to_the_next_column_in_it() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let table = add(&mut f, root, of_kind(Display::Table));
    let row = add(&mut f, table, of_kind(Display::Row));
    let cell = add(&mut f, row, of_kind(Display::Cell));
    add(&mut f, cell, unbroken(60.));
    let pushed = add(&mut f, cell, unbroken(60.));
    let next = add(&mut f, root, block(10.));
    f.lay_out();
    assert_eq!(f.origin(pushed), [100., 0.]);
    assert_eq!(f.origin(next), [100., 60.]);
}

#[test]
fn the_head_of_a_table_is_there_again_in_the_next_column() {
    let (mut f, root) = columns(3, Len::Px(100.), true);
    let table = add(&mut f, root, of_kind(Display::Table));
    let head = add(
        &mut f,
        table,
        Style {
            unbroken: true,
            ..of_kind(Display::HeadGroup)
        },
    );
    add(&mut f, head, block(20.));
    add(&mut f, table, block(150.));
    let next = add(&mut f, root, block(10.));
    f.lay_out();
    assert_eq!(f.column_repeats(table), [(head, [100., 0.])]);
    assert_eq!(f.origin(next), [100., 90.]);
}

#[test]
fn the_foot_of_a_table_is_there_already_at_the_end_of_the_column_before() {
    let (mut f, root) = columns(3, Len::Px(100.), true);
    let table = add(&mut f, root, of_kind(Display::Table));
    add(&mut f, table, block(150.));
    let foot = add(
        &mut f,
        table,
        Style {
            unbroken: true,
            ..of_kind(Display::FootGroup)
        },
    );
    add(&mut f, foot, block(20.));
    f.lay_out();
    assert_eq!(f.origin(foot), [100., 70.]);
    assert_eq!(f.column_repeats(table), [(foot, [-100., 10.])]);
}

fn spanner(height: f32) -> Style {
    Style {
        column_span_all: true,
        ..block(height)
    }
}

#[test]
fn a_block_goes_on_after_what_goes_over_all_columns_from_within_it() {
    let (mut f, root) = columns(2, Len::Auto, false);
    // Its height counts nothing of what goes over the columns.
    let around = add(&mut f, root, block(250.0));
    let first = add(&mut f, around, block(100.0));
    let over = add(&mut f, around, spanner(20.0));
    let second = add(&mut f, around, block(100.0));
    let after = add(&mut f, root, block(50.0));
    f.lay_out();
    assert_eq!(f.origin(first), [0.0, 0.0]);
    assert_eq!(f.origin(over), [0.0, 50.0]);
    assert_eq!(f.place(over).size, [200.0, 20.0]);
    assert_eq!(f.origin(second), [0.0, 70.0]);
    assert_eq!(f.origin(after), [100.0, 120.0]);
    assert_eq!(f.place(root).size[1], 170.0);
}

#[test]
fn columns_before_what_goes_over_them_are_balanced_although_others_are_filled() {
    let (mut f, root) = columns(2, Len::Auto, true);
    let first = add(&mut f, root, block(100.0));
    let over = add(&mut f, root, spanner(10.0));
    f.lay_out();
    assert_eq!(
        f.column_pieces(first),
        [[0.0, 0.0, 50.0], [100.0, 0.0, 50.0]]
    );
    assert_eq!(f.origin(over), [0.0, 50.0]);
}

#[test]
fn balanced_columns_keep_each_border_with_its_padding() {
    for (top, bottom) in [(40., 0.), (0., 40.), (40., 40.)] {
        let (mut f, root) = columns(2, Len::Auto, false);
        add(
            &mut f,
            root,
            Style {
                display: Display::Block,
                border: [top, 0., bottom, 0.],
                padding: [
                    Len::Px(top * 1.5),
                    Len::ZERO,
                    Len::Px(bottom * 1.5),
                    Len::ZERO,
                ],
                ..Style::default()
            },
        );
        f.lay_out();
        assert_eq!(f.place(root).size[1], 100.0);
    }
}

#[test]
fn a_column_does_not_end_between_a_block_and_the_first_or_last_thing_in_it() {
    let (mut f, root) = columns(2, Len::Auto, false);
    let around = add(
        &mut f,
        root,
        Style {
            display: Display::Block,
            padding: [Len::Px(25.0), Len::ZERO, Len::Px(25.0), Len::ZERO],
            ..Style::default()
        },
    );
    add(
        &mut f,
        around,
        Style {
            ignores_contents: [true; 2],
            ..block(50.0)
        },
    );
    f.lay_out();
    assert_eq!(f.place(root).size[1], 100.0);
}

#[test]
fn a_nested_column_border_stays_with_its_only_indivisible_child() {
    let (mut f, root) = columns(2, Len::Auto, false);
    let inner = add(
        &mut f,
        root,
        Style {
            columns: Some((Some(2), None)),
            gap: [Len::ZERO; 2],
            fills: false,
            border: [3.0, 0.0, 0.0, 0.0],
            display: Display::Block,
            ..Style::default()
        },
    );
    let child = add(
        &mut f,
        inner,
        Style {
            ignores_contents: [true; 2],
            ..block(97.0)
        },
    );
    let before = f.add(Kind::Text("\n   ".into()), Look::new(Style::default()));
    let after = f.add(Kind::Text("\n ".into()), Look::new(Style::default()));
    f.set_kids(inner, vec![before, child, after]);
    f.lay_out();
    assert_eq!(f.place(root).size[1], 100.0);
    assert_eq!(f.place(inner).size[1], 100.0);
}

#[test]
fn gaps_between_columns_stop_at_the_gap_between_two_rows() {
    let (mut f, root) = columns(2, Len::Auto, true);
    let look = Style {
        has_lines: true,
        gap: [Len::Px(10.0), Len::Px(20.0)],
        column_height: Some(50.0),
        ..f.look(root).style.clone()
    };
    f.set_look(root, Look::new(look));
    add(&mut f, root, block(200.0));
    f.lay_out();
    let pieces = f.gaps_in_pieces(root);
    assert_eq!(pieces.len(), 1);
    let gaps = &pieces[0].0;
    assert_eq!(gaps.len(), 2);
    let column: Vec<_> = gaps[0].parts.iter().map(|p| [p.from, p.to]).collect();
    assert_eq!(
        (gaps[0].is_row, gaps[0].middle, gaps[0].wide),
        (false, 100.0, 20.0)
    );
    assert_eq!(column, [[0.0, 50.0], [60.0, 110.0]]);
    assert_eq!(gaps[0].parts[0].ends, [None, Some(10.0)]);
    let row: Vec<_> = gaps[1].parts.iter().map(|p| [p.from, p.to]).collect();
    assert_eq!((gaps[1].is_row, gaps[1].middle), (true, 55.0));
    assert_eq!(row, [[0.0, 90.0], [110.0, 200.0]]);
}

#[test]
fn a_gap_that_a_column_ends_in_is_in_neither_piece_of_a_grid() {
    use crate::style::{List, Most, Template, Track, Tracks};
    let (mut f, root) = columns(2, Len::Px(125.0), true);
    let track = Track {
        least: Len::Px(50.0),
        most: Most::Is(Len::Px(50.0)),
    };
    let tracks = |n: usize| Template {
        before: List {
            tracks: vec![track; n],
            names: vec![Vec::new(); n + 1],
        },
        ..Template::default()
    };
    let grid = add(
        &mut f,
        root,
        Style {
            display: Display::Grid,
            has_lines: true,
            gap: [Len::Px(20.0); 2],
            tracks: Some(Rc::new(Tracks {
                columns: tracks(1),
                rows: tracks(3),
                ..Tracks::default()
            })),
            ..Style::default()
        },
    );
    for _ in 0..3 {
        add(&mut f, grid, block(50.0));
    }
    f.lay_out();
    let pieces = f.gaps_in_pieces(grid);
    let middles: Vec<Vec<f32>> = pieces
        .iter()
        .map(|(gaps, _)| gaps.iter().map(|g| g.middle).collect())
        .collect();
    // The second row ends at 120, and a column is 125 high.
    assert_eq!(middles, [vec![60.0], vec![]]);
}

#[test]
fn a_forced_grid_row_break_carries_the_last_gutter_into_the_next_fragment() {
    use crate::style::{List, Most, Template, Track, Tracks};
    let (mut f, root) = columns(3, Len::Px(72.), true);
    let track = Track {
        least: Len::Auto,
        most: Most::Part(1.),
    };
    let rows = Template {
        before: List {
            tracks: vec![track; 5],
            names: vec![Vec::new(); 6],
        },
        ..Template::default()
    };
    let grid = add(
        &mut f,
        root,
        Style {
            display: Display::Grid,
            has_lines: true,
            size: [Len::Auto, Len::Px(140.)],
            gap: [Len::Px(10.); 2],
            tracks: Some(Rc::new(Tracks {
                rows,
                ..Tracks::default()
            })),
            ..Style::default()
        },
    );
    let mut items = Vec::new();
    for i in 0..5 {
        items.push(add(
            &mut f,
            grid,
            Style {
                column_breaks: [i == 1, false],
                ..block(20.)
            },
        ));
    }
    f.lay_out();
    // Row two starts at 72 instead of 30. Its gap is suppressed, and
    // the remaining gutters move with their rows by exactly 42 pixels.
    assert_eq!(f.origin(items[1]), [100., 0.]);
    assert_eq!(
        f.column_pieces(grid),
        [[0., 0., 72.], [100., 0., 72.], [200., 0., 38.]]
    );
    let gaps: Vec<Vec<f32>> = f
        .gaps_in_pieces(grid)
        .iter()
        .map(|(gaps, _)| gaps.iter().map(|g| g.middle).collect())
        .collect();
    assert_eq!(gaps, [vec![], vec![97., 127.], vec![157.]]);
    f.set_look(items[1], Look::new(block(20.)));
    f.lay_out();
    assert_eq!(f.column_pieces(grid), [[0., 0., 72.], [100., 0., 68.]]);
}

#[test]
fn suppressing_a_subgrid_gap_does_not_shorten_the_parent_tracks() {
    use crate::style::{List, Most, Spot, Template, Track, Tracks};
    let (mut f, root) = columns(2, Len::Px(80.), true);
    let track = Track {
        least: Len::Auto,
        most: Most::Part(1.),
    };
    let rows = Template {
        before: List {
            tracks: vec![track; 5],
            names: vec![Vec::new(); 6],
        },
        ..Template::default()
    };
    let grid = add(
        &mut f,
        root,
        Style {
            display: Display::Grid,
            has_lines: true,
            size: [Len::Auto, Len::Px(140.)],
            gap: [Len::Px(10.); 2],
            tracks: Some(Rc::new(Tracks {
                rows,
                ..Tracks::default()
            })),
            ..Style::default()
        },
    );
    let subgrid = add(
        &mut f,
        grid,
        Style {
            display: Display::Grid,
            has_lines: true,
            gap: [Len::Auto; 2],
            tracks: Some(Rc::new(Tracks {
                row: [Spot::Line(2), Spot::Line(5)],
                rows: Template {
                    follows: true,
                    ..Template::default()
                },
                ..Tracks::default()
            })),
            ..Style::default()
        },
    );
    f.lay_out();
    // The subgrid's third row starts at the top of the new column.
    // The parent's next gutter stays at 110..120 in the unsliced grid.
    assert_eq!(f.column_pieces(subgrid), [[0., 0., 50.], [100., -30., 20.]]);
    let pieces = f.gaps_in_pieces(grid);
    let rows: Vec<f32> = pieces[1]
        .0
        .iter()
        .filter(|g| g.is_row)
        .map(|g| g.middle)
        .collect();
    assert_eq!(rows, [115.]);
}

#[test]
fn a_box_as_narrow_as_its_columns_has_room_for_all_and_for_what_goes_over_them() {
    for (wide, over, expected) in [
        (Len::MinContent, 50.0, 210.0),
        (Len::MaxContent, 50.0, 210.0),
        (Len::MinContent, 250.0, 250.0),
        (Len::MaxContent, 250.0, 250.0),
    ] {
        let (mut f, root) = columns(1, Len::Auto, false);
        let kid = |wide: f32| Style {
            size: [Len::Px(wide), Len::Px(10.0)],
            ..block(0.0)
        };
        let set = add(
            &mut f,
            root,
            Style {
                columns: Some((Some(2), None)),
                gap: [Len::Px(10.0); 2],
                size: [wide, Len::Auto],
                ..block(0.0)
            },
        );
        add(&mut f, set, kid(100.0));
        add(
            &mut f,
            set,
            Style {
                column_span_all: true,
                ..kid(over)
            },
        );
        f.lay_out();
        assert_eq!(f.place(set).size[0], expected);
    }
}

#[test]
fn gaps_between_columns_begin_below_a_title_on_the_border() {
    let (mut f, root) = columns(2, Len::Auto, false);
    let look = Style {
        has_lines: true,
        framed: true,
        ..f.look(root).style.clone()
    };
    f.set_look(root, Look::new(look));
    add(
        &mut f,
        root,
        Style {
            title: true,
            ..block(15.0)
        },
    );
    add(&mut f, root, block(80.0));
    f.lay_out();
    let pieces = f.gaps_in_pieces(root);
    let part = pieces[0].0[0].parts[0];
    assert_eq!([part.from, part.to], [15.0, 55.0]);
}

#[test]
fn a_gap_before_a_row_that_goes_to_the_next_column_is_gone() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let look = Style {
        has_lines: true,
        gap: [Len::Px(10.); 2],
        ..of_kind(Display::Grid)
    };
    let grid = add(&mut f, root, look);
    for high in [20., 20., 60., 20.] {
        add(&mut f, grid, unbroken(high));
    }
    f.lay_out();
    let pieces = f.gaps_in_pieces(grid);
    let middles: Vec<Vec<f32>> = pieces
        .iter()
        .map(|(gaps, _)| gaps.iter().map(|g| g.middle).collect())
        .collect();
    // The third row begins the second column, and the last one is 10 below it.
    assert_eq!(middles, [vec![25.], vec![165.]]);
}

#[test]
fn columns_filled_one_after_the_other_have_gaps_to_the_end_of_their_box() {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let look = Style {
        has_lines: true,
        ..f.look(root).style.clone()
    };
    f.set_look(root, Look::new(look));
    add(&mut f, root, block(150.));
    f.lay_out();
    let pieces = f.gaps_in_pieces(root);
    assert_eq!(pieces.len(), 1);
    let gaps = &pieces[0].0;
    assert_eq!(gaps.len(), 1);
    assert_eq!([gaps[0].parts[0].from, gaps[0].parts[0].to], [0., 100.]);
}

fn clipped(height: f32) -> Style {
    Style {
        overflow: [Overflow::Clip; 2],
        ..block(height)
    }
}

#[test]
fn a_box_that_cuts_off_but_never_scrolls_goes_on_in_the_next_column() {
    let (mut f, root) = columns(2, Len::Auto, false);
    let outer = add(&mut f, root, clipped(100.));
    add(&mut f, outer, block(50.));
    let second = add(&mut f, outer, block(50.));
    f.lay_out();
    assert_eq!(f.column_pieces(outer).len(), 2);
    assert_eq!(f.origin(second), [100., 0.]);
}

#[test]
fn what_a_box_cuts_off_at_its_end_asks_for_no_column() {
    let (mut f, root) = columns(2, Len::Auto, false);
    let outer = add(&mut f, root, clipped(40.));
    add(&mut f, outer, block(40.));
    add(&mut f, outer, block(200.));
    let next = add(&mut f, root, block(40.));
    f.lay_out();
    assert!(f.column_pieces(outer).is_empty());
    assert_eq!(f.origin(next), [100., 0.]);
}

#[test]
fn edges_that_are_there_again_leave_less_room_in_each_column() {
    let (mut f, root) = columns(3, Len::Px(100.), true);
    let around = add(
        &mut f,
        root,
        Style {
            clones: true,
            border: [10., 0., 10., 0.],
            ..of_kind(Display::Block)
        },
    );
    add(&mut f, around, block(150.));
    let next = add(&mut f, root, block(10.));
    f.lay_out();
    assert_eq!(f.column_pieces(around), [[0., 0., 100.], [100., 0., 90.]]);
    assert_eq!(f.origin(next), [100., 90.]);
}

#[test]
fn a_float_needs_room_for_the_margin_below_it() {
    for (after, origin) in [(10., [0., 40.]), (20., [100., 0.])] {
        let (mut f, root) = columns(2, Len::Px(100.), true);
        add(&mut f, root, block(40.));
        let float = add(
            &mut f,
            root,
            Style {
                float: Float::Left,
                size: [Len::Px(50.); 2],
                margin: [Len::ZERO, Len::ZERO, Len::Px(after), Len::ZERO],
                ..unbroken(50.)
            },
        );
        f.lay_out();
        assert_eq!(f.origin(float), origin);
    }
}

#[test]
fn balanced_columns_have_room_for_what_is_placed_by_hand_in_them() {
    let (mut f, root) = columns(2, Len::Auto, false);
    let holder = add(
        &mut f,
        root,
        Style {
            position: Position::Relative,
            ..block(20.)
        },
    );
    let placed = add(
        &mut f,
        holder,
        Style {
            position: Position::Absolute,
            inset: [Len::ZERO, Len::Auto, Len::Auto, Len::ZERO],
            ..block(200.)
        },
    );
    f.lay_out();
    assert_eq!(f.place(root).size[1], 100.);
    assert_eq!(f.column_pieces(placed), [[0., 0., 100.], [100., 0., 100.]]);
}

#[test]
fn what_goes_over_all_columns_is_whole_and_leaves_nothing_of_the_block_around() {
    let (mut f, root) = columns(2, Len::Auto, false);
    let around = add(&mut f, root, of_kind(Display::Block));
    add(&mut f, around, block(100.));
    let over = add(&mut f, around, spanner(30.));
    let within = add(&mut f, over, block(30.));
    add(&mut f, around, block(100.));
    f.lay_out();
    assert_eq!(f.origin(over), [0., 50.]);
    assert!(f.column_pieces(over).is_empty());
    assert!(f.column_pieces(within).is_empty());
    let long: Vec<f32> = f.column_pieces(around).iter().map(|p| p[2]).collect();
    assert_eq!(long.iter().sum::<f32>(), 200.);
}

/// Two columns within the first of two others that are 100 high.
fn columns_in_columns(style: Style) -> (Flow, Id, Id) {
    let (mut f, root) = columns(2, Len::Px(100.), true);
    let inner = add(
        &mut f,
        root,
        Style {
            columns: Some((Some(2), None)),
            display: Display::Block,
            ..style
        },
    );
    (f, root, inner)
}

#[test]
fn a_row_of_columns_goes_to_the_next_column_around_as_a_whole() {
    let (mut f, root, inner) = columns_in_columns(Style {
        column_height: Some(60.),
        fills: true,
        gap: [Len::Px(10.), Len::ZERO],
        ..Style::default()
    });
    let long = add(&mut f, inner, block(240.));
    let next = add(&mut f, root, block(10.));
    f.lay_out();
    let pieces = [
        [0., 0., 60.],
        [50., 0., 60.],
        [100., 0., 60.],
        [150., 0., 60.],
    ];
    assert_eq!(f.column_pieces(long), pieces);
    assert_eq!(f.origin(next), [100., 60.]);
}

#[test]
fn columns_go_on_in_the_next_column_around_after_what_goes_over_them() {
    let (mut f, root, inner) = columns_in_columns(Style {
        gap: [Len::ZERO; 2],
        ..Style::default()
    });
    add(&mut f, inner, block(100.));
    let over = add(&mut f, inner, spanner(20.));
    let last = add(&mut f, inner, block(100.));
    let next = add(&mut f, root, block(10.));
    f.lay_out();
    assert_eq!(f.origin(over), [0., 50.]);
    let pieces = [
        [0., 0., 30.],
        [50., 0., 30.],
        [100., -70., 20.],
        [150., -70., 20.],
    ];
    assert_eq!(f.column_pieces(last), pieces);
    assert_eq!(f.origin(next), [100., 20.]);
}

#[test]
fn what_goes_over_all_columns_is_cut_where_the_columns_around_end() {
    let (mut f, root, inner) = columns_in_columns(Style::default());
    add(&mut f, root, block(10.));
    let over = add(&mut f, inner, spanner(150.));
    f.lay_out();
    assert_eq!(f.column_pieces(over), [[0., 0., 100.], [100., 0., 50.]]);
}
