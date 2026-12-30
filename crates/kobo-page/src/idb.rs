//! IndexedDB: databases of a site's own, with stores of records that are found
//! by their keys.
//!
//! Everything a script asks for is done later, in the line of the transaction
//! it belongs to, one request in each turn. The databases themselves are in
//! [`data`]; the program around the page is told what each transaction has
//! changed when that is over, and may keep it; see [`crate::shell::Shell`].

mod cursor;
pub mod data;
pub mod files;
pub mod key;
mod store;

use crate::conv;
use crate::error::{dom_error, exception, quota_error};
use crate::event::{dispatch, trusted, Target, BUBBLES, EVENT, EVENT_TARGET, QUIET};
use crate::handler::on;
use crate::idl::{illegal_this, need, op, ro, single, this_single, Interface, INTERFACE};
use crate::kinds::VERSION_CHANGE_EVENT;
use crate::page::{page, Page, Part};
use crate::shell::{shell, Change, Kept};
use crate::streams::{host_data, is, of};
use crate::task::queue_for;
use crate::windows::MAIN;
use data::{Database, Source, Undo};
use key::{Key, Path, Range};
use kobo_dom::Text;
use kobo_js::data::Kind;
use kobo_js::realm::RealmId;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::{BTreeSet, HashSet, VecDeque};

// ---- What there is ----

/// A database, whether it is there already or not.
struct Db {
    origin: String,
    name: Text,
    data: Database,
    /// Its records are here too, and not only its plan.
    loaded: bool,
    /// The connections that are open.
    conns: Vec<Obj>,
    /// The transactions that are not over, in the order they were made.
    txs: Vec<Obj>,
    /// Those who wait for it to be opened or deleted, one after another.
    line: VecDeque<Wait>,
    /// The version that others still see while it is being changed.
    before: Option<f64>,
}
struct Wait {
    request: Obj,
    /// The version that is asked for, or that it be deleted.
    want: Want,
    stage: Stage,
}
#[derive(Clone, Copy)]
enum Want {
    Open(Option<f64>),
    Delete,
}
enum Stage {
    New,
    /// These connections are yet to hear that another version is wanted.
    Telling(Vec<Obj>),
    /// Some connections stay open, and the request has been told so.
    Blocked,
    /// The stores are being changed by this connection.
    Upgrading(Obj),
}
#[derive(Default)]
struct Idb {
    all: Vec<Db>,
    /// The origins whose databases the program around the page has named.
    known: HashSet<String>,
    /// Transactions made since the last script ended, which take requests
    /// until then.
    fresh: Vec<Obj>,
    /// Windows and workers that have gone.
    left: Vec<RealmId>,
}
impl Part for Idb {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn weigh(&self) -> usize {
        // Keys and entries are counted with what they take where they are kept,
        // and that is about what they take here.
        let of = |d: &Db| {
            let values: usize = d.data.used.min(d.data.here + d.data.used / 4);
            300 + d.name.bytes() + if d.loaded { values } else { 0 }
        };
        self.all.iter().map(of).sum()
    }
    fn trace(&self, m: &mut Marker) {
        self.fresh.iter().for_each(|&o| m.object(o));
        for d in &self.all {
            d.conns.iter().chain(&d.txs).for_each(|&o| m.object(o));
            for w in &d.line {
                m.object(w.request);
                match &w.stage {
                    Stage::Telling(all) => all.iter().for_each(|&o| m.object(o)),
                    Stage::Upgrading(conn) => m.object(*conn),
                    Stage::New | Stage::Blocked => {}
                }
            }
        }
    }
}
fn idb(vm: &mut Vm) -> &mut Idb {
    page(vm).part::<Idb>()
}
fn db(vm: &mut Vm, i: usize) -> &mut Db {
    &mut idb(vm).all[i]
}
/// The database of the running window with this name.
fn find(vm: &mut Vm, name: &Text) -> Res<usize> {
    let origin = origin(vm)?;
    let all = &mut idb(vm).all;
    let at = all
        .iter()
        .position(|d| d.name == *name && d.origin == origin);
    if let Some(i) = at {
        return Ok(i);
    }
    all.push(Db {
        origin,
        name: name.clone(),
        data: Database::default(),
        loaded: true,
        conns: Vec::new(),
        txs: Vec::new(),
        line: VecDeque::new(),
        before: None,
    });
    let i = all.len() - 1;
    page(vm).charge(300);
    Ok(i)
}
/// Whose databases the running window sees, once they are known here.
fn origin(vm: &mut Vm) -> Res<String> {
    let url = crate::handler::page_url(vm);
    let origin = match crate::handler::page_origin(vm) {
        o if o == "null" && url.starts_with("file:") => "file://".into(),
        o if o == "null" => {
            return Err(dom_error(
                vm,
                "SecurityError",
                "This page cannot keep databases.",
            ))
        }
        o => o,
    };
    let r = vm.realm();
    let origin = crate::asker::kept_for(page(vm), r, origin);
    know(vm, &origin);
    Ok(origin)
}
/// Asks the program for the databases of an origin, once.
pub(crate) fn know(vm: &mut Vm, origin: &str) {
    if !idb(vm).known.insert(origin.into()) {
        return;
    }
    let all = shell(vm).databases(origin);
    #[cfg(feature = "offline")]
    let all = {
        let ours = |d: &(Text, Vec<u8>)| !crate::offline::is_kept_as(&d.0);
        let (all, others) = all.into_iter().partition(ours);
        crate::offline::shelf::learn(vm, origin, others);
        let all: Vec<_> = all;
        all
    };
    for (name, plan) in all {
        let Some(data) = Database::from_plan(&plan) else {
            continue;
        };
        idb(vm).all.push(Db {
            origin: origin.into(),
            name,
            data,
            loaded: false,
            conns: Vec::new(),
            txs: Vec::new(),
            line: VecDeque::new(),
            before: None,
        });
    }
}
/// How much of what an origin may keep its databases take.
pub(crate) fn used(vm: &mut Vm, origin: &str) -> usize {
    know(vm, origin);
    let all = idb(vm).all.iter().filter(|d| d.origin == origin);
    // One without a version is not there, or not yet.
    let plan = |d: &Db| match d.data.version > 0.0 {
        true => 300 + d.name.bytes() + d.data.stores.len() * 100,
        false => 0,
    };
    all.map(|d| d.data.used + plan(d)).sum()
}
fn load(vm: &mut Vm, i: usize) {
    let d = db(vm, i);
    if d.loaded {
        return;
    }
    d.loaded = true;
    let (origin, name) = (d.origin.clone(), d.name.clone());
    let heads = shell(vm).records(&origin, &name);
    let data = &mut db(vm, i).data;
    data.used = 0;
    for (store, head) in heads {
        data.take_head(store, &head);
    }
    let size = data.used / 4;
    page(vm).charge(size);
}

