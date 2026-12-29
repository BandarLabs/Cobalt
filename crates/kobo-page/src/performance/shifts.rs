//! How far what a person sees jumps about while nobody has touched it.
//!
//! While an observer asks, the places of all boxes are kept from one frame to
//! the next. A box has jumped when it was laid out elsewhere and is also seen
//! elsewhere: neither scrolling nor a transform counts as that.

use super::shown::{self, at, more, more_json, shown, SHIFT};
use super::PERFORMANCE_ENTRY;
use crate::boxes::query::joined;
use crate::boxes::{flat_kids, Boxes};
use crate::conv;
use crate::css::cascade::{self, Key};
use crate::idl::{illegal_this, new_object, op, ro, Interface, INTERFACE};
use crate::intersection::root_rect;
use crate::page::{page, wrap_or_null, Page, Part};
use crate::rect::{self, Rect};
use crate::scene::read;
use kobo_dom::{ns, Data, NodeId};
use kobo_js::data::HostData;
use kobo_js::shape::QuickMap;
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;

/// So many nodes are followed.
const LOOKED: usize = 4000;
/// Nobody notices less than this many pixels.
const LEAST: f64 = 3.0;
/// So many of the boxes that jumped are told of.
const SOURCES: usize = 5;
/// For so many milliseconds after a person did something, what jumps is taken
/// for the answer to it.
const RECENT: f64 = 500.0;

/// A box in one frame.
#[derive(Clone, Copy)]
struct Place {
    /// The corner where its content begins, as it was laid out.
    laid: [f64; 2],
    /// The same in the window, wherever that is.
    corner: [f64; 2],
    /// What of it is in sight, if anything.
    seen: Option<Rect>,
    /// Scrolling does not move it, or not always.
    stays: bool,
}
#[derive(Default)]
pub struct Shifts {
    places: QuickMap<Key, Place>,
    /// Whether they are those of the last frame.
    follows: bool,
    stamp: Option<u64>,
}
impl Part for Shifts {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.places.retain(|k, _| !gone(k.0));
    }
}
fn shifts(vm: &mut Vm) -> &mut Shifts {
    page(vm).part()
}
/// Another document is in the window.
pub fn renew(vm: &mut Vm) {
    if page(vm).part_ref::<Shifts>().is_some() {
        *shifts(vm) = Shifts::default();
    }
}
/// An observer has begun to wait for this, or the last one has stopped.
pub fn asked(vm: &mut Vm, asks: bool) {
    if !asks && page(vm).part_ref::<Shifts>().is_some() {
        *shifts(vm) = Shifts::default();
    }
}

