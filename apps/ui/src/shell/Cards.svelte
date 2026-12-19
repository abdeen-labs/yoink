<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The cards that open over the window (ui-spec 3, Card), drawn once for the whole window so the
  button that asks for one can be anywhere, also in a popover that closes meanwhile: the fix
  steps for a game in exclusive fullscreen (D-59) and What's new, the running version's section
  of the changelog built into the page (4.3).
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { backend } from '../lib/api';
  import { notesFor } from '../lib/changelog';
  import { BUNDLED_CHANGELOG } from '../lib/changelog-bundled';
  import { FIX_TITLE } from '../lib/fullscreen';
  import { cards } from '../lib/stores/cards.svelte';
  import Card from '../lib/ui/Card.svelte';
  import FullscreenFix from '../lib/ui/FullscreenFix.svelte';
  import Notes from '../lib/ui/Notes.svelte';

  let version: string | null = $state(null);
  const notes = $derived(version ? notesFor(BUNDLED_CHANGELOG, version) : '');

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
  <div class="whats-new"><Notes body={notes} empty="No notes for this version." /></div>
</Card>
