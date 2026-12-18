// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// Checked table of settings-format.ts, run by `npm run check` with Node's type stripping.

import type { DisplayInfo, Stats } from './api/types';
import {
  bitrateAt,
  bitratePosition,
  BITRATE_STOPS,
  captureDisplay,
  checkExeName,
  displayLabel,
  encoderOptions,
  ffmpegLine,
  micOptions,
  NO_VALUE,
  outputHeight,
  performanceRows,
  replayPreset,
  sessionChoices,
  shortVersion,
  suggestedBitrateMbps,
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

// Microphones.
eq(
  micOptions(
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
    { label: 'Buffer', value: '71 / 142 MB · 30 s' },
    { label: 'GPU video encode', value: '15 %' },
    { label: 'GPU 3D', value: '0 %' },
    { label: 'Encode time', value: '1.2 / 3.4 ms' },
    { label: 'Frames per second', value: '60 · 12 repeated · 0 dropped' },
    { label: 'Audio', value: '0 gaps · 0 late' },
  ],
  'performance rows',
);
eq(performanceRows(null, null).every((r) => r.value === NO_VALUE), true, 'dashes before the first sample');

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
