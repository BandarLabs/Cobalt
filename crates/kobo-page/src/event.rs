//! Events: what one carries, who listens, and how it travels.

use crate::conv;
use crate::error::dom_error;
use crate::idl::{op, ro, rw, Interface, INTERFACE};
use crate::page::{page, wrap, Listener, Page};
use crate::rest::{nothing, script, then};
use crate::windows;
use kobo_dom::{local_name, ns, Data, Dom, NodeId};
use kobo_js::atom::Atom;
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Who an event is for. A node is only given an object when a script gets to
/// see it, because most of the nodes an event passes have no listeners.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Node(NodeId),
    Obj(Obj),
}
impl Target {
    pub fn of(vm: &Vm, v: Value) -> Option<Target> {
        if let Some(n) = conv::as_node(vm, v) {
            return Some(Target::Node(n));
        }
        let o = windows::behind(vm, v.as_object()?);
        let is = matches!(vm.heap.obj(o).kind, Kind::Host(_) | Kind::Page { .. });
        (is || windows::is_global(vm, o)).then_some(Target::Obj(o))
    }
    pub fn value(self, vm: &mut Vm) -> Value {
        match self {
            Target::Node(n) => wrap(vm, n),
            Target::Obj(o) => {
                let v = windows::shown(vm, o);
                vm.root(v)
            }
        }
    }
    fn object(self, p: &Page) -> Option<Obj> {
        match self {
            Target::Node(n) => p.wrapper(n),
            Target::Obj(o) => Some(o),
        }
    }
    pub(crate) fn node(self) -> Option<NodeId> {
        match self {
            Target::Node(n) => Some(n),
            Target::Obj(_) => None,
        }
    }
}

struct Step {
    at: Target,
    /// The target as it looks from here, on the steps that are a target.
    target: Option<Target>,
    /// What `event.target` is on this step.
    shown: Option<Target>,
    related: Option<Target>,
    /// Inside a closed shadow tree, which `composedPath` keeps to itself.
    closed_root: bool,
    closed_slot: bool,
    /// Inside any shadow tree, where `window.event` stays out of.
    in_shadow: bool,
}

pub struct Event {
    /// The interface it was made as, whatever its object looks like by now.
    interface: &'static Interface,
    pub kind: Atom,
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
    pub trusted: bool,
    /// A click from a key, label or click() has no pointer position.
    pub click_without_position: bool,
    pub canceled: bool,
    stopped: bool,
    stopped_now: bool,
    /// A listener has thrown.
    pub threw: bool,
    passive: bool,
    dispatching: bool,
    pub ready: bool,
    phase: u8,
    target: Value,
    pub current: Value,
    /// The same as `target`.
    shown: Option<Target>,
    here: Option<Target>,
    pub related: Option<Target>,
    path: Vec<Step>,
    time: f64,
    /// What the interfaces below `Event` add, by the attribute's name.
    pub fields: Vec<(Atom, Value)>,
    /// `returnValue` of a `BeforeUnloadEvent`.
    pub text: Value,
}
impl Event {
    pub fn time(&self) -> f64 {
        self.time
    }
    /// What `event.target` is on this step.
    pub fn target(&self) -> Value {
        self.target
    }
}
impl HostData for Event {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.target);
        m.value(self.current);
        m.value(self.text);
        for f in &self.fields {
            m.value(f.1);
        }
        for t in self
            .path
            .iter()
            .flat_map(|s| [Some(s.at), s.target, s.related])
            .flatten()
        {
            if let Target::Obj(o) = t {
                m.object(o);
            }
        }
        if let Some(Target::Obj(o)) = self.related {
            m.object(o);
        }
    }
}

/// An object that is nothing but an `EventTarget`.
struct PlainTarget;
impl HostData for PlainTarget {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub struct Events {
    pub start: Instant,
    /// `window.event`
    pub now: Value,
    /// The listener that is being told is in the tree of a host, where there
    /// is no `window.event`, and this is what it listens at.
    pub inside: Option<NodeId>,
    on: Atom,
    /// The getter every event shares for `isTrusted`.
    trusted: Option<Obj>,
}
impl Events {
    pub fn new(vm: &mut Vm) -> Events {
        Events {
            start: kobo_js::clock::now(),
            now: Value::UNDEFINED,
            inside: None,
            on: vm.intern("handleEvent"),
            trusted: None,
        }
    }
    pub fn trace(&self, m: &mut Marker) {
        m.value(self.now);
        if let Some(o) = self.trusted {
            m.object(o);
        }
    }
    /// Milliseconds since the page began, as `performance.now()` counts them.
    /// A tenth is as fine as it gets, so that a page cannot time the machine.
    pub fn time(&self, ahead: Duration) -> f64 {
        ((kobo_js::clock::now() - self.start + ahead).as_secs_f64() * 1e4).floor() / 10.0
    }
}

// ---- The interfaces ----

pub static EVENT_TARGET: Interface = Interface {
    name: "EventTarget",
    make: Some((0, make_target)),
    methods: &[
        op("addEventListener", 2, add_listener),
        op("removeEventListener", 2, remove_listener),
        op("dispatchEvent", 1, dispatch_event),
        op("when", 1, when),
    ],
    ..INTERFACE
};

pub static EVENT: Interface = Interface {
    name: "Event",
    make: Some((1, make_event)),
    attrs: &[
        ro("type", get).with(0),
        ro("target", get).with(1),
        ro("srcElement", get).with(1),
        ro("currentTarget", get).with(2),
        ro("eventPhase", get).with(3),
        rw("cancelBubble", get, set).with(4),
        ro("bubbles", get).with(5),
        ro("cancelable", get).with(6),
        rw("returnValue", get, set).with(7),
        ro("defaultPrevented", get).with(8),
        ro("composed", get).with(9),
        ro("timeStamp", get).with(10),
    ],
    methods: &[
        op("composedPath", 0, composed_path),
        op("stopPropagation", 0, act).with(0),
        op("stopImmediatePropagation", 0, act).with(1),
        op("preventDefault", 0, act).with(2),
        op("initEvent", 1, init_event),
    ],
    consts: &[
        ("NONE", 0),
        ("CAPTURING_PHASE", 1),
        ("AT_TARGET", 2),
        ("BUBBLING_PHASE", 3),
    ],
    ..INTERFACE
};

pub use crate::kinds::*;

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &EVENT_TARGET);
    crate::idl::install(vm, &EVENT);
    crate::kinds::install(vm);
}

// ---- Making one ----

fn make_target(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor EventTarget requires 'new'"));
    }
    let proto = page(vm).proto_for(c, &EVENT_TARGET).resolve(vm)?;
    Ok(vm.new_with(proto, Kind::host(PlainTarget)).into())
}

