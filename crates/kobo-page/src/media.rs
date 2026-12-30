//! `audio` and `video`. Of a video nothing is ever played: a page is told at
//! once that no source of its will do, and shows whatever it has for that case.
//! The same goes for sound in a program that plays none.
//!
//! In one that does, see [`crate::sound`], a page hears that its sound is there
//! to be played, but not how long it is: nothing of it is fetched before
//! somebody wants to hear it. Pages know this from telephones, which save their
//! owners' money the same way.
//!
//! A program that shows films, see [`crate::shell::Shell::films`], plays both
//! as they are wanted, any number of them at once, and says how long and how
//! large they are before that.

use crate::error::{dom_error, exception};
use crate::event::{fire, Target, QUIET};
use crate::global::this_is;
use crate::html::{AUDIO, MEDIA, VIDEO};
use crate::idl::{illegal_this, need, op, ro, rw, same, Attr, Interface, Method, INTERFACE};
use crate::page::{page, wrap, Page, Part};
use crate::sound::{self, Heard, Now, Sound};
use crate::streams::host_data;
use kobo_dom::{local_name, LocalName, NodeId, Text};
use kobo_js::data::Kind;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const EMPTY: u8 = 0;
const IDLE: u8 = 1;
const LOADING: u8 = 2;
const NO_SOURCE: u8 = 3;
/// It is known what it is, but not what it looks like now; the picture of now
/// is there; and some of what follows.
const METADATA: u8 = 1;
const CURRENT: u8 = 2;
const FUTURE: u8 = 3;
/// As much as anybody needs has come.
const ENOUGH: u8 = 4;
/// So long after a tap a page may start a sound that it was tapped for. On a
/// slow reader that has to fetch a list first, it takes a while.
const MEANT: Duration = Duration::from_secs(20);
/// So long after the last word of it a film is still taken to run.
const SILENCE: Duration = Duration::from_secs(5);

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
    /// Where it was when somebody last said so, and when that was if it has
    /// run since, see [`at`].
    time: f64,
    since: Option<Instant>,
    /// The program knows where it is, and may just go on from there.
    is_placed: bool,
    /// So many times the program was told to stop it and has yet to say that it
    /// has.
    stops: u32,
    /// Which attempt this is; an older one that is still under way stops.
    turn: u32,
    /// Counts the calls of `load`, which drops events that are still to come.
    loads: u32,
    /// Promises of `play()`.
    playing: Vec<Obj>,
    ready: u8,
    /// In seconds, and no number as long as nobody knows.
    length: f64,
    ended: bool,
    /// It is to be heard and is not, and the page was told so.
    waiting: bool,
    /// The `source` that the address is from, and those that will not do.
    source: Option<NodeId>,
    passed: Vec<NodeId>,
    /// Of a film, as soon as the program has said so.
    size: [u32; 2],
    /// It has been played, so its picture gives way to it.
    begun: bool,
    /// What a script puts together for it, see [`crate::stream`].
    stream: Option<Obj>,
    /// It goes to another moment, and the page has yet to hear that it is there.
    seeking: bool,
    /// A picture of it was there once.
    shows: bool,
    /// All sources were tried, and it goes on when another one is added.
    is_at_end: bool,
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
            since: None,
            is_placed: false,
            stops: 0,
            turn: 0,
            loads: 0,
            playing: Vec::new(),
            ready: 0,
            length: f64::NAN,
            ended: false,
            waiting: false,
            source: None,
            passed: Vec::new(),
            size: [0; 2],
            begun: false,
            stream: None,
            seeking: false,
            shows: false,
            is_at_end: false,
        }
    }
}
#[derive(Default)]
struct All {
    of: HashMap<NodeId, Media>,
    /// Those with something under way that the page will hear of.
    busy: HashSet<NodeId>,
    /// Those that wait until they are near what is in sight.
    far: Vec<NodeId>,
    /// The one that the program was asked to play last.
    current: Option<NodeId>,
    /// Somebody has started a sound here. The next one of a list follows by
    /// itself then.
    is_wanted: bool,
    /// What a program that shows films was asked for.
    free: HashSet<NodeId>,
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
            if let Some(o) = s.stream {
                m.object(o);
            }
            for &p in &s.playing {
                m.object(p);
            }
        }
    }
    fn nodes(&self) -> Vec<NodeId> {
        let far = self.far.iter().copied();
        let free = self.free.iter().copied();
        self.busy
            .iter()
            .copied()
            .chain(far)
            .chain(self.current)
            .chain(free)
            .collect()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|&n, _| !gone(n));
        self.free.retain(|&n| !gone(n));
    }
}
fn state(vm: &mut Vm, n: NodeId) -> &mut Media {
    page(vm).states += 1;
    page(vm).part::<All>().of.entry(n).or_default()
}
fn is_media(p: &Page, n: NodeId) -> bool {
    p.dom.is_html(n, &local_name!("audio")) || p.dom.is_html(n, &local_name!("video"))
}
pub(crate) fn this(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    this_is(vm, c, &MEDIA)
}

fn is_muted(vm: &mut Vm, n: NodeId) -> bool {
    is_silent(page(vm), n)
}
/// Whether an element that plays is not to be heard, as its page says or else
/// a script.
pub fn is_silent(p: &Page, n: NodeId) -> bool {
    let said = p.part_ref::<All>().and_then(|a| a.of.get(&n)?.muted);
    is_media(p, n) && said.unwrap_or_else(|| p.dom.has_attr(n, &local_name!("muted")))
}

/// Whether an element is not meant to play. None for what is no sound or film.
pub fn is_paused(p: &Page, n: NodeId) -> Option<bool> {
    let all = p.part_ref::<All>();
    is_media(p, n).then(|| all.and_then(|a| a.of.get(&n)).is_none_or(|s| s.paused))
}

