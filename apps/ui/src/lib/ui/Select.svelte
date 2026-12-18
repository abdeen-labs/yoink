<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts" generics="T extends string | number">
  import Icon from './Icon.svelte';
  import type { Option } from './types';

  interface Props {
    options: readonly Option<T>[];
    value: T;
    /** Accessible name (use `aria-labelledby` instead when a visible label exists). */
    label?: string | undefined;
    'aria-labelledby'?: string | undefined;
    disabled?: boolean;
    onchange?: (value: T) => void;
    /** The control got focus (it is about to open): a chance to refresh the options. */
    onfocus?: () => void;
    /** Gallery only: forced visual state. */
    'data-state'?: string | undefined;
  }

  let {
    options,
    value = $bindable(),
    label,
    'aria-labelledby': labelledBy,
    disabled = false,
    onchange,
    onfocus,
    'data-state': dataState,
  }: Props = $props();

  const index = $derived(options.findIndex((o) => o.value === value));

  function change(e: Event & { currentTarget: HTMLSelectElement }) {
    const o = options[Number(e.currentTarget.value)];
    if (!o) return;
    value = o.value;
    onchange?.(o.value);
  }
</script>

<span class="select" class:disabled>
  <select
    class="body"
    value={String(index)}
    {disabled}
    aria-label={label}
    aria-labelledby={labelledBy}
    data-state={dataState}
    onchange={change}
    {onfocus}
  >
    {#each options as o, i (o.value)}
      <option value={String(i)} disabled={o.disabled} title={o.title}>{o.label}</option>
    {/each}
  </select>
  <span class="chevron" aria-hidden="true"><Icon name="chevron-down" /></span>
</span>

<style>
  .select {
    position: relative;
    display: inline-flex;
    align-items: center;
    width: fit-content;
    max-width: 100%;
    color: var(--fg-0);
  }

  select {
    appearance: none;
    height: var(--control-h);
    max-width: 100%;
    margin: 0;
    padding: 0 calc(var(--s-8) + var(--icon) + var(--s-8)) 0 var(--s-8);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-1);
    background: var(--bg-2);
    color: var(--fg-0);
    text-overflow: ellipsis;
    transition: background-color var(--t-fast) var(--ease);
  }

  select:hover:not(:disabled),
  select[data-state~='hover']:not(:disabled) {
    background: var(--bg-3);
  }

  select:disabled {
    color: var(--fg-3);
  }

  option {
    background: var(--bg-1);
    color: var(--fg-0);
  }

  option:disabled {
    color: var(--fg-3);
  }

  .chevron {
    position: absolute;
    right: var(--s-8);
    display: flex;
    color: var(--fg-1);
    pointer-events: none;
  }

  .disabled .chevron {
    color: var(--fg-3);
  }
</style>
