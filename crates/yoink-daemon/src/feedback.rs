// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Feedback around a save (architecture 11.3, ui-spec 10): the toast, the save sound and the
//! busy beep. What to do is decided by a pure function ([`decide`]); doing it goes through
//! [`FeedbackOutput`], whose real implementation ([`ShellFeedback`]) owns the toast window.

use yoink_proto::ipc::ErrorCode;
use yoink_proto::settings::SaveSoundKind;
use yoink_shell::{SaveSound, Toast, ToastContent, ToastOutcome};

use crate::saver::SaveError;

/// Where a save request came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The save hotkey (registered or hooked).
    Hotkey,
    /// "Save replay" in the tray menu.
    Menu,
    /// `clip.save` over IPC.
    Ipc,
}

impl Origin {
    /// The reason passed to the saver (logged).
    pub fn reason(self) -> &'static str {
        match self {
            Origin::Hotkey => "hotkey",
            Origin::Menu => "tray menu",
            Origin::Ipc => "ipc",
        }
    }
}

/// Something that happened to a save.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveEvent {
    /// A save finished (any origin).
    Saved {
        /// The game name, or "Desktop".
        name: String,
        /// Clip length, seconds.
        duration_s: f64,
    },
    /// A save failed (any origin); `reason` is one short sentence.
    Failed {
        /// Why.
        reason: String,
    },
    /// A save was asked for while the recorder does not buffer.
    NotBuffering {
        /// Who asked.
        origin: Origin,
        /// Why, one short sentence.
        reason: String,
    },
    /// A save was asked for while another one runs.
    Busy,
}

/// What to do about a [`SaveEvent`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feedback {
    /// Show this toast.
    pub toast: Option<ToastContent>,
    /// Play this save sound.
    pub sound: Option<SaveSoundKind>,
    /// One `MessageBeep(MB_OK)`.
    pub beep: bool,
}

/// The feedback for `ev` with the live settings: `save_toast`, and the chosen save sound
/// (`None` while the save sound is off). Pure.
pub fn decide(ev: &SaveEvent, save_toast: bool, save_sound: Option<SaveSoundKind>) -> Feedback {
    match ev {
        SaveEvent::Saved { name, duration_s } => Feedback {
            toast: save_toast.then(|| ToastContent::saved(name, *duration_s)),
            sound: save_sound,
            beep: false,
        },
        SaveEvent::Failed { reason } => Feedback {
            toast: save_toast.then(|| ToastContent::failed(reason)),
            ..Feedback::default()
        },
        // An IPC client already gets its error answer.
        SaveEvent::NotBuffering {
            origin: Origin::Ipc,
            ..
        } => Feedback::default(),
        SaveEvent::NotBuffering { reason, .. } => Feedback {
            toast: save_toast.then(|| ToastContent::failed(reason)),
            ..Feedback::default()
        },
        SaveEvent::Busy => Feedback {
            beep: save_sound.is_some(),
            ..Feedback::default()
        },
    }
}

/// One short sentence for a failed save.
pub fn failure_reason(e: &SaveError) -> String {
    match e.code {
        ErrorCode::BufferEmpty => "The replay buffer is still empty".to_owned(),
        ErrorCode::SaveFailed => "The clip file could not be written".to_owned(),
        _ => "Something went wrong while saving".to_owned(),
    }
}

/// The side effects, so the decision can be tested without a window or a speaker.
pub trait FeedbackOutput {
    /// Shows the toast on `monitor` (0 = primary); `None` when there is no toast window.
    fn toast(&mut self, monitor: isize, content: &ToastContent) -> Option<ToastOutcome>;
    /// Plays a save sound.
    fn save_sound(&mut self, kind: SaveSoundKind);
    /// `MessageBeep(MB_OK)`.
    fn beep(&mut self);
}

/// Carries out `f` on `out`; the toast is shown on `monitor`. Logs every toast outcome.
pub fn deliver(f: &Feedback, monitor: isize, out: &mut impl FeedbackOutput) {
    if let Some(t) = &f.toast {
        match out.toast(monitor, t) {
            Some(ToastOutcome::Shown) => log::info!("toast: Shown"),
            Some(ToastOutcome::SkippedFullscreen) => {
                log::info!("toast: SkippedFullscreen (an exclusive-fullscreen game is running)")
            }
            Some(ToastOutcome::SkippedNotExcluded) => {
                log::warn!("toast: SkippedNotExcluded (it could not be excluded from capture)")
            }
            Some(ToastOutcome::Failed) => log::warn!("toast: Failed"),
            None => log::warn!("toast: not shown (no toast window)"),
        }
    }
    if let Some(kind) = f.sound {
        out.save_sound(kind);
    }
    if f.beep {
        out.beep();
    }
}

/// Plays the save sound `kind` once, asynchronously: after a save, and when the window asks to
/// hear one (`sound.preview`).
pub fn play(kind: SaveSoundKind) {
    yoink_shell::play_save_sound(match kind {
        SaveSoundKind::Glint => SaveSound::Glint,
        SaveSoundKind::Bloop => SaveSound::Bloop,
        SaveSoundKind::Marimba => SaveSound::Marimba,
    });
}

/// The real outputs: the toast window (created once, hidden until shown), `PlaySoundW` and
/// `MessageBeep`. Main thread only.
pub struct ShellFeedback {
    toast: Option<Toast>,
}

