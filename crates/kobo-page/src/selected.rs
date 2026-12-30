//! `selectedcontent`, which shows a copy of what is in the chosen option of
//! the `select` around it.
//!
//! The copy is made anew when another option is chosen, and not when something
//! changes in the option. A script that chooses finds the new copy at once. When
//! options go away it is made in a microtask, so that a script that takes out a
//! hundred of them has one copy made. The parser makes its own while it reads;
//! see `Dom::show_option`.

use crate::choice;
use crate::page::{page, Page, Part};
use kobo_dom::{local_name, Dom, NodeId};
use kobo_js::{Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

/// The `select` elements whose copies have to be made anew.
#[derive(Default)]
struct Stale {
    all: Vec<NodeId>,
    /// A microtask is on its way that sees to them.
    asked: bool,
}
impl Part for Stale {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.all.clone()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.all.retain(|&n| !gone(n));
    }
}

fn is_place(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("selectedcontent"))
}
fn is_multiple(dom: &Dom, select: NodeId) -> bool {
    dom.has_attr(select, &local_name!("multiple"))
}
/// Whether another option is chosen than the one that is shown.
fn turned(p: &mut Page, select: NodeId) -> bool {
    let chosen = choice::chosen(p, select).first().copied();
    chosen != p.dom.shown_option(select)
}
fn is_stale(p: &Page, select: NodeId) -> bool {
    p.part_ref::<Stale>()
        .is_some_and(|s| s.all.contains(&select))
}
fn later(vm: &mut Vm, select: NodeId) {
    let s = page(vm).part::<Stale>();
    if !s.all.contains(&select) {
        s.all.push(select);
    }
    if !std::mem::replace(&mut s.asked, true) {
        crate::task::microtask(vm, make_up, Value::UNDEFINED);
    }
}
fn make_up(vm: &mut Vm, _: Value) -> Res<()> {
    let s = page(vm).part::<Stale>();
    s.asked = false;
    let all = std::mem::take(&mut s.all);
    let mut done = Ok(());
    for n in all {
        // One that is still being read is seen to when it has been.
        if !page(vm).dom.is_select_open(n) {
            done = done.and(update(vm, n));
        }
    }
    done
}
/// Makes the copies of a `select` anew.
fn update(vm: &mut Vm, select: NodeId) -> Res<()> {
    let p = page(vm);
    if let Some(at) = p.part::<Stale>().all.iter().position(|&n| n == select) {
        p.part::<Stale>().all.remove(at);
    }
    let first = choice::chosen(p, select).first().copied();
    p.dom.set_shown_option(select, first);
    let places = p.dom.shown_places(select);
    for place in places {
        fill(p, select, place, first);
    }
    crate::changes::settle(vm)
}
fn fill(p: &mut Page, select: NodeId, place: NodeId, chosen: Option<NodeId>) {
    let copies = if is_multiple(&p.dom, select) {
        // All of them, of which the built-in styles show those that are chosen:
        // a page may want to show them all the same.
        let doc = p.dom.node(place).doc;
        let all = p.dom.make_fragment(doc);
        for n in choice::options_of(&p.dom, select) {
            if p.dom.is_full() {
                p.dom.cut_short();
                break;
            }
            let one = p.dom.copy_seen(n, place, true);
            if let Some(copy) = p.dom.first(one) {
                choice::cloned(p, n, copy);
                p.dom.append(copy, all);
            }
            p.dom.free(one);
        }
        Some(all)
    } else {
        chosen.map(|n| p.dom.copy_seen(n, place, false))
    };
    // What goes away does so after the new copies are there, which is the order
    // in which custom elements in them hear of it.
    p.dom.replace_all(place, copies);
    if let Some(n) = copies {
        p.dom.free(n);
    }
}

/// A script or the reader has chosen in a `select`.
pub fn chosen(vm: &mut Vm, select: NodeId) -> Res<()> {
    let dom = &page(vm).dom;
    if !dom.shows_options() || (is_multiple(dom, select) && dom.is_select_open(select)) {
        return Ok(());
    }
    update(vm, select)
}
/// The same where the option says so itself.
pub fn option_chosen(vm: &mut Vm, option: NodeId) -> Res<()> {
    let dom = &page(vm).dom;
    if !dom.shows_options() {
        return Ok(());
    }
    match choice::select_of(dom, option) {
        Some(s) => chosen(vm, s),
        None => Ok(()),
    }
}
/// An option was enabled, alone or with its group, which may have made another
/// one the first that can be chosen.
pub fn enabled(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    if !p.dom.shows_options() {
        return Ok(());
    }
    let around = p.dom.parent(n).and_then(|n| holder(&p.dom, n));
    let Some(s) = around.filter(|&s| !is_multiple(&p.dom, s)) else {
        return Ok(());
    };
    if turned(p, s) {
        return update(vm, s);
    }
    Ok(())
}
/// `multiple` or `size` changed; `one_now` when it was the former and is gone.
pub fn kind_changed(vm: &mut Vm, select: NodeId, one_now: bool) -> Res<()> {
    let p = page(vm);
    if !p.dom.shows_options() {
        return Ok(());
    }
    if is_multiple(&p.dom, select) {
        later(vm, select);
        return Ok(());
    }
    if one_now || turned(p, select) {
        return update(vm, select);
    }
    Ok(())
}

