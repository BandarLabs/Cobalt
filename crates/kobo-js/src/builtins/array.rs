//! `Array`, its prototype and the array iterator.
//!
//! Every method is written once as the language describes it, with indices as
//! whole numbers up to 2^53 and every read, write and delete going through the
//! object model, and most have a shorter way in front for the arrays programs
//! really use. The shorter way is only taken when nobody could tell: see
//! [`plain`] for reading and [`open`] for writing.

use super::round::{self, Kind as Loop, Start};
use crate::atom::{sym, Atom, View};
use crate::code::{ArgsObject, Op};
use crate::data::{IterData, IterKind, Kind};
use crate::heap::{flag, Ob};
use crate::number;
use crate::shape::attr;
use crate::value::{Obj, Res, Str, Throw, Value};
use crate::vm::{Call, IterRec, Vm, MAX_SAFE, MAX_STRING};
use std::cmp::Ordering;

/// Any of these and writing elements is more than writing to a list.
pub(crate) const BARS: u16 = flag::NOT_EXTENSIBLE
    | flag::SEALED_ELEMS
    | flag::FROZEN_ELEMS
    | flag::FIXED_LENGTH
    | flag::EXOTIC;
/// Indices from here on are not index atoms but names in the shape.
const FAR: u64 = 1 << 31;
/// `new Array(n)` makes its places at once up to this many, because the next
/// thing a script does is fill them in, perhaps from the back.
const PREFILL: u32 = 1 << 16;
const MAX_LEN: u64 = MAX_SAFE as u64;

// ---- Small tools ----

/// An index as a value.
#[inline(always)]
fn idx(k: u64) -> Value {
    if k <= i32::MAX as u64 {
        Value::int(k as i32)
    } else {
        Value::double(k as f64)
    }
}
#[inline(always)]
fn key(vm: &mut Vm, k: u64) -> Atom {
    if k < FAR {
        Atom::from_index(k as u32)
    } else {
        vm.index_key(k as f64)
    }
}
/// The element, when it is there and reading it runs nothing.
#[inline(always)]
fn elem(ob: Ob, k: u64) -> Option<Value> {
    if ob.has(flag::EXOTIC) || k >= FAR {
        return None;
    }
    match ob.elems().get(k as usize) {
        Some(&v) if !v.is_empty() => Some(v),
        _ => None,
    }
}
/// Nothing on the prototypes has an index, so a hole reads as undefined and
/// filling one in is an ordinary write.
#[inline]
fn bare(vm: &Vm, o: Obj) -> bool {
    let mut p = vm.heap.shapes.proto(vm.heap.obj(o).shape);
    while !p.is_none() {
        let ob = vm.heap.obj(p);
        if ob.has(flag::EXOTIC) || !ob.elems().is_empty() || ob.sparse.is_some() {
            return false;
        }
        p = vm.heap.shapes.proto(ob.shape);
    }
    true
}
/// An array whose elements, holes included, can be read straight from `elems`
/// without anybody noticing. One long enough to have elements among its names
/// is not.
#[inline]
fn plain(vm: &Vm, o: Obj) -> bool {
    let ob = vm.heap.obj(o);
    matches!(ob.kind, Kind::Array(len) if u64::from(len) <= FAR)
        && !ob.has(flag::EXOTIC)
        && ob.sparse.is_none()
        && bare(vm, o)
}
/// The length of an array that can be read and written straight in `elems`.
/// There may still be holes behind the end of `elems`.
#[inline]
fn open(vm: &Vm, o: Obj) -> Option<usize> {
    let ob = vm.heap.obj(o);
    let Kind::Array(len) = ob.kind else {
        return None;
    };
    (ob.flags & BARS == 0 && u64::from(len) <= FAR && ob.sparse.is_none() && bare(vm, o))
        .then_some(len as usize)
}
/// The same, with `elems` holding every place up to the length. A few holes
/// missing at the end are written down first.
#[inline]
fn open_full(vm: &mut Vm, o: Obj) -> Option<usize> {
    let len = open(vm, o)?;
    let have = vm.heap.obj(o).elems().len();
    if have == len {
        return Some(len);
    }
    if len - have > 4096 {
        return None;
    }
    vm.heap.pad_elems(o, len);
    Some(len)
}
#[inline(always)]
fn set_len(vm: &mut Vm, o: Obj, len: usize) {
    if let Kind::Array(n) = &mut vm.heap.obj_mut(o).kind {
        *n = len as u32;
    }
}
/// Counts what a change to `elems` added to the memory in use.
#[inline]
fn note_growth(vm: &mut Vm, o: Obj, before: usize) {
    let now = vm.heap.obj(o).room();
    if now > before {
        vm.heap.note((now - before) * 8);
    }
}

/// `this` as an object, and its length.
#[inline]
fn this_len(vm: &mut Vm, c: &Call) -> Res<(Obj, u64)> {
    let o = vm.to_object(c.this)?;
    vm.root(o.into());
    let len = vm.length_of(o)? as u64;
    Ok((o, len))
}
#[inline]
fn callback(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = c.arg(vm, 0);
    vm.callable(f)
}
/// There is nothing at `k`, and nobody has to be asked.
#[inline]
fn absent(vm: &Vm, o: Obj, k: u64) -> bool {
    if k < FAR {
        plain(vm, o)
    } else {
        far_absent(vm, o, k)
    }
}
/// `Get`
#[inline]
pub(crate) fn fetch(vm: &mut Vm, o: Obj, k: u64) -> Res<Value> {
    if let Some(v) = elem(vm.heap.obj(o), k) {
        return Ok(vm.root(v));
    }
    if absent(vm, o, k) {
        return Ok(Value::UNDEFINED);
    }
    let key = key(vm, k);
    vm.get(o, key)
}
/// `HasProperty` and then `Get`.
#[inline]
fn present(vm: &mut Vm, o: Obj, k: u64) -> Res<Option<Value>> {
    if let Some(v) = elem(vm.heap.obj(o), k) {
        return Ok(Some(vm.root(v)));
    }
    if absent(vm, o, k) {
        return Ok(None);
    }
    let key = key(vm, k);
    vm.probe(o, key)
}
/// The first element from `k` on that exists, leaving its index in `k`.
#[inline]
pub(crate) fn next_present(vm: &mut Vm, o: Obj, k: &mut u64, len: u64) -> Res<Option<Value>> {
    if *k < len {
        if let Some(v) = elem(vm.heap.obj(o), *k) {
            return Ok(Some(vm.root(v)));
        }
    }
    next_present_slow(vm, o, k, len)
}
fn next_present_slow(vm: &mut Vm, o: Obj, k: &mut u64, len: u64) -> Res<Option<Value>> {
    let mark = vm.mark();
    while *k < len {
        let next = skip_holes(vm, o, *k, len, true);
        if next > *k {
            *k = next;
            continue;
        }
        if let Some(v) = present(vm, o, *k)? {
            return Ok(Some(v));
        }
        vm.release(mark);
        vm.tick()?;
        *k += 1;
    }
    Ok(None)
}
/// The same backwards: the last one before `k`, which becomes its index.
pub(crate) fn present_before(vm: &mut Vm, o: Obj, k: &mut u64) -> Res<Option<Value>> {
    while *k > 0 {
        *k -= 1;
        if let Some(v) = present(vm, o, *k)? {
            return Ok(Some(v));
        }
        vm.tick()?;
    }
    Ok(None)
}
/// The next index from `k` on that may have something, so that an array with
/// four billion places and two elements takes two steps. `chain` asks for the
/// prototypes to be looked at as well.
fn skip_holes(vm: &mut Vm, o: Obj, k: u64, len: u64, chain: bool) -> u64 {
    let ob = vm.heap.obj(o);
    if ob.has(flag::EXOTIC) || (chain && !bare(vm, o)) {
        return k;
    }
    if k < FAR {
        let found = match &ob.sparse {
            Some(s) => s.range(k as u32..).next().map(|(&i, _)| u64::from(i)),
            None => ob
                .elems()
                .get(k as usize..)
                .and_then(|s| s.iter().position(|v| !v.is_empty()))
                .map(|i| k + i as u64),
        };
        if let Some(i) = found {
            return i.min(len);
        }
        if len <= FAR {
            return len;
        }
    }
    let from = k.max(FAR);
    let mut next = len;
    let mut at = o;
    loop {
        let shape = vm.heap.obj(at).shape;
        // Indexes this large are names like any other, so all are looked at.
        let names = vm.heap.shapes.get(shape).count as usize;
        vm.took(names >> 3);
        for (_, p) in vm.heap.shapes.props(shape) {
            if let Some(i) = far_index(vm, p.key) {
                if i >= from {
                    next = next.min(i);
                }
            }
        }
        at = vm.heap.shapes.proto(shape);
        if !chain || at.is_none() {
            return next;
        }
    }
}
/// The index a name in a shape spells: one of [`FAR`] or more.
fn far_index(vm: &Vm, key: Atom) -> Option<u64> {
    if key.is_none() || key.is_symbol() || key.is_index() {
        return None;
    }
    let name = vm.heap.atoms.string(key).view();
    if !(10..=16).contains(&name.len()) || !(49..58).contains(&name.at(0)) {
        return None;
    }
    name.units().try_fold(0_u64, |n, u| {
        (48..58).contains(&u).then(|| n * 10 + u64::from(u - 48))
    })
}
/// Whether an index from [`FAR`] on is on none of the objects a read would
/// ask, found out without making a name of it: a loop over the length alone
/// would otherwise fill the memory with names.
fn far_absent(vm: &Vm, o: Obj, k: u64) -> bool {
    let mut at = o;
    while !at.is_none() {
        let ob = vm.heap.obj(at);
        if ob.has(flag::EXOTIC) {
            return false;
        }
        at = vm.heap.shapes.proto(ob.shape);
    }
    let name = k.to_string();
    vm.heap.atoms.find(View::Latin1(name.as_bytes())).is_none()
}
#[inline]
fn put(vm: &mut Vm, o: Obj, k: u64, v: Value) -> Res<()> {
    let key = key(vm, k);
    vm.set(o, key, v)
}
#[inline]
fn remove(vm: &mut Vm, o: Obj, k: u64) -> Res<()> {
    let key = key(vm, k);
    vm.delete_or_throw(o, key)
}
fn put_length(vm: &mut Vm, o: Obj, len: u64) -> Res<()> {
    let ob = vm.heap.obj(o);
    if let Kind::Array(now) = ob.kind {
        // Growing, or cutting off nothing but holes.
        let nothing_lost = u64::from(now) <= len
            || (u64::from(now) <= FAR && ob.sparse.is_none() && ob.elems().len() as u64 <= len);
        if ob.flags & BARS == 0 && nothing_lost && len <= u64::from(u32::MAX) {
            set_len(vm, o, len as usize);
            return Ok(());
        }
    }
    vm.set(o, Atom::LENGTH, idx(len))
}
/// A relative index within `0..=len`.
#[inline]
fn relative(vm: &mut Vm, v: Value, len: u64, missing: u64) -> Res<u64> {
    Ok(vm.to_relative(v, len as f64, missing as f64)? as u64)
}
fn too_long(vm: &mut Vm) -> Throw {
    vm.type_error("The array would be longer than an array can be")
}

// ---- Making arrays ----

/// `ArrayCreate` with the engine's own prototype.
fn create(vm: &mut Vm, len: u64) -> Res<Obj> {
    if len > u64::from(u32::MAX) {
        return Err(vm.range_error("Invalid array length"));
    }
    let a = vm.new_array(Vec::new());
    set_len(vm, a, len as usize);
    Ok(a)
}

/// Where a method puts its result.
pub(crate) struct Out {
    pub a: Obj,
    /// Made here, an ordinary array no script has seen yet.
    pub ours: bool,
}
impl Out {
    fn new(vm: &mut Vm, len: u64) -> Res<Out> {
        Ok(Out {
            a: create(vm, len)?,
            ours: true,
        })
    }
    /// `CreateDataPropertyOrThrow`, with rising indices.
    #[inline]
    pub fn put(&self, vm: &mut Vm, k: u64, v: Value) -> Res<()> {
        if self.ours && k < u64::from(u32::MAX) {
            let ob = vm.heap.obj(self.a);
            let n = ob.elems().len() as u64;
            // A few holes are cheaper to write down than to leave out.
            if ob.sparse.is_none() && k >= n && k - n <= 64 {
                for _ in n..k {
                    vm.heap.push_elem(self.a, Value::EMPTY);
                }
                vm.heap.push_elem(self.a, v);
                if let Kind::Array(len) = &mut vm.heap.obj_mut(self.a).kind {
                    *len = (*len).max(k as u32 + 1);
                }
                return Ok(());
            }
        }
        let key = key(vm, k);
        vm.create_data_or_throw(self.a, key, v)
    }
    /// Appends a run of values in one go when the array is ours and this is
    /// where its elements end.
    fn put_all(&self, vm: &mut Vm, k: u64, values: &[Value]) -> Res<bool> {
        let ob = vm.heap.obj(self.a);
        let end = k + values.len() as u64;
        if !self.ours || ob.sparse.is_some() || ob.elems().len() as u64 != k || end >= FAR {
            return Ok(false);
        }
        vm.reserve(values.len() * 8)?;
        let before = vm.heap.obj(self.a).room();
        vm.heap.elems_mut(self.a).extend_from_slice(values);
        let ob = vm.heap.obj_mut(self.a);
        if let Kind::Array(len) = &mut ob.kind {
            *len = (*len).max(end as u32);
        }
        note_growth(vm, self.a, before);
        Ok(true)
    }
    fn room(&self, vm: &mut Vm, n: usize) -> Res<()> {
        if self.ours {
            vm.reserve(n * 8)?;
            if n > crate::heap::INSIDE {
                vm.heap.elems_mut(self.a).reserve_exact(n);
                vm.heap.note(n * 8);
            }
        }
        Ok(())
    }
}

