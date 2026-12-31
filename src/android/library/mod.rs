//! What we draw ourselves: the games, and the bar over one that runs.
//!
//! The caller owns everything about games. It says what there is in each frame, and gets back what
//! the user wants. All sizes and places it gives are in pixels.

mod bar;
mod covers;
mod icons;
mod pad;
mod setup;
mod sheets;
mod theme;
mod wall;
mod widgets;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use android_activity::input::Keycode;
use anyhow::{anyhow, Result};
use egui::{
    pos2, vec2, ClippedPrimitive, Context, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton,
    Pos2, RawInput, Rect, TexturesDelta, TouchDeviceId, TouchId, ViewportId, ViewportInfo,
};
use egui_glow::{
    glow::{self, HasContext},
    Painter,
};

pub use covers::Picture;
pub use egui::TouchPhase;

use crate::core::{
    controls::{Control, Inputs},
    pad::Held,
};

/// What the caller calls a game. It has to stay the same.
pub type GameId = Arc<str>;

/// Around the screen, where the camera or bars of Android are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Of the framebuffer.
    pub size: [u32; 2],
    pub insets: Insets,
    /// The density divided by 160.
    pub scale: f32,
}

#[derive(Clone, Debug)]
pub struct LibraryState {
    pub view: View,
    pub games: Vec<GameCard>,
    /// While what all games need is installed.
    pub setup: Option<Setup>,
}

/// How far that is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setup {
    /// It is unpacked or started.
    pub step: usize,
    /// Of this step, from 0 to 1, if that is known.
    pub part: Option<f32>,
    /// For all steps.
    pub left: Option<Duration>,
}

#[derive(Clone, Debug)]
pub struct GameCard {
    pub id: GameId,
    pub name: String,
    /// A new `Arc` makes a new cover.
    pub icon: Option<Arc<Picture>>,
    pub status: Status,
    pub options: Options,
    /// All its programs, and which one is started.
    pub entries: Vec<Entry>,
    pub chosen: Option<usize>,
}

/// A program of a game.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub file: String,
    pub icon: Option<Arc<Picture>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Ready,
    /// Something else is installed before.
    Waiting,
    Working,
    /// The user has to say which of its programs is the game.
    Choosing,
    /// Its cover fills the screen until `game_bar` is called.
    Starting,
    Running,
    /// What to tell about it.
    Failed(String),
}

