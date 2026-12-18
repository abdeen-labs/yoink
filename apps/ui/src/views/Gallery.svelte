<!-- SPDX-License-Identifier: Apache-2.0
     Copyright 2026 Abdeen Industries -->
<!--
  Development-only component gallery (open the dev build at #gallery). Every component in every
  variant and state on the real backgrounds, the type roles, the icons and the colour tokens,
  for review against docs/ui-spec.md. Not linked from the product and not in production builds.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import type { ConnectionInfo, RecorderStatus } from '../lib/api/types';
  import { statusFixture, type MockScenario } from '../lib/api/mock';
  import { backend } from '../lib/api';
  import type { ClipEntry, FilmstripInfo } from '../lib/api/types';
  import ClipCell from './clips/ClipCell.svelte';
  import { dbValueText, formatDayHeader, formatDb } from '../lib/format';
  import { iconNames } from '../lib/icons';
  import Button from '../lib/ui/Button.svelte';
  import Checkbox from '../lib/ui/Checkbox.svelte';
  import Chip from '../lib/ui/Chip.svelte';
  import Icon from '../lib/ui/Icon.svelte';
  import InlineStatus, { type StatusMessage } from '../lib/ui/InlineStatus.svelte';
  import Keycap from '../lib/ui/Keycap.svelte';
  import Keys from '../lib/ui/Keys.svelte';
  import Menu from '../lib/ui/Menu.svelte';
  import Meter from '../lib/ui/Meter.svelte';
  import NoticeBar from '../lib/ui/NoticeBar.svelte';
  import NumberField from '../lib/ui/NumberField.svelte';
  import Popover from '../lib/ui/Popover.svelte';
  import Segmented from '../lib/ui/Segmented.svelte';
  import Select from '../lib/ui/Select.svelte';
  import Slider, { piecewiseScale } from '../lib/ui/Slider.svelte';
  import TextField from '../lib/ui/TextField.svelte';
  import Toggle from '../lib/ui/Toggle.svelte';
  import RecorderStatusButton from '../shell/RecorderStatus.svelte';
  import TopBar from '../shell/TopBar.svelte';

  const COLOURS = [
    ['--bg-0', 'Window background, video letterbox'],
    ['--bg-1', 'Panels, timeline lanes, thumbnails before load'],
    ['--bg-2', 'Controls at rest, selected list row'],
    ['--bg-3', 'Control hover'],
    ['--bg-4', 'Control pressed, toggled-on neutral'],
    ['--line-1', 'Hairlines between regions and lanes'],
    ['--line-2', 'Control borders, popover border'],
    ['--fg-0', 'Primary text, playhead'],
    ['--fg-1', 'Secondary text'],
    ['--fg-2', 'Captions, ruler labels, hints'],
    ['--fg-3', 'Disabled text, muted waveform'],
    ['--accent', 'Primary button, trim, current tab'],
    ['--accent-hover', ''],
    ['--accent-press', ''],
    ['--accent-ink', 'Text on accent'],
    ['--ok', 'Buffering dot, success'],
    ['--warn', 'Warnings, mute-on'],
    ['--err', 'Errors, clipping'],
    ['--track-game', 'Game lane waveform, meter, marker'],
    ['--track-comms', 'Comms lane'],
    ['--track-mic', 'Mic lane'],
    ['--scrim', 'Trimmed-out region overlay'],
    ['--badge-bg', 'Duration badge (5.2)'],
  ] as const;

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
    thumb: null,
    strip: null,
  };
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
  const DAY_MS = 86_400_000;
  const dayHeaders = [
    formatDayHeader(galleryNow, galleryNow),
    formatDayHeader(galleryNow - DAY_MS, galleryNow),
    formatDayHeader(galleryNow - 3 * DAY_MS, galleryNow),
    formatDayHeader(new Date(new Date(galleryNow).getFullYear() - 1, 11, 14).getTime(), galleryNow),
  ];

  const TYPE_ROLES = [
    ['caption', '11 / 16 · 600 · uppercase', 'Section label'],
    ['small', '12 / 16 · 400', 'Secondary lines and help text'],
    ['body', '13 / 20 · 400', 'Default text of the window'],
    ['label', '13 / 20 · 600', 'Control labels, lane names'],
    ['title-s', '15 / 20 · 600', 'Section and panel titles'],
    ['title', '20 / 28 · 600 · Display', 'No clips yet'],
    ['num-s', '11 / 16 · 400 · mono', '00:12.34  -12.0 dB  76 MB'],
    ['num', '13 / 20 · 400 · mono', '00:12.34  -12.0 dB  76 MB'],
  ] as const;

  const VARIANTS = ['secondary', 'primary', 'ghost', 'danger'] as const;
  const STATES = [
    ['rest', undefined],
    ['hover', 'hover'],
    ['pressed', 'active'],
    ['focused', 'focus'],
  ] as const;

  const RECORDER_STATES: readonly { scenario: MockScenario; name: string }[] = [
    { scenario: 'buffering', name: 'Buffering' },
    { scenario: 'game', name: 'Buffering, game known' },
    { scenario: 'paused', name: 'Paused' },
    { scenario: 'waiting', name: 'Waiting for a game' },
    { scenario: 'starting', name: 'Starting' },
    { scenario: 'error', name: 'Error' },
    { scenario: 'nodaemon', name: 'No daemon' },
  ];
  const connected: ConnectionInfo = { connected: true, daemon_version: '0.1.0', profile: 'mock' };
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
    for (const [name] of COLOURS) v[name] = css.getPropertyValue(name).trim();
    values = v;
    setStatic();
  });
</script>

