//! Fingers, a mouse and keys, as the pointer and the keyboard of a computer.

use std::{
    io::Write,
    os::fd::{AsFd, OwnedFd},
};

use egui::{emath::TSTransform, pos2, vec2, Pos2, Rect, Vec2};
use rustix::fs::{memfd_create, MemfdFlags};
use wayland_protocols::wp::{
    pointer_constraints::zv1::server::{
        zwp_locked_pointer_v1::{self, ZwpLockedPointerV1},
        zwp_pointer_constraints_v1::{self, ZwpPointerConstraintsV1},
    },
    pointer_warp::v1::server::wp_pointer_warp_v1::{self, WpPointerWarpV1},
    relative_pointer::zv1::server::{
        zwp_relative_pointer_manager_v1::{self, ZwpRelativePointerManagerV1},
        zwp_relative_pointer_v1::ZwpRelativePointerV1,
    },
};
use wayland_server::{
    protocol::{
        wl_keyboard::{KeyState, KeymapFormat, WlKeyboard},
        wl_pointer::{self, Axis, AxisSource, ButtonState, WlPointer},
        wl_seat::{self, Capability, WlSeat},
        wl_surface::WlSurface,
    },
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};

use super::server::{Inert, Role, Server};

/// A layout that only needs what is in it, as text for libxkbcommon.
const KEYMAP: &str = concat!(include_str!("us.xkb"), "\0");

/// Codes of Linux, as in input-event-codes.h.
pub const LEFT: u32 = 0x110;
pub const RIGHT: u32 = 0x111;
const SHIFT: u32 = 42;
const CAPS_LOCK: u32 = 58;
const NUM_LOCK: u32 = 69;

/// The keys that change others, and their bit in the keymap.
const MODIFIERS: [(u32, u32); 8] = [
    (SHIFT, 1),
    (54, 1),
    (29, 4),
    (97, 4),
    (56, 8),
    (100, 8),
    (125, 64),
    (126, 64),
];

/// Milliseconds until a held key repeats, and how often it does in a second.
const REPEAT: (i32, i32) = (500, 25);

/// How much a notch of the wheel scrolls.
const WHEEL_STEP: f32 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Down,
    Move,
    Up,
    Cancel,
}

/// How often a game has to move the hidden pointer itself, until it is taken for one that only
/// wants to know which way the mouse goes.
const WARPS: u32 = 3;

/// A game holds the pointer while it is over this surface, to look around with the mouse.
struct Lock {
    object: ZwpLockedPointerV1,
    surface: WlSurface,
    /// Where the game wants the pointer afterwards.
    then: Option<Pos2>,
    is_active: bool,
}

struct Finger {
    id: i32,
    from: Pos2,
    /// It didn't go anywhere yet.
    rests: bool,
}

pub struct Seat {
    pointers: Vec<WlPointer>,
    relative_pointers: Vec<ZwpRelativePointerV1>,
    locked: Vec<Lock>,
    /// The game hid the pointer, and how often it moved it since then.
    is_hidden: bool,
    warps: u32,
    /// Where the finger was last.
    touched: Pos2,
    keyboards: Vec<WlKeyboard>,
    keymap: Option<OwnedFd>,
    /// On the screen, in pixels.
    pointer: Pos2,
    /// The surface under the pointer, and where it is on the screen.
    hovered: Option<(WlSurface, TSTransform)>,
    buttons: Vec<u32>,
    /// The finger that is the pointer, and the one for the right button.
    finger: Option<Finger>,
    second: Option<i32>,
    /// There is a mouse, so the game's mouse pointer is of use.
    has_mouse: bool,
    /// What the game draws at the pointer, and which point of it is the tip.
    cursor: Option<(WlSurface, Vec2)>,
    /// What the wheel turned since its last whole notch.
    wheel: Vec2,
    focus: Option<WlSurface>,
    keys: Vec<u32>,
    /// Bits of `Caps Lock` and `Num Lock`.
    locks: u32,
}