/// What `IDBDatabase` is: a connection to a database.
pub struct Conn {
    db: usize,
    version: f64,
    /// Nothing new is to happen over it.
    closing: bool,
    upgrade: Option<Obj>,
    /// The stores there were when it was closed.
    names: Option<Vec<Text>>,
}
host_data!(Conn, |s, m| {
    s.upgrade.iter().for_each(|&o| m.object(o));
});

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    ReadOnly,
    ReadWrite,
    Upgrade,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// It takes requests.
    Active,
    Inactive,
    Committing,
    Finished,
}
enum Work {
    Ask(Obj, store::Op),
    /// Fills a new index with what is in the store already.
    Index(u32, u32),
    /// Lets go of a store or an index that has been deleted.
    Drop(Source),
}
struct Tx {
    db: usize,
    conn: Obj,
    mode: Mode,
    /// The stores it is about, and their names.
    scope: Vec<u32>,
    names: Vec<Text>,
    state: State,
    durability: u32,
    /// What is to be done, one thing in each turn.
    line: VecDeque<Work>,
    /// A turn for it is on its way.
    busy: bool,
    started: bool,
    error: Value,
    /// The objects made for its stores and indexes.
    handles: Vec<(Source, Obj)>,
    log: Log,
}
/// What a transaction has changed.
#[derive(Default)]
struct Log {
    /// How to take it back, the last first.
    undo: Vec<Undo>,
    records: BTreeSet<(u32, Key)>,
    /// Stores whose next made-up key is another one now.
    counted: BTreeSet<u32>,
    stores_gone: Vec<u32>,
    /// Stores where the entries of all records are others.
    redone: BTreeSet<u32>,
}
host_data!(
    Tx,
    |s, m| {
        m.object(s.conn);
        m.value(s.error);
        s.handles.iter().for_each(|h| m.object(h.1));
        for w in &s.line {
            if let Work::Ask(o, op) = w {
                m.object(*o);
                op.trace(m);
            }
        }
    },
    |s| {
        let ops = s.line.iter().map(|w| match w {
            Work::Ask(_, op) => op.weigh(),
            Work::Index(..) | Work::Drop(_) => 50,
        });
        500 + ops.sum::<usize>() + (s.log.undo.len() + s.log.records.len()) * 150
    }
);

/// `IDBRequest`.
struct Request {
    source: Value,
    tx: Option<Obj>,
    done: bool,
    result: Value,
    error: Value,
}
host_data!(Request, |s, m| {
    m.value(s.source);
    m.value(s.result);
    m.value(s.error);
    s.tx.iter().for_each(|&o| m.object(o));
});
fn new_request(vm: &mut Vm, source: Value, tx: Option<Obj>) -> Obj {
    let i = if tx.is_none() {
        &OPEN_REQUEST
    } else {
        &REQUEST
    };
    let data = Request {
        source,
        tx,
        done: false,
        result: Value::UNDEFINED,
        error: Value::NULL,
    };
    crate::idl::new_object(vm, i, data)
}

/// What an event at an object goes on to: from a request to its transaction and
/// from there to the database.
pub fn around(vm: &Vm, o: Obj) -> Vec<Obj> {
    let v = Value::from(o);
    let tx = match vm.host_data::<Request>(v) {
        Some(r) => r.tx,
        None => None,
    };
    let last = tx.unwrap_or(o);
    let conn = vm.host_data::<Tx>(last.into()).map(|t| t.conn);
    tx.into_iter().chain(conn).collect()
}

// ---- The interfaces ----

