import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { pad } from '../test/fixtures';
import { broadcastDemo, initialBroadcast, initialDecks } from './demoBroadcast';

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

function demo() {
  const b = initialBroadcast();
  const k = initialDecks();
  const push = vi.fn();
  return { b, k, push, ...broadcastDemo(b, k, push) };
}

describe('demo stream', () => {
  it('goes_live_after_connecting_drops_reconnects_and_stops', () => {
    const d = demo();
    d.handlers.stream_go_live({ id: 1 });
    expect(d.b).toMatchObject({ state: 'connecting', profileId: 1 });
    vi.advanceTimersByTime(1200);
    expect(d.b).toMatchObject({ state: 'live', listeners: 3, error: null });
    d.tick(5, 0, []);
    expect(d.b.elapsedS).toBe(5);

    d.drop();
    expect(d.b.state).toBe('reconnecting');
    expect(d.b.error).toContain('Connection lost');
    vi.advanceTimersByTime(1500);
    expect(d.b).toMatchObject({ state: 'live', error: null });

    d.handlers.stream_stop({});
    expect(d.b).toMatchObject({ state: 'idle', profileId: null, listeners: null });
    vi.advanceTimersByTime(5000);
    expect(d.b.state).toBe('idle'); // a pending reconnect never brings it back
  });

  it('hangs_up_by_itself_after_a_minute_live', () => {
    const d = demo();
    d.handlers.stream_go_live({ id: 1 });
    vi.advanceTimersByTime(1200);
    for (let s = 0; s < 61; s++) d.tick(1, s * 1000, []);
    expect(d.b.state).toBe('reconnecting');
  });

  it('reports_stream_health_and_logs_connect_overrun_drop_and_reconnect', () => {
    const d = demo();
    d.handlers.stream_go_live({ id: 1 });
    vi.advanceTimersByTime(1200);
    expect(d.b.connectedAtMs).toBe(Date.now());
    for (let s = 1; s <= 26; s++) d.tick(1, s * 1000, []);
    expect(d.b.kbps).toBeGreaterThan(110);
    expect(d.b.kbps).toBeLessThan(146);
    expect(d.b.bytesSent).toBeGreaterThan(26 * 110 * 125);
    expect(d.b.overruns).toBe(1);
    d.drop();
    expect(d.b).toMatchObject({ reconnects: 1, connectedAtMs: null });
    vi.advanceTimersByTime(1500);
    expect(d.b.log!.map((e) => e.level + ' ' + e.msg)).toEqual(
      expect.arrayContaining([
        'info Connecting to radio.example.org:8001/main (MP3 128 kbps)',
        'info Connected: Icecast 2.4.4 accepted the source',
        'warn Send buffer overrun: 120 ms of audio dropped',
        'error Connection lost: the server closed the connection',
        'warn Reconnecting in 1.5 s (attempt 1)',
        'info Reconnected after 1.5 s',
      ]),
    );
    d.handlers.broadcast_log_clear({});
    expect(d.b.log).toEqual([]);
  });

  it('meters_clip_now_and_then', () => {
    const d = demo();
    d.tick(0.03, 22_050, []); // 22 s: inside the mic's 100 ms clip (every 11 s)
    expect(d.b.inputs[0].level.l).toBe(1);
    d.tick(0.03, 21_050, []); // 21 s: Program's (every 7 s)
    expect(d.b.programPeak.l).toBe(1);
  });

  it('refuses_to_go_live_twice_or_without_a_password', () => {
    const d = demo();
    expect(() => d.handlers.stream_go_live({ id: 2 })).toThrow('no password');
    d.handlers.stream_go_live({ id: 1 });
    expect(() => d.handlers.stream_go_live({ id: 1 })).toThrow('Already on air');
    expect(() => d.handlers.stream_profile_delete({ id: 1 })).toThrow('Stop the stream');
  });

  it('save_keeps_a_stored_password_and_test_fails_without_one', async () => {
    const d = demo();
    const { hasPassword: _, ...p } = d.b.profiles[0];
    expect(d.handlers.stream_profile_save({ profile: { ...p, name: 'Renamed' }, password: null })).toBe(1);
    expect(d.b.profiles[0]).toMatchObject({ name: 'Renamed', hasPassword: true });
    const id = d.handlers.stream_profile_save({ profile: { ...p, id: null, name: 'New' }, password: null });
    expect(d.b.profiles.find((x) => x.id === id)!.hasPassword).toBe(false);
    expect(() => d.handlers.stream_profile_save({ profile: { ...p, mount: 'main' }, password: null })).toThrow('mount');

    const fail = d.handlers.stream_profile_test({ profile: { ...p, id }, password: null }) as Promise<string>;
    const ok = d.handlers.stream_profile_test({ profile: p, password: null }) as Promise<string>;
    const caught = fail.catch((e) => e.message);
    vi.advanceTimersByTime(500);
    expect(await caught).toContain('401');
    expect(await ok).toContain('radio.example.org:8001/main');
  });

  it('now_playing_follows_pads_and_decks_unless_set_by_hand', () => {
    const d = demo();
    d.padStarted(pad({ name: 'Applause' }));
    expect(d.b.title).toBe('Applause');
    d.padStarted(pad({ name: 'Off air pad', sendProgram: false }));
    expect(d.b.title).toBe('Applause');
    d.handlers.stream_set_title({ text: ' Morning show ' });
    d.handlers.deck_play({ deck: 0 });
    expect(d.b.title).toBe('Morning show');
    d.handlers.stream_set_title({ text: '' });
    expect(d.b.title).toBe('Sunrise Theme');
  });

  it('inputs_have_moving_meters_and_no_signal_stays_silent', () => {
    const d = demo();
    d.tick(0.03, 1000, []);
    expect(d.b.inputs[0].level.l).toBeGreaterThan(0);
    expect(d.b.inputs[1].level).toEqual({ l: 0, r: 0 });
    expect(d.b.programPeak.l).toBeGreaterThan(0);
    expect(() => d.handlers.set_input({ input: { ...d.b.inputs[0], channels: [18, null] } })).toThrow('not on the device');
  });
});

