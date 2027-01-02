//! Shaders as pages write them, in the language that this system compiles.
//!
//! Pages write GLSL ES 1.00 or 3.00 and the system wants GLSL 4.10. The two are
//! so near to each other that it is enough to go through the words: some have
//! another name, some are not needed, and some that a page is free to use as a
//! name mean something here.

/// Stands before a name that would mean something else here.
const APART: &str = "webgl_r_";

/// Words of the newer language that are free in both older ones.
const TAKEN: &[&str] = &[
    "patch",
    "sample",
    "subroutine",
    "common",
    "partition",
    "active",
    "filter",
    "buffer",
    "shared",
    "resource",
    "atomic_uint",
    "double",
    "dvec2",
    "dvec3",
    "dvec4",
    "dmat2",
    "dmat3",
    "dmat4",
    "fma",
    "frexp",
    "ldexp",
    "bitfieldExtract",
    "bitfieldInsert",
    "bitfieldReverse",
    "bitCount",
    "findLSB",
    "findMSB",
    "uaddCarry",
    "usubBorrow",
    "umulExtended",
    "imulExtended",
    "noise1",
    "noise2",
    "noise3",
    "noise4",
    "ftransform",
    "textureGather",
    "textureGatherOffset",
    "textureGatherOffsets",
    "textureQueryLod",
    "interpolateAtCentroid",
    "interpolateAtSample",
    "interpolateAtOffset",
    "packUnorm4x8",
    "packSnorm4x8",
    "unpackUnorm4x8",
    "unpackSnorm4x8",
    "packDouble2x32",
    "unpackDouble2x32",
    "samplerBuffer",
    "sampler1D",
    "sampler2DRect",
    "EmitVertex",
    "EndPrimitive",
    "coherent",
    "restrict",
    "readonly",
    "writeonly",
    "precise",
];
/// Those that are free in the first one only.
const TAKEN_IN_ONE: &[&str] = &[
    "layout",
    "smooth",
    "centroid",
    "uint",
    "uvec2",
    "uvec3",
    "uvec4",
    "texture",
    "textureProj",
    "textureLod",
    "textureGrad",
    "textureSize",
    "texelFetch",
    "textureOffset",
    "textureLodOffset",
    "textureProjLod",
    "textureProjGrad",
    "texelFetchOffset",
    "inverse",
    "transpose",
    "determinant",
    "outerProduct",
    "round",
    "roundEven",
    "trunc",
    "isnan",
    "isinf",
    "sinh",
    "cosh",
    "tanh",
    "asinh",
    "acosh",
    "atanh",
    "modf",
    "floatBitsToInt",
    "floatBitsToUint",
    "intBitsToFloat",
    "uintBitsToFloat",
    "packUnorm2x16",
    "packSnorm2x16",
    "packHalf2x16",
    "unpackUnorm2x16",
    "unpackSnorm2x16",
    "unpackHalf2x16",
    "mat2x2",
    "mat2x3",
    "mat2x4",
    "mat3x2",
    "mat3x3",
    "mat3x4",
    "mat4x2",
    "mat4x3",
    "mat4x4",
    "sampler3D",
    "sampler2DArray",
    "sampler2DShadow",
    "samplerCubeShadow",
    "isampler2D",
    "usampler2D",
    "samplerCubeArray",
];
/// How the first one calls functions that have another name now.
const FUNCTIONS: &[(&str, &str)] = &[
    ("texture2D", "texture"),
    ("textureCube", "texture"),
    ("texture2DProj", "textureProj"),
    ("texture2DLod", "textureLod"),
    ("textureCubeLod", "textureLod"),
    ("texture2DProjLod", "textureProjLod"),
    ("texture2DLodEXT", "textureLod"),
    ("textureCubeLodEXT", "textureLod"),
    ("texture2DProjLodEXT", "textureProjLod"),
    ("texture2DGradEXT", "textureGrad"),
    ("textureCubeGradEXT", "textureGrad"),
    ("texture2DProjGradEXT", "textureProjGrad"),
    ("gl_FragColor", "webgl_FragColor"),
    ("gl_FragData", "webgl_FragData"),
    ("gl_FragDepthEXT", "gl_FragDepth"),
];
/// Functions that came into the language a little after the version there is.
const HALVES: &str = "
uint webgl_h(float f) {
    uint b = floatBitsToUint(f), s = (b >> 16) & 0x8000u; int e = int((b >> 23) & 0xffu) - 112;
    uint m = b & 0x7fffffu;
    if (e >= 143) return s | 0x7c00u | (m != 0u ? 0x200u : 0u);
    if (e >= 31) return s | 0x7c00u;
    if (e <= 0) return e < -10 ? s : s | ((m | 0x800000u) >> uint(14 - e));
    return s | (uint(e) << 10) | (m >> 13);
}
float webgl_f(uint h) {
    uint e = (h >> 10) & 31u, m = h & 1023u; float s = (h & 0x8000u) != 0u ? -1.0 : 1.0;
    if (e == 0u) return s * float(m) * 5.9604644775390625e-8;
    if (e == 31u) return uintBitsToFloat(((h & 0x8000u) << 16) | 0x7f800000u | (m << 13));
    return uintBitsToFloat(((h & 0x8000u) << 16) | ((e + 112u) << 23) | (m << 13));
}
uint packHalf2x16(vec2 v) { return webgl_h(v.x) | (webgl_h(v.y) << 16); }
vec2 unpackHalf2x16(uint p) { return vec2(webgl_f(p & 0xffffu), webgl_f(p >> 16)); }
uint packSnorm2x16(vec2 v) {
    ivec2 i = ivec2(round(clamp(v, -1.0, 1.0) * 32767.0));
    return (uint(i.x) & 0xffffu) | (uint(i.y) << 16);
}
vec2 unpackSnorm2x16(uint p) {
    ivec2 i = ivec2(int(p << 16) >> 16, int(p) >> 16);
    return clamp(vec2(i) / 32767.0, -1.0, 1.0);
}
";
/// Whatever of this a shader asks for is there.
const MORE: &[&str] = &[
    "GL_OES_standard_derivatives",
    "GL_EXT_shader_texture_lod",
    "GL_EXT_frag_depth",
    "GL_EXT_draw_buffers",
    "GL_FRAGMENT_PRECISION_HIGH",
    "GL_ES",
];

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
/// The name of something of a page, as the system knows it. It may be that of a
/// member, such as `lights[2].color`.
pub fn known_as(name: &str, first: bool) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while !rest.is_empty() {
        let end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
        let (word, more) = rest.split_at(end);
        if is_taken(word, first) {
            out.push_str(APART);
        }
        out.push_str(word);
        let next = more.find(is_word).unwrap_or(more.len());
        out.push_str(&more[..next]);
        rest = &more[next..];
    }
    out
}
/// The other way round.
pub fn named(name: &str) -> String {
    name.replace(APART, "")
}
fn is_taken(word: &str, first: bool) -> bool {
    TAKEN.contains(&word) || first && TAKEN_IN_ONE.contains(&word)
}
/// Whether a shader is in the first of the two languages.
pub fn is_first(source: &str) -> bool {
    let line = source.trim_start().lines().next().unwrap_or("");
    let mut words = line.split_whitespace();
    !(words.next() == Some("#version") && words.next() == Some("300"))
}

