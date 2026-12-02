//! Pad settings, and adding and removing pads.

use super::*;
use crate::model::{FilterType, PadKind, PadMoveMode, PlayMode, DEFAULT_PAD_COLOR, MAX_FADE_MS};

/// Longest pad, bank or fader name, in characters.
const MAX_NAME: usize = 120;

/// The shortest trim region.
const MIN_TRIM: f64 = 0.05;

/// An empty slot for `move_pad`: no file, a sample pad, still named `Pad <n>`.
fn is_blank(p: &Pad) -> bool {
    p.path.is_none()
        && p.kind == PadKind::Sample
        && is_default_name(&p.name)
}

/// Still the generated `Pad <n>`: the user has not named it.
pub(super) fn is_default_name(name: &str) -> bool {
    name.strip_prefix("Pad ").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The pad name for a file: its stem, without the `_<epoch_ms>` a library name collision adds.
pub(super) fn name_from_file(path: &std::path::Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy();
    let stem = match stem.rsplit_once('_') {
        Some((base, ms)) if ms.len() >= 13 && ms.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => &stem,
    };
    clean_name(stem.chars().take(MAX_NAME).collect()).ok()
}

/// Trimmed and capped at `MAX_NAME` characters; empty is an error.
pub(super) fn clean_name(name: String) -> CtlResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CtlError::EmptyName);
    }
    Ok(name.chars().take(MAX_NAME).collect())
}

impl Controller {
    /// Edits pad `i` of the active bank, saves it and marks the state dirty; returns the result.
    pub(super) fn edit_pad(&mut self, i: usize, f: impl FnOnce(&mut Pad)) -> CtlResult<Pad> {
        let pad = self.groups[self.active].pads.get_mut(i).ok_or(CtlError::InvalidIndex)?;
        f(pad);
        let pad = pad.clone();
        self.save_pad(self.active, i);
        self.dirty = true;
        Ok(pad)
    }

    pub fn rename_pad(&mut self, i: usize, name: String) -> CtlResult {
        self.pad(i)?;
        let name = clean_name(name)?;
        self.edit_pad(i, |p| p.name = name).map(drop)
    }

    /// Applies live to a playing voice.
    pub fn set_pad_looping(&mut self, i: usize, on: bool) -> CtlResult {
        if let Some(path) = self.edit_pad(i, |p| p.is_looping = on)?.path {
            self.engine.set_looping(&path, on);
        }
        Ok(())
    }

    /// A playing pad leaves (or joins) the master timer at once.
    pub fn set_pad_background(&mut self, i: usize, on: bool) -> CtlResult {
        if let Some(path) = self.edit_pad(i, |p| p.is_background = on)?.path {
            if let Some(t) = self.tracks.get_mut(&path) {
                t.background = on;
            }
        }
        Ok(())
    }

    /// Stored as the uppercase key label; unique (case-insensitively) within the active bank.
    pub fn set_pad_shortcut(&mut self, i: usize, key: Option<String>) -> CtlResult {
        self.pad(i)?;
        let key = key.map(|k| k.trim().to_uppercase()).filter(|k| !k.is_empty());
        if let Some(k) = &key {
            let taken = self.groups[self.active].pads.iter().enumerate().find(|(j, p)| {
                *j != i && p.keyboard_shortcut.as_deref().is_some_and(|s| s.to_uppercase() == *k)
            });
            if let Some((_, p)) = taken {
                return Err(CtlError::ShortcutTaken { key: k.clone(), pad: p.name.clone() });
            }
        }
        self.edit_pad(i, |p| p.keyboard_shortcut = key).map(drop)
    }

    /// `id` is a MIDI Trigger ID; None clears it.
    pub fn set_pad_midi(&mut self, i: usize, id: Option<i64>) -> CtlResult {
        self.edit_pad(i, |p| p.midi_note = id).map(drop)
    }

