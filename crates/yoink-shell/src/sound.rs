// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The optional save sound: a short generated tone, kept in memory as a WAV file for the life of
//! the process and played asynchronously.

use std::f64::consts::PI;
use std::sync::OnceLock;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

const RATE: u32 = 48_000;
const DURATION_MS: u32 = 90;
const FRAMES: u32 = RATE * DURATION_MS / 1000;
const ATTACK_S: f64 = 0.005;
/// Exponential decay time constant after the attack.
const DECAY_TAU_S: f64 = 0.015;
const PEAK_DBFS: f64 = -14.0;

/// The save sound as a complete WAV file (RIFF, PCM, 48 kHz, mono, 16-bit, 90 ms): two sine
/// partials (880 Hz and 1320 Hz at half amplitude), a 5 ms raised-cosine attack and an
/// exponential decay, peak -14 dBFS. Generated once; the same buffer on every call.
pub fn save_sound_wav() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(build_wav)
}

fn build_wav() -> Vec<u8> {
    let raw: Vec<f64> = (0..FRAMES)
        .map(|n| {
            let t = n as f64 / RATE as f64;
            let env = if t < ATTACK_S {
                0.5 * (1.0 - (PI * t / ATTACK_S).cos())
            } else {
                (-(t - ATTACK_S) / DECAY_TAU_S).exp()
            };
            env * ((2.0 * PI * 880.0 * t).sin() + 0.5 * (2.0 * PI * 1320.0 * t).sin())
        })
        .collect();
    let max = raw.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let gain = 10f64.powf(PEAK_DBFS / 20.0) * 32767.0 / max;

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
    use super::*;

    fn u16le(b: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([b[at], b[at + 1]])
    }

    fn u32le(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    #[test]
    fn wav_is_valid_and_shaped() {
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
        assert_eq!(len, 48_000 * 90 / 1000 * 2);
        assert_eq!(w.len(), 44 + len);

        let s: Vec<i16> = w[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c))
            .collect();
        let peak = s.iter().map(|v| (*v as i32).abs()).max().unwrap() as f64;
        let dbfs = 20.0 * (peak / 32768.0).log10();
        assert!((dbfs + 14.0).abs() <= 0.5, "peak {dbfs:.2} dBFS");
        assert!(s[0].abs() <= 16, "first sample {}", s[0]);
        assert!(
            s.last().unwrap().abs() <= 64,
            "last sample {}",
            s.last().unwrap()
        );

        assert!(std::ptr::eq(save_sound_wav(), w), "same buffer every call");
    }
}