fn blank(vm: &mut Vm, interface: &'static Interface, kind: Atom) -> Event {
    let time = page(vm).time();
    Event {
        interface,
        kind,
        bubbles: false,
        cancelable: false,
        composed: false,
        trusted: false,
        click_without_position: false,
        canceled: false,
        stopped: false,
        stopped_now: false,
        threw: false,
        passive: false,
        dispatching: false,
        ready: true,
        phase: 0,
        target: Value::NULL,
        current: Value::NULL,
        shown: None,
        here: None,
        related: None,
        path: Vec::new(),
        time,
        fields: Vec::new(),
        text: Value::UNDEFINED,
    }
}
/// The moves that a `pointermove`, or what came just before it, stands for. The program tells of each by an
/// event of its own, so it is one like this, which is made when a page asks.
pub fn moves_of(vm: &mut Vm, o: Obj) -> Option<Value> {
    let name = vm.intern("coalescedEvents");
    let e = data(vm, o);
    let kind = e.kind;
    let at = e.fields.iter().position(|f| f.0 == name)?;
    let list = e.fields[at].1;
    let mut moves = ["pointermove", "pointerrawupdate"].iter();
    let is_move = e.trusted && moves.any(|name| vm.heap.atoms.is_named(kind, name));
    if !is_move || vm.list_from(list).map_or(true, |l| !l.is_empty()) {
        return Some(list);
    }
    let proto = crate::idl::install(vm, &POINTER_EVENT);
    let mut twin = blank(vm, &POINTER_EVENT, kind);
    let e = data(vm, o);
    (twin.composed, twin.trusted) = (e.composed, true);
    (twin.time, twin.target, twin.related) = (e.time, e.target, e.related);
    twin.fields = e.fields.clone();
    // It stands for itself alone.
    twin.fields.remove(at);
    let twin = new_object(vm, proto, twin);
    let list = vm.new_array(vec![twin.into()]).into();
    data(vm, o).fields[at].1 = list;
    Some(list)
}
pub fn new_object(vm: &mut Vm, proto: Obj, e: Event) -> Obj {
    let o = vm.new_with(proto, Kind::host(e));
    vm.root(o.into());
    // On the object itself and fixed, so that no script can make its own event
    // look like one of the browser's.
    let key = vm.intern("isTrusted");
    let get = match page(vm).events.trusted {
        Some(f) => f,
        None => {
            let label = vm.intern("get isTrusted");
            let f = vm.new_native_data(label, 0, is_trusted, 0);
            page(vm).events.trusted = Some(f);
            f
        }
    };
    let pair = vm.heap.pair(get.into(), Value::UNDEFINED);
    vm.put_new(o, key, pair, attr::E | attr::ACCESSOR);
    o
}
fn is_trusted(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Event>(c.this) {
        Some(e) => Ok(Value::bool(e.trusted)),
        None => crate::idl::illegal_this(vm),
    }
}

/// The constructor of `Event` and every interface below it.
pub fn make_event(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Event constructor: 'new' is required"));
    }
    crate::idl::need(vm, c, 1)?;
    let kind = c.arg(vm, 0);
    let kind = vm.to_string(kind)?;
    let kind = vm.to_key(Value::string(kind))?;
    let init = c.arg(vm, 1);
    let interface = page(vm).interface_of_ctor(c.func).unwrap_or(&EVENT);
    let mut e = blank(vm, interface, kind);
    e.bubbles = conv::member_bool(vm, init, "bubbles", false)?;
    e.cancelable = conv::member_bool(vm, init, "cancelable", false)?;
    e.composed = conv::member_bool(vm, init, "composed", false)?;
    let mut given = Vec::new();
    for (name, ty) in all_fields(interface) {
        let v = match conv::member(vm, init, name)? {
            Some(v) => {
                given.push(name);
                vm.root(v);
                convert(vm, ty, v)?
            }
            None => missing(vm, ty)?,
        };
        vm.root(v);
        if name == "relatedTarget" {
            e.related = Target::of(vm, v);
            continue;
        }
        let key = vm.intern(name);
        e.fields.push((key, v));
    }
    complete(vm, &mut e, &|name| given.contains(&name));
    let proto = page(vm).proto_for(c, interface).resolve(vm)?;
    Ok(new_object(vm, proto, e).into())
}

/// How an event the browser itself sends behaves.
#[derive(Clone, Copy, Default, Debug)]
pub struct How {
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
}
pub const QUIET: How = How {
    bubbles: false,
    cancelable: false,
    composed: false,
};
pub const BUBBLES: How = How {
    bubbles: true,
    ..QUIET
};
pub const CANCELABLE: How = How {
    cancelable: true,
    ..QUIET
};
/// Of the events that tell a page of its coming and going. Nothing hangs on
/// whether one is cancelled.
pub const TRANSITION: How = How {
    cancelable: true,
    ..BUBBLES
};

/// An event of the browser's own. Fields that are not given are as if missing.
pub fn trusted(
    vm: &mut Vm,
    interface: &'static Interface,
    kind: &str,
    how: How,
    fields: &[(&str, Value)],
) -> Obj {
    let proto = crate::idl::install(vm, interface);
    let kind = vm.intern(kind);
    let mut e = blank(vm, interface, kind);
    (e.bubbles, e.cancelable, e.composed) = (how.bubbles, how.cancelable, how.composed);
    e.trusted = true;
    for (name, ty) in all_fields(interface) {
        let v = match fields.iter().find(|f| f.0 == name) {
            Some(f) => f.1,
            None => missing(vm, ty).unwrap_or(Value::NULL),
        };
        vm.root(v);
        if name == "relatedTarget" {
            e.related = Target::of(vm, v);
            continue;
        }
        let key = vm.intern(name);
        e.fields.push((key, v));
    }
    new_object(vm, proto, e)
}
/// Sends a simple event of the browser's own. False when it was canceled.
pub fn fire(vm: &mut Vm, target: Target, kind: &str, how: How) -> Res<bool> {
    // The event is one of the window that will see it.
    let r = match target {
        Target::Node(n) => windows::realm_made_in(vm, n),
        Target::Obj(o) => vm.realm_of(o),
    };
    vm.in_realm(r, |vm| {
        let e = trusted(vm, &EVENT, kind, how, &[]);
        dispatch(vm, target, e)
    })
}

/// Whether a script listens for this at the node itself.
pub fn listens(vm: &mut Vm, n: NodeId, kind: &str) -> bool {
    let kind = vm.intern(kind);
    let p = page(vm);
    p.wrapper(n)
        .and_then(|o| p.listeners.get(&o))
        .is_some_and(|l| l.iter().any(|x| x.kind == kind))
}

/// Whether anybody on the way from `n` outward listens for this and may
/// answer it. When nobody does, the page need not be waited for.
pub fn may_be_canceled(vm: &mut Vm, n: NodeId, kind: &str) -> bool {
    on_the_way(vm, n, kind, |l| l.passive != Some(true))
}
/// Whether anybody there listens for it at all.
pub fn is_heard(vm: &mut Vm, n: NodeId, kind: &str) -> bool {
    on_the_way(vm, n, kind, |_| true)
}
fn on_the_way(vm: &mut Vm, n: NodeId, kind: &str, is: impl Fn(&Listener) -> bool) -> bool {
    let kind = vm.intern(kind);
    let p = page(vm);
    let mut targets = vec![p.window_showing(p.dom.node(n).doc)];
    let mut at = Some(n);
    while let Some(n) = at {
        targets.push(p.wrapper(n));
        at = p.dom.parent(n).or_else(|| p.dom.shadow(n).map(|s| s.host));
    }
    targets
        .into_iter()
        .flatten()
        .filter_map(|o| p.listeners.get(&o))
        .any(|l| l.iter().any(|l| l.kind == kind && is(l)))
}

