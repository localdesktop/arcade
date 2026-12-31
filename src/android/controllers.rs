//! Game controllers, for Wine. Android tells us what the user does with them, and we tell each
//! program that reads one: see `proot/src/ext/controller.rs`. There all of them are Xbox
//! controllers, whatever they are here. `Controllers.java` knows which are connected.

use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{symlink, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, MutexGuard, OnceLock, PoisonError,
    },
};

use android_activity::input::{Axis, Keycode};
use jni::{
    objects::{JClass, JIntArray},
    JNIEnv,
};
use rustix::{
    fs::OFlags,
    io::Errno,
    time::{clock_gettime, ClockId},
};

use super::linux::Linux;
use crate::core::{
    controls::{self, Control, AXES, CROSS, LEFT_STICK, LEFT_TRIGGER, RIGHT_STICK, RIGHT_TRIGGER},
    pad::Held,
};

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;

static CONTROLLERS: Mutex<Vec<Controller>> = Mutex::new(Vec::new());
/// Whether a game is on the screen. Otherwise the controllers do nothing there.
static HEARD: AtomicBool = AtomicBool::new(false);
static LINUX: OnceLock<Linux> = OnceLock::new();

#[derive(Default)]
struct Controller {
    number: usize,
    /// Android's number of what is connected.
    device: Option<i32>,
    /// Where its parts are.
    parts: BTreeMap<u32, i32>,
    /// What programs know, and what else the game gets.
    state: BTreeMap<u32, i32>,
    held: Held,
    /// What Android said last.
    axes: [(u32, i32); 8],
    /// Its triggers aren't just buttons.
    has_triggers: bool,
}

fn controllers() -> MutexGuard<'static, Vec<Controller>> {
    CONTROLLERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `/dev/input`. The folder of a controller that isn't connected is hidden, here and below.
fn devices(linux: &Linux) -> PathBuf {
    linux.files.join("controllers")
}

/// `/sys/class/input`, where libudev looks.
fn descriptions(linux: &Linux) -> PathBuf {
    linux.root().join("sys/class/input")
}

/// Before the first program starts, and before Android tells what is connected.
pub fn start(linux: &Linux) {
    let mut controllers = controllers();
    let _ = fs::remove_dir_all(devices(linux));
    let _ = fs::remove_dir_all(descriptions(linux));
    // libudev looks there first, and gives up without it.
    let _ = fs::create_dir_all(linux.root().join("sys/bus"));
    for number in 0..4 {
        if let Err(error) = describe(linux, number) {
            log::error!("No game controller {number}: {error}");
        }
        controllers.push(Controller { number, ..Default::default() });
    }
    let _ = LINUX.set(linux.clone());
}

fn describe(linux: &Linux, number: usize) -> io::Result<()> {
    let name = format!(".event{number}");
    fs::create_dir_all(devices(linux).join(&name))?;
    let about = descriptions(linux).join(name);
    fs::create_dir_all(&about)?;
    let minor = 64 + number;
    let device = format!("MAJOR=13\nMINOR={minor}\nDEVNAME=input/event{number}\n");
    fs::write(about.join("uevent"), device + "ID_INPUT_JOYSTICK=1\n")?;
    // Only the name counts.
    symlink("input", about.join("subsystem"))
}

/// Options of PRoot.
pub fn binds(linux: &Linux) -> [String; 2] {
    [
        format!("--bind={}:/dev/input", devices(linux).display()),
        format!("--bind={}:/sys/class/input", descriptions(linux).display()),
    ]
}

pub fn set_heard(heard: bool) {
    if HEARD.swap(heard, Ordering::Relaxed) && !heard {
        let_go();
    }
}

/// Android may not tell when the user lets go of what is pressed.
pub fn let_go() {
    controllers().iter_mut().for_each(Controller::let_go);
}

/// The keys and the mouse that they hold.
pub fn held() -> Held {
    let mut held = Held::default();
    controllers().iter().for_each(|it| held.join(&it.held));
    held
}

pub fn is_connected() -> bool {
    controllers().iter().any(|it| it.device.is_some())
}

/// Returns the part of a controller that it was, which nobody else gets.
pub fn on_key(device: i32, key: Keycode, pressed: bool, controls: &[Control]) -> Option<u32> {
    use Keycode::*;
    let (code, value) = match key {
        ButtonA => (0x130, 1),
        ButtonB => (0x131, 1),
        ButtonX => (0x133, 1),
        ButtonY => (0x134, 1),
        ButtonL1 => (0x136, 1),
        ButtonR1 => (0x137, 1),
        ButtonSelect | Back => (0x13a, 1),
        ButtonStart | Menu => (0x13b, 1),
        ButtonThumbl => (0x13d, 1),
        ButtonThumbr => (0x13e, 1),
        ButtonL2 => (LEFT_TRIGGER, 255),
        ButtonR2 => (RIGHT_TRIGGER, 255),
        DpadLeft => (CROSS, -1),
        DpadRight => (CROSS, 1),
        DpadUp => (CROSS + 1, -1),
        DpadDown => (CROSS + 1, 1),
        _ => return None,
    };
    let known = change(device, controls, |it| {
        if !(it.has_triggers && matches!(key, ButtonL2 | ButtonR2)) {
            it.parts.insert(code, if pressed { value } else { 0 });
        }
    });
    // Those of a fifth controller do nothing: with B Android would go back.
    let is_ours = known || !matches!(key, Back | Menu | DpadLeft | DpadRight | DpadUp | DpadDown);
    is_ours.then(|| controls::part(code))
}

