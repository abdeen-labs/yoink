// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

// The settings half of the mock backend: `settings.set` with the recorder's restart rules, the
// listings (two displays, encoders, three audio sessions, microphones, outputs), the hotkey check, the
// dialogs, FFmpeg detection and the settings page's own commands. Part of the mock chunk.
//
// `?mock=settings` opens the Settings view with the recorder running. Switches, comma-separated:
// `&settings=nodaemon,refuse,hotkey-taken,noffmpeg,long-path`
//   nodaemon      the recorder is not running (Start recorder starts it)
//   refuse        every settings.set is refused (also `window.__yoinkMock.refuse = true`)
//   hotkey-taken  a new hotkey cannot be registered (also `window.__yoinkMock.hotkeyTaken`)
//   noffmpeg      FFmpeg is not found until one is located
//   long-path     long clips and export folders
// The audio sources (ui-spec 8.1, `An output`); without one, both tracks record chosen apps:
//   game-output   Game records the Windows default output
//   outputs       Game and Comms record a router's game and chat outputs
//   same-output   Game on Default and Comms on the default device by name (the warning)
//   output-gone   Game's stored output is unplugged (its name is known from the first read);
//                 Comms's stored output was never seen (no name)
// The outputs are modeled on a machine with Elgato Wave Link.
// `window.__yoinkMock.pickFolder` / `.pickFile` are what the dialogs return (null: canceled).

import { BackendError } from './backend';
import type {
  AudioSession,
  BufferEstimate,
  CaptureDevice,
  DisplayInfo,
  EncoderInfo,
  FfmpegStatus,
  HotkeyChecked,
  RecorderStatus,
  RenderDevice,
  Settings,
  SettingsInfo,
  SettingsSetResult,
  TrackStatus,
} from './types';
import { captureDisplay, outputHeight } from '../settings-format';

export const settingsSwitches = [
  'nodaemon',
  'refuse',
  'hotkey-taken',
  'noffmpeg',
  'long-path',
  'game-output',
  'outputs',
  'same-output',
  'output-gone',
] as const;
export type SettingsSwitch = (typeof settingsSwitches)[number];

const LATENCY_MS = 30;
const DIALOG_MS = 300;
const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export function pickSettingsSwitches(search: string): Set<SettingsSwitch> {
  const raw = new URLSearchParams(search).get('settings') ?? '';
  const out = new Set<SettingsSwitch>();
  for (const s of raw.split(',')) {
    if ((settingsSwitches as readonly string[]).includes(s.trim())) out.add(s.trim() as SettingsSwitch);
  }
  return out;
}

const LONG_CLIPS = 'D:\\Recordings\\Captured on the living room PC\\Yoink replay clips for the weekly highlight video';

const DISPLAYS: DisplayInfo[] = [
  { id: '\\\\.\\DISPLAY1', name: 'ASUS PG32UCDM', width: 3840, height: 2160, refresh_hz: 239.99, hdr: true, primary: true },
  { id: '\\\\.\\DISPLAY2', name: 'DELL S2721DGF', width: 2560, height: 1440, refresh_hz: 143.98, hdr: false, primary: false },
];

const ENCODERS: EncoderInfo[] = [
  { name: 'NVIDIA H.264 Encoder MFT', vendor: 'nvidia', hardware: true },
  {
    name: 'Intel Quick Sync H.264 Encoder MFT',
    vendor: 'intel',
    hardware: true,
    usable: false,
    reason: 'The Intel graphics are not connected to a display.',
  },
];

const DEVICES: CaptureDevice[] = [
  { id: '{0.0.1.00000000}.{mic-usb}', name: 'Microphone (USB Audio)', is_default: true },
  { id: '{0.0.1.00000000}.{mic-arctis}', name: 'Headset Microphone (Arctis Nova Pro)', is_default: false },
];

// The chosen mic, unplugged: listed only by the first read (the page remembers its name, so it
// shows "Microphone (Blue Yeti) (not connected)"; the recorder lists only connected devices).
const UNPLUGGED: CaptureDevice = { id: '{0.0.1.00000000}.{mic-yeti}', name: 'Microphone (Blue Yeti)', is_default: false };

const OUTPUTS: RenderDevice[] = [
  { id: '{0.0.0.00000000}.{wl-system}', name: 'System (Elgato Virtual Audio)', is_default: true },
  { id: '{0.0.0.00000000}.{wl-voice}', name: 'Voice Chat (Elgato Virtual Audio)', is_default: false },
  { id: '{0.0.0.00000000}.{wl-game}', name: 'Game (Elgato Virtual Audio)', is_default: false },
  { id: '{0.0.0.00000000}.{realtek}', name: 'Speakers (Realtek(R) Audio)', is_default: false },
];
const [OUT_SYSTEM, OUT_VOICE, OUT_GAME] = OUTPUTS.map((d) => d.id) as [string, string, string];

