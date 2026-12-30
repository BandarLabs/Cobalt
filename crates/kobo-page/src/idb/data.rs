//! What is in the databases, without any script: stores with their records and
//! indexes, and how to take back what a transaction has done.
//!
//! A value lies here as the bytes it was written down as. Where the program
//! around the page keeps them they are left to it, and only the keys stay.

use super::key::{Key, Path, Range};
use crate::cloning::bytes::{In, Out};
use crate::cloning::Packed;
use kobo_dom::Text;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::rc::Rc;

/// How many bytes one origin may keep in all its databases, and how many where
/// scripts have memory enough to do something with them.
pub const QUOTA: usize = 10 << 20;
pub const LARGE_QUOTA: usize = 32 << 20;
/// How much memory that is.
pub const LARGE_HEAP: usize = 128 << 20;
/// What a record or an index entry takes besides its keys and value.
const RECORD: usize = 100;
const ENTRY: usize = 60;

#[derive(Clone)]
pub struct Stored {
    /// `None` when the program around the page has them.
    pub bytes: Option<Rc<[u8]>>,
    pub size: usize,
    /// What cannot be written down as bytes.
    pub others: Rc<[Packed]>,
}
#[derive(Clone)]
pub struct Record {
    pub value: Stored,
    /// The entries that it has in the indexes, by their numbers.
    pub entries: Vec<(u32, Key)>,
}
impl Record {
    /// What of it lies in the page's own memory.
    fn here(&self) -> usize {
        self.value.bytes.as_ref().map_or(0, |b| b.len())
    }
    fn weigh(&self, k: &Key) -> usize {
        let own = k.weigh();
        let entry = |e: &(u32, Key)| ENTRY + e.1.weigh() + own;
        RECORD + own + self.value.size + self.entries.iter().map(entry).sum::<usize>()
    }
}
#[derive(Clone)]
pub struct Index {
    pub id: u32,
    pub name: Text,
    pub path: Path,
    pub unique: bool,
    pub multi: bool,
    /// Keys of the index with those of the records they belong to.
    pub entries: BTreeSet<Pair>,
    /// Deleted for scripts, but what was asked for before is still to be done.
    pub gone: bool,
}
#[derive(Clone)]
pub struct Store {
    pub id: u32,
    pub name: Text,
    pub path: Option<Path>,
    pub auto: bool,
    /// The key that is made up next.
    pub next: f64,
    pub records: BTreeMap<Key, Record>,
    pub indexes: Vec<Index>,
    /// As [`Index::gone`].
    pub gone: bool,
}
#[derive(Default)]
pub struct Database {
    /// 0 for one that does not exist.
    pub version: f64,
    pub stores: Vec<Store>,
    /// The number the next store or index gets.
    pub last: u32,
    /// Bytes in use, wherever they are.
    pub used: usize,
    /// Those of the values in the page's own memory.
    pub here: usize,
}

/// How to take back one step.
pub enum Undo {
    Version(f64),
    Record(u32, Key, Option<Record>),
    Next(u32, f64),
    /// A store or an index was deleted.
    Hidden(Source),
    StoreAdded(u32),
    StoreGone(usize, Box<Store>),
    StoreRenamed(u32, Text),
    IndexAdded(u32, u32),
    IndexGone(u32, usize, Box<Index>),
    IndexRenamed(u32, u32, Text),
}

/// Where a cursor or a single request looks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Source {
    pub store: u32,
    pub index: Option<u32>,
}

/// The most a made-up key can be.
pub const LAST_KEY: f64 = 9_007_199_254_740_992.0;
/// The next key to make up after this one.
pub fn key_after(n: f64) -> f64 {
    match n >= LAST_KEY {
        // Adding 1 changes nothing from here on.
        true => LAST_KEY + 2.0,
        false => n.floor() + 1.0,
    }
}

impl Store {
    pub fn index(&self, id: u32) -> Option<&Index> {
        self.indexes.iter().find(|i| i.id == id)
    }
    pub fn index_named(&self, name: &Text) -> Option<&Index> {
        self.indexes.iter().find(|i| !i.gone && i.name == *name)
    }
    pub fn index_mut(&mut self, id: u32) -> Option<&mut Index> {
        self.indexes.iter_mut().find(|i| i.id == id)
    }
}

