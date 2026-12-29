//! The games of the user: adding them in the background, and starting them.

use std::{
    ffi::CString,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::{fs::MetadataExt, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, ensure, Context, Result};
use ndk::asset::{Asset, AssetManager};
use serde::{Deserialize, Serialize};

use super::{
    library::Setup,
    linux::{Driver, Linux, Options},
};
use crate::core::{
    pad::Layout,
    pe::{self, Kind},
    runtime,
    shortcut::{self, Shortcut},
};

/// Something of a game that can be started.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    /// As `C:\...`.
    pub program: String,
    pub arguments: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Game {
    pub id: u64,
    pub name: String,
    /// As `C:\...`, and empty until it is known.
    pub program: String,
    pub arguments: String,
    pub options: Options,
    /// All it has to start, the most likely first.
    pub entries: Vec<Entry>,
    /// What was picked, until it is installed.
    pub source: String,
    /// What the user put over it to press keys, and whether that is shown.
    pub buttons: Option<Layout>,
    pub shows_buttons: bool,
    #[serde(skip)]
    pub work: Work,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Work {
    #[default]
    Done,
    /// For Linux, or for another game.
    Waiting,
    Working,
    /// Its installer has questions for the user.
    Asking,
    /// The user has to say which of its programs is the game.
    Choosing,
    Failed(String),
}

/// Changed by the threads that install, and shown by the main one.
#[derive(Clone)]
pub struct Games {
    pub linux: Linux,
    assets: Arc<AssetManager>,
    list: Arc<Mutex<Vec<Game>>>,
    /// Only one at a time installs or changes Linux.
    turn: Arc<Mutex<()>>,
    /// While Linux is installed.
    setup: Arc<Mutex<Option<Setup>>>,
    /// The installer that runs.
    installer: Arc<Mutex<Option<Play>>>,
}

/// How long Wine needs to make its Windows, about.
const STARTED: Duration = Duration::from_secs(30);

impl Games {
    pub fn new(linux: Linux, assets: AssetManager) -> Self {
        let file = linux.files.join("games.json");
        let read = fs::read(&file).map(|it| serde_json::from_slice(&it));
        let list: Vec<Game> = match read {
            Ok(Ok(list)) => list,
            Ok(Err(error)) => {
                log::error!("reading the games: {error}");
                let _ = fs::rename(&file, file.with_extension("bad"));
                Vec::new()
            }
            Err(_) => Vec::new(),
        };
        let games = Self {
            linux,
            assets: Arc::new(assets),
            list: Arc::new(Mutex::new(list)),
            turn: Default::default(),
            setup: Default::default(),
            installer: Default::default(),
        };
        if let Err(error) = games.add_packed() {
            log::error!("adding the games of the app: {error:?}");
        }
        let mut unfinished = Vec::new();
        for game in games.list().iter_mut() {
            if !game.source.is_empty() {
                unfinished.push(game.id);
            } else if game.program.is_empty() && game.entries.is_empty() {
                game.work = Work::Failed("Copying the file was interrupted.".into());
            } else if game.program.is_empty() {
                game.work = Work::Choosing;
            }
        }
        for id in unfinished {
            games.retry(id);
        }
        games
    }

    pub fn list(&self) -> MutexGuard<'_, Vec<Game>> {
        self.list.lock().unwrap_or_else(|it| it.into_inner())
    }

    fn has(&self, id: u64) -> bool {
        self.list().iter().any(|it| it.id == id)
    }

    /// Changes one, and writes them all down.
    pub fn change(&self, id: u64, change: impl FnOnce(&mut Game)) {
        let mut list = self.list();
        if let Some(game) = list.iter_mut().find(|it| it.id == id) {
            change(game);
        }
        self.save(&list);
    }

    fn save(&self, list: &[Game]) {
        let file = self.linux.files.join("games.json");
        let part = file.with_extension("part");
        let saved = serde_json::to_vec_pretty(list).map_err(io::Error::from);
        let saved = saved.and_then(|it| {
            let mut out = File::create(&part)?;
            out.write_all(&it)?;
            out.sync_all()?;
            fs::rename(&part, &file)
        });
        if let Err(error) = saved {
            log::error!("saving the games: {error}");
        }
    }

    pub fn setup(&self) -> MutexGuard<'_, Option<Setup>> {
        self.setup.lock().unwrap_or_else(|it| it.into_inner())
    }

    /// Installs the first of these files, each with what opens it. The others are what it reads next
    /// to it. Not for the main thread.
    pub fn add(&self, files: Vec<(String, impl FnOnce() -> Result<File>)>) {
        let id = {
            let mut list = self.list();
            // Never one of a removed game, as its files may still be there.
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |it| it.as_millis() as u64);
            let id = now.max(list.iter().map(|it| it.id).max().unwrap_or(0) + 1);
            let name = files.first().map(|it| title(&it.0)).unwrap_or_default();
            list.push(Game { id, name, work: Work::Waiting, ..Default::default() });
            self.save(&list);
            id
        };
        let folder = self.linux.files.join(format!("sources/{id}"));
        let source = folder.join(files.first().map_or(String::new(), |it| safe(&it.0)));
        let copied = fs::create_dir_all(&folder).map_err(Into::into).and_then(|_| {
            files.into_iter().try_for_each(|(name, open)| {
                io::copy(&mut open()?, &mut File::create(folder.join(safe(&name)))?)?;
                Ok::<_, anyhow::Error>(())
            })
        });
        if copied.is_err() || !self.has(id) {
            let _ = fs::remove_dir_all(folder);
        }
        if let Err(error) = copied {
            return self.change(id, |it| it.work = Work::Failed(format!("Copying the file: {error:#}")));
        }
        self.change(id, |it| it.source = source.to_string_lossy().into_owned());
        self.install(id);
    }

    pub fn retry(&self, id: u64) {
        let games = self.clone();
        self.change(id, |it| it.work = Work::Waiting);
        thread::spawn(move || games.install(id));
    }

    fn install(&self, id: u64) {
        let _turn = self.turn.lock().unwrap_or_else(|it| it.into_inner());
        if !self.has(id) {
            return;
        }
        let result = self.try_install(id);
        if let Err(error) = &result {
            log::error!("installing: {error:?}");
        }
        self.change(id, |it| {
            it.work = match result {
                Ok(()) if it.program.is_empty() => Work::Choosing,
                Ok(()) => Work::Done,
                Err(error) => Work::Failed(format!("{error:#}")),
            }
        });
    }

    fn try_install(&self, id: u64) -> Result<()> {
        let source = self.list().iter().find(|it| it.id == id).map(|it| it.source.clone());
        let source = source.filter(|it| !it.is_empty());
        let source = PathBuf::from(source.context("The file wasn't copied. Remove this and add it again.")?);
        self.set_up()?;
        ensure!(self.has(id), "It was removed.");
        self.show(id, Work::Working);
        if let Ok(packed) = self.asset(&format!("games/{id}.tar.xz")) {
            runtime::unpack(packed, &self.linux.drive_c(), |_| ())?;
            self.change(id, |it| it.source.clear());
            return Ok(());
        }
        let name = source.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let folder = self.linux.drive_c().join("Games").join(format!("{id}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder)?;
        match pe::kind(&name, &pe::open(&source)?) {
            Kind::Other => self.unpack(&source, &folder).with_context(|| format!("{name} can't be opened"))?,
            _ => {
                for file in fs::read_dir(source.parent().unwrap())?.flatten() {
                    fs::copy(file.path(), folder.join(file.file_name()))?;
                }
            }
        }

        let programs = programs(&folder, |_| true);
        let is_disc = fs::read_dir(&folder)?.flatten().any(|it| it.file_name().eq_ignore_ascii_case("autorun.inf"));
        let best = best(&programs, is_disc).with_context(|| format!("There is no Windows program in {name}."))?;
        let (entries, is_known) = if best.kind == Kind::Program {
            let others = programs.iter().filter(|it| it.is_playable() && it.file != best.file);
            (std::iter::once(best).chain(others).filter_map(|it| self.entry(&it.file)).collect(), true)
        } else {
            let found = self.run_installer(id, &best.file, best.kind)?;
            fs::remove_dir_all(&folder)?;
            found
        };
        self.change(id, |it| {
            it.entries = entries;
            it.source.clear();
            if is_known {
                it.start_with(0);
            }
        });
        let _ = fs::remove_dir_all(source.parent().unwrap());
        Ok(())
    }

    /// Linux has a tool that opens all kinds of archives and discs.
    fn unpack(&self, archive: &Path, folder: &Path) -> Result<()> {
        let script = "bsdtar -x -f - -C \"$1\" --options zip:hdrcharset=CP437\n\
                      code=$?; chmod -R u+rwX \"$1\"; (exit $code)";
        let folder = Path::new("/").join(folder.strip_prefix(self.linux.root())?);
        let folder = folder.to_str().context("a folder without a name")?;
        let mut command = self.linux.command(script, &[folder], &Options::default(), Driver::Hidden);
        let output = command.stdin(File::open(archive)?).output()?;
        let text = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<_> = text.lines().map(|it| it.trim_start_matches("bsdtar: ")).collect();
        ensure!(output.status.success(), "{}", lines[lines.len().saturating_sub(4)..].join("\n"));
        Ok(())
    }

    fn show(&self, id: u64, work: Work) {
        if let Some(game) = self.list().iter_mut().find(|it| it.id == id) {
            game.work = work;
        }
    }

    fn entry(&self, file: &Path) -> Option<Entry> {
        let name = pe::product(&pe::open(file).ok()?).or_else(|| Some(title(file.file_name()?.to_str()?)))?;
        Some(Entry { name, program: self.linux.windows_path(file)?, arguments: String::new() })
    }

    /// What it left to start, and whether the first of them is the game: installers make shortcuts
    /// to that.
    fn run_installer(&self, id: u64, file: &Path, kind: Kind) -> Result<(Vec<Entry>, bool)> {
        let program = self.linux.windows_path(file).context("an installer out of Windows")?;
        let (arguments, driver) = match kind {
            Kind::Installer(arguments) => ([&[program.as_str()], arguments].concat(), Driver::Hidden),
            Kind::Package => (vec!["msiexec", "/i", &program, "/qn"], Driver::Hidden),
            _ => (vec![program.as_str()], Driver::Screen),
        };
        if driver == Driver::Screen {
            self.show(id, Work::Asking);
        }
        let script = format!("{}wine \"$@\"", Linux::DRIVER);
        let run = Play::new(id);
        *self.installer.lock().unwrap_or_else(|it| it.into_inner()) = Some(run.clone());
        // Removed just before others could stop it.
        ensure!(self.has(id), "It was removed.");
        let start = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let status = run.finish(self.linux.command(&script, &arguments, &Options::default(), driver))?;
        let status = status.context("The installer was stopped.")?;

        // The time of a file can be older, as installers set it, but not that of its last change.
        let is_new = |it: &Path| it.metadata().is_ok_and(|it| it.ctime() >= start);
        let mut shortcuts: Vec<_> = self
            .shortcuts()
            .into_iter()
            .filter_map(|(file, shortcut)| {
                let program = self.linux.host_path(&shortcut.program).filter(|it| it.is_file())?;
                let name = file.file_stem()?.to_string_lossy().into_owned();
                let lower = name.to_lowercase();
                let is_exe = program.extension()?.eq_ignore_ascii_case("exe");
                if !is_exe || !is_new(&file) || is_helper(&program) || lower.contains("uninstall") {
                    return None;
                }
                let extras = ["setting", "config", "setup", "editor", "help", "register", "manual"];
                let is_extra = extras.iter().any(|it| lower.contains(it));
                let is_in_menu = !file.parent()?.ends_with("Desktop");
                let program = self.linux.windows_path(&program)?;
                let entry = Entry { name: title(&name), program, arguments: shortcut.arguments };
                Some(((is_extra, is_in_menu, name.len()), entry))
            })
            .collect();
        shortcuts.sort_by_key(|it| it.0);
        let has_shortcut = !shortcuts.is_empty();
        ensure!(has_shortcut || status.success(), "The installer failed ({status}).");

        let drive = self.linux.drive_c();
        let ours: Vec<_> = self.list().iter().map(|it| drive.join(format!("Games/{}", it.id))).collect();
        let find = |is_wanted: &dyn Fn(&Path) -> bool| -> Vec<Entry> {
            let programs = programs(&drive, |it| {
                let is_theirs = !it.starts_with(drive.join("windows")) && !ours.iter().any(|ours| it.starts_with(ours));
                is_theirs && !it.iter().any(|it| it.eq_ignore_ascii_case("temp")) && is_wanted(it)
            });
            programs.iter().filter(|it| it.is_playable()).filter_map(|it| self.entry(&it.file)).collect()
        };
        let mut entries: Vec<Entry> = Vec::new();
        for entry in shortcuts.into_iter().map(|it| it.1).chain(find(&is_new)) {
            // The desktop and the menu have the same ones.
            let is_same = |it: &Entry| it.program == entry.program && (entry.arguments.is_empty() || *it == entry);
            if !entries.iter().any(is_same) {
                entries.push(entry);
            }
        }
        let is_known = has_shortcut || entries.len() == 1;
        if entries.is_empty() {
            // Windows Installer changes nothing when the game is there already.
            entries = find(&|_| true);
        }
        ensure!(!entries.is_empty(), "The installer left nothing to play.");
        Ok((entries, is_known))
    }

    /// On the desktop and in the menu.
    fn shortcuts(&self) -> Vec<(PathBuf, Shortcut)> {
        let drive = self.linux.drive_c();
        let menu = "Microsoft/Windows/Start Menu";
        let mut found = Vec::new();
        let folders = ["users/Public/Desktop", "users/root/Desktop"].map(|it| drive.join(it));
        let menus = [format!("ProgramData/{menu}"), format!("users/root/AppData/Roaming/{menu}")];
        for folder in folders.into_iter().chain(menus.map(|it| drive.join(it))) {
            visit(&folder, &mut |file| {
                if file.extension().is_some_and(|it| it.eq_ignore_ascii_case("lnk")) {
                    let shortcut = fs::read(file).ok().and_then(|it| shortcut::read(&it));
                    found.extend(shortcut.map(|it| (file.to_owned(), it)));
                }
            });
        }
        found
    }

    /// Something that comes in the app.
    fn asset(&self, name: &str) -> Result<Asset> {
        self.assets.open(&CString::new(name)?).with_context(|| format!("{name} isn't in the app"))
    }

    /// Unpacks Linux and Wine, and lets Wine make its Windows, unless they are those of this app.
    fn set_up(&self) -> Result<()> {
        let done = self.linux.files.join("runtime");
        let mut new = String::new();
        self.asset("linux.id")?.read_to_string(&mut new)?;
        if fs::read_to_string(&done).is_ok_and(|it| it == new) {
            return Ok(());
        }
        let result = self.install_linux().and_then(|_| Ok(fs::write(done, new)?));
        *self.setup() = None;
        result
    }

    fn install_linux(&self) -> Result<()> {
        let root = self.linux.root();
        // A Windows that isn't finished can't be repaired. One of an older version has games in it.
        let is_new = !self.linux.files.join("runtime").exists();
        for old in [Some("usr"), is_new.then_some("root/.wine")].into_iter().flatten() {
            let old = root.join(old);
            if old.exists() {
                fs::remove_dir_all(old)?;
            }
        }
        let archive = self.asset("linux.tar.xz")?;
        let (size, started) = (archive.length() as f32, Instant::now());
        runtime::unpack(archive, &root, |read| {
            let part = read as f32 / size;
            let left = started.elapsed().mul_f32((1.0 - part) / part.max(0.01)) + STARTED;
            *self.setup() = Some(Setup { step: 0, part: Some(part), left: (part > 0.03).then_some(left) });
        })?;
        self.linux.prepare()?;
        *self.setup() = Some(Setup { step: 1, part: None, left: Some(STARTED) });
        // It doesn't look for new files by itself while its own version is the same.
        let boot = if is_new { "wine wineboot.exe -i" } else { "wine wineboot.exe -u" };
        // Without udev's own news, Wine watches `/dev/input` for controllers that come later.
        let boot = format!(
            "{boot} && wine reg.exe add 'HKLM\\System\\CurrentControlSet\\Services\\winebus' \
             /v DisableUdevd /t REG_DWORD /d 1 /f >/dev/null"
        );
        let status = self.linux.command(&boot, &[], &Options::default(), Driver::Hidden).status()?;
        ensure!(status.success() && self.linux.drive_c().is_dir(), "Wine doesn't start ({status}).");
        self.linux.share_libraries()?;
        log::info!("set up in {:.0?}", started.elapsed());
        Ok(())
    }

    /// Those that come with the app, each only once, as the user may remove them.
    fn add_packed(&self) -> Result<()> {
        let note = self.linux.files.join("packed");
        let seen = fs::read_to_string(&note).ok().and_then(|it| it.parse().ok()).unwrap_or(0);
        let mut packed: Vec<Game> = serde_json::from_reader(self.asset("games/list.json")?)?;
        packed.retain(|it| it.id > seen);
        let Some(last) = packed.iter().map(|it| it.id).max() else { return Ok(()) };
        let mut list = self.list();
        list.splice(0..0, packed.into_iter().map(|it| Game { source: "the app".into(), ..it }));
        self.save(&list);
        Ok(fs::write(note, last.to_string())?)
    }

    /// Waits until nothing else uses Linux.
    pub fn play(&self, game: Game) -> Play {
        let play = Play::new(game.id);
        let (games, playing) = (self.clone(), play.clone());
        thread::spawn(move || {
            let _turn = games.turn.lock().unwrap_or_else(|it| it.into_inner());
            let result = games.run(&game, &playing);
            if let Err(error) = &result {
                log::error!("playing: {error:?}");
            }
            let _ = playing.result.set(result.map_err(|it| format!("{it:#}")));
        });
        play
    }

    /// Asks the installer of a game to end, if it runs.
    pub fn stop_installer(&self, id: u64) {
        let installer = self.installer.lock().unwrap_or_else(|it| it.into_inner()).clone();
        if let Some(installer) = installer.filter(|it| it.id == id) {
            installer.stop();
        }
    }

    fn run(&self, game: &Game, play: &Play) -> Result<()> {
        self.set_up()?;
        let mut script = "folder=$1 program=$2 name=$3 windows=$4; shift 4\n".to_owned();
        script += Linux::DRIVER;
        script += "key='HKCU\\Software\\Wine\\AppDefaults\\'$name\n";
        script += match game.options.windows.is_empty() {
            true => "wine reg.exe delete \"$key\" /v Version /f >/dev/null 2>&1\n",
            false => "wine reg.exe add \"$key\" /v Version /d $windows /f >/dev/null\n",
        };
        // The folder is the one of the program, where games look for their files.
        // With `/b`, games that also write text get no window for it.
        script += "wine start.exe /b /wait /d \"$folder\" \"$program\" \"$@\"";
        let (folder, name) = game.program.rsplit_once('\\').unwrap_or(("C:", &game.program));
        let more = shortcut::split(&game.arguments);
        let mut arguments = vec![folder, &game.program, name, &game.options.windows];
        arguments.extend(more.iter().map(String::as_str));
        let mut command = self.linux.command(&script, &arguments, &game.options, Driver::Screen);
        let path = self.linux.files.join("game.log");
        let log = File::create(&path)?;
        command.stdout(Stdio::from(log.try_clone()?)).stderr(Stdio::from(log));
        let started = Instant::now();
        let Some(status) = play.finish(command)? else { return Ok(()) };
        if status.success() {
            let is_at_once = started.elapsed() < Duration::from_secs(12);
            ensure!(!(is_at_once && game.options.flat), "The game ended at once. It may need 3D instead of 2D.");
            return Ok(());
        }
        ensure!(
            status.signal() != Some(libc::SIGKILL),
            "Android ended the game. It does that when memory is short, or when all apps together have \
             more than 32 programs. Closing other apps helps, and so does the option \"Disable child \
             process restrictions\" for developers."
        );
        let mut log = File::open(path)?;
        let length = log.metadata()?.len();
        log.seek(SeekFrom::Start(length.saturating_sub(1 << 16)))?;
        let mut text = Vec::new();
        log.read_to_end(&mut text)?;
        let log = String::from_utf8_lossy(&text);
        // Many end with a number that says nothing.
        if started.elapsed() > Duration::from_secs(20) && !log.contains("Unhandled") {
            return Ok(());
        }
        // What Wine always says about our screen is not the reason.
        let is_known = |it: &str| it.starts_with("[BOX64]") || it.contains("wayland_process_init");
        let lines: Vec<_> = log.lines().filter(|it| !is_known(it)).collect();
        let lines = lines[lines.len().saturating_sub(8)..].join("\n");
        bail!("The game crashed. Try again, or change something with the gear.\n\n{status}\n{lines}")
    }

    pub fn choose(&self, id: u64, entry: usize) {
        self.change(id, |it| it.start_with(entry));
    }

    pub fn remove(&self, id: u64) {
        let games = self.clone();
        let game = {
            let mut list = self.list();
            let Some(at) = list.iter().position(|it| it.id == id) else { return };
            let game = list.remove(at);
            self.save(&list);
            game
        };
        self.stop_installer(id);
        thread::spawn(move || {
            let _turn = games.turn.lock().unwrap_or_else(|it| it.into_inner());
            let _ = fs::remove_dir_all(games.linux.files.join(format!("sources/{id}")));
            let _ = fs::remove_dir_all(games.linux.drive_c().join(format!("Games/{id}")));
            if let Some(program) = game.programs().next() {
                games.remove_installed(program);
            }
        });
    }

    /// Removes what an installer left: the folder that only this game is in, and its shortcuts.
    fn remove_installed(&self, program: &str) {
        let drive = self.linux.drive_c();
        let file = self.linux.host_path(program);
        let Some(folder) = file.as_deref().and_then(|it| own_folder(&drive, it)) else { return };
        let is_in = |program: &str| self.linux.host_path(program).is_some_and(|it| it.starts_with(&folder));
        if self.list().iter().flat_map(Game::programs).any(is_in) {
            return;
        }
        for (file, shortcut) in self.shortcuts() {
            if is_in(&shortcut.program) {
                let _ = fs::remove_file(file);
            }
        }
        if let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) {
            let _ = fs::remove_file(parent.join(format!(".proot-meta-file.{}.meta", name.to_string_lossy())));
        }
        if let Err(error) = fs::remove_dir_all(&folder) {
            log::error!("removing {}: {error}", folder.display());
        }
    }
}

