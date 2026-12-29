//! `AudioNode` and the kinds of it.

use super::analyse::{self, Analyser};
use super::block::Fit;
use super::buffer;
use super::compress::Compressor;
use super::convolve::Convolver;
use super::delay::{self, Delay};
use super::filter::{self, Biquad, Iir, Pass};
use super::graph::{self, Kind, Mode, Node, Pieces, Place, To};
use super::knob::{self, Knob};
use super::pan::{Fades, Panner};
use super::param::{Param, Spec};
use super::shape::Shaper;
use super::stream;
use super::wave::{self, Shape, Tone, Wave};
use super::{audio, bad_state, dom_error, frame_of, graph_of, not_supported, word, word_member};
use crate::conv;
use crate::event::EVENT_TARGET;
use crate::handler::on;
use crate::idl::{
    construct, illegal_this, need, new_object, op, ro, rw, Attr, Interface, INTERFACE,
};
use crate::streams::host_data;
use kobo_js::data::ElemKind;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub(super) enum Tag {
    Destination,
    Gain,
    Splitter,
    Merger,
    StereoPan,
    Panner,
    Constant,
    Tone,
    Buffer,
    Biquad,
    Iir,
    Delay,
    Convolver,
    Compressor,
    Shaper,
    Analyser,
    Script,
    Element,
    StreamOut,
    Stream,
    Track,
    Worklet,
}
/// What the object of a node has.
pub(super) struct Unit {
    pub ctx: u32,
    pub id: u32,
    pub tag: Tag,
    pub context: Obj,
    /// Its parameters, once a script has asked for them.
    knobs: Vec<Obj>,
    /// Its buffer, its curve or its shape, or the parameters of a worklet's.
    pub kept: Value,
    /// The port of a worklet's.
    pub port: Value,
}
host_data!(Unit, |u, m| {
    m.object(u.context);
    for o in u.knobs.iter().filter(|o| **o != Obj::NONE) {
        m.object(*o);
    }
    m.value(u.kept);
    m.value(u.port);
});
/// The same without what it holds.
#[derive(Clone, Copy)]
pub(super) struct Ref {
    pub ctx: u32,
    pub id: u32,
    pub tag: Tag,
    pub context: Obj,
    pub object: Obj,
}
pub(super) fn known(vm: &Vm, v: Value) -> Option<Ref> {
    let u = vm.host_data::<Unit>(v)?;
    Some(Ref {
        ctx: u.ctx,
        id: u.id,
        tag: u.tag,
        context: u.context,
        object: v.as_object()?,
    })
}
fn any(vm: &mut Vm, c: &Call) -> Res<Ref> {
    match known(vm, c.this) {
        Some(u) => Ok(u),
        None => illegal_this(vm),
    }
}
pub(super) fn this(vm: &mut Vm, c: &Call, tag: Tag) -> Res<Ref> {
    let u = any(vm, c)?;
    if u.tag == tag {
        return Ok(u);
    }
    illegal_this(vm)
}
pub(super) fn unit(vm: &mut Vm, o: Obj) -> &mut Unit {
    crate::streams::of(vm, o)
}
fn node<'a>(vm: &'a mut Vm, u: &Ref) -> Res<&'a mut Node> {
    if graph_of(vm, u.ctx)?.node(u.id).is_none() {
        return Err(bad_state(vm, "The node is gone."));
    }
    let n = graph_of(vm, u.ctx)?.node_mut(u.id);
    Ok(n.expect("looked for just now"))
}
/// Does something with what a node of a kind keeps.
macro_rules! of {
    ($vm:ident, $c:ident, $tag:expr, $kind:pat => $do:expr) => {{
        let u = this($vm, $c, $tag)?;
        let done = match &mut node($vm, &u)?.kind {
            $kind => Some($do),
            _ => None,
        };
        match done {
            Some(v) => Ok(v),
            None => illegal_this($vm),
        }
    }};
}

// ---- What all have ----

const MODES: [&str; 3] = ["max", "clamped-max", "explicit"];
const FITS: [&str; 2] = ["speakers", "discrete"];
fn mode(i: usize) -> Mode {
    [Mode::Max, Mode::Clamped, Mode::Explicit][i]
}
fn fit(i: usize) -> Fit {
    [Fit::Speakers, Fit::Discrete][i]
}

pub(super) static NODE: Interface = Interface {
    name: "AudioNode",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("context", |vm, c| Ok(any(vm, c)?.context.into())),
        ro("numberOfInputs", |vm, c| {
            let u = any(vm, c)?;
            Ok(Value::num(node(vm, &u)?.inputs.len() as f64))
        }),
        ro("numberOfOutputs", |vm, c| {
            let u = any(vm, c)?;
            Ok(Value::num(node(vm, &u)?.outs.len() as f64))
        }),
        rw(
            "channelCount",
            |vm, c| {
                let u = any(vm, c)?;
                Ok(Value::num(node(vm, &u)?.count as f64))
            },
            |vm, c| {
                let u = any(vm, c)?;
                let n = c.arg(vm, 0);
                let n = conv::unsigned_long(vm, n)?;
                set_channels(vm, &u, Some(n), None, None)
            },
        ),
        rw(
            "channelCountMode",
            |vm, c| {
                let u = any(vm, c)?;
                let i = node(vm, &u)?.mode as usize;
                Ok(vm.new_str(MODES[i]))
            },
            |vm, c| {
                let u = any(vm, c)?;
                let v = c.arg(vm, 0);
                match word(vm, v, &MODES)? {
                    Some(i) => set_channels(vm, &u, None, Some(mode(i)), None),
                    None => Ok(Value::UNDEFINED),
                }
            },
        ),
        rw(
            "channelInterpretation",
            |vm, c| {
                let u = any(vm, c)?;
                let i = usize::from(node(vm, &u)?.fit == Fit::Discrete);
                Ok(vm.new_str(FITS[i]))
            },
            |vm, c| {
                let u = any(vm, c)?;
                let v = c.arg(vm, 0);
                match word(vm, v, &FITS)? {
                    Some(i) => set_channels(vm, &u, None, None, Some(fit(i))),
                    None => Ok(Value::UNDEFINED),
                }
            },
        ),
    ],
    methods: &[op("connect", 1, connect), op("disconnect", 0, disconnect)],
    ..INTERFACE
};
/// Changes how many channels the inputs of a node have and how sound gets into
/// them, if a node of its kind allows it.
fn set_channels(
    vm: &mut Vm,
    u: &Ref,
    count: Option<u32>,
    new_mode: Option<Mode>,
    new_fit: Option<Fit>,
) -> Res<Value> {
    let is_offline = super::ctx(vm, u.ctx)?.offline.is_some();
    let most = super::play::channels(vm);
    let n = node(vm, u)?;
    let outs = n.outs.len();
    if let Some(m) = new_mode {
        let why = match u.tag {
            Tag::Merger if m != Mode::Explicit => Some("InvalidStateError"),
            Tag::Splitter if m != Mode::Explicit => Some("InvalidStateError"),
            Tag::Destination if is_offline && m != Mode::Explicit => Some("InvalidStateError"),
            Tag::Script if m != Mode::Explicit => Some("NotSupportedError"),
            Tag::Convolver | Tag::Compressor | Tag::Panner | Tag::StereoPan if m == Mode::Max => {
                Some("NotSupportedError")
            }
            _ => None,
        };
        if let Some(why) = why {
            return Err(dom_error(vm, why, "This node cannot count channels so."));
        }
    }
    if let Some(count) = count {
        let known = graph::channels(count);
        let why = match (u.tag, known) {
            (Tag::Destination, _) if is_offline => {
                (known != Some(node(vm, u)?.count)).then_some("InvalidStateError")
            }
            (Tag::Destination, Some(n)) if n > most => Some("IndexSizeError"),
            (Tag::Destination, None) if count > 0 => Some("IndexSizeError"),
            (_, None) => Some("NotSupportedError"),
            (Tag::Merger, Some(n)) if n != 1 => Some("InvalidStateError"),
            (Tag::Splitter, Some(n)) if n != outs => Some("InvalidStateError"),
            (Tag::Script, Some(n)) if n != node(vm, u)?.count => Some("NotSupportedError"),
            (Tag::Convolver | Tag::Compressor | Tag::Panner | Tag::StereoPan, Some(3..)) => {
                Some("NotSupportedError")
            }
            _ => None,
        };
        if let Some(why) = why {
            let what = "This node cannot have so many channels.";
            return Err(dom_error(vm, why, what));
        }
        node(vm, u)?.count = count as usize;
    }
    if new_fit == Some(Fit::Speakers) && u.tag == Tag::Splitter {
        let why = "This node takes channels for what they are.";
        return Err(bad_state(vm, why));
    }
    let n = node(vm, u)?;
    n.mode = new_mode.unwrap_or(n.mode);
    n.fit = new_fit.unwrap_or(n.fit);
    Ok(Value::UNDEFINED)
}
fn no_such_end(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(vm, "IndexSizeError", "There is no such output or input.")
}
/// The output that an argument says.
fn output(vm: &mut Vm, u: &Ref, v: Value) -> Res<u16> {
    let i = conv::unsigned_long(vm, v)?;
    if i as usize >= node(vm, u)?.outs.len() {
        return Err(no_such_end(vm));
    }
    Ok(i as u16)
}
fn input(vm: &mut Vm, u: &Ref, v: Value) -> Res<u16> {
    let i = conv::unsigned_long(vm, v)?;
    if i as usize >= node(vm, u)?.inputs.len() {
        return Err(no_such_end(vm));
    }
    Ok(i as u16)
}
fn connect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let from = any(vm, c)?;
    need(vm, c, 1)?;
    let (to, out, inp) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let (ctx, node, place, gives) = if let Some(u) = known(vm, to) {
        if u.ctx != from.ctx {
            return Err(strange(vm));
        }
        let place = Place::Input(input(vm, &u, inp)?);
        (u.ctx, u.id, place, to)
    } else if let Some(k) = knob::known(vm, to) {
        let place = Place::Param(k.index as u16);
        (k.ctx, k.node, place, Value::UNDEFINED)
    } else {
        return Err(vm.type_error("The sound can only go to an AudioNode or an AudioParam."));
    };
    if ctx != from.ctx {
        return Err(strange(vm));
    }
    let out = output(vm, &from, out)?;
    if !graph_of(vm, ctx)?.link(from.id, To { out, node, place }) {
        return Err(vm.range_error("There are too many connections."));
    }
    Ok(gives)
}
fn strange(vm: &mut Vm) -> kobo_js::Throw {
    let why = "The two are of different contexts.";
    dom_error(vm, "InvalidAccessError", why)
}
fn disconnect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let from = any(vm, c)?;
    let (first, second, third) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    if c.argc == 0 {
        graph_of(vm, from.ctx)?.unlink(from.id, |_| true);
        return Ok(Value::UNDEFINED);
    }
    let (ctx, node, place) = if let Some(u) = known(vm, first) {
        let place = match c.argc {
            0..=2 => None,
            _ => Some(Place::Input(input(vm, &u, third)?)),
        };
        (u.ctx, u.id, place)
    } else if let Some(k) = knob::known(vm, first) {
        (k.ctx, k.node, Some(Place::Param(k.index as u16)))
    } else if first.as_object().is_some() && c.argc > 1 {
        return Err(vm.type_error("The sound goes to an AudioNode or an AudioParam."));
    } else {
        let out = output(vm, &from, first)?;
        graph_of(vm, from.ctx)?.unlink(from.id, |t| t.out == out);
        return Ok(Value::UNDEFINED);
    };
    let out = match c.argc {
        1 => None,
        _ => Some(output(vm, &from, second)?),
    };
    let is_one = |t: &To| {
        let same_place = match place {
            Some(p) => t.place == p,
            None => matches!(t.place, Place::Input(_)),
        };
        t.node == node && same_place && out.is_none_or(|o| o == t.out)
    };
    let gone = match ctx == from.ctx {
        true => graph_of(vm, ctx)?.unlink(from.id, is_one),
        false => 0,
    };
    if gone == 0 {
        let why = "The two are not connected.";
        return Err(dom_error(vm, "InvalidAccessError", why));
    }
    Ok(Value::UNDEFINED)
}

