//! Readable, writable and transform streams.
//!
//! The functions follow the Streams standard closely and keep its names where
//! they are words, because the order in which things happen is something
//! scripts can see. A stream's source and sink are either a script's object or
//! native code, so that a response's body and `pipeTo` need no script.

mod brotli;
pub mod buffer;
pub mod bytes;
pub mod collect;
pub mod compress;
pub mod moved;
pub mod pipe;
pub mod readable;
pub mod strategy;
pub mod tee;
pub mod transform;
pub mod writable;

use crate::page::{page, Part};
use kobo_js::data::Kind;
use kobo_js::vm::NativeFn;
use kobo_js::{Obj, Res, Throw, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

pub fn install(vm: &mut Vm) {
    strategy::install(vm);
    readable::install(vm);
    bytes::install(vm);
    writable::install(vm);
    transform::install(vm);
    compress::install(vm);
}

/// Marks what a structure holds, and lets the engine keep it on an object.
macro_rules! host_data {
    ($t:ty, |$s:ident, $m:ident| $body:block $(, |$w:ident| $weight:expr)?) => {
        impl kobo_js::data::HostData for $t {
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
                self
            }
            fn trace(&self, $m: &mut kobo_js::Marker) {
                let $s = self;
                $body
            }
            $(fn weigh(&self) -> usize {
                let $w = self;
                $weight
            })?
        }
    };
}
pub(crate) use host_data;

/// What an object of ours carries. Only for objects known to be of the kind.
pub(crate) fn of<T: 'static>(vm: &mut Vm, o: Obj) -> &mut T {
    vm.host_data_mut::<T>(o.into())
        .expect("the object was made with this")
}
/// The object behind a value when it is of the kind.
pub(crate) fn is<T: 'static>(vm: &Vm, v: Value) -> Option<Obj> {
    vm.host_data::<T>(v)?;
    v.as_object()
}
pub(crate) fn hold<T: kobo_js::data::HostData>(vm: &mut Vm, data: T) -> Obj {
    let o = vm.new_with(Obj::NONE, Kind::host(data));
    vm.root(o.into());
    o
}

