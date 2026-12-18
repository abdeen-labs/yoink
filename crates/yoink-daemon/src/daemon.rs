// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The daemon proper: start-up, the hidden main window and its message loop, the hotkey, the
//! 250 ms supervision tick (stats every fourth tick) and shutdown.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer, MSG,
    PostQuitMessage, RegisterClassExW, SetTimer, TranslateMessage, WM_CLOSE, WM_ENDSESSION,
    WM_HOTKEY, WM_QUERYENDSESSION, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{HSTRING, PCWSTR, w};
use yoink_proto::paths::{Paths, daemon_mutex_name};
use yoink_proto::settings::store::{self, LoadOutcome};
use yoink_proto::settings::{HotkeyMode, Settings};
use yoink_proto::status::{ClipSaved, HotkeyStatus, RecorderState};
use yoink_win::perf;

use crate::saver::{SaveError, Saver};
use crate::stats::{SharedStatus, StatsPublisher, format_readout};
use crate::supervisor::Supervisor;
use crate::{config, console, logger};

/// The supervision timer id and period.
const TIMER_ID: usize = 1;
const TICK_MS: u32 = 250;
/// Stats every this many ticks (1 Hz).
const STATS_EVERY: u32 = 4;
/// The hotkey id.
const HOTKEY_ID: i32 = 1;
/// Test hook: request one save this many seconds after start (no synthetic input needed).
const ENV_TEST_SAVE_AFTER: &str = "YOINK_TEST_SAVE_AFTER_S";

/// Options of a daemon run.
pub struct RunOptions {
    /// `--console`.
    pub console: bool,
    /// `--exit-after`.
    pub exit_after: Option<Duration>,
}

struct App {
    hwnd: HWND,
    console: bool,
    settings: Settings,
    saver: Arc<Saver>,
    shared: Arc<SharedStatus>,
    sup: Supervisor,
    stats: StatsPublisher,
    hotkey_registered: bool,
    exit_at: Option<Instant>,
    /// Test hook `YOINK_TEST_SAVE_AFTER_S`: one save this long after start.
    test_save_at: Option<Instant>,
    tick: u32,
    last_state: Option<RecorderState>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs the daemon until it is told to exit. Returns the process exit code.
pub fn run(opts: RunOptions) -> i32 {
    let paths = match Paths::from_process_env() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("yoinkd: {e}");
            return 1;
        }
    };
    if let Err(e) = logger::install(Some(&paths.logs_dir()), opts.console) {
        eprintln!(
            "yoinkd: cannot open the log in {}: {e}",
            paths.logs_dir().display()
        );
    }
    logger::install_panic_hook();
    log::info!(
        "yoinkd {} starting (profile {}, pid {})",
        env!("CARGO_PKG_VERSION"),
        paths.profile,
        std::process::id()
    );

    // Single instance (the self-test does not take it).
    let name = HSTRING::from(daemon_mutex_name(&paths.profile));
    // SAFETY: plain call with a valid name; the handle is closed on exit.
    let mutex = unsafe { CreateMutexW(None, false, &name) };
    // SAFETY: plain call, reads the error of the CreateMutexW above.
    let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let mutex: Option<HANDLE> = match mutex {
        Ok(h) => Some(h),
        Err(e) => {
            log::warn!("CreateMutexW failed: {e}; continuing without the single-instance check");
            None
        }
    };
    if already {
        log::info!(
            "another yoinkd is running for profile {}; exiting",
            paths.profile
        );
        if opts.console {
            println!("yoinkd is already running for profile {}", paths.profile);
        }
        close(mutex);
        log::logger().flush();
        return 0;
    }

    let settings = load_settings(&paths);
    tune_process(&settings);

    let console = opts.console;
    let code = match run_loop(opts, &paths, settings) {
        Ok(()) => 0,
        Err(e) => {
            log::error!("{e}");
            if console {
                eprintln!("yoinkd: {e}");
            }
            1
        }
    };
    close(mutex);
    log::info!("yoinkd exiting with code {code}");
    log::logger().flush();
    code
}

fn close(h: Option<HANDLE>) {
    if let Some(h) = h {
        // SAFETY: `h` is a handle this function's caller owns, closed once.
        let _ = unsafe { CloseHandle(h) };
    }
}

