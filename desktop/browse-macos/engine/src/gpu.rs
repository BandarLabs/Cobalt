//! Draws what the WebGL of one page asks for, with the graphics processor.
//!
//! Each page that wants this has a process of its own for it. Shaders are
//! programs of strangers which the system compiles, and what they read outside
//! of their own memory is at worst something else of the same page. The page
//! says what to do in the form of [`kobo_page::webgl::ops`].

#![allow(unsafe_code)]

#[allow(dead_code)]
mod gl;
mod shader;
#[cfg_attr(target_os = "linux", path = "gpu/egl.rs")]
mod system;

use gl::*;
use kobo_page::webgl::ops::{more, point, Reader, Simple, Words, OBJECTS, SIMPLE};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_void, CString};
use std::io::{Read, Write};
use std::ptr::null;

/// No more than this comes at once.
const MOST: usize = 1 << 30;
/// Objects of one kind.
const MANY: usize = 1 << 20;
const FRAMEBUFFER: u32 = 0x8D40;
const READ: u32 = 0x8CA8;
const DRAW: u32 = 0x8CA9;
const RENDERBUFFER: u32 = 0x8D41;
const COLOR: u32 = 0x8CE0;
const SCISSOR: u32 = 0x0C11;
const DISCARD: u32 = 0x8C89;
const INVALID_ENUM: u32 = 0x500;
const INVALID_OPERATION: u32 = 0x502;
const INVALID_VALUE: u32 = 0x501;
const OUT_OF_MEMORY: u32 = 0x505;
/// Points of a canvas along one side.
const SIDE: i32 = 8192;

/// The VALUE reply has 16 words. Only ask the driver for WebGL state of
/// known size. Format lists vary by driver and are handled by kobo-page.
fn value_width(kind: u32, what: u32) -> Option<usize> {
    let capability = matches!(
        what,
        0x0BE2 | 0x0B44 | 0x0B71 | 0x0BD0 | 0x8037 | 0x809E | 0x80A0 | SCISSOR | 0x0B90 | DISCARD
    );
    match (kind, what) {
        (1 | 3, _) if capability => Some(1),
        (0, 0x0B73 | 0x0B21 | 0x8038 | 0x2A00 | 0x80AA | 0x84FD | 0x84FF) => Some(1),
        (0, 0x0B12 | 0x0B70) | (1, 0x0D3A) => Some(2),
        (0, 0x8005 | 0x0C22) | (1, 0x0C23 | 0x0C10 | 0x0BA2) => Some(4),
        (2, 0x8A29 | 0x8A2A | 0x8C84 | 0x8C85) => Some(1),
        // Depth, stencil, blend, sample, draw buffer and transform feedback state.
        (
            1,
            0x0B45
            | 0x0B46
            | 0x0B72
            | 0x0B74
            | 0x0B91..=0x0B98
            | 0x8800..=0x8803
            | 0x8CA3..=0x8CA5
            | 0x8009
            | 0x883D
            | 0x80C8..=0x80CB
            | 0x80AB
            | 0x0C02
            | 0x8825..=0x8834
            | 0x8E23
            | 0x8E24
            | 0x8B8B,
        ) => Some(1),
        // Limits.
        (
            1,
            0x0D33
            | 0x8073
            | 0x80E8
            | 0x80E9
            | 0x84E8
            | 0x851C
            | 0x8824
            | 0x8869
            | 0x8872
            | 0x88FF
            | 0x8904
            | 0x8905
            | 0x8A2B
            | 0x8A2D..=0x8A31
            | 0x8A33
            | 0x8A34
            | 0x8B49..=0x8B4D
            | 0x8C80
            | 0x8C8A
            | 0x8C8B
            | 0x8CDF
            | 0x8D57
            | 0x8DFB..=0x8DFD
            | 0x9122
            | 0x9125,
        ) => Some(1),
        _ => None,
    }
}

pub fn run() {
    let (mut from, mut to) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut desk = Desk::default();
    let mut body = Vec::new();
    loop {
        // How long it is, and whether there is to be an answer.
        let mut head = [0; 5];
        if from.read_exact(&mut head).is_err() {
            return;
        }
        let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if size > MOST {
            return;
        }
        body.resize(size, 0);
        if from.read_exact(&mut body).is_err() {
            return;
        }
        let answer = desk.does(&body);
        if body.capacity() > 32 << 20 {
            body = Vec::new();
        }
        if head[4] != 0 {
            let size = (answer.len() as u32).to_le_bytes();
            if to.write_all(&size).is_err() || to.write_all(&answer).is_err() || to.flush().is_err()
            {
                return;
            }
        }
    }
}

#[derive(Default)]
struct Desk {
    all: HashMap<u32, Drawing>,
    now: u32,
}
impl Desk {
    fn does(&mut self, body: &[u8]) -> Vec<u8> {
        let mut r = Reader(body);
        let mut out = Words::default();
        while let Some(op) = r.op() {
            match op {
                more::USE => {
                    self.now = r.u();
                    if let Some(d) = self.all.get(&self.now) {
                        d.context.use_it();
                    }
                }
                more::BEGIN => {
                    let how = [r.i(), r.i(), r.i(), r.i(), r.i(), r.i()];
                    if let Some(d) = Drawing::new(how) {
                        self.all.insert(self.now, d);
                        out.u(1);
                    } else {
                        out.u(0);
                    }
                }
                more::END => {
                    self.all.remove(&self.now);
                }
                _ => {
                    let Some(d) = self.all.get_mut(&self.now) else {
                        return out.0;
                    };
                    match SIMPLE.get(usize::from(op)) {
                        Some(s) => d.simple(s.0, &mut r),
                        // Whoever writes this has lost its way.
                        None if !d.special(op, &mut r, &mut out) => return out.0,
                        None => {}
                    }
                }
            }
        }
        out.0
    }
}

/// Where a canvas is drawn. With smoothed edges there are several points for
/// each one, which come together in a second place.
#[derive(Default)]
struct Sheet {
    draw: u32,
    color: u32,
    depth: u32,
    plain: u32,
    plain_color: u32,
    /// The right way up.
    out: u32,
    out_color: u32,
}

/// One canvas with all that belongs to it.
struct Drawing {
    context: system::Context,
    size: [i32; 2],
    alpha: bool,
    smooth: bool,
    is_deep: bool,
    keeps: bool,
    two: bool,
    sheet: Sheet,
    surfaces: system::Surfaces,
    names: [Vec<u32>; 10],
    /// Whether a shader is one of points in space, and in the first language.
    shaders: HashMap<u32, (bool, bool)>,
    /// Programs with a shader in the first language.
    first: HashSet<u32>,
    swizzled: HashSet<(u32, i32)>,
    errors: Vec<u32>,
    unpack: [i32; 6],
    // What is set back after something of our own was drawn.
    bound: [u32; 2],
    clear: ([f32; 4], f32, i32),
    masks: ([u8; 4], u8, [u32; 2]),
    cuts: bool,
    discards: bool,
}

