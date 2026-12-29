//! Behaves like the windows of Wine, to test the compositor without it. Prints what it hears.
//!
//! `wayland-test <what> [width height] [seconds]`, with what one of
//! - `window`: a frame with a client area in it, as games have that aren't fullscreen
//! - `mode`: a game that changed the resolution: the window is as large as the screen, and see
//!   through except for the client area in the middle
//! - `fullscreen`: a fullscreen window that is smaller than the screen
//! - `dialog`: `window`, and a second window on top after two seconds
//! - `menu`: `window`, with a menu that is a subsurface, and larger than its window
//! - `still`: `window` that doesn't draw again
//! - `minimize`: `window` that minimizes itself after two seconds, and says when it is told its size
//! - `shrink`, `deep`, `knot`, `huge`: what a broken client does

use std::{
    os::fd::{AsFd, OwnedFd},
    ptr::null_mut,
    time::{Duration, Instant},
};

use rustix::{
    fs::{ftruncate, memfd_create, MemfdFlags},
    mm::{mmap, MapFlags, ProtFlags},
};
use wayland_client::{
    delegate_noop,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_keyboard::{self, WlKeyboard},
        wl_output::{self, WlOutput},
        wl_pointer::{self, WlPointer},
        wl_region::WlRegion,
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};
use wayland_protocols::{
    wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    xdg::shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, XdgToplevel},
        xdg_wm_base::{self, XdgWmBase},
    },
};

/// The frame around a client area, as wide as in Wine.
const FRAME: (i32, i32, i32) = (3, 26, 3);

struct Buffer {
    file: OwnedFd,
    buffer: WlBuffer,
    pixels: *mut u32,
    size: (i32, i32),
    busy: bool,
}

/// What an application draws to: at most three buffers, as Wine has them.
struct Drawing {
    surface: WlSurface,
    viewport: WpViewport,
    buffers: Vec<Buffer>,
}

struct Window {
    main: Drawing,
    xdg: XdgSurface,
    toplevel: XdgToplevel,
    size: (i32, i32),
    client: Option<(Drawing, WlSubsurface, (i32, i32))>,
}

#[derive(Default)]
struct App {
    compositor: Option<WlCompositor>,
    subcompositor: Option<WlSubcompositor>,
    shm: Option<WlShm>,
    base: Option<XdgWmBase>,
    viewporter: Option<WpViewporter>,
    seat: Option<WlSeat>,
    windows: Vec<Window>,
    cursor: Option<Drawing>,
    menu: Option<Drawing>,
    screen: (i32, i32),
    /// Of the last configure, which wasn't answered yet.
    serial: Option<u32>,
    /// Where the pointer is in the surface that has it, and whether it is pressed.
    pointer: (f64, f64),
    pressed: bool,
    frame: bool,
    closed: bool,
}

impl Drawing {
    fn new(app: &App, handle: &QueueHandle<App>) -> Self {
        let surface = app.compositor.as_ref().unwrap().create_surface(handle, ());
        let viewporter = app.viewporter.as_ref().unwrap();
        Self {
            viewport: viewporter.get_viewport(&surface, handle, ()),
            surface,
            buffers: Vec::new(),
        }
    }
}

fn new_buffer(shm: &WlShm, handle: &QueueHandle<App>, size: (i32, i32), opaque: bool) -> Buffer {
    let length = (size.0 * size.1 * 4) as usize;
    let file = memfd_create("pixels", MemfdFlags::CLOEXEC).unwrap();
    ftruncate(&file, length as u64).unwrap();
    let access = ProtFlags::READ | ProtFlags::WRITE;
    let pixels = unsafe { mmap(null_mut(), length, access, MapFlags::SHARED, &file, 0) }.unwrap();
    let pool = shm.create_pool(file.as_fd(), length as i32, handle, ());
    let format = if opaque { wl_shm::Format::Xrgb8888 } else { wl_shm::Format::Argb8888 };
    let buffer = pool.create_buffer(0, size.0, size.1, size.0 * 4, format, handle, ());
    pool.destroy();
    Buffer {
        file,
        buffer,
        pixels: pixels.cast(),
        size,
        busy: false,
    }
}

type Pixel = dyn Fn(i32, i32) -> u32;