/// How to run a game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub translator: Translator,
    pub graphics: Graphics,
    pub windows: Windows,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Translator {
    #[default]
    Box64,
    Fex,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Graphics {
    #[default]
    Full,
    /// Without 3D, which is faster.
    Flat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Windows {
    Xp,
    Seven,
    #[default]
    Ten,
    Eleven,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameState {
    pub view: View,
    /// Whether the keyboard of Android is there.
    pub keyboard: bool,
    pub pointer: PointerMode,
    pub sound: bool,
    /// The picture is stretched to the whole screen.
    pub fill: bool,
    /// The game is on an external display, and this screen is a touchpad.
    pub has_monitor: bool,
    pub has_controller: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerMode {
    /// The game is touched where the finger is.
    #[default]
    Touch,
    /// The screen is a touchpad.
    Mouse,
}

/// What the user wants. Those about the bar say how it should be from now on.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Start it, or go back to it if it runs.
    Play(GameId),
    /// End it, or stop what is done for it.
    Stop(GameId),
    Add,
    /// Google Play wants the app to lead there.
    Privacy,
    Remove(GameId),
    Retry(GameId),
    SetOptions(GameId, Options),
    Choose(GameId, usize),
    Keyboard(bool),
    Pointer(PointerMode),
    Sound(bool),
    Fill(bool),
    /// Keep the buttons over this game, and what a controller does in it.
    Inputs(Inputs),
    /// Leave the game, which may go on.
    Library,
}

pub struct Ui {
    canvas: Canvas,
    wall: wall::Wall,
    bar: bar::Bar,
    buttons: pad::Buttons,
    /// Whether the last frame was over a game, and whether that is elsewhere.
    in_game: bool,
    has_monitor: bool,
}

/// egui, and what it draws with.
struct Canvas {
    ctx: Context,
    painter: Painter,
    start: Instant,
    /// What happened since the last frame.
    events: Vec<Event>,
    /// The finger that is the pointer.
    finger: Option<i32>,
    mouse_buttons: u32,
    scale: f32,
    wait: Option<Duration>,
    /// The last picture, for as long as it stays the same.
    shapes: Vec<ClippedPrimitive>,
}

impl Ui {
    /// The context has to be current, now and in all other calls. After it was lost, make another,
    /// but drop this one first, or it deletes things of the new context that have the same names.
    pub fn new(gl: Arc<glow::Context>) -> Result<Self> {
        let painter = Painter::new(gl, "", None, false).map_err(|error| anyhow!("{error}"))?;
        let ctx = Context::default();
        theme::install(&ctx);
        Ok(Self {
            canvas: Canvas {
                ctx,
                painter,
                start: Instant::now(),
                events: Vec::new(),
                finger: None,
                mouse_buttons: 0,
                scale: 1.0,
                wait: Some(Duration::ZERO),
                shapes: Vec::new(),
            },
            wall: Default::default(),
            bar: bar::Bar::new(),
            buttons: pad::Buttons::new(Inputs::default()),
            in_game: false,
            has_monitor: false,
        })
    }

    /// Returns whether it is for us. Otherwise it is for the game.
    pub fn touch(&mut self, phase: TouchPhase, id: i32, x: f32, y: f32) -> bool {
        let at = pos2(x, y) / self.canvas.scale;
        let owner = match self.is_in_game() {
            true => self.bar.touch(phase, id, at),
            false => bar::Owner::Bar,
        };
        match owner {
            bar::Owner::Game => return self.buttons.touch(phase, id, at),
            bar::Owner::Edge => {}
            bar::Owner::Bar => self.canvas.touch(phase, id, at),
        }
        self.canvas.wait = Some(Duration::ZERO);
        true
    }

    /// Where the mouse is, the buttons that are down as in `MotionEvent.getButtonState`, and how
    /// far its wheel turned. Not all clicks tell their button: give 1 then. Returns whether it is
    /// for us.
    pub fn mouse(&mut self, x: f32, y: f32, buttons: u32, wheel: (f32, f32)) -> bool {
        let at = pos2(x, y) / self.canvas.scale;
        let pressed = buttons & !self.canvas.mouse_buttons != 0;
        if self.is_in_game() && !self.bar.mouse(at, pressed, buttons != 0) {
            self.canvas.mouse_buttons = buttons;
            return false;
        }
        self.canvas.wait = Some(Duration::ZERO);
        self.canvas.mouse(at, buttons, wheel);
        true
    }

    /// The arrow keys and Enter of keyboards, remotes and controllers. Returns whether it is for us.
    pub fn key(&mut self, code: Keycode, pressed: bool) -> bool {
        if self.is_in_game() && !self.bar.is_open() {
            return false;
        }
        let key = match code {
            Keycode::DpadUp => Key::ArrowUp,
            Keycode::DpadDown => Key::ArrowDown,
            Keycode::DpadLeft => Key::ArrowLeft,
            Keycode::DpadRight => Key::ArrowRight,
            Keycode::Tab => Key::Tab,
            Keycode::Enter
            | Keycode::NumpadEnter
            | Keycode::DpadCenter
            | Keycode::Space
            | Keycode::ButtonA => Key::Enter,
            // The same as a long press.
            Keycode::Menu | Keycode::ButtonX | Keycode::ButtonY => Key::F10,
            Keycode::Escape | Keycode::ButtonB => {
                return !pressed || self.back();
            }
            _ => return false,
        };
        if self.is_in_game() {
            // It stays for longer.
            self.bar.open();
        }
        self.canvas.wait = Some(Duration::ZERO);
        widgets::set_uses_keys(&self.canvas.ctx, true);
        self.canvas.events.push(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        true
    }

    /// Close what is open. Returns whether something was.
    pub fn back(&mut self) -> bool {
        let closed = if self.in_game {
            self.buttons.back() || self.bar.close()
        } else {
            self.wall.back()
        };
        if closed {
            self.canvas.wait = Some(Duration::ZERO);
        }
        closed
    }

    /// Whether what is touched belongs to the game, or to the bar.
    fn is_in_game(&self) -> bool {
        self.in_game && !self.buttons.is_editing()
    }

    /// Whether something of ours is over the game, which then doesn't get the mouse for itself.
    pub fn is_open(&self) -> bool {
        self.bar.is_open() || self.buttons.is_editing()
    }

    /// How the user plays the game that comes.
    pub fn set_inputs(&mut self, inputs: Inputs) {
        self.buttons = pad::Buttons::new(inputs);
    }

    /// What the parts of a controller do in it.
    pub fn controls(&self) -> &[Control] {
        self.buttons.controls()
    }

    /// Whether a part of the controller is used to choose it, as the user changes what they do.
    pub fn asks_for_part(&self) -> bool {
        self.buttons.asks_for_part()
    }

    /// The buttons on the screen go away, or the part is the one to change.
    pub fn use_controller(&mut self, part: Option<u32>) {
        match part.filter(|_| self.asks_for_part()) {
            Some(part) => self.buttons.choose(part),
            None => self.hide_buttons(),
        }
    }

    /// The user changes the buttons, and the game has to wait.
    pub fn is_editing(&self) -> bool {
        self.buttons.is_editing()
    }

    /// What they hold at a time in milliseconds.
    pub fn held(&self, time: u64, is_captured: bool) -> Held {
        self.buttons.held(time, is_captured)
    }

    /// Whether one was pressed since the last time.
    pub fn take_press(&mut self) -> bool {
        std::mem::take(&mut self.buttons.pressed)
    }

    /// Nothing on the screen is held any more.
    pub fn let_go(&mut self) {
        self.buttons.let_go();
    }

    /// Something real is used. They come back when the screen is touched.
    pub fn hide_buttons(&mut self) {
        self.buttons.go_away();
    }

    /// Slide the bar in, as a swipe from the edge does. Android may keep that swipe for itself.
    pub fn show_bar(&mut self) {
        self.bar.open();
        self.canvas.wait = Some(Duration::ZERO);
    }

    /// Draw all games on the whole framebuffer.
    pub fn library(&mut self, state: &LibraryState) -> Vec<Action> {
        if std::mem::take(&mut self.in_game) {
            self.canvas.let_go();
            self.bar = bar::Bar::new();
        }
        let [r, g, b, a] = theme::PAPER.to_normalized_gamma_f32();
        self.canvas.painter.clear(state.view.size, [r, g, b, a]);
        let mut actions = Vec::new();
        let wall = &mut self.wall;
        self.canvas
            .frame(&state.view, |ui| wall.show(ui, state, &mut actions));
        actions
    }

    /// Draw the bar and the buttons over the game that is already there.
    pub fn game_bar(&mut self, state: &GameState) -> Vec<Action> {
        if !std::mem::replace(&mut self.in_game, true) {
            self.canvas.let_go();
            self.wall.enter_game();
        }
        self.canvas.scale = state.view.scale.max(0.1);
        self.bar.place(state, &self.buttons);
        if std::mem::replace(&mut self.has_monitor, state.has_monitor) != state.has_monitor {
            self.canvas.wait = Some(Duration::ZERO);
        }
        self.buttons.place(&state.view);
        let mut actions = Vec::new();
        let is_covered = self.bar.is_visible() || self.wall.has_curtain();
        if !is_covered && !self.buttons.is_visible() && !state.has_monitor {
            self.canvas.let_go();
            self.canvas.wait = None;
            return actions;
        }
        if self.canvas.wait.is_none() && !self.buttons.changed {
            self.canvas.paint(&state.view, &mut TexturesDelta::default());
            return actions;
        }
        let (wall, bar, buttons) = (&mut self.wall, &mut self.bar, &mut self.buttons);
        self.canvas.frame(&state.view, |ui| {
            if state.has_monitor {
                touchpad(ui);
            }
            buttons.show(ui, state.has_controller);
            wall.curtain(ui);
            bar.show(ui, state, buttons, &mut actions);
        });
        if self.buttons.changed {
            self.canvas.wait = Some(Duration::ZERO);
        }
        actions.extend(self.buttons.take_change().map(Action::Inputs));
        actions
    }

    /// When to draw again if nothing happens until then.
    pub fn repaint_after(&self) -> Option<Duration> {
        self.canvas.wait
    }
}

/// Instead of the game, which is on an external display.
fn touchpad(ui: &egui::Ui) {
    let (screen, painter) = (ui.ctx().viewport_rect(), ui.painter());
    painter.rect_filled(screen, 0.0, theme::PAPER);
    let middle = screen.center();
    let calm = theme::MUTED.gamma_multiply(0.6);
    icons::paint(painter, icons::Icon::Computer, middle - vec2(0.0, 26.0), 40.0, calm);
    let align = egui::Align2::CENTER_CENTER;
    let text = "Slide here to move the mouse, tap to click";
    painter.text(middle + vec2(0.0, 16.0), align, text, theme::font(), calm);
}

impl Drop for Ui {
    fn drop(&mut self) {
        self.canvas.painter.destroy();
    }
}

impl Canvas {
    fn touch(&mut self, phase: TouchPhase, id: i32, at: Pos2) {
        widgets::set_uses_keys(&self.ctx, false);
        if phase == TouchPhase::Start && self.finger.is_none() {
            self.finger = Some(id);
        }
        if self.finger != Some(id) {
            return;
        }
        self.events.push(Event::Touch {
            device_id: TouchDeviceId(0),
            id: TouchId::from(id),
            phase,
            pos: at,
            force: None,
        });
        match phase {
            TouchPhase::Start => {
                self.events.push(Event::PointerMoved(at));
                self.press(at, PointerButton::Primary, true);
            }
            TouchPhase::Move => self.events.push(Event::PointerMoved(at)),
            TouchPhase::End => {
                self.finger = None;
                self.press(at, PointerButton::Primary, false);
                self.events.push(Event::PointerGone);
            }
            TouchPhase::Cancel => {
                self.finger = None;
                self.release();
            }
        }
    }

    fn mouse(&mut self, at: Pos2, buttons: u32, wheel: (f32, f32)) {
        widgets::set_uses_keys(&self.ctx, false);
        self.events.push(Event::PointerMoved(at));
        let changed = std::mem::replace(&mut self.mouse_buttons, buttons) ^ buttons;
        for (bit, button) in [(1, PointerButton::Primary), (2, PointerButton::Secondary)] {
            if changed & bit != 0 {
                self.press(at, button, buttons & bit != 0);
            }
        }
        if wheel != (0.0, 0.0) {
            self.events.push(Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(wheel.0, wheel.1),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            });
        }
    }

    fn press(&mut self, pos: Pos2, button: PointerButton, pressed: bool) {
        self.events.push(Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }

    /// What was held belongs to a screen that is gone.
    fn let_go(&mut self) {
        self.events.clear();
        match self.finger {
            Some(id) => self.touch(TouchPhase::Cancel, id, Pos2::ZERO),
            None => self.release(),
        }
    }

    /// Nothing is held any more, and nothing was clicked: that would not be so far away.
    fn release(&mut self) {
        let away = pos2(-1e5, -1e5);
        self.events.push(Event::PointerMoved(away));
        self.press(away, PointerButton::Primary, false);
        self.events.push(Event::PointerGone);
    }

    /// What happened, up to the first press. egui finds what is below a press only in a frame of its
    /// own, and a quick tap can be over before we draw.
    fn next_events(&mut self) -> Vec<Event> {
        let is_press = |it: &Event| matches!(it, Event::PointerButton { pressed: true, .. });
        match self.events.iter().position(is_press) {
            Some(press) => {
                let rest = self.events.split_off(press + 1);
                std::mem::replace(&mut self.events, rest)
            }
            None => std::mem::take(&mut self.events),
        }
    }

    fn paint(&mut self, view: &View, textures: &mut TexturesDelta) {
        let (size, scale) = (view.size, view.scale.max(0.1));
        self.painter
            .paint_and_update_textures(size, scale, &self.shapes, textures);
        // egui leaves it on, and nobody else expects that.
        unsafe { self.painter.gl().disable(glow::SCISSOR_TEST) };
    }

    fn frame(&mut self, view: &View, add: impl FnMut(&mut egui::Ui)) {
        let scale = view.scale.max(0.1);
        self.scale = scale;
        let [width, height] = view.size.map(|it| it as f32);
        let viewport = ViewportInfo {
            native_pixels_per_point: Some(scale),
            ..Default::default()
        };
        let input = RawInput {
            viewports: [(ViewportId::ROOT, viewport)].into_iter().collect(),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, height) / scale)),
            max_texture_side: Some(self.painter.max_texture_side()),
            time: Some(self.start.elapsed().as_secs_f64()),
            events: self.next_events(),
            focused: true,
            ..Default::default()
        };
        let mut output = self.ctx.run_ui(input, add);
        self.shapes = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        self.paint(view, &mut output.textures_delta);
        let delay = output.viewport_output.get(&ViewportId::ROOT);
        let delay = delay.map_or(Duration::MAX, |it| it.repaint_delay);
        self.wait = match self.events.is_empty() {
            true => (delay < Duration::from_secs(3600)).then_some(delay),
            false => Some(Duration::ZERO),
        };
    }
}
