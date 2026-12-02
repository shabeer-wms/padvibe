//! Pad playback, volumes, engine events and the tick (moved verbatim from `controller.rs`).

use super::*;

impl Controller {
    // ---- pads ----

    pub(super) fn pad(&self, i: usize) -> CtlResult<&Pad> {
        self.groups[self.active].pads.get(i).ok_or(CtlError::InvalidIndex)
    }

    pub fn pad_state(&self, i: usize) -> CtlResult<PadState> {
        Ok(self.state_of(self.pad(i)?))
    }

    pub(super) fn state_of(&self, pad: &Pad) -> PadState {
        let Some(path) = &pad.path else { return PadState::Empty };
        match self.tracks.get(path).map(|t| t.phase) {
            None | Some(Phase::Stopped) => PadState::Stopped,
            Some(Phase::Starting { .. }) => PadState::Starting,
            Some(Phase::Playing { .. }) => PadState::Playing,
            Some(Phase::Paused) => PadState::Paused,
        }
    }

    /// Trigger: starts a stopped or paused path, pauses a playing one, ignores a starting one.
    pub fn play_pad(&mut self, i: usize) -> CtlResult {
        let pad = self.pad(i)?.clone();
        let now = self.clock.now();
        if self.switch_guard_until.is_some_and(|t| now < t) {
            return Ok(());
        }
        let Some(path) = pad.path.clone() else { return Ok(()) };
        match self.tracks.get(&path).map(|t| t.phase).unwrap_or_default() {
            Phase::Starting { .. } => return Ok(()),
            Phase::Playing { voice } => {
                // Pause: the cursor is corrected by the `VoiceFinished` this stop produces. No stat
                // here: a file that vanished while playing from the cache must still pause.
                self.engine.stop_path(&path);
                let at = self.engine.snapshot().voices.iter().find(|v| v.voice == voice).map(|v| v.position_s);
                let t = self.tracks.get_mut(&path).expect("a playing path is tracked");
                if let Some(at) = at {
                    t.position = at;
                }
                t.phase = Phase::Paused;
            }
            Phase::Stopped | Phase::Paused => {
                if !Path::new(&path).exists() {
                    tracing::warn!(%path, "pad file is missing; clearing the pad's path");
                    self.groups[self.active].pads[i].path = None;
                    self.save_pad(self.active, i);
                    self.forget_if_unreferenced(&path);
                    self.dirty = true;
                    return Ok(());
                }
                let start = self.tracks.get(&path).map_or(0.0, |t| t.position);
                self.start_voice(path, &pad, start);
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// Sends a play for `path` with the pad's settings and marks it `Starting`.
    pub(super) fn start_voice(&mut self, path: String, pad: &Pad, start_seconds: f64) {
        let voice = self.engine.play(PlayRequest {
            path: path.clone(),
            device_name: pad.device_name.clone(),
            volume: gain(pad.volume),
            looping: pad.is_looping,
            output_channels: pad.output_channels.clone(),
            filter_type: pad.filter_type,
            filter_hz: pad.filter_frequency as f32,
            start_seconds,
            ..Default::default()
        });
        let t = self.tracks.entry(path).or_default();
        t.outstanding += 1;
        t.background = pad.is_background;
        t.position = start_seconds;
        t.phase = Phase::Starting { voice, since: self.clock.now() };
        self.dirty = true;
    }

    /// Stops every voice of the pad's path and forgets its stored cursor.
    pub fn stop_pad(&mut self, i: usize) -> CtlResult {
        let Some(path) = self.pad(i)?.path.clone() else { return Ok(()) };
        self.engine.stop_path(&path);
        if let Some(t) = self.tracks.get_mut(&path) {
            t.phase = Phase::Stopped;
            t.position = 0.0;
        }
        self.dirty = true;
        Ok(())
    }

    pub fn stop_all(&mut self) {
        self.engine.stop_all();
        for t in self.tracks.values_mut() {
            t.phase = Phase::Stopped;
            t.position = 0.0;
        }
        self.dirty = true;
    }

    /// `fraction` of the duration, clamped to 0..=1.
    pub fn seek_pad(&mut self, i: usize, fraction: f64) -> CtlResult {
        let fraction = finite(fraction)?.clamp(0.0, 1.0);
        let Some(path) = self.pad(i)?.path.clone() else { return Ok(()) };
        let duration = self.tracks.get(&path).map_or(0.0, |t| t.duration);
        self.seek_to(&path, fraction * duration);
        Ok(())
    }

    /// Moves the cursor by `seconds` (the UI's ±5 s), clamped to the file.
    pub fn skip_pad(&mut self, i: usize, seconds: f64) -> CtlResult {
        let seconds = finite(seconds)?;
        let Some(path) = self.pad(i)?.path.clone() else { return Ok(()) };
        let (position, duration) = self.tracks.get(&path).map_or((0.0, 0.0), |t| (t.position, t.duration));
        self.seek_to(&path, (position + seconds).min(duration).max(0.0));
        Ok(())
    }

    pub fn restart_pad(&mut self, i: usize) -> CtlResult {
        let Some(path) = self.pad(i)?.path.clone() else { return Ok(()) };
        self.seek_to(&path, 0.0);
        Ok(())
    }

    /// A playing path seeks its voice; a stopped or paused one stores the cursor for its next play.
    pub(super) fn seek_to(&mut self, path: &str, seconds: f64) {
        let t = self.tracks.entry(path.to_string()).or_default();
        match t.phase {
            Phase::Starting { .. } => return,
            Phase::Playing { .. } => self.engine.seek_path(path, seconds),
            Phase::Stopped | Phase::Paused => {}
        }
        t.position = seconds;
        self.dirty = true;
    }

    /// Stops all audio and shows bank `i` (sanitized); plays are ignored for the next 100 ms.
    pub fn switch_tab(&mut self, i: usize) -> CtlResult {
        if i >= self.groups.len() {
            return Err(CtlError::InvalidIndex);
        }
        self.stop_all();
        self.active = i;
        self.switch_guard_until = Some(self.clock.now() + SWITCH_GUARD);
        self.sanitize_current_bank();
        self.predecode_current_bank();
        Ok(())
    }

    // ---- volumes ----

    /// `v` is a fader position (clamped to 0..=1); applied live and saved (throttled).
    pub fn update_pad_volume(&mut self, i: usize, v: f64) -> CtlResult {
        let v = finite(v)?.clamp(0.0, 1.0);
        let pad = self.groups[self.active].pads.get_mut(i).ok_or(CtlError::InvalidIndex)?;
        pad.volume = v;
        if let Some(path) = &pad.path {
            self.engine.set_volume(path, gain(v));
        }
        self.save_volume(self.active, i);
        self.dirty = true;
        Ok(())
    }

    /// Not persisted (resets to 1.0 at startup, as before).
    pub fn update_master_volume(&mut self, v: f64) -> CtlResult {
        let v = finite(v)?.clamp(0.0, 1.0);
        self.master_volume = v;
        self.engine.set_master_volume(gain(v));
        self.dirty = true;
        Ok(())
    }

    pub(super) fn save_volume(&mut self, bank: usize, i: usize) {
        let now = self.clock.now();
        if self.volume_saves.entry((bank, i)).or_default().hit(now) {
            self.save_pad(bank, i);
        }
    }

    /// Writes the pending throttled saves that are due (all of them when `force`).
    pub(super) fn flush_volume_saves(&mut self, now: Instant, force: bool) {
        let due: Vec<(usize, usize)> =
            self.volume_saves.iter_mut().filter_map(|(k, s)| s.due(now, force).then_some(*k)).collect();
        for (bank, i) in due {
            self.save_pad(bank, i);
        }
        let due: Vec<String> =
            self.fader_saves.iter_mut().filter_map(|(id, s)| s.due(now, force).then(|| id.clone())).collect();
        for id in due {
            self.save_fader(&id);
        }
    }

    /// A failed write is logged and shown, never silently lost.
    pub(super) fn saved(&self, what: &str, r: Result<(), StorageError>) {
        if let Err(e) = r {
            tracing::error!(error = %e, "saving {what} failed");
            self.emitter.notice(&format!("Could not save: {e}"));
        }
    }

    pub(super) fn save_pad(&self, bank: usize, i: usize) {
        let Some(g) = self.groups.get(bank) else { return };
        let Some(pad) = g.pads.get(i) else { return };
        self.saved("a pad", self.storage.save_pad(&g.id, i, pad));
    }

    /// The bank row and all its pads (removed pads' rows go too).
    pub(super) fn save_group(&self, bank: usize) {
        let Some(g) = self.groups.get(bank) else { return };
        self.saved("a bank", self.storage.save_group(g, bank));
    }

    pub(super) fn save_fader(&self, id: &str) {
        let Some(f) = self.faders.iter().find(|f| f.id == id) else { return };
        self.saved("a fader", self.storage.save_fader(f));
    }

    /// Persists every throttled volume and applies every debounced device choice now (the app
    /// calls this on shutdown).
    pub fn flush_pending(&mut self) {
        let now = self.clock.now();
        self.flush_volume_saves(now, true);
        self.apply_device_changes(now, true);
    }

    /// Plays the engine will never answer (it died or failed) must not keep a later start waiting.
    pub(super) fn forget_outstanding(&mut self) {
        for t in self.tracks.values_mut() {
            t.outstanding = 0;
        }
    }

    pub(super) fn is_referenced(&self, path: &str) -> bool {
        self.groups.iter().flat_map(|g| &g.pads).any(|p| p.path.as_deref() == Some(path))
    }

    /// Drops a stopped path's bookkeeping once no pad uses it (keeps `tracks` bounded).
    pub(super) fn forget_if_unreferenced(&mut self, path: &str) {
        if !self.is_referenced(path) && self.tracks.get(path).is_some_and(|t| t.phase == Phase::Stopped) {
            self.tracks.remove(path);
        }
    }

    /// Test hook: paths with playback bookkeeping.
    #[doc(hidden)]
    pub fn tracked_paths(&self) -> usize {
        self.tracks.len()
    }

    // ---- engine events and the tick ----

    pub fn handle_engine_event(&mut self, e: EngineEvent) {
        match e {
            EngineEvent::VoiceStarted { voice, path, duration_s } => {
                tracing::info!(voice, %path, duration_s, "VoiceStarted");
                self.engine_error = None;
                let t = self.tracks.entry(path).or_default();
                t.outstanding = t.outstanding.saturating_sub(1);
                // A start we already gave up on (expired or stopped) is ignored: its stop is queued.
                if matches!(t.phase, Phase::Starting { voice: v, .. } if v == voice) {
                    t.phase = Phase::Playing { voice };
                    t.duration = duration_s;
                }
            }
            EngineEvent::VoiceFinished { voice, path, position_s, ended } => {
                tracing::info!(voice, %path, position_s, ended, "VoiceFinished");
                let Some(t) = self.tracks.get_mut(&path) else { return };
                match t.phase {
                    // Ended just as it was paused: it is over, not paused at its end.
                    Phase::Paused if ended => {
                        t.phase = Phase::Stopped;
                        t.position = 0.0;
                    }
                    Phase::Paused => t.position = position_s,
                    Phase::Playing { voice: v } if v == voice => {
                        t.phase = Phase::Stopped;
                        t.position = 0.0;
                        if !ended {
                            tracing::warn!(%path, "voice stopped by the engine");
                        }
                    }
                    _ => return,
                }
            }
            EngineEvent::PlayFailed { path, reason } => {
                // A path no pad tracks (released meanwhile) gets no entry: the map stays bounded.
                if let Some(t) = self.tracks.get_mut(&path) {
                    t.outstanding = t.outstanding.saturating_sub(1);
                    if matches!(t.phase, Phase::Starting { .. }) && t.outstanding == 0 {
                        t.phase = Phase::Stopped;
                    }
                }
                // A dead engine fails every play; its one `EngineError` notice already says so.
                if reason != STOPPED_BEFORE_START && !self.engine.snapshot().engine_dead {
                    tracing::warn!(%path, %reason, "play failed");
                    self.emitter.notice(&format!("Could not play {}: {reason}", file_name(&path)));
                }
            }
            EngineEvent::DevicesChanged => {} // `tick` compares the device list
            EngineEvent::EngineError(message) => {
                self.forget_outstanding();
                self.emitter.notice(&message);
                self.engine_error = Some(message);
            }
            EngineEvent::Wedged => {
                let message = "Audio device stopped responding".to_string();
                self.emitter.notice(&message);
                self.engine_error = Some(message);
            }
        }
        self.dirty = true;
    }

    /// Drains engine events, expires stale starts, saves throttled volumes, refreshes positions
    /// from the engine and emits `state`/`transport` per the coalescing policy.
    pub fn tick(&mut self) {
        while let Ok(e) = self.events.try_recv() {
            self.handle_engine_event(e);
        }
        let now = self.clock.now();
        self.tick_midi(now);
        self.expire_starts(now);
        self.flush_volume_saves(now, false);
        self.apply_device_changes(now, false);
        self.refresh_from_engine();
        self.flush(now);
    }

    pub(super) fn expire_starts(&mut self, now: Instant) {
        let mut expired = false;
        for (path, t) in &mut self.tracks {
            if let Phase::Starting { since, .. } = t.phase {
                if now.saturating_duration_since(since) >= STARTING_EXPIRY {
                    tracing::warn!(%path, "no voice confirmation within 2 s; cancelling the start");
                    self.engine.stop_path(path); // a later trigger cannot stack a second voice
                    t.phase = Phase::Stopped;
                    expired = true;
                }
            }
        }
        if expired {
            self.emitter.notice(SLOW_DEVICE);
            self.dirty = true;
        }
    }

    pub(super) fn refresh_from_engine(&mut self) {
        let snap = self.engine.snapshot();
        if snap.engine_dead && !self.engine_dead {
            self.engine_dead = true;
            self.forget_outstanding();
            for t in self.tracks.values_mut() {
                if matches!(t.phase, Phase::Starting { .. } | Phase::Playing { .. }) {
                    t.phase = Phase::Stopped;
                }
            }
            self.dirty = true;
        }
        for v in &snap.voices {
            if let Some(t) = self.tracks.get_mut(&v.path) {
                if t.phase == (Phase::Playing { voice: v.voice }) {
                    t.position = v.position_s;
                    t.duration = v.duration_s;
                }
            }
        }
        self.voices = snap.voices;
        self.levels = snap.levels.into();
        let devices = self.engine.devices();
        if devices != self.devices {
            self.devices = devices;
            self.dirty = true;
        }
    }

    pub(super) fn flush(&mut self, now: Instant) {
        if self.dirty && since(now, self.last_state) >= STATE_EVERY {
            self.dirty = false;
            self.last_state = Some(now);
            self.emitter.state(&self.state_snapshot());
        }
        let active = !self.voices.is_empty()
            || self.tracks.values().any(|t| matches!(t.phase, Phase::Starting { .. } | Phase::Playing { .. }));
        if (active && since(now, self.last_transport) >= TRANSPORT_EVERY) || (!active && self.was_active) {
            self.last_transport = Some(now);
            self.emitter.transport(&self.transport_snapshot());
        }
        self.was_active = active;
    }
}
