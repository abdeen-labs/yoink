<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<script lang="ts">
  interface Props {
    value: number;
    min?: number;
    max?: number;
    /** Arrow-key step. */
    step?: number;
    /** Shift+arrow step. */
    fineStep?: number;
    /** Decimals shown and kept. */
    decimals?: number;
    /** Unit suffix shown inside the field, such as `s`, `MB` or `dB`. */
    unit?: string | undefined;
    /** Accessible name (use `aria-labelledby` instead when a visible label exists). */
    label?: string | undefined;
    'aria-labelledby'?: string | undefined;
    disabled?: boolean;
    /** Text for a value (without the unit). Default: fixed `decimals`. */
    format?: ((value: number) => string) | undefined;
    /** Value for typed text, or null if it is not a number. Default: parseFloat. */
    parse?: ((text: string) => number | null) | undefined;
    /** Spoken value, such as `+3.5 decibels`. */
    valueText?: ((value: number) => string) | undefined;
    /** Called with every committed value (typing then Enter or blur, or a step). */
    onchange?: (value: number) => void;
    el?: HTMLInputElement | undefined;
    /** Compact (timeline, the Custom tile): 22 px high (--h-compact), num-s digits. */
    compact?: boolean;
    /** Gallery only: forced visual state. */
    'data-state'?: string | undefined;
  }

  let {
    value = $bindable(),
    min = -Infinity,
    max = Infinity,
    step = 1,
    fineStep,
    decimals = 0,
    unit,
    label,
    'aria-labelledby': labelledBy,
    disabled = false,
    format,
    parse,
    valueText,
    onchange,
    el = $bindable(),
    compact = false,
    'data-state': dataState,
  }: Props = $props();

  const show = (v: number) => (format ? format(v) : v.toFixed(decimals));
  let text = $state('');
  let editing = $state(false);

  // Outside editing the text follows the value.
  $effect(() => {
    const t = show(value);
    if (!editing) text = t;
  });

  function clampRound(v: number): number {
    const f = 10 ** decimals;
    const r = Math.round(v * f) / f;
    return Math.min(max, Math.max(min, r));
  }

  function set(v: number) {
    const next = clampRound(v);
    text = show(next);
    if (next !== value) {
      value = next;
      onchange?.(next);
    }
  }

  function commit() {
    const raw = text.trim();
    const parsed = parse ? parse(raw) : parseFloat(raw.replace(',', '.'));
    if (parsed === null || Number.isNaN(parsed)) text = show(value);
    else set(parsed);
  }

  function onkeydown(e: KeyboardEvent) {
    const s = e.shiftKey ? (fineStep ?? step / 10) : step;
    switch (e.key) {
      case 'ArrowUp':
        e.preventDefault();
        set((Number.isFinite(value) ? value : min) + s);
        break;
      case 'ArrowDown':
        e.preventDefault();
        set((Number.isFinite(value) ? value : max) - s);
        break;
      case 'Enter':
        commit();
        break;
      case 'Escape':
        if (text !== show(value)) {
          e.stopPropagation();
          text = show(value);
        }
        break;
    }
  }
</script>

<span class="field" class:disabled class:compact data-state={dataState}>
  <input
    bind:this={el}
    bind:value={text}
    class="num"
    type="text"
    inputmode="decimal"
    role="spinbutton"
    spellcheck="false"
    autocomplete="off"
    aria-label={label}
    aria-labelledby={labelledBy}
    aria-valuenow={Number.isFinite(value) ? value : undefined}
    aria-valuemin={Number.isFinite(min) ? min : undefined}
    aria-valuemax={Number.isFinite(max) ? max : undefined}
    aria-valuetext={valueText ? valueText(value) : unit ? `${show(value)} ${unit}` : undefined}
    {disabled}
    {onkeydown}
    onfocus={() => (editing = true)}
    onblur={() => {
      editing = false;
      commit();
    }}
  />
  {#if unit}<span class="unit num" aria-hidden="true">{unit}</span>{/if}
</span>

<style>
  .field {
    display: flex;
    align-items: center;
    gap: var(--s-4);
    width: 100%;
    min-width: 0;
    height: var(--h-control);
    padding: 0 var(--s-12);
    border: var(--border-thick) solid var(--line-2);
    border-radius: var(--r-2);
    background: var(--bg-0);
    color: var(--fg-0);
    transition: border-color var(--t-fast) var(--ease);
  }

  /* Narrow fields: the digits get nearly the whole width (`-12.0 dB` fills a 56 px field). */
  .compact {
    gap: calc(var(--s-4) - var(--hairline));
    height: var(--h-compact);
    padding: 0 var(--hairline);
    border-radius: var(--r-1);
  }

  .compact input,
  .compact .unit {
    font-size: var(--fs-num-s);
    line-height: var(--lh-num-s);
  }

  .field:hover:not(.disabled),
  .field[data-state~='hover']:not(.disabled) {
    border-color: var(--fg-3);
  }

  .field:focus-within,
  .field[data-state~='focus'] {
    border-color: var(--fg-1);
  }

  .field:has(input:focus-visible),
  .field[data-state~='focus'] {
    outline: var(--focus-width) solid var(--fg-0);
    outline-offset: var(--focus-offset);
  }

  input {
    flex: 1;
    min-width: 0;
    height: 100%;
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    text-align: right;
  }

  input:focus-visible {
    outline: none;
  }

  .unit {
    flex: none;
    color: var(--fg-2);
  }

  .disabled {
    color: var(--fg-3);
    border-color: var(--bg-4);
  }

  .disabled .unit {
    color: var(--fg-3);
  }
</style>