/// Those of the client the surface belongs to.
fn of<'a, R: Resource>(all: &'a [R], surface: &WlSurface) -> impl Iterator<Item = &'a R> {
    let id = surface.id();
    all.iter().filter(move |it| it.id().same_client_as(&id))
}

fn frame(pointer: &WlPointer) {
    if pointer.version() >= 5 {
        pointer.frame();
    }
}

fn share_keymap() -> std::io::Result<OwnedFd> {
    let mut file = std::fs::File::from(memfd_create("keymap", MemfdFlags::CLOEXEC)?);
    file.write_all(KEYMAP.as_bytes())?;
    Ok(file.into())
}

impl Seat {
    pub fn new() -> Self {
        Self {
            pointers: Vec::new(),
            relative_pointers: Vec::new(),
            locked: Vec::new(),
            is_hidden: false,
            warps: 0,
            touched: Pos2::ZERO,
            keyboards: Vec::new(),
            keymap: share_keymap()
                .inspect_err(|error| log::error!("Failed to share the keymap: {error}"))
                .ok(),
            pointer: pos2(-1.0, -1.0),
            hovered: None,
            buttons: Vec::new(),
            finger: None,
            second: None,
            has_mouse: false,
            cursor: None,
            wheel: Vec2::ZERO,
            focus: None,
            keys: Vec::new(),
            locks: 0,
        }
    }

    pub fn forget(&mut self, surface: &WlSurface) {
        self.hovered.take_if(|(it, _)| it == surface);
        self.cursor.take_if(|(it, _)| it == surface);
        self.focus.take_if(|it| it == surface);
        self.locked.retain(|it| it.surface != *surface);
    }

    fn is_locked(&self) -> bool {
        self.locked.iter().any(|it| it.is_active)
    }

    /// The game only cares for the way that the mouse goes, and not for where it is.
    fn is_led(&self) -> bool {
        self.is_locked() || self.is_hidden && self.warps >= WARPS
    }

    fn update_locks(&mut self) {
        let hovered = self.hovered.as_ref().map(|it| &it.0);
        for lock in &mut self.locked {
            let is_active = hovered == Some(&lock.surface);
            if std::mem::replace(&mut lock.is_active, is_active) != is_active {
                if is_active { lock.object.locked() } else { lock.object.unlocked() }
            }
        }
    }

    /// `at` is on the surface.
    fn warp(&mut self, surface: &WlSurface, at: Pos2) {
        if let Some((_, place)) = self.hovered.as_ref().filter(|it| it.0 == *surface) {
            self.pointer = *place * at;
            self.warps += 1;
        }
    }

    /// Where to draw the game's mouse pointer, if there is a mouse.
    pub fn cursor(&self) -> Option<(&WlSurface, TSTransform)> {
        let (_, place) = self.hovered.as_ref().filter(|_| self.has_mouse)?;
        let (surface, tip) = self.cursor.as_ref()?;
        let at = self.pointer.to_vec2() - *tip * place.scaling;
        Some((surface, TSTransform::new(at.round(), place.scaling)))
    }

    /// If the pointer is over a surface of the same client.
    fn enter(&self, pointer: &WlPointer, serial: u32) {
        let hovered = self.hovered.as_ref();
        let ours = hovered.filter(|(it, _)| it.id().same_client_as(&pointer.id()));
        if let Some((surface, place)) = ours {
            let at = place.inverse() * self.pointer;
            pointer.enter(serial, surface, at.x as f64, at.y as f64);
            frame(pointer);
        }
    }

    /// If a surface of the same client has the keys.
    fn enter_keyboard(&self, keyboard: &WlKeyboard, serial: u32) {
        let focus = self.focus.as_ref();
        if let Some(focus) = focus.filter(|it| it.id().same_client_as(&keyboard.id())) {
            let keys = self.keys.iter().copied().flat_map(u32::to_ne_bytes);
            keyboard.enter(serial, focus, keys.collect());
            self.send_modifiers(keyboard, serial);
        }
    }

