//! What the pages of one site see of the windows of another: that they are
//! there, where to send a message, and how to send them somewhere else.
//!
//! Scripts hold the same object as the window of a frame wherever its page is
//! from; see [`crate::frame`]. When it belongs to another site, what is done to
//! that object is done to a second one instead, which has a few functions and
//! refuses everything else. Every window has such objects of its own, because
//! their functions belong to whoever asks.

use crate::error::dom_error;
use crate::frame;
use crate::page::{page, Part};
use crate::windows::{behind, may_look, realm_behind, seen_from, MAIN};
use kobo_dom::Text;
use kobo_js::atom::{sym, Atom};
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::vm::{HostClass, NativeFn, Prop};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Throw, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

const WINDOW: &str = "window across";
const PLACE: &str = "location across";

/// What a window shows to everybody, with whether it is a function.
const OPEN: &[(&str, bool)] = &[
    ("window", false),
    ("self", false),
    ("location", false),
    ("close", true),
    ("closed", false),
    ("focus", true),
    ("blur", true),
    ("frames", false),
    ("length", false),
    ("top", false),
    ("opener", false),
    ("parent", false),
    ("postMessage", true),
];
/// How far a function of the window works for other sites.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Open {
    No,
    Yes,
    /// It gives something that has to be hidden in turn, or sends the window
    /// somewhere else.
    Location,
}
/// Goes by the name of the function, such as `get length`.
pub fn is_open(name: &str) -> Open {
    let bare = name.strip_prefix("get ").unwrap_or(name);
    match name {
        "get location" | "set location" => Open::Location,
        _ if OPEN.iter().any(|x| x.0 == bare) => Open::Yes,
        _ => Open::No,
    }
}
/// What another window's `location` looks like from here.
pub fn location(vm: &mut Vm, of: RealmId) -> Res<Value> {
    Ok(view(vm, of, true)?.into())
}
pub fn refused(vm: &mut Vm) -> Throw {
    let why = "A page of one site cannot look into that of another.";
    dom_error(vm, "SecurityError", why)
}

/// The objects this window sees in place of others, by the realm of what they
/// stand for and whether that is its `location`.
#[derive(Default)]
struct Views(HashMap<(RealmId, bool), (Obj, Obj)>);
impl Part for Views {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for v in self.0.values() {
            m.object(v.1);
        }
    }
    fn swept(&mut self, m: &Marker) {
        // The number of a realm that is gone is given out again.
        self.0.retain(|_, v| m.has_object(v.0));
    }
}

/// The object that stands behind a window for the script that is running.
pub fn ahead(vm: &mut Vm, front: Obj) -> Res<Obj> {
    let global = behind(vm, front);
    let of = vm.realm_of(global);
    let own = vm.realm();
    if may_look(page(vm), own, of) {
        return Ok(global);
    }
    view(vm, of, false)
}
/// What pages of other sites have as the window of the page itself.
pub fn front_of_page(vm: &mut Vm) -> Obj {
    if let Some(o) = page(vm).part::<Front>().0 {
        return o;
    }
    vm.in_realm(MAIN, |vm| {
        let o = vm.new_stand_in(vm.global, ahead);
        page(vm).part::<Front>().0 = Some(o);
        o
    })
}
#[derive(Default)]
struct Front(Option<Obj>);
impl Part for Front {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        if let Some(o) = self.0 {
            m.object(o);
        }
    }
}
fn view(vm: &mut Vm, of: RealmId, place: bool) -> Res<Obj> {
    let global = vm.global_of(of);
    if let Some(v) = page(vm).part::<Views>().0.get(&(of, place)) {
        if v.0 == global {
            return Ok(v.1);
        }
    }
    let class = page(vm).claim_class(if place { PLACE } else { WINDOW });
    crate::lists::set_class(vm, class, CLASS);
    let o = vm.new_with(
        Obj::NONE,
        Kind::Page {
            class,
            id: u32::from(of),
        },
    );
    vm.root(o.into());
    if place {
        let set = function(vm, "set href", 1, go, of, 0);
        // That there is nothing to read it with is for all to see, and trying
        // to all the same is refused.
        vm.unread = Some(unread);
        accessor(vm, o, "href", Value::UNDEFINED, set);
        let f = function(vm, "replace", 1, go, of, 1);
        vm.def_value(o, "replace", f, attr::C);
    } else {
        for (i, &(name, is_function)) in OPEN.iter().enumerate() {
            if is_function {
                let needs = u8::from(name == "postMessage");
                let f = function(vm, name, needs, pass_on, of, i as u32);
                vm.def_value(o, name, f, attr::C);
                continue;
            }
            let get = function(vm, &format!("get {name}"), 0, pass_on, of, i as u32);
            let set = match name {
                "location" => function(vm, "set location", 1, go, of, 0),
                _ => Value::UNDEFINED,
            };
            accessor(vm, o, name, get, set);
        }
    }
    vm.heap.obj_mut(o).flags |= kobo_js::heap::flag::FIXED_PROTO;
    page(vm).part::<Views>().0.insert((of, place), (global, o));
    Ok(o)
}
fn function(vm: &mut Vm, name: &str, needs: u8, run: NativeFn, of: RealmId, what: u32) -> Value {
    let name = vm.intern(name);
    let id = vm.register(name, needs, run);
    let v = [Value::from_u32(u32::from(of)), Value::from_u32(what)];
    let f = vm.new_closure(id, v.to_vec());
    vm.root(f.into())
}
fn accessor(vm: &mut Vm, o: Obj, name: &str, get: Value, set: Value) {
    let pair = vm.heap.pair(get, set);
    let key = vm.intern(name);
    vm.put_new(o, key, pair, attr::C | attr::ACCESSOR);
}
fn number(vm: &Vm, c: &Call, i: usize) -> u32 {
    vm.captured(c, i).as_num().unwrap_or(0.0) as u32
}

