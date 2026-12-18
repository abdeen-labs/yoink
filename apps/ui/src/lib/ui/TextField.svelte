<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  import type { IconName } from '../icons';
  import Icon from './Icon.svelte';

  interface Props extends Omit<HTMLInputAttributes, 'class' | 'style' | 'value' | 'type'> {
    value?: string;
    /** Accessible name (use `aria-labelledby` instead when a visible label exists). */
    label?: string | undefined;
    /** Leading icon, such as `search`. */
    icon?: IconName | undefined;
    type?: 'text' | 'search';
    el?: HTMLInputElement | undefined;
    /** A compact 22 px field (--h-compact) that replaces a line of text, such as the editor title. */
    compact?: boolean;
  }

  let { value = $bindable(''), label, icon, type = 'text', el = $bindable(), compact = false, ...rest }: Props = $props();
</script>

<span class="field" class:with-icon={icon !== undefined} class:pill={type === 'search' || icon !== undefined} class:compact>
  {#if icon}<span class="lead" aria-hidden="true"><Icon name={icon} /></span>{/if}
  <input bind:this={el} bind:value class="body" {type} aria-label={label} spellcheck="false" autocomplete="off" {...rest} />
</span>

<style>
  .field {
    position: relative;
    display: flex;
    align-items: center;
    width: 100%;
    min-width: 0;
  }

  input {
    width: 100%;
    min-width: 0;
    height: var(--h-control);
    margin: 0;
    padding: 0 var(--s-12);
    border: var(--border-thick) solid var(--line-2);
    border-radius: var(--r-2);
    background: var(--bg-0);
    color: var(--fg-0);
    transition: border-color var(--t-fast) var(--ease);
  }

  /* The search form: a pill with the icon inside. */
  .pill input {
    border-radius: var(--r-pill);
  }

  .compact input {
    height: var(--h-compact);
    padding: 0 var(--s-8);
    border-radius: var(--r-1);
  }

  .with-icon input {
    padding-left: calc(var(--s-12) + var(--icon) + var(--s-8));
  }

  input::placeholder {
    color: var(--fg-2);
  }

  input:hover:not(:disabled),
  input[data-state~='hover']:not(:disabled) {
    border-color: var(--fg-3);
  }

  input:focus,
  input[data-state~='focus'] {
    border-color: var(--fg-1);
  }

  input:disabled {
    color: var(--fg-3);
    border-color: var(--bg-4);
  }

  input:disabled::placeholder {
    color: var(--fg-3);
  }

  input[type='search']::-webkit-search-cancel-button {
    appearance: none;
  }

  .lead {
    position: absolute;
    left: var(--s-12);
    display: flex;
    color: var(--fg-2);
    pointer-events: none;
  }
</style>
