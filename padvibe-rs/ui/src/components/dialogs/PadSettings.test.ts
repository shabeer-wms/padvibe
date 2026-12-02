import { flushSync, mount, unmount } from 'svelte';
import { get } from 'svelte/store';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  confirm, dialog, dialogStack, openFader, openPadSettings, openSettings, prompt,
} from '../../lib/dialogs';
import { state, transport } from '../../lib/stores';
import type { AudioDeviceView, MidiDeviceView, PadView, StateSnapshot } from '../../lib/types';
import { emptyPad, pad, SCRIPT_NAMES } from '../../test/fixtures';
import { box, key as sliderKey, ptr } from '../../test/faderEvents';
import { mockTauri, type Handler } from '../../test/mockTauri';
import BankTabs from '../BankTabs.svelte';
import DialogHost from './DialogHost.svelte';

const comps: ReturnType<typeof mount>[] = [];
const mountIt = (c: Parameters<typeof mount>[0], props?: Record<string, unknown>) => {
  comps.push(mount(c, { target: document.body, props }));
  flushSync();
};
// A real engine refuses to focus an element inside [inert]; jsdom does not, which hid ordering bugs.
const realFocus = HTMLElement.prototype.focus;
beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, 'focus').mockImplementation(function (this: HTMLElement, o?: FocusOptions) {
    if (!this.closest('[inert]')) realFocus.call(this, o);
  });
});
afterEach(() => {
  vi.restoreAllMocks();
  comps.splice(0).forEach((c) => unmount(c));
  dialogStack.set([]);
  state.set(null);
  transport.set(null);
  document.body.innerHTML = '';
});

// ---- fixtures -------------------------------------------------------------------------------

const snap = (
  p0: Partial<PadView> = {},
  over: Partial<StateSnapshot> = {},
  audioDevices: AudioDeviceView[] = [],
  midiDevices: MidiDeviceView[] = [{ name: 'RODECaster Pro', connected: true }],
): StateSnapshot =>
  ({
    banks: [
      {
        id: 'b1',
        name: 'Main',
        pads: [
          pad({ name: 'Applause', path: '/s/applause_01.mp3', volume: 0.8, faderId: 'f1', ...p0 }),
          pad({ name: 'Rain', faderId: 'f1', keyboardShortcut: 'r', state: 'stopped' }),
          emptyPad(),
          pad({ name: 'Sting', faderId: 'f2' }),
        ],
      },
      { id: 'b2', name: 'Podcast', pads: [emptyPad()] },
    ],
    activeBank: 0,
    faders: [
      { id: 'f1', name: 'Music', volume: 0.8, midiCc: 7 },
      { id: 'f2', name: 'Effects', volume: 0.5, midiCc: null },
    ],
    settings: { selectedAudioDeviceName: 'Scarlett', gridColumns: 5, themeMode: 'dark' },
    audioDevices,
    midiDevices,
    learning: false,
    ...over,
  }) as unknown as StateSnapshot;

const DEVICES: AudioDeviceView[] = [
  { id: 0, name: 'Scarlett', channels: 2, isDefault: true, isSelected: true },
  { id: 1, name: 'Multi 8', channels: 8, isDefault: false, isSelected: false },
];

function setup(handlers: Record<string, Handler> = {}, s: StateSnapshot = snap()) {
  const tauri = mockTauri({ get_waveform: [], ...handlers });
  state.set(s);
  mountIt(DialogHost);
  return tauri;
}

// ---- dom helpers ----------------------------------------------------------------------------

const q = <T extends Element = HTMLElement>(sel: string) => document.body.querySelector<T>(sel);
const qa = <T extends Element = HTMLElement>(sel: string) => [...document.body.querySelectorAll<T>(sel)];
const top = () => qa('[role=dialog]').at(-1)!;
const within = <T extends HTMLElement = HTMLElement>(sel: string) => [...top().querySelectorAll<T>(sel)];
const byText = <T extends HTMLElement = HTMLButtonElement>(sel: string, text: string, root: ParentNode = document.body) =>
  [...root.querySelectorAll<T>(sel)].find((e) => e.textContent?.trim() === text)!;
const click = (el: Element | null | undefined) => {
  (el as HTMLElement).click();
  flushSync();
};
const setInput = (el: HTMLInputElement, value: string | number, evt = 'input') => {
  el.value = String(value);
  el.dispatchEvent(new Event(evt, { bubbles: true }));
  flushSync();
};
const press = (init: KeyboardEventInit, target: Element = document.activeElement ?? document.body) => {
  target.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }));
  flushSync();
};
const tab = (name: string) => click(byText('[role=tab]', name));
const pressed = (el: HTMLElement) => el.getAttribute('aria-pressed') === 'true';
const later = () => new Promise<void>((r) => setTimeout(r, 0));
const calls = (t: ReturnType<typeof mockTauri>, cmd: string) => t.calls.filter((c) => c.cmd === cmd);