// Game's stored output in `output-gone`: listed only by the first read, like the unplugged mic.
const UNPLUGGED_OUTPUT: RenderDevice = { id: '{0.0.0.00000000}.{headphones-usb}', name: 'Headphones (USB DAC)', is_default: false };
/** Comms's stored output in `output-gone`: never listed, so its name is not known. */
const NEVER_SEEN_OUTPUT = '{0.0.0.00000000}.{gone}';

const OUTPUT_NOT_CONNECTED = 'Output not connected';

const SESSIONS: AudioSession[] = [
  { pid: 1234, exe: 'C:\\Program Files (x86)\\Steam\\steamapps\\common\\Counter-Strike Global Offensive\\game\\bin\\win64\\cs2.exe', name: 'Counter-Strike 2', track: 'game' },
  { pid: 2345, exe: 'C:\\Users\\me\\AppData\\Local\\Discord\\app-1.0.9\\Discord.exe', name: 'Discord', track: 'comms' },
  { pid: 3456, exe: 'C:\\Users\\me\\AppData\\Roaming\\Spotify\\Spotify.exe', name: 'Spotify', track: 'game' },
];

const KEY_NAMES = new Set([
  ...'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789'.split(''),
  ...Array.from({ length: 24 }, (_, i) => `F${i + 1}`),
  'Space', 'Tab', 'Enter', 'Backspace', 'Insert', 'Delete', 'Home', 'End', 'PageUp', 'PageDown',
  'Up', 'Down', 'Left', 'Right', 'PrintScreen', 'ScrollLock', 'Pause',
  ...Array.from({ length: 10 }, (_, i) => `Numpad${i}`),
  'NumpadMultiply', 'NumpadAdd', 'NumpadSubtract', 'NumpadDecimal', 'NumpadDivide',
  'Semicolon', 'Equal', 'Comma', 'Minus', 'Period', 'Slash', 'Backquote', 'BracketLeft', 'Backslash',
  'BracketRight', 'Quote',
]);

function standalone(key: string): boolean {
  return /^F\d+$/.test(key) || /^Numpad/.test(key) || ['PrintScreen', 'ScrollLock', 'Pause', 'Insert', 'Home', 'End', 'PageUp', 'PageDown'].includes(key);
}

/** The recorder's hotkey rules (yoink_proto::hotkey), enough for the mock. */
export function mockHotkeyCheck(text: string): HotkeyChecked {
  const mods = { Ctrl: false, Alt: false, Shift: false, Win: false };
  let key: string | null = null;
  const refuse = (m: string) => new BackendError('invalid_hotkey', m);
  for (const raw of text.split('+')) {
    const t = raw.trim();
    const low = t.toLowerCase();
    if (low === 'ctrl' || low === 'control') mods.Ctrl = true;
    else if (low === 'alt') mods.Alt = true;
    else if (low === 'shift') mods.Shift = true;
    else if (['win', 'meta', 'super', 'cmd'].includes(low)) mods.Win = true;
    else {
      let name = t.replace(/^Key([A-Z])$/i, '$1').replace(/^Digit(\d)$/, '$1').replace(/^Arrow/, '');
      name = [...KEY_NAMES].find((k) => k.toLowerCase() === name.toLowerCase()) ?? '';
      if (!name || key !== null) throw refuse('This key cannot be used');
      key = name;
    }
  }
  if (key === null) throw refuse('Press a key besides Ctrl, Alt, Shift and Win');
  if (!(mods.Ctrl || mods.Alt || mods.Win) && !standalone(key)) throw refuse('Add Ctrl, Alt or Win to this key');
  const parts = [...(Object.keys(mods) as (keyof typeof mods)[]).filter((m) => mods[m]), key];
  return { canonical: parts.join('+'), parts };
}

const RESTART_KEYS = (s: Settings) =>
  JSON.stringify([s.replay.seconds, s.video, s.capture.display, s.audio.bitrate_kbps]);

const lowerList = (l: string[]) => [...new Set(l.map((x) => x.trim().toLowerCase()).filter(Boolean))];

/** `Settings::sanitized`, the parts the page can reach. */
function sanitized(s: Settings): Settings {
  const out = structuredClone(s);
  out.replay.seconds = Math.min(600, Math.max(5, Math.round(out.replay.seconds)));
  if (out.replay.folder_hotkey === out.replay.hotkey) out.replay.folder_hotkey = null;
  out.video.bitrate_kbps = Math.min(150000, Math.max(2000, Math.round(out.video.bitrate_kbps)));
  out.audio.mic.gain_db = Math.min(20, Math.max(-20, out.audio.mic.gain_db));
  out.audio.comms.apps = lowerList(out.audio.comms.apps);
  out.audio.game.exclude = lowerList(out.audio.game.exclude);
  out.games.always = lowerList(out.games.always);
  out.games.never = lowerList(out.games.never);
  return out;
}

