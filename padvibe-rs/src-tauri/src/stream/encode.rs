//! Program PCM (interleaved stereo f32) -> resample -> MP3 (LAME CBR) or Ogg Opus bytes.

use mp3lame_encoder as lame;
use ogg::{PacketWriteEndInfo, PacketWriter};

use super::{StreamConfig, StreamFormat};
use crate::audio::source::Resample;

pub(crate) struct Encoder {
    rs: Option<Resample>,
    mono: bool,
    codec: Codec,
    resampled: Vec<f32>,
    downmix: Vec<f32>,
    fed: bool,
}

enum Codec {
    Mp3(lame::Encoder),
    Opus(Box<OggOpus>),
}

impl Encoder {
    pub(crate) fn new(cfg: &StreamConfig, source_rate: u32, title: &str) -> Result<Self, String> {
        let rate = cfg.stream_rate();
        let codec = match cfg.format {
            StreamFormat::Mp3 => Codec::Mp3(mp3(cfg).map_err(|e| format!("MP3 encoder: {e}"))?),
            StreamFormat::Opus => Codec::Opus(Box::new(OggOpus::new(cfg, title)?)),
        };
        Ok(Encoder {
            rs: (source_rate != rate).then(|| Resample::new(source_rate, rate, 2)),
            mono: cfg.channels == 1,
            codec,
            resampled: Vec::new(),
            downmix: Vec::new(),
            fed: false,
        })
    }

    /// Encodes `pcm` (interleaved stereo at the Program rate), appending stream bytes to `out`.
    pub(crate) fn push(&mut self, pcm: &[f32], out: &mut Vec<u8>) -> Result<(), String> {
        if pcm.is_empty() {
            return Ok(());
        }
        self.fed = true;
        self.resampled.clear();
        let pcm = match &mut self.rs {
            Some(rs) => {
                rs.push(pcm, &mut self.resampled);
                &self.resampled[..]
            }
            None => pcm,
        };
        encode(&mut self.codec, self.mono, &mut self.downmix, pcm, out)
    }

    /// Flushes the resampler tail and the codec.
    pub(crate) fn finish(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        if let Some(rs) = &mut self.rs {
            self.resampled.clear();
            rs.finish(&mut self.resampled);
            encode(&mut self.codec, self.mono, &mut self.downmix, &self.resampled, out)?;
        }
        match &mut self.codec {
            // LAME complains when flushed without ever being fed.
            Codec::Mp3(_) if !self.fed => Ok(()),
            Codec::Mp3(e) => {
                out.reserve(7200);
                e.flush_to_vec::<lame::FlushGap>(out).map(drop).map_err(|e| format!("MP3 encoder: {e}"))
            }
            Codec::Opus(o) => o.finish(out),
        }
    }
}

fn encode(codec: &mut Codec, mono: bool, downmix: &mut Vec<f32>, pcm: &[f32], out: &mut Vec<u8>) -> Result<(), String> {
    let pcm = if mono {
        downmix.clear();
        downmix.extend(pcm.chunks_exact(2).map(|f| (f[0] + f[1]) * 0.5));
        &downmix[..]
    } else {
        pcm
    };
    match codec {
        Codec::Mp3(e) => {
            let frames = if mono { pcm.len() } else { pcm.len() / 2 };
            out.reserve(lame::max_required_buffer_size(frames));
            let r = if mono {
                e.encode_to_vec(lame::MonoPcm(pcm), out)
            } else {
                e.encode_to_vec(lame::InterleavedPcm(pcm), out)
            };
            r.map(drop).map_err(|e| format!("MP3 encoder: {e}"))
        }
        Codec::Opus(o) => o.push(pcm, out),
    }
}

fn mp3(cfg: &StreamConfig) -> Result<lame::Encoder, String> {
    use lame::Bitrate::*;
    let brate = match cfg.bitrate {
        64 => Kbps64,
        80 => Kbps80,
        96 => Kbps96,
        112 => Kbps112,
        128 => Kbps128,
        160 => Kbps160,
        192 => Kbps192,
        224 => Kbps224,
        256 => Kbps256,
        320 => Kbps320,
        n => return Err(format!("unsupported bitrate {n}")),
    };
    let err = |e: lame::BuildError| e.to_string();
    let mut b = lame::Builder::new().ok_or("cannot create LAME encoder")?;
    b.set_num_channels(cfg.channels).map_err(err)?;
    b.set_sample_rate(cfg.sample_rate).map_err(err)?;
    b.set_brate(brate).map_err(err)?;
    b.set_vbr_mode(lame::VbrMode::Off).map_err(err)?;
    b.set_mode(if cfg.channels == 1 { lame::Mode::Mono } else { lame::Mode::JointStereo }).map_err(err)?;
    b.set_quality(lame::Quality::Good).map_err(err)?;
    // No Xing/LAME info frame: this is a live stream, not a file.
    b.set_to_write_vbr_tag(false).map_err(err)?;
    b.build().map_err(err)
}

