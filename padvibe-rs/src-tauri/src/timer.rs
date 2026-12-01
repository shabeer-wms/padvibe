use chrono::{DateTime, Duration, Local};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimerVoice {
    pub duration_s: f64,
    pub position_s: f64,
    pub looping: bool,
    pub background: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Normal,
    Warn,
    Critical,
    Blink,
}

/// Max remaining time over non-background voices. A looping voice reports the
/// time left in its current pass, so it never lets the timer reach zero.
pub fn remaining_seconds(voices: &[TimerVoice]) -> f64 {
    voices
        .iter()
        .filter(|v| !v.background && v.duration_s > 0.0)
        .map(|v| {
            if v.looping {
                v.duration_s - v.position_s.rem_euclid(v.duration_s)
            } else {
                (v.duration_s - v.position_s).max(0.0)
            }
        })
        .fold(0.0, f64::max)
}

/// `MM:SS`, rounded to the nearest second (minutes may exceed 59).
pub fn format_mmss(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

/// Local ISO 8601 without offset or `Z`, microsecond precision (Dart `toIso8601String` shape).
pub fn completion_iso(now_local: DateTime<Local>, remaining: f64) -> String {
    let end = now_local + Duration::milliseconds((remaining * 1000.0) as i64);
    end.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
}

pub fn urgency(remaining: f64) -> Urgency {
    if remaining <= 5.0 {
        Urgency::Blink
    } else if remaining <= 10.0 {
        Urgency::Critical
    } else if remaining <= 30.0 {
        Urgency::Warn
    } else {
        Urgency::Normal
    }
}
