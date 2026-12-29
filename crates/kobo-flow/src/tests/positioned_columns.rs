use crate::style::{Display, Mode, Position};
use crate::{Average, Flow, Id, Kind, Len, Look, Style, PAGE};
use std::rc::Rc;

fn block(mode: Mode, height: f32) -> Style {
    let mut size = [Len::Auto; 2];
    size[mode.block()] = Len::Px(height);
    Style {
        display: Display::Block,
        mode,
        size,
        ..Style::default()
    }
}

fn columns(mode: Mode) -> (Flow, Id) {
    let mut f = Flow::new(Rc::new(Average));
    f.set_view([300.0, 500.0]);
    let root = f.add(
        Kind::Box,
        Look::new(Style {
            columns: Some((Some(2), None)),
            gap: [Len::ZERO; 2],
            fills: true,
            size: [Len::Px(100.); 2],
            ..block(mode, 100.)
        }),
    );
    f.set_root(Some(root));
    (f, root)
}

fn add(flow: &mut Flow, parent: Id, style: Style) -> Id {
    let mut kids = flow.kids(parent).to_vec();
    let id = flow.add(Kind::Box, Look::new(style));
    kids.push(id);
    flow.set_kids(parent, kids);
    id
}

#[test]
fn skipping_a_spanner_keeps_the_ancestor_walk_bounded() {
    let mode = Mode::default();
    let (mut f, root) = columns(mode);
    let span = add(
        &mut f,
        root,
        Style {
            column_span_all: true,
            ..block(mode, 10.)
        },
    );
    let child = add(
        &mut f,
        span,
        Style {
            position: Position::Absolute,
            ..block(mode, 10.)
        },
    );
    f.node_mut(root).parent = span;
    assert_eq!(f.holder(child), PAGE);
}

