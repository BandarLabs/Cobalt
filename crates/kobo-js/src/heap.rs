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
use crate::blocks::{Block, Blocks};
use crate::data::{Kind, Sparse, Trace, WeakKey};
use crate::realm::RealmId;
use crate::shape::{QuickMap, ShapeId, Shapes};
use crate::value::{Big, Env, Obj, Str, Value, V};

/// Up to this many elements a list has in its block, where others have the
/// values of their names.
pub const INSIDE: usize = 7;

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
    /// The same on what cannot be called: a host's object that is never closed
    /// to new properties. When it is the global object of its realm it also has
    /// numbered places of its own; see [`crate::vm::Vm::places`].
    pub const OPEN_ENDED: u16 = CLASS;
    /// The prototype cannot be changed.
    pub const FIXED_PROTO: u16 = 2048;
    /// A list without named properties whose elements, up to
    /// [`super::INSIDE`] of them, are in its block. Their count is in the
    /// three bits below this one.
    pub const INSIDE: u16 = 1 << 15;
    /// The same place in a function, which is no array, says that its home
    /// object is in [`super::Heap::home`].
    pub const HOME: u16 = FIXED_LENGTH;
}
const COUNT: u32 = 12;
const ONE: u16 = 1 << COUNT;

/// What all objects have. A page makes a million of them, so it is as small as
/// it can be, and the values lie elsewhere.
#[repr(C)]
pub struct Object {
    pub shape: ShapeId,
    pub flags: u16,
    /// The realm it was made in.
    pub realm: RealmId,
    /// Where the values of its named properties are, or the elements of a
    /// short list.
    pub(crate) block: Block,
    rest: Option<Box<Rest>>,
    pub kind: Kind,
}

