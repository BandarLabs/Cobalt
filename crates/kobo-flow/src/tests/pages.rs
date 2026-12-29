use super::*;

/// Three columns of 100 by 100, side by side.
fn set() -> Page {
    Page::new(Style {
        columns: Some((Some(3), None)),
        gap: [Len::ZERO; 2],
        fills: true,
        ..sized(300.0, 100.0)
    })
}
fn high(h: f32) -> Style {
    Style {
        size: [Len::Auto, Len::Px(h)],
        ..block()
    }
}
/// One that is never divided.
fn whole(h: f32) -> Style {
    Style {
        ignores_contents: [true; 2],
        ..high(h)
    }
}
fn corner(p: &mut Page, id: Id) -> [f32; 2] {
    let [x, y, _, _] = p.at(id);
    [x, y]
}
fn line_corners(p: &mut Page, id: Id) -> Vec<[f32; 2]> {
    p.lines(id).iter().map(|l| [l[0], l[1]]).collect()
}

#[test]
fn a_break_to_be_avoided_before_a_box_moves_up_to_an_earlier_place() {
    let mut p = set();
    let first = p.add(p.root, whole(40.0));
    let second = p.add(p.root, whole(40.0));
    let third = p.add(
        p.root,
        Style {
            avoid_column_before: true,
            ..whole(40.0)
        },
    );
    assert_eq!(corner(&mut p, first), [0.0, 0.0]);
    assert_eq!(corner(&mut p, second), [100.0, 0.0]);
    assert_eq!(corner(&mut p, third), [100.0, 40.0]);
}

#[test]
fn a_break_to_be_avoided_after_a_box_takes_it_along() {
    let mut p = set();
    p.add(p.root, whole(40.0));
    let second = p.add(
        p.root,
        Style {
            avoid_column_after: true,
            ..whole(40.0)
        },
    );
    let third = p.add(p.root, whole(40.0));
    assert_eq!(corner(&mut p, second), [100.0, 0.0]);
    assert_eq!(corner(&mut p, third), [100.0, 40.0]);
}

#[test]
fn a_box_that_is_to_stay_together_goes_to_the_next_column_as_one() {
    let mut p = set();
    p.add(p.root, whole(60.0));
    let outer = p.add(
        p.root,
        Style {
            unbroken: true,
            ..block()
        },
    );
    let one = p.add(outer, whole(30.0));
    let two = p.add(outer, whole(30.0));
    assert_eq!(p.at(outer), [100.0, 0.0, 100.0, 60.0]);
    assert_eq!(corner(&mut p, one), [100.0, 0.0]);
    assert_eq!(corner(&mut p, two), [100.0, 30.0]);
}

#[test]
fn a_break_asked_for_at_the_end_of_a_column_leaves_none_empty() {
    let mut p = set();
    p.add(p.root, high(100.0));
    let next = p.add(
        p.root,
        Style {
            column_breaks: [true, false],
            ..high(40.0)
        },
    );
    assert_eq!(corner(&mut p, next), [100.0, 0.0]);
}

#[test]
fn a_margin_that_reaches_the_end_of_a_column_is_cut_off_there() {
    let mut p = set();
    p.add(p.root, high(80.0));
    let next = p.add(
        p.root,
        Style {
            margin: [Len::Px(40.0), Len::ZERO, Len::ZERO, Len::ZERO],
            ..high(30.0)
        },
    );
    assert_eq!(corner(&mut p, next), [100.0, 0.0]);
}

#[test]
fn what_reaches_out_of_a_box_goes_on_beside_what_comes_after_it() {
    let mut p = set();
    let outer = p.add(p.root, high(40.0));
    let long = p.add(outer, high(160.0));
    let next = p.add(p.root, high(20.0));
    assert_eq!(corner(&mut p, next), [0.0, 40.0]);
    assert_eq!(
        p.flow.column_pieces(long),
        [[0.0, 0.0, 100.0], [100.0, 0.0, 60.0]]
    );
}

#[test]
fn a_last_line_is_not_left_alone_in_the_next_column() {
    let mut p = set();
    p.add(p.root, high(70.0));
    let text = p.text(p.root, "aaaaaaaaaa bbbbbbbbbb cccccccccc dddddddddd");
    assert_eq!(
        line_corners(&mut p, text),
        [[0.0, 70.0], [0.0, 80.0], [100.0, 0.0], [100.0, 10.0]]
    );
}

#[test]
fn a_first_line_is_not_left_alone_at_the_end_of_a_column() {
    let mut p = set();
    p.add(p.root, high(90.0));
    let text = p.text(p.root, "aaaaaaaaaa bbbbbbbbbb cccccccccc");
    assert_eq!(
        line_corners(&mut p, text),
        [[100.0, 0.0], [100.0, 10.0], [100.0, 20.0]]
    );
}

#[test]
fn a_float_without_room_goes_on_alone() {
    let mut p = set();
    p.add(p.root, high(80.0));
    let float = p.add(
        p.root,
        Style {
            float: Float::Left,
            ignores_contents: [true; 2],
            ..sized(40.0, 40.0)
        },
    );
    let next = p.add(p.root, high(10.0));
    assert_eq!(corner(&mut p, float), [100.0, 0.0]);
    assert_eq!(corner(&mut p, next), [0.0, 80.0]);
}

#[test]
fn what_a_box_cuts_off_takes_no_more_columns() {
    let mut p = set();
    let outer = p.add(
        p.root,
        Style {
            overflow: [Overflow::Clip; 2],
            ..high(50.0)
        },
    );
    let long = p.add(outer, high(250.0));
    let next = p.add(p.root, high(20.0));
    assert_eq!(corner(&mut p, next), [0.0, 50.0]);
    assert!(p.flow.column_pieces(long).is_empty());
}

#[test]
fn the_first_thing_in_a_box_that_ends_in_time_stays_with_it() {
    let mut p = set();
    p.add(p.root, high(60.0));
    let outer = p.add(p.root, high(30.0));
    let large = p.add(outer, whole(60.0));
    let next = p.add(p.root, high(10.0));
    assert_eq!(corner(&mut p, large), [0.0, 60.0]);
    assert_eq!(corner(&mut p, next), [0.0, 90.0]);
}

#[test]
fn what_is_in_a_placed_box_breaks_with_the_columns_it_is_in() {
    let mut p = set();
    let holder = p.add(
        p.root,
        Style {
            position: Position::Relative,
            ..high(100.0)
        },
    );
    let placed = p.add(
        holder,
        Style {
            position: Position::Absolute,
            inset: [Len::ZERO, Len::Auto, Len::Auto, Len::ZERO],
            size: [Len::Px(50.0), Len::Auto],
            ..block()
        },
    );
    let one = p.add(placed, whole(60.0));
    let two = p.add(placed, whole(60.0));
    assert_eq!(p.at(placed), [0.0, 0.0, 50.0, 160.0]);
    assert_eq!(corner(&mut p, one), [0.0, 0.0]);
    assert_eq!(corner(&mut p, two), [100.0, 0.0]);
}

#[test]
fn a_set_finds_its_breaks_anew_when_a_box_in_it_changes() {
    let mut p = set();
    let first = p.add(p.root, whole(80.0));
    let next = p.add(p.root, whole(40.0));
    assert_eq!(corner(&mut p, next), [100.0, 0.0]);
    p.flow.set_look(first, Look::new(whole(30.0)));
    assert_eq!(corner(&mut p, next), [0.0, 30.0]);
}
