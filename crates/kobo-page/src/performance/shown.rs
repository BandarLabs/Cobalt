//! What a window has shown and when, for the observers that ask: the largest
//! of it, the elements that the page has named, and the containers of them.
//!
//! Nothing of a document is looked at before an observer asks. One that comes
//! late and wants to know of what was before gets it from a short list of the
//! frames that brought something new.

use super::paints::{self, Paint, Seen};
use super::{entry_of, json, observer, part, tell_soon, Awaited, Entry, LOOKS, PERFORMANCE_ENTRY};
use crate::conv;
use crate::focus::flat_ancestors;
use crate::idl::{new_object, op, ro, Interface, INTERFACE};
use crate::page::{page, wrap_or_null, Page, Part};
use crate::rect::{self, Rect};
use kobo_dom::{local_name, Change, LocalName, NodeId, Text};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::HashSet;

/// The kinds of entries that are kept apart from those that `getEntries`
/// gives, each with how many are kept for observers that come later.
const KEPT: [(&str, usize); 5] = [
    ("largest-contentful-paint", 150),
    ("element", 150),
    ("container", 150),
    ("layout-shift", 150),
    ("longtask", 200),
];
pub const LARGEST: usize = 0;
pub const ELEMENT: usize = 1;
pub const CONTAINER: usize = 2;
pub const SHIFT: usize = 3;
pub const TASK: usize = 4;
/// Those for which a document has to be looked through.
const PAINTS: u8 = 1 << LARGEST | 1 << ELEMENT | 1 << CONTAINER;

/// So many frames are remembered.
const FRAMES: usize = 64;
/// A document that has not changed is looked at this often all the same, in
/// milliseconds, as what moves by itself may come into sight.
const AGAIN: f64 = 250.0;
/// A picture with fewer bits than this for each dot it is drawn on is there to
/// keep the place of another.
const DULL: f64 = 0.05;
/// What a container has painted is kept in so many pieces. One with more is
/// not followed any further.
const PIECES: usize = 400;
/// So many containers are followed.
const ROOTS: usize = 2000;

/// A frame that was the first with something new in it.
struct Frame {
    /// How far the table of nodes went, and how much had been loaded.
    nodes: usize,
    news: u32,
    at: f64,
}
/// An element whose content is told of as one.
struct Root {
    of: NodeId,
    name: Text,
    /// What it has painted, as rectangles that do not cover each other.
    pieces: Vec<Rect>,
    /// When it did so first, and when it was first followed.
    first: f64,
}
#[derive(Default)]
struct Kept {
    entries: Vec<Obj>,
    dropped: usize,
}
#[derive(Default)]
pub struct Shown {
    /// A bit for each of [`KEPT`] that an observer waits for now.
    asks: u8,
    frames: Vec<Frame>,
    known: HashSet<Seen>,
    /// Whether the last frame was looked at, so that what is new now was not
    /// there before.
    follows: bool,
    /// How the document was when it was last looked at.
    stamp: Option<(u64, u32)>,
    looked: f64,
    /// When a person did something for the first and for the last time. What is
    /// painted from then on may be their doing.
    first_input: Option<f64>,
    last_input: Option<f64>,
    /// The same without scrolling.
    pub pressed: Option<f64>,
    largest: f64,
    roots: Vec<Root>,
    kept: [Kept; KEPT.len()],
}
impl Part for Shown {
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
        let all = self.kept.iter().flat_map(|k| &k.entries);
        all.for_each(|&o| m.object(o));
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.known.retain(|k| !gone(k.0));
        self.roots.retain(|r| !gone(r.of));
        // The numbers of nodes no longer say how old they are.
        self.frames.clear();
    }
}
impl Shown {
    /// Whether frames are to be made and looked at.
    fn is_busy(&self) -> bool {
        let is_over = self.first_input.is_some() && self.asks == 1 << LARGEST;
        self.asks & (PAINTS | 1 << SHIFT) != 0 && !is_over
    }
    pub fn asks(&self, which: usize) -> bool {
        self.asks & 1 << which != 0
    }
}
pub fn shown(vm: &mut Vm) -> &mut Shown {
    page(vm).part()
}
/// Another document is in the window. Those who wait still do.
pub fn renew(vm: &mut Vm) {
    let s = shown(vm);
    let asks = s.asks;
    *s = Shown {
        asks,
        ..Shown::default()
    };
}
pub fn which(kind: &str) -> Option<usize> {
    KEPT.iter().position(|k| k.0 == kind)
}
/// The kinds that the observers of this window wait for have changed.
pub fn asked(vm: &mut Vm) {
    let mut asks = 0;
    for w in part(vm).observers.clone() {
        let Ok(w) = observer(vm, w.into()) else {
            continue;
        };
        for i in w.kinds.iter().filter_map(|k| which(k)) {
            asks |= 1 << i;
        }
    }
    let s = shown(vm);
    if s.asks == asks {
        return;
    }
    s.asks = asks;
    if asks & PAINTS == 0 {
        s.follows = false;
    }
    super::shifts::asked(vm, asks & 1 << SHIFT != 0);
    let is_busy = shown(vm).is_busy();
    settle(vm);
    if is_busy {
        page(vm).tasks.draw();
    }
}
/// Finds out whether any window needs frames to be made for this.
fn settle(vm: &mut Vm) {
    let p = page(vm);
    let mut all = crate::frame::windows(p).into_iter();
    let busy = |r| p.part_of::<Shown>(r).is_some_and(Shown::is_busy);
    let is_busy = all.any(busy);
    p.part::<Awaited>().shown = is_busy;
}