/// 20 ms at 48 kHz.
const FRAME: usize = 960;
/// Audio packets per Ogg page (~200 ms) so listeners get pages promptly.
const PACKETS_PER_PAGE: u64 = 10;

struct OggOpus {
    enc: opus::Encoder,
    ch: usize,
    ogg: PacketWriter<'static, Vec<u8>>,
    serial: u32,
    pre_skip: u64,
    samples: u64,
    packets: u64,
    pending: Vec<f32>,
    packet: Vec<u8>,
}

impl OggOpus {
    fn new(cfg: &StreamConfig, title: &str) -> Result<Self, String> {
        let err = |e: opus::Error| format!("Opus encoder: {e}");
        let ch = cfg.channels as usize;
        let channels = if ch == 1 { opus::Channels::Mono } else { opus::Channels::Stereo };
        let mut enc = opus::Encoder::new(48000, channels, opus::Application::Audio).map_err(err)?;
        enc.set_bitrate(opus::Bitrate::Bits(cfg.bitrate as i32 * 1000)).map_err(err)?;
        let pre_skip = enc.get_lookahead().map_err(err)?.max(0) as u64;
        let serial = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(1);

        let mut head = b"OpusHead".to_vec();
        head.push(1);
        head.push(ch as u8);
        head.extend((pre_skip as u16).to_le_bytes());
        head.extend(48000u32.to_le_bytes());
        head.extend(0i16.to_le_bytes());
        head.push(0);

        let vendor = b"PadVibe";
        let mut tags = b"OpusTags".to_vec();
        tags.extend((vendor.len() as u32).to_le_bytes());
        tags.extend(vendor);
        let comments: Vec<String> =
            if title.trim().is_empty() { vec![] } else { vec![format!("TITLE={title}")] };
        tags.extend((comments.len() as u32).to_le_bytes());
        for c in comments {
            tags.extend((c.len() as u32).to_le_bytes());
            tags.extend(c.into_bytes());
        }

        let mut ogg = PacketWriter::new(Vec::new());
        let io = |e: std::io::Error| format!("Ogg: {e}");
        ogg.write_packet(head, serial, PacketWriteEndInfo::EndPage, 0).map_err(io)?;
        ogg.write_packet(tags, serial, PacketWriteEndInfo::EndPage, 0).map_err(io)?;
        Ok(OggOpus { enc, ch, ogg, serial, pre_skip, samples: 0, packets: 0, pending: Vec::new(), packet: vec![0; 4000] })
    }

    fn frame(&mut self, pcm: &[f32], real: usize, end: Option<PacketWriteEndInfo>) -> Result<(), String> {
        let n = self.enc.encode_float(pcm, &mut self.packet).map_err(|e| format!("Opus encoder: {e}"))?;
        self.samples += real as u64;
        self.packets += 1;
        let end = end.unwrap_or(if self.packets % PACKETS_PER_PAGE == 0 {
            PacketWriteEndInfo::EndPage
        } else {
            PacketWriteEndInfo::NormalPacket
        });
        self.ogg
            .write_packet(self.packet[..n].to_vec(), self.serial, end, self.pre_skip + self.samples)
            .map_err(|e| format!("Ogg: {e}"))
    }

    fn push(&mut self, pcm: &[f32], out: &mut Vec<u8>) -> Result<(), String> {
        self.pending.extend_from_slice(pcm);
        let len = FRAME * self.ch;
        let mut at = 0;
        while self.pending.len() - at >= len {
            let chunk = self.pending[at..at + len].to_vec();
            self.frame(&chunk, FRAME, None)?;
            at += len;
        }
        self.pending.drain(..at);
        out.append(self.ogg.inner_mut());
        Ok(())
    }

    /// Last (zero-padded) packet ends the logical stream; its granule trims the padding.
    fn finish(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        let real = self.pending.len() / self.ch;
        let mut last = std::mem::take(&mut self.pending);
        last.resize(FRAME * self.ch, 0.0);
        self.frame(&last, real, Some(PacketWriteEndInfo::EndStream))?;
        out.append(self.ogg.inner_mut());
        Ok(())
    }
}
