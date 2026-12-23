<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Settings, About (ui-spec 8, 8.1, 4.3). Works without the recorder: the version with the update
     state, Check now and Update…, and the button that opens the What's new card. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import type { SettingsInfo } from '../../lib/api/types';
  import { cards } from '../../lib/stores/cards.svelte';
  import { updates } from '../../lib/stores/update.svelte';
  import { aboutState } from '../../lib/update-format';
  import Button from '../../lib/ui/Button.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import Group from './Group.svelte';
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

<Group>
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
      <!-- The row's label already says what this shows; the button says what it does. -->
      <Button aria-label="Show what's new" aria-haspopup="dialog" onclick={() => cards.show('whats-new')}>Show</Button>
    {/snippet}
  </Row>
</Group>

<Group>
  <Row label="License" keywords={['MPL-2.0']}>
    {#snippet children()}
      <span class="body value">MPL-2.0</span>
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
</Group>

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
</style>