/// An event as `document.createEvent` makes it, which cannot be sent before it
/// has been given a type.
pub fn create_uninitialized(vm: &mut Vm, interface: &'static Interface) -> Obj {
    let o = trusted(vm, interface, "", QUIET, &[]);
    let e = data(vm, o);
    e.trusted = false;
    e.ready = false;
    o
}

/// Keeps an event from all who have not heard of it yet.
#[cfg(feature = "offline")]
pub fn stop_now(vm: &mut Vm, o: Obj) {
    let e = data(vm, o);
    (e.stopped, e.stopped_now) = (true, true);
}
/// Whether a script listens for this at an object.
pub fn is_heard_at(vm: &mut Vm, o: Obj, kind: &str) -> bool {
    let kind = vm.intern(kind);
    let all = page(vm).listeners.get(&o);
    all.is_some_and(|l| l.iter().any(|x| x.kind == kind))
}
pub fn data(vm: &mut Vm, o: Obj) -> &mut Event {
    vm.host_data_mut::<Event>(o.into())
        .expect("only called with an event")
}

// ---- What a script can ask and do ----

fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(e) = vm.host_data::<Event>(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    Ok(match c.data {
        0 => {
            let kind = e.kind;
            vm.atom_str(kind)
        }
        1 => e.target,
        2 => e.current,
        3 => Value::int(i32::from(e.phase)),
        4 => Value::bool(e.stopped),
        5 => Value::bool(e.bubbles),
        6 => Value::bool(e.cancelable),
        7 => Value::bool(!e.canceled),
        8 => Value::bool(e.canceled),
        9 => Value::bool(e.composed),
        _ => {
            // By the clock of the window that the event is from.
            let at = e.time;
            let of = c.this.as_object().map_or(vm.realm(), |o| vm.realm_of(o));
            let at = vm.in_realm(of, |vm| crate::performance::own(page(vm), at));
            Value::num(at)
        }
    })
}
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let on = vm.truthy(v);
    let Some(e) = vm.host_data_mut::<Event>(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    match c.data {
        4 if on => e.stopped = true,
        7 if !on => e.cancel(),
        _ => {}
    }
    Ok(Value::UNDEFINED)
}
impl Event {
    /// Whether it was made as this interface or one below it.
    pub fn is(&self, i: &'static Interface) -> bool {
        std::iter::successors(Some(self.interface), |i| i.parent).any(|x| std::ptr::eq(x, i))
    }
    /// The node it was sent to, as the current listener sees it.
    pub fn target_node(&self) -> Option<NodeId> {
        match self.shown? {
            Target::Node(n) => Some(n),
            Target::Obj(_) => None,
        }
    }
    pub fn cancel(&mut self) {
        if self.cancelable && !self.passive {
            self.canceled = true;
        }
    }
    /// A handler wants the reader asked before the page is left. Only the event
    /// that is about leaving takes that; any other of its name goes on.
    pub fn refuse_to_leave(vm: &mut Vm, e: Obj, text: Value) {
        if !std::ptr::eq(data(vm, e).interface, &BEFORE_UNLOAD_EVENT) {
            return;
        }
        data(vm, e).cancel();
        let old = data(vm, e).text.as_string();
        if old.is_none_or(|s| vm.heap.str_len(s) == 0) {
            data(vm, e).text = text;
        }
    }
    /// For the `init...Event` methods. False while it is under way, when they
    /// do nothing.
    pub fn restart(&mut self, kind: Atom, bubbles: bool, cancelable: bool) -> bool {
        if self.dispatching {
            return false;
        }
        self.ready = true;
        self.stopped = false;
        self.stopped_now = false;
        self.canceled = false;
        self.trusted = false;
        self.click_without_position = false;
        self.target = Value::NULL;
        self.shown = None;
        self.kind = kind;
        self.bubbles = bubbles;
        self.cancelable = cancelable;
        true
    }
    pub fn set_field(&mut self, key: Atom, v: Value) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.0 == key) {
            f.1 = v;
        }
    }
}
fn act(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(e) = vm.host_data_mut::<Event>(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    match c.data {
        0 => e.stopped = true,
        1 => {
            e.stopped = true;
            e.stopped_now = true;
        }
        _ => e.cancel(),
    }
    Ok(Value::UNDEFINED)
}
/// Whether an event is on its way to those who listen.
pub fn is_sent(vm: &mut Vm, e: Obj) -> bool {
    data(vm, e).dispatching
}
/// Refuses an event that is on its way in the place of those who listen.
pub fn refuse_if_sent(vm: &mut Vm, e: Obj) {
    let e = data(vm, e);
    e.canceled |= e.dispatching;
}
/// Changes what an event holds under a name.
pub fn set_field(vm: &mut Vm, e: Obj, name: &str, v: Value) {
    let key = vm.intern(name);
    data(vm, e).set_field(key, v);
}
/// The type and the two flags every `init...Event` method begins with.
pub fn init_args(vm: &mut Vm, c: &Call) -> Res<(Atom, bool, bool)> {
    crate::idl::need(vm, c, 1)?;
    let kind = c.arg(vm, 0);
    let kind = vm.to_string(kind)?;
    let kind = vm.to_key(Value::string(kind))?;
    let (b, a) = (c.arg(vm, 1), c.arg(vm, 2));
    Ok((kind, vm.truthy(b), vm.truthy(a)))
}
fn init_event(vm: &mut Vm, c: &Call) -> Res<Value> {
    if vm.host_data::<Event>(c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    let (kind, b, a) = init_args(vm, c)?;
    if let Some(e) = vm.host_data_mut::<Event>(c.this) {
        e.restart(kind, b, a);
    }
    Ok(Value::UNDEFINED)
}

fn composed_path(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(e) = vm.host_data::<Event>(c.this) else {
        return crate::idl::illegal_this(vm);
    };
    let here = e.path.iter().position(|s| Some(s.at) == e.here);
    let mut shown = Vec::new();
    if let Some(here) = here {
        // How many closed trees deep the current target is.
        let mut level = {
            let mut l = 0;
            for s in e.path.iter().rev() {
                l += i32::from(s.closed_root);
                if Some(s.at) == e.here {
                    break;
                }
                l -= i32::from(s.closed_slot);
            }
            l
        };
        let current = level;
        let mut most = level;
        let mut before = Vec::new();
        for s in e.path[..here].iter().rev() {
            level += i32::from(s.closed_root);
            if level <= most {
                before.push(s.at);
            }
            if s.closed_slot {
                level -= 1;
                most = most.min(level);
            }
        }
        before.reverse();
        shown = before;
        shown.push(e.path[here].at);
        level = current;
        most = current;
        for s in &e.path[here + 1..] {
            level += i32::from(s.closed_slot);
            if level <= most {
                shown.push(s.at);
            }
            if s.closed_root {
                level -= 1;
                most = most.min(level);
            }
        }
    }
    let values: Vec<Value> = shown.into_iter().map(|t| t.value(vm)).collect();
    Ok(vm.new_array(values).into())
}

// ---- Listeners ----

/// What `addEventListener` was called on: the window when on nothing.
fn this_target(vm: &mut Vm, c: &Call) -> Res<(Target, Obj)> {
    let this = if c.this.is_nullish() {
        windows::this(vm)
    } else {
        c.this
    };
    let o = this.as_object().map(|o| windows::behind(vm, o));
    let Some((t, o)) = Target::of(vm, this).zip(o) else {
        return crate::idl::illegal_this(vm);
    };
    let (own, of) = (vm.realm(), vm.realm_of(o));
    if own != of && windows::is_global(vm, o) && !windows::may_look(page(vm), own, of) {
        return Err(crate::across::refused(vm));
    }
    Ok((t, o))
}
fn listener_args(vm: &mut Vm, c: &Call) -> Res<Option<(Atom, Value)>> {
    crate::idl::need(vm, c, 2)?;
    let kind = c.arg(vm, 0);
    let kind = vm.to_string(kind)?;
    let kind = vm.to_key(Value::string(kind))?;
    let callback = c.arg(vm, 1);
    if callback.is_nullish() {
        return Ok(None);
    }
    if !callback.is_object() {
        return Err(vm.type_error("The listener is not an object."));
    }
    Ok(Some((kind, callback)))
}
fn capture_of(vm: &mut Vm, options: Value) -> Res<bool> {
    if options.is_object() {
        return conv::member_bool(vm, options, "capture", false);
    }
    Ok(vm.truthy(options))
}
/// Movements are only followed once somebody wants to hear of them.
pub fn heard(vm: &mut Vm, kind: Atom) {
    let text = vm.heap.atoms.text(kind);
    if text.starts_with(['a', 't', 'w']) {
        let text = text.to_string();
        crate::css::motion::listened(vm, &text);
    } else if text.ends_with("Event") {
        let text = text.to_string();
        crate::svg::moves::listened(vm, &text);
    } else if text.starts_with("pagereveal") {
        crate::frame::reveal::heard(vm);
    }
}
fn add_listener(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (target, o) = this_target(vm, c)?;
    let args = listener_args(vm, c)?;
    let options = c.arg(vm, 2);
    let capture = capture_of(vm, options)?;
    let (mut once, mut passive, mut signal) = (false, None, None);
    if options.is_object() {
        once = conv::member_bool(vm, options, "once", false)?;
        passive = conv::member(vm, options, "passive")?.map(|v| vm.truthy(v));
        signal = conv::member(vm, options, "signal")?;
    }
    if let Some(s) = signal {
        if crate::abort::is_aborted(vm, s)? {
            return Ok(Value::UNDEFINED);
        }
    }
    let Some((kind, callback)) = args else {
        return Ok(Value::UNDEFINED);
    };
    let passive = passive.or_else(|| default_passive(vm, target, kind));
    heard(vm, kind);
    let list = page(vm).listeners.entry(o).or_default();
    if list
        .iter()
        .any(|l| !l.handler && l.kind == kind && l.callback == callback && l.capture == capture)
    {
        return Ok(Value::UNDEFINED);
    }
    let removed = add(vm, o, kind, callback, (capture, passive, once));
    if let Some(s) = signal {
        crate::abort::on_abort(vm, s, crate::abort::Then::Unlisten(o, removed));
    }
    Ok(Value::UNDEFINED)
}
/// Puts a listener at the end of the list. Gives what is set when it goes.
fn add(
    vm: &mut Vm,
    o: Obj,
    kind: Atom,
    callback: Value,
    (capture, passive, once): (bool, Option<bool>, bool),
) -> Rc<Cell<bool>> {
    let removed = Rc::new(Cell::new(false));
    let from = windows::caller(vm);
    page(vm).charge(crate::budget::LISTENER);
    let list = page(vm).listeners.entry(o).or_default();
    list.push(Listener {
        kind,
        callback,
        capture,
        passive,
        once,
        removed: removed.clone(),
        handler: false,
        from,
    });
    removed
}
/// Has a function of our own hear of events until a signal aborts.
pub fn listen_until(
    vm: &mut Vm,
    o: Obj,
    kind: Atom,
    callback: Value,
    (capture, passive): (bool, Option<bool>),
    signal: Value,
) {
    let Some(target) = Target::of(vm, o.into()) else {
        return;
    };
    let passive = passive.or_else(|| default_passive(vm, target, kind));
    heard(vm, kind);
    let removed = add(vm, o, kind, callback, (capture, passive, false));
    crate::abort::on_abort(vm, signal, crate::abort::Then::Unlisten(o, removed));
}
/// The events of one kind as an `Observable`, which belongs to the window that
/// the target is of.
fn when(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, o) = this_target(vm, c)?;
    vm.root(o.into());
    crate::idl::need(vm, c, 1)?;
    let of = vm.realm_of(o);
    let kind = c.arg(vm, 0);
    let kind = vm.to_string(kind)?;
    let kind = vm.to_key(Value::string(kind))?;
    let options = c.arg(vm, 1);
    let capture = conv::member_bool(vm, options, "capture", false)?;
    let passive = conv::member(vm, options, "passive")?.map(|v| vm.truthy(v));
    Ok(vm.in_realm(of, |vm| {
        crate::observable::of_events(vm, o, kind, capture, passive).into()
    }))
}
/// Scrolling should not wait for a script, so what a finger does to the whole
/// page cannot be canceled unless the script asks for it.
fn default_passive(vm: &mut Vm, target: Target, kind: Atom) -> Option<bool> {
    let name = vm.heap.atoms.text(kind);
    if !matches!(&*name, "touchstart" | "touchmove" | "wheel" | "mousewheel") {
        return None;
    }
    if let Target::Obj(o) = target {
        return windows::is_global(vm, o).then_some(true);
    }
    let p = page(vm);
    let doc = p.doc();
    let whole = match target {
        Target::Obj(_) => false,
        Target::Node(n) => {
            n == doc || Some(n) == p.dom.document_element(doc) || Some(n) == p.dom.body(doc)
        }
    };
    whole.then_some(true)
}
fn remove_listener(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, o) = this_target(vm, c)?;
    let args = listener_args(vm, c)?;
    let options = c.arg(vm, 2);
    let capture = capture_of(vm, options)?;
    if let Some((kind, callback)) = args {
        forget(vm, o, |l| {
            !l.handler && l.kind == kind && l.callback == callback && l.capture == capture
        });
    }
    Ok(Value::UNDEFINED)
}
/// Whether anything in the page listens for events of a kind.
pub fn is_awaited(vm: &mut Vm, kind: &str) -> bool {
    let kind = vm.intern(kind);
    let mut all = page(vm).listeners.values().flatten();
    all.any(|l| l.kind == kind)
}
/// Whether anything takes events of a kind on their way to where they happen.
pub fn is_taken_before(vm: &mut Vm, kind: &str) -> bool {
    let kind = vm.intern(kind);
    let mut all = page(vm).listeners.values().flatten();
    all.any(|l| l.capture && l.kind == kind)
}
/// Takes away the listeners of an object that `gone` picks.
pub fn forget(vm: &mut Vm, o: Obj, gone: impl Fn(&Listener) -> bool) {
    if let Some(list) = page(vm).listeners.get_mut(&o) {
        list.retain(|l| {
            let keep = !gone(l);
            if !keep {
                l.removed.set(true);
            }
            keep
        });
        if list.is_empty() {
            page(vm).listeners.remove(&o);
        }
    }
}

