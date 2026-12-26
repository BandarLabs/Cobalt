//! `audio` and `video`. Nothing is ever played: a page is told at once that no
//! source of its will do, and shows whatever it has for that case.

use crate::error::{dom_error, exception};
use crate::event::{fire, Target, QUIET};
use crate::global::this_is;
use crate::html::{AUDIO, MEDIA, VIDEO};
use crate::idl::{illegal_this, need, op, ro, rw, same, Attr, Interface, Method, INTERFACE};
use crate::page::{page, wrap, Page, Part};
use crate::streams::host_data;
use kobo_dom::{local_name, LocalName, NodeId, Text};
use kobo_js::data::Kind;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};

const EMPTY: u8 = 0;
const LOADING: u8 = 2;
const NO_SOURCE: u8 = 3;

struct Media {
    network: u8,
    url: String,
    /// Whether all sources were tried in vain.
    failed: bool,
    object: Value,
    volume: f64,
    /// What a script said. Until then the attribute counts.
    muted: Option<bool>,
    paused: bool,
    default_rate: f64,
    rate: f64,
    keeps_pitch: bool,
    time: f64,
    /// Which attempt this is; an older one that is still under way stops.
    turn: u32,
    /// Counts the calls of `load`, which drops events that are still to come.
    loads: u32,
    /// Promises of `play()`.
    playing: Vec<Obj>,
}
impl Default for Media {
    fn default() -> Media {
        Media {
            network: EMPTY,
            url: String::new(),
            failed: false,
            object: Value::NULL,
            volume: 1.0,
            muted: None,
            paused: true,
            default_rate: 1.0,
            rate: 1.0,
            keeps_pitch: true,
            time: 0.0,
            turn: 0,
            loads: 0,
            playing: Vec::new(),
        }
    }
}
#[derive(Default)]
struct All {
    of: HashMap<NodeId, Media>,
    /// Those with something under way that the page will hear of.
    busy: HashSet<NodeId>,
}
impl Part for All {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for s in self.of.values() {
            m.value(s.object);
            for &p in &s.playing {
                m.object(p);
            }
        }
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.busy.iter().copied().collect()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|&n, _| !gone(n));
    }
}
fn state(vm: &mut Vm, n: NodeId) -> &mut Media {
    page(vm).states += 1;
    page(vm).part::<All>().of.entry(n).or_default()
}
fn is_media(p: &Page, n: NodeId) -> bool {
    p.dom.is_html(n, &local_name!("audio")) || p.dom.is_html(n, &local_name!("video"))
}
fn this(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    this_is(vm, c, &MEDIA)
}

fn is_muted(vm: &mut Vm, n: NodeId) -> bool {
    let said = state(vm, n).muted;
    said.unwrap_or_else(|| page(vm).dom.has_attr(n, &local_name!("muted")))
}

