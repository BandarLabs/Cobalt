//! The heap: tables of objects, strings, scopes and big integers, and the
//! collector that empties unused places in them.
//!
//! A reference is a place in a table, never an address. That costs a bounds
//! check here and there, and buys two things: references are four bytes on
//! every machine, and a mistake in the engine can at worst confuse one of the
//! script's objects with another. It can not reach memory that is not the
//! script's.

use crate::atom::{Atom, Atoms, View};
use crate::bigint::BigInt;
use crate::data::{Kind, Sparse, Trace, WeakKey};
use crate::realm::RealmId;
use crate::shape::{QuickMap, ShapeId, Shapes};
use crate::value::{Big, Env, Obj, Str, Value, V};

/// Property values kept inside the object itself; the rest go to `over`.
pub const INLINE: usize = 4;

pub mod flag {
    pub const NOT_EXTENSIBLE: u16 = 1;
    /// Can be called.
    pub const CALLABLE: u16 = 2;
    /// Can be used with `new`.
    pub const CONSTRUCTOR: u16 = 4;
    /// Some object's prototype. Changes to its keys raise the epoch.
    pub const PROTOTYPE: u16 = 8;
    /// Reading or writing by key may do more than look at shape and elements.
    pub const EXOTIC: u16 = 16;
    /// A function whose `length`, `name` and `prototype` are not written yet.
    pub const LAZY: u16 = 32;
    /// The array's `length` cannot be changed.
    pub const FIXED_LENGTH: u16 = 64;
    /// The dense elements cannot be deleted or reconfigured.
    pub const SEALED_ELEMS: u16 = 128;
    /// Nor written.
    pub const FROZEN_ELEMS: u16 = 256;
    /// Pretends to be undefined, as `document.all` does.
    pub const MASQUERADES: u16 = 512;
    /// Something of the class kind: calling without `new` throws.
    pub const CLASS: u16 = 1024;
    /// The prototype cannot be changed.
    pub const FIXED_PROTO: u16 = 2048;
    /// A list without named properties whose elements, up to [`super::INLINE`]
    /// of them, are in the object itself. Their count is in the three bits
    /// below this one.
    pub const INSIDE: u16 = 1 << 15;
}
const COUNT: u32 = 12;
const ONE: u16 = 1 << COUNT;

/// Sixty-four bytes: what most accesses need sits side by side, and finding
/// an object by its number takes a shift.
#[repr(C)]
pub struct Object {
    pub shape: ShapeId,
    pub flags: u16,
    /// The realm it was made in.
    pub realm: RealmId,
    inline: [Value; INLINE],
    rest: Option<Box<Rest>>,
    pub kind: Kind,
}

/// What only some objects have. An object without it reads as if everything
/// in it were empty, and gets it when something is to be written.
#[derive(Default)]
pub struct Rest {
    over: Vec<Value>,
    /// Index properties from 0 without gaps in the table (holes are
    /// [`Value::EMPTY`]), all plain writable values, unless the flags above
    /// say otherwise. They are reached through [`Object::elems`], as a short
    /// list has them elsewhere.
    elems: Vec<Value>,
    /// When present, holds every index property and `elems` is empty.
    pub sparse: Option<Box<Sparse>>,
}
static NO_REST: Rest = Rest {
    over: Vec::new(),
    elems: Vec::new(),
    sparse: None,
};
impl std::ops::Deref for Object {
    type Target = Rest;
    #[inline(always)]
    fn deref(&self) -> &Rest {
        match &self.rest {
            Some(rest) => rest,
            None => &NO_REST,
        }
    }
}
impl std::ops::DerefMut for Object {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Rest {
        if self.flags & flag::INSIDE != 0 {
            self.spill();
        }
        self.rest.get_or_insert_with(Box::default)
    }
}

/// Copied and not filled in, which some machines would do by a call.
const NOTHING: [Value; INLINE] = [Value::UNDEFINED; INLINE];

