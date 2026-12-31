mod compositor;
mod controllers;
mod games;
mod keys;
mod library;
mod linux;
mod monitor;
mod screen;
mod sound;
mod system;
mod trackpad;

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use android_activity::{
    input::{Axis, InputEvent, KeyAction, Keycode, MotionAction, MotionEvent, Source},
    AndroidApp, InputStatus, MainEvent, PollEvent, WindowManagerFlags,
};
use anyhow::{Context, Result};
use compositor::{Compositor, Phase};
use egui_glow::glow::{self, HasContext};
use games::{Game, Games, Play, Work};
use library::{Action, GameCard, GameState, Insets, LibraryState, Picture, PointerMode, Status, TouchPhase, Ui, View};
use linux::Linux;
use screen::{Screen, Target};
use sound::Sound;
use trackpad::Trackpad;

use crate::core::{pad, pe};

/// Between two pictures of a game while the screen doesn't set the pace.
const FRAME: Duration = Duration::from_millis(16);
/// Without news, only as often as this. Threads that install change the games.
const IDLE: Duration = Duration::from_millis(250);

/// The shortest that something is held, as games look only once in each of their pictures.
const TAP: Duration = Duration::from_millis(80);
const PRIVACY: &str = "https://localdesktop.github.io/arcade/privacy/";

/// The end of what was held shorter than that.
enum Release {
    Finger(i32, f32, f32),
    Key(u32),
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_tag("localarcade")
            .with_max_level(log::LevelFilter::Info),
    );
    std::panic::set_hook(Box::new(|it| log::error!("{it}")));
    // A panic ends the game as well.
    let run = std::panic::AssertUnwindSafe(|| App::new(app).and_then(|mut it| it.run()));
    if let Ok(Err(error)) = std::panic::catch_unwind(run) {
        log::error!("{error:?}");
    }
    // Android would keep the process, and what is left in it, for the next start. Other threads
    // still run, so nothing of theirs is taken down before.
    unsafe { libc::_exit(0) };
}

struct App {
    app: AndroidApp,
    games: Games,
    // Before the screen, as they need its context until the end.
    ui: Ui,
    compositor: Compositor,
    screen: Screen,
    sound: Option<Sound>,
    playing: Option<Play>,
    /// Whether the game is what the screen shows.
    is_in_game: bool,
    /// Whether the game that plays had a picture yet.
    was_shown: bool,
    /// Whether windows of a game that was stopped are still there.
    is_closing: bool,
    /// Why games don't play, until they are started again.
    problems: HashMap<u64, String>,
    /// Of the programs of games.
    icons: HashMap<(u64, String), Option<Arc<Picture>>>,
    state: GameState,
    trackpad: Trackpad,
    /// Android gives us the way of the mouse, and shows no pointer.
    has_capture: bool,
    is_paused: bool,
    /// What the game thinks is held.
    buttons: u32,
    keys: Vec<(u32, Instant)>,
    /// What the buttons on the screen and the controllers hold.
    held: BTreeSet<u32>,
    /// Since when they aim.
    aimed: Option<Instant>,
    repeats: bool,
    fingers: Vec<i32>,
    /// When the first of them came.
    touched: Instant,
    /// What ends then.
    releases: Vec<(Instant, Release)>,
    /// Pictures of the game since then.
    pictures: (u32, Instant),
    changed: bool,
    started: Instant,
    last_frame: Instant,
    due: Instant,
    quit: bool,
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(play) = &self.playing {
            play.stop();
        }
    }
}

