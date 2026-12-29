//! Parts of the page within a drawing: what stands in a `foreignObject`.
//!
//! Such an element is a box like any other, as large as the drawing says and
//! moved to where the drawing has it. For the layout it is placed by hand in
//! the box of the whole drawing, so that nothing around that hears of it. The
//! other parts of a drawing have no boxes, and what changes about them is
//! looked at once for each drawing.
//!
//! A page without such an element is asked one question for each drawing,
//! whether there ever was one, and keeps nothing.

use super::look::{self, Dress, Trade};
use super::{mark, Boxes, Work};
use crate::css::cascade;
use crate::css::matrix::{times, M};
use crate::matrix::plane;
use crate::page::page;
use crate::svg::shape;
use kobo_dom::{ns, Dom, NodeId};

use kobo_flow::style::{Display, Float, Len, Position, Style};
use kobo_flow::{Id, Stand, PAGE};
use kobo_js::shape::{QuickMap, QuickSet};
use kobo_js::Vm;
use std::rc::Rc;

/// The name of an element of a drawing.
fn tag(dom: &Dom, n: NodeId) -> Option<&str> {
    let e = dom.element(n).filter(|e| e.name.ns == ns!(svg))?;
    Some(&*e.name.local)
}
pub fn is_one(dom: &Dom, n: NodeId) -> bool {
    tag(dom, n) == Some("foreignObject")
}
/// What is drawn because it is in one of these.
fn passes_on(tag: &str) -> bool {
    matches!(tag, "svg" | "g" | "a" | "switch")
}
/// The outermost drawing around something in it that has no box of its own as
/// a part of the page. What is in a `foreignObject` belongs to that.
fn drawing_around(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let mut found = None;
    let mut at = n;
    while let Some(up) = dom.parent(at) {
        match tag(dom, up) {
            None | Some("foreignObject") => break,
            Some("svg") => found = Some(up),
            Some(_) => {}
        }
        at = up;
    }
    found
}
/// The drawing in whose box a `foreignObject` stands: `None` for any other
/// element, and for one that is only kept there to be used elsewhere.
pub(crate) fn drawing_of(dom: &Dom, n: NodeId) -> Option<NodeId> {
    if !is_one(dom, n) {
        return None;
    }
    let mut found = None;
    let mut at = n;
    while let Some(up) = dom.parent(at) {
        match tag(dom, up) {
            None | Some("foreignObject") => break,
            Some("svg") => found = Some(up),
            Some(t) if passes_on(t) => {}
            Some(_) => return None,
        }
        at = up;
    }
    found
}
/// All of them that a drawing shows, in their order.
pub(super) fn within(dom: &Dom, svg: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut work = vec![svg];
    while let Some(n) = work.pop() {
        match tag(dom, n) {
            Some("foreignObject") => out.push(n),
            Some(t) if passes_on(t) => {
                let from = work.len();
                work.extend(dom.children(n).filter(|&k| dom.is_element(k)));
                work[from..].reverse();
            }
            _ => {}
        }
    }
    out
}
/// Whether an element is a drawing with one of them in it.
pub(super) fn is_around_some(dom: &Dom, n: NodeId) -> bool {
    dom.foreign && tag(dom, n) == Some("svg") && !within(dom, n).is_empty()
}
/// What of the styles does not count: such a box is as large as the drawing
/// says, has no edges, and holds all that is in it, wherever that is placed.
pub(super) fn fit(s: &mut Style, d: &mut Dress) {
    s.display = Display::FlowRoot;
    s.position = Position::Absolute;
    s.float = Float::None;
    (s.holds, s.holds_fixed) = (true, true);
    s.inset = [Len::ZERO; 4];
    s.margin = [Len::ZERO; 4];
    s.padding = [Len::ZERO; 4];
    s.border = [0.0; 4];
    s.size = [Len::Auto; 2];
    s.min = [Len::Auto; 2];
    s.max = [Len::Auto; 2];
    s.ratio = None;
    s.resize = None;
    if d.shows == look::Shows::Contents {
        d.shows = look::Shows::None;
    }
    (d.turn, d.level, d.anchored) = (None, None, false);
}
/// How large one is, and the way from its corner to the room of the drawing.
fn stand_of(vm: &mut Vm, n: NodeId) -> ([f32; 2], M) {
    let mut of = |name: &str| {
        let v = shape::length(vm, n, name);
        v.filter(|v| v.is_finite()).unwrap_or(0.0)
    };
    let [x, y, w, h] = ["x", "y", "width", "height"].map(&mut of);
    let size = [w, h].map(|v| v.clamp(0.0, look::FAR) as f32);
    let m = crate::svg::to_whole(vm, n);
    let m = times(&m, &plane([1.0, 0.0, 0.0, 1.0, x, y]));
    // Where numbers have no end nothing can be seen.
    match m.iter().all(|v| v.is_finite()) {
        true => (size, m),
        false => (size, plane([0.0; 6])),
    }
}