impl Object {
    #[inline(always)]
    pub fn new(shape: ShapeId, kind: Kind) -> Object {
        Object {
            shape,
            flags: 0,
            realm: 0,
            inline: NOTHING,
            rest: None,
            kind,
        }
    }
    /// An array of this length. Its elements are still to be given.
    #[inline(always)]
    pub fn list(shape: ShapeId, len: u32) -> Object {
        let mut o = Object::new(shape, Kind::Array(len));
        o.flags = flag::INSIDE;
        o
    }
    #[inline(always)]
    pub fn slot(&self, i: u32) -> Value {
        let i = i as usize;
        if i < INLINE {
            self.inline[i]
        } else {
            self.outer(i - INLINE)
        }
    }
    /// Slot `at` of those that do not fit among the first.
    #[inline(always)]
    fn outer(&self, at: usize) -> Value {
        if let Some(rest) = &self.rest {
            if let Some(&v) = rest.over.get(at) {
                return v;
            }
        }
        match self.kind {
            Kind::Plain(v) => v,
            _ => Value::UNDEFINED,
        }
    }
    #[inline(always)]
    fn set_outer(&mut self, at: usize, v: Value) {
        if let Some(rest) = &mut self.rest {
            if let Some(place) = rest.over.get_mut(at) {
                *place = v;
                return;
            }
        }
        if let Kind::Plain(place) = &mut self.kind {
            *place = v;
        }
    }
    #[inline(always)]
    pub(crate) fn set_slot(&mut self, i: u32, v: Value) {
        let i = i as usize;
        if i < INLINE {
            self.inline[i] = v;
        } else {
            self.set_outer(i - INLINE, v);
        }
    }
    /// The slots by the way they are reached, for steps that know which it is.
    #[inline(always)]
    pub(crate) fn near_slot(&self, i: u8) -> Value {
        self.inline[i as usize % INLINE]
    }
    #[inline(always)]
    pub(crate) fn far_slot(&self, i: u8) -> Value {
        self.outer((i as usize).wrapping_sub(INLINE))
    }
    #[inline(always)]
    pub(crate) fn set_near_slot(&mut self, i: u8, v: Value) {
        self.inline[i as usize % INLINE] = v;
    }
    #[inline(always)]
    pub(crate) fn set_far_slot(&mut self, i: u8, v: Value) {
        self.set_outer((i as usize).wrapping_sub(INLINE), v);
    }
    /// For a step that knows the object to have the slot, and to be nobody's
    /// prototype.
    #[inline(always)]
    pub(crate) fn set_any_slot(&mut self, i: u32, v: Value) {
        if let Some(place) = self.inline.get_mut(i as usize) {
            *place = v;
        } else {
            self.set_outer((i as usize).wrapping_sub(INLINE), v);
        }
    }
    /// Puts a value in slot `i`, the one right after the last used.
    #[inline(always)]
    pub fn add_slot(&mut self, i: u32, v: Value) {
        let i = i as usize;
        if self.flags & flag::INSIDE != 0 {
            self.spill();
        }
        if i < INLINE {
            self.inline[i] = v;
        } else {
            self.add_outer(i - INLINE, v);
        }
    }
    fn add_outer(&mut self, at: usize, v: Value) {
        let over = self.rest.as_ref().map_or(0, |rest| rest.over.len());
        if let Kind::Plain(place) = &mut self.kind {
            if at == 0 && over == 0 {
                *place = v;
                return;
            }
            if over == 0 {
                let first = std::mem::take(place);
                self.over.push(first);
            }
        }
        let over = &mut self.over;
        over.truncate(at);
        over.push(v);
    }
    /// Makes something else of an object that may have properties already.
    pub fn set_kind(&mut self, kind: Kind) {
        if let Kind::Plain(v) = self.kind {
            if self.over.is_empty() {
                self.over.push(v);
            }
        }
        self.kind = kind;
    }
    /// How many elements the object itself holds.
    #[inline(always)]
    fn inside(&self) -> usize {
        (self.flags >> COUNT & 7) as usize
    }
    /// Index properties from 0 without gaps in the table (holes are
    /// [`Value::EMPTY`]).
    #[inline(always)]
    pub fn elems(&self) -> &[Value] {
        match &self.rest {
            Some(rest) => &rest.elems,
            None => self.inline.get(..self.inside()).unwrap_or(&[]),
        }
    }
    /// The same to change, as long as there are as many afterwards.
    #[inline(always)]
    pub fn elems_in_place(&mut self) -> &mut [Value] {
        let inside = self.inside();
        match &mut self.rest {
            Some(rest) => &mut rest.elems,
            None => self.inline.get_mut(..inside).unwrap_or(&mut []),
        }
    }
    /// Moves the elements out of the object, whose slots names then use.
    #[inline(never)]
    fn spill(&mut self) {
        let n = self.inside();
        self.flags &= !(flag::INSIDE | 7 << COUNT);
        if n > 0 {
            let elems = self.inline[..n].to_vec();
            self.inline = NOTHING;
            self.rest.get_or_insert_with(Box::default).elems = elems;
        }
    }
    /// Gives the object these elements in place of those it has. Of an object
    /// that scripts can reach, [`Heap::give_elems`] has to know.
    pub fn set_elems(&mut self, elems: Vec<Value>) {
        if self.flags & flag::INSIDE != 0 && elems.len() <= INLINE {
            self.inline = NOTHING;
            self.inline[..elems.len()].copy_from_slice(&elems);
            self.count(elems.len());
        } else {
            self.cut_elems(0);
            let rest: &mut Rest = self;
            rest.elems = elems;
        }
    }
    #[inline(always)]
    fn count(&mut self, n: usize) {
        self.flags = self.flags & !(7 << COUNT) | (n as u16) << COUNT;
    }
    pub fn take_elems(&mut self) -> Vec<Value> {
        let rest: &mut Rest = self;
        std::mem::take(&mut rest.elems)
    }
    /// Keeps only the first `n`.
    pub fn cut_elems(&mut self, n: usize) {
        if self.rest.is_none() {
            let inside = self.inside();
            if n < inside {
                self.inline[n..inside].fill(Value::UNDEFINED);
                self.count(n);
            }
        } else if let Some(rest) = &mut self.rest {
            rest.elems.truncate(n);
            if rest.elems.capacity() > 1024 && rest.elems.len() < rest.elems.capacity() / 4 {
                rest.elems.shrink_to_fit();
            }
        }
    }
    #[inline]
    pub fn pop_elem(&mut self) -> Option<Value> {
        if let Some(rest) = &mut self.rest {
            return rest.elems.pop();
        }
        let last = self.inside().checked_sub(1)?;
        self.flags -= ONE;
        Some(std::mem::take(self.inline.get_mut(last)?))
    }
    /// Writes element `i` when that is a hole, or the next one and there is
    /// room for it.
    #[inline(always)]
    pub(crate) fn append_elem(&mut self, i: usize, v: Value) -> bool {
        if let Some(rest) = &mut self.rest {
            if rest.elems.len() == i && i < rest.elems.capacity() && rest.sparse.is_none() {
                rest.elems.push(v);
                return true;
            }
        } else if self.inside() == i && i < INLINE && self.has(flag::INSIDE) {
            self.inline[i] = v;
            self.flags += ONE;
            return true;
        }
        let Some(place) = self.elem_mut(i) else {
            return false;
        };
        *place = v;
        true
    }
    pub fn shift_elem(&mut self) -> Option<Value> {
        let elems = self.elems_in_place();
        let first = *elems.first()?;
        elems.copy_within(1.., 0);
        self.pop_elem();
        Some(first)
    }
    /// For how many elements there is memory outside the object.
    pub fn room(&self) -> usize {
        self.rest.as_ref().map_or(0, |rest| rest.elems.capacity())
    }
    /// Dense element `i`, unless it is a hole or not there.
    #[inline(always)]
    pub fn elem(&self, i: usize) -> Option<Value> {
        let v = *self.elems().get(i)?;
        if v.is_empty() {
            return None;
        }
        Some(v)
    }
    /// A dense element to write to, a hole included.
    #[inline(always)]
    pub fn elem_mut(&mut self, i: usize) -> Option<&mut Value> {
        self.elems_in_place().get_mut(i)
    }
    #[inline]
    pub fn sparse_mut(&mut self) -> Option<&mut Sparse> {
        self.rest.as_mut()?.sparse.as_deref_mut()
    }
    /// Makes room for `n` slots at once.
    #[inline]
    pub fn reserve_slots(&mut self, n: usize) {
        if n > INLINE + 1 {
            self.over.reserve_exact(n - INLINE);
        }
    }
    pub fn keep_slots(&mut self, keep: &[u32]) {
        if self.flags & flag::INSIDE != 0 {
            return;
        }
        let values: Vec<Value> = keep.iter().map(|&i| self.slot(i)).collect();
        self.inline = [Value::UNDEFINED; INLINE];
        if let Some(rest) = &mut self.rest {
            rest.over.clear();
        }
        if let Kind::Plain(v) = &mut self.kind {
            *v = Value::UNDEFINED;
        }
        for (i, v) in values.into_iter().enumerate() {
            self.add_slot(i as u32, v);
        }
    }
    #[inline(always)]
    pub fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
    fn bytes(&self) -> usize {
        let extra = match &self.kind {
            Kind::NativeWith(b) => 32 + b.1.capacity() * 8,
            Kind::Bound(b) => b.bytes(),
            Kind::Error(e) => 40 + e.trace.capacity() * 8,
            Kind::MappedArguments(b) => b.bytes(),
            Kind::RegExp(b) => b.bytes(),
            Kind::Map(b) | Kind::Set(b) => b.bytes(),
            Kind::WeakMap(b) | Kind::WeakSet(b) => 48 + b.entries.capacity() * 24,
            Kind::Finalization(b) => 48 + b.cells.capacity() * 32,
            Kind::Buffer(b) => 48 + b.bytes.capacity(),
            Kind::Typed(_) | Kind::DataView(_) => 48,
            Kind::Promise(b) => b.bytes(),
            Kind::Proxy(_) => 8,
            Kind::Iter(_) => 48,
            Kind::Generator(b) => b.bytes(),
            Kind::ForIn(b) => 80 + b.keys.capacity() * 4 + b.visited.capacity() * 8,
            Kind::Namespace(b) => b.bytes(),
            Kind::Dispose(b) => b.bytes(),
            Kind::Host(b) => b.weigh(),
            _ => 0,
        };
        let rest = self.rest.as_ref().map_or(0, |r| {
            std::mem::size_of::<Rest>()
                + (r.over.capacity() + r.elems.capacity()) * 8
                + r.sparse.as_ref().map_or(0, |s| 32 + s.len() * 24)
        });
        std::mem::size_of::<Object>() + rest + extra
    }
}

/// Short strings live in the table itself.
const SHORT: usize = 15;

enum Text {
    Free(u32),
    Short([u8; SHORT]),
    Latin1(Box<[u8]>),
    Wide(Box<[u16]>),
    /// The characters are in the table of names, under `StrCell::atom`.
    Named,
    /// Two strings one after the other, joined when somebody looks.
    Rope(Str, Str),
    /// Part of another string, which is itself flat.
    Part(Str, u32),
}

struct StrCell {
    len: u32,
    /// This string as a property key, once it has been used as one.
    atom: Atom,
    text: Text,
}

impl StrCell {
    fn bytes(&self) -> usize {
        std::mem::size_of::<StrCell>()
            + match &self.text {
                Text::Latin1(s) => s.len() + 16,
                Text::Wide(s) => s.len() * 2 + 16,
                _ => 0,
            }
    }
}

