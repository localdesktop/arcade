//! The look: the dark colors and the font of Local Desktop's own shell.

use std::{
    ffi::{c_char, c_void, CStr},
    fs,
    path::PathBuf,
    ptr::null_mut,
    sync::Arc,
};

use egui::{
    epaint::text::{FallbackRequest, FontInsert, FontTweak, InsertFontFamily, VariationCoords},
    Color32, Context, FontData, FontDefinitions, FontFamily, FontId, FontPriority, Rgba, Shadow,
    Theme, Visuals,
};

/// Behind the covers.
pub const PAPER: Color32 = Color32::from_rgb(0x1e, 0x1f, 0x21);
/// Sheets on `PAPER`.
pub const SOFT: Color32 = Color32::from_rgb(0x29, 0x2a, 0x2c);
/// The bar over a game.
pub const PANEL: Color32 = Color32::from_rgb(0x1d, 0x1e, 0x20);
pub const LINE: Color32 = Color32::from_rgb(0x3b, 0x3c, 0x3f);
pub const TEXT: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xeb);
pub const MUTED: Color32 = Color32::from_rgb(0x9e, 0x9e, 0xa3);
pub const LIGHT: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
pub const NIGHT: Color32 = Color32::from_rgb(0x18, 0x19, 0x1b);

pub const ACCENT: Color32 = Color32::from_rgb(0x55, 0xe0, 0x6c);
/// The accent, but calm enough for a light symbol.
pub const CHOSEN: Color32 = Color32::from_rgb(0x2f, 0x7d, 0x3c);
pub const RED: Color32 = Color32::from_rgb(0xc2, 0x2f, 0x2f);
pub const AMBER: Color32 = Color32::from_rgb(0xf5, 0xb9, 0x3d);

/// Covers.
pub const COVER_CORNER: f32 = 20.0;
/// Sheets.
pub const CORNER: f32 = 18.0;
/// As large as a finger needs.
pub const TOUCH: f32 = 48.0;

pub const SHADOW: Shadow = Shadow {
    offset: [0, 10],
    blur: 36,
    spread: 0,
    color: Color32::from_black_alpha(130),
};

/// The names below covers.
pub fn name_font() -> FontId {
    FontId::proportional(13.0)
}

pub fn font() -> FontId {
    FontId::proportional(14.0)
}

pub fn bold_font() -> FontId {
    FontId::new(14.0, FontFamily::Name("bold".into()))
}

/// How bright it looks, from 0 to 1.
pub fn luminance(color: Color32) -> f32 {
    Rgba::from(color).intensity()
}

pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    ctx.add_font_provider(Arc::new(fallback));
    ctx.options_mut(|options| {
        options.theme_preference = Theme::Dark.into();
        // What a frame reports must not happen twice.
        options.max_passes = std::num::NonZeroUsize::MIN;
        // A finger that is held this long opens the sheet.
        options.input_options.max_click_duration = 0.45;
    });
    ctx.style_mut_of(Theme::Dark, |style| {
        style.visuals = Visuals::dark();
        style.animation_time = 0.12;
        style.spacing.scroll.foreground_color = false;
    });
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let families = [
        (FontFamily::Proportional, "text", 400),
        (FontFamily::Name("bold".into()), "bold", 600),
    ];
    for (family, name, weight) in families {
        let names = match read_font(&find_font(weight, ""), weight) {
            Some(data) => {
                fonts.font_data.insert(name.into(), Arc::new(data));
                vec![name.into()]
            }
            None => Vec::new(),
        };
        fonts.families.insert(family, names);
    }
    // egui wants the family to exist, also when there is no font.
    fonts.families.insert(FontFamily::Monospace, Vec::new());
    fonts
}

fn read_font((path, index): &(PathBuf, u32), weight: u16) -> Option<FontData> {
    let data = fs::read(path).inspect_err(|error| log::warn!("No font {path:?}: {error}"));
    let mut data = FontData::from_owned(data.ok()?);
    data.index = *index;
    // Most have all weights in one file.
    data.tweak = FontTweak {
        coords: VariationCoords::new([(b"wght", f32::from(weight))]),
        ..Default::default()
    };
    Some(data)
}

/// Android has a font for nearly every script.
fn fallback(request: &FallbackRequest<'_>) -> Option<FontInsert> {
    let found = find_font(400, request.cluster);
    // It is already there, and egui would ask again.
    if found == find_font(400, "") {
        return None;
    }
    let families = [
        FontFamily::Proportional,
        FontFamily::Name("bold".into()),
        FontFamily::Monospace,
    ];
    Some(FontInsert {
        name: format!("{} {}", found.0.display(), found.1),
        data: read_font(&found, 400)?,
        families: families
            .map(|family| InsertFontFamily {
                family,
                priority: FontPriority::Lowest,
            })
            .into(),
    })
}

/// The file Android would show this text with, and which font in it.
fn find_font(weight: u16, text: &str) -> (PathBuf, u32) {
    // Before Android 10 there was no way to ask.
    ask_for_font(weight, text).unwrap_or_else(|| {
        let name = match text {
            "" => "Roboto-Regular.ttf",
            _ => "NotoSansCJK-Regular.ttc",
        };
        (PathBuf::from("/system/fonts").join(name), 0)
    })
}

fn ask_for_font(weight: u16, text: &str) -> Option<(PathBuf, u32)> {
    let text: Vec<u16> = match text {
        "" => vec![b'a'.into()],
        text => text.encode_utf16().collect(),
    };
    unsafe {
        let create: extern "C" fn() -> *mut c_void = symbol(c"AFontMatcher_create")?;
        let destroy: extern "C" fn(*mut c_void) = symbol(c"AFontMatcher_destroy")?;
        let style: extern "C" fn(*mut c_void, u16, bool) = symbol(c"AFontMatcher_setStyle")?;
        let find: extern "C" fn(
            *const c_void,
            *const c_char,
            *const u16,
            u32,
            *mut u32,
        ) -> *mut c_void = symbol(c"AFontMatcher_match")?;
        let path: extern "C" fn(*const c_void) -> *const c_char = symbol(c"AFont_getFontFilePath")?;
        let index: extern "C" fn(*const c_void) -> usize = symbol(c"AFont_getCollectionIndex")?;
        let close: extern "C" fn(*mut c_void) = symbol(c"AFont_close")?;

        let matcher = create();
        style(matcher, weight, false);
        let (family, length) = (c"sans-serif".as_ptr(), text.len() as u32);
        let font = find(matcher, family, text.as_ptr(), length, null_mut());
        let found = CStr::from_ptr(path(font)).to_str().map(PathBuf::from);
        let index = index(font) as u32;
        close(font);
        destroy(matcher);
        Some((found.ok()?, index))
    }
}

/// A function that this version of Android may not have.
unsafe fn symbol<F: Copy>(name: &CStr) -> Option<F> {
    let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
    let found = libc::dlsym(library, name.as_ptr());
    (!found.is_null()).then(|| std::mem::transmute_copy(&found))
}
