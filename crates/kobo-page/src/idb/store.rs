//! Object stores and their indexes, and what is done to the records in them.

use super::cursor;
use super::data::{key_after, Index, Record, Source, Store, Stored, Undo, Way, LAST_KEY};
use super::key::{self, Key, Path, Range};
use super::{
    db, is, new_request, not_active, of, path_value, pump, range_of, room, Mode, State, Tx,
};
use super::{host_data, this_tx, Conn, Work};
use crate::cloning::{self, Message, Packed};
use crate::conv;
use crate::error::{dom_error, quota_error};
use crate::idl::{illegal_this, need, op, ro, rw, Interface, INTERFACE};
use crate::page::page;
use crate::shell::shell;
use kobo_dom::Text;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// `IDBObjectStore` and `IDBIndex`: a store or an index of it as one
/// transaction sees it.
pub struct Handle {
    pub tx: Obj,
    pub at: Source,
    name: Text,
}
host_data!(Handle, |s, m| {
    m.object(s.tx);
});

/// A value as it goes into a store.
pub struct Written {
    bytes: Vec<u8>,
    others: Vec<Packed>,
}
/// What a request asks for.
pub enum Op {
    Get(Source, Range),
    GetKey(Source, Range),
    All {
        at: Source,
        range: Range,
        way: Way,
        most: usize,
        what: What,
    },
    Count(Source, Range),
    Put {
        store: u32,
        /// `None` when the store has to make one up.
        key: Option<Key>,
        value: Written,
        /// Another record with the key is an error, not replaced.
        only_new: bool,
        /// `None` when they depend on the key that is made up.
        entries: Option<Vec<(u32, Key)>>,
    },
    Delete(u32, Range),
    Cursor {
        cursor: Obj,
        steps: u32,
        target: Option<(Key, Option<Key>)>,
    },
}
/// What a list has of each record.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum What {
    Values,
    Keys,
    Records,
}
impl Op {
    pub fn trace(&self, m: &mut Marker) {
        if let Op::Cursor { cursor, .. } = self {
            m.object(*cursor);
        }
    }
    pub fn root(&self, vm: &mut Vm) {
        if let Op::Cursor { cursor, .. } = self {
            vm.root((*cursor).into());
        }
    }
    pub fn weigh(&self) -> usize {
        match self {
            Op::Put { value, .. } => 300 + value.bytes.len(),
            _ => 200,
        }
    }
}

pub static OBJECT_STORE: Interface = Interface {
    name: "IDBObjectStore",
    attrs: &[
        rw("name", name, set_name).with(0),
        ro("keyPath", |vm, c| {
            let (o, h) = handle(vm, c, false)?;
            let at = h.at;
            let path = known_store(vm, o, at).and_then(|s| s.path.clone());
            path_value(vm, o, path.as_ref())
        }),
        ro("indexNames", |vm, c| {
            let (o, h) = handle(vm, c, false)?;
            let at = h.at;
            let s = known_store(vm, o, at).filter(|s| !s.gone);
            let names = s.map(|s| {
                super::data::sorted(s.indexes.iter().filter(|i| !i.gone).map(|i| &i.name))
            });
            Ok(crate::names::new_list(vm, names.unwrap_or_default()))
        }),
        ro("transaction", |vm, c| Ok(handle(vm, c, false)?.1.tx.into())),
        ro("autoIncrement", |vm, c| {
            let (o, h) = handle(vm, c, false)?;
            let at = h.at;
            Ok(Value::bool(known_store(vm, o, at).is_some_and(|s| s.auto)))
        }),
    ],
    methods: &[
        op("add", 1, put).with(1),
        op("put", 1, put).with(0),
        op("delete", 1, |vm, c| {
            let (o, at) = open(vm, c, true)?;
            need(vm, c, 1)?;
            let r = c.arg(vm, 0);
            let r = range_of(vm, r, false)?;
            ask(vm, o, Op::Delete(at.store, r))
        }),
        op("clear", 0, |vm, c| {
            let (o, at) = open(vm, c, true)?;
            ask(vm, o, Op::Delete(at.store, Range::default()))
        }),
        op("get", 1, get).with(0),
        op("getKey", 1, get).with(1),
        op("getAll", 0, get_all).with(0),
        op("getAllKeys", 0, get_all).with(1),
        op("getAllRecords", 0, get_all).with(2),
        op("count", 0, count),
        op("openCursor", 0, open_cursor).with(0),
        op("openKeyCursor", 0, open_cursor).with(1),
        op("index", 1, index),
        op("createIndex", 2, create_index),
        op("deleteIndex", 1, delete_index),
    ],
    ..INTERFACE
};
pub static INDEX: Interface = Interface {
    name: "IDBIndex",
    attrs: &[
        rw("name", name, set_name).with(1),
        ro("objectStore", |vm, c| {
            let (_, h) = handle(vm, c, true)?;
            let (tx, store) = (h.tx, h.at.store);
            Ok(handle_of(vm, tx, Source { store, index: None }).into())
        }),
        ro("keyPath", |vm, c| {
            let (o, h) = handle(vm, c, true)?;
            let at = h.at;
            let path = known_index(vm, o, at).map(|i| i.path.clone());
            path_value(vm, o, path.as_ref())
        }),
        ro("multiEntry", |vm, c| {
            let (o, h) = handle(vm, c, true)?;
            let at = h.at;
            Ok(Value::bool(known_index(vm, o, at).is_some_and(|i| i.multi)))
        }),
        ro("unique", |vm, c| {
            let (o, h) = handle(vm, c, true)?;
            let at = h.at;
            let i = known_index(vm, o, at);
            Ok(Value::bool(i.is_some_and(|i| i.unique)))
        }),
    ],
    methods: &[
        op("get", 1, get).with(0),
        op("getKey", 1, get).with(1),
        op("getAll", 0, get_all).with(0),
        op("getAllKeys", 0, get_all).with(1),
        op("getAllRecords", 0, get_all).with(2),
        op("count", 0, count),
        op("openCursor", 0, open_cursor).with(0),
        op("openKeyCursor", 0, open_cursor).with(1),
    ],
    ..INTERFACE
};

