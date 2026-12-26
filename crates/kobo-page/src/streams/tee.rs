//! One stream made into two.

use super::buffer::{self, bytes_view};
use super::readable::{self, acquire, release, Got, Reader, Request, Source, Start};
use super::{bytes, hold, host_data, microtask, of, resolved};
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};

struct Tee {
    stream: Obj,
    reader: Obj,
    reading: bool,
    /// Asked for more while reading, by the first or the second branch.
    again: [bool; 2],
    canceled: [bool; 2],
    reasons: [Value; 2],
    branches: [Obj; 2],
    /// Settles once both branches are canceled.
    cancel: Obj,
    /// The second branch gets chunks of its own, not the same ones.
    copies: bool,
}
host_data!(Tee, |s, m| {
    m.object(s.stream);
    m.object(s.reader);
    m.object(s.cancel);
    m.values(&s.reasons);
    s.branches.iter().for_each(|&o| m.object(o));
});

/// `ReadableStreamTee`
pub fn tee(vm: &mut Vm, s: Obj, copies: bool) -> Res<(Obj, Obj)> {
    let reader = acquire(vm, s, false)?;
    let controller = of::<readable::Readable>(vm, s).controller;
    let of_bytes = controller.is_some_and(|c| bytes::is_controller(vm, c));
    let cancel = vm.new_promise();
    vm.root(cancel.into());
    let t = hold(
        vm,
        Tee {
            stream: s,
            reader,
            reading: false,
            again: [false; 2],
            canceled: [false; 2],
            reasons: [Value::UNDEFINED; 2],
            branches: [Obj::NONE; 2],
            cancel,
            copies,
        },
    );
    for i in 0..2 {
        let source = Source::Native {
            state: t.into(),
            pull: Some(match (of_bytes, i) {
                (false, _) => pull,
                (true, 0) => pull_bytes::<0>,
                (true, _) => pull_bytes::<1>,
            }),
            cancel: Some(if i == 0 { canceled::<0> } else { canceled::<1> }),
        };
        let branch = if of_bytes {
            bytes::new_native(vm, source, 0.0)?
        } else {
            readable::create(vm, source, Start::None, 1.0, Value::UNDEFINED)?
        };
        of::<Tee>(vm, t).branches[i] = branch;
    }
    watch(vm, t, reader);
    let b = of::<Tee>(vm, t).branches;
    Ok((b[0], b[1]))
}
/// Passes an error of the stream on to both branches.
fn watch(vm: &mut Vm, t: Obj, reader: Obj) {
    let closed = of::<Reader>(vm, reader).closed;
    let f = super::callback(
        vm,
        |vm, c| {
            let t = vm.captured(c, 0).as_object().expect("the tee");
            let e = c.arg(vm, 0);
            // The reader may have been exchanged for another since.
            if Value::from(of::<Tee>(vm, t).reader) != vm.captured(c, 1) {
                return Ok(Value::UNDEFINED);
            }
            fail_both(vm, t, e)?;
            Ok(Value::UNDEFINED)
        },
        vec![t.into(), reader.into()],
    );
    vm.perform_then(closed, Value::UNDEFINED, f, Value::UNDEFINED);
}
fn fail_both(vm: &mut Vm, t: Obj, e: Value) -> Res<()> {
    let x = of::<Tee>(vm, t);
    let (branches, canceled, cancel) = (x.branches, x.canceled, x.cancel);
    for b in branches {
        readable::fail(vm, b, e)?;
    }
    if !canceled[0] || !canceled[1] {
        vm.resolve_promise(cancel, Value::UNDEFINED);
    }
    Ok(())
}

fn canceled<const I: usize>(vm: &mut Vm, t: Value, reason: Value) -> Res<Obj> {
    let t = t.as_object().expect("our own state");
    let x = of::<Tee>(vm, t);
    x.canceled[I] = true;
    x.reasons[I] = reason;
    let (both, reasons, s, cancel) = (x.canceled[1 - I], x.reasons, x.stream, x.cancel);
    if both {
        let list = vm.new_array(reasons.to_vec());
        vm.root(list.into());
        let p = readable::cancel(vm, s, list.into())?;
        vm.resolve_promise(cancel, p.into());
    }
    Ok(cancel)
}
fn state(vm: &Vm, c: &Call) -> Obj {
    vm.captured(c, 0).as_object().expect("the tee")
}

// ---- Chunks of any kind ----

