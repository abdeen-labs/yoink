// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The save hotkey (architecture 11.3, D-36): `RegisterHotKey` on the main window
//! (`replay.hotkey_mode = "register"`) or a low-level keyboard hook on a thread of its own
//! (`"hook"`), re-installed when the setting changes, and suspended while a UI captures a new
//! combination (`hotkey.suspend`). Main thread only.
//!
//! The manager's logic (mode changes, suspension by several clients, failures) is separate from
//! the two system mechanisms, which sit behind [`HotkeyBackend`].

use std::collections::BTreeSet;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use yoink_proto::hotkey::Hotkey;
use yoink_proto::settings::{HotkeyMode, Settings};
use yoink_proto::status::HotkeyStatus;
use yoink_shell::{HookThread, Mods};

use crate::ipc::ClientId;

/// The hotkey id on the main window.
pub const HOTKEY_ID: i32 = 1;

/// The two system mechanisms. Each `install` either puts the hotkey in place or reports why not;
/// each `remove` takes away what the matching `install` put in place (and is only called then).
pub trait HotkeyBackend {
    /// `RegisterHotKey` on the main window.
    fn register(&mut self, hk: &Hotkey) -> Result<(), String>;
    /// `UnregisterHotKey`.
    fn unregister(&mut self);
    /// Starts the hook thread. Returns a short description for the log.
    fn start_hook(&mut self, hk: &Hotkey) -> Result<String, String>;
    /// Stops the hook thread (removing the hook).
    fn stop_hook(&mut self);
}

/// The real mechanisms: `RegisterHotKey` on `hwnd`, and a [`HookThread`] posting `hook_msg` to
/// `hwnd`.
pub struct Win32Hotkeys {
    hwnd: HWND,
    hook_msg: u32,
    hook: Option<HookThread>,
}

impl Win32Hotkeys {
    /// Mechanisms for the main window `hwnd`; the hook posts `hook_msg`.
    pub fn new(hwnd: HWND, hook_msg: u32) -> Self {
        Self {
            hwnd,
            hook_msg,
            hook: None,
        }
    }
}

/// The hook's modifier set for `hk`.
pub fn hook_mods(hk: &Hotkey) -> Mods {
    Mods {
        ctrl: hk.mods.ctrl,
        alt: hk.mods.alt,
        shift: hk.mods.shift,
        win: hk.mods.win,
    }
}

impl HotkeyBackend for Win32Hotkeys {
    fn register(&mut self, hk: &Hotkey) -> Result<(), String> {
        let mods = HOT_KEY_MODIFIERS(hk.register_modifiers()) | MOD_NOREPEAT;
        // SAFETY: `hwnd` is our window, on this thread; WM_HOTKEY is posted to it.
        unsafe { RegisterHotKey(Some(self.hwnd), HOTKEY_ID, mods, hk.vk) }
            .map_err(|e| e.to_string())
    }

    fn unregister(&mut self) {
        // SAFETY: the hotkey registered on our window by `register`.
        let _ = unsafe { UnregisterHotKey(Some(self.hwnd), HOTKEY_ID) };
    }

    fn start_hook(&mut self, hk: &Hotkey) -> Result<String, String> {
        // A hook still in place would make the spawn fail (one per process).
        self.hook = None;
        let t = HookThread::spawn(self.hwnd.0 as isize, self.hook_msg, hk.vk, hook_mods(hk))
            .map_err(|e| e.to_string())?;
        let detail = format!("thread yoink-hook, priority {}", t.priority());
        self.hook = Some(t);
        Ok(detail)
    }

    fn stop_hook(&mut self) {
        // Dropping the thread quits it, which unhooks on that thread, and joins it.
        self.hook = None;
    }
}

/// Registration state of the save hotkey.
pub struct HotkeyManager<B: HotkeyBackend = Win32Hotkeys> {
    backend: B,
    console: bool,
    hotkey: Hotkey,
    combo: String,
    /// The configured mode (the one in effect whenever the hotkey is in place).
    mode: HotkeyMode,
    /// What is in place right now: `Some(mode)` after a successful install.
    active: Option<HotkeyMode>,
    /// Clients holding a suspension.
    suspended_by: BTreeSet<ClientId>,
}

impl HotkeyManager<Win32Hotkeys> {
    /// Puts the hotkey of `settings` in place on `hwnd`; in hook mode the hook posts `hook_msg`.
    pub fn new(hwnd: HWND, hook_msg: u32, settings: &Settings, console: bool) -> Self {
        Self::with_backend(Win32Hotkeys::new(hwnd, hook_msg), settings, console)
    }
}