impl ShellFeedback {
    /// Creates the hidden toast window on the calling thread. A failure is logged; saves then
    /// go without a toast.
    pub fn new() -> Self {
        let toast = match Toast::new() {
            Ok(t) => Some(t),
            Err(e) => {
                log::warn!("toast window not created ({e}); saves will show no toast");
                None
            }
        };
        Self { toast }
    }
}

impl FeedbackOutput for ShellFeedback {
    fn toast(&mut self, monitor: isize, content: &ToastContent) -> Option<ToastOutcome> {
        self.toast.as_mut().map(|t| t.show(monitor, content))
    }

    fn save_sound(&mut self, kind: SaveSoundKind) {
        play(kind);
    }

    fn beep(&mut self) {
        use windows::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows::Win32::UI::WindowsAndMessaging::MB_OK;
        // SAFETY: plain call; asynchronous.
        if let Err(e) = unsafe { MessageBeep(MB_OK) } {
            log::warn!("MessageBeep failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> SaveEvent {
        SaveEvent::Saved {
            name: "Desktop".into(),
            duration_s: 30.2,
        }
    }

    const BLOOP: Option<SaveSoundKind> = Some(SaveSoundKind::Bloop);

    #[test]
    fn success() {
        let f = decide(&saved(), true, None);
        assert_eq!(f.toast, Some(ToastContent::saved("Desktop", 30.2)));
        assert_eq!(f.toast.as_ref().unwrap().line2, "Desktop · 0:30");
        assert!(f.sound.is_none() && !f.beep);
        let f = decide(&saved(), false, BLOOP);
        assert_eq!((f.toast, f.sound, f.beep), (None, BLOOP, false));
        let f = decide(&saved(), true, Some(SaveSoundKind::Marimba));
        assert!(f.toast.is_some());
        assert_eq!(f.sound, Some(SaveSoundKind::Marimba), "the chosen sound");
        assert_eq!(decide(&saved(), false, None), Feedback::default());
    }

    #[test]
    fn failure() {
        let ev = SaveEvent::Failed {
            reason: "The clip file could not be written".into(),
        };
        for sound in [None, BLOOP] {
            let f = decide(&ev, true, sound);
            let t = f.toast.unwrap();
            assert!(!t.ok);
            assert_eq!(t.line2, "The clip file could not be written");
            assert!(f.sound.is_none() && !f.beep, "no sound for a failure");
            assert_eq!(decide(&ev, false, sound), Feedback::default());
        }
        let e = SaveError {
            code: ErrorCode::BufferEmpty,
            message: "x".into(),
        };
        assert_eq!(failure_reason(&e), "The replay buffer is still empty");
        let e = SaveError {
            code: ErrorCode::SaveFailed,
            message: "C:\\x: disk full".into(),
        };
        assert_eq!(failure_reason(&e), "The clip file could not be written");
    }

    #[test]
    fn not_buffering_by_origin() {
        for origin in [Origin::Hotkey, Origin::Menu] {
            let ev = SaveEvent::NotBuffering {
                origin,
                reason: "The recorder is paused".into(),
            };
            let f = decide(&ev, true, BLOOP);
            assert_eq!(
                f.toast,
                Some(ToastContent::failed("The recorder is paused"))
            );
            assert!(f.sound.is_none() && !f.beep);
            assert_eq!(decide(&ev, false, BLOOP), Feedback::default());
        }
        let ev = SaveEvent::NotBuffering {
            origin: Origin::Ipc,
            reason: "The recorder is paused".into(),
        };
        assert_eq!(decide(&ev, true, BLOOP), Feedback::default());
    }

    #[test]
    fn busy() {
        assert_eq!(decide(&SaveEvent::Busy, true, None), Feedback::default());
        let f = decide(&SaveEvent::Busy, true, BLOOP);
        assert_eq!((f.toast, f.sound, f.beep), (None, None, true));
    }

    #[derive(Default)]
    struct Fake {
        toasts: Vec<(isize, ToastContent)>,
        sounds: Vec<SaveSoundKind>,
        beeps: u32,
    }

    impl FeedbackOutput for Fake {
        fn toast(&mut self, monitor: isize, content: &ToastContent) -> Option<ToastOutcome> {
            self.toasts.push((monitor, content.clone()));
            Some(ToastOutcome::SkippedFullscreen)
        }
        fn save_sound(&mut self, kind: SaveSoundKind) {
            self.sounds.push(kind);
        }
        fn beep(&mut self) {
            self.beeps += 1;
        }
    }

    #[test]
    fn the_flags_decide_the_calls() {
        let glint = Some(SaveSoundKind::Glint);
        for (toast, sound) in [(false, None), (true, None), (false, glint), (true, BLOOP)] {
            let mut out = Fake::default();
            deliver(&decide(&saved(), toast, sound), 0x1234, &mut out);
            assert_eq!(out.toasts.len(), toast as usize);
            if toast {
                assert_eq!(out.toasts[0].0, 0x1234);
            }
            // The chosen sound, once.
            assert_eq!(out.sounds, Vec::from_iter(sound));
            assert_eq!(out.beeps, 0);

            let mut out = Fake::default();
            deliver(&decide(&SaveEvent::Busy, toast, sound), 0, &mut out);
            assert_eq!(
                (out.toasts.len(), out.sounds.len(), out.beeps),
                (0, 0, sound.is_some() as u32)
            );
        }
        assert_eq!(Origin::Menu.reason(), "tray menu");
    }
}
