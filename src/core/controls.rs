//! What the parts of a controller do in a game: what they are there for, or what the user chose.
//!
//! All have the code that Linux has for them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::pad::{Held, Kind, Layout, REST};

/// The codes of axes are counted from here, as no key and no button is this high.
pub const AXES: u32 = 0x300;
pub const LEFT_STICK: u32 = AXES;
pub const LEFT_TRIGGER: u32 = AXES + 2;
pub const RIGHT_STICK: u32 = AXES + 3;
pub const RIGHT_TRIGGER: u32 = AXES + 5;
pub const CROSS: u32 = AXES + 0x10;
/// Up, left, down and right on the cross, as if they were buttons.
pub const WAYS: [u32; 4] = [0x220, 0x222, 0x221, 0x223];

pub const BUTTONS: [u32; 12] = [
    0x130, 0x131, 0x133, 0x134, 0x136, 0x137, LEFT_TRIGGER, RIGHT_TRIGGER, 0x13d, 0x13e, 0x13a, 0x13b,
];
/// The axis to the right. The one down is the next.
pub const STICKS: [u32; 3] = [LEFT_STICK, RIGHT_STICK, CROSS];

/// How the user plays a game, as far as it isn't what the game expects.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inputs {
    /// What is over it to press keys, and whether that is shown.
    pub buttons: Option<Layout>,
    pub shows_buttons: bool,
    /// The parts of a controller that do something else.
    pub controls: Vec<Control>,
}

/// What a part does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Control {
    pub part: u32,
    pub kind: Kind,
    /// As those of a button or stick on the screen. A stick without any is one for the game too.
    pub keys: Vec<u32>,
}

impl Control {
    /// What it is there for.
    pub fn own(part: u32) -> Self {
        let (kind, keys) = match part {
            LEFT_STICK | RIGHT_STICK => (Kind::Stick, Vec::new()),
            CROSS => (Kind::Stick, WAYS.to_vec()),
            _ => (Kind::Button, vec![part]),
        };
        Self { part, kind, keys }
    }

    pub fn of(controls: &[Control], part: u32) -> Self {
        let chosen = controls.iter().find(|it| it.part == part);
        chosen.cloned().unwrap_or_else(|| Self::own(part))
    }

    /// A button that did the same does what this part did, so that nothing is lost.
    pub fn choose(self, controls: &mut Vec<Control>) {
        let is_button = |it: &Self| matches!(it.keys[..], [key] if BUTTONS.contains(&key));
        let before = Self::of(controls, self.part);
        if is_button(&self) && is_button(&before) {
            let mut others = BUTTONS.iter().map(|it| Self::of(controls, *it));
            if let Some(other) = others.find(|it| it.keys == self.keys) {
                Self { keys: before.keys, ..other }.put(controls);
            }
        }
        self.put(controls);
    }

    fn put(self, controls: &mut Vec<Control>) {
        controls.retain(|it| it.part != self.part);
        if self != Self::own(self.part) {
            controls.push(self);
        }
    }
}

/// The part that a code belongs to.
pub fn part(code: u32) -> u32 {
    let is_first = BUTTONS.contains(&code) || STICKS.contains(&code);
    if is_first { code } else { code - 1 }
}

/// How far something goes.
pub fn most(code: u32) -> i32 {
    match part(code) {
        LEFT_STICK | RIGHT_STICK => 32767,
        LEFT_TRIGGER | RIGHT_TRIGGER => 255,
        _ => 1,
    }
}

