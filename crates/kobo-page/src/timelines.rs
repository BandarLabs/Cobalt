//! What animations go by: the clock, or how far something is scrolled.
//!
//! Where the program shows movement, an animation that goes by scrolling is
//! looked at once for each frame. What a timeline said then holds until the
//! next one, so that all that goes by it is at the same place. Elsewhere only
//! scripts that ask are told how far one is.

use crate::boxes::scroll::{self, Pane};
use crate::conv;
use crate::css::cascade::{self, Key};
use crate::css::compute::share;
use crate::css::decl;
use crate::css::props;
use crate::css::typed;
use crate::css::value::{self, number, Env, Letters};
use crate::idl::{construct, illegal_this, new_object, ro, Interface, INTERFACE};
use crate::page::{moment, page, Page, Part};
use kobo_dom::token::{Tok, Token};
use kobo_dom::NodeId;
use kobo_js::data::HostData;
use kobo_js::{Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::rc::Rc;

/// The way that counts for a timeline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    Block,
    Inline,
    X,
    Y,
}
impl Axis {
    pub fn read(t: &str) -> Option<Axis> {
        Some(match t {
            "block" => Axis::Block,
            "inline" => Axis::Inline,
            "x" => Axis::X,
            "y" => Axis::Y,
            _ => return None,
        })
    }
    fn name(self) -> &'static str {
        match self {
            Axis::Block => "block",
            Axis::Inline => "inline",
            Axis::X => "x",
            Axis::Y => "y",
        }
    }
}
/// What a timeline goes by.
#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    /// Nothing, for as long as the one that a style names is nowhere.
    Nowhere,
    /// The clock, from so many milliseconds after the page began.
    Clock(f64),
    /// How far an element is scrolled, or the window it stands for.
    Scroll(Option<NodeId>, Axis),
    /// How far an element has come through what scrolls around it, the edges
    /// of which are moved inwards by so much.
    View(NodeId, Axis, [Rc<str>; 2]),
}
struct Timeline {
    kind: Kind,
    /// The element it is about, which is to stay as long as this does.
    of: Value,
    /// What it said when somebody last looked.
    said: Option<Option<Sight>>,
    /// No frame has looked at it yet.
    is_new: bool,
    /// What has the animation that alone goes by it.
    own: Option<Key>,
}
impl HostData for Timeline {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.of);
    }
}
/// Where scrolling is, along the way that counts, all from the side where
/// lines or paragraphs begin.
#[derive(Clone, PartialEq, Debug)]
pub struct Sight {
    at: f64,
    /// How far one can scroll.
    most: f64,
    view: Option<View>,
}
/// Where an element is in what scrolls, and how much of that is seen.
#[derive(Clone, PartialEq, Debug)]
struct View {
    /// Where scrolling is when the element begins to come in and has come in,
    /// and when it begins to go out and has gone.
    enter: [f64; 2],
    leave: [f64; 2],
}
/// A part of the way of an element through what scrolls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stretch {
    Cover,
    Contain,
    Entry,
    Exit,
    EntryCrossing,
    ExitCrossing,
    Scroll,
}
const STRETCHES: [(&str, Stretch); 7] = [
    ("cover", Stretch::Cover),
    ("contain", Stretch::Contain),
    ("entry", Stretch::Entry),
    ("exit", Stretch::Exit),
    ("entry-crossing", Stretch::EntryCrossing),
    ("exit-crossing", Stretch::ExitCrossing),
    ("scroll", Stretch::Scroll),
];
impl Stretch {
    pub fn read(t: &str) -> Option<Stretch> {
        let named = STRETCHES.iter().find(|s| s.0.eq_ignore_ascii_case(t));
        named.map(|s| s.1)
    }
    pub fn name(self) -> &'static str {
        let named = STRETCHES.iter().find(|s| s.1 == self);
        named.map_or("none", |s| s.0)
    }
}
/// Where an animation begins or ends on its timeline: `None` for the whole of
/// it.
pub type Edge = Option<Place>;
#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub on: Option<Stretch>,
    /// How far along that, as a style has it.
    pub far: Rc<str>,
}
impl Place {
    /// As a style writes it. Nothing said of how far means all the way back,
    /// or to the end.
    pub fn read(t: &str, is_end: bool) -> Edge {
        let t = t.trim();
        if t.is_empty() || t == "normal" {
            return None;
        }
        let (first, rest) = t.split_once(' ').unwrap_or((t, ""));
        let on = Stretch::read(first);
        let far = if on.is_some() { rest.trim() } else { t };
        let far = match (far, is_end) {
            ("", false) => "0%",
            ("", true) => "100%",
            (t, _) => t,
        };
        let far = far.into();
        Some(Place { on, far })
    }
    /// The same for a keyframe, which says how far it is by a share, and need
    /// not name a part of the way.
    pub fn of_keyframe(t: &str) -> Option<Place> {
        let words = decl::words(t.trim());
        let (name, far) = match &words[..] {
            [far] => (None, far),
            [name, far] => (Some(name), far),
            _ => return None,
        };
        let on = match name {
            Some(n) => Some(Stretch::read(n)?),
            None => None,
        };
        let share = typed::share(far, on.is_none())?;
        let far = format!("{share}%").into();
        Some(Place { on, far })
    }
    fn name(&self) -> &'static str {
        self.on.map_or("none", Stretch::name)
    }
}

