// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// The settings page's choices and texts (ui-spec 8 and 8.1) as pure functions: replay-length
// presets, the bitrate suggestion and slider steps, display, encoder, microphone and output options,
// exe names for `Add app…`, the Performance table, the save sound and the FFmpeg line. No runtime imports, so
// `node src/lib/settings-format.test.ts` checks it as it is.

import type {
  CaptureDevice,
  DisplayInfo,
  EncoderChoice,
  EncoderInfo,
  FfmpegStatus,
  GeneralSettings,
  RenderDevice,
  Resolution,
  SaveSoundKind,
  Stats,
} from './api/types';

/** Shown for a value that has not arrived yet (ui-spec 8.1, Performance). */
export const NO_VALUE = '–';

// ---------------------------------------------------------------------------------------------
// Recording

export const REPLAY_PRESETS: readonly { value: number; label: string }[] = [
  { value: 15, label: '15 s' },
  { value: 30, label: '30 s' },
  { value: 60, label: '1 min' },
  { value: 120, label: '2 min' },
  { value: 300, label: '5 min' },
];
export const REPLAY_MIN_S = 5;
export const REPLAY_MAX_S = 600;

/** The preset segment selected for a replay length, or null when none equals it. */
export function replayPreset(seconds: number): number | null {
  return REPLAY_PRESETS.find((p) => p.value === seconds)?.value ?? null;
}

/** The number in a GDI display name (`\\.\DISPLAY2` is 2), else `fallback`. */
export function displayNumber(id: string, fallback: number): number {
  const m = /DISPLAY(\d+)\s*$/i.exec(id);
  return m ? Number(m[1]) : fallback;
}

/** `Display 1 · 3840 x 2160 · 240 Hz · HDR · Primary`. */
export function displayLabel(d: DisplayInfo, index: number): string {
  const parts = [`Display ${displayNumber(d.id, index + 1)}`, `${d.width} x ${d.height}`];
  if (d.refresh_hz > 0) parts.push(`${Math.round(d.refresh_hz)} Hz`);
  if (d.hdr) parts.push('HDR');
  if (d.primary) parts.push('Primary');
  return parts.join(' · ');
}

/**
 * The display a capture uses: the chosen one, or with `auto` the primary one. (The recorder's
 * status does not say which display `auto` records, so the primary display stands in for it.)
 */
export function captureDisplay(displays: readonly DisplayInfo[], choice: string): DisplayInfo | null {
  if (choice !== 'auto') {
    const d = displays.find((x) => x.id === choice);
    if (d) return d;
  }
  return displays.find((x) => x.primary) ?? displays[0] ?? null;
}

// ---------------------------------------------------------------------------------------------
// Video

export const RESOLUTIONS: readonly { value: Resolution; label: string; height: number | null }[] = [
  { value: 'native', label: 'Native', height: null },
  { value: '2160p', label: '2160p', height: 2160 },
  { value: '1440p', label: '1440p', height: 1440 },
  { value: '1080p', label: '1080p', height: 1080 },
  { value: '720p', label: '720p', height: 720 },
];

/** Rows of the bitrate suggestion, Mbps at 30, 60 and 120 fps (ui-spec 8.1). */
const SUGGESTED: readonly { height: number; mbps: [number, number, number] }[] = [
  { height: 720, mbps: [5, 8, 12] },
  { height: 1080, mbps: [10, 20, 30] },
  { height: 1440, mbps: [16, 30, 45] },
  { height: 2160, mbps: [30, 50, 80] },
];

/** The output height for a resolution on a display (`Native` is the display's own height). */
export function outputHeight(resolution: Resolution, displayHeight: number | null): number | null {
  const r = RESOLUTIONS.find((x) => x.value === resolution);
  if (!r) return null;
  if (r.height === null) return displayHeight;
  return displayHeight !== null ? Math.min(r.height, displayHeight) : r.height;
}

/**
 * The suggested bitrate in Mbps: the table row at or above the output height (the largest row
 * above 2160p), the column of the frame rate (up to 30, up to 60, above).
 */
export function suggestedBitrateMbps(height: number, fps: number): number {
  const row = SUGGESTED.find((r) => r.height >= height) ?? SUGGESTED[SUGGESTED.length - 1];
  const col = fps <= 30 ? 0 : fps <= 60 ? 1 : 2;
  return row?.mbps[col] ?? 20;
}