fn dispatch_event(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (target, _) = this_target(vm, c)?;
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let Some(e) = vm.host_data_mut::<Event>(v) else {
        return Err(vm.type_error("The argument is not of type 'Event'."));
    };
    if e.dispatching || !e.ready {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "The event is already being dispatched, or has no type yet.",
        ));
    }
    e.trusted = false;
    let o = v.as_object().expect("it holds an event");
    dispatch(vm, target, o).map(Value::bool)
}

// ---- The journey ----

/// The node that is told of an event just now, for what looks different to
/// each of them.
pub fn listener(vm: &mut Vm) -> Option<NodeId> {
    let events = &page(vm).events;
    let (inside, now) = (events.inside, events.now);
    inside.or_else(|| {
        let current = vm.host_data::<Event>(now)?.current;
        conv::as_node(vm, current)
    })
}
/// What a node looks like from inside another tree: itself, or the host of the
/// shadow tree that hides it.
pub fn retarget(dom: &Dom, mut a: Target, b: Option<NodeId>) -> Target {
    loop {
        let Target::Node(n) = a else { return a };
        let root = dom.root(n);
        let Some(shadow) = dom.shadow(root) else {
            return a;
        };
        if let Some(b) = b {
            if holds_shadowed(dom, root, b) {
                return a;
            }
        }
        a = Target::Node(shadow.host);
    }
}
fn holds_shadowed(dom: &Dom, outer: NodeId, inner: NodeId) -> bool {
    std::iter::successors(Some(inner), |&n| dom.composed_parent(n)).any(|n| n == outer)
}