/**
 * The buffer figures of `Settings::buffer_typical_bytes` / `buffer_limit_bytes`, enough for the
 * mock. The status's buffer limit uses the same numbers, so the Performance table and the Video
 * section's "at most" agree.
 */
function estimateOf(x: Settings): BufferEstimate {
  const c = sanitized(x);
  const video = c.video.bitrate_kbps * 1000;
  const audio = 3 * c.audio.bitrate_kbps * 1000;
  const peak = c.video.rate_control === 'vbr' ? (video * 3) / 2 : (video * 11) / 10;
  const secs = c.replay.seconds;
  return {
    typical_bytes: Math.floor(((video + audio) / 8) * secs),
    limit_bytes: Math.floor((((peak / 8) * (secs + 2) * 11) / 10) + (audio / 8) * (secs + 2) + 8 * 1024 * 1024),
  };
}

export interface MockSettingsHooks {
  settings: Settings;
  status(): RecorderStatus | null;
  setStatus(s: RecorderStatus): void;
}

export interface MockSettings {
  set(next: Settings): Promise<SettingsSetResult>;
  suspend(on: boolean): void;
  /** A status as the recorder would report it with the current settings. */
  follow(st: RecorderStatus): RecorderStatus;
  displays(): DisplayInfo[];
  encoders(): EncoderInfo[];
  devices(): CaptureDevice[];
  renderDevices(): RenderDevice[];
  sessions(): AudioSession[];
  ffmpegStatus(): Promise<FfmpegStatus>;
  estimate(s: Settings): Promise<BufferEstimate>;
  hotkeyCheck(text: string): Promise<HotkeyChecked>;
  pickFolder(): Promise<string | null>;
  pickFile(): Promise<string | null>;
  ffmpegRecheck(): Promise<FfmpegStatus>;
  info(): Promise<SettingsInfo>;
}

