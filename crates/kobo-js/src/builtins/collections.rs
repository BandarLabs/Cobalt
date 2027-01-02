//! `Map` and `Set`.
//!
//! Both are one table ([`MapData`]): entries in the order they were added and
//! a hash index over them. A key is brought into one form first, after which
//! nearly every comparison is one of two integers:
//!
//! * numbers that are whole become integers, minus zero becomes zero, and
//!   there is one not-a-number;
//! * a string of ordinary length is known by its atom. A string that has been
//!   a key before has its atom at hand, so looking it up does not read its
//!   characters again. Only adding an entry makes a new atom; asking for a
//!   string that never was a key finds that out from the table of names;
//! * long strings and big integers are compared by content, once their hashes
//!   have been found equal.
//!
//! Deleting leaves a gap, and gaps are squeezed out when they outnumber the
//! entries. Walks go by serial number instead of place, so none of this can
//! be noticed by an iterator or a `forEach` in progress.

use crate::atom::{sym, Atom, View};
use crate::data::{IterData, IterKind, Kind, MapData, MapPast, MapSlot};
use crate::heap::Heap;
use crate::shape::attr;
use crate::value::{Big, Obj, Res, Str, Value, V};
use crate::vm::{Call, IterRec, Vm};

/// Up to this many entries there is no index and a search is a walk.
const WALK: usize = 8;
/// Longer strings are not turned into atoms: names are never forgotten, and
/// text of this size is data rather than a name.
const LONG: usize = 64;

// ---- Keys ----

#[derive(Clone, Copy)]
enum Compare {
    /// Equal only when the same bits.
    Bits,
    Atom(Atom),
    Text(Str),
    Big(Big),
}
struct Key {
    value: Value,
    hash: u32,
    how: Compare,
}

#[inline(always)]
fn mix(n: u32) -> u32 {
    let h = n.wrapping_mul(0x9E37_79B1);
    h ^ (h >> 15)
}

fn hash_text(s: View<'_>) -> u32 {
    let mut h = s.len() as u32;
    let mut add = |n: u32| h = (h.rotate_left(5) ^ n).wrapping_mul(0x9E37_79B1);
    match s {
        View::Latin1(s) => {
            let mut parts = s.chunks_exact(4);
            for p in &mut parts {
                add(u32::from_le_bytes([p[0], p[1], p[2], p[3]]));
            }
            for &b in parts.remainder() {
                add(u32::from(b));
            }
        }
        View::Wide(s) => {
            let mut parts = s.chunks_exact(2);
            for p in &mut parts {
                add(u32::from(p[0]) | u32::from(p[1]) << 16);
            }
            for &u in parts.remainder() {
                add(u32::from(u));
            }
        }
    }
    mix(h)
}

/// The hash of a key in its one form. Strings are flat, and short ones have
/// their atom.
#[inline]
fn hash_of(heap: &Heap, v: Value) -> u32 {
    match v.unpack() {
        V::Int(n) => mix(n as u32),
        V::Object(o) => mix(o.0 ^ 0x5000_0000),
        V::String(s) => match heap.known_atom(s) {
            Some(a) if heap.str_len(s) <= LONG => mix(a.0 ^ 0x2000_0000),
            _ => hash_text(heap.peek(s)),
        },
        V::Symbol(a) => mix(a.0),
        V::Double(x) => {
            let bits = x.to_bits();
            mix(bits as u32 ^ ((bits >> 32) as u32).wrapping_mul(0x85EB_CA77))
        }
        V::BigInt(b) => {
            let n = heap.bigint(b);
            let bits = n.to_u64_wrapping();
            mix(bits as u32 ^ ((bits >> 32) as u32).rotate_left(7) ^ (n.bit_length() as u32) << 20)
        }
        V::Undefined => 1,
        V::Null => 2,
        V::Bool(b) => 3 + u32::from(b),
        V::Internal => 5,
    }
}

/// `CanonicalizeKeyedCollectionKey`: minus zero is zero. The other changes of
/// form cannot be seen by scripts.
#[inline]
fn canonical(v: Value) -> Value {
    if !v.is_double() {
        return v;
    }
    match v.as_num() {
        Some(0.0) => Value::ZERO,
        Some(x) if x.is_nan() => Value::NAN,
        Some(x) => Value::num(x),
        None => v,
    }
}

/// `None` when nothing could have been stored under this key, which only
/// happens when not `adding`.
#[inline]
fn make_key(heap: &mut Heap, v: Value, adding: bool) -> Option<Key> {
    let value = canonical(v);
    let mut how = Compare::Bits;
    if let Some(s) = value.as_string() {
        if heap.str_len(s) <= LONG {
            let atom = match heap.known_atom(s) {
                Some(a) => a,
                None => {
                    heap.flatten(s);
                    if !adding {
                        // Every short string in a table has an atom.
                        heap.atoms.find(heap.peek(s))?;
                    }
                    heap.str_atom(s)
                }
            };
            how = Compare::Atom(atom);
        } else {
            heap.flatten(s);
            how = Compare::Text(s);
        }
    } else if let Some(b) = value.as_bigint() {
        how = Compare::Big(b);
    }
    Some(Key {
        value,
        hash: hash_of(heap, value),
        how,
    })
}

#[inline]
fn same(heap: &Heap, entry: Value, key: &Key) -> bool {
    if entry == key.value {
        return true;
    }
    match key.how {
        Compare::Bits => false,
        Compare::Atom(a) => entry
            .as_string()
            .is_some_and(|s| heap.known_atom(s) == Some(a)),
        Compare::Text(s) => entry
            .as_string()
            .is_some_and(|t| heap.str_len(t) == heap.str_len(s) && heap.peek(t).same(heap.peek(s))),
        Compare::Big(b) => entry
            .as_bigint()
            .is_some_and(|x| heap.bigint(x) == heap.bigint(b)),
    }
}

