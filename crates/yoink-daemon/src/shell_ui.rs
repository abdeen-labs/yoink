// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The tray icon and its menu (ui-spec 9) on the main thread, and the save feedback entry points
//! of [`App`].
//!
//! The rule this module exists to keep: the popup menu runs a modal message loop that dispatches
//! the main window's messages (the 250 ms tick, IPC, save results), and [`MainCell::with`] skips
//! a message that arrives while the state is borrowed. So [`menu_flow`] builds the menu model
//! under a short borrow, releases it, shows the menu with nothing borrowed, and carries out the
//! command under a new short borrow. Messages skipped while the menu was open are counted and
//! logged.

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::HWND;
use yoink_proto::ipc::ErrorCode;
use yoink_proto::status::RecorderStatus;
use yoink_shell::{MenuCommand, MenuModel, TrayEvent, TrayIcon, TrayState, tooltip_text};

use crate::app::App;
use crate::daemon::WM_APP_TRAY;
use crate::feedback::{self, Origin, SaveEvent, ShellFeedback};
use crate::launch;
use crate::tray_view::{self, not_buffering_reason, tray_view};

/// The main thread's state cell: the state is borrowed for the length of one message, and a
/// message that arrives while it is borrowed (re-entered from a nested message loop) is
/// skipped and counted.
pub struct MainCell<T> {
    cell: RefCell<Option<T>>,
    skipped: Cell<u64>,
}

impl<T> MainCell<T> {
    /// Empty.
    pub const fn new() -> Self {
        Self {
            cell: RefCell::new(None),
            skipped: Cell::new(0),
        }
    }

    /// Puts the state in.
    pub fn set(&self, v: T) {
        *self.cell.borrow_mut() = Some(v);
    }

    /// Takes the state out (shutdown); `None` when absent or borrowed.
    pub fn take(&self) -> Option<T> {
        self.cell.try_borrow_mut().ok().and_then(|mut g| g.take())
    }

    /// Runs `f` on the state. Returns false when the state is absent or already borrowed by an
    /// outer call on this thread (counted as skipped).
    pub fn with(&self, f: impl FnOnce(&mut T)) -> bool {
        match self.cell.try_borrow_mut() {
            Ok(mut g) => match g.as_mut() {
                Some(v) => {
                    f(v);
                    true
                }
                None => false,
            },
            Err(_) => {
                self.skipped.set(self.skipped.get() + 1);
                false
            }
        }
    }

    /// The state is borrowed right now, or present.
    pub fn busy_or_present(&self) -> bool {
        self.cell.try_borrow().map_or(true, |g| g.is_some())
    }

    /// Messages skipped so far because the state was borrowed.
    pub fn skipped(&self) -> u64 {
        self.skipped.get()
    }
}

/// The menu sequence: `model` under a short borrow, `show` with nothing borrowed, `exec` under a
/// new short borrow. Returns the number of messages skipped while the menu was open (logged
/// when non-zero; it should always be zero).
pub fn menu_flow<T>(
    cell: &MainCell<T>,
    model: impl FnOnce(&mut T) -> MenuModel,
    show: impl FnOnce(&MenuModel) -> Option<MenuCommand>,
    exec: impl FnOnce(&mut T, MenuCommand),
) -> u64 {
    let mut m = None;
    cell.with(|t| m = Some(model(t)));
    let Some(m) = m else { return 0 };
    let before = cell.skipped();
    let chosen = show(&m);
    let skipped = cell.skipped() - before;
    if skipped > 0 {
        log::warn!("{skipped} window messages were skipped while the tray menu was open");
    }
    if let Some(c) = chosen {
        log::info!("tray menu: {c:?}");
        cell.with(|t| exec(t, c));
    }
    skipped
}

/// What the menu commands and the icon click do, so the mapping is testable.
pub trait MenuActions {
    /// Exactly what the hotkey does.
    fn save_replay(&mut self);
    /// Start the window program (`--settings` when `settings`).
    fn open_app(&mut self, settings: bool);
    /// Create and open the clips folder.
    fn open_clips_folder(&mut self);
    /// The user's own pause (`buffer.set_paused`).
    fn user_paused(&self) -> bool;
    /// `buffer.set_paused`.
    fn set_user_paused(&mut self, paused: bool);
    /// The clean shutdown of `daemon.shutdown`.
    fn quit(&mut self);
}

/// Carries out a menu command.
pub fn run_command(c: MenuCommand, a: &mut impl MenuActions) {
    match c {
        MenuCommand::SaveReplay => a.save_replay(),
        MenuCommand::OpenApp => a.open_app(false),
        MenuCommand::OpenClipsFolder => a.open_clips_folder(),
        MenuCommand::ToggleBuffering => {
            let paused = a.user_paused();
            a.set_user_paused(!paused);
        }
        MenuCommand::Settings => a.open_app(true),
        MenuCommand::Quit => a.quit(),
    }
}

/// The tray icon (added when possible) and the save feedback outputs. Main thread only.
pub struct ShellUi {
    hwnd: isize,
    tray: Option<TrayIcon>,
    /// What the icon shows, or will show once it can be added.
    view: (TrayState, String),
    feedback: ShellFeedback,
    dark_menus: bool,
}

