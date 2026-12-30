//! `MediaSource`: a film that a script puts together from pieces it has
//! fetched itself, which is how most sites with many films send them.
//!
//! A piece is taken apart here, see [`mp4`], and its pictures and sounds go to
//! the program that shows the film, each with its time. What stays is a note of
//! which times are there: scripts look at that to know what to fetch next.
//!
//! Only for a program that shows films. In any other, [`crate::media`] finds
//! the same names in `stream/none.rs`, and pages find no `MediaSource`.

pub mod mp4;

use crate::conv;
use crate::error::dom_error;
use crate::event::{fire, Target, EVENT_TARGET, QUIET};
use crate::handler::on;
use crate::idl::{construct, illegal_this, new_object, op, ro, rw, Interface, INTERFACE};
use crate::page::{page, Part as PagePart};
use crate::sound::{Moment, Sound, Stream};
use crate::streams::{host_data, of};
use crate::task::queue_for;
use kobo_dom::NodeId;
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use mp4::{Part, Reader, Sample, Sort, Track};
use std::any::Any;
use std::collections::HashMap;

/// A second, in the units that times are kept in here.
const SECOND: f64 = 1e9;
/// How much of a film a script may have ready, of pictures and of sound.
const PICTURES: usize = 192 << 20;
const SOUNDS: usize = 24 << 20;
/// What has been seen so long ago, in seconds, makes room for more.
const SEEN: f64 = 12.0;
/// A hole that is shorter than this is none: tracks do not begin and end on the
/// same moment.
const HOLE: i64 = 90_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Closed,
    Open,
    Ended,
}
struct Source {
    state: State,
    node: Option<NodeId>,
    length: f64,
    /// Where a film that is still being made can be gone to.
    live: Option<(f64, f64)>,
    buffers: Vec<Obj>,
    list: Obj,
    active: Obj,
}
host_data!(Source, |s, m| {
    s.buffers.iter().for_each(|&b| m.object(b));
    m.object(s.list);
    m.object(s.active);
});

struct Buffer {
    /// Nothing once it was taken out.
    source: Option<Obj>,
    reader: Reader,
    updating: bool,
    /// Counts what was begun, so that what was called off does not go on.
    turn: u32,
    waiting: Vec<u8>,
    /// This stretch is to go, in place of a piece to come.
    cut: Option<(f64, f64)>,
    /// Pieces follow each other whatever they say of their time.
    in_order: bool,
    offset: i64,
    group: Option<i64>,
    group_end: i64,
    window: (f64, f64),
    lanes: Vec<Lane>,
}
host_data!(
    Buffer,
    |s, m| {
        if let Some(o) = s.source {
            m.object(o);
        }
    },
    |s| 300 + s.waiting.len() + s.lanes.iter().map(|l| l.kept.len() * 40).sum::<usize>()
);
/// One track, whatever quality its pieces are of.
struct Lane {
    /// What the program knows it by.
    id: u32,
    track: Track,
    /// Another description than the program was given last.
    is_new: bool,
    needs_key: bool,
    /// When the last one was decoded and how long it lasts.
    last: Option<(i64, i64)>,
    /// Up to where this run of pieces goes.
    end: Option<i64>,
    /// In the order in which they are decoded.
    kept: Vec<Kept>,
    size: usize,
    there: Vec<(i64, i64)>,
}
/// Samples that follow each other, with where their bytes are and what of them
/// is locked.
type Run = Vec<(Kept, std::ops::Range<usize>, Option<Vec<u8>>)>;
#[derive(Clone, Copy)]
struct Kept {
    decoded: i64,
    from: i64,
    to: i64,
    size: u32,
    key: bool,
}

/// The addresses that scripts have made for theirs.
#[derive(Default)]
struct Sources {
    of: HashMap<String, Obj>,
    last: u32,
}
impl PagePart for Sources {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.of.values().for_each(|&o| m.object(o));
    }
}

// ---- What a script sees ----

