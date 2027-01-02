//! One offscreen OpenGL context per WebGL drawing. EGL's device platform
//! works in the GPU worker without access to the user's display server.
//! All actual drawing is to the framebuffer objects owned by Drawing.

use std::ffi::{c_char, c_void, CStr};
use std::ptr::null_mut;

type Handle = *mut c_void;
type QueryDevices = unsafe extern "C" fn(i32, *mut Handle, *mut i32) -> u32;
const DEVICE: u32 = 0x313f;
const SURFACELESS: u32 = 0x31dd;
const OPENGL: u32 = 0x30a2;
const NONE: i32 = 0x3038;

#[link(name = "EGL")]
extern "C" {
    fn eglGetProcAddress(name: *const c_char) -> *const c_void;
    fn eglGetPlatformDisplay(platform: u32, native: Handle, attrs: *const isize) -> Handle;
    fn eglInitialize(display: Handle, major: *mut i32, minor: *mut i32) -> u32;
    fn eglBindAPI(api: u32) -> u32;
    fn eglChooseConfig(
        display: Handle,
        attrs: *const i32,
        config: *mut Handle,
        n: i32,
        found: *mut i32,
    ) -> u32;
    fn eglCreateContext(
        display: Handle,
        config: Handle,
        shared: Handle,
        attrs: *const i32,
    ) -> Handle;
    fn eglMakeCurrent(display: Handle, draw: Handle, read: Handle, context: Handle) -> u32;
    fn eglDestroyContext(display: Handle, context: Handle) -> u32;
    fn glGetString(name: u32) -> *const c_char;
}

pub struct Context {
    display: Handle,
    context: Handle,
}

impl Context {
    pub fn new() -> Option<Self> {
        let mut devices = [null_mut(); 32];
        let mut count = 0;
        // SAFETY: The extension names the EGL function with QueryDevices'
        // signature. The output array has the supplied number of slots.
        unsafe {
            if eglBindAPI(OPENGL) == 0 {
                return None;
            }
            let f = eglGetProcAddress(c"eglQueryDevicesEXT".as_ptr());
            if !f.is_null() {
                let query = std::mem::transmute::<*const c_void, QueryDevices>(f);
                if query(devices.len() as i32, devices.as_mut_ptr(), &mut count) == 0 {
                    count = 0;
                }
            }
        }
        // Prefer a real device over Mesa's software rasterizer, even if the
        // latter was advertised first. Older Mesa supports only surfaceless.
        let mut fallback = None;
        let all = devices
            .into_iter()
            .take(count as usize)
            .map(|d| (DEVICE, d));
        for (platform, device) in all.chain([(SURFACELESS, null_mut())]) {
            if let Some(c) = Self::on(platform, device) {
                let name = c.renderer();
                if !name.contains("llvmpipe") && !name.contains("softpipe") {
                    return Some(c);
                }
                fallback = Some(c);
            }
        }
        fallback
    }

    fn on(platform: u32, device: Handle) -> Option<Self> {
        // PBUFFER_BIT, OPENGL_BIT. Use a core 4.1 context as the shader
        // translator emits GLSL 410. No native window or shared context.
        let want = [0x3033, 1, 0x3040, 8, NONE];
        let version = [0x3098, 4, 0x30fb, 1, 0x30fd, 1, NONE];
        let mut config = null_mut();
        let mut found = 0;
        // SAFETY: EGL supplies the device and config handles. Both arrays
        // end in EGL_NONE. The single config slot and count are writable.
        unsafe {
            let display = eglGetPlatformDisplay(platform, device, std::ptr::null());
            if display.is_null()
                || eglInitialize(display, null_mut(), null_mut()) == 0
                || eglChooseConfig(display, want.as_ptr(), &mut config, 1, &mut found) == 0
                || found != 1
            {
                return None;
            }
            let context = eglCreateContext(display, config, null_mut(), version.as_ptr());
            if context.is_null() {
                return None;
            }
            let c = Self { display, context };
            if !c.current() {
                return None;
            }
            Some(c)
        }
    }

    fn current(&self) -> bool {
        // SAFETY: The context belongs to this display and is used only on
        // this thread. EGL 1.5 permits no surface when drawing to an FBO.
        unsafe { eglMakeCurrent(self.display, null_mut(), null_mut(), self.context) != 0 }
    }

    pub fn use_it(&self) {
        assert!(self.current(), "could not bind the GPU context");
    }

    fn renderer(&self) -> String {
        // SAFETY: GL_RENDERER is a null-terminated string owned by the
        // current context, copied here while that context is still bound.
        unsafe {
            let name = glGetString(0x1f01);
            if name.is_null() {
                return String::new();
            }
            CStr::from_ptr(name).to_string_lossy().into_owned()
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: Only the context is ours. A display may still have other
        // drawings on it and lives for the duration of the GPU process.
        unsafe {
            eglMakeCurrent(self.display, null_mut(), null_mut(), null_mut());
            eglDestroyContext(self.display, self.context);
        }
    }
}

// IOSurface handles have no meaning on Linux. The page requests PICTURE,
// which reads the resolved framebuffer and composites it with its tiles.
#[derive(Default)]
pub struct Surfaces;
impl Surfaces {
    pub fn next(&mut self, _: &Context, _: [i32; 2]) -> Option<(u32, u32)> {
        None
    }
    pub fn last(&self) -> Option<u32> {
        None
    }
}

#[cfg(test)]
#[test]
fn a_headless_opengl_context_has_a_renderer() {
    let context = Context::new().expect("OpenGL 4.1");
    context.use_it();
    eprintln!("OpenGL renderer {}", context.renderer());
    assert!(!context.renderer().is_empty());
}