/// Whether a frame has to be looked at for this window.
pub fn is_due(p: &Page, r: RealmId) -> bool {
    let news = p.part_ref::<Awaited>().map_or(0, |a| a.news);
    let nodes = p.dom.table_len();
    let Some(s) = p.part_of::<Shown>(r) else {
        return true;
    };
    let is_same = |f: &Frame| f.nodes == nodes && f.news == news;
    s.is_busy() || !s.frames.last().is_some_and(is_same)
}
/// A frame was drawn with a document in it.
pub fn drew(vm: &mut Vm, now: f64) {
    let news = page(vm).part::<Awaited>().news;
    let nodes = page(vm).dom.table_len();
    let s = shown(vm);
    let is_new = |f: &Frame| f.nodes != nodes || f.news != news;
    if s.frames.last().is_none_or(is_new) {
        if s.frames.len() >= FRAMES {
            // The older ones are told apart less well then.
            let mut i = 0;
            s.frames.retain(|_| {
                i += 1;
                i % 2 == 0
            });
        }
        s.frames.push(Frame {
            nodes,
            news,
            at: now,
        });
    }
    if !s.is_busy() {
        return;
    }
    if s.asks(SHIFT) {
        super::shifts::drew(vm, now);
    }
    let s = shown(vm);
    if s.asks & PAINTS == 0 {
        return;
    }
    let boxes = page(vm).part_ref::<crate::boxes::Boxes>();
    let stamp = boxes.map(|b| (b.stamp(), news));
    let s = shown(vm);
    if s.follows && s.stamp == stamp && now - s.looked < AGAIN {
        return;
    }
    let Some(doc) = page(vm).document else { return };
    let mut known = std::mem::take(&mut shown(vm).known);
    let mut all = paints::find(vm, doc, &mut known);
    let s = shown(vm);
    s.known = known;
    s.stamp = stamp;
    let before = std::mem::replace(&mut s.looked, now);
    let follows = std::mem::replace(&mut s.follows, true);
    if all.is_empty() {
        return;
    }
    date(vm, &mut all, now, follows.then_some(before));
    if shown(vm).asks(LARGEST) {
        largest(vm, &all, now);
    }
    if shown(vm).asks(ELEMENT) {
        elements(vm, &all, now);
    }
    if shown(vm).asks(CONTAINER) {
        containers(vm, &all, now);
    }
}
/// Says when each was painted and when its file came. `before` is the frame that was looked at last, or nothing if the
/// last frames were not, so that all of this may be older.
fn date(vm: &mut Vm, all: &mut [Paint], now: f64, before: Option<f64>) {
    let first = match part(vm).looks {
        LOOKS => super::first_content(vm),
        _ => None,
    };
    for p in all.iter_mut() {
        let file = p.address.as_ref().map(|a| crate::image::real(a));
        let came = file.and_then(|a| super::came(vm, a));
        p.file = came.map(|c| c.1);
        let end = came.map(|c| c.0);
        let (at, before) = match before {
            Some(b) => (now, b),
            None => {
                let frames = &shown(vm).frames;
                let has = |f: &Frame| {
                    f.nodes > p.of.raw() as usize
                        && f.at >= end.unwrap_or(0.0).max(first.unwrap_or(0.0))
                };
                match frames.iter().position(has) {
                    Some(i) => {
                        let before = i.checked_sub(1).and_then(|i| frames.get(i));
                        (frames[i].at, before.map_or(0.0, |f| f.at))
                    }
                    None => (now, now),
                }
            }
        };
        p.at = at.min(now);
        // A file that was there before the element could be seen was of no use
        // until then.
        p.loaded = match end {
            Some(end) if end > before => end.min(p.at),
            _ => p.at,
        };
    }
    all.sort_by(|a, b| a.at.total_cmp(&b.at));
}
/// Runs of paints that belong to one frame, as places in the list.
fn frames(all: &[Paint]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, p) in all.iter().enumerate() {
        match out.last_mut().filter(|r| all[r.start].at == p.at) {
            Some(r) => r.end = i + 1,
            None => out.push(i..i + 1),
        }
    }
    out
}

