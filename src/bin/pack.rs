//! Puts together what comes in the app, from the packages of its projects: `cargo apk` runs
//! `pack`, which makes `.runtime/assets` if it is old. `pack lock` pins the packages of Linux and
//! Wine in `linux.lock`: for newer ones, change the constants below first.

use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{ensure, Context, Result};
use localarcade::core::pe;
use sha2::{Digest, Sha256};
use xz2::{stream::MtStreamBuilder, write::XzEncoder};

const CACHE: &str = ".runtime/cache";
const LOCK: &str = "src/bin/linux.lock";
/// Of the games, with their settings. Its lock has the folder of `C:` that each file goes to.
const GAMES: &str = "games";
const ASSETS: &str = ".runtime/assets";
/// The website, which has the manual.
const SITE: &str = "gh-pages";

const BASE: &str = "https://raw.githubusercontent.com/debuerreotype/docker-debian-artifacts/c6456e3451089a15330de6fa33c75d47fa1ef247/trixie/slim/oci/blobs/rootfs.tar.gz";
const DEBIAN: &str = "https://deb.debian.org/debian";
/// The packages as they were on a day, as Debian only keeps the newest.
const SNAPSHOT: &str = "https://snapshot.debian.org/archive/debian/20261227T000000Z";
const HANGOVER: &str = "https://github.com/AndreRH/hangover/releases/download/hangover-12.0-rc3/hangover_12.0-rc3_debian13_trixie_arm64.tar";
const HANGOVER_PARTS: [&str; 4] = ["hangover-wine_", "hangover-wowbox64_", "hangover-libwow64fex_", "hangover-libarm64ecfex_"];

/// What Wine opens, rather than what its package asks for, which is ten times as much.
const PACKAGES: [&str; 14] = [
    "libwayland-client0",
    "libwayland-egl1",
    "libxkbcommon0",
    "libxkbregistry0",
    "xkb-data",
    "libfreetype6",
    "libfontconfig1",
    "libasound2t64",
    "libpulse0",
    // Secure connections.
    "libgnutls30t64",
    // OpenGL on the processor, for Direct3D.
    "libegl1",
    "libgl1",
    "libgl1-mesa-dri",
    // Opens archives and discs.
    "libarchive-tools",
];

type Archive = tar::Builder<XzEncoder<File>>;

fn main() -> Result<()> {
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR"))?;
    match std::env::args().nth(1).as_deref() {
        Some("lock") => lock(),
        _ => pack(),
    }
}

fn pack() -> Result<()> {
    let linux = fs::read_to_string(LOCK)?;
    archive("linux", vec![linux.clone().into_bytes()], |to| {
        for part in parse(&linux)? {
            add_package(&fetch(&part)?, to).with_context(|| part.name.clone())?;
        }
        Ok(())
    })?;

    let games = Path::new(GAMES);
    let list = fs::read(games.join("list.json"))?;
    fs::create_dir_all(Path::new(ASSETS).join(GAMES))?;
    fs::write(Path::new(ASSETS).join(GAMES).join("list.json"), &list)?;
    let parts = parse(&fs::read_to_string(games.join("lock"))?)?;
    for game in serde_json::from_slice::<Vec<serde_json::Value>>(&list)? {
        let id = game["id"].to_string();
        let parts: Vec<_> = parts.iter().filter(|it| it.name.starts_with(&format!("Games/{id}/"))).collect();
        let settings = files(&games.join(&id))?;
        let mut made_from = vec![format!("{parts:?}").into_bytes()];
        made_from.extend(contents(&settings)?);
        archive(&format!("{GAMES}/{id}"), made_from, |to| {
            let folder = Path::new(".runtime/unpacked").join(&id);
            let _ = fs::remove_dir_all(&folder);
            for part in parts {
                let place = folder.join(&part.name).with_file_name("");
                fs::create_dir_all(&place)?;
                let mut unpack = Command::new("7z");
                unpack.args(["x", "-y"]).arg(format!("-o{}", place.display())).arg(fetch(part)?);
                let status = unpack.stdout(Stdio::null()).status().context("7z unpacks the games: is it installed?")?;
                ensure!(status.success(), "7z can't unpack {}", part.name);
            }
            for (root, files) in [(&folder, files(&folder)?), (&games.join(&id), settings)] {
                for file in files {
                    add(to, file.strip_prefix(root)?, 0o644, &fs::read(&file)?)?;
                }
            }
            Ok(())
        })?;
    }

    make("manual", contents(&files(Path::new(SITE))?)?, || {
        for run in [&["install", "--frozen-lockfile"][..], &["build", "--out-dir", "../.runtime/assets/manual"]] {
            let mut pnpm = Command::new("pnpm");
            pnpm.args(run).current_dir(SITE).env("IN_APP", "1").stdout(Stdio::null());
            let status = pnpm.status().context("pnpm builds the manual: is it installed?")?;
            ensure!(status.success(), "pnpm can't {} the manual", run[0]);
        }
        // The pages have copies of their pictures.
        Ok(fs::remove_dir_all(Path::new(ASSETS).join("manual/img"))?)
    })
}