fn kind_of(letter: char) -> usize {
    OBJECTS.find(letter).unwrap_or(0)
}
fn number(what: u32) -> i32 {
    let mut n = [0; 16];
    unsafe { glGetIntegerv(what, n.as_mut_ptr()) };
    n[0]
}
/// Which texture a side of a cube belongs to.
fn whole(target: u32) -> u32 {
    match target {
        0x8515..=0x851A => 0x8513,
        _ => target,
    }
}
fn log(
    id: u32,
    long: u32,
    of: impl Fn(u32, u32, *mut i32),
    read: impl Fn(u32, i32, *mut i32, *mut i8),
) -> String {
    let mut n = 0;
    of(id, long, &mut n);
    let mut text = vec![0u8; n.clamp(0, 1 << 20) as usize + 1];
    let mut got = 0;
    read(id, text.len() as i32, &mut got, text.as_mut_ptr().cast());
    text.truncate(got.max(0) as usize);
    String::from_utf8_lossy(&text).into_owned()
}

impl Drawing {
    fn new([w, h, alpha, smooth, how, two]: [i32; 6]) -> Option<Drawing> {
        let context = system::Context::new()?;
        context.use_it();
        let mut d = Drawing {
            context,
            size: [0, 0],
            alpha: alpha != 0,
            smooth: smooth != 0,
            is_deep: how & 1 != 0,
            keeps: how & 2 != 0,
            two: two != 0,
            sheet: Sheet::default(),
            surfaces: system::Surfaces::default(),
            names: Default::default(),
            shaders: HashMap::new(),
            first: HashSet::new(),
            swizzled: HashSet::new(),
            errors: Vec::new(),
            unpack: [4, 0, 0, 0, 0, 0],
            bound: [0; 2],
            clear: ([0.0; 4], 1.0, 0),
            masks: ([1; 4], 1, [!0; 2]),
            cuts: false,
            discards: false,
        };
        unsafe {
            let mut own = 0;
            // There has to be one, and pages know it as none.
            glGenVertexArrays(1, &mut own);
            glBindVertexArray(own);
            d.names[kind_of('V')].push(own);
            glEnable(0x8642); // points as large as a shader says
            glEnable(0x884F); // cubes without seams
            if d.two {
                glEnable(0x8F9D); // strips that begin anew
            }
            glPixelStorei(0x0CF5, 1);
            glPixelStorei(0x0D05, 1);
            let s = &mut d.sheet;
            for f in [&mut s.draw, &mut s.plain, &mut s.out] {
                glGenFramebuffers(1, f);
            }
            for r in [
                &mut s.color,
                &mut s.depth,
                &mut s.plain_color,
                &mut s.out_color,
            ] {
                glGenRenderbuffers(1, r);
            }
        }
        d.bound = [d.sheet.draw; 2];
        d.resize([w, h]);
        unsafe {
            glViewport(0, 0, d.size[0], d.size[1]);
            glScissor(0, 0, d.size[0], d.size[1]);
        }
        Some(d)
    }
    /// Gives the canvas so many points, all of them clear.
    fn resize(&mut self, size: [i32; 2]) {
        let [w, h] = size.map(|n| n.clamp(1, SIDE));
        self.size = [w, h];
        let color = if self.alpha { 0x8058 } else { 0x8051 };
        let s = &self.sheet;
        unsafe {
            let kept = number(0x8CA7) as u32;
            let make = |r: u32, format: u32, samples: i32| {
                glBindRenderbuffer(RENDERBUFFER, r);
                match samples {
                    0 => glRenderbufferStorage(RENDERBUFFER, format, w, h),
                    n => glRenderbufferStorageMultisample(RENDERBUFFER, n, format, w, h),
                }
            };
            let samples = if self.smooth { 4 } else { 0 };
            make(s.color, color, samples);
            if self.is_deep {
                make(s.depth, 0x88F0, samples);
            }
            if self.smooth {
                make(s.plain_color, color, 0);
            }
            make(s.out_color, 0x8058, 0);
            for (f, c, deep) in [
                (s.draw, s.color, self.is_deep),
                (
                    s.plain,
                    if self.smooth { s.plain_color } else { s.color },
                    false,
                ),
                (s.out, s.out_color, false),
            ] {
                glBindFramebuffer(FRAMEBUFFER, f);
                glFramebufferRenderbuffer(FRAMEBUFFER, COLOR, RENDERBUFFER, c);
                if deep {
                    glFramebufferRenderbuffer(FRAMEBUFFER, 0x821A, RENDERBUFFER, s.depth);
                }
            }
            glBindRenderbuffer(RENDERBUFFER, kept);
        }
        self.wipe();
    }
    /// Makes the canvas clear.
    fn wipe(&mut self) {
        let last = [0.0, 0.0, 0.0, if self.alpha { 0.0 } else { 1.0 }];
        unsafe {
            glBindFramebuffer(DRAW, self.sheet.draw);
            glDisable(SCISSOR);
            glDisable(DISCARD);
            glColorMask(1, 1, 1, 1);
            glDepthMask(1);
            glStencilMask(!0);
            glClearColor(last[0], last[1], last[2], last[3]);
            glClearDepth(1.0);
            glClearStencil(0);
            glClear(0x4000 | if self.is_deep { 0x500 } else { 0 });
        }
        self.sets_back();
    }
    /// Everything is as the page has left it.
    fn sets_back(&self) {
        unsafe {
            let ([r, g, b, a], depth, stencil) = self.clear;
            glClearColor(r, g, b, a);
            glClearDepth(depth.into());
            glClearStencil(stencil);
            let ([r, g, b, a], deep, [front, back]) = self.masks;
            glColorMask(r, g, b, a);
            glDepthMask(deep);
            glStencilMaskSeparate(0x404, front);
            glStencilMaskSeparate(0x405, back);
            if self.cuts {
                glEnable(SCISSOR);
            }
            if self.discards {
                glEnable(DISCARD);
            }
            glBindFramebuffer(DRAW, self.bound[0]);
            glBindFramebuffer(READ, self.bound[1]);
        }
    }
    /// One place after the other gets the picture of the canvas: that where it
    /// has one point for each, and, the right way up, another.
    fn brings_out(&mut self, to: Option<u32>) {
        let ([w, h], s) = (self.size, &self.sheet);
        unsafe {
            glDisable(SCISSOR);
            if self.smooth {
                glBindFramebuffer(READ, s.draw);
                glBindFramebuffer(DRAW, s.plain);
                glBlitFramebuffer(0, 0, w, h, 0, 0, w, h, 0x4000, 0x2600);
            }
            if let Some(to) = to {
                glBindFramebuffer(READ, s.plain);
                glBindFramebuffer(DRAW, to);
                glBlitFramebuffer(0, 0, w, h, 0, h, w, 0, 0x4000, 0x2600);
            }
        }
        self.sets_back();
    }
    /// Reads from the canvas have to come from where it has one point for each.
    fn reads(&mut self, what: impl FnOnce()) {
        let is_own = self.bound[1] == self.sheet.draw && self.smooth;
        if is_own {
            self.brings_out(None);
            unsafe { glBindFramebuffer(READ, self.sheet.plain) };
        }
        what();
        if is_own {
            unsafe { glBindFramebuffer(READ, self.bound[1]) };
        }
    }
    fn name(&self, letter: char, id: u32) -> u32 {
        let of = &self.names[kind_of(letter)];
        of.get(id as usize).copied().unwrap_or(0)
    }
    fn fails(&mut self, why: u32) {
        if !self.errors.contains(&why) {
            self.errors.push(why);
        }
    }
    /// Whether the canvas itself is what a target stands for, whose parts no
    /// page may exchange.
    fn is_own(&self, target: u32) -> bool {
        self.bound[usize::from(target == READ)] == self.sheet.draw
    }
    /// Before indices are read: without a buffer the system would take their
    /// place in it for one in our own memory.
    fn has_indices(&mut self, ty: u32) -> bool {
        if number(0x8895) == 0 {
            self.fails(INVALID_OPERATION);
            return false;
        }
        self.begins_anew(ty);
        true
    }
    fn begins_anew(&self, ty: u32) {
        if self.two {
            let last = match ty {
                0x1401 => 0xFF,
                0x1403 => 0xFFFF,
                _ => !0,
            };
            unsafe { glPrimitiveRestartIndex(last) };
        }
    }

