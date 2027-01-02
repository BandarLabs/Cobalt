//! The objects of WebGL: buffers, textures, shaders, programs and so on.

use super::ops::{more as say, Reader, OBJECTS};
use super::{asks, fails, known, this, writes, INVALID_OPERATION, INVALID_VALUE, PROGRAM};
use crate::idl::{new_object, op, Interface, Method, INTERFACE};
use kobo_js::data::{ElemKind, HostData};
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

/// One of them. Whoever draws has the thing itself.
pub struct Thing {
    /// Its place in [`OBJECTS`].
    pub kind: usize,
    pub id: u32,
    pub context: u32,
    pub is_gone: bool,
    /// For a shader its type, for a texture and others what it was bound to.
    pub what: u32,
    pub source: String,
    pub parts: Vec<Value>,
    pub info: Option<Rc<Info>>,
}
impl HostData for Thing {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.parts.iter().for_each(|v| m.value(*v));
    }
}
/// Where a uniform is. Those of a program that was linked anew are others.
struct Place {
    at: i32,
    ty: u32,
    program: Value,
    info: Rc<Info>,
}
impl HostData for Place {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.program);
    }
}

macro_rules! names {
    ($($name:ident $js:literal,)*) => {
        $(static $name: Interface = Interface { name: $js, ..INTERFACE };)*
        pub static ALL: &[&Interface] = &[$(&$name),*];
    };
}
names! {
    BUFFER "WebGLBuffer",
    TEXTURE "WebGLTexture",
    FRAMEBUFFER "WebGLFramebuffer",
    RENDERBUFFER "WebGLRenderbuffer",
    PROGRAM_OBJECT "WebGLProgram",
    SHADER "WebGLShader",
    VERTICES "WebGLVertexArrayObject",
    QUERY "WebGLQuery",
    SAMPLER "WebGLSampler",
    FEEDBACK "WebGLTransformFeedback",
    PLACE "WebGLUniformLocation",
    SYNC "WebGLSync",
}
/// Without a thread that waits for the graphics processor there is nothing to
/// find out about it but that it is done.
struct Sync {
    is_gone: bool,
}
crate::idl::plain_data!(Sync);

/// What is in a program that was linked.
#[derive(Default)]
pub struct Info {
    pub is_linked: bool,
    pub is_valid: bool,
    pub log: String,
    pub attributes: Vec<(String, i32, u32, i32)>,
    pub uniforms: Vec<Uniform>,
    pub blocks: Vec<Block>,
    pub varyings: Vec<(String, i32, u32)>,
    places: HashMap<String, (i32, u32)>,
}
pub struct Uniform {
    pub name: String,
    pub size: i32,
    pub ty: u32,
    /// Its block, its place in it, how far apart the parts of an array and of a
    /// matrix are, and whether that is by rows.
    pub inside: [i32; 5],
}
pub struct Block {
    pub name: String,
    pub size: i32,
    pub vertex: bool,
    pub fragment: bool,
    pub inside: Vec<i32>,
}
impl Info {
    fn read(answer: &[u8]) -> Info {
        let mut r = Reader(answer);
        let mut i = Info {
            is_linked: r.i() != 0,
            is_valid: r.i() != 0,
            log: r.text(),
            ..Info::default()
        };
        for _ in 0..r.u().min(10_000) {
            i.attributes.push((r.text(), r.i(), r.u(), r.i()));
        }
        for _ in 0..r.u().min(100_000) {
            let u = Uniform {
                name: r.text(),
                size: r.i(),
                ty: r.u(),
                inside: [r.i(), r.i(), r.i(), r.i(), r.i()],
            };
            let first = r.i();
            let base = u.name.strip_suffix("[0]").map(str::to_owned);
            if first >= 0 {
                i.places.insert(u.name.clone(), (first, u.ty));
                if let Some(b) = &base {
                    i.places.insert(b.clone(), (first, u.ty));
                }
            }
            for n in 0..r.i().clamp(0, 100_000) {
                let (at, b) = (r.i(), base.as_deref().unwrap_or(&u.name));
                if at >= 0 {
                    i.places.insert(format!("{b}[{}]", n + 1), (at, u.ty));
                }
            }
            i.uniforms.push(u);
        }
        for _ in 0..r.u().min(10_000) {
            let mut b = Block {
                name: r.text(),
                size: r.i(),
                vertex: r.i() != 0,
                fragment: r.i() != 0,
                inside: Vec::new(),
            };
            b.inside = (0..r.i().clamp(0, 65_536)).map(|_| r.i()).collect();
            i.blocks.push(b);
        }
        for _ in 0..r.u().min(10_000) {
            i.varyings.push((r.text(), r.i(), r.u()));
        }
        i
    }
}

