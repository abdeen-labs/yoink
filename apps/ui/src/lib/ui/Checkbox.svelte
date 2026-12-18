<!-- SPDX-License-Identifier: Apache-2.0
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

<label class="checkbox" class:disabled>
  <span class="box">
    <input
      type="checkbox"
      bind:checked
      {disabled}
      aria-label={children ? undefined : label}
      data-state={dataState}
      onchange={() => onchange?.(checked)}
    />
    <span class="mark" aria-hidden="true"><Icon name="check" /></span>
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
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-1);
    background: transparent;
    transition:
      background-color var(--t-fast) var(--ease),
      border-color var(--t-fast) var(--ease);
  }

  input:checked {
    background: var(--fg-0);
    border-color: var(--fg-0);
  }

  .mark {
    position: absolute;
    inset: 0;
    display: none;
    color: var(--bg-0);
    pointer-events: none;
  }

  input:checked + .mark {
    display: flex;
  }

  .disabled {
    color: var(--fg-3);
  }

  input:disabled {
    border-color: var(--fg-3);
  }

  input:checked:disabled {
    background: var(--fg-3);
    border-color: var(--fg-3);
  }
</style>
