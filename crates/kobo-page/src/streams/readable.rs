//! `ReadableStream`, its default controller and both of its readers.

use super::strategy::{check_size, measure, Given, Queue};
use super::{
    bytes, call_for_promise, caught, host_data, illegal_promise, is, is_pending, mark_handled, of,
    react, react_then, rejected, resolved, Algorithm,
};
use crate::conv;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::page::page;
use crate::windows::for_owner;
use kobo_js::atom::{sym, Atom};
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::vm::IterRec;
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Readable,
    Closed,
    Errored,
}
pub struct Readable {
    pub state: State,
    pub error: Value,
    pub disturbed: bool,
    pub reader: Option<Obj>,
    pub controller: Option<Obj>,
}
host_data!(Readable, |s, m| {
    m.value(s.error);
    s.reader
        .iter()
        .chain(&s.controller)
        .for_each(|&o| m.object(o));
});

/// Both kinds of reader. They differ in what a waiting read is given.
pub struct Reader {
    pub byob: bool,
    pub stream: Option<Obj>,
    pub closed: Obj,
    pub reads: VecDeque<Request>,
}
host_data!(Reader, |s, m| {
    m.object(s.closed);
    s.stream.iter().for_each(|&o| m.object(o));
    s.reads.iter().for_each(|r| r.trace(m));
});

/// What comes of a read.
#[derive(Clone, Copy)]
pub enum Got {
    Chunk(Value),
    /// The end. A read into a buffer gets that buffer back, or undefined after
    /// the stream was canceled.
    Close(Value),
    Error(Value),
}
/// Somebody who waits for a chunk.
#[derive(Clone, Copy)]
pub enum Request {
    /// A script, through the promise that `read` gave it.
    Promise(Obj),
    Native(fn(&mut Vm, Value, Got) -> Res<()>, Value),
}
impl Request {
    fn trace(&self, m: &mut kobo_js::Marker) {
        match self {
            Request::Promise(p) => m.object(*p),
            Request::Native(_, v) => m.value(*v),
        }
    }
    pub fn give(self, vm: &mut Vm, got: Got) -> Res<()> {
        match self {
            Request::Promise(p) => {
                vm.root(p.into());
                match got {
                    Got::Chunk(v) => {
                        vm.root(v);
                        let r = vm.iter_result(v, false);
                        vm.resolve_promise(p, r);
                    }
                    Got::Close(v) => {
                        vm.root(v);
                        let r = vm.iter_result(v, true);
                        vm.resolve_promise(p, r);
                    }
                    Got::Error(e) => vm.reject_promise(p, e),
                }
                Ok(())
            }
            Request::Native(run, state) => {
                vm.root(state);
                run(vm, state, got)
            }
        }
    }
}

/// Where a readable stream's chunks come from.
#[derive(Clone, Copy)]
pub enum Source {
    /// Nowhere: whoever made the stream puts them in.
    None,
    Script {
        this: Value,
        pull: Value,
        cancel: Value,
    },
    Native {
        state: Value,
        pull: Option<Algorithm>,
        cancel: Option<Algorithm>,
    },
}
impl Source {
    pub fn trace(&self, m: &mut kobo_js::Marker) {
        match self {
            Source::None => {}
            Source::Script { this, pull, cancel } => m.values(&[*this, *pull, *cancel]),
            Source::Native { state, .. } => m.value(*state),
        }
    }
    pub fn pull(self, vm: &mut Vm, controller: Obj) -> Res<Obj> {
        match self {
            Source::Script { this, pull, .. } => {
                call_for_promise(vm, pull, this, &[controller.into()])
            }
            Source::Native {
                state,
                pull: Some(f),
                ..
            } => f(vm, state, controller.into()),
            _ => Ok(resolved(vm, Value::UNDEFINED)),
        }
    }
    pub fn cancel(self, vm: &mut Vm, reason: Value) -> Res<Obj> {
        match self {
            Source::Script { this, cancel, .. } => call_for_promise(vm, cancel, this, &[reason]),
            Source::Native {
                state,
                cancel: Some(f),
                ..
            } => f(vm, state, reason),
            _ => Ok(resolved(vm, Value::UNDEFINED)),
        }
    }
}
/// What happens first in the life of a stream, before anything is pulled from
/// it or written to it.
#[derive(Clone, Copy)]
pub enum Start {
    None,
    /// Calls this function of a script on this object.
    Call(Value, Value),
    Wait(Obj),
}
impl Start {
    /// The promise to wait for.
    pub fn run(self, vm: &mut Vm, controller: Obj) -> Res<Obj> {
        let v = match self {
            Start::None => Value::UNDEFINED,
            Start::Call(f, _) if f.is_undefined() => Value::UNDEFINED,
            Start::Call(f, this) => vm.call(f, this, &[controller.into()])?,
            Start::Wait(p) => p.into(),
        };
        vm.root(v);
        Ok(resolved(vm, v))
    }
}

