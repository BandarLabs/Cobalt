use super::*;
use crate::style::*;

mod changes;
mod clamps;
mod columns;
mod edges;
mod flexes;
mod formulas;
mod grids;
mod margins;
mod pages;
mod placed;
mod resized;
mod ruby;
mod scripts;
mod steps;

/// Every letter is as wide as it is high.
#[derive(Debug)]
struct Square;
impl Fonts for Square {
    fn metrics(&self, font: &Font) -> Metrics {
        Metrics {
            ascent: font.size * 0.8,
            descent: font.size * 0.2,
            line: font.size,
            x_height: font.size * 0.8,
        }
    }
    fn width(&self, font: &Font, text: &str) -> f32 {
        text.chars().count() as f32 * font.size
    }
}
struct Page {
    flow: Flow,
    root: Id,
}
fn block() -> Style {
    Style {
        display: Display::Block,
        font: Rc::new(Font {
            size: 10.0,
            ..Font::default()
        }),
        ..Style::default()
    }
}
fn sized(w: f32, h: f32) -> Style {
    Style {
        size: [Len::Px(w), Len::Px(h)],
        ..block()
    }
}
fn along() -> Style {
    Style {
        display: Display::Inline,
        ..block()
    }
}
impl Page {
    /// A page of 100 by 100 with one root.
    fn new(root: Style) -> Page {
        let mut flow = Flow::new(Rc::new(Square));
        flow.set_view([100.0, 100.0]);
        let root = flow.add(Kind::Box, Look::new(root));
        flow.set_root(Some(root));
        Page { flow, root }
    }
    fn put(&mut self, into: Id, kind: Kind, style: Style) -> Id {
        let id = self.flow.add(kind, Look::new(style));
        let mut kids = self.flow.kids(into).to_vec();
        kids.push(id);
        self.flow.set_kids(into, kids);
        id
    }
    fn add(&mut self, into: Id, style: Style) -> Id {
        self.put(into, Kind::Box, style)
    }
    fn text(&mut self, into: Id, text: &str) -> Id {
        self.put(into, Kind::Text(text.into()), along())
    }
    /// Left, top, width and height on the page.
    fn at(&mut self, id: Id) -> [f32; 4] {
        self.flow.lay_out();
        let [x, y] = self.flow.origin(id);
        let [w, h] = self.flow.place(id).size;
        [x, y, w, h]
    }
    fn lines(&mut self, id: Id) -> Vec<[f32; 4]> {
        self.flow.lay_out();
        let p = self.flow.place(id);
        let [x, y] = match p.holder {
            PAGE => [0.0; 2],
            h => self.flow.origin(h),
        };
        let one = |f: &Fragment| [x + f.at[0], y + f.at[1], f.size[0], f.size[1]];
        p.fragments.iter().map(one).collect()
    }
}

#[test]
fn blocks_stand_one_below_the_other_and_their_margins_fall_together() {
    let mut p = Page::new(block());
    let mut one = sized(50.0, 10.0);
    one.margin = [Len::Px(5.0), Len::ZERO, Len::Px(20.0), Len::ZERO];
    let a = p.add(p.root, one.clone());
    one.margin[0] = Len::Px(12.0);
    let b = p.add(p.root, one);
    assert_eq!(p.at(a), [0.0, 5.0, 50.0, 10.0]);
    assert_eq!(p.at(b), [0.0, 35.0, 50.0, 10.0]);
    assert_eq!(p.at(p.root), [0.0, 0.0, 100.0, 65.0]);
}

#[test]
fn the_margin_of_a_first_child_goes_out_through_its_parent() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, block());
    let empty = p.add(
        outer,
        Style {
            margin: [Len::Px(4.0), Len::ZERO, Len::Px(8.0), Len::ZERO],
            ..block()
        },
    );
    let mut s = sized(10.0, 10.0);
    s.margin = [Len::Px(6.0); 4];
    let inner = p.add(outer, s);
    assert_eq!(p.at(outer), [0.0, 8.0, 100.0, 10.0]);
    assert_eq!(p.at(inner), [6.0, 8.0, 10.0, 10.0]);
    assert_eq!(p.at(empty)[3], 0.0);
    // A border between them holds the margins apart.
    let look = Look::new(Style {
        border: [1.0; 4],
        ..block()
    });
    p.flow.set_look(outer, look);
    assert_eq!(p.at(outer), [0.0, 0.0, 100.0, 26.0]);
    assert_eq!(p.at(inner), [7.0, 9.0, 10.0, 10.0]);
}

#[test]
fn text_breaks_between_words_and_goes_around_floats() {
    let mut p = Page::new(block());
    let mut f = sized(40.0, 10.0);
    f.float = Float::Left;
    let f = p.add(p.root, f);
    let t = p.text(p.root, "  aaa bb \n cc ddddddddd ");
    assert_eq!(p.at(f), [0.0, 0.0, 40.0, 10.0]);
    assert_eq!(
        p.lines(t),
        [
            [40.0, 0.0, 60.0, 10.0],
            [0.0, 10.0, 20.0, 10.0],
            [0.0, 20.0, 90.0, 10.0],
        ]
    );
    assert_eq!(p.at(p.root)[3], 30.0);
}

#[test]
fn what_is_too_wide_in_a_box_beside_a_float_does_not_send_the_box_below_it() {
    let mut p = Page::new(block());
    let mut f = sized(40.0, 10.0);
    f.float = Float::Left;
    p.add(p.root, f);
    let beside = p.add(
        p.root,
        Style {
            overflow: [Overflow::Hidden; 2],
            ..block()
        },
    );
    let wide = p.add(beside, sized(300.0, 10.0));
    assert_eq!(p.at(beside), [40.0, 0.0, 60.0, 10.0]);
    assert_eq!(p.at(wide)[2], 300.0);
    // One that says itself how wide it is at least does go below it.
    let look = Style {
        overflow: [Overflow::Hidden; 2],
        min: [Len::Px(80.0), Len::Auto],
        ..block()
    };
    p.flow.set_look(beside, Look::new(look));
    assert_eq!(p.at(beside), [0.0, 10.0, 100.0, 10.0]);
}

/// Counts the letters it is asked for.
#[derive(Debug, Default)]
struct Counting(std::cell::Cell<usize>);
impl Fonts for Counting {
    fn metrics(&self, font: &Font) -> Metrics {
        Square.metrics(font)
    }
    fn width(&self, font: &Font, text: &str) -> f32 {
        self.0.set(self.0.get() + text.len());
        Square.width(font, text)
    }
}
#[test]
fn a_word_over_many_lines_is_not_measured_to_its_end_for_each() {
    let fonts = Rc::new(Counting::default());
    let mut p = Page::new(block());
    p.flow = Flow::new(fonts.clone());
    p.flow.set_view([100.0, 100.0]);
    let look = Style {
        cut_words: (true, false),
        ..block()
    };
    p.root = p.flow.add(Kind::Box, Look::new(look.clone()));
    p.flow.set_root(Some(p.root));
    let word = "\u{e9}a".repeat(5000);
    let t = p.put(p.root, Kind::Text(word.into()), look);
    let lines = p.lines(t);
    assert_eq!(lines.len(), 1000);
    assert!(lines.iter().all(|l| l[2] == 100.0));
    let asked = fonts.0.get();
    assert!(asked < 15_000 * 40, "{asked}");
}
#[test]
fn a_long_row_of_words_without_spaces_is_parted_without_looking_at_all_for_each_line() {
    let fonts = Rc::new(Counting::default());
    let mut p = Page::new(block());
    p.flow = Flow::new(fonts.clone());
    p.flow.set_view([100.0, 100.0]);
    let asked = Rc::new(std::cell::Cell::new(0));
    let count = asked.clone();
    p.flow.set_hyphens(Some(Rc::new(move |_, word| {
        assert_eq!(word, "abcdefgh");
        count.set(count.get() + 1);
        vec![4]
    })));
    let look = Style {
        parting: Some(Rc::new(Parting {
            at_soft: true,
            by_language: true,
            language: "en".into(),
            hyphen: "-".into(),
            least: [5, 2, 2],
        })),
        ..block()
    };
    p.root = p.flow.add(Kind::Box, Look::new(look.clone()));
    p.flow.set_root(Some(p.root));
    let t = p.put(p.root, Kind::Text("abcdefgh.".repeat(3000).into()), look);
    let lines = p.lines(t);
    assert!((2900..3100).contains(&lines.len()), "{}", lines.len());
    assert!(asked.get() <= 1, "{} times", asked.get());
    let asked = fonts.0.get();
    assert!(asked < 27_000 * 40, "{asked}");
}
#[test]
fn a_word_of_very_many_texts_and_a_line_of_very_many_boxes_take_no_longer_for_each() {
    let start = std::time::Instant::now();
    for (with_boxes, leftward) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut root = block();
        root.mode.reversed = leftward;
        let mut p = Page::new(root);
        let look = Look::new(along());
        let mut kids = Vec::new();
        for _ in 0..40_000 {
            if with_boxes {
                kids.push(p.flow.add(Kind::Box, look.clone()));
            }
            kids.push(p.flow.add(Kind::Text("a".into()), look.clone()));
        }
        let last = *kids.last().unwrap();
        p.flow.set_kids(p.root, kids);
        // The letters go to the right all the same, so they end at the edge.
        let x = if leftward { 90.0 } else { 399_990.0 };
        assert_eq!(p.lines(last), [[x, 0.0, 10.0, 10.0]]);
        // Whoever waits for it can have something else at once.
        p.flow.set_view([90.0, 100.0]);
        let asked = std::cell::Cell::new(0);
        let asked = Rc::new(asked);
        let count = asked.clone();
        let over = move || {
            count.set(count.get() + 1);
            count.get() == 100
        };
        assert!(!p.flow.lay_out_unless(Rc::new(over), 1));
        assert_eq!(asked.get(), 100);
    }
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(4), "{took:?}");
}

#[test]
fn boxes_of_all_layouts_count_together_for_as_long_as_they_are_there() {
    let held = Rc::new(crate::held::Held::default());
    let page = || {
        let mut p = Page::new(block());
        p.flow.share(held.clone());
        p
    };
    let (mut a, mut b) = (page(), page());
    let first = a.add(a.root, block());
    b.add(b.root, block());
    // Each has a root as well.
    assert_eq!(held.boxes(), 4);
    a.flow.remove(first);
    assert_eq!(held.boxes(), 3);
    drop(b);
    assert_eq!(held.boxes(), 1);
}

#[test]
fn text_beyond_what_layouts_may_hold_together_ends_with_a_mark() {
    use crate::held::{Held, LETTERS, MARK, PIECES};
    let held = Rc::new(Held::default());
    let page = || {
        let mut p = Page::new(block());
        p.flow.share(held.clone());
        p
    };
    let text = |p: &Page, id| match p.flow.kind(id) {
        Kind::Text(t) => t.clone(),
        _ => "".into(),
    };
    let (mut a, mut b) = (page(), page());
    // Its letters take three bytes.
    let half = "\u{4e00}".repeat(LETTERS / 6);
    let first = a.text(a.root, &half);
    let whole = half.repeat(2) + "\u{4e00}";
    let second = b.text(b.root, &whole);
    let shown = text(&b, second);
    assert_eq!(shown.len(), (LETTERS - half.len()) / 3 * 3 + MARK.len());
    assert!(shown.ends_with(MARK));
    // The same text again is no change, and there is room for no other.
    b.flow.set_kind(second, Kind::Text(whole.clone().into()));
    assert!(Rc::ptr_eq(&shown, &text(&b, second)));
    let third = b.text(b.root, "a");
    assert_eq!(&*text(&b, third), "");
    // When there is room again it is longer.
    a.flow.set_kind(first, Kind::Text("a".into()));
    b.flow.set_kind(second, Kind::Text(whole.into()));
    assert!(text(&b, second).len() > shown.len());
    // What has gone does not count any more.
    drop(b);
    a.flow.remove(first);
    let words = " a".repeat(PIECES / 2 + 1000);
    let t = a.text(a.root, &words);
    assert_eq!(text(&a, t).len(), words.len());
    let after = a.text(a.root, "b");
    a.flow.set_kids(a.root, vec![t, after]);
    let lines = a.lines(t).len();
    // Five words of one letter stand on a line.
    assert!(lines.abs_diff(PIECES / 2 / 5) < 3, "{lines}");
    assert!(text(&a, t).ends_with(&(" a".to_string() + MARK)));
    assert_eq!(a.lines(after).len(), 0);
    assert!(!held.has_room_again());
    a.flow.set_kids(a.root, vec![after]);
    a.flow.remove(t);
    assert!(held.has_room_again() && !held.has_room_again());
    a.flow.set_kind(after, Kind::Text("b".into()));
    assert_eq!(a.lines(after).len(), 1);
}