/// Whether `ArraySpeciesCreate` would find nothing but the engine's own
/// `Array`.
fn plain_species(vm: &mut Vm, o: Obj) -> bool {
    let ob = vm.heap.obj(o);
    let shape = ob.shape;
    let ap = vm.intr.array_proto;
    if !matches!(ob.kind, Kind::Array(_))
        || ob.has(flag::EXOTIC)
        || vm.heap.shapes.proto(shape) != ap
    {
        return false;
    }
    if vm.heap.shapes.get(shape).count > 0
        && vm.heap.shapes.find(shape, Atom::CONSTRUCTOR).is_some()
    {
        return false;
    }
    let array = vm.intr.array;
    if vm.own_data(ap, Atom::CONSTRUCTOR) != Some(array.into()) {
        return false;
    }
    let shape = vm.heap.obj(array).shape;
    let Some((slot, attrs)) = vm.heap.shapes.find_quick(shape, sym::SPECIES) else {
        return false;
    };
    if attrs & attr::ACCESSOR == 0 {
        return false;
    }
    let pair = vm.heap.obj(array).slot(slot).as_env();
    pair.is_some_and(|e| vm.heap.env(e).get(0) == vm.intr.array_species.into())
}
/// `ArraySpeciesCreate`
fn species_new(vm: &mut Vm, o: Obj, len: u64) -> Res<Out> {
    if plain_species(vm, o) || !vm.is_array(o.into())? {
        return Out::new(vm, len);
    }
    let mut c = vm.get(o, Atom::CONSTRUCTOR)?;
    if let Some(ctor) = c.as_object() {
        // The `Array` of another realm stands for that of this one.
        if vm.is_constructor(c) {
            let realm = vm.function_realm(ctor)?;
            if realm != vm.realm() && ctor == vm.intrinsics_of(realm).array {
                return Out::new(vm, len);
            }
        }
        c = vm.get(ctor, sym::SPECIES)?;
        if c.is_null() {
            c = Value::UNDEFINED;
        }
    }
    if c.is_undefined() {
        return Out::new(vm, len);
    }
    match c.as_object() {
        Some(ctor) if vm.is_constructor(c) => {
            let a = vm.construct(ctor, &[idx(len)], ctor)?;
            Ok(Out {
                a: vm.to_object(a)?,
                ours: false,
            })
        }
        _ => Err(vm.type_error("The array's species is not a constructor")),
    }
}
/// The result object of `Array.of` and `Array.from`: made by `this` when that
/// is a constructor.
fn made_by(vm: &mut Vm, this: Value, len: Option<u64>) -> Res<Out> {
    if this != Value::object(vm.intr.array) && vm.is_constructor(this) {
        if let Some(ctor) = this.as_object() {
            let args = [idx(len.unwrap_or(0))];
            let a = vm.construct(ctor, if len.is_some() { &args } else { &[] }, ctor)?;
            return Ok(Out {
                a: vm.to_object(a)?,
                ours: false,
            });
        }
    }
    Out::new(vm, len.unwrap_or(0))
}

/// `Array(...)` and `new Array(...)`
fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = vm.proto_from(c.new_target, |i| i.array_proto)?;
    let mut elems = Vec::new();
    let mut len = c.argc as u32;
    let first = c.arg(vm, 0);
    match first.as_num() {
        Some(x) if c.argc == 1 => {
            len = x as u32;
            if f64::from(len) != x {
                return Err(vm.range_error("Invalid array length"));
            }
            if len <= PREFILL {
                elems = vec![Value::EMPTY; len as usize];
            }
        }
        _ => elems = c.args(vm),
    }
    vm.heap.note(elems.capacity() * 8);
    let a = vm.new_with(proto, Kind::Array(len));
    vm.heap.give_elems(a, elems);
    Ok(a.into())
}

fn is_array(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    Ok(vm.is_array(v)?.into())
}

fn species_getter(_: &mut Vm, c: &Call) -> Res<Value> {
    Ok(c.this)
}

fn of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let out = made_by(vm, c.this, Some(c.argc as u64))?;
    if out.ours {
        let args = c.args(vm);
        out.put_all(vm, 0, &args)?;
        return Ok(out.a.into());
    }
    for i in 0..c.argc {
        let v = c.arg(vm, i);
        out.put(vm, i as u64, v)?;
    }
    vm.set(out.a, Atom::LENGTH, idx(c.argc as u64))?;
    Ok(out.a.into())
}

fn from(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (items, mapper, this_arg) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let mapping = !mapper.is_undefined();
    if mapping {
        vm.callable(mapper)?;
    }
    let method = vm.method(items, sym::ITERATOR)?;
    if let Some(method) = method {
        let out = made_by(vm, c.this, None)?;
        if out.ours && method == Value::object(vm.intr.array_values) {
            if let Some(o) = items.as_object().filter(|&o| plain(vm, o)) {
                if vm.iterates_plainly(o) {
                    return from_array(vm, &out, o, mapper, this_arg);
                }
            }
        }
        let rec = vm.iter_from_method(items, method)?;
        let mut k = 0;
        loop {
            let mark = vm.mark();
            let Some(v) = vm.iter_step(&rec)? else {
                put_length(vm, out.a, k)?;
                return Ok(out.a.into());
            };
            if let Err(t) = map_into(vm, &out, k, v, mapper, this_arg) {
                return vm.iter_close(&rec, Err(t));
            }
            vm.release(mark);
            k += 1;
        }
    }
    let like = vm.to_object(items)?;
    let len = vm.length_of(like)? as u64;
    let out = made_by(vm, c.this, Some(len))?;
    let mut k = 0;
    while k < len {
        let mark = vm.mark();
        let v = fetch(vm, like, k)?;
        map_into(vm, &out, k, v, mapper, this_arg)?;
        vm.release(mark);
        vm.tick()?;
        k += 1;
    }
    put_length(vm, out.a, len)?;
    Ok(out.a.into())
}
#[inline]
fn map_into(vm: &mut Vm, out: &Out, k: u64, v: Value, mapper: Value, this: Value) -> Res<()> {
    let v = if mapper.is_undefined() {
        v
    } else {
        vm.call(mapper, this, &[v, idx(k)])?
    };
    out.put(vm, k, v)
}
/// `Array.from` over an array nobody has taught another way to iterate.
fn from_array(vm: &mut Vm, out: &Out, o: Obj, mapper: Value, this: Value) -> Res<Value> {
    if mapper.is_undefined() {
        let mut elems = vm.heap.obj(o).elems().to_vec();
        let Kind::Array(len) = vm.heap.obj(o).kind else {
            return Ok(out.a.into());
        };
        vm.reserve(len as usize * 8)?;
        for v in &mut elems {
            if v.is_empty() {
                *v = Value::UNDEFINED;
            }
        }
        elems.resize(len as usize, Value::UNDEFINED);
        vm.heap.note(elems.capacity() * 8);
        vm.heap.give_elems(out.a, elems);
        set_len(vm, out.a, len as usize);
        return Ok(out.a.into());
    }
    // The mapping function may change the array, and an iterator would see it.
    let mut k = 0;
    while k < vm.length_of(o)? as u64 {
        let mark = vm.mark();
        let v = fetch(vm, o, k)?;
        map_into(vm, out, k, v, mapper, this)?;
        vm.release(mark);
        k += 1;
    }
    Ok(out.a.into())
}

// ---- Array.fromAsync ----
//
// The language describes this one as an async function. It is a state machine
// here: everything it needs to remember is in the elements of a hidden array,
// and each `await` leaves the number of the step to go on with.

mod slot {
    pub const STEP: usize = 0;
    pub const PROMISE: usize = 1;
    pub const TARGET: usize = 2;
    pub const ITER: usize = 3;
    pub const NEXT: usize = 4;
    pub const MAPPER: usize = 5;
    pub const THIS: usize = 6;
    pub const K: usize = 7;
    pub const LEN: usize = 8;
    /// The array-like object, when there is no iterator.
    pub const LIKE: usize = 9;
    pub const FULFILLED: usize = 10;
    pub const REJECTED: usize = 11;
    /// What to fail with once the iterator has been closed.
    pub const ERROR: usize = 12;
    pub const COUNT: usize = 13;
}
#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// Ask the iterator for its next result.
    Ask,
    /// The result has arrived.
    Result,
    /// The iterator's value, mapped if need be, has arrived.
    Store,
    /// `return` has answered.
    Closed,
    /// Read the next element of an array-like object.
    Read,
    Element,
    Mapped,
}
impl Step {
    const ALL: [Step; 7] = [
        Step::Ask,
        Step::Result,
        Step::Store,
        Step::Closed,
        Step::Read,
        Step::Element,
        Step::Mapped,
    ];
}

fn state(vm: &Vm, st: Obj, i: usize) -> Value {
    vm.heap.obj(st).elems().get(i).copied().unwrap_or_default()
}
fn set_state(vm: &mut Vm, st: Obj, i: usize, v: Value) {
    if let Some(place) = vm.heap.elem_mut(st, i) {
        *place = v;
    }
}

fn from_async(vm: &mut Vm, c: &Call) -> Res<Value> {
    let promise = vm.new_promise();
    let st = vm.new_array(vec![Value::UNDEFINED; slot::COUNT]);
    set_state(vm, st, slot::PROMISE, promise.into());
    let done = from_async_start(vm, c, st);
    from_async_end(vm, st, done)?;
    Ok(promise.into())
}
/// Turns a failure into a rejection.
fn from_async_end(vm: &mut Vm, st: Obj, done: Res<()>) -> Res<()> {
    match done {
        Err(t) if !t.is_stopped() => {
            vm.root(t.0);
            if let Some(p) = state(vm, st, slot::PROMISE).as_object() {
                vm.reject_promise(p, t.0);
            }
            Ok(())
        }
        other => other,
    }
}
fn from_async_start(vm: &mut Vm, c: &Call, st: Obj) -> Res<()> {
    let (items, mapper) = (c.arg(vm, 0), c.arg(vm, 1));
    if !mapper.is_undefined() {
        vm.callable(mapper)?;
    }
    let ids = [vm.captured(c, 0), vm.captured(c, 1)].map(|v| v.as_index().unwrap_or(0));
    for (i, id) in ids.into_iter().enumerate() {
        let f = vm.new_closure(id, vec![st.into()]);
        set_state(vm, st, slot::FULFILLED + i, f.into());
    }
    set_state(vm, st, slot::MAPPER, mapper);
    let this_arg = c.arg(vm, 2);
    set_state(vm, st, slot::THIS, this_arg);
    set_state(vm, st, slot::K, Value::ZERO);

    let rec = match vm.method(items, sym::ASYNC_ITERATOR)? {
        Some(m) => Some(vm.iter_from_method(items, m)?),
        None => match vm.method(items, sym::ITERATOR)? {
            Some(m) => {
                let sync = vm.iter_from_method(items, m)?;
                Some(super::iterator::async_from_sync(vm, sync)?)
            }
            None => None,
        },
    };
    if let Some(IterRec { iter, next }) = rec {
        set_state(vm, st, slot::ITER, iter);
        set_state(vm, st, slot::NEXT, next);
        let out = made_by(vm, c.this, None)?;
        set_state(vm, st, slot::TARGET, out.a.into());
        return from_async_run(vm, st, Step::Ask, Value::UNDEFINED);
    }
    let like = vm.to_object(items)?;
    set_state(vm, st, slot::LIKE, like.into());
    let len = vm.length_of(like)?;
    set_state(vm, st, slot::LEN, Value::num(len));
    let out = made_by(vm, c.this, Some(len as u64))?;
    set_state(vm, st, slot::TARGET, out.a.into());
    from_async_run(vm, st, Step::Read, Value::UNDEFINED)
}
fn from_async_wait(vm: &mut Vm, st: Obj, step: Step, v: Value) -> Res<()> {
    let p = vm.promise_resolve(v)?;
    set_state(vm, st, slot::STEP, Value::int(step as i32));
    let (yes, no) = (
        state(vm, st, slot::FULFILLED),
        state(vm, st, slot::REJECTED),
    );
    vm.perform_then(p, yes, no, Value::UNDEFINED);
    Ok(())
}
/// Goes on until something has to be waited for. `v` is what was waited for.
fn from_async_run(vm: &mut Vm, st: Obj, mut step: Step, mut v: Value) -> Res<()> {
    let Some(target) = state(vm, st, slot::TARGET).as_object() else {
        return Ok(());
    };
    let mapper = state(vm, st, slot::MAPPER);
    let this = state(vm, st, slot::THIS);
    loop {
        let k = state(vm, st, slot::K).as_num().unwrap_or(0.0) as u64;
        match step {
            Step::Ask => {
                let r = vm.call(state(vm, st, slot::NEXT), state(vm, st, slot::ITER), &[])?;
                return from_async_wait(vm, st, Step::Result, r);
            }
            Step::Result => {
                let Some(res) = v.as_object() else {
                    return Err(vm.type_error("The iterator result is not an object"));
                };
                let done = vm.get(res, Atom::DONE)?;
                if vm.truthy(done) {
                    return from_async_finish(vm, st, target, k);
                }
                v = vm.get(res, Atom::VALUE)?;
                step = Step::Store;
                if !mapper.is_undefined() {
                    let waiting = match vm.call(mapper, this, &[v, idx(k)]) {
                        Ok(m) => from_async_wait(vm, st, Step::Store, m),
                        Err(t) => Err(t),
                    };
                    return match waiting {
                        Ok(()) => Ok(()),
                        Err(t) => from_async_close(vm, st, t),
                    };
                }
            }
            Step::Store => {
                let key = key(vm, k);
                if let Err(t) = vm.create_data_or_throw(target, key, v) {
                    return from_async_close(vm, st, t);
                }
                set_state(vm, st, slot::K, idx(k + 1));
                step = Step::Ask;
            }
            Step::Closed => return Err(Throw(state(vm, st, slot::ERROR))),
            Step::Read => {
                if k >= state(vm, st, slot::LEN).as_num().unwrap_or(0.0) as u64 {
                    return from_async_finish(vm, st, target, k);
                }
                let Some(like) = state(vm, st, slot::LIKE).as_object() else {
                    return Ok(());
                };
                let r = fetch(vm, like, k)?;
                return from_async_wait(vm, st, Step::Element, r);
            }
            Step::Element => {
                if !mapper.is_undefined() {
                    let m = vm.call(mapper, this, &[v, idx(k)])?;
                    return from_async_wait(vm, st, Step::Mapped, m);
                }
                step = Step::Mapped;
            }
            Step::Mapped => {
                let key = key(vm, k);
                vm.create_data_or_throw(target, key, v)?;
                set_state(vm, st, slot::K, idx(k + 1));
                step = Step::Read;
            }
        }
    }
}
fn from_async_finish(vm: &mut Vm, st: Obj, target: Obj, k: u64) -> Res<()> {
    vm.set(target, Atom::LENGTH, idx(k))?;
    if let Some(p) = state(vm, st, slot::PROMISE).as_object() {
        vm.resolve_promise(p, target.into());
    }
    Ok(())
}
/// `AsyncIteratorClose` because of `t`, which wins over any error closing
/// brings, but only after `return` has been waited for.
fn from_async_close(vm: &mut Vm, st: Obj, t: Throw) -> Res<()> {
    if t.is_stopped() {
        return Err(t);
    }
    set_state(vm, st, slot::ERROR, t.0);
    let iter = state(vm, st, slot::ITER);
    let waiting = match vm.method(iter, Atom::RETURN) {
        Ok(None) => return Err(t),
        Ok(Some(f)) => vm
            .call(f, iter, &[])
            .and_then(|r| from_async_wait(vm, st, Step::Closed, r)),
        Err(e) => Err(e),
    };
    match waiting {
        Err(e) if e.is_stopped() => Err(e),
        Err(_) => Err(t),
        Ok(()) => Ok(()),
    }
}
fn from_async_step(vm: &Vm, st: Obj) -> Step {
    let n = state(vm, st, slot::STEP).as_index().unwrap_or(0) as usize;
    Step::ALL.get(n).copied().unwrap_or(Step::Closed)
}
fn from_async_fulfilled(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(st) = vm.captured(c, 0).as_object() {
        let (step, v) = (from_async_step(vm, st), c.arg(vm, 0));
        let done = from_async_run(vm, st, step, v);
        from_async_end(vm, st, done)?;
    }
    Ok(Value::UNDEFINED)
}
fn from_async_rejected(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(st) = vm.captured(c, 0).as_object() {
        let t = Throw(c.arg(vm, 0));
        let done = match from_async_step(vm, st) {
            Step::Store => from_async_close(vm, st, t),
            Step::Closed => Err(Throw(state(vm, st, slot::ERROR))),
            _ => Err(t),
        };
        from_async_end(vm, st, done)?;
    }
    Ok(Value::UNDEFINED)
}

