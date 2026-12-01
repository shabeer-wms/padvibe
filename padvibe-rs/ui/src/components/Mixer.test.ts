import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { key } from '../test/faderEvents';
import { mockTauri } from '../test/mockTauri';
import { pad } from '../test/fixtures';
import { levels, state, transport } from '../lib/stores';
import type { StateSnapshot } from '../lib/types';
import Mixer from './Mixer.svelte';

/** Mask height of the last meter draw per strip name: 0 = bar full, 200 = bar dark. */
const lastMask = new Map<string, number>();
let comp: ReturnType<typeof mount> | undefined;
let tauri: ReturnType<typeof mockTauri>;

beforeEach(() => {
  vi.useFakeTimers();
  lastMask.clear();
  HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement) {
    const ctx = {
      fillStyle: '' as unknown,
      setTransform() {},
      createLinearGradient: () => ({ addColorStop() {} }),
      fillRect: (_x: number, y: number, _w: number, h: number) => {
        if (y === 0 && typeof ctx.fillStyle === 'string' && h !== 2)
          lastMask.set(this.closest('.strip')!.querySelector('.name')!.textContent!.trim(), h);
      },
    };
    return ctx;
  } as never;
  tauri = mockTauri();
});
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  state.set(null);
  transport.set(null);
  levels.set(null);
  vi.useRealTimers();
});

const snap = () =>
  ({
    banks: [{ id: 'b', name: 'Main', pads: [pad({ faderId: 'f1' })] }],
    activeBank: 0,
    masterVolume: 1,
    faders: [{ id: 'f1', name: 'Music', volume: 0.5, midiCc: null }],
    settings: {},
  }) as unknown as StateSnapshot;
const tp = (n: number) =>
  ({ pads: Array.from({ length: n }, () => ({ state: 'playing', positionSeconds: 1, durationSeconds: 9 })), activeVoices: 1 }) as never;

function run(pads: number) {
  state.set(snap());
  transport.set(tp(pads));
  comp = mount(Mixer, { target: document.body });
  flushSync();
  levels.set({ peakL: 1, peakR: 1, rmsL: 0, rmsR: 0 });
  vi.advanceTimersByTime(16);
}

describe('Mixer', () => {
  it('a_playing_faders_meter_shows_the_master_level_without_applying_the_fader_twice', () => {
    run(1);
    expect(lastMask.get('Music')).toBe(0); // master peak 1.0 already includes the fader's gain
    expect(lastMask.get('Master')).toBe(0);
  });

  it('a_stale_transport_of_another_length_does_not_light_fader_meters', () => {
    run(3); // bank has 1 pad, transport describes 3: indexes cannot be trusted
    expect(lastMask.get('Music')).toBe(200);
    expect(lastMask.get('Master')).toBe(0);
  });

  it('every_strip_uses_the_shared_fader_and_sends_positions', () => {
    run(1);
    const sliders = [...document.querySelectorAll<HTMLElement>('[role=slider]')];
    expect(sliders.map((e) => e.getAttribute('aria-label'))).toEqual(['Music volume', 'Master volume']);
    expect(sliders.map((e) => e.getAttribute('aria-valuetext'))).toEqual(['-18.1 dB', '0.0 dB']);
    key(sliders[0], 'End');
    key(sliders[1], 'ArrowDown', { shiftKey: true });
    expect(tauri.lastArgs('update_fader_volume')).toEqual({ idx: 0, volume: 1 });
    expect(tauri.lastArgs('update_master_volume')).toEqual({ volume: 0.95 });
  });

  it('a_mapped_fader_follows_midi_and_pulses_its_cc_label_but_an_unmapped_one_does_not', () => {
    const s = snap();
    s.faders = [
      { id: 'f1', name: 'Music', volume: 0.5, midiCc: 7 },
      { id: 'f2', name: 'Voice', volume: 0.5, midiCc: null },
    ];
    state.set(s);
    transport.set(tp(1));
    comp = mount(Mixer, { target: document.body });
    flushSync();
    const [music, voice] = [...document.querySelectorAll<HTMLElement>('.strip')];
    expect(music.querySelector('.cc')!.textContent).toBe('CC7');
    expect(music.querySelector('.cc.pulse')).toBeNull();
    state.set({ ...s, faders: [{ ...s.faders[0], volume: 0.8 }, { ...s.faders[1], volume: 0.8 }] });
    flushSync();
    expect(music.querySelector('[role=slider]')!.getAttribute('aria-valuenow')).toBe('80');
    expect(music.querySelector('.pct')!.textContent).toBe('80%');
    expect(music.querySelector('.cc.pulse')).not.toBeNull();
    expect(voice.querySelector('.cc.pulse')).toBeNull();
    vi.advanceTimersByTime(500);
    flushSync();
    expect(music.querySelector('.cc.pulse')).toBeNull();
  });
});
