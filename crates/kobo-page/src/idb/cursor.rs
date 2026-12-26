//! Cursors, which go from record to record.

use super::data::{Source, Way};
use super::key::{self, Key, Range};
use super::store::{self, value_of, Op};
use super::{db, host_data, is, not_active, of, one_of, Request, State, Tx};
use crate::conv;
use crate::error::dom_error;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use kobo_js::{Call, Obj, Res, Value, Vm};

struct Cursor {
    tx: Obj,
    /// The store or index a script opened it on, and which one that is.
    source: Obj,
    at: Source,
    request: Obj,
    range: Range,
    way: Way,
    keys_only: bool,
    /// The key it is at, and that of the record.
    place: Option<(Key, Key)>,
    /// It is at a record, and not on its way to another.
    got: bool,
    /// `key`, `primaryKey` and `value` as the script has seen them.
    shown: [Option<Value>; 2],
    value: Value,
}
host_data!(Cursor, |s, m| {
    m.object(s.tx);
    m.object(s.source);
    m.object(s.request);
    m.value(s.value);
    s.shown.iter().flatten().for_each(|&v| m.value(v));
});

static WAYS: [&str; 4] = ["next", "nextunique", "prev", "prevunique"];
pub fn way_of(vm: &mut Vm, v: Value) -> Res<Way> {
    if v.is_undefined() {
        return Ok(Way::Next);
    }
    Ok(match one_of(vm, v, &WAYS)? {
        0 => Way::Next,
        1 => Way::NextUnique,
        2 => Way::Prev,
        _ => Way::PrevUnique,
    })
}

pub static CURSOR: Interface = Interface {
    name: "IDBCursor",
    attrs: &[
        ro("source", |vm, c| Ok(this(vm, c)?.1.source.into())),
        ro("direction", |vm, c| {
            let way = this(vm, c)?.1.way;
            Ok(vm.new_str(WAYS[way as usize]))
        }),
        ro("key", key_shown).with(0),
        ro("primaryKey", key_shown).with(1),
        ro("request", |vm, c| Ok(this(vm, c)?.1.request.into())),
    ],
    methods: &[
        op("advance", 1, |vm, c| {
            let (o, _) = this(vm, c)?;
            need(vm, c, 1)?;
            let n = c.arg(vm, 0);
            let n = conv::enforce(vm, n, 0.0, 4_294_967_295.0)?;
            if n == 0.0 {
                return Err(vm.type_error("A cursor cannot advance by 0 records."));
            }
            check(vm, o)?;
            go(vm, o, n as u32, None)
        }),
        op("continue", 0, go_on),
        op("continuePrimaryKey", 2, go_on_from),
        op("update", 1, |vm, c| {
            let (o, _) = this(vm, c)?;
            need(vm, c, 1)?;
            let own = check_change(vm, o)?;
            let (tx, at) = (of::<Cursor>(vm, o).tx, of::<Cursor>(vm, o).at);
            let v = c.arg(vm, 0);
            let op = store::update_op(vm, tx, at.store, &own, v)?;
            ask(vm, o, op)
        }),
        op("delete", 0, |vm, c| {
            let (o, _) = this(vm, c)?;
            let own = check_change(vm, o)?;
            let at = of::<Cursor>(vm, o).at;
            ask(vm, o, Op::Delete(at.store, Range::only(own)))
        }),
    ],
    ..INTERFACE
};
pub static CURSOR_WITH_VALUE: Interface = Interface {
    name: "IDBCursorWithValue",
    parent: Some(&CURSOR),
    attrs: &[ro("value", |vm, c| {
        let (_, s) = this(vm, c)?;
        if s.keys_only {
            return illegal_this(vm);
        }
        Ok(s.value)
    })],
    ..INTERFACE
};

fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<(Obj, &'a mut Cursor)> {
    match is::<Cursor>(vm, c.this) {
        Some(o) => Ok((o, of(vm, o))),
        None => illegal_this(vm),
    }
}
pub fn new(
    vm: &mut Vm,
    tx: Obj,
    source: Obj,
    at: Source,
    request: Obj,
    range: Range,
    way: Way,
    keys_only: bool,
) -> Obj {
    let data = Cursor {
        tx,
        source,
        at,
        request,
        range,
        way,
        keys_only,
        place: None,
        got: false,
        shown: [None; 2],
        value: Value::UNDEFINED,
    };
    let i = if keys_only {
        &CURSOR
    } else {
        &CURSOR_WITH_VALUE
    };
    crate::idl::new_object(vm, i, data)
}
/// The same object each time until it goes on.
fn key_shown(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, s) = this(vm, c)?;
    let which = c.data as usize;
    if let Some(v) = s.shown[which] {
        return Ok(v);
    }
    let place = s.place.as_ref();
    let k = place.map(|p| if which == 0 { &p.0 } else { &p.1 }).cloned();
    let v = k.map_or(Value::UNDEFINED, |k| k.value(vm));
    of::<Cursor>(vm, o).shown[which] = Some(v);
    Ok(v)
}

