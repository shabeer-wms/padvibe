import { describe, expect, it } from 'vitest';
import { formatHz, hzToPos, midiTriggerName, posToHz, shortcutFromEvent } from './dialogUtils';

const key = (init: KeyboardEventInit) => new KeyboardEvent('keydown', init);

describe('dialogUtils', () => {
  it('midi_trigger_names_follow_the_spec_encoding', () => {
    expect(midiTriggerName(10060)).toBe('Note 60 (Ch 1)');
    expect(midiTriggerName(10000 + 9 * 200 + 36)).toBe('Note 36 (Ch 10)');
    expect(midiTriggerName(30000 + 200 + 7)).toBe('CC 7 (Ch 2)');
    expect(midiTriggerName(50000 + 3)).toBe('PC 3 (Ch 1)');
    expect(midiTriggerName(42)).toBe('ID 42');
    expect(midiTriggerName(null)).toBe('');
  });

  it('filter_frequency_is_logarithmic_and_round_trips', () => {
    expect(posToHz(0)).toBe(20);
    expect(posToHz(1000)).toBe(20000);
    expect(posToHz(500)).toBe(632);
    for (const hz of [20, 440, 4200, 20000]) expect(Math.abs(posToHz(hzToPos(hz)) - hz)).toBeLessThan(hz * 0.01);
    expect(hzToPos(5)).toBe(0);
    expect(hzToPos(99999)).toBe(1000);
    expect(formatHz(632)).toBe('632 Hz');
    expect(formatHz(4200)).toBe('4.2 kHz');
    expect(formatHz(20000)).toBe('20 kHz');
  });

  it('shortcut_capture_ignores_modifiers_and_reads_the_unshifted_key', () => {
    expect(shortcutFromEvent(key({ key: 'Shift', code: 'ShiftLeft', shiftKey: true }))).toEqual({ type: 'ignore' });
    expect(shortcutFromEvent(key({ key: 'Control', code: 'ControlLeft' }))).toEqual({ type: 'ignore' });
    expect(shortcutFromEvent(key({ key: 'Meta', code: 'MetaLeft' }))).toEqual({ type: 'ignore' });
    expect(shortcutFromEvent(key({ key: 'CapsLock', code: 'CapsLock' }))).toEqual({ type: 'ignore' });
    expect(shortcutFromEvent(key({ key: 'w', code: 'KeyW', ctrlKey: true }))).toEqual({ type: 'ignore' });
    expect(shortcutFromEvent(key({ key: 'Escape', code: 'Escape' }))).toEqual({ type: 'cancel' });
    expect(shortcutFromEvent(key({ key: 'Tab', code: 'Tab' }))).toEqual({ type: 'cancel' });
    expect(shortcutFromEvent(key({ key: 'W', code: 'KeyW', shiftKey: true }))).toEqual({ type: 'key', key: 'W' });
    expect(shortcutFromEvent(key({ key: '!', code: 'Digit1', shiftKey: true }))).toEqual({ type: 'key', key: '1' });
    expect(shortcutFromEvent(key({ key: 'a', code: 'KeyQ' }))).toEqual({ type: 'key', key: 'A' }); // AZERTY label
    expect(shortcutFromEvent(key({ key: 'ф', code: 'KeyA' }))).toEqual({ type: 'key', key: 'Ф' });
    expect(shortcutFromEvent(key({ key: 'F5', code: 'F5' }))).toEqual({ type: 'key', key: 'F5' });
    expect(shortcutFromEvent(key({ key: ' ', code: 'Space' }))).toEqual({
      type: 'error',
      message: 'Space is reserved for Stop all',
    });
  });
});