/// The highest folder with nothing but this program and what belongs to it, if there is one.
fn own_folder(drive: &Path, file: &Path) -> Option<PathBuf> {
    let is_shared = |folder: &Path| {
        let Ok(path) = folder.strip_prefix(drive) else { return true };
        let path = path.to_string_lossy().to_lowercase();
        let shelves = ["", "program files", "program files (x86)", "games", "gog games", "programdata"];
        shelves.contains(&path.as_str()) || ["windows", "users"].iter().any(|it| path.starts_with(it))
    };
    let mut folder = file.parent().filter(|it| !is_shared(it))?;
    while let Some(parent) = folder.parent().filter(|it| !is_shared(it)) {
        // PRoot has a file of its own for each.
        let is_other = |it: &fs::DirEntry| !it.file_name().to_string_lossy().starts_with(".proot-meta-file.");
        if fs::read_dir(parent).ok()?.flatten().filter(is_other).count() > 1 {
            break;
        }
        folder = parent;
    }
    Some(folder.to_owned())
}

/// A game that was started. What clones of it do counts for all.
#[derive(Clone)]
pub struct Play {
    pub id: u64,
    process: Arc<Mutex<Process>>,
    /// There once it ended.
    pub result: Arc<OnceLock<Result<(), String>>>,
}

