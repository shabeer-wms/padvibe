<script lang="ts">
  /** The PadVibe pixel-squares mark. `size` is the height in px; the width follows the 732:500 viewBox. */
  let { size = 20, title }: { size?: number; title?: string } = $props();
</script>

<span class="plate">
  <svg
    height={size}
    width={(size * 732) / 500}
    viewBox="0 0 732 500"
    aria-hidden={title ? undefined : 'true'}
    role={title ? 'img' : undefined}
    aria-label={title}
  >
    <rect x="0" y="0" width="183" height="167" fill="#29397a" />
    <rect x="183" y="0" width="183" height="167" fill="#3a9db5" />
    <rect x="366" y="0" width="183" height="167" fill="#f19237" />
    <rect x="549" y="0" width="183" height="167" fill="#de5b5b" />
    <rect x="92" y="167" width="183" height="167" fill="#245b9a" />
    <rect x="458" y="167" width="183" height="167" fill="#be2473" />
    <rect x="0" y="334" width="183" height="167" fill="#2574ab" />
    <rect x="183" y="334" width="183" height="167" fill="#3a9db5" />
    <rect x="366" y="334" width="183" height="167" fill="#82408a" />
  </svg>
</span>

<style>
  /* The dark-blue square is nearly invisible on the dark surface, so the mark sits on a raised plate. */
  .plate {
    display: inline-flex;
    flex: none;
    padding: 4px;
    border: 1px solid var(--line2);
    border-radius: var(--r-btn);
    background: var(--raised);
  }
  svg {
    display: block;
  }
</style>
