//! Buttons and sticks on the screen that press keys: where they are, and what the fingers on them
//! hold.
//!
//! All sizes are in dp, so that they fit thumbs on every screen. Places are measured from the
//! nearest side and from the bottom, so that they stay at the thumbs when the screen changes.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::controls;

/// What Linux calls the buttons of the mouse. Keys are below them.
pub const LEFT: u32 = 0x110;
pub const RIGHT: u32 = 0x111;
pub const MIDDLE: u32 = 0x112;

/// Up, left, down and right.
pub const ARROWS: [u32; 4] = [103, 105, 108, 106];
pub const WASD: [u32; 4] = [17, 30, 31, 32];

/// How much further than its edge a button is felt. Between two buttons, both are.
const REACH: f32 = 1.42;
/// Of the radius, how far a stick has to go before it does something.
pub const REST: f32 = 0.25;
/// Of the way to one side, how much it has to go to the other one as well to be a diagonal.
const DIAGONAL: f32 = 0.383;
/// Of the width and the height, where a stick comes to the finger.
const SIDE: f32 = 0.4;
const TOP: f32 = 0.25;
/// In milliseconds, how long a button that repeats is held, and then not held. Games look only once
/// in each of their pictures.
const REPEAT: u64 = 85;

pub const SMALLEST: f32 = 18.0;
pub const LARGEST: f32 = 110.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub pieces: Vec<Piece>,
    /// How well it is seen, up to 1.
    pub strength: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub kind: Kind,
    /// What it holds, all at once. Those of a stick are for up, left, down and right.
    pub keys: Vec<u32>,
    /// Its middle, from the left side, or from the right one if it is negative.
    pub x: f32,
    /// From the bottom.
    pub y: f32,
    pub radius: f32,
    #[serde(default)]
    pub symbol: Option<Symbol>,
    #[serde(default)]
    pub mode: Mode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Button,
    /// Four keys.
    Stick,
    /// Moves the mouse around the middle of the picture, and holds its keys meanwhile.
    Aim,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Hold,
    /// A touch presses it, and another one lets go.
    Stay,
    Repeat,
}

/// What a button does in the game, for those who don't know its keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Symbol {
    Jump,
    Shoot,
    Dash,
    Hand,
    Bag,
    Reload,
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Jump,
    Aim,
    Mouse,
    Empty,
}

/// Where the pieces can be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

pub type Place = (f32, f32);

fn distance(a: Place, b: Place) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

impl Piece {
    pub fn button(keys: &[u32], x: f32, y: f32, radius: f32) -> Self {
        let keys = keys.to_vec();
        Self { kind: Kind::Button, keys, x, y, radius, symbol: None, mode: Mode::Hold }
    }

    fn with(self, symbol: Symbol) -> Self {
        Self { symbol: Some(symbol), ..self }
    }

    pub fn stick(keys: [u32; 4], x: f32, y: f32) -> Self {
        Self { kind: Kind::Stick, ..Self::button(&keys, x, y, 58.0) }
    }

    pub fn aim(x: f32, y: f32) -> Self {
        Self { kind: Kind::Aim, ..Self::button(&[LEFT], x, y, 58.0) }
    }

    /// Always as a whole on the screen, also on one that is smaller than where it was made.
    pub fn middle(&self, area: &Area) -> Place {
        let x = if self.x < 0.0 { area.right } else { area.left } + self.x;
        let r = self.radius;
        let inside = |at: f32, from: f32, to: f32| at.min(to - r).max(from + r);
        (inside(x, area.left, area.right), inside(area.bottom - self.y, area.top, area.bottom))
    }

    pub fn move_to(&mut self, at: Place, area: &Area) {
        let is_left = at.0 < (area.left + area.right) / 2.0;
        // One at the very edge still belongs to its side.
        self.x = match is_left {
            true => (at.0 - area.left).max(0.0),
            false => (at.0 - area.right).min(-1.0),
        };
        self.y = area.bottom - at.1;
    }

    pub fn has(&self, at: Place, area: &Area, reach: f32) -> bool {
        distance(self.middle(area), at) <= self.radius * reach
    }
}

