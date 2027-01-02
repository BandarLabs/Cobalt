//! The page's state, and which of its objects are still in use.

use crate::idl::Interface;
use crate::net::Wire;
use crate::task::Tasks;
use crate::windows::{Origin, Share};
use kobo_dom::{Data, Dom, NodeId};
use kobo_js::atom::Atom;
use kobo_js::data::Kind;
use kobo_js::shape::QuickMap;
use kobo_js::{Call, Host, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The classes of [`Kind::Page`] objects.
pub const NODE: u16 = 0;
/// Lists made from the tree, whose number is a place in [`Page::lists`].
pub const LIST: u16 = 1;
/// Nodes that find others by name; see [`crate::named`]. The numbers from 2 to
/// 5 belong to `element`, `document` and `selection`.
pub const FORM_CLASS: u16 = 6;
pub const SELECT_CLASS: u16 = 7;
pub const DOCUMENT_CLASS: u16 = 8;
/// Free for a module to claim with [`Page::claim_class`].
pub const FIRST_FREE_CLASS: u16 = 9;

/// Names for what is kept on an object without a script seeing it.
macro_rules! slots {
    ($($name:ident),* $(,)?) => {
        #[derive(Clone, Copy)]
        pub struct Slots { $(pub $name: Atom),* }
        impl Slots {
            fn new(vm: &mut Vm) -> Slots {
                Slots { $($name: vm.heap.atoms.new_symbol(None, false, true)),* }
            }
        }
    };
}
slots! {
    child_nodes, media_error, children, class_list, part_list, rel_list, style, dataset, attributes, options, elements,
    implementation, style_sheets, sheet, scripts, images, forms, links, anchors, embeds, all,
    validity, signal, search_params, headers, body, files, labels, tokens, rows, cells, bodies,
    t_bodies, applets, areas, track, tracks, drawing, context, slot_a, slot_b, slot_c, slot_d,
    style_map, computed_map, media_session, permissions_policy, feature_policy, focus_group,
}

pub struct Listener {
    pub kind: Atom,
    pub callback: Value,
    pub capture: bool,
    pub passive: Option<bool>,
    pub once: bool,
    pub removed: std::rc::Rc<std::cell::Cell<bool>>,
    /// An `onclick` attribute or property rather than `addEventListener`.
    pub handler: bool,
    /// The window whose script put it here.
    pub from: kobo_js::RealmId,
}

pub struct Page {
    pub dom: Dom,
    /// Goes up when what selectors ask for changes without a change of the
    /// tree: what has the focus, what is checked, what is open.
    pub states: u64,
    /// How often `states` and the version of the tree went up only because
    /// something in a control became another: whether it is ticked, what is
    /// written in it. That says nothing new about what is pointed at or open.
    pub ticks: [u64; 2],
    /// Bytes of what has been made since anybody last asked for the page.
    pub grown: usize,
    /// Bytes the page may take beside the heap.
    pub(crate) beside: usize,
    /// See [`crate::memo`].
    pub(crate) memo: std::cell::RefCell<crate::memo::Memo>,
    /// Whom to ask whether the program can wait for a layout no longer, while
    /// it does.
    pub(crate) over: Option<crate::boxes::Over>,
    /// The version of the tree, the states and the size of the window for which
    /// the styles are known to be up to date; see [`crate::css::matching::fresh`].
    pub(crate) styled: Option<(u64, u64, u32, u32)>,
    /// The document the running window shows. This and what else belongs to a
    /// window is that of the running realm; see [`crate::windows`].
    pub document: Option<NodeId>,
    pub global: Obj,
    pub origin: Origin,
    /// Scripts of the document may run.
    pub scripting: bool,
    /// The object standing for each node, by the node's number. An object is
    /// made when a script first gets hold of the node.
    wrappers: Vec<Obj>,
    pub lists: crate::lists::Lists,
    /// The element and attribute behind each `DOMTokenList`.
    pub token_lists: Vec<(NodeId, kobo_dom::LocalName)>,
    /// Places in `token_lists` whose element is gone, for the next ones.
    pub free_token_lists: Vec<u32>,
    /// What listens to an object. An entry lives as long as its object.
    pub listeners: QuickMap<Obj, Vec<Listener>>,
    pub(crate) interfaces: QuickMap<*const Interface, (Obj, Obj)>,
    pub(crate) by_ctor: QuickMap<Obj, &'static Interface>,
    /// What prototypes that nobody has looked at yet are to hold.
    pub unfilled: QuickMap<Obj, crate::idl::Unfilled>,
    /// Where the native functions of an interface begin, once some realm has
    /// filled in its prototype.
    pub natives_of: QuickMap<usize, usize>,
    needs: HashMap<usize, u8>,
    pub slots: Slots,
    /// Keys that are no element's name in any document, and what
    /// [`Dom::namings`] was then.
    pub unnamed: (u64, QuickMap<Atom, ()>),
    /// The names of elements that scripts have made in HTML documents, by the
    /// string they gave.
    pub element_names: QuickMap<Atom, kobo_dom::LocalName>,
    pub tasks: Tasks,
    pub events: crate::event::Events,
    pub scripts: crate::script::Scripts,
    /// Shared with the module loader, which runs without the page.
    pub wire: Rc<RefCell<Wire>>,
    /// The element whose attribute a window handler was written in.
    pub body_handlers: HashMap<Atom, NodeId>,
    pub options: crate::live::Options,
    /// `document.readyState`
    pub ready_state: &'static str,
    /// The scripts have been told that all is there, so that leaving the page
    /// now is worth a step in the history.
    pub settled: bool,
    /// `DOMContentLoaded` has been sent.
    pub content_told: bool,
    /// A drawing has had something in it that moves by itself. Every event and
    /// every question for a style asks this, and on most pages it is all that
    /// they ask of [`crate::svg::moves`].
    pub has_moves: bool,
    /// Some window has rules for what is fetched before anybody goes there; see
    /// [`crate::speculation`].
    pub speculates: bool,
    /// What the program adds to each window of the page as it is made.
    pub each_window: Option<fn(&mut Vm)>,
    /// Lines written to the console, for whoever wants to look.
    pub console: Vec<String>,
    /// Nodes that native code still needs though no script holds them. Whoever
    /// adds to it cuts it back to its former length when done.
    pub held: Vec<NodeId>,
    /// Objects that refer to nodes; see [`Page::hold`].
    holders: Vec<(Obj, Holds)>,
    /// Modules' own state: that of the running window, and what all windows
    /// share.
    pub(crate) parts: Parts,
    shared: Parts,
    /// Where each is in the list it is kept in, by its type.
    part_places: QuickMap<TypeId, usize>,
    /// How many there are of those that each window has, and of the others.
    part_counts: [usize; 2],
    /// The other windows' shares, by realm.
    pub(crate) windows: Vec<Option<Box<Share>>>,
    pub(crate) realm: RealmId,
    /// Microtasks are being run, or have to wait for something.
    pub no_checkpoint: bool,
    /// The window that the last task was of.
    pub ran_in: RealmId,
    /// The time of the frame that is being made.
    pub frame_time: Option<f64>,
    /// See [`moment`].
    moment: Option<f64>,
    /// What is still to be done in the turn that is running, and the turn that
    /// was put aside.
    pub rest: crate::rest::Rest,
    pub aside: Option<crate::rest::Aside>,
    /// The windows in which a promise has failed that nobody looks after so
    /// far.
    pub rejecting: Vec<kobo_js::RealmId>,
    /// The functions on the window itself, with what they find as data.
    pub of_window: Vec<(kobo_js::vm::NativeFn, u32, crate::across::Open)>,
    classes: Vec<&'static str>,
    gc: Collection,
}

/// Names the nodes something refers to now.
pub type Holds = Box<dyn Fn(&mut Vec<NodeId>)>;

/// State a module keeps in the page, such as every open request.
pub trait Part: Any {
    /// Whether each window has its own. What is kept by node, or sent from one
    /// window to another, is better shared.
    fn per_window() -> bool
    where
        Self: Sized,
    {
        false
    }
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    /// Marks every script value held here that must live.
    fn trace(&self, _m: &mut Marker) {}
    /// Nodes that must live though no script holds them.
    fn nodes(&self) -> Vec<NodeId> {
        Vec::new()
    }
    /// Marks what lives because something else turned out to, as the observers
    /// of a node do. Asked again until it marks nothing new.
    fn trace_more(&self, _m: &mut Marker) -> bool {
        false
    }
    /// Roughly how many bytes are kept here that a script can add to without
    /// end; see [`crate::budget`].
    fn weigh(&self) -> usize {
        0
    }
    /// Told which objects are about to go.
    fn swept(&mut self, _m: &Marker) {}
    /// Told that nodes have gone, so that what is kept for them goes too
    /// before their numbers are given to others.
    fn freed(&mut self, _gone: &dyn Fn(NodeId) -> bool) {}
}

/// A list of such parts, in the order that [`Page::part_places`] says.
pub type Parts = Vec<Option<Box<dyn Part>>>;

/// Observers and the like can make a chain of which every round finds one link.
/// After so many rounds all nodes count as live for once, which ends that.
const ROUNDS: usize = 100;

/// Scratch space of one garbage collection.
#[derive(Default)]
struct Collection {
    /// The topmost node of each node's tree, counting a shadow tree, a
    /// template's contents and an attribute as part of their element.
    tops: Vec<u32>,
    /// The nodes of a tree that have an object: the first by the topmost node,
    /// and after each the next one, or 0.
    first: Vec<u32>,
    next: Vec<u32>,
    /// How often everything was asked what else lives.
    rounds: usize,
    live: Vec<bool>,
    /// Trees found to be live whose objects are still to be marked.
    fresh: Vec<u32>,
    told: std::collections::HashSet<Obj>,
    /// The windows that have been marked.
    windows: Vec<bool>,
}

/// The page behind the engine that is running.
#[inline]
pub fn page(vm: &mut Vm) -> &mut Page {
    let p: &mut Page = vm
        .host
        .as_mut()
        .and_then(|h| h.as_any_mut().downcast_mut())
        .expect("the page is put in before any script runs");
    if p.grown | p.dom.grown != 0 || p.dom.is_cut {
        crate::budget::settle(p, &mut vm.heap);
    }
    p
}

/// The prototype `new` asks for: that of `new.target`, or the interface's own.
pub enum ProtoFor {
    Own(Obj),
    /// That of this function, which belongs to the interface or a class below.
    Of(Obj, &'static Interface),
}
impl ProtoFor {
    pub fn resolve(self, vm: &mut Vm) -> Res<Obj> {
        match self {
            ProtoFor::Own(o) => Ok(o),
            ProtoFor::Of(target, i) => {
                let v = vm.get(target, Atom::PROTOTYPE)?;
                if let Some(o) = v.as_object() {
                    return Ok(o);
                }
                // The window of the function counts, not this one.
                let r = vm.function_realm(target)?;
                Ok(vm.in_realm(r, |vm| crate::idl::install(vm, i)))
            }
        }
    }
}

impl Page {
    pub fn new(vm: &mut Vm, options: crate::live::Options, net: Box<dyn crate::net::Net>) -> Page {
        let (tasks, mut wire) = (Tasks::default(), Wire::new(net));
        wire.skipped = tasks.skipped.clone();
        Page {
            dom: Dom::new(),
            states: 0,
            ticks: [0; 2],
            grown: 0,
            beside: options.beside,
            memo: Default::default(),
            over: None,
            styled: None,
            document: None,
            global: vm.global,
            origin: Origin::Opaque(0),
            scripting: options.scripting,
            wrappers: Vec::new(),
            lists: crate::lists::Lists::default(),
            token_lists: Vec::new(),
            free_token_lists: Vec::new(),
            listeners: QuickMap::default(),
            unnamed: (0, QuickMap::default()),
            element_names: QuickMap::default(),
            interfaces: QuickMap::default(),
            by_ctor: QuickMap::default(),
            unfilled: QuickMap::default(),
            natives_of: QuickMap::default(),
            needs: HashMap::new(),
            slots: Slots::new(vm),
            tasks,
            events: crate::event::Events::new(vm),
            scripts: crate::script::Scripts::default(),
            wire: Rc::new(RefCell::new(wire)),
            body_handlers: HashMap::new(),
            options,
            ready_state: "loading",
            settled: false,
            content_told: false,
            has_moves: false,
            speculates: false,
            each_window: None,
            console: Vec::new(),
            held: Vec::new(),
            holders: Vec::new(),
            parts: Vec::new(),
            part_places: QuickMap::default(),
            part_counts: [0; 2],
            shared: Vec::new(),
            windows: Vec::new(),
            realm: 0,
            no_checkpoint: false,
            ran_in: crate::windows::MAIN,
            frame_time: None,
            moment: None,
            rest: Default::default(),
            aside: None,
            rejecting: Vec::new(),
            of_window: Vec::new(),
            classes: Vec::new(),
            gc: Collection::default(),
        }
    }
    /// `performance.now()`
    pub fn time(&self) -> f64 {
        self.events.time(self.tasks.ahead())
    }
    pub fn doc(&self) -> NodeId {
        self.document.expect("set before any script runs")
    }
    pub fn proto(&self, i: &'static Interface) -> Option<Obj> {
        self.interfaces.get(&(i as *const Interface)).map(|x| x.0)
    }
    /// The prototype of the interface with this name, once it is installed.
    pub fn proto_named(&self, name: &str) -> Option<Obj> {
        let i = self.by_ctor.values().find(|i| i.name == name)?;
        self.proto(i)
    }
    pub fn ctor(&self, i: &'static Interface) -> Obj {
        self.interfaces[&(i as *const Interface)].1
    }
    pub fn add_interface(&mut self, i: &'static Interface, proto: Obj, ctor: Obj) {
        self.interfaces.insert(i, (proto, ctor));
        self.by_ctor.insert(ctor, i);
    }
    /// The interface whose constructor this is.
    pub fn interface_of_ctor(&self, ctor: Obj) -> Option<&'static Interface> {
        self.by_ctor.get(&ctor).copied()
    }
    /// For a constructor of an interface that is installed.
    pub fn proto_for(&self, c: &Call, i: &'static Interface) -> ProtoFor {
        let own = self.proto(i).expect("its constructor is running");
        match c.new_target.as_object() {
            Some(t) if t != self.ctor(i) => ProtoFor::Of(t, i),
            _ => ProtoFor::Own(own),
        }
    }
    pub fn needs(&mut self, run: usize, n: u8) {
        self.needs.insert(run, n);
    }
    /// Keeps the nodes that `nodes` names for as long as `o` lives. It is asked
    /// at every collection, so an object may change what it refers to.
    pub fn hold(&mut self, o: Obj, nodes: impl Fn(&mut Vec<NodeId>) + 'static) {
        self.holders.push((o, Box::new(nodes)));
    }
    /// A class number for this purpose: a new one when first asked for.
    pub fn claim_class(&mut self, what: &'static str) -> u16 {
        let known = self.classes.iter().position(|&x| x == what);
        let at = known.unwrap_or_else(|| {
            self.classes.push(what);
            self.classes.len() - 1
        });
        FIRST_FREE_CLASS + at as u16
    }
    /// A module's own state, made when first asked for.
    pub fn part<T: Part + Default>(&mut self) -> &mut T {
        let count = &mut self.part_counts[usize::from(T::per_window())];
        let at = *self.part_places.entry(TypeId::of::<T>()).or_insert(*count);
        *count = (*count).max(at + 1);
        let parts = if T::per_window() {
            &mut self.parts
        } else {
            &mut self.shared
        };
        if parts.len() <= at {
            parts.resize_with(at + 1, || None);
        }
        parts[at]
            .get_or_insert_with(|| Box::<T>::default())
            .as_any_mut()
            .downcast_mut()
            .expect("found by its type")
    }
    /// The same for looking only; `None` while nobody has asked for it yet.
    pub fn part_ref<T: Part>(&self) -> Option<&T> {
        self.part_in(&self.parts)
    }
    /// The same, with these as the parts of the window.
    pub fn part_in<'a, T: Part>(&'a self, own: &'a Parts) -> Option<&'a T> {
        let at = *self.part_places.get(&TypeId::of::<T>())?;
        let parts = if T::per_window() { own } else { &self.shared };
        parts.get(at)?.as_ref()?.as_any().downcast_ref()
    }
    pub(crate) fn shared_parts(&self) -> &Parts {
        &self.shared
    }
    pub(crate) fn holders_len(&self) -> usize {
        self.holders.len()
    }
    pub fn wrapper(&self, n: NodeId) -> Option<Obj> {
        self.wrappers
            .get(n.raw() as usize)
            .copied()
            .filter(|o| !o.is_none())
    }
    /// Gives a node the object a script made for it, as the constructor of a
    /// custom element does.
    pub fn set_wrapper(&mut self, n: NodeId, o: Obj) {
        let at = n.raw() as usize;
        if self.wrappers.len() <= at {
            self.wrappers.resize(at + 1, Obj::NONE);
        }
        self.wrappers[at] = o;
    }
}

/// Lets two nodes that stand nowhere trade places in the table, so that whoever
/// knows one by its number goes on with the other.
pub fn exchange(vm: &mut Vm, a: NodeId, b: NodeId) {
    page(vm).dom.exchange(a, b);
    let (x, y) = (page(vm).wrapper(a), page(vm).wrapper(b));
    for (n, o) in [(a, y), (b, x)] {
        page(vm).set_wrapper(n, o.unwrap_or(Obj::NONE));
        if let Some(o) = o {
            let class = crate::named::class_of(&page(vm).dom, n);
            vm.heap.obj_mut(o).kind = Kind::Page { class, id: n.raw() };
        }
    }
    crate::internals::exchange(vm, a, b);
}

/// The object for a node: always the same one while anybody can tell.
pub fn wrap(vm: &mut Vm, n: NodeId) -> Value {
    if let Some(o) = page(vm).wrapper(n) {
        return vm.root(o.into());
    }
    if page(vm).realm_of_node(n) == crate::frame::NO_WINDOW {
        let doc = page(vm).dom.node(n).doc;
        crate::frame::looked_into(vm, doc);
    }
    let r = crate::windows::realm_made_in(vm, n);
    vm.in_realm(r, |vm| {
        let interface = crate::html::interface_of(&page(vm).dom, n);
        let proto = crate::idl::install(vm, interface);
        wrap_with(vm, n, proto)
    })
}
pub fn wrap_with(vm: &mut Vm, n: NodeId, proto: Obj) -> Value {
    let kind = Kind::Page {
        class: crate::named::class_of(&page(vm).dom, n),
        id: n.raw(),
    };
    let o = vm.new_with(proto, kind);
    page(vm).set_wrapper(n, o);
    vm.root(o.into())
}
pub fn wrap_or_null(vm: &mut Vm, n: Option<NodeId>) -> Value {
    n.map_or(Value::NULL, |n| wrap(vm, n))
}

impl Page {
    fn find_tops(&mut self) {
        let count = self.dom.table_len();
        let tops = &mut self.gc.tops;
        tops.clear();
        tops.resize(count, 0);
        let mut path = Vec::new();
        for i in 1..count as u32 {
            if self.dom.is_free(i) || tops[i as usize] != 0 {
                continue;
            }
            let mut at = i;
            let top = loop {
                if tops[at as usize] != 0 {
                    break tops[at as usize];
                }
                path.push(at);
                let n = NodeId::from_raw(at).expect("counted from one");
                let up = match &self.dom.node(n).data {
                    Data::Attr { owner, .. } => *owner,
                    _ => self
                        .dom
                        .composed_parent(n)
                        .or_else(|| self.dom.template_of(n)),
                };
                match up {
                    Some(up) => at = up.raw(),
                    None => break at,
                }
            };
            for p in path.drain(..) {
                tops[p as usize] = top;
            }
        }
        for list in [&mut self.gc.first, &mut self.gc.next] {
            list.clear();
            list.resize(count, 0);
        }
        for i in 1..self.wrappers.len().min(count) {
            if !self.wrappers[i].is_none() {
                let first = &mut self.gc.first[self.gc.tops[i] as usize];
                self.gc.next[i] = std::mem::replace(first, i as u32);
            }
        }
    }
    /// Marks what the windows keep whose realms are in use. True when there was
    /// one that had not been marked yet.
    fn trace_windows(&mut self, m: &mut Marker) -> bool {
        let count = self.windows.len().max(1);
        self.gc.windows.resize(count, false);
        let mut more = false;
        for r in 0..count {
            if self.gc.windows[r] || !m.has_realm(r as RealmId) {
                continue;
            }
            self.gc.windows[r] = true;
            more = true;
            let nodes = self.trace_window(r as RealmId, m);
            for n in nodes {
                self.revive(n);
            }
        }
        more
    }
    /// Marks what goes with these objects: a script holding one node of a tree
    /// holds all of it, and what is told of events by an object lives with it.
    fn follow(&mut self, m: &mut Marker, met: Vec<(Obj, u32)>) -> bool {
        let mut more = false;
        for (o, id) in met {
            if self.wrappers.get(id as usize) == Some(&o) {
                self.revive(NodeId::from_raw(id).expect("no object has the place 0"));
            }
            let Some(list) = self.listeners.get(&o) else {
                continue;
            };
            if self.gc.told.insert(o) {
                more = true;
                for l in list {
                    m.value(l.callback);
                }
            }
        }
        self.mark_trees(m) || more
    }
    /// Marks the objects of all nodes in the trees that were found to be live.
    fn mark_trees(&mut self, m: &mut Marker) -> bool {
        let mut more = false;
        while let Some(top) = self.gc.fresh.pop() {
            more = true;
            let doc = self
                .dom
                .node(NodeId::from_raw(top).expect("never zero"))
                .doc;
            self.revive(doc);
            // The template documents behind a document go with it.
            if let Some(t) = self.dom.document(doc).and_then(|d| d.template_owner) {
                self.revive(t);
            }
            let mut at = self.gc.first[top as usize];
            while at != 0 {
                m.object(self.wrappers[at as usize]);
                at = self.gc.next[at as usize];
            }
        }
        more
    }
    #[cfg(test)]
    pub fn rounds(&self) -> usize {
        self.gc.rounds
    }
    fn revive(&mut self, n: NodeId) {
        let top = self.gc.tops[n.raw() as usize];
        if !std::mem::replace(&mut self.gc.live[top as usize], true) {
            self.gc.fresh.push(top);
        }
    }
}

impl Host for Page {
    fn cached_item(&self, class: u16, id: u32, index: u32) -> Option<Obj> {
        if class != LIST {
            return None;
        }
        self.wrapper(
            *self
                .lists
                .cached_nodes(&self.dom, id)?
                .get(index as usize)?,
        )
    }
    fn cached_index(
        &self,
        (class, id): (u16, u32),
        range: std::ops::Range<usize>,
        (kind, raw, wrapper): (u16, u32, Obj),
        back: bool,
    ) -> Option<i32> {
        if class != LIST || !crate::named::is_node(kind) {
            return None;
        }
        let node = NodeId::from_raw(raw)?;
        if self.wrapper(node)? != wrapper {
            return None;
        }
        let start = range.start;
        let mut nodes = self.lists.cached_nodes(&self.dom, id)?.get(range)?.iter();
        let found = if back {
            nodes.rposition(|&n| n == node)
        } else {
            nodes.position(|&n| n == node)
        };
        Some(found.map_or(-1, |i| (start + i) as i32))
    }
    fn cached_length(&self, class: u16, id: u32, getter: kobo_js::vm::NativeFn) -> Option<usize> {
        if class != LIST
            || !std::ptr::fn_addr_eq(getter, crate::lists::length as kobo_js::vm::NativeFn)
        {
            return None;
        }
        Some(self.lists.cached_nodes(&self.dom, id)?.len())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&mut self, m: &mut Marker) {
        self.tasks.trace(m);
        self.aside.iter().for_each(|a| a.trace(m));
        for p in self.shared.iter().flatten() {
            p.trace(m);
        }
        self.find_tops();
        self.gc.live.clear();
        self.gc.live.resize(self.dom.table_len(), false);
        self.gc.fresh.clear();
        self.gc.told.clear();
        self.gc.rounds = 0;
        let mut held = self.held.clone();
        held.extend(self.aside.iter().flat_map(|a| a.nodes()));
        for p in self.shared.iter().flatten() {
            held.extend(p.nodes());
        }
        for &n in &held {
            self.revive(n);
        }
        self.gc.windows.clear();
        self.trace_windows(m);
    }
    fn trace_more(&mut self, m: &mut Marker) -> bool {
        // First what hangs on the objects that were met just now. A chain from
        // node to node can be as long as a page is large, and has one round
        // for each link of it.
        let met = std::mem::take(&mut m.met);
        if self.follow(m, met) {
            return true;
        }
        // Then all the rest is asked.
        self.gc.rounds += 1;
        let mut more = self.trace_windows(m);
        let mut nodes = self.lists.nodes(m);
        for (o, holds) in &self.holders {
            if m.has_object(*o) {
                holds(&mut nodes);
            }
        }
        for n in nodes {
            self.revive(n);
        }
        more |= self.mark_trees(m);
        let all = self.gc.rounds == ROUNDS;
        for (&o, list) in &self.listeners {
            if (all || m.has_object(o)) && self.gc.told.insert(o) {
                more = true;
                for l in list {
                    m.value(l.callback);
                }
            }
        }
        if all {
            more = true;
            self.wrappers
                .iter()
                .filter(|o| !o.is_none())
                .for_each(|&o| m.object(o));
        }
        for p in self.parts.iter().chain(&self.shared).flatten() {
            more |= p.trace_more(m);
        }
        for (r, w) in self.windows.iter().enumerate() {
            let Some(w) = w else { continue };
            if self.gc.windows.get(r) == Some(&true) {
                for p in w.parts.iter().flatten() {
                    more |= p.trace_more(m);
                }
            }
        }
        more
    }
    fn trace_apart(&mut self, realms: &[RealmId], round: usize, m: &mut Marker) -> bool {
        if round == 0 {
            for &r in realms {
                self.tasks.trace_worker(r, m);
                self.trace_window(r, m);
            }
            crate::workers::trace_apart(self, realms, m);
            return true;
        }
        let mut more = false;
        for (&o, list) in &self.listeners {
            if !m.has_object(o) {
                continue;
            }
            for l in list {
                if l.callback.as_object().is_some_and(|c| !m.has_object(c)) {
                    more = true;
                    m.value(l.callback);
                }
            }
        }
        more
    }
    fn swept(&mut self, m: &Marker) {
        for i in 1..self.gc.tops.len() as u32 {
            let top = self.gc.tops[i as usize];
            if self.dom.is_free(i) || self.gc.live[top as usize] {
                continue;
            }
            self.dom
                .free(NodeId::from_raw(i).expect("counted from one"));
            if let Some(w) = self.wrappers.get_mut(i as usize) {
                *w = Obj::NONE;
            }
        }
        self.memo.borrow_mut().forget();
        // A list keeps its element, so none is left when the element is gone.
        // What is free has no name, which no attribute can be without.
        for (i, (n, name)) in self.token_lists.iter_mut().enumerate() {
            if !name.is_empty() && self.dom.is_free(n.raw()) {
                *name = kobo_dom::LocalName::default();
                self.free_token_lists.push(i as u32);
            }
        }
        self.listeners.retain(|&o, _| m.has_object(o));
        self.holders.retain(|h| m.has_object(h.0));
        self.unfilled.retain(|&o, _| m.has_object(o));
        self.lists.swept(m);
        self.sweep_windows(m);
        let dom = &self.dom;
        let asides = self.windows.iter_mut().flatten();
        let parts = self.parts.iter_mut().chain(&mut self.shared);
        for p in parts.chain(asides.flat_map(|w| &mut w.parts)).flatten() {
            p.swept(m);
            p.freed(&|n| dom.is_free(n.raw()));
        }
        let mut touches = std::mem::take(&mut self.dom.touches);
        touches.freed(&|n| self.dom.is_free(n.raw()));
        self.dom.touches = touches;
    }
    fn weigh(&mut self) -> usize {
        self.weigh_all()
    }
    fn make_room(&mut self) -> bool {
        crate::workers::make_room(self)
    }
}

/// The time that movements go by. It stands still for as long as a script runs,
/// so that all it begins and looks at in one go is at the same place.
pub fn moment(vm: &mut Vm) -> f64 {
    let is_running = vm.is_running();
    let p = page(vm);
    // All of a frame is at one time, whatever runs in it.
    if let Some(t) = p.frame_time {
        return t;
    }
    if !is_running && !p.no_checkpoint {
        p.moment = None;
        return p.time();
    }
    let now = p.time();
    *p.moment.get_or_insert(now)
}
/// A script has come to its end.
pub fn moment_is_over(vm: &mut Vm) {
    page(vm).moment = None;
}
