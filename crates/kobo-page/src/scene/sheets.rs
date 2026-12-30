//! Boxes that share one space: what of them lies over what.
//!
//! Each of them is a sheet. They are painted from the furthest to the nearest,
//! and one that goes through another is cut in two where they meet. How they
//! were written only counts for those that lie in one plane.

use super::depth::{self, Moved};
use super::order::Work;
use super::Painter;
use crate::css::matrix::{times, M, ONE};
use kobo_flow::{Id, PAGE};
use kobo_paint::scene::{Item, Layer};

/// What of a box is on a sheet. Those behind it by their `z-index` are between
/// its background and all else that is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    All,
    Ground,
    Rest,
}
type Corners = Vec<[f64; 2]>;
#[derive(Clone, Debug)]
pub struct Sheet {
    pub(super) id: Id,
    pub(super) part: Part,
    /// Where all that is in the box goes.
    m: M,
    /// The box itself, or what is left of it, to tell its side by.
    seen: Corners,
    /// The part of the plane that is painted, if it is not all of it.
    cut: Option<Corners>,
}
impl Sheet {
    pub(super) fn corners(&self) -> Option<Vec<[f32; 2]>> {
        let cut = self.cut.as_ref()?;
        Some(cut.iter().map(|p| p.map(|x| x as f32)).collect())
    }
}
/// How deep boxes in one space may lie in each other. This goes by the stack.
const DEEP: usize = 200;
/// More sheets are not put in order, but painted as they come.
const MANY: usize = 200;
/// No page has more, and one that does leaves them out.
const MOST: usize = 5_000;
/// Nearer than this two sheets lie in one plane, in pixels.
const NEAR: f64 = 0.01;