/// Stretches of time, in their order.
struct Ranges(Vec<(f64, f64)>);
host_data!(Ranges, |_s, _m| {});
pub static TIME_RANGES: Interface = Interface {
    name: "TimeRanges",
    attrs: &[ro("length", |vm, c| {
        let all = match vm.host_data::<Ranges>(c.this) {
            Some(r) => r.0.len(),
            None => return illegal_this(vm),
        };
        Ok(Value::from_usize(all))
    })],
    methods: &[
        op("start", 1, |vm, c| range(vm, c).map(|r| Value::num(r.0))),
        op("end", 1, |vm, c| range(vm, c).map(|r| Value::num(r.1))),
    ],
    ..INTERFACE
};
fn range(vm: &mut Vm, c: &Call) -> Res<(f64, f64)> {
    if vm.host_data::<Ranges>(c.this).is_none() {
        return illegal_this(vm);
    }
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = vm.to_uint32(i)?;
    let all = vm.host_data::<Ranges>(c.this);
    match all.and_then(|r| r.0.get(i as usize).copied()) {
        Some(r) => Ok(r),
        None => Err(dom_error(vm, "IndexSizeError", "There is no such stretch.")),
    }
}
pub fn stretches(vm: &mut Vm, all: Vec<(f64, f64)>) -> Value {
    let proto = crate::idl::install(vm, &TIME_RANGES);
    vm.new_with(proto, Kind::host(Ranges(all))).into()
}
fn no_ranges(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    Ok(stretches(vm, Vec::new()))
}
/// Any second of a sound can be gone to, unless it is a station.
fn seekable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let s = state(vm, n);
    let all = match (s.stream, s.length.is_finite()) {
        (Some(o), _) => crate::stream::have(vm, o).seekable,
        (None, true) => vec![(0.0, s.length)],
        (None, false) => Vec::new(),
    };
    Ok(stretches(vm, all))
}

