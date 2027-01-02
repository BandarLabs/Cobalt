//! `AudioContext`, `OfflineAudioContext` and what they have in common.

use super::graph::Graph;
use super::node::{self, Tag};
use super::offline::{self, Offline};
use super::param::Param;
use super::play::{self, Live};
use super::{audio, bad_state, buffer, ctx, dom_error, not_supported, promised, Ctx, State};
use crate::conv;
use crate::event::EVENT_TARGET;
use crate::handler::on;
use crate::idl::{
    construct, illegal_this, members, need, new_object, op, ro, Interface, Method, INTERFACE,
};
use crate::page::page;
use crate::streams::host_data;
use crate::task;
use kobo_js::{Call, Obj, Res, Value, Vm};

/// The frames of a block where a page asks for nothing else.
const BLOCK: usize = 128;

/// What the object of a context has. The rest is in [`Ctx`].
struct Held {
    id: u32,
    destination: Obj,
    listener: Obj,
    worklet: Obj,
    stats: Obj,
    sink: Value,
    /// The bytes that are being made for it.
    pub bytes: usize,
}
host_data!(
    Held,
    |h, m| {
        for o in [h.destination, h.listener, h.worklet, h.stats] {
            if o != Obj::NONE {
                m.object(o);
            }
        }
        m.value(h.sink);
    },
    |h| h.bytes + 1024
);
/// The number of a context, or a TypeError.
pub(super) fn id_of(vm: &mut Vm, v: Value) -> Res<u32> {
    match vm.host_data::<Held>(v) {
        Some(h) => Ok(h.id),
        None => Err(vm.type_error("The context is no BaseAudioContext.")),
    }
}
fn this(vm: &mut Vm, c: &Call) -> Res<(u32, Obj)> {
    match (vm.host_data::<Held>(c.this), c.this.as_object()) {
        (Some(h), Some(o)) => Ok((h.id, o)),
        _ => illegal_this(vm),
    }
}
/// The same for one of the two kinds only.
fn of_kind(vm: &mut Vm, c: &Call, is_offline: bool) -> Res<(u32, Obj)> {
    let (id, o) = this(vm, c)?;
    if ctx(vm, id)?.offline.is_some() != is_offline {
        return illegal_this(vm);
    }
    Ok((id, o))
}
pub(super) fn set_bytes(vm: &mut Vm, o: Obj, bytes: usize) {
    if let Some(h) = vm.host_data_mut::<Held>(o.into()) {
        h.bytes = bytes;
    }
}
/// Something that a context has one of, made when it is first asked for.
fn one_of(
    vm: &mut Vm,
    c: &Call,
    place: fn(&mut Held) -> &mut Obj,
    make: fn(&mut Vm, u32, Obj) -> Obj,
) -> Res<Value> {
    let (id, context) = this(vm, c)?;
    let known = vm.host_data_mut::<Held>(c.this).map(|h| *place(h));
    if let Some(o) = known.filter(|o| *o != Obj::NONE) {
        return Ok(o.into());
    }
    let r = ctx(vm, id)?.realm;
    let o = vm.in_realm(r, |vm| make(vm, id, context));
    if let Some(h) = vm.host_data_mut::<Held>(c.this) {
        *place(h) = o;
    }
    Ok(o.into())
}