/// `ReadableStreamDefaultController`
pub struct Controller {
    pub stream: Obj,
    pub queue: Queue,
    started: bool,
    close_requested: bool,
    pulling: bool,
    pull_again: bool,
    size: Value,
    mark: f64,
    source: Source,
}
host_data!(Controller, |s, m| {
    m.object(s.stream);
    m.value(s.size);
    s.queue.trace(m);
    s.source.trace(m);
});

pub static READABLE_STREAM: Interface = Interface {
    name: "ReadableStream",
    make: Some((0, construct)),
    attrs: &[ro("locked", |vm, c| {
        let s = this(vm, c)?;
        Ok(is_locked(vm, s).into())
    })],
    methods: &[
        op("cancel", 0, cancel_method),
        op("getReader", 0, |vm, c| for_owner(vm, c, get_reader)),
        op("pipeThrough", 1, super::pipe::pipe_through),
        op("pipeTo", 1, super::pipe::pipe_to),
        op("tee", 0, |vm, c| for_owner(vm, c, tee)),
        op("values", 0, values),
    ],
    statics: &[op("from", 1, from)],
    later: Some(|vm, _, proto| {
        let key = vm.intern("values");
        let f = vm.own_data(proto, key).expect("in the table above");
        vm.put_new(proto, sym::ASYNC_ITERATOR, f, attr::HIDDEN);
    }),
    ..INTERFACE
};
static CONTROLLER: Interface = Interface {
    name: "ReadableStreamDefaultController",
    attrs: &[ro("desiredSize", |vm, c| {
        let o = this_controller(vm, c)?;
        Ok(desired_size(vm, o).map_or(Value::NULL, Value::num))
    })],
    methods: &[
        op("close", 0, |vm, c| {
            let o = this_controller(vm, c)?;
            if !can_enqueue(vm, o) {
                return Err(vm.type_error("The stream cannot be closed now."));
            }
            close(vm, o)?;
            Ok(Value::UNDEFINED)
        }),
        op("enqueue", 0, |vm, c| {
            let o = this_controller(vm, c)?;
            if !can_enqueue(vm, o) {
                return Err(vm.type_error("The stream takes no more chunks."));
            }
            let chunk = c.arg(vm, 0);
            enqueue(vm, o, chunk)?;
            Ok(Value::UNDEFINED)
        }),
        op("error", 0, |vm, c| {
            let o = this_controller(vm, c)?;
            let e = c.arg(vm, 0);
            error(vm, o, e)?;
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
pub static DEFAULT_READER: Interface = Interface {
    name: "ReadableStreamDefaultReader",
    make: Some((1, |vm, c| make_reader(vm, c, false))),
    attrs: &[ro("closed", |vm, c| closed_attr(vm, c, false))],
    methods: &[
        op("cancel", 0, |vm, c| cancel_reader(vm, c, false)),
        op("read", 0, |vm, c| {
            let Some(r) = as_reader(vm, c.this, false) else {
                return illegal_promise(vm);
            };
            if of::<Reader>(vm, r).stream.is_none() {
                return released_promise(vm);
            }
            let p = vm.new_promise();
            vm.root(p.into());
            read(vm, r, Request::Promise(p))?;
            Ok(p.into())
        }),
        op("releaseLock", 0, |vm, c| release_method(vm, c, false)),
    ],
    ..INTERFACE
};
pub static BYOB_READER: Interface = Interface {
    name: "ReadableStreamBYOBReader",
    make: Some((1, |vm, c| make_reader(vm, c, true))),
    attrs: &[ro("closed", |vm, c| closed_attr(vm, c, true))],
    methods: &[
        op("cancel", 0, |vm, c| cancel_reader(vm, c, true)),
        op("read", 1, bytes::read_method),
        op("releaseLock", 0, |vm, c| release_method(vm, c, true)),
    ],
    ..INTERFACE
};
/// The prototype of what `for await` walks a stream with. It has no name a
/// script could find it by.
static ITERATOR: Interface = Interface {
    name: "ReadableStream AsyncIterator",
    methods: &[
        op("next", 0, |vm, c| iterator_step(vm, c, false)),
        op("return", 1, |vm, c| iterator_step(vm, c, true)),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [&READABLE_STREAM, &DEFAULT_READER, &BYOB_READER, &CONTROLLER] {
        crate::idl::install(vm, i);
    }
}

pub fn as_stream(vm: &Vm, v: Value) -> Option<Obj> {
    is::<Readable>(vm, v)
}
pub fn stream_arg(vm: &mut Vm, v: Value) -> Res<Obj> {
    match as_stream(vm, v) {
        Some(o) => Ok(o),
        None => Err(vm.type_error("The value is not of type 'ReadableStream'.")),
    }
}
fn this(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match as_stream(vm, c.this) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}
fn this_controller(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match is::<Controller>(vm, c.this) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}
pub fn as_reader(vm: &mut Vm, v: Value, byob: bool) -> Option<Obj> {
    let o = is::<Reader>(vm, v)?;
    (of::<Reader>(vm, o).byob == byob).then_some(o)
}
pub fn released_promise(vm: &mut Vm) -> Res<Value> {
    let Throw(e) = vm.type_error("The reader has been released.");
    Ok(rejected(vm, e).into())
}

// ---- The stream ----

pub fn new_stream(vm: &mut Vm) -> Obj {
    let proto = crate::idl::install(vm, &READABLE_STREAM);
    new_stream_with(vm, proto)
}
fn new_stream_with(vm: &mut Vm, proto: Obj) -> Obj {
    let data = Readable {
        state: State::Readable,
        error: Value::UNDEFINED,
        disturbed: false,
        reader: None,
        controller: None,
    };
    let o = vm.new_with(proto, Kind::host(data));
    vm.root(o.into());
    o
}
/// `CreateReadableStream`
pub fn create(vm: &mut Vm, source: Source, start: Start, mark: f64, size: Value) -> Res<Obj> {
    let s = new_stream(vm);
    set_up(vm, s, source, start, mark, size)?;
    Ok(s)
}

fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor ReadableStream requires 'new'"));
    }
    let source = c.arg(vm, 0);
    if !source.is_undefined() && !source.is_object() {
        return Err(vm.type_error("The underlying source is not an object."));
    }
    let strategy = c.arg(vm, 1);
    let strategy = Given::read(vm, strategy)?;
    let proto = page(vm).proto_for(c, &READABLE_STREAM).resolve(vm)?;
    // In the order of their names, as the rules for dictionaries say.
    let auto = match source.as_object() {
        Some(_) => conv::member(vm, source, "autoAllocateChunkSize")?,
        None => None,
    };
    let auto = match auto {
        Some(v) => Some(conv::enforce(vm, v, 0.0, kobo_js::vm::MAX_SAFE)?),
        None => None,
    };
    let cancel = super::function_member(vm, source, "cancel")?;
    let pull = super::function_member(vm, source, "pull")?;
    let start = super::function_member(vm, source, "start")?;
    let kind = match source.as_object() {
        Some(_) => conv::member(vm, source, "type")?,
        None => None,
    };
    let of_bytes = match kind {
        Some(v) => {
            let v = vm.to_text(v)?;
            if v != "bytes" {
                return Err(vm.type_error(&format!("'{v}' is not a kind of stream.")));
            }
            true
        }
        None => false,
    };
    let s = new_stream_with(vm, proto);
    let from = Source::Script {
        this: source,
        pull,
        cancel,
    };
    let start = Start::Call(start, source);
    if of_bytes {
        if !strategy.size.is_undefined() {
            return Err(vm.range_error("A stream of bytes cannot have a strategy with 'size'."));
        }
        let mark = strategy.mark(vm, 0.0)?;
        if auto == Some(0.0) {
            return Err(vm.type_error("'autoAllocateChunkSize' must be more than zero."));
        }
        bytes::set_up(vm, s, from, start, mark, auto)?;
    } else {
        let mark = strategy.mark(vm, 1.0)?;
        set_up(vm, s, from, start, mark, strategy.size)?;
    }
    Ok(s.into())
}

/// A stream with this chunk in it, or none, that ends after it.
pub fn of_chunk(vm: &mut Vm, chunk: Option<Value>) -> Res<Obj> {
    let s = create(vm, Source::None, Start::None, 1.0, Value::UNDEFINED)?;
    vm.root(s.into());
    if let Some(c) = of::<Readable>(vm, s).controller {
        if let Some(v) = chunk {
            enqueue(vm, c, v)?;
        }
        close(vm, c)?;
    }
    Ok(s)
}
pub fn is_locked(vm: &mut Vm, s: Obj) -> bool {
    of::<Readable>(vm, s).reader.is_some()
}
pub fn state(vm: &mut Vm, s: Obj) -> State {
    of::<Readable>(vm, s).state
}
/// The reader of a locked stream, if it is of this kind.
fn reader_of(vm: &mut Vm, s: Obj, byob: bool) -> Option<Obj> {
    let r = of::<Readable>(vm, s).reader?;
    (of::<Reader>(vm, r).byob == byob).then_some(r)
}
pub fn has_reader(vm: &mut Vm, s: Obj, byob: bool) -> bool {
    reader_of(vm, s, byob).is_some()
}
/// How many reads of this kind wait.
pub fn waiting(vm: &mut Vm, s: Obj, byob: bool) -> usize {
    match reader_of(vm, s, byob) {
        Some(r) => of::<Reader>(vm, r).reads.len(),
        None => 0,
    }
}
pub fn add_request(vm: &mut Vm, s: Obj, r: Request) {
    if let Some(reader) = of::<Readable>(vm, s).reader {
        of::<Reader>(vm, reader).reads.push_back(r);
    }
}
pub fn next_request(vm: &mut Vm, s: Obj) -> Option<Request> {
    let reader = of::<Readable>(vm, s).reader?;
    of::<Reader>(vm, reader).reads.pop_front()
}

/// `ReadableStreamCancel`
pub fn cancel(vm: &mut Vm, s: Obj, reason: Value) -> Res<Obj> {
    let r = of::<Readable>(vm, s);
    r.disturbed = true;
    match r.state {
        State::Closed => return Ok(resolved(vm, Value::UNDEFINED)),
        State::Errored => {
            let e = r.error;
            return Ok(rejected(vm, e));
        }
        State::Readable => {}
    }
    close_stream(vm, s)?;
    if let Some(r) = reader_of(vm, s, true) {
        for r in std::mem::take(&mut of::<Reader>(vm, r).reads) {
            r.give(vm, Got::Close(Value::UNDEFINED))?;
        }
    }
    let Some(controller) = of::<Readable>(vm, s).controller else {
        return Ok(resolved(vm, Value::UNDEFINED));
    };
    let p = if is::<Controller>(vm, controller.into()).is_some() {
        let c = of::<Controller>(vm, controller);
        c.queue.clear();
        let source = c.source;
        let p = source.cancel(vm, reason)?;
        let c = of::<Controller>(vm, controller);
        c.source = Source::None;
        c.size = Value::UNDEFINED;
        p
    } else {
        bytes::cancel_steps(vm, controller, reason)?
    };
    vm.root(p.into());
    Ok(react_then(
        vm,
        p,
        Some(|_, _| Ok(Value::UNDEFINED)),
        None,
        Value::UNDEFINED,
    ))
}
/// `ReadableStreamClose`
pub fn close_stream(vm: &mut Vm, s: Obj) -> Res<()> {
    let r = of::<Readable>(vm, s);
    r.state = State::Closed;
    let Some(reader) = r.reader else {
        return Ok(());
    };
    let closed = of::<Reader>(vm, reader).closed;
    vm.resolve_promise(closed, Value::UNDEFINED);
    if !of::<Reader>(vm, reader).byob {
        for r in std::mem::take(&mut of::<Reader>(vm, reader).reads) {
            r.give(vm, Got::Close(Value::UNDEFINED))?;
        }
    }
    Ok(())
}
/// `ReadableStreamError`
pub fn error_stream(vm: &mut Vm, s: Obj, e: Value) -> Res<()> {
    let r = of::<Readable>(vm, s);
    r.state = State::Errored;
    r.error = e;
    let Some(reader) = r.reader else {
        return Ok(());
    };
    let closed = of::<Reader>(vm, reader).closed;
    mark_handled(vm, closed);
    vm.reject_promise(closed, e);
    fail_reads(vm, reader, e)
}
fn fail_reads(vm: &mut Vm, reader: Obj, e: Value) -> Res<()> {
    for r in std::mem::take(&mut of::<Reader>(vm, reader).reads) {
        r.give(vm, Got::Error(e))?;
    }
    Ok(())
}
/// Ends a stream with an error, whichever controller it has.
pub fn fail(vm: &mut Vm, s: Obj, e: Value) -> Res<()> {
    let controller = of::<Readable>(vm, s).controller;
    match controller {
        Some(c) if is::<Controller>(vm, c.into()).is_some() => error(vm, c, e),
        Some(c) => bytes::error(vm, c, e),
        None => Ok(()),
    }
}

fn cancel_method(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(s) = as_stream(vm, c.this) else {
        return illegal_promise(vm);
    };
    if is_locked(vm, s) {
        let Throw(e) = vm.type_error("A locked stream cannot be canceled.");
        return Ok(rejected(vm, e).into());
    }
    let reason = c.arg(vm, 0);
    cancel(vm, s, reason).map(Value::from)
}

// ---- Readers ----

/// `AcquireReadableStreamDefaultReader` and its like for buffers.
pub fn acquire(vm: &mut Vm, s: Obj, byob: bool) -> Res<Obj> {
    let i = if byob { &BYOB_READER } else { &DEFAULT_READER };
    let proto = crate::idl::install(vm, i);
    acquire_with(vm, s, byob, proto)
}
fn acquire_with(vm: &mut Vm, s: Obj, byob: bool, proto: Obj) -> Res<Obj> {
    if is_locked(vm, s) {
        return Err(vm.type_error("The stream is locked to a reader already."));
    }
    if byob {
        let controller = of::<Readable>(vm, s).controller;
        if !controller.is_some_and(|c| bytes::is_controller(vm, c)) {
            return Err(vm.type_error("Only a stream of bytes can be read into a buffer."));
        }
    }
    let r = of::<Readable>(vm, s);
    let (state, e) = (r.state, r.error);
    let closed = vm.new_promise();
    vm.root(closed.into());
    match state {
        State::Readable => {}
        State::Closed => vm.resolve_promise(closed, Value::UNDEFINED),
        State::Errored => {
            mark_handled(vm, closed);
            vm.reject_promise(closed, e);
        }
    }
    let data = Reader {
        byob,
        stream: Some(s),
        closed,
        reads: VecDeque::new(),
    };
    let o = vm.new_with(proto, Kind::host(data));
    vm.root(o.into());
    of::<Readable>(vm, s).reader = Some(o);
    Ok(o)
}
/// `ReadableStreamDefaultReaderRelease` and its like for buffers.
pub fn release(vm: &mut Vm, reader: Obj) -> Res<()> {
    let r = of::<Reader>(vm, reader);
    let closed = r.closed;
    let Some(s) = r.stream.take() else {
        return Ok(());
    };
    let Throw(e) = vm.type_error("The reader has been released.");
    vm.root(e);
    let closed = if is_pending(vm, closed) {
        closed
    } else {
        let p = vm.new_promise();
        of::<Reader>(vm, reader).closed = p;
        p
    };
    mark_handled(vm, closed);
    vm.reject_promise(closed, e);
    let r = of::<Readable>(vm, s);
    r.reader = None;
    if let Some(c) = r.controller {
        bytes::release_steps(vm, c);
    }
    let Throw(e) = vm.type_error("The reader was released before the read was done.");
    vm.root(e);
    fail_reads(vm, reader, e)
}
/// `ReadableStreamDefaultReaderRead`
pub fn read(vm: &mut Vm, reader: Obj, request: Request) -> Res<()> {
    let Some(s) = of::<Reader>(vm, reader).stream else {
        let Throw(e) = vm.type_error("The reader has been released.");
        return request.give(vm, Got::Error(e));
    };
    let r = of::<Readable>(vm, s);
    r.disturbed = true;
    match (r.state, r.controller) {
        (State::Errored, _) => {
            let e = r.error;
            request.give(vm, Got::Error(e))
        }
        (State::Closed, _) | (_, None) => request.give(vm, Got::Close(Value::UNDEFINED)),
        (State::Readable, Some(c)) => {
            if is::<Controller>(vm, c.into()).is_some() {
                pull_steps(vm, c, request)
            } else {
                bytes::pull_steps(vm, c, request)
            }
        }
    }
}

fn tee(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this(vm, c)?;
    let (a, b) = super::tee::tee(vm, s, false)?;
    Ok(vm.new_array(vec![a.into(), b.into()]).into())
}
fn get_reader(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this(vm, c)?;
    let options = c.arg(vm, 0);
    let byob = match conv::member(vm, options, "mode")? {
        Some(v) => {
            let v = vm.to_text(v)?;
            if v != "byob" {
                return Err(vm.type_error(&format!("'{v}' is not a mode of reading.")));
            }
            true
        }
        None => false,
    };
    acquire(vm, s, byob).map(Value::from)
}
fn make_reader(vm: &mut Vm, c: &Call, byob: bool) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("This constructor requires 'new'"));
    }
    need(vm, c, 1)?;
    let s = c.arg(vm, 0);
    let s = stream_arg(vm, s)?;
    let i = if byob { &BYOB_READER } else { &DEFAULT_READER };
    let proto = page(vm).proto_for(c, i).resolve(vm)?;
    acquire_with(vm, s, byob, proto).map(Value::from)
}
fn closed_attr(vm: &mut Vm, c: &Call, byob: bool) -> Res<Value> {
    match as_reader(vm, c.this, byob) {
        Some(r) => Ok(of::<Reader>(vm, r).closed.into()),
        None => illegal_promise(vm),
    }
}
fn cancel_reader(vm: &mut Vm, c: &Call, byob: bool) -> Res<Value> {
    let Some(r) = as_reader(vm, c.this, byob) else {
        return illegal_promise(vm);
    };
    let Some(s) = of::<Reader>(vm, r).stream else {
        return released_promise(vm);
    };
    let reason = c.arg(vm, 0);
    cancel(vm, s, reason).map(Value::from)
}
fn release_method(vm: &mut Vm, c: &Call, byob: bool) -> Res<Value> {
    let Some(r) = as_reader(vm, c.this, byob) else {
        return illegal_this(vm);
    };
    release(vm, r)?;
    Ok(Value::UNDEFINED)
}

