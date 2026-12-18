<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import Icon from './Icon.svelte';

  interface Props {
    label: string;
    /** Shows the `close` button when set. */
    onremove?: (() => void) | undefined;
    /** Accessible name of the close button (default `Remove <label>`). */
    removeLabel?: string | undefined;
    disabled?: boolean;
    /** Secondary text colour (--fg-1), for a tag such as the export presets' "Discord". */
    subtle?: boolean;
  }

  let { label, onremove, removeLabel, disabled = false, subtle = false }: Props = $props();
</script>

<span class="chip small" class:removable={onremove !== undefined} class:subtle class:disabled>
  <span class="text">{label}</span>
  {#if onremove}
    <button type="button" class="remove" aria-label={removeLabel ?? `Remove ${label}`} {disabled} onclick={onremove}>
      <Icon name="close" size="var(--chip-remove-icon)" />
    </button>
  {/if}
</span>

<style>
  .chip {
    --rond: var(--rond-round);
    display: inline-flex;
    align-items: center;
    height: var(--chip-h);
    max-width: 100%;
    padding: 0 var(--chip-pad);
    border-radius: var(--r-pill);
    background: var(--bg-2);
    color: var(--fg-0);
    font-weight: var(--fw-semibold);
    white-space: nowrap;
    flex: none;
  }

  /* The close button sits 4 px from the chip's end, as far in as it is from top and bottom. */
  .removable {
    padding-right: calc((var(--chip-h) - var(--chip-remove)) / 2);
  }

  .subtle {
    color: var(--fg-1);
  }

  .text {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .remove {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--chip-remove);
    height: var(--chip-remove);
    margin-left: var(--s-4);
    padding: 0;
    border: 0;
    border-radius: var(--r-pill);
    background: transparent;
    color: var(--fg-1);
    flex: none;
    transition:
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  /* A 24 px pointer target around the 18 px circle. */
  .remove::after {
    content: '';
    position: absolute;
    inset: calc((var(--chip-remove) - var(--target-min)) / 2);
  }

  .remove:hover:not(:disabled) {
    background: var(--bg-4);
    color: var(--fg-0);
  }

  .disabled,
  .remove:disabled {
    color: var(--fg-3);
  }
</style>