/// The number of a uniform for the program that is used. `None` if it is of
/// another one.
pub fn place(vm: &mut Vm, v: Value) -> Res<Option<i32>> {
    let Some(p) = vm.host_data::<Place>(v) else {
        return Err(vm.type_error("The argument is no WebGLUniformLocation"));
    };
    let (at, program) = (p.at, p.program);
    let is_same = |t: &Thing| t.info.as_ref().is_some_and(|i| Rc::ptr_eq(i, &p.info));
    let is_same = vm.host_data::<Thing>(program).is_some_and(is_same);
    Ok(is_same.then_some(at))
}
pub fn attached(vm: &mut Vm, program: Value, shader: Value, is: bool) {
    if let Some(t) = vm.host_data_mut::<Thing>(program) {
        t.parts.retain(|p| *p != shader);
        if is {
            t.parts.push(shader);
        }
    }
}
pub fn linked(vm: &mut Vm, program: Value) {
    if let Some(t) = vm.host_data_mut::<Thing>(program) {
        t.info = None;
    }
}
/// What is in the program given as an argument, asked for once.
pub fn info(vm: &mut Vm, c: &Call, n: usize) -> Res<Option<Rc<Info>>> {
    let v = c.arg(vm, n);
    let id = this(vm, c)?.id;
    let known = if v.is_nullish() {
        return Err(vm.type_error("The argument is no WebGLProgram"));
    } else {
        known(vm, id, 4, v)?
    };
    let Some(p) = known else {
        fails(vm, c, INVALID_OPERATION)?;
        return Ok(None);
    };
    if let Some(i) = vm.host_data::<Thing>(v).and_then(|t| t.info.clone()) {
        return Ok(Some(i));
    }
    let answer = asks(vm, c, |w| _ = w.op(say::PROGRAM).u(p))?;
    let i = Rc::new(Info::read(&answer));
    if let Some(t) = vm.host_data_mut::<Thing>(v) {
        t.info = Some(i.clone());
    }
    Ok(Some(i))
}

pub(super) fn create(vm: &mut Vm, c: &Call) -> Res<Value> {
    let kind = c.data as usize;
    let mut what = 0;
    if OBJECTS.as_bytes()[kind] == b'S' {
        let v = c.arg(vm, 0);
        what = vm.to_int32(v)? as u32;
        if ![0x8B30, 0x8B31].contains(&what) {
            fails(vm, c, super::INVALID_ENUM)?;
            return Ok(Value::NULL);
        }
    }
    let x = this(vm, c)?;
    if x.is_lost {
        return Ok(Value::NULL);
    }
    x.counts[kind] += 1;
    let (id, context) = (x.counts[kind], x.id);
    writes(vm, context)
        .op(say::CREATE)
        .u(kind as u32)
        .u(id)
        .u(what);
    let t = Thing {
        kind,
        id,
        context,
        is_gone: false,
        what,
        source: String::new(),
        parts: Vec::new(),
        info: None,
    };
    Ok(new_object(vm, ALL[kind], t).into())
}
pub(super) fn delete(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (kind, v) = (c.data as usize, c.arg(vm, 0));
    let context = this(vm, c)?.id;
    let Some(id) = known(vm, context, kind, v)?.filter(|n| *n > 0) else {
        return Ok(Value::UNDEFINED);
    };
    if let Some(t) = vm.host_data_mut::<Thing>(v) {
        t.is_gone = true;
    }
    // It is bound nowhere any more, except for a program that is used.
    let x = this(vm, c)?;
    x.bound.retain(|at, b| *b != v || *at == PROGRAM);
    for vertices in x.vertices.values_mut() {
        vertices.elements = vertices.elements.filter(|e| *e != v);
    }
    writes(vm, context).op(say::DELETE).u(kind as u32).u(id);
    Ok(Value::UNDEFINED)
}
pub(super) fn is(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let context = this(vm, c)?.id;
    let is = vm.host_data::<Thing>(v);
    let is = is.is_some_and(|t| t.kind == c.data as usize && t.context == context && !t.is_gone);
    Ok(is.into())
}