/// The trees around a step of a journey, the outermost first, by their roots:
/// what is in the last one, which is in a host in the one before, and so on. They
/// are kept from step to step, as looking for them at each of many steps would
/// take long.
struct Trees {
    roots: Vec<NodeId>,
    /// The same for the related target, with how that looks from each.
    related: Vec<(NodeId, NodeId)>,
    /// How many of the trees are around both.
    shared: usize,
}
impl Trees {
    /// The roots around a node with the node or host in each.
    fn around(dom: &Dom, n: NodeId) -> Vec<(NodeId, NodeId)> {
        let mut all = Vec::new();
        let mut at = Some(n);
        while let Some(n) = at {
            let root = dom.root(n);
            all.push((root, n));
            at = dom.shadow(root).map(|s| s.host);
        }
        all.reverse();
        all
    }
    fn new(dom: &Dom, at: Option<NodeId>, related: Option<Target>) -> Trees {
        let of = |n: Option<NodeId>| n.map(|n| Trees::around(dom, n)).unwrap_or_default();
        let roots: Vec<NodeId> = of(at).into_iter().map(|r| r.0).collect();
        let related = of(related.and_then(Target::node));
        let both = roots.iter().zip(&related);
        let shared = both.take_while(|(a, b)| **a == b.0).count();
        Trees {
            roots,
            related,
            shared,
        }
    }
    /// How it looks from outside of all trees.
    fn outermost(&self, related: Target) -> Target {
        let seen = self.related.first();
        seen.map_or(related, |r| Target::Node(r.1))
    }
    /// How the related target looks from here, given what it is.
    fn looks(&self, related: Target) -> Target {
        let seen = self.related.get(self.shared.saturating_sub(1));
        seen.map_or(related, |r| Target::Node(r.1))
    }
    /// The node that is next after another, which was the last one.
    fn parent(&mut self, dom: &Dom, n: NodeId) -> Option<NodeId> {
        if let Some(host) = dom.shadow(n).map(|s| s.host) {
            self.roots.pop();
            self.shared = self.shared.min(self.roots.len());
            return Some(host);
        }
        let up = dom.parent(n)?;
        let Some(slot) = dom.assigned_slot(n) else {
            return Some(up);
        };
        let level = self.roots.len();
        self.roots.extend(dom.element(up).and_then(|e| e.shadow));
        let both = self.roots.get(level).zip(self.related.get(level));
        if self.shared == level && both.is_some_and(|(a, b)| *a == b.0) {
            self.shared += 1;
        }
        Some(slot)
    }
    /// Whether what is here is in a shadow tree, and whether that is a closed one.
    fn is_in_shadow(&self, dom: &Dom) -> (bool, bool) {
        let shadow = self.roots.last().and_then(|&r| dom.shadow(r));
        (shadow.is_some(), shadow.is_some_and(|s| !s.open))
    }
}

/// The button that a `command`, a `toggle` or a `submit` comes from.
fn button_behind(vm: &mut Vm, e: Obj) -> Option<NodeId> {
    let event = data(vm, e);
    let is = |i: &'static Interface| std::ptr::eq(event.interface, i);
    let name = if is(&COMMAND_EVENT) || is(&TOGGLE_EVENT) {
        "source"
    } else if is(&SUBMIT_EVENT) {
        "submitter"
    } else {
        return None;
    };
    let fields = event.fields.clone();
    let atoms = &vm.heap.atoms;
    let source = fields.iter().find(|f| atoms.is_named(f.0, name))?;
    conv::as_node(vm, source.1)
}
fn build_path(vm: &mut Vm, target: Target, e: Obj) -> Vec<Step> {
    let event = data(vm, e);
    let (related, composed, kind) = (event.related, event.composed, event.kind);
    let load = vm.heap.atoms.is_named(kind, "load");
    let source = button_behind(vm, e);
    let around = match target {
        Target::Obj(o) => crate::idb::around(vm, o),
        Target::Node(_) => Vec::new(),
    };
    let p = &*page(vm);
    let dom = &p.dom;
    let mut path = Vec::new();
    let mut trees = Trees::new(dom, target.node(), related);
    let rel = related.map(|r| trees.looks(r));
    if Some(target) == rel && related != Some(target) {
        return path;
    }
    let step = |at: Target, shown: Option<Target>, rel: Option<Target>, trees: &Trees| Step {
        at,
        target: shown,
        shown,
        related: rel,
        closed_root: at
            .node()
            .and_then(|n| dom.shadow(n))
            .is_some_and(|s| !s.open),
        closed_slot: false,
        in_shadow: at.node().is_some() && trees.is_in_shadow(dom).0,
    };
    path.push(step(target, Some(target), rel, &trees));
    for o in around {
        path.push(step(Target::Obj(o), None, None, &trees));
    }
    let first = trees.roots.last().copied();
    // In how many trees the last target is.
    let mut level = trees.roots.len();
    let mut at = target.node();
    while let Some(n) = at {
        if let Data::Document(_) = dom.node(n).data {
            if let Some(w) = p.window_showing(n).filter(|_| !load) {
                let rel = related.map(|r| trees.outermost(r));
                path.push(step(Target::Obj(w), None, rel, &trees));
            }
            break;
        }
        if !composed && Some(n) == first {
            break;
        }
        let trees_before = trees.roots.len();
        at = trees.parent(dom, n);
        let Some(next) = at.map(Target::Node) else {
            break;
        };
        let rel = related.map(|r| trees.looks(r));
        let is_inside = trees.roots.len() >= level;
        if !is_inside {
            // Neither of these leaves a tree if from outside it would look
            // like one that an element gives itself.
            let own = source.map(|s| retarget(dom, Target::Node(s), next.node()));
            if Some(next) == rel || Some(next) == own {
                break;
            }
            level = trees.roots.len();
        }
        let mut s = step(next, (!is_inside).then_some(next), rel, &trees);
        s.closed_slot = trees.roots.len() > trees_before && trees.is_in_shadow(dom).1;
        path.push(s);
    }
    path
}

