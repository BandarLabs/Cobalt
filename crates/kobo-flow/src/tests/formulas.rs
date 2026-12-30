use super::*;
use crate::sums::{Far, Part, Shares, Sum};

/// A font that says how far the parts of a formula stand from each other.
#[derive(Debug)]
struct Says;
impl Fonts for Says {
    fn metrics(&self, font: &Font) -> Metrics {
        Square.metrics(font)
    }
    fn width(&self, font: &Font, text: &str) -> f32 {
        Square.width(font, text)
    }
    fn formula(&self, _font: &Font) -> Option<Shares> {
        Some(Shares::of_text(0.8, 0.1, [0.2, 0.4]))
    }
}

/// How far apart the letters of a formula of this kind are, across and down.
fn apart(fonts: Rc<dyn Fonts>, part: Part, open: bool, letters: usize) -> Vec<[f32; 2]> {
    let mut flow = Flow::new(fonts);
    flow.set_view([100.0, 100.0]);
    let mut add = |kind, style, part| {
        let id = flow.add(kind, Look::new(style));
        let cramped = false;
        let sum = |part| Sum {
            part,
            open,
            cramped,
        };
        flow.set_sum(id, Option::map(part, sum));
        id
    };
    let root = add(Kind::Box, block(), None);
    let stands = Style {
        display: Display::InlineBlock,
        ..block()
    };
    let whole = add(Kind::Box, stands, Some(Part::Whole));
    let one = add(Kind::Box, block(), Some(part));
    let mut all = Vec::new();
    let mut words = Vec::new();
    for _ in 0..letters {
        all.push(add(Kind::Box, block(), Some(Part::Letters)));
        words.push(add(Kind::Text("x".into()), along(), None));
    }
    for (&a, &w) in all.iter().zip(&words) {
        flow.set_kids(a, vec![w]);
    }
    flow.set_kids(one, all.clone());
    flow.set_kids(whole, vec![one]);
    flow.set_kids(root, vec![whole]);
    flow.set_root(Some(root));
    let at = |flow: &mut Flow| -> Vec<[f32; 2]> {
        flow.lay_out();
        all.iter().map(|&a| flow.origin(a)).collect()
    };
    let at = at(&mut flow);
    at.windows(2)
        .map(|w| [w[1][0] - w[0][0], w[1][1] - w[0][1]])
        .collect()
}
fn is_like(got: &[[f32; 2]], want: &[[f32; 2]]) {
    let is_near = |(a, b): (&[f32; 2], &[f32; 2])| (0..2).all(|i| (a[i] - b[i]).abs() < 0.1);
    let all = got.len() == want.len() && got.iter().zip(want).all(is_near);
    assert!(all, "{got:?} {want:?}");
}

#[test]
fn a_fraction_has_the_distances_its_font_asks_for() {
    let lines = |line, open| apart(Rc::new(Says), Part::Fraction(line), open, 2);
    // Two below the upper letter, eight above the lower one, the line and two
    // gaps as wide as that, or three times as wide where there is room.
    is_like(&lines(None, false), &[[0.0, 13.0]]);
    is_like(&lines(None, true), &[[0.0, 17.0]]);
    is_like(&lines(Some(Far::Share(2.0)), false), &[[0.0, 14.0]]);
    is_like(&lines(Some(Far::Px(3.0)), false), &[[0.0, 15.0]]);
    // Without a line there is one gap, of three or of seven lines.
    is_like(&lines(Some(Far::Px(0.0)), false), &[[0.0, 13.0]]);
    is_like(&lines(Some(Far::Px(0.0)), true), &[[0.0, 17.0]]);
}
#[test]
fn what_is_raised_and_lowered_goes_as_far_as_its_font_asks_for() {
    let two = |part, letters| apart(Rc::new(Says), part, false, letters);
    // Neither ends further from the end of a letter than that asks for, which
    // here is on the line of it.
    is_like(&two(Part::Scripts([true, false]), 2), &[[10.0, 2.0]]);
    is_like(&two(Part::Scripts([false, true]), 2), &[[10.0, -8.0]]);
    // Both together give way until four lines are between them.
    let both = two(Part::Scripts([true, true]), 3);
    assert!((both[1][1] + 14.0).abs() < 0.1 && both[1][0].abs() < 0.1);
    // With one too many they are nothing but a row.
    is_like(
        &two(Part::Scripts([true, false]), 3),
        &[[10.0, 0.0], [10.0, 0.0]],
    );
}