export function createMockSettings(switches: Set<SettingsSwitch>, hooks: MockSettingsHooks): MockSettings {
  const mock = Object.assign(window.__yoinkMock ?? { editSaves: [] }, {
    refuse: switches.has('refuse'),
    hotkeyTaken: switches.has('hotkey-taken'),
    pickFile: 'C:\\Tools\\ffmpeg\\bin\\ffmpeg.exe',
  });
  window.__yoinkMock = mock;
  const s = hooks.settings;
  if (switches.has('long-path')) {
    s.general.clips_dir = LONG_CLIPS;
    s.export.dir = `${LONG_CLIPS}\\Shared exports for Discord and the team channel`;
  }
  s.audio.mic.device = UNPLUGGED.id;
  if (switches.has('game-output')) s.audio.game.source = 'device';
  if (switches.has('outputs')) {
    Object.assign(s.audio.game, { source: 'device', device: OUT_GAME });
    Object.assign(s.audio.comms, { source: 'device', device: OUT_VOICE });
  }
  if (switches.has('same-output')) {
    Object.assign(s.audio.game, { source: 'device', device: null });
    Object.assign(s.audio.comms, { source: 'device', device: OUT_SYSTEM });
  }
  if (switches.has('output-gone')) {
    Object.assign(s.audio.game, { source: 'device', device: UNPLUGGED_OUTPUT.id });
    Object.assign(s.audio.comms, { source: 'device', device: NEVER_SEEN_OUTPUT });
  }
  let deviceReads = 0;
  let outputReads = 0;
  /** Track statuses this mock wrote for `An output`, and the app-mode ones they replaced. */
  const ofOutput = new WeakSet<TrackStatus>();
  const appMode: Partial<Record<'game' | 'comms', TrackStatus>> = {};
  let suspended = false;
  let ffmpegFound = !switches.has('noffmpeg');

  /** The name of the microphone the settings choose (the Windows default when none is). */
  function micName(): string {
    const chosen = s.audio.mic.device;
    const all = [...DEVICES, UNPLUGGED];
    const d = chosen ? all.find((x) => x.id === chosen) : DEVICES.find((x) => x.is_default);
    return d?.name ?? 'Default';
  }

  /**
   * A Game or Comms status as the recorder reports it: in device mode the output's name (feeds
   * 1) or "Output not connected" (feeds 0); otherwise the app-mode status it had before.
   */
  function track(role: 'game' | 'comms', st: TrackStatus): TrackStatus {
    if (!ofOutput.has(st)) appMode[role] = st;
    const a = s.audio[role];
    const apps = appMode[role] ?? st;
    if (a.source !== 'device') return { ...apps, enabled: a.enabled };
    const d = a.device === null ? OUTPUTS.find((x) => x.is_default) : OUTPUTS.find((x) => x.id === a.device);
    const out: TrackStatus = d
      ? { enabled: a.enabled, feeds: 1, description: d.name }
      : { enabled: a.enabled, feeds: 0, description: OUTPUT_NOT_CONNECTED };
    ofOutput.add(out);
    return out;
  }

  /** `st` as the recorder would report it with the current settings. */
  function follow(st: RecorderStatus): RecorderStatus {
    const registered = !suspended && !(mock.hotkeyTaken && s.replay.hotkey !== 'Alt+S');
    const warnings = st.warnings.filter((w) => w !== 'hotkey_unregistered');
    if (!registered && !suspended) warnings.push('hotkey_unregistered');
    const display = captureDisplay(DISPLAYS, s.capture.display);
    const height = outputHeight(s.video.resolution, display?.height ?? null) ?? 1080;
    const width = display ? Math.round((height * display.width) / display.height / 2) * 2 : Math.round((height * 16) / 9);
    const limit = estimateOf(s).limit_bytes;
    return {
      ...st,
      warnings,
      hotkey: { combo: s.replay.hotkey, registered, mode: s.replay.hotkey_mode },
      folder_hotkey: s.replay.folder_hotkey
        ? { combo: s.replay.folder_hotkey, registered: !suspended && !mock.hotkeyTaken, mode: 'register' }
        : null,
      video: st.video && { ...st.video, width, height, fps: s.video.fps, bitrate_kbps: s.video.bitrate_kbps },
      buffer: {
        ...st.buffer,
        seconds: s.replay.seconds,
        seconds_filled: Math.min(st.buffer.seconds_filled, s.replay.seconds),
        bytes: Math.min(st.buffer.bytes, limit),
        max_bytes: limit,
      },
      audio: {
        game: track('game', st.audio.game),
        comms: track('comms', st.audio.comms),
        mic: { ...st.audio.mic, enabled: s.audio.mic.enabled, description: micName() },
      },
    };
  }

  function hotkeyStatus(): void {
    const st = hooks.status();
    if (st) hooks.setStatus(follow(st));
  }

  function ffmpeg(): FfmpegStatus {
    if (!ffmpegFound) {
      return {
        found: false,
        path: null,
        version: null,
        source: null,
        encoders: [],
        error: 'FFmpeg was not found. Set its location in Settings or put ffmpeg.exe on PATH.',
      };
    }
    const setting = s.export.ffmpeg_path;
    return {
      found: true,
      path: setting ?? 'C:\\ffmpeg\\bin\\ffmpeg.exe',
      version: '9.1-full_build-www.gyan.dev',
      source: setting ? 'setting' : 'path',
      encoders: ['libx264', 'h264_nvenc'],
      error: null,
    };
  }

  return {
    async set(next) {
      if (mock.refuse) {
        throw new BackendError('internal', 'The settings file could not be written (mock).');
      }
      const clean = sanitized(next);
      const restarted = RESTART_KEYS(clean) !== RESTART_KEYS(s);
      Object.assign(s, clean);
      hotkeyStatus();
      return { settings: structuredClone(s), restarted };
    },
    suspend(on) {
      suspended = on;
      hotkeyStatus();
    },
    displays: () => structuredClone(DISPLAYS),
    encoders: () => structuredClone(ENCODERS),
    devices: () => structuredClone(deviceReads++ === 0 ? [...DEVICES, UNPLUGGED] : DEVICES),
    renderDevices: () =>
      structuredClone(outputReads++ === 0 && switches.has('output-gone') ? [...OUTPUTS, UNPLUGGED_OUTPUT] : OUTPUTS),
    sessions: () => structuredClone(SESSIONS),
    async ffmpegStatus() {
      await delay(LATENCY_MS);
      return ffmpeg();
    },
    follow,
    async estimate(x) {
      await delay(LATENCY_MS);
      return estimateOf(x);
    },
    async hotkeyCheck(text) {
      return mockHotkeyCheck(text);
    },
    async pickFolder() {
      await delay(DIALOG_MS);
      return mock.pickFolder ?? null;
    },
    async pickFile() {
      await delay(DIALOG_MS);
      return mock.pickFile ?? null;
    },
    async ffmpegRecheck() {
      await delay(DIALOG_MS);
      // A located FFmpeg is found; otherwise the search fails as before.
      if (s.export.ffmpeg_path) ffmpegFound = true;
      return ffmpeg();
    },
    async info() {
      return {
        default_clips_dir: 'C:\\Users\\me\\Videos\\Yoink',
        logs_dir: 'C:\\Users\\me\\AppData\\Local\\Yoink\\logs',
        notices: true,
      };
    },
  };
}