// ---- Making one ----

const FULL: Spec = Spec {
    name: "",
    default: 0.0,
    min: f32::MIN,
    max: f32::MAX,
    fine: true,
    fixed: false,
};
const fn full(name: &'static str, default: f32) -> Spec {
    Spec {
        name,
        default,
        ..FULL
    }
}
const fn within(name: &'static str, default: f32, min: f32, max: f32) -> Spec {
    Spec {
        name,
        default,
        min,
        max,
        ..FULL
    }
}
/// One that is looked at once for each block.
const fn coarse(s: Spec) -> Spec {
    Spec {
        fine: false,
        fixed: true,
        ..s
    }
}
/// The largest detune, in cents, that is a number after all.
const CENTS: f32 = 153_600.0;
pub(super) const LISTENS: [Spec; 9] = [
    full("positionX", 0.0),
    full("positionY", 0.0),
    full("positionZ", 0.0),
    full("forwardX", 0.0),
    full("forwardY", 0.0),
    full("forwardZ", -1.0),
    full("upX", 0.0),
    full("upY", 1.0),
    full("upZ", 0.0),
];
fn specs(tag: Tag, rate: f64, longest: f64) -> Vec<Spec> {
    let nyquist = (rate / 2.0) as f32;
    let detune = within("detune", 0.0, -CENTS, CENTS);
    match tag {
        Tag::Gain => vec![full("gain", 1.0)],
        Tag::StereoPan => vec![within("pan", 0.0, -1.0, 1.0)],
        Tag::Constant => vec![full("offset", 1.0)],
        Tag::Panner => vec![
            full("positionX", 0.0),
            full("positionY", 0.0),
            full("positionZ", 0.0),
            full("orientationX", 1.0),
            full("orientationY", 0.0),
            full("orientationZ", 0.0),
        ],
        Tag::Tone => vec![within("frequency", 440.0, -nyquist, nyquist), detune],
        Tag::Buffer => vec![
            coarse(full("playbackRate", 1.0)),
            coarse(full("detune", 0.0)),
        ],
        Tag::Biquad => vec![
            within("frequency", 350.0, 0.0, nyquist),
            detune,
            full("Q", 1.0),
            within("gain", 0.0, f32::MIN, 40.0 * f32::MAX.log10()),
        ],
        Tag::Delay => vec![within("delayTime", 0.0, 0.0, longest as f32)],
        Tag::Compressor => vec![
            coarse(within("threshold", -24.0, -100.0, 0.0)),
            coarse(within("knee", 30.0, 0.0, 40.0)),
            coarse(within("ratio", 12.0, 1.0, 20.0)),
            coarse(within("attack", 0.003, 0.0, 1.0)),
            coarse(within("release", 0.25, 0.0, 1.0)),
        ],
        _ => Vec::new(),
    }
}
/// How the inputs of a new node take their sound.
#[derive(Clone, Copy)]
struct Channels {
    count: Option<u32>,
    mode: Option<Mode>,
    fit: Option<Fit>,
}
/// All that is needed for a new node.
pub(super) struct New {
    pub tag: Tag,
    pub kind: Kind,
    pub ins: usize,
    pub outs: usize,
    pub specs: Vec<Spec>,
    /// What the parameters are set to at once.
    pub values: Vec<Option<f32>>,
    pub kept: Value,
    channels: Channels,
}
impl New {
    /// With what every dictionary of a node may say.
    pub fn read(vm: &mut Vm, tag: Tag, options: Value) -> Res<New> {
        let count = conv::member(vm, options, "channelCount")?;
        let channels = Channels {
            count: count.map(|n| conv::unsigned_long(vm, n)).transpose()?,
            mode: word_member(vm, options, "channelCountMode", &MODES)?.map(mode),
            fit: word_member(vm, options, "channelInterpretation", &FITS)?.map(fit),
        };
        let is_source = matches!(
            tag,
            Tag::Constant | Tag::Tone | Tag::Buffer | Tag::Element | Tag::Stream | Tag::Track
        );
        Ok(New {
            tag,
            kind: Kind::Mute,
            ins: usize::from(!is_source),
            outs: usize::from(tag != Tag::StreamOut),
            specs: Vec::new(),
            values: Vec::new(),
            kept: Value::NULL,
            channels,
        })
    }
}
/// Puts a node into the graph of a context. `c` is there when a script makes
/// it with `new`.
pub(super) fn place(vm: &mut Vm, context: Obj, new: New, c: Option<&Call>) -> Res<Obj> {
    let id = super::context::id_of(vm, context.into())?;
    vm.root(new.kept);
    let all: usize = {
        let all = audio(vm).all.values();
        all.filter_map(|c| c.graph.as_ref()).map(|g| g.len()).sum()
    };
    let own = super::ctx(vm, id)?.graph.as_ref().map_or(0, |g| g.len());
    if all >= super::MOST_NODES || own >= graph::MOST_NODES {
        // Many may be gone already, and nobody has looked.
        vm.collect_garbage();
        super::tidy(vm);
    }
    let frames = super::ctx(vm, id)?.block;
    let knobs = vec![Obj::NONE; new.specs.len()];
    let params = new.specs.iter().map(|s| Param::new(*s, frames)).collect();
    let g = graph_of(vm, id)?;
    let made = match all < super::MOST_NODES * 2 {
        true => g.add(new.kind, new.ins, new.outs, params),
        false => None,
    };
    let Some(number) = made else {
        return Err(vm.range_error("There are too many nodes."));
    };
    if let Some(n) = g.node_mut(number) {
        (n.count, n.mode, n.fit) = match new.tag {
            Tag::Merger => (1, Mode::Explicit, Fit::Speakers),
            Tag::Splitter => (new.outs, Mode::Explicit, Fit::Discrete),
            Tag::Script => (n.count, Mode::Explicit, Fit::Speakers),
            Tag::StreamOut => (2, Mode::Explicit, Fit::Speakers),
            Tag::Convolver | Tag::Compressor | Tag::Panner | Tag::StereoPan => {
                (2, Mode::Clamped, Fit::Speakers)
            }
            _ => (2, Mode::Max, Fit::Speakers),
        };
    }
    let u = Unit {
        ctx: id,
        id: number,
        tag: new.tag,
        context,
        knobs,
        kept: new.kept,
        port: Value::NULL,
    };
    let i = interface(new.tag);
    let object = match c {
        Some(c) => construct(vm, c, i, u),
        None => Ok(new_object(vm, i, u).into()),
    };
    let done = object.and_then(|o| {
        let r = known(vm, o).expect("made just now");
        let Channels { count, mode, fit } = new.channels;
        set_channels(vm, &r, count, mode, fit)?;
        for (index, v) in new.values.iter().enumerate() {
            if let Some(v) = v {
                let k = Knob {
                    ctx: id,
                    node: number,
                    index,
                    owner: r.object,
                };
                knob::write(vm, &k, *v)?;
            }
        }
        Ok(r.object)
    });
    match done {
        Ok(o) => _ = super::ctx(vm, id)?.objects.insert(number, o),
        Err(_) => {
            // No object is left with it.
            if let Some(n) = graph_of(vm, id)?.node_mut(number) {
                n.held = false;
            }
            super::ctx(vm, id)?.untidy = true;
        }
    }
    done
}
fn numbers_of(vm: &mut Vm, options: Value, specs: &[Spec]) -> Res<Vec<Option<f32>>> {
    let all = specs.iter().map(|s| {
        let v = conv::member(vm, options, s.name)?;
        let v = v.map(|v| conv::float(vm, v)).transpose()?;
        Ok(v.map(|v| v as f32))
    });
    all.collect()
}
fn double_member(vm: &mut Vm, options: Value, name: &str) -> Res<Option<f64>> {
    let v = conv::member(vm, options, name)?;
    v.map(|v| conv::double(vm, v)).transpose()
}
fn count_member(vm: &mut Vm, options: Value, name: &str) -> Res<Option<u32>> {
    let v = conv::member(vm, options, name)?;
    v.map(|v| conv::unsigned_long(vm, v)).transpose()
}
/// `new GainNode(...)` and the like.
fn make(vm: &mut Vm, c: &Call, tag: Tag) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("A node is made with 'new'."));
    }
    need(
        vm,
        c,
        if matches!(tag, Tag::Iir | Tag::Element | Tag::Stream | Tag::Track) {
            2
        } else {
            1
        },
    )?;
    let context = c.arg(vm, 0);
    super::context::id_of(vm, context)?;
    let options = c.arg(vm, 1);
    if !options.is_nullish() && options.as_object().is_none() {
        return Err(vm.type_error("The options are not an object."));
    }
    let context = context.as_object().expect("it is a context");
    build(vm, context, tag, options, Some(c)).map(Value::from)
}
/// `createGain()` and the like, whose arguments have been put together.
pub(super) fn create(vm: &mut Vm, context: Obj, tag: Tag, options: Value) -> Res<Value> {
    build(vm, context, tag, options, None).map(Value::from)
}
fn build(vm: &mut Vm, context: Obj, tag: Tag, options: Value, c: Option<&Call>) -> Res<Obj> {
    let id = super::context::id_of(vm, context.into())?;
    let (rate, block) = (super::ctx(vm, id)?.rate, super::ctx(vm, id)?.block);
    let mut new = New::read(vm, tag, options)?;
    let mut longest = 1.0;
    let mut buffer = Value::NULL;
    new.kind = match tag {
        Tag::Gain => Kind::Gain,
        Tag::StereoPan => Kind::StereoPan,
        Tag::Constant => Kind::Constant,
        Tag::Splitter | Tag::Merger => {
            let is_split = tag == Tag::Splitter;
            let name = ["numberOfInputs", "numberOfOutputs"][usize::from(is_split)];
            let n = count_member(vm, options, name)?.unwrap_or(6);
            let Some(n) = graph::channels(n) else {
                return Err(no_such_end(vm));
            };
            match is_split {
                true => new.outs = n,
                false => new.ins = n,
            }
            if is_split {
                Kind::Splitter
            } else {
                Kind::Merger
            }
        }
        Tag::Delay => {
            longest = double_member(vm, options, "maxDelayTime")?.unwrap_or(1.0);
            if longest <= 0.0 || longest >= delay::LONGEST {
                return Err(not_supported(vm, "Nothing is delayed for so long."));
            }
            Kind::Delay(Box::new(Delay::new(longest, block)))
        }
        Tag::Panner => Kind::Panner(panner(vm, options)?),
        Tag::Tone => {
            let wave = conv::member(vm, options, "periodicWave")?;
            let wave = wave.map(|w| periodic_wave(vm, w)).transpose()?;
            let kind = word_member(vm, options, "type", &SHAPES)?.unwrap_or(0);
            if kind == CUSTOM && wave.is_none() {
                return Err(bad_state(vm, "A shape of one's own needs a wave."));
            }
            let mut t = wave::Player::default();
            match wave {
                Some(w) => (t.tone, new.kept) = (Tone::Wave(w), Value::int(CUSTOM as i32)),
                None => (t.tone, new.kept) = (shape(vm, kind), Value::int(kind as i32)),
            }
            Kind::Tone(Box::new(t))
        }
        Tag::Buffer => {
            buffer = buffer_member(vm, options)?;
            let looped = conv::member_bool(vm, options, "loop", false)?;
            let end = double_member(vm, options, "loopEnd")?.unwrap_or(0.0);
            let start = double_member(vm, options, "loopStart")?.unwrap_or(0.0);
            let mut p = super::source::Player::default();
            (p.looped, p.loop_start, p.loop_end) = (looped, start, end);
            Kind::Buffer(Box::new(p))
        }
        Tag::Biquad => {
            let mut b = Biquad::new();
            let kind = word_member(vm, options, "type", &PASSES)?;
            b.kind = pass(kind.unwrap_or(0));
            Kind::Biquad(Box::new(b))
        }
        Tag::Iir => {
            let fb = conv::member(vm, options, "feedback")?;
            let ff = conv::member(vm, options, "feedforward")?;
            let (Some(fb), Some(ff)) = (fb, ff) else {
                let why = "The options need 'feedforward' and 'feedback'.";
                return Err(vm.type_error(why));
            };
            let fb = factors(vm, fb)?;
            let ff = factors(vm, ff)?;
            if fb[0] == 0.0 || ff.iter().all(|v| *v == 0.0) {
                return Err(bad_state(vm, "Nothing would come out of such a filter."));
            }
            Kind::Iir(Box::new(Iir::new(&ff, &fb)))
        }
        Tag::Convolver => {
            buffer = buffer_member(vm, options)?;
            let plain = conv::member_bool(vm, options, "disableNormalization", false)?;
            let mut c = Convolver::default();
            c.normal = !plain;
            Kind::Convolver(Box::new(c))
        }
        Tag::Compressor => Kind::Compressor(Box::new(Compressor::new())),
        Tag::Shaper => {
            let mut s = Shaper::new();
            if let Some(curve) = conv::member(vm, options, "curve")? {
                let all = knob::numbers(vm, curve)?;
                let a = buffer::new_array(vm, &all)?;
                s.curve = curve_of(vm, a.into())?;
                new.kept = a.into();
            }
            let doubled = word_member(vm, options, "oversample", &TIMES)?;
            s.set_doubled(doubled.unwrap_or(0));
            Kind::Shaper(Box::new(s))
        }
        Tag::Analyser => {
            let mut a = Analyser::new(block);
            if let Some(n) = count_member(vm, options, "fftSize")? {
                a.set_size(fft_size(vm, n)?);
            }
            let most = double_member(vm, options, "maxDecibels")?.unwrap_or(a.most);
            let least = double_member(vm, options, "minDecibels")?.unwrap_or(a.least);
            let smooth = double_member(vm, options, "smoothingTimeConstant")?;
            a.smooth = smooth.unwrap_or(a.smooth);
            if least >= most || !(0.0..=1.0).contains(&a.smooth) {
                return Err(out_of_range(vm));
            }
            (a.least, a.most) = (least, most);
            Kind::Analyser(Box::new(a))
        }
        Tag::Element => {
            let el = conv::member(vm, options, "mediaElement")?.unwrap_or(Value::NULL);
            if !conv::is_a(vm, el, "HTMLMediaElement") {
                return Err(vm.type_error("The 'mediaElement' is none."));
            }
            if super::ctx(vm, id)?.offline.is_some() {
                return Err(vm.type_error("An offline context plays no element."));
            }
            let n = conv::node(vm, el)?;
            if !audio(vm).elements.insert(n) {
                return Err(bad_state(vm, "The element has a node already."));
            }
            new.kept = el;
            Kind::Mute
        }
        Tag::StreamOut | Tag::Stream | Tag::Track => {
            if super::ctx(vm, id)?.offline.is_some() {
                return Err(vm.type_error("An offline context has no streams."));
            }
            let (kind, kept) = match tag {
                Tag::StreamOut => stream::out(vm, rate),
                Tag::Stream => stream::first_of(vm, options, rate)?,
                _ => stream::one(vm, options, rate)?,
            };
            super::ctx(vm, id)?.live.hears |= tag != Tag::StreamOut;
            new.kept = kept;
            kind
        }
        // These are made in other ways.
        Tag::Destination | Tag::Script | Tag::Worklet => {
            return Err(vm.type_error("Illegal constructor"));
        }
    };
    new.specs = specs(tag, rate, longest);
    new.values = numbers_of(vm, options, &new.specs)?;
    vm.root(new.kept);
    let o = place(vm, context, new, c)?;
    if !buffer.is_null() {
        let u = known(vm, o.into()).expect("made just now");
        set_buffer(vm, &u, buffer)?;
    }
    Ok(o)
}
/// The object of the node that every context ends in.
pub(super) fn destination(vm: &mut Vm, id: u32, context: Obj) -> Obj {
    let u = Unit {
        ctx: id,
        id: graph::DESTINATION,
        tag: Tag::Destination,
        context,
        knobs: Vec::new(),
        kept: Value::NULL,
        port: Value::NULL,
    };
    new_object(vm, &DESTINATION, u)
}
/// `createScriptProcessor`
pub(super) fn create_script(vm: &mut Vm, context: Obj, args: [Option<u32>; 3]) -> Res<Value> {
    let id = super::context::id_of(vm, context.into())?;
    let [size, ins, outs] = args;
    let (size, ins, outs) = (size.unwrap_or(0), ins.unwrap_or(2), outs.unwrap_or(2));
    let block = super::ctx(vm, id)?.block;
    let is_size = size == 0 || (size.is_power_of_two() && (256..=16384).contains(&size));
    let most = super::block::MOST_CHANNELS as u32;
    if !is_size || ins > most || outs > most || ins + outs == 0 {
        let why = "There are no pieces of that size or with so many channels.";
        return Err(dom_error(vm, "IndexSizeError", why));
    }
    let size = match size {
        0 => 2048_usize.max(block.next_power_of_two()),
        n => n as usize,
    };
    if size % block != 0 {
        return Err(not_supported(vm, "The blocks do not fit into the pieces."));
    }
    let mut new = New::read(vm, Tag::Script, Value::UNDEFINED)?;
    let (ins, outs) = (ins as usize, outs as usize);
    vm.reserve(size * 4 * (ins + 2 * outs))?;
    new.kind = Kind::Script(Box::new(Pieces::new(size, ins, outs)));
    let o = place(vm, context, new, None)?;
    if let Some(n) = known(vm, o.into()).and_then(|u| node(vm, &u).ok()) {
        n.count = ins.max(1);
    }
    Ok(o.into())
}