/** The Quality tiles of the Video section: a plain name for a height, a frame rate and the bitrate
 *  suggested for them. */
export type QualityId = 'small' | 'balanced' | 'sharp' | 'best';

export interface QualityTile {
  id: QualityId;
  name: string;
  /** `1080p · 60 fps`. */
  text: string;
  resolution: Resolution;
  fps: number;
  bitrate_kbps: number;
}

const QUALITIES: readonly { id: QualityId; name: string; resolution: Resolution; fps: number }[] = [
  { id: 'small', name: 'Small', resolution: '720p', fps: 30 },
  { id: 'balanced', name: 'Balanced', resolution: '1080p', fps: 60 },
  { id: 'sharp', name: 'Sharp', resolution: '1440p', fps: 60 },
  { id: 'best', name: 'Best', resolution: 'native', fps: 60 },
];

/** The tiles for a display: Best is its own height, and tiles that are not below it are left out. */
export function qualityTiles(displayHeight: number | null): QualityTile[] {
  const out: QualityTile[] = [];
  for (const q of QUALITIES) {
    const own = RESOLUTIONS.find((r) => r.value === q.resolution)?.height ?? null;
    if (own !== null && displayHeight !== null && own >= displayHeight) continue;
    const height = own ?? displayHeight;
    out.push({
      ...q,
      text: `${height === null ? 'Native' : `${height}p`} · ${q.fps} fps`,
      bitrate_kbps: suggestedBitrateMbps(height ?? 1080, q.fps) * 1000,
    });
  }
  return out;
}

/** The tile the video settings amount to on this display, or null for a mix of the user's own. */
export function currentQuality(
  video: { resolution: Resolution; fps: number; bitrate_kbps: number },
  displayHeight: number | null,
): QualityId | null {
  const height = outputHeight(video.resolution, displayHeight);
  const tile = qualityTiles(displayHeight).find(
    (t) => outputHeight(t.resolution, displayHeight) === height && t.fps === video.fps && t.bitrate_kbps === video.bitrate_kbps,
  );
  return tile?.id ?? null;
}

/** The note under the bitrate while it equals the recommendation: "Recommended for 1080p at 60 fps". */
export function suggestionNote(height: number, fps: number): string {
  return `Recommended for ${height}p at ${fps} fps`;
}

/** Bitrate slider stops in Mbps: 1 Mbps steps from 2 to 50, then 5 Mbps steps to 150. */
export const BITRATE_STOPS: readonly number[] = [
  ...Array.from({ length: 49 }, (_, i) => i + 2),
  ...Array.from({ length: 20 }, (_, i) => 55 + i * 5),
];

/** The slider position of a bitrate: the nearest stop. */
export function bitratePosition(kbps: number): number {
  const mbps = kbps / 1000;
  let best = 0;
  BITRATE_STOPS.forEach((s, i) => {
    if (Math.abs(s - mbps) < Math.abs((BITRATE_STOPS[best] ?? 0) - mbps)) best = i;
  });
  return best;
}

/** The bitrate of a slider position, in kbps. */
export function bitrateAt(position: number): number {
  const i = Math.min(BITRATE_STOPS.length - 1, Math.max(0, Math.round(position)));
  return (BITRATE_STOPS[i] ?? 20) * 1000;
}

/** An encoder's friendly name without the Media Foundation suffix: `NVIDIA H.264`. */
export function encoderName(name: string): string {
  return name.replace(/\s+Encoder\s+MFT$/i, '').replace(/\s+MFT$/i, '').replace(/\s+Encoder$/i, '').trim();
}

const VENDORS: readonly EncoderChoice[] = ['nvidia', 'amd', 'intel'];
const VENDOR_NAMES: Record<string, string> = { nvidia: 'NVIDIA', amd: 'AMD', intel: 'Intel' };

export interface EncoderOption {
  value: EncoderChoice;
  label: string;
  disabled?: boolean;
  /** Why it cannot be used (a tooltip). */
  title?: string;
}

/**
 * `Auto: <the encoder in use>`, then each hardware encoder the recorder lists, one per vendor.
 * The chosen vendor stays listed when the recorder does not list it.
 */
