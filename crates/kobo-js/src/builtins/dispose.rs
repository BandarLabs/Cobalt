//! `DisposableStack`, `AsyncDisposableStack`, and what `using` and
//! `await using` share with them.
//!
//! A [`Kind::Dispose`] object holds resources in the order they were added.
//! The scope of a `using` declaration has one that no script sees. Giving
//! them back runs from the last to the first; every error on the way is kept,
//! the newer one wrapping the older in a `SuppressedError`.
//!
//! The asynchronous case has to stop at each wait, so it is written as a
//! step, [`dispose_next`]: the caller awaits what it returns, reports a
//! rejection with [`add_error`], and asks for the next.

use crate::atom::{sym, Atom};
use crate::data::{DisposeData, DisposeItem, ErrorData, Kind};
use crate::shape::attr;
use crate::value::{Obj, Res, Throw, Value};
use crate::vm::{Call, Vm};

/// An empty list of resources, for a scope with `using` declarations.
pub(crate) fn new_dispose(vm: &mut Vm, is_async: bool) -> Obj {
    let data = DisposeData {
        is_async,
        ..DisposeData::default()
    };
    vm.new_with(Obj::NONE, Kind::Dispose(Box::new(data)))
}

#[inline]
fn data_of(vm: &mut Vm, d: Obj) -> Option<&mut DisposeData> {
    match &mut vm.heap.obj_mut(d).kind {
        Kind::Dispose(data) => Some(data),
        _ => None,
    }
}

fn push(vm: &mut Vm, d: Obj, item: DisposeItem) {
    vm.heap.note(std::mem::size_of::<DisposeItem>());
    if let Some(data) = data_of(vm, d) {
        data.items.push(item);
    }
}

/// `AddDisposableResource` for a value that brings its own method.
pub(crate) fn add_resource(vm: &mut Vm, d: Obj, v: Value, is_async: bool) -> Res<()> {
    let mut item = DisposeItem {
        value: v,
        method: Value::UNDEFINED,
        as_argument: false,
        is_async,
        from_sync: false,
    };
    if v.is_nullish() {
        if is_async {
            // Nothing to call, but `await using x = null` still waits a turn.
            item.value = Value::UNDEFINED;
            push(vm, d, item);
        }
        return Ok(());
    }
    if !v.is_object() {
        let t = vm.show(v);
        return Err(vm.type_error(&format!("{t} is not an object that can be disposed of")));
    }
    let mut method = None;
    if is_async {
        method = vm.method(v, sym::ASYNC_DISPOSE)?;
    }
    if method.is_none() {
        method = vm.method(v, sym::DISPOSE)?;
        item.from_sync = is_async;
    }
    let Some(method) = method else {
        let name = if is_async {
            "Symbol.asyncDispose or Symbol.dispose"
        } else {
            "Symbol.dispose"
        };
        return Err(vm.type_error(&format!("The resource has no {name} method")));
    };
    item.method = method;
    push(vm, d, item);
    Ok(())
}

/// Adds an error to what has gone wrong so far.
pub(crate) fn add_error(vm: &mut Vm, pending: &mut Option<Throw>, new: Throw) {
    vm.root(new.0);
    let Some(old) = *pending else {
        *pending = Some(new);
        return;
    };
    vm.root(old.0);
    let trace = vm.trace_here();
    let proto = vm.intr.suppressed_error_proto;
    let e = vm.new_with(
        proto,
        Kind::Error(Box::new(ErrorData {
            trace,
            ..ErrorData::default()
        })),
    );
    vm.put_new(e, Atom::ERROR, new.0, attr::HIDDEN);
    vm.put_new(e, Atom::SUPPRESSED, old.0, attr::HIDDEN);
    *pending = Some(Throw(e.into()));
}

fn call_method(vm: &mut Vm, item: &DisposeItem) -> Res<Value> {
    vm.root(item.value);
    vm.root(item.method);
    if item.as_argument {
        vm.call(item.method, Value::UNDEFINED, &[item.value])
    } else {
        vm.call(item.method, item.value, &[])
    }
}