// ---- Ends of the array ----

/// Appends to an ordinary array and gives the new length, or does nothing.
/// The interpreter calls this for `a.push(x)`.
#[inline]
pub(crate) fn fast_push(vm: &mut Vm, o: Obj, v: Value) -> Option<u32> {
    let ob = vm.heap.obj(o);
    let Kind::Array(len) = ob.kind else {
        return None;
    };
    if ob.flags & BARS != 0
        || ob.elems().len() != len as usize
        || ob.sparse.is_some()
        || u64::from(len) >= FAR - 1
    {
        return None;
    }
    let shape = ob.shape;
    if !vm.heap.bare(shape) {
        return None;
    }
    vm.heap.push_elem(o, v);
    set_len(vm, o, len as usize + 1);
    Some(len + 1)
}
/// Writes into a hole of an ordinary array, one that `elems` has or the first
/// behind it: `Array(n)` is filled that way. False when nothing was done.
#[inline]
pub(crate) fn fast_fill(vm: &mut Vm, o: Obj, i: u32, v: Value) -> bool {
    let i = i as usize;
    if vm.heap.obj(o).elems().len() < i || open(vm, o).is_none_or(|len| i >= len) {
        return false;
    }
    match vm.heap.elem_mut(o, i) {
        Some(place) => *place = v,
        None => vm.heap.push_elem(o, v),
    }
    true
}
/// Takes the last element off an ordinary array, or does nothing. The value
/// is not protected from the collector: whoever keeps it does that.
#[inline]
pub(crate) fn fast_pop(vm: &mut Vm, o: Obj) -> Option<Value> {
    let ob = vm.heap.obj(o);
    let Kind::Array(len) = ob.kind else {
        return None;
    };
    if len == 0 || ob.flags & BARS != 0 {
        return None;
    }
    let elems = ob.elems();
    if elems.len() != len as usize || elems.last()?.is_empty() {
        return None;
    }
    vm.heap.obj_mut(o).kind = Kind::Array(len - 1);
    vm.heap.pop_elem(o)
}

/// The functions that a step of a script can do in place of a call.
pub(crate) fn step_for(run: crate::vm::NativeFn) -> Option<crate::fast::Own> {
    if std::ptr::fn_addr_eq(run, is_array as crate::vm::NativeFn) {
        return Some(crate::fast::Own::IsArray);
    }
    std::ptr::fn_addr_eq(run, push as crate::vm::NativeFn).then_some(crate::fast::Own::Push)
}

fn push(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut done = 0;
    if let Some(o) = c.this.as_object() {
        let mut len = 0;
        while done < c.argc {
            let v = c.arg(vm, done);
            match fast_push(vm, o, v) {
                Some(n) => len = n,
                None => break,
            }
            done += 1;
        }
        if done > 0 && done == c.argc {
            return Ok(Value::from_u32(len));
        }
    }
    let (o, len) = this_len(vm, c)?;
    let n = (c.argc - done) as u64;
    if len + n > MAX_LEN {
        return Err(too_long(vm));
    }
    for i in 0..n {
        let v = c.arg(vm, done + i as usize);
        put(vm, o, len + i, v)?;
    }
    vm.set(o, Atom::LENGTH, idx(len + n))?;
    Ok(idx(len + n))
}

fn pop(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(v) = c.this.as_object().and_then(|o| fast_pop(vm, o)) {
        return Ok(vm.root(v));
    }
    let (o, len) = this_len(vm, c)?;
    if len == 0 {
        vm.set(o, Atom::LENGTH, Value::ZERO)?;
        return Ok(Value::UNDEFINED);
    }
    let v = fetch(vm, o, len - 1)?;
    remove(vm, o, len - 1)?;
    vm.set(o, Atom::LENGTH, idx(len - 1))?;
    Ok(v)
}

fn shift(vm: &mut Vm, c: &Call) -> Res<Value> {
    // A plain list has no length getter. Array-like objects must still
    // read length before any element, since it can run script.
    if let Some(o) = c.this.as_object() {
        if let Some(n) = open_full(vm, o) {
            if n == 0 {
                return Ok(Value::UNDEFINED);
            }
            let v = vm.heap.shift_elem(o).unwrap_or(Value::EMPTY);
            set_len(vm, o, n - 1);
            return Ok(if v.is_empty() {
                Value::UNDEFINED
            } else {
                vm.root(v)
            });
        }
    }
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    if len == 0 {
        vm.set(o, Atom::LENGTH, Value::ZERO)?;
        return Ok(Value::UNDEFINED);
    }
    let first = fetch(vm, o, 0)?;
    let mark = vm.mark();
    for k in 1..len {
        match present(vm, o, k)? {
            Some(v) => put(vm, o, k - 1, v)?,
            None => remove(vm, o, k - 1)?,
        }
        vm.release(mark);
        vm.tick()?;
    }
    remove(vm, o, len - 1)?;
    vm.set(o, Atom::LENGTH, idx(len - 1))?;
    Ok(first)
}

fn unshift(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    let n = c.argc as u64;
    if n > 0 {
        if let Some(have) = open_full(vm, o).filter(|&l| (l as u64) + n < FAR) {
            let args = c.args(vm);
            let before = vm.heap.obj(o).room();
            vm.heap.elems_mut(o).splice(0..0, args);
            set_len(vm, o, have + c.argc);
            note_growth(vm, o, before);
            return Ok(idx(len + n));
        }
        if len + n > MAX_LEN {
            return Err(too_long(vm));
        }
        let mark = vm.mark();
        let mut k = len;
        while k > 0 {
            k -= 1;
            match present(vm, o, k)? {
                Some(v) => put(vm, o, k + n, v)?,
                None => remove(vm, o, k + n)?,
            }
            vm.release(mark);
            vm.tick()?;
        }
        for i in 0..c.argc {
            let v = c.arg(vm, i);
            put(vm, o, i as u64, v)?;
        }
    }
    vm.set(o, Atom::LENGTH, idx(len + n))?;
    Ok(idx(len + n))
}

// ---- Copies and pieces ----

fn slice(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let (a, b) = (c.arg(vm, 0), c.arg(vm, 1));
    let start = relative(vm, a, len, 0)?;
    let end = relative(vm, b, len, len)?;
    let count = end.saturating_sub(start);
    let out = species_new(vm, o, count)?;
    if out.ours && copy_run(vm, &out, 0, o, start, end)? {
        return Ok(out.a.into());
    }
    let mut k = start;
    loop {
        let mark = vm.mark();
        let Some(v) = next_present(vm, o, &mut k, end)? else {
            break;
        };
        out.put(vm, k - start, v)?;
        vm.release(mark);
        k += 1;
    }
    put_length(vm, out.a, count)?;
    Ok(out.a.into())
}
/// Copies `o[from..to]`, holes and all, to the end of our own array when both
/// sides are simple lists.
fn copy_run(vm: &mut Vm, out: &Out, at: u64, o: Obj, from: u64, to: u64) -> Res<bool> {
    if from >= to {
        return Ok(true);
    }
    let have = vm.heap.obj(o).elems().len() as u64;
    if !plain(vm, o) || have < to {
        return Ok(false);
    }
    let part = &vm.heap.obj(o).elems()[from as usize..to as usize];
    if part.len() > 1 << 16 {
        vm.reserve(part.len() * 16)?;
    }
    let part = vm.heap.obj(o).elems()[from as usize..to as usize].to_vec();
    if at == 0
        && out.ours
        && vm.heap.obj(out.a).elems().is_empty()
        && vm.heap.obj(out.a).sparse.is_none()
    {
        vm.heap.note(part.len() * 8);
        if let Kind::Array(len) = &mut vm.heap.obj_mut(out.a).kind {
            *len = (*len).max(part.len() as u32);
        }
        vm.heap.give_elems(out.a, part);
        return Ok(true);
    }
    out.put_all(vm, at, &part)
}

/// Notes that all elements are looked at or moved.
fn work(vm: &mut Vm, o: Obj) {
    let n = vm.heap.obj(o).elems().len();
    vm.heap.work(n);
}
fn splice(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    let first = c.arg(vm, 0);
    let start = relative(vm, first, len, 0)?;
    let added = c.argc.saturating_sub(2) as u64;
    let gone = splice_count(vm, c, len, start)?;
    if len + added - gone > MAX_LEN {
        return Err(too_long(vm));
    }
    let out = species_new(vm, o, gone)?;
    let whole = open_full(vm, o).filter(|&n| n as u64 == len && len + added < FAR);
    if let Some(n) = whole.filter(|_| out.ours) {
        let new = c.args_from(vm, 2);
        let (from, to) = (start as usize, (start + gone) as usize);
        let before = vm.heap.obj(o).room();
        let taken: Vec<Value> = if new.len() == to - from {
            // Nothing after the piece has to move.
            let elems = vm.heap.elems_in_place(o);
            let taken = elems[from..to].to_vec();
            elems[from..to].copy_from_slice(&new);
            taken
        } else {
            vm.heap.elems_mut(o).splice(from..to, new).collect()
        };
        set_len(vm, o, n + added as usize - gone as usize);
        note_growth(vm, o, before);
        vm.heap.note(taken.capacity() * 8);
        vm.heap.give_elems(out.a, taken);
        return Ok(out.a.into());
    }
    let mut k = start;
    loop {
        let mark = vm.mark();
        let Some(v) = next_present(vm, o, &mut k, start + gone)? else {
            break;
        };
        out.put(vm, k - start, v)?;
        vm.release(mark);
        k += 1;
    }
    vm.set(out.a, Atom::LENGTH, idx(gone))?;
    let mark = vm.mark();
    if added < gone {
        for k in start..len - gone {
            match present(vm, o, k + gone)? {
                Some(v) => put(vm, o, k + added, v)?,
                None => remove(vm, o, k + added)?,
            }
            vm.release(mark);
            vm.tick()?;
        }
        let mut k = len;
        while k > len - gone + added {
            k -= 1;
            remove(vm, o, k)?;
            vm.release(mark);
            vm.tick()?;
        }
    } else if added > gone {
        let mut k = len - gone;
        while k > start {
            k -= 1;
            match present(vm, o, k + gone)? {
                Some(v) => put(vm, o, k + added, v)?,
                None => remove(vm, o, k + added)?,
            }
            vm.release(mark);
            vm.tick()?;
        }
    }
    for i in 0..added {
        let v = c.arg(vm, 2 + i as usize);
        put(vm, o, start + i, v)?;
    }
    vm.set(o, Atom::LENGTH, idx(len - gone + added))?;
    Ok(out.a.into())
}
/// How many elements `splice` and `toSpliced` leave out.
fn splice_count(vm: &mut Vm, c: &Call, len: u64, start: u64) -> Res<u64> {
    match c.argc {
        0 => Ok(0),
        1 => Ok(len - start),
        _ => {
            let n = c.arg(vm, 1);
            let n = vm.to_integer(n)?;
            Ok(n.clamp(0.0, (len - start) as f64) as u64)
        }
    }
}