pub static MEDIA_SOURCE: Interface = Interface {
    name: "MediaSource",
    parent: Some(&EVENT_TARGET),
    make: Some((0, |vm, c| {
        let list = new_object(vm, &LIST, List(0));
        let active = new_object(vm, &LIST, List(0));
        let s = Source {
            state: State::Closed,
            node: None,
            length: f64::NAN,
            live: None,
            buffers: Vec::new(),
            list,
            active,
        };
        construct(vm, c, &MEDIA_SOURCE, s)
    })),
    attrs: &[
        ro("sourceBuffers", |vm, c| Ok(source(vm, c)?.1.list.into())),
        ro("activeSourceBuffers", |vm, c| {
            Ok(source(vm, c)?.1.active.into())
        }),
        ro("readyState", |vm, c| {
            let state = match source(vm, c)?.1.state {
                State::Closed => "closed",
                State::Open => "open",
                State::Ended => "ended",
            };
            Ok(vm.new_str(state))
        }),
        rw(
            "duration",
            |vm, c| Ok(Value::num(source(vm, c)?.1.length)),
            set_length,
        ),
        on("onsourceopen"),
        on("onsourceended"),
        on("onsourceclose"),
    ],
    methods: &[
        op("addSourceBuffer", 1, add),
        op("removeSourceBuffer", 1, remove_buffer),
        op("endOfStream", 0, end_of_stream),
        op("setLiveSeekableRange", 2, |vm, c| {
            let (o, _) = open(vm, c)?;
            let (from, to) = (number(vm, c, 0)?, number(vm, c, 1)?);
            if from < 0.0 || from > to {
                return Err(vm.type_error("The stretch ends before it begins."));
            }
            of::<Source>(vm, o).live = Some((from, to));
            Ok(Value::UNDEFINED)
        }),
        op("clearLiveSeekableRange", 0, |vm, c| {
            open(vm, c)?.1.live = None;
            Ok(Value::UNDEFINED)
        }),
    ],
    statics: &[op("isTypeSupported", 1, |vm, c| {
        let kind = c.arg(vm, 0);
        let kind = conv::text(vm, kind)?.to_str();
        Ok(Value::bool(crate::sound::can_stream(&kind)))
    })],
    ..INTERFACE
};
/// So many of them are in it, each under its number.
struct List(usize);
host_data!(List, |_s, _m| {});
static LIST: Interface = Interface {
    name: "SourceBufferList",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("length", |vm, c| match vm.host_data::<List>(c.this) {
            Some(l) => Ok(Value::from_usize(l.0)),
            None => illegal_this(vm),
        }),
        on("onaddsourcebuffer"),
        on("onremovesourcebuffer"),
    ],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};
static BUFFER: Interface = Interface {
    name: "SourceBuffer",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        rw(
            "mode",
            |vm, c| {
                let in_order = buffer(vm, c)?.1.in_order;
                Ok(vm.new_str(if in_order { "sequence" } else { "segments" }))
            },
            |vm, c| {
                let v = c.arg(vm, 0);
                let v = conv::text(vm, v)?.to_str();
                let (o, _) = ready(vm, c)?;
                reopen(vm, o);
                let b = of::<Buffer>(vm, o);
                match &*v {
                    "sequence" => {
                        b.in_order = true;
                        b.group = Some(b.group_end);
                    }
                    "segments" => b.in_order = false,
                    _ => {}
                }
                Ok(Value::UNDEFINED)
            },
        ),
        ro("updating", |vm, c| {
            Ok(Value::bool(buffer(vm, c)?.1.updating))
        }),
        ro("buffered", |vm, c| {
            let (o, b) = buffer(vm, c)?;
            if b.source.is_none() {
                return Err(dom_error(vm, "InvalidStateError", GONE));
            }
            let there = there(vm, o);
            Ok(crate::media::stretches(vm, seconds(&there)))
        }),
        rw(
            "timestampOffset",
            |vm, c| Ok(Value::num(buffer(vm, c)?.1.offset as f64 / SECOND)),
            |vm, c| {
                let to = number(vm, c, 0)?;
                let (o, _) = ready(vm, c)?;
                reopen(vm, o);
                let b = of::<Buffer>(vm, o);
                b.offset = (to * SECOND).round() as i64;
                if b.in_order {
                    b.group = Some(b.offset);
                }
                Ok(Value::UNDEFINED)
            },
        ),
        rw(
            "appendWindowStart",
            |vm, c| Ok(Value::num(buffer(vm, c)?.1.window.0)),
            |vm, c| {
                let to = number(vm, c, 0)?;
                let (_, b) = ready(vm, c)?;
                if to < 0.0 || to >= b.window.1 {
                    return Err(vm.type_error("The window would end before it begins."));
                }
                b.window.0 = to;
                Ok(Value::UNDEFINED)
            },
        ),
        rw(
            "appendWindowEnd",
            |vm, c| Ok(Value::num(buffer(vm, c)?.1.window.1)),
            |vm, c| {
                let to = c.arg(vm, 0);
                let to = vm.to_number(to)?;
                let (_, b) = ready(vm, c)?;
                if to.is_nan() || to <= b.window.0 {
                    return Err(vm.type_error("The window would end before it begins."));
                }
                b.window.1 = to;
                Ok(Value::UNDEFINED)
            },
        ),
        on("onupdatestart"),
        on("onupdate"),
        on("onupdateend"),
        on("onerror"),
        on("onabort"),
    ],
    methods: &[
        op("appendBuffer", 1, append),
        op("abort", 0, abort),
        op("remove", 2, remove),
        op("changeType", 1, |vm, c| {
            let kind = c.arg(vm, 0);
            let kind = conv::text(vm, kind)?.to_str();
            let (o, _) = ready(vm, c)?;
            if !crate::sound::can_stream(&kind) {
                return Err(dom_error(vm, "NotSupportedError", "Nobody here knows it."));
            }
            reopen(vm, o);
            of::<Buffer>(vm, o).reader = Reader::default();
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
const GONE: &str = "It belongs to no film any more.";
const BUSY: &str = "It is still at the piece before.";
const SHUT: &str = "The film is not open.";

pub fn install(vm: &mut Vm) {
    for i in [&MEDIA_SOURCE, &LIST, &BUFFER] {
        crate::idl::install(vm, i);
    }
}
fn source<'a>(vm: &'a mut Vm, c: &Call) -> Res<(Obj, &'a mut Source)> {
    match is(vm, c.this) {
        Some(o) => Ok((o, of(vm, o))),
        None => illegal_this(vm),
    }
}
/// The same, for what may only be done while it is open.
fn open<'a>(vm: &'a mut Vm, c: &Call) -> Res<(Obj, &'a mut Source)> {
    let (o, s) = source(vm, c)?;
    if s.state != State::Open {
        return Err(dom_error(vm, "InvalidStateError", SHUT));
    }
    Ok((o, of(vm, o)))
}
fn buffer<'a>(vm: &'a mut Vm, c: &Call) -> Res<(Obj, &'a mut Buffer)> {
    match crate::streams::is::<Buffer>(vm, c.this) {
        Some(o) => Ok((o, of(vm, o))),
        None => illegal_this(vm),
    }
}
/// One that is in use and has nothing to do.
fn ready<'a>(vm: &'a mut Vm, c: &Call) -> Res<(Obj, &'a mut Buffer)> {
    let (o, b) = buffer(vm, c)?;
    let why = match (b.source.is_none(), b.updating) {
        (true, _) => GONE,
        (_, true) => BUSY,
        _ => return Ok((o, of(vm, o))),
    };
    Err(dom_error(vm, "InvalidStateError", why))
}
fn number(vm: &mut Vm, c: &Call, at: usize) -> Res<f64> {
    let v = c.arg(vm, at);
    conv::double(vm, v)
}
/// An event for one of these, once the script is done.
fn tell(vm: &mut Vm, o: Obj, kind: &'static str) {
    let kind = vm.new_str(kind);
    vm.root(kind);
    let job = vm.new_array(vec![o.into(), kind]);
    queue_for(
        vm,
        o,
        |vm, v| {
            let v = vm.collect(v)?;
            let kind = vm.to_text(v[1])?;
            match v[0].as_object() {
                Some(o) => fire(vm, Target::Obj(o), &kind, QUIET).map(|_| ()),
                None => Ok(()),
            }
        },
        job.into(),
    );
}
fn says(vm: &mut Vm, o: Obj, what: Stream) {
    if let Some(node) = of::<Source>(vm, o).node {
        let what = Sound::Stream { node, what };
        crate::ask::ask(vm, crate::ask::Ask::Sound(what));
    }
}