/// `IDBRecord`: a key, the key of the record and its value.
struct Shown([Value; 3]);
host_data!(Shown, |s, m| {
    s.0.iter().for_each(|&v| m.value(v));
});
pub static RECORD: Interface = Interface {
    name: "IDBRecord",
    attrs: &[
        ro("key", shown).with(0),
        ro("primaryKey", shown).with(1),
        ro("value", shown).with(2),
    ],
    ..INTERFACE
};
fn shown(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Shown>(c.this) {
        Some(s) => Ok(s.0[c.data as usize]),
        None => illegal_this(vm),
    }
}

// ---- The objects ----

fn handle<'a>(vm: &'a mut Vm, c: &Call, index: bool) -> Res<(Obj, &'a mut Handle)> {
    match is::<Handle>(vm, c.this) {
        Some(o) if of::<Handle>(vm, o).at.index.is_some() == index => Ok((o, of(vm, o))),
        _ => illegal_this(vm),
    }
}
/// The object for a store or an index, which is the same for as long as the
/// transaction lasts.
fn handle_of(vm: &mut Vm, tx: Obj, at: Source) -> Obj {
    let t = of::<Tx>(vm, tx);
    let i = t.db;
    if let Some(h) = t.handles.iter().find(|h| h.0 == at) {
        return h.1;
    }
    let name = name_of(vm, i, at).unwrap_or_default();
    let interface = if at.index.is_some() {
        &INDEX
    } else {
        &OBJECT_STORE
    };
    let o = crate::idl::new_object(vm, interface, Handle { tx, at, name });
    of::<Tx>(vm, tx).handles.push((at, o));
    o
}
fn name_of(vm: &mut Vm, i: usize, at: Source) -> Option<Text> {
    let s = db(vm, i).data.store(at.store).filter(|s| !s.gone)?;
    Some(match at.index {
        Some(i) => s.index(i).filter(|i| !i.gone)?.name.clone(),
        None => s.name.clone(),
    })
}
/// What a transaction has renamed has its old name again.
pub fn name_again(vm: &mut Vm, i: usize, handles: &[(Source, Obj)]) {
    for &(at, o) in handles {
        if let Some(name) = name_of(vm, i, at) {
            of::<Handle>(vm, o).name = name;
        }
    }
}
fn db_of(vm: &mut Vm, tx: Obj) -> usize {
    of::<Tx>(vm, tx).db
}
fn known_store(vm: &mut Vm, o: Obj, at: Source) -> Option<&Store> {
    let tx = of::<Handle>(vm, o).tx;
    let i = db_of(vm, tx);
    db(vm, i).data.store(at.store)
}
fn known_index(vm: &mut Vm, o: Obj, at: Source) -> Option<&Index> {
    known_store(vm, o, at)?.index(at.index?)
}
/// Throws when the store or index is gone, or the transaction does not take
/// requests now.
pub fn check_open(vm: &mut Vm, tx: Obj, at: Source, writes: bool) -> Res<()> {
    let i = db_of(vm, tx);
    if name_of(vm, i, at).is_none() {
        return Err(deleted(vm));
    }
    let t = of::<Tx>(vm, tx);
    let (state, mode) = (t.state, t.mode);
    if state != State::Active {
        return Err(not_active(vm));
    }
    if writes && mode == Mode::ReadOnly {
        return Err(read_only(vm));
    }
    Ok(())
}
pub fn deleted(vm: &mut Vm) -> kobo_js::Throw {
    let message = "The object store or index has been deleted.";
    dom_error(vm, "InvalidStateError", message)
}
pub fn read_only(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(vm, "ReadOnlyError", "The transaction can only read.")
}
fn open(vm: &mut Vm, c: &Call, writes: bool) -> Res<(Obj, Source)> {
    let Some(o) = is::<Handle>(vm, c.this) else {
        return illegal_this(vm);
    };
    let (tx, at) = (of::<Handle>(vm, o).tx, of::<Handle>(vm, o).at);
    if writes && at.index.is_some() {
        return illegal_this(vm);
    }
    check_open(vm, tx, at, writes)?;
    Ok((o, at))
}
/// Puts a request in the line of the transaction.
fn ask(vm: &mut Vm, source: Obj, op: Op) -> Res<Value> {
    let tx = of::<Handle>(vm, source).tx;
    let r = vm.realm_of(source);
    let request = vm.in_realm(r, |vm| new_request(vm, source.into(), Some(tx)));
    place(vm, tx, request, op)?;
    Ok(request.into())
}
pub fn place(vm: &mut Vm, tx: Obj, request: Obj, op: Op) -> Res<()> {
    page(vm).charge(500 + op.weigh());
    let t = of::<Tx>(vm, tx);
    // A getter of the value that was to be stored may have ended it.
    if t.state != State::Active {
        return Err(not_active(vm));
    }
    t.line.push_back(Work::Ask(request, op));
    let i = t.db;
    pump(vm, i);
    Ok(())
}

