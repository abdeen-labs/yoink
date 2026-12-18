// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! `WM_DISPLAYCHANGE` (architecture 11.4). The message arrives several times for one change, so
//! it is debounced on the 250 ms tick ([`Debounce`]): the first tick at least 1 s after the last
//! one acts. Then, in this order: the tray icon was already re-added when the message arrived;
//! the game tracker looks again (monitor handles may have changed); and, if a pipeline runs,
//! [`decide`] says whether it must restart. A restart loses the buffer, so [`decide`] restarts
//! only when the captured monitor is gone, when a named display now resolves to another monitor,
//! or when the output size follows the display (`video.resolution = native`) and the display's
//! size changed. A new size or HDR state otherwise needs nothing: `yoink-capture` adapts by
//! itself (the frame pool is recreated at the new content size and the picture letterboxed into
//! the fixed output; the HDR state is re-read once per second and the pool format and HDR pass
//! follow it). Without a pipeline, one waiting in back-off after a capture error is started at
//! once (the display it needed may be back).

use std::time::{Duration, Instant};

use yoink_proto::settings::Resolution;

use crate::app::App;
use crate::error::codes;
use crate::game_state::is_auto;

/// Quiet time after the last `WM_DISPLAYCHANGE` before it is acted on.
pub const DEBOUNCE: Duration = Duration::from_secs(1);

/// Debounces `WM_DISPLAYCHANGE` on the existing tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct Debounce {
    last: Option<Instant>,
}

impl Debounce {
    /// A message arrived at `now`.
    pub fn note(&mut self, now: Instant) {
        self.last = Some(now);
    }

    /// True once, on the first call at least [`DEBOUNCE`] after the last message.
    pub fn due(&mut self, now: Instant) -> bool {
        match self.last {
            Some(t) if now.saturating_duration_since(t) >= DEBOUNCE => {
                self.last = None;
                true
            }
            _ => false,
        }
    }
}

/// What the decision is made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayFacts {
    /// `capture.display` names a display (not `auto`).
    pub named: bool,
    /// The monitor the setting resolves to now (the primary display when the named one is
    /// missing, as at pipeline start). Not used in `auto` mode.
    pub resolved: isize,
    /// The monitor being captured.
    pub captured: isize,
    /// It still exists.
    pub captured_exists: bool,
    /// The output size follows the display (`video.resolution = native`).
    pub native: bool,
    /// The captured display's pixel size when the pipeline started on it (or when the last
    /// display change was handled); None when unknown (the capture was retargeted since).
    pub size_then: Option<(u32, u32)>,
    /// Its pixel size now (None when it cannot be read).
    pub size_now: Option<(u32, u32)>,
    /// Its HDR state then (None when unknown, as above).
    pub hdr_then: Option<bool>,
    /// Its HDR state now.
    pub hdr_now: bool,
}

/// Why a display change restarts the pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartWhy {
    /// The captured monitor is gone.
    CapturedGone,
    /// The named display resolves to another monitor (it is back, or the names moved).
    NamedDisplayMoved,
    /// The output size follows the display and the display's size changed.
    SizeFollows,
}

/// What a display change does to a running pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Nothing changed that matters.
    Nothing,
    /// The display's size or HDR state changed; the capture adapts and the buffer is kept.
    Adapts {
        /// The size changed.
        size: bool,
        /// The HDR state changed.
        hdr: bool,
    },
    /// Restart now (the buffer is lost).
    Restart(RestartWhy),
}

impl Decision {
    /// The log line (logged once per handled change).
    pub fn log_line(&self) -> String {
        match self {
            Decision::Nothing => "display change: nothing to do".into(),
            Decision::Adapts { size, hdr } => format!(
                "display change: {} of the captured display changed; the capture adapts, buffer \
                 kept",
                match (size, hdr) {
                    (true, true) => "size and HDR state",
                    (true, false) => "size",
                    _ => "HDR state",
                }
            ),
            Decision::Restart(RestartWhy::CapturedGone) => {
                "display change: captured monitor is gone, restarting".into()
            }
            Decision::Restart(RestartWhy::NamedDisplayMoved) => {
                "display change: the configured display is on another monitor now, restarting"
                    .into()
            }
            Decision::Restart(RestartWhy::SizeFollows) => {
                "display change: the display size changed and the output follows it, restarting"
                    .into()
            }
        }
    }
}

