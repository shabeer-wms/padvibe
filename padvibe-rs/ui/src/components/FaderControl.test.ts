import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { reactiveProps } from '../test/props.svelte';
import { box, doubleClick, key, manualFrames, ptr, wheel } from '../test/faderEvents';
import FaderControl from './FaderControl.svelte';

let comp: ReturnType<typeof mount> | undefined;
const frames = manualFrames();
beforeEach(() => {
  vi.useFakeTimers();
  frames.install(vi);
});
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function setup(over: Record<string, unknown> = {}) {
  const onvolume = vi.fn();
  const onexternal = vi.fn();
  const props = reactiveProps({ name: 'Music', value: 0.5, onvolume, onexternal, ...over });
  comp = mount(FaderControl, { target: document.body, props });
  flushSync();
  const el = document.querySelector<HTMLElement>('[role=slider]')!;
  box(el, 24, 200);
  return { props, el, onvolume, onexternal };
}
const thumb = () => document.querySelector<HTMLElement>('.travel')!;
const fill = () => document.querySelector<HTMLElement>('.fill')!;

describe('FaderControl', () => {
  it('is_a_labelled_vertical_slider_with_percent_value_and_db_text_and_tooltip', () => {
    const { el } = setup();
    expect(el.getAttribute('aria-label')).toBe('Music volume');
    expect(el.getAttribute('aria-orientation')).toBe('vertical');
    expect(el.getAttribute('aria-valuemin')).toBe('0');
    expect(el.getAttribute('aria-valuemax')).toBe('100');
    expect(el.getAttribute('aria-valuenow')).toBe('50');
    expect(el.getAttribute('aria-valuetext')).toBe('-18.1 dB');
    expect(el.tabIndex).toBe(0);
    // the tooltip sits on a wrapper so a screen reader does not read the dB twice
    expect(el.hasAttribute('title')).toBe(false);
    expect(el.parentElement!.title).toBe('-18.1 dB');
  });

  it('silence_reads_minus_infinity', () => {
    const { el } = setup({ value: 0 });
    expect(el.getAttribute('aria-valuetext')).toBe('-∞ dB');
  });

  it.each([
    ['ArrowUp', {}, 0.51],
    ['ArrowDown', {}, 0.49],
    ['ArrowRight', {}, 0.51],
    ['ArrowLeft', {}, 0.49],
    ['ArrowUp', { shiftKey: true }, 0.55],
    ['ArrowDown', { shiftKey: true }, 0.45],
    ['PageUp', {}, 0.6],
    ['PageDown', {}, 0.4],
    ['Home', {}, 0],
    ['End', {}, 1],
  ])('key_%s_%o_sends_%s_at_once', (k, init, expected) => {
    const { el, onvolume } = setup();
    const e = key(el, k, init);
    expect(e.defaultPrevented).toBe(true);
    expect(onvolume).toHaveBeenCalledOnce();
    expect(onvolume.mock.calls[0][0]).toBeCloseTo(expected);
  });

  it('repeated_keys_build_on_the_value_the_user_sees_before_the_backend_answers', () => {
    const { el, onvolume } = setup();
    key(el, 'ArrowUp');
    key(el, 'ArrowUp');
    key(el, 'ArrowUp');
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.53);
    expect(el.getAttribute('aria-valuenow')).toBe('53');
  });

  it('other_keys_are_left_alone', () => {
    const { el, onvolume } = setup();
    expect(key(el, 'a').defaultPrevented).toBe(false);
    expect(onvolume).not.toHaveBeenCalled();
  });

  it('dragging_follows_the_pointer_and_sends_one_call_per_frame_then_a_final_one_on_release', () => {
    const { el, onvolume } = setup({ value: 0.2 });
    ptr(el, 'pointerdown', 12, 195); // bottom of the travel
    ptr(el, 'pointermove', 12, 100);
    ptr(el, 'pointermove', 12, 5); // top
    ptr(el, 'pointermove', 12, 100);
    expect(onvolume).not.toHaveBeenCalled();
    expect(el.getAttribute('aria-valuenow')).toBe('50'); // shown at once
    frames.run();
    expect(onvolume.mock.calls).toEqual([[0.5]]);
    ptr(el, 'pointermove', 12, 5);
    ptr(el, 'pointerup', 12, 5);
    expect(onvolume.mock.calls).toEqual([[0.5], [1]]); // release does not wait for a frame
    frames.run();
    expect(onvolume).toHaveBeenCalledTimes(2);
  });

  it('shift_while_dragging_moves_at_quarter_speed', () => {
    const { el, onvolume } = setup({ value: 0.5 });
    ptr(el, 'pointerdown', 12, 100, { shiftKey: true }); // no jump
    expect(el.getAttribute('aria-valuenow')).toBe('50');
    ptr(el, 'pointermove', 12, 5, { shiftKey: true }); // half the travel up, at a quarter: +0.125
    ptr(el, 'pointerup', 12, 5, { shiftKey: true });
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.625, 2);
  });

  it('a_secondary_button_does_not_drag', () => {
    const { el, onvolume } = setup();
    ptr(el, 'pointerdown', 12, 195, { button: 2 });
    ptr(el, 'pointerup', 12, 195, { button: 2 });
    expect(onvolume).not.toHaveBeenCalled();
  });

  it('an_external_change_is_followed_but_the_local_value_wins_while_dragging', () => {
    const { el, props } = setup({ value: 0.5 });
    props.value = 0.8; // MIDI moved it
    flushSync();
    expect(el.getAttribute('aria-valuenow')).toBe('80');
    ptr(el, 'pointerdown', 12, 195); // grab: value 0
    props.value = 0.3; // another external snapshot during the drag
    flushSync();
    expect(el.getAttribute('aria-valuenow')).toBe('0');
    props.value = 0.9;
    flushSync();
    expect(el.getAttribute('aria-valuenow')).toBe('0');
    ptr(el, 'pointerup', 12, 195);
    vi.advanceTimersByTime(1000); // after the release the latest snapshot is adopted
    flushSync();
    expect(el.getAttribute('aria-valuenow')).toBe('90');
  });

  it('a_snapshot_echoing_the_users_own_move_does_not_flash_the_old_value_after_release', () => {
    const { el, props } = setup({ value: 0.5 });
    ptr(el, 'pointerdown', 12, 195);
    ptr(el, 'pointerup', 12, 195);
    expect(el.getAttribute('aria-valuenow')).toBe('0'); // props still say 0.5: the echo is in flight
    vi.advanceTimersByTime(50);
    props.value = 0;
    flushSync();
    vi.advanceTimersByTime(1000);
    flushSync();
    expect(el.getAttribute('aria-valuenow')).toBe('0');
  });

  it('thumb_and_fill_animate_for_external_moves_but_not_while_dragging', () => {
    const { el } = setup();
    expect(thumb().classList.contains('anim')).toBe(true);
    expect(fill().classList.contains('anim')).toBe(true);
    ptr(el, 'pointerdown', 12, 100);
    expect(thumb().classList.contains('anim')).toBe(false);
    expect(fill().classList.contains('anim')).toBe(false);
    ptr(el, 'pointerup', 12, 100);
    expect(thumb().classList.contains('anim')).toBe(true);
  });

  it('prefers_reduced_motion_turns_the_animation_off', () => {
    vi.stubGlobal('matchMedia', (q: string) => ({ matches: q.includes('reduce'), addEventListener() {}, removeEventListener() {} }));
    setup();
    expect(thumb().classList.contains('anim')).toBe(false);
    expect(fill().classList.contains('anim')).toBe(false);
  });

  it('position_is_drawn_through_a_transform_variable_not_layout', () => {
    const { el, props } = setup({ value: 0.25 });
    expect(el.style.getPropertyValue('--v')).toBe('0.25');
    expect(thumb().style.top).toBe('');
    expect(fill().style.height).toBe('');
    props.value = 1;
    flushSync();
    expect(el.style.getPropertyValue('--v')).toBe('1');
  });

  it('shows_a_db_bubble_only_while_dragging', () => {
    const { el } = setup();
    expect(document.querySelector('.bubble')).toBeNull();
    ptr(el, 'pointerdown', 12, 100);
    expect(document.querySelector('.bubble')!.textContent).toBe('-18.1 dB');
    expect(document.querySelector('.bubble')!.getAttribute('aria-hidden')).toBe('true');
    ptr(el, 'pointerup', 12, 100);
    expect(document.querySelector('.bubble')).toBeNull();
  });

  it('double_click_resets_to_unity', () => {
    const { el, onvolume } = setup({ value: 0.3 });
    el.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    flushSync();
    expect(onvolume).toHaveBeenCalledWith(1);
    expect(el.getAttribute('aria-valuenow')).toBe('100');
  });

  it('the_wheel_steps_one_percent_per_40_px_five_with_shift_and_prevents_page_scroll', () => {
    const { el, onvolume } = setup();
    expect(wheel(el, -40).defaultPrevented).toBe(true);
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.51);
    wheel(el, -40, { shiftKey: true });
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.56);
    wheel(el, 40);
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.55);
  });

  it('small_wheel_deltas_accumulate_into_steps_and_still_own_the_gesture', () => {
    const { el, onvolume } = setup();
    for (let n = 0; n < 2; n++) expect(wheel(el, -15).defaultPrevented).toBe(true);
    frames.run();
    expect(onvolume).not.toHaveBeenCalled();
    wheel(el, -15); // 45 px
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.51);
  });

  it('wheel_lines_count_as_40_px_and_one_event_moves_at_most_ten_percent', () => {
    const { el, onvolume } = setup();
    wheel(el, -1, { deltaMode: 1 });
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.51);
    wheel(el, -100000);
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.61);
  });

  it('horizontal_scrolls_and_ctrl_wheel_zoom_are_left_to_the_page', () => {
    const { el, onvolume } = setup();
    expect(wheel(el, 10, { deltaX: 90 }).defaultPrevented).toBe(false);
    expect(wheel(el, -100, { ctrlKey: true }).defaultPrevented).toBe(false);
    frames.run();
    expect(onvolume).not.toHaveBeenCalled();
  });

  it('reports_moves_that_did_not_come_from_this_control', () => {
    const { el, props, onexternal } = setup({ value: 0.5 });
    props.value = 0.6;
    flushSync();
    expect(onexternal).toHaveBeenCalledTimes(1);
    key(el, 'ArrowUp'); // own move, then the echo
    props.value = 0.61;
    flushSync();
    ptr(el, 'pointerdown', 12, 100);
    props.value = 0.9;
    flushSync();
    expect(onexternal).toHaveBeenCalledTimes(1);
  });

  // ---- grabbing and clicking ----------------------------------------------------------------
  // The fader is 200 px high with a 10 px thumb: at 0.5 the thumb centre is at y = 100, one percent is 1.9 px.

  it('grabbing_the_thumb_off_centre_neither_moves_nor_sends_the_value', () => {
    const { el, onvolume } = setup({ value: 0.5 });
    ptr(el, 'pointerdown', 12, 103); // 3 px below the thumb centre, still on the thumb
    expect(el.getAttribute('aria-valuenow')).toBe('50');
    frames.run();
    ptr(el, 'pointerup', 12, 103);
    vi.advanceTimersByTime(2000);
    frames.run();
    expect(onvolume).not.toHaveBeenCalled();
  });

  it('after_an_off_centre_grab_the_drag_follows_pointer_deltas', () => {
    const { el, onvolume } = setup({ value: 0.5 });
    ptr(el, 'pointerdown', 12, 103);
    ptr(el, 'pointermove', 12, 84); // 19 px up = 0.1
    expect(el.getAttribute('aria-valuenow')).toBe('60');
    ptr(el, 'pointerup', 12, 84);
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.6, 2);
  });

  it('grabbing_the_upper_edge_of_the_thumb_can_still_drag_to_unity', () => {
    const { el, onvolume } = setup({ value: 0.5 });
    ptr(el, 'pointerdown', 12, 96);
    ptr(el, 'pointermove', 12, -20); // beyond the top
    ptr(el, 'pointerup', 12, -20);
    expect(onvolume.mock.calls.at(-1)![0]).toBe(1);
  });

  it('a_click_on_the_track_jumps_there_but_sends_only_after_the_double_click_interval', () => {
    const { el, onvolume } = setup({ value: 1 });
    ptr(el, 'pointerdown', 12, 100);
    expect(el.getAttribute('aria-valuenow')).toBe('50'); // shown at once
    frames.run();
    expect(onvolume).not.toHaveBeenCalled(); // nothing on the press
    ptr(el, 'pointerup', 12, 100);
    expect(onvolume).not.toHaveBeenCalled();
    vi.advanceTimersByTime(450);
    expect(onvolume).not.toHaveBeenCalled(); // an OS double-click interval is up to ~500 ms
    vi.advanceTimersByTime(100);
    expect(onvolume.mock.calls).toEqual([[0.5]]);
    vi.advanceTimersByTime(2000);
    expect(el.getAttribute('aria-valuenow')).toBe('50'); // the held value is kept until the backend answers
  });

  it('a_full_double_click_in_the_middle_sends_only_the_reset_to_unity', () => {
    const { el, onvolume } = setup({ value: 1 });
    doubleClick(el, 12, 100); // pointerdown, pointerup, click, pointerdown, pointerup, click, dblclick
    frames.run();
    vi.advanceTimersByTime(2000);
    frames.run();
    expect(onvolume.mock.calls).toEqual([[1]]);
    expect(el.getAttribute('aria-valuenow')).toBe('100');
  });

  it('a_drag_sends_on_release_at_once_and_does_not_wait_for_the_double_click_interval', () => {
    const { el, onvolume } = setup({ value: 0.2 });
    ptr(el, 'pointerdown', 12, 195);
    ptr(el, 'pointermove', 12, 100);
    ptr(el, 'pointerup', 12, 100);
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.5);
  });

  it('asks_for_pointer_capture_with_the_pointer_id', () => {
    const { el } = setup();
    const capture = vi.fn();
    el.setPointerCapture = capture;
    ptr(el, 'pointerdown', 12, 100, { pointerId: 7 });
    expect(capture).toHaveBeenCalledWith(7);
  });

  it('a_second_pointer_is_ignored_while_the_first_one_drags', () => {
    const { el, onvolume } = setup({ value: 0.5 });
    ptr(el, 'pointerdown', 12, 100, { pointerId: 1 });
    ptr(el, 'pointerdown', 12, 195, { pointerId: 2 }); // another finger
    ptr(el, 'pointermove', 12, 195, { pointerId: 2 });
    ptr(el, 'pointerup', 12, 195, { pointerId: 2 });
    expect(el.getAttribute('aria-valuenow')).toBe('50');
    ptr(el, 'pointermove', 12, 5, { pointerId: 1 });
    ptr(el, 'pointerup', 12, 5, { pointerId: 1 });
    expect(onvolume.mock.calls.at(-1)![0]).toBe(1);
  });

  it('pointercancel_ends_the_drag_keeping_what_was_sent_and_ignores_later_moves', () => {
    const { el, onvolume } = setup({ value: 0.2 });
    ptr(el, 'pointerdown', 12, 195);
    ptr(el, 'pointermove', 12, 100);
    ptr(el, 'pointercancel', 12, 100);
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.5);
    expect(document.querySelector('.bubble')).toBeNull();
    const n = onvolume.mock.calls.length;
    ptr(el, 'pointermove', 12, 5);
    frames.run();
    expect(onvolume).toHaveBeenCalledTimes(n);
  });

  it('a_cancelled_press_that_only_jumped_sends_nothing', () => {
    const { el, onvolume } = setup({ value: 0.5 });
    ptr(el, 'pointerdown', 12, 195);
    ptr(el, 'pointercancel', 12, 195);
    vi.advanceTimersByTime(2000);
    frames.run();
    expect(onvolume).not.toHaveBeenCalled();
    expect(el.getAttribute('aria-valuenow')).toBe('50');
  });

  it('losing_pointer_capture_ends_the_drag', () => {
    const { el, onvolume } = setup({ value: 0.2 });
    ptr(el, 'pointerdown', 12, 195);
    ptr(el, 'pointermove', 12, 100);
    ptr(el, 'lostpointercapture', 12, 100);
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.5);
    expect(document.querySelector('.bubble')).toBeNull();
  });

  it('unmounting_mid_drag_sends_the_last_value', () => {
    const { el, onvolume } = setup({ value: 0.2 });
    ptr(el, 'pointerdown', 12, 195);
    ptr(el, 'pointermove', 12, 100);
    expect(onvolume).not.toHaveBeenCalled(); // still waiting for a frame
    unmount(comp!);
    comp = undefined;
    expect(onvolume.mock.calls).toEqual([[expect.closeTo(0.5, 2)]]);
  });

  it('unmounting_with_a_click_waiting_for_the_double_click_interval_sends_it', () => {
    const { el, onvolume } = setup({ value: 1 });
    ptr(el, 'pointerdown', 12, 100);
    ptr(el, 'pointerup', 12, 100);
    unmount(comp!);
    comp = undefined;
    expect(onvolume.mock.calls).toEqual([[0.5]]);
  });

  // ---- a click waiting for the double-click interval -----------------------------------------
  const click = (el: Element, y: number) => {
    ptr(el, 'pointerdown', 12, y);
    ptr(el, 'pointerup', 12, y);
  };
  const finite = (calls: unknown[][]) => calls.every((c) => Number.isFinite(c[0]));

  it('two_track_clicks_300_ms_apart_send_only_the_second_exactly_once', () => {
    const { el, onvolume } = setup({ value: 1 });
    click(el, 100); // 0.5
    vi.advanceTimersByTime(300);
    click(el, 50); // 1 - 45/190
    vi.advanceTimersByTime(3000);
    frames.run();
    expect(onvolume).toHaveBeenCalledTimes(1);
    expect(onvolume.mock.calls[0][0]).toBeCloseTo(1 - 45 / 190, 3);
    expect(finite(onvolume.mock.calls)).toBe(true);
  });

  it('two_track_clicks_350_ms_apart_never_send_a_null_when_the_hold_timer_runs_out', () => {
    const { el, onvolume } = setup({ value: 1 });
    click(el, 100);
    vi.advanceTimersByTime(350);
    click(el, 50);
    vi.advanceTimersByTime(3000); // past the first timer, the hold timer and any orphan
    expect(onvolume).toHaveBeenCalledTimes(1);
    expect(finite(onvolume.mock.calls)).toBe(true);
    expect(onvolume.mock.calls[0][0]).toBeCloseTo(1 - 45 / 190, 3);
  });

  it('a_click_then_a_key_step_within_the_window_sends_only_the_step', () => {
    const { el, onvolume } = setup({ value: 1 });
    click(el, 100);
    vi.advanceTimersByTime(100);
    key(el, 'ArrowUp');
    vi.advanceTimersByTime(3000);
    expect(onvolume.mock.calls).toEqual([[0.51]]);
  });

  it('a_click_then_unmount_within_the_window_sends_the_click_once', () => {
    const { el, onvolume } = setup({ value: 1 });
    click(el, 100);
    vi.advanceTimersByTime(100);
    unmount(comp!);
    comp = undefined;
    vi.advanceTimersByTime(3000);
    expect(onvolume.mock.calls).toEqual([[0.5]]);
  });

  it('a_click_then_a_drag_within_the_window_sends_the_drag_not_the_click', () => {
    const { el, onvolume } = setup({ value: 1 });
    click(el, 100);
    vi.advanceTimersByTime(100);
    ptr(el, 'pointerdown', 12, 100); // on the thumb the click moved
    ptr(el, 'pointermove', 12, 5);
    ptr(el, 'pointerup', 12, 5);
    vi.advanceTimersByTime(3000);
    expect(onvolume.mock.calls).toEqual([[1]]);
  });

  it('a_click_then_a_still_grab_of_the_thumb_still_sends_the_click', () => {
    const { el, onvolume } = setup({ value: 1 });
    click(el, 100);
    vi.advanceTimersByTime(100);
    click(el, 100); // the second press of a slow double-click that never became one: no movement
    vi.advanceTimersByTime(3000);
    expect(onvolume.mock.calls).toEqual([[0.5]]);
    expect(el.getAttribute('aria-valuenow')).toBe('50');
  });

  it('a_click_then_a_cancelled_press_keeps_the_click', () => {
    const { el, onvolume } = setup({ value: 1 });
    click(el, 100);
    ptr(el, 'pointerdown', 12, 195);
    ptr(el, 'pointercancel', 12, 195);
    vi.advanceTimersByTime(3000);
    expect(onvolume.mock.calls).toEqual([[0.5]]);
  });

  it('a_drag_that_never_gets_its_pointerup_does_not_block_the_next_grab', () => {
    const { el, onvolume } = setup({ value: 0.5 });
    ptr(el, 'pointerdown', 12, 100, { pointerId: 1 });
    ptr(el, 'pointermove', 12, 50, { pointerId: 1 });
    // the capture is gone (hidden mid-drag, capture failure) and no up ever came
    el.hasPointerCapture = () => false;
    ptr(el, 'pointerdown', 12, 195, { pointerId: 2 });
    expect(el.getAttribute('aria-valuenow')).toBe('0');
    ptr(el, 'pointermove', 12, 100, { pointerId: 2 });
    ptr(el, 'pointerup', 12, 100, { pointerId: 2 });
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.5, 2);
  });

  it('a_new_press_with_the_same_pointer_id_replaces_a_stuck_drag', () => {
    const { el } = setup({ value: 0.5 });
    ptr(el, 'pointerdown', 12, 100);
    ptr(el, 'pointerdown', 12, 195);
    expect(el.getAttribute('aria-valuenow')).toBe('0');
  });

  it('a_wheel_remainder_is_dropped_after_150_ms_of_silence', () => {
    const { el, onvolume } = setup();
    wheel(el, -30);
    vi.advanceTimersByTime(200);
    wheel(el, -30); // would be 60 px, a step, if the first 30 px were still counted
    frames.run();
    expect(onvolume).not.toHaveBeenCalled();
    vi.advanceTimersByTime(50);
    wheel(el, -30);
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.51);
  });
});