static FACTORY: Interface = Interface {
    name: "IDBFactory",
    methods: &[
        op("open", 1, open),
        op("deleteDatabase", 1, |vm, c| {
            this_single(vm, c, &FACTORY)?;
            need(vm, c, 1)?;
            let name = c.arg(vm, 0);
            let name = conv::text(vm, name)?;
            wait(vm, &name, Want::Delete)
        }),
        op("databases", 0, |vm, c| {
            crate::idl::promised(vm, |vm| {
                this_single(vm, c, &FACTORY)?;
                databases(vm)
            })
        }),
        op("cmp", 2, |vm, c| {
            this_single(vm, c, &FACTORY)?;
            need(vm, c, 2)?;
            let (a, b) = (c.arg(vm, 0), c.arg(vm, 1));
            let (a, b) = (key::need(vm, a)?, key::need(vm, b)?);
            Ok(Value::int(a.cmp(&b) as i32))
        }),
    ],
    ..INTERFACE
};
static REQUEST: Interface = Interface {
    name: "IDBRequest",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("result", |vm, c| {
            let r = answered(vm, c)?;
            Ok(r.result)
        }),
        ro("error", |vm, c| {
            let r = answered(vm, c)?;
            Ok(r.error)
        }),
        ro("source", |vm, c| {
            let r = request(vm, c)?;
            Ok(r.source)
        }),
        ro("transaction", |vm, c| {
            let r = request(vm, c)?;
            Ok(r.tx.map_or(Value::NULL, Value::from))
        }),
        ro("readyState", |vm, c| {
            let done = request(vm, c)?.done;
            Ok(vm.new_str(if done { "done" } else { "pending" }))
        }),
        on("onsuccess"),
        on("onerror"),
    ],
    ..INTERFACE
};
static OPEN_REQUEST: Interface = Interface {
    name: "IDBOpenDBRequest",
    parent: Some(&REQUEST),
    attrs: &[on("onblocked"), on("onupgradeneeded")],
    ..INTERFACE
};
static DATABASE: Interface = Interface {
    name: "IDBDatabase",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("name", |vm, c| {
            let i = conn(vm, c)?.1.db;
            let name = db(vm, i).name.clone();
            Ok(conv::value(vm, &name))
        }),
        ro("version", |vm, c| Ok(Value::num(conn(vm, c)?.1.version))),
        ro("objectStoreNames", |vm, c| {
            let (_, conn) = conn(vm, c)?;
            let (i, names) = (conn.db, conn.names.clone());
            let names = names.unwrap_or_else(|| db(vm, i).data.names());
            Ok(crate::names::new_list(vm, names))
        }),
        on("onabort"),
        on("onclose"),
        on("onerror"),
        on("onversionchange"),
    ],
    methods: &[
        op("transaction", 1, transaction),
        op("close", 0, |vm, c| {
            let (_, conn) = conn(vm, c)?;
            conn.closing = true;
            let i = conn.db;
            settle(vm, i);
            Ok(Value::UNDEFINED)
        }),
        op("createObjectStore", 1, store::create_store),
        op("deleteObjectStore", 1, store::delete_store),
    ],
    ..INTERFACE
};
static MODES: [&str; 3] = ["readonly", "readwrite", "versionchange"];
static DURABILITY: [&str; 3] = ["default", "strict", "relaxed"];
static TRANSACTION: Interface = Interface {
    name: "IDBTransaction",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("objectStoreNames", |vm, c| {
            let t = this_tx(vm, c.this)?;
            let t = of::<Tx>(vm, t);
            let (conn, mode, names) = (t.conn, t.mode, t.names.clone());
            let of_conn = of::<Conn>(vm, conn);
            let (i, last) = (of_conn.db, of_conn.names.clone());
            let names = match mode {
                Mode::Upgrade => last.unwrap_or_else(|| db(vm, i).data.names()),
                _ => names,
            };
            Ok(crate::names::new_list(vm, names))
        }),
        ro("mode", |vm, c| {
            let t = this_tx(vm, c.this)?;
            let t = of::<Tx>(vm, t);
            let mode = MODES[t.mode as usize];
            Ok(vm.new_str(mode))
        }),
        ro("durability", |vm, c| {
            let t = this_tx(vm, c.this)?;
            let t = of::<Tx>(vm, t);
            let name = DURABILITY[t.durability as usize];
            Ok(vm.new_str(name))
        }),
        ro("db", |vm, c| {
            let t = this_tx(vm, c.this)?;
            Ok(of::<Tx>(vm, t).conn.into())
        }),
        ro("error", |vm, c| {
            let t = this_tx(vm, c.this)?;
            Ok(of::<Tx>(vm, t).error)
        }),
        on("onabort"),
        on("oncomplete"),
        on("onerror"),
    ],
    methods: &[
        op("objectStore", 1, store::store_of_tx),
        op("commit", 0, |vm, c| {
            let o = this_tx(vm, c.this)?;
            let t = of::<Tx>(vm, o);
            if t.state != State::Active {
                return Err(dom_error(
                    vm,
                    "InvalidStateError",
                    "The transaction is not active.",
                ));
            }
            t.state = State::Committing;
            let i = t.db;
            pump(vm, i);
            Ok(Value::UNDEFINED)
        }),
        op("abort", 0, |vm, c| {
            let o = this_tx(vm, c.this)?;
            let state = of::<Tx>(vm, o).state;
            if matches!(state, State::Committing | State::Finished) {
                return Err(dom_error(
                    vm,
                    "InvalidStateError",
                    "The transaction is over already.",
                ));
            }
            abort(vm, o, Value::NULL);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
static KEY_RANGE: Interface = Interface {
    name: "IDBKeyRange",
    attrs: &[
        ro("lower", bound).with(0),
        ro("upper", bound).with(1),
        ro("lowerOpen", leaves_out_end).with(0),
        ro("upperOpen", leaves_out_end).with(1),
    ],
    methods: &[op("includes", 1, |vm, c| {
        let r = range(vm, c)?.clone();
        need(vm, c, 1)?;
        let k = c.arg(vm, 0);
        let k = key::need(vm, k)?;
        Ok(Value::bool(r.holds(&k)))
    })],
    statics: &[
        op("only", 1, |vm, c| {
            need(vm, c, 1)?;
            let k = c.arg(vm, 0);
            let k = key::need(vm, k)?;
            Ok(new_range(vm, Range::only(k)))
        }),
        op("lowerBound", 1, |vm, c| {
            need(vm, c, 1)?;
            let end = one_end(vm, c, 0, 1)?;
            let (lower, upper) = (Some(end), None);
            Ok(new_range(vm, Range { lower, upper }))
        }),
        op("upperBound", 1, |vm, c| {
            need(vm, c, 1)?;
            let end = one_end(vm, c, 0, 1)?;
            let (lower, upper) = (None, Some(end));
            Ok(new_range(vm, Range { lower, upper }))
        }),
        op("bound", 2, |vm, c| {
            need(vm, c, 2)?;
            let lower = one_end(vm, c, 0, 2)?;
            let upper = one_end(vm, c, 1, 3)?;
            if lower.0 > upper.0 || (lower.0 == upper.0 && (lower.1 || upper.1)) {
                let message = "No key can be in this range.";
                return Err(dom_error(vm, "DataError", message));
            }
            let (lower, upper) = (Some(lower), Some(upper));
            Ok(new_range(vm, Range { lower, upper }))
        }),
    ],
    ..INTERFACE
};
struct RangeData(Range);
host_data!(RangeData, |_s, _m| {}, |s| {
    let ends = s.0.lower.iter().chain(&s.0.upper);
    100 + ends.map(|e| e.0.weigh()).sum::<usize>()
});
fn new_range(vm: &mut Vm, r: Range) -> Value {
    crate::idl::new_object(vm, &KEY_RANGE, RangeData(r)).into()
}
fn range<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a Range> {
    if vm.host_data::<RangeData>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(&vm.host_data::<RangeData>(c.this).expect("just looked").0)
}
fn one_end(vm: &mut Vm, c: &Call, at: usize, open: usize) -> Res<(Key, bool)> {
    let k = c.arg(vm, at);
    let k = key::need(vm, k)?;
    let open = c.arg(vm, open);
    Ok((k, vm.truthy(open)))
}
fn end_of(vm: &mut Vm, c: &Call) -> Res<Option<(Key, bool)>> {
    let r = range(vm, c)?;
    let end = if c.data == 0 { &r.lower } else { &r.upper };
    Ok(end.clone())
}
fn bound(vm: &mut Vm, c: &Call) -> Res<Value> {
    let end = end_of(vm, c)?;
    let o = c.this.as_object().expect("it has a range");
    let slots = &page(vm).slots;
    let slot = if c.data == 0 {
        slots.slot_a
    } else {
        slots.slot_b
    };
    crate::idl::same(vm, o, slot, |vm| {
        Ok(end.map_or(Value::UNDEFINED, |e| e.0.value(vm)))
    })
}
fn leaves_out_end(vm: &mut Vm, c: &Call) -> Res<Value> {
    // A side without an end counts as open.
    Ok(Value::bool(end_of(vm, c)?.is_none_or(|e| e.1)))
}
/// The keys a script asks for with a range or with one key. Nothing at all
/// stands for all of them where that is allowed.
fn range_of(vm: &mut Vm, v: Value, all: bool) -> Res<Range> {
    if let Some(r) = vm.host_data::<RangeData>(v) {
        return Ok(r.0.clone());
    }
    if v.is_nullish() {
        return match all {
            true => Ok(Range::default()),
            false => Err(dom_error(vm, "DataError", "No key was given.")),
        };
    }
    Ok(Range::only(key::need(vm, v)?))
}

/// Whether an object is given as a range or a key, valid or not, and not as a
/// list of options.
fn may_be_range(vm: &mut Vm, v: Value) -> bool {
    let Some(o) = v.as_object() else { return true };
    let kind = &vm.heap.head(o).kind;
    vm.host_data::<RangeData>(v).is_some()
        || matches!(kind, Kind::Date(_) | Kind::Array(_) | Kind::Buffer(_))
        || matches!(kind, Kind::Typed(_) | Kind::DataView(_))
}
fn request<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Request> {
    match is::<Request>(vm, c.this) {
        Some(o) => Ok(of(vm, o)),
        None => illegal_this(vm),
    }
}
fn answered<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Request> {
    if !request(vm, c)?.done {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "The request has not been answered yet.",
        ));
    }
    request(vm, c)
}
fn conn<'a>(vm: &'a mut Vm, c: &Call) -> Res<(Obj, &'a mut Conn)> {
    match is::<Conn>(vm, c.this) {
        Some(o) => Ok((o, of(vm, o))),
        None => illegal_this(vm),
    }
}
fn this_tx(vm: &mut Vm, v: Value) -> Res<Obj> {
    match is::<Tx>(vm, v) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}

