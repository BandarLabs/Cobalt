//! Shapes: the layout objects of one kind share.
//!
//! An object holds only its values; which key sits in which slot is written
//! down once, in its shape, together with its prototype. Two objects that
//! gained the same keys in the same order have the same shape, so a place in
//! the program that has seen a shape before knows the slot without looking.
//!
//! Shapes that grow out of each other share one table of keys, each seeing
//! its own first `count` entries, so building an object key by key does not
//! copy the table again and again.

use crate::atom::Atom;
use crate::value::Obj;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// A quick hasher for small integer keys. Nothing hashed with it is chosen
/// freely enough by a page for collisions to matter: ids are handed out by
/// the engine.
#[derive(Default, Clone, Copy)]
pub struct QuickHasher(u64);
impl Hasher for QuickHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    #[inline]
    fn write_u8(&mut self, n: u8) {
        self.write_u64(u64::from(n));
    }
    #[inline]
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    #[inline]
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
}
pub type QuickMap<K, V> = HashMap<K, V, BuildHasherDefault<QuickHasher>>;
pub type QuickSet<K> = HashSet<K, BuildHasherDefault<QuickHasher>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct ShapeId(pub u32);
impl ShapeId {
    pub const NONE: ShapeId = ShapeId(u32::MAX);
}

/// Property attributes.
pub mod attr {
    pub const W: u8 = 1;
    pub const E: u8 = 2;
    pub const C: u8 = 4;
    /// The slot holds a getter and setter pair instead of a value.
    pub const ACCESSOR: u8 = 8;
    /// What plain assignment creates.
    pub const ALL: u8 = W | E | C;
    /// What the standard library's methods have.
    pub const HIDDEN: u8 = W | C;
}

/// Above this many keys an object gets a table of its own.
const SHARED_LIMIT: u32 = 128;
/// Up to this many keys a search is a walk.
const WALK: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct Prop {
    /// [`Atom::NONE`] once deleted (only in tables with a single owner).
    pub key: Atom,
    pub attrs: u8,
}

#[derive(Default)]
pub struct Table {
    props: Vec<Prop>,
    /// Open addressing over `props`, holding place plus one. Empty while the
    /// table is short enough to walk.
    index: Vec<u32>,
    dead: u32,
}

impl Table {
    #[inline]
    fn find(&self, key: Atom, count: usize) -> Option<usize> {
        if self.index.is_empty() {
            return self.props[..count.min(self.props.len())]
                .iter()
                .position(|p| p.key == key);
        }
        let mask = self.index.len() - 1;
        let mut at = spread(key) & mask;
        loop {
            let n = self.index[at] as usize;
            if n == 0 {
                return None;
            }
            if self.props[n - 1].key == key {
                return (n <= count).then_some(n - 1);
            }
            at = (at + 1) & mask;
        }
    }
    fn push(&mut self, key: Atom, attrs: u8) {
        self.props.push(Prop { key, attrs });
        let n = self.props.len();
        if n > WALK {
            if n * 2 > self.index.len() {
                self.rebuild();
            } else {
                self.enter(n);
            }
        }
    }
    fn enter(&mut self, n: usize) {
        let mask = self.index.len() - 1;
        let mut at = spread(self.props[n - 1].key) & mask;
        while self.index[at] != 0 {
            at = (at + 1) & mask;
        }
        self.index[at] = n as u32;
    }
    fn rebuild(&mut self) {
        self.index = Vec::new();
        if self.props.len() > WALK {
            self.index = vec![0; (self.props.len() * 4).next_power_of_two()];
            for n in 1..=self.props.len() {
                if !self.props[n - 1].key.is_none() {
                    self.enter(n);
                }
            }
        }
    }
    fn copy(&self, count: usize) -> Table {
        let mut t = Table {
            props: self.props[..count].to_vec(),
            index: Vec::new(),
            dead: 0,
        };
        t.rebuild();
        t
    }
    fn bytes(&self) -> usize {
        self.props.capacity() * 8 + self.index.capacity() * 4 + 56
    }
}

