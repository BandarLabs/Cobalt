//! `IntersectionObserver`.

use crate::boxes::query::Way;
use crate::boxes::Boxes;
use crate::conv;
use crate::error::dom_error;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::layout;
use crate::page::{page, wrap, Page, Part};
use crate::rect::{self, Rect};
use crate::rest;
use kobo_dom::token::{Token, Tokenizer};
use kobo_dom::NodeId;
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Marker, Obj, Res, Throw, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

pub static INTERSECTION_OBSERVER: Interface = Interface {
    name: "IntersectionObserver",
    make: Some((1, make)),
    attrs: &[
        ro("root", get).with(0),
        ro("rootMargin", get).with(1),
        ro("scrollMargin", get).with(2),
        ro("thresholds", get).with(3),
        ro("delay", get).with(4),
        ro("trackVisibility", get).with(5),
    ],
    methods: &[
        op("observe", 1, observe),
        op("unobserve", 1, unobserve),
        op("disconnect", 0, disconnect),
        op("takeRecords", 0, take_records),
    ],
    ..INTERFACE
};
pub static INTERSECTION_OBSERVER_ENTRY: Interface = Interface {
    name: "IntersectionObserverEntry",
    make: Some((1, make_entry)),
    attrs: &[
        ro("time", entry_get).with(0),
        ro("rootBounds", entry_get).with(1),
        ro("boundingClientRect", entry_get).with(2),
        ro("intersectionRect", entry_get).with(3),
        ro("isIntersecting", entry_get).with(4),
        ro("isVisible", entry_get).with(5),
        ro("intersectionRatio", entry_get).with(6),
        ro("target", entry_get).with(7),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &INTERSECTION_OBSERVER);
    crate::idl::install(vm, &INTERSECTION_OBSERVER_ENTRY);
}

/// One side of a margin.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Length {
    Pixels(f64),
    Percent(f64),
}
impl Length {
    fn of(self, whole: f64) -> f64 {
        match self {
            Length::Pixels(n) => n,
            Length::Percent(n) => whole * n / 100.0,
        }
    }
}
/// The top, the right, the bottom and the left.
type Margin = [Length; 4];
fn grown(r: &Rect, by: &Margin) -> Rect {
    r.grown([
        by[0].of(r.height),
        by[1].of(r.width),
        by[2].of(r.height),
        by[3].of(r.width),
    ])
}
fn write_margin(m: &Margin) -> String {
    let side = |l: &Length| match l {
        Length::Pixels(n) => format!("{n}px"),
        Length::Percent(n) => format!("{n}%"),
    };
    m.iter().map(side).collect::<Vec<_>>().join(" ")
}
/// One to four lengths in pixels, in what stands for a fixed number of them, or
/// in percent.
fn read_margin(s: &str) -> Option<Margin> {
    let mut all = Vec::new();
    for t in Tokenizer::new(&kobo_dom::token::preprocess(s)) {
        all.push(match t.t {
            Token::White => continue,
            Token::Percent(n) => Length::Percent(n.value),
            Token::Dimension(n, unit) => {
                let pixels = match &*unit.to_ascii_lowercase() {
                    "px" => 1.0,
                    "in" => 96.0,
                    "cm" => 96.0 / 2.54,
                    "mm" => 96.0 / 25.4,
                    "q" => 96.0 / 101.6,
                    "pt" => 96.0 / 72.0,
                    "pc" => 16.0,
                    _ => return None,
                };
                Length::Pixels((n.value * pixels).trunc() + 0.0)
            }
            _ => return None,
        });
    }
    let zero = Length::Pixels(0.0);
    Some(match all[..] {
        [] => [zero; 4],
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    })
}

