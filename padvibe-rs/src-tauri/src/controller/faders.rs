//! Mixer faders: a fader's `volume` is a fader position that overwrites its linked pads'.

use std::time::{SystemTime, UNIX_EPOCH};

use super::pads::clean_name;
use super::*;

impl Controller {
    /// An epoch-ms id no bank or fader uses yet.
    pub(super) fn new_id(&self) -> String {
        let mut ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        while self.groups.iter().any(|g| g.id == ms.to_string()) || self.faders.iter().any(|f| f.id == ms.to_string()) {
            ms += 1;
        }
        ms.to_string()
    }

    fn fader_mut(&mut self, id: &str) -> CtlResult<&mut Fader> {
        self.faders.iter_mut().find(|f| f.id == id).ok_or(CtlError::InvalidIndex)
    }

    /// Returns the new fader's id; it starts at unity.
    pub fn add_fader(&mut self, name: String) -> CtlResult<String> {
        let name = clean_name(name)?;
        let id = self.new_id();
        self.faders.push(Fader { id: id.clone(), name, volume: 1.0, midi_cc: None });
        self.save_fader(&id);
        self.dirty = true;
        Ok(id)
    }

    pub fn rename_fader(&mut self, id: &str, name: String) -> CtlResult {
        self.fader_mut(id)?;
        let name = clean_name(name)?;
        self.fader_mut(id)?.name = name;
        self.save_fader(id);
        self.dirty = true;
        Ok(())
    }

    pub fn set_fader_midi(&mut self, id: &str, cc: Option<i64>) -> CtlResult {
        self.fader_mut(id)?.midi_cc = cc;
        self.save_fader(id);
        self.dirty = true;
        Ok(())
    }

    /// Unlinks its pads (they keep their volume) and removes it.
    pub fn delete_fader(&mut self, id: &str) -> CtlResult {
        self.fader_mut(id)?;
        self.saved("a fader", self.storage.delete_fader(id));
        self.faders.retain(|f| f.id != id);
        self.fader_saves.remove(id);
        for pad in self.groups.iter_mut().flat_map(|g| &mut g.pads) {
            if pad.fader_id.as_deref() == Some(id) {
                pad.fader_id = None;
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// `v` is a position (clamped to 0..=1) written to the fader and every linked pad in every
    /// bank, applied live and saved (throttled like pad volumes).
    pub fn update_fader_volume(&mut self, idx: usize, v: f64) -> CtlResult {
        let v = finite(v)?.clamp(0.0, 1.0);
        let f = self.faders.get_mut(idx).ok_or(CtlError::InvalidIndex)?;
        f.volume = v;
        let id = f.id.clone();
        let mut linked = Vec::new();
        for (b, g) in self.groups.iter_mut().enumerate() {
            for (i, pad) in g.pads.iter_mut().enumerate() {
                if pad.fader_id.as_deref() == Some(id.as_str()) {
                    pad.volume = v;
                    if let (true, Some(path)) = (b == self.active, &pad.path) {
                        self.engine.set_volume(path, gain(v));
                    }
                    linked.push((b, i));
                }
            }
        }
        for (b, i) in linked {
            self.save_volume(b, i);
        }
        if self.fader_saves.entry(id.clone()).or_default().hit(self.clock.now()) {
            self.save_fader(&id);
        }
        self.dirty = true;
        Ok(())
    }

    /// Links pad `i` to a fader (the pad takes the fader's volume, live) or unlinks it (None).
    pub fn assign_pad_fader(&mut self, i: usize, fader: Option<String>) -> CtlResult {
        self.pad(i)?;
        let volume = match &fader {
            Some(id) => Some(self.fader_mut(id)?.volume),
            None => None,
        };
        let pad = self.edit_pad(i, |p| {
            p.fader_id = fader;
            p.volume = volume.unwrap_or(p.volume);
        })?;
        if let (Some(v), Some(path)) = (volume, &pad.path) {
            self.engine.set_volume(path, gain(v));
        }
        Ok(())
    }
}