/// Sends an event on its way. False when a listener canceled it.
pub fn dispatch(vm: &mut Vm, target: Target, e: Obj) -> Res<bool> {
    dispatch_shown(vm, target, target, e)
}
/// The same, with `event.target` being something else: `load` goes to the
/// window but says it is about the document.
pub fn dispatch_shown(vm: &mut Vm, target: Target, shown: Target, e: Obj) -> Res<bool> {
    let ours = crate::rest::takes(vm);
    vm.root(e.into());
    data(vm, e).dispatching = true;
    let mut path = build_path(vm, target, e);
    if let Some(s) = path.first_mut() {
        s.target = Some(shown);
    }
    if let Some(n) = shown.node() {
        let all = used_parts(vm, n, e);
        let count = all.len();
        let related = path.first().and_then(|s| s.related);
        let step = |(i, k): (usize, NodeId)| Step {
            at: Target::Node(k),
            target: (i == 0).then_some(Target::Node(k)),
            shown: None,
            related,
            // A use instance has no separate shadow root on this path.
            // Its outermost part closes the tree for listeners outside.
            closed_root: i + 1 == count,
            closed_slot: false,
            in_shadow: true,
        };
        path.splice(0..0, all.into_iter().enumerate().map(step));
    }
    let mut last = None;
    for s in &mut path {
        last = s.target.or(last);
        s.shown = last;
    }
    let keep = page(vm).held.len();
    let nodes: Vec<NodeId> = path.iter().filter_map(|s| s.at.node()).collect();
    page(vm).held.extend_from_slice(&nodes);
    crate::svg::moves::happened(vm, e, &nodes);
    let j = begin(vm, target, e, path, keep);
    travel(vm, ours, j)
}
/// What a pointer is on where a drawing uses a part of itself again. That part
/// hears of it first, as if it stood there, and then the element that uses it.
fn used_parts(vm: &mut Vm, n: NodeId, e: Obj) -> Vec<NodeId> {
    let dom = &page(vm).dom;
    let is_use = |e: &kobo_dom::Element| e.name.ns == ns!(svg) && &*e.name.local == "use";
    if !dom.element(n).is_some_and(is_use) {
        return Vec::new();
    }
    let event = data(vm, e);
    if !event.trusted || event.click_without_position || !event.is(&MOUSE_EVENT) {
        return Vec::new();
    }
    let mut at = [0.0; 2];
    for (at, name) in at.iter_mut().zip(["clientX", "clientY"]) {
        let name = vm.intern(name);
        let field = data(vm, e).fields.iter().find(|f| f.0 == name);
        let Some(x) = field.and_then(|f| f.1.as_num()) else {
            return Vec::new();
        };
        *at = x;
    }
    crate::svg::hit::used_at(vm, n, (at[0], at[1]))
}
/// How far an event is on its way.
struct Journey {
    e: Obj,
    /// The place it comes to next, on its way in and then on its way out.
    next: usize,
    out: bool,
    /// What it does in the end if nobody minds, and what that has changed
    /// already.
    activation: Option<NodeId>,
    before: crate::html::Before,
    /// Scripts are not to see afterwards what it was about.
    clear: bool,
    /// How many nodes were held before.
    keep: usize,
    /// For an event of a person, as the page may ask how long it takes.
    seen: Option<crate::performance::Seen>,
}
fn begin(vm: &mut Vm, target: Target, e: Obj, path: Vec<Step>, keep: usize) -> Journey {
    let is_click = {
        let event = data(vm, e);
        let (kind, mouse) = (event.kind, event.is(&MOUSE_EVENT));
        mouse && vm.heap.atoms.is_named(kind, "click")
    };
    let mut activation = None;
    // A click on a mark of a link goes where the mark leads.
    let is_own = data(vm, e).trusted && crate::boxes::markers::is_pressed(page(vm));
    if is_click && !is_own {
        let bubbles = data(vm, e).bubbles;
        let p = page(vm);
        let mut all = path
            .iter()
            .filter(|s| bubbles || s.target.is_some())
            .filter_map(|s| s.at.node())
            .filter(|&n| crate::html::can_activate(p, n));
        activation = all.next();
        // Pages put buttons without a form in their links, to have links that
        // look like buttons. Those leave the tap to the link.
        if activation.is_some_and(|n| crate::forms::is_idle(p, n)) {
            let link = all.next().filter(|&n| crate::ui::is_link(p, n));
            activation = link.or(activation);
        }
    }
    // Hidden from scripts afterwards when the last target was in a shadow tree.
    let clear = path
        .iter()
        .rev()
        .find(|s| s.target.is_some())
        .is_some_and(|s| {
            let dom = &page(vm).dom;
            [s.target, s.related]
                .into_iter()
                .flatten()
                .filter_map(Target::node)
                .any(|n| dom.shadow(dom.root(n)).is_some())
        });
    let before = match activation {
        Some(n) => crate::html::before_activation(vm, n),
        None => None,
    };
    let next = path.len();
    data(vm, e).path = path;
    let seen = crate::performance::begins(vm, e);
    if next == 0 {
        // Nobody gets to see it, but the script that sent it does.
        let v = target.value(vm);
        data(vm, e).target = v;
        data(vm, e).shown = Some(target);
    }
    Journey {
        e,
        next,
        out: false,
        activation,
        before,
        clear,
        keep,
        seen,
    }
}
/// Brings an event to all who are to hear of it, and then to its end.
fn travel(vm: &mut Vm, ours: bool, mut j: Journey) -> Res<bool> {
    let e = j.e;
    let mut done = Ok(());
    while let Some((i, capturing)) = next_place(vm, &mut j) {
        let mark = vm.mark();
        done = crate::rest::opened(vm, ours, |vm| invoke(vm, e, i, capturing));
        if vm.is_parked() {
            let before = j.before.unwrap_or_default();
            crate::rest::later(vm, &[e.into(), before], move |vm, done, _| {
                let ours = crate::rest::takes(vm);
                let r = match done {
                    Ok(_) => travel(vm, ours, j),
                    Err(t) => arrive(vm, j, Err(t)),
                };
                r.map(Value::bool)
            });
            return done.map(|()| false);
        }
        if done.is_err() {
            break;
        }
        // Everything in a deep page may be told by an event of its own, which
        // comes by all around it.
        vm.release(mark);
    }
    arrive(vm, j, done)
}
/// Where it goes next, and whether that is on its way in.
fn next_place(vm: &mut Vm, j: &mut Journey) -> Option<(usize, bool)> {
    let e = j.e;
    if !j.out {
        if let Some(i) = j.next.checked_sub(1) {
            j.next = i;
            let at_target = data(vm, e).path[i].target.is_some();
            data(vm, e).phase = if at_target { 2 } else { 1 };
            return Some((i, true));
        }
        j.out = true;
    }
    loop {
        let i = j.next;
        let at_target = data(vm, e).path.get(i)?.target.is_some();
        j.next += 1;
        if !at_target && !data(vm, e).bubbles {
            continue;
        }
        data(vm, e).phase = if at_target { 2 } else { 3 };
        if !at_target && is_of_inner_form(vm, e, i) {
            return None;
        }
        return Some((i, false));
    }
}
/// The end of its way: it is as it was before, and does what it is for.
fn arrive(vm: &mut Vm, j: Journey, done: Res<()>) -> Res<bool> {
    let event = data(vm, j.e);
    event.phase = 0;
    event.current = Value::NULL;
    event.here = None;
    // Its object may live on for a while, and in a deep page this is large.
    event.path = Vec::new();
    event.dispatching = false;
    event.stopped = false;
    event.stopped_now = false;
    if j.clear {
        event.target = Value::NULL;
        event.shown = None;
        event.related = None;
    }
    let (canceled, target) = (event.canceled, event.target);
    if let Some(s) = j.seen {
        crate::performance::ends(vm, j.e, s, target);
    }
    let act = |vm: &mut Vm| {
        done?;
        if let Some(n) = j.activation {
            if canceled {
                crate::html::undo_activation(vm, n, j.before);
            } else {
                crate::html::activate(vm, n, j.e)?;
            }
        }
        Ok(!canceled)
    };
    let out = act(vm);
    page(vm).held.truncate(j.keep);
    out
}