impl Layout {
    pub fn new(template: Template) -> Self {
        const ESCAPE: u32 = 1;
        const SPACE: u32 = 57;
        const E: u32 = 18;
        let menu = || Piece::button(&[ESCAPE], 30.0, 372.0, 20.0).with(Symbol::Menu);
        let pieces = match template {
            Template::Jump => vec![
                Piece::stick(ARROWS, 92.0, 118.0),
                Piece::button(&[44], -58.0, 95.0, 38.0).with(Symbol::Jump),
                Piece::button(&[45], -140.0, 70.0, 32.0).with(Symbol::Shoot),
                Piece::button(&[46], -62.0, 185.0, 32.0).with(Symbol::Dash),
                menu(),
            ],
            Template::Aim => vec![
                Piece::stick(WASD, 92.0, 118.0),
                Piece::aim(-108.0, 118.0),
                Piece::button(&[SPACE], -214.0, 62.0, 32.0).with(Symbol::Dash),
                Piece::button(&[E], -52.0, 230.0, 28.0).with(Symbol::Hand),
                menu(),
            ],
            Template::Mouse => vec![
                Piece::button(&[RIGHT], -52.0, 80.0, 34.0),
                Piece::button(&[42], 52.0, 80.0, 30.0),
                Piece::button(&[2], -46.0, 210.0, 24.0),
                Piece::button(&[3], -46.0, 268.0, 24.0),
                Piece::button(&[4], -46.0, 326.0, 24.0),
                menu(),
            ],
            Template::Empty => Vec::new(),
        };
        Self { pieces, strength: 0.7 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    Down,
    Move,
    Up,
}

struct Finger {
    id: i32,
    at: Place,
    /// The stick that it moves, and from where.
    stick: Option<(usize, Place)>,
}

/// The fingers on a layout. It has to be let go before the layout changes.
#[derive(Default)]
pub struct Pad {
    fingers: Vec<Finger>,
    /// The buttons that stay pressed.
    staying: BTreeSet<usize>,
}

/// What the game gets to know.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held {
    pub keys: BTreeSet<u32>,
    /// Where the mouse is around the middle of the picture, to the right and down, together at
    /// most 1.
    pub aim: Option<Place>,
    /// Likewise, how fast it moves instead.
    pub mouse: Option<Place>,
    /// Whether it changes with time alone.
    pub repeats: bool,
}

impl Held {
    /// Adds what a stick does, whose knob is this far to the right and down, of 1. A game that
    /// captured the mouse looks around with it, so aiming doesn't click there.
    pub fn stick(&mut self, kind: Kind, keys: &[u32], (x, y): Place, is_captured: bool) {
        let far = x.hypot(y);
        if far < REST {
            return;
        }
        if kind != Kind::Aim {
            let ways = [-y, -x, y, x];
            let gone = ways.iter().zip(keys).filter(|it| *it.0 > far * DIAGONAL);
            self.keys.extend(gone.map(|it| it.1));
            return;
        }
        let by = 1.0 / far.max(1.0);
        let at = Some((x * by, y * by));
        if is_captured {
            self.mouse = at;
        } else {
            self.aim = at;
            self.keys.extend(keys);
        }
    }

    pub fn join(&mut self, other: &Held) {
        self.keys.extend(&other.keys);
        self.aim = self.aim.or(other.aim);
        self.mouse = self.mouse.or(other.mouse);
        self.repeats |= other.repeats;
    }
}

impl Pad {
    pub fn let_go(&mut self) {
        self.fingers.clear();
        self.staying.clear();
    }

    pub fn is_touched(&self) -> bool {
        !self.fingers.is_empty()
    }

