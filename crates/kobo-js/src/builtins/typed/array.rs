//! `%TypedArray%`, its twelve constructors, and every method they share.
//!
//! Methods that only move or compare numbers work on whole byte slices.
//! Between two calls into a script nothing can change, so one look at the
//! buffer is enough there; after each call the view is looked up again.

use super::codec::{self, shift, Needle};
use super::{set_data, species_this};
use crate::atom::{sym, Atom, View};
use crate::data::{ElemKind, IterKind, Kind, TypedData};
use crate::heap::flag;
use crate::shape::attr;
use crate::value::{Obj, Res, Str, Value};
use crate::vm::{Call, NativeFn, Vm, MAX_STRING};

pub(super) fn init(vm: &mut Vm) {
    let proto = vm.new_object();
    let ctor = vm.new_class("TypedArray", 0, abstract_construct, proto);
    vm.intr.typed_array = ctor;
    vm.intr.typed_array_proto = proto;
    vm.def_fn(ctor, "from", 1, from);
    vm.def_fn(ctor, "of", 0, of);
    vm.def_getter(ctor, sym::SPECIES, species_this);

    let getters: [(&str, NativeFn); 4] = [
        ("buffer", buffer),
        ("byteLength", byte_length),
        ("byteOffset", byte_offset),
        ("length", length),
    ];
    for (name, run) in getters {
        let key = vm.intern(name);
        let getter = vm.def_getter(proto, key, run);
        if key == Atom::LENGTH {
            vm.intr.typed_array_length = getter;
        }
    }
    vm.def_getter(proto, sym::TO_STRING_TAG, tag);
    let methods: [(&str, u8, NativeFn); 29] = [
        ("at", 1, at),
        ("copyWithin", 2, copy_within),
        ("every", 1, every),
        ("fill", 1, fill),
        ("filter", 1, filter),
        ("find", 1, find),
        ("findIndex", 1, find_index),
        ("findLast", 1, find_last),
        ("findLastIndex", 1, find_last_index),
        ("forEach", 1, for_each),
        ("includes", 1, includes),
        ("indexOf", 1, index_of),
        ("join", 1, join),
        ("lastIndexOf", 1, last_index_of),
        ("map", 1, map),
        ("reduce", 1, reduce),
        ("reduceRight", 1, reduce_right),
        ("reverse", 0, reverse),
        ("set", 1, set),
        ("slice", 2, slice),
        ("some", 1, some),
        ("sort", 1, sort),
        ("subarray", 2, subarray),
        ("toLocaleString", 0, to_locale_string),
        ("toReversed", 0, to_reversed),
        ("toSorted", 1, to_sorted),
        ("with", 2, with),
        ("entries", 0, entries),
        ("keys", 0, keys),
    ];
    for (name, n, run) in methods {
        vm.def_fn(proto, name, n, run);
    }
    let values = vm.def_fn(proto, "values", 0, values);
    vm.put_new(proto, sym::ITERATOR, values.into(), attr::HIDDEN);
    // The very same function object as on arrays.
    let to_string = vm.intr.array_to_string;
    if !to_string.is_none() {
        vm.put_new(proto, Atom::TO_STRING, to_string.into(), attr::HIDDEN);
    }

    for kind in ElemKind::ALL {
        let p = vm.new_with(proto, Kind::PLAIN);
        let f = vm.def_class(kind.name(), 3, construct, p);
        set_data(vm, f, kind as u32);
        let _ = vm.set_proto(f, Some(ctor));
        let size = Value::from_usize(kind.size());
        vm.def_value(f, "BYTES_PER_ELEMENT", size, 0);
        vm.def_value(p, "BYTES_PER_ELEMENT", size, 0);
        vm.typed_protos.push(p);
        vm.typed_ctors.push(f);
    }
}

// ---- Looking at the receiver ----

/// A typed array that was in order when it was looked at.
#[derive(Clone, Copy)]
pub(super) struct Seen {
    pub obj: Obj,
    pub t: TypedData,
    pub len: usize,
}

/// The receiver as a typed array in any state.
#[inline]
fn typed(vm: &mut Vm, v: Value) -> Res<(Obj, TypedData)> {
    if let Some(o) = v.as_object() {
        if let Some(t) = vm.typed_data(o) {
            return Ok((o, t));
        }
    }
    Err(vm.type_error("this is not a typed array"))
}
fn gone(vm: &mut Vm) -> crate::value::Throw {
    vm.type_error("The typed array is detached or out of bounds")
}
/// `ValidateTypedArray`; with `write` an immutable buffer is refused too.
#[inline]
pub(super) fn validate(vm: &mut Vm, v: Value, write: bool) -> Res<Seen> {
    let (obj, t) = typed(vm, v)?;
    if write && vm.buf(t.buffer).immutable {
        return Err(vm.type_error("The typed array is immutable"));
    }
    match vm.view_len(&t) {
        Some(len) => Ok(Seen { obj, t, len }),
        None => Err(gone(vm)),
    }
}

