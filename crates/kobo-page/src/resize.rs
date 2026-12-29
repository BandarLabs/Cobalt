//! `ResizeObserver`.

use crate::conv;
use crate::css::cascade;
use crate::idl::{illegal_this, need, op, ro, Interface, INTERFACE};
use crate::layout::{self, ElementBox};
use crate::page::{page, Page, Part};
use crate::rect::Rect;
use kobo_dom::{ns, NodeId};
use kobo_js::data::{HostData, Kind};
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

pub static RESIZE_OBSERVER: Interface = Interface {
    name: "ResizeObserver",
    make: Some((1, make)),
    methods: &[
        op("observe", 1, observe),
        op("unobserve", 1, unobserve),
        op("disconnect", 0, disconnect),
    ],
    ..INTERFACE
};
pub static RESIZE_OBSERVER_ENTRY: Interface = Interface {
    name: "ResizeObserverEntry",
    attrs: &[
        ro("target", entry_get).with(0),
        ro("contentRect", entry_get).with(1),
        ro("borderBoxSize", entry_get).with(2),
        ro("contentBoxSize", entry_get).with(3),
        ro("devicePixelContentBoxSize", entry_get).with(4),
    ],
    ..INTERFACE
};
pub static RESIZE_OBSERVER_SIZE: Interface = Interface {
    name: "ResizeObserverSize",
    attrs: &[
        ro("inlineSize", size_get).with(0),
        ro("blockSize", size_get).with(1),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &RESIZE_OBSERVER);
    crate::idl::install(vm, &RESIZE_OBSERVER_ENTRY);
    crate::idl::install(vm, &RESIZE_OBSERVER_SIZE);
}

/// Which of an element's boxes is watched.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Content,
    Border,
    Device,
}
/// The inline size and the block size.
type Size = [f64; 2];

struct Target {
    node: NodeId,
    /// The node's object, which tells whether the node is still in use.
    object: Obj,
    which: Which,
    /// What the script was last told, `None` until it was told anything.
    last: Option<Size>,
}
/// What an observer watches.
struct Watch {
    turn: u32,
    targets: Vec<Target>,
}
#[derive(Default)]
struct Resizes {
    on: HashMap<Obj, Watch>,
    made: u32,
}
impl Part for Resizes {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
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
    p.part_ref::<Resizes>().is_some_and(|r| !r.on.is_empty())
}

