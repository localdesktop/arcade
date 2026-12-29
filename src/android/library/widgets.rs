//! What sheets and the bar are made of.

use egui::{
    lerp, pos2, vec2, Align2, Color32, Context, FontId, Id, Painter, Rect, Response, Role, Sense,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};

use super::{
    icons::{self, Icon},
    theme,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Plain,
    /// On the bar, where only the chosen ones have a ground.
    Bare,
    Chosen,
    /// What most people came to do.
    Primary,
    Danger,
}

/// Whether the arrow keys or a controller were used last, so that what has the focus shows it.
pub fn uses_keys(ctx: &Context) -> bool {
    ctx.data(|data| data.get_temp(Id::unique("uses keys")).unwrap_or(false))
}

pub fn set_uses_keys(ctx: &Context, uses: bool) {
    ctx.data_mut(|data| data.insert_temp(Id::unique("uses keys"), uses));
}

pub fn shows_focus(response: &Response) -> bool {
    response.has_focus() && uses_keys(&response.ctx)
}

/// With keys the focus needs somewhere to start.
pub fn take_focus(response: &Response) {
    let ctx = &response.ctx;
    if response.enabled() && uses_keys(ctx) && ctx.memory(|it| it.focused().is_none()) {
        response.request_focus();
    }
}

/// A round button around `rect`'s middle, one of a row. `name` is for those who don't see it.
pub fn icon_button(
    ui: &Ui,
    index: usize,
    rect: Rect,
    icon: Icon,
    name: &str,
    look: Look,
) -> Response {
    let touch = Rect::from_center_size(
        rect.center(),
        rect.size().max(vec2(theme::TOUCH, theme::TOUCH)),
    );
    let response = ui.interact(touch, ui.scope_id().with(index), Sense::click());
    response.widget_info(|| match look {
        Look::Bare | Look::Chosen => {
            WidgetInfo::selected(Role::Button, true, look == Look::Chosen, name)
        }
        _ => WidgetInfo::labeled(Role::Button, true, name),
    });
    take_focus(&response);
    let (ground, color) = match look {
        Look::Plain => (0.08, theme::TEXT),
        Look::Bare => (0.0, theme::TEXT),
        Look::Chosen => (0.18, theme::TEXT),
        Look::Primary | Look::Danger => (0.0, theme::LIGHT),
    };
    let center = rect.center();
    let radius = rect.width().min(rect.height()) / 2.0;
    let full = match look {
        Look::Primary => Some(theme::CHOSEN),
        Look::Danger => Some(theme::RED),
        _ => None,
    };
    if let Some(full) = full {
        ui.painter().circle_filled(center, radius, full);
    }
    let strength = ground + touched(&response);
    ui.painter()
        .circle_filled(center, radius, theme::TEXT.gamma_multiply(strength));
    icons::paint(ui.painter(), icon, center, 24.0, color);
    if shows_focus(&response) {
        let stroke = Stroke::new(2.0, theme::ACCENT);
        ui.painter().circle_stroke(center, radius + 3.0, stroke);
    }
    response
}

/// How much stronger the ground is below a finger or the mouse.
fn touched(response: &Response) -> f32 {
    let pressed = response.is_pointer_button_down_on();
    let hovered = response.hovered() || pressed;
    let ctx = &response.ctx;
    0.07 * ctx.animate_bool(response.id, hovered) + if pressed { 0.07 } else { 0.0 }
}

