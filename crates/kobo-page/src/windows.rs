//! The windows of a page: its own, and one for each frame that has scripts or
//! that a script has looked into.
//!
//! Each window has a realm of the engine, and its share of the page's state.
//! The share of the running realm lies in the fields of [`Page`] itself, so
//! that a module reads and writes "the document" or "the scripts" as if there
//! were one window. When the engine enters another realm the shares trade
//! places. What is kept by node, and what windows have in common, stays where
//! it is.

use crate::frame::{frame_of, NO_WINDOW};
use crate::idl::Interface;
use crate::page::{page, Page};
use kobo_dom::tree::OF_DOCUMENT;
use kobo_dom::{Data, NodeId};
use kobo_js::atom::Atom;
use kobo_js::shape::QuickMap;
use kobo_js::vm::NativeFn;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The realm of the page's own window.
pub const MAIN: RealmId = 0;

/// Who a document's scripts act for. Two windows may look into each other when
/// theirs are the same.
#[derive(Clone, Debug)]
pub enum Origin {
    /// Shared by a page and the empty ones it makes, which have the same
    /// `document.domain` therefore.
    Known(Rc<Site>),
    /// Like no other: a page in a sandbox, or a `data:` address.
    Opaque(u32),
}
#[derive(Debug)]
pub struct Site {
    /// As it is written, such as `https://example.com`.
    text: String,
    /// What a script has set `document.domain` to.
    domain: RefCell<Option<String>>,
    /// Its pages are kept from those of its neighbours, so `document.domain`
    /// changes nothing.
    apart: Cell<bool>,
}
impl Site {
    pub fn is_secure(&self) -> bool {
        self.text.starts_with("https:")
    }
    pub fn set_apart(&self, on: bool) {
        self.apart.set(on);
    }
}
impl PartialEq for Origin {
    fn eq(&self, other: &Origin) -> bool {
        match (self, other) {
            (Origin::Known(a), Origin::Known(b)) => a.text == b.text,
            (Origin::Opaque(a), Origin::Opaque(b)) => a == b,
            _ => false,
        }
    }
}
impl Origin {
    pub fn known(text: String) -> Origin {
        Origin::Known(Rc::new(Site {
            text,
            domain: RefCell::default(),
            apart: Cell::default(),
        }))
    }
    pub fn domain(&self) -> Option<String> {
        match self {
            Origin::Known(s) => s.domain.borrow().clone(),
            Origin::Opaque(_) => None,
        }
    }
    pub fn set_domain(&self, to: String) {
        match self {
            Origin::Known(s) if !s.apart.get() => *s.domain.borrow_mut() = Some(to),
            _ => {}
        }
    }
    /// `originAgentCluster`: whether only pages of this very origin may ever
    /// look into those that have it.
    pub fn is_apart(&self) -> bool {
        match self {
            Origin::Known(s) => s.apart.get(),
            Origin::Opaque(_) => true,
        }
    }
    /// Whether scripts of one may look into pages of the other. Two that have
    /// set `document.domain` must still use the same scheme.
    pub fn may_look(&self, other: &Origin) -> bool {
        match (self.domain(), other.domain()) {
            (None, None) => self == other,
            (Some(a), Some(b)) => {
                a == b
                    && self
                        .text()
                        .split_once(':')
                        .zip(other.text().split_once(':'))
                        .is_some_and(|((a, _), (b, _))| a == b)
            }
            _ => false,
        }
    }
    /// The host that `document.domain` gives: the one a script has set, or
    /// the page's own.
    pub fn host(&self) -> String {
        let own = || crate::url::Url::parse(self.text(), None).map(|u| u.hostname());
        self.domain().or_else(own).unwrap_or_default()
    }
    /// `null` for one that is not written as an address.
    pub fn text(&self) -> &str {
        match self {
            Origin::Known(s) => &s.text,
            Origin::Opaque(_) => "null",
        }
    }
}

