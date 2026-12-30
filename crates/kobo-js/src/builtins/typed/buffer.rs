//! `ArrayBuffer` and `SharedArrayBuffer`.

use super::{class, species_this, MAX_BYTES};
use crate::atom::{sym, Atom};
use crate::data::{BufferData, Bytes, Kind};
use crate::value::{Obj, Res, Value};
use crate::vm::{Call, NativeFn, Vm};

pub(super) fn init(vm: &mut Vm) {
    let proto = vm.new_object();
    vm.intr.buffer_proto = proto;
    let ctor = class(vm, "ArrayBuffer", 1, construct, proto, 0);
    vm.intr.buffer = ctor;
    vm.def_fn(ctor, "isView", 1, is_view);
    vm.def_getter(ctor, sym::SPECIES, species_this);
    let getters: [(&str, NativeFn); 5] = [
        ("byteLength", byte_length),
        ("maxByteLength", max_byte_length),
        ("resizable", resizable),
        ("detached", detached),
        ("immutable", immutable),
    ];
    for (name, run) in getters {
        let key = vm.intern(name);
        vm.def_getter(proto, key, run);
    }
    vm.def_fn(proto, "slice", 2, slice);
    vm.def_fn(proto, "resize", 1, resize);
    vm.def_fn_data(proto, "transfer", 0, transfer, KEEP);
    vm.def_fn_data(proto, "transferToFixedLength", 0, transfer, FIXED);
    vm.def_fn_data(proto, "transferToImmutable", 0, transfer, IMMUTABLE);
    vm.def_fn(proto, "sliceToImmutable", 2, slice_to_immutable);
    vm.def_tag(proto, "ArrayBuffer");

    let proto = vm.new_object();
    vm.intr.shared_buffer_proto = proto;
    let ctor = class(vm, "SharedArrayBuffer", 1, construct, proto, 1);
    vm.intr.shared_buffer = ctor;
    vm.def_getter(ctor, sym::SPECIES, species_this);
    let getters: [(&str, NativeFn); 3] = [
        ("byteLength", shared_byte_length),
        ("maxByteLength", shared_max_byte_length),
        ("growable", growable),
    ];
    for (name, run) in getters {
        let key = vm.intern(name);
        vm.def_getter(proto, key, run);
    }
    vm.def_fn(proto, "slice", 2, shared_slice);
    vm.def_fn(proto, "grow", 1, grow);
    vm.def_tag(proto, "SharedArrayBuffer");
}

/// `DetachArrayBuffer`, for the host: anything that is not a plain
/// `ArrayBuffer` stays as it is.
pub fn detach_buffer(vm: &mut Vm, o: Obj) {
    if let Kind::Buffer(b) = &mut vm.heap.obj_mut(o).kind {
        if !b.shared {
            b.bytes = Bytes::default();
            b.detached = true;
        }
    }
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let shared = c.data == 1;
    if !c.is_construct() {
        let name = if shared {
            "SharedArrayBuffer"
        } else {
            "ArrayBuffer"
        };
        return Err(vm.type_error(&format!("Constructor {name} requires 'new'")));
    }
    let len = vm.to_index(c.arg(vm, 0))?;
    let max = match c.arg(vm, 1).as_object() {
        Some(options) => {
            let max = vm.get(options, Atom::MAX_BYTE_LENGTH)?;
            if max.is_undefined() {
                None
            } else {
                Some(vm.to_index(max)?)
            }
        }
        None => None,
    };
    if max.is_some_and(|max| len > max) {
        return Err(vm.range_error("The length is larger than maxByteLength"));
    }
    let proto = vm.proto_from(
        c.new_target,
        if shared {
            |i| i.shared_buffer_proto
        } else {
            |i| i.buffer_proto
        },
    )?;
    if max.is_some_and(|max| max > MAX_BYTES) {
        return Err(vm.range_error("Array buffer allocation failed"));
    }
    let bytes = vm.alloc_bytes(len)?;
    Ok(vm
        .make_buffer(
            proto,
            BufferData {
                bytes: bytes.into(),
                max,
                shared,
                ..BufferData::default()
            },
        )
        .into())
}

fn is_view(vm: &mut Vm, c: &Call) -> Res<Value> {
    let view = c
        .arg(vm, 0)
        .as_object()
        .is_some_and(|o| matches!(vm.heap.obj(o).kind, Kind::Typed(_) | Kind::DataView(_)));
    Ok(view.into())
}

