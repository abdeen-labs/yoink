// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! [`ForegroundHook`]: an out-of-context WinEvent hook that turns foreground changes into a
//! posted message.

use std::cell::RefCell;
use std::ffi::c_void;
use std::marker::PhantomData;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, GetForegroundWindow, PostMessageW,
    WINEVENT_OUTOFCONTEXT,
};

use crate::error::GameError;

/// One installed hook: (hook handle, target window, message).
type Route = (isize, isize, u32);

thread_local! {
    /// Hooks installed on this thread. The callback runs on the installing thread, so a
    /// thread-local is enough and needs no lock.
    static ROUTES: RefCell<Vec<Route>> = const { RefCell::new(Vec::new()) };
}

/// Posts `msg` to a window whenever the foreground window changes.
///
/// Two hooks are installed: `EVENT_SYSTEM_FOREGROUND` and `EVENT_SYSTEM_MINIMIZEEND` (a window
/// restored from the taskbar does not always produce a foreground event when it was already the
/// foreground window). wParam is the new foreground HWND in both cases (for `MINIMIZEEND` read
/// with `GetForegroundWindow`), lParam is 0. The receiver should treat the message as "look
/// again" and call [`foreground_window`](crate::foreground_window) rather than trust wParam.
///
/// Not `Send`: it must be dropped on the thread that installed it.
pub struct ForegroundHook {
    hooks: [isize; 2],
    _not_send: PhantomData<*const ()>,
}

impl ForegroundHook {
    /// Installs an out-of-context `EVENT_SYSTEM_FOREGROUND` hook (and `EVENT_SYSTEM_MINIMIZEEND`)
    /// that posts `msg` to `hwnd` (wParam = the new foreground HWND). Must be created on a thread
    /// that pumps messages; the callback runs on that thread and does nothing but
    /// `PostMessageW`. Drop unhooks.
    pub fn install(hwnd: isize, msg: u32) -> Result<ForegroundHook, GameError> {
        let fg = install_one(EVENT_SYSTEM_FOREGROUND)?;
        let me = match install_one(EVENT_SYSTEM_MINIMIZEEND) {
            Ok(h) => h,
            Err(e) => {
                unhook(fg);
                return Err(e);
            }
        };
        ROUTES.with_borrow_mut(|r| {
            r.push((fg, hwnd, msg));
            r.push((me, hwnd, msg));
        });
        Ok(ForegroundHook {
            hooks: [fg, me],
            _not_send: PhantomData,
        })
    }
}

impl Drop for ForegroundHook {
    fn drop(&mut self) {
        for &h in &self.hooks {
            unhook(h);
        }
        ROUTES.with_borrow_mut(|r| r.retain(|(h, ..)| !self.hooks.contains(h)));
    }
}

fn install_one(event: u32) -> Result<isize, GameError> {
    // SAFETY: `callback` matches WINEVENTPROC and lives for the program; out-of-context hooks
    // need no module handle; 0/0 means all processes and threads.
    let h = unsafe {
        SetWinEventHook(
            event,
            event,
            None,
            Some(callback),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if h.is_invalid() {
        return Err(GameError::Hook { event });
    }
    Ok(h.0 as isize)
}

fn unhook(h: isize) {
    // SAFETY: `h` was returned by SetWinEventHook on this thread and is unhooked once.
    let _ = unsafe { UnhookWinEvent(HWINEVENTHOOK(h as *mut c_void)) };
}

unsafe extern "system" fn callback(
    hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let key = hook.0 as isize;
    // `try_with` / `try_borrow`: never panic inside a callback called by the system (for
    // example during thread teardown or re-entrancy).
    let route = ROUTES
        .try_with(|r| {
            r.try_borrow()
                .ok()
                .and_then(|r| r.iter().find(|(h, ..)| *h == key).copied())
        })
        .ok()
        .flatten();
    let Some((_, target, msg)) = route else {
        return;
    };
    let fg = if event == EVENT_SYSTEM_FOREGROUND {
        hwnd
    } else {
        // SAFETY: plain call without arguments.
        unsafe { GetForegroundWindow() }
    };
    // SAFETY: PostMessageW only queues a message; an invalid target just fails.
    let _ = unsafe {
        PostMessageW(
            Some(HWND(target as *mut c_void)),
            msg,
            WPARAM(fg.0 as usize),
            LPARAM(0),
        )
    };
}
