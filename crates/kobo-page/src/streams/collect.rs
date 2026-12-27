//! Reading a stream of bytes to its end.

use super::readable::{self, Got, Request};
use super::{buffer, hold, host_data, of};
use kobo_js::{Obj, Res, Value, Vm};

/// Is given all the bytes, or why there are none.
pub type Whole = fn(&mut Vm, Value, Result<Vec<u8>, Value>) -> Res<()>;

struct Collect {
    reader: Obj,
    bytes: Vec<u8>,
    then: Whole,
    state: Value,
    /// Whether a read is being made now, and whether it was answered within
    /// it: then the next one is made by the same loop, not one call deeper.
    reading: bool,
    more: bool,
}
host_data!(Collect, |s, m| {
    m.object(s.reader);
    m.value(s.state);
});

/// Takes the stream over and reads all of it.
pub fn read_all(vm: &mut Vm, stream: Obj, then: Whole, state: Value) -> Res<()> {
    let s = of::<readable::Readable>(vm, stream);
    if s.state == readable::State::Errored {
        let e = s.error;
        return then(vm, state, Err(e));
    }
    let reader = readable::acquire(vm, stream, false)?;
    let c = hold(
        vm,
        Collect {
            reader,
            bytes: Vec::new(),
            then,
            state,
            reading: false,
            more: false,
        },
    );
    read(vm, c)
}
fn read(vm: &mut Vm, o: Obj) -> Res<()> {
    loop {
        let c = of::<Collect>(vm, o);
        c.reading = true;
        c.more = false;
        let reader = c.reader;
        let mark = vm.mark();
        readable::read(vm, reader, Request::Native(got, o.into()))?;
        vm.release(mark);
        let c = of::<Collect>(vm, o);
        c.reading = false;
        if !c.more {
            return Ok(());
        }
    }
}
fn got(vm: &mut Vm, state: Value, got: Got) -> Res<()> {
    let o = state.as_object().expect("made above");
    let end = match got {
        Got::Chunk(v) => match buffer::view(vm, v) {
            Some(w) if w.kind == Some(kobo_js::data::ElemKind::U8) => {
                let mut part = buffer::slice(vm, w.buffer, w.offset, w.len);
                let c = of::<Collect>(vm, o);
                if c.bytes.is_empty() {
                    c.bytes = part;
                } else {
                    c.bytes.append(&mut part);
                }
                if c.reading {
                    c.more = true;
                    return Ok(());
                }
                return read(vm, o);
            }
            _ => {
                let kobo_js::Throw(e) = vm.type_error("The stream gave something else than bytes.");
                Err(e)
            }
        },
        Got::Close(_) => Ok(()),
        Got::Error(e) => Err(e),
    };
    let c = of::<Collect>(vm, o);
    let bytes = std::mem::take(&mut c.bytes);
    let (then, state) = (c.then, c.state);
    then(vm, state, end.map(|()| bytes))
}