/// The decision for a running pipeline. Pure.
pub fn decide(f: &DisplayFacts) -> Decision {
    if !f.captured_exists {
        return Decision::Restart(RestartWhy::CapturedGone);
    }
    if f.named && f.resolved != 0 && f.resolved != f.captured {
        return Decision::Restart(RestartWhy::NamedDisplayMoved);
    }
    let size = matches!((f.size_then, f.size_now), (Some(a), Some(b)) if a != b);
    let hdr = f.hdr_then.is_some_and(|h| h != f.hdr_now);
    if size && f.native {
        return Decision::Restart(RestartWhy::SizeFollows);
    }
    if size || hdr {
        return Decision::Adapts { size, hdr };
    }
    Decision::Nothing
}

/// The captured display as seen when the last decision was made, so a second change compares
/// with the first one's result rather than with the pipeline start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    /// The pipeline it belongs to (its start time).
    pub pipeline: Instant,
    /// The monitor.
    pub monitor: isize,
    /// Its size.
    pub size: Option<(u32, u32)>,
    /// Its HDR state.
    pub hdr: bool,
}

/// Debounce plus the last seen state.
#[derive(Clone, Copy, Debug, Default)]
pub struct DisplayWatch {
    /// The debounce.
    pub debounce: Debounce,
    /// The captured display at the last handled change.
    pub seen: Option<Seen>,
}

impl App {
    /// `WM_DISPLAYCHANGE`: the tray icon at once, the rest once the messages stop.
    pub fn on_display_change(&mut self) {
        self.shell_display_change();
        self.display.debounce.note(Instant::now());
    }

