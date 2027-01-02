use super::*;

const AUTO: Track = Track::AUTO;
fn px(x: f32) -> Track {
    Track {
        least: Len::Px(x),
        most: Most::Is(Len::Px(x)),
    }
}
fn part(p: f32) -> Track {
    Track {
        least: Len::Auto,
        most: Most::Part(p),
    }
}
fn list(tracks: &[Track]) -> List {
    List {
        tracks: tracks.to_vec(),
        names: vec![Vec::new(); tracks.len() + 1],
    }
}
fn template(tracks: &[Track]) -> Template {
    Template {
        before: list(tracks),
        ..Template::default()
    }
}
fn columns(tracks: &[Track]) -> Tracks {
    Tracks {
        columns: template(tracks),
        ..Tracks::default()
    }
}
fn grid(tracks: Tracks) -> Style {
    Style {
        display: Display::Grid,
        tracks: Some(Rc::new(tracks)),
        ..block()
    }
}
fn item(column: [Spot; 2], row: [Spot; 2]) -> Style {
    Style {
        tracks: Some(Rc::new(Tracks {
            column,
            row,
            ..Tracks::default()
        })),
        ..block()
    }
}
/// A page of a grid with these texts in it, each in a block.
fn page(look: Style, texts: &[&str]) -> (Page, Id, Vec<Id>) {
    let mut p = Page::new(block());
    let g = p.add(p.root, look);
    let mut all = Vec::new();
    for t in texts {
        let k = p.add(g, block());
        p.text(k, t);
        all.push(k);
    }
    (p, g, all)
}
fn widths(p: &mut Page, all: &[Id]) -> Vec<f32> {
    all.iter().map(|&k| p.at(k)[2]).collect()
}

#[test]
fn a_grid_keeps_its_tracks() {
    let mut p = Page::new(block());
    let g = p.add(p.root, grid(columns(&[px(20.0), part(1.0)])));
    let all: Vec<Id> = (0..3).map(|_| p.add(g, sized(5.0, 10.0))).collect();
    assert_eq!(p.at(all[1]), [20.0, 0.0, 5.0, 10.0]);
    assert_eq!(p.at(all[2]), [0.0, 10.0, 5.0, 10.0]);
    assert_eq!(p.at(g)[3], 20.0);
}

#[test]
fn columns_as_large_as_their_contents_take_no_more_than_those_want() {
    let (mut p, _, all) = page(
        grid(columns(&[AUTO, AUTO, part(1.0)])),
        &["a b", "a bcd", "x"],
    );
    assert_eq!(widths(&mut p, &all), [30.0, 50.0, 20.0]);
    // With too little room they get their words first, and then share alike.
    let (mut p, _, all) = page(grid(columns(&[AUTO, AUTO])), &["aa bb cc", "aaaa b c"]);
    assert_eq!(widths(&mut p, &all), [40.0, 60.0]);
    // What is left when all have what they want is shared as well.
    let (mut p, _, all) = page(grid(columns(&[AUTO, AUTO])), &["a", "bbb"]);
    assert_eq!(widths(&mut p, &all), [40.0, 60.0]);
}

#[test]
fn parts_are_no_smaller_than_the_words_in_them() {
    let (mut p, _, all) = page(grid(columns(&[part(1.0), part(1.0)])), &["aaaaaaa", "b"]);
    assert_eq!(widths(&mut p, &all), [70.0, 30.0]);
    let zero = Track {
        least: Len::ZERO,
        most: Most::Part(1.0),
    };
    let (mut p, _, all) = page(grid(columns(&[zero, zero])), &["aaaaaaa", "b"]);
    assert_eq!(widths(&mut p, &all), [50.0, 50.0]);
}

#[test]
fn an_item_over_two_columns_makes_those_grow_that_go_by_their_contents() {
    let mut look = columns(&[px(20.0), AUTO, part(1.0)]);
    look.justify_content = Some(AlignContent::Start);
    let (mut p, g, _) = page(grid(look), &[]);
    let wide = p.add(
        g,
        item([Spot::Line(1), Spot::Span(2)], [Spot::Auto, Spot::Auto]),
    );
    p.text(wide, "aaaaaaaa");
    let below = p.add(
        g,
        item([Spot::Line(2), Spot::Auto], [Spot::Line(2), Spot::Auto]),
    );
    p.text(below, "b");
    assert_eq!(p.at(wide), [0.0, 0.0, 80.0, 10.0]);
    assert_eq!(p.at(below), [20.0, 10.0, 60.0, 10.0]);
}