fn concat(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = vm.to_object(c.this)?;
    vm.root(o.into());
    let out = species_new(vm, o, 0)?;
    let mut n = 0_u64;
    for i in 0..=c.argc {
        let v = if i == 0 { o.into() } else { c.arg(vm, i - 1) };
        let mark = vm.mark();
        let part = match v.as_object() {
            Some(e) if spreadable(vm, e)? => Some(e),
            _ => None,
        };
        match part {
            Some(e) => {
                let len = vm.length_of(e)? as u64;
                if n + len > MAX_LEN {
                    return Err(too_long(vm));
                }
                if !out.ours || !copy_run(vm, &out, n, e, 0, len)? {
                    let mut k = 0;
                    loop {
                        let mark = vm.mark();
                        let Some(v) = next_present(vm, e, &mut k, len)? else {
                            break;
                        };
                        out.put(vm, n + k, v)?;
                        vm.release(mark);
                        k += 1;
                    }
                }
                n += len;
            }
            None => {
                if n >= MAX_LEN {
                    return Err(too_long(vm));
                }
                out.put(vm, n, v)?;
                n += 1;
            }
        }
        vm.release(mark);
    }
    if out.ours {
        put_length(vm, out.a, n)?;
    } else {
        vm.set(out.a, Atom::LENGTH, idx(n))?;
    }
    Ok(out.a.into())
}
/// `IsConcatSpreadable`
fn spreadable(vm: &mut Vm, o: Obj) -> Res<bool> {
    let v = vm.get(o, sym::IS_CONCAT_SPREADABLE)?;
    if v.is_undefined() {
        vm.is_array(o.into())
    } else {
        Ok(vm.truthy(v))
    }
}

/// `flat` and `flatMap` go down into arrays with a list of their own: how deep
/// arrays are nested is up to the script.
fn flatten(
    vm: &mut Vm,
    out: &Out,
    o: Obj,
    len: u64,
    depth: f64,
    mapper: Option<(Value, Value)>,
) -> Res<()> {
    struct Level {
        o: Obj,
        k: u64,
        len: u64,
    }
    const DEEPEST: usize = 10_000;
    // Keeps the arrays being walked alive while scripts run.
    let keep = vm.new_array(Vec::new());
    let mut levels = vec![Level { o, k: 0, len }];
    let mut n = 0_u64;
    let mark = vm.mark();
    while let Some(level) = levels.last_mut() {
        vm.release(mark);
        let (o, len) = (level.o, level.len);
        let found = next_present(vm, o, &mut level.k, len)?;
        let k = level.k;
        level.k += 1;
        let Some(mut v) = found else {
            levels.pop();
            vm.heap.pop_elem(keep);
            continue;
        };
        let deep = levels.len();
        if let Some((f, this)) = mapper.filter(|_| deep == 1) {
            v = vm.call(f, this, &[v, idx(k), o.into()])?;
        }
        if deep as f64 <= depth && v.is_object() && vm.is_array(v)? {
            if let Some(inner) = v.as_object() {
                if deep >= DEEPEST {
                    return Err(vm.range_error("The array is nested too deeply"));
                }
                let len = vm.length_of(inner)? as u64;
                // The last level of simple lists is copied in one go.
                if out.ours && deep as f64 >= depth && len > 0 && plain(vm, inner) {
                    let elems = vm.heap.obj(inner).elems();
                    if elems.len() as u64 == len
                        && !elems.iter().any(|v| v.is_empty())
                        && copy_run(vm, out, n, inner, 0, len)?
                    {
                        n += len;
                        continue;
                    }
                }
                vm.heap.push_elem(keep, v);
                levels.push(Level {
                    o: inner,
                    k: 0,
                    len,
                });
                vm.tick()?;
                continue;
            }
        }
        if n >= MAX_LEN {
            return Err(too_long(vm));
        }
        out.put(vm, n, v)?;
        n += 1;
        vm.tick()?;
    }
    Ok(())
}
fn flat(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let d = c.arg(vm, 0);
    let depth = if d.is_undefined() {
        1.0
    } else {
        vm.to_integer(d)?
    };
    let out = species_new(vm, o, 0)?;
    flatten(vm, &out, o, len, depth, None)?;
    Ok(out.a.into())
}
fn flat_map(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let f = callback(vm, c)?;
    let this = c.arg(vm, 1);
    let out = species_new(vm, o, 0)?;
    flatten(vm, &out, o, len, 1.0, Some((f, this)))?;
    Ok(out.a.into())
}

// ---- Changing in place ----

fn copy_within(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    let (a, b, e) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let mut to = relative(vm, a, len, 0)?;
    let mut from = relative(vm, b, len, 0)?;
    let end = relative(vm, e, len, len)?;
    let count = end.saturating_sub(from).min(len - to);
    if count == 0 {
        return Ok(o.into());
    }
    if open_full(vm, o).is_some_and(|n| n as u64 == len) {
        let (from, to, count) = (from as usize, to as usize, count as usize);
        vm.heap
            .elems_in_place(o)
            .copy_within(from..from + count, to);
        return Ok(o.into());
    }
    let back = from < to && to < from + count;
    if back {
        from += count - 1;
        to += count - 1;
    }
    let mark = vm.mark();
    for i in 0..count {
        match present(vm, o, from)? {
            Some(v) => put(vm, o, to, v)?,
            None => remove(vm, o, to)?,
        }
        vm.release(mark);
        vm.tick()?;
        if i + 1 < count {
            if back {
                from -= 1;
                to -= 1;
            } else {
                from += 1;
                to += 1;
            }
        }
    }
    Ok(o.into())
}

fn fill(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    let v = c.arg(vm, 0);
    let (a, b) = (c.arg(vm, 1), c.arg(vm, 2));
    let start = relative(vm, a, len, 0)?;
    let end = relative(vm, b, len, len)?;
    if start >= end {
        return Ok(o.into());
    }
    if open(vm, o).is_some_and(|n| end <= n as u64) {
        let have = vm.heap.obj(o).elems().len();
        if start <= have as u64 && end < FAR {
            let (start, end) = (start as usize, end as usize);
            if end > have {
                vm.reserve((end - have) * 8)?;
            }
            let before = vm.heap.obj(o).room();
            if end > have {
                let elems = vm.heap.elems_mut(o);
                elems.reserve_exact(end - have);
                elems.resize(end, v);
            }
            vm.heap.elems_in_place(o)[start..end.min(have)].fill(v);
            note_growth(vm, o, before);
            return Ok(o.into());
        }
    }
    for k in start..end {
        put(vm, o, k, v)?;
        vm.tick()?;
    }
    Ok(o.into())
}

fn reverse(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    if open_full(vm, o).is_some_and(|n| n as u64 == len) {
        vm.heap.elems_in_place(o).reverse();
        return Ok(o.into());
    }
    let mark = vm.mark();
    for low in 0..len / 2 {
        let high = len - 1 - low;
        let a = present(vm, o, low)?;
        let b = present(vm, o, high)?;
        match (a, b) {
            (Some(a), Some(b)) => {
                put(vm, o, low, b)?;
                put(vm, o, high, a)?;
            }
            (None, Some(b)) => {
                put(vm, o, low, b)?;
                remove(vm, o, high)?;
            }
            (Some(a), None) => {
                remove(vm, o, low)?;
                put(vm, o, high, a)?;
            }
            (None, None) => {}
        }
        vm.release(mark);
        vm.tick()?;
    }
    Ok(o.into())
}

// ---- Copies with a change ----

fn at(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let i = c.arg(vm, 0);
    let i = vm.to_integer(i)?;
    let k = if i < 0.0 { len as f64 + i } else { i };
    if k < 0.0 || k >= len as f64 {
        return Ok(Value::UNDEFINED);
    }
    fetch(vm, o, k as u64)
}

/// The elements `from..to` with holes read as undefined, pushed onto our own
/// array.
fn copy_filled(vm: &mut Vm, out: &Out, at: u64, o: Obj, from: u64, to: u64) -> Res<()> {
    if to > from && to < FAR && plain(vm, o) {
        vm.reserve((to - from) as usize * 8)?;
        let elems = vm.heap.obj(o).elems();
        let have = (elems.len() as u64).clamp(from, to);
        let mut part = elems
            .get(from as usize..have as usize)
            .unwrap_or(&[])
            .to_vec();
        for v in &mut part {
            if v.is_empty() {
                *v = Value::UNDEFINED;
            }
        }
        part.resize((to - from) as usize, Value::UNDEFINED);
        if out.put_all(vm, at, &part)? {
            return Ok(());
        }
    }
    for k in from..to {
        let mark = vm.mark();
        let v = fetch(vm, o, k)?;
        out.put(vm, at + (k - from), v)?;
        vm.release(mark);
        vm.tick()?;
    }
    Ok(())
}
fn with(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let i = c.arg(vm, 0);
    let i = vm.to_integer(i)?;
    let k = if i < 0.0 { len as f64 + i } else { i };
    if k < 0.0 || k >= len as f64 {
        return Err(vm.range_error("Index out of range"));
    }
    let k = k as u64;
    let out = Out::new(vm, len)?;
    copy_filled(vm, &out, 0, o, 0, k)?;
    let v = c.arg(vm, 1);
    out.put(vm, k, v)?;
    copy_filled(vm, &out, k + 1, o, k + 1, len)?;
    Ok(out.a.into())
}
fn to_reversed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    let out = Out::new(vm, len)?;
    if plain(vm, o) {
        copy_filled(vm, &out, 0, o, 0, len)?;
        vm.heap.elems_in_place(out.a).reverse();
        return Ok(out.a.into());
    }
    for k in 0..len {
        let mark = vm.mark();
        let v = fetch(vm, o, len - 1 - k)?;
        out.put(vm, k, v)?;
        vm.release(mark);
        vm.tick()?;
    }
    Ok(out.a.into())
}
fn to_spliced(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let first = c.arg(vm, 0);
    let start = relative(vm, first, len, 0)?;
    let gone = splice_count(vm, c, len, start)?;
    let new = c.args_from(vm, 2);
    let added = new.len() as u64;
    if len - gone + added > MAX_LEN {
        return Err(too_long(vm));
    }
    let out = Out::new(vm, len - gone + added)?;
    copy_filled(vm, &out, 0, o, 0, start)?;
    for (i, v) in new.into_iter().enumerate() {
        out.put(vm, start + i as u64, v)?;
    }
    copy_filled(vm, &out, start + added, o, start + gone, len)?;
    Ok(out.a.into())
}

// ---- Looking for something ----

/// Compares with `x` in a stretch of simple elements. `zero` is
/// `SameValueZero`, which finds NaN.
fn seek(
    vm: &mut Vm,
    o: Obj,
    from: usize,
    to: usize,
    x: Value,
    zero: bool,
    back: bool,
) -> Option<usize> {
    let list = vm.heap.obj(o).elems().get(from..to)?;
    let scan = |test: &dyn Fn(Value) -> bool| {
        let mut all = list.iter();
        (if back {
            all.rposition(|&v| test(v))
        } else {
            all.position(|&v| test(v))
        })
        .map(|i| from + i)
    };
    if let Some(i) = x.as_int() {
        // Spelled out because the closure above costs a call per element.
        let (same, n) = (Value::int(i), f64::from(i));
        let test = |v: &Value| *v == same || (v.is_double() && v.as_num() == Some(n));
        let mut all = list.iter();
        return (if back {
            all.rposition(test)
        } else {
            all.position(test)
        })
        .map(|i| from + i);
    }
    if let Some(n) = x.as_num() {
        if n.is_nan() {
            return if zero {
                scan(&|v| v.as_num().is_some_and(f64::is_nan))
            } else {
                None
            };
        }
        return scan(&|v| v.as_num() == Some(n));
    }
    if x.is_string() || x.is_bigint() {
        let len = x.as_string().map(|s| vm.heap.str_len(s));
        for i in 0..to - from {
            let i = if back { to - 1 - i } else { from + i };
            let v = vm.heap.obj(o).elems()[i];
            if v == x {
                return Some(i);
            }
            let same = match (v.as_string(), x.as_string()) {
                (Some(a), Some(b)) => Some(vm.heap.str_len(a)) == len && vm.heap.str_eq(a, b),
                (None, None) if v.is_bigint() => vm.strict_equals(v, x),
                _ => false,
            };
            if same {
                return Some(i);
            }
        }
        return None;
    }
    let mut all = list.iter();
    (if back {
        all.rposition(|&v| v == x)
    } else {
        all.position(|&v| v == x)
    })
    .map(|i| from + i)
}

/// Both length and the start argument have already been read and may
/// have changed the list. The host verifies the entire requested range
/// before searching so a prototype getter can never be skipped.
fn seek_objects(vm: &mut Vm, o: Obj, from: u64, to: u64, x: Value, back: bool) -> Option<i32> {
    if from >= to || to > FAR {
        return None;
    }
    let list = vm.page_thing(o.into())?;
    let (class, id) = vm.page_thing(x)?;
    let found = vm.host.as_ref()?.cached_index(
        list,
        from as usize..to as usize,
        (class, id, x.as_object()?),
        back,
    )?;
    let visited = if found < 0 {
        to - from
    } else if back {
        to - found as u64
    } else {
        found as u64 - from + 1
    };
    vm.heap.work(visited as usize);
    Some(found)
}