// ---- The film ----

fn add(vm: &mut Vm, c: &Call) -> Res<Value> {
    let kind = c.arg(vm, 0);
    let kind = conv::text(vm, kind)?.to_str();
    source(vm, c)?;
    if kind.is_empty() {
        return Err(vm.type_error("It has to be of some kind."));
    }
    if !crate::sound::can_stream(&kind) {
        let why = "Nothing of this kind can be played here.";
        return Err(dom_error(vm, "NotSupportedError", why));
    }
    let (o, s) = open(vm, c)?;
    if s.buffers.len() >= 8 {
        let why = "A film has no more parts than this.";
        return Err(dom_error(vm, "QuotaExceededError", why));
    }
    let b = Buffer {
        source: Some(o),
        reader: Reader::default(),
        updating: false,
        turn: 0,
        waiting: Vec::new(),
        cut: None,
        in_order: false,
        offset: 0,
        group: None,
        group_end: 0,
        window: (0.0, f64::INFINITY),
        lanes: Vec::new(),
    };
    let b = new_object(vm, &BUFFER, b);
    let s = of::<Source>(vm, o);
    s.buffers.push(b);
    let (list, active) = (s.list, s.active);
    listed(vm, o);
    tell(vm, list, "addsourcebuffer");
    tell(vm, active, "addsourcebuffer");
    Ok(b.into())
}
/// Writes down in both lists what is in them.
fn listed(vm: &mut Vm, o: Obj) {
    let s = of::<Source>(vm, o);
    let (all, lists) = (s.buffers.clone(), [s.list, s.active]);
    for list in lists {
        let had = std::mem::replace(&mut of::<List>(vm, list).0, all.len());
        for at in 0..had.max(all.len()) {
            let name = at.to_string();
            let key = vm.intern(&name);
            let _ = vm.delete(list, key);
            if let Some(&b) = all.get(at) {
                vm.def_value(list, &name, b.into(), attr::E | attr::C);
            }
        }
    }
}
fn remove_buffer(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, _) = source(vm, c)?;
    let v = c.arg(vm, 0);
    let b = crate::streams::is::<Buffer>(vm, v);
    let s = of::<Source>(vm, o);
    let Some(at) = b.and_then(|b| s.buffers.iter().position(|&x| x == b)) else {
        return Err(dom_error(
            vm,
            "NotFoundError",
            "It is not one of this film.",
        ));
    };
    let b = s.buffers.remove(at);
    let (list, active) = (s.list, s.active);
    call_off(vm, b);
    let lanes = std::mem::take(&mut of::<Buffer>(vm, b).lanes);
    for l in lanes {
        says(vm, o, Stream::Gone(l.id));
    }
    of::<Buffer>(vm, b).source = None;
    listed(vm, o);
    tell(vm, active, "removesourcebuffer");
    tell(vm, list, "removesourcebuffer");
    Ok(Value::UNDEFINED)
}
fn set_length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, _) = source(vm, c)?;
    let v = c.arg(vm, 0);
    let to = vm.to_number(v)?;
    if to.is_nan() || to < 0.0 {
        return Err(vm.type_error("A film is not shorter than nothing."));
    }
    open(vm, c)?;
    if is_busy(vm, o) {
        return Err(dom_error(vm, "InvalidStateError", BUSY));
    }
    let end = end_of(vm, o);
    if to < end {
        let why = "There is more of it than that. Remove it first.";
        return Err(dom_error(vm, "InvalidStateError", why));
    }
    lasts(vm, o, to);
    Ok(Value::UNDEFINED)
}
fn is_busy(vm: &mut Vm, o: Obj) -> bool {
    let all = of::<Source>(vm, o).buffers.clone();
    all.into_iter().any(|b| of::<Buffer>(vm, b).updating)
}
/// The last moment that anything is there for.
fn end_of(vm: &mut Vm, o: Obj) -> f64 {
    let all = of::<Source>(vm, o).buffers.clone();
    let mut end = 0;
    for b in all {
        for l in &of::<Buffer>(vm, b).lanes {
            end = end.max(l.there.last().map_or(0, |t| t.1));
        }
    }
    end as f64 / SECOND
}
fn lasts(vm: &mut Vm, o: Obj, length: f64) {
    let s = of::<Source>(vm, o);
    if s.length == length {
        return;
    }
    s.length = length;
    let node = s.node;
    says(vm, o, Stream::Length(length));
    if let Some(n) = node {
        crate::media::stream_changed(vm, n);
    }
}
fn end_of_stream(vm: &mut Vm, c: &Call) -> Res<Value> {
    let why = c.arg(vm, 0);
    let why = match why.is_undefined() {
        true => None,
        false => Some(conv::text(vm, why)?.to_str()),
    };
    if let Some(w) = why
        .as_deref()
        .filter(|w| !matches!(*w, "network" | "decode"))
    {
        return Err(vm.type_error(&format!("'{w}' is no way for a film to end.")));
    }
    let (o, _) = open(vm, c)?;
    if is_busy(vm, o) {
        return Err(dom_error(vm, "InvalidStateError", BUSY));
    }
    ends(vm, o, why.is_some());
    Ok(Value::UNDEFINED)
}
fn ends(vm: &mut Vm, o: Obj, failed: bool) {
    let s = of::<Source>(vm, o);
    s.state = State::Ended;
    let node = s.node;
    tell(vm, o, "sourceended");
    if failed {
        if let Some(n) = node {
            crate::media::stream_failed(vm, n);
        }
        return;
    }
    let end = end_of(vm, o);
    lasts(vm, o, end);
    says(vm, o, Stream::Whole(true));
    if let Some(n) = node {
        crate::media::stream_changed(vm, n);
    }
}
/// More follows for a film that had been said to be over.
fn reopen(vm: &mut Vm, b: Obj) {
    let Some(o) = of::<Buffer>(vm, b).source else {
        return;
    };
    let s = of::<Source>(vm, o);
    if s.state == State::Ended {
        s.state = State::Open;
        tell(vm, o, "sourceopen");
        says(vm, o, Stream::Whole(false));
    }
}

