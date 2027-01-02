//! Where things are in what is seen: boxes with everything on the way to the
//! window counted in, be it scrolled, moved, turned or stuck to an edge.

pub mod typed;

use super::along::Around;
use super::scroll::Pane;
use super::{Boxes, Doc};
use crate::css::cascade::Key;
use crate::css::matrix::{times, M};
use crate::layout::{Clip, ElementBox};
use crate::page::{page, Page};
use crate::rect::Rect;
use crate::ui::Ui;
use kobo_dom::{Data, NodeId};
use kobo_flow::style::{Display, Overflow, Position};
use kobo_flow::{Id, Kind, PAGE};
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use std::rc::Rc;

/// A map of the plane, as `matrix()` writes it, and what of it gets smaller as
/// it leans away.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Way([f64; 6], [f64; 3]);
/// Nothing leans.
const LEVEL: [f64; 3] = [0.0, 0.0, 1.0];
impl Way {
    pub(super) const HERE: Way = Way([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], LEVEL);
    /// One that nothing leans on, as `matrix()` writes it.
    pub fn plane(m: [f64; 6]) -> Way {
        Way(m, LEVEL)
    }
    pub(super) fn then_by(self, x: f64, y: f64) -> Way {
        let Way(mut m, by) = self;
        for i in 0..3 {
            m[2 * i] += x * by[i];
            m[2 * i + 1] += y * by[i];
        }
        Way(m, by)
    }
    pub(super) fn then(self, o: [f64; 6]) -> Way {
        let Way(m, by) = self;
        let mut out = m;
        for i in 0..3 {
            let (x, y) = (m[2 * i], m[2 * i + 1]);
            out[2 * i] = o[0] * x + o[2] * y + o[4] * by[i];
            out[2 * i + 1] = o[1] * x + o[3] * y + o[5] * by[i];
        }
        Way(out, by)
    }
    /// This way and then another, which may lean itself.
    pub(super) fn then_way(self, next: Way) -> Way {
        let (Way(a, p), Way(b, q)) = (self, next);
        let mut out = Way::HERE;
        for i in 0..3 {
            let (x, y, z) = (a[2 * i], a[2 * i + 1], p[i]);
            out.0[2 * i] = b[0] * x + b[2] * y + b[4] * z;
            out.0[2 * i + 1] = b[1] * x + b[3] * y + b[5] * z;
            out.1[i] = q[0] * x + q[1] * y + q[2] * z;
        }
        out
    }
    /// The same as a move in space, and back.
    fn in_space(self) -> M {
        let Way(m, by) = self;
        let mut out = crate::css::matrix::ONE;
        for (i, at) in [0, 4, 12].into_iter().enumerate() {
            (out[at], out[at + 1], out[at + 3]) = (m[2 * i], m[2 * i + 1], by[i]);
        }
        out
    }
    fn flat(m: &M) -> Way {
        Way([m[0], m[1], m[4], m[5], m[12], m[13]], [m[3], m[7], m[15]])
    }
    pub(super) fn put(self, x: f64, y: f64) -> [f64; 3] {
        let Way(m, by) = self;
        [
            m[0] * x + m[2] * y + m[4],
            m[1] * x + m[3] * y + m[5],
            by[0] * x + by[1] * y + by[2],
        ]
    }
    /// What is around a rectangle once it is there. Places come in steps of
    /// 1/64, as fine as anybody measures.
    pub fn rect(self, [x, y, w, h]: [f64; 4]) -> Rect {
        let m = self.0;
        let step = |v: f64| (v * 64.0).round() / 64.0;
        if m[..4] == [1.0, 0.0, 0.0, 1.0] && self.1 == LEVEL {
            let (x, y) = (x + m[4], y + m[5]);
            let (l, t) = (step(x), step(y));
            return Rect::new(l, t, step(x + w) - l, step(y + h) - t);
        }
        let corners = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
        let mut all = corners.map(|(x, y)| self.put(x, y)).to_vec();
        if self.1 != LEVEL {
            all = in_front(&all);
        }
        let low = |i: usize| all.iter().map(|p| p[i]).fold(f64::INFINITY, f64::min);
        let high = |i: usize| all.iter().map(|p| p[i]).fold(f64::NEG_INFINITY, f64::max);
        if all.is_empty() {
            return Rect::default();
        }
        let (l, t) = (low(0), low(1));
        // Sines leave some dust.
        let fine = |v: f64| (v * 1e4).round() / 1e4;
        Rect::new(fine(l), fine(t), fine(high(0) - l), fine(high(1) - t))
    }
    /// Where a point that is seen here is in the space it leads from.
    fn back(self, (x, y): (f64, f64)) -> Option<(f64, f64)> {
        let m = self.0;
        if self.1 != LEVEL {
            return self.back_from_afar((x, y));
        }
        let det = m[0] * m[3] - m[1] * m[2];
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let (x, y) = (x - m[4], y - m[5]);
        Some(((m[3] * x - m[2] * y) / det, (m[0] * y - m[1] * x) / det))
    }
    fn back_from_afar(self, at: (f64, f64)) -> Option<(f64, f64)> {
        // What is behind the eye is not seen.
        let at = self.undo(at)?;
        (self.put(at.0, at.1)[2] > 0.0).then_some(at)
    }
    /// Whether a box on this way is only moved, or made larger with all sides
    /// alike.
    pub fn is_plain(self) -> bool {
        let Way([a, b, c, d, ..], by) = self;
        by == LEVEL && b == 0.0 && c == 0.0 && a == d && a >= 1.0
    }
    /// The same wherever the eye is.
    pub fn undo(self, (x, y): (f64, f64)) -> Option<(f64, f64)> {
        // Every place goes to one times how far it is, so that both of these
        // have to come to nothing.
        let Way(m, by) = self;
        let a = m[0] - x * by[0];
        let b = m[2] - x * by[1];
        let c = m[1] - y * by[0];
        let d = m[3] - y * by[1];
        let (e, f) = (x * by[2] - m[4], y * by[2] - m[5]);
        let det = a * d - b * c;
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        Some(((d * e - b * f) / det, (a * f - c * e) / det))
    }
}
/// The corners of a flat shape as they are seen, but for what is behind the
/// eye or right beside it.
fn in_front(all: &[[f64; 3]]) -> Vec<[f64; 3]> {
    const NEAR: f64 = 1e-4;
    let mut out = Vec::with_capacity(all.len() + 2);
    for (i, a) in all.iter().enumerate() {
        let b = all[(i + 1) % all.len()];
        if a[2] >= NEAR {
            out.push(*a);
        }
        if (a[2] >= NEAR) != (b[2] >= NEAR) {
            let t = (NEAR - a[2]) / (b[2] - a[2]);
            out.push([0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t));
        }
    }
    out.iter_mut()
        .for_each(|p| *p = [p[0] / p[2], p[1] / p[2], 1.0]);
    out
}
/// Where a box stands in the space that it shares with those around it.
#[derive(Clone, Copy, Debug)]
struct Stand {
    /// How near a place in it is, and what that is told in.
    near: [f64; 3],
    by: [f64; 3],
    is_away: bool,
}
impl Stand {
    /// In steps, so that those in one plane are all the same.
    fn nearness(&self, (x, y): (f64, f64)) -> i32 {
        let at = |r: &[f64; 3]| r[0] * x + r[1] * y + r[2];
        (at(&self.near) / at(&self.by) * 64.0).round() as i32
    }
}
/// An element at a place in view.
#[derive(Clone, Copy, Debug)]
pub struct Found {
    pub node: NodeId,
    /// One that is not is a drawing, and what is in it may be all the same.
    pub is_touched: bool,
    /// Which box of the element it is, if it is one that scrolls something.
    pub part: Option<u8>,
}
/// A box as it is without what moves it, and a place in it.
pub struct Spot {
    /// From the corner of the box.
    pub at: (f64, f64),
    pub size: [f64; 2],
    /// From the upper side on.
    pub border: [f64; 4],
    pub padding: [f64; 4],
    pub margin: [f64; 4],
}
/// The box that one is placed in.
fn around(d: &Doc, id: Id) -> Around {
    let own = d.flow.place(id);
    let at = wide(own.at);
    if own.holder == PAGE {
        let size = wide(d.flow.view());
        return Around {
            size,
            at,
            ..Around::default()
        };
    }
    let holder = d.flow.place(own.holder);
    Around {
        size: wide(holder.size),
        border: holder.border.map(f64::from),
        padding: holder.padding.map(f64::from),
        at,
    }
}
fn moved([x, y]: [f64; 2]) -> M {
    let mut m = crate::css::matrix::ONE;
    (m[12], m[13]) = (x, y);
    m
}
fn wide(a: [f32; 2]) -> [f64; 2] {
    a.map(f64::from)
}
/// Width and height of a box made before or after what is in an element, with
/// its edges if it is the `whole` of it, and whether its lines go down. `None`
/// without a box, or for one that runs along lines and has no size of its own.
pub fn size_beside(vm: &mut Vm, k: Key, whole: bool) -> Option<([f64; 2], bool)> {
    let i = (0..super::EXTRAS.len()).find(|&i| super::beside(vm, i) == k.1)?;
    let p = page(vm);
    let b = p.part_ref::<Boxes>()?;
    let id = b.rec(k.0)?.made()[i]?;
    let d = b.docs.get(&p.dom.node(k.0).doc)?;
    if d.flow.is_in_lines(id) {
        return None;
    }
    let place = d.flow.place(id);
    let edges = match whole {
        true => [0.0; 2],
        false => {
            let (b, q) = (place.border, place.padding);
            [b[1] + b[3] + q[1] + q[3], b[0] + b[2] + q[0] + q[2]]
        }
    };
    let size = [0, 1].map(|i| f64::from((place.size[i] - edges[i]).max(0.0)));
    Some((size, d.flow.look(id).mode.vertical))
}

