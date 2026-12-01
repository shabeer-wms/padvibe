import { describe, expect, it } from 'vitest';
import { Drag, WheelAccumulator, clamp01, keyValue, onThumb, pointerFraction, rawFraction, wheelPixels } from './faderInput';

describe('pointerFraction', () => {
  it('maps_a_horizontal_pointer_so_the_thumb_centre_follows_it', () => {
    // 100 px wide, 10 px thumb: the centre travels from x=5 (0) to x=95 (1)
    expect(pointerFraction(5, 0, 100, 10, false)).toBe(0);
    expect(pointerFraction(50, 0, 100, 10, false)).toBeCloseTo(0.5);
    expect(pointerFraction(95, 0, 100, 10, false)).toBe(1);
    expect(pointerFraction(300, 0, 100, 10, false)).toBe(1);
    expect(pointerFraction(-9, 0, 100, 10, false)).toBe(0);
  });

  it('maps_a_vertical_pointer_with_the_top_as_one', () => {
    expect(pointerFraction(5, 0, 200, 10, true)).toBe(1);
    expect(pointerFraction(195, 0, 200, 10, true)).toBe(0);
    expect(pointerFraction(100, 0, 200, 10, true)).toBeCloseTo(0.5);
  });

  it('is_zero_for_a_control_without_size', () => {
    expect(pointerFraction(10, 0, 0, 0, false)).toBe(0);
  });
});

describe('Drag', () => {
  it('a_plain_press_jumps_to_the_pointer_and_follows_it', () => {
    const d = new Drag(0.2, 0.7, false);
    expect(d.value).toBe(0.7);
    expect(d.move(0.4, false)).toBeCloseTo(0.4);
    expect(d.move(1.3, false)).toBe(1);
    expect(d.move(0.1, false)).toBeCloseTo(0.1);
  });

  it('shift_moves_at_a_quarter_speed_from_where_the_press_started', () => {
    const d = new Drag(0.5, 0.9, true); // shift press: no jump
    expect(d.value).toBe(0.5);
    expect(d.move(1.0, true)).toBeCloseTo(0.5 + 0.1 * 0.25);
    expect(d.move(0.5, true)).toBeCloseTo(0.5 - 0.4 * 0.25);
  });

  it('pressing_shift_mid_drag_continues_from_the_current_value_and_releasing_it_does_not_jump', () => {
    const d = new Drag(0, 0.5, false);
    d.move(0.6, false);
    expect(d.move(0.8, true)).toBeCloseTo(0.6 + 0.2 * 0.25); // fine from 0.6
    const fine = d.value;
    expect(d.move(0.8, false)).toBeCloseTo(fine); // shift released: no jump
    expect(d.move(0.9, false)).toBeCloseTo(fine + 0.1);
  });

  it('keeps_working_after_the_pointer_left_the_travel', () => {
    const d = new Drag(0, 0.5, false);
    expect(d.move(2, false)).toBe(1);
    expect(d.move(0.7, false)).toBeCloseTo(0.7);
  });
});

describe('grabbing the thumb', () => {
  it('rawFraction_is_not_clamped_so_a_drag_can_reach_the_ends_from_the_edge_of_the_thumb', () => {
    expect(rawFraction(-5, 0, 100, 10, false)).toBeCloseTo(-10 / 90);
    expect(rawFraction(300, 0, 100, 10, false)).toBeGreaterThan(1);
  });

  it('onThumb_is_true_within_half_a_thumb_of_the_thumb_centre', () => {
    // 100 long, 10 thumb: travel 90, value 0.5 -> centre at 50 -> thumb covers 45..55
    expect(onThumb(rawFraction(50, 0, 100, 10, false), 0.5, 90, 10)).toBe(true);
    expect(onThumb(rawFraction(54, 0, 100, 10, false), 0.5, 90, 10)).toBe(true);
    expect(onThumb(rawFraction(56, 0, 100, 10, false), 0.5, 90, 10)).toBe(false);
    expect(onThumb(rawFraction(44, 0, 100, 10, false), 0.5, 90, 10)).toBe(false);
  });

  it('an_off_centre_grab_keeps_the_value_and_drags_by_pointer_deltas', () => {
    const f0 = rawFraction(54, 0, 100, 10, false); // 4 px right of the centre of a thumb at 0.5
    const d = new Drag(0.5, f0, false, true);
    expect(d.value).toBe(0.5);
    expect(d.move(rawFraction(63, 0, 100, 10, false), false)).toBeCloseTo(0.6); // 9 px = 0.1 of 90
    expect(d.move(rawFraction(54, 0, 100, 10, false), false)).toBeCloseTo(0.5);
  });

  it('a_track_press_in_the_end_overhang_does_not_offset_later_moves', () => {
    const d = new Drag(0.2, 1.05, false); // pressed past the top end: the value is 1
    expect(d.value).toBe(1);
    expect(d.move(0.95, false)).toBeCloseTo(0.95); // not 0.9
    expect(new Drag(0.9, -0.1, false).move(0.1, false)).toBeCloseTo(0.1);
  });

  it('grabbing_the_upper_edge_of_the_thumb_can_still_reach_the_top', () => {
    const d = new Drag(0.5, rawFraction(54, 0, 100, 10, false), false, true);
    expect(d.move(rawFraction(99, 0, 100, 10, false), false)).toBe(1);
  });
});