impl Sight {
    /// Where a part of the way begins and ends, as places that are scrolled to.
    fn stretch(&self, on: Option<Stretch>) -> [f64; 2] {
        let whole = [0.0, self.most];
        let Some(v) = &self.view else { return whole };
        let (enter, leave) = (v.enter, v.leave);
        // One that is larger than what is seen fills it for a while instead.
        let inside = [enter[1].min(leave[0]), enter[1].max(leave[0])];
        match on.unwrap_or(Stretch::Cover) {
            Stretch::Cover => [enter[0], leave[1]],
            Stretch::Contain => inside,
            Stretch::Entry => [enter[0], inside[0]],
            Stretch::Exit => [inside[1], leave[1]],
            Stretch::EntryCrossing => enter,
            Stretch::ExitCrossing => leave,
            Stretch::Scroll => whole,
        }
    }
    /// How far it is, in hundredths.
    pub fn now(&self) -> f64 {
        self.share(self.at)
    }
    fn share(&self, at: f64) -> f64 {
        let [from, to] = self.stretch(None);
        tidy((at - from) / (to - from) * 100.0)
    }
    /// Whether scrolling cannot go on from here, or the timeline does not.
    pub fn is_at_end(&self) -> bool {
        let now = self.now();
        self.at <= 0.0 || self.at >= self.most || now == 0.0 || now == 100.0
    }
}
/// Places come from sizes that are not exact, and a hair before the end would
/// not be the end.
pub fn tidy(n: f64) -> f64 {
    (n * 1e9).round() / 1e9
}

/// All the timelines that go by scrolling.
#[derive(Default)]
struct Timelines {
    all: Vec<Obj>,
}
impl Part for Timelines {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, _: &mut Marker) {}
    fn swept(&mut self, m: &Marker) {
        self.all.retain(|&t| m.has_object(t));
    }
}