#[derive(Default, PartialEq)]
enum Process {
    #[default]
    Waiting,
    Running(u32),
    Stopped,
}

impl Play {
    fn new(id: u64) -> Self {
        Self { id, process: Default::default(), result: Default::default() }
    }

    fn process(&self) -> MutexGuard<'_, Process> {
        self.process.lock().unwrap_or_else(|it| it.into_inner())
    }

    /// Runs it until it ends. Without a status, it was stopped.
    fn finish(&self, mut command: Command) -> Result<Option<ExitStatus>> {
        let mut child = {
            let mut process = self.process();
            if *process == Process::Stopped {
                return Ok(None);
            }
            let child = command.spawn()?;
            *process = Process::Running(child.id());
            child
        };
        let status = child.wait()?;
        let before = std::mem::replace(&mut *self.process(), Process::Stopped);
        Ok((before != Process::Stopped).then_some(status))
    }

    /// Stops all of its programs where they are, or lets them go on.
    pub fn pause(&self, paused: bool) {
        let Process::Running(id) = *self.process() else { return };
        let signal = if paused { libc::SIGSTOP } else { libc::SIGCONT };
        // Wine's are in other groups, but PRoot follows them all.
        let ours = format!("\nTracerPid:\t{id}\n");
        for process in fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(number) = process.file_name().to_str().and_then(|it| it.parse().ok()) else { continue };
            if fs::read_to_string(process.path().join("status")).is_ok_and(|it| it.contains(&ours)) {
                unsafe { libc::kill(number, signal) };
            }
        }
    }

    /// Gives the game the time to end by itself, once it was asked to.
    pub fn stop_soon(&self) {
        let play = self.clone();
        thread::spawn(move || {
            // Wine needs 3 seconds after the game to write down its registry.
            for _ in 0..100 {
                if *play.process() != Process::Stopped {
                    thread::sleep(Duration::from_millis(100));
                }
            }
            play.stop();
        });
    }

    pub fn stop(&self) {
        let mut process = self.process();
        if let Process::Running(id) = std::mem::replace(&mut *process, Process::Stopped) {
            // PRoot takes all of its programs with it.
            unsafe { libc::kill(-(id as i32), libc::SIGKILL) };
        }
    }
}

