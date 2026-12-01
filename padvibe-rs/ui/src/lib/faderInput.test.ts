import { describe, expect, it } from 'vitest';
import { Drag, keyValue, pointerFraction, wheelValue } from './faderInput';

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

describe('wheelValue', () => {
  it('moves_one_percent_per_event_and_five_with_shift', () => {
    expect(wheelValue(0.5, -100, false)).toBeCloseTo(0.51);
    expect(wheelValue(0.5, 100, false)).toBeCloseTo(0.49);
    expect(wheelValue(0.5, -100, true)).toBeCloseTo(0.55);
  });
  it('clamps_and_ignores_a_zero_delta', () => {
    expect(wheelValue(0.995, -1, false)).toBe(1);
    expect(wheelValue(0.004, 1, false)).toBe(0);
    expect(wheelValue(0.5, 0, false)).toBeNull();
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
