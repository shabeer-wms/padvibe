use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::Arc;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Fully decoded audio: interleaved f32, immutable and shared.
#[derive(Debug, Clone)]
pub struct Decoded {
    pub samples: Arc<[f32]>,
    pub channels: u16,
    pub sample_rate: u32,
    pub frames: usize,
}

#[derive(Debug)]
pub enum DecodeError {
    Unsupported,
    Corrupt(String),
    Empty,
    Io(io::Error),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::Unsupported => write!(f, "unsupported audio format"),
            DecodeError::Corrupt(m) => write!(f, "corrupt audio file: {m}"),
            DecodeError::Empty => write!(f, "audio file is empty"),
            DecodeError::Io(e) => write!(f, "cannot read audio file: {e}"),
        }
    }
}

impl std::error::Error for DecodeError {}

impl From<io::Error> for DecodeError {
    fn from(e: io::Error) -> Self {
        DecodeError::Io(e)
    }
}

fn corrupt(e: SymError) -> DecodeError {
    DecodeError::Corrupt(e.to_string())
}

struct Opened {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::audio::AudioDecoder>,
    track_id: u32,
    channels: Option<u16>,
    sample_rate: Option<u32>,
    frames: Option<usize>,
}

fn open(path: &Path) -> Result<Opened, DecodeError> {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    let ext = match ext.as_deref() {
        Some(e @ ("mp3" | "wav" | "ogg" | "flac")) => e.to_string(),
        _ => return Err(DecodeError::Unsupported),
    };
    let file = File::open(path)?;
    if file.metadata()?.len() == 0 {
        return Err(DecodeError::Empty);
    }
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(&ext);
    let format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(corrupt)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| DecodeError::Corrupt("no audio track".into()))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| DecodeError::Corrupt("no audio parameters".into()))?;
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(corrupt)?;
    Ok(Opened {
        channels: params.channels.as_ref().map(|c| c.count() as u16).filter(|c| *c > 0),
        sample_rate: params.sample_rate.filter(|r| *r > 0),
        frames: track.num_frames.map(|n| n as usize),
        track_id: track.id,
        format,
        decoder,
    })
}

/// Decodes the whole file packet by packet, calling `on_block` with interleaved
/// f32 samples (whole frames). `on_block` returns false to stop early.
/// Returns `(channels, sample_rate)` of the decoded stream. A file that yields
/// no samples is `Empty` (or `Corrupt` if decoding failed before any audio);
/// a failure after some audio ends the stream quietly (truncated file).
pub(crate) fn decode_blocks(
    path: &Path,
    mut on_block: impl FnMut(&[f32]) -> bool,
) -> Result<(u16, u32), DecodeError> {
    let mut o = open(path)?;
    let mut spec: Option<(u16, u32)> = None;
    let mut buf: Vec<f32> = Vec::new();
    let mut failure: Option<SymError> = None;
    loop {
        let packet = match o.format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(e) => {
                failure = Some(e);
                break;
            }
        };
        if packet.track_id != o.track_id {
            continue;
        }
        let audio = match o.decoder.decode(&packet) {
            Ok(a) => a,
            Err(SymError::DecodeError(_)) => continue, // skip a bad packet
            Err(e) => {
                failure = Some(e);
                break;
            }
        };
        let s = audio.spec();
        let this = (s.channels().count() as u16, s.rate());
        if this.0 == 0 || this.1 == 0 || audio.frames() == 0 {
            continue;
        }
        match spec {
            None => spec = Some(this),
            Some(first) if first != this => break, // format changed mid-stream
            _ => {}
        }
        buf.resize(audio.samples_interleaved(), 0.0);
        audio.copy_to_slice_interleaved(&mut buf);
        if !on_block(&buf) {
            break;
        }
    }
    match (spec, failure) {
        (Some(s), _) => Ok(s),
        (None, Some(e)) => Err(corrupt(e)),
        (None, None) => Err(DecodeError::Empty),
    }
}

/// `(channels, sample_rate, frames)`; `frames` is None when the container does
/// not say (some mp3). Reads headers only unless the codec parameters lack the
/// channel count or rate, in which case the first block is decoded.
pub fn probe_info(path: &Path) -> Result<(u16, u32, Option<usize>), DecodeError> {
    let o = open(path)?;
    match (o.channels, o.sample_rate) {
        (Some(c), Some(r)) => Ok((c, r, o.frames)),
        _ => {
            let (c, r) = decode_blocks(path, |_| false)?;
            Ok((c, r, o.frames))
        }
    }
}

pub fn decode_file(path: &Path) -> Result<Decoded, DecodeError> {
    let mut samples: Vec<f32> = Vec::new();
    let (channels, sample_rate) = decode_blocks(path, |b| {
        samples.extend_from_slice(b);
        true
    })?;
    let frames = samples.len() / channels as usize;
    Ok(Decoded { samples: samples.into(), channels, sample_rate, frames })
}
