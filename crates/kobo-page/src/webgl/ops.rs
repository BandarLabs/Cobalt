//! What a page says to whoever draws for its WebGL: one command after another,
//! each a number and what it needs, in as few bytes as will do.
//!
//! In what a command needs, `u` is a number without a sign, `i` one with it and
//! `f` one with a fraction, four bytes each. Capital letters are objects: a
//! number that the page gave them, or 0 for none.

macro_rules! simple {
    ($($name:ident $js:literal $needs:literal $two:literal,)*) => {
        /// Commands that are functions of WebGL with nothing to be done on the
        /// way.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u16)]
        pub enum Simple { $($name),* }
        /// The same with the name in a script, what it needs, and whether only
        /// the second version has it.
        pub static SIMPLE: &[(Simple, &str, &str, bool)] =
            &[$((Simple::$name, $js, $needs, $two)),*];
    };
}
simple! {
    ActiveTexture "activeTexture" "u" false,
    AttachShader "attachShader" "PS" false,
    BindBuffer "bindBuffer" "uB" false,
    BindFramebuffer "bindFramebuffer" "uF" false,
    BindRenderbuffer "bindRenderbuffer" "uR" false,
    BindTexture "bindTexture" "uT" false,
    BlendColor "blendColor" "ffff" false,
    BlendEquation "blendEquation" "u" false,
    BlendEquationSeparate "blendEquationSeparate" "uu" false,
    BlendFunc "blendFunc" "uu" false,
    BlendFuncSeparate "blendFuncSeparate" "uuuu" false,
    Clear "clear" "u" false,
    ClearColor "clearColor" "ffff" false,
    ClearDepth "clearDepth" "f" false,
    ClearStencil "clearStencil" "i" false,
    ColorMask "colorMask" "uuuu" false,
    CompileShader "compileShader" "S" false,
    CopyTexImage "copyTexImage2D" "uiuiiiii" false,
    CopyTexSubImage "copyTexSubImage2D" "uiiiiiii" false,
    CullFace "cullFace" "u" false,
    DepthFunc "depthFunc" "u" false,
    DepthMask "depthMask" "u" false,
    DepthRange "depthRange" "ff" false,
    DetachShader "detachShader" "PS" false,
    Disable "disable" "u" false,
    DisableAttrib "disableVertexAttribArray" "u" false,
    DrawArrays "drawArrays" "uii" false,
    DrawElements "drawElements" "uiui" false,
    Enable "enable" "u" false,
    EnableAttrib "enableVertexAttribArray" "u" false,
    Flush "flush" "" false,
    FramebufferRenderbuffer "framebufferRenderbuffer" "uuuR" false,
    FramebufferTexture "framebufferTexture2D" "uuuTi" false,
    FrontFace "frontFace" "u" false,
    GenerateMipmap "generateMipmap" "u" false,
    Hint "hint" "uu" false,
    LineWidth "lineWidth" "f" false,
    LinkProgram "linkProgram" "P" false,
    PolygonOffset "polygonOffset" "ff" false,
    RenderbufferStorage "renderbufferStorage" "uuii" false,
    SampleCoverage "sampleCoverage" "fu" false,
    Scissor "scissor" "iiii" false,
    StencilFunc "stencilFunc" "uiu" false,
    StencilFuncSeparate "stencilFuncSeparate" "uuiu" false,
    StencilMask "stencilMask" "u" false,
    StencilMaskSeparate "stencilMaskSeparate" "uu" false,
    StencilOp "stencilOp" "uuu" false,
    StencilOpSeparate "stencilOpSeparate" "uuuu" false,
    TexParameterf "texParameterf" "uuf" false,
    TexParameteri "texParameteri" "uui" false,
    Uniform1f "uniform1f" "Lf" false,
    Uniform2f "uniform2f" "Lff" false,
    Uniform3f "uniform3f" "Lfff" false,
    Uniform4f "uniform4f" "Lffff" false,
    Uniform1i "uniform1i" "Li" false,
    Uniform2i "uniform2i" "Lii" false,
    Uniform3i "uniform3i" "Liii" false,
    Uniform4i "uniform4i" "Liiii" false,
    UseProgram "useProgram" "P" false,
    ValidateProgram "validateProgram" "P" false,
    Attrib1f "vertexAttrib1f" "uf" false,
    Attrib2f "vertexAttrib2f" "uff" false,
    Attrib3f "vertexAttrib3f" "ufff" false,
    Attrib4f "vertexAttrib4f" "uffff" false,
    AttribPointer "vertexAttribPointer" "uiuuii" false,
    Viewport "viewport" "iiii" false,
    BlitFramebuffer "blitFramebuffer" "iiiiiiiiuu" true,
    FramebufferLayer "framebufferTextureLayer" "uuTii" true,
    ReadBuffer "readBuffer" "u" true,
    RenderbufferSamples "renderbufferStorageMultisample" "uiuii" true,
    TexStorage2D "texStorage2D" "uiuii" true,
    TexStorage3D "texStorage3D" "uiuiii" true,
    CopyTexSubImage3D "copyTexSubImage3D" "uiiiiiiii" true,
    Uniform1ui "uniform1ui" "Lu" true,
    Uniform2ui "uniform2ui" "Luu" true,
    Uniform3ui "uniform3ui" "Luuu" true,
    Uniform4ui "uniform4ui" "Luuuu" true,
    AttribI4i "vertexAttribI4i" "uiiii" true,
    AttribI4ui "vertexAttribI4ui" "uuuuu" true,
    AttribIPointer "vertexAttribIPointer" "uiuii" true,
    AttribDivisor "vertexAttribDivisor" "uu" true,
    DrawArraysInstanced "drawArraysInstanced" "uiii" true,
    DrawElementsInstanced "drawElementsInstanced" "uiuii" true,
    DrawRangeElements "drawRangeElements" "uuuiui" true,
    ClearBufferfi "clearBufferfi" "uifi" true,
    BeginQuery "beginQuery" "uQ" true,
    EndQuery "endQuery" "u" true,
    BindSampler "bindSampler" "uM" true,
    SamplerParameteri "samplerParameteri" "Mui" true,
    SamplerParameterf "samplerParameterf" "Muf" true,
    BindTransformFeedback "bindTransformFeedback" "uX" true,
    BeginTransformFeedback "beginTransformFeedback" "u" true,
    EndTransformFeedback "endTransformFeedback" "" true,
    PauseTransformFeedback "pauseTransformFeedback" "" true,
    ResumeTransformFeedback "resumeTransformFeedback" "" true,
    BindBufferBase "bindBufferBase" "uuB" true,
    BindBufferRange "bindBufferRange" "uuBii" true,
    BlockBinding "uniformBlockBinding" "Puu" true,
    CopyBufferData "copyBufferSubData" "uuiii" true,
    BindVertexArray "bindVertexArray" "V" true,
}

