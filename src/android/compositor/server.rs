//! Surfaces, and what clients draw on them.

use std::{
    collections::HashMap,
    ffi::c_void,
    os::fd::OwnedFd,
    ptr::{null_mut, NonNull},
    sync::{Arc, Mutex, PoisonError},
};

use egui::{emath::TSTransform, pos2, vec2, Pos2, Rect, Vec2};
use egui_glow::glow;
use rustix::{
    fs::fstat,
    mm::{mmap, munmap, MapFlags, ProtFlags},
    time::{clock_gettime, ClockId},
};
use wayland_protocols::{
    wp::{
        pointer_constraints::zv1::server::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
        pointer_warp::v1::server::wp_pointer_warp_v1::WpPointerWarpV1,
        relative_pointer::zv1::server::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        viewporter::server::{
            wp_viewport::{self, WpViewport},
            wp_viewporter::{self, WpViewporter},
        },
    },
    xdg::shell::server::xdg_wm_base::XdgWmBase,
};
use wayland_server::{
    backend::{ClientId, GlobalId, ObjectId},
    protocol::{
        wl_buffer::WlBuffer,
        wl_callback::WlCallback,
        wl_compositor::{self, WlCompositor},
        wl_output::{self, WlOutput},
        wl_region::{self, WlRegion},
        wl_seat::WlSeat,
        wl_shm::{self, WlShm},
        wl_shm_pool::{self, WlShmPool},
        wl_subcompositor::{self, WlSubcompositor},
        wl_subsurface::{self, WlSubsurface},
        wl_surface::{self, WlSurface},
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use super::{seat::Seat, shell::Window};

/// Left, top, right and bottom, in the pixels of a buffer.
pub type Area = [i32; 4];

/// Rectangles to add to a region or to cut out of it, one after the other.
type Region = Vec<(bool, Rect)>;

/// How deep surfaces can be in each other.
const DEPTH: usize = 32;

/// Pixels a client drew, in memory it shares with us.
pub struct Buffer {
    file: Arc<OwnedFd>,
    memory: NonNull<c_void>,
    length: usize,
    offset: usize,
    /// Pixels from one row to the next.
    pub stride: i32,
    pub width: i32,
    pub height: i32,
    pub opaque: bool,
}

unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

impl Buffer {
    pub fn of(buffer: &WlBuffer) -> Option<&Self> {
        buffer.data::<Inert<Self>>().map(|Inert(it)| it)
    }

    /// With 4 bytes per pixel. `None` if the file doesn't have that many.
    fn map(
        file: &Arc<OwnedFd>,
        offset: i32,
        stride: i32,
        (width, height): (i32, i32),
        opaque: bool,
    ) -> Option<Self> {
        let too_short = (stride as i64) < width as i64 * 4;
        if offset < 0 || width <= 0 || height <= 0 || too_short || stride % 4 != 0 {
            return None;
        }
        let offset = offset as usize;
        let length = offset + stride as usize * height as usize;
        let (read, shared) = (ProtFlags::READ, MapFlags::SHARED);
        let memory = unsafe { mmap(null_mut(), length, read, shared, file, 0) };
        let buffer = Self {
            file: file.clone(),
            memory: NonNull::new(memory.ok()?)?,
            length,
            offset,
            stride: stride / 4,
            width,
            height,
            opaque,
        };
        buffer.is_whole().then_some(buffer)
    }

    /// Clients can shrink their files at any time, and reading what is gone would crash us.
    fn is_whole(&self) -> bool {
        fstat(&self.file).is_ok_and(|it| it.st_size as u64 >= self.length as u64)
    }

    /// Its pixels, if they are there.
    pub fn pixels(&self) -> Option<&[u8]> {
        let start = self.memory.as_ptr().cast::<u8>();
        let length = self.length - self.offset;
        self.is_whole()
            .then(|| unsafe { std::slice::from_raw_parts(start.add(self.offset), length) })
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.memory.as_ptr(), self.length) };
    }
}

