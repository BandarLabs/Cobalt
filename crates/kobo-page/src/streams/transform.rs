//! `TransformStream`, and streams transformed by native code.

use super::readable::{self, Readable, Source, Start};
use super::strategy::Given;
use super::writable::{self, Sink, Writable};
use super::{call_for_promise, caught, host_data, is, of, react_then, resolved};
use crate::conv;
use crate::idl::{illegal_this, op, ro, Interface, INTERFACE};
use crate::page::page;
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};

/// What turns chunks into other chunks. Native code puts its output in with
/// [`enqueue`]; what it throws ends both sides.
#[derive(Clone, Copy)]
pub enum Transformer {
    None,
    Script {
        this: Value,
        transform: Value,
        flush: Value,
        cancel: Value,
    },
    Native {
        state: Value,
        /// State, chunk, controller.
        transform: fn(&mut Vm, Value, Value, Obj) -> Res<()>,
        flush: fn(&mut Vm, Value, Obj) -> Res<()>,
    },
}
pub struct Transform {
    readable: Obj,
    writable: Obj,
    controller: Obj,
    backpressure: bool,
    /// Settles when `backpressure` changes.
    change: Obj,
}
host_data!(Transform, |s, m| {
    for o in [s.readable, s.writable, s.controller, s.change] {
        m.object(o);
    }
});
struct Controller {
    stream: Obj,
    by: Transformer,
    /// Settles when the transformer has been told of the end.
    finish: Option<Obj>,
}
host_data!(Controller, |s, m| {
    m.object(s.stream);
    s.finish.iter().for_each(|&o| m.object(o));
    match s.by {
        Transformer::None => {}
        Transformer::Script {
            this,
            transform,
            flush,
            cancel,
        } => m.values(&[this, transform, flush, cancel]),
        Transformer::Native { state, .. } => m.value(state),
    }
});