pub static TIMELINE: Interface = Interface {
    name: "AnimationTimeline",
    attrs: &[
        ro("currentTime", |vm, c| {
            let o = this(vm, c.this)?;
            let is_gone = is_gone(vm, c.this);
            let Some(now) = now(vm, o).filter(|_| !is_gone) else {
                return Ok(Value::NULL);
            };
            Ok(time(vm, now, is_scrolled(vm, o)))
        }),
        ro("duration", |vm, c| {
            let o = this(vm, c.this)?;
            match is_scrolled(vm, o) {
                true => Ok(time(vm, 100.0, true)),
                false => Ok(Value::NULL),
            }
        }),
    ],
    ..INTERFACE
};
static CLOCK: Interface = Interface {
    name: "DocumentTimeline",
    parent: Some(&TIMELINE),
    make: Some((0, |vm, c| {
        let v = c.arg(vm, 0);
        let from = match conv::member(vm, v, "originTime")? {
            Some(v) => conv::double(vm, v)?,
            None => 0.0,
        };
        construct(vm, c, &CLOCK, Timeline::new(Kind::Clock(from)))
    })),
    ..INTERFACE
};
static SCROLL: Interface = Interface {
    name: "ScrollTimeline",
    parent: Some(&TIMELINE),
    make: Some((0, |vm, c| {
        let v = c.arg(vm, 0);
        let axis = axis_of(vm, v)?;
        let of = match conv::member(vm, v, "source")? {
            Some(v) if v.is_nullish() => None,
            Some(v) => Some(conv::element(vm, v)?),
            None => {
                let doc = page(vm).doc();
                crate::geometry::scroller(vm, doc)
            }
        };
        let made = construct(vm, c, &SCROLL, Timeline::new(Kind::Scroll(of, axis)))?;
        hold(vm, made, of);
        Ok(made)
    })),
    attrs: &[
        ro("source", |vm, c| {
            let o = this(vm, c.this)?;
            let source = source(vm, o);
            Ok(source.map_or(Value::NULL, |n| crate::page::wrap(vm, n)))
        }),
        ro("axis", |vm, c| {
            let o = this(vm, c.this)?;
            let axis = match &data(vm, o).kind {
                Kind::Scroll(_, a) | Kind::View(_, a, _) => a.name(),
                _ => return illegal_this(vm),
            };
            Ok(vm.new_str(axis))
        }),
    ],
    ..INTERFACE
};
static VIEW: Interface = Interface {
    name: "ViewTimeline",
    parent: Some(&SCROLL),
    make: Some((1, |vm, c| {
        let v = c.arg(vm, 0);
        let of = conv::member(vm, v, "subject")?.unwrap_or(Value::NULL);
        let of = conv::element(vm, of)?;
        let axis = axis_of(vm, v)?;
        let insets = match conv::member(vm, v, "inset")? {
            Some(v) => insets_of(vm, v)?,
            None => ["auto".into(), "auto".into()],
        };
        let kind = Kind::View(of, axis, insets);
        let made = construct(vm, c, &VIEW, Timeline::new(kind))?;
        hold(vm, made, Some(of));
        Ok(made)
    })),
    attrs: &[
        ro("subject", |vm, c| {
            let o = this(vm, c.this)?;
            match &data(vm, o).kind {
                Kind::View(..) => Ok(data(vm, o).of),
                _ => illegal_this(vm),
            }
        }),
        ro("startOffset", |vm, c| offset(vm, c.this, 0)),
        ro("endOffset", |vm, c| offset(vm, c.this, 1)),
    ],
    ..INTERFACE
};
pub fn install(vm: &mut Vm) {
    for i in [&TIMELINE, &CLOCK, &SCROLL, &VIEW] {
        crate::idl::install(vm, i);
    }
}
fn offset(vm: &mut Vm, v: Value, which: usize) -> Res<Value> {
    let o = this(vm, v)?;
    if !matches!(data(vm, o).kind, Kind::View(..)) {
        return illegal_this(vm);
    }
    let at = sight(vm, o).map(|s| s.stretch(None)[which]);
    Ok(at.map_or(Value::NULL, |n| typed::pixels(vm, n)))
}
fn axis_of(vm: &mut Vm, v: Value) -> Res<Axis> {
    if !v.is_nullish() && !v.is_object() {
        return Err(vm.type_error("The options of a timeline are an object."));
    }
    let Some(v) = conv::member(vm, v, "axis")? else {
        return Ok(Axis::Block);
    };
    let t = vm.to_text(v)?.to_string();
    match Axis::read(&t) {
        Some(a) => Ok(a),
        None => Err(vm.type_error("This is no way that one scrolls.")),
    }
}
/// `inset`: a text as a style has it, or one or two lengths or `auto`.
fn insets_of(vm: &mut Vm, v: Value) -> Res<[Rc<str>; 2]> {
    let why = "This is not how far the edges are moved.";
    let text = match typed::said(vm, v) {
        Some(t) => t,
        None if v.is_object() => {
            let mut all = Vec::new();
            for v in conv::sequence(vm, v)? {
                match typed::said(vm, v) {
                    Some(t) => all.push(t),
                    None if v.is_string() => all.push(vm.to_text(v)?.to_string()),
                    None => return Err(vm.type_error(why)),
                }
            }
            all.join(" ")
        }
        None => vm.to_text(v)?.to_string(),
    };
    let p = props::id("view-timeline-inset");
    match decl::parse(props::Prop::Long(p), &text).as_deref() {
        Some([(_, v)]) if decl::commas(v.shown()).len() == 1 => {
            let [a, b] = pair(v.shown()).map(|t| fixed(&t));
            match a.zip(b) {
                Some((a, b)) => Ok([a, b]),
                None => Err(vm.type_error(why)),
            }
        }
        _ => Err(vm.type_error(why)),
    }
}
/// A length with percentages of a whole that hangs on no font and no window.
pub fn length_of(t: &str, whole: f64) -> Option<f64> {
    let env = Env {
        em: 0.0,
        rem: 0.0,
        lh: 0.0,
        rlh: 0.0,
        width: 0.0,
        height: 0.0,
        letters: Letters::default(),
        root_letters: Letters::default(),
        around: [0.0; 2],
        vertical: false,
    };
    share(t, &env, whole).filter(|n| n.is_finite())
}
/// A length with percentages as a script gives it, in pixels and hundredths. It
/// is about no element, so nothing says how large a letter or the window is.
fn fixed(t: &str) -> Option<Rc<str>> {
    let is_known = |u: &str| value::unit(u).is_none_or(|u| value::canonical(u.0).0 == "px");
    let toks = value::tokens(t);
    let hangs = |t: &Tok| matches!(&t.t, Token::Dimension(_, u) if !is_known(u));
    if toks.iter().any(hangs) {
        return None;
    }
    if matches!(&toks[..], [t] if matches!(t.t, Token::Percent(_) | Token::Ident(_))) {
        return Some(t.into());
    }
    let of = |whole: f64| length_of(t, whole);
    let (px, half, all) = (of(0.0)?, of(50.0)?, of(100.0)?);
    let part = all - px;
    let is_sum = (px + part / 2.0 - half).abs() < 1e-6;
    let (px_said, part_said) = (number(px), number(part));
    Some(match (px == 0.0, part == 0.0) {
        _ if !is_sum => t.into(),
        (_, true) if px != 0.0 || !t.contains('%') => format!("{px_said}px").into(),
        (true, _) => format!("{part_said}%").into(),
        _ => format!("calc({part_said}% + {px_said}px)").into(),
    })
}
/// One or two values as those of the start and of the end.
pub fn pair(t: &str) -> [Rc<str>; 2] {
    let mut parts = decl::words(t).into_iter();
    let first: Rc<str> = parts.next().map_or("auto".into(), Into::into);
    let second = parts.next().map_or(first.clone(), Into::into);
    [first, second]
}