#[test]
fn text_that_takes_too_much_memory_by_its_many_lines_ends_with_a_mark() {
    use crate::held::{cost, Held, BUDGET, MARK};
    let held = Rc::new(Held::default());
    let mut p = Page::new(block());
    p.flow.share(held.clone());
    let text = |p: &Page, id| match p.flow.kind(id) {
        Kind::Text(t) => t.clone(),
        _ => "".into(),
    };
    // A letter on each line.
    let n = 600_000;
    let narrow = p.add(p.root, sized(10.0, 10.0));
    let long = "a ".repeat(n);
    let t = p.text(narrow, &long);
    let after = p.text(p.root, "b");
    let lines = p.lines(t).len();
    let shown = text(&p, t);
    assert!(shown.ends_with(MARK) && lines < n, "{lines}");
    let takes = cost(shown.len(), 2 * lines, lines);
    assert!((BUDGET - BUDGET / 50..=BUDGET).contains(&takes), "{takes}");
    assert_eq!(&*text(&p, after), "");
    // It stays that way when somebody says once more what is in it.
    p.flow.set_kind(t, Kind::Text(long.clone().into()));
    assert!(!p.flow.is_stale());
    p.flow.remove(t);
    assert!(held.has_room_again());
    // A novel stays whole: half a million words of five letters and more, and
    // a dozen on each line.
    let novel = "novels ".repeat(550_000);
    p.flow.set_view([800.0, 800.0]);
    let t = p.text(p.root, &novel);
    p.flow.set_kind(after, Kind::Text("b".into()));
    p.flow.set_kids(p.root, vec![t, after]);
    p.flow.lay_out();
    assert_eq!(text(&p, t).len(), novel.len());
    assert_eq!(p.lines(after).len(), 1);
}

#[test]
fn a_page_with_much_else_has_less_room_for_text() {
    use crate::held::{Held, BUDGET, MARK};
    let held = Rc::new(Held::default());
    let mut p = Page::new(block());
    p.flow.share(held.clone());
    held.set_budget(BUDGET / 2);
    let narrow = p.add(p.root, sized(10.0, 10.0));
    let t = p.text(narrow, &"a ".repeat(400_000));
    let ends = |p: &Page| matches!(p.flow.kind(t), Kind::Text(t) if t.ends_with(MARK));
    p.flow.lay_out();
    assert!(ends(&p) && held.takes() <= BUDGET / 2, "{}", held.takes());
    // As much text has room where there is nothing else.
    let mut p = Page::new(block());
    let narrow = p.add(p.root, sized(10.0, 10.0));
    let same = p.text(narrow, &"a ".repeat(400_000));
    assert_eq!((same, p.lines(same).len()), (t, 400_000));
    assert!(!ends(&p));
}

#[test]
fn boxes_that_very_many_lines_go_through_have_a_place_on_the_first_and_the_last_ones() {
    let mut p = Page::new(block());
    let mut boxes = vec![p.add(p.root, along())];
    for _ in 0..3 {
        boxes.push(p.add(*boxes.last().unwrap(), along()));
    }
    let n = 100_000;
    let t = p.text(boxes[3], &"a ".repeat(n));
    p.flow.set_view([10.0, 100.0]);
    assert_eq!(p.lines(t).len(), n);
    for b in boxes {
        let all = p.lines(b);
        assert!((50_000..50_010).contains(&all.len()), "{}", all.len());
        assert_eq!(all.last().unwrap()[1], (n - 1) as f32 * 10.0);
    }
}

#[test]
fn what_closes_after_a_space_stays_on_the_line_it_was_on() {
    let mut p = Page::new(block());
    let b = p.add(p.root, along());
    p.text(b, "aaaaaa ");
    let t = p.text(p.root, "bbbbbb");
    assert_eq!(p.lines(b), [[0.0, 0.0, 60.0, 10.0]]);
    assert_eq!(p.lines(t), [[0.0, 10.0, 60.0, 10.0]]);
}

#[test]
fn a_box_in_a_line_stands_on_it_and_makes_it_higher() {
    let mut p = Page::new(Style {
        align: TextAlign::Center,
        ..block()
    });
    p.text(p.root, "a");
    let mut s = sized(20.0, 30.0);
    s.display = Display::InlineBlock;
    let i = p.add(p.root, s);
    let t = p.text(p.root, "a");
    assert_eq!(p.at(i), [40.0, 0.0, 20.0, 30.0]);
    assert_eq!(p.lines(t), [[60.0, 22.0, 10.0, 10.0]]);
    assert_eq!(p.at(p.root)[3], 32.0);
}

#[test]
fn a_block_inside_a_line_parts_it() {
    let mut p = Page::new(block());
    let s = p.add(p.root, along());
    let a = p.text(s, "a");
    let b = p.add(s, sized(10.0, 5.0));
    let c = p.text(s, "c");
    assert_eq!(p.lines(a), [[0.0, 0.0, 10.0, 10.0]]);
    assert_eq!(p.at(b), [0.0, 10.0, 10.0, 5.0]);
    assert_eq!(p.lines(c), [[0.0, 15.0, 10.0, 10.0]]);
    assert_eq!(p.lines(s).len(), 2);
}

#[test]
fn a_flexible_box_shares_out_what_is_left() {
    let grow = |n: f32| Style {
        tracks: Some(Rc::new(Tracks {
            grow: n,
            basis: Len::Px(0.0),
            ..Tracks::default()
        })),
        ..block()
    };
    let mut p = Page::new(block());
    let row = p.add(
        p.root,
        Style {
            display: Display::Flex,
            gap: [Len::ZERO, Len::Px(10.0)],
            ..block()
        },
    );
    let a = p.add(row, grow(1.0));
    let b = p.add(row, grow(2.0));
    p.text(b, "aa bb cc");
    assert_eq!(p.at(a), [0.0, 0.0, 30.0, 20.0]);
    assert_eq!(p.at(b), [40.0, 0.0, 60.0, 20.0]);
    // From right to left the first is at the right.
    p.flow.set_look(
        row,
        Look::new(Style {
            display: Display::Flex,
            gap: [Len::ZERO, Len::Px(10.0)],
            mode: Mode {
                reversed: true,
                ..Mode::default()
            },
            ..block()
        }),
    );
    assert_eq!(p.at(a), [70.0, 0.0, 30.0, 20.0]);
}

#[test]
fn a_flexible_item_without_end_does_not_keep_its_box_from_being_done() {
    let endless = Style {
        tracks: Some(Rc::new(Tracks {
            basis: Len::Px(f32::INFINITY),
            ..Tracks::default()
        })),
        ..block()
    };
    let mut p = Page::new(block());
    let look = Style {
        display: Display::Flex,
        ..block()
    };
    let row = p.add(p.root, look);
    let first = p.add(row, endless.clone());
    p.add(row, endless);
    assert_eq!(p.at(first)[..2], [0.0, 0.0]);
}
#[test]
fn a_flexible_box_in_a_line_stands_on_the_text_of_its_first_item() {
    let mut p = Page::new(block());
    let line = p.add(p.root, block());
    let before = p.text(line, "a");
    let look = Style {
        display: Display::InlineFlex,
        tracks: Some(Rc::new(Tracks {
            align_items: Some(AlignItems::Center),
            ..Tracks::default()
        })),
        ..sized(30.0, 40.0)
    };
    let bar = p.add(line, look);
    let item = p.add(bar, block());
    p.text(item, "b");
    assert_eq!(p.at(item)[1], 15.0);
    assert_eq!(p.lines(before)[0][1], 15.0, "both words are on one line");
}

#[test]
fn a_table_is_as_wide_as_its_cells_need_and_makes_what_is_missing() {
    let part = |display| Style { display, ..block() };
    let mut p = Page::new(block());
    let t = p.add(
        p.root,
        Style {
            spacing: [2.0, 2.0],
            ..part(Display::Table)
        },
    );
    let row = p.add(t, part(Display::Row));
    let a = p.add(row, part(Display::Cell));
    p.text(a, "aa");
    let b = p.add(row, part(Display::Cell));
    p.text(b, "bbb");
    let row = p.add(t, part(Display::Row));
    let c = p.add(row, part(Display::Cell));
    p.text(c, "c c c c c");
    p.flow.set_spans(c, [2, 1]);
    let stray = p.text(t, "x");
    assert_eq!(p.at(a), [2.0, 2.0, p.at(a)[2], 10.0]);
    let all = p.at(t);
    assert_eq!(all[2], 94.0, "nine letters and what is around them");
    assert_eq!(p.at(c), [2.0, 14.0, 90.0, 10.0]);
    assert_eq!(p.lines(stray), [[2.0, 26.0, 10.0, 10.0]]);
    assert_eq!(p.at(b)[0] + p.at(b)[2], 92.0);
}

#[test]
fn a_table_with_more_rows_than_are_shown_has_cells_over_several_up_to_the_last() {
    let part = |display| Style { display, ..block() };
    let mut p = Page::new(block());
    let mut table = part(Display::Table);
    table.collapse_borders = true;
    let t = p.add(p.root, table);
    let cell = Look::new(part(Display::Cell));
    let line = Look::new(part(Display::Row));
    let mut rows = Vec::new();
    for _ in 0..10_005 {
        let cells = [[1, 9], [1000, 1]].map(|spans| {
            let c = p.flow.add(Kind::Box, cell.clone());
            p.flow.set_spans(c, spans);
            c
        });
        let row = p.flow.add(Kind::Box, line.clone());
        p.flow.set_kids(row, cells.to_vec());
        rows.push(row);
    }
    p.flow.set_kids(t, rows);
    p.at(t);
}

#[test]
fn a_change_in_one_cell_moves_those_beside_it_and_lays_out_no_other() {
    let part = |display| Style { display, ..block() };
    let mut p = Page::new(block());
    let mut wide = part(Display::Table);
    wide.size[0] = Len::Px(90.0);
    wide.fixed_table = true;
    let t = p.add(p.root, wide);
    let mut texts = Vec::new();
    for _ in 0..40 {
        let row = p.add(t, part(Display::Row));
        for _ in 0..3 {
            let mut cell = part(Display::Cell);
            cell.vertical_align = VerticalAlign::Middle;
            let cell = p.add(row, cell);
            texts.push(p.text(cell, "a"));
        }
    }
    let middle = texts[31];
    assert_eq!(p.lines(middle)[0][1], 100.0);
    let change = |p: &mut Page, text: &str, down: f32| {
        p.flow.work = 0;
        p.flow.set_kind(texts[30], Kind::Text(text.into()));
        assert_eq!(p.lines(middle)[0][1], 100.0 + down);
        assert_eq!(p.lines(texts[33])[0][1], 110.0 + 2.0 * down);
        assert!(p.flow.work < 6, "{} boxes", p.flow.work);
    };
    change(&mut p, "a a a a a", 10.0);
    change(&mut p, "a a a", 5.0);
    change(&mut p, "a", 0.0);
    // A table that gets wider by one column leaves the others as they are.
    let mut free = part(Display::Table);
    free.size[0] = Len::Auto;
    p.flow.set_look(t, Look::new(free));
    p.at(t);
    p.flow.work = 0;
    p.flow.set_kind(texts[30], Kind::Text("aaaa".into()));
    let wider = p.at(t)[2];
    assert_eq!(wider, 60.0);
    assert!(p.flow.work < 50, "{} boxes", p.flow.work);
}