<div class="gallery">
  <header class="intro">
    <h1 class="title">Component gallery</h1>
    <p class="body muted">
      Development builds only. Every component of docs/ui-spec.md section 3 in its variants and states, on
      <code class="num">--bg-0</code> (window) and <code class="num">--bg-1</code> (panels). Hover, pressed and focused
      are forced with <code class="num">data-state</code> so they can be compared side by side.
    </p>
  </header>

  <!-- Colour -->
  <section>
    <h2 class="caption">Colour tokens (2.1)</h2>
    <div class="swatches">
      {#each COLOURS as [name, use] (name)}
        <div class="swatch">
          <span class="chip-colour" style:background="var({name})"></span>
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
          <span class="num-s muted">{name}</span>
        </div>
      {/each}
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
      <Button large variant="primary">Export</Button>
      <Button large>Cancel</Button>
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
    </div>
    <div class="row">
      <span class="small muted row-label">icon and text</span>
      <Button variant="ghost" icon="chevron-left">Clips</Button>
      <Button icon="folder">Show in folder</Button>
      <Button>Save replay <Keys combo="Alt+F8" /></Button>
      <Button disabled>Save replay <Keys combo="Alt+F8" /></Button>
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
        label="Buffer when"
        bind:value={seg2}
        options={[
          { value: 'always', label: 'Always' },
          { value: 'games', label: 'Only in games' },
        ]}
        demo={{ index: 1, state: 'hover' }}
      />
      <Segmented
        label="Buffer when"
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
      <Keys combo="Alt+F8" />
      <Keys combo="Ctrl+Shift+Z" />
      <span class="body muted">Press <Keys combo="Alt+F8" /> to save the last 30 seconds.</span>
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
        <p class="body">A popover: --bg-1, radius 6, padding 4, border --line-2, the only shadow.</p>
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
    </div>
    <div class="row">
      <span class="small muted row-label">inline status</span>
      <InlineStatus message={{ tone: 'ok', text: 'Registered' }} />
      <InlineStatus message={{ tone: 'warn', text: 'Buffer restarted' }} />
      <InlineStatus message={{ tone: 'err', text: 'In use by another app' }} />
      <Button onclick={() => (status = { tone: 'ok', text: 'Buffer restarted', transient: true })}>Show for 3 s</Button>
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

  <!-- Library cells -->
  <section>
    <h2 class="caption">Clip cell (5.2) and day headers (5.1)</h2>
    <p class="small muted">Hover the first cell to scrub through its filmstrip.</p>
    <div class="clip-cells">
      <div class="clip-case"><span class="small muted">rest (filmstrip cached)</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} strip={demoStrip} /></div>
      <div class="clip-case"><span class="small muted">hover</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} demo="hover" /></div>
      <div class="clip-case"><span class="small muted">selected</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} selected /></div>
      <div class="clip-case"><span class="small muted">focused</span><ClipCell clip={demoClip} thumb={backendUrl(demoThumb)} demo="focus" /></div>
      <div class="clip-case"><span class="small muted">selected, custom name</span><ClipCell clip={demoCustom} thumb={backendUrl(demoThumb)} selected /></div>
      <div class="clip-case"><span class="small muted">renaming</span><ClipCell clip={demoCustom} thumb={backendUrl(demoThumb)} renaming demo="" /></div>
      <div class="clip-case">
        <span class="small muted">renaming, name taken</span>
        <ClipCell clip={demoCustom} thumb={backendUrl(demoThumb)} renaming renameError="A clip with this name already exists." demo="" />
      </div>
      <div class="clip-case"><span class="small muted">unreadable</span><ClipCell clip={demoUnreadable} /></div>
      <div class="clip-case"><span class="small muted">no thumbnail (loading, or no FFmpeg)</span><ClipCell clip={demoClip} /></div>
    </div>
    <div class="day-headers">
      {#each dayHeaders as h (h)}<span class="caption">{h}</span>{/each}
    </div>
  </section>

  <!-- Top bar -->
  <section>
    <h2 class="caption">Top bar (4), live</h2>
    <div class="topbar-frame"><TopBar /></div>
  </section>
</div>

<style>
  .clip-cells {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(var(--clip-min-w), 1fr));
    gap: var(--s-24) var(--s-16);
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
    border-top: var(--hairline) solid var(--line-1);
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

  .chip-colour {
    grid-row: span 3;
    width: var(--s-32);
    height: var(--s-48);
    border-radius: var(--r-1);
    border: var(--hairline) solid var(--line-2);
  }

  .swatch > :not(.chip-colour) {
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
    grid-template-columns: repeat(auto-fill, minmax(calc(var(--s-48) * 3), 1fr));
    gap: var(--s-8);
  }

  .icon-cell {
    display: flex;
    align-items: center;
    gap: var(--s-12);
    height: var(--s-32);
    padding: 0 var(--s-8);
    border: var(--hairline) solid var(--line-1);
    border-radius: var(--r-1);
  }

  .surface {
    position: relative;
    padding: var(--s-16);
    border: var(--hairline) solid var(--line-1);
    border-radius: var(--r-2);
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
    padding: var(--s-4);
    border: var(--hairline) solid var(--line-2);
    border-radius: var(--r-2);
    background: var(--bg-1);
    box-shadow: var(--shadow-popover);
  }

  .static-popover p {
    padding: var(--s-8);
  }

  .static-tooltip {
    display: inline-flex;
    align-items: center;
    gap: var(--s-8);
    padding: var(--s-4) var(--s-8);
    border-radius: var(--r-1);
    background: var(--bg-4);
  }

  .notices {
    display: flex;
    flex-direction: column;
    border: var(--hairline) solid var(--line-1);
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

  .topbar-frame {
    border: var(--hairline) solid var(--line-1);
  }
</style>