impl Timeline {
    fn new(kind: Kind) -> Timeline {
        let (of, said) = (Value::NULL, None);
        let is_new = true;
        Timeline {
            kind,
            of,
            said,
            is_new,
            own: None,
        }
    }
}
/// Makes a new timeline known, with the element it is about.
fn hold(vm: &mut Vm, made: Value, of: Option<NodeId>) {
    vm.root(made);
    let of = of.map_or(Value::NULL, |n| crate::page::wrap(vm, n));
    if let Some(t) = vm.host_data_mut::<Timeline>(made) {
        t.of = of;
    }
    let p = page(vm);
    p.part::<Timelines>().all.extend(made.as_object());
    p.tasks.draw();
}
fn this(vm: &mut Vm, v: Value) -> Res<Obj> {
    match v.as_object().filter(|_| is_one(vm, v)) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}
/// Whether scripts are told of it.
pub fn is_known(vm: &Vm, v: Value) -> bool {
    let t = vm.host_data::<Timeline>(v);
    t.is_some_and(|t| t.kind != Kind::Nowhere)
}
pub fn is_one(vm: &Vm, v: Value) -> bool {
    vm.host_data::<Timeline>(v).is_some()
}
fn data(vm: &Vm, o: Obj) -> &Timeline {
    vm.host_data::<Timeline>(o.into()).expect("a timeline")
}
/// Whether it goes by scrolling, and times on it are told in hundredths.
pub fn is_scrolled(vm: &Vm, o: Obj) -> bool {
    !matches!(data(vm, o).kind, Kind::Clock(_))
}
/// A time as scripts are told it.
pub fn time(vm: &mut Vm, at: f64, is_share: bool) -> Value {
    match is_share {
        true => typed::percent(vm, at),
        false => Value::num(at),
    }
}