pub fn install(vm: &mut Vm) {
    for i in [
        &FACTORY,
        &REQUEST,
        &OPEN_REQUEST,
        &DATABASE,
        &TRANSACTION,
        &KEY_RANGE,
        &store::OBJECT_STORE,
        &store::INDEX,
        &store::RECORD,
        &cursor::CURSOR,
        &cursor::CURSOR_WITH_VALUE,
    ] {
        crate::idl::install(vm, i);
    }
    let factory = single(vm, &FACTORY);
    page(vm).part::<Factory>().0 = Some(factory);
    let g = vm.global;
    let own = ro("indexedDB", |vm, _| {
        let o = page(vm).part::<Factory>().0;
        Ok(o.map_or(Value::UNDEFINED, Value::from))
    });
    crate::idl::members(vm, g, &[own], &[]);
}
/// `indexedDB` of a window.
#[derive(Default)]
struct Factory(Option<Obj>);
impl Part for Factory {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.0.iter().for_each(|&o| m.object(o));
    }
}

fn databases(vm: &mut Vm) -> Res<Value> {
    let origin = origin(vm)?;
    let all = idb(vm).all.iter();
    let there = all.filter(|d| d.origin == origin && !d.name.eq_str(files::NAME));
    let there = there.map(|d| (d.name.clone(), d.before.unwrap_or(d.data.version)));
    let there: Vec<_> = there.filter(|d| d.1 > 0.0).collect();
    let mut out = Vec::new();
    for (name, version) in there {
        let name = conv::value(vm, &name);
        vm.root(name);
        let entry = conv::dict(vm, &[("name", name), ("version", Value::num(version))]);
        out.push(vm.root(entry.into()));
    }
    let out = vm.new_array(out);
    vm.root(out.into());
    let p = vm.new_promise();
    vm.root(p.into());
    vm.resolve_promise(p, out.into());
    Ok(p.into())
}

// ---- Opening and deleting ----