#[test]
fn cells_that_share_borders_give_room_for_half_of_the_widest_one() {
    let part = |display, border: f32| Style {
        display,
        border: [border; 4],
        collapse_borders: true,
        ..block()
    };
    let mut p = Page::new(block());
    let t = p.add(p.root, part(Display::Table, 4.0));
    let row = p.add(t, part(Display::Row, 0.0));
    let a = p.add(row, part(Display::Cell, 2.0));
    p.text(a, "aa");
    let b = p.add(row, part(Display::Cell, 6.0));
    p.text(b, "b");
    // 3 of the 6 beside and above the second cell, 2 of the 4 of the table.
    assert_eq!(p.at(a), [2.0, 3.0, 25.0, 16.0]);
    assert_eq!(p.at(b), [27.0, 3.0, 16.0, 16.0]);
    assert_eq!(p.at(t), [0.0, 0.0, 46.0, 22.0]);
    p.flow.set_look(b, Look::new(part(Display::Cell, 2.0)));
    assert_eq!(p.at(a), [2.0, 2.0, 23.0, 14.0]);
}

#[test]
fn a_table_is_wider_by_the_borders_it_shares_with_its_rows() {
    let part = |display, border: f32| Style {
        display,
        border: [border; 4],
        collapse_borders: true,
        ..block()
    };
    for (float, position) in [
        (Float::None, Position::Static),
        (Float::Left, Position::Static),
        (Float::None, Position::Absolute),
    ] {
        let mut p = Page::new(block());
        let mut look = part(Display::Table, 0.0);
        look.size[0] = Len::Px(100.0);
        (look.float, look.position) = (float, position);
        let t = p.add(p.root, look);
        let group = p.add(t, part(Display::RowGroup, 4.0));
        let row = p.add(group, part(Display::Row, 0.0));
        let a = p.add(row, part(Display::Cell, 0.0));
        p.text(a, "a");
        // The width it names is that between the halves of both borders.
        assert_eq!(p.at(t)[2], 104.0);
        p.flow
            .set_look(group, Look::new(part(Display::RowGroup, 8.0)));
        assert_eq!(p.at(t)[2], 108.0, "and it goes by what is there now");
    }
}

#[test]
fn a_column_shares_its_borders_with_the_cells_and_a_hidden_one_takes_no_room() {
    let part = |display, border: f32| Style {
        display,
        border: [border; 4],
        collapse_borders: true,
        ..block()
    };
    let mut p = Page::new(block());
    let t = p.add(p.root, part(Display::Table, 0.0));
    let column = p.add(t, part(Display::Column, 6.0));
    let row = p.add(t, part(Display::Row, 0.0));
    let a = p.add(row, part(Display::Cell, 2.0));
    p.text(a, "a");
    let b = p.add(row, part(Display::Cell, 2.0));
    p.text(b, "b");
    assert_eq!(p.at(a), [3.0, 3.0, 16.0, 16.0]);
    assert_eq!(p.at(b)[2], 14.0);
    let mut hushed = part(Display::Column, 0.0);
    hushed.hushed = [true; 4];
    p.flow.set_look(column, Look::new(hushed));
    // The second cell still has half of its own above and below.
    assert_eq!(p.at(a), [0.0, 1.0, 10.0, 12.0]);
}

#[test]
fn a_box_placed_by_hand_is_measured_from_the_next_one_that_holds_it() {
    let mut p = Page::new(block());
    let mut outer = sized(50.0, 40.0);
    outer.border = [5.0; 4];
    outer.margin = [Len::Px(10.0); 4];
    outer.position = Position::Relative;
    let outer = p.add(p.root, outer);
    let between = p.add(outer, sized(10.0, 10.0));
    let mut s = block();
    s.position = Position::Absolute;
    let still = p.add(between, s.clone());
    s.inset = [Len::Px(1.0), Len::Px(2.0), Len::Part(0.5), Len::Auto];
    p.text(still, "a");
    let named = p.add(between, s);
    p.text(named, "aa");
    assert_eq!(p.at(still), [15.0, 15.0, 10.0, 10.0]);
    assert_eq!(p.at(named), [43.0, 16.0, 20.0, 19.0]);
    assert_eq!(p.at(p.root)[3], 70.0, "they take no room");
}

#[test]
fn the_first_positioned_box_can_appear_after_layout() {
    let mut p = Page::new(block());
    let id = p.add(p.root, sized(10.0, 8.0));
    assert_eq!(p.at(id), [0.0, 0.0, 10.0, 8.0]);
    assert!(!p.flow.has_out);
    for position in [Position::Absolute, Position::Fixed] {
        let mut style = sized(10.0, 8.0);
        style.position = position;
        style.inset = [Len::Px(5.0), Len::Auto, Len::Auto, Len::Px(7.0)];
        p.flow.set_look(id, Look::new(style));
        assert_eq!(p.at(id), [7.0, 5.0, 10.0, 8.0]);
        p.flow.set_look(id, Look::new(sized(10.0, 8.0)));
        assert_eq!(p.at(id), [0.0, 0.0, 10.0, 8.0]);
    }
}

#[test]
fn only_what_has_changed_is_laid_out_again() {
    let mut p = Page::new(block());
    let mut last = 0;
    for _ in 0..200 {
        let b = p.add(p.root, block());
        last = p.text(b, "a b c");
    }
    p.at(p.root);
    let all = std::mem::take(&mut p.flow.work);
    assert!(all > 200);
    p.flow
        .set_kind(last, Kind::Text("a b c d e f g h i".into()));
    assert_eq!(p.at(p.root)[3], 199.0 * 10.0 + 20.0);
    assert!(p.flow.work < 5, "{} boxes", p.flow.work);
}

#[test]
fn tables_in_tables_that_are_shares_of_their_cells_take_little_more_with_each() {
    let mut works = [0; 2];
    for (work, deep) in works.iter_mut().zip([10, 20]) {
        let mut p = Page::new(block());
        let mut at = p.root;
        for _ in 0..deep {
            let mut s = block();
            s.display = Display::Table;
            s.min[1] = Len::Part(0.25);
            at = p.add(at, s);
        }
        p.text(at, "a");
        p.at(p.root);
        *work = p.flow.work;
    }
    // Twice as many are at most four times the work, and not a thousand times.
    assert!(works[1] < 5 * works[0], "{works:?} boxes");
}

#[test]
fn deep_flex_and_grid_keep_text_without_changing_shallow_siblings() {
    for (display, limit) in [(Display::Flex, 50), (Display::Grid, 34)] {
        for depth in [limit - 1, limit, 300] {
            let mut p = Page::new(block());
            let mut at = p.root;
            for _ in 0..depth {
                at = p.add(at, Style { display, ..block() });
            }
            let text = p.text(at, "hello");
            let row = p.add(
                p.root,
                Style {
                    display: Display::Flex,
                    ..block()
                },
            );
            p.add(row, sized(20.0, 8.0));
            let right = p.add(row, sized(20.0, 8.0));
            assert_eq!(p.lines(text), [[0.0, 0.0, 50.0, 10.0]]);
            assert_eq!(p.at(right), [20.0, 10.0, 20.0, 8.0]);
            assert_eq!(p.flow.take_depth_warning(), depth >= limit);
            assert!(!p.flow.take_depth_warning());
            assert!(!p.flow.gave_up);

            // Move the last container back up to the root.
            p.flow.set_kids(p.root, vec![at, row]);
            assert_eq!(p.lines(text), [[0.0, 0.0, 50.0, 10.0]]);
            assert_eq!(p.flow.layout_display(at), display);
            assert!(!p.flow.take_depth_warning());
        }
    }
}

#[test]
fn the_retry_discards_the_first_pass_grid_tracks() {
    let mut p = Page::new(block());
    let mut at = p.root;
    let mut ids = Vec::new();
    for _ in 0..34 {
        at = p.add(
            at,
            Style {
                display: Display::Grid,
                ..block()
            },
        );
        ids.push(at);
    }
    p.text(at, "x");
    assert_eq!(p.at(p.root)[3], 10.0);
    assert!(p.flow.tracks_reach(ids[0]).is_some());
    assert_eq!(p.flow.layout_display(ids[20]), Display::FlowRoot);
    assert_eq!(p.flow.tracks_reach(ids[20]), None);
}

#[test]
fn the_retry_counts_inline_blocks_in_a_mixed_path() {
    let mut p = Page::new(block());
    let mut at = p.root;
    for _ in 0..30 {
        at = p.add(
            at,
            Style {
                display: Display::InlineBlock,
                ..block()
            },
        );
    }
    for _ in 0..40 {
        at = p.add(
            at,
            Style {
                display: Display::Flex,
                ..block()
            },
        );
    }
    let text = p.text(at, "x");
    assert_eq!(p.lines(text).len(), 1);
    assert!(p.flow.take_depth_warning());
    assert!(!p.flow.gave_up);
}

#[test]
fn the_retry_respects_independent_positioned_rows() {
    let mut p = Page::new(block());
    let mut at = p.root;
    for _ in 0..50 {
        at = p.add(
            at,
            Style {
                display: Display::Flex,
                ..block()
            },
        );
    }
    p.text(at, "x");
    let mut row = p.root;
    for _ in 0..55 {
        row = p.add(
            row,
            Style {
                position: Position::Absolute,
                display: Display::Flex,
                ..sized(60.0, 30.0)
            },
        );
    }
    let a = p.add(row, sized(20.0, 8.0));
    let b = p.add(row, sized(20.0, 8.0));
    assert_eq!(p.at(b)[0] - p.at(a)[0], 20.0);
    assert!(p.flow.take_depth_warning());
    assert_eq!(p.flow.layout_display(row), Display::Flex);
}

#[test]
fn boxes_within_boxes_without_end_are_given_up() {
    for display in [
        Display::Block,
        Display::Flex,
        Display::Table,
        Display::InlineBlock,
    ] {
        let mut p = Page::new(block());
        let mut at = p.root;
        for _ in 0..3000 {
            at = p.add(at, Style { display, ..block() });
        }
        p.text(at, "a");
        assert_eq!(p.at(p.root)[2], 100.0);
    }
}

#[test]
fn lines_from_top_to_bottom_go_from_right_to_left() {
    let mut p = Page::new(block());
    let mode = Mode {
        vertical: true,
        from_right: true,
        reversed: false,
    };
    let v = p.add(
        p.root,
        Style {
            size: [Len::Px(60.0), Len::Px(30.0)],
            mode,
            ..block()
        },
    );
    let t = p.put(v, Kind::Text("aa bb".into()), Style { mode, ..along() });
    assert_eq!(
        p.lines(t),
        [[50.0, 0.0, 10.0, 20.0], [40.0, 0.0, 10.0, 20.0]]
    );
}

#[test]
fn columns_are_about_as_high_as_each_other() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::Auto, Len::ZERO],
        ..block()
    });
    let all: Vec<Id> = (0..4).map(|_| p.add(p.root, sized(10.0, 10.0))).collect();
    assert_eq!(p.at(all[1]), [0.0, 10.0, 10.0, 10.0]);
    assert_eq!(p.at(all[2]), [50.0, 0.0, 10.0, 10.0]);
    assert_eq!(p.at(p.root)[3], 20.0);
}