/// What belongs to one window.
pub struct Share {
    pub document: Option<NodeId>,
    pub global: Obj,
    pub origin: Origin,
    /// The page's scripts may run. A sandbox can forbid it.
    pub scripting: bool,
    pub interfaces: QuickMap<*const Interface, (Obj, Obj)>,
    pub by_ctor: QuickMap<Obj, &'static Interface>,
    pub events: crate::event::Events,
    pub scripts: crate::script::Scripts,
    /// The element whose attribute a window handler was written in.
    pub body_handlers: HashMap<Atom, NodeId>,
    /// `document.readyState`
    pub ready_state: &'static str,
    pub settled: bool,
    /// `DOMContentLoaded` has been sent.
    pub content_told: bool,
    /// Modules' own state for this window, by its type.
    pub parts: crate::page::Parts,
    /// The functions on the window itself, with what they find as data and
    /// whether other sites may use them.
    pub of_window: Vec<(NativeFn, u32, crate::across::Open)>,
}
impl Share {
    pub fn new(vm: &mut Vm) -> Share {
        Share {
            document: None,
            global: Obj::NONE,
            origin: Origin::Opaque(0),
            scripting: true,
            interfaces: QuickMap::default(),
            by_ctor: QuickMap::default(),
            events: crate::event::Events::new(vm),
            scripts: crate::script::Scripts::default(),
            body_handlers: HashMap::new(),
            ready_state: "loading",
            settled: false,
            content_told: false,
            parts: Vec::new(),
            of_window: Vec::new(),
        }
    }
    /// Marks what the window keeps, and names its nodes.
    pub fn trace(&self, m: &mut Marker) -> Vec<NodeId> {
        let of = (&self.interfaces, &self.events, &self.scripts, &self.parts);
        trace(m, self.document, of)
    }
}
type Kept<'a> = (
    &'a QuickMap<*const Interface, (Obj, Obj)>,
    &'a crate::event::Events,
    &'a crate::script::Scripts,
    &'a crate::page::Parts,
);
fn trace(m: &mut Marker, document: Option<NodeId>, of: Kept) -> Vec<NodeId> {
    let (interfaces, events, scripts, parts) = of;
    for &(proto, ctor) in interfaces.values() {
        m.object(proto);
        m.object(ctor);
    }
    events.trace(m);
    scripts.trace(m);
    let mut nodes: Vec<NodeId> = document.into_iter().collect();
    nodes.extend(scripts.nodes());
    for p in parts.iter().flatten() {
        p.trace(m);
        nodes.extend(p.nodes());
    }
    nodes
}

/// Trades the running window's share, in the fields of the page, for another.
fn trade(p: &mut Page, w: &mut Share) {
    use std::mem::swap;
    swap(&mut p.document, &mut w.document);
    swap(&mut p.global, &mut w.global);
    swap(&mut p.origin, &mut w.origin);
    swap(&mut p.scripting, &mut w.scripting);
    swap(&mut p.interfaces, &mut w.interfaces);
    swap(&mut p.by_ctor, &mut w.by_ctor);
    swap(&mut p.events, &mut w.events);
    swap(&mut p.scripts, &mut w.scripts);
    swap(&mut p.body_handlers, &mut w.body_handlers);
    swap(&mut p.ready_state, &mut w.ready_state);
    swap(&mut p.settled, &mut w.settled);
    swap(&mut p.content_told, &mut w.content_told);
    swap(&mut p.parts, &mut w.parts);
    swap(&mut p.of_window, &mut w.of_window);
}
/// The engine has entered another realm; see [`Vm::on_realm`].
pub fn entered(vm: &mut Vm, from: RealmId, to: RealmId) {
    let (old, new) = (usize::from(from), usize::from(to));
    let known = page(vm).windows.get_mut(new).and_then(Option::take);
    let mut share = match known {
        Some(w) => w,
        None => Box::new(Share::new(vm)),
    };
    let p = page(vm);
    trade(p, &mut share);
    if p.windows.len() <= old.max(new) {
        p.windows.resize_with(old.max(new) + 1, || None);
    }
    p.windows[old] = Some(share);
    p.realm = to;
    p.dom.realm = to;
    p.wire.borrow_mut().realm = to;
}