/// What an observer was made with.
struct Options {
    root: Option<NodeId>,
    margin: Margin,
    scroll_margin: Margin,
    thresholds: Vec<f64>,
    delay: i32,
    visibility: bool,
}
/// The object of an observer.
struct Observer {
    callback: Value,
    root: Value,
    thresholds: Value,
    turn: u32,
    options: Rc<Options>,
    /// Entries that are still to be told.
    queue: Vec<Value>,
}
impl HostData for Observer {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.values(&[self.callback, self.root, self.thresholds]);
        m.values(&self.queue);
    }
}
/// The object of an entry, with its members in the order of the table.
struct Entry([Value; 8]);
impl HostData for Entry {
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

struct Target {
    node: NodeId,
    /// The node's object, which tells whether the node is still in use.
    object: Obj,
    /// What the script was last told, `None` until it was told anything.
    last: Option<News>,
}
/// How many thresholds are passed, whether the target is in sight at all, and
/// whether it is there for certain. A script hears when one of them changes.
type News = (usize, bool, bool);
struct Watch {
    turn: u32,
    options: Rc<Options>,
    targets: Vec<Target>,
    /// When it last looked, for one that asked for a delay.
    looked: Option<f64>,
}
#[derive(Default)]
struct Sights {
    on: HashMap<Obj, Watch>,
    /// Observers with entries that a task is about to tell.
    waiting: Vec<Obj>,
    made: u32,
    /// Screens below what is in sight that count as seen by now.
    ahead: u32,
}
impl Part for Sights {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for &o in &self.waiting {
            m.object(o);
        }
    }
    fn trace_more(&self, m: &mut Marker) -> bool {
        let mut more = false;
        for (&o, w) in &self.on {
            if !m.has_object(o) && w.targets.iter().any(|t| m.has_object(t.object)) {
                m.object(o);
                more = true;
            }
        }
        more
    }
    fn swept(&mut self, m: &Marker) {
        self.on.retain(|&o, w| {
            w.targets.retain(|t| m.has_object(t.object));
            m.has_object(o) && !w.targets.is_empty()
        });
    }
}
pub fn is_watching(p: &Page) -> bool {
    p.part_ref::<Sights>().is_some_and(|s| !s.on.is_empty())
}

