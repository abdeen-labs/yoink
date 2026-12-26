// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! The daemon process: start-up (single instance, settings, process tuning, autostart), the
//! hidden main window and its message loop, and shutdown. What the main thread does in between
//! lives in [`crate::app`].
//!
//! Window messages of the main window:
//! - `WM_TIMER` [`TIMER_ID`]: the 250 ms supervision tick (stats and status every fourth);
//! - `WM_TIMER` [`METER_TIMER_ID`]: the 100 ms meter tick, only while meters are subscribed;
//! - `WM_HOTKEY` [`crate::hotkey::HOTKEY_ID`]: the save hotkey;
//! - `WM_HOTKEY` [`crate::hotkey::FOLDER_HOTKEY_ID`]: the hotkey that opens the clips folder;
//! - [`WM_APP_IPC`]: requests or disconnects arrived from the IPC thread;
//! - [`WM_APP_SAVED`]: a save finished (posted from the saver thread);
//! - [`WM_APP_KICK`]: run supervision now (start a pipeline without waiting for the tick);
//! - [`WM_APP_TRAY`]: the tray icon's callback (click, double-click, context menu);
//! - [`WM_APP_HOOK`]: the keyboard hook saw the hotkey (hook mode; does what `WM_HOTKEY` does);
//! - [`WM_APP_GAME`]: the foreground window changed (game detection looks again);
//! - the registered `TaskbarCreated` message (Explorer restarted: add the tray icon again);
//! - `WM_DISPLAYCHANGE` (add the tray icon again at the new small-icon size at once; the rest
//!   is debounced on the tick, see [`crate::display_change`]);
//! - `WM_WTSSESSION_CHANGE` (lock, unlock, disconnect, connect; registered with
//!   `WTSRegisterSessionNotification`) and `WM_POWERBROADCAST` (suspend, resume), see
//!   [`crate::away_watch`];
//! - `WM_CLOSE` (also from Ctrl+C in `--console`), `WM_QUERYENDSESSION`, `WM_ENDSESSION`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, MSG, MSGFLT_ALLOW, PostMessageW, PostQuitMessage, RegisterClassExW,
    TranslateMessage, WM_APP, WM_CLOSE, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY,
    WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{HSTRING, PCWSTR, w};
use yoink_proto::paths::{Paths, daemon_mutex_name};
use yoink_proto::settings::Settings;
use yoink_proto::settings::store::{self, LoadOutcome};
use yoink_shell::TrayEvent;
use yoink_win::perf;

use crate::app::App;
use crate::shell_ui::{MainCell, menu_flow};
use crate::{config, console, logger};

/// The supervision timer id and period.
pub const TIMER_ID: usize = 1;
/// Supervision period.
pub const TICK_MS: u32 = 250;
/// The meter timer id (100 ms, only while meters are subscribed).
pub const METER_TIMER_ID: usize = 2;
/// Requests or disconnects are waiting in the IPC inbox.
pub const WM_APP_IPC: u32 = WM_APP + 1;
/// A save finished; its result is waiting.
pub const WM_APP_SAVED: u32 = WM_APP + 2;
/// Run supervision now.
pub const WM_APP_KICK: u32 = WM_APP + 3;
/// The tray icon's callback message.
pub const WM_APP_TRAY: u32 = WM_APP + 4;
/// Posted by the keyboard hook thread when the hotkey goes down (hook mode).
pub const WM_APP_HOOK: u32 = WM_APP + 5;
/// Posted by the foreground WinEvent hook when the foreground window changes.
pub const WM_APP_GAME: u32 = WM_APP + 6;

/// `RegisterWindowMessageW("TaskbarCreated")`, set before the main window exists (0 = unknown).
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Options of a daemon run.
pub struct RunOptions {
    /// `--console`.
    pub console: bool,
    /// `--exit-after`.
    pub exit_after: Option<Duration>,
}