/// The parts of a container where a gap decoration could cover the target.
pub(crate) struct VisibleGaps {
    pub pieces: Vec<(Vec<kobo_flow::gaps::Gap>, [f32; 2])>,
    pub columns: bool,
    pub way: Way,
    pub area: Rect,
}

impl Boxes {
    pub(super) fn doc(&self, p: &Page, n: NodeId) -> Option<&Doc> {
        self.docs.get(&p.dom.node(n).doc)
    }
    /// The document of a node and its box.
    pub(super) fn find(&self, p: &Page, n: NodeId) -> Option<(&Doc, Id)> {
        let id = self.rec(n)?.id?;
        Some((self.doc(p, n)?, id))
    }
    /// The style of a box: that of its element, or of a box made for one.
    fn worn<'a>(&'a self, d: &'a Doc, id: Id) -> Option<&'a super::Dress> {
        let made = d.made.get(&id);
        let own = || self.rec(d.owner(id)?)?.dress.as_ref();
        made.or_else(own).map(|x| &**x)
    }
    /// The way that a box in a drawing has from its corner to the room of the
    /// drawing, which stands for all that its styles would do to it.
    fn in_drawing(d: &Doc, id: Id) -> Option<M> {
        match d.foreign.is_empty() {
            true => None,
            false => d.foreign.get(&id).copied(),
        }
    }
    /// What an `offset-path` does to a box, about its corner, or the drawing it
    /// stands in.
    pub(crate) fn along(&self, d: &Doc, id: Id) -> Option<M> {
        if let Some(m) = Self::in_drawing(d, id) {
            return Some(m);
        }
        let turn = self.worn(d, id)?.turn.as_ref()?;
        turn.along(wide(d.flow.place(id).size), || around(d, id))
    }
    /// The part of how a box is turned that stays on the page, about its corner.
    fn flat(&self, d: &Doc, id: Id) -> Option<[f64; 6]> {
        let t = match Self::in_drawing(d, id) {
            Some(m) => m,
            None => {
                let turn = self.worn(d, id)?.turn.as_ref()?;
                turn.of(d.flow.place(id), || around(d, id))
            }
        };
        Some([t[0], t[1], t[4], t[5], t[12], t[13]])
    }
    pub(super) fn turned(&self, d: &Doc, id: Id) -> Option<[f32; 6]> {
        self.flat(d, id).map(|m| m.map(|v| v as f32))
    }
    fn scroll_of(&self, d: &Doc, id: Id) -> (f64, f64) {
        // That of the root is the window's.
        if self.scrolls.is_empty() || d.flow.root() == Some(id) {
            return (0.0, 0.0);
        }
        d.owner(id)
            .and_then(|n| self.scrolls.get(&n).copied())
            .unwrap_or_default()
    }
    /// How far the window of a document is scrolled.
    pub fn window_scroll(&self, p: &Page, doc: NodeId) -> (f64, f64) {
        if doc == p.main_doc() {
            return p.part_ref::<Ui>().map_or((0.0, 0.0), |u| u.scroll);
        }
        let root = p.dom.document_element(doc);
        root.and_then(|r| self.scrolls.get(&r).copied())
            .unwrap_or_default()
    }
    /// The way from the corner of a box to what is seen; `None` stands for
    /// the way from within the page itself.
    pub(super) fn way(&self, p: &Page, d: &Doc, doc: NodeId, id: Id, from_within: bool) -> Way {
        let (m, fixed) = self.way_to(p, d, doc, id, from_within, PAGE);
        if fixed {
            return m;
        }
        let (x, y) = self.window_scroll(p, doc);
        m.then_by(-x, -y)
    }
    /// The way from there to the corner of another box around it, or of the
    /// page, and whether the last box on it is fixed to the window.
    fn way_to(
        &self,
        p: &Page,
        d: &Doc,
        doc: NodeId,
        id: Id,
        from_within: bool,
        end: Id,
    ) -> (Way, bool) {
        match self.plain_way(d, id, from_within, end) {
            Some(([x, y], fixed)) => (Way::HERE.then_by(x, y), fixed),
            None => self.way_in_space(p, d, doc, id, from_within, end, &mut None),
        }
    }
    /// The same where nothing on the way is turned or sticks, and `None`
    /// elsewhere: nearly nothing is, and a sum is all that the rest needs.
    fn plain_way(&self, d: &Doc, id: Id, from_within: bool, end: Id) -> Option<([f64; 2], bool)> {
        let mut sum = [0.0; 2];
        let mut is_fixed = false;
        let mut within = from_within;
        let mut at = id;
        let mut steps = 0;
        while at != PAGE && at != end && steps < 100_000 {
            steps += 1;
            let look = d.flow.look(at);
            if look.position == Position::Sticky
                || super::stick::in_lines_around(&d.flow, at).next().is_some()
                || look.holds
                    && (self.worn(d, at).is_some_and(|x| x.turn.is_some())
                        || Self::in_drawing(d, at).is_some())
            {
                return None;
            }
            if std::mem::replace(&mut within, true) {
                let (x, y) = self.scroll_of(d, at);
                sum = [sum[0] - x, sum[1] - y];
            }
            let place = d.flow.place(at);
            let [x, y] = wide(place.at);
            sum = [sum[0] + x, sum[1] + y];
            is_fixed = look.position == Position::Fixed;
            at = place.holder;
        }
        Some((sum, is_fixed))
    }
    /// The same wherever it leads. `stand` is asked for with something in it,
    /// and then tells how the box stands in the space it is in.
    #[allow(clippy::too_many_arguments)]
    fn way_in_space(
        &self,
        p: &Page,
        d: &Doc,
        doc: NodeId,
        id: Id,
        from_within: bool,
        end: Id,
        stand: &mut Option<Stand>,
    ) -> (Way, bool) {
        let mut m = Way::HERE;
        // As long as boxes share a space with what is around them, and stand
        // up in it.
        let mut deep: Option<M> = None;
        let mut asks = stand.is_some();
        let mut at = id;
        let mut within = from_within;
        let mut fixed = false;
        let mut steps = 0;
        while at != PAGE && at != end && steps < 100_000 {
            steps += 1;
            let mut by = [0.0; 2];
            if within {
                let (x, y) = self.scroll_of(d, at);
                by = [-x, -y];
            }
            within = true;
            let place = d.flow.place(at);
            if d.flow.look(at).holds {
                let turn = Self::in_drawing(d, at).or_else(|| {
                    let turn = self.worn(d, at)?.turn.as_ref()?;
                    Some(turn.of(place, || around(d, at)))
                });
                if let Some(t) = turn {
                    if deep.is_some() || !crate::css::matrix::is_flat(&t) {
                        let own = deep.unwrap_or_else(|| m.in_space());
                        deep = Some(times(&times(&t, &moved(by)), &own));
                    } else {
                        m = m.then_by(by[0], by[1]);
                        m = m.then([t[0], t[1], t[4], t[5], t[12], t[13]]);
                    }
                    by = [0.0; 2];
                }
            }
            let [x, y] = wide(place.at);
            by = [by[0] + x, by[1] + y];
            let position = d.flow.look(at).position;
            if position == Position::Sticky {
                let [x, y] = self.stick(p, d, doc, at);
                by = [by[0] + x, by[1] + y];
            }
            let [x, y] = self.moved_in_lines(p, d, doc, at);
            by = [by[0] + x, by[1] + y];
            fixed = position == Position::Fixed;
            match &mut deep {
                Some(own) => *own = times(&moved(by), own),
                None => m = m.then_by(by[0], by[1]),
            }
            if deep.is_some() || asks {
                // Whether the space goes on is for the box that this one is
                // in to say, wherever it is placed.
                let up = d.flow.parent(at);
                let around = match up {
                    PAGE => None,
                    up => self
                        .worn(d, up)
                        .and_then(|x| Some((x.shaped.as_ref()?, x.env))),
                };
                if let (Some(own), Some((far, eye, env))) = (
                    deep.as_mut(),
                    around.and_then(|(s, env)| s.seen_from.as_ref().map(|(f, e)| (*f, e, env))),
                ) {
                    let (sx, sy) = self.scroll_of(d, up);
                    let size = wide(d.flow.place(up).size);
                    let eye = [0, 1].map(|i| {
                        let at = crate::css::compute::share(&eye[i], &env, size[i]);
                        at.unwrap_or(0.0) + [sx, sy][i]
                    });
                    let mut lens = crate::css::matrix::ONE;
                    lens[11] = -1.0 / far;
                    *own = times(&crate::scene::depth::about(eye, &lens), own);
                }
                if !around.is_some_and(|(s, _)| s.keeps_space) {
                    let own = deep.take();
                    if std::mem::take(&mut asks) {
                        let own = own.unwrap_or_else(|| m.in_space());
                        *stand = Some(Stand {
                            near: [own[2], own[6], own[14]],
                            by: [own[3], own[7], own[15]],
                            is_away: crate::scene::depth::turned_away(&own),
                        });
                    }
                    if let Some(own) = own {
                        m = Way::flat(&own);
                    }
                }
            }
            at = place.holder;
        }
        if let Some(own) = deep {
            m = Way::flat(&own);
        }
        (m, fixed)
    }
    /// Where a box is in all that another one scrolls, or the window, from the
    /// corner where that begins.
    pub(super) fn within(&self, p: &Page, n: NodeId, up: Option<NodeId>) -> Option<Rect> {
        let (d, id) = self.find(p, n)?;
        let end = match up {
            Some(u) => self.rec(u)?.id?,
            None => PAGE,
        };
        let (from, within, all) = self.parts_seen(p, d, p.dom.node(n).doc, id);
        let (way, _) = self.way_to(p, d, p.dom.node(n).doc, from, within, end);
        let all: Vec<Rect> = all.into_iter().map(|r| way.rect(r)).collect();
        let mut r = joined(&all);
        if let Some(u) = up {
            let [x, y, _, _] = self.client(p, u);
            (r.x, r.y) = (r.x - x, r.y - y);
        }
        Some(r)
    }
    pub(super) fn snap(&self, n: NodeId) -> Option<&super::snap::Snap> {
        self.dress(n)?.snap.as_deref()
    }
    /// The room within the border of a box as it is seen, with what it holds
    /// scrolled.
    pub(super) fn padding_seen(&self, p: &Page, doc: NodeId, id: Id) -> Rect {
        let Some(d) = self.docs.get(&doc) else {
            return Rect::default();
        };
        if d.flow.is_in_lines(id) {
            let (from, within, all) = self.parts_seen(p, d, doc, id);
            let way = self.way(p, d, doc, from, within);
            let all: Vec<Rect> = all.into_iter().map(|r| way.rect(r)).collect();
            let r = joined(&all);
            let [top, right, bottom, left] = d.flow.place(id).border.map(f64::from);
            let size = [r.width - left - right, r.height - top - bottom];
            return Rect::new(r.x + left, r.y + top, size[0].max(0.0), size[1].max(0.0));
        }
        let (r, _) = Boxes::inner(d, id);
        self.way(p, d, doc, id, true).rect(r)
    }
    /// How far a sticky box is from its place in the flow.
    fn stick(&self, p: &Page, d: &Doc, doc: NodeId, id: Id) -> [f64; 2] {
        self.stuck(d, id, |around| match around {
            PAGE => self.window_scroll(p, doc),
            at => self.scroll_of(d, at),
        })
    }
    /// How far a box goes along with the sticky ones along lines that it is in.
    fn moved_in_lines(&self, p: &Page, d: &Doc, doc: NodeId, id: Id) -> [f64; 2] {
        let mut sum = [0.0; 2];
        for i in super::stick::in_lines_around(&d.flow, id) {
            let [x, y] = self.stick(p, d, doc, i);
            sum = [sum[0] + x, sum[1] + y];
        }
        sum
    }
    /// The same of an element, which is none for most.
    pub(super) fn moved_by_sticking(&self, p: &Page, n: NodeId) -> [f64; 2] {
        match self.find(p, n) {
            Some((d, id)) if d.flow.look(id).position == Position::Sticky => {
                self.stick(p, d, p.dom.node(n).doc, id)
            }
            _ => [0.0; 2],
        }
    }
    /// The edges a sticky box is held at because what is around it is scrolled.
    pub(super) fn held_at(&self, p: &Page, n: NodeId) -> [bool; 4] {
        let Some((d, id)) = self.find(p, n) else {
            return [false; 4];
        };
        if d.flow.look(id).position != kobo_flow::style::Position::Sticky {
            return [false; 4];
        }
        let doc = p.dom.node(n).doc;
        let [x, y] = self.stick(p, d, doc, id);
        [y > 0.0, x < 0.0, y < 0.0, x > 0.0]
    }
    /// The rectangles of a box where it is seen in what holds it: one that goes
    /// along lines may be moved there.
    pub(super) fn parts_seen(
        &self,
        p: &Page,
        d: &Doc,
        doc: NodeId,
        id: Id,
    ) -> (Id, bool, Vec<[f64; 4]>) {
        let (from, within, mut all) = Boxes::parts(d, id);
        if d.flow.is_in_lines(id) {
            let mut by = self.moved_in_lines(p, d, doc, id);
            if d.flow.look(id).position == Position::Sticky {
                let [x, y] = self.stick(p, d, doc, id);
                by = [by[0] + x, by[1] + y];
            }
            for r in &mut all {
                (r[0], r[1]) = (r[0] + by[0], r[1] + by[1]);
            }
        }
        (from, within, all)
    }
    /// The rectangles of a box, before they are taken to the window: one for
    /// each line it is on.
    pub(super) fn parts(d: &Doc, id: Id) -> (Id, bool, Vec<[f64; 4]>) {
        let p = d.flow.place(id);
        if d.flow.is_in_lines(id) {
            let all = d.flow.line_boxes(id).into_iter();
            return (p.holder, true, all.map(|r| r.map(f64::from)).collect());
        }
        let [w, h] = wide(p.size);
        // A table goes on beside its captions only as the box around both.
        (id, false, vec![[0.0, 0.0, w, h]])
    }
    /// The way from the first corner of what is within the padding of a box to
    /// what is seen, as `matrix()` writes it, and how large that is.
    pub fn content_seen(&self, p: &Page, n: NodeId) -> Option<([f64; 6], [f64; 2])> {
        let (d, id) = self.find(p, n)?;
        let ([x, y, w, h], _) = Boxes::inner(d, id);
        let [t, r, b, l] = d.flow.place(id).padding.map(f64::from);
        let way = self.way(p, d, p.dom.node(n).doc, id, false);
        let (x, y) = (x + l, y + t);
        let mut m = way.0;
        if way.1 != LEVEL {
            // As it is at its middle.
            let at = [x + (w - l - r) / 2.0, y + (h - t - b) / 2.0];
            m = crate::scene::depth::flat(&way.in_space(), at).map(f64::from);
        }
        m[4] += m[0] * x + m[2] * y;
        m[5] += m[1] * x + m[3] * y;
        Some((m, [(w - l - r).max(0.0), (h - t - b).max(0.0)]))
    }
    /// The same from the first corner of its border box.
    pub fn border_seen(&self, p: &Page, n: NodeId) -> Option<([f64; 6], [f64; 2])> {
        let (d, id) = self.find(p, n)?;
        let doc = p.dom.node(n).doc;
        let (from, within, all) = self.parts_seen(p, d, doc, id);
        let all: Vec<Rect> = all.into_iter().map(|r| Way::HERE.rect(r)).collect();
        let r = joined(&all);
        let way = self.way(p, d, doc, from, within);
        let mut m = way.0;
        if way.1 != LEVEL {
            // As it is at its middle.
            let at = [r.x + r.width / 2.0, r.y + r.height / 2.0];
            m = crate::scene::depth::flat(&way.in_space(), at).map(f64::from);
        }
        m[4] += m[0] * r.x + m[2] * r.y;
        m[5] += m[1] * r.x + m[3] * r.y;
        Some((m, [r.width, r.height]))
    }
    /// Map a client position back into the target's padding box. Undo the
    /// ancestor transforms and scrolls before subtracting the border.
    pub fn event_offset(&self, p: &Page, n: NodeId, point: (f64, f64)) -> Option<(f64, f64)> {
        let (d, id) = self.find(p, n)?;
        let doc = p.dom.node(n).doc;
        if d.flow.is_in_lines(id) {
            let (from, within, all) = self.parts_seen(p, d, doc, id);
            let [left, top, ..] = *all.first()?;
            let (x, y) = self.way(p, d, doc, from, within).back(point)?;
            return Some((x - left, y - top));
        }
        let (x, y) = self.way(p, d, doc, id, false).back(point)?;
        let [left, top, ..] = Boxes::inner(d, id).0;
        Some((x - left, y - top))
    }
    /// The boxes of an element as they are seen, one for each line.
    pub fn rects(&self, p: &Page, n: NodeId) -> Vec<Rect> {
        let Some((d, id)) = self.find(p, n) else {
            return self.row_of_list(p, n).into_iter().collect();
        };
        let doc = p.dom.node(n).doc;
        if let Some(all) = self.split(p, d, doc, id) {
            return all.into_iter().map(|(way, r)| way.rect(r)).collect();
        }
        let (from, within, all) = self.parts_seen(p, d, doc, id);
        let way = self.way(p, d, doc, from, within);
        all.into_iter().map(|r| way.rect(r)).collect()
    }
    /// The pieces of a box that goes on in other columns, each with the way
    /// from where it is measured to what is seen. `None` for one in one piece.
    pub(super) fn split(
        &self,
        p: &Page,
        d: &Doc,
        doc: NodeId,
        id: Id,
    ) -> Option<Vec<(Way, [f64; 4])>> {
        d.flow.column_owner(id)?;
        let all = d.flow.column_pieces(id);
        if all.is_empty() {
            return None;
        }
        let (place, look) = (d.flow.place(id), d.flow.look(id));
        let (axis, size) = (look.mode.block(), place.size);
        let turn = self.worn(d, id).and_then(|x| x.turn.clone()).filter(|_| {
            look.holds
                && place.holder != PAGE
                && !matches!(look.position, Position::Fixed | Position::Sticky)
        });
        // One that is turned has a separate origin in each piece. The gap
        // between them is outside of what turns it.
        let way = match turn.is_some() {
            true => self.way(p, d, doc, place.holder, true),
            false => self.way(p, d, doc, id, false),
        };
        let piece = |[dx, dy, extent]: [f32; 3]| {
            let mut piece = [dx, dy, size[0], size[1]];
            piece[2 + axis] = extent;
            let Some(turn) = turn.as_ref() else {
                return (way, piece.map(f64::from));
            };
            let [w, h] = wide([piece[2], piece[3]]);
            let mut of = place.clone();
            of.size = [piece[2], piece[3]];
            let t = turn.of(&of, || around(d, id));
            let [x, y] = wide([place.at[0] + dx, place.at[1] + dy]);
            let own = Way::HERE
                .then([t[0], t[1], t[4], t[5], t[12], t[13]])
                .then_by(x, y);
            (own.then_way(way), [0.0, 0.0, w, h])
        };
        Some(all.into_iter().map(piece).collect())
    }
    /// Where an option is, or a group of them, in a list that the program draws.
    fn row_of_list(&self, p: &Page, n: NodeId) -> Option<Rect> {
        let (select, [top, end]) = crate::listed::place(p, n)?;
        let (d, id) = self.find(p, select)?;
        let [x, y, w, _] = Boxes::inner(d, id).0;
        let way = self.way(p, d, p.dom.node(n).doc, id, false);
        let y = y + f64::from(top - self.scrolled_by(select)[1]);
        Some(way.rect([x, y, w, f64::from(end - top)]))
    }
    /// The box around them all.
    pub fn border(&self, p: &Page, n: NodeId) -> Option<Rect> {
        if self.find(p, n).is_none() {
            return self.row_of_list(p, n);
        }
        let all = self.rects(p, n);
        Some(joined(&all))
    }
    /// The same with all that is seen of what is in it, as far as it reaches out
    /// to the right and down.
    pub(crate) fn extent(&self, p: &Page, n: NodeId) -> Option<Rect> {
        let r = self.border(p, n)?;
        let (d, id) = self.find(p, n)?;
        let shows = |i: usize| d.flow.look(id).overflow[i] == Overflow::Visible;
        if d.flow.is_in_lines(id) || !(shows(0) && shows(1)) {
            return Some(r);
        }
        let all = d.flow.reach(id, &|i| self.turned(d, i)).map(f64::from);
        let way = self.way(p, d, p.dom.node(n).doc, id, false);
        let [x, y] = [all[0].min(0.0), all[1].min(0.0)];
        let whole = way.rect([x, y, all[2] - x, all[3] - y]);
        Some(joined(&[r, whole]))
    }
    /// The panes that are scrolled just now, those in others first. The window of
    /// the page itself is none of them.
    pub(crate) fn scrolled_panes(&self, p: &Page) -> Vec<Pane> {
        let deep = |n: NodeId| p.dom.ancestors(n).count();
        let is_there = |n: &&NodeId| p.dom.node(**n).connected && self.has_box(**n);
        let mut all: Vec<NodeId> = self.scrolls.keys().filter(is_there).copied().collect();
        all.sort_by_cached_key(|&n| (std::cmp::Reverse(deep(n)), n));
        let pane = |n: NodeId| {
            let doc = p.dom.node(n).doc;
            match p.dom.document_element(doc) == Some(n) {
                true => Pane::Window(doc),
                false => Pane::Element(n),
            }
        };
        all.into_iter().map(pane).collect()
    }
    /// The same for any box of a document.
    pub(super) fn border_of(&self, p: &Page, doc: NodeId, id: Id) -> Option<Rect> {
        let d = self.docs.get(&doc)?;
        let (from, within, all) = self.parts_seen(p, d, doc, id);
        let way = self.way(p, d, doc, from, within);
        let all: Vec<Rect> = all.into_iter().map(|r| way.rect(r)).collect();
        Some(joined(&all))
    }
    /// In the same fragmented flow the target is laid out before slicing.
    /// Outside it the anchor covers the union of its physical fragments.
    pub(super) fn anchor_border(&self, p: &Page, n: NodeId, holder: Id) -> Option<Rect> {
        let (d, id) = self.find(p, n)?;
        if let Some(owner) = d.flow.column_owner(id) {
            if holder == PAGE || d.flow.column_owner(holder) != Some(owner) {
                let doc = p.dom.node(n).doc;
                if let Some(all) = self.split(p, d, doc, id) {
                    let all: Vec<Rect> = all.into_iter().map(|(way, r)| way.rect(r)).collect();
                    return Some(joined(&all));
                }
            }
        }
        self.border_of(p, p.dom.node(n).doc, id)
    }
    /// Where a box is seen that was made for an element: the one before what is
    /// in it, the one after, or the mark of an item of a list.
    pub fn made_border(&self, p: &Page, n: NodeId, i: usize) -> Option<Rect> {
        let id = (*self.rec(n)?.made().get(i)?)?;
        self.border_of(p, p.dom.node(n).doc, id)
    }
    /// Where the first corner of an element was laid out on the page, whatever
    /// has been scrolled, turned or stuck to a side since.
    pub fn laid(&self, p: &Page, n: NodeId) -> Option<[f64; 2]> {
        let (d, id) = self.find(p, n)?;
        let mut sum = [0.0; 2];
        let mut at = id;
        let mut steps = 0;
        while at != PAGE && steps < 100_000 {
            steps += 1;
            let place = d.flow.place(at);
            let [x, y] = wide(place.at);
            sum = [sum[0] + x, sum[1] + y];
            at = place.holder;
        }
        Some(sum)
    }
    /// A number that is another one once anything has been laid out anew or
    /// scrolled.
    pub fn stamp(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        self.seen.hash(&mut h);
        // They are in no order, so that each counts by itself.
        let one = |(n, (x, y)): (&NodeId, &(f64, f64))| {
            let mut h = std::hash::DefaultHasher::new();
            (n, x.to_bits(), y.to_bits()).hash(&mut h);
            h.finish()
        };
        let all = self.scrolls.iter().map(one);
        all.fold(h.finish(), u64::wrapping_add)
    }
    /// How wide the border and the padding of an element are, each from the
    /// upper side on.
    pub fn edges(&self, p: &Page, n: NodeId) -> Option<[[f64; 4]; 2]> {
        let (d, id) = self.find(p, n)?;
        let place = d.flow.place(id);
        Some([place.border.map(f64::from), place.padding.map(f64::from)])
    }
    pub fn has_box(&self, n: NodeId) -> bool {
        self.rec(n).is_some_and(|r| r.id.is_some())
    }
    /// Whether an element has no box, but what is in it does.
    pub fn is_open(&self, n: NodeId) -> bool {
        self.dress(n)
            .is_some_and(|d| d.shows == super::look::Shows::Contents)
    }
    pub fn dress(&self, n: NodeId) -> Option<&super::Dress> {
        self.rec(n)?.dress.as_deref()
    }
    /// The body of a page, where that takes over what its styles say. It does
    /// not if the body, or the outermost element, is kept apart in any way.
    pub fn giving_body(&self, p: &Page, doc: NodeId) -> Option<NodeId> {
        let is_kept = |n: NodeId| self.dress(n).is_some_and(|d| d.contained);
        let body = p.dom.body(doc)?;
        let root = p.dom.document_element(doc)?;
        (!is_kept(body) && !is_kept(root)).then_some(body)
    }
    /// Its padding box, from the corner of its border box, and the size of
    /// its border box.
    pub(super) fn inner(d: &Doc, id: Id) -> ([f64; 4], [f64; 2]) {
        let p = d.flow.place(id);
        let [w, h] = wide(p.size);
        let look = d.flow.look(id);
        let is_table = matches!(look.display, Display::Table | Display::InlineTable);
        // Borders that a table shares with its cells are none of its own.
        let border = match is_table && look.collapse_borders {
            true => [0.0; 4],
            false => p.border,
        };
        let [t, r, b, l] = border.map(f64::from);
        ([l, t, (w - l - r).max(0.0), (h - t - b).max(0.0)], [w, h])
    }
    /// Width and height within the padding.
    pub(super) fn content_size(&self, p: &Page, n: NodeId) -> Option<[f64; 2]> {
        let (d, id) = self.find(p, n)?;
        let ([_, _, w, h], _) = Boxes::inner(d, id);
        let [t, r, b, l] = d.flow.place(id).padding.map(f64::from);
        Some([(w - l - r).max(0.0), (h - t - b).max(0.0)])
    }
    /// The element whose box another box is laid out in.
    pub(super) fn holder(d: &Doc, id: Id) -> Option<NodeId> {
        let mut at = d.flow.place(id).holder;
        let mut steps = 0;
        while at != PAGE && steps < 100_000 {
            if let Some(n) = d.owner(at) {
                return Some(n);
            }
            at = d.flow.place(at).holder;
            steps += 1;
        }
        None
    }
    pub fn element(&self, p: &Page, n: NodeId) -> Option<ElementBox> {
        let (d, id) = self.find(p, n)?;
        let look = d.flow.look(id);
        let place = d.flow.place(id);
        let mut out = ElementBox {
            border: self.border(p, n)?,
            vertical: look.mode.vertical,
            container: Boxes::holder(d, id),
            ..ElementBox::default()
        };
        if d.flow.is_in_lines(id) {
            return Some(out);
        }
        let ([_, _, w, h], _) = Boxes::inner(d, id);
        let pad = place.padding.map(f64::from);
        let step = |v: f64| (v * 64.0).round() / 64.0;
        out.content = Rect::new(
            step(pad[3]),
            step(pad[0]),
            step((w - pad[1] - pad[3]).max(0.0)),
            step((h - pad[0] - pad[2]).max(0.0)),
        );
        out.clip = self.clip(p, n);
        Some(out)
    }
    /// How wide a margin or a padding has come to be, by the name of its style.
    pub fn edge(&self, p: &Page, n: NodeId, name: &str) -> Option<f64> {
        let (d, id) = self.find(p, n)?;
        if d.flow.is_in_lines(id) {
            return None;
        }
        let place = d.flow.place(id);
        let all = match name.starts_with("margin") {
            true => place.margin,
            false => place.padding,
        };
        let is_side = |s: &&str| name.ends_with(*s);
        let i = ["-top", "-right", "-bottom", "-left"]
            .iter()
            .position(is_side)?;
        // One that `margin-trim` took away is still what the style asks for.
        let own = name
            .starts_with("margin")
            .then(|| d.flow.trimmed_margin(id, i));
        let edge = own.flatten().unwrap_or(all[i]);
        Some((f64::from(edge) * 64.0).round() / 64.0)
    }
    /// How far the margins of an element are from the sides of the box it is
    /// placed in, as top, right, bottom and left, and how large that is: with
    /// its padding for one that is placed by hand, and else without.
    pub fn insets(&self, p: &Page, n: NodeId) -> Option<([f64; 4], [f64; 2])> {
        let (d, id) = self.find(p, n)?;
        self.insets_of(d, id)
    }
    pub(super) fn insets_of(&self, d: &Doc, id: Id) -> Option<([f64; 4], [f64; 2])> {
        let place = d.flow.place(id);
        let look = d.flow.look(id);
        let is_out = look.is_out();
        if look.position == Position::Sticky {
            // It stays within what scrolls and not within what is around it.
            if let Some(hold) = self.held(d, id) {
                return Some(([0.0; 4], hold.room()));
            }
        }
        let by = d.flow.holder(id);
        let ([x, y, w, h], pad) = match place.holder {
            // The box around all pieces of an element in lines.
            up if is_out && by != up && by != PAGE && d.flow.is_in_lines(by) => {
                let all = d.flow.line_boxes(by);
                let first = *all.first()?;
                let [l, t, r, b] = all.iter().fold(
                    [first[0], first[1], first[0] + first[2], first[1] + first[3]],
                    |a, x| {
                        [
                            a[0].min(x[0]),
                            a[1].min(x[1]),
                            a[2].max(x[0] + x[2]),
                            a[3].max(x[1] + x[3]),
                        ]
                    },
                );
                let [top, right, bottom, left] = d.flow.place(by).border;
                let size = [r - l - left - right, b - t - top - bottom].map(|s| s.max(0.0));
                let [x, y, w, h] = [l + left, t + top, size[0], size[1]].map(f64::from);
                ([x, y, w, h], [0.0; 4])
            }
            PAGE => {
                let [w, h] = wide(d.flow.view());
                ([0.0, 0.0, w, h], [0.0; 4])
            }
            up if d.flow.is_in_lines(up) => return None,
            up => (Boxes::inner(d, up).0, d.flow.place(up).padding),
        };
        if !is_out {
            let [t, r, b, l] = pad.map(f64::from);
            return Some(([0.0; 4], [(w - l - r).max(0.0), (h - t - b).max(0.0)]));
        }
        // In a grid it goes by the area that its style names.
        let [x, y, w, h] = match d.flow.area_of(id, by).map(|a| a.map(f64::from)) {
            Some([left, top, wide, high]) => [x + left, y + top, wide, high],
            None => [x, y, w, h],
        };
        let ([left, top], [wide, high]) = (wide(place.at), wide(place.size));
        let [t, r, b, l] = place.margin.map(f64::from);
        let (left, top) = (left - x - l, top - y - t);
        let right = w - left - l - wide - r;
        let sides = [top, right, h - top - t - high - b, left];
        Some((sides.map(|x| (x * 64.0).round() / 64.0), [w, h]))
    }
    /// The columns of a grid, or its rows, as they were laid out: each by
    /// itself and in pixels, with the names the page gave to the lines.
    pub fn tracks_of(&self, p: &Page, n: NodeId, i: usize) -> Option<String> {
        let (d, id) = self.find(p, n)?;
        let look = d.flow.look(id);
        let lanes = look.tracks.as_ref().and_then(|t| t.lanes);
        // There are no tracks along the lanes.
        let is_open = lanes.is_some_and(|l| usize::from(!l.rows) == i);
        if !look.display.is_grid() || is_open {
            return None;
        }
        let lines = d.flow.grid_lines(id)?;
        let names = d.flow.line_names(id, i);
        let name = |l: usize| -> Option<String> {
            let all = names.get(l.checked_sub(lines.lead[i])?)?;
            Some(format!("[{}]", all.join(" "))).filter(|_| lines.follows[i] || !all.is_empty())
        };
        let mut out: Vec<String> = Vec::new();
        if lines.follows[i] {
            out.push("subgrid".into());
        }
        for l in 0..=lines.sizes[i].len() {
            out.extend(name(l));
            if let Some(size) = lines.sizes[i].get(l).filter(|_| !lines.follows[i]) {
                let size = (f64::from(*size) * 64.0).round() / 64.0;
                out.push(crate::css::value::number(size) + "px");
            }
        }
        match lines.sizes[i].is_empty() {
            true => Some("none".into()),
            false => Some(out.join(" ")),
        }
    }
    /// Where an item begins and ends in the grid or flexible box around it, along
    /// its lines and across them, and the tracks that it begins in.
    pub fn item_in(
        &self,
        p: &Page,
        n: NodeId,
        holder: NodeId,
    ) -> Option<([[f32; 2]; 2], [usize; 2])> {
        let (d, id) = self.find(p, n)?;
        let (_, around) = self.find(p, holder)?;
        let span = d.flow.span_in(id, around)?;
        Some((span, d.flow.track_at(around, [span[0][0], span[1][0]])))
    }
    /// What an element cuts off, and the element whose box it is laid out in.
    pub fn around(&self, p: &Page, n: NodeId) -> Option<(Option<Clip>, Option<NodeId>)> {
        let (d, id) = self.find(p, n)?;
        Some((self.clip(p, n), Boxes::holder(d, id)))
    }
    /// The part of a box that shows what is in it, if it cuts anything off. To
    /// know where it is seen means to go all the way out, so nobody does that
    /// for the many boxes that cut nothing off.
    fn clip(&self, p: &Page, n: NodeId) -> Option<Clip> {
        let (d, id) = self.find(p, n)?;
        if d.flow.is_in_lines(id) {
            return None;
        }
        let look = d.flow.look(id);
        let is_frame = crate::frame::shown_in(p, n).is_some();
        if !is_frame && look.overflow == [Overflow::Visible; 2] {
            return None;
        }
        let ([x, y, w, h], _) = Boxes::inner(d, id);
        let way = self.way(p, d, p.dom.node(n).doc, id, false);
        if is_frame {
            let step = |v: f64| (v * 64.0).round() / 64.0;
            let [t, r, b, l] = d.flow.place(id).padding.map(f64::from);
            let (left, top) = (step(l), step(t));
            let (width, height) = (step((w - r - l).max(0.0)), step((h - t - b).max(0.0)));
            Some(Clip {
                rect: way.rect([x + left, y + top, width, height]),
                scrolls: false,
            })
        } else {
            let mut r = self.shows(d, id);
            // An axis that is not cut off goes on as far as one likes.
            for i in 0..2 {
                if look.overflow[i] == Overflow::Visible {
                    (r[i], r[i + 2]) = (-1e7, 2e7);
                }
            }
            Some(Clip {
                rect: way.rect(r),
                scrolls: look.overflow.iter().any(|o| o.scrolls()),
            })
        }
    }