/// A node on the way through the document.
struct Step {
    key: Key,
    /// The step of the element around it.
    up: usize,
    place: Place,
    /// Where it is in the window with all that sticks out of it.
    whole: Rect,
    /// Nothing sticks out of it.
    clips: bool,
    visible: bool,
}
/// The corner of a box where reading begins.
fn corner(r: &Rect, from_right: bool) -> [f64; 2] {
    [if from_right { r.x + r.width } else { r.x }, r.y]
}
fn says(vm: &mut Vm, k: Key, name: &str, what: &str) -> bool {
    &*cascade::named(vm, k, name) == what
}
fn look(vm: &mut Vm, root: NodeId, view: &Rect) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    // With the step around each, the corner that reading begins at, and
    // whether something around it stays where it is.
    let mut open = vec![(root, usize::MAX, false, false)];
    for _ in 0..LOOKED {
        let Some((n, up, from_right, stays)) = open.pop() else {
            break;
        };
        let is_text = match &page(vm).dom.node(n).data {
            Data::Text(t) if t.is_blank() => continue,
            Data::Text(_) => true,
            Data::Element(_) => false,
            _ => continue,
        };
        if is_text {
            let p = page(vm);
            let rects = p.part_ref::<Boxes>();
            let rects = rects.map_or(Vec::new(), |b| b.text_rects(p, n, 0, u32::MAX));
            if !rects.is_empty() {
                add(&mut steps, (n, 0), up, joined(&rects), from_right, stays);
            }
            continue;
        }
        if !cascade::is_shown(vm, n) || says(vm, (n, 0), "opacity", "0") {
            continue;
        }
        let from_right =
            says(vm, (n, 0), "direction", "rtl") || says(vm, (n, 0), "writing-mode", "vertical-rl");
        let stays = stays || says(vm, (n, 0), "position", "fixed");
        let sticks = says(vm, (n, 0), "position", "sticky");
        let visible = says(vm, (n, 0), "visibility", "visible");
        let p = page(vm);
        let own = p.part_ref::<Boxes>().and_then(|b| {
            let laid = b.laid(p, n)?;
            let whole = b.border(p, n)?;
            let clips = crate::layout::around(p, n)?.0.is_some();
            Some((laid, whole, clips, b.offset_size(p, n)[0]))
        });
        let at = match own {
            Some((laid, whole, clips, wide)) => {
                steps.push(Step {
                    key: (n, 0),
                    up,
                    place: Place {
                        laid: [laid[0] + if from_right { wide } else { 0.0 }, laid[1]],
                        corner: corner(&whole, from_right),
                        seen: None,
                        stays: stays || sticks,
                    },
                    whole,
                    clips,
                    visible,
                });
                steps.len() - 1
            }
            None => up,
        };
        for (i, name) in ["before", "after"].into_iter().enumerate() {
            let Some(k) = cascade::styled_part(vm, n, name) else {
                continue;
            };
            let p = page(vm);
            let r = p.part_ref::<Boxes>();
            if let Some(r) = r.and_then(|b| b.made_border(p, n, i)) {
                add(&mut steps, k, at, r, from_right, stays);
            }
        }
        // A drawing is one thing.
        let e = page(vm).dom.element(n);
        if e.is_some_and(|e| e.name.ns == ns!(svg)) {
            continue;
        }
        let from = open.len();
        let kids = flat_kids(&page(vm).dom, n).into_iter();
        open.extend(kids.map(|k| (k, at, from_right, stays)));
        open[from..].reverse();
    }
    // What is in an element comes after it, so that all of that is known by
    // the time the element has its turn.
    let p = page(vm);
    for i in (0..steps.len()).rev() {
        let (up, whole, key) = (steps[i].up, steps[i].whole, steps[i].key);
        let is_element = key.1 == 0 && p.dom.is_element(key.0);
        let from = match is_element {
            // What it cuts off itself is not part of it already.
            true => crate::layout::around(p, key.0).and_then(|a| a.1),
            false if key.1 != 0 => Some(key.0),
            false => p.dom.parent(key.0),
        };
        steps[i].place.seen = super::paints::in_sight(p, from, whole, view);
        if let Some(u) = steps.get_mut(up).filter(|u| !u.clips) {
            if whole.width > 0.0 && whole.height > 0.0 && key.1 == 0 {
                u.whole = joined(&[u.whole, whole]);
            }
        }
    }
    steps
}
/// Adds what has no place of its own in the layout, but one within the element
/// around it.
fn add(steps: &mut Vec<Step>, key: Key, up: usize, r: Rect, from_right: bool, stays: bool) {
    let corner = corner(&r, from_right);
    let Some(u) = steps.get(up) else { return };
    let laid = [0, 1].map(|i| u.place.laid[i] + corner[i] - u.place.corner[i]);
    let place = Place {
        laid,
        corner,
        seen: None,
        stays: stays || u.place.stays,
    };
    let visible = u.visible;
    steps.push(Step {
        key,
        up,
        place,
        whole: r,
        clips: true,
        visible,
    });
}
/// Elements that show something whatever their style is.
const PICTURES: &[&str] = &[
    "img", "video", "canvas", "svg", "iframe", "embed", "object", "input", "button", "select",
    "textarea", "meter", "progress",
];
/// Whether a box leaves anything on the page itself.
fn has_ink(vm: &mut Vm, k: Key) -> bool {
    let is_clear = |t: &str| read::color(t).is_some_and(read::is_clear);
    if k.1 != 0 {
        let content = cascade::named(vm, k, "content");
        if !matches!(&*content, "\"\"" | "none" | "normal") {
            return true;
        }
    } else {
        let e = page(vm).dom.element(k.0);
        if e.is_none_or(|e| PICTURES.contains(&&*e.name.local)) {
            return true;
        }
    }
    let ground = cascade::named(vm, k, "background-color");
    if !is_clear(&ground)
        || !says(vm, k, "background-image", "none")
        || !says(vm, k, "box-shadow", "none")
    {
        return true;
    }
    ["top", "right", "bottom", "left"].iter().any(|side| {
        let color = cascade::named(vm, k, &format!("border-{side}-color"));
        !is_clear(&color) && !says(vm, k, &format!("border-{side}-width"), "0px")
    })
}

