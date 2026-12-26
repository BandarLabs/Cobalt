//! Streams that are handed over in a message. The stream stays where it is
//! and is piped into the end of a channel; at the other end a new stream takes
//! its place, and the two tell each other of chunks and of room for more.

use super::readable::{self, Source, Start};
use super::transform::{self, Transform};
use super::writable::{self, Sink};
use super::{caught, hold, host_data, is_pending, of, pipe, rejected, resolved};
use crate::cloning::{Mover, Packed};
use crate::conv;
use crate::error::dom_error;
use crate::messaging;
use kobo_js::data::Kind;
use kobo_js::{Obj, Res, Throw, Value, Vm};
use std::rc::Rc;

/// The ends of channels that stand for streams.
enum Moved {
    Readable(Packed),
    Writable(Packed),
    Transform(Packed, Packed),
}
pub static MOVER: Mover = Mover {
    free: |vm, o| {
        let v = o.into();
        let (r, w) = if let Some(s) = readable::as_stream(vm, v) {
            (Some(s), None)
        } else if let Some(s) = writable::as_stream(vm, v) {
            (None, Some(s))
        } else {
            vm.host_data::<Transform>(v)?;
            let (r, w) = transform::sides(vm, o);
            (Some(r), Some(w))
        };
        let locked = r.is_some_and(|r| readable::is_locked(vm, r))
            || w.is_some_and(|w| writable::is_locked(vm, w));
        Some(!locked)
    },
    pack: |vm, o| {
        let v = o.into();
        let moved = if let Some(s) = readable::as_stream(vm, v) {
            Moved::Readable(send_readable(vm, s)?)
        } else if let Some(s) = writable::as_stream(vm, v) {
            Moved::Writable(send_writable(vm, s)?)
        } else {
            let (r, w) = transform::sides(vm, o);
            Moved::Transform(send_readable(vm, r)?, send_writable(vm, w)?)
        };
        Ok(Rc::new(moved))
    },
    unpack: |vm, p| {
        let Some(moved) = p.downcast_ref::<Moved>() else {
            return Ok(None);
        };
        let s = match moved {
            Moved::Readable(p) => {
                let port = messaging::unpack(vm, p)?;
                readable_end(vm, port)?
            }
            Moved::Writable(p) => {
                let port = messaging::unpack(vm, p)?;
                writable_end(vm, port)?
            }
            Moved::Transform(r, w) => {
                let port = messaging::unpack(vm, r)?;
                let r = readable_end(vm, port)?;
                let port = messaging::unpack(vm, w)?;
                let w = writable_end(vm, port)?;
                transform::of_sides(vm, r, w)
            }
        };
        Ok(Some(s.into()))
    },
};
fn send_readable(vm: &mut Vm, s: Obj) -> Res<Packed> {
    let [near, far] = messaging::new_pair(vm);
    vm.root(far.into());
    let w = writable_end(vm, near)?;
    let p = pipe::join(vm, s, w)?;
    super::mark_handled(vm, p);
    messaging::pack(vm, far)
}
fn send_writable(vm: &mut Vm, s: Obj) -> Res<Packed> {
    let [near, far] = messaging::new_pair(vm);
    vm.root(far.into());
    let r = readable_end(vm, near)?;
    let p = pipe::join(vm, r, s)?;
    super::mark_handled(vm, p);
    messaging::pack(vm, far)
}

/// One end: its port and its stream.
struct End {
    port: Obj,
    stream: Option<Obj>,
    /// Settles when the other side has room, for the end that is written to.
    room: Option<Obj>,
}
host_data!(End, |s, m| {
    m.object(s.port);
    s.stream.iter().for_each(|&o| m.object(o));
    s.room.iter().for_each(|&o| m.object(o));
});
fn end(vm: &mut Vm, port: Obj) -> Obj {
    vm.root(port.into());
    let end = End {
        port,
        stream: None,
        room: None,
    };
    hold(vm, end)
}
fn tell(vm: &mut Vm, end: Obj, kind: &str, v: Value) -> Res<()> {
    let port = of::<End>(vm, end).port;
    let m = vm.new_with(Obj::NONE, Kind::PLAIN);
    vm.root(m.into());
    let text = vm.new_str(kind);
    vm.def_value(m, "type", text, kobo_js::shape::attr::ALL);
    vm.def_value(m, "value", v, kobo_js::shape::attr::ALL);
    messaging::send_from(vm, port.into(), m.into(), &[])
}
/// The same, and the other side hears of it when the value cannot be copied.
fn tell_or_fail(vm: &mut Vm, end: Obj, kind: &str, v: Value) -> Res<Result<(), Value>> {
    let r = tell(vm, end, kind, v);
    let r = caught(r)?;
    if let Err(e) = r {
        vm.root(e);
        // When that cannot be copied either there is nothing left to say.
        let again = tell(vm, end, "error", e);
        let _ = caught(again)?;
    }
    Ok(r)
}
fn close(vm: &mut Vm, end: Obj) {
    let port = of::<End>(vm, end).port;
    messaging::disentangle(vm, port);
}
/// What a message says, or that it could not be read.
fn heard(vm: &mut Vm, m: Option<Value>) -> Res<Option<(String, Value)>> {
    let Some(m) = m else { return Ok(None) };
    let kind = conv::member(vm, m, "type")?.unwrap_or(Value::UNDEFINED);
    let kind = vm.to_text(kind)?;
    let v = conv::member(vm, m, "value")?.unwrap_or(Value::UNDEFINED);
    vm.root(v);
    Ok(Some((kind, v)))
}
fn unreadable(vm: &mut Vm) -> Value {
    let Throw(e) = dom_error(vm, "DataCloneError", "The chunk cannot be read here.");
    vm.root(e)
}

