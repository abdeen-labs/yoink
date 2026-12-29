// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Execution of IPC method calls on the main thread (architecture 12). Each call answers at
//! once, except `clip.save` (answered when the save ends, see [`App::on_saved`]) and the four
//! listings (answered from a short-lived worker thread).
//!
//! A tray or menu command that mirrors a method calls the same `App` method: [`App::set_paused`],
//! [`App::request_save`] (through `App::save_from_user`), [`App::request_shutdown`];
//! [`App::restart_recorder`] and [`App::apply_settings`] are there for the same use.

use serde::Serialize;
use yoink_proto::ipc::{
    ErrorCode, HelloResult, IpcError, PROTOCOL_VERSION, SettingsSetResult, Topic,
};
use yoink_proto::settings::{Settings, store};
use yoink_proto::status::RecorderState;

use crate::app::App;
use crate::changes::{Changes, classify};
use crate::feedback::{self, Origin, SaveEvent};
use crate::ipc::ClientId;
use crate::ipc::dispatch::{Call, Routed};
use crate::listing;
use crate::saver::SaveRejected;

impl App {
    /// Executes one routed request of client `c`.
    pub(crate) fn handle(&mut self, c: ClientId, id: u64, routed: Routed) {
        match routed {
            Routed::Hello => self.reply_ok(
                c,
                id,
                &HelloResult {
                    daemon_version: env!("CARGO_PKG_VERSION").into(),
                    protocol: PROTOCOL_VERSION,
                    pid: std::process::id(),
                    profile: self.paths.profile.clone(),
                },
            ),
            Routed::Reject(e) => self.reply_err(c, id, &e),
            Routed::RejectAndClose(e) => {
                self.reply_err(c, id, &e);
                if let Some(out) = &self.out {
                    out.close(c);
                }
            }
            Routed::Call(call) => self.call(c, id, call),
        }
    }

    fn call(&mut self, c: ClientId, id: u64, call: Call) {
        match call {
            Call::StatusGet => self.reply_ok(c, id, &self.status()),
            Call::StatsGet => {
                let s = if self.stats.sampling() {
                    self.shared.lock().stats.clone()
                } else {
                    self.stats.sample_now(&self.shared)
                };
                self.reply_ok(c, id, &s);
            }
            Call::SettingsGet => self.reply_ok(c, id, &self.settings),
            Call::SettingsSet(new) => match self.apply_settings(*new) {
                Ok(r) => self.reply_ok(c, id, &r),
                Err(e) => self.reply_err(c, id, &e),
            },
            Call::HotkeySuspend(on) => {
                let changed = self.hotkey.suspend(c, on);
                self.reply_ok(c, id, &serde_json::json!({}));
                if changed {
                    self.check_status();
                }
            }
            Call::ClipSave(seconds) => match self.request_save(Origin::Ipc.reason(), seconds) {
                Ok(()) => self.save_waiters.push((c, id)),
                Err(e) => {
                    self.reply_err(c, id, &e);
                    // A refusal is the client's answer; only the busy beep (if the save sound is
                    // on) is shared with the hotkey.
                    if e.code == ErrorCode::SaveInProgress {
                        self.save_feedback(&SaveEvent::Busy);
                    }
                }
            },
            Call::SetPaused(paused) => {
                self.set_paused(paused);
                self.reply_ok(c, id, &self.status());
                self.check_status();
            }
            Call::RecorderRestart => {
                self.restart_recorder();
                self.reply_ok(c, id, &self.status());
                self.check_status();
            }
            Call::AudioDevices => self.list_off_thread(c, id, listing::capture_devices),
            Call::AudioRenderDevices => self.list_off_thread(c, id, listing::render_devices),
            Call::AudioSessions => match self.sup.pipeline() {
                Some(p) => {
                    let s = listing::sessions_from_routes(p.audio_routes());
                    self.reply_ok(c, id, &s);
                }
                None => self.list_off_thread(c, id, listing::sessions_without_pipeline),
            },
            Call::Displays => self.list_off_thread(c, id, listing::displays),
            Call::Encoders => {
                let gpu = self.sup.pipeline().map(|p| p.gpu().clone());
                self.list_off_thread(c, id, move || listing::encoders(gpu));
            }
            Call::SoundPreview(kind) => {
                feedback::play(kind);
                self.reply_ok(c, id, &serde_json::json!({}));
            }
            Call::Subscribe(topics) => {
                let had_status = self.subs.has(c, Topic::Status);
                self.subs.set(c, topics);
                self.reply_ok(c, id, &serde_json::json!({}));
                self.update_watchers();
                // A new status subscriber gets the current status at once.
                if topics.has(Topic::Status) && !had_status {
                    self.send_status_to(c);
                }
            }
            Call::Shutdown => {
                self.reply_ok(c, id, &serde_json::json!({}));
                // Same path as WM_CLOSE and "Quit Yoink": the loop ends, shutdown drains the
                // response.
                self.request_shutdown("daemon.shutdown requested");
            }
        }
    }

    fn send_status_to(&mut self, c: ClientId) {
        let s = self.status();
        let Some(out) = &self.out else { return };
        let mut line = Vec::new();
        if yoink_proto::ipc::encode_event(yoink_proto::ipc::event::STATUS, &s, &mut line).is_ok() {
            out.send(c, line.into());
        }
    }

