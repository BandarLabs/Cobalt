//! How the document of a window came to be there. The clock of a window begins
//! with it, and one entry tells of its way, from the page before it to the end
//! of `load`.

use super::way::{self, Way};
use super::{
    entry_of, inputs, part, shifts, shown, tell_of, this_single, Awaited, Entry, Moment, Timeline,
    PERFORMANCE_NAVIGATION, PERFORMANCE_NAVIGATION_TIMING, PERFORMANCE_TIMING, STEP,
};
use crate::conv;
use crate::idl::new_object;
use crate::navigation::Kind;
use crate::net::{Head, Trip};
use crate::page::{page, Page};
use crate::windows::MAIN;
use kobo_js::{Call, RealmId, Res, Value, Vm};

/// A page has no use for more than tenths of a millisecond, and is not to find
/// out from finer ones what else the machine does.
pub fn tenths(at: f64) -> f64 {
    (at * 10.0 + 1e-6).floor() / 10.0
}
/// A time that all windows share, on the clock of the running one.
pub fn own(p: &Page, at: f64) -> f64 {
    let zero = p.part_ref::<Timeline>().map_or(0.0, |t| t.zero);
    if zero == 0.0 {
        return at;
    }
    // In the first moment of a window it is not yet said that there is none.
    ((at - zero) * 10.0).round().max(1.0) / 10.0
}
/// `performance.now()`
pub fn now(p: &Page) -> f64 {
    own(p, p.time())
}

