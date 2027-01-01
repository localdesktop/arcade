//! The games, as covers next to each other.

use egui::{
    containers::scroll_area::{DragScroll, ScrollBarVisibility, ScrollSource},
    emath::easing,
    lerp, pos2, vec2, Align2, Color32, Context, Id, Key, Pos2, Rect, Response, Role, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, Vec2, WidgetInfo,
};

use super::{
    covers::{icon_size, Covers},
    icons::{self, Icon},
    setup::{self, SetupBar},
    sheets::{Page, Sheet},
    theme, widgets, Action, GameCard, GameId, LibraryState, Status, View,
};

const MARGIN: f32 = 28.0;
const GAP: f32 = 22.0;
/// Below each cover, for its name.
pub const NAME: f32 = 28.0;

/// What there is to read, with its page of the website. Google Play wants the first.
const PAGES: [(&str, &str); 2] = [("Privacy", "privacy"), ("Manual", "manual/installing-games")];

/// Seconds in which a cover fills the screen, and its curtain goes up.
const GROW: f32 = 0.36;
const CURTAIN: f32 = 0.3;
/// How long to wait for the caller to say that a game starts.
const PATIENCE: f64 = 1.0;
/// Between the frames of what only turns or pulses.
pub const CALM: f32 = 1.0 / 30.0;

#[derive(Default)]
pub struct Wall {
    covers: Covers,
    setup: SetupBar,
    sheet: Option<Sheet>,
    launch: Option<Launch>,
    /// From before the next frame.
    wishes: Vec<Action>,
}

/// A cover that fills the screen.
struct Launch {
    id: GameId,
    /// When it was tapped.
    since: f64,
    /// How much of the screen it fills.
    part: f32,
    /// How much of it is still there over the game.
    curtain: f32,
    /// The caller said that it starts.
    starts: bool,
}

impl Launch {
    fn new(id: GameId, since: f64) -> Self {
        Self {
            id,
            since,
            part: 0.0,
            curtain: 0.0,
            starts: false,
        }
    }
}

/// Where everything is, from the top of what scrolls.
struct Grid {
    columns: usize,
    side: f32,
    left: f32,
    top: f32,
    height: f32,
    /// How far the free corner at the right is from the end.
    end: Vec2,
}

impl Grid {
    /// `below` is what lies over the end of it.
    fn new(screen: Rect, view: &View, count: usize, below: f32) -> Self {
        let insets = view.insets;
        // The same on both sides, or the camera would move everything out of the middle.
        let aside = insets.left.max(insets.right) / view.scale + MARGIN;
        let (top, bottom) = (
            insets.top / view.scale + MARGIN,
            insets.bottom / view.scale + MARGIN,
        );
        let width = (screen.width() - 2.0 * aside).max(100.0);
        let ideal = (screen.size().min_elem() * 0.42).clamp(110.0, 220.0);
        let columns = ((width + GAP) / (ideal + GAP)).round().max(2.0);
        let end = vec2(aside, insets.bottom / view.scale + below);
        let side = ((width + GAP) / columns - GAP).floor();
        if count == 1 {
            let side = (side * 1.15).round();
            return Self {
                columns: 1,
                side,
                left: screen.center().x - side / 2.0,
                top: top + (screen.height() - top - bottom - side) / 2.0,
                height: screen.height(),
                end,
            };
        }
        let columns = columns as usize;
        let rows = count.div_ceil(columns) as f32;
        let content = rows * (side + NAME) + (rows - 1.0) * GAP;
        let shown = columns.min(count) as f32;
        let free = screen.height() - top - bottom - content;
        Self {
            columns,
            side,
            left: screen.center().x - (shown * (side + GAP) - GAP) / 2.0,
            top: top + (free / 2.0).max(0.0),
            height: (top + content + bottom + below).max(screen.height()),
            end,
        }
    }

