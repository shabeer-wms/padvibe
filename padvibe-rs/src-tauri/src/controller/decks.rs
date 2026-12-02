//! Decks: `deckCount` (1..=4, default 2) players on the pad voice path, an equal-power
//! crossfader between decks 1 and 2, playlists and auto-next (at the end of a track, or
//! `deckFadeMs` before it with an equal-power crossfade, the engine's fade code).
//!
//! Engine calls are path-keyed: a deck shares pause, seek, volume and sends with any pad or deck
//! playing the same file. Deck voices are told apart by voice id, so pad bookkeeping never sees them.

use std::f64::consts::FRAC_PI_2;

use serde::Serialize;

use super::*;
use crate::audio::engine::CueRoute;
use crate::storage::decks::Playlist;

const DECK_COUNT: &str = "deckCount";
const AUTO_NEXT: &str = "deckAutoNext";
const FADE_MS: &str = "deckFadeMs";
const MAX_DECKS: usize = 4;
const DEFAULT_DECKS: usize = 2;
const MAX_DECK_FADE_MS: u32 = 10_000;
/// Default 0 dB fader, as the demo backend.
const DEFAULT_VOLUME: f64 = 1.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct DeckLevel {
    pub l: f32,
    pub r: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeckView {
    pub index: usize,
    pub path: Option<String>,
    pub title: String,
    pub position_s: f64,
    pub duration_s: f64,
    pub playing: bool,
    pub volume: f64,
    pub to_program: bool,
    pub to_cue: bool,
    pub cue_s: Option<f64>,
    /// Always zero: the engine has no per-voice meters yet.
    pub level: DeckLevel,
    pub playlist_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecksView {
    pub count: usize,
    pub crossfader: f64,
    pub decks: Vec<DeckView>,
    pub playlists: Vec<Playlist>,
    pub auto_next: bool,
    pub fade_ms: u32,
}

/// Engine gain of a deck: the fader (p^3 taper) times its crossfader side. 0 = deck 1 only,
/// 1 = deck 2 only (equal power: cos/sin); decks 3 and 4, and a lone deck, are not crossfaded.
pub fn deck_gain(volume: f64, crossfader: f64, index: usize, count: usize) -> f32 {
    let x = crossfader * FRAC_PI_2;
    let side = match index {
        _ if count < 2 => 1.0,
        0 => x.cos(),
        1 => x.sin(),
        _ => 1.0,
    };
    gain(volume) * side.max(0.0) as f32
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum DeckPhase {
    #[default]
    Stopped,
    Starting(u64, Instant),
    Playing(u64),
    /// Paused; the voice's `VoiceFinished` brings the exact position.
    Pausing(u64),
}

#[derive(Clone, Debug)]
struct Deck {
    path: Option<String>,
    title: String,
    /// The playlist item loaded (auto-next continues after it).
    item: Option<i64>,
    phase: DeckPhase,
    position: f64,
    duration: f64,
    cue: Option<f64>,
    volume: f64,
    to_program: bool,
    to_cue: bool,
    playlist: Option<i64>,
}

impl Default for Deck {
    fn default() -> Self {
        Deck {
            path: None,
            title: String::new(),
            item: None,
            phase: DeckPhase::Stopped,
            position: 0.0,
            duration: 0.0,
            cue: None,
            volume: DEFAULT_VOLUME,
            to_program: true,
            to_cue: false,
            playlist: None,
        }
    }
}

impl Deck {
    fn playing(&self) -> bool {
        matches!(self.phase, DeckPhase::Starting(..) | DeckPhase::Playing(_))
    }

    fn voice(&self) -> Option<u64> {
        match self.phase {
            DeckPhase::Starting(v, _) | DeckPhase::Playing(v) | DeckPhase::Pausing(v) => Some(v),
            DeckPhase::Stopped => None,
        }
    }

    /// Where a stopped deck goes back to.
    fn rest(&self) -> f64 {
        self.cue.unwrap_or(0.0)
    }
}

pub(super) struct Decks {
    decks: Vec<Deck>,
    crossfader: f64,
    playlists: Vec<Playlist>,
    auto_next: bool,
    fade_ms: u32,
    last_title: Option<String>,
    /// `deckState` is due even when nothing plays.
    dirty: bool,
    last_emit: Option<Instant>,
}

impl Decks {
    pub(super) fn load(storage: &Storage) -> Result<Decks, StorageError> {
        let get = |k: &str| storage.get_setting(k).ok().flatten();
        let count = get(DECK_COUNT).and_then(|v| v.parse().ok()).filter(|n| (1..=MAX_DECKS).contains(n)).unwrap_or(DEFAULT_DECKS);
        Ok(Decks {
            decks: vec![Deck::default(); count],
            crossfader: 0.5,
            playlists: storage.load_playlists()?,
            auto_next: get(AUTO_NEXT).is_some_and(|v| v == "true"),
            fade_ms: get(FADE_MS).and_then(|v| v.parse().ok()).unwrap_or(0).min(MAX_DECK_FADE_MS),
            last_title: None,
            dirty: true,
            last_emit: None,
        })
    }

    fn by_voice(&self, voice: u64) -> Option<usize> {
        self.decks.iter().position(|d| d.voice() == Some(voice))
    }

    fn playlist_mut(&mut self, id: i64) -> CtlResult<&mut Playlist> {
        self.playlists.iter_mut().find(|p| p.id == id).ok_or(CtlError::InvalidIndex)
    }
}

/// A supported file that exists.
fn check_file(path: &str) -> CtlResult {
    if !is_supported_audio(Path::new(path)) {
        return Err(CtlError::UnsupportedFile(file_name(path)));
    }
    if !Path::new(path).is_file() {
        return Err(CtlError::MissingFile(file_name(path)));
    }
    Ok(())
}

fn title_of(path: &str) -> String {
    Path::new(path).file_stem().map_or_else(|| file_name(path), |s| s.to_string_lossy().into_owned())
}

/// From the file header (0 when it does not say); the engine's `VoiceStarted` corrects it.
fn probe_duration(path: &str) -> f64 {
    match crate::audio::decode::probe_info(Path::new(path)) {
        Ok((_, rate, Some(frames))) if rate > 0 => frames as f64 / f64::from(rate),
        _ => 0.0,
    }
}

impl Controller {
    // ---- deck commands ----

    fn deck(&self, d: usize) -> CtlResult<&Deck> {
        self.decks.decks.get(d).ok_or(CtlError::InvalidIndex)
    }

    fn decks_changed(&mut self) {
        self.decks.dirty = true;
        self.dirty = true;
    }

    /// Refused while the deck plays (no cut to air); pause it first.
    pub fn deck_load(&mut self, d: usize, path: &str) -> CtlResult {
        let deck = self.deck(d)?;
        if deck.playing() {
            return Err(CtlError::DeckPlaying(d + 1));
        }
        check_file(path)?;
        let item = deck
            .playlist
            .and_then(|p| self.decks.playlists.iter().find(|l| l.id == p))
            .and_then(|l| l.items.iter().find(|i| i.path == path));
        let (item, title) = item.map_or((None, title_of(path)), |i| (Some(i.id), i.title.clone()));
        self.load_into(d, path.to_string(), title, item);
        Ok(())
    }

    fn load_into(&mut self, d: usize, path: String, title: String, item: Option<i64>) {
        let duration = probe_duration(&path);
        let deck = &mut self.decks.decks[d];
        if !deck.playing() {
            deck.phase = DeckPhase::Stopped; // a pausing voice's late position no longer applies
        }
        deck.path = Some(path);
        deck.title = title;
        deck.item = item;
        deck.position = 0.0;
        deck.duration = duration;
        deck.cue = None;
        self.decks_changed();
        self.preload_all();
    }

    /// From the deck's position; a deck without a track or already playing ignores it.
    pub fn deck_play(&mut self, d: usize) -> CtlResult {
        let deck = self.deck(d)?;
        if deck.playing() || deck.path.is_none() {
            return Ok(());
        }
        let from = deck.position;
        self.start_deck(d, from, 0);
        Ok(())
    }

    fn start_deck(&mut self, d: usize, from: f64, fade_in_ms: u32) {
        let g = self.deck_gain_of(d);
        let cue = if self.decks.decks[d].to_cue { self.cue_route() } else { None };
        let (device_name, output_channels) = self.deck_output(d);
        let deck = &self.decks.decks[d];
        let path = deck.path.clone().expect("a deck starts only with a track");
        let voice = self.engine.play(PlayRequest {
            path,
            device_name,
            output_channels,
            volume: g,
            filter_hz: 20_000.0,
            start_seconds: from,
            fade_in_ms,
            to_program: deck.to_program,
            program_gain: g,
            cue,
            ..Default::default()
        });
        let title = deck.title.clone();
        let deck = &mut self.decks.decks[d];
        deck.phase = DeckPhase::Starting(voice, self.clock.now());
        deck.position = from;
        self.decks.last_title = Some(title);
        self.decks_changed();
    }

    pub fn deck_pause(&mut self, d: usize) -> CtlResult {
        let deck = self.deck(d)?;
        let Some(voice) = deck.voice().filter(|_| deck.playing()) else { return Ok(()) };
        let path = deck.path.clone().expect("a playing deck has a track");
        self.engine.stop_path(&path);
        let at = self.voices.iter().find(|v| v.voice == voice).map(|v| v.position_s);
        let deck = &mut self.decks.decks[d];
        deck.position = at.unwrap_or(deck.position);
        deck.phase = DeckPhase::Pausing(voice);
        self.decks_changed();
        Ok(())
    }

    /// Playing: back to the cue point (start of the track when unset) and pause. Paused: the
    /// cue point becomes the position.
    pub fn deck_cue(&mut self, d: usize) -> CtlResult {
        let deck = self.deck(d)?;
        if deck.path.is_none() {
            return Ok(());
        }
        if deck.playing() {
            self.engine.stop_path(deck.path.as_deref().expect("checked"));
            let deck = &mut self.decks.decks[d];
            deck.phase = DeckPhase::Stopped;
            deck.position = deck.rest();
        } else {
            let deck = &mut self.decks.decks[d];
            deck.cue = Some(deck.position);
        }
        self.decks_changed();
        Ok(())
    }

    /// Absolute seconds, clamped into the track.
    pub fn deck_seek(&mut self, d: usize, seconds: f64) -> CtlResult {
        let seconds = finite(seconds)?;
        let deck = self.deck(d)?;
        let Some(path) = deck.path.clone() else { return Ok(()) };
        let s = if deck.duration > 0.0 { seconds.clamp(0.0, deck.duration) } else { seconds.max(0.0) };
        if deck.playing() {
            self.engine.seek_path(&path, s);
        }
        self.decks.decks[d].position = s;
        self.decks_changed();
        Ok(())
    }

    /// Fader position 0..=1 (clamped), applied live to the monitor and the Program send.
    pub fn deck_volume(&mut self, d: usize, v: f64) -> CtlResult {
        let v = finite(v)?.clamp(0.0, 1.0);
        self.deck(d)?;
        self.decks.decks[d].volume = v;
        self.apply_deck_gain(d);
        self.decks_changed();
        Ok(())
    }

    pub fn deck_routing(&mut self, d: usize, to_program: bool, to_cue: bool) -> CtlResult {
        self.deck(d)?;
        let cue = if to_cue { self.cue_route() } else { None };
        let deck = &mut self.decks.decks[d];
        deck.to_program = to_program;
        deck.to_cue = to_cue;
        if let Some(path) = deck.path.clone().filter(|_| deck.playing()) {
            self.engine.set_program_send(&path, to_program, self.deck_gain_of(d));
            self.engine.set_cue(&path, cue);
        }
        self.decks_changed();
        Ok(())
    }

    /// 0 = deck 1 only, 0.5 = both (-3 dB each), 1 = deck 2 only (clamped).
    pub fn deck_crossfader(&mut self, v: f64) -> CtlResult {
        self.decks.crossfader = finite(v)?.clamp(0.0, 1.0);
        for d in 0..self.decks.decks.len() {
            self.apply_deck_gain(d);
        }
        self.decks_changed();
        Ok(())
    }

    pub fn deck_set_playlist(&mut self, d: usize, playlist: Option<i64>) -> CtlResult {
        self.deck(d)?;
        let list = match playlist {
            Some(id) => Some(self.decks.playlists.iter().find(|p| p.id == id).ok_or(CtlError::InvalidIndex)?),
            None => None,
        };
        let path = self.decks.decks[d].path.clone();
        let item = list.and_then(|l| l.items.iter().find(|i| Some(&i.path) == path.as_ref())).map(|i| i.id);
        let deck = &mut self.decks.decks[d];
        deck.playlist = playlist;
        deck.item = item;
        self.decks_changed();
        Ok(())
    }

    fn deck_gain_of(&self, d: usize) -> f32 {
        deck_gain(self.decks.decks[d].volume, self.decks.crossfader, d, self.decks.decks.len())
    }

    fn apply_deck_gain(&self, d: usize) {
        let deck = &self.decks.decks[d];
        let Some(path) = deck.path.as_deref().filter(|_| deck.playing()) else { return };
        let g = self.deck_gain_of(d);
        self.engine.set_volume(path, g);
        self.engine.set_program_send(path, deck.to_program, g);
    }

    /// The headphones: the `cueDevice` / `cueChannels` settings.
    fn cue_route(&self) -> Option<CueRoute> {
        let (device, channels) = self.broadcast.cue();
        let device = device.filter(|d| !d.trim().is_empty())?;
        Some(CueRoute { device, channels: channels.map(|p| p.to_vec()) })
    }

    /// New headphones: playing cued decks move their copy there.
    pub(super) fn apply_cue(&mut self) {
        let cue = self.cue_route();
        for deck in self.decks.decks.iter().filter(|d| d.to_cue && d.playing()) {
            if let Some(path) = &deck.path {
                self.engine.set_cue(path, cue.clone());
            }
        }
    }

    // ---- playlists ----

    pub fn playlist_create(&mut self, name: &str) -> CtlResult<i64> {
        let name = name.trim();
        if name.is_empty() {
            return Err(CtlError::EmptyName);
        }
        let id = match self.storage.create_playlist(name) {
            Ok(id) => id,
            Err(e) => {
                self.saved("a playlist", Err(e));
                return Err(CtlError::InvalidValue);
            }
        };
        self.decks.playlists.push(Playlist { id, name: name.to_string(), items: Vec::new() });
        self.decks_changed();
        Ok(id)
    }

    /// Appends; every path must be a supported file that exists (else nothing is added).
    pub fn playlist_add(&mut self, id: i64, paths: &[String]) -> CtlResult {
        paths.iter().try_for_each(|p| check_file(p))?;
        let start = self.decks.playlist_mut(id)?.items.len();
        let rows: Vec<(String, String)> = paths.iter().map(|p| (p.clone(), title_of(p))).collect();
        let ids = match self.storage.add_playlist_items(id, start, &rows) {
            Ok(ids) => ids,
            Err(e) => {
                self.saved("a playlist", Err(e));
                return Err(CtlError::InvalidValue);
            }
        };
        let list = self.decks.playlist_mut(id)?;
        list.items.extend(ids.into_iter().zip(rows).map(|(id, (path, title))| crate::storage::decks::PlaylistItem { id, path, title }));
        self.decks_changed();
        Ok(())
    }

    pub fn playlist_remove(&mut self, id: i64, item: i64) -> CtlResult {
        let list = self.decks.playlist_mut(id)?;
        let at = list.items.iter().position(|i| i.id == item).ok_or(CtlError::InvalidIndex)?;
        list.items.remove(at);
        self.saved("a playlist", self.storage.remove_playlist_item(item));
        self.decks_changed();
        Ok(())
    }

    /// Splice semantics: the item at `from` ends up at `to`.
    pub fn playlist_move(&mut self, id: i64, from: usize, to: usize) -> CtlResult {
        let list = self.decks.playlist_mut(id)?;
        if from >= list.items.len() || to >= list.items.len() {
            return Err(CtlError::InvalidIndex);
        }
        let it = list.items.remove(from);
        list.items.insert(to, it);
        let order: Vec<i64> = list.items.iter().map(|i| i.id).collect();
        self.saved("a playlist", self.storage.set_playlist_order(&order));
        self.decks_changed();
        Ok(())
    }

    // ---- settings, snapshot, title ----

    /// `deckCount` (1..=4), `deckAutoNext` (true/false), `deckFadeMs` (0..=10000, clamped);
    /// `None` for any other key. Saved as plain settings keys.
    pub(super) fn set_deck_setting(&mut self, key: &str, value: &str) -> Option<CtlResult> {
        let stored = match key {
            DECK_COUNT => match value.parse::<usize>().ok().filter(|n| (1..=MAX_DECKS).contains(n)) {
                Some(n) => {
                    self.set_deck_count(n);
                    n.to_string()
                }
                None => return Some(Err(CtlError::InvalidValue)),
            },
            AUTO_NEXT => match value.parse::<bool>() {
                Ok(b) => {
                    self.decks.auto_next = b;
                    b.to_string()
                }
                Err(_) => return Some(Err(CtlError::InvalidValue)),
            },
            FADE_MS => match value.parse::<f64>().ok().filter(|v| v.is_finite()) {
                Some(ms) => {
                    self.decks.fade_ms = ms.round().clamp(0.0, f64::from(MAX_DECK_FADE_MS)) as u32;
                    self.decks.fade_ms.to_string()
                }
                None => return Some(Err(CtlError::InvalidValue)),
            },
            _ => return None,
        };
        self.saved("settings", self.storage.set_setting(key, &stored));
        self.decks_changed();
        Some(Ok(()))
    }

    fn set_deck_count(&mut self, n: usize) {
        for deck in self.decks.decks.iter().skip(n) {
            if let Some(path) = deck.path.as_deref().filter(|_| deck.playing()) {
                self.engine.stop_path(path);
            }
        }
        self.decks.decks.resize_with(n, Deck::default);
        for d in 0..n {
            self.apply_deck_gain(d); // a lone deck leaves the crossfader
        }
    }

    pub fn decks_view(&self) -> DecksView {
        let d = &self.decks;
        DecksView {
            count: d.decks.len(),
            crossfader: d.crossfader,
            decks: d
                .decks
                .iter()
                .enumerate()
                .map(|(index, k)| DeckView {
                    index,
                    path: k.path.clone(),
                    title: k.title.clone(),
                    position_s: k.position,
                    duration_s: k.duration,
                    playing: k.playing(),
                    volume: k.volume,
                    to_program: k.to_program,
                    to_cue: k.to_cue,
                    cue_s: k.cue,
                    level: DeckLevel::default(),
                    playlist_id: k.playlist,
                })
                .collect(),
            playlists: d.playlists.clone(),
            auto_next: d.auto_next,
            fade_ms: d.fade_ms,
        }
    }

    /// Title of the deck track started last (for the broadcast automatic now-playing title).
    pub fn last_started_title(&self) -> Option<&str> {
        self.decks.last_title.as_deref()
    }

    /// Files currently loaded on a deck.
    pub(super) fn deck_paths(&self) -> Vec<String> {
        self.decks.decks.iter().filter_map(|d| d.path.clone()).collect()
    }

    pub(super) fn is_deck_voice(&self, voice: u64) -> bool {
        self.decks.by_voice(voice).is_some()
    }

    // ---- engine events and the tick ----

    /// Handles `e` when it belongs to a deck voice; true means the pad bookkeeping must skip it.
    /// `PlayFailed` (path only) updates a deck and still goes on to the pad code, which shows it.
    pub(super) fn deck_event(&mut self, e: &EngineEvent) -> bool {
        match e {
            EngineEvent::VoiceStarted { voice, duration_s, .. } => {
                let Some(d) = self.decks.by_voice(*voice) else { return false };
                let deck = &mut self.decks.decks[d];
                if matches!(deck.phase, DeckPhase::Starting(..)) {
                    deck.phase = DeckPhase::Playing(*voice);
                    deck.duration = *duration_s;
                }
            }
            EngineEvent::VoiceFinished { voice, position_s, ended, .. } => {
                let Some(d) = self.decks.by_voice(*voice) else { return false };
                let deck = &mut self.decks.decks[d];
                let pausing = matches!(deck.phase, DeckPhase::Pausing(_));
                deck.phase = DeckPhase::Stopped;
                deck.position = if *ended { deck.rest() } else { *position_s };
                if *ended && !pausing {
                    self.auto_next(d, 0);
                }
            }
            EngineEvent::Decoding { voice, .. } | EngineEvent::Decoded { voice, .. } => {
                let Some(d) = self.decks.by_voice(*voice) else { return false };
                let grace = if matches!(e, EngineEvent::Decoding { .. }) { DECODE_GRACE } else { Duration::ZERO };
                if let DeckPhase::Starting(_, since) = &mut self.decks.decks[d].phase {
                    *since = self.clock.now() + grace;
                }
                return true;
            }
            EngineEvent::PlayFailed { path, .. } => {
                for deck in &mut self.decks.decks {
                    if deck.path.as_ref() == Some(path) && matches!(deck.phase, DeckPhase::Starting(..) | DeckPhase::Pausing(_)) {
                        deck.phase = DeckPhase::Stopped;
                    }
                }
                self.decks_changed();
                return false;
            }
            _ => return false,
        }
        self.decks_changed();
        true
    }

    /// With auto-next on, loads and starts the playlist item after the deck's current one
    /// (fading in over `fade_ms`). False when there is none.
    fn auto_next(&mut self, d: usize, fade_ms: u32) -> bool {
        if !self.decks.auto_next {
            return false;
        }
        let Some(next) = self.next_item(d) else { return false };
        self.load_into(d, next.path, next.title, Some(next.id));
        self.start_deck(d, 0.0, fade_ms);
        true
    }

    /// The item after the deck's current one (by item id, else by path; the first item when
    /// the deck's track is not in the list).
    fn next_item(&self, d: usize) -> Option<crate::storage::decks::PlaylistItem> {
        let deck = &self.decks.decks[d];
        let list = self.decks.playlists.iter().find(|p| Some(p.id) == deck.playlist)?;
        let at = deck
            .item
            .and_then(|id| list.items.iter().position(|i| i.id == id))
            .or_else(|| list.items.iter().position(|i| Some(&i.path) == deck.path.as_ref()));
        list.items.get(at.map_or(0, |i| i + 1)).cloned()
    }

    /// Positions from the engine snapshot (refreshed just before), stale starts, the auto-next
    /// crossfade and `deckState` (at most 30 Hz, while a deck plays or after a change).
    pub(super) fn tick_decks(&mut self, now: Instant) {
        for deck in &mut self.decks.decks {
            match deck.phase {
                DeckPhase::Playing(v) => {
                    if let Some(info) = self.voices.iter().find(|i| i.voice == v) {
                        deck.position = info.position_s;
                        deck.duration = info.duration_s;
                    }
                }
                DeckPhase::Starting(_, since) if now.saturating_duration_since(since) >= STARTING_EXPIRY => {
                    tracing::warn!(path = ?deck.path, "deck voice not confirmed within 2 s; cancelling the start");
                    if let Some(p) = &deck.path {
                        self.engine.stop_path(p);
                    }
                    deck.phase = DeckPhase::Stopped;
                    self.decks.dirty = true;
                }
                _ => {}
            }
        }
        let fade_ms = self.decks.fade_ms;
        if self.decks.auto_next && fade_ms > 0 {
            for d in 0..self.decks.decks.len() {
                let deck = &self.decks.decks[d];
                let due = matches!(deck.phase, DeckPhase::Playing(_))
                    && deck.duration > 0.0
                    && deck.duration - deck.position <= f64::from(fade_ms) / 1000.0;
                // The same file next cannot crossfade (path-keyed fades): it follows at the end.
                if due && self.next_item(d).is_some_and(|n| Some(&n.path) != deck.path.as_ref()) {
                    let old = deck.path.clone().expect("a playing deck has a track");
                    self.auto_next(d, fade_ms);
                    self.engine.fade_out_path(&old, fade_ms);
                }
            }
        }
        let playing = self.decks.decks.iter().any(Deck::playing);
        if (self.decks.dirty || playing) && since(now, self.decks.last_emit) >= STATE_EVERY {
            self.decks.dirty = false;
            self.decks.last_emit = Some(now);
            self.emitter.decks(&self.decks_view());
        }
    }
}
