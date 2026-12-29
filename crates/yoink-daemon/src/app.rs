// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! The main thread's state and its periodic work: supervision (250 ms), stats and status
//! (1 Hz), meters (10 Hz while subscribed), the hotkey, IPC messages and save results. The
//! method calls themselves are in [`crate::handlers`].
//!
//! Game detection ([`crate::game_watch`]) keeps [`App::game_pid`] (audio policy, pipeline
//! start), `App::game` (read through [`App::current_game`]: status, tray menu, toast) and
//! `App::game_elevated` (the `game_elevated` warning) in step with the current game; the
//! `games_only` hold and clip naming also see the game in its grace period. A save's
//! outcome arrives on the main thread in [`App::on_saved`], which shows the toast. The tray
//! lives in [`crate::shell_ui`]; its commands call the same `App` methods as IPC.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, PostQuitMessage, SetTimer};
use yoink_proto::ipc::{
    ErrorCode, IpcError, Topic, encode_event, encode_response_err, encode_response_ok,
};
use yoink_proto::paths::Paths;
use yoink_proto::settings::{CaptureWhen, Settings};
use yoink_proto::status::{ClipSaved, GameInfo, RecorderState, RecorderStatus};

use crate::away::hold_order;
use crate::away_watch::AwayWatch;
use crate::daemon::{
    METER_TIMER_ID, RunOptions, TICK_MS, TIMER_ID, WM_APP_GAME, WM_APP_HOOK, WM_APP_KICK,
    WM_APP_SAVED, deadline, env_seconds, post,
};
use crate::display_change::DisplayWatch;
use crate::feedback::{Origin, SaveEvent, failure_reason};
use crate::game_watch::GameWatch;
use crate::hotkey::HotkeyManager;
use crate::ipc::dispatch::Session;
use crate::ipc::subs::Subscriptions;
use crate::ipc::{ClientId, Inbound, IpcHandle, IpcServer};
use crate::saver::{SaveError, Saver};
use crate::shell_ui::{MenuActions, ShellUi};
use crate::stats::{SharedStatus, StatsPublisher, format_readout};
use crate::status_view::{self, StatusInputs, change_key};
use crate::supervisor::{Hold, Supervisor};

/// Stats and status every this many ticks (1 Hz).
const STATS_EVERY: u32 = 4;
/// Meter period.
const METER_MS: u32 = 100;
/// Test hook: request one save this many seconds after start (no synthetic input needed).
const ENV_TEST_SAVE_AFTER: &str = "YOINK_TEST_SAVE_AFTER_S";

type SaveResults = Arc<Mutex<Vec<Result<ClipSaved, SaveError>>>>;

/// The daemon's main-thread state.
pub struct App {
    pub(crate) hwnd: HWND,
    pub(crate) console: bool,
    pub(crate) paths: Paths,
    pub(crate) settings: Settings,
    pub(crate) saver: Arc<Saver>,
    saves: SaveResults,
    pub(crate) shared: Arc<SharedStatus>,
    pub(crate) sup: Supervisor,
    pub(crate) stats: StatsPublisher,
    pub(crate) hotkey: HotkeyManager,
    ipc: Option<IpcServer>,
    pub(crate) out: Option<IpcHandle>,
    sessions: HashMap<ClientId, Session>,
    pub(crate) subs: Subscriptions,
    /// `clip.save` requests waiting for the running save.
    pub(crate) save_waiters: Vec<(ClientId, u64)>,
    /// `buffer.set_paused`: not persisted.
    pub(crate) user_paused: bool,
    /// The current game's process (set by game detection; not the game in grace).
    pub(crate) game_pid: Option<u32>,
    /// The current game's facts (name, exe, pid), set together with `game_pid`. Read through
    /// [`App::current_game`].
    pub(crate) game: Option<GameInfo>,
    /// The current game runs elevated (warning `game_elevated`); set by game detection.
    pub(crate) game_elevated: bool,
    /// Game detection: tracker, foreground hook, current game and game in grace.
    pub(crate) games: GameWatch,
    /// Tray icon, menu and save feedback.
    pub(crate) shell: ShellUi,
    /// Lock, disconnect, secure desktop and sleep ([`crate::away_watch`]).
    pub(crate) away: AwayWatch,
    /// `WM_DISPLAYCHANGE` debounce and the display last seen ([`crate::display_change`]).
    pub(crate) display: DisplayWatch,
    /// Change key of the last `status` event sent.
    last_status: Option<RecorderStatus>,
    meters_on: bool,
    exit_at: Option<Instant>,
    test_save_at: Option<Instant>,
    tick: u32,
    last_state: Option<RecorderState>,
}