#[inline(always)]
fn spread(key: Atom) -> usize {
    (key.0.wrapping_mul(0x9E37_79B1) >> 7) as usize
}

enum Next {
    None,
    One(Atom, u8, ShapeId),
    Many(Box<QuickMap<(u32, u8), ShapeId>>),
}

pub struct Shape {
    /// The prototype, [`Obj::NONE`] for null.
    pub proto: Obj,
    table: u32,
    pub count: u32,
    /// Belongs to one object, whose keys change in place.
    pub own: bool,
    free: bool,
    next: Next,
}

/// A remembered lookup, for places in the program that see many shapes.
#[derive(Clone, Copy)]
struct Remembered {
    shape: ShapeId,
    key: Atom,
    /// With the attributes in the lowest byte, or [`ABSENT`].
    slot: u32,
}
/// Shapes without the key are remembered too: a look along the prototypes
/// passes more of them than it finds.
const ABSENT: u32 = u32::MAX;
const REMEMBER: usize = 1024;

pub struct Shapes {
    list: Vec<Shape>,
    free: Vec<u32>,
    tables: Vec<Table>,
    free_tables: Vec<u32>,
    /// The empty shape of each prototype.
    roots: QuickMap<u32, ShapeId>,
    /// The ones asked for lately.
    recent: [(u32, ShapeId); 32],
    /// What [`Shapes::reach`] found lately, and how many shapes had been made.
    reached: [(ShapeId, u32, u32); REACHED],
    made: u32,
    /// Goes up whenever an object that serves as a prototype changes its
    /// keys: every remembered path through a prototype is then doubted.
    pub epoch: u32,
    remembered: Vec<Remembered>,
    /// Shapes made since the last collection.
    pub fresh: usize,
}

#[inline(always)]
fn memory_place(id: ShapeId, key: Atom) -> usize {
    (id.0.wrapping_mul(0x9E37_79B1) ^ key.0.wrapping_mul(0x85EB_CA77)) as usize >> 8
        & (REMEMBER - 1)
}

impl Default for Shapes {
    fn default() -> Self {
        Self::new()
    }
}

/// How many shapes' reach is kept.
const REACHED: usize = 32;
/// Pseudo keys for transitions that change attributes instead of adding.
const FREEZE: u8 = 0x80;
const SEAL: u8 = 0x81;

impl Shapes {
    pub fn new() -> Shapes {
        Shapes {
            list: Vec::new(),
            free: Vec::new(),
            tables: Vec::new(),
            free_tables: Vec::new(),
            roots: QuickMap::default(),
            recent: [(0, ShapeId::NONE); 32],
            reached: [(ShapeId::NONE, 0, 0); REACHED],
            made: 0,
            epoch: 1,
            remembered: vec![
                Remembered {
                    shape: ShapeId::NONE,
                    key: Atom::NONE,
                    slot: 0
                };
                REMEMBER
            ],
            fresh: 0,
        }
    }

    #[inline(always)]
    pub fn get(&self, id: ShapeId) -> &Shape {
        &self.list[id.0 as usize]
    }
    #[inline(always)]
    pub fn proto(&self, id: ShapeId) -> Obj {
        self.list[id.0 as usize].proto
    }

    fn new_table(&mut self, table: Table) -> u32 {
        if let Some(at) = self.free_tables.pop() {
            self.tables[at as usize] = table;
            at
        } else {
            self.tables.push(table);
            self.tables.len() as u32 - 1
        }
    }
    fn new_shape(&mut self, proto: Obj, table: u32, count: u32, own: bool) -> ShapeId {
        self.fresh += 1;
        self.made = self.made.wrapping_add(1);
        let shape = Shape {
            proto,
            table,
            count,
            own,
            free: false,
            next: Next::None,
        };
        if let Some(at) = self.free.pop() {
            self.list[at as usize] = shape;
            ShapeId(at)
        } else {
            self.list.push(shape);
            ShapeId(self.list.len() as u32 - 1)
        }
    }