/// The way a cursor goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    Next,
    NextUnique,
    Prev,
    PrevUnique,
}
/// A key of an index with that of a record. In a store itself both are the
/// same, and the first one alone counts.
type Pair = (Key, Key);
type Ends = (Bound<Pair>, Bound<Pair>);

/// The pair that comes before all entries of a key.
fn least(k: &Key) -> Pair {
    (k.clone(), Key::Number(f64::NEG_INFINITY))
}
/// Where the entries of a range begin and end, or `None` when there can be
/// none.
fn ends(r: &Range) -> Option<Ends> {
    let from = match &r.lower {
        Some((k, false)) => Bound::Included(least(k)),
        Some((k, true)) => Bound::Included(after(k)),
        None => Bound::Unbounded,
    };
    let to = match &r.upper {
        Some((k, false)) => Bound::Excluded(after(k)),
        Some((k, true)) => Bound::Excluded(least(k)),
        None => Bound::Unbounded,
    };
    are_apart(&from, &to).then_some((from, to))
}
/// The library that keeps the entries wants the ends in their order.
fn are_apart(from: &Bound<Pair>, to: &Bound<Pair>) -> bool {
    use Bound::{Excluded, Included, Unbounded};
    match (from, to) {
        (Unbounded, _) | (_, Unbounded) => true,
        (Included(a), Included(b)) => a <= b,
        (Included(a) | Excluded(a), Included(b) | Excluded(b)) => a < b,
    }
}
fn of_store((from, to): Ends) -> (Bound<Key>, Bound<Key>) {
    let own = |b: Bound<Pair>| match b {
        Bound::Included(p) => Bound::Included(p.0),
        Bound::Excluded(p) => Bound::Excluded(p.0),
        Bound::Unbounded => Bound::Unbounded,
    };
    (own(from), own(to))
}
impl Store {
    /// All it takes, and what of that is in the page's own memory.
    fn weigh(&self) -> (usize, usize) {
        let all = self.records.iter();
        all.fold((0, 0), |n, (k, r)| (n.0 + r.weigh(k), n.1 + r.here()))
    }
    /// The entries between two ends.
    fn between(
        &self,
        index: Option<u32>,
        ends: Ends,
    ) -> Box<dyn DoubleEndedIterator<Item = Pair> + '_> {
        match index {
            None => {
                let all = self.records.range(of_store(ends));
                Box::new(all.map(|(k, _)| (k.clone(), k.clone())))
            }
            Some(id) => match self.index(id) {
                Some(i) => Box::new(i.entries.range(ends).cloned()),
                None => Box::new(std::iter::empty()),
            },
        }
    }
}
/// The pair before which all entries of a key are.
fn after(k: &Key) -> (Key, Key) {
    // A list is behind everything else, and one that has this one in it and
    // something more is behind that.
    let mut next = k.clone();
    match &mut next {
        Key::List(l) => l.push(Key::Number(f64::NEG_INFINITY)),
        Key::Text(t) => t.push(&Text::from_latin1(&[0])),
        Key::Bytes(b) => b.push(0),
        Key::Number(n) | Key::Date(n) => match n.is_finite() || *n < 0.0 {
            true => *n = next_up(*n),
            // Nothing among the numbers is behind this one.
            false => {
                next = match k {
                    Key::Number(_) => Key::Date(f64::NEG_INFINITY),
                    _ => Key::Text(Text::new()),
                }
            }
        },
    }
    (next, Key::Number(f64::NEG_INFINITY))
}
fn next_up(n: f64) -> f64 {
    if n == 0.0 {
        return f64::from_bits(1);
    }
    let bits = n.to_bits();
    f64::from_bits(if n > 0.0 { bits + 1 } else { bits - 1 })
}