/// What only some objects have. An object without it reads as if everything
/// in it were empty, and gets it when something is to be written.
#[derive(Default)]
pub struct Rest {
    /// Index properties from 0 without gaps in the table (holes are
    /// [`Value::EMPTY`]), all plain writable values, unless the flags above
    /// say otherwise. They are reached through [`Ob::elems`], as a short list
    /// has them elsewhere.
    elems: Vec<Value>,
    /// When present, holds every index property and `elems` is empty.
    pub sparse: Option<Box<Sparse>>,
}
// Once the elements live outside the object, the inline count is unused.
// Its low bit marks a queue. Keep the offset in the first vacated slot so
// ordinary objects and short lists cost no extra bytes on a reader.
impl Rest {
    #[inline(always)]
    fn start(&self, flags: u16) -> usize {
        if flags & ONE == 0 {
            return 0;
        }
        self.queue_start()
    }
    #[cold]
    fn queue_start(&self) -> usize {
        self.elems[0].as_int().expect("dense queue offset") as usize
    }
    fn compact(&mut self, flags: &mut u16) {
        if *flags & ONE != 0 {
            let n = self.start(*flags);
            self.elems.drain(..n);
            *flags &= !ONE;
        }
    }
}
static NO_REST: Rest = Rest {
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

impl Object {
    #[inline(always)]
    pub fn new(shape: ShapeId, kind: Kind) -> Object {
        Object {
            shape,
            flags: 0,
            realm: 0,
            block: Block::NONE,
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
    /// How many elements its block holds.
    #[inline(always)]
    fn inside(&self) -> usize {
        (self.flags >> COUNT & 7) as usize
    }
    #[inline(always)]
    fn count(&mut self, n: usize) {
        self.flags = self.flags & !(7 << COUNT) | (n as u16) << COUNT;
    }
    /// For how many elements there is memory outside its block.
    pub fn room(&self) -> usize {
        self.rest.as_ref().map_or(0, |rest| rest.elems.capacity())
    }
    #[inline]
    pub fn sparse_mut(&mut self) -> Option<&mut Sparse> {
        self.rest.as_mut()?.sparse.as_deref_mut()
    }
    /// Holds every index property in a table from now on, or no longer.
    pub fn set_sparse(&mut self, sparse: Option<Box<Sparse>>) {
        if sparse.is_some() || self.rest.is_some() {
            self.rest.get_or_insert_default().sparse = sparse;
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
                + r.elems.capacity() * 8
                + r.sparse.as_ref().map_or(0, |s| 32 + s.len() * 24)
        });
        std::mem::size_of::<Object>() + rest + extra
    }
}

/// An object to be read, together with the table that its values are in.
#[derive(Clone, Copy)]
pub struct Ob<'a> {
    pub head: &'a Object,
    blocks: &'a Blocks,
}
impl std::ops::Deref for Ob<'_> {
    type Target = Object;
    #[inline(always)]
    fn deref(&self) -> &Object {
        self.head
    }
}
impl<'a> Ob<'a> {
    /// Where slot `i` is in the table of values, unless it is a thin one.
    #[inline(always)]
    pub(crate) fn place(self, i: u32) -> usize {
        self.head.block.start() + i as usize
    }
    #[inline(always)]
    pub fn slot(self, i: u32) -> Value {
        self.blocks.get(self.head.block, i as usize)
    }
    /// The same when it is known whether there are two to a place.
    #[inline(always)]
    pub(crate) fn wide_slot(self, i: u32) -> Value {
        let v = self.blocks.values.get(self.place(i));
        v.copied().unwrap_or(Value::UNDEFINED)
    }
    #[inline(always)]
    pub(crate) fn thin_slot(self, i: u32) -> Value {
        self.blocks.get_thin(self.head.block, i as usize)
    }
    #[inline(always)]
    pub(crate) fn is_thin(self) -> bool {
        self.head.block.is_thin()
    }
    /// Index properties from 0 without gaps in the table (holes are
    /// [`Value::EMPTY`]).
    #[inline(always)]
    pub fn elems(self) -> &'a [Value] {
        match &self.head.rest {
            Some(rest) => &rest.elems[rest.start(self.head.flags)..],
            None => {
                let at = self.head.block.start();
                let all = self.blocks.values.get(at..at + self.head.inside());
                all.unwrap_or(&[])
            }
        }
    }
    /// Dense element `i`, unless it is a hole or not there.
    #[inline(always)]
    pub fn elem(self, i: usize) -> Option<Value> {
        let v = *self.elems().get(i)?;
        if v.is_empty() {
            return None;
        }
        Some(v)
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
    /// The values of the objects.
    pub(crate) blocks: Blocks,
    /// The objects that methods were written in, for those that ask: few do,
    /// and for them alone all objects would be longer.
    homes: QuickMap<u32, Obj>,
    /// Memory is short, so the next collection puts values two to a place.
    pub(crate) is_short: bool,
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

/// What keeps the values of an object from being put two to a place: it is a
/// list, or many objects read what it has. One that is so already has no room.
const UNFIT: u16 = flag::INSIDE | flag::PROTOTYPE;
/// Nor is it done for so few.
const SMALLEST: usize = 3;

impl Heap {
    pub fn new() -> Heap {
        let mut heap = Heap {
            objects: Vec::with_capacity(4096),
            free_object: NIL,
            spare: Vec::new(),
            blocks: Blocks::new(),
            homes: QuickMap::default(),
            is_short: false,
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
    /// The same with room for the names that objects which began like this one
    /// came to have, for a constructor to fill.
    #[inline(always)]
    pub(crate) fn plain_to_fill(&mut self, shape: ShapeId) -> Obj {
        let o = self.plain(shape);
        let n = self.shapes.reach(shape) as usize;
        if n > 0 {
            let block = self.blocks.take(n);
            self.charge(self.blocks.room(block) * 8);
            self.objects[o.0 as usize].block = block;
        }
        o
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
    pub fn obj(&self, o: Obj) -> Ob<'_> {
        Ob {
            head: &self.objects[o.0 as usize],
            blocks: &self.blocks,
        }
    }
    /// The object in a place that may be none, as that of any value is.
    #[inline(always)]
    pub(crate) fn at(&self, place: usize) -> Option<Ob<'_>> {
        let head = self.objects.get(place)?;
        Some(Ob {
            head,
            blocks: &self.blocks,
        })
    }
    /// Only what is not in its block, for as long as the heap is not changed.
    #[inline(always)]
    pub fn head(&self, o: Obj) -> &Object {
        &self.objects[o.0 as usize]
    }
    /// To change what is not in its block.
    #[inline(always)]
    pub fn obj_mut(&mut self, o: Obj) -> &mut Object {
        &mut self.objects[o.0 as usize]
    }

    /// Where `super` begins to look in this function.
    pub(crate) fn home(&self, f: Obj) -> Option<Obj> {
        let ob = self.head(f);
        if !ob.has(flag::HOME) || !matches!(ob.kind, Kind::Closure { .. }) {
            return None;
        }
        self.homes.get(&f.0).copied()
    }
    pub(crate) fn set_home(&mut self, f: Obj, home: Obj) {
        self.obj_mut(f).flags |= flag::HOME;
        self.homes.insert(f.0, home);
        self.note(16);
    }

    /// Writes a slot the object has. Places in the program remember what they
    /// found in prototypes, so they are told when an object there is replaced.
    #[inline]
    pub fn set_slot(&mut self, o: Obj, i: u32, v: Value) {
        let ob = self.obj(o);
        if ob.has(flag::PROTOTYPE) && ob.slot(i).is_object() {
            self.shapes.epoch = self.shapes.epoch.wrapping_add(1);
        }
        self.write_slot(o.0 as usize, i, v);
    }
    /// The same for an object known to be nobody's prototype.
    #[inline(always)]
    pub(crate) fn write_slot(&mut self, place: usize, i: u32, v: Value) {
        let Some(ob) = self.at(place) else {
            return;
        };
        if ob.is_thin() {
            return self.write_thin(place, i, v);
        }
        let at = ob.place(i);
        self.write_at(at, v);
    }
    #[inline(never)]
    fn write_thin(&mut self, place: usize, i: u32, v: Value) {
        if !self
            .blocks
            .put_thin(self.objects[place].block, i as usize, v)
        {
            self.widen(place, 0);
            self.write_slot(place, i, v);
        }
    }
    /// Gives each value of an object a place of its own again, and room for
    /// so many.
    fn widen(&mut self, place: usize, n: usize) {
        let ob = &mut self.objects[place];
        let before = self.blocks.places(ob.block);
        ob.block = self.blocks.widen(ob.block, n);
        let more = self.blocks.room(ob.block) - before;
        self.charge(more * 8);
    }
    /// Writes to a [`Ob::place`].
    #[inline(always)]
    pub(crate) fn write_at(&mut self, at: usize, v: Value) {
        if let Some(place) = self.blocks.values.get_mut(at) {
            *place = v;
        }
    }
    /// Puts a value in the slot of `o` after the last it has.
    #[inline(always)]
    pub(crate) fn add_slot(&mut self, o: Obj, i: u32, v: Value) {
        let ob = &self.objects[o.0 as usize];
        if ob.has(flag::INSIDE) || !self.blocks.put_with_room(ob.block, i as usize, v) {
            self.add_far_slot(o, i, v);
        }
    }
    #[inline(never)]
    pub(crate) fn add_far_slot(&mut self, o: Obj, i: u32, v: Value) {
        self.make_room(o, i);
        self.write_slot(o.0 as usize, i, v);
    }
    /// As much as the last object that began like this one came to have, so
    /// that none is moved again and again or keeps room for nothing.
    fn make_room(&mut self, o: Obj, i: u32) {
        if self.head(o).has(flag::INSIDE) {
            self.spill(o);
        } else if self.obj(o).is_thin() {
            self.widen(o.0 as usize, i as usize + 1);
        }
        let (shape, block) = (self.head(o).shape, self.head(o).block);
        let (n, before) = (i as usize + 1, self.blocks.room(block));
        if n <= before {
            return;
        }
        let wanted = self.shapes.reach(shape) as usize;
        // One that has more than any before it may well get still more.
        let more = if n > 16 { n + n / 2 } else { n };
        let room = if wanted > n { wanted } else { more };
        let block = self.blocks.grow(block, room);
        self.charge((self.blocks.room(block) - before) * 8);
        self.obj_mut(o).block = block;
    }
    /// Moves the elements out of the block, which is for names from then on.
    #[inline(never)]
    fn spill(&mut self, o: Obj) {
        let elems = self.obj(o).elems().to_vec();
        let ob = &mut self.objects[o.0 as usize];
        ob.flags &= !(flag::INSIDE | 7 << COUNT);
        let block = std::mem::replace(&mut ob.block, Block::NONE);
        if !elems.is_empty() {
            let more = std::mem::size_of::<Rest>() + elems.capacity() * 8;
            ob.rest.get_or_insert_default().elems = elems;
            self.charge(more);
        }
        self.blocks.give(block);
    }
    /// Gives an object that is being made the values of its names.
    #[inline(always)]
    pub(crate) fn make_slots(&mut self, o: &mut Object, all: impl ExactSizeIterator<Item = Value>) {
        o.block = self.blocks.take_with(all.len(), all);
        self.charge(self.blocks.room(o.block) * 8);
    }
    /// The object keeps these of its slots, one after the other.
    pub fn keep_slots(&mut self, o: Obj, keep: &[u32]) {
        let ob = self.obj(o);
        if ob.has(flag::INSIDE) {
            return;
        }
        let values: Vec<Value> = keep.iter().map(|&i| ob.slot(i)).collect();
        let block = self.blocks.take_with(values.len(), values.into_iter());
        let ob = self.obj_mut(o);
        let old = std::mem::replace(&mut ob.block, block);
        self.blocks.give(old);
    }

    /// The elements to change, as long as there are as many afterwards.
    #[inline(always)]
    pub fn elems_in_place(&mut self, o: Obj) -> &mut [Value] {
        let ob = &mut self.objects[o.0 as usize];
        let (at, inside) = (ob.block.start(), ob.inside());
        match &mut ob.rest {
            Some(rest) => {
                let start = rest.start(ob.flags);
                &mut rest.elems[start..]
            }
            None => {
                let all = self.blocks.values.get_mut(at..at + inside);
                all.unwrap_or_default()
            }
        }
    }
    /// Adds the element behind the last one of a plain list that has room for
    /// it, and tells whether it could. `bars` are the flags that forbid it.
    #[inline(always)]
    pub(crate) fn add_behind(&mut self, place: usize, i: usize, v: Value, bars: u16) -> bool {
        let bare = self.known_bare();
        let Some(ob) = self.objects.get_mut(place) else {
            return false;
        };
        if ob.flags & bars != 0 || bare != Some(ob.shape) {
            return false;
        }
        let inside = ob.inside();
        let Kind::Array(n) = &mut ob.kind else {
            return false;
        };
        if i > *n as usize {
            return false;
        }
        if let Some(rest) = &mut ob.rest {
            let has_room = rest.elems.len() - rest.start(ob.flags) == i
                && rest.elems.len() < rest.elems.capacity();
            if !has_room || rest.sparse.is_some() {
                return false;
            }
            rest.elems.push(v);
        } else {
            if inside != i || ob.flags & flag::INSIDE == 0 || i >= self.blocks.room(ob.block) {
                return false;
            }
            ob.flags += ONE;
            self.blocks.values[ob.block.start() + i] = v;
        }
        *n = (*n).max(i as u32 + 1);
        true
    }
    /// A dense element to write to, a hole included.
    #[inline(always)]
    pub fn elem_mut(&mut self, o: Obj, i: usize) -> Option<&mut Value> {
        self.elems_in_place(o).get_mut(i)
    }
    /// Gives the object these elements in place of those it has.
    fn put_elems(&mut self, o: Obj, elems: Vec<Value>) {
        self.cut_elems(o, 0);
        let ob = &mut self.objects[o.0 as usize];
        if ob.has(flag::INSIDE) && ob.rest.is_none() && elems.len() <= INSIDE {
            let old = std::mem::replace(&mut ob.block, Block::NONE);
            self.blocks.give(old);
            let block = self.blocks.take_with(elems.len(), elems.iter().copied());
            let ob = &mut self.objects[o.0 as usize];
            ob.block = block;
            ob.count(elems.len());
            return;
        }
        if ob.has(flag::INSIDE) {
            self.spill(o);
        }
        let ob = &mut self.objects[o.0 as usize];
        ob.rest.get_or_insert_default().elems = elems;
    }
    /// All the elements, which the object no longer has then.
    pub fn take_elems(&mut self, o: Obj) -> Vec<Value> {
        if self.head(o).has(flag::INSIDE) {
            self.spill(o);
        }
        let ob = &mut self.objects[o.0 as usize];
        let Some(rest) = &mut ob.rest else {
            return Vec::new();
        };
        rest.compact(&mut ob.flags);
        std::mem::take(&mut rest.elems)
    }
    /// Keeps only the first `n`.
    pub fn cut_elems(&mut self, o: Obj, n: usize) {
        let ob = &mut self.objects[o.0 as usize];
        let inside = ob.inside();
        if let Some(rest) = &mut ob.rest {
            if n == 0 {
                ob.flags &= !ONE;
            } else {
                rest.compact(&mut ob.flags);
            }
            rest.elems.truncate(n);
            if rest.elems.capacity() > 1024 && rest.elems.len() < rest.elems.capacity() / 4 {
                rest.elems.shrink_to_fit();
            }
        } else if n < inside {
            ob.count(n);
            let at = ob.block.start();
            self.blocks.values[at + n..at + inside].fill(Value::UNDEFINED);
        }
    }
    #[inline]
    pub fn pop_elem(&mut self, o: Obj) -> Option<Value> {
        let ob = &mut self.objects[o.0 as usize];
        if let Some(rest) = &mut ob.rest {
            let v = rest.elems.pop();
            if ob.flags & ONE != 0 && rest.elems.len() == rest.start(ob.flags) {
                rest.elems.clear();
                ob.flags &= !ONE;
            }
            return v;
        }
        let last = ob.inside().checked_sub(1)?;
        ob.flags -= ONE;
        let place = self.blocks.values.get_mut(ob.block.start() + last)?;
        Some(std::mem::take(place))
    }
    pub fn shift_elem(&mut self, o: Obj) -> Option<Value> {
        let ob = &mut self.objects[o.0 as usize];
        if let Some(rest) = &mut ob.rest {
            let at = rest.start(ob.flags);
            if rest.elems.len() - at >= 64 && at < i32::MAX as usize {
                // Clear removed references before the next collection. Moving
                // only after half the slots are free makes a full drain linear.
                let first = std::mem::take(&mut rest.elems[at]);
                ob.flags |= ONE;
                rest.elems[0] = Value::int((at + 1) as i32);
                if at + 1 >= rest.elems.len() / 2 {
                    let moved = rest.elems.len() - at - 1;
                    rest.compact(&mut ob.flags);
                    self.work(moved);
                }
                return Some(first);
            }
        }
        let elems = self.elems_in_place(o);
        let first = *elems.first()?;
        elems.copy_within(1.., 0);
        self.pop_elem(o);
        Some(first)
    }
    /// Writes element `i` when that is a hole, or the next one and there is
    /// room for it.
    #[inline(always)]
    pub(crate) fn append_elem(&mut self, o: Obj, i: usize, v: Value) -> bool {
        let ob = &mut self.objects[o.0 as usize];
        if let Some(rest) = &mut ob.rest {
            if rest.elems.len() - rest.start(ob.flags) == i
                && rest.elems.len() < rest.elems.capacity()
                && rest.sparse.is_none()
            {
                rest.elems.push(v);
                return true;
            }
        } else if ob.inside() == i && ob.has(flag::INSIDE) && i < self.blocks.room(ob.block) {
            ob.flags += ONE;
            self.blocks.values[ob.block.start() + i] = v;
            return true;
        }
        let Some(place) = self.elem_mut(o, i) else {
            return false;
        };
        *place = v;
        true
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
        if ob.has(flag::INSIDE) && inside < INSIDE {
            let (block, room) = (ob.block, self.blocks.room(ob.block));
            ob.flags += ONE;
            if inside == room {
                // To three and seven.
                let block = self.blocks.grow(block, if room < 3 { 3 } else { INSIDE });
                self.charge((self.blocks.room(block) - room) * 8);
                self.objects[o.0 as usize].block = block;
            }
            self.write_slot(o.0 as usize, inside as u32, v);
            return;
        }
        if ob.rest.is_none() {
            let mut rest = self.take_rest();
            let ob = &mut self.objects[o.0 as usize];
            ob.flags &= !(flag::INSIDE | 7 << COUNT);
            if inside > 0 {
                let block = std::mem::replace(&mut ob.block, Block::NONE);
                rest.elems.reserve_exact(2 * INSIDE);
                rest.elems
                    .extend_from_slice(&self.blocks.all(block)[..inside]);
                self.blocks.give(block);
                self.charge(std::mem::size_of::<Rest>() + rest.elems.capacity() * 8);
            }
            self.objects[o.0 as usize].rest = Some(rest);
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
        if self.head(o).has(flag::INSIDE) {
            self.spill(o);
        }
        let ob = &mut self.objects[o.0 as usize];
        let rest = ob.rest.get_or_insert_default();
        rest.compact(&mut ob.flags);
        &mut rest.elems
    }
    /// Gives an object these elements in place of those it has.
    pub fn give_elems(&mut self, o: Obj, elems: Vec<Value>) {
        self.first_elem(o);
        self.put_elems(o, elems);
    }
    /// Adds holes until there are `n` elements.
    pub(crate) fn pad_elems(&mut self, o: Obj, n: usize) {
        self.first_elem(o);
        let (have, before) = (self.obj(o).elems().len(), self.head(o).room());
        let ob = self.head(o);
        if n <= INSIDE && ob.has(flag::INSIDE) {
            let room = self.blocks.room(ob.block);
            if n > room {
                let block = self.blocks.grow(ob.block, n);
                self.charge((n - room) * 8);
                self.obj_mut(o).block = block;
            }
            for i in have..n {
                self.write_slot(o.0 as usize, i as u32, Value::EMPTY);
            }
            self.obj_mut(o).count(n.max(have));
            return;
        }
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
            let ob = self.obj(p);
            if ob.has(flag::EXOTIC) || !ob.elems().is_empty() || ob.sparse.is_some() {
                return false;
            }
            let ob = &mut self.objects[p.0 as usize];
            // Without room for elements it cannot get any without a word.
            if let Some(rest) = &mut ob.rest {
                ob.flags &= !ONE;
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
        if n <= INSIDE && o.has(flag::INSIDE) {
            o.block = self.blocks.take_with(n, all);
            o.count(n);
            self.charge(n * 8);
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

    /// The same with elements that are in a list already.
    #[inline]
    pub(crate) fn hold(&mut self, o: &mut Object, elems: Vec<Value>) {
        if elems.len() <= INSIDE {
            return self.fill(o, elems.into_iter());
        }
        self.note(elems.capacity() * 8);
        o.flags &= !flag::INSIDE;
        o.rest.get_or_insert_default().elems = elems;
    }
    /// Gives an object without properties the shape of another and the values
    /// that go with it, so many.
    pub(crate) fn copy_slots(&mut self, to: Obj, from: Obj, count: u32) {
        let shape = self.head(from).shape;
        let (old, from, n) = (self.head(to).block, self.head(from).block, count as usize);
        let block = self.blocks.copy(old, from, n, n);
        self.charge(self.blocks.room(block) * 8);
        let ob = self.obj_mut(to);
        ob.shape = shape;
        ob.block = block;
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
    /// Descend through a short path to the piece containing one code unit.
    /// Bound the walk for repeated indexing into a long chain of appends.
    fn piece(&mut self, mut s: Str, mut i: usize) -> (Str, usize) {
        let whole = (s, i);
        for _ in 0..40 {
            let Text::Rope(left, right) = self.strings[s.0 as usize].text else {
                return (s, i);
            };
            let split = self.str_len(left);
            if i < split {
                s = left;
            } else {
                i -= split;
                s = right;
            }
        }
        // Flatten the original root once. Keeping the prefix of a long
        // append chain split would repeat that walk for every next read.
        self.flatten(whole.0);
        whole
    }

    #[inline]
    pub(crate) fn unit_at(&mut self, s: Str, i: usize) -> u16 {
        if !matches!(self.strings[s.0 as usize].text, Text::Rope(..)) {
            return self.peek(s).at(i);
        }
        let (part, offset) = self.piece(s, i);
        self.peek(part).at(offset)
    }

    #[inline(never)]
    fn join(&mut self, s: Str) {
        let len = self.str_len(s);
        // A doubled string may represent millions of identical leaves.
        // Copy one unit into the final buffer, even when the unit itself is
        // a rope. Joining it separately would keep a second buffer alive.
        let mut unit = s;
        let mut doublings = 0;
        while let Text::Rope(a, b) = self.strings[unit.0 as usize].text {
            if a != b {
                break;
            }
            unit = a;
            doublings += 1;
        }
        fn finish<T: Copy>(mut out: Vec<T>, doublings: usize) -> Box<[T]> {
            for _ in 0..doublings {
                out.extend_from_within(..);
            }
            out.into_boxed_slice()
        }
        // Pieces are taken from the right, because strings mostly grow there
        // and the stack then stays short.
        let mut wide = false;
        let mut stack = vec![unit];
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
            Text::Wide(finish(out, doublings))
        } else {
            let mut out: Vec<u8> = Vec::with_capacity(len);
            for &leaf in leaves.iter().rev() {
                if let View::Latin1(v) = view_of(&self.strings, &self.atoms, leaf) {
                    out.extend_from_slice(v);
                }
            }
            Text::Latin1(finish(out, doublings))
        };
        self.charge(if wide { len * 2 } else { len });
        self.strings[s.0 as usize].text = text;
    }

    /// Keys such as "item" + i often fit in one cell. Write the digits
    /// directly into the result without allocating a separate JS string.
    pub(crate) fn short_with_int(&mut self, prefix: Str, n: i32) -> Option<Str> {
        if self.str_len(prefix) >= SHORT {
            return None;
        }
        let View::Latin1(text) = self.peek_or_empty(prefix) else {
            return None;
        };
        let mut buf = [0; 12];
        let digits = crate::number::write_int(n, &mut buf).as_bytes();
        let len = text.len() + digits.len();
        if len > SHORT {
            return None;
        }
        let mut out = [0; SHORT];
        out[..text.len()].copy_from_slice(text);
        out[text.len()..len].copy_from_slice(digits);
        Some(self.put(len, Atom::NONE, Text::Short(out)))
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
        if to == from + 1 && matches!(self.strings[s.0 as usize].text, Text::Rope(..)) {
            let unit = self.unit_at(s, from);
            return match u8::try_from(unit) {
                Ok(b) => self.char(b),
                Err(_) => self.raw_units(vec![unit]),
            };
        }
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
        // Flat strings have no outgoing references. Mark them immediately,
        // just as for fields of an object, without growing the work list.
        self.follow(&self.temps, &mut m);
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
            .map(|o| o.bytes() + self.blocks.places(o.block) * 8)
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
    pub(crate) fn follow(&self, vs: &[Value], m: &mut Marker) {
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
    /// How many values an object has in its block.
    #[inline(always)]
    fn used(&self, o: &Object) -> usize {
        if o.has(flag::INSIDE) {
            o.inside()
        } else {
            self.shapes.get(o.shape).count as usize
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
        let values = self.used(o);
        if o.block.is_thin() {
            debug_assert!(values <= self.blocks.places(o.block) * 2);
            for i in 0..values {
                m.value(self.blocks.get_thin(o.block, i));
            }
        } else {
            debug_assert!(values <= self.blocks.places(o.block));
            self.follow(&self.blocks.all(o.block)[..values], m);
        }
        if let Some(rest) = &o.rest {
            self.follow(&rest.elems[rest.start(o.flags)..], m);
            if let Some(sparse) = &rest.sparse {
                for e in sparse.values() {
                    m.value(e.value);
                }
            }
        }
        match &o.kind {
            Kind::Array(_) | Kind::Plain => {}
            Kind::WeakMap(w) => m.weak(w.entries.iter().map(|(&k, &v)| (k, v))),
            Kind::Closure { env, .. } => {
                m.env(*env);
                if let Some(home) = self.home(at) {
                    m.object(home);
                }
            }
            Kind::NativeWith(b) => self.follow(&b.1, m),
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
            Kind::Buffer(b) => {
                if let Some(of) = b.of {
                    m.object(of);
                }
            }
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
        self.sweep_counted(m, (!sweep_shapes).then(|| self.shapes.bytes()))
    }

    /// A missing shape tally requests a sweep before counting the tables.
    pub(crate) fn sweep_counted(
        &mut self,
        m: &Marker,
        shape_bytes: Option<usize>,
    ) -> Vec<(Obj, Value)> {
        self.collections += 1;
        self.homes
            .retain(|&f, _| m.objects.get(f as usize) == Some(&true));
        let mut bytes = self.homes.len() * 16;
        let mut finished = Vec::new();
        // From the end, so that the first places are the first to be used
        // again and the last ones can be given back.
        let last = m.objects.iter().rposition(|&live| live);
        let behind = self.objects.get(last.map_or(0, |at| at + 1)..);
        let mut gone = false;
        for o in behind.unwrap_or_default() {
            gone |= o.has(flag::PROTOTYPE);
            self.blocks.give(o.block);
        }
        // Don't keep a pool of empty arrays while close to the heap limit.
        if self.is_short {
            self.spare.clear();
        }
        shorten(&mut self.objects, last);
        self.free_object = NIL;
        // The one that lies furthest behind of those in use.
        let mut furthest = Block::NONE;
        for (i, live) in m.objects[..self.objects.len()].iter().enumerate().rev() {
            if !live {
                let o = &mut self.objects[i];
                if !matches!(o.kind, Kind::Free) {
                    gone |= o.has(flag::PROTOTYPE);
                    if let Some(mut rest) = o.rest.take() {
                        if !self.is_short
                            && self.spare.len() < SPARE
                            && rest.elems.capacity() <= SMALL
                        {
                            rest.elems.clear();
                            rest.sparse = None;
                            self.spare.push(rest);
                        }
                    }
                    self.blocks.give(o.block);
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
            if self.is_short && o.flags & UNFIT == 0 && self.blocks.room(o.block) > SMALLEST {
                let names = self.shapes.get(o.shape).count as usize;
                if let Some(thin) = self.blocks.halve(o.block, names) {
                    o.block = thin;
                }
            }
            bytes += o.bytes() + self.blocks.places(o.block) * 8;
            if o.block.start() > furthest.start() {
                furthest = o.block;
            }
        }
        self.blocks.shorten(furthest);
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
        let last = m.bigs.iter().rposition(|&live| live);
        shorten(&mut self.bigs, last);
        self.free_big = NIL;
        for (i, live) in m.bigs[..self.bigs.len()].iter().enumerate().rev() {
            if *live {
                if let BigCell::Used(n) = &self.bigs[i] {
                    bytes += 48 + n.bit_length() as usize / 8;
                }
            } else {
                self.bigs[i] = BigCell::Free(self.free_big);
                self.free_big = i as u32;
            }
        }
        if shape_bytes.is_none() {
            self.shapes.sweep(&m.shapes);
        } else if gone {
            // The next prototype in the same place gets the same shapes, and
            // must not be taken for the old one by places that remember that.
            self.shapes.epoch = self.shapes.epoch.wrapping_add(1);
        }
        self.names_counted = self.atoms.bytes;
        self.bytes = bytes + self.atoms.bytes + shape_bytes.unwrap_or_else(|| self.shapes.bytes());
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

// Every object is looked at through a table, so their size is what decides how
// much of the reader's small caches they fill, and most of what a page takes.
const _: () = assert!(
    std::mem::size_of::<Object>()
        <= if cfg!(target_pointer_width = "32") {
            28
        } else {
            40
        }
);
const _: () = assert!(std::mem::size_of::<Scope>() <= 40);

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    #[test]
    fn big_integer_storage_can_shrink_and_grow_again() {
        let mut vm = Vm::new(Limits::default());
        for _ in 0..3 {
            vm.eval_script(
                "globalThis.saved = 12345678901234567890n; for(let i=0n; i<500n; i++) saved + i",
                "test",
            )
            .unwrap();
            let before = vm.heap.bigs.len();
            vm.collect_garbage();
            assert!(vm.heap.bigs.len() < before);
            let value = vm.eval_script("Number(saved % 100n)", "test").unwrap();
            assert_eq!(value.as_int(), Some(90));
        }
    }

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

    /// A place in a program may go on to read what it takes no note of, such as
    /// a letter of a text, while it still has a note of a prototype that is
    /// gone, and the list of objects has become shorter than that.
    #[test]
    fn an_old_note_of_a_prototype_that_is_gone_is_not_followed() {
        let mut vm = Vm::new(Limits::default());
        let start = "
            function read(o) { return o.word; }
            function fill() {
                const all = [];
                for (let i = 0; i < 50000; i++) all.push({ i });
                class A { word() {} }
                class B { word() {} }
                class C { word() {} }
                const last = [new A, new B, new C];
                for (let i = 0; i < 300; i++) read(last[i % 3]);
                return all.length;
            }
            fill()";
        vm.eval_script(start, "test").unwrap();
        for _ in 0..4 {
            vm.collect_garbage();
        }
        let after = "[new Proxy({}, {}), 'text', new Proxy({ word: 1 }, {})].map(read).join()";
        let got = vm.eval_script(after, "test").unwrap();
        assert_eq!(vm.to_text(got).unwrap(), ",,1");
    }
}
