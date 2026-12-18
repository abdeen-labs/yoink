// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The hook hotkey (`replay.hotkey_mode = "hook"`): a `WH_KEYBOARD_LL` hook that posts a message
//! when the configured combination goes down. It looks only at whether the configured key is the
//! one in the event, never records or forwards any key, and always passes every key on.

use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, AtomicU64, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, PostMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows::core::PCWSTR;

use crate::error::{ResultExt, ShellError};

/// Modifier keys (left or right).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    /// Ctrl.
    pub ctrl: bool,
    /// Alt.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
    /// Windows key.
    pub win: bool,
}

impl Mods {
    fn bits(self) -> u8 {
        self.ctrl as u8 | (self.alt as u8) << 1 | (self.shift as u8) << 2 | (self.win as u8) << 3
    }

    fn from_bits(b: u8) -> Mods {
        Mods {
            ctrl: b & 1 != 0,
            alt: b & 2 != 0,
            shift: b & 4 != 0,
            win: b & 8 != 0,
        }
    }
}

/// What the hook remembers between events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HookState {
    /// The configured key is down (later key-downs are auto-repeat).
    key_is_down: bool,
    /// When the hotkey last fired (`GetTickCount64` ms).
    last_fire_ms: Option<u64>,
}

impl HookState {
    /// Nothing held, never fired.
    pub const fn new() -> HookState {
        HookState {
            key_is_down: false,
            last_fire_ms: None,
        }
    }
}

/// The decision the hook makes, pure: given the event and state, should it fire? Fires on the
/// first key-down of `want_vk` while exactly `want` modifiers are held, unless it fired less than
/// [`HookHotkey::MIN_SPACING_MS`] ago. Auto-repeat key-downs (the key is already down) never fire.
pub fn hook_decide(
    state: &mut HookState,
    vk_event: u32,
    key_down: bool,
    held: Mods,
    want_vk: u32,
    want: Mods,
    now_ms: u64,
) -> bool {
    if vk_event != want_vk {
        return false;
    }
    if !key_down {
        state.key_is_down = false;
        return false;
    }
    if state.key_is_down {
        return false; // auto-repeat
    }
    state.key_is_down = true;
    if held != want {
        return false;
    }
    if let Some(last) = state.last_fire_ms
        && now_ms.saturating_sub(last) < HookHotkey::MIN_SPACING_MS
    {
        return false;
    }
    state.last_fire_ms = Some(now_ms);
    true
}

// The hook's configuration and state. One hook per process; written by `install` before the hook
// exists and read only by the hook callback, which runs on the installing thread.
static INSTALLED: AtomicBool = AtomicBool::new(false);
static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static TARGET_MSG: AtomicU32 = AtomicU32::new(0);
static WANT_VK: AtomicU32 = AtomicU32::new(0);
static WANT_MODS: AtomicU8 = AtomicU8::new(0);
static KEY_DOWN: AtomicBool = AtomicBool::new(false);
/// `u64::MAX` = never fired.
static LAST_FIRE: AtomicU64 = AtomicU64::new(u64::MAX);
/// A failed post was logged (log once, so nothing can recur per key press).
static POST_FAILED_LOGGED: AtomicBool = AtomicBool::new(false);

/// An installed low-level keyboard hook. Dropping it unhooks.
pub struct HookHotkey {
    hook: HHOOK,
    _not_send: PhantomData<*const ()>,
}

impl HookHotkey {
    /// Triggers closer together than this are ignored.
    pub const MIN_SPACING_MS: u64 = 800;

    /// Installs the low-level keyboard hook on the calling thread. Windows calls the hook
    /// synchronously on that thread for every key press on the machine, so the thread must do
    /// nothing but pump messages; in the daemon use [`crate::HookThread`], which owns such a
    /// thread.
    /// When `vk` goes down with exactly `mods` held, `msg` is posted to `hwnd` with `wParam` and
    /// `lParam` 0. One per process: a second install while one exists is an error.
    pub fn install(hwnd: isize, msg: u32, vk: u32, mods: Mods) -> Result<HookHotkey, ShellError> {
        if INSTALLED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(ShellError::HookAlreadyInstalled);
        }
        TARGET_HWND.store(hwnd, Ordering::Relaxed);
        TARGET_MSG.store(msg, Ordering::Relaxed);
        WANT_VK.store(vk, Ordering::Relaxed);
        WANT_MODS.store(mods.bits(), Ordering::Relaxed);
        KEY_DOWN.store(false, Ordering::Relaxed);
        LAST_FIRE.store(u64::MAX, Ordering::Relaxed);
        // SAFETY: handle of this executable (the hook procedure lives in it).
        let module = unsafe { GetModuleHandleW(PCWSTR::null()) };
        // SAFETY: `hook_proc` has the HOOKPROC signature and lives for the whole process.
        let hook = module.and_then(|m| unsafe {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Some(m.into()), 0)
        });
        match hook.ctx("SetWindowsHookExW(WH_KEYBOARD_LL)") {
            Ok(hook) => Ok(HookHotkey {
                hook,
                _not_send: PhantomData,
            }),
            Err(e) => {
                INSTALLED.store(false, Ordering::Release);
                Err(e)
            }
        }
    }
}

