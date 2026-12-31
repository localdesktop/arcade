//! A picture of a controller, to choose what each of its parts does.

use egui::{pos2, vec2, Align2, FontId, Mesh, Pos2, Rect, Shape, Stroke, StrokeKind, Ui, Vec2};

use super::{
    cap, keys, main_tools, name, names, paint, source, Editor, Icon, Look, Page, State, Tool, CELL,
    KEYS,
};
use crate::{
    android::library::{theme, widgets},
    core::{
        controls::{Control, Inputs, BUTTONS, CROSS, LEFT_STICK, LEFT_TRIGGER, RIGHT_STICK, RIGHT_TRIGGER, STICKS, WAYS},
        pad::{Area, Kind, Piece, ARROWS, LEFT, MIDDLE, RIGHT, WASD},
    },
};

const SIZE: Vec2 = vec2(640.0, 336.0);

/// The middle and the size of each part in the picture.
const PARTS: [(u32, Pos2, Vec2); 15] = [
    (LEFT_TRIGGER, pos2(136.0, 24.0), vec2(74.0, 38.0)),
    (0x136, pos2(214.0, 44.0), vec2(74.0, 34.0)),
    (0x137, pos2(426.0, 44.0), vec2(74.0, 34.0)),
    (RIGHT_TRIGGER, pos2(504.0, 24.0), vec2(74.0, 38.0)),
    (LEFT_STICK, pos2(158.0, 134.0), vec2(82.0, 82.0)),
    (0x13d, pos2(228.0, 90.0), vec2(38.0, 38.0)),
    (CROSS, pos2(244.0, 200.0), vec2(78.0, 78.0)),
    (0x13a, pos2(282.0, 126.0), vec2(56.0, 30.0)),
    (0x13b, pos2(358.0, 126.0), vec2(56.0, 30.0)),
    (RIGHT_STICK, pos2(392.0, 206.0), vec2(82.0, 82.0)),
    (0x13e, pos2(320.0, 214.0), vec2(38.0, 38.0)),
    (0x134, pos2(480.0, 90.0), vec2(48.0, 48.0)),
    (0x133, pos2(432.0, 138.0), vec2(48.0, 48.0)),
    (0x131, pos2(528.0, 138.0), vec2(48.0, 48.0)),
    (0x130, pos2(480.0, 186.0), vec2(48.0, 48.0)),
];

/// Around it, from the last of these to the first: where a curve bends, and where it ends.
const BODY: [(Pos2, Pos2); 10] = [
    (pos2(320.0, 40.0), pos2(470.0, 62.0)),
    (pos2(552.0, 66.0), pos2(578.0, 150.0)),
    (pos2(612.0, 262.0), pos2(580.0, 304.0)),
    (pos2(540.0, 334.0), pos2(492.0, 276.0)),
    (pos2(468.0, 254.0), pos2(430.0, 254.0)),
    (pos2(320.0, 254.0), pos2(210.0, 254.0)),
    (pos2(172.0, 254.0), pos2(148.0, 276.0)),
    (pos2(100.0, 334.0), pos2(60.0, 304.0)),
    (pos2(28.0, 262.0), pos2(62.0, 150.0)),
    (pos2(88.0, 66.0), pos2(170.0, 62.0)),
];

const TITLE: f32 = 28.0;
const GAP: f32 = 5.0;
const MARGIN: f32 = 12.0;

/// Where a part is in the picture.
pub(super) fn index(part: u32) -> Option<usize> {
    PARTS.iter().position(|it| it.0 == part)
}