/// A form that scripts put into another keeps its own `submit` and `reset`:
/// the outer one was not sent, though its listener would take it for that.
fn is_of_inner_form(vm: &mut Vm, e: Obj, i: usize) -> bool {
    let event = data(vm, e);
    let (kind, at) = (event.kind, event.path[i].at.node());
    let Some(n) = at.filter(|_| event.trusted) else {
        return false;
    };
    page(vm).dom.is_html(n, &local_name!("form"))
        && matches!(&*vm.heap.atoms.text(kind), "submit" | "reset")
}

fn invoke(vm: &mut Vm, e: Obj, i: usize, capturing: bool) -> Res<()> {
    let ours = crate::rest::takes(vm);
    let (shown, related, at, in_shadow) = {
        let ev = data(vm, e);
        let s = &ev.path[i];
        (s.shown, s.related, s.at, s.in_shadow)
    };
    data(vm, e).shown = shown;
    let shown = match shown {
        Some(t) => t.value(vm),
        None => Value::NULL,
    };
    let ev = data(vm, e);
    ev.target = shown;
    ev.related = related;
    if ev.stopped {
        return Ok(());
    }
    ev.here = Some(at);
    let kind = ev.kind;
    let trusted = ev.trusted;
    let Some(o) = at.object(page(vm)) else {
        data(vm, e).current = Value::NULL;
        return Ok(());
    };
    let hears = page(vm).listeners.get(&o);
    if hears.is_some_and(|l| l.iter().any(|l| l.kind == kind && l.capture == capturing)) {
        let heard = |vm: &mut Vm| run_listeners(vm, e, o, kind, capturing, in_shadow);
        return crate::rest::opened(vm, ours, heard);
    }
    if !trusted {
        return Ok(());
    }
    // Old names that some pages still listen for.
    const OLD: [(&str, &str); 7] = [
        ("animationend", "webkitAnimationEnd"),
        ("animationiteration", "webkitAnimationIteration"),
        ("animationstart", "webkitAnimationStart"),
        ("fullscreenchange", "webkitfullscreenchange"),
        ("fullscreenerror", "webkitfullscreenerror"),
        ("transitionend", "webkitTransitionEnd"),
        ("wheel", "mousewheel"),
    ];
    let atoms = &vm.heap.atoms;
    let Some((_, old)) = OLD.iter().find(|x| atoms.is_named(kind, x.0)) else {
        return Ok(());
    };
    let old = vm.intern(old);
    data(vm, e).kind = old;
    let heard = |vm: &mut Vm| nothing(run_listeners(vm, e, o, old, capturing, in_shadow));
    let r = then(vm, ours, &[e.into()], heard, move |vm, r, _| {
        data(vm, e).kind = kind;
        r
    });
    r.map(|_| ())
}

