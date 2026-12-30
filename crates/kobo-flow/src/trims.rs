//! `margin-trim`: a box does without the margins that stand between its edge
//! and what comes first or last in it.
//!
//! Which margins those are depends only on the tree and on what boxes look
//! like, and boxes far around ask for the margins of those within before any of
//! them is laid out. So all are found beforehand.

use crate::block::Hollow;
use crate::style::{Display, Len, Mode};
use crate::{Flow, Id, Kind};
use std::collections::HashMap;

/// Boxes in each other through which a margin is followed.
const DEEPEST: u32 = 100;
/// How many boxes are looked at for one that trims.
const MOST: u32 = 20_000;

/// The sides of boxes, top, right, bottom and left, that have no margin.
pub(crate) type Trimmed = HashMap<Id, [bool; 4]>;

/// One end of a box that trims.
struct End {
    mode: Mode,
    is_last: bool,
    /// The numbers of the sides where margins fall together, the one that is
    /// asked for first.
    sides: [usize; 2],
    left: u32,
}

impl Flow {
    /// Finds them anew where a page has any box that trims, and lets go of what
    /// was laid out with others.
    pub(crate) fn trim_margins(&mut self) {
        if self.trims.is_empty() && self.trimmed.is_empty() {
            return;
        }
        let mut all: Vec<Id> = self.trims.iter().copied().collect();
        all.sort_unstable();
        let mut new = Trimmed::new();
        for id in all {
            let n = self.node(id);
            let look = n.look.clone();
            if n.is_free || look.trims == [false; 2] {
                self.trims.remove(&id);
                continue;
            }
            // Items of flexible boxes and grids keep theirs.
            let is_block = matches!(
                look.display,
                Display::Block
                    | Display::FlowRoot
                    | Display::ListItem
                    | Display::InlineBlock
                    | Display::Cell
                    | Display::Caption
            );
            let sides = look.mode.sides([0usize, 1, 2, 3]);
            for is_last in [false, true] {
                if !is_block || !look.trims[usize::from(is_last)] {
                    continue;
                }
                let mut end = End {
                    mode: look.mode,
                    is_last,
                    sides: match is_last {
                        false => [sides.before, sides.after],
                        true => [sides.after, sides.before],
                    },
                    left: MOST,
                };
                self.trim_end(id, &mut end, 0, &mut new);
            }
        }
        let old = std::mem::take(&mut self.trimmed);
        let mut changed: Vec<Id> = (new.iter())
            .filter(|(id, t)| old.get(*id) != Some(*t))
            .map(|(id, _)| *id)
            .collect();
        changed.extend(old.keys().filter(|id| !new.contains_key(*id)));
        self.trimmed = new;
        for id in changed {
            if !self.node(id).is_free {
                self.touch(id);
            }
        }
    }
    /// Goes along what is in a box from one end, up to the first thing that
    /// keeps margins apart. Tells whether there was none.
    fn trim_end(&mut self, id: Id, end: &mut End, depth: u32, out: &mut Trimmed) -> bool {
        if depth > DEEPEST {
            return false;
        }
        let kids = self.flow_boxes(id);
        let in_columns = self.node(id).look.columns.is_some();
        for i in 0..kids.len() {
            let k = kids[if end.is_last { kids.len() - 1 - i } else { i }];
            if end.left == 0 {
                return false;
            }
            end.left -= 1;
            let look = self.node(k).look.clone();
            if look.is_out() || look.floats() {
                continue;
            }
            if self.is_inline(k) {
                if self.is_blank(k) {
                    continue;
                }
                // Blocks may stand in a box along lines, and that has an edge
                // where it begins or ends.
                let is_open =
                    matches!(self.node(k).kind, Kind::Box) && look.display == Display::Inline && {
                        let e = self.edges(k, None);
                        let (inner, margin) =
                            (look.mode.sides(e.inner()), look.mode.sides(e.margin));
                        match end.is_last {
                            false => inner.start == 0.0 && margin.start == 0.0,
                            true => inner.end == 0.0 && margin.end == 0.0,
                        }
                    };
                if !is_open || !self.trim_end(k, end, depth + 1, out) {
                    return false;
                }
                continue;
            }
            // Text in columns has margins of its own at the end of each.
            if in_columns && !look.column_span_all {
                return false;
            }
            if self.hollowness(k, end.mode) == Hollow::Yes {
                self.trim_all(k, end, out);
                continue;
            }
            out.entry(k).or_default()[end.sides[0]] = true;
            if self.lets_through(k, end) {
                self.trim_end(k, end, depth + 1, out);
            }
            return false;
        }
        true
    }
    /// Whether the margin at one end of a box touches that of what is in it.
    fn lets_through(&self, id: Id, end: &End) -> bool {
        if self.is_closed(id, end.mode) {
            return false;
        }
        let look = &self.node(id).look;
        let axis = end.mode.block();
        let is_free = |l: Len| matches!(l, Len::Auto | Len::MinContent | Len::FitContent);
        let is_high =
            !is_free(look.size[axis]) || !is_free(look.min[axis]) && look.min[axis] != Len::ZERO;
        look.border[end.sides[0]] == 0.0
            && look.padding[end.sides[0]] == Len::ZERO
            && !(end.is_last && is_high)
    }
    /// The margins above and below a box that takes no room all fall together,
    /// with those of what is in it.
    fn trim_all(&mut self, id: Id, end: &mut End, out: &mut Trimmed) {
        let mut work = vec![id];
        while let Some(i) = work.pop().filter(|_| end.left > 0) {
            end.left -= 1;
            let look = &self.node(i).look;
            if look.is_out() || look.floats() {
                continue;
            }
            if !self.is_inline(i) {
                let t = out.entry(i).or_default();
                end.sides.iter().for_each(|&s| t[s] = true);
            }
            work.extend(self.flow_boxes(i).iter());
        }
    }
    /// The margin a side of a box would have if nothing around it took it away.
    pub fn trimmed_margin(&self, id: Id, side: usize) -> Option<f32> {
        let is_trimmed = self.trimmed.get(&id)?.get(side).copied()?;
        let n = self.node(id);
        let around = n.place.holder;
        let whole = (around != crate::PAGE).then(|| {
            let axis = self.node(around).look.mode.line();
            let p = &self.node(around).place;
            let edge = |i: usize| p.padding[i] + p.border[i];
            let edges = if axis == 0 {
                edge(1) + edge(3)
            } else {
                edge(0) + edge(2)
            };
            (p.size[axis] - edges).max(0.0)
        });
        let margin = self.len(n.look.margin[side], whole).unwrap_or(0.0);
        is_trimmed.then_some(margin)
    }
}
