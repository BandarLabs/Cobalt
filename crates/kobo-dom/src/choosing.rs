//! What a tree remembers for the sake of its `select` elements: the order in
//! which options came, and which option a `selectedcontent` shows a copy of.
//!
//! A `select` with one choice stands at the option that came last of those that
//! ask to be chosen, and only the tree sees options come. Everything here costs
//! nothing in a page without options.

use crate::tree::{Data, Dom, NodeId, NO_REGISTRY};
use html5ever::{local_name, ns};
use std::collections::HashMap;

/// A `select` that nobody asks about while a script fills it again and again
/// forgets what came first.
const MOST_ARRIVALS: usize = 1 << 16;

#[derive(Default)]
pub struct Choosing {
    /// There may be an option somewhere.
    pub(crate) any: bool,
    /// What came into each `select` with options in it, in order, since the
    /// page last worked out which one is chosen.
    arrivals: HashMap<NodeId, Vec<NodeId>>,
    /// The option that the `selectedcontent` elements of a `select` show.
    shown: HashMap<NodeId, Option<NodeId>>,
    /// The `select` that a parser has not read to its end.
    open: Option<NodeId>,
    /// Those that parsers have come to the end of, until the page asks.
    read: Vec<NodeId>,
}
impl Choosing {
    /// Forgets a node whose place is given back.
    pub(crate) fn freed(&mut self, n: NodeId) {
        if !self.any {
            return;
        }
        self.arrivals.remove(&n);
        self.shown.remove(&n);
        for s in self.shown.values_mut().filter(|s| **s == Some(n)) {
            *s = None;
        }
        self.open = self.open.filter(|&s| s != n);
        self.read.retain(|&s| s != n);
    }
}

impl Dom {
    /// The nearest `select` that has this node in it.
    fn select_around(&self, n: NodeId) -> Option<NodeId> {
        self.ancestors(n)
            .find(|&a| self.is_html(a, &local_name!("select")))
    }
    /// Writes down that nodes with options in them have come to `parent`.
    pub(crate) fn note_options(&mut self, nodes: &[NodeId], parent: NodeId) {
        if !self.choosing.any {
            return;
        }
        // The rest cannot bring any, which is quicker to see than what is
        // above.
        let may = |&n: &NodeId| self.first(n).is_some() || self.is_html(n, &local_name!("option"));
        let nodes: Vec<NodeId> = nodes.iter().copied().filter(may).collect();
        if nodes.is_empty() {
            return;
        }
        let select = if self.is_html(parent, &local_name!("select")) {
            Some(parent)
        } else {
            self.select_around(parent)
        };
        let Some(select) = select else { return };
        let list = self.choosing.arrivals.entry(select).or_default();
        list.extend(nodes);
        if list.len() > MOST_ARRIVALS {
            list.drain(..MOST_ARRIVALS / 2);
        }
    }
    /// What came into a `select` since [`Dom::forget_arrivals`], in order.
    pub fn arrivals(&self, select: NodeId) -> &[NodeId] {
        self.choosing
            .arrivals
            .get(&select)
            .map_or(&[], |list| list.as_slice())
    }
    pub fn forget_arrivals(&mut self, select: NodeId) {
        self.choosing.arrivals.remove(&select);
    }

