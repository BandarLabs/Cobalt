//! `WritableStream`, its controller and its writer.

use super::strategy::{check_size, end_mark, is_end_mark, measure, Given, Queue};
use super::{
    call_for_promise, host_data, illegal_promise, is, is_pending, mark_handled, of, react,
    rejected, resolved,
};
use crate::conv;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::page::page;
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Writable,
    /// Failed, while something is still being written.
    Erroring,
    Errored,
    Closed,
}
#[derive(Clone, Copy)]
struct PendingAbort {
    promise: Obj,
    reason: Value,
    was_erroring: bool,
}
pub struct Writable {
    pub state: State,
    pub error: Value,
    pub writer: Option<Obj>,
    pub controller: Option<Obj>,
    write_requests: VecDeque<Obj>,
    in_flight_write: Option<Obj>,
    close_request: Option<Obj>,
    in_flight_close: Option<Obj>,
    pending_abort: Option<PendingAbort>,
    pub backpressure: bool,
}
host_data!(Writable, |s, m| {
    m.value(s.error);
    s.writer
        .iter()
        .chain(&s.controller)
        .chain(&s.write_requests)
        .chain(&s.in_flight_write)
        .chain(&s.close_request)
        .chain(&s.in_flight_close)
        .for_each(|&o| m.object(o));
    if let Some(a) = &s.pending_abort {
        m.object(a.promise);
        m.value(a.reason);
    }
});
pub struct Writer {
    pub stream: Option<Obj>,
    pub closed: Obj,
    pub ready: Obj,
}
host_data!(Writer, |s, m| {
    m.object(s.closed);
    m.object(s.ready);
    s.stream.iter().for_each(|&o| m.object(o));
});

/// Where chunks go.
#[derive(Clone, Copy)]
pub enum Sink {
    None,
    Script {
        this: Value,
        write: Value,
        close: Value,
        abort: Value,
    },
    /// Each gets the state and, in this order, the chunk, nothing, or the
    /// reason.
    Native {
        state: Value,
        write: super::Algorithm,
        close: super::Algorithm,
        abort: super::Algorithm,
    },
}
impl Sink {
    fn trace(&self, m: &mut kobo_js::Marker) {
        match self {
            Sink::None => {}
            Sink::Script {
                this,
                write,
                close,
                abort,
            } => m.values(&[*this, *write, *close, *abort]),
            Sink::Native { state, .. } => m.value(*state),
        }
    }
    fn write(self, vm: &mut Vm, chunk: Value, controller: Obj) -> Res<Obj> {
        match self {
            Sink::Script { this, write, .. } => {
                call_for_promise(vm, write, this, &[chunk, controller.into()])
            }
            Sink::Native { state, write, .. } => write(vm, state, chunk),
            Sink::None => Ok(resolved(vm, Value::UNDEFINED)),
        }
    }
    fn close(self, vm: &mut Vm) -> Res<Obj> {
        match self {
            Sink::Script { this, close, .. } => call_for_promise(vm, close, this, &[]),
            Sink::Native { state, close, .. } => close(vm, state, Value::UNDEFINED),
            Sink::None => Ok(resolved(vm, Value::UNDEFINED)),
        }
    }
    fn abort(self, vm: &mut Vm, reason: Value) -> Res<Obj> {
        match self {
            Sink::Script { this, abort, .. } => call_for_promise(vm, abort, this, &[reason]),
            Sink::Native { state, abort, .. } => abort(vm, state, reason),
            Sink::None => Ok(resolved(vm, Value::UNDEFINED)),
        }
    }
}

/// `WritableStreamDefaultController`
struct Controller {
    stream: Obj,
    queue: Queue,
    signal: Obj,
    started: bool,
    mark: f64,
    size: Value,
    sink: Sink,
}
host_data!(Controller, |s, m| {
    m.object(s.stream);
    m.object(s.signal);
    m.value(s.size);
    s.queue.trace(m);
    s.sink.trace(m);
});