    /// Width and height as `offsetWidth` and `offsetHeight` tell them.
    pub fn offset_size(&self, p: &Page, n: NodeId) -> [f64; 2] {
        let Some((d, id)) = self.find(p, n) else {
            return [0.0; 2];
        };
        // A block contributes one rectangle at its own origin. Keep
        // the same subpixel rounding as the union of line fragments.
        if !d.flow.is_in_lines(id) {
            let [w, h] = wide(d.flow.place(id).size);
            let r = Way::HERE.rect([0.0, 0.0, w, h]);
            return [r.width, r.height];
        }
        let (_, _, all) = Boxes::parts(d, id);
        let r = Way::HERE;
        let all: Vec<Rect> = all.into_iter().map(|x| r.rect(x)).collect();
        let r = joined(&all);
        [r.width, r.height]
    }
    /// Left, top, width and height of the padding box, as `clientLeft` and its
    /// like tell them.
    pub fn client(&self, p: &Page, n: NodeId) -> [f64; 4] {
        let Some((d, id)) = self.find(p, n) else {
            return [0.0; 4];
        };
        if d.flow.is_in_lines(id) {
            return [0.0; 4];
        }
        Boxes::inner(d, id).0
    }
    /// The same as scripts are told it. A field of one line shows its text only
    /// between its paddings, so that these are no part of what is seen of it.
    pub fn client_told(&self, p: &Page, n: NodeId) -> [f64; 4] {
        let mut out = self.client(p, n);
        if !crate::field::is_field(p, n) || crate::field::is_area(p, n) {
            return out;
        }
        if let Some((d, id)) = self.find(p, n) {
            let [t, r, b, l] = d.flow.place(id).padding.map(f64::from);
            let along = d.flow.look(id).mode.line();
            let (from, to) = [(l, r), (t, b)][along];
            out[along] += from;
            out[along + 2] = (out[along + 2] - from - to).max(0.0);
        }
        out
    }
    /// Width and height of what `client_told` tells. A table never scrolls, and all
    /// of it counts, its border and its captions as well.
    pub fn client_size(&self, p: &Page, n: NodeId) -> [f64; 2] {
        match self.find(p, n) {
            Some((d, id)) if d.flow.look(id).display.is_table() => Boxes::inner(d, id).1,
            _ => {
                let [_, _, w, h] = self.client_told(p, n);
                [w, h]
            }
        }
    }
    /// What an element scrolls over: how far to the left, up, right and down
    /// from the corner of its padding box. Of the root, it is that of the page.
    pub fn reach(&self, p: &Page, n: NodeId) -> [f64; 4] {
        let doc = p.dom.node(n).doc;
        let Some(id) = self.rec(n).and_then(|r| r.id) else {
            return [0.0; 4];
        };
        let is_root = p.dom.document_element(doc) == Some(n);
        let Some(d) = self.docs.get(&doc) else {
            return [0.0; 4];
        };
        if is_root {
            // As within any other box, see below.
            let back = d.flow.goes_back(id);
            let r = d.flow.page_reach(&|i| self.turned(d, i)).map(f64::from);
            let view = wide(d.flow.view());
            let side = |i: usize| match back[i] {
                true => [r[i].min(0.0), view[i]],
                false => [0.0, r[i + 2].max(view[i])],
            };
            let ([left, right], [top, bottom]) = (side(0), side(1));
            return [left, top, right, bottom];
        }
        let back = d.flow.goes_back(id);
        let r = d.flow.reach(id, &|i| self.turned(d, i)).map(f64::from);
        let ([mut x, mut y, mut w, mut h], whole) = Boxes::inner(d, id);
        if d.flow.look(id).display.is_table() {
            // Never scrolled, and all of it counts, its captions as well.
            [x, y, w, h] = [0.0, 0.0, whole[0], whole[1]];
        }
        // What lies before the first corner can only be reached where things
        // go that way, and then what lies beyond the last cannot.
        let side = |i: usize, from: f64, size: f64| match back[i] {
            true => [(r[i] - from).min(0.0), size],
            false => [0.0, (r[i + 2] - from).max(size)],
        };
        let ([left, right], [top, bottom]) = (side(0, x, w), side(1, y, h));
        let bottom = match crate::choice::is_select(&p.dom, n) {
            true => bottom.max(f64::from(crate::listed::height(p, n))),
            false => bottom,
        };
        [left, top, right, bottom]
    }

