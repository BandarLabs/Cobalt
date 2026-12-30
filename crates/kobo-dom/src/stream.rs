//! Markup that is read piece by piece into a place in a tree that is there
//! already, which is what `streamHTML()` and its relatives do, and markup of
//! which a filter leaves something out.
//!
//! The parser believes it fills a root element of its own. What it puts there
//! goes to the place instead, and what a filter does not want never gets into
//! the tree at all: it stays beside it, so that the parser can go on as if it
//! had been put where it belongs. Taking it out of the finished tree would not
//! do. By then its attributes have been read, its pictures asked for and its
//! custom elements made, and what the parser has moved around it stands in the
//! wrong place.

use crate::tree::{Attribute, Change, Data, Dom, NodeId};
use html5ever::QualName;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

/// What becomes of a node that was just read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kept {
    Whole,
    /// Only what is in it, in its place.
    Children,
    Nothing,
}
/// Judges the nodes before they go into the tree, and the attributes before
/// there is an element that has them.
pub trait Filter {
    fn node(&self, data: &Data) -> Kept;
    fn attribute(&self, tag: &QualName, a: &Attribute) -> bool;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    pub parent: NodeId,
    /// What stands behind; `None` for the end of the parent.
    pub before: Option<NodeId>,
}
impl Place {
    fn is_there(self, dom: &Dom) -> bool {
        self.before
            .is_none_or(|b| dom.parent(b) == Some(self.parent))
    }
}

/// Where a parser puts what it reads.
pub struct Target {
    place: Place,
    filter: Option<Box<dyn Filter>>,
    /// The element the parser takes for its root.
    pub(crate) root: Cell<Option<NodeId>>,
    /// The node that stood behind the place has gone elsewhere, so there is no
    /// such place any more.
    lost: Cell<bool>,
    /// Elements that did not go into the tree, and where they would have. In
    /// the place of some there is what was in them.
    beside: RefCell<HashMap<NodeId, (Option<Place>, bool)>>,
    /// Those whose own place is the end of what is in another element, by that
    /// element.
    ends: RefCell<HashMap<NodeId, Vec<NodeId>>>,
    /// What is in the elements that did not go into the tree at all.
    out: RefCell<HashSet<NodeId>>,
}

impl Target {
    pub fn new(place: Place, filter: Option<Box<dyn Filter>>) -> Target {
        Target {
            place,
            filter,
            root: Cell::new(None),
            lost: Cell::new(false),
            beside: RefCell::default(),
            ends: RefCell::default(),
            out: RefCell::default(),
        }
    }
    /// For a whole document that is read through a filter. The parser fills the
    /// document itself, so no element stands in for anything.
    pub fn whole(doc: NodeId, filter: Box<dyn Filter>) -> Target {
        let place = Place {
            parent: doc,
            before: None,
        };
        let t = Target::new(place, Some(filter));
        t.root.set(Some(doc));
        t
    }
    /// Whether an element that is just being made may have an attribute. The
    /// one that only stands in for the place has them all.
    pub(crate) fn allows(&self, tag: &QualName, a: &Attribute) -> bool {
        self.root.get().is_none() || self.filter.as_ref().is_none_or(|f| f.attribute(tag, a))
    }
    pub(crate) fn place(&self) -> Place {
        self.place
    }
    /// Whether the place is gone.
    pub fn is_lost(&self, dom: &Dom) -> bool {
        self.lost.get() || !self.place.is_there(dom)
    }
    /// Whether something was to go there since.
    pub fn has_lost(&self) -> bool {
        self.lost.get()
    }
    pub fn held(&self) -> Vec<NodeId> {
        let mut all = vec![self.place.parent];
        all.extend(self.place.before);
        all.extend(self.root.get());
        for (&n, (place, _)) in self.beside.borrow().iter() {
            all.push(n);
            if let Some(p) = place {
                all.push(p.parent);
                all.extend(p.before);
            }
        }
        all
    }