/// Loads settings with the rules for each `LoadOutcome`.
fn load_settings(paths: &Paths) -> Settings {
    let file = paths.settings_file();
    let r = store::load(&file);
    match &r.outcome {
        LoadOutcome::Loaded => log::info!("settings loaded from {}", file.display()),
        LoadOutcome::Missing => {
            log::info!("no settings file; writing defaults to {}", file.display());
            if let Err(e) = store::save(&file, &r.settings) {
                log::warn!("could not write {}: {e}", file.display());
            }
        }
        LoadOutcome::Corrupt { backup } => {
            log::warn!(
                "settings file was corrupt; copied to {} and replaced with defaults",
                backup.display()
            );
            if let Err(e) = store::save(&file, &r.settings) {
                log::warn!("could not write {}: {e}", file.display());
            }
        }
        LoadOutcome::ReadFailed { error } => log::warn!(
            "settings file could not be read ({error}); running on defaults without writing it"
        ),
    }
    r.settings
}

/// Process tuning (D-16). Every step is best effort. Also used by `bench`, so it measures the
/// process as the daemon runs it.
pub(crate) fn tune_process(settings: &Settings) {
    match perf::set_process_below_normal() {
        Ok(()) => log::info!("process priority: below normal"),
        Err(e) => log::warn!("set_process_below_normal failed: {e}"),
    }
    match perf::disable_power_throttling() {
        Ok(()) => log::info!("power throttling: off"),
        Err(e) => log::warn!("disable_power_throttling failed: {e}"),
    }
    let min = config::ring_max_bytes(settings) + 64 * 1024 * 1024;
    match perf::set_min_working_set(min) {
        Ok(l) => log::info!(
            "working set: min {} max {} hard min {}",
            l.min_bytes,
            l.max_bytes,
            l.hard_min
        ),
        Err(e) => log::warn!("set_min_working_set({min}) failed: {e}"),
    }
}

fn run_loop(opts: RunOptions, paths: &Paths, settings: Settings) -> Result<(), String> {
    let hwnd = create_window()?;
    if opts.console {
        console::install_ctrl_handler(hwnd);
    }
    let shared = Arc::new(SharedStatus::default());
    crate::saver::remove_stale_parts(&paths.clips_dir(&settings), Duration::from_secs(120));
    let saver = {
        let shared = shared.clone();
        let console = opts.console;
        Saver::new(
            paths.clips_dir(&settings),
            Box::new(move |r: &Result<ClipSaved, SaveError>| {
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
            }),
        )
    };

    let hotkey_registered = register_hotkey(hwnd, &settings, opts.console);
    shared.lock().hotkey = HotkeyStatus {
        combo: settings.hotkey().to_string(),
        registered: hotkey_registered,
        mode: settings.replay.hotkey_mode,
    };

    let app = App {
        hwnd,
        console: opts.console,
        sup: Supervisor::new(saver.clone()),
        saver,
        shared,
        stats: StatsPublisher::new(),
        hotkey_registered,
        exit_at: opts.exit_after.map(|d| Instant::now() + d),
        test_save_at: env_seconds(ENV_TEST_SAVE_AFTER).map(|d| Instant::now() + d),
        tick: 0,
        last_state: None,
        settings,
    };
    APP.with(|a| *a.borrow_mut() = Some(app));
    // The first tick starts the pipeline right away.
    with_app(|app| app.on_tick());
    // SAFETY: `hwnd` is our window; no callback (WM_TIMER is posted to the window).
    if unsafe { SetTimer(Some(hwnd), TIMER_ID, TICK_MS, None) } == 0 {
        log::error!("SetTimer failed; supervision and stats will not run");
    }

    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread that owns `hwnd`.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        // SAFETY: `msg` was filled by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let app = APP.with(|a| a.borrow_mut().take());
    if let Some(app) = app {
        app.shutdown();
    }
    // SAFETY: our window, destroyed once on this thread.
    let _ = unsafe { DestroyWindow(hwnd) };
    Ok(())
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Ok(mut g) = a.try_borrow_mut()
            && let Some(app) = g.as_mut()
        {
            f(app);
        }
    });
}

