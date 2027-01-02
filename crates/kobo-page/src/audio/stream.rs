//! `MediaStream` and its tracks, as far as contexts make and hear them. There
//! is no camera and no microphone here, so that nothing else gives one.

use super::bad_state;
use super::feed::{Feed, Gate, Tap};
use super::graph::Kind;
use crate::conv;
use crate::event::EVENT_TARGET;
use crate::handler::on;
use crate::idl::{construct, illegal_this, need, new_object, op, ro, rw, Interface, INTERFACE};
use crate::misc::random_uuid;
use crate::streams::host_data;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// So many tracks a stream may have.
const MOST_TRACKS: usize = 1024;

struct Held {
    id: String,
    tracks: Vec<Obj>,
}
host_data!(Held, |s, m| {
    s.tracks.iter().for_each(|t| m.object(*t));
});
struct Track {
    id: String,
    feed: Rc<RefCell<Feed>>,
    gate: Rc<Gate>,
}
host_data!(
    Track,
    |_t, _m| {},
    // The feed may be there for this only.
    |t| t.feed.borrow().weigh() + 256
);

fn new_track(vm: &mut Vm, feed: Rc<RefCell<Feed>>, open: bool, over: bool) -> Obj {
    let t = Track {
        id: random_uuid(),
        feed,
        gate: Rc::new(Gate {
            open: Cell::new(open),
            over: Cell::new(over),
        }),
    };
    let o = new_object(vm, &TRACK, t);
    vm.root(o.into());
    o
}
fn new_stream(vm: &mut Vm, tracks: Vec<Obj>) -> Obj {
    let id = random_uuid();
    new_object(vm, &STREAM, Held { id, tracks })
}

// ---- What nodes have of them ----

/// For a node that gives a stream: the stream, with a track of its own.
pub(super) fn out(vm: &mut Vm, rate: f64) -> (Kind, Value) {
    let feed = Feed::new(rate);
    let t = new_track(vm, feed.clone(), true, false);
    let s = new_stream(vm, vec![t]);
    (Kind::Out(feed), s.into())
}
/// For one that hears a stream. It hears the track whose name comes first, and
/// goes on with it when the stream has others.
pub(super) fn first_of(vm: &mut Vm, options: Value, rate: f64) -> Res<(Kind, Value)> {
    let v = conv::member(vm, options, "mediaStream")?.unwrap_or(Value::NULL);
    let Some(all) = vm.host_data::<Held>(v).map(|s| s.tracks.clone()) else {
        return Err(vm.type_error("The 'mediaStream' is none."));
    };
    let all = all
        .iter()
        .filter_map(|t| vm.host_data::<Track>((*t).into()));
    let Some(t) = all.min_by(|a, b| a.id.cmp(&b.id)) else {
        return Err(bad_state(vm, "The stream has no track with sound."));
    };
    Ok((tap(t, rate), v))
}
pub(super) fn one(vm: &mut Vm, options: Value, rate: f64) -> Res<(Kind, Value)> {
    let v = conv::member(vm, options, "mediaStreamTrack")?.unwrap_or(Value::NULL);
    let Some(t) = vm.host_data::<Track>(v) else {
        return Err(vm.type_error("The 'mediaStreamTrack' is none."));
    };
    Ok((tap(t, rate), v))
}
fn tap(t: &Track, rate: f64) -> Kind {
    Kind::Tap(Box::new(Tap::new(t.feed.clone(), t.gate.clone(), rate)))
}

// ---- What a script has of them ----

