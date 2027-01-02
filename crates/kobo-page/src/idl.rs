//! What an interface looks like to a script, as tables.
//!
//! A standard describes an interface by its parent, attributes, methods and
//! constants, and the rules of Web IDL turn that into properties. The tables
//! are the description and [`install`] is the rules, so they are applied the
//! same way everywhere.

use crate::across::Open;
use crate::page::page;
use kobo_js::atom::{sym, Atom};
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::vm::NativeFn;
use kobo_js::{Call, Obj, Res, Value, Vm};

pub struct Interface {
    pub name: &'static str,
    pub parent: Option<&'static Interface>,
    /// How many arguments the constructor needs, and the constructor. Without
    /// one, `new` throws "Illegal constructor".
    pub make: Option<(u8, NativeFn)>,
    pub attrs: &'static [Attr],
    pub methods: &'static [Method],
    pub consts: &'static [(&'static str, u32)],
    pub statics: &'static [Method],
    /// Anything the tables cannot say, given the prototype and constructor.
    pub setup: Option<fn(&mut Vm, &'static Interface, Obj, Obj)>,
    /// The same for what is about the prototype alone, which can wait until
    /// something looks at that.
    pub later: Option<fn(&mut Vm, &'static Interface, Obj)>,
}
/// For `..INTERFACE` at the end of a table.
pub const INTERFACE: Interface = Interface {
    name: "",
    parent: None,
    make: None,
    attrs: &[],
    methods: &[],
    consts: &[],
    statics: &[],
    setup: None,
    later: None,
};

#[derive(Clone, Copy)]
pub struct Attr {
    pub name: &'static str,
    pub get: NativeFn,
    pub set: Option<NativeFn>,
    /// What both find in [`Call::data`].
    pub data: u32,
    pub unscopable: bool,
}
pub const fn ro(name: &'static str, get: NativeFn) -> Attr {
    Attr {
        name,
        get,
        set: None,
        data: 0,
        unscopable: false,
    }
}
pub const fn rw(name: &'static str, get: NativeFn, set: NativeFn) -> Attr {
    Attr {
        name,
        get,
        set: Some(set),
        data: 0,
        unscopable: false,
    }
}
impl Attr {
    pub const fn with(self, data: u32) -> Attr {
        Attr { data, ..self }
    }
    /// `[Replaceable]`: writing to it puts a plain property in its place.
    pub const fn replaceable(self) -> Attr {
        Attr {
            set: Some(replace),
            ..self
        }
    }
    pub const fn unscopable(self) -> Attr {
        Attr {
            unscopable: true,
            ..self
        }
    }
}

#[derive(Clone, Copy)]
pub struct Method {
    pub name: &'static str,
    /// Arguments that must be given. Fewer throw a TypeError before `run`.
    pub needs: u8,
    pub run: NativeFn,
    pub data: u32,
    pub unscopable: bool,
}
pub const fn op(name: &'static str, needs: u8, run: NativeFn) -> Method {
    Method {
        name,
        needs,
        run,
        data: 0,
        unscopable: false,
    }
}
impl Method {
    pub const fn with(self, data: u32) -> Method {
        Method { data, ..self }
    }
    pub const fn unscopable(self) -> Method {
        Method {
            unscopable: true,
            ..self
        }
    }
}

fn replace(vm: &mut Vm, c: &Call) -> Res<Value> {
    // The setter is called "set" and the attribute's name.
    let v = vm.get(c.func, Atom::NAME)?;
    let name = vm.to_text(v)?;
    let key = vm.intern(name.trim_start_matches("set "));
    let on = c.this.as_object().unwrap_or(vm.global);
    let v = c.arg(vm, 0);
    vm.create_data_or_throw(on, key, v)?;
    Ok(Value::UNDEFINED)
}
fn illegal(vm: &mut Vm, _: &Call) -> Res<Value> {
    Err(vm.type_error("Illegal constructor"))
}

/// Makes the prototype and constructor of an interface, its parent's first, and
/// puts the constructor on the global object. Asking again does nothing.
pub fn install(vm: &mut Vm, i: &'static Interface) -> Obj {
    if let Some(proto) = page(vm).proto(i) {
        return proto;
    }
    let parent = match i.parent {
        Some(p) => install(vm, p),
        None => vm.intr.object_proto,
    };
    let proto = vm.new_unfilled(parent);
    let (needs, make) = i.make.unwrap_or((0, illegal));
    // Some are not on the global object but on one that is there.
    let name = i.name.rsplit('.').next().unwrap_or(i.name);
    let ctor = vm.new_class(name, needs, make, Obj::NONE);
    vm.put_new(ctor, Atom::PROTOTYPE, proto.into(), 0);
    if let Some(p) = i.parent {
        let parent = page(vm).ctor(p);
        let _ = vm.set_proto(ctor, Some(parent));
    }
    for &(name, n) in i.consts {
        vm.def_value(ctor, name, Value::from_u32(n), attr::E);
    }
    members(vm, ctor, &[], i.statics);
    page(vm).add_interface(i, proto, ctor);
    let wait = Unfilled {
        interface: i,
        ctor,
        more: Vec::new(),
    };
    page(vm).unfilled.insert(proto, wait);
    let global = vm.global;
    if name == i.name && crate::workers::shows(vm, i.name) {
        vm.def_value(global, i.name, ctor.into(), attr::HIDDEN);
    }
    if let Some(setup) = i.setup {
        vm.write_lazy(proto);
        setup(vm, i, proto, ctor);
    }
    proto
}

/// The prototype of what `for await` walks something with. No script finds it by
/// a name.
pub fn async_iterator(vm: &mut Vm, i: &'static Interface) -> Res<Obj> {
    if let Some(proto) = page(vm).proto(i) {
        return Ok(proto);
    }
    let proto = install(vm, i);
    let parent = vm.intr.async_iterator_proto;
    vm.set_proto(proto, Some(parent))?;
    vm.delete(proto, Atom::CONSTRUCTOR)?;
    // Installing made it global, and it is not.
    let name = vm.intern(i.name);
    vm.delete(vm.global, name)?;
    Ok(proto)
}

/// An object of functions that is no class, such as `CSS`. It is filled when
/// something first looks at it, as prototypes are.
pub fn namespace(vm: &mut Vm, i: &'static Interface) -> Obj {
    let o = vm.new_unfilled(vm.intr.object_proto);
    vm.root(o.into());
    let wait = Unfilled {
        interface: i,
        ctor: Obj::NONE,
        more: Vec::new(),
    };
    page(vm).unfilled.insert(o, wait);
    o
}

/// What a prototype gets when something first looks at it. There are hundreds
/// of them with thousands of functions, and most pages use a few.
pub struct Unfilled {
    interface: &'static Interface,
    ctor: Obj,
    /// What other modules add to it, in order.
    more: Vec<More>,
}
struct More {
    attrs: Vec<Attr>,
    methods: Vec<Method>,
    open: u8,
    /// What is there already stays.
    only_new: bool,
}
/// Puts in what a prototype was to hold.
pub fn fill(vm: &mut Vm, proto: Obj) {
    let Some(wait) = page(vm).unfilled.remove(&proto) else {
        return;
    };
    let i = wait.interface;
    let place = std::ptr::from_ref(i) as usize;
    let from = page(vm).natives_of.get(&place).copied();
    let start = vm.natives_again(from, |vm| {
        if wait.ctor != Obj::NONE {
            vm.put_new(proto, Atom::CONSTRUCTOR, wait.ctor.into(), attr::HIDDEN);
        }
        for &(name, n) in i.consts {
            vm.def_value(proto, name, Value::from_u32(n), attr::E);
        }
        members(vm, proto, i.attrs, i.methods);
        vm.def_tag(proto, i.name);
        if let Some(later) = i.later {
            later(vm, i, proto);
        }
        for m in wait.more {
            if m.only_new {
                add_new(vm, proto, &m.attrs, &m.methods);
            } else {
                members_with(vm, proto, &m.attrs, &m.methods, m.open);
            }
        }
    });
    page(vm).natives_of.insert(place, start);
}
/// Leaves members for later if the object is still to be filled.
fn waits(vm: &mut Vm, on: Obj, attrs: &[Attr], methods: &[Method], open: u8, new: bool) -> bool {
    if !vm.is_unfilled(on) {
        return false;
    }
    let Some(wait) = page(vm).unfilled.get_mut(&on) else {
        return false;
    };
    wait.more.push(More {
        attrs: attrs.to_vec(),
        methods: methods.to_vec(),
        open,
        only_new: new,
    });
    true
}

/// Puts attributes and methods on an object: a prototype, or an object such as
/// the window that has them itself.
pub fn members(vm: &mut Vm, on: Obj, attrs: &[Attr], methods: &[Method]) {
    members_with(vm, on, attrs, methods, attr::C);
}
/// The same for `[LegacyUnforgeable]` members, which sit on every object of the
/// interface and which no script can change.
pub fn fixed_members(vm: &mut Vm, on: Obj, attrs: &[Attr], methods: &[Method]) {
    members_with(vm, on, attrs, methods, 0);
}
fn members_with(vm: &mut Vm, on: Obj, attrs: &[Attr], methods: &[Method], open: u8) {
    if waits(vm, on, attrs, methods, open, false) {
        return;
    }
    // The window's functions also work without a `this`, and with no other.
    let of_window = on == vm.global;
    let native = |vm: &mut Vm, name: Atom, needs: u8, run: NativeFn, data: u32| {
        if !of_window {
            return vm.new_native_data(name, needs, run, data);
        }
        let open = crate::across::is_open(&vm.heap.atoms.text(name));
        let list = &mut page(vm).of_window;
        list.push((run, data, open));
        let id = list.len() as u32 - 1;
        vm.new_native_data(name, needs, for_window, id)
    };
    for a in attrs {
        let get = vm.intern(&format!("get {}", a.name));
        let get = native(vm, get, 0, a.get, a.data);
        let set = match a.set {
            Some(run) => {
                let name = vm.intern(&format!("set {}", a.name));
                native(vm, name, 1, run, a.data).into()
            }
            None => Value::UNDEFINED,
        };
        let key = vm.intern(a.name);
        let pair = vm.heap.pair(get.into(), set);
        vm.put_new(on, key, pair, attr::E | open | attr::ACCESSOR);
    }
    for m in methods {
        let key = vm.intern(m.name);
        let f = native(vm, key, m.needs, m.run, m.data);
        page(vm).needs(m.run as usize, m.needs);
        let attrs = if open == 0 { attr::E } else { attr::ALL };
        vm.put_new(on, key, f.into(), attrs);
    }
    let hidden = attrs
        .iter()
        .filter(|a| a.unscopable)
        .map(|a| a.name)
        .chain(methods.iter().filter(|m| m.unscopable).map(|m| m.name));
    let mut list = vm.own_data(on, sym::UNSCOPABLES).and_then(Value::as_object);
    for name in hidden {
        let list = *list.get_or_insert_with(|| {
            let list = vm.new_with(Obj::NONE, kobo_js::data::Kind::PLAIN);
            vm.put_new(on, sym::UNSCOPABLES, list.into(), attr::C);
            list
        });
        vm.def_value(list, name, Value::TRUE, attr::ALL);
    }
}

/// `HostData` for types that hold no script values.
macro_rules! plain_data {
    ($($t:ty),* $(,)?) => {$(
        impl kobo_js::data::HostData for $t {
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
                self
            }
        }
    )*};
}
pub(crate) use plain_data;