impl App {
    fn on_tick(&mut self) {
        if self.exit_at.is_some_and(|t| Instant::now() >= t) {
            log::info!("--exit-after reached");
            self.exit_at = None;
            // SAFETY: plain call on the UI thread.
            unsafe { PostQuitMessage(0) };
            return;
        }
        // Where a current game would come from (task T2.3).
        let game_pid = None;
        self.sup.tick(&self.settings, game_pid);
        if self.test_save_at.is_some_and(|t| Instant::now() >= t) {
            self.test_save_at = None;
            let _ = self.saver.save("test hook");
        }
        let state = self.sup.state();
        {
            let mut s = self.shared.lock();
            s.state = state;
            s.error = self.sup.last_error().cloned();
        }
        if self.last_state != Some(state) {
            log::info!("state: {state:?}");
            self.last_state = Some(state);
        }
        self.tick = self.tick.wrapping_add(1);
        if self.tick.is_multiple_of(STATS_EVERY) {
            let r = self.stats.tick(state, self.sup.pipeline(), &self.shared);
            if self.console {
                println!("{}", format_readout(&r));
            }
            log::logger().flush();
        }
    }

    fn on_hotkey(&mut self) {
        // The save beep for an ignored request is task T2.2.
        if let Err(why) = self.saver.save("hotkey")
            && self.console
        {
            println!("save ignored: {why:?}");
        }
    }

    fn shutdown(mut self) {
        let t = Instant::now();
        log::info!("shutting down");
        // SAFETY: our window and timer.
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_ID) };
        if self.hotkey_registered {
            // SAFETY: the hotkey registered on our window.
            let _ = unsafe { UnregisterHotKey(Some(self.hwnd), HOTKEY_ID) };
        }
        self.sup.stop();
        let ms = t.elapsed().as_millis();
        log::info!("shutdown took {ms} ms");
        if self.console {
            println!("stopped (shutdown {ms} ms)");
        }
        log::logger().flush();
    }
}

fn register_hotkey(hwnd: HWND, settings: &Settings, console: bool) -> bool {
    let hk = settings.hotkey();
    if settings.replay.hotkey_mode == HotkeyMode::Hook {
        log::info!("hotkey_mode \"hook\" is not implemented yet (task T2.2); using RegisterHotKey");
    }
    let mods = HOT_KEY_MODIFIERS(hk.register_modifiers()) | MOD_NOREPEAT;
    // SAFETY: `hwnd` is our window; WM_HOTKEY is posted to it.
    match unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID, mods, hk.vk) } {
        Ok(()) => {
            log::info!("hotkey {hk} registered");
            if console {
                println!("hotkey {hk} registered");
            }
            true
        }
        Err(e) => {
            log::warn!("hotkey {hk} could not be registered ({e}); another program may own it");
            if console {
                println!("hotkey {hk} NOT registered: {e}");
            }
            false
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == TIMER_ID => {
            with_app(|a| a.on_tick());
            LRESULT(0)
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_ID => {
            with_app(|a| a.on_hotkey());
            LRESULT(0)
        }
        WM_CLOSE => {
            log::info!("WM_CLOSE");
            // SAFETY: plain call on the UI thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                // The process ends when this returns: shut down now.
                log::info!("WM_ENDSESSION");
                let app = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.take()));
                if let Some(app) = app {
                    app.shutdown();
                }
            }
            LRESULT(0)
        }
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// A hidden top-level window (never shown): it receives WM_HOTKEY, WM_TIMER and, unlike a
/// message-only window, WM_QUERYENDSESSION / WM_ENDSESSION.
fn create_window() -> Result<HWND, String> {
    // SAFETY: handle of this executable.
    let instance = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map_err(|e| format!("GetModuleHandleW: {e}"))?;
    let class = w!("YoinkDaemonWindow");
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc),
        hInstance: instance.into(),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: `wc` is fully initialised and its strings are static.
    if unsafe { RegisterClassExW(&wc) } == 0 {
        return Err("RegisterClassExW failed".into());
    }
    // SAFETY: the class was registered above; the window is never shown.
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!("Yoink"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW: {e}"))
}

/// A non-negative number of seconds from the environment variable `name`.
fn env_seconds(name: &str) -> Option<Duration> {
    let s: f64 = std::env::var(name).ok()?.trim().parse().ok()?;
    (s.is_finite() && s >= 0.0).then(|| Duration::from_secs_f64(s))
}