pub static WRITABLE_STREAM: Interface = Interface {
    name: "WritableStream",
    make: Some((0, construct)),
    attrs: &[ro("locked", |vm, c| {
        let s = this(vm, c)?;
        Ok(is_locked(vm, s).into())
    })],
    methods: &[
        op("abort", 0, |vm, c| {
            let Some(s) = as_stream(vm, c.this) else {
                return illegal_promise(vm);
            };
            if is_locked(vm, s) {
                return refused(vm, "A locked stream cannot be aborted.");
            }
            let reason = c.arg(vm, 0);
            abort(vm, s, reason).map(Value::from)
        }),
        op("close", 0, |vm, c| {
            let Some(s) = as_stream(vm, c.this) else {
                return illegal_promise(vm);
            };
            if is_locked(vm, s) {
                return refused(vm, "A locked stream cannot be closed.");
            }
            if is_closing(vm, s) {
                return refused(vm, "The stream is being closed already.");
            }
            close(vm, s).map(Value::from)
        }),
        op("getWriter", 0, |vm, c| {
            let s = this(vm, c)?;
            acquire(vm, s).map(Value::from)
        }),
    ],
    ..INTERFACE
};
static CONTROLLER: Interface = Interface {
    name: "WritableStreamDefaultController",
    attrs: &[ro("signal", |vm, c| match is::<Controller>(vm, c.this) {
        Some(o) => Ok(of::<Controller>(vm, o).signal.into()),
        None => illegal_this(vm),
    })],
    methods: &[op("error", 0, |vm, c| {
        let Some(o) = is::<Controller>(vm, c.this) else {
            return illegal_this(vm);
        };
        let s = of::<Controller>(vm, o).stream;
        if of::<Writable>(vm, s).state == State::Writable {
            let e = c.arg(vm, 0);
            controller_error(vm, o, e)?;
        }
        Ok(Value::UNDEFINED)
    })],
    ..INTERFACE
};
pub static WRITER: Interface = Interface {
    name: "WritableStreamDefaultWriter",
    make: Some((1, |vm, c| {
        if !c.is_construct() {
            return Err(vm.type_error("This constructor requires 'new'"));
        }
        need(vm, c, 1)?;
        let s = c.arg(vm, 0);
        let s = stream_arg(vm, s)?;
        let proto = page(vm).proto_for(c, &WRITER).resolve(vm)?;
        acquire_with(vm, s, proto).map(Value::from)
    })),
    attrs: &[
        ro("closed", |vm, c| match is::<Writer>(vm, c.this) {
            Some(w) => Ok(of::<Writer>(vm, w).closed.into()),
            None => illegal_promise(vm),
        }),
        ro("desiredSize", |vm, c| {
            let Some(w) = is::<Writer>(vm, c.this) else {
                return illegal_this(vm);
            };
            let Some(s) = of::<Writer>(vm, w).stream else {
                return Err(vm.type_error("The writer has been released."));
            };
            Ok(writer_desired_size(vm, s).map_or(Value::NULL, Value::num))
        }),
        ro("ready", |vm, c| match is::<Writer>(vm, c.this) {
            Some(w) => Ok(of::<Writer>(vm, w).ready.into()),
            None => illegal_promise(vm),
        }),
    ],
    methods: &[
        op("abort", 0, |vm, c| {
            let s = match writers_stream(vm, c)? {
                Ok(s) => s,
                Err(p) => return Ok(p),
            };
            let reason = c.arg(vm, 0);
            abort(vm, s, reason).map(Value::from)
        }),
        op("close", 0, |vm, c| {
            let s = match writers_stream(vm, c)? {
                Ok(s) => s,
                Err(p) => return Ok(p),
            };
            if is_closing(vm, s) {
                return refused(vm, "The stream is being closed already.");
            }
            close(vm, s).map(Value::from)
        }),
        op("releaseLock", 0, |vm, c| {
            let Some(w) = is::<Writer>(vm, c.this) else {
                return illegal_this(vm);
            };
            release(vm, w);
            Ok(Value::UNDEFINED)
        }),
        op("write", 0, |vm, c| {
            if let Err(p) = writers_stream(vm, c)? {
                return Ok(p);
            }
            let w = c.this.as_object().expect("just looked");
            let chunk = c.arg(vm, 0);
            write(vm, w, chunk).map(Value::from)
        }),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [&WRITABLE_STREAM, &WRITER, &CONTROLLER] {
        crate::idl::install(vm, i);
    }
}
fn refused(vm: &mut Vm, message: &str) -> Res<Value> {
    let Throw(e) = vm.type_error(message);
    Ok(rejected(vm, e).into())
}
/// The stream of the writer a method was called on, or the promise to answer
/// with.
fn writers_stream(vm: &mut Vm, c: &Call) -> Res<Result<Obj, Value>> {
    let Some(w) = is::<Writer>(vm, c.this) else {
        return illegal_promise(vm).map(Err);
    };
    match of::<Writer>(vm, w).stream {
        Some(s) => Ok(Ok(s)),
        None => refused(vm, "The writer has been released.").map(Err),
    }
}
pub fn as_stream(vm: &Vm, v: Value) -> Option<Obj> {
    is::<Writable>(vm, v)
}
pub fn stream_arg(vm: &mut Vm, v: Value) -> Res<Obj> {
    match as_stream(vm, v) {
        Some(o) => Ok(o),
        None => Err(vm.type_error("The value is not of type 'WritableStream'.")),
    }
}
fn this(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match as_stream(vm, c.this) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}

// ---- Making one ----

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor WritableStream requires 'new'"));
    }
    let sink = c.arg(vm, 0);
    if !sink.is_undefined() && !sink.is_object() {
        return Err(vm.type_error("The underlying sink is not an object."));
    }
    let strategy = c.arg(vm, 1);
    let strategy = Given::read(vm, strategy)?;
    let proto = page(vm).proto_for(c, &WRITABLE_STREAM).resolve(vm)?;
    let abort = super::function_member(vm, sink, "abort")?;
    let close = super::function_member(vm, sink, "close")?;
    let start = super::function_member(vm, sink, "start")?;
    let kind = match sink.as_object() {
        Some(_) => conv::member(vm, sink, "type")?,
        None => None,
    };
    let write = super::function_member(vm, sink, "write")?;
    if kind.is_some() {
        return Err(vm.range_error("There are no kinds of writable stream."));
    }
    let mark = strategy.mark(vm, 1.0)?;
    let s = new_stream(vm, proto);
    let to = Sink::Script {
        this: sink,
        write,
        close,
        abort,
    };
    let start = super::readable::Start::Call(start, sink);
    set_up(vm, s, to, start, mark, strategy.size)?;
    Ok(s.into())
}
fn new_stream(vm: &mut Vm, proto: Obj) -> Obj {
    let data = Writable {
        state: State::Writable,
        error: Value::UNDEFINED,
        writer: None,
        controller: None,
        write_requests: VecDeque::new(),
        in_flight_write: None,
        close_request: None,
        in_flight_close: None,
        pending_abort: None,
        backpressure: false,
    };
    let o = vm.new_with(proto, Kind::host(data));
    vm.root(o.into());
    o
}
/// `CreateWritableStream`
pub fn create(
    vm: &mut Vm,
    sink: Sink,
    start: super::readable::Start,
    mark: f64,
    size: Value,
) -> Res<Obj> {
    let proto = crate::idl::install(vm, &WRITABLE_STREAM);
    create_as(vm, proto, sink, start, mark, size)
}
/// The same for an interface that has this one as its parent.
pub fn create_as(
    vm: &mut Vm,
    proto: Obj,
    sink: Sink,
    start: super::readable::Start,
    mark: f64,
    size: Value,
) -> Res<Obj> {
    let s = new_stream(vm, proto);
    set_up(vm, s, sink, start, mark, size)?;
    Ok(s)
}
/// What a stream with a sink of our own was made with, until it is over.
pub fn native_state(vm: &mut Vm, s: Obj) -> Option<Value> {
    let controller = of::<Writable>(vm, s).controller?;
    match of::<Controller>(vm, controller).sink {
        Sink::Native { state, .. } => Some(state),
        _ => None,
    }
}
fn set_up(
    vm: &mut Vm,
    s: Obj,
    sink: Sink,
    start: super::readable::Start,
    mark: f64,
    size: Value,
) -> Res<()> {
    let signal = crate::abort::new_signal(vm);
    let proto = crate::idl::install(vm, &CONTROLLER);
    let data = Controller {
        stream: s,
        queue: Queue::default(),
        signal,
        started: false,
        mark,
        size,
        sink,
    };
    let o = vm.new_with(proto, Kind::host(data));
    vm.root(o.into());
    of::<Writable>(vm, s).controller = Some(o);
    let full = has_backpressure(vm, o);
    set_backpressure(vm, s, full);
    let started = start.run(vm, o)?;
    react(
        vm,
        started,
        Some(|vm, c| {
            let o = vm.captured(c, 0).as_object().expect("the controller");
            of::<Controller>(vm, o).started = true;
            advance(vm, o)?;
            Ok(Value::UNDEFINED)
        }),
        Some(|vm, c| {
            let o = vm.captured(c, 0).as_object().expect("the controller");
            let e = c.arg(vm, 0);
            let c = of::<Controller>(vm, o);
            c.started = true;
            let s = c.stream;
            deal_with_rejection(vm, s, e)?;
            Ok(Value::UNDEFINED)
        }),
        o.into(),
    );
    Ok(())
}

