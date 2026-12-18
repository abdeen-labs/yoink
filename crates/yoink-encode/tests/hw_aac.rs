// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests of the Media Foundation AAC encoder, including the measurement of
//! `AAC_ENCODER_DELAY`. Run on the dev machine with
//! `cargo test -p yoink-encode --release -- --ignored --nocapture --test-threads=1`.

mod common;

use common::*;
use yoink_encode::{AAC_ENCODER_DELAY, AacEncoder, aac_frame_pts};
use yoink_media::{HNS_PER_SEC, Hns, sample_pts};
use yoink_win::ComGuard;

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

const BITRATES: [u32; 4] = [96, 128, 160, 192];
const BLOCK: usize = 1024;
/// An arbitrary non-zero start time, to check that pts are relative to the first block.
const T_FIRST: Hns = 7 * HNS_PER_SEC + 1234;

/// Counts Rust heap allocations made by `encode` in steady state: the second half of `signal`
/// is fed with a callback that does not allocate.
fn steady_state_allocs(enc: &mut AacEncoder, signal: &[i16]) -> (u64, u64, u64) {
    let mut block = vec![0i16; BLOCK * 2];
    let blocks = signal.len().div_ceil(BLOCK);
    let (mut allocs, mut calls, mut frames) = (0u64, 0u64, 0u64);
    for b in 0..blocks {
        for (i, v) in block.chunks_mut(2).enumerate() {
            let s = signal.get(b * BLOCK + i).copied().unwrap_or(0);
            v[0] = s;
            v[1] = s;
        }
        let pts = T_FIRST + sample_pts((b * BLOCK) as i64);
        let (n, ()) = count_allocs(|| {
            enc.encode(pts, &block, &mut |_, _| frames += 1)
                .expect("encode");
        });
        if b >= blocks / 2 {
            allocs += n;
            calls += 1;
        }
    }
    (allocs, calls, frames)
}
/// Encodes everything, keeping every frame (no allocation counting).
fn encode_all(enc: &mut AacEncoder, signal: &[i16]) -> (Vec<(Hns, Vec<u8>)>, Vec<usize>) {
    let mut frames: Vec<(Hns, Vec<u8>)> = Vec::new();
    let mut per_call = Vec::new();
    let mut block = vec![0i16; BLOCK * 2];
    for b in 0..signal.len().div_ceil(BLOCK) {
        for (i, v) in block.chunks_mut(2).enumerate() {
            let s = signal.get(b * BLOCK + i).copied().unwrap_or(0);
            v[0] = s;
            v[1] = s;
        }
        let before = frames.len();
        enc.encode(
            T_FIRST + sample_pts((b * BLOCK) as i64),
            &block,
            &mut |p, d| frames.push((p, d.to_vec())),
        )
        .expect("encode");
        per_call.push(frames.len() - before);
    }
    (frames, per_call)
}

/// ADTS-wraps the frames, decodes them with FFmpeg, returns the left channel, or `None` when
/// FFmpeg is missing.
fn decode(frames: &[(Hns, Vec<u8>)], tag: &str) -> Option<Vec<i16>> {
    if !have_tool("ffmpeg") {
        return None;
    }
    let dir = TempDir::new(tag);
    let file = dir.path("x.aac");
    let mut adts = Vec::new();
    for (_, f) in frames {
        push_adts(&mut adts, f);
    }
    std::fs::write(&file, &adts).expect("write aac");
    let (ok, pcm, err) = run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-f",
            "aac",
            "-i",
            path_str(&file),
            "-f",
            "s16le",
            "-ac",
            "2",
            "-",
        ],
    );
    assert!(ok, "ffmpeg failed: {err}");
    assert!(err.trim().is_empty(), "ffmpeg stderr not empty: {err}");
    Some(
        pcm.as_chunks::<4>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect(),
    )
}

fn sine(len: usize, freq: f64, amp: f64) -> Vec<i16> {
    (0..len)
        .map(|i| {
            (amp * 32767.0 * (2.0 * std::f64::consts::PI * freq * i as f64 / 48_000.0).sin()) as i16
        })
        .collect()
}

