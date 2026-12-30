//! Roughly how many bytes the document takes, and what happens when it has
//! grown as large as it may.
//!
//! What is made is counted as it comes, and nothing is taken off when it goes:
//! whoever owns the document asks for [`Dom::weigh`] once in a while and starts
//! again from there. Counting is not worth more care than that.

use crate::{Data, Dom, NodeId};
use html5ever::{local_name, ns};

/// An element in the page, with the style, the box and the place on the page
/// it gets, and one that is in no page. Found by measuring pages of nothing
/// but elements, and made smaller by what the narrow pointers of the reader
/// save.
pub const ELEMENT: usize = 1500;
const LOOSE: usize = 300;
/// Any other node, without its text, and one that is shown.
pub const NODE: usize = 150;
const SHOWN: usize = 900;
/// What a letter takes once it has a place in a line.
const LETTER: usize = 12;
/// An attribute, without its value.
pub const ATTRIBUTE: usize = 60;

impl Data {
    /// What it takes when it has a place on the page or not.
    pub(crate) fn weigh(&self, shown: bool) -> usize {
        match self {
            Data::Free(_) => std::mem::size_of::<crate::Node>(),
            Data::Element(e) => {
                let attrs = e.attrs.iter().map(|a| ATTRIBUTE + a.value.bytes());
                attrs.sum::<usize>() + if shown { ELEMENT } else { LOOSE }
            }
            Data::Text(t) if shown => SHOWN + t.bytes() * LETTER,
            Data::Text(t) | Data::CData(t) | Data::Comment(t) => NODE + t.bytes(),
            Data::Instruction(i) => NODE + i.0.bytes() + i.1.bytes(),
            Data::Attr { value, .. } => NODE + value.bytes(),
            Data::Document(_) | Data::Doctype(_) | Data::Fragment(_) => NODE,
        }
    }
}
impl Dom {
    /// The text of a script or a style sheet has no place in a line.
    fn is_shown(&self, n: &crate::Node) -> bool {
        n.connected
            && !n.layout_deferred
            && !n.parent.is_some_and(|p| {
                self.is_html(p, &local_name!("script")) || self.is_html(p, &local_name!("style"))
            })
    }
    fn node_weight(&self, n: &crate::Node) -> usize {
        // A native select owns a single replaced box. Its direct option
        // elements cost DOM storage, menu state and an index entry, but
        // never have a separate flow box. Keep charging all attributes,
        // child nodes, mutations and text independently. Moving an option
        // into ordinary content charges the full layout cost again.
        if n.connected
            && matches!(&n.data, Data::Element(e) if e.name.ns == ns!(html) && e.name.local == local_name!("option"))
            && n.parent
                .is_some_and(|id| self.is_html(id, &local_name!("select")))
        {
            const MENU_ENTRY: usize = 128;
            return n.data.weigh(false) + MENU_ENTRY;
        }
        n.data.weigh(self.is_shown(n))
    }
    /// A hint for accounting only. CSS can override these declarations, so
    /// layout must reserve the usual amount if it reaches the descendants.
    fn defers_children(&self, id: NodeId) -> bool {
        self.node(id).layout_deferred
            || self.has_attr(id, &local_name!("hidden"))
            || self.attr(id, &local_name!("style")).is_some_and(|text| {
                if text.len() > 64 {
                    return false;
                }
                let style = text.to_str();
                let style = style.trim().trim_end_matches(';').trim_end();
                style.split_once(':').is_some_and(|(key, value)| {
                    key.trim_end().eq_ignore_ascii_case("display")
                        && value.trim_start().eq_ignore_ascii_case("none")
                })
            })
    }

    /// A fragment parser connects its nodes to a temporary document without
    /// a window before moving them home. Do not bill them for boxes twice.
    /// Parents are visited first while connecting a whole subtree.
    pub(crate) fn grow_shown(&mut self, id: NodeId) {
        let n = self.node(id);
        // The template element also normally has no box of its own. Its
        // attributes, content fragment and all their nodes still count.
        let deferred = self.document(n.doc).is_some_and(|d| !d.has_window)
            || self.is_html(id, &local_name!("template"))
            || n.parent.is_some_and(|p| self.defers_children(p));
        self.node_mut(id).layout_deferred = deferred;
        let n = self.node(id);
        self.grown += self.node_weight(n) - n.data.weigh(false);
    }