/// The receiver as a buffer of the wanted sort.
fn this_buffer(vm: &mut Vm, v: Value, shared: bool) -> Res<Obj> {
    if let Some(o) = v.as_object() {
        if matches!(&vm.heap.head(o).kind, Kind::Buffer(b) if b.shared == shared) {
            return Ok(o);
        }
    }
    Err(vm.type_error(if shared {
        "this is not a SharedArrayBuffer"
    } else {
        "this is not an ArrayBuffer"
    }))
}
fn detached_error(vm: &mut Vm) -> crate::value::Throw {
    vm.type_error("The ArrayBuffer is detached")
}

fn byte_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, false)?;
    Ok(Value::from_usize(vm.buf(o).bytes.len()))
}
fn shared_byte_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, true)?;
    Ok(Value::from_usize(vm.buf(o).bytes.len()))
}
fn max_of(b: &BufferData) -> Value {
    Value::from_usize(if b.detached {
        0
    } else {
        b.max.unwrap_or(b.bytes.len())
    })
}
fn max_byte_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, false)?;
    Ok(max_of(vm.buf(o)))
}
fn shared_max_byte_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, true)?;
    Ok(max_of(vm.buf(o)))
}
fn resizable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, false)?;
    Ok(vm.buf(o).max.is_some().into())
}
fn growable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, true)?;
    Ok(vm.buf(o).max.is_some().into())
}
fn detached(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, false)?;
    Ok(vm.buf(o).detached.into())
}
fn immutable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, false)?;
    Ok(vm.buf(o).immutable.into())
}

/// Makes the bytes of a buffer `n` long, new ones zero.
fn set_size(vm: &mut Vm, o: Obj, n: usize) -> Res<()> {
    let old = vm.buf(o).bytes.len();
    if n > old {
        vm.reserve(n - old)?;
        let b = vm.buf_mut(o);
        let before = b.bytes.capacity();
        let reserve = if b.growth_unit == 0 {
            b.bytes.own().try_reserve(n - old)
        } else {
            b.bytes.own().try_reserve_exact(n - old)
        };
        if reserve.is_err() {
            return Err(vm.range_error("Array buffer allocation failed"));
        }
        b.bytes.own().resize(n, 0);
        let grown = b.bytes.capacity() - before;
        vm.heap.note(grown);
    } else {
        let b = vm.buf_mut(o);
        b.bytes.own().truncate(n);
        if n < b.bytes.capacity() / 4 {
            b.bytes.own().shrink_to_fit();
        }
    }
    Ok(())
}

fn resize(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, false)?;
    let Some(max) = vm.buf(o).max else {
        return Err(vm.type_error("The ArrayBuffer is not resizable"));
    };
    let n = vm.to_index(c.arg(vm, 0))?;
    if vm.buf(o).detached {
        return Err(detached_error(vm));
    }
    if n > max {
        return Err(vm.range_error("The new length is larger than maxByteLength"));
    }
    let unit = vm.buf(o).growth_unit as usize;
    if unit != 0 && (n < vm.buf(o).bytes.len() || n % unit != 0) {
        return Err(vm.range_error("Memory can only grow in whole pages"));
    }
    set_size(vm, o, n)?;
    Ok(Value::UNDEFINED)
}
fn grow(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, true)?;
    let Some(max) = vm.buf(o).max else {
        return Err(vm.type_error("The SharedArrayBuffer is not growable"));
    };
    let n = vm.to_index(c.arg(vm, 0))?;
    if n > max || n < vm.buf(o).bytes.len() {
        return Err(vm.range_error("The new length is out of range"));
    }
    set_size(vm, o, n)?;
    Ok(Value::UNDEFINED)
}

/// Start and end arguments as places within `len`.
fn bounds(vm: &mut Vm, c: &Call, len: usize) -> Res<(usize, usize)> {
    let len = len as f64;
    let from = vm.to_relative(c.arg(vm, 0), len, 0.0)?;
    let to = vm.to_relative(c.arg(vm, 1), len, len)?;
    Ok((from as usize, to as usize))
}
/// `n` bytes starting at `from`, as far as there are any; the rest is zero.
fn part(vm: &mut Vm, o: Obj, from: usize, n: usize) -> Res<Vec<u8>> {
    vm.reserve(n)?;
    let bytes = &vm.buf(o).bytes;
    let rest = &bytes[from.min(bytes.len())..];
    let mut out = Vec::with_capacity(n);
    out.extend_from_slice(&rest[..n.min(rest.len())]);
    out.resize(n, 0);
    Ok(out)
}