    /// Returns whether it is for us. Otherwise it is for the game.
    pub fn touch(&mut self, touch: Touch, id: i32, at: Place, layout: &Layout, area: &Area) -> bool {
        match touch {
            Touch::Down => {
                // Its end was lost.
                self.fingers.retain(|it| it.id != id);
                let touched: Vec<_> = buttons(at, layout, area).collect();
                for index in &touched {
                    if layout.pieces[*index].mode == Mode::Stay && !self.staying.remove(index) {
                        self.staying.insert(*index);
                    }
                }
                let stick = match touched.is_empty() {
                    true => self.stick(at, layout, area),
                    false => None,
                };
                if touched.is_empty() && stick.is_none() {
                    return false;
                }
                self.fingers.push(Finger { id, at, stick });
                true
            }
            Touch::Move => {
                let Some(finger) = self.fingers.iter_mut().find(|it| it.id == id) else { return false };
                finger.at = at;
                if let Some((index, from)) = &mut finger.stick {
                    // A thumb that goes too far takes it along, so that the way back is short.
                    let (radius, far) = (layout.pieces[*index].radius, distance(at, *from));
                    if far > radius {
                        let part = 1.0 - radius / far;
                        *from = (from.0 + (at.0 - from.0) * part, from.1 + (at.1 - from.1) * part);
                    }
                }
                true
            }
            Touch::Up => {
                let count = self.fingers.len();
                self.fingers.retain(|it| it.id != id);
                self.fingers.len() < count
            }
        }
    }

    /// The stick that a finger takes. One that is touched stays where it is, and the others come.
    fn stick(&self, at: Place, layout: &Layout, area: &Area) -> Option<(usize, Place)> {
        let sticks = || {
            let all = layout.pieces.iter().enumerate();
            all.filter(|(index, it)| it.kind != Kind::Button && !self.uses(*index))
        };
        if let Some((index, piece)) = sticks().find(|it| it.1.has(at, area, 1.0)) {
            return Some((index, piece.middle(area)));
        }
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        if at.1 < area.top + height * TOP {
            return None;
        }
        let comes = |it: &Piece| match it.x < 0.0 {
            // Aiming is where a game is clicked as well.
            _ if it.kind == Kind::Aim => it.has(at, area, REACH),
            false => at.0 < area.left + width * SIDE,
            true => at.0 > area.right - width * SIDE,
        };
        sticks().find(|it| comes(it.1)).map(|it| (it.0, at))
    }

    fn uses(&self, index: usize) -> bool {
        self.fingers.iter().any(|it| it.stick.is_some_and(|it| it.0 == index))
    }

    /// Where a stick is now, and where its knob is from there.
    pub fn stick_at(&self, index: usize) -> Option<(Place, Place)> {
        self.fingers.iter().find_map(|it| {
            let (_, from) = it.stick.filter(|it| it.0 == index)?;
            Some((from, (it.at.0 - from.0, it.at.1 - from.1)))
        })
    }

    pub fn is_pressed(&self, index: usize, layout: &Layout, area: &Area) -> bool {
        let is_on = |it: &Finger| it.stick.is_none() && buttons(it.at, layout, area).any(|it| it == index);
        self.staying.contains(&index)
            || layout.pieces[index].mode != Mode::Stay && self.fingers.iter().any(is_on)
    }