impl App {
    /// Builds the state, registers the hotkey, starts the IPC server and the supervision timer.
    pub fn new(hwnd: HWND, opts: &RunOptions, paths: Paths, settings: Settings) -> App {
        let shared = Arc::new(SharedStatus::default());
        let clips_dir = paths.clips_dir(&settings);
        crate::saver::remove_stale_parts(&clips_dir, std::time::Duration::from_secs(120));
        let saves: SaveResults = Arc::default();
        let saver = {
            let shared = shared.clone();
            let saves = saves.clone();
            let console = opts.console;
            let hwnd = hwnd.0 as isize;
            Saver::new(
                clips_dir,
                Box::new(move |r: &Result<ClipSaved, SaveError>| {
                    {
                        let mut s = shared.lock();
                        match r {
                            Ok(c) => {
                                if console {
                                    println!(
                                        "saved {} ({:.2} s, {:.1} MB, {} ms)",
                                        c.path,
                                        c.duration_s,
                                        c.bytes as f64 / 1e6,
                                        c.save_ms
                                    );
                                }
                                s.last_clip = Some(c.clone());
                            }
                            Err(e) => {
                                if console {
                                    println!("save failed: {e}");
                                }
                                s.last_save_error = Some(e.clone());
                            }
                        }
                    }
                    saves
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(r.clone());
                    post(hwnd, WM_APP_SAVED);
                }),
            )
        };
        saver.set_only_new(settings.replay.only_new);
        let hotkey = HotkeyManager::new(hwnd, WM_APP_HOOK, &settings, opts.console);
        let games = GameWatch::new(hwnd, WM_APP_GAME, &settings);
        let shell = ShellUi::new(hwnd);
        let away = AwayWatch::new(hwnd);
        crate::audio_retry::arm_test_hook();
        crate::fullscreen_guard::arm_test_hook(&paths.profile);

        let pipe =
            yoink_proto::paths::pipe_name(&paths.profile, yoink_win::util::current_session_id());
        let notify_hwnd = hwnd.0 as isize;
        let ipc = match IpcServer::start(
            &pipe,
            Box::new(move || post(notify_hwnd, crate::daemon::WM_APP_IPC)),
        ) {
            Ok(s) => Some(s),
            Err(e) => {
                log::error!("IPC server not started ({e}); running without IPC");
                None
            }
        };
        let out = ipc.as_ref().map(IpcServer::handle);

        let mut stats = StatsPublisher::new();
        let subs = Subscriptions::new(opts.console);
        stats.set_sampling(subs.stats_watched());

        // SAFETY: `hwnd` is our window; no callback (WM_TIMER is posted to the window).
        if unsafe { SetTimer(Some(hwnd), TIMER_ID, TICK_MS, None) } == 0 {
            log::error!("SetTimer failed; supervision and stats will not run");
        }
        App {
            hwnd,
            console: opts.console,
            sup: Supervisor::new(saver.clone()),
            saver,
            saves,
            shared,
            stats,
            hotkey,
            ipc,
            out,
            sessions: HashMap::new(),
            subs,
            save_waiters: Vec::new(),
            user_paused: false,
            game_pid: None,
            game: None,
            game_elevated: false,
            games,
            shell,
            away,
            display: DisplayWatch::default(),
            last_status: None,
            meters_on: false,
            exit_at: deadline(opts.exit_after),
            test_save_at: deadline(env_seconds(ENV_TEST_SAVE_AFTER)),
            tick: 0,
            last_state: None,
            paths,
            settings,
        }
    }

    /// The hold the pipeline should be under now: the user's pause, then away (sleep, then
    /// locked), then the `games_only` hold (which sees the game in its grace period).
    pub(crate) fn desired_hold(&self) -> Option<Hold> {
        hold_order(
            self.user_paused,
            self.away.state.reason(Instant::now()),
            self.settings.capture.when == CaptureWhen::GamesOnly
                && self.games.state.hold_applies(self.games.now_hns()),
        )
    }

    /// Supervision: hold, pipeline health, state. Returns true when the state changed.
    fn supervise(&mut self) -> bool {
        self.sup.set_hold(self.desired_hold());
        let monitor = self.games.state.start_monitor(self.games.now_hns());
        self.sup.tick(&self.settings, self.game_pid, monitor);
        let state = self.sup.state();
        {
            let mut s = self.shared.lock();
            s.state = state;
            s.error = self.sup.last_error().cloned();
        }
        if self.last_state != Some(state) {
            log::info!("state: {state:?}");
            self.last_state = Some(state);
            return true;
        }
        false
    }

    /// `WM_APP_KICK`: supervision now (a pipeline start without waiting for the tick).
    pub fn supervise_now(&mut self) {
        self.supervise();
        self.check_status();
    }

