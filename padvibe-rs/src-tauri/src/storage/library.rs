//! The app-managed audio library (`<appsupport>/pads_audio/`): picked files are
//! copied in, and only files inside it are ever deleted.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Orphans younger than this are kept in case they are mid-assignment.
const MIN_PRUNE_AGE: Duration = Duration::from_secs(10 * 60);

pub struct Library {
    pub dir: PathBuf,
}

impl Library {
    pub fn new(dir: PathBuf) -> Library {
        Library { dir }
    }

    /// Copies `src` into the library and returns the new path. A name collision
    /// becomes `name_<epoch_ms>.ext`.
    pub fn import(&self, src: &Path) -> io::Result<PathBuf> {
        let base = src
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "source has no file name"))?;
        if !src.is_file() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "source file not found"));
        }
        std::fs::create_dir_all(&self.dir)?;

        let mut dst = self.dir.join(base);
        if dst.exists() {
            let stem = Path::new(base).file_stem().unwrap_or(base);
            let ext = Path::new(base).extension();
            let mut ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
            loop {
                let mut name = stem.to_os_string();
                name.push(format!("_{ms}"));
                if let Some(ext) = ext {
                    name.push(".");
                    name.push(ext);
                }
                dst = self.dir.join(name);
                if !dst.exists() {
                    break;
                }
                ms += 1; // two imports in the same millisecond
            }
        }
        std::fs::copy(src, &dst)?;
        Ok(dst)
    }

    /// True when `p` is the library directory or lies within it (the file need not exist).
    pub fn is_inside(&self, p: &Path) -> bool {
        norm(p).starts_with(norm(&self.dir))
    }

    /// Deletes a library file no one references. Returns whether a file was deleted.
    pub fn remove_if_unreferenced(&self, p: &Path, referenced: &HashSet<PathBuf>) -> io::Result<bool> {
        if !self.is_inside(p) || referenced.iter().any(|r| norm(r) == norm(p)) {
            return Ok(false);
        }
        match std::fs::remove_file(norm(p)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Deletes unreferenced library files last modified at least 10 minutes before `now`.
    /// Does nothing unless some referenced path is a library file (a safety net against
    /// wiping the library when the pad list failed to load). Returns the number deleted.
    pub fn prune(&self, referenced: &HashSet<PathBuf>, now: SystemTime) -> io::Result<usize> {
        let referenced: HashSet<PathBuf> = referenced.iter().map(|r| norm(r)).collect();
        if !referenced.iter().any(|r| self.is_inside(r)) {
            return Ok(0);
        }
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e),
        };
        let mut deleted = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || referenced.contains(&norm(&path)) {
                continue;
            }
            // ponytail: a file whose age or deletion fails is skipped, retried next prune
            let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else { continue };
            if now.duration_since(modified).unwrap_or_default() < MIN_PRUNE_AGE {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                deleted += 1;
            }
        }
        Ok(deleted)
    }

    /// The library file with the same basename as a missing path, if any.
    pub fn relocate(&self, missing: &Path) -> Option<PathBuf> {
        let candidate = self.dir.join(missing.file_name()?);
        candidate.is_file().then_some(candidate)
    }
}

/// Absolute-as-possible form for comparing paths: `.`/`..` resolved lexically, then symlinks
/// (e.g. macOS `/var` -> `/private/var`) resolved on the file or, if it is gone, its parent.
fn norm(p: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            c => clean.push(c.as_os_str()),
        }
    }
    if let Ok(real) = clean.canonicalize() {
        return real;
    }
    match (clean.parent().and_then(|d| d.canonicalize().ok()), clean.file_name().map(OsStr::to_owned)) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => clean,
    }
}
