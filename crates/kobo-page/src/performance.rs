//! `performance`: the page's clock, and the marks and measures scripts make
//! with it.

mod inputs;
mod long;
mod painted;
mod paints;
mod shifts;
mod shown;

use crate::as_owner;
use crate::conv;
use crate::error::dom_error;
use crate::event::{dispatch, trusted, Target, EVENT_TARGET, QUIET};
use crate::fetch::mime::Mime;
use crate::handler::on;
use crate::idl::{
    construct, illegal_this, members, need, new_object, op, ro, single, this_single, Interface,
    INTERFACE,
};
use crate::net::{Arrival, Trip};
use crate::page::{page, Page, Part};
pub use inputs::{begins, ends, Seen};
use kobo_dom::Text;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
pub use long::ran;
use painted::Painted;
pub use shown::changed;
use std::any::Any;
use std::time::{Duration, Instant};

struct Entry {
    kind: &'static str,
    name: Text,
    start: f64,
    duration: f64,
    detail: Value,
    trip: Option<Box<Trip>>,
    /// For an event that a person has brought about.
    timed: Option<Box<inputs::Timed>>,
    /// What an entry of one of the newer kinds says, in the order of its
    /// interface.
    more: Vec<Value>,
}
impl Entry {
    /// One that says no more than its times.
    fn plain(kind: &'static str, name: Text, start: f64, duration: f64) -> Entry {
        Entry {
            kind,
            name,
            start,
            duration,
            detail: Value::NULL,
            trip: None,
            timed: None,
            more: Vec::new(),
        }
    }
}
impl HostData for Entry {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.detail);
        m.values(&self.more);
    }
}
/// What `getEntries` was asked of: the page's entries or an observer's.
struct Entries(Vec<Obj>);
impl HostData for Entries {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.0.iter().for_each(|&o| m.object(o));
    }
}
#[derive(Default)]
struct Observer {
    callback: Value,
    /// Observes one kind at a time, by `type`, or several by `entryTypes`.
    /// It cannot do both.
    single: Option<bool>,
    kinds: Vec<String>,
    waiting: Vec<Obj>,
    /// Whether it has yet to hear how many entries were not kept, and whether
    /// it is to hear that even if there is nothing else to tell.
    first: bool,
    owed: bool,
    /// Which of the kinds that are found by looking at the page it asked for,
    /// when, and whether it wants what was before.
    asked: Vec<(usize, f64, bool)>,
    /// How many milliseconds an event takes at least that it hears of.
    least: f64,
}
impl HostData for Observer {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.callback);
        self.waiting.iter().for_each(|&o| m.object(o));
    }
}

/// Points in the life of a page that `performance.timing` tells of.
#[derive(Clone, Copy)]
pub enum Moment {
    Interactive,
    ContentStart,
    ContentEnd,
    Complete,
    LoadStart,
    LoadEnd,
}
#[derive(Default)]
struct Timeline {
    /// Milliseconds since 1970 when the page's clock stood at zero.
    origin: f64,
    moments: [f64; 6],
    entries: Vec<Obj>,
    observers: Vec<Obj>,
    /// What was loaded, when it began and when it was there. Hardly a page asks,
    /// so entries are only made of them when one does.
    trips: Vec<(Trip, f64, f64)>,
    /// How many entries for them there may be, unless the page says otherwise.
    most: Option<usize>,
    /// How many there are, besides those that were not made yet.
    made: usize,
    /// Those that there was no room for, until the page has been told.
    late: Vec<Obj>,
    /// How many there never was any room for.
    dropped: usize,
    /// Tells this visit to a page from others. A worker has none.
    visit: u64,
    /// Whether the page is about to be told that there is no room.
    is_full: bool,
    /// Whether the observers are about to be told.
    telling: bool,
    /// How many frames were looked at for something to see, or [`LOOKS`] when
    /// there was something.
    looks: u8,
    painted: Painted,
    /// `performance`, its `timing` and `navigation`, and the kinds of entries.
    singles: Vec<Value>,
}
impl Part for Timeline {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.entries.iter().for_each(|&o| m.object(o));
        self.late.iter().for_each(|&o| m.object(o));
        self.observers.iter().for_each(|&o| m.object(o));
        m.values(&self.singles);
    }
}
fn part(vm: &mut Vm) -> &mut Timeline {
    page(vm).part()
}
/// Notes when something happened, the first time it does.
pub fn note(vm: &mut Vm, what: Moment) {
    let now = page(vm).time();
    let at = &mut part(vm).moments[what as usize];
    if *at == 0.0 {
        *at = now;
    }
}

/// When `load` was told, or is about to be.
pub fn loaded_at(vm: &mut Vm) -> Option<f64> {
    let at = part(vm).moments[Moment::LoadStart as usize];
    (at > 0.0).then_some(at)
}

const KINDS: &[&str] = &[
    "container",
    "element",
    "event",
    "first-input",
    "largest-contentful-paint",
    "layout-shift",
    "longtask",
    "mark",
    "measure",
    "navigation",
    "paint",
    "resource",
];
/// Those of workers too.
const OF_WORKERS: &[&str] = &["mark", "measure", "resource"];
/// Those that ask for work with every frame. A screen that shows but a few in a
/// second is no place to find out how smoothly a page moves.
const OF_QUICK: &[&str] = &["layout-shift"];
const QUICK: Duration = Duration::from_millis(50);
/// So many things that were loaded are kept for a page that has not said how
/// many it wants.
const TRIPS: usize = 250;

