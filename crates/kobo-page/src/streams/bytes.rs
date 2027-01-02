//! Streams of bytes: `ReadableByteStreamController` and reading into buffers.

use super::buffer::{self, bytes_view, make_view, plain_view, transfer};
use super::readable::{
    add_request, as_reader, close_stream as finish, error_stream, has_reader, next_request,
    released_promise, state, waiting, Got, Readable, Reader, Request, Source, Start, State,
};
use super::{host_data, illegal_promise, is, of, react};
use crate::conv;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use kobo_js::data::{ElemKind, Kind};
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};
use std::collections::VecDeque;

struct Entry {
    buffer: Obj,
    offset: usize,
    len: usize,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum For {
    /// A buffer the stream made itself for an ordinary read.
    Default,
    Byob,
    /// The reader has gone.
    Nobody,
}
/// A buffer that is being filled for somebody.
#[derive(Clone, Copy)]
struct PullInto {
    buffer: Obj,
    /// The size of the whole buffer.
    buffer_len: usize,
    offset: usize,
    len: usize,
    filled: usize,
    /// How much must be there before the read is answered.
    min: usize,
    kind: Option<ElemKind>,
    reader: For,
}
impl PullInto {
    fn elem(&self) -> usize {
        self.kind.map_or(1, ElemKind::size)
    }
}

pub struct Controller {
    stream: Obj,
    queue: VecDeque<Entry>,
    total: usize,
    started: bool,
    close_requested: bool,
    pulling: bool,
    pull_again: bool,
    mark: f64,
    /// `autoAllocateChunkSize`
    auto: Option<f64>,
    source: Source,
    pending: VecDeque<PullInto>,
    request: Option<Obj>,
}
host_data!(Controller, |s, m| {
    m.object(s.stream);
    s.source.trace(m);
    s.queue.iter().for_each(|e| m.object(e.buffer));
    s.pending.iter().for_each(|e| m.object(e.buffer));
    s.request.iter().for_each(|&o| m.object(o));
});

/// `ReadableStreamBYOBRequest`
struct ByobRequest {
    controller: Option<Obj>,
    view: Option<Obj>,
}
host_data!(ByobRequest, |s, m| {
    s.controller
        .iter()
        .chain(&s.view)
        .for_each(|&o| m.object(o));
});

static CONTROLLER: Interface = Interface {
    name: "ReadableByteStreamController",
    attrs: &[
        ro("byobRequest", |vm, c| {
            let o = this(vm, c)?;
            Ok(byob_request(vm, o))
        }),
        ro("desiredSize", |vm, c| {
            let o = this(vm, c)?;
            Ok(desired_size(vm, o).map_or(Value::NULL, Value::num))
        }),
    ],
    methods: &[
        op("close", 0, |vm, c| {
            let o = this(vm, c)?;
            if of::<Controller>(vm, o).close_requested {
                return Err(vm.type_error("The stream is being closed already."));
            }
            must_be_readable(vm, o)?;
            close(vm, o)?;
            Ok(Value::UNDEFINED)
        }),
        op("enqueue", 1, |vm, c| {
            let o = this(vm, c)?;
            need(vm, c, 1)?;
            let v = c.arg(vm, 0);
            let view = plain_view(vm, v)?;
            if view.len == 0 {
                return Err(vm.type_error("The chunk is empty."));
            }
            if buffer::len(vm, view.buffer) == 0 {
                return Err(vm.type_error("The chunk's buffer is empty."));
            }
            if of::<Controller>(vm, o).close_requested {
                return Err(vm.type_error("The stream is being closed."));
            }
            must_be_readable(vm, o)?;
            enqueue(vm, o, view)?;
            Ok(Value::UNDEFINED)
        }),
        op("error", 0, |vm, c| {
            let o = this(vm, c)?;
            let e = c.arg(vm, 0);
            error(vm, o, e)?;
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
static BYOB_REQUEST: Interface = Interface {
    name: "ReadableStreamBYOBRequest",
    attrs: &[ro("view", |vm, c| match is::<ByobRequest>(vm, c.this) {
        Some(o) => Ok(of::<ByobRequest>(vm, o)
            .view
            .map_or(Value::NULL, Value::from)),
        None => illegal_this(vm),
    })],
    methods: &[
        op("respond", 1, |vm, c| {
            let Some(o) = is::<ByobRequest>(vm, c.this) else {
                return illegal_this(vm);
            };
            need(vm, c, 1)?;
            let n = c.arg(vm, 0);
            let n = conv::enforce(vm, n, 0.0, kobo_js::vm::MAX_SAFE)?;
            let controller = answerable(vm, o)?;
            respond(vm, controller, n as usize)?;
            Ok(Value::UNDEFINED)
        }),
        op("respondWithNewView", 1, |vm, c| {
            let Some(o) = is::<ByobRequest>(vm, c.this) else {
                return illegal_this(vm);
            };
            need(vm, c, 1)?;
            let v = c.arg(vm, 0);
            let view = plain_view(vm, v)?;
            let Some(controller) = of::<ByobRequest>(vm, o).controller else {
                return Err(vm.type_error("The request has been answered already."));
            };
            if buffer::is_detached(vm, view.buffer) {
                return Err(vm.type_error("The view's buffer is detached."));
            }
            respond_with(vm, controller, view)?;
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &CONTROLLER);
    crate::idl::install(vm, &BYOB_REQUEST);
}
fn this(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match is::<Controller>(vm, c.this) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}
pub fn is_controller(vm: &Vm, o: Obj) -> bool {
    is::<Controller>(vm, o.into()).is_some()
}
fn must_be_readable(vm: &mut Vm, o: Obj) -> Res<()> {
    let s = of::<Controller>(vm, o).stream;
    if state(vm, s) == State::Readable {
        return Ok(());
    }
    Err(vm.type_error("The stream has ended."))
}
/// The controller of a request that can still be answered.
fn answerable(vm: &mut Vm, o: Obj) -> Res<Obj> {
    let r = of::<ByobRequest>(vm, o);
    let (controller, view) = (r.controller, r.view);
    let Some(controller) = controller else {
        return Err(vm.type_error("The request has been answered already."));
    };
    let view = view.and_then(|v| buffer::view(vm, v.into()));
    if view.is_none_or(|v| buffer::is_detached(vm, v.buffer)) {
        return Err(vm.type_error("The request's buffer is detached."));
    }
    Ok(controller)
}

// ---- Making one ----

pub fn set_up(
    vm: &mut Vm,
    s: Obj,
    source: Source,
    start: Start,
    mark: f64,
    auto: Option<f64>,
) -> Res<()> {
    let proto = crate::idl::install(vm, &CONTROLLER);
    let data = Controller {
        stream: s,
        queue: VecDeque::new(),
        total: 0,
        started: false,
        close_requested: false,
        pulling: false,
        pull_again: false,
        mark,
        auto,
        source,
        pending: VecDeque::new(),
        request: None,
    };
    let c = vm.new_with(proto, Kind::host(data));
    vm.root(c.into());
    of::<Readable>(vm, s).controller = Some(c);
    let started = start.run(vm, c)?;
    react(
        vm,
        started,
        Some(|vm, c| {
            let o = vm.captured(c, 0).as_object().expect("the controller");
            of::<Controller>(vm, o).started = true;
            pull_if_needed(vm, o)?;
            Ok(Value::UNDEFINED)
        }),
        Some(failed),
        c.into(),
    );
    Ok(())
}
/// A stream of bytes that native code fills.
pub fn new_native(vm: &mut Vm, source: Source, mark: f64) -> Res<Obj> {
    let s = super::readable::new_stream(vm);
    set_up(vm, s, source, Start::None, mark, None)?;
    Ok(s)
}
fn controller_of(vm: &mut Vm, s: Obj) -> Option<Obj> {
    let c = of::<Readable>(vm, s).controller?;
    is_controller(vm, c).then_some(c)
}
/// Puts a view's bytes in a native stream, unless it has ended.
pub fn enqueue_to(vm: &mut Vm, s: Obj, chunk: Obj) -> Res<()> {
    let Some(c) = controller_of(vm, s) else {
        return Ok(());
    };
    match buffer::view(vm, chunk.into()) {
        Some(v) if v.len > 0 => enqueue(vm, c, v),
        _ => Ok(()),
    }
}
/// Ends a native stream after what is in it.
pub fn close_stream(vm: &mut Vm, s: Obj) -> Res<()> {
    let Some(c) = controller_of(vm, s) else {
        return Ok(());
    };
    close(vm, c)?;
    // Reads into buffers wait to be told that there is no more.
    if state(vm, s) == State::Closed && !of::<Controller>(vm, c).pending.is_empty() {
        respond(vm, c, 0)?;
    }
    Ok(())
}

fn failed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let o = vm.captured(c, 0).as_object().expect("a controller");
    let e = c.arg(vm, 0);
    error(vm, o, e)?;
    Ok(Value::UNDEFINED)
}

// ---- The controller ----

fn desired_size(vm: &mut Vm, o: Obj) -> Option<f64> {
    let c = of::<Controller>(vm, o);
    let (s, n) = (c.stream, c.mark - c.total as f64);
    match state(vm, s) {
        State::Errored => None,
        State::Closed => Some(0.0),
        State::Readable => Some(n),
    }
}
pub fn pull_if_needed(vm: &mut Vm, o: Obj) -> Res<()> {
    let c = of::<Controller>(vm, o);
    let s = c.stream;
    if c.close_requested || !c.started || state(vm, s) != State::Readable {
        return Ok(());
    }
    let wanted = waiting(vm, s, false) > 0
        || waiting(vm, s, true) > 0
        || desired_size(vm, o).is_some_and(|n| n > 0.0);
    if !wanted {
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
/// `ReadableByteStreamControllerError`
pub fn error(vm: &mut Vm, o: Obj, e: Value) -> Res<()> {
    let s = of::<Controller>(vm, o).stream;
    if state(vm, s) != State::Readable {
        return Ok(());
    }
    invalidate(vm, o);
    let c = of::<Controller>(vm, o);
    c.pending.clear();
    c.queue.clear();
    c.total = 0;
    c.source = Source::None;
    error_stream(vm, s, e)
}
/// `ReadableByteStreamControllerClose`
pub fn close(vm: &mut Vm, o: Obj) -> Res<()> {
    let c = of::<Controller>(vm, o);
    let s = c.stream;
    if c.close_requested || state(vm, s) != State::Readable {
        return Ok(());
    }
    let c = of::<Controller>(vm, o);
    if c.total > 0 {
        c.close_requested = true;
        return Ok(());
    }
    if c.pending.front().is_some_and(|p| p.filled % p.elem() != 0) {
        let t = vm.type_error("The stream ended in the middle of an element.");
        vm.root(t.value());
        error(vm, o, t.value())?;
        return Err(t);
    }
    c.source = Source::None;
    finish(vm, s)
}
fn put(vm: &mut Vm, o: Obj, buffer: Obj, offset: usize, len: usize) {
    let c = of::<Controller>(vm, o);
    c.queue.push_back(Entry {
        buffer,
        offset,
        len,
    });
    c.total += len;
}
fn put_copy(vm: &mut Vm, o: Obj, buffer: Obj, offset: usize, len: usize) {
    let bytes = buffer::slice(vm, buffer, offset, len);
    let copy = vm.new_buffer(bytes);
    put(vm, o, copy, 0, len);
}
/// What was filled for a reader that has gone is kept for the next one.
fn put_abandoned(vm: &mut Vm, o: Obj, p: PullInto) {
    if p.filled > 0 {
        put_copy(vm, o, p.buffer, p.offset, p.filled);
    }
    of::<Controller>(vm, o).pending.pop_front();
}
/// `ReadableByteStreamControllerEnqueue`
pub fn enqueue(vm: &mut Vm, o: Obj, view: buffer::View) -> Res<()> {
    let c = of::<Controller>(vm, o);
    let s = c.stream;
    if c.close_requested || state(vm, s) != State::Readable {
        return Ok(());
    }
    let buffer = transfer(vm, view.buffer)?;
    if let Some(&first) = of::<Controller>(vm, o).pending.front() {
        if buffer::is_detached(vm, first.buffer) {
            return Err(vm.type_error("The buffer to be filled is detached."));
        }
        invalidate(vm, o);
        let moved = transfer(vm, first.buffer)?;
        let c = of::<Controller>(vm, o);
        if let Some(p) = c.pending.front_mut() {
            p.buffer = moved;
        }
        if first.reader == For::Nobody {
            let first = PullInto {
                buffer: moved,
                ..first
            };
            put_abandoned(vm, o, first);
        }
    }
    if has_reader(vm, s, false) {
        // Reads that wait are given what is in the queue first.
        while waiting(vm, s, false) > 0 && of::<Controller>(vm, o).total > 0 {
            if let Some(r) = next_request(vm, s) {
                give_queued(vm, o, r)?;
            }
        }
        if waiting(vm, s, false) == 0 {
            put(vm, o, buffer, view.offset, view.len);
        } else {
            of::<Controller>(vm, o).pending.pop_front();
            let chunk = bytes_view(vm, buffer, view.offset, view.len);
            if let Some(r) = next_request(vm, s) {
                r.give(vm, Got::Chunk(chunk.into()))?;
            }
        }
    } else {
        put(vm, o, buffer, view.offset, view.len);
        if has_reader(vm, s, true) {
            let done = fill_pending(vm, o);
            commit_all(vm, s, done)?;
        }
    }
    pull_if_needed(vm, o)
}
fn drained(vm: &mut Vm, o: Obj) -> Res<()> {
    let c = of::<Controller>(vm, o);
    if c.total == 0 && c.close_requested {
        c.source = Source::None;
        let s = c.stream;
        return finish(vm, s);
    }
    pull_if_needed(vm, o)
}
fn give_queued(vm: &mut Vm, o: Obj, r: Request) -> Res<()> {
    let c = of::<Controller>(vm, o);
    let Some(e) = c.queue.pop_front() else {
        return Ok(());
    };
    c.total -= e.len;
    vm.root(e.buffer.into());
    drained(vm, o)?;
    let chunk = bytes_view(vm, e.buffer, e.offset, e.len);
    r.give(vm, Got::Chunk(chunk.into()))
}
/// An ordinary read of a stream of bytes.
pub fn pull_steps(vm: &mut Vm, o: Obj, r: Request) -> Res<()> {
    let c = of::<Controller>(vm, o);
    let (s, auto) = (c.stream, c.auto);
    if c.total > 0 {
        return give_queued(vm, o, r);
    }
    if let Some(n) = auto {
        // Written this way round so that a huge number fails before the cast.
        let size = if n < f64::from(u32::MAX) {
            vm.new_typed(ElemKind::U8, n as usize)
        } else {
            Err(vm.range_error("Array buffer allocation failed"))
        };
        let made = match super::caught(size)? {
            Ok(v) => v,
            Err(e) => return r.give(vm, Got::Error(e)),
        };
        vm.root(made.into());
        let buffer = vm.typed_data(made).expect("just made").buffer;
        let len = buffer::len(vm, buffer);
        of::<Controller>(vm, o).pending.push_back(PullInto {
            buffer,
            buffer_len: len,
            offset: 0,
            len,
            filled: 0,
            min: 1,
            kind: Some(ElemKind::U8),
            reader: For::Default,
        });
    }
    add_request(vm, s, r);
    pull_if_needed(vm, o)
}
pub fn cancel_steps(vm: &mut Vm, o: Obj, reason: Value) -> Res<Obj> {
    invalidate(vm, o);
    let c = of::<Controller>(vm, o);
    c.pending.clear();
    c.queue.clear();
    c.total = 0;
    let source = std::mem::replace(&mut c.source, Source::None);
    source.cancel(vm, reason)
}
/// Leaves the buffer being filled without a reader. Does nothing for the
/// other kind of controller.
pub fn release_steps(vm: &mut Vm, o: Obj) {
    if !is_controller(vm, o) {
        return;
    }
    let c = of::<Controller>(vm, o);
    c.pending.truncate(1);
    if let Some(p) = c.pending.front_mut() {
        p.reader = For::Nobody;
    }
}

// ---- Reading into a buffer ----

pub fn read_method(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(r) = as_reader(vm, c.this, true) else {
        return illegal_promise(vm);
    };
    let (v, options) = (c.arg(vm, 0), c.arg(vm, 1));
    crate::idl::promised(vm, |vm| {
        need(vm, c, 1)?;
        let view = plain_view(vm, v)?;
        let min = match conv::member(vm, options, "min")? {
            Some(n) => conv::enforce(vm, n, 0.0, kobo_js::vm::MAX_SAFE)?,
            None => 1.0,
        };
        if view.len == 0 {
            return Err(vm.type_error("The view is empty."));
        }
        if buffer::len(vm, view.buffer) == 0 {
            return Err(vm.type_error("The view's buffer is empty."));
        }
        if buffer::is_detached(vm, view.buffer) {
            return Err(vm.type_error("The view's buffer is detached."));
        }
        if min == 0.0 {
            return Err(vm.type_error("'min' must be more than zero."));
        }
        if min > (view.len / view.elem()) as f64 {
            return Err(vm.range_error("'min' is more than the view can hold."));
        }
        if of::<Reader>(vm, r).stream.is_none() {
            return released_promise(vm);
        }
        let p = vm.new_promise();
        vm.root(p.into());
        read(vm, r, view, min as usize, Request::Promise(p))?;
        Ok(p.into())
    })
}
/// `ReadableStreamBYOBReaderRead`; `min` counts elements.
pub fn read(vm: &mut Vm, reader: Obj, view: buffer::View, min: usize, r: Request) -> Res<()> {
    let Some(s) = of::<Reader>(vm, reader).stream else {
        return Ok(());
    };
    let stream = of::<Readable>(vm, s);
    stream.disturbed = true;
    if stream.state == State::Errored {
        let e = stream.error;
        return r.give(vm, Got::Error(e));
    }
    let o = stream.controller.expect("a stream of bytes");
    pull_into(vm, o, view, min, r)
}
fn pull_into(vm: &mut Vm, o: Obj, view: buffer::View, min: usize, r: Request) -> Res<()> {
    let moved = transfer(vm, view.buffer);
    let buffer = match super::caught(moved)? {
        Ok(b) => b,
        Err(e) => return r.give(vm, Got::Error(e)),
    };
    let mut p = PullInto {
        buffer,
        buffer_len: buffer::len(vm, buffer),
        offset: view.offset,
        len: view.len,
        filled: 0,
        min: min * view.elem(),
        kind: view.kind,
        reader: For::Byob,
    };
    let c = of::<Controller>(vm, o);
    let s = c.stream;
    if !c.pending.is_empty() {
        c.pending.push_back(p);
        add_request(vm, s, r);
        return Ok(());
    }
    if state(vm, s) == State::Closed {
        let empty = make_view(vm, p.kind, p.buffer, p.offset, 0);
        return r.give(vm, Got::Close(empty.into()));
    }
    if of::<Controller>(vm, o).total > 0 {
        if fill(vm, o, &mut p) {
            let v = filled_view(vm, &p)?;
            drained(vm, o)?;
            return r.give(vm, Got::Chunk(v.into()));
        }
        if of::<Controller>(vm, o).close_requested {
            let Throw(e) = vm.type_error("The stream ended in the middle of an element.");
            vm.root(e);
            error(vm, o, e)?;
            return r.give(vm, Got::Error(e));
        }
    }
    of::<Controller>(vm, o).pending.push_back(p);
    add_request(vm, s, r);
    pull_if_needed(vm, o)
}
fn filled_view(vm: &mut Vm, p: &PullInto) -> Res<Obj> {
    let buffer = transfer(vm, p.buffer)?;
    Ok(make_view(vm, p.kind, buffer, p.offset, p.filled / p.elem()))
}
/// Copies from the queue. True when there is enough for an answer.
fn fill(vm: &mut Vm, o: Obj, p: &mut PullInto) -> bool {
    let total = of::<Controller>(vm, o).total;
    let most = total.min(p.len - p.filled);
    let whole = (p.filled + most) / p.elem() * p.elem();
    let ready = whole >= p.min;
    let mut left = if ready { whole - p.filled } else { most };
    while left > 0 {
        let c = of::<Controller>(vm, o);
        let Some(e) = c.queue.front_mut() else { break };
        let n = left.min(e.len);
        let (from, offset) = (e.buffer, e.offset);
        if n == e.len {
            c.queue.pop_front();
        } else {
            e.offset += n;
            e.len -= n;
        }
        c.total -= n;
        buffer::copy(vm, p.buffer, p.offset + p.filled, from, offset, n);
        p.filled += n;
        left -= n;
    }
    ready
}
/// Fills the buffers that wait, as far as the queue goes, and gives those that
/// are done.
fn fill_pending(vm: &mut Vm, o: Obj) -> Vec<PullInto> {
    let mut done = Vec::new();
    while of::<Controller>(vm, o).total > 0 {
        let Some(mut p) = of::<Controller>(vm, o).pending.pop_front() else {
            break;
        };
        if fill(vm, o, &mut p) {
            vm.root(p.buffer.into());
            done.push(p);
        } else {
            of::<Controller>(vm, o).pending.push_front(p);
            break;
        }
    }
    done
}
fn commit_all(vm: &mut Vm, s: Obj, done: Vec<PullInto>) -> Res<()> {
    for p in done {
        commit(vm, s, p)?;
    }
    Ok(())
}
/// Answers a read with what was filled for it.
fn commit(vm: &mut Vm, s: Obj, p: PullInto) -> Res<()> {
    let closed = state(vm, s) == State::Closed;
    let v = filled_view(vm, &p)?;
    let Some(r) = next_request(vm, s) else {
        return Ok(());
    };
    r.give(
        vm,
        if closed {
            Got::Close(v.into())
        } else {
            Got::Chunk(v.into())
        },
    )
}

// ---- Answering `byobRequest` ----

fn invalidate(vm: &mut Vm, o: Obj) {
    if let Some(r) = of::<Controller>(vm, o).request.take() {
        let r = of::<ByobRequest>(vm, r);
        r.controller = None;
        r.view = None;
    }
}
pub fn byob_request(vm: &mut Vm, o: Obj) -> Value {
    let c = of::<Controller>(vm, o);
    if let Some(r) = c.request {
        return r.into();
    }
    let Some(&p) = c.pending.front() else {
        return Value::NULL;
    };
    let view = bytes_view(vm, p.buffer, p.offset + p.filled, p.len - p.filled);
    let proto = crate::idl::install(vm, &BYOB_REQUEST);
    let r = vm.new_with(
        proto,
        Kind::host(ByobRequest {
            controller: Some(o),
            view: Some(view),
        }),
    );
    of::<Controller>(vm, o).request = Some(r);
    vm.root(r.into())
}
/// The view of the first buffer that waits, for native code to fill.
pub fn request_view(vm: &mut Vm, o: Obj) -> Option<Obj> {
    let r = byob_request(vm, o).as_object()?;
    of::<ByobRequest>(vm, r).view
}
/// `ReadableByteStreamControllerRespond`
pub fn respond(vm: &mut Vm, o: Obj, n: usize) -> Res<()> {
    let c = of::<Controller>(vm, o);
    let s = c.stream;
    let Some(&p) = c.pending.front() else {
        return Ok(());
    };
    if state(vm, s) == State::Closed {
        if n != 0 {
            return Err(vm.type_error("Nothing can be written to a stream that has ended."));
        }
    } else {
        if n == 0 {
            return Err(vm.type_error("The answer is empty and the stream has not ended."));
        }
        if p.len - p.filled < n {
            return Err(vm.range_error("The answer is longer than the view."));
        }
    }
    let moved = transfer(vm, p.buffer)?;
    of::<Controller>(vm, o).pending[0].buffer = moved;
    responded(vm, o, n)
}
/// `ReadableByteStreamControllerRespondWithNewView`
pub fn respond_with(vm: &mut Vm, o: Obj, view: buffer::View) -> Res<()> {
    let c = of::<Controller>(vm, o);
    let s = c.stream;
    let Some(&p) = c.pending.front() else {
        return Ok(());
    };
    if state(vm, s) == State::Closed {
        if view.len != 0 {
            return Err(vm.type_error("Nothing can be written to a stream that has ended."));
        }
    } else if view.len == 0 {
        return Err(vm.type_error("The answer is empty and the stream has not ended."));
    }
    if p.offset + p.filled != view.offset {
        return Err(vm.range_error("The view does not begin where the buffer is filled up to."));
    }
    if p.buffer_len != buffer::len(vm, view.buffer) {
        return Err(vm.range_error("The view's buffer is not as long as the one to be filled."));
    }
    if p.filled + view.len > p.len {
        return Err(vm.range_error("The view is longer than the one to be filled."));
    }
    let moved = transfer(vm, view.buffer)?;
    of::<Controller>(vm, o).pending[0].buffer = moved;
    responded(vm, o, view.len)
}
fn responded(vm: &mut Vm, o: Obj, n: usize) -> Res<()> {
    invalidate(vm, o);
    let c = of::<Controller>(vm, o);
    let s = c.stream;
    let p = c.pending[0];
    if state(vm, s) == State::Closed {
        if p.reader == For::Nobody {
            of::<Controller>(vm, o).pending.pop_front();
        }
        let mut done = Vec::new();
        while done.len() < waiting(vm, s, true) {
            match of::<Controller>(vm, o).pending.pop_front() {
                Some(p) => done.push(p),
                None => break,
            }
        }
        commit_all(vm, s, done)?;
    } else {
        of::<Controller>(vm, o).pending[0].filled += n;
        let mut p = of::<Controller>(vm, o).pending[0];
        vm.root(p.buffer.into());
        if p.reader == For::Nobody {
            put_abandoned(vm, o, p);
            let done = fill_pending(vm, o);
            commit_all(vm, s, done)?;
        } else if p.filled >= p.min {
            of::<Controller>(vm, o).pending.pop_front();
            // The part of an element at the end goes to the next read.
            let rest = p.filled % p.elem();
            if rest > 0 {
                put_copy(vm, o, p.buffer, p.offset + p.filled - rest, rest);
                p.filled -= rest;
            }
            let done = fill_pending(vm, o);
            commit(vm, s, p)?;
            commit_all(vm, s, done)?;
        }
    }
    pull_if_needed(vm, o)
}