    /// From the corner of the padding box of `up` to that of the border box of
    /// `n`, as if nothing were turned or scrolled.
    pub fn between(&self, p: &Page, n: NodeId, up: Option<NodeId>) -> [f64; 2] {
        let Some((d, id)) = self.find(p, n) else {
            return [0.0; 2];
        };
        let corner = |id: Id| -> [f64; 2] {
            if !d.flow.is_in_lines(id) {
                return wide(d.flow.origin(id));
            }
            let (from, _, all) = Boxes::parts(d, id);
            let mut at = match from {
                PAGE => [0.0; 2],
                f => wide(d.flow.origin(f)),
            };
            if let Some(r) = all.first() {
                at = [at[0] + r[0], at[1] + r[1]];
            }
            at
        };
        let at = corner(id);
        let stuck = self.moved_by_sticking(p, n);
        let base = up.and_then(|u| self.rec(u)?.id).map_or([0.0; 2], |u| {
            let c = corner(u);
            // Of one that goes along in lines, places are told from the edge
            // of its border.
            if d.flow.is_in_lines(u) {
                return c;
            }
            let b = d.flow.place(u).border;
            [c[0] + f64::from(b[3]), c[1] + f64::from(b[0])]
        });
        [at[0] - base[0] + stuck[0], at[1] - base[1] + stuck[1]]
    }