/// Makes an entry of one of these kinds. All it says is worked out right away,
/// as the page may change before it asks.
pub fn make(vm: &mut Vm, k: usize, name: &str, times: [f64; 2], more: Vec<Value>) -> Obj {
    let i = match k {
        LARGEST => &LARGEST_CONTENTFUL_PAINT,
        ELEMENT => &PERFORMANCE_ELEMENT_TIMING,
        CONTAINER => &PERFORMANCE_CONTAINER_TIMING,
        SHIFT => &super::shifts::LAYOUT_SHIFT,
        _ => &super::long::PERFORMANCE_LONG_TASK_TIMING,
    };
    let mut e = Entry::plain(KEPT[k].0, name.into(), times[0], times[1]);
    e.more = more;
    let o = new_object(vm, i, e);
    vm.root(o.into());
    o
}
/// Keeps an entry for those who come later and tells those who wait. `at` is
/// when it happened, which may be before some of them asked.
pub fn tell(vm: &mut Vm, k: usize, o: Obj, at: f64, now: f64) {
    let (kind, most) = KEPT[k];
    let kept = &mut shown(vm).kept[k];
    let is_kept = kept.entries.len() < most;
    if is_kept {
        kept.entries.push(o);
    } else {
        kept.dropped += 1;
    }
    for w in part(vm).observers.clone() {
        let Ok(w) = observer(vm, w.into()) else {
            continue;
        };
        if !w.kinds.iter().any(|k| k == kind) {
            continue;
        }
        let asked = w.asked.iter().find(|a| a.0 == k);
        let (since, buffered) = asked.map_or((0.0, false), |a| (a.1, a.2));
        let is_old = at < now && at <= since;
        if !is_old || buffered && is_kept {
            w.waiting.push(o);
            tell_soon(vm);
        }
    }
}
pub fn kept(vm: &mut Vm, k: usize) -> Vec<Obj> {
    shown(vm).kept[k].entries.clone()
}
pub fn dropped(vm: &mut Vm, k: usize) -> usize {
    shown(vm).kept[k].dropped
}

