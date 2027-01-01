// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

// TypeScript mirrors of the JSON shapes in crates/yoink-proto (status.rs, ipc.rs, settings/)
// and of the UI backend's own commands (apps/ui/src-tauri). Field names are the wire names.

// ---------------------------------------------------------------------------------------------
// Errors

/** Daemon error codes (`yoink_proto::ipc::ErrorCode`). */
export type DaemonErrorCode =
  | 'bad_request'
  | 'unknown_method'
  | 'not_buffering'
  | 'buffer_empty'
  | 'save_in_progress'
  | 'save_failed'
  | 'hotkey_taken'
  | 'invalid_settings'
  | 'no_encoder'
  | 'capture_failed'
  | 'internal';

/** Codes produced by the UI backend's pipe client. */
export type ClientErrorCode = 'not_connected' | 'disconnected' | 'timeout';

/**
 * Codes of the library commands (src-tauri/src/library). FFmpeg failures carry
 * `yoink_export::ExportError::code()`.
 */
export type LibraryErrorCode =
  | 'outside_library'
  | 'not_found'
  | 'invalid_name'
  | 'name_taken'
  | 'missing'
  | 'invalid_path'
  | 'io'
  | 'ffmpeg_not_found'
  | 'ffmpeg_unusable'
  | 'ffmpeg_failed'
  | 'invalid_request'
  | 'timed_out'
  | 'stalled'
  | 'canceled'
  // Export (src-tauri/src/export; ExportError::code()).
  | 'too_long'
  | 'over_target'
  | 'busy'
  | 'dir_not_allowed'
  // Settings page (src-tauri/src/settings).
  | 'invalid_hotkey'
  // Mock backend only: the editor's synthetic media has not been generated.
  | 'dev_media_missing';

/** Codes of the update commands (src-tauri/src/update); `busy` is shared with export. */
export type UpdateErrorCode =
  /** This copy never checks (a development build or a test profile). */
  | 'update_off'
  /** There is nothing to install. */
  | 'update_none'
  /** A portable copy cannot install in place. */
  | 'update_portable';

export type ErrorCode = DaemonErrorCode | ClientErrorCode | LibraryErrorCode | UpdateErrorCode;

/** `IpcError` on the wire, and `IpcErrorDto` from `daemon_request`. */
export interface IpcError {
  code: ErrorCode;
  message: string;
}

// ---------------------------------------------------------------------------------------------
// Status, stats, meters, saves (status.rs)

export type RecorderState = 'starting' | 'buffering' | 'paused' | 'waiting' | 'error';
export type PausedReason = 'user' | 'locked' | 'sleep';
/** Known values of `RecorderStatus.warnings`; others may appear. */
export type Warning = 'hotkey_unregistered' | 'game_elevated' | 'picture_hidden';
export type HotkeyMode = 'register' | 'hook';

export interface GameInfo {
  name: string;
  exe: string;
  pid: number;
}

export interface VideoStatus {
  width: number;
  height: number;
  fps: number;
  bitrate_kbps: number;
  encoder: string;
  source_hdr: boolean;
}

export interface BufferStatus {
  seconds: number;
  seconds_filled: number;
  bytes: number;
  max_bytes: number;
}

export interface TrackStatus {
  enabled: boolean;
  feeds: number;
  description: string;
}

export type TrackRole = 'game' | 'comms' | 'mic';

export interface AudioStatus {
  game: TrackStatus;
  comms: TrackStatus;
  mic: TrackStatus;
}

export interface HotkeyStatus {
  combo: string;
  registered: boolean;
  mode: HotkeyMode;
}

export interface RecorderStatus {
  state: RecorderState;
  error: IpcError | null;
  paused_reason: PausedReason | null;
  warnings: string[];
  game: GameInfo | null;
  video: VideoStatus | null;
  buffer: BufferStatus;
  audio: AudioStatus;
  hotkey: HotkeyStatus;
  /** The hotkey that opens the clips folder, when one is set. */
  folder_hotkey: HotkeyStatus | null;
  clips_dir: string;
}

