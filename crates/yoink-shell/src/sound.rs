// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The optional save sound (D-52): a rising two-note chime, generated in code, kept in memory as a
//! WAV file for the life of the process and played asynchronously.

use std::f64::consts::PI;
use std::sync::OnceLock;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

const RATE: u32 = 48_000;
/// Total length: 450 ms, 21,600 frames.
const DURATION_MS: u32 = 450;
const FRAMES: u32 = RATE * DURATION_MS / 1000;
/// The last 30 ms are faded to exactly zero with a raised cosine.
const FADE_FRAMES: u32 = RATE * 30 / 1000;
/// Peak of the whole sound: -6 dBFS (0.5012 of full scale).
const PEAK_DBFS: f64 = -6.0;
/// Raised-cosine attack of each note, from zero.
const ATTACK_S: f64 = 0.006;
/// Amplitudes of the second and third harmonics, relative to the fundamental.
const HARMONIC_2: f64 = 0.35;
const HARMONIC_3: f64 = 0.12;

/// One note of the chime.
struct Note {
    /// Fundamental in Hz.
    freq: f64,
    /// Start in seconds from the beginning of the sound.
    start_s: f64,
    /// Exponential decay time constant after the attack, in seconds.
    decay_tau_s: f64,
}

/// E5 at 0 ms, then B5 (a fifth above) at 90 ms, at equal amplitude; E5 keeps decaying under B5.
const NOTES: [Note; 2] = [
    Note {
        freq: 659.26,
        start_s: 0.0,
        decay_tau_s: 0.080,
    },
    Note {
        freq: 987.77,
        start_s: 0.090,
        decay_tau_s: 0.120,
    },
];

impl Note {
    /// The note's value at `t` seconds from the beginning of the sound (unscaled).
    fn at(&self, t: f64) -> f64 {
        let t = t - self.start_s;
        if t < 0.0 {
            return 0.0;
        }
        let env = if t < ATTACK_S {
            0.5 * (1.0 - (PI * t / ATTACK_S).cos())
        } else {
            (-(t - ATTACK_S) / self.decay_tau_s).exp()
        };
        let w = 2.0 * PI * self.freq * t;
        env * (w.sin() + HARMONIC_2 * (2.0 * w).sin() + HARMONIC_3 * (3.0 * w).sin())
    }
}

/// The save sound as a complete WAV file (RIFF, PCM, 48 kHz, mono, 16-bit, 450 ms): a rising
/// two-note chime (E5 then B5, see [`NOTES`]), peak -6 dBFS. Generated once, on first use; the
/// same buffer on every call.
pub fn save_sound_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(build_wav)
}