/// The running window begins, or another document has come into it.
/// `left` says when the one before was told to go, if this one may know.
pub fn begins(vm: &mut Vm, left: Option<[f64; 2]>) {
    let (now, me) = (page(vm).time(), vm.realm());
    let kind = crate::location::came_from(vm).2;
    let url = crate::handler::page_url(vm);
    let origin = origin(vm);
    let trip = (me == MAIN).then(|| of_program(page(vm), &url)).flatten();
    let zero = if me == MAIN { 0.0 } else { now };
    let mut e = Entry::plain("navigation", conv::from_utf8(url.as_bytes()), 0.0, 0.0);
    e.trip = trip.map(Box::new);
    let e = new_object(vm, &PERFORMANCE_NAVIGATION_TIMING, e);
    let t = part(vm);
    // What was noted of the empty page that a frame begins with is not of this
    // one, and has other times.
    *t = Timeline {
        origin,
        zero,
        entries: vec![e],
        observers: std::mem::take(&mut t.observers),
        singles: std::mem::take(&mut t.singles),
        most: t.most,
        telling: t.telling,
        // Not a count of the pages before, which is nobody's business.
        visit: 100 + ((origin + zero).max(0.0) as u64) % 9901,
        own: Some(e),
        came_by: match kind {
            Kind::Reload => 1,
            Kind::Traverse => 2,
            Kind::Push | Kind::Replace => 0,
        },
        left,
        ..Timeline::default()
    };
    shown::renew(vm);
    shifts::renew(vm);
    inputs::renew(vm);
}
/// The same for a worker, which has no document.
pub fn begins_alone(vm: &mut Vm) {
    let (origin, zero) = (origin(vm), page(vm).time());
    let t = part(vm);
    (t.origin, t.zero) = (origin, zero);
}
/// When the clock that all windows share stood at zero.
fn origin(vm: &mut Vm) -> f64 {
    if let Some(known) = page(vm).part::<Awaited>().origin {
        return known;
    }
    // Asked only once, or the windows of a page would not agree on it.
    let origin = (((vm.clock)() - page(vm).time()) * 10.0).round() / 10.0;
    page(vm).part::<Awaited>().origin = Some(origin);
    origin
}
/// What is known of the way of the page in front, which was over before there
/// was an engine to look on.
fn of_program(p: &Page, url: &str) -> Option<Trip> {
    if !url.starts_with("http") {
        return None;
    }
    let start = p.events.start;
    let o = &p.options;
    let mut t = Trip::of_page(MAIN, url, start);
    t.head = Some(start);
    t.kind = o.header("content-type").map(String::from);
    t.packing = o.header("content-encoding").map(String::from);
    t.server = served(&o.headers);
    Some(t)
}
/// What a server says of its own work.
fn served(headers: &[(String, String)]) -> Option<String> {
    let all = headers.iter();
    let all = all.filter(|h| h.0.eq_ignore_ascii_case("server-timing"));
    let all: Vec<&str> = all.map(|h| &*h.1).collect();
    (!all.is_empty()).then(|| all.join(","))
}
/// The way of a document that nobody kept track of, as it was fetched before
/// anybody went there: whoever does so now finds the answer waiting.
pub fn of_answer(p: &Page, id: u64, url: &str, head: &Head) -> Option<Trip> {
    if !url.starts_with("http") {
        return None;
    }
    let now = p.tasks.now();
    let mut t = Trip::of_page(p.realm, url, now);
    (t.id, t.head, t.status) = (id, Some(now), head.status);
    t.kind = head.kind();
    t.packing = head.header("content-encoding").map(String::from);
    t.server = served(&head.headers);
    Some(t)
}
/// More of the page in front is there: so many bytes, and perhaps its end.
pub fn came(vm: &mut Vm, bytes: usize, is_all: bool) {
    let now = page(vm).time().max(STEP);
    let t = part(vm);
    if is_all && t.way_end == 0.0 {
        t.way_end = now;
    }
    if let Some(t) = own_trip(vm) {
        t.size = t.size.saturating_add(bytes);
    }
}
fn own_trip(vm: &mut Vm) -> Option<&mut Trip> {
    let o = part(vm).own?;
    vm.host_data_mut::<Entry>(o.into())?.trip.as_deref_mut()
}
/// The document that the running window has begun with comes over the network.
/// `is_hidden` when the page that led here did not want to be known by it:
/// then no server on the way can have named it.
/// `is_early` when it was fetched before anybody went there.
pub fn is_fetched(vm: &mut Vm, mut t: Trip, is_hidden: bool, is_early: bool) {
    let now = page(vm).time();
    let me = crate::url::origin(&crate::handler::page_url(vm));
    let who = if is_hidden { "null" } else { &me };
    let stayed = t.stayed_at(&me);
    if !t.is_known_to(who) {
        // Not even how long that took is to be seen.
        t.forget_way();
    }
    (t.open, t.readable) = (true, true);
    let took = page(vm).tasks.now().saturating_duration_since(t.start);
    let zero = tenths((now - took.as_secs_f64() * 1e3).max(0.0));
    let id = t.id;
    let p = part(vm);
    // The moments that have been noted so far are of the clock before.
    let by = p.zero - zero;
    p.moments
        .iter_mut()
        .filter(|m| **m > 0.0)
        .for_each(|m| *m += by);
    (p.zero, p.way, p.is_early) = (zero, id, is_early);
    if !stayed {
        p.left = None;
    }
    if let Some(e) = p.own.and_then(|o| vm.host_data_mut::<Entry>(o.into())) {
        e.trip = Some(Box::new(t));
    }
}
/// All of a document of some window is there, or nothing more will come.
pub fn is_over(vm: &mut Vm, t: &Trip) {
    let all = crate::frame::windows(page(vm));
    let is_its = |p: &Page, r: RealmId| {
        let own = p.part_of::<Timeline>(r);
        own.is_some_and(|o| o.way == t.id && o.way_end == 0.0)
    };
    let Some(r) = all.into_iter().find(|&r| is_its(page(vm), r)) else {
        return;
    };
    let (size, packed) = (t.size, t.road.packed);
    vm.in_realm(r, |vm| {
        let waited = t.waited(page(vm).tasks.now()).as_secs_f64() * 1e3;
        part(vm).way_end = tenths(now(page(vm)) - waited).max(STEP);
        if let Some(t) = own_trip(vm) {
            (t.size, t.road.packed) = (size, packed);
        }
    });
}
/// The running window has all of its document, which had so many bytes. Says
/// nothing new of one whose request was followed, see [`is_over`].
pub fn is_whole(vm: &mut Vm, size: usize) {
    let now = now(page(vm)).max(STEP);
    let t = part(vm);
    if t.way_end > 0.0 {
        return;
    }
    t.way_end = now;
    if let Some(t) = own_trip(vm) {
        t.size = size;
    }
}
/// Notes that the running window is told to go, and when it has been.
pub fn leaves(vm: &mut Vm, is_over: bool) {
    let now = page(vm).time();
    let leaving = &mut part(vm).leaving;
    match leaving {
        Some(l) if is_over => l[1] = now,
        _ => *leaving = Some([now; 2]),
    }
}
/// When a window was told to go.
pub fn left_at(p: &Page, r: RealmId) -> Option<[f64; 2]> {
    p.part_of::<Timeline>(r)?.leaving
}
/// `load` is over, and with it all that the entry of the document tells.
pub fn is_loaded(vm: &mut Vm) {
    if let Some(o) = part(vm).own {
        _ = tell_of(vm, o);
    }
}
/// Whether that has happened.
pub fn has_loaded(vm: &mut Vm) -> bool {
    part(vm).moments[Moment::LoadEnd as usize] > 0.0
}

