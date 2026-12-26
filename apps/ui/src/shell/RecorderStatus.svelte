<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!-- The recorder status control at the right of the top bar (ui-spec 4.1). -->
<script lang="ts">
  import type { ConnectionInfo, RecorderStatus } from '../lib/api/types';
  import { formatSeconds, formatVideoMode } from '../lib/format';
  import { pictureHidden, SOUND_ONLY_WORD } from '../lib/fullscreen';
  import { recorder, recorderView, type RecorderView } from '../lib/stores/recorder.svelte';
  import StatusPopover from './StatusPopover.svelte';

  interface Props {
    /** Overrides for the gallery; the live recorder state otherwise. */
    connection?: ConnectionInfo | undefined;
    status?: RecorderStatus | null | undefined;
    /** Gallery only: forced visual state of the button. */
    'data-state'?: string | undefined;
  }

  let { connection, status, 'data-state': dataState }: Props = $props();

  const conn = $derived(connection ?? recorder.connection);
  const stat = $derived(status === undefined ? recorder.status : status);
  const view: RecorderView = $derived(recorderView(conn, stat));

  const DOTS: Record<RecorderView, { tone: string; ring: boolean }> = {
    buffering: { tone: 'ok', ring: false },
    game: { tone: 'ok', ring: false },
    paused: { tone: 'muted', ring: true },
    waiting: { tone: 'warn', ring: true },
    starting: { tone: 'muted', ring: false },
    error: { tone: 'err', ring: false },
    nodaemon: { tone: 'muted', ring: true },
  };

  /** A game has the screen to itself: recording sound only (D-59). */
  const soundOnly = $derived(pictureHidden(stat) && (view === 'buffering' || view === 'game'));

  const word = $derived.by(() => {
    if (soundOnly) return SOUND_ONLY_WORD;
    switch (view) {
      case 'buffering':
        return 'Recording';
      case 'game':
        return stat?.game?.name ?? 'Recording';
      case 'paused':
        return 'Paused';
      case 'waiting':
        return 'Waiting for a game';
      case 'starting':
        return 'Starting';
      case 'error':
        return 'Recorder error';
      case 'nodaemon':
        return 'Recorder not running';
    }
  });

  const details = $derived.by(() => {
    if ((view !== 'buffering' && view !== 'game') || !stat) return '';
    const parts = [formatSeconds(stat.buffer.seconds)];
    if (stat.video) parts.push(formatVideoMode(stat.video.height, stat.video.fps));
    return parts.join(' · ');
  });

  const dot = $derived(soundOnly ? { tone: 'warn', ring: false } : DOTS[view]);
  let open = $state(false);
  let button: HTMLButtonElement | undefined = $state();
</script>

<button
  type="button"
  class="pill"
  bind:this={button}
  aria-haspopup="dialog"
  aria-expanded={open}
  data-state={dataState}
  onclick={() => (open = !open)}
>
  <span class={['dot', dot.tone, { ring: dot.ring }]} aria-hidden="true"></span>
  <span class={['word label', { 'warn-word': soundOnly }]}>{word}</span>
  {#if details}<span class="details num">{details}</span>{/if}
</button>

<StatusPopover bind:open anchor={button} connection={conn} status={stat} />

<style>
  /* A 36 px pill (ui-spec 4.1): the dot, the state word, the details. */
  .pill {
    display: inline-flex;
    align-items: center;
    gap: var(--s-8);
    height: var(--status-h);
    max-width: 100%;
    padding: 0 var(--status-pad-r) 0 var(--status-pad-l);
    border: 0;
    border-radius: var(--r-pill);
    background: var(--bg-1);
    color: var(--fg-0);
    white-space: nowrap;
    transition: background-color var(--t-fast) var(--ease);
  }

  .pill:hover,
  .pill[data-state~='hover'],
  .pill[aria-expanded='true'] {
    background: var(--bg-2);
  }

  /* A 10 px dot with a 4 px halo of its color at 18 % (a box-shadow, never animated); hollow
     states are a 2 px ring without a halo. */
  .dot {
    width: var(--status-dot);
    height: var(--status-dot);
    /* Room for the halo before the word. */
    margin-right: var(--status-halo);
    border-radius: var(--r-pill);
    flex: none;
    background: var(--dot);
    box-shadow: 0 0 0 var(--status-halo) color-mix(in srgb, var(--dot) var(--halo), transparent);
  }

  .ring {
    background: transparent;
    border: var(--status-dot-ring) solid var(--dot);
    box-shadow: none;
  }

  .ok {
    --dot: var(--ok);
  }

  .warn {
    --dot: var(--warn);
  }

  .err {
    --dot: var(--err);
  }

  .muted {
    --dot: var(--fg-2);
  }

  .word {
    max-width: var(--status-word-max);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .warn-word {
    color: var(--warn);
  }

  .details {
    font-weight: var(--fw-medium);
    color: var(--fg-1);
  }
</style>
