// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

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
    //! These tests only read the built-in files. Only the hardware test at the end plays them.

    use std::f64::consts::PI;
    use std::time::Instant;

    use windows::Win32::Media::Audio::SND_SYNC;

    use super::*;

    const RATE: u32 = 48_000;
    const FULL_SCALE: f64 = 32768.0;
    /// Frames of silence before each sound: 5 ms.
    const LEAD_FRAMES: usize = 240;

    // Note frequencies in Hz.
    const G4: f64 = 392.00;
    const C5: f64 = 523.25;
    const E5: f64 = 659.26;
    const A5: f64 = 880.00;
    const E6: f64 = 1318.51;

    fn u16le(b: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([b[at], b[at + 1]])
    }

    fn u32le(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    /// The left and right samples of the data chunk, as fractions of full scale.
    fn channels(sound: SaveSound) -> (Vec<f64>, Vec<f64>) {
        sound.wav()[44..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|f| {
                (
                    i16::from_le_bytes([f[0], f[1]]) as f64 / FULL_SCALE,
                    i16::from_le_bytes([f[2], f[3]]) as f64 / FULL_SCALE,
                )
            })
            .unzip()
    }

    /// Left and right averaged.
    fn mono(sound: SaveSound) -> Vec<f64> {
        let (l, r) = channels(sound);
        l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b)).collect()
    }

    /// The frame `ms` milliseconds after the sound begins (after the silence before it).
    fn frame(ms: u32) -> usize {
        LEAD_FRAMES + (RATE * ms / 1000) as usize
    }

    fn db(x: f64) -> f64 {
        20.0 * x.log10()
    }

    /// Level in dB of one frequency in a Hann-windowed block (Goertzel).
    fn level_db(s: &[f64], freq: f64) -> f64 {
        let n = s.len() as f64;
        let w = 2.0 * PI * freq / RATE as f64;
        let coeff = 2.0 * w.cos();
        let (mut s1, mut s2) = (0.0, 0.0);
        for (i, v) in s.iter().enumerate() {
            let hann = 0.5 * (1.0 - (2.0 * PI * i as f64 / (n - 1.0)).cos());
            let s0 = v * hann + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
        // Normalized so a full-scale sine reads about 0 dB (Hann coherent gain 0.5).
        db(power.sqrt() / (n * 0.25))
    }

    /// One biquad section, transposed direct form II, `a0` = 1.
    fn biquad(x: &[f64], b: [f64; 3], a: [f64; 2]) -> Vec<f64> {
        let (mut z1, mut z2) = (0.0, 0.0);
        x.iter()
            .map(|&v| {
                let o = b[0] * v + z1;
                z1 = b[1] * v - a[0] * o + z2;
                z2 = b[2] * v - a[1] * o;
                o
            })
            .collect()
    }

    /// The K-weighting of ITU-R BS.1770 at 48 kHz.
    fn k_weighted(x: &[f64]) -> Vec<f64> {
        let shelf = biquad(
            x,
            [1.53512485958697, -2.69169618940638, 1.19839281085285],
            [-1.69065929318241, 0.73248077421585],
        );
        biquad(
            &shelf,
            [1.0, -2.0, 1.0],
            [-1.99004745483398, 0.99007225036621],
        )
    }

    /// Loudness as `scripts/save-sounds.mjs` measures it: K-weighted power of both channels,
    /// smoothed with a 125 ms time constant, at its maximum, in LUFS-like units.
    fn loudness(sound: SaveSound) -> f64 {
        let (l, r) = channels(sound);
        let (kl, kr) = (k_weighted(&l), k_weighted(&r));
        let a = 1.0 - (-1.0 / (0.125 * RATE as f64)).exp();
        let (mut e, mut max) = (0.0f64, 0.0f64);
        for (x, y) in kl.iter().zip(&kr) {
            e += a * (x * x + y * y - e);
            max = max.max(e);
        }
        -0.691 + 10.0 * max.log10()
    }

    #[test]
    fn wav_headers_are_valid() {
        for sound in SaveSound::ALL {
            let w = sound.wav();
            assert_eq!(&w[0..4], b"RIFF", "{sound:?}");
            assert_eq!(u32le(w, 4) as usize, w.len() - 8, "{sound:?}");
            assert_eq!(&w[8..16], b"WAVEfmt ", "{sound:?}");
            assert_eq!(u32le(w, 16), 16, "{sound:?}");
            assert_eq!(u16le(w, 20), 1, "{sound:?}: PCM");
            assert_eq!(u16le(w, 22), 2, "{sound:?}: stereo");
            assert_eq!(u32le(w, 24), 48_000, "{sound:?}");
            assert_eq!(u32le(w, 28), 192_000, "{sound:?}: byte rate");
            assert_eq!(u16le(w, 32), 4, "{sound:?}: block align");
            assert_eq!(u16le(w, 34), 16, "{sound:?}: bits per sample");
            assert_eq!(&w[36..40], b"data", "{sound:?}");
            let len = u32le(w, 40) as usize;
            assert_eq!(w.len(), 44 + len, "{sound:?}");
            assert_eq!(len % 4, 0, "{sound:?}: whole frames");
        }
    }

    #[test]
    fn about_a_second_long() {
        for sound in SaveSound::ALL {
            let seconds = channels(sound).0.len() as f64 / RATE as f64;
            println!("{sound:?}: {seconds:.3} s");
            assert!((0.7..=1.25).contains(&seconds), "{sound:?}: {seconds:.3} s");
        }
    }

    #[test]
    fn starts_and_ends_in_silence() {
        for sound in SaveSound::ALL {
            let (l, r) = channels(sound);
            let lead = l[..LEAD_FRAMES].iter().chain(&r[..LEAD_FRAMES]);
            assert!(
                lead.clone().all(|v| *v == 0.0),
                "{sound:?}: 5 ms of silence"
            );
            assert_eq!(
                (*l.last().unwrap(), *r.last().unwrap()),
                (0.0, 0.0),
                "{sound:?}: last frame"
            );
            // The sound itself starts right after the silence.
            let first = l.iter().zip(&r).position(|(a, b)| *a != 0.0 || *b != 0.0);
            assert!(
                first.is_some_and(|f| f < LEAD_FRAMES + 48),
                "{sound:?}: first sound at frame {first:?}"
            );
        }
    }

    #[test]
    fn nothing_clips() {
        for sound in SaveSound::ALL {
            let (l, r) = channels(sound);
            let peak = l.iter().chain(&r).fold(0.0f64, |m, v| m.max(v.abs()));
            let dbfs = db(peak);
            println!("{sound:?}: peak {dbfs:.2} dBFS");
            assert!((-12.0..=-1.0).contains(&dbfs), "{sound:?}: peak {dbfs:.2}");
        }
    }

    #[test]
    fn all_equally_loud() {
        for sound in SaveSound::ALL {
            let loud = loudness(sound);
            println!("{sound:?}: loudness {loud:.2}");
            assert!((loud + 15.03).abs() <= 0.1, "{sound:?}: loudness {loud:.2}");
        }
    }

    /// Each file is the sound its name says: its notes, in their order.
    #[test]
    fn each_file_is_its_sound() {
        // Glint: a click, A5 from 85 ms, E6 from 185 ms.
        let s = mono(SaveSound::Glint);
        let (first, second) = (&s[frame(95)..frame(180)], &s[frame(200)..frame(400)]);
        let (a, e) = (level_db(first, A5), level_db(first, E6));
        println!("glint 95-180 ms: A5 {a:.1} dB, E6 {e:.1} dB");
        assert!(a >= -30.0 && a - e >= 20.0, "glint: A5 first");
        let (a, e) = (level_db(second, A5), level_db(second, E6));
        println!("glint 200-400 ms: A5 {a:.1} dB, E6 {e:.1} dB");
        assert!(e >= -30.0 && e - a >= 3.0, "glint: then E6");

        // Bloop: G4 at once, E5 from 135 ms, and no C5 between them.
        let s = mono(SaveSound::Bloop);
        let (first, second) = (&s[frame(20)..frame(125)], &s[frame(150)..frame(350)]);
        let (g, c, e) = (
            level_db(first, G4),
            level_db(first, C5),
            level_db(first, E5),
        );
        println!("bloop 20-125 ms: G4 {g:.1} dB, C5 {c:.1} dB, E5 {e:.1} dB");
        assert!(
            g >= -30.0 && g - e >= 20.0 && g - c >= 20.0,
            "bloop: G4 first"
        );
        let (g, e) = (level_db(second, G4), level_db(second, E5));
        println!("bloop 150-350 ms: G4 {g:.1} dB, E5 {e:.1} dB");
        assert!(e >= -30.0 && e - g >= 3.0, "bloop: then E5");

        // Marimba: G4 at once, C5 from 78 ms, E5 from 156 ms.
        let s = mono(SaveSound::Marimba);
        let (first, second, third) = (
            &s[frame(10)..frame(70)],
            &s[frame(85)..frame(150)],
            &s[frame(165)..frame(400)],
        );
        let (g, c) = (level_db(first, G4), level_db(first, C5));
        println!("marimba 10-70 ms: G4 {g:.1} dB, C5 {c:.1} dB");
        assert!(g >= -30.0 && g - c >= 15.0, "marimba: G4 first");
        let (c, e) = (level_db(second, C5), level_db(second, E5));
        println!("marimba 85-150 ms: C5 {c:.1} dB, E5 {e:.1} dB");
        assert!(c >= -30.0 && c - e >= 15.0, "marimba: then C5");
        let e = level_db(third, E5);
        println!("marimba 165-400 ms: E5 {e:.1} dB");
        assert!(e >= -30.0, "marimba: then E5");
    }

    #[test]
    fn three_different_sounds() {
        let [a, b, c] = SaveSound::ALL.map(SaveSound::wav);
        assert!(a != b && b != c && a != c);
    }

    /// Plays each sound once on the default output, one after the other (about 3 s in all):
    /// Windows accepts every file, and plays it for its whole length.
    #[test]
    #[ignore = "hardware"]
    fn hw_windows_plays_each_sound() {
        for sound in SaveSound::ALL {
            let seconds = channels(sound).0.len() as f64 / RATE as f64;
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
