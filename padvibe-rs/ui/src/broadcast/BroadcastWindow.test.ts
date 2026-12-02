import { flushSync, mount, unmount } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { INPUT_DEVICES, initialBroadcast } from '../dev/demoBroadcast';
import { dialogStack } from '../lib/dialogs';
import { broadcast } from '../lib/stores';
import type { BroadcastView } from '../lib/types';
import { mockTauri, type Handler } from '../test/mockTauri';
import BroadcastWindow from './BroadcastWindow.svelte';

let comp: ReturnType<typeof mount> | undefined;
afterEach(() => {
  if (comp) unmount(comp);
  comp = undefined;
  document.body.innerHTML = '';
  broadcast.set(null);
  dialogStack.set([]);
  sessionStorage.clear();
});

async function show(over: Partial<BroadcastView> = {}, handlers: Record<string, Handler> = {}) {
  const t = mockTauri({ list_input_devices: INPUT_DEVICES, ...handlers });
  broadcast.set({ ...initialBroadcast(), ...over });
  comp = mount(BroadcastWindow, { target: document.body });
  flushSync();
  // the device list arrives asynchronously; the Scarlett has 18 mono channels
  await vi.waitFor(() => expect(chans(1).length).toBe(18));
  return t;
}
const q = <T extends Element = HTMLElement>(s: string, root: ParentNode = document) => root.querySelector<T & HTMLElement>(s)!;
const button = (text: string, root: ParentNode = document) =>
  [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (b) => b.textContent?.trim() === text || b.getAttribute('aria-label') === text,
  )!;
const click = (el: HTMLElement) => {
  el.click();
  flushSync();
};
const type = (el: HTMLInputElement, value: string, ev = 'input') => {
  el.value = value;
  el.dispatchEvent(new Event(ev, { bubbles: true }));
  flushSync();
};
/** Opens the Stream settings drawer (profiles and the editor). */
const settings = () => click(button('Stream settings'));
const strip = (id: number) => q(`[data-input="${id}"]`);
const chans = (id: number) => [...document.querySelectorAll<HTMLButtonElement>(`[data-input="${id}"] [role=option]`)];
const calls = (t: ReturnType<typeof mockTauri>, cmd: string) => t.calls.filter((c) => c.cmd === cmd);

describe('broadcast window: going live', () => {
  it('go_live_asks_once_per_session_then_goes_straight_on_air', async () => {
    const t = await show();
    click(button('Go live'));
    expect(q('[role=alertdialog]').textContent).toContain('You are about to go on air');
    expect(calls(t, 'stream_go_live')).toHaveLength(0);
    click(button('Cancel'));
    expect(document.querySelector('[role=alertdialog]')).toBeNull();

    click(button('Go live'));
    click(button('Go on air'));
    await vi.waitFor(() => expect(t.lastArgs('stream_go_live')).toEqual({ id: 1 }));
    expect(document.querySelector('[role=alertdialog]')).toBeNull();

    // same session: no second question
    click(button('Go live'));
    expect(document.querySelector('[role=alertdialog]')).toBeNull();
    await vi.waitFor(() => expect(calls(t, 'stream_go_live')).toHaveLength(2));
  });

  it('go_live_uses_the_profile_picked_in_the_list', async () => {
    sessionStorage.setItem('padvibe.airConfirmed', '1');
    const t = await show({ profiles: initialBroadcast().profiles.map((p) => ({ ...p, hasPassword: true })) });
    settings();
    click(q('[aria-label=Profiles] button:nth-child(2)'));
    click(button('Go live'));
    await vi.waitFor(() => expect(t.lastArgs('stream_go_live')).toEqual({ id: 2 }));
  });

  it('live_shows_profile_bitrate_time_on_air_and_listeners_and_stop_stops', async () => {
    const t = await show({ state: 'live', profileId: 1, elapsedS: 3725, listeners: 12 });
    expect(q('[aria-label="Stream status"]').textContent).toBe('LIVE');
    expect(q('[aria-label="Time on air"]').textContent).toBe('1:02:05');
    expect(q('dd[aria-label=Listeners]').textContent).toBe('12');
    expect(document.querySelector('header')!.textContent).toContain('128 kbps MP3');
    expect(button('Go live')).toBeUndefined();
    settings();
    // the live profile cannot be edited until the stream stops
    expect(q<HTMLFieldSetElement>('form[aria-label="Stream profile"] fieldset').disabled).toBe(true);
    click(button('Stop'));
    await vi.waitFor(() => expect(calls(t, 'stream_stop')).toHaveLength(1));
  });

  it('a_dropped_connection_shows_reconnecting_and_the_reason', async () => {
    await show({ state: 'reconnecting', profileId: 1, error: 'Connection lost' });
    expect(q('[aria-label="Stream status"]').textContent).toBe('RECONNECTING');
    expect(q('[role=alert]').textContent).toBe('Connection lost');
    expect(button('Stop')).toBeDefined();
  });

  it('status_follows_broadcast_events', async () => {
    await show();
    expect(q('[aria-label="Stream status"]').textContent).toBe('OFF AIR');
    broadcast.set({ ...initialBroadcast(), state: 'connecting', profileId: 1 });
    flushSync();
    expect(q('[aria-label="Stream status"]').textContent).toBe('CONNECTING');
  });
});

