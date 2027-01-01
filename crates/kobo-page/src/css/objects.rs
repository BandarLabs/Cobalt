//! The objects scripts hold of this module, and what is behind each.

use super::media::Query;
use super::rules::{Media, Rule, Rules, Sheet};
use crate::idl::{illegal_this, Interface};
use crate::page::{page, Part};
use kobo_dom::{NodeId, Text};
use kobo_js::atom::Atom;
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::vm::{HostClass, Prop};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

/// What an object stands for.
#[derive(Clone)]
pub enum Thing {
    /// `element.style`
    Inline(NodeId),
    /// What `matchMedia` gives.
    Watch(Rc<Watch>),
    /// `document.styleSheets`, or that of a shadow root.
    SheetList(NodeId),
    Sheet(Rc<Sheet>),
    /// `sheet.cssRules`
    SheetRules(Rc<Sheet>),
    Rule(Rc<Rule>),
    /// `rule.cssRules`
    RuleRules(Rc<Rule>),
    /// `rule.style`
    Style(Rc<Rule>),
    /// What `getComputedStyle` gives for an element or a pseudo-element of
    /// it; `None` for one that does not exist.
    Computed(NodeId, Option<u16>),
    /// The media of a sheet or a rule, and the sheet that changes with it.
    Media(Media, Weak<Sheet>),
    /// A block in `@font-feature-values`.
    Features(Rc<Rule>, &'static str),
}
impl Thing {
    /// What tells one thing from another. Each has one object at most.
    fn key(&self) -> Option<(u8, usize)> {
        fn at<T>(r: &Rc<T>) -> usize {
            Rc::as_ptr(r).cast::<u8>() as usize
        }
        Some(match self {
            Thing::Inline(_) | Thing::Watch(_) | Thing::SheetList(_) | Thing::Computed(..) => {
                return None
            }
            Thing::Sheet(s) => (0, at(s)),
            Thing::SheetRules(s) => (1, at(s)),
            Thing::Rule(r) => (2, at(r)),
            Thing::RuleRules(r) => (3, at(r)),
            Thing::Style(r) => (4, at(r)),
            Thing::Media(m, _) => (5, at(m)),
            Thing::Features(r, name) => (6 + name.len() as u8, at(r)),
        })
    }
    fn sheet(&self) -> Option<Rc<Sheet>> {
        match self {
            Thing::Sheet(s) | Thing::SheetRules(s) => Some(s.clone()),
            Thing::Rule(r) | Thing::RuleRules(r) | Thing::Style(r) | Thing::Features(r, _) => {
                r.home()
            }
            Thing::Media(_, s) => s.upgrade(),
            _ => None,
        }
    }
}
/// The sheet a page's element names, going out from one it imports.
pub fn outermost(sheet: Rc<Sheet>) -> Rc<Sheet> {
    let mut top = sheet;
    loop {
        let above = top.owner_rule.borrow().upgrade();
        match above.and_then(|r| r.home()) {
            Some(s) => top = s,
            None => return top,
        }
    }
}
pub struct Watch {
    /// The document it is about.
    pub doc: NodeId,
    /// The window that asked.
    pub realm: RealmId,
    pub list: Vec<Query>,
    /// What listeners were last told.
    pub told: std::cell::Cell<bool>,
}

struct Entry {
    thing: Thing,
    object: Obj,
}
pub type SharedBlock = Rc<RefCell<super::decl::Block>>;
#[derive(Default)]
pub struct Css {
    class: Option<u16>,
    all: Vec<Option<Entry>>,
    free: Vec<u32>,
    // Slot numbers can be reused in any order. Media queries must be
    // notified in creation order, even after a collection.
    watches: Vec<u32>,
    known: HashMap<(u8, usize), u32>,
    /// `style` attributes as they were read, with the text they are from.
    pub inline: HashMap<NodeId, (Text, SharedBlock)>,
    /// The same by their text: a list or a table says the same on each of its
    /// elements.
    pub alike: Alike,
}
/// Properties of the window's `CSSStyleProperties.prototype` that have been
/// made.
#[derive(Default)]
pub struct Made(pub HashSet<Atom>);
impl Part for Made {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
impl Css {
    /// Whether a script has seen this sheet.
    pub fn knows(&self, s: &Rc<Sheet>) -> bool {
        let key = Thing::Sheet(s.clone()).key();
        key.is_some_and(|k| self.known.contains_key(&k))
    }
}
/// Declarations that elements share as long as one of them has them.
#[derive(Default)]
pub struct Alike {
    all: HashMap<Text, Weak<RefCell<super::decl::Block>>>,
    /// When so many are there, those that nobody has any more are let go.
    most: usize,
}
impl Alike {
    pub fn get(&self, text: &Text) -> Option<SharedBlock> {
        self.all.get(text)?.upgrade()
    }
    pub fn keep(&mut self, text: &Text, block: &SharedBlock) {
        if self.all.len() >= self.most {
            self.all.retain(|_, b| b.strong_count() > 0);
            self.most = 2 * self.all.len() + 64;
        }
        self.all.insert(text.clone(), Rc::downgrade(block));
    }
}
impl Part for Css {
    fn weigh(&self) -> usize {
        let entry = |e: &Entry| match &e.thing {
            // A sheet no document uses has nobody else to count it.
            Thing::Sheet(s) if s.owner.get().is_none() => 200 + s.weigh(),
            _ => 200,
        };
        let blocks = self
            .inline
            .values()
            .map(|(t, b)| 80 + t.bytes() + (120 + t.bytes() * 7) / Rc::strong_count(b));
        self.all
            .iter()
            .flatten()
            .map(entry)
            .chain(blocks)
            .sum::<usize>()
            + self.watches.capacity() * std::mem::size_of::<u32>()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for e in self.all.iter().flatten() {
            let keep = match &e.thing {
                // That hangs on its window, see below.
                Thing::Watch(_) => false,
                // What a script wrote on a rule is still there when it asks
                // for the rule again.
                t => t
                    .sheet()
                    .is_some_and(|s| outermost(s).owner.get().is_some()),
            };
            if keep {
                m.object(e.object);
            }
        }
    }
    fn trace_more(&self, m: &mut Marker) -> bool {
        let mut more = false;
        // A sheet nobody but a script has keeps the objects of its rules.
        for e in self.all.iter().flatten() {
            if m.has_object(e.object) {
                continue;
            }
            if let Thing::Watch(w) = &e.thing {
                // Whoever listens for a change hears of it even when the script
                // has let go of the object, as long as there is a window.
                if m.has_realm(w.realm) {
                    m.object(e.object);
                    more = true;
                }
                continue;
            }
            let Some(s) = e.thing.sheet().map(outermost) else {
                continue;
            };
            let key = Thing::Sheet(s).key();
            let at = key.and_then(|k| self.known.get(&k));
            let home = at.and_then(|i| self.all[*i as usize].as_ref());
            if home.is_some_and(|h| m.has_object(h.object)) {
                m.object(e.object);
                more = true;
            }
        }
        more
    }
    fn swept(&mut self, m: &Marker) {
        for (i, e) in self.all.iter_mut().enumerate() {
            let gone = e.as_ref().filter(|e| !m.has_object(e.object));
            if let Some(g) = gone {
                if let Some(k) = g.thing.key() {
                    self.known.remove(&k);
                }
                *e = None;
                self.free.push(i as u32);
            }
        }
        self.watches.retain(|&id| self.all[id as usize].is_some());
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.inline.retain(|n, _| !gone(*n));
    }
}

pub fn css(vm: &mut Vm) -> &mut Css {
    page(vm).part::<Css>()
}

fn class(vm: &mut Vm) -> u16 {
    if let Some(c) = css(vm).class {
        return c;
    }
    let c = page(vm).claim_class("css");
    css(vm).class = Some(c);
    crate::lists::set_class(
        vm,
        c,
        HostClass {
            behind: true,
            item: None,
            get,
            set: Some(|vm, o, id, key, _| {
                if vm.array_index(key).is_some() && is_list(vm, id) {
                    return Ok(Some(false));
                }
                Ok(get(vm, o, id, key)?.map(|_| false))
            }),
            delete: Some(|vm, o, id, key| Ok(get(vm, o, id, key)?.map(|_| false))),
            keys: Some(|vm, _, id| {
                let n = length(vm, id);
                (0..n as u32).map(Atom::from_index).collect()
            }),
        },
    );
    c
}
fn at(vm: &mut Vm, id: u32) -> Option<Thing> {
    let e = css(vm).all.get(id as usize)?.as_ref()?;
    Some(e.thing.clone())
}
fn is_list(vm: &mut Vm, id: u32) -> bool {
    match at(vm, id) {
        Some(Thing::Rule(r)) => matches!(r.what, super::rules::What::Keyframes { .. }),
        None | Some(Thing::Watch(_) | Thing::Sheet(_) | Thing::Features(..)) => false,
        _ => true,
    }
}
/// Looks into the rules in a list, or in `@keyframes`, which is a list itself.
/// A script asks for one after the other of thousands, so they are not copied.
pub fn in_rules<R>(t: &Thing, f: impl FnOnce(&Rules) -> R) -> Option<R> {
    Some(match t {
        Thing::SheetRules(s) => f(&s.rules()),
        Thing::RuleRules(r) | Thing::Rule(r) => f(&r.what.rules()?.borrow()),
        _ => return None,
    })
}
fn length(vm: &mut Vm, id: u32) -> usize {
    if !is_list(vm, id) {
        return 0;
    }
    match at(vm, id) {
        Some(t @ (Thing::Inline(_) | Thing::Style(_) | Thing::Computed(..))) => {
            super::style::count_names(vm, &t)
        }
        Some(Thing::Media(m, _)) => m.borrow().len(),
        Some(Thing::SheetList(n)) => super::sheets::listed(vm, n).len(),
        Some(t) => in_rules(&t, Vec::len).unwrap_or(0),
        None => 0,
    }
}
fn get(vm: &mut Vm, _: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    let Some(i) = vm.array_index(key) else {
        return Ok(None);
    };
    if !is_list(vm, id) {
        return Ok(None);
    }
    let Some(t) = at(vm, id) else {
        return Ok(None);
    };
    let v = item(vm, &t, i as usize);
    Ok(v.map(|v| Prop::data(v, attr::E | attr::C)))
}
/// What a list has in a place.
pub fn item(vm: &mut Vm, t: &Thing, i: usize) -> Option<Value> {
    match t {
        Thing::Inline(_) | Thing::Style(_) | Thing::Computed(..) => {
            let name = super::style::nth_name(vm, t, i)?;
            Some(vm.new_str(&name))
        }
        Thing::Media(m, _) => {
            let text = m.borrow().get(i).map(Query::text)?;
            Some(vm.new_str(&text))
        }
        Thing::SheetList(n) => {
            let s = super::sheets::listed(vm, *n).get(i).cloned()?;
            Some(super::cssom::sheet_object(vm, &s))
        }
        t => {
            let r = in_rules(t, |all| all.get(i).cloned())??;
            Some(super::cssom::rule_object(vm, &r))
        }
    }
}

/// The object for something, made if there is none yet. It lives while a
/// script can reach it, and keeps `owner` alive.
pub fn make(vm: &mut Vm, i: &'static Interface, thing: Thing, owner: Value) -> Obj {
    let key = thing.key();
    if let Some(&id) = key.and_then(|k| css(vm).known.get(&k)) {
        if let Some(e) = &css(vm).all[id as usize] {
            return e.object;
        }
    }
    // What is in a sheet is of the window that the sheet is of.
    let home = owner.as_object().map_or(vm.realm(), |o| vm.realm_of(o));
    vm.in_realm(home, |vm| make_here(vm, i, thing, owner))
}
fn make_here(vm: &mut Vm, i: &'static Interface, thing: Thing, owner: Value) -> Obj {
    let key = thing.key();
    let proto = crate::idl::install(vm, i);
    let class = class(vm);
    let c = css(vm);
    let id = c.free.pop().unwrap_or_else(|| {
        c.all.push(None);
        c.all.len() as u32 - 1
    });
    let o = vm.new_with(proto, Kind::Page { class, id });
    vm.root(o.into());
    let c = css(vm);
    if matches!(thing, Thing::Watch(_)) {
        c.watches.push(id);
    }
    c.all[id as usize] = Some(Entry { thing, object: o });
    if let Some(k) = key {
        c.known.insert(k, id);
    }
    if owner.is_heap() {
        let slot = page(vm).slots.slot_a;
        vm.put_new(o, slot, owner, attr::HIDDEN);
    }
    o
}
/// What is behind an object, if it is one of these.
pub fn thing(vm: &mut Vm, v: Value) -> Option<Thing> {
    let (class, id) = vm.page_thing(v)?;
    if css(vm).class != Some(class) {
        return None;
    }
    at(vm, id)
}
pub fn this(vm: &mut Vm, c: &Call) -> Res<Thing> {
    match thing(vm, c.this) {
        Some(t) => Ok(t),
        None => illegal_this(vm),
    }
}
/// Snapshot the lists before callbacks can create more of them.
pub fn watches(vm: &mut Vm) -> Vec<(Rc<Watch>, Obj)> {
    let c = css(vm);
    c.watches
        .iter()
        .filter_map(|&id| {
            let e = c.all[id as usize].as_ref()?;
            let Thing::Watch(w) = &e.thing else {
                return None;
            };
            Some((Rc::clone(w), e.object))
        })
        .collect()
}