    /// At a time in milliseconds.
    pub fn held(&self, layout: &Layout, area: &Area, time: u64, is_captured: bool) -> Held {
        let mut held = Held::default();
        for (index, piece) in layout.pieces.iter().enumerate() {
            if piece.kind == Kind::Button {
                if !self.is_pressed(index, layout, area) {
                    continue;
                }
                let repeats = piece.mode == Mode::Repeat;
                held.repeats |= repeats;
                if !repeats || time / REPEAT % 2 == 0 {
                    held.keys.extend(&piece.keys);
                }
                continue;
            }
            let Some((_, (x, y))) = self.stick_at(index) else { continue };
            let part = (x / piece.radius, y / piece.radius);
            held.stick(piece.kind, &piece.keys, part, is_captured);
        }
        held
    }
}

/// Those that a finger presses.
fn buttons<'a>(at: Place, layout: &'a Layout, area: &'a Area) -> impl Iterator<Item = usize> + 'a {
    let all = layout.pieces.iter().enumerate();
    let near = all.filter(move |(_, it)| it.kind == Kind::Button && it.has(at, area, REACH));
    near.map(|it| it.0)
}

/// What is written on a key, or on a part of a controller.
pub fn name(key: u32) -> &'static str {
    const NAMES: [&str; 89] = [
        "", "Esc", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=", "⌫", "Tab", "Q", "W",
        "E", "R", "T", "Y", "U", "I", "O", "P", "[", "]", "Enter", "Ctrl", "A", "S", "D", "F", "G",
        "H", "J", "K", "L", ";", "'", "`", "Shift", "\\", "Z", "X", "C", "V", "B", "N", "M", ",",
        ".", "/", "Shift", "*", "Alt", "Space", "Caps", "F1", "F2", "F3", "F4", "F5", "F6", "F7",
        "F8", "F9", "F10", "Num", "Scroll", "7", "8", "9", "-", "4", "5", "6", "+", "1", "2", "3",
        "0", ".", "", "", "\\", "F11", "F12",
    ];
    match key {
        103 => "↑",
        105 => "←",
        106 => "→",
        108 => "↓",
        111 => "Del",
        0x130 => "A",
        0x131 => "B",
        0x133 => "X",
        0x134 => "Y",
        0x136 => "LB",
        0x137 => "RB",
        0x13a => "View",
        0x13b => "Menu",
        0x13d => "LS",
        0x13e => "RS",
        controls::LEFT_TRIGGER => "LT",
        controls::RIGHT_TRIGGER => "RT",
        controls::LEFT_STICK => "Left stick",
        controls::RIGHT_STICK => "Right stick",
        controls::CROSS => "Cross",
        _ => NAMES.get(key as usize).copied().unwrap_or(""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: Area = Area { left: 0.0, top: 0.0, right: 900.0, bottom: 412.0 };
    const JUMP: Place = (842.0, 317.0);
    const SHOOT: Place = (760.0, 342.0);
    const DASH: Place = (838.0, 227.0);

    fn keys(pad: &Pad, layout: &Layout) -> Vec<u32> {
        pad.held(layout, &PHONE, 0, false).keys.into_iter().collect()
    }

    #[test]
    fn a_stick_comes_to_the_thumb() {
        let (mut pad, layout) = (Pad::default(), Layout::new(Template::Jump));
        assert!(pad.touch(Touch::Down, 1, (250.0, 200.0), &layout, &PHONE));
        assert!(keys(&pad, &layout).is_empty());
        pad.touch(Touch::Move, 1, (290.0, 205.0), &layout, &PHONE);
        assert_eq!(keys(&pad, &layout), [ARROWS[3]]);
        pad.touch(Touch::Move, 1, (290.0, 160.0), &layout, &PHONE);
        assert_eq!(keys(&pad, &layout), [ARROWS[0], ARROWS[3]]);
        // It went too far, and still turns at once.
        pad.touch(Touch::Move, 1, (500.0, 200.0), &layout, &PHONE);
        pad.touch(Touch::Move, 1, (420.0, 200.0), &layout, &PHONE);
        assert_eq!(keys(&pad, &layout), [ARROWS[1]]);
        assert!(pad.touch(Touch::Up, 1, (420.0, 200.0), &layout, &PHONE));
        assert!(keys(&pad, &layout).is_empty());
    }

    #[test]
    fn a_stick_that_is_touched_stays() {
        let (mut pad, layout) = (Pad::default(), Layout::new(Template::Jump));
        pad.touch(Touch::Down, 1, (135.0, 294.0), &layout, &PHONE);
        assert_eq!(keys(&pad, &layout), [ARROWS[3]]);
    }

    #[test]
    fn one_thumb_presses_two_buttons() {
        let (mut pad, layout) = (Pad::default(), Layout::new(Template::Jump));
        let between = ((JUMP.0 + SHOOT.0) / 2.0, (JUMP.1 + SHOOT.1) / 2.0);
        for (at, expected) in [(JUMP, vec![44]), (SHOOT, vec![45]), (DASH, vec![46]), (between, vec![44, 45])] {
            assert!(pad.touch(Touch::Down, 1, at, &layout, &PHONE));
            assert_eq!(keys(&pad, &layout), expected);
            pad.touch(Touch::Up, 1, at, &layout, &PHONE);
        }
        // It slides from one to the other.
        pad.touch(Touch::Down, 1, SHOOT, &layout, &PHONE);
        pad.touch(Touch::Move, 1, JUMP, &layout, &PHONE);
        assert_eq!(keys(&pad, &layout), [44]);
        pad.touch(Touch::Down, 2, SHOOT, &layout, &PHONE);
        assert_eq!(keys(&pad, &layout), [44, 45]);
    }

    #[test]
    fn the_game_gets_the_rest() {
        let (mut pad, layout) = (Pad::default(), Layout::new(Template::Jump));
        for at in [(450.0, 200.0), (250.0, 40.0), (600.0, 100.0)] {
            assert!(!pad.touch(Touch::Down, 1, at, &layout, &PHONE), "{at:?}");
            assert!(!pad.touch(Touch::Move, 1, JUMP, &layout, &PHONE));
            assert!(!pad.touch(Touch::Up, 1, JUMP, &layout, &PHONE));
        }
        let empty = Layout::new(Template::Empty);
        assert!(!pad.touch(Touch::Down, 1, JUMP, &empty, &PHONE));
    }

    #[test]
    fn buttons_stay_and_repeat() {
        let (mut pad, mut layout) = (Pad::default(), Layout::new(Template::Jump));
        layout.pieces[1].mode = Mode::Stay;
        layout.pieces[2].mode = Mode::Repeat;
        pad.touch(Touch::Down, 1, JUMP, &layout, &PHONE);
        pad.touch(Touch::Up, 1, JUMP, &layout, &PHONE);
        assert_eq!(keys(&pad, &layout), [44]);
        pad.touch(Touch::Down, 1, SHOOT, &layout, &PHONE);
        let at = |time| pad.held(&layout, &PHONE, time, false);
        assert!(at(0).keys.contains(&45) && !at(REPEAT).keys.contains(&45) && at(2 * REPEAT).keys.contains(&45));
        assert!(at(0).repeats);
        pad.touch(Touch::Up, 1, SHOOT, &layout, &PHONE);
        pad.touch(Touch::Down, 1, JUMP, &layout, &PHONE);
        assert!(keys(&pad, &layout).is_empty());
    }

    #[test]
    fn aiming_holds_the_mouse() {
        let (mut pad, layout) = (Pad::default(), Layout::new(Template::Aim));
        let middle = layout.pieces[1].middle(&PHONE);
        pad.touch(Touch::Down, 1, middle, &layout, &PHONE);
        assert_eq!(pad.held(&layout, &PHONE, 0, false), Held::default());
        pad.touch(Touch::Move, 1, (middle.0, middle.1 - 200.0), &layout, &PHONE);
        let looking = pad.held(&layout, &PHONE, 0, true);
        assert!(looking.keys.is_empty() && looking.aim.is_none() && looking.mouse.is_some());
        let held = pad.held(&layout, &PHONE, 0, false);
        assert_eq!(held.keys.into_iter().collect::<Vec<_>>(), [LEFT]);
        let (x, y) = held.aim.unwrap();
        assert!(x.abs() < 0.01 && (y + 1.0).abs() < 0.01, "{x} {y}");
    }

    #[test]
    fn it_fits_every_screen() {
        let screens = [PHONE, Area { right: 360.0, bottom: 740.0, ..PHONE }, Area { left: 40.0, top: 20.0, right: 640.0, bottom: 340.0 }];
        for area in screens {
            for template in [Template::Jump, Template::Aim, Template::Mouse] {
                for mut piece in Layout::new(template).pieces {
                    let (at, r) = (piece.middle(&area), piece.radius);
                    assert!(at.0 - r >= area.left && at.0 + r <= area.right, "{piece:?} {at:?}");
                    assert!(at.1 - r >= area.top && at.1 + r <= area.bottom, "{piece:?} {at:?}");
                    piece.move_to(at, &area);
                    assert!(distance(piece.middle(&area), at) < 1.1);
                }
            }
        }
    }

    #[test]
    fn all_keys_have_names() {
        assert_eq!([name(1), name(44), name(57), name(28), name(88), name(68)], ["Esc", "Z", "Space", "Enter", "F12", "F10"]);
        assert_eq!(ARROWS.map(name), ["↑", "←", "↓", "→"]);
        assert_eq!(WASD.map(name), ["W", "A", "S", "D"]);
        assert!(controls::BUTTONS.iter().chain(&controls::STICKS).all(|it| !name(*it).is_empty()));
    }
}
