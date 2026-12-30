//! Margins beside floats, and what is taken out of lines or cut off them.

use super::*;

fn float(w: f32, h: f32) -> Style {
    Style {
        float: Float::Left,
        ..sized(w, h)
    }
}
fn below(margin: f32) -> Style {
    Style {
        clear: Clear {
            left: true,
            right: true,
        },
        margin: [Len::Px(margin), Len::ZERO, Len::ZERO, Len::ZERO],
        ..block()
    }
}

#[test]
fn the_margin_of_what_goes_below_a_float_does_not_move_the_float() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, block());
    let side = p.add(outer, float(60.0, 10.0));
    let lower = p.add(outer, below(14.0));
    p.text(lower, "a");
    assert_eq!(p.at(side), [0.0, 0.0, 60.0, 10.0]);
    assert_eq!(p.at(lower)[1], 10.0);
    // Beside the float it goes out through what is around both.
    let mut look = below(14.0);
    look.clear = Clear::default();
    p.flow.set_look(lower, Look::new(look));
    assert_eq!(p.at(outer)[1], 14.0);
    assert_eq!(p.at(side)[1], 14.0);
}

#[test]
fn margins_of_an_empty_box_below_a_float_stay_in_what_is_around_it() {
    let mut p = Page::new(block());
    let mut look = block();
    look.margin[2] = Len::Px(5.0);
    let outer = p.add(p.root, look);
    p.add(outer, float(60.0, 10.0));
    let mut look = below(4.0);
    look.margin[2] = Len::Px(12.0);
    p.add(outer, look);
    let next = p.add(p.root, sized(10.0, 10.0));
    // Its own twelve end eight further down than where it stands.
    assert_eq!(p.at(outer), [0.0, 0.0, 100.0, 18.0]);
    assert_eq!(p.at(next)[1], 23.0);
}

#[test]
fn a_box_taken_out_of_a_line_would_stand_where_the_line_has_come_to() {
    let mut p = Page::new(Style {
        align: TextAlign::Center,
        ..block()
    });
    p.text(p.root, "aa ");
    let mut look = sized(1.0, 1.0);
    look.position = Position::Absolute;
    look.was_inline = true;
    let out = p.add(p.root, look.clone());
    // The space goes at the end of the line.
    assert_eq!(p.at(out)[..2], [60.0, 0.0]);
    look.was_inline = false;
    p.flow.set_look(out, Look::new(look));
    assert_eq!(p.at(out)[..2], [0.0, 10.0], "a block begins a line");
}

#[test]
fn a_block_may_begin_and_end_with_the_letters_of_its_lines() {
    let mut p = Page::new(block());
    let mut look = block();
    look.line_height = Some(30.0);
    look.trim = [Some(Edge::Letters), Some(Edge::Line)];
    let b = p.add(p.root, look);
    let t = p.text(b, "a");
    // Ten of the letter in thirty: ten above, and two below its line.
    assert_eq!(p.at(b), [0.0, 0.0, 100.0, 8.0]);
    assert_eq!(p.lines(t)[0][1], 0.0);
}

#[test]
fn the_margin_of_the_last_box_goes_out_unless_a_least_height_goes_past_it() {
    let mut p = Page::new(block());
    let mut look = block();
    look.min[1] = Len::Px(1.0);
    let outer = p.add(p.root, look.clone());
    let mut last = sized(10.0, 10.0);
    last.margin[2] = Len::Px(12.0);
    p.add(outer, last);
    let next = p.add(p.root, sized(10.0, 10.0));
    assert_eq!(p.at(outer)[3], 10.0);
    assert_eq!(p.at(next)[1], 22.0);
    look.min[1] = Len::Px(20.0);
    p.flow.set_look(outer, Look::new(look.clone()));
    assert_eq!(p.at(next)[1], 20.0, "the margin ends within the box");
    look.min[1] = Len::Auto;
    look.max[1] = Len::Px(5.0);
    p.flow.set_look(outer, Look::new(look));
    assert_eq!(p.at(next)[1], 5.0);
}