fn open(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &FACTORY)?;
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let version = c.arg(vm, 1);
    let version = match version.is_undefined() {
        true => None,
        false => {
            let last = 9_007_199_254_740_991.0;
            let version = conv::enforce(vm, version, 0.0, last)?;
            if version == 0.0 {
                return Err(vm.type_error("The version cannot be 0."));
            }
            Some(version)
        }
    };
    wait(vm, &name, Want::Open(version))
}
fn wait(vm: &mut Vm, name: &Text, want: Want) -> Res<Value> {
    if name.eq_str(files::NAME) {
        let why = "No database can have this name.";
        return Err(dom_error(vm, "SecurityError", why));
    }
    #[cfg(feature = "offline")]
    if crate::offline::is_kept_as(name) {
        // The caches of the origin are kept under such names.
        return Err(vm.type_error("A database cannot have this name."));
    }
    let i = find(vm, name)?;
    let request = new_request(vm, Value::NULL, None);
    let line = &mut db(vm, i).line;
    line.push_back(Wait {
        request,
        want,
        stage: Stage::New,
    });
    if line.len() == 1 {
        call_line(vm, i);
    }
    Ok(request.into())
}
/// Has the first one in the line looked at again.
fn call_line(vm: &mut Vm, i: usize) {
    if let Some(o) = db(vm, i).line.front().map(|w| w.request) {
        queue_for(vm, o, serve, Value::from_usize(i));
    }
}
fn next_in_line(vm: &mut Vm, i: usize) {
    db(vm, i).line.pop_front();
    call_line(vm, i);
}
/// Goes one step further with the first one that waits for a database.
fn serve(vm: &mut Vm, v: Value) -> Res<()> {
    let i = v.as_num().unwrap_or(0.0) as usize;
    load(vm, i);
    let d = db(vm, i);
    let Some(w) = d.line.front_mut() else {
        return Ok(());
    };
    let (request, want) = (w.request, w.want);
    let old = d.data.version;
    let new = match want {
        Want::Open(v) => Some(v.unwrap_or(old.max(1.0))),
        Want::Delete => None,
    };
    match &mut w.stage {
        Stage::Upgrading(_) => return Ok(()),
        Stage::New => {
            if new.is_some_and(|n| n < old) {
                let message = format!("The database has the higher version {old}.");
                let e = exception(vm, "VersionError", &message);
                vm.root(e);
                next_in_line(vm, i);
                return fail(vm, request, e).map(|_| ());
            }
            if new == Some(old) {
                let conn = connect(vm, i, old);
                next_in_line(vm, i);
                return succeed(vm, request, conn.into());
            }
            let others = d.conns.clone();
            w.stage = Stage::Telling(others.clone());
            for o in others {
                queue_for(vm, o, tell, o.into());
            }
        }
        Stage::Telling(_) | Stage::Blocked => {}
    }
    let d = db(vm, i);
    let Some(w) = d.line.front_mut() else {
        return Ok(());
    };
    if let Stage::Telling(left) = &mut w.stage {
        left.retain(|o| d.conns.contains(o));
        if !left.is_empty() {
            return Ok(());
        }
    }
    if !d.conns.is_empty() {
        if matches!(w.stage, Stage::Blocked) {
            return Ok(());
        }
        w.stage = Stage::Blocked;
        let e = version_event(vm, "blocked", old, new);
        dispatch(vm, Target::Obj(request), e)?;
        // They may have closed only now.
        call_line(vm, i);
        return Ok(());
    }
    match new {
        Some(version) => upgrade(vm, i, request, version),
        None => {
            let d = db(vm, i);
            d.data = Database::default();
            let (origin, name) = (d.origin.clone(), d.name.clone());
            shell(vm).keep(&origin, &name, &[Change::Gone]);
            next_in_line(vm, i);
            let r = of::<Request>(vm, request);
            r.done = true;
            let e = version_event(vm, "success", old, None);
            dispatch(vm, Target::Obj(request), e).map(|_| ())
        }
    }
}
fn version_event(vm: &mut Vm, kind: &str, old: f64, new: Option<f64>) -> Obj {
    let fields = [
        ("oldVersion", Value::num(old)),
        ("newVersion", new.map_or(Value::NULL, Value::num)),
    ];
    trusted(vm, &VERSION_CHANGE_EVENT, kind, QUIET, &fields)
}
/// Asks a connection to make way for another version.
fn tell(vm: &mut Vm, v: Value) -> Res<()> {
    let Some(o) = v.as_object() else {
        return Ok(());
    };
    let (i, closing) = (of::<Conn>(vm, o).db, of::<Conn>(vm, o).closing);
    let d = db(vm, i);
    let old = d.data.version;
    let Some(w) = d.line.front_mut() else {
        return Ok(());
    };
    let new = match w.want {
        Want::Open(v) => Some(v.unwrap_or(1.0)),
        Want::Delete => None,
    };
    if let Stage::Telling(left) = &mut w.stage {
        left.retain(|&x| x != o);
    }
    let mut done = Ok(true);
    if !closing {
        let e = version_event(vm, "versionchange", old, new);
        done = dispatch(vm, Target::Obj(o), e);
    }
    // Being blocked is told at once, before a timer that was set to close it.
    if db(vm, i).conns.is_empty() {
        call_line(vm, i);
    } else {
        serve(vm, Value::num(i as f64))?;
    }
    done.map(|_| ())
}
fn connect(vm: &mut Vm, i: usize, version: f64) -> Obj {
    let data = Conn {
        db: i,
        version,
        closing: false,
        upgrade: None,
        names: None,
    };
    let o = crate::idl::new_object(vm, &DATABASE, data);
    db(vm, i).conns.push(o);
    o
}
fn upgrade(vm: &mut Vm, i: usize, request: Obj, version: f64) -> Res<()> {
    let conn = connect(vm, i, version);
    let d = db(vm, i);
    let old = std::mem::replace(&mut d.data.version, version);
    d.before = Some(old);
    if let Some(w) = d.line.front_mut() {
        w.stage = Stage::Upgrading(conn);
    }
    let tx = new_tx(vm, i, conn, Mode::Upgrade, Vec::new(), 0);
    let t = of::<Tx>(vm, tx);
    t.log.undo.push(Undo::Version(old));
    t.started = true;
    of::<Conn>(vm, conn).upgrade = Some(tx);
    let r = of::<Request>(vm, request);
    (r.done, r.result, r.tx) = (true, conn.into(), Some(tx));
    let e = version_event(vm, "upgradeneeded", old, Some(version));
    announce(vm, tx, request, e)
}
/// The transaction that has changed the stores is over.
fn upgraded(vm: &mut Vm, i: usize, conn: Obj, worked: bool) -> Res<()> {
    of::<Conn>(vm, conn).upgrade = None;
    let line = &db(vm, i).line;
    let is_ours = |w: &&Wait| matches!(w.stage, Stage::Upgrading(o) if o == conn);
    let Some(request) = line.front().filter(is_ours).map(|w| w.request) else {
        return Ok(());
    };
    vm.root(request.into());
    of::<Request>(vm, request).tx = None;
    if worked && !of::<Conn>(vm, conn).closing {
        next_in_line(vm, i);
        return succeed(vm, request, conn.into());
    }
    of::<Conn>(vm, conn).closing = true;
    settle(vm, i);
    next_in_line(vm, i);
    let message = "The database was not opened, as the change of its version was stopped.";
    let e = exception(vm, "AbortError", message);
    vm.root(e);
    fail(vm, request, e).map(|_| ())
}
fn succeed(vm: &mut Vm, request: Obj, v: Value) -> Res<()> {
    let r = of::<Request>(vm, request);
    (r.done, r.result, r.error) = (true, v, Value::NULL);
    let e = trusted(vm, &EVENT, "success", QUIET, &[]);
    dispatch(vm, Target::Obj(request), e).map(|_| ())
}
/// False when a listener has dealt with it.
fn fail(vm: &mut Vm, request: Obj, error: Value) -> Res<bool> {
    let r = of::<Request>(vm, request);
    (r.done, r.result, r.error) = (true, Value::UNDEFINED, error);
    let e = failure(vm);
    dispatch(vm, Target::Obj(request), e)
}
fn failure(vm: &mut Vm) -> Obj {
    let how = crate::event::How {
        cancelable: true,
        ..BUBBLES
    };
    trusted(vm, &EVENT, "error", how, &[])
}
/// Takes connections off the list that are closed and have nothing left to do.
fn settle(vm: &mut Vm, i: usize) {
    let busy: Vec<Obj> = db(vm, i).txs.clone();
    let busy: Vec<Obj> = busy.into_iter().map(|t| of::<Tx>(vm, t).conn).collect();
    let conns = db(vm, i).conns.clone();
    let (gone, stay): (Vec<Obj>, Vec<Obj>) = conns
        .into_iter()
        .partition(|o| of::<Conn>(vm, *o).closing && !busy.contains(o));
    if gone.is_empty() {
        return;
    }
    let d = db(vm, i);
    d.conns = stay;
    let names = d.data.names();
    for o in gone {
        let conn = of::<Conn>(vm, o);
        conn.names.get_or_insert_with(|| names.clone());
    }
    call_line(vm, i);
}