impl Editor {
    /// Returns whether the user is done.
    pub(super) fn controller(&mut self, ui: &mut Ui, inputs: &mut Inputs, area: &Area) -> bool {
        let room = Rect::from_min_max(
            pos2(area.left + 12.0, area.top + 8.0),
            pos2(area.right - 12.0, area.bottom - CELL.y - 28.0),
        );
        // The picture is next to the choices, or above them.
        let is_wide = room.width() > 1.5 * room.height();
        let (picture, choices) = match is_wide {
            true => room.split_left_right_at_fraction(0.46),
            false => room.split_top_bottom_at_y(room.top() + (room.height() - 280.0).min(380.0)),
        };
        let picture = match self.selected {
            None if is_wide => Rect::from_center_size(room.center(), picture.size()),
            _ => picture,
        };
        let controls = &mut inputs.controls;
        self.picture(ui, controls, picture);
        if let Some(index) = self.selected {
            let part = PARTS[index].0;
            let choices = choices.shrink2(vec2(if is_wide { 8.0 } else { 0.0 }, 0.0));
            let chosen = Control::of(controls, part);
            let new = match STICKS.contains(&part) {
                true => ways(ui, &chosen, choices),
                false => all_keys(ui, &chosen, choices),
            };
            if let Some(new) = new {
                self.controls_before.remember(controls);
                new.choose(controls);
            }
        }
        let mut tools = vec![
            (Icon::Undo, "Undo", Look::Bare, Tool::Undo),
            (Icon::Retry, "Reset", Look::Bare, Tool::Remove),
        ];
        if inputs.shows_buttons {
            tools.push((Icon::Finger, "On screen", Look::Bare, Tool::Page(Page::Keys)));
        }
        let bottom = pos2((area.left + area.right) / 2.0, area.bottom - 12.0);
        match main_tools(ui, bottom, tools) {
            Some(Tool::Undo) => self.controls_before.undo(controls),
            Some(Tool::Remove) => {
                self.controls_before.remember(controls);
                controls.clear();
            }
            Some(Tool::Page(page)) => (self.selected, self.page) = (None, page),
            Some(_) => return true,
            None => {}
        }
        false
    }

    /// Each part with what it does. Those that do something else are green, with their name below.
    fn picture(&mut self, ui: &Ui, controls: &[Control], room: Rect) {
        let by = (room.width() / SIZE.x).min((room.height() - TITLE) / SIZE.y);
        let middle = room.center() + vec2(0.0, TITLE / 2.0);
        let place = |at: Pos2| middle + (at.to_vec2() - SIZE / 2.0) * by;
        let painter = ui.painter();
        body(painter, place);
        if self.selected.is_none() {
            let text = "Tap a button, or press it on your controller";
            let at = place(pos2(SIZE.x / 2.0, 0.0)) - vec2(0.0, TITLE / 2.0);
            painter.text(at, Align2::CENTER_CENTER, text, theme::bold_font(), theme::TEXT);
        }
        for (index, (part, at, size)) in PARTS.into_iter().enumerate() {
            let control = Control::of(controls, part);
            let rect = Rect::from_center_size(place(at), size * by);
            let radius = rect.height() / 2.0;
            let is_own = control == Control::own(part);
            let piece = Piece { kind: control.kind, radius, ..Piece::button(&control.keys, 0.0, 0.0, 0.0) };
            let text = format!("{}: {}", name(part), names(&piece));
            if source(ui, 2000 + index, rect, &text).clicked() {
                self.selected = Some(index).filter(|it| self.selected != Some(*it));
            }
            let state = match self.selected == Some(index) {
                true => State::Pressed,
                false if is_own => State::Calm,
                false => State::Chosen,
            };
            if control.kind == Kind::Button {
                let (ground, line) = state.colors(1.0);
                painter.rect(rect, radius, ground, Stroke::new(1.8, line), StrokeKind::Inside);
                let color = if is_own { theme::LIGHT } else { theme::ACCENT };
                keys(painter, &control.keys, rect.center(), radius * 0.9, rect.width() - radius * 0.5, color);
            } else {
                paint(painter, &piece, rect.center(), Vec2::ZERO, state, 1.0);
            }
            if !is_own {
                let below = rect.center_bottom() + vec2(0.0, 7.0);
                let font = FontId::proportional(11.0);
                painter.text(below, Align2::CENTER_CENTER, name(part), font, theme::MUTED);
            }
        }
    }
}

fn body(painter: &egui::Painter, place: impl Fn(Pos2) -> Pos2) {
    const STEPS: usize = 10;
    let mut from = BODY[BODY.len() - 1].1;
    let mut points = Vec::new();
    for (bend, to) in BODY {
        for step in 0..STEPS {
            let part = step as f32 / STEPS as f32;
            points.push(place(from.lerp(bend, part).lerp(bend.lerp(to, part), part)));
        }
        from = to;
    }
    // From in there, all of its edge is seen. egui itself only fills what has no dents.
    let mut mesh = Mesh::default();
    mesh.colored_vertex(place(pos2(320.0, 170.0)), theme::SOFT);
    let count = points.len() as u32;
    for (index, point) in (0..).zip(&points) {
        mesh.colored_vertex(*point, theme::SOFT);
        mesh.add_triangle(0, 1 + index, 1 + (index + 1) % count);
    }
    painter.add(mesh);
    painter.add(Shape::closed_line(points, Stroke::new(2.0, theme::LINE)));
}

