<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Settings, About (ui-spec 8, 8.1, 4.3). Works without the recorder: the version with the update
     state, Check now and Update…, and What's new from the changelog built into the page. -->
<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import type { SettingsInfo } from '../../lib/api/types';
  import { notesFor } from '../../lib/changelog';
  import { BUNDLED_CHANGELOG } from '../../lib/changelog-bundled';
  import { updates } from '../../lib/stores/update.svelte';
  import { aboutState } from '../../lib/update-format';
  import Button from '../../lib/ui/Button.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import Notes from '../../lib/ui/Notes.svelte';
  import Row from './Row.svelte';
  import UpdatePopover from '../../shell/UpdatePopover.svelte';

  interface Props {
    info: SettingsInfo | null;
  }

  let { info }: Props = $props();

  let version: string | null = $state(null);
  let noticesStatus: StatusMessage | null = $state(null);
  let logsStatus: StatusMessage | null = $state(null);

  const update = $derived(updates.status);
  const checkState = $derived(aboutState(update));
  const refusal: StatusMessage | null = $derived(updates.refused ? { tone: 'err', text: updates.refused } : null);
  let updateOpen = $state(false);
  let updateEl: HTMLButtonElement | undefined = $state();

  const uid = $props.id();
  const notesId = `about-whats-new-${uid}`;
  let showNotes = $state(false);
  let notesEl: HTMLDivElement | undefined = $state();
  const notes = $derived(version ? notesFor(BUNDLED_CHANGELOG, version) : '');

  // The "Yoink was updated" notice's What's new: open the block and bring it into view.
  $effect(() => {
    if (!updates.whatsNewRequested) return;
    updates.whatsNewRequested = false;
    showNotes = true;
    void tick().then(() => notesEl?.scrollIntoView({ block: 'nearest' }));
  });

  async function run(action: () => Promise<void>, set: (m: StatusMessage | null) => void) {
    set(null);
    try {
      await action();
    } catch (e) {
      set({ text: BackendError.from(e).message, tone: 'err', transient: true });
    }
  }

  onMount(() => {
    backend.appInfo().then(
      (a) => (version = a.version),
      () => {},
    );
  });
</script>

<Row label="Version" status={refusal} keywords={['update', 'Check now', 'Yoink', version]}>
  {#snippet children()}
    <span class="num value">{version ?? '–'}</span>
    <span class="small state {checkState?.tone ?? ''}" aria-live="polite">{checkState?.text ?? ''}</span>
  {/snippet}
  {#snippet below()}
    {#if update?.channel === 'off'}
      <span class="small quiet">This copy does not check for updates (a development build or a test profile).</span>
    {:else if update}
      <Button disabled={updates.busy} onclick={() => void updates.check()}>Check now</Button>
      {#if update.available}
        <Button bind:el={updateEl} aria-haspopup="dialog" aria-expanded={updateOpen} onclick={() => (updateOpen = !updateOpen)}>
          Update…
        </Button>
      {/if}
    {/if}
  {/snippet}
</Row>
<UpdatePopover bind:open={updateOpen} anchor={updateEl} placement="bottom-start" />

<Row label="What's new" keywords={['changelog', 'release notes', 'Show']}>
  {#snippet children()}
    <Button
      aria-label={showNotes ? "Hide what's new" : "Show what's new"}
      aria-expanded={showNotes}
      aria-controls={notesId}
      onclick={() => (showNotes = !showNotes)}
    >
      {showNotes ? 'Hide' : 'Show'}
    </Button>
  {/snippet}
  {#snippet below()}
    {#if showNotes}
      <div class="whats-new" id={notesId} bind:this={notesEl}>
        <Notes body={notes} empty="No notes for this version." />
      </div>
    {/if}
  {/snippet}
</Row>

<Row label="License" keywords={['Apache-2.0']}>
  {#snippet children()}
    <span class="body value">Apache-2.0</span>
  {/snippet}
</Row>

<Row label="Third-party notices" status={noticesStatus} keywords={['licenses', 'Open']}>
  {#snippet children()}
    <span title={info && !info.notices ? 'The notices file is not next to the program.' : undefined}>
      <!-- The row's label already says what this opens; the button says what it does. -->
      <Button
        aria-label="Open third-party notices"
        disabled={!info?.notices}
        onclick={() => void run(() => backend.openNotices(), (m) => (noticesStatus = m))}
      >
        Open
      </Button>
    </span>
  {/snippet}
</Row>

<Row label="Logs" status={logsStatus} keywords={['Open logs folder']}>
  {#snippet children()}
    <Button onclick={() => void run(() => backend.openLogsFolder(), (m) => (logsStatus = m))}>
      Open logs folder
    </Button>
  {/snippet}
</Row>

<style>
  .value {
    color: var(--fg-0);
  }

  /* No state: the empty live region takes no room, and stays rendered so a state is announced. */
  .state:empty {
    position: absolute;
  }

  .muted,
  .quiet {
    color: var(--fg-1);
  }

  .news {
    color: var(--fg-0);
    font-weight: var(--fw-bold);
  }

  .err {
    color: var(--err);
  }

  /* The whole line under the button. */
  .whats-new {
    flex: 1 1 100%;
    min-width: 0;
  }
</style>
