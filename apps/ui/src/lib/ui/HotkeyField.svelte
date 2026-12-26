<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A hotkey field (ui-spec 8 Hotkey, 8.1). At rest it shows the combination as keycaps. A click,
  Enter or Space starts capture: "Press a key combination", held modifiers as keycaps, and the
  combination is taken when a non-modifier key goes down (checked by `check`; a refusal shows
  its reason and capture goes on). Escape cancels, Backspace puts the default back (or takes the
  hotkey away where the default is none), Tab or a click elsewhere leaves. Keys pressed during capture go nowhere else (Ctrl+1 is a combination
  here, not a view switch). It looks like a text field (ui-spec 3): the keycaps sit 4 px in from
  its border, so their corners follow the field's.
-->
<script lang="ts" module>
  export type HotkeyCheck = { ok: true; canonical: string } | { ok: false; message: string };
</script>

<script lang="ts">
  import '../../styles/tokens-settings.css';
  import Keycap from './Keycap.svelte';
  import Keys from './Keys.svelte';

  interface Props {
    /** The canonical combination, such as `Alt+F8`; empty when there is none. */
    value: string;
    /** Backspace during capture restores this; empty means no hotkey. */
    defaultValue: string;
    /** The recorder's rules for a captured `Ctrl+Alt+KeyC` (modifiers + `KeyboardEvent.code`). */
    check: (text: string) => Promise<HotkeyCheck>;
    onchange: (combo: string) => void;
    /** Capture started (true) or ended (false). */
    oncapture?: (active: boolean) => void;
    /** The reason a key was refused, or null. */
    onmessage?: (message: string | null) => void;
    disabled?: boolean;
    'aria-labelledby'?: string | undefined;
  }

  let {
    value,
    defaultValue,
    check,
    onchange,
    oncapture,
    onmessage,
    disabled = false,
    'aria-labelledby': labelledBy,
  }: Props = $props();

  let capturing = $state(false);
  let held: string[] = $state([]);
  let seq = 0;

  const MODIFIERS: Record<string, string> = {
    ControlLeft: 'Ctrl',
    ControlRight: 'Ctrl',
    AltLeft: 'Alt',
    AltRight: 'Alt',
    ShiftLeft: 'Shift',
    ShiftRight: 'Shift',
    MetaLeft: 'Win',
    MetaRight: 'Win',
    OSLeft: 'Win',
    OSRight: 'Win',
  };
  const ORDER = ['Ctrl', 'Alt', 'Shift', 'Win'];

  function heldOf(e: KeyboardEvent): string[] {
    const on = { Ctrl: e.ctrlKey, Alt: e.altKey, Shift: e.shiftKey, Win: e.metaKey };
    return ORDER.filter((m) => on[m as keyof typeof on]);
  }

  function start() {
    if (disabled || capturing) return;
    capturing = true;
    held = [];
    onmessage?.(null);
    oncapture?.(true);
  }

  function stop() {
    if (!capturing) return;
    capturing = false;
    held = [];
    seq++;
    oncapture?.(false);
  }

  function take(combo: string) {
    stop();
    onmessage?.(null);
    if (combo !== value) onchange(combo);
  }

  async function tryCombo(text: string) {
    const mine = ++seq;
    const r = await check(text);
    if (mine !== seq || !capturing) return;
    if (r.ok) take(r.canonical);
    else onmessage?.(r.message);
  }

  function onkeydown(e: KeyboardEvent) {
    if (!capturing) {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        start();
      }
      return;
    }
    const mods = heldOf(e);
    // Plain Tab leaves the field (and capture) as everywhere else.
    if (e.code === 'Tab' && (mods.length === 0 || (mods.length === 1 && mods[0] === 'Shift'))) {
      stop();
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    if (e.repeat) return;
    // A refusal shows until the next key goes down (and again only if that is refused too).
    onmessage?.(null);
    if (MODIFIERS[e.code]) {
      held = mods;
      return;
    }
    if (mods.length === 0 && e.code === 'Escape') {
      stop();
      onmessage?.(null);
      return;
    }
    if (mods.length === 0 && e.code === 'Backspace') {
      if (defaultValue === '') take('');
      else void tryCombo(defaultValue);
      return;
    }
    void tryCombo([...mods, e.code].join('+'));
  }

  function onkeyup(e: KeyboardEvent) {
    if (!capturing) return;
    e.preventDefault();
    held = heldOf(e);
  }
</script>

<button
  type="button"
  class={['hotkey', { capturing }]}
  aria-labelledby={labelledBy}
  aria-pressed={capturing}
  {disabled}
  onclick={start}
  {onkeydown}
  {onkeyup}
  onblur={stop}
>
  {#if capturing}
    {#if held.length > 0}
      <span class="keys">
        {#each held as k, i (k)}{#if i > 0}<span aria-hidden="true">&#8201;</span>{/if}<Keycap key={k} />{/each}
      </span>
    {:else}
      <span class="prompt body">Press a key combination</span>
    {/if}
  {:else if value === ''}
    <span class="prompt body">Click to set</span>
  {:else}
    <Keys combo={value} />
  {/if}
</button>

<style>
  /* A text field (ui-spec 3, TextField) holding keycaps: --bg-0, a 1.5 px --line-2 border,
     --r-2; hover border --fg-3; focus and capture border --fg-1. */
  .hotkey {
    display: inline-flex;
    align-items: center;
    flex: none;
    width: var(--set-hotkey-w);
    max-width: 100%;
    height: var(--h-control);
    padding: 0 var(--set-hotkey-pad);
    border: var(--border-thick) solid var(--line-2);
    border-radius: var(--r-2);
    background: var(--bg-0);
    color: var(--fg-0);
    font-family: var(--font);
    text-align: left;
    cursor: pointer;
    transition: border-color var(--t-fast) var(--ease);
  }

  .hotkey:hover:not(:disabled) {
    border-color: var(--fg-3);
  }

  .hotkey:focus,
  .capturing,
  .capturing:hover:not(:disabled) {
    border-color: var(--fg-1);
  }

  .hotkey:disabled {
    border-color: var(--bg-4);
    color: var(--fg-3);
    cursor: default;
  }

  .keys {
    display: inline-flex;
    align-items: center;
  }

  /* The prompt starts where a text field's text would (12 px in). */
  .prompt {
    padding: 0 var(--set-hotkey-prompt-pad);
    color: var(--fg-1);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