/// Copies up to `n` elements between two views, converting when their kinds
/// differ, as if through a buffer in between. Clamped to what both have now.
fn copy_elems(
    vm: &mut Vm,
    from: &TypedData,
    start: usize,
    to: &TypedData,
    at: usize,
    n: usize,
) -> Res<()> {
    let have = vm.view_len(from).unwrap_or(0).saturating_sub(start);
    let room = vm.view_len(to).unwrap_or(0).saturating_sub(at);
    let n = n.min(have).min(room);
    if n == 0 || vm.buf(to.buffer).immutable {
        return Ok(());
    }
    let src = from.offset + (start << shift(from.kind));
    let src = src..src + (n << shift(from.kind));
    let dst = to.offset + (at << shift(to.kind));
    let dst = dst..dst + (n << shift(to.kind));
    if from.buffer == to.buffer {
        if codec::same_bytes(from.kind, to.kind) {
            vm.buf_mut(to.buffer).bytes.copy_within(src, dst.start);
        } else {
            vm.reserve(src.len())?;
            let copy = vm.buf(from.buffer).bytes[src].to_vec();
            codec::convert(
                from.kind,
                &copy,
                to.kind,
                &mut vm.buf_mut(to.buffer).bytes[dst],
            );
        }
        return Ok(());
    }
    // Two places of one table cannot be borrowed at once, so the target's
    // bytes step out of it for a moment.
    let mut out = std::mem::take(&mut vm.buf_mut(to.buffer).bytes);
    codec::convert(
        from.kind,
        &vm.buf(from.buffer).bytes[src],
        to.kind,
        &mut out[dst],
    );
    vm.buf_mut(to.buffer).bytes = out;
    Ok(())
}

/// Writes the numbers at the start of a list, and says how many there were:
/// everything up to the first value whose conversion could run a script.
fn store_numbers(vm: &mut Vm, t: &TypedData, at: usize, list: &[Value]) -> usize {
    if t.kind.is_big() {
        return 0;
    }
    let done = list
        .iter()
        .position(|v| !v.is_number())
        .unwrap_or(list.len());
    let bytes = vm.view_bytes_mut(t);
    let from = at.min(bytes.len() >> shift(t.kind)) << shift(t.kind);
    for (d, v) in bytes[from..]
        .chunks_exact_mut(t.kind.size())
        .zip(&list[..done])
    {
        match v.as_int() {
            Some(n) => codec::write_int(t.kind, d, n),
            None => codec::write_num(t.kind, d, v.as_num().unwrap_or(f64::NAN)),
        }
    }
    done
}
fn store_list(vm: &mut Vm, o: Obj, t: &TypedData, list: &[Value]) -> Res<()> {
    let done = store_numbers(vm, t, 0, list);
    let rest = &list[done..];
    // The array these came from may let go of them during a conversion.
    if rest.len() > crate::vm::MANY {
        vm.reserve(size_of_val(rest))?;
    }
    vm.heap.temps.extend(rest.iter().filter(|v| v.is_heap()));
    for (i, &v) in rest.iter().enumerate() {
        let mark = vm.mark();
        vm.typed_set_at(o, done + i, v)?;
        vm.release(mark);
        vm.tick()?;
    }
    Ok(())
}
/// `IteratorToList` for an iterable whose iterator method is known. The
/// values are safe from the collector if `store_list` or a loop that roots
/// them comes next.
fn list_of(vm: &mut Vm, source: Value, method: Value) -> Res<Vec<Value>> {
    if let Some(o) = source.as_object() {
        if vm.iterates_plainly(o) {
            if let Some(list) = vm.plain_copy(o)? {
                return Ok(list);
            }
        }
    }
    let r = vm.iter_from_method(source, method)?;
    let keep = vm.new_array(Vec::new());
    loop {
        let mark = vm.mark();
        let Some(item) = vm.iter_step(&r)? else { break };
        vm.heap.push_elem(keep, item);
        vm.release(mark);
        vm.tick()?;
    }
    let list = vm.heap.take_elems(keep);
    vm.heap.temps.extend(list.iter().filter(|v| v.is_heap()));
    Ok(list)
}

// ---- Making typed arrays ----

fn abstract_construct(vm: &mut Vm, _: &Call) -> Res<Value> {
    Err(vm.type_error("Abstract class TypedArray cannot be constructed directly"))
}