// ---- The stream ----

pub fn is_locked(vm: &mut Vm, s: Obj) -> bool {
    of::<Writable>(vm, s).writer.is_some()
}
/// `WritableStreamCloseQueuedOrInFlight`
pub fn is_closing(vm: &mut Vm, s: Obj) -> bool {
    let w = of::<Writable>(vm, s);
    w.close_request.is_some() || w.in_flight_close.is_some()
}
/// `WritableStreamAbort`
pub fn abort(vm: &mut Vm, s: Obj, reason: Value) -> Res<Obj> {
    let w = of::<Writable>(vm, s);
    if matches!(w.state, State::Closed | State::Errored) {
        return Ok(resolved(vm, Value::UNDEFINED));
    }
    let o = w.controller.expect("set when it was made");
    let signal = of::<Controller>(vm, o).signal;
    crate::abort::signal_abort(vm, signal, reason)?;
    let w = of::<Writable>(vm, s);
    if matches!(w.state, State::Closed | State::Errored) {
        return Ok(resolved(vm, Value::UNDEFINED));
    }
    if let Some(a) = &w.pending_abort {
        return Ok(a.promise);
    }
    let was_erroring = w.state == State::Erroring;
    let promise = vm.new_promise();
    vm.root(promise.into());
    of::<Writable>(vm, s).pending_abort = Some(PendingAbort {
        promise,
        reason: if was_erroring {
            Value::UNDEFINED
        } else {
            reason
        },
        was_erroring,
    });
    if !was_erroring {
        start_erroring(vm, s, reason)?;
    }
    Ok(promise)
}
/// `WritableStreamClose`
pub fn close(vm: &mut Vm, s: Obj) -> Res<Obj> {
    let state = of::<Writable>(vm, s).state;
    if matches!(state, State::Closed | State::Errored) {
        let Throw(e) = vm.type_error("The stream has ended.");
        return Ok(rejected(vm, e));
    }
    let promise = vm.new_promise();
    vm.root(promise.into());
    let w = of::<Writable>(vm, s);
    w.close_request = Some(promise);
    let (writer, o) = (w.writer, w.controller.expect("set when it was made"));
    if let (Some(writer), true, State::Writable) = (writer, w.backpressure, state) {
        let ready = of::<Writer>(vm, writer).ready;
        vm.resolve_promise(ready, Value::UNDEFINED);
    }
    let end = end_mark(vm);
    of::<Controller>(vm, o).queue.push(end, 0.0);
    advance(vm, o)?;
    Ok(promise)
}
fn deal_with_rejection(vm: &mut Vm, s: Obj, e: Value) -> Res<()> {
    if of::<Writable>(vm, s).state == State::Writable {
        return start_erroring(vm, s, e);
    }
    finish_erroring(vm, s)
}
fn start_erroring(vm: &mut Vm, s: Obj, reason: Value) -> Res<()> {
    let w = of::<Writable>(vm, s);
    w.state = State::Erroring;
    w.error = reason;
    let o = w.controller.expect("set when it was made");
    if let Some(writer) = w.writer {
        reject_ready(vm, writer, reason);
    }
    let w = of::<Writable>(vm, s);
    let busy = w.in_flight_write.is_some() || w.in_flight_close.is_some();
    if !busy && of::<Controller>(vm, o).started {
        finish_erroring(vm, s)?;
    }
    Ok(())
}
fn finish_erroring(vm: &mut Vm, s: Obj) -> Res<()> {
    let w = of::<Writable>(vm, s);
    w.state = State::Errored;
    let o = w.controller.expect("set when it was made");
    of::<Controller>(vm, o).queue.clear();
    let w = of::<Writable>(vm, s);
    let e = w.error;
    for p in std::mem::take(&mut w.write_requests) {
        vm.reject_promise(p, e);
    }
    let Some(a) = of::<Writable>(vm, s).pending_abort.take() else {
        reject_closed(vm, s);
        return Ok(());
    };
    vm.root(a.promise.into());
    if a.was_erroring {
        vm.reject_promise(a.promise, e);
        reject_closed(vm, s);
        return Ok(());
    }
    let sink = std::mem::replace(&mut of::<Controller>(vm, o).sink, Sink::None);
    of::<Controller>(vm, o).size = Value::UNDEFINED;
    let p = sink.abort(vm, a.reason)?;
    let state = vec![s.into(), a.promise.into()];
    let ok = super::callback(
        vm,
        |vm, c| {
            let p = vm.captured(c, 1).as_object().expect("a promise");
            vm.resolve_promise(p, Value::UNDEFINED);
            let s = vm.captured(c, 0).as_object().expect("the stream");
            reject_closed(vm, s);
            Ok(Value::UNDEFINED)
        },
        state.clone(),
    );
    let bad = super::callback(
        vm,
        |vm, c| {
            let p = vm.captured(c, 1).as_object().expect("a promise");
            let e = c.arg(vm, 0);
            vm.reject_promise(p, e);
            let s = vm.captured(c, 0).as_object().expect("the stream");
            reject_closed(vm, s);
            Ok(Value::UNDEFINED)
        },
        state,
    );
    vm.perform_then(p, ok, bad, Value::UNDEFINED);
    Ok(())
}
/// `WritableStreamRejectCloseAndClosedPromiseIfNeeded`
fn reject_closed(vm: &mut Vm, s: Obj) {
    let w = of::<Writable>(vm, s);
    let e = w.error;
    let writer = w.writer;
    if let Some(p) = w.close_request.take() {
        vm.reject_promise(p, e);
    }
    if let Some(writer) = writer {
        let closed = of::<Writer>(vm, writer).closed;
        mark_handled(vm, closed);
        vm.reject_promise(closed, e);
    }
}
/// Changes whether the writer should hold back.
fn set_backpressure(vm: &mut Vm, s: Obj, full: bool) {
    let w = of::<Writable>(vm, s);
    let was = std::mem::replace(&mut w.backpressure, full);
    if let (Some(writer), true) = (w.writer, was != full) {
        if full {
            let p = vm.new_promise();
            of::<Writer>(vm, writer).ready = p;
        } else {
            let ready = of::<Writer>(vm, writer).ready;
            vm.resolve_promise(ready, Value::UNDEFINED);
        }
    }
}