/// Stretches of time, of which there are never any.
struct Ranges;
host_data!(Ranges, |_s, _m| {});
pub static TIME_RANGES: Interface = Interface {
    name: "TimeRanges",
    attrs: &[ro("length", |vm, c| {
        ranges(vm, c)?;
        Ok(Value::ZERO)
    })],
    methods: &[op("start", 1, time_at), op("end", 1, time_at)],
    ..INTERFACE
};
fn ranges(vm: &mut Vm, c: &Call) -> Res<()> {
    if vm.host_data::<Ranges>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(())
}
fn time_at(vm: &mut Vm, c: &Call) -> Res<Value> {
    ranges(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    vm.to_uint32(i)?;
    Err(dom_error(vm, "IndexSizeError", "There is no such stretch."))
}
fn no_ranges(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let proto = crate::idl::install(vm, &TIME_RANGES);
    Ok(vm.new_with(proto, Kind::host(Ranges)).into())
}

/// Why nothing plays. There is only the one reason.
struct Failure;
host_data!(Failure, |_s, _m| {});
pub static MEDIA_ERROR: Interface = Interface {
    name: "MediaError",
    attrs: &[
        ro("code", |vm, c| {
            failure(vm, c)?;
            Ok(Value::int(4))
        }),
        ro("message", |vm, c| {
            failure(vm, c)?;
            Ok(vm.new_str("Sound and video cannot be played here."))
        }),
    ],
    consts: &[
        ("MEDIA_ERR_ABORTED", 1),
        ("MEDIA_ERR_NETWORK", 2),
        ("MEDIA_ERR_DECODE", 3),
        ("MEDIA_ERR_SRC_NOT_SUPPORTED", 4),
    ],
    ..INTERFACE
};
fn failure(vm: &mut Vm, c: &Call) -> Res<()> {
    if vm.host_data::<Failure>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(())
}

pub static CONSTANTS: &[(&str, u32)] = &[
    ("NETWORK_EMPTY", 0),
    ("NETWORK_IDLE", 1),
    ("NETWORK_LOADING", 2),
    ("NETWORK_NO_SOURCE", 3),
    ("HAVE_NOTHING", 0),
    ("HAVE_METADATA", 1),
    ("HAVE_CURRENT_DATA", 2),
    ("HAVE_FUTURE_DATA", 3),
    ("HAVE_ENOUGH_DATA", 4),
];
const VOLUME: u32 = 0;
const DEFAULT_RATE: u32 = 1;
const RATE: u32 = 2;
const TIME: u32 = 3;
static ATTRS: &[Attr] = &[
    ro("error", |vm, c| {
        let n = this(vm, c)?;
        if !state(vm, n).failed {
            return Ok(Value::NULL);
        }
        let slot = page(vm).slots.media_error;
        let o = c.this.as_object().expect("an element");
        same(vm, o, slot, |vm| {
            let proto = crate::idl::install(vm, &MEDIA_ERROR);
            Ok(vm.new_with(proto, Kind::host(Failure)).into())
        })
    }),
    rw(
        "srcObject",
        |vm, c| {
            let n = this(vm, c)?;
            Ok(state(vm, n).object)
        },
        |vm, c| {
            let n = this(vm, c)?;
            let v = c.arg(vm, 0);
            if !v.is_nullish() && !crate::conv::is_a(vm, v, "Blob") {
                return Err(vm.type_error("The value is nothing that can be played."));
            }
            state(vm, n).object = if v.is_nullish() { Value::NULL } else { v };
            load(vm, n);
            Ok(Value::UNDEFINED)
        },
    ),
    ro("currentSrc", |vm, c| {
        let n = this(vm, c)?;
        let url = state(vm, n).url.clone();
        Ok(vm.new_str(&url))
    }),
    ro("networkState", |vm, c| {
        let n = this(vm, c)?;
        Ok(Value::int(state(vm, n).network.into()))
    }),
    ro("readyState", |vm, c| {
        this(vm, c)?;
        Ok(Value::ZERO)
    }),
    ro("seeking", |vm, c| {
        this(vm, c)?;
        Ok(Value::FALSE)
    }),
    ro("ended", |vm, c| {
        this(vm, c)?;
        Ok(Value::FALSE)
    }),
    ro("duration", |vm, c| {
        this(vm, c)?;
        Ok(Value::num(f64::NAN))
    }),
    ro("paused", |vm, c| {
        let n = this(vm, c)?;
        Ok(Value::bool(state(vm, n).paused))
    }),
    ro("buffered", no_ranges),
    ro("played", no_ranges),
    ro("seekable", no_ranges),
    rw("currentTime", number, set_number).with(TIME),
    rw("defaultPlaybackRate", number, set_number).with(DEFAULT_RATE),
    rw("playbackRate", number, set_number).with(RATE),
    rw("volume", number, set_number).with(VOLUME),
    rw(
        "muted",
        |vm, c| {
            let n = this(vm, c)?;
            Ok(Value::bool(is_muted(vm, n)))
        },
        |vm, c| {
            let n = this(vm, c)?;
            let v = c.arg(vm, 0);
            let v = vm.truthy(v);
            let was = is_muted(vm, n);
            state(vm, n).muted = Some(v);
            if was != v {
                tell(vm, n, "volumechange");
            }
            Ok(Value::UNDEFINED)
        },
    ),
    rw(
        "preservesPitch",
        |vm, c| {
            let n = this(vm, c)?;
            Ok(Value::bool(state(vm, n).keeps_pitch))
        },
        |vm, c| {
            let n = this(vm, c)?;
            let v = c.arg(vm, 0);
            state(vm, n).keeps_pitch = vm.truthy(v);
            Ok(Value::UNDEFINED)
        },
    ),
];
static METHODS: &[Method] = &[
    op("load", 0, |vm, c| {
        let n = this(vm, c)?;
        load(vm, n);
        Ok(Value::UNDEFINED)
    }),
    op("canPlayType", 1, |vm, c| {
        this(vm, c)?;
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        vm.to_string(v)?;
        Ok(vm.new_str(""))
    }),
    op("fastSeek", 1, |vm, c| {
        this(vm, c)?;
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        crate::conv::double(vm, v)?;
        Ok(Value::UNDEFINED)
    }),
    op("getStartDate", 0, |vm, c| {
        this(vm, c)?;
        let key = vm.intern("Date");
        let date = vm.get(vm.global, key)?;
        let Some(date) = date.as_object() else {
            return Ok(Value::NULL);
        };
        vm.construct(date, &[Value::num(f64::NAN)], date)
    }),
    op("play", 0, |vm, c| {
        crate::idl::promised(vm, |vm| play(vm, c))
    }),
    op("pause", 0, |vm, c| {
        let n = this(vm, c)?;
        if state(vm, n).network == EMPTY {
            load(vm, n);
        }
        let s = state(vm, n);
        if !std::mem::replace(&mut s.paused, true) {
            let old = std::mem::take(&mut s.playing);
            refuse(vm, old, "AbortError", "It was stopped before it began.");
            tell(vm, n, "pause");
        }
        Ok(Value::UNDEFINED)
    }),
];

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &MEDIA);
    crate::idl::members(vm, proto, ATTRS, METHODS);
    for i in [&TIME_RANGES, &MEDIA_ERROR] {
        crate::idl::install(vm, i);
    }
    let video = crate::idl::install(vm, &VIDEO);
    let side = |vm: &mut Vm, c: &Call| {
        this_is(vm, c, &VIDEO)?;
        Ok(Value::ZERO)
    };
    static SIDES: std::sync::OnceLock<[Attr; 2]> = std::sync::OnceLock::new();
    let sides = SIDES.get_or_init(|| [ro("videoWidth", side), ro("videoHeight", side)]);
    crate::idl::members(vm, video, sides, &[]);
    // `new Audio(src)`
    crate::global::factory(
        vm,
        "Audio",
        0,
        |vm, c| {
            if !c.is_construct() {
                return Err(vm.type_error("Constructor Audio requires 'new'"));
            }
            let src = c.arg(vm, 0);
            let src = if src.is_undefined() {
                None
            } else {
                Some(crate::conv::text(vm, src)?)
            };
            let p = page(vm);
            let doc = p.doc();
            let name = kobo_dom::tree::html_name("audio");
            let n = p.dom.make_element(doc, name);
            p.dom
                .set_attr(n, local_name!("preload"), Text::from("auto"));
            if let Some(src) = src {
                p.dom.set_attr(n, local_name!("src"), src);
            }
            crate::changes::settle(vm)?;
            crate::global::made(vm, c, &AUDIO, n)
        },
        &AUDIO,
    );
}

