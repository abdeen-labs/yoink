// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! What the tray shows (ui-spec 9), derived from the recorder status by pure functions: the icon
//! state and tooltip, the menu model, and the one-sentence reason a save cannot start.

use yoink_proto::status::{PausedReason, RecorderState, RecorderStatus, warning};
use yoink_shell::{MenuModel, TrayState, tooltip_text};

/// Longest error message on the menu's status line, in characters (with the ellipsis).
const STATUS_LINE_MAX: usize = 60;

/// The name clips and toasts use when no game is detected.
pub const DESKTOP: &str = "Desktop";

/// `1080p60`, from the running video; empty when there is none.
fn video_label(s: &RecorderStatus) -> String {
    s.video
        .as_ref()
        .map(|v| format!("{}p{}", v.height, v.fps))
        .unwrap_or_default()
}

/// The attached error message (state `error`, or `starting` again after a failure).
fn error_message(s: &RecorderStatus) -> Option<&str> {
    match s.state {
        RecorderState::Error | RecorderState::Starting => s
            .error
            .as_ref()
            .map(|e| e.message.as_str())
            .filter(|m| !m.is_empty()),
        _ => None,
    }
}

/// The sentence for a pause that is not the user's (lock or sleep), for the menu's status line
/// and a refused save. The tooltip keeps `Yoink: paused` for every reason (ui-spec 9).
fn paused_away(s: &RecorderStatus) -> Option<&'static str> {
    match s.paused_reason? {
        PausedReason::Locked => Some("Paused while the PC is locked"),
        PausedReason::Sleep => Some("Paused while the PC sleeps"),
        PausedReason::User => None,
    }
}