    fn cover(&self, index: usize) -> Rect {
        let (row, column) = (index / self.columns, index % self.columns);
        let at = pos2(
            self.left + column as f32 * (self.side + GAP),
            self.top + row as f32 * (self.side + NAME + GAP),
        );
        Rect::from_min_size(at, vec2(self.side, self.side))
    }
}

impl Wall {
    pub fn back(&mut self) -> bool {
        if let Some(launch) = self.launch.as_ref().filter(|it| it.starts) {
            self.wishes.push(Action::Stop(launch.id.clone()));
            return true;
        }
        self.sheet.as_mut().is_some_and(Sheet::back)
    }

    pub fn show(&mut self, ui: &mut Ui, state: &LibraryState, actions: &mut Vec<Action>) {
        actions.append(&mut self.wishes);
        let ctx = ui.ctx().clone();
        let screen = ctx.viewport_rect();
        self.covers.update(&ctx, &state.games);
        self.follow(&ctx, state);

        let below = state.setup.map_or(0.0, |_| setup::HEIGHT);
        let grid = Grid::new(screen, &state.view, state.games.len() + 1, below);
        let is_free = self.launch.is_none() && !self.sheet.as_ref().is_some_and(|it| it.is_open());
        let mut places = Vec::new();
        ui.scope_builder(egui::UiBuilder::new().max_rect(screen), |ui| {
            if !is_free {
                ui.disable();
                // The covers behind a sheet are dimmed by us.
                ui.set_opacity(1.0);
                ui.visuals_mut().disabled_alpha = 1.0;
            }
            ScrollArea::vertical()
                .auto_shrink(false)
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                // Otherwise the first finger would come too late.
                .scroll_source(ScrollSource {
                    drag: DragScroll::Always,
                    ..Default::default()
                })
                .show(ui, |ui| {
                    let (_, content) = ui.allocate_space(vec2(screen.width(), grid.height));
                    let move_by = content.min.to_vec2();
                    for (index, game) in state.games.iter().enumerate() {
                        let cover = grid.cover(index).translate(move_by);
                        places.push(cover);
                        self.tile(ui, cover, game, actions);
                    }
                    let cover = grid.cover(state.games.len()).translate(move_by);
                    if add_tile(ui, cover, state.games.is_empty()).clicked() {
                        actions.push(Action::Add);
                    }
                    let mut corner = content.right_bottom() - grid.end;
                    for (name, page) in PAGES {
                        let link = link(ui, corner, name);
                        if link.clicked() {
                            actions.push(Action::Read(page));
                        }
                        corner.x = link.rect.left() - MARGIN / 2.0;
                    }
                });
        });
        self.setup.show(ui, state);
        self.sheet(ui, state, &places, actions);
        self.launch(ui, state, &places);
    }

    /// A game starts or not, whatever was tapped.
    fn follow(&mut self, ctx: &Context, state: &LibraryState) {
        let now = ctx.input(|it| it.time);
        let status = |id: &GameId| {
            state
                .games
                .iter()
                .find(|it| it.id == *id)
                .map(|it| &it.status)
        };
        if self.launch.is_none() {
            let starting = state.games.iter().find(|it| it.status == Status::Starting);
            self.launch = starting.map(|it| Launch::new(it.id.clone(), now));
        }
        let Some(launch) = &mut self.launch else {
            return;
        };
        let Some(status) = status(&launch.id) else {
            self.launch = None;
            return;
        };
        launch.starts = *status == Status::Starting;
        let waits =
            matches!(status, Status::Ready | Status::Running) && now - launch.since < PATIENCE;
        let step = ctx.input(|it| it.stable_dt).min(0.05) / GROW;
        if launch.starts || waits {
            self.sheet = None;
            launch.part = (launch.part + step).min(1.0);
            ctx.request_repaint_after_secs(CALM);
        } else {
            launch.part -= step;
        }
        if launch.part < 1.0 {
            ctx.request_repaint();
        }
        if launch.part <= 0.0 {
            self.launch = None;
        }
    }