/// A box that jumped, and where it was seen before and after.
struct Source {
    key: Key,
    was: Rect,
    is: Rect,
    /// How much of the window it went through.
    area: f64,
}
fn holds(outer: &Rect, inner: &Rect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.x + outer.width >= inner.x + inner.width
        && outer.y + outer.height >= inner.y + inner.height
}
/// Takes a box among those that are told of: the largest few, and none that is
/// all in another one.
fn choose(all: &mut Vec<Source>, new: Source) {
    let within = |a: &Source, b: &Source| holds(&b.was, &a.was) && holds(&b.is, &a.is);
    if all.iter().any(|a| within(&new, a)) {
        return;
    }
    all.retain(|a| !within(a, &new));
    let place = all.iter().position(|a| a.area < new.area);
    all.insert(place.unwrap_or(all.len()), new);
    all.truncate(SOURCES);
}
/// The point of the window that is next to a corner outside of it.
fn beside(view: &Rect, [x, y]: [f64; 2]) -> Rect {
    let x = x.max(view.x).min(view.x + view.width);
    let y = y.max(view.y).min(view.y + view.height);
    Rect::new(x, y, 0.0, 0.0)
}
fn apart(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs())
}

/// A frame was drawn.
pub fn drew(vm: &mut Vm, now: f64) {
    let stamp = page(vm).part_ref::<Boxes>().map(Boxes::stamp);
    let s = shifts(vm);
    if s.follows && s.stamp == stamp {
        return;
    }
    s.stamp = stamp;
    let p = page(vm);
    let Some(doc) = p.document else { return };
    let Some(root) = p.dom.document_element(doc) else {
        return;
    };
    let view = root_rect(p, Some(doc));
    let steps = look(vm, root, &view);
    let s = shifts(vm);
    let follows = std::mem::replace(&mut s.follows, true);
    let visible = steps.iter().filter(|s| s.visible);
    let places = visible.map(|s| (s.key, s.place)).collect();
    let before = std::mem::replace(&mut s.places, places);
    if !follows || view.area() <= 0.0 {
        return;
    }
    let mut regions: Vec<Rect> = Vec::new();
    let mut far = 0.0f64;
    let mut sources = Vec::new();
    for s in steps.iter().filter(|s| s.visible) {
        let Some(old) = before.get(&s.key) else {
            continue;
        };
        let (is, was) = (s.place.seen, old.seen);
        if is.is_none() && was.is_none() || s.place.stays != old.stays {
            continue;
        }
        let moved = apart(s.place.corner, old.corner);
        if moved < LEAST || apart(s.place.laid, old.laid) < LEAST || !has_ink(vm, s.key) {
            continue;
        }
        far = far.max(moved);
        regions.extend(is.into_iter().chain(was));
        let source = Source {
            key: s.key,
            was: was.unwrap_or_else(|| beside(&view, old.corner)),
            is: is.unwrap_or_else(|| beside(&view, s.place.corner)),
            area: shown::covered(is.into_iter().chain(was)),
        };
        choose(&mut sources, source);
    }
    if regions.is_empty() {
        return;
    }
    let most = view.width.max(view.height);
    let value = shown::covered(regions) / view.area() * (far.min(most) / most);
    if value > 0.0 {
        tell(vm, value, sources, now);
    }
}
fn tell(vm: &mut Vm, value: f64, sources: Vec<Source>, now: f64) {
    let last = shown(vm).pressed;
    let mut all = Vec::with_capacity(sources.len());
    for s in sources {
        // Nothing stands for a box that only a style has made.
        let node = wrap_or_null(vm, Some(s.key.0).filter(|_| s.key.1 == 0));
        let was = rect::read_only(vm, s.was);
        vm.root(was);
        let is = rect::read_only(vm, s.is);
        vm.root(is);
        let o = new_object(vm, &LAYOUT_SHIFT_ATTRIBUTION, Told([node, was, is]));
        all.push(Value::from(o));
    }
    let all = conv::frozen(vm, all).unwrap_or(Value::NULL);
    vm.root(all);
    let is_recent = last.is_some_and(|t| now - t < RECENT);
    let more = vec![
        Value::num(value),
        Value::bool(is_recent),
        Value::num(last.unwrap_or(0.0)),
        all,
    ];
    let o = shown::make(vm, SHIFT, "", [now, 0.0], more);
    shown::tell(vm, SHIFT, o, now, now);
}