/// What a client asks for, until it commits it.
#[derive(Default)]
pub struct Changes {
    /// The inner `None` takes the picture away.
    buffer: Option<Option<WlBuffer>>,
    damage: Vec<Area>,
    /// In the surface's units instead of the buffer's pixels.
    surface_damage: Vec<Rect>,
    callbacks: Vec<WlCallback>,
    input: Option<Option<Region>>,
    scale: Option<i32>,
    source: Option<Option<Rect>>,
    size: Option<Option<Vec2>>,
    pub geometry: Option<Rect>,
    stack: Option<Vec<(WlSurface, Vec2)>>,
}

impl Changes {
    fn add(&mut self, newer: Self) {
        if newer.buffer.is_some() {
            let old = std::mem::replace(&mut self.buffer, newer.buffer);
            if let Some(unused) = old.filter(|it| Some(it) != self.buffer.as_ref()).flatten() {
                unused.release();
            }
        }
        self.damage.extend(newer.damage);
        self.surface_damage.extend(newer.surface_damage);
        self.callbacks.extend(newer.callbacks);
        self.input = newer.input.or(self.input.take());
        self.scale = newer.scale.or(self.scale);
        self.source = newer.source.or(self.source);
        self.size = newer.size.or(self.size);
        self.geometry = newer.geometry.or(self.geometry);
        self.stack = newer.stack.or(self.stack.take());
    }
}

#[derive(Clone, Default, PartialEq)]
pub enum Role {
    #[default]
    None,
    Window,
    Cursor,
    /// `synced` ones change together with their parent.
    Child { parent: WlSurface, synced: bool },
}

/// A surface's pixels on the GPU.
#[derive(Clone, Copy, PartialEq)]
pub struct Picture {
    pub texture: glow::Texture,
    pub size: (i32, i32),
    pub opaque: bool,
}

pub struct Surface {
    pub pending: Changes,
    /// What a synced child committed, until its parent commits.
    committed: Changes,
    pub role: Role,
    /// Committed, but not on the GPU yet. Given back to the client once it is.
    pub buffer: Option<WlBuffer>,
    /// What of it is new.
    pub damage: Vec<Area>,
    pub picture: Option<Picture>,
    /// Of the last buffer.
    pixels: (i32, i32),
    scale: i32,
    source: Option<Rect>,
    wanted_size: Option<Vec2>,
    pub size: Vec2,
    /// The part of it that counts as the window.
    pub geometry: Option<Rect>,
    /// `None` is all of it.
    input: Option<Region>,
    /// Itself and its children, bottom to top, with their offsets.
    stack: Vec<(WlSurface, Vec2)>,
    callbacks: Vec<WlCallback>,
}

impl Surface {
    fn new(surface: &WlSurface) -> Self {
        Self {
            pending: Changes::default(),
            committed: Changes::default(),
            role: Role::None,
            buffer: None,
            damage: Vec::new(),
            picture: None,
            pixels: (0, 0),
            scale: 1,
            source: None,
            wanted_size: None,
            size: Vec2::ZERO,
            geometry: None,
            input: None,
            stack: vec![(surface.clone(), Vec2::ZERO)],
            callbacks: Vec::new(),
        }
    }

    pub fn has_pixels(&self) -> bool {
        self.pixels != (0, 0)
    }

    /// Wine's client areas are like this: the window around them gets the pointer.
    pub fn is_only_a_picture(&self) -> bool {
        self.input.as_ref().is_some_and(Vec::is_empty)
    }

    /// The part of the buffer that is shown, in the client's scale.
    fn source(&self) -> Rect {
        let (width, height) = self.pixels;
        let all = vec2(width as f32, height as f32) / self.scale as f32;
        self.source
            .unwrap_or(Rect::from_min_size(Pos2::ZERO, all))
    }

    /// The same for the GPU, from 0 to 1.
    pub fn uv(&self) -> Rect {
        let (width, height) = self.pixels;
        let all = vec2(width.max(1) as f32, height.max(1) as f32) / self.scale as f32;
        let source = self.source();
        Rect::from_min_max(
            (source.min.to_vec2() / all).to_pos2(),
            (source.max.to_vec2() / all).to_pos2(),
        )
    }

