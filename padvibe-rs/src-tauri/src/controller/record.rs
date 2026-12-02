//! Recording the Program mix: the settings, Record/Stop and the recorder's events. The recorder
//! has its own Program tap, so the stream and the recording never touch each other.

use std::path::PathBuf;

use serde::Serialize;

use super::*;
use crate::stream::record::{create_new, Opener, RecordConfig, RecordEvent, RecordFormat, Recorder};

const BITRATES: [u32; 6] = [96, 128, 160, 192, 256, 320];
const DEFAULT_BITRATE: u32 = 192;
const FOLDER: &str = "PadVibe Recordings";

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordView {
    pub recording: bool,
    /// Seconds of audio written by this (or the last) recording.
    pub elapsed_s: u64,
    /// The file being written, or the last one.
    pub file: Option<String>,
    pub error: Option<String>,
    /// The folder the next recording goes to.
    pub dir: String,
    /// `mp3` or `wav`.
    pub format: &'static str,
    pub bitrate: u32,
}

pub(super) struct Record {
    /// Started by the first Record (so a station that never records has no thread).
    recorder: Option<Recorder>,
    opener: Option<Opener>,
    recording: bool,
    /// Events of older recordings are ignored.
    id: u64,
    elapsed_s: u64,
    file: Option<String>,
    error: Option<String>,
    dir: Option<String>,
    default_dir: PathBuf,
    format: RecordFormat,
    bitrate: u32,
}

fn parse_format(v: &str) -> Option<RecordFormat> {
    match v {
        "mp3" => Some(RecordFormat::Mp3),
        "wav" => Some(RecordFormat::Wav),
        _ => None,
    }
}

fn parse_bitrate(v: &str) -> Option<u32> {
    v.parse().ok().filter(|b| BITRATES.contains(b))
}

/// `Music/PadVibe Recordings` in the user's home (the app passes the OS's real Music folder).
fn home_music() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    PathBuf::from(home.unwrap_or_default()).join("Music")
}

impl Record {
    pub(super) fn load(storage: &Storage) -> Record {
        let get = |k: &str| storage.get_setting(k).ok().flatten().filter(|v| !v.is_empty());
        Record {
            recorder: None,
            opener: None,
            recording: false,
            id: 0,
            elapsed_s: 0,
            file: None,
            error: None,
            dir: get("recordDir"),
            default_dir: home_music().join(FOLDER),
            format: get("recordFormat").and_then(|v| parse_format(&v)).unwrap_or(RecordFormat::Mp3),
            bitrate: get("recordBitrate").and_then(|v| parse_bitrate(&v)).unwrap_or(DEFAULT_BITRATE),
        }
    }

    fn dir(&self) -> PathBuf {
        self.dir.as_ref().map_or_else(|| self.default_dir.clone(), PathBuf::from)
    }

    pub(super) fn view(&self) -> RecordView {
        RecordView {
            recording: self.recording,
            elapsed_s: self.elapsed_s,
            file: self.file.clone(),
            error: self.error.clone(),
            dir: self.dir().display().to_string(),
            format: match self.format {
                RecordFormat::Mp3 => "mp3",
                RecordFormat::Wav => "wav",
            },
            bitrate: self.bitrate,
        }
    }
}

impl Controller {
    /// The OS's Music folder; recordings default to `PadVibe Recordings` inside it.
    pub fn set_music_dir(&mut self, music: PathBuf) {
        self.record.default_dir = music.join(FOLDER);
        self.dirty = true;
    }

    /// Tests: how record files are created. Before the first `record_start`.
    pub fn set_record_opener(&mut self, opener: Opener) {
        self.record.opener = Some(opener);
    }

    /// Records the Program mix, live or not; does nothing while already recording. The settings
    /// in force now apply to this recording.
    pub fn record_start(&mut self) -> CtlResult {
        if self.record.recording {
            return Ok(());
        }
        if self.record.recorder.is_none() {
            let opener = self.record.opener.take().unwrap_or_else(create_new);
            let r = Recorder::new(opener).map_err(|e| CtlError::Broadcast(format!("Cannot start recording: {e}")))?;
            self.record.recorder = Some(r);
        }
        let r = &mut self.record;
        r.id += 1;
        (r.recording, r.elapsed_s, r.file, r.error) = (true, 0, None, None);
        let cfg = RecordConfig { dir: r.dir(), format: r.format, bitrate: r.bitrate };
        self.record_tap_ready(); // else the recorder holds one already, or one follows
        if let Some(rec) = &self.record.recorder {
            rec.start(cfg, self.record.id);
        }
        // Opens the main device if needed, and has `ProgramTapReady` announce later rings.
        self.engine.want_record();
        self.broadcast_log("info", "Recording started".into());
        Ok(())
    }

    pub fn record_stop(&mut self) {
        if !self.record.recording {
            return;
        }
        self.record.recording = false;
        if let Some(r) = &self.record.recorder {
            r.stop();
        }
        self.broadcast_log("info", "Recording stopped".into());
    }

    /// Hands a waiting record tap to the recorder.
    pub(super) fn record_tap_ready(&mut self) {
        let Some(recorder) = &self.record.recorder else { return };
        if let Some((ring, rate)) = self.engine.record_tap() {
            recorder.tap(ring, rate);
        }
    }

    /// A new engine: the old ring is dead, so a recording asks for the new engine's.
    pub(super) fn record_on_new_engine(&mut self) {
        if self.record.recording {
            self.engine.want_record();
        }
    }

    pub(super) fn tick_record(&mut self) {
        let Some(recorder) = &self.record.recorder else { return };
        let events: Vec<_> = recorder.events().try_iter().collect();
        for (id, event) in events {
            let current = id == self.record.id;
            match event {
                RecordEvent::File(path) if current => {
                    self.record.file = Some(path.display().to_string());
                    self.broadcast_log("info", format!("Recording to {}", path.display()));
                }
                RecordEvent::Elapsed(s) if current => self.record.elapsed_s = s,
                RecordEvent::Overrun => self.broadcast_log("warn", "Recording: the disk was too slow, some audio is missing".into()),
                RecordEvent::Saved(path) => self.broadcast_log("info", format!("Recording saved: {}", path.display())),
                RecordEvent::Failed(why) => {
                    let msg = format!("Recording stopped: {why}");
                    tracing::warn!(error = %why, "recording failed");
                    self.emitter.notice(&msg);
                    self.broadcast_log("error", msg.clone());
                    if current {
                        self.record.recording = false;
                        self.record.error = Some(msg);
                    }
                }
                _ => {}
            }
            self.dirty = true;
        }
    }

    /// The recording keys of `set_setting`; they apply to the next recording. None for others.
    pub(super) fn set_record_setting(&mut self, key: &str, value: &str) -> Option<CtlResult> {
        match key {
            "recordDir" => self.record.dir = (!value.is_empty()).then(|| value.to_string()),
            "recordFormat" => match parse_format(value) {
                Some(f) => self.record.format = f,
                None => return Some(Err(CtlError::InvalidValue)),
            },
            "recordBitrate" => match parse_bitrate(value) {
                Some(b) => self.record.bitrate = b,
                None => return Some(Err(CtlError::InvalidValue)),
            },
            _ => return None,
        }
        self.saved("settings", self.storage.set_setting(key, value));
        self.dirty = true;
        Some(Ok(()))
    }
}
