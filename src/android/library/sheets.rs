//! What a cover that was lifted offers.

use std::sync::Arc;

use egui::{
    containers::scroll_area::{DragScroll, ScrollSource},
    pos2, vec2, Align2, Context, Galley, Id, Rect, ScrollArea, Ui, UiBuilder, Vec2,
};

use super::{
    covers::Cover,
    icons::{self, Icon},
    theme,
    wall::NAME,
    widgets::{self, Look},
    Action, GameCard, GameId, Graphics, Options, Status, Translator, View, Windows,
};

/// Between the cover and its sheet, and around that.
const GAP: f32 = 14.0;
const PADDING: f32 = 12.0;
const BUTTON: f32 = 56.0;
const BETWEEN: f32 = 8.0;
/// Seconds to come and go.
const ANIMATION: f32 = 0.18;
/// Choices in a row of the options, all of them together.
const CHOICES: f32 = 264.0;
const ROW: f32 = 48.0;
/// The line above each, which says when it helps.
const REASON: f32 = 20.0;
/// How wide the text about a problem is, and how much of it shows at once.
const TEXT: Vec2 = vec2(300.0, 150.0);
/// A program to choose, and the question above them.
const PROGRAM: Vec2 = vec2(300.0, 56.0);
const QUESTION: f32 = 36.0;
/// Characters of it. A whole log would take too long to lay out.
const LONGEST: usize = 4000;

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Menu,
    /// Whether to really remove it.
    Remove,
    Options,
    Problem,
    /// Which one is the game.
    Programs,
}

pub struct Sheet {
    pub id: GameId,
    page: Page,
    open: bool,
    part: f32,
    /// Of the programs, once they are shown.
    covers: Vec<Cover>,
}