impl App {
    fn new(app: AndroidApp) -> Result<Self> {
        let files = app.internal_data_path().context("no folder for files")?;
        let linux = Linux { files, libraries: system::library_folder(&app)?.into() };
        let run = linux.root().join(linux::RUN);
        fs::create_dir_all(&run)?;
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700))?;
        let screen = Screen::new()?;
        let sound = Sound::start(&run.join("pulse"));
        let view = View { size: [1, 1], insets: Insets::default(), scale: 1.0 };
        controllers::start(&linux);
        monitor::start(&app);
        system::watch(&app)?;
        app.set_window_flags(WindowManagerFlags::KEEP_SCREEN_ON, WindowManagerFlags::empty());
        Ok(Self {
            ui: Ui::new(screen.gl().clone())?,
            compositor: Compositor::new(&run.join("wayland-0"), screen.gl().clone())?,
            screen,
            // Games play without it as well.
            sound: sound.inspect_err(|error| log::error!("no sound: {error:?}")).ok(),
            games: Games::new(linux, app.asset_manager()),
            app,
            playing: None,
            is_in_game: false,
            was_shown: false,
            is_closing: false,
            problems: HashMap::new(),
            icons: HashMap::new(),
            state: GameState { view, keyboard: false, pointer: PointerMode::Touch, sound: true, fill: false, has_monitor: false, has_controller: false },
            trackpad: Trackpad::default(),
            has_capture: false,
            is_paused: false,
            buttons: 0,
            keys: Vec::new(),
            held: BTreeSet::new(),
            aimed: None,
            repeats: false,
            fingers: Vec::new(),
            touched: Instant::now(),
            releases: Vec::new(),
            pictures: (0, Instant::now()),
            changed: true,
            started: Instant::now(),
            last_frame: Instant::now(),
            due: Instant::now(),
            quit: false,
        })
    }

    fn run(&mut self) -> Result<()> {
        let app = self.app.clone();
        while !self.quit {
            self.compositor.wake_looper();
            app.poll_events(Some(self.sleep()), |event| {
                if let PollEvent::Main(event) = event {
                    self.main_event(event);
                }
            });
            if let Ok(mut events) = app.input_events_iter() {
                while events.next(|event| self.input(event)) {}
            }
            self.follow_monitor();
            self.release(Instant::now());
            self.hold();
            self.compositor.dispatch();
            self.follow_game();
            self.capture();
            self.pause();
            controllers::set_heard(self.hears());
            if self.screen.size(Target::Phone) != (0, 0) {
                self.draw();
            }
            // Those that don't draw have to go on as well.
            if self.compositor.awaits_frame() && self.last_frame.elapsed() >= FRAME {
                self.frame_done();
            }
        }
        Ok(())
    }

    fn sleep(&self) -> Duration {
        let mut wait = IDLE;
        // Without a window, what is due stays due.
        if self.screen.size(Target::Phone) != (0, 0) {
            if self.changed || self.is_in_game && self.compositor.needs_redraw() {
                return Duration::ZERO;
            }
            wait = wait.min(self.due.saturating_duration_since(Instant::now()));
            if self.is_in_game {
                wait = wait.min(self.compositor.redraw_in().unwrap_or(IDLE));
            }
        }
        if let Some(due) = self.releases.iter().map(|it| it.0).min() {
            wait = wait.min(due.saturating_duration_since(Instant::now()));
        }
        if self.compositor.awaits_frame() {
            wait = wait.min(FRAME.saturating_sub(self.last_frame.elapsed()));
        }
        if self.repeats || self.aimed.is_some() {
            wait = wait.min(FRAME);
        }
        wait
    }

    fn frame_done(&mut self) {
        self.last_frame = Instant::now();
        self.compositor.frame_done(self.started.elapsed().as_millis() as u32);
    }

    fn main_event(&mut self, event: MainEvent) {
        match event {
            MainEvent::InitWindow { .. } | MainEvent::WindowResized { .. } => {
                if let Some(window) = self.app.native_window() {
                    if let Err(error) = self.screen.attach(Target::Phone, &window) {
                        log::error!("{error:?}");
                    }
                }
                self.measure();
            }
            MainEvent::TerminateWindow { .. } => self.screen.detach(Target::Phone),
            MainEvent::Start => {
                if let Some(sound) = &self.sound {
                    sound.resume();
                }
            }
            MainEvent::Stop => {
                if let Some(sound) = &self.sound {
                    sound.pause();
                }
            }
            MainEvent::Resume { .. } => {
                let picked = system::picked(&self.games.linux.files);
                if !picked.is_empty() {
                    self.leave();
                    self.add(picked);
                }
            }
            MainEvent::GainedFocus
            | MainEvent::ConfigChanged { .. }
            | MainEvent::ContentRectChanged { .. }
            | MainEvent::InsetsChanged { .. } => self.measure(),
            MainEvent::LostFocus => self.let_go(),
            MainEvent::Destroy => self.quit = true,
            _ => return,
        }
        self.changed = true;
    }

    fn measure(&mut self) {
        let (width, height) = self.screen.size(Target::Phone);
        if (width, height) == (0, 0) {
            return;
        }
        let ([left, top, right, bottom], has_keyboard) = system::insets(&self.app).unwrap_or_default();
        let scale = self.app.config().density().unwrap_or(420) as f32 / 160.0;
        let insets = Insets { left, top, right, bottom };
        // The user can hide it as well.
        self.state.keyboard &= has_keyboard;
        self.state.view = View { size: [width, height], insets, scale };
        let (width, height) = self.game_size();
        self.compositor.set_screen(width, height);
        self.changed = true;
    }

    /// Of the screen that the game is on.
    fn game_size(&self) -> (u32, u32) {
        self.screen.size(if self.state.has_monitor { Target::Monitor } else { Target::Phone })
    }

    fn follow_monitor(&mut self) {
        let Some(window) = monitor::take_change() else { return };
        self.let_go();
        let result = match window {
            Some(window) => self.screen.attach(Target::Monitor, &window),
            None => {
                self.screen.detach(Target::Monitor);
                Ok(())
            }
        };
        if let Err(error) = result {
            log::error!("{error:?}");
        }
        self.state.has_monitor = self.screen.size(Target::Monitor) != (0, 0);
        self.clear_monitor();
        self.measure();
    }

    /// The phone alone shows what isn't a game.
    fn clear_monitor(&self) {
        if self.state.has_monitor {
            self.screen.choose(Target::Monitor);
            let gl = self.screen.gl();
            unsafe {
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            self.screen.swap(Target::Monitor);
        }
    }

    /// Each file is a game, except for the parts that an installer reads next to it.
    fn add(&self, addresses: Vec<String>) {
        let (app, games) = (self.app.clone(), self.games.clone());
        // Other apps, which may be slow, answer for their files.
        std::thread::spawn(move || {
            let files = addresses.into_iter().map(|address| {
                let (app, name) = (app.clone(), system::file_name(&app, &address));
                (name, move || system::open(&app, &address))
            });
            let (mut parts, mut whole): (Vec<_>, Vec<_>) = files.partition(|it| it.0.to_lowercase().ends_with(".bin"));
            if whole.is_empty() {
                whole = std::mem::take(&mut parts);
            }
            for file in whole {
                let (games, files) = (games.clone(), std::iter::once(file).chain(parts.drain(..)).collect());
                std::thread::spawn(move || games.add(files));
            }
        });
    }

    /// What the programs did since the last time.
    fn follow_game(&mut self) {
        if let Some(play) = &self.playing {
            if let Some(result) = play.result.get() {
                if let Err(problem) = result {
                    self.problems.insert(play.id, problem.clone());
                }
                self.playing = None;
                self.leave();
                self.was_shown = false;
            }
        }
        // An installer that asks something has nobody who started it.
        let has_program = self.playing.is_some() || self.is_asking();
        self.is_closing &= self.compositor.windows() > 0;
        // Wine says that it is updated, while the cover does.
        let is_ready = !self.is_closing && self.games.setup().is_none();
        let has_picture = self.compositor.windows() > 0 && is_ready;
        if has_picture && has_program && !self.was_shown {
            self.was_shown = true;
            self.is_in_game = true;
            self.changed = true;
        } else if self.was_shown && !has_program {
            self.was_shown = false;
            self.leave();
        }
    }

    fn is_asking(&self) -> bool {
        self.games.list().iter().any(|it| it.work == Work::Asking)
    }

    /// The game doesn't get to know how what is held now ends.
    fn let_go(&mut self) {
        controllers::let_go();
        self.ui.let_go();
        self.hold();
        self.release_all();
        for (key, _) in std::mem::take(&mut self.keys) {
            tell(&mut self.compositor, key, false);
        }
        for id in std::mem::take(&mut self.fingers) {
            self.compositor.touch(id, Phase::Cancel, 0.0, 0.0);
        }
        self.trackpad.let_go(&mut self.compositor);
        for button in 0..3 {
            if self.buttons >> button & 1 != 0 {
                self.compositor.button(0x110 + button, false);
            }
        }
        self.buttons = 0;
    }

    /// Ends what is due at a time.
    fn release(&mut self, time: Instant) {
        for (_, what) in self.releases.extract_if(.., |it| it.0 <= time) {
            match what {
                Release::Finger(id, x, y) => self.compositor.touch(id, Phase::Up, x, y),
                Release::Key(key) => tell(&mut self.compositor, key, false),
            }
        }
    }

    /// What comes next must not look as if it was held together with what ended.
    fn release_all(&mut self) {
        self.release(Instant::now() + TAP);
    }

    fn press_key(&mut self, code: u32) {
        if !self.keys.iter().any(|it| it.0 == code) {
            self.release_all();
            self.keys.push((code, Instant::now()));
            tell(&mut self.compositor, code, true);
        }
    }

    /// Whether it was pressed.
    fn release_key(&mut self, code: u32) -> bool {
        let Some(at) = self.keys.iter().position(|it| it.0 == code) else { return false };
        let (_, pressed) = self.keys.remove(at);
        self.releases.push((pressed + TAP, Release::Key(code)));
        true
    }

    /// Follows the buttons on the screen and the controllers.
    fn hold(&mut self) {
        let is_captured = self.compositor.wants_capture();
        let time = self.started.elapsed().as_millis() as u64;
        let mut held = match self.is_in_game {
            true => self.ui.held(time, is_captured),
            false => Default::default(),
        };
        held.join(&controllers::held());
        self.repeats = held.repeats;
        self.aim(&held);
        for code in self.held.difference(&held.keys).copied().collect::<Vec<_>>() {
            self.release_key(code);
        }
        for code in held.keys.difference(&self.held).copied().collect::<Vec<_>>() {
            self.press_key(code);
        }
        self.held = held.keys;
        if self.ui.take_press() {
            if let Err(error) = system::tick(&self.app) {
                log::error!("{error:?}");
            }
        }
    }

    /// Moves the mouse around the middle of the game, or like a real one where the game captured it.
    fn aim(&mut self, held: &pad::Held) {
        let Some((x, y)) = held.aim.or(held.mouse) else {
            self.aimed = None;
            return;
        };
        let (width, height) = self.game_size();
        let (width, height) = (width as f32, height as f32);
        let time = self.aimed.replace(Instant::now()).map_or(0.0, |it| it.elapsed().as_secs_f32());
        if held.aim.is_none() {
            // Slow near the middle, to be exact.
            let speed = height * 1.2 * x.hypot(y) * time;
            self.compositor.move_by(x * speed, y * speed);
        } else {
            let far = height.min(width) * 0.35;
            self.compositor.mouse(width / 2.0 + x * far, height / 2.0 + y * far);
        }
    }

    fn leave(&mut self) {
        self.let_go();
        if std::mem::take(&mut self.is_in_game) {
            self.clear_monitor();
        }
        self.changed = true;
        self.show_keyboard(false);
    }

    /// Whether the game gets the keys, the mouse and the controllers.
    fn hears(&self) -> bool {
        self.is_in_game && !self.ui.is_open()
    }

    /// The game waits while the user changes its buttons.
    fn pause(&mut self) {
        let wanted = self.is_in_game && self.ui.is_editing();
        if std::mem::replace(&mut self.is_paused, wanted) != wanted {
            if let Some(play) = &self.playing {
                play.pause(wanted);
            }
            if wanted {
                self.show_keyboard(false);
            }
        }
    }

    fn capture(&mut self) {
        // Where a mouse is on the phone says nothing about the game on a monitor.
        let wanted = self.hears() && (self.compositor.wants_capture() || self.state.has_monitor);
        if std::mem::replace(&mut self.has_capture, wanted) != wanted {
            if let Err(error) = system::capture(&self.app, wanted) {
                log::error!("{error:?}");
            }
        }
    }

    /// Closes what is open, or opens the bar. Returns whether there was one to open or close.
    fn back(&mut self) -> bool {
        if self.ui.back() {
            return true;
        }
        if self.is_in_game {
            self.ui.show_bar();
        }
        self.is_in_game
    }

    fn show_keyboard(&mut self, show: bool) {
        if self.state.keyboard != show {
            self.state.keyboard = show;
            if let Err(error) = system::show_keyboard(&self.app, show) {
                log::error!("{error:?}");
            }
        }
    }

    fn draw(&mut self) {
        let is_due = self.changed || Instant::now() >= self.due;
        let game_drew = self.is_in_game && self.compositor.needs_redraw();
        if !is_due && !game_drew {
            return;
        }
        self.changed = false;
        if cfg!(debug_assertions) && self.is_in_game {
            self.pictures.0 += game_drew as u32;
            let time = self.pictures.1.elapsed();
            if time > Duration::from_secs(5) {
                log::info!("{:.1} pictures per second", self.pictures.0 as f32 / time.as_secs_f32());
                self.pictures = (0, Instant::now());
            }
        }
        if self.is_in_game && self.state.has_monitor {
            self.screen.choose(Target::Monitor);
            self.compositor.draw();
            self.screen.swap(Target::Monitor);
            if !is_due {
                self.frame_done();
                return;
            }
        }
        self.screen.choose(Target::Phone);
        let actions = if self.is_in_game {
            if !self.state.has_monitor {
                self.compositor.draw();
            }
            if self.state.keyboard && self.ui.is_open() {
                // Hidden by the user, maybe, without a word to us.
                self.state.keyboard = system::insets(&self.app).is_ok_and(|it| it.1);
            }
            self.state.has_controller = controllers::is_connected();
            self.ui.game_bar(&self.state)
        } else {
            let games = self.cards();
            let setup = *self.games.setup();
            self.ui.library(&LibraryState { view: self.state.view, games, setup })
        };
        self.screen.swap(Target::Phone);
        self.frame_done();
        self.due = Instant::now() + self.ui.repaint_after().unwrap_or(IDLE);
        for action in actions {
            self.act(action);
            self.changed = true;
        }
    }

    fn cards(&mut self) -> Vec<GameCard> {
        let list = self.games.list().clone();
        list.into_iter().map(|game| self.card(game)).collect()
    }

    fn card(&mut self, game: Game) -> GameCard {
        let is_playing = self.playing.as_ref().is_some_and(|it| it.id == game.id);
        let status = match game.work {
            Work::Waiting => Status::Waiting,
            Work::Asking if self.was_shown => Status::Running,
            Work::Working | Work::Asking => Status::Working,
            Work::Choosing => Status::Choosing,
            Work::Failed(problem) => Status::Failed(problem),
            Work::Done if is_playing && self.was_shown => Status::Running,
            Work::Done if is_playing => Status::Starting,
            Work::Done => match self.problems.get(&game.id) {
                Some(problem) => Status::Failed(problem.clone()),
                None => Status::Ready,
            },
        };
        let linux = &self.games.linux;
        let mut icon = |program: &str| {
            let icon = self.icons.entry((game.id, program.into()));
            icon.or_insert_with(|| picture(&linux.host_path(program)?)).clone()
        };
        let is_chosen = |it: &games::Entry| it.program == game.program && it.arguments == game.arguments;
        GameCard {
            id: game.id.to_string().into(),
            name: game.name,
            // Until it is there, it has none.
            icon: icon(if game.source.is_empty() { &game.program } else { "" }),
            status,
            options: options(&game.options),
            chosen: game.entries.iter().position(is_chosen),
            entries: game.entries.iter().map(|it| library::Entry {
                name: it.name.clone(),
                file: it.program.rsplit('\\').next().unwrap_or_default().into(),
                icon: icon(&it.program),
            }).collect(),
        }
    }

    fn act(&mut self, action: Action) {
        let number = |id: &library::GameId| id.parse::<u64>().unwrap_or(0);
        match action {
            Action::Play(id) => self.play(number(&id)),
            Action::Stop(id) => self.stop(number(&id)),
            Action::Add => {
                if let Err(error) = system::pick(&self.app) {
                    log::error!("{error:?}");
                }
            }
            Action::Privacy => {
                if let Err(error) = system::browse(&self.app, PRIVACY) {
                    log::error!("{error:?}");
                }
            }
            Action::Remove(id) => {
                self.stop(number(&id));
                self.problems.remove(&number(&id));
                self.games.remove(number(&id));
            }
            Action::Retry(id) => {
                let id = number(&id);
                match self.problems.contains_key(&id) {
                    true => self.play(id),
                    false => self.games.retry(id),
                }
            }
            Action::SetOptions(id, chosen) => {
                self.games.change(number(&id), |it| it.options = saved_options(&chosen))
            }
            Action::Choose(id, entry) => {
                self.problems.remove(&number(&id));
                self.games.choose(number(&id), entry);
            }
            Action::Keyboard(_) => {
                self.show_keyboard(!self.state.keyboard);
            }
            Action::Pointer(mode) => {
                self.let_go();
                self.state.pointer = mode;
            }
            Action::Sound(on) => {
                self.state.sound = on;
                if let Some(sound) = &self.sound {
                    sound.set_muted(!on);
                }
            }
            Action::Fill(fill) => {
                self.state.fill = fill;
                self.compositor.set_fill(fill);
            }
            Action::Inputs(inputs) => {
                self.let_go();
                if let Some(id) = self.playing.as_ref().map(|it| it.id) {
                    self.games.change(id, |it| it.inputs = inputs);
                }
            }
            Action::Library => self.leave(),
        }
    }

    fn play(&mut self, id: u64) {
        if self.was_shown && self.playing.as_ref().is_none_or(|it| it.id == id) {
            self.is_in_game = true;
            return;
        }
        let game = self.games.list().iter().find(|it| it.id == id).cloned();
        let Some(game) = game.filter(|it| it.work == Work::Done) else { return };
        // One at a time: they would share the memory, the sound and the screen.
        if let Some(other) = self.playing.as_ref().map(|it| it.id) {
            self.stop(other);
        }
        self.problems.remove(&id);
        self.compositor.set_wide(!game.options.flat);
        self.ui.set_inputs(game.inputs.clone());
        self.playing = Some(self.games.play(game));
    }

    fn stop(&mut self, id: u64) {
        self.games.stop_installer(id);
        if let Some(play) = self.playing.take_if(|it| it.id == id) {
            match self.was_shown {
                true => play.stop_soon(),
                false => play.stop(),
            }
            // The windows may be those of an installer that asks, while the game still waits.
            if !self.is_asking() {
                self.compositor.close_all();
                self.is_closing = true;
                self.was_shown = false;
            }
        }
    }

    fn input(&mut self, event: &InputEvent) -> InputStatus {
        match event {
            InputEvent::KeyEvent(event) => {
                let pressed = event.action() == KeyAction::Down;
                let key = event.key_code();
                let is_volume = matches!(key, Keycode::VolumeUp | Keycode::VolumeDown | Keycode::VolumeMute);
                if is_volume {
                    return InputStatus::Unhandled;
                }
                self.changed = true;
                // No game needs this one, and nothing else of a controller opens the bar.
                if key == Keycode::ButtonMode && self.is_in_game {
                    if pressed {
                        self.back();
                    }
                    return InputStatus::Handled;
                }
                // Android may ask for the way back with the same button.
                if self.hears() || self.ui.asks_for_part() {
                    let part = controllers::on_key(event.device_id(), key, pressed, self.ui.controls());
                    if part.is_some() {
                        self.ui.use_controller(part.filter(|_| pressed));
                        return InputStatus::Handled;
                    }
                }
                if key == Keycode::Back {
                    // Android leaves the app at the end of a press that it got as a whole.
                    if !pressed {
                        return InputStatus::Unhandled;
                    }
                    if event.repeat_count() > 0 {
                        return InputStatus::Handled;
                    }
                    // Android's own answer is to leave the app.
                    return match self.back() {
                        true => InputStatus::Handled,
                        false => InputStatus::Unhandled,
                    };
                }
                let code = keys::linux_key(key).or(u32::try_from(event.scan_code()).ok().filter(|it| *it > 0));
                // The game gets the end of what it got the start of.
                if !pressed && code.is_some_and(|it| self.release_key(it)) || self.ui.key(key, pressed) {
                    return InputStatus::Handled;
                }
                match code {
                    Some(code) if pressed && self.is_in_game => {
                        // The keyboard of Android is on the screen as well.
                        if event.device_id() >= 0 {
                            self.ui.hide_buttons();
                        }
                        self.press_key(code);
                    }
                    _ => return InputStatus::Unhandled,
                }
            }
            InputEvent::MotionEvent(event) => match event.source() {
                Source::Mouse | Source::MouseRelative => self.mouse(event),
                it if it.is_pointer_class() => self.touch(event),
                Source::Joystick if self.hears() || self.ui.asks_for_part() => {
                    let pointer = event.pointer_at_index(0);
                    let at = |it| pointer.axis_value(it);
                    let part = controllers::on_motion(event.device_id(), at, self.ui.controls());
                    self.ui.use_controller(part);
                    self.changed = true;
                }
                // Android makes arrow keys of them.
                _ => return InputStatus::Unhandled,
            },
            _ => return InputStatus::Unhandled,
        }
        InputStatus::Handled
    }

    fn mouse(&mut self, event: &MotionEvent) {
        let pointer = event.pointer_at_index(0);
        let (x, y) = (pointer.x(), pointer.y());
        let wheel = match event.action() {
            MotionAction::Scroll => (pointer.axis_value(Axis::Hscroll), pointer.axis_value(Axis::Vscroll)),
            _ => (0.0, 0.0),
        };
        let buttons = match event.action() {
            // Some send no buttons.
            MotionAction::Down | MotionAction::Move => event.button_state().0.max(1),
            _ => event.button_state().0,
        };
        self.changed = true;
        if event.source() == Source::MouseRelative {
            self.compositor.move_by(x, y);
        } else if self.ui.mouse(x, y, buttons, wheel) || !self.is_in_game {
            return;
        } else {
            self.compositor.mouse(x, y);
        }
        // Android's left, right and middle ones are Linux's from 0x110 on.
        for button in 0..3 {
            if (buttons ^ self.buttons) >> button & 1 != 0 {
                self.compositor.button(0x110 + button, buttons >> button & 1 != 0);
            }
        }
        self.buttons = buttons;
        if wheel != (0.0, 0.0) {
            self.compositor.scroll(wheel.0, -wheel.1);
        }
    }

    fn touch(&mut self, event: &MotionEvent) {
        let (phase, theirs) = match event.action() {
            MotionAction::Down | MotionAction::PointerDown => (TouchPhase::Start, Phase::Down),
            MotionAction::Up | MotionAction::PointerUp => (TouchPhase::End, Phase::Up),
            MotionAction::Move => (TouchPhase::Move, Phase::Move),
            MotionAction::Cancel => (TouchPhase::Cancel, Phase::Cancel),
            _ => return,
        };
        let is_one = matches!(phase, TouchPhase::Start | TouchPhase::End);
        for pointer in event.pointers() {
            if is_one && pointer.pointer_index() != event.pointer_index() {
                continue;
            }
            let (id, x, y) = (pointer.pointer_id(), pointer.x(), pointer.y());
            if self.ui.touch(phase, id, x, y) || !self.is_in_game {
                self.changed = true;
            } else if self.state.pointer == PointerMode::Mouse || self.state.has_monitor {
                if theirs == Phase::Down {
                    self.release_all();
                }
                if let Some(button) = self.trackpad.touch(id, theirs, x, y, &mut self.compositor) {
                    self.releases.push((Instant::now() + TAP, Release::Key(button)));
                }
            } else {
                if theirs == Phase::Down {
                    self.release_all();
                    if self.fingers.is_empty() {
                        self.touched = Instant::now();
                    }
                    self.fingers.push(id);
                } else if !self.fingers.contains(&id) {
                    continue;
                }
                if matches!(theirs, Phase::Up | Phase::Cancel) {
                    self.fingers.retain(|it| *it != id);
                }
                if theirs == Phase::Up && self.touched.elapsed() < TAP {
                    self.releases.push((self.touched + TAP, Release::Finger(id, x, y)));
                } else {
                    self.compositor.touch(id, theirs, x, y);
                }
            }
        }
    }
}