/// The timeline of the document.
pub fn clock(vm: &mut Vm) -> Value {
    new_object(vm, &CLOCK, Timeline::new(Kind::Clock(0.0))).into()
}
/// The timeline that a style speaks of. All that speak of the same one have the
/// same object.
pub fn of_style(vm: &mut Vm, kind: Kind, own: Option<Key>) -> Obj {
    for o in page(vm).part::<Timelines>().all.clone() {
        let t = data(vm, o);
        if t.kind == kind && t.own == own {
            return o;
        }
    }
    let (of, i) = match &kind {
        Kind::View(n, ..) => (Some(*n), &VIEW),
        Kind::Scroll(n, _) => (*n, &SCROLL),
        Kind::Clock(_) | Kind::Nowhere => (None, &CLOCK),
    };
    let mut data = Timeline::new(kind);
    data.own = own;
    let o = new_object(vm, i, data);
    hold(vm, o.into(), of);
    o
}
/// What it says now: milliseconds, or hundredths of the way.
pub fn now(vm: &mut Vm, o: Obj) -> Option<f64> {
    if let Kind::Clock(from) = data(vm, o).kind {
        return Some(moment(vm) - from);
    }
    sight(vm, o).map(|s| s.now())
}
/// Where scrolling is, as it was when somebody last looked.
pub fn sight(vm: &mut Vm, o: Obj) -> Option<Sight> {
    if let Some(s) = &data(vm, o).said {
        return s.clone();
    }
    crate::layout::refresh_for_script(vm);
    look(vm, o)
}
fn look(vm: &mut Vm, o: Obj) -> Option<Sight> {
    let kind = data(vm, o).kind.clone();
    let now = see(vm, &kind);
    if let Some(t) = vm.host_data_mut::<Timeline>(o.into()) {
        t.said = Some(now.clone());
    }
    now
}
fn see(vm: &mut Vm, kind: &Kind) -> Option<Sight> {
    match kind {
        Kind::Clock(_) | Kind::Nowhere | Kind::Scroll(None, _) => None,
        Kind::Scroll(Some(n), axis) => scrolled(vm, *n, *axis),
        Kind::View(n, axis, insets) => viewed(vm, *n, *axis, insets),
    }
}
/// Whether anything goes by scrolling.
pub fn is_any(p: &Page) -> bool {
    p.part_ref::<Timelines>().is_some_and(|t| !t.all.is_empty())
}
/// Looks at all of them, for a frame. With `new` only at those that no frame has
/// looked at. Tells which they were.
pub fn look_at_all(vm: &mut Vm, new: bool) -> Vec<Obj> {
    let mut all = page(vm).part::<Timelines>().all.clone();
    all.retain(|&o| !new || data(vm, o).is_new);
    for &o in &all {
        look(vm, o);
        if let Some(t) = vm.host_data_mut::<Timeline>(o.into()) {
            t.is_new = false;
        }
    }
    all
}

