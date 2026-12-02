use padvibe_lib::audio::taper::{gain_to_position, position_to_db, position_to_gain};

fn close(a: f32, b: f32, eps: f32) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

#[test]
fn taper_known_points() {
    for (p, g) in [(1.0, 1.0), (0.9, 0.729), (0.75, 0.421875), (0.5, 0.125), (0.25, 0.015625), (0.0, 0.0), (2.0, 1.0), (-1.0, 0.0)] {
        close(position_to_gain(p), g, 1e-6);
    }
    assert_eq!(position_to_gain(f32::NAN), 0.0);
    assert_eq!(position_to_gain(0.0), 0.0);
    assert_eq!(position_to_gain(1.0), 1.0);
    close(position_to_db(0.5), -18.06, 0.01);
    close(position_to_db(0.9), -2.75, 0.01);
    assert_eq!(position_to_db(1.0), 0.0);
    assert_eq!(position_to_db(0.0), f32::NEG_INFINITY);
}

#[test]
fn taper_roundtrip() {
    for i in 0..=1000 {
        let p = i as f32 / 1000.0;
        close(gain_to_position(position_to_gain(p)), p, 1e-5);
    }
    assert_eq!(gain_to_position(f32::NAN), 0.0);
    assert_eq!(gain_to_position(5.0), 1.0);
    assert_eq!(gain_to_position(-1.0), 0.0);
}
