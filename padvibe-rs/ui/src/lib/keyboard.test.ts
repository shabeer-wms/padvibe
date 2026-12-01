import { describe, expect, it } from 'vitest';
import { handleKey } from './keyboard';
import type { PadView } from './types';

const pad = (keyboardShortcut: string | null, state: PadView['state'] = 'stopped'): PadView => ({
  name: 'p', path: '/a.wav', color: null, isLooping: false, keyboardShortcut, midiNote: null,
  volume: 1, isBackground: false, faderId: null, deviceName: null, outputChannels: null,
  filterType: 'none', filterFrequency: 20000, state, positionSeconds: 0, durationSeconds: 1,
});
const pads = [pad('Q'), pad('W'), pad(null), pad('E', 'empty')];
const key = (k: string, init: KeyboardEventInit = {}) => new KeyboardEvent('keydown', { key: k, ...init });

describe('keyboard', () => {
  it('space_stops_all', () => {
    expect(handleKey(key(' '), { editing: false, pads })).toEqual({ type: 'stopAll' });
  });
  it('key_plays', () => {
    expect(handleKey(key('w'), { editing: false, pads })).toEqual({ type: 'play', i: 1 });
    expect(handleKey(key('W'), { editing: false, pads })).toEqual({ type: 'play', i: 1 });
  });
  it('shift_key_stops', () => {
    expect(handleKey(key('Q', { shiftKey: true, code: 'KeyQ' }), { editing: false, pads })).toEqual({ type: 'stop', i: 0 });
    const digits = [pad('1')];
    expect(handleKey(key('!', { shiftKey: true, code: 'Digit1' }), { editing: false, pads: digits })).toEqual({ type: 'stop', i: 0 });
  });
  it('keys_ignored_while_editing_a_name', () => {
    expect(handleKey(key(' '), { editing: true, pads })).toBeNull();
    expect(handleKey(key('q'), { editing: true, pads })).toBeNull();
  });
  it('held_key_repeats_are_ignored', () => {
    expect(handleKey(key('q', { repeat: true }), { editing: false, pads })).toBeNull();
  });
  it('keys_match_current_bank_only', () => {
    expect(handleKey(key('z'), { editing: false, pads })).toBeNull();
    expect(handleKey(key('e'), { editing: false, pads })).toBeNull(); // empty pad does nothing
    expect(handleKey(key('q', { ctrlKey: true }), { editing: false, pads })).toBeNull();
    expect(handleKey(key('q', { metaKey: true }), { editing: false, pads })).toBeNull();
  });
});