impl Page {
    /// Marks what a window keeps, and names its nodes.
    pub fn trace_window(&self, r: RealmId, m: &mut Marker) -> Vec<NodeId> {
        if r == self.realm {
            let of = (&self.interfaces, &self.events, &self.scripts, &self.parts);
            return trace(m, self.document, of);
        }
        self.aside(r).map_or_else(Vec::new, |w| w.trace(m))
    }
    /// The share of a window that is not the running one.
    fn aside(&self, r: RealmId) -> Option<&Share> {
        self.windows.get(usize::from(r))?.as_deref()
    }
    /// What a module keeps for a window that may not be the running one.
    pub fn part_of<T: crate::page::Part>(&self, r: RealmId) -> Option<&T> {
        if r == self.realm {
            return self.part_ref();
        }
        self.part_in(&self.aside(r)?.parts)
    }
    /// The document a window shows.
    pub fn doc_of(&self, r: RealmId) -> Option<NodeId> {
        if r == self.realm {
            return self.document;
        }
        self.aside(r)?.document
    }
    /// The object that listens for what a window is told.
    pub fn global_of(&self, r: RealmId) -> Option<Obj> {
        if r == self.realm {
            return Some(self.global);
        }
        self.aside(r).map(|w| w.global)
    }
    pub fn window_state(&self, r: Option<RealmId>) -> &'static str {
        match r {
            Some(r) if r != self.realm => self.aside(r).map_or("complete", |w| w.ready_state),
            Some(_) => self.ready_state,
            None => "complete",
        }
    }
    pub fn origin_of(&self, r: RealmId) -> Option<&Origin> {
        if r == self.realm {
            return Some(&self.origin);
        }
        self.aside(r).map(|w| &w.origin)
    }
    /// The document of the page itself, whichever window is running.
    pub fn main_doc(&self) -> NodeId {
        self.doc_of(MAIN).expect("set before any script runs")
    }
    /// The realm a document's objects belong to.
    pub fn realm_of_doc(&self, doc: NodeId) -> RealmId {
        self.dom.document(doc).map_or(MAIN, |d| d.realm)
    }
    pub fn realm_of_node(&self, n: NodeId) -> RealmId {
        self.realm_of_doc(self.dom.node(n).doc)
    }
    /// The window that shows a document, as the object that is listened to.
    pub fn window_showing(&self, doc: NodeId) -> Option<Obj> {
        let r = self.realm_of_doc(doc);
        (self.doc_of(r) == Some(doc)).then(|| self.global_of(r))?
    }
    /// Whether a document is in a window that can still be seen.
    pub fn is_shown(&self, doc: NodeId) -> bool {
        let live = crate::frame::is_live(self, self.realm_of_doc(doc));
        live && self.window_showing(doc).is_some()
    }
    /// Lets go of the windows whose realm is about to go.
    pub fn sweep_windows(&mut self, m: &Marker) {
        for r in 0..self.windows.len() {
            if self.windows[r].is_none() || m.has_realm(r as RealmId) {
                continue;
            }
            self.windows[r] = None;
            // A document may stay for a range that is in it. Its number must
            // not lead to the window that gets the realm's next.
            for i in 1..self.dom.table_len() as u32 {
                if self.dom.is_free(i) {
                    continue;
                }
                let n = NodeId::from_raw(i).expect("counted from one");
                if usize::from(self.dom.node(n).made_in) == r {
                    self.dom.node_mut(n).made_in = OF_DOCUMENT;
                }
                if let Data::Document(d) = &self.dom.node(n).data {
                    if usize::from(d.realm) == r {
                        if let Some(d) = self.dom.document_mut(n) {
                            d.realm = NO_WINDOW;
                        }
                    }
                }
            }
        }
    }
}

