<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import { icons, type IconDef, type IconName } from '../icons';

  interface Props {
    name: IconName;
    /** Accessible name. Without one the icon is decorative (hidden from assistive tech). */
    label?: string;
  }

  let { name, label }: Props = $props();
  const def: IconDef = $derived(icons[name]);
</script>

<svg
  class="icon"
  viewBox="0 0 16 16"
  role={label ? 'img' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : 'true'}
  focusable="false"
>
  {#each def.paths as d (d)}
    <path {d} fill={def.filled ? 'currentColor' : 'none'} />
  {/each}
</svg>

<style>
  .icon {
    width: var(--icon);
    height: var(--icon);
    flex: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