fn thing(vm: &mut Vm, c: &Call, n: usize, kind: usize) -> Res<Option<u32>> {
    let v = c.arg(vm, n);
    if v.is_nullish() {
        return Err(vm.type_error("The argument is no object of WebGL"));
    }
    let id = this(vm, c)?.id;
    let known = known(vm, id, kind, v)?;
    if known.is_none() {
        fails(vm, c, INVALID_VALUE)?;
    }
    Ok(known)
}
const P: usize = 4;
const S: usize = 5;

const fn made(name: &'static str, kind: u32) -> Method {
    op(name, 0, create).with(kind)
}
const fn gone(name: &'static str, kind: u32) -> Method {
    op(name, 1, delete).with(kind)
}
const fn asked(name: &'static str, kind: u32) -> Method {
    op(name, 1, is).with(kind)
}
pub static ONE: &[Method] = &[
    made("createBuffer", 0),
    made("createTexture", 1),
    made("createFramebuffer", 2),
    made("createRenderbuffer", 3),
    made("createProgram", 4),
    op("createShader", 1, create).with(5),
    gone("deleteBuffer", 0),
    gone("deleteTexture", 1),
    gone("deleteFramebuffer", 2),
    gone("deleteRenderbuffer", 3),
    gone("deleteProgram", 4),
    gone("deleteShader", 5),
    asked("isBuffer", 0),
    asked("isTexture", 1),
    asked("isFramebuffer", 2),
    asked("isRenderbuffer", 3),
    asked("isProgram", 4),
    asked("isShader", 5),
    op("shaderSource", 2, |vm, c| {
        let Some(s) = thing(vm, c, 0, S)? else {
            return Ok(Value::UNDEFINED);
        };
        let (v, text) = (c.arg(vm, 0), c.arg(vm, 1));
        let text = vm.to_text(text)?.to_string();
        let id = this(vm, c)?.id;
        writes(vm, id).op(say::SOURCE).u(s).bytes(text.as_bytes());
        if let Some(t) = vm.host_data_mut::<Thing>(v) {
            t.source = text;
        }
        Ok(Value::UNDEFINED)
    }),
    op("getShaderSource", 1, |vm, c| {
        let v = c.arg(vm, 0);
        let s = vm.host_data::<Thing>(v).map(|t| t.source.clone());
        Ok(s.map_or(Value::NULL, |s| vm.new_str(&s)))
    }),
    op("getShaderParameter", 2, |vm, c| {
        let Some(s) = thing(vm, c, 0, S)? else {
            return Ok(Value::NULL);
        };
        let (v, what) = (c.arg(vm, 0), c.arg(vm, 1));
        Ok(match vm.to_int32(what)? {
            0x8B4F => Value::from_u32(vm.host_data::<Thing>(v).map_or(0, |t| t.what)),
            0x8B80 => Value::FALSE,
            0x91B1 => Value::TRUE,
            0x8B81 => {
                let answer = asks(vm, c, |w| _ = w.op(say::SHADER).u(s))?;
                // A page that draws no more is told so elsewhere, and would
                // only complain of its shaders here.
                (answer.is_empty() || Reader(&answer).i() != 0).into()
            }
            _ => {
                fails(vm, c, super::INVALID_ENUM)?;
                Value::NULL
            }
        })
    }),
    op("getShaderInfoLog", 1, |vm, c| {
        let Some(s) = thing(vm, c, 0, S)? else {
            return Ok(Value::NULL);
        };
        let answer = asks(vm, c, |w| _ = w.op(say::SHADER).u(s))?;
        let mut r = Reader(&answer);
        r.i();
        Ok(vm.new_str(&r.text()))
    }),
    op("getAttachedShaders", 1, |vm, c| {
        if thing(vm, c, 0, P)?.is_none() {
            return Ok(Value::NULL);
        }
        let v = c.arg(vm, 0);
        let all = vm.host_data::<Thing>(v).map(|t| t.parts.clone());
        Ok(vm.new_array(all.unwrap_or_default()).into())
    }),
    op("bindAttribLocation", 3, |vm, c| {
        let Some(p) = thing(vm, c, 0, P)? else {
            return Ok(Value::UNDEFINED);
        };
        let (n, name) = (c.arg(vm, 1), c.arg(vm, 2));
        let n = vm.to_int32(n)? as u32;
        let name = vm.to_text(name)?.to_string();
        let id = this(vm, c)?.id;
        let w = writes(vm, id).op(say::BIND_ATTRIB);
        w.u(p).u(n).bytes(name.as_bytes());
        Ok(Value::UNDEFINED)
    }),
    op("getProgramParameter", 2, |vm, c| {
        let what = c.arg(vm, 1);
        let what = vm.to_int32(what)?;
        let v = c.arg(vm, 0);
        let parts = vm.host_data::<Thing>(v).map_or(0, |t| t.parts.len());
        // Asked for only where that is not known, so that programs that are
        // made at the same time do not wait for each other.
        if what == 0x91B1 {
            return Ok(Value::TRUE);
        }
        let Some(i) = info(vm, c, 0)? else {
            return Ok(Value::NULL);
        };
        Ok(match what {
            0x8B80 => Value::FALSE,
            0x8B82 => i.is_linked.into(),
            0x8B83 => i.is_valid.into(),
            0x8B85 => Value::from_usize(parts),
            0x8B86 => Value::from_usize(i.uniforms.len()),
            0x8B89 => Value::from_usize(i.attributes.len()),
            0x8A36 => Value::from_usize(i.blocks.len()),
            0x8C83 => Value::from_usize(i.varyings.len()),
            _ => {
                fails(vm, c, super::INVALID_ENUM)?;
                Value::NULL
            }
        })
    }),
    op("getProgramInfoLog", 1, |vm, c| {
        let i = info(vm, c, 0)?;
        Ok(i.map_or(Value::NULL, |i| vm.new_str(&i.log)))
    }),
    op("getAttribLocation", 2, |vm, c| {
        let name = c.arg(vm, 1);
        let name = vm.to_text(name)?.to_string();
        let i = info(vm, c, 0)?;
        let at = i.and_then(|i| i.attributes.iter().find(|a| a.0 == name).map(|a| a.3));
        Ok(Value::int(at.unwrap_or(-1)))
    }),
    op("getUniformLocation", 2, |vm, c| {
        let name = c.arg(vm, 1);
        let name = vm.to_text(name)?.to_string();
        let Some(i) = info(vm, c, 0)? else {
            return Ok(Value::NULL);
        };
        let Some(&(at, ty)) = i.places.get(&name) else {
            return Ok(Value::NULL);
        };
        let p = Place {
            at,
            ty,
            program: c.arg(vm, 0),
            info: i,
        };
        Ok(new_object(vm, &PLACE, p).into())
    }),
    op("getUniform", 2, |vm, c| {
        let (Some(p), v) = (thing(vm, c, 0, P)?, c.arg(vm, 1)) else {
            return Ok(Value::NULL);
        };
        let Some(at) = place(vm, v)? else {
            fails(vm, c, INVALID_OPERATION)?;
            return Ok(Value::NULL);
        };
        let ty = vm.host_data::<Place>(v).map_or(0, |p| p.ty);
        let (kind, n) = match ty {
            0x1406 => (0, 1),
            0x8B50..=0x8B52 => (0, ty - 0x8B50 + 2),
            0x8B5A => (0, 4),
            0x8B5B => (0, 9),
            0x8B5C => (0, 16),
            0x8B65 | 0x8B67 => (0, 6),
            0x8B66 | 0x8B69 => (0, 8),
            0x8B68 | 0x8B6A => (0, 12),
            0x1405 => (2, 1),
            0x8DC6..=0x8DC8 => (2, ty - 0x8DC6 + 2),
            0x8B53..=0x8B55 => (1, ty - 0x8B53 + 2),
            0x8B56 => (3, 1),
            0x8B57..=0x8B59 => (3, ty - 0x8B57 + 2),
            _ => (1, 1),
        };
        let answer = asks(vm, c, |w| {
            w.op(say::UNIFORM)
                .u(p)
                .i(at)
                .u(if kind == 3 { 1 } else { kind })
                .u(n);
        })?;
        let mut r = Reader(&answer);
        let all: Vec<u32> = (0..n).map(|_| r.u()).collect();
        values(vm, kind, &all)
    }),
];
/// Numbers as scripts get them: one alone, and several as an array. The kinds
/// are fractions, whole numbers, those without a sign, and yes or no.
pub fn values(vm: &mut Vm, kind: u32, all: &[u32]) -> Res<Value> {
    if let [n] = all {
        return Ok(match kind {
            0 => Value::num(f32::from_bits(*n).into()),
            1 => Value::int(*n as i32),
            2 => Value::from_u32(*n),
            _ => (*n != 0).into(),
        });
    }
    if kind == 3 {
        let all = all.iter().map(|n| (*n != 0).into()).collect();
        return Ok(vm.new_array(all).into());
    }
    let of = [ElemKind::F32, ElemKind::I32, ElemKind::U32][kind as usize];
    let o = vm.new_typed(of, all.len())?;
    vm.root(o.into());
    let bytes: Vec<u8> = all.iter().flat_map(|n| n.to_le_bytes()).collect();
    vm.write_bytes(o, &bytes);
    Ok(o.into())
}