    fn simple(&mut self, what: Simple, r: &mut Reader) {
        use Simple::*;
        let at = |n: i32| n.max(0) as usize as *const c_void;
        // A size that is less than nothing is left for the system to refuse.
        let long = |n: i32| n as isize;
        unsafe {
            match what {
                ActiveTexture => glActiveTexture(r.u()),
                AttachShader => {
                    let (p, s) = (r.u(), r.u());
                    if self.shaders.get(&s).is_some_and(|s| s.1) {
                        self.first.insert(p);
                    }
                    glAttachShader(self.name('P', p), self.name('S', s));
                }
                BindBuffer => glBindBuffer(r.u(), self.name('B', r.u())),
                BindFramebuffer => {
                    let (target, id) = (r.u(), r.u());
                    let f = if id == 0 {
                        self.sheet.draw
                    } else {
                        self.name('F', id)
                    };
                    if target != READ {
                        self.bound[0] = f;
                    }
                    if target != DRAW {
                        self.bound[1] = f;
                    }
                    glBindFramebuffer(target, f);
                }
                BindRenderbuffer => glBindRenderbuffer(r.u(), self.name('R', r.u())),
                BindTexture => glBindTexture(r.u(), self.name('T', r.u())),
                BlendColor => glBlendColor(r.f(), r.f(), r.f(), r.f()),
                BlendEquation => glBlendEquation(r.u()),
                BlendEquationSeparate => glBlendEquationSeparate(r.u(), r.u()),
                BlendFunc => glBlendFunc(r.u(), r.u()),
                BlendFuncSeparate => glBlendFuncSeparate(r.u(), r.u(), r.u(), r.u()),
                Clear => glClear(r.u()),
                ClearColor => {
                    let c = [r.f(), r.f(), r.f(), r.f()];
                    self.clear.0 = c;
                    glClearColor(c[0], c[1], c[2], c[3]);
                }
                ClearDepth => {
                    self.clear.1 = r.f();
                    glClearDepth(self.clear.1.into());
                }
                ClearStencil => {
                    self.clear.2 = r.i();
                    glClearStencil(self.clear.2);
                }
                ColorMask => {
                    let m = [r.u(), r.u(), r.u(), r.u()].map(|n| u8::from(n != 0));
                    self.masks.0 = m;
                    glColorMask(m[0], m[1], m[2], m[3]);
                }
                CompileShader => glCompileShader(self.name('S', r.u())),
                CopyTexImage => {
                    let (target, level, inner) = (r.u(), r.i(), r.u());
                    let (x, y, w, h, border) = (r.i(), r.i(), r.i(), r.i(), r.i());
                    let (inner, swizzle) = self.inner(inner, 0, 0x1401);
                    self.reads(|| glCopyTexImage2D(target, level, inner, x, y, w, h, border));
                    self.turns(target, level, swizzle);
                }
                CopyTexSubImage => {
                    let (t, l, a, b) = (r.u(), r.i(), r.i(), r.i());
                    let (x, y, w, h) = (r.i(), r.i(), r.i(), r.i());
                    self.reads(|| glCopyTexSubImage2D(t, l, a, b, x, y, w, h));
                }
                CopyTexSubImage3D => {
                    let (t, l, a, b, c) = (r.u(), r.i(), r.i(), r.i(), r.i());
                    let (x, y, w, h) = (r.i(), r.i(), r.i(), r.i());
                    self.reads(|| glCopyTexSubImage3D(t, l, a, b, c, x, y, w, h));
                }
                CullFace => glCullFace(r.u()),
                DepthFunc => glDepthFunc(r.u()),
                DepthMask => {
                    self.masks.1 = u8::from(r.u() != 0);
                    glDepthMask(self.masks.1);
                }
                DepthRange => glDepthRange(r.f().into(), r.f().into()),
                DetachShader => glDetachShader(self.name('P', r.u()), self.name('S', r.u())),
                Disable => {
                    let what = r.u();
                    self.cuts &= what != SCISSOR;
                    self.discards &= what != DISCARD;
                    glDisable(what);
                }
                Enable => {
                    let what = r.u();
                    self.cuts |= what == SCISSOR;
                    self.discards |= what == DISCARD;
                    glEnable(what);
                }
                DisableAttrib => glDisableVertexAttribArray(r.u()),
                EnableAttrib => glEnableVertexAttribArray(r.u()),
                DrawArrays => glDrawArrays(r.u(), r.i(), r.i()),
                DrawArraysInstanced => glDrawArraysInstanced(r.u(), r.i(), r.i(), r.i()),
                DrawElements => {
                    let (mode, n, ty, from) = (r.u(), r.i(), r.u(), r.i());
                    if self.has_indices(ty) {
                        glDrawElements(mode, n, ty, at(from));
                    }
                }
                DrawElementsInstanced => {
                    let (mode, n, ty, from, times) = (r.u(), r.i(), r.u(), r.i(), r.i());
                    if self.has_indices(ty) {
                        glDrawElementsInstanced(mode, n, ty, at(from), times);
                    }
                }
                DrawRangeElements => {
                    let (mode, _, _) = (r.u(), r.u(), r.u());
                    let (n, ty, from) = (r.i(), r.u(), r.i());
                    if self.has_indices(ty) {
                        glDrawElements(mode, n, ty, at(from));
                    }
                }
                Flush => glFlush(),
                FramebufferRenderbuffer => {
                    let (target, at, kind, id) = (r.u(), r.u(), r.u(), r.u());
                    if self.is_own(target) {
                        return self.fails(INVALID_OPERATION);
                    }
                    glFramebufferRenderbuffer(target, at, kind, self.name('R', id));
                }
                FramebufferTexture => {
                    let (target, at, kind, id, level) = (r.u(), r.u(), r.u(), r.u(), r.i());
                    if self.is_own(target) {
                        return self.fails(INVALID_OPERATION);
                    }
                    glFramebufferTexture2D(target, at, kind, self.name('T', id), level);
                }
                FramebufferLayer => {
                    let (target, at, id, level, layer) = (r.u(), r.u(), r.u(), r.i(), r.i());
                    if self.is_own(target) {
                        return self.fails(INVALID_OPERATION);
                    }
                    glFramebufferTextureLayer(target, at, self.name('T', id), level, layer);
                }
                FrontFace => glFrontFace(r.u()),
                GenerateMipmap => glGenerateMipmap(r.u()),
                Hint => {
                    let (what, how) = (r.u(), r.u());
                    // The other one is gone from this version.
                    if what == 0x8B8B {
                        glHint(what, how);
                    }
                }
                LineWidth => match r.f() {
                    w if w > 0.0 => glLineWidth(1.0),
                    _ => self.fails(INVALID_VALUE),
                },
                LinkProgram => glLinkProgram(self.name('P', r.u())),
                PolygonOffset => glPolygonOffset(r.f(), r.f()),
                RenderbufferStorage => {
                    glRenderbufferStorage(r.u(), stored(r.u()), r.i(), r.i());
                }
                RenderbufferSamples => {
                    let (t, n, format, w, h) = (r.u(), r.i(), r.u(), r.i(), r.i());
                    glRenderbufferStorageMultisample(t, n, stored(format), w, h);
                }
                SampleCoverage => glSampleCoverage(r.f(), u8::from(r.u() != 0)),
                Scissor => glScissor(r.i(), r.i(), r.i(), r.i()),
                StencilFunc => glStencilFunc(r.u(), r.i(), r.u()),
                StencilFuncSeparate => glStencilFuncSeparate(r.u(), r.u(), r.i(), r.u()),
                StencilMask => {
                    self.masks.2 = [r.u(); 2];
                    glStencilMask(self.masks.2[0]);
                }
                StencilMaskSeparate => {
                    let (face, mask) = (r.u(), r.u());
                    if face != 0x405 {
                        self.masks.2[0] = mask;
                    }
                    if face != 0x404 {
                        self.masks.2[1] = mask;
                    }
                    glStencilMaskSeparate(face, mask);
                }
                StencilOp => glStencilOp(r.u(), r.u(), r.u()),
                StencilOpSeparate => glStencilOpSeparate(r.u(), r.u(), r.u(), r.u()),
                TexParameterf => glTexParameterf(r.u(), r.u(), r.f()),
                TexParameteri => glTexParameteri(r.u(), r.u(), r.i()),
                Uniform1f => glUniform1f(r.i(), r.f()),
                Uniform2f => glUniform2f(r.i(), r.f(), r.f()),
                Uniform3f => glUniform3f(r.i(), r.f(), r.f(), r.f()),
                Uniform4f => glUniform4f(r.i(), r.f(), r.f(), r.f(), r.f()),
                Uniform1i => glUniform1i(r.i(), r.i()),
                Uniform2i => glUniform2i(r.i(), r.i(), r.i()),
                Uniform3i => glUniform3i(r.i(), r.i(), r.i(), r.i()),
                Uniform4i => glUniform4i(r.i(), r.i(), r.i(), r.i(), r.i()),
                Uniform1ui => glUniform1ui(r.i(), r.u()),
                Uniform2ui => glUniform2ui(r.i(), r.u(), r.u()),
                Uniform3ui => glUniform3ui(r.i(), r.u(), r.u(), r.u()),
                Uniform4ui => glUniform4ui(r.i(), r.u(), r.u(), r.u(), r.u()),
                UseProgram => glUseProgram(self.name('P', r.u())),
                ValidateProgram => glValidateProgram(self.name('P', r.u())),
                Attrib1f => glVertexAttrib1f(r.u(), r.f()),
                Attrib2f => glVertexAttrib2f(r.u(), r.f(), r.f()),
                Attrib3f => glVertexAttrib3f(r.u(), r.f(), r.f(), r.f()),
                Attrib4f => glVertexAttrib4f(r.u(), r.f(), r.f(), r.f(), r.f()),
                AttribI4i => glVertexAttribI4i(r.u(), r.i(), r.i(), r.i(), r.i()),
                AttribI4ui => glVertexAttribI4ui(r.u(), r.u(), r.u(), r.u(), r.u()),
                AttribPointer => {
                    let (n, size, ty, norm) = (r.u(), r.i(), r.u(), u8::from(r.u() != 0));
                    let ty = if ty == 0x8D61 { 0x140B } else { ty };
                    glVertexAttribPointer(n, size, ty, norm, r.i(), at(r.i()));
                }
                AttribIPointer => {
                    glVertexAttribIPointer(r.u(), r.i(), r.u(), r.i(), at(r.i()));
                }
                AttribDivisor => glVertexAttribDivisor(r.u(), r.u()),
                Viewport => glViewport(r.i(), r.i(), r.i(), r.i()),
                BlitFramebuffer => {
                    let a = [r.i(), r.i(), r.i(), r.i()];
                    let b = [r.i(), r.i(), r.i(), r.i()];
                    let (what, how) = (r.u(), r.u());
                    // Colors come from where they are smooth already. The
                    // depths are only in the first place.
                    let blit = || {
                        glBlitFramebuffer(a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], what, how)
                    };
                    if what & 0x4000 != 0 {
                        self.reads(blit);
                    } else {
                        blit();
                    }
                }
                ReadBuffer => {
                    let what = r.u();
                    glReadBuffer(if what == 0x405 { COLOR } else { what });
                }
                TexStorage2D => glTexStorage2D(r.u(), r.i(), r.u(), r.i(), r.i()),
                TexStorage3D => glTexStorage3D(r.u(), r.i(), r.u(), r.i(), r.i(), r.i()),
                ClearBufferfi => glClearBufferfi(r.u(), r.i(), r.f(), r.i()),
                BeginQuery => glBeginQuery(samples(r.u()), self.name('Q', r.u())),
                EndQuery => glEndQuery(samples(r.u())),
                BindSampler => glBindSampler(r.u(), self.name('M', r.u())),
                SamplerParameteri => glSamplerParameteri(self.name('M', r.u()), r.u(), r.i()),
                SamplerParameterf => glSamplerParameterf(self.name('M', r.u()), r.u(), r.f()),
                BindTransformFeedback => glBindTransformFeedback(r.u(), self.name('X', r.u())),
                BeginTransformFeedback => glBeginTransformFeedback(r.u()),
                EndTransformFeedback => glEndTransformFeedback(),
                PauseTransformFeedback => glPauseTransformFeedback(),
                ResumeTransformFeedback => glResumeTransformFeedback(),
                BindBufferBase => glBindBufferBase(r.u(), r.u(), self.name('B', r.u())),
                BindBufferRange => {
                    let (target, n, id, from, size) = (r.u(), r.u(), r.u(), r.i(), r.i());
                    glBindBufferRange(target, n, self.name('B', id), long(from), long(size));
                }
                BlockBinding => glUniformBlockBinding(self.name('P', r.u()), r.u(), r.u()),
                CopyBufferData => {
                    let (from, to, a, b, n) = (r.u(), r.u(), r.i(), r.i(), r.i());
                    glCopyBufferSubData(from, to, long(a), long(b), long(n));
                }
                BindVertexArray => glBindVertexArray(self.name('V', r.u())),
            }
        }
    }

    /// The format that something is kept in, as this version wants to have it
    /// said, and how its parts are read if they are kept as others.
    fn inner(&self, inner: u32, format: u32, ty: u32) -> (u32, Option<[i32; 4]>) {
        const R: i32 = 0x1903;
        let size = match ty {
            0x1406 => 2,
            0x140B | 0x8D61 => 1,
            _ => 0,
        };
        let one = [0x8229, 0x822D, 0x822E][size];
        match inner {
            0x1906 => (one, Some([0, 0, 0, R])),
            0x1909 => (one, Some([R, R, R, 1])),
            0x190A => ([0x822B, 0x822F, 0x8230][size], Some([R, R, R, 0x1904])),
            0x1907 => ([0x8051, 0x881B, 0x8815][size], None),
            0x1908 => ([0x8058, 0x881A, 0x8814][size], None),
            0x8C40 => (0x8C41, None),
            0x8C42 => (0x8C43, None),
            0x84F9 => (0x88F0, None),
            0x1902 if format != 0 => {
                let of = match ty {
                    0x1403 => 0x81A5,
                    0x1406 => 0x8CAC,
                    _ => 0x81A6,
                };
                (of, None)
            }
            _ => (inner, None),
        }
    }
    /// Has the parts of a texture read in another order, or in the usual one
    /// again.
    fn turns(&mut self, target: u32, level: i32, how: Option<[i32; 4]>) {
        if level != 0 {
            return;
        }
        let target = whole(target);
        let binding = match target {
            0x0DE1 => 0x8069,
            0x8513 => 0x8514,
            0x806F => 0x806A,
            _ => 0x8C1D,
        };
        let key = (target, number(binding));
        let how = match how {
            Some(how) => {
                self.swizzled.insert(key);
                how
            }
            None if self.swizzled.remove(&key) => [0x1903, 0x1904, 0x1905, 0x1906],
            None => return,
        };
        for (n, part) in how.into_iter().enumerate() {
            unsafe { glTexParameteri(target, 0x8E42 + n as u32, part) };
        }
    }

    /// Does what is more than a call. False for what is not known.
    fn special(&mut self, op: u16, r: &mut Reader, out: &mut Words) -> bool {
        unsafe {
            match op {
                more::SIZE => self.resize([r.i(), r.i()]),
                more::CREATE => {
                    let (kind, id, what) = (r.u() as usize, r.u() as usize, r.u());
                    if kind >= self.names.len() || id >= MANY {
                        return false;
                    }
                    let mut n = 0;
                    match OBJECTS.as_bytes()[kind] {
                        b'B' => glGenBuffers(1, &mut n),
                        b'T' => glGenTextures(1, &mut n),
                        b'F' => glGenFramebuffers(1, &mut n),
                        b'R' => glGenRenderbuffers(1, &mut n),
                        b'P' => n = glCreateProgram(),
                        b'S' => {
                            n = glCreateShader(what);
                            self.shaders.insert(id as u32, (what == 0x8B31, true));
                        }
                        b'V' => glGenVertexArrays(1, &mut n),
                        b'Q' => glGenQueries(1, &mut n),
                        b'M' => glGenSamplers(1, &mut n),
                        _ => glGenTransformFeedbacks(1, &mut n),
                    }
                    let all = &mut self.names[kind];
                    if all.len() <= id {
                        all.resize(id + 1, 0);
                    }
                    all[id] = n;
                }
                more::DELETE => {
                    let (kind, id) = (r.u() as usize, r.u());
                    let known = self.names.get_mut(kind);
                    let Some(n) = known.and_then(|a| a.get_mut(id as usize)) else {
                        return true;
                    };
                    let n = std::mem::take(n);
                    match OBJECTS.as_bytes()[kind] {
                        b'B' => glDeleteBuffers(1, &n),
                        b'T' => {
                            self.swizzled.retain(|s| s.1 != n as i32);
                            glDeleteTextures(1, &n);
                        }
                        b'F' => {
                            glDeleteFramebuffers(1, &n);
                            for (i, target) in [DRAW, READ].into_iter().enumerate() {
                                if self.bound[i] == n {
                                    self.bound[i] = self.sheet.draw;
                                    glBindFramebuffer(target, self.sheet.draw);
                                }
                            }
                        }
                        b'R' => glDeleteRenderbuffers(1, &n),
                        b'P' => {
                            self.first.remove(&id);
                            glDeleteProgram(n);
                        }
                        b'S' => {
                            self.shaders.remove(&id);
                            glDeleteShader(n);
                        }
                        b'V' => {
                            glDeleteVertexArrays(1, &n);
                            if number(0x85B5) == 0 {
                                glBindVertexArray(self.name('V', 0));
                            }
                        }
                        b'Q' => glDeleteQueries(1, &n),
                        b'M' => glDeleteSamplers(1, &n),
                        _ => glDeleteTransformFeedbacks(1, &n),
                    }
                }
                more::SOURCE => {
                    let (id, text) = (r.u(), r.text());
                    let Some(s) = self.shaders.get_mut(&id) else {
                        return true;
                    };
                    s.1 = shader::is_first(&text);
                    let text = shader::translated(&text, s.0);
                    let (at, n) = (text.as_ptr().cast(), text.len() as i32);
                    glShaderSource(self.name('S', id), 1, &at, &n);
                }
                more::BIND_ATTRIB => {
                    let (id, n, name) = (r.u(), r.u(), r.text());
                    let first = self.first.contains(&id);
                    if let Ok(name) = CString::new(shader::known_as(&name, first)) {
                        glBindAttribLocation(self.name('P', id), n, name.as_ptr());
                    }
                }
                more::BUFFER_DATA => {
                    let (target, how, size, has) = (r.u(), r.u(), r.u() as usize, r.u() != 0);
                    let b = r.bytes();
                    if size > MOST {
                        self.fails(OUT_OF_MEMORY);
                    } else if has {
                        glBufferData(target, b.len() as isize, b.as_ptr().cast(), how);
                    } else {
                        let none = vec![0u8; size];
                        glBufferData(target, size as isize, none.as_ptr().cast(), how);
                    }
                }
                more::BUFFER_SUB_DATA => {
                    let (target, at, b) = (r.u(), r.i(), r.bytes());
                    glBufferSubData(target, at as isize, b.len() as isize, b.as_ptr().cast());
                }
                more::UNPACK => {
                    let (n, v) = (r.u() as usize, r.i());
                    if let Some(at) = self.unpack.get_mut(n) {
                        *at = v;
                    }
                }
                more::TEX_IMAGE => self.texture(r),
                more::TEX_COMPRESSED => {
                    let (is_part, target, level, format) = (r.u() != 0, r.u(), r.i(), r.u());
                    let (x, y, w, h, b) = (r.i(), r.i(), r.i(), r.i(), r.bytes());
                    let (n, at) = (b.len() as i32, b.as_ptr().cast());
                    if is_part {
                        glCompressedTexSubImage2D(target, level, x, y, w, h, format, n, at);
                    } else {
                        glCompressedTexImage2D(target, level, format, w, h, 0, n, at);
                        self.turns(target, level, None);
                    }
                }
                more::UNIFORMS => uniforms(r),
                more::DRAW_BUFFERS => {
                    let n = r.u().min(16);
                    let all: Vec<u32> = (0..n).map(|_| r.u()).collect();
                    let own = |b: &u32| if *b == 0x405 { COLOR } else { *b };
                    let all: Vec<u32> = all.iter().map(own).collect();
                    glDrawBuffers(all.len() as i32, all.as_ptr());
                }
                more::CLEAR_BUFFER => {
                    let (kind, what, n) = (r.u(), r.u(), r.i());
                    let v = [r.u(), r.u(), r.u(), r.u()];
                    match kind {
                        0 => glClearBufferfv(what, n, v.map(f32::from_bits).as_ptr()),
                        1 => glClearBufferiv(what, n, v.map(|n| n as i32).as_ptr()),
                        _ => glClearBufferuiv(what, n, v.as_ptr()),
                    }
                }
                more::VARYINGS => {
                    let (id, how, n) = (r.u(), r.u(), r.u().min(256));
                    let first = self.first.contains(&id);
                    let names: Vec<CString> = (0..n)
                        .filter_map(|_| CString::new(shader::known_as(&r.text(), first)).ok())
                        .collect();
                    let at: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
                    let p = self.name('P', id);
                    glTransformFeedbackVaryings(p, at.len() as i32, at.as_ptr(), how);
                }
                more::ERROR => {
                    let own = self.errors.pop();
                    out.u(own.unwrap_or_else(|| glGetError()));
                }
                more::FINISH => {
                    glFinish();
                    out.u(0);
                }
                more::VALUE => {
                    let (kind, what, at) = (r.u(), r.u(), r.u());
                    let (mut f, mut i) = ([0f32; 16], [0i32; 16]);
                    if value_width(kind, what).is_some_and(|width| width <= i.len()) {
                        match kind {
                            0 => glGetFloatv(what, f.as_mut_ptr()),
                            1 => glGetIntegerv(what, i.as_mut_ptr()),
                            2 => glGetIntegeri_v(what, at, i.as_mut_ptr()),
                            _ => i[0] = glIsEnabled(what).into(),
                        }
                    } else {
                        self.fails(INVALID_ENUM);
                    }
                    for n in 0..16 {
                        out.u(if kind == 0 {
                            f[n].to_bits()
                        } else {
                            i[n] as u32
                        });
                    }
                }
                more::OF_OBJECT => self.object(r, out),
                more::SHADER => {
                    let s = self.name('S', r.u());
                    let mut ok = 0;
                    glGetShaderiv(s, 0x8B81, &mut ok);
                    let l = log(
                        s,
                        0x8B84,
                        |a, b, c| glGetShaderiv(a, b, c),
                        |a, b, c, d| glGetShaderInfoLog(a, b, c, d),
                    );
                    out.i(ok).bytes(shader::named(&l).as_bytes());
                }
                more::PROGRAM => {
                    let id = r.u();
                    program(self.name('P', id), out);
                }
                more::IS_COMPLETE => {
                    out.u(glCheckFramebufferStatus(r.u()));
                }
                more::UNIFORM => {
                    let (id, at, kind, n) = (r.u(), r.i(), r.u(), r.u().min(16));
                    let p = self.name('P', id);
                    let (mut f, mut i, mut u) = ([0f32; 16], [0i32; 16], [0u32; 16]);
                    match kind {
                        0 => glGetUniformfv(p, at, f.as_mut_ptr()),
                        1 => glGetUniformiv(p, at, i.as_mut_ptr()),
                        _ => glGetUniformuiv(p, at, u.as_mut_ptr()),
                    }
                    for n in 0..n as usize {
                        out.u([f[n].to_bits(), i[n] as u32, u[n]][kind.min(2) as usize]);
                    }
                }
                more::BUFFER_READ => {
                    let (target, from, n) = (r.u(), r.i(), r.u() as usize);
                    let mut size = 0;
                    glGetBufferParameteriv(target, 0x8764, &mut size);
                    let has = usize::try_from(size.saturating_sub(from.max(0))).unwrap_or(0);
                    let mut b = vec![0u8; n.min(has)];
                    let to = b.as_mut_ptr().cast();
                    glGetBufferSubData(target, from.max(0) as isize, b.len() as isize, to);
                    out.bytes(&b);
                }
                more::PIXELS => self.pixels(r, out),
                more::PICTURE => {
                    // 2 is for what the window shows, as it was drawn for it.
                    let how = r.u();
                    let last = self.surfaces.last().filter(|_| how == 2);
                    if last.is_none() {
                        self.brings_out(Some(self.sheet.out));
                    }
                    let [w, h] = self.size;
                    let mut b = vec![0u8; w as usize * h as usize * 4];
                    glBindFramebuffer(READ, last.unwrap_or(self.sheet.out));
                    let pack = number(0x88ED) as u32;
                    glBindBuffer(0x88EB, 0);
                    glReadPixels(0, 0, w, h, 0x1908, 0x1401, b.as_mut_ptr().cast());
                    glBindBuffer(0x88EB, pack);
                    glBindFramebuffer(READ, self.bound[1]);
                    out.i(w).i(h).bytes(&b);
                    self.is_shown(how == 1);
                }
                more::SURFACE => {
                    let done = r.u() != 0;
                    let made = self.surfaces.next(&self.context, self.size);
                    if let Some((f, _)) = made {
                        self.brings_out(Some(f));
                        // Whoever shows it takes it as it is.
                        glFlush();
                    }
                    out.i(self.size[0])
                        .i(self.size[1])
                        .u(made.map_or(0, |m| m.1));
                    self.is_shown(done && made.is_some());
                }
                _ => return false,
            }
        }
        true
    }
    /// A canvas that somebody has seen is clear for the next picture, unless
    /// the page wants to go on with this one.
    fn is_shown(&mut self, is: bool) {
        if is && !self.keeps {
            self.wipe();
        }
    }

    /// `texImage` and `texSubImage`, in two dimensions and in three.
    fn texture(&mut self, r: &mut Reader) {
        let (is_part, deep) = (r.u() != 0, r.u() != 0);
        let (target, level, inner) = (r.u(), r.i(), r.u());
        let [x, y, z, w, h, d] = [r.i(), r.i(), r.i(), r.i(), r.i(), r.i()];
        let (format, ty) = (r.u(), r.u());
        // 0 for nothing, 1 for these bytes and 2 for a place in a buffer.
        let (mode, from, b) = (r.u(), r.i(), r.bytes());
        // The bytes are ours whatever is bound, and a place is in a buffer.
        let bound = number(0x88EF);
        if (mode == 2) != (bound != 0) {
            return self.fails(INVALID_OPERATION);
        }
        if w < 0 || h < 0 || d < 0 {
            return self.fails(INVALID_VALUE);
        }
        let (inner, swizzle) = self.inner(inner, format, ty);
        let given = match format {
            0x1906 | 0x1909 => 0x1903,
            0x190A => 0x8227,
            0x8C40 => 0x1907,
            0x8C42 => 0x1908,
            f => f,
        };
        let each = point(format, ty);
        let ty = if ty == 0x8D61 { 0x140B } else { ty };
        let all = [w, h, d].map(|n| n as usize);
        let all = all.iter().try_fold(1usize, |a, n| a.checked_mul(*n));
        let need = each.zip(all).and_then(|(e, n)| e.checked_mul(n));
        let empty;
        let at: *const c_void = match (mode, need) {
            (1, Some(n)) if b.len() >= n => b.as_ptr().cast(),
            (1, _) => return self.fails(INVALID_OPERATION),
            (2, _) => from.max(0) as usize as *const c_void,
            // Nothing that was there before is to be seen in it.
            (_, Some(n)) if !is_part && n > 0 && n <= 64 << 20 => {
                empty = vec![0u8; n];
                empty.as_ptr().cast()
            }
            _ => null(),
        };
        const STORE: [u32; 6] = [0x0CF5, 0x0CF2, 0x0CF3, 0x0CF4, 0x806E, 0x806D];
        let inside = inner as i32;
        unsafe {
            if mode == 2 {
                for (what, n) in STORE.into_iter().zip(self.unpack) {
                    glPixelStorei(what, n);
                }
            }
            match (is_part, deep) {
                (false, false) => {
                    glTexImage2D(target, level, inside, w, h, 0, given, ty, at);
                }
                (false, true) => glTexImage3D(target, level, inside, w, h, d, 0, given, ty, at),
                (true, false) => glTexSubImage2D(target, level, x, y, w, h, given, ty, at),
                (true, true) => glTexSubImage3D(target, level, x, y, z, w, h, d, given, ty, at),
            }
            if mode == 2 {
                for (what, n) in STORE.into_iter().zip([1, 0, 0, 0, 0, 0]) {
                    glPixelStorei(what, n);
                }
            }
        }
        if !is_part {
            self.turns(target, level, swizzle);
        }
    }
    /// `readPixels`, without a gap between the lines.
    fn pixels(&mut self, r: &mut Reader, out: &mut Words) {
        let [x, y, w, h] = [r.i(), r.i(), r.i(), r.i()];
        let (format, ty, into, at) = (r.u(), r.u(), r.u() != 0, r.i());
        let each = point(format, ty).unwrap_or(0);
        let all = w.max(0) as usize * h.max(0) as usize * each;
        if all > MOST {
            self.fails(OUT_OF_MEMORY);
            out.bytes(&[]);
            return;
        }
        let ty = if ty == 0x8D61 { 0x140B } else { ty };
        if into != (number(0x88ED) != 0) {
            self.fails(INVALID_OPERATION);
            out.bytes(&[]);
            return;
        }
        let mut b = vec![0u8; if into { 0 } else { all }];
        let to = match into {
            true => at.max(0) as usize as *mut c_void,
            false => b.as_mut_ptr().cast(),
        };
        if into || each > 0 {
            self.reads(|| unsafe { glReadPixels(x, y, w, h, format, ty, to) });
        }
        out.bytes(&b);
    }
    /// One number of an object that is bound, or that has a name.
    fn object(&mut self, r: &mut Reader, out: &mut Words) {
        let (kind, a, b, c) = (r.u(), r.u(), r.u(), r.u());
        let (mut i, mut f, mut u) = ([0i32; 16], [0f32; 16], [0u32; 16]);
        unsafe {
            match kind {
                0 => glGetBufferParameteriv(a, b, i.as_mut_ptr()),
                1 => glGetTexParameterfv(a, b, f.as_mut_ptr()),
                2 => glGetRenderbufferParameteriv(a, b, i.as_mut_ptr()),
                3 => glGetFramebufferAttachmentParameteriv(a, b, c, i.as_mut_ptr()),
                4 => glGetVertexAttribiv(a, b, i.as_mut_ptr()),
                5 => glGetVertexAttribfv(a, b, f.as_mut_ptr()),
                6 => glGetSamplerParameterfv(self.name('M', a), b, f.as_mut_ptr()),
                7 => glGetQueryObjectuiv(self.name('Q', a), b, u.as_mut_ptr()),
                _ => glGetInternalformativ(a, b, c, 16, i.as_mut_ptr()),
            }
        }
        for n in 0..16 {
            out.u(match kind {
                1 | 5 | 6 => f[n].to_bits(),
                7 => u[n],
                _ => i[n] as u32,
            });
        }
    }
}
impl Drop for Drawing {
    fn drop(&mut self) {
        self.context.use_it();
        self.surfaces = system::Surfaces::default();
    }
}