/// `SetUpCrossRealmTransformWritable`
fn writable_end(vm: &mut Vm, port: Obj) -> Res<Obj> {
    let end = end(vm, port);
    let room = vm.new_promise();
    of::<End>(vm, end).room = Some(room);
    messaging::receive(vm, port, writable_heard, end.into());
    let sink = Sink::Native {
        state: end.into(),
        write: |vm, end, chunk| {
            let end = end.as_object().expect("our own state");
            let room = match of::<End>(vm, end).room {
                Some(p) => p,
                None => {
                    let p = resolved(vm, Value::UNDEFINED);
                    of::<End>(vm, end).room = Some(p);
                    p
                }
            };
            let then = super::callback(vm, write, vec![end.into(), chunk]);
            let done = vm.new_promise();
            vm.root(done.into());
            vm.perform_then(room, then, Value::UNDEFINED, done.into());
            Ok(done)
        },
        close: |vm, end, _| {
            let end = end.as_object().expect("our own state");
            tell(vm, end, "close", Value::UNDEFINED)?;
            close(vm, end);
            Ok(resolved(vm, Value::UNDEFINED))
        },
        abort: |vm, end, reason| {
            let end = end.as_object().expect("our own state");
            let r = tell_or_fail(vm, end, "error", reason)?;
            close(vm, end);
            Ok(match r {
                Ok(()) => resolved(vm, Value::UNDEFINED),
                Err(e) => rejected(vm, e),
            })
        },
    };
    let s = writable::create(vm, sink, Start::None, 1.0, Value::UNDEFINED)?;
    of::<End>(vm, end).stream = Some(s);
    Ok(s)
}
fn write(vm: &mut Vm, c: &kobo_js::Call) -> Res<Value> {
    let end = vm.captured(c, 0).as_object().expect("our own state");
    let chunk = vm.captured(c, 1);
    let room = vm.new_promise();
    of::<End>(vm, end).room = Some(room);
    match tell_or_fail(vm, end, "chunk", chunk)? {
        Ok(()) => Ok(Value::UNDEFINED),
        Err(e) => {
            close(vm, end);
            Err(Throw(e))
        }
    }
}
fn writable_heard(vm: &mut Vm, end: Value, m: Option<Value>) -> Res<()> {
    let end = end.as_object().expect("our own state");
    let e = match heard(vm, m)? {
        Some((kind, _)) if kind == "pull" => None,
        Some((kind, v)) if kind == "error" => Some(v),
        Some(_) => return Ok(()),
        None => {
            let e = unreadable(vm);
            let _ = tell_or_fail(vm, end, "error", e)?;
            close(vm, end);
            Some(e)
        }
    };
    let x = of::<End>(vm, end);
    let (stream, room) = (x.stream, x.room);
    if let (Some(e), Some(s)) = (e, stream) {
        writable::fail(vm, s, e)?;
    }
    if let Some(p) = room.filter(|&p| is_pending(vm, p)) {
        of::<End>(vm, end).room = None;
        vm.resolve_promise(p, Value::UNDEFINED);
    }
    Ok(())
}

/// `SetUpCrossRealmTransformReadable`
fn readable_end(vm: &mut Vm, port: Obj) -> Res<Obj> {
    let end = end(vm, port);
    messaging::receive(vm, port, readable_heard, end.into());
    let source = Source::Native {
        state: end.into(),
        pull: Some(|vm, end, _| {
            let end = end.as_object().expect("our own state");
            tell(vm, end, "pull", Value::UNDEFINED)?;
            Ok(resolved(vm, Value::UNDEFINED))
        }),
        cancel: Some(|vm, end, reason| {
            let end = end.as_object().expect("our own state");
            let r = tell_or_fail(vm, end, "error", reason)?;
            close(vm, end);
            Ok(match r {
                Ok(()) => resolved(vm, Value::UNDEFINED),
                Err(e) => rejected(vm, e),
            })
        }),
    };
    let s = readable::create(vm, source, Start::None, 0.0, Value::UNDEFINED)?;
    of::<End>(vm, end).stream = Some(s);
    Ok(s)
}
fn readable_heard(vm: &mut Vm, end: Value, m: Option<Value>) -> Res<()> {
    let end = end.as_object().expect("our own state");
    let Some(s) = of::<End>(vm, end).stream else {
        return Ok(());
    };
    let c = of::<readable::Readable>(vm, s).controller;
    let c = c.expect("set when it was made");
    match heard(vm, m)? {
        Some((kind, v)) => match &*kind {
            "chunk" => readable::enqueue(vm, c, v),
            "close" => {
                close(vm, end);
                readable::close(vm, c)
            }
            "error" => {
                close(vm, end);
                readable::error(vm, c, v)
            }
            _ => Ok(()),
        },
        None => {
            let e = unreadable(vm);
            let _ = tell_or_fail(vm, end, "error", e)?;
            close(vm, end);
            readable::error(vm, c, e)
        }
    }
}
