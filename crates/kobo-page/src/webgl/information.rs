//! What scripts ask of their programs, and the extensions.

use super::ops::Simple;
use super::things::{info, Info};
use super::{fails, simple, things, this, values, INVALID_ENUM, INVALID_VALUE};
use crate::idl::{illegal_this, new_object, op, ro, Interface, Method, INTERFACE};
use kobo_js::data::HostData;
use kobo_js::shape::attr;
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;
use std::rc::Rc;

struct Active(String, i32, u32);
crate::idl::plain_data!(Active);
fn active(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(a) = vm.host_data::<Active>(c.this) else {
        return illegal_this(vm);
    };
    Ok(match c.data {
        0 => {
            let name = a.0.clone();
            vm.new_str(&name)
        }
        1 => Value::int(a.1),
        _ => Value::from_u32(a.2),
    })
}
static ACTIVE: Interface = Interface {
    name: "WebGLActiveInfo",
    attrs: &[
        ro("name", active).with(0),
        ro("size", active).with(1),
        ro("type", active).with(2),
    ],
    ..INTERFACE
};
struct Precision([i32; 3]);
crate::idl::plain_data!(Precision);
fn precision(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Precision>(c.this) {
        Some(p) => Ok(Value::int(p.0[c.data as usize])),
        None => illegal_this(vm),
    }
}
static PRECISION: Interface = Interface {
    name: "WebGLShaderPrecisionFormat",
    attrs: &[
        ro("rangeMin", precision).with(0),
        ro("rangeMax", precision).with(1),
        ro("precision", precision).with(2),
    ],
    ..INTERFACE
};
/// An extension, whose functions work on the context that it is of.
struct Extension(Value);
impl HostData for Extension {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.0);
    }
}
static EXTENSION: Interface = Interface {
    name: "WebGLExtension",
    ..INTERFACE
};
pub static ALL: &[&Interface] = &[&ACTIVE, &PRECISION, &EXTENSION];

