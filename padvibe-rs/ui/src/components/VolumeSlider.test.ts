import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { reactiveProps } from '../test/props.svelte';
import { box, doubleClick, key, manualFrames, ptr } from '../test/faderEvents';
import VolumeSlider from './VolumeSlider.svelte';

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
});

function setup(over: Record<string, unknown> = {}) {
  const onvolume = vi.fn();
  const props = reactiveProps({ label: 'Applause volume', value: 0.5, onvolume, ...over });
  comp = mount(VolumeSlider, { target: document.body, props });
  flushSync();
  const el = document.querySelector<HTMLElement>('[role=slider]')!;
  box(el, 116, 16);
  return { props, el, onvolume };
}

describe('VolumeSlider', () => {
  it('is_a_labelled_horizontal_slider_with_percent_and_db_text', () => {
    const { el } = setup();
    expect(el.getAttribute('aria-label')).toBe('Applause volume');
    expect(el.getAttribute('aria-orientation')).toBe('horizontal');
    expect(el.getAttribute('aria-valuenow')).toBe('50');
    expect(el.getAttribute('aria-valuetext')).toBe('-18.1 dB');
    expect(el.hasAttribute('title')).toBe(false);
    expect(el.parentElement!.title).toBe('-18.1 dB');
  });

  it('an_off_centre_grab_of_the_thumb_does_not_move_the_value', () => {
    const { el, onvolume } = setup(); // 16 px thumb, travel 100: at 0.5 the thumb centre is at x = 58
    ptr(el, 'pointerdown', 63, 8);
    expect(el.getAttribute('aria-valuenow')).toBe('50');
    ptr(el, 'pointermove', 73, 8); // 10 px = 0.1
    ptr(el, 'pointerup', 73, 8);
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.6, 2);
  });

  it('a_double_click_on_the_track_sends_only_the_reset', () => {
    const { el, onvolume } = setup({ value: 1 });
    doubleClick(el, 20, 8);
    frames.run();
    vi.advanceTimersByTime(2000);
    expect(onvolume.mock.calls).toEqual([[1]]);
  });

  it('drag_math_uses_the_thumb_travel_and_calls_once_per_frame_with_a_final_call', () => {
    const { el, onvolume } = setup(); // 116 wide, 16 px thumb: centre travels 8..108
    ptr(el, 'pointerdown', 8, 8);
    expect(el.getAttribute('aria-valuenow')).toBe('0');
    ptr(el, 'pointermove', 58, 8);
    ptr(el, 'pointermove', 108, 8);
    frames.run();
    expect(onvolume.mock.calls).toEqual([[1]]);
    ptr(el, 'pointermove', 58, 8);
    ptr(el, 'pointerup', 58, 8);
    expect(onvolume.mock.calls).toEqual([[1], [0.5]]);
  });

  it('keys_double_click_and_external_following_work_as_on_the_fader', () => {
    const { el, props, onvolume } = setup();
    key(el, 'ArrowRight');
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.51);
    key(el, 'ArrowUp'); // a standalone slider takes up and down too
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.52);
    el.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    expect(onvolume).toHaveBeenLastCalledWith(1);
    vi.advanceTimersByTime(1000);
    props.value = 0.2;
    flushSync();
    expect(el.getAttribute('aria-valuenow')).toBe('20');
  });

  it('in_a_menu_up_down_home_end_are_left_to_the_menu', () => {
    const { el, onvolume } = setup({ menu: true });
    for (const k of ['ArrowUp', 'ArrowDown', 'Home', 'End']) expect(key(el, k).defaultPrevented).toBe(false);
    expect(onvolume).not.toHaveBeenCalled();
    key(el, 'ArrowLeft');
    expect(onvolume.mock.calls.at(-1)![0]).toBeCloseTo(0.49);
  });

  it('shows_the_db_bubble_while_dragging', () => {
    const { el } = setup();
    ptr(el, 'pointerdown', 58, 8);
    expect(document.querySelector('.bubble')!.textContent).toBe('-18.1 dB');
    ptr(el, 'pointerup', 58, 8);
    expect(document.querySelector('.bubble')).toBeNull();
  });
});