/// Adds to one of the tables. They are the largest pieces of memory there are,
/// so once they are large they grow by a quarter and not to twice their size.
#[inline]
fn push<T>(table: &mut Vec<T>, x: T) {
    if table.len() == table.capacity() {
        let part = if table.len() < 1 << 16 { 2 } else { 4 };
        table.reserve_exact((table.len() / part).max(256));
    }
    table.push(x);
}
/// Gives back the places of a table behind the last one in use, when that is
/// worth moving the rest.
fn shorten<T>(table: &mut Vec<T>, last: Option<usize>) {
    table.truncate(last.map_or(0, |at| at + 1));
    if table.capacity() / 2 > table.len().max(4096) {
        table.shrink_to((table.len() + table.len() / 4).max(4096));
    }
}
/// How much is made before the first collection.
const FIRST: usize = 2 << 20;
/// How many emptied lists are kept, and how long they may be.
const SPARE: usize = 2048;
const SMALL: usize = 12;

const VARS: usize = 3;
/// The variables of one scope that outlive its registers.
pub struct Scope {
    pub parent: Env,
    first: [Value; VARS],
    /// The variables after those. Few scopes have any, and a page has hundreds
    /// of thousands of scopes: hence a single pointer.
    #[allow(clippy::box_collection)]
    rest: Option<Box<Vec<Value>>>,
}
impl Scope {
    #[inline(always)]
    fn rest(&self) -> &[Value] {
        self.rest.as_ref().map_or(&[], |rest| &rest[..])
    }
    #[inline(always)]
    pub fn get(&self, i: u32) -> Value {
        let i = i as usize;
        if i < VARS {
            self.first[i]
        } else {
            self.rest()[i - VARS]
        }
    }
    #[inline(always)]
    pub fn set(&mut self, i: u32, v: Value) {
        let i = i as usize;
        if i < VARS {
            self.first[i] = v;
        } else {
            self.rest.as_mut().map_or(&mut [][..], |rest| &mut rest[..])[i - VARS] = v;
        }
    }
    /// Number of slots, counting the built-in ones as used.
    pub fn capacity(&self) -> usize {
        VARS + self.rest().len()
    }
    pub fn grow(&mut self, n: usize) {
        if n > self.capacity() {
            let rest = self.rest.get_or_insert_with(Box::default);
            rest.resize(n - VARS, Value::EMPTY);
        }
    }
}

enum BigCell {
    Free(u32),
    Used(Box<BigInt>),
}

const NIL: u32 = u32::MAX;

pub struct Heap {
    pub objects: Vec<Object>,
    free_object: u32,
    /// Emptied, from objects that are gone: small lists are made and dropped
    /// all the time, and this saves going to the allocator for each.
    #[allow(clippy::vec_box)]
    spare: Vec<Box<Rest>>,
    /// See [`Heap::bare`].
    no_elems: (ShapeId, u32),
    strings: Vec<StrCell>,
    free_string: u32,
    scopes: Vec<Scope>,
    free_scopes: Vec<u32>,
    bigs: Vec<BigCell>,
    free_big: u32,
    /// Estimated bytes in use since they were last counted.
    pub bytes: usize,
    /// What the last collection left of them.
    pub(crate) live: usize,
    /// Collect when `bytes` passes this.
    pub threshold: usize,
    /// The same two for what the host keeps beside the heap, such as the nodes
    /// of a page. The host adds to it by [`Heap::charge_beside`] and counts
    /// anew after every collection, see [`crate::Host::weigh`].
    pub beside: usize,
    pub(crate) beside_threshold: usize,
    /// Bytes of compiled functions and their texts. They stay until their realm
    /// goes, so a script that makes ever new ones has to come to an end.
    pub(crate) code: usize,
    /// How many of them there may be. They have a limit of their own because
    /// large pages come with 20 MB of code, which is not what fills a reader:
    /// a page made of much needs its room for that.
    pub(crate) most_code: usize,
    /// How many bytes of names are part of `bytes`.
    pub(crate) names_counted: usize,
    pub(crate) is_shut: bool,
    /// Counts down at every call and loop turn; at zero the interpreter looks
    /// whether to collect, stop, or carry on.
    pub poll: i32,
    /// Things made or fetched by native code that is still running.
    pub temps: Vec<Value>,
    /// Strings for the names used as constants, by atom.
    names: Vec<Str>,
    chars: Vec<Str>,
    pub atoms: Atoms,
    pub shapes: Shapes,
    pub collections: u32,
    /// The running realm, which new objects belong to.
    pub(crate) realm: RealmId,
}

/// Collects references to follow.
pub struct Marker {
    objects: Vec<bool>,
    strings: Vec<bool>,
    scopes: Vec<bool>,
    bigs: Vec<bool>,
    pub shapes: Vec<bool>,
    work: Vec<Value>,
    /// Values in weak maps whose key nothing has led to yet, by the number of
    /// that object: the last of a chain through `links`.
    waiting: QuickMap<u32, u32>,
    /// Which objects are in there. Empty while none is, as every object that
    /// is met asks.
    waited_for: Vec<bool>,
    /// Each with the one before it for the same key.
    links: Vec<(Value, u32)>,
    /// The objects of the host that were met, for [`crate::Host::trace_more`]
    /// to go on from: those of its pages with their number, others with 0.
    pub met: Vec<(Obj, u32)>,
    /// Realms something has led to, and those among them still to be traced.
    realms: Vec<bool>,
    new_realms: Vec<RealmId>,
}

impl Marker {
    /// What a weak map holds. A value counts only while its key does. One whose
    /// key has not been met waits for that, so that each is looked at once
    /// however long the way from map to key to map is. Apart from the rest, so
    /// that this is quick for all other objects.
    #[cold]
    #[inline(never)]
    fn weak(&mut self, entries: impl Iterator<Item = (WeakKey, Value)>) {
        for (k, v) in entries {
            match k {
                _ if !v.is_heap() => {}
                WeakKey::Object(o) if !self.is_live(k) => {
                    if self.waited_for.is_empty() {
                        self.waited_for = vec![false; self.objects.len()];
                    }
                    if let Some(place) = self.waited_for.get_mut(o as usize) {
                        *place = true;
                    }
                    let before = self.waiting.insert(o, self.links.len() as u32);
                    self.links.push((v, before.unwrap_or(NIL)));
                }
                _ => self.value(v),
            }
        }
    }
    /// Goes on with what has waited for an object.
    #[cold]
    #[inline(never)]
    fn wake(&mut self, at: Obj) {
        let mut next = self.waiting.remove(&at.0);
        while let Some(&(v, before)) = next.and_then(|n| self.links.get(n as usize)) {
            self.value(v);
            next = Some(before);
        }
    }
    /// Notes that a realm is in use.
    #[inline]
    pub(crate) fn reach_realm(&mut self, r: RealmId) {
        let at = r as usize;
        if self.realms.get(at) != Some(&true) {
            if self.realms.len() <= at {
                self.realms.resize(at + 1, false);
            }
            self.realms[at] = true;
            self.new_realms.push(r);
        }
    }
    /// Follows nothing into other realms than these, of so many.
    pub(crate) fn keep_to(&mut self, realms: &[RealmId], count: usize) {
        self.realms = vec![true; count];
        for &r in realms {
            if let Some(seen) = self.realms.get_mut(r as usize) {
                *seen = false;
            }
            self.reach_realm(r);
        }
    }
    pub(crate) fn next_realm(&mut self) -> Option<RealmId> {
        self.new_realms.pop()
    }
    /// Whether something has led to this realm so far.
    pub fn has_realm(&self, r: RealmId) -> bool {
        self.realms.get(r as usize).copied().unwrap_or(false)
    }
    #[inline]
    pub fn value(&mut self, v: Value) {
        if !v.is_heap() {
            return;
        }
        match v.unpack() {
            V::Object(o) => self.object(o),
            V::String(s) => {
                if let Some(seen @ false) = self.strings.get_mut(s.0 as usize) {
                    *seen = true;
                    self.work.push(v);
                }
            }
            V::BigInt(b) => {
                if let Some(seen) = self.bigs.get_mut(b.0 as usize) {
                    *seen = true;
                }
            }
            _ => {
                if let Some(e) = v.as_env() {
                    self.env(e);
                }
            }
        }
    }
    #[inline]
    pub fn object(&mut self, o: Obj) {
        if let Some(seen @ false) = self.objects.get_mut(o.0 as usize) {
            *seen = true;
            self.work.push(Value::object(o));
        }
    }
    #[inline]
    pub fn env(&mut self, e: Env) {
        if let Some(seen @ false) = self.scopes.get_mut(e.0 as usize) {
            *seen = true;
            self.work.push(Value::env(e));
        }
    }
    pub fn values(&mut self, vs: &[Value]) {
        for &v in vs {
            self.value(v);
        }
    }
    /// Whether something has led to this object so far.
    pub fn has_object(&self, o: Obj) -> bool {
        self.objects.get(o.0 as usize).copied().unwrap_or(false)
    }
    pub fn is_live(&self, key: WeakKey) -> bool {
        match key {
            WeakKey::Object(o) => self.objects.get(o as usize).copied().unwrap_or(false),
            WeakKey::Symbol(_) => true,
        }
    }
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

impl Heap {
    pub fn new() -> Heap {
        let mut heap = Heap {
            objects: Vec::with_capacity(4096),
            free_object: NIL,
            spare: Vec::new(),
            no_elems: (ShapeId::NONE, 0),
            strings: Vec::with_capacity(4096),
            free_string: NIL,
            scopes: Vec::with_capacity(1024),
            free_scopes: Vec::new(),
            bigs: Vec::new(),
            free_big: NIL,
            bytes: 0,
            live: 0,
            threshold: FIRST,
            beside: 0,
            beside_threshold: FIRST,
            code: 0,
            most_code: usize::MAX,
            names_counted: 0,
            is_shut: false,
            poll: 10_000,
            temps: Vec::new(),
            names: Vec::new(),
            chars: Vec::new(),
            atoms: Atoms::new(),
            shapes: Shapes::new(),
            collections: 0,
            realm: 0,
        };
        for c in 0..=255_u8 {
            let s = heap.raw_string(View::Latin1(&[c]));
            heap.chars.push(s);
        }
        heap
    }