fn index_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    if len == 0 {
        return Ok(Value::int(-1));
    }
    let x = c.arg(vm, 0);
    let from = c.arg(vm, 1);
    let mut k = relative(vm, from, len, 0)?;
    if plain(vm, o) {
        let to = (vm.heap.obj(o).elems().len() as u64).min(len);
        if k >= to {
            return Ok(Value::int(-1));
        }
        let found = seek(vm, o, k as usize, to as usize, x, false, false);
        return Ok(found.map_or(Value::int(-1), Value::from_usize));
    }
    if let Some(i) = seek_objects(vm, o, k, len, x, false) {
        return Ok(Value::int(i));
    }
    loop {
        let mark = vm.mark();
        let Some(v) = next_present(vm, o, &mut k, len)? else {
            return Ok(Value::int(-1));
        };
        if vm.strict_equals(v, x) {
            return Ok(idx(k));
        }
        vm.release(mark);
        vm.tick()?;
        k += 1;
    }
}
fn last_index_of(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    if len == 0 {
        return Ok(Value::int(-1));
    }
    let x = c.arg(vm, 0);
    let mut n = len as f64 - 1.0;
    if c.argc > 1 {
        let from = c.arg(vm, 1);
        let from = vm.to_integer(from)?;
        n = if from < 0.0 {
            len as f64 + from
        } else {
            from.min(n)
        };
    }
    if n < 0.0 {
        return Ok(Value::int(-1));
    }
    // One past the first place to look at.
    let mut k = n as u64 + 1;
    if plain(vm, o) {
        let to = (vm.heap.obj(o).elems().len() as u64).min(k);
        let found = seek(vm, o, 0, to as usize, x, false, true);
        return Ok(found.map_or(Value::int(-1), Value::from_usize));
    }
    if let Some(i) = seek_objects(vm, o, 0, k, x, true) {
        return Ok(Value::int(i));
    }
    while k > 0 {
        k -= 1;
        let mark = vm.mark();
        if let Some(v) = present(vm, o, k)? {
            if vm.strict_equals(v, x) {
                return Ok(idx(k));
            }
        }
        vm.release(mark);
        vm.tick()?;
    }
    Ok(Value::int(-1))
}
fn includes(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    if len == 0 {
        return Ok(Value::FALSE);
    }
    let x = c.arg(vm, 0);
    let from = c.arg(vm, 1);
    let mut k = relative(vm, from, len, 0)?;
    if plain(vm, o) {
        let have = vm.heap.obj(o).elems().len() as u64;
        let to = have.min(len);
        if x.is_undefined() {
            // Holes count, also those the array only has on paper.
            let list = vm
                .heap
                .obj(o)
                .elems()
                .get(k.min(to) as usize..to as usize)
                .unwrap_or(&[]);
            let found = list.iter().any(|v| v.is_undefined() || v.is_empty());
            return Ok((found || (have < len && k < len)).into());
        }
        if k >= to {
            return Ok(Value::FALSE);
        }
        return Ok(seek(vm, o, k as usize, to as usize, x, true, false)
            .is_some()
            .into());
    }
    if let Some(i) = seek_objects(vm, o, k, len, x, false) {
        return Ok((i >= 0).into());
    }
    while k < len {
        let mark = vm.mark();
        let v = fetch(vm, o, k)?;
        if vm.same_value_zero(v, x) {
            return Ok(Value::TRUE);
        }
        vm.release(mark);
        vm.tick()?;
        k += 1;
    }
    Ok(Value::FALSE)
}

/// `find`, and with bits in `data`: 1 gives the index, 2 starts from the end.
fn find(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let f = callback(vm, c)?;
    let this = c.arg(vm, 1);
    let (index, back) = (c.data & 1 != 0, c.data & 2 != 0);
    let kind = [
        Loop::Find,
        Loop::FindIndex,
        Loop::FindLast,
        Loop::FindLastIndex,
    ];
    let start = Start {
        kind: kind[c.data as usize & 3],
        over: o,
        at: 0,
        len,
        called: f,
        this,
        out: Value::UNDEFINED,
        ours: false,
    };
    if let Some(t) = round::start(vm, c, &start) {
        return Err(t);
    }
    for i in 0..len {
        let k = if back { len - 1 - i } else { i };
        let mark = vm.mark();
        let v = fetch(vm, o, k)?;
        let r = vm.call(f, this, &[v, idx(k), o.into()])?;
        if vm.truthy(r) {
            return Ok(if index { idx(k) } else { v });
        }
        vm.release(mark);
    }
    Ok(if index {
        Value::int(-1)
    } else {
        Value::UNDEFINED
    })
}

// ---- Calling a function for each element ----

fn for_each(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let f = callback(vm, c)?;
    let this = c.arg(vm, 1);
    let start = Start {
        kind: Loop::Each,
        over: o,
        at: 0,
        len,
        called: f,
        this,
        out: Value::UNDEFINED,
        ours: false,
    };
    if let Some(t) = round::start(vm, c, &start) {
        return Err(t);
    }
    let mut k = 0;
    loop {
        let mark = vm.mark();
        let Some(v) = next_present(vm, o, &mut k, len)? else {
            return Ok(Value::UNDEFINED);
        };
        vm.call(f, this, &[v, idx(k), o.into()])?;
        vm.release(mark);
        k += 1;
    }
}
fn map(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let f = callback(vm, c)?;
    let this = c.arg(vm, 1);
    let out = species_new(vm, o, len)?;
    if vm.heap.obj(o).elems().len() as u64 == len {
        out.room(vm, len as usize)?;
    }
    let start = Start {
        kind: Loop::Map,
        over: o,
        at: 0,
        len,
        called: f,
        this,
        out: out.a.into(),
        ours: out.ours,
    };
    if let Some(t) = round::start(vm, c, &start) {
        return Err(t);
    }
    let mut k = 0;
    loop {
        let mark = vm.mark();
        let Some(v) = next_present(vm, o, &mut k, len)? else {
            return Ok(out.a.into());
        };
        let r = vm.call(f, this, &[v, idx(k), o.into()])?;
        out.put(vm, k, r)?;
        vm.release(mark);
        k += 1;
    }
}
fn filter(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let f = callback(vm, c)?;
    let this = c.arg(vm, 1);
    let out = species_new(vm, o, 0)?;
    let start = Start {
        kind: Loop::Filter,
        over: o,
        at: 0,
        len,
        called: f,
        this,
        out: out.a.into(),
        ours: out.ours,
    };
    if let Some(t) = round::start(vm, c, &start) {
        return Err(t);
    }
    let (mut k, mut n) = (0, 0);
    loop {
        let mark = vm.mark();
        let Some(v) = next_present(vm, o, &mut k, len)? else {
            return Ok(out.a.into());
        };
        let r = vm.call(f, this, &[v, idx(k), o.into()])?;
        if vm.truthy(r) {
            out.put(vm, n, v)?;
            n += 1;
        }
        vm.release(mark);
        k += 1;
    }
}
/// `some` with 1 in `data`, `every` with 0: stops at the first answer that is
/// the one asked for.
fn some_every(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let f = callback(vm, c)?;
    let this = c.arg(vm, 1);
    let want = c.data != 0;
    let start = Start {
        kind: if want { Loop::Some } else { Loop::Every },
        over: o,
        at: 0,
        len,
        called: f,
        this,
        out: Value::UNDEFINED,
        ours: false,
    };
    if let Some(t) = round::start(vm, c, &start) {
        return Err(t);
    }
    let mut k = 0;
    loop {
        let mark = vm.mark();
        let Some(v) = next_present(vm, o, &mut k, len)? else {
            return Ok((!want).into());
        };
        let r = vm.call(f, this, &[v, idx(k), o.into()])?;
        if vm.truthy(r) == want {
            return Ok(want.into());
        }
        vm.release(mark);
        k += 1;
    }
}
fn nothing_to_reduce(vm: &mut Vm) -> Throw {
    vm.type_error("Reduce of an empty array with no initial value")
}
fn reduce(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let f = callback(vm, c)?;
    let mut k = 0;
    let mut acc = c.arg(vm, 1);
    if c.argc < 2 {
        acc = match next_present(vm, o, &mut k, len)? {
            Some(v) => v,
            None => return Err(nothing_to_reduce(vm)),
        };
        k += 1;
    }
    let start = Start {
        kind: Loop::Reduce,
        over: o,
        at: k,
        len,
        called: f,
        this: Value::UNDEFINED,
        out: acc,
        ours: false,
    };
    if let Some(t) = round::start(vm, c, &start) {
        return Err(t);
    }
    let mark = vm.mark();
    loop {
        let Some(v) = next_present(vm, o, &mut k, len)? else {
            return Ok(acc);
        };
        acc = vm.call(f, Value::UNDEFINED, &[acc, v, idx(k), o.into()])?;
        vm.release(mark);
        vm.root(acc);
        k += 1;
    }
}
fn reduce_right(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let f = callback(vm, c)?;
    let mut k = len;
    let mut acc = c.arg(vm, 1);
    if c.argc < 2 {
        loop {
            if k == 0 {
                return Err(nothing_to_reduce(vm));
            }
            k -= 1;
            if let Some(v) = present(vm, o, k)? {
                acc = v;
                break;
            }
            vm.tick()?;
        }
    }
    let start = Start {
        kind: Loop::ReduceRight,
        over: o,
        at: k,
        len,
        called: f,
        this: Value::UNDEFINED,
        out: acc,
        ours: false,
    };
    if let Some(t) = round::start(vm, c, &start) {
        return Err(t);
    }
    let mark = vm.mark();
    while k > 0 {
        k -= 1;
        if let Some(v) = present(vm, o, k)? {
            acc = vm.call(f, Value::UNDEFINED, &[acc, v, idx(k), o.into()])?;
            vm.release(mark);
            vm.root(acc);
        } else {
            vm.tick()?;
        }
    }
    Ok(acc)
}

// ---- As text ----

/// Text being put together: one byte a character until one does not fit.
enum Text {
    Narrow(Vec<u8>),
    Wide(Vec<u16>),
}
impl Text {
    fn len(&self) -> usize {
        match self {
            Text::Narrow(s) => s.len(),
            Text::Wide(s) => s.len(),
        }
    }
    #[inline]
    fn push(&mut self, s: View<'_>) {
        match (&mut *self, s) {
            (Text::Narrow(out), View::Latin1(s)) => out.extend_from_slice(s),
            (Text::Wide(out), View::Wide(s)) => out.extend_from_slice(s),
            (Text::Wide(out), View::Latin1(s)) => out.extend(s.iter().map(|&b| u16::from(b))),
            (Text::Narrow(out), View::Wide(s)) => {
                let mut wide: Vec<u16> = Vec::with_capacity((out.len() + s.len()) * 2);
                wide.extend(out.iter().map(|&b| u16::from(b)));
                wide.extend_from_slice(s);
                *self = Text::Wide(wide);
            }
        }
    }
    fn finish(self, vm: &mut Vm) -> Value {
        match self {
            Text::Narrow(s) => vm.new_latin1(s),
            Text::Wide(s) => vm.new_units(s),
        }
    }
}
fn check_text(vm: &mut Vm, len: usize, checked: &mut usize) -> Res<()> {
    if len > MAX_STRING {
        return Err(vm.range_error("Invalid string length"));
    }
    if len > *checked {
        *checked = len.saturating_mul(2);
        vm.reserve(*checked)?;
    }
    Ok(())
}

/// Runs `work` unless `o` is being joined already further out: an array that
/// contains itself shows up there as nothing.
fn without_cycles(vm: &mut Vm, o: Obj, work: impl FnOnce(&mut Vm) -> Res<Value>) -> Res<Value> {
    if vm.joining.contains(&o) {
        return Ok(vm.atom_str(Atom::EMPTY));
    }
    let depth = vm.joining.len();
    vm.joining.push(o);
    let done = work(vm);
    vm.joining.truncate(depth);
    done
}

fn join(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    let sep = c.arg(vm, 0);
    let sep = if sep.is_undefined() {
        vm.heap.char(b',')
    } else {
        vm.to_string(sep)?
    };
    without_cycles(vm, o, |vm| join_all(vm, o, len, sep))
}
fn push_gaps(vm: &mut Vm, out: &mut Text, sep: Str, count: u64) -> Res<()> {
    let gap = vm.heap.str_len(sep);
    if gap == 0 {
        return Ok(());
    }
    if count > ((MAX_STRING - out.len()) / gap) as u64 {
        return Err(vm.range_error("Invalid string length"));
    }
    vm.reserve(count as usize * gap)?;
    for _ in 0..count {
        out.push(vm.heap.peek(sep));
        vm.tick()?;
    }
    Ok(())
}
fn join_all(vm: &mut Vm, o: Obj, len: u64, sep: Str) -> Res<Value> {
    if len == 1 {
        let v = fetch(vm, o, 0)?;
        return Ok(if v.is_nullish() {
            vm.atom_str(Atom::EMPTY)
        } else {
            vm.to_string(v)?.into()
        });
    }
    vm.heap.flatten(sep);
    let gap = vm.heap.str_len(sep);
    let guess = if len < 1 << 16 {
        (len as usize).saturating_mul(gap + 4)
    } else {
        1 << 16
    };
    let mut out = Text::Narrow(Vec::with_capacity(guess.min(1 << 16)));
    let mut checked = 1 << 20;
    let mark = vm.mark();
    let mut k = 0;
    while k < len {
        let v = match elem(vm.heap.obj(o), k) {
            Some(v) => v,
            None => {
                let next = skip_holes(vm, o, k, len, true);
                if next > k {
                    // Only holes up to there: nothing but separators.
                    push_gaps(vm, &mut out, sep, next - k.max(1))?;
                    k = next;
                    continue;
                }
                fetch(vm, o, k)?
            }
        };
        if k > 0 && gap > 0 {
            out.push(vm.heap.peek(sep));
        }
        if let Some(s) = v.as_string() {
            out.push(vm.heap.view(s));
        } else if let Some(n) = v.as_int() {
            let mut buf = [0; 12];
            out.push(View::Latin1(number::write_int(n, &mut buf).as_bytes()));
        } else if !v.is_nullish() {
            vm.root(v);
            let s = vm.to_string(v)?;
            out.push(vm.heap.view(s));
        }
        vm.release(mark);
        check_text(vm, out.len(), &mut checked)?;
        vm.tick()?;
        k += 1;
    }
    Ok(out.finish(vm))
}

