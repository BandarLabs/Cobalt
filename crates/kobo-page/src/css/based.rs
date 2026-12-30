//! Controls to choose by that a page draws itself: those for which it says
//! `appearance: base-select`.
//!
//! Such a one has other rules to begin with, and so has what is in it. These
//! rules hang on a value, which no selector can ask for, so they are added
//! here to what was found for an element, once it is known what that value is.
//! Most pages say nothing of the kind, and none of their elements is looked at
//! for it.

use super::cascade::{self, styles};
use super::decl::Name;
use super::index::{self, Index};
use super::matching::{self, Groups, Hit, Source};
use super::props;
use crate::choice;
use crate::page::{page, Page};
use kobo_dom::select::PseudoElement;
use kobo_dom::{local_name, ns, Dom, NodeId};
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use std::cell::Cell;
use std::rc::Rc;

thread_local! {
    /// Whether anything ever said that it looks as its page has it, or spoke
    /// of a picker.
    static ANY: Cell<bool> = const { Cell::new(false) };
}
pub fn note() {
    ANY.with(|a| a.set(true));
}
pub fn is_any() -> bool {
    ANY.with(Cell::get)
}

/// How a `select` is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum How {
    /// By the program, whatever is in it.
    #[default]
    Auto,
    /// As a box of the page that opens. What opens is of the page too with
    /// `picker`, and else it is what the program shows for all others.
    Menu { picker: bool },
    /// As a box of the page that holds all its options.
    List,
}
#[derive(Default)]
pub struct Based {
    /// Those that are not [`How::Auto`].
    hows: QuickMap<NodeId, How>,
    sheets: [Option<Rc<Index>>; 4],
    /// Controls that are drawn otherwise than before, and what is in them does
    /// not know of it yet.
    turned: Vec<NodeId>,
    /// Those that need a tree of their own to be drawn by, and may not have
    /// one yet.
    pub wanted: Vec<NodeId>,
}
impl Based {
    pub fn forget(&mut self) {
        self.hows.clear();
        self.turned.clear();
        self.wanted.clear();
    }
    pub fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.hows.retain(|n, _| !gone(*n));
        self.turned.retain(|n| !gone(*n));
        self.wanted.retain(|n| !gone(*n));
    }
    pub fn how(&self, select: NodeId) -> How {
        self.hows.get(&select).copied().unwrap_or_default()
    }
    pub fn runs(&self) -> impl Iterator<Item = &Rc<Index>> {
        self.sheets.iter().flatten()
    }
}

const MENU: usize = 0;
const PICKER: usize = 1;
const LIST: usize = 2;
const OPTIONS: usize = 3;
fn sheet(vm: &mut Vm, which: usize) -> Rc<Index> {
    if let Some(i) = &styles(vm).based.sheets[which] {
        return i.clone();
    }
    let text = [
        include_str!("base_menu.css"),
        include_str!("base_picker.css"),
        include_str!("base_list.css"),
        include_str!("base_options.css"),
    ][which];
    let screen = super::watch::screen(vm);
    let s = styles(vm);
    // They count for more than what all pages have, and for less than what
    // this one says.
    let i = index::fixed(text, 2, &screen, &mut s.pseudos);
    s.based.sheets[which] = Some(i.clone());
    s.questions = None;
    i
}
/// Looks for the rules in one of the sheets that are for an element.
fn give(vm: &mut Vm, which: usize, n: NodeId, all: &mut Vec<(u16, Hit)>) {
    let ix = sheet(vm, which);
    matching::add_own(vm, &ix, n, all);
}
/// The number that styles know `::picker(select)` by.
pub fn picker(vm: &mut Vm) -> u16 {
    let which = PseudoElement {
        name: "picker".into(),
        arg: Some("select".into()),
    };
    cascade::pseudo(vm, &Rc::new(which))
}
fn is_select(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("select"))
}
/// The control that an element is drawn by, if there are rules for it that
/// hang on how that is.
fn select_around(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let e = dom.element(n)?;
    match &*e.name.local {
        "option" | "optgroup" => {}
        "legend" => {
            let group = dom.parent(n)?;
            if !dom.is_html(group, &local_name!("optgroup")) {
                return None;
            }
        }
        "button" => return dom.parent(n).filter(|_| dom.is_first_button(n)),
        _ => return None,
    }
    if e.name.ns != ns!(html) {
        return None;
    }
    dom.ancestors(n).find(|&a| is_select(dom, a))
}

/// How a control is drawn, by the rules there are now.
pub fn how(vm: &mut Vm, select: NodeId) -> How {
    if !is_any() || !is_select(&page(vm).dom, select) {
        return How::Auto;
    }
    matching::groups(vm, select);
    styles(vm).based.how(select)
}
/// The same as it was when styles were asked for last.
pub fn last_how(p: &Page, select: NodeId) -> How {
    if !is_any() {
        return How::Auto;
    }
    p.part_ref::<cascade::Styles>()
        .map_or(How::Auto, |s| s.based.how(select))
}