#[test]
fn an_item_over_a_part_of_what_is_left_leaves_the_others_as_they_are() {
    let (mut p, g, all) = page(grid(columns(&[AUTO, AUTO, part(1.0)])), &["a", "bb"]);
    let wide = p.add(
        g,
        item([Spot::Line(1), Spot::Span(3)], [Spot::Auto, Spot::Auto]),
    );
    p.text(wide, "aaaa bbbb cccc");
    assert_eq!(widths(&mut p, &all), [10.0, 20.0]);
    assert_eq!(p.at(wide), [0.0, 10.0, 100.0, 20.0]);
}

#[test]
fn tracks_come_as_often_as_there_is_room_and_empty_ones_may_go() {
    let again = |fits| Tracks {
        columns: Template {
            again: Some(Again {
                list: list(&[Track {
                    least: Len::Px(20.0),
                    most: Most::Part(1.0),
                }]),
                fits,
            }),
            ..Template::default()
        },
        ..Tracks::default()
    };
    let gap = |t: Tracks| Style {
        gap: [Len::Px(5.0), Len::Px(5.0)],
        ..grid(t)
    };
    let (mut p, _, all) = page(gap(again(false)), &["a", "b"]);
    assert_eq!(widths(&mut p, &all), [21.25, 21.25]);
    let (mut p, _, all) = page(gap(again(true)), &["a", "b"]);
    assert_eq!(widths(&mut p, &all), [47.5, 47.5]);
}

#[test]
fn items_stand_in_areas_and_at_lines_by_name_and_number() {
    let mut look = columns(&[px(10.0), px(20.0), px(30.0)]);
    look.areas = vec![Area {
        name: "main".into(),
        rows: [1, 2],
        columns: [1, 3],
    }];
    look.columns.before.names[1] = vec!["mid".into()];
    let main = || Spot::Named("main".into(), None);
    let (mut p, g, _) = page(grid(look), &[]);
    let a = p.add(g, item([main(), main()], [main(), main()]));
    p.text(a, "a");
    let b = p.add(
        g,
        item(
            [Spot::Named("mid".into(), None), Spot::Auto],
            [Spot::Line(1), Spot::Auto],
        ),
    );
    p.text(b, "b");
    let c = p.add(
        g,
        item([Spot::Line(-1), Spot::Span(3)], [Spot::Line(3), Spot::Auto]),
    );
    p.text(c, "c");
    assert_eq!(p.at(a), [10.0, 10.0, 50.0, 10.0]);
    assert_eq!(p.at(b), [10.0, 0.0, 20.0, 10.0]);
    // From the last line on, there is only what is added.
    assert_eq!(p.at(c)[0], 60.0);
}

#[test]
fn items_fill_what_is_free_and_go_back_only_if_they_may() {
    let three = |dense| Tracks {
        dense,
        ..columns(&[px(10.0), px(10.0), px(10.0)])
    };
    for (dense, want) in [(false, [20.0, 10.0]), (true, [20.0, 0.0])] {
        let (mut p, g, _) = page(grid(three(dense)), &[]);
        let two = || item([Spot::Span(2), Spot::Auto], [Spot::Auto, Spot::Auto]);
        for look in [two(), two()] {
            let k = p.add(g, look);
            p.text(k, "a");
        }
        let small = p.add(g, block());
        p.text(small, "b");
        let at = p.at(small);
        assert_eq!([at[0], at[1]], want, "dense: {dense}");
    }
}

#[test]
fn rows_go_by_their_items_and_share_what_a_known_height_leaves() {
    let look = Style {
        size: [Len::Auto, Len::Px(60.0)],
        ..grid(columns(&[px(50.0), px(50.0)]))
    };
    let (mut p, _, all) = page(look, &["a", "b b b b b b", "c"]);
    assert_eq!(p.at(all[0]), [0.0, 0.0, 50.0, 35.0]);
    assert_eq!(p.at(all[2]), [0.0, 35.0, 50.0, 25.0]);
}