/// What is scrolled for a timeline, as scripts are told it.
fn source(vm: &mut Vm, o: Obj) -> Option<NodeId> {
    match data(vm, o).kind {
        Kind::Clock(_) | Kind::Nowhere => None,
        Kind::Scroll(n, _) => n,
        Kind::View(n, ..) => {
            crate::layout::refresh_for_script(vm);
            around(vm, n)
        }
    }
}
/// The element that stands for what scrolls around another one.
pub fn around(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    match scroll::pane_around(page(vm), n)? {
        Pane::Element(e) => Some(e),
        Pane::Window(doc) => crate::geometry::scroller(vm, doc),
    }
}
/// Whether an element is one that scrolls.
pub fn holds(vm: &mut Vm, n: NodeId) -> bool {
    scroll::room(page(vm), Pane::Element(n)).is_some()
}
/// How something goes along an axis: across or down, and whether it begins at
/// the far side.
fn way(vm: &mut Vm, pane: Pane, axis: Axis) -> Option<(usize, [bool; 2])> {
    let p = page(vm);
    let (vertical, back) = scroll::flows(p, pane)?;
    let i = match axis {
        Axis::X => 0,
        Axis::Y => 1,
        Axis::Block => usize::from(!vertical),
        Axis::Inline => usize::from(vertical),
    };
    Some((i, back))
}
/// Where a pane is along an axis and how far it goes, from where it begins.
fn along(vm: &mut Vm, pane: Pane, axis: Axis) -> Option<(usize, bool, f64, f64)> {
    let (i, _) = way(vm, pane, axis)?;
    let p = page(vm);
    let (low, high) = scroll::room(p, pane)?[i];
    let (x, y) = scroll::position(p, pane);
    let at = [x, y][i];
    let back = scroll::flows(p, pane)?.1[i];
    Some(match back {
        true => (i, true, -at, -low),
        false => (i, false, at, high),
    })
}
fn scrolled(vm: &mut Vm, n: NodeId, axis: Axis) -> Option<Sight> {
    let p = page(vm);
    if !p.dom.node(n).connected {
        return None;
    }
    let pane = scroll::pane_of(p, n)?;
    let (_, _, at, most) = along(vm, pane, axis)?;
    let view = None;
    (most > 0.0).then_some(Sight { at, most, view })
}
fn viewed(vm: &mut Vm, n: NodeId, axis: Axis, insets: &[Rc<str>; 2]) -> Option<Sight> {
    let p = page(vm);
    if !p.dom.node(n).connected {
        return None;
    }
    // What is in a drawing has its place there, and the drawing a box.
    let holder = scroll::boxed(p, n)?;
    let pane = scroll::pane_around(p, holder)?;
    let (i, back, at, most) = along(vm, pane, axis)?;
    let p = page(vm);
    let sticks = scroll::sticks(p, pane, holder);
    let port = scroll::room_of(p, pane)[i];
    let (mut from, mut size) = scroll::place_in(p, pane, holder)?[i];
    if holder != n {
        let around = crate::geometry::box_of(vm, holder)?;
        let own = crate::geometry::box_of(vm, n)?;
        (from, size) = match i {
            0 => (from + own.x - around.x, own.width),
            _ => (from + own.y - around.y, own.height),
        };
    }
    if back {
        from = port - from - size;
    }
    // Where it is not said how far the edges are moved, that is what the box
    // that scrolls keeps free.
    let sides = [["left", "right"], ["top", "bottom"]][i];
    let around = scroll::holder(page(vm), pane)?;
    let env = cascade::base(vm, (n, 0));
    let mut all = [0.0; 2];
    for (k, t) in insets.iter().enumerate() {
        all[k] = match &**t {
            "auto" => {
                let side = sides[if back { 1 - k } else { k }];
                scroll::length(vm, around, &format!("scroll-padding-{side}"), port)
            }
            t => share(t, &env.env, port).unwrap_or(0.0),
        };
    }
    let (near, far) = (all[0], port - all[1]);
    let to = from + size;
    let mut view = View {
        enter: [from - far, to - far],
        leave: [from - near, to - near],
    };
    if sticks {
        let p = page(vm);
        meet(&mut view, |s: f64| match back {
            true => -scroll::stuck_at(p, pane, holder, i, -s),
            false => scroll::stuck_at(p, pane, holder, i, s),
        });
    }
    let view = Some(view);
    let s = Sight { at, most, view };
    let [from, to] = s.stretch(None);
    (to > from).then_some(s)
}