/// Presses a key or a button of the mouse, or lets it go.
fn tell(compositor: &mut Compositor, code: u32, pressed: bool) {
    match code {
        pad::LEFT..=pad::MIDDLE => compositor.button(code, pressed),
        _ => compositor.key(code, pressed),
    }
}

/// The icon of a program.
fn picture(program: &Path) -> Option<Arc<Picture>> {
    let data = pe::icon(&pe::open(program).ok()?)?;
    // Icons only may have some kinds of PNG, but games have all of them.
    let picture = match data.get(22..).filter(|it| it.starts_with(b"\x89PNG")) {
        Some(data) => image::load_from_memory_with_format(data, image::ImageFormat::Png),
        None => image::load_from_memory_with_format(&data, image::ImageFormat::Ico),
    };
    let picture = picture.inspect_err(|error| log::warn!("an icon: {error}")).ok()?.into_rgba8();
    let (width, height) = picture.dimensions();
    Some(Arc::new(Picture { width, height, rgba: picture.into_raw() }))
}

const WINDOWS: [(library::Windows, &str); 4] = [
    (library::Windows::Xp, "winxp"),
    (library::Windows::Seven, "win7"),
    (library::Windows::Ten, ""),
    (library::Windows::Eleven, "win11"),
];

fn options(saved: &linux::Options) -> library::Options {
    let windows = WINDOWS.iter().find(|it| it.1 == saved.windows);
    library::Options {
        translator: match saved.other_translator {
            true => library::Translator::Fex,
            false => library::Translator::Box64,
        },
        graphics: match saved.flat {
            true => library::Graphics::Flat,
            false => library::Graphics::Full,
        },
        windows: windows.map_or(library::Windows::Ten, |it| it.0),
    }
}

fn saved_options(chosen: &library::Options) -> linux::Options {
    let windows = WINDOWS.iter().find(|it| it.0 == chosen.windows);
    linux::Options {
        other_translator: chosen.translator == library::Translator::Fex,
        flat: chosen.graphics == library::Graphics::Flat,
        windows: windows.map_or("", |it| it.1).into(),
    }
}