/// The realm whose window looks after a node: that of its document, or of the
/// nearest one around it that has a window.
pub fn realm_around(p: &Page, n: NodeId) -> RealmId {
    let mut n = n;
    loop {
        match p.realm_of_node(n) {
            NO_WINDOW => match frame_of(p, p.dom.node(n).doc) {
                Some(f) => n = f,
                None => return p.realm,
            },
            r => return r,
        }
    }
}
/// Calls a method as the window its object is of. A function that was borrowed
/// from another window makes new objects there, not where it comes from.
pub fn for_owner(vm: &mut Vm, c: &Call, run: fn(&mut Vm, &Call) -> Res<Value>) -> Res<Value> {
    let r = c.this.as_object().map_or(vm.realm(), |o| vm.realm_of(o));
    vm.in_realm(r, |vm| run(vm, c))
}
/// The same as a function that can stand in a table of members. What there is
/// one of in each window has all its members written so: a page may keep a
/// function of another window, such as one that nobody has put a different one
/// in the place of, and use it on what is its own.
#[macro_export]
macro_rules! as_owner {
    ($run:expr) => {
        |vm, c| $crate::windows::for_owner(vm, c, $run)
    };
}
/// The realm of a node's object, which stays the one it was made in when the
/// node moves to the document of another window.
pub fn realm_made_in(vm: &mut Vm, n: NodeId) -> RealmId {
    let made_in = page(vm).dom.node(n).made_in;
    if vm.has_realm(made_in) {
        made_in
    } else {
        realm_around(page(vm), n)
    }
}
/// Does something as the window that a node's document belongs to.
pub fn in_realm_of<T>(vm: &mut Vm, n: NodeId, run: impl FnOnce(&mut Vm) -> T) -> T {
    let r = realm_around(page(vm), n);
    vm.in_realm(r, run)
}

/// The address that a window acts for: that of its document, or for an empty
/// one that of the page around it.
pub fn address(vm: &mut Vm) -> String {
    let p = page(vm);
    p.document.map_or(String::new(), |doc| address_of(p, doc))
}
/// The same for a document, whichever window is running.
pub fn address_of(p: &Page, doc: NodeId) -> String {
    let mut doc = Some(doc);
    while let Some(d) = doc {
        let url = p.dom.document(d).map_or("", |d| &d.url);
        if !url.starts_with("about:") {
            return url.into();
        }
        let Some(n) = frame_of(p, d) else {
            return url.into();
        };
        if let Some(w) = crate::frame::popup::of(p, n) {
            return w.address().into();
        }
        doc = Some(p.dom.node(n).doc);
    }
    String::new()
}

/// The address by which a document speaks of itself to servers. An empty page
/// has none, while one that is written in an attribute speaks as the page
/// around it.
pub fn spoken_of(p: &Page, doc: NodeId) -> String {
    let url = p.dom.document(doc).map_or("", |d| &d.url);
    match url.starts_with("about:blank") {
        true => String::new(),
        false => address_of(p, doc),
    }
}

