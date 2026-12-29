//! Unpacks what comes in the app: a small Linux with Wine, and some games. `src/bin/pack.rs` puts
//! the archives together.

use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context, Result};

/// A `.tar.xz`. `progress` gets how much of it was read so far, in bytes.
pub fn unpack(archive: impl Read, root: &Path, progress: impl FnMut(usize)) -> Result<()> {
    let archive = Watched { from: archive, read: 0, progress };
    let archive = xz2::bufread::XzDecoder::new(io::BufReader::with_capacity(1 << 18, archive));
    let mut archive = tar::Archive::new(archive);
    let mut links = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let is_inside = path.is_relative() && !path.iter().any(|it| it == "..");
        ensure!(is_inside, "a path out of the root: {}", path.display());
        let place = inside(root, &path)?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            fs::create_dir_all(&place).with_context(|| format!("{}", place.display()))?;
            continue;
        }
        if let Some(parent) = place.parent() {
            fs::create_dir_all(parent)?;
        }
        if place.symlink_metadata().is_ok_and(|it| !it.is_dir()) {
            fs::remove_file(&place)?;
        }
        if kind.is_symlink() {
            let to = entry.link_name()?.context("a link to nothing")?;
            symlink(to, &place).with_context(|| format!("{}", place.display()))?;
        } else if kind.is_hard_link() {
            links.push((entry.link_name()?.context("a link to nothing")?.into_owned(), place));
        } else if kind.is_file() {
            io::copy(&mut entry, &mut File::create(&place)?)?;
            let mode = entry.header().mode()? & 0o777 | 0o600;
            fs::set_permissions(&place, fs::Permissions::from_mode(mode))?;
        }
    }
    // Android's apps can't make hard links.
    for (to, place) in links {
        let to = inside(root, &to)?;
        if to.exists() {
            fs::copy(to, place)?;
        }
    }
    Ok(())
}

struct Watched<R, F> {
    from: R,
    read: usize,
    progress: F,
}

impl<R: Read, F: FnMut(usize)> Read for Watched<R, F> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let new = self.from.read(buffer)?;
        self.read += new;
        (self.progress)(self.read);
        Ok(new)
    }
}

/// Where a path of the archive is, with the links in the root followed as its programs would.
fn inside(root: &Path, path: &Path) -> Result<PathBuf> {
    let mut parts: Vec<_> = path.components().rev().map(|it| it.as_os_str().to_owned()).collect();
    let mut now = PathBuf::new();
    let mut follows = 0;
    while let Some(part) = parts.pop() {
        if part == ".." {
            now.pop();
            continue;
        }
        if part == "." || part == "/" {
            continue;
        }
        let next = now.join(&part);
        // The last one is what is replaced.
        if !parts.is_empty() {
            if let Ok(to) = fs::read_link(root.join(&next)) {
                follows += 1;
                ensure!(follows < 40, "links in a circle at {}", next.display());
                if to.is_absolute() {
                    now = PathBuf::new();
                }
                parts.extend(to.components().rev().map(|it| it.as_os_str().to_owned()));
                continue;
            }
        }
        now = next;
    }
    Ok(root.join(now))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_links_only_inside() {
        let root = std::env::temp_dir().join(format!("localarcade-{}", std::process::id()));
        fs::create_dir_all(root.join("usr/lib")).unwrap();
        symlink("usr/lib", root.join("lib")).unwrap();
        symlink("/usr", root.join("abs")).unwrap();
        symlink("../../../..", root.join("up")).unwrap();
        let at = |path: &str| inside(&root, Path::new(path)).unwrap();
        assert_eq!(at("lib/a.so"), root.join("usr/lib/a.so"));
        assert_eq!(at("abs/lib/a.so"), root.join("usr/lib/a.so"));
        assert_eq!(at("up/etc/passwd"), root.join("etc/passwd"));
        assert_eq!(at("lib"), root.join("lib"));
        fs::remove_dir_all(root).unwrap();
    }
}