/// What a renderbuffer is kept in.
fn stored(format: u32) -> u32 {
    match format {
        0x84F9 | 0x8D48 => 0x88F0,
        0x8D62 => 0x8051,
        f => f,
    }
}
/// The other way to count is not there, and may be more exact than asked for.
fn samples(target: u32) -> u32 {
    if target == 0x8D6A {
        0x8C2F
    } else {
        target
    }
}

/// `uniform...v`: many at once.
fn uniforms(r: &mut Reader) {
    let (at, kind, turned) = (r.i(), r.u(), u8::from(r.u() != 0));
    let b = r.bytes();
    // They stand anywhere in the message, and are read as whole numbers.
    let all: Vec<u32> = b
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    let each = match kind {
        0..=11 => kind % 4 + 1,
        _ => (kind / 10 % 10) * (kind % 10),
    };
    let n = (all.len() / each.max(1) as usize) as i32;
    let (f, i, u) = (
        all.as_ptr().cast::<f32>(),
        all.as_ptr().cast::<i32>(),
        all.as_ptr(),
    );
    unsafe {
        match kind {
            0 => glUniform1fv(at, n, f),
            1 => glUniform2fv(at, n, f),
            2 => glUniform3fv(at, n, f),
            3 => glUniform4fv(at, n, f),
            4 => glUniform1iv(at, n, i),
            5 => glUniform2iv(at, n, i),
            6 => glUniform3iv(at, n, i),
            7 => glUniform4iv(at, n, i),
            8 => glUniform1uiv(at, n, u),
            9 => glUniform2uiv(at, n, u),
            10 => glUniform3uiv(at, n, u),
            11 => glUniform4uiv(at, n, u),
            122 => glUniformMatrix2fv(at, n, turned, f),
            133 => glUniformMatrix3fv(at, n, turned, f),
            144 => glUniformMatrix4fv(at, n, turned, f),
            123 => glUniformMatrix2x3fv(at, n, turned, f),
            124 => glUniformMatrix2x4fv(at, n, turned, f),
            132 => glUniformMatrix3x2fv(at, n, turned, f),
            134 => glUniformMatrix3x4fv(at, n, turned, f),
            142 => glUniformMatrix4x2fv(at, n, turned, f),
            143 => glUniformMatrix4x3fv(at, n, turned, f),
            _ => {}
        }
    }
}

