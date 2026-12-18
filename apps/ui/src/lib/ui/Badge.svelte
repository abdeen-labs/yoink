<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A track's emblem (ui-spec 3, "Badge"): a rounded square with a tint of the track colour and
  the track's icon in that colour. Game `gamepad`, Comms `headset`, Mic `mic`; any further track
  shows its number. Decoration: the track's name is always written beside it.
-->
<script lang="ts">
  import type { IconName } from '../icons';
  import Icon from './Icon.svelte';

  interface Props {
    /** The track: one of the three roles, or the number of any further track. */
    track: 'game' | 'comms' | 'mic' | number;
    /** 18 px instead of 22. */
    small?: boolean;
  }

  let { track, small = false }: Props = $props();

  const ICONS: Record<'game' | 'comms' | 'mic', IconName> = { game: 'gamepad', comms: 'headset', mic: 'mic' };
  const icon = $derived(typeof track === 'number' ? undefined : ICONS[track]);
  const tone = $derived(typeof track === 'number' ? 'other' : track);
</script>

<span class="badge {tone}" class:small aria-hidden="true">
  {#if icon}
    <Icon name={icon} size={small ? 'var(--track-badge-icon-s)' : 'var(--track-badge-icon)'} />
  {:else}
    <span class="micro number">{track}</span>
  {/if}
</span>

<style>
  .badge {
    --c: var(--fg-1);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--track-badge);
    height: var(--track-badge);
    border-radius: var(--r-track-badge);
    background: color-mix(in srgb, var(--c) var(--tint), transparent);
    color: var(--c);
    flex: none;
  }

  .small {
    width: var(--track-badge-s);
    height: var(--track-badge-s);
    border-radius: var(--r-track-badge-s);
  }

  .game {
    --c: var(--track-game);
  }

  .comms {
    --c: var(--track-comms);
  }

  .mic {
    --c: var(--track-mic);
  }

  .number {
    font-variant-numeric: tabular-nums;
  }
</style>
