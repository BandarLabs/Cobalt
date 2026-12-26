//! `pipeTo` and `pipeThrough`.

use super::readable::{self, acquire, as_stream, stream_arg, Got, Readable, Reader, Request};
use super::writable::{self, Writable, Writer};
use super::{hold, host_data, illegal_promise, is_pending, mark_handled, of, react, resolved};
use crate::abort::{on_abort, reason_of, Then};
use crate::conv;
use crate::idl::{illegal_this, need};
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};

/// `StreamPipeOptions`
struct Options {
    prevent_abort: bool,
    prevent_cancel: bool,
    prevent_close: bool,
    signal: Option<Value>,
}
impl Options {
    fn read(vm: &mut Vm, v: Value) -> Res<Options> {
        let prevent_abort = conv::member_bool(vm, v, "preventAbort", false)?;
        let prevent_cancel = conv::member_bool(vm, v, "preventCancel", false)?;
        let prevent_close = conv::member_bool(vm, v, "preventClose", false)?;
        let signal = conv::member(vm, v, "signal")?;
        if let Some(s) = signal {
            reason_of(vm, s)?;
        }
        Ok(Options {
            prevent_abort,
            prevent_cancel,
            prevent_close,
            signal,
        })
    }
}

struct Pipe {
    from: Obj,
    to: Obj,
    reader: Obj,
    writer: Obj,
    options: Options,
    promise: Obj,
    /// The write begun last.
    writing: Obj,
    shutting_down: bool,
    /// What to do before the end, and the error to end with.
    action: Action,
    error: Option<Value>,
}
#[derive(Clone, Copy)]
enum Action {
    None,
    AbortTo(Value),
    CancelFrom(Value),
    CloseTo,
    /// Both ends, as far as the options allow.
    Signal(Value),
}
host_data!(Pipe, |s, m| {
    for o in [s.from, s.to, s.reader, s.writer, s.promise, s.writing] {
        m.object(o);
    }
    s.options.signal.iter().for_each(|&v| m.value(v));
    s.error.iter().for_each(|&v| m.value(v));
    match s.action {
        Action::AbortTo(v) | Action::CancelFrom(v) | Action::Signal(v) => m.value(v),
        Action::None | Action::CloseTo => {}
    }
});

