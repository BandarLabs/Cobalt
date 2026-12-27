//! Places in the tree, and what lies between two of them.
//!
//! The standard describes copying and taking out a range by recursion. A page
//! may be nested thousands deep, so here the way down to each end is walked
//! with a list, in the order the recursion would have had.

use crate::text::Text;
use crate::tree::{Data, Dom, DomError, DomResult, NodeId, RangeEnds};
use std::cmp::Ordering;

/// A node and an offset in it.
pub type Point = (NodeId, u32);

/// What to do with the contents of a range.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Take {
    Copy,
    Out,
    Away,
}

/// Contents that were copied or taken out.
pub struct Taken {
    /// Empty when they were only taken away.
    pub fragment: NodeId,
    /// Each node that was copied, its copy, and whether everything below came
    /// along.
    pub copies: Vec<(NodeId, NodeId, bool)>,
    /// Where both ends of the range belong now.
    pub place: Option<Point>,
}

impl Dom {
    /// Which of two places in one tree comes first.
    pub fn order_points(&self, a: Point, b: Point) -> Ordering {
        if a.0 == b.0 {
            return a.1.cmp(&b.1);
        }
        // An end inside a child is behind that child's beginning.
        if let Some(child) = self.child_towards(a.0, b.0) {
            return match self.index_below(child, a.1) {
                true => Ordering::Greater,
                false => Ordering::Less,
            };
        }
        if let Some(child) = self.child_towards(b.0, a.0) {
            return match self.index_below(child, b.1) {
                true => Ordering::Less,
                false => Ordering::Greater,
            };
        }
        self.order(a.0, b.0)
    }
    /// The child of `outer` that is `inner` or has it inside.
    pub fn child_towards(&self, outer: NodeId, inner: NodeId) -> Option<NodeId> {
        let mut at = inner;
        while let Some(p) = self.parent(at) {
            if p == outer {
                return Some(at);
            }
            at = p;
        }
        None
    }
    /// Whether a node has fewer than `n` siblings before it.
    fn index_below(&self, id: NodeId, n: u32) -> bool {
        let before = std::iter::successors(self.prev(id), |&x| self.prev(x));
        (before.take(n as usize).count() as u32) < n
    }
    pub fn child_at(&self, id: NodeId, i: u32) -> Option<NodeId> {
        self.children(id).nth(i as usize)
    }
    /// The nearest node that has both inside it, or is one of them.
    pub fn common_ancestor(&self, a: NodeId, b: NodeId) -> Option<NodeId> {
        let depth = |n| self.ancestors(n).count();
        let (mut a, mut b) = (a, b);
        let (mut da, mut db) = (depth(a), depth(b));
        while a != b {
            if da >= db {
                a = self.parent(a)?;
                da = da.saturating_sub(1);
            } else {
                b = self.parent(b)?;
                db -= 1;
            }
        }
        Some(a)
    }
    /// The text between two places.
    pub fn text_between(&self, start: Point, end: Point) -> Text {
        let data = |n: NodeId| self.char_data(n).filter(|_| self.is_text(n));
        if start.0 == end.0 {
            if let Some(t) = data(start.0) {
                return t.slice(start.1 as usize, end.1 as usize);
            }
        }
        let mut out = Text::new();
        if let Some(t) = data(start.0) {
            out.push(&t.slice(start.1 as usize, t.len()));
        }
        let root = self.root(start.0);
        let mut at = self.first_after(start, root);
        let stop = self.first_after(end, root);
        while let Some(n) = at.filter(|_| at != stop) {
            if n != end.0 {
                if let Some(t) = data(n) {
                    out.push(t);
                }
            }
            at = self.following(n, root);
        }
        if let Some(t) = data(end.0) {
            out.push(&t.slice(0, end.1 as usize));
        }
        out
    }
    /// The first node in tree order that begins at or after a place.
    pub fn first_after(&self, p: Point, root: NodeId) -> Option<NodeId> {
        if self.char_data(p.0).is_some() {
            return self.after(p.0, root);
        }
        self.child_at(p.0, p.1).or_else(|| self.after(p.0, root))
    }
    /// The nodes on the way from the child of `top` that leads to `to` down to
    /// `to` itself.
    fn way_down(&self, top: NodeId, to: NodeId) -> Vec<NodeId> {
        let mut way = Vec::new();
        let mut at = to;
        while at != top {
            way.push(at);
            match self.parent(at) {
                Some(p) => at = p,
                None => break,
            }
        }
        way.reverse();
        way
    }
    /// Copies the contents of a range, takes them out, or takes them away.
    /// Nothing is changed when this fails.
    pub fn take_contents(&mut self, start: Point, end: Point, how: Take) -> DomResult<Taken> {
        let doc = self.node(start.0).doc;
        let mut t = Taking {
            how,
            copies: Vec::new(),
        };
        let done = |fragment, t: Taking, place| {
            Ok(Taken {
                fragment,
                copies: t.copies,
                place,
            })
        };
        if start == end {
            let f = self.make_fragment(doc);
            return done(f, t, None);
        }
        if start.0 == end.0 && self.char_data(start.0).is_some() {
            let f = self.make_fragment(doc);
            t.text(self, start.0, start.1, end.1, f);
            return done(f, t, None);
        }
        let top = self
            .common_ancestor(start.0, end.0)
            .expect("both ends are in one tree");
        let left = self.way_down(top, start.0);
        let right = self.way_down(top, end.0);
        let from = match left.first() {
            Some(&n) => self.next(n),
            None => self.child_at(top, start.1),
        };
        let until = match right.first() {
            Some(&n) => Some(n),
            None => self.child_at(top, end.1),
        };
        let between = self.siblings(from, until);
        if how != Take::Away {
            let doctype = |&n: &NodeId| matches!(self.node(n).data, Data::Doctype(_));
            if between.iter().any(doctype) {
                return Err(DomError(
                    "HierarchyRequestError",
                    "A doctype cannot leave its document.",
                ));
            }
        }
        let place = match left.first() {
            Some(&n) => (top, self.index_of(n) + 1),
            None => start,
        };
        let fragment = self.make_fragment(doc);

        // The shells are made on the way down and filled on the way up: what
        // is deepest comes first.
        let mut shells = Vec::new();
        let mut into = fragment;
        for &n in &left {
            if self.char_data(n).is_some() {
                break;
            }
            into = t.shell(self, n, into);
            shells.push(into);
        }
        for (i, &n) in left.iter().enumerate().rev() {
            if self.char_data(n).is_some() {
                let len = self.length(n);
                t.text(self, n, start.1, len, into);
                continue;
            }
            let from = match left.get(i + 1) {
                Some(&c) => self.next(c),
                None => self.child_at(n, start.1),
            };
            let rest = self.siblings(from, None);
            t.whole(self, rest, shells[i]);
        }
        t.whole(self, between, fragment);
        let mut into = fragment;
        for (i, &n) in right.iter().enumerate() {
            if self.char_data(n).is_some() {
                t.text(self, n, 0, end.1, into);
                break;
            }
            into = t.shell(self, n, into);
            let until = match right.get(i + 1) {
                Some(&c) => Some(c),
                None => self.child_at(n, end.1),
            };
            let first = self.first(n);
            let part = self.siblings(first, until);
            t.whole(self, part, into);
        }
        done(fragment, t, Some(place))
    }
    /// The siblings from one to the one before another.
    fn siblings(&self, from: Option<NodeId>, until: Option<NodeId>) -> Vec<NodeId> {
        if from == until {
            return Vec::new();
        }
        std::iter::successors(from, |&n| self.next(n))
            .take_while(|&n| Some(n) != until)
            .collect()
    }
    /// Whether some node other than text is cut in two by a range.
    pub fn cuts_node(&self, start: NodeId, end: NodeId) -> bool {
        let Some(top) = self.common_ancestor(start, end) else {
            return false;
        };
        [start, end].into_iter().any(|n| {
            let mut at = n;
            while at != top {
                if !self.is_text(at) {
                    return true;
                }
                match self.parent(at) {
                    Some(p) => at = p,
                    None => return false,
                }
            }
            false
        })
    }
    /// Puts a node at the beginning of a live range.
    pub fn insert_at_range(&mut self, range: &RangeEnds, node: NodeId) -> DomResult<()> {
        let bad = |why| Err(DomError("HierarchyRequestError", why));
        let (start, offset) = range.get().0;
        let text = self.is_text(start);
        if !text && self.char_data(start).is_some() {
            return bad("Nothing can be put into this node.");
        }
        if text && self.parent(start).is_none() {
            return bad("The text the range begins in has no parent.");
        }
        if start == node {
            return bad("The range begins in the node itself.");
        }
        let mut before = if text {
            Some(start)
        } else {
            self.child_at(start, offset)
        };
        let parent = before.and_then(|b| self.parent(b)).unwrap_or(start);
        self.check_insert(node, parent, before)?;
        if text {
            before = Some(self.split_text(start, offset)?);
        }
        if before == Some(node) {
            before = self.next(node);
        }
        self.remove(node);
        let at = match before {
            Some(b) => self.index_of(b),
            None => self.child_count(parent),
        };
        let count = match self.node(node).data {
            Data::Fragment(_) => self.child_count(node),
            _ => 1,
        };
        self.insert(node, parent, before);
        let (start, end) = range.get();
        if start == end {
            range.set((start, (parent, at + count)));
        }
        Ok(())
    }
}

