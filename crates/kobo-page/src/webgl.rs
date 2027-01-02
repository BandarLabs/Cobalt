//! `WebGL`: a canvas that the graphics processor draws on.
//!
//! The page keeps only what its scripts can ask for without a wait. All that is
//! to be drawn goes to the program around the page as a list of commands
//! ([`ops`]), which has somebody else draw it: many at a time, so that a call
//! of a script costs no more than writing down what it asks for.

mod information;
mod numbers;
pub mod ops;
#[cfg(test)]
mod tests;
mod textures;
mod things;
mod values;

use crate::conv;
use crate::idl::{illegal_this, need, new_object, op, ro, Interface, Method, INTERFACE};
use crate::page::{page, Part};
use crate::scene::pictures;
use crate::shell::shell;
use kobo_dom::NodeId;
use kobo_js::data::HostData;
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use kobo_paint::scene::Image;
use ops::{more as say, Reader, Simple, Words, OBJECTS, SIMPLE};
use std::any::Any;
use std::collections::HashMap;
use things::Thing;

pub const INVALID_ENUM: u32 = 0x500;
pub const INVALID_VALUE: u32 = 0x501;
pub const INVALID_OPERATION: u32 = 0x502;
/// Commands are sent when there are so many bytes of them.
const FULL: usize = 1 << 20;
/// Points of a canvas along one side.
const SIDE: u32 = 8192;

/// What the canvases of a page have in common.
#[derive(Default)]
struct Drawings {
    out: Words,
    /// The context that the last command was for.
    now: u32,
    count: u32,
    all: HashMap<NodeId, Drawn>,
    /// Whether nobody draws any more.
    is_over: bool,
}
struct Drawn {
    context: Obj,
    id: u32,
    /// Something was drawn since it was last shown.
    is_new: bool,
    /// Scripts have drawn on it since the scene was made.
    is_told: bool,
    seen: Option<Image>,
    /// The window shows it from where it was drawn.
    is_put: bool,
}
impl Part for Drawings {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.all.values().for_each(|d| m.object(d.context));
    }
    fn weigh(&self) -> usize {
        let of = |d: &Drawn| d.seen.as_ref().map_or(0, |i| i.rgba.len());
        self.all.values().map(of).sum::<usize>() + self.out.0.capacity()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        let (out, now) = (&mut self.out, &mut self.now);
        self.all.retain(|n, d| {
            if gone(*n) {
                out.op(say::USE).u(d.id).op(say::END);
                *now = d.id;
                return false;
            }
            true
        });
    }
}

/// How a script wants its canvas.
#[derive(Clone, Copy)]
struct How {
    alpha: bool,
    depth: bool,
    stencil: bool,
    smooth: bool,
    premultiplied: bool,
    keeps: bool,
}
/// What belongs to an array of vertices.
#[derive(Default, Clone)]
struct Vertices {
    elements: Option<Value>,
    buffers: HashMap<u32, Value>,
    /// Where in its buffer each attribute begins.
    places: HashMap<u32, u32>,
}
struct Context {
    id: u32,
    canvas: Value,
    node: NodeId,
    two: bool,
    how: How,
    size: [i32; 2],
    /// How many objects there are of each kind.
    counts: [u32; 10],
    /// What is bound to a place, by the number that asks for it. For textures
    /// the unit stands above it.
    bound: HashMap<u64, Value>,
    unit: u32,
    vertices: HashMap<u32, Vertices>,
    store: textures::Store,
    errors: Vec<u32>,
    more: HashMap<&'static str, Value>,
    is_lost: bool,
}
impl HostData for Context {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn weigh(&self) -> usize {
        1000
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.canvas);
        self.bound.values().for_each(|v| m.value(*v));
        self.more.values().for_each(|v| m.value(*v));
        for v in self.vertices.values() {
            v.elements.iter().for_each(|v| m.value(*v));
            v.buffers.values().for_each(|v| m.value(*v));
        }
    }
}
const VERTEX_ARRAY: u64 = 0x85B5;
const DRAW_BINDING: u64 = 0x8CA6;
const READ_BINDING: u64 = 0x8CAA;
const PROGRAM: u64 = 0x8B8D;