fn to_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = vm.to_object(c.this)?;
    vm.root(o.into());
    let f = vm.get(o, Atom::JOIN)?;
    let f = if vm.is_callable(f) {
        f
    } else {
        vm.intr.object_to_string.into()
    };
    vm.call(f, o.into(), &[])
}
fn to_locale_string(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, len) = this_len(vm, c)?;
    // The languages and options are for every item to read.
    let wishes = [c.arg(vm, 0), c.arg(vm, 1)];
    without_cycles(vm, o, |vm| {
        let name = vm.intern("toLocaleString");
        let mut out = Text::Narrow(Vec::new());
        let mut checked = 1 << 20;
        for k in 0..len {
            let mark = vm.mark();
            if k > 0 {
                out.push(View::Latin1(b","));
            }
            let v = fetch(vm, o, k)?;
            if !v.is_nullish() {
                let s = vm.invoke(v, name, &wishes)?;
                let s = vm.to_string(s)?;
                out.push(vm.heap.view(s));
            }
            vm.release(mark);
            check_text(vm, out.len(), &mut checked)?;
            vm.tick()?;
        }
        Ok(out.finish(vm))
    })
}

// ---- Sorting ----

fn comparator(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = c.arg(vm, 0);
    if f.is_undefined() || vm.is_callable(f) {
        return Ok(f);
    }
    Err(vm.type_error("The comparison function must be a function or undefined"))
}
fn sort(vm: &mut Vm, c: &Call) -> Res<Value> {
    let compare = comparator(vm, c)?;
    let (o, len) = this_len(vm, c)?;
    work(vm, o);
    if len < 2 {
        return Ok(o.into());
    }
    let mut items: Vec<Value>;
    // Undefined goes last without anybody being asked.
    let mut undefined = 0_usize;
    if plain(vm, o) {
        let elems = vm.heap.obj(o).elems();
        items = Vec::with_capacity(elems.len());
        for &v in elems {
            if v.is_undefined() {
                undefined += 1;
            } else if !v.is_empty() {
                items.push(v);
            }
        }
    } else {
        items = Vec::new();
        let mut k = 0;
        while let Some(v) = next_present(vm, o, &mut k, len)? {
            if v.is_undefined() {
                undefined += 1;
            } else {
                items.push(v);
            }
            k += 1;
            vm.tick()?;
        }
    }
    let mut sorted = sort_values(vm, items, compare)?;
    sorted.resize(sorted.len() + undefined, Value::UNDEFINED);

    let count = sorted.len();
    if open(vm, o).is_some_and(|n| n as u64 == len) {
        // Holes are gone from it and nothing is added, so there is room.
        let elems = vm.heap.elems_in_place(o);
        if elems.len() >= count {
            elems[..count].copy_from_slice(&sorted);
            vm.heap.cut_elems(o, count);
        } else {
            let before = vm.heap.obj(o).room();
            *vm.heap.elems_mut(o) = sorted;
            note_growth(vm, o, before);
        }
        return Ok(o.into());
    }
    let mark = vm.mark();
    for (k, v) in sorted.into_iter().enumerate() {
        put(vm, o, k as u64, v)?;
        vm.release(mark);
        vm.tick()?;
    }
    // As many holes as before, all at the end now.
    let mut k = count as u64;
    while k < len {
        k = skip_holes(vm, o, k, len, false);
        if k < len {
            remove(vm, o, k)?;
            vm.release(mark);
            vm.tick()?;
            k += 1;
        }
    }
    Ok(o.into())
}
fn to_sorted(vm: &mut Vm, c: &Call) -> Res<Value> {
    let compare = comparator(vm, c)?;
    let (o, len) = this_len(vm, c)?;
    let out = Out::new(vm, len)?;
    copy_filled(vm, &out, 0, o, 0, len)?;
    let mut items: Vec<Value> = Vec::new();
    let mut undefined = 0_usize;
    if let Kind::Array(_) = vm.heap.obj(out.a).kind {
        items = vm.heap.obj(out.a).elems().to_vec();
        items.retain(|v| !v.is_undefined());
        undefined = len as usize - items.len();
    }
    let mut sorted = sort_values(vm, items, compare)?;
    sorted.resize(sorted.len() + undefined, Value::UNDEFINED);
    vm.heap.give_elems(out.a, sorted);
    Ok(out.a.into())
}

/// Sorts values among which there is no undefined, as `sort` does. They stay
/// protected from the collector until the native function returns.
fn sort_values(vm: &mut Vm, mut items: Vec<Value>, compare: Value) -> Res<Vec<Value>> {
    vm.reserve(items.len() * 24)?;
    vm.new_array(items.clone());
    if items.len() < 2 {
        return Ok(items);
    }
    if compare.is_undefined() {
        return sort_as_text(vm, items);
    }
    if sort_by_known(vm, &mut items, compare)? {
        return Ok(items);
    }
    let mark = vm.mark();
    merge_sort(vm, &mut items, |vm, a, b| {
        let r = vm.call(compare, Value::UNDEFINED, &[a, b])?;
        let below = match r.as_int() {
            Some(n) => n < 0,
            None => vm.to_number(r)? < 0.0,
        };
        vm.release(mark);
        Ok(below)
    })?;
    Ok(items)
}

/// A number that orders integers as their decimal digits would.
fn digits_order(n: i32) -> u64 {
    const TENS: [u64; 11] = [
        1,
        10,
        100,
        1_000,
        10_000,
        100_000,
        1_000_000,
        10_000_000,
        100_000_000,
        1_000_000_000,
        10_000_000_000,
    ];
    let a = u64::from(n.unsigned_abs());
    let digits = if a == 0 { 1 } else { a.ilog10() as usize + 1 };
    // Digits first, then the shorter of two that start alike. The minus sign
    // comes before every digit.
    (u64::from(n >= 0) << 63) | ((a * TENS[10 - digits]) << 4) | digits as u64
}

/// The order without a comparison function: by the values as strings.
/// Letters in all texts together, from which on sorting them may take long.
const LONG_TEXTS: usize = 1 << 25;
fn sort_as_text(vm: &mut Vm, mut items: Vec<Value>) -> Res<Vec<Value>> {
    if items.iter().all(|v| v.is_int()) {
        items.sort_by_cached_key(|v| digits_order(v.as_int().unwrap_or(0)));
        return Ok(items);
    }
    // Each value becomes a string once, however often it is compared.
    let mut entries: Vec<(u64, Str, Value)> = Vec::with_capacity(items.len());
    let texts = vm.new_array(Vec::new());
    let mark = vm.mark();
    let (mut wide, mut total) = (false, 0_usize);
    for &v in &items {
        let s = match v.as_string() {
            Some(s) => s,
            None => {
                let s = vm.to_string(v)?;
                vm.heap.push_elem(texts, s.into());
                vm.release(mark);
                s
            }
        };
        vm.heap.flatten(s);
        wide |= matches!(vm.heap.peek(s), View::Wide(_));
        total = total.saturating_add(vm.heap.str_len(s));
        entries.push((0, s, v));
        vm.tick()?;
    }
    if total > LONG_TEXTS {
        // Long texts that differ only at the end, as cut from one, can take
        // for ever to compare. This way of sorting can be stopped.
        merge_sort(vm, &mut entries, |vm, a, b| {
            let (x, y) = (vm.heap.peek(a.1), vm.heap.peek(b.1));
            let below = compare_text(x, y) == Ordering::Less;
            let looked = x.len().min(y.len()) >> 6;
            vm.tick_by(1 + looked)?;
            Ok(below)
        })?;
        for (place, e) in items.iter_mut().zip(entries) {
            *place = e.2;
        }
        return Ok(items);
    }
    // The first characters as one number settle most comparisons without
    // going to the strings.
    for e in &mut entries {
        let view = vm.heap.peek(e.1);
        e.0 = match view {
            View::Latin1(s) if !wide => {
                (0..8).fold(0, |n, i| n << 8 | u64::from(s.get(i).copied().unwrap_or(0)))
            }
            _ => (0..4).fold(0, |n, i| {
                n << 16 | u64::from(if i < view.len() { view.at(i) } else { 0 })
            }),
        };
    }
    let heap = &vm.heap;
    entries.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| compare_text(heap.peek(a.1), heap.peek(b.1)))
    });
    for (place, e) in items.iter_mut().zip(entries) {
        *place = e.2;
    }
    Ok(items)
}
fn compare_text(a: View<'_>, b: View<'_>) -> Ordering {
    match (a, b) {
        (View::Latin1(a), View::Latin1(b)) => a.cmp(b),
        (View::Wide(a), View::Wide(b)) => a.cmp(b),
        _ => a.units().cmp(b.units()),
    }
}

/// `(a, b) => a - b`, or `a.key - b.key`: the key, and whether it is the
/// other way round. Read from the compiled function.
fn known_comparison(vm: &Vm, f: Value) -> Option<(Option<Atom>, bool)> {
    let ob = vm.heap.obj(f.as_object()?);
    let Kind::Closure { func, .. } = ob.kind else {
        return None;
    };
    if ob.has(flag::CLASS) {
        return None;
    }
    let code = vm.code_of(func)?;
    if code.params != 2
        || code.rest.is_some()
        || code.args_object != ArgsObject::None
        || code.is_async
        || code.is_generator
    {
        return None;
    }
    let order = |a: u16, b: u16| match (a, b) {
        (0, 1) => Some(false),
        (1, 0) => Some(true),
        _ => None,
    };
    match code.ops[..] {
        [Op::Sub { dst, a, b }, Op::Return { src }, ..] if src == dst => Some((None, order(a, b)?)),
        [Op::GetField {
            dst: x,
            obj: a,
            site: s,
        }, Op::GetField {
            dst: y,
            obj: b,
            site: t,
        }, Op::Sub { dst, a: p, b: q }, Op::Return { src }, ..]
            if src == dst && p == x && q == y && x != y && x != b =>
        {
            let first = code.sites.get(s as usize)?.key;
            let second = code.sites.get(t as usize)?.key;
            (first == second).then_some((Some(first), order(a, b)?))
        }
        _ => None,
    }
}
/// Sorts by numbers without calling the comparison function, when it is one
/// everybody writes and calling it could have no effect.
fn sort_by_known(vm: &mut Vm, items: &mut [Value], compare: Value) -> Res<bool> {
    if items.len() < 6 {
        return Ok(false);
    }
    let numbers = items.iter().all(|v| v.is_number());
    if !numbers && !items.iter().all(|v| v.is_object()) {
        return Ok(false);
    }
    let func = compare.as_object().map(|f| match vm.heap.obj(f).kind {
        Kind::Closure { func, .. } => vm.code_of(func).is_none(),
        _ => false,
    });
    if func == Some(true) {
        // A function is compiled when it is first called, so call it once.
        let mark = vm.mark();
        let r = vm.call(compare, Value::UNDEFINED, &[items[0], items[1]])?;
        vm.to_number(r)?;
        vm.release(mark);
    }
    let Some((name, down)) = known_comparison(vm, compare) else {
        return Ok(false);
    };
    if name.is_none() && numbers && items.iter().all(|v| v.is_int()) {
        if down {
            items.sort_unstable_by_key(|v| std::cmp::Reverse(v.as_int()));
        } else {
            items.sort_unstable_by_key(|v| v.as_int());
        }
        return Ok(true);
    }
    let mut keyed: Vec<(f64, Value)> = Vec::with_capacity(items.len());
    for &v in items.iter() {
        let n = match (name, v.as_object()) {
            (None, _) => v.as_num(),
            (Some(name), Some(o)) if !vm.heap.obj(o).has(flag::EXOTIC) => {
                vm.own_data(o, name).and_then(Value::as_num)
            }
            _ => None,
        };
        match n {
            Some(n) if !n.is_nan() => keyed.push((n, v)),
            _ => return Ok(false),
        }
    }
    let order = |a: f64, b: f64| a.partial_cmp(&b).unwrap_or(Ordering::Equal);
    if down {
        keyed.sort_by(|a, b| order(b.0, a.0));
    } else {
        keyed.sort_by(|a, b| order(a.0, b.0));
    }
    for (place, e) in items.iter_mut().zip(keyed) {
        *place = e.1;
    }
    Ok(true)
}