/// Throws unless it can go on now.
fn check(vm: &mut Vm, o: Obj) -> Res<()> {
    let s = of::<Cursor>(vm, o);
    let (tx, at, got) = (s.tx, s.at, s.got);
    if of::<Tx>(vm, tx).state != State::Active {
        return Err(not_active(vm));
    }
    store::check_open(vm, tx, at, false)?;
    if !got {
        let message = "The cursor is on its way already, or has come to the end.";
        return Err(dom_error(vm, "InvalidStateError", message));
    }
    Ok(())
}
/// The key of the record it is at, when that may be changed.
fn check_change(vm: &mut Vm, o: Obj) -> Res<Key> {
    let s = of::<Cursor>(vm, o);
    let (tx, own) = (s.tx, s.place.as_ref().map(|p| p.1.clone()));
    let keys_only = s.keys_only;
    let t = of::<Tx>(vm, tx);
    if t.state != State::Active {
        return Err(not_active(vm));
    }
    if t.mode == super::Mode::ReadOnly {
        return Err(store::read_only(vm));
    }
    check(vm, o)?;
    match own.filter(|_| !keys_only) {
        Some(k) => Ok(k),
        None => {
            let message = "The cursor knows only the keys.";
            Err(dom_error(vm, "InvalidStateError", message))
        }
    }
}
fn ask(vm: &mut Vm, o: Obj, op: Op) -> Res<Value> {
    let tx = of::<Cursor>(vm, o).tx;
    let request = super::new_request(vm, o.into(), Some(tx));
    store::place(vm, tx, request, op)?;
    Ok(request.into())
}
fn go(vm: &mut Vm, o: Obj, steps: u32, target: Option<(Key, Option<Key>)>) -> Res<Value> {
    let s = of::<Cursor>(vm, o);
    s.got = false;
    let (tx, request) = (s.tx, s.request);
    of::<Request>(vm, request).done = false;
    let op = Op::Cursor {
        cursor: o,
        steps,
        target,
    };
    store::place(vm, tx, request, op)?;
    Ok(Value::UNDEFINED)
}
fn behind(vm: &mut Vm) -> kobo_js::Throw {
    let message = "The key is not ahead of where the cursor is.";
    dom_error(vm, "DataError", message)
}
fn go_on(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, _) = this(vm, c)?;
    check(vm, o)?;
    let k = c.arg(vm, 0);
    if k.is_undefined() {
        return go(vm, o, 1, None);
    }
    let k = key::need(vm, k)?;
    let s = of::<Cursor>(vm, o);
    let forward = matches!(s.way, Way::Next | Way::NextUnique);
    let ahead = s.place.as_ref().is_some_and(|p| match forward {
        true => k > p.0,
        false => k < p.0,
    });
    if !ahead {
        return Err(behind(vm));
    }
    go(vm, o, 1, Some((k, None)))
}
fn go_on_from(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, _) = this(vm, c)?;
    need(vm, c, 2)?;
    let tx = of::<Cursor>(vm, o).tx;
    if of::<Tx>(vm, tx).state != State::Active {
        return Err(not_active(vm));
    }
    let s = of::<Cursor>(vm, o);
    let (at, way) = (s.at, s.way);
    store::check_open(vm, tx, at, false)?;
    if at.index.is_none() || !matches!(way, Way::Next | Way::Prev) {
        let message = "Only a cursor on an index that tells of every record can do this.";
        return Err(dom_error(vm, "InvalidAccessError", message));
    }
    check(vm, o)?;
    let (k, own) = (c.arg(vm, 0), c.arg(vm, 1));
    let to = (key::need(vm, k)?, key::need(vm, own)?);
    let place = of::<Cursor>(vm, o).place.as_ref();
    let ahead = place.is_some_and(|p| if way == Way::Next { to > *p } else { to < *p });
    if !ahead {
        return Err(behind(vm));
    }
    go(vm, o, 1, Some((to.0, Some(to.1))))
}

/// Takes a cursor to its next record: gives the cursor itself, or null when
/// there is none.
pub fn advance(
    vm: &mut Vm,
    i: usize,
    o: Obj,
    steps: u32,
    target: Option<(Key, Option<Key>)>,
) -> Res<Value> {
    let s = of::<Cursor>(vm, o);
    let (at, range, way) = (s.at, s.range.clone(), s.way);
    let mut place = s.place.take();
    for _ in 0..steps {
        vm.tick()?;
        let data = &db(vm, i).data;
        place = data.seek(at, &range, way, place.as_ref(), target.as_ref());
        if place.is_none() {
            break;
        }
    }
    let own = place.as_ref().map(|p| p.1.clone());
    let s = of::<Cursor>(vm, o);
    s.shown = [None; 2];
    s.value = Value::UNDEFINED;
    s.place = place;
    let keys_only = s.keys_only;
    let Some(own) = own else {
        return Ok(Value::NULL);
    };
    if !keys_only {
        let v = value_of(vm, i, at.store, &own)?;
        of::<Cursor>(vm, o).value = v;
    }
    of::<Cursor>(vm, o).got = true;
    Ok(o.into())
}
