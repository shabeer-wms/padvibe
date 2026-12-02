// A fake engine for running the UI in a plain browser (no Tauri): it answers the same
// commands and emits the same events as the Rust core, so no component knows it is a demo.
//
// Faders behave like the core's: every volume is a fader position 0..1 (audio gain would be
// position^3), moving a fader overwrites its linked pads' volumes in every bank, and `state`
// for continuous changes (fader/master/pad volume) is emitted at most ~30 times a second.
//
// Console hooks (the page is a plain browser, there is no MIDI hardware):
//   __padvibeDemo.midiCc(7, 100)              set the fader mapped to CC 7 to 100/127, like a controller
//   __padvibeDemo.midiSweep(7, 0, 127, 2000)  sweep it in 7-bit steps at ~100 Hz over 2 s (returns a
//                                             promise); watch the on-screen fader follow smoothly
//   __padvibeDemo.setState({ ... })           replace parts of the snapshot (used by the e2e specs)
import { emit } from '@tauri-apps/api/event';
import { mockIPC } from '@tauri-apps/api/mocks';
import { formatRemaining } from '../lib/format';
import type { BankView, PadView, StateSnapshot, TransportSnapshot } from '../lib/types';

const dur = (s: string) => s.split(':').reduce((a, n) => a * 60 + Number(n), 0);
const KEYS = 'QWERTYUIOPASD';

const mk = (name: string, ext: string, d: string, over: Partial<PadView>): PadView => ({
  name, path: name ? `/samples/${name}.${ext}` : null, color: null, isLooping: false,
  keyboardShortcut: null, midiNote: null, volume: 1, isBackground: false, faderId: null,
  deviceName: null, outputChannels: null, filterType: 'none', filterFrequency: 20000,
  playMode: 'toggle', fadeInMs: 0, fadeOutMs: 0, chokeGroup: null, kind: 'sample', trimStart: 0, trimEnd: null, followNext: false,
  state: name ? 'stopped' : 'empty', positionSeconds: 0, durationSeconds: d ? dur(d) : 0, ...over,
});

function pads(names: string[], files: string[], durs: string[], bgNames: string[], bgDurs: string[]): PadView[] {
  const fg = Array.from({ length: 15 }, (_, i) =>
    mk(names[i] ?? '', files[i] ?? 'wav', durs[i] ?? '', {
      color: i, keyboardShortcut: names[i] ? (KEYS[i] ?? null) : null,
      isLooping: i === 8, faderId: i % 3 === 0 ? 'f1' : i % 3 === 1 ? 'f2' : 'f3',
    }),
  );
  const bg = bgNames.map((n, i) =>
    mk(n, 'mp3', bgDurs[i], { color: 15 + i, isBackground: true, isLooping: i % 2 === 0 || i === 1, faderId: 'f1' }),
  );
  return [...fg, ...bg];
}

const EN_FG = ['Intro Jingle', 'Applause', 'Laugh Track', 'Sting 1', 'Rimshot', 'Airhorn', 'Drum Roll', 'Crowd Cheer', 'Phone Ring', 'Whoosh', 'Door Knock', 'Bell', 'Typing'];
const FG_DUR = ['0:12', '1:30', '0:08', '0:03', '0:02', '0:04', '0:06', '0:15', '0:05', '0:02', '0:02', '0:03', '0:09'];
const BG_DUR = ['3:20', '4:00', '5:10', '2:45', '6:00'];
const INTL_FG = ['സ്വാഗതം', 'तालियाँ', 'ضحك', 'Sting 1', 'ചിരി', 'ढोल', 'تصفيق', 'Crowd Cheer', 'Phone Ring', 'മണി', 'Door Knock', 'جرس', 'Typing'];

const banks: BankView[] = [
  { id: 'b1', name: 'Main', pads: pads(EN_FG, [], FG_DUR, ['Rain Bed', 'Lo-fi Loop', 'Cafe Ambience', 'Fire Crackle', 'Ocean'], BG_DUR) },
  { id: 'b2', name: 'Podcast', pads: pads(EN_FG.slice(0, 6), [], FG_DUR, ['Theme Bed'], ['3:00']) },
  { id: 'b3', name: 'Live set', pads: pads(EN_FG.slice(6, 11), [], FG_DUR.slice(6), [], []) },
  { id: 'b4', name: 'മലയാളം · हिन्दी · العربية', pads: pads(INTL_FG, [], FG_DUR, ['മഴ', 'Lo-fi Loop', 'كافيه', 'आग', 'Ocean'], BG_DUR) },
];