/// Adds the rules that hang on how a control is drawn to those that were found
/// for it or for something in it.
pub(super) fn add(vm: &mut Vm, n: NodeId, all: &mut Vec<(u16, Hit)>) {
    let dom = &page(vm).dom;
    if !is_any() && is_select(dom, n) {
        // What a rule says is only read once something goes by it, and this may
        // be the first control that does.
        for (_, h) in all.iter().filter(|h| h.1.author) {
            h.source.with(|_| ());
        }
    } else if !is_any() && dom.is_html(n, &local_name!("option")) {
        // Somebody may ask about an option before anything else.
        if let Some(select) = select_around(dom, n) {
            matching::groups(vm, select);
        }
    }
    if !is_any() {
        return;
    }
    let dom = &page(vm).dom;
    let of = match is_select(dom, n) {
        true => Some(n),
        false => select_around(dom, n),
    };
    let Some(select) = of else { return };
    // Those from the last time are among what a change left.
    let old: Vec<Rc<Index>> = styles(vm).based.runs().cloned().collect();
    all.retain(|(_, h)| match &h.source {
        Source::Rule(ix, _) => !old.iter().any(|o| Rc::ptr_eq(o, ix)),
        _ => true,
    });
    if !dom_of(vm).node(n).connected {
        return;
    }
    if select != n {
        let how = how(vm, select);
        let is_button = dom_of(vm).is_html(n, &local_name!("button"));
        match how {
            How::Auto => {}
            How::Menu { .. } if is_button => give(vm, MENU, n, all),
            How::List if is_button => give(vm, LIST, n, all),
            How::Menu { picker: false } => {}
            _ => give(vm, OPTIONS, n, all),
        }
        return;
    }
    let is_list = choice::is_list(dom_of(vm), n);
    let which = picker(vm);
    if is_list {
        // Nothing opens there, whatever is said of it.
        all.retain(|h| h.0 != which && !is_within_picker(vm, h.0));
    }
    let how = decide(vm, n, all, is_list, which);
    match how {
        How::Auto => {}
        How::Menu { picker } => {
            give(vm, MENU, n, all);
            if picker {
                give(vm, PICKER, n, all);
            }
        }
        How::List => give(vm, LIST, n, all),
    }
    let b = &mut styles(vm).based;
    let was = match how {
        How::Auto => b.hows.remove(&n),
        _ => b.hows.insert(n, how),
    };
    if was.unwrap_or_default() != how {
        b.turned.push(n);
        b.wanted.push(n);
    }
}
fn dom_of(vm: &mut Vm) -> &Dom {
    &page(vm).dom
}
fn is_within_picker(vm: &mut Vm, which: u16) -> bool {
    let name = cascade::pseudo_name(vm, which);
    name.is_some_and(|p| p.in_picker().is_some())
}
/// What `appearance` comes to for a control and for its picker.
fn decide(vm: &mut Vm, n: NodeId, all: &[(u16, Hit)], is_list: bool, which: u16) -> How {
    let id = props::id("appearance");
    let says = |k: u16| {
        let mut own = all.iter().filter(|h| h.0 == k && h.1.author);
        own.any(|(_, h)| {
            h.source
                .with(|b| b.list().iter().any(|d| d.name == Name::Long(id)))
        })
    };
    let (own, inner) = (says(0), says(which));
    if !own {
        return How::Auto;
    }
    matching::ask_early(vm, n, all);
    let mut is_based = |k: u16| {
        let v = cascade::value(vm, (n, k), id);
        matches!(&*v, "base-select" | "base")
    };
    if !is_based(0) {
        return How::Auto;
    }
    match is_list {
        true => How::List,
        false => How::Menu {
            picker: inner && is_based(which),
        },
    }
}

/// The controls that are drawn otherwise than when this was asked last, with
/// what in them has other rules by that.
pub(super) fn take_turned(vm: &mut Vm) -> Vec<NodeId> {
    let turned = std::mem::take(&mut styles(vm).based.turned);
    let dom = &page(vm).dom;
    let mut out = Vec::new();
    for s in turned {
        if dom.is_free(s.raw()) {
            continue;
        }
        let inner = dom.descendants(s);
        out.extend(inner.filter(|&n| select_around(dom, n) == Some(s)));
    }
    out
}

/// The controls that a page draws itself since this was asked last. They may
/// need a tree to be drawn by.
pub fn take_wanted(vm: &mut Vm) -> Vec<NodeId> {
    if !is_any() {
        return Vec::new();
    }
    std::mem::take(&mut styles(vm).based.wanted)
}

// ---- What opens ----

/// Whose picker an element is. It is made by [`crate::picker`] and stands in a
/// tree that no page sees.
pub fn host_of_picker(dom: &Dom, n: NodeId) -> Option<NodeId> {
    if !dom.shadows {
        return None;
    }
    let root = dom.parent(n)?;
    let s = dom.shadow(root)?;
    let is_last = || dom.next(n).is_none() && dom.is_element(n);
    (s.slots == kobo_dom::SlotAssignment::Picker && is_last()).then_some(s.host)
}
/// The picker of a control, if it has one.
pub fn picker_of(dom: &Dom, select: NodeId) -> Option<NodeId> {
    let root = dom.element(select)?.shadow?;
    let s = dom.shadow(root)?;
    if s.slots != kobo_dom::SlotAssignment::Picker {
        return None;
    }
    dom.children(root).last()
}
/// All rules for a picker: what is said of `::picker(select)` for the control,
/// and what of `::picker(select)::before` for what is made in it.
pub(super) fn rules_of_picker(vm: &mut Vm, host: NodeId) -> Vec<(u16, Hit)> {
    let all: Groups = matching::groups(vm, host);
    let own = picker(vm);
    let mut out = Vec::new();
    for (which, g) in all.iter() {
        let to = if *which == own {
            0
        } else {
            let name = cascade::pseudo_name(vm, *which);
            match name.and_then(|p| p.in_picker()) {
                Some(p) => cascade::pseudo(vm, &Rc::new(p)),
                None => continue,
            }
        };
        let hits = g.hits.iter().filter(|h| !h.moved);
        out.extend(hits.map(|h| (to, h.clone())));
    }
    out
}