    fn takes_input_at(&self, at: Pos2) -> bool {
        let inside = |region: &Region| {
            let hit = region.iter().rev().find(|(_, rect)| rect.contains(at));
            hit.is_some_and(|(added, _)| *added)
        };
        Rect::from_min_size(Pos2::ZERO, self.size).contains(at)
            && self.input.as_ref().is_none_or(inside)
    }

    /// Returns whether its size or place changed.
    fn apply(&mut self) -> bool {
        let new = std::mem::take(&mut self.committed);
        let before = (self.size, self.geometry, self.pixels);
        self.scale = new.scale.unwrap_or(self.scale);
        self.source = new.source.unwrap_or(self.source);
        self.wanted_size = new.size.unwrap_or(self.wanted_size);
        self.geometry = new.geometry.or(self.geometry);
        self.input = new.input.unwrap_or(self.input.take());
        self.callbacks.extend(new.callbacks);
        let restacked = new.stack.as_ref().is_some_and(|it| *it != self.stack);
        self.stack = new.stack.unwrap_or(std::mem::take(&mut self.stack));

        if let Some(buffer) = new.buffer {
            let pixels = buffer.as_ref().and_then(Buffer::of);
            self.pixels = pixels.map_or((0, 0), |it| (it.width, it.height));
            if buffer != self.buffer {
                if let Some(unused) = std::mem::replace(&mut self.buffer, buffer) {
                    unused.release();
                }
            }
        }
        let source = self.source();
        self.size = self.wanted_size.unwrap_or(source.size());

        self.damage.extend(new.damage);
        let scale = self.scale as f32;
        let stretch = source.size() / self.size.max(vec2(1.0, 1.0));
        for area in new.surface_damage {
            let pixel = |at: Pos2| (source.min + at.to_vec2() * stretch) * scale;
            let (min, max) = (pixel(area.min).floor(), pixel(area.max).ceil());
            self.damage
                .push([min.x as i32, min.y as i32, max.x as i32, max.y as i32]);
        }
        merge(&mut self.damage);
        restacked || before != (self.size, self.geometry, self.pixels)
    }
}

/// Many small areas cost more than one that covers them all.
fn merge(areas: &mut Vec<Area>) {
    if areas.len() > 8 {
        let all = areas.drain(..).reduce(|all, new| {
            [
                all[0].min(new[0]),
                all[1].min(new[1]),
                all[2].max(new[2]),
                all[3].max(new[3]),
            ]
        });
        areas.extend(all);
    }
}

/// The screen that games see.
struct Output {
    global: GlobalId,
    size: (i32, i32),
}

pub struct Server {
    display: DisplayHandle,
    serial: u32,
    output: Output,
    pub surfaces: HashMap<ObjectId, Surface>,
    /// Bottom to top.
    pub windows: Vec<Window>,
    pub seat: Seat,
    /// Of the phone's screen, in pixels.
    pub screen: Vec2,
    pub fill: bool,
    /// Games see a screen in the shape of the phone's, and not an old one.
    pub is_wide: bool,
    /// The screen shows something older.
    pub changed: bool,
    /// Something else may be under the pointer.
    pub stale_layout: bool,
    /// The GPU can forget them.
    pub dropped_pictures: Vec<Picture>,
}

