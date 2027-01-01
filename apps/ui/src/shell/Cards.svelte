<!-- SPDX-License-Identifier: MPL-2.0
     Copyright Abdeen Industries -->
<!--
  The cards that open over the window (ui-spec 3, Card), drawn once for the whole window so the
  button that asks for one can be anywhere, also in a popover that closes meanwhile: the fix
  steps for a game in exclusive fullscreen (D-59), What's new, the running version's section
  of the changelog built into the page (4.3), and the clips that could not be exported or shared,
  each with the reason (5.5, 5.6), and the two ways to save a trim and a crop (6.3).
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend } from '../lib/api';
  import { notesFor } from '../lib/changelog';
  import { BUNDLED_CHANGELOG } from '../lib/changelog-bundled';
  import { FIX_TITLE } from '../lib/fullscreen';
  import { batchExport } from '../lib/stores/batch-export.svelte';
  import { cards } from '../lib/stores/cards.svelte';
  import Card from '../lib/ui/Card.svelte';
  import FullscreenFix from '../lib/ui/FullscreenFix.svelte';
  import Notes from '../lib/ui/Notes.svelte';
  import { clipSave } from '../lib/stores/clip-save.svelte';
  import { saveTitle } from '../lib/clip-save';
  import SaveClip from '../views/editor/SaveClip.svelte';

  let version: string | null = $state(null);
  const notes = $derived(version ? notesFor(BUNDLED_CHANGELOG, version) : '');
  const failures = $derived(batchExport.done?.failures ?? []);

  onMount(() => {
    backend.appInfo().then(
      (a) => (version = a.version),
      () => {},
    );
  });
</script>

<Card open={cards.current === 'fullscreen-fix'} title={FIX_TITLE} onclose={() => cards.closed('fullscreen-fix')}>
  <FullscreenFix />
</Card>

<Card
  open={cards.current === 'whats-new'}
  title={version ? `What's new in ${version}` : "What's new"}
  onclose={() => cards.closed('whats-new')}
>
  <div class="whats-new"><Notes body={notes} empty="No release notes for this version." /></div>
</Card>

<Card
  open={cards.current === 'export-failures'}
  title={batchExport.kind === 'share' ? 'Clips not shared' : 'Clips not exported'}
  onclose={() => cards.closed('export-failures')}
>
  <ul class="failures">
    {#each failures as f, i (i)}
      <li><span class="label">{f.title}</span><span class="small reason">{f.message}</span></li>
    {/each}
  </ul>
</Card>

<Card open={cards.current === 'save-clip'} title={saveTitle(clipSave.edits)} onclose={() => cards.closed('save-clip')}>
  <SaveClip />
</Card>

<style>
  /* The clips an export could not save: the clip's title, and under it the reason in --fg-1;
     12 between clips. */
  .failures {
    display: flex;
    flex-direction: column;
    gap: var(--s-12);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .failures li {
    display: flex;
    flex-direction: column;
  }

  .reason {
    color: var(--fg-1);
    overflow-wrap: anywhere;
  }
</style>