// ---- What scripts see ----

// The moments of a document, after the six of [`Moment`]. Those of its way
// follow, in the order of `way`.
pub const START: u32 = 6;
pub const LEFT_START: u32 = 7;
pub const LEFT_END: u32 = 8;
pub const WAY: u32 = 10;

/// When something happened to the document of the running window. Zero is what
/// has not, or what it is not to know.
fn moment(vm: &mut Vm, which: u32) -> f64 {
    let t = part(vm);
    if let Some(&at) = t.moments.get(which as usize) {
        return at;
    }
    let (end, own, zero) = (t.way_end, t.own, t.zero);
    if let (LEFT_START | LEFT_END, Some(left)) = (which, t.left) {
        let at = left[usize::from(which == LEFT_END)];
        return tenths(at - zero).max(STEP);
    }
    let (Some(what), Some(own)) = (which.checked_sub(WAY), own) else {
        return 0.0;
    };
    let e = vm.host_data::<Entry>(own.into());
    e.and_then(|e| e.trip.as_deref()).map_or(0.0, |trip| {
        let way = Way {
            trip,
            start: 0.0,
            end,
            is_own: true,
        };
        way.at(what)
    })
}
/// The same in milliseconds since 1970.
pub fn since_1970(vm: &mut Vm, which: u32) -> f64 {
    let at = moment(vm, which);
    let t = part(vm);
    let begun = t.origin + t.zero;
    let own = t.own;
    if at > 0.0 {
        return (begun + at).round();
    }
    // A document that nobody had to be asked for was there from the start.
    let has_way = own.is_some_and(|o| {
        let e = vm.host_data::<Entry>(o.into());
        e.is_some_and(|e| e.trip.is_some())
    });
    let is_of_way = which > WAY + way::TURN_END && which != WAY + way::SAFE;
    match which == START || is_of_way && !has_way {
        true => begun.round(),
        false => 0.0,
    }
}
pub fn timing(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &PERFORMANCE_TIMING)?;
    Ok(Value::num(since_1970(vm, c.data)))
}
pub fn entry_moment(vm: &mut Vm, c: &Call) -> Res<Value> {
    entry_of(vm, c.this)?;
    Ok(Value::num(moment(vm, c.data)))
}
/// `type`, in words and as a number.
pub fn entry_type(vm: &mut Vm, c: &Call) -> Res<Value> {
    entry_of(vm, c.this)?;
    let words = ["navigate", "reload", "back_forward"];
    let i = usize::from(part(vm).came_by);
    Ok(vm.new_str(words.get(i).copied().unwrap_or(words[0])))
}
pub fn old_type(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &PERFORMANCE_NAVIGATION)?;
    Ok(Value::from_u32(part(vm).came_by.into()))
}
fn turns(vm: &mut Vm) -> Value {
    let all = own_trip(vm).map_or(0, |t| t.road.hops.len());
    Value::from_usize(all)
}
pub fn entry_turns(vm: &mut Vm, c: &Call) -> Res<Value> {
    entry_of(vm, c.this)?;
    Ok(turns(vm))
}
pub fn old_turns(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &PERFORMANCE_NAVIGATION)?;
    Ok(turns(vm))
}
