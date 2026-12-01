import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { mockWindows } from '@tauri-apps/api/mocks';
import { transport } from '../lib/stores';
import type { TransportSnapshot } from '../lib/types';
import { mockTauri } from '../test/mockTauri';
import { timerFontSize } from './fontSize';
import TimerWindow from './TimerWindow.svelte';

let comp: ReturnType<typeof mount> | undefined;
beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  transport.set(null);
  vi.useRealTimers();
});

const snap = (over: Partial<TransportSnapshot>): TransportSnapshot => ({
  pads: [], remainingSeconds: 134, formattedRemaining: '02:14', urgency: 'normal', activeVoices: 1, ...over,
});
function show(t: TransportSnapshot | null) {
  mockTauri();
  comp = mount(TimerWindow, { target: document.body });
  transport.set(t);
  flushSync();
  return {
    time: document.querySelector<HTMLElement>('.time')!,
    card: document.querySelector<HTMLElement>('[data-tauri-drag-region]')!,
  };
}

describe('timer window', () => {
  it('timer_window_shows_mmss_with_urgency_colors_and_blinks_in_last_5s', () => {
    const { time } = show(snap({}));
    expect(time.textContent).toBe('02:14');
    expect(time.className).toContain('normal');
    for (const [urgency, text] of [['warn', '00:28'], ['critical', '00:08']] as const) {
      transport.set(snap({ urgency, formattedRemaining: text }));
      flushSync();
      expect(time.textContent).toBe(text);
      expect(time.className).toContain(urgency);
      expect(time.style.opacity).toBe('1');
    }
    transport.set(snap({ urgency: 'blink', formattedRemaining: '00:04' }));
    flushSync();
    expect(time.className).toContain('blink');
    const alphas: string[] = [time.style.opacity];
    for (let n = 0; n < 4; n++) {
      vi.advanceTimersByTime(400);
      flushSync();
      alphas.push(time.style.opacity);
    }
    expect(alphas).toEqual(['1', '0.45', '1', '0.45', '1']);
  });

  it('idle_shows_00_00_in_the_normal_colour_without_blinking', () => {
    const { time } = show(snap({ urgency: 'blink', activeVoices: 0, remainingSeconds: 0, formattedRemaining: '00:00' }));
    expect(time.textContent).toBe('00:00');
    expect(time.className).toContain('normal');
    vi.advanceTimersByTime(800);
    flushSync();
    expect(time.style.opacity).toBe('1');
  });

  it('shows_00_00_before_the_first_transport_event', () => {
    expect(show(null).time.textContent).toBe('00:00');
  });

  it('timer_window_font_size_is_clamp_0_55h_28_220', () => {
    expect(timerFontSize(56)).toBeCloseTo(30.8);
    expect(timerFontSize(20)).toBe(28);
    expect(timerFontSize(1000)).toBe(220);
    window.innerHeight = 100;
    const { time } = show(snap({}));
    expect(time.style.fontSize).toBe('55px');
    window.innerHeight = 400;
    window.dispatchEvent(new Event('resize'));
    flushSync();
    expect(time.style.fontSize).toBe('220px');
  });

  it('has_a_drag_region_and_the_close_button_closes_the_window', async () => {
    const t = mockTauri();
    mockWindows('timer');
    comp = mount(TimerWindow, { target: document.body });
    flushSync();
    expect(document.querySelector('[data-tauri-drag-region]')).not.toBeNull();
    document.querySelector<HTMLElement>('button[aria-label="Close timer"]')!.click();
    await vi.waitFor(() => expect(t.calls.some((c) => c.cmd === 'plugin:window|close')).toBe(true));
  });

  it('the_blink_interval_stops_when_the_window_unmounts', () => {
    show(snap({ urgency: 'blink', formattedRemaining: '00:04' }));
    expect(vi.getTimerCount()).toBe(1);
    unmount(comp!);
    comp = undefined;
    expect(vi.getTimerCount()).toBe(0);
  });

  it('a_failing_window_close_is_logged_not_an_unhandled_rejection', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    mockTauri({ 'plugin:window|close': () => { throw new Error('denied'); } });
    mockWindows('timer');
    comp = mount(TimerWindow, { target: document.body });
    flushSync();
    document.querySelector<HTMLElement>('button[aria-label="Close timer"]')!.click();
    await vi.waitFor(() => expect(err).toHaveBeenCalled());
    err.mockRestore();
  });
});
