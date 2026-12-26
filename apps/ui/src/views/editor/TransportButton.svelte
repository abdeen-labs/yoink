<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- A round icon button of the transport capsule (ui-spec 6.1): 32 px, --fg-1, hover --bg-3 and
     --fg-0 (the shared ghost Button hovers in --bg-2, the capsule's own color). `play` is the
     36 px accent circle with the accent lip; a toggle (loop) is --accent-soft with an --accent
     icon when on. -->
<script lang="ts">
  import type { IconName } from '../../lib/icons';
  import Icon from '../../lib/ui/Icon.svelte';
  import { tooltip } from '../../lib/ui/tooltip-action.svelte';

  interface Props {
    icon: IconName;
    /** Accessible name and tooltip. */
    label: string;
    shortcut?: string | undefined;
    /** The 36 px accent play/pause button. */
    play?: boolean;
    /** Toggle buttons: the on state (`aria-pressed`). */
    pressed?: boolean | undefined;
    disabled?: boolean;
    onclick: () => void;
  }

  let { icon, label, shortcut, play = false, pressed, disabled = false, onclick }: Props = $props();
</script>

<button
  type="button"
  class={['tbtn', { play }]}
  aria-label={label}
  aria-pressed={pressed}
  {@attach tooltip(() => ({ text: label, shortcut }))}
  {disabled}
  {onclick}
>
  <Icon name={icon} size="var(--icon-l)" />
</button>

<style>
  .tbtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--ed-transport-btn);
    height: var(--ed-transport-btn);
    padding: 0;
    border: 0;
    border-radius: var(--r-pill);
    background: transparent;
    color: var(--fg-1);
    flex: none;
    transition:
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease),
      box-shadow var(--t-fast) var(--ease),
      transform var(--t-fast) var(--ease-spring);
  }

  .tbtn:hover:enabled {
    background: var(--bg-3);
    color: var(--fg-0);
  }

  .tbtn:active:enabled {
    background: var(--bg-4);
  }

  .tbtn[aria-pressed='true'] {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .tbtn:disabled {
    color: var(--fg-3);
  }

  /* Play/pause: a 36 px --accent circle, --accent-ink icon, the accent lip; pressed: no lip,
     1 px down. */
  .play {
    width: var(--ed-play);
    height: var(--ed-play);
    background: var(--accent);
    box-shadow: var(--lip-accent);
    color: var(--accent-ink);
  }

  .play:hover:enabled {
    background: var(--accent-hover);
    color: var(--accent-ink);
  }

  .play:active:enabled {
    background: var(--accent-press);
    box-shadow: none;
    transform: translateY(var(--press-y));
  }

  /* Accent never marks a control that cannot be used. */
  .play:disabled {
    background: var(--bg-3);
    box-shadow: none;
    color: var(--fg-3);
  }
</style>