fn slice(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, false)?;
    if vm.buf(o).detached {
        return Err(detached_error(vm));
    }
    slice_with(vm, c, o, false)
}
fn shared_slice(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, true)?;
    slice_with(vm, c, o, true)
}
fn slice_with(vm: &mut Vm, c: &Call, o: Obj, shared: bool) -> Res<Value> {
    let len = vm.buf(o).bytes.len();
    let (from, to) = bounds(vm, c, len)?;
    let n = to.saturating_sub(from);
    let default = if shared {
        vm.intr.shared_buffer
    } else {
        vm.intr.buffer
    };
    let ctor = vm.species(o, default)?;
    if ctor == default {
        // Nothing of what the constructor does could be seen, so the copy is
        // made in one go. Finding it may have detached the buffer.
        if vm.buf(o).detached {
            return Err(detached_error(vm));
        }
        let bytes = part(vm, o, from, n)?;
        let proto = if shared {
            vm.intr.shared_buffer_proto
        } else {
            vm.intr.buffer_proto
        };
        return Ok(vm
            .make_buffer(
                proto,
                BufferData {
                    bytes: bytes.into(),
                    shared,
                    ..BufferData::default()
                },
            )
            .into());
    }
    let made = vm.construct(ctor, &[Value::from_usize(n)], ctor)?;
    let new = this_buffer(vm, made, shared)?;
    let b = vm.buf(new);
    let trouble = if b.detached {
        Some("The new buffer is detached")
    } else if b.immutable {
        Some("The new buffer is immutable")
    } else if new == o {
        Some("The new buffer is the old one")
    } else if b.bytes.len() < n {
        Some("The new buffer is too short")
    } else {
        None
    };
    if let Some(text) = trouble {
        return Err(vm.type_error(text));
    }
    if vm.buf(o).detached {
        return Err(detached_error(vm));
    }
    let mut out = std::mem::take(&mut vm.buf_mut(new).bytes);
    let bytes = &vm.buf(o).bytes;
    let rest = &bytes[from.min(bytes.len())..];
    let n = n.min(rest.len());
    out[..n].copy_from_slice(&rest[..n]);
    vm.buf_mut(new).bytes = out;
    Ok(made)
}
fn slice_to_immutable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, false)?;
    if vm.buf(o).detached {
        return Err(detached_error(vm));
    }
    let len = vm.buf(o).bytes.len();
    let (from, to) = bounds(vm, c, len)?;
    if vm.buf(o).detached {
        return Err(detached_error(vm));
    }
    if vm.buf(o).bytes.len() < to {
        return Err(vm.range_error("The ArrayBuffer has become too short"));
    }
    let bytes = part(vm, o, from, to.saturating_sub(from))?;
    let proto = vm.intr.buffer_proto;
    Ok(vm
        .make_buffer(
            proto,
            BufferData {
                bytes: bytes.into(),
                immutable: true,
                ..BufferData::default()
            },
        )
        .into())
}

const KEEP: u32 = 0;
const FIXED: u32 = 1;
const IMMUTABLE: u32 = 2;

/// `transfer` and its two variants: the bytes move, they are not copied.
fn transfer(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_buffer(vm, c.this, false)?;
    let wanted = c.arg(vm, 0);
    let n = if wanted.is_undefined() {
        vm.buf(o).bytes.len()
    } else {
        vm.to_index(wanted)?
    };
    let b = vm.buf(o);
    if b.detached {
        return Err(detached_error(vm));
    }
    if b.immutable {
        return Err(vm.type_error("The ArrayBuffer is immutable"));
    }
    if b.non_transferable || b.bytes.is_lent() {
        return Err(vm.type_error("This ArrayBuffer cannot be transferred"));
    }
    let max = if c.data == KEEP { b.max } else { None };
    if n > max.unwrap_or(MAX_BYTES) {
        return Err(vm.range_error("The new length is too large"));
    }
    set_size(vm, o, n)?;
    let bytes = std::mem::take(&mut vm.buf_mut(o).bytes);
    detach_buffer(vm, o);
    let proto = vm.intr.buffer_proto;
    let data = BufferData {
        bytes,
        max,
        immutable: c.data == IMMUTABLE,
        ..BufferData::default()
    };
    // Not `make_buffer`: the memory was counted when it was first taken.
    Ok(vm.new_with(proto, Kind::Buffer(Box::new(data))).into())
}