fn number(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let s = state(vm, n);
    Ok(Value::num(match c.data {
        VOLUME => s.volume,
        DEFAULT_RATE => s.default_rate,
        RATE => s.rate,
        _ => s.time,
    }))
}
fn set_number(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let v = c.arg(vm, 0);
    let x = crate::conv::double(vm, v)?;
    if c.data == VOLUME && !(0.0..=1.0).contains(&x) {
        return Err(dom_error(
            vm,
            "IndexSizeError",
            "The volume goes from 0 to 1.",
        ));
    }
    let s = state(vm, n);
    let (place, kind) = match c.data {
        VOLUME => (&mut s.volume, "volumechange"),
        DEFAULT_RATE => (&mut s.default_rate, "ratechange"),
        RATE => (&mut s.rate, "ratechange"),
        _ => {
            s.time = x;
            return Ok(Value::UNDEFINED);
        }
    };
    if std::mem::replace(place, x) != x {
        tell(vm, n, kind);
    }
    Ok(Value::UNDEFINED)
}
fn loads_of(vm: &mut Vm, n: NodeId) -> u32 {
    let all = page(vm).part_ref::<All>();
    all.and_then(|a| a.of.get(&n)).map_or(0, |m| m.loads)
}
/// Sends a plain event once the script is done.
fn tell(vm: &mut Vm, n: NodeId, kind: &'static str) {
    let node = wrap(vm, n);
    let kind = vm.new_str(kind);
    vm.root(kind);
    let loads = loads_of(vm, n);
    let v = vm.new_array(vec![node, kind, Value::from_u32(loads)]);
    crate::task::queue(
        vm,
        |vm, v| {
            let v = vm.collect(v)?;
            let n = crate::conv::node(vm, v[0])?;
            if v[2] != Value::from_u32(loads_of(vm, n)) {
                return Ok(());
            }
            let kind = vm.to_text(v[1])?;
            fire(vm, Target::Node(n), &kind, QUIET).map(|_| ())
        },
        v.into(),
    );
}
fn refuse(vm: &mut Vm, all: Vec<Obj>, name: &str, why: &str) {
    for p in all {
        let e = exception(vm, name, why);
        vm.reject_promise(p, e);
    }
}
fn play(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let p = vm.new_promise();
    vm.root(p.into());
    if state(vm, n).failed {
        let why = "None of the sources can be played here.";
        refuse(vm, vec![p], "NotSupportedError", why);
        return Ok(p.into());
    }
    let s = state(vm, n);
    s.playing.push(p);
    let was = std::mem::replace(&mut s.paused, false);
    if s.network == EMPTY {
        load(vm, n);
        state(vm, n).paused = false;
    }
    if was {
        tell(vm, n, "play");
        tell(vm, n, "waiting");
    }
    Ok(p.into())
}