    #[inline(always)]
    fn charge(&mut self, n: usize) {
        self.bytes += n;
        if self.bytes > self.threshold {
            self.poll = 0;
        }
    }
    /// Notes work that native code did in one go: so many letters or elements
    /// looked at. The interpreter looks at the time after so many steps of its
    /// own, and a script that does little but call such code takes few.
    #[inline]
    pub fn work(&mut self, n: usize) {
        self.poll = self.poll.saturating_sub((n >> 6).min(1 << 20) as i32);
    }
    /// The same for work of the host that takes long: the interpreter looks at
    /// the time as soon as it goes on.
    pub fn worked_long(&mut self) {
        self.poll = 0;
    }
    /// Notes memory the host has taken for something a script can make more of.
    #[inline]
    pub fn charge_beside(&mut self, n: usize) {
        self.beside = self.beside.saturating_add(n);
        if self.beside > self.beside_threshold {
            self.poll = 0;
        }
    }
    pub(crate) fn charge_code(&mut self, n: usize) {
        self.code += n;
        if self.code > self.most_code {
            self.poll = 0;
        }
    }
    /// Ends the script that is running, and any after it, because the host
    /// cannot go on.
    pub fn shut(&mut self) {
        self.is_shut = true;
        self.poll = 0;
    }
    pub fn is_shut(&self) -> bool {
        self.is_shut
    }
    /// Notes memory taken outside the tables (growing arrays, buffers).
    #[inline]
    pub fn note(&mut self, n: usize) {
        self.charge(n);
    }

    // ---- Objects ----

    /// Makes an object without protecting it from the collector: for the
    /// interpreter, which stores it in a register at once.
    #[inline(always)]
    pub fn raw_object(&mut self, mut object: Object) -> Obj {
        object.realm = self.realm;
        self.charge(std::mem::size_of::<Object>());
        if object.rest.is_some() {
            self.charge(std::mem::size_of::<Rest>());
        }
        let at = self.free_object;
        if at == NIL {
            push(&mut self.objects, object);
            return Obj(self.objects.len() as u32 - 1);
        }
        let place = &mut self.objects[at as usize];
        self.free_object = place.shape.0;
        *place = object;
        Obj(at)
    }
    /// An object with nothing in it, by the same rules. A place that was
    /// emptied is already as an empty object should be.
    #[inline(always)]
    pub(crate) fn plain(&mut self, shape: ShapeId) -> Obj {
        let at = self.free_object;
        let realm = self.realm;
        let Some(place) = self.objects.get_mut(at as usize) else {
            return self.plain_at_end(shape);
        };
        self.free_object = place.shape.0;
        place.shape = shape;
        place.realm = realm;
        place.kind = Kind::PLAIN;
        self.charge(std::mem::size_of::<Object>());
        Obj(at)
    }
    #[inline(never)]
    fn plain_at_end(&mut self, shape: ShapeId) -> Obj {
        self.raw_object(Object::new(shape, Kind::PLAIN))
    }
    #[inline]
    pub fn object(&mut self, object: Object) -> Obj {
        if let Kind::Host(b) = &object.kind {
            let n = b.weigh();
            self.charge(n);
        }
        let o = self.raw_object(object);
        self.temps.push(o.into());
        o
    }
    #[inline(always)]
    pub fn obj(&self, o: Obj) -> &Object {
        &self.objects[o.0 as usize]
    }
    #[inline(always)]
    pub fn obj_mut(&mut self, o: Obj) -> &mut Object {
        &mut self.objects[o.0 as usize]
    }
    /// Writes a slot the object has. Places in the program remember what they
    /// found in prototypes, so they are told when an object there is replaced.
    #[inline]
    pub fn set_slot(&mut self, o: Obj, i: u32, v: Value) {
        let ob = &mut self.objects[o.0 as usize];
        if ob.has(flag::PROTOTYPE) && ob.slot(i).is_object() {
            self.shapes.epoch = self.shapes.epoch.wrapping_add(1);
        }
        ob.set_slot(i, v);
    }
    /// Appends to an object's dense elements, keeping count of the memory.
    #[inline(always)]
    pub fn push_elem(&mut self, o: Obj, v: Value) {
        if let Some(rest) = &mut self.objects[o.0 as usize].rest {
            if rest.elems.len() < rest.elems.capacity() {
                return rest.elems.push(v);
            }
        }
        self.push_with_room(o, v);
    }
    #[inline(never)]
    fn push_with_room(&mut self, o: Obj, v: Value) {
        self.first_elem(o);
        let ob = &mut self.objects[o.0 as usize];
        let inside = ob.inside();
        if ob.has(flag::INSIDE) {
            if let Some(place) = ob.inline.get_mut(inside) {
                *place = v;
                ob.flags += ONE;
                return;
            }
        }
        if ob.rest.is_none() {
            let mut rest = self.take_rest();
            let ob = &mut self.objects[o.0 as usize];
            if inside > 0 {
                rest.elems.reserve_exact(2 * INLINE);
                rest.elems.extend_from_slice(&ob.inline[..inside]);
                ob.inline = NOTHING;
                self.note(std::mem::size_of::<Rest>() + rest.elems.capacity() * 8);
            }
            let ob = &mut self.objects[o.0 as usize];
            ob.flags &= !(flag::INSIDE | 7 << COUNT);
            ob.rest = Some(rest);
        }
        let elems = self.elems_mut(o);
        if elems.len() == elems.capacity() {
            let more = elems.len().max(4);
            elems.reserve_exact(more);
            elems.push(v);
            self.charge(more * 8);
        } else {
            elems.push(v);
        }
    }
    /// The elements of an object to add to or take from. It holds them no
    /// longer itself then, so what only moves them asks for less.
    pub fn elems_mut(&mut self, o: Obj) -> &mut Vec<Value> {
        self.first_elem(o);
        &mut self.objects[o.0 as usize].elems
    }
    /// See [`Object::set_elems`].
    pub fn give_elems(&mut self, o: Obj, elems: Vec<Value>) {
        self.first_elem(o);
        self.objects[o.0 as usize].set_elems(elems);
    }
    /// Adds holes until there are `n` elements.
    pub(crate) fn pad_elems(&mut self, o: Obj, n: usize) {
        self.first_elem(o);
        let ob = &mut self.objects[o.0 as usize];
        let have = ob.elems().len();
        if n <= INLINE && ob.has(flag::INSIDE) {
            for place in ob.inline.get_mut(have..n).unwrap_or_default() {
                *place = Value::EMPTY;
            }
            ob.count(n.max(have));
            return;
        }
        let before = ob.room();
        let elems = self.elems_mut(o);
        elems.resize(n.max(have), Value::EMPTY);
        let more = elems.capacity() - before;
        self.note(more * 8);
    }
    /// A prototype with elements shows through the holes of what inherits
    /// from it. Whoever has noted that there are none is told.
    #[inline]
    pub(crate) fn first_elem(&mut self, o: Obj) {
        if self.objects[o.0 as usize].has(flag::PROTOTYPE) {
            self.shapes.epoch = self.shapes.epoch.wrapping_add(1);
        }
    }
    /// Whether nothing an object of this shape inherits from has elements. The
    /// answer is kept for one shape, which arrays mostly share.
    #[inline(always)]
    pub(crate) fn bare(&mut self, shape: ShapeId) -> bool {
        self.no_elems == (shape, self.shapes.epoch) || self.look_bare(shape)
    }
    /// The shape for which the answer is known to be yes.
    #[inline(always)]
    pub(crate) fn known_bare(&self) -> Option<ShapeId> {
        let (shape, epoch) = self.no_elems;
        (epoch == self.shapes.epoch).then_some(shape)
    }
    #[inline(never)]
    fn look_bare(&mut self, shape: ShapeId) -> bool {
        let mut p = self.shapes.proto(shape);
        while !p.is_none() {
            let ob = &mut self.objects[p.0 as usize];
            if ob.has(flag::EXOTIC) || !ob.elems().is_empty() || ob.sparse.is_some() {
                return false;
            }
            // Without room for elements it cannot get any without a word.
            if let Some(rest) = &mut ob.rest {
                rest.elems = Vec::new();
            }
            p = self.shapes.proto(ob.shape);
        }
        self.no_elems = (shape, self.shapes.epoch);
        true
    }

