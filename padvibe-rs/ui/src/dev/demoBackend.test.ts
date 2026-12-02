import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { StateSnapshot } from '../lib/types';

import { startDemo } from './demoBackend';

// The demo's state lives in the module, so the tests below build on each other; its IPC mock is
// cleared after every test, hence installed again here, and its tickers must not outlive a test.
beforeEach(() => {
  vi.useFakeTimers();
  startDemo();
});
afterEach(() => vi.clearAllTimers());

const pads = async () => {
  const s = await invoke<StateSnapshot>('get_state');
  return s.banks[s.activeBank].pads;
};

describe('demo backend pads', () => {
  it('add_pad_appends_an_empty_pad_and_publishes_the_state', async () => {
    const seen: number[] = [];
    await listen<StateSnapshot>('state', (e) => seen.push(e.payload.banks[0].pads.length));
    const n = (await pads()).length;
    await invoke('add_pad');
    const after = await pads();
    expect(after).toHaveLength(n + 1);
    expect(after.at(-1)).toMatchObject({ name: `Pad ${n + 1}`, state: 'empty', path: null, isBackground: false });
    await vi.waitFor(() => expect(seen).toContain(n + 1));
  });

  it('remove_pad_shifts_later_pads_up', async () => {
    const before = await pads();
    await invoke('remove_pad', { i: 0 });
    const after = await pads();
    expect(after).toHaveLength(before.length - 1);
    expect(after[0].name).toBe(before[1].name);
  });

  it('the_last_pad_of_a_bank_cannot_be_removed', async () => {
    await invoke('switch_tab', { i: 2 }); // Live set
    while ((await pads()).length > 1) await invoke('remove_pad', { i: 0 });
    await expect(invoke('remove_pad', { i: 0 })).rejects.toThrow(/last pad/i);
    expect(await pads()).toHaveLength(1);
  });

  it('assigning_a_fader_takes_its_volume', async () => {
    await invoke('switch_tab', { i: 0 });
    await invoke('assign_pad_fader', { i: 0, fader: 'f2' });
    const s = await invoke<StateSnapshot>('get_state');
    expect(s.banks[0].pads[0]).toMatchObject({ faderId: 'f2', volume: s.faders.find((f) => f.id === 'f2')!.volume });
  });
});

type Hook = { midiCc(cc: number, value: number): void; midiSweep(cc: number, from: number, to: number, ms: number): Promise<void> };
const hook = () => (window as unknown as { __padvibeDemo: Hook }).__padvibeDemo;
const snapshot = () => invoke<StateSnapshot>('get_state');
const allPads = (s: StateSnapshot) => s.banks.flatMap((b) => b.pads);