impl<B: HotkeyBackend> HotkeyManager<B> {
    /// A manager on `backend`, with the hotkey of `settings` put in place.
    pub fn with_backend(backend: B, settings: &Settings, console: bool) -> Self {
        let hotkey = settings.hotkey();
        let mut m = HotkeyManager {
            backend,
            console,
            hotkey,
            combo: hotkey.to_string(),
            mode: settings.replay.hotkey_mode,
            active: None,
            suspended_by: BTreeSet::new(),
        };
        m.install();
        m
    }

    /// Takes the hotkey and mode of `settings`: removes what is in place and installs the new
    /// one (unless suspended). A failure leaves the hotkey not in place; it is reported in
    /// status.
    pub fn update(&mut self, settings: &Settings) {
        self.remove();
        self.hotkey = settings.hotkey();
        self.combo = self.hotkey.to_string();
        self.mode = settings.replay.hotkey_mode;
        if self.suspended_by.is_empty() {
            self.install();
        }
    }

    fn install(&mut self) {
        let hk = self.hotkey;
        let r = match self.mode {
            HotkeyMode::Register => self.backend.register(&hk).map(|()| "registered".to_owned()),
            HotkeyMode::Hook => self
                .backend
                .start_hook(&hk)
                .map(|d| format!("hooked ({d})")),
        };
        match r {
            Ok(what) => {
                self.active = Some(self.mode);
                log::info!("hotkey {hk} {what}");
                if self.console {
                    println!("hotkey {hk} {what}");
                }
            }
            Err(e) => {
                self.active = None;
                match self.mode {
                    HotkeyMode::Register => log::warn!(
                        "hotkey {hk} could not be registered ({e}); another program may own it"
                    ),
                    HotkeyMode::Hook => {
                        log::warn!("hotkey {hk}: the keyboard hook could not be installed ({e})")
                    }
                }
                if self.console {
                    println!("hotkey {hk} NOT registered: {e}");
                }
            }
        }
    }

    fn remove(&mut self) {
        match self.active.take() {
            Some(HotkeyMode::Register) => {
                self.backend.unregister();
                log::info!("hotkey {} unregistered", self.combo);
            }
            Some(HotkeyMode::Hook) => {
                self.backend.stop_hook();
                log::info!("hotkey {} unhooked (hook thread stopped)", self.combo);
            }
            None => {}
        }
    }

    /// `hotkey.suspend` from `client`. The hotkey is taken away while at least one client
    /// holds a suspension. Returns true when what is in place changed.
    pub fn suspend(&mut self, client: ClientId, suspended: bool) -> bool {
        let was = self.suspended_by.is_empty();
        if suspended {
            self.suspended_by.insert(client);
        } else {
            self.suspended_by.remove(&client);
        }
        self.apply_suspension(was)
    }

    /// A client went away: its suspension ends. Returns true when what is in place changed.
    pub fn release(&mut self, client: ClientId) -> bool {
        let was = self.suspended_by.is_empty();
        self.suspended_by.remove(&client);
        self.apply_suspension(was)
    }

    fn apply_suspension(&mut self, was_free: bool) -> bool {
        let free = self.suspended_by.is_empty();
        if was_free == free {
            return false;
        }
        if free {
            log::info!("hotkey suspension ended");
            self.install();
        } else {
            log::info!("hotkey suspended");
            self.remove();
        }
        true
    }

    /// The status block: `registered` is true while the registration or the hook is in place.
    pub fn status(&self) -> HotkeyStatus {
        HotkeyStatus {
            combo: self.combo.clone(),
            registered: self.active.is_some(),
            mode: self.mode,
        }
    }

    /// The hotkey should be in place and is not (`hotkey_unregistered`); never while suspended.
    pub fn failed(&self) -> bool {
        self.suspended_by.is_empty() && self.active.is_none()
    }

    /// Removes whatever is in place (shutdown).
    pub fn shutdown(&mut self) {
        self.remove();
    }

    #[cfg(test)]
    fn backend(&self) -> &B {
        &self.backend
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records calls; refuses what it is told to refuse.
    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        registered: bool,
        hooked: bool,
        refuse_register: bool,
        refuse_hook: bool,
    }

    impl HotkeyBackend for Fake {
        fn register(&mut self, hk: &Hotkey) -> Result<(), String> {
            self.calls.push(format!("register {hk}"));
            assert!(!self.registered && !self.hooked, "double install");
            if self.refuse_register {
                return Err("taken".into());
            }
            self.registered = true;
            Ok(())
        }
        fn unregister(&mut self) {
            self.calls.push("unregister".into());
            assert!(self.registered);
            self.registered = false;
        }
        fn start_hook(&mut self, hk: &Hotkey) -> Result<String, String> {
            self.calls.push(format!("hook {hk}"));
            assert!(!self.registered && !self.hooked, "double install");
            if self.refuse_hook {
                return Err("no hook".into());
            }
            self.hooked = true;
            Ok("fake".into())
        }
        fn stop_hook(&mut self) {
            self.calls.push("unhook".into());
            assert!(self.hooked);
            self.hooked = false;
        }
    }