/// Runs `fill`, unless it already did for the same.
fn make(name: &str, mut made_from: Vec<Vec<u8>>, fill: impl FnOnce() -> Result<()>) -> Result<()> {
    made_from.push(include_bytes!("pack.rs").to_vec());
    let id = hash(&made_from.concat()[..])?;
    let stamp = PathBuf::from(format!("{ASSETS}/{name}.id"));
    if fs::read_to_string(&stamp).is_ok_and(|it| it == id) {
        return Ok(());
    }
    eprintln!("packing {name}");
    fs::create_dir_all(stamp.parent().unwrap())?;
    let _ = fs::remove_file(&stamp);
    fill()?;
    Ok(fs::write(stamp, id)?)
}

/// The app reads the `.id` of an archive as well, to see whether it has something older.
fn archive(name: &str, made_from: Vec<Vec<u8>>, fill: impl FnOnce(&mut Archive) -> Result<()>) -> Result<()> {
    make(name, made_from, || {
        let stream = MtStreamBuilder::new().preset(8).threads(4).encoder()?;
        let file = File::create(format!("{ASSETS}/{name}.tar.xz"))?;
        let mut archive = tar::Builder::new(XzEncoder::new_stream(file, stream));
        fill(&mut archive)?;
        archive.into_inner()?.finish()?;
        Ok(())
    })
}

fn add(to: &mut Archive, path: &Path, mode: u32, data: &[u8]) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_mode(mode);
    header.set_size(data.len() as u64);
    Ok(to.append_data(&mut header, path, data)?)
}

/// The names and the insides of files.
fn contents(files: &[PathBuf]) -> Result<Vec<Vec<u8>>> {
    let read = |file: &PathBuf| Ok([file.to_string_lossy().into_owned().into_bytes(), fs::read(file)?]);
    Ok(files.iter().map(read).collect::<Result<Vec<_>>>()?.concat())
}

/// All in a folder and those in it, without hidden ones such as `.DS_Store` and what pnpm makes.
fn files(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut entries = fs::read_dir(folder)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|it| it.file_name());
    let is_made = |name: &str| name.starts_with('.') || ["node_modules", "build"].contains(&name);
    for entry in entries.iter().filter(|it| !is_made(&it.file_name().to_string_lossy())) {
        match entry.file_type()?.is_dir() {
            true => found.extend(files(&entry.path())?),
            false => found.push(entry.path()),
        }
    }
    Ok(found)
}

fn get(url: &str, range: Option<(u64, u64)>) -> Result<(u64, Vec<u8>)> {
    let mut request = ureq::get(url);
    if let Some((from, size)) = range {
        request = request.header("Range", format!("bytes={from}-{}", from + size - 1));
    }
    let mut answer = request.call().with_context(|| url.to_owned())?;
    let total = answer.headers().get("content-range").and_then(|it| it.to_str().ok());
    let total = total.and_then(|it| it.rsplit('/').next()?.parse().ok()).unwrap_or(0);
    let mut data = Vec::new();
    answer.body_mut().as_reader().read_to_end(&mut data)?;
    Ok((total, data))
}

/// Downloads it once to know its hash.
fn pin(name: String, size: u64, offset: u64, urls: Vec<String>) -> Result<Part> {
    let path = Path::new(CACHE).join(&name);
    if !path.metadata().is_ok_and(|it| it.len() == size) {
        eprintln!("downloading {name}");
        fs::write(&path, get(&urls[0], Some((offset, size)))?.1)?;
    }
    let sha256 = hash(File::open(&path)?)?;
    Ok(Part { name, size, sha256, offset, urls })
}

type Fields = HashMap<String, String>;

fn packages(index: &str) -> BTreeMap<String, Fields> {
    let blocks = index.split("\n\n").map(|block| {
        let lines = block.lines().filter(|it| !it.starts_with(' '));
        let fields = lines.filter_map(|it| it.split_once(": "));
        fields.map(|(name, value)| (name.to_owned(), value.to_owned())).collect::<Fields>()
    });
    blocks.filter_map(|it| Some((it.get("Package")?.clone(), it))).collect()
}

/// The names in a list of dependencies, each with its alternatives.
fn names(list: &str) -> impl Iterator<Item = Vec<&str>> {
    list.split(',').filter(|it| !it.trim().is_empty()).map(|it| {
        it.split('|').map(|it| it.trim().split([' ', ':']).next().unwrap_or_default()).collect()
    })
}

