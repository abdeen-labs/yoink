<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import { icons, type IconDef, type IconName } from '../icons';

  interface Props {
    name: IconName;
    /** Accessible name. Without one the icon is decorative (hidden from assistive tech). */
    label?: string;
    /** Rendered size, a CSS length from the tokens (default `var(--icon)`, 16 px). */
    size?: string | undefined;
  }

  let { name, label, size }: Props = $props();
  const def: IconDef = $derived(icons[name]);
</script>

<svg
  class="icon"
  viewBox="0 0 16 16"
  role={label ? 'img' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : 'true'}
  focusable="false"
  style:--icon-size={size}
>
  {#each def.paths as d (d)}
    <path {d} fill={def.filled ? 'currentColor' : 'none'} />
  {/each}
</svg>

<style>
  .icon {
    width: var(--icon-size, var(--icon));
    height: var(--icon-size, var(--icon));
    flex: none;
    stroke: currentColor;
    stroke-width: var(--icon-stroke);
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
