//! The window that Android gives us, and the GPU context that draws to it.

use std::{
    ffi::{c_char, c_void, CString},
    ptr::{null, null_mut},
    sync::Arc,
};

use anyhow::{bail, Result};
use egui_glow::glow;
use ndk::native_window::NativeWindow;

type Egl = *mut c_void;

#[link(name = "EGL")]
extern "C" {
    fn eglGetDisplay(native: *mut c_void) -> Egl;
    fn eglInitialize(display: Egl, major: *mut i32, minor: *mut i32) -> u32;
    fn eglChooseConfig(
        display: Egl,
        attributes: *const i32,
        configs: *mut Egl,
        size: i32,
        count: *mut i32,
    ) -> u32;
    fn eglCreateContext(display: Egl, config: Egl, share: Egl, attributes: *const i32) -> Egl;
    fn eglCreateWindowSurface(
        display: Egl,
        config: Egl,
        window: *mut c_void,
        attributes: *const i32,
    ) -> Egl;
    fn eglCreatePbufferSurface(display: Egl, config: Egl, attributes: *const i32) -> Egl;
    fn eglDestroyContext(display: Egl, context: Egl) -> u32;
    fn eglDestroySurface(display: Egl, surface: Egl) -> u32;
    fn eglQuerySurface(display: Egl, surface: Egl, attribute: i32, value: *mut i32) -> u32;
    fn eglMakeCurrent(display: Egl, draw: Egl, read: Egl, context: Egl) -> u32;
    fn eglSwapBuffers(display: Egl, surface: Egl) -> u32;
    fn eglSwapInterval(display: Egl, interval: i32) -> u32;
    fn eglGetError() -> i32;
    fn eglGetProcAddress(name: *const c_char) -> *const c_void;
}

const NONE: i32 = 0x3038;
const HEIGHT: i32 = 0x3056;
const WIDTH: i32 = 0x3057;

/// The context is always current on the thread that made it, with or without a window.
pub struct Screen {
    display: Egl,
    config: Egl,
    context: Egl,
    /// One pixel, to work without a window.
    spare: Egl,
    window: Option<(Egl, NativeWindow)>,
    gl: Arc<glow::Context>,
}

fn error(what: &str) -> String {
    format!("{what} failed: 0x{:x}", unsafe { eglGetError() })
}

impl Screen {
    pub fn new() -> Result<Self> {
        unsafe {
            let display = eglGetDisplay(null_mut());
            if eglInitialize(display, null_mut(), null_mut()) == 0 {
                bail!(error("eglInitialize"));
            }
            #[rustfmt::skip]
            let wanted = [
                0x3024, 8, // EGL_RED_SIZE
                0x3023, 8, // EGL_GREEN_SIZE
                0x3022, 8, // EGL_BLUE_SIZE
                0x3021, 8, // EGL_ALPHA_SIZE
                0x3040, 0x40, // EGL_RENDERABLE_TYPE: OpenGL ES 3
                0x3033, 0x5, // EGL_SURFACE_TYPE: windows and pbuffers
                NONE,
            ];
            let (mut config, mut count) = (null_mut(), 0);
            eglChooseConfig(display, wanted.as_ptr(), &mut config, 1, &mut count);
            if count == 0 {
                bail!(error("eglChooseConfig"));
            }
            let spare = eglCreatePbufferSurface(display, config, [WIDTH, 1, HEIGHT, 1, NONE].as_ptr());
            let version = [0x3098, 3, NONE];
            let context = eglCreateContext(display, config, null_mut(), version.as_ptr());
            if eglMakeCurrent(display, spare, spare, context) == 0 {
                bail!(error("eglMakeCurrent"));
            }
            let gl = Arc::new(glow::Context::from_loader_function(|name| {
                CString::new(name).map_or(null(), |name| eglGetProcAddress(name.as_ptr()))
            }));
            Ok(Self {
                display,
                config,
                context,
                spare,
                window: None,
                gl,
            })
        }
    }

    /// Draw to this window from now on. Call it again when its size changes.
    pub fn attach(&mut self, window: &NativeWindow) -> Result<()> {
        self.detach();
        unsafe {
            let native = window.ptr().as_ptr().cast();
            let surface = eglCreateWindowSurface(self.display, self.config, native, [NONE].as_ptr());
            if surface.is_null() {
                bail!(error("eglCreateWindowSurface"));
            }
            if eglMakeCurrent(self.display, surface, surface, self.context) == 0 {
                let error = error("eglMakeCurrent");
                eglDestroySurface(self.display, surface);
                bail!(error);
            }
            eglSwapInterval(self.display, 1);
            self.window = Some((surface, window.clone()));
        }
        Ok(())
    }

    /// Let go of the window, which Android is about to take away. What is on the GPU stays.
    pub fn detach(&mut self) {
        if let Some((surface, _window)) = self.window.take() {
            unsafe {
                eglMakeCurrent(self.display, self.spare, self.spare, self.context);
                eglDestroySurface(self.display, surface);
            }
        }
    }

    /// In pixels. Nothing without a window.
    pub fn size(&self) -> (u32, u32) {
        let Some((surface, _)) = &self.window else {
            return (0, 0);
        };
        let get = |what| {
            let mut value = 0;
            unsafe { eglQuerySurface(self.display, *surface, what, &mut value) };
            value.max(0) as u32
        };
        (get(WIDTH), get(HEIGHT))
    }

    pub fn gl(&self) -> &Arc<glow::Context> {
        &self.gl
    }

    /// Show what was drawn, and wait for the display. Returns whether it could.
    pub fn swap(&self) -> bool {
        let Some((surface, _)) = &self.window else {
            return false;
        };
        let shown = unsafe { eglSwapBuffers(self.display, *surface) } != 0;
        if !shown {
            log::error!("{}", error("eglSwapBuffers"));
        }
        shown
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.detach();
        unsafe {
            eglMakeCurrent(self.display, null_mut(), null_mut(), null_mut());
            eglDestroySurface(self.display, self.spare);
            eglDestroyContext(self.display, self.context);
        }
    }
}