/// Begins anew with the sources there are now.
fn load(vm: &mut Vm, n: NodeId) {
    let s = state(vm, n);
    let old = std::mem::take(&mut s.playing);
    let was = s.network;
    s.loads += 1;
    s.failed = false;
    s.time = 0.0;
    s.rate = s.default_rate;
    if was != EMPTY {
        s.paused = true;
        s.network = EMPTY;
    }
    refuse(vm, old, "AbortError", "Something else is to be played now.");
    if was == LOADING {
        tell(vm, n, "abort");
    }
    if was != EMPTY {
        tell(vm, n, "emptied");
    }
    select(vm, n);
}
/// Looks for a source once the script is done.
fn select(vm: &mut Vm, n: NodeId) {
    let s = state(vm, n);
    s.network = NO_SOURCE;
    s.turn += 1;
    let turn = s.turn;
    page(vm).part::<All>().busy.insert(n);
    let node = wrap(vm, n);
    let job = vm.new_array(vec![node, Value::from_u32(turn)]);
    crate::task::microtask(vm, look, job.into());
}
fn look(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = crate::conv::node(vm, v[0])?;
    if f64::from(state(vm, n).turn) != vm.to_number(v[1])? {
        return Ok(());
    }
    let p = page(vm);
    let own = p.dom.attr(n, &local_name!("src")).cloned();
    let sources: Vec<NodeId> = {
        let source = local_name!("source");
        let all = p.dom.child_elements(n);
        all.filter(|&c| p.dom.is_html(c, &source)).collect()
    };
    if own.is_none() && sources.is_empty() && state(vm, n).object.is_null() {
        page(vm).part::<All>().busy.remove(&n);
        state(vm, n).network = EMPTY;
        return Ok(());
    }
    state(vm, n).network = LOADING;
    tell(vm, n, "loadstart");
    let whole = own.is_some() || !state(vm, n).object.is_null();
    let mut last = own.filter(|s| !s.is_empty());
    if !whole {
        for &s in &sources {
            let src = page(vm).dom.attr(s, &local_name!("src")).cloned();
            last = src.filter(|s| !s.is_empty());
            tell(vm, s, "error");
        }
    }
    let url = last.and_then(|u| crate::html::address(vm, n, &u));
    if let Some(u) = url {
        state(vm, n).url = u;
    } else if whole && state(vm, n).object.is_null() {
        // Nobody has to look further to tell that this is no address.
        state(vm, n).failed = true;
    }
    let job = vm.new_array(vec![v[0], v[1], Value::bool(whole)]);
    crate::task::queue(vm, give_up, job.into());
    Ok(())
}
fn give_up(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = crate::conv::node(vm, v[0])?;
    if f64::from(state(vm, n).turn) != vm.to_number(v[1])? {
        return Ok(());
    }
    page(vm).part::<All>().busy.remove(&n);
    let s = state(vm, n);
    s.network = NO_SOURCE;
    if v[2] != Value::TRUE {
        // With a list, another source may be added yet.
        return Ok(());
    }
    s.failed = true;
    let old = std::mem::take(&mut s.playing);
    let why = "None of the sources can be played here.";
    refuse(vm, old, "NotSupportedError", why);
    fire(vm, Target::Node(n), "error", QUIET).map(|_| ())
}

