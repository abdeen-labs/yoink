// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Which parts of the daemon a settings change touches (architecture 11.2, 13).
//!
//! The *restart set* (`replay.seconds`, everything under `video`, `capture.display`,
//! `audio.bitrate_kbps`; `Settings::restart_required`) stops the pipeline, drops the ring and
//! starts again. Everything else applies live. A restart rebuilds the pipeline from the new
//! settings, so the live appliers that only touch the pipeline (audio routing, cursor, GPU
//! priority) are not needed on top of it; the others (hotkey, clips folder, autostart, ...) are.

use yoink_proto::settings::Settings;

/// What to apply for one change. Compare both sides after sanitizing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Restart the pipeline.
    pub restart: bool,
    /// Re-register the hotkeys (`replay.hotkey`, `replay.folder_hotkey`).
    pub hotkey: bool,
    /// `replay.hotkey_mode`.
    pub hotkey_mode: bool,
    /// `replay.only_new`, live: the next save follows it.
    pub only_new: bool,
    /// The clips folder (`general.clips_dir`).
    pub clips_dir: bool,
    /// `capture.cursor`, live on the running capture.
    pub cursor: bool,
    /// Audio routing, live through `AudioEngine::set_policy` (`audio.*` except the bitrate:
    /// tracks enabled, sources and output devices, comms apps, exclusions, mic device and gain).
    pub audio: bool,
    /// `capture.when`.
    pub capture_when: bool,
    /// `general.save_toast`, `general.save_sound` and `general.save_sound_kind` (stored; used
    /// by the toast and sound).
    pub notifications: bool,
    /// `general.start_with_windows`.
    pub autostart: bool,
    /// `performance.gpu_priority`, live on the running device.
    pub gpu_priority: bool,
    /// `games.always` / `games.never`: the game tracker is reset and looks again (a current
    /// game that is no longer accepted ends at once, without the grace period).
    pub games: bool,
}

impl Changes {
    /// Nothing to apply.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        *self == Changes::default()
    }
}

