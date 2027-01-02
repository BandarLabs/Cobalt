//! What scripts ask of the state of a context, and what they set with many
//! numbers at once.

use super::ops::{more as say, Reader, Simple};
use super::things::{place, values, Thing};
use super::{asks, fails, has_drawn, this, writes};
use super::{INVALID_ENUM, INVALID_OPERATION, INVALID_VALUE, VERTEX_ARRAY};
use crate::conv;
use crate::idl::{need, op, Method};
use kobo_js::data::ElemKind;
use kobo_js::{Call, Res, Value, Vm};

/// What asks for the thing that is bound to a target.
pub fn binding(target: u32) -> u32 {
    match target {
        0x8892 => 0x8894,
        0x8893 => 0x8895,
        0x88EB => 0x88ED,
        0x88EC => 0x88EF,
        0x8A11 => 0x8A28,
        0x8C8E => 0x8C8F,
        0x0DE1 => 0x8069,
        0x806F => 0x806A,
        0x8513 => 0x8514,
        0x8C1A => 0x8C1D,
        other => other,
    }
}
fn whole(vm: &mut Vm, c: &Call, n: usize) -> Res<i32> {
    let v = c.arg(vm, n);
    vm.to_int32(v)
}
/// Asks for sixteen numbers at once, of which most have one.
fn sixteen(vm: &mut Vm, c: &Call, op: u16, what: &[u32]) -> Res<Vec<u32>> {
    let answer = asks(vm, c, |w| {
        w.op(op);
        what.iter().for_each(|n| _ = w.u(*n));
    })?;
    let mut r = Reader(&answer);
    Ok((0..16).map(|_| r.u()).collect())
}
/// Which array of vertices is used now.
fn vertices(vm: &mut Vm, c: &Call) -> Res<u32> {
    let v = this(vm, c)?.is_bound(VERTEX_ARRAY);
    Ok(v.and_then(|v| vm.host_data::<Thing>(v)).map_or(0, |t| t.id))
}

fn parameter(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let what = whole(vm, c, 0)? as u32;
    let at = vertices(vm, c)?;
    let x = this(vm, c)?;
    if x.is_lost {
        return Ok(Value::NULL);
    }
    let (two, how, unit) = (x.two, x.how, u64::from(x.unit + 1) << 32);
    let key = u64::from(what);
    let bits = |is: bool, n: i32| Ok(Value::int(if is { n } else { 0 }));
    let has = |v: Option<Value>| Ok(v.unwrap_or(Value::NULL));
    // Which numbers there are to get: how many, and of which kind.
    let (many, kind) = match what {
        // Said by us.
        0x1F00 => return Ok(vm.new_str("Apple Inc.")),
        0x1F01 | 0x9246 => return Ok(vm.new_str("Apple GPU")),
        0x9245 => return Ok(vm.new_str("Apple Inc.")),
        0x1F02 => {
            let s = ["WebGL 1.0", "WebGL 2.0"][usize::from(two)];
            return Ok(vm.new_str(s));
        }
        0x8B8C => {
            let s = ["WebGL GLSL ES 1.0", "WebGL GLSL ES 3.00"][usize::from(two)];
            return Ok(vm.new_str(s));
        }
        0x0D52..=0x0D54 => return bits(true, 8),
        0x0D55 => return bits(how.alpha, 8),
        0x0D56 => return bits(how.depth || how.stencil, 24),
        0x0D57 => return bits(how.depth || how.stencil, 8),
        0x0D50 => return bits(true, 8),
        0x80A8 => return bits(how.smooth, 1),
        0x80A9 => return bits(how.smooth, 4),
        0x8192 => return Ok(Value::int(0x1100)),
        0x8B9B => return Ok(Value::int(0x1908)),
        0x8B9A => return Ok(Value::int(0x1401)),
        0x8D6B => return Ok(Value::from_u32(u32::MAX)),
        0x9111 | 0x9247 => return Ok(Value::int(0)),
        0x84E0 => return Ok(Value::from_u32(0x84C0 + x.unit)),
        0x9240 => return Ok(x.store.flips.into()),
        0x9241 => return Ok(x.store.multiplies.into()),
        0x9243 => return Ok(Value::int(x.store.conversion)),
        0x0CF2..=0x0CF5 | 0x806D | 0x806E => {
            let i = super::textures::UNPACK.iter().position(|n| *n == what);
            return Ok(Value::int(i.map_or(0, |i| x.store.unpack[i])));
        }
        0x0D02..=0x0D05 => {
            let i = super::textures::PACK.iter().position(|n| *n == what);
            return Ok(Value::int(i.map_or(0, |i| x.store.pack[i])));
        }
        0x86A3 => return values(vm, 2, &[0x83F0, 0x83F1, 0x83F2, 0x83F3]),
        // Known here.
        0x8895 => return has(x.vertices(at).elements),
        0x8069 | 0x806A | 0x8514 | 0x8C1D | 0x8919 => return has(x.is_bound(key | unit)),
        0x8894 | 0x88ED | 0x88EF | 0x8A28 | 0x8C8F | 0x8F36 | 0x8F37 | 0x8CA6 | 0x8CAA | 0x8CA7
        | 0x8B8D | 0x85B5 | 0x8E25 => return has(x.is_bound(key)),
        // Asked for.
        0x0BE2 | 0x0B44 | 0x0B71 | 0x0B72 | 0x0BD0 | 0x8037 | 0x809E | 0x80A0 | 0x80AB | 0x0C11
        | 0x0B90 | 0x8C89 | 0x8E23 | 0x8E24 => (1, 3),
        0x0C23 => (4, 3),
        0x0B73 | 0x0B21 | 0x8038 | 0x2A00 | 0x80AA | 0x84FD | 0x84FF => (1, 0),
        0x846E | 0x846D | 0x0B70 => (2, 0),
        0x8005 | 0x0C22 => (4, 0),
        0x0D3A => (2, 1),
        0x0C10 | 0x0BA2 => (4, 1),
        _ => (1, 1),
    };
    let ask = match what {
        0x846D => 0x0B12,
        0x846E => return values(vm, 0, &[1f32.to_bits(); 2]),
        _ => what,
    };
    let kind_asked = u32::from(kind != 0);
    let mut all = sixteen(vm, c, say::VALUE, &[kind_asked, ask, 0])?;
    all.truncate(many);
    // What is behind the canvas has another name for the one who draws.
    let is_canvas = |x: &super::Context, at| x.is_bound(at).is_none();
    let x = this(vm, c)?;
    if (what == 0x0C02 && is_canvas(x, super::READ_BINDING)
        || what == 0x8825 && is_canvas(x, super::DRAW_BINDING))
        && all[0] == 0x8CE0
    {
        all[0] = 0x405;
    }
    // Masks are given without a sign.
    let kind = match what {
        0x0B98 | 0x8CA4 | 0x0B93 | 0x8CA5 => 2,
        _ => kind,
    };
    values(vm, kind, &all)
}

