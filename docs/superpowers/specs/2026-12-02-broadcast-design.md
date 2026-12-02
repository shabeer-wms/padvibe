# Broadcast, live inputs and deck player (design)

Date: 2026-12-02. Extends `2026-12-01-rust-rewrite-design.md` and `2026-12-02-pad-features-design.md`.

## Intent

The station runs Windows with Mixxx (decks and Icecast-style broadcast to LibreTime/AirTime) and vMix (paid, used only as an audio router). PadVibe should replace both: it mixes pads, decks and live inputs into one **Program** mix and streams it straight to the station server. Nothing outside PadVibe is needed in the chain (no Mixxx, no virtual cable, no vMix). Dante keeps working as the monitor/per-pad output path.

Goals:
- A **Program bus** inside the existing audio engine; every source has its own fader and an on/off send to it.
- **Live inputs**: choose an input device and channel pair (mic, Dante receive channels, mixer feed) and send it to Program, with fader, mute, monitor toggle and talkover ducking.
- **Streaming** from the Program bus: MP3 and Ogg Opus, Icecast source protocol, built-in presets for LibreTime (harbor main / show inputs) and plain Icecast, reconnect with backoff, now-playing titles.
- A **Broadcast window** and a **Deck player window** (second webview windows, like the timer), plus a status chip in the main top bar.
- **Decks**: playlist player with crossfade, cue/headphone output, auto-next. Replaces Mixxx's music side.

Non-goals: pitch/key/tempo change, beatmatching, effects, recording to file, several simultaneous stream connections (several saved profiles, one live at a time), AAC, ASIO.

Anti-goals (failures even if it "works"): audio callback blocking on network or disk; an unexpected cut-to-air (going live is always an explicit click); stream password in logs or in the plain database; a dropped connection that stays dropped.

## Approach (chosen)

Program bus inside the existing engine: one engine, one clock, no extra process. Rejected: tapping master only (cannot choose live inputs or send different mixes to air and monitor); a Liquidsoap/ffmpeg sidecar (brings back the two-process problems the rewrite removes). Dependency order (not phases): Program bus, then input capture, then encoder/streamer, then decks, then windows; the windows can be built against the demo backend in parallel.

## Audio engine

- **Program bus**: a second summed stereo bus next to the existing master bus, with its own gain smoothing, soft limiter (`tanh`, as master) and L/R peak meters. The main output (speakers/Dante) is unchanged and carries the monitor mix.
- **Sends**: each voice gets `to_program: bool` and `program_gain` (fader position, p^3 taper as everywhere). Pads: `sendProgram` per pad (default on), `programVolume` (default 1.0). Decks and inputs have the same. A voice can feed the monitor, Program, or both.
- **Program tap**: the callback writes the finished Program bus into an `rtrb` ring (f32 interleaved, fixed capacity ~2 s). Encoder thread reads it. Ring full: drop oldest and count an overrun; never block.
- **Live inputs** (new): one cpal input stream per input device; each configured input is a channel pair with fader, mute, `toProgram`, `monitor`, `talkover` flag. Input callback writes to a ring; the output callback reads. Input and output clocks differ, so the reader tracks fill level and corrects drift with a slow linear resampler (±0.1%), plus a fixed target latency (default 40 ms). Device loss emits an event and the input shows "No signal"; reconnect on refresh.
- **Talkover**: when any input with `talkover` is above a threshold (-40 dBFS, 50 ms attack, 600 ms release), deck and pad Program sends are reduced by `duckDb` (default -12 dB, setting 0 to -30). Applied as a smoothed gain on the music part of the Program bus only.
- Existing guarantees stay: callback allocates, locks, logs and drops nothing; new tests extend the no-allocation test with a program send and an input.

## Streaming

- **Encoder thread** (not the callback): reads the Program ring, resamples to the stream rate if needed, encodes.
  - MP3 via LAME (`mp3lame-encoder`), CBR 64–320 kbps, 44.1/48 kHz, stereo or mono.
  - Ogg Opus via libopus + `ogg`, 32–256 kbps.