    fn tile(&mut self, ui: &Ui, cover: Rect, game: &GameCard, actions: &mut Vec<Action>) {
        let id = Id::unique(("game", &game.id));
        let response = ui.interact(cover.with_max_y(cover.bottom() + NAME), id, Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &game.name));
        follow_focus(ui, &response);
        let menu = response.has_focus() && ui.input(|it| it.key_pressed(Key::F10));
        let page = match game.status {
            Status::Ready | Status::Running if response.clicked() => {
                let now = ui.input(|it| it.time);
                self.launch = Some(Launch::new(game.id.clone(), now));
                actions.push(Action::Play(game.id.clone()));
                None
            }
            Status::Failed(_) if response.clicked() => Some(Page::Problem),
            Status::Choosing if response.clicked() => Some(Page::Programs),
            Status::Waiting | Status::Working if response.clicked() => Some(Page::Menu),
            Status::Starting => None,
            _ if response.secondary_clicked() || menu => Some(Page::Menu),
            _ => None,
        };
        if let Some(page) = page {
            self.sheet = Some(Sheet::new(game.id.clone(), page));
        }
        if !ui.is_rect_visible(cover.expand2(vec2(10.0, NAME))) {
            return;
        }
        // Its own finger is on it, and it isn't scrolled.
        let held = response.is_pointer_button_down_on() && !response.long_touched();
        let press = ui.ctx().animate_bool_with_time(id.with("held"), held, 0.1);
        let shown = widgets::scaled(cover, 1.0 - 0.035 * press);
        self.cover(ui, shown, game);
        focus_ring(ui, &response, shown);
        // The one that is lifted has its name with it, and one that grows covers it.
        let is_lifted = self.sheet.as_ref().is_some_and(|it| it.id == game.id);
        let grows = self.launch.as_ref().is_some_and(|it| it.id == game.id);
        if !is_lifted && !grows {
            name(ui, cover, &game.name);
        }
    }

    /// A cover and what goes on in it.
    fn cover(&self, ui: &Ui, rect: Rect, game: &GameCard) {
        let painter = ui.painter();
        let (light, dark) = match game.status {
            Status::Waiting => (0.5, 60),
            Status::Working => (0.25, 90),
            _ => (1.0, 0),
        };
        let icon = icon_size(rect.width());
        let corner = theme::COVER_CORNER;
        self.covers
            .paint(painter, rect, corner, &game.id, icon, light);
        painter.rect_filled(rect, corner, Color32::from_black_alpha(dark));
        match &game.status {
            Status::Working => {
                ui.ctx().request_repaint_after_secs(CALM);
                let radius = (rect.width() * 0.19).round();
                let from = (ui.input(|it| it.time) / 1.4).fract() as f32;
                let track = Stroke::new(5.0, Color32::from_white_alpha(45));
                painter.circle_stroke(rect.center(), radius, track);
                icons::ring(painter, rect.center(), radius, from, 0.25, 5.0, theme::LIGHT);
            }
            Status::Waiting => {
                icons::paint(painter, Icon::Hourglass, icons::mark(rect), 20.0, theme::TEXT)
            }
            Status::Choosing => icons::question(painter, icons::mark(rect)),
            Status::Running => {
                painter.circle_filled(icons::mark(rect), 9.0, theme::PAPER);
                painter.circle_filled(icons::mark(rect), 6.0, theme::ACCENT);
            }
            Status::Failed(_) => icons::warning(painter, icons::mark(rect), 22.0),
            Status::Ready | Status::Starting => {}
        }
    }

    fn sheet(
        &mut self,
        ui: &mut Ui,
        state: &LibraryState,
        places: &[Rect],
        actions: &mut Vec<Action>,
    ) {
        let Some(mut sheet) = self.sheet.take() else {
            return;
        };
        let Some(index) = state.games.iter().position(|it| it.id == sheet.id) else {
            return;
        };
        let (game, place) = (&state.games[index], places[index]);
        let id = Id::unique(("game", &game.id));
        if sheet.is_new() {
            // With keys, its first button gets it.
            ui.memory_mut(|it| it.surrender_focus(id));
        }
        let part = sheet.step(ui.ctx());
        if part <= 0.0 && !sheet.is_open() {
            // Keys go on where they were.
            if widgets::uses_keys(ui.ctx()) {
                ui.memory_mut(|it| it.request_focus(id));
            }
            return;
        }
        let screen = ui.ctx().viewport_rect();
        let part = easing::cubic_out(part);
        let dim = Color32::from_black_alpha((150.0 * part) as u8);
        ui.painter().rect_filled(screen, 0.0, dim);
        let behind = ui.interact(screen, Id::unique("behind sheet"), Sense::click_and_drag());
        if behind.clicked() {
            sheet.close();
        }
        let lifted = widgets::scaled(place, 1.0 + 0.06 * part);
        let mut shadow = theme::SHADOW;
        shadow.color = shadow.color.gamma_multiply(part);
        ui.painter()
            .add(shadow.as_shape(lifted, theme::COVER_CORNER));
        self.cover(ui, lifted, game);
        name(
            ui,
            place.translate(vec2(0.0, lifted.bottom() - place.bottom())),
            &game.name,
        );
        sheet.show(ui, game, lifted, &state.view, part, actions);
        self.sheet = Some(sheet);
    }

    fn launch(&mut self, ui: &mut Ui, state: &LibraryState, places: &[Rect]) {
        let Some(launch) = &self.launch else {
            return;
        };
        let Some(index) = state.games.iter().position(|it| it.id == launch.id) else {
            return;
        };
        let screen = ui.ctx().viewport_rect();
        // Nothing below is there for now.
        ui.interact(screen, Id::unique("launch"), Sense::click_and_drag());
        let (part, now) = (launch.part, ui.input(|it| it.time));
        let (game, place) = (&state.games[index], places[index]);
        let moved = easing::cubic_in_out(part);
        let rect = widgets::lerp_rect(place, screen, moved);
        let corner = lerp(theme::COVER_CORNER..=0.0, moved);
        let icon = lerp(icon_size(place.width())..=full_icon(screen), moved);
        self.covers
            .paint(ui.painter(), rect, corner, &game.id, icon, 1.0);
        let shown = ((part - 0.75) / 0.25).clamp(0.0, 1.0);
        pulse(ui, screen, now - launch.since, shown);
    }

    /// The game has the screen now.
    pub fn enter_game(&mut self) {
        self.sheet = None;
        self.wishes.clear();
        if let Some(launch) = &mut self.launch {
            // Without having been there it has nothing to uncover.
            launch.curtain = launch.part;
            // It shrinks from the whole screen when the user comes back.
            launch.part = 1.0;
            launch.since = f64::MIN;
        }
    }

    pub fn has_curtain(&self) -> bool {
        self.launch.as_ref().is_some_and(|it| it.curtain > 0.0)
    }

    /// What filled the screen until now goes away.
    pub fn curtain(&mut self, ui: &Ui) {
        let Some(launch) = self.launch.as_mut().filter(|it| it.curtain > 0.0) else {
            return;
        };
        let screen = ui.ctx().viewport_rect();
        let mut painter = ui.painter().clone();
        painter.set_opacity(launch.curtain);
        self.covers
            .paint(&painter, screen, 0.0, &launch.id, full_icon(screen), 1.0);
        launch.curtain -= ui.input(|it| it.stable_dt).min(0.05) / CURTAIN;
        ui.ctx().request_repaint();
    }
}

