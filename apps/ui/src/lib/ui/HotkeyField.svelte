<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A hotkey field (ui-spec 8 Hotkey, 8.1). At rest it shows the combination as keycaps. A click,
  Enter or Space starts capture: "Press a key combination", held modifiers as keycaps, and the
  combination is taken when a non-modifier key goes down (checked by `check`; a refusal shows
  its reason and capture goes on). Escape cancels, Backspace puts the default back, Tab or a
  click elsewhere leaves. Keys pressed during capture go nowhere else (Ctrl+1 is a combination
  here, not a view switch).
-->
<script lang="ts" module>
  export type HotkeyCheck = { ok: true; canonical: string } | { ok: false; message: string };
</script>

<script lang="ts">
  import Keycap from './Keycap.svelte';
  import Keys from './Keys.svelte';

  interface Props {
    /** The canonical combination, such as `Alt+F8`. */
    value: string;
    /** Backspace during capture restores this. */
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
      take(defaultValue);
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
  class="hotkey"
  class:capturing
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
  {:else}
    <Keys combo={value} />
  {/if}
</button>

<style>
  .hotkey {
    display: inline-flex;
    align-items: center;
    width: var(--hotkey-field-w);
    max-width: 100%;
    height: var(--control-h);
    padding: 0 var(--s-8);
    border: var(--border-thick) solid var(--line-2);
    border-radius: var(--r-2);
    background: var(--bg-0);
    color: var(--fg-0);
    text-align: left;
    transition: border-color var(--t-fast) var(--ease);
  }

  .capturing {
    border-color: var(--fg-1);
  }

  .hotkey:disabled {
    color: var(--fg-3);
  }

  .keys {
    display: inline-flex;
    align-items: center;
  }

  .prompt {
    color: var(--fg-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