/// The numbers of an argument, four bytes each, from one of them on and at most
/// so many.
fn list(vm: &mut Vm, c: &Call, n: usize, kind: ElemKind, from: usize) -> Res<Option<Vec<u8>>> {
    let v = c.arg(vm, n);
    let (mut at, mut long) = (0, 0);
    if c.argc > from {
        at = whole(vm, c, from)?.max(0) as usize * 4;
        long = whole(vm, c, from + 1)?.max(0) as usize * 4;
    }
    let o = v.as_object();
    let same = o.filter(|o| vm.typed_data(*o).is_some_and(|t| t.kind == kind));
    let part = |b: &[u8]| {
        let b = b.get(at..)?;
        Some(b.get(..if long > 0 { long } else { b.len() })?.to_vec())
    };
    if let Some(o) = same {
        return Ok(part(vm.buffer_bytes(o).unwrap_or_default()));
    }
    let mut b = Vec::new();
    for v in conv::sequence(vm, v)? {
        b.extend(match kind {
            ElemKind::F32 => (vm.to_number(v)? as f32).to_le_bytes(),
            _ => vm.to_int32(v)?.to_le_bytes(),
        });
    }
    Ok(part(&b))
}
fn kind_of(n: u32) -> ElemKind {
    [ElemKind::F32, ElemKind::I32, ElemKind::U32][n as usize]
}
/// `uniform1fv` and its like. Above 100 `data` has the columns and rows of a
/// matrix.
fn uniforms(vm: &mut Vm, c: &Call) -> Res<Value> {
    let is_matrix = c.data > 100;
    need(vm, c, if is_matrix { 3 } else { 2 })?;
    let v = c.arg(vm, 0);
    let at = 1 + usize::from(is_matrix);
    let (each, kind) = match is_matrix {
        true => ((c.data / 10 % 10) * (c.data % 10), ElemKind::F32),
        false => (c.data % 4 + 1, kind_of(c.data / 4)),
    };
    let turned = c.arg(vm, 1);
    let turned = is_matrix && vm.truthy(turned);
    let b = list(vm, c, at, kind, at + 1)?;
    this(vm, c)?;
    if v.is_nullish() {
        return Ok(Value::UNDEFINED);
    }
    let Some(place) = place(vm, v)? else {
        return fails(vm, c, INVALID_OPERATION);
    };
    let Some(b) = b.filter(|b| !b.is_empty() && b.len() % (each as usize * 4) == 0) else {
        return fails(vm, c, INVALID_VALUE);
    };
    let id = this(vm, c)?.id;
    let w = writes(vm, id).op(say::UNIFORMS);
    w.i(place).u(c.data).u(turned.into()).bytes(&b);
    Ok(Value::UNDEFINED)
}
/// `vertexAttrib1fv` and its like
fn attribute(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 2)?;
    let (what, many, kind) = [
        (Simple::Attrib1f, 1, 0),
        (Simple::Attrib2f, 2, 0),
        (Simple::Attrib3f, 3, 0),
        (Simple::Attrib4f, 4, 0),
        (Simple::AttribI4i, 4, 1),
        (Simple::AttribI4ui, 4, 2),
    ][c.data as usize];
    let n = whole(vm, c, 0)?;
    let b = list(vm, c, 1, kind_of(kind), usize::MAX)?.unwrap_or_default();
    if b.len() < many * 4 {
        return fails(vm, c, INVALID_VALUE);
    }
    let id = this(vm, c)?.id;
    let w = writes(vm, id).op(what as u16).i(n);
    w.0.extend(&b[..many * 4]);
    Ok(Value::UNDEFINED)
}
/// `drawBuffers`
pub fn draw_buffers(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let mut all = Vec::new();
    for v in conv::sequence(vm, v)? {
        all.push(vm.to_int32(v)? as u32);
    }
    let id = this(vm, c)?.id;
    let w = writes(vm, id).op(say::DRAW_BUFFERS).u(all.len() as u32);
    all.iter().for_each(|n| _ = w.u(*n));
    Ok(Value::UNDEFINED)
}
fn clear_buffer(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 3)?;
    let (what, n) = (whole(vm, c, 0)?, whole(vm, c, 1)?);
    let from = whole(vm, c, 3)?.max(0) as usize * 4;
    let b = list(vm, c, 2, kind_of(c.data), usize::MAX)?.unwrap_or_default();
    let many = if what == 0x1800 { 16 } else { 4 };
    let Some(b) = b.get(from..from + many) else {
        return fails(vm, c, INVALID_VALUE);
    };
    let mut four = [0; 16];
    four[..many].copy_from_slice(b);
    let id = this(vm, c)?.id;
    let w = writes(vm, id).op(say::CLEAR_BUFFER).u(c.data).i(what).i(n);
    w.0.extend(four);
    has_drawn(vm, c)?;
    Ok(Value::UNDEFINED)
}