#[test]
fn relative_insets_do_not_change_the_fragmentation_point() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    let outer = add(
        &mut f,
        root,
        Style {
            position: Position::Relative,
            inset: [Len::Px(50.), Len::Auto, Len::Auto, Len::Px(50.)],
            ..block(m, 200.)
        },
    );
    let inner = add(
        &mut f,
        outer,
        Style {
            position: Position::Relative,
            inset: [Len::Px(100.), Len::Auto, Len::Auto, Len::Px(100.)],
            ..block(m, 200.)
        },
    );
    let absolute = add(
        &mut f,
        inner,
        Style {
            position: Position::Absolute,
            ..block(m, 200.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(absolute), [150., 150.]);
    assert_eq!(f.column_pieces(absolute), [[0., 0., 100.], [50., 0., 100.]]);
}

#[test]
fn fixed_descendant_gets_static_inline_offset_before_fragmentation() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    add(&mut f, root, block(m, 200.));
    let outer = add(
        &mut f,
        root,
        Style {
            holds_fixed: true,
            ..block(m, 200.)
        },
    );
    add(&mut f, outer, block(m, 200.));
    let rel = add(
        &mut f,
        outer,
        Style {
            position: Position::Relative,
            ..block(m, 200.)
        },
    );
    add(&mut f, rel, block(m, 200.));
    let abs = add(
        &mut f,
        rel,
        Style {
            position: Position::Absolute,
            size: [Len::Px(50.), Len::Px(200.)],
            ..block(m, 200.)
        },
    );
    let fixed = add(
        &mut f,
        abs,
        Style {
            position: Position::Fixed,
            inset: [Len::ZERO, Len::Auto, Len::Auto, Len::Auto],
            size: [Len::Px(50.), Len::Px(200.)],
            ..block(m, 200.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(fixed), f.origin(outer));
    assert_eq!(f.column_pieces(fixed), f.column_pieces(outer));
}

#[test]
fn inline_holding_a_block_in_vertical_columns() {
    let m = Mode {
        vertical: true,
        from_right: true,
        reversed: false,
    };
    let (mut f, root) = columns(m);
    let outer = add(
        &mut f,
        root,
        Style {
            size: [Len::Auto; 2],
            ..block(m, 0.)
        },
    );
    let inline = add(
        &mut f,
        outer,
        Style {
            position: Position::Relative,
            display: Display::Inline,
            mode: m,
            ..Style::default()
        },
    );
    let block = block(m, 200.);
    let content = add(&mut f, inline, block.clone());
    let abs = add(
        &mut f,
        inline,
        Style {
            position: Position::Absolute,
            inset: [Len::ZERO, Len::ZERO, Len::Auto, Len::Auto],
            size: [Len::Px(200.), Len::Px(50.)],
            ..block
        },
    );
    f.lay_out();
    assert_eq!(f.origin(abs), f.origin(content));
    assert_eq!(f.column_pieces(abs), f.column_pieces(content));
}

#[test]
fn inline_holding_a_block_after_a_column_break() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    add(&mut f, root, block(m, 200.));
    let inline = add(
        &mut f,
        root,
        Style {
            holds_fixed: true,
            display: Display::Inline,
            mode: m,
            ..Style::default()
        },
    );
    let content = add(&mut f, inline, block(m, 200.));
    let inner = add(
        &mut f,
        inline,
        Style {
            columns: Some((Some(2), None)),
            fills: true,
            gap: [Len::ZERO; 2],
            ..block(m, 700.)
        },
    );
    let rel = add(
        &mut f,
        inner,
        Style {
            position: Position::Relative,
            ..block(m, 800.)
        },
    );
    add(&mut f, rel, block(m, 800.));
    let abs = add(
        &mut f,
        rel,
        Style {
            position: Position::Absolute,
            ..block(m, 400.)
        },
    );
    add(&mut f, abs, block(m, 400.));
    let fixed = add(
        &mut f,
        abs,
        Style {
            position: Position::Fixed,
            inset: [Len::ZERO, Len::Auto, Len::Auto, Len::ZERO],
            size: [Len::Px(50.), Len::Px(200.)],
            ..block(m, 200.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(fixed), f.origin(content));
    assert_eq!(f.column_pieces(fixed), f.column_pieces(content));
}

#[test]
fn spanner_skips_intermediate_positioned_block() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    let rel = add(
        &mut f,
        root,
        Style {
            position: Position::Relative,
            size: [Len::Auto; 2],
            ..block(m, 0.)
        },
    );
    let span = add(
        &mut f,
        rel,
        Style {
            column_span_all: true,
            ..block(m, 50.)
        },
    );
    let abs = add(
        &mut f,
        span,
        Style {
            position: Position::Absolute,
            inset: [Len::Auto, Len::ZERO, Len::ZERO, Len::Auto],
            size: [Len::Px(100.); 2],
            ..block(m, 100.)
        },
    );
    f.lay_out();
    assert_eq!(f.holder(abs), PAGE);
    assert_eq!(f.origin(abs), [200., 400.]);
}

#[test]
fn overflowing_child_uses_ancestor_fragment_in_its_own_column() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    add(&mut f, root, block(m, 250.));
    let transformed = add(
        &mut f,
        root,
        Style {
            holds_fixed: true,
            ..block(m, 150.)
        },
    );
    let child = add(
        &mut f,
        transformed,
        Style {
            position: Position::Absolute,
            inset: [Len::Px(-200.), Len::Auto, Len::Auto, Len::Auto],
            size: [Len::Px(30.), Len::Px(500.)],
            ..block(m, 500.)
        },
    );
    f.lay_out();
    assert_eq!(f.column_pieces(child).len(), 6);
    assert_eq!(
        f.column_ancestor_piece(transformed, child, 0),
        Some([-100., 0., 0.])
    );
    assert_eq!(
        f.column_ancestor_piece(transformed, child, 2),
        Some([0., 0., 50.])
    );
    assert_eq!(
        f.column_ancestor_piece(transformed, child, 3),
        Some([50., -50., 100.])
    );
    assert_eq!(
        f.column_ancestor_piece(transformed, child, 5),
        Some([150., -50., 0.])
    );
}

#[test]
fn cloned_table_borders_use_space_before_the_next_sibling() {
    let mode = Mode::default();
    let (mut f, root) = columns(mode);
    add(&mut f, root, block(mode, 50.));
    let table = add(
        &mut f,
        root,
        Style {
            display: Display::Table,
            clones: true,
            border: [10.; 4],
            size: [Len::Auto; 2],
            ..block(mode, 0.)
        },
    );
    add(&mut f, table, block(mode, 220.));
    let next = add(&mut f, root, block(mode, 50.));
    f.lay_out();
    assert_eq!(
        f.column_pieces(table),
        [
            [0., 0., 50.],
            [50., -50., 100.],
            [100., -50., 100.],
            [150., -50., 50.]
        ]
    );
    assert_eq!(f.origin(next), [150., 50.]);
}

#[test]
fn tall_monolithic_table_rows_follow_the_header_in_each_column() {
    let mode = Mode::default();
    let (mut f, root) = columns(mode);
    let table = add(
        &mut f,
        root,
        Style {
            display: Display::Table,
            size: [Len::Part(1.), Len::Auto],
            ..block(mode, 0.)
        },
    );
    let head = add(
        &mut f,
        table,
        Style {
            display: Display::HeadGroup,
            unbroken: true,
            size: [Len::Auto; 2],
            ..block(mode, 0.)
        },
    );
    add(&mut f, head, block(mode, 20.));
    let item = Style {
        ignores_contents: [true; 2],
        ..block(mode, 100.)
    };
    let first = add(&mut f, table, item.clone());
    let second = add(&mut f, table, item);
    f.lay_out();
    assert_eq!(f.origin(first), [0., 20.]);
    assert_eq!(f.origin(second), [50., 20.]);
}

#[test]
fn nested_static_position_in_a_split_flex_item_keeps_its_column() {
    use crate::style::{FlexDirection, Tracks};
    let m = Mode::default();
    let (mut f, root) = columns(m);
    let parent = add(
        &mut f,
        root,
        Style {
            position: Position::Relative,
            display: Display::Flex,
            tracks: Some(Rc::new(Tracks {
                direction: FlexDirection::Column,
                ..Tracks::default()
            })),
            ..block(m, 400.)
        },
    );
    add(&mut f, parent, block(m, 100.));
    let item = add(&mut f, parent, block(m, 200.));
    add(&mut f, item, block(m, 100.));
    let abs = Style {
        position: Position::Absolute,
        size: [Len::Px(50.), Len::Px(100.)],
        ..block(m, 100.)
    };
    let nested = add(&mut f, item, abs.clone());
    add(&mut f, item, block(m, 100.));
    add(&mut f, parent, block(m, 100.));
    let direct = add(&mut f, parent, abs);
    f.lay_out();
    assert_eq!(f.origin(nested), [100., 0.]);
    assert_eq!(f.origin(direct), [0., 0.]);
}

#[test]
fn cloned_wrapped_flex_border_contains_an_oversized_last_item() {
    use crate::style::{FlexWrap, Tracks};
    let m = Mode::default();
    let (mut f, root) = columns(m);
    let mut style = f.node(root).look.style.clone();
    style.size[1] = Len::Px(60.);
    f.set_look(root, Look::new(style));
    let parent = add(
        &mut f,
        root,
        Style {
            display: Display::Flex,
            clones: true,
            border: [20., 0., 10., 0.],
            size: [Len::Auto; 2],
            tracks: Some(Rc::new(Tracks {
                wrap: FlexWrap::Wrap,
                ..Tracks::default()
            })),
            ..block(m, 0.)
        },
    );
    let item = |height| Style {
        size: [Len::Part(0.5), Len::Px(height)],
        ..block(m, height)
    };
    for h in [70., 30., 10.] {
        add(&mut f, parent, item(h));
    }
    let last = add(
        &mut f,
        parent,
        Style {
            ignores_contents: [true; 2],
            ..item(70.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(last), [175., 20.]);
    assert_eq!(
        f.column_pieces(parent),
        [
            [0., 0., 60.],
            [50., 0., 60.],
            [100., 0., 60.],
            [150., 0., 100.]
        ]
    );
}

#[test]
fn an_auto_height_single_column_does_not_fragment_an_overflowing_child() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    let mut style = f.node(root).look.style.clone();
    style.size[1] = Len::Auto;
    style.columns = Some((Some(1), None));
    style.fills = false;
    f.set_look(root, Look::new(style));
    add(&mut f, root, block(m, 50.));
    let holder = add(
        &mut f,
        root,
        Style {
            position: Position::Relative,
            ..block(m, 13.)
        },
    );
    let child = add(
        &mut f,
        holder,
        Style {
            position: Position::Absolute,
            ..block(m, 50.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(child), [0., 50.]);
    assert!(f.column_pieces(child).is_empty());
}

#[test]
fn the_outer_column_set_keeps_a_positioned_holders_inner_breaks() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    let inner = add(
        &mut f,
        root,
        Style {
            columns: Some((Some(2), None)),
            fills: true,
            gap: [Len::ZERO; 2],
            ..block(m, 80.)
        },
    );
    let holder = add(
        &mut f,
        inner,
        Style {
            position: Position::Relative,
            ..block(m, 160.)
        },
    );
    let child = add(
        &mut f,
        holder,
        Style {
            position: Position::Absolute,
            inset: [Len::ZERO; 4],
            ..block(m, 320.)
        },
    );
    f.lay_out();
    assert_eq!(f.column_owner(child), Some(inner));
    assert_eq!(
        f.column_pieces(child),
        [
            [0., 0., 80.],
            [25., 0., 80.],
            [50., 0., 80.],
            [75., 0., 80.]
        ]
    );
}

#[test]
fn viewport_fixed_static_position_follows_the_end_of_an_absolute_fragment() {
    let mode = Mode::default();
    let (mut f, root) = columns(mode);
    let holder = add(
        &mut f,
        root,
        Style {
            position: Position::Relative,
            ..block(mode, 200.)
        },
    );
    add(&mut f, holder, block(mode, 200.));
    let absolute = add(
        &mut f,
        holder,
        Style {
            position: Position::Absolute,
            ..block(mode, 300.)
        },
    );
    add(&mut f, absolute, block(mode, 300.));
    let fixed = add(
        &mut f,
        absolute,
        Style {
            position: Position::Fixed,
            ..block(mode, 20.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(fixed), [200., 100.]);
    assert!(f.column_pieces(fixed).is_empty());
}

#[test]
fn an_empty_bottom_aligned_holder_does_not_move_to_its_childs_overflow_column() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    let rel = add(
        &mut f,
        root,
        Style {
            position: Position::Relative,
            ..block(m, 100.)
        },
    );
    let empty = add(
        &mut f,
        rel,
        Style {
            position: Position::Absolute,
            inset: [Len::Auto, Len::Auto, Len::ZERO, Len::Auto],
            size: [Len::Px(50.), Len::Auto],
            ..block(m, 0.)
        },
    );
    let child = add(
        &mut f,
        empty,
        Style {
            position: Position::Absolute,
            inset: [Len::Auto, Len::Auto, Len::Px(-100.), Len::Auto],
            size: [Len::Px(50.), Len::Auto],
            ..block(m, 0.)
        },
    );
    add(&mut f, child, block(m, 200.));
    f.lay_out();
    assert_eq!(f.origin(empty), [0., 100.]);
    assert_eq!(f.origin(child), [0., 0.]);
    assert_eq!(f.column_pieces(child), [[0., 0., 100.], [50., 0., 100.]]);
}

#[test]
fn a_bottom_caption_can_keep_the_previous_captions_last_block_with_it() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    let table = add(
        &mut f,
        root,
        Style {
            display: Display::Table,
            size: [Len::Part(1.), Len::Auto],
            ..block(m, 0.)
        },
    );
    add(&mut f, table, block(m, 20.));
    let caption = |avoid| Style {
        display: Display::Caption,
        caption_below: true,
        avoid_column_before: avoid,
        size: [Len::Auto; 2],
        ..block(m, 0.)
    };
    let first = add(&mut f, table, caption(false));
    let item = Style {
        ignores_contents: [true; 2],
        ..block(m, 40.)
    };
    add(&mut f, first, item.clone());
    let kept = add(&mut f, first, item.clone());
    let second = add(&mut f, table, caption(true));
    let next = add(&mut f, second, item);
    f.lay_out();
    assert_eq!(f.origin(kept), [50., 0.]);
    assert_eq!(f.origin(next), [50., 40.]);
}

#[test]
fn an_early_break_in_sibling_flow_leaves_room_for_absolute_overflow() {
    let m = Mode::default();
    let (mut f, root) = columns(m);
    let holder = add(
        &mut f,
        root,
        Style {
            position: Position::Relative,
            ..block(m, 40.)
        },
    );
    let child = add(
        &mut f,
        holder,
        Style {
            position: Position::Absolute,
            inset: [Len::Px(40.), Len::Auto, Len::Auto, Len::ZERO],
            ..block(m, 60.)
        },
    );
    add(&mut f, root, block(m, 10.));
    let next = add(
        &mut f,
        root,
        Style {
            column_breaks: [true, false],
            ..block(m, 60.)
        },
    );
    f.lay_out();
    assert_eq!(f.origin(next), [50., 0.]);
    assert_eq!(f.origin(child), [0., 40.]);
    assert!(f.column_pieces(child).is_empty());
}