    /// A list with room that somebody has had before, or a new one.
    #[inline(always)]
    fn take_rest(&mut self) -> Box<Rest> {
        self.spare.pop().unwrap_or_default()
    }
    /// Gives an object that is being made these elements.
    #[inline]
    pub(crate) fn fill(&mut self, o: &mut Object, all: impl ExactSizeIterator<Item = Value>) {
        let n = all.len();
        if n <= INLINE && o.has(flag::INSIDE) {
            for (place, v) in o.inline.iter_mut().zip(all) {
                *place = v;
            }
            o.count(n);
            return;
        }
        if n == 0 {
            return;
        }
        o.flags &= !flag::INSIDE;
        let mut rest = self.take_rest();
        rest.elems.extend(all);
        self.note(rest.elems.capacity() * 8);
        o.rest = Some(rest);
    }
    /// Makes room in an object that is being made for `n` slots.
    #[inline]
    pub(crate) fn make_slots(&mut self, o: &mut Object, n: usize) {
        if n > INLINE + 1 {
            let mut rest = self.take_rest();
            rest.over.reserve_exact(n - INLINE);
            self.note(rest.over.capacity() * 8);
            o.rest = Some(rest);
        }
    }
    /// Puts a value in the slot of `o` after the last it has.
    #[inline(always)]
    pub(crate) fn add_slot(&mut self, o: Obj, slot: u32, v: Value) {
        if slot as usize >= INLINE {
            return self.add_far_slot(o, slot, v);
        }
        if self.obj(o).flags & flag::INSIDE != 0 {
            self.obj_mut(o).spill();
        }
        self.obj_mut(o).inline[slot as usize] = v;
    }
    #[inline(never)]
    fn add_far_slot(&mut self, o: Obj, slot: u32, v: Value) {
        let at = slot as usize - INLINE;
        let ob = self.obj_mut(o);
        let (used, room) = ob
            .rest
            .as_ref()
            .map_or((0, 0), |rest| (rest.over.len(), rest.over.capacity()));
        if at == 0 && used == 0 && matches!(ob.kind, Kind::Plain(_)) || at < room {
            return ob.add_slot(slot, v);
        }
        // As many as the last object that began like this one came to have, so
        // that none is moved again and again or keeps room for nothing.
        let shape = ob.shape;
        let wanted = self.shapes.reach(shape) as usize;
        let wanted = wanted.saturating_sub(INLINE).max(at + 1 + at / 2);
        if self.obj(o).rest.is_none() {
            let rest = self.take_rest();
            self.obj_mut(o).rest = Some(rest);
        }
        let ob = self.obj_mut(o);
        let over = &mut ob.over;
        over.reserve_exact(wanted.saturating_sub(over.len()));
        let more = over.capacity().saturating_sub(room);
        ob.add_slot(slot, v);
        self.note(more * 8);
    }

    // ---- Scopes ----

    #[inline(always)]
    pub fn raw_scope(&mut self, parent: Env, size: usize) -> Env {
        self.charge(std::mem::size_of::<Scope>() + size * 8);
        let rest = (size > VARS).then(|| Box::new(vec![Value::EMPTY; size - VARS]));
        let scope = Scope {
            parent,
            first: [Value::EMPTY; VARS],
            rest,
        };
        if let Some(at) = self.free_scopes.pop() {
            self.scopes[at as usize] = scope;
            Env(at)
        } else {
            push(&mut self.scopes, scope);
            Env(self.scopes.len() as u32 - 1)
        }
    }
    pub fn scope(&mut self, parent: Env, size: usize) -> Env {
        let e = self.raw_scope(parent, size);
        self.temps.push(Value::env(e));
        e
    }
    /// A scope with the same variables, holding what they hold now.
    #[inline]
    pub fn copy_scope(&mut self, e: Env) -> Env {
        let old = &self.scopes[e.0 as usize];
        let copy = Scope {
            parent: old.parent,
            first: old.first,
            rest: old.rest.clone(),
        };
        self.charge(std::mem::size_of::<Scope>() + copy.rest().len() * 8);
        if let Some(at) = self.free_scopes.pop() {
            self.scopes[at as usize] = copy;
            Env(at)
        } else {
            push(&mut self.scopes, copy);
            Env(self.scopes.len() as u32 - 1)
        }
    }
    /// A getter and setter pair, as an accessor's slot holds it. Either may
    /// be undefined.
    pub fn pair(&mut self, get: Value, set: Value) -> Value {
        let e = self.scope(Env::NONE, 2);
        self.env_mut(e).set(0, get);
        self.env_mut(e).set(1, set);
        Value::env(e)
    }
    #[inline(always)]
    pub fn env(&self, e: Env) -> &Scope {
        &self.scopes[e.0 as usize]
    }
    #[inline(always)]
    pub fn env_mut(&mut self, e: Env) -> &mut Scope {
        &mut self.scopes[e.0 as usize]
    }

    // ---- Big integers ----

    pub fn big(&mut self, n: BigInt) -> Big {
        let bits = n.bit_length() as usize;
        self.charge(48 + bits / 8);
        // What it takes to multiply or divide grows nearly with the square.
        self.work((bits / 32).pow(2));
        let cell = BigCell::Used(Box::new(n));
        let b = if self.free_big == NIL {
            push(&mut self.bigs, cell);
            Big(self.bigs.len() as u32 - 1)
        } else {
            let at = self.free_big;
            if let BigCell::Free(next) = self.bigs[at as usize] {
                self.free_big = next;
            }
            self.bigs[at as usize] = cell;
            Big(at)
        };
        self.temps.push(b.into());
        b
    }
    pub fn bigint(&self, b: Big) -> &BigInt {
        match &self.bigs[b.0 as usize] {
            BigCell::Used(n) => n,
            BigCell::Free(_) => unreachable!("a freed big integer is still in use"),
        }
    }