pub static ONE: &[Method] = &[
    op("getParameter", 1, parameter),
    op("getError", 0, |vm, c| {
        let x = this(vm, c)?;
        if !x.errors.is_empty() {
            return Ok(Value::from_u32(x.errors.remove(0)));
        }
        if x.is_lost {
            return Ok(Value::int(0));
        }
        let answer = asks(vm, c, |w| _ = w.op(say::ERROR))?;
        Ok(Value::from_u32(Reader(&answer).u()))
    }),
    op("isContextLost", 0, |vm, c| Ok(this(vm, c)?.is_lost.into())),
    op("getContextAttributes", 0, |vm, c| {
        let x = this(vm, c)?;
        if x.is_lost {
            return Ok(Value::NULL);
        }
        let how = x.how;
        let power = vm.new_str("default");
        vm.root(power);
        let all = [
            ("alpha", how.alpha.into()),
            ("antialias", how.smooth.into()),
            ("depth", how.depth.into()),
            ("desynchronized", Value::FALSE),
            ("failIfMajorPerformanceCaveat", Value::FALSE),
            ("powerPreference", power),
            ("premultipliedAlpha", how.premultiplied.into()),
            ("preserveDrawingBuffer", how.keeps.into()),
            ("stencil", how.stencil.into()),
        ];
        Ok(conv::dict(vm, &all).into())
    }),
    op("isEnabled", 1, |vm, c| {
        let what = whole(vm, c, 0)? as u32;
        let all = sixteen(vm, c, say::VALUE, &[3, what, 0])?;
        Ok((all[0] != 0).into())
    }),
    op("finish", 0, |vm, c| {
        asks(vm, c, |w| _ = w.op(say::FINISH))?;
        Ok(Value::UNDEFINED)
    }),
    op("checkFramebufferStatus", 1, |vm, c| {
        let what = whole(vm, c, 0)? as u32;
        let x = this(vm, c)?;
        let at = if what == 0x8CA8 {
            super::READ_BINDING
        } else {
            super::DRAW_BINDING
        };
        if x.is_lost {
            return Ok(Value::int(0x8CDD));
        }
        if x.is_bound(at).is_none() {
            return Ok(Value::int(0x8CD5));
        }
        let answer = asks(vm, c, |w| _ = w.op(say::IS_COMPLETE).u(what))?;
        Ok(Value::from_u32(Reader(&answer).u()))
    }),
    op("getBufferParameter", 2, |vm, c| {
        let (a, b) = (whole(vm, c, 0)? as u32, whole(vm, c, 1)? as u32);
        let all = sixteen(vm, c, say::OF_OBJECT, &[0, a, b, 0])?;
        values(vm, 1, &all[..1])
    }),
    op("getTexParameter", 2, |vm, c| {
        let (a, b) = (whole(vm, c, 0)? as u32, whole(vm, c, 1)? as u32);
        let all = sixteen(vm, c, say::OF_OBJECT, &[1, a, b, 0])?;
        values(vm, if b == 0x912F { 3 } else { 0 }, &all[..1])
    }),
    op("getRenderbufferParameter", 2, |vm, c| {
        let (a, b) = (whole(vm, c, 0)? as u32, whole(vm, c, 1)? as u32);
        let all = sixteen(vm, c, say::OF_OBJECT, &[2, a, b, 0])?;
        values(vm, 1, &all[..1])
    }),
    op("getFramebufferAttachmentParameter", 3, |vm, c| {
        let target = whole(vm, c, 0)? as u32;
        let (at, what) = (whole(vm, c, 1)? as u32, whole(vm, c, 2)? as u32);
        let x = this(vm, c)?;
        let from = if target == 0x8CA8 {
            super::READ_BINDING
        } else {
            super::DRAW_BINDING
        };
        let bound = x.is_bound(from);
        let f = bound
            .and_then(|v| vm.host_data::<Thing>(v))
            .map_or(0, |t| t.id);
        if what == 0x8CD1 {
            let v = this(vm, c)?.is_bound(attachment(f, at));
            return Ok(v.unwrap_or(Value::NULL));
        }
        let ask = match at {
            0x405 => 0x8CE0,
            0x1801 if f == 0 => 0x8D00,
            0x1802 if f == 0 => 0x8D20,
            _ => at,
        };
        if f == 0 && what == 0x8CD0 {
            return Ok(Value::int(0x8218));
        }
        let all = sixteen(vm, c, say::OF_OBJECT, &[3, target, ask, what])?;
        values(vm, 1, &all[..1])
    }),
    op("getVertexAttrib", 2, |vm, c| {
        let (n, what) = (whole(vm, c, 0)? as u32, whole(vm, c, 1)? as u32);
        let id = vertices(vm, c)?;
        if what == 0x889F {
            let v = this(vm, c)?.vertices(id).buffers.get(&n).copied();
            return Ok(v.unwrap_or(Value::NULL));
        }
        let (ask, many, kind) = match what {
            0x8626 => (5, 4, 0),
            0x8622 | 0x886A | 0x88FD => (4, 1, 3),
            _ => (4, 1, 1),
        };
        let all = sixteen(vm, c, say::OF_OBJECT, &[ask, n, what, 0])?;
        values(vm, kind, &all[..many])
    }),
    op("getVertexAttribOffset", 2, |vm, c| {
        let n = whole(vm, c, 0)? as u32;
        let id = vertices(vm, c)?;
        let at = this(vm, c)?.vertices(id).places.get(&n).copied();
        Ok(Value::from_u32(at.unwrap_or(0)))
    }),
    op("uniform1fv", 2, uniforms).with(0),
    op("uniform2fv", 2, uniforms).with(1),
    op("uniform3fv", 2, uniforms).with(2),
    op("uniform4fv", 2, uniforms).with(3),
    op("uniform1iv", 2, uniforms).with(4),
    op("uniform2iv", 2, uniforms).with(5),
    op("uniform3iv", 2, uniforms).with(6),
    op("uniform4iv", 2, uniforms).with(7),
    op("uniformMatrix2fv", 3, uniforms).with(122),
    op("uniformMatrix3fv", 3, uniforms).with(133),
    op("uniformMatrix4fv", 3, uniforms).with(144),
    op("vertexAttrib1fv", 2, attribute).with(0),
    op("vertexAttrib2fv", 2, attribute).with(1),
    op("vertexAttrib3fv", 2, attribute).with(2),
    op("vertexAttrib4fv", 2, attribute).with(3),
];
/// Where it is kept what a framebuffer draws into.
pub fn attachment(framebuffer: u32, at: u32) -> u64 {
    1 << 60 | u64::from(framebuffer) << 16 | u64::from(at & 0xFFFF)
}
pub static TWO: &[Method] = &[
    op("uniform1uiv", 2, uniforms).with(8),
    op("uniform2uiv", 2, uniforms).with(9),
    op("uniform3uiv", 2, uniforms).with(10),
    op("uniform4uiv", 2, uniforms).with(11),
    op("uniformMatrix2x3fv", 3, uniforms).with(123),
    op("uniformMatrix2x4fv", 3, uniforms).with(124),
    op("uniformMatrix3x2fv", 3, uniforms).with(132),
    op("uniformMatrix3x4fv", 3, uniforms).with(134),
    op("uniformMatrix4x2fv", 3, uniforms).with(142),
    op("uniformMatrix4x3fv", 3, uniforms).with(143),
    op("vertexAttribI4iv", 2, attribute).with(4),
    op("vertexAttribI4uiv", 2, attribute).with(5),
    op("drawBuffers", 1, draw_buffers),
    op("clearBufferfv", 3, clear_buffer).with(0),
    op("clearBufferiv", 3, clear_buffer).with(1),
    op("clearBufferuiv", 3, clear_buffer).with(2),
    // Only says that something is not needed any more.
    op("invalidateFramebuffer", 2, |_, _| Ok(Value::UNDEFINED)),
    op("invalidateSubFramebuffer", 6, |_, _| Ok(Value::UNDEFINED)),
    op("getSamplerParameter", 2, |vm, c| {
        let v = c.arg(vm, 0);
        let what = whole(vm, c, 1)? as u32;
        let id = this(vm, c)?.id;
        let Some(s) = super::known(vm, id, 8, v)?.filter(|n| *n > 0) else {
            fails(vm, c, INVALID_OPERATION)?;
            return Ok(Value::NULL);
        };
        let all = sixteen(vm, c, say::OF_OBJECT, &[6, s, what, 0])?;
        values(vm, 0, &all[..1])
    }),
    op("getQueryParameter", 2, |vm, c| {
        let v = c.arg(vm, 0);
        let what = whole(vm, c, 1)? as u32;
        let id = this(vm, c)?.id;
        let Some(q) = super::known(vm, id, 7, v)?.filter(|n| *n > 0) else {
            fails(vm, c, INVALID_OPERATION)?;
            return Ok(Value::NULL);
        };
        let all = sixteen(vm, c, say::OF_OBJECT, &[7, q, what, 0])?;
        values(vm, if what == 0x8867 { 3 } else { 2 }, &all[..1])
    }),
    op("getQuery", 2, |vm, c| {
        let target = whole(vm, c, 0)? as u32;
        let v = this(vm, c)?.is_bound(u64::from(target) | 1 << 48);
        Ok(v.unwrap_or(Value::NULL))
    }),
    op("getIndexedParameter", 2, |vm, c| {
        let (what, n) = (whole(vm, c, 0)? as u32, whole(vm, c, 1)? as u32);
        if [0x8A28, 0x8C8F].contains(&what) {
            let at = u64::from(what) | u64::from(n.min(1000) + 1) << 32;
            return Ok(this(vm, c)?.is_bound(at).unwrap_or(Value::NULL));
        }
        if ![0x8A29, 0x8A2A, 0x8C84, 0x8C85].contains(&what) {
            fails(vm, c, INVALID_ENUM)?;
            return Ok(Value::NULL);
        }
        let all = sixteen(vm, c, say::VALUE, &[2, what, n])?;
        values(vm, 1, &all[..1])
    }),
    op("getInternalformatParameter", 3, |vm, c| {
        let what = whole(vm, c, 2)? as u32;
        if what != 0x80A9 {
            fails(vm, c, INVALID_ENUM)?;
            return Ok(Value::NULL);
        }
        // As much as every one of these processors can do.
        let o = vm.new_typed(ElemKind::I32, 2)?;
        vm.write_bytes(o, &[4, 0, 0, 0, 2, 0, 0, 0]);
        Ok(o.into())
    }),
];