const query = new URLSearchParams(location.search);
const urlTheme = query.get('theme');
// ?splash=1 starts with the engine opening for 3 s, ?splash=error with a failed engine,
// ?splash=fatal with a database from a newer version: for looking at the start-up screens.
const urlSplash = query.get('splash');
const snap: StateSnapshot = {
  banks, activeBank: 0, masterVolume: 0.9,
  faders: [
    { id: 'f1', name: 'Music', volume: 0.8, midiCc: 7 },
    { id: 'f2', name: 'Effects', volume: 0.55, midiCc: 8 },
    { id: 'f3', name: 'Voice', volume: 0.92, midiCc: 9 },
  ],
  settings: {
    selectedAudioDeviceName: 'Scarlett 2i2', remoteEndpointUrl: '', webhookIntervalMs: 1000, gridColumns: 5,
    themeMode: urlTheme === 'light' || urlTheme === 'system' ? urlTheme : 'dark', midiDeviceName: 'RODECaster Pro', bufferFrames: 256,
    padRemaining: true, globalHotkeys: false,
  },
  audioDevices: [
    { id: 0, name: 'Scarlett 2i2', channels: 2, isDefault: true, isSelected: true },
    { id: 1, name: 'Scarlett 18i20', channels: 8, isDefault: false, isSelected: false },
    { id: 2, name: 'MacBook Pro Speakers', channels: 2, isDefault: false, isSelected: false },
  ],
  midiDevices: [{ name: 'RODECaster Pro', connected: true }, { name: 'Launchpad Mini', connected: false }],
  engine: { status: 'ready', message: null, sampleRate: 48000, deviceName: 'Scarlett 2i2' },
  http: { kind: 'running' }, timerSocket: { kind: 'running' }, localIp: '192.168.1.20',
  logPath: '/demo/padvibe.log', learning: false,
  startupError: urlSplash === 'fatal' ? 'This database was created by a newer version of PadVibe (schema 9). Install the latest PadVibe to open it.' : null,
};
if (urlSplash === '1') snap.engine = { status: 'starting', message: 'Opening Scarlett 2i2…', sampleRate: null, deviceName: null };
if (urlSplash === 'error') snap.engine = { status: 'error', message: 'No audio device found', sampleRate: null, deviceName: null };
const cur = () => snap.banks[snap.activeBank].pads;
const play = (p: PadView, pos: number) => Object.assign(p, { state: 'playing', positionSeconds: pos });
play(banks[0].pads[1], 0.46 * dur('1:30'));
play(banks[0].pads[16], 0.3 * dur('4:00'));

const pushState = () => emit('state', structuredClone(snap));

// The core marks the state dirty on continuous changes and emits at most 30 snapshots a second:
// the first goes out at once, the rest wait for the next slot and carry the newest values.
const SLOT_MS = 1000 / 30;
let lastPush = -Infinity;
let pushTimer: ReturnType<typeof setTimeout> | undefined;
function pushCoalesced() {
  const wait = lastPush + SLOT_MS - performance.now();
  if (wait <= 0) {
    clearTimeout(pushTimer);
    pushTimer = undefined;
    lastPush = performance.now();
    void pushState();
  } else {
    pushTimer ??= setTimeout(() => {
      pushTimer = undefined;
      lastPush = performance.now();
      void pushState();
    }, wait);
  }
}

/** A fader move overwrites its linked pads' volumes, in every bank. */
function setFaderVolume(f: { id: string; volume: number }, position: number) {
  f.volume = Math.min(1, Math.max(0, position));
  snap.banks.forEach((b) => b.pads.forEach((p) => p.faderId === f.id && (p.volume = f.volume)));
}

function midiCc(cc: number, value: number) {
  snap.faders.filter((f) => f.midiCc === cc).forEach((f) => setFaderVolume(f, Math.round(value) / 127));
  pushCoalesced();
}