    fn settings(hotkey: &str, mode: HotkeyMode) -> Settings {
        let mut s = Settings::default();
        s.replay.hotkey = hotkey.into();
        s.replay.hotkey_mode = mode;
        s
    }

    fn calls(m: &mut HotkeyManager<Fake>) -> Vec<String> {
        std::mem::take(&mut m.backend.calls)
    }

    #[test]
    fn register_mode_and_mode_changes() {
        let mut m = HotkeyManager::with_backend(
            Fake::default(),
            &settings("Alt+F8", HotkeyMode::Register),
            false,
        );
        assert_eq!(calls(&mut m), ["register Alt+F8"]);
        let s = m.status();
        assert_eq!(
            (s.combo.as_str(), s.registered, s.mode),
            ("Alt+F8", true, HotkeyMode::Register)
        );
        assert!(!m.failed());

        // Register -> hook: unregister, then hook.
        m.update(&settings("Alt+F8", HotkeyMode::Hook));
        assert_eq!(calls(&mut m), ["unregister", "hook Alt+F8"]);
        let s = m.status();
        assert_eq!((s.registered, s.mode), (true, HotkeyMode::Hook));
        assert!(m.backend().hooked && !m.backend().registered);

        // A new combination in hook mode: the thread is stopped and started again.
        m.update(&settings("Ctrl+F9", HotkeyMode::Hook));
        assert_eq!(calls(&mut m), ["unhook", "hook Ctrl+F9"]);
        assert_eq!(m.status().combo, "Ctrl+F9");

        // Hook -> register.
        m.update(&settings("Ctrl+F9", HotkeyMode::Register));
        assert_eq!(calls(&mut m), ["unhook", "register Ctrl+F9"]);
        assert_eq!(m.status().mode, HotkeyMode::Register);

        m.shutdown();
        assert_eq!(calls(&mut m), ["unregister"]);
        assert!(!m.status().registered);
        m.shutdown();
        assert!(calls(&mut m).is_empty());
    }

    #[test]
    fn suspension_by_two_clients_in_both_modes() {
        for mode in [HotkeyMode::Register, HotkeyMode::Hook] {
            let (on, off) = match mode {
                HotkeyMode::Register => ("register Alt+F8", "unregister"),
                HotkeyMode::Hook => ("hook Alt+F8", "unhook"),
            };
            let mut m =
                HotkeyManager::with_backend(Fake::default(), &settings("Alt+F8", mode), false);
            calls(&mut m);
            let (a, b): (ClientId, ClientId) = (1, 2);
            assert!(m.suspend(a, true));
            assert_eq!(calls(&mut m), [off]);
            assert!(!m.status().registered);
            assert!(!m.failed(), "suspended is not a failure");
            assert!(!m.suspend(b, true));
            // A setting change while suspended takes effect at the end of the suspension.
            m.update(&settings("Alt+F8", mode));
            assert!(calls(&mut m).is_empty());
            assert!(!m.suspend(a, false));
            assert!(calls(&mut m).is_empty());
            // The second client goes away: back in place.
            assert!(m.release(b));
            assert_eq!(calls(&mut m), [on]);
            assert!(m.status().registered);
            assert!(!m.release(b));
            assert_eq!(m.status().mode, mode);
        }
    }

    #[test]
    fn failed_install_in_both_modes() {
        let fake = Fake {
            refuse_hook: true,
            ..Fake::default()
        };
        let mut m = HotkeyManager::with_backend(fake, &settings("Alt+F8", HotkeyMode::Hook), false);
        assert_eq!(calls(&mut m), ["hook Alt+F8"]);
        let s = m.status();
        assert_eq!((s.registered, s.mode), (false, HotkeyMode::Hook));
        assert!(m.failed());
        // Nothing to remove after a failure.
        m.update(&settings("Alt+F8", HotkeyMode::Register));
        assert_eq!(calls(&mut m), ["register Alt+F8"]);
        assert!(!m.failed());

        m.backend.refuse_register = true;
        m.update(&settings("Alt+F9", HotkeyMode::Register));
        assert_eq!(calls(&mut m), ["unregister", "register Alt+F9"]);
        assert!(m.failed());
        // Suspending a failed hotkey changes what status says (no warning while suspended) and
        // the release tries again.
        assert!(m.suspend(7, true));
        assert!(calls(&mut m).is_empty());
        assert!(!m.failed());
        m.backend.refuse_register = false;
        assert!(m.release(7));
        assert_eq!(calls(&mut m), ["register Alt+F9"]);
        assert!(!m.failed());
    }

    #[test]
    fn hook_modifiers() {
        let hk = Hotkey::parse("Ctrl+Shift+F9").unwrap();
        assert_eq!(
            hook_mods(&hk),
            Mods {
                ctrl: true,
                alt: false,
                shift: true,
                win: false
            }
        );
    }
}
