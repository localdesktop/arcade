//! Draws the windows with the GPU.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{anyhow, bail, Result};
use egui::{emath::TSTransform, pos2, vec2, Pos2, Rect, Vec2};
use egui_glow::glow::{self, HasContext, PixelUnpackData};
use wayland_server::protocol::wl_surface::WlSurface;

use super::server::{Buffer, Picture, Server, Surface};

/// How often the space next to the picture follows it.
const SURROUNDINGS_PERIOD: Duration = Duration::from_millis(300);

/// How wide the pictures are that it is made of. Each one is blurrier than the last.
const WIDTHS: [i32; 3] = [256, 24, 96];

/// How bright it is.
const DIM: f32 = 0.45;

const CORNERS: &str = "#version 300 es
uniform vec4 place, source;
out vec2 at;
void main() {
    vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    at = source.xy + corner * source.zw;
    gl_Position = vec4(place.xy + corner * place.zw, 0.0, 1.0);
}";

/// Only blends where two pixels meet, so that an enlarged picture isn't blurry.
const SHARP: &str = "#version 300 es
precision highp float;
uniform sampler2D picture;
in vec2 at;
out vec4 color;
void main() {
    vec2 size = vec2(textureSize(picture, 0));
    vec2 pixel = at * size;
    vec2 seam = floor(pixel + 0.5);
    vec2 step = min(fwidth(pixel), 1.0);
    pixel = seam + clamp((pixel - seam) / max(step, 0.001), -0.5, 0.5);
    color = texture(picture, pixel / size);
}";

const SOFT: &str = "#version 300 es
precision highp float;
uniform sampler2D picture;
uniform float light;
in vec2 at;
out vec4 color;
void main() {
    vec2 step = max(fwidth(at), 1.0 / vec2(textureSize(picture, 0)));
    vec3 sum = vec3(0.0);
    for (int x = -1; x <= 1; x++) {
        for (int y = -1; y <= 1; y++) {
            float weight = float((2 - abs(x)) * (2 - abs(y))) / 16.0;
            sum += weight * texture(picture, at + vec2(x, y) * step).rgb;
        }
    }
    color = vec4(sum * light, 1.0);
}";

struct Program {
    id: glow::Program,
    place: Option<glow::UniformLocation>,
    source: Option<glow::UniformLocation>,
    light: Option<glow::UniformLocation>,
}

impl Program {
    unsafe fn new(gl: &glow::Context, fragment: &str) -> Result<Self> {
        let id = gl.create_program().map_err(|error| anyhow!(error))?;
        for (kind, text) in [
            (glow::VERTEX_SHADER, CORNERS),
            (glow::FRAGMENT_SHADER, fragment),
        ] {
            let shader = gl.create_shader(kind).map_err(|error| anyhow!(error))?;
            gl.shader_source(shader, text);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                bail!("A shader doesn't compile: {}", gl.get_shader_info_log(shader));
            }
            gl.attach_shader(id, shader);
            // Gone together with the program.
            gl.delete_shader(shader);
        }
        gl.link_program(id);
        if !gl.get_program_link_status(id) {
            bail!("A shader doesn't link: {}", gl.get_program_info_log(id));
        }
        Ok(Self {
            id,
            place: gl.get_uniform_location(id, "place"),
            source: gl.get_uniform_location(id, "source"),
            light: gl.get_uniform_location(id, "light"),
        })
    }
}

/// A picture that we draw to.
#[derive(Clone, Copy)]
struct Canvas {
    texture: glow::Texture,
    framebuffer: glow::Framebuffer,
    size: (i32, i32),
}

impl Canvas {
    unsafe fn new(gl: &glow::Context, size: (i32, i32)) -> Result<Self> {
        let levels = size.0.max(size.1).ilog2() as i32 + 1;
        let texture = new_texture(gl, size, levels)?;
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR_MIPMAP_LINEAR as i32,
        );
        let framebuffer = gl.create_framebuffer().map_err(|error| anyhow!(error))?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(texture),
            0,
        );
        Ok(Self {
            texture,
            framebuffer,
            size,
        })
    }

    unsafe fn delete(self, gl: &glow::Context) {
        gl.delete_framebuffer(self.framebuffer);
        gl.delete_texture(self.texture);
    }
}