impl Database {
    pub fn store(&self, id: u32) -> Option<&Store> {
        self.stores.iter().find(|s| s.id == id)
    }
    pub fn store_mut(&mut self, id: u32) -> Option<&mut Store> {
        self.stores.iter_mut().find(|s| s.id == id)
    }
    pub fn store_named(&self, name: &Text) -> Option<&Store> {
        self.stores.iter().find(|s| !s.gone && s.name == *name)
    }
    pub fn names(&self) -> Vec<Text> {
        sorted(self.stores.iter().filter(|s| !s.gone).map(|s| &s.name))
    }
    pub fn new_id(&mut self) -> u32 {
        self.last += 1;
        self.last
    }
    /// The next entry of a range from a place on, or the first one. With
    /// `target` those before that key are left out, and those of the key that
    /// belong to a record before the one named.
    pub fn seek(
        &self,
        at: Source,
        r: &Range,
        way: Way,
        place: Option<&Pair>,
        target: Option<&(Key, Option<Key>)>,
    ) -> Option<Pair> {
        let s = self.store(at.store)?;
        let (mut from, mut to) = ends(r)?;
        let further = |from: &mut Bound<Pair>, new: Bound<Pair>| {
            use Bound::{Excluded, Included, Unbounded};
            let is_further = match (&*from, &new) {
                (Unbounded, _) => true,
                (_, Unbounded) => false,
                (Included(a) | Excluded(a), Included(b)) => b > a,
                (Included(a) | Excluded(a), Excluded(b)) => b >= a,
            };
            if is_further {
                *from = new;
            }
        };
        let nearer = |to: &mut Bound<Pair>, new: Bound<Pair>| {
            use Bound::{Excluded, Included, Unbounded};
            let is_nearer = match (&*to, &new) {
                (Unbounded, _) => true,
                (_, Unbounded) => false,
                (Included(a) | Excluded(a), Included(b)) => b < a,
                (Included(a) | Excluded(a), Excluded(b)) => b <= a,
            };
            if is_nearer {
                *to = new;
            }
        };
        let forward = matches!(way, Way::Next | Way::NextUnique);
        if let Some(p) = place {
            match way {
                Way::Next => further(&mut from, Bound::Excluded(p.clone())),
                Way::NextUnique => further(&mut from, Bound::Included(after(&p.0))),
                Way::Prev => nearer(&mut to, Bound::Excluded(p.clone())),
                Way::PrevUnique => nearer(&mut to, Bound::Excluded(least(&p.0))),
            }
        }
        match (target, forward) {
            (Some((k, None)), true) => further(&mut from, Bound::Included(least(k))),
            (Some((k, None)), false) => nearer(&mut to, Bound::Excluded(after(k))),
            (Some((k, Some(own))), true) => {
                further(&mut from, Bound::Included((k.clone(), own.clone())));
            }
            (Some((k, Some(own))), false) => {
                nearer(&mut to, Bound::Included((k.clone(), own.clone())));
            }
            (None, _) => {}
        }
        if !are_apart(&from, &to) {
            return None;
        }
        let mut all = s.between(at.index, (from, to));
        if forward {
            return all.next();
        }
        let found = all.next_back()?;
        if way == Way::Prev {
            return Some(found);
        }
        // Of several records with one key the first one stands for them.
        let same = ends(&Range::only(found.0))?;
        s.between(at.index, same).next()
    }
    pub fn first(&self, at: Source, r: &Range) -> Option<Pair> {
        self.seek(at, r, Way::Next, None, None)
    }
    /// The entries of a range, but so many at most.
    pub fn all(&self, at: Source, r: &Range, way: Way, most: usize) -> Vec<Pair> {
        let (Some(s), Some(ends)) = (self.store(at.store), ends(r)) else {
            return Vec::new();
        };
        let all = s.between(at.index, ends);
        let mut out: Vec<Pair> = Vec::new();
        match way {
            Way::Next => return all.take(most).collect(),
            Way::Prev => return all.rev().take(most).collect(),
            Way::NextUnique => {
                for p in all {
                    if out.last().is_none_or(|l| l.0 != p.0) {
                        if out.len() == most {
                            break;
                        }
                        out.push(p);
                    }
                }
            }
            // The first of those with the same key counts here too.
            Way::PrevUnique => {
                for p in all.rev() {
                    let full = out.len() == most;
                    match out.last_mut() {
                        Some(l) if l.0 == p.0 => *l = p,
                        _ if full => break,
                        _ => out.push(p),
                    }
                }
            }
        }
        out
    }
    pub fn count(&self, at: Source, r: &Range) -> usize {
        let (Some(s), Some(ends)) = (self.store(at.store), ends(r)) else {
            return 0;
        };
        match at.index {
            None => s.records.range(of_store(ends)).count(),
            Some(i) => s.index(i).map_or(0, |i| i.entries.range(ends).count()),
        }
    }
    pub fn record(&self, store: u32, k: &Key) -> Option<&Record> {
        self.store(store)?.records.get(k)
    }

    // ---- Changes ----