/// `DisposeResources` where nothing is asynchronous. `completion` is how the
/// scope was left; an error among the disposals replaces it. A script ended
/// by a limit runs nothing more.
pub(crate) fn dispose_sync(vm: &mut Vm, d: Obj, completion: Res<Value>) -> Res<Value> {
    let mut pending = None;
    let mut value = Value::UNDEFINED;
    match completion {
        Ok(v) => value = v,
        Err(t) if t.is_stopped() => return Err(t),
        Err(t) => {
            vm.root(t.0);
            pending = Some(t);
        }
    }
    vm.root(d.into());
    vm.root(value);
    while let Some(item) = data_of(vm, d).and_then(|data| data.items.pop()) {
        if item.method.is_undefined() {
            continue;
        }
        if let Err(t) = call_method(vm, &item) {
            if t.is_stopped() {
                return Err(t);
            }
            add_error(vm, &mut pending, t);
        }
    }
    match pending {
        Some(t) => Err(t),
        None => Ok(value),
    }
}

/// One step of `DisposeResources` where some resources are asynchronous.
/// Returns a value the caller has to await before it asks again, or `None`
/// when everything is done and `pending_error` says how it went. When the
/// awaited value is rejected the caller passes the reason to [`add_error`].
/// Fails only when a limit has ended the script.
///
/// `pending_error` must be kept where the collector sees it while waiting.
pub(crate) fn dispose_next(
    vm: &mut Vm,
    d: Obj,
    pending_error: &mut Option<Throw>,
) -> Res<Option<Value>> {
    vm.root(d.into());
    if let Some(t) = pending_error {
        vm.root(t.0);
    }
    loop {
        let Some(data) = data_of(vm, d) else {
            return Ok(None);
        };
        let owes_wait = data.needs_await && !data.has_awaited;
        // A synchronous resource is not disposed of before the wait that an
        // earlier null asked for.
        if owes_wait && data.items.last().is_none_or(|i| !i.is_async) {
            data.needs_await = false;
            return Ok(Some(Value::UNDEFINED));
        }
        let Some(item) = data.items.pop() else {
            data.needs_await = false;
            data.has_awaited = false;
            return Ok(None);
        };
        if item.method.is_undefined() {
            data.needs_await = true;
            continue;
        }
        let result = call_method(vm, &item);
        if let Err(t) = &result {
            if t.is_stopped() {
                return Err(*t);
            }
        }
        let wait_for = match result {
            Ok(_) if !item.is_async => continue,
            // What a synchronous method returns is not waited for, only that
            // it ran.
            Ok(_) if item.from_sync => Value::UNDEFINED,
            Ok(v) => v,
            Err(t) if item.from_sync => {
                // Its error arrives a turn later, as from a promise.
                let p = vm.new_promise();
                vm.reject_promise(p, t.0);
                p.into()
            }
            Err(t) => {
                add_error(vm, pending_error, t);
                continue;
            }
        };
        if let Some(data) = data_of(vm, d) {
            data.has_awaited = true;
        }
        return Ok(Some(vm.root(wait_for)));
    }
}

// ---- The two classes ----

/// The functions the classes share have this in [`Call::data`] when they
/// belong to the asynchronous one.
const ASYNC: u32 = 1;

fn stack_of(vm: &Vm, v: Value, is_async: bool) -> Option<Obj> {
    v.as_object().filter(|&o| match &vm.heap.head(o).kind {
        Kind::Dispose(d) => d.is_async == is_async,
        _ => false,
    })
}
fn class_name(is_async: bool) -> &'static str {
    if is_async {
        "AsyncDisposableStack"
    } else {
        "DisposableStack"
    }
}
fn this_stack(vm: &mut Vm, c: &Call) -> Res<Obj> {
    let is_async = c.data == ASYNC;
    if let Some(o) = stack_of(vm, c.this, is_async) {
        return Ok(o);
    }
    let t = vm.show(c.this);
    Err(vm.type_error(&format!(
        "This method needs {}, not {t}",
        class_name(is_async)
    )))
}
/// The same, and it must not have been disposed of yet.
fn open_stack(vm: &mut Vm, c: &Call) -> Res<Obj> {
    let o = this_stack(vm, c)?;
    if data_of(vm, o).is_some_and(|d| d.disposed) {
        return Err(vm.reference_error("The stack has already been disposed of"));
    }
    Ok(o)
}

