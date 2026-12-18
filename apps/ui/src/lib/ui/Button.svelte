<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import type { IconName } from '../icons';
  import Icon from './Icon.svelte';
  import { tooltip } from './tooltip-action.svelte';

  interface Props extends Omit<HTMLButtonAttributes, 'class' | 'style' | 'children'> {
    variant?: 'secondary' | 'primary' | 'ghost' | 'danger';
    large?: boolean;
    /** Leading icon; with no children the button is icon-only (28 x 28) and needs `label`. */
    icon?: IconName | undefined;
    /** Accessible name and tooltip of an icon-only button. */
    label?: string | undefined;
    /** Shortcut shown in the tooltip as keycaps. */
    shortcut?: string | undefined;
    /** Toggle buttons: the on state (`aria-pressed`). */
    pressed?: boolean | undefined;
    el?: HTMLButtonElement | undefined;
    children?: Snippet;
  }

  let {
    variant = 'secondary',
    large = false,
    icon,
    label,
    shortcut,
    pressed,
    el = $bindable(),
    children,
    type = 'button',
    ...rest
  }: Props = $props();

  const iconOnly = $derived(!children && icon !== undefined);
  const tip = $derived(iconOnly ? { text: label ?? '', shortcut } : { text: '', shortcut: undefined });
</script>

<button
  bind:this={el}
  {type}
  class="btn {variant}"
  class:large
  class:icon-only={iconOnly}
  aria-label={iconOnly ? label : undefined}
  aria-pressed={pressed}
  use:tooltip={tip}
  {...rest}
>
  {#if icon}<Icon name={icon} />{/if}
  {#if children}<span class="text">{@render children()}</span>{/if}
</button>

<style>
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--s-8);
    height: var(--control-h);
    padding: 0 var(--s-12);
    border-radius: var(--r-1);
    border: var(--hairline) solid var(--line-2);
    background: var(--bg-2);
    color: var(--fg-0);
    font-family: var(--font-ui);
    font-size: var(--fs-body);
    line-height: var(--lh-body);
    font-weight: var(--fw-semibold);
    white-space: nowrap;
    flex: none;
    transition:
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .text {
    display: inline-flex;
    align-items: center;
    gap: var(--s-8);
  }

  .large {
    height: var(--control-h-large);
  }

  .icon-only {
    width: var(--control-h);
    padding: 0;
  }

  .icon-only.large {
    width: var(--control-h-large);
  }

  /* secondary (default) */
  .secondary:hover:not(:disabled),
  .secondary[data-state~='hover']:not(:disabled) {
    background: var(--bg-3);
  }

  .secondary:active:not(:disabled),
  .secondary[data-state~='active']:not(:disabled) {
    background: var(--bg-4);
  }

  /* primary */
  .primary {
    background: var(--accent);
    border-color: transparent;
    color: var(--accent-ink);
  }

  .primary:hover:not(:disabled),
  .primary[data-state~='hover']:not(:disabled) {
    background: var(--accent-hover);
  }

  .primary:active:not(:disabled),
  .primary[data-state~='active']:not(:disabled) {
    background: var(--accent-press);
  }

  /* ghost */
  .ghost {
    background: transparent;
    border-color: transparent;
  }

  .ghost:hover:not(:disabled),
  .ghost[data-state~='hover']:not(:disabled) {
    background: var(--bg-3);
  }

  .ghost:active:not(:disabled),
  .ghost[data-state~='active']:not(:disabled) {
    background: var(--bg-4);
  }

  /* danger: secondary with error text */
  .danger {
    color: var(--err);
  }

  .danger:hover:not(:disabled),
  .danger[data-state~='hover']:not(:disabled) {
    background: var(--bg-3);
  }

  .danger:active:not(:disabled),
  .danger[data-state~='active']:not(:disabled) {
    background: var(--bg-4);
  }

  /* Toggle buttons when on (the editor's loop toggle). */
  .btn[aria-pressed='true'] {
    background: var(--bg-4);
    color: var(--fg-0);
  }

  /* A primary button that opens something (Export… while the export panel is open). */
  .primary[aria-pressed='true'] {
    background: var(--accent-press);
    color: var(--accent-ink);
  }

  /* Disabled: --fg-3 text, no hover. Accent never marks a control that cannot be used. */
  .btn:disabled {
    color: var(--fg-3);
  }

  .primary:disabled {
    background: var(--bg-2);
    border-color: var(--line-2);
  }
</style>