    /// Where a text between two places in it is shown, line by line.
    pub fn text_rects(&self, p: &Page, n: NodeId, from: u32, to: u32) -> Vec<Rect> {
        let Some((way, all)) = self.text_parts(p, n, from, to) else {
            return Vec::new();
        };
        all.into_iter().map(|r| way.rect(r)).collect()
    }
    /// The same before it is taken to the window, and the way there.
    pub(super) fn text_parts(
        &self,
        p: &Page,
        n: NodeId,
        from: u32,
        to: u32,
    ) -> Option<(Way, Vec<[f64; 4]>)> {
        let (d, id) = self.find(p, n)?;
        let Data::Text(t) = &p.dom.node(n).data else {
            return None;
        };
        // Scripts count in units of 16 bits. A place in the middle of a letter
        // has all of that letter in the range, whichever end it is.
        let text = t.to_str();
        let byte = |units: u32, is_end: bool| {
            let mut left = units as usize;
            for (i, c) in text.char_indices() {
                if left == 0 || !is_end && left < c.len_utf16() {
                    return i as u32;
                }
                left = left.saturating_sub(c.len_utf16());
            }
            text.len() as u32
        };
        let all = d
            .flow
            .text_boxes(id, byte(from, from == to), byte(to, true));
        let holder = d.flow.place(id).holder;
        let way = self.way(p, d, p.dom.node(n).doc, holder, true);
        let all = all.iter().map(|f| {
            let ([x, y], [w, h]) = (wide(f.at), wide(f.size));
            [x, y, w, h]
        });
        Some((way, all.collect()))
    }

