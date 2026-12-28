//! `Reflect` and `Proxy`.

use crate::atom::Atom;
use crate::data::{Kind, ProxyData};
use crate::heap::flag;
use crate::shape::attr;
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, Vm};

pub(crate) fn init(vm: &mut Vm) {
    let reflect = vm.new_object();
    vm.def_fn(reflect, "apply", 3, apply);
    vm.def_fn(reflect, "construct", 2, construct);
    vm.def_fn(reflect, "defineProperty", 3, define_property);
    vm.def_fn(reflect, "deleteProperty", 2, delete_property);
    vm.def_fn(reflect, "get", 2, get);
    vm.def_fn(
        reflect,
        "getOwnPropertyDescriptor",
        2,
        get_own_property_descriptor,
    );
    vm.def_fn(reflect, "getPrototypeOf", 1, get_prototype_of);
    vm.def_fn(reflect, "has", 2, has);
    vm.def_fn(reflect, "isExtensible", 1, is_extensible);
    vm.def_fn(reflect, "ownKeys", 1, own_keys);
    vm.def_fn(reflect, "preventExtensions", 1, prevent_extensions);
    vm.def_fn(reflect, "set", 3, set);
    vm.def_fn(reflect, "setPrototypeOf", 2, set_prototype_of);
    vm.def_tag(reflect, "Reflect");
    vm.def_value(vm.global, "Reflect", reflect.into(), attr::HIDDEN);

    // Proxy has no `prototype`: what it makes has no class.
    let proxy = vm.def_class("Proxy", 2, proxy_constructor, Obj::NONE);
    // The revoking functions carry the number of their shared code.
    let revoke = vm.register(Atom::EMPTY, 0, revoke);
    vm.def_fn_data(proxy, "revocable", 2, revocable, revoke);
}

fn target(vm: &mut Vm, c: &Call, name: &str) -> Res<Obj> {
    match c.arg(vm, 0).as_object() {
        Some(o) => Ok(o),
        None => Err(vm.type_error(&format!("Reflect.{name} called on non-object"))),
    }
}

fn apply(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = vm.callable(c.arg(vm, 0))?;
    let args = vm.list_from(c.arg(vm, 2))?;
    vm.call(f, c.arg(vm, 1), &args)
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = constructor(vm, c.arg(vm, 0))?;
    let new_target = if c.argc > 2 {
        constructor(vm, c.arg(vm, 2))?
    } else {
        f
    };
    let args = vm.list_from(c.arg(vm, 1))?;
    vm.construct(f, &args, new_target)
}
fn constructor(vm: &mut Vm, v: Value) -> Res<Obj> {
    match v.as_object() {
        Some(o) if vm.is_constructor(v) => Ok(o),
        _ => {
            let t = vm.show(v);
            Err(vm.type_error(&format!("{t} is not a constructor")))
        }
    }
}

fn define_property(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "defineProperty")?;
    let key = vm.to_key(c.arg(vm, 1))?;
    let d = vm.to_desc(c.arg(vm, 2))?;
    vm.define_own(o, key, &d).map(Value::bool)
}
fn delete_property(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "deleteProperty")?;
    let key = vm.to_key(c.arg(vm, 1))?;
    vm.delete(o, key).map(Value::bool)
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "get")?;
    let key = vm.to_key(c.arg(vm, 1))?;
    let receiver = if c.argc > 2 { c.arg(vm, 2) } else { o.into() };
    vm.get_with(o, key, receiver)
}
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "set")?;
    let key = vm.to_key(c.arg(vm, 1))?;
    let receiver = if c.argc > 3 { c.arg(vm, 3) } else { o.into() };
    vm.set_with(o, key, c.arg(vm, 2), receiver).map(Value::bool)
}
fn has(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "has")?;
    let key = vm.to_key(c.arg(vm, 1))?;
    vm.has(o, key).map(Value::bool)
}
fn get_own_property_descriptor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "getOwnPropertyDescriptor")?;
    let key = vm.to_key(c.arg(vm, 1))?;
    let p = vm.get_own(o, key)?;
    Ok(vm.from_desc(p))
}
fn get_prototype_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "getPrototypeOf")?;
    Ok(vm.proto_of(o)?.map_or(Value::NULL, Value::object))
}
fn set_prototype_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "setPrototypeOf")?;
    let p = c.arg(vm, 1);
    if !p.is_object() && !p.is_null() {
        let t = vm.show(p);
        return Err(vm.type_error(&format!(
            "Object prototype may only be an Object or null: {t}"
        )));
    }
    vm.set_proto(o, p.as_object()).map(Value::bool)
}
fn is_extensible(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "isExtensible")?;
    vm.is_extensible(o).map(Value::bool)
}
fn prevent_extensions(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "preventExtensions")?;
    vm.prevent_extensions(o).map(Value::bool)
}
fn own_keys(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = target(vm, c, "ownKeys")?;
    let keys = vm.own_keys(o)?;
    vm.reserve(keys.len().saturating_mul(8))?;
    let mark = vm.mark();
    let values: Vec<Value> = keys.into_iter().map(|k| vm.atom_value(k)).collect();
    // The names are held by the array from here on.
    vm.release(mark);
    Ok(vm.new_array(values).into())
}

fn create(vm: &mut Vm, c: &Call) -> Res<Obj> {
    let (Some(target), Some(handler)) = (c.arg(vm, 0).as_object(), c.arg(vm, 1).as_object()) else {
        return Err(vm.type_error("Cannot create proxy with a non-object as target or handler"));
    };
    let kept = vm.heap.obj(target).flags & (flag::CALLABLE | flag::CONSTRUCTOR);
    let p = vm.new_with(
        Obj::NONE,
        Kind::Proxy(Box::new(ProxyData {
            target,
            handler,
            ahead: None,
        })),
    );
    vm.heap.obj_mut(p).flags |= flag::EXOTIC | kept;
    Ok(p)
}
fn proxy_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Proxy requires 'new'"));
    }
    create(vm, c).map(Value::object)
}
fn revocable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let p = create(vm, c)?;
    let revoke = vm.new_closure(c.data, vec![p.into()]);
    let r = vm.new_object();
    let key = vm.intern("proxy");
    vm.put_new(r, key, p.into(), attr::ALL);
    let key = vm.intern("revoke");
    vm.put_new(r, key, revoke.into(), attr::ALL);
    Ok(r.into())
}
fn revoke(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(p) = vm.captured(c, 0).as_object() {
        vm.set_captured(c, 0, Value::NULL);
        if let Kind::Proxy(d) = &mut vm.heap.obj_mut(p).kind {
            d.target = Obj::NONE;
            d.handler = Obj::NONE;
        }
    }
    Ok(Value::UNDEFINED)
}
