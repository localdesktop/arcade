//! How far the installation of what all games need is. It is slow, but it comes only once.

use std::cmp::Ordering;

use egui::{lerp, pos2, vec2, Id, Rect, Role, Sense, Ui, WidgetInfo};

use super::{
    icons::{self, Icon},
    theme,
    wall::CALM,
    LibraryState, Setup,
};

pub const HEIGHT: f32 = 48.0;
const WIDTH: f32 = 460.0;
const MARGIN: f32 = 16.0;
const PADDING: f32 = 18.0;
const GAP: f32 = 10.0;
/// Of a symbol, and between it and its line.
const ICON: f32 = 20.0;
const CLOSE: f32 = 6.0;
/// The steps, and how long the line of each is.
const STEPS: [(Icon, f32); 2] = [(Icon::Package, 0.6), (Icon::Windows, 0.4)];

#[derive(Default)]
pub struct SetupBar {
    /// What was there last, for when it leaves.
    last: Option<Setup>,
}

impl SetupBar {
    pub fn show(&mut self, ui: &Ui, state: &LibraryState) {
        let id = Id::unique("setup");
        let shown = ui.ctx().animate_bool_with_time(id, state.setup.is_some(), 0.3);
        self.last = state.setup.or(self.last);
        let Some(setup) = self.last.filter(|_| shown > 0.0) else {
            return;
        };
        let (screen, insets) = (ui.ctx().viewport_rect(), state.view.insets);
        let aside = insets.left.max(insets.right) / state.view.scale + MARGIN;
        let below = insets.bottom / state.view.scale + MARGIN;
        let size = vec2(WIDTH.min(screen.width() - 2.0 * aside), HEIGHT);
        let top = lerp(screen.bottom()..=screen.bottom() - below - HEIGHT, shown);
        let rect = Rect::from_min_size(pos2(screen.center().x - size.x / 2.0, top), size);
        let painter = ui.painter();
        painter.add(theme::SHADOW.as_shape(rect, HEIGHT / 2.0));
        painter.rect_filled(rect, HEIGHT / 2.0, theme::SOFT);

        let text = match setup.left {
            Some(left) => format!("Only once · {} min", left.as_secs().div_ceil(60).max(1)),
            None => "Only once".into(),
        };
        let response = ui.interact(rect, id, Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &text));
        let text = painter.layout_no_wrap(text, theme::font(), theme::TEXT);
        let middle = rect.center().y;
        let right = rect.right() - PADDING - text.size().x;
        painter.galley(pos2(right, middle - text.size().y / 2.0), text, theme::TEXT);

        let mut left = rect.left() + PADDING;
        let icon = |icon, left, color| {
            icons::paint(painter, icon, pos2(left + ICON / 2.0, middle), ICON, color);
        };
        icon(Icon::Computer, left, theme::TEXT);
        left += ICON + GAP;
        // From where to where the line of this step is full.
        let now = match setup.part {
            // Steps of the caller become one movement.
            Some(part) => (0.0, ui.ctx().animate_value_with_time(id.with(setup.step), part, 0.4)),
            None => {
                ui.ctx().request_repaint_after_secs(CALM);
                let end = (ui.input(|it| it.time) / 1.4).fract() as f32 * 1.4;
                ((end - 0.4).max(0.0), end.min(1.0))
            }
        };
        let lines = right - left - STEPS.len() as f32 * (ICON + CLOSE + GAP);
        for (step, (symbol, share)) in STEPS.into_iter().enumerate() {
            let (color, done) = match step.cmp(&setup.step) {
                Ordering::Less => (theme::ACCENT, (0.0, 1.0)),
                Ordering::Equal => (theme::TEXT, now),
                Ordering::Greater => (theme::MUTED, (0.0, 0.0)),
            };
            icon(symbol, left, color);
            left += ICON + CLOSE;
            let line = Rect::from_min_size(pos2(left, middle - 2.5), vec2(lines * share, 5.0));
            painter.rect_filled(line, 2.5, theme::LINE);
            let at = |part: f32| line.left() + line.width() * part;
            let done = line.with_min_x(at(done.0)).with_max_x(at(done.1));
            painter.rect_filled(done, 2.5, theme::ACCENT);
            left += line.width() + GAP;
        }
    }
}