fn pull(vm: &mut Vm, t: Value, _: Value) -> Res<Obj> {
    let o = t.as_object().expect("our own state");
    let x = of::<Tee>(vm, o);
    if x.reading {
        x.again[0] = true;
    } else {
        x.reading = true;
        let reader = x.reader;
        readable::read(vm, reader, Request::Native(got, t))?;
    }
    Ok(resolved(vm, Value::UNDEFINED))
}
fn got(vm: &mut Vm, t: Value, got: Got) -> Res<()> {
    let o = t.as_object().expect("our own state");
    match got {
        // Not at once, so that an error the stream already has reaches the
        // branches before the chunk does.
        Got::Chunk(v) => microtask(
            vm,
            |vm, c| {
                let t = state(vm, c);
                let v = c.arg(vm, 0);
                share(vm, t, v)?;
                Ok(Value::UNDEFINED)
            },
            t,
            v,
        ),
        Got::Close(_) => {
            let x = of::<Tee>(vm, o);
            x.reading = false;
            let (branches, canceled, cancel) = (x.branches, x.canceled, x.cancel);
            for i in 0..2 {
                if !canceled[i] {
                    close_default(vm, branches[i])?;
                }
            }
            if !canceled[0] || !canceled[1] {
                vm.resolve_promise(cancel, Value::UNDEFINED);
            }
        }
        Got::Error(_) => of::<Tee>(vm, o).reading = false,
    }
    Ok(())
}
fn close_default(vm: &mut Vm, s: Obj) -> Res<()> {
    match of::<readable::Readable>(vm, s).controller {
        Some(c) => readable::close(vm, c),
        None => Ok(()),
    }
}
fn share(vm: &mut Vm, t: Obj, chunk: Value) -> Res<()> {
    let x = of::<Tee>(vm, t);
    x.again[0] = false;
    let (branches, canceled, copies) = (x.branches, x.canceled, x.copies);
    let mut second = chunk;
    if copies && !canceled[1] {
        match super::caught(copy_chunk(vm, chunk))? {
            Ok(v) => second = vm.root(v),
            Err(e) => return cannot_copy(vm, t, e),
        }
    }
    for i in 0..2 {
        if !canceled[i] {
            if let Some(c) = of::<readable::Readable>(vm, branches[i]).controller {
                let v = if i == 0 { chunk } else { second };
                super::caught(readable::enqueue(vm, c, v))?.ok();
            }
        }
    }
    let x = of::<Tee>(vm, t);
    x.reading = false;
    if x.again[0] {
        pull(vm, t.into(), Value::UNDEFINED)?;
    }
    Ok(())
}
fn cannot_copy(vm: &mut Vm, t: Obj, e: Value) -> Res<()> {
    vm.root(e);
    let x = of::<Tee>(vm, t);
    let (branches, s, cancel) = (x.branches, x.stream, x.cancel);
    for b in branches {
        readable::fail(vm, b, e)?;
    }
    let p = readable::cancel(vm, s, e)?;
    vm.resolve_promise(cancel, p.into());
    Ok(())
}
/// A chunk of the second branch's own.
fn copy_chunk(vm: &mut Vm, v: Value) -> Res<Value> {
    let mut m = crate::cloning::write(vm, v, &[])?;
    let v = crate::cloning::read(vm, &mut m)?.0;
    Ok(vm.root(v))
}

// ---- Bytes ----