impl Work<'_> {
    /// Keeps a change to a part of a drawing until all changes were met. False
    /// for what is no such part, or one that has a box.
    pub(super) fn is_in_drawing(&mut self, n: NodeId, bits: u8) -> bool {
        let dom = &page(self.vm).dom;
        if !dom.foreign {
            return false;
        }
        let Some(svg) = drawing_around(dom, n) else {
            return false;
        };
        *self.drawn.entry(svg).or_default().entry(n).or_insert(0) |= bits;
        true
    }
    /// Looks at the drawings in which something has changed. When the work was
    /// broken off the changes are kept for the next time.
    pub(super) fn look_at_drawings(&mut self) {
        for (svg, changed) in std::mem::take(&mut self.drawn) {
            if self.cut {
                for (n, bits) in changed {
                    self.b.mark(n, bits);
                }
                continue;
            }
            self.look_at_drawing(svg, &changed);
        }
    }
    fn look_at_drawing(&mut self, svg: NodeId, changed: &QuickMap<NodeId, u8>) {
        let all = within(&page(self.vm).dom, svg);
        // Those that stand where nothing is drawn now.
        let shown: QuickSet<NodeId> = all.iter().copied().collect();
        let id = self.b.rec(svg).and_then(|r| r.id);
        let lost: Vec<NodeId> = match (id, self.doc_of(svg)) {
            (Some(id), Some(d)) => {
                let ours = d.foreign.keys().filter(|&&f| d.flow.parent(f) == id);
                let ours = ours.filter_map(|&f| d.owner(f));
                ours.filter(|n| !shown.contains(n)).collect()
            }
            _ => Vec::new(),
        };
        let dom = &page(self.vm).dom;
        let moved = changed
            .keys()
            .filter(|&&n| is_one(dom, n) && !shown.contains(&n));
        let moved = moved.copied().filter(|&n| self.b.rec(n).is_some());
        let lost: Vec<NodeId> = lost.into_iter().chain(moved).collect();
        let has_lost = !lost.is_empty();
        for n in lost {
            self.drop_all(n);
        }
        match self.b.rec(svg).map(|r| r.open) {
            // Nobody has asked what is in it so far.
            Some(false) if !all.is_empty() => return self.build(svg, true),
            Some(true) => {}
            _ => return,
        }
        // One that was not shown may be shown now, or the other way round.
        let is_without = |b: &Boxes, n: &NodeId| b.rec(*n).is_none();
        let mut differs = has_lost || all.iter().any(|n| is_without(&self.b, n));
        for &n in &all {
            let dom = &page(self.vm).dom;
            let mut bits = 0;
            let mut at = Some(n);
            while let Some(a) = at.filter(|&a| a != svg) {
                bits |= changed.get(&a).copied().unwrap_or(0);
                at = dom.parent(a);
            }
            if bits & (mark::OWN | mark::DEEP) != 0 && self.b.rec(n).is_some() {
                self.build(n, bits & mark::DEEP != 0);
            }
            if bits & mark::KIDS != 0 && changed.get(&n).is_some_and(|b| b & mark::KIDS != 0) {
                self.relist(n);
            }
        }
        differs |= all.iter().any(|n| is_without(&self.b, n));
        // Those that changed places with others are the same ones.
        if differs || changed.values().any(|b| b & (mark::DEEP | mark::KIDS) != 0) {
            self.relist(svg);
            self.gather_all();
        }
    }
    /// The looks that a `foreignObject` has from the parts of the drawing around
    /// it, none of which has a box to keep them.
    pub(super) fn passed_on(&mut self, n: NodeId, svg: NodeId, outer: Rc<Dress>) -> Rc<Dress> {
        let dom = &page(self.vm).dom;
        let up = |n: &NodeId| dom.parent(*n).filter(|&u| u != svg);
        let way: Vec<NodeId> = std::iter::successors(up(&n), up).collect();
        let doc = dom.node(n).doc;
        let Some(mut d) = self.b.docs.remove(&doc) else {
            return outer;
        };
        let mut out = outer;
        for u in way.into_iter().rev() {
            let rules = cascade::moving(self.vm, (u, 0));
            out = look::dress(
                self.vm,
                &mut d.wardrobe,
                &mut d.flow,
                (u, 0),
                Trade::Plain,
                &rules,
                Some(&out),
                None,
            );
        }
        self.b.docs.insert(doc, d);
        out
    }
    /// Puts them where the drawing has them, once that is laid out. How large
    /// they are may hang on the drawing, and one may be in another.
    pub(super) fn place_foreign(&mut self, doc: NodeId) {
        let Some(d) = self.b.docs.get(&doc).filter(|d| !d.foreign.is_empty()) else {
            return;
        };
        let mut all: Vec<(usize, Id, NodeId)> = Vec::with_capacity(d.foreign.len());
        for &id in d.foreign.keys() {
            all.extend(d.owner(id).map(|n| (d.flow.above(id).count(), id, n)));
        }
        all.sort_unstable();
        for (_, id, n) in all {
            let ([w, h], m) = self.with_boxes(|vm| stand_of(vm, n));
            let Some(d) = self.b.docs.get_mut(&doc) else {
                return;
            };
            let up = d.flow.parent(id);
            if up == PAGE {
                continue;
            }
            let [top, _, _, left] = d.flow.place(up).padding;
            let area = [left, top, w, h];
            let stand = Stand {
                area,
                within: area,
                center: [None; 2],
            };
            let look = d.flow.look(id).clone();
            d.flow.stand(id, look, stand);
            d.foreign.insert(id, m);
        }
    }
    /// Lets something be asked of the page that looks at the boxes there are.
    fn with_boxes<R>(&mut self, ask: impl FnOnce(&mut Vm) -> R) -> R {
        *page(self.vm).part::<Boxes>() = std::mem::take(&mut self.b);
        let out = ask(self.vm);
        self.b = std::mem::take(page(self.vm).part::<Boxes>());
        out
    }
}

#[cfg(test)]
#[path = "foreign_tests.rs"]
mod tests;