impl Game {
    /// What starts it, or all that could while nobody has chosen.
    fn programs(&self) -> impl Iterator<Item = &str> {
        let entries = self.entries.iter().filter(|_| self.program.is_empty()).map(|it| it.program.as_str());
        std::iter::once(self.program.as_str()).filter(|it| !it.is_empty()).chain(entries)
    }

    fn start_with(&mut self, entry: usize) {
        if let Some(entry) = self.entries.get(entry).cloned() {
            (self.name, self.program, self.arguments) = (entry.name, entry.program, entry.arguments);
            self.work = Work::Done;
        }
    }
}

fn visit(folder: &Path, found: &mut dyn FnMut(&Path)) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        // Not through links, as Wine has some to the whole of Linux.
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => visit(&entry.path(), found),
            Ok(kind) if kind.is_file() => found(&entry.path()),
            _ => (),
        }
    }
}

struct Program {
    file: PathBuf,
    kind: Kind,
    /// How it is sorted: what comes with games last, then how deep it is, and the biggest first.
    order: (bool, usize, std::cmp::Reverse<usize>),
}

impl Program {
    fn is_playable(&self) -> bool {
        self.kind == Kind::Program && !self.order.0
    }
}

/// The game, or an installer if there is only that, or if what is with it is smaller. Discs have
/// installers, and what else is on them only works after that.
fn best(programs: &[Program], is_disc: bool) -> Option<&Program> {
    let game = programs.iter().find(|it| it.is_playable());
    let installer = programs.iter().find(|it| match it.kind {
        Kind::Installer(_) | Kind::Package => !it.order.0,
        // Next to a game it is for its settings.
        Kind::Setup => is_disc && !it.order.0,
        _ => false,
    });
    let is_game = |it: &&Program| {
        installer.is_none_or(|other| !is_disc && (it.order.1 < other.order.1 || it.order.2 < other.order.2))
    };
    game.filter(is_game).or(installer).or(programs.first())
}

