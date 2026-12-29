//! Fingers that move the mouse, instead of being where they click.

use std::time::{Duration, Instant};

use super::compositor::{Compositor, Phase};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
/// Until then, a finger that didn't move clicks.
const CLICK: Duration = Duration::from_millis(250);
/// In pixels, what still counts as not moving.
const REST: f32 = 16.0;

#[derive(Default)]
pub struct Trackpad {
    fingers: Vec<(i32, f32, f32)>,
    start: Option<Instant>,
    moved: f32,
    /// The most fingers at once since the first one.
    most: usize,
    /// When it clicked. A finger that comes right after that drags.
    clicked: Option<Instant>,
    is_dragging: bool,
}

impl Trackpad {
    pub fn let_go(&mut self, to: &mut Compositor) {
        if std::mem::take(&mut self.is_dragging) {
            to.button(LEFT, false);
        }
        self.fingers.clear();
        self.start = None;
    }

    /// Returns the button that it clicked, which is still to be released.
    pub fn touch(&mut self, id: i32, phase: Phase, x: f32, y: f32, to: &mut Compositor) -> Option<u32> {
        match phase {
            Phase::Down => {
                if self.fingers.is_empty() {
                    self.start = Some(Instant::now());
                    (self.moved, self.most) = (0.0, 0);
                    // Shows where it is.
                    to.move_by(0.0, 0.0);
                    if self.clicked.take().is_some_and(|it| it.elapsed() < CLICK) {
                        self.is_dragging = true;
                        to.button(LEFT, true);
                    }
                }
                self.fingers.push((id, x, y));
                self.most = self.most.max(self.fingers.len());
            }
            Phase::Move => {
                let count = self.fingers.len() as f32;
                let Some(finger) = self.fingers.iter_mut().find(|it| it.0 == id) else { return None };
                let (dx, dy) = (x - finger.1, y - finger.2);
                (finger.1, finger.2) = (x, y);
                self.moved += dx.hypot(dy);
                if self.most > 1 {
                    to.scroll(-dx / 60.0 / count, -dy / 60.0 / count);
                } else {
                    to.move_by(dx * 1.5, dy * 1.5);
                }
            }
            Phase::Up | Phase::Cancel => {
                if !self.fingers.iter().any(|it| it.0 == id) {
                    return None;
                }
                self.fingers.retain(|it| it.0 != id);
                if !self.fingers.is_empty() {
                    return None;
                }
                let is_short = self.start.take().is_some_and(|it| it.elapsed() < CLICK);
                if std::mem::take(&mut self.is_dragging) {
                    to.button(LEFT, false);
                } else if phase == Phase::Up && is_short && self.moved < REST {
                    let button = if self.most > 1 { RIGHT } else { LEFT };
                    to.button(button, true);
                    self.clicked = Some(Instant::now());
                    return Some(button);
                }
            }
        }
        None
    }
}