#[test]
fn items_stand_where_they_are_put_in_their_area() {
    let mut look = columns(&[px(50.0), px(50.0)]);
    look.align_items = Some(AlignItems::Center);
    look.justify_items = Some(AlignItems::End);
    let (mut p, _, all) = page(grid(look), &["a", "b b b b b b"]);
    assert_eq!(p.at(all[0]), [40.0, 5.0, 10.0, 10.0]);
    assert_eq!(p.at(all[1]), [50.0, 0.0, 50.0, 20.0]);
}

#[test]
fn items_on_one_line_of_text_make_their_row_as_high_as_that_takes() {
    let mut look = columns(&[px(50.0), px(50.0)]);
    look.align_items = Some(AlignItems::Baseline);
    let (mut p, g, _) = page(grid(look), &[]);
    let low = p.add(
        g,
        Style {
            padding: [Len::Px(12.0), Len::ZERO, Len::ZERO, Len::ZERO],
            ..block()
        },
    );
    p.text(low, "a");
    let high = p.add(
        g,
        Style {
            padding: [Len::ZERO, Len::ZERO, Len::Px(20.0), Len::ZERO],
            ..block()
        },
    );
    p.text(high, "b");
    assert_eq!(p.at(low)[1], 0.0);
    assert_eq!(p.at(high)[1], 12.0);
    assert_eq!(p.at(g)[3], 42.0);
}

#[test]
fn a_grid_in_a_grid_has_the_columns_of_the_one_around_it() {
    let (mut p, g, _) = page(
        Style {
            gap: [Len::ZERO, Len::Px(10.0)],
            ..grid(columns(&[AUTO, part(1.0)]))
        },
        &[],
    );
    let follows = || {
        let mut t = Tracks {
            column: [Spot::Line(1), Spot::Line(-1)],
            ..Tracks::default()
        };
        t.columns.follows = true;
        Style {
            padding: [Len::ZERO, Len::ZERO, Len::ZERO, Len::Px(5.0)],
            ..grid(t)
        }
    };
    let mut cells = Vec::new();
    for words in [["a", "x"], ["bbb", "y"]] {
        let row = p.add(g, follows());
        for w in words {
            let k = p.add(row, block());
            p.text(k, w);
            cells.push(k);
        }
    }
    // The longest word of both and the padding before it.
    assert_eq!(p.at(cells[0]), [5.0, 0.0, 30.0, 10.0]);
    assert_eq!(p.at(cells[1]), [45.0, 0.0, 55.0, 10.0]);
    assert_eq!(p.at(cells[2]), [5.0, 10.0, 30.0, 10.0]);
    assert_eq!(p.at(cells[3]), [45.0, 10.0, 55.0, 10.0]);
}

#[test]
fn rows_of_a_grid_in_a_grid_are_as_high_as_those_beside_them() {
    let mut look = columns(&[px(50.0), px(50.0)]);
    look.rows = template(&[AUTO, AUTO]);
    let (mut p, g, _) = page(grid(look), &[]);
    let mut cells = Vec::new();
    for words in [["a a a a a a", "x"], ["b", "y y y y y y"]] {
        let mut t = Tracks {
            row: [Spot::Span(2), Spot::Auto],
            ..Tracks::default()
        };
        t.rows.follows = true;
        let card = p.add(g, grid(t));
        for w in words {
            let k = p.add(card, block());
            p.text(k, w);
            cells.push(k);
        }
    }
    assert_eq!(p.at(cells[1]), [0.0, 20.0, 50.0, 20.0]);
    assert_eq!(p.at(cells[2]), [50.0, 0.0, 50.0, 20.0]);
    assert_eq!(p.at(cells[3]), [50.0, 20.0, 50.0, 20.0]);
}