    // ---- Strings ----

    fn put(&mut self, len: usize, atom: Atom, text: Text) -> Str {
        let cell = StrCell {
            len: len as u32,
            atom,
            text,
        };
        self.charge(cell.bytes());
        let at = self.free_string;
        if at == NIL {
            push(&mut self.strings, cell);
            return Str(self.strings.len() as u32 - 1);
        }
        let place = &mut self.strings[at as usize];
        if let Text::Free(next) = place.text {
            self.free_string = next;
        }
        *place = cell;
        Str(at)
    }
    /// A string from characters that are already narrow if they can be.
    /// Not protected; see [`Heap::raw_object`].
    pub fn raw_string(&mut self, s: View<'_>) -> Str {
        match s {
            View::Latin1(s) => {
                if s.len() == 1 && !self.chars.is_empty() && self.chars.len() == 256 {
                    return self.chars[usize::from(s[0])];
                }
                if s.len() <= SHORT {
                    let mut short = [0; SHORT];
                    short[..s.len()].copy_from_slice(s);
                    self.put(s.len(), Atom::NONE, Text::Short(short))
                } else {
                    self.put(s.len(), Atom::NONE, Text::Latin1(s.into()))
                }
            }
            View::Wide(w) => {
                if w.iter().all(|&u| u < 256) {
                    let narrow: Vec<u8> = w.iter().map(|&u| u as u8).collect();
                    self.raw_string(View::Latin1(&narrow))
                } else {
                    self.put(w.len(), Atom::NONE, Text::Wide(w.into()))
                }
            }
        }
    }
    /// Takes over a buffer of Latin-1 characters.
    pub fn raw_latin1(&mut self, s: Vec<u8>) -> Str {
        if s.len() <= SHORT {
            self.raw_string(View::Latin1(&s))
        } else {
            self.put(s.len(), Atom::NONE, Text::Latin1(s.into_boxed_slice()))
        }
    }
    /// Takes over a buffer of UTF-16 units, wide or not.
    pub fn raw_units(&mut self, s: Vec<u16>) -> Str {
        if s.iter().all(|&u| u < 256) {
            self.raw_string(View::Wide(&s))
        } else {
            self.put(s.len(), Atom::NONE, Text::Wide(s.into_boxed_slice()))
        }
    }
    pub fn string(&mut self, s: View<'_>) -> Str {
        let s = self.raw_string(s);
        self.temps.push(s.into());
        s
    }
    pub fn char(&self, c: u8) -> Str {
        self.chars[usize::from(c)]
    }

    /// A character of a string in one piece, if it is a narrow one.
    #[inline]
    pub(crate) fn char_at(&self, s: Str, i: usize) -> Option<Str> {
        match self.peek(s) {
            View::Latin1(all) => all.get(i).map(|&c| self.chars[usize::from(c)]),
            View::Wide(_) => None,
        }
    }

    /// The string for a name: always the same one, so constants cost nothing.
    #[inline]
    pub fn name(&mut self, atom: Atom) -> Str {
        if atom.0 < Atom::NONE.0 {
            if let Some(&s) = self.names.get(atom.0 as usize) {
                if s.0 != NIL {
                    return s;
                }
            }
        }
        self.name_slow(atom)
    }
    /// The string for a name that has been asked for before.
    #[inline(always)]
    pub(crate) fn known_name(&self, atom: u32) -> Option<Str> {
        self.names
            .get(atom as usize)
            .copied()
            .filter(|s| s.0 != NIL)
    }
    /// Whether this is the string that stands for a name for good.
    pub(crate) fn is_name(&self, s: Str) -> bool {
        self.known_name(self.strings[s.0 as usize].atom.0) == Some(s)
    }
    #[cold]
    fn name_slow(&mut self, atom: Atom) -> Str {
        if let Some(i) = atom.index() {
            let text = i.to_string();
            let s = self.raw_string(View::Latin1(text.as_bytes()));
            self.strings[s.0 as usize].atom = atom;
            return s;
        }
        if atom.is_symbol() || atom.is_none() {
            return self.raw_string(View::Latin1(b""));
        }
        let view = self.atoms.string(atom);
        let len = view.view().len();
        let one = match view.view() {
            View::Latin1([c]) => Some(*c),
            _ => None,
        };
        let s = match one {
            Some(c) => {
                let s = self.chars[usize::from(c)];
                self.strings[s.0 as usize].atom = atom;
                s
            }
            None => self.put(len, atom, Text::Named),
        };
        let at = atom.0 as usize;
        if self.names.len() <= at {
            self.names
                .resize((at + 1).max(self.names.len() * 2), Str(NIL));
        }
        self.names[at] = s;
        s
    }

    #[inline]
    pub fn str_len(&self, s: Str) -> usize {
        self.strings[s.0 as usize].len as usize
    }
    /// The string's key, if it has been used as one.
    #[inline(always)]
    pub fn known_atom(&self, s: Str) -> Option<Atom> {
        let a = self.strings[s.0 as usize].atom;
        if a.is_none() {
            None
        } else {
            Some(a)
        }
    }
    /// The string as a property key.
    #[inline]
    pub fn str_atom(&mut self, s: Str) -> Atom {
        let a = self.strings[s.0 as usize].atom;
        if !a.is_none() {
            return a;
        }
        self.str_atom_slow(s)
    }
    fn str_atom_slow(&mut self, s: Str) -> Atom {
        self.flatten(s);
        let view = view_of(&self.strings, &self.atoms, s);
        // The view borrows the names, so a new name is added from a copy.
        let atom = match self.atoms.find(view) {
            Some(atom) => atom,
            None => match view {
                View::Latin1(v) => {
                    let v = v.to_vec();
                    self.atoms.intern(View::Latin1(&v))
                }
                View::Wide(v) => {
                    let v = v.to_vec();
                    self.atoms.intern(View::Wide(&v))
                }
            },
        };
        let cell = &mut self.strings[s.0 as usize];
        cell.atom = atom;
        if atom.index().is_none() && !matches!(cell.text, Text::Short(_)) {
            cell.text = Text::Named;
        }
        atom
    }