impl App {
    /// Draw `damage` of a picture, and commit it. Waits for a free buffer, as Wine does.
    fn draw(
        &mut self,
        queue: &mut EventQueue<Self>,
        get: impl Fn(&mut Self) -> &mut Drawing,
        size: (i32, i32),
        opaque: bool,
        pixel: &Pixel,
    ) {
        let handle = queue.handle();
        let started = Instant::now();
        let index = loop {
            let buffers = &mut get(self).buffers;
            if let Some(index) = buffers.iter().position(|it| !it.busy) {
                break index;
            }
            if buffers.len() < 3 {
                let shm = self.shm.clone().unwrap();
                let buffer = new_buffer(&shm, &handle, size, opaque);
                get(self).buffers.push(buffer);
                continue;
            }
            queue.blocking_dispatch(self).unwrap();
        };
        if started.elapsed() > Duration::from_millis(100) {
            println!("waited {:?} for a buffer", started.elapsed());
        }
        let drawing = get(self);
        let buffer = &mut drawing.buffers[index];
        let (width, height) = buffer.size;
        for y in 0..height {
            for x in 0..width {
                let at = (y * width + x) as usize;
                unsafe { buffer.pixels.add(at).write(pixel(x, y)) };
            }
        }
        buffer.busy = true;
        drawing.surface.attach(Some(&buffer.buffer), 0, 0);
        drawing.surface.damage_buffer(0, 0, width, height);
        drawing.viewport.set_source(0.0, 0.0, width as f64, height as f64);
        drawing.surface.commit();
    }

    fn open(&mut self, handle: &QueueHandle<Self>, title: &str, size: (i32, i32)) {
        let main = Drawing::new(self, handle);
        let base = self.base.as_ref().unwrap();
        let xdg = base.get_xdg_surface(&main.surface, handle, ());
        let toplevel = xdg.get_toplevel(handle, ());
        toplevel.set_app_id("game.exe".into());
        toplevel.set_title(title.into());
        main.surface.commit();
        self.windows.push(Window {
            main,
            xdg,
            toplevel,
            size,
            client: None,
        });
    }

    /// As `WAYLAND_CreateClientSurface` and `wayland_client_surface_attach` do.
    fn add_client(&mut self, handle: &QueueHandle<Self>, at: (i32, i32), size: (i32, i32)) {
        let drawing = Drawing::new(self, handle);
        let region = self.compositor.as_ref().unwrap().create_region(handle, ());
        drawing.surface.set_input_region(Some(&region));
        region.destroy();
        let window = self.windows.last_mut().unwrap();
        let subcompositor = self.subcompositor.as_ref().unwrap();
        let parent = &window.main.surface;
        let sub = subcompositor.get_subsurface(&drawing.surface, parent, handle, ());
        sub.set_desync();
        sub.set_position(at.0, at.1);
        sub.place_above(parent);
        drawing.viewport.set_destination(size.0, size.1);
        parent.commit();
        window.client = Some((drawing, sub, size));
    }

    /// Wait until the last window was told its size, and answer.
    fn settle(&mut self, queue: &mut EventQueue<Self>) {
        while self.serial.is_none() {
            queue.blocking_dispatch(self).unwrap();
        }
        let window = self.windows.last().unwrap();
        window.xdg.ack_configure(self.serial.take().unwrap());
        let (width, height) = window.size;
        window.xdg.set_window_geometry(0, 0, width, height);
    }

    fn draw_client(&mut self, queue: &mut EventQueue<Self>, size: (i32, i32), step: i32) {
        let handle = queue.handle();
        let Some((client, ..)) = &self.windows[0].client else {
            return;
        };
        client.surface.frame(&handle, ());
        self.draw(
            queue,
            |it| &mut it.windows[0].client.as_mut().unwrap().0,
            size,
            true,
            &move |x, y| game(x, y, size, step),
        );
    }
}

/// A red edge, corners in four colors, squares of 100 pixels and a white bar that moves.
fn game(x: i32, y: i32, (width, height): (i32, i32), step: i32) -> u32 {
    let (right, bottom) = (width - 1 - x, height - 1 - y);
    if x.min(y).min(right).min(bottom) < 2 {
        return 0xff0000;
    }
    match (x < 50, y < 50, right < 50, bottom < 50) {
        (true, true, ..) => return 0xffff00,
        (_, true, true, _) => return 0x00ff00,
        (true, _, _, true) => return 0x0000ff,
        (_, _, true, true) => return 0xff00ff,
        _ => {}
    }
    if (x - step.rem_euclid(width)).abs() < 5 {
        return 0xffffff;
    }
    if x % 100 == 0 || y % 100 == 0 {
        return 0x000000;
    }
    let light = (x * 60 / width + y * 60 / height) as u32;
    if (x / 100 + y / 100) % 2 == 0 { light << 8 | 0x300030 } else { 0x204080 + light }
}