fn controller(vm: &mut Vm, s: Obj) -> Obj {
    of::<readable::Readable>(vm, s)
        .controller
        .expect("set when it was made")
}
fn pull_bytes<const I: usize>(vm: &mut Vm, t: Value, _: Value) -> Res<Obj> {
    let o = t.as_object().expect("our own state");
    pull_branch(vm, o, I)?;
    Ok(resolved(vm, Value::UNDEFINED))
}
fn pull_branch(vm: &mut Vm, t: Obj, i: usize) -> Res<()> {
    let x = of::<Tee>(vm, t);
    if x.reading {
        x.again[i] = true;
        return Ok(());
    }
    x.reading = true;
    let branch = x.branches[i];
    let c = controller(vm, branch);
    match bytes::request_view(vm, c) {
        None => {
            use_reader(vm, t, false)?;
            let reader = of::<Tee>(vm, t).reader;
            readable::read(vm, reader, Request::Native(got_bytes, t.into()))
        }
        Some(view) => {
            use_reader(vm, t, true)?;
            let reader = of::<Tee>(vm, t).reader;
            let view = buffer::view(vm, view.into()).expect("made as a view");
            let run = if i == 0 { got_into::<0> } else { got_into::<1> };
            bytes::read(vm, reader, view, 1, Request::Native(run, t.into()))
        }
    }
}
/// Changes to the other kind of reader when that is what is needed.
fn use_reader(vm: &mut Vm, t: Obj, byob: bool) -> Res<()> {
    let x = of::<Tee>(vm, t);
    let (reader, s) = (x.reader, x.stream);
    if of::<Reader>(vm, reader).byob == byob {
        return Ok(());
    }
    release(vm, reader)?;
    let reader = acquire(vm, s, byob)?;
    of::<Tee>(vm, t).reader = reader;
    watch(vm, t, reader);
    Ok(())
}
fn pull_more(vm: &mut Vm, t: Obj) -> Res<()> {
    let x = of::<Tee>(vm, t);
    x.reading = false;
    if x.again[0] {
        pull_branch(vm, t, 0)
    } else if x.again[1] {
        pull_branch(vm, t, 1)
    } else {
        Ok(())
    }
}
fn copy_bytes(vm: &mut Vm, v: buffer::View) -> buffer::View {
    let bytes = buffer::slice(vm, v.buffer, v.offset, v.len);
    let b = vm.new_buffer(bytes);
    let o = bytes_view(vm, b, 0, v.len);
    buffer::view(vm, o.into()).expect("just made")
}
fn got_bytes(vm: &mut Vm, t: Value, got: Got) -> Res<()> {
    let o = t.as_object().expect("our own state");
    match got {
        Got::Chunk(v) => microtask(
            vm,
            |vm, c| {
                let t = state(vm, c);
                let v = c.arg(vm, 0);
                let x = of::<Tee>(vm, t);
                x.again = [false; 2];
                let (branches, canceled) = (x.branches, x.canceled);
                let chunk = buffer::view(vm, v).expect("a stream of bytes gives views");
                let second = if !canceled[0] && !canceled[1] {
                    copy_bytes(vm, chunk)
                } else {
                    chunk
                };
                for (i, chunk) in [chunk, second].into_iter().enumerate() {
                    if !canceled[i] {
                        let c = controller(vm, branches[i]);
                        bytes::enqueue(vm, c, chunk)?;
                    }
                }
                pull_more(vm, t)?;
                Ok(Value::UNDEFINED)
            },
            t,
            v,
        ),
        Got::Close(_) => {
            let x = of::<Tee>(vm, o);
            x.reading = false;
            let (branches, canceled, cancel) = (x.branches, x.canceled, x.cancel);
            for i in 0..2 {
                if !canceled[i] {
                    let c = controller(vm, branches[i]);
                    bytes::close(vm, c)?;
                }
            }
            for b in branches {
                let c = controller(vm, b);
                bytes::respond(vm, c, 0).or_else(|t| stop_only(&t))?;
            }
            if !canceled[0] || !canceled[1] {
                vm.resolve_promise(cancel, Value::UNDEFINED);
            }
        }
        Got::Error(_) => of::<Tee>(vm, o).reading = false,
    }
    Ok(())
}
fn stop_only(t: &Throw) -> Res<()> {
    if t.is_stopped() {
        return Err(*t);
    }
    Ok(())
}
/// The answer to a read into the buffer of branch `I`.
fn got_into<const I: usize>(vm: &mut Vm, t: Value, got: Got) -> Res<()> {
    let o = t.as_object().expect("our own state");
    match got {
        Got::Chunk(v) => microtask(
            vm,
            |vm, c| {
                let t = state(vm, c);
                let v = c.arg(vm, 0);
                let x = of::<Tee>(vm, t);
                x.again = [false; 2];
                let (branches, canceled) = (x.branches, x.canceled);
                let chunk = buffer::view(vm, v).expect("a stream of bytes gives views");
                let copy = (!canceled[1 - I]).then(|| copy_bytes(vm, chunk));
                if !canceled[I] {
                    let c = controller(vm, branches[I]);
                    bytes::respond_with(vm, c, chunk)?;
                }
                if let Some(copy) = copy {
                    let c = controller(vm, branches[1 - I]);
                    bytes::enqueue(vm, c, copy)?;
                }
                pull_more(vm, t)?;
                Ok(Value::UNDEFINED)
            },
            t,
            v,
        ),
        Got::Close(v) => {
            let x = of::<Tee>(vm, o);
            x.reading = false;
            let (branches, canceled, cancel) = (x.branches, x.canceled, x.cancel);
            for i in [I, 1 - I] {
                if !canceled[i] {
                    let c = controller(vm, branches[i]);
                    bytes::close(vm, c)?;
                }
            }
            if let Some(chunk) = buffer::view(vm, v) {
                if !canceled[I] {
                    let c = controller(vm, branches[I]);
                    bytes::respond_with(vm, c, chunk)?;
                }
                if !canceled[1 - I] {
                    let c = controller(vm, branches[1 - I]);
                    bytes::respond(vm, c, 0)?;
                }
            }
            if !canceled[0] || !canceled[1] {
                vm.resolve_promise(cancel, Value::UNDEFINED);
            }
        }
        Got::Error(_) => of::<Tee>(vm, o).reading = false,
    }
    Ok(())
}