// ---- The writer ----

pub fn acquire(vm: &mut Vm, s: Obj) -> Res<Obj> {
    let proto = crate::idl::install(vm, &WRITER);
    acquire_with(vm, s, proto)
}
fn acquire_with(vm: &mut Vm, s: Obj, proto: Obj) -> Res<Obj> {
    if is_locked(vm, s) {
        return Err(vm.type_error("The stream is locked to a writer already."));
    }
    let closing = is_closing(vm, s);
    let w = of::<Writable>(vm, s);
    let (state, e, full) = (w.state, w.error, w.backpressure);
    let closed = vm.new_promise();
    vm.root(closed.into());
    let ready = vm.new_promise();
    vm.root(ready.into());
    match state {
        State::Writable => {
            if closing || !full {
                vm.resolve_promise(ready, Value::UNDEFINED);
            }
        }
        State::Erroring => {
            mark_handled(vm, ready);
            vm.reject_promise(ready, e);
        }
        State::Closed => {
            vm.resolve_promise(ready, Value::UNDEFINED);
            vm.resolve_promise(closed, Value::UNDEFINED);
        }
        State::Errored => {
            for p in [ready, closed] {
                mark_handled(vm, p);
                vm.reject_promise(p, e);
            }
        }
    }
    let data = Writer {
        stream: Some(s),
        closed,
        ready,
    };
    let o = vm.new_with(proto, Kind::host(data));
    vm.root(o.into());
    of::<Writable>(vm, s).writer = Some(o);
    Ok(o)
}
fn reject_ready(vm: &mut Vm, w: Obj, e: Value) {
    let ready = of::<Writer>(vm, w).ready;
    let p = if is_pending(vm, ready) {
        ready
    } else {
        let p = vm.new_promise();
        of::<Writer>(vm, w).ready = p;
        p
    };
    mark_handled(vm, p);
    vm.reject_promise(p, e);
}
/// `WritableStreamDefaultWriterRelease`
pub fn release(vm: &mut Vm, w: Obj) {
    let Some(s) = of::<Writer>(vm, w).stream else {
        return;
    };
    let Throw(e) = vm.type_error("The writer has been released.");
    vm.root(e);
    reject_ready(vm, w, e);
    let closed = of::<Writer>(vm, w).closed;
    let p = if is_pending(vm, closed) {
        closed
    } else {
        let p = vm.new_promise();
        of::<Writer>(vm, w).closed = p;
        p
    };
    mark_handled(vm, p);
    vm.reject_promise(p, e);
    of::<Writable>(vm, s).writer = None;
    of::<Writer>(vm, w).stream = None;
}
fn writer_desired_size(vm: &mut Vm, s: Obj) -> Option<f64> {
    let w = of::<Writable>(vm, s);
    match w.state {
        State::Errored | State::Erroring => None,
        State::Closed => Some(0.0),
        State::Writable => {
            let o = w.controller.expect("set when it was made");
            Some(desired_size(vm, o))
        }
    }
}
/// `WritableStreamDefaultWriterWrite`
pub fn write(vm: &mut Vm, w: Obj, chunk: Value) -> Res<Obj> {
    let Some(s) = of::<Writer>(vm, w).stream else {
        return refused(vm, "The writer has been released.")
            .map(|v| v.as_object().expect("a promise"));
    };
    let o = of::<Writable>(vm, s).controller.expect("set when made");
    vm.root(chunk);
    let size = of::<Controller>(vm, o).size;
    let n = match measure(vm, size, chunk)? {
        Ok(n) => n,
        Err(e) => {
            vm.root(e);
            error_if_needed(vm, o, e)?;
            1.0
        }
    };
    if of::<Writer>(vm, w).stream != Some(s) {
        let Throw(e) = vm.type_error("The writer has been released.");
        return Ok(rejected(vm, e));
    }
    let closing = is_closing(vm, s);
    let x = of::<Writable>(vm, s);
    let (state, e) = (x.state, x.error);
    match state {
        State::Errored => return Ok(rejected(vm, e)),
        State::Closed => {
            let Throw(e) = vm.type_error("The stream has ended.");
            return Ok(rejected(vm, e));
        }
        _ if closing => {
            let Throw(e) = vm.type_error("The stream is being closed.");
            return Ok(rejected(vm, e));
        }
        State::Erroring => return Ok(rejected(vm, e)),
        State::Writable => {}
    }
    let p = vm.new_promise();
    vm.root(p.into());
    of::<Writable>(vm, s).write_requests.push_back(p);
    controller_write(vm, o, chunk, n)?;
    Ok(p)
}
/// `WritableStreamDefaultWriterCloseWithErrorPropagation`
pub fn close_politely(vm: &mut Vm, s: Obj) -> Res<Obj> {
    let closing = is_closing(vm, s);
    let w = of::<Writable>(vm, s);
    if closing || w.state == State::Closed {
        return Ok(resolved(vm, Value::UNDEFINED));
    }
    if w.state == State::Errored {
        let e = w.error;
        return Ok(rejected(vm, e));
    }
    close(vm, s)
}