/// The piece of a script's node that is complete, with its length and how many
/// channels the script is to make.
pub(super) fn take_piece(vm: &mut Vm, ctx: u32, id: u32) -> Res<Option<Piece>> {
    let n = graph_of(vm, ctx)?.node_mut(id);
    Ok(match n.map(|n| &mut n.kind) {
        Some(Kind::Script(p)) => {
            let mut all = p.take();
            if all.is_empty() {
                all.push(vec![0.0; p.size]);
            }
            Some((p.size, p.outs(), all))
        }
        _ => None,
    })
}
type Piece = (usize, usize, Vec<Vec<f32>>);
pub(super) fn give_piece(vm: &mut Vm, ctx: u32, id: u32, all: Vec<Vec<f32>>) -> Res<()> {
    if let Some(Kind::Script(p)) = graph_of(vm, ctx)?.node_mut(id).map(|n| &mut n.kind) {
        p.next = all;
    }
    Ok(())
}

// ---- Parameters ----

const fn param(tag: Tag, name: &'static str, index: u32) -> Attr {
    ro(name, get_knob).with(tag as u32 * 100 + index)
}
fn get_knob(vm: &mut Vm, c: &Call) -> Res<Value> {
    let u = any(vm, c)?;
    let index = (c.data % 100) as usize;
    if u.tag as u32 != c.data / 100 {
        return illegal_this(vm);
    }
    Ok(knob_of(vm, &u, index).into())
}
pub(super) fn knob_of(vm: &mut Vm, u: &Ref, index: usize) -> Obj {
    let known = unit(vm, u.object).knobs.get(index).copied();
    if let Some(o) = known.filter(|o| *o != Obj::NONE) {
        return o;
    }
    let k = Knob {
        ctx: u.ctx,
        node: u.id,
        index,
        owner: u.object,
    };
    let o = knob::object(vm, k);
    if let Some(place) = unit(vm, u.object).knobs.get_mut(index) {
        *place = o;
    }
    o
}

