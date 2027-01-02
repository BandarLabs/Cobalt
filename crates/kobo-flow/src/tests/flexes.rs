use super::*;
use crate::style::Safe;
use crate::Natural;

fn flex(tracks: Tracks) -> Style {
    Style {
        display: Display::Flex,
        tracks: Some(Rc::new(tracks)),
        ..block()
    }
}
fn item(grow: f32, shrink: f32, basis: Len) -> Style {
    Style {
        tracks: Some(Rc::new(Tracks {
            grow,
            shrink,
            basis,
            ..Tracks::default()
        })),
        ..block()
    }
}
/// A page of a flexible box with these in it.
fn page(look: Style, items: &[Style]) -> (Page, Id, Vec<Id>) {
    let mut p = Page::new(block());
    let f = p.add(p.root, look);
    let all = items.iter().map(|s| p.add(f, s.clone())).collect();
    (p, f, all)
}
fn all(p: &mut Page, ids: &[Id]) -> Vec<[f32; 4]> {
    ids.iter().map(|&i| p.at(i)).collect()
}

#[test]
fn a_gap_stays_where_an_automatic_margin_takes_the_rest() {
    let mut last = sized(20.0, 10.0);
    last.margin[3] = Len::Auto;
    let mut look = flex(Tracks::default());
    look.gap = [Len::Px(5.0); 2];
    // The second is as wide as what the gaps leave.
    let mut wide = sized(0.0, 10.0);
    wide.size[0] = Len::Auto;
    wide.tracks = item(1.0, 1.0, Len::Px(0.0)).tracks;
    let (mut p, _, k) = page(look.clone(), &[sized(20.0, 10.0), last.clone()]);
    assert_eq!(
        all(&mut p, &k),
        [[0.0, 0.0, 20.0, 10.0], [80.0, 0.0, 20.0, 10.0]]
    );
    let (mut p, _, k) = page(look, &[sized(20.0, 10.0), wide, last]);
    assert_eq!(p.at(k[1]), [25.0, 0.0, 50.0, 10.0]);
    assert_eq!(p.at(k[2]), [80.0, 0.0, 20.0, 10.0]);
}

#[test]
fn items_do_not_shrink_under_their_longest_word_unless_told_to() {
    let mut narrow = item(0.0, 1.0, Len::Px(80.0));
    let (mut p, _, k) = page(flex(Tracks::default()), &[narrow.clone(), narrow.clone()]);
    p.text(k[0], "abcdef gh");
    assert_eq!(p.at(k[0]), [0.0, 0.0, 60.0, 20.0]);
    assert_eq!(p.at(k[1]), [60.0, 0.0, 40.0, 20.0]);
    narrow.min[0] = Len::ZERO;
    let (mut p, _, k) = page(flex(Tracks::default()), &[narrow.clone(), narrow]);
    p.text(k[0], "abcdef gh");
    assert_eq!(p.at(k[0]), [0.0, 0.0, 50.0, 20.0]);
}

#[test]
fn a_flexible_box_in_a_column_is_no_wider_than_the_column() {
    let column = flex(Tracks {
        direction: FlexDirection::Column,
        ..Tracks::default()
    });
    let (mut p, f, k) = page(column, &[flex(Tracks::default())]);
    let text = p.add(k[0], block());
    p.text(text, "abc def ghi jkl");
    assert_eq!(p.at(k[0]), [0.0, 0.0, 100.0, 20.0]);
    assert_eq!(p.at(f), [0.0, 0.0, 100.0, 20.0]);
}

#[test]
fn lines_share_the_height_that_is_left_and_may_go_up_the_page() {
    let look = |wrap, align_content| {
        let mut s = flex(Tracks {
            wrap,
            align_content,
            ..Tracks::default()
        });
        s.size[1] = Len::Px(60.0);
        s
    };
    let three = [sized(60.0, 10.0), sized(60.0, 10.0), sized(40.0, 20.0)];
    let tops = |wrap, content| {
        let (mut p, _, k) = page(look(wrap, content), &three);
        all(&mut p, &k).iter().map(|r| r[1]).collect::<Vec<_>>()
    };
    // Lines of 10 and 20 leave 30, half of it for each.
    assert_eq!(tops(FlexWrap::Wrap, None), [0.0, 25.0, 25.0]);
    assert_eq!(
        tops(FlexWrap::Wrap, Some(AlignContent::SpaceBetween)),
        [0.0, 40.0, 40.0]
    );
    // Upward each stands at the lower edge of its line.
    assert_eq!(
        tops(FlexWrap::WrapReverse, Some(AlignContent::FlexStart)),
        [50.0, 40.0, 30.0]
    );
    assert_eq!(
        tops(FlexWrap::WrapReverse, Some(AlignContent::Start)),
        [20.0, 10.0, 0.0]
    );
}