/// The game being recorded, or "Desktop".
pub fn game_or_desktop(s: &RecorderStatus) -> &str {
    s.game
        .as_ref()
        .map(|g| g.name.as_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(DESKTOP)
}

/// The tray icon state and the full tooltip for `s`. Pure.
pub fn tray_view(s: &RecorderStatus) -> (TrayState, String) {
    let (state, line1) = if let Some(msg) = error_message(s) {
        (TrayState::Error, msg.to_owned())
    } else {
        match s.state {
            RecorderState::Buffering if s.warnings.iter().any(|w| w == warning::PICTURE_HIDDEN) => {
                (
                    TrayState::Active,
                    "sound only, the game has the screen to itself".to_owned(),
                )
            }
            RecorderState::Buffering => {
                let v = video_label(s);
                let mut l = format!("recording {} s", s.buffer.seconds);
                if !v.is_empty() {
                    l.push_str(" · ");
                    l.push_str(&v);
                }
                (TrayState::Active, l)
            }
            RecorderState::Paused => (TrayState::Paused, "paused".to_owned()),
            RecorderState::Waiting => (TrayState::Paused, "waiting for a game".to_owned()),
            RecorderState::Starting => (TrayState::Paused, "starting".to_owned()),
            // An error state without a message (never sent, but the type allows it).
            RecorderState::Error => (TrayState::Error, "error".to_owned()),
        }
    };
    let mut warnings = Vec::new();
    if s.warnings.iter().any(|w| w == warning::HOTKEY_UNREGISTERED) {
        warnings.push(format!("{} is in use by another program", s.hotkey.combo));
    }
    if s.warnings.iter().any(|w| w == warning::GAME_ELEVATED) {
        warnings.push("The game runs as administrator: the hotkey may not work".to_owned());
    }
    let w = warnings.join("\n");
    (state, tooltip_text(&line1, Some(&w)))
}

/// `s` cut to `max` characters, ending with `…` when cut.
fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The tray menu for `s`; `user_paused` is the user's own pause (the "Recording" check mark).
/// Pure.
pub fn menu_model(s: &RecorderStatus, user_paused: bool) -> MenuModel {
    let status_line = if let Some(msg) = error_message(s) {
        ellipsize(msg, STATUS_LINE_MAX)
    } else {
        match s.state {
            RecorderState::Buffering => {
                let mut parts = vec![game_or_desktop(s).to_owned()];
                let v = video_label(s);
                if !v.is_empty() {
                    parts.push(v);
                }
                parts.push(format!("{} s", s.buffer.seconds));
                parts.join(" · ")
            }
            RecorderState::Paused => paused_away(s).unwrap_or("Paused").to_owned(),
            RecorderState::Waiting => "Waiting for a game".to_owned(),
            RecorderState::Starting => "Starting…".to_owned(),
            RecorderState::Error => "Error".to_owned(),
        }
    };
    MenuModel {
        hotkey_label: s.hotkey.combo.clone(),
        can_save: s.state == RecorderState::Buffering,
        buffering: !user_paused,
        status_line,
    }
}

/// Why a save asked for from the hotkey or the menu cannot start, as one short sentence for the
/// failure toast. Pure.
pub fn not_buffering_reason(s: &RecorderStatus) -> String {
    if let Some(msg) = error_message(s) {
        return msg.to_owned();
    }
    match s.state {
        RecorderState::Paused => paused_away(s)
            .unwrap_or("The recorder is paused")
            .to_owned(),
        RecorderState::Waiting => "Waiting for a game".to_owned(),
        RecorderState::Error => "The recorder has stopped after an error".to_owned(),
        // Starting, or buffering a moment before the saver could take the request.
        RecorderState::Starting | RecorderState::Buffering => "The recorder is starting".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_proto::ipc::{ErrorCode, IpcError};
    use yoink_proto::status::{GameInfo, VideoStatus};

    fn buffering() -> RecorderStatus {
        let mut s = RecorderStatus {
            state: RecorderState::Buffering,
            video: Some(VideoStatus {
                width: 1920,
                height: 1080,
                fps: 60,
                ..Default::default()
            }),
            ..Default::default()
        };
        s.buffer.seconds = 30;
        s.hotkey.combo = "Alt+S".into();
        s
    }

    fn with_state(state: RecorderState) -> RecorderStatus {
        RecorderStatus {
            state,
            video: None,
            ..buffering()
        }
    }

    fn err(msg: &str) -> Option<IpcError> {
        Some(IpcError::new(ErrorCode::NoEncoder, msg))
    }

    #[test]
    fn tray_every_state() {
        assert_eq!(
            tray_view(&buffering()),
            (TrayState::Active, "Yoink: recording 30 s · 1080p60".into())
        );
        let mut p = with_state(RecorderState::Paused);
        p.paused_reason = Some(PausedReason::Locked);
        assert_eq!(tray_view(&p), (TrayState::Paused, "Yoink: paused".into()));
        assert_eq!(
            tray_view(&with_state(RecorderState::Waiting)),
            (TrayState::Paused, "Yoink: waiting for a game".into())
        );
        assert_eq!(
            tray_view(&with_state(RecorderState::Starting)),
            (TrayState::Paused, "Yoink: starting".into())
        );
        let mut e = with_state(RecorderState::Error);
        e.error = err("No hardware encoder found");
        assert_eq!(
            tray_view(&e),
            (TrayState::Error, "Yoink: No hardware encoder found".into())
        );
        // Starting again after a failure, with the error attached.
        let mut r = with_state(RecorderState::Starting);
        r.error = err("capture stopped");
        assert_eq!(
            tray_view(&r),
            (TrayState::Error, "Yoink: capture stopped".into())
        );
        // An error left on a buffering status does not count.
        let mut b = buffering();
        b.error = err("old");
        assert_eq!(tray_view(&b).0, TrayState::Active);
    }

    #[test]
    fn tray_warnings_and_long_error() {
        let mut s = buffering();
        s.warnings = vec![warning::HOTKEY_UNREGISTERED.into()];
        assert_eq!(
            tray_view(&s).1,
            "Yoink: recording 30 s · 1080p60\nAlt+S is in use by another program"
        );
        s.warnings = vec![warning::GAME_ELEVATED.into()];
        assert_eq!(
            tray_view(&s).1,
            "Yoink: recording 30 s · 1080p60\nThe game runs as administrator: the hotkey may not \
             work"
        );
        s.warnings.push(warning::HOTKEY_UNREGISTERED.into());
        let t = tray_view(&s).1;
        assert_eq!(t.lines().count(), 3);
        assert!(t.lines().nth(1).unwrap().starts_with("Alt+S is in use"));

        let mut e = with_state(RecorderState::Error);
        let long = "x".repeat(300);
        e.error = err(&long);
        e.warnings = vec![warning::HOTKEY_UNREGISTERED.into()];
        let (st, t) = tray_view(&e);
        assert_eq!(st, TrayState::Error);
        assert!(t.encode_utf16().count() <= 127 && t.ends_with('…'), "{t}");
        assert!(t.starts_with("Yoink: xxx"));
    }

    #[test]
    fn tray_picture_hidden() {
        // The icon stays as it is; the tooltip says it while it lasts.
        let mut s = buffering();
        s.warnings = vec![warning::PICTURE_HIDDEN.into()];
        assert_eq!(
            tray_view(&s),
            (
                TrayState::Active,
                "Yoink: sound only, the game has the screen to itself".into()
            )
        );
        s.warnings.push(warning::HOTKEY_UNREGISTERED.into());
        assert_eq!(
            tray_view(&s).1,
            "Yoink: sound only, the game has the screen to itself\nAlt+S is in use by another \
             program"
        );
        // The menu has no new entry and the same status line.
        assert_eq!(
            menu_model(&s, false).status_line,
            menu_model(&buffering(), false).status_line
        );
    }

    #[test]
    fn menu_models() {
        let m = menu_model(&buffering(), false);
        assert_eq!(
            m,
            MenuModel {
                hotkey_label: "Alt+S".into(),
                can_save: true,
                buffering: true,
                status_line: "Desktop · 1080p60 · 30 s".into(),
            }
        );
        let mut g = buffering();
        g.game = Some(GameInfo {
            name: "Counter-Strike 2".into(),
            exe: "cs2.exe".into(),
            pid: 1,
        });
        assert_eq!(
            menu_model(&g, false).status_line,
            "Counter-Strike 2 · 1080p60 · 30 s"
        );

        let p = menu_model(&with_state(RecorderState::Paused), true);
        assert_eq!(
            (p.can_save, p.buffering, p.status_line.as_str()),
            (false, false, "Paused")
        );
        // Paused by the lock screen, not by the user: the check mark stays.
        assert!(menu_model(&with_state(RecorderState::Paused), false).buffering);
        assert_eq!(
            menu_model(&with_state(RecorderState::Waiting), false).status_line,
            "Waiting for a game"
        );
        assert_eq!(
            menu_model(&with_state(RecorderState::Starting), false).status_line,
            "Starting…"
        );
        let mut e = with_state(RecorderState::Error);
        e.error = err(&"y".repeat(80));
        let line = menu_model(&e, false).status_line;
        assert_eq!(line.chars().count(), 60);
        assert!(line.ends_with('…'));
        e.error = err("short");
        assert_eq!(menu_model(&e, false).status_line, "short");
        assert!(!menu_model(&e, false).can_save);
    }

    #[test]
    fn not_buffering_reasons() {
        assert_eq!(
            not_buffering_reason(&with_state(RecorderState::Paused)),
            "The recorder is paused"
        );
        assert_eq!(
            not_buffering_reason(&with_state(RecorderState::Waiting)),
            "Waiting for a game"
        );
        assert_eq!(
            not_buffering_reason(&with_state(RecorderState::Starting)),
            "The recorder is starting"
        );
        let mut e = with_state(RecorderState::Error);
        e.error = err("No hardware encoder found");
        assert_eq!(not_buffering_reason(&e), "No hardware encoder found");
        assert_eq!(game_or_desktop(&buffering()), "Desktop");
    }

    fn paused(reason: PausedReason) -> RecorderStatus {
        RecorderStatus {
            paused_reason: Some(reason),
            ..with_state(RecorderState::Paused)
        }
    }

    #[test]
    fn locked_and_sleep() {
        let user = paused(PausedReason::User);
        let locked = paused(PausedReason::Locked);
        let sleep = paused(PausedReason::Sleep);
        // The tooltip says "paused" for every reason (ui-spec 9); the icon is the paused ring.
        for s in [&user, &locked, &sleep] {
            assert_eq!(tray_view(s), (TrayState::Paused, "Yoink: paused".into()));
        }
        // The menu's status line and a refused save name lock and sleep.
        assert_eq!(menu_model(&user, true).status_line, "Paused");
        assert_eq!(
            menu_model(&locked, false).status_line,
            "Paused while the PC is locked"
        );
        assert_eq!(
            menu_model(&sleep, false).status_line,
            "Paused while the PC sleeps"
        );
        for s in [&user, &locked, &sleep] {
            let m = menu_model(s, false);
            assert!(!m.can_save);
            // Not the user's pause: the Buffering check mark stays.
            assert!(m.buffering);
        }
        assert_eq!(not_buffering_reason(&user), "The recorder is paused");
        assert_eq!(
            not_buffering_reason(&locked),
            "Paused while the PC is locked"
        );
        assert_eq!(not_buffering_reason(&sleep), "Paused while the PC sleeps");
        // A reason left on a status that is not paused is ignored.
        let mut b = buffering();
        b.paused_reason = Some(PausedReason::Locked);
        assert_eq!(not_buffering_reason(&b), "The recorder is starting");
    }

    #[test]
    fn starting_after_an_error() {
        // Waiting in back-off after a capture error: shown like the error everywhere.
        let mut r = with_state(RecorderState::Starting);
        r.error = err("capture failed: the capture item was closed");
        assert_eq!(
            tray_view(&r),
            (
                TrayState::Error,
                "Yoink: capture failed: the capture item was closed".into()
            )
        );
        assert_eq!(
            menu_model(&r, false).status_line,
            "capture failed: the capture item was closed"
        );
        assert!(!menu_model(&r, false).can_save);
        assert_eq!(
            not_buffering_reason(&r),
            "capture failed: the capture item was closed"
        );
    }
}