impl Server {
    pub fn new(display: DisplayHandle) -> Self {
        display.create_global::<Self, WlCompositor, _>(4, Inert(()));
        display.create_global::<Self, WlSubcompositor, _>(1, Inert(()));
        display.create_global::<Self, WlShm, _>(1, ());
        display.create_global::<Self, XdgWmBase, _>(2, Inert(()));
        display.create_global::<Self, WlSeat, _>(8, ());
        display.create_global::<Self, WpViewporter, _>(1, Inert(()));
        display.create_global::<Self, ZwpPointerConstraintsV1, _>(1, Inert(()));
        display.create_global::<Self, ZwpRelativePointerManagerV1, _>(1, Inert(()));
        display.create_global::<Self, WpPointerWarpV1, _>(1, Inert(()));
        let size = (1366, 768);
        let global = display.create_global::<Self, WlOutput, _>(2, size);
        Self {
            display,
            serial: 0,
            output: Output { global, size },
            surfaces: HashMap::new(),
            windows: Vec::new(),
            seat: Seat::new(),
            screen: vec2(1366.0, 768.0),
            fill: false,
            is_wide: true,
            changed: true,
            stale_layout: false,
            dropped_pictures: Vec::new(),
        }
    }

    pub fn serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }

    /// The clock of all events, in milliseconds.
    pub fn time(&self) -> u32 {
        let now = clock_gettime(ClockId::Monotonic);
        (now.tv_sec * 1000 + now.tv_nsec / 1_000_000) as u32
    }

    pub fn output(&self) -> (i32, i32) {
        self.output.size
    }

    pub fn set_screen(&mut self, width: u32, height: u32) {
        self.screen = vec2(width.max(1) as f32, height.max(1) as f32);
        self.place_pointer();
        self.changed = true;
        self.stale_layout = true;
        self.resize_output();
    }

    /// Wine only offers games what fits into the screen, so it is always wide, and large enough
    /// for 1024x768. We scale the picture anyway, and a small screen is less work for Wine.
    pub fn resize_output(&mut self) {
        let shape = (self.screen.max_elem() / self.screen.min_elem()).min(3.0);
        let shape = if self.is_wide { shape } else { 4.0 / 3.0 };
        let wide = vec2(768.0 * shape, 768.0);
        let size = if wide.x < 1024.0 { vec2(1024.0, 1024.0 / shape) } else { wide };
        // Odd sizes don't halve well.
        let even = |it: f32| (it / 2.0).round() as i32 * 2;
        let size = (even(size.x), even(size.y));
        if size != self.output.size {
            // Wine keeps the size it first heard of a screen, so it gets another one.
            let global = self.display.create_global::<Self, WlOutput, _>(2, size);
            let old = std::mem::replace(&mut self.output, Output { global, size });
            self.display.disable_global::<Self>(old.global);
            self.resize_windows();
        }
    }

    /// The surfaces it is in, from the closest one on.
    fn parents(&self, surface: ObjectId) -> impl Iterator<Item = (&WlSurface, bool)> {
        let mut next = surface;
        std::iter::from_fn(move || match &self.surfaces.get(&next)?.role {
            Role::Child { parent, synced } => {
                next = parent.id();
                Some((parent, *synced))
            }
            _ => None,
        })
    }

    fn is_synced(&self, surface: &WlSurface) -> bool {
        self.parents(surface.id()).any(|(_, synced)| synced)
    }

    /// The surface it belongs to in the end, of a window.
    pub fn root(&self, surface: &WlSurface) -> WlSurface {
        let last = self.parents(surface.id()).last();
        last.map_or(surface, |(it, _)| it).clone()
    }

    /// How many surfaces are in each other here.
    fn depth(&self, surface: &WlSurface) -> usize {
        let steps = |id: &ObjectId| self.parents(id.clone()).position(|(it, _)| it == surface);
        self.surfaces.keys().filter_map(steps).max().map_or(1, |it| it + 2)
    }

    fn commit(&mut self, id: &WlSurface) {
        let Some(surface) = self.surfaces.get_mut(&id.id()) else {
            return;
        };
        let new = std::mem::take(&mut surface.pending);
        surface.committed.add(new);
        if !self.is_synced(id) {
            self.apply(id);
        }
    }

    fn apply(&mut self, id: &WlSurface) {
        let Some(surface) = self.surfaces.get_mut(&id.id()) else {
            return;
        };
        let moved = surface.apply();
        let drew = surface.buffer.is_some();
        let children = surface.stack.clone();
        let is_window = surface.role == Role::Window;
        self.stale_layout |= moved;
        self.changed |= moved || drew;
        for (child, _) in &children {
            if child != id && self.is_synced(child) {
                self.apply(child);
            }
        }
        if is_window {
            self.commit_window(id, drew);
        }
    }

    /// Visit a surface and its children, bottom to top, with the place of each.
    pub fn visit(
        &self,
        root: &WlSurface,
        place: TSTransform,
        visit: &mut impl FnMut(&WlSurface, &Surface, TSTransform),
    ) {
        let Some(surface) = self.surfaces.get(&root.id()) else {
            return;
        };
        for (child, offset) in &surface.stack {
            if child != root {
                self.visit(child, place * TSTransform::from_translation(*offset), visit);
            } else if surface.has_pixels() {
                visit(root, surface, place);
            }
        }
    }

    /// The one that takes the pointer there, and where it is.
    pub fn surface_at(
        &self,
        root: &WlSurface,
        place: TSTransform,
        at: Pos2,
    ) -> Option<(WlSurface, TSTransform)> {
        let mut found = None;
        self.visit(root, place, &mut |id, surface, place| {
            if surface.takes_input_at(place.inverse() * at) {
                found = Some((id.clone(), place));
            }
        });
        found
    }

    pub fn awaits_frame(&self) -> bool {
        self.surfaces.values().any(|it| !it.callbacks.is_empty())
    }

    pub fn frame_done(&mut self, time: u32) {
        for surface in self.surfaces.values_mut() {
            surface.callbacks.drain(..).for_each(|it| it.done(time));
        }
    }

    /// Change the order or places of a parent's children, once it commits.
    fn restack(&mut self, child: &WlSurface, change: impl FnOnce(&mut Vec<(WlSurface, Vec2)>)) {
        let Some((parent, _)) = self.parents(child.id()).next() else {
            return;
        };
        let parent = parent.id();
        if let Some(parent) = self.surfaces.get_mut(&parent) {
            let latest = parent.committed.stack.as_ref().unwrap_or(&parent.stack);
            change(parent.pending.stack.get_or_insert_with(|| latest.clone()));
        }
    }

    /// Whether the surface could take it: it can only have one at a time.
    pub fn set_role(&mut self, surface: &WlSurface, role: Role) -> bool {
        let Some(state) = self.surfaces.get_mut(&surface.id()) else {
            return true;
        };
        let free = matches!(state.role, Role::None);
        if free {
            state.role = role;
        }
        free
    }

    /// What it was used for is gone. It can be used for something else now.
    pub fn end_role(&mut self, surface: &WlSurface) {
        if let Some(state) = self.surfaces.get_mut(&surface.id()) {
            state.role = Role::None;
            state.geometry = None;
        }
    }

    fn set_synced(&mut self, child: &WlSurface, value: bool) {
        if let Some(surface) = self.surfaces.get_mut(&child.id()) {
            if let Role::Child { synced, .. } = &mut surface.role {
                *synced = value;
            }
        }
    }

    /// It keeps its own stack and picture: Wine takes client areas out of their window and puts
    /// them back.
    fn forget_child(&mut self, child: &WlSurface) {
        for (id, surface) in &mut self.surfaces {
            if *id == child.id() {
                continue;
            }
            let stacks = [&mut surface.pending.stack, &mut surface.committed.stack];
            for stack in stacks.into_iter().flatten().chain([&mut surface.stack]) {
                stack.retain(|(it, _)| it != child);
            }
        }
        self.changed = true;
        self.stale_layout = true;
    }
}

