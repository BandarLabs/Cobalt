//! Typed values that are lists: `value[0]`, and `value[0] = part` where a
//! script may put another part in.

use super::numbers::NUMBERS;
use super::pieces::{self, UNPARSED};
use super::transforms::{self, TRANSFORM};
use crate::idl::{illegal_this, Interface};
use crate::page::page;
use kobo_js::atom::Atom;
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::vm::{HostClass, Prop};
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

/// Which kind of list an object is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum List {
    /// `CSSUnparsedValue`
    Pieces,
    /// `CSSTransformValue`
    Steps,
    /// `CSSNumericArray`, which nobody changes.
    Numbers,
}
/// The parts, on an object of their own that the list holds out of sight.
struct Parts(Vec<Value>);
impl HostData for Parts {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.values(&self.0);
    }
    fn weigh(&self) -> usize {
        64 + self.0.len() * 8
    }
}

fn class(vm: &mut Vm) -> u16 {
    let class = page(vm).claim_class("typed");
    let there = vm.host_classes.get(usize::from(class));
    if there.is_some_and(Option::is_some) {
        return class;
    }
    crate::lists::set_class(
        vm,
        class,
        HostClass {
            behind: true,
            item: None,
            get: |vm, o, _, key| {
                let Some(i) = vm.array_index(key) else {
                    return Ok(None);
                };
                let v = parts(vm, o).and_then(|p| p.0.get(i as usize).copied());
                Ok(v.map(|v| Prop::data(v, attr::E | attr::C | attr::W)))
            },
            set: Some(put),
            delete: Some(|vm, o, _, key| {
                let Some(i) = vm.array_index(key) else {
                    return Ok(None);
                };
                Ok(Some(parts(vm, o).is_none_or(|p| i as usize >= p.0.len())))
            }),
            keys: Some(|vm, o, _| {
                let n = parts(vm, o).map_or(0, |p| p.0.len() as u32);
                (0..n).map(Atom::from_index).collect()
            }),
        },
    );
    class
}
fn put(vm: &mut Vm, o: Obj, id: u32, key: Atom, v: Value) -> Res<Option<bool>> {
    let Some(i) = vm.array_index(key) else {
        return Ok(None);
    };
    let v = match id {
        x if x == List::Pieces as u32 => pieces::piece(vm, v)?,
        x if x == List::Steps as u32 => transforms::step(vm, v)?,
        _ => return Ok(Some(false)),
    };
    let all = parts(vm, o).map(|p| &mut p.0);
    match all {
        Some(all) if (i as usize) < all.len() => all[i as usize] = v,
        Some(all) if i as usize == all.len() => all.push(v),
        _ => return Err(vm.range_error("The index is past the end of the value.")),
    }
    Ok(Some(true))
}
fn parts(vm: &mut Vm, o: Obj) -> Option<&mut Parts> {
    let slot = page(vm).slots.slot_a;
    let held = vm.own_data(o, slot)?;
    vm.host_data_mut::<Parts>(held)
}

/// A list of one of the kinds with these parts, which are rooted.
pub fn make(vm: &mut Vm, i: &'static Interface, is: List, all: Vec<Value>) -> Obj {
    let proto = crate::idl::install(vm, i);
    make_with(vm, proto, is, all)
}
fn make_with(vm: &mut Vm, proto: Obj, is: List, all: Vec<Value>) -> Obj {
    let class = class(vm);
    let held = vm.new_with(Obj::NONE, Kind::host(Parts(all)));
    vm.root(held.into());
    let id = is as u32;
    let o = vm.new_with(proto, Kind::Page { class, id });
    vm.root(o.into());
    let slot = page(vm).slots.slot_a;
    vm.put_new(o, slot, held.into(), attr::HIDDEN);
    o
}
/// The same for a constructor.
pub fn construct(
    vm: &mut Vm,
    c: &Call,
    i: &'static Interface,
    is: List,
    all: Vec<Value>,
) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error(&format!("Constructor {} requires 'new'", i.name)));
    }
    let proto = page(vm).proto_for(c, i).resolve(vm)?;
    Ok(make_with(vm, proto, is, all).into())
}
/// What is in a list, `None` for anything that is no list of this kind.
pub fn items(vm: &mut Vm, v: Value, is: List) -> Option<Vec<Value>> {
    let (class, id) = vm.page_thing(v)?;
    if id != is as u32 || class != page(vm).claim_class("typed") {
        return None;
    }
    Some(parts(vm, v.as_object()?)?.0.clone())
}
pub fn length(vm: &mut Vm, c: &Call, is: List) -> Res<Value> {
    match items(vm, c.this, is) {
        Some(all) => Ok(Value::from_usize(all.len())),
        None => illegal_this(vm),
    }
}
/// The interfaces of the lists, for whoever needs them all.
pub static LISTS: [&Interface; 3] = [&UNPARSED, &TRANSFORM, &NUMBERS];