    /// Where the end of what is in `parent` really is. `None` when that place
    /// is gone.
    pub(crate) fn inside(&self, dom: &Dom, parent: NodeId) -> Option<Place> {
        let place = if self.root.get() == Some(parent) {
            if self.is_lost(dom) {
                self.lost.set(true);
                return None;
            }
            self.place
        } else {
            self.resolved(parent)?
        };
        if place.is_there(dom) {
            return Some(place);
        }
        if place == self.place {
            self.lost.set(true);
        }
        None
    }
    /// The end of what is in an element, which is elsewhere for one that did not
    /// go into the tree. That may turn out for the element around it only after
    /// this one has got its place there, so the way can have several steps. It
    /// is noted down so that nobody goes it twice.
    fn resolved(&self, parent: NodeId) -> Option<Place> {
        let mut beside = self.beside.borrow_mut();
        let (mut at, mut way) = (parent, Vec::new());
        let found = loop {
            match beside.get(&at) {
                Some(&(place, true)) => {
                    way.push(at);
                    match place {
                        // None is longer than there are elements, unless one
                        // leads back to itself.
                        Some(p) if p.before.is_none() && way.len() <= beside.len() => at = p.parent,
                        _ => break place,
                    }
                }
                _ => {
                    break Some(Place {
                        parent: at,
                        before: None,
                    })
                }
            }
        };
        for n in way {
            beside.insert(n, (found, true));
        }
        found
    }
    /// All that is in an element goes into another one that takes its place
    /// around it, and so does what would have been there.
    pub(crate) fn move_inside(&self, from: NodeId, to: NodeId) {
        let Some(all) = self.ends.borrow_mut().remove(&from) else {
            return;
        };
        let mut beside = self.beside.borrow_mut();
        let end = |parent| Place {
            parent,
            before: None,
        };
        let there = |n: &NodeId| match beside.get_mut(n) {
            Some((place, _)) if *place == Some(end(from)) => {
                *place = Some(end(to));
                true
            }
            _ => false,
        };
        let all: Vec<NodeId> = all.into_iter().filter(there).collect();
        self.ends.borrow_mut().entry(to).or_default().extend(all);
    }
    fn note_end(&self, n: NodeId, place: Option<Place>) {
        if let Some(p) = place.filter(|p| p.before.is_none()) {
            self.ends.borrow_mut().entry(p.parent).or_default().push(n);
        }
    }
    /// The place right before a node, which may be one that is not in the
    /// tree.
    pub(crate) fn before(&self, dom: &Dom, n: NodeId) -> Option<Place> {
        let beside = self.beside.borrow().get(&n).copied();
        if let Some((place, _)) = beside {
            let place = place.and_then(|p| match p.before {
                None => self.resolved(p.parent),
                Some(_) => Some(p),
            });
            return place.filter(|p| p.is_there(dom));
        }
        dom.parent(n).map(|parent| Place {
            parent,
            before: Some(n),
        })
    }
    /// Whether the parser would find this node in the tree if there were no
    /// filter.
    pub(crate) fn has(&self, dom: &Dom, n: NodeId) -> bool {
        dom.parent(n).is_some() || self.beside.borrow().contains_key(&n)
    }
    pub(crate) fn is_beside(&self, n: NodeId) -> bool {
        self.beside.borrow().contains_key(&n)
    }
    /// Notes where an element that did not go into the tree would be now. False
    /// for one that did.
    pub(crate) fn move_beside(&self, n: NodeId, place: Option<Place>) -> bool {
        match self.beside.borrow_mut().get_mut(&n) {
            Some(b) => b.0 = place,
            None => return false,
        }
        self.note_end(n, place);
        true
    }

    /// Decides about a node that goes to `place` for the first time. Gives the
    /// place when it is to go there.
    pub(crate) fn admit(&self, dom: &mut Dom, n: NodeId, place: Option<Place>) -> Option<Place> {
        let kept = match (&self.filter, place) {
            (_, None) => Kept::Nothing,
            (Some(f), _) => f.node(&dom.node(n).data),
            (None, _) => Kept::Whole,
        };
        if kept == Kept::Whole {
            return place;
        }
        if dom.is_element(n) {
            let open = kept == Kept::Children;
            self.beside.borrow_mut().insert(n, (place, open));
            self.note_end(n, place);
            if let Some(place) = place.filter(|_| open) {
                // The parser may have filled it before it put it somewhere.
                let children: Vec<NodeId> = dom.children(n).collect();
                for c in children {
                    dom.insert(c, place.parent, place.before);
                }
            }
            // No custom element comes to life there.
            if let Some(e) = dom.element_mut(n) {
                e.registry = crate::NO_REGISTRY;
                e.keep_no_registry = true;
            }
        }
        None
    }
    /// Whether a new node goes into something that is not in the tree.
    pub(crate) fn is_out(&self, parent: NodeId, n: NodeId) -> bool {
        let mut out = self.out.borrow_mut();
        let is_out =
            out.contains(&parent) || matches!(self.beside.borrow().get(&parent), Some((_, false)));
        if is_out {
            out.insert(n);
        }
        is_out
    }
    pub(crate) fn wants(&self, dom: &Dom, n: NodeId) -> bool {
        let filter = self.filter.as_ref();
        filter.is_none_or(|f| f.node(&dom.node(n).data) == Kept::Whole)
    }
}
/// Text on its way into the tree. It arrives in small bits, and goes there in
/// one go, so that whoever watches the page hears of it once.
#[derive(Default)]
pub(crate) struct Pending(RefCell<Option<(Place, String)>>);
impl Pending {
    pub fn add(&self, dom: &mut Dom, place: Place, t: &str) {
        let mut text = self.0.borrow_mut();
        match &mut *text {
            Some((p, s)) if *p == place => s.push_str(t),
            _ => {
                drop(text);
                self.flush(dom);
                *self.0.borrow_mut() = Some((place, t.into()));
            }
        }
    }
    /// Puts the text where it goes. Has to come before anything else happens
    /// to the tree.
    pub fn flush(&self, dom: &mut Dom) {
        let Some((place, t)) = self.0.borrow_mut().take() else {
            return;
        };
        if !place.is_there(dom) {
            return;
        }
        let prev = match place.before {
            Some(b) => dom.prev(b),
            None => dom.node(place.parent).last,
        };
        match prev.filter(|&p| matches!(dom.node(p).data, Data::Text(_))) {
            Some(p) if dom.watched => {
                let end = dom.length(p);
                let text = crate::Text::from(&*t);
                dom.replace_data(p, end, 0, &text)
                    .expect("the end is not past the end");
            }
            Some(p) => dom.push_text(p, &t),
            None => {
                let doc = dom.node(place.parent).doc;
                let n = dom.make_text(doc, crate::Text::from(&*t));
                dom.insert(n, place.parent, place.before);
            }
        }
    }
}
/// Makes nothing be fetched, run or set up for an element that is not wanted.
/// `since` is how many changes there were before it was made: looking through
/// all of them for each of many such elements would take far too long.
pub(crate) fn forget(dom: &mut Dom, n: NodeId, since: usize) {
    let late = dom.changes.split_off(since.min(dom.changes.len()));
    let of_it = |c: &Change| matches!(c, Change::Read(m) | Change::Made(m) | Change::Handlers(m) if *m == n);
    dom.changes.extend(late.into_iter().filter(|c| !of_it(c)));
}