/// A frame was drawn. The first one with anything of a window in it is noted
/// for whoever asks how long the reader had to wait.
pub fn drew(vm: &mut Vm) {
    let p = page(vm);
    if !crate::layout::is_there(p) {
        // Without boxes nothing is drawn, and nobody has asked for styles.
        return;
    }
    let all = crate::frame::windows(p);
    let waits = |r: &RealmId| p.part_of::<Timeline>(*r).is_some_and(|t| t.looks < LOOKS);
    if !all.iter().any(waits) && is_awaited(p) {
        p.part::<Awaited>().paint = false;
    }
    let now = p.time();
    for r in all {
        let p = page(vm);
        let waits = p.part_of::<Timeline>(r).is_some_and(|t| t.looks < LOOKS);
        if !waits && !shown::is_due(p, r) {
            continue;
        }
        vm.in_realm(r, |vm| {
            // Nothing is seen of a page that still waits for its styles.
            if crate::held::holds(vm) {
                return;
            }
            if waits {
                note_drawn(vm, now);
            }
            shown::drew(vm, now);
        });
    }
}
/// When the first text or picture of this window was painted.
fn first_content(vm: &mut Vm) -> Option<f64> {
    let all = part(vm).entries.clone();
    let vm = &*vm;
    let mut all = all
        .into_iter()
        .filter_map(|o| vm.host_data::<Entry>(o.into()));
    let first = all.find(|e| e.kind == "paint" && e.name == Text::from("first-contentful-paint"));
    first.map(|e| e.start)
}
/// When a file was there that this window asked for, and how large it is.
fn came(vm: &mut Vm, url: &str) -> Option<(f64, usize)> {
    let of = |t: &Trip, end: f64| (t.url == url).then_some((end, t.size));
    if let Some(found) = part(vm).trips.iter().rev().find_map(|t| of(&t.0, t.2)) {
        return Some(found);
    }
    let all = part(vm).entries.clone();
    let vm = &*vm;
    let mut all = all.into_iter().rev();
    all.find_map(|o| {
        let e = vm.host_data::<Entry>(o.into())?;
        of(e.trip.as_deref()?, e.start + e.duration)
    })
}
fn note_drawn(vm: &mut Vm, start: f64) {
    part(vm).looks += 1;
    let Some(doc) = page(vm).document else { return };
    let now = painted::look(vm, doc);
    let was = std::mem::replace(&mut part(vm).painted, now);
    let kinds = [
        (Painted::Something, "first-paint"),
        (Painted::Content, "first-contentful-paint"),
    ];
    for (_, name) in kinds.into_iter().filter(|k| was < k.0 && k.0 <= now) {
        let e = Entry::plain("paint", name.into(), start, 0.0);
        let o = new_object(vm, &PERFORMANCE_PAINT_TIMING, e);
        _ = add(vm, o);
    }
    match now {
        Painted::Content => part(vm).looks = LOOKS,
        // What was painted once stays so.
        _ => part(vm).painted = was.max(now),
    }
}
/// What the scripts of the page wait to hear of its frames.
#[derive(Default)]
struct Awaited {
    /// The first paint in some window.
    paint: bool,
    /// Whatever it shows.
    shown: bool,
    /// How many files there were that may be painted.
    news: u32,
}
impl Part for Awaited {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, _: &mut Marker) {}
}
/// Whether frames are to be made for those who wait to hear of the first one
/// that shows something.
pub fn is_awaited(p: &Page) -> bool {
    p.part_ref::<Awaited>().is_some_and(|a| a.paint || a.shown)
}
fn await_paint(vm: &mut Vm) {
    if part(vm).looks < LOOKS && !crate::workers::is_worker(vm) {
        let p = page(vm);
        p.part::<Awaited>().paint = true;
        p.tasks.draw();
    }
}
/// So many frames are looked at. A page that shows nothing by then is hardly
/// one to be read.
const LOOKS: u8 = 100;
/// There is a new file, so that a frame may show something else than before
/// though the page has not changed.
pub fn news(p: &mut Page) {
    let a = p.part::<Awaited>();
    a.news = a.news.wrapping_add(1);
    if a.paint || a.shown {
        p.tasks.draw();
    }
}
/// The window with this document was scrolled.
pub fn scrolled(vm: &mut Vm, doc: kobo_dom::NodeId) {
    let r = page(vm).realm_of_doc(doc);
    vm.in_realm(r, |vm| shown::input(vm, true));
}
/// Something that the page asked for is there.
pub fn went(vm: &mut Vm, t: Trip) {
    vm.in_realm(t.realm, |vm| {
        if page(vm).document.is_none() && !crate::workers::is_worker(vm) {
            return;
        }
        news(page(vm));
        let end = page(vm).time();
        let took = kobo_js::clock::now().saturating_duration_since(t.start);
        let start = (end - took.as_secs_f64() * 1e3).max(0.0);
        let p = part(vm);
        // Times are told in steps, so of two that were asked for within one,
        // the later could seem to be the earlier.
        let before = p.trips.last().filter(|b| b.0.start <= t.start);
        let start = before.map_or(start, |b| start.max(b.1)).min(end);
        let mut all = p.observers.clone().into_iter();
        let waits = |vm: &mut Vm, o: Obj| {
            let o = vm.host_data::<Observer>(o.into());
            o.is_some_and(|o| o.kinds.iter().any(|k| k == "resource"))
        };
        let is_heard = all.any(|o| waits(vm, o));
        let p = part(vm);
        if p.has_room() && !p.is_full && !is_heard {
            p.trips.push((t, start, end));
            return;
        }
        make_trips(vm);
        let o = made_of(vm, (t, start, end));
        vm.root(o.into());
        _ = tell_of(vm, o);
        let p = part(vm);
        if p.has_room() && !p.is_full {
            p.entries.push(o);
            p.made += 1;
            return;
        }
        p.late.push(o);
        p.dropped += 1;
        if !std::mem::replace(&mut p.is_full, true) {
            crate::task::queue(vm, full, Value::UNDEFINED);
        }
    });
}
/// The same for a request of which nothing more is waited for.
pub fn is_there(vm: &mut Vm, id: u64) {
    let trip = page(vm).wire.borrow_mut().went(id, &Arrival::Done);
    if let Some(trip) = trip {
        went(vm, trip);
    }
}
impl Timeline {
    fn has_room(&self) -> bool {
        self.made + self.trips.len() < self.most.unwrap_or(TRIPS)
    }
}
/// Asks the page to make room for what has none, as long as that helps.
fn full(vm: &mut Vm, _: Value) -> Res<()> {
    loop {
        let before = part(vm).late.len();
        if before == 0 {
            break;
        }
        if !part(vm).has_room() {
            let kind = "resourcetimingbufferfull";
            let e = trusted(vm, &crate::event::EVENT, kind, QUIET, &[]);
            if let Some(o) = part(vm).singles[0].as_object() {
                dispatch(vm, Target::Obj(o), e)?;
            }
        }
        let p = part(vm);
        let room = p
            .most
            .unwrap_or(TRIPS)
            .saturating_sub(p.made + p.trips.len());
        let n = room.min(p.late.len());
        p.entries.extend(p.late.drain(..n));
        p.made += n;
        p.dropped = p.dropped.saturating_sub(n);
        if before <= p.late.len() {
            p.late.clear();
        }
    }
    part(vm).is_full = false;
    Ok(())
}
fn made_of(vm: &mut Vm, (t, start, end): (Trip, f64, f64)) -> Obj {
    let name = conv::from_utf8(t.url.as_bytes());
    let mut e = Entry::plain("resource", name, start, end - start);
    e.trip = Some(Box::new(t));
    new_object(vm, &PERFORMANCE_RESOURCE_TIMING, e)
}
fn make_trips(vm: &mut Vm) {
    for t in std::mem::take(&mut part(vm).trips) {
        let o = made_of(vm, t);
        part(vm).entries.push(o);
        part(vm).made += 1;
    }
}
/// What there is to say of how something was loaded. All moments before the
/// answer are the first one: the network is another program's work.
fn trip(vm: &mut Vm, c: &Call) -> Res<Value> {
    let e = entry_of(vm, c.this)?;
    let (start, end) = (e.start, e.start + e.duration);
    let Some(t) = &e.trip else {
        let line = match c.data {
            15 => own_server_timing(vm),
            _ => String::new(),
        };
        return Ok(match c.data {
            10 => vm.new_str("navigation"),
            11..=13 => vm.new_str(""),
            14 => vm.new_str("non-blocking"),
            15 => all_served(vm, &line)?,
            _ => Value::ZERO,
        });
    };
    let after = |at: Instant| {
        let at = start + at.saturating_duration_since(t.start).as_secs_f64() * 1e3;
        // Whole tenths, as all times here.
        ((at * 10.0).floor() / 10.0).clamp(start, end)
    };
    // What happened on the way is for those who may know of all of it.
    let turned = t.turned.filter(|_| t.open).map(after);
    let size = |more: usize| if t.open { (t.size + more) as f64 } else { 0.0 };
    let text = match c.data {
        0 => return Ok(Value::ZERO),
        1 => return Ok(Value::num(turned.unwrap_or(start))),
        2 | 16 if !t.open || c.data == 16 && !t.is_safe => return Ok(Value::ZERO),
        2 | 16 => return Ok(Value::num(turned.unwrap_or(start))),
        3 => {
            let at = t.head.filter(|_| t.open).map_or(0.0, after);
            return Ok(Value::num(at));
        }
        4 => return Ok(Value::num(end)),
        // The size of the head is said to be this, as nobody is to learn it.
        5 => return Ok(Value::num(if t.head.is_some() { size(300) } else { 0.0 })),
        6 => return Ok(Value::num(size(0))),
        7 => {
            return Ok(Value::from_u32(if t.readable {
                t.status.into()
            } else {
                0
            }))
        }
        8 => return Ok(Value::num(turned.map_or(0.0, |_| start))),
        9 => return Ok(Value::num(turned.unwrap_or(0.0))),
        10 => t.initiator.to_string(),
        13 => {
            let kind = t.kind.as_deref().and_then(Mime::parse);
            kind.map_or(String::new(), |k| k.minimal())
        }
        14 => "non-blocking".into(),
        15 => {
            let line = t.server.clone().unwrap_or_default();
            return all_served(vm, &line);
        }
        _ => String::new(),
    };
    Ok(vm.new_str(&text))
}
/// What the server of the page in front has said.
fn own_server_timing(vm: &mut Vm) -> String {
    if vm.realm() != crate::windows::MAIN {
        return String::new();
    }
    let all = page(vm).options.headers.iter();
    let all = all.filter(|h| h.0.eq_ignore_ascii_case("server-timing"));
    let all: Vec<&str> = all.map(|h| &*h.1).collect();
    all.join(",")
}
fn all_served(vm: &mut Vm, line: &str) -> Res<Value> {
    let all = server_timing(line).into_iter().map(|s| {
        let o = new_object(vm, &PERFORMANCE_SERVER_TIMING, s);
        vm.root(o.into());
        o.into()
    });
    let all = all.collect();
    conv::frozen(vm, all)
}