// ---- Transactions ----

fn transaction(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, _) = conn(vm, c)?;
    need(vm, c, 1)?;
    let names = c.arg(vm, 0);
    let mut names = match names.as_object() {
        Some(o) if !vm.get(o, kobo_js::atom::sym::ITERATOR)?.is_nullish() => {
            let mut all = Vec::new();
            conv::each(vm, names, |vm, v| {
                all.push(conv::text(vm, v)?);
                Ok(())
            })?;
            all
        }
        _ => vec![conv::text(vm, names)?],
    };
    let mode = match c.arg(vm, 1) {
        v if v.is_undefined() => 0,
        v => one_of(vm, v, &MODES)?,
    };
    let options = c.arg(vm, 2);
    let durability = match conv::member(vm, options, "durability")? {
        Some(v) => one_of(vm, v, &DURABILITY)?,
        None => 0,
    };
    let conn = of::<Conn>(vm, o);
    let (i, upgrading, closing) = (conn.db, conn.upgrade.is_some(), conn.closing);
    if upgrading || closing {
        let message = match closing {
            true => "The connection is closed.",
            false => "The version of the database is being changed.",
        };
        return Err(dom_error(vm, "InvalidStateError", message));
    }
    names = data::sorted(names.iter());
    for name in &names {
        if db(vm, i).data.store_named(name).is_none() {
            let message = format!("There is no object store '{}'.", name.to_str());
            return Err(dom_error(vm, "NotFoundError", &message));
        }
    }
    if names.is_empty() {
        let message = "A transaction needs at least one object store.";
        return Err(dom_error(vm, "InvalidAccessError", message));
    }
    let mode = match mode {
        0 => Mode::ReadOnly,
        1 => Mode::ReadWrite,
        _ => return Err(vm.type_error("The mode has to be 'readonly' or 'readwrite'.")),
    };
    let tx = new_tx(vm, i, o, mode, names, durability);
    idb(vm).fresh.push(tx);
    Ok(tx.into())
}
/// The place of a word among those that are allowed.
fn one_of(vm: &mut Vm, v: Value, all: &[&str]) -> Res<u32> {
    let word = conv::text(vm, v)?.to_str();
    match all.iter().position(|w| *w == word) {
        Some(i) => Ok(i as u32),
        None => Err(vm.type_error(&format!("'{word}' is not one of {}.", all.join(", ")))),
    }
}
fn new_tx(vm: &mut Vm, i: usize, conn: Obj, mode: Mode, names: Vec<Text>, durability: u32) -> Obj {
    let data = &db(vm, i).data;
    let scope = names.iter().filter_map(|n| data.store_named(n));
    let scope = scope.map(|s| s.id).collect();
    let tx = Tx {
        db: i,
        conn,
        mode,
        scope,
        names,
        state: State::Active,
        durability,
        line: VecDeque::new(),
        busy: false,
        started: false,
        error: Value::NULL,
        handles: Vec::new(),
        log: Log::default(),
    };
    let o = crate::idl::new_object(vm, &TRANSACTION, tx);
    db(vm, i).txs.push(o);
    o
}
/// The script that made some transactions is done, with all that came of it at
/// once: from now on they take requests only while they are told of answers.
pub fn rest(vm: &mut Vm) {
    if page(vm).part::<Idb>().fresh.is_empty() {
        return;
    }
    let own = crate::workers::turn_of(vm);
    let all = std::mem::take(&mut idb(vm).fresh);
    let mut stirred = Vec::new();
    for o in all {
        let r = vm.realm_of(o);
        if crate::workers::turn_in(vm, r) != own {
            idb(vm).fresh.push(o);
            continue;
        }
        let t = of::<Tx>(vm, o);
        if t.state == State::Active {
            t.state = State::Inactive;
            stirred.push(t.db);
        }
    }
    stirred.dedup();
    for i in stirred {
        pump(vm, i);
    }
}
/// Gives every transaction that can go on its next turn. One that writes has
/// its stores for itself, and those that came first go first.
fn pump(vm: &mut Vm, i: usize) {
    let all = db(vm, i).txs.clone();
    let mut read: BTreeSet<u32> = BTreeSet::new();
    let mut written: BTreeSet<u32> = BTreeSet::new();
    for o in all {
        let t = of::<Tx>(vm, o);
        if !t.started {
            let writes = t.mode != Mode::ReadOnly;
            let taken = |s: &u32| written.contains(s) || (writes && read.contains(s));
            t.started = !t.scope.iter().any(taken);
        }
        match t.mode {
            Mode::ReadOnly => read.extend(&t.scope),
            _ => written.extend(&t.scope),
        }
        let idle = t.line.is_empty();
        if t.busy || !t.started || (idle && t.state == State::Active) {
            continue;
        }
        t.busy = true;
        queue_for(vm, o, if idle { finish } else { work }, o.into());
    }
}
/// Sends an event to a request, during which the transaction takes others.
fn announce(vm: &mut Vm, tx: Obj, request: Obj, e: Obj) -> Res<()> {
    let t = of::<Tx>(vm, tx);
    if t.state == State::Inactive {
        t.state = State::Active;
    }
    let committing = t.state == State::Committing;
    let is_error = of::<Request>(vm, request).error;
    let done = dispatch(vm, Target::Obj(request), e);
    let t = of::<Tx>(vm, tx);
    if t.state == State::Active {
        t.state = State::Inactive;
    }
    let (i, over) = (t.db, t.state == State::Finished);
    let handled = !done?;
    if !over {
        if crate::event::data(vm, e).threw && !committing {
            let message = "A listener of the transaction has thrown.";
            let error = exception(vm, "AbortError", message);
            vm.root(error);
            abort(vm, tx, error);
        } else if is_error != Value::NULL && !handled {
            abort(vm, tx, is_error);
        }
    }
    pump(vm, i);
    Ok(())
}
/// Does the next thing that a transaction was asked for.
fn work(vm: &mut Vm, v: Value) -> Res<()> {
    let Some(tx) = v.as_object() else {
        return Ok(());
    };
    let t = of::<Tx>(vm, tx);
    t.busy = false;
    let i = t.db;
    match t.line.pop_front() {
        None => {}
        Some(Work::Drop(at)) => store::drop_it(vm, tx, at),
        Some(Work::Index(store, index)) => match store::fill(vm, tx, store, index) {
            Err(e) if e.is_stopped() => return Err(e),
            Err(e) => abort(vm, tx, e.value()),
            Ok(()) => {}
        },
        Some(Work::Ask(request, op)) => {
            vm.root(request.into());
            op.root(vm);
            let done = store::run(vm, tx, op);
            let (result, error) = match done {
                Ok(v) => (vm.root(v), Value::NULL),
                Err(e) if e.is_stopped() => return Err(e),
                Err(e) => (Value::UNDEFINED, vm.root(e.value())),
            };
            let r = of::<Request>(vm, request);
            (r.done, r.result, r.error) = (true, result, error);
            let e = match error == Value::NULL {
                true => trusted(vm, &EVENT, "success", QUIET, &[]),
                false => failure(vm),
            };
            return announce(vm, tx, request, e);
        }
    }
    pump(vm, i);
    Ok(())
}
/// A transaction has nothing left to do: what it has changed stays.
fn finish(vm: &mut Vm, v: Value) -> Res<()> {
    let Some(o) = v.as_object() else {
        return Ok(());
    };
    let t = of::<Tx>(vm, o);
    t.busy = false;
    if t.state == State::Finished || !t.line.is_empty() {
        return Ok(());
    }
    let (i, conn, mode) = (t.db, t.conn, t.mode);
    let log = std::mem::take(&mut t.log);
    if mode != Mode::ReadOnly && !keep(vm, i, &log, mode == Mode::Upgrade) {
        of::<Tx>(vm, o).log = log;
        let message = "There is no room to keep what the page has stored.";
        let quota = quota(vm) as f64;
        let error = quota_error(vm, message, quota, f64::NAN).value();
        vm.root(error);
        abort(vm, o, error);
        return Ok(());
    }
    of::<Tx>(vm, o).state = State::Finished;
    db(vm, i).txs.retain(|&t| t != o);
    if mode == Mode::Upgrade {
        db(vm, i).before = None;
    }
    pump(vm, i);
    let e = trusted(vm, &EVENT, "complete", QUIET, &[]);
    // `transaction` has to work in a listener of an upgrade too.
    of::<Conn>(vm, conn).upgrade = None;
    let done = dispatch(vm, Target::Obj(o), e).map(|_| ());
    settle(vm, i);
    done?;
    if mode == Mode::Upgrade {
        return upgraded(vm, i, conn, true);
    }
    Ok(())
}
/// Gives the changes to the program around the page. False when it has no room.
fn keep(vm: &mut Vm, i: usize, log: &Log, upgrade: bool) -> bool {
    if !upgrade && log.records.is_empty() && log.counted.is_empty() {
        return true;
    }
    let d = db(vm, i);
    let data = &d.data;
    let mut records = log.records.clone();
    for &id in &log.redone {
        let of = data.store(id).into_iter().flat_map(|s| s.records.keys());
        records.extend(of.map(|k| (id, k.clone())));
    }
    // The bytes that the list of changes points to.
    let plan = data.plan();
    let heads: Vec<_> = records
        .iter()
        .filter(|(store, _)| data.store(*store).is_some())
        .map(|(store, k)| {
            let mut key = crate::cloning::bytes::Out::default();
            k.write(&mut key);
            let r = data.record(*store, k);
            let head = r.map(|r| (Database::head(k, r), r.value.bytes.clone()));
            (*store, key.0, head)
        })
        .collect();
    let mut all: Vec<Change> = vec![Change::Plan(&plan)];
    all.extend(log.stores_gone.iter().map(|&s| Change::StoreGone(s)));
    all.extend(heads.iter().map(|(store, key, r)| match r {
        Some((head, value)) => Change::Record {
            store: *store,
            key,
            head,
            value: value.as_deref(),
        },
        None => Change::RecordGone { store: *store, key },
    }));
    let (origin, name) = (d.origin.clone(), d.name.clone());
    let kept = shell(vm).keep(&origin, &name, &all);
    if kept == Kept::Yes {
        for (store, k) in &records {
            db(vm, i).data.put_away(*store, k);
        }
    }
    kept != Kept::Full
}
/// Takes back what a transaction has done.
fn roll_back(vm: &mut Vm, o: Obj) {
    let t = of::<Tx>(vm, o);
    t.state = State::Finished;
    let i = t.db;
    let (log, mode) = (std::mem::take(&mut t.log), t.mode);
    let d = db(vm, i);
    if mode == Mode::Upgrade {
        d.before = None;
    }
    for step in log.undo.into_iter().rev() {
        d.data.undo(step);
    }
    d.txs.retain(|&t| t != o);
}
fn abort(vm: &mut Vm, o: Obj, error: Value) {
    if of::<Tx>(vm, o).state == State::Finished {
        return;
    }
    roll_back(vm, o);
    let t = of::<Tx>(vm, o);
    t.error = error;
    let (i, conn, mode) = (t.db, t.conn, t.mode);
    let line = std::mem::take(&mut t.line);
    let handles = t.handles.clone();
    if mode == Mode::Upgrade {
        let version = db(vm, i).data.version;
        of::<Conn>(vm, conn).version = version;
        store::name_again(vm, i, &handles);
    }
    let asked = line.into_iter().filter_map(|w| match w {
        Work::Ask(o, _) => Some(o),
        Work::Index(..) | Work::Drop(_) => None,
    });
    let asked: Vec<Obj> = asked.collect();
    for request in asked {
        vm.root(request.into());
        let e = exception(vm, "AbortError", "The transaction was aborted.");
        let r = of::<Request>(vm, request);
        (r.done, r.result, r.error) = (true, Value::UNDEFINED, e);
        queue_for(
            vm,
            request,
            |vm, v| {
                let e = failure(vm);
                match v.as_object() {
                    Some(o) => dispatch(vm, Target::Obj(o), e).map(|_| ()),
                    None => Ok(()),
                }
            },
            request.into(),
        );
    }
    queue_for(vm, o, aborted, o.into());
    pump(vm, i);
}
fn aborted(vm: &mut Vm, v: Value) -> Res<()> {
    let Some(o) = v.as_object() else {
        return Ok(());
    };
    let t = of::<Tx>(vm, o);
    let (i, conn, mode) = (t.db, t.conn, t.mode);
    if mode == Mode::Upgrade {
        of::<Conn>(vm, conn).upgrade = None;
    }
    let e = trusted(vm, &EVENT, "abort", BUBBLES, &[]);
    let done = dispatch(vm, Target::Obj(o), e).map(|_| ());
    settle(vm, i);
    done?;
    if mode == Mode::Upgrade {
        return upgraded(vm, i, conn, false);
    }
    Ok(())
}

