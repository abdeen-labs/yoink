// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The wiring of [`crate::away`] on the main thread (architecture 11.4): session notifications
//! (`WTSRegisterSessionNotification`, `WM_WTSSESSION_CHANGE`), power broadcasts
//! (`WM_POWERBROADCAST`) and the input-desktop probe.
//!
//! - The probe is one `OpenInputDesktop` call (and `CloseDesktop`) on every eighth 250 ms tick
//!   (2 s), and once more right after an unlock or reconnect when the last probe failed. No timer
//!   and no thread of its own.
//! - A suspend applies the hold before the message handler returns (Windows gives about two
//!   seconds; stopping the pipeline takes tens of milliseconds). Lock and disconnect do the same.
//!   A lifted hold starts a fresh pipeline (new clock, empty ring) from the message queue, through
//!   the normal supervision path and without back-off.
//! - Every transition is logged once at info level (`away: ...`).

use std::time::Instant;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_SWITCHDESKTOP, OpenInputDesktop,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, WTS_CONSOLE_CONNECT,
    WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK,
    WTS_SESSION_UNLOCK,
};

use crate::app::App;
use crate::away::{Away, AwayEvent};

/// The probe runs every this many 250 ms ticks (2 s).
pub const PROBE_EVERY: u32 = 8;

/// The away state and whether session notifications are registered.
pub struct AwayWatch {
    /// The state machine.
    pub(crate) state: Away,
    registered: bool,
}

impl AwayWatch {
    /// Registers `hwnd` for session notifications of this session. A failure is logged; the probe
    /// still covers the lock screen (after 10 s).
    pub fn new(hwnd: HWND) -> AwayWatch {
        // SAFETY: `hwnd` is our live window.
        let registered = match unsafe {
            WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)
        } {
            Ok(()) => {
                log::info!("session notifications registered");
                true
            }
            Err(e) => {
                log::warn!(
                    "WTSRegisterSessionNotification failed ({e}); the lock screen is noticed by \
                     the input-desktop probe only"
                );
                false
            }
        };
        AwayWatch {
            state: Away::new(),
            registered,
        }
    }

    /// Unregisters (before the window is destroyed).
    pub fn unregister(&mut self, hwnd: HWND) {
        if std::mem::take(&mut self.registered) {
            // SAFETY: `hwnd` is our window, registered in `new`.
            if let Err(e) = unsafe { WTSUnRegisterSessionNotification(hwnd) } {
                log::warn!("WTSUnRegisterSessionNotification failed: {e}");
            }
        }
    }
}

/// The away event of a `WM_WTSSESSION_CHANGE` (its `wParam`); None for the ones that do not
/// matter (logon, logoff, remote control, ...).
pub fn session_event(wparam: usize) -> Option<AwayEvent> {
    match u32::try_from(wparam).ok()? {
        WTS_SESSION_LOCK => Some(AwayEvent::Lock),
        WTS_SESSION_UNLOCK => Some(AwayEvent::Unlock),
        WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => Some(AwayEvent::Disconnect),
        WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => Some(AwayEvent::Connect),
        _ => None,
    }
}

/// The away event of a `WM_POWERBROADCAST` (its `wParam`); None for the others (power status,
/// settings changes).
pub fn power_event(wparam: usize) -> Option<AwayEvent> {
    match u32::try_from(wparam).ok()? {
        PBT_APMSUSPEND => Some(AwayEvent::Suspend),
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some(AwayEvent::Resume),
        _ => None,
    }
}

/// True when this process can open the input desktop: false on the secure desktop (UAC, the
/// lock screen, Ctrl+Alt+Del). One `OpenInputDesktop` and one `CloseDesktop`.
pub fn input_desktop_reachable() -> bool {
    // SAFETY: plain call; the handle is closed below.
    match unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_SWITCHDESKTOP) } {
        Ok(h) => {
            // SAFETY: `h` was opened above and is closed once.
            let _ = unsafe { CloseDesktop(h) };
            true
        }
        Err(_) => false,
    }
}

impl App {
    /// `WM_WTSSESSION_CHANGE`.
    pub fn on_session_change(&mut self, wparam: usize) {
        let Some(ev) = session_event(wparam) else {
            return;
        };
        self.away_event(ev);
        // Back from the lock screen: look at the input desktop now rather than at the next
        // regular probe, so a failure seen while locked does not keep the pipeline held.
        if matches!(ev, AwayEvent::Unlock | AwayEvent::Connect) && self.away.state.probe_failing() {
            self.away_event(AwayEvent::Probe(input_desktop_reachable()));
        }
    }

    /// `WM_POWERBROADCAST`. A suspend stops the pipeline before this returns.
    pub fn on_power(&mut self, wparam: usize) {
        if let Some(ev) = power_event(wparam) {
            self.away_event(ev);
        }
    }

    /// The away part of the 250 ms tick (before supervision): the probe every eighth tick and
    /// the time-driven changes. The hold follows in `supervise` through `desired_hold`.
    pub(crate) fn away_tick(&mut self, tick: u32) {
        let now = Instant::now();
        if tick.is_multiple_of(PROBE_EVERY)
            && let Some(line) = self
                .away
                .state
                .feed(AwayEvent::Probe(input_desktop_reachable()), now)
        {
            log::info!("away: {line}");
        }
        if let Some(line) = self.away.state.update(now) {
            log::info!("away: {line}");
        }
    }

    /// Feeds `ev` and applies the resulting hold at once.
    fn away_event(&mut self, ev: AwayEvent) {
        let now = Instant::now();
        if let Some(line) = self.away.state.feed(ev, now) {
            log::info!("away: {line}");
        }
        if self.sup.set_hold(self.desired_hold()) {
            self.shared.lock().state = self.sup.state();
            if self.sup.hold().is_none() {
                // Start from the queue, after this message.
                self.kick();
            }
        }
        self.check_status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_mapping() {
        assert_eq!(session_event(7), Some(AwayEvent::Lock));
        assert_eq!(session_event(8), Some(AwayEvent::Unlock));
        assert_eq!(session_event(1), Some(AwayEvent::Connect));
        assert_eq!(session_event(3), Some(AwayEvent::Connect));
        assert_eq!(session_event(2), Some(AwayEvent::Disconnect));
        assert_eq!(session_event(4), Some(AwayEvent::Disconnect));
        // Logon, logoff, remote control, create, terminate.
        for w in [5, 6, 9, 10, 11] {
            assert_eq!(session_event(w), None, "{w}");
        }
        assert_eq!(power_event(4), Some(AwayEvent::Suspend));
        assert_eq!(power_event(18), Some(AwayEvent::Resume));
        assert_eq!(power_event(7), Some(AwayEvent::Resume));
        // Power status change, power setting change.
        for w in [10, 0x8013] {
            assert_eq!(power_event(w), None, "{w}");
        }
        assert_eq!(power_event(usize::MAX), None);
    }
}