pub fn attribute_changed(vm: &mut Vm, n: NodeId, name: &LocalName, new: Option<&Text>) {
    if *name != local_name!("src") {
        return;
    }
    let p = page(vm);
    if new.is_some() && is_media(p, n) {
        load(vm, n);
    } else if p.dom.is_html(n, &local_name!("track")) {
        crate::tracks::source_changed(vm, n);
    }
}
/// A `source` in an element that had none sets it going, and a `track` joins
/// its tracks.
pub fn joined(vm: &mut Vm, m: NodeId, n: NodeId) {
    let p = page(vm);
    if !is_media(p, m) {
        return;
    }
    if p.dom.is_html(n, &local_name!("track")) {
        return crate::tracks::added(vm, m, n);
    }
    let source = p.dom.is_html(n, &local_name!("source"));
    if source && !p.dom.has_attr(m, &local_name!("src")) && state(vm, m).network == EMPTY {
        select(vm, m);
    }
}
pub fn connected(vm: &mut Vm, n: NodeId) {
    if let Some(m) = page(vm).dom.parent(n) {
        joined(vm, m, n);
    }
}
/// The children of an element changed, in a page or not.
pub fn children_changed(vm: &mut Vm, m: NodeId, added: &[NodeId], removed: &[NodeId]) {
    if !is_media(page(vm), m) {
        return;
    }
    crate::tracks::removed(vm, m, removed);
    for &n in added {
        if page(vm).dom.parent(n) == Some(m) {
            joined(vm, m, n);
        }
    }
}
/// The element was made with its attributes already there.
pub fn cloned(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    if !is_media(p, n) || p.dom.node(n).doc != p.doc() {
        return;
    }
    if page(vm).dom.has_attr(n, &local_name!("src")) {
        select(vm, n);
    }
}
