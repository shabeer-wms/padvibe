import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { reactiveProps } from '../test/props.svelte';
import { box, key, manualFrames, ptr, wheel } from '../test/faderEvents';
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
    expect(el.title).toBe('-18.1 dB');
    expect(el.tabIndex).toBe(0);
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

  it('the_wheel_steps_one_percent_and_five_with_shift_only_while_focused_or_hovered', () => {
    const { el, onvolume } = setup();
    expect(wheel(el, -100).defaultPrevented).toBe(false); // neither focused nor hovered
    frames.run();
    expect(onvolume).not.toHaveBeenCalled();
    el.focus();
    const up = wheel(el, -100);
    expect(up.defaultPrevented).toBe(true);
    wheel(el, -100, { shiftKey: true });
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.56);
    wheel(el, 100);
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.55);
  });

  it('the_wheel_works_when_the_pointer_is_over_it', () => {
    const { el, onvolume } = setup();
    vi.spyOn(el, 'matches').mockImplementation((s: string) => s === ':hover');
    expect(wheel(el, -100).defaultPrevented).toBe(true);
    frames.run();
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.51);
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
});