export interface Stats {
  cpu_core_percent: number;
  cpu_total_percent: number;
  working_set_bytes: number;
  private_bytes: number;
  ring_bytes: number;
  gpu_encode_percent: number;
  gpu_3d_percent: number;
  fps_encoded: number;
  frames_repeated: number;
  frames_dropped: number;
  encode_ms_avg: number;
  encode_ms_max: number;
  audio_gaps: number;
  audio_late: number;
  uptime_s: number;
}

/** Peak dBFS per track, `[left, right]`; -120 is silence. */
export interface Meters {
  game: [number, number];
  comms: [number, number];
  mic: [number, number];
}

/** dBFS value the daemon uses for silence. */
export const SILENCE_DBFS = -120;

export interface ClipSaved {
  path: string;
  clip_id: string;
  duration_s: number;
  bytes: number;
  game: string | null;
  created_utc: string;
  save_ms: number;
}

// ---------------------------------------------------------------------------------------------
// Settings (settings/mod.rs)

export type CaptureWhen = 'always' | 'games_only';
export type CaptureMode = 'display' | 'game_window';
export type Resolution = 'native' | '2160p' | '1440p' | '1080p' | '720p';
export type RateControl = 'vbr' | 'cbr';
export type EncoderChoice = 'auto' | 'nvidia' | 'amd' | 'intel';
export type EncoderPreset = 'performance' | 'balanced' | 'quality';
/**
 * `all_other`: every app except the Comms apps and the Never record list ("All apps except
 * Comms"); `device`: everything that plays on one output device (`GameAudioSettings.device`).
 */
export type GameAudioSource = 'all_other' | 'device';
/** `apps`: the chosen apps; `device`: everything that plays on one output device. */
export type CommsAudioSource = 'apps' | 'device';
export type GpuPriority = 'low' | 'normal';
/** The save sounds (D-54). */
export type SaveSoundKind = 'glint' | 'bloop' | 'marimba';

export interface GeneralSettings {
  start_with_windows: boolean;
  clips_dir: string | null;
  save_toast: boolean;
  save_sound: boolean;
  /** The sound that plays after a save; kept while `save_sound` is off. */
  save_sound_kind: SaveSoundKind;
  /** The window checks GitHub for a newer version once a day (D-57). */
  check_for_updates: boolean;
}

export interface ReplaySettings {
  seconds: number;
  /** A clip starts where the last one ended, so nothing is saved twice (D-64). */
  only_new: boolean;
  hotkey: string;
  hotkey_mode: HotkeyMode;
  /** Opens the clips folder; null when there is none. */
  folder_hotkey: string | null;
}

export interface CaptureSettings {
  when: CaptureWhen;
  /** `"auto"` or a display id from `displays.list`. */
  display: string;
  cursor: boolean;
  mode: CaptureMode;
}

export interface VideoSettings {
  resolution: Resolution;
  fps: number;
  bitrate_kbps: number;
  rate_control: RateControl;
  encoder: EncoderChoice;
  preset: EncoderPreset;
  hdr_tonemap: boolean;
}

export interface MicSettings {
  enabled: boolean;
  device: string | null;
  gain_db: number;
}

export interface CommsSettings {
  enabled: boolean;
  source: CommsAudioSource;
  /**
   * With `source: 'device'`: the render endpoint id of `audio.render_devices`; null follows the
   * Windows default output. Kept whatever the source is.
   */
  device: string | null;
  /** Kept whatever the source is. */
  apps: string[];
}

export interface GameAudioSettings {
  enabled: boolean;
  source: GameAudioSource;
  /** As `CommsSettings.device`. */
  device: string | null;
  /** Kept whatever the source is. */
  exclude: string[];
}

export interface AudioSettings {
  bitrate_kbps: number;
  mic: MicSettings;
  comms: CommsSettings;
  game: GameAudioSettings;
}

export interface GamesSettings {
  always: string[];
  never: string[];
}

export interface PerformanceSettings {
  gpu_priority: GpuPriority;
}

export interface ExportSettings {
  ffmpeg_path: string | null;
  dir: string | null;
  copy_to_clipboard: boolean;
  /** `full`, `10mb`, `20mb`, `50mb`, `100mb`, `1gb` or `custom:<megabytes>`. */
  last_preset: string;
  /** The size of the copies made for sharing, in the form of `last_preset`. */
  share_preset: string;
}