/// Finds the same for an element that sticks, by itself or in something that
/// does. An edge of it may be at an edge of what is seen for a while: it has
/// come in at the first moment and goes out from the last.
fn meet(v: &mut View, mut shift: impl FnMut(f64) -> f64) {
    // No page is as large as this.
    let ends = [shift(-1e9), shift(1e9)];
    let mut find = |plain: f64, is_first: bool| {
        // How far the edges are apart only ever becomes less.
        let (mut low, mut high) = (plain + ends[0], plain + ends[1]);
        for _ in 0..60 {
            let mid = (low + high) / 2.0;
            let off = plain + shift(mid) - mid;
            let is_there = off.abs() < 1e-6;
            match is_there && is_first || off < -1e-6 {
                true => high = mid,
                false => low = mid,
            }
        }
        tidy((low + high) / 2.0)
    };
    v.enter = v.enter.map(|p| find(p, true));
    v.leave = v.leave.map(|p| find(p, false));
}

/// What a timeline says to an animation.
#[derive(Clone, Copy, Default, Debug)]
pub struct Line {
    pub now: Option<f64>,
    /// Whether it goes by scrolling.
    pub is_scrolled: bool,
    /// Whether scrolling is at one of its ends.
    pub is_at_end: bool,
    /// Where on it the animation begins and ends, if that is known.
    pub range: Option<[f64; 2]>,
}
/// What the timeline of an animation says now. `n` is what the animation moves,
/// whose font its lengths may go by.
pub fn line(vm: &mut Vm, timeline: Value, range: &[Edge; 2], n: Option<NodeId>) -> Line {
    let Some(o) = timeline.as_object().filter(|_| is_one(vm, timeline)) else {
        return Line::default();
    };
    if !is_scrolled(vm, o) {
        return Line {
            now: now(vm, o),
            ..Line::default()
        };
    }
    let none = Line {
        is_scrolled: true,
        ..Line::default()
    };
    let Some(s) = sight(vm, o) else { return none };
    Line {
        now: Some(s.now()),
        is_scrolled: true,
        is_at_end: s.is_at_end(),
        range: Some(range_on(vm, &s, range, n)),
    }
}
fn range_on(vm: &mut Vm, s: &Sight, range: &[Edge; 2], n: Option<NodeId>) -> [f64; 2] {
    let mut out = [0.0, 100.0];
    for (at, e) in out.iter_mut().zip(range) {
        if let Some(e) = e {
            *at = place_on(vm, s, e, n).map_or(*at, tidy);
        }
    }
    out
}
fn place_on(vm: &mut Vm, s: &Sight, e: &Place, n: Option<NodeId>) -> Option<f64> {
    let [from, to] = s.stretch(e.on);
    let far = match e.far.strip_suffix('%').and_then(|t| t.parse::<f64>().ok()) {
        Some(part) => part / 100.0 * (to - from),
        None => {
            let env = cascade::base(vm, (n?, 0));
            share(&e.far, &env.env, to - from)?
        }
    };
    Some(s.share(from + far))
}
/// Where a place that a keyframe names is between the start and the end of the
/// range an animation has, from 0 to 1. It may be beyond both, and is no number
/// where the two are the same.
pub fn place_between(
    vm: &mut Vm,
    timeline: Value,
    range: &[Edge; 2],
    at: &Place,
    n: Option<NodeId>,
) -> Option<f64> {
    let o = timeline.as_object().filter(|_| is_one(vm, timeline))?;
    let s = sight(vm, o).filter(|_| is_scrolled(vm, o))?;
    let [from, to] = range_on(vm, &s, range, n);
    let at = place_on(vm, &s, at, n)?;
    Some(match to != from {
        true => tidy((at - from) / (to - from)),
        false => f64::NAN,
    })
}
/// Whether nothing can be scrolled for it any more. This is known as soon as a
/// script asks, while where scrolling is stays as it was until the next frame.
pub fn is_gone(vm: &mut Vm, v: Value) -> bool {
    let Some(o) = v.as_object().filter(|_| is_one(vm, v)) else {
        return true;
    };
    if !is_scrolled(vm, o) {
        return false;
    }
    crate::layout::refresh_for_script(vm);
    let kind = data(vm, o).kind.clone();
    see(vm, &kind).is_none()
}