unsafe fn new_texture(gl: &glow::Context, size: (i32, i32), levels: i32) -> Result<glow::Texture> {
    let texture = gl.create_texture().map_err(|error| anyhow!(error))?;
    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
    gl.tex_storage_2d(glow::TEXTURE_2D, levels, glow::RGBA8, size.0, size.1);
    for (name, value) in [
        (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
    ] {
        gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
    }
    Ok(texture)
}

/// A part of a picture, and where it goes.
struct Quad {
    picture: Picture,
    place: Rect,
    source: Rect,
}

/// Those of a window and its children. `clip` is the part of the window itself.
fn add_quads(
    quads: &mut Vec<Quad>,
    server: &Server,
    window: &WlSurface,
    place: TSTransform,
    clip: Rect,
) {
    server.visit(window, place, &mut |id, surface, place| {
        let Some(picture) = surface.picture else {
            return;
        };
        let whole = Rect::from_min_size(Pos2::ZERO, surface.size);
        let part = if id == window { whole.intersect(clip) } else { whole };
        if !part.is_positive() {
            return;
        }
        let uv = surface.uv();
        let pixel = |it: Pos2| uv.min + it.to_vec2() / surface.size * uv.size();
        quads.push(Quad {
            picture,
            place: place * part,
            source: Rect::from_min_max(pixel(part.min), pixel(part.max)),
        });
    });
}

/// What to draw to: its size, and whether its first row is the bottom one, as on the screen.
#[derive(Clone, Copy)]
struct Target {
    size: Vec2,
    from_bottom: bool,
}

pub struct Renderer {
    gl: Arc<glow::Context>,
    sharp: Program,
    soft: Program,
    /// OpenGL wants one, even without anything in it.
    vertices: glow::VertexArray,
    max_texture: i32,
    surroundings: Option<[Canvas; 3]>,
    /// When the surroundings were drawn, and whether the picture changed since.
    drawn_at: Option<Instant>,
    is_stale: bool,
}

impl Renderer {
    pub fn new(gl: Arc<glow::Context>) -> Result<Self> {
        unsafe {
            Ok(Self {
                sharp: Program::new(&gl, SHARP)?,
                soft: Program::new(&gl, SOFT)?,
                vertices: gl.create_vertex_array().map_err(|error| anyhow!(error))?,
                max_texture: gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE),
                gl,
                surroundings: None,
                drawn_at: None,
                is_stale: false,
            })
        }
    }

    /// Copy what clients drew to the GPU, and give them their memory back.
    pub fn upload(&mut self, server: &mut Server) {
        for picture in server.dropped_pictures.drain(..) {
            unsafe { self.gl.delete_texture(picture.texture) };
        }
        for surface in server.surfaces.values_mut() {
            let Some(id) = surface.buffer.take() else {
                continue;
            };
            if let Some(buffer) = Buffer::of(&id) {
                if let Err(error) = self.write(surface, buffer) {
                    log::error!("Failed to copy a picture: {error}");
                }
            }
            surface.damage.clear();
            id.release();
        }
    }

    fn write(&self, surface: &mut Surface, buffer: &Buffer) -> Result<()> {
        let size = (buffer.width, buffer.height);
        if size.0.max(size.1) > self.max_texture {
            bail!("{} x {} is too large", size.0, size.1);
        }
        let Some(pixels) = buffer.pixels() else {
            bail!("the client took it away");
        };
        let gl = &self.gl;
        let same = |it: &Picture| (it.size, it.opaque) == (size, buffer.opaque);
        unsafe {
            if !surface.picture.as_ref().is_some_and(same) {
                if let Some(old) = surface.picture.take() {
                    gl.delete_texture(old.texture);
                }
                let texture = new_texture(gl, size, 1)?;
                let alpha = if buffer.opaque { glow::ONE } else { glow::ALPHA };
                for (name, value) in [
                    // Clients draw blue first.
                    (glow::TEXTURE_SWIZZLE_R, glow::BLUE),
                    (glow::TEXTURE_SWIZZLE_B, glow::RED),
                    (glow::TEXTURE_SWIZZLE_A, alpha),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
                }
                surface.picture = Some(Picture {
                    texture,
                    size,
                    opaque: buffer.opaque,
                });
                surface.damage = vec![[0, 0, size.0, size.1]];
            }
            let Some(picture) = &surface.picture else {
                return Ok(());
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(picture.texture));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, buffer.stride);
            for [left, top, right, bottom] in &surface.damage {
                let (left, top) = ((*left).max(0), (*top).max(0));
                let (right, bottom) = ((*right).min(size.0), (*bottom).min(size.1));
                if left >= right || top >= bottom {
                    continue;
                }
                gl.pixel_store_i32(glow::UNPACK_SKIP_PIXELS, left);
                gl.pixel_store_i32(glow::UNPACK_SKIP_ROWS, top);
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    left,
                    top,
                    right - left,
                    bottom - top,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    PixelUnpackData::Slice(Some(pixels)),
                );
            }
            // As egui expects them.
            for name in [
                glow::UNPACK_ROW_LENGTH,
                glow::UNPACK_SKIP_PIXELS,
                glow::UNPACK_SKIP_ROWS,
            ] {
                gl.pixel_store_i32(name, 0);
            }
        }
        Ok(())
    }

    /// How long until the surroundings should follow the picture. `None` if they did.
    pub fn due(&self) -> Option<Duration> {
        let next = self.drawn_at.filter(|_| self.is_stale)? + SURROUNDINGS_PERIOD;
        Some(next.saturating_duration_since(Instant::now()))
    }

    pub fn draw(&mut self, server: &Server) {
        let gl = self.gl.clone();
        let screen = Target {
            size: server.screen,
            from_bottom: true,
        };
        let shown = server.shown();
        unsafe {
            let output = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            for feature in [
                glow::SCISSOR_TEST,
                glow::DEPTH_TEST,
                glow::STENCIL_TEST,
                glow::CULL_FACE,
            ] {
                gl.disable(feature);
            }
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            // Clients multiply colors with their opacity already.
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.color_mask(true, true, true, true);
            gl.bind_vertex_array(Some(self.vertices));
            gl.active_texture(glow::TEXTURE0);
            // egui has its own, which would win over the texture's filters.
            gl.bind_sampler(0, None);

            let game = shown.first();
            let whole = Rect::from_min_size(Pos2::ZERO, screen.size);
            let on_screen = game.map_or(whole, |it| it.place * it.clip);
            let mut surroundings = None;
            if let Some(game) = game.filter(|_| !on_screen.expand(1.0).contains_rect(whole)) {
                surroundings = self
                    .surround(server, &game.surface, game.clip)
                    .inspect_err(|error| log::error!("Failed to fill the screen: {error}"))
                    .ok();
            } else {
                self.is_stale = false;
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, output);
            gl.viewport(0, 0, screen.size.x as i32, screen.size.y as i32);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            if let Some(canvas) = surroundings {
                self.fill_next_to(on_screen, screen.size, canvas);
                gl.bind_framebuffer(glow::FRAMEBUFFER, output);
            }
            let mut quads = Vec::new();
            for window in &shown {
                add_quads(&mut quads, server, &window.surface, window.place, window.clip);
            }
            if let Some((surface, place)) = server.seat.cursor() {
                add_quads(&mut quads, server, surface, place, Rect::EVERYTHING);
            }
            self.draw_quads(screen, &quads);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
        }
    }

    /// The game's picture, scaled to cover the screen and blurred, for the space next to it.
    unsafe fn surround(&mut self, server: &Server, game: &WlSurface, clip: Rect) -> Result<Canvas> {
        let gl = self.gl.clone();
        let sizes = WIDTHS.map(|width| {
            let height = width as f32 * server.screen.y / server.screen.x;
            (width, height.round().clamp(1.0, 1024.0) as i32)
        });
        let old = self.surroundings.filter(|it| it.map(|it| it.size) == sizes);
        let canvases = match old {
            Some(canvases) => canvases,
            None => {
                self.forget_surroundings();
                let new = |size| Canvas::new(&gl, size);
                let canvases = [new(sizes[0])?, new(sizes[1])?, new(sizes[2])?];
                *self.surroundings.insert(canvases)
            }
        };
        let [small, tiny, soft] = canvases;
        self.is_stale = true;
        if self.due().is_some_and(|it| !it.is_zero()) {
            return Ok(soft);
        }
        self.is_stale = false;
        self.drawn_at = Some(Instant::now());

        let target = |canvas: Canvas| {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(canvas.framebuffer));
            gl.viewport(0, 0, canvas.size.0, canvas.size.1);
            Target {
                size: vec2(canvas.size.0 as f32, canvas.size.1 as f32),
                from_bottom: false,
            }
        };
        let first = target(small);
        gl.clear_color(0.0, 0.0, 0.0, 1.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        let scale = (first.size / clip.size()).max_elem();
        let corner = first.size / 2.0 - clip.center().to_vec2() * scale;
        let mut quads = Vec::new();
        let place = TSTransform::new(corner, scale);
        add_quads(&mut quads, server, game, place, clip);
        self.draw_quads(first, &quads);
        gl.bind_texture(glow::TEXTURE_2D, Some(small.texture));
        gl.generate_mipmap(glow::TEXTURE_2D);
        self.blur(target(tiny), small, 1.0);
        gl.bind_texture(glow::TEXTURE_2D, Some(tiny.texture));
        gl.generate_mipmap(glow::TEXTURE_2D);
        self.blur(target(soft), tiny, DIM);
        Ok(soft)
    }

    /// Only there, as covering the screen twice costs a lot.
    unsafe fn fill_next_to(&self, game: Rect, screen: Vec2, from: Canvas) {
        let gl = &self.gl;
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(from.framebuffer));
        gl.enable(glow::SCISSOR_TEST);
        let game = [game.left(), game.top(), game.right(), game.bottom()];
        let [left, top, right, bottom] = game.map(|it| it.round().clamp(-1e6, 1e6) as i32);
        let (width, height) = (screen.x as i32, screen.y as i32);
        // From the bottom.
        for (x, y, wide, high) in [
            (0, 0, left, height),
            (right, 0, width - right, height),
            (0, height - top, width, top),
            (0, 0, width, height - bottom),
        ] {
            if wide > 0 && high > 0 {
                gl.scissor(x, y, wide, high);
                let ((right, bottom), all) = (from.size, glow::COLOR_BUFFER_BIT);
                gl.blit_framebuffer(0, 0, right, bottom, 0, height, width, 0, all, glow::LINEAR);
            }
        }
        gl.disable(glow::SCISSOR_TEST);
    }

    unsafe fn draw_quads(&self, target: Target, quads: &[Quad]) {
        self.gl.use_program(Some(self.sharp.id));
        for (index, quad) in quads.iter().enumerate() {
            // Wine's windows are below their client areas, which often hide all of them.
            let hides = |it: &Quad| it.picture.opaque && it.place.contains_rect(quad.place);
            if !quads[index + 1..].iter().any(hides) {
                self.gl
                    .bind_texture(glow::TEXTURE_2D, Some(quad.picture.texture));
                self.quad(&self.sharp, target, quad.place, quad.source);
            }
        }
    }

    unsafe fn blur(&self, target: Target, from: Canvas, light: f32) {
        self.gl.use_program(Some(self.soft.id));
        self.gl.uniform_1_f32(self.soft.light.as_ref(), light);
        self.gl.bind_texture(glow::TEXTURE_2D, Some(from.texture));
        let whole = Rect::from_min_size(Pos2::ZERO, target.size);
        let source = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        self.quad(&self.soft, target, whole, source);
    }

    unsafe fn quad(&self, program: &Program, target: Target, place: Rect, source: Rect) {
        let gl = &self.gl;
        let (min, size) = (place.min.to_vec2() / target.size, place.size() / target.size);
        let up = if target.from_bottom { -2.0 } else { 2.0 };
        let top = -up / 2.0;
        gl.uniform_4_f32(
            program.place.as_ref(),
            min.x * 2.0 - 1.0,
            top + min.y * up,
            size.x * 2.0,
            size.y * up,
        );
        let size = source.size();
        gl.uniform_4_f32(program.source.as_ref(), source.min.x, source.min.y, size.x, size.y);
        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
    }

    unsafe fn forget_surroundings(&mut self) {
        for canvas in self.surroundings.take().into_iter().flatten() {
            canvas.delete(&self.gl);
        }
        self.drawn_at = None;
    }

    /// Everything on the GPU goes.
    pub fn delete(&mut self, server: &mut Server) {
        let pictures = server.surfaces.values_mut();
        let pictures = pictures.filter_map(|it| it.picture.take());
        unsafe {
            for picture in pictures.chain(server.dropped_pictures.drain(..)) {
                self.gl.delete_texture(picture.texture);
            }
            self.forget_surroundings();
            self.gl.delete_vertex_array(self.vertices);
            self.gl.delete_program(self.sharp.id);
            self.gl.delete_program(self.soft.id);
        }
    }
}
