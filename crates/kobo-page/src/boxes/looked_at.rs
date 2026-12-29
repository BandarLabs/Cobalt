//! The part of a picture that `object-view-box` has the box of its element
//! show. All that asks how large the picture is by itself is told how large
//! that part is.

use crate::css::cascade;
use crate::css::compute::share;
use crate::css::decl::words;
use crate::css::props;
use crate::css::value::Env;
use kobo_dom::NodeId;
use kobo_flow::Natural;
use kobo_js::Vm;

/// Where the part begins in the picture and how large it is, both in dots of
/// the picture. `None` for the whole of it.
pub fn part(vm: &mut Vm, n: NodeId, natural: [Option<f32>; 2]) -> Option<[[f32; 2]; 2]> {
    let k = (n, 0);
    if !cascade::names(vm, k).has(props::id("object-view-box")) {
        return None;
    }
    // Without a size of its own there is nothing to take a part of.
    let [Some(w), Some(h)] = natural else {
        return None;
    };
    let said = cascade::named(vm, k, "object-view-box");
    let base = cascade::base(vm, k);
    left(&said, &base.env, [w, h])
}
/// What is left of a picture of that size with so much taken off its sides.
/// Computed styles have no other way to say it.
fn left(said: &str, env: &Env, size: [f32; 2]) -> Option<[[f32; 2]; 2]> {
    let inner = said.strip_prefix("inset(")?.strip_suffix(')')?;
    let all = words(inner);
    let mut sides = all.iter().take_while(|w| *w != "round");
    let top = sides.next()?;
    let right = sides.next().unwrap_or(top);
    let bottom = sides.next().unwrap_or(top);
    let left = sides.next().unwrap_or(right);
    let off = |t: &str, i: usize| share(t, env, f64::from(size[i])).map(|x| x as f32);
    let from = [off(left, 0)?, off(top, 1)?];
    let long = [
        size[0] - from[0] - off(right, 0)?,
        size[1] - from[1] - off(bottom, 1)?,
    ];
    // One with nothing in it counts as if it was not said.
    let is_some = long.iter().all(|x| *x > 0.0 && x.is_finite());
    is_some.then_some([from, long])
}
/// The size that a picture has by itself, as far as it is looked at.
pub fn sized(vm: &mut Vm, n: NodeId, whole: Natural) -> Natural {
    match part(vm, n, whole.size) {
        Some([_, [w, h]]) => Natural {
            size: [Some(w), Some(h)],
            ratio: Some(w / h),
            ..whole
        },
        None => whole,
    }
}

#[cfg(test)]
mod tests {
    use super::left;
    use crate::css::value::{Env, Letters};

    #[test]
    fn a_part_of_a_picture_is_what_its_sides_leave() {
        let env = Env {
            em: 16.0,
            rem: 16.0,
            lh: 20.0,
            rlh: 20.0,
            width: 800.0,
            height: 600.0,
            letters: Letters::default(),
            root_letters: Letters::default(),
            around: [800.0, 600.0],
            vertical: false,
        };
        let of = |t: &str| left(t, &env, [100.0, 200.0]);
        assert_eq!(of("none"), None);
        assert_eq!(of("inset(10px)"), Some([[10.0, 10.0], [80.0, 180.0]]));
        assert_eq!(
            of("inset(50% 0px 0px 25% round 4px)"),
            Some([[25.0, 100.0], [75.0, 100.0]])
        );
        // Nothing or less than that is left.
        assert_eq!(of("inset(100px 0px)"), None);
        assert_eq!(of("inset(150px 0px)"), None);
    }
}
