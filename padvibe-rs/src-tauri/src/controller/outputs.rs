//! Sound Hardware: the sample rate, the main output's channel pair, the booth copy and the decks'
//! output overrides. Headphones are `cueDevice` / `cueChannels` (broadcast.rs). None of these
//! changes what goes to Program.

use super::*;
use crate::audio::engine::CueRoute;
use crate::snapshot::OutputView;

pub(super) const SAMPLE_RATE_KEY: &str = "sampleRate";
const SAMPLE_RATES: [u32; 3] = [44_100, 48_000, 96_000];
const DECK_OUTPUTS: usize = 4;
const RESTART_TO_APPLY: &str = "Sample rate saved. Restart engine to apply";

/// The stored sample rate; None is "auto" (each device's default).
pub fn stored_sample_rate(storage: &Storage) -> Option<u32> {
    storage.get_setting(SAMPLE_RATE_KEY).ok().flatten().and_then(|v| v.parse().ok()).filter(|v| SAMPLE_RATES.contains(v))
}

/// "a,b" (0-based channels), brackets allowed.
pub(super) fn parse_pair(v: &str) -> Option<[u32; 2]> {
    let v = v.trim().trim_start_matches('[').trim_end_matches(']');
    let (a, b) = v.split_once(',')?;
    Some([a.trim().parse().ok()?, b.trim().parse().ok()?])
}

#[derive(Default)]
pub(super) struct Outputs {
    pub(super) sample_rate: Option<u32>,
    pub(super) main_channels: Option<[u32; 2]>,
    /// None device: no booth.
    pub(super) booth: OutputView,
    /// None device: the deck follows the main output.
    pub(super) decks: [OutputView; DECK_OUTPUTS],
}

impl Outputs {
    pub(super) fn load(storage: &Storage) -> Outputs {
        let get = |k: &str| storage.get_setting(k).ok().flatten().filter(|v| !v.is_empty());
        let pair = |k: &str| get(k).and_then(|v| parse_pair(&v));
        let output = |prefix: &str| OutputView { device: get(&format!("{prefix}Device")), channels: pair(&format!("{prefix}Channels")) };
        Outputs {
            sample_rate: stored_sample_rate(storage),
            main_channels: pair("mainChannels"),
            booth: output("booth"),
            decks: std::array::from_fn(|d| output(&format!("deck{}", d + 1))),
        }
    }

    /// The setting `key` names a device or channel pair here.
    fn slot(&mut self, key: &str) -> Option<(Option<&mut Option<String>>, Option<&mut Option<[u32; 2]>>)> {
        if key == "mainChannels" {
            return Some((None, Some(&mut self.main_channels)));
        }
        let (prefix, device) = match key.strip_suffix("Device") {
            Some(p) => (p, true),
            None => (key.strip_suffix("Channels")?, false),
        };
        let out = match prefix {
            "booth" => &mut self.booth,
            _ => self.decks.get_mut(prefix.strip_prefix("deck")?.parse::<usize>().ok()?.checked_sub(1)?)?,
        };
        Some(if device { (Some(&mut out.device), None) } else { (None, Some(&mut out.channels)) })
    }
}

impl Controller {
    /// The Sound Hardware keys of `set_setting`; None for others.
    pub(super) fn set_output_setting(&mut self, key: &str, value: &str) -> Option<CtlResult> {
        let none = matches!(value, "" | "null");
        if key == SAMPLE_RATE_KEY {
            let rate = match value {
                "auto" => None,
                v => match v.parse().ok().filter(|v| SAMPLE_RATES.contains(v)) {
                    Some(r) => Some(r),
                    None => return Some(Err(CtlError::InvalidValue)),
                },
            };
            self.saved("settings", self.storage.set_setting(key, value));
            if rate != self.outputs.sample_rate {
                self.outputs.sample_rate = rate;
                self.emitter.notice(RESTART_TO_APPLY);
            }
            self.dirty = true;
            return Some(Ok(()));
        }
        let stored = match self.outputs.slot(key)? {
            (Some(device), _) => {
                *device = (!none).then(|| value.to_string());
                device.clone().unwrap_or_default()
            }
            (None, Some(channels)) => {
                let pair = if none { None } else { parse_pair(value) };
                if !none && pair.is_none() {
                    return Some(Err(CtlError::InvalidValue));
                }
                *channels = pair;
                pair.map(|[a, b]| format!("{a},{b}")).unwrap_or_default()
            }
            (None, None) => return None,
        };
        self.saved("settings", self.storage.set_setting(key, &stored));
        self.apply_outputs();
        self.dirty = true;
        Some(Ok(()))
    }

    /// Hands the engine the main pair and the booth.
    pub(super) fn apply_outputs(&mut self) {
        let booth = &self.outputs.booth;
        let booth = booth.device.clone().map(|device| CueRoute { device, channels: booth.channels.map(|p| p.to_vec()) });
        self.engine.set_outputs(self.outputs.main_channels, booth);
    }

    /// A deck's (device, channels) for a play; (None, None) follows the main output.
    pub(super) fn deck_output(&self, d: usize) -> (Option<String>, Option<Vec<u32>>) {
        match self.outputs.decks.get(d) {
            Some(OutputView { device: Some(device), channels }) => (Some(device.clone()), channels.map(|p| p.to_vec())),
            _ => (None, None),
        }
    }

    /// Device names belong to a host's list: a host change forgets every output choice.
    pub(super) fn forget_outputs(&mut self) {
        let decks = (1..=DECK_OUTPUTS).map(|n| format!("deck{n}"));
        for prefix in decks.chain(["booth".into(), "cue".into()]) {
            for key in [format!("{prefix}Device"), format!("{prefix}Channels")] {
                let _ = self.set_setting(&key, "");
            }
        }
        let _ = self.set_setting("mainChannels", "");
    }
}
