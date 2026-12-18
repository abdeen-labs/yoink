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
      <Icon name="close" />
    </button>
  {/if}
</span>

<style>
  .chip {
    display: inline-flex;
    align-items: center;
    height: var(--chip-h);
    max-width: 100%;
    padding: 0 var(--s-8);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-1);
    background: var(--bg-2);
    color: var(--fg-0);
    white-space: nowrap;
    flex: none;
  }

  .removable {
    padding-right: 0;
  }

  .subtle {
    color: var(--fg-1);
  }

  .text {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .remove {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: var(--target-min);
    height: calc(var(--chip-h) - 2 * var(--hairline));
    margin-left: var(--s-4);
    padding: 0;
    border: 0;
    border-radius: 0 var(--r-1) var(--r-1) 0;
    background: transparent;
    color: var(--fg-1);
    transition:
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .remove:hover:not(:disabled) {
    background: var(--bg-3);
    color: var(--fg-0);
  }

  .disabled,
  .remove:disabled {
    color: var(--fg-3);
  }
</style>
