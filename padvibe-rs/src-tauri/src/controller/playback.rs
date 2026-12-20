//! Pad playback, volumes, engine events and the tick (moved verbatim from `controller.rs`).

use super::*;
use crate::model::{PadKind, PlayMode};

/// The fade-out of a panic stop and of a `stopAll` pad.
const PANIC_FADE_MS: u32 = 800;
/// A second panic press within this window hard-stops.
const PANIC_WINDOW: Duration = Duration::from_secs(2);
/// A choke never cuts a peer faster than this.
const MIN_CHOKE_FADE_MS: u32 = 60;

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

    /// Trigger (click, key down, MIDI). A stopped or paused pad starts (a paused one where it
    /// was); a starting one ignores it; a playing one follows its play mode: `toggle` pauses,
    /// `restart` starts again from the trim start, `stop` stops, `ignore` and `hold` do nothing.
    /// The pad's fade-out applies to the pause and the stops. A `stopAll` pad fades out everything.
    pub fn play_pad(&mut self, i: usize) -> CtlResult {
        let pad = self.pad(i)?.clone();
        if self.switch_guard_until.is_some_and(|t| self.clock.now() < t) {
            return Ok(());
        }
        if pad.kind == PadKind::StopAll {
            self.stop_all_fade();
            return Ok(());
        }
        let Some(path) = pad.path.clone() else { return Ok(()) };
        match self.tracks.get(&path).map(|t| t.phase).unwrap_or_default() {
            Phase::Starting { .. } => return Ok(()),
            Phase::Playing { voice } => match pad.play_mode {
                PlayMode::Toggle => self.pause(&path, voice, pad.fade_out_ms),
                PlayMode::Restart => {
                    self.stop_path_fading(&path, pad.fade_out_ms);
                    self.follow_visited.clear();
                    self.start_pad(i, true);
                }
                PlayMode::Stop => self.stop_track(&path, pad.fade_out_ms),
                PlayMode::Ignore | PlayMode::Hold => return Ok(()),
            },
            Phase::Stopped | Phase::Paused => {
                self.follow_visited.clear();
                self.start_pad(i, false);
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// Trigger released (key up, MIDI note-off): a `hold` pad that is starting or playing stops
    /// with its fade-out. Anything else is a no-op.
    pub fn release_pad(&mut self, i: usize) -> CtlResult {
        let pad = self.pad(i)?.clone();
        let Some(path) = pad.path.filter(|_| pad.play_mode == PlayMode::Hold) else { return Ok(()) };
        if matches!(self.tracks.get(&path).map(|t| t.phase), Some(Phase::Starting { .. } | Phase::Playing { .. })) {
            self.stop_track(&path, pad.fade_out_ms);
        }
        Ok(())
    }

    /// Shift+click / Shift+key: (re)starts the pad from its trim start whatever its play mode or
    /// stored cursor; the old voice stops (with the pad's fade-out). A starting pad ignores it.
    pub fn restart_pad_forced(&mut self, i: usize) -> CtlResult {
        let pad = self.pad(i)?.clone();
        if self.switch_guard_until.is_some_and(|t| self.clock.now() < t) {
            return Ok(());
        }
        if pad.kind == PadKind::StopAll {
            self.stop_all_fade();
            return Ok(());
        }
        let Some(path) = pad.path.clone() else { return Ok(()) };
        match self.tracks.get(&path).map(|t| t.phase).unwrap_or_default() {
            Phase::Starting { .. } => return Ok(()),
            Phase::Playing { .. } => self.stop_path_fading(&path, pad.fade_out_ms),
            Phase::Stopped | Phase::Paused => {}
        }
        self.follow_visited.clear();
        self.start_pad(i, true);
        Ok(())
    }

    /// Pauses a playing path; the cursor is corrected by the `VoiceFinished` this produces (with
    /// a fade, the position where the fade started). No stat here: a file that vanished while
    /// playing from the cache must still pause.
    fn pause(&mut self, path: &str, voice: u64, fade_ms: u32) {
        self.stop_path_fading(path, fade_ms);
        let at = self.engine.snapshot().voices.iter().find(|v| v.voice == voice).map(|v| v.position_s);
        let t = self.tracks.get_mut(path).expect("a playing path is tracked");
        if let Some(at) = at {
            t.position = at;
        }
        t.phase = Phase::Paused;
    }

    /// Starts pad `i` of the active bank: from its trim start, or from the stored cursor (clamped
    /// into the region by `start_voice`). A missing file clears the pad's path instead.
    pub(super) fn start_pad(&mut self, i: usize, from_start: bool) {
        let pad = self.groups[self.active].pads[i].clone();
        let Some(path) = pad.path.clone() else { return };
        if !Path::new(&path).exists() {
            tracing::warn!(%path, "pad file is missing; clearing the pad's path");
            self.groups[self.active].pads[i].path = None;
            self.save_pad(self.active, i);
            self.forget_if_unreferenced(&path);
            self.dirty = true;
            return;
        }
        let start = if from_start { pad.trim_start } else { self.tracks.get(&path).map_or(0.0, |t| t.position) };
        self.start_voice(path.clone(), &pad, start);
        if pad.send_program {
            self.set_now_playing(&pad.name);
        }
        self.tracks.get_mut(&path).expect("just started").pad = i;
        self.follow_visited.insert(i);
    }

    /// Chokes the pad's group, then sends a play for `path` with the pad's settings (trim region,
    /// fades) and marks it `Starting`. `start_seconds` (absolute) is clamped into the region.
    pub(super) fn start_voice(&mut self, path: String, pad: &Pad, start_seconds: f64) {
        let mut start = start_seconds.max(pad.trim_start);
        if pad.trim_end.is_some_and(|e| start >= e) {
            start = pad.trim_start;
        }
        self.choke_peers(pad, &path);
        let voice = self.engine.play(PlayRequest {
            path: path.clone(),
            device_name: pad.device_name.clone(),
            volume: gain(pad.volume),
            looping: pad.is_looping,
            output_channels: pad.output_channels.clone(),
            filter_type: pad.filter_type,
            filter_hz: pad.filter_frequency as f32,
            start_seconds: start,
            end_seconds: pad.trim_end,
            fade_in_ms: pad.fade_in_ms,
            fade_out_ms: pad.fade_out_ms,
            to_program: pad.send_program,
            program_gain: gain(pad.program_volume),
            ..Default::default()
        });
        let t = self.tracks.entry(path).or_default();
        t.outstanding += 1;
        t.background = pad.is_background;
        t.position = start;
        t.open_end = pad.trim_end.is_none();
        t.phase = Phase::Starting { voice, since: self.clock.now() };
        self.dirty = true;
    }

    /// Every other starting or playing path of the pad's choke group (active bank) fades out with
    /// its own pad's fade-out (at least 60 ms). Pads sharing `path` are never choked.
    fn choke_peers(&mut self, pad: &Pad, path: &str) {
        let Some(g) = pad.choke_group else { return };
        let peers: Vec<(String, u32)> = self.groups[self.active]
            .pads
            .iter()
            .filter(|p| p.choke_group == Some(g))
            .filter_map(|p| Some((p.path.clone().filter(|q| q != path)?, p.fade_out_ms.max(MIN_CHOKE_FADE_MS))))
            .collect();
        for (peer, ms) in peers {
            if matches!(self.tracks.get(&peer).map(|t| t.phase), Some(Phase::Starting { .. } | Phase::Playing { .. })) {
                self.stop_track(&peer, ms);
            }
        }
    }

    /// Fades the path's voices out over `fade_ms`, or stops them at once when it is 0.
    fn stop_path_fading(&self, path: &str, fade_ms: u32) {
        if fade_ms > 0 {
            self.engine.fade_out_path(path, fade_ms);
        } else {
            self.engine.stop_path(path);
        }
    }

    /// Stops a path (fading per `fade_ms`) and forgets its stored cursor.
    fn stop_track(&mut self, path: &str, fade_ms: u32) {
        self.stop_path_fading(path, fade_ms);
        if let Some(t) = self.tracks.get_mut(path) {
            t.phase = Phase::Stopped;
            t.position = 0.0;
        }
        self.dirty = true;
    }

    /// Stops every voice of the pad's path (with the pad's fade-out) and forgets its stored cursor.
    pub fn stop_pad(&mut self, i: usize) -> CtlResult {
        let pad = self.pad(i)?;
        let fade_ms = pad.fade_out_ms;
        let Some(path) = pad.path.clone() else { return Ok(()) };
        self.stop_track(&path, fade_ms);
        Ok(())
    }

    /// Immediate (the `Stop all` button and the second panic press).
    pub fn stop_all(&mut self) {
        self.engine.stop_all();
        self.forget_all_cursors();
    }

    /// Stops every pad voice at once but leaves deck voices (possibly on air) playing.
    pub fn stop_pads(&mut self) {
        let decks = self.deck_paths();
        let paths: Vec<String> = self.tracks.keys().filter(|p| !decks.contains(p)).cloned().collect();
        for p in &paths {
            self.engine.stop_path(p);
        }
        for (p, t) in self.tracks.iter_mut() {
            if !decks.contains(p) {
                t.phase = Phase::Stopped;
                t.position = 0.0;
            }
        }
        self.dirty = true;
    }

    /// Fades every voice out over 800 ms (a `stopAll` pad).
    pub fn stop_all_fade(&mut self) {
        self.engine.fade_out_all(PANIC_FADE_MS);
        self.forget_all_cursors();
    }

    fn forget_all_cursors(&mut self) {
        for t in self.tracks.values_mut() {
            t.phase = Phase::Stopped;
            t.position = 0.0;
        }
        self.dirty = true;
    }

    /// Esc: the first press fades everything out over 800 ms; another press within 2 s (by the
    /// controller clock) stops everything at once.
    pub fn panic_stop(&mut self) {
        let now = self.clock.now();
        if self.panic_at.is_some_and(|t| now.saturating_duration_since(t) < PANIC_WINDOW) {
            self.panic_at = None;
            self.stop_all();
        } else {
            self.panic_at = Some(now);
            self.stop_all_fade();
        }
    }

    /// Natural end of the pad that started `path` (`from`): with `followNext`, the next pad by
    /// index that has a file and is a sample pad starts from its trim start (no wrap). A pad the
    /// chain already started since the last user trigger, or one already playing, ends the chain.
    fn follow(&mut self, path: &str, from: usize) {
        let pads = &self.groups[self.active].pads;
        if !pads.get(from).is_some_and(|p| p.follow_next && p.path.as_deref() == Some(path)) {
            return;
        }
        let Some(next) = (from + 1..pads.len()).find(|&j| pads[j].path.is_some() && pads[j].kind == PadKind::Sample) else {
            return;
        };
        if self.follow_visited.contains(&next) {
            tracing::warn!(next, "follow-next loop; stopping the chain");
            return;
        }
        let next_path = pads[next].path.clone().expect("found with a path");
        if matches!(self.tracks.get(&next_path).map(|t| t.phase), Some(Phase::Starting { .. } | Phase::Playing { .. })) {
            return;
        }
        self.start_pad(next, true);
    }

    /// `fraction` (clamped to 0..=1) of the trim region.
    pub fn seek_pad(&mut self, i: usize, fraction: f64) -> CtlResult {
        let fraction = finite(fraction)?.clamp(0.0, 1.0);
        let pad = self.pad(i)?;
        let start = pad.trim_start;
        let Some(path) = pad.path.clone() else { return Ok(()) };
        let duration = self.tracks.get(&path).map_or(0.0, |t| t.duration);
        self.seek_to(&path, start + fraction * (duration - start).max(0.0));
        Ok(())
    }

    /// Moves the cursor by `seconds` (the UI's ±5 s), clamped to the trim region.
    pub fn skip_pad(&mut self, i: usize, seconds: f64) -> CtlResult {
        let seconds = finite(seconds)?;
        let pad = self.pad(i)?;
        let start = pad.trim_start;
        let Some(path) = pad.path.clone() else { return Ok(()) };
        let (position, duration) = self.tracks.get(&path).map_or((0.0, 0.0), |t| (t.position, t.duration));
        self.seek_to(&path, (position + seconds).min(duration).max(start));
        Ok(())
    }

    /// Back to the trim start.
    pub fn restart_pad(&mut self, i: usize) -> CtlResult {
        let pad = self.pad(i)?;
        let start = pad.trim_start;
        let Some(path) = pad.path.clone() else { return Ok(()) };
        self.seek_to(&path, start);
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
        self.stop_pads();
        self.active = i;
        self.switch_guard_until = Some(self.clock.now() + SWITCH_GUARD);
        self.sanitize_current_bank();
        self.preload_all();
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
        if self.deck_event(&e) {
            return;
        }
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
                    if t.open_end {
                        t.file_duration = Some(duration_s);
                    }
                }
            }
            EngineEvent::VoiceFinished { voice, path, position_s, ended } => {
                tracing::info!(voice, %path, position_s, ended, "VoiceFinished");
                let Some(t) = self.tracks.get_mut(&path) else { return };
                let mut follow_from = None;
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
                        if ended {
                            follow_from = Some(t.pad);
                        } else {
                            tracing::warn!(%path, "voice stopped by the engine");
                        }
                    }
                    _ => return,
                }
                // Only a natural end follows: stops, fades, chokes and panics report `ended: false`.
                if let Some(from) = follow_from {
                    self.follow(&path, from);
                }
            }
            // Waiting for its decode, not for the device: the 2 s window opens once it is done
            // (a decode stuck past the grace still expires).
            EngineEvent::Decoding { voice, path } => self.open_start_window(voice, &path, DECODE_GRACE),
            EngineEvent::Decoded { voice, path } => self.open_start_window(voice, &path, Duration::ZERO),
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
            EngineEvent::ProgramTapReady { .. } => self.program_tap_ready(),
            EngineEvent::OutputRate(r) => {
                self.output_rate = Some(r);
                self.dirty = true;
            }
            EngineEvent::InputStatus { .. } => {} // the status comes with the snapshot's input meters
            EngineEvent::Notice(message) => self.emitter.notice(&message),
        }
        self.dirty = true;
    }

    /// Restarts the confirmation window of the start `voice` of `path`, `extra` from now.
    fn open_start_window(&mut self, voice: u64, path: &str, extra: Duration) {
        let at = self.clock.now() + extra;
        if let Some(Phase::Starting { voice: v, since }) = self.tracks.get_mut(path).map(|t| &mut t.phase) {
            if *v == voice {
                *since = at;
            }
        }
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
        self.tick_decks(now);
        self.tick_broadcast(now);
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
        self.broadcast_meters(snap.program_peak, &snap.inputs);
        self.voices = snap.voices;
        self.levels = snap.levels.into();
        let devices = self.engine.devices();
        if devices != self.devices {
            self.devices = devices;
            self.dirty = true;
        }
    }

    pub(super) fn flush(&mut self, now: Instant) {
        let mut state_sent = false;
        if self.dirty && since(now, self.last_state) >= STATE_EVERY {
            self.dirty = false;
            self.last_state = Some(now);
            self.emitter.state(&self.state_snapshot());
            state_sent = true;
        }
        let active = !self.voices.is_empty()
            || self.tracks.values().any(|t| matches!(t.phase, Phase::Starting { .. } | Phase::Playing { .. }));
        // The UI lays the last transport pad states over the state snapshot, so a pad change at idle
        // (a file dropped on it, a clear) must refresh transport too or the tile keeps its old state.
        if (active && since(now, self.last_transport) >= TRANSPORT_EVERY) || (!active && self.was_active) || state_sent {
            self.last_transport = Some(now);
            self.emitter.transport(&self.transport_snapshot());
        }
        self.was_active = active;
    }
}