describe('broadcast window: stream profiles', () => {
  it('the_preset_picker_fills_port_mount_and_user', async () => {
    await show();
    settings();
    click(button('+ Add profile'));
    const form = q('form[aria-label="Stream profile"]');
    const field = (label: string) =>
      [...form.querySelectorAll('label')].find((l) => l.querySelector('.d-label')?.textContent === label)!.querySelector('input')!;
    expect(field('Name').value).toBe('New stream');
    click(button('Icecast', form));
    expect([field('Port').value, field('Mount').value, field('User').value]).toEqual(['8000', '/stream', 'source']);
    click(button('LibreTime show', form));
    expect([field('Port').value, field('Mount').value, field('User').value]).toEqual(['8002', '/show', '']);
    click(button('LibreTime main', form));
    expect([field('Port').value, field('Mount').value, field('User').value]).toEqual(['8001', '/main', 'source']);
  });

  it('the_password_is_write_only_with_a_saved_indicator', async () => {
    const t = await show({}, { stream_profile_save: 1 });
    settings();
    const pw = q<HTMLInputElement>('input[aria-label=Password]');
    expect(pw.type).toBe('password');
    expect(pw.value).toBe('');
    expect(q('[data-testid=pw-saved]').textContent).toBe('saved');
    click(button('Save'));
    await vi.waitFor(() => expect(calls(t, 'stream_profile_save')).toHaveLength(1));
    expect(t.lastArgs('stream_profile_save')!.password).toBeNull();
    expect(t.lastArgs('stream_profile_save')!.profile).not.toHaveProperty('hasPassword');
    expect(t.lastArgs('stream_profile_save')!.profile).toMatchObject({ id: 1, host: 'radio.example.org', port: 8001 });

    type(pw, 'hunter2');
    expect(document.body.textContent).toContain('will replace');
    click(button('Save'));
    await vi.waitFor(() => expect(calls(t, 'stream_profile_save')).toHaveLength(2));
    expect(t.lastArgs('stream_profile_save')!.password).toBe('hunter2');
    await vi.waitFor(() => expect(pw.value).toBe(''));
  });

  it('a_profile_without_a_password_shows_no_saved_tag', async () => {
    await show();
    settings();
    click(q('[aria-label=Profiles] button:nth-child(2)'));
    expect(document.querySelector('[data-testid=pw-saved]')).toBeNull();
    expect(q<HTMLInputElement>('input[aria-label=Password]').placeholder).toBe('Required');
  });

  it('test_connection_shows_the_result_and_a_failure_reason', async () => {
    let ok = true;
    await show({}, {
      stream_profile_test: () => {
        if (ok) return 'Connected (Icecast 2.4.4)';
        throw new Error('Authentication failed (401 Unauthorized)');
      },
    });
    settings();
    click(button('Test connection'));
    await vi.waitFor(() => expect(q('.result').textContent).toBe('Connected (Icecast 2.4.4)'));
    expect(q('.result').classList.contains('ok')).toBe(true);
    ok = false;
    click(button('Test connection'));
    await vi.waitFor(() => expect(q('.result').textContent).toContain('Authentication failed'));
    expect(q('.result').classList.contains('ok')).toBe(false);
  });

  it('a_save_error_is_shown_in_the_form', async () => {
    await show({}, { stream_profile_save: () => { throw new Error('The mount must start with /'); } });
    settings();
    click(button('Save'));
    await vi.waitFor(() => expect(q('form [role=alert]').textContent).toBe('The mount must start with /'));
  });

  it('delete_asks_first', async () => {
    const t = await show();
    settings();
    click(button('Delete'));
    await vi.waitFor(() => expect(document.querySelector('[role=dialog]')).not.toBeNull());
    click(button('Delete', q('[role=dialog]')));
    await vi.waitFor(() => expect(t.lastArgs('stream_profile_delete')).toEqual({ id: 1 }));
  });
});