fn sync(vm: &mut Vm, c: &Call) -> Res<bool> {
    let v = c.arg(vm, 0);
    this(vm, c)?;
    let is = vm.host_data::<Sync>(v).is_some_and(|s| !s.is_gone);
    if !is {
        fails(vm, c, INVALID_OPERATION)?;
    }
    Ok(is)
}
pub static TWO: &[Method] = &[
    made("createVertexArray", 6),
    made("createQuery", 7),
    made("createSampler", 8),
    made("createTransformFeedback", 9),
    gone("deleteVertexArray", 6),
    gone("deleteQuery", 7),
    gone("deleteSampler", 8),
    gone("deleteTransformFeedback", 9),
    asked("isVertexArray", 6),
    asked("isQuery", 7),
    asked("isSampler", 8),
    asked("isTransformFeedback", 9),
    op("fenceSync", 2, |vm, c| {
        let id = this(vm, c)?.id;
        writes(vm, id).op(super::Simple::Flush as u16);
        super::sends(vm, false);
        Ok(new_object(vm, &SYNC, Sync { is_gone: false }).into())
    }),
    op("isSync", 1, |vm, c| {
        let v = c.arg(vm, 0);
        Ok(vm.host_data::<Sync>(v).is_some_and(|s| !s.is_gone).into())
    }),
    op("deleteSync", 1, |vm, c| {
        let v = c.arg(vm, 0);
        if let Some(s) = vm.host_data_mut::<Sync>(v) {
            s.is_gone = true;
        }
        Ok(Value::UNDEFINED)
    }),
    op("clientWaitSync", 3, |vm, c| {
        if !sync(vm, c)? {
            return Ok(Value::int(0x911D));
        }
        asks(vm, c, |w| _ = w.op(say::FINISH))?;
        Ok(Value::int(0x911A))
    }),
    op("waitSync", 3, |vm, c| sync(vm, c).map(|_| Value::UNDEFINED)),
    op("getSyncParameter", 2, |vm, c| {
        if !sync(vm, c)? {
            return Ok(Value::NULL);
        }
        let what = c.arg(vm, 1);
        Ok(match vm.to_int32(what)? {
            0x9112 => Value::int(0x9116),
            0x9113 => Value::int(0x9117),
            0x9114 => {
                asks(vm, c, |w| _ = w.op(say::FINISH))?;
                Value::int(0x9119)
            }
            0x9115 => Value::int(0),
            _ => {
                fails(vm, c, super::INVALID_ENUM)?;
                Value::NULL
            }
        })
    }),
    op("transformFeedbackVaryings", 3, |vm, c| {
        let Some(p) = thing(vm, c, 0, P)? else {
            return Ok(Value::UNDEFINED);
        };
        let (names, how) = (c.arg(vm, 1), c.arg(vm, 2));
        let how = vm.to_int32(how)? as u32;
        let mut all = Vec::new();
        for n in crate::conv::sequence(vm, names)? {
            all.push(vm.to_text(n)?.to_string());
        }
        let id = this(vm, c)?.id;
        let w = writes(vm, id).op(say::VARYINGS);
        w.u(p).u(how).u(all.len() as u32);
        for n in all {
            w.bytes(n.as_bytes());
        }
        Ok(Value::UNDEFINED)
    }),
];
