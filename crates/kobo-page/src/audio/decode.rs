//! `decodeAudioData`: files of sound.
//!
//! Files that hold sound sample by sample are read here. For all others the
//! program around the page may know somebody, as it does for pictures.

use super::block::MOST_CHANNELS;
use super::source::Sound;
use super::{audio, bad_state, buffer, ctx, resample, wav};
use crate::conv;
use crate::error::exception;
use crate::idl::need;
use crate::page::page;
use crate::task;
use kobo_js::builtins::typed::detach_buffer;
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Value, Vm};

/// What was read of a file.
#[derive(Clone, Debug, Default)]
pub struct Decoded {
    pub rate: f64,
    /// The samples of each channel, all as many.
    pub channels: Vec<Vec<f32>>,
}
/// Reads files of sound of the kinds that the engine does not know itself. It is
/// asked on the page's thread. The files are whatever a page got from anywhere.
pub trait Decoder {
    /// `None` when it is no sound that it knows. `most` is how many samples,
    /// of all channels together, there is memory for: it gives up on more.
    fn decode(&mut self, file: &[u8], most: usize) -> Option<Decoded>;
}
pub(crate) fn set_decoder(vm: &mut Vm, d: Box<dyn Decoder>) {
    audio(vm).decoder = Some(d);
}

pub(super) fn start(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (id, context) = super::context::known(vm, c)?;
    need(vm, c, 1)?;
    let (file, done, failed) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let known = file.as_object().filter(|o| match &vm.heap.obj(*o).kind {
        Kind::Buffer(b) => !b.shared,
        _ => false,
    });
    let Some(file) = known else {
        return Err(vm.type_error("The data is no ArrayBuffer."));
    };
    for f in [done, failed] {
        if !f.is_nullish() {
            conv::callback(vm, f)?;
        }
    }
    let r = ctx(vm, id)?.realm;
    if !crate::frame::is_live(page(vm), r) {
        return Err(bad_state(vm, "The window is shown no more."));
    }
    let is_gone = match &vm.heap.obj(file).kind {
        Kind::Buffer(b) => b.detached || b.immutable,
        _ => true,
    };
    let p = vm.new_promise();
    vm.root(p.into());
    if is_gone {
        let e = exception(vm, "DataCloneError", "The data belongs to somebody else.");
        vm.reject_promise(p, e);
        if !failed.is_nullish() {
            let state = vm.new_array(vec![failed, e]);
            task::queue(vm, tell, state.into());
        }
        return Ok(p.into());
    }
    // The page must not change it while it is read.
    let bytes = vm
        .buffer_bytes(file)
        .map(<[u8]>::to_vec)
        .unwrap_or_default();
    detach_buffer(vm, file);
    let own = vm.new_buffer(bytes);
    vm.root(own.into());
    let state = vec![context.into(), p.into(), own.into(), done, failed];
    let state = vm.new_array(state);
    task::queue_in(vm, r, read, state.into());
    Ok(p.into())
}
fn tell(vm: &mut Vm, state: Value) -> Res<()> {
    let all = vm.collect(state)?;
    match &all[..] {
        [f, v] => task::call_back(vm, *f, &[*v]),
        _ => Ok(()),
    }
}
fn read(vm: &mut Vm, state: Value) -> Res<()> {
    let all = vm.collect(state)?;
    let &[context, p, file, done, failed] = &all[..] else {
        return Ok(());
    };
    let (Some(p), Some(file)) = (p.as_object(), file.as_object()) else {
        return Ok(());
    };
    let id = super::context::id_of(vm, context)?;
    let rate = ctx(vm, id)?.rate;
    let (v, f) = match sound(vm, file, rate)? {
        Some(s) => {
            let b = buffer::of(vm, rate, s.len(), s.channels).into();
            vm.resolve_promise(p, b);
            (b, done)
        }
        None => {
            let why = "The data is no sound that can be read.";
            let e = exception(vm, "EncodingError", why);
            vm.reject_promise(p, e);
            (e, failed)
        }
    };
    if f.is_nullish() {
        return Ok(());
    }
    vm.root(v);
    task::call_back(vm, f, &[v])
}
/// Reads a file and gives it the rate of the context.
fn sound(vm: &mut Vm, file: Obj, rate: f64) -> Res<Option<Sound>> {
    // Every byte gives a sample at the most, and both have to be there at once.
    let size = vm.buffer_bytes(file).map_or(0, <[u8]>::len);
    let own = {
        let bytes = vm.buffer_bytes(file).unwrap_or(&[]);
        match bytes.get(..4) == Some(b"RIFF") {
            true => {
                vm.reserve(size.saturating_mul(4))?;
                wav::read(vm.buffer_bytes(file).unwrap_or(&[]))
            }
            false => None,
        }
    };
    let found = match own {
        Some(s) => Some(s),
        None => {
            let Some(mut d) = audio(vm).decoder.take() else {
                return Ok(None);
            };
            let most = vm.heap_left() / 4;
            let bytes = vm.buffer_bytes(file).unwrap_or(&[]);
            let found = d.decode(bytes, most);
            audio(vm).decoder.get_or_insert(d);
            found.and_then(known)
        }
    };
    let Some(s) = found.filter(|s| s.len() > 0) else {
        return Ok(None);
    };
    let frames = resample::frames(&s, rate);
    if frames > f64::from(u32::MAX) {
        return Ok(None);
    }
    let need = frames as usize;
    vm.reserve(need.saturating_mul(s.channels.len()).saturating_mul(4))?;
    if s.rate != rate {
        vm.tick_by(need)?;
    }
    Ok(Some(resample::whole(s, rate)))
}
/// Takes what somebody else has read, if it can be a sound.
fn known(d: Decoded) -> Option<Sound> {
    let len = d.channels.first()?.len();
    let fits = d.channels.len() <= MOST_CHANNELS
        && d.channels.iter().all(|c| c.len() == len)
        && d.rate.is_finite()
        && d.rate >= 1.0;
    fits.then(|| Sound {
        rate: d.rate,
        channels: d.channels.into_iter().map(Into::into).collect(),
    })
}