    fn send_modifiers(&self, keyboard: &WlKeyboard, serial: u32) {
        let held = MODIFIERS.iter().filter(|(key, _)| self.keys.contains(key));
        let held = held.fold(0, |all, (_, bit)| all | bit);
        keyboard.modifiers(serial, held, 0, self.locks, 0);
    }
}

impl Server {
    /// Look again at what is under the pointer. While a button is held, it stays the same surface.
    pub fn hover(&mut self) {
        let at = self.seat.pointer;
        let shown = self.shown();
        let new = if self.seat.buttons.is_empty() {
            let mut windows = shown.iter().rev();
            windows.find_map(|it| self.surface_at(&it.surface, it.place, at))
        } else {
            let same = self.seat.hovered.clone();
            same.map(|(held, mut place)| {
                for window in &shown {
                    self.visit(&window.surface, window.place, &mut |id, _, now| {
                        if *id == held {
                            place = now;
                        }
                    });
                }
                (held, place)
            })
        };
        let serial = self.serial();
        let old = std::mem::replace(&mut self.seat.hovered, new);
        let seat = &mut self.seat;
        let is_same = old.as_ref().map(|it| &it.0) == seat.hovered.as_ref().map(|it| &it.0);
        if is_same {
            return;
        }
        if let Some((old, _)) = old {
            for pointer in of(&seat.pointers, &old) {
                pointer.leave(serial, &old);
                frame(pointer);
            }
        }
        self.changed |= seat.cursor.take().is_some() && seat.has_mouse;
        (seat.is_hidden, seat.warps) = (false, 0);
        seat.update_locks();
        seat.pointers.iter().for_each(|it| seat.enter(it, serial));
    }

    /// A mouse is over a game before it clicks, and some games lose the first click otherwise.
    pub fn place_pointer(&mut self) {
        if self.seat.pointer.x < 0.0 {
            self.seat.pointer = (self.screen / 2.0).to_pos2();
        }
    }

    fn move_to(&mut self, at: Pos2) {
        let by = at - std::mem::replace(&mut self.seat.pointer, at);
        self.hover();
        self.send_motion(by, true);
        self.changed |= self.seat.cursor().is_some();
    }

    fn send_motion(&mut self, by: Vec2, has_place: bool) {
        let time = self.time();
        let seat = &self.seat;
        let Some((surface, place)) = &seat.hovered else { return };
        let (at, by) = (place.inverse() * seat.pointer, by / place.scaling);
        let (x, y) = (by.x as f64, by.y as f64);
        for pointer in of(&seat.relative_pointers, surface) {
            // In microseconds.
            let time = time as u64 * 1000;
            pointer.relative_motion((time >> 32) as u32, time as u32, x, y, x, y);
        }
        for pointer in of(&seat.pointers, surface) {
            if has_place {
                pointer.motion(time, at.x as f64, at.y as f64);
            }
            frame(pointer);
        }
    }

    /// For what has no place on the screen itself.
    pub fn move_by(&mut self, by: Vec2) {
        self.seat.has_mouse = true;
        self.lead(by);
    }

    fn lead(&mut self, by: Vec2) {
        if self.seat.is_locked() {
            return self.send_motion(by, false);
        }
        self.move_to((self.seat.pointer + by).clamp(Pos2::ZERO, (self.screen - Vec2::splat(1.0)).to_pos2()));
    }