#[test]
fn an_inline_box_parted_by_a_block_has_a_part_on_the_lines_before_and_after() {
    let mut p = Page::new(block());
    p.text(p.root, "a");
    let long = p.add(p.root, along());
    p.add(long, sized(20.0, 30.0));
    p.text(p.root, "b");
    p.flow.lay_out();
    let parts = p.flow.line_boxes(long);
    let places: Vec<_> = parts.iter().map(|r| [r[0], r[1], r[2]]).collect();
    assert_eq!(
        places,
        [[10.0, 0.0, 0.0], [0.0, 10.0, 100.0], [0.0, 40.0, 0.0]]
    );
}

#[test]
fn others_stand_on_the_lower_margin_of_a_block_that_scrolls() {
    let stands = |change: &dyn Fn(&mut Style)| {
        let mut p = Page::new(block());
        p.text(p.root, "a");
        let mut look = block();
        look.display = Display::InlineBlock;
        let small = p.add(p.root, look);
        let mut look = block();
        look.margin[2] = Len::Px(4.0);
        change(&mut look);
        let inner = p.add(small, look);
        p.text(inner, "b");
        p.flow.lay_out();
        (p.at(small)[1], p.at(p.root)[3])
    };
    let plain = stands(&|_| {});
    let hidden = stands(&|l| l.overflow = [Overflow::Hidden; 2]);
    let alone = stands(&|l| (l.apart, l.display) = (true, Display::FlowRoot));
    assert_eq!(plain, (0.0, 14.0));
    // Below the line there is room for the lower parts of the letter beside it.
    assert_eq!(hidden, (0.0, 16.0));
    assert_eq!(alone, hidden);
}

#[test]
fn shares_in_the_edges_of_a_narrow_block_are_of_the_lines_around_it() {
    let mut p = Page::new(block());
    let mut s = block();
    s.size[0] = Len::Px(40.0);
    s.padding = [Len::Part(0.1); 4];
    let outer = p.add(p.root, s);
    let mut s = block();
    s.margin[0] = Len::Part(0.5);
    let inner = p.add(outer, s);
    p.text(inner, "a");
    // Ten on each side, and half of forty above what is within.
    assert_eq!(p.at(outer), [0.0, 0.0, 60.0, 50.0]);
    assert_eq!(p.at(inner), [10.0, 30.0, 40.0, 10.0]);
    // The margin goes out through a block without edges just the same.
    let mut p = Page::new(block());
    let mut s = block();
    s.size[0] = Len::Px(40.0);
    let outer = p.add(p.root, s);
    let mut s = block();
    s.margin[0] = Len::Part(0.5);
    let inner = p.add(outer, s);
    p.text(inner, "a");
    assert_eq!(p.at(inner)[1], 20.0);
}

#[test]
fn a_box_placed_by_hand_that_is_too_large_for_its_room_stays_within_that_of_the_box_around_it() {
    let stands = |high: f32, is_unsafe: bool| {
        let mut p = Page::new(block());
        let mut around = sized(100.0, 100.0);
        around.position = Position::Relative;
        let around = p.add(p.root, around);
        let mut s = sized(10.0, high);
        s.position = Position::Absolute;
        s.inset = [Len::Px(20.0), Len::Auto, Len::Px(10.0), Len::ZERO];
        let mut t = Tracks {
            align_self: Some(AlignItems::Center),
            ..Tracks::default()
        };
        t.safe.own_unsafe[1] = is_unsafe;
        s.tracks = Some(Rc::new(t));
        let k = p.add(around, s);
        p.at(k)[1]
    };
    assert_eq!(stands(20.0, false), 45.0);
    assert_eq!(stands(80.0, false), 15.0);
    assert_eq!(stands(95.0, false), 5.0);
    assert_eq!(stands(120.0, false), 0.0);
    assert_eq!(stands(120.0, true), -5.0);
}

#[test]
fn items_below_each_other_stand_on_a_line_that_runs_down_the_page() {
    let mut p = Page::new(block());
    let mut s = block();
    s.display = Display::Flex;
    s.tracks = Some(Rc::new(Tracks {
        direction: FlexDirection::Column,
        align_items: Some(AlignItems::Baseline),
        ..Tracks::default()
    }));
    let f = p.add(p.root, s);
    let a = p.add(f, sized(10.0, 10.0));
    let mut s = sized(10.0, 10.0);
    s.margin[3] = Len::Px(7.0);
    let b = p.add(f, s);
    assert_eq!((p.at(a)[0], p.at(b)[0]), (7.0, 7.0));
}