function pushTransport() {
  const ps = cur();
  const remaining = Math.max(0, ...ps.filter((p) => p.state === 'playing' && !p.isBackground)
    .map((p) => (p.isLooping ? p.durationSeconds - (p.positionSeconds % p.durationSeconds) : p.durationSeconds - p.positionSeconds)));
  const t: TransportSnapshot = {
    pads: ps.map(({ state, positionSeconds, durationSeconds }) => ({ state, positionSeconds, durationSeconds })),
    remainingSeconds: remaining, formattedRemaining: formatRemaining(remaining),
    urgency: remaining === 0 || remaining > 30 ? 'normal' : remaining > 10 ? 'warn' : remaining > 5 ? 'critical' : 'blink',
    activeVoices: ps.filter((p) => p.state === 'playing').length,
  };
  return emit('transport', t);
}

function stopEverything() {
  cur().forEach((p) => p.path && Object.assign(p, { state: 'stopped', positionSeconds: 0 }));
}

function trigger(i: number) {
  const p = cur()[i];
  if (!p?.path || p.state === 'starting') return;
  if (p.state === 'playing') p.state = 'paused';
  else {
    p.state = 'starting'; // the engine confirms the voice a moment later
    setTimeout(() => { if (p.state === 'starting') { p.state = 'playing'; pushTransport(); } }, 150);
  }
}

// Same peaks for the same path, so a pad's waveform is stable.
function peaks(path: string) {
  const seed = [...path].reduce((a, c) => a + c.charCodeAt(0), 0) * 0.37;
  return Array.from({ length: 160 }, (_, k) => Math.abs(Math.sin(k * 0.55 + seed) * Math.cos(k * 0.23 + seed * 1.9)));
}

// MIDI Learn: the "controller" answers 1.2 s after start_learn, as the Rust core would.
let learnTimer: ReturnType<typeof setTimeout> | undefined;
function startLearn(t: { target: 'pad' | 'fader'; id: number }) {
  clearTimeout(learnTimer);
  snap.learning = true;
  learnTimer = setTimeout(() => {
    if (t.target === 'pad') cur()[t.id].midiNote = 10000 + 36 + t.id;
    else snap.faders[t.id].midiCc = 20 + t.id;
    snap.learning = false;
    void emit('midi_learned', t);
    void pushState();
  }, 1200);
}