fn name(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = handle(vm, c, c.data == 1)?.1.name.clone();
    Ok(conv::value(vm, &name))
}
fn set_name(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, h) = handle(vm, c, c.data == 1)?;
    let (tx, at) = (h.tx, h.at);
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let i = upgrading(vm, tx, at)?;
    let old = name_of(vm, i, at).unwrap_or_default();
    if old == name {
        return Ok(Value::UNDEFINED);
    }
    let data = &mut db(vm, i).data;
    let taken = match at.index {
        None => data.store_named(&name).is_some(),
        Some(_) => {
            let s = data.store(at.store);
            s.is_some_and(|s| s.index_named(&name).is_some())
        }
    };
    if taken {
        return Err(exists(vm, &name));
    }
    let step = match (at.index, data.store_mut(at.store)) {
        (None, Some(s)) => {
            s.name = name.clone();
            Undo::StoreRenamed(at.store, old)
        }
        (Some(index), Some(s)) => {
            if let Some(i) = s.index_mut(index) {
                i.name = name.clone();
            }
            Undo::IndexRenamed(at.store, index, old)
        }
        (_, None) => return Ok(Value::UNDEFINED),
    };
    of::<Tx>(vm, tx).log.undo.push(step);
    of::<Handle>(vm, o).name = name;
    Ok(Value::UNDEFINED)
}
fn exists(vm: &mut Vm, name: &Text) -> kobo_js::Throw {
    let message = format!("There is one with the name '{}' already.", name.to_str());
    dom_error(vm, "ConstraintError", &message)
}
fn no_such(vm: &mut Vm, name: &Text) -> kobo_js::Throw {
    let message = format!("There is none with the name '{}'.", name.to_str());
    dom_error(vm, "NotFoundError", &message)
}
/// The database when the stores may be changed now.
fn upgrading(vm: &mut Vm, tx: Obj, at: Source) -> Res<usize> {
    let t = of::<Tx>(vm, tx);
    let i = t.db;
    if t.mode != Mode::Upgrade {
        return Err(no_upgrade(vm));
    }
    check_open(vm, tx, at, false)?;
    Ok(i)
}
fn no_upgrade(vm: &mut Vm) -> kobo_js::Throw {
    let message = "This can only be done while the version of the database is being changed.";
    dom_error(vm, "InvalidStateError", message)
}

// ---- Stores ----