fn lock() -> Result<()> {
    fs::create_dir_all(CACHE)?;
    let base_size = get(BASE, Some((0, 1)))?.0;
    let mut parts = vec![pin("debian.tar.gz".into(), base_size, 0, vec![BASE.into()])?];

    let mut status = String::new();
    let base = flate2::read::GzDecoder::new(File::open(Path::new(CACHE).join("debian.tar.gz"))?);
    for entry in tar::Archive::new(base).entries()? {
        let mut entry = entry?;
        if entry.path()?.ends_with("var/lib/dpkg/status") {
            entry.read_to_string(&mut status)?;
        }
    }
    let installed = packages(&status);
    let index = get(&format!("{SNAPSHOT}/dists/trixie/main/binary-arm64/Packages.xz"), None)?.1;
    let mut text = String::new();
    xz2::read::XzDecoder::new(&index[..]).read_to_string(&mut text)?;
    let all = packages(&text);
    let mut wanted: Vec<&str> = PACKAGES.to_vec();
    let mut chosen = BTreeMap::new();
    while let Some(name) = wanted.pop() {
        if installed.contains_key(name) || chosen.contains_key(name) {
            continue;
        }
        let package = all.get(name).with_context(|| format!("Debian has no {name}"))?;
        chosen.insert(name, package);
        for key in ["Depends", "Pre-Depends"] {
            for names in names(package.get(key).map_or("", |it| it)) {
                if !names.iter().any(|it| installed.contains_key(*it) || chosen.contains_key(it)) {
                    wanted.push(names[0]);
                }
            }
        }
    }
    for (name, package) in chosen {
        let path = &package["Filename"];
        let urls = [DEBIAN, SNAPSHOT].map(|it| format!("{it}/{path}"));
        let part = pin(format!("{name}.deb"), package["Size"].parse()?, 0, urls.into())?;
        ensure!(part.sha256 == package["SHA256"], "{name} is not what Debian has");
        parts.push(part);
    }

    // Not compressed, so that only what is needed of it can be downloaded.
    let mut at = 0;
    loop {
        let header = get(HANGOVER, Some((at, 512)))?.1;
        let text = |from: usize, to: usize| String::from_utf8_lossy(&header[from..to]).trim_matches(['\0', ' ']).to_owned();
        let name = text(0, 100);
        if name.is_empty() {
            break;
        }
        let size = u64::from_str_radix(&text(124, 136), 8)?;
        let file = name.rsplit('/').next().unwrap_or_default();
        if let Some(it) = HANGOVER_PARTS.iter().find(|it| file.starts_with(*it)) {
            parts.push(pin(format!("{}.deb", it.trim_end_matches('_')), size, at + 512, vec![HANGOVER.into()])?);
        }
        at += 512 + size.next_multiple_of(512);
    }

    let mut out = String::from("# Made by `cargo run --bin pack lock`.\n# name, size, sha256, offset, addresses\n");
    for part in &parts {
        out += &format!("{} {} {} {} {}\n", part.name, part.size, part.sha256, part.offset, part.urls.join(" "));
    }
    fs::write(LOCK, out)?;
    eprintln!("{} parts, {} MB", parts.len(), parts.iter().map(|it| it.size).sum::<u64>() / 1_000_000);
    Ok(())
}

#[derive(Debug)]
struct Part {
    name: String,
    size: u64,
    sha256: String,
    /// Where it starts in what the addresses point to, as some are inside of a bigger archive.
    offset: u64,
    /// The same file, in the order to try them.
    urls: Vec<String>,
}

fn parse(lock: &str) -> Result<Vec<Part>> {
    let lines = lock.lines().filter(|it| !it.is_empty() && !it.starts_with('#'));
    lines
        .map(|line| {
            let mut words = line.split_whitespace();
            let mut next = || words.next().with_context(|| format!("in the lock: {line}"));
            Ok(Part {
                name: next()?.into(),
                size: next()?.parse()?,
                sha256: next()?.into(),
                offset: next()?.parse()?,
                urls: words.map(Into::into).collect(),
            })
        })
        .collect()
}

fn hash(mut from: impl Read) -> Result<String> {
    let mut hasher = Sha256::new();
    io::copy(&mut from, &mut hasher)?;
    Ok(hasher.finalize().iter().map(|it| format!("{it:02x}")).collect())
}

/// From an earlier time, or from the web.
fn fetch(part: &Part) -> Result<PathBuf> {
    let file = Path::new(CACHE).join(part.name.replace('/', "_"));
    if file.metadata().is_ok_and(|it| it.len() == part.size) {
        return Ok(file);
    }
    eprintln!("downloading {}", part.name);
    fs::create_dir_all(CACHE)?;
    let mut answer = Err(anyhow::anyhow!("{} has no address", part.name));
    for url in &part.urls {
        answer = get(url, Some((part.offset, part.size)));
        if answer.is_ok() {
            break;
        }
    }
    let data = answer?.1;
    ensure!(hash(&data[..])? == part.sha256, "{} is not the expected file", part.name);
    fs::write(&file, data)?;
    Ok(file)
}