    /// Reserve the full box and text estimate before layout can build them.
    /// This also covers a later reveal or an overriding stylesheet. On
    /// failure leave the node unreserved so retries cannot bypass the limit.
    pub fn reserve_layout(&mut self, id: NodeId) -> bool {
        let n = self.node(id);
        if !n.layout_deferred {
            return true;
        }
        let old = self.node_weight(n);
        self.node_mut(id).layout_deferred = false;
        let extra = self.node_weight(self.node(id)) - old;
        if extra > self.room.saturating_sub(self.grown) {
            self.node_mut(id).layout_deferred = true;
            self.cut_short();
            return false;
        }
        self.grown += extra;
        true
    }
    /// Notes that so many letters have come to a text.
    pub(crate) fn grow_text(&mut self, id: NodeId, letters: usize) {
        let shown = self.is_shown(self.node(id));
        self.grown += letters * if shown { LETTER } else { 1 };
    }
    /// Everything in the document and beside it, counted anew.
    pub fn weigh(&self) -> usize {
        let nodes: usize = self.all().map(|n| self.node_weight(n)).sum();
        let touches = self.touches.all.len() * std::mem::size_of::<crate::Touch>();
        let changes = self.changes.iter().map(|c| match c {
            crate::Change::Attribute { old, new, .. } => [old, new]
                .map(|t| t.as_ref().map_or(0, crate::Text::bytes))
                .iter()
                .sum(),
            crate::Change::Data { old, .. } => old.bytes(),
            _ => 0,
        });
        let changes =
            self.changes.len() * std::mem::size_of::<crate::Change>() + changes.sum::<usize>();
        nodes + touches + changes
    }
    /// Whether there is no room for more. Whoever makes nodes in a long loop
    /// asks, and calls [`Dom::cut_short`] when it stops for that.
    #[inline]
    pub fn is_full(&self) -> bool {
        self.grown > self.room
    }
    /// Notes that something was left out for want of room, so that nobody goes
    /// on as if all were there.
    pub fn cut_short(&mut self) {
        self.is_cut = true;
    }
}

#[test]
fn moving_an_option_out_of_a_select_restores_its_layout_cost() {
    let (mut dom, doc) = crate::tests::page("<select id=s></select><div id=d></div>");
    let select = dom.by_id(doc, &"s".into()).unwrap();
    let host = dom.by_id(doc, &"d".into()).unwrap();
    let option = dom.make_element(doc, crate::tree::html_name("option"));
    let loose = dom.node_weight(dom.node(option));
    let before = dom.grown;
    dom.append(option, select);
    let menu = dom.node_weight(dom.node(option));
    assert!(loose < menu && menu < ELEMENT);
    assert_eq!(dom.grown - before, menu - loose);
    dom.append(option, host);
    assert_eq!(dom.node_weight(dom.node(option)), ELEMENT);
}

#[test]
fn hidden_descendants_pay_for_layout_only_once_when_revealed() {
    let (mut dom, doc) = crate::tests::page(
        "<main style='display: none;'><section><b id=x>text</b></section></main>",
    );
    let x = dom.by_id(doc, &"x".into()).unwrap();
    let text = dom.first(x).unwrap();
    let initial = dom.grown;
    assert!(dom.reserve_layout(x));
    assert!(dom.reserve_layout(text));
    assert_eq!(
        dom.grown - initial,
        ELEMENT - LOOSE + SHOWN - NODE
            + match &dom.node(text).data {
                Data::Text(t) => t.bytes() * (LETTER - 1),
                _ => unreachable!(),
            }
    );
    let after = dom.grown;
    assert!(dom.reserve_layout(x));
    assert!(dom.reserve_layout(text));
    assert_eq!(dom.grown, after);
}

#[test]
fn a_hidden_branch_cannot_bypass_the_layout_limit_on_reveal() {
    let (mut dom, doc) = crate::tests::page("<main hidden><section><b id=x></b></section></main>");
    let x = dom.by_id(doc, &"x".into()).unwrap();
    dom.room = dom.grown + ELEMENT - LOOSE - 1;
    assert!(!dom.reserve_layout(x));
    assert!(dom.is_cut);
    assert!(!dom.reserve_layout(x));
}

#[test]
fn a_template_pays_for_its_own_box_when_layout_reaches_it() {
    let (mut dom, doc) = crate::tests::page("<body><template id=t><b>saved</b></template>");
    let t = dom.by_id(doc, &"t".into()).unwrap();
    let content = dom.element(t).unwrap().content.unwrap();
    let child = dom.first(content).unwrap();
    let loose = dom.node(t).data.weigh(false);
    assert_eq!(dom.node_weight(dom.node(t)), loose);
    let before = dom.grown;
    assert!(dom.reserve_layout(t));
    assert_eq!(dom.grown - before, ELEMENT - LOOSE);
    assert_eq!(dom.node_weight(dom.node(t)), loose + ELEMENT - LOOSE);
    // Its inert contents stay detached until someone moves them.
    assert_eq!(dom.node_weight(dom.node(child)), LOOSE);
    dom.append(child, dom.parent(t).unwrap());
    assert_eq!(dom.node_weight(dom.node(child)), ELEMENT);
}