    /// The pointer goes to the finger, or the same way as the finger in games that lead it.
    fn follow(&mut self, at: Pos2, is_new: bool) {
        let by = at - std::mem::replace(&mut self.seat.touched, at);
        let held = self.seat.hovered.clone().filter(|_| self.seat.is_locked());
        match held {
            // Wine holds it in all full screen games that draw their own. It may still come in
            // anywhere, and only then goes by the way.
            Some(_) if is_new => {
                self.seat.pointer = Pos2::new(-1.0, -1.0);
                self.hover();
                self.seat.pointer = at;
                self.hover();
            }
            Some((surface, place)) => {
                let size = self.surfaces.get(&surface.id()).map_or(Vec2::ZERO, |it| it.size);
                let at = place.mul_rect(Rect::from_min_size(Pos2::ZERO, size)).clamp(at);
                let by = at - std::mem::replace(&mut self.seat.pointer, at);
                self.send_motion(by, false);
            }
            None if !self.seat.is_led() => self.move_to(at),
            None if is_new => {}
            None => self.lead(by),
        }
    }

    /// There is a mouse, whose way should not end at the edge of the screen.
    pub fn wants_capture(&self) -> bool {
        self.seat.has_mouse && self.seat.is_led()
    }

    pub fn button(&mut self, button: u32, pressed: bool) {
        let held = self.seat.buttons.contains(&button);
        let Some((surface, _)) = self.seat.hovered.clone() else {
            return self.seat.buttons.clear();
        };
        if held == pressed {
            return;
        }
        let state = if pressed {
            self.seat.buttons.push(button);
            self.focus(Some(self.root(&surface)));
            ButtonState::Pressed
        } else {
            self.seat.buttons.retain(|it| *it != button);
            ButtonState::Released
        };
        let (serial, time) = (self.serial(), self.time());
        for pointer in of(&self.seat.pointers, &surface) {
            pointer.button(serial, time, button, state);
            frame(pointer);
        }
        if self.seat.buttons.is_empty() {
            self.stale_layout = true;
        }
    }

    pub fn mouse(&mut self, at: Pos2) {
        self.seat.has_mouse = true;
        self.move_to(at);
    }

    /// Fingers press where they are, as games have large buttons and things to drag. Another one
    /// next to a finger that rests is the right button.
    pub fn touch(&mut self, id: i32, phase: Phase, at: Pos2) {
        self.changed |= self.seat.cursor().is_some();
        self.seat.has_mouse = false;
        let near = self.screen.min_elem() / 40.0;
        let mut is_first = self.seat.finger.as_ref().is_some_and(|it| it.id == id);
        if is_first && phase == Phase::Down {
            // Nobody told us that it went up.
            self.touch(id, Phase::Cancel, at);
            is_first = false;
        }
        match phase {
            Phase::Down => match &self.seat.finger {
                None => {
                    self.follow(at, true);
                    // Not a hand that holds the phone next to the picture.
                    if self.seat.hovered.is_some() {
                        self.seat.finger = Some(Finger {
                            id,
                            from: at,
                            rests: true,
                        });
                        self.button(LEFT, true);
                    }
                }
                Some(finger) if finger.rests && self.seat.second.is_none() => {
                    self.seat.second = Some(id);
                    self.button(LEFT, false);
                    self.button(RIGHT, true);
                }
                Some(_) => {}
            },
            Phase::Move => {
                if let Some(finger) = self.seat.finger.as_mut().filter(|_| is_first) {
                    finger.rests &= finger.from.distance(at) < near;
                    self.follow(at, false);
                }
            }
            Phase::Up => {
                if is_first {
                    self.follow(at, false);
                    self.seat.finger = None;
                    self.button(LEFT, false);
                }
                if is_first || self.seat.second == Some(id) {
                    self.seat.second = None;
                    self.button(RIGHT, false);
                }
            }
            Phase::Cancel => {
                self.seat.finger = None;
                self.seat.second = None;
                self.button(LEFT, false);
                self.button(RIGHT, false);
            }
        }
    }