describe('broadcast window: program and inputs', () => {
  it('program_has_a_volume_fader_and_a_db_meter', async () => {
    await show();
    const program = q('section[aria-label=Program]');
    expect(program.querySelector('[role=slider][aria-label="Program volume"]')).not.toBeNull();
    expect(program.querySelector('[role=meter][aria-label="Program level"]')!.getAttribute('aria-valuemin')).toBe('-60');
  });

  it('input_strips_pick_device_channels_and_toggle_mute_monitor_talkover', async () => {
    const t = await show();
    // mono Scarlett: 18 channels, Ch 1 selected; stereo Dante: 32 pairs, 3–4 selected
    expect(chans(1).find((c) => c.getAttribute('aria-selected') === 'true')!.textContent).toBe('Ch 1');
    expect(chans(2)).toHaveLength(32);
    expect(chans(2).find((c) => c.getAttribute('aria-selected') === 'true')!.textContent).toBe('3–4');

    click(chans(1)[4]);
    await vi.waitFor(() => expect(t.lastArgs('set_input')!.input).toMatchObject({ id: 1, channels: [4, null] }));
    expect(t.lastArgs('set_input')!.input).not.toHaveProperty('level');
    expect(t.lastArgs('set_input')!.input).not.toHaveProperty('volume');

    click(button('Stereo', strip(1)));
    await vi.waitFor(() => expect(t.lastArgs('set_input')!.input).toMatchObject({ id: 1, channels: [0, 1] }));
    click(button('Mute', strip(1)));
    await vi.waitFor(() => expect(t.lastArgs('set_input')!.input).toMatchObject({ id: 1, mute: true }));
    click(button('Talkover', strip(1)));
    await vi.waitFor(() => expect(t.lastArgs('set_input')!.input).toMatchObject({ id: 1, talkover: false }));
    click(button('Monitor', strip(2)));
    await vi.waitFor(() => expect(t.lastArgs('set_input')!.input).toMatchObject({ id: 2, monitor: false }));
    click(button('Air', strip(2)));
    await vi.waitFor(() => expect(t.lastArgs('set_input')!.input).toMatchObject({ id: 2, toProgram: false }));
  });

  it('the_device_picker_resets_channels_and_remove_removes', async () => {
    const t = await show();
    const sel = q<HTMLSelectElement>('select[aria-label="Input device"]', strip(1));
    type(sel as unknown as HTMLInputElement, 'Dante Virtual Soundcard', 'change');
    await vi.waitFor(() =>
      expect(t.lastArgs('set_input')!.input).toMatchObject({ id: 1, deviceName: 'Dante Virtual Soundcard', channels: [0, null] }),
    );
    click(button('Remove Mic 1'));
    await vi.waitFor(() => expect(t.lastArgs('remove_input')).toEqual({ id: 1 }));
  });

  it('a_device_with_64_channels_lists_them_all_in_a_scrolling_list', async () => {
    const b = initialBroadcast();
    b.inputs[1].channels = [40, null];
    await show({ inputs: b.inputs });
    expect(chans(2)).toHaveLength(64);
    expect(chans(2)[40].getAttribute('aria-selected')).toBe('true');
  });

  it('no_signal_shows_on_the_strip', async () => {
    await show();
    expect(strip(2).querySelector('[role=status]')!.textContent).toBe('No signal');
    expect(strip(1).querySelector('[role=status]')).toBeNull();
  });

  it('add_input_creates_one_on_the_first_device', async () => {
    const t = await show();
    click(button('+ Input'));
    await vi.waitFor(() =>
      expect(t.lastArgs('set_input')!.input).toEqual({
        id: null, deviceName: 'Scarlett 18i20', channels: [0, 1], name: 'Input 3', mute: false, toProgram: true, monitor: false, talkover: false,
      }),
    );
  });

  it('duck_auto_connect_and_the_manual_title_are_sent', async () => {
    const t = await show({ title: 'Applause' });
    expect(q('[data-testid=now-playing]').textContent).toBe('Applause');
    type(q<HTMLInputElement>('input[aria-label="Talkover duck (dB)"]'), '-18', 'change');
    await vi.waitFor(() => expect(t.lastArgs('set_setting')).toEqual({ key: 'duckDb', value: '-18' }));
    click(button('Auto-connect'));
    await vi.waitFor(() => expect(t.lastArgs('set_setting')).toEqual({ key: 'autoConnect', value: 'true' }));
    type(q<HTMLInputElement>('input[aria-label="Manual title"]'), '  Live from the studio ');
    q('input[aria-label="Manual title"]').closest('form')!.requestSubmit();
    await vi.waitFor(() => expect(t.lastArgs('stream_set_title')).toEqual({ text: 'Live from the studio' }));
    click(button('Auto'));
    await vi.waitFor(() => expect(t.lastArgs('stream_set_title')).toEqual({ text: '' }));
  });
});