export function encoderOptions(list: readonly EncoderInfo[], inUse: string | null, chosen: EncoderChoice): EncoderOption[] {
  const out: EncoderOption[] = [{ value: 'auto', label: inUse ? `Auto: ${encoderName(inUse)}` : 'Auto' }];
  for (const e of list) {
    const vendor = e.vendor.toLowerCase() as EncoderChoice;
    if (!e.hardware || !VENDORS.includes(vendor) || out.some((o) => o.value === vendor)) continue;
    const o: EncoderOption = { value: vendor, label: encoderName(e.name) };
    if (e.usable === false) {
      o.disabled = true;
      if (e.reason) o.title = e.reason;
    }
    out.push(o);
  }
  if (chosen !== 'auto' && !out.some((o) => o.value === chosen)) {
    out.push({ value: chosen, label: `${VENDOR_NAMES[chosen] ?? chosen} (not available)` });
  }
  return out;
}

/** "≈ 75 MB" for the buffer estimate (whole decimal megabytes). */
export function approxMb(bytes: number): string {
  return `≈ ${Math.round(bytes / 1e6)} MB`;
}

// ---------------------------------------------------------------------------------------------
// Audio

/** Value of the "follow the Windows default" choice of a microphone or an output. */
export const DEFAULT_DEVICE = '';

/**
 * The options of a device Select, *Mic device* and *Output* alike (`audio.capture_devices` and
 * `audio.render_devices` have one shape): `Default: <name>` first, then every device in the
 * recorder's order; a chosen device that is not connected is listed as `<name> (not connected)`
 * (with the name seen earlier in this window, else "Unknown device") and stays selectable.
 */
export function deviceOptions(
  devices: readonly CaptureDevice[] | readonly RenderDevice[],
  chosen: string | null,
  knownNames: ReadonlyMap<string, string> = new Map(),
): { value: string; label: string }[] {
  const def = devices.find((d) => d.is_default);
  const out = [{ value: DEFAULT_DEVICE, label: def ? `Default: ${def.name}` : 'Default' }];
  for (const d of devices) out.push({ value: d.id, label: d.name });
  if (chosen && !devices.some((d) => d.id === chosen)) {
    out.push({ value: chosen, label: `${knownNames.get(chosen) ?? 'Unknown device'} (not connected)` });
  }
  return out;
}

/** The part of a track's settings that says which output it records, if any. */
interface OutputChoice {
  enabled: boolean;
  source: string;
  device: string | null;
}

/**
 * Game and Comms both record the same output (ui-spec 8.1): both on, both on `An output`, and
 * the same device once `Default` (null) is resolved to the device that is the default now. With
 * the default not known (no list yet), two Defaults still count as the same; Default and a named
 * device do not.
 */
export function sameOutput(
  game: OutputChoice,
  comms: OutputChoice,
  outputs: readonly RenderDevice[],
): boolean {
  if (!game.enabled || !comms.enabled || game.source !== 'device' || comms.source !== 'device') return false;
  const def = outputs.find((d) => d.is_default)?.id ?? null;
  const g = game.device ?? def;
  const c = comms.device ?? def;
  if (g === null || c === null) return game.device === comms.device;
  return g === c;
}

/** The exe name of a path or name, lower case: `C:\Games\CS2.exe` is `cs2.exe`. */
export function exeOf(pathOrName: string): string {
  const base = pathOrName.trim().split(/[\\/]/).pop() ?? '';
  return base.toLowerCase();
}