#[test]
fn what_does_not_fit_sticks_out_at_the_end_and_not_on_both_sides() {
    let rigid = |w: f32| Style {
        tracks: item(0.0, 0.0, Len::Auto).tracks,
        ..sized(w, 10.0)
    };
    let look = |justify_content| {
        flex(Tracks {
            justify_content: Some(justify_content),
            ..Tracks::default()
        })
    };
    let first = |c| {
        let (mut p, _, k) = page(look(c), &[rigid(80.0), rigid(60.0)]);
        p.at(k[0])[0]
    };
    assert_eq!(first(AlignContent::SpaceAround), 0.0);
    assert_eq!(first(AlignContent::SpaceBetween), 0.0);
    // Asked for by name, it is in the middle all the same.
    assert_eq!(first(AlignContent::Center), -20.0);
    assert_eq!(first(AlignContent::FlexEnd), -40.0);
}

#[test]
fn a_row_asks_for_no_more_than_its_items_may_take() {
    // One item starts at 30 and may not grow, whatever is in it.
    let mut p = Page::new(block());
    let f = p.add(
        p.root,
        Style {
            float: Float::Left,
            ..flex(Tracks::default())
        },
    );
    let a = p.add(f, item(0.0, 1.0, Len::Px(30.0)));
    p.text(a, "ab cd ef");
    let b = p.add(f, sized(10.0, 10.0));
    assert_eq!(p.at(f), [0.0, 0.0, 40.0, 30.0]);
    assert_eq!(p.at(b), [30.0, 0.0, 10.0, 10.0]);
}

#[test]
fn an_item_with_a_shape_is_not_made_narrower_than_its_height_asks_for() {
    let mut p = Page::new(flex(Tracks::default()));
    let mut look = sized(0.0, 40.0);
    look.size[0] = Len::Auto;
    look.ratio = Some((1.0, false));
    let a = p.add(p.root, look.clone());
    let b = p.add(p.root, sized(90.0, 10.0));
    assert_eq!(p.at(a)[2], 40.0);
    assert_eq!(p.at(b)[2], 60.0);
    look.min[0] = Len::Px(0.0);
    p.flow.set_look(a, Look::new(look));
    assert!(p.at(a)[2] < 35.0);
}

/// A picture of 200 by 100 that is held to these sizes.
fn picture(most: [Len; 2]) -> (Kind, Style) {
    let natural = Natural {
        size: [Some(200.0), Some(100.0)],
        ratio: Some(2.0),
        is_field: false,
    };
    (
        Kind::Replaced(natural),
        Style {
            max: most,
            ..block()
        },
    )
}

#[test]
fn a_picture_held_to_the_width_of_a_column_keeps_its_shape() {
    let mut p = Page::new(block());
    let look = flex(Tracks {
        direction: FlexDirection::Column,
        align_items: Some(AlignItems::Center),
        ..Tracks::default()
    });
    let f = p.add(p.root, look);
    let (kind, held) = picture([Len::Part(1.0), Len::Auto]);
    let a = p.put(f, kind, held);
    assert_eq!(p.at(a), [0.0, 0.0, 100.0, 50.0]);
    assert_eq!(p.at(f), [0.0, 0.0, 100.0, 50.0]);
}

#[test]
fn a_box_around_a_picture_is_as_wide_as_the_limit_on_its_height_leaves_it() {
    for display in [Display::Block, Display::Flex, Display::Grid] {
        let mut p = Page::new(block());
        let float = Style {
            float: Float::Left,
            display,
            ..block()
        };
        let float = p.add(p.root, float);
        let (kind, mut held) = picture([Len::Part(1.0), Len::Px(20.0)]);
        // An item is stretched otherwise, and then its height is that of the row.
        held.tracks = Some(Rc::new(Tracks {
            align_self: Some(AlignItems::Start),
            justify_self: Some(AlignItems::Start),
            ..Tracks::default()
        }));
        let a = p.put(float, kind, held);
        assert_eq!(p.at(float), [0.0, 0.0, 40.0, 20.0], "{display:?}");
        assert_eq!(p.at(a), [0.0, 0.0, 40.0, 20.0], "{display:?}");
    }
}

#[test]
fn items_stand_on_their_last_lines_at_the_end_of_the_row() {
    let mut look = flex(Tracks {
        align_items: Some(AlignItems::LastBaseline),
        ..Tracks::default()
    });
    look.size[1] = Len::Px(50.0);
    let (mut p, _, k) = page(look, &[block(), block()]);
    p.text(k[0], "aa");
    p.text(k[1], "aaaaaa bbbbbb");
    let tops: Vec<f32> = all(&mut p, &k).iter().map(|a| a[1]).collect();
    assert_eq!(tops, [40.0, 30.0]);
}