fn proto_for(vm: &mut Vm, new_target: Value, kind: ElemKind) -> Res<Obj> {
    let p = vm.proto_from(new_target, |_| Obj::NONE)?;
    if !p.is_none() {
        return Ok(p);
    }
    let realm = match new_target.as_object() {
        Some(o) => vm.function_realm(o)?,
        None => vm.realm(),
    };
    Ok(vm.in_realm(realm, |vm| vm.typed_protos[kind as usize]))
}
fn make(vm: &mut Vm, proto: Obj, t: TypedData) -> Obj {
    vm.new_with(proto, Kind::Typed(Box::new(t)))
}
/// A zeroed typed array with a buffer of its own.
fn make_new(vm: &mut Vm, proto: Obj, kind: ElemKind, len: usize) -> Res<(Obj, TypedData)> {
    let bytes = vm.alloc_bytes(len.checked_mul(kind.size()).unwrap_or(usize::MAX))?;
    let buffer = vm.new_buffer(bytes);
    let t = TypedData {
        buffer,
        kind,
        offset: 0,
        len: Some(len),
    };
    Ok((make(vm, proto, t), t))
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let kind = ElemKind::ALL[c.data as usize];
    if !c.is_construct() {
        return Err(vm.type_error(&format!("Constructor {} requires 'new'", kind.name())));
    }
    let first = c.arg(vm, 0);
    let Some(source) = first.as_object() else {
        let len = vm.to_index(first)?;
        let proto = proto_for(vm, c.new_target, kind)?;
        return Ok(make_new(vm, proto, kind, len)?.0.into());
    };
    let proto = proto_for(vm, c.new_target, kind)?;
    match &vm.heap.head(source).kind {
        Kind::Typed(t) => {
            let from = **t;
            let Some(len) = vm.view_len(&from) else {
                return Err(gone(vm));
            };
            if from.kind.is_big() != kind.is_big() {
                return Err(vm.type_error("Cannot mix BigInt and other typed arrays"));
            }
            let (o, t) = make_new(vm, proto, kind, len)?;
            copy_elems(vm, &from, 0, &t, 0, len)?;
            return Ok(o.into());
        }
        Kind::Buffer(_) => {
            return over_buffer(vm, proto, kind, source, c.arg(vm, 1), c.arg(vm, 2));
        }
        _ => {}
    }
    if let Some(method) = vm.method(first, sym::ITERATOR)? {
        let list = list_of(vm, first, method)?;
        let (o, t) = make_new(vm, proto, kind, list.len())?;
        store_list(vm, o, &t, &list)?;
        return Ok(o.into());
    }
    let len = to_count(vm.length_of(source)?);
    let (o, _) = make_new(vm, proto, kind, len)?;
    for i in 0..len {
        let mark = vm.mark();
        let v = vm.get_index(source, i as f64)?;
        vm.typed_set_at(o, i, v)?;
        vm.release(mark);
        vm.tick()?;
    }
    Ok(o.into())
}
/// A length as a machine word; one that does not fit fails to be allocated.
fn to_count(x: f64) -> usize {
    if x >= usize::MAX as f64 {
        usize::MAX
    } else {
        x as usize
    }
}

/// `InitializeTypedArrayFromArrayBuffer`
fn over_buffer(
    vm: &mut Vm,
    proto: Obj,
    kind: ElemKind,
    buffer: Obj,
    offset: Value,
    len: Value,
) -> Res<Value> {
    let size = kind.size();
    let offset = vm.to_index(offset)?;
    if offset % size != 0 {
        let text = format!("The offset of {} must be a multiple of {size}", kind.name());
        return Err(vm.range_error(&text));
    }
    let wanted = if len.is_undefined() {
        None
    } else {
        Some(vm.to_index(len)?)
    };
    let b = vm.buf(buffer);
    if b.detached {
        return Err(vm.type_error("The ArrayBuffer is detached"));
    }
    let all = b.bytes.len();
    let len = match wanted {
        Some(n) => {
            let end = n
                .checked_mul(size)
                .and_then(|bytes| bytes.checked_add(offset));
            if end.is_none_or(|end| end > all) {
                return Err(vm.range_error("The typed array does not fit in the buffer"));
            }
            Some(n)
        }
        None if b.max.is_some() => {
            if offset > all {
                return Err(vm.range_error("The offset is outside the buffer"));
            }
            None
        }
        None => {
            if all % size != 0 {
                let text = format!("The buffer's length must be a multiple of {size}");
                return Err(vm.range_error(&text));
            }
            if offset > all {
                return Err(vm.range_error("The offset is outside the buffer"));
            }
            Some((all - offset) / size)
        }
    };
    Ok(make(
        vm,
        proto,
        TypedData {
            buffer,
            kind,
            offset,
            len,
        },
    )
    .into())
}

/// `TypedArrayCreateFromConstructor`
fn create(vm: &mut Vm, ctor: Obj, args: &[Value], write: bool) -> Res<Seen> {
    let made = vm.construct(ctor, args, ctor)?;
    let seen = validate(vm, made, write)?;
    if let [n] = args {
        if n.as_num().is_some_and(|n| (seen.len as f64) < n) {
            return Err(vm.type_error("The constructor made a typed array that is too short"));
        }
    }
    Ok(seen)
}
/// The same for a length and a constructor that a script gave: the engine's
/// own constructors are not really called, since nobody could tell.
fn create_len(vm: &mut Vm, ctor: Obj, len: usize) -> Res<Seen> {
    if let Some(k) = vm.typed_ctors.iter().position(|&f| f == ctor) {
        let proto = vm.typed_protos[k];
        let (obj, t) = make_new(vm, proto, ElemKind::ALL[k], len)?;
        return Ok(Seen { obj, t, len });
    }
    create(vm, ctor, &[Value::from_usize(len)], true)
}
fn same_content(vm: &mut Vm, a: ElemKind, b: ElemKind) -> Res<()> {
    if a.is_big() == b.is_big() {
        Ok(())
    } else {
        Err(vm.type_error("The species constructor made an array of the wrong content type"))
    }
}
/// `TypedArraySpeciesCreate` with a length.
fn species_len(vm: &mut Vm, of: &Seen, len: usize) -> Res<Seen> {
    let default = vm.typed_ctors[of.t.kind as usize];
    let ctor = vm.species(of.obj, default)?;
    let made = create_len(vm, ctor, len)?;
    same_content(vm, of.t.kind, made.t.kind)?;
    Ok(made)
}