// ---- Sources ----

fn scheduled(vm: &mut Vm, c: &Call) -> Res<Ref> {
    let u = any(vm, c)?;
    match u.tag {
        Tag::Constant | Tag::Tone | Tag::Buffer => Ok(u),
        _ => illegal_this(vm),
    }
}
/// The time that an argument says, or now if that is over.
fn when(vm: &mut Vm, u: &Ref, c: &Call, i: usize) -> Res<f64> {
    let t = c.arg(vm, i);
    let t = match t.is_undefined() {
        true => 0.0,
        false => conv::double(vm, t)?,
    };
    knob::time(vm, t)?;
    let now = frame_of(vm, u.ctx)? as f64 / super::ctx(vm, u.ctx)?.rate;
    Ok(t.max(now))
}
fn start(vm: &mut Vm, c: &Call) -> Res<Value> {
    let u = scheduled(vm, c)?;
    let at = when(vm, &u, c, 0)?;
    let mut part = [None; 2];
    if u.tag == Tag::Buffer {
        for (i, p) in part.iter_mut().enumerate() {
            let v = c.arg(vm, i + 1);
            if !v.is_undefined() {
                let v = conv::double(vm, v)?;
                *p = Some(knob::time(vm, v)?);
            }
        }
    }
    if node(vm, &u)?.span.start.is_some() {
        return Err(bad_state(vm, "It can be started only once."));
    }
    if u.tag == Tag::Buffer {
        let b = unit(vm, u.object).kept;
        let sound = buffer::acquire(vm, b)?;
        if let Kind::Buffer(p) = &mut node(vm, &u)?.kind {
            p.sound = sound;
            p.offset = part[0].unwrap_or(0.0);
            p.long = part[1];
        }
    }
    node(vm, &u)?.span.start = Some(at);
    Ok(Value::UNDEFINED)
}
fn stop(vm: &mut Vm, c: &Call) -> Res<Value> {
    let u = scheduled(vm, c)?;
    let at = when(vm, &u, c, 0)?;
    let span = &mut node(vm, &u)?.span;
    if span.start.is_none() {
        return Err(bad_state(vm, "It has not been started."));
    }
    span.stop = Some(at);
    Ok(Value::UNDEFINED)
}
static SOURCE: Interface = Interface {
    name: "AudioScheduledSourceNode",
    parent: Some(&NODE),
    attrs: &[on("onended")],
    methods: &[op("start", 0, start), op("stop", 0, stop)],
    ..INTERFACE
};
fn buffer_member(vm: &mut Vm, options: Value) -> Res<Value> {
    let b = conv::member(vm, options, "buffer")?.unwrap_or(Value::NULL);
    is_buffer(vm, b)?;
    Ok(b)
}
fn is_buffer(vm: &mut Vm, b: Value) -> Res<()> {
    if b.is_nullish() || buffer::is_one(vm, b) {
        return Ok(());
    }
    Err(vm.type_error("The 'buffer' is no AudioBuffer."))
}
/// Gives a buffer to a node that plays one, or to one that is a room.
fn set_buffer(vm: &mut Vm, u: &Ref, b: Value) -> Res<Value> {
    is_buffer(vm, b)?;
    let b = if b.is_undefined() { Value::NULL } else { b };
    let rate = super::ctx(vm, u.ctx)?.rate;
    let shape = buffer::shape(vm, b);
    if u.tag == Tag::Convolver {
        if let Some((count, frames, own)) = shape {
            if own != rate || !matches!(count, 1 | 2 | 4) {
                let why = "The buffer has another rate, or not 1, 2 or 4 channels.";
                return Err(not_supported(vm, why));
            }
            let need = frames.saturating_mul(count * 16);
            if need > super::room(crate::page::page(vm)) {
                return Err(vm.range_error("There is no memory for such a room."));
            }
        }
        let sound = buffer::acquire(vm, b)?;
        if let Kind::Convolver(c) = &mut node(vm, u)?.kind {
            c.set(sound.as_deref());
        }
    } else {
        let is_started = node(vm, u)?.span.start.is_some();
        let Kind::Buffer(p) = &mut node(vm, u)?.kind else {
            return illegal_this(vm);
        };
        if shape.is_some() && std::mem::replace(&mut p.was_set, true) {
            return Err(bad_state(vm, "It has had a buffer before."));
        }
        if is_started {
            let sound = buffer::acquire(vm, b)?;
            if let Kind::Buffer(p) = &mut node(vm, u)?.kind {
                p.sound = sound;
            }
        }
    }
    unit(vm, u.object).kept = b;
    Ok(Value::UNDEFINED)
}
fn get_kept(vm: &mut Vm, c: &Call) -> Res<Value> {
    let u = any(vm, c)?;
    if u.tag as u32 != c.data {
        return illegal_this(vm);
    }
    Ok(unit(vm, u.object).kept)
}
fn put_buffer(vm: &mut Vm, c: &Call) -> Res<Value> {
    let u = any(vm, c)?;
    if u.tag as u32 != c.data {
        return illegal_this(vm);
    }
    let b = c.arg(vm, 0);
    set_buffer(vm, &u, b)
}
/// A number of a kind of node that a script may change: how to get at it, and
/// what it may be.
macro_rules! number {
    ($name:literal, $tag:ident, $x:ident . $field:ident, $ok:expr, $wrong:ident) => {
        rw(
            $name,
            |vm, c| of!(vm, c, Tag::$tag, Kind::$tag($x) => Value::num($x.$field)),
            |vm, c| {
                this(vm, c, Tag::$tag)?;
                let v = c.arg(vm, 0);
                let v = conv::double(vm, v)?;
                #[allow(clippy::redundant_closure_call)]
                if !$ok(v) {
                    return Err($wrong(vm));
                }
                of!(vm, c, Tag::$tag, Kind::$tag($x) => {
                    $x.$field = v;
                    Value::UNDEFINED
                })
            },
        )
    };
}
fn out_of_range(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(vm, "IndexSizeError", "The value is outside its range.")
}
fn negative(vm: &mut Vm) -> kobo_js::Throw {
    vm.range_error("The value is too small.")
}
fn no_gain(vm: &mut Vm) -> kobo_js::Throw {
    bad_state(vm, "The gain is not between 0 and 1.")
}
fn anything(_: f64) -> bool {
    true
}
fn not_negative(v: f64) -> bool {
    v >= 0.0
}
fn positive(v: f64) -> bool {
    v > 0.0
}
fn part_of_one(v: f64) -> bool {
    (0.0..=1.0).contains(&v)
}

