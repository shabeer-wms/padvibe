use chrono::{Local, TimeZone};
use padvibe_lib::timer::{completion_iso, format_mmss, remaining_seconds, urgency, TimerVoice, Urgency};

fn voice(duration_s: f64, position_s: f64, looping: bool, background: bool) -> TimerVoice {
    TimerVoice { duration_s, position_s, looping, background }
}

#[test]
fn max_over_active_non_background_voices() {
    let v = [voice(10.0, 4.0, false, false), voice(30.0, 5.0, false, false), voice(8.0, 0.0, false, false)];
    assert_eq!(remaining_seconds(&v), 25.0);
    assert_eq!(remaining_seconds(&[]), 0.0);
}

#[test]
fn looping_voice_uses_duration_minus_position_mod_duration() {
    let v = [voice(10.0, 23.0, true, false)];
    assert_eq!(remaining_seconds(&v), 7.0);
    // a finished non-looping voice never goes negative
    assert_eq!(remaining_seconds(&[voice(10.0, 12.0, false, false)]), 0.0);
}

#[test]
fn background_voices_ignored() {
    let v = [voice(100.0, 0.0, true, true), voice(10.0, 5.0, false, false)];
    assert_eq!(remaining_seconds(&v), 5.0);
}

#[test]
fn format_rounds() {
    assert_eq!(format_mmss(59.6), "01:00");
    assert_eq!(format_mmss(0.0), "00:00");
    assert_eq!(format_mmss(3599.5), "60:00");
}

#[test]
fn completion_has_no_z_suffix() {
    let now = Local.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap();
    let s = completion_iso(now, 90.5);
    assert!(!s.ends_with('Z') && !s.contains('+'), "{s}");
    assert_eq!(s, "2026-12-01T10:01:30.500000");
}

#[test]
fn completion_survives_infinite_or_huge_remaining() {
    let now = Local.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap();
    for r in [f64::INFINITY, f64::NAN, 1e300, 9.2e15, -1e300] {
        assert_eq!(completion_iso(now, r), "2026-12-01T10:00:00.000000", "remaining {r}");
    }
}

#[test]
fn urgency_thresholds_at_exact_boundaries() {
    assert_eq!(urgency(30.1), Urgency::Normal);
    assert_eq!(urgency(30.0), Urgency::Warn);
    assert_eq!(urgency(10.0), Urgency::Critical);
    assert_eq!(urgency(5.0), Urgency::Blink);
    assert_eq!(urgency(0.0), Urgency::Blink);
}