fn from(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !vm.is_constructor(c.this) {
        return Err(vm.type_error("this is not a constructor"));
    }
    let Some(ctor) = c.this.as_object() else {
        return Ok(Value::UNDEFINED);
    };
    let mapper = c.arg(vm, 1);
    if !mapper.is_undefined() {
        vm.callable(mapper)?;
    }
    let this = c.arg(vm, 2);
    let source = c.arg(vm, 0);
    if let Some(method) = vm.method(source, sym::ITERATOR)? {
        let list = list_of(vm, source, method)?;
        let out = create_len(vm, ctor, list.len())?;
        if mapper.is_undefined() {
            store_list(vm, out.obj, &out.t, &list)?;
            return Ok(out.obj.into());
        }
        vm.heap.temps.extend(list.iter().filter(|v| v.is_heap()));
        for (i, &v) in list.iter().enumerate() {
            let mark = vm.mark();
            let v = vm.call(mapper, this, &[v, Value::from_usize(i)])?;
            vm.typed_set_at(out.obj, i, v)?;
            vm.release(mark);
            vm.tick()?;
        }
        return Ok(out.obj.into());
    }
    let source = vm.to_object(source)?;
    let len = to_count(vm.length_of(source)?);
    let out = create_len(vm, ctor, len)?;
    for i in 0..len {
        let mark = vm.mark();
        let mut v = vm.get_index(source, i as f64)?;
        if !mapper.is_undefined() {
            v = vm.call(mapper, this, &[v, Value::from_usize(i)])?;
        }
        vm.typed_set_at(out.obj, i, v)?;
        vm.release(mark);
        vm.tick()?;
    }
    Ok(out.obj.into())
}
fn of(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !vm.is_constructor(c.this) {
        return Err(vm.type_error("this is not a constructor"));
    }
    let Some(ctor) = c.this.as_object() else {
        return Ok(Value::UNDEFINED);
    };
    let out = create_len(vm, ctor, c.argc)?;
    let list = c.args(vm);
    store_list(vm, out.obj, &out.t, &list)?;
    Ok(out.obj.into())
}

// ---- Accessors ----

fn buffer(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(typed(vm, c.this)?.1.buffer.into())
}
fn byte_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = typed(vm, c.this)?;
    Ok(Value::from_usize(vm.view_bytes(&t).len()))
}
fn byte_offset(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = typed(vm, c.this)?;
    Ok(Value::from_usize(if vm.view_len(&t).is_some() {
        t.offset
    } else {
        0
    }))
}
fn length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, t) = typed(vm, c.this)?;
    Ok(Value::from_usize(vm.view_len(&t).unwrap_or(0)))
}
fn tag(vm: &mut Vm, c: &Call) -> Res<Value> {
    match c.this.as_object().and_then(|o| vm.typed_data(o)) {
        Some(t) => Ok(vm.new_str(t.kind.name())),
        None => Ok(Value::UNDEFINED),
    }
}

// ---- Iterators ----

fn iterator(vm: &mut Vm, c: &Call, kind: IterKind) -> Res<Value> {
    validate(vm, c.this, false)?;
    Ok(crate::builtins::array::new_array_iterator(vm, c.this, kind))
}
fn keys(vm: &mut Vm, c: &Call) -> Res<Value> {
    iterator(vm, c, IterKind::ArrayKeys)
}
fn values(vm: &mut Vm, c: &Call) -> Res<Value> {
    iterator(vm, c, IterKind::ArrayValues)
}
fn entries(vm: &mut Vm, c: &Call) -> Res<Value> {
    iterator(vm, c, IterKind::ArrayEntries)
}

// ---- Methods that call a function for each element ----