describe('broadcast window: dashboard', () => {
  const T0 = new Date(2026, 11, 2, 14, 5, 9).getTime();

  it('the_header_shows_stream_health_and_flags_overruns', async () => {
    await show({ state: 'live', profileId: 1, kbps: 127.6, bytesSent: 12_345_678, reconnects: 2, bufferMs: 212.4, overruns: 3 });
    const stat = (l: string) => q(`dd[aria-label="${l}"]`);
    expect(stat('Throughput').textContent).toBe('128 kbps');
    expect(stat('Data sent').textContent).toBe('12.3 MB');
    expect(stat('Reconnects').textContent).toBe('2');
    expect(stat('Buffer').textContent).toBe('212 ms');
    expect(stat('Overruns').textContent).toBe('3');
    expect(stat('Overruns').parentElement!.classList.contains('warn')).toBe(true);
    broadcast.update((x) => ({ ...x!, bytesSent: 45_200 }));
    flushSync();
    expect(stat('Data sent').textContent).toBe('45 KB');
  });

  it('missing_health_fields_show_a_dash_and_no_overrun_warning', async () => {
    const { kbps: _a, bytesSent: _b, overruns: _c, reconnects: _d, bufferMs: _e, log: _f, ...old } = initialBroadcast();
    await show();
    broadcast.set(old); // `show` merges over the demo's full view
    flushSync();
    for (const l of ['Listeners', 'Throughput', 'Data sent', 'Reconnects', 'Buffer', 'Overruns'])
      expect(q(`dd[aria-label="${l}"]`).textContent).toBe('—');
    expect(q('dd[aria-label="Overruns"]').parentElement!.classList.contains('warn')).toBe(false);
    expect(q('section[aria-label="Event log"]').textContent).toContain('No events yet');
  });

  it('input_meters_read_linear_levels_in_db_and_clip_latches_until_clicked', async () => {
    const b = initialBroadcast();
    b.inputs[0].level = { l: 0.1, r: 0.1 }; // -20 dBFS
    await show({ inputs: b.inputs });
    const meter = q('[role=meter][aria-label="Mic 1 level"]');
    await vi.waitFor(() => expect(meter.getAttribute('aria-valuenow')).toBe('-20'));
    expect(q('[data-testid=peak-db]', strip(1)).textContent).toBe('-20.0');
    const clip = button('Mic 1 clip');
    expect(clip.getAttribute('aria-pressed')).toBe('false');

    const level = (l: number, r: number) => {
      broadcast.update((x) => ({ ...x!, inputs: x!.inputs.map((i) => (i.id === 1 ? { ...i, level: { l, r } } : i)) }));
      flushSync();
    };
    level(1, 0.2);
    expect(clip.getAttribute('aria-pressed')).toBe('true');
    level(0.1, 0.1); // the level drops back: the light stays on until clicked
    expect(clip.getAttribute('aria-pressed')).toBe('true');
    click(clip);
    expect(clip.getAttribute('aria-pressed')).toBe('false');
  });

  it('the_event_log_filters_searches_copies_and_clears', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    const t = await show(
      {
        log: [
          { t: T0, level: 'info', msg: 'Connecting to radio.example.org:8001/main' },
          { t: T0 + 1000, level: 'warn', msg: 'Send buffer overrun' },
          { t: T0 + 2000, level: 'error', msg: 'Connection lost' },
          { t: T0 + 3000, level: 'info', msg: 'Reconnected after 1.5 s' },
        ],
      },
      { broadcast_log_clear: null },
    );
    const log = q('section[aria-label="Event log"]');
    const rows = () => [...log.querySelectorAll('li')].map((li) => `${li.classList[0]} ${li.textContent}`);
    expect(rows()).toHaveLength(4);
    expect(log.querySelector('li time')!.textContent).toBe('14:05:09');

    click(button('Warnings', log));
    expect(rows()).toEqual(['warn 14:05:10warnSend buffer overrun', 'error 14:05:11errorConnection lost']);
    click(button('Errors', log));
    expect(rows()).toEqual(['error 14:05:11errorConnection lost']);
    click(button('All', log));
    const search = q<HTMLInputElement>('input[aria-label="Search log"]');
    type(search, 'CONNECT');
    expect(rows()).toHaveLength(3);
    type(search, 'nothing like it');
    expect(log.textContent).toContain('No matching events');
    type(search, 'lost');

    click(button('Copy log', log));
    await vi.waitFor(() => expect(writeText).toHaveBeenCalledWith('14:05:11 ERROR Connection lost'));
    click(button('Clear', log));
    await vi.waitFor(() => expect(calls(t, 'broadcast_log_clear')).toHaveLength(1));
  });

  it('the_listeners_graph_shows_only_while_the_server_reports_listeners', async () => {
    await show();
    const graphs = q('section[aria-label="Stream graphs"]');
    expect(graphs.querySelector('figure[aria-label="Program level"]')).not.toBeNull();
    expect(graphs.querySelector('figure[aria-label="Throughput"]')).not.toBeNull();
    expect(graphs.querySelector('figure[aria-label="Listeners"]')).toBeNull();
    broadcast.update((x) => ({ ...x!, state: 'live', profileId: 1, listeners: 4 }));
    flushSync();
    expect(graphs.querySelector('figure[aria-label="Listeners"]')).not.toBeNull();
  });

  it('stream_settings_is_a_drawer_that_closes_with_escape', async () => {
    await show();
    expect(document.querySelector('aside[aria-label="Stream settings"]')).toBeNull();
    settings();
    expect(q('aside[aria-label="Stream settings"]')).not.toBeNull();
    expect(button('Stream settings').getAttribute('aria-expanded')).toBe('true');
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    flushSync();
    expect(document.querySelector('aside[aria-label="Stream settings"]')).toBeNull();
  });
});

