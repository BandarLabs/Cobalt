//! `AudioBuffer`: sound that a script can read and write.
//!
//! What a node plays must not change while it plays. So a node gets the samples
//! for itself, and the arrays that a script has of them are no longer those of
//! the buffer; it gives new ones when it is asked again.

use super::block::MOST_CHANNELS;
use super::source::Sound;
use super::{dom_error, not_supported};
use crate::conv;
use crate::idl::{construct, illegal_this, need, new_object, op, ro, Interface, INTERFACE};
use crate::streams::host_data;
use kobo_js::data::{ElemKind, Kind, TypedData};
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::rc::Rc;

/// The rates that sound may have.
pub(super) const RATES: std::ops::RangeInclusive<f64> = 3000.0..=768_000.0;

enum Channel {
    /// Nobody has written anything.
    Silent,
    Shared(Rc<[f32]>),
    /// An array that a script has.
    Script(Obj),
}
struct Buffer {
    rate: f64,
    len: usize,
    channels: Vec<Channel>,
}
host_data!(
    Buffer,
    |b, m| {
        for c in &b.channels {
            if let Channel::Script(o) = c {
                m.object(*o);
            }
        }
    },
    |b| {
        let shared = |c: &&Channel| matches!(c, Channel::Shared(_));
        b.channels.iter().filter(shared).count() * b.len * 4 + 64
    }
);

pub(super) static BUFFER: Interface = Interface {
    name: "AudioBuffer",
    make: Some((1, make)),
    attrs: &[
        ro("sampleRate", |vm, c| {
            this(vm, c).map(|b| Value::num(b.rate))
        }),
        ro("length", |vm, c| {
            this(vm, c).map(|b| Value::num(b.len as f64))
        }),
        ro("duration", |vm, c| {
            this(vm, c).map(|b| Value::num(b.len as f64 / b.rate))
        }),
        ro("numberOfChannels", |vm, c| {
            this(vm, c).map(|b| Value::num(b.channels.len() as f64))
        }),
    ],
    methods: &[
        op("getChannelData", 1, |vm, c| {
            need(vm, c, 1)?;
            this(vm, c)?;
            let i = c.arg(vm, 0);
            let i = channel(vm, c, i)?;
            array(vm, c.this, i).map(Value::from)
        }),
        op("copyFromChannel", 2, |vm, c| copy(vm, c, false)),
        op("copyToChannel", 2, |vm, c| copy(vm, c, true)),
    ],
    ..INTERFACE
};
pub(super) static ALL: &[&Interface] = &[&BUFFER];

fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Buffer> {
    if vm.host_data::<Buffer>(c.this).is_none() {
        illegal_this(vm)?;
    }
    Ok(vm.host_data_mut(c.this).expect("looked for just now"))
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let options = c.arg(vm, 0);
    let len = conv::member(vm, options, "length")?;
    let count = conv::member(vm, options, "numberOfChannels")?;
    let rate = conv::member(vm, options, "sampleRate")?;
    let (Some(len), Some(rate)) = (len, rate) else {
        return Err(vm.type_error("The options need a 'length' and a 'sampleRate'."));
    };
    let len = conv::unsigned_long(vm, len)?;
    let count = match count {
        Some(n) => conv::unsigned_long(vm, n)?,
        None => 1,
    };
    let rate = conv::float(vm, rate)?;
    let b = empty(vm, count, len, rate)?;
    construct(vm, c, &BUFFER, b)
}
fn empty(vm: &mut Vm, count: u32, len: u32, rate: f64) -> Res<Buffer> {
    let count = count as usize;
    if !(1..=MOST_CHANNELS).contains(&count) || len == 0 || !RATES.contains(&rate) {
        let why = "No sound has so many channels, such a length or such a rate.";
        return Err(not_supported(vm, why));
    }
    Ok(Buffer {
        rate,
        len: len as usize,
        channels: (0..count).map(|_| Channel::Silent).collect(),
    })
}
/// `createBuffer`
pub(super) fn create(vm: &mut Vm, count: u32, len: u32, rate: f64) -> Res<Value> {
    let b = empty(vm, count, len, rate)?;
    Ok(new_object(vm, &BUFFER, b).into())
}
/// A buffer of what was made or read.
pub(super) fn of(vm: &mut Vm, rate: f64, len: usize, channels: Vec<Rc<[f32]>>) -> Obj {
    let b = Buffer {
        rate,
        len,
        channels: channels.into_iter().map(Channel::Shared).collect(),
    };
    new_object(vm, &BUFFER, b)
}
fn channel(vm: &mut Vm, c: &Call, i: Value) -> Res<usize> {
    let i = conv::unsigned_long(vm, i)? as usize;
    if i >= this(vm, c)?.channels.len() {
        return Err(dom_error(vm, "IndexSizeError", "There is no such channel."));
    }
    Ok(i)
}
/// The samples of an array, unless it has another kind of elements.
pub(super) fn floats(vm: &Vm, o: Obj) -> Option<impl Iterator<Item = f32> + '_> {
    let t = vm.typed_data(o)?;
    (t.kind == ElemKind::F32).then_some(())?;
    let four = |b: &[u8]| f32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
    Some(vm.buffer_bytes(o)?.chunks_exact(4).map(four))
}
/// Writes to the beginning of an array.
pub(super) fn write(vm: &mut Vm, o: Obj, samples: &[f32]) {
    let bytes: Vec<u8> = samples.iter().flat_map(|v| v.to_ne_bytes()).collect();
    vm.write_bytes(o, &bytes);
}
/// Writes to the middle of an array that has room for it.
fn write_at(vm: &mut Vm, o: Obj, from: usize, samples: &[f32]) {
    let Some(t) = vm.typed_data(o) else { return };
    if vm.typed_len(o).unwrap_or(0) < from + samples.len() {
        return;
    }
    let part = TypedData {
        offset: t.offset + from * 4,
        len: Some(samples.len()),
        ..t
    };
    let part = vm.new_with(Obj::NONE, Kind::Typed(Box::new(part)));
    write(vm, part, samples);
}
/// A new array with these samples.
pub(super) fn new_array(vm: &mut Vm, samples: &[f32]) -> Res<Obj> {
    let a = vm.new_typed(ElemKind::F32, samples.len())?;
    vm.root(a.into());
    write(vm, a, samples);
    Ok(a)
}
/// An argument that has to be a `Float32Array`.
pub(super) fn float_array(vm: &mut Vm, v: Value) -> Res<Obj> {
    let o = v.as_object();
    let is_one = |o: &Obj| vm.typed_data(*o).is_some_and(|t| t.kind == ElemKind::F32);
    match o.filter(is_one) {
        Some(o) => Ok(o),
        None => Err(vm.type_error("The provided value is not a Float32Array.")),
    }
}
fn array(vm: &mut Vm, buffer: Value, i: usize) -> Res<Obj> {
    let Some(b) = vm.host_data::<Buffer>(buffer) else {
        return illegal_this(vm);
    };
    let (len, old) = (b.len, &b.channels[i]);
    let a = match old {
        Channel::Script(o) => return Ok(*o),
        Channel::Silent => {
            let a = vm.new_typed(ElemKind::F32, len)?;
            vm.root(a.into());
            a
        }
        Channel::Shared(s) => {
            let s = s.clone();
            new_array(vm, &s)?
        }
    };
    if let Some(b) = vm.host_data_mut::<Buffer>(buffer) {
        b.channels[i] = Channel::Script(a);
    }
    Ok(a)
}
fn copy(vm: &mut Vm, c: &Call, to_buffer: bool) -> Res<Value> {
    need(vm, c, 2)?;
    this(vm, c)?;
    let (a, i, from) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let a = float_array(vm, a)?;
    let i = conv::unsigned_long(vm, i)?;
    let from = conv::unsigned_long(vm, from)? as usize;
    let i = channel(vm, c, Value::from_u32(i))?;
    let has = vm.typed_len(a).unwrap_or(0);
    let b = this(vm, c)?;
    let (own_len, old) = (b.len, &b.channels[i]);
    let n = own_len.saturating_sub(from).min(has);
    if n == 0 {
        return Ok(Value::UNDEFINED);
    }
    if to_buffer {
        let new: Vec<f32> = floats(vm, a).into_iter().flatten().take(n).collect();
        let own = array(vm, c.this, i)?;
        write_at(vm, own, from, &new);
        return Ok(Value::UNDEFINED);
    }
    let part: Vec<f32> = match old {
        Channel::Silent => vec![0.0; n],
        Channel::Shared(s) => s.iter().skip(from).take(n).copied().collect(),
        Channel::Script(o) => {
            let o = *o;
            let all = floats(vm, o).into_iter().flatten();
            all.skip(from).take(n).collect()
        }
    };
    write(vm, a, &part);
    Ok(Value::UNDEFINED)
}

pub(super) fn is_one(vm: &Vm, v: Value) -> bool {
    vm.host_data::<Buffer>(v).is_some()
}
/// How many channels, how many frames and at which rate.
pub(super) fn shape(vm: &Vm, v: Value) -> Option<(usize, usize, f64)> {
    let b = vm.host_data::<Buffer>(v)?;
    Some((b.channels.len(), b.len, b.rate))
}
/// Takes what is in a buffer now for a node.
pub(super) fn acquire(vm: &mut Vm, v: Value) -> Res<Option<Rc<Sound>>> {
    let Some(b) = vm.host_data::<Buffer>(v) else {
        return Ok(None);
    };
    let (rate, len) = (b.rate, b.len);
    let arrays = b
        .channels
        .iter()
        .filter(|c| !matches!(c, Channel::Shared(_)));
    let arrays = arrays.count();
    super::copies(vm, arrays.saturating_mul(len).saturating_mul(4))?;
    let Some(b) = vm.host_data::<Buffer>(v) else {
        return Ok(None);
    };
    let silent: Option<Rc<[f32]>> = b
        .channels
        .iter()
        .any(|c| matches!(c, Channel::Silent))
        .then(|| vec![0.0; len].into());
    let mut is_whole = true;
    let all: Vec<Rc<[f32]>> = b
        .channels
        .iter()
        .map(|c| match c {
            Channel::Silent => silent.clone().unwrap_or_default(),
            Channel::Shared(s) => s.clone(),
            Channel::Script(o) => {
                let all: Rc<[f32]> = floats(vm, *o).into_iter().flatten().collect();
                is_whole &= all.len() == len;
                all
            }
        })
        .collect();
    if !is_whole {
        // The page has given an array of it to somebody else, and with that
        // nothing is left of the sound.
        let nothing = vec![Rc::from([]); all.len()];
        return Ok(Some(Rc::new(Sound {
            rate,
            channels: nothing,
        })));
    }
    if let Some(b) = vm.host_data_mut::<Buffer>(v) {
        b.channels = all.iter().cloned().map(Channel::Shared).collect();
    }
    Ok(Some(Rc::new(Sound {
        rate,
        channels: all,
    })))
}