    /// Puts a record in the place of another, or takes it away, with what the
    /// indexes say of it. Gives the old one.
    pub fn replace(&mut self, store: u32, k: &Key, new: Option<Record>) -> Option<Record> {
        let (mut used, mut here) = (self.used, self.here);
        let s = self.store_mut(store)?;
        let old = s.records.remove(k);
        if let Some(r) = &old {
            used = used.saturating_sub(r.weigh(k));
            here = here.saturating_sub(r.here());
            for (id, by) in &r.entries {
                if let Some(i) = s.indexes.iter_mut().find(|i| i.id == *id) {
                    i.entries.remove(&(by.clone(), k.clone()));
                }
            }
        }
        if let Some(r) = new {
            used += r.weigh(k);
            here += r.here();
            for (id, by) in &r.entries {
                if let Some(i) = s.indexes.iter_mut().find(|i| i.id == *id) {
                    i.entries.insert((by.clone(), k.clone()));
                }
            }
            s.records.insert(k.clone(), r);
        }
        (self.used, self.here) = (used, here);
        old
    }
    /// The program around the page has the value of a record now.
    pub fn put_away(&mut self, store: u32, k: &Key) {
        let r = self.store_mut(store).and_then(|s| s.records.get_mut(k));
        if let Some(r) = r.filter(|r| r.value.others.is_empty()) {
            let less = r.here();
            r.value.bytes = None;
            self.here = self.here.saturating_sub(less);
        }
    }
    /// Gives a record more entries, as those of a new index.
    pub fn add_entries(&mut self, store: u32, k: &Key, index: u32, keys: Vec<Key>) {
        let own = k.weigh();
        let mut added = 0;
        let Some(s) = self.store_mut(store) else {
            return;
        };
        let Some(r) = s.records.get_mut(k) else {
            return;
        };
        let Some(i) = s.indexes.iter_mut().find(|i| i.id == index) else {
            return;
        };
        for by in keys {
            if i.entries.insert((by.clone(), k.clone())) {
                added += ENTRY + by.weigh() + own;
                r.entries.push((index, by));
            }
        }
        self.used += added;
    }
    /// Whether another record than this one has one of these entries where
    /// there may be only one.
    pub fn is_taken(&self, store: u32, k: &Key, entries: &[(u32, Key)]) -> bool {
        let Some(s) = self.store(store) else {
            return false;
        };
        entries.iter().any(|(id, by)| {
            let Some(i) = s.index(*id).filter(|i| i.unique) else {
                return false;
            };
            let same = ends(&Range::only(by.clone()));
            same.is_some_and(|r| i.entries.range(r).any(|e| e.1 != *k))
        })
    }
    /// What it would take in all with this record.
    pub fn size_with(&self, store: u32, k: &Key, new: &Record) -> usize {
        let old = self.record(store, k).map_or(0, |r| r.weigh(k));
        self.used - old.min(self.used) + new.weigh(k)
    }
    /// Takes a store or an index out of the sight of scripts, or puts it back.
    pub fn hide(&mut self, at: Source, gone: bool) {
        let Some(s) = self.store_mut(at.store) else {
            return;
        };
        match at.index {
            None => s.gone = gone,
            Some(id) => {
                if let Some(i) = s.index_mut(id) {
                    i.gone = gone;
                }
            }
        }
    }
    pub fn remove_store(&mut self, at: usize) -> Store {
        let s = self.stores.remove(at);
        let (used, here) = s.weigh();
        self.used = self.used.saturating_sub(used);
        self.here = self.here.saturating_sub(here);
        s
    }
    /// Takes an index with the entries that the records have in it.
    pub fn remove_index(&mut self, store: u32, at: usize) -> Option<Index> {
        let s = self.store_mut(store)?;
        let i = s.indexes.remove(at);
        let mut less = 0;
        for (by, k) in &i.entries {
            less += ENTRY + by.weigh() + k.weigh();
            if let Some(r) = s.records.get_mut(k) {
                r.entries.retain(|e| e.0 != i.id);
            }
        }
        self.used = self.used.saturating_sub(less);
        Some(i)
    }
    pub fn undo(&mut self, step: Undo) {
        match step {
            Undo::Version(v) => self.version = v,
            Undo::Record(store, k, old) => {
                self.replace(store, &k, old);
            }
            Undo::Next(store, n) => {
                if let Some(s) = self.store_mut(store) {
                    s.next = n;
                }
            }
            Undo::Hidden(at) => self.hide(at, false),
            Undo::StoreAdded(id) => {
                if let Some(at) = self.stores.iter().position(|s| s.id == id) {
                    self.remove_store(at);
                }
            }
            Undo::StoreGone(at, s) => {
                let (used, here) = s.weigh();
                self.used += used;
                self.here += here;
                self.stores.insert(at.min(self.stores.len()), *s);
            }
            Undo::StoreRenamed(id, name) => {
                if let Some(s) = self.store_mut(id) {
                    s.name = name;
                }
            }
            Undo::IndexAdded(store, id) => {
                let s = self.store(store);
                let at = s.and_then(|s| s.indexes.iter().position(|i| i.id == id));
                if let Some(at) = at {
                    self.remove_index(store, at);
                }
            }
            Undo::IndexGone(store, at, mut i) => {
                let entries = std::mem::take(&mut i.entries);
                let id = i.id;
                if let Some(s) = self.store_mut(store) {
                    s.indexes.insert(at.min(s.indexes.len()), *i);
                }
                for (by, k) in entries {
                    self.add_entries(store, &k, id, vec![by]);
                }
            }
            Undo::IndexRenamed(store, id, name) => {
                let s = self.store_mut(store);
                if let Some(i) = s.and_then(|s| s.index_mut(id)) {
                    i.name = name;
                }
            }
        }
    }