/// Gray, with a blue title and a black edge.
fn frame(x: i32, y: i32, (width, height): (i32, i32)) -> u32 {
    if x == 0 || y == 0 || x == width - 1 || y == height - 1 {
        0x000000
    } else if y < FRAME.1 {
        0x1040c0
    } else {
        0xc0c0c0
    }
}

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let what = words.first().map_or("window", |it| it.as_str()).to_owned();
    let number = |index: usize| words.get(index).and_then(|it| it.parse::<i32>().ok());
    let size = (number(1).unwrap_or(800), number(2).unwrap_or(600));
    let end = Instant::now() + Duration::from_secs(number(3).unwrap_or(20) as u64);

    let connection = Connection::connect_to_env().expect("no compositor");
    let mut queue = connection.new_event_queue();
    let handle = queue.handle();
    connection.display().get_registry(&handle, ());
    let mut app = App::default();
    // Wine does two of them as well.
    queue.roundtrip(&mut app).unwrap();
    queue.roundtrip(&mut app).unwrap();
    println!("screen {:?}", app.screen);

    if what == "deep" {
        let surfaces: Vec<_> = (0..200).map(|_| Drawing::new(&app, &handle)).collect();
        for pair in surfaces.windows(2) {
            let subcompositor = app.subcompositor.as_ref().unwrap();
            let (child, parent) = (&pair[0].surface, &pair[1].surface);
            subcompositor.get_subsurface(child, parent, &handle, ());
            parent.commit();
        }
        println!("{:?}", queue.roundtrip(&mut app));
        return;
    }

    // As deep as it can be, and with news about each surface at every stage.
    if what == "knot" {
        let surfaces: Vec<_> = (0..31).map(|_| Drawing::new(&app, &handle)).collect();
        let subcompositor = app.subcompositor.clone().unwrap();
        let subs = surfaces.windows(2).map(|pair| {
            subcompositor.get_subsurface(&pair[0].surface, &pair[1].surface, &handle, ())
        });
        let subs: Vec<_> = subs.collect();
        surfaces.iter().for_each(|it| it.surface.commit());
        for commits in [true, false] {
            subs.iter().for_each(|it| it.set_position(1, 1));
            let all = &surfaces[..if commits { 30 } else { 0 }];
            all.iter().for_each(|it| it.surface.commit());
        }
        let started = Instant::now();
        let last = Drawing::new(&app, &handle);
        subcompositor.get_subsurface(&surfaces[30].surface, &last.surface, &handle, ());
        println!("{:?} after {:?}", queue.roundtrip(&mut app), started.elapsed());
        return;
    }

    let cursor = Drawing::new(&app, &handle);
    app.cursor = Some(cursor);
    let arrow = |x: i32, y: i32| match () {
        _ if x > y || x + y > 30 => 0,
        _ if x == 0 || x == y || x + y == 30 => 0xff000000,
        _ => 0xffffffff,
    };
    app.draw(&mut queue, |it| it.cursor.as_mut().unwrap(), (32, 32), false, &arrow);

    app.open(&handle, "A game", size);
    match what.as_str() {
        "mode" => {
            app.windows[0].toplevel.set_fullscreen(None);
            let screen = app.screen;
            app.windows[0].size = screen;
            app.settle(&mut queue);
            app.draw(&mut queue, |it| &mut it.windows[0].main, screen, false, &|_, _| 0);
            let scale = (screen.0 as f64 / size.0 as f64).min(screen.1 as f64 / size.1 as f64);
            let round = |it: i32| (it as f64 * scale).round() as i32;
            let shown = (round(size.0), round(size.1));
            let at = ((screen.0 - shown.0) / 2, (screen.1 - shown.1) / 2);
            println!("client area at {at:?}, {shown:?}");
            app.add_client(&handle, at, shown);
        }
        "fullscreen" => {
            app.windows[0].toplevel.set_fullscreen(None);
            app.settle(&mut queue);
            let pixel = move |x, y| game(x, y, size, 200);
            app.draw(&mut queue, |it| &mut it.windows[0].main, size, true, &pixel);
        }
        "huge" => {
            app.settle(&mut queue);
            app.draw(&mut queue, |it| &mut it.windows[0].main, (20000, 100), true, &|_, _| 0xff);
            println!("{:?}", queue.roundtrip(&mut app));
        }
        _ => {
            app.settle(&mut queue);
            let pixel = move |x, y| frame(x, y, size);
            app.draw(&mut queue, |it| &mut it.windows[0].main, size, true, &pixel);
            let inside = (size.0 - 2 * FRAME.0, size.1 - FRAME.1 - FRAME.2);
            app.add_client(&handle, (FRAME.0, FRAME.1), inside);
        }
    }
    if what == "menu" {
        let menu = Drawing::new(&app, &handle);
        let parent = app.windows[0].main.surface.clone();
        let subcompositor = app.subcompositor.as_ref().unwrap();
        let sub = subcompositor.get_subsurface(&menu.surface, &parent, &handle, ());
        sub.set_desync();
        sub.set_position(100, size.1 - 100);
        sub.place_above(&app.windows[0].client.as_ref().unwrap().0.surface);
        parent.commit();
        app.menu = Some(menu);
        let menu = (150, 180);
        let pixel = move |x, y| if frame(x, y + 100, menu) == 0 { 0xff000000 } else { 0xffffffc0 };
        app.draw(&mut queue, |it| it.menu.as_mut().unwrap(), menu, false, &pixel);
    }

    // The client area of a changed resolution has the game's own pixels, and Wine scales it.
    let client_size = match (&what[..], &app.windows[0].client) {
        ("mode", _) => size,
        (_, Some((_, _, size))) => *size,
        _ => size,
    };
    let opened = Instant::now();
    let mut minimized = false;
    let (mut frames, mut second) = (0, Instant::now());
    if what == "shrink" {
        app.draw_client(&mut queue, client_size, 0);
        queue.roundtrip(&mut app).unwrap();
        let buffers = &app.windows[0].client.as_ref().unwrap().0.buffers;
        ftruncate(&buffers[0].file, 4096).unwrap();
        let client = &app.windows[0].client.as_ref().unwrap().0;
        client.surface.attach(Some(&client.buffers[0].buffer), 0, 0);
        client.surface.damage_buffer(0, 0, 5000, 5000);
        client.surface.commit();
        println!("{:?}", queue.roundtrip(&mut app));
        return;
    }
    app.draw_client(&mut queue, client_size, 0);
    while Instant::now() < end && !app.closed {
        if queue.dispatch_pending(&mut app).unwrap() == 0 {
            let _ = queue.flush();
            if let Some(guard) = queue.prepare_read() {
                let wait = rustix::event::PollFlags::IN;
                let fd = guard.connection_fd();
                let mut fds = [rustix::event::PollFd::new(&fd, wait)];
                if rustix::event::poll(&mut fds, 100).unwrap_or(0) > 0 {
                    guard.read().unwrap();
                }
            }
        }
        if std::mem::take(&mut app.frame) && what != "still" {
            frames += 1;
            app.draw_client(&mut queue, client_size, (opened.elapsed().as_millis() / 5) as i32);
        }
        if second.elapsed() > Duration::from_secs(2) {
            println!("{} frames per second", frames / 2);
            (frames, second) = (0, Instant::now());
        }
        let late = opened.elapsed() > Duration::from_secs(2);
        if what == "dialog" && app.windows.len() == 1 && late {
            let size = (300, 200);
            app.open(&handle, "A dialog", size);
            app.settle(&mut queue);
            let pixel = move |x, y| frame(x, y, size);
            app.draw(&mut queue, |it| &mut it.windows[1].main, size, true, &pixel);
        }
        if what == "minimize" && late && !minimized {
            minimized = true;
            app.windows[0].toplevel.set_minimized();
        }
        if let Some(serial) = app.serial.take() {
            println!("told its size after {:?}", opened.elapsed());
            app.windows[0].xdg.ack_configure(serial);
        }
    }
    println!("closed: {}", app.closed);
}

