import { describe, expect, it } from 'vitest';
import { handleKey, keyOf, isComposing, isTypingTarget } from './keyboard';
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
  it('matches_the_layout_label_not_the_physical_key', () => {
    // AZERTY: the key labelled A sits on physical KeyQ
    const az = [pad('A'), pad('Q')];
    expect(handleKey(key('a', { code: 'KeyQ' }), { editing: false, pads: az })).toEqual({ type: 'play', i: 0 });
    expect(handleKey(key('q', { code: 'KeyA' }), { editing: false, pads: az })).toEqual({ type: 'play', i: 1 });
    expect(keyOf(key('a', { code: 'KeyQ' }))).toBe('A');
  });
  it('matches_non_latin_labels', () => {
    const ru = [pad('Ф'), pad('م')];
    expect(handleKey(key('ф', { code: 'KeyA' }), { editing: false, pads: ru })).toEqual({ type: 'play', i: 0 });
    expect(handleKey(key('Ф', { code: 'KeyA', shiftKey: true }), { editing: false, pads: ru })).toEqual({ type: 'stop', i: 0 });
    expect(handleKey(key('م', { code: 'KeyJ' }), { editing: false, pads: ru })).toEqual({ type: 'play', i: 1 });
  });
  it('shift_digit_and_dead_keys_fall_back_to_the_code', () => {
    expect(keyOf(key('!', { code: 'Digit1', shiftKey: true }))).toBe('1');
    expect(keyOf(key('@', { code: 'Digit2', shiftKey: true }))).toBe('2');
    expect(keyOf(key('Dead', { code: 'KeyE' }))).toBe('E');
    expect(keyOf(key('F5', { code: 'F5' }))).toBe('F5');
  });
  it('ime_composition_keys_are_ignored', () => {
    expect(handleKey(key('q', { isComposing: true }), { editing: false, pads })).toBeNull();
    const e = key('q'); Object.defineProperty(e, 'keyCode', { value: 229 });
    expect(isComposing(e)).toBe(true);
    expect(handleKey(e, { editing: false, pads })).toBeNull();
    expect(isComposing(key('Enter'))).toBe(false);
  });
  it('only_text_entry_counts_as_typing', () => {
    const mk = (html: string) => { const d = document.createElement('div'); d.innerHTML = html; return d.firstElementChild as HTMLElement; };
    expect(isTypingTarget(mk('<input type="text">'))).toBe(true);
    expect(isTypingTarget(mk('<input>'))).toBe(true);
    expect(isTypingTarget(mk('<input type="search">'))).toBe(true);
    expect(isTypingTarget(mk('<textarea></textarea>'))).toBe(true);
    expect(isTypingTarget(mk('<select></select>'))).toBe(true);
    expect(isTypingTarget(mk('<div contenteditable="true"></div>'))).toBe(true);
    expect(isTypingTarget(mk('<span contenteditable="true"><b>x</b></span>').firstElementChild as HTMLElement)).toBe(true);
    expect(isTypingTarget(mk('<input type="range">'))).toBe(false);
    expect(isTypingTarget(mk('<input type="checkbox">'))).toBe(false);
    expect(isTypingTarget(mk('<input type="radio">'))).toBe(false);
    expect(isTypingTarget(mk('<button></button>'))).toBe(false);
    expect(isTypingTarget(null)).toBe(false);
  });
});
