<script lang="ts">
  import { isComposing } from '../../lib/keyboard';
  import type { Snippet } from 'svelte';
  import { onMount } from 'svelte';
  import './dialog.css';

  interface Props {
    /** Accessible name of the dialog. */
    label: string;
    /** Maximum width in px; the dialog shrinks to fit narrow windows. */
    width?: number;
    onclose: () => void;
    children: Snippet;
  }
  let { label, width = 440, onclose, children }: Props = $props();

  let dlg: HTMLDivElement;
  let downOnScrim = false;

  const FOCUSABLE =
    'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), a[href], [tabindex]:not([tabindex="-1"])';
  const focusables = () => [...dlg.querySelectorAll<HTMLElement>(FOCUSABLE)];
  // A dialog beneath another one is wrapped in [inert] by the host and must not react.
  const isTop = () => !dlg.closest('[inert]');

  onMount(() => {
    const before = document.activeElement as HTMLElement | null;
    (dlg.querySelector<HTMLElement>('[data-autofocus]') ?? focusables()[0] ?? dlg).focus();
    // Focus that lands outside (a toast, a script) is pulled back in.
    const pullBack = (e: FocusEvent) => {
      if (isTop() && !dlg.contains(e.target as Node)) (focusables()[0] ?? dlg).focus();
    };
    document.addEventListener('focusin', pullBack);
    return () => {
      document.removeEventListener('focusin', pullBack);
      // After this teardown's flush: a dialog beneath is still [inert] until the host drops it,
      // and an inert element cannot take focus. Leave focus alone if something else already has it.
      queueMicrotask(() => {
        const a = document.activeElement;
        if ((!a || a === document.body) && before?.isConnected) before.focus();
      });
    };
  });

  // On the window, not the dialog: focus can sit on <body> after the focused button is replaced.
  function onkeydown(e: KeyboardEvent) {
    if (!isTop() || e.defaultPrevented) return;
    if (e.key === 'Escape') {
      if (isComposing(e)) return;
      e.preventDefault();
      onclose();
    } else if (e.key === 'Tab') {
      const els = focusables();
      const first = els[0];
      const last = els.at(-1);
      if (!first || !last) return e.preventDefault();
      const active = document.activeElement;
      if (!dlg.contains(active) || active === dlg) {
        e.preventDefault();
        (e.shiftKey ? last : first).focus();
      } else if (e.shiftKey && active === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && active === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }
</script>

<svelte:window {onkeydown} />

<div
  class="d-scrim"
  role="presentation"
  onpointerdown={(e) => (downOnScrim = e.target === e.currentTarget)}
  onclick={(e) => {
    // A text selection dragged out of the dialog also "clicks" the scrim; only a real press counts.
    if (downOnScrim && e.target === e.currentTarget) onclose();
    downOnScrim = false;
  }}
>
  <div
    bind:this={dlg}
    class="d-dialog"
    role="dialog"
    aria-modal="true"
    aria-label={label}
    tabindex="-1"
    style:--w="{width}px"
  >
    {@render children()}
  </div>
</div>

<style>
  .d-scrim {
    position: fixed;
    inset: 0;
    z-index: 150;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 16px;
    box-sizing: border-box;
    background: color-mix(in srgb, var(--bg) 70%, transparent);
  }
  .d-dialog {
    width: min(var(--w), 100%);
    max-height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--line2);
    border-radius: var(--r-dialog);
    background: var(--surface);
    box-shadow: var(--shadow-dialog);
    font-size: 13px;
  }
  .d-dialog:focus {
    outline: none;
  }
</style>