pub fn pipe_to(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(from) = as_stream(vm, c.this) else {
        return illegal_promise(vm);
    };
    let (to, options) = (c.arg(vm, 0), c.arg(vm, 1));
    crate::idl::promised(vm, |vm| {
        need(vm, c, 1)?;
        let to = writable::stream_arg(vm, to)?;
        let options = Options::read(vm, options)?;
        if readable::is_locked(vm, from) || writable::is_locked(vm, to) {
            return Err(vm.type_error("A locked stream cannot be piped."));
        }
        pipe(vm, from, to, options).map(Value::from)
    })
}
pub fn pipe_through(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(from) = as_stream(vm, c.this) else {
        return illegal_this(vm);
    };
    need(vm, c, 1)?;
    let (pair, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let Some(out) = conv::member(vm, pair, "readable")? else {
        return Err(vm.type_error("'readable' is required."));
    };
    vm.root(out);
    stream_arg(vm, out)?;
    let Some(to) = conv::member(vm, pair, "writable")? else {
        return Err(vm.type_error("'writable' is required."));
    };
    let to = writable::stream_arg(vm, to)?;
    vm.root(to.into());
    let options = Options::read(vm, options)?;
    if readable::is_locked(vm, from) || writable::is_locked(vm, to) {
        return Err(vm.type_error("A locked stream cannot be piped."));
    }
    let p = pipe(vm, from, to, options)?;
    mark_handled(vm, p);
    Ok(out)
}
/// Pipes one stream into another with no options, for native code.
pub fn join(vm: &mut Vm, from: Obj, to: Obj) -> Res<Obj> {
    let options = Options {
        prevent_abort: false,
        prevent_cancel: false,
        prevent_close: false,
        signal: None,
    };
    pipe(vm, from, to, options)
}

/// `ReadableStreamPipeTo`
fn pipe(vm: &mut Vm, from: Obj, to: Obj, options: Options) -> Res<Obj> {
    let reader = acquire(vm, from, false)?;
    let writer = writable::acquire(vm, to)?;
    of::<Readable>(vm, from).disturbed = true;
    let promise = vm.new_promise();
    vm.root(promise.into());
    let writing = resolved(vm, Value::UNDEFINED);
    let signal = options.signal;
    let pipe = hold(
        vm,
        Pipe {
            from,
            to,
            reader,
            writer,
            options,
            promise,
            writing,
            shutting_down: false,
            action: Action::None,
            error: None,
        },
    );
    if let Some(signal) = signal {
        if let Some(reason) = reason_of(vm, signal)? {
            aborted(vm, pipe.into(), reason)?;
            return Ok(promise);
        }
        on_abort(vm, signal, Then::Run(aborted, pipe.into()));
    }
    // An end or error that is there already counts at once; the order of these
    // is that of the standard.
    let r = of::<Readable>(vm, from);
    let (state, e) = (r.state, r.error);
    let closed = of::<Reader>(vm, reader).closed;
    if state == readable::State::Errored {
        from_failed(vm, pipe, e)?;
    } else {
        react(
            vm,
            closed,
            None,
            Some(|vm, c| on(vm, c, from_failed)),
            pipe.into(),
        );
    }
    let w = of::<Writable>(vm, to);
    let (to_state, e) = (w.state, w.error);
    let to_closed = of::<Writer>(vm, writer).closed;
    if to_state == writable::State::Errored {
        to_failed(vm, pipe, e)?;
    } else {
        react(
            vm,
            to_closed,
            None,
            Some(|vm, c| on(vm, c, to_failed)),
            pipe.into(),
        );
    }
    if state == readable::State::Closed {
        from_ended(vm, pipe, Value::UNDEFINED)?;
    } else {
        react(
            vm,
            closed,
            Some(|vm, c| on(vm, c, from_ended)),
            None,
            pipe.into(),
        );
    }
    if writable::is_closing(vm, to) || of::<Writable>(vm, to).state == writable::State::Closed {
        let Throw(e) = vm.type_error("The stream to write to has ended.");
        vm.root(e);
        let action = if of::<Pipe>(vm, pipe).options.prevent_cancel {
            Action::None
        } else {
            Action::CancelFrom(e)
        };
        shut_down(vm, pipe, action, Some(e))?;
    }
    step(vm, pipe)?;
    Ok(promise)
}
fn on(vm: &mut Vm, c: &Call, run: fn(&mut Vm, Obj, Value) -> Res<()>) -> Res<Value> {
    let pipe = vm.captured(c, 0).as_object().expect("the pipe");
    let v = c.arg(vm, 0);
    run(vm, pipe, v)?;
    Ok(Value::UNDEFINED)
}
fn from_failed(vm: &mut Vm, pipe: Obj, e: Value) -> Res<()> {
    let action = if of::<Pipe>(vm, pipe).options.prevent_abort {
        Action::None
    } else {
        Action::AbortTo(e)
    };
    shut_down(vm, pipe, action, Some(e))
}
fn to_failed(vm: &mut Vm, pipe: Obj, e: Value) -> Res<()> {
    let action = if of::<Pipe>(vm, pipe).options.prevent_cancel {
        Action::None
    } else {
        Action::CancelFrom(e)
    };
    shut_down(vm, pipe, action, Some(e))
}
fn from_ended(vm: &mut Vm, pipe: Obj, _: Value) -> Res<()> {
    let action = if of::<Pipe>(vm, pipe).options.prevent_close {
        Action::None
    } else {
        Action::CloseTo
    };
    shut_down(vm, pipe, action, None)
}
fn aborted(vm: &mut Vm, pipe: Value, reason: Value) -> Res<()> {
    let pipe = pipe.as_object().expect("the pipe");
    shut_down(vm, pipe, Action::Signal(reason), Some(reason))
}

/// Reads one chunk as soon as the other end is ready for it.
fn step(vm: &mut Vm, pipe: Obj) -> Res<()> {
    let p = of::<Pipe>(vm, pipe);
    if p.shutting_down {
        return Ok(());
    }
    let (reader, writer, to) = (p.reader, p.writer, p.to);
    let takes = of::<Writable>(vm, to).state == writable::State::Writable;
    let ready = of::<Writer>(vm, writer).ready;
    // Without a wait the source hears of the demand together with its start.
    if takes && !is_pending(vm, ready) {
        return readable::read(vm, reader, Request::Native(got, pipe.into()));
    }
    react(
        vm,
        ready,
        Some(|vm, c| {
            let pipe = vm.captured(c, 0).as_object().expect("the pipe");
            step(vm, pipe)?;
            Ok(Value::UNDEFINED)
        }),
        None,
        pipe.into(),
    );
    Ok(())
}
fn got(vm: &mut Vm, pipe: Value, got: Got) -> Res<()> {
    let Got::Chunk(v) = got else {
        // The reader's `closed` promise tells of the rest.
        return Ok(());
    };
    let pipe = pipe.as_object().expect("the pipe");
    // The chunk may be given from inside the source's `enqueue`, and a sink
    // does not expect to run there. The end waits for this write all the same.
    let written = vm.new_promise();
    vm.root(written.into());
    of::<Pipe>(vm, pipe).writing = written;
    let f = super::callback(
        vm,
        |vm, c| {
            let pipe = vm.captured(c, 0).as_object().expect("the pipe");
            let written = vm.captured(c, 1).as_object().expect("a promise");
            let v = c.arg(vm, 0);
            let writer = of::<Pipe>(vm, pipe).writer;
            let p = writable::write(vm, writer, v)?;
            react(vm, p, Some(done), Some(done), written.into());
            step(vm, pipe)?;
            Ok(Value::UNDEFINED)
        },
        vec![pipe.into(), written.into()],
    );
    vm.enqueue(f, vec![v]);
    Ok(())
}
fn done(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let Some(p) = vm.captured(c, 0).as_object() {
        vm.resolve_promise(p, Value::UNDEFINED);
    }
    Ok(Value::UNDEFINED)
}

fn shut_down(vm: &mut Vm, pipe: Obj, action: Action, error: Option<Value>) -> Res<()> {
    let p = of::<Pipe>(vm, pipe);
    if std::mem::replace(&mut p.shutting_down, true) {
        return Ok(());
    }
    p.action = action;
    p.error = error;
    let to = p.to;
    if of::<Writable>(vm, to).state == writable::State::Writable && !writable::is_closing(vm, to) {
        return wait_for_writes(vm, pipe);
    }
    act(vm, pipe)
}
/// What has been read is written before the end.
fn wait_for_writes(vm: &mut Vm, pipe: Obj) -> Res<()> {
    let writing = of::<Pipe>(vm, pipe).writing;
    let f = super::callback(
        vm,
        |vm, c| {
            let pipe = vm.captured(c, 0).as_object().expect("the pipe");
            let writing = of::<Pipe>(vm, pipe).writing;
            if vm.captured(c, 1) == writing.into() {
                act(vm, pipe)?;
            } else {
                wait_for_writes(vm, pipe)?;
            }
            Ok(Value::UNDEFINED)
        },
        vec![pipe.into(), writing.into()],
    );
    vm.perform_then(writing, f, f, Value::UNDEFINED);
    Ok(())
}
fn act(vm: &mut Vm, pipe: Obj) -> Res<()> {
    let p = of::<Pipe>(vm, pipe);
    let (from, to, action) = (p.from, p.to, p.action);
    let (abort, cancel) = (!p.options.prevent_abort, !p.options.prevent_cancel);
    let done = match action {
        Action::None => return finish(vm, pipe, None),
        Action::AbortTo(e) => writable::abort(vm, to, e)?,
        Action::CancelFrom(e) => readable::cancel(vm, from, e)?,
        Action::CloseTo => writable::close_politely(vm, to)?,
        Action::Signal(e) => {
            let mut parts = Vec::new();
            if abort {
                parts.push(
                    if of::<Writable>(vm, to).state == writable::State::Writable {
                        writable::abort(vm, to, e)?
                    } else {
                        resolved(vm, Value::UNDEFINED)
                    },
                );
            }
            if cancel {
                parts.push(if readable::state(vm, from) == readable::State::Readable {
                    readable::cancel(vm, from, e)?
                } else {
                    resolved(vm, Value::UNDEFINED)
                });
            }
            all(vm, parts)
        }
    };
    react(
        vm,
        done,
        Some(|vm, c| {
            let pipe = vm.captured(c, 0).as_object().expect("the pipe");
            finish(vm, pipe, None)?;
            Ok(Value::UNDEFINED)
        }),
        Some(|vm, c| {
            let pipe = vm.captured(c, 0).as_object().expect("the pipe");
            let e = c.arg(vm, 0);
            finish(vm, pipe, Some(e))?;
            Ok(Value::UNDEFINED)
        }),
        pipe.into(),
    );
    Ok(())
}
/// A promise for all of these, which fails when the first one does.
fn all(vm: &mut Vm, parts: Vec<Obj>) -> Obj {
    let mut out = resolved(vm, Value::UNDEFINED);
    for p in parts.into_iter().rev() {
        let next = vm.new_promise();
        vm.root(next.into());
        let ok = super::callback(vm, |vm, c| Ok(vm.captured(c, 0)), vec![out.into()]);
        mark_handled(vm, out);
        vm.perform_then(p, ok, Value::UNDEFINED, next.into());
        out = next;
    }
    out
}
fn finish(vm: &mut Vm, pipe: Obj, error: Option<Value>) -> Res<()> {
    let p = of::<Pipe>(vm, pipe);
    let error = error.or(p.error);
    let (reader, writer, promise, signal) = (p.reader, p.writer, p.promise, p.options.signal);
    writable::release(vm, writer);
    readable::release(vm, reader)?;
    if let Some(s) = signal {
        crate::abort::off_abort(vm, s, pipe.into());
    }
    match error {
        Some(e) => vm.reject_promise(promise, e),
        None => vm.resolve_promise(promise, Value::UNDEFINED),
    }
    Ok(())
}