/// Calls the first argument with every element, in either direction, until
/// `each` makes an answer out of index, element and result.
fn walk<T>(
    vm: &mut Vm,
    c: &Call,
    back: bool,
    each: impl Fn(&Vm, usize, Value, Value) -> Option<T>,
) -> Res<Option<T>> {
    let ta = validate(vm, c.this, false)?;
    let f = c.arg(vm, 0);
    vm.callable(f)?;
    let this = c.arg(vm, 1);
    for step in 0..ta.len {
        let i = if back { ta.len - 1 - step } else { step };
        let mark = vm.mark();
        let item = vm.typed_get(ta.obj, i).unwrap_or(Value::UNDEFINED);
        let r = vm.call(f, this, &[item, Value::from_usize(i), c.this])?;
        if let Some(answer) = each(vm, i, item, r) {
            return Ok(Some(answer));
        }
        vm.release(mark);
        vm.tick()?;
    }
    Ok(None)
}
fn every(vm: &mut Vm, c: &Call) -> Res<Value> {
    let failed = walk(vm, c, false, |vm, _, _, r| (!vm.truthy(r)).then_some(()))?;
    Ok(failed.is_none().into())
}
fn some(vm: &mut Vm, c: &Call) -> Res<Value> {
    let found = walk(vm, c, false, |vm, _, _, r| vm.truthy(r).then_some(()))?;
    Ok(found.is_some().into())
}
fn for_each(vm: &mut Vm, c: &Call) -> Res<Value> {
    walk::<()>(vm, c, false, |_, _, _, _| None)?;
    Ok(Value::UNDEFINED)
}
fn find(vm: &mut Vm, c: &Call) -> Res<Value> {
    let found = walk(vm, c, false, |vm, _, item, r| vm.truthy(r).then_some(item))?;
    Ok(found.unwrap_or(Value::UNDEFINED))
}
fn find_last(vm: &mut Vm, c: &Call) -> Res<Value> {
    let found = walk(vm, c, true, |vm, _, item, r| vm.truthy(r).then_some(item))?;
    Ok(found.unwrap_or(Value::UNDEFINED))
}
fn find_index(vm: &mut Vm, c: &Call) -> Res<Value> {
    let found = walk(vm, c, false, |vm, i, _, r| vm.truthy(r).then_some(i))?;
    Ok(found.map_or(Value::int(-1), Value::from_usize))
}
fn find_last_index(vm: &mut Vm, c: &Call) -> Res<Value> {
    let found = walk(vm, c, true, |vm, i, _, r| vm.truthy(r).then_some(i))?;
    Ok(found.map_or(Value::int(-1), Value::from_usize))
}
fn map(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    let f = c.arg(vm, 0);
    vm.callable(f)?;
    let this = c.arg(vm, 1);
    let out = species_len(vm, &ta, ta.len)?;
    for i in 0..ta.len {
        let mark = vm.mark();
        let item = vm.typed_get(ta.obj, i).unwrap_or(Value::UNDEFINED);
        let r = vm.call(f, this, &[item, Value::from_usize(i), c.this])?;
        vm.typed_set_at(out.obj, i, r)?;
        vm.release(mark);
        vm.tick()?;
    }
    Ok(out.obj.into())
}
fn filter(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    let f = c.arg(vm, 0);
    vm.callable(f)?;
    let this = c.arg(vm, 1);
    let mut kept = Vec::new();
    for i in 0..ta.len {
        let mark = vm.mark();
        let item = vm.typed_get(ta.obj, i).unwrap_or(Value::UNDEFINED);
        let r = vm.call(f, this, &[item, Value::from_usize(i), c.this])?;
        let keep = vm.truthy(r);
        vm.release(mark);
        if keep {
            kept.push(item);
            vm.root(item);
        }
        vm.tick()?;
    }
    let out = species_len(vm, &ta, kept.len())?;
    store_list(vm, out.obj, &out.t, &kept)?;
    Ok(out.obj.into())
}
fn fold(vm: &mut Vm, c: &Call, back: bool) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    let f = c.arg(vm, 0);
    vm.callable(f)?;
    let mut steps = 0..ta.len;
    let place = |step: usize| if back { ta.len - 1 - step } else { step };
    let mut so_far = if c.argc > 1 {
        c.arg(vm, 1)
    } else {
        match steps.next() {
            Some(step) => vm
                .typed_get(ta.obj, place(step))
                .unwrap_or(Value::UNDEFINED),
            None => return Err(vm.type_error("Reduce of empty array with no initial value")),
        }
    };
    let mark = vm.mark();
    for step in steps {
        let i = place(step);
        let item = vm.typed_get(ta.obj, i).unwrap_or(Value::UNDEFINED);
        so_far = vm.call(
            f,
            Value::UNDEFINED,
            &[so_far, item, Value::from_usize(i), c.this],
        )?;
        vm.release(mark);
        vm.root(so_far);
        vm.tick()?;
    }
    Ok(so_far)
}
fn reduce(vm: &mut Vm, c: &Call) -> Res<Value> {
    fold(vm, c, false)
}
fn reduce_right(vm: &mut Vm, c: &Call) -> Res<Value> {
    fold(vm, c, true)
}

// ---- Searching ----

fn at(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    let i = vm.to_integer(c.arg(vm, 0))?;
    let i = if i < 0.0 { ta.len as f64 + i } else { i };
    if i < 0.0 || i >= ta.len as f64 {
        return Ok(Value::UNDEFINED);
    }
    Ok(vm.typed_get(ta.obj, i as usize).unwrap_or(Value::UNDEFINED))
}

/// What to look for, or `None` when nothing of this kind can equal `v`.
fn needle(vm: &Vm, kind: ElemKind, v: Value) -> Option<Needle> {
    if !kind.is_big() {
        return codec::needle(kind, v.as_num()?);
    }
    let n = vm.big(v.as_bigint()?);
    let raw = if kind == ElemKind::I64 {
        n.to_i64()?.to_le_bytes()
    } else {
        n.to_u64()?.to_le_bytes()
    };
    Some(Needle::Bytes(raw))
}
/// The first place from `from` on, or the last up to it, that holds `v`.
fn search(vm: &Vm, ta: &Seen, v: Value, from: usize, back: bool, nan: bool) -> Option<usize> {
    let kind = ta.t.kind;
    let wanted = needle(vm, kind, v)?;
    if !nan && matches!(wanted, Needle::NotANumber) {
        return None;
    }
    // A conversion may have grown the array; only its first length counts.
    let bytes = vm.view_bytes(&ta.t);
    let len = (bytes.len() >> shift(kind)).min(ta.len);
    if back {
        let end = from.saturating_add(1).min(len);
        codec::find(kind, &bytes[..end << shift(kind)], &wanted, true)
    } else {
        let start = from.min(len);
        codec::find(
            kind,
            &bytes[start << shift(kind)..len << shift(kind)],
            &wanted,
            false,
        )
        .map(|i| i + start)
    }
}
/// Where a forward search starts; `None` when that is past the end.
fn start(vm: &mut Vm, c: &Call, len: usize) -> Res<Option<usize>> {
    let len = len as f64;
    let n = vm.to_integer(c.arg(vm, 1))?;
    let from = if n < 0.0 { (len + n).max(0.0) } else { n };
    Ok((from < len).then_some(from as usize))
}
fn includes(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    vm.heap.work(ta.len);
    if ta.len == 0 {
        return Ok(Value::FALSE);
    }
    let Some(from) = start(vm, c, ta.len)? else {
        return Ok(Value::FALSE);
    };
    let v = c.arg(vm, 0);
    if v.is_undefined() {
        // Elements that went away in the meantime read as undefined.
        return Ok((vm.view_len(&ta.t).unwrap_or(0) < ta.len).into());
    }
    Ok(search(vm, &ta, v, from, false, true).is_some().into())
}
fn index_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    vm.heap.work(ta.len);
    if ta.len == 0 {
        return Ok(Value::int(-1));
    }
    let Some(from) = start(vm, c, ta.len)? else {
        return Ok(Value::int(-1));
    };
    let v = c.arg(vm, 0);
    Ok(search(vm, &ta, v, from, false, false).map_or(Value::int(-1), Value::from_usize))
}
fn last_index_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    vm.heap.work(ta.len);
    if ta.len == 0 {
        return Ok(Value::int(-1));
    }
    let last = ta.len as f64 - 1.0;
    let n = if c.argc > 1 {
        vm.to_integer(c.arg(vm, 1))?
    } else {
        last
    };
    let from = if n < 0.0 {
        ta.len as f64 + n
    } else {
        n.min(last)
    };
    if from < 0.0 {
        return Ok(Value::int(-1));
    }
    let v = c.arg(vm, 0);
    Ok(search(vm, &ta, v, from as usize, true, false).map_or(Value::int(-1), Value::from_usize))
}