fn is_helper(program: &Path) -> bool {
    const HELPERS: [&str; 11] = [
        "crashhandler", "crashreport", "crashpad", "redist", "dxsetup", "dxwebsetup", "dotnet", "autorun",
        "unins", "oalinst", "readme",
    ];
    let name = program.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    HELPERS.iter().any(|it| name.contains(it))
}

fn programs(folder: &Path, is_wanted: impl Fn(&Path) -> bool) -> Vec<Program> {
    let mut found = Vec::new();
    visit(folder, &mut |file| {
        let extension = file.extension().unwrap_or_default();
        let is_program = ["exe", "msi"].iter().any(|it| extension.eq_ignore_ascii_case(it));
        if !is_program || !is_wanted(file) {
            return;
        }
        if let Ok(data) = pe::open(file) {
            let kind = pe::kind(&file.to_string_lossy(), &data);
            let order = (is_helper(file), file.components().count(), std::cmp::Reverse(data.len()));
            if kind != Kind::Other {
                found.push(Program { file: file.to_owned(), kind, order });
            }
        }
    });
    found.sort_by_key(|it| it.order);
    found
}

/// Only the name of a file, whatever another app says it is called.
fn safe(name: &str) -> String {
    let name: String = name.chars().filter(|it| !it.is_control() && !"/\\:*?\"<>|$`".contains(*it)).collect();
    let name = name.trim_matches(['.', ' ']);
    if name.is_empty() { "game.exe".into() } else { name.into() }
}

/// A name to show, from that of a file or a shortcut.
fn title(name: &str) -> String {
    let kinds = ["exe", "msi", "zip", "rar", "7z", "iso"];
    let is_kind = |it: &str| kinds.iter().any(|kind| it.eq_ignore_ascii_case(kind));
    let stem = name.rsplit_once('.').filter(|it| is_kind(it.1)).map_or(name, |it| it.0);
    let mut words: Vec<_> = stem.split([' ', '_', '-']).filter(|it| !it.is_empty()).collect();
    let extra = ["play", "launch", "trial", "version", "setup", "install", "installer", "demo"];
    while words.len() > 1 && words.last().is_some_and(|it| extra.contains(&it.to_lowercase().as_str())) {
        words.pop();
    }
    if words.len() > 1 && ["play", "launch"].contains(&words[0].to_lowercase().as_str()) {
        words.remove(0);
    }
    let words = words.iter().map(|it| {
        let mut letters = it.chars();
        letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
    });
    words.collect::<Vec<String>>().join(" ")
}
