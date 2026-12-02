//! Output device choices: the global device (debounced 400 ms) and per-pad devices (300 ms).
//! A playing pad that changes device restarts there, keeping its volume, loop, routing,
//! background flag and position.

use super::*;

const GLOBAL_DEVICE_DEBOUNCE: Duration = Duration::from_millis(400);
const PAD_DEVICE_DEBOUNCE: Duration = Duration::from_millis(300);
const DEVICES_RESET: &str = "Per-pad audio devices were reset; choose them again in Pad settings";

impl Controller {
    /// `n` is `OpenReport::reset_pad_devices`; a positive count shows one notice, once.
    pub fn set_upgrade_report(&mut self, reset_pad_devices: usize) {
        if reset_pad_devices > 0 && !self.upgrade_notice_sent {
            self.upgrade_notice_sent = true;
            self.emitter.notice(DEVICES_RESET);
        }
    }

    /// Lists the output devices again; `tick` picks up a changed list.
    pub fn refresh_audio_devices(&mut self) {
        self.engine.refresh_devices();
    }

    /// The device for pads that follow the default (None: the system default). Applied by
    /// `tick` once no other choice came for 400 ms. Choosing the current device does nothing
    /// (and cancels a pending change).
    pub fn select_global_device(&mut self, name: Option<String>) {
        self.pending_device =
            (name != self.settings.selected_audio_device_name).then(|| (name, self.clock.now()));
    }

    /// Same device: the channels apply now. Another device: applied by `tick` once no other
    /// choice for this pad came for 300 ms, and it resets the channels (they belong to a device).
    pub fn set_pad_output(&mut self, i: usize, device: Option<String>, channels: Option<Vec<u32>>) -> CtlResult {
        let key = (self.active, i);
        if self.pad(i)?.device_name == device {
            self.pending_outputs.remove(&key);
            let pad = self.edit_pad(i, |p| p.output_channels = channels)?;
            self.restart_if_playing(&pad);
        } else {
            // ponytail: channels sent with a device change are dropped; the UI picks them after.
            self.pending_outputs.insert(key, (device, self.clock.now()));
        }
        Ok(())
    }

    /// Applies the debounced choices that are due (all of them when `force`).
    pub(super) fn apply_device_changes(&mut self, now: Instant, force: bool) {
        if let Some((name, at)) = self.pending_device.clone() {
            if force || now.saturating_duration_since(at) >= GLOBAL_DEVICE_DEBOUNCE {
                self.pending_device = None;
                self.apply_global_device(name);
            }
        }
        let due: Vec<_> = self
            .pending_outputs
            .iter()
            .filter(|(_, (_, at))| force || now.saturating_duration_since(*at) >= PAD_DEVICE_DEBOUNCE)
            .map(|(k, (d, _))| (*k, d.clone()))
            .collect();
        for ((bank, i), device) in due {
            self.pending_outputs.remove(&(bank, i));
            let Some(pad) = self.groups.get_mut(bank).and_then(|g| g.pads.get_mut(i)) else { continue };
            pad.device_name = device;
            pad.device_id = None; // names are the identity
            pad.output_channels = None;
            let pad = pad.clone();
            self.save_pad(bank, i);
            if bank == self.active {
                self.restart_if_playing(&pad);
            }
            self.dirty = true;
        }
    }

    fn apply_global_device(&mut self, name: Option<String>) {
        self.engine.select_device(name.clone());
        // The channel pair belongs to the old device.
        let _ = self.set_setting("mainChannels", "");
        self.settings.selected_audio_device_id =
            name.as_ref().and_then(|n| self.devices.iter().find(|d| d.name == *n)).map(|d| d.id);
        self.settings.selected_audio_device_name = name;
        self.saved("settings", self.storage.save_settings(&self.settings));
        let followers: Vec<Pad> =
            self.groups[self.active].pads.iter().filter(|p| p.device_name.is_none() && p.path.is_some()).cloned().collect();
        for pad in followers {
            self.restart_if_playing(&pad);
        }
        self.dirty = true;
    }

    /// A playing path stops and starts again with `pad`'s settings at the voice's cursor.
    // ponytail: also how a routing change reaches a playing voice; the engine has no live routing command.
    fn restart_if_playing(&mut self, pad: &Pad) {
        let Some(path) = &pad.path else { return };
        let Some(Phase::Playing { voice }) = self.tracks.get(path).map(|t| t.phase) else { return };
        let at = self.engine.snapshot().voices.iter().find(|v| v.voice == voice).map(|v| v.position_s);
        let at = at.unwrap_or_else(|| self.tracks[path].position);
        self.engine.stop_path(path);
        self.start_voice(path.clone(), pad, at);
    }
}