impl Drop for HookHotkey {
    fn drop(&mut self) {
        // SAFETY: the hook was installed by `install` and is removed once, here.
        if let Err(e) = unsafe { UnhookWindowsHookEx(self.hook) } {
            log::warn!("UnhookWindowsHookEx failed: {e}");
        }
        INSTALLED.store(false, Ordering::Release);
    }
}

fn key_held(vk: u16) -> bool {
    // SAFETY: plain call; the high bit is set while the key is down.
    let state = unsafe { GetAsyncKeyState(vk as i32) };
    state < 0
}

/// The hook procedure. Returns in microseconds: a few atomic loads, at most four
/// `GetAsyncKeyState` calls and one `PostMessageW` when the configured key is in the event, and
/// always `CallNextHookEx`.
unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        // SAFETY: for HC_ACTION, lParam points to a KBDLLHOOKSTRUCT valid during this call.
        let vk = unsafe { (*(lparam.0 as *const KBDLLHOOKSTRUCT)).vkCode };
        let want_vk = WANT_VK.load(Ordering::Relaxed);
        if vk == want_vk {
            let down = match wparam.0 as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
                WM_KEYUP | WM_SYSKEYUP => Some(false),
                _ => None,
            };
            if let Some(down) = down {
                on_key(vk, down);
            }
        }
    }
    // SAFETY: passes every event on unchanged; the hook handle argument is ignored by Windows.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn on_key(vk: u32, down: bool) {
    let last = LAST_FIRE.load(Ordering::Relaxed);
    let mut state = HookState {
        key_is_down: KEY_DOWN.load(Ordering::Relaxed),
        last_fire_ms: (last != u64::MAX).then_some(last),
    };
    let held = if down {
        Mods {
            ctrl: key_held(VK_CONTROL.0),
            alt: key_held(VK_MENU.0),
            shift: key_held(VK_SHIFT.0),
            win: key_held(VK_LWIN.0) || key_held(VK_RWIN.0),
        }
    } else {
        Mods::default()
    };
    // SAFETY: plain call.
    let now = unsafe { GetTickCount64() };
    let want = Mods::from_bits(WANT_MODS.load(Ordering::Relaxed));
    let fire = hook_decide(&mut state, vk, down, held, vk, want, now);
    KEY_DOWN.store(state.key_is_down, Ordering::Relaxed);
    LAST_FIRE.store(state.last_fire_ms.unwrap_or(u64::MAX), Ordering::Relaxed);
    if fire {
        let hwnd = HWND(TARGET_HWND.load(Ordering::Relaxed) as *mut _);
        let msg = TARGET_MSG.load(Ordering::Relaxed);
        // SAFETY: PostMessageW does not block and tolerates a destroyed window.
        if unsafe { PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0)) }.is_err()
            && !POST_FAILED_LOGGED.swap(true, Ordering::Relaxed)
        {
            // Logged once per process; never mentions the key.
            log::warn!("hook hotkey: PostMessageW failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F8: u32 = 0x77;
    const F9: u32 = 0x78;
    const ALT: Mods = Mods {
        ctrl: false,
        alt: true,
        shift: false,
        win: false,
    };

    #[test]
    fn decide() {
        let mut s = HookState::new();
        // Exact combination fires.
        assert!(hook_decide(&mut s, F8, true, ALT, F8, ALT, 10_000));
        // Auto-repeat does not.
        assert!(!hook_decide(&mut s, F8, true, ALT, F8, ALT, 10_030));
        assert!(!hook_decide(&mut s, F8, true, ALT, F8, ALT, 11_000));
        // Key-up never fires.
        assert!(!hook_decide(&mut s, F8, false, ALT, F8, ALT, 11_010));
        // After key-up but within 800 ms of the last fire: no.
        assert!(!hook_decide(&mut s, F8, true, ALT, F8, ALT, 10_700));
        assert!(!hook_decide(&mut s, F8, false, ALT, F8, ALT, 10_710));
        // After key-up and 800 ms: fires again.
        assert!(hook_decide(&mut s, F8, true, ALT, F8, ALT, 10_800));
        assert!(!hook_decide(&mut s, F8, false, ALT, F8, ALT, 10_850));

        // Extra modifier.
        let mut s = HookState::new();
        let alt_shift = Mods { shift: true, ..ALT };
        assert!(!hook_decide(&mut s, F8, true, alt_shift, F8, ALT, 1_000));
        assert!(!hook_decide(&mut s, F8, false, alt_shift, F8, ALT, 1_010));
        // Missing modifier.
        assert!(!hook_decide(
            &mut s,
            F8,
            true,
            Mods::default(),
            F8,
            ALT,
            1_020
        ));
        assert!(!hook_decide(
            &mut s,
            F8,
            false,
            Mods::default(),
            F8,
            ALT,
            1_030
        ));
        // A different key never fires, down or up.
        assert!(!hook_decide(&mut s, F9, true, ALT, F8, ALT, 5_000));
        assert!(!hook_decide(&mut s, F9, false, ALT, F8, ALT, 5_010));
        // A failed attempt does not start the spacing window.
        assert!(hook_decide(&mut s, F8, true, ALT, F8, ALT, 1_040));
    }

    #[test]
    fn mods_bits_round_trip() {
        for b in 0..16u8 {
            assert_eq!(Mods::from_bits(b).bits(), b);
        }
    }
}