    /// The characters. Joins the string first when it is in pieces.
    #[inline]
    pub fn view(&mut self, s: Str) -> View<'_> {
        self.flatten(s);
        view_of(&self.strings, &self.atoms, s)
    }
    /// The characters of a string that is known to be in one piece: after
    /// [`Heap::flatten`], or a constant.
    #[inline]
    pub fn peek(&self, s: Str) -> View<'_> {
        view_of(&self.strings, &self.atoms, s)
    }
    #[inline(always)]
    pub fn flatten(&mut self, s: Str) {
        if let Text::Rope(..) = self.strings[s.0 as usize].text {
            self.join(s);
        }
    }
    #[inline(never)]
    fn join(&mut self, s: Str) {
        let len = self.str_len(s);
        // Pieces are taken from the right, because strings mostly grow there
        // and the stack then stays short.
        let mut wide = false;
        let mut stack = vec![s];
        let mut leaves = Vec::new();
        while let Some(at) = stack.pop() {
            if let Text::Rope(a, b) = self.strings[at.0 as usize].text {
                stack.push(a);
                stack.push(b);
            } else {
                wide |= matches!(view_of(&self.strings, &self.atoms, at), View::Wide(_));
                leaves.push(at);
            }
        }
        let text = if wide {
            let mut out: Vec<u16> = Vec::with_capacity(len);
            for &leaf in leaves.iter().rev() {
                match view_of(&self.strings, &self.atoms, leaf) {
                    View::Latin1(v) => out.extend(v.iter().map(|&b| u16::from(b))),
                    View::Wide(v) => out.extend_from_slice(v),
                }
            }
            Text::Wide(out.into_boxed_slice())
        } else {
            let mut out: Vec<u8> = Vec::with_capacity(len);
            for &leaf in leaves.iter().rev() {
                if let View::Latin1(v) = view_of(&self.strings, &self.atoms, leaf) {
                    out.extend_from_slice(v);
                }
            }
            Text::Latin1(out.into_boxed_slice())
        };
        self.charge(if wide { len * 2 } else { len });
        self.strings[s.0 as usize].text = text;
    }

    /// `a + b`. The caller has checked that the length is allowed.
    pub fn raw_concat(&mut self, a: Str, b: Str) -> Str {
        let (la, lb) = (self.str_len(a), self.str_len(b));
        if la == 0 {
            return b;
        }
        if lb == 0 {
            return a;
        }
        let len = la + lb;
        if len <= SHORT {
            if let (View::Latin1(x), View::Latin1(y)) =
                (self.peek_or_empty(a), self.peek_or_empty(b))
            {
                let mut short = [0; SHORT];
                short[..la].copy_from_slice(x);
                short[la..len].copy_from_slice(y);
                return self.put(len, Atom::NONE, Text::Short(short));
            }
        }
        self.put(len, Atom::NONE, Text::Rope(a, b))
    }
    /// A rope is always longer than [`SHORT`] unless it holds wide text.
    fn peek_or_empty(&self, s: Str) -> View<'_> {
        if let Text::Rope(..) = self.strings[s.0 as usize].text {
            View::Wide(&[])
        } else {
            self.peek(s)
        }
    }

    /// Units `from..to` as a string of their own, sharing the characters of a
    /// long one.
    pub fn raw_substring(&mut self, s: Str, from: usize, to: usize) -> Str {
        self.flatten(s);
        let len = to - from;
        if len == self.str_len(s) {
            return s;
        }
        if len < 32 {
            return match self.peek(s).slice(from, to) {
                View::Latin1(v) if v.len() == 1 => self.chars[usize::from(v[0])],
                View::Latin1(v) if v.len() <= SHORT => {
                    let mut short = [0; SHORT];
                    short[..v.len()].copy_from_slice(v);
                    self.put(len, Atom::NONE, Text::Short(short))
                }
                View::Latin1(v) => {
                    let text = Text::Latin1(v.into());
                    self.put(len, Atom::NONE, text)
                }
                View::Wide(v) => {
                    let v = v.to_vec();
                    self.raw_units(v)
                }
            };
        }
        if let View::Wide(v) = self.peek(s).slice(from, to) {
            // A narrow part of a wide string has to become narrow, or equal
            // strings would not look equal.
            if v.iter().all(|&u| u < 256) {
                let v = v.to_vec();
                return self.raw_units(v);
            }
        }
        let (base, at) = match self.strings[s.0 as usize].text {
            Text::Part(base, at) => (base, at),
            _ => (s, 0),
        };
        self.put(len, Atom::NONE, Text::Part(base, at + from as u32))
    }

    pub fn str_eq(&mut self, a: Str, b: Str) -> bool {
        if a == b {
            return true;
        }
        let (x, y) = (&self.strings[a.0 as usize], &self.strings[b.0 as usize]);
        if x.len != y.len {
            return false;
        }
        if !x.atom.is_none() && !y.atom.is_none() {
            return x.atom == y.atom;
        }
        let len = x.len as usize;
        self.work(len);
        self.flatten(a);
        self.flatten(b);
        self.peek(a).same(self.peek(b))
    }

    /// A string's text for the host, lone surrogates replaced.
    pub fn text(&mut self, s: Str) -> String {
        self.view(s).to_string_lossy()
    }

    // ---- Collecting ----

    pub fn marker(&self) -> Marker {
        let mut m = self.blank_marker();
        m.strings[..256].fill(true);
        m.values(&self.temps);
        for &s in &self.names {
            if s.0 != NIL {
                m.strings[s.0 as usize] = true;
            }
        }
        m
    }
    /// One that nothing has been marked in, not even what is always there.
    pub(crate) fn blank_marker(&self) -> Marker {
        Marker {
            objects: vec![false; self.objects.len()],
            strings: vec![false; self.strings.len()],
            scopes: vec![false; self.scopes.len()],
            bigs: vec![false; self.bigs.len()],
            shapes: vec![false; self.shapes.slots()],
            work: Vec::with_capacity(1024),
            waiting: QuickMap::default(),
            waited_for: Vec::new(),
            links: Vec::new(),
            met: Vec::new(),
            realms: Vec::new(),
            new_realms: Vec::new(),
        }
    }
    /// The bytes of what a marker has reached.
    pub(crate) fn weigh(&self, m: &Marker) -> usize {
        fn live<'a, T>(all: &'a [T], marks: &'a [bool]) -> impl Iterator<Item = &'a T> {
            all.iter().zip(marks).filter(|x| *x.1).map(|x| x.0)
        }
        let scope = |s: &Scope| std::mem::size_of::<Scope>() + s.rest().len() * 8;
        let big = |b: &BigCell| match b {
            BigCell::Used(n) => 48 + n.bit_length() as usize / 8,
            BigCell::Free(_) => 0,
        };
        live(&self.objects, &m.objects)
            .map(Object::bytes)
            .chain(live(&self.strings, &m.strings).map(StrCell::bytes))
            .chain(live(&self.scopes, &m.scopes).map(scope))
            .chain(live(&self.bigs, &m.bigs).map(big))
            .sum()
    }

    /// Follows everything reachable from what the marker holds.
    pub fn mark(&self, m: &mut Marker) {
        while let Some(v) = m.work.pop() {
            #[cfg(debug_assertions)]
            let before = m.work.len();
            match v.unpack() {
                V::Object(o) => {
                    self.trace_object(o, m);
                    // Registers that are out of use may still hold what is
                    // gone, also those of a generator that waits, but nothing
                    // else that is alive may lead there.
                    #[cfg(debug_assertions)]
                    for v in &m.work[before..] {
                        if matches!(self.obj(o).kind, Kind::Generator(_)) {
                            break;
                        }
                        let gone = match v.unpack() {
                            V::Object(x) => self
                                .objects
                                .get(x.0 as usize)
                                .is_none_or(|o| matches!(o.kind, Kind::Free)),
                            V::String(x) => {
                                let s = self.strings.get(x.0 as usize);
                                s.is_none_or(|s| matches!(s.text, Text::Free(_)))
                            }
                            _ => false,
                        };
                        let kind = std::mem::discriminant(&self.obj(o).kind);
                        assert!(!gone, "a live object ({kind:?}) leads to one that is gone");
                    }
                }
                V::String(s) => match self.strings[s.0 as usize].text {
                    Text::Rope(a, b) => {
                        self.follow(&[a.into(), b.into()], m);
                    }
                    Text::Part(base, _) => self.follow(&[base.into()], m),
                    _ => {}
                },
                _ => {
                    if let Some(e) = v.as_env() {
                        let scope = self.env(e);
                        m.env(scope.parent);
                        self.follow(&scope.first, m);
                        self.follow(scope.rest(), m);
                    }
                }
            }
        }
    }

    /// Like [`Marker::values`], for the most of them. Text in one piece leads
    /// to nothing else, so it is not looked at a second time.
    #[inline(always)]
    fn follow(&self, vs: &[Value], m: &mut Marker) {
        for &v in vs {
            if v.is_object() {
                m.object(Obj(v.object_place() as u32));
            } else if let Some(s) = v.as_string() {
                if let Some(seen @ false) = m.strings.get_mut(s.0 as usize) {
                    *seen = true;
                    let text = &self.strings[s.0 as usize].text;
                    if matches!(text, Text::Rope(..) | Text::Part(..)) {
                        m.work.push(v);
                    }
                }
            } else if v.is_heap() {
                m.value(v);
            }
        }
    }
    fn trace_object(&self, at: Obj, m: &mut Marker) {
        let o = &self.objects[at.0 as usize];
        if matches!(o.kind, Kind::Free) {
            return;
        }
        // The prototype comes with the shape, so one object is enough to
        // reach it.
        if let Some(live @ false) = m.shapes.get_mut(o.shape.0 as usize) {
            *live = true;
            m.object(self.shapes.proto(o.shape));
        }
        m.reach_realm(o.realm);
        if let Some(true) = m.waited_for.get(at.0 as usize) {
            m.wake(at);
        }
        self.follow(&o.inline, m);
        if let Some(rest) = &o.rest {
            self.follow(&rest.over, m);
            self.follow(&rest.elems, m);
            if let Some(sparse) = &rest.sparse {
                for e in sparse.values() {
                    m.value(e.value);
                }
            }
        }
        match &o.kind {
            Kind::Array(_) => {}
            Kind::Plain(v) => self.follow(&[*v], m),
            Kind::WeakMap(w) => m.weak(w.entries.iter().map(|(&k, &v)| (k, v))),
            Kind::Closure { env, home, .. } => {
                m.env(*env);
                m.object(*home);
            }
            Kind::NativeWith(b) => m.values(&b.1),
            Kind::Bound(b) => b.trace(m),
            Kind::MappedArguments(b) => b.trace(m),
            Kind::StringObject(s) => m.value((*s).into()),
            Kind::BigIntObject(b) => m.value((*b).into()),
            Kind::RegExp(b) => b.trace(m),
            Kind::Map(b) | Kind::Set(b) => b.trace(m),
            Kind::Finalization(b) => {
                m.value(b.cleanup);
                for c in &b.cells {
                    m.value(c.1);
                }
            }
            Kind::Typed(b) | Kind::DataView(b) => m.object(b.buffer),
            Kind::Promise(b) => b.trace(m),
            Kind::Proxy(b) => {
                m.object(b.target);
                m.object(b.handler);
            }
            Kind::Iter(b) => b.trace(m),
            Kind::Generator(b) => b.trace(m),
            Kind::ForIn(b) => m.object(b.object),
            Kind::Namespace(b) => b.trace(m),
            Kind::Dispose(b) => b.trace(m),
            Kind::Host(b) => {
                b.trace(m);
                m.met.push((at, 0));
            }
            Kind::Page { id, .. } => m.met.push((at, *id)),
            Kind::Error(e) => {
                if let Some(b) = &e.host {
                    b.trace(m);
                }
            }
            _ => {}
        }
    }

    /// Empties every place the marker did not reach and counts what is left.
    /// Returns the finalization registries with something to say, as (object
    /// number, held value).
    pub fn sweep(&mut self, m: &Marker, sweep_shapes: bool) -> Vec<(Obj, Value)> {
        self.collections += 1;
        let mut bytes = 0;
        let mut finished = Vec::new();
        // From the end, so that the first places are the first to be used
        // again and the last ones can be given back.
        let last = m.objects.iter().rposition(|&live| live);
        let behind = self.objects.get(last.map_or(0, |at| at + 1)..);
        let mut gone = behind.is_some_and(|o| o.iter().any(|o| o.has(flag::PROTOTYPE)));
        shorten(&mut self.objects, last);
        self.free_object = NIL;
        for (i, live) in m.objects[..self.objects.len()].iter().enumerate().rev() {
            if !live {
                let o = &mut self.objects[i];
                if !matches!(o.kind, Kind::Free) {
                    gone |= o.has(flag::PROTOTYPE);
                    if let Some(mut rest) = o.rest.take() {
                        if self.spare.len() < SPARE
                            && rest.elems.capacity() <= SMALL
                            && rest.over.capacity() <= SMALL
                        {
                            rest.elems.clear();
                            rest.over.clear();
                            rest.sparse = None;
                            self.spare.push(rest);
                        }
                    }
                    *o = Object::new(ShapeId::NONE, Kind::Free);
                }
                o.shape = ShapeId(self.free_object);
                self.free_object = i as u32;
                continue;
            }
            let o = &mut self.objects[i];
            match &mut o.kind {
                Kind::WeakMap(w) | Kind::WeakSet(w) => w.entries.retain(|k, _| m.is_live(*k)),
                Kind::WeakRef(target) => {
                    if target.is_some_and(|k| !m.is_live(k)) {
                        *target = None;
                    }
                }
                Kind::Finalization(f) => f.cells.retain_mut(|c| {
                    if c.2.is_some_and(|t| !m.is_live(t)) {
                        c.2 = None;
                    }
                    let live = m.is_live(c.0);
                    if !live {
                        finished.push((Obj(i as u32), c.1));
                    }
                    live
                }),
                _ => {}
            }
            bytes += o.bytes();
        }
        let last = m.strings.iter().rposition(|&live| live);
        shorten(&mut self.strings, last);
        self.free_string = NIL;
        for (i, live) in m.strings[..self.strings.len()].iter().enumerate().rev() {
            let s = &mut self.strings[i];
            if *live {
                bytes += s.bytes();
            } else {
                *s = StrCell {
                    len: 0,
                    atom: Atom::NONE,
                    text: Text::Free(self.free_string),
                };
                self.free_string = i as u32;
            }
        }
        self.free_scopes.clear();
        let last = m.scopes.iter().rposition(|&live| live);
        shorten(&mut self.scopes, last);
        for (i, live) in m.scopes[..self.scopes.len()].iter().enumerate().rev() {
            let s = &mut self.scopes[i];
            if *live {
                bytes += std::mem::size_of::<Scope>() + s.rest().len() * 8;
            } else {
                s.rest = None;
                s.first = [Value::EMPTY; VARS];
                s.parent = Env::NONE;
                self.free_scopes.push(i as u32);
            }
        }
        for (i, live) in m.bigs.iter().enumerate() {
            match &self.bigs[i] {
                BigCell::Used(n) if *live => bytes += 48 + n.bit_length() as usize / 8,
                BigCell::Used(_) => {
                    self.bigs[i] = BigCell::Free(self.free_big);
                    self.free_big = i as u32;
                }
                BigCell::Free(_) => {}
            }
        }
        if sweep_shapes {
            self.shapes.sweep(&m.shapes);
        } else if gone {
            // The next prototype in the same place gets the same shapes, and
            // must not be taken for the old one by places that remember that.
            self.shapes.epoch = self.shapes.epoch.wrapping_add(1);
        }
        self.names_counted = self.atoms.bytes;
        self.bytes = bytes + self.atoms.bytes + self.shapes.bytes();
        finished
    }
}