describe('demo decks', () => {
  it('a_playing_deck_advances_and_auto_next_loads_the_next_item_before_the_end', () => {
    const d = demo();
    const deck = d.k.decks[0];
    d.handlers.deck_play({ deck: 0 });
    d.tick(2, 0, []);
    expect(deck.positionS).toBe(2);
    expect(deck.level.l).toBeGreaterThan(0);
    d.tick(deck.durationS - 2 - 3.1, 0, []); // 0.1 s before the 3 s fade window
    expect(deck.title).toBe('Sunrise Theme');
    d.tick(0.2, 0, []);
    expect(deck).toMatchObject({ title: 'Coffee Run', playing: true, positionS: 0 });
  });

  it('without_auto_next_a_deck_stops_at_the_end', () => {
    const d = demo();
    d.setting('deckAutoNext', 'false');
    d.handlers.deck_play({ deck: 1 });
    d.tick(d.k.decks[1].durationS + 1, 0, []);
    expect(d.k.decks[1]).toMatchObject({ title: 'Night Drive', playing: false });
  });

  it('cue_sets_the_point_when_paused_and_returns_to_it_when_playing', () => {
    const d = demo();
    d.handlers.deck_seek({ deck: 0, seconds: 12 });
    d.handlers.deck_cue({ deck: 0 });
    expect(d.k.decks[0].cueS).toBe(12);
    d.handlers.deck_play({ deck: 0 });
    d.tick(5, 0, []);
    d.handlers.deck_cue({ deck: 0 });
    expect(d.k.decks[0]).toMatchObject({ playing: false, positionS: 12 });
    d.handlers.deck_play({ deck: 0 });
    expect(() => d.handlers.deck_load({ deck: 0, path: '/x.mp3' })).toThrow('is playing');
  });

  it('playlists_add_move_and_remove', () => {
    const d = demo();
    const id = d.handlers.playlist_create({ name: 'Drive' }) as number;
    d.handlers.playlist_add({ id, paths: ['/a/One.mp3', '/a/Two.mp3', '/a/Three.mp3'] });
    const titles = () => d.k.playlists.find((p) => p.id === id)!.items.map((x) => x.title);
    expect(titles()).toEqual(['One', 'Two', 'Three']);
    d.handlers.playlist_move({ id, from: 0, to: 2 });
    expect(titles()).toEqual(['Two', 'Three', 'One']);
    const two = d.k.playlists.find((p) => p.id === id)!.items[0].id;
    d.handlers.playlist_remove({ id, itemId: two });
    expect(titles()).toEqual(['Three', 'One']);
  });

  it('settings_for_duck_auto_connect_and_fade_are_clamped', () => {
    const d = demo();
    expect(d.setting('duckDb', '-50')).toBe(true);
    expect(d.b.duckDb).toBe(-30);
    d.setting('autoConnect', 'true');
    expect(d.b.autoConnect).toBe(true);
    d.setting('deckFadeMs', '20000');
    expect(d.k.fadeMs).toBe(10000);
    expect(d.setting('themeMode', 'dark')).toBe(false);
  });
});