fn largest(vm: &mut Vm, all: &[Paint], now: f64) {
    let end = shown(vm).first_input.unwrap_or(f64::INFINITY);
    for r in frames(all) {
        let mut best: Option<usize> = None;
        for i in r {
            let p = &all[i];
            let dots = p.seen.area();
            let is_dull = p.file.is_some_and(|s| (s as f64) * 8.0 < DULL * dots);
            if p.is_ground || p.address.is_some() && is_dull || p.at > end {
                continue;
            }
            let least = best.map_or(shown(vm).largest, |b| all[b].size);
            if p.size > least {
                best = Some(i);
            }
        }
        let Some(p) = best.map(|b| &all[b]) else {
            continue;
        };
        shown(vm).largest = p.size;
        let element = wrap_or_null(vm, Some(p.of));
        let id = attr(vm, p.of, &local_name!("id"));
        let id = conv::value(vm, &id.unwrap_or_default());
        vm.root(id);
        let url = address(vm, p);
        let loaded = if p.address.is_some() { p.loaded } else { 0.0 };
        let more = vec![
            Value::num(p.at),
            Value::NULL,
            Value::num(p.at),
            Value::num(loaded),
            Value::num(p.size.round()),
            id,
            url,
            element,
        ];
        let o = make(vm, LARGEST, "", [p.at, 0.0], more);
        tell(vm, LARGEST, o, p.at, now);
    }
}
fn attr(vm: &mut Vm, n: NodeId, name: &LocalName) -> Option<Text> {
    page(vm).dom.attr(n, name).cloned()
}
/// Where a picture was asked for. One that is all in its address is not
/// repeated in full.
fn address(vm: &mut Vm, p: &Paint) -> Value {
    let url = p.address.as_deref().map_or("", crate::image::real);
    let end = match url.starts_with("data:") {
        true => url.char_indices().nth(100).map_or(url.len(), |c| c.0),
        false => url.len(),
    };
    let url = conv::from_utf8(url.get(..end).unwrap_or(url).as_bytes());
    let v = conv::value(vm, &url);
    vm.root(v)
}
fn elements(vm: &mut Vm, all: &[Paint], now: f64) {
    let named = LocalName::from("elementtiming");
    for p in all {
        let Some(name) = attr(vm, p.of, &named) else {
            continue;
        };
        let element = wrap_or_null(vm, Some(p.of));
        let name = conv::value(vm, &name);
        vm.root(name);
        let id = attr(vm, p.of, &local_name!("id"));
        let id = conv::value(vm, &id.unwrap_or_default());
        vm.root(id);
        let url = address(vm, p);
        let place = rect::read_only(vm, p.seen);
        vm.root(place);
        let is_text = p.address.is_none();
        let more = vec![
            Value::num(p.at),
            Value::NULL,
            Value::num(p.at),
            Value::num(if is_text { 0.0 } else { p.loaded }),
            place,
            name,
            Value::from_u32(p.natural[0]),
            Value::from_u32(p.natural[1]),
            id,
            element,
            url,
        ];
        let name = if is_text { "text-paint" } else { "image-paint" };
        let o = make(vm, ELEMENT, name, [p.at, 0.0], more);
        tell(vm, ELEMENT, o, p.at, now);
    }
}

// ---- Containers ----