/// The letters of the objects. The place of one is its kind.
pub const OBJECTS: &str = "BTFRPSVQMX";

/// Commands that are more than one function, and questions. What follows each
/// is written where the page says it. These begin where the simple ones never
/// get to.
#[rustfmt::skip]
pub mod more {
    /// The context that the next commands are for.
    pub const USE: u16 = 1000;
    pub const BEGIN: u16 = 1001;
    pub const SIZE: u16 = 1002;
    pub const END: u16 = 1003;
    pub const CREATE: u16 = 1004;
    pub const DELETE: u16 = 1005;
    pub const SOURCE: u16 = 1006;
    pub const BIND_ATTRIB: u16 = 1007;
    pub const BUFFER_DATA: u16 = 1008;
    pub const BUFFER_SUB_DATA: u16 = 1009;
    pub const TEX_IMAGE: u16 = 1010;
    pub const TEX_COMPRESSED: u16 = 1011;
    pub const UNIFORMS: u16 = 1012;
    pub const DRAW_BUFFERS: u16 = 1013;
    pub const CLEAR_BUFFER: u16 = 1014;
    pub const VARYINGS: u16 = 1015;
    pub const UNPACK: u16 = 1016;
    // Questions.
    pub const ERROR: u16 = 1100;
    pub const VALUE: u16 = 1101;
    pub const SHADER: u16 = 1102;
    pub const PROGRAM: u16 = 1103;
    pub const PIXELS: u16 = 1104;
    pub const IS_COMPLETE: u16 = 1105;
    pub const OF_OBJECT: u16 = 1106;
    pub const UNIFORM: u16 = 1107;
    pub const BUFFER_READ: u16 = 1108;
    pub const PICTURE: u16 = 1109;
    pub const SURFACE: u16 = 1110;
    pub const FINISH: u16 = 1111;
}

