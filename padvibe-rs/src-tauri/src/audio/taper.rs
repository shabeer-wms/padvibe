//! Audio taper for faders: a fader position `p` in `[0, 1]` maps to linear gain `p^3`
//! (`60 * log10(p)` dB, 0 dB at the top, silence at 0). The engine and mixer work in gain;
//! the controller applies this before sending volume commands.

/// Gain for a fader position; the position is clamped to `[0, 1]`, NaN is silence.
pub fn position_to_gain(p: f32) -> f32 {
    if p.is_nan() {
        return 0.0;
    }
    let p = p.clamp(0.0, 1.0);
    p * p * p
}

/// Fader position for a gain; clamped to `[0, 1]`, NaN is 0.
pub fn gain_to_position(g: f32) -> f32 {
    if g.is_nan() {
        return 0.0;
    }
    g.clamp(0.0, 1.0).cbrt()
}

/// Level in dB of a fader position (`-inf` at 0).
pub fn position_to_db(p: f32) -> f32 {
    let p = if p.is_nan() { 0.0 } else { p.clamp(0.0, 1.0) };
    if p == 0.0 {
        f32::NEG_INFINITY
    } else {
        60.0 * p.log10()
    }
}
