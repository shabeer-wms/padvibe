<script lang="ts">
  import { placeMenu, type Box } from '../lib/placeMenu';
  import type { MenuItem } from './ContextMenu.svelte';
  import MenuPanel from './MenuPanel.svelte';
  import VolumeSlider from './VolumeSlider.svelte';

  /**
   * One menu level. The root sits at `anchor` (the pointer); a submenu sits beside its parent row
   * and has `onback`, which Left and Escape call to close just that level.
   */
  let {
    items,
    anchor,
    done,
    onback,
    autofocus = false,
  }: {
    items: MenuItem[];
    anchor: Box;
    done: (restoreFocus?: boolean) => void;
    onback?: () => void;
    autofocus?: boolean;
  } = $props();

  let el: HTMLDivElement;
  let open = $state<{ i: number; anchor: Box; focus: boolean } | null>(null);
  let drafts = $state<Record<number, number>>({});

  const hasChecks = $derived(items.some((it) => (it.kind ?? 'item') === 'item' && (it as { checked?: boolean }).checked !== undefined));

  /** Focus targets of this level only, in order (a submenu's rows are not children of this level's list). */
  const focusables = () =>
    [...el.children].flatMap((c) =>
      c.matches('button:not(:disabled)') ? [c as HTMLElement]
        : c.matches('.vol') ? [c.querySelector<HTMLElement>('[role=slider]')!] : [],
    );

  $effect(() => {
    const r = el.getBoundingClientRect();
    const p = placeMenu(anchor, { w: r.width, h: r.height }, { w: window.innerWidth, h: window.innerHeight });
    el.style.left = `${p.left}px`;
    el.style.top = `${p.top}px`;
    if (autofocus) focusables()[0]?.focus();
  });

  function openSub(i: number, focus: boolean) {
    if (open?.i === i && !focus) return;
    const b = (el.querySelector(`:scope > [data-i="${i}"]`) as HTMLElement).getBoundingClientRect();
    open = { i, anchor: { left: b.left, right: b.right, top: b.top, bottom: b.bottom }, focus };
  }
  function closeSub(refocus: boolean) {
    const i = open?.i;
    open = null;
    if (refocus && i !== undefined) el.querySelector<HTMLElement>(`:scope > [data-i="${i}"]`)?.focus();
  }

  function onkeydown(e: KeyboardEvent) {
    e.stopPropagation();
    const k = e.key;
    if (k === 'Escape' || (k === 'ArrowLeft' && onback)) {
      e.preventDefault();
      if (open) closeSub(true);
      else if (onback) onback();
      else done(true);
      return;
    }
    const active = document.activeElement as HTMLElement | null;
    if (k === 'ArrowRight') {
      const row = active && el.contains(active) ? items[Number(active.closest<HTMLElement>('[data-i]')?.dataset.i)] : undefined;
      if (row?.kind === 'submenu') {
        e.preventDefault();
        openSub(Number(active!.dataset.i), true);
      }
      return;
    }
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(k)) return;
    e.preventDefault();
    const f = focusables();
    const at = f.findIndex((n) => n === active);
    const next = k === 'Home' ? 0 : k === 'End' ? f.length - 1 : (at + (k === 'ArrowDown' ? 1 : -1) + f.length) % f.length;
    f[next]?.focus();
  }

  const leave = () => open && closeSub(false);
</script>

<div
  bind:this={el}
  class="menu"
  class:sub={!!onback}
  role="menu"
  tabindex="-1"
  {onkeydown}
  oncontextmenu={(e) => {
    e.preventDefault();
    e.stopPropagation();
  }}
>
  {#each items as item, i}
    {#if item.kind === 'separator'}
      <div class="sep" role="separator"></div>
    {:else if item.kind === 'slider'}
      <div class="vol" class:indent={hasChecks} data-i={i} role="none" onmouseenter={leave}>
        <span class="lbl" dir="auto">{item.label}</span>
        <VolumeSlider
          label={item.ariaLabel ?? item.label}
          value={item.value}
          onvolume={item.onchange}
          size="sm"
          menu
          bind:shown={drafts[i]}
        />
        <span class="val">{Math.round((drafts[i] ?? item.value) * 100)}%</span>
      </div>
    {:else if item.kind === 'submenu'}
      <button
        class="row"
        role="menuitem"
        aria-haspopup="menu"
        aria-expanded={open?.i === i}
        data-i={i}
        onmouseenter={() => openSub(i, false)}
        onclick={() => openSub(i, true)}
      >
        {#if hasChecks}<span class="mark"></span>{/if}
        <span class="lbl" dir="auto">{item.label}</span>
        <svg class="chev" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
      </button>
      {#if open?.i === i}
        <MenuPanel items={item.items} anchor={open.anchor} {done} autofocus={open.focus} onback={() => closeSub(true)} />
      {/if}
    {:else}
      <button
        class="row"
        class:danger={item.danger}
        role={item.checked === undefined ? 'menuitem' : item.radio ? 'menuitemradio' : 'menuitemcheckbox'}
        aria-checked={item.checked}
        aria-disabled={item.disabled ? 'true' : undefined}
        disabled={item.disabled}
        data-i={i}
        onmouseenter={leave}
        onclick={() => {
          done(true);
          item.onselect();
        }}
      >
        {#if hasChecks}
          <span class="mark">
            {#if item.checked}
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7.5" /></svg>
            {/if}
          </span>
        {/if}
        {#if item.swatch}<span class="swatch" style:background={item.swatch}></span>{/if}
        <span class="lbl" dir="auto">{item.label}</span>
        {#if item.hint}<span class="hint">{item.hint}</span>{/if}
      </button>
    {/if}
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    left: 0;
    top: 0;
    z-index: 100;
    min-width: 168px;
    /* never taller than the window: placeMenu then pins it at the top margin and the rows scroll */
    max-height: calc(100vh - 8px);
    overflow-y: auto;
    padding: 4px;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--line2);
    border-radius: var(--r-btn);
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.3);
  }
  .swatch {
    width: 12px;
    height: 12px;
    flex: none;
    border-radius: 3px;
  }
  .menu.sub {
    z-index: 101;
  }
  .row {
    min-height: 30px;
    padding: 0 10px;
    display: flex;
    align-items: center;
    gap: 8px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12.5px;
    text-align: start;
    cursor: pointer;
  }
  .row:hover:not(:disabled),
  .row:focus-visible,
  .row[aria-expanded='true'] {
    background: var(--raised);
    outline: none;
  }
  .row.danger {
    color: var(--red);
  }
  .row:disabled {
    color: var(--ter);
    cursor: default;
  }
  .lbl {
    flex: 1;
    min-width: 0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    line-height: 1.5;
  }
  .mark {
    width: 14px;
    flex: none;
    display: flex;
    color: var(--accent);
  }
  .hint,
  .val {
    font-family: var(--font-mono);
    font-size: 10.5px;
    color: var(--sec);
  }
  .hint {
    min-width: 18px;
    height: 18px;
    padding: 0 5px;
    border: 1px solid var(--line2);
    border-radius: 5px;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .chev {
    flex: none;
    color: var(--sec);
  }
  .sep {
    height: 1px;
    margin: 4px 6px;
    background: var(--line);
    flex: none;
  }

  .vol {
    min-height: 30px;
    padding: 0 10px 0 10px;
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 12.5px;
  }
  .vol.indent {
    padding-inline-start: 32px; /* the label lines up with the rows that have a check slot */
  }
  .vol .lbl {
    flex: none;
  }
  .vol .val {
    width: 34px;
    text-align: end;
    flex: none;
  }
</style>