impl Dispatch<WlRegistry, ()> for App {
    fn event(
        app: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        let (name, interface, version) = match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => (name, interface, version),
            other => return println!("{other:?}"),
        };
        println!("{interface} {version}");
        match interface.as_str() {
            "wl_compositor" => app.compositor = Some(registry.bind(name, 4, handle, ())),
            "wl_subcompositor" => app.subcompositor = Some(registry.bind(name, 1, handle, ())),
            "wl_shm" => app.shm = Some(registry.bind(name, 1, handle, ())),
            "xdg_wm_base" => app.base = Some(registry.bind(name, 2, handle, ())),
            "wp_viewporter" => app.viewporter = Some(registry.bind(name, 1, handle, ())),
            "wl_seat" => app.seat = Some(registry.bind(name, 8, handle, ())),
            "wl_output" => {
                registry.bind::<WlOutput, _, _>(name, 2, handle, ());
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Mode { width, height, .. } = event {
            app.screen = (width, height);
        }
        println!("{event:?}");
    }
}

impl Dispatch<WlSeat, ()> for App {
    fn event(
        _: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { .. } = event {
            seat.get_pointer(handle, ());
            seat.get_keyboard(handle, ());
        }
    }
}

impl Dispatch<WlPointer, ()> for App {
    fn event(
        app: &mut Self,
        pointer: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::Event;
        match event {
            Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                app.pointer = (surface_x, surface_y);
                let window = app.windows.iter().position(|it| it.main.surface == surface);
                println!("pointer enters window {window:?} at {surface_x:.1} {surface_y:.1}");
                let cursor = app.cursor.as_ref().map(|it| &it.surface);
                pointer.set_cursor(serial, cursor, 0, 0);
            }
            Event::Leave { .. } => println!("pointer leaves"),
            Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                app.pointer = (surface_x, surface_y);
                println!("pointer at {surface_x:.1} {surface_y:.1}");
            }
            Event::Button { button, state, .. } => {
                let state = state.into_result().unwrap();
                app.pressed = state == wl_pointer::ButtonState::Pressed;
                println!("button {button:#x} {state:?} at {:.1?}", app.pointer);
            }
            Event::Frame => {}
            other => println!("pointer {other:?}"),
        }
    }
}