// ---- As text ----

fn too_long(vm: &mut Vm) -> crate::value::Throw {
    vm.range_error("Invalid string length")
}
fn join(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    let sep = c.arg(vm, 0);
    let sep: Str = if sep.is_undefined() {
        vm.heap.char(b',')
    } else {
        vm.to_string(sep)?
    };
    if ta.len == 0 {
        return Ok(vm.new_str(""));
    }
    let gaps = vm.heap.str_len(sep).saturating_mul(ta.len - 1);
    if gaps > MAX_STRING {
        return Err(too_long(vm));
    }
    vm.reserve(gaps.saturating_add(ta.len))?;
    vm.heap.flatten(sep);
    let size = ta.t.kind.size();
    // Numbers are ASCII, so with an ASCII separator the text can be built as
    // a string of bytes. The elements that went away are empty.
    let plain = match vm.heap.peek(sep) {
        View::Latin1(s) if s.is_ascii() => std::str::from_utf8(s).ok(),
        _ => None,
    };
    if let Some(sep) = plain {
        let mut out = String::with_capacity(gaps + ta.len);
        let bytes = vm.view_bytes(&ta.t);
        let mut elems = bytes.chunks_exact(size);
        for i in 0..ta.len {
            if i > 0 {
                out.push_str(sep);
            }
            if let Some(d) = elems.next() {
                codec::push_text(ta.t.kind, d, &mut out);
            }
            if out.len() > MAX_STRING {
                return Err(too_long(vm));
            }
        }
        return Ok(vm.new_latin1(out.into_bytes()));
    }
    let gap = vm.heap.peek(sep).to_units();
    let mut out: Vec<u16> = Vec::with_capacity(gaps + ta.len);
    let mut text = String::new();
    let mut elems = vm.view_bytes(&ta.t).chunks_exact(size);
    for i in 0..ta.len {
        if i > 0 {
            out.extend_from_slice(&gap);
        }
        if let Some(d) = elems.next() {
            text.clear();
            codec::push_text(ta.t.kind, d, &mut text);
            out.extend(text.bytes().map(u16::from));
        }
        if out.len() > MAX_STRING {
            return Err(too_long(vm));
        }
    }
    Ok(vm.new_units(out))
}
fn to_locale_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    let key = vm.intern("toLocaleString");
    let wishes = [c.arg(vm, 0), c.arg(vm, 1)];
    let mut out: Vec<u16> = Vec::new();
    for i in 0..ta.len {
        if i > 0 {
            out.push(u16::from(b','));
        }
        let mark = vm.mark();
        if let Some(item) = vm.typed_get(ta.obj, i) {
            let text = vm.invoke(item, key, &wishes)?;
            let text = vm.to_string(text)?;
            match vm.heap.view(text) {
                View::Latin1(s) => out.extend(s.iter().map(|&b| u16::from(b))),
                View::Wide(s) => out.extend_from_slice(s),
            }
        }
        vm.release(mark);
        vm.tick()?;
        if out.len() > MAX_STRING {
            return Err(too_long(vm));
        }
    }
    Ok(vm.new_units(out))
}

// ---- Moving elements ----

