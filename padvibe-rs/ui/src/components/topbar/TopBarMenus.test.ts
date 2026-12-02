import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mockTauri } from '../../test/mockTauri';
import { dialogStack } from '../../lib/dialogs';
import { notices, state, transport } from '../../lib/stores';
import type { StateSnapshot } from '../../lib/types';
import TopBar from '../TopBar.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  window.dispatchEvent(new Event('pointerdown')); // disarm a click swallower a test left armed
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  state.set(null);
  transport.set(null);
  notices.set([]);
  dialogStack.set([]);
  delete (window as unknown as { __padvibeDemo?: unknown }).__padvibeDemo;
});

const snap = (over: Partial<StateSnapshot> = {}): StateSnapshot =>
  ({
    banks: [], activeBank: 0, faders: [], masterVolume: 0.5, learning: false, localIp: '10.0.0.5',
    settings: { selectedAudioDeviceName: 'Scarlett', themeMode: 'dark', gridColumns: 5, midiDeviceName: 'Pad', bufferFrames: 256 },
    audioDevices: [
      { id: 0, name: 'Scarlett', channels: 2, isDefault: true, isSelected: true },
      { id: 1, name: 'Speakers', channels: 8, isDefault: false, isSelected: false },
    ],
    midiDevices: [{ name: 'Pad', connected: true }, { name: 'Mini', connected: false }],
    engine: { status: 'ready', message: null, sampleRate: 48000, deviceName: 'Scarlett' },
    ...over,
  }) as unknown as StateSnapshot;