static BUFFER_SOURCE: Interface = Interface {
    name: "AudioBufferSourceNode",
    parent: Some(&SOURCE),
    make: Some((1, |vm, c| make(vm, c, Tag::Buffer))),
    attrs: &[
        rw("buffer", get_kept, put_buffer).with(Tag::Buffer as u32),
        param(Tag::Buffer, "playbackRate", 0),
        param(Tag::Buffer, "detune", 1),
        rw(
            "loop",
            |vm, c| of!(vm, c, Tag::Buffer, Kind::Buffer(b) => Value::bool(b.looped)),
            |vm, c| {
                let v = c.arg(vm, 0);
                let v = vm.truthy(v);
                of!(vm, c, Tag::Buffer, Kind::Buffer(b) => {
                    b.looped = v;
                    Value::UNDEFINED
                })
            },
        ),
        number!("loopStart", Buffer, b.loop_start, anything, negative),
        number!("loopEnd", Buffer, b.loop_end, anything, negative),
    ],
    methods: &[op("start", 0, start)],
    ..INTERFACE
};
static CONSTANT: Interface = Interface {
    name: "ConstantSourceNode",
    parent: Some(&SOURCE),
    make: Some((1, |vm, c| make(vm, c, Tag::Constant))),
    attrs: &[param(Tag::Constant, "offset", 0)],
    ..INTERFACE
};
const SHAPES: [&str; 5] = ["sine", "square", "sawtooth", "triangle", "custom"];
const CUSTOM: usize = 4;
/// Every page uses the same few shapes, and their tables take a while to make.
fn shape(vm: &mut Vm, kind: usize) -> Tone {
    let all = [Shape::Square, Shape::Saw, Shape::Triangle];
    let Some(i) = kind.checked_sub(1).filter(|i| *i < all.len()) else {
        return Tone::Sine;
    };
    let known = &mut audio(vm).shapes[i];
    Tone::Wave(
        known
            .get_or_insert_with(|| Rc::new(Wave::shape(all[i])))
            .clone(),
    )
}
static OSCILLATOR: Interface = Interface {
    name: "OscillatorNode",
    parent: Some(&SOURCE),
    make: Some((1, |vm, c| make(vm, c, Tag::Tone))),
    attrs: &[
        rw(
            "type",
            |vm, c| {
                let u = this(vm, c, Tag::Tone)?;
                let i = unit(vm, u.object).kept.as_num().unwrap_or(0.0) as usize;
                Ok(vm.new_str(SHAPES[i.min(CUSTOM)]))
            },
            |vm, c| {
                let u = this(vm, c, Tag::Tone)?;
                let v = c.arg(vm, 0);
                let Some(i) = word(vm, v, &SHAPES)? else {
                    return Ok(Value::UNDEFINED);
                };
                if i == CUSTOM {
                    return Err(bad_state(vm, "Its shape is set with 'setPeriodicWave'."));
                }
                let tone = shape(vm, i);
                set_tone(vm, &u, tone, i)
            },
        ),
        param(Tag::Tone, "frequency", 0),
        param(Tag::Tone, "detune", 1),
    ],
    methods: &[op("setPeriodicWave", 1, |vm, c| {
        let u = this(vm, c, Tag::Tone)?;
        need(vm, c, 1)?;
        let w = c.arg(vm, 0);
        let w = periodic_wave(vm, w)?;
        set_tone(vm, &u, Tone::Wave(w), CUSTOM)
    })],
    ..INTERFACE
};
fn set_tone(vm: &mut Vm, u: &Ref, tone: Tone, kind: usize) -> Res<Value> {
    if let Kind::Tone(t) = &mut node(vm, u)?.kind {
        t.tone = tone;
    }
    unit(vm, u.object).kept = Value::int(kind as i32);
    Ok(Value::UNDEFINED)
}
struct Shown(Rc<Wave>);
host_data!(Shown, |_w, _m| {}, |w| w.0.weigh());
static WAVE: Interface = Interface {
    name: "PeriodicWave",
    make: Some((1, |vm, c| {
        need(vm, c, 1)?;
        let (context, options) = (c.arg(vm, 0), c.arg(vm, 1));
        super::context::id_of(vm, context)?;
        let w = new_wave(vm, options)?;
        construct(vm, c, &WAVE, w)
    })),
    ..INTERFACE
};
fn new_wave(vm: &mut Vm, options: Value) -> Res<Shown> {
    let plain = conv::member_bool(vm, options, "disableNormalization", false)?;
    let imag = conv::member(vm, options, "imag")?;
    let imag = imag.map(|v| knob::numbers(vm, v)).transpose()?;
    let real = conv::member(vm, options, "real")?;
    let real = real.map(|v| knob::numbers(vm, v)).transpose()?;
    let (real, imag) = match (real, imag) {
        (None, None) => (vec![0.0; 2], vec![0.0, 1.0]),
        (Some(r), None) => (r.clone(), vec![0.0; r.len()]),
        (None, Some(i)) => (vec![0.0; i.len()], i),
        (Some(r), Some(i)) => (r, i),
    };
    if real.len() != imag.len() || real.len() < 2 {
        let why = "The two lists are not as long as each other, or too short.";
        return Err(dom_error(vm, "IndexSizeError", why));
    }
    Ok(Shown(Rc::new(Wave::new(real, imag, !plain))))
}
/// `createPeriodicWave`
pub(super) fn create_wave(vm: &mut Vm, options: Value) -> Res<Value> {
    let w = new_wave(vm, options)?;
    Ok(new_object(vm, &WAVE, w).into())
}
fn periodic_wave(vm: &mut Vm, v: Value) -> Res<Rc<Wave>> {
    match vm.host_data::<Shown>(v) {
        Some(w) => Ok(w.0.clone()),
        None => Err(vm.type_error("The value is no PeriodicWave.")),
    }
}

