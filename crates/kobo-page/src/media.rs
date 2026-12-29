//! `audio` and `video`. Of a video nothing is ever played: a page is told at
//! once that no source of its will do, and shows whatever it has for that case.
//! The same goes for sound in a program that plays none.
//!
//! In one that does, see [`crate::sound`], a page hears that its sound is there
//! to be played, but not how long it is: nothing of it is fetched before
//! somebody wants to hear it. Pages know this from telephones, which save their
//! owners' money the same way.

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
use std::time::Duration;

const EMPTY: u8 = 0;
const IDLE: u8 = 1;
const LOADING: u8 = 2;
const NO_SOURCE: u8 = 3;
/// As much as anybody needs has come.
const ENOUGH: u8 = 4;
/// So long after a tap a page may start a sound that it was tapped for. On a
/// slow reader that has to fetch a list first, it takes a while.
const MEANT: Duration = Duration::from_secs(20);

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
    ready: u8,
    /// In seconds, and no number as long as nobody knows.
    length: f64,
    ended: bool,
    /// It is to be heard and is not, and the page was told so.
    waiting: bool,
    /// The `source` that the address is from, and those that will not do.
    source: Option<NodeId>,
    passed: Vec<NodeId>,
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
            ready: 0,
            length: f64::NAN,
            ended: false,
            waiting: false,
            source: None,
            passed: Vec::new(),
        }
    }
}
#[derive(Default)]
struct All {
    of: HashMap<NodeId, Media>,
    /// Those with something under way that the page will hear of.
    busy: HashSet<NodeId>,
    /// The one that the program was asked to play last.
    current: Option<NodeId>,
    /// Somebody has started a sound here. The next one of a list follows by
    /// itself then.
    is_wanted: bool,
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
        self.busy.iter().copied().chain(self.current).collect()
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

/// Stretches of time, of which there is one at most.
struct Ranges(Option<f64>);
host_data!(Ranges, |_s, _m| {});
pub static TIME_RANGES: Interface = Interface {
    name: "TimeRanges",
    attrs: &[ro("length", |vm, c| {
        let one = ranges(vm, c)?.is_some();
        Ok(Value::int(one.into()))
    })],
    methods: &[
        op("start", 1, |vm, c| time_at(vm, c).map(|_| Value::ZERO)),
        op("end", 1, |vm, c| time_at(vm, c).map(Value::num)),
    ],
    ..INTERFACE
};
fn ranges(vm: &mut Vm, c: &Call) -> Res<Option<f64>> {
    match vm.host_data::<Ranges>(c.this) {
        Some(r) => Ok(r.0),
        None => illegal_this(vm),
    }
}
fn time_at(vm: &mut Vm, c: &Call) -> Res<f64> {
    let end = ranges(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = vm.to_uint32(i)?;
    if let (0, Some(end)) = (i, end) {
        return Ok(end);
    }
    Err(dom_error(vm, "IndexSizeError", "There is no such stretch."))
}
fn no_ranges(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let proto = crate::idl::install(vm, &TIME_RANGES);
    Ok(vm.new_with(proto, Kind::host(Ranges(None))).into())
}
/// Any second of a sound can be gone to, unless it is a station.
fn seekable(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let end = Some(state(vm, n).length).filter(|l| l.is_finite());
    let proto = crate::idl::install(vm, &TIME_RANGES);
    Ok(vm.new_with(proto, Kind::host(Ranges(end))).into())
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
        let n = this(vm, c)?;
        Ok(Value::int(state(vm, n).ready.into()))
    }),
    ro("seeking", |vm, c| {
        this(vm, c)?;
        Ok(Value::FALSE)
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
    ro("buffered", no_ranges),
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
            true => sound::can_play(&kind),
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
        let s = state(vm, n);
        if !std::mem::replace(&mut s.paused, true) {
            let old = std::mem::take(&mut s.playing);
            refuse(vm, old, "AbortError", "It was stopped before it began.");
            tell(vm, n, "pause");
            if page(vm).part::<All>().current == Some(n) {
                want(vm, Sound::Pause(n));
                redraw(vm, n);
            }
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
            go_to(vm, n, x);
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
    page(vm).dom.is_html(n, &local_name!("audio")) && sound::is_on(vm)
}
/// A page makes no sound that nobody has asked for, and starts none that its
/// own script has silenced: pages do that to find out what they may.
fn may_begin(vm: &mut Vm, n: NodeId) -> bool {
    if is_muted(vm, n) || state(vm, n).volume == 0.0 {
        return false;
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
    let all = page(vm).part::<All>();
    all.is_wanted = true;
    let before = all.current.replace(n).filter(|&b| b != n);
    if let Some(b) = before {
        fall_silent(vm, b);
    }
    let title = title(page(vm), n);
    let s = state(vm, n);
    if std::mem::take(&mut s.ended) {
        s.time = 0.0;
    }
    let what = Sound::Play {
        node: n,
        url: s.url.clone(),
        title,
        from: s.time,
    };
    want(vm, what);
    redraw(vm, n);
}
/// Another sound is heard now, or the program has put this one away.
fn fall_silent(vm: &mut Vm, n: NodeId) {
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
    s.time = to;
    s.ended = false;
    if s.ready == 0 || s.length.is_infinite() {
        // It will begin there.
        return;
    }
    if page(vm).part::<All>().current == Some(n) {
        want(vm, Sound::Seek(n, to));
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
        let known = sound::address(&url)?;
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
        let will_do = kind.is_none_or(|k| {
            let k = k.to_str();
            k.trim().is_empty() || !sound::can_play(&k).is_empty()
        });
        let own = p.dom.attr(s, &src).cloned().filter(|_| will_do);
        if let Some((url, from)) = own.and_then(|a| whole(vm, &a)) {
            return Some((Some(s), url, from));
        }
        state(vm, n).passed.push(s);
        tell(vm, s, "error");
    }
    None
}
/// Takes the next source that may do. False when there is none.
fn settle_on_one(vm: &mut Vm, n: NodeId) -> bool {
    let Some((source, url, from)) = choose(vm, n) else {
        return false;
    };
    page(vm).part::<All>().busy.remove(&n);
    let s = state(vm, n);
    (s.source, s.url, s.network) = (source, url, IDLE);
    if s.time == 0.0 {
        s.time = from;
    }
    let is_awaited = !s.paused;
    tell(vm, n, "suspend");
    if is_awaited {
        begin(vm, n);
    }
    true
}

/// The program says how the sound of an element is doing.
pub fn heard(vm: &mut Vm, n: NodeId, how: Heard) {
    if !is_media(page(vm), n) {
        return;
    }
    let all = page(vm).part::<All>();
    if all.current.is_none() && how.now == Now::Playing {
        // Lost a while ago, and played on by whoever is at the player.
        all.current = Some(n);
    }
    if all.current != Some(n) {
        return;
    }
    let is_there = matches!(how.now, Now::Playing | Now::Paused | Now::Ended);
    let s = state(vm, n);
    let length = how.length.filter(|l| *l > 0.0 && *l != s.length);
    if let Some(l) = length {
        s.length = l;
        tell(vm, n, "durationchange");
    }
    let s = state(vm, n);
    if s.ready == 0 && is_there && (how.now == Now::Playing || s.length > 0.0) {
        s.ready = ENOUGH;
        for kind in ["loadedmetadata", "loadeddata", "canplay", "canplaythrough"] {
            tell(vm, n, kind);
        }
    }
    let s = state(vm, n);
    let moved = is_there && s.time != how.at;
    if moved {
        s.time = how.at;
    }
    let was_paused = s.paused;
    match how.now {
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
            page(vm).part::<All>().current = None;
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
}
/// What came from the address is no sound. The next one of a list may be.
fn will_not_do(vm: &mut Vm, n: NodeId) {
    page(vm).part::<All>().current = None;
    let s = state(vm, n);
    if let Some(source) = s.source.take() {
        s.passed.push(source);
        tell(vm, source, "error");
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
    let all = page(vm).part_ref::<All>();
    let Some(n) = all.and_then(|a| a.current) else {
        return;
    };
    let p = page(vm);
    if (n == top || p.dom.ancestors(n).any(|a| a == top)) && !state(vm, n).paused {
        let node = wrap(vm, n);
        crate::task::queue(
            vm,
            |vm, v| {
                let n = crate::conv::node(vm, v)?;
                if !page(vm).dom.node(n).connected && !state(vm, n).paused {
                    want(vm, Sound::Pause(n));
                    fall_silent(vm, n);
                }
                Ok(())
            },
            node,
        );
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
        }
        tell(vm, n, "play");
        tell(vm, n, "waiting");
        if network == IDLE {
            begin(vm, n);
        }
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
    s.time = 0.0;
    s.rate = s.default_rate;
    if was != EMPTY {
        s.paused = true;
        s.network = EMPTY;
    }
    refuse(vm, old, "AbortError", "Something else is to be played now.");
    let all = page(vm).part::<All>();
    if all.current == Some(n) {
        all.current = None;
        want(vm, Sound::Stop(n));
    }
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
    // Where nothing can be played, the page is told of its rules all the same.
    if let Some(u) = url.as_deref().filter(|_| !sounds(vm, n)) {
        crate::csp::may_show(vm, n, crate::csp::What::Media, u);
    }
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
    let network = state(vm, m).network;
    let is_open = network == EMPTY || (network == NO_SOURCE && sounds(vm, m));
    let p = page(vm);
    if source && !p.dom.has_attr(m, &local_name!("src")) && is_open {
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