impl Dispatch<WlCompositor, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WlCompositor,
        request: wl_compositor::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_compositor::Request::CreateSurface { id } => {
                let id = init.init(id, ());
                server.surfaces.insert(id.id(), Surface::new(&id));
            }
            wl_compositor::Request::CreateRegion { id } => {
                init.init(id, Mutex::new(Region::new()));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegion, Mutex<Region>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlRegion,
        request: wl_region::Request,
        region: &Mutex<Region>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use wl_region::Request::{Add, Subtract};
        #[rustfmt::skip]
        let part = match request {
            Add { x, y, width, height } => (true, rect(x, y, width, height)),
            Subtract { x, y, width, height } => (false, rect(x, y, width, height)),
            _ => return,
        };
        region
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(part);
    }
}

pub fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect::from_min_size(pos2(x as f32, y as f32), vec2(width as f32, height as f32))
}

impl Dispatch<WlSurface, ()> for Server {
    #[rustfmt::skip]
    fn request(
        server: &mut Self,
        _: &Client,
        resource: &WlSurface,
        request: wl_surface::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let Some(surface) = server.surfaces.get_mut(&resource.id()) else {
            return;
        };
        let new = &mut surface.pending;
        match request {
            wl_surface::Request::Attach { buffer, .. } => new.buffer = Some(buffer),
            wl_surface::Request::Damage { x, y, width, height } => {
                new.surface_damage.push(rect(x, y, width, height));
            }
            wl_surface::Request::DamageBuffer { x, y, width, height } => {
                new.damage.push([x, y, x.saturating_add(width), y.saturating_add(height)]);
            }
            wl_surface::Request::Frame { callback } => {
                new.callbacks.push(init.init(callback, Inert(())));
            }
            wl_surface::Request::SetInputRegion { region } => {
                let region = region.as_ref().and_then(|it| it.data::<Mutex<Region>>());
                let copy = |it: &Mutex<Region>| {
                    it.lock().unwrap_or_else(PoisonError::into_inner).clone()
                };
                new.input = Some(region.map(copy));
            }
            wl_surface::Request::SetBufferScale { scale } => new.scale = Some(scale.max(1)),
            wl_surface::Request::Commit => server.commit(resource),
            _ => {}
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, surface: &WlSurface, _: &()) {
        server.forget_child(surface);
        server.seat.forget(surface);
        server.forget_window(surface);
        if let Some(state) = server.surfaces.remove(&surface.id()) {
            let buffers = state.buffer.into_iter().chain(state.committed.buffer.flatten());
            buffers.for_each(|it| it.release());
            server.dropped_pictures.extend(state.picture);
        }
    }
}

impl Dispatch<WlSubcompositor, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        compositor: &WlSubcompositor,
        request: wl_subcompositor::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let wl_subcompositor::Request::GetSubsurface {
            id,
            surface,
            parent,
        } = request
        else {
            return;
        };
        let above = server.parents(parent.id()).count();
        if server.root(&parent) == surface || above + server.depth(&surface) > DEPTH {
            let error = wl_subcompositor::Error::BadParent;
            return compositor.post_error(error, "The surface can't be in there");
        }
        let role = Role::Child {
            parent,
            synced: true,
        };
        if !server.set_role(&surface, role) {
            let error = wl_subcompositor::Error::BadSurface;
            return compositor.post_error(error, "The surface is used already");
        }
        server.restack(&surface, |stack| stack.push((surface.clone(), Vec2::ZERO)));
        init.init(id, surface);
    }
}