    /// Runs a listing on a worker thread; the worker queues the response itself.
    fn list_off_thread<T, F>(&self, c: ClientId, id: u64, f: F)
    where
        T: Serialize,
        F: FnOnce() -> Result<T, IpcError> + Send + 'static,
    {
        let Some(out) = self.out.clone() else { return };
        let spawned = std::thread::Builder::new()
            .name("yoink-list".into())
            .spawn(move || {
                let mut line = Vec::new();
                let r = match f() {
                    Ok(v) => yoink_proto::ipc::encode_response_ok(id, &v, &mut line),
                    Err(e) => yoink_proto::ipc::encode_response_err(id, &e, &mut line),
                };
                if r.is_ok() {
                    out.send(c, line.into());
                }
            });
        if let Err(e) = spawned {
            self.reply_err(c, id, &IpcError::new(ErrorCode::Internal, e.to_string()));
        }
    }

    /// Starts a save of the last `seconds` (or the configured length). The result arrives in
    /// [`App::on_saved`].
    pub(crate) fn request_save(
        &mut self,
        reason: &str,
        seconds: Option<u32>,
    ) -> Result<(), IpcError> {
        if self.sup.state() != RecorderState::Buffering && self.sup.pipeline().is_none() {
            return Err(IpcError::new(
                ErrorCode::NotBuffering,
                "the recorder is not recording",
            ));
        }
        let game = self.games.state.clip_game(self.games.now_hns());
        match self.saver.save_seconds(reason, seconds, game) {
            Ok(_) => Ok(()),
            Err(SaveRejected::Busy) => Err(IpcError::new(
                ErrorCode::SaveInProgress,
                "a save is already running",
            )),
            Err(SaveRejected::NotBuffering) => Err(IpcError::new(
                ErrorCode::NotBuffering,
                "the recorder is not recording",
            )),
        }
    }

    /// `buffer.set_paused` (not persisted): pausing stops the pipeline and drops the ring;
    /// resuming starts it again.
    pub(crate) fn set_paused(&mut self, paused: bool) {
        if self.user_paused == paused {
            return;
        }
        log::info!(
            "buffer {} by the user",
            if paused { "paused" } else { "resumed" }
        );
        self.user_paused = paused;
        // Apply the hold now so the answer shows the new state; a resume starts at the kick.
        self.supervise_hold();
        if !paused {
            self.kick();
        }
    }

    /// `recorder.restart`: stop, clear the back-off, start now. Does nothing while paused or
    /// waiting.
    pub(crate) fn restart_recorder(&mut self) {
        if self.sup.hold().is_some() {
            log::info!(
                "recorder.restart ignored: the pipeline is held ({:?})",
                self.sup.hold()
            );
            return;
        }
        log::info!("recorder.restart");
        self.sup.restart_now();
        self.kick();
    }

    fn supervise_hold(&mut self) {
        self.sup.set_hold(self.desired_hold());
        self.shared.lock().state = self.sup.state();
    }

    /// `settings.set`: sanitize, store, write, apply. Equal settings answer at once and write
    /// nothing.
    pub(crate) fn apply_settings(&mut self, new: Settings) -> Result<SettingsSetResult, IpcError> {
        let new = new.sanitized();
        if new == self.settings {
            return Ok(SettingsSetResult {
                settings: new,
                restarted: false,
            });
        }
        let ch = classify(&self.settings, &new);
        log::info!("settings changed: {ch:?}");
        self.settings = new;
        let write = store::save(&self.paths.settings_file(), &self.settings);
        self.apply_changes(ch);
        self.check_status();
        if let Err(e) = write {
            log::error!("settings file not written: {e}");
            return Err(IpcError::new(
                ErrorCode::Internal,
                format!(
                    "the settings are in effect but could not be written to {}: {e}",
                    self.paths.settings_file().display()
                ),
            ));
        }
        Ok(SettingsSetResult {
            settings: self.settings.clone(),
            restarted: ch.restart,
        })
    }

    fn apply_changes(&mut self, ch: Changes) {
        let s = &self.settings;
        if ch.hotkey || ch.hotkey_mode {
            self.hotkey.update(s);
        }
        if ch.only_new {
            self.saver.set_only_new(s.replay.only_new);
        }
        if ch.clips_dir {
            let dir = self.paths.clips_dir(s);
            log::info!("clips folder: {}", dir.display());
            self.saver.set_clips_dir(dir);
        }
        if ch.autostart {
            crate::autostart::sync(&self.paths.profile, s.general.start_with_windows);
        }
        if ch.notifications {
            log::info!(
                "save toast {}, save sound {} ({:?}) (stored)",
                s.general.save_toast,
                s.general.save_sound,
                s.general.save_sound_kind
            );
        }
        if let Some(p) = self.sup.pipeline() {
            if ch.audio {
                let own = std::process::id();
                p.set_policy(crate::config::routing_policy(s, self.game_pid, own));
            }
            if ch.cursor {
                p.set_cursor(s.capture.cursor);
            }
            if ch.gpu_priority {
                p.set_gpu_priority(s.performance.gpu_priority);
            }
        }
        if ch.restart {
            crate::daemon::set_working_set(s);
            self.sup.restart_now();
            self.kick();
        }
        if ch.games {
            self.reset_game_rules();
        }
        if ch.capture_when {
            self.supervise_hold();
            self.kick();
        }
    }
}