- **Protocol**: Icecast 2 source over HTTP: `PUT <mount>` with Basic auth (user default `source`), `Content-Type` `audio/mpeg` or `application/ogg`, `ice-name`, `ice-description`, `ice-genre`, `ice-public`, `Expect: 100-continue`; fall back to legacy `SOURCE` request for older servers. Optional TLS (rustls).
- **Presets**: "LibreTime main (port 8001, /main)", "LibreTime show (port 8002, /show, DJ login)", "Icecast (port 8000)". The user will test against their LibreTime server; the exact harbor login and mount behaviour are verified then and the preset values corrected.
- **Metadata**: now-playing title (last started pad or deck track, or manual text) pushed to `/admin/metadata?mode=updinfo&mount=...&song=...` with the source credentials; titles are UTF-8 and URL-encoded (Malayalam/Hindi/Arabic safe).
- **State machine**: `Idle -> Connecting -> Live -> Reconnecting -> Idle`. Going live is only by explicit click (or an opt-in "auto-connect on launch" setting, default off). Reconnect with backoff 1, 2, 4, 8, 16, 30 s (cap), reset after 30 s of stable streaming; the Program ring keeps filling meanwhile, with the oldest audio dropped (never sends stale audio after a long outage: on reconnect the ring is flushed).
- **Listeners**: poll the server's `status-json.xsl` every 10 s when available (Icecast); show the count. Failure is silent.
- **Secrets**: stream passwords go to the OS keychain (`keyring`); the database holds a reference id only. Logs never contain the password (the URL is logged without credentials).

## Decks

- Two decks by default (setting 1–4). Each deck: load from file, library or a playlist; play/pause, cue point, seek bar, volume fader, meter, `toProgram`, `toCue`.
- **Cue/headphone output**: a cue output device and channels (setting); any deck/input/pad can send to cue. Uses the engine's existing per-voice device routing.
- **Playlist**: ordered list per deck bank; "auto-next" starts the next track when the current one ends or `fadeOutMs` before the end (equal-power crossfade, reuses the pad fade code); drag to reorder, drop files to add; persisted.
- Decks reuse the pad voice path (cached/streamed sources, trim region, fades), so no second playback engine.

## Windows and UI

- **Broadcast window** (`index.html?window=broadcast`): stream profiles (add/edit/delete, preset picker, Test connection), Go live / Stop, status text, bitrate, elapsed time, listeners, Program L/R meter and fader, input strips (device + channel picker, fader, mute, monitor, talkover), now-playing title with manual override, duck settings.
- **Deck window** (`?window=decks`): decks side by side with crossfader, playlists, cue controls.
- **Main window**: top-bar chip (offline/live/reconnecting + listeners), opens the Broadcast window; per-tile "To air" toggle in the right-click menu and Pad settings; View menu items for both windows.
- State arrives through the same snapshot/events as everything else (`broadcast` and `decks` sections in the snapshot, camelCase, golden-key test extended); commands are thin wrappers like the other controller commands.

## Data model (database v2 additions, v2 unreleased)

`stream_profiles(id, name, kind, host, port, mount, user, secret_ref, tls, format, bitrate, sample_rate, channels, name_tag, description, genre, public)`, `inputs(id, device_name, channels, name, volume, mute, to_program, monitor, talkover)`, `decks`/`playlists`/`playlist_items(id, playlist_id, position, path, title)`. `pads` gains `send_program INTEGER NOT NULL DEFAULT 1`, `program_volume REAL NOT NULL DEFAULT 1`. Settings: `programVolume`, `duckDb`, `cueDevice`, `cueChannels`, `autoConnect`, `deckCount`.

## Commands (Tauri, added to the existing set)

`list_input_devices`, `set_input`/`remove_input`, `set_input_volume{id,v}`, `set_program_volume`, `set_pad_program{i,on,volume}`, `stream_profile_save/delete/test`, `stream_go_live{id}`, `stream_stop`, `stream_set_title{text}`, `deck_load{deck,path}`, `deck_play/pause/cue/seek/volume`, `playlist_*`, `set_setting` keys above. Events: `broadcast` (state, meters at <=30 Hz), `deckState`.