pub fn store_of_tx(vm: &mut Vm, c: &Call) -> Res<Value> {
    let tx = this_tx(vm, c.this)?;
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let t = of::<Tx>(vm, tx);
    if t.state == State::Finished {
        let message = "The transaction is over.";
        return Err(dom_error(vm, "InvalidStateError", message));
    }
    let (i, all) = (t.db, t.mode == Mode::Upgrade);
    let ours = all || t.names.contains(&name);
    let store = db(vm, i).data.store_named(&name).map(|s| s.id);
    match store.filter(|_| ours) {
        Some(store) => Ok(handle_of(vm, tx, Source { store, index: None }).into()),
        None => Err(no_such(vm, &name)),
    }
}
/// The connection and the transaction that may change the stores.
fn changer(vm: &mut Vm, c: &Call) -> Res<(usize, Obj)> {
    let Some(o) = is::<Conn>(vm, c.this) else {
        return illegal_this(vm);
    };
    let conn = of::<Conn>(vm, o);
    let (i, tx) = (conn.db, conn.upgrade);
    match tx {
        Some(tx) => Ok((i, tx)),
        None => Err(no_upgrade(vm)),
    }
}
pub fn create_store(vm: &mut Vm, c: &Call) -> Res<Value> {
    if is::<Conn>(vm, c.this).is_none() {
        return illegal_this(vm);
    }
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let options = c.arg(vm, 1);
    let auto = conv::member_bool(vm, options, "autoIncrement", false)?;
    let path = match conv::member(vm, options, "keyPath")? {
        Some(v) if !v.is_nullish() => Some(Path::of_value(vm, v)?),
        _ => None,
    };
    let (i, tx) = changer(vm, c)?;
    if of::<Tx>(vm, tx).state != State::Active {
        return Err(not_active(vm));
    }
    let path = match path {
        Some(None) => return Err(bad_path(vm)),
        Some(p) => p,
        None => None,
    };
    if db(vm, i).data.store_named(&name).is_some() {
        return Err(exists(vm, &name));
    }
    let cannot_make = match &path {
        Some(Path::One(t)) => t.is_empty(),
        Some(Path::Several(_)) => true,
        None => false,
    };
    if auto && cannot_make {
        let message = "A key that is made up cannot be put at this key path.";
        return Err(dom_error(vm, "InvalidAccessError", message));
    }
    let data = &mut db(vm, i).data;
    let id = data.new_id();
    data.stores.push(Store {
        id,
        name,
        path,
        auto,
        next: 1.0,
        records: BTreeMap::new(),
        indexes: Vec::new(),
        gone: false,
    });
    page(vm).charge(300);
    of::<Tx>(vm, tx).log.undo.push(Undo::StoreAdded(id));
    let at = Source {
        store: id,
        index: None,
    };
    Ok(handle_of(vm, tx, at).into())
}
fn bad_path(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(vm, "SyntaxError", "The key path is not valid.")
}
pub fn delete_store(vm: &mut Vm, c: &Call) -> Res<Value> {
    if is::<Conn>(vm, c.this).is_none() {
        return illegal_this(vm);
    }
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let (i, tx) = changer(vm, c)?;
    if of::<Tx>(vm, tx).state != State::Active {
        return Err(not_active(vm));
    }
    let Some(store) = db(vm, i).data.store_named(&name).map(|s| s.id) else {
        return Err(no_such(vm, &name));
    };
    delete(vm, tx, Source { store, index: None });
    Ok(Value::UNDEFINED)
}
/// Scripts see a store or an index no more. It goes in its turn, since what was
/// asked for before is still about it.
fn delete(vm: &mut Vm, tx: Obj, at: Source) {
    let i = db_of(vm, tx);
    db(vm, i).data.hide(at, true);
    let t = of::<Tx>(vm, tx);
    t.log.undo.push(Undo::Hidden(at));
    t.line.push_back(Work::Drop(at));
    pump(vm, i);
}
/// The same when its turn has come.
pub fn drop_it(vm: &mut Vm, tx: Obj, at: Source) {
    let i = db_of(vm, tx);
    let data = &mut db(vm, i).data;
    let Some(place) = data.stores.iter().position(|s| s.id == at.store) else {
        return;
    };
    let Some(index) = at.index else {
        let s = data.remove_store(place);
        let log = &mut of::<Tx>(vm, tx).log;
        log.stores_gone.push(s.id);
        log.undo.push(Undo::StoreGone(place, Box::new(s)));
        return;
    };
    let all = &data.stores[place].indexes;
    let Some(place) = all.iter().position(|i| i.id == index) else {
        return;
    };
    let Some(gone) = data.remove_index(at.store, place) else {
        return;
    };
    let log = &mut of::<Tx>(vm, tx).log;
    log.redone.insert(at.store);
    let step = Undo::IndexGone(at.store, place, Box::new(gone));
    log.undo.push(step);
}

