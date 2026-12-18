<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  A list of programs as Chips that wrap, each with a close button, and `Add app…` (ui-spec 8.1):
  a 320 px popover with the programs playing sound now (read when it opens; the ones already
  listed are left out), then "or type an exe name" with `Add`. Enter adds, Escape closes, Tab
  stays inside, and focus returns to `Add app…`.
-->
<script lang="ts">
  import '../../styles/tokens-settings.css';
  import { checkExeName, sessionChoices } from '../settings-format';
  import Button from './Button.svelte';
  import Chip from './Chip.svelte';
  import Popover from './Popover.svelte';
  import TextField from './TextField.svelte';

  interface Props {
    /** Exe names, lower case. */
    apps: readonly string[];
    /** Accessible name of the list, such as `Always a game`. */
    label: string;
    /** Programs playing sound now (`audio.sessions`). */
    sessions: () => Promise<readonly { exe: string; name: string }[]>;
    onchange: (apps: string[]) => void;
    disabled?: boolean;
    'aria-labelledby'?: string | undefined;
  }

  let { apps, label, sessions, onchange, disabled = false, 'aria-labelledby': labelledBy }: Props = $props();

  let open = $state(false);
  let opener: HTMLButtonElement | undefined = $state();
  let playing: { exe: string; name: string }[] | null = $state(null);
  let typed = $state('');
  let error: string | null = $state(null);
  let gen = 0;

  const choices = $derived(playing === null ? null : sessionChoices(playing, apps));

  function show() {
    if (disabled) return;
    typed = '';
    error = null;
    playing = null;
    open = true;
    const mine = ++gen;
    sessions().then(
      (list) => {
        if (mine === gen) playing = [...list];
      },
      () => {
        if (mine === gen) playing = [];
      },
    );
  }

  function add(exe: string) {
    if (!apps.includes(exe)) onchange([...apps, exe]);
    open = false;
    opener?.focus();
  }

  function addTyped() {
    const r = checkExeName(typed);
    if (!r.ok) {
      error = r.message;
      return;
    }
    add(r.exe);
  }

  function remove(exe: string) {
    onchange(apps.filter((a) => a !== exe));
  }
</script>

<div class="list" role="group" aria-label={labelledBy ? undefined : label} aria-labelledby={labelledBy}>
  {#each apps as exe (exe)}
    <Chip label={exe} {disabled} onremove={() => remove(exe)} />
  {/each}
  <Button bind:el={opener} {disabled} onclick={show} aria-haspopup="dialog" aria-expanded={open}>Add app…</Button>
</div>

<Popover bind:open anchor={opener} placement="bottom-start" label="Add app to {label}" trap>
  <div class="add">
    {#if choices === null}
      <p class="small note">Looking for programs that play sound…</p>
    {:else if choices.length === 0}
      <p class="small note">Nothing is playing sound right now.</p>
    {:else}
      <ul class="sessions" aria-label="Programs playing sound">
        {#each choices as c (c.exe)}
          <li>
            <button type="button" class="session" onclick={() => add(c.exe)}>
              <span class="body">{c.name}</span>
              <span class="small exe">{c.exe}</span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
    <form
      class="typed"
      onsubmit={(e) => {
        e.preventDefault();
        addTyped();
      }}
    >
      <TextField
        bind:value={typed}
        placeholder="or type an exe name"
        label="Exe name"
        aria-invalid={error !== null}
        oninput={() => (error = null)}
      />
      <Button type="submit">Add</Button>
    </form>
    {#if error}<p class="small err" role="alert">{error}</p>{/if}
  </div>
</Popover>

<style>
  .list {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-8);
    min-width: 0;
  }

  .add {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    width: calc(var(--set-add-app-w) - 2 * var(--s-8) - 2 * var(--hairline));
  }

  .sessions {
    max-height: var(--set-add-app-list-max-h);
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .session {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    width: 100%;
    padding: var(--set-add-app-pad) var(--menu-item-pad);
    border: 0;
    border-radius: var(--r-2);
    background: transparent;
    color: var(--fg-0);
    text-align: left;
    transition: background-color var(--t-fast) var(--ease);
  }

  .session:hover {
    background: var(--bg-3);
  }

  .exe {
    color: var(--fg-1);
  }

  .note {
    padding: var(--set-add-app-pad) var(--menu-item-pad);
    color: var(--fg-1);
  }

  .typed {
    display: flex;
    align-items: center;
    gap: var(--s-8);
    margin-top: var(--set-add-app-pad);
    padding-top: var(--s-8);
    border-top: var(--hairline) solid var(--line-1);
  }

  .typed > :global(:first-child) {
    flex: 1;
    min-width: 0;
  }

  .err {
    padding: 0 var(--menu-item-pad);
    color: var(--err);
  }
</style>