// ---- The pieces ----

fn append(vm: &mut Vm, c: &Call) -> Res<Value> {
    buffer(vm, c)?;
    let v = c.arg(vm, 0);
    let Some(bytes) = crate::streams::buffer::source(vm, v)? else {
        return Err(vm.type_error("The value is not of type 'BufferSource'."));
    };
    let (o, _) = ready(vm, c)?;
    reopen(vm, o);
    if !has_room(vm, o, bytes.len()) {
        let why = "There is no room for more of the film. Remove some of it.";
        return Err(dom_error(vm, "QuotaExceededError", why));
    }
    let b = of::<Buffer>(vm, o);
    b.waiting = bytes;
    begin(vm, o);
    Ok(Value::UNDEFINED)
}
/// Goes on after the script with what waits, as `updating` says.
fn begin(vm: &mut Vm, o: Obj) {
    let b = of::<Buffer>(vm, o);
    b.updating = true;
    b.turn += 1;
    let turn = Value::from_u32(b.turn);
    tell(vm, o, "updatestart");
    let job = vm.new_array(vec![o.into(), turn]);
    queue_for(
        vm,
        o,
        |vm, v| {
            let v = vm.collect(v)?;
            let Some(o) = v[0].as_object() else {
                return Ok(());
            };
            let b = of::<Buffer>(vm, o);
            if !b.updating || Value::from_u32(b.turn) != v[1] {
                return Ok(());
            }
            let source = b.source;
            let went = match b.cut.take() {
                Some((from, to)) => {
                    cut(vm, o, from, to);
                    Ok(())
                }
                None => take(vm, o),
            };
            of::<Buffer>(vm, o).updating = false;
            tell(vm, o, if went.is_ok() { "update" } else { "error" });
            tell(vm, o, "updateend");
            match source {
                Some(s) if went.is_err() => ends(vm, s, true),
                Some(s) => {
                    if let Some(n) = of::<Source>(vm, s).node {
                        crate::media::stream_changed(vm, n);
                    }
                }
                None => {}
            }
            Ok(())
        },
        job.into(),
    );
}
/// Stops what is under way for one, if anything is.
fn call_off(vm: &mut Vm, o: Obj) {
    let b = of::<Buffer>(vm, o);
    b.waiting = Vec::new();
    b.cut = None;
    if std::mem::take(&mut b.updating) {
        tell(vm, o, "abort");
        tell(vm, o, "updateend");
    }
}
fn abort(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (o, b) = buffer(vm, c)?;
    let (source, is_cutting) = (b.source, b.cut.is_some());
    let is_open = source.is_some_and(|s| of::<Source>(vm, s).state == State::Open);
    if !is_open || is_cutting {
        let why = if is_open { BUSY } else { SHUT };
        return Err(dom_error(vm, "InvalidStateError", why));
    }
    call_off(vm, o);
    let b = of::<Buffer>(vm, o);
    b.reader.reset();
    b.window = (0.0, f64::INFINITY);
    if b.in_order {
        b.group = Some(b.group_end);
    }
    b.lanes.iter_mut().for_each(Lane::starts_anew);
    Ok(Value::UNDEFINED)
}
fn remove(vm: &mut Vm, c: &Call) -> Res<Value> {
    let from = number(vm, c, 0)?;
    let to = c.arg(vm, 1);
    let to = vm.to_number(to)?;
    let (o, b) = ready(vm, c)?;
    let source = b.source.expect("it is in use");
    let length = of::<Source>(vm, source).length;
    if from < 0.0 || from > length || length.is_nan() || to.is_nan() || to <= from {
        return Err(vm.type_error("The film has no such stretch."));
    }
    reopen(vm, o);
    of::<Buffer>(vm, o).cut = Some((from, to));
    begin(vm, o);
    Ok(Value::UNDEFINED)
}
fn cut(vm: &mut Vm, o: Obj, from: f64, to: f64) {
    let ns = |x: f64| (x * SECOND) as i64;
    let b = of::<Buffer>(vm, o);
    let Some(source) = b.source else { return };
    let gone: Vec<Stream> = b
        .lanes
        .iter_mut()
        .flat_map(|l| l.cut(ns(from), ns(to)))
        .collect();
    gone.into_iter().for_each(|g| says(vm, source, g));
}
/// Whether so much more may be kept, after what was seen long ago has gone.
fn has_room(vm: &mut Vm, o: Obj, more: usize) -> bool {
    let full = |b: &Buffer| {
        let pictures = b.lanes.iter().any(|l| l.track.sort == Sort::Picture);
        let has: usize = b.lanes.iter().map(|l| l.size).sum();
        has > 0 && has + more > if pictures { PICTURES } else { SOUNDS }
    };
    if !full(of(vm, o)) {
        return true;
    }
    let source = of::<Buffer>(vm, o).source.expect("it is in use");
    if let Some(n) = of::<Source>(vm, source).node {
        let now = crate::media::now(vm, n) - SEEN;
        // Not from the middle of what is seen: up to the last whole picture.
        let last = |l: &Lane| {
            let before = l.kept.iter().filter(|k| k.key).map(|k| k.from);
            before.take_while(|&f| f as f64 / SECOND <= now).last()
        };
        let lanes = &of::<Buffer>(vm, o).lanes;
        let to = lanes.iter().filter_map(last).min();
        if let Some(to) = to.filter(|&t| t > 0) {
            cut(vm, o, 0.0, to as f64 / SECOND);
        }
    }
    !full(of(vm, o))
}