/// A shader as this system wants it.
pub fn translated(source: &str, is_vertex: bool) -> String {
    let first = is_first(source);
    let mut out = String::with_capacity(source.len() + 512);
    out.push_str("#version 410\n");
    for m in MORE {
        out.push_str(&format!("#define WEB{m} 1\n"));
    }
    if first {
        if !is_vertex {
            // Whichever it writes to.
            if source.contains("gl_FragData") {
                out.push_str("layout(location = 0) out vec4 webgl_FragData[8];\n");
            } else {
                out.push_str("layout(location = 0) out vec4 webgl_FragColor;\n");
            }
        }
    } else if source.contains("Half2x16") || source.contains("Snorm2x16") {
        out.push_str(HALVES);
    }
    out.push_str("#line 1\n");
    let mut rest = source;
    // Nothing but blanks since the line began, and within a line for the
    // compiler itself.
    let (mut begins, mut is_order) = (true, false);
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("//") {
            let end = rest.find('\n').unwrap_or(rest.len());
            rest = &rest[end..];
            continue;
        }
        if rest.starts_with("/*") {
            let end = rest.find("*/").map_or(rest.len(), |n| n + 2);
            out.push(' ');
            out.extend(rest[..end].chars().filter(|c| *c == '\n'));
            rest = &rest[end..];
            continue;
        }
        if c == '#' && begins {
            let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
            let what = line[1..].trim_start();
            if ["version", "extension", "pragma"]
                .iter()
                .any(|w| what.starts_with(w))
            {
                rest = &rest[line.len()..];
                continue;
            }
            (is_order, begins) = (true, false);
            out.push('#');
            rest = &rest[1..];
            continue;
        }
        if !is_word(c) {
            if c == '\n' {
                // A line that goes on on the next one is not over.
                is_order &= out.ends_with('\\') || out.ends_with("\\\r");
                begins = true;
            } else if !c.is_whitespace() {
                begins = false;
            }
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        begins = false;
        let end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
        let (word, more) = rest.split_at(end);
        rest = more;
        if c.is_ascii_digit() {
            out.push_str(word);
            continue;
        }
        match word {
            "highp" | "mediump" | "lowp" => {}
            // It says how exact numbers are, and here they always are.
            "precision" if !is_order => {
                let end = rest.find(';').map_or(rest.len(), |n| n + 1);
                out.extend(rest[..end].chars().filter(|c| *c == '\n'));
                rest = &rest[end..];
            }
            "invariant" if !is_vertex => {}
            "__VERSION__" => out.push_str(if first { "100" } else { "300" }),
            "attribute" if first => out.push_str("in"),
            "varying" if first => out.push_str(if is_vertex { "out" } else { "in" }),
            _ if MORE.contains(&word) => {
                out.push_str("WEB");
                out.push_str(word);
            }
            _ => match FUNCTIONS.iter().find(|f| first && f.0 == word) {
                Some(f) => out.push_str(f.1),
                None => {
                    if is_taken(word, first) {
                        out.push_str(APART);
                    }
                    out.push_str(word);
                }
            },
        }
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after_head(s: &str) -> &str {
        s.split_once("#line 1\n").expect("a head").1
    }
    #[test]
    fn the_first_language_is_put_into_the_new_one() {
        let s = "#extension GL_OES_standard_derivatives : enable\nprecision highp float;\n\
                 varying lowp vec2 v; uniform sampler2D texture; // words\n#ifdef GL_ES\n\
                 void main() { gl_FragColor = texture2D(texture, v) * fwidth(v.x); }\n#endif";
        let out = translated(s, false);
        assert!(out.starts_with("#version 410\n"));
        assert!(out.contains("out vec4 webgl_FragColor;"));
        assert_eq!(
            after_head(&out),
            "\n\nin  vec2 v; uniform sampler2D webgl_r_texture; \n#ifdef WEBGL_ES\n\
             void main() { webgl_FragColor = texture(webgl_r_texture, v) * fwidth(v.x); }\n#endif\n"
        );
        let s = translated("attribute vec3 a; varying vec3 b; void main() {}", true);
        assert_eq!(after_head(&s), "in vec3 a; out vec3 b; void main() {}\n");
    }
    #[test]
    fn the_second_keeps_its_words_and_its_lines() {
        let s = "#version 300 es\nprecision highp sampler3D;\n/* two\nlines */ in vec2 v;\nout highp vec4 o;\n\
                 void main() { o = texture(t, v) + vec4(packHalf2x16(v), __VERSION__, 0, 1.0e3); }";
        let out = translated(s, false);
        assert!(out.contains("uint packHalf2x16("));
        let body = after_head(&out);
        assert_eq!(body.lines().count(), s.lines().count());
        assert!(
            body.contains("o = texture(t, v)") && body.contains(", 300, 0, 1.0e3"),
            "{body}"
        );
        assert!(!is_first(s) && is_first("void main() {}"));
    }
    #[test]
    fn a_name_that_is_taken_comes_back_as_it_was() {
        assert_eq!(known_as("texture", true), "webgl_r_texture");
        assert_eq!(known_as("texture", false), "texture");
        assert_eq!(known_as("s[2].buffer", false), "s[2].webgl_r_buffer");
        assert_eq!(named(&known_as("s[2].buffer", false)), "s[2].buffer");
    }
    #[test]
    fn an_order_over_two_lines_is_left_in_one_piece() {
        let s = translated("#define A(x) \\\n precision_of(x)\nfloat a;\u{e9}", true);
        assert!(s.ends_with("#define A(x) \\\n precision_of(x)\nfloat a;\u{e9}\n"));
    }
}