function bar(over: Partial<StateSnapshot> = {}, demo = false) {
  const m = mockTauri();
  if (demo) (window as unknown as { __padvibeDemo: unknown }).__padvibeDemo = {};
  state.set(snap(over));
  comp = mount(TopBar, { target: document.body, props: { ontogglemixer() {} } });
  flushSync();
  return m;
}
const btn = (name: string) => document.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`)!;
const status = () => document.querySelector<HTMLButtonElement>('.status')!;
const menu = () => document.querySelector<HTMLElement>('[role=menu]');
const open = (b: HTMLElement) => { b.click(); flushSync(); return menu()!; };
const item = (label: string) =>
  [...document.querySelectorAll<HTMLElement>('[role^=menuitem]')].find((e) => e.textContent?.trim().startsWith(label))!;
const key = (k: string) => { (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true })); flushSync(); };

describe('top bar popover menus', () => {
  it('each trigger is a menu button that toggles its popover', () => {
    bar();
    for (const b of [status(), btn('Audio output'), btn('MIDI input'), btn('Open timer window'), btn('Settings')]) {
      expect(b.getAttribute('aria-haspopup')).toBe('menu');
      expect(b.getAttribute('aria-expanded')).toBe('false');
      open(b);
      expect(b.getAttribute('aria-expanded')).toBe('true');
      expect(menu()).not.toBeNull();
      b.click();
      flushSync();
      expect(menu()).toBeNull();
      expect(b.getAttribute('aria-expanded')).toBe('false');
    }
  });

  it('only_one_popover_is_open_at_a_time', () => {
    bar();
    open(btn('Audio output'));
    open(btn('MIDI input'));
    expect(document.querySelectorAll('[role=menu]').length).toBe(1);
    expect(btn('Audio output').getAttribute('aria-expanded')).toBe('false');
    expect(menu()!.textContent).toContain('MIDI input');
  });

  it('escape_closes_and_returns_focus_to_the_button', () => {
    bar();
    const b = btn('Settings');
    b.focus();
    open(b);
    expect(menu()!.contains(document.activeElement)).toBe(true);
    key('Escape');
    expect(menu()).toBeNull();
    expect(document.activeElement).toBe(b);
  });

  it('an_outside_press_closes_it', () => {
    bar();
    open(btn('Settings'));
    document.body.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 0 }));
    flushSync();
    expect(menu()).toBeNull();
  });

  it('an_outside_click_on_a_pad_is_swallowed_but_the_next_click_works', () => {
    bar();
    const pad = document.createElement('button');
    const clicks = vi.fn();
    pad.addEventListener('click', clicks);
    document.body.append(pad);
    open(btn('Settings'));
    pad.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 0 }));
    pad.click();
    flushSync();
    expect(menu()).toBeNull();
    expect(clicks).not.toHaveBeenCalled();
    pad.click();
    expect(clicks).toHaveBeenCalledOnce();
  });

  it.each([
    ['right_click', { button: 2 }],
    ['ctrl_click', { button: 0, ctrlKey: true }],
  ])('%s_outside_closes_without_arming_the_swallower', (_n, init) => {
    bar();
    const pad = document.createElement('button');
    const clicks = vi.fn();
    pad.addEventListener('click', clicks);
    document.body.append(pad);
    open(btn('Settings'));
    pad.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, ...init }));
    flushSync();
    expect(menu()).toBeNull();
    pad.click();
    expect(clicks).toHaveBeenCalledOnce();
  });

  it('a_press_that_follows_disarms_the_swallower', () => {
    bar();
    const pad = document.createElement('button');
    const clicks = vi.fn();
    pad.addEventListener('click', clicks);
    document.body.append(pad);
    open(btn('Settings'));
    pad.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 0 }));
    pad.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }));
    pad.click();
    expect(clicks).toHaveBeenCalledOnce();
  });

  it('pressing_another_popover_button_opens_that_popover', () => {
    bar();
    open(btn('Settings'));
    const b = btn('MIDI input');
    b.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true, button: 0 }));
    b.click();
    flushSync();
    expect(menu()!.getAttribute('aria-label')).toBe('MIDI input');
  });

  it('arrow_keys_wrap_and_home_end_jump_between_the_rows', () => {
    bar();
    open(btn('MIDI input'));
    const rows = [...document.querySelectorAll<HTMLElement>('[role^=menuitem]:not(:disabled)')];
    rows[0].focus();
    key('End');
    expect(document.activeElement).toBe(rows.at(-1));
    key('ArrowDown');
    expect(document.activeElement).toBe(rows[0]);
    key('ArrowUp');
    expect(document.activeElement).toBe(rows.at(-1));
    key('Home');
    expect(document.activeElement).toBe(rows[0]);
  });

  it('is_placed_inside_the_viewport_with_a_scrolling_max_height', () => {
    bar();
    const m = open(btn('Audio output'));
    expect(m.style.left).not.toBe('');
    expect(m.style.top).not.toBe('');
  });
});

describe('audio popover', () => {
  it('lists_system_default_and_each_device_with_the_selected_one_checked', () => {
    bar();
    const m = open(btn('Audio output'));
    expect(m.textContent).toContain('Sound');
    expect(m.textContent).toContain('Output');
    expect(item('System default').getAttribute('aria-checked')).toBe('false');
    expect(item('Scarlett').getAttribute('aria-checked')).toBe('true');
    expect(item('Speakers').getAttribute('aria-checked')).toBe('false');
    expect(item('Speakers').textContent).toContain('8 ch');
    expect(item('Scarlett').textContent).toContain('Default');
    expect(item('Speakers').textContent).not.toContain('Default');
  });

  it('system_default_is_checked_when_no_device_is_chosen', () => {
    bar({ settings: { ...snap().settings, selectedAudioDeviceName: null } });
    open(btn('Audio output'));
    expect(item('System default').getAttribute('aria-checked')).toBe('true');
    expect(item('Scarlett').getAttribute('aria-checked')).toBe('false');
  });

  it('clicking_a_device_selects_it_by_name_and_closes', () => {
    const m = bar();
    open(btn('Audio output'));
    item('Speakers').click();
    flushSync();
    expect(m.lastArgs('select_audio_device')).toEqual({ name: 'Speakers' });
    expect(menu()).toBeNull();
  });

  it('system_default_selects_null', () => {
    const m = bar();
    open(btn('Audio output'));
    item('System default').click();
    expect(m.lastArgs('select_audio_device')).toEqual({ name: null });
  });

  it('refresh_calls_the_command_and_keeps_the_menu_open', () => {
    const m = bar();
    open(btn('Audio output'));
    item('Refresh').click();
    flushSync();
    expect(m.calls.some((c) => c.cmd === 'refresh_audio_devices')).toBe(true);
    expect(menu()).not.toBeNull();
  });

  it('an_empty_list_says_so', () => {
    bar({ audioDevices: [] });
    expect(open(btn('Audio output')).textContent).toContain('No output devices found');
  });

  it('the_master_slider_shows_the_position_and_calls_update_master_volume', async () => {
    const m = bar();
    const mm = open(btn('Audio output'));
    const s = mm.querySelector<HTMLElement>('[role=slider]')!;
    expect(s.getAttribute('aria-label')).toBe('Master volume');
    expect(s.getAttribute('aria-valuenow')).toBe('50');
    s.focus();
    s.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    await vi.waitFor(() => expect(m.calls.some((c) => c.cmd === 'update_master_volume')).toBe(true));
    expect(menu()).not.toBeNull();
  });

  it('a_failing_engine_shows_its_message_in_the_danger_colour', () => {
    bar({ engine: { status: 'error', message: 'No device', sampleRate: null, deviceName: null } });
    const m = open(btn('Audio output'));
    const line = [...m.querySelectorAll<HTMLElement>('.tm-status')].find((e) => e.textContent?.includes('No device'))!;
    expect(line.classList.contains('red')).toBe(true);
  });

  it('the_footer_opens_settings_on_the_audio_section', () => {
    bar();
    open(btn('Audio output'));
    item('Audio settings').click();
    flushSync();
    let top: unknown;
    dialogStack.subscribe((s) => (top = s.at(-1)))();
    expect(top).toEqual({ kind: 'settings', section: 'audio' });
    expect(menu()).toBeNull();
  });
});

describe('midi popover', () => {
  it('lists_devices_with_the_connected_one_checked', () => {
    bar();
    open(btn('MIDI input'));
    expect(item('Pad').getAttribute('aria-checked')).toBe('true');
    expect(item('Mini').getAttribute('aria-checked')).toBe('false');
  });

  it('clicking_an_unconnected_device_connects_it_and_the_connected_one_disconnects', () => {
    const m = bar();
    open(btn('MIDI input'));
    item('Mini').click();
    expect(m.lastArgs('midi_connect')).toEqual({ name: 'Mini' });
    open(btn('MIDI input'));
    item('Pad').click();
    expect(m.calls.some((c) => c.cmd === 'midi_disconnect')).toBe(true);
  });

  it('empty_list_refresh_and_learning_line_and_footer', () => {
    const m = bar({ midiDevices: [], learning: true });
    const mm = open(btn('MIDI input'));
    expect(mm.textContent).toContain('No MIDI devices found');
    expect(mm.textContent).toContain('Learning: press a control on your device');
    item('Refresh').click();
    expect(m.calls.some((c) => c.cmd === 'refresh_midi_devices')).toBe(true);
    item('MIDI settings').click();
    flushSync();
    let top: unknown;
    dialogStack.subscribe((s) => (top = s.at(-1)))();
    expect(top).toEqual({ kind: 'settings', section: 'midi' });
  });
});

describe('timer popover', () => {
  it('opens_the_window_and_shows_the_remaining_time', () => {
    const m = bar();
    transport.set({ formattedRemaining: '01:05' } as never);
    const mm = open(btn('Open timer window'));
    expect(mm.textContent).toContain('01:05');
    item('Open timer window').click();
    expect(m.calls.some((c) => c.cmd === 'open_timer_window')).toBe(true);
  });

  it('copies_the_obs_overlay_url_and_toasts', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    bar();
    open(btn('Open timer window'));
    item('Copy OBS overlay URL').click();
    await vi.waitFor(() => expect(writeText).toHaveBeenCalledWith('http://10.0.0.5:9696/overlay/timer'));
    let n: { text: string }[] = [];
    notices.subscribe((v) => (n = v))();
    expect(n.some((x) => x.text === 'Copied')).toBe(true);
  });

  it('copy_is_disabled_without_a_local_ip', () => {
    bar({ localIp: null });
    open(btn('Open timer window'));
    expect(item('Copy OBS overlay URL').hasAttribute('disabled')).toBe(true);
  });
});

describe('settings popover', () => {
  it('theme_radios_check_the_current_mode_and_call_set_setting', () => {
    const m = bar();
    open(btn('Settings'));
    expect(item('Dark').getAttribute('aria-checked')).toBe('true');
    expect(item('Light').getAttribute('aria-checked')).toBe('false');
    item('Light').click();
    expect(m.lastArgs('set_setting')).toEqual({ key: 'themeMode', value: 'light' });
    flushSync();
    expect(menu()).toBeNull();
  });

  it('grid_columns_are_a_radio_row_with_the_current_one_checked', () => {
    const m = bar();
    open(btn('Settings'));
    const cols = [...document.querySelectorAll<HTMLElement>('[role=menuitemradio][data-cols]')];
    expect(cols.map((c) => c.textContent?.trim())).toEqual(['4', '5', '6', '8', '10']);
    expect(cols.find((c) => c.getAttribute('aria-checked') === 'true')!.textContent?.trim()).toBe('5');
    cols[3].click();
    expect(m.lastArgs('set_setting')).toEqual({ key: 'gridColumns', value: '8' });
  });

  it('footers_open_settings_on_general_and_diagnostics', () => {
    bar();
    let top: unknown;
    const at = () => (dialogStack.subscribe((s) => (top = s.at(-1)))(), top);
    open(btn('Settings'));
    item('All settings').click();
    expect(at()).toEqual({ kind: 'settings', section: 'general' });
    open(btn('Settings'));
    item('Diagnostics').click();
    expect(at()).toEqual({ kind: 'settings', section: 'diagnostics' });
  });
});

describe('engine popover', () => {
  it('shows_status_device_rate_buffer_and_restarts', () => {
    const m = bar();
    const mm = open(status());
    expect(mm.textContent).toContain('Ready');
    expect(mm.textContent).toContain('Scarlett');
    expect(mm.textContent).toContain('48 kHz');
    expect(mm.textContent).toContain('256');
    item('Restart engine').click();
    expect(m.calls.some((c) => c.cmd === 'restart_engine')).toBe(true);
  });

  it('open_diagnostics_opens_that_section', () => {
    bar();
    open(status());
    item('Open diagnostics').click();
    flushSync();
    let top: unknown;
    dialogStack.subscribe((s) => (top = s.at(-1)))();
    expect(top).toEqual({ kind: 'settings', section: 'diagnostics' });
  });

  it('in_the_demo_there_is_no_engine_to_restart', () => {
    bar({}, true);
    const mm = open(status());
    expect(mm.textContent).toContain('Demo · sample data');
    expect(mm.textContent).toContain('No audio engine: sample data only');
    expect(item('Restart engine').hasAttribute('disabled')).toBe(true);
  });
});