/// The numbers under which the engine knows the native functions that promises
/// call back, so that each is registered once and not every time.
#[derive(Default)]
struct Callbacks(HashMap<usize, u32>);
impl Part for Callbacks {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A function object that runs native code, which finds `state` with
/// `vm.captured(c, 0)` and so on.
pub fn callback(vm: &mut Vm, run: NativeFn, state: Vec<Value>) -> Value {
    let id = match page(vm).part::<Callbacks>().0.get(&(run as usize)) {
        Some(&id) => id,
        None => {
            let name = vm.intern("");
            let id = vm.register(name, 1, run);
            page(vm).part::<Callbacks>().0.insert(run as usize, id);
            id
        }
    };
    let f = vm.new_closure(id, state).into();
    vm.root(f)
}
/// Has native code called when a promise settles, without a script being able
/// to notice or interfere.
pub fn react(vm: &mut Vm, p: Obj, ok: Option<NativeFn>, bad: Option<NativeFn>, state: Value) {
    react_into(vm, p, ok, bad, state, Value::UNDEFINED);
}
/// The same, with a promise for what the callback gives.
pub fn react_then(
    vm: &mut Vm,
    p: Obj,
    ok: Option<NativeFn>,
    bad: Option<NativeFn>,
    state: Value,
) -> Obj {
    let out = vm.new_promise();
    vm.root(out.into());
    react_into(vm, p, ok, bad, state, out.into());
    out
}
fn react_into(
    vm: &mut Vm,
    p: Obj,
    ok: Option<NativeFn>,
    bad: Option<NativeFn>,
    state: Value,
    out: Value,
) {
    let mut f = [Value::UNDEFINED; 2];
    for (f, run) in f.iter_mut().zip([ok, bad]) {
        if let Some(run) = run {
            *f = callback(vm, run, vec![state]);
        }
    }
    vm.perform_then(p, f[0], f[1], out);
}
/// Runs native code as a microtask. It finds `v` as its argument.
pub fn microtask(vm: &mut Vm, run: NativeFn, state: Value, v: Value) {
    let f = callback(vm, run, vec![state]);
    vm.enqueue(f, vec![v]);
}

/// "A promise resolved with" a value: always a new one.
pub fn resolved(vm: &mut Vm, v: Value) -> Obj {
    let p = vm.new_promise();
    vm.root(p.into());
    vm.resolve_promise(p, v);
    p
}
pub fn rejected(vm: &mut Vm, reason: Value) -> Obj {
    let p = vm.new_promise();
    vm.root(p.into());
    vm.reject_promise(p, reason);
    p
}
/// Keeps a promise's failure from being reported as one nobody handled.
pub fn mark_handled(vm: &mut Vm, p: Obj) {
    if let Kind::Promise(d) = &mut vm.heap.obj_mut(p).kind {
        d.handled = true;
    }
}
pub fn is_pending(vm: &mut Vm, p: Obj) -> bool {
    matches!(vm.promise_state(p.into()), kobo_js::PromiseState::Pending)
}
/// Calls a script's function that is to give a promise. What it throws becomes
/// a rejection; an error here means the script was stopped.
pub fn call_for_promise(vm: &mut Vm, f: Value, this: Value, args: &[Value]) -> Res<Obj> {
    if f.is_undefined() {
        return Ok(resolved(vm, Value::UNDEFINED));
    }
    let r = vm.call(f, this, args);
    as_promise(vm, r)
}
pub fn as_promise(vm: &mut Vm, r: Res<Value>) -> Res<Obj> {
    match r {
        Ok(v) => {
            vm.root(v);
            Ok(resolved(vm, v))
        }
        Err(t) if t.is_stopped() => Err(t),
        Err(t) => {
            vm.root(t.value());
            Ok(rejected(vm, t.value()))
        }
    }
}
/// Lets a throw become a value, unless it is the end of the script.
pub fn caught<T>(r: Res<T>) -> Res<Result<T, Value>> {
    match r {
        Ok(x) => Ok(Ok(x)),
        Err(t) if t.is_stopped() => Err(t),
        Err(t) => Ok(Err(t.value())),
    }
}
/// The answer of a method that gives a promise and was called on the wrong
/// thing.
pub fn illegal_promise(vm: &mut Vm) -> Res<Value> {
    let Throw(e) = vm.type_error("Illegal invocation");
    Ok(rejected(vm, e).into())
}

/// Native code behind a stream. It gets its state and the argument the
/// standard names, and gives a promise.
pub type Algorithm = fn(&mut Vm, Value, Value) -> Res<Obj>;

/// A function a script gave, taken from a dictionary member.
pub(crate) fn function_member(vm: &mut Vm, dict: Value, name: &str) -> Res<Value> {
    let v = match dict.as_object() {
        Some(_) => crate::conv::member(vm, dict, name)?,
        None => None,
    };
    let Some(v) = v else {
        return Ok(Value::UNDEFINED);
    };
    vm.root(v);
    if vm.is_callable(v) {
        return Ok(v);
    }
    Err(vm.type_error(&format!("'{name}' is not a function.")))
}

/// A readable stream that gives these bytes and ends.
pub fn from_bytes(vm: &mut Vm, data: Vec<u8>) -> Res<Obj> {
    let s = bytes::new_native(vm, readable::Source::None, 0.0)?;
    if !data.is_empty() {
        let chunk = vm.new_bytes(data);
        vm.root(chunk.into());
        bytes::enqueue_to(vm, s, chunk)?;
    }
    bytes::close_stream(vm, s)?;
    Ok(s)
}
/// A readable stream that gives this text in one piece and ends.
pub fn from_text(vm: &mut Vm, text: &str) -> Res<Obj> {
    let chunk = (!text.is_empty()).then(|| vm.new_str(text));
    chunk.iter().for_each(|&v| {
        vm.root(v);
    });
    readable::of_chunk(vm, chunk)
}