fn fill(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, true)?;
    vm.heap.work(ta.len);
    let kind = ta.t.kind;
    let raw = vm.elem_bytes(kind, c.arg(vm, 0))?;
    let len = ta.len as f64;
    let from = vm.to_relative(c.arg(vm, 1), len, 0.0)? as usize;
    let to = vm.to_relative(c.arg(vm, 2), len, len)? as usize;
    let Some(now) = vm.view_len(&ta.t) else {
        return Err(gone(vm));
    };
    let to = to.min(now);
    if from < to {
        let bytes = &mut vm.view_bytes_mut(&ta.t)[from << shift(kind)..to << shift(kind)];
        codec::fill(kind, bytes, &raw);
    }
    Ok(c.this)
}
fn copy_within(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, true)?;
    vm.heap.work(ta.len);
    let len = ta.len as f64;
    let to = vm.to_relative(c.arg(vm, 0), len, 0.0)? as usize;
    let from = vm.to_relative(c.arg(vm, 1), len, 0.0)? as usize;
    let end = vm.to_relative(c.arg(vm, 2), len, len)? as usize;
    let n = end.saturating_sub(from).min(ta.len - to);
    if n > 0 {
        if vm.view_len(&ta.t).is_none() {
            return Err(gone(vm));
        }
        copy_elems(vm, &ta.t, from, &ta.t, to, n)?;
    }
    Ok(c.this)
}
fn reverse(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, true)?;
    vm.heap.work(ta.len);
    codec::reverse(ta.t.kind, vm.view_bytes_mut(&ta.t));
    Ok(c.this)
}
fn to_reversed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    let (o, t) = copy_of(vm, &ta)?;
    codec::reverse(t.kind, vm.view_bytes_mut(&t));
    Ok(o.into())
}
/// A new array of the same kind and with the same elements.
fn copy_of(vm: &mut Vm, ta: &Seen) -> Res<(Obj, TypedData)> {
    let proto = vm.typed_protos[ta.t.kind as usize];
    let (o, t) = make_new(vm, proto, ta.t.kind, ta.len)?;
    copy_elems(vm, &ta.t, 0, &t, 0, ta.len)?;
    Ok((o, t))
}
fn with(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    let kind = ta.t.kind;
    let i = vm.to_integer(c.arg(vm, 0))?;
    let i = if i < 0.0 { ta.len as f64 + i } else { i };
    let raw = vm.elem_bytes(kind, c.arg(vm, 1))?;
    let now = vm.view_len(&ta.t).unwrap_or(0);
    if i < 0.0 || i >= now as f64 {
        return Err(vm.range_error("Invalid typed array index"));
    }
    let i = i as usize;
    let (o, t) = copy_of(vm, &ta)?;
    if now < ta.len {
        // The conversion shrank the array: the rest is copied as undefined.
        let gap = vm.elem_bytes(kind, Value::UNDEFINED)?;
        codec::fill(kind, &mut vm.view_bytes_mut(&t)[now << shift(kind)..], &gap);
    }
    if let Some(d) = vm.elem_mut(&t, i) {
        d[..kind.size()].copy_from_slice(&raw[..kind.size()]);
    }
    Ok(o.into())
}

fn slice(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ta = validate(vm, c.this, false)?;
    let len = ta.len as f64;
    let from = vm.to_relative(c.arg(vm, 0), len, 0.0)? as usize;
    let to = vm.to_relative(c.arg(vm, 1), len, len)? as usize;
    let n = to.saturating_sub(from);
    let out = species_len(vm, &ta, n)?;
    if n == 0 {
        return Ok(out.obj.into());
    }
    if vm.view_len(&ta.t).is_none() {
        return Err(gone(vm));
    }
    let shared = ta.t.buffer == out.t.buffer;
    if shared && vm.view_bytes(&ta.t).len() + vm.view_bytes(&out.t).len() > 0 {
        // Both look at the same bytes, and the language copies them one after
        // the other, front to back, seeing what it has just written.
        slice_onto_itself(vm, &ta.t, from, &out.t, n);
    } else {
        copy_elems(vm, &ta.t, from, &out.t, 0, n)?;
    }
    Ok(out.obj.into())
}
fn slice_onto_itself(vm: &mut Vm, from: &TypedData, start: usize, to: &TypedData, n: usize) {
    let have = vm.view_len(from).unwrap_or(0).saturating_sub(start);
    let n = n.min(have).min(vm.view_len(to).unwrap_or(0));
    let same = from.kind == to.kind;
    let bytes = &mut vm.buf_mut(to.buffer).bytes;
    let (a, b) = (from.kind.size(), to.kind.size());
    let first = from.offset + start * a;
    if same {
        for i in 0..n * a {
            bytes[to.offset + i] = bytes[first + i];
        }
        return;
    }
    for i in 0..n {
        let one: [u8; 8] = {
            let mut one = [0; 8];
            one[..a].copy_from_slice(&bytes[first + i * a..][..a]);
            one
        };
        codec::convert(
            from.kind,
            &one[..a],
            to.kind,
            &mut bytes[to.offset + i * b..][..b],
        );
    }
}

fn subarray(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, t) = typed(vm, c.this)?;
    let len = vm.view_len(&t).unwrap_or(0) as f64;
    let from = vm.to_relative(c.arg(vm, 0), len, 0.0)?;
    let end = c.arg(vm, 1);
    let offset = Value::num(t.offset as f64 + from * t.kind.size() as f64);
    let count = if t.len.is_none() && end.is_undefined() {
        Value::UNDEFINED
    } else {
        let to = vm.to_relative(end, len, len)?;
        Value::num((to - from).max(0.0))
    };
    let default = vm.typed_ctors[t.kind as usize];
    let ctor = vm.species(o, default)?;
    if ctor == default {
        let proto = vm.typed_protos[t.kind as usize];
        return over_buffer(vm, proto, t.kind, t.buffer, offset, count);
    }
    let args = [t.buffer.into(), offset, count];
    let args = if count.is_undefined() {
        &args[..2]
    } else {
        &args[..]
    };
    let out = create(vm, ctor, args, false)?;
    same_content(vm, t.kind, out.t.kind)?;
    Ok(out.obj.into())
}

fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, t) = typed(vm, c.this)?;
    if vm.buf(t.buffer).immutable {
        return Err(vm.type_error("The typed array is immutable"));
    }
    let offset = vm.to_integer(c.arg(vm, 1))?;
    if offset < 0.0 {
        return Err(vm.range_error("The offset is negative"));
    }
    let Some(room) = vm.view_len(&t) else {
        return Err(gone(vm));
    };
    let source = c.arg(vm, 0);
    if let Some(from) = source.as_object().and_then(|s| vm.typed_data(s)) {
        let Some(n) = vm.view_len(&from) else {
            return Err(gone(vm));
        };
        if from.kind.is_big() != t.kind.is_big() {
            return Err(vm.type_error("Cannot mix BigInt and other typed arrays"));
        }
        if n as f64 + offset > room as f64 {
            return Err(vm.range_error("The source is too large"));
        }
        copy_elems(vm, &from, 0, &t, offset as usize, n)?;
        return Ok(Value::UNDEFINED);
    }
    let source = vm.to_object(source)?;
    let n = vm.length_of(source)?;
    if n + offset > room as f64 {
        return Err(vm.range_error("The source is too large"));
    }
    let (n, at) = (n as usize, offset as usize);
    let mut done = 0;
    let ob = vm.heap.obj(source);
    if matches!(ob.kind, Kind::Array(_)) && ob.sparse.is_none() && !ob.has(flag::EXOTIC) {
        // An array of numbers is read where it stands. The list steps out of
        // the table meanwhile and goes back before anything else can run.
        let list = vm.heap.take_elems(source);
        done = store_numbers(vm, &t, at, &list[..n.min(list.len())]);
        vm.heap.give_elems(source, list);
    }
    for i in done..n {
        let mark = vm.mark();
        let v = vm.get_index(source, i as f64)?;
        vm.typed_set_at(o, at + i, v)?;
        vm.release(mark);
        vm.tick()?;
    }
    Ok(Value::UNDEFINED)
}

// ---- Sorting ----

fn comparator(vm: &mut Vm, c: &Call) -> Res<Option<Value>> {
    let f = c.arg(vm, 0);
    if f.is_undefined() {
        return Ok(None);
    }
    if !vm.is_callable(f) {
        return Err(vm.type_error("The comparison function must be a function or undefined"));
    }
    Ok(Some(f))
}
fn sort(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = comparator(vm, c)?;
    let ta = validate(vm, c.this, true)?;
    vm.heap.work(ta.len);
    sort_into(vm, &ta, ta.obj, &ta.t, f)?;
    Ok(c.this)
}
fn to_sorted(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = comparator(vm, c)?;
    let ta = validate(vm, c.this, false)?;
    let (o, t) = copy_of(vm, &ta)?;
    sort_into(
        vm,
        &Seen {
            obj: o,
            t,
            len: ta.len,
        },
        o,
        &t,
        f,
    )?;
    Ok(o.into())
}
fn sort_into(vm: &mut Vm, ta: &Seen, out: Obj, t: &TypedData, f: Option<Value>) -> Res<()> {
    let Some(f) = f else {
        vm.reserve(ta.len << shift(t.kind))?;
        codec::sort(t.kind, vm.view_bytes_mut(t));
        return Ok(());
    };
    vm.reserve(ta.len.saturating_mul(16))?;
    let mut list = Vec::with_capacity(ta.len);
    for i in 0..ta.len {
        list.push(vm.typed_get(ta.obj, i).unwrap_or(Value::UNDEFINED));
    }
    let list = merge_sort(vm, list, f)?;
    // Storing its own elements back converts nothing, so no script runs here.
    store_list(vm, out, t, &list)
}
/// Whether the function puts `a` after `b`.
fn after(vm: &mut Vm, f: Value, a: Value, b: Value) -> Res<bool> {
    let mark = vm.mark();
    let r = vm.call(f, Value::UNDEFINED, &[a, b])?;
    let r = vm.to_number(r)?;
    vm.release(mark);
    vm.tick()?;
    Ok(r > 0.0)
}
/// A stable sort that can fail half way: runs of one, two, four and so on are
/// merged. Runs that already follow each other cost one comparison.
fn merge_sort(vm: &mut Vm, mut list: Vec<Value>, f: Value) -> Res<Vec<Value>> {
    let len = list.len();
    let mut next = Vec::with_capacity(len);
    let mut run = 1;
    while run < len {
        next.clear();
        let mut at = 0;
        while at < len {
            let middle = (at + run).min(len);
            let end = middle.saturating_add(run).min(len);
            let (mut i, mut j) = (at, middle);
            if j < end && after(vm, f, list[middle - 1], list[middle])? {
                while i < middle && j < end {
                    if after(vm, f, list[i], list[j])? {
                        next.push(list[j]);
                        j += 1;
                    } else {
                        next.push(list[i]);
                        i += 1;
                    }
                }
            }
            next.extend_from_slice(&list[i..middle]);
            next.extend_from_slice(&list[j..end]);
            at = end;
        }
        std::mem::swap(&mut list, &mut next);
        run = run.saturating_mul(2);
    }
    Ok(list)
}
