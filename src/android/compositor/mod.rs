//! A Wayland server for Wine: shows one game, as large as the screen lets it.

mod render;
mod seat;
mod server;
mod shell;

use std::{
    fs,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd},
        unix::fs::PermissionsExt,
    },
    path::Path,
    ptr::null_mut,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use egui::{pos2, vec2};
use egui_glow::glow;
use ndk_sys::{
    ALooper_addFd, ALooper_forThread, ALooper_wake, ALOOPER_EVENT_INPUT, ALOOPER_POLL_CALLBACK,
};
use wayland_server::{Display, ListeningSocket};

use render::Renderer;
use server::Server;

pub use seat::Phase;

/// Bytes of events a client can leave unread before it has to go. Games are busy at times.
const EVENTS: usize = 1 << 20;

/// All of it needs the GPU context of `gl` to be current, with or without a window.
pub struct Compositor {
    listener: ListeningSocket,
    display: Display<Server>,
    server: Server,
    renderer: Renderer,
}

impl Compositor {
    /// Listen at `socket`, in a folder that nobody else can look into. Its path can have 107 bytes.
    pub fn new(socket: &Path, gl: Arc<glow::Context>) -> Result<Self> {
        if let Some(folder) = socket.parent() {
            fs::create_dir_all(folder)?;
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        }
        let listener = ListeningSocket::bind_absolute(socket.into())
            .with_context(|| format!("Failed to listen at {}", socket.display()))?;
        let display = Display::new()?;
        display.handle().set_default_max_buffer_size(EVENTS);
        Ok(Self {
            listener,
            server: Server::new(display.handle()),
            display,
            renderer: Renderer::new(gl)?,
        })
    }

    /// The size of what `draw` draws to, in pixels. Best before Wine starts, as some games only
    /// look once. Call it for each new window of Android's, also with the same size: that is empty.
    pub fn set_screen(&mut self, width: u32, height: u32) {
        self.server.set_screen(width, height);
    }

    /// Whether games see a screen as wide as the phone's, or one of 1024x768. Without Direct3D
    /// (`renderer=gdi`), Wine stretches games that change the resolution to all of the screen, and
    /// only the latter keeps their shape. Best before Wine starts, too.
    pub fn set_wide(&mut self, wide: bool) {
        self.server.is_wide = wide;
        self.server.resize_output();
    }

    /// Scale the picture until nothing is left of the screen, instead of showing all of it.
    pub fn set_fill(&mut self, fill: bool) {
        self.server.fill = fill;
        self.server.changed = true;
        self.server.stale_layout = true;
    }

    /// Something to read here means that `dispatch` has something to do.
    pub fn fds(&mut self) -> [BorrowedFd<'_>; 2] {
        [self.listener.as_fd(), self.display.backend().poll_fd()]
    }

    /// End the sleep of this thread's looper once there is something for `dispatch`. Only once:
    /// call it before each sleep.
    pub fn wake_looper(&mut self) {
        unsafe extern "C" fn wake(_: i32, _: i32, _: *mut std::ffi::c_void) -> i32 {
            // Android doesn't return to our loop for a callback alone.
            ALooper_wake(ALooper_forThread());
            0
        }
        for fd in self.fds() {
            unsafe {
                ALooper_addFd(
                    ALooper_forThread(),
                    fd.as_raw_fd(),
                    ALOOPER_POLL_CALLBACK,
                    ALOOPER_EVENT_INPUT as i32,
                    Some(wake),
                    null_mut(),
                );
            }
        }
    }

    /// Do what clients ask for. Never waits.
    pub fn dispatch(&mut self) {
        loop {
            let client = match self.listener.accept() {
                Ok(Some(stream)) => self.display.handle().insert_client(stream, Arc::new(())),
                Ok(None) => break,
                Err(error) => Err(error),
            };
            if let Err(error) = client {
                log::error!("Failed to accept a Wayland client: {error}");
                break;
            }
        }
        if let Err(error) = self.display.dispatch_clients(&mut self.server) {
            log::error!("Failed to read from Wayland clients: {error}");
        }
        self.renderer.upload(&mut self.server);
        if std::mem::take(&mut self.server.stale_layout) {
            self.server.hover();
        }
        self.flush();
    }

    /// Clients that can't be written to are gone by the next `dispatch`.
    fn flush(&mut self) {
        let _ = self.display.flush_clients();
    }

    pub fn needs_redraw(&self) -> bool {
        self.server.changed || self.renderer.due().is_some_and(|it| it.is_zero())
    }

    /// A client waits for `frame_done`.
    pub fn awaits_frame(&self) -> bool {
        self.server.awaits_frame()
    }

    /// When `needs_redraw` gets true even if no client does anything.
    pub fn redraw_in(&self) -> Option<Duration> {
        self.renderer.due()
    }

    /// Into the framebuffer that is bound.
    pub fn draw(&mut self) {
        self.server.changed = false;
        self.renderer.draw(&self.server);
    }

    /// Games draw their next picture after this. Call it with each refresh of the display while
    /// `awaits_frame`, also if there was nothing to draw or there is no window: they wait.
    pub fn frame_done(&mut self, time_ms: u32) {
        self.server.frame_done(time_ms);
        self.flush();
    }

    /// In pixels of the screen, as all positions here. A finger is the left button, and a second
    /// one next to it the right button.
    pub fn touch(&mut self, id: i32, phase: Phase, x: f32, y: f32) {
        self.server.touch(id, phase, pos2(x, y));
        self.flush();
    }

    pub fn mouse(&mut self, x: f32, y: f32) {
        self.server.mouse(pos2(x, y));
        self.flush();
    }

    pub fn move_by(&mut self, x: f32, y: f32) {
        self.server.move_by(vec2(x, y));
        self.flush();
    }

    /// Whether Android should only tell which way the mouse goes.
    pub fn wants_capture(&self) -> bool {
        self.server.wants_capture()
    }

    /// `button` is one of Linux, such as `BTN_LEFT`, 0x110.
    pub fn button(&mut self, button: u32, pressed: bool) {
        self.server.button(button, pressed);
        self.flush();
    }

    /// By notches of a wheel, positive right and down. Android's are positive up.
    pub fn scroll(&mut self, x: f32, y: f32) {
        self.server.scroll(vec2(x, y));
        self.flush();
    }

    /// `key` is one of Linux, which Android calls scan code.
    pub fn key(&mut self, key: u32, pressed: bool) {
        self.server.key(key, pressed);
        self.flush();
    }

    /// How many windows have a picture.
    pub fn windows(&self) -> usize {
        self.server.windows.iter().filter(|it| it.mapped).count()
    }

    /// Ask all windows to close, as their x buttons do.
    pub fn close_all(&mut self) {
        self.server
            .windows
            .iter()
            .for_each(|it| it.toplevel.close());
        self.flush();
    }
}

impl Drop for Compositor {
    fn drop(&mut self) {
        self.renderer.delete(&mut self.server);
    }
}
