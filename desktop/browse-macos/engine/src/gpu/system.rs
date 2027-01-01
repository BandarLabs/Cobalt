//! Where the system's OpenGL draws: its contexts, and pieces of memory that
//! the window can show without a copy.

use super::gl::*;
use std::ffi::{c_char, c_void};
use std::ptr::{null, null_mut};

type Ref = *const c_void;

#[link(name = "OpenGL", kind = "framework")]
extern "C" {
    fn CGLChoosePixelFormat(want: *const u32, got: *mut Ref, many: *mut i32) -> i32;
    fn CGLDestroyPixelFormat(f: Ref) -> i32;
    fn CGLCreateContext(f: Ref, share: Ref, got: *mut Ref) -> i32;
    fn CGLDestroyContext(c: Ref) -> i32;
    fn CGLSetCurrentContext(c: Ref) -> i32;
    fn CGLTexImageIOSurface2D(
        c: Ref,
        target: u32,
        inside: u32,
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
        surface: Ref,
        plane: u32,
    ) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    static kCFBooleanTrue: Ref;
    fn CFNumberCreate(a: Ref, ty: isize, n: *const c_void) -> Ref;
    fn CFDictionaryCreate(
        a: Ref,
        keys: *const Ref,
        values: *const Ref,
        many: isize,
        k: *const u8,
        v: *const u8,
    ) -> Ref;
    fn CFStringCreateWithCString(a: Ref, s: *const c_char, encoding: u32) -> Ref;
    fn CFRelease(r: Ref);
}
#[link(name = "IOSurface", kind = "framework")]
extern "C" {
    fn IOSurfaceCreate(how: Ref) -> Ref;
    fn IOSurfaceGetID(s: Ref) -> u32;
    fn IOSurfaceIsInUse(s: Ref) -> u8;
}

pub struct Context(Ref);
impl Context {
    pub fn new() -> Option<Context> {
        // The newest version that there is, on the graphics processor.
        let want = [99, 0x4100, 73, 96, 0];
        let (mut format, mut many, mut c) = (null(), 0, null());
        unsafe {
            if CGLChoosePixelFormat(want.as_ptr(), &mut format, &mut many) != 0 || format.is_null()
            {
                return None;
            }
            let bad = CGLCreateContext(format, null(), &mut c) != 0;
            CGLDestroyPixelFormat(format);
            (!bad && !c.is_null()).then_some(Context(c))
        }
    }
    pub fn use_it(&self) {
        unsafe { CGLSetCurrentContext(self.0) };
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            CGLSetCurrentContext(null_mut());
            CGLDestroyContext(self.0);
        }
    }
}

struct Surface {
    surface: Ref,
    texture: u32,
    frame: u32,
}
/// Pictures that the window shows from where they were drawn. While one is
/// seen the next one is drawn.
#[derive(Default)]
pub struct Surfaces {
    all: Vec<Surface>,
    size: [i32; 2],
    next: usize,
}
impl Surfaces {
    /// Where the next one is drawn, and what the window knows it by.
    pub fn next(&mut self, c: &Context, size: [i32; 2]) -> Option<(u32, u32)> {
        if self.size != size {
            self.clear();
            self.size = size;
        }
        if self.all.len() < 3 {
            self.all.push(Surface::new(c, size)?);
            self.next = self.all.len() - 1;
        } else {
            self.next = (self.next + 1) % 3;
            let is_free = |s: &Surface| unsafe { IOSurfaceIsInUse(s.surface) } == 0;
            for _ in 0..2 {
                if is_free(&self.all[self.next]) {
                    break;
                }
                self.next = (self.next + 1) % 3;
            }
        }
        let s = &self.all[self.next];
        Some((s.frame, unsafe { IOSurfaceGetID(s.surface) }))
    }
    /// Where the last one was drawn.
    pub fn last(&self) -> Option<u32> {
        self.all.get(self.next).map(|s| s.frame)
    }
    fn clear(&mut self) {
        for s in self.all.drain(..) {
            unsafe {
                glDeleteFramebuffers(1, &s.frame);
                glDeleteTextures(1, &s.texture);
                CFRelease(s.surface);
            }
        }
    }
}
impl Drop for Surfaces {
    fn drop(&mut self) {
        self.clear();
    }
}
impl Surface {
    fn new(c: &Context, [w, h]: [i32; 2]) -> Option<Surface> {
        const RECT: u32 = 0x84F5;
        let names = [
            c"IOSurfaceWidth",
            c"IOSurfaceHeight",
            c"IOSurfaceBytesPerElement",
            c"IOSurfacePixelFormat",
            c"IOSurfaceIsGlobal",
        ];
        unsafe {
            let keys = names.map(|n| CFStringCreateWithCString(null(), n.as_ptr(), 0x0800_0100));
            let bgra = i32::from_be_bytes(*b"BGRA");
            let numbers = [w, h, 4, bgra].map(|n| CFNumberCreate(null(), 9, (&raw const n).cast()));
            let [a, b, c4, d] = numbers;
            let values = [a, b, c4, d, kCFBooleanTrue];
            let how = CFDictionaryCreate(
                null(),
                keys.as_ptr(),
                values.as_ptr(),
                5,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            );
            let surface = IOSurfaceCreate(how);
            keys.iter().chain(&numbers).for_each(|r| CFRelease(*r));
            CFRelease(how);
            if surface.is_null() {
                return None;
            }
            let (mut kept, mut frames) = (0, 0);
            glGetIntegerv(0x84F6, &mut kept);
            glGetIntegerv(0x8CA6, &mut frames);
            let mut s = Surface {
                surface,
                texture: 0,
                frame: 0,
            };
            glGenTextures(1, &mut s.texture);
            glBindTexture(RECT, s.texture);
            CGLTexImageIOSurface2D(c.0, RECT, 0x8058, w, h, 0x80E1, 0x8367, surface, 0);
            glGenFramebuffers(1, &mut s.frame);
            glBindFramebuffer(0x8CA9, s.frame);
            glFramebufferTexture2D(0x8CA9, 0x8CE0, RECT, s.texture, 0);
            glBindTexture(RECT, kept as u32);
            glBindFramebuffer(0x8CA9, frames as u32);
            Some(s)
        }
    }
}
