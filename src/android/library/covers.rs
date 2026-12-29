//! Covers, made from the icons of games: the icon, large, on its own main color.

use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
    sync::Arc,
};

use egui::{
    ecolor::{hsv_from_rgb, rgb_from_hsv},
    epaint::RectShape,
    pos2, vec2, Color32, ColorImage, Context, Painter, Rect, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Vec2,
};

use super::{
    icons::{self, Icon},
    theme, GameCard, GameId,
};

/// What a game shows in Windows, in rows from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and alpha, not multiplied.
    pub rgba: Vec<u8>,
}

/// How large the icon is on its cover.
const ICON: f32 = 0.62;
/// Icons up to this size are made of pixels that somebody drew.
const DRAWN: usize = 48;
const LARGEST: u32 = 1024;
const WHOLE: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

pub struct Cover {
    /// What it was made from.
    source: Option<Arc<Picture>>,
    icon: Option<TextureHandle>,
    /// The size of the icon where the longer side is 1.
    shape: Vec2,
    color: Color32,
}

#[derive(Default)]
pub struct Covers {
    all: HashMap<GameId, Cover>,
    /// The light that falls on each from above.
    shade: Option<TextureHandle>,
}

impl Covers {
    /// Make those that are new, and forget those of games that are gone.
    pub fn update(&mut self, ctx: &Context, games: &[GameCard]) {
        self.shade.get_or_insert_with(|| {
            let rows = (0..64).map(|row: u8| Color32::from_gray(255 - row));
            let image = ColorImage::new([1, 64], rows.collect());
            ctx.load_texture("shade", image, TextureOptions::LINEAR)
        });
        self.all.retain(|id, _| games.iter().any(|it| it.id == *id));
        for game in games {
            let is_same = |it: &Cover| match (&it.source, &game.icon) {
                (Some(one), Some(other)) => Arc::ptr_eq(one, other),
                (one, other) => one.is_none() && other.is_none(),
            };
            if !self.all.get(&game.id).is_some_and(is_same) {
                self.all.insert(game.id.clone(), Cover::new(ctx, &game.name, &game.icon));
            }
        }
    }

    /// `icon` is how large the icon is, and `light` how much of it is there.
    pub fn paint(
        &self,
        painter: &Painter,
        rect: Rect,
        corner: f32,
        id: &GameId,
        icon: f32,
        light: f32,
    ) {
        let (Some(cover), Some(shade)) = (self.all.get(id), &self.shade) else {
            return;
        };
        let ground = RectShape::new(rect, corner, cover.color, Stroke::NONE, StrokeKind::Inside);
        painter.add(ground.with_texture(shade.id(), WHOLE));
        cover.paint_icon(painter, rect, icon, light);
    }
}

/// How large the icon is on a cover of this size.
pub fn icon_size(side: f32) -> f32 {
    (side * ICON).round()
}

impl Cover {
    pub fn new(ctx: &Context, name: &str, icon: &Option<Arc<Picture>>) -> Self {
        let image = icon.as_deref().and_then(trimmed);
        let color = match &image {
            Some(image) => ground(image),
            // Each its own.
            None => {
                let mut hasher = DefaultHasher::new();
                name.hash(&mut hasher);
                shade_of((hasher.finish() % 360) as f32 / 360.0, 0.45, 0.085)
            }
        };
        let [width, height] = image.as_ref().map_or([1, 1], |it| it.resolution());
        let shape = vec2(width as f32, height as f32);
        let texture = image.map(|image| {
            let options = TextureOptions {
                mipmap_mode: Some(egui::TextureFilter::Linear),
                ..TextureOptions::LINEAR
            };
            ctx.load_texture(format!("cover {name}"), crisp(image), options)
        });
        Self {
            source: icon.clone(),
            icon: texture,
            shape: shape / shape.max_elem(),
            color,
        }
    }

    /// Without the light, for a small one.
    pub fn paint_small(&self, painter: &Painter, rect: Rect) {
        painter.rect_filled(rect, rect.width() * 0.2, self.color);
        self.paint_icon(painter, rect, icon_size(rect.width()), 1.0);
    }

