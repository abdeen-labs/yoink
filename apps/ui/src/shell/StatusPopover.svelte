<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  The recorder status popover (ui-spec 4.1). Subscribes to `stats` and `meters` only while open;
  meter values go straight to the DOM through Meter.set().
-->
<script lang="ts">
  import { tick } from 'svelte';
  import { backend, BackendError } from '../lib/api';
  import type { ConnectionInfo, Meters, RecorderStatus, Stats, TrackRole } from '../lib/api/types';
  import {
    formatBytes,
    formatBytesOf,
    formatDuration,
    formatMs,
    formatPercent,
    formatSeconds,
  } from '../lib/format';
  import { FIX_ACTION, pictureHidden, soundOnlySentence } from '../lib/fullscreen';
  import { cards } from '../lib/stores/cards.svelte';
  import { recorder, recorderView } from '../lib/stores/recorder.svelte';
  import Badge from '../lib/ui/Badge.svelte';
  import Buddy from '../lib/ui/Buddy.svelte';
  import Button from '../lib/ui/Button.svelte';
  import InlineStatus, { type StatusMessage } from '../lib/ui/InlineStatus.svelte';
  import Keys from '../lib/ui/Keys.svelte';
  import Meter from '../lib/ui/Meter.svelte';
  import Popover from '../lib/ui/Popover.svelte';
  import type { Anchor } from '../lib/ui/floating';

  interface Props {
    open?: boolean;
    anchor: Anchor | undefined;
    connection: ConnectionInfo;
    status: RecorderStatus | null;
  }

  let { open = $bindable(false), anchor, connection, status }: Props = $props();

  const view = $derived(recorderView(connection, status));
  const connected = $derived(connection.connected);
  const buffering = $derived(view === 'buffering' || view === 'game');
  const paused = $derived(view === 'paused');
  /** A game has the screen to itself: recording sound only (D-59). */
  const soundOnly = $derived(buffering && pictureHidden(status));

  const TRACKS: readonly { role: TrackRole; name: string }[] = [
    { role: 'game', name: 'Game' },
    { role: 'comms', name: 'Comms' },
    { role: 'mic', name: 'Mic' },
  ];

  const PAUSE_REASONS = {
    user: 'Paused. Nothing is being recorded.',
    locked: 'Paused while the session is locked.',
    sleep: 'Paused while the computer sleeps.',
  } as const;

  const sentence = $derived.by(() => {
    const seconds = status?.buffer.seconds ?? 30;
    if (soundOnly) return soundOnlySentence(status?.game?.name);
    switch (view) {
      case 'buffering':
        return `Recording the last ${seconds} seconds.`;
      case 'game':
        return `Recording the last ${seconds} seconds of ${status?.game?.name ?? 'the game'}.`;
      case 'paused':
        return PAUSE_REASONS[status?.paused_reason ?? 'user'];
      case 'waiting':
        return 'Waiting for a game. Recording starts when one is detected.';
      case 'starting':
        return 'The recorder is starting.';
      case 'error':
        return status?.error?.message || 'The recorder stopped because of an error.';
      case 'nodaemon':
        return 'The recorder is not running.';
    }
  });

  const warnings = $derived.by(() => {
    const out: string[] = [];
    for (const w of status?.warnings ?? []) {
      if (w === 'hotkey_unregistered') {
        out.push(`The hotkey ${status?.hotkey.combo ?? ''} is in use by another app.`);
      } else if (w === 'game_elevated') {
        out.push('The game runs as administrator, so the hotkey may not reach it.');
      }
    }
    return out;
  });

  let stats: Stats | null = $state(null);
  // Meter instances: written to from the meters event, never rendered from.
  const meters: Partial<Record<TrackRole, Meter>> = $state({});
  let action: StatusMessage | null = $state(null);
  let busy = $state(false);

  // Live data only while the popover is open and the daemon is there.
  $effect(() => {
    if (!open || !connected) return;
    let alive = true;
    const offStats = backend.on('stats', (s) => (stats = s));
    const offMeters = backend.on('meters', (m: Meters) => {
      for (const t of TRACKS) meters[t.role]?.set(Math.max(m[t.role][0], m[t.role][1]));
    });
    const release = backend.subscribe(['stats', 'meters']);
    backend.request('stats.get').then(
      (s) => {
        if (alive) stats = s;
      },
      () => {},
    );
    return () => {
      alive = false;
      offStats();
      offMeters();
      release();
      for (const t of TRACKS) meters[t.role]?.reset();
    };
  });

  // A closed popover starts fresh next time.
  $effect(() => {
    if (!open) {
      action = null;
      stats = null;
    }
  });

  // The fix steps open as a card over the window; the popover makes room for it first, so
  // focus comes back to the status pill when the card closes.
  async function showFix() {
    open = false;
    if (anchor instanceof HTMLElement) anchor.focus({ preventScroll: true });
    await tick();
    cards.show('fullscreen-fix');
  }

  async function run(task: () => Promise<StatusMessage | null>) {
    if (busy) return;
    busy = true;
    try {
      action = await task();
    } catch (e) {
      action = { tone: 'err', text: e instanceof Error ? e.message : String(e), transient: true };
    } finally {
      busy = false;
    }
  }

  const saveReplay = () =>
    run(async () => {
      try {
        const saved = await backend.request('clip.save', {});
        return {
          tone: 'ok',
          text: `Saved ${formatDuration(saved.duration_s)} · ${formatBytes(saved.bytes)}`,
          transient: true,
        };
      } catch (e) {
        return { tone: 'err', text: BackendError.from(e).message, transient: true };
      }
    });

  const togglePause = () =>
    run(async () => {
      const next = await backend.request('buffer.set_paused', { paused: !paused });
      recorder.setStatus(next);
      return null;
    });

  const retry = () =>
    run(async () => {
      const next = await backend.request('buffer.set_paused', { paused: false });
      recorder.setStatus(next);
      return null;
    });

  const startRecorder = () =>
    run(async () => {
      await backend.startDaemon();
      return { tone: 'ok', text: 'Starting the recorder', transient: true };
    });

  const dash = '–';
  const rows = $derived.by(() => {
    const s = stats;
    const buf = status?.buffer;
    return [
      { label: 'CPU', value: s ? formatPercent(s.cpu_total_percent) : dash },
      { label: 'Memory', value: s ? formatBytes(s.working_set_bytes) : dash },
      {
        label: 'Replay memory',
        value: buf ? formatBytesOf(s?.ring_bytes ?? buf.bytes, buf.max_bytes) : dash,
      },
      { label: 'GPU encode', value: s ? formatPercent(s.gpu_encode_percent) : dash },
      {
        label: 'Encode time',
        value: s ? `${formatMs(s.encode_ms_avg)} avg · ${s.encode_ms_max.toFixed(1)} max` : dash,
      },
      { label: 'Dropped frames', value: s ? String(s.frames_dropped) : dash },
    ];
  });