fn name(ui: &Ui, cover: Rect, name: &str) {
    let rect = Rect::from_min_size(
        cover.left_bottom() + vec2(0.0, 8.0),
        vec2(cover.width(), NAME),
    );
    let font = theme::name_font();
    widgets::name(ui.painter(), rect, Align2::CENTER_TOP, name, font, theme::TEXT);
}

/// How large the icon is on a cover that fills the screen.
fn full_icon(screen: Rect) -> f32 {
    (screen.size().min_elem() * 0.36).round()
}

/// Around the icon while a game starts: a ring that slowly leaves another.
fn pulse(ui: &Ui, screen: Rect, time: f64, shown: f32) {
    const SECONDS: f64 = 2.4;
    if shown <= 0.0 {
        return;
    }
    let radius = full_icon(screen) * 0.86;
    let part = (time.max(0.0) / SECONDS).fract() as f32;
    let away = easing::cubic_out(part);
    let color = |alpha: f32| theme::LIGHT.gamma_multiply(alpha * shown);
    let still = Stroke::new(3.0, color(0.28));
    ui.painter().circle_stroke(screen.center(), radius, still);
    let moving = Stroke::new(3.0, color(0.55 * (1.0 - part) * (part * 8.0).min(1.0)));
    let radius = radius * lerp(1.0..=1.28, away);
    ui.painter().circle_stroke(screen.center(), radius, moving);
}

