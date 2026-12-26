<!-- SPDX-License-Identifier: MPL-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Development-only component gallery (open the dev build at #gallery). Every component in every
  variant and state on the real backgrounds, the type roles, the icons and the color tokens,
  for review against docs/ui-spec.md. Not linked from the product and not in production builds.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import type { ConnectionInfo, RecorderStatus } from '../lib/api/types';
  import { statusFixture, type MockScenario } from '../lib/api/mock';
  import { updateFixture } from '../lib/api/mock-update';
  import type { UpdateStatus } from '../lib/api/types';
  import { aboutState } from '../lib/update-format';
  import { backend } from '../lib/api';
  import type { ClipEntry, FilmstripInfo } from '../lib/api/types';
  import ClipCell from './clips/ClipCell.svelte';
  import DayHeader from './clips/DayHeader.svelte';
  import SelectionBar from './clips/SelectionBar.svelte';
  import { CANDY_TOKENS, gameColor } from '../lib/game-color';
  import AppList from '../lib/ui/AppList.svelte';
  import GameDot from '../lib/ui/GameDot.svelte';
  import HotkeyField, { type HotkeyCheck } from '../lib/ui/HotkeyField.svelte';
  import ReadoutTable from '../lib/ui/ReadoutTable.svelte';
  import SettingRow from '../lib/ui/SettingRow.svelte';
  import { dbValueText, formatDayHeader, formatDb } from '../lib/format';
  import { iconNames } from '../lib/icons';
  import Badge from '../lib/ui/Badge.svelte';
  import Buddy from '../lib/ui/Buddy.svelte';
  import Button from '../lib/ui/Button.svelte';
  import { cards } from '../lib/stores/cards.svelte';
  import Checkbox from '../lib/ui/Checkbox.svelte';
  import Chip from '../lib/ui/Chip.svelte';
  import Confetti from '../lib/ui/Confetti.svelte';
  import Icon from '../lib/ui/Icon.svelte';
  import InlineStatus, { type StatusMessage } from '../lib/ui/InlineStatus.svelte';
  import Keycap from '../lib/ui/Keycap.svelte';
  import Keys from '../lib/ui/Keys.svelte';
  import Mark from '../lib/ui/Mark.svelte';
  import Menu from '../lib/ui/Menu.svelte';
  import Meter from '../lib/ui/Meter.svelte';
  import NoticeBar from '../lib/ui/NoticeBar.svelte';
  import NumberField from '../lib/ui/NumberField.svelte';
  import Popover from '../lib/ui/Popover.svelte';
  import Segmented from '../lib/ui/Segmented.svelte';
  import Select from '../lib/ui/Select.svelte';
  import Slider, { piecewiseScale } from '../lib/ui/Slider.svelte';
  import Spark from '../lib/ui/Spark.svelte';
  import Sticker from '../lib/ui/Sticker.svelte';
  import TextField from '../lib/ui/TextField.svelte';
  import Toggle from '../lib/ui/Toggle.svelte';
  import RecorderStatusButton from '../shell/RecorderStatus.svelte';
  import TopBar from '../shell/TopBar.svelte';
  import UpdateButton from '../shell/UpdateButton.svelte';
  import UpdateCard from '../shell/UpdateCard.svelte';
  import WindowControls from '../shell/WindowControls.svelte';

  const COLORS = [
    ['--bg-0', 'Window background, the timeline well'],
    ['--bg-1', 'Cards and panels, the tab capsule, thumbnails before load'],
    ['--bg-2', 'Controls at rest, tiles, popovers and menus'],
    ['--bg-3', 'Hover, the current tab, the chosen segment'],
    ['--bg-4', 'Pressed, slider and meter tracks, toggle off'],
    ['--bg-video', 'Behind the video (letterbox)'],
    ['--line-1', 'Hairlines inside cards'],
    ['--line-2', 'Control borders, popover border'],
    ['--fg-0', 'Primary text, playhead'],
    ['--fg-1', 'Secondary text'],
    ['--fg-2', 'Captions, ruler labels, hints, meta lines'],
    ['--fg-3', 'Disabled text, muted waveform'],
    ['--accent', 'Primary, on, selected, trim, the mark'],
    ['--accent-hover', ''],
    ['--accent-press', ''],
    ['--accent-lip', 'The lip under accent-filled buttons'],
    ['--accent-ink', 'Text and icons on accent, the buddy\'s face'],
    ['--accent-soft', 'Selected tile, loop and solo when on'],
    ['--ok', 'Recording dot, success'],
    ['--warn', 'Warnings, mute-on'],
    ['--err', 'Errors, clipping'],
    ['--ok-soft', 'Banner and badge backgrounds'],
    ['--warn-soft', ''],
    ['--err-soft', ''],
    ['--candy-1', 'Pink'],
    ['--candy-2', 'Mint'],
    ['--candy-3', 'Sky'],
    ['--candy-4', 'Lilac'],
    ['--candy-5', 'Peach'],
    ['--candy-6', 'Lime'],
    ['--track-game', 'Game lane (--candy-2)'],
    ['--track-comms', 'Comms lane (--candy-3)'],
    ['--track-mic', 'Mic lane (--candy-1)'],
    ['--scrim', 'Trimmed-out region overlay'],
    ['--dim', 'Duration pill on a thumbnail'],
    ['--selection', 'Selected text'],
  ] as const;

  // Updates (4.3): the card in each state, from the mock's fixtures.
  const updateAvailable = updateFixture('available');
  const UPDATE_CARDS: readonly { name: string; status: UpdateStatus; refused?: string }[] = [
    { name: 'installed copy', status: updateAvailable },
    { name: 'portable copy', status: updateFixture('portable') },
    {
      name: 'downloading',
      status: { ...updateAvailable, phase: 'downloading', progress: { received: 12_400_000, total: 34_000_000 } },
    },
    {
      name: 'downloading, size not known',
      status: { ...updateAvailable, phase: 'downloading', progress: { received: 12_400_000, total: null } },
    },
    { name: 'installing', status: { ...updateAvailable, phase: 'installing' } },
    {
      name: 'failed',
      status: { ...updateAvailable, error: 'The download stopped halfway. Check the connection and try again.' },
    },
    { name: 'refused (an export is running)', status: updateAvailable, refused: 'An export is running. Update when it has finished.' },
    {
      name: 'no notes',
      status: { ...updateAvailable, available: updateAvailable.available ? { ...updateAvailable.available, notes: '' } : null },
    },
  ];
  // Settings, About: the line beside the version in each state.
  const ABOUT_CASES: readonly { name: string; status: UpdateStatus }[] = [
    { name: 'up to date', status: { ...updateFixture('uptodate'), checked_at: new Date().toISOString() } },
    { name: 'checking', status: { ...updateFixture('uptodate'), phase: 'checking' } },
    { name: 'available', status: updateAvailable },
    { name: 'failed', status: { ...updateFixture('uptodate'), error: 'The check failed: GitHub could not be reached.' } },
    { name: 'never checked', status: updateFixture('never') },
    { name: 'does not check', status: updateFixture('off') },
  ];

  // Library cells (5.2): one clip in each state. Images come from the mock (canvas rectangles).
  const galleryNow = Date.now();
  const demoClip: ClipEntry = {
    path: 'C:\\Users\\me\\Videos\\Yoink\\Counter-Strike 2\\Counter-Strike 2 2026-12-17 21-04-33.mp4',
    file_name: 'Counter-Strike 2 2026-12-17 21-04-33.mp4',
    clip_id: 'gallery-clip',
    title: 'Counter-Strike 2',
    game: 'Counter-Strike 2',
    custom_name: false,
    created_ms: galleryNow,
    duration_s: 30.6,
    bytes: 76_543_210,
    width: 1920,
    height: 1080,
    fps: 60,
    audio_tracks: ['Game', 'Comms', 'Mic'],
    readable: true,
    picture_frozen: false,
    thumb: null,
    strip: null,
  };
  const demoFrozen: ClipEntry = { ...demoClip, title: 'Geometry Dash', game: 'Geometry Dash', picture_frozen: true };
  const demoCustom: ClipEntry = { ...demoClip, title: 'Ace on Mirage', file_name: 'Ace on Mirage.mp4', custom_name: true };
  const demoUnreadable: ClipEntry = {
    ...demoClip,
    title: 'broken recording.mp4',
    file_name: 'broken recording.mp4',
    game: null,
    custom_name: true,
    duration_s: 0,
    readable: false,
  };
  const demoThumb = 'mock-thumb:gallery-clip';
  const backendUrl = (path: string) => backend.fileUrl(path);
  const demoStrip: FilmstripInfo = {
    path: 'mock-strip:gallery-clip:30',
    tiles: 30,
    tile_width: 128,
    tile_height: 72,
    interval_s: 1.02,
  };
  const demoDesktop: ClipEntry = { ...demoClip, title: 'Desktop', game: null };
  const demoDesktopCustom: ClipEntry = { ...demoDesktop, title: 'Tutorial bit', file_name: 'Tutorial bit.mp4', custom_name: true };
  const DAY_MS = 86_400_000;
  const dayHeaders: [string, number][] = [
    [formatDayHeader(galleryNow, galleryNow), 3],
    [formatDayHeader(galleryNow - DAY_MS, galleryNow), 12],
    [formatDayHeader(galleryNow - 3 * DAY_MS, galleryNow), 1],
    [formatDayHeader(new Date(new Date(galleryNow).getFullYear() - 1, 11, 14).getTime(), galleryNow), 128],
  ];
  // Game dots (2.1): for each candy color in order the first of these names that gets it, then
  // the desktop and an unknown game.
  const DOT_CANDIDATES = [
    'Counter-Strike 2',
    'Valorant',
    'Apex Legends',
    'Dota 2',
    'Hades II',
    'Halo Infinite',
    'Rocket League',
    'Deadlock',
    'Portal 2',
    'Celeste',
  ];
  const dotGames: (string | null)[] = [
    ...CANDY_TOKENS.flatMap((token) => DOT_CANDIDATES.filter((g) => gameColor(g) === token).slice(0, 1)),
    'Desktop',
    null,
  ];

  // Settings pieces (8): plain props, no store and no backend.
  const READOUT = [
    { label: 'Encoder', value: 'NVIDIA H.264 (NVENC)' },
    { label: 'Capture', value: '1920 x 1080 at 60 fps' },
    { label: 'Dropped frames', value: '0 of 1834' },
    { label: 'Replay memory', value: '214 MB' },
  ] as const;
  let hotkey = $state('Alt+S');
  let noHotkey = $state('');
  let hotkeyMessage: string | null = $state(null);
  // Takes any combination with a modifier, or a function key alone.
  async function checkHotkey(text: string): Promise<HotkeyCheck> {
    const parts = text.split('+');
    const key = (parts.pop() ?? '').replace(/^Key|^Digit/, '');
    if (parts.length === 0 && !/^F\d+$/.test(key)) return { ok: false, message: 'Add Ctrl, Alt or Shift' };
    return { ok: true, canonical: [...parts, key].join('+') };
  }
  let gameApps = $state(['cs2.exe', 'valorant.exe']);
  async function demoSessions() {
    return [
      { exe: 'discord.exe', name: 'Discord' },
      { exe: 'spotify.exe', name: 'Spotify' },
      { exe: 'cs2.exe', name: 'Counter-Strike 2' },
    ];
  }

  const TYPE_ROLES = [
    ['micro', '11 / 14 · 700 · round', 'Discord  M  S'],
    ['caption', '12 / 16 · 700 · --fg-2', 'Section label'],
    ['small', '12 / 16 · 500', 'Secondary lines and help text'],
    ['body', '14 / 20 · 500', 'Press Alt S to save the last 30 seconds. C:\\Clips -> D:\\Exports'],
    ['label', '14 / 20 · 700 · round', 'Control labels, buttons, lane names'],
    ['title-s', '18 / 24 · 800 · round', 'Today'],
    ['title', '24 / 32 · 800 · round', 'Settings'],
    ['display', '32 / 40 · 900 · round', 'Nothing yoinked yet'],
    ['num-s', '12 / 16 · 600 · tabular', '0:30  -12.0 dB  76 MB'],
    ['num', '14 / 20 · 600 · tabular', '00:12.34 / 00:30.60  1111 8888'],
    ['mono-s', '11 / 16 · 400 · monospaced, FFmpeg log only', 'frame= 1834 fps=412 q=-1.0 size=19MiB -> done'],
  ] as const;

  const VARIANTS = ['secondary', 'primary', 'ghost', 'danger'] as const;
  const STATES = [
    ['rest', undefined],
    ['hover', 'hover'],
    ['pressed', 'active'],
    ['focused', 'focus'],
  ] as const;

  const RECORDER_STATES: readonly { scenario: MockScenario; name: string }[] = [
    { scenario: 'buffering', name: 'Recording' },
    { scenario: 'game', name: 'Recording, game known' },
    { scenario: 'sound-only', name: 'Sound only (a game has the screen to itself)' },
    { scenario: 'paused', name: 'Paused' },
    { scenario: 'waiting', name: 'Waiting for a game' },
    { scenario: 'starting', name: 'Starting' },
    { scenario: 'error', name: 'Error' },
    { scenario: 'nodaemon', name: 'No daemon' },
  ];
  // Window controls (4.2): every button of a group in the same forced state.
  const WINDOW_CONTROL_CASES = [
    { name: 'normal', demo: { maximized: false } },
    { name: 'maximized (Restore)', demo: { maximized: true } },
    { name: 'hover', demo: { maximized: false, state: 'hover' } },
    { name: 'pressed', demo: { maximized: false, state: 'active' } },
    { name: 'focused', demo: { maximized: false, state: 'focus' } },
  ] as const;

  const connected: ConnectionInfo ={ connected: true, daemon_version: '0.1.0', profile: 'mock' };
  const offline: ConnectionInfo = { connected: false };
  const recorderCases = RECORDER_STATES.map((r) => ({
    ...r,
    status: statusFixture(r.scenario) as RecorderStatus | null,
    connection: r.scenario === 'nodaemon' ? offline : connected,
  }));

  let values: Record<string, string> = $state({});

  // Control state for the interactive examples.
  let seg = $state<'15' | '30' | '60' | '120' | '300'>('30');
  let seg2 = $state<'always' | 'games'>('always');
  let on = $state(true);
  let off = $state(false);
  let checked = $state(true);
  let unchecked = $state(false);
  let res = $state('1080p');
  let text = $state('Counter-Strike 2');
  let empty = $state('');
  let seconds = $state(30);
  let megabytes = $state(20);
  let gain = $state(3.5);
  let bitrate = $state(20);
  let chips = $state(['discord.exe', 'teamspeak.exe', 'mumble.exe']);
  let popoverOpen = $state(false);
  let popoverAnchor: HTMLButtonElement | undefined = $state();
  let menuOpen = $state(false);
  let menuAnchor: HTMLButtonElement | undefined = $state();
  let lastMenu = $state('');
  let status: StatusMessage | null = $state(null);
  let confetti: Confetti | undefined = $state();
  let galleryMark: Mark | undefined = $state();
  let topBar: TopBar | undefined = $state();
  let compactGain = $state(0);
  const POSES = ['hello', 'yay', 'oops', 'sleepy'] as const;
  const MARK_SIZES = [
    ['16 px', 'var(--mark-s)'],
    ['24 px', 'var(--brand-mark)'],
    ['32 px', 'var(--buddy-s)'],
    ['48 px', 'var(--buddy-m)'],
  ] as const;
  const LANES = [
    ['game', 'var(--track-game)'],
    ['comms', 'var(--track-comms)'],
    ['mic', 'var(--track-mic)'],
  ] as const;

  function popMarks() {
    galleryMark?.pop();
    topBar?.popMark();
  }

  const gainScale = piecewiseScale([
    [0, -60],
    [0.25, -30],
    [0.5, -12],
    [0.75, 0],
    [1, 12],
  ]);
  const gainFormat = (v: number) => formatDb(v, -60).replace(' dB', '');
  const gainParse = (t: string): number | null => {
    const s = t.replace('dB', '').trim();
    if (s === '-∞' || s.toLowerCase() === '-inf') return -60;
    const n = parseFloat(s);
    return Number.isNaN(n) ? null : n;
  };

  // Meters: static levels, plus a short animation on request (stops by itself).
  const meterH: Partial<Record<string, Meter>> = $state({});
  const meterV: Partial<Record<string, Meter>> = $state({});
  const LEVELS: Record<string, number> = { game: -12, comms: -30, mic: -0.5, neutral: -45 };
  let animating = $state(false);

  function setStatic() {
    for (const [k, db] of Object.entries(LEVELS)) {
      meterH[k]?.set(db);
      meterV[k]?.set(db);
    }
  }

  function animate() {
    if (animating) return;
    animating = true;
    const start = performance.now();
    const step = (now: number) => {
      const t = (now - start) / 1000;
      for (const [k, base] of Object.entries(LEVELS)) {
        const db = Math.min(0, base + Math.sin(t * 5 + base) * 8 - (t > 2 ? (t - 2) * 30 : 0));
        meterH[k]?.set(db);
        meterV[k]?.set(db);
      }
      if (t < 3) requestAnimationFrame(step);
      else {
        animating = false;
        setStatic();
      }
    };
    requestAnimationFrame(step);
  }

  onMount(() => {
    const css = getComputedStyle(document.documentElement);
    const v: Record<string, string> = {};
    for (const [name] of COLORS) v[name] = css.getPropertyValue(name).trim();
    values = v;
    setStatic();
  });
</script>

<div class="gallery">
  <header class="intro">
    <h1 class="title">Component gallery</h1>
    <p class="body muted">
      Development builds only. Every component of docs/ui-spec.md section 3 in its variants and states, on
      <code class="num">--bg-0</code> (window) and <code class="num">--bg-1</code> (cards), the mark, the buddy and the
      confetti. Hover, pressed and focused are forced with <code class="num">data-state</code> so they can be compared
      side by side.
    </p>
  </header>

  <!-- Color -->
  <section>
    <h2 class="caption">Color tokens (2.1)</h2>
    <div class="swatches">
      {#each COLORS as [name, use] (name)}
        <div class="swatch">
          <span class="chip-color" style:background="var({name})"></span>
          <span class="num-s">{name}</span>
          <span class="num-s muted">{values[name] ?? ''}</span>
          {#if use}<span class="small muted">{use}</span>{/if}
        </div>
      {/each}
    </div>
  </section>

  <!-- Type -->
  <section>
    <h2 class="caption">Type roles (2.2)</h2>
    <div class="type-table">
      {#each TYPE_ROLES as [role, spec, sample] (role)}
        <span class="num-s muted">.{role}</span>
        <span class="small muted">{spec}</span>
        <span class={role}>{sample}</span>
      {/each}
    </div>
  </section>

  <!-- Icons -->
  <section>
    <h2 class="caption">Icons (2.4)</h2>
    <div class="icons">
      {#each iconNames as name (name)}
        <div class="icon-cell">
          <Icon {name} />
          <Button variant="ghost" icon={name} label={name} compact />
          <span class="num-s muted">{name}</span>
        </div>
      {/each}
    </div>
  </section>

  <!-- Mark, buddy, confetti -->
  <section>
    <h2 class="caption">The mark and the buddy (2.5)</h2>
    <div class="row">
      <span class="small muted row-label">mark</span>
      {#each MARK_SIZES as [name, size] (name)}
        <span class="figure"><Mark {size} /><span class="num-s muted">{name}</span></span>
      {/each}
      <span class="figure"><Mark size="var(--buddy-s)" color="var(--fg-2)" beam={false} /><span class="num-s muted">tray, paused</span></span>
    </div>
    <div class="row">
      <span class="small muted row-label">sparkle</span>
      <span class="figure"><Spark size="var(--confetti-spark)" color="var(--candy-1)" /><span class="num-s muted">confetti</span></span>
      <span class="figure"><Spark size="var(--progress-mark)" /><span class="num-s muted">rider</span></span>
      <span class="figure placeholder"><Spark size="var(--buddy-s)" color="var(--bg-3)" /></span>
      <span class="num-s muted">placeholder</span>
    </div>
    <div class="row">
      <span class="small muted row-label">mark pop</span>
      <Mark bind:this={galleryMark} size="var(--buddy-m)" />
      <Button onclick={popMarks}>Pop the mark</Button>
      <span class="small muted">Pops this mark and the top bar's (at the bottom of the page), once.</span>
    </div>
    <div class="row">
      <span class="small muted row-label">buddy, 120 px</span>
      {#each POSES as pose (pose)}
        <span class="figure"><Buddy {pose} size="var(--buddy-l)" /><span class="num-s muted">{pose}</span></span>
      {/each}
    </div>
    <div class="row">
      <span class="small muted row-label">buddy, 32 px</span>
      {#each POSES as pose (pose)}
        <span class="figure"><Buddy {pose} size="var(--buddy-s)" /><span class="num-s muted">{pose}</span></span>
      {/each}
    </div>
    <div class="row">
      <span class="small muted row-label">confetti</span>
      <span class="figure confetti-stage">
        <Buddy pose="yay" size="var(--buddy-m)" />
        <span class="confetti-origin"><Confetti bind:this={confetti} /></span>
      </span>
      <Button variant="primary" icon="sparkle" onclick={() => confetti?.fire()}>Throw confetti</Button>
      <span class="small muted">Fourteen pieces, once; nothing under reduced motion.</span>
    </div>
  </section>

  <!-- Buttons -->
  <section>
    <h2 class="caption">Button</h2>
    {#each ['bg-0', 'bg-1'] as bg (bg)}
      <div class="surface {bg}">
        <span class="num-s muted surface-label">--{bg}</span>
        <div class="matrix">
          <span></span>
          {#each STATES as [label] (label)}<span class="small muted">{label}</span>{/each}
          <span class="small muted">disabled</span>
          {#each VARIANTS as variant (variant)}
            <span class="small muted">{variant}</span>
            {#each STATES as [label, state] (label)}
              <span><Button {variant} data-state={state}>{variant === 'danger' ? 'Delete' : 'Save replay'}</Button></span>
            {/each}
            <span><Button {variant} disabled>{variant === 'danger' ? 'Delete' : 'Save replay'}</Button></span>
          {/each}
        </div>
      </div>
    {/each}
    <div class="row">
      <span class="small muted row-label">large</span>
      <Button large variant="primary" icon="sparkle">Export</Button>
      <Button large variant="primary" data-state="hover">Export</Button>
      <Button large variant="primary" data-state="active">Export</Button>
      <Button large>Cancel</Button>
      <Button large data-state="active">Cancel</Button>
      <Button large variant="primary" disabled>Export</Button>
    </div>
    <div class="row">
      <span class="small muted row-label">icon only</span>
      <Button variant="ghost" icon="close" label="Close" />
      <Button variant="ghost" icon="more" label="More" />
      <Button variant="ghost" icon="search" label="Search" shortcut="Ctrl+F" />
      <Button icon="play" label="Play" shortcut="Space" />
      <Button variant="ghost" icon="loop" label="Loop" pressed={true} />
      <Button variant="ghost" icon="loop" label="Loop" pressed={false} />
      <Button variant="ghost" icon="close" label="Close" data-state="hover" />
      <Button variant="ghost" icon="close" label="Close" data-state="focus" />
      <Button variant="ghost" icon="close" label="Close" disabled />
      <Button variant="primary" icon="play" label="Play" />
    </div>
    <div class="row">
      <span class="small muted row-label">compact icon</span>
      <Button variant="ghost" icon="close" label="Close" compact />
      <Button icon="more" label="More" compact />
      <Button variant="ghost" icon="frame-back" label="Previous frame" compact data-state="hover" />
      <Button variant="ghost" icon="loop" label="Loop" compact pressed={true} />
      <Button variant="ghost" icon="trash" label="Delete" compact disabled />
    </div>
    <div class="row">
      <span class="small muted row-label">icon and text</span>
      <Button icon="chevron-left">Clips</Button>
      <Button icon="folder">Show in folder</Button>
      <Button variant="primary" icon="sparkle">Export…</Button>
      <Button variant="primary" icon="sparkle" pressed={true}>Export…</Button>
      <Button variant="danger" icon="trash">Delete</Button>
      <Button variant="ghost" icon="plus">Add app…</Button>
      <Button>Save replay <Keys combo="Alt+S" /></Button>
      <Button disabled>Save replay <Keys combo="Alt+S" /></Button>
    </div>
  </section>

  <!-- Segmented -->
  <section>
    <h2 class="caption">Segmented</h2>
    <div class="row">
      <span class="small muted row-label">rest</span>
      <Segmented
        label="Replay length"
        bind:value={seg}
        options={[
          { value: '15', label: '15 s' },
          { value: '30', label: '30 s' },
          { value: '60', label: '1 min' },
          { value: '120', label: '2 min' },
          { value: '300', label: '5 min' },
        ]}
      />
      <span class="num muted">{seg}</span>
    </div>
    <div class="row">
      <span class="small muted row-label">hover, focused</span>
      <Segmented
        label="When to record"
        bind:value={seg2}
        options={[
          { value: 'always', label: 'Always' },
          { value: 'games', label: 'Only in games' },
        ]}
        demo={{ index: 1, state: 'hover' }}
      />
      <Segmented
        label="When to record"
        bind:value={seg2}
        options={[
          { value: 'always', label: 'Always' },
          { value: 'games', label: 'Only in games' },
        ]}
        demo={{ index: 0, state: 'focus' }}
      />
    </div>
    <div class="row">
      <span class="small muted row-label">disabled</span>
      <Segmented
        label="Frame rate"
        value={60}
        disabled
        options={[
          { value: 30, label: '30' },
          { value: 60, label: '60' },
          { value: 120, label: '120' },
        ]}
      />
      <Segmented
        label="Capture"
        value="display"
        options={[
          { value: 'display', label: 'Display' },
          { value: 'window', label: 'Game window (experimental)', disabled: true },
        ]}
      />
    </div>
  </section>

  <!-- Toggle, Checkbox -->
  <section>
    <h2 class="caption">Toggle and Checkbox</h2>
    {#each ['bg-0', 'bg-1'] as bg (bg)}
      <div class="surface {bg} row">
        <span class="num-s muted row-label">--{bg}</span>
        <Toggle label="On" bind:checked={on} />
        <Toggle label="Off" bind:checked={off} />
        <Toggle label="Focused" checked={true} data-state="focus" />
        <Toggle label="Pressed on" checked={true} data-state="active" />
        <Toggle label="Pressed off" checked={false} data-state="active" />
        <Toggle label="Disabled on" checked={true} disabled />
        <Toggle label="Disabled off" checked={false} disabled />
        <span class="spacer-s"></span>
        <Checkbox bind:checked>Keep separate tracks</Checkbox>
        <Checkbox bind:checked={unchecked}>Copy the file to the clipboard</Checkbox>
        <Checkbox checked={true} data-state="focus">Focused</Checkbox>
        <Checkbox checked={true} disabled>Disabled</Checkbox>
        <Checkbox checked={false} disabled>Disabled</Checkbox>
      </div>
    {/each}
  </section>

  <!-- Fields -->
  <section>
    <h2 class="caption">Select, TextField, NumberField</h2>
    {#each ['bg-0', 'bg-1'] as bg (bg)}
      <div class="surface {bg}">
        <span class="num-s muted surface-label">--{bg}</span>
        <div class="fields">
          <span class="small muted">Select</span>
          <Select
            label="Resolution"
            bind:value={res}
            options={[
              { value: 'native', label: 'Native' },
              { value: '2160p', label: '2160p', disabled: true },
              { value: '1440p', label: '1440p' },
              { value: '1080p', label: '1080p' },
              { value: '720p', label: '720p' },
            ]}
          />
          <Select label="Hover" value="a" data-state="hover" options={[{ value: 'a', label: 'All games' }]} />
          <Select label="Focused" value="a" data-state="focus" options={[{ value: 'a', label: 'All games' }]} />
          <Select label="Disabled" value="a" disabled options={[{ value: 'a', label: 'Auto: NVIDIA H.264' }]} />

          <span class="small muted">TextField</span>
          <span class="cell"><TextField label="Search clips" icon="search" type="search" placeholder="Search clips" bind:value={empty} /></span>
          <span class="cell"><TextField label="Title" bind:value={text} /></span>
          <span class="cell"><TextField label="Focused" value="Focused" data-state="focus" /></span>
          <span class="cell"><TextField label="Disabled" value="Disabled" disabled /></span>

          <span class="small muted">compact</span>
          <span class="cell"><TextField label="Clip name" value="Ace on Mirage" compact /></span>
          <span class="w56"><NumberField label="Gain" value={-12} decimals={1} unit="dB" compact /></span>
          <span class="w64"><NumberField label="Custom size" value={25} unit="MB" compact /></span>
          <span class="w56"><NumberField label="Disabled" value={0} decimals={1} unit="dB" compact disabled /></span>

          <span class="small muted">NumberField</span>
          <span class="w96"><NumberField label="Replay length" bind:value={seconds} min={5} max={600} unit="s" /></span>
          <span class="w96"><NumberField label="Custom size" bind:value={megabytes} min={1} max={4000} unit="MB" /></span>
          <span class="w96">
            <NumberField
              label="Gain"
              bind:value={gain}
              min={-60}
              max={12}
              step={1}
              fineStep={0.1}
              decimals={1}
              unit="dB"
              format={gainFormat}
              parse={gainParse}
              valueText={(v) => dbValueText(v, -60)}
              data-state="focus"
            />
          </span>
          <span class="w96"><NumberField label="Disabled" value={20} unit="Mbps" disabled /></span>
        </div>
      </div>
    {/each}
  </section>

  <!-- Slider -->
  <section>
    <h2 class="caption">Slider</h2>
    <div class="sliders">
      <span class="small muted">linear, ticks</span>
      <span class="w240">
        <Slider label="Bitrate" bind:value={bitrate} min={2} max={150} step={1} ticks={[2, 20, 50, 100, 150]} />
      </span>
      <span class="num">{bitrate} Mbps</span>

      <span class="small muted">gain taper, 0 dB snap</span>
      <span class="w124">
        <Slider
          label="Game gain"
          bind:value={gain}
          min={-60}
          max={12}
          step={1}
          fineStep={0.1}
          pageStep={6}
          wheelStep={1}
          homeValue={0}
          resetValue={0}
          ticks={[0]}
          snaps={[0]}
          scale={gainScale}
          valueText={(v) => dbValueText(v, -60)}
        />
      </span>
      <span class="num">{formatDb(gain, -60)}</span>

      <span class="small muted">compact, lane fills</span>
      <span class="lane-sliders">
        {#each LANES as [lane, fill] (lane)}
          <span class="w124">
            <Slider
              label="{lane} gain"
              bind:value={compactGain}
              min={-60}
              max={12}
              step={1}
              fineStep={0.1}
              ticks={[0]}
              snaps={[0]}
              scale={gainScale}
              compact
              {fill}
              valueText={(v) => dbValueText(v, -60)}
            />
          </span>
        {/each}
      </span>
      <span class="num">{formatDb(compactGain, -60)}</span>

      <span class="small muted">hover</span>
      <span class="w240"><Slider label="Hover" value={60} min={0} max={100} data-state="hover" /></span>
      <span></span>

      <span class="small muted">focused</span>
      <span class="w240"><Slider label="Focused" value={40} min={0} max={100} data-state="focus" /></span>
      <span></span>

      <span class="small muted">disabled</span>
      <span class="w240"><Slider label="Disabled" value={40} min={0} max={100} disabled /></span>
      <span></span>
    </div>
  </section>

  <!-- Chip, Keycap -->
  <section>
    <h2 class="caption">Chip and Keycap</h2>
    <div class="row">
      <span class="small muted row-label">chips</span>
      {#each chips as c (c)}
        <Chip label={c} onremove={() => (chips = chips.filter((x) => x !== c))} />
      {/each}
      <Chip label="Discord" />
      <Chip label="Disabled" disabled onremove={() => {}} />
      <Button variant="ghost" icon="plus">Add app…</Button>
    </div>
    <div class="row">
      <span class="small muted row-label">keycaps</span>
      <Keycap key="F2" />
      <Keys combo="Alt+S" />
      <Keys combo="Ctrl+Shift+Z" />
      <span class="body muted">Press <Keys combo="Alt+S" /> to save the last 30 seconds.</span>
    </div>
  </section>

  <!-- Badge, Sticker -->
  <section>
    <h2 class="caption">Badge and Sticker</h2>
    {#each ['bg-0', 'bg-1'] as bg (bg)}
      <div class="surface {bg} row">
        <span class="num-s muted row-label">--{bg}</span>
        <Badge track="game" /><Badge track="comms" /><Badge track="mic" /><Badge track={4} />
        <span class="spacer-s"></span>
        <Badge track="game" small /><Badge track="comms" small /><Badge track="mic" small /><Badge track={4} small />
        <span class="spacer-s"></span>
        <Sticker text="Discord" color="var(--candy-1)" turn="var(--sticker-discord-turn)" />
        <Sticker text="Nitro Basic" color="var(--candy-4)" turn="var(--sticker-nitro-turn)" />
      </div>
    {/each}
    <div class="row">
      <span class="small muted row-label">track rows</span>
      <span class="track-row"><Badge track="game" /><span class="label">Game</span></span>
      <span class="track-row"><Badge track="comms" /><span class="label">Comms</span></span>
      <span class="track-row"><Badge track="mic" /><span class="label">Mic</span></span>
    </div>
  </section>

  <!-- Meter -->
  <section>
    <h2 class="caption">Meter</h2>
    <div class="row">
      <span class="small muted row-label">horizontal</span>
      <div class="meters-h">
        {#each Object.keys(LEVELS) as tone (tone)}
          <span class="num-s muted">{tone}</span>
          <span class="w96">
            <Meter
              bind:this={meterH[tone]}
              tone={tone as 'game' | 'comms' | 'mic' | 'neutral'}
              label="{tone} level"
            />
          </span>
          <span class="num-s muted">{formatDb(LEVELS[tone] ?? -60)}</span>
        {/each}
      </div>
      <div class="meters-v">
        {#each Object.keys(LEVELS) as tone (tone)}
          <Meter
            bind:this={meterV[tone]}
            orientation="vertical"
            tone={tone as 'game' | 'comms' | 'mic' | 'neutral'}
            label="{tone} level"
          />
        {/each}
      </div>
      <Button disabled={animating} onclick={animate}>Animate for 3 s</Button>
    </div>
  </section>

  <!-- Popover, Menu, Tooltip -->
  <section>
    <h2 class="caption">Popover, Menu, Tooltip</h2>
    <div class="row">
      <span class="small muted row-label">open on click</span>
      <Button bind:el={popoverAnchor} onclick={() => (popoverOpen = !popoverOpen)} aria-expanded={popoverOpen}>
        Delete
      </Button>
      <Popover bind:open={popoverOpen} anchor={popoverAnchor} placement="bottom-start" label="Confirm delete">
        <div class="confirm">
          <p class="body">Move to Recycle Bin?</p>
          <div class="confirm-buttons">
            <Button onclick={() => (popoverOpen = false)}>Cancel</Button>
            <Button variant="danger" onclick={() => (popoverOpen = false)}>Delete</Button>
          </div>
        </div>
      </Popover>
      <Button
        variant="ghost"
        icon="more"
        label="More"
        bind:el={menuAnchor}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        onclick={() => (menuOpen = !menuOpen)}
      />
      <Menu
        bind:open={menuOpen}
        anchor={menuAnchor}
        label="Clip"
        items={[
          { label: 'Open', shortcut: 'Enter', onselect: () => (lastMenu = 'Open') },
          { label: 'Export…', shortcut: 'Ctrl+E', onselect: () => (lastMenu = 'Export…') },
          { label: 'Show in folder', onselect: () => (lastMenu = 'Show in folder') },
          { label: 'Copy file', disabled: true, onselect: () => {} },
          { separator: true },
          { label: 'Rename', shortcut: 'F2', onselect: () => (lastMenu = 'Rename') },
          { label: 'Delete', shortcut: 'Delete', danger: true, onselect: () => (lastMenu = 'Delete') },
        ]}
      />
      <span class="small muted">{lastMenu ? `Chose ${lastMenu}` : 'Escape or an outside click closes; focus returns.'}</span>
    </div>
    <div class="row">
      <span class="small muted row-label">static</span>
      <div class="static-popover">
        <p class="body">A popover: --bg-2, radius 16, padding 8, border --line-2, --shadow-float.</p>
      </div>
      <div class="static-tooltip small">Search clips <Keys combo="Ctrl+F" /></div>
    </div>
  </section>

  <!-- Notice bar, inline status -->
  <section>
    <h2 class="caption">Notice bar and inline status</h2>
    <div class="notices">
      <NoticeBar message="The recorder is not running, so settings cannot be changed." action="Start recorder" />
      <NoticeBar tone="err" message="The clips folder D:\Clips cannot be read." action="Choose folder…" />
      <NoticeBar message="FFmpeg was not found, so thumbnails cannot be made." />
    </div>
    <div class="row">
      <span class="small muted row-label">inline status</span>
      <InlineStatus message={{ tone: 'ok', text: 'Registered' }} />
      <InlineStatus message={{ tone: 'warn', text: 'Recording restarted' }} />
      <InlineStatus message={{ tone: 'err', text: 'In use by another app' }} />
      <Button onclick={() => (status = { tone: 'ok', text: 'Recording restarted', transient: true })}>Show for 3 s</Button>
      <InlineStatus message={status} />
    </div>
  </section>

  <!-- Recorder status -->
  <section>
    <h2 class="caption">Recorder status (4.1), all seven states</h2>
    <div class="recorder-states">
      {#each recorderCases as c (c.scenario)}
        <div class="recorder-case">
          <span class="small muted">{c.name}</span>
          <RecorderStatusButton connection={c.connection} status={c.status} />
        </div>
      {/each}
    </div>
    <div class="row">
      <span class="small muted row-label">hover, focused</span>
      <RecorderStatusButton connection={connected} status={recorderCases[0]?.status ?? null} data-state="hover" />
      <RecorderStatusButton connection={connected} status={recorderCases[0]?.status ?? null} data-state="focus" />
    </div>
  </section>

  <!-- Updates -->
  <section>
    <h2 class="caption">Updates (4.3)</h2>
    <div class="row">
      <span class="small muted row-label">Update pill</span>
      <UpdateButton demo={{ version: '0.2.0' }} />
      <UpdateButton demo={{ version: '0.2.0', state: 'hover' }} />
    </div>
    <div class="update-cards">
      {#each UPDATE_CARDS as c (c.name)}
        <div class="recorder-case">
          <span class="small muted">{c.name}</span>
          <div class="update-frame"><UpdateCard status={c.status} refused={c.refused ?? null} demo /></div>
        </div>
      {/each}
    </div>
    <div class="surface bg-1 setting-rows">
      {#each ABOUT_CASES as c (c.name)}
        {const line = $derived(aboutState(c.status))}
        <SettingRow label="Version · {c.name}">
          {#snippet children()}
            <span class="num">{c.status.current}</span>
            {#if line}<span class={['small', { muted: line.tone === 'muted', 'about-news': line.tone === 'news', 'about-err': line.tone === 'err' }]}>{line.text}</span>{/if}
          {/snippet}
          {#snippet below()}
            {#if c.status.channel === 'off'}
              <span class="small muted">This copy does not check for updates (a development build or a test profile).</span>
            {:else}
              <Button disabled={c.status.phase !== 'idle'}>Check now</Button>
              {#if c.status.available}<Button>Update…</Button>{/if}
            {/if}
          {/snippet}
        </SettingRow>
      {/each}
      <SettingRow label="What's new">
        {#snippet children()}
          <Button aria-label="Show what's new" aria-haspopup="dialog" onclick={() => cards.show('whats-new')}>Show</Button>
        {/snippet}
      </SettingRow>
    </div>
    <div class="notices">
      <NoticeBar tone="ok" message="Yoink was updated to 0.2.0" action="What's new" onaction={() => {}} ondismiss={() => {}} />
    </div>
  </section>

  <!-- Library cells -->
  <section>
    <h2 class="caption">Clip cell (5.2), day headers (5.1) and the selection bar (5.5)</h2>
    <p class="small muted">Hover the first cell to scrub through its filmstrip.</p>
    <div class="clip-cells">
      <div class="clip-case"><span class="small muted">rest (filmstrip cached)</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} strip={demoStrip} oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">hover</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} demo="hover" oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">selected</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} selected oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">several selected, this one not</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} selecting oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">several selected, this one too</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} selected selecting oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">selected, hover</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} selected demo="hover" oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">focused</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} demo="focus" oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">selected, focused</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} selected demo="focus" oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">selected, custom name</span><ClipCell clip={demoCustom} thumb={backendUrl(demoThumb)} selected oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">renaming</span><ClipCell clip={demoCustom} thumb={backendUrl(demoThumb)} renaming demo="" oncheck={() => {}} /></div>
      <div class="clip-case">
        <span class="small muted">renaming, name taken</span>
        <ClipCell clip={demoCustom} thumb={backendUrl(demoThumb)} renaming renameError="A clip with this name already exists." demo="" oncheck={() => {}} />
      </div>
      <div class="clip-case"><span class="small muted">frozen picture</span><ClipCell clip={demoFrozen} thumb={backendUrl(demoThumb)} oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">unreadable</span><ClipCell clip={demoUnreadable} oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">no thumbnail (FFmpeg missing)</span><ClipCell clip={demoClip} noThumb oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">thumbnail loading</span><ClipCell clip={demoClip} oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">desktop</span><ClipCell clip={demoDesktop} thumb={backendUrl(demoThumb)} oncheck={() => {}} /></div>
      <div class="clip-case"><span class="small muted">desktop, custom name</span><ClipCell clip={demoDesktopCustom} thumb={backendUrl(demoThumb)} oncheck={() => {}} /></div>
    </div>
    <div class="day-headers">
      {#each dayHeaders as [label, count] (label)}<DayHeader {label} {count} />{/each}
      <DayHeader label="Several selected" count={4} selecting onselectday={() => {}} />
      <DayHeader label="Several selected, the whole day" count={4} selecting allSelected onselectday={() => {}} />
    </div>
    <div class="selection-bar">
      <SelectionBar
        count={3}
        bytes={412_000_000}
        allSelected={false}
        canExport
        canCopy
        onselectall={() => {}}
        onclear={() => {}}
        onexport={() => {}}
        onshare={() => {}}
        oncopy={() => {}}
        onreveal={() => {}}
        ondelete={() => {}}
        onrevealexports={() => {}}
        onfailures={() => {}}
      />
    </div>
    <div class="game-dots">
      <span class="small muted row-label">Game dot</span>
      {#each dotGames as game, i (i)}
        <span class="game-dot small"><GameDot {game} />{game ?? 'unknown (null)'} <span class="muted">{gameColor(game)}</span></span>
      {/each}
    </div>
  </section>

  <!-- Top bar -->
  <section>
    <h2 class="caption">Top bar (4), live</h2>
    <div class="topbar-frame"><TopBar bind:this={topBar} /></div>
    <div class="row">
      <span class="small muted row-label">window controls (4.2)</span>
      {#each WINDOW_CONTROL_CASES as c (c.name)}
        <span class="figure">
          <span class="winctl-stage"><WindowControls demo={c.demo} /></span>
          <span class="num-s muted">{c.name}</span>
        </span>
      {/each}
    </div>
    <p class="small muted">
      The bar above has the live controls (in this preview Maximize only switches to Restore). Here they are
      drawn on <code class="num">--bg-0</code> and do nothing; the maximized ones have a clickable area that reaches the
      top edge of the window (and Close's the right edge).
    </p>
  </section>

  <!-- Settings pieces -->
  <section>
    <h2 class="caption">Settings pieces (8)</h2>
    <div class="surface bg-1 setting-rows">
      <SettingRow label="Replay length" help="How much is kept in memory.">
        {#snippet children(id)}
          <span class="w96"><NumberField label="Replay length" aria-labelledby={id} bind:value={seconds} min={5} max={600} unit="s" /></span>
        {/snippet}
      </SettingRow>
      <SettingRow label="Hotkey" status={hotkeyMessage ? { tone: 'err', text: hotkeyMessage } : { tone: 'ok', text: 'Registered' }}>
        {#snippet children(id)}
          <HotkeyField
            value={hotkey}
            defaultValue="Alt+S"
            check={checkHotkey}
            onchange={(c) => (hotkey = c)}
            onmessage={(m) => (hotkeyMessage = m)}
            aria-labelledby={id}
          />
        {/snippet}
      </SettingRow>
      <SettingRow label="Hotkey, none set">
        {#snippet children(id)}
          <HotkeyField value={noHotkey} defaultValue="" check={checkHotkey} onchange={(c) => (noHotkey = c)} aria-labelledby={id} />
        {/snippet}
      </SettingRow>
      <SettingRow label="Hotkey, disabled">
        {#snippet children(id)}
          <HotkeyField value="Ctrl+Shift+F9" defaultValue="Alt+S" check={checkHotkey} onchange={() => {}} disabled aria-labelledby={id} />
        {/snippet}
      </SettingRow>
      <SettingRow label="Always a game" help="For games Yoink does not recognize.">
        {#snippet children(id)}
          <AppList apps={gameApps} label="Always a game" sessions={demoSessions} onchange={(a) => (gameApps = a)} aria-labelledby={id} />
        {/snippet}
      </SettingRow>
      <ReadoutTable label="Performance" rows={READOUT} />
    </div>
  </section>
</div>

<style>
  .clip-cells {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(var(--clips-col-min), 1fr));
    gap: var(--clips-row-gap) var(--clips-col-gap);
  }

  .clip-case {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
  }

  .day-headers {
    display: flex;
    flex-direction: column;
    gap: var(--s-12);
  }

  .selection-bar {
    display: flex;
    margin-top: var(--s-24);
  }

  .game-dots {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-12) var(--s-24);
  }

  .game-dot {
    display: inline-flex;
    align-items: center;
    gap: var(--clips-dot-gap);
    color: var(--fg-1);
  }

  .gallery {
    height: 100%;
    overflow: auto;
    padding: var(--s-32) var(--s-48) var(--s-48);
  }

  .intro {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
    max-width: var(--settings-content-max);
    margin-bottom: var(--s-32);
  }

  .muted {
    color: var(--fg-1);
  }

  code {
    color: var(--fg-0);
  }

  section {
    display: flex;
    flex-direction: column;
    gap: var(--s-16);
    padding: var(--s-24) 0;
  }

  .swatches {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(var(--toolbar-search-w), 1fr));
    gap: var(--s-16);
  }

  .swatch {
    display: grid;
    grid-template-columns: var(--s-32) 1fr;
    column-gap: var(--s-12);
    align-items: center;
  }

  .chip-color {
    grid-row: span 3;
    width: var(--s-32);
    height: var(--s-48);
    border-radius: var(--r-1);
    border: var(--hairline) solid var(--line-2);
  }

  .swatch > :not(.chip-color) {
    grid-column: 2;
  }

  .type-table {
    display: grid;
    grid-template-columns: max-content max-content 1fr;
    column-gap: var(--s-24);
    row-gap: var(--s-12);
    align-items: baseline;
  }

  .icons {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(calc(var(--s-48) * 4), 1fr));
    gap: var(--s-8);
  }

  .icon-cell {
    display: flex;
    align-items: center;
    gap: var(--s-12);
    height: var(--h-large);
    padding: 0 var(--s-12);
    border-radius: var(--r-2);
    background: var(--bg-1);
  }

  .surface {
    position: relative;
    padding: var(--s-16);
    border-radius: var(--r-3);
  }

  .surface.bg-0 {
    box-shadow: inset 0 0 0 var(--hairline) var(--line-1);
  }

  .surface.bg-0 {
    background: var(--bg-0);
  }

  .surface.bg-1 {
    background: var(--bg-1);
  }

  .surface-label {
    display: block;
    margin-bottom: var(--s-12);
  }

  .matrix {
    display: grid;
    grid-template-columns: max-content repeat(5, max-content);
    column-gap: var(--s-24);
    row-gap: var(--s-12);
    align-items: center;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-12);
  }

  .row-label {
    width: calc(var(--s-48) * 2 + var(--s-24));
    flex: none;
  }

  .spacer-s {
    width: var(--s-24);
  }

  .fields {
    display: grid;
    grid-template-columns: max-content repeat(4, minmax(0, 1fr));
    column-gap: var(--s-16);
    row-gap: var(--s-12);
    align-items: center;
  }

  .sliders {
    display: grid;
    grid-template-columns: max-content max-content max-content;
    column-gap: var(--s-16);
    row-gap: var(--s-16);
    align-items: center;
  }

  .cell {
    display: block;
    min-width: 0;
  }

  .w240 {
    display: block;
    width: var(--toolbar-search-w);
  }

  .w124 {
    display: block;
    width: calc(var(--s-48) * 2 + var(--s-24) + var(--s-4));
  }

  .w96 {
    display: block;
    width: calc(var(--s-48) * 2);
  }

  .meters-h {
    display: grid;
    grid-template-columns: max-content max-content max-content;
    column-gap: var(--s-12);
    row-gap: var(--s-8);
    align-items: center;
  }

  .meters-v {
    display: flex;
    gap: var(--s-12);
    height: var(--s-48);
    margin: 0 var(--s-24);
  }

  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--s-12);
    padding: var(--s-8);
  }

  .confirm-buttons {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-8);
  }

  .static-popover {
    max-width: var(--status-popover-w);
    padding: var(--s-8);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-3);
    background: var(--bg-2);
    box-shadow: var(--shadow-float);
  }

  .static-popover p {
    padding: var(--s-8);
  }

  .static-tooltip {
    display: inline-flex;
    align-items: center;
    gap: var(--s-8);
    padding: var(--tooltip-pad-y) var(--tooltip-pad-x);
    border-radius: var(--r-1);
    background: var(--bg-4);
    box-shadow: var(--shadow-float);
  }

  .notices {
    display: flex;
    flex-direction: column;
    gap: var(--s-8);
    max-width: var(--settings-content-max);
  }

  .figure {
    display: inline-flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-8);
  }

  .placeholder {
    justify-content: center;
    width: var(--clip-min-w);
    aspect-ratio: var(--thumb-aspect);
    border-radius: var(--r-3);
    background: var(--bg-1);
  }

  .confetti-stage {
    position: relative;
  }

  .confetti-origin {
    position: absolute;
    left: 50%;
    top: 50%;
  }

  .lane-sliders {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }

  .track-row {
    display: inline-flex;
    align-items: center;
    gap: var(--s-8);
  }

  .w56 {
    display: block;
    width: var(--lane-db-w);
  }

  .w64 {
    display: block;
    width: var(--status-meter-w);
  }

  .recorder-states {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-16) var(--s-24);
  }

  .recorder-case {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }

  .update-cards {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: var(--s-16) var(--s-24);
  }

  /* A popover drawn in place (as .static-popover) around an update card. */
  .update-frame {
    padding: var(--s-8);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-3);
    background: var(--bg-2);
    box-shadow: var(--shadow-float);
  }

  .about-news {
    color: var(--fg-0);
    font-weight: var(--fw-bold);
  }

  .about-err {
    color: var(--err);
  }

  .setting-rows {
    display: flex;
    flex-direction: column;
    gap: var(--s-16);
    max-width: var(--settings-content-max);
  }

  .topbar-frame {
    border-radius: var(--r-3);
    box-shadow: inset 0 0 0 var(--hairline) var(--line-1);
  }

  /* A strip of top bar for one group of window controls; the top padding leaves room for the
     maximized buttons' clickable area above them. */
  .winctl-stage {
    display: flex;
    padding: var(--winctl-reach-top) var(--topbar-pad-r);
    border-radius: var(--r-3);
    background: var(--bg-0);
    box-shadow: inset 0 0 0 var(--hairline) var(--line-1);
  }
</style>