// ---- Indexes ----

fn index(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, h) = handle(vm, c, false)?;
    let (tx, at) = (h.tx, h.at);
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    if of::<Tx>(vm, tx).state == State::Finished {
        let message = "The transaction is over.";
        return Err(dom_error(vm, "InvalidStateError", message));
    }
    let Some(s) = known_store(vm, o, at).filter(|s| !s.gone) else {
        return Err(deleted(vm));
    };
    match s.index_named(&name).map(|i| i.id) {
        Some(index) => {
            let at = Source {
                index: Some(index),
                ..at
            };
            Ok(handle_of(vm, tx, at).into())
        }
        None => Err(no_such(vm, &name)),
    }
}
fn create_index(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, h) = handle(vm, c, false)?;
    let (tx, at) = (h.tx, h.at);
    need(vm, c, 2)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let path = c.arg(vm, 1);
    let path = Path::of_value(vm, path)?;
    let options = c.arg(vm, 2);
    let multi = conv::member_bool(vm, options, "multiEntry", false)?;
    let unique = conv::member_bool(vm, options, "unique", false)?;
    let i = upgrading(vm, tx, at)?;
    let s = known_store(vm, o, at);
    if s.is_some_and(|s| s.index_named(&name).is_some()) {
        return Err(exists(vm, &name));
    }
    let Some(path) = path else {
        return Err(bad_path(vm));
    };
    if multi && matches!(path, Path::Several(_)) {
        let message = "An index with many entries for a record needs a single key path.";
        return Err(dom_error(vm, "InvalidAccessError", message));
    }
    let data = &mut db(vm, i).data;
    let id = data.new_id();
    if let Some(s) = data.store_mut(at.store) {
        s.indexes.push(Index {
            id,
            name,
            path,
            unique,
            multi,
            entries: BTreeSet::new(),
            gone: false,
        });
    }
    page(vm).charge(200);
    let t = of::<Tx>(vm, tx);
    t.log.undo.push(Undo::IndexAdded(at.store, id));
    t.line.push_back(Work::Index(at.store, id));
    pump(vm, i);
    let at = Source {
        index: Some(id),
        ..at
    };
    Ok(handle_of(vm, tx, at).into())
}
fn delete_index(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (_, h) = handle(vm, c, false)?;
    let (tx, at) = (h.tx, h.at);
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let i = upgrading(vm, tx, at)?;
    let s = db(vm, i).data.store(at.store);
    let Some(index) = s.and_then(|s| s.index_named(&name)).map(|i| i.id) else {
        return Err(no_such(vm, &name));
    };
    let at = Source {
        index: Some(index),
        ..at
    };
    delete(vm, tx, at);
    Ok(Value::UNDEFINED)
}
/// Gives a new index an entry for each record that is there already.
pub fn fill(vm: &mut Vm, tx: Obj, store: u32, index: u32) -> Res<()> {
    let i = db_of(vm, tx);
    let data = &db(vm, i).data;
    let Some(s) = data.store(store) else {
        return Ok(());
    };
    let Some(of_index) = s.index(index) else {
        return Ok(());
    };
    let (path, multi) = (of_index.path.clone(), of_index.multi);
    let keys: Vec<Key> = s.records.keys().cloned().collect();
    of::<Tx>(vm, tx).log.redone.insert(store);
    for k in keys {
        vm.tick()?;
        let mark = vm.mark();
        let v = value_of(vm, i, store, &k)?;
        vm.root(v);
        let by = entries_by(vm, v, &path, multi)?;
        vm.release(mark);
        let with: Vec<(u32, Key)> = by.iter().map(|b| (index, b.clone())).collect();
        if db(vm, i).data.is_taken(store, &k, &with) {
            let message = "Two records have the same key where the index allows only one.";
            return Err(dom_error(vm, "ConstraintError", message));
        }
        db(vm, i).data.add_entries(store, &k, index, by);
        page(vm).charge(200);
    }
    if room(vm, i) == 0 {
        return Err(full(vm, f64::NAN));
    }
    Ok(())
}
fn entries_by(vm: &mut Vm, v: Value, path: &Path, multi: bool) -> Res<Vec<Key>> {
    let Some(at) = path.find(vm, v)? else {
        return Ok(Vec::new());
    };
    if multi {
        return key::several(vm, at);
    }
    Ok(key::of_value(vm, at)?.into_iter().collect())
}
/// The entries of a value in all indexes of a store.
fn entries_of(vm: &mut Vm, i: usize, store: u32, v: Value) -> Res<Vec<(u32, Key)>> {
    let all = db(vm, i)
        .data
        .store(store)
        .map_or(&[][..], |s| &s.indexes[..]);
    let all: Vec<(u32, Path, bool)> = all
        .iter()
        .filter(|i| !i.gone)
        .map(|i| (i.id, i.path.clone(), i.multi))
        .collect();
    let mut out = Vec::new();
    for (id, path, multi) in all {
        let keys = entries_by(vm, v, &path, multi)?;
        out.extend(keys.into_iter().map(|k| (id, k)));
    }
    Ok(out)
}