/// Tells where the sticks and triggers are. Returns the one that is far from its rest.
pub fn on_motion(device: i32, at: impl Fn(Axis) -> f32, controls: &[Control]) -> Option<u32> {
    let stick = |axis| (at(axis) * 32767.0) as i32;
    let trigger = |axis, other| (at(axis).max(at(other)) * 255.0) as i32;
    let now = [
        (LEFT_STICK, stick(Axis::X)),
        (LEFT_STICK + 1, stick(Axis::Y)),
        (RIGHT_STICK, stick(Axis::Z)),
        (RIGHT_STICK + 1, stick(Axis::Rz)),
        (CROSS, at(Axis::HatX) as i32),
        (CROSS + 1, at(Axis::HatY) as i32),
        (LEFT_TRIGGER, trigger(Axis::Ltrigger, Axis::Brake)),
        (RIGHT_TRIGGER, trigger(Axis::Rtrigger, Axis::Gas)),
    ];
    change(device, controls, |it| {
        it.has_triggers |= now[6].1 != 0 || now[7].1 != 0;
        // The others may be where a button put them.
        let moved = now
            .iter()
            .zip(it.axes)
            .filter(|(now, last)| now.1 != last.1);
        it.parts.extend(moved.map(|it| *it.0));
        it.axes = now;
    });
    let far = now.iter().find(|(code, value)| value.abs() > controls::most(*code) / 2);
    far.map(|it| controls::part(it.0))
}

/// Returns whether Linux has the device.
fn change(device: i32, controls: &[Control], change: impl FnOnce(&mut Controller)) -> bool {
    let mut controllers = controllers();
    let Some(it) = controllers.iter_mut().find(|it| it.device == Some(device)) else {
        return false;
    };
    if HEARD.load(Ordering::Relaxed) {
        change(it);
        let (state, held) = controls::play(&it.parts, controls);
        it.held = held;
        if std::mem::replace(&mut it.state, state) != it.state {
            it.send();
        }
    }
    true
}

impl Controller {
    /// Connects it to a device, or hides it. Programs that still read it go on when it is back.
    fn set_device(&mut self, device: Option<i32>) -> io::Result<()> {
        let is_shown = self.device.is_some();
        self.device = device;
        self.has_triggers = false;
        if is_shown == device.is_some() {
            return Ok(());
        }
        let shown = format!("event{}", self.number);
        let hidden = format!(".{shown}");
        let (from, to) = if is_shown {
            (shown, hidden)
        } else {
            (hidden, shown)
        };
        // Programs look for the description once they see the device.
        for folder in LINUX.get().iter().flat_map(|it| [descriptions(it), devices(it)]) {
            fs::rename(folder.join(&from), folder.join(&to))?;
        }
        Ok(())
    }

    fn let_go(&mut self) {
        self.axes = Default::default();
        self.parts.clear();
        self.held = Held::default();
        if self.state.values().any(|it| *it != 0) {
            self.state.values_mut().for_each(|it| *it = 0);
            self.send();
        }
    }

    /// All of it, as a program may have missed something.
    fn send(&self) {
        let now = clock_gettime(ClockId::Monotonic);
        let time = [now.tv_sec.to_ne_bytes(), (now.tv_nsec / 1000).to_ne_bytes()].concat();
        // Each is a `struct input_event`, and the last a `SYN_REPORT`.
        let mut events = Vec::new();
        let state = self.state.iter().map(|(code, value)| match code.checked_sub(AXES) {
            Some(axis) => (EV_ABS, axis as u16, *value),
            None => (EV_KEY, *code as u16, *value),
        });
        for (kind, code, value) in state.chain([(0, 0, 0)]) {
            events.extend_from_slice(&time);
            events.extend([kind.to_ne_bytes(), code.to_ne_bytes()].concat());
            events.extend(value.to_ne_bytes());
        }
        let Some(linux) = LINUX.get() else { return };
        let folder = devices(linux).join(format!("event{}", self.number));
        for fifo in fs::read_dir(folder).into_iter().flatten().flatten() {
            let told = tell(&fifo.path(), &events);
            // Nobody reads it any more.
            if told.is_err_and(|it| it.raw_os_error() == Some(Errno::NXIO.raw_os_error())) {
                let _ = fs::remove_file(fifo.path());
            }
        }
    }
}

/// Never waits. All of the events arrive or none, as they are less than a page.
fn tell(fifo: &Path, events: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options
        .write(true)
        .custom_flags(OFlags::NONBLOCK.bits() as i32);
    if options.open(fifo)?.write_all(events).is_ok() {
        return Ok(());
    }
    // Full, as the program sleeps, and what is in there long over. One `read` leaves no half event.
    let mut full = options.read(true).open(fifo)?;
    drop(full.read(&mut vec![0; 24 * 4096]));
    full.write_all(events)
}

#[no_mangle]
pub extern "system" fn Java_io_github_localdesktop_arcade_Controllers_nativeOnChanged(
    env: JNIEnv,
    _class: JClass,
    devices: JIntArray,
) {
    let mut ids = vec![0; env.get_array_length(&devices).unwrap_or(0) as usize];
    let _ = env.get_int_array_region(&devices, 0, &mut ids);
    let mut controllers = controllers();
    let known: Vec<_> = controllers.iter().filter_map(|it| it.device).collect();
    let mut added = ids.iter().copied().filter(|id| !known.contains(id));
    for it in controllers.iter_mut() {
        if !it.device.is_some_and(|id| ids.contains(&id)) {
            it.let_go();
            if let Err(error) = it.set_device(added.next()) {
                log::error!("Failed to show or hide a game controller: {error}");
            }
        }
    }
}