    /// The display part of the 250 ms tick (before supervision).
    pub(crate) fn display_tick(&mut self) {
        if !self.display.debounce.due(Instant::now()) {
            return;
        }
        // Monitor handles may have changed: the game's monitor is read again.
        self.on_foreground();
        let Some(p) = self.sup.pipeline() else {
            let waiting = self.sup.hold().is_none()
                && self
                    .sup
                    .last_error()
                    .is_some_and(|e| e.code == codes::CAPTURE_FAILED);
            if waiting {
                log::info!(
                    "display change: the pipeline waits after a capture error; starting it now"
                );
                self.sup.restart_now();
                self.kick();
            } else {
                log::info!("display change: no pipeline running, nothing to do");
            }
            return;
        };
        let display = &self.settings.capture.display;
        let named = !is_auto(display);
        let captured = p.captured_monitor();
        let captured_exists = crate::config::monitor_exists(captured);
        let size_now = crate::config::monitor_size(captured);
        let hdr_now = captured_exists && yoink_capture::display_state(captured).hdr;
        let info = p.info();
        let (size_then, hdr_then) = match self.display.seen {
            Some(s) if s.pipeline == p.started() && s.monitor == captured => (s.size, Some(s.hdr)),
            _ if captured == info.monitor => (info.display_size, Some(info.source_hdr)),
            // Retargeted since the start and no change seen on this monitor yet: unknown.
            _ => (size_now, Some(hdr_now)),
        };
        let facts = DisplayFacts {
            named,
            resolved: if named {
                crate::config::find_monitor(display).unwrap_or_else(yoink_win::gpu::primary_monitor)
            } else {
                0
            },
            captured,
            captured_exists,
            native: self.settings.video.resolution == Resolution::Native,
            size_then,
            size_now,
            hdr_then,
            hdr_now,
        };
        let d = decide(&facts);
        log::info!("{}", d.log_line());
        log::debug!("display change facts: {facts:?}");
        self.display.seen = Some(Seen {
            pipeline: p.started(),
            monitor: captured,
            size: size_now,
            hdr: hdr_now,
        });
        if let Decision::Restart(_) = d {
            self.sup.restart_now();
            self.kick();
            self.check_status();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> DisplayFacts {
        DisplayFacts {
            named: false,
            resolved: 0,
            captured: 0x10,
            captured_exists: true,
            native: false,
            size_then: Some((3840, 2160)),
            size_now: Some((3840, 2160)),
            hdr_then: Some(false),
            hdr_now: false,
        }
    }

    #[test]
    fn auto_mode_nothing_changed() {
        assert_eq!(decide(&facts()), Decision::Nothing);
        assert_eq!(decide(&facts()).log_line(), "display change: nothing to do");
        // A named display that resolves to the captured monitor: nothing either.
        let f = DisplayFacts {
            named: true,
            resolved: 0x10,
            ..facts()
        };
        assert_eq!(decide(&f), Decision::Nothing);
    }

    #[test]
    fn captured_monitor_gone() {
        let f = DisplayFacts {
            captured_exists: false,
            size_now: None,
            ..facts()
        };
        assert_eq!(decide(&f), Decision::Restart(RestartWhy::CapturedGone));
        assert_eq!(
            decide(&f).log_line(),
            "display change: captured monitor is gone, restarting"
        );
        // Gone wins over everything else.
        let f = DisplayFacts {
            named: true,
            resolved: 0x20,
            native: true,
            ..f
        };
        assert_eq!(decide(&f), Decision::Restart(RestartWhy::CapturedGone));
    }

    #[test]
    fn named_display_back_or_moved() {
        // Missing at start (the primary 0x10 captured), back now as 0x20.
        let f = DisplayFacts {
            named: true,
            resolved: 0x20,
            ..facts()
        };
        assert_eq!(decide(&f), Decision::Restart(RestartWhy::NamedDisplayMoved));
        // In auto mode the resolved monitor does not matter (the game moves the capture).
        let f = DisplayFacts {
            named: false,
            resolved: 0x20,
            ..facts()
        };
        assert_eq!(decide(&f), Decision::Nothing);
    }

    #[test]
    fn size_change_with_native_output_restarts() {
        let f = DisplayFacts {
            native: true,
            size_now: Some((2560, 1440)),
            ..facts()
        };
        assert_eq!(decide(&f), Decision::Restart(RestartWhy::SizeFollows));
        // Native but the size did not change (HDR only): adapts.
        let f = DisplayFacts {
            native: true,
            hdr_now: true,
            ..facts()
        };
        assert_eq!(
            decide(&f),
            Decision::Adapts {
                size: false,
                hdr: true
            }
        );
    }

    #[test]
    fn size_or_hdr_change_with_fixed_output_adapts() {
        let size = DisplayFacts {
            size_now: Some((2560, 1440)),
            ..facts()
        };
        assert_eq!(
            decide(&size),
            Decision::Adapts {
                size: true,
                hdr: false
            }
        );
        let hdr = DisplayFacts {
            hdr_now: true,
            ..facts()
        };
        assert_eq!(
            decide(&hdr),
            Decision::Adapts {
                size: false,
                hdr: true
            }
        );
        let both = DisplayFacts {
            hdr_now: true,
            ..size
        };
        assert_eq!(
            decide(&both),
            Decision::Adapts {
                size: true,
                hdr: true
            }
        );
        assert!(decide(&both).log_line().contains("size and HDR state"));
        assert!(decide(&both).log_line().contains("buffer kept"));
    }

    #[test]
    fn unknown_then_never_restarts() {
        // Retargeted since the start: no baseline, nothing to compare.
        let f = DisplayFacts {
            native: true,
            size_then: None,
            hdr_then: None,
            size_now: Some((1280, 720)),
            hdr_now: true,
            ..facts()
        };
        assert_eq!(decide(&f), Decision::Nothing);
        // An unreadable size now is no size change.
        let f = DisplayFacts {
            native: true,
            size_now: None,
            ..facts()
        };
        assert_eq!(decide(&f), Decision::Nothing);
    }

    #[test]
    fn debounce_acts_once_after_a_quiet_second() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut d = Debounce::default();
        assert!(!d.due(ms(0)), "nothing arrived");
        // Three messages in a burst, ticks every 250 ms.
        d.note(ms(0));
        assert!(!d.due(ms(250)));
        d.note(ms(300));
        d.note(ms(400));
        for n in [500, 750, 1000, 1250] {
            assert!(!d.due(ms(n)), "{n}");
        }
        assert!(d.due(ms(1400)), "1 s after the last one");
        assert!(!d.due(ms(1650)), "only once");
        assert!(!d.due(ms(5000)));
        // A later change acts again.
        d.note(ms(6000));
        assert!(d.due(ms(7000)));
    }
}