impl Context {
    fn fails(&mut self, why: u32) {
        if !self.errors.contains(&why) {
            self.errors.push(why);
        }
    }
    fn is_bound(&self, at: u64) -> Option<Value> {
        self.bound.get(&at).copied().filter(|v| v.is_object())
    }
    fn vertices(&mut self, id: u32) -> &mut Vertices {
        self.vertices.entry(id).or_default()
    }
}
fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut Context> {
    if vm.host_data::<Context>(c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut::<Context>(c.this).expect("just looked"))
}
fn fails(vm: &mut Vm, c: &Call, why: u32) -> Res<Value> {
    this(vm, c)?.fails(why);
    Ok(Value::UNDEFINED)
}

/// Where the next command of a context is written.
fn writes(vm: &mut Vm, id: u32) -> &mut Words {
    if page(vm).part::<Drawings>().out.0.len() > FULL {
        sends(vm, false);
    }
    let d = page(vm).part::<Drawings>();
    if d.now != id {
        d.now = id;
        d.out.op(say::USE).u(id);
    }
    &mut d.out
}
/// Has the commands done that were written down, and waits for an answer if one
/// of them was a question.
fn sends(vm: &mut Vm, asks: bool) -> Vec<u8> {
    let d = page(vm).part::<Drawings>();
    if d.is_over {
        d.out.0.clear();
        return Vec::new();
    }
    let out = std::mem::take(&mut d.out.0);
    let answer = shell(vm).draws(&out, asks);
    let d = page(vm).part::<Drawings>();
    let mut out = out;
    if out.capacity() <= FULL * 2 {
        out.clear();
        d.out.0 = out;
    }
    if answer.is_none() {
        d.is_over = true;
        loses(vm);
    }
    answer.unwrap_or_default()
}
/// Whoever drew for the page is gone, with all that it had.
fn loses(vm: &mut Vm) {
    let d = page(vm).part::<Drawings>();
    let all: Vec<Obj> = d.all.values().map(|d| d.context).collect();
    for o in all {
        if let Some(x) = vm.host_data_mut::<Context>(o.into()) {
            x.is_lost = true;
            x.errors = vec![0x9242];
            let canvas = x.canvas;
            tells(vm, canvas);
        }
    }
}
/// Sends an event about its context to a canvas, once the script is done.
fn tells(vm: &mut Vm, canvas: Value) {
    let run = |vm: &mut Vm, canvas: Value| {
        if let Some(t) = crate::event::Target::of(vm, canvas) {
            let how = crate::event::How {
                bubbles: false,
                cancelable: true,
                composed: false,
            };
            crate::event::fire(vm, t, "webglcontextlost", how)?;
        }
        Ok(())
    };
    crate::task::queue(vm, run, canvas);
}
/// Writes a question and waits for what is said to it.
fn asks(vm: &mut Vm, c: &Call, write: impl FnOnce(&mut Words)) -> Res<Vec<u8>> {
    let id = this(vm, c)?.id;
    write(writes(vm, id));
    Ok(sends(vm, true))
}
/// Something was drawn. If that is on the canvas, it is to be seen.
fn has_drawn(vm: &mut Vm, c: &Call) -> Res<()> {
    let x = this(vm, c)?;
    if x.is_bound(DRAW_BINDING).is_some() {
        return Ok(());
    }
    let node = x.node;
    if let Some(d) = page(vm).part::<Drawings>().all.get_mut(&node) {
        d.is_new = true;
        if !std::mem::replace(&mut d.is_told, true) {
            pictures::renewed(vm);
        }
    }
    Ok(())
}