/// Writes commands and answers.
#[derive(Default)]
pub struct Words(pub Vec<u8>);
impl Words {
    pub fn op(&mut self, n: u16) -> &mut Self {
        self.0.extend(n.to_le_bytes());
        self
    }
    pub fn u(&mut self, n: u32) -> &mut Self {
        self.0.extend(n.to_le_bytes());
        self
    }
    pub fn i(&mut self, n: i32) -> &mut Self {
        self.0.extend(n.to_le_bytes());
        self
    }
    pub fn f(&mut self, n: f32) -> &mut Self {
        self.0.extend(n.to_le_bytes());
        self
    }
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.u(b.len() as u32);
        self.0.extend(b);
        self
    }
}
/// Reads them. Past the end there are only zeros.
pub struct Reader<'a>(pub &'a [u8]);
impl<'a> Reader<'a> {
    pub fn is_over(&self) -> bool {
        self.0.is_empty()
    }
    fn four(&mut self) -> [u8; 4] {
        match self.0.split_first_chunk::<4>() {
            Some((n, rest)) => {
                self.0 = rest;
                *n
            }
            None => {
                self.0 = &[];
                [0; 4]
            }
        }
    }
    pub fn op(&mut self) -> Option<u16> {
        let (n, rest) = self.0.split_first_chunk::<2>()?;
        self.0 = rest;
        Some(u16::from_le_bytes(*n))
    }
    pub fn u(&mut self) -> u32 {
        u32::from_le_bytes(self.four())
    }
    pub fn i(&mut self) -> i32 {
        i32::from_le_bytes(self.four())
    }
    pub fn f(&mut self) -> f32 {
        f32::from_le_bytes(self.four())
    }
    pub fn bytes(&mut self) -> &'a [u8] {
        let n = (self.u() as usize).min(self.0.len());
        let (b, rest) = self.0.split_at(n);
        self.0 = rest;
        b
    }
    pub fn text(&mut self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
}

/// How many bytes one point has in a format of a type. `None` for what is not
/// known.
pub fn point(format: u32, ty: u32) -> Option<usize> {
    let parts = match format {
        0x1903 | 0x8D94 | 0x1902 | 0x1906 | 0x1909 => 1,
        0x8227 | 0x8228 | 0x190A => 2,
        0x1907 | 0x8D98 | 0x8C40 => 3,
        0x1908 | 0x8D99 | 0x8C42 => 4,
        0x84F9 => 1,
        _ => return None,
    };
    Some(match ty {
        0x1400 | 0x1401 => parts,
        0x1402 | 0x1403 | 0x140B | 0x8D61 => parts * 2,
        0x1404..=0x1406 => parts * 4,
        0x8033 | 0x8034 | 0x8363 => 2,
        0x8368 | 0x8C3B | 0x8C3E | 0x84FA => 4,
        0x8DAD => 8,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_and_past_the_end_there_is_nothing() {
        let mut w = Words::default();
        w.op(3).u(7).i(-2).f(0.5).bytes(b"abc");
        let mut r = Reader(&w.0);
        assert_eq!((r.op(), r.u(), r.i(), r.f()), (Some(3), 7, -2, 0.5));
        assert_eq!((r.bytes(), r.is_over()), (&b"abc"[..], true));
        assert_eq!((r.op(), r.u(), r.bytes()), (None, 0, &b""[..]));
        // A length that lies.
        assert_eq!(Reader(&[255, 255, 255, 255, 1]).bytes(), [1]);
    }
    #[test]
    fn each_simple_command_has_its_number() {
        for (n, s) in SIMPLE.iter().enumerate() {
            assert_eq!(s.0 as usize, n);
            let known = |c| "uifL".contains(c) || OBJECTS.contains(c);
            assert!(s.2.chars().all(known), "{}", s.1);
        }
        assert!(SIMPLE.len() < more::USE as usize);
    }
}