describe('demo backend faders', () => {
  it('moving_a_fader_overwrites_the_volume_of_every_linked_pad_in_every_bank', async () => {
    await invoke('update_fader_volume', { idx: 0, volume: 0.37 });
    const s = await snapshot();
    expect(s.faders[0].volume).toBe(0.37);
    const linked = allPads(s).filter((p) => p.faderId === s.faders[0].id);
    expect(linked.length).toBeGreaterThan(3);
    expect(linked.every((p) => p.volume === 0.37)).toBe(true);
    expect(allPads(s).filter((p) => p.faderId === s.faders[1].id).every((p) => p.volume !== 0.37)).toBe(true);
  });

  it('fader_volume_is_clamped_to_a_position', async () => {
    await invoke('update_fader_volume', { idx: 0, volume: 3 });
    expect((await snapshot()).faders[0].volume).toBe(1);
  });

  it('state_events_for_continuous_changes_are_coalesced_to_about_30_hz', async () => {
    const seen: number[] = [];
    await listen<StateSnapshot>('state', (e) => seen.push(e.payload.faders[0].volume));
    vi.advanceTimersByTime(100);
    for (let k = 0; k < 20; k++) await invoke('update_fader_volume', { idx: 0, volume: k / 20 });
    expect(seen.length).toBeLessThanOrEqual(1); // the first goes out at once, the rest wait
    vi.advanceTimersByTime(40);
    await vi.waitFor(() => expect(seen.length).toBe(2));
    expect(seen.at(-1)).toBe(19 / 20); // the trailing event carries the newest value
    vi.advanceTimersByTime(500);
    expect(seen).toHaveLength(2);
  });

  it('midiCc_sets_the_mapped_fader_to_value_over_127_and_its_linked_pads', async () => {
    hook().midiCc(8, 127);
    let s = await snapshot();
    expect(s.faders.find((f) => f.midiCc === 8)!.volume).toBe(1);
    hook().midiCc(8, 64);
    s = await snapshot();
    const f = s.faders.find((x) => x.midiCc === 8)!;
    expect(f.volume).toBeCloseTo(64 / 127, 10);
    expect(allPads(s).filter((p) => p.faderId === f.id).every((p) => p.volume === f.volume)).toBe(true);
    expect(s.faders.filter((x) => x !== f).every((x) => x.volume !== f.volume)).toBe(true);
  });

  it('midiCc_for_an_unmapped_controller_changes_nothing', async () => {
    const before = JSON.stringify((await snapshot()).faders);
    hook().midiCc(99, 10);
    expect(JSON.stringify((await snapshot()).faders)).toBe(before);
  });

  it('midiSweep_feeds_7_bit_steps_at_about_100_hz_and_resolves_at_the_end', async () => {
    const volumes: number[] = [];
    await listen<StateSnapshot>('state', (e) => volumes.push(e.payload.faders.find((f) => f.midiCc === 9)!.volume));
    let done = false;
    const run = hook().midiSweep(9, 0, 127, 1000).then(() => (done = true));
    vi.advanceTimersByTime(995);
    expect(done).toBe(false);
    vi.advanceTimersByTime(20);
    await run;
    expect(done).toBe(true);
    expect((await snapshot()).faders.find((f) => f.midiCc === 9)!.volume).toBe(1);
    expect(volumes.length).toBeGreaterThan(20); // about 30 per second, not one per CC step
    expect(volumes.length).toBeLessThan(45);
    expect(volumes.every((v, i) => i === 0 || v >= volumes[i - 1])).toBe(true);
    expect(volumes.every((v) => Math.abs(v * 127 - Math.round(v * 127)) < 1e-9)).toBe(true);
  });
});

describe('demo backend devices (top-bar popovers)', () => {
  const snap = () => invoke<StateSnapshot>('get_state');

  it('select_audio_device_marks_one_device_and_null_means_the_system_default', async () => {
    await invoke('select_audio_device', { name: 'Scarlett 18i20' });
    let s = await snap();
    expect(s.audioDevices.filter((d) => d.isSelected).map((d) => d.name)).toEqual(['Scarlett 18i20']);
    await invoke('select_audio_device', { name: null });
    s = await snap();
    expect(s.settings.selectedAudioDeviceName).toBeNull();
    expect(s.audioDevices.some((d) => d.isSelected)).toBe(false);
  });

  it('midi_connect_then_disconnect_and_master_volume_and_theme_and_grid_columns', async () => {
    await invoke('midi_connect', { name: 'Launchpad Mini' });
    expect((await snap()).midiDevices.find((d) => d.connected)?.name).toBe('Launchpad Mini');
    await invoke('midi_disconnect');
    expect((await snap()).midiDevices.some((d) => d.connected)).toBe(false);
    await invoke('update_master_volume', { volume: 0.25 });
    await invoke('set_setting', { key: 'themeMode', value: 'light' });
    await invoke('set_setting', { key: 'gridColumns', value: '8' });
    const s = await snap();
    expect([s.masterVolume, s.settings.themeMode, s.settings.gridColumns]).toEqual([0.25, 'light', 8]);
  });
});

