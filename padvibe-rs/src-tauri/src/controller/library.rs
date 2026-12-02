//! Files on pads and the app's audio library (`pads_audio`): assign, clear, release, sanitize.

use std::collections::HashSet;
use std::path::PathBuf;

use super::*;

const AUDIO_EXTENSIONS: [&str; 4] = ["mp3", "wav", "ogg", "flac"];

fn path_string(p: &Path) -> String {
    // ponytail: lossy for non-UTF-8 paths (macOS paths are UTF-8); the pad model stores strings.
    p.to_string_lossy().into_owned()
}

/// mp3, wav, ogg or flac by extension (any case).
pub fn is_supported_audio(p: &Path) -> bool {
    p.extension().is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

impl Controller {
    /// The app's audio library; the loaded bank is sanitized against it at once.
    pub fn set_library(&mut self, library: Library) {
        self.library = Some(library);
        self.sanitize_current_bank();
        self.preload_all();
    }

    /// Validates mp3/wav/ogg/flac, copies the file into the library (a library file is used in
    /// place) and frees the replaced file if no pad uses it any more.
    ///
    /// Contract for the app shell: call `Library::import` BEFORE taking the controller lock and
    /// pass the returned library path, so a large copy never blocks other commands; the copy made
    /// here is only a fallback. `sanitize_current_bank` still copies under the lock, but only for
    /// old out-of-library paths, once per path.
    pub fn assign_file(&mut self, i: usize, src: &Path) -> CtlResult {
        if self.pad(i)?.kind == crate::model::PadKind::StopAll {
            return Err(CtlError::StopAllPad);
        }
        let name = file_name(&path_string(src));
        if !is_supported_audio(src) {
            return Err(CtlError::UnsupportedFile(name));
        }
        if !src.is_file() {
            return Err(CtlError::MissingFile(name));
        }
        let path = path_string(&self.import(src));
        let mut old = None;
        let file_title = super::pads::name_from_file(Path::new(&path));
        self.edit_pad(i, |p| {
            old = p.path.replace(path.clone());
            if let Some(title) = file_title.filter(|_| super::pads::is_default_name(&p.name)) {
                p.name = title;
            }
        })?;
        if let Some(old) = old.filter(|o| *o != path) {
            self.release(&old);
        }
        self.preload_all();
        Ok(())
    }

    /// Stops the pad's path and resets the pad, keeping its name and color.
    pub fn clear_pad(&mut self, i: usize) -> CtlResult {
        self.stop_pad(i)?;
        let old = self.groups[self.active].pads[i].path.clone();
        self.edit_pad(i, |p| {
            *p = Pad { name: std::mem::take(&mut p.name), color: p.color, is_background: p.is_background, ..Pad::default() }
        })?;
        if let Some(old) = old {
            self.release(&old);
        }
        Ok(())
    }

    /// Copies `src` into the library unless it is already there; a failed copy uses it in place.
    fn import(&self, src: &Path) -> PathBuf {
        match &self.library {
            Some(lib) if !lib.is_inside(src) => lib.import(src).unwrap_or_else(|e| {
                tracing::warn!(error = %e, src = %src.display(), "copy into the library failed; using the file in place");
                src.to_path_buf()
            }),
            _ => src.to_path_buf(),
        }
    }

    /// Once no pad uses `path`: stops and evicts it, forgets its bookkeeping and deletes its
    /// library copy (files outside the library are never deleted).
    pub(super) fn release(&mut self, path: &str) {
        if self.is_referenced(path) {
            return;
        }
        self.engine.unload(path);
        self.tracks.remove(path);
        let Some(lib) = &self.library else { return };
        let referenced: HashSet<PathBuf> =
            self.groups.iter().flat_map(|g| &g.pads).filter_map(|p| p.path.as_ref().map(PathBuf::from)).collect();
        if let Err(e) = lib.remove_if_unreferenced(Path::new(path), &referenced) {
            tracing::warn!(error = %e, %path, "deleting a library file failed");
        }
    }

    /// For the active bank: a missing file is relocated by basename in the library or cleared;
    /// a file outside the library is copied in. Runs on load and on tab switch.
    pub fn sanitize_current_bank(&mut self) {
        let Some(lib) = &self.library else { return };
        let copied = &mut self.imported;
        let mut changed = Vec::new();
        for (i, pad) in self.groups[self.active].pads.iter().enumerate() {
            let Some(old) = &pad.path else { continue };
            let p = Path::new(old);
            let new = if !p.exists() {
                lib.relocate(p).map(|n| path_string(&n))
            } else if !lib.is_inside(p) {
                // A copy made earlier (for another bank) is reused while it still exists.
                match copied.get(old).filter(|c| Path::new(c).is_file()) {
                    Some(c) => Some(c.clone()),
                    None => match lib.import(p) {
                        Ok(n) => {
                            let n = path_string(&n);
                            copied.insert(old.clone(), n.clone());
                            Some(n)
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, path = %old, "copy into the library failed; keeping the original");
                            Some(old.clone())
                        }
                    },
                }
            } else {
                continue;
            };
            if new.as_ref() != Some(old) {
                tracing::info!(path = %old, new = ?new, "sanitized a pad path");
                changed.push((i, old.clone(), new));
            }
        }
        for (i, old, new) in changed {
            self.groups[self.active].pads[i].path = new;
            self.save_pad(self.active, i);
            self.forget_if_unreferenced(&old);
            self.dirty = true;
        }
    }

    /// Warms the engine's decode cache in the background: the active bank first, then every other
    /// bank and the decks' files (deduplicated and bounded by the cache budget in the engine).
    pub fn preload_all(&mut self) {
        let active = self.groups[self.active].pads.iter();
        let others = self.groups.iter().enumerate().filter(|(b, _)| *b != self.active).flat_map(|(_, g)| &g.pads);
        let mut seen = HashSet::new();
        let paths: Vec<String> = active
            .chain(others)
            .filter_map(|p| p.path.clone())
            .chain(self.deck_paths())
            .filter(|p| seen.insert(p.clone()))
            .collect();
        self.engine.preload(paths);
    }
}