/// What a server says of its own work: a name, how long it took and a word
/// about it.
struct Served(String, f64, String);
crate::idl::plain_data!(Served);
pub static PERFORMANCE_SERVER_TIMING: Interface = Interface {
    name: "PerformanceServerTiming",
    attrs: &[
        ro("name", served).with(0),
        ro("duration", served).with(1),
        ro("description", served).with(2),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        served(vm, c)?;
        json(vm, c.this, &["name", "duration", "description"])
    })],
    ..INTERFACE
};
fn served(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(s) = vm.host_data::<Served>(c.this) else {
        return illegal_this(vm);
    };
    let text = match c.data {
        0 => s.0.clone(),
        1 => return Ok(Value::num(s.1)),
        _ => s.2.clone(),
    };
    Ok(vm.new_str(&text))
}
/// Reads a `Server-Timing` header.
fn server_timing(line: &str) -> Vec<Served> {
    let mut all = Vec::new();
    for one in parts(line, ',') {
        let mut parts = parts(one, ';').into_iter();
        let name = parts.next().unwrap_or("").trim();
        if name.is_empty() {
            continue;
        }
        let (mut took, mut about) = (None, None);
        for p in parts {
            let (key, value) = p.split_once('=').unwrap_or((p, ""));
            let value = value.trim();
            let value = match value.strip_prefix('"') {
                Some(v) => {
                    let mut out = String::new();
                    let mut signs = v.chars();
                    while let Some(c) = signs.next().filter(|&c| c != '"') {
                        out.extend(if c == '\\' { signs.next() } else { Some(c) });
                    }
                    out
                }
                None => value.split_whitespace().next().unwrap_or("").into(),
            };
            match &*key.trim().to_ascii_lowercase() {
                "dur" if took.is_none() => took = Some(value.parse().unwrap_or(0.0)),
                "desc" if about.is_none() => about = Some(value),
                _ => {}
            }
        }
        let (took, about) = (took.unwrap_or(0.0), about.unwrap_or_default());
        all.push(Served(name.into(), took, about));
    }
    all
}
/// What stands between signs of a kind that are not in quotes.
fn parts(line: &str, at: char) -> Vec<&str> {
    let (mut quoted, mut escaped) = (false, false);
    line.split(move |c: char| {
        if std::mem::take(&mut escaped) {
            return false;
        }
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => escaped = true,
            _ => {}
        }
        c == at && !quoted
    })
    .collect()
}

