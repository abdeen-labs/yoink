<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon from './Icon.svelte';

  interface Props {
    checked?: boolean;
    disabled?: boolean;
    /** Visible label (body type). Without one, pass `label` for the accessible name. */
    children?: Snippet;
    label?: string | undefined;
    onchange?: (checked: boolean) => void;
    /** Gallery only: forced visual state. */
    'data-state'?: string | undefined;
  }

  let { checked = $bindable(false), disabled = false, children, label, onchange, 'data-state': dataState }: Props =
    $props();
</script>

<label class={['checkbox', { disabled }]}>
  <span class="box">
    <input
      type="checkbox"
      bind:checked
      {disabled}
      aria-label={children ? undefined : label}
      data-state={dataState}
      onchange={() => onchange?.(checked)}
    />
    <span class="mark" aria-hidden="true"><Icon name="check" size="var(--check-icon)" /></span>
  </span>
  {#if children}<span class="text body">{@render children()}</span>{/if}
</label>

<style>
  .checkbox {
    display: inline-flex;
    align-items: center;
    gap: var(--s-8);
    min-height: var(--target-min);
    color: var(--fg-0);
  }

  .box {
    position: relative;
    display: inline-flex;
    width: var(--checkbox);
    height: var(--checkbox);
    flex: none;
  }

  input {
    appearance: none;
    margin: 0;
    width: var(--checkbox);
    height: var(--checkbox);
    border: var(--border-thick) solid var(--line-2);
    border-radius: var(--r-check);
    background: var(--bg-2);
    transition:
      background-color var(--t-fast) var(--ease),
      border-color var(--t-fast) var(--ease);
  }

  input:checked {
    background: var(--accent);
    border-color: transparent;
  }

  /* The check pops in: from 0.6 of its size, with the spring. */
  .mark {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--accent-ink);
    pointer-events: none;
    opacity: 0;
    transform: scale(var(--pop-in-from));
    transition:
      opacity var(--t-fast) var(--ease),
      transform var(--t-fast) var(--ease-spring);
  }

  input:checked + .mark {
    opacity: 1;
    transform: none;
  }

  .disabled {
    color: var(--fg-3);
  }

  input:disabled {
    background: transparent;
    border-color: var(--bg-4);
  }

  input:checked:disabled {
    background: var(--fg-3);
    border-color: transparent;
  }

  input:checked:disabled + .mark {
    color: var(--bg-2);
  }
</style>