export interface Settings {
  version: number;
  general: GeneralSettings;
  replay: ReplaySettings;
  capture: CaptureSettings;
  video: VideoSettings;
  audio: AudioSettings;
  games: GamesSettings;
  performance: PerformanceSettings;
  export: ExportSettings;
}

// ---------------------------------------------------------------------------------------------
// Other IPC payloads (ipc.rs)

export type Topic = 'status' | 'stats' | 'meters' | 'clips';

/** `{}` params or result. */
export type Empty = Record<string, never>;

export interface HelloResult {
  daemon_version: string;
  protocol: number;
  pid: number;
  profile: string;
}

export interface CaptureDevice {
  id: string;
  name: string;
  is_default: boolean;
}

/** One entry of `audio.render_devices`: an active output device (the default first). */
export interface RenderDevice {
  id: string;
  name: string;
  is_default: boolean;
}

export type SessionTrack = 'game' | 'comms' | 'none';

export interface AudioSession {
  pid: number;
  exe: string;
  name: string;
  track: SessionTrack;
}

export interface DisplayInfo {
  id: string;
  name: string;
  width: number;
  height: number;
  refresh_hz: number;
  hdr: boolean;
  primary: boolean;
}

export interface EncoderInfo {
  name: string;
  vendor: string;
  hardware: boolean;
  /**
   * False when the encoder is listed but cannot be used, with `reason`. The recorder does not
   * send these yet (every listed encoder counts as usable); the mock does.
   */
  usable?: boolean;
  reason?: string;
}

export interface SettingsSetResult {
  settings: Settings;
  restarted: boolean;
}

/** Every daemon method the frontend may call, with its params and result. */
export interface Methods {
  'status.get': { params: Empty; result: RecorderStatus };
  'stats.get': { params: Empty; result: Stats };
  'settings.get': { params: Empty; result: Settings };
  'settings.set': { params: { settings: Settings }; result: SettingsSetResult };
  'hotkey.suspend': { params: { suspended: boolean }; result: Empty };
  'clip.save': { params: { seconds?: number }; result: ClipSaved };
  'buffer.set_paused': { params: { paused: boolean }; result: RecorderStatus };
  'audio.capture_devices': { params: Empty; result: CaptureDevice[] };
  'audio.render_devices': { params: Empty; result: RenderDevice[] };
  'audio.sessions': { params: Empty; result: AudioSession[] };
  'displays.list': { params: Empty; result: DisplayInfo[] };
  'encoders.list': { params: Empty; result: EncoderInfo[] };
  /** Plays a save sound once, as a save does. */
  'sound.preview': { params: { kind: SaveSoundKind }; result: Empty };
  'daemon.shutdown': { params: Empty; result: Empty };
}

export type Method = keyof Methods;
export type ParamsOf<M extends Method> = Methods[M]['params'];
export type ResultOf<M extends Method> = Methods[M]['result'];

// ---------------------------------------------------------------------------------------------
// UI backend commands (apps/ui/src-tauri/src/commands.rs)

/** `daemon_connection()` and the `daemon://connection` event. */
export interface ConnectionInfo {
  connected: boolean;
  daemon_version?: string;
  profile?: string;
}

export interface AppInfo {
  version: string;
  profile: string;
  debug: boolean;
}

export type LaunchView = 'clips' | 'settings' | 'editor';

/** `launch_args()` and the `app://launch` event. */
export interface LaunchArgs {
  view: LaunchView;
  clip: string | null;
}

// ---------------------------------------------------------------------------------------------
// Library commands (apps/ui/src-tauri/src/library)

/** A filmstrip sprite: `tiles` frames side by side; tile `i` shows the frame at `i * interval_s`. */
export interface FilmstripInfo {
  path: string;
  tiles: number;
  tile_width: number;
  tile_height: number;
  interval_s: number;
}