impl Dispatch<WlKeyboard, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_keyboard::Event;
        match event {
            Event::Keymap { format, fd, size } => {
                let read = (ProtFlags::READ, MapFlags::PRIVATE);
                let length = size as usize;
                let text = unsafe { mmap(null_mut(), length, read.0, read.1, &fd, 0) }.unwrap();
                let text = unsafe { std::slice::from_raw_parts(text.cast::<u8>(), length) };
                let start = String::from_utf8_lossy(&text[..12]);
                println!("keymap {format:?}, {size} bytes, {start:?}, ends in {:?}", text.last());
            }
            Event::Enter { surface, keys, .. } => {
                let window = app.windows.iter().position(|it| it.main.surface == surface);
                println!("keys go to window {window:?}, held {keys:?}");
            }
            Event::Leave { .. } => println!("keys leave"),
            other => println!("keyboard {other:?}"),
        }
    }
}

impl Dispatch<XdgWmBase, ()> for App {
    fn event(
        _: &mut Self,
        base: &XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for App {
    fn event(
        app: &mut Self,
        _: &XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            app.serial = Some(serial);
        }
    }
}

impl Dispatch<XdgToplevel, ()> for App {
    fn event(
        app: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        println!("{event:?}");
        if let xdg_toplevel::Event::Close = event {
            app.closed = true;
        }
    }
}

impl Dispatch<WlBuffer, ()> for App {
    fn event(
        app: &mut Self,
        buffer: &WlBuffer,
        _: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let windows = app.windows.iter_mut();
        let drawings = windows.flat_map(|it| {
            let client = it.client.as_mut().map(|it| &mut it.0);
            std::iter::once(&mut it.main).chain(client)
        });
        let buffers = drawings.chain(&mut app.cursor).chain(&mut app.menu).flat_map(|it| &mut it.buffers);
        buffers
            .filter(|it| it.buffer.id() == buffer.id())
            .for_each(|it| it.busy = false);
    }
}

impl Dispatch<WlCallback, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        app.frame = true;
    }
}

delegate_noop!(App: ignore WlShm);
delegate_noop!(App: ignore WlSurface);
delegate_noop!(App: WlCompositor);
delegate_noop!(App: WlRegion);
delegate_noop!(App: WlShmPool);
delegate_noop!(App: WlSubcompositor);
delegate_noop!(App: WlSubsurface);
delegate_noop!(App: WpViewport);
delegate_noop!(App: WpViewporter);