#[test]
fn a_paragraph_goes_on_in_the_next_column() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::Auto, Len::ZERO],
        ..block()
    });
    let wrap = p.add(p.root, block());
    let first = p.add(wrap, sized(10.0, 20.0));
    let text = p.add(wrap, block());
    let t = p.put(text, Kind::Text("aaaa bbbb cccc dddd eeee".into()), along());
    for _ in 0..2 {
        assert_eq!(p.at(first), [0.0, 0.0, 10.0, 20.0]);
        // Two lines go below the box, and the others beside both.
        let lines = p.lines(t);
        let at: Vec<[f32; 2]> = lines.iter().map(|l| [l[0], l[1]]).collect();
        assert_eq!(
            at,
            [
                [0.0, 20.0],
                [0.0, 30.0],
                [50.0, 0.0],
                [50.0, 10.0],
                [50.0, 20.0]
            ]
        );
        assert_eq!(p.at(p.root)[3], 40.0);
        let between = p.flow.between_columns(p.root).to_vec();
        assert_eq!(between, [[50.0, 0.0, 40.0]]);
        // Another layout begins with what was there before it was divided.
        p.flow.set_view([100.0, 300.0]);
    }
}

#[test]
fn lines_go_along_the_edge_of_a_shape_at_the_side() {
    let mut p = Page::new(block());
    let mut s = sized(40.0, 40.0);
    s.float = Float::Left;
    // A triangle whose long side goes from the upper right to the lower left.
    s.around = Some(Rc::new(Around {
        shape: AroundShape::Polygon(vec![
            [[0.0, 0.0], [0.0, 0.0]],
            [[0.0, 1.0], [0.0, 0.0]],
            [[0.0, 0.0], [0.0, 1.0]],
        ]),
        within: 0,
        margin: 0.0,
        round: None,
        bends: [1.0; 4],
    }));
    p.add(p.root, s.clone());
    let t = p.text(p.root, "aaaaa bbbbb ccccc");
    let at: Vec<f32> = p.lines(t).iter().map(|l| l[0]).collect();
    assert_eq!(at, [40.0, 30.0, 20.0]);
}

#[test]
fn a_shape_higher_than_any_page_is_passed_in_a_few_steps() {
    let mut p = Page::new(block());
    let mut tall = sized(40.0, 1e9);
    tall.float = Float::Left;
    tall.around = Some(Rc::new(Around {
        shape: AroundShape::Box,
        within: 0,
        margin: 0.0,
        round: None,
        bends: [1.0; 4],
    }));
    p.add(p.root, tall);
    // Neither this nor the word has room beside it.
    let mut wide = sized(90.0, 10.0);
    wide.float = Float::Left;
    let wide = p.add(p.root, wide);
    let t = p.text(p.root, "aaaaaaaaaa");
    let begun = std::time::Instant::now();
    assert!(p.at(wide)[1] > 9e6, "{:?}", p.at(wide));
    assert!(p.lines(t)[0][1] > 9e6, "{:?}", p.lines(t));
    assert!(begun.elapsed().as_secs() < 5);
}

#[test]
fn how_far_the_contents_reach_leaves_out_what_is_cut_off() {
    let mut p = Page::new(block());
    let mut s = sized(20.0, 20.0);
    s.overflow = [Overflow::Scroll; 2];
    let list = p.add(p.root, s);
    p.add(list, sized(30.0, 500.0));
    p.at(list);
    assert_eq!(p.flow.reach(list, &|_| None), [0.0, 0.0, 30.0, 500.0]);
    assert_eq!(p.flow.page_reach(&|_| None)[2..], [100.0, 20.0]);
}

#[test]
fn margins_that_fell_together_at_the_end_can_be_scrolled_to_once() {
    let mut p = Page::new(block());
    let mut s = sized(100.0, 100.0);
    s.overflow = [Overflow::Scroll; 2];
    s.padding[2] = Len::Px(5.0);
    let list = p.add(p.root, s);
    let mut first = sized(50.0, 100.0);
    first.margin[2] = Len::Px(10.0);
    p.add(list, first);
    // This one has no height, so what is above it falls together with its own.
    let mut last = block();
    last.margin[2] = Len::Px(50.0);
    p.add(list, last);
    p.at(list);
    assert_eq!(p.flow.reach(list, &|_| None)[3], 155.0);
}

#[test]
fn tables_that_stand_by_themselves_in_each_other_reach_as_far_as_the_last() {
    let mut p = Page::new(block());
    let mut at = p.root;
    // Were each counted in its cell and by itself, no computer would be done
    // with that many.
    for _ in 0..60 {
        at = p.add(
            at,
            Style {
                display: Display::Table,
                position: Position::Absolute,
                inset: [Len::Px(1.0), Len::Auto, Len::Auto, Len::Px(2.0)],
                ..block()
            },
        );
    }
    p.add(at, sized(10.0, 10.0));
    p.at(at);
    assert_eq!(p.flow.page_reach(&|_| None)[2..], [130.0, 70.0]);
}

#[test]
fn lines_that_go_the_other_way_have_the_room_of_the_window_also_when_that_changes() {
    let mut s = block();
    s.mode = Mode {
        vertical: true,
        ..s.mode
    };
    let mut p = Page::new(block());
    let turned = p.add(p.root, s);
    for _ in 0..4 {
        let mut part = sized(10.0, 10.0);
        part.display = Display::InlineBlock;
        p.add(turned, part);
    }
    let mut widths = Vec::new();
    for high in [100.0, 25.0, 100.0] {
        p.flow.set_view([100.0, high]);
        widths.push(p.at(turned)[2]);
    }
    assert!(
        widths[0] == widths[2] && widths[1] >= 2.0 * widths[0],
        "{widths:?}"
    );
}

fn field(stands: Stands) -> Style {
    Style {
        display: Display::InlineBlock,
        border: [1.0; 4],
        padding: [Len::Px(1.0); 4],
        margin: [Len::ZERO, Len::ZERO, Len::Px(3.0), Len::ZERO],
        stands,
        ..block()
    }
}

#[test]
fn fields_stand_on_the_line_with_their_text_and_tick_boxes_with_their_edge() {
    // How far the upper edge of each is above where the line stands.
    let up = |stands, high| {
        let mut p = Page::new(block());
        let natural = Natural {
            size: [Some(10.0), Some(high)],
            ratio: None,
            is_field: false,
        };
        let line = p.text(p.root, "a");
        let f = p.put(p.root, Kind::Replaced(natural), field(stands));
        let stand = p.lines(line)[0][1] + 8.0;
        stand - p.at(f)[1]
    };
    assert_eq!(up(Stands::Edge, 30.0), 37.0);
    assert_eq!(up(Stands::Above(4.0), 30.0), 33.0);
    assert_eq!(up(Stands::Border, 30.0), 34.0);
    assert_eq!(up(Stands::Contents, 30.0), 32.0);
    assert_eq!(up(Stands::Middle, 30.0), 20.0);
    assert_eq!(up(Stands::Middle, 10.0), 10.0);
    assert_eq!(up(Stands::Top, 10.0), 10.0);
}

#[test]
fn what_is_in_a_button_is_in_the_middle_of_the_room_within_its_padding() {
    let mut p = Page::new(block());
    let button = Style {
        display: Display::Block,
        size: [Len::Auto, Len::Px(40.0)],
        border_box: true,
        padding: [Len::Px(10.0), Len::ZERO, Len::ZERO, Len::ZERO],
        stands: Stands::Middle,
        tracks: Some(Rc::new(Tracks {
            align_content: Some(AlignContent::Center),
            ..Tracks::default()
        })),
        ..block()
    };
    let b = p.add(p.root, button);
    let t = p.text(b, "ab");
    assert_eq!(p.at(b), [0.0, 0.0, 20.0, 40.0]);
    assert_eq!(p.lines(t), [[0.0, 20.0, 20.0, 10.0]]);
}

#[test]
fn the_first_title_of_a_framed_box_stands_on_its_upper_border() {
    for display in [Display::Block, Display::Flex] {
        let mut p = Page::new(block());
        let frame = Style {
            display,
            border: [4.0; 4],
            padding: [Len::Px(5.0); 4],
            framed: true,
            position: Position::Relative,
            ..block()
        };
        let f = p.add(p.root, frame);
        let one = p.add(f, sized(20.0, 10.0));
        let title = Style {
            title: true,
            ..block()
        };
        let a = p.add(f, title);
        p.text(a, "abc");
        let mut corner = sized(1.0, 1.0);
        corner.position = Position::Absolute;
        corner.inset = [Len::ZERO, Len::Auto, Len::Auto, Len::ZERO];
        let corner = p.add(f, corner);
        assert_eq!(p.at(f), [0.0, 0.0, 100.0, 34.0], "{display:?}");
        assert_eq!(p.at(a), [9.0, 0.0, 30.0, 10.0], "{display:?}");
        assert_eq!(p.at(one), [9.0, 15.0, 20.0, 10.0], "{display:?}");
        assert_eq!(p.at(corner), [4.0, 10.0, 1.0, 1.0], "{display:?}");
        assert_eq!(p.flow.place(f).border[0], 4.0);
    }
}

