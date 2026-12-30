//! Boxes that show only some of their lines.

use super::*;

fn ends(lines: Option<u16>, fits: bool) -> Option<Rc<Clamp>> {
    Some(Rc::new(Clamp {
        lines,
        fits,
        mark: Some("+".into()),
        ..Clamp::default()
    }))
}
fn short(lines: u16) -> Style {
    Style {
        clamp: ends(Some(lines), false),
        ..block()
    }
}

#[test]
fn a_block_ends_after_so_many_lines_with_a_mark_that_has_room() {
    let mut p = Page::new(block());
    let b = p.add(p.root, short(2));
    let t = p.text(b, "aaaa bbbbb cccc ddddd eeee");
    // Ten letters go on a line, and the mark takes the place of a word.
    assert_eq!(p.at(b), [0.0, 0.0, 100.0, 20.0]);
    assert_eq!(p.flow.place(t).fragments.len(), 2);
    let m = p.flow.end_mark(b).expect("a mark");
    assert_eq!((m.at, m.width), ([40.0, 18.0], 10.0));
}
#[test]
fn nothing_ends_where_there_are_no_more_lines_than_are_shown() {
    let mut p = Page::new(block());
    let b = p.add(p.root, short(2));
    p.text(b, "aaa bbb ccc ddd");
    assert_eq!(p.at(b)[3], 20.0);
    assert!(p.flow.end_mark(b).is_none());
}
#[test]
fn boxes_after_the_last_line_are_hidden_until_more_lines_are_shown() {
    let mut p = Page::new(block());
    let b = p.add(p.root, short(1));
    let first = p.add(b, block());
    p.text(first, "a");
    let second = p.add(b, block());
    p.text(second, "b");
    assert_eq!(p.at(b)[3], 10.0);
    assert!(p.flow.is_hidden(second) && !p.flow.is_hidden(first));
    assert!(p.flow.end_mark(first).is_some());
    p.flow.set_look(b, Look::new(short(2)));
    assert_eq!(p.at(b)[3], 20.0);
    assert!(!p.flow.is_hidden(second));
    assert!(p.flow.end_mark(first).is_none());
}
#[test]
fn a_block_that_goes_on_after_the_last_line_ends_there_with_its_padding() {
    let mut p = Page::new(block());
    let b = p.add(p.root, short(1));
    let inner = p.add(
        b,
        Style {
            padding: [Len::Px(5.0); 4],
            ..block()
        },
    );
    p.text(inner, "aaa bbb ccc ddd eee fff");
    assert_eq!(p.at(inner)[3], 20.0);
    assert_eq!(p.at(b)[3], 20.0);
}
#[test]
fn a_block_shows_as_many_lines_as_it_has_room_for() {
    let mut p = Page::new(block());
    let b = p.add(
        p.root,
        Style {
            clamp: ends(None, true),
            max: [Len::Auto, Len::Px(35.0)],
            ..block()
        },
    );
    p.text(b, "aaaaaa bbbbbb cccccc dddddd eeeeee");
    assert_eq!(p.at(b)[3], 30.0);
    assert!(p.flow.end_mark(b).is_some());
}
#[test]
fn lines_in_a_box_that_keeps_to_itself_are_not_counted() {
    let mut p = Page::new(block());
    let b = p.add(p.root, short(1));
    let own = p.add(
        b,
        Style {
            display: Display::FlowRoot,
            ..block()
        },
    );
    p.text(own, "aaaaaa bbbbbb cccccc");
    p.text(b, "dddddd eeeeee");
    assert_eq!(p.at(b)[3], 40.0);
}