impl ShellUi {
    /// Creates the toast window and adds the icon to `hwnd` (a failure is logged; the icon is
    /// added when the taskbar announces itself).
    pub fn new(hwnd: HWND) -> Self {
        let mut s = ShellUi {
            hwnd: hwnd.0 as isize,
            tray: None,
            view: (TrayState::Paused, tooltip_text("starting", None)),
            feedback: ShellFeedback::new(),
            dark_menus: false,
        };
        s.try_add();
        s
    }

    fn try_add(&mut self) {
        match TrayIcon::add(self.hwnd, WM_APP_TRAY, self.view.0, &self.view.1) {
            Ok(t) => {
                self.tray = Some(t);
                log::info!("tray icon added");
            }
            Err(e) => {
                log::warn!("tray icon not added ({e}); adding it when the taskbar is created")
            }
        }
    }

    /// Shows `view`. No system call when it is unchanged and the icon already shows it
    /// (`TrayIcon::update` decides; a failed update is tried again at the next status check).
    fn show(&mut self, view: (TrayState, String)) {
        let changed = view != self.view;
        self.view = view;
        if let Some(t) = &mut self.tray
            && let Err(e) = t.update(self.view.0, &self.view.1)
        {
            // Logged once per new view, not at every retry.
            if changed {
                log::warn!("tray icon not updated: {e}");
            }
        }
    }

    /// `TaskbarCreated`: Explorer (re)started.
    fn on_taskbar_created(&mut self) {
        match &mut self.tray {
            Some(t) => match t.re_add() {
                Ok(()) => log::info!("tray icon added again (taskbar created)"),
                Err(e) => log::warn!("tray icon not added again: {e}"),
            },
            None => self.try_add(),
        }
    }

    /// `WM_DISPLAYCHANGE`: the small-icon size may have changed.
    fn on_display_change(&mut self) {
        if let Some(t) = &mut self.tray
            && let Err(e) = t.re_add()
        {
            log::warn!("tray icon not added again after a display change: {e}");
        }
    }

    /// Removes the icon (shutdown, before the window is destroyed).
    pub fn remove_icon(&mut self) {
        if self.tray.take().is_some() {
            log::info!("tray icon removed");
        }
    }
}

impl App {
    /// Updates the icon from `s` (called where the status is compared).
    pub(crate) fn refresh_tray(&mut self, s: &RecorderStatus) {
        self.shell.show(tray_view(s));
    }

    /// Decodes a tray callback message.
    pub fn on_tray(&mut self, wparam: usize, lparam: isize) -> Option<TrayEvent> {
        self.shell.tray.as_mut()?.decode(wparam, lparam)
    }

    /// The menu model for the current status (and the one-time dark-menu switch).
    pub fn menu_model(&mut self) -> MenuModel {
        if !self.shell.dark_menus {
            self.shell.dark_menus = true;
            yoink_shell::enable_dark_menus();
        }
        tray_view::menu_model(&self.status(), self.user_paused)
    }

    /// Carries out a command chosen from the menu.
    pub fn on_menu_command(&mut self, c: MenuCommand) {
        run_command(c, self);
    }

    /// `TaskbarCreated`.
    pub fn on_taskbar_created(&mut self) {
        self.shell.on_taskbar_created();
    }

    /// `WM_DISPLAYCHANGE`, the tray part (at once; the rest is in [`crate::display_change`]).
    pub(crate) fn shell_display_change(&mut self) {
        self.shell.on_display_change();
    }

    /// The name of the game being recorded, or "Desktop".
    pub(crate) fn game_or_desktop(&self) -> String {
        self.current_game()
            .map(|g| g.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| tray_view::DESKTOP.to_owned())
    }

    /// A save asked for by the hotkey or the menu.
    pub(crate) fn save_from_user(&mut self, origin: Origin) {
        let Err(e) = self.request_save(origin.reason(), None) else {
            return;
        };
        let busy = e.code == ErrorCode::SaveInProgress;
        if self.console {
            println!(
                "save ignored: {}",
                if busy { "Busy" } else { "NotBuffering" }
            );
        }
        let ev = if busy {
            SaveEvent::Busy
        } else {
            SaveEvent::NotBuffering {
                origin,
                reason: not_buffering_reason(&self.status()),
            }
        };
        self.save_feedback(&ev);
    }

    /// Toast, sound or beep for `ev`, with the notification settings as they are now.
    pub(crate) fn save_feedback(&mut self, ev: &SaveEvent) {
        let g = &self.settings.general;
        let f = feedback::decide(ev, g.save_toast, g.save_sound);
        let monitor = self.sup.pipeline().map_or(0, |p| p.captured_monitor());
        feedback::deliver(&f, monitor, &mut self.shell.feedback);
    }
}

impl MenuActions for App {
    fn save_replay(&mut self) {
        self.save_from_user(Origin::Menu);
    }

    fn open_app(&mut self, settings: bool) {
        launch::open_ui(settings);
    }