// ---- The table ----

/// Where a walk over a table is.
#[derive(Clone, Copy, Default, Debug)]
pub struct Cursor {
    /// Serial number of the next entry to visit.
    pub serial: u64,
    /// Its place, if nothing has moved.
    pub hint: usize,
}

/// Size of an index with room for `n` entries and more to come.
fn index_size(n: usize) -> usize {
    (n * 2).next_power_of_two().max(16)
}

#[inline]
fn link(index: &mut [MapSlot], hash: u32, place: usize) {
    let mask = index.len() - 1;
    let mut at = hash as usize & mask;
    while index[at].at != 0 {
        at = (at + 1) & mask;
    }
    index[at] = MapSlot {
        hash,
        at: place as u32 + 1,
    };
}

impl MapData {
    #[inline]
    fn serial(&self, place: usize) -> u64 {
        match &self.past {
            None => place as u64,
            Some(p) if p.serials.is_empty() => p.base + place as u64,
            Some(p) => p.serials[place],
        }
    }
    /// The number the next entry gets.
    fn next(&self) -> u64 {
        let len = self.entries.len() as u64;
        self.past.as_ref().map_or(len, |p| p.next)
    }

    /// The place a walk goes on from: the first entry whose number is not
    /// below the one it wants.
    #[inline]
    fn place(&self, c: Cursor) -> usize {
        let len = self.entries.len();
        let (base, serials) = match &self.past {
            None => (0, &[][..]),
            Some(p) => (p.base, &p.serials[..]),
        };
        if serials.is_empty() {
            return c.serial.saturating_sub(base).min(len as u64) as usize;
        }
        let h = c.hint;
        if h <= len && (h == len || serials[h] >= c.serial) && (h == 0 || serials[h - 1] < c.serial)
        {
            return h;
        }
        serials.partition_point(|&s| s < c.serial)
    }

    /// The next entry of a walk, which moves past it.
    #[inline]
    pub(crate) fn step(&self, c: &mut Cursor) -> Option<(Value, Value)> {
        let mut at = self.place(*c).max(self.first as usize);
        while let Some(&entry) = self.entries.get(at) {
            if !entry.0.is_empty() {
                c.serial = self.serial(at) + 1;
                c.hint = at + 1;
                return Some(entry);
            }
            at += 1;
        }
        None
    }

    /// Forgets every entry. Walks in progress go on with what is added next.
    fn reset(&mut self) {
        let next = self.next();
        if self.entries.capacity() > 64 {
            self.entries = Vec::new();
        } else {
            self.entries.clear();
        }
        self.index = Box::default();
        self.live = 0;
        self.first = 0;
        if next > 0 {
            **self.past.get_or_insert_default() = MapPast {
                base: next,
                next,
                serials: Vec::new(),
            };
        }
    }

    fn add(&mut self, key: Value, v: Value) {
        self.entries.push((key, v));
        self.live += 1;
        if let Some(p) = &mut self.past {
            if !p.serials.is_empty() {
                p.serials.push(p.next);
            }
            p.next += 1;
        }
    }

    fn remove(&mut self, place: usize) {
        self.entries[place] = (Value::EMPTY, Value::UNDEFINED);
        self.live -= 1;
        if self.live == 0 {
            self.reset();
            return;
        }
        while self
            .entries
            .get(self.first as usize)
            .is_some_and(|e| e.0.is_empty())
        {
            self.first += 1;
        }
        let len = self.entries.len();
        if len >= 32 && self.live as usize * 2 < len {
            self.squeeze();
        }
    }

    /// Closes the gaps.
    fn squeeze(&mut self) {
        let (len, live, first) = (self.entries.len(), self.live as usize, self.first as usize);
        if live == len {
            return;
        }
        let next = self.next();
        let mut hashes = vec![0; if self.index.is_empty() { 0 } else { len }];
        for s in self.index.iter().filter(|s| s.at != 0) {
            hashes[s.at as usize - 1] = s.hash;
        }
        // When only the front is gone, as in a queue, numbers still follow
        // from places.
        let (base, numbered) = match &self.past {
            None => (0, false),
            Some(p) => (p.base, !p.serials.is_empty()),
        };
        let queue = !numbered && live == len - first;
        let mut serials = Vec::with_capacity(if queue { 0 } else { live });
        let mut to = 0;
        for from in first..len {
            if self.entries[from].0.is_empty() {
                continue;
            }
            if !queue {
                serials.push(self.serial(from));
            }
            if !hashes.is_empty() {
                hashes[to] = hashes[from];
            }
            self.entries[to] = self.entries[from];
            to += 1;
        }
        **self.past.get_or_insert_default() = MapPast {
            base: if queue { base + first as u64 } else { base },
            next,
            serials,
        };
        self.first = 0;
        self.entries.truncate(to);
        if self.entries.capacity() > to * 4 {
            self.entries.shrink_to(to * 2);
        }
        if to <= WALK {
            self.index = Box::default();
        } else if !hashes.is_empty() {
            let size = index_size(to);
            if size == self.index.len() {
                self.index.fill(MapSlot::default());
            } else {
                self.index = vec![MapSlot::default(); size].into();
            }
            for (place, &hash) in hashes[..to].iter().enumerate() {
                link(&mut self.index, hash, place);
            }
        }
    }

    /// The same entries in a table of their own.
    fn copy(&self) -> MapData {
        let mut m = MapData {
            entries: self.entries.clone(),
            index: self.index.clone(),
            live: self.live,
            first: self.first,
            ..MapData::default()
        };
        m.squeeze();
        m.past = None;
        m
    }
}