/// What there is to choose for a part, on a sheet of this size.
fn sheet(ui: &Ui, part: u32, room: Rect, size: Vec2) -> Rect {
    let size = size + vec2(2.0 * MARGIN, 2.0 * MARGIN + TITLE);
    let rect = Rect::from_center_size(room.center(), size);
    ui.interact(rect, ui.scope_id().with("choices"), egui::Sense::click());
    widgets::sheet(ui.painter(), rect, 22.0);
    let title = pos2(rect.center().x, rect.top() + MARGIN + TITLE / 2.0 - 4.0);
    let text = format!("{} does this", name(part));
    ui.painter().text(title, Align2::CENTER_CENTER, text, theme::bold_font(), theme::TEXT);
    Rect::from_min_max(rect.min + vec2(MARGIN, MARGIN + TITLE), rect.max - Vec2::splat(MARGIN))
}

/// The buttons of a controller, those of the mouse, and the keyboard.
fn all_keys(ui: &Ui, chosen: &Control, room: Rect) -> Option<Control> {
    let first = [&BUTTONS[..], &[LEFT, RIGHT, MIDDLE]].concat();
    let rows = KEYS.iter().map(|it| &it[..]);
    let rows: Vec<_> = [&first[..]].into_iter().chain(rows).collect();
    let count = rows.len() as f32;
    let height = ((room.height() - TITLE - 2.0 * MARGIN + GAP) / count - GAP).clamp(20.0, 40.0);
    let size = vec2((room.width() - 2.0 * MARGIN).min(700.0), count * (height + GAP) - GAP);
    let inner = sheet(ui, chosen.part, room, size);
    let mut new = None;
    for (row, keys) in rows.into_iter().enumerate() {
        let step = (size.x + GAP) / keys.len() as f32;
        for (column, key) in keys.iter().enumerate() {
            let at = inner.min + vec2(step * column as f32, (height + GAP) * row as f32);
            let rect = Rect::from_min_size(at, vec2(step - GAP, height));
            let is_chosen = chosen.keys.contains(key);
            if cap(ui, 2100 + 20 * row + column, rect, *key, is_chosen).clicked() {
                new = Some(Control { keys: vec![*key], ..chosen.clone() });
            }
        }
    }
    new
}

fn ways(ui: &Ui, chosen: &Control, room: Rect) -> Option<Control> {
    let all: [(&str, Kind, &[u32]); 5] = [
        ("Stick", Kind::Stick, &[]),
        ("Cross", Kind::Stick, &WAYS),
        ("Arrow keys", Kind::Stick, &ARROWS),
        ("W A S D", Kind::Stick, &WASD),
        ("Mouse", Kind::Aim, &[]),
    ];
    // The cross can't be somewhere in between.
    let all = &all[(chosen.part == CROSS) as usize..];
    let count = all.len() as f32;
    let width = ((room.width() - 2.0 * MARGIN) / count).min(96.0);
    let radius = (width / 2.0 - 7.0).min(36.0);
    let inner = sheet(ui, chosen.part, room, vec2(count * width, 2.0 * radius + 28.0));
    let mut new = None;
    for (index, (text, kind, keys)) in all.iter().enumerate() {
        let at = inner.min + vec2(width * (index as f32 + 0.5), radius + 3.0);
        let control = Control { part: chosen.part, kind: *kind, keys: keys.to_vec() };
        let rect = Rect::from_center_size(at, Vec2::splat(2.0 * radius));
        let response = source(ui, 2100 + index, rect, text);
        let is_chosen = control == *chosen || response.is_pointer_button_down_on();
        let state = if is_chosen { State::Pressed } else { State::Calm };
        let piece = Piece { kind: *kind, ..Piece::button(keys, 0.0, 0.0, radius) };
        paint(ui.painter(), &piece, at, Vec2::ZERO, state, 1.0);
        let below = at + vec2(0.0, radius + 14.0);
        ui.painter().text(below, Align2::CENTER_CENTER, *text, FontId::proportional(12.0), theme::MUTED);
        if response.clicked() {
            new = Some(control);
        }
    }
    new
}