// ---- pad settings ---------------------------------------------------------------------------

describe('PadSettings', () => {
  it('playback_tab_volume_loop_background_fader_picker_and_new_fader', async () => {
    const t = setup({ add_fader: 'f9' });
    openPadSettings(0);
    flushSync();

    const head = q('.d-head')!.textContent!;
    for (const part of ['Applause', 'applause_01.mp3', '1:30', 'Pad 1', 'Main']) expect(head).toContain(part);
    expect(q('.d-title')!.getAttribute('dir')).toBe('auto');
    expect(top().textContent).toContain('Linked to the Music fader');
    expect(qa('[role=tab]').map((e) => e.textContent?.trim())).toEqual(['Playback', 'Cue', 'Triggers', 'Output']);

    const vol = q<HTMLElement>('[role=slider][aria-label="Applause volume"]')!;
    expect(vol.closest('.vs')).toBe(vol); // the shared VolumeSlider
    expect(vol.getAttribute('aria-valuenow')).toBe('80');
    expect(top().textContent).toContain('80%');
    box(vol, 116, 16); // 16 px thumb: the centre travels 8..108
    ptr(vol, 'pointerdown', 33, 8);
    ptr(vol, 'pointerup', 33, 8);
    await vi.waitFor(() => expect(t.lastArgs('update_pad_volume')).toEqual({ i: 0, volume: 0.25 }));
    expect(top().textContent).toContain('25%');
    sliderKey(vol, 'ArrowUp', { shiftKey: true });
    await vi.waitFor(() => expect(t.lastArgs('update_pad_volume')).toEqual({ i: 0, volume: 0.3 }));
    vol.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    await vi.waitFor(() => expect(t.lastArgs('update_pad_volume')).toEqual({ i: 0, volume: 1 }));

    const loop = q('[role=switch][aria-label="Loop"]')!;
    expect(loop.getAttribute('aria-checked')).toBe('false');
    click(loop);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_looping')).toEqual({ i: 0, on: true }));
    click(q('[role=switch][aria-label="Background pad"]'));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_background')).toEqual({ i: 0, on: true }));

    const chips = () => qa('[aria-label="Mixer fader"] button');
    expect(chips().map((e) => e.textContent?.trim())).toEqual(['None', 'Music', 'Effects', '+ New fader']);
    expect(chips().map(pressed)).toEqual([false, true, false, false]);
    click(chips()[2]);
    await vi.waitFor(() => expect(t.lastArgs('assign_pad_fader')).toEqual({ i: 0, fader: 'f2' }));
    click(chips()[0]);
    await vi.waitFor(() => expect(t.lastArgs('assign_pad_fader')).toEqual({ i: 0, fader: null }));

    click(chips()[3]); // + New fader asks for a name on top of the settings
    expect(qa('[role=dialog]')).toHaveLength(2);
    const name = within<HTMLInputElement>('input')[0];
    setInput(name, 'Voice');
    press({ key: 'Enter' }, name);
    await vi.waitFor(() => expect(t.lastArgs('add_fader')).toEqual({ name: 'Voice' }));
    await vi.waitFor(() => expect(t.lastArgs('assign_pad_fader')).toEqual({ i: 0, fader: 'f9' }));
    expect(qa('[role=dialog]')).toHaveLength(1);

    // the transport row works like the tile's hover controls
    click(q('[aria-label="Restart"]'));
    click(q('[aria-label="Forward 5 seconds"]'));
    await vi.waitFor(() => expect(t.lastArgs('skip_pad')).toEqual({ i: 0, seconds: 5 }));
    expect(t.lastArgs('restart_pad')).toEqual({ i: 0 });
    setInput(q<HTMLInputElement>('input[aria-label="Seek"]')!, 500, 'change');
    await vi.waitFor(() => expect(t.lastArgs('seek_pad')).toEqual({ i: 0, fraction: 0.5 }));
  });

  it('dialog_follows_new_state_events_and_closes_when_the_pad_is_gone', async () => {
    setup();
    openPadSettings(0);
    flushSync();
    state.set(snap({ volume: 0.3, isLooping: true, name: 'Renamed' }));
    flushSync();
    expect(q('[role=slider][aria-label="Renamed volume"]')!.getAttribute('aria-valuenow')).toBe('30');
    expect(q('[role=switch][aria-label="Loop"]')!.getAttribute('aria-checked')).toBe('true');
    expect(q('.d-title')!.textContent).toBe('Renamed');

    state.set(snap({}, { activeBank: 1 })); // a different bank became active: this pad is no longer here
    flushSync();
    expect(q('[role=dialog]')).toBeNull();
  });

  it('names_render_with_dir_auto_in_header_and_fader_chips', () => {
    for (const name of SCRIPT_NAMES) {
      setup();
      state.set({ ...snap({ name }), faders: [{ id: 'f1', name, volume: 1, midiCc: null }, { id: 'f2', name: 'E', volume: 1, midiCc: null }] });
      openPadSettings(0);
      flushSync();
      expect(q('.d-title')!.textContent).toBe(name);
      expect(q('.d-title')!.getAttribute('dir')).toBe('auto');
      expect(qa('[aria-label="Mixer fader"] button')[1].getAttribute('dir')).toBe('auto');
      comps.splice(0).forEach((c) => unmount(c));
      dialogStack.set([]);
      document.body.innerHTML = '';
    }
  });

  it('triggers_tab_key_capture_esc_cancels_and_ignores_modifiers', async () => {
    const t = setup();
    openPadSettings(0);
    flushSync();
    tab('Triggers');
    expect(top().textContent).toContain('None');

    const set = () => click(byText('button', 'Set key', top()));
    set();
    expect(byText('button', 'Press a key…', top())).toBeTruthy();
    press({ key: 'Shift', code: 'ShiftLeft', shiftKey: true });
    press({ key: 'Control', code: 'ControlLeft', ctrlKey: true });
    press({ key: 'w', code: 'KeyW', metaKey: true }); // a shortcut chord is not a pad key
    expect(byText('button', 'Press a key…', top())).toBeTruthy();
    expect(calls(t, 'set_pad_shortcut')).toHaveLength(0);

    press({ key: 'Escape', code: 'Escape' });
    expect(qa('[role=dialog]')).toHaveLength(1); // Esc cancelled the capture, not the dialog
    expect(byText('button', 'Set key', top())).toBeTruthy();
    expect(calls(t, 'set_pad_shortcut')).toHaveLength(0);

    set();
    press({ key: 'W', code: 'KeyW', shiftKey: true });
    await vi.waitFor(() => expect(t.lastArgs('set_pad_shortcut')).toEqual({ i: 0, key: 'W' }));
    expect(byText('button', 'Set key', top())).toBeTruthy();

    state.set(snap({ keyboardShortcut: 'w' }));
    flushSync();
    expect(q('.d-key')!.textContent).toBe('W');
    click(byText('button', 'Clear', top()));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_shortcut')).toEqual({ i: 0, key: null }));

    set();
    press({ key: ' ', code: 'Space' });
    expect(q('[role=alert]')!.textContent).toContain('Space is reserved');
    expect(calls(t, 'set_pad_shortcut')).toHaveLength(2);
  });

  it('shortcut_taken_shows_inline_error', async () => {
    const t = setup({
      set_pad_shortcut: () => {
        throw 'Key R is already used by Rain';
      },
    });
    openPadSettings(0);
    flushSync();
    tab('Triggers');
    click(byText('button', 'Set key', top()));
    press({ key: 'r', code: 'KeyR' });
    await vi.waitFor(() => expect(q('[role=alert]')?.textContent).toContain('Key R is already used by Rain'));
    expect(t.lastArgs('set_pad_shortcut')).toEqual({ i: 0, key: 'R' });
    expect(q('[role=dialog]')).not.toBeNull();
    expect(qa('.toast')).toHaveLength(0); // inline, not a toast
    click(byText('button', 'Set key', top())); // a new attempt clears the message
    expect(q('[role=alert]')).toBeNull();
  });

  it('midi_learn_listens_and_assigns_then_stops_and_shows_connect_link_when_no_device', async () => {
    const t = setup();
    openPadSettings(0);
    flushSync();
    tab('Triggers');
    await later();

    click(byText('button', 'Learn', top()));
    await vi.waitFor(() => expect(t.lastArgs('start_learn')).toEqual({ target: { target: 'pad', id: 0 } }));
    expect(top().textContent).toContain('Listening');
    expect(byText('button', 'Cancel', top())).toBeTruthy();

    await t.emit('midi_learned', { target: 'pad', id: 5 }); // someone else's event is ignored
    flushSync();
    expect(top().textContent).toContain('Listening');

    await t.emit('midi_learned', { target: 'pad', id: 0 });
    await vi.waitFor(() => expect(top().textContent).not.toContain('Listening'));
    state.set(snap({ midiNote: 10000 + 200 + 60 }));
    flushSync();
    expect(top().textContent).toContain('Note 60 (Ch 2)');
    expect(calls(t, 'cancel_learn')).toHaveLength(0);

    click(byText('button', 'Remove', top()));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_midi')).toEqual({ i: 0, id: null }));

    // cancel
    click(byText('button', 'Learn', top()));
    await vi.waitFor(() => expect(calls(t, 'start_learn')).toHaveLength(2));
    click(byText('button', 'Cancel', top()));
    await vi.waitFor(() => expect(calls(t, 'cancel_learn')).toHaveLength(1));
    expect(top().textContent).not.toContain('Listening');

    // closing the dialog while listening stops the learn
    click(byText('button', 'Learn', top()));
    await vi.waitFor(() => expect(calls(t, 'start_learn')).toHaveLength(3));
    press({ key: 'Escape' });
    await vi.waitFor(() => expect(calls(t, 'cancel_learn')).toHaveLength(2));
  });

  it('midi_learn_without_a_connected_device_links_to_settings', () => {
    const t = setup({}, snap({}, {}, [], [{ name: 'RODECaster Pro', connected: false }]));
    openPadSettings(0);
    flushSync();
    tab('Triggers');
    expect(byText('button', 'Learn', top())).toBeUndefined();
    expect(top().textContent).toContain('No MIDI device connected');
    click(byText('button', 'Connect one in Settings → MIDI', top()));
    expect(get(dialog)).toMatchObject({ kind: 'settings', section: 'midi' });
    expect(qa('[role=dialog]')).toHaveLength(1); // the pad dialog made way for Settings
    expect(calls(t, 'start_learn')).toHaveLength(0);
  });

  it('learn_listener_survives_unmount_before_subscribe_resolves', async () => {
    const t = setup();
    openPadSettings(0);
    flushSync();
    tab('Triggers');
    click(byText('button', 'Learn', top()));
    comps.splice(0).forEach((c) => unmount(c)); // before the listen() promise settled
    await later();
    await later();
    await expect(t.emit('midi_learned', { target: 'pad', id: 0 })).resolves.toBeUndefined();
    expect(calls(t, 'cancel_learn')).toHaveLength(1);
  });

  it('output_tab_to_air_switch_and_air_volume_send_the_program_send', async () => {
    const t = setup({}, snap({ sendProgram: true, programVolume: 0.5 }));
    openPadSettings(0);
    flushSync();
    tab('Output');
    const sw = q<HTMLButtonElement>('[role=switch][aria-label="To air"]')!;
    expect(sw.getAttribute('aria-checked')).toBe('true');
    expect(q('[role=slider][aria-label="Applause air volume"]')!.getAttribute('aria-valuenow')).toBe('50');
    click(sw);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_program')).toEqual({ i: 0, on: false, volume: 0.5 }));
  });

  it('output_tab_channel_chips_only_when_device_has_more_than_2_channels_and_stereo_1_2_action', async () => {
    const t = setup({}, snap({}, {}, DEVICES));
    openPadSettings(0);
    flushSync();
    tab('Output');

    const devs = () => qa('[aria-label="Output device"] button');
    expect(devs().map((e) => e.textContent?.replace(/\s+/g, ' ').trim())).toEqual([
      'Default Scarlett', 'Scarlett 2 ch', 'Multi 8 8 ch',
    ]);
    expect(pressed(devs()[0])).toBe(true);
    expect(q('[aria-label="Output channels"]')).toBeNull(); // the global device is stereo

    click(devs()[2]);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_output')).toEqual({ i: 0, device: 'Multi 8', channels: null }));
    state.set(snap({ deviceName: 'Multi 8' }, {}, DEVICES));
    flushSync();
    const chips = () => qa('[aria-label="Output channels"] button');
    expect(chips().map((e) => e.textContent?.trim())).toEqual(['Stereo 1+2', '1', '2', '3', '4', '5', '6', '7', '8']);
    expect(pressed(chips()[0])).toBe(true); // null channels = stereo 1+2

    click(chips()[3]);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_output')).toEqual({ i: 0, device: 'Multi 8', channels: [2] }));
    state.set(snap({ deviceName: 'Multi 8', outputChannels: [2] }, {}, DEVICES));
    flushSync();
    expect(chips().map(pressed)).toEqual([false, false, false, true, false, false, false, false, false]);
    click(chips()[4]);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_output')).toEqual({ i: 0, device: 'Multi 8', channels: [2, 3] }));
    state.set(snap({ deviceName: 'Multi 8', outputChannels: [2, 3] }, {}, DEVICES));
    flushSync();
    click(chips()[3]); // toggling an active chip removes it
    await vi.waitFor(() => expect(t.lastArgs('set_pad_output')).toEqual({ i: 0, device: 'Multi 8', channels: [3] }));
    click(chips()[0]);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_output')).toEqual({ i: 0, device: 'Multi 8', channels: null }));

    click(devs()[0]); // back to following the global device
    await vi.waitFor(() => expect(t.lastArgs('set_pad_output')).toEqual({ i: 0, device: null, channels: null }));

    // Default resolves to a multi-channel global device: chips show without a pad device
    state.set(snap({}, { settings: { selectedAudioDeviceName: 'Multi 8' } as never }, DEVICES));
    flushSync();
    expect(chips()).toHaveLength(9);
  });

  it('device_list_names_use_dir_auto_and_a_missing_pad_device_is_listed', () => {
    setup({}, snap({ deviceName: 'ضحك' }, {}, [{ ...DEVICES[0], name: 'തത്സമയം' }]));
    openPadSettings(0);
    flushSync();
    tab('Output');
    const rows = qa('[aria-label="Output device"] button');
    expect(rows).toHaveLength(3);
    expect(rows[2].textContent).toContain('ضحك');
    expect(rows[2].textContent).toContain('unavailable');
    expect(rows.slice(1).every((r) => r.querySelector('[dir=auto]'))).toBe(true);
  });

  it('filter_control_sets_type_and_frequency', async () => {
    const t = setup();
    openPadSettings(0);
    flushSync();
    const types = () => qa('[aria-label="Filter type"] button');
    const slider = () => q<HTMLInputElement>('input[aria-label="Filter frequency"]')!;
    expect(types().map((e) => e.textContent?.trim())).toEqual(['Off', 'Low-pass', 'High-pass']);
    expect(pressed(types()[0])).toBe(true);
    expect(slider().disabled).toBe(true);

    click(types()[1]);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_filter')).toEqual({ i: 0, filterType: 'lowpass', hz: 20000 }));
    state.set(snap({ filterType: 'lowpass', filterFrequency: 20000 }));
    flushSync();
    expect(slider().disabled).toBe(false);
    expect(slider().value).toBe('1000');
    expect(top().textContent).toContain('20 kHz');

    setInput(slider(), 500);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_filter')).toEqual({ i: 0, filterType: 'lowpass', hz: 632 }));
    expect(top().textContent).toContain('632 Hz');

    click(types()[2]);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_filter')).toEqual({ i: 0, filterType: 'highpass', hz: 20000 }));
    click(types()[0]);
    await vi.waitFor(() => expect(t.lastArgs('set_pad_filter')).toMatchObject({ i: 0, filterType: 'none' }));
  });

  it('slider_drags_send_at_most_one_call_per_frame_and_a_final_one_on_release', async () => {
    const frames: FrameRequestCallback[] = [];
    vi.spyOn(globalThis, 'requestAnimationFrame').mockImplementation((cb) => frames.push(cb));
    vi.spyOn(globalThis, 'cancelAnimationFrame').mockImplementation(() => {});
    const t = setup({}, snap({ filterType: 'lowpass', filterFrequency: 1000 }));
    openPadSettings(0);
    flushSync();
    const vol = q<HTMLElement>('[role=slider][aria-label="Applause volume"]')!;
    box(vol, 116, 16);
    ptr(vol, 'pointerdown', 18, 8);
    for (const x of [28, 38, 48]) ptr(vol, 'pointermove', x, 8);
    await later();
    expect(calls(t, 'update_pad_volume')).toHaveLength(0);
    frames.splice(0).forEach((cb) => cb(0)); // one frame: one call, with the newest value
    await vi.waitFor(() => expect(calls(t, 'update_pad_volume')).toHaveLength(1));
    expect(t.lastArgs('update_pad_volume')).toEqual({ i: 0, volume: 0.4 });
    ptr(vol, 'pointermove', 63, 8);
    ptr(vol, 'pointermove', 68, 8);
    ptr(vol, 'pointerup', 68, 8); // release: the last value goes out without waiting for a frame
    await vi.waitFor(() => expect(calls(t, 'update_pad_volume')).toHaveLength(2));
    expect(t.lastArgs('update_pad_volume')).toEqual({ i: 0, volume: 0.6 });
    frames.splice(0).forEach((cb) => cb(0));
    await later();
    expect(calls(t, 'update_pad_volume')).toHaveLength(2); // nothing left over

    const f = q<HTMLInputElement>('input[aria-label="Filter frequency"]')!;
    for (const v of [100, 200, 300]) setInput(f, v);
    setInput(f, 300, 'change');
    await vi.waitFor(() => expect(calls(t, 'set_pad_filter')).toHaveLength(1));
    expect(t.lastArgs('set_pad_filter')).toMatchObject({ i: 0, filterType: 'lowpass' });
  });

  it('reset_restores_defaults_and_only_calls_what_differs', async () => {
    const t = setup({}, snap({ volume: 0.5, isLooping: true, faderId: 'f1', filterType: 'lowpass', filterFrequency: 900 }));
    openPadSettings(0);
    flushSync();
    click(byText('button', 'Reset', top()));
    await vi.waitFor(() => expect(t.lastArgs('set_pad_filter')).toEqual({ i: 0, filterType: 'none', hz: 20000 }));
    expect(t.lastArgs('update_pad_volume')).toEqual({ i: 0, volume: 1 });
    expect(t.lastArgs('set_pad_looping')).toEqual({ i: 0, on: false });
    expect(t.lastArgs('assign_pad_fader')).toEqual({ i: 0, fader: null });
    expect(calls(t, 'set_pad_background')).toHaveLength(0); // already off
    expect(calls(t, 'set_pad_output')).toHaveLength(0); // already default
    expect(q('[role=dialog]')).not.toBeNull();
  });

  it('done_and_close_button_close_the_dialog', () => {
    setup();
    openPadSettings(0);
    flushSync();
    click(byText('button', 'Done', top()));
    expect(q('[role=dialog]')).toBeNull();
    openPadSettings(0);
    flushSync();
    click(q('[aria-label="Close"]'));
    expect(q('[role=dialog]')).toBeNull();
  });

  it('clear_pad_requires_confirmation', async () => {
    const t = setup();
    openPadSettings(0);
    flushSync();
    click(byText('button', 'Clear pad', top()));
    expect(qa('[role=dialog]')).toHaveLength(2);
    expect(top().textContent).toContain('Applause');
    expect(calls(t, 'clear_pad')).toHaveLength(0);

    click(byText('button', 'Cancel', top()));
    expect(qa('[role=dialog]')).toHaveLength(1); // back to the pad settings
    await later();
    expect(calls(t, 'clear_pad')).toHaveLength(0);

    click(byText('button', 'Clear pad', top()));
    click(byText('button', 'Clear', top()));
    await vi.waitFor(() => expect(t.lastArgs('clear_pad')).toEqual({ i: 0 }));
    expect(q('[role=dialog]')).toBeNull();
  });

  it('empty_pad_settings_have_no_clear_or_transport', () => {
    setup();
    openPadSettings(2);
    flushSync();
    expect(top().textContent).toContain('Empty pad');
    expect(byText('button', 'Clear pad', top()).disabled).toBe(true);
    expect(q('[aria-label="Seek"]')).toBeNull();
  });
});

