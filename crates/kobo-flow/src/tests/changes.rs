use super::*;

/// What a page is made of: what each is in, by its number in this list, and
/// a text or how a box looks.
type Plan = Vec<(usize, Result<Style, String>)>;

fn make(plan: &Plan, view: [f32; 2]) -> (Page, Vec<Id>) {
    let mut p = Page::new(plan[0].1.clone().expect("a box"));
    let mut ids = vec![p.root];
    for (into, what) in &plan[1..] {
        let into = ids[*into];
        ids.push(match what {
            Ok(style) => p.add(into, style.clone()),
            Err(text) => p.text(into, text),
        });
    }
    p.flow.set_view(view);
    (p, ids)
}
/// What floats, has a place of its own or is in a grid is a block there, as
/// the styles of a page say.
fn fitting(plan: &Plan) -> Plan {
    use Display::*;
    let mut plan = plan.clone();
    for i in 1..plan.len() {
        let up = plan[plan[i].0].1.as_ref().map(|s| s.display);
        let is_item = matches!(up, Ok(Flex | InlineFlex | Grid | InlineGrid));
        if let Ok(s) = &mut plan[i].1 {
            if is_item || s.float != Float::None || s.position.is_out() {
                s.display = match s.display {
                    InlineFlex => Flex,
                    InlineGrid => Grid,
                    InlineTable => Table,
                    d @ (Flex | Grid | Table | FlowRoot | ListItem) => d,
                    _ => Block,
                };
            }
        }
    }
    plan
}
/// Where a box is, or where the pieces are of what is in lines.
fn place(p: &mut Page, id: Id) -> Vec<[f32; 4]> {
    p.flow.lay_out();
    match p.flow.is_in_lines(id) {
        true => p.lines(id),
        false => vec![p.at(id)],
    }
}
fn dice(seed: u32) -> impl FnMut(u32) -> u32 {
    let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
    move |n| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state % n
    }
}
fn look(dice: &mut dyn FnMut(u32) -> u32) -> Style {
    let mut s = block();
    s.display = [Display::Block, Display::Block, Display::Inline][dice(3) as usize];
    if s.display == Display::Block {
        match dice(6) {
            0 => s.columns = Some((Some(3), None)),
            1 => s.size[1] = Len::Px(dice(5) as f32 * 9.0),
            2 => s.size[0] = [Len::Px(30.0), Len::Part(0.5), Len::MinContent][dice(3) as usize],
            3 => s.position = Position::Relative,
            _ => {}
        }
        s.margin[0] = Len::Px(dice(3) as f32 * 4.0);
    }
    s
}