fn constructor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let is_async = c.data == ASYNC;
    if !c.is_construct() {
        return Err(vm.type_error(&format!(
            "Constructor {} requires 'new'",
            class_name(is_async)
        )));
    }
    let proto = vm.proto_from(
        c.new_target,
        if is_async {
            |i| i.async_dispose_proto
        } else {
            |i| i.dispose_proto
        },
    )?;
    let data = DisposeData {
        is_async,
        ..DisposeData::default()
    };
    Ok(vm.new_with(proto, Kind::Dispose(Box::new(data))).into())
}

fn use_value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = open_stack(vm, c)?;
    let v = c.arg(vm, 0);
    add_resource(vm, o, v, c.data == ASYNC)?;
    Ok(v)
}
fn adopt(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = open_stack(vm, c)?;
    let (value, method) = (c.arg(vm, 0), c.arg(vm, 1));
    vm.callable(method)?;
    push(
        vm,
        o,
        DisposeItem {
            value,
            method,
            as_argument: true,
            is_async: c.data == ASYNC,
            from_sync: false,
        },
    );
    Ok(value)
}
fn defer(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = open_stack(vm, c)?;
    let method = c.arg(vm, 0);
    vm.callable(method)?;
    let value = Value::UNDEFINED;
    push(
        vm,
        o,
        DisposeItem {
            value,
            method,
            as_argument: false,
            is_async: c.data == ASYNC,
            from_sync: false,
        },
    );
    Ok(value)
}
fn move_items(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = open_stack(vm, c)?;
    let is_async = c.data == ASYNC;
    let mut data = DisposeData {
        is_async,
        ..DisposeData::default()
    };
    if let Some(old) = data_of(vm, o) {
        data.items = std::mem::take(&mut old.items);
        old.disposed = true;
    }
    let proto = if is_async {
        vm.intr.async_dispose_proto
    } else {
        vm.intr.dispose_proto
    };
    Ok(vm.new_with(proto, Kind::Dispose(Box::new(data))).into())
}
fn disposed(vm: &mut Vm, c: &Call) -> Res<Value> {
    // Getters carry no number of their own, so there are two of them.
    let o = this_stack(vm, c)?;
    Ok(data_of(vm, o).is_some_and(|d| d.disposed).into())
}
fn async_disposed(vm: &mut Vm, c: &Call) -> Res<Value> {
    disposed(vm, &Call { data: ASYNC, ..*c })
}

fn dispose(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = this_stack(vm, c)?;
    let Some(data) = data_of(vm, o) else {
        return Ok(Value::UNDEFINED);
    };
    if std::mem::replace(&mut data.disposed, true) {
        return Ok(Value::UNDEFINED);
    }
    dispose_sync(vm, o, Ok(Value::UNDEFINED))
}

fn dispose_async(vm: &mut Vm, c: &Call) -> Res<Value> {
    let promise = vm.new_promise();
    let Some(o) = stack_of(vm, c.this, true) else {
        let t = vm.show(c.this);
        let e = vm.type_error(&format!("This method needs AsyncDisposableStack, not {t}"));
        vm.reject_promise(promise, e.0);
        return Ok(promise.into());
    };
    if data_of(vm, o).is_some_and(|d| std::mem::replace(&mut d.disposed, true)) {
        vm.resolve_promise(promise, Value::UNDEFINED);
        return Ok(promise.into());
    }
    // What goes on after a wait is registered right behind this function.
    let own = match vm.heap.obj(c.func).kind {
        Kind::Native { id, .. } => id,
        _ => return Ok(promise.into()),
    };
    go_on(vm, own, o, promise, None)?;
    Ok(promise.into())
}