// ---- The default controller ----

fn set_up(vm: &mut Vm, s: Obj, source: Source, start: Start, mark: f64, size: Value) -> Res<()> {
    let proto = crate::idl::install(vm, &CONTROLLER);
    let data = Controller {
        stream: s,
        queue: Queue::default(),
        started: false,
        close_requested: false,
        pulling: false,
        pull_again: false,
        size,
        mark,
        source,
    };
    let c = vm.new_with(proto, Kind::host(data));
    vm.root(c.into());
    of::<Readable>(vm, s).controller = Some(c);
    let started = start.run(vm, c)?;
    react(
        vm,
        started,
        Some(|vm, c| {
            let o = vm.captured(c, 0).as_object().expect("given below");
            of::<Controller>(vm, o).started = true;
            pull_if_needed(vm, o)?;
            Ok(Value::UNDEFINED)
        }),
        Some(failed),
        c.into(),
    );
    Ok(())
}
/// A promise the controller waited for was rejected.
fn failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = vm.captured(c, 0).as_object().expect("a controller");
    let e = c.arg(vm, 0);
    error(vm, o, e)?;
    Ok(Value::UNDEFINED)
}
pub fn can_enqueue(vm: &mut Vm, o: Obj) -> bool {
    let c = of::<Controller>(vm, o);
    let (s, asked) = (c.stream, c.close_requested);
    !asked && state(vm, s) == State::Readable
}
pub fn desired_size(vm: &mut Vm, o: Obj) -> Option<f64> {
    let c = of::<Controller>(vm, o);
    let (s, n) = (c.stream, c.mark - c.queue.total);
    match state(vm, s) {
        State::Errored => None,
        State::Closed => Some(0.0),
        State::Readable => Some(n),
    }
}
fn should_pull(vm: &mut Vm, o: Obj) -> bool {
    if !can_enqueue(vm, o) || !of::<Controller>(vm, o).started {
        return false;
    }
    let s = of::<Controller>(vm, o).stream;
    waiting(vm, s, false) > 0 || desired_size(vm, o).is_some_and(|n| n > 0.0)
}
/// Whether a stream asked for less than it is given.
pub fn has_backpressure(vm: &mut Vm, o: Obj) -> bool {
    !should_pull(vm, o)
}
pub fn pull_if_needed(vm: &mut Vm, o: Obj) -> Res<()> {
    if !should_pull(vm, o) {
        return Ok(());
    }
    let c = of::<Controller>(vm, o);
    if c.pulling {
        c.pull_again = true;
        return Ok(());
    }
    c.pulling = true;
    let source = c.source;
    let p = source.pull(vm, o)?;
    react(
        vm,
        p,
        Some(|vm, c| {
            let o = vm.captured(c, 0).as_object().expect("a controller");
            let c = of::<Controller>(vm, o);
            c.pulling = false;
            if std::mem::take(&mut c.pull_again) {
                pull_if_needed(vm, o)?;
            }
            Ok(Value::UNDEFINED)
        }),
        Some(failed),
        o.into(),
    );
    Ok(())
}
fn forget_source(vm: &mut Vm, o: Obj) {
    let c = of::<Controller>(vm, o);
    c.source = Source::None;
    c.size = Value::UNDEFINED;
}
/// `ReadableStreamDefaultControllerClose`
pub fn close(vm: &mut Vm, o: Obj) -> Res<()> {
    if !can_enqueue(vm, o) {
        return Ok(());
    }
    let c = of::<Controller>(vm, o);
    c.close_requested = true;
    if c.queue.is_empty() {
        let s = c.stream;
        forget_source(vm, o);
        close_stream(vm, s)?;
    }
    Ok(())
}
/// `ReadableStreamDefaultControllerEnqueue`
pub fn enqueue(vm: &mut Vm, o: Obj, chunk: Value) -> Res<()> {
    if !can_enqueue(vm, o) {
        return Ok(());
    }
    let c = of::<Controller>(vm, o);
    let (s, size) = (c.stream, c.size);
    if waiting(vm, s, false) > 0 {
        if let Some(r) = next_request(vm, s) {
            r.give(vm, Got::Chunk(chunk))?;
        }
    } else {
        vm.root(chunk);
        let n = measure(vm, size, chunk)?.and_then(|n| check_size(vm, n));
        match n {
            Ok(n) => of::<Controller>(vm, o).queue.push(chunk, n),
            Err(e) => {
                vm.root(e);
                error(vm, o, e)?;
                return Err(Throw(e));
            }
        }
    }
    pull_if_needed(vm, o)
}
/// `ReadableStreamDefaultControllerError`
pub fn error(vm: &mut Vm, o: Obj, e: Value) -> Res<()> {
    let s = of::<Controller>(vm, o).stream;
    if state(vm, s) != State::Readable {
        return Ok(());
    }
    of::<Controller>(vm, o).queue.clear();
    forget_source(vm, o);
    error_stream(vm, s, e)
}
fn pull_steps(vm: &mut Vm, o: Obj, request: Request) -> Res<()> {
    let c = of::<Controller>(vm, o);
    let s = c.stream;
    let Some(chunk) = c.queue.pop() else {
        add_request(vm, s, request);
        return pull_if_needed(vm, o);
    };
    vm.root(chunk);
    let c = of::<Controller>(vm, o);
    if c.close_requested && c.queue.is_empty() {
        forget_source(vm, o);
        close_stream(vm, s)?;
    } else {
        pull_if_needed(vm, o)?;
    }
    request.give(vm, Got::Chunk(chunk))
}