/// Takes away all databases of an origin. Whoever has one open loses it.
pub fn forget_site(vm: &mut Vm, origin: &str) {
    know(vm, origin);
    for i in 0..idb(vm).all.len() {
        if db(vm, i).origin != origin {
            continue;
        }
        for o in db(vm, i).txs.clone() {
            let e = exception(vm, "AbortError", "The site's data was cleared.");
            vm.root(e);
            abort(vm, o, e);
        }
        for o in db(vm, i).conns.clone() {
            of::<Conn>(vm, o).closing = true;
        }
        let d = db(vm, i);
        let name = d.name.clone();
        (d.data, d.loaded) = (Database::default(), true);
        shell(vm).keep(origin, &name, &[Change::Gone]);
        settle(vm, i);
    }
}

// ---- The end of a window ----

/// Whether some window has a database open.
pub fn is_open(p: &Page) -> bool {
    p.part_ref::<Idb>().is_some_and(|i| !i.all.is_empty())
}
/// A window or worker is gone, and with it what it was doing.
pub fn window_gone(p: &mut Page, r: RealmId) {
    if p.part_ref::<Idb>().is_none_or(|i| i.all.is_empty()) {
        return;
    }
    p.part::<Idb>().left.push(r);
    p.tasks.add(MAIN, leave, Value::UNDEFINED);
}
fn leave(vm: &mut Vm, _: Value) -> Res<()> {
    let left = std::mem::take(&mut idb(vm).left);
    let is_gone = |vm: &Vm, o: Obj| left.contains(&vm.realm_of(o));
    let mut fresh = std::mem::take(&mut idb(vm).fresh);
    fresh.retain(|&o| !is_gone(vm, o));
    idb(vm).fresh.append(&mut fresh);
    for i in 0..idb(vm).all.len() {
        for o in db(vm, i).txs.clone() {
            if !is_gone(vm, o) {
                continue;
            }
            // What it had asked to be kept is kept.
            let t = of::<Tx>(vm, o);
            if t.state == State::Committing && t.line.is_empty() {
                let log = std::mem::take(&mut t.log);
                let upgrade = t.mode == Mode::Upgrade;
                if !keep(vm, i, &log, upgrade) {
                    of::<Tx>(vm, o).log = log;
                }
            }
            roll_back(vm, o);
        }
        let mut conns = std::mem::take(&mut db(vm, i).conns);
        conns.retain(|&o| !is_gone(vm, o));
        let mut line = std::mem::take(&mut db(vm, i).line);
        line.retain(|w| !is_gone(vm, w.request));
        let d = db(vm, i);
        (d.conns, d.line) = (conns, line);
        call_line(vm, i);
        pump(vm, i);
    }
    Ok(())
}