    /// The shape of an object with this prototype and no keys.
    #[inline]
    pub fn root(&mut self, proto: Obj) -> ShapeId {
        let r = self.recent[proto.0 as usize & 31];
        if r.0 == proto.0 && r.1 != ShapeId::NONE {
            return r.1;
        }
        let id = self.root_slow(proto);
        self.recent[proto.0 as usize & 31] = (proto.0, id);
        id
    }
    fn root_slow(&mut self, proto: Obj) -> ShapeId {
        if let Some(&id) = self.roots.get(&proto.0) {
            return id;
        }
        let table = self.new_table(Table::default());
        let id = self.new_shape(proto, table, 0, false);
        self.roots.insert(proto.0, id);
        id
    }

    /// Slot and attributes of a key.
    #[inline]
    pub fn find(&self, id: ShapeId, key: Atom) -> Option<(u32, u8)> {
        let shape = &self.list[id.0 as usize];
        let table = &self.tables[shape.table as usize];
        let at = table.find(key, shape.count as usize)?;
        Some((at as u32, table.props[at].attrs))
    }

    /// The same, through a small memory of recent answers.
    #[inline]
    pub fn find_quick(&mut self, id: ShapeId, key: Atom) -> Option<(u32, u8)> {
        let at = memory_place(id, key);
        let r = self.remembered[at];
        if r.shape == id && r.key == key {
            return (r.slot != ABSENT).then_some((r.slot >> 8, r.slot as u8));
        }
        let found = self.find(id, key);
        self.remembered[at] = Remembered {
            shape: id,
            key,
            slot: found.map_or(ABSENT, |(slot, attrs)| slot << 8 | u32::from(attrs)),
        };
        found
    }