#[inline]
fn table(heap: &Heap, o: Obj) -> &MapData {
    match &heap.head(o).kind {
        Kind::Map(d) | Kind::Set(d) => d,
        _ => unreachable!("the caller has checked that this is a Map or a Set"),
    }
}
#[inline]
fn table_mut(heap: &mut Heap, o: Obj) -> &mut MapData {
    match &mut heap.obj_mut(o).kind {
        Kind::Map(d) | Kind::Set(d) => d,
        _ => unreachable!("the caller has checked that this is a Map or a Set"),
    }
}

#[inline]
fn find(heap: &Heap, o: Obj, key: &Key) -> Option<usize> {
    let d = table(heap, o);
    if d.index.is_empty() {
        return (d.first as usize..d.entries.len()).find(|&i| same(heap, d.entries[i].0, key));
    }
    let mask = d.index.len() - 1;
    let mut at = key.hash as usize & mask;
    loop {
        let slot = d.index[at];
        if slot.at == 0 {
            return None;
        }
        let place = slot.at as usize - 1;
        // A deleted entry's slot stays; its empty key equals no key.
        if slot.hash == key.hash && same(heap, d.entries[place].0, key) {
            return Some(place);
        }
        at = (at + 1) & mask;
    }
}

/// Adds an entry for a key known not to be there.
fn append(vm: &mut Vm, o: Obj, key: &Key, v: Value) -> Res<()> {
    let d = table(&vm.heap, o);
    let len = d.entries.len();
    if len == d.entries.capacity() {
        // Pages make sets and maps by the thousand with a single entry.
        let more = if len == 0 { 1 } else { len.max(3) };
        if more >= 1 << 16 {
            // Asking for memory may collect, and the caller may hold these
            // in nothing but its own variables.
            vm.root(o.into());
            vm.root(key.value);
            vm.root(v);
            vm.reserve(more.saturating_mul(32))?;
        }
        table_mut(&mut vm.heap, o).entries.reserve_exact(more);
        vm.heap.note(more * 16);
    }
    let d = table_mut(&mut vm.heap, o);
    d.add(key.value, v);
    let slots = d.index.len();
    if slots == 0 {
        if len >= WALK {
            let mut index = vec![MapSlot::default(); index_size(len + 1)];
            let d = table(&vm.heap, o);
            for (place, e) in d
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| !e.0.is_empty())
            {
                link(&mut index, hash_of(&vm.heap, e.0), place);
            }
            vm.heap.note(index.len() * 8);
            table_mut(&mut vm.heap, o).index = index.into();
        }
    } else if (len + 1) * 4 > slots * 3 {
        let mut index = vec![MapSlot::default(); index_size(len + 1)];
        for s in d.index.iter().filter(|s| s.at != 0) {
            let place = s.at as usize - 1;
            if !d.entries[place].0.is_empty() {
                link(&mut index, s.hash, place);
            }
        }
        link(&mut index, key.hash, len);
        let bytes = index.len() * 8;
        d.index = index.into();
        vm.heap.note(bytes);
    } else {
        link(&mut d.index, key.hash, len);
    }
    Ok(())
}

// ---- For the rest of the engine ----
//
// `o` is a `Map` or a `Set` in all of these. None of them runs a script.

pub fn map_get(vm: &mut Vm, o: Obj, k: Value) -> Option<Value> {
    let key = make_key(&mut vm.heap, k, false)?;
    let place = find(&vm.heap, o, &key)?;
    Some(table(&vm.heap, o).entries[place].1)
}
pub fn map_has(vm: &mut Vm, o: Obj, k: Value) -> bool {
    make_key(&mut vm.heap, k, false).is_some_and(|key| find(&vm.heap, o, &key).is_some())
}
/// Fails only when the script is out of memory.
pub fn map_set(vm: &mut Vm, o: Obj, k: Value, v: Value) -> Res<()> {
    let Some(key) = make_key(&mut vm.heap, k, true) else {
        return Ok(());
    };
    if let Some(place) = find(&vm.heap, o, &key) {
        table_mut(&mut vm.heap, o).entries[place].1 = v;
        return Ok(());
    }
    append(vm, o, &key, v)
}
/// Whether the key was there.
pub fn map_delete(vm: &mut Vm, o: Obj, k: Value) -> bool {
    let Some(key) = make_key(&mut vm.heap, k, false) else {
        return false;
    };
    let Some(place) = find(&vm.heap, o, &key) else {
        return false;
    };
    table_mut(&mut vm.heap, o).remove(place);
    true
}
pub fn map_size(vm: &Vm, o: Obj) -> usize {
    table(&vm.heap, o).live as usize
}
pub fn map_clear(vm: &mut Vm, o: Obj) {
    table_mut(&mut vm.heap, o).reset();
}
/// The next entry of a walk that starts with `Cursor::default()`. The table
/// may change in any way between two steps.
pub fn map_step(vm: &Vm, o: Obj, c: &mut Cursor) -> Option<(Value, Value)> {
    table(&vm.heap, o).step(c)
}
pub fn new_map(vm: &mut Vm) -> Obj {
    vm.new_with(vm.intr.map_proto, Kind::Map(Box::default()))
}
pub fn new_set(vm: &mut Vm) -> Obj {
    vm.new_with(vm.intr.set_proto, Kind::Set(Box::default()))
}

/// Appends to an array only the engine has seen so far.
pub(crate) fn push(vm: &mut Vm, array: Obj, v: Value) {
    vm.heap.push_elem(array, v);
    let len = vm.heap.obj(array).elems().len() as u32;
    if let Kind::Array(n) = &mut vm.heap.obj_mut(array).kind {
        *n = len;
    }
}