/// Takes in what a script has given.
fn take(vm: &mut Vm, o: Obj) -> Result<(), mp4::Broken> {
    let b = of::<Buffer>(vm, o);
    let Some(source) = b.source else {
        return Ok(());
    };
    let bytes = std::mem::take(&mut b.waiting);
    for part in b.reader.feed(&bytes)? {
        match part {
            Part::Tracks(all) => tracks(vm, o, all)?,
            Part::Samples {
                track,
                samples,
                locks,
                bytes,
            } => {
                let b = of::<Buffer>(vm, o);
                let news = b.samples(track, &samples, &locks, &bytes);
                news.into_iter().for_each(|n| says(vm, source, n));
            }
        }
    }
    Ok(())
}
fn tracks(vm: &mut Vm, o: Obj, all: Vec<Track>) -> Result<(), mp4::Broken> {
    let locks: Vec<mp4::Lock> = all.iter().filter_map(|t| t.lock.clone()).collect();
    if !locks.is_empty() {
        if !cfg!(feature = "locked") {
            return Err(mp4::Broken("it is locked"));
        }
        #[cfg(feature = "locked")]
        if let Some(source) = of::<Buffer>(vm, o).source {
            if let Some(n) = of::<Source>(vm, source).node {
                locks.iter().for_each(|l| crate::locked::found(vm, n, l));
            }
        }
    }
    let b = of::<Buffer>(vm, o);
    if b.lanes.is_empty() {
        for track in all {
            let sources = page(vm).part::<Sources>();
            sources.last += 1;
            let id = sources.last;
            of::<Buffer>(vm, o).lanes.push(Lane {
                id,
                track,
                is_new: true,
                needs_key: true,
                last: None,
                end: None,
                kept: Vec::new(),
                size: 0,
                there: Vec::new(),
            });
        }
        // The player for locked films has to know all there is of it before it
        // begins.
        let lanes = &mut of::<Buffer>(vm, o).lanes;
        let locked = lanes.iter_mut().filter(|l| l.track.lock.is_some());
        let news: Vec<Stream> = locked.filter_map(Lane::news).collect();
        if let Some(source) = of::<Buffer>(vm, o).source {
            news.into_iter().for_each(|n| says(vm, source, n));
        }
        return Ok(());
    }
    // The same film in another quality, so there are as many of each sort.
    if all.len() != b.lanes.len() {
        return Err(mp4::Broken("the film has other tracks now"));
    }
    let mut left: Vec<Option<Track>> = all.into_iter().map(Some).collect();
    for l in &mut b.lanes {
        let same = |t: &&mut Option<Track>| t.as_ref().is_some_and(|t| t.sort == l.track.sort);
        let next = left.iter_mut().find(same).and_then(Option::take);
        let next = next.ok_or(mp4::Broken("the film has other tracks now"))?;
        l.is_new |= next != l.track;
        l.track = next;
        l.starts_anew();
    }
    Ok(())
}