/// The context of a canvas, which is the same one each time. Null where nobody
/// can draw, and for a canvas that is drawn on in another way.
pub fn context(vm: &mut Vm, canvas: Value, node: NodeId, two: bool, options: Value) -> Res<Value> {
    let o = canvas.as_object().expect("an element");
    let slot = page(vm).slots.context;
    if let Some(v) = vm.own_data(o, slot) {
        let fits = vm.host_data::<Context>(v).is_some_and(|x| x.two == two);
        return Ok(if fits { v } else { Value::NULL });
    }
    if page(vm).part::<Drawings>().is_over || !shell(vm).draws_for_pages() {
        return Ok(Value::NULL);
    }
    let mut says = |name: &str, usual: bool| match options.is_object() {
        true => conv::member_bool(vm, options, name, usual),
        false => Ok(usual),
    };
    let how = How {
        alpha: says("alpha", true)?,
        depth: says("depth", true)?,
        stencil: says("stencil", false)?,
        smooth: says("antialias", true)?,
        premultiplied: says("premultipliedAlpha", true)?,
        keeps: says("preserveDrawingBuffer", false)?,
    };
    let size = crate::canvas::pixels::size(page(vm), node).map(|n| n.clamp(1, SIDE) as i32);
    let d = page(vm).part::<Drawings>();
    d.count += 1;
    let id = d.count;
    let bits = i32::from(how.depth || how.stencil) | i32::from(how.keeps) << 1;
    let w = writes(vm, id).op(say::BEGIN);
    w.i(size[0])
        .i(size[1])
        .i(how.alpha.into())
        .i(how.smooth.into());
    w.i(bits).i(two.into());
    let answer = sends(vm, true);
    if Reader(&answer).u() != 1 {
        return Ok(Value::NULL);
    }
    let data = Context {
        id,
        canvas,
        node,
        two,
        how,
        size,
        counts: [0; 10],
        bound: HashMap::new(),
        unit: 0,
        vertices: HashMap::new(),
        store: textures::Store::default(),
        errors: Vec::new(),
        more: HashMap::new(),
        is_lost: false,
    };
    let x = new_object(vm, if two { &TWO } else { &ONE }, data);
    vm.put_new(o, slot, x.into(), attr::HIDDEN);
    let drawn = Drawn {
        context: x,
        id,
        is_new: false,
        is_told: false,
        seen: None,
        is_put: false,
    };
    page(vm).part::<Drawings>().all.insert(node, drawn);
    Ok(x.into())
}
/// Whether this is a context of ours.
pub fn is_context(vm: &mut Vm, v: Value) -> bool {
    vm.host_data::<Context>(v).is_some()
}
/// Whether a canvas is drawn on in this way.
pub fn is_here(vm: &mut Vm, n: NodeId) -> bool {
    page(vm).part::<Drawings>().all.contains_key(&n)
}
/// `width` or `height` was set. False if this is no canvas of ours.
pub fn resized(vm: &mut Vm, n: NodeId) -> bool {
    let Some(d) = page(vm).part::<Drawings>().all.get_mut(&n) else {
        return false;
    };
    (d.seen, d.is_new, d.is_put) = (None, true, false);
    let (id, context) = (d.id, d.context);
    let size = crate::canvas::pixels::size(page(vm), n).map(|n| n.clamp(1, SIDE) as i32);
    if let Some(x) = vm.host_data_mut::<Context>(context.into()) {
        x.size = size;
    }
    writes(vm, id).op(say::SIZE).i(size[0]).i(size[1]);
    pictures::renewed(vm);
    true
}
/// What is on a canvas now. The picture that is shown is the last one that is
/// asked for: it is clear afterwards, unless its script wanted to keep it.
fn picture(vm: &mut Vm, n: NodeId, is_shown: bool) -> Option<Image> {
    let d = page(vm).part::<Drawings>().all.get_mut(&n)?;
    if is_shown {
        d.is_told = false;
    }
    // It has not been here if the window has it.
    let is_last = !d.is_new && d.is_put;
    if !d.is_new && (d.seen.is_some() || !is_last) {
        return d.seen.clone();
    }
    if !is_last && is_shown {
        (d.is_new, d.is_put) = (false, false);
    }
    let (id, context) = (d.id, d.context);
    let how = if is_last { 2 } else { is_shown.into() };
    writes(vm, id).op(say::PICTURE).u(how);
    let answer = sends(vm, true);
    let mut r = Reader(&answer);
    let size = [r.u(), r.u()];
    let mut rgba = r.bytes().to_vec();
    if rgba.is_empty() || rgba.len() != size[0] as usize * size[1] as usize * 4 {
        return None;
    }
    let how = vm.host_data::<Context>(context.into())?.how;
    if !how.alpha {
        rgba.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    } else if how.premultiplied {
        for p in rgba.chunks_exact_mut(4).filter(|p| p[3] != 255) {
            let a = u32::from(p[3]).max(1);
            for part in &mut p[..3] {
                *part = ((u32::from(*part) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let image = Image {
        size,
        rgba: rgba.into(),
    };
    let d = page(vm).part::<Drawings>().all.get_mut(&n)?;
    d.seen = Some(image.clone());
    Some(image)
}
/// Has the window show a canvas from where it was drawn, so that none of its
/// points have to come here, and says whether it covers all that is behind it.
/// `None` if it has to be painted with the page. `is_free` is for a place where
/// what is behind it can be seen through it.
pub fn puts(vm: &mut Vm, n: NodeId, is_free: bool) -> Option<bool> {
    /// More than this are not seen at once.
    const MOST: usize = 16;
    if !shell(vm).shows_drawings() {
        return None;
    }
    let all = &page(vm).part::<Drawings>().all;
    let is_few = all.len() <= MOST;
    let d = all.get(&n).filter(|_| is_few)?;
    let (id, context) = (d.id, d.context);
    let x = vm.host_data::<Context>(context.into())?;
    let is_whole = !x.how.alpha;
    if x.is_lost || !(is_whole || is_free && x.how.premultiplied) {
        return None;
    }
    let d = page(vm).part::<Drawings>().all.get_mut(&n)?;
    d.is_told = false;
    if !d.is_new && d.is_put {
        return Some(is_whole);
    }
    writes(vm, id).op(say::SURFACE).u(1);
    let answer = sends(vm, true);
    let mut r = Reader(&answer);
    let (size, surface) = ([r.u(), r.u()], r.u());
    if surface == 0 {
        return None;
    }
    if let Some(d) = page(vm).part::<Drawings>().all.get_mut(&n) {
        (d.is_new, d.is_put, d.seen) = (false, true, None);
    }
    shell(vm).shows_drawing(n.raw(), surface, size, is_whole);
    Some(is_whole)
}
/// Puts what is drawn into the holes that were left for the window, for a
/// picture of the page that has no window behind it.
pub fn fill_holes(vm: &mut Vm, scene: &mut kobo_paint::Scene) {
    use kobo_paint::scene::{Brush, Item};
    for i in &mut scene.items {
        let Item::Fill {
            shape,
            brush: Brush::Film(n, _),
        } = *i
        else {
            continue;
        };
        if let Some(image) = NodeId::from_raw(n).and_then(|n| read(vm, n)) {
            *i = Item::Image {
                image,
                to: shape.rect,
                shown: shape,
                repeats: [false; 2],
                pixelated: false,
            };
        }
    }
}
pub fn shown(vm: &mut Vm, n: NodeId) -> Option<Image> {
    picture(vm, n, true)
}
pub fn read(vm: &mut Vm, n: NodeId) -> Option<Image> {
    picture(vm, n, false)
}

// ---- Commands that are one call ----

/// What an object is called by whoever draws. `None` for one that is not of
/// this context, or gone.
fn known(vm: &mut Vm, id: u32, kind: usize, v: Value) -> Res<Option<u32>> {
    if v.is_nullish() {
        return Ok(Some(0));
    }
    match vm.host_data::<Thing>(v) {
        Some(t) if t.kind == kind => Ok((t.context == id && !t.is_gone).then_some(t.id)),
        _ => Err(vm.type_error("The argument is an object of another kind")),
    }
}
fn simple(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (what, _, needs, _) = SIMPLE[c.data as usize];
    need(vm, c, needs.len())?;
    let id = this(vm, c)?.id;
    let mut all = [0u32; 10];
    for (n, kind) in needs.chars().enumerate() {
        let v = c.arg(vm, n);
        all[n] = match kind {
            'u' | 'i' => vm.to_int32(v)? as u32,
            'f' => (vm.to_number(v)? as f32).to_bits(),
            'L' => {
                if v.is_nullish() {
                    return Ok(Value::UNDEFINED);
                }
                match things::place(vm, v)? {
                    Some(at) => at as u32,
                    None => return fails(vm, c, INVALID_OPERATION),
                }
            }
            _ => {
                let kind = OBJECTS.find(kind).unwrap_or(0);
                match known(vm, id, kind, v)? {
                    Some(n) => n,
                    None => return fails(vm, c, INVALID_OPERATION),
                }
            }
        };
    }
    if !notes(vm, c, what, &all)? {
        return Ok(Value::UNDEFINED);
    }
    let w = writes(vm, id).op(what as u16);
    for n in &all[..needs.len()] {
        w.u(*n);
    }
    use Simple::*;
    if matches!(
        what,
        Clear
            | DrawArrays
            | DrawElements
            | DrawArraysInstanced
            | DrawElementsInstanced
            | DrawRangeElements
            | BlitFramebuffer
            | ClearBufferfi
    ) {
        has_drawn(vm, c)?;
    }
    Ok(Value::UNDEFINED)
}
/// Remembers what scripts may ask for later. False if nothing is to be done.
fn notes(vm: &mut Vm, c: &Call, what: Simple, all: &[u32; 10]) -> Res<bool> {
    use Simple::*;
    let last = |n: usize| c.arg(vm, n);
    let (one, two) = (last(1), last(2));
    let first = last(0);
    match what {
        ActiveTexture => {
            let n = all[0].wrapping_sub(0x84C0);
            if n < 128 {
                this(vm, c)?.unit = n;
            }
        }
        BindBuffer => {
            let x = this(vm, c)?;
            if all[0] == 0x8893 {
                let id = x.is_bound(VERTEX_ARRAY);
                let id = id
                    .and_then(|v| vm.host_data::<Thing>(v))
                    .map_or(0, |t| t.id);
                this(vm, c)?.vertices(id).elements = Some(one);
            } else {
                x.bound.insert(values::binding(all[0]).into(), one);
            }
        }
        BindBufferBase | BindBufferRange => {
            let x = this(vm, c)?;
            let at = u64::from(values::binding(all[0]));
            x.bound.insert(at, two);
            x.bound.insert(at | u64::from(all[1] + 1) << 32, two);
        }
        BindTexture => {
            let x = this(vm, c)?;
            let at = u64::from(values::binding(all[0])) | u64::from(x.unit + 1) << 32;
            x.bound.insert(at, one);
        }
        BindFramebuffer => {
            let x = this(vm, c)?;
            if all[0] != 0x8CA8 {
                x.bound.insert(DRAW_BINDING, one);
            }
            if all[0] != 0x8CA9 {
                x.bound.insert(READ_BINDING, one);
            }
        }
        BindRenderbuffer => _ = this(vm, c)?.bound.insert(0x8CA7, one),
        BindVertexArray => _ = this(vm, c)?.bound.insert(VERTEX_ARRAY, first),
        BindTransformFeedback => _ = this(vm, c)?.bound.insert(0x8E25, one),
        BindSampler => {
            let at = 0x8919 | u64::from(all[0].min(1000) + 1) << 32;
            this(vm, c)?.bound.insert(at, one);
        }
        BeginQuery => _ = this(vm, c)?.bound.insert(u64::from(all[0]) | 1 << 48, one),
        EndQuery => _ = this(vm, c)?.bound.remove(&(u64::from(all[0]) | 1 << 48)),
        UseProgram => _ = this(vm, c)?.bound.insert(PROGRAM, first),
        AttribPointer | AttribIPointer => {
            let x = this(vm, c)?;
            let Some(buffer) = x.is_bound(0x8894) else {
                let from = all[if what == AttribPointer { 5 } else { 4 }];
                // Without a buffer it stands for none, which is allowed.
                if from != 0 {
                    x.fails(INVALID_OPERATION);
                }
                return Ok(false);
            };
            let id = x.is_bound(VERTEX_ARRAY);
            let id = id
                .and_then(|v| vm.host_data::<Thing>(v))
                .map_or(0, |t| t.id);
            let v = this(vm, c)?.vertices(id);
            v.buffers.insert(all[0], buffer);
            let from = all[if what == AttribPointer { 5 } else { 4 }];
            v.places.insert(all[0], from);
        }
        FramebufferTexture | FramebufferRenderbuffer | FramebufferLayer => {
            let of = if all[0] == 0x8CA8 {
                READ_BINDING
            } else {
                DRAW_BINDING
            };
            let f = this(vm, c)?.is_bound(of);
            let f = f.and_then(|v| vm.host_data::<Thing>(v)).map_or(0, |t| t.id);
            let v = c.arg(vm, if what == FramebufferLayer { 2 } else { 3 });
            let at = values::attachment(f, all[1]);
            this(vm, c)?.bound.insert(at, v);
        }
        AttachShader => things::attached(vm, first, one, true),
        DetachShader => things::attached(vm, first, one, false),
        LinkProgram => things::linked(vm, first),
        _ => {}
    }
    Ok(true)
}

// ---- The context ----

static ATTRS: &[crate::idl::Attr] = &[
    ro("canvas", |vm, c| Ok(this(vm, c)?.canvas)),
    ro("drawingBufferWidth", |vm, c| {
        Ok(Value::int(this(vm, c)?.size[0]))
    }),
    ro("drawingBufferHeight", |vm, c| {
        Ok(Value::int(this(vm, c)?.size[1]))
    }),
    crate::idl::rw("drawingBufferColorSpace", color, |_, _| {
        Ok(Value::UNDEFINED)
    }),
    crate::idl::rw("unpackColorSpace", color, |_, _| Ok(Value::UNDEFINED)),
];
fn color(vm: &mut Vm, _: &Call) -> Res<Value> {
    Ok(vm.new_str("srgb"))
}
fn fill(vm: &mut Vm, proto: Obj, two: bool) {
    let all: Vec<Method> = { SIMPLE.iter().enumerate() }
        .filter(|(_, s)| two || !s.3)
        .map(|(n, s)| op(s.1, s.2.len() as u8, simple).with(n as u32))
        .collect();
    crate::idl::members(vm, proto, &[], &all);
    for list in [things::ONE, textures::ONE, values::ONE, information::ONE] {
        crate::idl::members(vm, proto, &[], list);
    }
    if two {
        for list in [things::TWO, textures::TWO, values::TWO, information::TWO] {
            crate::idl::members(vm, proto, &[], list);
        }
        for &(name, n) in numbers::TWO {
            vm.def_value(proto, name, Value::from_u32(n), attr::E);
        }
    }
}
pub static ONE: Interface = Interface {
    name: "WebGLRenderingContext",
    attrs: ATTRS,
    consts: numbers::ONE,
    later: Some(|vm, _, proto| fill(vm, proto, false)),
    ..INTERFACE
};
pub static TWO: Interface = Interface {
    name: "WebGL2RenderingContext",
    attrs: ATTRS,
    consts: numbers::ONE,
    setup: Some(|vm, _, _, ctor| {
        for &(name, n) in numbers::TWO {
            vm.def_value(ctor, name, Value::from_u32(n), attr::E);
        }
    }),
    later: Some(|vm, _, proto| fill(vm, proto, true)),
    ..INTERFACE
};

/// They are there whether anybody draws or not, which only a canvas can say.
pub fn install(vm: &mut Vm) {
    for i in [&ONE, &TWO].into_iter().chain(things::ALL.iter().copied()) {
        crate::idl::install(vm, i);
    }
    for i in information::ALL.iter().copied() {
        crate::idl::install(vm, i);
    }
}
