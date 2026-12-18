<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import type { HTMLButtonAttributes } from 'svelte/elements';

  interface Props extends Omit<HTMLButtonAttributes, 'class' | 'style' | 'children' | 'onchange'> {
    checked?: boolean;
    /** Accessible name (use `aria-labelledby` instead when a visible label exists). */
    label?: string | undefined;
    disabled?: boolean;
    onchange?: (checked: boolean) => void;
  }

  let { checked = $bindable(false), label, disabled = false, onchange, ...rest }: Props = $props();

  function toggle() {
    if (disabled) return;
    checked = !checked;
    onchange?.(checked);
  }
</script>

<button
  type="button"
  role="switch"
  class="toggle"
  aria-checked={checked}
  aria-label={label}
  {disabled}
  onclick={toggle}
  {...rest}
>
  <span class="knob"></span>
</button>

<style>
  .toggle {
    position: relative;
    display: inline-block;
    width: var(--toggle-w);
    height: var(--toggle-h);
    padding: 0;
    border: 0;
    border-radius: var(--toggle-radius);
    background: var(--bg-4);
    flex: none;
    vertical-align: middle;
    transition: background-color var(--t-fast) var(--ease);
  }

  /* Extends the pointer target to the 24 px minimum. */
  .toggle::after {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    top: calc((var(--toggle-h) - var(--target-min)) / 2);
    bottom: calc((var(--toggle-h) - var(--target-min)) / 2);
  }

  .knob {
    position: absolute;
    top: calc((var(--toggle-h) - var(--toggle-knob)) / 2);
    left: calc((var(--toggle-h) - var(--toggle-knob)) / 2);
    width: var(--toggle-knob);
    height: var(--toggle-knob);
    border-radius: 50%;
    background: var(--fg-1);
    transition:
      transform var(--t-fast) var(--ease),
      background-color var(--t-fast) var(--ease);
  }

  .toggle[aria-checked='true'] {
    background: var(--fg-0);
  }

  .toggle[aria-checked='true'] .knob {
    background: var(--bg-0);
    transform: translateX(calc(var(--toggle-w) - var(--toggle-h)));
  }

  .toggle:disabled {
    background: var(--bg-3);
  }

  .toggle:disabled .knob {
    background: var(--fg-3);
  }

  .toggle[aria-checked='true']:disabled {
    background: var(--fg-3);
  }

  .toggle[aria-checked='true']:disabled .knob {
    background: var(--bg-2);
  }
</style>