#[test]
fn lines_down_the_page_in_grids_in_grids_know_the_height_of_their_row_at_once() {
    let mut narrow = grid(Tracks::default());
    narrow.size[0] = Len::MinContent;
    let (mut p, g, _) = page(narrow, &[]);
    let mut outer = Tracks::default();
    outer.columns.follows = true;
    outer.rows = template(&[px(10.0)]);
    let mut inner = Tracks::default();
    inner.columns.follows = true;
    inner.rows.follows = true;
    let outer = p.add(g, grid(outer));
    let inner = p.add(outer, grid(inner));
    let mut down = block();
    down.mode.vertical = true;
    let k = p.add(inner, down);
    p.text(k, "a b c");
    // One letter fits in the row, so there are three lines beside each other.
    assert_eq!(p.at(g)[2], 30.0);
    // Nor is it otherwise once all has been laid out before.
    p.flow.forget();
    assert_eq!(p.at(g)[2], 30.0);
}

#[test]
fn a_box_placed_by_hand_is_measured_from_the_area_it_names() {
    let look = Style {
        position: Position::Relative,
        ..grid(columns(&[px(20.0), px(30.0)]))
    };
    let (mut p, g, _) = page(look, &["a", "b"]);
    let over = p.add(
        g,
        Style {
            position: Position::Absolute,
            inset: [Len::ZERO; 4],
            ..item([Spot::Line(2), Spot::Auto], [Spot::Auto, Spot::Auto])
        },
    );
    assert_eq!(p.at(over), [20.0, 0.0, 80.0, 10.0]);
}

/// Lines from top to bottom that follow each other to the left or the right.
fn down(from_right: bool) -> Mode {
    Mode {
        vertical: true,
        from_right,
        reversed: false,
    }
}
fn aligned(style: Style, side: AlignItems) -> Style {
    let mut t = style.tracks.as_deref().cloned().unwrap_or_default();
    t.align_self = Some(side);
    Style {
        tracks: Some(Rc::new(t)),
        ..style
    }
}

#[test]
fn an_item_stands_at_its_own_start_or_that_of_the_grid_as_it_asks_for() {
    let mut look = columns(&[px(100.0)]);
    look.rows = template(&[px(50.0)]);
    let mut own = sized(20.0, 10.0);
    own.mode.reversed = true;
    let at = |side: AlignItems, is_safe: bool, wide: f32| {
        let mut s = own.clone();
        s.size[0] = Len::Px(wide);
        let mut t = Tracks {
            justify_self: Some(side),
            ..Tracks::default()
        };
        t.safe.own[0] = is_safe;
        s.tracks = Some(Rc::new(t));
        let mut p = Page::new(block());
        let g = p.add(p.root, grid(look.clone()));
        let k = p.add(g, s);
        p.at(k)[0]
    };
    assert_eq!(at(AlignItems::Start, false, 20.0), 0.0);
    assert_eq!(at(AlignItems::SelfStart, false, 20.0), 80.0);
    assert_eq!(at(AlignItems::SelfEnd, false, 20.0), 0.0);
    assert_eq!(at(AlignItems::Right, false, 20.0), 80.0);
    // One that is too wide goes out on both sides, unless it is to be safe.
    assert_eq!(at(AlignItems::Center, false, 140.0), -20.0);
    assert_eq!(at(AlignItems::Center, true, 140.0), 0.0);
}

#[test]
fn items_of_a_row_stand_on_their_last_lines_as_well_as_on_their_first() {
    for (side, tops) in [
        (AlignItems::Baseline, [0.0, 0.0]),
        (AlignItems::LastBaseline, [10.0, 0.0]),
    ] {
        let mut look = columns(&[px(50.0), px(50.0)]);
        look.align_items = Some(side);
        let (mut p, _, all) = page(grid(look), &["a", "aaaa bbbb"]);
        assert_eq!(all.iter().map(|&k| p.at(k)[1]).collect::<Vec<_>>(), tops);
    }
}

#[test]
fn items_of_a_column_of_lines_that_run_down_stand_on_the_middle_of_their_letters() {
    for from_right in [false, true] {
        let mut look = columns(&[px(50.0), px(50.0)]);
        look.align_items = Some(AlignItems::Baseline);
        let mut look = grid(look);
        look.mode = down(from_right);
        look.size[0] = Len::Px(60.0);
        let mut p = Page::new(block());
        let g = p.add(p.root, look);
        let all = [10.0, 30.0].map(|size| {
            let mut s = block();
            s.mode = down(from_right);
            s.font = Rc::new(Font {
                size,
                ..Font::default()
            });
            let k = p.add(g, s.clone());
            let mut t = s.anonymous(Display::Inline);
            t.font = s.font;
            p.put(k, Kind::Text("a".into()), t);
            k
        });
        let middles = all.map(|k| {
            let [x, _, w, _] = p.at(k);
            x + w / 2.0
        });
        assert_eq!(middles, if from_right { [45.0; 2] } else { [15.0; 2] });
    }
}