/// A program that plays fetches ahead by itself, and does not say how far.
fn buffered(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    if let Some(o) = state(vm, n).stream {
        let all = crate::stream::have(vm, o).there;
        return Ok(stretches(vm, all));
    }
    let is_there = sound::films_are_on(vm) && state(vm, n).ready > 0;
    match is_there {
        true => seekable(vm, c),
        false => no_ranges(vm, c),
    }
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
            Ok(vm.new_str("This cannot be played here."))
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
            let is_film = crate::stream::is(vm, v).is_some();
            if !v.is_nullish() && !is_film && !crate::conv::is_a(vm, v, "Blob") {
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
        let n = this(vm, c)?;
        Ok(Value::int(state(vm, n).ready.into()))
    }),
    ro("seeking", |vm, c| {
        let n = this(vm, c)?;
        Ok(Value::bool(state(vm, n).seeking))
    }),
    ro("ended", |vm, c| {
        let n = this(vm, c)?;
        Ok(Value::bool(state(vm, n).ended))
    }),
    ro("duration", |vm, c| {
        let n = this(vm, c)?;
        Ok(Value::num(state(vm, n).length))
    }),
    ro("paused", |vm, c| {
        let n = this(vm, c)?;
        Ok(Value::bool(state(vm, n).paused))
    }),
    ro("buffered", buffered),
    ro("played", no_ranges),
    ro("seekable", seekable),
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
                tone(vm, n);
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
        let n = this(vm, c)?;
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let kind = crate::conv::text(vm, v)?.to_str().to_string();
        // Asked of a video it is about something to be seen.
        let answer = match sounds(vm, n) {
            true => can_play(vm, &kind),
            false => "",
        };
        Ok(vm.new_str(answer))
    }),
    op("fastSeek", 1, |vm, c| {
        let n = this(vm, c)?;
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let to = crate::conv::double(vm, v)?;
        go_to(vm, n, to);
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
        pause(vm, n);
        Ok(Value::UNDEFINED)
    }),
];
fn pause(vm: &mut Vm, n: NodeId) {
    stand_still(vm, n);
    let s = state(vm, n);
    if !std::mem::replace(&mut s.paused, true) {
        let old = std::mem::take(&mut s.playing);
        refuse(vm, old, "AbortError", "It was stopped before it began.");
        tell(vm, n, "pause");
        if is_on_air(vm, n) {
            hush(vm, n);
            redraw(vm, n);
        }
    }
}

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &MEDIA);
    crate::idl::members(vm, proto, ATTRS, METHODS);
    for i in [&TIME_RANGES, &MEDIA_ERROR] {
        crate::idl::install(vm, i);
    }
    let video = crate::idl::install(vm, &VIDEO);
    let side = |vm: &mut Vm, c: &Call| {
        let n = this_is(vm, c, &VIDEO)?;
        let side = state(vm, n).size[c.data as usize];
        Ok(Value::from_u32(side))
    };
    static SIDES: std::sync::OnceLock<[Attr; 2]> = std::sync::OnceLock::new();
    let sides = SIDES.get_or_init(|| {
        [
            ro("videoWidth", side).with(0),
            ro("videoHeight", side).with(1),
        ]
    });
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
        _ => at(vm, n),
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
    if c.data == RATE && state(vm, n).since.is_some() {
        // Up to now it ran as fast as before.
        stand_still(vm, n);
        let now = page(vm).tasks.now();
        state(vm, n).since = Some(now);
    }
    let s = state(vm, n);
    let (place, kind) = match c.data {
        VOLUME => (&mut s.volume, "volumechange"),
        DEFAULT_RATE => (&mut s.default_rate, "ratechange"),
        RATE => (&mut s.rate, "ratechange"),
        _ => {
            go_to(vm, n, x);
            return Ok(Value::UNDEFINED);
        }
    };
    if std::mem::replace(place, x) != x {
        tell(vm, n, kind);
        tone(vm, n);
    }
    Ok(Value::UNDEFINED)
}
fn loads_of(vm: &mut Vm, n: NodeId) -> u32 {
    let all = page(vm).part_ref::<All>();
    all.and_then(|a| a.of.get(&n)).map_or(0, |m| m.loads)
}
/// Sends a plain event once the script is done.
fn tell(vm: &mut Vm, n: NodeId, kind: &'static str) {
    tell_for(vm, n, n, kind);
}
/// The same for a `source` of the element `m`, which hears nothing more of what
/// was before `m` began anew.
fn tell_for(vm: &mut Vm, m: NodeId, n: NodeId, kind: &'static str) {
    let node = wrap(vm, n);
    vm.root(node);
    let kind = vm.new_str(kind);
    vm.root(kind);
    let player = wrap(vm, m);
    let loads = loads_of(vm, m);
    let v = vm.new_array(vec![node, kind, Value::from_u32(loads), player]);
    crate::task::queue(
        vm,
        |vm, v| {
            let v = vm.collect(v)?;
            let n = crate::conv::node(vm, v[0])?;
            let m = crate::conv::node(vm, v[3])?;
            if v[2] != Value::from_u32(loads_of(vm, m)) {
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
    if sounds(vm, n) && !may_begin(vm, n) {
        let why = "Nobody has asked for a sound here.";
        refuse(vm, vec![p], "NotAllowedError", why);
        return Ok(p.into());
    }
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
    } else {
        no_later(vm, n)?;
    }
    let has_address = state(vm, n).network == IDLE;
    if was {
        state(vm, n).waiting = true;
        tell(vm, n, "play");
        tell(vm, n, "waiting");
        if has_address {
            begin(vm, n);
        }
    } else if !state(vm, n).waiting && has_address {
        // It is heard already.
        let all = std::mem::take(&mut state(vm, n).playing);
        keep_word(vm, all);
    }
    Ok(p.into())
}

// ---- Sound that is played ----

/// Whether an element is one that is heard.
fn sounds(vm: &mut Vm, n: NodeId) -> bool {
    match page(vm).dom.is_html(n, &local_name!("audio")) {
        true => sound::is_on(vm) || sound::films_are_on(vm),
        false => sound::films_are_on(vm),
    }
}
fn can_play(vm: &mut Vm, kind: &str) -> &'static str {
    match sound::films_are_on(vm) {
        true => sound::can_show(kind),
        false => sound::can_play(kind),
    }
}
/// Whether the program was asked to play this one and may say something of it.
fn is_on_air(vm: &mut Vm, n: NodeId) -> bool {
    let all = page(vm).part::<All>();
    all.current == Some(n) || all.free.contains(&n)
}
/// Tells a program that wants to know how loud and how fast something is.
fn tone(vm: &mut Vm, n: NodeId) {
    if !sound::films_are_on(vm) || !is_on_air(vm, n) {
        return;
    }
    let muted = is_muted(vm, n);
    let s = state(vm, n);
    let what = Sound::Tone {
        node: n,
        volume: s.volume,
        muted,
        rate: s.rate,
    };
    want(vm, what);
}
/// A page makes no sound that nobody has asked for, and starts none that its
/// own script has silenced: pages do that to find out what they may.
fn may_begin(vm: &mut Vm, n: NodeId) -> bool {
    let is_free = sound::films_are_on(vm);
    if is_muted(vm, n) || state(vm, n).volume == 0.0 {
        return is_free;
    }
    if is_free {
        // Whoever has done something on the page knows where a sound is from.
        return crate::ui::activation(page(vm)).0 || sound::is_trusted(vm);
    }
    page(vm).part::<All>().is_wanted || crate::ui::touched_within(page(vm), MEANT)
}
fn want(vm: &mut Vm, what: Sound) {
    crate::ask::ask(vm, crate::ask::Ask::Sound(what));
}
fn keep_word(vm: &mut Vm, all: Vec<Obj>) {
    for p in all {
        vm.resolve_promise(p, Value::UNDEFINED);
    }
}
/// The bar of an element says something else now.
fn redraw(vm: &mut Vm, n: NodeId) {
    let p = page(vm);
    if has_bar(p, n) {
        p.dom.version += 1;
    }
}
/// Asks for the sound of an element, from where it is.
fn begin(vm: &mut Vm, n: NodeId) {
    let is_free = sound::films_are_on(vm);
    let all = page(vm).part::<All>();
    if is_free {
        all.free.insert(n);
    } else {
        all.is_wanted = true;
        let before = all.current.replace(n).filter(|&b| b != n);
        if let Some(b) = before {
            fall_silent(vm, b);
        }
    }
    let said = crate::media_session::title(vm);
    let title = said.unwrap_or_else(|| title(page(vm), n));
    let s = state(vm, n);
    s.begun = true;
    if std::mem::take(&mut s.ended) {
        (s.time, s.is_placed) = (0.0, false);
    }
    // While the page was busy it has gone on, and to send it to where the page
    // saw it last would have a word or two heard twice.
    if std::mem::replace(&mut s.is_placed, true) && is_free {
        want(vm, Sound::GoOn(n));
        tone(vm, n);
        redraw(vm, n);
        return;
    }
    let what = Sound::Play {
        node: n,
        url: s.url.clone(),
        title,
        from: s.time,
    };
    #[cfg(feature = "streams")]
    let what = match state(vm, n).stream {
        Some(_) => Sound::Stream {
            node: n,
            what: sound::Stream::Play(state(vm, n).time),
        },
        None => what,
    };
    want(vm, what);
    tone(vm, n);
    redraw(vm, n);
}
/// Tells the program to stop it.
fn hush(vm: &mut Vm, n: NodeId) {
    want(vm, Sound::Pause(n));
    let s = state(vm, n);
    s.stops += u32::from(s.stream.is_some());
}
/// Where it is now. The program says so a few times a second. Between two of
/// its words, and while the page is too busy to hear one, it runs on.
fn at(vm: &mut Vm, n: NodeId) -> f64 {
    let now = page(vm).tasks.now();
    let is_free = sound::films_are_on(vm);
    let s = state(vm, n);
    let Some(since) = s.since else {
        return s.time;
    };
    let gone = now.saturating_duration_since(since).min(SILENCE);
    // Only a program with films is told how fast a page wants them.
    let rate = if is_free { s.rate } else { 1.0 };
    let most = if s.length.is_finite() {
        s.length.max(s.time)
    } else {
        f64::MAX
    };
    (s.time + gone.as_secs_f64() * rate).clamp(0.0, most)
}
/// It is not known to run any more, so it is where it has come to.
fn stand_still(vm: &mut Vm, n: NodeId) {
    let time = at(vm, n);
    let s = state(vm, n);
    (s.time, s.since) = (time, None);
}
/// Another sound is heard now, or the program has put this one away.
fn fall_silent(vm: &mut Vm, n: NodeId) {
    stand_still(vm, n);
    let s = state(vm, n);
    s.waiting = false;
    let old = std::mem::take(&mut s.playing);
    if !std::mem::replace(&mut s.paused, true) {
        refuse(vm, old, "AbortError", "It was stopped before it began.");
        tell(vm, n, "pause");
    }
    redraw(vm, n);
}
/// What a page calls a sound: what it says of the element, or what is written
/// under it.
fn title(p: &Page, n: NodeId) -> String {
    let said = ["title", "aria-label"].into_iter();
    let mut said = said.filter_map(|a| p.dom.attr(n, &LocalName::from(a)));
    let said = said.find_map(|t| Some(t.to_str().trim().to_string()).filter(|t| !t.is_empty()));
    said.or_else(|| {
        let figure = p
            .dom
            .ancestors(n)
            .find(|&a| p.dom.is_html(a, &local_name!("figure")))?;
        let mut inside = p.dom.descendants(figure);
        let words = inside.find(|&d| p.dom.is_html(d, &local_name!("figcaption")))?;
        let words = p.dom.text_of(words).to_str().to_string();
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(words.chars().take(120).collect())
    })
    .unwrap_or_default()
}
fn go_to(vm: &mut Vm, n: NodeId, to: f64) {
    let s = state(vm, n);
    let most = if s.length.is_finite() {
        s.length
    } else {
        f64::MAX
    };
    let to = to.clamp(0.0, most);
    (s.time, s.since) = (to, None);
    s.ended = false;
    if s.stream.is_some() {
        s.seeking = true;
        if s.ready > 0 {
            want(vm, Sound::Seek(n, to));
            tell(vm, n, "seeking");
            stream_changed(vm, n);
        } else {
            s.is_placed = false;
        }
        return;
    }
    if s.ready == 0 || s.length.is_infinite() {
        // It will begin there.
        s.is_placed = false;
        return;
    }
    if is_on_air(vm, n) {
        want(vm, Sound::Seek(n, to));
    } else {
        state(vm, n).is_placed = false;
    }
    for kind in ["seeking", "timeupdate", "seeked"] {
        tell(vm, n, kind);
    }
    redraw(vm, n);
}

/// The first source that may do and is not known not to, and the address in it.
fn choose(vm: &mut Vm, n: NodeId) -> Option<(Option<NodeId>, String, f64)> {
    let src = local_name!("src");
    let whole = |vm: &mut Vm, s: &Text| {
        let url = crate::html::address(vm, n, s)?;
        let known = match sound::films_are_on(vm) {
            true => sound::film_address(&url),
            false => sound::address(&url),
        }?;
        crate::csp::may_show(vm, n, crate::csp::What::Media, &url).then_some(known)
    };
    if let Some(own) = page(vm).dom.attr(n, &src).cloned() {
        return whole(vm, &own).map(|(url, from)| (None, url, from));
    }
    let p = page(vm);
    let all: Vec<NodeId> = p.dom.child_elements(n).collect();
    for s in all {
        let p = page(vm);
        if !p.dom.is_html(s, &local_name!("source")) || state(vm, n).passed.contains(&s) {
            continue;
        }
        let p = page(vm);
        let kind = p.dom.attr(s, &local_name!("type"));
        let kind = kind.map(|k| k.to_str().to_string());
        let will_do = kind.is_none_or(|k| k.trim().is_empty() || !can_play(vm, &k).is_empty());
        let own = page(vm).dom.attr(s, &src).cloned().filter(|_| will_do);
        let film = own.as_ref().and_then(|a| crate::html::address(vm, n, a));
        let film = film.filter(|a| {
            crate::stream::behind(vm, a).is_some()
                && crate::csp::may_show(vm, n, crate::csp::What::Media, a)
        });
        if let Some(url) = film.filter(|_| is_for_this_window(vm, s)) {
            return Some((Some(s), url, 0.0));
        }
        let own = own.filter(|_| is_for_this_window(vm, s));
        if let Some((url, from)) = own.and_then(|a| whole(vm, &a)) {
            return Some((Some(s), url, from));
        }
        state(vm, n).passed.push(s);
        tell_for(vm, n, s, "error");
    }
    None
}
fn is_for_this_window(vm: &mut Vm, source: NodeId) -> bool {
    let media = page(vm).dom.attr(source, &local_name!("media"));
    let Some(media) = media.map(|m| m.to_str().to_string()) else {
        return true;
    };
    crate::image::media_fits(vm, source, &media)
}
/// Takes the next source that may do. False when there is none.
fn settle_on_one(vm: &mut Vm, n: NodeId) -> bool {
    let Some((source, url, from)) = choose(vm, n) else {
        return false;
    };
    if let Some(film) = crate::stream::behind(vm, &url) {
        state(vm, n).source = source;
        put_together(vm, n, film, url);
        return true;
    }
    page(vm).part::<All>().busy.remove(&n);
    let s = state(vm, n);
    (s.source, s.url, s.network) = (source, url, IDLE);
    if s.time == 0.0 {
        s.time = from;
    }
    let is_awaited = !s.paused;
    if sound::films_are_on(vm) {
        look_at(vm, n);
    }
    tell(vm, n, "suspend");
    if is_awaited {
        begin(vm, n);
    }
    true
}
/// Has the program say what there is at the address, and start it if the page
/// wants that to happen by itself.
fn look_at(vm: &mut Vm, n: NodeId) {
    let has = |vm: &mut Vm, a: &str| page(vm).dom.has_attr(n, &LocalName::from(a));
    let starts = has(vm, "autoplay") && state(vm, n).paused && may_begin(vm, n);
    let preload = page(vm).dom.attr(n, &local_name!("preload"));
    let not_yet = preload.is_some_and(|p| p.eq_ignore_case("none"));
    if starts {
        let s = state(vm, n);
        (s.paused, s.waiting) = (false, true);
        tell(vm, n, "play");
        tell(vm, n, "waiting");
        begin(vm, n);
    } else if !not_yet && state(vm, n).paused {
        page(vm).part::<All>().free.insert(n);
        let url = state(vm, n).url.clone();
        want(vm, Sound::Load { node: n, url });
        tone(vm, n);
    }
}
// ---- A film that a script puts together ----

/// Where it is, in seconds.
#[cfg(feature = "streams")]
pub fn now(vm: &mut Vm, n: NodeId) -> f64 {
    at(vm, n)
}
/// Has a film shown whose pieces a script will give.
fn put_together(vm: &mut Vm, n: NodeId, film: Obj, url: String) {
    page(vm).part::<All>().busy.remove(&n);
    page(vm).part::<All>().free.insert(n);
    let s = state(vm, n);
    // The film asks for its pieces by itself, so the element rests.
    (s.stream, s.url, s.network) = (Some(film), url, IDLE);
    if !crate::stream::attach(vm, film, n) {
        state(vm, n).stream = None;
        will_not_do(vm, n);
    } else if !state(vm, n).paused {
        begin(vm, n);
    }
}
/// Something has come or gone, or is wanted from another moment: tells the page
/// what can be played now.
pub fn stream_changed(vm: &mut Vm, n: NodeId) {
    let s = state(vm, n);
    let Some(film) = s.stream else { return };
    let have = crate::stream::have(vm, film);
    let s = state(vm, n);
    if s.length.to_bits() != have.length.to_bits() && !have.length.is_nan() {
        s.length = have.length;
        if s.ready > 0 {
            tell(vm, n, "durationchange");
        }
    }
    if state(vm, n).ready == 0 {
        if !have.known {
            return;
        }
        state(vm, n).ready = METADATA;
        if have.size[0] > 0 {
            film_is(vm, n, have.size);
        }
        tell(vm, n, "durationchange");
        tell(vm, n, "loadedmetadata");
        page(vm).dom.version += 1;
        let s = state(vm, n);
        if s.time > 0.0 {
            let to = s.time;
            go_to(vm, n, to);
            return;
        }
    } else if have.size[0] > 0 {
        film_is(vm, n, have.size);
    }
    let at = at(vm, n);
    let s = state(vm, n);
    // The first picture may be a little late.
    let there = have.there.iter().find(|t| t.0 - 0.2 <= at && at < t.1);
    let is_over = have.ended && at >= have.length - 0.1;
    let ready = match there.map(|t| t.1 - at) {
        _ if is_over => ENOUGH,
        None => METADATA,
        Some(_) if have.ended => ENOUGH,
        Some(left) if left < 0.1 => CURRENT,
        Some(left) if left < 3.0 => FUTURE,
        Some(_) => ENOUGH,
    };
    let was = std::mem::replace(&mut s.ready, ready);
    let first = ready >= CURRENT && !std::mem::replace(&mut s.shows, true);
    if s.seeking && ready >= CURRENT {
        s.seeking = false;
        tell(vm, n, "timeupdate");
        tell(vm, n, "seeked");
    }
    if first {
        tell(vm, n, "loadeddata");
    }
    if ready >= FUTURE && was < FUTURE {
        tell(vm, n, "canplay");
    }
    if ready == ENOUGH && was < ENOUGH {
        tell(vm, n, "canplaythrough");
        let starts = page(vm).dom.has_attr(n, &LocalName::from("autoplay"));
        if starts && first && state(vm, n).paused && may_begin(vm, n) {
            let s = state(vm, n);
            (s.paused, s.waiting) = (false, true);
            tell(vm, n, "play");
            begin(vm, n);
        }
    }
}
/// A piece of it could not be read, or the script has given up.
#[cfg(feature = "streams")]
pub fn stream_failed(vm: &mut Vm, n: NodeId) {
    if state(vm, n).stream.is_some() {
        state(vm, n).source = None;
        will_not_do(vm, n);
        want(vm, Sound::Stop(n));
    }
}
/// The program has seen how large a film is.
pub fn film_is(vm: &mut Vm, n: NodeId, size: [u32; 2]) {
    if !page(vm).dom.is_html(n, &local_name!("video")) || state(vm, n).size == size {
        return;
    }
    state(vm, n).size = size;
    crate::boxes::resized(page(vm), n);
    tell(vm, n, "resize");
}
/// How large the film in an element is, once somebody knows.
pub fn film_size(p: &Page, n: NodeId) -> Option<[u32; 2]> {
    let all = p.part_ref::<All>()?;
    let size = all.of.get(&n)?.size;
    (size[0] > 0 && size[1] > 0).then_some(size)
}
/// Whether the program shows the film of an element now, in place of the
/// picture that stands for it.
pub fn is_shown(p: &Page, n: NodeId) -> bool {
    let Some(s) = p.part_ref::<All>().and_then(|a| a.of.get(&n)) else {
        return false;
    };
    let has_picture = p.dom.has_attr(n, &LocalName::from("poster"));
    p.dom.is_html(n, &local_name!("video")) && s.ready > 0 && (s.begun || !has_picture)
}

/// The program says how the sound of an element is doing.
pub fn heard(vm: &mut Vm, n: NodeId, how: Heard) {
    if !is_media(page(vm), n) {
        return;
    }
    let is_free = sound::films_are_on(vm);
    let all = page(vm).part::<All>();
    if !is_free && all.current.is_none() && how.now == Now::Playing {
        // Lost a while ago, and played on by whoever is at the player.
        all.current = Some(n);
    }
    if !is_on_air(vm, n) {
        return;
    }
    let s = state(vm, n);
    if how.now == Now::Paused && s.stops > 0 {
        s.stops -= 1;
        if !s.paused {
            // It has been told to go on since, and is about to.
            return;
        }
    }
    let is_there = matches!(
        how.now,
        Now::Ready | Now::Playing | Now::Paused | Now::Ended
    );
    let s = state(vm, n);
    let is_stream = s.stream.is_some();
    let length = how.length.filter(|_| !is_stream);
    let length = length.filter(|l| *l > 0.0 && *l != s.length);
    if let Some(l) = length {
        s.length = l;
        tell(vm, n, "durationchange");
    }
    let s = state(vm, n);
    if s.ready == 0 && is_there && !is_stream && (how.now == Now::Playing || s.length > 0.0) {
        s.ready = ENOUGH;
        for kind in ["loadedmetadata", "loadeddata", "canplay", "canplaythrough"] {
            tell(vm, n, kind);
        }
    }
    let s = state(vm, n);
    // One that is on its way elsewhere may still say where it was.
    let moved = is_there && how.now != Now::Ready && s.time != how.at && !s.seeking;
    if moved {
        // The word was a moment on its way, and a clock never steps back.
        let ahead = at(vm, n) - how.at;
        let is_late = how.now == Now::Playing && (0.0..1.0).contains(&ahead);
        state(vm, n).time = if is_late { how.at + ahead } else { how.at };
    }
    let runs = how.now == Now::Playing && !state(vm, n).seeking;
    let since = runs.then(|| page(vm).tasks.now());
    let s = state(vm, n);
    s.since = since;
    let was_paused = s.paused;
    match how.now {
        Now::Ready => page(vm).dom.version += 1,
        Now::Waiting => {
            if !was_paused && !std::mem::replace(&mut s.waiting, true) {
                tell(vm, n, "waiting");
            }
        }
        Now::Playing => {
            (s.paused, s.ended) = (false, false);
            let began = std::mem::take(&mut s.waiting) || was_paused;
            let all = std::mem::take(&mut s.playing);
            keep_word(vm, all);
            if was_paused {
                tell(vm, n, "play");
            }
            if began {
                tell(vm, n, "playing");
            }
        }
        Now::Paused => fall_silent(vm, n),
        Now::Ended => {
            if s.length.is_finite() {
                s.time = s.length;
            }
            s.ended = true;
            if page(vm).dom.has_attr(n, &local_name!("loop")) {
                begin(vm, n);
                tell(vm, n, "seeked");
                return;
            }
            tell(vm, n, "timeupdate");
            fall_silent(vm, n);
            tell(vm, n, "ended");
            return;
        }
        Now::Lost => {
            is_off(vm, n);
            tell(vm, n, "stalled");
            fall_silent(vm, n);
        }
        Now::Unplayable => return will_not_do(vm, n),
    }
    if moved {
        tell(vm, n, "timeupdate");
    }
    if was_paused != state(vm, n).paused || length.is_some() {
        redraw(vm, n);
    }
    if is_stream && moved {
        stream_changed(vm, n);
    }
}
/// The program has nothing more to do with it.
fn is_off(vm: &mut Vm, n: NodeId) {
    let s = state(vm, n);
    (s.is_placed, s.stops) = (false, 0);
    let all = page(vm).part::<All>();
    if !all.free.remove(&n) {
        all.current = None;
    }
}
/// What came from the address is no sound. The next one of a list may be.
fn will_not_do(vm: &mut Vm, n: NodeId) {
    is_off(vm, n);
    let s = state(vm, n);
    if let Some(source) = s.source.take() {
        s.passed.push(source);
        tell_for(vm, n, source, "error");
        if settle_on_one(vm, n) {
            return;
        }
    }
    let s = state(vm, n);
    (s.failed, s.network) = (true, NO_SOURCE);
    let old = std::mem::take(&mut s.playing);
    let why = "None of the sources can be played here.";
    refuse(vm, old, "NotSupportedError", why);
    tell(vm, n, "error");
    fall_silent(vm, n);
}
/// What was taken out of a document falls silent, unless it is back in one when
/// the script is done. Pages move a player to another place of theirs when that
/// is of another size, and whoever listens is to hear nothing of it.
pub fn disconnected(vm: &mut Vm, top: NodeId) {
    let Some(all) = page(vm).part_ref::<All>() else {
        return;
    };
    let on_air: Vec<NodeId> = all.free.iter().copied().chain(all.current).collect();
    for n in on_air {
        let p = page(vm);
        if (n == top || p.dom.ancestors(n).any(|a| a == top)) && !state(vm, n).paused {
            let node = wrap(vm, n);
            crate::task::queue(
                vm,
                |vm, v| {
                    let n = crate::conv::node(vm, v)?;
                    if !page(vm).dom.node(n).connected && !state(vm, n).paused {
                        hush(vm, n);
                        fall_silent(vm, n);
                    }
                    Ok(())
                },
                node,
            );
        }
    }
}

/// What the bar of an element shows.
pub struct Bar {
    pub is_on: bool,
    pub words: String,
}
/// Whether an element has a bar of ours.
pub fn has_bar(p: &Page, n: NodeId) -> bool {
    p.dom.is_html(n, &local_name!("audio")) && p.dom.has_attr(n, &local_name!("controls"))
}
/// Whether pressing an element starts or stops it: the bar of a sound, and the
/// button on a film as long as only its picture is seen.
pub fn is_pressed(p: &Page, n: NodeId) -> bool {
    if has_bar(p, n) {
        return true;
    }
    let is_free = p.part_ref::<All>().is_some_and(|a| a.free.contains(&n));
    let is_film = p.dom.is_html(n, &local_name!("video"));
    is_film && p.dom.has_attr(n, &local_name!("controls")) && is_free && !is_shown(p, n)
}
pub fn bar(vm: &mut Vm, n: NodeId) -> Option<Bar> {
    if !sounds(vm, n) || !has_bar(page(vm), n) {
        return None;
    }
    let title = title(page(vm), n);
    // Drawing changes nothing, so one that no script has asked for stays away.
    let all = page(vm).part_ref::<All>();
    let (is_on, at, length) = all
        .and_then(|a| a.of.get(&n))
        .map_or((false, 0.0, f64::NAN), |s| (!s.paused, s.time, s.length));
    // The place is only written down where it stands still, or the page would
    // have to be drawn anew all the time.
    let words = match (is_on, title.is_empty()) {
        (false, _) if at > 0.0 && length.is_finite() => {
            format!("{} / {}", clock(at), clock(length))
        }
        (_, false) => title,
        (true, true) if length.is_finite() => clock(length),
        (true, true) => String::new(),
        (false, true) => clock(at),
    };
    Some(Bar { is_on, words })
}
fn clock(seconds: f64) -> String {
    let all = seconds as u64;
    let (h, m, s) = (all / 3600, all / 60 % 60, all % 60);
    match h {
        0 => format!("{m}:{s:02}"),
        _ => format!("{h}:{m:02}:{s:02}"),
    }
}
/// Somebody tapped the bar: what is not heard begins, and either way they get
/// to where it can be paused and moved.
pub fn bar_pressed(vm: &mut Vm, n: NodeId) {
    if !sounds(vm, n) || state(vm, n).failed {
        return;
    }
    let s = state(vm, n);
    if std::mem::replace(&mut s.paused, false) {
        s.waiting = true;
        let network = s.network;
        if network == EMPTY {
            select(vm, n);
        } else {
            _ = no_later(vm, n);
        }
        tell(vm, n, "play");
        tell(vm, n, "waiting");
        if network == IDLE {
            begin(vm, n);
        }
    } else if sound::films_are_on(vm) {
        return pause(vm, n);
    }
    want(vm, Sound::Open(n));
}

/// Begins anew with the sources there are now.
fn load(vm: &mut Vm, n: NodeId) {
    let s = state(vm, n);
    let old = std::mem::take(&mut s.playing);
    let was = s.network;
    s.loads += 1;
    s.failed = false;
    (s.ready, s.length) = (0, f64::NAN);
    (s.ended, s.waiting) = (false, false);
    s.source = None;
    s.passed.clear();
    s.is_at_end = false;
    (s.time, s.since) = (0.0, None);
    (s.is_placed, s.stops) = (false, 0);
    (s.size, s.begun) = ([0; 2], false);
    (s.seeking, s.shows) = (false, false);
    let stream = s.stream.take();
    s.rate = s.default_rate;
    if was != EMPTY {
        s.paused = true;
        s.network = EMPTY;
    }
    refuse(vm, old, "AbortError", "Something else is to be played now.");
    if is_on_air(vm, n) {
        is_off(vm, n);
        want(vm, Sound::Stop(n));
    }
    if was == LOADING {
        tell(vm, n, "abort");
    }
    if was != EMPTY {
        tell(vm, n, "emptied");
    }
    if let Some(o) = stream {
        crate::stream::detach(vm, o);
    }
    select(vm, n);
}
/// Looks for a source once the script is done.
fn select(vm: &mut Vm, n: NodeId) {
    let s = state(vm, n);
    s.network = NO_SOURCE;
    s.turn += 1;
    let turn = s.turn;
    s.is_at_end = false;
    page(vm).part::<All>().busy.insert(n);
    let node = wrap(vm, n);
    let job = vm.new_array(vec![node, Value::from_u32(turn)]);
    crate::task::microtask(vm, look, job.into());
}
/// Whether there are players that wait until they are near what is in sight.
pub fn is_waiting(p: &Page) -> bool {
    p.part_ref::<All>().is_some_and(|a| !a.far.is_empty())
}
/// Those that have come near look for their sources, in a frame that has the
/// boxes up to date.
pub fn look_near(vm: &mut Vm) -> Res<()> {
    if !is_waiting(page(vm)) {
        return Ok(());
    }
    let all = std::mem::take(&mut page(vm).part::<All>().far);
    let mut left = Vec::new();
    for n in all {
        let p = page(vm);
        let far = crate::intersection::ahead(p).max(2.0);
        match crate::image::is_near(p, n, far) {
            true => go_on(vm, n)?,
            false => left.push(n),
        }
    }
    page(vm).part::<All>().far.append(&mut left);
    Ok(())
}
/// Something has asked for one that waits before it was in sight.
fn no_later(vm: &mut Vm, n: NodeId) -> Res<()> {
    let far = &mut page(vm).part::<All>().far;
    let Some(at) = far.iter().position(|&f| f == n) else {
        return Ok(());
    };
    far.remove(at);
    go_on(vm, n)
}
fn go_on(vm: &mut Vm, n: NodeId) -> Res<()> {
    page(vm).part::<All>().busy.insert(n);
    crate::windows::in_realm_of(vm, n, |vm| look_at_sources(vm, n))
}
/// Whether an element is to wait. One without a box is never near.
fn is_far(p: &Page, n: NodeId) -> bool {
    crate::image::is_lazy(&p.dom, n) && !crate::image::is_near(p, n, 0.0)
}
fn look(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = crate::conv::node(vm, v[0])?;
    if f64::from(state(vm, n).turn) != vm.to_number(v[1])? {
        return Ok(());
    }
    look_at_sources(vm, n)
}
fn look_at_sources(vm: &mut Vm, n: NodeId) -> Res<()> {
    if is_waiting(page(vm)) {
        page(vm).part::<All>().far.retain(|&f| f != n);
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
    if state(vm, n).paused && is_far(page(vm), n) {
        let all = page(vm).part::<All>();
        all.busy.remove(&n);
        all.far.push(n);
        page(vm).tasks.draw();
        return Ok(());
    }
    state(vm, n).network = LOADING;
    tell(vm, n, "loadstart");
    let object = state(vm, n).object;
    let film = crate::stream::is(vm, object).map(|o| (o, String::new()));
    let film = film.or_else(|| {
        let whole = crate::html::address(vm, n, own.as_ref()?)?;
        let film = crate::stream::behind(vm, &whole)?;
        crate::csp::may_show(vm, n, crate::csp::What::Media, &whole).then_some((film, whole))
    });
    if let Some((film, url)) = film {
        put_together(vm, n, film, url);
        return Ok(());
    }
    if state(vm, n).object.is_null() && sounds(vm, n) {
        if settle_on_one(vm, n) {
            return Ok(());
        }
        if own.is_none() {
            // Each was told, and another may be added yet.
            page(vm).part::<All>().busy.remove(&n);
            state(vm, n).network = NO_SOURCE;
            return Ok(());
        }
    }
    if own.is_none() && state(vm, n).object.is_null() {
        try_next(vm, n);
        return Ok(());
    }
    let url = own.filter(|s| !s.is_empty());
    let url = url.and_then(|u| crate::html::address(vm, n, &u));
    // Where nothing can be played, the page is told of its rules all the same.
    if let Some(u) = url.as_deref().filter(|_| !sounds(vm, n)) {
        crate::csp::may_show(vm, n, crate::csp::What::Media, u);
    }
    if let Some(u) = url {
        state(vm, n).url = u;
    } else if state(vm, n).object.is_null() {
        // Nobody has to look further to tell that this is no address.
        state(vm, n).failed = true;
    }
    let node = wrap(vm, n);
    let turn = state(vm, n).turn;
    let job = vm.new_array(vec![node, Value::from_u32(turn)]);
    crate::task::queue(vm, give_up, job.into());
    Ok(())
}
/// Where nothing can be played, each source of a list is still taken in its
/// turn and told that it will not do, as scripts put another one in its place.
fn try_next(vm: &mut Vm, n: NodeId) {
    while let Some(s) = next_source(vm, n) {
        state(vm, n).passed.push(s);
        let src = page(vm).dom.attr(s, &local_name!("src")).cloned();
        let src = src.filter(|t| !t.is_empty());
        let src = src.filter(|_| is_for_this_window(vm, s));
        let url = src.and_then(|t| crate::html::address(vm, n, &t));
        let url = url.filter(|u| crate::csp::may_show(vm, n, crate::csp::What::Media, u));
        let Some(url) = url else {
            tell_for(vm, n, s, "error");
            continue;
        };
        let m = state(vm, n);
        (m.url, m.network) = (url, LOADING);
        let turn = m.turn;
        let node = wrap(vm, n);
        vm.root(node);
        let source = wrap(vm, s);
        let job = vm.new_array(vec![node, Value::from_u32(turn), source]);
        return crate::task::queue(vm, source_failed, job.into());
    }
    page(vm).part::<All>().busy.remove(&n);
    let s = state(vm, n);
    s.network = NO_SOURCE;
    s.is_at_end = true;
}
/// The source after the one that was tried last. What was put before that one
/// since is not looked at any more.
fn next_source(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    let passed = std::mem::take(&mut state(vm, n).passed);
    let dom = &page(vm).dom;
    let is_child = |s: &&NodeId| dom.parent(**s) == Some(n);
    let after = passed.last().filter(is_child).copied();
    let mut next = match after {
        Some(s) => dom.next(s),
        None => dom.child_elements(n).next(),
    };
    while let Some(s) = next {
        if dom.is_html(s, &local_name!("source")) && !passed.contains(&s) {
            break;
        }
        next = dom.next(s);
    }
    state(vm, n).passed = passed;
    next
}
fn source_failed(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = crate::conv::node(vm, v[0])?;
    if f64::from(state(vm, n).turn) != vm.to_number(v[1])? {
        return Ok(());
    }
    let s = crate::conv::node(vm, v[2])?;
    // One that was taken away meanwhile has nothing to do with it any more.
    if page(vm).dom.parent(s) == Some(n) {
        tell_for(vm, n, s, "error");
    }
    try_next(vm, n);
    Ok(())
}
/// Goes on with the list of an element that had come to its end.
fn go_on_with_list(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = crate::conv::node(vm, v[0])?;
    if f64::from(state(vm, n).turn) == vm.to_number(v[1])? {
        try_next(vm, n);
    }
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
    s.failed = true;
    let old = std::mem::take(&mut s.playing);
    let why = "None of the sources can be played here.";
    refuse(vm, old, "NotSupportedError", why);
    fire(vm, Target::Node(n), "error", QUIET).map(|_| ())
}

pub fn attribute_changed(vm: &mut Vm, n: NodeId, name: &LocalName, new: Option<&Text>) {
    let p = page(vm);
    if *name == local_name!("loading") && is_media(p, n) && !crate::image::is_lazy(&p.dom, n) {
        _ = no_later(vm, n);
        return;
    }
    if *name != local_name!("src") {
        return;
    }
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
    let network = state(vm, m).network;
    let is_open = network == EMPTY || (network == NO_SOURCE && sounds(vm, m));
    let p = page(vm);
    if !source || p.dom.has_attr(m, &local_name!("src")) {
        return;
    }
    if is_open {
        return select(vm, m);
    }
    let s = state(vm, m);
    if std::mem::take(&mut s.is_at_end) {
        let turn = s.turn;
        page(vm).part::<All>().busy.insert(m);
        let node = wrap(vm, m);
        let job = vm.new_array(vec![node, Value::from_u32(turn)]);
        crate::task::microtask(vm, go_on_with_list, job.into());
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
    let all = page(vm).part::<All>();
    if let Some(s) = all.of.get_mut(&m) {
        // One that comes back is looked at again.
        s.passed.retain(|s| !removed.contains(s));
    }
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

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use std::time::Duration;

    fn page(html: &str) -> LivePage {
        let options = Options {
            fonts: Some(std::rc::Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read(html);
        p.end();
        p.run(Duration::from_millis(200));
        p
    }

    #[test]
    fn each_source_is_tried_in_its_turn_but_for_one_of_another_window() {
        let mut p = page(
            "<!DOCTYPE html><script>var all = [];
            var heard = e => all.push(e.type + (e.target.id || ''))</script>
            <video id=v onloadstart=heard(event)><source id=a src=/a media='not all'
            onerror=heard(event)><source id=b src=/b onerror=heard(event)></video>",
        );
        let told = "[all.join(), v.currentSrc, v.networkState].join(' ')";
        assert_eq!(
            p.eval(told).as_deref(),
            Ok("loadstartv,errora,errorb https://example.org/b 3")
        );
        // Another one goes on where the list was at its end.
        let more = "var c = document.createElement('source'); c.id = 'c'; c.src = '/c';
            c.onerror = heard; all = []; v.append(c); ''";
        assert_eq!(p.eval(more).as_deref(), Ok(""));
        p.run(Duration::from_millis(200));
        assert_eq!(
            p.eval(told).as_deref(),
            Ok("errorc https://example.org/c 3")
        );
    }
    #[test]
    fn a_lazy_player_that_is_far_away_waits() {
        let mut p = page(
            "<!DOCTYPE html><script>var begun = [];</script>
            <video loading=lazy src=/a onloadstart='begun.push(1)'></video>
            <video id=v loading=lazy src=/b onloadstart='begun.push(2)'
            style='position:absolute;top:90000px'></video>",
        );
        p.run(Duration::from_millis(200));
        assert_eq!(p.eval("begun.join()").as_deref(), Ok("1"));
        assert_eq!(p.eval("v.loading = 'eager'").as_deref(), Ok("eager"));
        p.run(Duration::from_millis(200));
        assert_eq!(p.eval("begun.join()").as_deref(), Ok("1,2"));
    }
    #[test]
    fn tracks_without_a_name_are_found_by_none_and_all_of_scripts_are_turned_on() {
        let mut p = page(
            "<!DOCTYPE html><video id=v><track kind=metadata default><track kind=metadata>
            <track kind=metadata default></video>",
        );
        assert_eq!(
            p.eval("[...v.textTracks].map(t => t.mode).join()")
                .as_deref(),
            Ok("hidden,disabled,hidden")
        );
        assert_eq!(
            p.eval(
                "var w = document.createElement('video'), t = w.addTextTrack('subtitles');
                [w.textTracks.getTrackById('') === t, w.textTracks.getTrackById('x'),
                 new VTTCue(0, 1, '').getCueAsHTML().childNodes.length].join()"
            )
            .as_deref(),
            Ok("true,,1")
        );
    }
}