    fn paint_icon(&self, painter: &Painter, rect: Rect, size: f32, light: f32) {
        match &self.icon {
            Some(texture) => {
                let place = Rect::from_center_size(rect.center(), size * self.shape);
                painter.image(
                    texture.id(),
                    place,
                    WHOLE,
                    Color32::WHITE.gamma_multiply(light),
                );
            }
            None => {
                let color = self.color.lerp_to_gamma(theme::LIGHT, 0.8 * light);
                icons::paint(painter, Icon::Gamepad, rect.center(), size, color);
            }
        }
    }
}

/// Without the empty space around it, which every icon has a different amount of.
fn trimmed(picture: &Picture) -> Option<ColorImage> {
    let (width, height) = (picture.width as usize, picture.height as usize);
    let is_sound = (1..=LARGEST).contains(&picture.width)
        && (1..=LARGEST).contains(&picture.height)
        && picture.rgba.len() == width * height * 4;
    if !is_sound {
        log::warn!("Bad icon: {width} x {height}, {} bytes", picture.rgba.len());
        return None;
    }
    let mut rgba = picture.rgba.clone();
    // Windows shows icons without any alpha too, as if they were opaque.
    let has_alpha = rgba.chunks_exact(4).any(|pixel| pixel[3] > 0);
    if !has_alpha && rgba.iter().any(|it| *it > 0) {
        rgba.chunks_exact_mut(4).for_each(|pixel| pixel[3] = 255);
    }
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (index, pixel) in rgba.chunks_exact(4).enumerate() {
        if pixel[3] > 16 {
            let (x, y) = (index % width, index / width);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
        }
    }
    if left >= right {
        return None;
    }
    let image = ColorImage::from_rgba_unmultiplied([width, height], &rgba);
    Some(image.region_by_pixels([left, top], [right - left, bottom - top]))
}

/// Small icons keep their pixels when they get large, instead of a blur.
fn crisp(image: ColorImage) -> ColorImage {
    const TIMES: usize = 8;
    let [width, height] = image.resolution();
    if width.max(height) > DRAWN {
        return image;
    }
    let size = [width * TIMES, height * TIMES];
    let pixel = |index: usize| {
        let (x, y) = (index % size[0], index / size[0]);
        image.pixels()[y / TIMES * width + x / TIMES]
    };
    ColorImage::new(size, (0..size[0] * size[1]).map(pixel).collect())
}

/// The main color of an icon, as a calm ground on which the icon stands out.
fn ground(image: &ColorImage) -> Color32 {
    const HUES: usize = 18;
    // How much there is of each hue, and the sum of its colors.
    let mut hues = [(0.0, [0.0; 3]); HUES];
    let (mut all, mut light) = (0.0, 0.0);
    for pixel in image.pixels() {
        let alpha = f32::from(pixel.a()) / 255.0;
        if alpha < 0.5 {
            continue;
        }
        let [r, g, b, _] = pixel.to_srgba_unmultiplied();
        let rgb = [r, g, b].map(|it| f32::from(it) / 255.0);
        let (hue, saturation, value) = hsv_from_rgb(rgb);
        all += 1.0;
        light += theme::luminance(*pixel);
        let weight = saturation * value;
        if saturation > 0.2 && value > 0.15 {
            let bin = &mut hues[(hue * HUES as f32) as usize % HUES];
            bin.0 += weight;
            for (sum, it) in bin.1.iter_mut().zip(rgb) {
                *sum += it * weight;
            }
        }
    }
    let light = light / f32::max(all, 1.0);
    // A dark icon needs a lighter ground.
    let target = if light < 0.06 { 0.30 } else { 0.085 };
    let main = hues
        .into_iter()
        .max_by(|one, other| one.0.total_cmp(&other.0));
    match main {
        Some((weight, sum)) if weight > 0.04 * all => {
            let (hue, saturation, _) = hsv_from_rgb(sum.map(|it| it / weight));
            shade_of(hue, saturation.clamp(0.4, 0.72), target)
        }
        // Gray, a bit like our own.
        _ => shade_of(0.6, 0.12, target),
    }
}

/// This hue as bright to the eye as all others.
fn shade_of(hue: f32, saturation: f32, luminance: f32) -> Color32 {
    let color = |value: f32| {
        let [r, g, b] = rgb_from_hsv((hue, saturation, value)).map(|it| (it * 255.0) as u8);
        Color32::from_rgb(r, g, b)
    };
    let mut values = (0..=100).map(|step| color(step as f32 / 100.0));
    let found = values.find(|it| theme::luminance(*it) >= luminance);
    found.unwrap_or_else(|| color(1.0))
}