#[test]
fn a_box_placed_by_hand_within_an_item_is_measured_from_the_area_it_names() {
    let mut look = columns(&[px(20.0), px(30.0)]);
    look.rows = template(&[px(10.0), px(40.0)]);
    let mut look = grid(look);
    look.position = Position::Relative;
    let mut p = Page::new(block());
    let g = p.add(p.root, look);
    let k = p.add(g, block());
    let line = |n: i32| [Spot::Line(n), Spot::Line(n + 1)];
    let mut s = item(line(2), line(2));
    s.position = Position::Absolute;
    s.inset = [Len::ZERO; 4];
    let out = p.add(k, s);
    assert_eq!(p.at(out), [20.0, 10.0, 30.0, 40.0]);
}

#[test]
fn a_box_placed_by_hand_without_a_place_stands_in_the_grid_as_an_item_would() {
    let mut look = columns(&[px(50.0)]);
    look.rows = template(&[px(50.0)]);
    look.justify_items = Some(AlignItems::Center);
    let mut look = grid(look);
    look.size[1] = Len::Px(60.0);
    let mut s = aligned(sized(20.0, 10.0), AlignItems::End);
    s.position = Position::Absolute;
    let mut p = Page::new(block());
    let g = p.add(p.root, look);
    let out = p.add(g, s);
    assert_eq!(p.at(out), [40.0, 50.0, 20.0, 10.0]);
}

#[test]
fn shares_of_margins_and_padding_are_of_how_long_the_lines_around_are() {
    let mut look = columns(&[px(80.0)]);
    look.rows = template(&[px(20.0)]);
    let mut look = grid(look);
    look.mode = down(false);
    let mut s = block();
    s.padding[3] = Len::Part(0.25);
    let mut p = Page::new(block());
    let g = p.add(p.root, look);
    let k = p.add(g, s);
    p.at(k);
    assert_eq!(p.flow.place(k).padding[3], 20.0);
}

#[test]
fn an_item_with_lines_that_run_down_makes_its_column_as_wide_as_they_are_deep_in_the_rows() {
    let mut look = columns(&[AUTO]);
    look.justify_content = Some(AlignContent::Start);
    let mut look = grid(look);
    look.size[1] = Len::Px(40.0);
    let mut p = Page::new(block());
    let g = p.add(p.root, look);
    let mut s = block();
    s.mode = down(false);
    let k = p.add(g, s.clone());
    p.text(k, "aaa bbb ccc");
    assert_eq!(p.at(k), [0.0, 0.0, 30.0, 40.0]);
}

#[test]
fn items_over_several_tracks_stand_on_the_room_that_was_put_between_those() {
    let mut look = columns(&[px(20.0), px(20.0), px(20.0)]);
    look.justify_content = Some(AlignContent::SpaceBetween);
    let mut p = Page::new(block());
    let g = p.add(p.root, grid(look));
    let k = p.add(g, item([Spot::Line(1), Spot::Line(3)], Default::default()));
    p.text(k, "aaaaa b");
    assert_eq!(p.at(k), [0.0, 0.0, 60.0, 20.0]);
}

#[test]
fn a_box_as_wide_as_its_contents_has_room_for_shares_in_its_padding() {
    let mut p = Page::new(block());
    let mut s = block();
    s.float = Float::Left;
    s.padding[3] = Len::Part(0.2);
    let k = p.add(p.root, s);
    p.text(k, "aa bb");
    assert_eq!(p.at(k), [0.0, 0.0, 70.0, 10.0]);
}

#[test]
fn auto_insets_use_the_named_grid_area() {
    let look = Style {
        position: Position::Relative,
        ..grid(columns(&[px(20.0), px(30.0)]))
    };
    let (mut p, g, _) = page(look, &["a", "b"]);
    let over = p.add(
        g,
        Style {
            position: Position::Absolute,
            size: [Len::Px(10.0); 2],
            ..item([Spot::Line(2), Spot::Line(3)], [Spot::Auto, Spot::Auto])
        },
    );
    assert_eq!(p.at(over), [20.0, 0.0, 10.0, 10.0]);
}

