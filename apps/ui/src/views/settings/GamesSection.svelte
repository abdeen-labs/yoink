<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- Settings, Games (ui-spec 8, 8.1): when to record, and what counts as a game. -->
<script lang="ts">
  import type { CaptureWhen } from '../../lib/api/types';
  import { FIX_ACTION, SETTINGS_HELP, SETTINGS_KEYWORDS, SETTINGS_LABEL } from '../../lib/fullscreen';
  import { cards } from '../../lib/stores/cards.svelte';
  import { settingsStore } from '../../lib/stores/settings.svelte';
  import AppList from '../../lib/ui/AppList.svelte';
  import Button from '../../lib/ui/Button.svelte';
  import Segmented from '../../lib/ui/Segmented.svelte';
  import Group from './Group.svelte';
  import Row from './Row.svelte';
  import { listSessions } from './sessions';

  const s = $derived(settingsStore.view);
  const off = $derived(!settingsStore.ready);

  const whenOptions: { value: CaptureWhen; label: string }[] = [
    { value: 'always', label: 'Always' },
    { value: 'games_only', label: 'Only in games' },
  ];
</script>

<Group>
  <Row
    label="When to record"
    help="Only in games records while a detected game is active."
    paths={['capture.when']}
    keywords={whenOptions.map((o) => o.label)}
  >
    {#snippet children()}
      <Segmented
        options={whenOptions}
        value={s.capture.when}
        label="When to record"
        disabled={off}
        onchange={(v) => settingsStore.change((x) => (x.capture.when = v))}
      />
    {/snippet}
  </Row>
  <Row label={SETTINGS_LABEL} help={SETTINGS_HELP} keywords={SETTINGS_KEYWORDS}>
    {#snippet children(id)}
      <Button aria-describedby={id} aria-haspopup="dialog" onclick={() => cards.show('fullscreen-fix')}>{FIX_ACTION}</Button>
    {/snippet}
  </Row>
</Group>

<Group title="Game detection overrides" note="Yoink detects most games automatically. Add overrides below if needed.">
  <Row label="Always a game" help="Apps to always treat as games." paths={['games.always']} keywords={['Add app', 'exe', 'detection']}>
    {#snippet children(id)}
      <AppList
        apps={s.games.always}
        label="Always a game"
        aria-labelledby={id}
        sessions={listSessions}
        disabled={off}
        onchange={(apps) => settingsStore.change((x) => (x.games.always = apps))}
      />
    {/snippet}
  </Row>
  <Row label="Never a game" help="Apps to ignore during game detection." paths={['games.never']} keywords={['Add app', 'exe', 'detection']}>
    {#snippet children(id)}
      <AppList
        apps={s.games.never}
        label="Never a game"
        aria-labelledby={id}
        sessions={listSessions}
        disabled={off}
        onchange={(apps) => settingsStore.change((x) => (x.games.never = apps))}
      />
    {/snippet}
  </Row>
</Group>