#[inline(always)]
fn view_of<'a>(strings: &'a [StrCell], atoms: &'a Atoms, s: Str) -> View<'a> {
    let cell = &strings[s.0 as usize];
    match &cell.text {
        Text::Short(b) => View::Latin1(&b[..cell.len as usize]),
        Text::Latin1(b) => View::Latin1(b),
        Text::Wide(b) => View::Wide(b),
        Text::Named => atoms.string(cell.atom).view(),
        Text::Part(base, at) => {
            let (from, to) = (*at as usize, (*at + cell.len) as usize);
            match &strings[base.0 as usize].text {
                Text::Latin1(b) => View::Latin1(&b[from..to]),
                Text::Wide(b) => View::Wide(&b[from..to]),
                Text::Named => atoms
                    .string(strings[base.0 as usize].atom)
                    .view()
                    .slice(from, to),
                Text::Short(b) => View::Latin1(&b[from..to]),
                _ => View::Latin1(b""),
            }
        }
        Text::Rope(..) | Text::Free(_) => View::Latin1(b""),
    }
}

// Every object is looked at through a table, so their size is what decides
// how much of the reader's small caches they fill.
const _: () = assert!(std::mem::size_of::<Object>() == 64);
const _: () = assert!(std::mem::size_of::<Scope>() <= 40);

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    #[test]
    fn a_prototype_that_is_gone_is_not_taken_for_the_next_one_in_its_place() {
        let mut vm = Vm::new(Limits::default());
        let round = "
            globalThis.read ??= o => o.constructor;
            globalThis.good ??= 0;
            (function () {
                for (let i = 0; i < 4; i++) {
                    const F = function () {};
                    good += read(new F) === F;
                }
            })();
            good";
        for i in 1..=40 {
            let got = vm.eval_script(round, "test").ok();
            assert_eq!(got.and_then(|v| v.as_int()), Some(i * 4));
            vm.collect_garbage();
        }
    }
}
