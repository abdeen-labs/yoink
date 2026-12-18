<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts" generics="T extends string | number">
  import type { Option } from './types';

  interface Props {
    options: readonly Option<T>[];
    value: T;
    /** Accessible name of the group. */
    label: string;
    disabled?: boolean;
    onchange?: (value: T) => void;
    /** Gallery only: forced visual state of one segment, by index. */
    demo?: { index: number; state: string } | undefined;
  }

  let { options, value = $bindable(), label, disabled = false, onchange, demo }: Props = $props();

  let buttons: HTMLButtonElement[] = $state([]);
  const enabled = $derived(options.map((o, i) => (o.disabled || disabled ? -1 : i)).filter((i) => i >= 0));
  const current = $derived(options.findIndex((o) => o.value === value));
  /** The segment that takes Tab focus: the chosen one, else the first enabled. */
  const tabStop = $derived(enabled.includes(current) ? current : (enabled[0] ?? -1));

  function choose(i: number, focus: boolean) {
    const o = options[i];
    if (!o || o.disabled || disabled) return;
    if (focus) buttons[i]?.focus();
    if (o.value === value) return;
    value = o.value;
    onchange?.(o.value);
  }

  function onkeydown(e: KeyboardEvent) {
    if (enabled.length === 0) return;
    const pos = Math.max(0, enabled.indexOf(current));
    let next: number | undefined;
    switch (e.key) {
      case 'ArrowLeft':
      case 'ArrowUp':
        next = enabled[(pos - 1 + enabled.length) % enabled.length];
        break;
      case 'ArrowRight':
      case 'ArrowDown':
        next = enabled[(pos + 1) % enabled.length];
        break;
      case 'Home':
        next = enabled[0];
        break;
      case 'End':
        next = enabled[enabled.length - 1];
        break;
      default:
        return;
    }
    e.preventDefault();
    if (next !== undefined) choose(next, true);
  }
</script>

<div class="segmented" role="radiogroup" aria-label={label} aria-disabled={disabled || undefined} tabindex="-1" {onkeydown}>
  {#each options as o, i (o.value)}
    <button
      bind:this={buttons[i]}
      type="button"
      role="radio"
      class="segment label"
      aria-checked={i === current}
      tabindex={i === tabStop ? 0 : -1}
      disabled={disabled || o.disabled}
      data-state={demo && demo.index === i ? demo.state : undefined}
      onclick={() => choose(i, false)}
    >
      {o.label}
    </button>
  {/each}
</div>

<style>
  .segmented {
    display: inline-flex;
    height: var(--control-h);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-1);
    background: var(--bg-2);
    flex: none;
  }

  .segment {
    display: inline-flex;
    align-items: center;
    height: 100%;
    padding: 0 var(--s-12);
    border: 0;
    border-left: var(--hairline) solid var(--line-2);
    background: transparent;
    color: var(--fg-1);
    white-space: nowrap;
    transition:
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .segment:first-child {
    border-left: 0;
    border-radius: var(--r-1) 0 0 var(--r-1);
  }

  .segment:last-child {
    border-radius: 0 var(--r-1) var(--r-1) 0;
  }

  .segment:hover:not(:disabled),
  .segment[data-state~='hover']:not(:disabled) {
    background: var(--bg-3);
    color: var(--fg-0);
  }

  .segment[aria-checked='true'] {
    background: var(--bg-4);
    color: var(--fg-0);
  }

  .segment:disabled {
    color: var(--fg-3);
  }

  .segment[aria-checked='true']:disabled {
    background: var(--bg-3);
  }

  /* Keep the ring of the focused segment above its neighbours. */
  .segment:focus-visible,
  .segment[data-state~='focus'] {
    position: relative;
    z-index: 1;
  }
</style>
