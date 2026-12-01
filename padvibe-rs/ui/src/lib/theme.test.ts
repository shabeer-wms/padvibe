import { describe, expect, it } from 'vitest';
// vitest stubs CSS imports to empty strings and the project has no @types/node, so read the files directly.
const { readFileSync } = (await import('node:fs' as string)) as { readFileSync(path: string, enc: string): string };
const css = readFileSync('src/lib/theme.css', 'utf8');
const timerSrc = readFileSync('src/timer/TimerWindow.svelte', 'utf8');

/** Body of the first rule whose selector line starts with `sel`. */
function block(sel: string): string {
  const at = css.indexOf(sel);
  if (at < 0) throw new Error(`no rule ${sel} in ${JSON.stringify(css.slice(0, 120))}`);
  const open = css.indexOf('{', at);
  return css.slice(open + 1, css.indexOf('}', open));
}
const token = (b: string, name: string) => b.match(new RegExp(`${name}:\\s*(#[0-9a-fA-F]{6})`))?.[1];

const lum = (hex: string) => {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
const contrast = (a: string, b: string) => {
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

describe('timer urgency tokens', () => {
  const dark = block(":root,\n:root[data-theme='dark']");
  const light = block(":root[data-theme='light']");
  const media = block(':root:not([data-theme])');

  it('exist_in_the_dark_light_and_system_light_blocks', () => {
    for (const b of [dark, light, media]) {
      expect(token(b, '--timer-warn')).toBeDefined();
      expect(token(b, '--timer-crit')).toBeDefined();
    }
    expect(token(dark, '--timer-warn')).toBe('#f2a33b');
    expect(token(dark, '--timer-crit')).toBe('#ff6b70');
  });

  it('light_values_match_between_forced_light_and_system_light', () => {
    expect(token(media, '--timer-warn')).toBeDefined();
    expect(token(media, '--timer-warn')).toBe(token(light, '--timer-warn'));
    expect(token(media, '--timer-crit')).toBe(token(light, '--timer-crit'));
  });

  it('the_timer_window_uses_the_tokens_and_no_hard_coded_hex', () => {
    const src = timerSrc;
    expect(src).not.toMatch(/#[0-9a-fA-F]{3,8}\b/);
    expect(src).toContain('var(--timer-warn)');
    expect(src).toContain('var(--timer-crit)');
  });

  it('light_values_have_at_least_4_5_to_1_on_the_light_surfaces', () => {
    for (const name of ['--timer-warn', '--timer-crit']) {
      for (const surface of ['#ffffff', '#eef0f3']) {
        expect(contrast(token(light, name)!, surface), `${name} on ${surface}`).toBeGreaterThanOrEqual(4.5);
      }
    }
  });
});
