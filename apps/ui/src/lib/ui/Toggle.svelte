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
    border-radius: var(--r-pill);
    background: var(--bg-4);
    flex: none;
    vertical-align: middle;
    transition: background-color var(--t-fast) var(--ease);
  }

  /* Extends the pointer target to the 24 px minimum (the toggle is that high already). */
  .toggle::after {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    top: calc((var(--toggle-h) - var(--target-min)) / 2);
    bottom: calc((var(--toggle-h) - var(--target-min)) / 2);
  }

  /* The knob travels with the spring; while pressed it is wider, stretching towards the
     middle. */
  .knob {
    --travel: calc(var(--toggle-w) - 2 * var(--toggle-inset) - var(--toggle-knob));
    position: absolute;
    top: var(--toggle-inset);
    left: var(--toggle-inset);
    width: var(--toggle-knob);
    height: var(--toggle-knob);
    border-radius: var(--r-pill);
    background: var(--fg-1);
    box-shadow: var(--shadow-knob);
    transition:
      transform var(--t-fast) var(--ease-spring),
      width var(--t-fast) var(--ease),
      background-color var(--t-fast) var(--ease);
  }

  .toggle:active:not(:disabled) .knob,
  .toggle[data-state~='active']:not(:disabled) .knob {
    --travel: calc(var(--toggle-w) - 2 * var(--toggle-inset) - var(--toggle-knob-press));
    width: var(--toggle-knob-press);
  }

  .toggle[aria-checked='true'] {
    background: var(--accent);
  }

  .toggle[aria-checked='true'] .knob {
    background: var(--accent-ink);
    transform: translateX(var(--travel));
  }

  .toggle:disabled {
    background: var(--bg-3);
  }

  .toggle:disabled .knob {
    background: var(--fg-3);
    box-shadow: none;
  }

  .toggle[aria-checked='true']:disabled {
    background: var(--fg-3);
  }

  .toggle[aria-checked='true']:disabled .knob {
    background: var(--bg-2);
  }
</style>
