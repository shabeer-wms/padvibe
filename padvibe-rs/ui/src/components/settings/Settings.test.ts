import { flushSync, mount, unmount } from 'svelte';
import { get } from 'svelte/store';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { dialogStack } from '../../lib/dialogs';
import { notices, state, transport } from '../../lib/stores';
import type { SettingsSection } from '../../lib/dialogs';
import type { StateSnapshot } from '../../lib/types';
import { pad } from '../../test/fixtures';
import { mockTauri, type Handler } from '../../test/mockTauri';
import App from '../../App.svelte';
import Splash from '../Splash.svelte';
import SettingsDialog from '../dialogs/SettingsDialog.svelte';

const comps: ReturnType<typeof mount>[] = [];
const mountIt = (c: Parameters<typeof mount>[0], props?: Record<string, unknown>) => {
  comps.push(mount(c, { target: document.body, props }));
  flushSync();
};
afterEach(() => {
  comps.splice(0).forEach((c) => unmount(c));
  dialogStack.set([]);
  state.set(null);
  transport.set(null);
  notices.set([]);
  document.body.innerHTML = '';
  vi.restoreAllMocks();
});

const snap = (over: Partial<StateSnapshot> = {}): StateSnapshot => ({
  banks: [{ id: 'b1', name: 'Main', pads: [pad()] }],
  activeBank: 0, faders: [], masterVolume: 1,
  settings: {
    selectedAudioDeviceName: 'Scarlett', remoteEndpointUrl: '', webhookIntervalMs: 1000, gridColumns: 5,
    themeMode: 'dark', midiDeviceName: null, bufferFrames: 256,
  },
  audioDevices: [
    { id: 0, name: 'Scarlett', channels: 2, isDefault: true, isSelected: true },
    { id: 1, name: 'Multi 8', channels: 8, isDefault: false, isSelected: false },
  ],
  midiDevices: [{ name: 'RODECaster Pro', connected: true }, { name: 'Launchpad', connected: false }],
  engine: { status: 'ready', message: null, sampleRate: 48000, deviceName: 'Scarlett' },
  http: { kind: 'running' }, timerSocket: { kind: 'running' }, localIp: '192.168.1.24',
  logPath: '/logs/padvibe_1.log', learning: false, startupError: null, ...over,
});

function open(section: SettingsSection = 'general', over: Partial<StateSnapshot> = {}, handlers: Record<string, Handler> = {}) {
  const tauri = mockTauri(handlers);
  state.set(snap(over));
  const onclose = vi.fn();
  mountIt(SettingsDialog, { section, onclose });
  return { tauri, onclose };
}
const $ = <T extends HTMLElement = HTMLElement>(sel: string) => document.querySelector<T>(sel)!;
const byText = (sel: string, text: string) =>
  [...document.querySelectorAll<HTMLElement>(sel)].find((e) => e.textContent?.trim() === text)!;
const type = (el: HTMLInputElement, v: string) => {
  el.value = v;
  el.dispatchEvent(new Event('input', { bubbles: true }));
  flushSync();
};
const clip = () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
  return writeText;
};