    /// Asks for [`supervise_now`](Self::supervise_now) from the message queue, after the current
    /// message (so a response queued now goes out before a pipeline start blocks the thread).
    pub(crate) fn kick(&self) {
        post(self.hwnd.0 as isize, WM_APP_KICK);
    }

    /// The 250 ms tick.
    pub fn on_tick(&mut self) {
        if self.exit_at.is_some_and(|t| Instant::now() >= t) {
            log::info!("--exit-after reached");
            self.exit_at = None;
            // SAFETY: plain call on the UI thread.
            unsafe { PostQuitMessage(0) };
            return;
        }
        self.game_tick();
        self.away_tick(self.tick);
        self.display_tick();
        let changed = self.supervise();
        if self.test_save_at.is_some_and(|t| Instant::now() >= t) {
            self.test_save_at = None;
            let game = self.games.state.clip_game(self.games.now_hns());
            let _ = self.saver.save_seconds("test hook", None, game);
        }
        self.tick = self.tick.wrapping_add(1);
        if self.tick.is_multiple_of(STATS_EVERY) {
            let r = self
                .stats
                .tick(self.sup.state(), self.sup.pipeline(), &self.shared);
            if self.console {
                println!("{}", format_readout(&r));
            }
            if self.subs.any(Topic::Stats) {
                let s = self.shared.lock().stats.clone();
                self.broadcast(Topic::Stats, yoink_proto::ipc::event::STATS, &s);
            }
            self.check_status();
            log::logger().flush();
        } else if changed {
            self.check_status();
        }
    }

    /// The 100 ms meter tick (only while meters are subscribed).
    pub fn on_meter_tick(&mut self) {
        let m = self.stats.meters(self.sup.pipeline());
        self.broadcast(Topic::Meters, yoink_proto::ipc::event::METERS, &m);
    }

    /// `WM_HOTKEY` or the hook's `WM_APP_HOOK`.
    pub fn on_hotkey(&mut self) {
        self.save_from_user(Origin::Hotkey);
    }

    /// `WM_HOTKEY` of the hotkey that opens the clips folder: what the tray menu's entry does.
    pub fn on_folder_hotkey(&mut self) {
        log::info!("clips folder hotkey: opening the clips folder");
        self.open_clips_folder();
    }

    /// The current game, if any (not the game in its grace period).
    pub(crate) fn current_game(&self) -> Option<&GameInfo> {
        self.game.as_ref()
    }

    /// `WM_APP_IPC`: handles everything the IPC thread delivered.
    pub fn on_ipc(&mut self) {
        let Some(ipc) = &self.ipc else { return };
        for m in ipc.take_inbound() {
            match m {
                Inbound::Request(c, req) => {
                    let session = self.sessions.entry(c).or_default();
                    let routed = crate::ipc::dispatch::route(session, &req);
                    self.handle(c, req.id, routed);
                }
                Inbound::Disconnected(c) => self.on_disconnect(c),
            }
        }
        self.update_watchers();
    }

    fn on_disconnect(&mut self, c: ClientId) {
        self.sessions.remove(&c);
        self.subs.remove(c);
        self.save_waiters.retain(|(w, _)| *w != c);
        if self.hotkey.release(c) {
            self.check_status();
        }
    }

    /// `WM_APP_SAVED`: answers waiting `clip.save` requests, sends `clip.saved` and shows the
    /// toast (and plays the sound) for every save, whatever asked for it.
    pub fn on_saved(&mut self) {
        let results = std::mem::take(&mut *self.saves.lock().unwrap_or_else(|e| e.into_inner()));
        for r in results {
            for (c, id) in std::mem::take(&mut self.save_waiters) {
                match &r {
                    Ok(clip) => self.reply_ok(c, id, clip),
                    Err(e) => self.reply_err(c, id, &IpcError::new(e.code, e.message.clone())),
                }
            }
            let ev = match &r {
                Ok(clip) => {
                    self.broadcast(Topic::Clips, yoink_proto::ipc::event::CLIP_SAVED, clip);
                    SaveEvent::Saved {
                        name: clip.game.clone().unwrap_or_else(|| self.game_or_desktop()),
                        duration_s: clip.duration_s,
                    }
                }
                Err(e) => SaveEvent::Failed {
                    reason: failure_reason(e),
                },
            };
            self.save_feedback(&ev);
        }
    }