/// Where each piece of a text stands from left to right, with its letters.
fn seen(p: &mut Page, ids: &[Id]) -> Vec<(f32, String, bool)> {
    p.flow.lay_out();
    let mut out = Vec::new();
    for &id in ids {
        let Kind::Text(t) = &p.flow.node(id).kind else {
            continue;
        };
        for f in &p.flow.place(id).fragments {
            let part = &t[f.from as usize..f.to as usize];
            out.push((f.at[0], part.trim().to_string(), f.leftward));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.retain(|x| !x.1.is_empty());
    out
}

#[test]
fn words_written_leftward_go_on_across_the_boxes_of_a_line() {
    let mut p = Page::new(sized(300.0, 50.0));
    let one = p.text(p.root, "ab \u{5d0}\u{5d1} ");
    let mut s = along();
    s.padding = [Len::ZERO, Len::Px(3.0), Len::ZERO, Len::Px(2.0)];
    let span = p.add(p.root, s);
    let two = p.text(span, "\u{5d2}\u{5d3} \u{5d4}");
    let three = p.text(p.root, " cd");
    let got = seen(&mut p, &[one, two, three]);
    let want = [
        (0.0, "ab", false),
        // The box goes before what stands ahead of it in the text.
        (32.0, "\u{5d2}\u{5d3} \u{5d4}", true),
        // With the space behind it, which is at its left.
        (75.0, "\u{5d0}\u{5d1}", true),
        (105.0, "cd", false),
    ];
    let got: Vec<_> = got.iter().map(|g| (g.0, &*g.1, g.2)).collect();
    assert_eq!(got, want);
    assert_eq!(p.lines(span), [[30.0, 0.0, 45.0, 10.0]]);
}

#[test]
fn after_a_forced_end_of_a_line_the_next_letters_say_where_it_begins() {
    let mut style = sized(100.0, 50.0);
    style.bidi = Bidi::Plaintext;
    let mut p = Page::new(style);
    let one = p.text(p.root, "a");
    p.put(p.root, Kind::Break, along());
    let two = p.text(p.root, "\u{5d0}\u{5d1}");
    assert_eq!(p.lines(one), [[0.0, 0.0, 10.0, 10.0]]);
    assert_eq!(p.lines(two), [[80.0, 10.0, 20.0, 10.0]]);
}

#[test]
fn letters_that_stand_side_by_side_have_the_room_of_one_with_the_spaces_beside_them() {
    use crate::style::{FontDetails, Turned};
    let mut style = along();
    style.mode.vertical = true;
    style.font = Rc::new(Font {
        details: Some(Rc::new(FontDetails {
            turned: Turned::Together,
            ..FontDetails::default()
        })),
        ..(*style.font).clone()
    });
    let mut root = block();
    root.mode.vertical = true;
    let mut p = Page::new(root);
    let span = p.add(p.root, along());
    let text = p.put(span, Kind::Text("  12 ".into()), style);
    let high = p.lines(text)[0][3];
    assert_eq!(high, 10.0);
}

#[test]
fn in_a_paragraph_that_goes_leftward_other_words_and_numbers_go_rightward() {
    let mut style = sized(300.0, 50.0);
    style.mode.reversed = true;
    let mut p = Page::new(style);
    let one = p.text(p.root, "\u{5d0}\u{5d1} ab cd \u{5d2} (12)");
    let got = seen(&mut p, &[one]);
    let got: Vec<_> = got.iter().map(|g| (g.0, &*g.1, g.2)).collect();
    let want = [
        (150.0, ")", true),
        (160.0, "12", false),
        (180.0, "\u{5d2} (", true),
        (220.0, "ab cd", false),
        (270.0, "\u{5d0}\u{5d1}", true),
    ];
    assert_eq!(got, want);
}

#[test]
fn boxes_with_an_order_of_their_own_stand_one_after_the_other() {
    // Nothing is between the two, and still they are no word together.
    for (reversed, first, second) in [(true, "ab", "cd"), (false, "\u{5d0}", "\u{5d1}")] {
        let mut style = sized(300.0, 50.0);
        style.mode.reversed = reversed;
        let mut p = Page::new(style);
        let own = || {
            let mut s = along();
            s.bidi = Bidi::Isolate;
            s.mode.reversed = !reversed;
            s
        };
        let (a, b) = (p.add(p.root, own()), p.add(p.root, own()));
        let (one, two) = (p.text(a, first), p.text(b, second));
        let got = seen(&mut p, &[one, two]);
        let got: Vec<_> = got.iter().map(|g| &*g.1).collect();
        let want = if reversed {
            [second, first]
        } else {
            [first, second]
        };
        assert_eq!(got, want);
    }
}

#[test]
fn a_box_that_is_cut_by_the_order_of_the_text_has_two_pieces() {
    // The box holds the end of the words that go right and the start of those
    // that go left, which stand farthest from each other.
    let mut p = Page::new(sized(300.0, 50.0));
    let one = p.text(p.root, "a");
    let span = p.add(p.root, along());
    let two = p.text(span, "b \u{5d0}");
    let three = p.text(p.root, " \u{5d1}\u{5d2}");
    seen(&mut p, &[one, two, three]);
    assert_eq!(
        p.lines(span),
        [[10.0, 0.0, 20.0, 10.0], [60.0, 0.0, 10.0, 10.0]]
    );
    // With an order of its own it is whole.
    let mut s = along();
    s.bidi = Bidi::Isolate;
    p.flow.set_look(span, Look::new(s));
    p.flow.lay_out();
    assert_eq!(p.lines(span), [[10.0, 0.0, 30.0, 10.0]]);
}

#[test]
fn an_isolated_text_stays_apart_from_one_beside_it_that_goes_the_same_way() {
    // Both are to the left within themselves, but the line goes to the right,
    // so the first of them stands first.
    let mut p = Page::new(sized(300.0, 50.0));
    let mut s = along();
    s.bidi = Bidi::Isolate;
    let span = p.add(p.root, s);
    p.text(span, "\u{5d0}");
    let two = p.text(p.root, "\u{5d1}");
    seen(&mut p, &[two]);
    assert_eq!(p.lines(span), [[0.0, 0.0, 10.0, 10.0]]);
    assert_eq!(p.lines(two), [[10.0, 0.0, 10.0, 10.0]]);
}

#[test]
fn a_block_that_says_so_turns_its_own_letters_around() {
    let mut style = sized(300.0, 50.0);
    style.mode.reversed = true;
    style.bidi = Bidi::Override;
    let mut p = Page::new(style);
    let one = p.text(p.root, "ab");
    let two = p.put(p.root, Kind::Break, along());
    let three = p.text(p.root, "cd");
    let got = seen(&mut p, &[one, two, three]);
    let got: Vec<_> = got.iter().map(|g| (g.0, &*g.1, g.2)).collect();
    // The paragraph after a break is turned around too.
    assert_eq!(got, [(280.0, "ab", true), (280.0, "cd", true)]);
}

#[test]
fn a_box_that_begins_at_its_right_has_that_edge_on_its_first_line() {
    let mut p = Page::new(sized(300.0, 50.0));
    let mut style = along();
    style.mode.reversed = true;
    style.margin[3] = Len::Px(30.0);
    let span = p.add(p.root, style);
    p.text(span, "ab");
    p.put(span, Kind::Break, along());
    p.text(span, "cd");
    assert_eq!(
        p.lines(span),
        [[0.0, 0.0, 20.0, 10.0], [30.0, 10.0, 20.0, 10.0]]
    );
}

#[test]
fn a_share_of_a_grid_area_does_not_make_the_track_wider() {
    let mut p = Page::new(block());
    let grid = Style {
        display: Display::Grid,
        ..block()
    };
    let g = p.add(p.root, grid);
    let item = Style {
        size: [Len::Part(1.0), Len::Auto],
        margin: [Len::ZERO, Len::Px(8.0), Len::ZERO, Len::Px(8.0)],
        ..block()
    };
    let a = p.add(g, item);
    p.text(a, "a");
    let natural = Natural {
        size: [Some(300.0), Some(150.0)],
        ratio: Some(2.0),
        is_field: false,
    };
    let picture = Style {
        max: [Len::Part(1.0), Len::Auto],
        ..block()
    };
    let b = p.put(g, Kind::Replaced(natural), picture);
    assert_eq!(p.at(a), [8.0, 0.0, 100.0, 10.0]);
    assert_eq!(p.at(b), [0.0, 10.0, 100.0, 50.0]);
}

#[test]
fn a_least_width_that_fits_the_contents_does_not_widen_what_is_around_it() {
    let mut p = Page::new(block());
    let grid = Style {
        display: Display::Grid,
        ..block()
    };
    let g = p.add(p.root, grid);
    let a = p.add(g, block());
    let inner = Style {
        min: [Len::FitContent, Len::Auto],
        ..block()
    };
    let b = p.add(a, inner.clone());
    p.text(b, "aaaa bbbb cccc dddd");
    assert_eq!(p.at(b), [0.0, 0.0, 100.0, 20.0]);
    // It wins over the most that is allowed, in a grid as well.
    let narrow = Style {
        display: Display::Grid,
        max: [Len::Px(50.0), Len::Auto],
        ..inner
    };
    let c = p.add(p.root, narrow);
    p.text(c, "aaaa bbbb cccc dddd");
    assert_eq!(p.at(c), [0.0, 20.0, 100.0, 20.0]);
}

#[test]
fn in_a_document_of_old_a_line_is_as_high_as_the_text_on_it_and_no_space_at_its_end_counts() {
    let high = |line: Option<f32>| Style {
        line_height: line,
        ..block()
    };
    let mut p = Page::new(block());
    let a = p.add(p.root, high(Some(30.0)));
    let look = Style {
        display: Display::Inline,
        ..high(Some(20.0))
    };
    let link = p.add(a, look.clone());
    p.put(link, Kind::Text("abc".into()), look);
    let style = Style {
        display: Display::Inline,
        ..high(Some(30.0))
    };
    p.put(a, Kind::Text(" ".into()), style);
    assert_eq!(p.at(a)[3], 30.0);
    p.flow.set_old(true);
    assert_eq!(p.at(a)[3], 20.0);
    // What ends a line does not either, unless there is nothing else on it.
    let c = p.add(p.root, high(Some(30.0)));
    let small = Style {
        display: Display::Inline,
        ..high(Some(20.0))
    };
    let word = p.add(c, small.clone());
    p.put(word, Kind::Text("abc".into()), small);
    p.put(c, Kind::Break, along());
    p.put(c, Kind::Break, along());
    assert_eq!(p.at(c)[3], 50.0);
}

/// Every letter that is not English comes from a font of twice the height.
#[derive(Debug)]
struct Borrows;
impl Fonts for Borrows {
    fn metrics(&self, font: &Font) -> Metrics {
        Square.metrics(font)
    }
    fn width(&self, font: &Font, text: &str) -> f32 {
        Square.width(font, text)
    }
    fn borrowed(&self, font: &Font, _text: &str) -> Option<(f32, f32)> {
        Some((font.size * 1.6, font.size * 0.4))
    }
}
#[test]
fn letters_from_another_font_make_a_line_higher_unless_its_height_is_given() {
    let mut flow = Flow::new(Rc::new(Borrows));
    flow.set_view([100.0, 100.0]);
    for (text, line, want) in [
        ("ab", None, 10.0),
        ("a\u{e9}", None, 20.0),
        ("a\u{e9}", Some(12.0), 12.0),
    ] {
        let look = |display| {
            Look::new(Style {
                display,
                line_height: line,
                ..block()
            })
        };
        let root = flow.add(Kind::Box, look(Display::Block));
        let word = flow.add(Kind::Text(text.into()), look(Display::Inline));
        flow.set_kids(root, vec![word]);
        flow.set_root(Some(root));
        flow.lay_out();
        assert_eq!(flow.place(root).size[1], want, "{text} {line:?}");
    }
}

#[test]
fn a_space_before_the_end_of_a_line_does_not_move_centred_text() {
    let mut p = Page::new(block());
    let a = p.add(
        p.root,
        Style {
            align: TextAlign::Center,
            ..block()
        },
    );
    let text = p.text(a, "abcd ");
    p.put(a, Kind::Break, along());
    p.text(a, "ef");
    assert_eq!(p.lines(text)[0][..3], [30.0, 0.0, 40.0]);
}

#[test]
fn a_space_before_the_end_of_a_box_does_not_send_the_edge_to_the_next_line() {
    let mut look = along();
    look.padding[1] = Len::Px(10.0);
    look.padding[3] = Len::Px(10.0);
    let lines = |width: f32, inner: &str, next: &str| {
        let mut p = Page::new(block());
        let a = p.add(
            p.root,
            Style {
                size: [Len::Px(width), Len::Auto],
                ..block()
            },
        );
        let link = p.add(a, look.clone());
        p.text(link, inner);
        p.text(a, next);
        p.lines(link)
            .iter()
            .map(|l| (l[0], l[1], l[2]))
            .collect::<Vec<_>>()
    };
    // The words and both edges take 90, the space 10 more.
    let whole = [(0.0, 0.0, 90.0)];
    assert_eq!(lines(90.0, "aaa bbb ", ""), whole);
    assert_eq!(lines(90.0, "aaa bbb ", "cc"), whole);
    // The last word goes with its edge, unless more comes after the space.
    let parted = [(0.0, 0.0, 40.0), (0.0, 10.0, 40.0)];
    assert_eq!(lines(80.0, "aaa bbb ", ""), parted);
    assert_eq!(lines(80.0, "aaa bbb", ""), parted);
    assert_eq!(lines(80.0, "aaa bbb ", "cc"), whole);
}

#[test]
fn a_box_in_lines_goes_all_the_way_across_where_a_block_stands_in_it() {
    let mut p = Page::new(block());
    let a = p.add(p.root, along());
    p.text(a, "aa");
    let inner = Style {
        size: [Len::Px(30.0), Len::Px(5.0)],
        margin: [Len::Px(4.0), Len::ZERO, Len::ZERO, Len::Px(20.0)],
        ..block()
    };
    p.add(a, inner.clone());
    p.add(a, inner);
    p.text(a, "b");
    p.flow.lay_out();
    let want = [
        [0.0, 0.0, 20.0, 10.0],
        [0.0, 14.0, 100.0, 14.0],
        [0.0, 28.0, 10.0, 10.0],
    ];
    assert_eq!(p.flow.line_boxes(a), want);
    // What is kept of them goes with the next layout.
    assert_eq!(p.flow.around_lines(a), Some([0.0, 0.0, 100.0, 38.0]));
    p.text(a, " b b b b b b");
    p.flow.lay_out();
    assert_eq!(p.flow.around_lines(a), Some([0.0, 0.0, 100.0, 48.0]));
}

#[test]
fn a_flexible_box_in_a_line_stands_on_the_lower_edge_of_an_item_without_text() {
    let mut p = Page::new(block());
    let look = Style {
        display: Display::InlineFlex,
        size: [Len::Px(40.0), Len::Px(40.0)],
        tracks: Some(Rc::new(Tracks {
            align_items: Some(AlignItems::Center),
            ..Tracks::default()
        })),
        ..block()
    };
    let label = p.add(p.root, look);
    p.add(label, sized(20.0, 20.0));
    p.text(p.root, "a");
    // Ten above and below it: the letter does not make the line higher.
    assert_eq!(p.at(p.root), [0.0, 0.0, 100.0, 40.0]);
    assert_eq!(p.at(label), [0.0, 0.0, 40.0, 40.0]);
}

#[test]
fn an_empty_block_that_keeps_a_line_is_as_tall_as_one() {
    let mut p = Page::new(block());
    let kept = |line_height| Style {
        keeps_line: true,
        line_height,
        ..block()
    };
    let set = p.add(p.root, kept(Some(30.0)));
    let free = p.add(p.root, kept(None));
    let small = Style {
        size: [Len::Auto, Len::Px(5.0)],
        ..kept(None)
    };
    let small = p.add(p.root, small);
    assert_eq!(p.at(set)[3], 30.0);
    assert!(p.at(free)[3] > 5.0);
    assert_eq!(p.at(small)[3], 5.0);
}

#[test]
fn an_empty_block_stands_below_its_upper_margin_only() {
    let mut p = Page::new(block());
    let a = p.add(p.root, sized(10.0, 10.0));
    let empty = Style {
        margin: [Len::Px(8.0), Len::ZERO, Len::Px(16.0), Len::ZERO],
        ..block()
    };
    let e = p.add(p.root, empty);
    let b = p.add(p.root, sized(10.0, 10.0));
    assert_eq!(p.at(a)[1], 0.0);
    assert_eq!(p.at(e)[1], 18.0);
    assert_eq!(p.at(b)[1], 26.0);
}

#[test]
fn a_height_that_comes_from_the_contents_has_no_shares() {
    let half = || Style {
        size: [Len::Auto, Len::Part(1.0)],
        margin: [Len::Px(5.0), Len::ZERO, Len::Px(5.0), Len::ZERO],
        ..block()
    };
    let row = |align| Style {
        display: Display::Flex,
        tracks: Some(Rc::new(Tracks {
            align_items: Some(align),
            ..Tracks::default()
        })),
        ..block()
    };
    for (align, high) in [(AlignItems::Center, 10.0), (AlignItems::Stretch, 20.0)] {
        let mut p = Page::new(block());
        let outer = p.add(p.root, row(align));
        let middle = p.add(outer, row(AlignItems::Center));
        let a = p.add(middle, half());
        p.text(a, "a");
        assert_eq!(p.at(middle)[3], 20.0);
        assert_eq!(p.at(a)[3], high);
    }
}

#[test]
fn a_drawing_with_a_shape_and_no_size_is_as_wide_as_its_row() {
    let shape = Kind::Replaced(Natural {
        size: [None; 2],
        ratio: Some(2.0),
        is_field: false,
    });
    let mut p = Page::new(block());
    let row = Style {
        display: Display::Flex,
        size: [Len::Px(30.0), Len::Auto],
        ..block()
    };
    let row = p.add(p.root, row);
    let a = p.put(row, shape.clone(), block());
    assert_eq!(p.at(a), [0.0, 0.0, 30.0, 15.0]);
    // A box that is as wide as its contents has nothing to give it.
    let float = Style {
        float: Float::Left,
        ..block()
    };
    let float = p.add(p.root, float);
    let b = p.put(float, shape, block());
    assert_eq!(p.at(b)[2], 0.0);
}

#[test]
fn a_block_put_to_one_side_is_as_wide_as_its_contents() {
    let mut p = Page::new(block());
    for (side, want) in [
        (AlignItems::Start, [0.0, 0.0, 20.0, 10.0]),
        (AlignItems::Center, [40.0, 10.0, 20.0, 10.0]),
        (AlignItems::End, [80.0, 20.0, 20.0, 10.0]),
        (AlignItems::Stretch, [0.0, 30.0, 100.0, 10.0]),
    ] {
        let look = Style {
            tracks: Some(Rc::new(Tracks {
                justify_self: Some(side),
                ..Tracks::default()
            })),
            ..block()
        };
        let a = p.add(p.root, look);
        p.text(a, "aa");
        assert_eq!(p.at(a), want);
    }
}

#[test]
fn a_column_in_a_block_in_a_column_is_no_wider_than_its_room() {
    let column = || Style {
        display: Display::Flex,
        tracks: Some(Rc::new(Tracks {
            direction: FlexDirection::Column,
            ..Tracks::default()
        })),
        ..block()
    };
    let mut p = Page::new(block());
    let outer = p.add(p.root, column());
    let item = p.add(outer, block());
    let inner = p.add(item, column());
    let words = p.add(inner, block());
    p.text(words, "aaaa bbbb cccc");
    assert_eq!(p.at(item), [0.0, 0.0, 100.0, 20.0]);
    assert_eq!(p.at(words), [0.0, 0.0, 100.0, 20.0]);
}

#[test]
fn the_margin_of_a_block_in_an_inline_box_goes_out_through_what_is_around_it() {
    let mut p = Page::new(block());
    p.add(p.root, sized(10.0, 5.0));
    let outer = p.add(p.root, block());
    let along = p.add(
        outer,
        Style {
            display: Display::Inline,
            ..block()
        },
    );
    p.text(along, " ");
    let mut s = sized(10.0, 10.0);
    s.margin[0] = Len::Px(8.0);
    let inner = p.add(along, s);
    assert_eq!(p.at(outer), [0.0, 13.0, 100.0, 10.0]);
    assert_eq!(p.at(inner), [0.0, 13.0, 10.0, 10.0]);
}

#[test]
fn a_table_in_a_line_without_text_stands_on_its_lower_edge() {
    let mut p = Page::new(block());
    let table = p.add(
        p.root,
        Style {
            display: Display::InlineTable,
            ..block()
        },
    );
    p.add(table, sized(10.0, 30.0));
    let t = p.text(p.root, "aa");
    assert_eq!(p.at(table)[1], 0.0);
    // The letters stand on the line, eight of ten above it.
    assert_eq!(p.lines(t)[0][1], 22.0);
}

#[test]
fn a_picture_that_is_a_share_of_its_room_does_not_widen_the_flexible_boxes_around_it() {
    let column = Style {
        display: Display::Flex,
        tracks: Some(Rc::new(Tracks {
            direction: FlexDirection::Column,
            align_items: Some(AlignItems::Center),
            ..Tracks::default()
        })),
        ..block()
    };
    let row = Style {
        display: Display::Flex,
        tracks: Some(Rc::default()),
        ..block()
    };
    let mut p = Page::new(block());
    let outer = p.add(p.root, column);
    let row = p.add(outer, row);
    let picture = Style {
        max: [Len::Part(1.0), Len::Auto],
        ..block()
    };
    let size = Kind::Replaced(crate::Natural {
        size: [Some(200.0), Some(10.0)],
        ..Default::default()
    });
    let picture = p.put(row, size, picture);
    assert_eq!(p.at(row)[..3], [0.0, 0.0, 100.0]);
    assert_eq!(p.at(picture)[2], 100.0);
}

#[test]
fn a_group_of_rows_in_a_block_hears_of_new_rows_after_its_parent_was_looked_at_again() {
    let part = |display| Style { display, ..block() };
    let mut p = Page::new(block());
    // The table around the rows is made here, as the block is none.
    let group = p.add(p.root, part(Display::RowGroup));
    let mut rows = Vec::new();
    for high in [10.0, 20.0] {
        let row = p.add(group, part(Display::Row));
        let cell = p.add(row, part(Display::Cell));
        p.add(cell, sized(10.0, high));
        rows.push(row);
    }
    assert_eq!(p.at(rows[1])[1], 10.0);
    p.flow.set_kids(p.root, vec![group]);
    rows.reverse();
    p.flow.set_kids(group, rows.clone());
    assert_eq!(p.at(rows[1])[1], 20.0);
}

#[test]
fn words_that_are_moved_out_of_sight_leave_the_room_to_what_is_beside_them() {
    let row = Style {
        display: Display::Flex,
        tracks: Some(Rc::default()),
        ..sized(35.0, 35.0)
    };
    let mut p = Page::new(block());
    let row = p.add(p.root, row);
    let icon = p.add(row, sized(15.0, 10.0));
    let words = Style {
        indent: Len::Px(-9999.0),
        ..block()
    };
    let words = p.add(row, words);
    p.text(words, "open the menu");
    assert_eq!(p.at(icon)[2], 15.0);
    assert_eq!(p.at(words)[2], 0.0);
}

#[test]
fn a_line_that_cannot_get_below_a_float_for_rounding_stays_where_it_is() {
    for far in [1e9, 1e30, f32::MAX] {
        let mut p = Page::new(block());
        let left = Style {
            float: Float::Left,
            ..sized(200.0, 5.0)
        };
        p.add(p.root, left);
        let mut moved = block();
        moved.margin[0] = Len::Px(-far);
        let moved = p.add(p.root, moved);
        p.text(moved, "a longword and others");
        let more = Style {
            overflow: [Overflow::Hidden; 2],
            ..sized(100.0, 10.0)
        };
        let closed = p.add(moved, more);
        let mut back = block();
        back.margin[0] = Len::Px(far);
        let back = p.add(moved, back);
        p.text(back, "a longword and others");
        // That it comes to an end is what matters.
        p.at(closed);
    }
}

#[test]
fn a_box_with_the_number_of_one_that_went_keeps_the_place_it_has() {
    let mut p = Page::new(block());
    let inner = p.add(p.root, block());
    let row = Style {
        display: Display::Row,
        ..block()
    };
    let row = p.add(inner, row);
    let old = p.add(inner, block());
    p.flow.lay_out();
    assert_eq!(p.flow.made(inner).len(), 1);
    // The new box around `inner` gets the number that the list of `inner` still
    // has. The change of the row undoes the table made for it.
    p.flow.remove(old);
    let outer = p.add(p.root, sized(50.0, 20.0));
    assert_eq!(outer, old);
    p.flow.set_look(row, Look::new(block()));
    assert_eq!(p.flow.parent(outer), p.root);
    p.flow.set_kids(outer, vec![inner]);
    p.flow.set_kids(p.root, vec![outer]);
    p.flow.set_kids(inner, vec![row]);
    assert_eq!(
        p.flow.above(row).collect::<Vec<_>>(),
        [inner, outer, p.root]
    );
    assert_eq!(p.at(inner)[2], 50.0);
}
#[test]
fn what_was_in_a_box_that_went_is_in_none() {
    let mut p = Page::new(block());
    let outer = p.add(p.root, block());
    let inner = p.add(outer, block());
    p.flow.remove(outer);
    assert_eq!(p.flow.parent(inner), PAGE);
}
#[test]
fn a_picture_that_is_called_a_part_of_a_table_is_not_wrapped_without_an_end() {
    use Display::*;
    for called in [Cell, Row, RowGroup, Caption, Column, ColumnGroup] {
        let mut p = Page::new(block());
        for within in [Block, Inline, Cell, Table, Flex] {
            let into = Style {
                display: within,
                ..block()
            };
            let b = p.add(p.root, into);
            let picture = Kind::Replaced(crate::Natural {
                size: [Some(20.0), Some(10.0)],
                ratio: None,
                is_field: false,
            });
            let style = Style {
                display: called,
                ..block()
            };
            p.put(b, picture, style);
        }
        p.flow.lay_out();
        assert!(!p.flow.gave_up, "{called:?}: {}", p.flow.circle());
    }
}

#[test]
fn boxes_in_which_very_many_others_go_on_keep_only_their_first_and_last_lines() {
    let mut p = Page::new(block());
    let mut nest = vec![p.add(p.root, along())];
    for _ in 1..100 {
        let b = p.add(nest[nest.len() - 1], along());
        nest.push(b);
    }
    // Two words stand on a line, so there are 20 lines.
    let t = p.text(nest[99], &"aaaa ".repeat(40));
    assert_eq!(p.lines(t).len(), 20);
    let counts: Vec<usize> = nest.iter().map(|&b| p.lines(b).len()).collect();
    assert_eq!(counts[..36], [2; 36]);
    assert_eq!(counts[36..], [20; 64]);
    let last = p.lines(nest[0])[1];
    assert_eq!(last, p.lines(nest[99])[19]);
}

#[test]
fn what_stretches_fills_the_room_but_for_the_margins_that_stay_within() {
    let mut p = Page::new(block());
    let holds = |border: f32| Style {
        size: [Len::Auto, Len::Px(50.0)],
        border: [border, 0.0, 0.0, 0.0],
        ..block()
    };
    let fills = Style {
        size: [Len::Px(20.0), Len::Stretch],
        margin: [Len::Px(4.0), Len::ZERO, Len::Px(3.0), Len::ZERO],
        ..block()
    };
    let outer = p.add(p.root, holds(0.0));
    let open = p.add(outer, fills.clone());
    assert_eq!(p.at(open)[3], 50.0);
    // The upper one stays below the border.
    let outer = p.add(p.root, holds(1.0));
    let under = p.add(outer, fills);
    assert_eq!(p.at(under)[3], 46.0);

    // As a limit it is as much, and none where nobody knows the room. Margins
    // along the line never go out of what is around, and the lower one does.
    let limited = |axis: usize| {
        let mut s = block();
        s.size = [Len::ZERO; 2];
        s.margin = [Len::Px(4.0); 4];
        s.min[axis] = Len::Stretch;
        s
    };
    let across = p.add(outer, limited(0));
    assert_eq!(p.at(across)[2], 92.0);
    let down = p.add(outer, limited(1));
    assert_eq!(p.at(down)[3], 46.0);
    let unknown = p.add(p.root, limited(1));
    assert_eq!(p.at(unknown)[3], 0.0);
}

#[test]
fn a_height_held_to_the_contents_counts_the_lines_they_really_take() {
    let mut p = Page::new(block());
    let mut narrow = |size: f32, least: Len, most: Len| {
        let mut s = block();
        s.size = [Len::Px(50.0), Len::Px(size)];
        (s.min[1], s.max[1]) = (least, most);
        let b = p.add(p.root, s);
        p.text(b, "aaaa aaaa");
        p.at(b)[3]
    };
    // Two lines, though without an end to the room it would be one.
    assert_eq!(narrow(0.0, Len::FitContent, Len::Auto), 20.0);
    assert_eq!(narrow(90.0, Len::Auto, Len::MinContent), 20.0);
    assert_eq!(narrow(90.0, Len::MaxContent, Len::Auto), 90.0);
}
#[test]
fn a_picture_held_to_its_contents_keeps_its_shape() {
    let mut p = Page::new(block());
    let mut picture = |change: fn(&mut Style)| {
        let kind = Kind::Replaced(crate::Natural {
            size: [Some(80.0), Some(40.0)],
            ratio: Some(2.0),
            is_field: false,
        });
        let mut s = block();
        change(&mut s);
        let b = p.put(p.root, kind, s);
        p.at(b)[2..].to_vec()
    };
    let small = picture(|s| {
        (s.size, s.min[0]) = ([Len::ZERO, Len::Px(20.0)], Len::MinContent);
    });
    assert_eq!(small, [40.0, 20.0]);
    // One whose contents are not to count has the size it is told instead.
    let other = picture(|s| {
        s.ignores_contents = [true; 2];
        s.instead = [7.0, 5.0];
    });
    assert_eq!(other, [7.0, 5.0]);
}

#[test]
fn tall_boxes_wrap_into_rows_without_changing_their_containing_size() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::Px(5.0), Len::ZERO],
        column_height: Some(50.0),
        fills: true,
        ..block()
    });
    let child = p.add(p.root, sized(50.0, 200.0));
    assert_eq!(p.at(p.root)[3], 105.0);
    assert_eq!(p.at(child)[3], 200.0);
    assert_eq!(
        p.flow.column_pieces(child),
        [
            [0.0, 0.0, 50.0],
            [50.0, 0.0, 50.0],
            [0.0, 55.0, 50.0],
            [50.0, 55.0, 50.0]
        ]
    );
    p.flow.set_look(p.root, Look::new(block()));
    assert_eq!(p.at(child)[3], 200.0);
    assert!(p.flow.column_pieces(child).is_empty());
}