// ---- Ranges as scripts have them ----

/// `rangeStart` or `rangeEnd` as a script gives it.
pub fn edge_of(vm: &mut Vm, v: Value, is_end: bool) -> Res<Edge> {
    let why = "This is no place on the way of a timeline.";
    let text = match typed::said(vm, v) {
        Some(t) => t,
        None if v.is_object() => match named_place(vm, v)? {
            Some(t) => t,
            None => return Err(vm.type_error(why)),
        },
        None => vm.to_text(v)?.to_string(),
    };
    let p = props::id(match is_end {
        true => "animation-range-end",
        false => "animation-range-start",
    });
    match decl::parse(props::Prop::Long(p), &text).as_deref() {
        Some([(_, v)]) if decl::commas(v.shown()).len() == 1 => {
            let Some(p) = Place::read(v.shown(), is_end) else {
                return Ok(None);
            };
            match fixed(&p.far) {
                Some(far) => Ok(Some(Place { far, ..p })),
                None => Err(vm.type_error(why)),
            }
        }
        _ => Err(vm.type_error(why)),
    }
}
/// The text of a `TimelineRangeOffset`, `None` if it is none.
pub fn named_place(vm: &mut Vm, v: Value) -> Res<Option<String>> {
    let name = match conv::member(vm, v, "rangeName")? {
        Some(n) => {
            let name = vm.to_text(n)?.to_string();
            if Stretch::read(&name).is_none() {
                return Ok(None);
            }
            name
        }
        None => String::new(),
    };
    let far = match conv::member(vm, v, "offset")? {
        Some(o) => match typed::said(vm, o) {
            Some(t) => t,
            None => return Ok(None),
        },
        None => String::new(),
    };
    Ok(Some(format!("{name} {far}").trim().to_string()))
}
/// The same as scripts are told it.
pub fn edge_told(vm: &mut Vm, e: &Edge) -> Res<Value> {
    match e {
        None => Ok(vm.new_str("normal")),
        Some(p) => told(vm, p),
    }
}
pub fn told(vm: &mut Vm, p: &Place) -> Res<Value> {
    let far = typed::length(vm, &p.far)?;
    vm.root(far);
    let name = vm.new_str(p.name());
    vm.root(name);
    let all = [("rangeName", name), ("offset", far)];
    Ok(conv::dict(vm, &all).into())
}