/// The `select` that a child of this node is an option of, if it is one.
fn holder(dom: &Dom, parent: NodeId) -> Option<NodeId> {
    let mut all = std::iter::once(parent).chain(dom.ancestors(parent));
    all.find(|&n| choice::closes(dom, n))
        .filter(|&n| choice::is_select(dom, n))
}
fn is_option(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("option"))
}
fn has(dom: &Dom, top: NodeId, what: fn(&Dom, NodeId) -> bool) -> bool {
    what(dom, top) || dom.descendants(top).any(|n| what(dom, n))
}
/// A subtree has gone from `old`.
pub fn left(vm: &mut Vm, top: NodeId, old: NodeId) {
    let p = page(vm);
    if !p.dom.shows_options() {
        return;
    }
    let Some(s) = holder(&p.dom, old).filter(|&s| !p.dom.is_select_open(s)) else {
        return;
    };
    let stale = if is_multiple(&p.dom, s) {
        has(&p.dom, top, is_option)
    } else {
        turned(p, s)
    };
    if stale {
        later(vm, s);
    }
}
/// A subtree has gone elsewhere without leaving the page.
pub fn moved(vm: &mut Vm, top: NodeId, old: NodeId) {
    let p = page(vm);
    if !p.dom.shows_options() {
        return;
    }
    left(vm, top, old);
    let p = page(vm);
    let new = p.dom.parent(top).and_then(|n| holder(&p.dom, n));
    let Some(s) = new else { return };
    let stale = has(&p.dom, top, is_place)
        || match is_multiple(&p.dom, s) {
            true => has(&p.dom, top, is_option),
            false => turned(p, s),
        };
    if stale {
        later(vm, s);
    }
}

// ---- What came into a page ----

/// Whether something that came into a page has to wait for its turn among the
/// scripts that came with it, which can tell what is shown before from what is
/// shown after.
pub fn waits(dom: &Dom, n: NodeId) -> bool {
    dom.shows_options()
        && (is_place(dom, n) || (is_option(dom, n) && choice::select_of(dom, n).is_some()))
}
/// Options and `selectedcontent` elements that came into a page together, of
/// which each `select` makes its copies once.
#[derive(Default)]
pub struct Newcomers {
    /// Where the last option of each `select` stands among all that waits.
    last: HashMap<NodeId, usize>,
    /// Those the parser has just read to the end, and made copies for.
    read: Vec<NodeId>,
    done: Vec<NodeId>,
}
impl Newcomers {
    pub fn new(p: &mut Page, late: &[NodeId]) -> Newcomers {
        let mut all = Newcomers::default();
        if !p.dom.shows_options() {
            return all;
        }
        all.read = p.dom.take_read_selects();
        for (i, &n) in late.iter().enumerate().filter(|x| is_option(&p.dom, *x.1)) {
            if let Some(s) = choice::select_of(&p.dom, n) {
                all.last.insert(s, i);
            }
        }
        all
    }
    /// The one at place `i` of all that waits has its turn.
    pub fn turn(&mut self, vm: &mut Vm, i: usize, n: NodeId) -> Res<()> {
        let p = page(vm);
        let option = is_option(&p.dom, n);
        let select = if option {
            choice::select_of(&p.dom, n)
        } else {
            let mut all = p.dom.ancestors(n);
            let s = all.find(|&a| choice::is_select(&p.dom, a));
            s.filter(|&s| p.dom.shown_places(s).contains(&n))
        };
        let Some(s) = select else { return Ok(()) };
        if p.dom.is_select_open(s) || self.read.contains(&s) || self.done.contains(&s) {
            return Ok(());
        }
        let many = is_multiple(&p.dom, s);
        if option {
            if many {
                later(vm, s);
            } else if is_stale(p, s) || turned(p, s) {
                self.done.push(s);
                return update(vm, s);
            }
            return Ok(());
        }
        let stale = many || is_stale(p, s) || turned(p, s);
        if stale && !many && self.last.get(&s).is_some_and(|&last| last > i) {
            // An option behind it does it for both.
            later(vm, s);
            return Ok(());
        }
        if stale {
            self.done.push(s);
            return update(vm, s);
        }
        let first = p.dom.shown_option(s);
        fill(p, s, n, first);
        crate::changes::settle(vm)
    }
    /// Sees to what the parser left: it knows neither what scripts have chosen
    /// in the meantime nor how to show several.
    pub fn end(self, vm: &mut Vm) -> Res<()> {
        let mut done = Ok(());
        for s in self.read {
            let p = page(vm);
            if is_multiple(&p.dom, s) || (p.dom.node(s).connected && turned(p, s)) {
                done = done.and(update(vm, s));
            }
        }
        done
    }
}