pub static TRANSFORM_STREAM: Interface = Interface {
    name: "TransformStream",
    make: Some((0, construct)),
    attrs: &[
        ro("readable", |vm, c| match is::<Transform>(vm, c.this) {
            Some(o) => Ok(of::<Transform>(vm, o).readable.into()),
            None => illegal_this(vm),
        }),
        ro("writable", |vm, c| match is::<Transform>(vm, c.this) {
            Some(o) => Ok(of::<Transform>(vm, o).writable.into()),
            None => illegal_this(vm),
        }),
    ],
    ..INTERFACE
};
static CONTROLLER: Interface = Interface {
    name: "TransformStreamDefaultController",
    attrs: &[ro("desiredSize", |vm, c| {
        let o = this(vm, c)?;
        let r = output(vm, o);
        Ok(readable::desired_size(vm, r).map_or(Value::NULL, Value::num))
    })],
    methods: &[
        op("enqueue", 0, |vm, c| {
            let o = this(vm, c)?;
            let chunk = c.arg(vm, 0);
            enqueue(vm, o, chunk)?;
            Ok(Value::UNDEFINED)
        }),
        op("error", 0, |vm, c| {
            let o = this(vm, c)?;
            let e = c.arg(vm, 0);
            let s = of::<Controller>(vm, o).stream;
            error(vm, s, e)?;
            Ok(Value::UNDEFINED)
        }),
        op("terminate", 0, |vm, c| {
            let o = this(vm, c)?;
            terminate(vm, o)?;
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &TRANSFORM_STREAM);
    crate::idl::install(vm, &CONTROLLER);
}
fn this(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match is::<Controller>(vm, c.this) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor TransformStream requires 'new'"));
    }
    let by = c.arg(vm, 0);
    if !by.is_undefined() && !by.is_object() {
        return Err(vm.type_error("The transformer is not an object."));
    }
    let (w, r) = (c.arg(vm, 1), c.arg(vm, 2));
    let w = Given::read(vm, w)?;
    let r = Given::read(vm, r)?;
    let proto = page(vm).proto_for(c, &TRANSFORM_STREAM).resolve(vm)?;
    let cancel = super::function_member(vm, by, "cancel")?;
    let flush = super::function_member(vm, by, "flush")?;
    let kind = |vm: &mut Vm, name| match by.as_object() {
        Some(_) => conv::member(vm, by, name),
        None => Ok(None),
    };
    let readable_type = kind(vm, "readableType")?;
    let start = super::function_member(vm, by, "start")?;
    let transform = super::function_member(vm, by, "transform")?;
    let writable_type = kind(vm, "writableType")?;
    if readable_type.is_some() || writable_type.is_some() {
        return Err(vm.range_error("There are no kinds of transform stream."));
    }
    let r_mark = r.mark(vm, 0.0)?;
    let w_mark = w.mark(vm, 1.0)?;
    let started = vm.new_promise();
    vm.root(started.into());
    let by_script = Transformer::Script {
        this: by,
        transform,
        flush,
        cancel,
    };
    let (w, r) = ((w_mark, w.size), (r_mark, r.size));
    let s = set_up(vm, proto, by_script, started, w, r)?;
    let controller = of::<Transform>(vm, s).controller;
    let v = if start.is_undefined() {
        Value::UNDEFINED
    } else {
        vm.call(start, by, &[controller.into()])?
    };
    vm.resolve_promise(started, v);
    Ok(s.into())
}
fn set_up(
    vm: &mut Vm,
    proto: Obj,
    by: Transformer,
    started: Obj,
    w: (f64, Value),
    r: (f64, Value),
) -> Res<Obj> {
    let change = vm.new_promise();
    vm.root(change.into());
    let s = Transform {
        readable: Obj::NONE,
        writable: Obj::NONE,
        controller: Obj::NONE,
        backpressure: true,
        change,
    };
    let s = vm.new_with(proto, Kind::host(s));
    vm.root(s.into());
    let proto = crate::idl::install(vm, &CONTROLLER);
    let controller = Controller {
        stream: s,
        by,
        finish: None,
    };
    let controller = vm.new_with(proto, Kind::host(controller));
    vm.root(controller.into());
    of::<Transform>(vm, s).controller = controller;
    let sink = Sink::Native {
        state: s.into(),
        write: sink_write,
        close: sink_close,
        abort: sink_abort,
    };
    let writable = writable::create(vm, sink, Start::Wait(started), w.0, w.1)?;
    of::<Transform>(vm, s).writable = writable;
    let source = Source::Native {
        state: s.into(),
        pull: Some(source_pull),
        cancel: Some(source_cancel),
    };
    let readable = readable::create(vm, source, Start::Wait(started), r.0, r.1)?;
    of::<Transform>(vm, s).readable = readable;
    Ok(s)
}
/// A transform stream whose work native code does.
pub fn native(vm: &mut Vm, by: Transformer) -> Res<Obj> {
    let proto = crate::idl::install(vm, &TRANSFORM_STREAM);
    let started = resolved(vm, Value::UNDEFINED);
    let undefined = Value::UNDEFINED;
    set_up(vm, proto, by, started, (1.0, undefined), (0.0, undefined))
}
/// One whose sides were made elsewhere, for one that came in a message.
pub fn of_sides(vm: &mut Vm, readable: Obj, writable: Obj) -> Obj {
    let proto = crate::idl::install(vm, &TRANSFORM_STREAM);
    let change = resolved(vm, Value::UNDEFINED);
    let s = Transform {
        readable,
        writable,
        controller: Obj::NONE,
        backpressure: false,
        change,
    };
    let s = vm.new_with(proto, Kind::host(s));
    vm.root(s.into());
    s
}
/// The two sides: readable and writable.
pub fn sides(vm: &mut Vm, transform: Obj) -> (Obj, Obj) {
    let t = of::<Transform>(vm, transform);
    (t.readable, t.writable)
}

// ---- What the standard calls them ----

fn output_of(vm: &mut Vm, s: Obj) -> Obj {
    let r = of::<Transform>(vm, s).readable;
    of::<Readable>(vm, r)
        .controller
        .expect("set when it was made")
}
fn output(vm: &mut Vm, controller: Obj) -> Obj {
    let s = of::<Controller>(vm, controller).stream;
    output_of(vm, s)
}
fn input_of(vm: &mut Vm, s: Obj) -> Obj {
    let w = of::<Transform>(vm, s).writable;
    of::<Writable>(vm, w)
        .controller
        .expect("set when it was made")
}
fn set_backpressure(vm: &mut Vm, s: Obj, full: bool) {
    let p = vm.new_promise();
    let t = of::<Transform>(vm, s);
    t.backpressure = full;
    let old = std::mem::replace(&mut t.change, p);
    vm.resolve_promise(old, Value::UNDEFINED);
}
fn unblock_write(vm: &mut Vm, s: Obj) {
    if of::<Transform>(vm, s).backpressure {
        set_backpressure(vm, s, false);
    }
}
fn forget_transformer(vm: &mut Vm, s: Obj) -> Transformer {
    let c = of::<Transform>(vm, s).controller;
    std::mem::replace(&mut of::<Controller>(vm, c).by, Transformer::None)
}
/// `TransformStreamError`
fn error(vm: &mut Vm, s: Obj, e: Value) -> Res<()> {
    vm.root(e);
    let r = output_of(vm, s);
    readable::error(vm, r, e)?;
    error_writable(vm, s, e)
}
fn error_writable(vm: &mut Vm, s: Obj, e: Value) -> Res<()> {
    forget_transformer(vm, s);
    let w = input_of(vm, s);
    writable::error_if_needed(vm, w, e)?;
    unblock_write(vm, s);
    Ok(())
}
/// `TransformStreamDefaultControllerEnqueue`
pub fn enqueue(vm: &mut Vm, controller: Obj, chunk: Value) -> Res<()> {
    let s = of::<Controller>(vm, controller).stream;
    let r = output_of(vm, s);
    if !readable::can_enqueue(vm, r) {
        return Err(vm.type_error("The stream takes no more chunks."));
    }
    if let Err(e) = caught(readable::enqueue(vm, r, chunk))? {
        error_writable(vm, s, e)?;
        let r = of::<Transform>(vm, s).readable;
        return Err(Throw(of::<Readable>(vm, r).error));
    }
    let full = readable::has_backpressure(vm, r);
    if full != of::<Transform>(vm, s).backpressure {
        set_backpressure(vm, s, true);
    }
    Ok(())
}
fn terminate(vm: &mut Vm, controller: Obj) -> Res<()> {
    let s = of::<Controller>(vm, controller).stream;
    let r = output_of(vm, s);
    readable::close(vm, r)?;
    let Throw(e) = vm.type_error("The stream was ended by its transformer.");
    vm.root(e);
    error_writable(vm, s, e)
}

fn perform(vm: &mut Vm, s: Obj, chunk: Value) -> Res<Obj> {
    let controller = of::<Transform>(vm, s).controller;
    let p = match of::<Controller>(vm, controller).by {
        Transformer::None => resolved(vm, Value::UNDEFINED),
        Transformer::Script {
            this, transform, ..
        } => {
            if transform.is_undefined() {
                let r = enqueue(vm, controller, chunk).map(|()| Value::UNDEFINED);
                super::as_promise(vm, r)?
            } else {
                call_for_promise(vm, transform, this, &[chunk, controller.into()])?
            }
        }
        Transformer::Native {
            state, transform, ..
        } => {
            // What it makes is of the window that the stream is from, whoever
            // writes to it.
            let own = vm.realm_of(controller);
            vm.in_realm(own, |vm| {
                let r = transform(vm, state, chunk, controller).map(|()| Value::UNDEFINED);
                super::as_promise(vm, r)
            })?
        }
    };
    Ok(react_then(
        vm,
        p,
        None,
        Some(|vm, c| {
            let s = vm.captured(c, 0).as_object().expect("the stream");
            let e = c.arg(vm, 0);
            error(vm, s, e)?;
            Err(Throw(e))
        }),
        s.into(),
    ))
}
fn sink_write(vm: &mut Vm, s: Value, chunk: Value) -> Res<Obj> {
    let s = s.as_object().expect("our own state");
    let t = of::<Transform>(vm, s);
    if !t.backpressure {
        return perform(vm, s, chunk);
    }
    let change = t.change;
    let f = super::callback(
        vm,
        |vm, c| {
            let s = vm.captured(c, 0).as_object().expect("the stream");
            let chunk = vm.captured(c, 1);
            let w = of::<Transform>(vm, s).writable;
            let w = of::<Writable>(vm, w);
            if w.state == writable::State::Erroring {
                return Err(Throw(w.error));
            }
            perform(vm, s, chunk).map(Value::from)
        },
        vec![s.into(), chunk],
    );
    let out = vm.new_promise();
    vm.root(out.into());
    vm.perform_then(change, f, Value::UNDEFINED, out.into());
    Ok(out)
}
/// The promise of the end when it is under way, or a new one and `true`.
fn begin_finish(vm: &mut Vm, s: Obj) -> (Obj, bool) {
    let controller = of::<Transform>(vm, s).controller;
    if let Some(p) = of::<Controller>(vm, controller).finish {
        return (p, false);
    }
    let p = vm.new_promise();
    vm.root(p.into());
    of::<Controller>(vm, controller).finish = Some(p);
    (p, true)
}
fn finish_with(vm: &mut Vm, s: Obj, r: Result<(), Value>) {
    let controller = of::<Transform>(vm, s).controller;
    if let Some(p) = of::<Controller>(vm, controller).finish {
        match r {
            Ok(()) => vm.resolve_promise(p, Value::UNDEFINED),
            Err(e) => vm.reject_promise(p, e),
        }
    }
}
fn tell_cancel(vm: &mut Vm, s: Obj, reason: Value) -> Res<Obj> {
    let controller = of::<Transform>(vm, s).controller;
    let p = match of::<Controller>(vm, controller).by {
        Transformer::Script { this, cancel, .. } => call_for_promise(vm, cancel, this, &[reason])?,
        _ => resolved(vm, Value::UNDEFINED),
    };
    forget_transformer(vm, s);
    Ok(p)
}
/// After the transformer has been told of the end of the writable side.
fn settle_readable(vm: &mut Vm, c: &Call, failed: bool, close: bool) -> Res<Value> {
    let s = vm.captured(c, 0).as_object().expect("the stream");
    let (reason, answer) = (vm.captured(c, 1), c.arg(vm, 0));
    let out = output_of(vm, s);
    if failed {
        readable::error(vm, out, answer)?;
        finish_with(vm, s, Err(answer));
        return Ok(Value::UNDEFINED);
    }
    let r = of::<Transform>(vm, s).readable;
    let r = of::<Readable>(vm, r);
    if r.state == readable::State::Errored {
        let e = r.error;
        finish_with(vm, s, Err(e));
    } else {
        if close {
            readable::close(vm, out)?;
        } else {
            readable::error(vm, out, reason)?;
        }
        finish_with(vm, s, Ok(()));
    }
    Ok(Value::UNDEFINED)
}
fn sink_abort(vm: &mut Vm, s: Value, reason: Value) -> Res<Obj> {
    let s = s.as_object().expect("our own state");
    let (finish, new) = begin_finish(vm, s);
    if new {
        let p = tell_cancel(vm, s, reason)?;
        let state = vec![s.into(), reason];
        let ok = super::callback(
            vm,
            |vm, c| settle_readable(vm, c, false, false),
            state.clone(),
        );
        let bad = super::callback(vm, |vm, c| settle_readable(vm, c, true, false), state);
        vm.perform_then(p, ok, bad, Value::UNDEFINED);
    }
    Ok(finish)
}
fn sink_close(vm: &mut Vm, s: Value, _: Value) -> Res<Obj> {
    let s = s.as_object().expect("our own state");
    let (finish, new) = begin_finish(vm, s);
    if new {
        let controller = of::<Transform>(vm, s).controller;
        let p = match of::<Controller>(vm, controller).by {
            Transformer::None => resolved(vm, Value::UNDEFINED),
            Transformer::Script { this, flush, .. } => {
                call_for_promise(vm, flush, this, &[controller.into()])?
            }
            Transformer::Native { state, flush, .. } => {
                let own = vm.realm_of(controller);
                vm.in_realm(own, |vm| {
                    let r = flush(vm, state, controller).map(|()| Value::UNDEFINED);
                    super::as_promise(vm, r)
                })?
            }
        };
        forget_transformer(vm, s);
        let state = vec![s.into(), Value::UNDEFINED];
        let ok = super::callback(
            vm,
            |vm, c| settle_readable(vm, c, false, true),
            state.clone(),
        );
        let bad = super::callback(vm, |vm, c| settle_readable(vm, c, true, true), state);
        vm.perform_then(p, ok, bad, Value::UNDEFINED);
    }
    Ok(finish)
}
fn source_pull(vm: &mut Vm, s: Value, _: Value) -> Res<Obj> {
    let s = s.as_object().expect("our own state");
    set_backpressure(vm, s, false);
    Ok(of::<Transform>(vm, s).change)
}
fn source_cancel(vm: &mut Vm, s: Value, reason: Value) -> Res<Obj> {
    let s = s.as_object().expect("our own state");
    let (finish, new) = begin_finish(vm, s);
    if !new {
        return Ok(finish);
    }
    let p = tell_cancel(vm, s, reason)?;
    let state = vec![s.into(), reason];
    let ok = super::callback(vm, |vm, c| settle_writable(vm, c, false), state.clone());
    let bad = super::callback(vm, |vm, c| settle_writable(vm, c, true), state);
    vm.perform_then(p, ok, bad, Value::UNDEFINED);
    Ok(finish)
}
/// After the transformer has been told of the end of the readable side.
fn settle_writable(vm: &mut Vm, c: &Call, failed: bool) -> Res<Value> {
    let s = vm.captured(c, 0).as_object().expect("the stream");
    let (reason, answer) = (vm.captured(c, 1), c.arg(vm, 0));
    let w = of::<Transform>(vm, s).writable;
    let w = of::<Writable>(vm, w);
    if !failed && w.state == writable::State::Errored {
        let e = w.error;
        finish_with(vm, s, Err(e));
        return Ok(Value::UNDEFINED);
    }
    let input = input_of(vm, s);
    let e = if failed { answer } else { reason };
    writable::error_if_needed(vm, input, e)?;
    unblock_write(vm, s);
    finish_with(vm, s, if failed { Err(answer) } else { Ok(()) });
    Ok(Value::UNDEFINED)
}