const SETTING_KEYS = ['themeMode', 'gridColumns', 'remoteEndpointUrl', 'bufferFrames'];
function setSetting(key: string, value: string) {
  if (!SETTING_KEYS.includes(key)) throw new Error(`Unknown setting: ${key}`);
  const s = snap.settings as unknown as Record<string, unknown>;
  if (key === 'remoteEndpointUrl') {
    if (value !== '' && !/^https?:\/\/[^/?#\s]/i.test(value)) throw new Error('The webhook URL must start with http:// or https://');
    s[key] = value;
  } else s[key] = key === 'themeMode' ? value : Number(value);
}

// The engine takes a moment to open the device again after a restart or a device change.
let engineTimer: ReturnType<typeof setTimeout> | undefined;
function restartEngine() {
  clearTimeout(engineTimer);
  const device = snap.audioDevices.find((d) => d.isSelected)?.name ?? null;
  snap.engine = { status: 'starting', message: device ? `Opening ${device}…` : null, sampleRate: null, deviceName: null };
  engineTimer = setTimeout(() => {
    snap.engine = { status: 'ready', message: null, sampleRate: 48000, deviceName: device };
    void pushState();
  }, urlSplash === '1' ? 3000 : 900);
}

const handlers: Record<string, (a: any) => unknown> = {
  get_state: () => structuredClone(snap),
  get_waveform: ({ path }) => peaks(path),
  'plugin:dialog|open': () => `/samples/New Sample ${Math.floor(Math.random() * 90 + 10)}.wav`,
  play_pad: ({ i }) => trigger(i),
  stop_pad: ({ i }) => Object.assign(cur()[i], { state: 'stopped', positionSeconds: 0 }),
  stop_all: stopEverything,
  restart_pad: ({ i }) => { cur()[i].positionSeconds = 0; },
  seek_pad: ({ i, fraction }) => { cur()[i].positionSeconds = fraction * cur()[i].durationSeconds; },
  skip_pad: ({ i, seconds }) => {
    const p = cur()[i];
    p.positionSeconds = Math.min(p.durationSeconds, Math.max(0, p.positionSeconds + seconds));
  },
  assign_file: ({ i, path }) => {
    const name = String(path).split('/').pop()!.replace(/\.[^.]+$/, '');
    Object.assign(cur()[i], { path, name, state: 'stopped', positionSeconds: 0, durationSeconds: 5 + (name.length % 20) });
  },
  clear_pad: ({ i }) => Object.assign(cur()[i], { path: null, name: '', state: 'empty', positionSeconds: 0, durationSeconds: 0, keyboardShortcut: null }),
  rename_pad: ({ i, name }) => { cur()[i].name = name; },
  // Like the core: an empty pad named `Pad <n>` at the end of the bank, and removal shifts the rest up.
  add_pad: ({ background }) => {
    const ps = cur();
    ps.push({ ...mk('', 'wav', '', { color: ps.length, isBackground: background === true }), name: `Pad ${ps.length + 1}` });
  },
  remove_pad: ({ i }) => {
    if (cur().length < 2) throw new Error('Cannot remove the last pad of a bank');
    cur().splice(i, 1);
  },
  update_pad_volume: ({ i, volume }) => { cur()[i].volume = volume; },
  set_pad_looping: ({ i, on }) => { cur()[i].isLooping = on; },
  set_pad_background: ({ i, on }) => { cur()[i].isBackground = on; },
  set_pad_shortcut: ({ i, key }) => {
    const other = cur().find((p, n) => n !== i && key && p.keyboardShortcut?.toLowerCase() === key);
    if (other) throw new Error(`Key ${key.toUpperCase()} is already used by ${other.name || 'another pad'}`);
    cur()[i].keyboardShortcut = key;
  },
  set_pad_midi: ({ i, id }) => { cur()[i].midiNote = id; },
  set_pad_output: ({ i, device, channels }) => Object.assign(cur()[i], { deviceName: device, outputChannels: channels }),
  set_pad_filter: ({ i, filterType, hz }) => Object.assign(cur()[i], { filterType, filterFrequency: hz }),
  // A linked pad takes the fader's volume, as in the core.
  assign_pad_fader: ({ i, fader }) => {
    const p = cur()[i];
    p.faderId = fader;
    const f = snap.faders.find((x) => x.id === fader);
    if (f) p.volume = f.volume;
  },
  rename_fader: ({ id, name }) => { snap.faders.find((f) => f.id === id)!.name = name; },
  delete_fader: ({ id }) => {
    snap.faders = snap.faders.filter((f) => f.id !== id);
    snap.banks.forEach((b) => b.pads.forEach((p) => p.faderId === id && (p.faderId = null)));
  },
  set_fader_midi: ({ id, cc }) => { snap.faders.find((f) => f.id === id)!.midiCc = cc; },
  set_setting: ({ key, value }) => {
    setSetting(key, value);
    if (key === 'bufferFrames') restartEngine();
  },
  select_audio_device: ({ name }) => {
    snap.audioDevices.forEach((d) => (d.isSelected = d.name === name));
    snap.settings.selectedAudioDeviceName = name;
    restartEngine();
  },
  refresh_audio_devices: () => undefined,
  refresh_midi_devices: () => undefined,
  midi_connect: ({ name }) => {
    snap.midiDevices.forEach((d) => (d.connected = d.name === name));
    snap.settings.midiDeviceName = name;
  },
  midi_disconnect: () => {
    snap.midiDevices.forEach((d) => (d.connected = false));
    snap.settings.midiDeviceName = null;
  },
  restart_engine: restartEngine,
  // The popup is a separate demo instance, so it shows 00:00: only the real app shares one engine.
  open_timer_window: () => { window.open('?window=timer', 'padvibe-timer', 'popup,width=260,height=56'); },
  start_learn: ({ target }) => startLearn(target),
  cancel_learn: () => { clearTimeout(learnTimer); snap.learning = false; },
  update_fader_volume: ({ idx, volume }) => setFaderVolume(snap.faders[idx], volume),
  update_master_volume: ({ volume }) => { snap.masterVolume = volume; },
  add_fader: ({ name }) => {
    const id = `f${Date.now()}`;
    snap.faders.push({ id, name, volume: 0.8, midiCc: null });
    return id;
  },
  switch_tab: ({ i }) => { stopEverything(); snap.activeBank = i; },
  add_bank: ({ name }) => { snap.banks.push({ id: `b${Date.now()}`, name, pads: pads([], [], [], [], []) }); },
  rename_bank: ({ i, name }) => { snap.banks[i].name = name; },
  delete_bank: ({ i }) => {
    if (snap.banks.length < 2) throw new Error('Cannot delete the last bank');
    snap.banks.splice(i, 1);
    snap.activeBank = Math.min(snap.activeBank, snap.banks.length - 1);
  },
};
// Commands that change the snapshot (not just transport) re-publish it afterwards.
// Continuous volume changes are coalesced (see pushCoalesced).
const continuous = new Set(['update_fader_volume', 'update_master_volume', 'update_pad_volume']);
const quiet = new Set(['get_state', 'get_waveform', 'plugin:dialog|open', 'play_pad', 'stop_pad', 'stop_all', 'restart_pad', 'seek_pad', 'skip_pad']);

export function startDemo() {
  if (urlSplash === '1') restartEngine();
  lastPush = -Infinity;
  pushTimer = undefined;
  // Test hook for the Playwright specs (e2e/): replaces parts of the snapshot (for instance the
  // banks and faders with a fixture of names in several scripts) and re-publishes it through the
  // normal state event. Only the demo defines it; inside Tauri this file is never loaded.
  (window as unknown as { __padvibeDemo: unknown }).__padvibeDemo = {
    setState(partial: Partial<StateSnapshot>) {
      Object.assign(snap, structuredClone(partial));
      return pushState();
    },
    midiCc,
    /** Feeds only the 7-bit steps that change, ~100 per second at most, like a real controller. */
    midiSweep(cc: number, from: number, to: number, ms: number) {
      const steps = Math.max(1, Math.round(ms / 10));
      let n = 0;
      let last = Number.NaN;
      return new Promise<void>((resolve) => {
        const t = setInterval(() => {
          const v = Math.round(from + ((to - from) * ++n) / steps);
          if (v !== last) midiCc(cc, (last = v));
          if (n >= steps) {
            clearInterval(t);
            resolve();
          }
        }, 10);
      });
    },
  };
  mockIPC(
    (cmd, args) => {
      const out = handlers[cmd]?.(args ?? {});
      if (continuous.has(cmd)) pushCoalesced();
      else if (!quiet.has(cmd)) void pushState();
      if (cmd !== 'get_state') void pushTransport();
      return out;
    },
    { shouldMockEvents: true },
  );

  let last = performance.now();
  setInterval(() => {
    const now = performance.now();
    const dt = (now - last) / 1000;
    last = now;
    for (const p of cur()) {
      if (p.state !== 'playing') continue;
      p.positionSeconds += dt;
      if (p.positionSeconds >= p.durationSeconds) {
        if (p.isLooping) p.positionSeconds %= p.durationSeconds;
        else Object.assign(p, { state: 'stopped', positionSeconds: 0 });
      }
    }
    void pushTransport();
  }, 100);

  // Smooth pseudo-random master peaks while anything plays, silence otherwise.
  setInterval(() => {
    const t = performance.now();
    const voices = cur().filter((p) => p.state === 'playing').length;
    const lvl = (ph: number) => (voices ? Math.min(1, (0.3 + 0.15 * voices) * (0.55 + 0.45 * Math.abs(Math.sin(t / 170 + ph)) * (0.8 + 0.2 * Math.sin(t / 43 + ph)))) * snap.masterVolume : 0);
    const l = lvl(0), r = lvl(1.3);
    void emit('levels', { peakL: l, peakR: r, rmsL: l * 0.7, rmsR: r * 0.7 });
  }, 33);
}
