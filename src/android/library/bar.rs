//! The buttons at the right edge of a running game.

use std::collections::HashSet;

use egui::{emath::easing, pos2, vec2, Id, Pos2, Rect, Sense, Stroke, StrokeKind, TouchPhase, Ui};

use super::{
    icons::Icon,
    theme,
    widgets::{self, Look},
    Action, GameState, PointerMode,
};

/// Where a finger that comes from the right edge is first seen.
const EDGE: f32 = 16.0;
/// How far it has to come.
const SWIPE: f32 = 14.0;
/// Seconds without a touch.
const STAY: f64 = 4.0;
const ANIMATION: f32 = 0.2;
const BUTTON: f32 = 48.0;
const PADDING: f32 = 6.0;
const BETWEEN: f32 = 4.0;
/// Around the line above the way back.
const SPLIT: f32 = 13.0;
const BUTTONS: f32 = 5.0;

pub struct Bar {
    open: bool,
    part: f32,
    /// When it hides, once it was drawn.
    until: Option<f64>,
    /// When it is all there.
    rect: Rect,
    right: f32,
    /// The fingers that don't touch the game, and where those began that may be a swipe.
    ours: HashSet<i32>,
    swipe: Option<(i32, Pos2)>,
    /// The mouse was pressed on us.
    has_mouse: bool,
}

pub enum Owner {
    Game,
    /// Nobody gets it.
    Edge,
    Bar,
}

impl Bar {
    pub fn new() -> Self {
        Self {
            open: false,
            part: 0.0,
            until: None,
            rect: Rect::NOTHING,
            right: f32::INFINITY,
            ours: HashSet::new(),
            swipe: None,
            has_mouse: false,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_visible(&self) -> bool {
        self.open || self.part > 0.0
    }

    pub fn open(&mut self) {
        self.open = true;
        self.until = None;
    }

    pub fn close(&mut self) -> bool {
        std::mem::take(&mut self.open)
    }

    pub fn touch(&mut self, phase: TouchPhase, id: i32, at: Pos2) -> Owner {
        match phase {
            TouchPhase::Start if self.open => {
                self.ours.insert(id);
                self.until = None;
                if self.rect.contains(at) {
                    return Owner::Bar;
                }
                self.open = false;
                Owner::Edge
            }
            TouchPhase::Start if at.x >= self.right - EDGE => {
                self.ours.insert(id);
                self.swipe = Some((id, at));
                Owner::Edge
            }
            TouchPhase::Start => {
                // A lost end of an earlier one must not keep it from the game.
                self.ours.remove(&id);
                Owner::Game
            }
            _ if !self.ours.contains(&id) => Owner::Game,
            _ => {
                let from = self.swipe.filter(|it| it.0 == id).map(|it| it.1);
                if from.is_some_and(|from| from.x - at.x >= SWIPE) {
                    self.swipe = None;
                    self.open();
                }
                if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                    self.ours.remove(&id);
                    if from.is_some() {
                        self.swipe = None;
                    }
                }
                Owner::Bar
            }
        }
    }

    /// A click at the very edge opens it, as games may use the edge without one.
    pub fn mouse(&mut self, at: Pos2, pressed: bool, held: bool) -> bool {
        if pressed {
            let is_edge = at.x >= self.right - 2.0;
            self.has_mouse = self.open || is_edge;
            if self.open && !self.rect.contains(at) {
                self.open = false;
            } else if is_edge {
                self.open();
            }
        }
        let ours = self.has_mouse || self.open && self.rect.contains(at) && !held;
        self.has_mouse &= held;
        ours
    }

    pub fn place(&mut self, state: &GameState) {
        let (view, scale) = (&state.view, state.view.scale.max(0.1));
        let [width, height] = view.size.map(|it| it as f32 / scale);
        let (top, bottom) = (view.insets.top / scale, height - view.insets.bottom / scale);
        let size = vec2(
            BUTTON + 2.0 * PADDING,
            BUTTONS * BUTTON + 3.0 * BETWEEN + SPLIT + 2.0 * PADDING,
        );
        let right = width - view.insets.right / scale - 10.0;
        let center = pos2(right - size.x / 2.0, (top + bottom) / 2.0);
        self.rect = Rect::from_center_size(center, size);
        self.right = width;
    }

    pub fn show(&mut self, ui: &mut Ui, state: &GameState, actions: &mut Vec<Action>) {
        let ctx = ui.ctx().clone();
        let (now, step) = ctx.input(|it| (it.time, it.stable_dt.min(0.05) / ANIMATION));
        if !self.ours.is_empty() || self.has_mouse {
            self.until = None;
        }
        let until = *self.until.get_or_insert(now + STAY);
        if now >= until {
            self.open = false;
        }
        let step = if self.open { step } else { -step };
        self.part = (self.part + step).clamp(0.0, 1.0);
        if self.part == 0.0 {
            return;
        }
        if self.part < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after_secs((until - now) as f32);
        }

        let away = self.right - self.rect.left() + 24.0;
        let slide = away * (1.0 - easing::cubic_out(self.part));
        let rect = self.rect.translate(vec2(slide, 0.0));
        ui.interact(rect, Id::unique("bar"), Sense::click_and_drag());
        let corner = rect.width() / 2.0;
        let painter = ui.painter();
        painter.add(theme::SHADOW.as_shape(rect, corner));
        let edge = Stroke::new(1.0, theme::LINE);
        let ground = theme::PANEL.gamma_multiply(0.94);
        painter.rect(rect, corner, ground, edge, StrokeKind::Outside);

        let keyboard = match state.keyboard {
            true => Look::Chosen,
            false => Look::Bare,
        };
        let (pointer, pointer_name, other) = match state.pointer {
            PointerMode::Touch => (Icon::Finger, "Touch. Change to mouse", PointerMode::Mouse),
            PointerMode::Mouse => (Icon::Mouse, "Mouse. Change to touch", PointerMode::Touch),
        };
        let (sound, sound_name) = match state.sound {
            true => (Icon::Sound, "Sound off"),
            false => (Icon::Muted, "Sound on"),
        };
        let (fill, fill_name) = match state.fill {
            true => (Icon::Fill, "Fit to the screen"),
            false => (Icon::Fit, "Fill the screen"),
        };
        let buttons = [
            (
                Icon::Keyboard,
                "Keyboard",
                keyboard,
                Action::Keyboard(!state.keyboard),
            ),
            (pointer, pointer_name, Look::Bare, Action::Pointer(other)),
            (sound, sound_name, Look::Bare, Action::Sound(!state.sound)),
            (fill, fill_name, Look::Bare, Action::Fill(!state.fill)),
            (Icon::Library, "Library", Look::Bare, Action::Library),
        ];
        let mut top = rect.top() + PADDING;
        for (index, (icon, name, look, action)) in buttons.into_iter().enumerate() {
            if icon == Icon::Library {
                let y = top - BETWEEN + SPLIT / 2.0;
                let across = rect.shrink2(vec2(16.0, 0.0)).x_range();
                ui.painter().hline(across, y, edge);
                top += SPLIT - BETWEEN;
            }
            let at = pos2(rect.left() + PADDING, top);
            top += BUTTON + BETWEEN;
            let button = Rect::from_min_size(at, vec2(BUTTON, BUTTON));
            let response = widgets::icon_button(ui, index, button, icon, name, look);
            if response.clicked() {
                if matches!(action, Action::Keyboard(_) | Action::Library) {
                    self.open = false;
                }
                self.until = None;
                actions.push(action);
            }
        }
    }
}