// ---- What can be asked for ----

fn put(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, at) = open(vm, c, true)?;
    need(vm, c, 1)?;
    let (v, key) = (c.arg(vm, 0), c.arg(vm, 1));
    let key = Some(key).filter(|k| !k.is_undefined());
    let op = put_op(vm, o, at.store, v, key, c.data == 1)?;
    ask(vm, o, op)
}
fn data_error(vm: &mut Vm, message: &str) -> kobo_js::Throw {
    dom_error(vm, "DataError", message)
}
/// Copies a value for the store and finds its key.
fn put_op(
    vm: &mut Vm,
    o: Obj,
    store: u32,
    v: Value,
    key: Option<Value>,
    only_new: bool,
) -> Res<Op> {
    let tx = of::<Handle>(vm, o).tx;
    let i = db_of(vm, tx);
    let Some(s) = db(vm, i).data.store(store) else {
        return Err(deleted(vm));
    };
    let (path, auto, plain) = (s.path.clone(), s.auto, s.indexes.is_empty());
    if path.is_some() && key.is_some() {
        let message = "The store takes the key from the value, so none can be given.";
        return Err(data_error(vm, message));
    }
    if path.is_none() && key.is_none() && !auto {
        return Err(data_error(vm, "The store needs a key for the value."));
    }
    let mut key = match key {
        Some(k) => Some(key::need(vm, k)?),
        None => None,
    };
    let (value, message) = copy(vm, tx, v)?;
    let mut entries = Some(Vec::new());
    if path.is_some() || !plain {
        let copy = again(vm, message)?;
        if let Some(path) = &path {
            key = match path.key_in(vm, copy)? {
                Some(Some(k)) => Some(k),
                Some(None) => {
                    let message = "What is at the key path cannot be a key.";
                    return Err(data_error(vm, message));
                }
                None if auto && path.takes_key(vm, copy)? => None,
                None => {
                    let message = "There is no key at the key path.";
                    return Err(data_error(vm, message));
                }
            };
        }
        // The key that is made up may be one of the entries.
        entries = match key.is_none() && path.is_some() {
            true => None,
            false => Some(entries_of(vm, i, store, copy)?),
        };
    }
    Ok(Op::Put {
        store,
        key,
        value,
        only_new,
        entries,
    })
}
/// Writes a value down. Its getters find the transaction asleep.
fn copy(vm: &mut Vm, tx: Obj, v: Value) -> Res<(Written, Message)> {
    of::<Tx>(vm, tx).state = State::Inactive;
    let message = cloning::write_to_keep(vm, v);
    let t = of::<Tx>(vm, tx);
    if t.state == State::Inactive {
        t.state = State::Active;
    }
    let message = message?;
    Ok((written(&message), message))
}
fn written(m: &Message) -> Written {
    let mut others = Vec::new();
    let bytes = m.to_bytes(&mut others);
    Written { bytes, others }
}
fn again(vm: &mut Vm, mut m: Message) -> Res<Value> {
    let v = cloning::read(vm, &mut m)?.0;
    Ok(vm.root(v))
}
/// What a cursor puts in the place of the record it is at.
pub fn update_op(vm: &mut Vm, tx: Obj, store: u32, own: &Key, v: Value) -> Res<Op> {
    let i = db_of(vm, tx);
    let (value, message) = copy(vm, tx, v)?;
    let copy = again(vm, message)?;
    let path = db(vm, i).data.store(store).and_then(|s| s.path.clone());
    if let Some(path) = path {
        if path.key_in(vm, copy)?.flatten().as_ref() != Some(own) {
            let message = "The new value has another key than the record.";
            return Err(data_error(vm, message));
        }
    }
    Ok(Op::Put {
        store,
        key: Some(own.clone()),
        value,
        only_new: false,
        entries: Some(entries_of(vm, i, store, copy)?),
    })
}

fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, at) = open(vm, c, false)?;
    need(vm, c, 1)?;
    let r = c.arg(vm, 0);
    let r = range_of(vm, r, false)?;
    let op = if c.data == 1 {
        Op::GetKey(at, r)
    } else {
        Op::Get(at, r)
    };
    ask(vm, o, op)
}
fn get_all(vm: &mut Vm, c: &Call) -> Res<Value> {
    let what = [What::Values, What::Keys, What::Records][c.data as usize];
    let first = c.arg(vm, 0);
    let options = what == What::Records || (first.is_object() && !super::may_be_range(vm, first));
    let (mut query, mut most, mut way) = (first, c.arg(vm, 1), Way::Next);
    if options {
        most = conv::member(vm, first, "count")?.unwrap_or(Value::UNDEFINED);
        most = count_of(vm, most)?;
        if let Some(v) = conv::member(vm, first, "direction")? {
            way = cursor::way_of(vm, v)?;
        }
        query = conv::member(vm, first, "query")?.unwrap_or(Value::UNDEFINED);
        vm.root(query);
    } else {
        most = count_of(vm, most)?;
    }
    let (o, at) = open(vm, c, false)?;
    let range = range_of(vm, query, true)?;
    let most = match most.as_num() {
        Some(n) if n > 0.0 => n as usize,
        _ => usize::MAX,
    };
    let op = Op::All {
        at,
        range,
        way,
        most,
        what,
    };
    ask(vm, o, op)
}
fn count_of(vm: &mut Vm, v: Value) -> Res<Value> {
    if v.is_undefined() {
        return Ok(v);
    }
    Ok(Value::num(conv::enforce(vm, v, 0.0, 4_294_967_295.0)?))
}
fn count(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, at) = open(vm, c, false)?;
    let r = c.arg(vm, 0);
    let r = range_of(vm, r, true)?;
    ask(vm, o, Op::Count(at, r))
}
fn open_cursor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let way = c.arg(vm, 1);
    let way = cursor::way_of(vm, way)?;
    let (o, at) = open(vm, c, false)?;
    let r = c.arg(vm, 0);
    let r = range_of(vm, r, true)?;
    let tx = of::<Handle>(vm, o).tx;
    // A method of another window makes them where the store is.
    let (request, cursor) = vm.in_realm(vm.realm_of(o), |vm| {
        let request = new_request(vm, o.into(), Some(tx));
        let cursor = cursor::new(vm, tx, o, at, request, r, way, c.data == 1);
        (request, cursor)
    });
    let op = Op::Cursor {
        cursor,
        steps: 1,
        target: None,
    };
    place(vm, tx, request, op)?;
    Ok(request.into())
}

// ---- Doing it ----