/// A stable merge sort whose comparison can fail, run scripts and contradict
/// itself: whatever it answers, every index comes from the lengths alone.
/// Stretches already in order are taken as they are, and short ones are
/// filled up by insertion with a binary search, to ask as little as possible.
///
/// The caller keeps the values alive. After an error the order is undefined
/// and some values may be there twice.
pub(crate) fn merge_sort<T: Copy>(
    vm: &mut Vm,
    v: &mut [T],
    mut below: impl FnMut(&mut Vm, T, T) -> Res<bool>,
) -> Res<()> {
    let n = v.len();
    if n < 2 {
        return Ok(());
    }
    // Between 16 and 32, so that the number of runs is near a power of two.
    let (mut shortest, mut odd) = (n, 0);
    while shortest >= 32 {
        odd |= shortest & 1;
        shortest >>= 1;
    }
    shortest += odd;

    let mut spare: Vec<T> = Vec::with_capacity(n / 2 + 1);
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at < n {
        let mut end = at + 1;
        if end < n {
            let falling = below(vm, v[end], v[at])?;
            end += 1;
            while end < n && below(vm, v[end], v[end - 1])? == falling {
                end += 1;
            }
            if falling {
                v[at..end].reverse();
            }
        }
        let want = (at + shortest).min(n);
        while end < want {
            let x = v[end];
            let (mut low, mut high) = (at, end);
            while low < high {
                let mid = low + (high - low) / 2;
                if below(vm, x, v[mid])? {
                    high = mid;
                } else {
                    low = mid + 1;
                }
            }
            v.copy_within(low..end, low + 1);
            v[low] = x;
            end += 1;
        }
        runs.push((at, end));
        at = end;
        // Merges neighbours of similar size, so that nothing is moved more
        // than about log n times.
        while runs.len() > 1 {
            let size = |i: usize| runs[i].1 - runs[i].0;
            let i = runs.len() - 2;
            if (i > 0 && size(i - 1) <= size(i) + size(i + 1))
                || (i > 1 && size(i - 2) <= size(i - 1) + size(i))
            {
                let i = if size(i - 1) < size(i + 1) { i - 1 } else { i };
                merge_runs(vm, v, &mut runs, i, &mut spare, &mut below)?;
            } else if size(i) <= size(i + 1) {
                merge_runs(vm, v, &mut runs, i, &mut spare, &mut below)?;
            } else {
                break;
            }
        }
    }
    while runs.len() > 1 {
        let size = |i: usize| runs[i].1 - runs[i].0;
        let mut i = runs.len() - 2;
        if i > 0 && size(i - 1) < size(i + 1) {
            i -= 1;
        }
        merge_runs(vm, v, &mut runs, i, &mut spare, &mut below)?;
    }
    Ok(())
}
/// Merges runs `i` and `i + 1`. The shorter one is put aside.
fn merge_runs<T: Copy>(
    vm: &mut Vm,
    v: &mut [T],
    runs: &mut Vec<(usize, usize)>,
    i: usize,
    spare: &mut Vec<T>,
    below: &mut impl FnMut(&mut Vm, T, T) -> Res<bool>,
) -> Res<()> {
    let (low, mid) = runs[i];
    let (_, high) = runs.remove(i + 1);
    runs[i] = (low, high);
    if !below(vm, v[mid], v[mid - 1])? {
        return Ok(());
    }
    spare.clear();
    if mid - low <= high - mid {
        spare.extend_from_slice(&v[low..mid]);
        let (mut a, mut b, mut to) = (0, mid, low);
        while a < spare.len() && b < high {
            if below(vm, v[b], spare[a])? {
                v[to] = v[b];
                b += 1;
            } else {
                v[to] = spare[a];
                a += 1;
            }
            to += 1;
        }
        let left = spare.len() - a;
        v[to..to + left].copy_from_slice(&spare[a..]);
    } else {
        spare.extend_from_slice(&v[mid..high]);
        let (mut a, mut b, mut to) = (mid, spare.len(), high);
        while a > low && b > 0 {
            to -= 1;
            if below(vm, spare[b - 1], v[a - 1])? {
                a -= 1;
                v[to] = v[a];
            } else {
                b -= 1;
                v[to] = spare[b];
            }
        }
        v[to - b..to].copy_from_slice(&spare[..b]);
    }
    Ok(())
}

// ---- Iterators ----

pub(crate) fn new_array_iterator(vm: &mut Vm, target: Value, kind: IterKind) -> Value {
    let data = IterData {
        kind,
        target,
        at: 0,
        extra: [Value::UNDEFINED; 3],
    };
    vm.new_with(vm.intr.array_iterator_proto, Kind::Iter(Box::new(data)))
        .into()
}
/// `keys`, `values` and `entries`, by the number in `data`.
fn iterate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = vm.to_object(c.this)?;
    let kind = match c.data {
        0 => IterKind::ArrayKeys,
        1 => IterKind::ArrayValues,
        _ => IterKind::ArrayEntries,
    };
    Ok(new_array_iterator(vm, o.into(), kind))
}

/// One step of an array iterator without a result object: the next value,
/// or nothing at the end. `None` when `iter` is something else.
pub(crate) fn fast_next(vm: &mut Vm, iter: Obj) -> Option<Res<Option<Value>>> {
    let (kind, target, at) = match &vm.heap.head(iter).kind {
        Kind::Iter(d)
            if matches!(
                d.kind,
                IterKind::ArrayValues | IterKind::ArrayKeys | IterKind::ArrayEntries
            ) =>
        {
            (d.kind, d.target, d.at)
        }
        _ => return None,
    };
    let Some(o) = target.as_object() else {
        return Some(Ok(None));
    };
    let step = array_step(vm, o, kind, at);
    if let Kind::Iter(d) = &mut vm.heap.obj_mut(iter).kind {
        match step {
            Ok(Some(_)) => d.at = at + 1,
            // Over for good, whatever happens to the array.
            _ => d.target = Value::UNDEFINED,
        }
    }
    Some(step)
}
#[inline]
fn array_step(vm: &mut Vm, o: Obj, kind: IterKind, at: u64) -> Res<Option<Value>> {
    let ob = vm.heap.obj(o);
    let mut typed = false;
    let len = match ob.kind {
        Kind::Array(len) => u64::from(len),
        Kind::Typed(_) => {
            typed = true;
            match vm.typed_len(o) {
                Some(len) => len as u64,
                None => {
                    return Err(vm.type_error("The typed array's buffer is detached or too short"))
                }
            }
        }
        _ => vm.length_of(o)? as u64,
    };
    if at >= len {
        return Ok(None);
    }
    if kind == IterKind::ArrayKeys {
        return Ok(Some(idx(at)));
    }
    let v = if typed {
        let v = vm.typed_get(o, at as usize).unwrap_or(Value::UNDEFINED);
        vm.root(v)
    } else {
        fetch(vm, o, at)?
    };
    if kind == IterKind::ArrayEntries {
        return Ok(Some(vm.new_array(vec![idx(at), v]).into()));
    }
    Ok(Some(v))
}
fn iterator_next(vm: &mut Vm, c: &Call) -> Res<Value> {
    match c.this.as_object().and_then(|o| fast_next(vm, o)) {
        Some(step) => {
            let v = step?;
            Ok(vm.iter_result(v.unwrap_or_default(), v.is_none()))
        }
        None => Err(vm.type_error("next was called on something that is not an array iterator")),
    }
}

// ---- Setting up ----

/// Makes `Array.prototype`, empty, for whoever needs it before [`init`].
pub(crate) fn init_proto(vm: &mut Vm) {
    if vm.intr.array_proto.is_none() {
        vm.intr.array_proto = vm.new_with(vm.intr.object_proto, Kind::Array(0));
    }
}