const BAD_EXE_CHARS = /[<>:"/\\|?*\u0000-\u001f]/;

/** A typed exe name for `Add app…`: stored in lower case, must end in `.exe`. */
export function checkExeName(text: string): { ok: true; exe: string } | { ok: false; message: string } {
  const t = text.trim().toLowerCase();
  if (t === '') return { ok: false, message: 'Enter an executable name, like game.exe.' };
  if (BAD_EXE_CHARS.test(t)) return { ok: false, message: 'Enter only the file name, like game.exe.' };
  if (!t.endsWith('.exe') || t.length <= 4) return { ok: false, message: 'Name must end with .exe.' };
  return { ok: true, exe: t };
}

/** Programs for the `Add app…` list: one per exe, without the ones already in `list`. */
export function sessionChoices(
  sessions: readonly { exe: string; name: string }[],
  list: readonly string[],
): { exe: string; name: string }[] {
  const out: { exe: string; name: string }[] = [];
  for (const s of sessions) {
    const exe = exeOf(s.exe);
    if (!exe || list.includes(exe) || out.some((o) => o.exe === exe)) continue;
    out.push({ exe, name: s.name.trim() || exe });
  }
  return out;
}

// ---------------------------------------------------------------------------------------------
// Performance

export interface ReadoutRow {
  label: string;
  value: string;
}

const mb = (bytes: number) => Math.round(bytes / 1e6);

/**
 * The overhead readout (ui-spec 8.1): every value `–` until the first sample. The buffer's
 * limit and seconds held come from the recorder status.
 */
export function performanceRows(
  s: Stats | null,
  buffer: { max_bytes: number; seconds_filled: number } | null,
): ReadoutRow[] {
  const v = (f: (s: Stats) => string) => (s ? f(s) : NO_VALUE);
  return [
    { label: 'CPU', value: v((x) => `${x.cpu_total_percent.toFixed(1)} %`) },
    { label: 'Memory', value: v((x) => `${mb(x.working_set_bytes)} MB / ${mb(x.private_bytes)} MB`) },
    {
      label: 'Replay memory',
      value: v((x) =>
        buffer
          ? `${mb(x.ring_bytes)} / ${mb(buffer.max_bytes)} MB · ${Math.round(buffer.seconds_filled)} s`
          : `${mb(x.ring_bytes)} MB`,
      ),
    },
    { label: 'GPU video encode', value: v((x) => `${Math.round(x.gpu_encode_percent)} %`) },
    { label: 'GPU 3D', value: v((x) => `${Math.round(x.gpu_3d_percent)} %`) },
    { label: 'Encode time', value: v((x) => `${x.encode_ms_avg.toFixed(1)} / ${x.encode_ms_max.toFixed(1)} ms`) },
    {
      label: 'Frames per second',
      value: v((x) => `${x.fps_encoded} · ${x.frames_repeated} repeated · ${x.frames_dropped} dropped`),
    },
    { label: 'Audio', value: v((x) => `${x.audio_gaps} gaps · ${x.audio_late} late`) },
  ];
}

// ---------------------------------------------------------------------------------------------
// General

/** A choice of the Save sound row: no sound, or one of the sounds (D-54). */
export type SaveSoundChoice = 'off' | SaveSoundKind;

export const SAVE_SOUNDS: readonly { value: SaveSoundChoice; label: string }[] = [
  { value: 'off', label: 'Off' },
  { value: 'glint', label: 'Glint' },
  { value: 'bloop', label: 'Bloop' },
  { value: 'marimba', label: 'Marimba' },
];

type SaveSoundSettings = Pick<GeneralSettings, 'save_sound' | 'save_sound_kind'>;

/** The choice the two settings stand for. */
export function saveSoundChoice(g: SaveSoundSettings): SaveSoundChoice {
  if (!g.save_sound) return 'off';
  // A recorder from before there was a choice sends no kind; it would play the first sound.
  return SAVE_SOUNDS.some((o) => o.value === g.save_sound_kind) ? g.save_sound_kind : 'glint';
}

/** Writes a choice into the two settings. Off keeps the sound that was chosen. */
export function setSaveSoundChoice(g: SaveSoundSettings, choice: SaveSoundChoice): void {
  g.save_sound = choice !== 'off';
  if (choice !== 'off') g.save_sound_kind = choice;
}

/** The name of a choice as the row shows it. */
export function saveSoundLabel(choice: SaveSoundChoice): string {
  return SAVE_SOUNDS.find((o) => o.value === choice)?.label ?? '';
}

/** `9.1` from `9.1-full_build-www.gyan.dev`; the text itself when it has no leading number. */
export function shortVersion(version: string): string {
  const m = /^n?(\d+(?:\.\d+)*)/.exec(version.trim());
  return m?.[1] ?? version.trim();
}

/** The FFmpeg status line: `Found · 9.1 · libx264`, or `Not found`. */
export function ffmpegLine(s: FfmpegStatus): string {
  if (!s.found) return 'Not found';
  const parts = ['Found'];
  if (s.version) parts.push(shortVersion(s.version));
  if (s.encoders[0]) parts.push(s.encoders[0]);
  return parts.join(' · ');
}