fn stream<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Held> {
    if vm.host_data::<Held>(c.this).is_none() {
        return illegal_this(vm);
    }
    let s = vm.host_data_mut::<Held>(c.this);
    Ok(s.expect("looked for just now"))
}
fn track<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a Track> {
    if vm.host_data::<Track>(c.this).is_none() {
        return illegal_this(vm);
    }
    let t = vm.host_data::<Track>(c.this);
    Ok(t.expect("looked for just now"))
}
/// The track that is the first argument.
fn wanted(vm: &mut Vm, c: &Call) -> Res<Obj> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    known(vm, v)
}
fn known(vm: &mut Vm, v: Value) -> Res<Obj> {
    match v.as_object() {
        Some(o) if vm.host_data::<Track>(v).is_some() => Ok(o),
        _ => Err(vm.type_error("This is no MediaStreamTrack.")),
    }
}
fn list(vm: &mut Vm, c: &Call) -> Res<Value> {
    let all = stream(vm, c)?.tracks.iter().map(|t| (*t).into()).collect();
    Ok(vm.new_array(all).into())
}
fn add(vm: &mut Vm, all: &mut Vec<Obj>, t: Obj) -> Res<()> {
    if all.contains(&t) {
        return Ok(());
    }
    if all.len() >= MOST_TRACKS {
        return Err(vm.range_error("There are too many tracks."));
    }
    all.push(t);
    Ok(())
}
fn make_stream(vm: &mut Vm, c: &Call) -> Res<Value> {
    let from = c.arg(vm, 0);
    let mut tracks = Vec::new();
    if let Some(s) = vm.host_data::<Held>(from) {
        tracks = s.tracks.clone();
    } else if !from.is_undefined() {
        for v in conv::sequence(vm, from)? {
            let t = known(vm, v)?;
            add(vm, &mut tracks, t)?;
        }
    }
    let id = random_uuid();
    construct(vm, c, &STREAM, Held { id, tracks })
}
fn copy_track(vm: &mut Vm, t: Obj) -> Option<Obj> {
    let t = vm.host_data::<Track>(t.into())?;
    let (feed, gate) = (t.feed.clone(), t.gate.clone());
    Some(new_track(vm, feed, gate.open.get(), gate.over.get()))
}
static STREAM: Interface = Interface {
    name: "MediaStream",
    parent: Some(&EVENT_TARGET),
    make: Some((0, make_stream)),
    attrs: &[
        ro("id", |vm, c| {
            let id = stream(vm, c)?.id.clone();
            Ok(vm.new_str(&id))
        }),
        ro("active", |vm, c| {
            let all = stream(vm, c)?.tracks.clone();
            let lives = |t: &Obj| {
                let t = vm.host_data::<Track>((*t).into());
                t.is_some_and(|t| !t.gate.over.get())
            };
            Ok(Value::bool(all.iter().any(lives)))
        }),
        on("onaddtrack"),
        on("onremovetrack"),
    ],
    methods: &[
        op("getAudioTracks", 0, list),
        op("getVideoTracks", 0, |vm, c| {
            stream(vm, c)?;
            Ok(vm.new_array(Vec::new()).into())
        }),
        op("getTracks", 0, list),
        op("getTrackById", 1, |vm, c| {
            let all = stream(vm, c)?.tracks.clone();
            need(vm, c, 1)?;
            let id = c.arg(vm, 0);
            let id = conv::text(vm, id)?;
            let id = id.to_str();
            let is_it = |t: &&Obj| {
                let t = vm.host_data::<Track>((**t).into());
                t.is_some_and(|t| *t.id == *id)
            };
            Ok(all.iter().find(is_it).map_or(Value::NULL, |t| (*t).into()))
        }),
        op("addTrack", 1, |vm, c| {
            let mut all = stream(vm, c)?.tracks.clone();
            let t = wanted(vm, c)?;
            add(vm, &mut all, t)?;
            stream(vm, c)?.tracks = all;
            Ok(Value::UNDEFINED)
        }),
        op("removeTrack", 1, |vm, c| {
            stream(vm, c)?;
            let t = wanted(vm, c)?;
            stream(vm, c)?.tracks.retain(|o| *o != t);
            Ok(Value::UNDEFINED)
        }),
        op("clone", 0, |vm, c| {
            let all = stream(vm, c)?.tracks.clone();
            let all = all.iter().filter_map(|t| copy_track(vm, *t)).collect();
            Ok(new_stream(vm, all).into())
        }),
    ],
    ..INTERFACE
};
static TRACK: Interface = Interface {
    name: "MediaStreamTrack",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("kind", |vm, c| {
            track(vm, c)?;
            Ok(vm.new_str("audio"))
        }),
        ro("id", |vm, c| {
            let id = track(vm, c)?.id.clone();
            Ok(vm.new_str(&id))
        }),
        ro("label", |vm, c| {
            track(vm, c)?;
            Ok(vm.new_str("MediaStreamAudioDestinationNode"))
        }),
        rw(
            "enabled",
            |vm, c| Ok(Value::bool(track(vm, c)?.gate.open.get())),
            |vm, c| {
                let v = c.arg(vm, 0);
                let open = vm.truthy(v);
                track(vm, c)?.gate.open.set(open);
                Ok(Value::UNDEFINED)
            },
        ),
        ro("muted", |vm, c| track(vm, c).map(|_| Value::bool(false))),
        ro("readyState", |vm, c| {
            let over = track(vm, c)?.gate.over.get();
            Ok(vm.new_str(if over { "ended" } else { "live" }))
        }),
        on("onmute"),
        on("onunmute"),
        on("onended"),
    ],
    methods: &[
        op("clone", 0, |vm, c| {
            track(vm, c)?;
            let t = known(vm, c.this)?;
            Ok(copy_track(vm, t).map_or(Value::NULL, Value::from))
        }),
        op("stop", 0, |vm, c| {
            track(vm, c)?.gate.over.set(true);
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
pub(super) static ALL: &[&Interface] = &[&STREAM, &TRACK];