/// Calls `each` for every value of an iterable, closing the iterator when it
/// fails, as [`Vm::iterate`] does, but without an iterator object for an
/// ordinary array.
pub(crate) fn each_item(
    vm: &mut Vm,
    v: Value,
    mut each: impl FnMut(&mut Vm, Value) -> Res<()>,
) -> Res<()> {
    let array = match v.as_object() {
        Some(o) if vm.iterates_plainly(o) => o,
        _ => return vm.iterate(v, each),
    };
    let mut i = 0;
    loop {
        let o = vm.heap.obj(array);
        let Kind::Array(len) = o.kind else {
            return Ok(());
        };
        if i >= len {
            return Ok(());
        }
        let item = o.elems().get(i as usize).copied().unwrap_or(Value::EMPTY);
        let mark = vm.mark();
        vm.tick()?;
        let item = if item.is_empty() {
            vm.get_index(array, f64::from(i))?
        } else {
            vm.root(item)
        };
        if let Err(t) = each(vm, item) {
            // Scripts can give the prototype of iterators a `return`.
            let iter = super::array::new_array_iterator(vm, v, IterKind::ArrayValues);
            return vm.iter_close(
                &IterRec {
                    iter,
                    next: Value::UNDEFINED,
                },
                Err(t),
            );
        }
        vm.release(mark);
        i += 1;
    }
}

/// `AddEntriesFromIterable`, and the same for sets when not `pairs`: `adder`
/// has been looked up and is a function.
pub(crate) fn fill(
    vm: &mut Vm,
    target: Value,
    iterable: Value,
    adder: Value,
    pairs: bool,
) -> Res<()> {
    let quick = target.as_object().filter(|&o| match vm.heap.obj(o).kind {
        Kind::Map(_) => adder == vm.intr.map_set.into(),
        Kind::Set(_) => adder == vm.intr.set_add.into(),
        _ => false,
    });
    if let (Some(to), Some(from)) = (quick, iterable.as_object()) {
        if to != from && table(&vm.heap, to).entries.is_empty() && walks_plainly(vm, from, pairs) {
            let copy = copy_table(vm, from)?;
            *table_mut(&mut vm.heap, to) = copy;
            return Ok(());
        }
    }
    each_item(vm, iterable, |vm, item| {
        if !pairs {
            return match quick {
                Some(o) => map_set(vm, o, item, Value::UNDEFINED),
                None => vm.call(adder, target, &[item]).map(|_| ()),
            };
        }
        let (k, v) = entry_of(vm, item)?;
        match quick {
            Some(o) => map_set(vm, o, k, v),
            None => vm.call(adder, target, &[k, v]).map(|_| ()),
        }
    })
}

/// The first two elements of what an iterator of entries gave.
fn entry_of(vm: &mut Vm, item: Value) -> Res<(Value, Value)> {
    let Some(o) = item.as_object() else {
        let t = vm.show(item);
        return Err(vm.type_error(&format!("Iterator value {t} is not an entry object")));
    };
    let ob = vm.heap.obj(o);
    if let (Kind::Array(_), [k, v, ..]) = (&ob.kind, ob.elems()) {
        if !k.is_empty() && !v.is_empty() {
            return Ok((*k, *v));
        }
    }
    let k = vm.get(o, Atom::from_index(0))?;
    vm.root(k);
    let v = vm.get(o, Atom::from_index(1))?;
    Ok((k, v))
}

fn copy_table(vm: &mut Vm, o: Obj) -> Res<MapData> {
    let d = table(&vm.heap, o);
    let bytes = d.entries.len() * 16 + d.index.len() * 8;
    vm.reserve(bytes)?;
    vm.heap.note(bytes);
    Ok(table(&vm.heap, o).copy())
}

/// Whether iterating this `Map` (with `pairs`) or `Set` gives just what is in
/// it, because no script has changed how.
fn walks_plainly(vm: &mut Vm, o: Obj, pairs: bool) -> bool {
    let ob = vm.heap.obj(o);
    let shape = ob.shape;
    let (proto, iter_proto, values, next) = match (&ob.kind, pairs) {
        (Kind::Map(_), true) => {
            let i = &vm.intr;
            (
                i.map_proto,
                i.map_iterator_proto,
                i.map_entries,
                i.map_iterator_next,
            )
        }
        (Kind::Set(_), false) => {
            let i = &vm.intr;
            (
                i.set_proto,
                i.set_iterator_proto,
                i.set_values,
                i.set_iterator_next,
            )
        }
        _ => return false,
    };
    vm.heap.shapes.proto(shape) == proto
        && vm.heap.shapes.find(shape, sym::ITERATOR).is_none()
        && vm.own_data(proto, sym::ITERATOR) == Some(values.into())
        && vm.own_data(iter_proto, Atom::NEXT) == Some(next.into())
}

// ---- Iterators ----

/// What `keys()`, `values()` and `entries()` give for a `Map` or a `Set`.
pub fn new_iterator(vm: &mut Vm, target: Obj, kind: IterKind) -> Value {
    let proto = match kind {
        IterKind::MapKeys | IterKind::MapValues | IterKind::MapEntries => {
            vm.intr.map_iterator_proto
        }
        _ => vm.intr.set_iterator_proto,
    };
    let data = IterData {
        kind,
        target: target.into(),
        at: 0,
        extra: [Value::ZERO, Value::UNDEFINED, Value::UNDEFINED],
    };
    vm.new_with(proto, Kind::Iter(Box::new(data))).into()
}