/// All that a page can ask of a program, at once: it asks for most of it.
fn program(p: u32, out: &mut Words) {
    let get = |what: u32| {
        let mut n = 0;
        unsafe { glGetProgramiv(p, what, &mut n) };
        n
    };
    let text = |buf: &[u8], n: i32| {
        let n = (n.max(0) as usize).min(buf.len());
        String::from_utf8_lossy(&buf[..n]).into_owned()
    };
    let place = |name: &str| match CString::new(name) {
        Ok(n) => unsafe { glGetUniformLocation(p, n.as_ptr()) },
        Err(_) => -1,
    };
    let l = log(
        p,
        0x8B84,
        |a, b, c| unsafe { glGetProgramiv(a, b, c) },
        |a, b, c, d| unsafe { glGetProgramInfoLog(a, b, c, d) },
    );
    let ok = get(0x8B82);
    out.i(ok).i(get(0x8B83)).bytes(shader::named(&l).as_bytes());
    if ok == 0 {
        return;
    }
    let mut buf = vec![0u8; 1024];
    let (mut n, mut size, mut ty) = (0, 0, 0);
    let many = get(0x8B89).max(0) as u32;
    out.u(many);
    for i in 0..many {
        let to = buf.as_mut_ptr().cast();
        unsafe { glGetActiveAttrib(p, i, 1024, &mut n, &mut size, &mut ty, to) };
        let name = text(&buf, n);
        let at = CString::new(&*name).map_or(-1, |n| unsafe { glGetAttribLocation(p, n.as_ptr()) });
        out.bytes(shader::named(&name).as_bytes())
            .i(size)
            .u(ty)
            .i(at);
    }
    let many = get(0x8B86).max(0) as u32;
    out.u(many);
    for i in 0..many {
        let to = buf.as_mut_ptr().cast();
        unsafe { glGetActiveUniform(p, i, 1024, &mut n, &mut size, &mut ty, to) };
        let name = text(&buf, n);
        out.bytes(shader::named(&name).as_bytes()).i(size).u(ty);
        // The block it is in, its place there, and how far apart its parts are.
        for what in [0x8A3A, 0x8A3B, 0x8A3C, 0x8A3D, 0x8A3E] {
            let mut v = -1;
            unsafe { glGetActiveUniformsiv(p, 1, &i, what, &mut v) };
            out.i(v);
        }
        let base = name.strip_suffix("[0]").unwrap_or(&name);
        out.i(place(&name));
        let more = size.clamp(1, 4096);
        out.i(more - 1);
        for k in 1..more {
            out.i(place(&format!("{base}[{k}]")));
        }
    }
    let many = get(0x8A36).max(0) as u32;
    out.u(many);
    for i in 0..many {
        let to = buf.as_mut_ptr().cast();
        unsafe { glGetActiveUniformBlockName(p, i, 1024, &mut n, to) };
        out.bytes(shader::named(&text(&buf, n)).as_bytes());
        let of = |what: u32, room: usize| {
            let mut v = vec![0i32; room.max(1)];
            unsafe { glGetActiveUniformBlockiv(p, i, what, v.as_mut_ptr()) };
            v
        };
        // Its size, who refers to it, and what is in it.
        out.i(of(0x8A40, 1)[0])
            .i(of(0x8A44, 1)[0])
            .i(of(0x8A46, 1)[0]);
        let inside = of(0x8A42, 1)[0].clamp(0, 65_536);
        out.i(inside);
        for v in of(0x8A43, inside as usize).iter().take(inside as usize) {
            out.i(*v);
        }
    }
    let many = get(0x8C83).max(0) as u32;
    out.u(many);
    for i in 0..many {
        let to = buf.as_mut_ptr().cast();
        unsafe { glGetTransformFeedbackVarying(p, i, 1024, &mut n, &mut size, &mut ty, to) };
        out.bytes(shader::named(&text(&buf, n)).as_bytes())
            .i(size)
            .u(ty);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Simple::*;

    #[test]
    fn only_fixed_size_webgl_state_goes_to_the_driver() {
        assert_eq!(value_width(1, 0x0BA2), Some(4));
        assert_eq!(value_width(0, 0x0B70), Some(2));
        assert_eq!(value_width(2, 0x8A29), Some(1));
        assert_eq!(value_width(3, SCISSOR), Some(1));
        for kind in 0..=3 {
            for name in [0x86A3, 0x87FF, 0x8DF8, u32::MAX] {
                assert_eq!(value_width(kind, name), None);
            }
        }
        assert_eq!(value_width(2, 0x0BA2), None);
        assert_eq!(value_width(4, SCISSOR), None);
    }

    fn told(write: impl FnOnce(&mut Words)) -> Vec<u8> {
        let mut w = Words::default();
        w.op(more::USE).u(1);
        write(&mut w);
        w.0
    }
    /// Its name is known to the tests of the walls, which run it inside of them.
    #[test]
    fn a_shader_is_compiled_and_draws() {
        let mut d = Desk::default();
        let begun = told(|w| {
            w.op(more::BEGIN).i(8).i(8).i(1).i(0).i(0).i(0);
        });
        assert_eq!(d.does(&begun), 1u32.to_le_bytes());
        // Another one each time, so that none comes out of a cache.
        let now = std::time::SystemTime::now();
        let now = now.duration_since(std::time::UNIX_EPOCH).unwrap();
        let other = format!("{}.5", now.subsec_nanos());
        let vertex = b"attribute vec2 p; void main() { gl_Position = vec4(p, 0, 1); }";
        let colors = format!(
            "precision highp float; void main() {{
                gl_FragColor = {other} < 0. ? vec4(0) : vec4(1., gl_FragCoord.x < 4. ? 1. : 0., 0., 1.); }}"
        );
        let (kind, all) = (kind_of('S') as u32, 0x8892);
        let picture = d.does(&told(|w| {
            w.op(more::CREATE).u(kind).u(1).u(0x8B31);
            w.op(more::CREATE).u(kind).u(2).u(0x8B30);
            w.op(more::CREATE).u(kind_of('P') as u32).u(3).u(0);
            w.op(more::CREATE).u(kind_of('B') as u32).u(4).u(0);
            w.op(more::SOURCE).u(1).bytes(vertex);
            w.op(more::SOURCE).u(2).bytes(colors.as_bytes());
            for n in [1, 2] {
                w.op(CompileShader as u16).u(n);
                w.op(AttachShader as u16).u(3).u(n);
            }
            w.op(more::BIND_ATTRIB).u(3).u(0).bytes(b"p");
            w.op(LinkProgram as u16).u(3).op(UseProgram as u16).u(3);
            w.op(BindBuffer as u16).u(all).u(4);
            let points = [-1f32, -1.0, 3.0, -1.0, -1.0, 3.0].map(f32::to_le_bytes);
            w.op(more::BUFFER_DATA)
                .u(all)
                .u(0x88E4)
                .u(24)
                .u(1)
                .bytes(&points.concat());
            w.op(EnableAttrib as u16).u(0);
            w.op(AttribPointer as u16)
                .u(0)
                .i(2)
                .u(0x1406)
                .u(0)
                .i(0)
                .i(0);
            w.op(DrawArrays as u16).u(4).i(0).i(3);
            w.op(more::PICTURE).u(1);
        }));
        let mut r = Reader(&picture);
        assert_eq!((r.u(), r.u()), (8, 8));
        let points = r.bytes();
        assert_eq!(points[..4], [255, 255, 0, 255]);
        assert_eq!(points[28..32], [255, 0, 0, 255]);
    }
    #[test]
    fn commands_that_make_no_sense_end_nothing() {
        let mut d = Desk::default();
        // Before there is anything to draw on, and numbers that nobody knows.
        assert!(d
            .does(&told(|w| _ = w.op(DrawArrays as u16).u(4).i(0).i(3)))
            .is_empty());
        d.does(&told(|w| {
            _ = w.op(more::BEGIN).i(4).i(4).i(1).i(0).i(0).i(1)
        }));
        for body in [vec![255; 64], vec![0; 64], (0..=255).collect::<Vec<u8>>()] {
            d.does(&[&told(|_| {})[..], &body].concat());
        }
        let nothing = told(|w| {
            _ = w
                .op(more::BUFFER_DATA)
                .u(0x8892)
                .u(0x88E4)
                .u(u32::MAX)
                .u(0)
                .u(0)
        });
        d.does(&nothing);
        let is_there = d.does(&told(|w| _ = w.op(more::PICTURE).u(1)));
        assert_eq!(Reader(&is_there).u(), 4);
    }
}