#[test]
fn only_a_containing_grid_supplies_lines_to_an_absolute_child() {
    let vertical = Mode {
        vertical: true,
        from_right: true,
        reversed: false,
    };
    for mode in [vertical, Mode::default()] {
        for (position, start) in [
            (Position::Static, [2.0, 3.0]),
            (Position::Relative, [10.0, 6.0]),
        ] {
            let mut tracks = columns(&[px(3.0), px(14.0), px(3.0)]);
            tracks.rows = template(&[px(2.0), px(20.0), px(2.0)]);
            let look = Style {
                mode: vertical,
                position,
                border: [1.0; 4],
                padding: [2.0, 1.0, 2.0, 1.0].map(Len::Px),
                size: [Len::Px(30.0), Len::Px(22.0)],
                ..grid(tracks)
            };
            let (mut p, g, _) = page(look, &[]);
            let child = p.add(
                g,
                Style {
                    position: Position::Absolute,
                    mode,
                    tracks: Some(Rc::new(Tracks {
                        column: [Spot::Line(2), Spot::Line(3)],
                        row: [Spot::Line(2), Spot::Line(3)],
                        align_self: Some(AlignItems::LastBaseline),
                        ..Tracks::default()
                    })),
                    ..sized(6.0, 8.0)
                },
            );
            assert_eq!(p.at(child), [start[0], start[1], 6.0, 8.0]);
        }
    }
}

#[test]
fn a_relative_grid_holds_fixed_children_only_when_it_establishes_a_fixed_containing_block() {
    for (holds_fixed, start) in [(false, 6.0), (true, 26.0)] {
        let mut tracks = columns(&[px(20.0), px(20.0)]);
        tracks.rows = template(&[px(20.0), px(20.0)]);
        let look = Style {
            position: Position::Relative,
            holds_fixed,
            border: [2.0; 4],
            padding: [Len::Px(4.0); 4],
            ..grid(tracks)
        };
        let (mut p, g, _) = page(look, &[]);
        let child = p.add(
            g,
            Style {
                position: Position::Fixed,
                size: [Len::Px(10.0); 2],
                ..item([Spot::Line(2), Spot::Auto], [Spot::Line(2), Spot::Auto])
            },
        );
        assert_eq!(p.at(child), [start, start, 10.0, 10.0]);
    }
}

#[test]
fn overlapping_items_block_column_rules_without_renumbering_them() {
    let mut p = Page::new(block());
    let g = p.add(
        p.root,
        Style {
            has_lines: true,
            gap: [Len::Px(5.0); 2],
            ..grid(Tracks {
                rows: template(&[px(20.0); 3]),
                ..columns(&[px(16.0); 5])
            })
        },
    );
    for line in [1, 2] {
        p.add(
            g,
            item(
                [Spot::Line(line), Spot::Span(3)],
                [Spot::Line(2), Spot::Span(1)],
            ),
        );
    }
    p.add(
        g,
        item(
            [Spot::Line(3), Spot::Span(2)],
            [Spot::Line(1), Spot::Span(3)],
        ),
    );
    p.flow.lay_out();
    let columns: Vec<_> = p.flow.gaps(g).iter().filter(|g| !g.is_row).collect();
    assert_eq!(columns.len(), 4);
    let middles: Vec<_> = columns.iter().map(|g| (g.nth, g.of, g.middle)).collect();
    assert_eq!(
        middles,
        [(0, 4, 18.5), (1, 4, 39.5), (2, 4, 60.5), (3, 4, 81.5)]
    );
    // The two items in the second row overlap, and the end of the one does not
    // uncover what the other still stands on.
    let covered = |n: usize| columns[n].parts.iter().map(|p| p.is_covered);
    let covered: Vec<Vec<bool>> = (0..4).map(|n| covered(n).collect()).collect();
    assert_eq!(
        covered,
        [
            [false, true, false],
            [false, true, false],
            [true, true, true],
            [false, false, false],
        ]
    );
}