#[test]
fn positioned_child_uses_the_same_breaks_as_its_parent() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO; 2],
        fills: true,
        ..sized(100.0, 40.0)
    });
    p.add(p.root, sized(50.0, 30.0));
    let parent = p.add(
        p.root,
        Style {
            position: Position::Relative,
            ..block()
        },
    );
    p.add(parent, sized(50.0, 20.0));
    let child = p.add(
        parent,
        Style {
            position: Position::Absolute,
            inset: [Len::ZERO; 4],
            ..sized(50.0, 20.0)
        },
    );
    assert_eq!(p.at(child), [0.0, 30.0, 50.0, 20.0]);
    assert_eq!(
        p.flow.column_pieces(child),
        [[0.0, 0.0, 10.0], [50.0, -30.0, 10.0]]
    );
}

#[test]
fn auto_insets_at_a_split_holders_origin_follow_its_fragments() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO; 2],
        ..block()
    });
    let parent = p.add(
        p.root,
        Style {
            position: Position::Relative,
            ..sized(50.0, 200.0)
        },
    );
    let wrapper = p.add(
        parent,
        Style {
            overflow: [Overflow::Hidden; 2],
            ..block()
        },
    );
    let first = p.add(
        wrapper,
        Style {
            position: Position::Absolute,
            size: [Len::Part(1.0), Len::Px(200.0)],
            ..block()
        },
    );
    p.add(parent, sized(50.0, 120.0));
    let later = p.add(
        parent,
        Style {
            position: Position::Absolute,
            ..sized(50.0, 20.0)
        },
    );
    assert_eq!(p.at(first), [0.0, 0.0, 50.0, 200.0]);
    assert_eq!(
        p.flow.column_pieces(first),
        [[0.0, 0.0, 100.0], [50.0, 0.0, 100.0]]
    );
    assert_eq!(p.at(later), [50.0, 20.0, 50.0, 20.0]);
    assert!(p.flow.column_pieces(later).is_empty());
}