/// The next value of a `Map` or `Set` iterator, `Some(None)` at its end.
/// `None` when the object is something else.
pub(crate) fn fast_next(vm: &mut Vm, iter: Obj) -> Option<Option<Value>> {
    let Kind::Iter(d) = &vm.heap.head(iter).kind else {
        return None;
    };
    let kind = d.kind;
    if !matches!(
        kind,
        IterKind::MapKeys
            | IterKind::MapValues
            | IterKind::MapEntries
            | IterKind::SetValues
            | IterKind::SetEntries
    ) {
        return None;
    }
    let Some(target) = d.target.as_object() else {
        return Some(None);
    };
    let mut c = Cursor {
        serial: d.at,
        hint: d.extra[0].as_index().unwrap_or(0) as usize,
    };
    let found = map_step(vm, target, &mut c);
    let Kind::Iter(d) = &mut vm.heap.obj_mut(iter).kind else {
        return None;
    };
    let Some((k, v)) = found else {
        // Once finished it stays so, even when entries are added.
        d.target = Value::UNDEFINED;
        return Some(None);
    };
    d.at = c.serial;
    d.extra[0] = Value::from_usize(c.hint);
    Some(Some(match kind {
        IterKind::MapKeys | IterKind::SetValues => k,
        IterKind::MapValues => v,
        IterKind::MapEntries => vm.new_array(vec![k, v]).into(),
        _ => vm.new_array(vec![k, k]).into(),
    }))
}

fn iterator_next(vm: &mut Vm, c: &Call) -> Res<Value> {
    let of_set = c.data == 1;
    if let Some(o) = c.this.as_object() {
        let fits = match &vm.heap.head(o).kind {
            Kind::Iter(d) => match d.kind {
                IterKind::MapKeys | IterKind::MapValues | IterKind::MapEntries => !of_set,
                IterKind::SetValues | IterKind::SetEntries => of_set,
                _ => false,
            },
            _ => false,
        };
        if fits {
            let next = fast_next(vm, o).flatten();
            return Ok(vm.iter_result(next.unwrap_or_default(), next.is_none()));
        }
    }
    let what = if of_set { "Set" } else { "Map" };
    Err(vm.type_error(&format!(
        "next called on something that is not a {what} iterator"
    )))
}

// ---- Map ----

#[cold]
fn wrong_this(vm: &mut Vm, what: &str, v: Value) -> crate::value::Throw {
    let t = vm.show(v);
    vm.type_error(&format!("This method needs a {what}, not {t}"))
}
#[inline]
fn this_map(vm: &mut Vm, c: &Call) -> Res<Obj> {
    if let Some(o) = c.this.as_object() {
        if matches!(vm.heap.obj(o).kind, Kind::Map(_)) {
            return Ok(o);
        }
    }
    Err(wrong_this(vm, "Map", c.this))
}
#[inline]
fn this_set(vm: &mut Vm, c: &Call) -> Res<Obj> {
    if let Some(o) = c.this.as_object() {
        if matches!(vm.heap.obj(o).kind, Kind::Set(_)) {
            return Ok(o);
        }
    }
    Err(wrong_this(vm, "Set", c.this))
}

/// The part all four collection constructors share: finds the method that
/// adds things and hands it everything in the iterable.
pub(crate) fn construct_from(vm: &mut Vm, o: Obj, iterable: Value, pairs: bool) -> Res<Value> {
    if !iterable.is_nullish() {
        let name = if pairs { Atom::SET } else { Atom::ADD };
        let adder = vm.get(o, name)?;
        if !vm.is_callable(adder) {
            let name = vm.heap.atoms.text(name);
            return Err(vm.type_error(&format!("{name} is not a function")));
        }
        vm.root(adder);
        fill(vm, o.into(), iterable, adder, pairs)?;
    }
    Ok(o.into())
}

fn map_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Map requires 'new'"));
    }
    let proto = vm.proto_from(c.new_target, |i| i.map_proto)?;
    let o = vm.new_with(proto, Kind::Map(Box::default()));
    let iterable = c.arg(vm, 0);
    construct_from(vm, o, iterable, true)
}
fn set_constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Set requires 'new'"));
    }
    let proto = vm.proto_from(c.new_target, |i| i.set_proto)?;
    let o = vm.new_with(proto, Kind::Set(Box::default()));
    let iterable = c.arg(vm, 0);
    construct_from(vm, o, iterable, false)
}

fn map_group_by(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (items, callback) = (c.arg(vm, 0), c.arg(vm, 1));
    if items.is_nullish() {
        return Err(vm.type_error("Map.groupBy needs something iterable"));
    }
    vm.callable(callback)?;
    let groups = new_map(vm);
    let mut k = 0.0;
    each_item(vm, items, |vm, item| {
        let key = vm.call(callback, Value::UNDEFINED, &[item, Value::num(k)])?;
        k += 1.0;
        if let Some(group) = map_get(vm, groups, key).and_then(Value::as_object) {
            push(vm, group, item);
            return Ok(());
        }
        let group = vm.new_array(vec![item]);
        map_set(vm, groups, key, group.into())
    })?;
    Ok(groups.into())
}

fn map_proto_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let k = c.arg(vm, 0);
    Ok(map_get(vm, o, k).unwrap_or_default())
}
fn map_proto_set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let (k, v) = (c.arg(vm, 0), c.arg(vm, 1));
    map_set(vm, o, k, v)?;
    Ok(c.this)
}
fn map_proto_has(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let k = c.arg(vm, 0);
    Ok(map_has(vm, o, k).into())
}
fn map_proto_delete(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let k = c.arg(vm, 0);
    Ok(map_delete(vm, o, k).into())
}
fn map_proto_clear(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    map_clear(vm, o);
    Ok(Value::UNDEFINED)
}
fn map_proto_size(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    Ok(Value::from_usize(map_size(vm, o)))
}
fn map_get_or_insert(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let (k, v) = (c.arg(vm, 0), c.arg(vm, 1));
    let Some(key) = make_key(&mut vm.heap, k, true) else {
        return Ok(v);
    };
    if let Some(place) = find(&vm.heap, o, &key) {
        return Ok(table(&vm.heap, o).entries[place].1);
    }
    append(vm, o, &key, v)?;
    Ok(v)
}
fn map_get_or_insert_computed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let (k, callback) = (c.arg(vm, 0), c.arg(vm, 1));
    vm.callable(callback)?;
    let k = canonical(k);
    if let Some(v) = map_get(vm, o, k) {
        return Ok(v);
    }
    let v = vm.call(callback, Value::UNDEFINED, &[k])?;
    // The function may have added the key itself; its answer wins.
    map_set(vm, o, k, v)?;
    Ok(v)
}

