//! The buttons and sticks over a running game, and the way to make them.

mod controller;

use egui::{
    pos2, vec2, Align2, Color32, FontId, Id, Painter, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, TouchPhase, Ui, Vec2,
};

use super::{
    icons::{self, Icon},
    theme,
    widgets::{self, Look},
    View,
};
use crate::core::{
    controls::{Control, Inputs, WAYS},
    pad::{self, Area, Held, Kind, Layout, Mode, Pad, Piece, Symbol, Template, Touch, ARROWS, WASD},
};

const BUTTON: f32 = 46.0;
/// A button with its name below.
const CELL: Vec2 = vec2(58.0, 64.0);
/// As near as this, a piece lines up with another one.
const SNAP: f32 = 6.0;
/// How often a change can be undone.
const UNDO: usize = 50;

const KEYS: [[u32; 14]; 5] = [
    [1, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88, 111],
    [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 103],
    [15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 105],
    [42, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 28, 108],
    [29, 56, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 57, 106],
];

const SYMBOLS: [Symbol; 7] = [
    Symbol::Jump,
    Symbol::Shoot,
    Symbol::Dash,
    Symbol::Hand,
    Symbol::Bag,
    Symbol::Reload,
    Symbol::Menu,
];

const TEMPLATES: [(Template, &str); 4] = [
    (Template::Jump, "Jump and shoot"),
    (Template::Aim, "Walk and aim"),
    (Template::Mouse, "Mouse and shortcuts"),
    (Template::Empty, "Empty"),
];

pub struct Buttons {
    inputs: Inputs,
    /// Something real is used instead, until the screen is touched.
    away: bool,
    pad: Pad,
    area: Area,
    editor: Option<Editor>,
    /// What the caller knows.
    saved: Inputs,
    /// Whether they look different than in the last picture.
    pub changed: bool,
    /// Whether one was pressed since the last time.
    pub pressed: bool,
}

#[derive(Default)]
struct Editor {
    page: Page,
    /// Whether the keys were put away, to see the game.
    is_bare: bool,
    /// Which button, or which part of the controller.
    selected: Option<usize>,
    before: History<Layout>,
    controls_before: History<Vec<Control>>,
    drag: Option<Drag>,
    /// It is over as soon as there is a layout.
    is_first: bool,
}

/// How it was before each change.
struct History<T>(Vec<T>);

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Keys,
    Layouts,
    Symbols,
    Controller,
}

enum Drag {
    New(Piece),
    /// Which one, and where it is from the finger.
    Old(usize, Vec2),
}

enum Tool {
    Undo,
    Keys,
    Page(Page),
    Strength,
    Done,
    Smaller,
    Larger,
    Symbols,
    Symbol(Option<Symbol>),
    Mode(Mode),
    Remove,
}

impl Buttons {
    pub fn new(mut inputs: Inputs) -> Self {
        inputs.shows_buttons &= inputs.buttons.is_some();
        Self {
            saved: inputs.clone(),
            inputs,
            away: false,
            pad: Pad::default(),
            area: Area { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 },
            editor: None,
            changed: true,
            pressed: false,
        }
    }

    pub fn is_shown(&self) -> bool {
        self.inputs.shows_buttons
    }

    pub fn controls(&self) -> &[Control] {
        &self.inputs.controls
    }

    pub fn asks_for_part(&self) -> bool {
        self.editor.as_ref().is_some_and(|it| it.page == Page::Controller)
    }

    pub fn is_visible(&self) -> bool {
        self.is_shown() && !self.away || self.is_editing()
    }

    pub fn is_editing(&self) -> bool {
        self.editor.is_some()
    }

    /// What is to be kept for the next time, if the user changed it.
    pub fn take_change(&mut self) -> Option<Inputs> {
        let is_moving = self.editor.as_ref().is_some_and(|it| it.drag.is_some());
        if is_moving || self.saved == self.inputs {
            return None;
        }
        self.saved = self.inputs.clone();
        Some(self.saved.clone())
    }

    /// Shows or hides them. The first time, the user chooses where to start.
    pub fn show_all(&mut self, show: bool) {
        self.let_go();
        self.inputs.shows_buttons = show;
        self.away = false;
        if show && self.inputs.buttons.is_none() {
            let page = Page::Layouts;
            self.editor = Some(Editor { page, is_first: true, ..Default::default() });
        }
    }

    /// Changes what the user plays with: the buttons on the screen, or else the controller.
    pub fn edit(&mut self, has_controller: bool) {
        let page = match has_controller && !self.is_visible() {
            true => Page::Controller,
            false => Page::Keys,
        };
        self.let_go();
        self.editor = Some(Editor { page, ..Default::default() });
    }

