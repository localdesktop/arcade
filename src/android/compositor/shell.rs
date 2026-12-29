//! Windows: where they are on the screen, and how large they should be.

use egui::{emath::TSTransform, vec2, Pos2, Rect, Vec2};
use wayland_protocols::xdg::shell::server::{
    xdg_popup::XdgPopup,
    xdg_positioner::XdgPositioner,
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, State, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_server::{
    backend::ClientId, protocol::wl_surface::WlSurface, Client, DataInit, Dispatch, DisplayHandle,
    Resource,
};

use super::server::{rect, Inert, Role, Server};

/// At most what the borders and the title take. A menu would be more, and stays.
const FRAME: Vec2 = vec2(10.0, 34.0);
/// Anything smaller isn't for people: some games have such a window until theirs is ready.
const SMALLEST: f32 = 32.0;

pub struct Window {
    pub surface: WlSurface,
    xdg: XdgSurface,
    pub toplevel: XdgToplevel,
    pub title: String,
    fullscreen: bool,
    maximized: bool,
    minimized: bool,
    /// It was told how large to be.
    configured: bool,
    /// It has a picture.
    pub mapped: bool,
}

impl Window {
    pub fn is_shown(&self) -> bool {
        self.mapped && !self.minimized
    }
}

/// A window on the screen.
pub struct Shown {
    pub surface: WlSurface,
    pub place: TSTransform,
    /// The part of its own picture that matters. Its children can be anywhere.
    pub clip: Rect,
}

impl Server {
    /// The windows to draw, bottom to top. The first one is the game, fitted to the screen. Others
    /// are in the middle of it: Wayland doesn't tell where they should be.
    pub fn shown(&self) -> Vec<Shown> {
        let windows = || self.windows.iter().filter(|it| it.is_shown());
        let size = |it: &Window| self.geometry(&it.surface).size();
        let area = |it: &Window| size(it).x * size(it).y;
        let largest = || windows().max_by(|a, b| area(a).total_cmp(&area(b)));
        let Some(game) = windows().rfind(|it| it.fullscreen).or_else(largest) else {
            return Vec::new();
        };
        let picture = self.picture(game);
        let center = (self.screen / 2.0).to_pos2();
        let put = |clip: Rect, scale: f32| {
            let corner = center - clip.center().to_vec2() * scale;
            TSTransform::new(corner.to_vec2().round(), scale)
        };
        let ratio = self.screen / picture.size();
        let scale = if self.fill { ratio.max_elem() } else { ratio.min_elem() };
        let above = windows()
            .skip_while(|it| it.surface != game.surface)
            .skip(1)
            .map(|it| {
                let clip = self.geometry(&it.surface);
                let scale = scale.min((self.screen / clip.size()).min_elem());
                (it, clip, put(clip, scale))
            });
        [(game, picture, put(picture, scale))]
            .into_iter()
            .chain(above)
            .map(|(window, clip, place)| Shown {
                surface: window.surface.clone(),
                place,
                clip,
            })
            .collect()
    }

    fn geometry(&self, surface: &WlSurface) -> Rect {
        let Some(state) = self.surfaces.get(&surface.id()) else {
            return rect(0, 0, 1, 1);
        };
        let geometry = state.geometry;
        let geometry = geometry.unwrap_or(Rect::from_min_size(Pos2::ZERO, state.size));
        Rect::from_min_size(geometry.min, geometry.size().max(vec2(1.0, 1.0)))
    }

    /// The part of a game's window that it draws to, without the frame. For a game that changed the
    /// resolution, Wine makes a window as large as the screen, with the picture in the middle.
    fn picture(&self, window: &Window) -> Rect {
        let all = self.geometry(&window.surface);
        let (width, height) = self.output();
        let is_screen = all.width() >= width as f32 && all.height() >= height as f32;
        let mut picture = None;
        let place = TSTransform::IDENTITY;
        self.visit(&window.surface, place, &mut |id, surface, place| {
            let part = place * Rect::from_min_size(Pos2::ZERO, surface.size);
            let rest = all.size() - part.size();
            let spans = match is_screen {
                // Some rounding aside, it touches the edges of the screen.
                true => rest.min_elem() <= 2.0,
                false => rest.x <= FRAME.x && rest.y <= FRAME.y,
            };
            let inside = all.expand(2.0).contains_rect(part);
            if *id != window.surface && surface.is_only_a_picture() && spans && inside {
                picture = Some(part);
            }
        });
        picture.unwrap_or(all)
    }

    fn find(&mut self, surface: &WlSurface) -> Option<usize> {
        self.windows.iter().position(|it| it.surface == *surface)
    }

    /// Tell a window how large to be. Wine decides that itself, except for these states.
    fn configure(&mut self, index: usize) {
        let serial = self.serial();
        let (width, height) = self.output();
        let window = &mut self.windows[index];
        let states = [
            (window.fullscreen, State::Fullscreen),
            (window.maximized, State::Maximized),
        ];
        let states = states.iter().filter(|(on, _)| *on);
        let states: Vec<u8> = states
            .flat_map(|(_, it)| (*it as u32).to_ne_bytes())
            .collect();
        let (width, height) = if states.is_empty() { (0, 0) } else { (width, height) };
        window.toplevel.configure(width, height, states);
        window.xdg.configure(serial);
        window.configured = true;
    }

    /// The screen has another size now.
    pub fn resize_windows(&mut self) {
        for index in 0..self.windows.len() {
            let window = &self.windows[index];
            if window.configured && (window.fullscreen || window.maximized) {
                self.configure(index);
            }
        }
    }

    /// `drew` tells whether there is a new picture.
    pub fn commit_window(&mut self, surface: &WlSurface, drew: bool) {
        let Some(index) = self.find(surface) else {
            return;
        };
        let is_large = self.geometry(surface).size().min_elem() >= SMALLEST;
        let has_pixels = is_large && self.surfaces.get(&surface.id()).is_some_and(|it| it.has_pixels());
        let window = &mut self.windows[index];
        if window.mapped && !has_pixels {
            window.mapped = false;
            window.configured = false;
            return self.focus_last();
        }
        if !window.configured {
            self.configure(index);
        }
        let window = &mut self.windows[index];
        if has_pixels && !window.mapped {
            window.mapped = true;
            window.minimized = false;
            log::info!("New window: {}", window.title);
            let window = self.windows.remove(index);
            self.windows.push(window);
            self.focus_last();
        } else if drew && window.minimized {
            window.minimized = false;
            self.focus_last();
        }
    }

    /// Give the keys to the newest window.
    fn focus_last(&mut self) {
        self.stale_layout = true;
        self.changed = true;
        let mut last = self.windows.iter().rposition(|it| it.is_shown());
        if last.is_none() {
            // Nobody could bring it back otherwise. Wine restores a window when told its size.
            last = self.windows.iter().rposition(|it| it.mapped);
            if let Some(index) = last {
                self.windows[index].minimized = false;
                self.configure(index);
            }
        }
        self.focus(last.map(|it| self.windows[it].surface.clone()));
    }

    pub fn forget_window(&mut self, surface: &WlSurface) {
        if let Some(index) = self.find(surface) {
            self.windows.remove(index);
            self.focus_last();
        }
    }
}

impl Dispatch<XdgWmBase, ()> for Server {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &XdgWmBase,
        request: xdg_wm_base::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_wm_base::Request::GetXdgSurface { id, surface } => {
                init.init(id, surface);
            }
            xdg_wm_base::Request::CreatePositioner { id } => {
                let _: XdgPositioner = init.init(id, Inert(()));
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        xdg: &XdgSurface,
        request: xdg_surface::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_surface::Request::GetToplevel { id } => {
                let toplevel = init.init(id, surface.clone());
                if !server.set_role(surface, Role::Window) {
                    let error = xdg_wm_base::Error::Role;
                    return xdg.post_error(error, "The surface is used already");
                }
                server.windows.push(Window {
                    surface: surface.clone(),
                    xdg: xdg.clone(),
                    toplevel,
                    title: String::new(),
                    fullscreen: false,
                    maximized: false,
                    minimized: false,
                    configured: false,
                    mapped: false,
                });
            }
            // Wine puts its menus into subsurfaces instead.
            xdg_surface::Request::GetPopup { id, .. } => {
                let popup: XdgPopup = init.init(id, Inert(()));
                popup.popup_done();
            }
            xdg_surface::Request::SetWindowGeometry {
                x,
                y,
                width,
                height,
            } if width > 0 && height > 0 => {
                if let Some(surface) = server.surfaces.get_mut(&surface.id()) {
                    surface.pending.geometry = Some(rect(x, y, width, height));
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgToplevel, WlSurface> for Server {
    fn request(
        server: &mut Self,
        _: &Client,
        _: &XdgToplevel,
        request: xdg_toplevel::Request,
        surface: &WlSurface,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use xdg_toplevel::Request;
        let Some(index) = server.find(surface) else {
            return;
        };
        let window = &mut server.windows[index];
        match request {
            Request::SetTitle { title } => return window.title = title,
            Request::SetFullscreen { .. } => window.fullscreen = true,
            Request::UnsetFullscreen => window.fullscreen = false,
            Request::SetMaximized => window.maximized = true,
            Request::UnsetMaximized => window.maximized = false,
            Request::SetMinimized if !window.minimized => {
                window.minimized = true;
                // It comes back below the others.
                let window = server.windows.remove(index);
                server.windows.insert(0, window);
                return server.focus_last();
            }
            _ => return,
        }
        // The first one is for its first commit.
        if window.configured {
            server.configure(index);
        }
        server.stale_layout = true;
        server.changed = true;
    }

    fn destroyed(server: &mut Self, _: ClientId, _: &XdgToplevel, surface: &WlSurface) {
        server.forget_window(surface);
        server.end_role(surface);
    }
}