describe('settings dialog', () => {
  it('settings_rail_has_5_sections_and_integrations_shows_ip_and_copy', async () => {
    open('general');
    const rail = [...document.querySelectorAll('nav[aria-label="Settings sections"] button')];
    expect(rail.map((b) => b.textContent?.trim())).toEqual(['General', 'Audio', 'MIDI', 'Integrations', 'Diagnostics']);
    expect(rail[0].getAttribute('aria-current')).toBe('page');
    (rail[3] as HTMLElement).click();
    flushSync();
    expect(rail[3].getAttribute('aria-current')).toBe('page');
    const text = document.body.textContent!;
    expect(text).toContain('192.168.1.24');
    expect(text).toContain('http://192.168.1.24:9696/state');
    expect(text).toContain('http://192.168.1.24:9696/overlay/timer');
    expect(document.querySelector('.s-warn')!.textContent).toMatch(/open to every device on this network, with no password/i);
    const writeText = clip();
    const copies = [...document.querySelectorAll<HTMLElement>('button')].filter((b) => b.textContent?.trim() === 'Copy');
    expect(copies).toHaveLength(2);
    copies[0].click();
    await vi.waitFor(() => expect(writeText).toHaveBeenCalledWith('http://192.168.1.24:9696/state'));
    await vi.waitFor(() => expect(get(notices).map((n) => n.text)).toContain('Copied'));
    copies[1].click();
    await vi.waitFor(() => expect(writeText).toHaveBeenLastCalledWith('http://192.168.1.24:9696/overlay/timer'));
  });

  it('opens_on_the_requested_section', () => {
    open('diagnostics');
    expect($('nav button[aria-current="page"]').textContent?.trim()).toBe('Diagnostics');
  });

  it('integrations_without_a_network_address_falls_back_to_localhost', () => {
    open('integrations', { localIp: null });
    expect(document.body.textContent).toContain('No network address found');
    expect(document.body.textContent).toContain('http://localhost:9696/state');
    expect(document.body.textContent).not.toContain('null');
  });

  it('webhook_url_validation_blocks_non_http', () => {
    const { tauri } = open('integrations');
    const input = $<HTMLInputElement>('input[aria-label="Webhook URL"]');
    const save = byText('button', 'Save') as HTMLButtonElement;
    for (const bad of ['ftp://example.com/x', 'example.com', 'http://', 'javascript:alert(1)', 'https:///x']) {
      type(input, bad);
      expect(save.disabled, bad).toBe(true);
      expect($('.d-err').textContent).toMatch(/http:\/\/ or https:\/\//);
      save.click();
      flushSync();
    }
    expect(tauri.calls.some((c) => c.cmd === 'set_setting')).toBe(false);
    type(input, 'https://hooks.example.com/padvibe');
    expect(save.disabled).toBe(false);
    expect(document.querySelector('.d-err')).toBeNull();
    save.click();
    expect(tauri.lastArgs('set_setting')).toEqual({ key: 'remoteEndpointUrl', value: 'https://hooks.example.com/padvibe' });
  });

  it('webhook_empty_url_disables_the_webhook', () => {
    const { tauri } = open('integrations', { settings: { ...snap().settings, remoteEndpointUrl: 'http://x.test/h' } });
    const input = $<HTMLInputElement>('input[aria-label="Webhook URL"]');
    expect(input.value).toBe('http://x.test/h');
    type(input, '  ');
    const save = byText('button', 'Save') as HTMLButtonElement;
    expect(save.disabled).toBe(false);
    save.click();
    expect(tauri.lastArgs('set_setting')).toEqual({ key: 'remoteEndpointUrl', value: '' });
  });

  it('general_sets_theme_and_grid_columns', () => {
    const { tauri } = open('general');
    byText('[aria-pressed]', 'Light').click();
    expect(tauri.lastArgs('set_setting')).toEqual({ key: 'themeMode', value: 'light' });
    const cols = [...document.querySelectorAll('[aria-label="Grid columns"] button')].map((b) => b.textContent?.trim());
    expect(cols).toEqual(['4', '5', '6', '8', '10']);
    expect($('[aria-label="Grid columns"] [aria-pressed="true"]').textContent?.trim()).toBe('5');
    byText('[aria-label="Grid columns"] button', '8').click();
    expect(tauri.lastArgs('set_setting')).toEqual({ key: 'gridColumns', value: '8' });
  });

  it('audio_lists_devices_selects_refreshes_and_sets_buffer_size', () => {
    const { tauri } = open('audio');
    expect(document.querySelectorAll('.d-opt')).toHaveLength(2);
    expect($('.d-opt[aria-pressed="true"]').textContent).toContain('Scarlett');
    [...document.querySelectorAll<HTMLElement>('.d-opt')].find((e) => e.querySelector('.name')!.textContent === 'Multi 8')!.click();
    expect(tauri.lastArgs('select_audio_device')).toEqual({ name: 'Multi 8' });
    byText('button', 'Refresh').click();
    expect(tauri.calls.some((c) => c.cmd === 'refresh_audio_devices')).toBe(true);
    const sizes = [...document.querySelectorAll('[aria-label="Buffer size"] button')].map((b) => b.textContent?.trim());
    expect(sizes).toEqual(['64', '128', '256', '512', '1024']);
    expect($('[aria-label="Buffer size"] [aria-pressed="true"]').textContent?.trim()).toBe('256');
    byText('[aria-label="Buffer size"] button', '128').click();
    expect(tauri.lastArgs('set_setting')).toEqual({ key: 'bufferFrames', value: '128' });
  });

  it('midi_connects_disconnects_and_refreshes', () => {
    const { tauri } = open('midi');
    byText('button', 'Connect').click();
    expect(tauri.lastArgs('midi_connect')).toEqual({ name: 'Launchpad' });
    byText('button', 'Disconnect').click();
    expect(tauri.calls.some((c) => c.cmd === 'midi_disconnect')).toBe(true);
    byText('button', 'Refresh').click();
    expect(tauri.calls.some((c) => c.cmd === 'refresh_midi_devices')).toBe(true);
  });

  it('diagnostics_shows_pills_device_error_restart_and_log_path', async () => {
    const { tauri } = open('diagnostics', {
      engine: { status: 'error', message: 'Device unplugged', sampleRate: 44100, deviceName: 'Scarlett' },
    });
    const text = document.body.textContent!;
    expect(text).toContain('Device unplugged');
    expect(text).toContain('44.1 kHz');
    expect(text).toContain('Scarlett');
    expect(text).toContain('/logs/padvibe_1.log');
    expect(document.querySelector('.pill.red')!.textContent).toContain('Engine');
    byText('button', 'Restart engine').click();
    expect(tauri.calls.some((c) => c.cmd === 'restart_engine')).toBe(true);
    const writeText = clip();
    byText('button', 'Copy').click();
    await vi.waitFor(() => expect(writeText).toHaveBeenCalledWith('/logs/padvibe_1.log'));
  });

  it('diagnostics_shows_port_in_use_row', () => {
    open('diagnostics', {
      http: { kind: 'unavailable', reason: 'port in use' },
      timerSocket: { kind: 'unavailable', reason: 'port in use' },
    });
    const rows = [...document.querySelectorAll('[data-row]')].map((r) => r.textContent?.replace(/\s+/g, ' ').trim());
    expect(rows).toContain('API unavailable: port in use');
    expect(rows).toContain('Timer socket unavailable: port in use');
  });

  it('diagnostics_has_no_unavailable_rows_when_both_ports_run', () => {
    open('diagnostics');
    expect(document.querySelector('[data-row]')).toBeNull();
    expect(document.body.textContent).toContain(':9696');
  });
});

describe('splash and startup error', () => {
  const app = (s: StateSnapshot | null, handlers: Record<string, Handler> = {}) => {
    const t = mockTauri({ get_waveform: [], ...handlers });
    state.set(s);
    mountIt(App);
    return t;
  };

  it('startup_error_screen_for_newer_database_version', () => {
    app(snap({ startupError: 'This database was created by a newer version of PadVibe (schema 9).' }));
    const err = $('[role="alert"]');
    expect(err.textContent).toContain('newer version of PadVibe');
    expect(document.querySelector('[data-pad]')).toBeNull();
    expect(document.querySelector('header')).toBeNull();
  });

  it('splash_shows_progress_while_starting_and_the_app_once_ready', () => {
    app(snap({ engine: { status: 'starting', message: 'Opening Scarlett…', sampleRate: null, deviceName: null } }));
    expect(document.body.textContent).toContain('PadVibe');
    expect(document.body.textContent).toContain('Professional Audio Bus Engine');
    expect(document.body.textContent).toContain('Opening Scarlett…');
    expect(document.querySelector('[role="progressbar"]')).not.toBeNull();
    expect(document.querySelector('header')).toBeNull();
    state.set(snap());
    flushSync();
    expect(document.querySelector('[role="progressbar"]')).toBeNull();
    expect(document.querySelector('header')).not.toBeNull();
  });

  it('splash_before_the_first_state_has_a_status_line', () => {
    app(null);
    expect(document.querySelector('[role="progressbar"]')).not.toBeNull();
    expect(document.querySelector('.status')!.textContent!.length).toBeGreaterThan(0);
  });

  it('splash_shows_error_box_when_engine_fails', () => {
    const t = app(snap({ engine: { status: 'error', message: 'No audio device found', sampleRate: null, deviceName: null } }));
    expect($('[role="alert"]').textContent).toContain('No audio device found');
    expect(document.querySelector('[role="progressbar"]')).toBeNull();
    byText('button', 'Restart engine').click();
    expect(t.calls.some((c) => c.cmd === 'restart_engine')).toBe(true);
    byText('button', 'Open settings').click();
    flushSync();
    expect(document.querySelector('[role="dialog"]')).not.toBeNull();
  });

  it('splash_component_alone_renders_without_a_snapshot', () => {
    mockTauri();
    mountIt(Splash);
    expect(document.body.textContent).toContain('PadVibe');
  });
});