/// The last tile, to add a game.
fn add_tile(ui: &Ui, rect: Rect, is_alone: bool) -> Response {
    let response = ui.interact(rect, Id::unique("add"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Add a game"));
    follow_focus(ui, &response);
    let lit = response.hovered() || response.is_pointer_button_down_on();
    let lit = ui.ctx().animate_bool(response.id, lit);
    let color = theme::LINE.lerp_to_gamma(theme::MUTED, 0.45);
    let ground = theme::TEXT.gamma_multiply(0.05 * lit);
    ui.painter().rect_filled(rect, theme::COVER_CORNER, ground);
    icons::dashes(
        ui.painter(),
        rect.shrink(1.0),
        theme::COVER_CORNER,
        2.0,
        color,
    );
    let size = if is_alone { 56.0 } else { 40.0 };
    let color = theme::MUTED.lerp_to_gamma(theme::TEXT, if is_alone { 1.0 } else { lit });
    icons::paint(ui.painter(), Icon::Plus, rect.center(), size, color);
    focus_ring(ui, &response, rect);
    response
}

/// A small word below everything, with its right end at `corner`.
fn link(ui: &Ui, corner: Pos2, text: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.into(), theme::name_font(), Color32::PLACEHOLDER);
    let place = Rect::from_min_max(corner - vec2(galley.size().x, MARGIN), corner);
    // Not over the names above it.
    let touch = place.expand2(vec2(MARGIN / 2.0, 7.0));
    let response = ui.interact(touch, Id::unique(text), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Link, true, text));
    follow_focus(ui, &response);
    let lit = response.hovered() || widgets::shows_focus(&response);
    let color = if lit { theme::TEXT } else { theme::MUTED };
    ui.painter().galley(place.min, galley, color);
    response
}

fn follow_focus(ui: &Ui, response: &Response) {
    if ui.is_enabled() {
        widgets::take_focus(response);
        // egui doesn't count it as gained when the arrow keys moved it.
        let (last, now) = (Id::unique("followed"), Some(response.id));
        if widgets::shows_focus(response) && ui.data(|it| it.get_temp(last)) != now {
            ui.data_mut(|it| it.insert_temp(last, response.id));
            ui.scroll_to_rect(response.rect.expand(GAP), None);
        }
    }
}

fn focus_ring(ui: &Ui, response: &Response, rect: Rect) {
    if widgets::shows_focus(response) {
        let (rect, corner) = (rect.expand(4.0), theme::COVER_CORNER + 4.0);
        let stroke = Stroke::new(3.0, theme::ACCENT);
        ui.painter()
            .rect_stroke(rect, corner, stroke, StrokeKind::Middle);
    }
}