impl Buffer {
    /// Puts samples in their place, and says what the program has to know.
    fn samples(
        &mut self,
        track: u32,
        samples: &[Sample],
        locks: &[Vec<u8>],
        bytes: &[u8],
    ) -> Vec<Stream> {
        let mut news = Vec::new();
        let Some(at) = self.lanes.iter().position(|l| l.track.id == track) else {
            return news;
        };
        let scale = i128::from(self.lanes[at].track.scale);
        let ns = |t: i64| (i128::from(t) * 1_000_000_000 / scale) as i64;
        let window = (
            self.window.0 * SECOND,
            self.window.1 * SECOND, // may have no end
        );
        // Those that follow each other without a break, with their bytes.
        let mut run: Run = Vec::new();
        let mut from = 0;
        for (i, s) in samples.iter().enumerate() {
            let place = from..from + s.size as usize;
            from = place.end;
            let lasts = ns(s.decoded + i64::from(s.lasts)) - ns(s.decoded);
            let (decoded, shown) = (ns(s.decoded), ns(s.shown));
            if self.in_order {
                if let Some(start) = self.group.take() {
                    self.offset = start - shown;
                    self.group_end = start;
                    self.lanes.iter_mut().for_each(|l| l.needs_key = true);
                }
            }
            let jumps = |offset: i64, l: &Lane| {
                l.last.is_some_and(|(t, long)| {
                    let d = decoded + offset;
                    d < t || d - t > 2 * long.max(lasts)
                })
            };
            if jumps(self.offset, &self.lanes[at]) {
                self.lanes[at].put(&mut run, bytes, &mut news);
                self.lanes.iter_mut().for_each(Lane::starts_anew);
                if self.in_order {
                    self.offset = self.group_end - shown;
                }
            }
            let l = &mut self.lanes[at];
            let (decoded, shown) = (decoded + self.offset, shown + self.offset);
            let k = Kept {
                decoded,
                from: shown,
                to: shown + lasts,
                size: s.size,
                key: s.key,
            };
            l.last = Some((decoded, lasts));
            self.group_end = self.group_end.max(k.to);
            // Half a sample too early is no reason to begin with a hole.
            let early = (k.from + lasts / 2) as f64;
            if early < window.0 || k.to as f64 > window.1 {
                l.needs_key = true;
                continue;
            }
            if l.needs_key && !k.key {
                continue;
            }
            l.needs_key = false;
            run.push((k, place, locks.get(i).cloned()));
        }
        self.lanes[at].put(&mut run, bytes, &mut news);
        news
    }
}
impl Lane {
    /// How its pieces are to be decoded, if the program does not know it yet.
    fn news(&mut self) -> Option<Stream> {
        std::mem::take(&mut self.is_new).then(|| Stream::Track {
            lane: self.id,
            is_picture: self.track.sort == Sort::Picture,
            codec: self.track.codec,
            entry: self.track.entry.clone(),
            size: self.track.size,
            scale: self.track.scale,
            key: self.track.lock.as_ref().map(|l| l.key),
        })
    }
    /// What comes next has nothing to do with what was before.
    fn starts_anew(&mut self) {
        self.needs_key = true;
        self.last = None;
        self.end = None;
    }
    /// Takes a run in, in place of what was there for the same time.
    fn put(&mut self, run: &mut Run, bytes: &[u8], news: &mut Vec<Stream>) {
        let run = std::mem::take(run);
        let (Some(first), Some(to)) = (run.first(), run.iter().map(|r| r.0.to).max()) else {
            return;
        };
        let decoded = first.0.decoded;
        let begins = run.iter().map(|r| r.0.from).min().unwrap_or(0);
        let from = self.end.filter(|&e| e <= begins).unwrap_or(begins);
        // Times are rounded. What begins together with it goes, and what begins
        // where it ends stays.
        news.extend(self.cut(from - 1000, to - 1000));
        self.end = self.end.max(Some(to));
        news.extend(self.news());
        let mut out = Vec::with_capacity(run.iter().map(|r| r.1.len()).sum());
        let mut samples = Vec::with_capacity(run.len());
        let locks = run.iter().filter_map(|r| r.2.clone()).collect();
        for (k, place, _) in &run {
            out.extend_from_slice(&bytes[place.clone()]);
            samples.push(Moment {
                decoded: k.decoded,
                shown: k.from,
                lasts: k.to - k.from,
                size: k.size,
                key: k.key,
            });
        }
        self.size += out.len();
        let at = self.kept.partition_point(|k| k.decoded < decoded);
        self.kept.splice(at..at, run.into_iter().map(|r| r.0));
        news.push(Stream::Samples {
            lane: self.id,
            samples,
            locks,
            bytes: out,
        });
        self.look();
    }
    /// Takes out what is shown in a stretch, with everything that depends on it.
    fn cut(&mut self, from: i64, to: i64) -> Vec<Stream> {
        let mut gone: Vec<(i64, i64)> = Vec::new();
        let is_in = |k: &Kept| k.from >= from && k.from < to;
        if !self.kept.iter().any(is_in) {
            return Vec::new();
        }
        let mut goes = false;
        let (id, size) = (self.id, &mut self.size);
        let mut span: Option<(i64, i64)> = None;
        self.kept.retain(|k| {
            goes = is_in(k) || goes && !k.key;
            match (goes, &mut span) {
                (true, None) => span = Some((k.decoded, k.decoded)),
                (true, Some(s)) => s.1 = k.decoded,
                (false, s) => gone.extend(s.take()),
            }
            if goes {
                *size -= k.size as usize;
            }
            !goes
        });
        gone.extend(span);
        self.look();
        let cut = |(from, to)| Stream::Cut { lane: id, from, to };
        gone.into_iter().map(cut).collect()
    }
    /// Finds the stretches that are there without a hole.
    fn look(&mut self) {
        let mut all: Vec<(i64, i64)> = self.kept.iter().map(|k| (k.from, k.to)).collect();
        all.sort_unstable();
        self.there.clear();
        for (from, to) in all {
            match self.there.last_mut() {
                Some(last) if from <= last.1 + HOLE => last.1 = last.1.max(to),
                _ => self.there.push((from, to)),
            }
        }
    }
}