// ---- Nodes that change a sound ----

static DESTINATION: Interface = Interface {
    name: "AudioDestinationNode",
    parent: Some(&NODE),
    attrs: &[ro("maxChannelCount", |vm, c| {
        let u = this(vm, c, Tag::Destination)?;
        let n = match super::ctx(vm, u.ctx)?.offline.is_some() {
            true => node(vm, &u)?.count,
            false => super::play::channels(vm),
        };
        Ok(Value::num(n as f64))
    })],
    ..INTERFACE
};
static GAIN: Interface = Interface {
    name: "GainNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Gain))),
    attrs: &[param(Tag::Gain, "gain", 0)],
    ..INTERFACE
};
static SPLITTER: Interface = Interface {
    name: "ChannelSplitterNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Splitter))),
    ..INTERFACE
};
static MERGER: Interface = Interface {
    name: "ChannelMergerNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Merger))),
    ..INTERFACE
};
static DELAY: Interface = Interface {
    name: "DelayNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Delay))),
    attrs: &[param(Tag::Delay, "delayTime", 0)],
    ..INTERFACE
};
static STEREO: Interface = Interface {
    name: "StereoPannerNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::StereoPan))),
    attrs: &[param(Tag::StereoPan, "pan", 0)],
    ..INTERFACE
};
const MODELS: [&str; 2] = ["equalpower", "HRTF"];
const FADES: [&str; 3] = ["linear", "inverse", "exponential"];
fn fades(i: usize) -> Fades {
    [Fades::Linear, Fades::Inverse, Fades::Exponential][i]
}
fn panner(vm: &mut Vm, o: Value) -> Res<Panner> {
    let mut p = Panner::default();
    p.inner = double_member(vm, o, "coneInnerAngle")?.unwrap_or(p.inner);
    p.outer = double_member(vm, o, "coneOuterAngle")?.unwrap_or(p.outer);
    p.outer_gain = double_member(vm, o, "coneOuterGain")?.unwrap_or(p.outer_gain);
    if let Some(i) = word_member(vm, o, "distanceModel", &FADES)? {
        p.fades = fades(i);
    }
    p.far = double_member(vm, o, "maxDistance")?.unwrap_or(p.far);
    p.by_head = word_member(vm, o, "panningModel", &MODELS)? == Some(1);
    p.near = double_member(vm, o, "refDistance")?.unwrap_or(p.near);
    p.rolloff = double_member(vm, o, "rolloffFactor")?.unwrap_or(p.rolloff);
    if !part_of_one(p.outer_gain) {
        return Err(no_gain(vm));
    }
    if p.far <= 0.0 || p.near < 0.0 || p.rolloff < 0.0 {
        return Err(negative(vm));
    }
    Ok(p)
}
/// `setPosition` and the like: sets some parameters one after the other.
fn set_some(vm: &mut Vm, c: &Call, of: (u32, u32, Obj), first: usize, count: usize) -> Res<Value> {
    need(vm, c, count)?;
    let mut all = Vec::with_capacity(count);
    for i in 0..count {
        let v = c.arg(vm, i);
        all.push(conv::float(vm, v)? as f32);
    }
    for (i, v) in all.into_iter().enumerate() {
        let k = Knob {
            ctx: of.0,
            node: of.1,
            index: first + i,
            owner: of.2,
        };
        knob::write(vm, &k, v)?;
    }
    Ok(Value::UNDEFINED)
}
static PANNER: Interface = Interface {
    name: "PannerNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Panner))),
    attrs: &[
        rw(
            "panningModel",
            |vm, c| {
                let i = of!(vm, c, Tag::Panner, Kind::Panner(p) => usize::from(p.by_head))?;
                Ok(vm.new_str(MODELS[i]))
            },
            |vm, c| {
                let v = c.arg(vm, 0);
                let i = word(vm, v, &MODELS)?;
                of!(vm, c, Tag::Panner, Kind::Panner(p) => {
                    p.by_head = i.map_or(p.by_head, |i| i == 1);
                    Value::UNDEFINED
                })
            },
        ),
        param(Tag::Panner, "positionX", 0),
        param(Tag::Panner, "positionY", 1),
        param(Tag::Panner, "positionZ", 2),
        param(Tag::Panner, "orientationX", 3),
        param(Tag::Panner, "orientationY", 4),
        param(Tag::Panner, "orientationZ", 5),
        rw(
            "distanceModel",
            |vm, c| {
                let i = of!(vm, c, Tag::Panner, Kind::Panner(p) => p.fades as usize)?;
                Ok(vm.new_str(FADES[i]))
            },
            |vm, c| {
                let v = c.arg(vm, 0);
                let i = word(vm, v, &FADES)?;
                of!(vm, c, Tag::Panner, Kind::Panner(p) => {
                    p.fades = i.map_or(p.fades, fades);
                    Value::UNDEFINED
                })
            },
        ),
        number!("refDistance", Panner, p.near, not_negative, negative),
        number!("maxDistance", Panner, p.far, positive, negative),
        number!("rolloffFactor", Panner, p.rolloff, not_negative, negative),
        number!("coneInnerAngle", Panner, p.inner, anything, negative),
        number!("coneOuterAngle", Panner, p.outer, anything, negative),
        number!("coneOuterGain", Panner, p.outer_gain, part_of_one, no_gain),
    ],
    methods: &[
        op("setPosition", 3, |vm, c| {
            let u = this(vm, c, Tag::Panner)?;
            set_some(vm, c, (u.ctx, u.id, u.object), 0, 3)
        }),
        op("setOrientation", 3, |vm, c| {
            let u = this(vm, c, Tag::Panner)?;
            set_some(vm, c, (u.ctx, u.id, u.object), 3, 3)
        }),
    ],
    ..INTERFACE
};
/// The one that hears what panners place somewhere.
struct Listener {
    ctx: u32,
    context: Obj,
    knobs: [Obj; 9],
}
host_data!(Listener, |l, m| {
    m.object(l.context);
    for o in l.knobs.iter().filter(|o| **o != Obj::NONE) {
        m.object(*o);
    }
});
const fn ear(name: &'static str, index: u32) -> Attr {
    ro(name, |vm, c| {
        let Some(l) = vm.host_data::<Listener>(c.this) else {
            return illegal_this(vm);
        };
        let (ctx, i) = (l.ctx, c.data as usize);
        if l.knobs[i] != Obj::NONE {
            return Ok(l.knobs[i].into());
        }
        let k = Knob {
            ctx,
            node: graph::LISTENER,
            index: i,
            owner: l.context,
        };
        let o = knob::object(vm, k);
        if let Some(l) = vm.host_data_mut::<Listener>(c.this) {
            l.knobs[i] = o;
        }
        Ok(o.into())
    })
    .with(index)
}
static LISTENER: Interface = Interface {
    name: "AudioListener",
    attrs: &[
        ear("positionX", 0),
        ear("positionY", 1),
        ear("positionZ", 2),
        ear("forwardX", 3),
        ear("forwardY", 4),
        ear("forwardZ", 5),
        ear("upX", 6),
        ear("upY", 7),
        ear("upZ", 8),
    ],
    methods: &[
        op("setPosition", 3, |vm, c| place_listener(vm, c, 0, 3)),
        op("setOrientation", 6, |vm, c| place_listener(vm, c, 3, 6)),
    ],
    ..INTERFACE
};
fn place_listener(vm: &mut Vm, c: &Call, first: usize, count: usize) -> Res<Value> {
    let Some(l) = vm.host_data::<Listener>(c.this) else {
        return illegal_this(vm);
    };
    let of = (l.ctx, graph::LISTENER, l.context);
    set_some(vm, c, of, first, count)
}
pub(super) fn listener(vm: &mut Vm, ctx: u32, context: Obj) -> Obj {
    let l = Listener {
        ctx,
        context,
        knobs: [Obj::NONE; 9],
    };
    new_object(vm, &LISTENER, l)
}

