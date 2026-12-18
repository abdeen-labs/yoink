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
    /** Icon-only buttons: a 28 px circle instead of 32. */
    compact?: boolean;
    /** Leading icon; with no children the button is icon-only (a circle) and needs `label`. */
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
    compact = false,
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
  class:compact
  class:icon-only={iconOnly}
  aria-label={iconOnly ? label : undefined}
  aria-pressed={pressed}
  use:tooltip={tip}
  {...rest}
>
  {#if icon}<Icon name={icon} size={iconOnly ? 'var(--icon-l)' : undefined} />{/if}
  {#if children}<span class="text">{@render children()}</span>{/if}
</button>

<style>
  .btn {
    --rond: var(--rond-round);
    --press: var(--press-y);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--s-8);
    height: var(--h-control);
    padding: 0 var(--btn-pad);
    border-radius: var(--r-pill);
    border: var(--hairline) solid var(--line-2);
    background: var(--bg-2);
    box-shadow: var(--lip);
    color: var(--fg-0);
    font-family: var(--font);
    font-size: var(--fs-label);
    line-height: var(--lh-label);
    font-weight: var(--fw-bold);
    white-space: nowrap;
    flex: none;
    transition:
      background-color var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease),
      box-shadow var(--t-fast) var(--ease),
      transform var(--t-fast) var(--ease-spring);
  }

  .text {
    display: inline-flex;
    align-items: center;
    gap: var(--s-8);
  }

  .large {
    --press: var(--press-y-large);
    height: var(--h-large);
    padding: 0 var(--btn-pad-large);
    font-size: var(--fs-large);
    line-height: var(--lh-large);
    font-weight: var(--fw-extrabold);
  }

  .icon-only {
    width: var(--h-control);
    padding: 0;
  }

  .icon-only.compact {
    width: var(--icon-btn-compact);
    height: var(--icon-btn-compact);
  }

  .icon-only.large {
    width: var(--h-large);
  }

  /* Pressed (all but ghost): no lip, and down by 1 px (2 px when large). */
  .btn:active:not(:disabled),
  .btn[data-state~='active']:not(:disabled) {
    box-shadow: none;
    transform: translateY(var(--press));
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
    box-shadow: var(--lip-accent);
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

  /* ghost: no fill, no border, no lip */
  .ghost {
    background: transparent;
    border-color: transparent;
    box-shadow: none;
    color: var(--fg-1);
  }

  .ghost:hover:not(:disabled),
  .ghost[data-state~='hover']:not(:disabled) {
    background: var(--bg-2);
    color: var(--fg-0);
  }

  .ghost:active:not(:disabled),
  .ghost[data-state~='active']:not(:disabled) {
    background: var(--bg-3);
    color: var(--fg-0);
  }

  /* danger: secondary with error text */
  .danger {
    color: var(--err);
  }

  .danger:hover:not(:disabled),
  .danger[data-state~='hover']:not(:disabled) {
    background: var(--err-soft);
  }

  .danger:active:not(:disabled),
  .danger[data-state~='active']:not(:disabled) {
    background: var(--bg-4);
  }

  /* Toggle buttons when on (the editor's loop toggle, solo): accent-soft with an accent icon. */
  .btn[aria-pressed='true']:not(.primary) {
    background: var(--accent-soft);
    border-color: transparent;
    box-shadow: none;
    color: var(--accent);
  }

  /* A primary button that opens something (Export… while the export panel is open): held
     down. */
  .primary[aria-pressed='true'] {
    background: var(--accent-press);
    box-shadow: none;
    transform: translateY(var(--press));
  }

  /* Disabled: --fg-3 text, no lip, no hover. Accent never marks a control that cannot be used. */
  .btn:disabled {
    color: var(--fg-3);
    box-shadow: none;
  }

  .primary:disabled {
    background: var(--bg-2);
    border-color: var(--line-2);
  }
</style>