// ---- What is there ----

type Stretches = Vec<(i64, i64)>;
fn both(a: &Stretches, b: &Stretches) -> Stretches {
    let mut out = Vec::new();
    for x in a {
        for y in b {
            let both = (x.0.max(y.0), x.1.min(y.1));
            if both.0 < both.1 {
                out.push(both);
            }
        }
    }
    out
}
fn seconds(all: &Stretches) -> Vec<(f64, f64)> {
    let s = |t: i64| t as f64 / SECOND;
    all.iter().map(|&(a, b)| (s(a.max(0)), s(b))).collect()
}
/// What of a part of the film is there of all its tracks.
fn there(vm: &mut Vm, b: Obj) -> Stretches {
    let source = of::<Buffer>(vm, b).source;
    let whole = source.is_some_and(|s| of::<Source>(vm, s).state == State::Ended);
    let lanes = &of::<Buffer>(vm, b).lanes;
    let end = lanes.iter().filter_map(|l| l.there.last()).map(|t| t.1);
    let end = end.max().filter(|_| whole);
    let one = |l: &Lane| {
        let mut t = l.there.clone();
        if let (Some(last), Some(end)) = (t.last_mut(), end) {
            last.1 = end;
        }
        t
    };
    let first = lanes.first().map(one).unwrap_or_default();
    lanes
        .iter()
        .skip(1)
        .fold(first, |all, l| both(&all, &one(l)))
}