/// What reading a property gives that can only be written.
fn unread(vm: &mut Vm, of: Value) -> Res<Value> {
    match place_of(vm, of) {
        Some(_) => Err(refused(vm)),
        None => Ok(Value::UNDEFINED),
    }
}
fn is_place(vm: &mut Vm, o: Obj) -> bool {
    let place = page(vm).claim_class(PLACE);
    matches!(vm.heap.obj(o).kind, Kind::Page { class, .. } if class == place)
}
const CLASS: HostClass = HostClass {
    behind: false,
    item: None,
    get: |vm, o, of, key| {
        if vm.hidden_by_plain(o, key)? {
            return Ok(None);
        }
        let of = of as RealmId;
        if !is_place(vm, o) {
            let found = match vm.array_index(key) {
                Some(i) => frame::window_at(vm, of, i),
                None if key.is_symbol() => None,
                None => {
                    let name: Text = crate::lists::atom_text(vm, key);
                    frame::child_named(vm, of, &name)
                }
            };
            if let Some(w) = found {
                return Ok(Some(Prop::data(w, attr::C)));
            }
        }
        if is_silent(vm, key) {
            return Ok(Some(Prop::data(Value::UNDEFINED, attr::C)));
        }
        Err(refused(vm))
    },
    set: Some(|vm, o, _, key, _| {
        let open = if is_place(vm, o) { "href" } else { "location" };
        if key == vm.intern(open) {
            return Ok(None);
        }
        Err(refused(vm))
    }),
    delete: Some(|vm, _, _, _| Err(refused(vm))),
    keys: Some(|vm, o, of| {
        if is_place(vm, o) {
            return Vec::new();
        }
        let n = frame::count(page(vm), of as RealmId);
        (0..n as u32).map(Atom::from_index).collect()
    }),
};
/// Names the language itself asks for, which must not throw.
fn is_silent(vm: &mut Vm, key: Atom) -> bool {
    key == vm.intern("then")
        || key == sym::TO_STRING_TAG
        || key == sym::HAS_INSTANCE
        || key == sym::IS_CONCAT_SPREADABLE
}

/// Has the other window do what one of its open functions does.
fn pass_on(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (of, what) = (number(vm, c, 0) as RealmId, number(vm, c, 1));
    let of = realm_behind(vm, c.this).unwrap_or(of);
    let name = OPEN[what as usize].0;
    if name == "location" {
        return location(vm, of);
    }
    let args = c.args(vm);
    if !vm.has_realm(of) {
        return Ok(Value::UNDEFINED);
    }
    let given = vm.in_realm(of, |vm| crate::window::open_member(vm, name, &args))?;
    let by = vm.realm();
    Ok(match realm_behind(vm, given) {
        Some(r) => seen_from(vm, r, by),
        None => given,
    })
}
/// Sends the other window to an address.
fn go(vm: &mut Vm, c: &Call) -> Res<Value> {
    let of = number(vm, c, 0) as RealmId;
    let replace = number(vm, c, 1) == 1;
    let known =
        c.this.is_nullish() || realm_behind(vm, c.this).is_some() || place_of(vm, c.this).is_some();
    if !known {
        return crate::idl::illegal_this(vm);
    }
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    send(vm, of, v, replace)
}
/// The realm whose `location` an object stands for.
pub fn place_of(vm: &mut Vm, v: Value) -> Option<RealmId> {
    let o = v.as_object()?;
    let Kind::Page { id, .. } = vm.heap.obj(o).kind else {
        return None;
    };
    is_place(vm, o).then_some(id as RealmId)
}
pub fn send(vm: &mut Vm, of: RealmId, v: Value, replace: bool) -> Res<Value> {
    let url = crate::location::address_from(vm, v)?;
    let from = vm.realm();
    if vm.has_realm(of) {
        vm.in_realm(of, |vm| crate::location::navigate(vm, &url, replace, from))?;
    }
    Ok(Value::UNDEFINED)
}