fn trims(ends: [bool; 2]) -> Style {
    Style {
        trims: ends,
        ..block()
    }
}
fn with_margins(high: f32, above: f32, below: f32) -> Style {
    Style {
        margin: [Len::Px(above), Len::ZERO, Len::Px(below), Len::ZERO],
        ..sized(50.0, high)
    }
}

#[test]
fn a_box_that_trims_lets_go_of_the_margins_at_its_ends_and_keeps_those_between() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, trims([true, true]));
    let a = p.add(outer, with_margins(10.0, 7.0, 5.0));
    let b = p.add(outer, with_margins(10.0, 3.0, 9.0));
    let next = p.add(p.root, with_margins(10.0, 0.0, 0.0));
    assert_eq!(p.at(a)[1], 0.0);
    assert_eq!(p.at(b)[1], 15.0);
    assert_eq!(p.at(next)[1], 25.0);
    assert_eq!(p.flow.trimmed_margin(a, 0), Some(7.0));
    assert_eq!(p.flow.trimmed_margin(b, 0), None);
    // One that comes after it is the last from then on.
    let c = p.add(outer, with_margins(10.0, 0.0, 4.0));
    assert_eq!(p.at(c)[1], 34.0);
    assert_eq!(p.at(next)[1], 44.0);
    p.flow.set_look(outer, Look::new(block()));
    assert_eq!(p.at(a)[1], 7.0);
    assert_eq!(p.at(next)[1], 55.0);
}

#[test]
fn boxes_without_room_at_the_end_of_one_that_trims_stand_right_after_what_is_before() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, trims([false, true]));
    let a = p.add(outer, with_margins(10.0, 0.0, 40.0));
    let mut empty = with_margins(0.0, 50.0, 30.0);
    empty.size[1] = Len::Auto;
    let b = p.add(outer, empty.clone());
    let c = p.add(b, empty);
    let next = p.add(p.root, with_margins(10.0, 0.0, 0.0));
    for id in [a, b, c, next] {
        assert_eq!(p.at(id)[1], if id == a { 0.0 } else { 10.0 });
    }
}

#[test]
fn margins_are_trimmed_through_boxes_along_lines_and_up_to_an_edge() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, trims([true, true]));
    let span = p.add(outer, along());
    let a = p.add(span, with_margins(10.0, 30.0, 30.0));
    let mut framed = block();
    framed.border = [2.0; 4];
    framed.margin = [Len::Px(6.0); 4];
    let framed = p.add(outer, framed);
    let within = p.add(framed, with_margins(10.0, 8.0, 8.0));
    assert_eq!(p.at(a)[1], 0.0);
    // The margin inside of the last border stays.
    assert_eq!(p.at(framed), [6.0, 40.0, 88.0, 30.0]);
    assert_eq!(p.at(within)[1], 50.0);
    assert_eq!(p.at(outer)[3], 70.0);
}
fn closed(look: Style) -> Style {
    Style {
        overflow: [Overflow::Hidden; 2],
        ..look
    }
}

#[test]
fn a_closed_box_goes_down_until_all_of_its_height_fits_beside_the_floats() {
    let mut p = Page::new(block());
    p.add(p.root, float(30.0, 20.0));
    let mut look = float(60.0, 20.0);
    look.clear.left = true;
    p.add(p.root, look);
    let high = p.add(p.root, closed(sized(50.0, 30.0)));
    assert_eq!(p.at(high), [0.0, 40.0, 50.0, 30.0]);
    // One without a width is as narrow as the longer float leaves it.
    let look = Style {
        size: [Len::Auto, Len::Px(30.0)],
        ..block()
    };
    p.flow.set_look(high, Look::new(closed(look)));
    assert_eq!(p.at(high), [60.0, 0.0, 40.0, 30.0]);
}

#[test]
fn the_margins_of_a_closed_box_may_lie_under_a_float() {
    let mut p = Page::new(block());
    p.add(p.root, float(50.0, 20.0));
    let mut look = closed(sized(50.0, 20.0));
    look.margin = [Len::ZERO, Len::Px(5.0), Len::ZERO, Len::Px(20.0)];
    let beside = p.add(p.root, look);
    assert_eq!(p.at(beside), [50.0, 0.0, 50.0, 20.0]);
}