pub static PERFORMANCE: Interface = Interface {
    name: "Performance",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        on("onresourcetimingbufferfull"),
        ro(
            "timeOrigin",
            as_owner!(|vm, c| {
                this_single(vm, c, &PERFORMANCE)?;
                Ok(Value::num(part(vm).origin))
            }),
        ),
        ro(
            "timing",
            as_owner!(|vm, c| {
                this_single(vm, c, &PERFORMANCE)?;
                Ok(part(vm).singles[1])
            }),
        ),
        ro(
            "navigation",
            as_owner!(|vm, c| {
                this_single(vm, c, &PERFORMANCE)?;
                Ok(part(vm).singles[2])
            }),
        ),
    ],
    methods: &[
        op(
            "now",
            0,
            as_owner!(|vm, c| {
                this_single(vm, c, &PERFORMANCE)?;
                Ok(Value::num(page(vm).time()))
            }),
        ),
        op("getEntries", 0, as_owner!(entries)).with(0),
        op("getEntriesByType", 1, as_owner!(entries)).with(1),
        op("getEntriesByName", 1, as_owner!(entries)).with(2),
        op(
            "mark",
            1,
            as_owner!(|vm, c| {
                this_single(vm, c, &PERFORMANCE)?;
                let e = read_mark(vm, c)?;
                let o = new_object(vm, &PERFORMANCE_MARK, e);
                add(vm, o)?;
                Ok(o.into())
            }),
        ),
        op("clearMarks", 0, as_owner!(clear)).with(0),
        op("measure", 1, as_owner!(measure)),
        op("clearMeasures", 0, as_owner!(clear)).with(1),
        op(
            "clearResourceTimings",
            0,
            as_owner!(|vm, c| {
                this_single(vm, c, &PERFORMANCE)?;
                part(vm).trips.clear();
                part(vm).made = 0;
                let mut list = std::mem::take(&mut part(vm).entries);
                list.retain(|&o| {
                    let e = vm.host_data::<Entry>(o.into());
                    e.is_some_and(|e| e.kind != "resource")
                });
                part(vm).entries = list;
                Ok(Value::UNDEFINED)
            }),
        ),
        op(
            "setResourceTimingBufferSize",
            1,
            as_owner!(|vm, c| {
                this_single(vm, c, &PERFORMANCE)?;
                need(vm, c, 1)?;
                let most = c.arg(vm, 0);
                let most = conv::unsigned_long(vm, most)?;
                part(vm).most = Some(most as usize);
                Ok(Value::UNDEFINED)
            }),
        ),
        op(
            "toJSON",
            0,
            as_owner!(|vm, c| {
                this_single(vm, c, &PERFORMANCE)?;
                json(vm, c.this, &["timeOrigin", "timing", "navigation"])
            }),
        ),
    ],
    ..INTERFACE
};
pub static PERFORMANCE_ENTRY: Interface = Interface {
    name: "PerformanceEntry",
    attrs: &[
        ro("name", entry).with(0),
        ro("entryType", entry).with(1),
        ro("startTime", entry).with(2),
        ro("duration", entry).with(3),
        ro("navigationId", |vm, c| {
            entry_of(vm, c.this)?;
            Ok(Value::num(part(vm).visit as f64))
        }),
    ],
    methods: &[op("toJSON", 0, entry_json)],
    ..INTERFACE
};
pub static PERFORMANCE_MARK: Interface = Interface {
    name: "PerformanceMark",
    parent: Some(&PERFORMANCE_ENTRY),
    make: Some((1, |vm, c| {
        let e = read_mark(vm, c)?;
        construct(vm, c, &PERFORMANCE_MARK, e)
    })),
    attrs: &[ro("detail", entry).with(4)],
    methods: &[op("toJSON", 0, entry_json)],
    ..INTERFACE
};
pub static PERFORMANCE_MEASURE: Interface = Interface {
    name: "PerformanceMeasure",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[ro("detail", entry).with(4)],
    methods: &[op("toJSON", 0, entry_json)],
    ..INTERFACE
};
/// When there was something to see for the first time.
pub static PERFORMANCE_PAINT_TIMING: Interface = Interface {
    name: "PerformancePaintTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("paintTime", entry).with(2),
        ro("renderTime", entry).with(2),
        // Nobody says when a frame has reached the eye.
        ro("presentationTime", |vm, c| {
            entry_of(vm, c.this).map(|_| Value::NULL)
        }),
    ],
    methods: &[op("toJSON", 0, entry_json)],
    ..INTERFACE
};
/// How something was loaded, or the page itself.
pub static PERFORMANCE_RESOURCE_TIMING: Interface = Interface {
    name: "PerformanceResourceTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("initiatorType", trip).with(10),
        ro("deliveryType", trip).with(11),
        ro("nextHopProtocol", trip).with(12),
        ro("renderBlockingStatus", trip).with(14),
        ro("workerStart", trip).with(0),
        ro("redirectStart", trip).with(8),
        ro("redirectEnd", trip).with(9),
        ro("fetchStart", trip).with(1),
        ro("domainLookupStart", trip).with(2),
        ro("domainLookupEnd", trip).with(2),
        ro("connectStart", trip).with(2),
        ro("connectEnd", trip).with(2),
        ro("secureConnectionStart", trip).with(16),
        ro("requestStart", trip).with(2),
        ro("responseStart", trip).with(3),
        ro("responseEnd", trip).with(4),
        ro("transferSize", trip).with(5),
        ro("encodedBodySize", trip).with(6),
        ro("decodedBodySize", trip).with(6),
        ro("responseStatus", trip).with(7),
        ro("contentType", trip).with(13),
        ro("serverTiming", trip).with(15),
    ],
    methods: &[op("toJSON", 0, entry_json)],
    ..INTERFACE
};
pub static PERFORMANCE_NAVIGATION_TIMING: Interface = Interface {
    name: "PerformanceNavigationTiming",
    parent: Some(&PERFORMANCE_RESOURCE_TIMING),
    attrs: &[
        ro("unloadEventStart", zero),
        ro("unloadEventEnd", zero),
        ro("domInteractive", moment).with(0),
        ro("domContentLoadedEventStart", moment).with(1),
        ro("domContentLoadedEventEnd", moment).with(2),
        ro("domComplete", moment).with(3),
        ro("loadEventStart", moment).with(4),
        ro("loadEventEnd", moment).with(5),
        ro("type", |vm, _| Ok(vm.new_str("navigate"))),
        ro("redirectCount", zero),
    ],
    methods: &[op("toJSON", 0, entry_json)],
    ..INTERFACE
};
/// The old way to ask, with times since 1970. Zero is what has not happened.
pub static PERFORMANCE_TIMING: Interface = Interface {
    name: "PerformanceTiming",
    attrs: &[
        ro("navigationStart", timing).with(6),
        ro("unloadEventStart", zero),
        ro("unloadEventEnd", zero),
        ro("redirectStart", zero),
        ro("redirectEnd", zero),
        ro("fetchStart", timing).with(6),
        ro("domainLookupStart", timing).with(6),
        ro("domainLookupEnd", timing).with(6),
        ro("connectStart", timing).with(6),
        ro("connectEnd", timing).with(6),
        ro("secureConnectionStart", zero),
        ro("requestStart", timing).with(6),
        ro("responseStart", timing).with(6),
        ro("responseEnd", timing).with(6),
        ro("domLoading", timing).with(6),
        ro("domInteractive", timing).with(0),
        ro("domContentLoadedEventStart", timing).with(1),
        ro("domContentLoadedEventEnd", timing).with(2),
        ro("domComplete", timing).with(3),
        ro("loadEventStart", timing).with(4),
        ro("loadEventEnd", timing).with(5),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        this_single(vm, c, &PERFORMANCE_TIMING)?;
        let names: Vec<&str> = PERFORMANCE_TIMING.attrs.iter().map(|a| a.name).collect();
        json(vm, c.this, &names)
    })],
    ..INTERFACE
};
pub static PERFORMANCE_NAVIGATION: Interface = Interface {
    name: "PerformanceNavigation",
    consts: &[
        ("TYPE_NAVIGATE", 0),
        ("TYPE_RELOAD", 1),
        ("TYPE_BACK_FORWARD", 2),
        ("TYPE_RESERVED", 255),
    ],
    attrs: &[ro("type", zero), ro("redirectCount", zero)],
    methods: &[op("toJSON", 0, |vm, c| {
        json(vm, c.this, &["type", "redirectCount"])
    })],
    ..INTERFACE
};
pub static OBSERVER_ENTRY_LIST: Interface = Interface {
    name: "PerformanceObserverEntryList",
    methods: &[
        op("getEntries", 0, entries).with(0),
        op("getEntriesByType", 1, entries).with(1),
        op("getEntriesByName", 1, entries).with(2),
    ],
    ..INTERFACE
};
pub static PERFORMANCE_OBSERVER: Interface = Interface {
    name: "PerformanceObserver",
    make: Some((1, |vm, c| {
        need(vm, c, 1)?;
        let callback = c.arg(vm, 0);
        if !vm.is_callable(callback) {
            return Err(vm.type_error("The callback is not a function."));
        }
        let o = Observer {
            callback,
            ..Observer::default()
        };
        construct(vm, c, &PERFORMANCE_OBSERVER, o)
    })),
    methods: &[
        op("observe", 0, observe),
        op("disconnect", 0, |vm, c| {
            let o = observer(vm, c.this)?;
            o.waiting.clear();
            o.kinds.clear();
            o.asked.clear();
            o.owed = false;
            o.single = None;
            let this = c.this.as_object();
            part(vm).observers.retain(|&o| Some(o) != this);
            shown::asked(vm);
            Ok(Value::UNDEFINED)
        }),
        op("takeRecords", 0, |vm, c| {
            let list = std::mem::take(&mut observer(vm, c.this)?.waiting);
            let list = list.into_iter().map(Value::from).collect();
            Ok(vm.new_array(list).into())
        }),
    ],
    setup: Some(|vm, _, _, ctor| {
        let kinds = ro("supportedEntryTypes", |vm, _| Ok(part(vm).singles[3]));
        members(vm, ctor, &[kinds], &[]);
    }),
    ..INTERFACE
};