    /// Starts or stops the samplers and the meter timer to match the subscriptions.
    pub(crate) fn update_watchers(&mut self) {
        self.stats.set_sampling(self.subs.stats_watched());
        let meters = self.subs.meters_watched();
        if meters != self.meters_on {
            self.meters_on = meters;
            self.stats.set_meters(meters);
            if meters {
                // SAFETY: our window; WM_TIMER is posted to it.
                if unsafe { SetTimer(Some(self.hwnd), METER_TIMER_ID, METER_MS, None) } == 0 {
                    log::warn!("SetTimer (meters) failed");
                }
            } else {
                // SAFETY: our window and timer.
                let _ = unsafe { KillTimer(Some(self.hwnd), METER_TIMER_ID) };
            }
        }
    }

    /// The current status.
    pub fn status(&self) -> RecorderStatus {
        let pipeline = self.sup.pipeline().map(status_view::pipeline_facts);
        let tracks = if pipeline.is_some() {
            self.shared.lock().tracks.clone()
        } else {
            None
        };
        status_view::build(&StatusInputs {
            state: self.sup.state(),
            error: self.sup.last_error(),
            paused_reason: self.sup.paused_reason(),
            pipeline,
            tracks: tracks.as_ref(),
            settings: &self.settings,
            hotkey: self.hotkey.status(),
            folder_hotkey: self.hotkey.folder_status(),
            hotkey_failed: self.hotkey.failed(),
            game_elevated: self.game_elevated,
            picture_hidden: self.sup.pipeline().is_some_and(|p| {
                p.video()
                    .picture_hidden
                    .load(std::sync::atomic::Ordering::Acquire)
            }),
            clips_dir: self.paths.clips_dir(&self.settings).display().to_string(),
            game: self.current_game().cloned(),
        })
    }

    /// Updates the tray icon and sends a `status` event to subscribers when the status changed
    /// since the last one sent.
    pub(crate) fn check_status(&mut self) {
        let s = self.status();
        self.refresh_tray(&s);
        if !self.subs.any(Topic::Status) {
            return;
        }
        let key = change_key(&s);
        if self.last_status.as_ref() != Some(&key) {
            self.last_status = Some(key);
            self.broadcast(Topic::Status, yoink_proto::ipc::event::STATUS, &s);
        }
    }

    /// Serializes an event once and queues the same bytes for every subscriber of `topic`.
    pub(crate) fn broadcast<T: Serialize + ?Sized>(&self, topic: Topic, name: &str, data: &T) {
        let Some(out) = &self.out else { return };
        let mut subs = self.subs.subscribers(topic).peekable();
        if subs.peek().is_none() {
            return;
        }
        let mut line = Vec::new();
        if let Err(e) = encode_event(name, data, &mut line) {
            log::error!("event {name} not sent: {e}");
            return;
        }
        let line: Arc<[u8]> = line.into();
        for c in subs {
            out.send(c, line.clone());
        }
    }

    /// Queues a successful response.
    pub(crate) fn reply_ok<T: Serialize + ?Sized>(&self, c: ClientId, id: u64, result: &T) {
        let Some(out) = &self.out else { return };
        let mut line = Vec::new();
        match encode_response_ok(id, result, &mut line) {
            Ok(()) => out.send(c, line.into()),
            Err(e) => self.reply_err(c, id, &IpcError::new(ErrorCode::Internal, e.to_string())),
        }
    }

    /// Queues a failed response.
    pub(crate) fn reply_err(&self, c: ClientId, id: u64, e: &IpcError) {
        let Some(out) = &self.out else { return };
        let mut line = Vec::new();
        if encode_response_err(id, e, &mut line).is_ok() {
            out.send(c, line.into());
        }
    }

    /// The clean shutdown of `daemon.shutdown` and the tray's "Quit Yoink": the message loop
    /// ends after the current message, then [`shutdown`](Self::shutdown) runs.
    pub(crate) fn request_shutdown(&self, why: &str) {
        log::info!("{why}");
        // SAFETY: plain call on the UI thread.
        unsafe { PostQuitMessage(0) };
    }

    /// Stops everything: tray icon, timers, hotkey, pipeline, then the IPC server (which lets
    /// queued responses drain first). Runs before the main window is destroyed.
    pub fn shutdown(mut self) {
        let t = Instant::now();
        log::info!("shutting down");
        self.shell.remove_icon();
        self.away.unregister(self.hwnd);
        // SAFETY: our window and timers.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_ID);
            let _ = KillTimer(Some(self.hwnd), METER_TIMER_ID);
        }
        self.hotkey.shutdown();
        self.sup.stop();
        if let Some(ipc) = self.ipc.take() {
            ipc.stop();
        }
        let ms = t.elapsed().as_millis();
        log::info!("shutdown took {ms} ms");
        if self.console {
            println!("stopped (shutdown {ms} ms)");
        }
        log::logger().flush();
    }
}
