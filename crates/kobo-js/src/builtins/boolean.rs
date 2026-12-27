//! `Boolean`.

use crate::atom::Atom;
use crate::data::Kind;
use crate::value::{Res, Value};
use crate::vm::{Call, Vm};

pub(crate) fn init(vm: &mut Vm) {
    let object_proto = vm.intr.object_proto;
    let proto = vm.new_with(object_proto, Kind::Boolean(false));
    vm.intr.boolean_proto = proto;
    vm.def_class("Boolean", 1, construct, proto);
    vm.def_fn(proto, "toString", 0, to_string);
    vm.def_fn(proto, "valueOf", 0, value_of);
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let b = vm.truthy(c.arg(vm, 0));
    if !c.is_construct() {
        return Ok(b.into());
    }
    let proto = vm.proto_from(c.new_target, |i| i.boolean_proto)?;
    Ok(vm.new_with(proto, Kind::Boolean(b)).into())
}

fn this_boolean(vm: &mut Vm, v: Value) -> Res<bool> {
    if v.is_bool() {
        return Ok(v == Value::TRUE);
    }
    if let Some(o) = v.as_object() {
        if let Kind::Boolean(b) = vm.heap.obj(o).kind {
            return Ok(b);
        }
    }
    Err(vm.type_error("The value is not a Boolean"))
}

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let b = this_boolean(vm, c.this)?;
    Ok(vm.atom_str(if b { Atom::TRUE } else { Atom::FALSE }))
}

fn value_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(this_boolean(vm, c.this)?.into())
}