#[test]
fn nested_block_columns_ignore_collapsed_inter_element_space() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO; 2],
        fills: true,
        ..sized(100.0, 100.0)
    });
    p.add(p.root, sized(50.0, 50.0));
    let nested = p.add(
        p.root,
        Style {
            columns: Some((Some(2), None)),
            gap: [Len::ZERO; 2],
            fills: true,
            ..block()
        },
    );
    p.text(nested, "  ");
    let first = p.add(nested, sized(50.0, 50.0));
    p.text(nested, "\n");
    let last = p.add(
        nested,
        Style {
            unbroken: true,
            ..sized(50.0, 100.0)
        },
    );
    assert_eq!(p.at(first), [0.0, 50.0, 50.0, 50.0]);
    assert_eq!(p.at(last), [50.0, 0.0, 50.0, 100.0]);
}

#[test]
fn a_trailing_float_starts_the_next_column_at_a_fractional_gap() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO, Len::Px(10.5)],
        fills: true,
        ..sized(50.0, 50.0)
    });
    p.add(p.root, sized(19.75, 50.0));
    let float = p.add(
        p.root,
        Style {
            float: Float::Right,
            position: Position::Relative,
            ..sized(20.0, 20.0)
        },
    );
    assert_eq!(p.at(float), [30.0, 0.0, 20.0, 20.0]);
}

#[test]
fn nested_size_containment_keeps_the_block_whole_across_columns() {
    for (before, height, x) in [(0.0, 50.0, 0.0), (100.0, 120.0, 50.0)] {
        let columns = |w, h| Style {
            columns: Some((Some(2), None)),
            gap: [Len::ZERO; 2],
            fills: true,
            ..sized(w, h)
        };
        let mut p = Page::new(columns(100.0, height));
        if before > 0.0 {
            p.add(p.root, sized(50.0, before));
        }
        let nested = p.add(p.root, columns(50.0, 100.0));
        let contained = |block| Style {
            ignores_contents: [true, block],
            ..sized(50.0, 100.0)
        };
        let child = p.add(nested, contained(true));
        assert_eq!(p.at(child), [x, 0.0, 50.0, 100.0]);
        assert!(p.flow.column_pieces(child).is_empty());

        p.flow.set_look(child, Look::new(contained(false)));
        assert_eq!(p.at(child), [0.0, before, 50.0, 100.0]);
        assert_eq!(p.flow.column_pieces(child).len(), 2);
    }
}

#[test]
fn ordinary_blocks_use_remaining_space_before_the_next_column() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO; 2],
        fills: true,
        ..sized(100.0, 140.0)
    });
    p.add(p.root, sized(50.0, 100.0));
    let last = p.add(p.root, sized(50.0, 100.0));
    assert_eq!(p.at(last), [0.0, 100.0, 50.0, 100.0]);
    assert_eq!(
        p.flow.column_pieces(last),
        [[0.0, 0.0, 40.0], [50.0, -100.0, 60.0]]
    );
}

#[test]
fn sequential_fill_respects_explicit_breaks_without_a_fixed_height() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO; 2],
        fills: true,
        ..block()
    });
    let first = p.add(p.root, sized(50.0, 20.0));
    let second = p.add(p.root, sized(50.0, 40.0));
    assert_eq!(p.at(p.root)[3], 60.0);
    assert_eq!(p.at(second)[..2], [0.0, 20.0]);
    let forced = |h| Style {
        column_breaks: [true, true],
        ..sized(50.0, h)
    };
    p.flow.set_look(first, Look::new(forced(20.0)));
    p.flow.set_look(second, Look::new(forced(40.0)));
    let third = p.add(p.root, forced(100.0));
    assert_eq!(p.at(p.root)[3], 100.0);
    assert_eq!(p.at(second)[..2], [50.0, 0.0]);
    assert_eq!(p.at(third)[..2], [100.0, 0.0]);
}

#[test]
fn last_flex_line_propagates_nested_break_and_clears_it_on_relayout() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO; 2],
        fills: true,
        ..sized(100.0, 100.0)
    });
    let flex = p.add(
        p.root,
        Style {
            display: Display::Flex,
            ..block()
        },
    );
    let item = p.add(flex, block());
    let child = p.add(
        item,
        Style {
            column_breaks: [false, true],
            ..sized(50.0, 30.0)
        },
    );
    let next = p.add(p.root, sized(50.0, 40.0));
    assert_eq!(p.at(next)[..2], [50.0, 0.0]);
    p.flow.set_look(child, Look::new(sized(50.0, 30.0)));
    assert_eq!(p.at(next)[..2], [0.0, 30.0]);
}

#[test]
fn unsplit_float_margins_contribute_to_balanced_column_height() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO; 2],
        ..block()
    });
    p.add(
        p.root,
        Style {
            float: Float::Left,
            ignores_contents: [true; 2],
            margin: [Len::Px(40.0), Len::ZERO, Len::Px(40.0), Len::ZERO],
            ..sized(20.0, 20.0)
        },
    );
    assert_eq!(p.at(p.root)[3], 100.0);
}

#[test]
fn an_indivisible_item_moves_without_shortening_other_flex_tracks() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO; 2],
        fills: true,
        ..sized(100.0, 100.0)
    });
    let flex = p.add(
        p.root,
        Style {
            display: Display::Flex,
            ..block()
        },
    );
    let first = p.add(flex, block());
    let fixed = |height| Style {
        ignores_contents: [true; 2],
        ..sized(25.0, height)
    };
    p.add(first, fixed(80.0));
    let pushed = p.add(first, fixed(30.0));
    let tall = p.add(flex, sized(25.0, 200.0));
    assert_eq!(p.at(pushed)[..2], [50.0, 0.0]);
    assert_eq!(
        p.flow.column_pieces(tall),
        [[0., 0., 100.], [50., 0., 100.]]
    );
}