    /// The elements of a document that are drawn at a place in view, the
    /// topmost first. Few boxes are round or have a clip path, so those are
    /// for the one who asks. With `texts`, an element is also told for the text
    /// in it, which can lie over what its box is under.
    pub fn at(&self, p: &Page, doc: NodeId, point: (f64, f64), texts: bool) -> Vec<Found> {
        self.lying(p, doc, point, None, texts)
    }
    /// All that is drawn somewhere in an area of what is in view, whether it can
    /// be touched or not, the topmost first. Texts are told apart from the
    /// elements they are in, since they lie over them. `beyond` holds what some
    /// elements draw beside their boxes.
    pub fn over(
        &self,
        p: &Page,
        doc: NodeId,
        area: &Rect,
        beyond: &QuickMap<NodeId, Vec<Rect>>,
    ) -> Vec<NodeId> {
        let middle = (area.x + area.width / 2.0, area.y + area.height / 2.0);
        let all = self.lying(p, doc, middle, Some((area, beyond)), true);
        all.into_iter().map(|f| f.node).collect()
    }
    /// Whether some of a box is seen in an area.
    fn is_seen_in(&self, p: &Page, d: &Doc, doc: NodeId, id: Id, area: &Rect) -> bool {
        let Some(area) = self.shown_part(p, d, doc, id, area) else {
            return false;
        };
        match self.split(p, d, doc, id) {
            Some(all) => all.iter().any(|(way, r)| overlaps(&way.rect(*r), &area)),
            None => {
                let (from, inside, parts) = self.parts_seen(p, d, doc, id);
                let way = self.way(p, d, doc, from, inside);
                parts.iter().any(|r| overlaps(&way.rect(*r), &area))
            }
        }
    }
    pub(crate) fn visible_gaps(&self, p: &Page, n: NodeId, area: &Rect) -> Option<VisibleGaps> {
        let (d, id) = self.find(p, n)?;
        let look = d.flow.look(id);
        if !look.has_lines {
            return None;
        }
        let doc = p.dom.node(n).doc;
        // The lines scroll with the contents, so the container itself can clip them.
        let area = self.shown_from(p, d, doc, id, area)?;
        let pieces = d.flow.gaps_in_pieces(id);
        if pieces.is_empty() {
            return None;
        }
        Some(VisibleGaps {
            pieces,
            columns: look.columns.is_some() && !look.display.is_flex() && !look.display.is_grid(),
            way: self.way(p, d, doc, id, true),
            area,
        })
    }
    /// What is left of an area by all that cuts a box off.
    fn shown_part(&self, p: &Page, d: &Doc, doc: NodeId, id: Id, area: &Rect) -> Option<Rect> {
        self.shown_from(p, d, doc, d.flow.place(id).holder, area)
    }
    fn shown_from(&self, p: &Page, d: &Doc, doc: NodeId, mut at: Id, area: &Rect) -> Option<Rect> {
        let mut left = *area;
        let mut steps = 0;
        while at != PAGE && steps < 100_000 {
            steps += 1;
            let look = d.flow.look(at);
            if look.overflow != [Overflow::Visible; 2] {
                let r = self.way(p, d, doc, at, false).rect(self.shows(d, at));
                let seen = left.shared(&r)?;
                if look.overflow[0] != Overflow::Visible {
                    (left.x, left.width) = (seen.x, seen.width);
                }
                if look.overflow[1] != Overflow::Visible {
                    (left.y, left.height) = (seen.y, seen.height);
                }
            }
            at = d.flow.place(at).holder;
        }
        Some(left)
    }
    fn lying(
        &self,
        p: &Page,
        doc: NodeId,
        point: (f64, f64),
        area: Option<(&Rect, &QuickMap<NodeId, Vec<Rect>>)>,
        texts: bool,
    ) -> Vec<Found> {
        let Some(d) = self.docs.get(&doc) else {
            return Vec::new();
        };
        /// Where something lies: its rank and turn in each box around it that
        /// keeps what is in it together.
        type Key = Vec<(i32, u32)>;
        let mut found: Vec<(Key, Found)> = Vec::new();
        let Some(root) = d.flow.root() else {
            return Vec::new();
        };
        let tops = crate::popover::top_layer(p);
        let mut turn = 0;
        // Each with the key of what it is painted with, that of the box that
        // what is placed by hand in it belongs to, and the rank of the box it
        // is in: a block in a float or in a line lies over that one.
        #[derive(Clone, Copy, Default)]
        struct Around {
            /// It is in a box that shows its back.
            is_away: bool,
            /// Where the key says how near something is in the space it is in.
            space: Option<usize>,
            /// The element that a text is in, if it is seen.
            shown: Option<NodeId>,
        }
        let mut work: Vec<(Id, Rc<Key>, Rc<Key>, i32, Around)> =
            vec![(root, Rc::default(), Rc::default(), 1, Around::default())];
        while let Some((id, within, context, least, mut around)) = work.pop() {
            turn += 1;
            if self.is_veiled(d, id) {
                continue;
            }
            if matches!(d.flow.kind(id), Kind::Text(_)) {
                let node = around.shown.filter(|_| !around.is_away);
                let is_in = || match area {
                    Some((area, _)) => self.is_seen_in(p, d, doc, id, area),
                    None => {
                        let (from, inside, parts) = self.parts_seen(p, d, doc, id);
                        let at = self.way(p, d, doc, from, inside).back(point);
                        let holds = |r: &[f64; 4], (x, y): (f64, f64)| {
                            (r[0]..r[0] + r[2]).contains(&x) && (r[1]..r[1] + r[3]).contains(&y)
                        };
                        at.is_some_and(|at| parts.iter().any(|r| holds(r, at)))
                            && self.is_shown_at(p, d, doc, id, point)
                    }
                };
                if let Some(node) = node.filter(|_| is_in()) {
                    let mut key = Key::clone(&within);
                    key.push((least.max(3), turn));
                    let is_touched = true;
                    let found_there = Found {
                        node,
                        is_touched,
                        part: None,
                    };
                    found.push((key, found_there));
                }
                continue;
            }
            let look = d.flow.look(id);
            // A page often covers itself with a box that is made for a menu,
            // so that a tap beside the menu closes it.
            let owner = d.touched(id);
            let dress = self.worn(d, id);
            let is_placed = look.position != Position::Static;
            let stays = matches!(look.position, Position::Fixed | Position::Sticky);
            let up = d.flow.parent(id);
            let is_item = up != PAGE && {
                let around = d.flow.look(up).display;
                around.is_flex() || around.is_grid()
            };
            let level = dress.and_then(|x| x.level);
            let level = level.filter(|_| is_placed || is_item);
            let over = d.owner(id).filter(|_| !tops.is_empty());
            let over = over.and_then(|n| tops.iter().position(|&t| t == n));
            let on_top = over.is_some();
            let apart = look.holds_fixed || dress.is_some_and(|x| x.faint) || on_top;
            let is_lifted = is_placed || apart || level.is_some();
            let rank = match level.unwrap_or(0) {
                _ if on_top => i32::MAX - (tops.len() - over.unwrap_or(0)) as i32,
                z if z < 0 => z,
                z if is_lifted => z.saturating_add(4),
                // Items are painted one by one with all that is in them.
                _ if is_item => least.max(3),
                _ if look.floats() => least.max(2),
                _ if look.display.is_inline() => 3,
                _ => least,
            };
            let least = if is_lifted || is_item { 1 } else { rank };
            let mut key = Key::clone(if is_lifted { &context } else { &within });
            key.push((rank, turn));
            let shaped = dress.and_then(|x| x.shaped.as_deref());
            let keeps_space = shaped.is_some_and(|s| s.keeps_space);
            if !(around.space.is_some() || keeps_space || shaped.is_some_and(|s| s.has_no_back)) {
                around.space = None;
            } else {
                let mut stand = Some(Stand {
                    near: [0.0; 3],
                    by: LEVEL,
                    is_away: false,
                });
                let (mut way, fixed) = self.way_in_space(p, d, doc, id, false, PAGE, &mut stand);
                if !fixed {
                    let (x, y) = self.window_scroll(p, doc);
                    way = way.then_by(-x, -y);
                }
                let is_away = stand.is_some_and(|s| s.is_away);
                // The boxes in a space that goes on show their own backs.
                let is_hidden = shaped.is_some_and(|s| s.has_no_back) && is_away;
                around.is_away = is_hidden || around.is_away && around.space.is_none();
                let near = way.back(point).zip(stand).map(|(at, s)| s.nearness(at));
                let near = near.unwrap_or(i32::MIN);
                match around.space {
                    Some(i) => {
                        if let Some(k) = key.get_mut(i) {
                            k.0 = near;
                        }
                    }
                    None if keeps_space => {
                        around.space = Some(key.len());
                        key.push((near, 0));
                    }
                    None => {}
                }
            }
            // One that is only placed by hand does not keep others that are
            // placed in it from lying over what is around it.
            let is_whole = apart || stays || level.is_some() || around.space.is_some();
            // What stands in a drawing lies among its shapes, wherever that is.
            let is_drawn_in = !d.foreign.is_empty() && matches!(d.flow.kind(id), Kind::Replaced(_));
            let (inner, holds) = match (is_lifted || around.space.is_some(), is_whole) {
                _ if is_drawn_in => {
                    let k = Rc::new(key.clone());
                    (k.clone(), k)
                }
                (true, true) => {
                    let k = Rc::new(key.clone());
                    (k.clone(), k)
                }
                (true, false) => (Rc::new(key.clone()), context),
                (false, _) if is_item => (Rc::new(key.clone()), context),
                (false, _) => (within, context),
            };
            // Rows and what holds them are painted within the cells, and it is
            // those or the table that is touched.
            let is_rows = matches!(
                look.display,
                Display::Row
                    | Display::HeadGroup
                    | Display::RowGroup
                    | Display::FootGroup
                    | Display::ColumnGroup
                    | Display::Column
            );
            let is_seen = dress.is_none_or(|x| x.visible && (x.touched || area.is_some()));
            around.shown = match is_seen {
                true => owner.or(around.shown),
                false => None,
            };
            let is_drawing = |n: NodeId| p.dom.local(n).is_some_and(|t| &**t == "svg");
            let is_there = (is_seen || owner.is_some_and(is_drawing)) && !around.is_away;
            if is_there && owner.is_some() && !is_rows {
                let holds = |r: &[f64; 4], (x, y): (f64, f64)| {
                    x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]
                };
                let is_in = match (area, self.split(p, d, doc, id)) {
                    (Some((area, beyond)), _) => {
                        let more = owner.and_then(|n| beyond.get(&n));
                        let more = more.filter(|_| is_seen).into_iter().flatten();
                        self.is_seen_in(p, d, doc, id, area)
                            || more.into_iter().any(|r| overlaps(r, area))
                    }
                    (None, Some(all)) => all
                        .iter()
                        .any(|(way, r)| way.back(point).is_some_and(|at| holds(r, at))),
                    (None, None) => {
                        let (from, inside, parts) = self.parts_seen(p, d, doc, id);
                        let at = self.way(p, d, doc, from, inside).back(point);
                        let mark = dress.and_then(|x| beside_item(x, wide(d.flow.place(id).size)));
                        let mark = mark.filter(|_| !inside);
                        at.is_some_and(|at| parts.iter().chain(&mark).any(|r| holds(r, at)))
                    }
                };
                if is_in && (area.is_some() || self.is_shown_at(p, d, doc, id, point)) {
                    let part = d.of(id).map(|o| o.1);
                    let one = |node| Found {
                        node,
                        is_touched: is_seen,
                        part: part.filter(|i| *i >= super::markers::GROUP),
                    };
                    found.extend(owner.map(|n| (key, one(n))));
                }
            }
            for &k in d.flow.painted_kids(id).iter().rev() {
                if d.flow.is_hidden(k) {
                    continue;
                }
                // Words that stand in a slot for want of anything else are in
                // no box of their own element: a slot has none.
                let slot = match d.flow.kind(k) {
                    Kind::Text(_) if p.dom.shadows && is_seen && !around.is_away => d.owner(k),
                    _ => None,
                };
                let slot = slot.and_then(|t| p.dom.parent(t));
                let slot = slot.filter(|&s| p.dom.is_slot(s));
                if let Some(slot) = slot.filter(|_| !texts && area.is_none()) {
                    let (from, inside, parts) = self.parts_seen(p, d, doc, k);
                    let way = self.way(p, d, doc, from, inside);
                    let is_in = way.back(point).is_some_and(|(x, y)| {
                        let holds = |r: &[f64; 4]| {
                            x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]
                        };
                        parts.iter().any(holds)
                    });
                    if is_in && self.is_shown_at(p, d, doc, k, point) {
                        turn += 1;
                        let mut key = Key::clone(&inner);
                        key.push((3, turn));
                        let found_there = Found {
                            node: slot,
                            is_touched: true,
                            part: None,
                        };
                        found.push((key, found_there));
                    }
                }
                if texts || !matches!(d.flow.kind(k), Kind::Text(_)) {
                    let mut around = around;
                    around.space = around.space.filter(|_| keeps_space);
                    around.shown = slot.or(around.shown);
                    work.push((k, inner.clone(), holds.clone(), least, around));
                }
            }
        }
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found.into_iter().map(|f| f.1).collect()
    }
    /// What the `clip-path` of an element is measured by, and its margins.
    pub(super) fn cut_box(&self, p: &Page, n: NodeId) -> Option<(Way, Around, [f64; 4])> {
        let (d, id) = self.find(p, n)?;
        let place = d.flow.place(id);
        let own = Around {
            size: wide(place.size),
            border: place.border.map(f64::from),
            padding: place.padding.map(f64::from),
            at: [0.0; 2],
        };
        let way = self.way(p, d, p.dom.node(n).doc, id, false);
        Some((way, own, place.margin.map(f64::from)))
    }
    /// The place in view as it is in the box of an element.
    pub fn spot(&self, p: &Page, n: NodeId, point: (f64, f64)) -> Option<Spot> {
        let (d, id) = self.find(p, n)?;
        let place = d.flow.place(id);
        Some(Spot {
            at: self.way(p, d, p.dom.node(n).doc, id, false).back(point)?,
            size: wide(place.size),
            border: place.border.map(f64::from),
            padding: place.padding.map(f64::from),
            margin: place.margin.map(f64::from),
        })
    }
    /// Whether an element cuts off what of another one is out of its box.
    pub fn cuts_off(&self, p: &Page, by: NodeId, n: NodeId) -> bool {
        let (Some((d, by)), Some((_, id))) = (self.find(p, by), self.find(p, n)) else {
            return false;
        };
        if d.flow.look(by).overflow == [Overflow::Visible; 2] {
            return false;
        }
        let up = |id: &Id| Some(d.flow.place(*id).holder).filter(|&h| h != PAGE);
        let mut all = std::iter::successors(up(&id), up).take(100_000);
        all.any(|h| h == by)
    }
    /// Whether nothing around a box cuts it off at a place.
    fn is_shown_at(&self, p: &Page, d: &Doc, doc: NodeId, id: Id, point: (f64, f64)) -> bool {
        let mut at = d.flow.place(id).holder;
        let mut steps = 0;
        while at != PAGE && steps < 100_000 {
            steps += 1;
            let look = d.flow.look(at);
            if look.overflow != [Overflow::Visible; 2] {
                let [x, y, w, h] = self.shows(d, at);
                let Some((a, b)) = self.way(p, d, doc, at, false).back(point) else {
                    return false;
                };
                let is_in = |[x, y, w, h]: [f64; 4]| {
                    let in_x = look.overflow[0] == Overflow::Visible || (x..x + w).contains(&a);
                    let in_y = look.overflow[1] == Overflow::Visible || (y..y + h).contains(&b);
                    in_x && in_y
                };
                let pieces = match look.overflow.contains(&Overflow::Clip) {
                    true => d.flow.column_pieces(at),
                    false => Vec::new(),
                };
                let block = look.mode.block();
                // Of one that goes over several columns, each piece shows what is
                // in it.
                let of_piece = |[dx, dy, extent]: &[f32; 3]| {
                    let mut r = [x + f64::from(*dx), y + f64::from(*dy), w, h];
                    r[block] = f64::from([*dx, *dy][block]);
                    r[block + 2] = f64::from(*extent);
                    r
                };
                let is_shown = match pieces.is_empty() {
                    true => is_in([x, y, w, h]),
                    false => pieces.iter().map(of_piece).any(is_in),
                };
                if !is_shown {
                    return false;
                }
            }
            at = d.flow.place(at).holder;
        }
        true
    }
    /// Whether a box is an item, a cell and so on: what `offsetParent` stops
    /// at.
    pub fn is_positioned(&self, n: NodeId) -> bool {
        self.dress(n)
            .is_some_and(|d| d.look.holds_absolute() || d.look.holds_fixed)
    }
    pub fn is_fixed(&self, p: &Page, n: NodeId) -> bool {
        self.find(p, n).is_some_and(|(d, id)| {
            d.flow.look(id).position == Position::Fixed && d.flow.place(id).holder == PAGE
        })
    }
    pub fn is_rendered_legend(&self, p: &Page, n: NodeId) -> bool {
        self.find(p, n)
            .is_some_and(|(d, id)| d.flow.stands_on_border(id))
    }
    pub fn is_plain_inline(&self, p: &Page, n: NodeId) -> bool {
        self.find(p, n).is_some_and(|(d, id)| {
            matches!(d.flow.kind(id), Kind::Box) && d.flow.look(id).display == Display::Inline
        })
    }
}
/// Where the mark of an item is that stands beside its box, as nearly as
/// anybody can touch it.
fn beside_item(dress: &super::Dress, [w, h]: [f64; 2]) -> Option<[f64; 4]> {
    let look = &dress.look;
    if !dress.item || super::lists::is_inside(dress) || look.mode.vertical {
        return None;
    }
    let em = f64::from(look.style.font.size);
    let x = if look.mode.reversed { w } else { -1.5 * em };
    Some([x, 0.0, 1.5 * em, h.min(1.5 * em)])
}
/// Whether two have more in common than a side. Places come in steps of 1/64,
/// and what is less than a few of them is dust.
fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.shared(b)
        .is_some_and(|r| r.width > 0.05 && r.height > 0.05)
}
/// The smallest rectangle around all that have a size, or the first of all.
pub fn joined(all: &[Rect]) -> Rect {
    let mut out: Option<Rect> = None;
    for r in all.iter().filter(|r| r.width != 0.0 || r.height != 0.0) {
        out = Some(match out {
            None => *r,
            Some(o) => {
                let (x, y) = (o.x.min(r.x), o.y.min(r.y));
                let right = (o.x + o.width).max(r.x + r.width);
                let bottom = (o.y + o.height).max(r.y + r.height);
                Rect::new(x, y, right - x, bottom - y)
            }
        });
    }
    out.or(all.first().copied()).unwrap_or_default()
}