describe('demo backend pad features', () => {
  const idx = async (name: string) => (await pads()).findIndex((p) => p.name === name);
  const at = async (name: string) => (await pads())[await idx(name)];

  it('play_modes_restart_stop_ignore_and_hold_release', async () => {
    const i = await idx('Crowd Cheer');
    await invoke('set_pad_play_mode', { i, mode: 'stop' });
    await invoke('play_pad', { i });
    await vi.advanceTimersByTimeAsync(200);
    expect((await at('Crowd Cheer')).state).toBe('playing');
    await invoke('play_pad', { i });
    expect((await at('Crowd Cheer')).state).toBe('stopped');
    await invoke('set_pad_play_mode', { i, mode: 'hold' });
    await invoke('play_pad', { i });
    await invoke('play_pad', { i }); // a repeat while starting does nothing
    await invoke('trigger_release', { i });
    expect((await at('Crowd Cheer')).state).toBe('stopped');
    await expect(invoke('set_pad_play_mode', { i, mode: 'loud' })).rejects.toThrow();
  });

  it('panic_stop_and_stop_all_pads_stop_everything', async () => {
    const i = await idx('Bell');
    await invoke('play_pad', { i });
    await vi.advanceTimersByTimeAsync(200);
    await invoke('panic_stop');
    expect((await pads()).some((p) => p.state === 'playing' && !p.isBackground)).toBe(false);
    const s = await idx('Stop all');
    expect((await pads())[s]).toMatchObject({ kind: 'stopAll', state: 'empty' });
    await expect(invoke('assign_file', { i: s, path: '/x.wav' })).rejects.toThrow(/Stop all/);
  });

  it('move_pad_moves_swaps_and_copies', async () => {
    const before = await pads();
    const from = before.findIndex((p) => p.name === 'Typing');
    const empty = before.findIndex((p) => p.state === 'empty' && p.kind === 'sample' && !p.isBackground);
    await invoke('move_pad', { from, to: empty, mode: 'move' });
    let after = await pads();
    expect(after[empty].name).toBe('Typing');
    expect(after[from]).toMatchObject({ state: 'empty', name: `Pad ${from + 1}` });
    await invoke('move_pad', { from: empty, to: from, mode: 'swap' });
    await invoke('move_pad', { from, to: empty, mode: 'copy' });
    after = await pads();
    expect(after[empty]).toMatchObject({ name: 'Typing', keyboardShortcut: null });
    expect(after[from].name).toBe('Typing');
  });

  it('setters_validate_and_detect_trim_returns_the_region', async () => {
    const i = await idx('Laugh Track');
    await invoke('set_pad_fades', { i, fadeInMs: -5, fadeOutMs: 20000 });
    expect(await at('Laugh Track')).toMatchObject({ fadeInMs: 0, fadeOutMs: 10000 });
    await expect(invoke('set_pad_choke', { i, group: 9 })).rejects.toThrow();
    await invoke('set_pad_choke', { i, group: 2 });
    await invoke('set_pad_follow', { i, on: true });
    await invoke('set_pad_color', { i, color: 0xff3366cc });
    expect(await at('Laugh Track')).toMatchObject({ chokeGroup: 2, followNext: true, color: 0xff3366cc });
    const r = await invoke<{ start: number; end: number }>('detect_pad_trim', { i });
    expect(r.start).toBeGreaterThan(0);
    expect(await at('Laugh Track')).toMatchObject({ trimStart: r.start, trimEnd: r.end });
    await expect(invoke('set_pad_trim', { i, start: 5, end: 5.01 })).rejects.toThrow();
    await invoke('set_setting', { key: 'padRemaining', value: 'false' });
    expect((await invoke<StateSnapshot>('get_state')).settings.padRemaining).toBe(false);
  });

  it('next_and_prev_bank_clamp', async () => {
    const s0 = await invoke<StateSnapshot>('get_state');
    await invoke('switch_tab', { i: 0 });
    expect(await invoke('prev_bank')).toBe(false);
    expect(await invoke('next_bank')).toBe(true);
    expect((await invoke<StateSnapshot>('get_state')).activeBank).toBe(1);
    await invoke('switch_tab', { i: s0.activeBank });
  });
});