#[test]
fn a_grid_item_at_the_outer_edge_can_force_a_column_break() {
    let mut p = Page::new(Style {
        columns: Some((Some(2), None)),
        gap: [Len::ZERO; 2],
        fills: true,
        ..sized(100.0, 100.0)
    });
    let grid = p.add(
        p.root,
        Style {
            display: Display::Grid,
            ..block()
        },
    );
    p.add(
        grid,
        Style {
            column_breaks: [false, true],
            ..sized(50.0, 20.0)
        },
    );
    let next = p.add(p.root, sized(50.0, 30.0));
    assert_eq!(p.at(next)[..2], [50.0, 0.0]);
}

#[test]
fn a_single_monolithic_track_keeps_its_parent_whole() {
    for display in [Display::Flex, Display::Grid] {
        let mut p = Page::new(Style {
            columns: Some((Some(1), None)),
            fills: true,
            ..sized(100.0, 60.0)
        });
        let tracks = p.add(
            p.root,
            Style {
                display,
                ..sized(100.0, 100.0)
            },
        );
        p.add(
            tracks,
            Style {
                ignores_contents: [true; 2],
                ..sized(100.0, 100.0)
            },
        );
        p.flow.lay_out();
        assert!(p.flow.column_pieces(tracks).is_empty());
    }
}

#[test]
fn a_title_and_columns_of_a_box_without_a_say_for_contents_make_it_no_higher_and_no_wider() {
    let mut p = Page::new(block());
    let alone = |s: Style| Style {
        ignores_contents: [true; 2],
        ..s
    };
    let f = p.add(
        p.root,
        alone(Style {
            framed: true,
            ..sized(50.0, 1.0)
        }),
    );
    let a = p.add(
        f,
        Style {
            title: true,
            ..block()
        },
    );
    p.text(a, "abc");
    let columns = |width| {
        alone(Style {
            columns: Some((Some(3), Some(20.0))),
            gap: [Len::Px(5.0); 2],
            size: [width, Len::Auto],
            ..block()
        })
    };
    let least = p.add(p.root, columns(Len::MinContent));
    let most = p.add(p.root, columns(Len::MaxContent));
    assert_eq!(p.at(f)[3], 1.0);
    assert_eq!([p.at(least)[2], p.at(most)[2]], [0.0, 70.0]);
}

fn part(display: Display) -> Style {
    Style { display, ..block() }
}
/// A table with a row of cells in it.
fn row_of(p: &mut Page, table: Style, cells: Vec<Style>) -> (Id, Vec<Id>) {
    let t = p.add(p.root, table);
    let row = p.add(t, part(Display::Row));
    let cells = cells.into_iter().map(|c| p.add(row, c)).collect();
    (t, cells)
}

#[test]
fn a_cell_without_rows_goes_down_to_the_end_of_its_group() {
    let mut p = Page::new(block());
    let t = p.add(p.root, part(Display::Table));
    let mut first = 0;
    for i in 0..3 {
        let row = p.add(t, part(Display::Row));
        if i == 0 {
            first = p.add(row, part(Display::Cell));
            p.flow.set_spans(first, [1, 0]);
        }
        let cell = p.add(row, part(Display::Cell));
        p.text(cell, "aa");
    }
    assert_eq!(p.at(first)[3], 30.0);
}

#[test]
fn a_share_in_a_fixed_table_has_the_edges_of_its_cell_beside_it() {
    let mut p = Page::new(block());
    let mut table = part(Display::Table);
    table.size[0] = Len::Px(100.0);
    table.fixed_table = true;
    let mut plain = part(Display::Cell);
    plain.padding = [Len::ZERO, Len::Px(10.0), Len::ZERO, Len::Px(10.0)];
    let mut half = plain.clone();
    half.size[0] = Len::Part(0.5);
    let (_, cells) = row_of(&mut p, table, vec![plain.clone(), half, plain]);
    assert_eq!(p.at(cells[1])[2], 70.0);
    assert_eq!(p.at(cells[0])[2], 15.0);
}

#[test]
fn a_wide_cell_leaves_each_share_as_much_as_it_asks_for() {
    let mut p = Page::new(block());
    let mut table = part(Display::Table);
    table.size[0] = Len::Px(100.0);
    let mut most = part(Display::Cell);
    most.size[0] = Len::Part(0.9);
    let (t, cells) = row_of(&mut p, table, vec![most, part(Display::Cell)]);
    let row = p.add(t, part(Display::Row));
    let wide = p.add(row, part(Display::Cell));
    p.flow.set_spans(wide, [2, 1]);
    p.text(wide, "aaaaaaaa");
    assert_eq!(p.at(cells[0])[2], 90.0);
}

#[test]
fn a_cell_without_a_line_stays_at_the_top_and_moves_no_other() {
    let mut p = Page::new(block());
    let mut high = part(Display::Cell);
    high.size[1] = Len::Px(30.0);
    let (t, cells) = row_of(&mut p, part(Display::Table), vec![high.clone(), high]);
    let text = p.text(cells[0], "a");
    assert_eq!(p.at(t)[3], 30.0);
    assert_eq!(p.lines(text)[0][1], 0.0);
}

#[test]
fn what_scrolls_in_a_cell_is_as_high_as_the_table_makes_that() {
    let mut p = Page::new(block());
    let mut table = part(Display::Table);
    table.size[1] = Len::Px(50.0);
    let (t, cells) = row_of(&mut p, table, vec![part(Display::Cell)]);
    let mut look = block();
    look.size[1] = Len::Part(1.0);
    look.overflow = [Overflow::Scroll; 2];
    let pane = p.add(cells[0], look);
    p.add(pane, sized(10.0, 200.0));
    assert_eq!(p.at(t)[3], 50.0);
    assert_eq!(p.at(pane)[3], 50.0);
    // Where nothing says how high the table is, all of it is there.
    p.flow.set_look(t, Look::new(part(Display::Table)));
    assert_eq!(p.at(pane)[3], 200.0);
}

#[test]
fn columns_that_no_cell_begins_in_take_no_room() {
    let mut p = Page::new(block());
    let mut table = part(Display::Table);
    table.spacing = [5.0; 2];
    let mut cell = part(Display::Cell);
    cell.size[0] = Len::Px(20.0);
    let (t, cells) = row_of(&mut p, table, vec![cell.clone(), cell]);
    p.flow.set_spans(cells[0], [4, 1]);
    assert_eq!(p.at(cells[0])[2], 20.0);
    assert_eq!(p.at(t)[2], 55.0);
}

#[test]
fn a_body_takes_what_a_table_is_higher_and_the_head_stays() {
    let mut p = Page::new(block());
    let mut table = part(Display::Table);
    table.size[1] = Len::Px(90.0);
    let t = p.add(p.root, table);
    let mut groups = Vec::new();
    for display in [Display::HeadGroup, Display::RowGroup] {
        let group = p.add(t, part(display));
        let row = p.add(group, part(Display::Row));
        let cell = p.add(row, part(Display::Cell));
        p.text(cell, "a");
        groups.push(group);
    }
    assert_eq!(p.at(groups[0])[3], 10.0);
    assert_eq!(p.at(groups[1])[3], 80.0);
}

#[test]
fn a_spanning_cell_shares_height_between_nonempty_rows_first() {
    for (first, second, expected) in [
        (Len::Px(10.), Len::Auto, [60., 0.]),
        (Len::Auto, Len::Px(10.), [0., 60.]),
        (Len::Px(10.), Len::Px(10.), [30., 30.]),
        (Len::Auto, Len::Auto, [0., 60.]),
        (Len::ZERO, Len::ZERO, [0., 60.]),
    ] {
        let mut p = Page::new(block());
        let table = p.add(p.root, part(Display::Table));
        let mut row = part(Display::Row);
        row.size[1] = first;
        let top = p.add(table, row);
        p.add(top, part(Display::Cell));
        let span = p.add(top, part(Display::Cell));
        p.flow.set_spans(span, [1, 2]);
        p.add(span, sized(10., 60.));
        let bottom = p.add(table, part(Display::Row));
        let mut cell = part(Display::Cell);
        cell.size[1] = second;
        p.add(bottom, cell);
        assert_eq!([p.at(top)[3], p.at(bottom)[3]], expected);
    }
}

#[test]
fn a_row_given_a_share_can_grow_past_its_cells() {
    for (first, second, expected) in [
        (Len::Px(10.), Len::Part(0.5), [10., 50.]),
        (Len::Part(0.5), Len::Auto, [50., 10.]),
        (Len::Part(0.5), Len::Part(0.5), [30., 30.]),
    ] {
        let mut p = Page::new(block());
        let table = p.add(p.root, part(Display::Table));
        let mut row = part(Display::Row);
        row.size[1] = first;
        let top = p.add(table, row);
        let mut cell = part(Display::Cell);
        cell.size[1] = Len::Px(10.);
        p.add(top, cell.clone());
        let span = p.add(top, part(Display::Cell));
        p.flow.set_spans(span, [1, 2]);
        p.add(span, sized(10., 60.));
        let mut row = part(Display::Row);
        row.size[1] = second;
        let bottom = p.add(table, row);
        p.add(bottom, cell);
        assert_eq!([p.at(top)[3], p.at(bottom)[3]], expected);
    }
}

#[test]
fn a_cell_over_rows_leaves_those_that_are_told_their_height() {
    let mut p = Page::new(block());
    let t = p.add(p.root, part(Display::Table));
    let mut told = part(Display::Row);
    told.size[1] = Len::Px(20.0);
    let row = p.add(t, told);
    let high = p.add(row, part(Display::Cell));
    p.flow.set_spans(high, [1, 2]);
    p.add(high, sized(10.0, 60.0));
    let next = p.add(t, part(Display::Row));
    let cell = p.add(next, part(Display::Cell));
    p.text(cell, "a");
    assert_eq!(p.at(row)[3], 20.0);
    assert_eq!(p.at(next)[3], 40.0);
}

#[test]
fn a_title_stands_where_the_first_line_is_in_vertical_writing_too() {
    for from_right in [false, true] {
        let mode = Mode {
            vertical: true,
            from_right,
            reversed: false,
        };
        let mut p = Page::new(block());
        let mut frame = sized(60.0, 50.0);
        frame.mode = mode;
        frame.border = [4.0; 4];
        frame.framed = true;
        let f = p.add(p.root, frame);
        let mut title = sized(14.0, 20.0);
        title.mode = mode;
        title.title = true;
        let title = p.add(f, title);
        let mut one = sized(10.0, 10.0);
        one.mode = mode;
        let one = p.add(f, one);
        let [wide, ..] = {
            let [_, _, w, h] = p.at(f);
            [w, h]
        };
        let (at, next) = (p.at(title), p.at(one));
        let left = |r: [f32; 4]| match from_right {
            true => wide - r[0] - r[2],
            false => r[0],
        };
        assert_eq!((left(at), at[1]), (0.0, 4.0), "{from_right}");
        assert_eq!((left(next), next[1]), (14.0, 4.0), "{from_right}");
    }
}

#[test]
fn measuring_alternating_writing_modes_reuses_the_inner_sizes() {
    for depth in [7, 8, 32, 100] {
        let mut p = Page::new(block());
        let mut id = p.root;
        let mut mode = Mode::default();
        for i in 0..depth {
            mode.vertical = i % 2 == 0;
            id = p.add(id, Style { mode, ..block() });
        }
        let words = p.put(id, Kind::Text("hello".into()), Style { mode, ..along() });
        assert_eq!(p.at(p.root)[3], if mode.vertical { 50.0 } else { 10.0 });
        assert_eq!(p.lines(words).len(), 1);
        assert!(!p.flow.gave_up);
        assert!(p.flow.work <= 5 * depth, "{} boxes", p.flow.work);
        p.flow.set_kind(words, Kind::Text("hi".into()));
        assert_eq!(p.at(p.root)[3], if mode.vertical { 20.0 } else { 10.0 });
        assert_eq!(p.lines(words)[0][mode.line() + 2], 20.0);
        assert!(!p.flow.gave_up);
    }
}