describe('wheelPixels', () => {
  it('passes_pixel_deltas_and_scales_lines_and_pages', () => {
    expect(wheelPixels(0, -100, 0, false)).toBe(-100);
    expect(wheelPixels(0, -3, 1, false)).toBe(-120);
    expect(wheelPixels(0, 1, 2, false)).toBe(400);
  });
  it('ignores_horizontal_dominant_scrolls_and_empty_ones', () => {
    expect(wheelPixels(80, 20, 0, false)).toBe(0);
    expect(wheelPixels(0, 0, 0, false)).toBe(0);
  });
  it('shift_on_macos_moves_the_delta_to_x_which_still_counts', () => {
    expect(wheelPixels(-100, 0, 0, true)).toBe(-100);
    expect(wheelPixels(-100, 0, 0, false)).toBe(0);
  });
});

describe('WheelAccumulator', () => {
  it('moves_one_percent_per_40_px_and_five_with_shift_scrolling_up_raises', () => {
    const w = new WheelAccumulator();
    expect(w.push(-40, false)).toBeCloseTo(0.01);
    expect(w.push(40, false)).toBeCloseTo(-0.01);
    expect(w.push(-40, true)).toBeCloseTo(0.05);
  });
  it('accumulates_small_deltas_until_a_step_is_reached', () => {
    const w = new WheelAccumulator();
    expect(w.push(-15, false)).toBe(0);
    expect(w.push(-15, false)).toBe(0);
    expect(w.push(-15, false)).toBeCloseTo(0.01); // 45 px: one step, 5 px left over
    expect(w.push(-35, false)).toBeCloseTo(0.01);
  });
  it('a_change_of_direction_drops_the_leftover', () => {
    const w = new WheelAccumulator();
    w.push(-30, false);
    expect(w.push(30, false)).toBe(0); // not -0: 30 px the other way is not a step either
  });
  it('a_stale_remainder_is_dropped_after_150_ms_without_wheel_events', () => {
    const w = new WheelAccumulator();
    expect(w.push(-30, false, 1000)).toBe(0);
    expect(w.push(-30, false, 1100)).toBeCloseTo(0.01); // 100 ms later: still the same gesture, 60 px
    expect(w.push(-10, false, 1200)).toBe(0); // 20 + 10 px
    expect(w.push(-30, false, 1400)).toBe(0); // 200 ms of silence: the 30 px are gone, so 30 px is no step
  });

  it('is_capped_at_ten_percent_per_event', () => {
    const w = new WheelAccumulator();
    expect(w.push(-10000, false)).toBeCloseTo(0.1);
    expect(w.push(10000, true)).toBeCloseTo(-0.1);
  });
});

describe('clamp01', () => {
  it('is_nan_safe', () => {
    expect(clamp01(NaN)).toBe(0);
    expect(clamp01(2)).toBe(1);
    expect(clamp01(-1)).toBe(0);
  });
});

describe('keyValue', () => {
  const k = (key: string, v: number, shiftKey = false) => keyValue(key, shiftKey, v);
  it('arrows_move_one_percent_and_shift_arrows_five', () => {
    expect(k('ArrowUp', 0.5)).toBeCloseTo(0.51);
    expect(k('ArrowRight', 0.5)).toBeCloseTo(0.51);
    expect(k('ArrowDown', 0.5)).toBeCloseTo(0.49);
    expect(k('ArrowLeft', 0.5)).toBeCloseTo(0.49);
    expect(k('ArrowUp', 0.5, true)).toBeCloseTo(0.55);
  });
  it('page_keys_move_ten_percent_and_home_end_jump', () => {
    expect(k('PageUp', 0.5)).toBeCloseTo(0.6);
    expect(k('PageDown', 0.5)).toBeCloseTo(0.4);
    expect(k('Home', 0.5)).toBe(0);
    expect(k('End', 0.5)).toBe(1);
  });
  it('clamps_and_snaps_to_whole_percent_without_float_noise', () => {
    expect(k('ArrowUp', 0.995)).toBe(1);
    expect(k('ArrowDown', 0.004)).toBe(0);
    expect(k('ArrowUp', 0.57)).toBe(0.58);
    expect(k('ArrowUp', 0.29)).toBe(0.3);
  });
  it('ignores_other_keys', () => {
    expect(k('a', 0.5)).toBeNull();
    expect(k('Tab', 0.5)).toBeNull();
  });
  it('a_menu_slider_leaves_up_down_home_end_to_the_menu', () => {
    expect(keyValue('ArrowUp', false, 0.5, true)).toBeNull();
    expect(keyValue('ArrowDown', false, 0.5, true)).toBeNull();
    expect(keyValue('Home', false, 0.5, true)).toBeNull();
    expect(keyValue('End', false, 0.5, true)).toBeNull();
    expect(keyValue('ArrowRight', false, 0.5, true)).toBeCloseTo(0.51);
    expect(keyValue('PageUp', false, 0.5, true)).toBeCloseTo(0.6);
  });
});
