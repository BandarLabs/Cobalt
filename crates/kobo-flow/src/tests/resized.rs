//! Sizes that are worked out from those that the layout finds.

use super::*;

/// So many times the size, and a share of what is known, and pixels.
fn by(p: &mut Page, times: f32, share: f32, more: f32) -> Option<u32> {
    let f = move |size: f32, whole: f32| size * times + whole * share + more;
    Some(p.flow.resizing(Rc::new(f)))
}
fn resized(which: Which, axis: usize, by: Option<u32>) -> Style {
    let mut s = block();
    s.resizes(which, axis, by);
    s
}

#[test]
fn a_block_is_as_high_as_its_style_makes_of_its_contents() {
    let mut p = Page::new(block());
    let twice = by(&mut p, 2.0, 0.0, 3.0);
    let a = p.add(p.root, resized(Which::Own, 1, twice));
    let first = p.add(a, sized(10.0, 20.0));
    let share = p.add(
        a,
        Style {
            size: [Len::Px(10.0), Len::Part(0.5)],
            ..block()
        },
    );
    let b = p.add(p.root, sized(5.0, 5.0));
    assert_eq!(p.at(a), [0.0, 0.0, 100.0, 43.0]);
    assert_eq!(p.at(first)[3], 20.0);
    // The height still comes from what is in it, so nothing is a share of it.
    assert_eq!(p.at(share)[3], 0.0);
    assert_eq!(p.at(b)[1], 43.0);
}
#[test]
fn a_block_that_its_style_makes_smaller_keeps_the_margins_in_it() {
    let mut p = Page::new(block());
    let half = by(&mut p, 0.5, 0.0, 0.0);
    let mut s = resized(Which::Own, 1, half);
    s.padding = [Len::Px(4.0); 4];
    let a = p.add(p.root, s.clone());
    p.add(a, sized(10.0, 20.0));
    // The edges are no part of the size, unless the style says so.
    assert_eq!(p.at(a)[3], 18.0);
    s.border_box = true;
    p.flow.set_look(a, Look::new(s));
    assert_eq!(p.at(a)[3], 14.0);
}
#[test]
fn a_width_by_the_contents_counts_as_it_is_made_for_what_is_around_it() {
    let mut p = Page::new(block());
    let more = by(&mut p, 1.0, 0.1, 5.0);
    let mut s = resized(Which::Own, 0, more);
    s.size[0] = Len::MaxContent;
    let mut around = block();
    around.float = Float::Left;
    let around = p.add(p.root, around);
    let a = p.add(around, s);
    p.text(a, "abc");
    // Of the room that the float has there is no share before it is known.
    assert_eq!(p.at(around)[2], 35.0);
    assert_eq!(p.at(a)[2], 38.5);
}
#[test]
fn limits_go_by_the_contents_as_their_styles_have_it() {
    let mut p = Page::new(block());
    let twice = by(&mut p, 2.0, 0.0, 0.0);
    let half = by(&mut p, 0.5, 0.0, 0.0);
    let mut least = resized(Which::Least, 1, twice);
    least.min[1] = Len::MinContent;
    let a = p.add(p.root, least);
    p.add(a, sized(10.0, 20.0));
    let mut most = resized(Which::Most, 1, half);
    most.max[1] = Len::MinContent;
    let b = p.add(p.root, most);
    p.add(b, sized(10.0, 20.0));
    assert_eq!([p.at(a)[3], p.at(b)[3]], [40.0, 10.0]);
}
#[test]
fn an_item_begins_with_what_its_basis_makes_of_it() {
    let mut p = Page::new(block());
    let twice = by(&mut p, 2.0, 0.0, 0.0);
    let mut row = block();
    row.display = Display::Flex;
    let row = p.add(p.root, row);
    let a = p.add(row, resized(Which::Basis, 0, twice));
    p.text(a, "ab");
    let b = p.add(row, resized(Which::Own, 1, twice));
    p.text(b, "ab");
    assert_eq!(p.at(a)[2], 40.0);
    // It asks for 20 of the row, and makes the same of what it is stretched to.
    assert_eq!(p.at(row)[3], 20.0);
    assert_eq!(p.at(b)[3], 40.0);
}
#[test]
fn boxes_with_items_are_as_high_as_their_styles_make_of_them() {
    let mut p = Page::new(block());
    let twice = by(&mut p, 2.0, 0.0, 0.0);
    for display in [Display::Flex, Display::Grid, Display::Table] {
        let mut s = resized(Which::Own, 1, twice);
        s.display = display;
        let a = p.add(p.root, s);
        let inner = p.add(a, sized(10.0, 20.0));
        assert_eq!(p.at(a)[3], 40.0, "{display:?}");
        assert_eq!(p.at(inner)[3], 20.0, "{display:?}");
    }
}
#[test]
fn a_picture_keeps_its_shape_where_its_style_makes_it_wider() {
    let mut p = Page::new(block());
    let twice = by(&mut p, 2.0, 0.0, 0.0);
    let kind = Kind::Replaced(Natural {
        size: [Some(20.0), Some(10.0)],
        ratio: Some(2.0),
        is_field: false,
    });
    let a = p.put(p.root, kind, resized(Which::Own, 0, twice));
    assert_eq!(p.at(a)[2..], [40.0, 20.0]);
}
