//! Starts programs in the small Linux with Wine.

use std::{
    fs, io,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use super::controllers;
use crate::core::processor;

/// Wine keeps Windows here, in the root folder of Linux.
pub const DRIVE_C: &str = "root/.wine/drive_c";
/// Of the sockets of the screen and the sound.
pub const RUN: &str = "run/arcade";

#[derive(Clone)]
pub struct Linux {
    /// Where the app may write.
    pub files: PathBuf,
    /// Where Android lets it start programs from.
    pub libraries: PathBuf,
}

/// What the user can choose for a game.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    /// FEX instead of Box64.
    pub other_translator: bool,
    /// Without Direct3D, which is faster for the games that don't need it.
    pub flat: bool,
    /// As Wine calls them, such as `win7`. Empty for Wine's own choice.
    pub windows: String,
}

impl Linux {
    pub fn root(&self) -> PathBuf {
        self.files.join("linux")
    }

    pub fn drive_c(&self) -> PathBuf {
        self.root().join(DRIVE_C)
    }

    /// Runs a shell script. The arguments are `$1` and so on.
    pub fn command(&self, script: &str, arguments: &[&str], options: &Options, driver: Driver) -> Command {
        let root = self.root();
        let mut command = Command::new(self.libraries.join("libproot_rs.so"));
        command
            .env("PROOT_LOADER", self.libraries.join("libproot_rs_loader.so"))
            .env("PROOT_TMP_DIR", &self.files)
            .arg("-r")
            .arg(&root)
            .args(["--bind=/dev", "--bind=/proc", "--bind=/sys", "--bind=/dev/urandom:/dev/random"])
            .arg(format!("--bind={}/tmp:/dev/shm", root.display()))
            .args(self.processors().map(|it| format!("--bind={}:/proc/cpuinfo", it.display())))
            // The certificates of Android, where Wine looks for them.
            .arg("--bind=/system/etc/security/cacerts:/etc/security/cacerts")
            .args(controllers::binds(self))
            .args(["--bind=/proc/self/fd:/dev/fd", "-w", "/root", "/usr/bin/env", "-i"])
            .args(["HOME=/root", "USER=root", "LANG=C.UTF-8", "PATH=/usr/bin:/usr/sbin", "TMPDIR=/tmp"])
            .arg(format!("XDG_RUNTIME_DIR=/{RUN}"))
            .arg("WAYLAND_DISPLAY=wayland-0")
            .arg(format!("PULSE_SERVER=unix:/{RUN}/pulse"))
            .arg("LIBGL_ALWAYS_SOFTWARE=1")
            // Or libudev wants the controllers to be where the kernel has them.
            .arg("SYSTEMD_DEVICE_VERIFY_SYSFS=0")
            .arg("WINEDEBUG=err+all,fixme-all")
            // Threads of x86 programs count on seeing what others write in the same order. Box64
            // leaves that out, and then Wine's Direct3D reads commands that aren't there yet.
            .arg("BOX64_DYNAREC_STRONGMEM=3")
            .arg(match options.flat {
                true => "WINE_D3D_CONFIG=renderer=gdi",
                // Without a thread of its own, which also keeps a core busy while it waits.
                false => "WINE_D3D_CONFIG=csmt=0x0",
            })
            // Neither .NET nor web pages, which Wine would ask to download more for.
            .arg("WINEDLLOVERRIDES=mscoree=d;mshtml=d;winemenubuilder.exe=d")
            .arg(match options.other_translator {
                true => "HODLL=libwow64fex.dll",
                false => "HODLL=wowbox64.dll",
            })
            .arg(format!("ARCADE_DRIVER={}", driver.name()));
        if cfg!(debug_assertions) {
            // For developers: more variables, one in each line.
            let more = fs::read_to_string(self.files.join("env")).unwrap_or_default();
            command.args(more.lines().filter(|it| it.contains('=')));
        }
        // PRoot ends with its first program, and with it all others. Wine's server has to write
        // down the registry before that.
        let script = format!("{script}\nstatus=$?\nwineserver -w\nexit $status");
        command.args(["sh", "-c", &script, "arcade"]).args(arguments);
        command.stdin(Stdio::null()).process_group(0);
        command
    }

    /// Sets which driver shows the windows. Wine reads it when its first window comes.
    pub const DRIVER: &'static str =
        "wine reg.exe add 'HKCU\\Software\\Wine\\Drivers' /v Graphics /d $ARCADE_DRIVER /f >/dev/null\n";

    fn processors(&self) -> io::Result<PathBuf> {
        let place = self.files.join("cpuinfo");
        fs::write(&place, processor::list(&fs::read_to_string("/proc/cpuinfo")?))?;
        Ok(place)
    }

    /// Folders that Linux expects, and that Android's apps can't have as they are.
    pub fn prepare(&self) -> io::Result<()> {
        let root = self.root();
        for folder in ["tmp", "root", "proc", "sys", "dev", "etc/security/cacerts"] {
            fs::create_dir_all(root.join(folder))?;
        }
        fs::write(root.join("etc/resolv.conf"), "nameserver 1.1.1.1\n")
    }

    /// Wine copies all of its libraries to each Windows. Links to them do as well.
    pub fn share_libraries(&self) -> io::Result<()> {
        for (copies, from) in [("system32", "aarch64-windows"), ("syswow64", "i386-windows")] {
            for copy in fs::read_dir(self.drive_c().join("windows").join(copies))?.flatten() {
                let name = copy.file_name();
                let original = Path::new("usr/lib/wine").join(from).join(&name);
                let host = self.root().join(&original);
                // Not a link yet, and nothing that was changed.
                if copy.file_type()?.is_file() && host.is_file() && fs::read(&host)? == fs::read(copy.path())? {
                    let link = copy.path().with_extension("link");
                    let _ = fs::remove_file(&link);
                    std::os::unix::fs::symlink(Path::new("/").join(original), &link)?;
                    fs::rename(link, copy.path())?;
                }
            }
        }
        Ok(())
    }

    /// `C:\Games\game.exe` as a file of Android. Windows doesn't care for the case of letters.
    pub fn host_path(&self, windows: &str) -> Option<PathBuf> {
        let rest = windows.strip_prefix("C:\\").or_else(|| windows.strip_prefix("c:\\"))?;
        rest.split('\\').filter(|it| !it.is_empty()).try_fold(self.drive_c(), |folder, name| {
            let exact = folder.join(name);
            if name == ".." || exact.exists() {
                return (name != "..").then_some(exact);
            }
            let mut files = fs::read_dir(folder).ok()?.flatten();
            files.find(|it| is_same(&it.file_name().to_string_lossy(), name)).map(|it| it.path())
        })
    }

    pub fn windows_path(&self, host: &Path) -> Option<String> {
        let rest = host.strip_prefix(self.drive_c()).ok()?.to_str()?;
        Some(format!("C:\\{}", rest.replace('/', "\\")))
    }
}

/// Without the case of letters, and with the `?` that Wine writes for those it can't.
fn is_same(file: &str, name: &str) -> bool {
    let (file, name) = (file.to_lowercase(), name.to_lowercase());
    file.chars().count() == name.chars().count() && file.chars().zip(name.chars()).all(|(a, b)| a == b || b == '?')
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// Shown by our compositor.
    Screen,
    /// Nothing is shown, to install in the background.
    Hidden,
}

impl Driver {
    fn name(self) -> &'static str {
        match self {
            Self::Screen => "wayland",
            Self::Hidden => "null",
        }
    }
}