/// A listener that is about to hear of an event.
struct Ready {
    callback: Value,
    passive: bool,
    once: bool,
    removed: Rc<Cell<bool>>,
    handler: bool,
    from: kobo_js::RealmId,
}
fn run_listeners(
    vm: &mut Vm,
    e: Obj,
    o: Obj,
    kind: Atom,
    capturing: bool,
    in_shadow: bool,
) -> Res<()> {
    let ours = crate::rest::takes(vm);
    let Some(list) = page(vm).listeners.get(&o) else {
        return Ok(());
    };
    let ready: Vec<Ready> = list
        .iter()
        .filter(|l| l.kind == kind && l.capture == capturing)
        .map(|l| Ready {
            callback: l.callback,
            passive: l.passive.unwrap_or(false),
            once: l.once,
            removed: l.removed.clone(),
            handler: l.handler,
            from: l.from,
        })
        .collect();
    vm.root(o.into());
    for l in &ready {
        vm.root(l.callback);
    }
    tell(vm, ours, e, o, ready.into_iter(), in_shadow)
}
/// Whether the window that something belongs to is still shown. What is in a
/// page that has gone hears of nothing any more.
fn is_on(vm: &mut Vm, o: Obj) -> bool {
    let doc = conv::as_node(vm, o.into()).map(|n| page(vm).dom.node(n).doc);
    // What was adopted into the document of a frame went away with that frame,
    // and then there may be no other window left.
    let of_main = doc.is_none_or(|d| d == page(vm).main_doc());
    if of_main && !crate::frame::has_windows(page(vm)) && vm.realm_of(o) == windows::MAIN {
        return true;
    }
    let of = doc.and_then(|d| page(vm).wrapper(d)).unwrap_or(o);
    let r = vm.realm_of(of);
    crate::frame::is_live(page(vm), r)
}
/// Whether the window that a listener was written in is still shown. The script
/// of a page that has gone runs no more, whatever it listens to.
fn runs_still(vm: &mut Vm, callback: Value) -> bool {
    let Some(f) = callback.as_object().filter(|_| callback.is_object()) else {
        return true;
    };
    let r = vm.function_realm(f).unwrap_or(vm.realm_of(f));
    r == windows::MAIN || crate::frame::is_live(page(vm), r)
}
fn tell(
    vm: &mut Vm,
    ours: bool,
    e: Obj,
    o: Obj,
    mut ready: std::vec::IntoIter<Ready>,
    in_shadow: bool,
) -> Res<()> {
    let kind = data(vm, e).kind;
    while let Some(l) = ready.next() {
        if l.removed.get() {
            continue;
        }
        if !is_on(vm, o) {
            break;
        }
        if !runs_still(vm, l.callback) {
            continue;
        }
        if l.once {
            let gone = l.removed.clone();
            forget(vm, o, |x| Rc::ptr_eq(&x.removed, &gone));
        }
        let first = crate::performance::script_hears(vm, o, kind);
        // Promises settle between listeners unless a script sent the event.
        let heard = then(
            vm,
            ours,
            &[],
            |vm| tell_one(vm, e, o, l, in_shadow),
            move |vm, r, _| {
                r?;
                if in_shadow {
                    return nothing(crate::script::checkpoint(vm));
                }
                // It is still the event of the window for them.
                let old = std::mem::replace(&mut page(vm).events.now, e.into());
                vm.root(old);
                let done = nothing(crate::script::checkpoint(vm));
                page(vm).events.now = old;
                done
            },
        );
        crate::performance::script_ends(vm, first);
        if vm.is_parked() {
            let mut kept = vec![e.into(), o.into()];
            kept.extend(ready.as_slice().iter().map(|l| l.callback));
            crate::rest::later(vm, &kept, move |vm, r, _| {
                let ours = crate::rest::takes(vm);
                r?;
                if data(vm, e).stopped_now {
                    return Ok(Value::UNDEFINED);
                }
                nothing(tell(vm, ours, e, o, ready, in_shadow))
            });
            return heard.map(|_| ());
        }
        heard?;
        if data(vm, e).stopped_now {
            break;
        }
    }
    Ok(())
}
fn tell_one(vm: &mut Vm, e: Obj, o: Obj, l: Ready, in_shadow: bool) -> Res<Value> {
    let ours = crate::rest::takes(vm);
    let shown = windows::shown(vm, o);
    let ev = data(vm, e);
    ev.current = shown;
    ev.passive = l.passive;
    // The window that the listener is from has the event as its own, and
    // hears of what goes wrong.
    let of = match l.callback.as_object().filter(|_| l.callback.is_object()) {
        Some(f) => vm.function_realm(f).unwrap_or(vm.realm_of(f)),
        None => vm.realm_of(o),
    };
    vm.in_realm(of, |vm| {
        let old = page(vm).events.now;
        vm.root(old);
        let deep = conv::as_node(vm, shown).filter(|_| in_shadow);
        let outer = std::mem::replace(&mut page(vm).events.inside, deep);
        if !in_shadow {
            page(vm).events.now = e.into();
        }
        let run = |vm: &mut Vm| {
            let ours = crate::rest::takes(vm);
            windows::called_for(vm, l.from, |vm| {
                crate::rest::opened(vm, ours, |vm| match l.handler {
                    true => crate::handler::call(vm, o, l.callback, e),
                    false => call_listener(vm, l.callback, shown, e),
                })
            })
        };
        then(vm, ours, &[old, e.into()], run, move |vm, r, kept| {
            // It is still the event of the window for whoever hears of the
            // error.
            let r = match r {
                Err(t) if !t.is_stopped() => {
                    data(vm, e).threw = true;
                    nothing(crate::rest::closed(vm, |vm| {
                        crate::script::report(vm, t.value())
                    }))
                }
                r => r,
            };
            page(vm).events.now = kept[0];
            page(vm).events.inside = outer;
            data(vm, e).passive = false;
            r
        })
    })
}
fn call_listener(vm: &mut Vm, callback: Value, this: Value, e: Obj) -> Res<Value> {
    let ours = crate::rest::takes(vm);
    if vm.is_callable(callback) {
        return script(vm, ours, |vm| vm.call(callback, this, &[e.into()]));
    }
    let key = page(vm).events.on;
    let f = vm.get_v(callback, key)?;
    if !vm.is_callable(f) {
        return Err(vm.type_error("The listener has no handleEvent method."));
    }
    script(vm, ours, |vm| vm.call(f, callback, &[e.into()]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LivePage, Options};

    #[test]
    fn an_event_of_any_type_is_heard_however_it_was_made() {
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", Options::default(), net);
        p.read("<body><p id=at on7='on++' onload='on++'>x");
        p.end();
        let script = "
            const types = [7, '7', 0, -0, 2147483647, 2147483648, 4294967295, 1e21, -1, 1.5, NaN, '',
                ' ', 'x'.repeat(100000), '\\ud800', '__proto__', null, undefined, 7n, [], {}];
            const old = (kind, type) => {
                const e = document.createEvent(kind);
                e['init' + kind](type, true, true);
                return e;
            };
            const makes = [
                type => new Event(type, { bubbles: true }),
                type => new CustomEvent(type, { bubbles: true, detail: type }),
                type => new MouseEvent(type, { bubbles: true, composed: true }),
                type => new KeyboardEvent(type, { bubbles: true }),
                type => new PointerEvent(type, { bubbles: true }),
                type => old('Event', type),
                type => old('CustomEvent', type),
                type => old('MouseEvent', type),
                type => old('UIEvent', type),
            ];
            var on = 0;
            const wrong = [];
            const note = (why, i, k) => wrong.push(why + ' ' + String(types[i]).slice(0, 9) + ' by ' + k);
            types.forEach((type, i) => makes.forEach((make, k) => {
                for (const target of [at, at.firstChild, document, window]) {
                    let heard = 0;
                    const hear = e => { heard += e.type === String(type) };
                    const object = { handleEvent: hear };
                    addEventListener(type, hear, true);
                    addEventListener(type, object, { once: true });
                    target.dispatchEvent(make(type));
                    if (heard != 2) note(heard + ' heard', i, k);
                    removeEventListener(type, hear, true);
                    target.dispatchEvent(make(type));
                    if (heard != 2) note('heard later', i, k);
                }
                const alone = new EventTarget;
                let heard = 0;
                alone.addEventListener(type, () => heard++);
                alone.dispatchEvent(make(type));
                if (heard != 1) note('not heard alone', i, k);
            }));
            // A symbol is no text, so it is refused and nothing else.
            const s = Symbol('click');
            for (const f of [() => makes[0](s), () => makes[1](s), () => makes[5](s), () => makes[6](s),
                () => addEventListener(s, () => 1), () => removeEventListener(s, () => 1)]) {
                try { f(); wrong.push('took a symbol'); } catch (e) { if (!(e instanceof TypeError)) wrong.push(e) }
            }
            // Handlers are there for the names that have one.
            at.on7 = () => on += 100;
            at.dispatchEvent(new Event('load'));
            at.onclick = () => on += 10;
            at.dispatchEvent(new Event('click'));
            wrong.join() + ' ' + on";
        assert_eq!(p.eval(script).expect("it runs"), " 11");
    }

    #[test]
    fn a_function_of_the_page_may_have_the_name_of_the_attribute_that_calls_it() {
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", Options::default(), net);
        p.read("<script>function onload() { window.told = 1 }</script><body onload='onload()'>x");
        p.end();
        p.run(std::time::Duration::from_millis(100));
        assert_eq!(p.eval("String(window.told)").expect("it runs"), "1");
    }

    #[test]
    fn an_event_that_is_over_does_not_hold_all_it_went_through() {
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", Options::default(), net);
        p.read(&"<div>".repeat(300));
        p.end();
        let doc = page(&mut p.vm).main_doc();
        let last = page(&mut p.vm).dom.descendants(doc).last();
        let e = trusted(&mut p.vm, &EVENT, "a", QUIET, &[]);
        let before = p.vm.mark();
        let sent = dispatch(&mut p.vm, Target::Node(last.expect("it is deep")), e);
        assert!(sent.is_ok());
        assert!(p.vm.mark() < before + 9, "no value of each place is kept");
        assert_eq!(data(&mut p.vm, e).path.capacity(), 0);
    }
}