thread_local! {
    static APP: MainCell<App> = const { MainCell::new() };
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
    // Before any window exists: the toast and the tray icon size depend on it.
    // SAFETY: plain call.
    let dpi = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Err(e) = dpi {
        log::warn!("SetProcessDpiAwarenessContext(per-monitor v2) failed: {e}");
    }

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
    crate::autostart::sync(&paths.profile, settings.general.start_with_windows);

    let console = opts.console;
    let code = match run_loop(opts, paths, settings) {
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
        // Nothing writes the file until the user changes a setting (`settings.set`).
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
    set_working_set(settings);
}

/// The minimum working set for the ring of `settings` plus 64 MiB (architecture 9).
pub(crate) fn set_working_set(settings: &Settings) {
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

fn run_loop(opts: RunOptions, paths: Paths, settings: Settings) -> Result<(), String> {
    let taskbar_created = yoink_shell::taskbar_created_message();
    TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
    let hwnd = create_window()?;
    if taskbar_created != 0 {
        // Lets Explorer's broadcast through when the daemon runs elevated (README workaround
        // for elevated games); a no-op otherwise.
        // SAFETY: our window; no extended result wanted.
        let r = unsafe { ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, None) };
        if let Err(e) = r {
            log::info!("ChangeWindowMessageFilterEx(TaskbarCreated) failed: {e}");
        }
    }
    if opts.console {
        console::install_ctrl_handler(hwnd);
    }
    let app = App::new(hwnd, &opts, paths, settings);
    APP.with(|a| a.set(app));
    // The first tick starts the pipeline right away.
    with_app(|app| app.on_tick());

    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread that owns `hwnd`.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        // SAFETY: `msg` was filled by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let app = APP.with(|a| a.take());
    if let Some(app) = app {
        // Removes the tray icon first, before the window goes.
        app.shutdown();
    }
    // SAFETY: our window, destroyed once on this thread.
    let _ = unsafe { DestroyWindow(hwnd) };
    Ok(())
}

/// Runs `f` on the app. Returns false when the app is not available (not created yet, gone, or
/// already borrowed by an outer call on this thread, which is counted as a skipped message).
fn with_app(f: impl FnOnce(&mut App)) -> bool {
    APP.with(|a| a.with(f))
}

/// The tray callback. Decoding and every command run under short borrows; the menu itself runs
/// with nothing borrowed (it dispatches this window's messages in its own modal loop).
fn on_tray_message(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    let mut ev = None;
    with_app(|a| ev = a.on_tray(wp.0, lp.0));
    match ev {
        Some(TrayEvent::Open) => {
            with_app(|a| crate::shell_ui::MenuActions::open_app(a, false));
        }
        Some(TrayEvent::Menu { x, y }) => {
            APP.with(|cell| {
                menu_flow(
                    cell,
                    |a| a.menu_model(),
                    |m| yoink_shell::show_menu(hwnd.0 as isize, x, y, m),
                    |a, c| a.on_menu_command(c),
                )
            });
        }
        None => {}
    }
}

/// A session, power or display message arrived while the app was borrowed (a nested message
/// loop): it must not be lost, so it goes back into the queue. Not after shutdown took the app.
fn retry_later(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
    if APP.with(|a| a.busy_or_present()) {
        // SAFETY: posting to our own window.
        let _ = unsafe { PostMessageW(Some(hwnd), msg, wp, lp) };
    }
}

/// Posts `msg` to `hwnd` (given as an integer so other threads can hold it).
pub fn post(hwnd: isize, msg: u32) {
    // SAFETY: posting to a window handle is safe even if the window is gone (it fails).
    let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0)) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == TIMER_ID => {
            with_app(|a| a.on_tick());
            LRESULT(0)
        }
        WM_TIMER if wp.0 == METER_TIMER_ID => {
            with_app(|a| a.on_meter_tick());
            LRESULT(0)
        }
        WM_HOTKEY if wp.0 as i32 == crate::hotkey::HOTKEY_ID => {
            with_app(|a| a.on_hotkey());
            LRESULT(0)
        }
        WM_HOTKEY if wp.0 as i32 == crate::hotkey::FOLDER_HOTKEY_ID => {
            with_app(|a| a.on_folder_hotkey());
            LRESULT(0)
        }
        WM_APP_HOOK => {
            with_app(|a| a.on_hotkey());
            LRESULT(0)
        }
        WM_APP_GAME => {
            // Skipped while the app is borrowed: the 2 s poll catches up.
            with_app(|a| a.on_foreground());
            LRESULT(0)
        }
        WM_APP_TRAY => {
            on_tray_message(hwnd, wp, lp);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            if !with_app(|a| a.on_display_change()) {
                retry_later(hwnd, msg, wp, lp);
            }
            // SAFETY: default handling as well.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_WTSSESSION_CHANGE => {
            if !with_app(|a| a.on_session_change(wp.0)) {
                retry_later(hwnd, msg, wp, lp);
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            // A suspend stops the pipeline before this returns.
            if !with_app(|a| a.on_power(wp.0)) {
                retry_later(hwnd, msg, wp, lp);
            }
            LRESULT(1)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            with_app(|a| a.on_taskbar_created());
            LRESULT(0)
        }
        WM_APP_IPC | WM_APP_SAVED | WM_APP_KICK => {
            let done = with_app(|a| match msg {
                WM_APP_IPC => a.on_ipc(),
                WM_APP_SAVED => a.on_saved(),
                _ => a.supervise_now(),
            });
            // Re-entered while the app was busy: try again from the queue (the IPC notification
            // must never be lost, or the inbox would stall). Not after shutdown took the app.
            if !done && APP.with(|a| a.busy_or_present()) {
                post(hwnd.0 as isize, msg);
            }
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
                let app = APP.with(|a| a.take());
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

/// A hidden top-level window (never shown): it receives WM_HOTKEY, WM_TIMER, the app messages
/// and, unlike a message-only window, WM_QUERYENDSESSION / WM_ENDSESSION.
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
    // SAFETY: `wc` is fully initialized and its strings are static.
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
pub fn env_seconds(name: &str) -> Option<Duration> {
    let s: f64 = std::env::var(name).ok()?.trim().parse().ok()?;
    (s.is_finite() && s >= 0.0).then(|| Duration::from_secs_f64(s))
}

/// `now + d` for an optional duration.
pub fn deadline(d: Option<Duration>) -> Option<Instant> {
    d.map(|d| Instant::now() + d)
}