    /// The option whose copy a `select` shows in its `selectedcontent`.
    pub fn shown_option(&self, select: NodeId) -> Option<NodeId> {
        self.choosing.shown.get(&select).copied().flatten()
    }
    pub fn set_shown_option(&mut self, select: NodeId, option: Option<NodeId>) {
        self.choosing.shown.insert(select, option);
    }
    /// Whether a parser is still inside of this `select`.
    pub fn is_select_open(&self, select: NodeId) -> bool {
        self.choosing.open == Some(select)
    }
    pub fn has_read_selects(&self) -> bool {
        !self.choosing.read.is_empty()
    }
    /// The `select` elements with a `selectedcontent` that parsers have read to
    /// the end since somebody last asked.
    pub fn take_read_selects(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.choosing.read)
    }
    pub(crate) fn select_begins(&mut self, select: NodeId) {
        self.choosing.open = Some(select);
    }
    /// The parser has come to the end of a `select`. The last option in it may
    /// have ended along with it, without an end of its own.
    pub(crate) fn select_ends(&mut self, select: NodeId) {
        if self.choosing.open == Some(select) {
            self.choosing.open = None;
        }
        if !self.shows_options() || self.shown_places(select).is_empty() {
            return;
        }
        if self.shown_option(select).is_none() {
            let options = self.options_in(select);
            let asks = |n: &NodeId| self.has_attr(*n, &local_name!("selected"));
            let chosen = options.iter().rev().copied().find(asks).or_else(|| {
                let mut all = options.iter().copied();
                all.find(|&n| self.shows_one_line(select) && !self.is_option_off(n))
            });
            if let Some(n) = chosen {
                self.show(select, n);
            }
        }
        self.choosing.read.push(select);
    }
    /// The options of a `select`, as far as the parser can put them.
    fn options_in(&self, select: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut at = self.first(select);
        while let Some(n) = at {
            let html = self.element(n).filter(|e| e.name.ns == ns!(html));
            let ends = html.is_some_and(|e| {
                matches!(
                    &*e.name.local,
                    "datalist" | "hr" | "option" | "select" | "selectedcontent"
                )
            });
            if !ends {
                at = self.following(n, select);
                continue;
            }
            if self.is_html(n, &local_name!("option")) {
                out.push(n);
            }
            at = self.after(n, select);
        }
        out
    }
    /// Whether a `select` shows its choice in one line, where the first option
    /// counts as chosen when none asks to be.
    fn shows_one_line(&self, select: NodeId) -> bool {
        let size = self.attr(select, &local_name!("size"));
        let size = size.and_then(|t| t.to_str().trim().parse::<u32>().ok());
        !self.has_attr(select, &local_name!("multiple")) && size.unwrap_or(1) <= 1
    }
    fn is_option_off(&self, option: NodeId) -> bool {
        let off = |n: NodeId| self.has_attr(n, &local_name!("disabled"));
        let group = self
            .ancestors(option)
            .take_while(|&a| !self.is_html(a, &local_name!("select")))
            .find(|&a| self.is_html(a, &local_name!("optgroup")));
        off(option) || group.is_some_and(off)
    }

    /// The parser has come to the end of an option. If that is the chosen one,
    /// the `select` it belongs to shows a copy of what is in it.
    pub fn show_option(&mut self, option: NodeId) {
        if !self.shows_options() {
            return;
        }
        let Some(select) = self.select_around(option) else {
            return;
        };
        if self.has_attr(select, &local_name!("multiple")) {
            // All of them are shown, once they are all there.
            return;
        }
        let asks = self.has_attr(option, &local_name!("selected"));
        let first = || {
            self.shown_option(select).is_none()
                && self.shows_one_line(select)
                && !self.is_option_off(option)
        };
        if asks || first() {
            self.show(select, option);
        }
    }
    fn show(&mut self, select: NodeId, option: NodeId) {
        let places = self.shown_places(select);
        if places.is_empty() || places.iter().any(|&p| self.contains(option, p)) {
            return;
        }
        self.set_shown_option(select, Some(option));
        for place in places {
            let copies = self.copy_seen(option, place, false);
            self.replace_all(place, Some(copies));
            self.free(copies);
        }
    }
    /// The `selectedcontent` elements that show what is chosen in a `select`.
    /// One inside of an option, of another one, or of a `select` within the
    /// `select` never does: it would show itself.
    pub fn shown_places(&self, select: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        if !self.shows_options() {
            return out;
        }
        let around = |n: NodeId| {
            self.is_html(n, &local_name!("option")) || self.is_html(n, &local_name!("select"))
        };
        let shows = |n: NodeId| self.is_html(n, &local_name!("selectedcontent"));
        if self.ancestors(select).any(|n| around(n) || shows(n)) {
            return out;
        }
        let mut at = self.first(select);
        while let Some(n) = at {
            if shows(n) {
                out.push(n);
            }
            at = if shows(n) || around(n) {
                self.after(n, select)
            } else {
                self.following(n, select)
            };
        }
        out
    }
    /// A fragment with copies of what is in an option, or of the option as a
    /// whole, for a `selectedcontent`.
    ///
    /// Scripts have run where they are, and a frame or a plugin would load a
    /// second time, so these are left out with all that is in them.
    pub fn copy_seen(&mut self, option: NodeId, place: NodeId, whole: bool) -> NodeId {
        let doc = self.node(place).doc;
        let copies = self.make_fragment(doc);
        let tops: Vec<NodeId> = if whole {
            vec![option]
        } else {
            self.children(option).collect()
        };
        for top in tops {
            if self.is_left_out(top) {
                continue;
            }
            if self.is_full() {
                self.cut_short();
                break;
            }
            let mut work = Vec::new();
            let copy = self.clone_one(top, (doc, NO_REGISTRY), true, &mut work);
            while let Some((from, to, place)) = work.pop() {
                if self.is_full() {
                    self.cut_short();
                    break;
                }
                if self.is_left_out(from) {
                    continue;
                }
                let copy = self.clone_one(from, place, true, &mut work);
                self.link(copy, to, None);
            }
            self.link(copy, copies, None);
        }
        copies
    }
    fn is_left_out(&self, n: NodeId) -> bool {
        self.is_script(n)
            || matches!(&self.node(n).data, Data::Element(e)
                if e.name.ns == ns!(html)
                    && matches!(&*e.name.local, "embed" | "frame" | "iframe" | "object"))
    }
}