## Testing

- Fake Icecast server in the tests (tokio TCP): checks PUT request and headers, Basic auth, wrong-password failure, metadata request, mid-stream disconnect and reconnect with backoff (injected clock), and that the received MP3 decodes with symphonia and its length matches the input.
- Engine tests: Program gain/limiter/meter maths, send flags, talkover ducking timing, input drift correction with synthetic clocks at +/-100 ppm, no-alloc callback test extended, ring overrun counted not blocking.
- Controller tests: state machine transitions, auto-next/crossfade, send flags persisted, secret never in the snapshot.
- UI: vitest and Playwright against the demo backend (fake stream that goes live, drops and reconnects).
- Manual (user): LibreTime harbor login/mount, a real Dante input, Windows WASAPI input.

## Left to the builder

Exact LAME/Opus crate versions; resampler choice; ring sizes; keychain fallback when the OS has none (then prompt each launch instead of storing); layout polish.

## Decisions after builder check (owner approved the approach; these are the coordinator's calls)

- **Clocks**: the Program bus is rendered inside the **main output device's** callback (the engine's primary device); Program rate = that device's rate. Voices playing on another device (e.g. Dante) and live inputs reach Program through a shared **cross-device ring with drift correction** (one component, reused). Drift correction range starts at ±1% and settles; target buffer 40 ms.
- **Encoder pacing**: the encoder resamples (`rubato`) from the Program rate to the stream rate and is paced by ring fill, not wall clock.
- **Protocol order**: LibreTime/harbor presets try legacy `SOURCE` first (no `Expect: 100-continue`), fall back to `PUT`; plain Icecast uses `PUT` first. Verified against the owner's LibreTime server during testing.
- **Metadata**: Icecast preset uses `/admin/metadata?mode=updinfo` (MP3). Harbor presets and Ogg Opus: title set at connect time only, mid-stream title best effort, verified in testing. No chained Ogg logical streams in v1 of this feature.
- **Inputs**: one mono channel or one stereo pair per input; the device channel list is scrollable (64+ channels).
- **Cue**: not a bus. Cue = a voice routed to the cue device/channels. **Monitor** on an input = main output.
- **Windows**: WASAPI shared mode, multi-channel config for Dante; microphone permission prompt expected.

## Shared contract (snapshot types, camelCase; UI and controller must match)

```
broadcast: { state: 'idle'|'connecting'|'live'|'reconnecting', profileId: number|null, error: string|null,
  elapsedS: number, listeners: number|null, title: string, programVolume: number, duckDb: number,
  programPeak: {l:number,r:number}, profiles: StreamProfileView[], inputs: InputView[],
  cueDevice: string|null, cueChannels: [number,number]|null, autoConnect: boolean }
StreamProfileView { id:number, name:string, kind:'libretimeMain'|'libretimeShow'|'icecast', host:string, port:number,
  mount:string, user:string, hasPassword:boolean, tls:boolean, format:'mp3'|'opus', bitrate:number, sampleRate:number,
  channels:1|2, nameTag:string, description:string, genre:string, public:boolean }
InputView { id:number, deviceName:string, channels:[number, number|null], name:string, volume:number, mute:boolean,
  toProgram:boolean, monitor:boolean, talkover:boolean, level:{l:number,r:number}, status:'ok'|'noSignal' }
decks: { count:number, crossfader:number, decks: DeckView[], playlists: PlaylistView[] }
DeckView { index:number, path:string|null, title:string, positionS:number, durationS:number, playing:boolean,
  volume:number, toProgram:boolean, toCue:boolean, cueS:number|null, level:{l:number,r:number}, playlistId:number|null }
PlaylistView { id:number, name:string, items:{id:number,path:string,title:string}[] }
PadView gains: sendProgram:boolean, programVolume:number
```
Commands are named in the Commands section; windows are `?window=broadcast` and `?window=decks`.