    /// `hz` must be finite and within 20..=20000. Applies live to a playing voice.
    pub fn set_pad_filter(&mut self, i: usize, t: FilterType, hz: f64) -> CtlResult {
        if !(20.0..=20000.0).contains(&finite(hz)?) {
            return Err(CtlError::InvalidValue);
        }
        if let Some(path) = self.edit_pad(i, |p| (p.filter_type, p.filter_frequency) = (t, hz))?.path {
            self.engine.set_filter(&path, t, hz as f32);
        }
        Ok(())
    }

    /// Appends an empty `Pad <n>` (a background pad when `background`) to the active bank and
    /// returns its index.
    pub fn add_pad(&mut self, background: bool) -> usize {
        let pads = &mut self.groups[self.active].pads;
        pads.push(Pad { is_background: background, ..Pad::empty(pads.len() + 1) });
        self.save_group(self.active);
        self.dirty = true;
        self.groups[self.active].pads.len() - 1
    }

    /// Stops the pad if it plays, removes it (later pads shift up) and frees its library copy
    /// when no other pad uses it. A bank keeps at least one pad.
    pub fn remove_pad(&mut self, i: usize) -> CtlResult {
        self.pad(i)?;
        if self.groups[self.active].pads.len() == 1 {
            return Err(CtlError::LastPad);
        }
        self.stop_pad(i)?;
        let pad = self.groups[self.active].pads.remove(i);
        let a = self.active;
        let shift = |b: usize, p: usize| match (b == a, p.cmp(&i)) {
            (true, std::cmp::Ordering::Equal) => None,
            (true, std::cmp::Ordering::Greater) => Some((b, p - 1)),
            _ => Some((b, p)),
        };
        reindex(&mut self.volume_saves, shift);
        reindex(&mut self.pending_outputs, shift);
        self.save_group(self.active);
        if let Some(path) = pad.path {
            self.release(&path);
        }
        self.dirty = true;
        Ok(())
    }

    /// What a trigger does while the pad plays (see `play_pad`).
    pub fn set_pad_play_mode(&mut self, i: usize, mode: PlayMode) -> CtlResult {
        self.edit_pad(i, |p| p.play_mode = mode).map(drop)
    }

    /// Clamped to 0..=10000 ms. Used from the pad's next start (or stop).
    pub fn set_pad_fades(&mut self, i: usize, fade_in_ms: u32, fade_out_ms: u32) -> CtlResult {
        self.edit_pad(i, |p| (p.fade_in_ms, p.fade_out_ms) = (fade_in_ms.min(MAX_FADE_MS), fade_out_ms.min(MAX_FADE_MS)))
            .map(drop)
    }

    /// 1..=8, or None for no group.
    pub fn set_pad_choke(&mut self, i: usize, group: Option<u8>) -> CtlResult {
        if group.is_some_and(|g| !(1..=8).contains(&g)) {
            return Err(CtlError::InvalidValue);
        }
        self.edit_pad(i, |p| p.choke_group = group).map(drop)
    }

    /// A pad made `stopAll` stops and drops its file (a `stopAll` pad has none).
    pub fn set_pad_kind(&mut self, i: usize, kind: PadKind) -> CtlResult {
        let mut old = None;
        if kind == PadKind::StopAll {
            self.stop_pad(i)?;
        }
        self.edit_pad(i, |p| {
            p.kind = kind;
            if kind == PadKind::StopAll {
                old = p.path.take();
            }
        })?;
        if let Some(old) = old {
            self.release(&old);
        }
        Ok(())
    }

    /// Absolute file seconds: `start >= 0`; `end` (None = end of file) more than 50 ms after
    /// `start` and within the file once its length is known (after it has played without a trim
    /// end). A pad without a file has no trim. Takes effect on the pad's next start, not on a
    /// voice that is playing.
    pub fn set_pad_trim(&mut self, i: usize, start: f64, end: Option<f64>) -> CtlResult {
        let Some(path) = self.pad(i)?.path.clone() else { return Err(CtlError::InvalidTrim) };
        let file = self.tracks.get(&path).and_then(|t| t.file_duration);
        let region_end = end.or(file).unwrap_or(f64::INFINITY);
        let ok = start.is_finite()
            && start >= 0.0
            && end.is_none_or(|e| e.is_finite())
            && region_end > start + MIN_TRIM
            && file.is_none_or(|f| region_end <= f);
        if !ok {
            return Err(CtlError::InvalidTrim);
        }
        self.edit_pad(i, |p| (p.trim_start, p.trim_end) = (start, end)).map(drop)
    }