#[test]
fn safe_alignment_falls_back_only_on_overflow() {
    for (safe, offset) in [(false, -10.0), (true, 0.0)] {
        let mut look = flex(Tracks {
            align_items: Some(AlignItems::Center),
            justify_content: Some(AlignContent::Center),
            safe: Safe {
                items: [safe; 2],
                content: [safe; 2],
                ..Safe::default()
            },
            ..Tracks::default()
        });
        look.size = [Len::Px(30.0); 2];
        let mut child = sized(50.0, 50.0);
        child.tracks = item(0.0, 0.0, Len::Auto).tracks;
        let (mut p, _, kids) = page(look.clone(), &[child]);
        assert_eq!(p.at(kids[0]), [offset, offset, 50.0, 50.0]);
        let (mut p, _, kids) = page(look, &[sized(10.0, 10.0)]);
        assert_eq!(p.at(kids[0]), [10.0; 4]);
    }
}

#[test]
fn a_column_wraps_at_the_preferred_height() {
    let mut look = flex(Tracks {
        direction: FlexDirection::Column,
        wrap: FlexWrap::Wrap,
        ..Tracks::default()
    });
    look.ratio = Some((1.0, false));
    let (mut p, parent, kids) = page(look, &[sized(50.0, 100.0), sized(50.0, 100.0)]);
    assert_eq!(p.at(parent)[3], 100.0);
    assert_eq!(p.at(kids[1]), [50.0, 0.0, 50.0, 100.0]);
}

#[test]
fn align_last_baseline_uses_the_final_line() {
    let look = flex(Tracks {
        align_items: Some(AlignItems::LastBaseline),
        ..Tracks::default()
    });
    let (mut p, _, kids) = page(look, &[block(), block()]);
    p.text(kids[0], "a");
    p.text(kids[1], "b");
    p.put(kids[1], Kind::Break, along());
    p.text(kids[1], "c");
    assert_eq!(p.at(kids[1])[3], 20.0);
    assert_eq!(p.at(kids[0])[1], 10.0);
}

#[test]
fn a_limit_that_is_all_the_room_across_is_as_large_as_the_line() {
    let mut look = flex(Tracks {
        wrap: FlexWrap::Wrap,
        ..Tracks::default()
    });
    look.size[1] = Len::Px(50.0);
    let mut low = sized(10.0, 0.0);
    low.min[1] = Len::Stretch;
    let mut high = sized(10.0, 200.0);
    high.max[1] = Len::Stretch;
    let (mut p, _, k) = page(look, &[low, high, sized(10.0, 60.0)]);
    assert_eq!(p.at(k[0]), [0.0, 0.0, 10.0, 60.0]);
    assert_eq!(p.at(k[1]), [10.0, 0.0, 10.0, 60.0]);
}

#[test]
fn an_item_of_a_column_is_as_high_at_least_as_its_text_is_at_that_width() {
    let look = flex(Tracks {
        direction: FlexDirection::Column,
        ..Tracks::default()
    });
    let mut low = block();
    low.size[1] = Len::ZERO;
    low.min[1] = Len::FitContent;
    let (mut p, _, k) = page(look, &[low]);
    p.text(k[0], "aaaaaa bbbbbb");
    assert_eq!(p.at(k[0]), [0.0, 0.0, 100.0, 20.0]);
}

#[test]
fn lines_that_are_to_be_alike_share_the_items_evenly() {
    let row = |balances: bool| {
        let look = flex(Tracks {
            wrap: FlexWrap::Wrap,
            balances,
            ..Tracks::default()
        });
        let items = [30.0; 4].map(|w| sized(w, 10.0));
        let (mut p, _, k) = page(look, &items);
        all(&mut p, &k).iter().map(|a| a[1]).collect::<Vec<_>>()
    };
    assert_eq!(row(false), [0.0, 0.0, 0.0, 10.0]);
    assert_eq!(row(true), [0.0, 0.0, 10.0, 10.0]);
}

#[test]
fn items_that_were_only_asked_for_their_size_take_little_room() {
    let (mut p, _, k) = page(flex(Tracks::default()), &vec![block(); 50]);
    for &i in &k {
        p.text(i, "a");
    }
    p.at(k[0]);
    let nodes = k.iter().map(|&i| p.flow.node(i));
    assert!(nodes.clone().any(|n| n.asked.is_some()));
    assert!(nodes.clone().all(|n| n.rare.is_none()));
}