struct Taking {
    how: Take,
    copies: Vec<(NodeId, NodeId, bool)>,
}
impl Taking {
    fn copy(&mut self, dom: &mut Dom, n: NodeId, deep: bool, into: NodeId) -> NodeId {
        let c = dom.clone_node(n, None, deep);
        self.copies.push((n, c, deep));
        dom.append(c, into);
        c
    }
    /// A node that is only partly in the range: it stays, and a copy without
    /// children goes along.
    fn shell(&mut self, dom: &mut Dom, n: NodeId, into: NodeId) -> NodeId {
        if self.how == Take::Away {
            return into;
        }
        self.copy(dom, n, false, into)
    }
    fn text(&mut self, dom: &mut Dom, n: NodeId, from: u32, to: u32, into: NodeId) {
        if self.how != Take::Away {
            let part = dom
                .char_data(n)
                .map(|t| t.slice(from as usize, to as usize))
                .unwrap_or_default();
            let c = self.copy(dom, n, false, into);
            dom.set_data(c, &part);
        }
        if self.how != Take::Copy {
            let _ = dom.replace_data(n, from, to - from, &Text::new());
        }
    }
    fn whole(&mut self, dom: &mut Dom, nodes: Vec<NodeId>, into: NodeId) {
        for n in nodes {
            match self.how {
                Take::Copy => {
                    self.copy(dom, n, true, into);
                }
                Take::Out => dom.append(n, into),
                Take::Away => dom.remove(n),
            }
        }
    }
}