impl Dispatch<WlSubsurface, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WlSubsurface,
        request: wl_subsurface::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut place = |sibling: &WlSurface, above: usize| {
            server.restack(surface, |stack| {
                let Some(from) = stack.iter().position(|(it, _)| it == surface) else {
                    return;
                };
                let moved = stack.remove(from);
                let to = stack.iter().position(|(it, _)| it == sibling);
                stack.insert(to.map_or(from, |to| to + above), moved);
            });
        };
        match request {
            wl_subsurface::Request::SetPosition { x, y } => server.restack(surface, |stack| {
                if let Some((_, offset)) = stack.iter_mut().find(|(it, _)| it == surface) {
                    *offset = vec2(x as f32, y as f32);
                }
            }),
            wl_subsurface::Request::PlaceAbove { sibling } => place(&sibling, 1),
            wl_subsurface::Request::PlaceBelow { sibling } => place(&sibling, 0),
            wl_subsurface::Request::SetSync => server.set_synced(surface, true),
            wl_subsurface::Request::SetDesync => {
                server.set_synced(surface, false);
                if !server.is_synced(surface) {
                    server.apply(surface);
                }
            }
            _ => {}
        }
    }

    fn destroyed(server: &mut Self, _: ClientId, _: &WlSubsurface, surface: &WlSurface) {
        server.forget_child(surface);
        server.end_role(surface);
    }
}