fn build_wav() -> Vec<u8> {
    let fade_from = FRAMES - FADE_FRAMES;
    let raw: Vec<f64> = (0..FRAMES)
        .map(|n| {
            let t = n as f64 / RATE as f64;
            let v: f64 = NOTES.iter().map(|note| note.at(t)).sum();
            if n < fade_from {
                v
            } else {
                // 1 at the first faded frame, exactly 0 at the last.
                let p = (n - fade_from) as f64 / (FADE_FRAMES - 1) as f64;
                v * 0.5 * (1.0 + (PI * p).cos())
            }
        })
        .collect();
    let max = raw.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let gain = 10f64.powf(PEAK_DBFS / 20.0) * 32768.0 / max;

    let data_len = FRAMES * 2;
    let mut w = Vec::with_capacity(44 + data_len as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVE");
    w.extend_from_slice(b"fmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes()); // byte rate
    w.extend_from_slice(&2u16.to_le_bytes()); // block align
    w.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for v in raw {
        w.extend_from_slice(&((v * gain).round() as i16).to_le_bytes());
    }
    w
}

/// Plays the save sound asynchronously (`SND_MEMORY | SND_ASYNC | SND_NODEFAULT`); returns at
/// once. A failure is logged, not reported.
pub fn play_save_sound() {
    let wav = save_sound_wav();
    // SAFETY: with SND_MEMORY the pointer is read as an in-memory WAV image, not a string; the
    // buffer is 'static, so it outlives the asynchronous playback.
    let ok = unsafe {
        PlaySoundW(
            PCWSTR(wav.as_ptr() as *const u16),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if !ok.as_bool() {
        log::warn!("PlaySoundW failed");
    }
}

#[cfg(test)]
mod tests {
    //! These tests only read the generated buffer; none of them plays it.

    use super::*;

    const FULL_SCALE: f64 = 32768.0;

    fn u16le(b: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([b[at], b[at + 1]])
    }

    fn u32le(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    /// The samples of the data chunk, as fractions of full scale.
    fn samples() -> Vec<f64> {
        save_sound_wav()[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c) as f64 / FULL_SCALE)
            .collect()
    }

    fn frame(ms: u32) -> usize {
        (RATE * ms / 1000) as usize
    }

    fn db(x: f64) -> f64 {
        20.0 * x.log10()
    }

    fn rms_dbfs(s: &[f64]) -> f64 {
        db((s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt())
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
        // Normalised so a full-scale sine reads about 0 dB (Hann coherent gain 0.5).
        db(power.sqrt() / (n * 0.25))
    }

    #[test]
    fn wav_header_is_valid() {
        let w = save_sound_wav();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u32le(w, 4) as usize, w.len() - 8);
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(u32le(w, 16), 16);
        assert_eq!(u16le(w, 20), 1, "PCM");
        assert_eq!(u16le(w, 22), 1, "mono");
        assert_eq!(u32le(w, 24), 48_000);
        assert_eq!(u32le(w, 28), 96_000);
        assert_eq!(u16le(w, 32), 2);
        assert_eq!(u16le(w, 34), 16);
        assert_eq!(&w[36..40], b"data");
        let len = u32le(w, 40) as usize;
        assert_eq!(w.len(), 44 + len);
        assert_eq!(len / 2, 21_600, "450 ms at 48 kHz");
    }

    #[test]
    fn peak_is_minus_6_dbfs_and_nothing_clips() {
        let s = samples();
        let peak = s.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let dbfs = db(peak);
        println!("peak {dbfs:.3} dBFS");
        assert!((dbfs + 6.0).abs() <= 0.1, "peak {dbfs:.3} dBFS");
        assert!(peak < 32767.0 / FULL_SCALE, "clips");
    }

    #[test]
    fn starts_and_ends_at_zero() {
        let s = samples();
        let lsb = 1.0 / FULL_SCALE;
        assert!(s[0].abs() <= lsb, "first sample {}", s[0] * FULL_SCALE);
        let last = *s.last().unwrap();
        assert!(last.abs() <= lsb, "last sample {}", last * FULL_SCALE);
    }

    #[test]
    fn has_enough_energy_to_be_heard() {
        let s = samples();
        let whole = rms_dbfs(&s);
        let first = rms_dbfs(&s[..frame(300)]);
        let middle = rms_dbfs(&s[frame(100)..frame(300)]);
        println!("rms whole {whole:.2}, 0-300 ms {first:.2}, 100-300 ms {middle:.2} dBFS");
        assert!(first >= -20.0, "rms 0-300 ms {first:.2} dBFS");
        assert!(middle >= -22.0, "rms 100-300 ms {middle:.2} dBFS");
    }

    #[test]
    fn rises_from_e5_to_b5() {
        let s = samples();
        let (e5, b5) = (NOTES[0].freq, NOTES[1].freq);
        let early = &s[frame(20)..frame(80)];
        let late = &s[frame(150)..frame(300)];
        let (early_e, early_b) = (level_db(early, e5), level_db(early, b5));
        let (late_e, late_b) = (level_db(late, e5), level_db(late, b5));
        println!("20-80 ms: E5 {early_e:.2} dB, B5 {early_b:.2} dB");
        println!("150-300 ms: E5 {late_e:.2} dB, B5 {late_b:.2} dB");
        assert!(early_e - early_b >= 20.0, "20-80 ms E5 over B5");
        assert!(late_b - late_e >= 6.0, "150-300 ms B5 over E5");
    }

    #[test]
    fn built_once() {
        assert!(std::ptr::eq(save_sound_wav(), save_sound_wav()));
    }
}
