//! `performance`: the page's clock, and the marks and measures scripts make
//! with it.

use crate::conv;
use crate::error::dom_error;
use crate::event::EVENT_TARGET;
use crate::idl::{
    construct, illegal_this, members, need, new_object, op, ro, single, this_single, Interface,
    INTERFACE,
};
use crate::page::{page, Part};
use kobo_dom::Text;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

struct Entry {
    kind: &'static str,
    name: Text,
    start: f64,
    duration: f64,
    detail: Value,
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
    /// Whether it has yet to hear how many entries were not kept. None ever
    /// are.
    first: bool,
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
    /// Whether the observers are about to be told.
    telling: bool,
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

const KINDS: &[&str] = &["mark", "measure", "navigation"];

pub static PERFORMANCE: Interface = Interface {
    name: "Performance",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("timeOrigin", |vm, c| {
            this_single(vm, c, &PERFORMANCE)?;
            Ok(Value::num(part(vm).origin))
        }),
        ro("timing", |vm, c| {
            this_single(vm, c, &PERFORMANCE)?;
            Ok(part(vm).singles[1])
        }),
        ro("navigation", |vm, c| {
            this_single(vm, c, &PERFORMANCE)?;
            Ok(part(vm).singles[2])
        }),
    ],
    methods: &[
        op("now", 0, |vm, c| {
            this_single(vm, c, &PERFORMANCE)?;
            Ok(Value::num(page(vm).time()))
        }),
        op("getEntries", 0, entries).with(0),
        op("getEntriesByType", 1, entries).with(1),
        op("getEntriesByName", 1, entries).with(2),
        op("mark", 1, |vm, c| {
            this_single(vm, c, &PERFORMANCE)?;
            let e = read_mark(vm, c)?;
            let o = new_object(vm, &PERFORMANCE_MARK, e);
            add(vm, o)?;
            Ok(o.into())
        }),
        op("clearMarks", 0, clear).with(0),
        op("measure", 1, measure),
        op("clearMeasures", 0, clear).with(1),
        // Nothing is kept about single requests, so there is nothing to do.
        op("clearResourceTimings", 0, |vm, c| {
            this_single(vm, c, &PERFORMANCE)?;
            Ok(Value::UNDEFINED)
        }),
        op("setResourceTimingBufferSize", 1, |vm, c| {
            this_single(vm, c, &PERFORMANCE)?;
            need(vm, c, 1)?;
            Ok(Value::UNDEFINED)
        }),
        op("toJSON", 0, |vm, c| {
            this_single(vm, c, &PERFORMANCE)?;
            json(vm, c.this, &["timeOrigin", "timing", "navigation"])
        }),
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
/// How the page itself was loaded. The network is another program's work, so
/// its times are not known here and stay zero.
pub static PERFORMANCE_RESOURCE_TIMING: Interface = Interface {
    name: "PerformanceResourceTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("initiatorType", |vm, _| Ok(vm.new_str("navigation"))),
        ro("nextHopProtocol", |vm, _| Ok(vm.new_str(""))),
        ro("workerStart", zero),
        ro("redirectStart", zero),
        ro("redirectEnd", zero),
        ro("fetchStart", zero),
        ro("domainLookupStart", zero),
        ro("domainLookupEnd", zero),
        ro("connectStart", zero),
        ro("connectEnd", zero),
        ro("secureConnectionStart", zero),
        ro("requestStart", zero),
        ro("responseStart", zero),
        ro("responseEnd", zero),
        ro("transferSize", zero),
        ro("encodedBodySize", zero),
        ro("decodedBodySize", zero),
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
            o.single = None;
            let this = c.this.as_object();
            part(vm).observers.retain(|&o| Some(o) != this);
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
    let mut names = vec!["name", "entryType", "startTime", "duration"];
    if kind == "navigation" {
        let more = [&PERFORMANCE_RESOURCE_TIMING, &PERFORMANCE_NAVIGATION_TIMING];
        names.extend(more.iter().flat_map(|i| i.attrs).map(|a| a.name));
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
    let kind = entry_of(vm, o.into())?.kind;
    part(vm).entries.push(o);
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
    Ok(Entry {
        kind: "mark",
        name,
        start,
        duration: 0.0,
        detail,
    })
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
    let e = Entry {
        kind: "measure",
        name,
        start: from,
        duration: to - from,
        detail,
    };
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
    kinds.retain(|k| KINDS.contains(&&**k));
    if kinds.is_empty() {
        return Ok(Value::UNDEFINED);
    }
    if single {
        if !o.kinds.contains(&kinds[0]) {
            o.kinds.push(kinds[0].clone());
        }
    } else {
        o.kinds = kinds.clone();
    }
    let this = c.this.as_object().expect("just looked");
    let list = &mut part(vm).observers;
    if !list.contains(&this) {
        list.push(this);
    }
    if buffered.is_some_and(|v| vm.truthy(v)) {
        for o in part(vm).entries.clone() {
            if entry_of(vm, o.into())?.kind == kinds[0] {
                observer(vm, c.this)?.waiting.push(o);
                tell_soon(vm);
            }
        }
    }
    Ok(Value::UNDEFINED)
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
        if w.waiting.is_empty() {
            continue;
        }
        let list = std::mem::take(&mut w.waiting);
        let (f, first) = (w.callback, std::mem::take(&mut w.first));
        let list = new_object(vm, &OBSERVER_ENTRY_LIST, Entries(list));
        let dropped = [("droppedEntriesCount", Value::ZERO)];
        let options = conv::dict(vm, if first { &dropped } else { &[] });
        vm.root(options.into());
        match vm.call(f, o.into(), &[list.into(), o.into(), options.into()]) {
            Err(t) if t.is_stopped() => return Err(t),
            Err(t) => crate::script::report(vm, t.value())?,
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
    let kinds = KINDS.iter().map(|k| vm.new_str(k)).collect();
    singles.push(conv::frozen(vm, kinds).unwrap_or(Value::UNDEFINED));
    part(vm).singles = singles;
    let g = vm.global;
    let attr = ro("performance", |vm, _| Ok(part(vm).singles[0])).replaceable();
    members(vm, g, &[attr], &[]);
    if of_worker {
        return;
    }
    let url = crate::handler::page_url(vm);
    let name = conv::from_utf8(url.as_bytes());
    let e = Entry {
        kind: "navigation",
        name,
        start: 0.0,
        duration: 0.0,
        detail: Value::NULL,
    };
    let e = new_object(vm, &PERFORMANCE_NAVIGATION_TIMING, e);
    part(vm).entries.push(e);
}