    // ---- As bytes ----

    /// What there is but the records.
    pub fn plan(&self) -> Vec<u8> {
        let mut o = Out::default();
        o.number(self.version);
        o.count(self.used);
        o.count(self.last as usize);
        o.count(self.stores.len());
        for s in &self.stores {
            o.count(s.id as usize);
            o.text(&s.name);
            match &s.path {
                Some(p) => p.write(&mut o),
                None => o.byte(0),
            }
            o.byte(u8::from(s.auto));
            o.number(s.next);
            o.count(s.indexes.len());
            for i in &s.indexes {
                o.count(i.id as usize);
                o.text(&i.name);
                i.path.write(&mut o);
                o.byte(u8::from(i.unique) + 2 * u8::from(i.multi));
            }
        }
        o.0
    }
    pub fn from_plan(bytes: &[u8]) -> Option<Database> {
        let mut i = In(bytes);
        let version = i.number()?;
        let used = i.count()?;
        let last = i.count()? as u32;
        let stores = i.list(|i| {
            let id = i.count()? as u32;
            let name = i.text()?;
            let path = match i.0.first()? {
                0 => {
                    i.byte()?;
                    None
                }
                _ => Some(Path::read(i)?),
            };
            let auto = i.byte()? != 0;
            let next = i.number()?;
            let indexes = i.list(|i| {
                let id = i.count()? as u32;
                let name = i.text()?;
                let path = Path::read(i)?;
                let flags = i.byte()?;
                Some(Index {
                    id,
                    name,
                    path,
                    unique: flags & 1 != 0,
                    multi: flags & 2 != 0,
                    entries: BTreeSet::new(),
                    gone: false,
                })
            })?;
            Some(Store {
                id,
                name,
                path,
                auto,
                next,
                records: BTreeMap::new(),
                indexes,
                gone: false,
            })
        })?;
        Some(Database {
            version,
            stores,
            last,
            used,
            here: 0,
        })
    }
    /// All about a record but its value: what a database needs to be in order
    /// before any is asked for.
    pub fn head(k: &Key, r: &Record) -> Vec<u8> {
        let mut o = Out::default();
        k.write(&mut o);
        o.count(r.value.size);
        o.count(r.entries.len());
        for (id, by) in &r.entries {
            o.count(*id as usize);
            by.write(&mut o);
        }
        o.0
    }
    /// Takes a record in that is kept elsewhere.
    pub fn take_head(&mut self, store: u32, head: &[u8]) -> Option<()> {
        let mut i = In(head);
        let k = Key::read(&mut i)?;
        let size = i.count()?;
        let entries = i.list(|i| Some((i.count()? as u32, Key::read(i)?)))?;
        let value = Stored {
            bytes: None,
            size,
            others: Rc::new([]),
        };
        self.replace(store, &k, Some(Record { value, entries }));
        Some(())
    }
}
pub fn sorted<'a>(names: impl Iterator<Item = &'a Text>) -> Vec<Text> {
    let mut all: Vec<Text> = names.cloned().collect();
    all.sort_by(|a, b| a.units().cmp(b.units()));
    all.dedup();
    all
}
