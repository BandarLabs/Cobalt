//! What lines begin and end with.

use super::*;

/// A block so wide with one text in it. Each letter is 10 wide.
fn page(wide: f32, look: Style, text: &str) -> (Page, Id) {
    let look = Style {
        size: [Len::Px(wide), Len::Auto],
        ..look
    };
    let mut p = Page::new(look.clone());
    let inner = look.anonymous(Display::Inline);
    let text = p.put(p.root, Kind::Text(text.into()), inner);
    (p, text)
}
fn starts(p: &mut Page, id: Id) -> Vec<f32> {
    p.lines(id).iter().map(|l| l[0]).collect()
}

#[test]
fn each_paragraph_goes_its_own_way_where_the_page_leaves_it_to_the_text() {
    let look = Style {
        bidi: Bidi::Plaintext,
        space: Space {
            collapse: false,
            keep_breaks: true,
            wrap: false,
            ..Space::default()
        },
        ..block()
    };
    let (mut p, text) = page(100.0, look, "ab\n\u{5d0}\u{5d1}\nab");
    let at = starts(&mut p, text);
    assert_eq!((at.first(), at.last()), (Some(&0.0), Some(&0.0)));
    assert!(at.contains(&80.0), "{at:?}");
}
#[test]
fn a_hanging_indent_is_for_all_lines_but_the_first() {
    let look = |hangs| Style {
        indent: Len::Px(10.0),
        indent_hangs: hangs,
        ..block()
    };
    let (mut p, text) = page(40.0, look(false), "aa bb cc");
    assert_eq!(starts(&mut p, text), [10.0, 0.0, 0.0]);
    let (mut p, text) = page(40.0, look(true), "aa bb cc");
    assert_eq!(starts(&mut p, text), [0.0, 10.0, 10.0]);
}
#[test]
fn white_space_that_is_kept_stands_beyond_the_end_of_a_line() {
    let look = Style {
        align: TextAlign::Right,
        space: Space {
            collapse: false,
            keep_breaks: true,
            wrap: true,
            ..Space::default()
        },
        ..block()
    };
    let (mut p, text) = page(50.0, look, "aa   bbbb");
    let lines = p.lines(text);
    assert_eq!(lines[0][0], 30.0);
    assert_eq!(p.flow.place(text).fragments[0].hangs, 30.0);
}
#[test]
fn a_wide_blank_at_the_end_does_not_move_the_words() {
    let look = Style {
        align: TextAlign::Right,
        ..block()
    };
    let (mut p, text) = page(50.0, look, "\u{3042}\u{3042}\u{3000}");
    assert_eq!(p.lines(text)[0][0], 30.0);
}
#[test]
fn balanced_lines_beside_a_float_go_by_the_room_each_of_them_has() {
    let mut p = Page::new(Style {
        size: [Len::Px(100.0), Len::Auto],
        ends: Ends::Balanced,
        ..block()
    });
    p.add(
        p.root,
        Style {
            float: Float::Left,
            ..sized(50.0, 10.0)
        },
    );
    let look = Style {
        ends: Ends::Balanced,
        ..along()
    };
    let text = p.put(p.root, Kind::Text("aa bb cc dd ee".into()), look);
    let lines = p.lines(text);
    assert_eq!(lines.len(), 2);
    assert!(lines[0][0] >= 50.0 && lines[1][0] == 0.0);
}
#[test]
fn a_box_within_a_line_may_end_at_the_edges_of_its_letters() {
    let mut p = Page::new(block());
    let look = Style {
        trim: [Some(Edge::Letters), Some(Edge::Line)],
        ..along()
    };
    let inner = p.add(p.root, look);
    p.text(inner, "ab");
    let all = p.lines(inner);
    // What hangs below the line that letters stand on is two of ten.
    assert_eq!((all[0][1], all[0][3]), (0.0, 8.0));
}