// ---- fader dialog ---------------------------------------------------------------------------

describe('FaderDialog', () => {
  it('fader_dialog_learn_linked_chips_and_delete_confirm', async () => {
    const t = setup();
    openFader(0);
    flushSync();
    expect(q('.d-title')!.textContent).toBe('Music');

    // linked pads of the current tab: Applause and Rain use f1, Sting uses f2
    const chips = qa('[aria-label="Linked pads"] button');
    expect(chips.map((e) => e.textContent?.trim())).toEqual(['Applause', 'Rain']);
    expect(chips.every((e) => e.getAttribute('dir') === 'auto')).toBe(true);

    expect(top().textContent).toContain('CC7');
    expect(top().textContent).not.toContain('Ch1'); // the channel is not known, so it is not claimed
    await later();
    click(byText('button', 'Learn', top()));
    await vi.waitFor(() => expect(t.lastArgs('start_learn')).toEqual({ target: { target: 'fader', id: 0 } }));
    await t.emit('midi_learned', { target: 'fader', id: 0 });
    await vi.waitFor(() => expect(top().textContent).not.toContain('Listening'));
    click(byText('button', 'Remove', top()));
    await vi.waitFor(() => expect(t.lastArgs('set_fader_midi')).toEqual({ id: 'f1', cc: null }));

    // rename
    const name = q<HTMLInputElement>('input[aria-label="Fader name"]')!;
    setInput(name, '  Beds ');
    press({ key: 'Enter' }, name);
    await vi.waitFor(() => expect(t.lastArgs('rename_fader')).toEqual({ id: 'f1', name: 'Beds' }));

    // Enter followed by the blur that comes with closing sends one rename, not two
    name.dispatchEvent(new FocusEvent('blur'));
    flushSync();
    expect(calls(t, 'rename_fader')).toHaveLength(1);

    // delete with confirmation
    click(byText('button', 'Delete fader', top()));
    expect(qa('[role=dialog]')).toHaveLength(2);
    click(byText('button', 'Cancel', top()));
    await later();
    expect(calls(t, 'delete_fader')).toHaveLength(0);
    expect(qa('[role=dialog]')).toHaveLength(1);

    click(byText('button', 'Delete fader', top()));
    click(byText('button', 'Delete', top()));
    await vi.waitFor(() => expect(t.lastArgs('delete_fader')).toEqual({ id: 'f1' }));
    expect(q('[role=dialog]')).toBeNull();
  });

  it('ime_commit_enter_does_not_rename_the_fader_until_a_real_enter', async () => {
    const t = setup();
    openFader(0);
    flushSync();
    const name = q<HTMLInputElement>('input[aria-label="Fader name"]')!;
    setInput(name, 'Beds');
    press({ key: 'Enter', isComposing: true }, name);
    press({ key: 'Enter', isComposing: false, keyCode: 229 }, name); // WebKit: Enter after compositionend
    await later();
    expect(calls(t, 'rename_fader')).toHaveLength(0);
    press({ key: 'Enter' }, name);
    await vi.waitFor(() => expect(t.lastArgs('rename_fader')).toEqual({ id: 'f1', name: 'Beds' }));
  });

  it('linked_chip_opens_that_pads_settings_and_empty_state_is_shown', () => {
    setup();
    openFader(0);
    flushSync();
    click(byText('button', 'Rain', top()));
    expect(get(dialog)).toMatchObject({ kind: 'padSettings', i: 1 });
    expect(q('.d-title')!.textContent).toBe('Rain');

    dialogStack.set([]);
    state.set(snap({ faderId: null }, { banks: [{ id: 'b1', name: 'Main', pads: [emptyPad()] }] as never }));
    openFader(1);
    flushSync();
    expect(top().textContent).toContain('No pads in this bank use this fader');
  });

  it('fader_dialog_closes_when_the_fader_is_deleted_elsewhere', () => {
    setup();
    openFader(1);
    flushSync();
    state.set({ ...snap(), faders: [{ id: 'f1', name: 'Music', volume: 0.8, midiCc: 7 }] });
    flushSync();
    expect(q('[role=dialog]')).toBeNull();
  });
});