describe('broadcast window: recording', () => {
  const record = initialBroadcast().record!;

  it('records_and_stops_whether_or_not_live_and_shows_rec_with_the_time', async () => {
    const t = await show();
    click(button('Record'));
    expect(calls(t, 'record_start')).toHaveLength(1);
    broadcast.set({ ...initialBroadcast(), record: { ...record, recording: true, elapsedS: 65, file: '/rec/a.mp3' } });
    flushSync();
    expect(q('[aria-label="Recording"]').textContent).toBe('REC 0:01:05');
    expect(document.body.textContent).toContain('/rec/a.mp3');
    click(button('Stop recording'));
    expect(calls(t, 'record_stop')).toHaveLength(1);
  });

  it('chooses_the_folder_format_and_bitrate', async () => {
    const t = await show({}, { 'plugin:dialog|open': () => '/Volumes/air' });
    expect(document.body.textContent).toContain(record.dir);
    click(button('Choose folder'));
    await vi.waitFor(() => expect(t.lastArgs('set_setting')).toEqual({ key: 'recordDir', value: '/Volumes/air' }));
    const select = q<HTMLSelectElement>('select[aria-label="MP3 bitrate"]');
    select.value = '320';
    select.dispatchEvent(new Event('change', { bubbles: true }));
    expect(t.lastArgs('set_setting')).toEqual({ key: 'recordBitrate', value: '320' });
    click(button('WAV'));
    expect(t.lastArgs('set_setting')).toEqual({ key: 'recordFormat', value: 'wav' });
  });
});