    /// The user wants to change this part of the controller.
    pub fn choose(&mut self, part: u32) {
        if let Some(editor) = &mut self.editor {
            editor.selected = controller::index(part);
            self.changed = true;
        }
    }

    pub fn back(&mut self) -> bool {
        let Some(editor) = &mut self.editor else { return false };
        self.changed = true;
        if editor.selected.take().is_some() && !editor.is_first {
            if editor.page == Page::Symbols {
                editor.page = Page::Keys;
            }
        } else if editor.page == Page::Layouts && !editor.is_first {
            editor.page = Page::Keys;
        } else {
            self.inputs.shows_buttons &= self.inputs.buttons.is_some();
            self.editor = None;
        }
        true
    }

    pub fn let_go(&mut self) {
        self.pad.let_go();
        self.changed = true;
    }

    /// A real keyboard or controller is used.
    pub fn go_away(&mut self) {
        if !std::mem::replace(&mut self.away, true) {
            self.let_go();
        }
    }

    pub fn place(&mut self, view: &View) {
        let scale = view.scale.max(0.1);
        let [width, height] = view.size.map(|it| it as f32 / scale);
        let sides = &view.insets;
        let area = Area {
            left: sides.left / scale,
            top: sides.top / scale,
            right: width - sides.right / scale,
            bottom: height - sides.bottom / scale,
        };
        if self.area != area {
            self.area = area;
            self.let_go();
        }
    }

    /// Returns whether it is for us. Otherwise it is for the game.
    pub fn touch(&mut self, phase: TouchPhase, id: i32, at: Pos2) -> bool {
        if std::mem::take(&mut self.away) {
            self.changed = true;
        }
        let Some(layout) = self.inputs.buttons.as_ref().filter(|_| self.is_shown()) else { return false };
        let touch = match phase {
            TouchPhase::Start => Touch::Down,
            TouchPhase::Move => Touch::Move,
            TouchPhase::End | TouchPhase::Cancel => Touch::Up,
        };
        let count = |pad: &Pad| {
            let all = 0..layout.pieces.len();
            all.filter(|it| pad.is_pressed(*it, layout, &self.area)).count()
        };
        let before = count(&self.pad);
        let ours = self.pad.touch(touch, id, (at.x, at.y), layout, &self.area);
        self.pressed |= count(&self.pad) > before;
        self.changed |= ours;
        ours
    }