// ---- The controller ----

fn desired_size(vm: &mut Vm, o: Obj) -> f64 {
    let c = of::<Controller>(vm, o);
    c.mark - c.queue.total
}
fn has_backpressure(vm: &mut Vm, o: Obj) -> bool {
    desired_size(vm, o) <= 0.0
}
fn controller_error(vm: &mut Vm, o: Obj, e: Value) -> Res<()> {
    let c = of::<Controller>(vm, o);
    c.sink = Sink::None;
    c.size = Value::UNDEFINED;
    let s = c.stream;
    start_erroring(vm, s, e)
}
/// `WritableStreamDefaultControllerErrorIfNeeded`
pub fn error_if_needed(vm: &mut Vm, o: Obj, e: Value) -> Res<()> {
    let s = of::<Controller>(vm, o).stream;
    if of::<Writable>(vm, s).state == State::Writable {
        return controller_error(vm, o, e);
    }
    Ok(())
}
/// Ends a stream from the side that takes the chunks.
pub fn fail(vm: &mut Vm, s: Obj, e: Value) -> Res<()> {
    match of::<Writable>(vm, s).controller {
        Some(c) => error_if_needed(vm, c, e),
        None => Ok(()),
    }
}
fn controller_write(vm: &mut Vm, o: Obj, chunk: Value, n: f64) -> Res<()> {
    match check_size(vm, n) {
        Ok(n) => of::<Controller>(vm, o).queue.push(chunk, n),
        Err(e) => return error_if_needed(vm, o, e),
    }
    let s = of::<Controller>(vm, o).stream;
    if !is_closing(vm, s) && of::<Writable>(vm, s).state == State::Writable {
        let full = has_backpressure(vm, o);
        set_backpressure(vm, s, full);
    }
    advance(vm, o)
}
/// `WritableStreamDefaultControllerAdvanceQueueIfNeeded`
fn advance(vm: &mut Vm, o: Obj) -> Res<()> {
    let c = of::<Controller>(vm, o);
    let (s, started) = (c.stream, c.started);
    let w = of::<Writable>(vm, s);
    if !started || w.in_flight_write.is_some() {
        return Ok(());
    }
    if w.state == State::Erroring {
        return finish_erroring(vm, s);
    }
    let Some(v) = of::<Controller>(vm, o).queue.peek() else {
        return Ok(());
    };
    if is_end_mark(vm, v) {
        return process_close(vm, o, s);
    }
    process_write(vm, o, s, v)
}
fn process_close(vm: &mut Vm, o: Obj, s: Obj) -> Res<()> {
    let w = of::<Writable>(vm, s);
    w.in_flight_close = w.close_request.take();
    let c = of::<Controller>(vm, o);
    c.queue.pop();
    let sink = std::mem::replace(&mut c.sink, Sink::None);
    let p = sink.close(vm)?;
    // The sink is kept from here on only by the promise it gave.
    of::<Controller>(vm, o).size = Value::UNDEFINED;
    react(
        vm,
        p,
        Some(|vm, c| {
            let s = vm.captured(c, 0).as_object().expect("the stream");
            let w = of::<Writable>(vm, s);
            let close = w.in_flight_close.take();
            let abort = if w.state == State::Erroring {
                w.error = Value::UNDEFINED;
                w.pending_abort.take()
            } else {
                None
            };
            w.state = State::Closed;
            let writer = w.writer;
            if let Some(p) = close {
                vm.resolve_promise(p, Value::UNDEFINED);
            }
            if let Some(a) = abort {
                vm.resolve_promise(a.promise, Value::UNDEFINED);
            }
            if let Some(writer) = writer {
                let closed = of::<Writer>(vm, writer).closed;
                vm.resolve_promise(closed, Value::UNDEFINED);
            }
            Ok(Value::UNDEFINED)
        }),
        Some(|vm, c| {
            let s = vm.captured(c, 0).as_object().expect("the stream");
            let e = c.arg(vm, 0);
            let w = of::<Writable>(vm, s);
            let close = w.in_flight_close.take();
            let abort = w.pending_abort.take();
            if let Some(p) = close {
                vm.reject_promise(p, e);
            }
            if let Some(a) = abort {
                vm.reject_promise(a.promise, e);
            }
            deal_with_rejection(vm, s, e)?;
            Ok(Value::UNDEFINED)
        }),
        s.into(),
    );
    Ok(())
}
fn process_write(vm: &mut Vm, o: Obj, s: Obj, chunk: Value) -> Res<()> {
    let w = of::<Writable>(vm, s);
    w.in_flight_write = w.write_requests.pop_front();
    let sink = of::<Controller>(vm, o).sink;
    let p = sink.write(vm, chunk, o)?;
    react(
        vm,
        p,
        Some(|vm, c| {
            let o = vm.captured(c, 0).as_object().expect("the controller");
            let s = of::<Controller>(vm, o).stream;
            if let Some(p) = of::<Writable>(vm, s).in_flight_write.take() {
                vm.resolve_promise(p, Value::UNDEFINED);
            }
            of::<Controller>(vm, o).queue.pop();
            if !is_closing(vm, s) && of::<Writable>(vm, s).state == State::Writable {
                let full = has_backpressure(vm, o);
                set_backpressure(vm, s, full);
            }
            advance(vm, o)?;
            Ok(Value::UNDEFINED)
        }),
        Some(|vm, c| {
            let o = vm.captured(c, 0).as_object().expect("the controller");
            let e = c.arg(vm, 0);
            let c = of::<Controller>(vm, o);
            let s = c.stream;
            if of::<Writable>(vm, s).state == State::Writable {
                let c = of::<Controller>(vm, o);
                c.sink = Sink::None;
                c.size = Value::UNDEFINED;
            }
            if let Some(p) = of::<Writable>(vm, s).in_flight_write.take() {
                vm.reject_promise(p, e);
            }
            deal_with_rejection(vm, s, e)?;
            Ok(Value::UNDEFINED)
        }),
        o.into(),
    );
    Ok(())
}