// ---- Walking a stream ----

struct Walk {
    reader: Obj,
    prevent_cancel: bool,
    /// The step before, which the next one waits for.
    ongoing: Option<Obj>,
    finished: bool,
}
host_data!(Walk, |s, m| {
    m.object(s.reader);
    s.ongoing.iter().for_each(|&o| m.object(o));
});

fn values(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this(vm, c)?;
    let options = c.arg(vm, 0);
    let prevent_cancel = conv::member_bool(vm, options, "preventCancel", false)?;
    let reader = acquire(vm, s, false)?;
    let proto = match page(vm).proto(&ITERATOR) {
        Some(p) => p,
        None => {
            let p = crate::idl::install(vm, &ITERATOR);
            let parent = vm.intr.async_iterator_proto;
            vm.set_proto(p, Some(parent))?;
            vm.delete(p, Atom::CONSTRUCTOR)?;
            // Installing made it global, and it is not.
            let name = vm.intern(ITERATOR.name);
            vm.delete(vm.global, name)?;
            p
        }
    };
    let walk = Walk {
        reader,
        prevent_cancel,
        ongoing: None,
        finished: false,
    };
    Ok(vm.new_with(proto, Kind::host(walk)).into())
}
/// `next` and `return`. Each waits until the step before it is done.
fn iterator_step(vm: &mut Vm, c: &Call, end: bool) -> Res<Value> {
    let Some(o) = is::<Walk>(vm, c.this) else {
        return illegal_promise(vm);
    };
    let v = c.arg(vm, 0);
    let before = of::<Walk>(vm, o).ongoing;
    let p = match before {
        Some(before) => {
            // Whether the step before went well or not, this one follows.
            let f: kobo_js::vm::NativeFn = |vm, c| {
                let o = vm.captured(c, 0).as_object().expect("the iterator");
                let v = vm.captured(c, 1);
                if vm.captured(c, 2) == Value::TRUE {
                    leave(vm, o, v).map(Value::from)
                } else {
                    advance(vm, o).map(Value::from)
                }
            };
            let f = super::callback(vm, f, vec![o.into(), v, end.into()]);
            let p = vm.new_promise();
            vm.root(p.into());
            vm.perform_then(before, f, f, p.into());
            p
        }
        None if end => leave(vm, o, v)?,
        None => advance(vm, o)?,
    };
    let p = if end {
        // What the script gave comes back once everything is closed.
        let f = super::callback(
            vm,
            |vm, c| {
                let v = vm.captured(c, 0);
                Ok(vm.iter_result(v, true))
            },
            vec![v],
        );
        let out = vm.new_promise();
        vm.root(out.into());
        of::<Walk>(vm, o).ongoing = Some(p);
        vm.perform_then(p, f, Value::UNDEFINED, out.into());
        return Ok(out.into());
    } else {
        p
    };
    of::<Walk>(vm, o).ongoing = Some(p);
    Ok(p.into())
}
fn advance(vm: &mut Vm, o: Obj) -> Res<Obj> {
    let out = vm.new_promise();
    vm.root(out.into());
    if of::<Walk>(vm, o).finished {
        of::<Walk>(vm, o).ongoing = None;
        let r = vm.iter_result(Value::UNDEFINED, true);
        vm.resolve_promise(out, r);
        return Ok(out);
    }
    let reader = of::<Walk>(vm, o).reader;
    let state = vm.new_array(vec![o.into(), out.into()]);
    vm.root(state.into());
    let run = |vm: &mut Vm, state: Value, got: Got| {
        let parts = &vm
            .heap
            .obj(state.as_object().expect("made just above"))
            .elems();
        let (o, out) = (parts[0].as_object(), parts[1].as_object());
        let (o, out) = (o.expect("the iterator"), out.expect("a promise"));
        // The answer goes through one more promise, as the rules for
        // asynchronous iterators have it.
        let step = vm.new_promise();
        vm.root(step.into());
        let walk = of::<Walk>(vm, o);
        let reader = walk.reader;
        match got {
            Got::Chunk(v) => {
                vm.root(v);
                let r = vm.iter_result(v, false);
                vm.fulfill_promise(step, r);
            }
            Got::Close(_) => {
                walk.finished = true;
                release(vm, reader)?;
                let r = vm.iter_result(Value::UNDEFINED, true);
                vm.fulfill_promise(step, r);
            }
            Got::Error(e) => {
                walk.finished = true;
                vm.root(e);
                release(vm, reader)?;
                vm.reject_promise(step, e);
            }
        }
        let clear: kobo_js::vm::NativeFn = |vm, c| {
            let o = vm.captured(c, 0).as_object().expect("the iterator");
            let out = vm.captured(c, 1);
            let walk = of::<Walk>(vm, o);
            if walk.ongoing.map(Value::from) == Some(out) {
                walk.ongoing = None;
            }
            Ok(c.arg(vm, 0))
        };
        let failed: kobo_js::vm::NativeFn = |vm, c| {
            let o = vm.captured(c, 0).as_object().expect("the iterator");
            let out = vm.captured(c, 1);
            let walk = of::<Walk>(vm, o);
            if walk.ongoing.map(Value::from) == Some(out) {
                walk.ongoing = None;
            }
            Err(Throw(c.arg(vm, 0)))
        };
        let state = vec![o.into(), out.into()];
        let ok = super::callback(vm, clear, state.clone());
        let bad = super::callback(vm, failed, state);
        vm.perform_then(step, ok, bad, out.into());
        Ok(())
    };
    read(vm, reader, Request::Native(run, state.into()))?;
    Ok(out)
}
fn leave(vm: &mut Vm, o: Obj, v: Value) -> Res<Obj> {
    let walk = of::<Walk>(vm, o);
    if std::mem::replace(&mut walk.finished, true) {
        return Ok(resolved(vm, Value::UNDEFINED));
    }
    let (reader, keep) = (walk.reader, walk.prevent_cancel);
    let p = match of::<Reader>(vm, reader).stream {
        Some(s) if !keep => cancel(vm, s, v)?,
        _ => resolved(vm, Value::UNDEFINED),
    };
    release(vm, reader)?;
    Ok(p)
}