pub static LAYOUT_SHIFT: Interface = Interface {
    name: "LayoutShift",
    parent: Some(&PERFORMANCE_ENTRY),
    attrs: &[
        ro("value", more).with(at(SHIFT, 0)),
        ro("hadRecentInput", more).with(at(SHIFT, 1)),
        ro("lastInputTime", more).with(at(SHIFT, 2)),
        ro("sources", more).with(at(SHIFT, 3)),
    ],
    methods: &[op("toJSON", 0, |vm, c| more_json(vm, c, &LAYOUT_SHIFT))],
    ..INTERFACE
};
/// The node, and where it was and is.
struct Told([Value; 3]);
impl HostData for Told {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.values(&self.0);
    }
}
static LAYOUT_SHIFT_ATTRIBUTION: Interface = Interface {
    name: "LayoutShiftAttribution",
    attrs: &[
        ro("node", told).with(0),
        ro("previousRect", told).with(1),
        ro("currentRect", told).with(2),
    ],
    methods: &[op("toJSON", 0, |vm, c| {
        told(vm, c)?;
        super::json(vm, c.this, &["previousRect", "currentRect"])
    })],
    ..INTERFACE
};
fn told(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(t) = vm.host_data::<Told>(c.this) else {
        return illegal_this(vm);
    };
    let v = t.0.get(c.data as usize).copied().unwrap_or(Value::NULL);
    match conv::as_node(vm, v) {
        // What has left the page is not to be held on to by this.
        Some(n) if !page(vm).dom.node(n).connected => Ok(Value::NULL),
        _ => Ok(v),
    }
}
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &LAYOUT_SHIFT);
    crate::idl::install(vm, &LAYOUT_SHIFT_ATTRIBUTION);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(n: u32, was: Rect, by: f64) -> Source {
        let is = was.moved(0.0, by);
        Source {
            key: (NodeId::from_raw(n).unwrap(), 0),
            was,
            is,
            area: shown::covered([was, is]),
        }
    }
    #[test]
    fn a_box_that_is_all_in_another_that_jumped_with_it_is_not_told_of() {
        let mut all = Vec::new();
        choose(
            &mut all,
            source(1, Rect::new(0.0, 0.0, 300.0, 200.0), 160.0),
        );
        choose(
            &mut all,
            source(2, Rect::new(10.0, 10.0, 50.0, 50.0), 160.0),
        );
        assert_eq!(all.len(), 1);
        choose(
            &mut all,
            source(3, Rect::new(0.0, 0.0, 400.0, 200.0), 160.0),
        );
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].key.0.raw(), 3);
    }
    #[test]
    fn the_five_that_went_through_most_of_the_window_are_told_of() {
        let mut all = Vec::new();
        for n in 1..=7 {
            let r = Rect::new(f64::from(n) * 100.0, 0.0, f64::from(n) * 10.0, 10.0);
            choose(&mut all, source(n, r, 50.0));
        }
        let told: Vec<u32> = all.iter().map(|s| s.key.0.raw()).collect();
        assert_eq!(told, [7, 6, 5, 4, 3]);
    }
}