/// The value of a record, made anew.
pub fn value_of(vm: &mut Vm, i: usize, store: u32, k: &Key) -> Res<Value> {
    let d = db(vm, i);
    let Some(r) = d.data.record(store, k) else {
        return Ok(Value::UNDEFINED);
    };
    let (bytes, others) = (r.value.bytes.clone(), r.value.others.clone());
    let message = match bytes {
        Some(b) => Message::from_bytes(&b, &others),
        None => {
            let (origin, name) = (d.origin.clone(), d.name.clone());
            let mut key = cloning::bytes::Out::default();
            k.write(&mut key);
            let b = shell(vm).record(&origin, &name, store, &key.0);
            b.and_then(|b| Message::from_bytes(&b, &others))
        }
    };
    match message {
        Some(mut m) => Ok(cloning::read(vm, &mut m)?.0),
        None => {
            let message = "The value could not be read from where it is kept.";
            Err(dom_error(vm, "UnknownError", message))
        }
    }
}
pub fn run(vm: &mut Vm, tx: Obj, op: Op) -> Res<Value> {
    let i = db_of(vm, tx);
    match op {
        Op::Get(at, r) => match db(vm, i).data.first(at, &r) {
            Some((_, own)) => value_of(vm, i, at.store, &own),
            None => Ok(Value::UNDEFINED),
        },
        Op::GetKey(at, r) => {
            let found = db(vm, i).data.first(at, &r);
            Ok(found.map_or(Value::UNDEFINED, |p| p.1.value(vm)))
        }
        Op::All {
            at,
            range,
            way,
            most,
            what,
        } => {
            let all = db(vm, i).data.all(at, &range, way, most);
            let list = vm.new_array(Vec::new());
            vm.root(list.into());
            for (n, (key, own)) in all.into_iter().enumerate() {
                vm.tick()?;
                let mark = vm.mark();
                let v = match what {
                    What::Keys => own.value(vm),
                    What::Values => value_of(vm, i, at.store, &own)?,
                    What::Records => {
                        let v = value_of(vm, i, at.store, &own)?;
                        vm.root(v);
                        let key = key.value(vm);
                        vm.root(key);
                        let own = own.value(vm);
                        crate::idl::new_object(vm, &RECORD, Shown([key, own, v])).into()
                    }
                };
                vm.root(v);
                let at = vm.to_key(Value::from_usize(n))?;
                vm.create_data(list, at, v)?;
                vm.release(mark);
            }
            Ok(list.into())
        }
        Op::Count(at, r) => Ok(Value::from_usize(db(vm, i).data.count(at, &r))),
        Op::Delete(store, r) => {
            let at = Source { store, index: None };
            for (k, _) in db(vm, i).data.all(at, &r, Way::Next, usize::MAX) {
                vm.tick()?;
                change(vm, tx, store, &k, None);
            }
            Ok(Value::UNDEFINED)
        }
        Op::Put {
            store,
            key,
            value,
            only_new,
            entries,
        } => {
            let k = store_record(vm, tx, store, key, value, only_new, entries)?;
            Ok(k.value(vm))
        }
        Op::Cursor {
            cursor,
            steps,
            target,
        } => cursor::advance(vm, i, cursor, steps, target),
    }
}
/// Puts a record in the place of another or takes it away, and notes how that
/// can be undone.
fn change(vm: &mut Vm, tx: Obj, store: u32, k: &Key, new: Option<Record>) {
    let i = db_of(vm, tx);
    let old = db(vm, i).data.replace(store, k, new);
    let log = &mut of::<Tx>(vm, tx).log;
    if log.records.insert((store, k.clone())) {
        log.undo.push(Undo::Record(store, k.clone(), old));
    }
}
fn count_on(vm: &mut Vm, tx: Obj, store: u32, next: f64) {
    let i = db_of(vm, tx);
    let Some(s) = db(vm, i).data.store_mut(store) else {
        return;
    };
    let old = std::mem::replace(&mut s.next, next);
    let log = &mut of::<Tx>(vm, tx).log;
    if log.counted.insert(store) {
        log.undo.push(Undo::Next(store, old));
    }
}
fn store_record(
    vm: &mut Vm,
    tx: Obj,
    store: u32,
    key: Option<Key>,
    mut value: Written,
    only_new: bool,
    entries: Option<Vec<(u32, Key)>>,
) -> Res<Key> {
    let i = db_of(vm, tx);
    let Some(s) = db(vm, i).data.store(store) else {
        return Err(deleted(vm));
    };
    let (auto, next, path) = (s.auto, s.next, s.path.clone());
    let mut entries = entries.unwrap_or_default();
    // It only counts when the record gets in.
    let mut goes_to = None;
    let k = match key {
        Some(k) => {
            if let Key::Number(n) = k {
                goes_to = (auto && n >= next).then(|| key_after(n));
            }
            k
        }
        None => {
            if next > LAST_KEY {
                let message = "The store has no more keys to give.";
                return Err(dom_error(vm, "ConstraintError", message));
            }
            goes_to = Some(key_after(next));
            let k = Key::Number(next);
            if let Some(path) = path {
                let message = Message::from_bytes(&value.bytes, &value.others);
                let Some(message) = message else {
                    return Err(data_error(vm, "The value was not written."));
                };
                let v = again(vm, message)?;
                path.put_key(vm, v, &k)?;
                value = written(&cloning::write_to_keep(vm, v)?);
                entries = entries_of(vm, i, store, v)?;
            }
            k
        }
    };
    let taken = {
        let data = &db(vm, i).data;
        let there = only_new && data.record(store, &k).is_some();
        there || data.is_taken(store, &k, &entries)
    };
    if taken {
        let message = "There is a record with this key already.";
        return Err(dom_error(vm, "ConstraintError", message));
    }
    let size = value.bytes.len();
    let record = Record {
        value: Stored {
            bytes: Some(value.bytes.into()),
            size,
            others: Rc::from(value.others),
        },
        entries,
    };
    let data = &db(vm, i).data;
    let more = data.size_with(store, &k, &record).saturating_sub(data.used);
    if more > room(vm, i) {
        return Err(full(vm, more as f64));
    }
    page(vm).charge(more);
    if let Some(n) = goes_to {
        count_on(vm, tx, store, n);
    }
    change(vm, tx, store, &k, Some(record));
    Ok(k)
}
fn full(vm: &mut Vm, wanted: f64) -> kobo_js::Throw {
    let message = "The page's databases are full.";
    let quota = super::quota(vm) as f64;
    quota_error(vm, message, quota, wanted)
}