export interface ClipEntry {
  /** Absolute path. */
  path: string;
  /** With extension. */
  file_name: string;
  /** From the Yoink metadata; else a stable hash of path, size and modified time. */
  clip_id: string;
  /** The game, `Desktop`, the user's file name, or the file name of an unreadable file. */
  title: string;
  game: string | null;
  /** The user renamed the file. */
  custom_name: boolean;
  /** Unix ms. */
  created_ms: number;
  duration_s: number;
  bytes: number;
  width: number;
  height: number;
  fps: number;
  /** Track names in file order. */
  audio_tracks: string[];
  /** False: the file could not be read as a clip; numeric fields are 0. */
  readable: boolean;
  /**
   * The picture stands still in part of the clip: a game in exclusive fullscreen had the screen
   * to itself and only the sound was recorded (the clip's `video.picture_frozen`).
   */
  picture_frozen: boolean;
  /** Absolute path of the cached thumbnail, if it already exists. */
  thumb: string | null;
  /** The cached filmstrip, if it already exists. */
  strip: FilmstripInfo | null;
}

export type LibraryState = 'ok' | 'missing' | 'unreadable';

export interface LibraryListing {
  /** The clips directory, absolute. */
  dir: string;
  state: LibraryState;
  /** True when `general.clips_dir` is not set. */
  default_dir: boolean;
  /** OS message when unreadable. */
  error: string | null;
  /** Newest first. */
  clips: ClipEntry[];
  total_bytes: number;
}

export interface DeleteResult {
  deleted: string[];
  failed: { path: string; message: string }[];
}

export interface FfmpegStatus {
  found: boolean;
  path: string | null;
  version: string | null;
  /** `setting`, `bundled` or `path`. */
  source: string | null;
  encoders: string[];
  error: string | null;
}

// ---------------------------------------------------------------------------------------------
// Settings page commands (apps/ui/src-tauri/src/settings)

/** `settings_estimate(settings)`: the recorder's own buffer figures. */
export interface BufferEstimate {
  typical_bytes: number;
  limit_bytes: number;
}

/** `hotkey_check(text)`; a refused combination rejects with `invalid_hotkey` and a sentence. */
export interface HotkeyChecked {
  /** `Ctrl+Shift+F9`. */
  canonical: string;
  /** Keycap labels: `["Ctrl", "Shift", "F9"]`. */
  parts: string[];
}

/** A file type of `pick_file`: `{ name: 'FFmpeg', pattern: 'ffmpeg.exe' }`. */
export interface FileFilter {
  name: string;
  pattern: string;
}

/** `settings_info()`. */
export interface SettingsInfo {
  /** The clips folder used when `general.clips_dir` is not set. */
  default_clips_dir: string;
  logs_dir: string;
  /** A license file is next to the program. */
  notices: boolean;
}

// ---------------------------------------------------------------------------------------------
// Editor commands (apps/ui/src-tauri/src/editor)

/** Role of an audio track in the editor; `other` for tracks beyond the three Yoink records. */
export type EditorTrackRole = TrackRole | 'other';

export interface EditorTrack {
  /** Zero-based audio track index (`0:a:<index>`). */
  index: number;
  role: EditorTrackRole;
  name: string;
  channels: number;
  sample_rate: number;
  /** The track has no samples. */
  empty: boolean;
}

/** `edits\<clip_id>.json` (yoink_proto::Trim). */
export interface Trim {
  in_s: number;
  out_s: number;
}