impl GlobalDispatch<WlShm, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlShm>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let shm = init.init(resource, ());
        shm.format(wl_shm::Format::Argb8888);
        shm.format(wl_shm::Format::Xrgb8888);
    }
}

impl Dispatch<WlShm, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlShm,
        request: wl_shm::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_shm::Request::CreatePool { id, fd, .. } = request {
            init.init(id, Arc::new(fd));
        }
    }
}

impl Dispatch<WlShmPool, Arc<OwnedFd>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        pool: &WlShmPool,
        request: wl_shm_pool::Request,
        file: &Arc<OwnedFd>,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let wl_shm_pool::Request::CreateBuffer {
            id,
            offset,
            width,
            height,
            stride,
            format,
        } = request
        else {
            return;
        };
        use wl_shm::Format::{Argb8888, Xrgb8888};
        let opaque = match format {
            WEnum::Value(Argb8888) => false,
            WEnum::Value(Xrgb8888) => true,
            _ => return pool.post_error(wl_shm::Error::InvalidFormat, "Unsupported format"),
        };
        match Buffer::map(file, offset, stride, (width, height), opaque) {
            Some(buffer) => {
                init.init(id, Inert(buffer));
            }
            None => pool.post_error(
                wl_shm::Error::InvalidStride,
                "The buffer is not in the file",
            ),
        }
    }
}

impl Dispatch<WpViewporter, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpViewporter,
        request: wp_viewporter::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_viewporter::Request::GetViewport { id, surface } = request {
            init.init(id, surface);
        }
    }
}

impl Dispatch<WpViewport, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WpViewport,
        request: wp_viewport::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(surface) = server.surfaces.get_mut(&surface.id()) else {
            return;
        };
        match request {
            // -1 takes it away.
            wp_viewport::Request::SetSource {
                x,
                y,
                width,
                height,
            } => {
                let source = Rect::from_min_size(
                    pos2(x as f32, y as f32),
                    vec2(width as f32, height as f32),
                );
                surface.pending.source = Some((width > 0.0 && height > 0.0).then_some(source));
            }
            wp_viewport::Request::SetDestination { width, height } => {
                let size = vec2(width as f32, height as f32);
                surface.pending.size = Some((width > 0 && height > 0).then_some(size));
            }
            wp_viewport::Request::Destroy => {
                surface.pending.source = Some(None);
                surface.pending.size = Some(None);
            }
            _ => {}
        }
    }
}

impl GlobalDispatch<WlOutput, (i32, i32)> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlOutput>,
        (width, height): &(i32, i32),
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(resource, Inert(()));
        output.geometry(
            0,
            0,
            // As if it had 96 dots per inch.
            width * 254 / 960,
            height * 254 / 960,
            wl_output::Subpixel::Unknown,
            "Local Desktop Arcade".into(),
            "Phone".into(),
            wl_output::Transform::Normal,
        );
        output.mode(wl_output::Mode::Current, *width, *height, 60_000);
        if output.version() >= 2 {
            output.scale(1);
            output.done();
        }
    }
}

/// User data of objects whose requests don't matter to us, and of globals that say nothing when
/// bound.
pub struct Inert<T>(pub T);

impl<I: Resource + 'static, T> Dispatch<I, Inert<T>> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &I,
        _: I::Request,
        _: &Inert<T>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl<I: Resource + 'static> GlobalDispatch<I, Inert<()>> for Server
where
    Self: Dispatch<I, ()>,
{
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<I>,
        _: &Inert<()>,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}