/// The elements that something painted in `n` is told of, from within.
fn roots(p: &Page, n: NodeId) -> Vec<(NodeId, Text)> {
    let [timing, ignore] = ["containertiming", "containertimingignore"].map(LocalName::from);
    let mut out = Vec::new();
    for a in flat_ancestors(p, n) {
        let is_html = p
            .dom
            .element(a)
            .is_some_and(|e| e.name.ns == kobo_dom::ns!(html));
        if !is_html {
            continue;
        }
        if let Some(name) = p.dom.attr(a, &timing) {
            out.push((a, name.clone()));
        }
        if p.dom.has_attr(a, &ignore) {
            break;
        }
    }
    out
}
/// Adds a rectangle to some that do not cover each other. Gives how much of it
/// was not covered before.
fn grow(pieces: &mut Vec<Rect>, r: Rect) -> f64 {
    let mut left = vec![r];
    for old in pieces.iter() {
        if left.is_empty() || left.len() > PIECES {
            break;
        }
        left = left.iter().flat_map(|r| without(r, old)).collect();
    }
    let new = left.iter().map(Rect::area).sum();
    pieces.extend(left);
    new
}
/// What of a rectangle is not in another, in up to four pieces.
fn without(r: &Rect, hole: &Rect) -> Vec<Rect> {
    let Some(h) = r.shared(hole).filter(|h| h.width > 0.0 && h.height > 0.0) else {
        return vec![*r];
    };
    let (right, low) = (r.x + r.width, r.y + r.height);
    let (h_right, h_low) = (h.x + h.width, h.y + h.height);
    let all = [
        Rect::new(r.x, r.y, r.width, h.y - r.y),
        Rect::new(r.x, h_low, r.width, low - h_low),
        Rect::new(r.x, h.y, h.x - r.x, h.height),
        Rect::new(h_right, h.y, right - h_right, h.height),
    ];
    let has_room = |r: &Rect| r.width > 0.0 && r.height > 0.0;
    all.into_iter().filter(has_room).collect()
}
/// How much a union of rectangles covers, for others that count the same way.
pub fn covered(all: impl IntoIterator<Item = Rect>) -> f64 {
    let mut pieces = Vec::new();
    all.into_iter().map(|r| grow(&mut pieces, r)).sum()
}
fn containers(vm: &mut Vm, all: &[Paint], now: f64) {
    for r in frames(all) {
        // The containers in the order in which they got something, with the
        // largest thing in each.
        let mut news: Vec<(NodeId, usize)> = Vec::new();
        for i in r.clone() {
            let p = &all[i];
            for (of, name) in roots(page(vm), p.of) {
                let s = shown(vm);
                let at = match s.roots.iter().position(|r| r.of == of && r.name == name) {
                    Some(at) => at,
                    None if s.roots.len() >= ROOTS => continue,
                    None => {
                        s.roots.push(Root {
                            of,
                            name,
                            pieces: Vec::new(),
                            first: p.at,
                        });
                        s.roots.len() - 1
                    }
                };
                let is_over = s
                    .last_input
                    .is_some_and(|t| s.roots[at].first < t && p.at >= t);
                let root = &mut s.roots[at];
                if is_over || root.pieces.len() > PIECES || grow(&mut root.pieces, p.seen) <= 0.0 {
                    continue;
                }
                match news.iter_mut().find(|n| n.0 == of) {
                    Some(n) if p.seen.area() > all[n.1].seen.area() => n.1 = i,
                    Some(_) => {}
                    None => news.push((of, i)),
                }
            }
        }
        let at = all[r.start].at;
        for (of, i) in news {
            container(vm, of, all[i].of, at, now);
        }
    }
}
fn container(vm: &mut Vm, of: NodeId, last: NodeId, at: f64, now: f64) {
    let Some(r) = shown(vm).roots.iter().find(|r| r.of == of) else {
        return;
    };
    let size: f64 = r.pieces.iter().map(Rect::area).sum();
    let whole = crate::boxes::query::joined(&r.pieces);
    let (first, name) = (r.first, r.name.clone());
    let place = rect::read_only(vm, whole);
    vm.root(place);
    let name = conv::value(vm, &name);
    vm.root(name);
    let last = wrap_or_null(vm, Some(last));
    let root = wrap_or_null(vm, Some(of));
    let more = vec![
        Value::num(at),
        Value::NULL,
        place,
        name,
        Value::num(size.round()),
        Value::num(first),
        last,
        root,
    ];
    let o = make(vm, CONTAINER, "", [at, 0.0], more);
    tell(vm, CONTAINER, o, at, now);
}
/// A container that is taken out, moved or named anew begins from nothing.
pub fn changed(vm: &mut Vm, change: &Change) -> Res<()> {
    let (n, is_all) = match change {
        Change::Disconnected(n, _) | Change::Moved(n, _) => (*n, true),
        Change::Attribute { target, name, .. } if &**name == "containertiming" => (*target, false),
        _ => return Ok(()),
    };
    let p = page(vm);
    let r = p.realm_of_node(n);
    if p.part_of::<Shown>(r).is_none_or(|s| s.roots.is_empty()) {
        return Ok(());
    }
    vm.in_realm(r, |vm| {
        let mut roots = std::mem::take(&mut shown(vm).roots);
        let mut known = std::mem::take(&mut shown(vm).known);
        let dom = &page(vm).dom;
        let mut gone = false;
        roots.retain(|r| {
            let goes = r.of == n || is_all && dom.contains(n, r.of);
            gone |= goes;
            !goes
        });
        if gone && is_all {
            // It is painted once more when it is back.
            known.retain(|k| !dom.contains(n, k.0));
        }
        let s = shown(vm);
        (s.roots, s.known) = (roots, known);
        if gone {
            s.stamp = None;
        }
    });
    Ok(())
}

/// A person has done something in this window. What is painted from here on is
/// not what the page had to show by itself.
pub fn input(vm: &mut Vm, is_scroll: bool) {
    let now = super::now(page(vm));
    let s = shown(vm);
    s.last_input = Some(now);
    if !is_scroll {
        s.pressed = Some(now);
    }
    if s.first_input.is_none() {
        s.first_input = Some(now);
        settle(vm);
    }
}

// ---- Interfaces ----