/// Adds the files of a package of Debian, or of an archive of a whole system.
fn add_package(package: &Path, to: &mut Archive) -> Result<()> {
    let file = io::BufReader::new(File::open(package)?);
    if package.extension().is_some_and(|it| it == "deb") {
        let (kind, data) = deb_data(file)?;
        ensure!(kind == "data.tar.xz", "an unknown {kind}");
        add_tar(xz2::read::XzDecoder::new(data), to)
    } else {
        add_tar(flate2::read::GzDecoder::new(file), to)
    }
}

fn add_tar(from: impl Read, to: &mut Archive) -> Result<()> {
    let relative = |it: PathBuf| it.strip_prefix("./").map(Path::to_owned).unwrap_or(it);
    for entry in tar::Archive::new(from).entries()? {
        let mut entry = entry?;
        let path = relative(entry.path()?.into_owned());
        let text = path.to_string_lossy().into_owned();
        if text.is_empty() || !is_wanted(&text) {
            continue;
        }
        let kind = entry.header().entry_type();
        if kind.is_file() {
            let mut data = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut data)?;
            if text.contains("-windows/") {
                pe::strip(&mut data);
            }
            add(to, &path, entry.header().mode()?, &data)?;
            continue;
        }
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_mode(entry.header().mode()?);
        header.set_size(0);
        match entry.link_name()? {
            Some(link) if kind.is_hard_link() => to.append_link(&mut header, &path, relative(link.into_owned()))?,
            Some(link) => to.append_link(&mut header, &path, link)?,
            None if kind.is_dir() => to.append_data(&mut header, &path, io::empty())?,
            None => {}
        }
    }
    Ok(())
}

/// A package is an `ar` archive, with the files in its last member.
fn deb_data(mut file: impl Read + Seek) -> Result<(String, impl Read)> {
    let mut magic = [0; 8];
    file.read_exact(&mut magic)?;
    ensure!(&magic == b"!<arch>\n", "not a package");
    loop {
        let mut header = [0; 60];
        file.read_exact(&mut header).context("a package without files")?;
        let text = |range| Ok::<_, anyhow::Error>(std::str::from_utf8(&header[range])?.trim());
        let name = text(0..16)?.trim_end_matches('/').to_owned();
        let size: u64 = text(48..58)?.parse()?;
        if name.starts_with("data.tar") {
            return Ok((name, file.take(size)));
        }
        file.seek(SeekFrom::Current((size + size % 2) as i64))?;
    }
}

/// What no game needs: more than half of the packages is for developers.
fn is_wanted(path: &str) -> bool {
    const FOLDERS: [&str; 9] = [
        "usr/include/",
        "usr/share/man/",
        "usr/share/doc/",
        "usr/share/info/",
        "usr/share/locale/",
        "usr/share/lintian/",
        "usr/share/bug/",
        "var/cache/",
        "var/lib/dpkg/info/",
    ];
    const FILES: [&str; 14] = [
        "winedbg.exe", "winsqlite3.dll", "winegstreamer.dll", "winegstreamer.so", "vidreszr.dll",
        "msvproc.dll", "colorcnv.dll", "sane.ds", "sane.so", "gphoto2.ds", "gphoto2.so",
        "widl", "winemaker", "winegcc",
    ];
    let name = path.rsplit('/').next().unwrap_or(path);
    // Who wrote it, and under which licence, has to come along.
    let is_dropped = FOLDERS.iter().any(|it| path.starts_with(it)) && name != "copyright";
    !is_dropped && !FILES.contains(&name) && !name.ends_with(".a")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_locks() {
        for part in [include_str!("linux.lock"), include_str!("../../games/lock")].into_iter().flat_map(|it| parse(it).unwrap()) {
            assert_eq!(part.sha256.len(), 64, "{}", part.name);
            assert!(part.size > 0 && !part.urls.is_empty(), "{}", part.name);
            assert!(part.urls.iter().all(|it| it.starts_with("https://")), "{}", part.name);
        }
    }

    #[test]
    fn leaves_out_what_no_game_needs() {
        assert!(is_wanted("usr/lib/wine/i386-windows/ddraw.dll"));
        assert!(!is_wanted("usr/lib/wine/i386-windows/libddraw.a"));
        assert!(!is_wanted("usr/include/wine/windows/ddraw.h"));
        assert!(is_wanted("usr/share/doc/hangover-wine/copyright"));
    }
}