    /// Step 1 of "Detect trim": the pad's file and an engine handle. The shell runs
    /// `engine.analyze_silence(&path)` OUTSIDE the controller lock (it decodes and can take
    /// seconds), then calls `apply_detected_trim` with the same `path`.
    pub fn trim_analysis_target(&self, i: usize) -> CtlResult<(String, EngineHandle)> {
        let path = self.pad(i)?.path.clone().ok_or(CtlError::InvalidValue)?;
        Ok((path, self.engine.clone()))
    }

    /// Step 2 of "Detect trim": sets the trim to the analysis result `(first, last)` and returns
    /// it as `(trim_start, trim_end)`. Refused when pad `i` no longer holds `path`.
    pub fn apply_detected_trim(&mut self, i: usize, path: &str, first: f64, last: f64) -> CtlResult<(f64, Option<f64>)> {
        if self.pad(i)?.path.as_deref() != Some(path) {
            return Err(CtlError::InvalidValue);
        }
        self.set_pad_trim(i, first, Some(last))?;
        Ok((first, Some(last)))
    }

    pub fn set_pad_follow(&mut self, i: usize, on: bool) -> CtlResult {
        self.edit_pad(i, |p| p.follow_next = on).map(drop)
    }

    /// ARGB (0..=0xFFFFFFFF); None stores the default colour (as loading a NULL colour does).
    pub fn set_pad_color(&mut self, i: usize, color: Option<i64>) -> CtlResult {
        if color.is_some_and(|c| !(0..=0xFFFF_FFFF).contains(&c)) {
            return Err(CtlError::InvalidValue);
        }
        self.edit_pad(i, |p| p.color = Some(color.unwrap_or(DEFAULT_PAD_COLOR))).map(drop)
    }

    /// Within the active bank. `Swap` exchanges the pads (shortcut and MIDI trigger included);
    /// `Move` into an empty pad moves it and leaves an empty `Pad <from+1>` behind, into an
    /// occupied pad it swaps; `Copy` overwrites `to` with `from`'s settings and file (shared, not
    /// copied in the library) without its shortcut and MIDI trigger. Playing voices keep playing
    /// (state is by path); per-index bookkeeping follows the pads.
    pub fn move_pad(&mut self, from: usize, to: usize, mode: PadMoveMode) -> CtlResult {
        let a = self.active;
        let n = self.groups[a].pads.len();
        if from >= n || to >= n {
            return Err(CtlError::InvalidIndex);
        }
        if from == to {
            return Err(CtlError::InvalidValue);
        }
        let pads = &mut self.groups[a].pads;
        if mode == PadMoveMode::Copy {
            let copy = Pad { keyboard_shortcut: None, midi_note: None, ..pads[from].clone() };
            let old = std::mem::replace(&mut pads[to], copy).path;
            self.pending_outputs.remove(&(a, to));
            self.save_pad(a, to);
            if let Some(old) = old {
                self.release(&old);
            }
            self.dirty = true;
            return Ok(());
        }
        let into_blank = mode == PadMoveMode::Move && is_blank(&pads[to]);
        pads.swap(from, to);
        if into_blank {
            pads[from].name = format!("Pad {}", from + 1);
        }
        let swap = |p: usize| if p == from { to } else if p == to { from } else { p };
        reindex(&mut self.volume_saves, |b, p| Some((b, if b == a { swap(p) } else { p })));
        reindex(&mut self.pending_outputs, |b, p| Some((b, if b == a { swap(p) } else { p })));
        for t in self.tracks.values_mut() {
            t.pad = swap(t.pad);
        }
        self.follow_visited = self.follow_visited.iter().map(|&p| swap(p)).collect();
        self.save_group(a);
        self.dirty = true;
        Ok(())
    }
}
