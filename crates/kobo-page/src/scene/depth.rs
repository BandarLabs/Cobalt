//! Boxes that stand in space: cards that are turned over, covers that lean.
//!
//! What is painted is flat, so every box in space is laid onto the page as it
//! is seen from the front. Boxes that keep their children in one space with
//! them hand them their place in it. A box that shows its back and is said to
//! have none is not painted at all: without that the back of a card lies over
//! its front, and mirrored.

use super::skin::{Moves, Skin, Turned};
use super::Painter;
use crate::css::matrix::{times, M, ONE};
use kobo_dom::NodeId;
use kobo_flow::{Id, PAGE};
use kobo_paint::scene::Lean;

/// Where a point comes to be, with how near it is.
pub(super) fn put(m: &M, [x, y]: [f64; 2]) -> [f64; 4] {
    std::array::from_fn(|i| m[i] * x + m[4 + i] * y + m[12 + i])
}
/// What of a place in space is seen from the front: three rows of three.
type Plane = [[f64; 3]; 3];
fn plane(m: &M) -> Plane {
    [[0, 4, 12], [1, 5, 13], [3, 7, 15]].map(|r| r.map(|i| m[i]))
}
fn minor([_, b, c]: &Plane, i: usize, j: usize) -> f64 {
    b[i] * c[j] - b[j] * c[i]
}
fn size(p: &Plane) -> f64 {
    p[0][0] * minor(p, 1, 2) - p[0][1] * minor(p, 0, 2) + p[0][2] * minor(p, 0, 1)
}
/// A flat move that is right at a point, and how the rest leans away from it.
/// Of what is behind the eye nothing is left.
fn tangent(p: &Plane, at: [f64; 2]) -> ([f32; 6], Option<Lean>) {
    let [x, y, w] = p.map(|r| r[0] * at[0] + r[1] * at[1] + r[2]);
    if w < 1e-3 {
        return ([0.0; 6], None);
    }
    let [x, y] = [x / w, y / w];
    let a = (p[0][0] - x * p[2][0]) / w;
    let b = (p[1][0] - y * p[2][0]) / w;
    let c = (p[0][1] - x * p[2][1]) / w;
    let d = (p[1][1] - y * p[2][1]) / w;
    let e = x - a * at[0] - c * at[1];
    let f = y - b * at[0] - d * at[1];
    let by = [p[2][0] / w, p[2][1] / w].map(|x| x as f32);
    // Less than this moves nothing by a pixel.
    let leans = by.iter().any(|x| x.abs() > 1e-6);
    let lean = Lean {
        at: at.map(|x| x as f32),
        by,
    };
    ([a, b, c, d, e, f].map(|x| x as f32), leans.then_some(lean))
}
pub fn flat(m: &M, at: [f64; 2]) -> [f32; 6] {
    tangent(&plane(m), at).0
}
/// Whether the eye looks at the back of a box. One that is only mirrored shows
/// its front all the same, and one that is turned inside out does not.
pub fn turned_away(m: &M) -> bool {
    size(&plane(m)) * swell(m) < 0.0
}
/// Whether a box has any width and height as it is seen.
pub(super) fn is_seen(m: &M) -> bool {
    size(&plane(m)).abs() > 1e-9
}
/// Whether there is no way back from a move, as from one that makes all flat.
/// Nothing of a box is painted then, also not from its edge.
pub(super) fn is_nothing(m: &M) -> bool {
    let size = swell(m);
    size == 0.0 || !size.is_finite()
}
/// By how much a move makes everything larger, which is less than nothing where
/// it mirrors it.
fn swell(m: &M) -> f64 {
    let whole = |i: usize, j: usize| m[i] * m[4 + j] - m[j] * m[4 + i];
    let rest = |i: usize, j: usize| m[8 + i] * m[12 + j] - m[8 + j] * m[12 + i];
    whole(0, 1) * rest(2, 3) - whole(0, 2) * rest(1, 3)
        + whole(0, 3) * rest(1, 2)
        + whole(1, 2) * rest(0, 3)
        - whole(1, 3) * rest(0, 2)
        + whole(2, 3) * rest(0, 1)
}
/// How a box is painted that stands in space.
#[derive(Clone, Copy, Default)]
pub(super) struct Moved {
    pub matrix: Option<[f32; 6]>,
    pub lean: Option<Lean>,
    /// It shows its back, which is not to be seen.
    pub is_away: bool,
}

