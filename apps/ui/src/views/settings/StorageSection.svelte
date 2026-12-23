<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Settings, Clips and sharing (ui-spec 8, 8.1): the size of shared copies, and the folders. -->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend, BackendError } from '../../lib/api';
  import type { SettingsInfo } from '../../lib/api/types';
  import { formatBytes, formatCount } from '../../lib/format';
  import { parseShareSize, SHARE_SIZES } from '../../lib/share';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import type { StatusMessage } from '../../lib/ui/InlineStatus.svelte';
  import PathText from '../../lib/ui/PathText.svelte';
  import Select from '../../lib/ui/Select.svelte';
  import Group from './Group.svelte';
  import Row from './Row.svelte';
  import SearchItem from './SearchItem.svelte';

  interface Props {
    info: SettingsInfo | null;
  }

  let { info }: Props = $props();

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);

  const clipsDir = $derived(s.general.clips_dir ?? info?.default_clips_dir ?? '');
  const defaultExports = $derived(clipsDir ? `${clipsDir}\\Exports` : '');
  const exportsDir = $derived(s.export.dir ?? defaultExports);
  const exportsIsDefault = $derived(
    s.export.dir === null || s.export.dir.toLowerCase() === defaultExports.toLowerCase(),
  );

  let clipsStatus: StatusMessage | null = $state(null);
  let exportsStatus: StatusMessage | null = $state(null);
  let count: string | null = $state(null);

  function failed(e: unknown): StatusMessage {
    return { text: BackendError.from(e).message, tone: 'err', transient: true };
  }

  async function change(which: 'clips' | 'exports') {
    const start = which === 'clips' ? clipsDir : exportsDir;
    try {
      const dir = await backend.pickFolder(start || null, which === 'clips' ? 'Clips folder' : 'Exports folder');
      if (!dir) return;
      settingsStore.change((x) => {
        if (which === 'clips') x.general.clips_dir = dir;
        else x.export.dir = dir;
      });
    } catch (e) {
      if (which === 'clips') clipsStatus = failed(e);
      else exportsStatus = failed(e);
    }
  }

  async function open(which: 'clips' | 'exports') {
    // The backend reads the folder from settings.json: send pending changes first.
    await settingsStore.flush();
    try {
      if (which === 'clips') await backend.libraryOpenFolder();
      else await backend.exportOpenFolder();
    } catch (e) {
      if (which === 'clips') clipsStatus = failed(e);
      else exportsStatus = failed(e);
    }
  }

  onMount(() => {
    backend.libraryList().then(
      (l) => {
        if (l.state === 'ok') count = `${formatCount(l.clips.length, 'clip')} · ${formatBytes(l.total_bytes)}`;
      },
      () => {},
    );
  });
</script>

<Group>
  <Row
    label="Share size"
    help="How large a clip can be when you share it. After sharing you can pick another size for that clip."
    paths={['export.share_preset']}
    keywords={['compression', 'compress', 'quality', 'MB', 'chat', 'copy', ...SHARE_SIZES.map((o) => o.label)]}
  >
    {#snippet children(id)}
      <Select
        options={SHARE_SIZES}
        value={parseShareSize(s.export.share_preset)}
        aria-labelledby={id}
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.export.share_preset = v))}
      />
    {/snippet}
  </Row>
</Group>

<Group title="Folders">
  <Row
    label="Clips folder"
    wide
    help="New clips are saved here. Existing clips stay where they are."
    paths={['general.clips_dir']}
    status={clipsStatus}
    keywords={['Change', 'Open', 'directory', 'path', 'location']}
  >
    {#snippet children(id)}
      <span class="folder" role="group" aria-labelledby={id}>
        <PathText path={clipsDir} />
        <span class="buttons">
          <Button disabled={off} onclick={() => void change('clips')}>Change…</Button>
          <Button onclick={() => void open('clips')}>Open</Button>
        </span>
      </span>
    {/snippet}
  </Row>

  <Row
    label="Exports folder"
    help="Clips you export go here. Shared ones do not."
    wide
    paths={['export.dir']}
    status={exportsStatus}
    keywords={['Change', 'Open', 'Use default', 'directory', 'path', 'location']}
  >
    {#snippet children(id)}
      <span class="folder" role="group" aria-labelledby={id}>
        <PathText path={exportsDir} />
        <span class="buttons">
          <Button disabled={off} onclick={() => void change('exports')}>Change…</Button>
          <Button onclick={() => void open('exports')}>Open</Button>
        </span>
      </span>
    {/snippet}
    {#snippet below()}
      {#if !exportsIsDefault}
        <Button variant="ghost" disabled={off} onclick={() => settingsStore.change((x) => (x.export.dir = null))}>
          Use default
        </Button>
      {/if}
    {/snippet}
  </Row>

  {#if count}
    <SearchItem words={['clips', 'library', 'size', count]}>
      {#snippet children(shown)}<p class="small count" hidden={!shown}>{count}</p>{/snippet}
    </SearchItem>
  {/if}
</Group>

<style>
  .folder {
    display: flex;
    align-items: center;
    gap: var(--s-12);
    justify-content: space-between;
    flex: 1 1 100%;
    min-width: 0;
  }

  .buttons {
    display: flex;
    gap: var(--s-8);
    flex: none;
  }

  .count {
    margin: 0;
    padding: 0 0 var(--set-row-pad);
    color: var(--fg-1);
  }
</style>