/// The number of a member among what an entry of one of the kinds says. An
/// element is only told as long as it is in the page.
pub const fn at(kind: usize, i: usize) -> u32 {
    (kind << 8 | i) as u32
}
pub const IN_PAGE: usize = 128;
pub fn more(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (kind, i) = (c.data as usize >> 8, c.data as usize & 127);
    let e = entry_of(vm, c.this)?;
    if KEPT.get(kind).is_none_or(|k| k.0 != e.kind) {
        return crate::idl::illegal_this(vm);
    }
    let v = e.more.get(i).copied().unwrap_or(Value::NULL);
    if c.data as usize & IN_PAGE == 0 {
        return Ok(v);
    }
    let Some(n) = conv::as_node(vm, v) else {
        return Ok(Value::NULL);
    };
    let p = page(vm);
    let node = p.dom.node(n);
    let is_there = node.connected && p.window_showing(node.doc).is_some();
    Ok(if is_there { v } else { Value::NULL })
}
/// What such an entry says as plain data: all but the elements.
pub fn more_json(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<Value> {
    entry_of(vm, c.this)?;
    let mut names = vec!["name", "entryType", "startTime", "duration", "navigationId"];
    let own = i.attrs.iter().filter(|a| a.data as usize & IN_PAGE == 0);
    names.extend(own.map(|a| a.name));
    json(vm, c.this, &names)
}

pub static LARGEST_CONTENTFUL_PAINT: Interface = Interface {
    name: "LargestContentfulPaint",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("paintTime", more).with(at(LARGEST, 0)),
        ro("presentationTime", more).with(at(LARGEST, 1)),
        ro("renderTime", more).with(at(LARGEST, 2)),
        ro("loadTime", more).with(at(LARGEST, 3)),
        ro("size", more).with(at(LARGEST, 4)),
        ro("id", more).with(at(LARGEST, 5)),
        ro("url", more).with(at(LARGEST, 6)),
        ro("element", more).with(at(LARGEST, 7 | IN_PAGE)),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        more_json(vm, c, &LARGEST_CONTENTFUL_PAINT)
    })],
    ..INTERFACE
};
pub static PERFORMANCE_ELEMENT_TIMING: Interface = Interface {
    name: "PerformanceElementTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("paintTime", more).with(at(ELEMENT, 0)),
        ro("presentationTime", more).with(at(ELEMENT, 1)),
        ro("renderTime", more).with(at(ELEMENT, 2)),
        ro("loadTime", more).with(at(ELEMENT, 3)),
        ro("intersectionRect", more).with(at(ELEMENT, 4)),
        ro("identifier", more).with(at(ELEMENT, 5)),
        ro("naturalWidth", more).with(at(ELEMENT, 6)),
        ro("naturalHeight", more).with(at(ELEMENT, 7)),
        ro("id", more).with(at(ELEMENT, 8)),
        ro("element", more).with(at(ELEMENT, 9 | IN_PAGE)),
        ro("url", more).with(at(ELEMENT, 10)),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        more_json(vm, c, &PERFORMANCE_ELEMENT_TIMING)
    })],
    ..INTERFACE
};
pub static PERFORMANCE_CONTAINER_TIMING: Interface = Interface {
    name: "PerformanceContainerTiming",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("paintTime", more).with(at(CONTAINER, 0)),
        ro("presentationTime", more).with(at(CONTAINER, 1)),
        ro("intersectionRect", more).with(at(CONTAINER, 2)),
        ro("identifier", more).with(at(CONTAINER, 3)),
        ro("size", more).with(at(CONTAINER, 4)),
        ro("firstRenderTime", more).with(at(CONTAINER, 5)),
        ro("lastPaintedElement", more).with(at(CONTAINER, 6 | IN_PAGE)),
        ro("rootElement", more).with(at(CONTAINER, 7 | IN_PAGE)),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        more_json(vm, c, &PERFORMANCE_CONTAINER_TIMING)
    })],
    ..INTERFACE
};

/// What a window has of this and a worker has not.
pub fn install(vm: &mut Vm) {
    for i in [
        &LARGEST_CONTENTFUL_PAINT,
        &PERFORMANCE_ELEMENT_TIMING,
        &PERFORMANCE_CONTAINER_TIMING,
    ] {
        crate::idl::install(vm, i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_two_pictures_cover_together_is_counted_once() {
        let a = Rect::new(0.0, 0.0, 100.0, 100.0);
        let b = Rect::new(50.0, 50.0, 100.0, 100.0);
        assert_eq!(covered([a, b]), 17_500.0);
        assert_eq!(covered([a, a]), 10_000.0);
        assert_eq!(covered([a, Rect::new(10.0, 10.0, 10.0, 10.0)]), 10_000.0);
    }
    #[test]
    fn a_hole_in_the_middle_leaves_four_pieces() {
        let r = Rect::new(0.0, 0.0, 30.0, 30.0);
        let all = without(&r, &Rect::new(10.0, 10.0, 10.0, 10.0));
        assert_eq!(all.len(), 4);
        assert_eq!(all.iter().map(Rect::area).sum::<f64>(), 800.0);
    }
}