fn margin(vm: &mut Vm, options: Value, name: &str) -> Res<Margin> {
    let text = match conv::member(vm, options, name)? {
        Some(v) => vm.to_text(v)?.to_string(),
        None => String::new(),
    };
    read_margin(&text).ok_or_else(|| {
        let why = format!("The {name} must be in pixels or percent.");
        dom_error(vm, "SyntaxError", &why)
    })
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor IntersectionObserver requires 'new'"));
    }
    need(vm, c, 1)?;
    let (f, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let callback = conv::callback(vm, f)?;
    let delay = match conv::member(vm, options, "delay")? {
        Some(v) => conv::long(vm, v)?,
        None => 0,
    };
    let root_value = conv::member(vm, options, "root")?.unwrap_or(Value::NULL);
    vm.root(root_value);
    let root = if root_value.is_nullish() {
        None
    } else {
        let n = conv::as_node(vm, root_value).filter(|&n| {
            let dom = &page(vm).dom;
            dom.is_element(n) || dom.document(n).is_some()
        });
        match n {
            Some(n) => Some(n),
            None => return Err(vm.type_error("The root is neither an element nor a document.")),
        }
    };
    let root_margin = margin(vm, options, "rootMargin")?;
    let scroll_margin = margin(vm, options, "scrollMargin")?;
    let mut thresholds = Vec::new();
    if let Some(v) = conv::member(vm, options, "threshold")? {
        if v.as_object().is_some() {
            for v in conv::sequence(vm, v)? {
                thresholds.push(conv::double(vm, v)?);
            }
        } else {
            thresholds.push(conv::double(vm, v)?);
        }
    }
    if thresholds.iter().any(|t| !(0.0..=1.0).contains(t)) {
        return Err(vm.range_error("A threshold is a number from 0 to 1."));
    }
    thresholds.sort_by(f64::total_cmp);
    if thresholds.is_empty() {
        thresholds.push(0.0);
    }
    let visibility = conv::member_bool(vm, options, "trackVisibility", false)?;
    let delay = if visibility { delay.max(100) } else { delay };
    let values = thresholds.iter().map(|&t| Value::num(t)).collect();
    let list = conv::frozen(vm, values)?;
    vm.root(list);
    let proto = page(vm).proto_for(c, &INTERSECTION_OBSERVER).resolve(vm)?;
    let part = page(vm).part::<Sights>();
    part.made += 1;
    let data = Observer {
        callback,
        root: root_value,
        thresholds: list,
        turn: part.made,
        options: Rc::new(Options {
            root,
            margin: root_margin,
            scroll_margin,
            thresholds,
            delay,
            visibility,
        }),
        queue: Vec::new(),
    };
    Ok(vm.new_with(proto, Kind::host(data)).into())
}
fn this(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match (vm.host_data::<Observer>(c.this), c.this.as_object()) {
        (Some(_), Some(o)) => Ok(o),
        _ => illegal_this(vm),
    }
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(o) = vm.host_data::<Observer>(c.this) else {
        return illegal_this(vm);
    };
    let text = match c.data {
        0 if o.root.is_nullish() => return Ok(Value::NULL),
        0 => return Ok(o.root),
        1 => write_margin(&o.options.margin),
        2 => write_margin(&o.options.scroll_margin),
        3 => return Ok(o.thresholds),
        4 => return Ok(Value::int(o.options.delay)),
        _ => return Ok(Value::bool(o.options.visibility)),
    };
    Ok(vm.new_str(&text))
}
fn observe(vm: &mut Vm, c: &Call) -> Res<Value> {
    let me = this(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let node = conv::element(vm, v)?;
    let object = v.as_object().expect("it is a node");
    let o = vm.host_data::<Observer>(me.into()).expect("checked");
    let (turn, options) = (o.turn, o.options.clone());
    let p = page(vm);
    let watch = p.part::<Sights>().on.entry(me).or_insert_with(|| Watch {
        turn,
        options,
        targets: Vec::new(),
        looked: None,
    });
    if watch.targets.iter().any(|t| t.node == node) {
        return Ok(Value::UNDEFINED);
    }
    watch.targets.push(Target {
        node,
        object,
        last: None,
    });
    p.tasks.draw();
    Ok(Value::UNDEFINED)
}
fn unobserve(vm: &mut Vm, c: &Call) -> Res<Value> {
    let me = this(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let node = conv::element(vm, v)?;
    let on = &mut page(vm).part::<Sights>().on;
    if let Some(w) = on.get_mut(&me) {
        w.targets.retain(|t| t.node != node);
        if w.targets.is_empty() {
            on.remove(&me);
        }
    }
    Ok(Value::UNDEFINED)
}
fn disconnect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let me = this(vm, c)?;
    page(vm).part::<Sights>().on.remove(&me);
    Ok(Value::UNDEFINED)
}
fn take(vm: &mut Vm, o: Obj) -> Vec<Value> {
    vm.host_data_mut::<Observer>(o.into())
        .map(|o| std::mem::take(&mut o.queue))
        .unwrap_or_default()
}
fn take_records(vm: &mut Vm, c: &Call) -> Res<Value> {
    let me = this(vm, c)?;
    let list = take(vm, me);
    Ok(vm.new_array(list).into())
}

// ---- What is in sight ----

/// The most screens that count as seen ahead of the reader.
pub const FARTHEST: u32 = 5;

/// How many screens below what is in sight count as seen.
pub fn ahead(p: &Page) -> f64 {
    p.part_ref::<Sights>().map_or(0.0, |s| f64::from(s.ahead))
}
/// Counts one more screen as seen, if the program wants that and somebody
/// waits for it. The page has come to rest with those before.
pub fn look_further(p: &mut Page) -> bool {
    let most = p.options.ahead.min(FARTHEST);
    if most == 0 || !layout::is_there(p) || !layout::is_watched(p) {
        return false;
    }
    let s = p.part::<Sights>();
    if s.ahead >= most {
        return false;
    }
    s.ahead += 1;
    p.tasks.draw();
    true
}
/// How far below the window an observer sees. One that leaves out a good part
/// of the window wants to know what the reader looks at, which no screen ahead
/// can tell.
fn further(p: &Page, o: &Options) -> f64 {
    let view = layout::viewport(p).height;
    match o.root.is_none() && o.margin[2].of(view) > -view / 3.0 {
        true => ahead(p) * view,
        false => 0.0,
    }
}
fn lengthened(r: &Rect, by: f64) -> Rect {
    r.grown([0.0, 0.0, by, 0.0])
}

/// How a target stands to the root of its observer.
#[derive(Default)]
struct Sight {
    root: Rect,
    target: Rect,
    shared: Option<Rect>,
    /// The page it is on may not know what the root is like.
    is_strange: bool,
}
/// Tables never scroll, whatever their style says.
fn is_table(p: &Page, n: NodeId) -> bool {
    let dress = p.part_ref::<Boxes>().and_then(|b| b.dress(n));
    dress.is_some_and(|d| d.look.display.is_table())
}
/// The rectangle a root shows, before any margin. An element that cuts its
/// contents off shows them only where it does not.
pub fn root_rect(p: &Page, root: Option<NodeId>) -> Rect {
    match root.filter(|&r| p.dom.is_element(r)) {
        None => match root.and_then(|doc| crate::frame::frame_of(p, doc)) {
            None => layout::viewport(p),
            Some(f) if crate::frame::popup::of(p, f).is_some() => {
                let w = crate::frame::popup::of(p, f).map(|w| w.place);
                let side = |n: Option<i32>| f64::from(n.unwrap_or(0));
                Rect {
                    width: side(w.map(|w| w.width)),
                    height: side(w.map(|w| w.height)),
                    ..Rect::default()
                }
            }
            Some(f) => {
                let shows = root_rect(p, Some(f));
                shows.moved(-shows.x, -shows.y)
            }
        },
        Some(r) => layout::element(p, r).map_or(Rect::default(), |b| match b.clip {
            Some(c) if !is_table(p, r) => c.rect,
            _ => b.border,
        }),
    }
}
/// The part of a box that is left by what cuts it off: its sides, for one that
/// scrolls or hides the rest, and its `clip-path`. `None` if nothing does, and
/// `None` in it if nothing is left.
fn clipped(vm: &mut Vm, n: NodeId, sides: Option<Rect>) -> Option<Option<Rect>> {
    match (crate::boxes::shapes::left_by_clip(vm, n), sides) {
        (None, None) => None,
        (None, Some(r)) => Some(Some(r)),
        (Some(left), None) => Some(left),
        (Some(left), Some(r)) => Some(left.and_then(|l| r.shared(&l))),
    }
}
/// How a target that is no box but a part of a drawing is seen: all of it, what
/// the drawing leaves of it, and the drawing.
fn drawn(vm: &mut Vm, n: NodeId) -> Option<(Rect, Option<Rect>, Option<NodeId>)> {
    let r = crate::svg::hit::painted_in_view(vm, n)?;
    let mut seen = Some(r);
    let mut at = Some(n);
    // Up to the drawing, which is a box like any other.
    while let Some(e) = at {
        let p = page(vm);
        if layout::element(p, e).is_some() {
            break;
        }
        if let Some(left) = crate::svg::hit::left_by_clip(vm, e) {
            seen = seen.zip(left).and_then(|(r, l)| r.shared(&l));
        }
        at = crate::focus::flat_parent(page(vm), e).filter(|&u| page(vm).dom.is_element(u));
    }
    Some((r, seen, at))
}
/// Whether the page in view may know how a target stands to its own window.
fn is_own_site(p: &Page, doc: NodeId) -> bool {
    let of = |doc| crate::frame::origin_of_doc(p, doc);
    let all = of(doc).zip(of(p.main_doc()));
    all.is_none_or(|(a, b)| a.may_look(b))
}
/// The standard's "compute the intersection of a target element and the root",
/// going from box to box as they are laid out inside one another.
fn sight(vm: &mut Vm, o: &Options, n: NodeId) -> Sight {
    let mut out = Sight::default();
    let p = page(vm);
    let doc = p.dom.node(n).doc;
    // How the window of the page around it is made is nothing for a page of
    // another site, and it cannot see beyond that window either.
    let is_strange = o.root.is_none() && !is_own_site(p, doc);
    let none = [Length::Pixels(0.0); 4];
    let (margin, scroll_margin) = match is_strange {
        true => (none, none),
        false => (o.margin, o.scroll_margin),
    };
    let whole = root_rect(p, o.root);
    if o.root.is_some_and(|r| p.dom.node(r).doc != doc && r != doc) {
        return out;
    }
    let further = further(p, o);
    let view = layout::viewport(p).height;
    let element = o.root.filter(|&r| p.dom.is_element(r));
    if element.is_some_and(|r| r == n || !p.dom.node(r).connected) {
        return out;
    }
    let is_there = p.dom.node(n).connected && !crate::boxes::unseen::is_left_out(p, n);
    if !is_there {
        return out;
    }
    let found = match layout::element(p, n) {
        Some(b) => Some((b.border, Some(b.border), b.container)),
        None => drawn(vm, n),
    };
    let Some((target, mut seen, mut at)) = found else {
        return out;
    };
    let mut doc = doc;
    // The frames gone through, with what was left of the target before each.
    let mut ways: Vec<(Way, Rect)> = Vec::new();
    while at.is_none() || at != element {
        if let Some((clip, container)) = at.and_then(|c| layout::around(page(vm), c)) {
            let own = at.unwrap_or(n);
            if let Some(left) = clipped(vm, own, clip.map(|c| c.rect)) {
                let scrolls = clip.is_some_and(|c| c.scrolls);
                let shows = left.map(|sides| match scrolls {
                    // Many pages scroll in a box as good as the window.
                    true if sides.height > view / 2.0 => {
                        lengthened(&grown(&sides, &scroll_margin), further)
                    }
                    true => grown(&sides, &scroll_margin),
                    false => sides,
                });
                seen = seen.zip(shows).and_then(|(r, shows)| r.shared(&shows));
            }
            at = container;
            continue;
        }
        if at.is_none() && element.is_some() {
            // The root is not among the boxes around the target.
            return out;
        }
        if o.root.is_some() {
            break;
        }
        // The page's own window is the root. A frame is looked through on the
        // way there.
        let p = page(vm);
        let Some(f) = crate::frame::around(p, doc) else {
            break;
        };
        let Some(b) = layout::element(p, f).filter(|_| p.dom.node(f).connected) else {
            return out;
        };
        let shows = b.clip.map_or(b.border, |c| c.rect);
        let content = p.part_ref::<Boxes>().and_then(|own| own.content_way(p, f));
        let (way, [w, h]) = content.unwrap_or_else(|| {
            let way = Way::plane([1.0, 0.0, 0.0, 1.0, shows.x, shows.y]);
            (way, [shows.width, shows.height])
        });
        let window = Rect::new(0.0, 0.0, w, h);
        let left = seen.and_then(|r| r.shared(&grown(&window, &scroll_margin)));
        ways.push((way, left.unwrap_or_default()));
        // One that is seen from the side has nothing to see on it.
        let left = left.filter(|_| way.undo((0.0, 0.0)).is_some());
        seen = left.map(|r| way.rect([r.x, r.y, r.width, r.height]));
        (at, doc) = (b.container, p.dom.node(f).doc);
    }
    out.root = grown(&whole, &margin);
    out.target = target;
    out.is_strange = is_strange;
    let mut root = Some(out.root);
    if let Some(r) = element {
        if let Some(left) = crate::boxes::shapes::left_by_clip(vm, r) {
            root = root.zip(left).and_then(|(a, b)| a.shared(&b));
        }
    } else {
        // The window scrolls as well.
        root = root.map(|r| grown(&r, &scroll_margin));
    }
    let root = root.map(|r| lengthened(&r, further));
    out.shared = seen.zip(root).and_then(|(r, root)| r.shared(&root));
    // Back to what the document of the target calls these places.
    for (way, before) in ways.into_iter().rev() {
        out.shared = out.shared.and_then(|r| {
            let corners = [
                (r.x, r.y),
                (r.x + r.width, r.y),
                (r.x + r.width, r.y + r.height),
                (r.x, r.y + r.height),
            ];
            let mut all = [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ];
            for at in corners {
                let (x, y) = way.undo(at)?;
                all = [all[0].min(x), all[1].min(y), all[2].max(x), all[3].max(y)];
            }
            let [left, top, right, bottom] = all;
            before.shared(&Rect::new(left, top, right - left, bottom - top))
        });
    }
    out
}

/// Looks at every target, once in a frame.
pub fn look(vm: &mut Vm, now: f64) {
    let p = page(vm);
    let mut all: Vec<(u32, Obj)> = match p.part_ref::<Sights>() {
        Some(s) => s.on.iter().map(|(&o, w)| (w.turn, o)).collect(),
        None => return,
    };
    all.sort_by_key(|x| x.0);
    for (_, o) in all {
        let p = page(vm);
        let Some(w) = p.part::<Sights>().on.get_mut(&o) else {
            continue;
        };
        let options = w.options.clone();
        if options.delay > 0 && w.looked.is_some_and(|t| now - t < f64::from(options.delay)) {
            p.tasks.draw();
            continue;
        }
        w.looked = Some(now);
        let targets: Vec<(NodeId, Option<News>)> =
            w.targets.iter().map(|t| (t.node, t.last)).collect();
        for (i, (n, last)) in targets.into_iter().enumerate() {
            let p = page(vm);
            // Nothing is ever shown of a document without a window.
            let doc = p.dom.node(n).doc;
            if !crate::legacy::is_seen(p, doc) && options.root.is_none() {
                continue;
            }
            let s = sight(vm, &options, n);
            let is_in = s.shared.is_some();
            let shared = s.shared.unwrap_or_default();
            let ratio = match s.target.area() {
                a if a > 0.0 => (shared.area() / a).min(1.0),
                _ => f64::from(u8::from(is_in)),
            };
            let passed = options.thresholds.iter().filter(|&&t| is_in && t <= ratio);
            let passed = passed.count();
            // Less of it than the least that was asked for counts as none.
            let is_in = passed > 0;
            let visible = options.visibility && is_in && is_uncovered(vm, n, shared);
            let news = (passed, is_in, visible);
            if last == Some(news) {
                continue;
            }
            let watch = page(vm).part::<Sights>().on.get_mut(&o);
            if let Some(t) = watch.and_then(|w| w.targets.get_mut(i)) {
                t.last = Some(news);
            }
            let mark = vm.mark();
            // The observer, its callback and its target may all come from
            // different windows. The entry uses the observer's clock.
            let e = vm.in_realm(vm.realm_of(o), |vm| {
                entry(vm, now, &s, shared, (ratio, is_in, visible), n)
            });
            if let Some(o) = vm.host_data_mut::<Observer>(o.into()) {
                o.queue.push(e);
            }
            vm.release(mark);
            let waiting = &mut page(vm).part::<Sights>().waiting;
            waiting.push(o);
            if waiting.len() == 1 {
                crate::task::queue(vm, tell, Value::UNDEFINED);
            }
        }
    }
}
/// Whether all that is in sight of a target is seen as it is.
fn is_uncovered(vm: &mut Vm, n: NodeId, area: Rect) -> bool {
    match layout::own(page(vm)).is_some() {
        true => crate::uncovered::is_uncovered(vm, n, area),
        false => layout::is_uncovered(page(vm), n),
    }
}
/// `how` is how much of it is in sight, whether that is enough, and whether
/// nothing is over it.
fn entry(
    vm: &mut Vm,
    now: f64,
    s: &Sight,
    shared: Rect,
    how: (f64, bool, bool),
    n: NodeId,
) -> Value {
    let target = wrap(vm, n);
    let mut rects = [Value::NULL; 3];
    for (i, r) in [s.root, s.target, shared].into_iter().enumerate() {
        if i == 0 && s.is_strange {
            continue;
        }
        rects[i] = rect::read_only(vm, r);
        vm.root(rects[i]);
    }
    let all = [
        Value::num(crate::performance::own(page(vm), now)),
        rects[0],
        rects[1],
        rects[2],
        Value::bool(how.1),
        Value::bool(how.2),
        Value::num(how.0),
        target,
    ];
    let proto = crate::idl::install(vm, &INTERSECTION_OBSERVER_ENTRY);
    vm.new_with(proto, Kind::host(Entry(all))).into()
}
/// The standard's "notify intersection observers".
fn tell(vm: &mut Vm, _: Value) -> Res<()> {
    let ours = rest::takes_turn(vm);
    let mut list = std::mem::take(&mut page(vm).part::<Sights>().waiting);
    list.dedup();
    for &o in &list {
        vm.root(o.into());
    }
    tell_all(vm, ours, list.into_iter())
}
fn tell_all(vm: &mut Vm, ours: bool, mut list: std::vec::IntoIter<Obj>) -> Res<()> {
    while let Some(o) = list.next() {
        let records = take(vm, o);
        let Some(f) = vm.host_data::<Observer>(o.into()).map(|o| o.callback) else {
            continue;
        };
        if records.is_empty() {
            continue;
        }
        let mark = vm.mark();
        let records = vm.new_array(records);
        vm.root(records.into());
        let args = [records.into(), o.into()];
        let what = || crate::performance::What::Callback("IntersectionObserverCallback", f);
        let first = crate::performance::script_enters(vm, what);
        let call = |vm: &mut Vm| rest::script(vm, ours, |vm| vm.call(f, o.into(), &args));
        let done = rest::then(vm, ours, &[f], call, move |vm, r, kept| {
            let ours = rest::takes(vm);
            match r {
                Err(t) if !t.is_stopped() => crate::script::report_of(vm, kept[0], t.value())?,
                r => _ = r?,
            }
            let done = rest::nothing(rest::opened(vm, ours, crate::script::checkpoint));
            crate::performance::script_ends(vm, first);
            done
        });
        if vm.is_parked() {
            let left: Vec<Value> = list.as_slice().iter().map(|&o| o.into()).collect();
            rest::later(vm, &left, move |vm, done, _| {
                let ours = rest::takes(vm);
                rest::nothing(match done {
                    Ok(_) => tell_all(vm, ours, list),
                    Err(t) => put_off(vm, list, t),
                })
            });
            return done.map(|_| ());
        }
        if let Err(t) = done {
            return put_off(vm, list, t);
        }
        vm.release(mark);
    }
    Ok(())
}
/// One was ended; the others hear of theirs next time.
fn put_off(vm: &mut Vm, left: std::vec::IntoIter<Obj>, why: Throw) -> Res<()> {
    page(vm).part::<Sights>().waiting.splice(0..0, left);
    crate::task::queue(vm, tell, Value::UNDEFINED);
    Err(why)
}

// ---- Entries ----

fn make_entry(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor IntersectionObserverEntry requires 'new'"));
    }
    need(vm, c, 1)?;
    let dict = c.arg(vm, 0);
    let mut all = [Value::NULL; 8];
    // The members of a dictionary are read in the order of their names.
    for (at, name) in [
        (2, "boundingClientRect"),
        (6, "intersectionRatio"),
        (3, "intersectionRect"),
        (4, "isIntersecting"),
        (5, "isVisible"),
        (1, "rootBounds"),
        (7, "target"),
        (0, "time"),
    ] {
        let Some(v) = conv::member(vm, dict, name)? else {
            return Err(vm.type_error(&format!("The member {name} is missing.")));
        };
        all[at] = match at {
            1 if v.is_nullish() => Value::NULL,
            1..=3 => {
                let r = rect::from_dict(vm, v)?;
                rect::read_only(vm, r)
            }
            4 | 5 => Value::bool(vm.truthy(v)),
            0 | 6 => Value::num(conv::double(vm, v)?),
            _ => {
                conv::element(vm, v)?;
                v
            }
        };
        vm.root(all[at]);
    }
    let proto = page(vm)
        .proto_for(c, &INTERSECTION_OBSERVER_ENTRY)
        .resolve(vm)?;
    let e = vm.new_with(proto, Kind::host(Entry(all)));
    Ok(e.into())
}
fn entry_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Entry>(c.this) {
        Some(e) => Ok(e.0[c.data as usize]),
        None => illegal_this(vm),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_margin_takes_one_to_four_lengths_like_the_property() {
        let written = |s: &str| read_margin(s).map(|m| write_margin(&m));
        assert_eq!(written("").as_deref(), Some("0px 0px 0px 0px"));
        assert_eq!(written("10% 20px").as_deref(), Some("10% 20px 10% 20px"));
        assert_eq!(written("1px 2px 3px").as_deref(), Some("1px 2px 3px 2px"));
        assert_eq!(written("1cm").as_deref(), Some("37px 37px 37px 37px"));
        for wrong in ["1", "2em", "auto", "1px, 2px", "1px 1px 1px 1px 1px"] {
            assert_eq!(written(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn once_a_page_rests_what_is_a_few_screens_down_counts_as_seen_too() {
        let seen = |ahead: u32| {
            let options = crate::Options {
                width: 100,
                height: 100,
                fonts: Some(Rc::new(kobo_flow::Average)),
                frame: std::time::Duration::from_millis(1),
                ahead,
                ..crate::Options::default()
            };
            let net = Box::new(crate::net::Offline::new());
            let mut p = crate::LivePage::new("https://a.test/", options, net);
            p.read(
                "<!DOCTYPE html><style>p { height: 90px; margin: 0 0 20px }</style>
                <p id=0><p id=1><p id=2><p id=3><p id=4><p id=5><p id=6><p id=7>
                <script>
                const all = [], now = [];
                const hear = to => es => es.forEach(e => e.isIntersecting && to.push(e.target.id));
                const a = new IntersectionObserver(hear(all));
                const b = new IntersectionObserver(hear(now), { rootMargin: '0px 0px -60%' });
                document.querySelectorAll('p').forEach(e => { a.observe(e); b.observe(e) });
                </script>",
            );
            p.end();
            p.run(std::time::Duration::from_secs(1));
            p.eval("all.join('') + ' ' + now.join('')")
                .expect("it answers")
        };
        assert_eq!(seen(0), "0 0");
        assert_eq!(seen(2), "012 0");
        assert_eq!(seen(100), "012345 0");
    }
}