// ---- From anything that can be walked ----

struct Below(IterRec);
host_data!(Below, |s, m| {
    m.value(s.0.iter);
    m.value(s.0.next);
});

fn from(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    if !v.is_object() {
        return Err(vm.type_error("The value cannot be iterated."));
    }
    let r = vm.iter_open_async(v)?;
    vm.root(r.iter);
    vm.root(r.next);
    let state = super::hold(vm, Below(r)).into();
    let source = Source::Native {
        state,
        pull: Some(pull_below),
        cancel: Some(cancel_below),
    };
    create(vm, source, Start::None, 0.0, Value::UNDEFINED).map(Value::from)
}
fn pull_below(vm: &mut Vm, state: Value, controller: Value) -> Res<Obj> {
    let r = vm.host_data::<Below>(state).expect("our own state").0;
    let step = vm.call(r.next, r.iter, &[]);
    let p = super::as_promise(vm, step)?;
    Ok(react_then(
        vm,
        p,
        Some(|vm, c| {
            let o = vm.captured(c, 0).as_object().expect("the controller");
            let Some(r) = c.arg(vm, 0).as_object() else {
                return Err(vm.type_error("The iterator's result is not an object."));
            };
            let done = vm.get(r, Atom::DONE)?;
            if vm.truthy(done) {
                close(vm, o)?;
            } else {
                let v = vm.get(r, Atom::VALUE)?;
                enqueue(vm, o, v)?;
            }
            Ok(Value::UNDEFINED)
        }),
        None,
        controller,
    ))
}
fn cancel_below(vm: &mut Vm, state: Value, reason: Value) -> Res<Obj> {
    let r = vm.host_data::<Below>(state).expect("our own state").0;
    let f = match caught(vm.method(r.iter, Atom::RETURN))? {
        Ok(None) => return Ok(resolved(vm, Value::UNDEFINED)),
        Ok(Some(f)) => f,
        Err(e) => return Ok(rejected(vm, e)),
    };
    let p = call_for_promise(vm, f, r.iter, &[reason])?;
    Ok(react_then(
        vm,
        p,
        Some(|vm, c| {
            if c.arg(vm, 0).is_object() {
                return Ok(Value::UNDEFINED);
            }
            Err(vm.type_error("The iterator's result is not an object."))
        }),
        None,
        Value::UNDEFINED,
    ))
}