/// The same with lines that go down, tables in parts and what floats.
fn turned_look(dice: &mut dyn FnMut(u32) -> u32) -> Style {
    use Display::*;
    let mut s = block();
    s.display = [Block, Block, Inline, InlineBlock, Caption, Cell, Table, Row][dice(8) as usize];
    s.mode.vertical = dice(3) == 0;
    s.mode.from_right = s.mode.vertical && dice(2) == 0;
    if dice(4) == 0 && matches!(s.display, Block | Table) {
        s.float = Float::Right;
    }
    if dice(4) == 0 {
        s.size[0] = [Len::Px(30.0), Len::Part(0.5), Len::MinContent][dice(3) as usize];
    }
    if dice(6) == 0 {
        s.size[1] = [Len::Px(30.0), Len::Part(0.5), Len::MinContent][dice(3) as usize];
    }
    s
}
/// Boxes of every kind.
fn any_look(dice: &mut dyn FnMut(u32) -> u32) -> Style {
    use Display::*;
    const ALL: [Display; 20] = [
        Block,
        Block,
        Block,
        Inline,
        Inline,
        InlineBlock,
        FlowRoot,
        ListItem,
        Flex,
        InlineFlex,
        Grid,
        InlineGrid,
        Table,
        InlineTable,
        RowGroup,
        Row,
        Cell,
        Cell,
        Caption,
        Block,
    ];
    let long = |dice: &mut dyn FnMut(u32) -> u32| match dice(7) {
        0 => Len::Px(30.0),
        1 => Len::Part(0.5),
        2 => Len::MinContent,
        3 => Len::MaxContent,
        4 => Len::FitContent,
        5 => Len::Stretch,
        _ => Len::Px(55.0),
    };
    let mut s = block();
    s.display = ALL[dice(20) as usize];
    for axis in 0..2 {
        if dice(4) == 0 {
            s.size[axis] = long(dice);
        }
        if dice(9) == 0 {
            s.min[axis] = long(dice);
        }
        if dice(9) == 0 {
            s.max[axis] = long(dice);
        }
    }
    match dice(12) {
        0 => s.float = Float::Left,
        1 => s.float = Float::Right,
        2 => s.position = Position::Absolute,
        3 => s.position = Position::Relative,
        _ => {}
    }
    match dice(12) {
        0 => s.overflow = [Overflow::Hidden; 2],
        1 => s.overflow = [Overflow::Scroll; 2],
        2 => s.columns = Some((Some(2), None)),
        3 => s.align = TextAlign::Center,
        4 => s.border_box = true,
        5 => s.ratio = Some((2.0, false)),
        6 => s.mode.vertical = true,
        7 => {
            s.clear = Clear {
                left: true,
                right: true,
            }
        }
        8 => s.unbroken = true,
        _ => {}
    }
    for side in 0..4 {
        if dice(8) == 0 {
            s.margin[side] = [Len::Px(4.0), Len::Auto, Len::Px(-3.0)][dice(3) as usize];
        }
        if dice(10) == 0 {
            s.padding[side] = Len::Px(5.0);
        }
        if s.position == Position::Absolute && dice(2) == 0 {
            s.inset[side] = Len::Px(7.0);
        }
    }
    if dice(2) == 0 {
        s.tracks = Some(Rc::new(tracks(dice)));
    }
    s.vertical_align = [
        VerticalAlign::Baseline,
        VerticalAlign::Middle,
        VerticalAlign::Top,
        VerticalAlign::Bottom,
    ][dice(4) as usize];
    s
}
/// What flex boxes and grids go by, and what is in them.
fn tracks(dice: &mut dyn FnMut(u32) -> u32) -> Tracks {
    use crate::style::{AlignContent, AlignItems, FlexDirection, FlexWrap, List, Most, Track};
    let items = |dice: &mut dyn FnMut(u32) -> u32| {
        let all = [
            AlignItems::Start,
            AlignItems::End,
            AlignItems::Center,
            AlignItems::Stretch,
            AlignItems::Baseline,
        ];
        all.get(dice(12) as usize).copied()
    };
    let content = |dice: &mut dyn FnMut(u32) -> u32| {
        let all = [
            AlignContent::Center,
            AlignContent::End,
            AlignContent::Stretch,
            AlignContent::SpaceBetween,
        ];
        all.get(dice(10) as usize).copied()
    };
    let template = |dice: &mut dyn FnMut(u32) -> u32| {
        let all = [
            Track::AUTO,
            Track {
                least: Len::Px(20.0),
                most: Most::Part(1.0),
            },
            Track {
                least: Len::Auto,
                most: Most::Part(1.0),
            },
            Track {
                least: Len::MinContent,
                most: Most::Is(Len::Part(0.5)),
            },
        ];
        let tracks: Vec<Track> = (0..dice(4)).map(|_| all[dice(4) as usize]).collect();
        let names = vec![Vec::new(); tracks.len() + 1];
        crate::style::Template {
            before: List { tracks, names },
            ..Default::default()
        }
    };
    let spot = |dice: &mut dyn FnMut(u32) -> u32| match dice(8) {
        0 => Spot::Line(1 + dice(2) as i32),
        1 => Spot::Span(2),
        _ => Spot::Auto,
    };
    Tracks {
        direction: [
            FlexDirection::Row,
            FlexDirection::Column,
            FlexDirection::RowReverse,
        ][dice(3) as usize],
        wrap: [FlexWrap::NoWrap, FlexWrap::Wrap, FlexWrap::WrapReverse][dice(3) as usize],
        grow: dice(3) as f32,
        shrink: dice(2) as f32,
        basis: [Len::Auto, Len::ZERO, Len::Px(30.0), Len::Part(0.5)][dice(4) as usize],
        order: dice(3) as i32,
        align_items: items(dice),
        align_self: items(dice),
        justify_items: items(dice),
        justify_self: items(dice),
        align_content: content(dice),
        justify_content: content(dice),
        rows: template(dice),
        columns: template(dice),
        by_column: dice(4) == 0,
        dense: dice(4) == 0,
        row: [spot(dice), spot(dice)],
        column: [spot(dice), spot(dice)],
        ..Tracks::default()
    }
}