/// What scripts get for the running window: the object in front of its global
/// object, or that itself.
pub fn this(vm: &Vm) -> Value {
    vm.global_this_of(vm.realm())
}
/// The object behind the one that scripts have for a window.
pub fn behind(vm: &Vm, o: Obj) -> Obj {
    vm.stand_in_target(o).unwrap_or(o)
}
/// Whether an object is the global object of its realm.
pub fn is_global(vm: &Vm, o: Obj) -> bool {
    vm.global_of(vm.realm_of(o)) == o
}
/// What scripts get for an object that may be a window.
pub fn shown(vm: &Vm, o: Obj) -> Value {
    if is_global(vm, o) {
        vm.global_this_of(vm.realm_of(o))
    } else {
        o.into()
    }
}
/// The window a script means with a value.
pub fn realm_behind(vm: &Vm, v: Value) -> Option<RealmId> {
    let o = behind(vm, v.as_object()?);
    is_global(vm, o).then(|| vm.realm_of(o))
}
/// The window of a realm as scripts of another may see it. The page's own
/// window has nothing in front of it that could hide it, so whoever must not
/// look into it gets something else.
pub fn seen_from(vm: &mut Vm, of: RealmId, by: RealmId) -> Value {
    if of == MAIN && !may_look(page(vm), by, MAIN) {
        return crate::across::front_of_page(vm).into();
    }
    vm.global_this_of(of)
}
/// The realm of the script that is running, which a function of another window
/// was called from.
///
/// A function that a script gave away may be native itself, such as a bound
/// `postMessage`. No script runs then, or only the one that set things off,
/// and it is the window that gave the function away which has called.
pub fn caller(vm: &mut Vm) -> RealmId {
    let depth = vm.depth();
    let given = page(vm).rest.callers.last().copied();
    let given = given.filter(|g| g.0 >= depth).map(|g| g.1);
    let r = given.or(vm.script_realm()).unwrap_or(vm.realm());
    if vm.has_realm(r) {
        r
    } else {
        vm.realm()
    }
}
/// Calls back what a script of window `by` has given away.
pub fn called_for<T>(vm: &mut Vm, by: RealmId, run: impl FnOnce(&mut Vm) -> T) -> T {
    let depth = vm.depth();
    let list = &mut page(vm).rest.callers;
    let before = list.len();
    list.push((depth, by));
    let out = run(vm);
    page(vm).rest.callers.truncate(before);
    out
}
/// Whether scripts of one window may look into another.
pub fn may_look(p: &Page, from: RealmId, into: RealmId) -> bool {
    from == into
        || match (p.origin_of(from), p.origin_of(into)) {
            (Some(a), Some(b)) => a.may_look(b),
            _ => false,
        }
}

/// Makes a realm with a window in it that shows a document.
pub fn make(vm: &mut Vm, doc: NodeId, origin: Origin, scripting: bool) -> RealmId {
    let (r, ()) = vm.new_realm(|vm| {
        let global = vm.global;
        let r = vm.realm();
        let p = page(vm);
        (p.global, p.origin, p.scripting) = (global, origin, scripting);
        p.document = Some(doc);
        if let Some(d) = p.dom.document_mut(doc) {
            d.realm = r;
            d.has_window = scripting;
        }
        crate::live::install(vm);
        if let Some(add) = page(vm).each_window {
            add(vm);
        }
        let registry = crate::custom::of_window(vm);
        page(vm).dom.set_registry(doc, registry);
    });
    r
}
/// The running window goes on with another document. That happens once, when
/// the first page comes into a new frame.
pub fn take_document(vm: &mut Vm, doc: NodeId) {
    let registry = crate::custom::renew(vm);
    let r = vm.realm();
    let p = page(vm);
    p.document = Some(doc);
    p.body_handlers.clear();
    let scripting = p.scripting;
    if let Some(d) = p.dom.document_mut(doc) {
        d.realm = r;
        d.has_window = scripting;
    }
    p.dom.set_registry(doc, registry);
    *p.part::<crate::focus::Focus>() = Default::default();
    *p.part::<crate::selection::Selected>() = Default::default();
    *p.part::<crate::location::History>() = Default::default();
    *p.part::<crate::refresh::Refresh>() = Default::default();
    crate::location::new_document(vm, doc);
}

#[test]
fn domain_agreement_still_requires_matching_schemes() {
    let a = Origin::known("https://one.example.com".into());
    let b = Origin::known("https://two.example.com:8443".into());
    let c = Origin::known("http://two.example.com".into());
    a.set_domain("example.com".into());
    assert!(!a.may_look(&b));
    b.set_domain("example.com".into());
    c.set_domain("example.com".into());
    assert!(a.may_look(&b));
    assert!(!a.may_look(&c));
}