struct Observer {
    callback: Value,
    turn: u32,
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
    }
}
/// The object of an entry, with its members in the order of the table.
struct Entry([Value; 5]);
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
struct SizeObject(Size);
impl HostData for SizeObject {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor ResizeObserver requires 'new'"));
    }
    need(vm, c, 1)?;
    let f = c.arg(vm, 0);
    let callback = conv::callback(vm, f)?;
    let proto = page(vm).proto_for(c, &RESIZE_OBSERVER).resolve(vm)?;
    let part = page(vm).part::<Resizes>();
    part.made += 1;
    let data = Observer {
        callback,
        turn: part.made,
    };
    Ok(vm.new_with(proto, Kind::host(data)).into())
}
fn this(vm: &mut Vm, c: &Call) -> Res<(Obj, u32)> {
    match (vm.host_data::<Observer>(c.this), c.this.as_object()) {
        (Some(d), Some(o)) => Ok((o, d.turn)),
        _ => illegal_this(vm),
    }
}
fn observe(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (me, turn) = this(vm, c)?;
    need(vm, c, 1)?;
    let (target, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let node = conv::element(vm, target)?;
    let which = match conv::member(vm, options, "box")? {
        None => Which::Content,
        Some(v) => match &*vm.to_text(v)? {
            "content-box" => Which::Content,
            "border-box" => Which::Border,
            "device-pixel-content-box" => Which::Device,
            _ => return Err(vm.type_error("There is no such box.")),
        },
    };
    let object = target.as_object().expect("it is a node");
    let p = page(vm);
    let watch = p.part::<Resizes>().on.entry(me).or_insert_with(|| Watch {
        turn,
        targets: Vec::new(),
    });
    // Whoever asks again for what is watched already has heard of it.
    let is_same = |t: &Target| t.node == node && t.which == which;
    if watch.targets.iter().any(is_same) {
        return Ok(Value::UNDEFINED);
    }
    watch.targets.retain(|t| t.node != node);
    watch.targets.push(Target {
        node,
        object,
        which,
        last: None,
    });
    p.tasks.draw();
    Ok(Value::UNDEFINED)
}
fn unobserve(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (me, _) = this(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let node = conv::element(vm, v)?;
    let on = &mut page(vm).part::<Resizes>().on;
    if let Some(w) = on.get_mut(&me) {
        w.targets.retain(|t| t.node != node);
        if w.targets.is_empty() {
            on.remove(&me);
        }
    }
    Ok(Value::UNDEFINED)
}
fn disconnect(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (me, _) = this(vm, c)?;
    page(vm).part::<Resizes>().on.remove(&me);
    Ok(Value::UNDEFINED)
}

fn turned(vertical: bool, width: f64, height: f64) -> Size {
    if vertical {
        [height, width]
    } else {
        [width, height]
    }
}
fn size_of((b, by): &Seen, which: Which, scale: f64) -> Size {
    let r = if which == Which::Border {
        &b.border
    } else {
        &b.content
    };
    let size = turned(b.vertical, r.width, r.height);
    if which == Which::Device {
        return size.map(|x| (x * scale).round());
    }
    size.map(|x| x / by)
}
/// The boxes of an element as they are laid out, and how many times as large as
/// it says itself it is drawn.
type Seen = (ElementBox, f64);
/// The boxes of an element as they are before anything turns them or moves them
/// to other columns, which makes none of them larger.
fn laid(p: &Page, n: NodeId) -> Option<ElementBox> {
    let mut b = layout::element(p, n)?;
    let own = p.part_ref::<crate::boxes::Boxes>();
    if let Some(own) = own.filter(|own| own.has_box(n)) {
        [b.border.width, b.border.height] = own.offset_size(p, n);
    }
    Some(b)
}
/// The elements for which more has to be asked than where their box is: those
/// that are enlarged, and parts of drawings, which have no box and are as large
/// as what they draw. Few pages have any.
fn apart(vm: &mut Vm) -> HashMap<NodeId, Seen> {
    let mut out = HashMap::new();
    let is_zoomed = cascade::is_any_zoomed();
    let p = page(vm);
    let Some(r) = p.part_ref::<Resizes>() else {
        return out;
    };
    let dom = &p.dom;
    let is_drawing = |n: NodeId| dom.element(n).is_some_and(|e| e.name.ns == ns!(svg));
    let all = r.on.values().flat_map(|w| &w.targets).map(|t| t.node);
    let all: Vec<NodeId> = all.filter(|&n| is_zoomed || is_drawing(n)).collect();
    for n in all {
        if out.contains_key(&n) {
            continue;
        }
        if let Some(b) = laid(page(vm), n) {
            let by = crate::geometry::zoom_of(vm, n);
            out.insert(n, (b, by));
        } else if let Some((w, h)) = crate::svg::size_alone(vm, n) {
            let r = Rect::new(0.0, 0.0, w, h);
            let b = ElementBox {
                border: r,
                content: r,
                ..ElementBox::default()
            };
            out.insert(n, (b, 1.0));
        }
    }
    out
}
/// How far down in the tree a node is, as it is shown.
fn depth(p: &Page, n: NodeId) -> u32 {
    crate::focus::flat_ancestors(p, n).count() as u32
}

/// What one observer has to hear of now.
struct News {
    observer: Obj,
    turn: u32,
    targets: Vec<(NodeId, Seen)>,
}
/// Finds what has another size than the scripts know of, among the elements
/// deeper than `above`. Tells also whether something higher up has to wait,
/// and how high the highest of those found is.
fn gather(vm: &mut Vm, above: u32) -> (Vec<News>, bool, u32) {
    let apart = apart(vm);
    let p = page(vm);
    let scale = p.options.scale;
    let (mut news, mut found) = (Vec::new(), Vec::new());
    let (mut waits, mut highest) = (false, u32::MAX);
    if let Some(r) = p.part_ref::<Resizes>() {
        for (&observer, w) in &r.on {
            let mut targets = Vec::new();
            for (at, t) in w.targets.iter().enumerate() {
                let seen = match apart.get(&t.node) {
                    Some(seen) => *seen,
                    None => (laid(p, t.node).unwrap_or_default(), 1.0),
                };
                let size = size_of(&seen, t.which, scale);
                // What is left out may have been laid out only for a script.
                if t.last == Some(size) || crate::boxes::unseen::is_left_out(p, t.node) {
                    continue;
                }
                let deep = depth(p, t.node);
                if deep <= above {
                    waits = true;
                    continue;
                }
                highest = highest.min(deep);
                targets.push((t.node, seen));
                found.push((observer, at, size));
            }
            if !targets.is_empty() {
                news.push(News {
                    observer,
                    turn: w.turn,
                    targets,
                });
            }
        }
    }
    let on = &mut p.part::<Resizes>().on;
    for (o, at, size) in found {
        if let Some(w) = on.get_mut(&o) {
            w.targets[at].last = Some(size);
        }
    }
    news.sort_by_key(|n| n.turn);
    (news, waits, highest)
}

/// Tells of sizes that have changed. A script may change more of them in
/// answer: what is deeper in the tree than the last that was told comes in the
/// same frame, the rest waits for the next, so that this ends.
pub fn look(vm: &mut Vm) -> Res<()> {
    let mut above = 0;
    loop {
        if !is_watching(page(vm)) {
            return Ok(());
        }
        let (news, waits, highest) = gather(vm, above);
        if news.is_empty() {
            if waits {
                page(vm).tasks.draw();
                let why = "ResizeObserver loop completed with undelivered notifications.";
                crate::script::report_words(vm, why)?;
            }
            return Ok(());
        }
        above = highest;
        tell(vm, news)?;
        layout::refresh(vm);
    }
}
fn tell(vm: &mut Vm, news: Vec<News>) -> Res<()> {
    let keep = page(vm).held.len();
    for n in &news {
        vm.root(n.observer.into());
        page(vm).held.extend(n.targets.iter().map(|t| t.0));
    }
    let mut out = Ok(());
    let mut news = news.into_iter();
    for n in news.by_ref() {
        let mark = vm.mark();
        let Some(f) = vm.host_data::<Observer>(n.observer.into()) else {
            continue;
        };
        let f = f.callback;
        let mut list = Vec::with_capacity(n.targets.len());
        for (node, seen) in &n.targets {
            let e = entry(vm, *node, seen)?;
            vm.root(e);
            list.push(e);
        }
        let list = vm.new_array(list);
        vm.root(list.into());
        let what = || crate::performance::What::Callback("ResizeObserverCallback", f);
        let first = crate::performance::script_enters(vm, what);
        let done = vm.call(f, n.observer.into(), &[list.into(), n.observer.into()]);
        let done = match done {
            Err(t) if t.is_stopped() => Err(t),
            Err(t) => crate::script::report_of(vm, f, t.value()),
            Ok(_) => crate::script::checkpoint(vm),
        };
        crate::performance::script_ends(vm, first);
        vm.release(mark);
        if done.is_err() {
            out = done;
            break;
        }
    }
    // Those who did not hear of it are told with the next frame.
    let p = page(vm);
    for n in news {
        if let Some(w) = p.part::<Resizes>().on.get_mut(&n.observer) {
            let missed = |t: &&mut Target| n.targets.iter().any(|x| x.0 == t.node);
            w.targets
                .iter_mut()
                .filter(missed)
                .for_each(|t| t.last = None);
        }
    }
    p.held.truncate(keep);
    out
}
fn entry(vm: &mut Vm, node: NodeId, seen: &Seen) -> Res<Value> {
    let target = crate::page::wrap(vm, node);
    let scale = page(vm).options.scale;
    let (c, by) = (seen.0.content, seen.1);
    let rect = Rect::new(c.x / by, c.y / by, c.width / by, c.height / by);
    let rect = crate::rect::read_only(vm, rect);
    vm.root(rect);
    let mut all = [target, rect, Value::NULL, Value::NULL, Value::NULL];
    for (at, which) in [Which::Border, Which::Content, Which::Device]
        .into_iter()
        .enumerate()
    {
        let size = SizeObject(size_of(seen, which, scale));
        let proto = crate::idl::install(vm, &RESIZE_OBSERVER_SIZE);
        let o = vm.new_with(proto, Kind::host(size));
        vm.root(o.into());
        let list = conv::frozen(vm, vec![o.into()])?;
        vm.root(list);
        all[2 + at] = list;
    }
    let proto = crate::idl::install(vm, &RESIZE_OBSERVER_ENTRY);
    let e = vm.new_with(proto, Kind::host(Entry(all)));
    Ok(e.into())
}
fn entry_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Entry>(c.this) {
        Some(e) => Ok(e.0[c.data as usize]),
        None => illegal_this(vm),
    }
}
fn size_get(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<SizeObject>(c.this) {
        Some(s) => Ok(Value::num(s.0[c.data as usize])),
        None => illegal_this(vm),
    }
}