const PASSES: [&str; 8] = [
    "lowpass",
    "highpass",
    "bandpass",
    "lowshelf",
    "highshelf",
    "peaking",
    "notch",
    "allpass",
];
fn pass(i: usize) -> Pass {
    [
        Pass::Low,
        Pass::High,
        Pass::Band,
        Pass::LowShelf,
        Pass::HighShelf,
        Pass::Peak,
        Pass::Notch,
        Pass::All,
    ][i]
}
static BIQUAD: Interface = Interface {
    name: "BiquadFilterNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Biquad))),
    attrs: &[
        rw(
            "type",
            |vm, c| {
                let i = of!(vm, c, Tag::Biquad, Kind::Biquad(b) => b.kind as usize)?;
                Ok(vm.new_str(PASSES[i]))
            },
            |vm, c| {
                let v = c.arg(vm, 0);
                let i = word(vm, v, &PASSES)?;
                of!(vm, c, Tag::Biquad, Kind::Biquad(b) => {
                    b.kind = i.map_or(b.kind, pass);
                    Value::UNDEFINED
                })
            },
        ),
        param(Tag::Biquad, "frequency", 0),
        param(Tag::Biquad, "detune", 1),
        param(Tag::Biquad, "Q", 2),
        param(Tag::Biquad, "gain", 3),
    ],
    methods: &[op("getFrequencyResponse", 3, |vm, c| {
        let u = this(vm, c, Tag::Biquad)?;
        let arrays = three_arrays(vm, c)?;
        let frame = frame_of(vm, u.ctx)?;
        let ctx = super::ctx(vm, u.ctx)?;
        let (block, rate) = (ctx.block, ctx.rate);
        let n = node(vm, &u)?;
        let mut now = [0.0; 4];
        for (v, p) in now.iter_mut().zip(&mut n.params) {
            *v = p.shown(frame, block, rate);
        }
        let Kind::Biquad(b) = &n.kind else {
            return illegal_this(vm);
        };
        let f = b.factors(now, rate);
        answer(vm, arrays, |hz| f.answer(hz / (rate / 2.0)))
    })],
    ..INTERFACE
};
fn factors(vm: &mut Vm, v: Value) -> Res<Vec<f64>> {
    let mut all = Vec::new();
    conv::each(vm, v, |vm, v| {
        all.push(conv::double(vm, v)?);
        Ok(())
    })?;
    if all.is_empty() || all.len() > 20 {
        return Err(not_supported(vm, "A filter has from 1 to 20 factors."));
    }
    Ok(all)
}
static IIR: Interface = Interface {
    name: "IIRFilterNode",
    parent: Some(&NODE),
    make: Some((2, |vm, c| make(vm, c, Tag::Iir))),
    methods: &[op("getFrequencyResponse", 3, |vm, c| {
        let u = this(vm, c, Tag::Iir)?;
        let arrays = three_arrays(vm, c)?;
        let rate = super::ctx(vm, u.ctx)?.rate;
        let Kind::Iir(f) = &node(vm, &u)?.kind else {
            return illegal_this(vm);
        };
        let (b, a) = (f.b.clone(), f.a.clone());
        answer(vm, arrays, |hz| filter::answer(&b, &a, hz / (rate / 2.0)))
    })],
    ..INTERFACE
};
fn three_arrays(vm: &mut Vm, c: &Call) -> Res<[Obj; 3]> {
    need(vm, c, 3)?;
    let mut all = [Obj::NONE; 3];
    for (i, o) in all.iter_mut().enumerate() {
        let v = c.arg(vm, i);
        *o = buffer::float_array(vm, v)?;
    }
    let long = all.map(|o| vm.typed_len(o).unwrap_or(0));
    if long[0] != long[1] || long[0] != long[2] {
        let why = "The arrays are not as long as each other.";
        return Err(dom_error(vm, "InvalidAccessError", why));
    }
    Ok(all)
}
fn answer(vm: &mut Vm, [hz, loud, phase]: [Obj; 3], of: impl Fn(f64) -> (f32, f32)) -> Res<Value> {
    let all: Vec<f32> = buffer::floats(vm, hz).into_iter().flatten().collect();
    vm.tick_by(all.len())?;
    let (a, b): (Vec<f32>, Vec<f32>) = all.iter().map(|f| of(f64::from(*f))).unzip();
    buffer::write(vm, loud, &a);
    buffer::write(vm, phase, &b);
    Ok(Value::UNDEFINED)
}
static CONVOLVER: Interface = Interface {
    name: "ConvolverNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Convolver))),
    attrs: &[
        rw("buffer", get_kept, put_buffer).with(Tag::Convolver as u32),
        rw(
            "normalize",
            |vm, c| of!(vm, c, Tag::Convolver, Kind::Convolver(x) => Value::bool(x.normal)),
            |vm, c| {
                let v = c.arg(vm, 0);
                let v = vm.truthy(v);
                // It counts for the next buffer.
                of!(vm, c, Tag::Convolver, Kind::Convolver(x) => {
                    x.normal = v;
                    Value::UNDEFINED
                })
            },
        ),
    ],
    ..INTERFACE
};
static COMPRESSOR: Interface = Interface {
    name: "DynamicsCompressorNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Compressor))),
    attrs: &[
        param(Tag::Compressor, "threshold", 0),
        param(Tag::Compressor, "knee", 1),
        param(Tag::Compressor, "ratio", 2),
        ro("reduction", |vm, c| {
            let v = of!(vm, c, Tag::Compressor, Kind::Compressor(x) => x.reduction)?;
            Ok(Value::num(v.into()))
        }),
        param(Tag::Compressor, "attack", 3),
        param(Tag::Compressor, "release", 4),
    ],
    ..INTERFACE
};
/// How many times the rate is doubled is the place in this list.
const TIMES: [&str; 3] = ["none", "2x", "4x"];
fn curve_of(vm: &mut Vm, v: Value) -> Res<Option<Rc<[f32]>>> {
    if v.is_nullish() {
        return Ok(None);
    }
    let o = buffer::float_array(vm, v)?;
    let all: Rc<[f32]> = buffer::floats(vm, o).into_iter().flatten().collect();
    if all.len() < 2 {
        return Err(bad_state(vm, "A curve needs two points."));
    }
    Ok(Some(all))
}
static SHAPER: Interface = Interface {
    name: "WaveShaperNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Shaper))),
    attrs: &[
        rw(
            "curve",
            |vm, c| {
                let curve = of!(vm, c, Tag::Shaper, Kind::Shaper(s) => s.curve.clone())?;
                let Some(curve) = curve else {
                    return Ok(Value::NULL);
                };
                // A script may have changed the array, and the curve has not
                // changed with it.
                let u = this(vm, c, Tag::Shaper)?;
                let kept = unit(vm, u.object).kept;
                let own = kept.as_object().and_then(|o| buffer::floats(vm, o));
                if own.is_some_and(|own| own.eq(curve.iter().copied())) {
                    return Ok(kept);
                }
                let new = buffer::new_array(vm, &curve)?.into();
                unit(vm, u.object).kept = new;
                Ok(new)
            },
            |vm, c| {
                let u = this(vm, c, Tag::Shaper)?;
                let v = c.arg(vm, 0);
                let curve = curve_of(vm, v)?;
                if let Kind::Shaper(s) = &mut node(vm, &u)?.kind {
                    s.curve = curve;
                }
                unit(vm, u.object).kept = v;
                Ok(Value::UNDEFINED)
            },
        ),
        rw(
            "oversample",
            |vm, c| {
                let i = of!(vm, c, Tag::Shaper, Kind::Shaper(s) => s.doubled)?;
                Ok(vm.new_str(TIMES[i]))
            },
            |vm, c| {
                let v = c.arg(vm, 0);
                let i = word(vm, v, &TIMES)?;
                of!(vm, c, Tag::Shaper, Kind::Shaper(s) => {
                    if let Some(i) = i {
                        s.set_doubled(i);
                    }
                    Value::UNDEFINED
                })
            },
        ),
    ],
    ..INTERFACE
};
fn fft_size(vm: &mut Vm, n: u32) -> Res<usize> {
    if !n.is_power_of_two() || !(32..=analyse::LARGEST as u32).contains(&n) {
        return Err(out_of_range(vm));
    }
    Ok(n as usize)
}
/// Fills an array of a script with what an analyser has: its wave or its
/// spectrum, as numbers or as bytes.
fn show(vm: &mut Vm, c: &Call, is_wave: bool, as_bytes: bool) -> Res<Value> {
    let u = this(vm, c, Tag::Analyser)?;
    need(vm, c, 1)?;
    let to = c.arg(vm, 0);
    let is_one = |k| match as_bytes {
        true => k == ElemKind::U8,
        false => k == ElemKind::F32,
    };
    let to = to.as_object().and_then(|o| {
        let t = vm.typed_data(o)?;
        is_one(t.kind).then_some(o)
    });
    let Some(to) = to else {
        return Err(vm.type_error("The array is of the wrong kind."));
    };
    let frame = super::ctx(vm, u.ctx)?.frame;
    let n = vm.typed_len(to).unwrap_or(0);
    let Kind::Analyser(a) = &mut node(vm, &u)?.kind else {
        return illegal_this(vm);
    };
    let (least, most) = (a.least, a.most);
    let all: Vec<f32> = match is_wave {
        true => a.wave().take(n).collect(),
        false => a.loudness(frame).take(n).collect(),
    };
    if !as_bytes {
        buffer::write(vm, to, &all);
        return Ok(Value::UNDEFINED);
    }
    let bytes = all.iter().map(|v| {
        let v = f64::from(*v);
        match is_wave {
            true => (128.0 * (1.0 + v)) as u8,
            false => (255.0 / (most - least) * (v - least)) as u8,
        }
    });
    let bytes: Vec<u8> = bytes.collect();
    vm.write_bytes(to, &bytes);
    Ok(Value::UNDEFINED)
}
static ANALYSER: Interface = Interface {
    name: "AnalyserNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::Analyser))),
    attrs: &[
        rw(
            "fftSize",
            |vm, c| of!(vm, c, Tag::Analyser, Kind::Analyser(a) => Value::num(a.size as f64)),
            |vm, c| {
                this(vm, c, Tag::Analyser)?;
                let n = c.arg(vm, 0);
                let n = conv::unsigned_long(vm, n)?;
                let n = fft_size(vm, n)?;
                of!(vm, c, Tag::Analyser, Kind::Analyser(a) => {
                    if n != a.size {
                        a.set_size(n);
                    }
                    Value::UNDEFINED
                })
            },
        ),
        ro(
            "frequencyBinCount",
            |vm, c| of!(vm, c, Tag::Analyser, Kind::Analyser(a) => Value::num((a.size / 2) as f64)),
        ),
        rw(
            "minDecibels",
            |vm, c| of!(vm, c, Tag::Analyser, Kind::Analyser(a) => Value::num(a.least)),
            |vm, c| set_edge(vm, c, false),
        ),
        rw(
            "maxDecibels",
            |vm, c| of!(vm, c, Tag::Analyser, Kind::Analyser(a) => Value::num(a.most)),
            |vm, c| set_edge(vm, c, true),
        ),
        number!(
            "smoothingTimeConstant",
            Analyser,
            a.smooth,
            part_of_one,
            out_of_range
        ),
    ],
    methods: &[
        op("getFloatFrequencyData", 1, |vm, c| {
            show(vm, c, false, false)
        }),
        op("getByteFrequencyData", 1, |vm, c| show(vm, c, false, true)),
        op("getFloatTimeDomainData", 1, |vm, c| {
            show(vm, c, true, false)
        }),
        op("getByteTimeDomainData", 1, |vm, c| show(vm, c, true, true)),
    ],
    ..INTERFACE
};
fn set_edge(vm: &mut Vm, c: &Call, is_most: bool) -> Res<Value> {
    this(vm, c, Tag::Analyser)?;
    let v = c.arg(vm, 0);
    let v = conv::double(vm, v)?;
    let done = of!(vm, c, Tag::Analyser, Kind::Analyser(a) => {
        let (least, most) = if is_most { (a.least, v) } else { (v, a.most) };
        let fits = least < most;
        if fits {
            (a.least, a.most) = (least, most);
        }
        fits
    })?;
    match done {
        true => Ok(Value::UNDEFINED),
        false => Err(out_of_range(vm)),
    }
}
static SCRIPT: Interface = Interface {
    name: "ScriptProcessorNode",
    parent: Some(&NODE),
    attrs: &[
        on("onaudioprocess"),
        ro(
            "bufferSize",
            |vm, c| of!(vm, c, Tag::Script, Kind::Script(p) => Value::num(p.size as f64)),
        ),
    ],
    ..INTERFACE
};
/// Nothing is heard of it yet: the page's films and songs are played by the
/// program around it, which gives no sound back.
static ELEMENT: Interface = Interface {
    name: "MediaElementAudioSourceNode",
    parent: Some(&NODE),
    make: Some((2, |vm, c| make(vm, c, Tag::Element))),
    attrs: &[ro("mediaElement", get_kept).with(Tag::Element as u32)],
    ..INTERFACE
};