fn zero(_: &mut Vm, _: &Call) -> Res<Value> {
    Ok(Value::ZERO)
}
fn moment(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(Value::num(part(vm).moments[c.data as usize]))
}
fn since_1970(vm: &mut Vm, which: usize) -> f64 {
    let p = part(vm);
    match p.moments.get(which) {
        Some(&0.0) => 0.0,
        Some(&at) => (p.origin + at).round(),
        None => p.origin.round(),
    }
}
fn timing(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &PERFORMANCE_TIMING)?;
    Ok(Value::num(since_1970(vm, c.data as usize)))
}
/// `[Default] toJSON`: a plain object with the values of these attributes.
fn json(vm: &mut Vm, this: Value, names: &[&str]) -> Res<Value> {
    let out = vm.new_object();
    vm.root(out.into());
    for name in names {
        let key = vm.intern(name);
        let mut v = vm.get_v(this, key)?;
        vm.root(v);
        let to_json = vm.intern("toJSON");
        if v.as_object().is_some() {
            let f = vm.get_v(v, to_json)?;
            if vm.is_callable(f) {
                v = vm.call(f, v, &[])?;
                vm.root(v);
            }
        }
        vm.create_data(out, key, v)?;
    }
    Ok(out.into())
}

// ---- Entries ----