    fn open_clips_folder(&mut self) {
        launch::open_folder(self.paths.clips_dir(&self.settings));
    }

    fn user_paused(&self) -> bool {
        self.user_paused
    }

    fn set_user_paused(&mut self, paused: bool) {
        self.set_paused(paused);
        self.check_status();
    }

    fn quit(&mut self) {
        self.request_shutdown("Quit Yoink (tray menu)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        paused: bool,
    }

    impl MenuActions for Fake {
        fn save_replay(&mut self) {
            self.calls.push("save".into());
        }
        fn open_app(&mut self, settings: bool) {
            self.calls.push(format!("open settings={settings}"));
        }
        fn open_clips_folder(&mut self) {
            self.calls.push("folder".into());
        }
        fn user_paused(&self) -> bool {
            self.paused
        }
        fn set_user_paused(&mut self, paused: bool) {
            self.calls.push(format!("paused={paused}"));
            self.paused = paused;
        }
        fn quit(&mut self) {
            self.calls.push("quit".into());
        }
    }

    #[test]
    fn commands_reach_their_methods() {
        let mut f = Fake::default();
        for c in [
            MenuCommand::SaveReplay,
            MenuCommand::OpenApp,
            MenuCommand::OpenClipsFolder,
            MenuCommand::ToggleBuffering,
            MenuCommand::ToggleBuffering,
            MenuCommand::Settings,
            MenuCommand::Quit,
        ] {
            run_command(c, &mut f);
        }
        assert_eq!(
            f.calls,
            [
                "save",
                "open settings=false",
                "folder",
                "paused=true",
                "paused=false",
                "open settings=true",
                "quit"
            ]
        );
    }

    mod pumping {
        use super::*;
        use std::time::{Duration, Instant};
        use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_MESSAGE,
            KillTimer, MSG, PM_REMOVE, PeekMessageW, RegisterClassExW, SetTimer, WINDOW_EX_STYLE,
            WINDOW_STYLE, WM_TIMER, WNDCLASSEXW,
        };
        use windows::core::{PCWSTR, w};

        #[derive(Default)]
        struct State {
            ticks: u32,
            executed: Option<MenuCommand>,
        }

        thread_local! {
            static CELL: MainCell<State> = const { MainCell::new() };
        }

        unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            if msg == WM_TIMER {
                CELL.with(|c| c.with(|s| s.ticks += 1));
                return LRESULT(0);
            }
            // SAFETY: default handling.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }

        /// A message-only window (never visible) with a 10 ms timer.
        fn window() -> HWND {
            // SAFETY: handle of this executable.
            let inst = unsafe { GetModuleHandleW(PCWSTR::null()) }.unwrap();
            let class = w!("YoinkdMenuFlowTest");
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc),
                hInstance: inst.into(),
                lpszClassName: class,
                ..Default::default()
            };
            // SAFETY: valid class; registering twice in one process just fails.
            unsafe { RegisterClassExW(&wc) };
            // SAFETY: a message-only window of the class above.
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    w!(""),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    Some(inst.into()),
                    None,
                )
            }
            .unwrap();
            // SAFETY: our window.
            assert_ne!(unsafe { SetTimer(Some(hwnd), 1, 10, None) }, 0);
            hwnd
        }

        /// A stand-in for `show_menu`: a nested message loop for 300 ms, like the menu's.
        fn pump_like_a_menu(_: &MenuModel) -> Option<MenuCommand> {
            let end = Instant::now() + Duration::from_millis(300);
            let mut m = MSG::default();
            while Instant::now() < end {
                // SAFETY: standard nested loop on this thread.
                while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                    // SAFETY: `m` was filled by PeekMessageW.
                    unsafe { DispatchMessageW(&m) };
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Some(MenuCommand::ToggleBuffering)
        }

        #[test]
        fn no_message_is_skipped_while_the_menu_is_open() {
            let hwnd = window();
            CELL.with(|c| c.set(State::default()));
            let skipped = CELL.with(|c| {
                menu_flow(
                    c,
                    |_| MenuModel::default(),
                    pump_like_a_menu,
                    |s, cmd| s.executed = Some(cmd),
                )
            });
            let (ticks, executed) = CELL.with(|c| {
                let mut r = (0, None);
                c.with(|s| r = (s.ticks, s.executed));
                r
            });
            assert_eq!(skipped, 0);
            assert!(ticks >= 5, "only {ticks} ticks ran during the menu");
            assert_eq!(executed, Some(MenuCommand::ToggleBuffering));

            // The control: the same loop with the state borrowed skips every tick.
            CELL.with(|c| {
                let before = c.skipped();
                c.with(|_| {
                    pump_like_a_menu(&MenuModel::default());
                });
                assert!(c.skipped() - before >= 5, "the control skipped nothing");
            });
            // SAFETY: our window and timer.
            unsafe {
                let _ = KillTimer(Some(hwnd), 1);
                let _ = DestroyWindow(hwnd);
            }
            assert!(CELL.with(|c| c.take()).is_some());
            assert!(!CELL.with(|c| c.busy_or_present()));
        }
    }
}