/// What the game gets while the parts are where they are: all of the controller that it sees, and
/// what is held besides.
pub fn play(parts: &BTreeMap<u32, i32>, controls: &[Control]) -> (BTreeMap<u32, i32>, Held) {
    let at = |code| parts.get(&code).copied().unwrap_or(0);
    let far = |code| at(code) as f32 / most(code) as f32;
    let axes = STICKS.iter().flat_map(|it| [*it, it + 1]);
    let mut seen: BTreeMap<_, _> = axes.chain(BUTTONS).map(|it| (it, 0)).collect();
    let mut held = Held::default();
    for part in BUTTONS.into_iter().chain(STICKS) {
        let control = Control::of(controls, part);
        match control.kind {
            Kind::Button => {
                for key in control.keys {
                    if matches!(key, LEFT_TRIGGER | RIGHT_TRIGGER) {
                        seen.insert(key, seen[&key].max((far(part) * 255.0) as i32));
                    } else if far(part) > REST {
                        held.keys.insert(key);
                    }
                }
            }
            Kind::Stick if control.keys.is_empty() => {
                seen.extend([(part, at(part)), (part + 1, at(part + 1))]);
            }
            // Where the mouse is now is a better start than the middle, so it moves from there.
            kind => held.stick(kind, &control.keys, (far(part), far(part + 1)), true),
        }
    }
    for code in held.keys.split_off(&BUTTONS[0]) {
        match WAYS.iter().position(|it| *it == code) {
            Some(way) => seen.insert(CROSS + 1 - way as u32 % 2, if way < 2 { -1 } else { 1 }),
            None => seen.insert(code, 1),
        };
    }
    (seen, held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::pad::{ARROWS, LEFT};

    const A: u32 = 0x130;
    const B: u32 = 0x131;

    fn stick(part: u32, kind: Kind, keys: &[u32]) -> Control {
        Control { part, kind, keys: keys.to_vec() }
    }

    fn button(part: u32, key: u32) -> Control {
        stick(part, Kind::Button, &[key])
    }

    /// Of what the game sees, that which isn't at rest.
    fn seen(parts: &[(u32, i32)], controls: &[Control]) -> Vec<(u32, i32)> {
        let (seen, _) = play(&parts.iter().copied().collect(), controls);
        assert_eq!(seen.len(), 18);
        seen.into_iter().filter(|it| it.1 != 0).collect()
    }

    fn held(parts: &[(u32, i32)], controls: &[Control]) -> Held {
        play(&parts.iter().copied().collect(), controls).1
    }

    #[test]
    fn without_a_choice_all_stays() {
        let parts = [
            (A, 1), (0x13b, 1), (LEFT_STICK, 900), (LEFT_STICK + 1, -32767), (LEFT_TRIGGER, 7),
            (RIGHT_STICK + 1, 12000), (RIGHT_TRIGGER, 255), (CROSS, -1), (CROSS + 1, 1),
        ];
        assert_eq!(seen(&parts, &[]), parts);
        assert_eq!(held(&parts, &[]), Held::default());
        assert!(BUTTONS.iter().chain(&STICKS).all(|it| part(*it) == *it));
        assert_eq!([CROSS + 1, RIGHT_STICK + 1].map(part), [CROSS, RIGHT_STICK]);
    }

    #[test]
    fn a_stick_is_the_cross() {
        let controls = [stick(LEFT_STICK, Kind::Stick, &WAYS)];
        let at = |x, y| seen(&[(LEFT_STICK, x), (LEFT_STICK + 1, y)], &controls);
        assert_eq!(at(4000, -4000), []);
        assert_eq!(at(-20000, 1000), [(CROSS, -1)]);
        assert_eq!(at(20000, 1000), [(CROSS, 1)]);
        assert_eq!(at(0, -32767), [(CROSS + 1, -1)]);
        assert_eq!(at(22000, 22000), [(CROSS, 1), (CROSS + 1, 1)]);
        // The real one still works.
        assert_eq!(seen(&[(CROSS, 1)], &controls), [(CROSS, 1)]);
    }

    #[test]
    fn two_buttons_change_places() {
        let mut controls = Vec::new();
        button(A, B).choose(&mut controls);
        assert_eq!(seen(&[(A, 1)], &controls), [(B, 1)]);
        assert_eq!(seen(&[(B, 1)], &controls), [(A, 1)]);
        // A third one takes part, and still each is there once.
        button(A, RIGHT_TRIGGER).choose(&mut controls);
        assert_eq!(seen(&[(A, 1)], &controls), [(RIGHT_TRIGGER, 255)]);
        assert_eq!(seen(&[(RIGHT_TRIGGER, 200)], &controls), [(B, 1)]);
        assert_eq!(seen(&[(RIGHT_TRIGGER, 20)], &controls), []);
        button(A, B).choose(&mut controls);
        button(A, A).choose(&mut controls);
        assert_eq!(controls, []);
    }

    #[test]
    fn triggers_that_change_places_are_still_exact() {
        let mut controls = Vec::new();
        button(LEFT_TRIGGER, RIGHT_TRIGGER).choose(&mut controls);
        assert_eq!(seen(&[(LEFT_TRIGGER, 60)], &controls), [(RIGHT_TRIGGER, 60)]);
        assert_eq!(seen(&[(RIGHT_TRIGGER, 61)], &controls), [(LEFT_TRIGGER, 61)]);
    }

    #[test]
    fn keys_and_the_mouse() {
        let mut controls = Vec::new();
        for control in [
            button(A, 57),
            button(RIGHT_TRIGGER, LEFT),
            stick(CROSS, Kind::Stick, &ARROWS),
            stick(RIGHT_STICK, Kind::Aim, &[]),
        ] {
            control.choose(&mut controls);
        }
        let parts = [(A, 1), (RIGHT_TRIGGER, 255), (CROSS + 1, -1), (RIGHT_STICK, 32767)];
        assert_eq!(seen(&parts, &controls), []);
        let held = held(&parts, &controls);
        assert_eq!(held.keys.into_iter().collect::<Vec<_>>(), [57, ARROWS[0], LEFT]);
        assert_eq!((held.aim, held.mouse), (None, Some((1.0, 0.0))));
    }

    #[test]
    fn games_from_before_are_read() {
        #[derive(Default, Serialize, Deserialize)]
        #[serde(default)]
        struct Game {
            id: u64,
            #[serde(flatten)]
            inputs: Inputs,
        }
        let old = r#"{"id": 18446744073709551615, "buttons": {"pieces": [{"kind": "Stick",
            "keys": [103, 105, 108, 106], "x": 92.5, "y": 118.0, "radius": 58.0}],
            "strength": 0.7}, "shows_buttons": true}"#;
        let mut game: Game = serde_json::from_str(old).unwrap();
        assert_eq!((game.id, game.inputs.shows_buttons), (u64::MAX, true));
        assert_eq!(game.inputs.buttons.as_ref().unwrap().pieces[0].x, 92.5);
        assert_eq!(game.inputs.controls, []);
        button(A, B).choose(&mut game.inputs.controls);
        let new: Game = serde_json::from_str(&serde_json::to_string(&game).unwrap()).unwrap();
        assert_eq!(new.inputs, game.inputs);
        assert_eq!(serde_json::from_str::<Game>(r#"{"id": 1}"#).unwrap().inputs, Inputs::default());
    }
}