/// Disposes of resources up to the next wait, or settles the promise.
fn go_on(vm: &mut Vm, own: u32, stack: Obj, promise: Obj, mut pending: Option<Throw>) -> Res<()> {
    while let Some(v) = dispose_next(vm, stack, &mut pending)? {
        let waited = match vm.promise_resolve(v) {
            Ok(p) => p,
            Err(t) if t.is_stopped() => return Err(t),
            Err(t) => {
                add_error(vm, &mut pending, t);
                continue;
            }
        };
        let error = pending.map_or(Value::EMPTY, |t| t.0);
        let values = vec![stack.into(), promise.into(), error, Value::from_u32(own)];
        let on_fulfilled = vm.new_closure(own + 1, values.clone());
        let on_rejected = vm.new_closure(own + 2, values);
        vm.perform_then(
            waited,
            on_fulfilled.into(),
            on_rejected.into(),
            Value::UNDEFINED,
        );
        return Ok(());
    }
    match pending {
        None => vm.resolve_promise(promise, Value::UNDEFINED),
        Some(t) => vm.reject_promise(promise, t.0),
    }
    Ok(())
}
fn after_wait(vm: &mut Vm, c: &Call, reason: Option<Value>) -> Res<Value> {
    let (stack, promise) = (vm.captured(c, 0).as_object(), vm.captured(c, 1).as_object());
    let error = vm.captured(c, 2);
    let own = vm.captured(c, 3).as_index();
    let (Some(stack), Some(promise), Some(own)) = (stack, promise, own) else {
        return Ok(Value::UNDEFINED);
    };
    let mut pending = (!error.is_empty()).then_some(Throw(error));
    if let Some(reason) = reason {
        add_error(vm, &mut pending, Throw(reason));
    }
    go_on(vm, own, stack, promise, pending)?;
    Ok(Value::UNDEFINED)
}
fn after_fulfilled(vm: &mut Vm, c: &Call) -> Res<Value> {
    after_wait(vm, c, None)
}
fn after_rejected(vm: &mut Vm, c: &Call) -> Res<Value> {
    let reason = c.arg(vm, 0);
    after_wait(vm, c, Some(reason))
}

pub(crate) fn init(vm: &mut Vm) {
    let object_proto = vm.intr.object_proto;
    let disposed_key = vm.intern("disposed");
    for (is_async, data) in [(false, 0), (true, ASYNC)] {
        let proto = vm.new_with(object_proto, Kind::PLAIN);
        let ctor = vm.def_class(class_name(is_async), 0, constructor, proto);
        if let Kind::Native { data: d, .. } = &mut vm.heap.obj_mut(ctor).kind {
            *d = data;
        }
        vm.def_fn_data(proto, "adopt", 2, adopt, data);
        vm.def_fn_data(proto, "defer", 1, defer, data);
        let end = if is_async {
            vm.intr.async_dispose_proto = proto;
            let f = vm.def_fn_data(proto, "disposeAsync", 0, dispose_async, data);
            vm.register(Atom::EMPTY, 1, after_fulfilled);
            vm.register(Atom::EMPTY, 1, after_rejected);
            vm.def_getter(proto, disposed_key, async_disposed);
            f
        } else {
            vm.intr.dispose_proto = proto;
            let f = vm.def_fn_data(proto, "dispose", 0, dispose, data);
            vm.def_getter(proto, disposed_key, disposed);
            f
        };
        vm.def_fn_data(proto, "move", 0, move_items, data);
        vm.def_fn_data(proto, "use", 1, use_value, data);
        let key = if is_async {
            sym::ASYNC_DISPOSE
        } else {
            sym::DISPOSE
        };
        vm.put_new(proto, key, end.into(), attr::HIDDEN);
        vm.def_tag(proto, class_name(is_async));
    }
}