    /// The keys with their slots, in the order they were added.
    pub fn props(&self, id: ShapeId) -> impl Iterator<Item = (u32, Prop)> + '_ {
        let shape = self.get(id);
        self.tables[shape.table as usize].props[..shape.count as usize]
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.key.is_none())
            .map(|(i, p)| (i as u32, *p))
    }

    fn next(&self, id: ShapeId, key: Atom, attrs: u8) -> Option<ShapeId> {
        match &self.get(id).next {
            Next::None => None,
            Next::One(k, a, to) => (*k == key && *a == attrs).then_some(*to),
            Next::Many(map) => map.get(&(key.0, attrs)).copied(),
        }
    }
    fn link(&mut self, id: ShapeId, key: Atom, attrs: u8, to: ShapeId) {
        let next = &mut self.list[id.0 as usize].next;
        match next {
            Next::None => *next = Next::One(key, attrs, to),
            Next::One(k, a, first) => {
                let mut map = QuickMap::default();
                map.insert((k.0, *a), *first);
                map.insert((key.0, attrs), to);
                *next = Next::Many(Box::new(map));
            }
            Next::Many(map) => {
                map.insert((key.0, attrs), to);
            }
        }
    }

    /// The shape after adding a key that is not there yet. Its slot is the
    /// old `count`.
    pub fn add(&mut self, id: ShapeId, key: Atom, attrs: u8) -> ShapeId {
        if let Some(to) = self.next(id, key, attrs) {
            return to;
        }
        let (table, count, own, proto) = {
            let s = self.get(id);
            (s.table, s.count, s.own, s.proto)
        };
        if own {
            self.tables[table as usize].push(key, attrs);
            self.list[id.0 as usize].count += 1;
            // It may be remembered as one that does not have the key.
            self.remembered[memory_place(id, key)].shape = ShapeId::NONE;
            return id;
        }
        if count >= SHARED_LIMIT {
            let own = self.make_own(id);
            return self.add(own, key, attrs);
        }
        let table = if self.tables[table as usize].props.len() == count as usize {
            table
        } else {
            let copy = self.tables[table as usize].copy(count as usize);
            self.new_table(copy)
        };
        self.tables[table as usize].push(key, attrs);
        let to = self.new_shape(proto, table, count + 1, false);
        self.link(id, key, attrs, to);
        to
    }

    /// How many slots objects of this shape have come to have by names that
    /// always followed.
    #[inline(always)]
    pub fn reach(&mut self, id: ShapeId) -> u32 {
        let (shape, made, reach) = self.reached[id.0 as usize % REACHED];
        if shape == id && made == self.made {
            return reach;
        }
        self.find_reach(id)
    }
    #[inline(never)]
    fn find_reach(&mut self, id: ShapeId) -> u32 {
        let mut s = self.get(id);
        for _ in 0..SHARED_LIMIT {
            let Next::One(_, _, to) = &s.next else { break };
            s = self.get(*to);
        }
        let reach = s.count;
        self.reached[id.0 as usize % REACHED] = (id, self.made, reach);
        reach
    }

    /// A shape with the same keys and slots that belongs to one object.
    pub fn make_own(&mut self, id: ShapeId) -> ShapeId {
        let shape = self.get(id);
        let (proto, count) = (shape.proto, shape.count);
        let copy = self.tables[shape.table as usize].copy(count as usize);
        let table = self.new_table(copy);
        self.new_shape(proto, table, count, true)
    }

    /// The object's own shape under a new number, so that nothing remembered
    /// about the old one applies any more.
    pub fn renumber(&mut self, id: ShapeId) -> ShapeId {
        let shape = self.get(id);
        if !shape.own {
            return self.make_own(id);
        }
        let (proto, table, count) = (shape.proto, shape.table, shape.count);
        let empty = self.new_table(Table::default());
        let old = &mut self.list[id.0 as usize];
        old.table = empty;
        old.count = 0;
        self.new_shape(proto, table, count, true)
    }

    /// Removes the key in `slot`. The slot stays, unused.
    pub fn remove(&mut self, id: ShapeId, slot: u32) -> ShapeId {
        let to = self.renumber(id);
        let table = &mut self.tables[self.list[to.0 as usize].table as usize];
        table.props[slot as usize].key = Atom::NONE;
        // The entry stays as a mark that nothing matches.
        table.dead += 1;
        to
    }

    /// How many slots are out of use, when they outnumber the ones in use.
    pub fn wasteful(&self, id: ShapeId) -> bool {
        let shape = self.get(id);
        let t = &self.tables[shape.table as usize];
        shape.own && t.dead > 8 && t.dead * 2 > shape.count
    }
    /// Closes the gaps. Returns the slots to keep, in order.
    pub fn compact(&mut self, id: ShapeId) -> Vec<u32> {
        let shape = &mut self.list[id.0 as usize];
        let table = &mut self.tables[shape.table as usize];
        let keep: Vec<u32> = (0..table.props.len() as u32)
            .filter(|&i| !table.props[i as usize].key.is_none())
            .collect();
        table.props.retain(|p| !p.key.is_none());
        table.dead = 0;
        shape.count = keep.len() as u32;
        table.rebuild();
        keep
    }

    /// Changes one key's attributes.
    pub fn set_attrs(&mut self, id: ShapeId, slot: u32, attrs: u8) -> ShapeId {
        let to = self.renumber(id);
        let table = self.list[to.0 as usize].table;
        self.tables[table as usize].props[slot as usize].attrs = attrs;
        to
    }

    /// Every key made unchangeable (`freeze`) or only fixed in place.
    pub fn harden(&mut self, id: ShapeId, freeze: bool) -> ShapeId {
        let mark = if freeze { FREEZE } else { SEAL };
        if let Some(to) = self.next(id, Atom::NONE, mark) {
            return to;
        }
        let shared = !self.get(id).own;
        let to = if shared {
            let shape = self.get(id);
            let (proto, count) = (shape.proto, shape.count);
            let copy = self.tables[shape.table as usize].copy(count as usize);
            let table = self.new_table(copy);
            self.new_shape(proto, table, count, false)
        } else {
            self.renumber(id)
        };
        let table = self.list[to.0 as usize].table;
        for p in &mut self.tables[table as usize].props {
            p.attrs &= !attr::C;
            if freeze && p.attrs & attr::ACCESSOR == 0 {
                p.attrs &= !attr::W;
            }
        }
        if shared {
            self.link(id, Atom::NONE, mark, to);
        }
        to
    }

    /// The shape with another prototype and the same slots.
    pub fn with_proto(&mut self, id: ShapeId, proto: Obj) -> ShapeId {
        if self.get(id).own {
            let to = self.renumber(id);
            self.list[to.0 as usize].proto = proto;
            return to;
        }
        let props: Vec<Prop> = self.props(id).map(|(_, p)| p).collect();
        let mut to = self.root(proto);
        for p in props {
            to = self.add(to, p.key, p.attrs);
        }
        to
    }

    pub fn len(&self) -> usize {
        self.list.len() - self.free.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Return the current charge, or None to sweep and count again.
    /// Large objects each have a private table. A few discarded copies of
    /// one object can cost more than thousands of ordinary shapes.
    pub(crate) fn retained_bytes(&self, live: &[bool], limit: usize) -> Option<usize> {
        if self.fresh > 8192 {
            return None;
        }
        // Reuse the ordinary heap tally. Only look at individual shapes
        // when the tables could plausibly repay a sweep.
        let bytes = self.bytes();
        let mut left = (limit / 8).min(8 << 20);
        if bytes < left || limit == usize::MAX {
            return Some(bytes);
        }
        for (shape, &used) in self.list.iter().zip(live) {
            if !used && !shape.free && shape.own {
                let bytes = self.tables[shape.table as usize].bytes();
                if bytes >= left {
                    return None;
                }
                left -= bytes;
            }
        }
        Some(bytes)
    }

    /// Lets go of shapes no object has. The caller must also forget every
    /// shape number it has written down outside the heap.
    pub fn sweep(&mut self, live: &[bool]) {
        let is_live = |id: ShapeId| live.get(id.0 as usize).copied().unwrap_or(false);
        self.roots.retain(|_, id| is_live(*id));
        let mut used = vec![false; self.tables.len()];
        for i in 0..self.list.len() {
            let shape = &mut self.list[i];
            if shape.free {
                continue;
            }
            if !live.get(i).copied().unwrap_or(false) {
                shape.free = true;
                shape.next = Next::None;
                self.free.push(i as u32);
                continue;
            }
            used[shape.table as usize] = true;
            match &mut shape.next {
                Next::None => {}
                Next::One(_, _, to) => {
                    if !is_live(*to) {
                        shape.next = Next::None;
                    }
                }
                Next::Many(map) => map.retain(|_, to| is_live(*to)),
            }
        }
        let known: std::collections::HashSet<u32> = self.free_tables.iter().copied().collect();
        for (i, used) in used.iter().enumerate() {
            if !used && !known.contains(&(i as u32)) {
                self.tables[i] = Table::default();
                self.free_tables.push(i as u32);
            }
        }
        self.recent = [(0, ShapeId::NONE); 32];
        self.remembered.fill(Remembered {
            shape: ShapeId::NONE,
            key: Atom::NONE,
            slot: 0,
        });
        self.epoch = self.epoch.wrapping_add(1);
        self.fresh = 0;
        self.made = self.made.wrapping_add(1);
    }

    pub fn bytes(&self) -> usize {
        self.list.len() * std::mem::size_of::<Shape>()
            + self.tables.iter().map(Table::bytes).sum::<usize>()
    }
    pub fn slots(&self) -> usize {
        self.list.len()
    }
}