/// What tells how far in front of a plane another place is, as one number for
/// each step across, for each step down, and for the corner.
struct Side([f64; 3]);
impl Side {
    /// How far each place on one sheet is in front of the plane of another.
    /// `None` for a plane that is looked at along its edge.
    fn of(on: &M, plane: &M) -> Option<Side> {
        // The one direction in which nothing of the plane goes.
        let [a, b, c] = [0, 4, 12].map(|i| [plane[i], plane[i + 1], plane[i + 2], plane[i + 3]]);
        let out = |i: usize| {
            let r: Vec<usize> = (0..4).filter(|k| *k != i).collect();
            let of = |x: usize, y: usize| b[r[x]] * c[r[y]] - b[r[y]] * c[r[x]];
            let d = a[r[0]] * of(1, 2) - a[r[1]] * of(0, 2) + a[r[2]] * of(0, 1);
            if i % 2 == 0 {
                d
            } else {
                -d
            }
        };
        let n = [out(0), out(1), out(2), out(3)];
        // The eye is far out in the third direction.
        if n[2].abs() < 1e-9 || !n.iter().all(|x| x.is_finite()) {
            return None;
        }
        let far = |i: usize| (0..4).map(|k| n[k] / n[2] * on[i + k]).sum::<f64>();
        Some(Side([far(0), far(4), far(12)]))
    }
    fn at(&self, [x, y]: [f64; 2]) -> f64 {
        self.0[0] * x + self.0[1] * y + self.0[2]
    }
    /// The nearest and the furthest of some places.
    fn span(&self, all: &[[f64; 2]]) -> [f64; 2] {
        let far = all.iter().map(|p| self.at(*p));
        far.fold([f64::MAX, f64::MIN], |[a, b], x| [a.min(x), b.max(x)])
    }
    /// What of a shape without dents is in front, or behind.
    fn cut(&self, all: &[[f64; 2]], front: bool) -> Corners {
        let sign = if front { 1.0 } else { -1.0 };
        let mut out = Vec::with_capacity(all.len() + 1);
        for (i, &a) in all.iter().enumerate() {
            let b = all[(i + 1) % all.len()];
            let (x, y) = (sign * self.at(a), sign * self.at(b));
            if x >= 0.0 {
                out.push(a);
            }
            if (x > 0.0 && y < 0.0) || (x < 0.0 && y > 0.0) {
                let t = x / (x - y);
                out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        out
    }
}
/// The sheets from the furthest to the nearest one.
fn in_order(all: Vec<Sheet>) -> Vec<Sheet> {
    // What is behind the eye is on no side of anything.
    let is_seen = |s: &Sheet| s.seen.iter().all(|p| depth::put(&s.m, *p)[3] > 1e-3);
    if all.len() > MANY || !all.iter().all(is_seen) {
        return as_near(all);
    }
    let mut room = 2 * MANY;
    let mut out = Vec::with_capacity(all.len());
    let mut work = vec![Ok(all)];
    while let Some(next) = work.pop() {
        let mut group = match next {
            Ok(g) => g,
            Err(done) => {
                out.extend::<Vec<Sheet>>(done);
                continue;
            }
        };
        if group.len() < 2 {
            out.append(&mut group);
            continue;
        }
        let (mut behind, mut same, mut front) = (Vec::new(), Vec::new(), Vec::new());
        let plane = pivot(&group);
        let m = group[plane].m;
        for (i, s) in group.into_iter().enumerate() {
            let Some(side) = Side::of(&s.m, &m).filter(|_| i != plane) else {
                same.push(s);
                continue;
            };
            let [from, to] = side.span(&s.seen);
            if from >= -NEAR && to <= NEAR {
                same.push(s);
            } else if from >= -NEAR {
                front.push(s);
            } else if to <= NEAR {
                behind.push(s);
            } else if room == 0 {
                match from + to > 0.0 {
                    true => front.push(s),
                    false => behind.push(s),
                }
            } else {
                room -= 1;
                let whole = s.cut.clone().unwrap_or_else(|| wide(&s.seen));
                let part = |is_front| Sheet {
                    seen: side.cut(&s.seen, is_front),
                    cut: Some(side.cut(&whole, is_front)),
                    ..s.clone()
                };
                behind.push(part(false));
                front.push(part(true));
            }
        }
        // The last one that is put on the list is done first.
        work.push(Ok(front));
        work.push(Err(same));
        work.push(Ok(behind));
    }
    out
}
/// The sheet by whose plane the fewest others have to be cut.
fn pivot(group: &[Sheet]) -> usize {
    let cuts = |of: usize| {
        let others = group.iter().enumerate().filter(|(i, _)| *i != of);
        let is_cut = |s: &Sheet| {
            Side::of(&s.m, &group[of].m).is_some_and(|side| {
                let [from, to] = side.span(&s.seen);
                from < -NEAR && to > NEAR
            })
        };
        others.filter(|(_, s)| is_cut(s)).count()
    };
    let mut best = (usize::MAX, 0);
    for i in 0..group.len() {
        let n = cuts(i);
        if n < best.0 {
            best = (n, i);
        }
        if n == 0 {
            break;
        }
    }
    best.1
}
/// Everything around a box that its contents may reach.
fn wide(seen: &[[f64; 2]]) -> Corners {
    const FAR: f64 = 1e4;
    let [x, y] = seen.first().copied().unwrap_or_default();
    let far = [[-FAR, -FAR], [FAR, -FAR], [FAR, FAR], [-FAR, FAR]];
    far.map(|[a, b]| [x + a, y + b]).to_vec()
}
/// By how near their middles are alone.
fn as_near(all: Vec<Sheet>) -> Vec<Sheet> {
    let near = |s: &Sheet| {
        let n = s.seen.len().max(1) as f64;
        let sum = |i: usize| s.seen.iter().map(|p| p[i]).sum::<f64>() / n;
        (depth::put(&s.m, [sum(0), sum(1)])[2] * 100.0).round()
    };
    let mut all: Vec<(f64, Sheet)> = all.into_iter().map(|s| (near(&s), s)).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.into_iter().map(|s| s.1).collect()
}

impl Painter<'_, '_> {
    /// Whether a box has a plane of its own in the space of the one it is in.
    pub(super) fn is_sheet(&mut self, id: Id) -> bool {
        let up = self.d.parent(id);
        if up == PAGE || !self.keeps(up) || self.d.is_in_lines(id) {
            return false;
        }
        let skin = self.skin(id);
        let Some(e) = skin.effects.as_ref() else {
            return false;
        };
        let turned = e.turned.as_ref();
        e.transform.is_some()
            || turned.is_some_and(|t| t.no_back || t.alone)
            // One that only keeps the space lies in the plane that it is in, and
            // is in no order with others where there are no others.
            || turned.is_some_and(|t| t.keeps)
                && (self.has_sheets(id, 0) || self.has_sheets(up, 0))
    }
    /// Whether anything in a box that keeps its space has a plane of its own.
    fn has_sheets(&mut self, id: Id, deep: usize) -> bool {
        if deep > DEEP {
            return true;
        }
        let kids = self.lifted(id);
        kids.into_iter().any(|(_, kid, _)| {
            if self.d.parent(kid) != id {
                return false;
            }
            let skin = self.skin(kid);
            let Some(e) = skin.effects.as_ref().filter(|_| !self.d.is_in_lines(kid)) else {
                return false;
            };
            let turned = e.turned.as_ref();
            e.transform.is_some()
                || turned.is_some_and(|t| t.no_back || t.alone)
                || turned.is_some_and(|t| t.keeps) && self.has_sheets(kid, deep + 1)
        })
    }
    /// The sheets of the space that a box opens, itself among them. Nothing
    /// for one that opens none, or is alone in it.
    pub(super) fn sheets(&mut self, id: Id) -> Option<Vec<Sheet>> {
        // Those that are not seen from here must not be painted as if they were
        // not in this space, so it does not matter what comes of them.
        if !self.keeps(id) || !self.has_sheets(id, 0) {
            return None;
        }
        let m = self.full(id);
        let mut all = Vec::new();
        self.gather(id, &m, &mut all, 0);
        Some(in_order(all))
    }
    fn gather(&mut self, id: Id, m: &M, out: &mut Vec<Sheet>, deep: usize) {
        if depth::is_nothing(m) || out.len() >= MOST {
            return;
        }
        let keeps = self.keeps(id) && deep < DEEP;
        let mut kids = match keeps {
            true => self.lifted(id),
            false => Vec::new(),
        };
        kids.retain(|x| self.is_sheet(x.1));
        kids.sort_by_key(|x| x.0);
        let first = kids.iter().position(|x| x.0 >= 0).unwrap_or(kids.len());
        let above = kids.split_off(first);
        // One that shows its back is not seen, and what is in it may be. One
        // that is looked at along its edge has nothing to show.
        let skin = self.skin(id);
        let turned = skin.effects.as_ref().and_then(|e| e.turned.as_ref());
        let is_away = turned.is_some_and(|t| t.no_back) && depth::turned_away(m);
        let is_there = !is_away && depth::is_seen(m);
        let r = self.frames(id).first().copied().unwrap_or_default().border;
        let [x, y] = r.at.map(f64::from);
        let [w, h] = r.size.map(f64::from);
        let sheet = |part| Sheet {
            id,
            part,
            m: *m,
            seen: vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
            cut: None,
        };
        let put = |part, out: &mut Vec<Sheet>| {
            if is_there {
                out.push(sheet(part));
            }
        };
        if kids.is_empty() {
            put(Part::All, out);
        } else {
            put(Part::Ground, out);
            self.gather_in(id, m, &kids, out, deep);
            put(Part::Rest, out);
        }
        self.gather_in(id, m, &above, out, deep);
    }
    fn gather_in(
        &mut self,
        id: Id,
        m: &M,
        kids: &[(i32, Id, bool)],
        out: &mut Vec<Sheet>,
        deep: usize,
    ) {
        if kids.is_empty() {
            return;
        }
        let eye = self.lens(id);
        let around = eye.map_or(*m, |e| times(m, &e));
        for &(_, kid, _) in kids {
            let own = self.own_move(kid).unwrap_or(ONE);
            self.gather(kid, &times(&around, &own), out, deep + 1);
        }
    }
    /// Paints all sheets of a space.
    pub(super) fn space(&mut self, id: Id, sheets: Vec<Sheet>) {
        if self.on == 0 && self.d.root() == Some(id) {
            self.canvas_inside = false;
            self.paint_canvas(id);
        }
        if let Some(stick) = self.stick_of(id) {
            self.push(Item::layer(Layer {
                stick: Some(stick),
                ..Layer::default()
            }));
            let layers = self.column_transforms.len();
            self.work.push(Work::End(self.floor, self.stick, layers));
            self.stick = Some(stick);
            self.floor = self.open.len();
        }
        let sheets = sheets.into_iter().rev();
        self.work.extend(sheets.map(|s| Work::Sheet(Box::new(s))));
    }
    pub(super) fn sheet(&mut self, s: &Sheet) {
        let c = self.clip_around(s.id);
        self.go_to(c);
        let moved: Moved = self.laid(s.id, &s.m);
        self.context_in(s.id, true, moved, Some(s));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::matrix::about;

    fn sheet(id: Id, m: M) -> Sheet {
        Sheet {
            id,
            part: Part::All,
            m,
            seen: vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]],
            cut: None,
        }
    }
    fn near(z: f64) -> M {
        let mut m = ONE;
        m[14] = z;
        m
    }
    #[test]
    fn the_nearest_sheet_is_painted_last_and_those_in_one_plane_as_they_were_written() {
        let all = [5.0, -3.0, 5.0, 0.0].iter().zip(0..);
        let all = all.map(|(z, id)| sheet(id, near(*z))).collect();
        let ids: Vec<Id> = in_order(all).iter().map(|s| s.id).collect();
        assert_eq!(ids, [1, 3, 0, 2]);
    }
    #[test]
    fn two_sheets_that_go_through_each_other_are_cut_where_they_meet() {
        // The left half of the second one leans to the front.
        let all = vec![sheet(1, ONE), sheet(2, about(0.0, 1.0, 0.0, 45.0))];
        let all = in_order(all);
        let ids: Vec<Id> = all.iter().map(|s| s.id).collect();
        assert_eq!(ids, [2, 1, 2]);
        let last = &all[2];
        assert!(last.seen.iter().all(|p| p[0] <= 1e-9), "{:?}", last.seen);
        assert!(last.cut.is_some());
    }
}