/// `createGain()` and the like, by the kind of node.
const PLAIN: [Tag; 12] = [
    Tag::Analyser,
    Tag::Biquad,
    Tag::Buffer,
    Tag::Constant,
    Tag::Convolver,
    Tag::Compressor,
    Tag::Gain,
    Tag::Tone,
    Tag::Panner,
    Tag::StereoPan,
    Tag::Shaper,
    Tag::Delay,
];
const fn plain(name: &'static str, i: u32) -> Method {
    op(name, 0, |vm, c| {
        let (_, o) = this(vm, c)?;
        let tag = PLAIN[c.data as usize];
        let options = match tag {
            Tag::Delay => one_option(vm, c, "maxDelayTime"),
            _ => Value::UNDEFINED,
        };
        node::create(vm, o, tag, options)
    })
    .with(i)
}
/// The first argument under the name that it has where a node is made with
/// `new`.
fn one_option(vm: &mut Vm, c: &Call, name: &str) -> Value {
    let v = c.arg(vm, 0);
    let o = conv::dict(vm, &[(name, v)]).into();
    vm.root(o)
}
static BASE: Interface = Interface {
    name: "BaseAudioContext",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("destination", |vm, c| {
            one_of(vm, c, |h| &mut h.destination, node::destination)
        }),
        ro("sampleRate", |vm, c| {
            let (id, _) = this(vm, c)?;
            Ok(Value::num(ctx(vm, id)?.rate))
        }),
        ro("currentTime", |vm, c| {
            let (id, _) = this(vm, c)?;
            let now = play::clock(vm, id)?;
            Ok(Value::num(ctx(vm, id)?.time(now)))
        }),
        ro("listener", |vm, c| {
            one_of(vm, c, |h| &mut h.listener, node::listener)
        }),
        ro("state", |vm, c| {
            let (id, _) = this(vm, c)?;
            let name = match ctx(vm, id)?.state {
                State::Suspended => "suspended",
                State::Running => "running",
                State::Closed => "closed",
            };
            Ok(vm.new_str(name))
        }),
        ro("renderQuantumSize", |vm, c| {
            let (id, _) = this(vm, c)?;
            Ok(Value::num(ctx(vm, id)?.block as f64))
        }),
        on("onstatechange"),
    ],
    methods: &[
        plain("createAnalyser", 0),
        plain("createBiquadFilter", 1),
        plain("createBufferSource", 2),
        plain("createConstantSource", 3),
        plain("createConvolver", 4),
        plain("createDynamicsCompressor", 5),
        plain("createGain", 6),
        plain("createOscillator", 7),
        plain("createPanner", 8),
        plain("createStereoPanner", 9),
        plain("createWaveShaper", 10),
        plain("createDelay", 11),
        op("createBuffer", 3, |vm, c| {
            this(vm, c)?;
            need(vm, c, 3)?;
            let (count, len, rate) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
            let count = conv::unsigned_long(vm, count)?;
            let len = conv::unsigned_long(vm, len)?;
            let rate = conv::float(vm, rate)?;
            buffer::create(vm, count, len, rate)
        }),
        op("createChannelMerger", 0, |vm, c| {
            let (_, o) = this(vm, c)?;
            let options = one_option(vm, c, "numberOfInputs");
            node::create(vm, o, Tag::Merger, options)
        }),
        op("createChannelSplitter", 0, |vm, c| {
            let (_, o) = this(vm, c)?;
            let options = one_option(vm, c, "numberOfOutputs");
            node::create(vm, o, Tag::Splitter, options)
        }),
        op("createIIRFilter", 2, |vm, c| {
            let (_, o) = this(vm, c)?;
            need(vm, c, 2)?;
            let all = [("feedforward", c.arg(vm, 0)), ("feedback", c.arg(vm, 1))];
            let options = conv::dict(vm, &all).into();
            vm.root(options);
            node::create(vm, o, Tag::Iir, options)
        }),
        op("createPeriodicWave", 2, |vm, c| {
            this(vm, c)?;
            need(vm, c, 2)?;
            let how = c.arg(vm, 2);
            let plain = conv::member_bool(vm, how, "disableNormalization", false)?;
            let all = [
                ("real", c.arg(vm, 0)),
                ("imag", c.arg(vm, 1)),
                ("disableNormalization", Value::bool(plain)),
            ];
            let options = conv::dict(vm, &all).into();
            vm.root(options);
            node::create_wave(vm, options)
        }),
        op("createScriptProcessor", 0, |vm, c| {
            let (_, o) = this(vm, c)?;
            let mut all = [None; 3];
            for (i, n) in all.iter_mut().enumerate() {
                let v = c.arg(vm, i);
                if !v.is_undefined() {
                    *n = Some(conv::unsigned_long(vm, v)?);
                }
            }
            node::create_script(vm, o, all)
        }),
        op("decodeAudioData", 1, |vm, c| {
            let r = super::decode::start(vm, c);
            promised(vm, r)
        }),
    ],
    ..INTERFACE
};
pub(super) fn known(vm: &mut Vm, c: &Call) -> Res<(u32, Obj)> {
    this(vm, c)
}