/// How much one origin may keep here in all.
pub(crate) fn quota(vm: &mut Vm) -> usize {
    match page(vm).options.heap >= data::LARGE_HEAP {
        true => data::LARGE_QUOTA,
        false => data::QUOTA,
    }
}
/// What one origin may still put into its databases, given what it has.
fn room(vm: &mut Vm, i: usize) -> usize {
    let own = db(vm, i).origin.clone();
    quota(vm).saturating_sub(all_used(vm, &own))
}
/// What the site of the running window has in its databases, files and caches.
pub fn usage(vm: &mut Vm) -> usize {
    match origin(vm) {
        Ok(own) => all_used(vm, &own),
        Err(_) => 0,
    }
}
/// What an origin has in its caches counts for it as well.
fn all_used(vm: &mut Vm, own: &str) -> usize {
    let taken = used(vm, own);
    #[cfg(feature = "offline")]
    let taken = taken + crate::offline::shelf::used(vm, own);
    taken
}
fn not_active(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(
        vm,
        "TransactionInactiveError",
        "The transaction is not active.",
    )
}
/// A `keyPath` as a script gets it: a list is the same one each time.
fn path_value(vm: &mut Vm, o: Obj, path: Option<&Path>) -> Res<Value> {
    let Some(path) = path else {
        return Ok(Value::NULL);
    };
    let slot = page(vm).slots.slot_a;
    crate::idl::same(vm, o, slot, |vm| Ok(path.value(vm)))
}
#[cfg(test)]
mod tests;
