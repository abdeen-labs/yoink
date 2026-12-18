<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Settings, About (ui-spec 8, 8.1). Works without the recorder. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import type { SettingsInfo } from '../../lib/api/types';
  import Button from '../../lib/ui/Button.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import SettingRow from '../../lib/ui/SettingRow.svelte';

  interface Props {
    info: SettingsInfo | null;
  }

  let { info }: Props = $props();

  let version: string | null = $state(null);
  let noticesStatus: StatusMessage | null = $state(null);
  let logsStatus: StatusMessage | null = $state(null);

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

<SettingRow label="Version">
  {#snippet children()}
    <span class="num value">{version ?? '–'}</span>
  {/snippet}
</SettingRow>

<SettingRow label="License">
  {#snippet children()}
    <span class="body value">Apache-2.0</span>
  {/snippet}
</SettingRow>

<SettingRow label="Third-party notices" status={noticesStatus}>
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
</SettingRow>

<SettingRow label="Logs" status={logsStatus}>
  {#snippet children()}
    <Button onclick={() => void run(() => backend.openLogsFolder(), (m) => (logsStatus = m))}>
      Open logs folder
    </Button>
  {/snippet}
</SettingRow>

<style>
  .value {
    color: var(--fg-0);
  }
</style>
