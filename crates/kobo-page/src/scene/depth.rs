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

/// So many boxes in one space are followed outward. Nobody builds more.
const MOST: usize = 32;

/// Where a point comes to be, with how near it is.
fn put(m: &M, [x, y]: [f64; 2]) -> [f64; 4] {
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
pub fn turned_away(m: &M) -> bool {
    size(&plane(m)) < 0.0
}
/// One after the way back from another.
fn within(outer: &Plane, p: &Plane) -> Option<Plane> {
    let d = size(outer);
    if d.abs() < 1e-12 {
        return None;
    }
    let o = outer;
    let part = |r: usize, c: usize| {
        let [i, j] = [(r + 1) % 3, (r + 2) % 3];
        let [k, l] = [(c + 1) % 3, (c + 2) % 3];
        (o[i][k] * o[j][l] - o[i][l] * o[j][k]) / d
    };
    let back: Plane = std::array::from_fn(|r| std::array::from_fn(|c| part(c, r)));
    Some(std::array::from_fn(|r| {
        std::array::from_fn(|c| (0..3).map(|i| back[r][i] * p[i][c]).sum())
    }))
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
        if id == PAGE {
            return None;
        }
        self.skin(id).effects.as_ref()?.turned.clone()
    }
    fn middle(&mut self, id: Id) -> [f64; 2] {
        let r = self.frames(id).first().copied().unwrap_or_default().border;
        [0, 1].map(|i| f64::from(r.at[i] + r.size[i] / 2.0))
    }
    /// The place of a box in the space it is in, if it is in one.
    fn in_space(&mut self, id: Id) -> Option<M> {
        // From the box outward as long as boxes share a space, and then from
        // the outermost one inward again.
        let mut way = vec![id];
        let mut outer = self.d.parent(id);
        let first = self.turned(outer);
        let mut around = first.clone();
        while way.len() < MOST {
            match &around {
                Some(t) if t.keeps => way.push(outer),
                _ => break,
            }
            outer = self.d.parent(outer);
            around = self.turned(outer);
        }
        let mut m = ONE;
        for (i, id) in way.iter().copied().enumerate().rev() {
            let up = self.d.parent(id);
            let seen_from = match i {
                0 => first.clone(),
                _ => self.turned(up),
            };
            if let Some((far, eye)) = seen_from.and_then(|t| t.seen_from) {
                let r = self.frames(up).first().copied().unwrap_or_default().border;
                let at = [0, 1].map(|i| f64::from(r.at[i] + eye[i].of(r.size[i])));
                let mut p = ONE;
                p[11] = -1.0 / f64::from(far.max(1.0));
                m = times(&m, &about(at, &p));
            }
            let skin = self.skin(id);
            let moves = skin.effects.as_ref().and_then(|e| e.transform.clone());
            if let Some(t) = moves.filter(|_| !self.d.is_in_lines(id)) {
                let t = self.whole(id, &t);
                m = times(&m, &t);
            }
        }
        (way.len() > 1 || first.is_some()).then_some(m)
    }
    /// How a box is moved from where it would be.
    pub(super) fn moved(&mut self, id: Id, skin: &Skin) -> Moved {
        let e = skin.effects.as_ref();
        let own = e.and_then(|e| e.transform.as_ref());
        let own = own.filter(|_| !self.d.is_in_lines(id)).cloned();
        let has_no_back = e.is_some_and(|e| e.turned.as_ref().is_some_and(|t| t.no_back));
        // Most boxes are in no space, and nothing is asked of their parents
        // but this.
        let up = self.d.parent(id);
        let is_kept = self.keeps(up);
        if own.is_none() && !has_no_back && !is_kept {
            return Moved::default();
        }
        let r = self.frames(id).first().copied().unwrap_or_default().border;
        let space = self.in_space(id);
        let m = match (&own, space) {
            (_, Some(m)) => m,
            (Some(t), None) => self.whole(id, t),
            (None, None) => return Moved::default(),
        };
        let mut p = plane(&m);
        if is_kept {
            // It is painted within its parent, which is moved already.
            let around = self.in_space(up).or_else(|| {
                let skin = self.skin(up);
                let t = skin.effects.as_ref()?.transform.clone()?;
                Some(self.whole(up, &t))
            });
            if let Some(q) = around.and_then(|o| within(&plane(&o), &p)) {
                p = q;
            }
            // What is behind the eye has no sign that tells it.
            let k = p[2][0] * f64::from(r.at[0]) + p[2][1] * f64::from(r.at[1]) + p[2][2];
            if k < 0.0 {
                p = p.map(|r| r.map(|x| -x));
            }
        }
        let middle = [0, 1].map(|i| f64::from(r.at[i] + r.size[i] / 2.0));
        let (f, lean) = tangent(&p, middle);
        let still = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let near = f.iter().zip(still).all(|(a, b)| (a - b).abs() < 1e-4);
        let good = f.iter().all(|x| x.is_finite());
        Moved {
            matrix: (good && !(near && lean.is_none())).then_some(f),
            lean: lean.filter(|_| good),
            is_away: has_no_back && turned_away(&m),
        }
    }
    /// All that moves a box, about the corner of the page.
    fn whole(&mut self, id: Id, moves: &Moves) -> M {
        let r = self.frames(id).first().copied().unwrap_or_default().border;
        let along = if moves.is_along {
            self.d.along(id)
        } else {
            None
        };
        moves.whole(r.at, r.size, along)
    }
    fn keeps(&mut self, id: Id) -> bool {
        self.turned(id).is_some_and(|t| t.keeps)
    }
    /// How near the middle of a box is, among those in one space.
    pub(super) fn nearness(&mut self, id: Id) -> f64 {
        let at = self.middle(id);
        let m = self.in_space(id).unwrap_or(ONE);
        (put(&m, at)[2] * 100.0).round() / 100.0
    }
    /// Whether what is in a box is painted by how near it is.
    pub(super) fn has_space(&mut self, id: Id) -> bool {
        self.keeps(id)
    }
}
/// A move about a place.
pub fn about(at: [f64; 2], m: &M) -> M {
    let (mut there, mut home) = (ONE, ONE);
    (there[12], there[13]) = (at[0], at[1]);
    (home[12], home[13]) = (-at[0], -at[1]);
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
