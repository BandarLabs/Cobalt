use super::*;
use std::cell::Cell;

/// Lays a page out in steps that are over as soon as they may be, and tells
/// how many it took.
fn in_steps(p: &mut Page) -> u32 {
    let mut steps = 1;
    while !p.flow.lay_out_unless(Rc::new(|| true), 1) {
        steps += 1;
        assert!(steps < 100_000, "there is no end to it");
    }
    steps
}
/// Where everything is on the page. The boxes that the layout makes itself may
/// have other numbers, and what is in lines is where its pieces are.
fn all_places(p: &Page) -> Vec<(Id, [f32; 2], Place)> {
    let own = |i: &Id| !p.flow.node(*i).is_free && !matches!(p.flow.kind(*i), Kind::Anonymous);
    let all = (0..p.flow.nodes.len() as Id).filter(own);
    let one = |i: Id| {
        let mut place = p.flow.place(i).clone();
        (place.holder, place.still_in) = (PAGE, PAGE);
        if p.flow.is_in_lines(i) {
            place.at = [0.0; 2];
            return (i, place.at, place);
        }
        (i, p.flow.origin(i), place)
    };
    all.map(one).collect()
}
/// A page with something of everything, by a number.
fn mixed(seed: u32) -> Page {
    let mut state = seed.wrapping_mul(0x9E37_79B9) | 1;
    let mut dice = move |n: u32| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state % n
    };
    let mut p = Page::new(block());
    let mut open = vec![p.root];
    for i in 0..60 {
        let into = open[dice(open.len() as u32) as usize];
        if dice(3) == 0 {
            let words: String = (0..dice(40))
                .map(|w| ["ab ", "cde ", "f-g "][w as usize % 3])
                .collect();
            p.text(into, &words);
            continue;
        }
        let mut s = block();
        s.display = match dice(9) {
            0 => Display::Flex,
            1 => Display::Grid,
            2 => Display::Table,
            3 => Display::Row,
            4 => Display::Cell,
            5 => Display::InlineBlock,
            6 | 7 => Display::Inline,
            _ => Display::Block,
        };
        s.float = [Float::None, Float::None, Float::None, Float::Left][dice(4) as usize];
        if dice(9) == 0 {
            s.position = Position::Absolute;
        }
        if dice(4) == 0 {
            s.size[0] = [Len::Px(30.0), Len::Part(0.5), Len::MinContent][dice(3) as usize];
        }
        s.margin[0] = Len::Px(dice(3) as f32 * 4.0);
        s.padding[3] = Len::Px((i % 2) as f32);
        s.ends = [Ends::Full, Ends::Full, Ends::Balanced][dice(3) as usize];
        open.push(p.add(into, s));
    }
    p
}

#[test]
fn a_page_that_is_laid_out_in_steps_is_the_same_as_one_done_at_once() {
    for seed in 1..300 {
        let (mut a, mut b) = (mixed(seed), mixed(seed));
        a.flow.lay_out();
        in_steps(&mut b);
        for (a, b) in all_places(&a).into_iter().zip(all_places(&b)) {
            assert_eq!(a, b, "page {seed}");
        }
    }
}
#[test]
fn a_long_paragraph_is_done_a_few_lines_at_a_time() {
    let words = "abc de fghi ".repeat(500);
    let make = || {
        let mut p = Page::new(block());
        let inner = p.add(p.root, along());
        p.text(inner, &words);
        p.put(inner, Kind::Break, along());
        p.text(p.root, &words);
        p
    };
    let (mut a, mut b) = (make(), make());
    a.flow.lay_out();
    let asked = Rc::new(Cell::new(0));
    let mut steps = 0;
    loop {
        let before = asked.clone();
        before.set(0);
        steps += 1;
        let over = Rc::new(move || {
            before.set(before.get() + 1);
            before.get() >= 4
        });
        if b.flow.lay_out_unless(over, 1) {
            break;
        }
        assert!(asked.get() <= 5, "it goes on for long after it was told");
    }
    assert!(steps > 50, "it took only {steps} steps");
    assert_eq!(all_places(&a), all_places(&b));
}
#[test]
fn a_paragraph_that_was_broken_off_begins_anew_when_it_has_changed() {
    let mut p = Page::new(block());
    let t = p.text(p.root, &"abc de fghi ".repeat(100));
    for _ in 0..20 {
        assert!(!p.flow.lay_out_unless(Rc::new(|| true), 1));
    }
    p.flow.set_kind(t, Kind::Text("abc de".into()));
    in_steps(&mut p);
    assert_eq!(p.at(p.root), [0.0, 0.0, 100.0, 10.0]);
}