#[test]
fn a_closed_box_that_goes_below_a_float_leaves_its_margin_behind() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, block());
    let side = p.add(outer, float(100.0, 20.0));
    let mut look = closed(sized(100.0, 10.0));
    look.margin[0] = Len::Px(300.0);
    let lower = p.add(outer, look);
    assert_eq!(p.at(side)[1], 0.0);
    assert_eq!(p.at(lower)[1], 20.0);
    assert_eq!(p.at(outer), [0.0, 0.0, 100.0, 30.0]);
}

#[test]
fn a_float_without_a_width_keeps_nothing_away_from_the_side() {
    let mut p = Page::new(block());
    p.add(p.root, float(50.0, 10.0));
    p.add(p.root, float(0.0, 40.0));
    p.add(p.root, sized(10.0, 20.0));
    let lower = p.add(p.root, closed(sized(60.0, 10.0)));
    assert_eq!(p.at(lower)[..2], [0.0, 20.0]);
}

#[test]
fn a_large_margin_of_an_empty_box_below_a_float_leaves_room_for_the_float() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, block());
    p.add(outer, float(60.0, 10.0));
    p.add(outer, below(200.0));
    let next = p.add(p.root, sized(10.0, 10.0));
    assert_eq!(p.at(outer), [0.0, 0.0, 100.0, 10.0]);
    assert_eq!(p.at(next)[1], 10.0);
}

#[test]
fn margins_touch_through_an_empty_box_with_a_share_of_no_height() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, closed(block()));
    let gap = |i: usize| {
        let mut look = block();
        look.margin[i] = Len::Px(30.0);
        look
    };
    p.add(outer, gap(2));
    let mut look = block();
    look.size[1] = Len::Part(0.3);
    p.add(outer, look);
    p.add(outer, gap(0));
    assert_eq!(p.at(outer)[3], 30.0);
}

#[test]
fn the_side_that_moves_a_box_is_chosen_by_what_it_is_in() {
    let mut p = Page::new(block());
    let mut look = sized(10.0, 10.0);
    look.position = Position::Relative;
    look.inset = [Len::Auto, Len::Px(5.0), Len::Auto, Len::Px(5.0)];
    look.mode.reversed = true;
    let moved = p.add(p.root, look);
    assert_eq!(p.at(moved)[0], 5.0);
}

#[test]
fn a_box_taken_out_of_a_moved_line_part_would_stand_where_that_has_gone() {
    let mut p = Page::new(block());
    let mut look = Style {
        position: Position::Relative,
        ..Style::default()
    };
    look.inset[3] = Len::Px(20.0);
    let part = p.add(p.root, look);
    let mut look = sized(1.0, 1.0);
    look.position = Position::Absolute;
    look.was_inline = true;
    let out = p.add(part, look);
    p.text(part, "a");
    assert_eq!(p.at(out)[0], 20.0);
}

#[test]
fn a_root_placed_by_hand_is_measured_from_the_window() {
    let mut look = sized(30.0, 20.0);
    look.position = Position::Absolute;
    look.inset = [Len::Px(7.0), Len::Px(5.0), Len::Auto, Len::Auto];
    let mut p = Page::new(look);
    assert_eq!(p.at(p.root), [65.0, 7.0, 30.0, 20.0]);
}

#[test]
fn a_margin_of_less_than_nothing_keeps_the_last_word_on_the_line() {
    let mut p = Page::new(block());
    let part = |end: f32| {
        // A line is as high as the largest letters of the parts on it call for,
        // so this one has letters as large as those in it.
        let mut look = along();
        look.margin[1] = Len::Px(end);
        look
    };
    let inner = p.add(p.root, part(-20.0));
    let t = p.text(inner, "aaaaaaa aaaa");
    assert_eq!(p.at(p.root)[3], 10.0);
    p.flow.set_look(inner, Look::new(part(0.0)));
    assert_eq!(p.at(p.root)[3], 20.0);
    assert_eq!(p.lines(t).len(), 2);
}