type Known = (
    &'static str,
    // In which version: 1, 2, or both.
    u8,
    &'static [(&'static str, u32)],
    &'static [(&'static str, u8, kobo_js::vm::NativeFn, u32)],
);
/// All that there are. The same is true of each of these processors.
#[rustfmt::skip]
static EXTENSIONS: &[Known] = &[
    ("ANGLE_instanced_arrays", 1, &[("VERTEX_ATTRIB_ARRAY_DIVISOR_ANGLE", 0x88FE)], &[
        ("drawArraysInstancedANGLE", 4, simple, Simple::DrawArraysInstanced as u32),
        ("drawElementsInstancedANGLE", 5, simple, Simple::DrawElementsInstanced as u32),
        ("vertexAttribDivisorANGLE", 2, simple, Simple::AttribDivisor as u32),
    ]),
    ("EXT_blend_minmax", 1, &[("MIN_EXT", 0x8007), ("MAX_EXT", 0x8008)], &[]),
    ("EXT_color_buffer_float", 2, &[], &[]),
    ("EXT_color_buffer_half_float", 3, &[
        ("RGBA16F_EXT", 0x881A), ("RGB16F_EXT", 0x881B),
        ("FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE_EXT", 0x8211),
        ("UNSIGNED_NORMALIZED_EXT", 0x8C17),
    ], &[]),
    ("EXT_float_blend", 3, &[], &[]),
    ("EXT_frag_depth", 1, &[], &[]),
    ("EXT_sRGB", 1, &[
        ("SRGB_EXT", 0x8C40), ("SRGB_ALPHA_EXT", 0x8C42), ("SRGB8_ALPHA8_EXT", 0x8C43),
        ("FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING_EXT", 0x8210),
    ], &[]),
    ("EXT_shader_texture_lod", 1, &[], &[]),
    ("EXT_texture_filter_anisotropic", 3, &[
        ("TEXTURE_MAX_ANISOTROPY_EXT", 0x84FE), ("MAX_TEXTURE_MAX_ANISOTROPY_EXT", 0x84FF),
    ], &[]),
    ("KHR_parallel_shader_compile", 3, &[("COMPLETION_STATUS_KHR", 0x91B1)], &[]),
    ("OES_element_index_uint", 1, &[], &[]),
    ("OES_standard_derivatives", 1, &[
        ("FRAGMENT_SHADER_DERIVATIVE_HINT_OES", 0x8B8B),
    ], &[]),
    ("OES_texture_float", 1, &[], &[]),
    ("OES_texture_float_linear", 3, &[], &[]),
    ("OES_texture_half_float", 1, &[("HALF_FLOAT_OES", 0x8D61)], &[]),
    ("OES_texture_half_float_linear", 1, &[], &[]),
    ("OES_vertex_array_object", 1, &[("VERTEX_ARRAY_BINDING_OES", 0x85B5)], &[
        ("createVertexArrayOES", 0, things::create, 6),
        ("deleteVertexArrayOES", 1, things::delete, 6),
        ("isVertexArrayOES", 1, things::is, 6),
        ("bindVertexArrayOES", 1, simple, Simple::BindVertexArray as u32),
    ]),
    ("WEBGL_color_buffer_float", 1, &[
        ("RGBA32F_EXT", 0x8814), ("FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE_EXT", 0x8211),
        ("UNSIGNED_NORMALIZED_EXT", 0x8C17),
    ], &[]),
    ("WEBGL_compressed_texture_s3tc", 3, &[
        ("COMPRESSED_RGB_S3TC_DXT1_EXT", 0x83F0), ("COMPRESSED_RGBA_S3TC_DXT1_EXT", 0x83F1),
        ("COMPRESSED_RGBA_S3TC_DXT3_EXT", 0x83F2), ("COMPRESSED_RGBA_S3TC_DXT5_EXT", 0x83F3),
    ], &[]),
    ("WEBGL_debug_renderer_info", 3, &[
        ("UNMASKED_VENDOR_WEBGL", 0x9245), ("UNMASKED_RENDERER_WEBGL", 0x9246),
    ], &[]),
    ("WEBGL_depth_texture", 1, &[("UNSIGNED_INT_24_8_WEBGL", 0x84FA)], &[]),
    ("WEBGL_draw_buffers", 1, &[
        ("MAX_COLOR_ATTACHMENTS_WEBGL", 0x8CDF), ("MAX_DRAW_BUFFERS_WEBGL", 0x8824),
    ], &[("drawBuffersWEBGL", 1, values::draw_buffers, 0)]),
    ("WEBGL_lose_context", 3, &[], &[
        ("loseContext", 0, lose, 0),
        ("restoreContext", 0, lose, 1),
    ]),
];
/// Has the page think that its context is lost, which programs do to give it
/// back, or to try what they do then.
fn lose(vm: &mut Vm, c: &Call) -> Res<Value> {
    let x = this(vm, c)?;
    if c.data == 0 && !x.is_lost {
        x.is_lost = true;
        x.errors = vec![0x9242];
        let canvas = x.canvas;
        super::tells(vm, canvas);
    }
    Ok(Value::UNDEFINED)
}
/// Calls the function of an extension with the context it is of.
fn through(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(x) = vm.host_data::<Extension>(c.this).map(|e| e.0) else {
        return illegal_this(vm);
    };
    let (_, _, run, data) = EXTENSIONS[c.data as usize >> 8].3[c.data as usize & 0xFF];
    let mut c = *c;
    (c.this, c.data) = (x, data);
    run(vm, &c)
}
fn extension(vm: &mut Vm, c: &Call) -> Res<Value> {
    let name = c.arg(vm, 0);
    let name = vm.to_text(name)?.to_string();
    let x = this(vm, c)?;
    let which = 1 + u8::from(x.two);
    let of = |e: &&Known| e.1 & which != 0 && e.0.eq_ignore_ascii_case(&name);
    let Some((at, e)) = EXTENSIONS.iter().enumerate().find(|(_, e)| of(e)) else {
        return Ok(Value::NULL);
    };
    if let Some(v) = x.more.get(e.0) {
        return Ok(*v);
    }
    let o = new_object(vm, &EXTENSION, Extension(c.this));
    this(vm, c)?.more.insert(e.0, o.into());
    for &(name, n) in e.2 {
        vm.def_value(o, name, Value::from_u32(n), attr::E);
    }
    if e.0 == "WEBGL_draw_buffers" {
        for n in 0..16 {
            let (a, b) = (0x8CE0 + n, 0x8825 + n);
            vm.def_value(
                o,
                &format!("COLOR_ATTACHMENT{n}_WEBGL"),
                Value::from_u32(a),
                attr::E,
            );
            vm.def_value(
                o,
                &format!("DRAW_BUFFER{n}_WEBGL"),
                Value::from_u32(b),
                attr::E,
            );
        }
    }
    let run = |(n, f): (usize, &(&'static str, u8, kobo_js::vm::NativeFn, u32))| {
        op(f.0, f.1, through).with((at << 8 | n) as u32)
    };
    let all: Vec<Method> = e.3.iter().enumerate().map(run).collect();
    crate::idl::members(vm, o, &[], &all);
    Ok(o.into())
}

fn whole(vm: &mut Vm, c: &Call, n: usize) -> Res<i32> {
    let v = c.arg(vm, n);
    vm.to_int32(v)
}
/// One of the things in a program, by its number.
fn one(vm: &mut Vm, c: &Call, f: impl Fn(&Info, usize) -> Option<Active>) -> Res<Value> {
    let n = whole(vm, c, 1)? as u32 as usize;
    let Some(i) = info(vm, c, 0)? else {
        return Ok(Value::NULL);
    };
    match f(&i, n) {
        Some(a) => Ok(new_object(vm, &ACTIVE, a).into()),
        None => {
            fails(vm, c, INVALID_VALUE)?;
            Ok(Value::NULL)
        }
    }
}
fn block(vm: &mut Vm, c: &Call) -> Res<Option<(Rc<Info>, usize)>> {
    let n = whole(vm, c, 1)? as u32 as usize;
    let i = info(vm, c, 0)?.filter(|i| n < i.blocks.len());
    if i.is_none() {
        fails(vm, c, INVALID_VALUE)?;
    }
    Ok(i.map(|i| (i, n)))
}
pub static ONE: &[Method] = &[
    op("getExtension", 1, extension),
    op("getSupportedExtensions", 0, |vm, c| {
        let x = this(vm, c)?;
        if x.is_lost {
            return Ok(Value::NULL);
        }
        let which = 1 + u8::from(x.two);
        let mut all = Vec::new();
        for e in EXTENSIONS.iter().filter(|e| e.1 & which != 0) {
            all.push(vm.new_str(e.0));
        }
        Ok(vm.new_array(all).into())
    }),
    op("getActiveAttrib", 2, |vm, c| {
        one(vm, c, |i, n| {
            let a = i.attributes.get(n)?;
            Some(Active(a.0.clone(), a.1, a.2))
        })
    }),
    op("getActiveUniform", 2, |vm, c| {
        one(vm, c, |i, n| {
            let u = i.uniforms.get(n)?;
            Some(Active(u.name.clone(), u.size, u.ty))
        })
    }),
    op("getShaderPrecisionFormat", 2, |vm, c| {
        let what = whole(vm, c, 1)?;
        this(vm, c)?;
        // They count with all bits whatever a shader says.
        let p = match what {
            0x8DF0..=0x8DF2 => Precision([127, 127, 23]),
            0x8DF3..=0x8DF5 => Precision([31, 30, 0]),
            _ => {
                fails(vm, c, INVALID_ENUM)?;
                return Ok(Value::NULL);
            }
        };
        Ok(new_object(vm, &PRECISION, p).into())
    }),
];
pub static TWO: &[Method] = &[
    op("getTransformFeedbackVarying", 2, |vm, c| {
        one(vm, c, |i, n| {
            let v = i.varyings.get(n)?;
            Some(Active(v.0.clone(), v.1, v.2))
        })
    }),
    op("getUniformBlockIndex", 2, |vm, c| {
        let name = c.arg(vm, 1);
        let name = vm.to_text(name)?.to_string();
        let i = info(vm, c, 0)?;
        let at = i.and_then(|i| i.blocks.iter().position(|b| b.name == name));
        Ok(Value::from_u32(at.map_or(u32::MAX, |n| n as u32)))
    }),
    op("getActiveUniformBlockName", 2, |vm, c| {
        let b = block(vm, c)?;
        Ok(b.map_or(Value::NULL, |(i, n)| vm.new_str(&i.blocks[n].name)))
    }),
    op("getActiveUniformBlockParameter", 3, |vm, c| {
        let what = whole(vm, c, 2)?;
        let Some((i, n)) = block(vm, c)? else {
            return Ok(Value::NULL);
        };
        let b = &i.blocks[n];
        Ok(match what {
            0x8A3F => Value::from_usize(n),
            0x8A40 => Value::int(b.size),
            0x8A42 => Value::from_usize(b.inside.len()),
            0x8A43 => {
                let all: Vec<u8> = b.inside.iter().flat_map(|n| n.to_le_bytes()).collect();
                let o = vm.new_typed(kobo_js::data::ElemKind::U32, b.inside.len())?;
                vm.write_bytes(o, &all);
                o.into()
            }
            0x8A44 => b.vertex.into(),
            0x8A46 => b.fragment.into(),
            _ => {
                fails(vm, c, INVALID_ENUM)?;
                Value::NULL
            }
        })
    }),
    op("getUniformIndices", 2, |vm, c| {
        let names = c.arg(vm, 1);
        let mut all = Vec::new();
        for n in crate::conv::sequence(vm, names)? {
            all.push(vm.to_text(n)?.to_string());
        }
        let Some(i) = info(vm, c, 0)? else {
            return Ok(Value::NULL);
        };
        let of = |name: &String| {
            let is = |u: &things::Uniform| {
                u.name == *name || u.name.strip_suffix("[0]") == Some(name.as_str())
            };
            let at = i.uniforms.iter().position(is);
            Value::from_u32(at.map_or(u32::MAX, |n| n as u32))
        };
        let all = all.iter().map(of).collect();
        Ok(vm.new_array(all).into())
    }),
    op("getActiveUniforms", 3, |vm, c| {
        let (list, what) = (c.arg(vm, 1), whole(vm, c, 2)?);
        let mut which = Vec::new();
        for n in crate::conv::sequence(vm, list)? {
            which.push(vm.to_int32(n)? as u32 as usize);
        }
        let Some(i) = info(vm, c, 0)? else {
            return Ok(Value::NULL);
        };
        if which.iter().any(|n| *n >= i.uniforms.len()) {
            fails(vm, c, INVALID_VALUE)?;
            return Ok(Value::NULL);
        }
        let mut all = Vec::new();
        for u in which.iter().map(|n| &i.uniforms[*n]) {
            all.push(match what {
                0x8A37 => Value::from_u32(u.ty),
                0x8A38 => Value::int(u.size),
                0x8A3A..=0x8A3D => Value::int(u.inside[what as usize - 0x8A3A]),
                0x8A3E => (u.inside[4] == 1).into(),
                _ => {
                    fails(vm, c, INVALID_ENUM)?;
                    return Ok(Value::NULL);
                }
            });
        }
        Ok(vm.new_array(all).into())
    }),
    op("getFragDataLocation", 2, |_, _| Ok(Value::int(-1))),
];
/// What a name stands for, for tests and for whoever looks for a mistake.
#[cfg(test)]
pub fn number(name: &str) -> u32 {
    let all = super::numbers::ONE.iter().chain(super::numbers::TWO);
    all.clone().find(|n| n.0 == name).map_or(0, |n| n.1)
}
