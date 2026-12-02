//! Pad settings, and adding and removing pads.

use super::*;
use crate::model::FilterType;

/// Longest pad, bank or fader name, in characters.
const MAX_NAME: usize = 120;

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
}