/// Choices next to each other, of which one is chosen, each with a symbol or none.
pub fn segments(
    ui: &Ui,
    rect: Rect,
    name: &str,
    all: &[(Option<Icon>, &str)],
    chosen: usize,
) -> Option<usize> {
    // The part that shows is lower than what a finger can touch.
    let ground = rect.shrink2(vec2(0.0, 4.0));
    let radius = 12.0;
    ui.painter()
        .rect_filled(ground, radius, theme::TEXT.gamma_multiply(0.06));
    let width = rect.width() / all.len() as f32;
    let part = |index: f32| {
        let left = rect.left() + width * index;
        Rect::from_min_max(
            pos2(left, ground.top()),
            pos2(left + width, ground.bottom()),
        )
    };
    let id = ui.scope_id().with(name);
    let place = ui.ctx().animate_value_with_time(id, chosen as f32, 0.12);
    let light = theme::SOFT.lerp_to_gamma(theme::TEXT, 0.22);
    ui.painter()
        .rect_filled(part(place).shrink(3.0), radius - 3.0, light);
    let mut clicked = None;
    for (index, (icon, text)) in all.iter().enumerate() {
        let part = part(index as f32);
        let response = ui.interact(part.expand2(vec2(0.0, 4.0)), id.with(index), Sense::click());
        let is_chosen = index == chosen;
        take_focus(&response);
        response.widget_info(|| {
            WidgetInfo::selected(
                Role::RadioButton,
                true,
                is_chosen,
                format!("{name}: {text}"),
            )
        });
        let color =
            theme::MUTED.lerp_to_gamma(theme::TEXT, (1.0 - (place - index as f32).abs()).max(0.0));
        let font = if is_chosen {
            theme::bold_font()
        } else {
            theme::font()
        };
        let galley = ui.painter().layout_no_wrap((*text).into(), font, color);
        let room = if icon.is_some() { 28.0 } else { 0.0 };
        let left = part.center().x - (room + galley.size().x) / 2.0;
        if let Some(icon) = icon {
            icons::paint(
                ui.painter(),
                *icon,
                pos2(left + 10.0, part.center().y),
                20.0,
                color,
            );
        }
        let at = pos2(left + room, part.center().y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, color);
        if shows_focus(&response) {
            let stroke = Stroke::new(2.0, theme::ACCENT);
            ui.painter()
                .rect_stroke(part.shrink(1.0), radius - 1.0, stroke, StrokeKind::Middle);
        }
        if response.clicked() && !is_chosen {
            clicked = Some(index);
        }
    }
    clicked
}

/// One of several things below each other, still without what is in it.
pub fn row(ui: &mut Ui, index: usize, size: Vec2, name: &str, is_chosen: bool) -> Response {
    let (_, rect) = ui.allocate_space(size);
    let response = ui.interact(rect, ui.scope_id().with(index), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, is_chosen, name));
    take_focus(&response);
    let strength = touched(&response) + if is_chosen { 0.14 } else { 0.0 };
    let ground = theme::TEXT.gamma_multiply(strength);
    ui.painter().rect_filled(rect, 12.0, ground);
    if shows_focus(&response) {
        let stroke = Stroke::new(2.0, theme::ACCENT);
        ui.painter()
            .rect_stroke(rect.shrink(1.0), 11.0, stroke, StrokeKind::Middle);
    }
    response
}

/// Below what lies on something else.
pub fn sheet(painter: &Painter, rect: Rect, corner: f32) {
    painter.add(theme::SHADOW.as_shape(rect, corner));
    let stroke = Stroke::new(1.0, theme::LINE);
    painter.rect(rect, corner, theme::SOFT, stroke, StrokeKind::Outside);
}

/// One line of text at the top of `rect`, cut off where there is no more room.
pub fn name(
    painter: &Painter,
    rect: Rect,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let galley = painter.layout_job(job);
    let at = align.align_size_within_rect(galley.size(), rect).min;
    painter.galley(at, galley, color);
}

pub fn lerp_rect(from: Rect, to: Rect, part: f32) -> Rect {
    Rect::from_min_max(
        lerp(from.min.to_vec2()..=to.min.to_vec2(), part).to_pos2(),
        lerp(from.max.to_vec2()..=to.max.to_vec2(), part).to_pos2(),
    )
}

/// `rect` grown around its middle.
pub fn scaled(rect: Rect, by: f32) -> Rect {
    Rect::from_center_size(rect.center(), rect.size() * by)
}