/// How many frames a block is to have.
fn block(vm: &mut Vm, options: Value, rate: f64) -> Res<usize> {
    let Some(v) = conv::member(vm, options, "renderSizeHint")? else {
        return Ok(BLOCK);
    };
    if v.as_num().is_none() {
        return match super::word(vm, v, &["default", "hardware"])? {
            Some(_) => Ok(BLOCK),
            None => Err(vm.type_error("There is no such 'renderSizeHint'.")),
        };
    }
    let n = conv::unsigned_long(vm, v)?;
    if n == 0 || f64::from(n) > (6.0 * rate).floor() {
        return Err(not_supported(vm, "No block has so many frames."));
    }
    Ok(n as usize)
}
fn bad_rate(vm: &mut Vm) -> kobo_js::Throw {
    not_supported(vm, "No sound has such a rate.")
}
struct Plan {
    rate: f64,
    block: usize,
    channels: usize,
    offline: Option<Offline>,
}
/// Makes the object of a context and what belongs to it.
fn make(vm: &mut Vm, c: &Call, i: &'static Interface, plan: Plan) -> Res<Value> {
    if audio(vm).all.len() >= super::MOST_CONTEXTS {
        // They go when nobody has them, and that may not have been looked at.
        vm.collect_garbage();
        super::tidy(vm);
        if audio(vm).all.len() >= super::MOST_CONTEXTS {
            return Err(not_supported(vm, "There are too many contexts."));
        }
    }
    let a = audio(vm);
    a.count += 1;
    let id = a.count;
    let held = Held {
        id,
        destination: Obj::NONE,
        listener: Obj::NONE,
        worklet: Obj::NONE,
        stats: Obj::NONE,
        sink: Value::NULL,
        bytes: 0,
    };
    let v = construct(vm, c, i, held)?;
    let object = v.as_object().expect("made just now");
    let listens = node::LISTENS.iter();
    let listens = listens.map(|s| Param::new(*s, plan.block)).collect();
    let graph = Graph::new(plan.rate, plan.block, plan.channels, listens);
    let new = Ctx {
        object,
        realm: vm.realm(),
        graph: Some(Box::new(graph)),
        state: State::Suspended,
        ended: false,
        frame: 0,
        rate: plan.rate,
        block: plan.block,
        objects: Default::default(),
        untidy: false,
        live: Live::default(),
        offline: plan.offline.map(Box::new),
        scope: None,
    };
    audio(vm).all.insert(id, new);
    Ok(v)
}
/// A window that is shown no more makes no context.
fn is_shown(vm: &mut Vm) -> Res<()> {
    let r = vm.realm();
    if crate::frame::is_live(page(vm), r) {
        return Ok(());
    }
    Err(bad_state(vm, "The window is shown no more."))
}
fn make_live(vm: &mut Vm, c: &Call) -> Res<Value> {
    let options = c.arg(vm, 0);
    if !options.is_nullish() && options.as_object().is_none() {
        return Err(vm.type_error("The options are not an object."));
    }
    if let Some(v) = conv::member(vm, options, "latencyHint")? {
        if v.as_num().is_some() {
            conv::double(vm, v)?;
        } else if super::word(vm, v, &["balanced", "interactive", "playback"])?.is_none() {
            return Err(vm.type_error("There is no such 'latencyHint'."));
        }
    }
    let rate = conv::member(vm, options, "sampleRate")?;
    let rate = rate.map(|v| conv::float(vm, v)).transpose()?;
    let sink = conv::member(vm, options, "sinkId")?;
    let sink = sink.map(|v| read_sink(vm, v)).transpose()?;
    is_shown(vm)?;
    let own = play::rate(vm);
    let block = block(vm, options, rate.unwrap_or(own))?;
    if rate.is_some_and(|r| !buffer::RATES.contains(&r)) {
        return Err(bad_rate(vm));
    }
    let plan = Plan {
        rate: rate.unwrap_or(own),
        block,
        channels: play::channels(vm).min(2),
        offline: None,
    };
    let v = make(vm, c, &CONTEXT, plan)?;
    match sink {
        Some(Sink::Strange) => {
            task::queue(vm, |vm, o| play::tell(vm, o, "error"), v);
            return Ok(v);
        }
        Some(Sink::None) => set_silent(vm, v),
        _ => {}
    }
    if play::may_start(vm) {
        task::queue(vm, play::start, v);
    }
    Ok(v)
}
static CONTEXT: Interface = Interface {
    name: "AudioContext",
    parent: Some(&BASE),
    make: Some((0, make_live)),
    attrs: &[
        ro("baseLatency", |vm, c| {
            let (id, _) = of_kind(vm, c, false)?;
            let c = ctx(vm, id)?;
            Ok(Value::num(c.block as f64 / c.rate))
        }),
        ro("outputLatency", |vm, c| {
            let (id, _) = of_kind(vm, c, false)?;
            let runs = ctx(vm, id)?.state == State::Running;
            let delay = play::delay(vm);
            Ok(Value::num(if runs { delay } else { 0.0 }))
        }),
        ro("playbackStats", |vm, c| {
            of_kind(vm, c, false)?;
            one_of(
                vm,
                c,
                |h| &mut h.stats,
                |vm, id, context| {
                    let s = Stats {
                        id,
                        context,
                        seen: None,
                    };
                    new_object(vm, &STATS, s)
                },
            )
        }),
        on("onerror"),
    ],
    methods: &[
        op("getOutputTimestamp", 0, |vm, c| {
            let (id, _) = of_kind(vm, c, false)?;
            let now = play::clock(vm, id)?;
            let c = ctx(vm, id)?;
            let (time, r) = (c.time(now), c.realm);
            let clock = vm.in_realm(r, |vm| crate::performance::now(page(vm)));
            let time = (time - play::delay(vm)).max(0.0);
            let all = [
                ("contextTime", Value::num(time)),
                ("performanceTime", Value::num(clock)),
            ];
            Ok(conv::dict(vm, &all).into())
        }),
        op("resume", 0, |vm, c| {
            let r = resume(vm, c);
            promised(vm, r)
        }),
        op("suspend", 0, |vm, c| {
            let r = suspend(vm, c);
            promised(vm, r)
        }),
        op("close", 0, |vm, c| {
            let r = close(vm, c);
            promised(vm, r)
        }),
        op("createMediaElementSource", 1, |vm, c| {
            let (_, o) = of_kind(vm, c, false)?;
            need(vm, c, 1)?;
            let options = one_option(vm, c, "mediaElement");
            node::create(vm, o, Tag::Element, options)
        }),
        op("createMediaStreamSource", 1, |vm, c| {
            let (_, o) = of_kind(vm, c, false)?;
            need(vm, c, 1)?;
            let options = one_option(vm, c, "mediaStream");
            node::create(vm, o, Tag::Stream, options)
        }),
        op("createMediaStreamTrackSource", 1, |vm, c| {
            let (_, o) = of_kind(vm, c, false)?;
            need(vm, c, 1)?;
            let options = one_option(vm, c, "mediaStreamTrack");
            node::create(vm, o, Tag::Track, options)
        }),
        op("createMediaStreamDestination", 0, |vm, c| {
            let (_, o) = of_kind(vm, c, false)?;
            node::create(vm, o, Tag::StreamOut, Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
/// Throws where a context is over, or its window.
fn is_open(vm: &mut Vm, id: u32) -> Res<()> {
    let c = ctx(vm, id)?;
    let (is_over, r) = (c.ended, c.realm);
    if is_over || !crate::frame::is_live(page(vm), r) {
        return Err(bad_state(vm, "The context is closed."));
    }
    Ok(())
}
fn promise(vm: &mut Vm) -> Obj {
    let p = vm.new_promise();
    vm.root(p.into());
    p
}
fn resume(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (id, o) = of_kind(vm, c, false)?;
    is_open(vm, id)?;
    let p = promise(vm);
    let live = &mut ctx(vm, id)?.live;
    live.by_script = false;
    live.wanted.push(p);
    let r = ctx(vm, id)?.realm;
    if vm.in_realm(r, play::may_start) {
        task::queue_in(vm, r, play::start, o.into());
    }
    Ok(p.into())
}
fn suspend(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (id, o) = of_kind(vm, c, false)?;
    is_open(vm, id)?;
    let p = promise(vm);
    let c = ctx(vm, id)?;
    c.live.by_script = true;
    c.live.waits.push(p);
    let r = c.realm;
    task::queue_in(vm, r, play::suspend, o.into());
    Ok(p.into())
}
fn close(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (id, o) = of_kind(vm, c, false)?;
    is_open(vm, id)?;
    let p = promise(vm);
    let c = ctx(vm, id)?;
    c.ended = true;
    c.live.closing = Some(p);
    let r = c.realm;
    task::queue_in(vm, r, play::close, o.into());
    Ok(p.into())
}

/// How well a context has kept up.
struct Stats {
    id: u32,
    context: Obj,
    /// What was read first, which is so until the script is done.
    seen: Option<[f64; 6]>,
}
host_data!(Stats, |s, m| {
    m.object(s.context);
});
const STATS_NAMES: [&str; 6] = [
    "underrunDuration",
    "underrunEvents",
    "totalDuration",
    "averageLatency",
    "minimumLatency",
    "maximumLatency",
];
static STATS: Interface = Interface {
    name: "AudioPlaybackStats",
    attrs: &[
        ro(STATS_NAMES[0], stat).with(0),
        ro(STATS_NAMES[1], stat).with(1),
        ro(STATS_NAMES[2], stat).with(2),
        ro(STATS_NAMES[3], stat).with(3),
        ro(STATS_NAMES[4], stat).with(4),
        ro(STATS_NAMES[5], stat).with(5),
    ],
    methods: &[
        // The latency is always the same, so that there is nothing to forget.
        op("resetLatency", 0, |vm, c| {
            stats(vm, c)?;
            Ok(Value::UNDEFINED)
        }),
        op("toJSON", 0, |vm, c| {
            let all = stats(vm, c)?;
            let all: Vec<(&str, Value)> = STATS_NAMES.into_iter().zip(all).collect();
            Ok(conv::dict(vm, &all).into())
        }),
    ],
    ..INTERFACE
};
fn forget(vm: &mut Vm, stats: Value) -> Res<()> {
    if let Some(s) = vm.host_data_mut::<Stats>(stats) {
        s.seen = None;
    }
    Ok(())
}
fn stats(vm: &mut Vm, c: &Call) -> Res<[Value; 6]> {
    let Some(s) = vm.host_data::<Stats>(c.this) else {
        return illegal_this(vm);
    };
    if let Some(all) = s.seen {
        return Ok(all.map(Value::num));
    }
    let id = s.id;
    // This is not the time of the page, which stands still all through a task.
    let r = ctx(vm, id)?.realm;
    let now = vm.in_realm(r, |vm| page(vm).time());
    let own = ctx(vm, id)?;
    let (time, rate) = (own.time(now), own.rate);
    let (missed, times) = (own.live.skipped as f64 / rate, own.live.skips);
    let delay = if time > 0.0 { play::delay(vm) } else { 0.0 };
    let all = [missed, f64::from(times), time, delay, delay, delay];
    if let Some(s) = vm.host_data_mut::<Stats>(c.this) {
        s.seen = Some(all);
    }
    task::microtask(vm, forget, c.this);
    Ok(all.map(Value::num))
}
fn stat(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(stats(vm, c)?[c.data as usize])
}

// ---- Where the sound goes ----

/// The program around the page plays all sound, and there is one way out.
enum Sink {
    Usual,
    /// Time goes on, and nothing is heard.
    None,
    Strange,
}
struct Silent;
crate::idl::plain_data!(Silent);
static SINK: Interface = Interface {
    name: "AudioSinkInfo",
    attrs: &[ro("type", |vm, c| match vm.host_data::<Silent>(c.this) {
        Some(_) => Ok(vm.new_str("none")),
        None => illegal_this(vm),
    })],
    ..INTERFACE
};
fn read_sink(vm: &mut Vm, v: Value) -> Res<Sink> {
    if v.as_object().is_some() {
        return match super::word_member(vm, v, "type", &["none"])? {
            Some(_) => Ok(Sink::None),
            None => Err(vm.type_error("The options need a 'type'.")),
        };
    }
    let is_usual = conv::text(vm, v)?.to_str().is_empty();
    Ok(if is_usual { Sink::Usual } else { Sink::Strange })
}
fn set_silent(vm: &mut Vm, context: Value) {
    let o = new_object(vm, &SINK, Silent);
    if let Some(h) = vm.host_data_mut::<Held>(context) {
        h.sink = o.into();
    }
}
/// Whether a page wants none of it to be heard.
pub(super) fn is_silent(vm: &mut Vm, id: u32) -> bool {
    let o = ctx(vm, id).map(|c| c.object);
    let h = o.ok().and_then(|o| vm.host_data::<Held>(o.into()));
    h.is_some_and(|h| !h.sink.is_null())
}
fn set_sink(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (id, o) = of_kind(vm, c, false)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let sink = read_sink(vm, v)?;
    is_open(vm, id)?;
    let is_none = matches!(sink, Sink::None);
    if matches!(sink, Sink::Strange) {
        let why = "There is no such way out for sound.";
        return Err(dom_error(vm, "NotFoundError", why));
    }
    let p = promise(vm);
    if is_silent(vm, id) == is_none {
        vm.resolve_promise(p, Value::UNDEFINED);
        return Ok(p.into());
    }
    let state = vm.new_array(vec![o.into(), p.into(), Value::bool(is_none)]);
    let r = ctx(vm, id)?.realm;
    task::queue_in(vm, r, change_sink, state.into());
    Ok(p.into())
}
fn change_sink(vm: &mut Vm, state: Value) -> Res<()> {
    let all = vm.collect(state)?;
    let &[o, p, is_none] = &all[..] else {
        return Ok(());
    };
    let Some(p) = p.as_object() else {
        return Ok(());
    };
    let id = id_of(vm, o)?;
    if let Err(e) = is_open(vm, id) {
        vm.reject_promise(p, e.0);
        return Ok(());
    }
    if vm.truthy(is_none) {
        set_silent(vm, o);
    } else if let Some(h) = vm.host_data_mut::<Held>(o) {
        h.sink = Value::NULL;
    }
    vm.resolve_promise(p, Value::UNDEFINED);
    task::queue(vm, |vm, o| play::tell(vm, o, "sinkchange"), o);
    Ok(())
}

// ---- Offline ----

static OFFLINE: Interface = Interface {
    name: "OfflineAudioContext",
    parent: Some(&BASE),
    make: Some((1, make_offline)),
    attrs: &[
        ro("length", |vm, c| {
            let (id, _) = of_kind(vm, c, true)?;
            let o = ctx(vm, id)?.offline.as_ref();
            let n = o.and_then(|o| o.length);
            Ok(n.map_or(Value::NULL, |n| Value::num(n as f64)))
        }),
        on("oncomplete"),
    ],
    methods: &[
        op("startRendering", 0, |vm, c| {
            let r = of_kind(vm, c, true).and_then(|(id, _)| {
                is_open(vm, id)?;
                let n = c.arg(vm, 0);
                let n = match n.is_nullish() {
                    true => None,
                    false => Some(conv::unsigned_long(vm, n)?),
                };
                offline::start(vm, id, n)
            });
            promised(vm, r)
        }),
        op("suspend", 1, |vm, c| {
            let r = of_kind(vm, c, true).and_then(|(id, _)| {
                need(vm, c, 1)?;
                let t = c.arg(vm, 0);
                let t = conv::double(vm, t)?;
                is_open(vm, id)?;
                offline::suspend(vm, id, t)
            });
            promised(vm, r)
        }),
        op("resume", 0, |vm, c| {
            let r = of_kind(vm, c, true).and_then(|(id, _)| {
                is_open(vm, id)?;
                offline::resume(vm, id)
            });
            promised(vm, r)
        }),
        op("close", 0, |vm, c| {
            let r = of_kind(vm, c, true).and_then(|(id, _)| {
                is_open(vm, id)?;
                offline::close(vm, id)
            });
            promised(vm, r)
        }),
    ],
    ..INTERFACE
};
fn make_offline(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (count, length, rate, options);
    if c.argc >= 3 {
        let all = [c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2)];
        count = conv::unsigned_long(vm, all[0])?;
        length = Some(conv::unsigned_long(vm, all[1])?);
        rate = conv::float(vm, all[2])?;
        options = Value::UNDEFINED;
    } else {
        options = c.arg(vm, 0);
        if options.as_object().is_none() {
            return Err(vm.type_error("The options are not an object."));
        }
        let n = conv::member(vm, options, "length")?;
        length = match n.filter(|n| !n.is_null()) {
            Some(n) => Some(conv::unsigned_long(vm, n)?),
            None => None,
        };
        let n = conv::member(vm, options, "numberOfChannels")?;
        count = n.map_or(Ok(1), |n| conv::unsigned_long(vm, n))?;
        let Some(r) = conv::member(vm, options, "sampleRate")? else {
            return Err(vm.type_error("The options need a 'sampleRate'."));
        };
        rate = conv::float(vm, r)?;
    }
    is_shown(vm)?;
    let Some(channels) = super::graph::channels(count).filter(|_| length != Some(0)) else {
        return Err(not_supported(
            vm,
            "No sound has so many channels or frames.",
        ));
    };
    if !buffer::RATES.contains(&rate) {
        return Err(bad_rate(vm));
    }
    let block = block(vm, options, rate)?;
    let plan = Plan {
        rate,
        block,
        channels,
        offline: Some(Offline::new(channels, length.map(u64::from))),
    };
    make(vm, c, &OFFLINE, plan)
}

pub(super) fn install(vm: &mut Vm) {
    let offline_only = page(vm).options.offline_audio_only;
    for i in [&BASE, &OFFLINE] {
        crate::idl::install(vm, i);
    }
    if !offline_only {
        crate::idl::install(vm, &CONTEXT);
        crate::idl::install(vm, &STATS);
    }
    if !crate::window::is_secure(vm) {
        return;
    }
    let base = crate::idl::install(vm, &BASE);
    let worklet = ro("audioWorklet", |vm, c| {
        one_of(vm, c, |h| &mut h.worklet, super::worklet::object)
    });
    members(vm, base, &[worklet], &[]);
    if offline_only {
        return;
    }
    crate::idl::install(vm, &SINK);
    let own = crate::idl::install(vm, &CONTEXT);
    let sink = ro("sinkId", |vm, c| {
        let (id, _) = of_kind(vm, c, false)?;
        if !is_silent(vm, id) {
            return Ok(vm.new_str(""));
        }
        let h = vm.host_data::<Held>(c.this);
        Ok(h.map_or(Value::NULL, |h| h.sink))
    });
    let set = op("setSinkId", 1, |vm, c| {
        let r = set_sink(vm, c);
        promised(vm, r)
    });
    members(vm, own, &[sink, on("onsinkchange")], &[set]);
}
