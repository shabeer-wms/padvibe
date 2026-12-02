// The broadcast and deck parts of the demo engine (see demoBackend.ts): a fake stream that goes
// live, drops and reconnects, fake inputs with moving meters and decks that advance.
import type {
  BroadcastView, DecksView, DeckView, InputConfig, InputDeviceView, PadView, PlaylistView, StreamProfileInput,
  StreamProfileView,
} from '../lib/types';

const name = (path: string) => path.split(/[\\/]/).pop()!.replace(/\.[^.]+$/, '');
/** A stable fake length (2–5 min) per path. */
const lengthOf = (path: string) => 120 + ([...path].reduce((a, c) => a + c.charCodeAt(0), 0) % 180);

const PRESET_DEFAULTS = {
  libretimeMain: { port: 8001, mount: '/main', user: 'source' },
  libretimeShow: { port: 8002, mount: '/show', user: '' },
  icecast: { port: 8000, mount: '/stream', user: 'source' },
} as const;

export const INPUT_DEVICES: InputDeviceView[] = [
  { name: 'Scarlett 18i20', channels: 18 },
  { name: 'Dante Virtual Soundcard', channels: 64 },
  { name: 'MacBook Pro Microphone', channels: 1 },
];

const profile = (over: Partial<StreamProfileView> & Pick<StreamProfileView, 'id' | 'name' | 'kind'>): StreamProfileView => ({
  host: 'radio.example.org', ...PRESET_DEFAULTS[over.kind], hasPassword: true, tls: false, format: 'mp3', bitrate: 128,
  sampleRate: 44100, channels: 2, nameTag: 'PadVibe', description: '', genre: '', public: false, ...over,
});

const item = (id: number, title: string) => ({ id, path: `/music/${title}.mp3`, title });

export function initialBroadcast(): BroadcastView {
  return {
    state: 'idle', profileId: null, error: null, elapsedS: 0, listeners: null, title: '', programVolume: 0.9, duckDb: -12,
    programPeak: { l: 0, r: 0 },
    profiles: [
      profile({ id: 1, name: 'Station main', kind: 'libretimeMain' }),
      profile({ id: 2, name: 'Live show (DJ)', kind: 'libretimeShow', user: 'dj', hasPassword: false, format: 'opus', bitrate: 96, sampleRate: 48000 }),
    ],
    inputs: [
      { id: 1, deviceName: 'Scarlett 18i20', channels: [0, null], name: 'Mic 1', volume: 0.85, mute: false, toProgram: true, monitor: false, talkover: true, level: { l: 0, r: 0 }, status: 'ok' },
      { id: 2, deviceName: 'Dante Virtual Soundcard', channels: [2, 3], name: 'Studio feed', volume: 0.7, mute: false, toProgram: true, monitor: true, talkover: false, level: { l: 0, r: 0 }, status: 'noSignal' },
    ],
    cueDevice: null, cueChannels: null, autoConnect: false,
    record: { recording: false, elapsedS: 0, file: null, error: null, dir: '/Users/demo/Music/PadVibe Recordings', format: 'mp3', bitrate: 192 },
    kbps: 0, bytesSent: 0, overruns: 0, reconnects: 0, connectedAtMs: null, bufferMs: 0, log: [],
  };
}

const deck = (index: number, playlistId: number | null): DeckView => ({
  index, path: null, title: '', positionS: 0, durationS: 0, playing: false, volume: 0.9, toProgram: true, toCue: false,
  cueS: null, level: { l: 0, r: 0 }, playlistId,
});

export function initialDecks(): DecksView {
  const playlists: PlaylistView[] = [
    { id: 1, name: 'Morning', items: [item(1, 'Sunrise Theme'), item(2, 'Coffee Run'), item(3, 'Traffic Update Bed'), item(4, 'ഉദയം')] },
    { id: 2, name: 'Evening', items: [item(5, 'Night Drive'), item(6, 'شروق'), item(7, 'Slow Burn')] },
  ];
  const d = { count: 2, crossfader: 0.5, decks: [deck(0, 1), deck(1, 2)], playlists, autoNext: true, fadeMs: 3000 };
  load(d.decks[0], playlists[0].items[0].path);
  load(d.decks[1], playlists[1].items[0].path);
  return d;
}

function load(d: DeckView, path: string) {
  Object.assign(d, { path, title: name(path), positionS: 0, durationS: lengthOf(path), playing: false, cueS: null });
}