    pub fn held(&self, time: u64, is_captured: bool) -> Held {
        match &self.inputs.buttons {
            Some(layout) if self.is_visible() && !self.is_editing() => {
                self.pad.held(layout, &self.area, time, is_captured)
            }
            _ => Held::default(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, has_controller: bool) {
        self.changed = false;
        if let Some(editor) = &mut self.editor {
            if editor.show(ui, &mut self.inputs, &self.area, has_controller) {
                self.inputs.shows_buttons &= self.inputs.buttons.is_some();
                self.editor = None;
                self.changed = true;
                ui.ctx().request_repaint();
            }
            return;
        }
        let Some(layout) = self.inputs.buttons.as_ref().filter(|_| self.is_visible()) else { return };
        for (index, piece) in layout.pieces.iter().enumerate() {
            let stick = self.pad.stick_at(index);
            let (at, knob) = stick.unwrap_or((piece.middle(&self.area), (0.0, 0.0)));
            let pressed = stick.is_some() || self.pad.is_pressed(index, layout, &self.area);
            let look = if pressed { State::Pressed } else { State::Calm };
            paint(ui.painter(), piece, at.into(), knob.into(), look, layout.strength);
        }
    }
}

impl Editor {
    /// Returns whether the user is done.
    fn show(&mut self, ui: &mut Ui, inputs: &mut Inputs, area: &Area, has_controller: bool) -> bool {
        let screen = ui.ctx().content_rect();
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(110));
        let ground = ui.interact(screen, Id::unique("buttons ground"), Sense::click());
        if self.page == Page::Layouts {
            return self.layouts(ui, &mut inputs.buttons, area, ground.clicked());
        }
        if self.page == Page::Controller {
            self.selected = self.selected.filter(|_| !ground.clicked());
            return self.controller(ui, inputs, area);
        }
        let Some(layout) = &mut inputs.buttons else { return true };
        if ground.clicked() {
            (self.selected, self.page) = (None, Page::Keys);
        }
        self.pieces(ui, layout, area);
        self.drag(ui, layout, area);
        let bottom = pos2(area.left + (area.right - area.left) / 2.0, area.bottom - 12.0);
        if self.drag.is_some() {
            let bin = bin(bottom);
            let painter = ui.painter();
            painter.add(theme::SHADOW.as_shape(bin, 34.0));
            painter.rect_filled(bin, 34.0, theme::RED);
            icons::paint(painter, Icon::Trash, bin.center(), 28.0, theme::LIGHT);
            return false;
        }
        if self.shows_keys() {
            self.palette(ui, layout, area);
        }
        let keys = if self.shows_keys() { Look::Chosen } else { Look::Bare };
        let controller = (Icon::Gamepad, "Controller", Look::Bare, Tool::Page(Page::Controller));
        let mut tools = vec![
            (Icon::Undo, "Undo", Look::Bare, Tool::Undo),
            (Icon::Keyboard, "Keys", keys, Tool::Keys),
            (Icon::Library, "Layouts", Look::Bare, Tool::Page(Page::Layouts)),
            (Icon::Eye, "Visible", Look::Bare, Tool::Strength),
        ];
        tools.extend(has_controller.then_some(controller));
        let mut used = main_tools(ui, bottom, tools);
        if let Some(piece) = self.selected.and_then(|it| layout.pieces.get(it)) {
            used = used.or(self.menu(ui, piece, area));
        }
        used.is_some_and(|it| self.apply(it, layout))
    }

    fn apply(&mut self, tool: Tool, layout: &mut Layout) -> bool {
        match tool {
            Tool::Done => return true,
            Tool::Undo => {
                self.selected = None;
                self.before.undo(layout);
                return false;
            }
            Tool::Keys => {
                self.is_bare = self.shows_keys();
                (self.selected, self.page) = (None, Page::Keys);
                return false;
            }
            Tool::Page(page) => {
                (self.selected, self.page) = (None, page);
                return false;
            }
            Tool::Symbols => {
                self.page = if self.page == Page::Symbols { Page::Keys } else { Page::Symbols };
                return false;
            }
            _ => self.before.remember(layout),
        }
        if let Tool::Strength = tool {
            layout.strength = match layout.strength {
                it if it > 0.85 => 0.4,
                it if it > 0.55 => 1.0,
                _ => 0.7,
            };
        }
        let Some(index) = self.selected.filter(|it| *it < layout.pieces.len()) else { return false };
        let piece = &mut layout.pieces[index];
        let resized = |by: f32| (piece.radius * by).clamp(pad::SMALLEST, pad::LARGEST);
        match tool {
            Tool::Smaller => piece.radius = resized(1.0 / 1.15),
            Tool::Larger => piece.radius = resized(1.15),
            Tool::Symbol(symbol) => piece.symbol = symbol,
            Tool::Mode(mode) => piece.mode = if piece.mode == mode { Mode::Hold } else { mode },
            Tool::Remove => {
                layout.pieces.remove(index);
                (self.selected, self.page) = (None, Page::Keys);
            }
            _ => {}
        }
        false
    }

    /// All of them, which can be dragged and chosen.
    fn pieces(&mut self, ui: &mut Ui, layout: &mut Layout, area: &Area) {
        let dragged = match self.drag {
            Some(Drag::Old(index, _)) => Some(index),
            _ => None,
        };
        let strength = layout.strength.max(0.85);
        let mut started = None;
        for (index, piece) in layout.pieces.iter().enumerate() {
            let at = Pos2::from(piece.middle(area));
            let side = 2.0 * piece.radius.max(theme::TOUCH / 2.0);
            let touch = Rect::from_center_size(at, vec2(side, side));
            let response = ui.interact(touch, Id::unique("button").with(index), Sense::click_and_drag());
            let name = names(piece);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            if response.clicked() {
                self.page = Page::Keys;
                self.selected = if self.selected == Some(index) { None } else { Some(index) };
            }
            if response.drag_started() {
                let from = response.interact_pointer_pos().unwrap_or(at);
                started = Some(Drag::Old(index, at - from));
            }
            let is_chosen = dragged == Some(index) || dragged.is_none() && self.selected == Some(index);
            let look = if is_chosen { State::Chosen } else { State::Calm };
            paint(ui.painter(), piece, at, Vec2::ZERO, look, strength);
        }
        if started.is_some() && self.drag.is_none() {
            self.before.remember(layout);
            self.selected = None;
            self.drag = started;
        }
    }

    fn drag(&mut self, ui: &mut Ui, layout: &mut Layout, area: &Area) {
        let Some(drag) = &self.drag else { return };
        let (at, is_over) = ui.ctx().input(|it| (it.pointer.interact_pos(), !it.pointer.any_down()));
        let at = at.unwrap_or(pos2(-1e5, -1e5));
        // The touch was taken from us.
        if at.x < -1e4 {
            self.drag = None;
            if let Some(before) = self.before.0.pop() {
                *layout = before;
            }
            return;
        }
        let bottom = pos2(area.left + (area.right - area.left) / 2.0, area.bottom - 12.0);
        let is_away = bin(bottom).expand(14.0).contains(at);
        let (own, at) = match drag {
            Drag::New(_) => (None, at),
            Drag::Old(index, offset) => (Some(*index), at + *offset),
        };
        let is_button = match drag {
            Drag::New(piece) => piece.kind == Kind::Button,
            Drag::Old(index, _) => layout.pieces[*index].kind == Kind::Button,
        };
        // Dropped on another one, both are pressed at once.
        let below = layout.pieces.iter().enumerate().position(|(index, it)| {
            is_button && Some(index) != own && it.kind == Kind::Button && it.has((at.x, at.y), area, 0.55)
        });
        let at = match below {
            Some(_) => at,
            None => self.line_up(ui.painter(), layout, own, at, area),
        };
        if let Some(index) = below.filter(|_| !is_away) {
            let piece = &layout.pieces[index];
            let ring = Stroke::new(3.0, theme::ACCENT);
            ui.painter().circle_stroke(piece.middle(area).into(), piece.radius + 7.0, ring);
        }
        match drag {
            Drag::New(piece) => {
                paint(ui.painter(), piece, at, Vec2::ZERO, State::Chosen, 1.0);
            }
            Drag::Old(index, _) => layout.pieces[*index].move_to((at.x, at.y), area),
        }
        if !is_over {
            ui.ctx().request_repaint();
            return;
        }
        let drag = self.drag.take();
        self.page = Page::Keys;
        if is_away {
            if let Some(index) = own {
                layout.pieces.remove(index);
            }
            return;
        }
        let piece = match drag {
            Some(Drag::New(mut piece)) => {
                piece.move_to((at.x, at.y), area);
                piece
            }
            Some(Drag::Old(index, _)) if below.is_some() => layout.pieces[index].clone(),
            _ => return,
        };
        match below {
            Some(below) => {
                let keys = &mut layout.pieces[below].keys;
                let new = piece.keys.into_iter().filter(|it| !keys.contains(it)).collect::<Vec<_>>();
                keys.extend(new);
                if let Some(index) = own {
                    layout.pieces.remove(index);
                }
            }
            None => layout.pieces.push(piece),
        }
    }

    /// Next to where it is, but in line with the others.
    fn line_up(&self, painter: &Painter, layout: &Layout, own: Option<usize>, at: Pos2, area: &Area) -> Pos2 {
        let others = || {
            let all = layout.pieces.iter().enumerate().filter(|it| Some(it.0) != own);
            all.map(|it| Pos2::from(it.1.middle(area)))
        };
        let line = Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.6));
        let mut placed = at;
        if let Some(other) = others().find(|it| (it.x - at.x).abs() < SNAP) {
            placed.x = other.x;
            painter.vline(other.x, area.top..=area.bottom, line);
        }
        if let Some(other) = others().find(|it| (it.y - at.y).abs() < SNAP) {
            placed.y = other.y;
            painter.hline(area.left..=area.right, other.y, line);
        }
        placed
    }

    /// The keyboard and the mouse that buttons are made of.
    fn palette(&mut self, ui: &mut Ui, layout: &mut Layout, area: &Area) {
        const GAP: f32 = 5.0;
        const MARGIN: f32 = 12.0;
        const TITLE: f32 = 26.0;
        let sources = [
            Piece::stick(ARROWS, 0.0, 0.0),
            Piece::stick(WASD, 0.0, 0.0),
            Piece::aim(0.0, 0.0),
            Piece::button(&[pad::LEFT], 0.0, 0.0, 32.0),
            Piece::button(&[pad::RIGHT], 0.0, 0.0, 32.0),
            Piece::button(&[pad::MIDDLE], 0.0, 0.0, 32.0),
        ];
        let (width, height) = (area.right - area.left - 16.0, area.bottom - area.top);
        let is_wide = width > 640.0;
        let key_height = ((height - CELL.y - 60.0 - TITLE) / 6.0).clamp(24.0, 34.0);
        let keys_height = 5.0 * key_height + 4.0 * GAP;
        let round = if is_wide { ((keys_height - GAP) / 2.0).min(72.0) } else { 52.0 };
        let sides = if is_wide { 3.0 * (round + GAP) } else { 0.0 };
        let key_width = ((width - 2.0 * MARGIN - sides + GAP) / 14.0 - GAP).min(46.0);
        let keys_width = 14.0 * (key_width + GAP) - GAP;
        let extra = if is_wide { 0.0 } else { round + GAP };
        let size = vec2(keys_width + sides, keys_height + extra) + Vec2::splat(2.0 * MARGIN) + vec2(0.0, TITLE);
        let middle = area.left + (area.right - area.left) / 2.0;
        let panel = Rect::from_min_size(pos2(middle - size.x / 2.0, area.top + 8.0), size);
        ui.interact(panel, Id::unique("buttons keys"), Sense::click());
        widgets::sheet(ui.painter(), panel, 22.0);
        let title = pos2(panel.center().x, panel.top() + MARGIN + 6.0);
        ui.painter().text(title, Align2::CENTER_CENTER, "Drag a key onto the game", theme::font(), theme::MUTED);

        let inner = Rect::from_min_max(panel.min + vec2(MARGIN, MARGIN + TITLE), panel.max - Vec2::splat(MARGIN));
        let mut taken = None;
        for (index, piece) in sources.into_iter().enumerate() {
            let step = round + GAP;
            let left = match (is_wide, index) {
                (true, 0 | 1) => inner.left(),
                (true, _) => inner.right() - round - step * ((index % 2) ^ 1) as f32,
                (false, _) => inner.center().x - 3.0 * step + GAP / 2.0 + step * index as f32,
            };
            let row = match index {
                _ if !is_wide => 0.0,
                0 | 2 | 3 => 0.0,
                _ => 1.0,
            };
            let rect = Rect::from_min_size(pos2(left, inner.top() + step * row), Vec2::splat(round));
            let response = source(ui, 1000 + index, rect, &names(&piece));
            let shown = Piece { radius: round / 2.0 - 1.0, ..piece.clone() };
            let look = if response.is_pointer_button_down_on() { State::Pressed } else { State::Calm };
            paint(ui.painter(), &shown, rect.center(), Vec2::ZERO, look, 0.9);
            taken = taken.or(Self::take(&response, piece));
        }
        let left = if is_wide { inner.left() + round + GAP } else { inner.left() };
        for (index, key) in KEYS.as_flattened().iter().enumerate() {
            let (row, column) = ((index / 14) as f32, (index % 14) as f32);
            let at = pos2(
                left + column * (key_width + GAP),
                inner.top() + extra + row * (key_height + GAP),
            );
            let rect = Rect::from_min_size(at, vec2(key_width, key_height));
            let response = cap(ui, 1100 + index, rect, *key, false);
            taken = taken.or(Self::take(&response, Piece::button(&[*key], 0.0, 0.0, 32.0)));
        }
        match taken {
            Some((piece, true)) => {
                self.before.remember(layout);
                self.drag = Some(Drag::New(piece));
                ui.ctx().request_repaint();
            }
            Some((mut piece, false)) => {
                self.before.remember(layout);
                // Where the last ones are not.
                let shift = (layout.pieces.len() % 5) as f32 * 26.0;
                piece.move_to((middle + 30.0 + shift, area.bottom - 150.0 + shift / 2.0), area);
                layout.pieces.push(piece);
                self.selected = Some(layout.pieces.len() - 1);
            }
            None => {}
        }
    }

    /// Whether it is dragged. Otherwise it was tapped.
    fn take(response: &Response, piece: Piece) -> Option<(Piece, bool)> {
        if response.drag_started() {
            return Some((piece, true));
        }
        response.clicked().then_some((piece, false))
    }

    /// What can be done with the chosen one, next to it.
    fn shows_keys(&self) -> bool {
        self.selected.is_none() && self.page == Page::Keys && !self.is_bare
    }

    fn menu(&mut self, ui: &mut Ui, piece: &Piece, area: &Area) -> Option<Tool> {
        let look = |mode| if piece.mode == mode { Look::Chosen } else { Look::Bare };
        let mut tools = vec![
            (Icon::Minus, "Smaller", Look::Bare, Tool::Smaller),
            (Icon::Plus, "Larger", Look::Bare, Tool::Larger),
        ];
        if piece.kind == Kind::Button {
            let symbol = if self.page == Page::Symbols { Look::Chosen } else { Look::Bare };
            tools.extend([
                (Icon::Smile, "Symbol", symbol, Tool::Symbols),
                (Icon::Lock, "Stays on", look(Mode::Stay), Tool::Mode(Mode::Stay)),
                (Icon::Bolt, "Repeats", look(Mode::Repeat), Tool::Mode(Mode::Repeat)),
            ]);
        }
        tools.push((Icon::Trash, "Remove", Look::Bare, Tool::Remove));
        let size = vec2(CELL.x * tools.len() as f32, CELL.y);
        let at = Pos2::from(piece.middle(area));
        let above = at.y - piece.radius - 14.0 - size.y;
        let top = if above < area.top + 8.0 { at.y + piece.radius + 14.0 } else { above };
        let left = (at.x - size.x / 2.0).min(area.right - 16.0 - size.x).max(area.left + 16.0);
        let place = Rect::from_min_size(pos2(left, top), size);
        let used = row(ui, 200, place, tools);
        if self.page == Page::Symbols {
            return used.or(self.symbols(ui, piece, place, area));
        }
        used
    }

    fn symbols(&self, ui: &mut Ui, piece: &Piece, menu: Rect, area: &Area) -> Option<Tool> {
        const SIDE: f32 = 52.0;
        let size = vec2(SIDE * (SYMBOLS.len() + 1) as f32, SIDE);
        let above = menu.top() - 8.0 - size.y;
        let top = if above < area.top + 8.0 { menu.bottom() + 8.0 } else { above };
        let left = (menu.center().x - size.x / 2.0).min(area.right - 8.0 - size.x).max(area.left + 8.0);
        let rect = Rect::from_min_size(pos2(left, top), size);
        ui.interact(rect.expand(4.0), Id::unique("buttons symbols"), Sense::click());
        widgets::sheet(ui.painter(), rect.expand(4.0), 30.0);
        let mut used = None;
        for index in 0..=SYMBOLS.len() {
            let symbol = index.checked_sub(1).map(|it| SYMBOLS[it]);
            let at = rect.min + vec2(SIDE * index as f32, 0.0);
            let button = Rect::from_min_size(at, Vec2::splat(SIDE)).shrink(3.0);
            let look = if piece.symbol == symbol { Look::Chosen } else { Look::Bare };
            let response = match symbol {
                Some(it) => widgets::icon_button(ui, 300 + index, button, icon(it), "Symbol", look),
                None => {
                    let response = widgets::icon_button(ui, 300, button, Icon::None, "Key", look);
                    keys(ui.painter(), &piece.keys, button.center(), 15.0, SIDE - 12.0, theme::TEXT);
                    response
                }
            };
            if response.clicked() {
                used = Some(Tool::Symbol(symbol));
            }
        }
        used
    }

    /// Where to start.
    fn layouts(&mut self, ui: &mut Ui, layout: &mut Option<Layout>, area: &Area, is_away: bool) -> bool {
        const GAP: f32 = 14.0;
        const NAME: f32 = 30.0;
        let middle = pos2((area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0);
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        let title = 34.0;
        let card = {
            let width = ((width - 32.0 - GAP) / 2.0).min(300.0);
            let height = ((height - 24.0 - title - GAP) / 2.0).min(width * 0.5 + NAME);
            vec2(width, height)
        };
        let all = vec2(2.0 * card.x + GAP, 2.0 * card.y + GAP + title);
        let from = middle - all / 2.0;
        let text = if self.is_first { "How is this game played?" } else { "Start again with" };
        let at = pos2(middle.x, from.y + title / 2.0 - 4.0);
        ui.painter().text(at, Align2::CENTER_CENTER, text, theme::bold_font(), theme::TEXT);
        for (index, (template, name)) in TEMPLATES.into_iter().enumerate() {
            let place = vec2((index % 2) as f32 * (card.x + GAP), (index / 2) as f32 * (card.y + GAP) + title);
            let rect = Rect::from_min_size(from + place, card);
            let response = ui.interact(rect, Id::unique("layout").with(index), Sense::click());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            widgets::take_focus(&response);
            widgets::sheet(ui.painter(), rect, theme::CORNER);
            if response.is_pointer_button_down_on() || widgets::shows_focus(&response) {
                let ring = Stroke::new(2.0, theme::ACCENT);
                ui.painter().rect_stroke(rect, theme::CORNER, ring, StrokeKind::Inside);
            }
            let picture = Rect::from_min_max(rect.min + Vec2::splat(8.0), rect.max - vec2(8.0, NAME));
            small(ui.painter(), &Layout::new(template), picture);
            let at = pos2(rect.center().x, rect.bottom() - NAME / 2.0 - 1.0);
            ui.painter().text(at, Align2::CENTER_CENTER, name, theme::bold_font(), theme::TEXT);
            if !response.clicked() {
                continue;
            }
            if let Some(old) = &*layout {
                self.before.remember(old);
            }
            *layout = Some(Layout::new(template));
            self.page = Page::Keys;
            // An empty one is of no use before something is put there.
            return std::mem::take(&mut self.is_first) && template != Template::Empty;
        }
        if is_away {
            self.page = Page::Keys;
            return self.is_first;
        }
        false
    }
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Clone + PartialEq> History<T> {
    fn remember(&mut self, now: &T) {
        if self.0.last() != Some(now) {
            self.0.push(now.clone());
        }
        if self.0.len() > UNDO {
            self.0.remove(0);
        }
    }

    fn undo(&mut self, now: &mut T) {
        while let Some(before) = self.0.pop() {
            if before != *now {
                *now = before;
                break;
            }
        }
    }
}

fn bin(bottom: Pos2) -> Rect {
    Rect::from_min_max(bottom - vec2(95.0, CELL.y), bottom + vec2(95.0, 0.0))
}

/// Something to drag or to tap.
fn source(ui: &Ui, index: usize, rect: Rect, name: &str) -> Response {
    let response = ui.interact(rect.expand(2.0), ui.scope_id().with(index), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    response
}

/// A key to drag or to tap.
fn cap(ui: &Ui, index: usize, rect: Rect, key: u32, is_chosen: bool) -> Response {
    let response = source(ui, index, rect, name(key));
    let ground = match response.is_pointer_button_down_on() {
        true => theme::TEXT.gamma_multiply(0.3),
        false if is_chosen => theme::CHOSEN,
        false => theme::TEXT.gamma_multiply(0.11),
    };
    ui.painter().rect_filled(rect, 8.0, ground);
    label(ui.painter(), key, rect.center(), 14.0, rect.width() - 4.0, theme::TEXT);
    response
}

/// Those at the bottom, and the way out.
fn main_tools(ui: &mut Ui, bottom: Pos2, mut tools: Vec<(Icon, &'static str, Look, Tool)>) -> Option<Tool> {
    tools.push((Icon::Check, "Done", Look::Primary, Tool::Done));
    let size = vec2(CELL.x * tools.len() as f32, CELL.y);
    let place = Rect::from_min_size(bottom - vec2(size.x / 2.0, size.y), size);
    row(ui, 100, place, tools)
}

/// Buttons with their names, on one sheet.
fn row(ui: &mut Ui, first: usize, rect: Rect, tools: impl IntoIterator<Item = (Icon, &'static str, Look, Tool)>) -> Option<Tool> {
    let ground = rect.expand2(vec2(8.0, 4.0));
    ui.interact(ground, ui.scope_id().with(first + 99), Sense::click());
    widgets::sheet(ui.painter(), ground, 26.0);
    let mut used = None;
    for (index, (icon, name, look, tool)) in tools.into_iter().enumerate() {
        let cell = Rect::from_min_size(rect.min + vec2(CELL.x * index as f32, 0.0), CELL);
        let top = pos2(cell.center().x, cell.top() + BUTTON / 2.0);
        let button = Rect::from_center_size(top, Vec2::splat(BUTTON));
        let response = widgets::icon_button(ui, first + index, button, icon, name, look);
        let at = pos2(cell.center().x, cell.bottom() - 7.0);
        let font = FontId::proportional(11.0);
        ui.painter().text(at, Align2::CENTER_CENTER, name, font, theme::MUTED);
        if response.clicked() {
            used = Some(tool);
        }
    }
    used
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Calm,
    Pressed,
    /// In the editor.
    Chosen,
}

impl State {
    /// Of the ground and of the line around it.
    fn colors(self, strength: f32) -> (Color32, Color32) {
        let light = theme::LIGHT.gamma_multiply(strength);
        match self {
            State::Calm => (Color32::from_black_alpha((120.0 * strength) as u8), light.gamma_multiply(0.6)),
            State::Pressed => (theme::ACCENT.gamma_multiply(0.3), theme::ACCENT),
            State::Chosen => (Color32::from_black_alpha(150), theme::ACCENT),
        }
    }
}

fn paint(painter: &Painter, piece: &Piece, at: Pos2, knob: Vec2, state: State, strength: f32) {
    let radius = piece.radius;
    let light = theme::LIGHT.gamma_multiply(strength);
    let (ground, line) = state.colors(strength);
    painter.circle(at, radius, ground, Stroke::new(1.8, line));
    match piece.kind {
        Kind::Button => {
            let badge = match piece.mode {
                Mode::Hold => None,
                Mode::Stay => Some(Icon::Lock),
                Mode::Repeat => Some(Icon::Bolt),
            };
            if let Some(badge) = badge {
                let corner = at + Vec2::splat(-radius * 0.71);
                painter.circle_filled(corner, 9.0, theme::PANEL);
                icons::paint(painter, badge, corner, 13.0, theme::ACCENT);
            }
            let Some(symbol) = piece.symbol else {
                keys(painter, &piece.keys, at, radius * 0.62, radius * 1.6, light);
                return;
            };
            let size = (radius * 0.95).min(44.0);
            icons::paint(painter, icon(symbol), at - vec2(0.0, radius * 0.12), size, light);
            // In small pictures nobody could read it.
            if radius < pad::SMALLEST {
                return;
            }
            let below = at + vec2(0.0, radius * 0.66);
            keys(painter, &piece.keys, below, (radius * 0.32).clamp(9.0, 14.0), radius * 1.2, light);
        }
        Kind::Stick | Kind::Aim => {
            let length = knob.length();
            let knob = if length > radius { knob * (radius / length) } else { knob };
            let gray = light.gamma_multiply(0.7);
            if piece.keys == WAYS {
                for (y, width) in [(-0.3, 0.3), (0.0, 0.9), (0.3, 0.3)] {
                    let bar = Rect::from_center_size(at + vec2(0.0, y * radius), vec2(width, 0.3) * radius);
                    painter.rect_filled(bar, 0.0, gray);
                }
            } else {
                painter.circle_filled(at + knob, radius * 0.44, gray);
            }
            if piece.kind == Kind::Aim {
                let dark = theme::NIGHT.gamma_multiply(strength);
                icons::paint(painter, Icon::Aim, at + knob, radius * 0.42, dark);
                return;
            }
            let ways = [vec2(0.0, -1.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 0.0)];
            for (way, key) in ways.into_iter().zip(&piece.keys) {
                let size = (radius * 0.26).max(8.0);
                label(painter, *key, at + way * radius * 0.76, size, radius * 0.5, light);
            }
        }
    }
}

/// All on one button.
fn keys(painter: &Painter, keys: &[u32], at: Pos2, size: f32, width: f32, color: Color32) {
    if let [key] = keys {
        return label(painter, *key, at, size, width, color);
    }
    let step = width / keys.len().max(1) as f32;
    for (index, key) in keys.iter().enumerate() {
        let x = at.x - width / 2.0 + step * (index as f32 + 0.5);
        label(painter, *key, pos2(x, at.y), size * 0.8, step - 2.0, color);
    }
}

/// What a key is known as, not wider than there is room.
fn label(painter: &Painter, key: u32, at: Pos2, size: f32, width: f32, color: Color32) {
    let click = match key {
        pad::LEFT => Some(Icon::LeftClick),
        pad::RIGHT => Some(Icon::RightClick),
        pad::MIDDLE => Some(Icon::Wheel),
        _ => None,
    };
    if let Some(click) = click {
        return icons::paint(painter, click, at, (size * 1.7).min(width * 1.3), color);
    }
    let way = |keys: [u32; 4]| keys.iter().position(|it| *it == key);
    if let Some(way) = way(ARROWS).or(way(WAYS)) {
        let to = [vec2(0.0, -1.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 0.0)][way] * size * 0.45;
        let side = vec2(to.y, -to.x) * 0.75;
        // Those of the cross of a controller are printed on it like this.
        if key >= WAYS[0] {
            let points = vec![at + side * 1.2 - to * 0.7, at + to, at - side * 1.2 - to * 0.7];
            painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
            return;
        }
        let stroke = Stroke::new((size * 0.13).max(1.4), color);
        painter.line_segment([at - to, at + to], stroke);
        painter.line(vec![at + side, at + to, at - side], stroke);
        return;
    }
    let text = pad::name(key);
    let font = |size| FontId::new(size, egui::FontFamily::Name("bold".into()));
    let galley = painter.layout_no_wrap(text.into(), font(size), color);
    let part = width / galley.size().x.max(1.0);
    let galley = match part < 1.0 {
        true => painter.layout_no_wrap(text.into(), font((size * part).max(6.0)), color),
        false => galley,
    };
    painter.galley(at - galley.size() / 2.0, galley, color);
}

/// How a layout looks on a wide screen, with an old game in the middle.
fn small(painter: &Painter, layout: &Layout, rect: Rect) {
    painter.rect_filled(rect, 10.0, theme::NIGHT);
    let game = Rect::from_center_size(rect.center(), vec2(rect.height() * 4.0 / 3.0, rect.height()));
    painter.rect_filled(game.intersect(rect), 0.0, Color32::from_rgb(0x3a, 0x50, 0x6e));
    let by = rect.height() / 412.0;
    let area = Area { left: 0.0, top: 0.0, right: rect.width() / by, bottom: 412.0 };
    for piece in &layout.pieces {
        let at = rect.min + Vec2::from(piece.middle(&area)) * by;
        let radius = piece.radius * by;
        paint(painter, &Piece { radius, ..piece.clone() }, at, Vec2::ZERO, State::Calm, 1.0);
    }
}

fn icon(symbol: Symbol) -> Icon {
    match symbol {
        Symbol::Jump => Icon::Up,
        Symbol::Shoot => Icon::Aim,
        Symbol::Dash => Icon::Dash,
        Symbol::Hand => Icon::Finger,
        Symbol::Bag => Icon::Package,
        Symbol::Reload => Icon::Retry,
        Symbol::Menu => Icon::Menu,
    }
}

/// For those who don't see it.
fn name(key: u32) -> &'static str {
    match key {
        pad::LEFT => "Left click",
        pad::RIGHT => "Right click",
        pad::MIDDLE => "Middle click",
        _ => pad::name(key),
    }
}

fn names(piece: &Piece) -> String {
    let names: Vec<_> = piece.keys.iter().map(|it| name(*it)).collect();
    match piece.kind {
        Kind::Button => names.join(" + "),
        Kind::Stick => format!("Stick {}", names.join(" ")),
        Kind::Aim => "Aim".into(),
    }
}