fn entry_of(vm: &mut Vm, v: Value) -> Res<&Entry> {
    if vm.host_data::<Entry>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data(v).expect("just looked"))
}
fn entry(vm: &mut Vm, c: &Call) -> Res<Value> {
    let e = entry_of(vm, c.this)?;
    Ok(match c.data {
        0 => {
            let name = e.name.clone();
            conv::value(vm, &name)
        }
        1 => {
            let kind = e.kind;
            vm.new_str(kind)
        }
        2 => Value::num(e.start),
        3 if e.kind == "navigation" => Value::num(part(vm).moments[Moment::LoadEnd as usize]),
        3 => Value::num(e.duration),
        _ => e.detail,
    })
}
fn entry_json(vm: &mut Vm, c: &Call) -> Res<Value> {
    let kind = entry_of(vm, c.this)?.kind;
    let mut names = vec!["name", "entryType", "startTime", "duration", "navigationId"];
    if kind == "navigation" {
        let more = [&PERFORMANCE_RESOURCE_TIMING, &PERFORMANCE_NAVIGATION_TIMING];
        names.extend(more.iter().flat_map(|i| i.attrs).map(|a| a.name));
    } else if kind == "resource" {
        names.extend(PERFORMANCE_RESOURCE_TIMING.attrs.iter().map(|a| a.name));
    } else if kind == "paint" {
        names.extend(PERFORMANCE_PAINT_TIMING.attrs.iter().map(|a| a.name));
    } else {
        names.push("detail");
    }
    json(vm, c.this, &names)
}
fn entries(vm: &mut Vm, c: &Call) -> Res<Value> {
    let mut list = match vm.host_data::<Entries>(c.this) {
        Some(l) => l.0.clone(),
        None => {
            this_single(vm, c, &PERFORMANCE)?;
            make_trips(vm);
            part(vm).entries.clone()
        }
    };
    if c.data > 0 {
        need(vm, c, 1)?;
        let a = c.arg(vm, 0);
        let a = conv::text(vm, a)?;
        let kind = if c.data == 2 {
            c.arg(vm, 1)
        } else {
            c.arg(vm, 0)
        };
        let kind = if kind.is_undefined() {
            None
        } else {
            Some(vm.to_text(kind)?)
        };
        let by_name = c.data == 2;
        let is_paint = match by_name {
            true => a.to_str().starts_with("first-"),
            false => a.to_str() == "paint",
        };
        if is_paint {
            // Some ask again and again and never say that they wait.
            await_paint(vm);
        }
        list.retain(|&o| {
            vm.host_data::<Entry>(o.into()).is_some_and(|e| {
                (!by_name || e.name == a) && kind.as_ref().is_none_or(|k| **k == *e.kind)
            })
        });
    }
    sort(vm, &mut list);
    let list = list.into_iter().map(Value::from).collect();
    Ok(vm.new_array(list).into())
}
fn sort(vm: &mut Vm, list: &mut [Obj]) {
    let start = |o: &Obj| vm.host_data::<Entry>((*o).into()).map_or(0.0, |e| e.start);
    list.sort_by(|a, b| start(a).total_cmp(&start(b)));
}
fn clear(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &PERFORMANCE)?;
    let name = c.arg(vm, 0);
    let name = if name.is_undefined() {
        None
    } else {
        Some(conv::text(vm, name)?)
    };
    let kind = if c.data == 0 { "mark" } else { "measure" };
    let mut list = std::mem::take(&mut part(vm).entries);
    list.retain(|&o| {
        vm.host_data::<Entry>(o.into())
            .is_some_and(|e| e.kind != kind || name.as_ref().is_some_and(|n| *n != e.name))
    });
    part(vm).entries = list;
    Ok(Value::UNDEFINED)
}
/// Puts a new entry on the page's list, and on that of each observer that
/// wants to know.
fn add(vm: &mut Vm, o: Obj) -> Res<()> {
    part(vm).entries.push(o);
    tell_of(vm, o)
}
fn tell_of(vm: &mut Vm, o: Obj) -> Res<()> {
    let kind = entry_of(vm, o.into())?.kind;
    for w in part(vm).observers.clone() {
        let w = observer(vm, w.into())?;
        if w.kinds.iter().any(|k| k == kind) {
            w.waiting.push(o);
            tell_soon(vm);
        }
    }
    Ok(())
}