fn map_iterate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_map(vm, c)?;
    let kind = match c.data {
        0 => IterKind::MapKeys,
        1 => IterKind::MapValues,
        _ => IterKind::MapEntries,
    };
    Ok(new_iterator(vm, o, kind))
}
fn set_iterate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let kind = if c.data == 1 {
        IterKind::SetValues
    } else {
        IterKind::SetEntries
    };
    Ok(new_iterator(vm, o, kind))
}

fn for_each(vm: &mut Vm, c: &Call) -> Res<Value> {
    let of_set = c.data == 1;
    let o = if of_set {
        this_set(vm, c)?
    } else {
        this_map(vm, c)?
    };
    let (callback, this) = (c.arg(vm, 0), c.arg(vm, 1));
    vm.callable(callback)?;
    if let Some(t) = super::round::start_map(vm, c, of_set, o) {
        return Err(t);
    }
    let mut at = Cursor::default();
    let mark = vm.mark();
    while let Some((k, v)) = map_step(vm, o, &mut at) {
        vm.call(callback, this, &[if of_set { k } else { v }, k, c.this])?;
        vm.release(mark);
    }
    Ok(Value::UNDEFINED)
}

// ---- Set ----

fn set_proto_add(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let k = c.arg(vm, 0);
    map_set(vm, o, k, Value::UNDEFINED)?;
    Ok(c.this)
}
fn set_proto_has(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let k = c.arg(vm, 0);
    Ok(map_has(vm, o, k).into())
}
fn set_proto_delete(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let k = c.arg(vm, 0);
    Ok(map_delete(vm, o, k).into())
}
fn set_proto_clear(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    map_clear(vm, o);
    Ok(Value::UNDEFINED)
}
fn set_proto_size(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    Ok(Value::from_usize(map_size(vm, o)))
}

/// A Set Record: what the methods that combine two sets know of the other.
struct Other {
    obj: Value,
    /// Whole, not negative, perhaps infinite.
    size: f64,
    has: Value,
    keys: Value,
    /// A `Set` whose `has` is the library's, so that asking the table itself
    /// makes no difference anyone could see.
    direct: Option<Obj>,
}

/// `GetSetRecord`
fn other_set(vm: &mut Vm, v: Value) -> Res<Other> {
    let Some(o) = v.as_object() else {
        let t = vm.show(v);
        return Err(vm.type_error(&format!("{t} is not an object with the methods of a set")));
    };
    let raw = vm.get(o, Atom::SIZE)?;
    let size = vm.to_number(raw)?;
    if size.is_nan() {
        return Err(vm.type_error("The size of the other set is not a number"));
    }
    let size = size.trunc() + 0.0;
    if size < 0.0 {
        return Err(vm.range_error("The size of the other set is negative"));
    }
    let has = vm.get(o, Atom::HAS)?;
    if !vm.is_callable(has) {
        return Err(vm.type_error("The has property of the other set is not a function"));
    }
    vm.root(has);
    let keys = vm.get(o, Atom::KEYS)?;
    if !vm.is_callable(keys) {
        return Err(vm.type_error("The keys property of the other set is not a function"));
    }
    vm.root(keys);
    let is_set = matches!(vm.heap.obj(o).kind, Kind::Set(_));
    let direct = (is_set && has == vm.intr.set_has.into()).then_some(o);
    Ok(Other {
        obj: v,
        size,
        has,
        keys,
        direct,
    })
}

/// The keys of the other set, one by one.
enum Walk {
    Direct(Obj, Cursor),
    Iter(IterRec),
}

impl Other {
    fn has(&self, vm: &mut Vm, v: Value) -> Res<bool> {
        if let Some(o) = self.direct {
            vm.tick()?;
            return Ok(map_has(vm, o, v));
        }
        let mark = vm.mark();
        let r = vm.call(self.has, self.obj, &[v])?;
        let r = vm.truthy(r);
        vm.release(mark);
        Ok(r)
    }
    fn walk(&self, vm: &mut Vm) -> Res<Walk> {
        if let Some(o) = self.obj.as_object() {
            let i = &vm.intr;
            let (proto, next) = (i.set_iterator_proto, i.set_iterator_next);
            if matches!(vm.heap.obj(o).kind, Kind::Set(_))
                && self.keys == vm.intr.set_values.into()
                && vm.own_data(proto, Atom::NEXT) == Some(next.into())
            {
                return Ok(Walk::Direct(o, Cursor::default()));
            }
        }
        Ok(Walk::Iter(vm.iter_from_method(self.obj, self.keys)?))
    }
}
impl Walk {
    fn next(&mut self, vm: &mut Vm) -> Res<Option<Value>> {
        match self {
            Walk::Direct(o, at) => {
                vm.tick()?;
                Ok(map_step(vm, *o, at).map(|e| e.0))
            }
            Walk::Iter(r) => {
                let r = *r;
                vm.iter_step(&r)
            }
        }
    }
    /// Leaves early with an answer.
    fn close(self, vm: &mut Vm, answer: bool) -> Res<Value> {
        let r = match self {
            Walk::Iter(r) => r,
            // Scripts can give the prototype of iterators a `return`.
            Walk::Direct(o, _) => IterRec {
                iter: new_iterator(vm, o, IterKind::SetValues),
                next: Value::UNDEFINED,
            },
        };
        vm.iter_close(&r, Ok(answer.into()))
    }
}

fn set_with(vm: &mut Vm, data: MapData) -> Obj {
    let proto = vm.intr.set_proto;
    vm.new_with(proto, Kind::Set(Box::new(data)))
}

