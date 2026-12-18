// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The save hotkey (architecture 11.3): `RegisterHotKey` on the main window, re-registration
//! when the setting changes, and suspension while a UI captures a new combination
//! (`hotkey.suspend`). Main thread only.

use std::collections::BTreeSet;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use yoink_proto::settings::{HotkeyMode, Settings};
use yoink_proto::status::HotkeyStatus;

use crate::ipc::ClientId;

/// The hotkey id on the main window.
pub const HOTKEY_ID: i32 = 1;

/// Registration state of the save hotkey.
pub struct HotkeyManager {
    hwnd: HWND,
    console: bool,
    combo: String,
    mode: HotkeyMode,
    registered: bool,
    /// Clients holding a suspension.
    suspended_by: BTreeSet<ClientId>,
    hook_logged: bool,
}

impl HotkeyManager {
    /// Registers the hotkey of `settings` on `hwnd`.
    pub fn new(hwnd: HWND, settings: &Settings, console: bool) -> Self {
        let mut m = HotkeyManager {
            hwnd,
            console,
            combo: settings.hotkey().to_string(),
            mode: settings.replay.hotkey_mode,
            registered: false,
            suspended_by: BTreeSet::new(),
            hook_logged: false,
        };
        m.update(settings);
        m
    }

    /// Takes the hotkey and mode of `settings` and registers accordingly (unregistering the old
    /// combination first). A failure leaves `registered` false; it is reported in status.
    pub fn update(&mut self, settings: &Settings) {
        self.unregister();
        self.combo = settings.hotkey().to_string();
        self.mode = settings.replay.hotkey_mode;
        if self.mode == HotkeyMode::Hook && !self.hook_logged {
            self.hook_logged = true;
            log::info!(
                "hotkey_mode \"hook\" is not implemented yet (next task); using RegisterHotKey"
            );
        }
        if self.suspended_by.is_empty() {
            self.register(settings);
        }
    }

    fn register(&mut self, settings: &Settings) {
        let hk = settings.hotkey();
        let mods = HOT_KEY_MODIFIERS(hk.register_modifiers()) | MOD_NOREPEAT;
        // SAFETY: `hwnd` is our window, on this thread; WM_HOTKEY is posted to it.
        match unsafe { RegisterHotKey(Some(self.hwnd), HOTKEY_ID, mods, hk.vk) } {
            Ok(()) => {
                self.registered = true;
                log::info!("hotkey {hk} registered");
                if self.console {
                    println!("hotkey {hk} registered");
                }
            }
            Err(e) => {
                self.registered = false;
                log::warn!("hotkey {hk} could not be registered ({e}); another program may own it");
                if self.console {
                    println!("hotkey {hk} NOT registered: {e}");
                }
            }
        }
    }

    fn unregister(&mut self) {
        if self.registered {
            // SAFETY: the hotkey registered on our window by `register`.
            let _ = unsafe { UnregisterHotKey(Some(self.hwnd), HOTKEY_ID) };
            self.registered = false;
            log::info!("hotkey {} unregistered", self.combo);
        }
    }

    /// `hotkey.suspend` from `client`. The hotkey is unregistered while at least one client
    /// holds a suspension. Returns true when the registration changed.
    pub fn suspend(&mut self, client: ClientId, suspended: bool, settings: &Settings) -> bool {
        let was = self.suspended_by.is_empty();
        if suspended {
            self.suspended_by.insert(client);
        } else {
            self.suspended_by.remove(&client);
        }
        self.apply_suspension(was, settings)
    }

    /// A client went away: its suspension ends. Returns true when the registration changed.
    pub fn release(&mut self, client: ClientId, settings: &Settings) -> bool {
        let was = self.suspended_by.is_empty();
        self.suspended_by.remove(&client);
        self.apply_suspension(was, settings)
    }

    fn apply_suspension(&mut self, was_free: bool, settings: &Settings) -> bool {
        let free = self.suspended_by.is_empty();
        if was_free == free {
            return false;
        }
        if free {
            log::info!("hotkey suspension ended");
            self.register(settings);
        } else {
            log::info!("hotkey suspended");
            self.unregister();
        }
        true
    }

    /// The status block.
    pub fn status(&self) -> HotkeyStatus {
        HotkeyStatus {
            combo: self.combo.clone(),
            registered: self.registered,
            mode: self.mode,
        }
    }

    /// The hotkey should be registered and is not (`hotkey_unregistered`); never while
    /// suspended.
    pub fn failed(&self) -> bool {
        self.suspended_by.is_empty() && !self.registered
    }

    /// Unregisters (shutdown).
    pub fn shutdown(&mut self) {
        self.unregister();
    }
}