    /// By notches of a wheel, positive right and down. Wine only listens to those, and old games
    /// only to whole ones.
    pub fn scroll(&mut self, by: Vec2) {
        let time = self.time();
        self.seat.wheel += by;
        let by = vec2(self.seat.wheel.x.trunc(), self.seat.wheel.y.trunc());
        self.seat.wheel -= by;
        if by == Vec2::ZERO {
            return;
        }
        let Some((surface, _)) = &self.seat.hovered else {
            return;
        };
        for pointer in of(&self.seat.pointers, surface) {
            if pointer.version() >= 5 {
                pointer.axis_source(AxisSource::Wheel);
            }
            for (axis, value) in [(Axis::HorizontalScroll, by.x), (Axis::VerticalScroll, by.y)] {
                if value == 0.0 {
                    continue;
                }
                if pointer.version() >= 8 {
                    pointer.axis_value120(axis, (value * 120.0) as i32);
                } else if pointer.version() >= 5 {
                    pointer.axis_discrete(axis, value as i32);
                }
                pointer.axis(time, axis, (value * WHEEL_STEP) as f64);
            }
            frame(pointer);
        }
    }

    /// Give the keys to this window. That is also what makes it the active one for Wine.
    pub fn focus(&mut self, window: Option<WlSurface>) {
        if window == self.seat.focus {
            return;
        }
        let serial = self.serial();
        let seat = &mut self.seat;
        if let Some(old) = std::mem::replace(&mut seat.focus, window) {
            of(&seat.keyboards, &old).for_each(|it| it.leave(serial, &old));
        }
        let keyboards = seat.keyboards.iter();
        keyboards.for_each(|it| seat.enter_keyboard(it, serial));
    }

    pub fn key(&mut self, key: u32, pressed: bool) {
        let (serial, time) = (self.serial(), self.time());
        let seat = &mut self.seat;
        // Android repeats held keys. Wine does that itself. Keys without a code are 0.
        if key == 0 || seat.keys.contains(&key) == pressed {
            return;
        }
        if pressed {
            seat.keys.push(key);
        } else {
            seat.keys.retain(|it| *it != key);
        }
        seat.locks ^= match key {
            CAPS_LOCK if pressed => 2,
            NUM_LOCK if pressed => 16,
            _ => 0,
        };
        let state = if pressed { KeyState::Pressed } else { KeyState::Released };
        let changes_others = MODIFIERS.iter().any(|(it, _)| *it == key);
        let changes_others = changes_others || [CAPS_LOCK, NUM_LOCK].contains(&key);
        let Some(focus) = &seat.focus else {
            return;
        };
        for keyboard in of(&seat.keyboards, focus) {
            keyboard.key(serial, time, key, state);
            if changes_others {
                seat.send_modifiers(keyboard, serial);
            }
        }
    }
}

impl GlobalDispatch<WlSeat, ()> for Server {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlSeat>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let seat = init.init(resource, ());
        // Fingers move the pointer: Wine doesn't understand touches.
        seat.capabilities(Capability::Pointer | Capability::Keyboard);
        if seat.version() >= 2 {
            seat.name("seat0".into());
        }
    }
}

