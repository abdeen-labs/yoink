// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

// The recorder's default settings (architecture 13), for the settings page before the
// recorder has ever answered and for the mock backend.

import type { Settings } from './api/types';

/** The defaults of yoink_proto's Settings. */
export function defaultSettings(): Settings {
  return {
    version: 1,
    general: { start_with_windows: true, clips_dir: null, save_toast: true, save_sound: false, save_sound_kind: 'glint', check_for_updates: true },
    replay: { seconds: 30, hotkey: 'Alt+S', hotkey_mode: 'register' },
    capture: { when: 'always', display: 'auto', cursor: true, mode: 'display' },
    video: {
      resolution: '1080p',
      fps: 60,
      bitrate_kbps: 20000,
      rate_control: 'vbr',
      encoder: 'auto',
      preset: 'balanced',
      hdr_tonemap: true,
    },
    audio: {
      bitrate_kbps: 160,
      mic: { enabled: true, device: null, gain_db: 0 },
      comms: {
        enabled: true,
        source: 'apps',
        device: null,
        apps: [
          'discord.exe',
          'discordptb.exe',
          'discordcanary.exe',
          'ts3client_win64.exe',
          'teamspeak.exe',
          'mumble.exe',
        ],
      },
      game: {
        enabled: true,
        source: 'game_only',
        device: null,
        exclude: [
          'steelseriessonar.exe',
          'steelseriesgg.exe',
          'voicemeeter.exe',
          'voicemeeterpro.exe',
          'voicemeeter8.exe',
          'wavelink.exe',
          'audiorelay.exe',
        ],
      },
    },
    games: { always: [], never: [] },
    performance: { gpu_priority: 'low' },
    export: { ffmpeg_path: null, dir: null, copy_to_clipboard: true, last_preset: '20mb' },
  };
}
