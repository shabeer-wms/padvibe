import { describe, expect, it } from 'vitest';
import { handleKey, handleKeyUp, keyOf, isComposing, isTypingTarget } from './keyboard';
import type { PadView } from './types';

const pad = (keyboardShortcut: string | null, state: PadView['state'] = 'stopped'): PadView => ({
  name: 'p', path: '/a.wav', color: null, isLooping: false, keyboardShortcut, midiNote: null,
  volume: 1, isBackground: false, faderId: null, deviceName: null, outputChannels: null, sendProgram: true, programVolume: 1,
  filterType: 'none', filterFrequency: 20000,
  playMode: 'toggle', fadeInMs: 0, fadeOutMs: 0, chokeGroup: null, kind: 'sample', trimStart: 0, trimEnd: null, followNext: false, state, positionSeconds: 0, durationSeconds: 1,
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
  it('shift_key_restarts', () => {
    expect(handleKey(key('Q', { shiftKey: true, code: 'KeyQ' }), { editing: false, pads })).toEqual({ type: 'restart', i: 0 });
    const digits = [pad('1')];
    expect(handleKey(key('!', { shiftKey: true, code: 'Digit1' }), { editing: false, pads: digits })).toEqual({ type: 'restart', i: 0 });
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
    expect(handleKey(key('Ф', { code: 'KeyA', shiftKey: true }), { editing: false, pads: ru })).toEqual({ type: 'restart', i: 0 });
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

  describe('Space and Enter on a control that activates itself', () => {
    const ctx = { editing: false, pads };
    /** Dispatch on a real element so `e.target` is it, as in the window handler. */
    const fire = (html: string, init: KeyboardEventInit, inner?: string) => {
      const host = document.createElement('div');
      host.innerHTML = html;
      const el = (inner ? host.querySelector(inner) : host.firstElementChild) as HTMLElement;
      let r: ReturnType<typeof handleKey> | undefined;
      el.addEventListener('keydown', (e) => (r = handleKey(e, ctx)));
      el.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, ...init }));
      return r;
    };
    const controls = [
      '<button>Forward</button>',
      '<div role="button" tabindex="0">x</div>',
      '<div role="menuitem">x</div>',
      '<div role="menuitemcheckbox">x</div>',
      '<div role="menuitemradio">x</div>',
      '<a href="#x">x</a>',
      '<details><summary>x</summary></details>',
    ];

    it.each(controls)('Space and Enter on %s are not shortcuts', (html) => {
      expect(fire(html, { key: ' ' }, html.includes('summary') ? 'summary' : undefined)).toBeNull();
      expect(fire(html, { key: 'Enter' }, html.includes('summary') ? 'summary' : undefined)).toBeNull();
    });

    it('a target inside a control counts as the control', () => {
      expect(fire('<button><svg><path/></svg></button>', { key: ' ' }, 'path')).toBeNull();
    });

    it('pad keys and Shift+key still work from a control', () => {
      expect(fire('<button>x</button>', { key: 'w', code: 'KeyW' })).toEqual({ type: 'play', i: 1 });
      expect(fire('<button>x</button>', { key: 'Q', code: 'KeyQ', shiftKey: true })).toEqual({ type: 'restart', i: 0 });
    });

    it('Space still stops everything from the page, a non-control and a slider (it does nothing there)', () => {
      expect(fire('<div>x</div>', { key: ' ' })).toEqual({ type: 'stopAll' });
      expect(fire('<div role="slider" tabindex="0">x</div>', { key: ' ' })).toEqual({ type: 'stopAll' });
    });

    it('a pad tile button opts out: Space there is stop-all, as ever', () => {
      expect(fire('<button data-space-stops>x</button>', { key: ' ' })).toEqual({ type: 'stopAll' });
    });
  });
  describe('pad features', () => {
    it('escape_is_panic', () => {
      expect(handleKey(key('Escape'), { editing: false, pads })).toEqual({ type: 'panic' });
      expect(handleKey(key('Escape'), { editing: true, pads })).toBeNull();
    });
    it('cmd_brackets_are_left_to_the_native_menu', () => {
      expect(handleKey(key('[', { code: 'BracketLeft', metaKey: true }), { editing: false, pads })).toBeNull();
      expect(handleKey(key(']', { code: 'BracketRight', ctrlKey: true }), { editing: false, pads })).toBeNull();
    });
    it('keyup_releases_only_hold_pads', () => {
      const up = (k: string) => new KeyboardEvent('keyup', { key: k });
      const hold = [{ ...pad('Q'), playMode: 'hold' as const }, pad('W')];
      expect(handleKeyUp(up('q'), { editing: false, pads: hold })).toBe(0);
      expect(handleKeyUp(up('w'), { editing: false, pads: hold })).toBeNull();
      expect(handleKeyUp(up('q'), { editing: true, pads: hold })).toBeNull();
    });
  });
});