impl Dispatch<WlSeat, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WlSeat,
        request: wl_seat::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let serial = server.serial();
        let seat = &mut server.seat;
        match request {
            wl_seat::Request::GetPointer { id } => {
                let pointer = init.init(id, ());
                seat.enter(&pointer, serial);
                seat.pointers.push(pointer);
            }
            wl_seat::Request::GetKeyboard { id } => {
                let keyboard = init.init(id, ());
                if let Some(keymap) = &seat.keymap {
                    let size = KEYMAP.len() as u32;
                    keyboard.keymap(KeymapFormat::XkbV1, keymap.as_fd(), size);
                }
                if keyboard.version() >= 4 {
                    let (delay, rate) = REPEAT;
                    keyboard.repeat_info(rate, delay);
                }
                seat.enter_keyboard(&keyboard, serial);
                seat.keyboards.push(keyboard);
            }
            wl_seat::Request::GetTouch { id } => {
                init.init(id, Inert(()));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        pointer: &WlPointer,
        request: wl_pointer::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let wl_pointer::Request::SetCursor {
            surface,
            hotspot_x,
            hotspot_y,
            ..
        } = request
        else {
            return;
        };
        if let Some(surface) = &surface {
            let state = server.surfaces.get(&surface.id());
            let is_cursor = state.is_some_and(|it| it.role == Role::Cursor);
            if !is_cursor && !server.set_role(surface, Role::Cursor) {
                let error = wl_pointer::Error::Role;
                return pointer.post_error(error, "The surface is used already");
            }
        }
        let seat = &mut server.seat;
        let hovered = seat.hovered.as_ref();
        if hovered.is_some_and(|(it, _)| it.id().same_client_as(&pointer.id())) {
            let tip = vec2(hotspot_x as f32, hotspot_y as f32);
            seat.is_hidden = surface.is_none();
            seat.warps *= seat.is_hidden as u32;
            seat.cursor = surface.map(|it| (it, tip));
            server.changed |= seat.has_mouse;
        }
    }

    fn destroyed(
        server: &mut Self,
        _: wayland_server::backend::ClientId,
        pointer: &WlPointer,
        _: &(),
    ) {
        server.seat.pointers.retain(|it| it != pointer);
    }
}

impl Dispatch<WlKeyboard, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlKeyboard,
        _: <WlKeyboard as Resource>::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        server: &mut Self,
        _: wayland_server::backend::ClientId,
        keyboard: &WlKeyboard,
        _: &(),
    ) {
        server.seat.keyboards.retain(|it| it != keyboard);
    }
}

impl Dispatch<ZwpPointerConstraintsV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZwpPointerConstraintsV1,
        request: zwp_pointer_constraints_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwp_pointer_constraints_v1::Request::LockPointer { id, surface, .. } => {
                let object = init.init(id, ());
                server.seat.locked.push(Lock { object, surface, then: None, is_active: false });
                server.seat.update_locks();
            }
            // Wine itself keeps the pointer inside.
            zwp_pointer_constraints_v1::Request::ConfinePointer { id, .. } => init.init(id, Inert(())).confined(),
            _ => {}
        }
    }
}

impl Dispatch<ZwpLockedPointerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        object: &ZwpLockedPointerV1,
        request: zwp_locked_pointer_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_locked_pointer_v1::Request::SetCursorPositionHint { surface_x, surface_y } = request {
            let mut locked = server.seat.locked.iter_mut();
            if let Some(lock) = locked.find(|it| it.object == *object) {
                lock.then = Some(pos2(surface_x as f32, surface_y as f32));
            }
        }
    }

    fn destroyed(
        server: &mut Self,
        _: wayland_server::backend::ClientId,
        object: &ZwpLockedPointerV1,
        _: &(),
    ) {
        let seat = &mut server.seat;
        let Some(at) = seat.locked.iter().position(|it| it.object == *object) else { return };
        let lock = seat.locked.remove(at);
        if let Some(then) = lock.then.filter(|_| lock.is_active) {
            seat.warp(&lock.surface, then);
        }
    }
}

impl Dispatch<ZwpRelativePointerManagerV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &ZwpRelativePointerManagerV1,
        request: zwp_relative_pointer_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_relative_pointer_manager_v1::Request::GetRelativePointer { id, .. } = request {
            server.seat.relative_pointers.push(init.init(id, ()));
        }
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpRelativePointerV1,
        _: <ZwpRelativePointerV1 as Resource>::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        server: &mut Self,
        _: wayland_server::backend::ClientId,
        object: &ZwpRelativePointerV1,
        _: &(),
    ) {
        server.seat.relative_pointers.retain(|it| it != object);
    }
}

impl Dispatch<WpPointerWarpV1, ()> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &WpPointerWarpV1,
        request: wp_pointer_warp_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wp_pointer_warp_v1::Request::WarpPointer { surface, x, y, .. } = request {
            server.seat.warp(&surface, pos2(x as f32, y as f32));
            server.changed |= server.seat.cursor().is_some();
        }
    }
}
