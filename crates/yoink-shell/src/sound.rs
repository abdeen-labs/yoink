// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! The optional save sound (D-54): one of three short sounds, chosen in Settings. Each is a
//! complete WAV file (48 kHz, stereo, 16-bit, about a second) built into the program and played
//! asynchronously. The files are made by `scripts/save-sounds.mjs`.

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FLAGS, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

/// A save sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SaveSound {
    /// A light click, then two small bell notes (A5, E6) with a short trail.
    Glint,
    /// Two round, soft synth notes (G4, E5).
    Bloop,
    /// Three soft-mallet notes rolling up a major chord (G4, C5, E5).
    Marimba,
}

impl SaveSound {
    /// Every save sound.
    pub const ALL: [SaveSound; 3] = [SaveSound::Glint, SaveSound::Bloop, SaveSound::Marimba];

    /// The sound as a complete WAV file (RIFF, PCM, 48 kHz, stereo, 16-bit). It starts with 5 ms
    /// of silence, so an output that is waking up does not swallow the attack, and ends at zero.
    pub fn wav(self) -> &'static [u8] {
        match self {
            SaveSound::Glint => include_bytes!("../sounds/glint.wav"),
            SaveSound::Bloop => include_bytes!("../sounds/bloop.wav"),
            SaveSound::Marimba => include_bytes!("../sounds/marimba.wav"),
        }
    }
}

/// Plays `sound` asynchronously (`SND_MEMORY | SND_ASYNC | SND_NODEFAULT`); returns at once. A
/// sound that is still playing is cut off by the new one. A failure is logged, not reported.
pub fn play_save_sound(sound: SaveSound) {
    if !play(sound, SND_ASYNC) {
        log::warn!("PlaySoundW failed ({sound:?})");
    }
}

/// `PlaySoundW` on the built-in file of `sound`, with `how` (`SND_ASYNC`, or `SND_SYNC` to
/// return when the sound has ended). False when Windows refused it.
fn play(sound: SaveSound, how: SND_FLAGS) -> bool {
    let wav = sound.wav();
    // SAFETY: with SND_MEMORY the pointer is read as an in-memory WAV image, not a string; the
    // buffer is 'static, so it outlives the asynchronous playback.
    unsafe {
        PlaySoundW(
            PCWSTR(wav.as_ptr() as *const u16),
            None,
            SND_MEMORY | how | SND_NODEFAULT,
        )
    }
    .as_bool()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use windows::Win32::Media::Audio::SND_SYNC;

    use super::*;

    /// Length in seconds of the WAV data after the 44-byte header (48 kHz, stereo, 16-bit).
    fn seconds(sound: SaveSound) -> f64 {
        (sound.wav().len() - 44) as f64 / 192_000.0
    }

    /// Plays each sound once on the default output, one after the other (about 3 s in all):
    /// Windows accepts every file, and plays it for its whole length.
    #[test]
    #[ignore = "hardware"]
    fn hw_windows_plays_each_sound() {
        for sound in SaveSound::ALL {
            let seconds = seconds(sound);
            let start = Instant::now();
            let ok = play(sound, SND_SYNC);
            let took = start.elapsed().as_secs_f64();
            println!("{sound:?}: {seconds:.2} s long, PlaySoundW returned {ok} after {took:.2} s");
            assert!(ok, "{sound:?}: PlaySoundW refused the file");
            // A synchronous play returns when the sound has ended.
            assert!(
                took >= seconds * 0.9 && took <= seconds + 1.0,
                "{sound:?}: {seconds:.2} s long, played for {took:.2} s"
            );
        }
    }
}