impl Sheet {
    pub fn new(id: GameId, page: Page) -> Self {
        Self {
            id,
            page,
            open: true,
            part: 0.0,
            covers: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_new(&self) -> bool {
        self.open && self.part == 0.0
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn back(&mut self) -> bool {
        let was_open = self.open;
        match self.page {
            Page::Remove => self.page = Page::Menu,
            _ => self.open = false,
        }
        was_open
    }

    /// How much of it is there.
    pub fn step(&mut self, ctx: &Context) -> f32 {
        let step = ctx.input(|it| it.stable_dt).min(0.05) / ANIMATION;
        let step = if self.open { step } else { -step };
        self.part = (self.part + step).clamp(0.0, 1.0);
        if self.part < 1.0 {
            ctx.request_repaint();
        }
        self.part
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        game: &GameCard,
        cover: Rect,
        view: &View,
        part: f32,
        actions: &mut Vec<Action>,
    ) {
        let insets = view.insets;
        let mut room = ui.ctx().viewport_rect();
        room.min += vec2(insets.left, insets.top) / view.scale;
        room.max -= vec2(insets.right, insets.bottom) / view.scale;
        let room = room.shrink(12.0);
        // It doesn't take taps on its way out.
        let builder = UiBuilder::new().id_salt("sheet").max_rect(room);
        ui.scope_builder(builder, |ui| {
            if !self.open {
                ui.disable();
                ui.visuals_mut().disabled_alpha = 1.0;
            }
            ui.set_opacity(part);
            let came = 1.0 - part;
            match self.page {
                Page::Menu | Page::Remove => self.menu(ui, game, cover, room, came, actions),
                Page::Options => self.options(ui, game, cover, room, came, actions),
                Page::Problem => self.problem(ui, game, cover, room, came, actions),
                Page::Programs => self.programs(ui, game, cover, room, came, actions),
            }
        });
    }

    /// Round buttons in a row.
    fn menu(
        &mut self,
        ui: &mut Ui,
        game: &GameCard,
        cover: Rect,
        room: Rect,
        came: f32,
        actions: &mut Vec<Action>,
    ) {
        let play = (Icon::Play, "Play", Look::Primary);
        let stop = (Icon::Stop, "Stop", Look::Plain);
        let bin = (Icon::Trash, "Remove", Look::Plain);
        let gear = (Icon::Gear, "Compatibility", Look::Plain);
        let folder = (Icon::Folder, "Choose the program", Look::Plain);
        let retry = (Icon::Retry, "Try again", Look::Primary);
        let mut buttons = match (self.page, &game.status) {
            (Page::Remove, _) => vec![
                (Icon::Back, "Keep it", Look::Plain),
                (Icon::Trash, "Remove for good", Look::Danger),
            ],
            // A second tap on the bin must not hit the one that removes for good.
            (_, Status::Waiting | Status::Working) => vec![bin],
            (_, Status::Choosing) => vec![folder, bin],
            (_, Status::Running | Status::Starting) => vec![play, stop, gear, folder, bin],
            (_, Status::Failed(_)) => vec![retry, gear, folder, bin],
            (_, Status::Ready) => vec![play, gear, folder, bin],
        };
        if game.entries.len() < 2 {
            buttons.retain(|it| it.0 != Icon::Folder);
        }
        let count = buttons.len() as f32;
        let size = vec2(
            count * (BUTTON + BETWEEN) - BETWEEN + 2.0 * PADDING,
            BUTTON + 2.0 * PADDING,
        );
        let sheet = below(cover, size, room, came);
        // What is next to a button is still the sheet.
        ui.interact(sheet, Id::unique("sheet"), egui::Sense::click());
        widgets::sheet(ui.painter(), sheet, sheet.height() / 2.0);
        let first = sheet.min + vec2(PADDING, PADDING);
        for (index, (icon, name, look)) in buttons.into_iter().enumerate() {
            let at = first + vec2(index as f32 * (BUTTON + BETWEEN), 0.0);
            let rect = Rect::from_min_size(at, vec2(BUTTON, BUTTON));
            let response = widgets::icon_button(ui, index, rect, icon, name, look);
            if !response.clicked() {
                continue;
            }
            let id = game.id.clone();
            match icon {
                Icon::Gear => self.page = Page::Options,
                Icon::Back => self.page = Page::Menu,
                Icon::Folder => self.page = Page::Programs,
                Icon::Trash if self.page == Page::Menu => self.page = Page::Remove,
                _ => {
                    self.open = false;
                    actions.push(match icon {
                        Icon::Play => Action::Play(id),
                        Icon::Stop => Action::Stop(id),
                        Icon::Retry => Action::Retry(id),
                        _ => Action::Remove(id),
                    });
                }
            }
        }
    }

    fn options(
        &mut self,
        ui: &mut Ui,
        game: &GameCard,
        cover: Rect,
        room: Rect,
        came: f32,
        actions: &mut Vec<Action>,
    ) {
        const TRANSLATORS: [Translator; 2] = [Translator::Box64, Translator::Fex];
        const GRAPHICS: [Graphics; 2] = [Graphics::Full, Graphics::Flat];
        const WINDOWS: [Windows; 4] = [Windows::Xp, Windows::Seven, Windows::Ten, Windows::Eleven];
        const SYMBOL: f32 = 52.0;

        let mut options: Options = game.options;
        let size = vec2(
            SYMBOL + CHOICES + PADDING,
            3.0 * (REASON + ROW) + 2.0 * 6.0 + 2.0 * PADDING,
        );
        let sheet = beside(cover, size, room, came);
        ui.interact(sheet, Id::unique("sheet"), egui::Sense::click());
        widgets::sheet(ui.painter(), sheet, theme::CORNER);
        let mut top = sheet.top() + PADDING;
        let mut row =
            |ui: &Ui, symbol: Icon, reason: &str, all: &[(Option<Icon>, &str)], chosen: usize| {
                let rect = Rect::from_min_size(
                    pos2(sheet.left() + SYMBOL, top + REASON),
                    vec2(CHOICES, ROW),
                );
                top = rect.bottom() + 6.0;
                let at = pos2(sheet.left() + SYMBOL / 2.0 + 2.0, rect.center().y);
                icons::paint(ui.painter(), symbol, at, 24.0, theme::MUTED);
                let above = Rect::from_min_size(rect.min - vec2(0.0, REASON), vec2(CHOICES, REASON));
                let (left, font) = (Align2::LEFT_CENTER, theme::name_font());
                widgets::name(ui.painter(), above, left, reason, font, theme::MUTED);
                widgets::segments(ui, rect, reason, all, chosen)
            };
        let place = |found: Option<usize>| found.unwrap_or(0);

        let chosen = place(TRANSLATORS.iter().position(|it| *it == options.translator));
        let names = [(None, "Box64"), (None, "FEX")];
        if let Some(it) = row(ui, Icon::Translate, "It crashes? Try the other one", &names, chosen) {
            options.translator = TRANSLATORS[it];
        }
        let chosen = place(GRAPHICS.iter().position(|it| *it == options.graphics));
        let names = [(None, "3D"), (None, "2D")];
        if let Some(it) = row(ui, Icon::Picture, "The picture is wrong? Try the other one", &names, chosen) {
            options.graphics = GRAPHICS[it];
        }
        let chosen = place(WINDOWS.iter().position(|it| *it == options.windows));
        let names = [(None, "XP"), (None, "7"), (None, "10"), (None, "11")];
        if let Some(it) = row(ui, Icon::Windows, "It asks for another Windows?", &names, chosen) {
            options.windows = WINDOWS[it];
        }
        if options != game.options {
            actions.push(Action::SetOptions(game.id.clone(), options));
        }
    }

    fn problem(
        &mut self,
        ui: &mut Ui,
        game: &GameCard,
        cover: Rect,
        room: Rect,
        came: f32,
        actions: &mut Vec<Action>,
    ) {
        let Status::Failed(text) = &game.status else {
            self.open = false;
            return;
        };
        let text = text.chars().take(LONGEST).collect();
        let text = ui
            .painter()
            .layout(text, theme::font(), theme::TEXT, TEXT.x);
        let height = text.size().y.min(TEXT.y);
        let inner = 18.0;
        let size = vec2(TEXT.x + 2.0 * inner, height + BUTTON + 16.0 + 2.0 * inner);
        let sheet = beside(cover, size, room, came);
        ui.interact(sheet, Id::unique("sheet"), egui::Sense::click());
        widgets::sheet(ui.painter(), sheet, theme::CORNER);
        let place = Rect::from_min_size(sheet.min + vec2(inner, inner), vec2(TEXT.x, height));
        message(ui, place, text);
        let buttons = [
            (Icon::Retry, "Try again", Look::Primary),
            (Icon::Gear, "Compatibility", Look::Plain),
        ];
        for (index, (icon, name, look)) in buttons.into_iter().enumerate() {
            let at = pos2(sheet.left() + inner, sheet.bottom() - inner - BUTTON);
            let at = at + vec2(index as f32 * (BUTTON + BETWEEN), 0.0);
            let rect = Rect::from_min_size(at, vec2(BUTTON, BUTTON));
            let response = widgets::icon_button(ui, index, rect, icon, name, look);
            if response.clicked() && icon == Icon::Gear {
                self.page = Page::Options;
            } else if response.clicked() {
                self.open = false;
                actions.push(Action::Retry(game.id.clone()));
            }
        }
    }

    fn programs(
        &mut self,
        ui: &mut Ui,
        game: &GameCard,
        cover: Rect,
        room: Rect,
        came: f32,
        actions: &mut Vec<Action>,
    ) {
        if self.covers.len() != game.entries.len() {
            let covers = game.entries.iter();
            self.covers = covers.map(|it| Cover::new(ui.ctx(), &it.name, &it.icon)).collect();
        }
        let around = 2.0 * PADDING + QUESTION;
        let height = PROGRAM.y * game.entries.len() as f32;
        let size = vec2(
            PROGRAM.x + 2.0 * PADDING,
            (height + around).min(room.height()),
        );
        let sheet = beside(cover, size, room, came);
        ui.interact(sheet, Id::unique("sheet"), egui::Sense::click());
        widgets::sheet(ui.painter(), sheet, theme::CORNER);
        let inner = sheet.shrink(PADDING);
        let question = Rect::from_min_size(inner.min + vec2(8.0, 6.0), vec2(inner.width(), 0.0));
        let (font, text) = (theme::bold_font(), "Which one starts the game?");
        let left = Align2::LEFT_TOP;
        widgets::name(ui.painter(), question, left, text, font, theme::TEXT);
        let list = inner.with_min_y(inner.top() + QUESTION);
        let mut rows = ui.new_child(UiBuilder::new().max_rect(list));
        rows.spacing_mut().item_spacing = Vec2::ZERO;
        let area = ScrollArea::vertical().auto_shrink(false);
        let source = ScrollSource {
            drag: DragScroll::Always,
            ..Default::default()
        };
        area.scroll_source(source).show(&mut rows, |ui| {
            for (index, entry) in game.entries.iter().enumerate() {
                let is_chosen = game.chosen == Some(index);
                let response = widgets::row(ui, index, PROGRAM, &entry.name, is_chosen);
                let icon = Rect::from_min_size(response.rect.min + vec2(8.0, 8.0), vec2(40.0, 40.0));
                self.covers[index].paint_small(ui.painter(), icon);
                let text = response.rect.with_min_x(icon.right() + 12.0).shrink2(vec2(8.0, 9.0));
                let (name, file) = (theme::font(), theme::name_font());
                widgets::name(ui.painter(), text, left, &entry.name, name, theme::TEXT);
                let below = Align2::LEFT_BOTTOM;
                widgets::name(ui.painter(), text, below, &entry.file, file, theme::MUTED);
                if response.clicked() {
                    self.open = false;
                    actions.push(Action::Choose(game.id.clone(), index));
                }
            }
        });
    }
}

fn message(ui: &mut Ui, place: Rect, text: Arc<Galley>) {
    ui.scope_builder(UiBuilder::new().max_rect(place), |ui| {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let (_, rect) = ui.allocate_space(text.size());
            ui.painter().galley(rect.min, text, theme::TEXT);
        });
    });
}

/// A place for a sheet under a cover and its name, or above it.
fn below(cover: Rect, size: Vec2, room: Rect, came: f32) -> Rect {
    let bottom = cover.bottom() + NAME + GAP / 2.0;
    let fits = bottom + size.y <= room.bottom();
    let (top, from) = match fits {
        true => (bottom, -8.0),
        false => (cover.top() - GAP - size.y, 8.0),
    };
    let at = pos2(cover.center().x - size.x / 2.0, top);
    inside(Rect::from_min_size(at, size), room).translate(vec2(0.0, from * came))
}

/// The same next to it, where there is more room.
fn beside(cover: Rect, size: Vec2, room: Rect, came: f32) -> Rect {
    let is_right = room.right() - cover.right() >= cover.left() - room.left();
    let (left, from) = match is_right {
        true => (cover.right() + GAP, -8.0),
        false => (cover.left() - GAP - size.x, 8.0),
    };
    let at = pos2(left, cover.center().y - size.y / 2.0);
    inside(Rect::from_min_size(at, size), room).translate(vec2(from * came, 0.0))
}

fn inside(rect: Rect, room: Rect) -> Rect {
    let end = (room.max - rect.size()).max(room.min);
    Rect::from_min_size(rect.min.clamp(room.min, end), rect.size())
}