fn set_union(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let v = c.arg(vm, 0);
    let other = other_set(vm, v)?;
    let mut walk = other.walk(vm)?;
    let data = copy_table(vm, o)?;
    let result = set_with(vm, data);
    let mark = vm.mark();
    while let Some(v) = walk.next(vm)? {
        map_set(vm, result, v, Value::UNDEFINED)?;
        vm.release(mark);
    }
    Ok(result.into())
}

fn set_intersection(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let v = c.arg(vm, 0);
    let other = other_set(vm, v)?;
    let result = new_set(vm);
    if map_size(vm, o) as f64 <= other.size {
        let mut at = Cursor::default();
        while let Some((k, _)) = map_step(vm, o, &mut at) {
            let mark = vm.mark();
            vm.root(k);
            if other.has(vm, k)? {
                map_set(vm, result, k, Value::UNDEFINED)?;
            }
            vm.release(mark);
        }
    } else {
        let mut walk = other.walk(vm)?;
        let mark = vm.mark();
        while let Some(v) = walk.next(vm)? {
            if map_has(vm, o, v) {
                map_set(vm, result, v, Value::UNDEFINED)?;
            }
            vm.release(mark);
        }
    }
    Ok(result.into())
}

fn set_difference(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let v = c.arg(vm, 0);
    let other = other_set(vm, v)?;
    if map_size(vm, o) as f64 <= other.size {
        let data = copy_table(vm, o)?;
        let result = set_with(vm, data);
        // The copy decides what is asked for: `has` may change the set.
        let mut at = Cursor::default();
        while let Some((k, _)) = map_step(vm, result, &mut at) {
            let mark = vm.mark();
            vm.root(k);
            if other.has(vm, k)? {
                map_delete(vm, result, k);
            }
            vm.release(mark);
        }
        return Ok(result.into());
    }
    // Copied before the other set's `keys` runs, as the language has it.
    let data = copy_table(vm, o)?;
    let result = set_with(vm, data);
    let mut walk = other.walk(vm)?;
    let mark = vm.mark();
    while let Some(v) = walk.next(vm)? {
        map_delete(vm, result, v);
        vm.release(mark);
    }
    Ok(result.into())
}

fn set_symmetric_difference(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let v = c.arg(vm, 0);
    let other = other_set(vm, v)?;
    let mut walk = other.walk(vm)?;
    let data = copy_table(vm, o)?;
    let result = set_with(vm, data);
    let mark = vm.mark();
    while let Some(v) = walk.next(vm)? {
        // This set is asked as it is now: `next` may have changed it.
        if map_has(vm, o, v) {
            map_delete(vm, result, v);
        } else {
            map_set(vm, result, v, Value::UNDEFINED)?;
        }
        vm.release(mark);
    }
    Ok(result.into())
}

fn set_is_subset(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let v = c.arg(vm, 0);
    let other = other_set(vm, v)?;
    if map_size(vm, o) as f64 > other.size {
        return Ok(Value::FALSE);
    }
    let mut at = Cursor::default();
    while let Some((k, _)) = map_step(vm, o, &mut at) {
        if !other.has(vm, k)? {
            return Ok(Value::FALSE);
        }
    }
    Ok(Value::TRUE)
}

fn set_is_superset(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let v = c.arg(vm, 0);
    let other = other_set(vm, v)?;
    if (map_size(vm, o) as f64) < other.size {
        return Ok(Value::FALSE);
    }
    let mut walk = other.walk(vm)?;
    let mark = vm.mark();
    while let Some(v) = walk.next(vm)? {
        if !map_has(vm, o, v) {
            return walk.close(vm, false);
        }
        vm.release(mark);
    }
    Ok(Value::TRUE)
}

fn set_is_disjoint(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_set(vm, c)?;
    let v = c.arg(vm, 0);
    let other = other_set(vm, v)?;
    if map_size(vm, o) as f64 <= other.size {
        let mut at = Cursor::default();
        while let Some((k, _)) = map_step(vm, o, &mut at) {
            if other.has(vm, k)? {
                return Ok(Value::FALSE);
            }
        }
        return Ok(Value::TRUE);
    }
    let mut walk = other.walk(vm)?;
    let mark = vm.mark();
    while let Some(v) = walk.next(vm)? {
        if map_has(vm, o, v) {
            return walk.close(vm, false);
        }
        vm.release(mark);
    }
    Ok(Value::TRUE)
}

/// `get [Symbol.species]`
pub(crate) fn species_getter(_: &mut Vm, c: &Call) -> Res<Value> {
    Ok(c.this)
}