#[test]
fn a_page_with_columns_that_has_changed_is_the_same_as_one_made_anew() {
    changed_is_as_anew(6000, look);
}
#[test]
fn a_page_with_lines_that_go_down_that_has_changed_is_the_same_as_one_made_anew() {
    changed_is_as_anew(6000, turned_look);
}
#[test]
fn a_page_of_every_kind_of_box_that_has_changed_is_the_same_as_one_made_anew() {
    changed_is_as_anew(10000, any_look);
}
/// Something that happens to a page: another window, or another look or text.
#[derive(Clone, Debug)]
enum Change {
    View([f32; 2]),
    Set(usize, Box<Result<Style, String>>),
}
type Case = (Plan, Vec<(Change, u32)>);
/// Where a box of a page that changed is not where it is in one made anew.
fn fault(case: &Case) -> Option<String> {
    let mut plan = case.0.clone();
    let mut view = [100.0, 100.0];
    let (mut old, ids) = make(&fitting(&plan), view);
    old.flow.lay_out();
    for (change, breaks) in &case.1 {
        match change {
            Change::View(v) => {
                view = *v;
                old.flow.set_view(view);
            }
            Change::Set(i, what) => {
                plan[*i].1 = (**what).clone();
                for (id, (_, what)) in ids.iter().zip(fitting(&plan)) {
                    match what {
                        Ok(s) => old.flow.set_look(*id, Look::new(s)),
                        Err(t) => old.flow.set_kind(*id, Kind::Text(t.as_str().into())),
                    }
                }
            }
        }
        // A script may be ended while it waits for this.
        let left = std::cell::Cell::new(*breaks);
        let over = std::rc::Rc::new(move || {
            left.set(left.get().saturating_sub(1));
            left.get() == 0
        });
        old.flow.lay_out_unless(over, 1);
        let (mut new, others) = make(&fitting(&plan), view);
        for (i, (a, b)) in ids.iter().zip(&others).enumerate() {
            let [was, is] = [place(&mut old, *a), place(&mut new, *b)];
            if was != is {
                return Some(format!("box {i} is at {was:?} and not at {is:?}"));
            }
        }
    }
    None
}
fn changed_is_as_anew(most: u32, look: impl Fn(&mut dyn FnMut(u32) -> u32) -> Style) {
    for seed in 1..most {
        let mut dice = dice(seed);
        let many = 3 + dice(9) as usize;
        let mut plan: Plan = vec![(0, Ok(block()))];
        let what = |dice: &mut dyn FnMut(u32) -> u32, is_box: bool| {
            if is_box {
                Ok(look(dice))
            } else {
                let all = (0..dice(20)).map(|w| ["ab ", "cde ", "f "][w as usize % 3]);
                Err(all.collect())
            }
        };
        for _ in 0..many {
            let boxes: Vec<usize> = (0..plan.len()).filter(|i| plan[*i].1.is_ok()).collect();
            let into = boxes[dice(boxes.len() as u32) as usize];
            let is_box = dice(3) != 0;
            plan.push((into, what(&mut dice, is_box)));
        }
        let changes = (0..4)
            .map(|_| {
                let c = match dice(3) {
                    0 => Change::View([[100.0, 60.0, 200.0][dice(3) as usize], 100.0]),
                    _ => {
                        let i = 1 + dice(many as u32) as usize;
                        Change::Set(i, Box::new(what(&mut dice, plan[i].1.is_ok())))
                    }
                };
                (c, dice(12))
            })
            .collect();
        let case = (plan, changes);
        if let Some(what) = fault(&case) {
            panic!("page {seed}: {what} in {case:#?}");
        }
    }
}
#[test]
fn a_block_in_columns_that_lost_its_text_is_as_high_as_one_that_had_none() {
    let mut around = block();
    around.columns = Some((Some(2), None));
    let mut inner = block();
    inner.margin[0] = Len::Px(-3.0);
    inner.padding[2] = Len::Px(5.0);
    let plan = vec![
        (0, Ok(block())),
        (0, Ok(around)),
        (1, Ok(inner)),
        (2, Err("ab ".to_owned())),
    ];
    let gone = Change::Set(3, Box::new(Err(String::new())));
    assert_eq!(fault(&(plan, vec![(gone, 0)])), None);
}
#[test]
fn columns_are_as_high_as_the_floats_in_them_after_the_cut() {
    use crate::style::{Clear, Float};
    let mut around = block();
    around.columns = Some((Some(2), None));
    around.gap[1] = Len::Px(0.0);
    let mut side = sized(20.0, 10.0);
    side.float = Float::Left;
    let mut below = block();
    below.clear = Clear {
        left: true,
        right: true,
    };
    let mut p = Page::new(block());
    let columns = p.add(p.root, around);
    let mut all = Vec::new();
    for _ in 0..4 {
        let mut whole = block();
        whole.unbroken = true;
        let item = p.add(columns, whole);
        all.push(p.add(item, side.clone()));
        p.add(item, below.clone());
    }
    let after = p.add(p.root, sized(20.0, 10.0));
    let tops: Vec<_> = all.iter().map(|&k| p.at(k)).collect();
    assert_eq!(tops[1], [0.0, 10.0, 20.0, 10.0]);
    assert_eq!(tops[2], [50.0, 0.0, 20.0, 10.0]);
    assert_eq!(p.at(columns), [0.0, 0.0, 100.0, 20.0]);
    assert_eq!(p.at(after), [0.0, 20.0, 20.0, 10.0]);
}
/// Columns that are filled one after the other, and what asks for breaks.
fn filled_look(dice: &mut dyn FnMut(u32) -> u32) -> Style {
    use Display::*;
    let mut s = block();
    s.display = [Block, Block, Block, Inline, FlowRoot, Flex, InlineBlock][dice(7) as usize];
    if dice(3) == 0 {
        s.size[1] = Len::Px(dice(8) as f32 * 7.0);
    }
    match dice(8) {
        0 | 1 => {
            s.display = Block;
            s.columns = Some((Some(3), None));
            s.gap[1] = Len::ZERO;
            s.fills = true;
            s.size[1] = Len::Px(30.0);
        }
        2 => s.position = Position::Relative,
        3 => s.position = Position::Absolute,
        4 => s.float = Float::Left,
        5 => s.overflow = [Overflow::Clip; 2],
        6 => s.ignores_contents = [true; 2],
        _ => {}
    }
    match dice(8) {
        0 => s.column_breaks[0] = true,
        1 => s.column_breaks[1] = true,
        2 => s.avoid_column_before = true,
        3 => s.avoid_column_after = true,
        4 => s.unbroken = true,
        5 => s.kept = [3, 1],
        _ => {}
    }
    for side in [0, 2] {
        if dice(4) == 0 {
            s.margin[side] = Len::Px([4.0, 12.0, -3.0][dice(3) as usize]);
        }
        if dice(6) == 0 {
            s.padding[side] = Len::Px(5.0);
        }
        if s.position == Position::Absolute && dice(3) == 0 {
            s.inset[side] = Len::Px(7.0);
        }
    }
    if dice(9) == 0 {
        s.clear.left = true;
    }
    s
}
#[test]
fn a_page_with_filled_columns_that_has_changed_is_the_same_as_one_made_anew() {
    changed_is_as_anew(6000, filled_look);
}