#[test]
#[ignore = "hardware"]
fn hw_aac_sine_all_bitrates() {
    init_logger();
    let _com = ComGuard::init_mta().expect("COM");
    let secs = 5;
    let signal = sine(48_000 * secs, 997.0, 0.5);
    for kbps in BITRATES {
        let mut enc = AacEncoder::new(kbps).expect("AAC encoder");
        let p = enc.params();
        assert_eq!(p.sample_rate, 48_000);
        assert_eq!(p.channels, 2);
        assert_eq!(p.bitrate_bps, kbps * 1000);
        assert_eq!(p.asc, vec![0x11, 0x90]);

        let (frames, per_call) = encode_all(&mut enc, &signal);
        let first = per_call.iter().position(|&n| n > 0).expect("no output");
        // Primed: exactly one frame per 1024-frame call from the first output on.
        assert!(
            per_call[first..].iter().all(|&n| n == 1),
            "{kbps} kbps: frames per call after priming: {:?}",
            &per_call[first..]
        );
        for (j, (pts, _)) in frames.iter().enumerate() {
            assert_eq!(*pts, aac_frame_pts(T_FIRST, j as i64), "frame {j} pts");
        }
        let bytes: usize = frames.iter().map(|(_, f)| f.len()).sum();
        let kbps_measured = bytes as f64 * 8.0 / (frames.len() as f64 * 1024.0 / 48_000.0) / 1000.0;
        print!(
            "AAC {kbps} kbps: {} calls before the first frame, {} frames for {} blocks, measured \
             {kbps_measured:.1} kbps",
            first + 1,
            frames.len(),
            per_call.len()
        );
        assert!(
            (kbps_measured - kbps as f64).abs() < kbps as f64 * 0.15,
            "{kbps} kbps measured {kbps_measured:.1}"
        );

        if let Some(dec) = decode(&frames, "sine") {
            assert_eq!(dec.len(), frames.len() * 1024, "decoded sample count");
            // Compare with the input delayed by AAC_ENCODER_DELAY, away from the edges.
            let d = AAC_ENCODER_DELAY as usize;
            let range = 4800..(signal.len() - 4800).min(dec.len() - d);
            let (mut sig, mut noise) = (0f64, 0f64);
            for i in range {
                let x = signal[i] as f64;
                let y = dec[i + d] as f64;
                sig += x * x;
                noise += (y - x) * (y - x);
            }
            let snr = 10.0 * (sig / noise.max(1.0)).log10();
            println!(
                ", decoded {} samples, SNR vs delayed input {snr:.1} dB",
                dec.len()
            );
            assert!(snr > 20.0, "{kbps} kbps: SNR {snr:.1} dB");
        } else {
            println!();
        }
    }
}

/// Finds where `pattern` best matches `signal` (maximum normalized cross-correlation over
/// lags `0..max_lag`).
fn best_lag(signal: &[i16], pattern: &[i16], at: usize, max_lag: usize) -> usize {
    let mut best = (f64::MIN, 0usize);
    for lag in 0..max_lag {
        let start = at + lag;
        if start + pattern.len() > signal.len() {
            break;
        }
        let c: f64 = pattern
            .iter()
            .zip(&signal[start..])
            .map(|(&a, &b)| a as f64 * b as f64)
            .sum();
        if c > best.0 {
            best = (c, lag);
        }
    }
    best.1
}

#[test]
#[ignore = "hardware"]
fn hw_aac_delay() {
    init_logger();
    let _com = ComGuard::init_mta().expect("COM");
    if !have_tool("ffmpeg") {
        return;
    }
    // A 1 ms burst: a Hann-windowed 3 kHz tone, 48 samples.
    let burst: Vec<i16> = (0..48)
        .map(|i| {
            let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / 47.0).cos();
            (w * 0.8 * 32767.0 * (2.0 * std::f64::consts::PI * 3000.0 * i as f64 / 48_000.0).sin())
                as i16
        })
        .collect();
    let mut measured = Vec::new();
    for kbps in BITRATES {
        for pos in [12_345usize, 48_000 + 517, 100_003] {
            // Single-sample impulse.
            let mut click = vec![0i16; 48_000 * 3];
            click[pos] = 29_000;
            let mut enc = AacEncoder::new(kbps).expect("AAC encoder");
            let (frames, _) = encode_all(&mut enc, &click);
            let dec = decode(&frames, "click").expect("decode");
            let peak = dec
                .iter()
                .enumerate()
                .max_by_key(|(_, v)| (**v as i32).abs())
                .map(|(i, _)| i)
                .unwrap();
            let impulse_delay = peak as i64 - pos as i64;

            // Burst, located by cross-correlation.
            let mut sig = vec![0i16; 48_000 * 3];
            sig[pos..pos + burst.len()].copy_from_slice(&burst);
            let mut enc = AacEncoder::new(kbps).expect("AAC encoder");
            let (frames, _) = encode_all(&mut enc, &sig);
            let dec = decode(&frames, "burst").expect("decode");
            let burst_delay = best_lag(&dec, &burst, pos, 8192) as i64;
            println!(
                "AAC {kbps} kbps, click at {pos}: impulse peak delay {impulse_delay}, burst \
                 cross-correlation delay {burst_delay} samples"
            );
            measured.push((kbps, pos, impulse_delay, burst_delay));
        }
    }
    let all_burst: Vec<i64> = measured.iter().map(|m| m.3).collect();
    println!("burst delays: {all_burst:?}; AAC_ENCODER_DELAY = {AAC_ENCODER_DELAY}");
    for (kbps, pos, imp, burst) in measured {
        assert_eq!(
            burst, AAC_ENCODER_DELAY,
            "{kbps} kbps click at {pos}: measured {burst}"
        );
        assert!(
            (imp - AAC_ENCODER_DELAY).abs() <= 2,
            "{kbps} kbps click at {pos}: impulse peak at delay {imp}"
        );
    }
}

#[test]
#[ignore = "hardware"]
fn hw_aac_steady_state_allocations() {
    init_logger();
    let _com = ComGuard::init_mta().expect("COM");
    let mut enc = AacEncoder::new(160).expect("AAC encoder");
    let (allocs, calls, frames) = steady_state_allocs(&mut enc, &sine(48_000 * 4, 440.0, 0.3));
    println!(
        "AacEncoder::encode steady state: {allocs} Rust allocations over {calls} calls ({frames} \
         frames out in total)"
    );
}