#[test]
fn a_row_centers_in_the_space_from_its_aspect_ratio() {
    let mut look = flex(Tracks {
        align_items: Some(AlignItems::Center),
        ..Tracks::default()
    });
    look.ratio = Some((1.0, false));
    let (mut p, parent, kids) = page(look.clone(), &[sized(10.0, 10.0)]);
    assert_eq!(p.at(parent)[3], 100.0);
    assert_eq!(p.at(kids[0]), [0.0, 45.0, 10.0, 10.0]);

    // The content can still require more space than the preferred height.
    let (mut p, parent, kids) = page(look, &[sized(10.0, 10.0), sized(10.0, 120.0)]);
    assert_eq!(p.at(parent)[3], 120.0);
    assert_eq!(p.at(kids[0])[1], 55.0);
}

#[test]
fn the_height_from_a_rows_ratio_is_limited_before_stretching() {
    let mut look = flex(Tracks::default());
    look.ratio = Some((1.0, false));
    look.max[1] = Len::Px(70.0);
    let (mut p, parent, kids) = page(look, &[block()]);
    assert_eq!(p.at(parent)[3], 70.0);
    assert_eq!(p.at(kids[0])[3], 70.0);
}

#[test]
fn wrapped_rows_share_the_height_from_the_ratio() {
    let mut look = flex(Tracks {
        wrap: FlexWrap::Wrap,
        align_items: Some(AlignItems::Center),
        ..Tracks::default()
    });
    look.ratio = Some((1.0, false));
    let (mut p, parent, kids) = page(look, &[sized(60.0, 10.0), sized(60.0, 10.0)]);
    assert_eq!(p.at(parent)[3], 100.0);
    assert_eq!(p.at(kids[0])[1], 20.0);
    assert_eq!(p.at(kids[1])[1], 70.0);
}

#[test]
fn relative_percentages_use_only_definite_dimensions_of_the_flex_box() {
    for direction in [FlexDirection::Row, FlexDirection::Column] {
        let mut look = flex(Tracks {
            direction,
            ..Tracks::default()
        });
        let mut child = sized(60.0, 40.0);
        child.position = Position::Relative;
        child.inset[0] = Len::Part(0.5);
        child.inset[3] = Len::Part(0.2);
        for (h, y) in [(Len::Auto, 0.0), (Len::Px(100.0), 50.0)] {
            look.size[1] = h;
            let (mut p, _, kids) = page(look.clone(), std::slice::from_ref(&child));
            assert_eq!(p.at(kids[0]), [20.0, y, 60.0, 40.0]);
        }
    }
}

#[test]
fn a_ratio_gives_relative_offsets_a_height_but_a_minimum_alone_does_not() {
    let mut child = sized(60.0, 40.0);
    child.position = Position::Relative;
    child.inset[0] = Len::Part(0.5);
    for (ratio, min, y) in [
        (None, Len::Px(100.0), 0.0),
        (Some((1.0, false)), Len::Auto, 50.0),
        (Some((1.0, false)), Len::Px(0.0), 50.0),
    ] {
        let mut look = flex(Tracks::default());
        look.ratio = ratio;
        look.min[1] = min;
        let (mut p, parent, kids) = page(look, std::slice::from_ref(&child));
        assert_eq!(p.at(parent)[3], 100.0);
        assert_eq!(p.at(kids[0])[1], y);
    }
}

#[test]
fn a_square_rows_automatic_minimum_uses_content_before_alignment() {
    for (height, expected) in [(10.0, 100.0), (60.0, 120.0)] {
        let mut p = Page::new(block());
        let mut row = flex(Tracks {
            align_items: Some(AlignItems::Center),
            ..Tracks::default()
        });
        row.ratio = Some((1.0, false));
        let twice = p.flow.resizing(Rc::new(|size, _| size * 2.0));
        row.resizes(Which::Least, 1, Some(twice));
        let parent = p.add(p.root, row);
        let child = p.add(parent, sized(10.0, height));
        assert_eq!(p.at(parent)[3], expected);
        assert_eq!(p.at(child)[1], (expected - height) / 2.0);
    }
}

#[test]
fn a_growing_item_in_a_column_keeps_the_height_given_by_the_ratio() {
    let mut p = Page::new(block());
    let mut column = flex(Tracks {
        direction: FlexDirection::Column,
        ..Tracks::default()
    });
    column.ratio = Some((1.0, false));
    column.min[1] = Len::Px(0.0);
    let parent = p.add(p.root, column);
    let growing = p.add(
        parent,
        flex(Tracks {
            grow: 1.0,
            ..Tracks::default()
        }),
    );
    let mut child = sized(10.0, 10.0);
    child.position = Position::Relative;
    child.inset[0] = Len::Part(0.5);
    let child = p.add(growing, child);
    assert_eq!(p.at(growing)[3], 100.0);
    assert_eq!(p.at(child)[1], 50.0);
}
