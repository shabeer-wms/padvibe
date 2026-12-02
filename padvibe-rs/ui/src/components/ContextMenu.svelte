<script lang="ts" module>
  /** A plain row, a toggle (`checked` set), a radio entry (`checked` + `radio`) or a row with a key hint. */
  export interface ItemRow {
    kind?: 'item';
    label: string;
    onselect: () => void;
    danger?: boolean;
    disabled?: boolean;
    checked?: boolean;
    radio?: boolean;
    /** Right-aligned mono text, e.g. a shortcut key. */
    hint?: string;
    /** A colour square before the label (the pad Colour submenu). */
    swatch?: string;
  }
  /** A volume slider: `value` is a fader position 0..1, `onchange` fires at most once a frame and once at the end; the menu stays open. */
  export interface SliderRow {
    kind: 'slider';
    label: string;
    /** For screen readers, e.g. `Applause volume`; defaults to `label`. */
    ariaLabel?: string;
    value: number;
    onchange: (v: number) => void;
  }
  export interface SubmenuRow {
    kind: 'submenu';
    label: string;
    items: MenuItem[];
  }
  export type MenuItem = ItemRow | SliderRow | SubmenuRow | { kind: 'separator' };
</script>

<script lang="ts">
  import MenuPanel from './MenuPanel.svelte';

  /**
   * `returnTo` is where focus goes when the menu closes from the keyboard or after an action;
   * by default the element that had focus when it opened.
   */
  let {
    x,
    y,
    items,
    onclose,
    returnTo,
  }: {
    x: number;
    y: number;
    items: MenuItem[];
    onclose: () => void;
    returnTo?: () => HTMLElement | null | undefined;
  } = $props();

  let host: HTMLDivElement;
  const opener = document.activeElement as HTMLElement | null;

  function done(restoreFocus = true) {
    onclose();
    if (restoreFocus) (returnTo?.() ?? opener)?.focus?.();
  }

  $effect(() => {
    const outside = (e: PointerEvent) => {
      if (host.contains(e.target as Node)) return;
      onclose();
      // A primary press is followed by a click that must not reach whatever is underneath
      // (e.g. play a pad). Right-click, Ctrl-click (macOS) and touch scrolls never click, so
      // those must not arm it, and anything else that happens first disarms it.
      if (e.button !== 0 || e.ctrlKey || e.isPrimary === false) return;
      const armed = new AbortController();
      const opts = { capture: true, once: true, signal: armed.signal };
      window.addEventListener('click', (c) => c.stopPropagation(), opts);
      for (const t of ['pointerdown', 'pointercancel', 'contextmenu'])
        window.addEventListener(t, () => armed.abort(), opts);
    };
    window.addEventListener('pointerdown', outside, true);
    window.addEventListener('blur', onclose);
    window.addEventListener('resize', onclose);
    return () => {
      window.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('blur', onclose);
      window.removeEventListener('resize', onclose);
    };
  });
</script>

<div bind:this={host} class="host">
  <MenuPanel {items} anchor={{ left: x, right: x, top: y, bottom: y }} {done} autofocus />
</div>

<style>
  .host {
    display: contents;
  }
</style>