</script>

<Popover bind:open {anchor} placement="bottom-end" label="Recorder status">
  <div class="panel">
    <section class="head">
      {#if view === 'error' || view === 'nodaemon'}
        <div class="with-buddy">
          <Buddy pose={view === 'error' ? 'oops' : 'sleepy'} size="var(--buddy-s)" />
          <p class="sentence body">{sentence}</p>
        </div>
      {:else}
        <p class="sentence body">{sentence}</p>
      {/if}
      {#if soundOnly}
        <div class="fix"><Button variant="ghost" aria-haspopup="dialog" onclick={showFix}>{FIX_ACTION}</Button></div>
      {/if}
      {#each warnings as w (w)}
        <p class="warning small">{w}</p>
      {/each}
      {#if view === 'error'}
        <div class="actions"><Button disabled={busy} onclick={retry}>Retry</Button></div>
      {:else if view === 'nodaemon'}
        <div class="actions">
          <Button variant="primary" disabled={busy} onclick={startRecorder}>Start recorder</Button>
        </div>
      {/if}
      {#if !connected}<InlineStatus message={action} />{/if}
    </section>

    {#if connected}
      <section class="readout">
        <dl>
          {#each rows as r (r.label)}
            <dt class="small">{r.label}</dt>
            <dd class="num">{r.value}</dd>
          {/each}
        </dl>
      </section>

      <section class="tracks" aria-label="Audio tracks">
        {#each TRACKS as t (t.role)}
          {const track = $derived(status?.audio[t.role])}
          <div class="track">
            <Badge track={t.role} small />
            <span class="name label">{t.name}</span>
            <span class="source small">
              {track ? (track.enabled ? track.description || 'No source' : 'Off') : dash}
            </span>
            <span class="meter"><Meter bind:this={meters[t.role]} tone={t.role} label="{t.name} level" /></span>
          </div>
        {/each}
      </section>

      <section class="footer">
        <div class="buttons">
          <Button disabled={!buffering || busy} onclick={saveReplay}>
            Save replay
            {#if status?.hotkey.combo}<Keys combo={status.hotkey.combo} />{/if}
          </Button>
          <Button disabled={busy || !(buffering || paused || view === 'waiting')} onclick={togglePause}>
            {paused ? 'Resume' : 'Pause'}
          </Button>
        </div>
        <InlineStatus message={action} />
      </section>
    {/if}
  </div>
</Popover>

<style>
  /* With the fix steps open the panel can be taller than the window: it scrolls then, so the
     buttons at its end stay in reach. */
  .panel {
    width: calc(var(--status-popover-w) - 2 * var(--s-8) - 2 * var(--hairline));
  }

  /* The ghost button's text lines up with the sentence above it. */
  .fix {
    display: flex;
    margin-left: calc(var(--s-8) * -1);
  }

  section {
    padding: var(--s-8);
  }

  section + section {
    border-top: var(--hairline) solid var(--line-1);
  }

  .head {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
  }

  .with-buddy {
    display: flex;
    align-items: center;
    gap: var(--s-12);
  }

  .warning {
    color: var(--warn);
  }

  .actions {
    display: flex;
  }

  dl {
    display: grid;
    grid-template-columns: 1fr auto;
    column-gap: var(--s-16);
    margin: 0;
  }

  dt {
    color: var(--fg-1);
    align-self: center;
  }

  dd {
    margin: 0;
    text-align: right;
    color: var(--fg-0);
    white-space: nowrap;
  }

  .tracks {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }

  .track {
    display: flex;
    align-items: center;
    gap: var(--s-8);
    min-height: var(--target-min);
  }

  .name {
    flex: none;
  }

  .source {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--fg-1);
  }

  .meter {
    display: flex;
    width: var(--status-meter-w);
    flex: none;
  }

  .footer {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
  }

  .buttons {
    display: flex;
    gap: var(--s-8);
  }
</style>