/// What a constructor gives back: a new object with this data.
pub fn construct(vm: &mut Vm, c: &Call, i: &'static Interface, data: impl HostData) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error(&format!("Constructor {} requires 'new'", i.name)));
    }
    let proto = page(vm).proto_for(c, i).resolve(vm)?;
    let o = vm.new_with(proto, Kind::host(data));
    Ok(vm.root(o.into()))
}
/// The same for an object that native code makes.
pub fn new_object(vm: &mut Vm, i: &'static Interface, data: impl HostData) -> Obj {
    let proto = install(vm, i);
    let o = vm.new_with(proto, Kind::host(data));
    vm.root(o.into());
    o
}

/// The data of an object there is one of, such as `navigator`, or that has no
/// state: only which interface it is of.
struct Single(&'static Interface);
plain_data!(Single);
pub fn single(vm: &mut Vm, i: &'static Interface) -> Obj {
    let proto = install(vm, i);
    let o = vm.new_with(proto, Kind::host(Single(i)));
    vm.root(o.into());
    o
}
/// Throws unless `this` is what [`single`] made for the interface.
pub fn this_single(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<()> {
    let single = vm.host_data::<Single>(c.this);
    if single.is_some_and(|s| std::ptr::eq(s.0, i)) {
        return Ok(());
    }
    if crate::across::place_of(vm, c.this).is_some() {
        return Err(crate::across::refused(vm));
    }
    illegal_this(vm)
}

/// The same for a module that adds to an interface of another. What is there
/// already stays.
pub fn more_members(vm: &mut Vm, on: Obj, attrs: &[Attr], methods: &[Method]) {
    if !waits(vm, on, attrs, methods, attr::C, true) {
        add_new(vm, on, attrs, methods);
    }
}
fn add_new(vm: &mut Vm, on: Obj, attrs: &[Attr], methods: &[Method]) {
    for a in attrs {
        let key = vm.intern(a.name);
        if !vm.has_own(on, key).unwrap_or(true) {
            members(vm, on, std::slice::from_ref(a), &[]);
        }
    }
    for m in methods {
        let key = vm.intern(m.name);
        if !vm.has_own(on, key).unwrap_or(true) {
            members(vm, on, &[], std::slice::from_ref(m));
        }
    }
}

/// Runs a function of the window for whoever called it, if that was the window
/// or nobody.
fn for_window(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (run, data, open) = page(vm).of_window[c.data as usize];
    let mut c = *c;
    c.data = data;
    let own = vm.realm();
    let of = if c.this.is_nullish() {
        own
    } else {
        match crate::windows::realm_behind(vm, c.this) {
            Some(r) => r,
            // What gives a promise says so with one, whatever goes wrong.
            None if run as usize == crate::fetch::fetch as usize => {
                return promised(vm, illegal_this);
            }
            None => return illegal_this(vm),
        }
    };
    if open != Open::Yes && !crate::windows::may_look(page(vm), own, of) {
        return match (open, c.argc) {
            (Open::Location, 0) => crate::across::location(vm, of),
            (Open::Location, _) => {
                let v = c.arg(vm, 0);
                crate::across::send(vm, of, v, false)
            }
            _ => Err(crate::across::refused(vm)),
        };
    }
    vm.in_realm(of, |vm| {
        c.this = vm.global.into();
        run(vm, &c)
    })
}

/// Throws unless at least `n` arguments were given.
pub fn need(vm: &mut Vm, c: &Call, n: usize) -> Res<()> {
    if c.argc >= n {
        return Ok(());
    }
    let s = if n == 1 { "" } else { "s" };
    Err(vm.type_error(&format!(
        "{n} argument{s} required, but only {} present.",
        c.argc
    )))
}

/// The setter of an attribute that stands for an object: what is written goes
/// to that object's `to`, by the same road a script would take.
pub fn forward(vm: &mut Vm, c: &Call, name: &str, to: &str) -> Res<Value> {
    let Some(this) = c.this.as_object() else {
        return illegal_this(vm);
    };
    let (name, to) = (vm.intern(name), vm.intern(to));
    let target = vm.get(this, name)?;
    let Some(target) = target.as_object() else {
        return Err(vm.type_error("There is no object to pass the value on to"));
    };
    vm.root(target.into());
    let v = c.arg(vm, 0);
    // The standard does not ask whether it worked.
    vm.set_with(target, to, v, target.into())?;
    Ok(Value::UNDEFINED)
}

/// What a method called on the wrong kind of object throws.
#[cold]
pub fn illegal_this<T>(vm: &mut Vm) -> Res<T> {
    Err(vm.type_error("Illegal invocation"))
}

/// Something that is made once for an object and then given again and again,
/// such as `element.classList`. It is kept on the object under `slot`, one of
/// [`crate::page::Page::slots`], where no script sees it.
pub fn same(
    vm: &mut Vm,
    o: Obj,
    slot: Atom,
    make: impl FnOnce(&mut Vm) -> Res<Value>,
) -> Res<Value> {
    if let Some(v) = vm.own_data(o, slot) {
        return Ok(v);
    }
    let v = make(vm)?;
    vm.root(v);
    vm.put_new(o, slot, v, attr::HIDDEN);
    Ok(v)
}

/// Runs what gives a promise in the standard: a throw becomes a rejection.
pub fn promised(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> Res<Value>) -> Res<Value> {
    match run(vm) {
        Ok(v) => Ok(v),
        Err(t) if t.is_stopped() => Err(t),
        Err(t) => {
            let p = vm.new_promise();
            vm.reject_promise(p, t.value());
            Ok(p.into())
        }
    }
}