/// A `detail`: a copy of what the script gave.
fn detail(vm: &mut Vm, options: Value) -> Res<Value> {
    let Some(v) = conv::member(vm, options, "detail")? else {
        return Ok(Value::NULL);
    };
    let mut m = crate::cloning::write(vm, v, &[])?;
    let v = crate::cloning::read(vm, &mut m)?.0;
    Ok(vm.root(v))
}
fn is_timing(name: &str) -> bool {
    PERFORMANCE_TIMING.attrs.iter().any(|a| a.name == name)
}
fn negative(vm: &mut Vm, t: f64) -> Res<f64> {
    if t < 0.0 {
        return Err(vm.type_error("A time cannot be negative."));
    }
    Ok(t)
}
fn read_mark(vm: &mut Vm, c: &Call) -> Res<Entry> {
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let options = c.arg(vm, 1);
    if !options.is_nullish() && !options.is_object() {
        return Err(vm.type_error("The options are not an object."));
    }
    let given = conv::member(vm, options, "detail")?;
    let start = match conv::member(vm, options, "startTime")? {
        Some(v) => Some(conv::double(vm, v)?),
        None => None,
    };
    if is_timing(&name.to_str()) && !crate::workers::is_worker(vm) {
        return Err(dom_error(
            vm,
            "SyntaxError",
            "The name is one of performance.timing.",
        ));
    }
    let start = match start {
        Some(t) => negative(vm, t)?,
        None => page(vm).time(),
    };
    let detail = match given {
        Some(v) => {
            let mut m = crate::cloning::write(vm, v, &[])?;
            crate::cloning::read(vm, &mut m)?.0
        }
        None => Value::NULL,
    };
    vm.root(detail);
    let mut e = Entry::plain("mark", name, start, 0.0);
    e.detail = detail;
    Ok(e)
}
/// The start or end of a measure: a time, or the name of a mark or of one of
/// the moments of `performance.timing`.
enum Point {
    Time(f64),
    Name(Text),
}
fn point(vm: &mut Vm, v: Value) -> Res<Point> {
    if v.is_number() {
        return Ok(Point::Time(conv::double(vm, v)?));
    }
    Ok(Point::Name(conv::text(vm, v)?))
}
fn time_of(vm: &mut Vm, p: Point) -> Res<f64> {
    let name = match p {
        Point::Time(t) => return negative(vm, t),
        Point::Name(n) => n,
    };
    let text = name.to_str();
    if let Some(a) = PERFORMANCE_TIMING.attrs.iter().find(|a| a.name == text) {
        // There are no such moments in a worker, which has no page of its own.
        if crate::workers::is_worker(vm) {
            return Err(vm.type_error("Only a window has the moments of performance.timing."));
        }
        if text == "navigationStart" {
            return Ok(0.0);
        }
        let known = std::ptr::fn_addr_eq(a.get, timing as kobo_js::vm::NativeFn);
        let at = if known {
            since_1970(vm, a.data as usize)
        } else {
            0.0
        };
        if at == 0.0 {
            return Err(dom_error(
                vm,
                "InvalidAccessError",
                "That has not happened yet.",
            ));
        }
        return Ok(at - since_1970(vm, 6));
    }
    for i in (0..part(vm).entries.len()).rev() {
        let o = part(vm).entries[i];
        let e = entry_of(vm, o.into())?;
        if e.kind == "mark" && e.name == name {
            return Ok(e.start);
        }
    }
    Err(dom_error(
        vm,
        "SyntaxError",
        &format!("There is no mark '{text}'."),
    ))
}
fn measure(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &PERFORMANCE)?;
    need(vm, c, 1)?;
    let name = c.arg(vm, 0);
    let name = conv::text(vm, name)?;
    let second = c.arg(vm, 1);
    let third = c.arg(vm, 2);
    let third = if third.is_undefined() {
        None
    } else {
        Some(Point::Name(conv::text(vm, third)?))
    };
    let (mut start, mut end, mut length, mut given) = (None, third, None, None);
    if second.is_object() {
        given = conv::member(vm, second, "detail")?;
        if let Some(v) = conv::member(vm, second, "duration")? {
            length = Some(conv::double(vm, v)?);
        }
        let to = match conv::member(vm, second, "end")? {
            Some(v) => Some(point(vm, v)?),
            None => None,
        };
        if let Some(v) = conv::member(vm, second, "start")? {
            start = Some(point(vm, v)?);
        }
        let any = start.is_some() || to.is_some() || length.is_some() || given.is_some();
        let why = if any && end.is_some() {
            "An end mark cannot go with options."
        } else if any && start.is_none() && to.is_none() {
            "The options must have a start or an end."
        } else if start.is_some() && to.is_some() && length.is_some() {
            "The options cannot have a start, an end and a duration."
        } else {
            ""
        };
        if !why.is_empty() {
            return Err(vm.type_error(why));
        }
        end = end.or(to);
    } else if !second.is_nullish() {
        start = Some(Point::Name(conv::text(vm, second)?));
    }
    // The end is looked for first, which shows in what is thrown.
    let has_end = end.is_some();
    let mut from = None;
    let to = match (end, length) {
        (Some(p), _) => time_of(vm, p)?,
        (None, Some(n)) => {
            let p = start.take().unwrap_or(Point::Time(0.0));
            let t = time_of(vm, p)?;
            from = Some(t);
            t + negative(vm, n)?
        }
        (None, None) => page(vm).time(),
    };
    let from = match (from, start, length) {
        (Some(t), ..) => t,
        (None, Some(p), _) => time_of(vm, p)?,
        (None, None, Some(n)) if has_end => to - negative(vm, n)?,
        _ => 0.0,
    };
    let detail = match given {
        Some(_) => detail(vm, second)?,
        None => Value::NULL,
    };
    let mut e = Entry::plain("measure", name, from, to - from);
    e.detail = detail;
    let o = new_object(vm, &PERFORMANCE_MEASURE, e);
    add(vm, o)?;
    Ok(o.into())
}

// ---- Observers ----

