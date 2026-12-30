use super::*;

fn placed(tracks: Tracks, style: Style) -> Style {
    Style {
        position: Position::Absolute,
        tracks: Some(Rc::new(tracks)),
        ..style
    }
}
fn holds(style: Style) -> Style {
    Style {
        position: Position::Relative,
        ..style
    }
}
fn stands(justify_self: AlignItems, align_self: AlignItems) -> Tracks {
    Tracks {
        justify_self: Some(justify_self),
        align_self: Some(align_self),
        ..Tracks::default()
    }
}

#[test]
fn a_box_without_a_place_stands_in_the_line_and_at_the_edge_it_would_begin_at() {
    use AlignItems as A;
    for (justify, align, reversed, want) in [
        (A::Start, A::Start, false, [0.0, 0.0]),
        (A::Center, A::Center, false, [20.0, -5.0]),
        (A::End, A::End, false, [40.0, -10.0]),
        (A::Start, A::Start, true, [40.0, 0.0]),
        (A::Left, A::Stretch, true, [0.0, 0.0]),
    ] {
        let mut p = Page::new(block());
        let mut outer = holds(sized(60.0, 40.0));
        outer.mode.reversed = reversed;
        let outer = p.add(p.root, outer);
        let a = p.add(outer, placed(stands(justify, align), sized(20.0, 10.0)));
        assert_eq!(p.at(a), [want[0], want[1], 20.0, 10.0], "{justify:?}");
    }
}
#[test]
fn sides_that_leave_less_than_nothing_leave_the_place_where_things_begin() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, holds(sized(20.0, 20.0)));
    let a = p.add(
        outer,
        Style {
            position: Position::Absolute,
            inset: [Len::Px(18.0); 4],
            margin: [Len::Auto; 4],
            ..sized(12.0, 12.0)
        },
    );
    assert_eq!(p.at(a), [18.0, 12.0, 12.0, 12.0]);
}
#[test]
fn a_box_with_a_shape_fills_the_side_it_is_told_to_fill() {
    use AlignItems as A;
    for (justify, align, want) in [
        (A::Start, A::Stretch, [5.0, 30.0, 30.0]),
        // It is higher than all there is, so it begins where that does and not
        // where the room between its sides begins.
        (A::Stretch, A::Start, [0.0, 50.0, 50.0]),
        (A::Stretch, A::Stretch, [5.0, 50.0, 30.0]),
        (A::Start, A::Start, [5.0, 0.0, 0.0]),
    ] {
        let mut p = Page::new(block());
        let outer = p.add(p.root, holds(sized(60.0, 40.0)));
        let style = Style {
            inset: [Len::Px(5.0); 4],
            ratio: Some((1.0, false)),
            ..block()
        };
        let a = p.add(outer, placed(stands(justify, align), style));
        assert_eq!(p.at(a), [5.0, want[0], want[1], want[2]], "{justify:?}");
    }
}
#[test]
fn what_is_as_high_as_a_placed_box_and_has_a_shape_makes_that_as_wide() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, holds(sized(80.0, 40.0)));
    let a = p.add(
        outer,
        Style {
            position: Position::Absolute,
            inset: [Len::ZERO, Len::Auto, Len::ZERO, Len::ZERO],
            ..block()
        },
    );
    let inner = Style {
        size: [Len::Auto, Len::Part(1.0)],
        ratio: Some((1.0, false)),
        ..block()
    };
    p.add(a, inner);
    assert_eq!(p.at(a), [0.0, 0.0, 40.0, 40.0]);
    // It hears of it when there is more room.
    p.flow.set_look(outer, Look::new(holds(sized(80.0, 50.0))));
    assert_eq!(p.at(a), [0.0, 0.0, 50.0, 50.0]);
}
#[test]
fn cells_go_where_their_row_and_its_group_are_moved_to() {
    let part = |display, left: f32| Style {
        display,
        position: Position::Relative,
        inset: [Len::Auto, Len::Auto, Len::Auto, Len::Px(left)],
        ..block()
    };
    let mut p = Page::new(block());
    let t = p.add(p.root, part(Display::Table, 0.0));
    let title = p.add(t, part(Display::Caption, 7.0));
    p.text(title, "a");
    let group = p.add(t, part(Display::RowGroup, 1.0));
    let row = p.add(group, part(Display::Row, 2.0));
    let cell = p.add(row, part(Display::Cell, 4.0));
    p.text(cell, "a");
    let lefts = [title, group, row, cell].map(|id| p.at(id)[0]);
    assert_eq!(lefts, [7.0, 1.0, 3.0, 7.0]);
}
#[test]
fn what_is_too_high_for_a_cell_goes_out_at_both_ends_if_it_is_said_not_to_care() {
    for (is_unsafe, top) in [(true, -10.0), (false, 0.0)] {
        let part = |display| Style { display, ..block() };
        let row = Style {
            size: [Len::Auto, Len::Px(20.0)],
            ..part(Display::Row)
        };
        let mut p = Page::new(block());
        let t = p.add(p.root, part(Display::Table));
        let first = p.add(t, row.clone());
        p.add(
            t,
            Style {
                folded: true,
                ..row
            },
        );
        let tracks = Tracks {
            safe: Safe {
                content_unsafe: is_unsafe,
                ..Safe::default()
            },
            ..Tracks::default()
        };
        let cell = p.add(
            first,
            Style {
                vertical_align: VerticalAlign::Middle,
                tracks: Some(Rc::new(tracks)),
                ..part(Display::Cell)
            },
        );
        p.flow.set_spans(cell, [1, 2]);
        let inner = p.add(cell, sized(10.0, 40.0));
        assert_eq!(p.at(cell)[3], 20.0);
        assert_eq!(p.at(inner)[1], top);
    }
}
#[test]
fn contents_without_a_say_in_the_size_of_a_box_are_put_in_its_middle_all_the_same() {
    let mut p = Page::new(block());
    let tracks = Tracks {
        align_content: Some(AlignContent::Center),
        ..Tracks::default()
    };
    let outer = p.add(
        p.root,
        Style {
            ignores_contents: [true; 2],
            tracks: Some(Rc::new(tracks)),
            ..sized(50.0, 40.0)
        },
    );
    let inner = p.add(outer, sized(10.0, 10.0));
    assert_eq!(p.at(inner)[1], 15.0);
}
#[test]
fn a_block_goes_out_where_its_line_begins_only_if_it_is_said_not_to_care() {
    for (is_unsafe, left) in [(true, -10.0), (false, 0.0)] {
        let mut p = Page::new(block());
        let outer = p.add(p.root, sized(40.0, 40.0));
        let mut tracks = stands(AlignItems::End, AlignItems::Start);
        tracks.safe.own_unsafe[0] = is_unsafe;
        let style = Style {
            tracks: Some(Rc::new(tracks)),
            ..sized(50.0, 10.0)
        };
        let a = p.add(outer, style);
        assert_eq!(p.at(a)[0], left);
    }
}
#[test]
fn a_block_whose_lines_go_the_other_way_fills_the_line_if_it_is_told_to() {
    for (side, wide) in [(AlignItems::Stretch, 40.0), (AlignItems::Start, 10.0)] {
        let mut p = Page::new(block());
        let outer = p.add(p.root, sized(40.0, 40.0));
        let mut style = Style {
            tracks: Some(Rc::new(stands(side, side))),
            ..block()
        };
        style.mode.vertical = true;
        let a = p.add(outer, style);
        p.add(a, sized(10.0, 10.0));
        assert_eq!(p.at(a)[2], wide, "{side:?}");
    }
}
/// A block whose lines go down.
fn upright_lines(size: [Len; 2]) -> Style {
    let mut style = Style { size, ..block() };
    style.mode.vertical = true;
    style
}
#[test]
fn shares_of_a_length_that_nobody_knows_are_of_the_window() {
    let mut p = Page::new(block());
    let a = p.add(p.root, upright_lines([Len::Auto, Len::Part(0.5)]));
    let inner = p.add(a, sized(10.0, 10.0));
    assert_eq!(p.at(a), [0.0, 0.0, 10.0, 50.0]);
    assert_eq!(p.at(inner), [0.0, 0.0, 10.0, 10.0]);
}
#[test]
fn a_least_height_makes_room_for_lines_that_go_down() {
    for (least, high) in [(0.0, 20.0), (40.0, 40.0), (400.0, 50.0)] {
        let mut p = Page::new(block());
        let mut outer = block();
        outer.min[1] = Len::Px(least);
        outer.max[1] = Len::Px(20.0);
        let outer = p.add(p.root, outer);
        let a = p.add(outer, upright_lines([Len::Auto; 2]));
        p.text(a, "aa aa");
        // It takes the room there is, which is the least height where that is
        // more than the largest, and no more than its five letters in one line.
        assert_eq!(p.at(a)[3], high, "{least}");
    }
}
#[test]
fn a_box_between_lines_of_two_ways_is_as_large_as_both_say() {
    let mut p = Page::new(block());
    let a = p.add(p.root, upright_lines([Len::Px(30.0), Len::Auto]));
    let inner = p.add(a, block());
    p.text(inner, "aa aa aa");
    // Its lines are thirty long, so there are three of them, one below the
    // other, and what is around has to be as high as they are.
    assert_eq!(p.at(inner)[3], 30.0);
    assert_eq!(p.at(a), [0.0, 0.0, 30.0, 30.0]);
}
#[test]
fn a_box_placed_in_words_with_a_block_among_them_goes_from_their_first_line_to_their_last() {
    let mut p = Page::new(block());
    p.text(p.root, "aa ");
    let span = p.add(p.root, holds(along()));
    p.text(span, "b");
    p.add(span, sized(10.0, 20.0));
    let mut style = placed(Tracks::default(), block());
    style.inset = [Len::ZERO; 4];
    let a = p.add(span, style);
    p.text(span, "cccccc");
    assert_eq!(p.at(a), [30.0, 0.0, 30.0, 40.0]);
}
