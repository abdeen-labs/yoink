// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// Checked table of settings-format.ts, run by `npm run check` with Node's type stripping.

import type { DisplayInfo, RenderDevice, Stats } from './api/types';
import {
  bitrateAt,
  bitratePosition,
  BITRATE_STOPS,
  captureDisplay,
  checkExeName,
  displayLabel,
  encoderOptions,
  ffmpegLine,
  deviceOptions,
  NO_VALUE,
  outputHeight,
  performanceRows,
  replayPreset,
  sameOutput,
  SAVE_SOUNDS,
  saveSoundChoice,
  saveSoundLabel,
  setSaveSoundChoice,
  sessionChoices,
  shortVersion,
  suggestedBitrateMbps,
  qualityTiles,
  currentQuality,
  suggestionNote,
} from './settings-format.ts';

let checks = 0;

function eq(actual: unknown, expected: unknown, what: string): void {
  checks++;
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: got ${a}, expected ${e}`);
}

// Replay-length presets.
eq([15, 30, 60, 120, 300].map(replayPreset), [15, 30, 60, 120, 300], 'presets selected when equal');
eq([5, 45, 600, 61].map(replayPreset), [null, null, null, null], 'no preset otherwise');

// The bitrate suggestion table (ui-spec 8.1).
const table: [number, number, number][] = [
  [720, 30, 5], [720, 60, 8], [720, 120, 12],
  [1080, 30, 10], [1080, 60, 20], [1080, 120, 30],
  [1440, 30, 16], [1440, 60, 30], [1440, 120, 45],
  [2160, 30, 30], [2160, 60, 50], [2160, 120, 80],
];
for (const [h, f, mbps] of table) eq(suggestedBitrateMbps(h, f), mbps, `suggested ${h}p${f}`);
// "Native" uses the row at or above the display's height.
eq(suggestedBitrateMbps(outputHeight('native', 1440) ?? 0, 60), 30, 'Native on a 1440p display');
eq(suggestedBitrateMbps(outputHeight('native', 2160) ?? 0, 60), 50, 'Native on a 2160p display');
eq(suggestedBitrateMbps(outputHeight('native', 1200) ?? 0, 60), 30, 'Native on 1920x1200 uses the 1440p row');
eq(suggestedBitrateMbps(outputHeight('native', 2880) ?? 0, 120), 80, 'above 2160p: the last row');
eq(outputHeight('1080p', 2160), 1080, 'explicit resolution');
eq(outputHeight('2160p', 1440), 1440, 'never above the display');
eq(suggestionNote(1080, 60), 'Suggested for 1080p at 60 fps', 'suggestion note');
eq(suggestionNote(outputHeight('native', 1440) ?? 0, 30), 'Suggested for 1440p at 30 fps', 'Native names its height');

// Quality tiles.
eq(qualityTiles(2160).map((t) => `${t.name}: ${t.text}, ${t.bitrate_kbps}`), ['Small: 720p · 30 fps, 5000', 'Balanced: 1080p · 60 fps, 20000', 'Sharp: 1440p · 60 fps, 30000', 'Best: 2160p · 60 fps, 50000'], 'tiles on a 4K display');
eq(qualityTiles(1440).map((t) => t.id), ['small', 'balanced', 'best'], '1440p: Best is Sharp, so Sharp is left out');
eq(qualityTiles(1080).map((t) => t.id), ['small', 'best'], '1080p: Best is Balanced');
eq(qualityTiles(null).map((t) => t.text), ['720p · 30 fps', '1080p · 60 fps', '1440p · 60 fps', 'Screen size · 60 fps'], 'no display known');
eq(currentQuality({ resolution: '1080p', fps: 60, bitrate_kbps: 20000 }, 2160), 'balanced', 'the defaults are Balanced');
eq(currentQuality({ resolution: '1080p', fps: 60, bitrate_kbps: 20000 }, 1080), 'best', 'the defaults on a 1080p display are Best');
eq(currentQuality({ resolution: '1080p', fps: 60, bitrate_kbps: 20000 }, null), 'balanced', 'the defaults with no display known');
eq(currentQuality({ resolution: '1080p', fps: 120, bitrate_kbps: 20000 }, 2160), null, 'another frame rate is a mix of its own');
eq(currentQuality({ resolution: '1080p', fps: 60, bitrate_kbps: 25000 }, 2160), null, 'another bitrate is a mix of its own');
for (const h of [720, 1080, 1440, 2160]) for (const t of qualityTiles(h)) eq(currentQuality(t, h), t.id, `${t.id} on ${h}p is itself`);

// Slider stops: 1 Mbps to 50, then 5 Mbps to 150.
eq([BITRATE_STOPS[0], BITRATE_STOPS[48], BITRATE_STOPS[49], BITRATE_STOPS[BITRATE_STOPS.length - 1]], [2, 50, 55, 150], 'stops');
eq(BITRATE_STOPS.length, 69, 'stop count');
eq([bitrateAt(bitratePosition(20000)), bitrateAt(bitratePosition(52000)), bitrateAt(bitratePosition(150000))], [20000, 50000, 150000], 'positions round trip');
eq(bitrateAt(-3), 2000, 'clamped low');

// Displays.
const displays: DisplayInfo[] = [
  { id: '\\\\.\\DISPLAY2', name: 'DELL', width: 2560, height: 1440, refresh_hz: 143.98, hdr: false, primary: false },
  { id: '\\\\.\\DISPLAY1', name: 'ASUS', width: 3840, height: 2160, refresh_hz: 240, hdr: true, primary: true },
];
eq(displayLabel(displays[1]!, 1), 'Display 1 · 3840 x 2160 · 240 Hz · HDR · Primary', 'primary HDR label');
eq(displayLabel(displays[0]!, 0), 'Display 2 · 2560 x 1440 · 144 Hz', 'secondary label');
eq(captureDisplay(displays, 'auto')?.height, 2160, 'auto: the primary display');
eq(captureDisplay(displays, '\\\\.\\DISPLAY2')?.height, 1440, 'a chosen display');

// Encoders.
eq(
  encoderOptions(
    [
      { name: 'NVIDIA H.264 Encoder MFT', vendor: 'nvidia', hardware: true },
      { name: 'H264 Encoder MFT', vendor: 'microsoft', hardware: false },
      { name: 'Intel Quick Sync H.264 Encoder MFT', vendor: 'intel', hardware: true, usable: false, reason: 'No display.' },
    ],
    'NVIDIA H.264 Encoder MFT',
    'amd',
  ),
  [
    { value: 'auto', label: 'Auto: NVIDIA H.264' },
    { value: 'nvidia', label: 'NVIDIA H.264' },
    { value: 'intel', label: 'Intel Quick Sync H.264', disabled: true, title: 'No display.' },
    { value: 'amd', label: 'AMD (not available)' },
  ],
  'encoder options',
);

// Microphones and outputs (one helper).
eq(
  deviceOptions(
    [
      { id: 'a', name: 'USB', is_default: true },
      { id: 'b', name: 'Headset', is_default: false },
    ],
    'c',
    new Map([['c', 'Old mic']]),
  ).map((o) => o.label),
  ['Default: USB', 'USB', 'Headset', 'Old mic (not connected)'],
  'mic options',
);
const outputs: RenderDevice[] = [
  { id: 'sys', name: 'System (Elgato Virtual Audio)', is_default: true },
  { id: 'voice', name: 'Voice Chat (Elgato Virtual Audio)', is_default: false },
  { id: 'game', name: 'Game (Elgato Virtual Audio)', is_default: false },
];
eq(
  deviceOptions(outputs, null),
  [
    { value: '', label: 'Default: System (Elgato Virtual Audio)' },
    { value: 'sys', label: 'System (Elgato Virtual Audio)' },
    { value: 'voice', label: 'Voice Chat (Elgato Virtual Audio)' },
    { value: 'game', label: 'Game (Elgato Virtual Audio)' },
  ],
  'outputs: Default first, then the recorder order',
);
eq(deviceOptions(outputs, 'voice').length, 4, 'a connected choice is not listed twice');
eq(
  deviceOptions(outputs, 'gone', new Map([['gone', 'Speakers (USB DAC)']])).at(-1),
  { value: 'gone', label: 'Speakers (USB DAC) (not connected)' },
  'a stored output that is not connected, name known',
);
eq(deviceOptions(outputs, 'gone').at(-1), { value: 'gone', label: 'Unknown device (not connected)' }, 'name not known');
eq(deviceOptions([], null), [{ value: '', label: 'Default' }], 'no list yet: Default alone');
eq(deviceOptions([], 'x').map((o) => o.label), ['Default', 'Unknown device (not connected)'], 'no list yet, a stored output');

// Game and Comms on the same output.
const track = (source: string, device: string | null, enabled = true) => ({ enabled, source, device });
eq(sameOutput(track('device', null), track('device', 'sys'), outputs), true, 'Default against the device that is the default');
eq(sameOutput(track('device', 'sys'), track('device', null), outputs), true, 'the other way round');
eq(sameOutput(track('device', null), track('device', null), outputs), true, 'both Default');
eq(sameOutput(track('device', null), track('device', 'voice'), outputs), false, 'Default against another device');
eq(sameOutput(track('device', 'game'), track('device', 'game'), outputs), true, 'two equal ids');
eq(sameOutput(track('device', 'game'), track('device', 'voice'), outputs), false, 'two different ids');
eq(sameOutput(track('device', 'gone'), track('device', 'gone'), outputs), true, 'the same unplugged output');
eq(sameOutput(track('device', 'sys', false), track('device', 'sys'), outputs), false, 'Game off: no warning');
eq(sameOutput(track('device', 'sys'), track('device', 'sys', false), outputs), false, 'Comms off: no warning');
eq(sameOutput(track('all_other', 'sys'), track('device', 'sys'), outputs), false, 'Game on apps: no warning');
eq(sameOutput(track('all_other', null), track('device', null), outputs), false, 'Game on apps, both Default: no warning');
eq(sameOutput(track('device', 'sys'), track('apps', 'sys'), outputs), false, 'Comms on apps: no warning');
eq(sameOutput(track('device', null), track('device', null), []), true, 'no list yet: both Default');
eq(sameOutput(track('device', null), track('device', 'sys'), []), false, 'no list yet: Default against a device is not known');

// Exe names for Add app….
eq(checkExeName('  CS2.EXE '), { ok: true, exe: 'cs2.exe' }, 'lower-cased');
eq(checkExeName('game').ok, false, 'must end in .exe');
eq(checkExeName('.exe').ok, false, 'needs a name');
eq(checkExeName('C:\\x\\game.exe').ok, false, 'no paths');
eq(checkExeName('').ok, false, 'empty');
eq(
  sessionChoices(
    [
      { exe: 'C:\\Games\\CS2.exe', name: 'Counter-Strike 2' },
      { exe: 'discord.exe', name: 'Discord' },
      { exe: 'cs2.exe', name: 'again' },
    ],
    ['discord.exe'],
  ),
  [{ exe: 'cs2.exe', name: 'Counter-Strike 2' }],
  'sessions: deduplicated, listed ones left out',
);

// Performance rows.
const stats: Stats = {
  cpu_core_percent: 3.1,
  cpu_total_percent: 0.19,
  working_set_bytes: 121_000_000,
  private_bytes: 156_400_000,
  ring_bytes: 71_234_567,
  gpu_encode_percent: 15.4,
  gpu_3d_percent: 0.4,
  fps_encoded: 60,
  frames_repeated: 12,
  frames_dropped: 0,
  encode_ms_avg: 1.23,
  encode_ms_max: 3.4,
  audio_gaps: 0,
  audio_late: 0,
  uptime_s: 1,
};
eq(
  performanceRows(stats, { max_bytes: 142_308_608, seconds_filled: 30 }),
  [
    { label: 'CPU', value: '0.2 %' },
    { label: 'Memory', value: '121 MB / 156 MB' },
    { label: 'Replay memory', value: '71 / 142 MB · 30 s' },
    { label: 'GPU video encode', value: '15 %' },
    { label: 'GPU 3D', value: '0 %' },
    { label: 'Encode time', value: '1.2 / 3.4 ms' },
    { label: 'Frames per second', value: '60 · 12 repeated · 0 dropped' },
    { label: 'Audio', value: '0 gaps · 0 late' },
  ],
  'performance rows',
);
eq(performanceRows(null, null).every((r) => r.value === NO_VALUE), true, 'dashes before the first sample');

// Save sound: one row for the switch and the choice.
eq(SAVE_SOUNDS.map((o) => o.label), ['Off', 'Glint', 'Bloop', 'Marimba'], 'save sound segments');
eq(saveSoundChoice({ save_sound: false, save_sound_kind: 'bloop' }), 'off', 'off whatever the kind');
eq(saveSoundChoice({ save_sound: true, save_sound_kind: 'bloop' }), 'bloop', 'on: the kind');
// A recorder from before there was a choice sends no kind.
eq(saveSoundChoice({ save_sound: true } as Parameters<typeof saveSoundChoice>[0]), 'glint', 'no kind: the first sound');
{
  const g: Parameters<typeof setSaveSoundChoice>[0] = { save_sound: false, save_sound_kind: 'glint' };
  setSaveSoundChoice(g, 'marimba');
  eq(g, { save_sound: true, save_sound_kind: 'marimba' }, 'choosing a sound turns it on');
  setSaveSoundChoice(g, 'off');
  eq(g, { save_sound: false, save_sound_kind: 'marimba' }, 'off keeps the sound');
  setSaveSoundChoice(g, 'bloop');
  eq(g, { save_sound: true, save_sound_kind: 'bloop' }, 'another sound');
}
eq([saveSoundLabel('glint'), saveSoundLabel('off')], ['Glint', 'Off'], 'save sound names');

// FFmpeg line.
eq(shortVersion('9.1-full_build-www.gyan.dev'), '9.1', 'short version');
eq(shortVersion('n7.0.2-6-g7e69129d2f'), '7.0.2', 'git build version');
eq(
  ffmpegLine({ found: true, path: 'x', version: '9.1-full', source: 'path', encoders: ['libx264', 'h264_nvenc'], error: null }),
  'Found · 9.1 · libx264',
  'found line',
);
eq(ffmpegLine({ found: false, path: null, version: null, source: null, encoders: [], error: 'x' }), 'Not found', 'not found');

console.log(`settings-format: ${checks} checks passed`);
