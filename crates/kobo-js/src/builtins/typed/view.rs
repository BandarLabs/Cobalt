//! `DataView`. Its [`TypedData`] counts in bytes.

use super::class;
use crate::data::{ElemKind, Kind, TypedData};
use crate::value::{Res, Value};
use crate::vm::{Call, NativeFn, Vm};

pub(super) fn init(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.intr.data_view_proto = proto;
    class(vm, "DataView", 1, construct, proto, 0);
    let getters: [(&str, NativeFn); 3] = [
        ("buffer", buffer),
        ("byteLength", byte_length),
        ("byteOffset", byte_offset),
    ];
    for (name, run) in getters {
        let key = vm.intern(name);
        vm.def_getter(proto, key, run);
    }
    for kind in ElemKind::ALL {
        if kind == ElemKind::U8Clamped {
            continue;
        }
        let name = kind.name().trim_end_matches("Array");
        vm.def_fn_data(proto, &format!("get{name}"), 1, get, kind as u32);
        vm.def_fn_data(proto, &format!("set{name}"), 2, set, kind as u32);
    }
    vm.def_tag(proto, "DataView");
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor DataView requires 'new'"));
    }
    let buffer = match c.arg(vm, 0).as_object() {
        Some(o) if matches!(vm.heap.obj(o).kind, Kind::Buffer(_)) => o,
        _ => return Err(vm.type_error("The first argument to DataView must be an ArrayBuffer")),
    };
    let offset = vm.to_index(c.arg(vm, 1))?;
    if vm.buf(buffer).detached {
        return Err(vm.type_error("The ArrayBuffer is detached"));
    }
    let all = vm.buf(buffer).bytes.len();
    if offset > all {
        return Err(vm.range_error("The offset is outside the buffer"));
    }
    let wanted = c.arg(vm, 2);
    let len = if !wanted.is_undefined() {
        let len = vm.to_index(wanted)?;
        if len > all - offset {
            return Err(vm.range_error("The view does not fit in the buffer"));
        }
        Some(len)
    } else if vm.buf(buffer).max.is_none() {
        Some(all - offset)
    } else {
        None
    };
    let proto = vm.proto_from(c.new_target, |i| i.data_view_proto)?;
    // Reading the prototype may have run a script.
    if vm.buf(buffer).detached {
        return Err(vm.type_error("The ArrayBuffer is detached"));
    }
    let all = vm.buf(buffer).bytes.len();
    if offset > all || len.is_some_and(|len| len > all - offset) {
        return Err(vm.range_error("The view does not fit in the buffer"));
    }
    let data = TypedData {
        buffer,
        kind: ElemKind::U8,
        offset,
        len,
    };
    Ok(vm.new_with(proto, Kind::DataView(Box::new(data))).into())
}

#[inline]
fn this_view(vm: &mut Vm, v: Value) -> Res<TypedData> {
    if let Some(o) = v.as_object() {
        if let Kind::DataView(t) = &vm.heap.head(o).kind {
            return Ok(**t);
        }
    }
    Err(vm.type_error("this is not a DataView"))
}
/// The view's length in bytes, or an error when the buffer has gone away.
#[inline]
fn live_len(vm: &mut Vm, t: &TypedData) -> Res<usize> {
    match vm.view_len(t) {
        Some(n) => Ok(n),
        None => Err(vm.type_error("The DataView is detached or out of bounds")),
    }
}

fn buffer(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(this_view(vm, c.this)?.buffer.into())
}
fn byte_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_view(vm, c.this)?;
    // A view whose buffer went away has no length and starts nowhere.
    Ok(Value::from_usize(vm.view_len(&t).unwrap_or(0)))
}
fn byte_offset(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_view(vm, c.this)?;
    Ok(Value::from_usize(if vm.view_len(&t).is_some() {
        t.offset
    } else {
        0
    }))
}

/// The end of an element's bytes, once it is known that the view has them.
#[inline]
fn check(vm: &mut Vm, t: &TypedData, at: usize, size: usize) -> Res<usize> {
    let len = live_len(vm, t)?;
    match at.checked_add(size) {
        Some(end) if end <= len => Ok(end),
        _ => Err(vm.range_error("Offset is outside the bounds of the DataView")),
    }
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_view(vm, c.this)?;
    let kind = ElemKind::ALL[c.data as usize];
    let at = vm.to_index(c.arg(vm, 0))?;
    let little = vm.truthy(c.arg(vm, 1));
    let size = kind.size();
    let end = check(vm, &t, at, size)?;
    let mut raw = [0; 8];
    raw[..size].copy_from_slice(&vm.view_bytes(&t)[at..end]);
    if !little {
        raw[..size].reverse();
    }
    Ok(vm.elem_value(kind, raw))
}
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_view(vm, c.this)?;
    if vm.buf(t.buffer).immutable {
        return Err(vm.type_error("The ArrayBuffer is immutable"));
    }
    let kind = ElemKind::ALL[c.data as usize];
    let at = vm.to_index(c.arg(vm, 0))?;
    let mut raw = vm.elem_bytes(kind, c.arg(vm, 1))?;
    let little = vm.truthy(c.arg(vm, 2));
    let size = kind.size();
    let end = check(vm, &t, at, size)?;
    if !little {
        raw[..size].reverse();
    }
    vm.view_bytes_mut(&t)[at..end].copy_from_slice(&raw[..size]);
    Ok(Value::UNDEFINED)
}
