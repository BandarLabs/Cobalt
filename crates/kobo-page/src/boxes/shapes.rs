//! Which part of a box can be touched when it has round corners or a clip path.
//!
//! Many boxes are round, and nothing in the layout hangs on it. So this looks at
//! the styles only once a place in view is asked about, and only at those of
//! what lies there.

use super::along::{is_within, Around};
use super::query::Spot;
use crate::css::value::Env;
use crate::css::{cascade, grammar, props};
use crate::focus::flat_ancestors;
use crate::page::page;
use crate::rect::Rect;
use kobo_dom::NodeId;
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use std::sync::LazyLock;

const ROUND: [&str; 4] = [
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
];

pub(super) const BENT: [&str; 4] = [
    "corner-top-left-shape",
    "corner-top-right-shape",
    "corner-bottom-right-shape",
    "corner-bottom-left-shape",
];

/// What was found out about the elements around those at one place. Most of them
/// are around several.
#[derive(Default)]
pub struct Shapes(QuickMap<NodeId, Leaves>);

/// What an element leaves of a place in view.
#[derive(Clone, Copy)]
struct Leaves {
    by_clip: bool,
    by_corners: bool,
}
impl Shapes {
    /// Whether the place is still in an element once its own shape and those of
    /// all that is around it have been cut out.
    pub fn leave(&mut self, vm: &mut Vm, n: NodeId, at: (f64, f64)) -> bool {
        let all: Vec<NodeId> = flat_ancestors(page(vm), n).take(10_000).collect();
        all.into_iter().all(|a| {
            let known = self.0.get(&a).copied();
            let l = known.unwrap_or_else(|| {
                let l = leaves(vm, a, at);
                self.0.insert(a, l);
                l
            });
            l.by_clip && (l.by_corners || !takes_corners(vm, a, n))
        })
    }
}
/// The rectangle around what the `clip-path` of an element leaves, in view, and
/// `None` in it if that is nothing. `None` alone for one that cuts nothing off.
pub fn left_by_clip(vm: &mut Vm, n: NodeId) -> Option<Option<Rect>> {
    static ID: LazyLock<u16> = LazyLock::new(|| props::id("clip-path"));
    if !cascade::was_named(&[*ID]) || !page(vm).dom.is_element(n) {
        return None;
    }
    let k = (n, 0);
    let clip = cascade::value(vm, k, *ID);
    // What the drawings of a page cut out is for them to say.
    if &*clip == "none" || clip.starts_with("url(") {
        return None;
    }
    let base = cascade::base(vm, k);
    let (way, own, margin) = crate::geometry::ask(vm, |b, p| b.cut_box(p, n)).flatten()?;
    let left = super::along::bounds(&clip, base.zoom, &base.env, &own, margin)?;
    Some((left[2] > 0.0 && left[3] > 0.0).then(|| way.rect(left)))
}
/// Whether the round corners of `by` are cut off from `n` as well.
fn takes_corners(vm: &mut Vm, by: NodeId, n: NodeId) -> bool {
    let found = crate::geometry::ask(vm, |b, p| match by == n {
        // Every line of it has corners of its own.
        true => !b.is_plain_inline(p, n),
        false => b.cuts_off(p, by, n),
    });
    found.unwrap_or(false)
}
fn leaves(vm: &mut Vm, n: NodeId, at: (f64, f64)) -> Leaves {
    static IDS: LazyLock<[u16; 5]> =
        LazyLock::new(|| [ROUND[0], ROUND[1], ROUND[2], ROUND[3], "clip-path"].map(props::id));
    let mut l = Leaves {
        by_clip: true,
        by_corners: true,
    };
    let k = (n, 0);
    if !page(vm).dom.is_element(n) {
        return l;
    }
    let names = cascade::names(vm, k);
    if !IDS.iter().any(|&p| names.has(p)) {
        return l;
    }
    let Some(spot) = crate::geometry::ask(vm, |b, p| b.spot(p, n, at)).flatten() else {
        return l;
    };
    let base = cascade::base(vm, k);
    let clip = cascade::value(vm, k, IDS[4]);
    if &*clip != "none" {
        l.by_clip = match clip.starts_with("url(") {
            true => crate::svg::hit::is_in_clip_of_box(vm, n, &clip, &spot),
            false => {
                let own = Around {
                    size: spot.size,
                    border: spot.border,
                    padding: spot.padding,
                    at: [0.0; 2],
                };
                let at = [spot.at.0, spot.at.1];
                is_within(&clip, base.zoom, &base.env, &own, spot.margin, at)
            }
        };
    }
    let round = [0, 1, 2, 3].map(|i| cascade::value(vm, k, IDS[i]));
    if round.iter().any(|r| &**r != "0px") {
        let bent = BENT.map(|p| grammar::bend(&cascade::named(vm, k, p)));
        l.by_corners = is_in_round(&round.map(|r| r.to_string()), bent, &base.env, &spot);
    }
    l
}
/// Whether a place is not in what the round corners of a box leave out. What is
/// beside the box is none of theirs.
fn is_in_round(round: &[String; 4], bent: [f64; 4], env: &Env, spot: &Spot) -> bool {
    let (size, at) = (spot.size, spot.at);
    let mut radii = [[0.0; 2]; 4];
    for (r, t) in radii.iter_mut().zip(round) {
        let mut words = t.split(' ');
        let first = words.next().unwrap_or("");
        let one = |t: &str, i: usize| crate::css::compute::share(t, env, size[i]).unwrap_or(0.0);
        *r = [one(first, 0), one(words.next().unwrap_or(first), 1)];
    }
    let [a, b, c, d] = radii;
    let fits = |whole: f64, both: f64| if both > whole { whole / both } else { 1.0 };
    let by = fits(size[0], a[0] + b[0])
        .min(fits(size[0], d[0] + c[0]))
        .min(fits(size[1], a[1] + d[1]))
        .min(fits(size[1], b[1] + c[1]));
    let far = [size[0] - at.0, size[1] - at.1];
    let from = [[at.0, at.1], [far[0], at.1], far, [at.0, far[1]]];
    from.iter().zip(radii).zip(bent).all(|((p, r), bent)| {
        let r = r.map(|r| r * by);
        let is_corner = (0.0..r[0]).contains(&p[0]) && (0.0..r[1]).contains(&p[1]);
        // How far it is from the middle of the ellipse the corner would be, or
        // from the corner itself where that goes inwards.
        let [x, y] = [0, 1].map(|i| (r[i] - p[i]) / r[i]);
        let power = bent.abs().exp2();
        let sum = |x: f64, y: f64| match power.is_finite() {
            true => x.powf(power) + y.powf(power),
            false => x.max(y),
        };
        !is_corner
            || match bent < 0.0 {
                true => sum(1.0 - x, 1.0 - y) >= 1.0,
                false => sum(x, y) <= 1.0,
            }
    })
}