impl Painter<'_, '_> {
    fn turned(&mut self, id: Id) -> Option<Turned> {
        // What stands on a line is no box that could lean.
        if id == PAGE || self.d.is_in_lines(id) {
            return None;
        }
        self.skin(id).effects.as_ref()?.turned.clone()
    }
    /// What moves a box itself.
    pub(super) fn own_move(&mut self, id: Id) -> Option<M> {
        let skin = self.skin(id);
        let own = skin.effects.as_ref()?.transform.clone()?;
        (!self.d.is_in_lines(id)).then(|| self.whole(id, &own))
    }
    /// How what is in a box is seen by the eye that is over it.
    pub(super) fn lens(&mut self, id: Id) -> Option<M> {
        let (far, eye) = self.turned(id)?.seen_from?;
        let r = self.frames(id).first().copied().unwrap_or_default().border;
        let at = [0, 1].map(|i| f64::from(r.at[i] + eye[i].of(r.size[i])));
        let mut p = ONE;
        p[11] = -1.0 / f64::from(far.max(1.0));
        Some(about(at, &p))
    }
    /// All that moves a box which shares no space with the one around it.
    pub(super) fn full(&mut self, id: Id) -> M {
        let own = self.own_move(id).unwrap_or(ONE);
        let up = self.d.parent(id);
        self.lens(up).map_or(own, |eye| times(&eye, &own))
    }
    /// How a box is moved from where it would be. What shares the space of the
    /// box around it is a sheet of its own, unless it lies flat in that.
    pub(super) fn moved(&mut self, id: Id, skin: &Skin) -> Moved {
        let e = skin.effects.as_ref();
        let own = e
            .is_some_and(|e| e.transform.is_some() || e.turned.as_ref().is_some_and(|t| t.no_back));
        if !own || self.d.is_in_lines(id) {
            return Moved::default();
        }
        let m = self.full(id);
        self.laid(id, &m)
    }
    /// How a box is laid onto the page that all of this moves.
    pub(super) fn laid(&mut self, id: Id, m: &M) -> Moved {
        let skin = self.skin(id);
        let turned = skin.effects.as_ref().and_then(|e| e.turned.as_ref());
        let is_away = turned.is_some_and(|t| t.no_back) && turned_away(m);
        let r = self.frames(id).first().copied().unwrap_or_default().border;
        let middle = [0, 1].map(|i| f64::from(r.at[i] + r.size[i] / 2.0));
        let (f, lean) = tangent(&plane(m), middle);
        let still = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let near = f.iter().zip(still).all(|(a, b)| (a - b).abs() < 1e-4);
        let good = f.iter().all(|x| x.is_finite());
        Moved {
            matrix: (good && !(near && lean.is_none())).then_some(f),
            lean: lean.filter(|_| good),
            is_away: is_away || is_nothing(m),
        }
    }
    /// All that moves a box, about the corner of the page.
    fn whole(&mut self, id: Id, moves: &Moves) -> M {
        let f = self.frames(id).first().copied().unwrap_or_default();
        let r = match moves.by_content {
            true => f.area(super::skin::Area::Content),
            false => f.border,
        };
        let along = if moves.is_along {
            self.d.along(id)
        } else {
            None
        };
        moves.whole(r.at, r.size, along)
    }
    pub(super) fn keeps(&mut self, id: Id) -> bool {
        self.turned(id).is_some_and(|t| t.keeps)
    }
}
/// A move about a place.
pub fn about(at: [f64; 2], m: &M) -> M {
    about_in([at[0], at[1], 0.0], m)
}
/// The same about a place that may be in front of the page.
pub fn about_in(at: [f64; 3], m: &M) -> M {
    let (mut there, mut home) = (ONE, ONE);
    there[12..15].copy_from_slice(&at);
    home[12..15].copy_from_slice(&at.map(|x| -x));
    times(&times(&there, m), &home)
}

/// Whether an element keeps what is in it in one space with itself. What is
/// painted as one, or cut off, is flat, whatever it says.
pub(crate) fn keeps_space(vm: &mut kobo_js::Vm, k: crate::css::cascade::Key) -> bool {
    use crate::css::{cascade, props};
    let names = cascade::names(vm, k);
    if !names.has(props::id("transform-style"))
        || &*cascade::named(vm, k, "transform-style") != "preserve-3d"
    {
        return false;
    }
    const FLAT: [(&str, &str); 10] = [
        ("opacity", "1"),
        ("filter", "none"),
        ("backdrop-filter", "none"),
        ("clip", "auto"),
        ("clip-path", "none"),
        ("mask-image", "none"),
        ("mix-blend-mode", "normal"),
        ("isolation", "auto"),
        ("view-transition-name", "none"),
        ("overflow-x", "visible"),
    ];
    let mut all = FLAT.iter();
    all.all(|(name, usual)| {
        !names.has(props::id(name)) || {
            let v = cascade::named(vm, k, name);
            &*v == *usual || *name == "overflow-x" && &*v == "clip"
        }
    })
}
/// Whether the space of the element around one goes on in it.
pub(super) fn is_kept(vm: &mut kobo_js::Vm, n: NodeId) -> bool {
    use crate::css::cascade;
    let Some(up) = crate::page::page(vm).dom.composed_parent(n) else {
        return false;
    };
    crate::page::page(vm).dom.element(up).is_some()
        && &*cascade::named(vm, (up, 0), "transform-style") == "preserve-3d"
}