static STREAM_OUT: Interface = Interface {
    name: "MediaStreamAudioDestinationNode",
    parent: Some(&NODE),
    make: Some((1, |vm, c| make(vm, c, Tag::StreamOut))),
    attrs: &[ro("stream", get_kept).with(Tag::StreamOut as u32)],
    ..INTERFACE
};
static STREAM_SOURCE: Interface = Interface {
    name: "MediaStreamAudioSourceNode",
    parent: Some(&NODE),
    make: Some((2, |vm, c| make(vm, c, Tag::Stream))),
    attrs: &[ro("mediaStream", get_kept).with(Tag::Stream as u32)],
    ..INTERFACE
};
static TRACK_SOURCE: Interface = Interface {
    name: "MediaStreamTrackAudioSourceNode",
    parent: Some(&NODE),
    make: Some((2, |vm, c| make(vm, c, Tag::Track))),
    ..INTERFACE
};

fn interface(tag: Tag) -> &'static Interface {
    match tag {
        Tag::Destination => &DESTINATION,
        Tag::Gain => &GAIN,
        Tag::Splitter => &SPLITTER,
        Tag::Merger => &MERGER,
        Tag::StereoPan => &STEREO,
        Tag::Panner => &PANNER,
        Tag::Constant => &CONSTANT,
        Tag::Tone => &OSCILLATOR,
        Tag::Buffer => &BUFFER_SOURCE,
        Tag::Biquad => &BIQUAD,
        Tag::Iir => &IIR,
        Tag::Delay => &DELAY,
        Tag::Convolver => &CONVOLVER,
        Tag::Compressor => &COMPRESSOR,
        Tag::Shaper => &SHAPER,
        Tag::Analyser => &ANALYSER,
        Tag::Script => &SCRIPT,
        Tag::Element => &ELEMENT,
        Tag::StreamOut => &STREAM_OUT,
        Tag::Stream => &STREAM_SOURCE,
        Tag::Track => &TRACK_SOURCE,
        Tag::Worklet => &super::worklet::NODE,
    }
}
pub(super) static ALL: &[&Interface] = &[
    &NODE,
    &SOURCE,
    &WAVE,
    &LISTENER,
    &DESTINATION,
    &GAIN,
    &SPLITTER,
    &MERGER,
    &STEREO,
    &PANNER,
    &CONSTANT,
    &OSCILLATOR,
    &BUFFER_SOURCE,
    &BIQUAD,
    &IIR,
    &DELAY,
    &CONVOLVER,
    &COMPRESSOR,
    &SHAPER,
    &ANALYSER,
    &SCRIPT,
    &ELEMENT,
    &STREAM_OUT,
    &STREAM_SOURCE,
    &TRACK_SOURCE,
];