pub(crate) fn init(vm: &mut Vm) {
    init_proto(vm);
    let p = vm.intr.array_proto;
    let array = vm.def_class("Array", 1, construct, p);
    vm.intr.array = array;
    vm.def_fn(array, "isArray", 1, is_array);
    vm.def_fn(array, "from", 1, from);
    // The numbers of the two functions every call makes closures of travel
    // with the function itself.
    let name = vm.intern("fromAsync");
    let id = vm.register(name, 1, from_async);
    let yes = vm.register(Atom::EMPTY, 1, from_async_fulfilled);
    let no = vm.register(Atom::EMPTY, 1, from_async_rejected);
    let f = vm.new_closure(id, vec![Value::from_u32(yes), Value::from_u32(no)]);
    vm.put_new(array, name, f.into(), attr::HIDDEN);
    vm.def_fn(array, "of", 0, of);
    vm.intr.array_species = vm.def_getter(array, sym::SPECIES, species_getter);

    vm.def_fn(p, "at", 1, at);
    vm.def_fn(p, "concat", 1, concat);
    vm.def_fn(p, "copyWithin", 2, copy_within);
    vm.def_fn(p, "fill", 1, fill);
    vm.def_fn_data(p, "find", 1, find, 0);
    vm.def_fn_data(p, "findIndex", 1, find, 1);
    vm.def_fn_data(p, "findLast", 1, find, 2);
    vm.def_fn_data(p, "findLastIndex", 1, find, 3);
    vm.def_fn(p, "lastIndexOf", 1, last_index_of);
    vm.def_fn(p, "pop", 0, pop);
    vm.def_fn(p, "push", 1, push);
    vm.def_fn(p, "reverse", 0, reverse);
    vm.def_fn(p, "shift", 0, shift);
    vm.def_fn(p, "unshift", 1, unshift);
    vm.def_fn(p, "slice", 2, slice);
    vm.def_fn(p, "sort", 1, sort);
    vm.def_fn(p, "splice", 2, splice);
    vm.def_fn(p, "includes", 1, includes);
    vm.def_fn(p, "indexOf", 1, index_of);
    vm.def_fn(p, "join", 1, join);
    vm.def_fn_data(p, "keys", 0, iterate, 0);
    vm.def_fn_data(p, "entries", 0, iterate, 2);
    let values = vm.def_fn_data(p, "values", 0, iterate, 1);
    vm.intr.array_values = values;
    vm.def_fn(p, "forEach", 1, for_each);
    vm.def_fn(p, "filter", 1, filter);
    vm.def_fn(p, "flat", 0, flat);
    vm.def_fn(p, "flatMap", 1, flat_map);
    vm.def_fn(p, "map", 1, map);
    vm.def_fn_data(p, "every", 1, some_every, 0);
    vm.def_fn_data(p, "some", 1, some_every, 1);
    vm.def_fn(p, "reduce", 1, reduce);
    vm.def_fn(p, "reduceRight", 1, reduce_right);
    vm.def_fn(p, "toReversed", 0, to_reversed);
    vm.def_fn(p, "toSorted", 1, to_sorted);
    vm.def_fn(p, "toSpliced", 2, to_spliced);
    vm.def_fn(p, "with", 2, with);
    vm.def_fn(p, "toLocaleString", 0, to_locale_string);
    vm.intr.array_to_string = vm.def_fn(p, "toString", 0, to_string);
    vm.put_new(p, sym::ITERATOR, values.into(), attr::HIDDEN);

    // Names `with (array)` must not take from the array, or old pages with a
    // variable of the same name would break.
    let hidden = vm.new_with(Obj::NONE, Kind::PLAIN);
    for name in [
        "at",
        "copyWithin",
        "entries",
        "fill",
        "find",
        "findIndex",
        "findLast",
        "findLastIndex",
        "flat",
        "flatMap",
        "includes",
        "keys",
        "toReversed",
        "toSorted",
        "toSpliced",
        "values",
    ] {
        vm.def_value(hidden, name, Value::TRUE, attr::ALL);
    }
    vm.put_new(p, sym::UNSCOPABLES, hidden.into(), attr::C);

    if vm.intr.array_iterator_proto.is_none() {
        vm.intr.array_iterator_proto = vm.new_with(vm.intr.iterator_proto, Kind::PLAIN);
    }
    let ip = vm.intr.array_iterator_proto;
    vm.intr.array_iterator_next = vm.def_fn(ip, "next", 0, iterator_next);
    vm.def_tag(ip, "Array Iterator");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::Limits;

    fn engine() -> Vm {
        Vm::new(Limits::default())
    }
    fn run(vm: &mut Vm, this: impl Into<Value>, name: &str, args: &[Value]) -> Res<Value> {
        let key = vm.intern(name);
        vm.invoke(this.into(), key, args)
    }
    /// A value as an array literal would spell it.
    fn spell(vm: &mut Vm, v: Value) -> String {
        let Some(o) = v
            .as_object()
            .filter(|&o| matches!(vm.heap.obj(o).kind, Kind::Array(_)))
        else {
            return vm.show(v);
        };
        let len = vm.length_of(o).unwrap() as u64;
        let mut parts = Vec::new();
        for k in 0..len {
            let key = key(vm, k);
            parts.push(match vm.has_own(o, key).unwrap() {
                true => {
                    let v = vm.get(o, key).unwrap();
                    spell(vm, v)
                }
                false => "-".into(),
            });
        }
        format!("[{}]", parts.join(" "))
    }
    fn outcome(vm: &mut Vm, r: Res<Value>) -> String {
        match r {
            Ok(v) => spell(vm, v),
            Err(t) => format!("throws {}", vm.describe(t.0)),
        }
    }
    fn ints(vm: &mut Vm, list: &[i32]) -> Obj {
        vm.new_array(list.iter().map(|&n| Value::int(n)).collect())
    }
    fn function(vm: &mut Vm, f: crate::vm::NativeFn) -> Value {
        vm.new_native(Atom::EMPTY, 0, f).into()
    }
    fn random(seed: &mut u64) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 16) as u32
    }

    fn falling(vm: &mut Vm, c: &Call) -> Res<Value> {
        let (a, b) = (c.arg(vm, 0), c.arg(vm, 1));
        Ok(Value::num(vm.to_number(b)? - vm.to_number(a)?))
    }
    fn tens(vm: &mut Vm, c: &Call) -> Res<Value> {
        let (a, b) = (c.arg(vm, 0), c.arg(vm, 1));
        Ok(Value::num(
            (vm.to_number(a)? / 10.0).floor() - (vm.to_number(b)? / 10.0).floor(),
        ))
    }
    fn liar(vm: &mut Vm, _: &Call) -> Res<Value> {
        let mut r = vm.random;
        let n = random(&mut r) as i32;
        vm.random = r;
        Ok(Value::int(n))
    }
    fn even(vm: &mut Vm, c: &Call) -> Res<Value> {
        let a = c.arg(vm, 0);
        Ok((a.as_int().unwrap_or(1) % 2 == 0).into())
    }
    fn pair(vm: &mut Vm, c: &Call) -> Res<Value> {
        let list = c.args(vm);
        Ok(vm.new_array(list[..2].to_vec()).into())
    }
    fn sum(vm: &mut Vm, c: &Call) -> Res<Value> {
        let (a, b, k) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
        let (a, b) = (vm.to_string(a)?, vm.to_string(b)?);
        let s = vm.concat(a, b)?;
        let k = vm.to_string(k)?;
        Ok(vm.concat(s, k)?.into())
    }
    fn shrink(vm: &mut Vm, c: &Call) -> Res<Value> {
        if let Some(o) = c.arg(vm, 2).as_object() {
            run(vm, o, "pop", &[])?;
        }
        Ok(c.arg(vm, 0))
    }

    #[test]
    fn default_order_of_integers_is_that_of_their_digits() {
        let mut list = vec![
            0,
            1,
            -1,
            10,
            9,
            100,
            -10,
            -100,
            -9,
            2,
            19,
            i32::MAX,
            i32::MIN,
            21,
            210,
            1_000_000_000,
            5,
        ];
        let mut by_text = list.clone();
        by_text.sort_by_key(|n| n.to_string());
        list.sort_by_key(|&n| digits_order(n));
        assert_eq!(list, by_text);
    }

    #[test]
    fn merge_sort_is_stable_at_every_length() {
        let mut vm = engine();
        let mut seed = 88_172_645_463_325_252;
        for n in (0..200).chain([1000, 4097]) {
            for spread in [2, 10, 1 << 20] {
                let list: Vec<(u32, usize)> =
                    (0..n).map(|i| (random(&mut seed) % spread, i)).collect();
                let (mut ours, mut theirs) = (list.clone(), list);
                theirs.sort_by_key(|e| e.0);
                merge_sort(&mut vm, &mut ours, |_, a, b| Ok(a.0 < b.0)).unwrap();
                assert_eq!(ours, theirs);
            }
        }
    }

    #[test]
    fn a_lying_comparison_loses_no_elements() {
        let mut vm = engine();
        let f = function(&mut vm, liar);
        for n in [2, 7, 33, 500] {
            let a = ints(&mut vm, &(0..n).collect::<Vec<_>>());
            run(&mut vm, a, "sort", &[f]).unwrap();
            let mut left: Vec<i32> = vm
                .heap
                .obj(a)
                .elems()
                .iter()
                .map(|v| v.as_int().unwrap())
                .collect();
            left.sort_unstable();
            assert_eq!(left, (0..n).collect::<Vec<_>>());
        }
    }

    #[test]
    fn default_sort_compares_strings_and_keeps_undefined_and_holes_last() {
        let mut vm = engine();
        let words =
            ["b", "abcdefghij", "abcdefghi", "", "ab\u{100}", "é", "zz"].map(|s| vm.new_str(s));
        let mut list = words.to_vec();
        list.extend([
            Value::UNDEFINED,
            Value::int(10),
            Value::EMPTY,
            Value::int(9),
            Value::NULL,
            Value::double(1.5),
        ]);
        let a = vm.new_array(list);
        let sorted = run(&mut vm, a, "sort", &[]).unwrap();
        let wanted = "[\"\" 1.5 10 9 \"abcdefghi\" \"abcdefghij\" \"ab\u{100}\" \"b\" null \"zz\" \"é\" undefined -]";
        assert_eq!(spell(&mut vm, sorted), wanted);
    }

    #[test]
    fn join_ends_cycles_and_widens_its_text() {
        let mut vm = engine();
        let wide = vm.new_str("ж");
        let inner = ints(&mut vm, &[1, 2]);
        let list = vec![
            Value::int(-7),
            Value::NULL,
            wide,
            inner.into(),
            Value::EMPTY,
            Value::double(0.5),
            Value::TRUE,
        ];
        let a = vm.new_array(list);
        vm.heap.push_elem(a, a.into());
        set_len(&mut vm, a, 10);
        let r = run(&mut vm, a, "join", &[]).unwrap();
        assert_eq!(vm.to_text(r).unwrap(), "-7,,ж,1,2,,0.5,true,,,");
        assert!(vm.joining.is_empty());
        let holes = create(&mut vm, 4).unwrap();
        let dash = vm.new_str("ab");
        let r = run(&mut vm, holes, "join", &[dash]).unwrap();
        assert_eq!(vm.to_text(r).unwrap(), "ababab");
        let huge = create(&mut vm, u64::from(u32::MAX)).unwrap();
        assert!(run(&mut vm, huge, "join", &[]).is_err());
    }

    #[test]
    fn enormous_empty_arrays_are_walked_quickly() {
        let mut vm = engine();
        let a = create(&mut vm, u64::from(u32::MAX)).unwrap();
        vm.set_index(a, 4_294_967_293.0, Value::int(8)).unwrap();
        let found = run(&mut vm, a, "indexOf", &[Value::int(8)]).unwrap();
        assert_eq!(found.as_num(), Some(4_294_967_293.0));
        let f = function(&mut vm, even);
        let kept = run(&mut vm, a, "filter", &[f]).unwrap();
        assert_eq!(spell(&mut vm, kept), "[8]");
        run(&mut vm, a, "sort", &[]).unwrap();
        assert_eq!(vm.get_index(a, 0.0).unwrap(), Value::int(8));
        assert_eq!(vm.length_of(a).unwrap(), 4_294_967_295.0);
    }

    #[test]
    fn shifted_elements_stay_indexed_through_growth_collection_and_sparse_writes() {
        let mut vm = engine();
        vm.eval_script(
            "var a = Array.from({length: 513}, (_, i) => ({i}));
             for(let i=0; i<240; i++) if(a.shift().i !== i) throw i;
             a.label = 'kept'; a[3] = {i: 42}; a.push({i: 513});",
            "queue.js",
        )
        .unwrap();
        vm.collect_garbage();
        let result = vm
            .eval_script(
                "let checks = [a.label, a.length, a[0].i, a[3].i, a.pop().i];
             a.length = 80; a.unshift({i: 1}); checks.push(a[1].i, a[80].i);
             a.shift(); delete a[4]; a.shift(); checks.push(3 in a);
             Object.defineProperty(a, '5', {get(){return 99}});
             checks.push(a[0].i, a[5], a.length); checks.join()",
                "queue.js",
            )
            .unwrap();
        assert_eq!(
            vm.describe(result),
            "kept,274,240,42,513,240,319,false,241,99,79"
        );
    }

    #[test]
    fn queues_can_empty_from_either_end_and_start_again() {
        let mut vm = engine();
        let result = vm
            .eval_script(
                "var a = [], ok = true;
             for(let count of [63,64,65,127,128,4096]){
                for(let i=0;i<count;i++) a.push(i);
                for(let i=0;i<count;i++) if(a.shift()!==i) ok=false;
                for(let i=0;i<count;i++) a[i]=i;
                a.shift();
                for(let i=count-1;i>0;i--) if(a.pop()!==i) ok=false;
                if(a.length || a.shift()!==undefined) ok=false;
             }
             a.push(37); ok && a[0]===37",
                "queue.js",
            )
            .unwrap();
        assert_eq!(result, Value::TRUE);
    }

    #[test]
    fn shifted_holes_observe_new_prototypes_and_read_only_lengths() {
        let mut vm = engine();
        let result = vm
            .eval_script(
                "let a = Array.from({length: 256}, (_, i) => i);
             a.shift(); delete a[1];
             let proto = Object.create(Array.prototype); proto[1] = 99;
             Object.setPrototypeOf(a, proto);
             let first = a.shift(), inherited = a[0], threw = false;
             Object.defineProperty(a, 'length', {writable: false});
             try { a.shift() } catch(e) { threw = e instanceof TypeError }
             let len = 0, item = {get length(){len++;return 2}, set length(n){}, 1: 23};
             Array.prototype.shift.call(item);
             [first, inherited, a.length, threw, len, item[0]].join()",
                "queue.js",
            )
            .unwrap();
        assert_eq!(vm.describe(result), "1,99,254,true,1,23");
    }

    #[test]
    fn iterators_follow_the_array_and_end_for_good() {
        let mut vm = engine();
        let a = ints(&mut vm, &[5]);
        let it = run(&mut vm, a, "entries", &[])
            .unwrap()
            .as_object()
            .unwrap();
        run(&mut vm, a, "push", &[Value::int(6)]).unwrap();
        for wanted in ["[0 5]", "[1 6]"] {
            let v = fast_next(&mut vm, it).unwrap().unwrap().unwrap();
            assert_eq!(spell(&mut vm, v), wanted);
        }
        assert_eq!(fast_next(&mut vm, it).unwrap().unwrap(), None);
        run(&mut vm, a, "push", &[Value::int(7)]).unwrap();
        assert_eq!(fast_next(&mut vm, it).unwrap().unwrap(), None);
        assert!(fast_next(&mut vm, a).is_none());
    }

    #[test]
    fn from_async_waits_for_every_element() {
        let mut vm = engine();
        let late = vm.new_promise();
        let like = vm.new_object();
        vm.set(like, Atom::LENGTH, Value::int(2)).unwrap();
        vm.set_index(like, 0.0, late.into()).unwrap();
        vm.set_index(like, 1.0, Value::int(4)).unwrap();
        let list = vm.new_array(vec![Value::int(1), late.into()]);
        let f = function(&mut vm, pair);
        let array = vm.intr.array;
        let first = run(&mut vm, array, "fromAsync", &[like.into()]).unwrap();
        let second = run(&mut vm, array, "fromAsync", &[list.into(), f]).unwrap();
        let bad = run(&mut vm, array, "fromAsync", &[Value::NULL]).unwrap();
        vm.run_jobs().unwrap();
        assert_eq!(vm.promise_state(first), crate::vm::PromiseState::Pending);
        assert!(matches!(
            vm.promise_state(bad),
            crate::vm::PromiseState::Rejected(_)
        ));
        vm.fulfill_promise(late, Value::int(3));
        vm.run_jobs().unwrap();
        for (p, wanted) in [(first, "[3 4]"), (second, "[[1 0] [3 1]]")] {
            let crate::vm::PromiseState::Fulfilled(v) = vm.promise_state(p) else {
                panic!("not fulfilled")
            };
            assert_eq!(spell(&mut vm, v), wanted);
        }
    }

    /// Runs the same random calls on ordinary arrays, which take the short
    /// ways, and on arrays with an element far out on their prototype, which
    /// must take the long ones.
    #[test]
    fn short_and_long_ways_agree() {
        let mut vm = engine();
        let array_proto = vm.intr.array_proto;
        let far = vm.new_with(array_proto, Kind::PLAIN);
        vm.set_index(far, 1e6, Value::NULL).unwrap();
        let fs = [falling, tens, even, pair, sum, shrink].map(|f| function(&mut vm, f));
        let names = [
            "at",
            "concat",
            "copyWithin",
            "fill",
            "find",
            "findIndex",
            "findLast",
            "findLastIndex",
            "lastIndexOf",
            "pop",
            "push",
            "reverse",
            "shift",
            "unshift",
            "slice",
            "sort",
            "splice",
            "includes",
            "indexOf",
            "join",
            "forEach",
            "filter",
            "flat",
            "flatMap",
            "map",
            "every",
            "some",
            "reduce",
            "reduceRight",
            "toReversed",
            "toSorted",
            "toSpliced",
            "with",
            "toString",
            "toLocaleString",
        ];
        let mut seed = 0x9E37_79B9_7F4A_7C15;
        let keep = vm.mark();
        let words = ["x", "yy", "ж"].map(|s| vm.new_str(s));
        let keep_words = vm.new_array(words.to_vec());
        vm.roots
            .extend([Value::object(far), Value::object(keep_words)]);
        vm.roots.extend(fs);
        let _ = keep;
        for round in 0..3_500 {
            let mark = vm.mark();
            let value = |vm: &mut Vm, seed: &mut u64, deep: bool| match random(seed) % 12 {
                0 | 1 => Value::EMPTY,
                2 => Value::UNDEFINED,
                3 => Value::double(f64::from(random(seed) % 9) / 2.0),
                4 => words[random(seed) as usize % 3],
                5 if deep => vm
                    .new_array(vec![Value::int(1), Value::EMPTY, Value::UNDEFINED])
                    .into(),
                6 => Value::NAN,
                n => Value::int(n as i32 * 7 - 50),
            };
            let n = random(&mut seed) % 9;
            let mut list = Vec::new();
            for _ in 0..n {
                list.push(value(&mut vm, &mut seed, true));
            }
            let name = names[round % names.len()];
            let mut args = Vec::new();
            let takes_function = matches!(
                name,
                "find"
                    | "findIndex"
                    | "findLast"
                    | "findLastIndex"
                    | "forEach"
                    | "filter"
                    | "flatMap"
                    | "map"
                    | "every"
                    | "some"
                    | "reduce"
                    | "reduceRight"
            ) || (name.ends_with("ort") || name == "toSorted")
                && random(&mut seed) % 2 == 0;
            if takes_function {
                let sorts = name == "sort" || name == "toSorted";
                args.push(fs[random(&mut seed) as usize % if sorts { 2 } else { 6 }]);
            }
            if name != "sort" && name != "toSorted" {
                for _ in 0..random(&mut seed) % 4 {
                    let mut v = value(&mut vm, &mut seed, true);
                    if v.is_empty() {
                        v = Value::int(random(&mut seed) as i32 % 12 - 4);
                    }
                    args.push(v);
                }
            }
            let extra = random(&mut seed) % 3;
            let mut told = Vec::new();
            for long in [false, true] {
                let a = vm.new_array(list.clone());
                set_len(&mut vm, a, list.len() + extra as usize);
                if long {
                    vm.set_proto(a, Some(far)).unwrap();
                }
                assert_eq!(plain(&vm, a), !long);
                let r = run(&mut vm, a, name, &args);
                let r = match r {
                    Ok(v) if v == a.into() => "itself".into(),
                    r => outcome(&mut vm, r),
                };
                told.push((r, spell(&mut vm, a.into())));
            }
            let args = args
                .iter()
                .map(|&v| spell(&mut vm, v))
                .collect::<Vec<_>>()
                .join(", ");
            let list = vm.new_array(list);
            assert_eq!(
                told[0],
                told[1],
                "{name}({args}) on {}",
                spell(&mut vm, list.into())
            );
            vm.release(mark);
        }
    }
}