/// How a film is doing, for the element that shows it.
#[derive(Default)]
pub struct Have {
    /// It is known what there is to be seen and heard.
    pub known: bool,
    pub size: [u32; 2],
    pub length: f64,
    pub ended: bool,
    pub there: Vec<(f64, f64)>,
    pub seekable: Vec<(f64, f64)>,
}
pub fn have(vm: &mut Vm, o: Obj) -> Have {
    let s = of::<Source>(vm, o);
    let (all, length, live) = (s.buffers.clone(), s.length, s.live);
    let ended = s.state == State::Ended;
    let (mut size, mut known) = ([0; 2], !all.is_empty());
    let mut whole: Option<Stretches> = None;
    let mut end = 0;
    let parts: Vec<Stretches> = all.iter().map(|&b| there(vm, b)).collect();
    for p in &parts {
        end = end.max(p.last().map_or(0, |t| t.1));
    }
    for (b, mut p) in all.into_iter().zip(parts) {
        let lanes = &of::<Buffer>(vm, b).lanes;
        known &= !lanes.is_empty();
        for l in lanes.iter().filter(|l| l.track.sort == Sort::Picture) {
            size = l.track.size;
        }
        if let Some(last) = p.last_mut().filter(|_| ended) {
            last.1 = end;
        }
        whole = Some(whole.map_or_else(|| p.clone(), |w| both(&w, &p)));
    }
    let there = seconds(&whole.unwrap_or_default());
    let seekable = match (length.is_infinite(), live) {
        (true, Some(live)) => {
            let from = there.first().map_or(live.0, |t| t.0.min(live.0));
            let to = there.last().map_or(live.1, |t| t.1.max(live.1));
            vec![(from, to)]
        }
        (true, None) => there.last().map(|t| (0.0, t.1)).into_iter().collect(),
        _ if length > 0.0 => vec![(0.0, length)],
        _ => Vec::new(),
    };
    Have {
        known,
        size,
        length,
        ended,
        there,
        seekable,
    }
}

// ---- The element ----

pub fn is(vm: &Vm, v: Value) -> Option<Obj> {
    crate::streams::is::<Source>(vm, v)
}
/// An address for a film, to be given to an element.
pub fn address(vm: &mut Vm, v: Value) -> Option<String> {
    let o = is(vm, v)?;
    let origin = crate::handler::page_origin(vm);
    let url = format!("blob:{origin}/{}", crate::misc::random_uuid());
    page(vm).part::<Sources>().of.insert(url.clone(), o);
    Some(url)
}
pub fn behind(vm: &mut Vm, url: &str) -> Option<Obj> {
    let url = url.split('#').next().unwrap_or(url);
    page(vm).part_ref::<Sources>()?.of.get(url).copied()
}
/// An address is of no use any more. What has the film already keeps it.
pub fn forget(vm: &mut Vm, url: &str) {
    page(vm).part::<Sources>().of.remove(url);
}
/// An element wants to show a film. False when another one does.
pub fn attach(vm: &mut Vm, o: Obj, n: NodeId) -> bool {
    let s = of::<Source>(vm, o);
    if s.state != State::Closed {
        return false;
    }
    (s.state, s.node) = (State::Open, Some(n));
    says(vm, o, Stream::Begin);
    tell(vm, o, "sourceopen");
    true
}
pub fn detach(vm: &mut Vm, o: Obj) {
    let s = of::<Source>(vm, o);
    (s.state, s.node, s.length) = (State::Closed, None, f64::NAN);
    let all = std::mem::take(&mut s.buffers);
    let (list, active) = (s.list, s.active);
    for &b in &all {
        call_off(vm, b);
        let b = of::<Buffer>(vm, b);
        b.source = None;
        b.lanes.clear();
    }
    if !all.is_empty() {
        listed(vm, o);
        tell(vm, active, "removesourcebuffer");
        tell(vm, list, "removesourcebuffer");
    }
    tell(vm, o, "sourceclose");
}

#[cfg(test)]
pub(crate) mod tests;