/// The appliers going from `old` to `new`.
pub fn classify(old: &Settings, new: &Settings) -> Changes {
    let restart = old.restart_required(new);
    let (a, b) = (&old.audio, &new.audio);
    let audio = a.mic != b.mic || a.comms != b.comms || a.game != b.game;
    Changes {
        restart,
        hotkey: old.replay.hotkey != new.replay.hotkey
            || old.replay.folder_hotkey != new.replay.folder_hotkey,
        hotkey_mode: old.replay.hotkey_mode != new.replay.hotkey_mode,
        only_new: old.replay.only_new != new.replay.only_new,
        clips_dir: old.general.clips_dir != new.general.clips_dir,
        cursor: !restart && old.capture.cursor != new.capture.cursor,
        audio: !restart && audio,
        capture_when: old.capture.when != new.capture.when,
        notifications: old.general.save_toast != new.general.save_toast
            || old.general.save_sound != new.general.save_sound
            || old.general.save_sound_kind != new.general.save_sound_kind,
        autostart: old.general.start_with_windows != new.general.start_with_windows,
        gpu_priority: !restart && old.performance.gpu_priority != new.performance.gpu_priority,
        games: old.games.always != new.games.always || old.games.never != new.games.never,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_proto::settings::{CaptureWhen, GpuPriority, HotkeyMode, Resolution, SaveSoundKind};

    fn d() -> Settings {
        Settings::default()
    }

    #[test]
    fn equal_settings_trigger_nothing() {
        assert!(classify(&d(), &d()).is_empty());
        // Fields applied by nobody (export) trigger nothing either.
        let mut n = d();
        n.export.copy_to_clipboard = false;
        assert!(classify(&d(), &n).is_empty());
    }

    #[test]
    fn game_lists_are_live() {
        let only_games = Changes {
            games: true,
            ..Default::default()
        };
        let mut n = d();
        n.games.always.push("x.exe".into());
        assert_eq!(classify(&d(), &n), only_games);
        let mut n = d();
        n.games.never.push("y.exe".into());
        assert_eq!(classify(&d(), &n), only_games);
        // Removing an entry again is a change too.
        assert_eq!(classify(&n, &d()), only_games);
        // Together with a restart-set change both apply.
        n.replay.seconds = 45;
        assert_eq!(
            classify(&d(), &n),
            Changes {
                restart: true,
                games: true,
                ..Default::default()
            }
        );
        // Neither capture.when nor capture.display touches the tracker.
        let mut n = d();
        n.capture.when = yoink_proto::settings::CaptureWhen::GamesOnly;
        n.capture.display = r"\\.\DISPLAY2".into();
        assert!(!classify(&d(), &n).games);
    }

    #[test]
    fn restart_set_triggers_only_the_restart() {
        let only_restart = Changes {
            restart: true,
            ..Default::default()
        };
        let mut n = d();
        n.replay.seconds = 60;
        assert_eq!(classify(&d(), &n), only_restart);
        let mut n = d();
        n.video.resolution = Resolution::P720;
        assert_eq!(classify(&d(), &n), only_restart);
        let mut n = d();
        n.capture.display = r"\\.\DISPLAY2".into();
        assert_eq!(classify(&d(), &n), only_restart);
        let mut n = d();
        n.audio.bitrate_kbps = 192;
        assert_eq!(classify(&d(), &n), only_restart);
        // Pipeline-only live changes are covered by the restart ...
        let mut n = d();
        n.video.fps = 30;
        n.capture.cursor = false;
        n.audio.mic.gain_db = 6.0;
        n.performance.gpu_priority = GpuPriority::Normal;
        assert_eq!(classify(&d(), &n), only_restart);
        // ... the others still apply.
        n.replay.hotkey = "Ctrl+F9".into();
        assert_eq!(
            classify(&d(), &n),
            Changes {
                restart: true,
                hotkey: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn live_changes() {
        let one = |f: fn(&mut Settings)| {
            let mut n = d();
            f(&mut n);
            classify(&d(), &n)
        };
        let c = one(|s| s.replay.hotkey = "Ctrl+Alt+F23".into());
        assert_eq!(
            c,
            Changes {
                hotkey: true,
                ..Default::default()
            }
        );
        assert_eq!(
            one(|s| s.replay.folder_hotkey = Some("Ctrl+Alt+O".into())),
            c
        );
        // Live: the replay memory is not dropped for it.
        assert_eq!(
            one(|s| s.replay.only_new = true),
            Changes {
                only_new: true,
                ..Default::default()
            }
        );
        assert!(one(|s| s.replay.hotkey_mode = HotkeyMode::Hook).hotkey_mode);
        assert!(one(|s| s.general.clips_dir = Some(r"D:\Clips".into())).clips_dir);
        assert!(one(|s| s.capture.cursor = false).cursor);
        assert!(one(|s| s.audio.mic.device = Some("{id}".into())).audio);
        assert!(one(|s| s.audio.mic.gain_db = -3.0).audio);
        assert!(one(|s| s.audio.comms.enabled = false).audio);
        assert!(one(|s| s.audio.game.exclude.push("obs64.exe".into())).audio);
        // Device mode (D-50) is live: no restart of the buffer.
        for c in [
            one(|s| s.audio.game.source = yoink_proto::settings::GameAudioSource::Device),
            one(|s| s.audio.game.device = Some("{g}".into())),
            one(|s| s.audio.comms.source = yoink_proto::settings::CommsAudioSource::Device),
            one(|s| s.audio.comms.device = Some("{c}".into())),
        ] {
            assert_eq!(
                c,
                Changes {
                    audio: true,
                    ..Default::default()
                }
            );
        }
        assert!(one(|s| s.capture.when = CaptureWhen::GamesOnly).capture_when);
        assert!(one(|s| s.general.save_sound = true).notifications);
        assert!(one(|s| s.general.save_sound_kind = SaveSoundKind::Bloop).notifications);
        assert!(one(|s| s.general.save_toast = false).notifications);
        assert!(one(|s| s.general.start_with_windows = false).autostart);
        assert!(one(|s| s.performance.gpu_priority = GpuPriority::Normal).gpu_priority);
        for c in [
            one(|s| s.capture.cursor = false),
            one(|s| s.audio.mic.enabled = false),
            one(|s| s.general.save_sound = true),
            one(|s| s.general.save_sound_kind = SaveSoundKind::Marimba),
        ] {
            assert!(!c.restart && !c.hotkey && !c.clips_dir, "{c:?}");
        }
    }
}