pub(crate) fn init(vm: &mut Vm) {
    let object_proto = vm.intr.object_proto;

    let proto = vm.new_with(object_proto, Kind::PLAIN);
    vm.intr.map_proto = proto;
    let ctor = vm.def_class("Map", 0, map_constructor, proto);
    vm.intr.map = ctor;
    vm.def_getter(ctor, sym::SPECIES, species_getter);
    vm.def_fn(ctor, "groupBy", 2, map_group_by);
    vm.def_fn(proto, "get", 1, map_proto_get);
    vm.intr.map_set = vm.def_fn(proto, "set", 2, map_proto_set);
    vm.def_fn(proto, "has", 1, map_proto_has);
    vm.def_fn(proto, "delete", 1, map_proto_delete);
    vm.def_fn(proto, "clear", 0, map_proto_clear);
    let entries = vm.def_fn_data(proto, "entries", 0, map_iterate, 2);
    vm.intr.map_entries = entries;
    vm.def_fn_data(proto, "forEach", 1, for_each, 0);
    vm.def_fn_data(proto, "keys", 0, map_iterate, 0);
    vm.def_getter(proto, Atom::SIZE, map_proto_size);
    vm.def_fn_data(proto, "values", 0, map_iterate, 1);
    vm.def_fn(proto, "getOrInsert", 2, map_get_or_insert);
    vm.def_fn(proto, "getOrInsertComputed", 2, map_get_or_insert_computed);
    vm.def_tag(proto, "Map");
    vm.put_new(proto, sym::ITERATOR, entries.into(), attr::HIDDEN);

    let proto = vm.new_with(object_proto, Kind::PLAIN);
    vm.intr.set_proto = proto;
    let ctor = vm.def_class("Set", 0, set_constructor, proto);
    vm.intr.set = ctor;
    vm.def_getter(ctor, sym::SPECIES, species_getter);
    vm.intr.set_has = vm.def_fn(proto, "has", 1, set_proto_has);
    vm.intr.set_add = vm.def_fn(proto, "add", 1, set_proto_add);
    vm.def_fn(proto, "delete", 1, set_proto_delete);
    vm.def_fn(proto, "clear", 0, set_proto_clear);
    vm.def_fn_data(proto, "entries", 0, set_iterate, 2);
    vm.def_fn_data(proto, "forEach", 1, for_each, 1);
    vm.def_getter(proto, Atom::SIZE, set_proto_size);
    let values = vm.def_fn_data(proto, "values", 0, set_iterate, 1);
    vm.intr.set_values = values;
    vm.put_new(proto, Atom::KEYS, values.into(), attr::HIDDEN);
    vm.def_fn(proto, "union", 1, set_union);
    vm.def_fn(proto, "intersection", 1, set_intersection);
    vm.def_fn(proto, "difference", 1, set_difference);
    vm.def_fn(proto, "symmetricDifference", 1, set_symmetric_difference);
    vm.def_fn(proto, "isSubsetOf", 1, set_is_subset);
    vm.def_fn(proto, "isSupersetOf", 1, set_is_superset);
    vm.def_fn(proto, "isDisjointFrom", 1, set_is_disjoint);
    vm.def_tag(proto, "Set");
    vm.put_new(proto, sym::ITERATOR, values.into(), attr::HIDDEN);

    let iterator_proto = vm.intr.iterator_proto;
    let proto = vm.new_with(iterator_proto, Kind::PLAIN);
    vm.intr.map_iterator_proto = proto;
    vm.intr.map_iterator_next = vm.def_fn_data(proto, "next", 0, iterator_next, 0);
    vm.def_tag(proto, "Map Iterator");

    let proto = vm.new_with(iterator_proto, Kind::PLAIN);
    vm.intr.set_iterator_proto = proto;
    vm.intr.set_iterator_next = vm.def_fn_data(proto, "next", 0, iterator_next, 1);
    vm.def_tag(proto, "Set Iterator");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table with the integers `0..n`, without a heap behind it.
    fn table_of(n: i32) -> MapData {
        let mut d = MapData::default();
        for i in 0..n {
            add(&mut d, i);
        }
        d
    }
    fn add(d: &mut MapData, i: i32) {
        d.add(Value::int(i), Value::UNDEFINED);
    }
    fn delete(d: &mut MapData, i: i32) {
        let place = d
            .entries
            .iter()
            .position(|e| e.0 == Value::int(i))
            .expect("it is there");
        d.remove(place);
    }
    fn rest(d: &MapData, c: &mut Cursor) -> Vec<i32> {
        std::iter::from_fn(|| d.step(c))
            .filter_map(|e| e.0.as_int())
            .collect()
    }

    #[test]
    fn a_walk_goes_on_where_it_was_when_the_table_is_squeezed() {
        let mut d = table_of(100);
        let mut c = Cursor::default();
        for _ in 0..50 {
            d.step(&mut c);
        }
        for i in (0..100).filter(|i| i % 4 != 0) {
            delete(&mut d, i);
        }
        assert!(d.entries.len() < 60, "the gaps were closed");
        add(&mut d, 100);
        let expected: Vec<i32> = (50..=100).filter(|i| i % 4 == 0).collect();
        assert_eq!(rest(&d, &mut c), expected);
    }

    #[test]
    fn a_walk_sees_what_is_added_after_the_table_was_emptied() {
        let mut d = table_of(10);
        let mut c = Cursor::default();
        d.step(&mut c);
        d.reset();
        add(&mut d, 7);
        add(&mut d, 8);
        assert_eq!(rest(&d, &mut c), [7, 8]);
    }

    #[test]
    fn a_queue_never_needs_serial_numbers_written_down() {
        let mut d = table_of(40);
        let mut c = Cursor::default();
        for _ in 0..35 {
            d.step(&mut c);
        }
        for i in 0..1000 {
            add(&mut d, 40 + i);
            delete(&mut d, i);
        }
        assert!(d.past.as_ref().is_some_and(|p| p.serials.is_empty()));
        assert!(d.entries.len() < 100);
        assert_eq!(rest(&d, &mut c), (1000..1040).collect::<Vec<_>>());
    }

    #[test]
    fn a_copy_holds_the_same_entries_without_gaps() {
        let mut d = table_of(20);
        delete(&mut d, 3);
        delete(&mut d, 0);
        let copy = d.copy();
        assert_eq!(copy.entries.len(), 18);
        assert_eq!(
            rest(&copy, &mut Cursor::default()),
            rest(&d, &mut Cursor::default())
        );
    }

    #[test]
    fn a_difference_is_taken_from_the_set_as_it_was() {
        let text = "
            const set = new Set([1, 2, 3]), asked = [];
            const other = {
                size: 9,
                has(v) { asked.push(v); set.clear(); set.add(8); return v === 2 },
                keys() {},
            };
            [...set.difference(other), 'asked', ...asked, 'left', ...set].join()";
        let mut vm = Vm::new(crate::Limits::default());
        let got = vm.eval_script(text, "test").ok();
        let got = got.map(|v| vm.describe(v));
        assert_eq!(got.as_deref(), Some("1,3,asked,1,2,3,left,8"));
    }
}