/** Command handlers and a clock for the `b` and `k` sections; `push` re-publishes the state. */
export function broadcastDemo(b: BroadcastView, k: DecksView, push: () => void) {
  let manualTitle = '';
  let autoTitle = '';
  let liveFor = 0; // seconds since the last (re)connect
  let timer: ReturnType<typeof setTimeout> | undefined;
  const log = (level: 'info' | 'warn' | 'error', msg: string) => {
    b.log = [...(b.log ?? []), { t: Date.now(), level, msg }].slice(-200);
  };
  const setTitle = () => {
    const next = manualTitle || autoTitle;
    if (next !== b.title && b.state === 'live' && next) log('info', `Metadata updated: "${next}"`);
    b.title = next;
  };
  const later = (ms: number, fn: () => void) => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      fn();
      push();
    }, ms);
  };

  function connect(reconnect: boolean) {
    b.state = reconnect ? 'reconnecting' : 'connecting';
    later(reconnect ? 1500 : 1200, () => {
      Object.assign(b, { state: 'live', error: null, listeners: b.listeners ?? 3, connectedAtMs: Date.now() });
      liveFor = 0;
      log('info', reconnect ? 'Reconnected after 1.5 s' : 'Connected: Icecast 2.4.4 accepted the source');
    });
  }
  /** The server closed the connection: reconnect with backoff (the demo waits 1.5 s). */
  function drop() {
    if (b.state !== 'live') return;
    b.error = 'Connection lost: the server closed the connection';
    Object.assign(b, { reconnects: (b.reconnects ?? 0) + 1, connectedAtMs: null, kbps: 0 });
    log('error', b.error);
    log('warn', 'Reconnecting in 1.5 s (attempt 1)');
    connect(true);
    push();
  }

  const findProfile = (id: number) => {
    const p = b.profiles.find((x) => x.id === id);
    if (!p) throw new Error('No such stream profile');
    return p;
  };
  function validate(p: StreamProfileInput) {
    if (!p.name.trim()) throw new Error('The profile needs a name');
    if (!p.host.trim()) throw new Error('The server address is empty');
    if (!(p.port >= 1 && p.port <= 65535)) throw new Error('The port must be 1 to 65535');
    if (!p.mount.startsWith('/')) throw new Error('The mount must start with /');
  }
  const deckAt = (i: number) => {
    const d = k.decks[i];
    if (!d) throw new Error('No such deck');
    return d;
  };
  const playlist = (id: number) => {
    const p = k.playlists.find((x) => x.id === id);
    if (!p) throw new Error('No such playlist');
    return p;
  };
  let nextItem = 100;

  const handlers: Record<string, (a: any) => unknown> = {
    list_input_devices: () => structuredClone(INPUT_DEVICES),
    set_input: ({ input }: { input: InputConfig }) => {
      const dev = INPUT_DEVICES.find((d) => d.name === input.deviceName);
      if (!dev) throw new Error(`No input device named ${input.deviceName}`);
      const [a, r] = input.channels;
      if (a >= dev.channels || (r != null && r >= dev.channels)) throw new Error('That channel is not on the device');
      const old = input.id != null ? b.inputs.find((x) => x.id === input.id) : undefined;
      if (old) {
        Object.assign(old, input, { id: old.id });
        return old.id;
      }
      const id = Math.max(0, ...b.inputs.map((x) => x.id)) + 1;
      b.inputs.push({ ...input, id, volume: 0.8, level: { l: 0, r: 0 }, status: 'ok' });
      return id;
    },
    remove_input: ({ id }) => { b.inputs = b.inputs.filter((x) => x.id !== id); },
    set_input_volume: ({ id, v }) => { b.inputs.find((x) => x.id === id)!.volume = v; },
    set_program_volume: ({ v }) => { b.programVolume = v; },
    stream_profile_save: ({ profile: p, password }: { profile: StreamProfileInput; password: string | null }) => {
      validate(p);
      const old = p.id != null ? findProfile(p.id) : undefined;
      if (old) {
        Object.assign(old, p, { id: old.id, hasPassword: old.hasPassword || !!password });
        return old.id;
      }
      const id = Math.max(0, ...b.profiles.map((x) => x.id)) + 1;
      b.profiles.push({ ...p, id, hasPassword: !!password });
      return id;
    },
    stream_profile_delete: ({ id }) => {
      if (b.profileId === id && b.state !== 'idle') throw new Error('Stop the stream before deleting its profile');
      b.profiles = b.profiles.filter((x) => x.id !== id);
    },
    // The core connects, authenticates and hangs up; the demo fails for a host with "fail" in it.
    stream_profile_test: ({ profile: p, password }: { profile: StreamProfileInput; password: string | null }) =>
      new Promise((resolve, reject) =>
        setTimeout(() => {
          try {
            validate(p);
          } catch (e) {
            return reject(e);
          }
          const stored = p.id != null && b.profiles.find((x) => x.id === p.id)?.hasPassword;
          if (p.host.includes('fail') || (!password && !stored)) reject(new Error('Authentication failed (401 Unauthorized)'));
          else resolve(`Connected to ${p.host}:${p.port}${p.mount} (Icecast 2.4.4)`);
        }, 500),
      ),
    stream_go_live: ({ id }) => {
      if (b.state !== 'idle') throw new Error('Already on air: stop first');
      if (!findProfile(id).hasPassword) throw new Error('The profile has no password');
      const p = findProfile(id);
      Object.assign(b, { profileId: id, error: null, elapsedS: 0, listeners: null, bytesSent: 0, overruns: 0, reconnects: 0 });
      log('info', `Connecting to ${p.host}:${p.port}${p.mount} (${p.format === 'mp3' ? 'MP3' : 'Opus'} ${p.bitrate} kbps)`);
      connect(false);
    },
    stream_stop: () => {
      clearTimeout(timer);
      Object.assign(b, { state: 'idle', profileId: null, error: null, elapsedS: 0, listeners: null, kbps: 0, bufferMs: 0, connectedAtMs: null });
      log('info', 'Stream stopped');
    },
    broadcast_log_clear: () => { b.log = []; },
    record_start: () => {
      const r = b.record!;
      if (r.recording) return;
      const stamp = new Date().toISOString().slice(0, 19).replace('T', ' ').replaceAll(':', '-');
      Object.assign(r, { recording: true, elapsedS: 0, error: null, file: `${r.dir}/PadVibe ${stamp}.${r.format}` });
      log('info', `Recording to ${r.file}`);
    },
    record_stop: () => {
      if (!b.record!.recording) return;
      b.record!.recording = false;
      log('info', `Recording saved: ${b.record!.file}`);
    },
    stream_set_title: ({ text }) => {
      manualTitle = String(text).trim();
      setTitle();
    },
    deck_load: ({ deck: i, path }) => {
      const d = deckAt(i);
      if (d.playing) throw new Error(`Deck ${i + 1} is playing: pause it first`);
      load(d, path);
    },
    deck_play: ({ deck: i }) => {
      const d = deckAt(i);
      if (!d.path) throw new Error(`Deck ${i + 1} has no track`);
      d.playing = true;
      autoTitle = d.title;
      setTitle();
    },
    deck_pause: ({ deck: i }) => { deckAt(i).playing = false; },
    deck_cue: ({ deck: i }) => {
      const d = deckAt(i);
      if (d.playing) Object.assign(d, { playing: false, positionS: d.cueS ?? 0 });
      else d.cueS = d.positionS;
    },
    deck_seek: ({ deck: i, seconds }) => {
      const d = deckAt(i);
      d.positionS = Math.min(d.durationS, Math.max(0, seconds));
    },
    deck_volume: ({ deck: i, v }) => { deckAt(i).volume = v; },
    deck_routing: ({ deck: i, toProgram, toCue }) => Object.assign(deckAt(i), { toProgram, toCue }),
    deck_crossfader: ({ v }) => { k.crossfader = Math.min(1, Math.max(0, v)); },
    deck_set_playlist: ({ deck: i, playlistId }) => { deckAt(i).playlistId = playlistId; },
    playlist_create: ({ name: n }) => {
      const id = Math.max(0, ...k.playlists.map((p) => p.id)) + 1;
      k.playlists.push({ id, name: String(n), items: [] });
      return id;
    },
    playlist_add: ({ id, paths }) => {
      playlist(id).items.push(...(paths as string[]).map((p) => ({ id: nextItem++, path: p, title: name(p) })));
    },
    playlist_remove: ({ id, itemId }) => {
      const p = playlist(id);
      p.items = p.items.filter((x) => x.id !== itemId);
    },
    playlist_move: ({ id, from, to }) => {
      const { items } = playlist(id);
      if (!items[from] || to < 0 || to >= items.length) throw new Error('Invalid position');
      items.splice(to, 0, ...items.splice(from, 1));
    },
  };

  /** Settings that live in these sections; false for any other key. */
  function setting(key: string, value: string) {
    const bool = () => {
      if (value !== 'true' && value !== 'false') throw new Error(`${key} must be true or false`);
      return value === 'true';
    };
    if (key === 'duckDb') b.duckDb = Math.min(0, Math.max(-30, Number(value)));
    else if (key === 'autoConnect') b.autoConnect = bool();
    else if (key === 'recordDir') b.record!.dir = value || '/Users/demo/Music/PadVibe Recordings';
    else if (key === 'recordFormat') {
      if (value !== 'mp3' && value !== 'wav') throw new Error('Invalid value');
      b.record!.format = value;
    } else if (key === 'recordBitrate') b.record!.bitrate = Number(value);
    else if (key === 'deckAutoNext') k.autoNext = bool();
    else if (key === 'deckFadeMs') k.fadeMs = Math.min(10000, Math.max(0, Math.round(Number(value))));
    else return false;
    return true;
  }

  const wobble = (t: number, ph: number) => 0.55 + 0.45 * Math.abs(Math.sin(t / 170 + ph)) * (0.8 + 0.2 * Math.sin(t / 43 + ph));

  /** Advance clocks by `dt` seconds and compute meters at time `t` (ms); `pads` are the active bank's. */
  function tick(dt: number, t: number, pads: PadView[]) {
    if (b.record!.recording) b.record!.elapsedS += dt;
    if (b.state === 'live') {
      b.elapsedS += dt;
      liveFor += dt;
      const crossed = (every: number) => Math.floor(liveFor / every) !== Math.floor((liveFor - dt) / every);
      if (crossed(10)) {
        const n = Math.max(0, (b.listeners ?? 0) + Math.round(Math.sin(t / 7000) * 2));
        if (n !== b.listeners) log('info', `Listeners: ${n}`);
        b.listeners = n;
      }
      const target = b.profiles.find((p) => p.id === b.profileId)?.bitrate ?? 128;
      b.kbps = target * (1 + 0.05 * Math.sin(t / 900) + 0.03 * Math.sin(t / 233));
      b.bytesSent = (b.bytesSent ?? 0) + (b.kbps * 1000 / 8) * dt;
      b.bufferMs = 180 + 60 * Math.sin(t / 1300);
      if (crossed(25)) { // a scripted encoder hiccup twice a minute
        b.overruns = (b.overruns ?? 0) + 1;
        b.bufferMs = 950;
        log('warn', 'Send buffer overrun: 120 ms of audio dropped');
      }
      if (liveFor > 60) drop(); // a demo server that hangs up once a minute
    }
    let music = 0;
    k.decks.forEach((d, i) => {
      if (d.playing) {
        d.positionS += dt;
        const end = d.durationS - (k.autoNext ? (k.fadeMs ?? 0) / 1000 : 0);
        if (d.positionS >= end) {
          const list = d.playlistId != null ? k.playlists.find((p) => p.id === d.playlistId) : undefined;
          const at = list?.items.findIndex((x) => x.path === d.path) ?? -1;
          const next = k.autoNext && list ? list.items[at + 1] : undefined;
          if (next) {
            load(d, next.path);
            d.playing = true;
            autoTitle = d.title;
            setTitle();
          } else if (d.positionS >= d.durationS) Object.assign(d, { playing: false, positionS: d.durationS });
        }
      }
      const lv = d.playing ? 0.6 * wobble(t, i * 2.1) * d.volume : 0;
      d.level = { l: lv, r: lv * 0.92 };
      const xf = i === 0 ? Math.cos(k.crossfader * Math.PI / 2) : Math.sin(k.crossfader * Math.PI / 2);
      if (d.toProgram) music = Math.max(music, lv * xf);
    });
    const voices = pads.filter((p) => p.state === 'playing' && p.sendProgram).length;
    music = Math.max(music, voices ? Math.min(1, (0.3 + 0.15 * voices) * wobble(t, 0.7)) : 0);
    let voice = 0;
    b.inputs.forEach((x, i) => {
      // the first input clips for 100 ms every 11 s
      const lv = x.status === 'ok' ? (i === 0 && t % 11000 < 100 ? 1 : 0.5 * wobble(t * 1.3, i + 0.4)) : 0;
      x.level = { l: lv, r: x.channels[1] == null ? lv : lv * 0.9 };
      if (x.toProgram && !x.mute) voice = Math.max(voice, lv * x.volume);
    });
    const duck = b.inputs.some((x) => x.talkover && !x.mute && x.level.l > 0.1) ? 10 ** (b.duckDb / 20) : 1;
    let p = Math.min(1, Math.max(music * duck, voice) * b.programVolume);
    if (p > 0 && t % 7000 < 120) p = 1; // an occasional clip on air
    b.programPeak = { l: p, r: p * 0.95 };
  }

  return {
    handlers,
    setting,
    tick,
    drop,
    /** A pad started: its name becomes the automatic now-playing title. */
    padStarted: (p: PadView) => {
      if (!p.sendProgram) return;
      autoTitle = p.name;
      setTitle();
    },
  };
}