// ---- banks --------------------------------------------------------------------------------

describe('Bank tabs with the dialog host', () => {
  const mountTabs = (s = snap()) => {
    const t = mockTauri({ get_waveform: [] });
    state.set(s);
    mountIt(DialogHost);
    mountIt(BankTabs);
    return t;
  };
  const menuItem = (label: string) => byText('[role=menuitem]', label);
  const rightClick = (el: Element) => {
    el.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 20, clientY: 20 }));
    flushSync();
  };

  it('bank_add_rename_delete_with_confirmation_and_last_bank_disabled', async () => {
    const t = mountTabs();

    // add via prompt; Esc cancels
    click(q('[aria-label="Add bank"]'));
    expect(top().textContent).toContain('New bank');
    press({ key: 'Escape' });
    expect(q('[role=dialog]')).toBeNull();
    expect(calls(t, 'add_bank')).toHaveLength(0);
    click(q('[aria-label="Add bank"]'));
    const input = within<HTMLInputElement>('input')[0];
    expect(byText('button', 'Add', top()).disabled).toBe(true); // nothing typed yet
    setInput(input, '  Live  ');
    click(byText('button', 'Add', top()));
    await vi.waitFor(() => expect(t.lastArgs('add_bank')).toEqual({ name: 'Live' }));
    expect(q('[role=dialog]')).toBeNull();

    // rename via double-click
    byText('[role=tab]', 'Podcast').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    flushSync();
    const rn = within<HTMLInputElement>('input')[0];
    expect(rn.value).toBe('Podcast');
    expect(rn.getAttribute('dir')).toBe('auto');
    setInput(rn, 'മലയാളം');
    press({ key: 'Enter' }, rn);
    await vi.waitFor(() => expect(t.lastArgs('rename_bank')).toEqual({ i: 1, name: 'മലയാളം' }));

    // rename via the context menu, unchanged name is a no-op
    rightClick(byText('[role=tab]', 'Main'));
    click(menuItem('Rename'));
    press({ key: 'Enter' }, within<HTMLInputElement>('input')[0]);
    await later();
    expect(calls(t, 'rename_bank')).toHaveLength(1);

    // delete asks first
    rightClick(byText('[role=tab]', 'Podcast'));
    click(menuItem('Delete'));
    expect(top().textContent).toContain('Podcast');
    click(byText('button', 'Cancel', top()));
    await later();
    expect(calls(t, 'delete_bank')).toHaveLength(0);
    rightClick(byText('[role=tab]', 'Podcast'));
    click(menuItem('Delete'));
    click(byText('button', 'Delete', top()));
    await vi.waitFor(() => expect(t.lastArgs('delete_bank')).toEqual({ i: 1 }));

    // the last bank cannot be deleted
    state.set(snap({}, { banks: [snap().banks[0]] as never }));
    flushSync();
    rightClick(byText('[role=tab]', 'Main'));
    expect((menuItem('Delete') as HTMLButtonElement).disabled).toBe(true);
    expect((menuItem('Rename') as HTMLButtonElement).disabled).toBe(false);
  });
});