fn observer(vm: &mut Vm, v: Value) -> Res<&mut Observer> {
    if vm.host_data::<Observer>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
fn observe(vm: &mut Vm, c: &Call) -> Res<Value> {
    observer(vm, c.this)?;
    let options = c.arg(vm, 0);
    if !options.is_nullish() && !options.is_object() {
        return Err(vm.type_error("The options are not an object."));
    }
    let buffered = conv::member(vm, options, "buffered")?;
    let least = match conv::member(vm, options, "durationThreshold")? {
        Some(v) => Some(conv::double(vm, v)?),
        None => None,
    };
    let mut many = None;
    if let Some(v) = conv::member(vm, options, "entryTypes")? {
        let mut list = Vec::new();
        conv::each(vm, v, |vm, v| {
            list.push(vm.to_text(v)?.to_string());
            Ok(())
        })?;
        many = Some(list);
    }
    let one = match conv::member(vm, options, "type")? {
        Some(v) => Some(vm.to_text(v)?.to_string()),
        None => None,
    };
    if many.is_none() == one.is_none() || (many.is_some() && buffered.is_some()) {
        return Err(
            vm.type_error("Either 'entryTypes' or 'type' is needed, and nothing with the first.")
        );
    }
    let single = one.is_some();
    let o = observer(vm, c.this)?;
    if *o.single.get_or_insert(single) != single {
        return Err(dom_error(
            vm,
            "InvalidModificationError",
            "An observer uses either 'entryTypes' or 'type'.",
        ));
    }
    o.first = true;
    let mut kinds = many.into_iter().flatten().chain(one).collect::<Vec<_>>();
    let known = kinds_of(vm);
    kinds.retain(|k| known.contains(&&**k));
    if kinds.is_empty() {
        return Ok(Value::UNDEFINED);
    }
    if kinds.iter().any(|k| k == "resource") {
        // Those before are only for one that asks for them.
        make_trips(vm);
    }
    let o = observer(vm, c.this)?;
    if single {
        if !o.kinds.contains(&kinds[0]) {
            o.kinds.push(kinds[0].clone());
        }
    } else {
        o.kinds = kinds.clone();
    }
    if kinds.iter().any(|k| k == "event") {
        o.least = inputs::least(least);
    }
    if kinds.iter().any(|k| k == "paint") {
        await_paint(vm);
    }
    if kinds.iter().any(|k| k == "longtask") {
        // Those of before are not news for this one.
        long::catch_up(vm);
    }
    let buffered = buffered.is_some_and(|v| vm.truthy(v));
    let now = page(vm).time();
    let o = observer(vm, c.this)?;
    if !single {
        o.asked.clear();
    }
    for k in kinds.iter().filter_map(|k| shown::which(k)) {
        // One that asks twice for the past has got it.
        o.asked.retain(|a| a.0 != k);
        o.asked.push((k, now, buffered));
    }
    let this = c.this.as_object().expect("just looked");
    let list = &mut part(vm).observers;
    if !list.contains(&this) {
        list.push(this);
    }
    shown::asked(vm);
    if buffered {
        let list = match (&*kinds[0], shown::which(&kinds[0])) {
            (_, Some(k)) => shown::kept(vm, k),
            ("event", _) => inputs::kept(vm),
            _ => part(vm).entries.clone(),
        };
        if dropped(vm, &kinds[0]) > 0 {
            observer(vm, c.this)?.owed = true;
            tell_soon(vm);
        }
        for o in list {
            if entry_of(vm, o.into())?.kind == kinds[0] {
                observer(vm, c.this)?.waiting.push(o);
                tell_soon(vm);
            }
        }
    }
    Ok(Value::UNDEFINED)
}
/// How many entries of a kind there was no room for.
fn dropped(vm: &mut Vm, kind: &str) -> usize {
    match (kind, shown::which(kind)) {
        (_, Some(k)) => shown::dropped(vm, k),
        ("resource", _) => part(vm).dropped,
        ("event", _) => inputs::dropped(vm),
        _ => 0,
    }
}
/// The kinds of entries there are in this window or worker.
fn kinds_of(vm: &mut Vm) -> Vec<&'static str> {
    if crate::workers::is_worker(vm) {
        return OF_WORKERS.to_vec();
    }
    let is_quick = page(vm).options.frame < QUICK;
    let has = |k: &&str| is_quick || !OF_QUICK.contains(k);
    KINDS.iter().copied().filter(has).collect()
}
fn tell_soon(vm: &mut Vm) {
    if !std::mem::replace(&mut part(vm).telling, true) {
        crate::task::queue(vm, tell, Value::UNDEFINED);
    }
}
fn tell(vm: &mut Vm, _: Value) -> Res<()> {
    part(vm).telling = false;
    let done = tell_all(vm);
    if done.is_err() {
        tell_soon(vm);
    }
    done
}
fn tell_all(vm: &mut Vm) -> Res<()> {
    for o in part(vm).observers.clone() {
        vm.root(o.into());
        let w = observer(vm, o.into())?;
        if !std::mem::take(&mut w.owed) && w.waiting.is_empty() {
            continue;
        }
        let list = std::mem::take(&mut w.waiting);
        let (f, first) = (w.callback, std::mem::take(&mut w.first));
        let kinds = if first { w.kinds.clone() } else { Vec::new() };
        let list = new_object(vm, &OBSERVER_ENTRY_LIST, Entries(list));
        let count = kinds.iter().map(|k| dropped(vm, k)).sum();
        let count = [("droppedEntriesCount", Value::from_usize(count))];
        let options = conv::dict(vm, if first { &count } else { &[] });
        vm.root(options.into());
        match vm.call(f, o.into(), &[list.into(), o.into(), options.into()]) {
            Err(t) if t.is_stopped() => return Err(t),
            Err(t) => crate::script::report_of(vm, f, t.value())?,
            Ok(_) => {}
        }
        crate::script::checkpoint(vm)?;
    }
    Ok(())
}

pub fn install(vm: &mut Vm) {
    for i in [
        &PERFORMANCE_MARK,
        &PERFORMANCE_MEASURE,
        &OBSERVER_ENTRY_LIST,
        &PERFORMANCE_OBSERVER,
        &PERFORMANCE_SERVER_TIMING,
    ] {
        crate::idl::install(vm, i);
    }
    let of_worker = crate::workers::is_worker(vm);
    let origin = (vm.clock)() - page(vm).time();
    part(vm).origin = (origin * 10.0).round() / 10.0;
    let mut singles: Vec<Value> = Vec::new();
    singles.push(single(vm, &PERFORMANCE).into());
    // A worker is not a page that was gone to.
    for i in [&PERFORMANCE_TIMING, &PERFORMANCE_NAVIGATION] {
        singles.push(match of_worker {
            true => Value::UNDEFINED,
            false => single(vm, i).into(),
        });
    }
    let kinds = kinds_of(vm).into_iter().map(|k| vm.new_str(k)).collect();
    singles.push(conv::frozen(vm, kinds).unwrap_or(Value::UNDEFINED));
    part(vm).singles = singles;
    let g = vm.global;
    let attr = ro("performance", |vm, _| Ok(part(vm).singles[0])).replaceable();
    members(vm, g, &[attr], &[]);
    if of_worker {
        return;
    }
    crate::idl::install(vm, &PERFORMANCE_PAINT_TIMING);
    inputs::install(vm);
    shown::install(vm);
    shifts::install(vm);
    long::install(vm);
    // Not a count of the pages before, which is nobody's business.
    part(vm).visit = 100 + (origin.max(0.0) as u64) % 9901;
    let url = crate::handler::page_url(vm);
    let name = conv::from_utf8(url.as_bytes());
    let e = Entry::plain("navigation", name, 0.0, 0.0);
    let e = new_object(vm, &PERFORMANCE_NAVIGATION_TIMING, e);
    part(vm).entries.push(e);
}
