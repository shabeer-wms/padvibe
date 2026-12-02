<script lang="ts">
  import type { Snippet } from 'svelte';
  import { placePopover } from '../../lib/placeMenu';
  import './menu.css';

  /**
   * A popover under a top-bar button (like the macOS menu-bar menus). `done(true)` closes it and
   * puts focus back on the button; an outside press, scroll, resize or blur closes without.
   * Rows are any `[role^=menuitem]` button or slider in the content; Up/Down/Home/End move between
   * them and Left/Right inside a `.tm-seg` row.
   */
  let {
    anchor,
    label,
    onclose,
    children,
  }: {
    anchor: HTMLElement;
    label: string;
    onclose: () => void;
    children: Snippet<[(restoreFocus?: boolean) => void]>;
  } = $props();

  let el: HTMLDivElement;

  function done(restoreFocus = true) {
    if (restoreFocus) anchor.focus(); // before onclose: unmounting drops the anchor prop
    onclose();
  }

  const focusables = () =>
    [...el.querySelectorAll<HTMLElement>('[role^=menuitem]:not(:disabled), [role=slider]')];

  function place() {
    const r = el.getBoundingClientRect();
    const a = anchor.getBoundingClientRect();
    const p = placePopover(a, { w: r.width, h: r.height }, { w: window.innerWidth, h: window.innerHeight });
    el.style.left = `${p.left}px`;
    el.style.top = `${p.top}px`;
  }

  $effect(() => {
    // never past the bottom of the window (top-bar popovers open below their button): the rest
    // scrolls inside. Set once, before measuring, so the ResizeObserver below never loops on it.
    el.style.maxHeight = `${Math.max(120, window.innerHeight - anchor.getBoundingClientRect().bottom - 8)}px`;
    place();
    (el.querySelector<HTMLElement>('[aria-checked=true]') ?? focusables()[0])?.focus();
    // the content changes size when a device list refreshes
    const ro = new ResizeObserver(place);
    ro.observe(el);
    const outside = (e: PointerEvent) => {
      const t = e.target as Node;
      if (t instanceof Node && (el.contains(t) || anchor.contains(t))) return;
      onclose();
      // Like the context menu: the click that ends a primary press must not reach what is underneath
      // (a pad). Another popover button is the exception: it opens its own menu. Right-clicks,
      // Ctrl-click (macOS) and touch scrolls never click, so they must not arm it.
      if ((t as Element).closest?.('[aria-haspopup=menu]') || e.button !== 0 || e.ctrlKey || e.isPrimary === false) return;
      const armed = new AbortController();
      const opts = { capture: true, once: true, signal: armed.signal };
      window.addEventListener('click', (c) => c.stopPropagation(), opts);
      for (const n of ['pointerdown', 'pointercancel', 'contextmenu', 'keydown'])
        window.addEventListener(n, () => armed.abort(), opts);
    };
    const scroll = (e: Event) => {
      if (!(e.target instanceof Node && el.contains(e.target))) onclose();
    };
    window.addEventListener('pointerdown', outside, true);
    window.addEventListener('scroll', scroll, true);
    window.addEventListener('resize', onclose);
    window.addEventListener('blur', onclose);
    return () => {
      ro.disconnect();
      window.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('scroll', scroll, true);
      window.removeEventListener('resize', onclose);
      window.removeEventListener('blur', onclose);
    };
  });

  function onkeydown(e: KeyboardEvent) {
    e.stopPropagation();
    const k = e.key;
    if (k === 'Escape' || k === 'Tab') {
      e.preventDefault();
      done(true);
      return;
    }
    const active = document.activeElement as HTMLElement | null;
    const seg = active?.closest('.tm-seg');
    if (seg && (k === 'ArrowLeft' || k === 'ArrowRight')) {
      e.preventDefault();
      const b = [...seg.querySelectorAll<HTMLElement>('button')];
      b[(b.indexOf(active!) + (k === 'ArrowRight' ? 1 : -1) + b.length) % b.length].focus();
      return;
    }
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(k)) return;
    e.preventDefault();
    const f = focusables();
    const at = f.indexOf(active!);
    const next = k === 'Home' ? 0 : k === 'End' ? f.length - 1 : (at + (k === 'ArrowDown' ? 1 : -1) + f.length) % f.length;
    f[next]?.focus();
  }
</script>

<div bind:this={el} class="pop" role="menu" aria-label={label} tabindex="-1" {onkeydown}>
  {@render children(done)}
</div>

<style>
  .pop {
    position: fixed;
    left: 0;
    top: 0;
    z-index: 100;
    box-sizing: border-box;
    min-width: min(248px, calc(100vw - 8px));
    max-width: min(320px, calc(100vw - 8px));
    max-height: calc(100vh - 8px);
    overflow-x: hidden;
    overflow-y: auto;
    scrollbar-width: thin;
    scrollbar-color: var(--line2) transparent;
    padding: 4px;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--line2);
    border-radius: var(--r-btn);
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.3);
  }
  .pop > :global(*) {
    min-width: 0;
    box-sizing: border-box;
  }
  .pop::-webkit-scrollbar {
    width: 6px;
  }
  .pop::-webkit-scrollbar-thumb {
    border-radius: 3px;
    background: var(--line2);
  }
</style>