// ---- host: prompt, confirm, focus -----------------------------------------------------------

describe('DialogHost', () => {
  it('prompt_and_confirm_resolve_from_the_real_dialogs', async () => {
    setup();
    let p = prompt('Name it', 'abc', 'Go');
    flushSync();
    expect(top().textContent).toContain('Name it');
    const input = within<HTMLInputElement>('input')[0];
    expect(input.value).toBe('abc');
    expect(document.activeElement).toBe(input);
    setInput(input, 'xyz');
    press({ key: 'Enter', isComposing: true }, input); // an IME candidate commit is not a submit
    press({ key: 'Enter', isComposing: false, keyCode: 229 }, input); // WebKit: Enter after compositionend
    expect(q('[role=dialog]')).not.toBeNull();
    press({ key: 'Escape', keyCode: 229 }, input); // nor is the Esc that cancels a composition
    press({ key: 'Escape', isComposing: true }, input);
    expect(q('[role=dialog]')).not.toBeNull();
    press({ key: 'Enter' }, input);
    await expect(p).resolves.toBe('xyz');
    expect(q('[role=dialog]')).toBeNull();

    p = prompt('Name it');
    flushSync();
    click(byText('button', 'Cancel', top()));
    await expect(p).resolves.toBeNull();

    p = prompt('Name it');
    flushSync();
    press({ key: 'Escape' });
    await expect(p).resolves.toBeNull();

    let c = confirm('Delete bank', 'Delete "Main"?');
    flushSync();
    expect(top().textContent).toContain('Delete "Main"?');
    expect(document.activeElement).toBe(byText('button', 'Cancel', top())); // destructive: safe default
    click(byText('button', 'Delete', top()));
    await expect(c).resolves.toBe(true);

    c = confirm('Sure?', 'x', 'Yes', false);
    flushSync();
    expect(document.activeElement).toBe(byText('button', 'Yes', top()));
    press({ key: 'Escape' });
    await expect(c).resolves.toBe(false);
  });

  it('backdrop_click_closes_but_a_drag_ending_on_it_does_not', async () => {
    setup();
    const c = confirm('Sure?', 'x');
    flushSync();
    const scrim = q('.d-scrim')!;
    // select-drag that starts in the dialog and is released over the backdrop
    top().dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }));
    scrim.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    flushSync();
    expect(q('[role=dialog]')).not.toBeNull();
    scrim.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }));
    scrim.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    flushSync();
    expect(q('[role=dialog]')).toBeNull();
    await expect(c).resolves.toBe(false);
  });

  it('focus_is_trapped_and_restored', async () => {
    const outside = document.createElement('button');
    outside.textContent = 'outside';
    document.body.append(outside);
    setup();
    outside.focus();

    openPadSettings(0);
    flushSync();
    expect(top().contains(document.activeElement)).toBe(true);
    const focusable = () =>
      within('button:not(:disabled), input:not(:disabled)');
    const last = focusable().at(-1)!;
    last.focus();
    press({ key: 'Tab' }, last);
    expect(document.activeElement).toBe(focusable()[0]);
    press({ key: 'Tab', shiftKey: true }, focusable()[0]);
    expect(document.activeElement).toBe(last);
    outside.focus(); // focus that escaped is pulled back
    expect(top().contains(document.activeElement)).toBe(true);
    (document.activeElement as HTMLElement).blur(); // focus lost to <body>, as when the focused button is replaced
    press({ key: 'Tab' }, document.body);
    expect(top().contains(document.activeElement)).toBe(true);
    (document.activeElement as HTMLElement).blur();

    press({ key: 'Escape', keyCode: 229 }, document.body); // an IME's Esc is its own
    expect(q('[role=dialog]')).not.toBeNull();
    press({ key: 'Escape' }, document.body); // Esc still works without focus inside
    expect(q('[role=dialog]')).toBeNull();
    await later();
    expect(document.activeElement).toBe(outside);
  });

  it('stacked_dialog_keeps_the_one_beneath_alive_and_inert', async () => {
    setup();
    openPadSettings(0);
    flushSync();
    tab('Triggers');
    const trigger = byText('[role=tab]', 'Triggers');
    trigger.focus();
    const c = confirm('Sure?', 'x');
    flushSync();
    const [below] = qa('[role=dialog]');
    expect(below.closest('[inert]')).not.toBeNull();
    expect(top().closest('[inert]')).toBeNull();
    press({ key: 'Escape' });
    await expect(c).resolves.toBe(false);
    await later();
    expect(below.closest('[inert]')).toBeNull();
    expect(document.activeElement).toBe(trigger); // focus returns once the lower layer is live again
    expect(byText('[role=tab]', 'Triggers').getAttribute('aria-selected')).toBe('true'); // state kept
  });

  it('settings_opens_a_placeholder_dialog_for_task_21', () => {
    setup();
    openSettings('midi');
    flushSync();
    expect(top().getAttribute('aria-label')).toBe('Settings');
    click(q('[aria-label="Close"]'));
    expect(q('[role=dialog]')).toBeNull();
  });

  it('opening_settings_resolves_pending_prompts_instead_of_leaking_them', async () => {
    setup();
    const p = prompt('x');
    flushSync();
    openSettings('general');
    flushSync();
    await expect(p).resolves.toBeNull();
    expect(qa('[role=dialog]')).toHaveLength(1);
  });
});