/** What is kept of the picture, in pixels of the clip's video (yoink_proto::Crop). */
export interface Crop {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** yoink_proto::TrackEdit. A gain at or below -60 dB is silence. */
export interface TrackEdit {
  role: TrackRole;
  gain_db: number;
  muted: boolean;
  solo: boolean;
}

/** yoink_proto::EditState. */
export interface EditState {
  version: number;
  clip_id: string;
  trim: Trim | null;
  /** null: the whole picture. */
  crop: Crop | null;
  /** Game, Comms, Mic in that order. */
  tracks: TrackEdit[];
}

/** `clip_open(path)`. */
export interface ClipOpen {
  clip: ClipEntry;
  /** The file is a clip of the library (rename is offered only then). */
  in_library: boolean;
  /** Edits can be saved into the file: a clip of the library that Yoink recorded. */
  can_save: boolean;
  duration_s: number;
  fps: number;
  width: number;
  height: number;
  /** `H.264`. */
  video_codec: string;
  tracks: EditorTrack[];
  edit: EditState;
  /** FFmpeg can be used (preview audio, peaks, filmstrip, export). */
  ffmpeg: boolean;
}

/** `clip_save_plan(path, trim, crop)`: what saving a trim and a crop into the file keeps. */
export interface SavePlan {
  /** Start of the kept part: where the trim starts with a crop, else there or up to a second before. */
  in_s: number;
  out_s: number;
  /** Length of the clip now. */
  duration_s: number;
  /** Size of the picture after the save. */
  width: number;
  height: number;
  /** The picture is encoded again, for a crop. */
  encodes: boolean;
  /** False when the whole clip is kept. */
  changes: boolean;
}

/** `clip://save-progress`: a save that encodes; `exportCancel(job)` stops it. */
export interface SaveProgress {
  job: number;
  fraction: number;
}

/** `clip_peaks(path, track)`: 0..32767 per bucket, bucket 0 at time 0. */
export interface PeaksDto {
  per_second: number;
  values: number[];
}

// ---------------------------------------------------------------------------------------------
// Export commands (apps/ui/src-tauri/src/export; types of crates/yoink-export)

/** `yoink_export::Preset`. Sizes are decimal: 20 MB is 20,000,000 bytes. */
export type ExportPreset = { kind: 'full_quality'; keep_tracks: boolean } | { kind: 'target_size'; bytes: number };

/** `yoink_export::TrackMix`: one audio track by file index; tracks not listed are left out. */
export interface TrackMix {
  index: number;
  gain_db: number;
  muted: boolean;
}

export interface VideoPlan {
  copy: boolean;
  width: number;
  height: number;
  fps: number;
  bitrate_bps: number;
  /** FFmpeg encoder name, or `copy`. */
  encoder: string;
  two_pass: boolean;
}

export interface AudioPlan {
  copy: boolean;
  mix_to_one: boolean;
  bitrate_bps: number;
  /** Audio streams in the output; 0 = no audio. */
  tracks: number;
}

/** `yoink_export::ExportPlan` without its FFmpeg argument lists. */
export interface ExportPlan {
  file_copy: boolean;
  video: VideoPlan;
  audio: AudioPlan;
  in_s: number;
  out_s: number;
  duration_s: number;
  /** The planner's estimate; the file's size for a file copied as it is. */
  estimated_bytes: number;
}

/** One row of `export_plans`, in the order of the presets asked for. */
export type ExportPlanRow = { ok: true; plan: ExportPlan } | { ok: false; code: ErrorCode; message: string };

export interface ExportPlansArgs {
  input: string;
  /** null: the whole clip. */
  trim: Trim | null;
  /** null: the whole picture. */
  crop: Crop | null;
  tracks: TrackMix[];
  presets: ExportPreset[];
}

/** `export_defaults()`, read from settings.json. */
export interface ExportDefaults {
  /** The export folder (`export.dir`, else `<clips dir>\Exports`). */
  dir: string;
  copy_to_clipboard: boolean;
  /** `full`, `10mb`, `20mb`, `50mb`, `100mb`, `1gb` or `custom:<megabytes>`. */
  last_preset: string;
  /** The size of the copies made for sharing, in the same form. */
  share_preset: string;
}

export interface ExportStartArgs {
  input: string;
  trim: Trim | null;
  crop: Crop | null;
  tracks: TrackMix[];
  preset: ExportPreset;
  /** Without `.mp4`; the backend sanitizes it and picks `name (2).mp4` if the name is taken. */
  file_stem: string;
  /** null: the export folder of the settings; else a folder `export_pick_folder` returned. */
  dir: string | null;
  copy_to_clipboard: boolean;
}

export interface ExportStarted {
  job: number;
  /** Where the file will be saved. */
  output: string;
}

/** `yoink_export::Stage`. */
export type ExportStage =
  | { kind: 'copying' }
  | { kind: 'mixing' }
  | { kind: 'encoding'; pass: number; passes: number }
  | { kind: 'retrying'; attempt: number; over_percent: number }
  | { kind: 'finishing' };

/** `export://progress`: at most ten a second; every change of stage is sent. */
export interface ExportProgress {
  job: number;
  stage: ExportStage;
  /** 0..1 of the whole job (a retry starts again at 0). */
  fraction: number;
}

/** `export://finished`, sent exactly once per job. */
export type ExportFinished =
  | {
      job: number;
      ok: true;
      /** The final path (it may differ from the one export_start answered). */
      output: string;
      bytes: number;
      attempts: number;
      copied: boolean;
      copy_error: string | null;
    }
  | {
      job: number;
      ok: false;
      code: ErrorCode;
      message: string;
      details: string | null;
    };

/** One clip of `export_start_batch`, with its own trim, crop and mix. */
export interface BatchItem {
  input: string;
  trim: Trim | null;
  crop: Crop | null;
  tracks: TrackMix[];
  /** Without `.mp4`; sanitized, and numbered when the name is taken, like a single export. */
  file_stem: string;
}

/** `export_start_batch`: several clips in one job, one after the other, at one size. */
export interface BatchStartArgs {
  items: BatchItem[];
  preset: ExportPreset;
  /** null: the export folder of the settings; else a folder `export_pick_folder` returned. */
  dir: string | null;
  /** All saved files go on the clipboard together at the end (not after a stop). */
  copy_to_clipboard: boolean;
  /**
   * Copies for sharing (D-61): they go to the cache instead of an export folder (`dir` is not
   * looked at), always onto the clipboard, and are removed after a day.
   */
  share?: boolean;
}

export interface BatchStarted {
  job: number;
  items: number;
}

/** `export://batch-progress`: the clip being exported and its progress. */
export interface BatchProgress {
  job: number;
  /** Index into the items, from 0. */
  item: number;
  items: number;
  stage: ExportStage;
  /** 0..1 of this clip. */
  fraction: number;
}

/** How one clip of a batch ended. */
export type BatchResult =
  | { item: number; ok: true; output: string; bytes: number }
  | { item: number; ok: false; code: ErrorCode; message: string; details: string | null };

/** `export://batch-finished`, sent exactly once per batch. */
export interface BatchFinished {
  job: number;
  /** Stopped by the user: the clip that was running and the ones after it are not listed. */
  canceled: boolean;
  /** One per clip that was tried, in order. */
  results: BatchResult[];
  copied: boolean;
  copy_error: string | null;
}

// ---------------------------------------------------------------------------------------------
// Updates (apps/ui/src-tauri/src/update)

/** How this copy of Yoink gets updates (D-57). */
export type UpdateChannel = 'installed' | 'portable' | 'off';
export type UpdatePhase = 'idle' | 'checking' | 'downloading' | 'installing';

export interface UpdateAvailable {
  /** The newer version, for example "0.2.0". */
  version: string;
  /**
   * Its section of CHANGELOG.md (the Markdown subset of lib/changelog.ts); "" when none came with
   * it. Text from the network: never render it as HTML.
   */
  notes: string;
  /** When it was published (RFC 3339), if known. */
  published: string | null;
}

export interface UpdateProgress {
  /** Bytes received so far. */
  received: number;
  /** Bytes in total, when the server said. */
  total: number | null;
}

/** `update_status()`, `update_check()` and the `update://status` event. */
export interface UpdateStatus {
  channel: UpdateChannel;
  /** The running version. */
  current: string;
  phase: UpdatePhase;
  /** A newer version found by the last check; null when up to date or never checked. */
  available: UpdateAvailable | null;
  /** When the last check finished successfully (RFC 3339), also from an earlier run; null when never. */
  checked_at: string | null;
  /** A sentence about the last check or install that failed; null otherwise. The next attempt clears it. */
  error: string | null;
  /** Only while phase is 'downloading'. */
  progress: UpdateProgress | null;
}

/** Events a Backend delivers, by name. Daemon events use the daemon's event names. */
export interface BackendEvents {
  connection: ConnectionInfo;
  status: RecorderStatus;
  stats: Stats;
  meters: Meters;
  'clip.saved': ClipSaved;
  launch: LaunchArgs;
  /** `export://progress` (UI backend). */
  'clip.save-progress': SaveProgress;
  'export.progress': ExportProgress;
  /** `export://finished` (UI backend), once per job. */
  'export.finished': ExportFinished;
  /** `export://batch-progress` (UI backend). */
  'export.batch-progress': BatchProgress;
  /** `export://batch-finished` (UI backend), once per batch. */
  'export.batch-finished': BatchFinished;
  /** `update://status` (UI backend): the whole status, whenever anything in it changes. */
  'update.status': UpdateStatus;
}

export type BackendEvent = keyof BackendEvents;
