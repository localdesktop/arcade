//! The symbols on buttons: round lines in a square of 24 units.

use std::f32::consts::TAU;

use egui::{pos2, vec2, Color32, Painter, Pos2, Shape, Stroke};

use Part::{Arc, Dot, Frame, Line, Loop, Solid};

/// How wide the lines are.
const LINE: f32 = 2.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    Play,
    Stop,
    Gear,
    Folder,
    Trash,
    Back,
    Retry,
    Plus,
    Keyboard,
    Finger,
    Mouse,
    Sound,
    Muted,
    Fit,
    Fill,
    Library,
    Translate,
    Picture,
    Windows,
    Gamepad,
    Computer,
    Package,
    Hourglass,
    Pencil,
    Undo,
    Eye,
    Check,
    Minus,
    Smile,
    Lock,
    Bolt,
    Aim,
    Up,
    Dash,
    Menu,
    LeftClick,
    RightClick,
    Wheel,
    None,
}

enum Part {
    Line(&'static [(f32, f32)]),
    /// The same, but closed.
    Loop(&'static [(f32, f32)]),
    /// Closed and filled.
    Solid(&'static [(f32, f32)]),
    /// The middle, the radius, and from where to where in degrees, clockwise from the right.
    Arc(f32, f32, f32, f32, f32),
    /// Left, top, width, height and the radius of the corners.
    Frame(f32, f32, f32, f32, f32),
    Dot(f32, f32),
}

impl Icon {
    fn parts(self) -> &'static [Part] {
        const SPEAKER: Part = Loop(&[
            (4.0, 9.5),
            (4.0, 14.5),
            (7.5, 14.5),
            (12.0, 18.5),
            (12.0, 5.5),
            (7.5, 9.5),
        ]);
        const SCREEN: Part = Frame(2.5, 5.0, 19.0, 14.0, 2.5);
        const MOUSE: Part = Frame(6.5, 3.0, 11.0, 18.0, 5.5);
        const BUTTONS: Part = Line(&[(6.5, 10.5), (17.5, 10.5)]);
        match self {
            Icon::Play => &[Solid(&[(8.5, 6.0), (18.5, 12.0), (8.5, 18.0)])],
            Icon::Stop => &[Frame(6.0, 6.0, 12.0, 12.0, 2.5)],
            // The teeth are made in `paint`.
            Icon::Gear => &[Arc(12.0, 12.0, 2.8, 0.0, 360.0)],
            Icon::Folder => &[Loop(&[
                (3.0, 5.5),
                (9.0, 5.5),
                (11.5, 8.5),
                (21.0, 8.5),
                (21.0, 19.0),
                (3.0, 19.0),
            ])],
            Icon::Trash => &[
                Line(&[(4.0, 7.0), (20.0, 7.0)]),
                Line(&[(9.0, 7.0), (9.0, 3.8), (15.0, 3.8), (15.0, 7.0)]),
                Line(&[(6.0, 7.0), (7.0, 20.5), (17.0, 20.5), (18.0, 7.0)]),
                Line(&[(10.2, 11.0), (10.4, 16.5)]),
                Line(&[(13.8, 11.0), (13.6, 16.5)]),
            ],
            Icon::Back => &[Line(&[(14.5, 5.0), (7.5, 12.0), (14.5, 19.0)])],
            Icon::Retry => &[
                Arc(12.0, 12.0, 8.5, 0.0, 316.0),
                Line(&[(18.1, 6.1), (20.5, 8.5)]),
                Line(&[(20.5, 3.5), (20.5, 8.5), (15.5, 8.5)]),
            ],
            Icon::Plus => &[
                Line(&[(12.0, 4.5), (12.0, 19.5)]),
                Line(&[(4.5, 12.0), (19.5, 12.0)]),
            ],
            Icon::Keyboard => &[
                Frame(2.5, 5.5, 19.0, 13.0, 2.5),
                Dot(6.7, 9.8),
                Dot(10.2, 9.8),
                Dot(13.8, 9.8),
                Dot(17.3, 9.8),
                Line(&[(8.0, 14.3), (16.0, 14.3)]),
            ],
            Icon::Finger => &[
                Line(&[
                    (9.5, 15.6),
                    (9.5, 7.6),
                    (10.1, 6.2),
                    (11.5, 5.6),
                    (12.9, 6.2),
                    (13.5, 7.6),
                    (13.5, 12.0),
                    (17.8, 12.9),
                    (19.2, 14.7),
                    (18.0, 21.0),
                    (10.7, 21.0),
                    (6.4, 16.2),
                    (6.6, 14.6),
                    (8.0, 14.4),
                    (9.5, 15.6),
                ]),
                Arc(11.5, 7.6, 5.6, 170.0, 370.0),
            ],
            Icon::Mouse => &[
                MOUSE,
                Line(&[(12.0, 7.0), (12.0, 10.0)]),
            ],
            Icon::Sound => &[
                SPEAKER,
                Arc(12.0, 12.0, 4.6, -48.0, 48.0),
                Arc(12.0, 12.0, 8.8, -48.0, 48.0),
            ],
            Icon::Muted => &[
                SPEAKER,
                Line(&[(16.0, 9.5), (21.0, 14.5)]),
                Line(&[(21.0, 9.5), (16.0, 14.5)]),
            ],
            Icon::Fit => &[
                SCREEN,
                Line(&[(7.5, 5.0), (7.5, 19.0)]),
                Line(&[(16.5, 5.0), (16.5, 19.0)]),
            ],
            Icon::Fill => &[
                SCREEN,
                Line(&[(6.8, 12.0), (17.2, 12.0)]),
                Line(&[(9.2, 9.6), (6.8, 12.0), (9.2, 14.4)]),
                Line(&[(14.8, 9.6), (17.2, 12.0), (14.8, 14.4)]),
            ],
            Icon::Library => &[
                Frame(4.0, 4.0, 6.2, 6.2, 1.8),
                Frame(13.8, 4.0, 6.2, 6.2, 1.8),
                Frame(4.0, 13.8, 6.2, 6.2, 1.8),
                Frame(13.8, 13.8, 6.2, 6.2, 1.8),
            ],
            Icon::Translate => &[
                Line(&[(4.0, 8.5), (20.0, 8.5)]),
                Line(&[(16.0, 4.5), (20.0, 8.5), (16.0, 12.5)]),
                Line(&[(20.0, 16.0), (4.0, 16.0)]),
                Line(&[(8.0, 12.0), (4.0, 16.0), (8.0, 20.0)]),
            ],
            Icon::Picture => &[
                Frame(3.0, 4.5, 18.0, 15.0, 2.5),
                Arc(8.3, 9.5, 1.3, 0.0, 360.0),
                Line(&[
                    (4.0, 18.0),
                    (9.8, 13.2),
                    (12.6, 15.8),
                    (16.0, 12.0),
                    (20.6, 16.6),
                ]),
            ],
            Icon::Windows => &[
                Frame(3.5, 3.5, 17.0, 17.0, 2.0),
                Line(&[(12.0, 3.5), (12.0, 20.5)]),
                Line(&[(3.5, 12.0), (20.5, 12.0)]),
            ],
            Icon::Gamepad => &[
                Frame(2.0, 6.5, 20.0, 11.5, 5.7),
                Line(&[(7.8, 10.2), (7.8, 14.2)]),
                Line(&[(5.8, 12.2), (9.8, 12.2)]),
                Dot(15.0, 13.6),
                Dot(17.6, 10.8),
            ],
            Icon::Computer => &[
                Frame(2.5, 4.0, 19.0, 12.5, 2.0),
                Line(&[(12.0, 16.5), (12.0, 20.5)]),
                Line(&[(8.0, 20.5), (16.0, 20.5)]),
            ],
            Icon::Package => &[
                Frame(3.5, 4.0, 17.0, 4.5, 1.0),
                Line(&[(5.0, 8.5), (5.0, 20.0), (19.0, 20.0), (19.0, 8.5)]),
                Line(&[(10.0, 12.5), (14.0, 12.5)]),
            ],
            Icon::Pencil => &[
                Loop(&[(4.0, 20.0), (5.0, 15.5), (16.0, 4.5), (19.5, 8.0), (8.5, 19.0)]),
                Line(&[(13.2, 7.3), (16.7, 10.8)]),
            ],
            Icon::Undo => &[
                Line(&[(8.5, 4.5), (4.0, 9.0), (8.5, 13.5)]),
                Line(&[(4.0, 9.0), (14.5, 9.0)]),
                Arc(14.5, 14.0, 5.0, -90.0, 90.0),
                Line(&[(14.5, 19.0), (9.0, 19.0)]),
            ],
            Icon::Eye => &[
                Arc(12.0, 18.5, 11.5, 214.0, 326.0),
                Arc(12.0, 5.5, 11.5, 34.0, 146.0),
                Arc(12.0, 12.0, 2.6, 0.0, 360.0),
            ],
            Icon::Check => &[Line(&[(5.0, 12.5), (10.0, 17.5), (19.0, 7.0)])],
            Icon::Minus => &[Line(&[(4.5, 12.0), (19.5, 12.0)])],
            Icon::Smile => &[
                Arc(12.0, 12.0, 9.0, 0.0, 360.0),
                Arc(12.0, 12.0, 4.8, 20.0, 160.0),
                Dot(9.0, 9.5),
                Dot(15.0, 9.5),
            ],
            Icon::Lock => &[
                Frame(5.0, 10.5, 14.0, 10.0, 2.5),
                Line(&[(8.2, 10.5), (8.2, 7.5)]),
                Arc(12.0, 7.5, 3.8, 180.0, 360.0),
                Line(&[(15.8, 7.5), (15.8, 10.5)]),
            ],
            Icon::Bolt => &[Loop(&[
                (13.5, 3.0),
                (5.5, 13.5),
                (11.5, 13.5),
                (10.5, 21.0),
                (18.5, 10.5),
                (12.5, 10.5),
            ])],
            Icon::Aim => &[
                Arc(12.0, 12.0, 6.5, 0.0, 360.0),
                Line(&[(12.0, 2.5), (12.0, 7.5)]),
                Line(&[(12.0, 16.5), (12.0, 21.5)]),
                Line(&[(2.5, 12.0), (7.5, 12.0)]),
                Line(&[(16.5, 12.0), (21.5, 12.0)]),
            ],
            Icon::Up => &[
                Line(&[(12.0, 20.0), (12.0, 4.5)]),
                Line(&[(5.5, 11.0), (12.0, 4.5), (18.5, 11.0)]),
            ],
            Icon::Dash => &[
                Line(&[(5.0, 5.0), (12.0, 12.0), (5.0, 19.0)]),
                Line(&[(12.5, 5.0), (19.5, 12.0), (12.5, 19.0)]),
            ],
            Icon::Menu => &[
                Line(&[(4.0, 6.5), (20.0, 6.5)]),
                Line(&[(4.0, 12.0), (20.0, 12.0)]),
                Line(&[(4.0, 17.5), (20.0, 17.5)]),
            ],
            Icon::LeftClick => &[
                MOUSE,
                BUTTONS,
                Solid(&[(8.0, 8.8), (8.4, 6.6), (10.2, 4.8), (11.4, 4.6), (11.4, 8.8)]),
            ],
            Icon::RightClick => &[
                MOUSE,
                BUTTONS,
                Solid(&[(12.6, 8.8), (12.6, 4.6), (13.8, 4.8), (15.6, 6.6), (16.0, 8.8)]),
            ],
            Icon::Wheel => &[MOUSE, Frame(10.4, 6.0, 3.2, 5.5, 1.6)],
            Icon::None => &[],
            Icon::Hourglass => &[
                Line(&[(6.0, 3.5), (18.0, 3.5)]),
                Line(&[(6.0, 20.5), (18.0, 20.5)]),
                Loop(&[
                    (7.5, 3.5),
                    (16.5, 3.5),
                    (16.5, 7.0),
                    (12.0, 12.0),
                    (16.5, 17.0),
                    (16.5, 20.5),
                    (7.5, 20.5),
                    (7.5, 17.0),
                    (12.0, 12.0),
                    (7.5, 7.0),
                ]),
            ],
        }
    }
}

/// Points on a circle, close enough to look round.
pub fn arc(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    let steps = ((to - from).abs() * radius.max(4.0).sqrt() * 2.5)
        .ceil()
        .max(2.0);
    let angle = |step: usize| from + (to - from) * step as f32 / steps;
    (0..=steps as usize)
        .map(|step| center + radius * egui::Vec2::angled(angle(step)))
        .collect()
}

/// Points around a rectangle, where the last is the first again.
pub fn frame(rect: egui::Rect, radius: f32) -> Vec<Pos2> {
    let inner = rect.shrink(radius);
    let corners = [
        (inner.right_top(), 0.75),
        (inner.right_bottom(), 0.0),
        (inner.left_bottom(), 0.25),
        (inner.left_top(), 0.5),
    ];
    let points = corners.map(|(at, turn)| arc(at, radius, turn * TAU, (turn + 0.25) * TAU));
    let mut points = points.concat();
    points.extend(points.first().copied());
    // Sides without a length have no direction, which the line would need.
    points.dedup_by(|a, b| a.distance(*b) < 0.01);
    points
}

/// The outline of a gear with round valleys.
fn teeth() -> Vec<(f32, f32)> {
    const TEETH: usize = 7;
    let mut points = Vec::new();
    for tooth in 0..=TEETH {
        // Where a tooth begins and ends at its foot and at its top.
        for (radius, part) in [(6.9, -0.29), (9.5, -0.2), (9.5, 0.2), (6.9, 0.29)] {
            let angle = ((tooth as f32 + part) / TEETH as f32 - 0.25) * TAU;
            points.push((12.0 + radius * angle.cos(), 12.0 + radius * angle.sin()));
            if tooth == TEETH {
                break;
            }
        }
    }
    points
}

/// A line with round ends and corners. The color must be opaque, as the pieces overlap.
pub fn line(painter: &Painter, points: &[Pos2], width: f32, color: Color32) {
    let fill =
        |outline: Vec<Pos2>| painter.add(Shape::convex_polygon(outline, color, Stroke::NONE));
    // Long curves have no corners to round, only ends.
    if points.len() > 24 {
        if points.first() == points.last() {
            let around = points[1..].to_vec();
            painter.add(Shape::closed_line(around, Stroke::new(width, color)));
            return;
        }
        painter.line(points.to_vec(), Stroke::new(width, color));
        for end in [points.first(), points.last()].into_iter().flatten() {
            fill(arc(*end, width / 2.0, 0.0, TAU));
        }
        return;
    }
    for pair in points.windows(2) {
        let angle = (pair[1] - pair[0]).angle();
        let half = |at, turn: f32| {
            arc(
                at,
                width / 2.0,
                angle + turn * TAU,
                angle + (turn + 0.5) * TAU,
            )
        };
        fill([half(pair[1], -0.25), half(pair[0], 0.25)].concat());
    }
}

pub fn paint(painter: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let unit = size / 24.0;
    let at = |(x, y): (f32, f32)| center + unit * vec2(x - 12.0, y - 12.0);
    let all = |points: &[(f32, f32)]| points.iter().map(|it| at(*it)).collect::<Vec<_>>();
    let closed = |points: &[(f32, f32)]| {
        let mut points = all(points);
        points.extend(points.first().copied());
        points
    };
    let width = LINE * unit;
    if icon == Icon::Gear {
        line(painter, &all(&teeth()), width, color);
    }
    for part in icon.parts() {
        match *part {
            Line(points) => line(painter, &all(points), width, color),
            Loop(points) => line(painter, &closed(points), width, color),
            Solid(points) => {
                painter.add(Shape::convex_polygon(all(points), color, Stroke::NONE));
                line(painter, &closed(points), width, color);
            }
            Arc(x, y, radius, from, to) => {
                let (from, to) = (from.to_radians(), to.to_radians());
                line(
                    painter,
                    &arc(at((x, y)), radius * unit, from, to),
                    width,
                    color,
                );
            }
            Frame(x, y, w, h, radius) => {
                let rect = egui::Rect::from_min_size(at((x, y)), unit * vec2(w, h));
                line(painter, &frame(rect, radius * unit), width, color);
            }
            Dot(x, y) => line(painter, &[at((x, y)); 2], 2.4 * unit, color),
        }
    }
}

/// Something is wrong here. It has colors of its own, to be seen on any cover.
pub fn warning(painter: &Painter, center: Pos2, size: f32) {
    use super::theme::{AMBER, NIGHT, PAPER};
    let unit = size / 24.0;
    let at = |x: f32, y: f32| center + unit * vec2(x - 12.0, y - 12.0);
    let triangle = [at(12.0, 3.5), at(21.5, 20.0), at(2.5, 20.0)];
    let around = [&triangle[..], &triangle[..1]].concat();
    line(painter, &around, 7.0 * unit, PAPER);
    painter.add(Shape::convex_polygon(triangle.into(), AMBER, Stroke::NONE));
    line(painter, &around, 3.0 * unit, AMBER);
    line(painter, &[at(12.0, 9.0), at(12.0, 13.5)], 2.4 * unit, NIGHT);
    line(painter, &[at(12.0, 17.3); 2], 2.8 * unit, NIGHT);
}

/// The user is asked something about this.
pub fn question(painter: &Painter, center: Pos2) {
    use super::theme::{self, AMBER, NIGHT, PAPER};
    painter.circle_filled(center, 13.0, PAPER);
    painter.circle_filled(center, 11.0, AMBER);
    let middle = egui::Align2::CENTER_CENTER;
    painter.text(center, middle, "?", theme::bold_font(), NIGHT);
}

/// Part of a ring, clockwise from `from`, both in turns.
pub fn ring(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    from: f32,
    part: f32,
    width: f32,
    color: Color32,
) {
    let from = (from - 0.25) * TAU;
    let points = arc(center, radius, from, from + part * TAU);
    line(painter, &points, width, color);
}

/// A dashed outline, in which the dashes come out even.
pub fn dashes(painter: &Painter, rect: egui::Rect, radius: f32, width: f32, color: Color32) {
    let points = frame(rect, radius);
    let length: f32 = points.windows(2).map(|it| it[0].distance(it[1])).sum();
    let step = length / (length / 15.0).round();
    painter.extend(Shape::dashed_line(
        &points,
        Stroke::new(width, color),
        step * 0.55,
        step * 0.45,
    ));
}

/// Where the middle of a tile's mark is.
pub fn mark(cover: egui::Rect) -> Pos2 {
    pos2(cover.right() - 20.0, cover.top() + 20.0)
}
