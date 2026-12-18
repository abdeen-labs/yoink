// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Decoding the `selftest sync` clip with FFmpeg, privately: both outputs come through a pipe into
//! memory and are reduced at once. Video: only the helper window's rectangle, scaled to 8 x 8
//! grey, constant frame rate; each frame becomes one mean brightness. Audio: the first audio
//! stream (Game) only, mono 48 kHz 16-bit; each sample becomes its absolute value (the envelope).
//! Nothing decoded is written to disk; the Comms and Mic tracks are never read.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use yoink_capture::geometry::Rect;

/// `CREATE_NO_WINDOW`: FFmpeg is a console program; this process may have no console.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Side of the grey picture.
const GREY_SIDE: usize = 8;

/// Runs FFmpeg with `args` (after the common ones) and passes stdout, in chunks, to `consume`.
fn run(ffmpeg: &Path, args: &[String], mut consume: impl FnMut(&[u8])) -> Result<(), String> {
    let mut child = Command::new(ffmpeg)
        .args(["-hide_banner", "-nostdin", "-loglevel", "error"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("could not start {}: {e}", ffmpeg.display()))?;
    let mut err = child.stderr.take().ok_or("no stderr")?;
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let mut out = child.stdout.take().ok_or("no stdout")?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match out.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => consume(&buf[..n]),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("reading FFmpeg output: {e}"));
            }
        }
    }
    let status = child.wait().map_err(|e| format!("FFmpeg: {e}"))?;
    let stderr = err_thread.join().unwrap_or_default();
    if !status.success() {
        let first = stderr.lines().next().unwrap_or("").trim().to_owned();
        return Err(format!("FFmpeg failed ({status}): {first}"));
    }
    Ok(())
}

/// Mean brightness (0..255) of `crop` in every frame, at a constant `fps` from clip time 0: frame
/// `i` is at `i / fps`.
pub fn brightness_series(
    ffmpeg: &Path,
    clip: &Path,
    crop: Rect,
    fps: u32,
) -> Result<Vec<f64>, String> {
    let vf = format!(
        "crop={}:{}:{}:{},fps=fps={fps}:start_time=0,scale={GREY_SIDE}:{GREY_SIDE}:flags=area,\
         format=gray",
        crop.w, crop.h, crop.x, crop.y
    );
    let args: Vec<String> = [
        "-i",
        &clip.display().to_string(),
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-dn",
        "-vf",
        &vf,
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
        "pipe:1",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let frame = GREY_SIDE * GREY_SIDE;
    let mut pending: Vec<u8> = Vec::with_capacity(frame);
    let mut out = Vec::new();
    run(ffmpeg, &args, |chunk| {
        for &b in chunk {
            pending.push(b);
            if pending.len() == frame {
                out.push(pending.iter().map(|&x| x as f64).sum::<f64>() / frame as f64);
                pending.clear();
            }
        }
    })?;
    Ok(out)
}

/// The Game track (first audio stream) as an amplitude envelope: one absolute sample value per
/// 48 kHz mono sample, sample 0 at clip time 0 (`aresample=async=1:first_pts=0` undoes the shift
/// of the AAC priming edit).
pub fn game_envelope(ffmpeg: &Path, clip: &Path) -> Result<Vec<u16>, String> {
    let args: Vec<String> = [
        "-i",
        &clip.display().to_string(),
        "-map",
        "0:a:0",
        "-vn",
        "-sn",
        "-dn",
        "-af",
        "aresample=async=1:first_pts=0",
        "-ac",
        "1",
        "-ar",
        "48000",
        "-f",
        "s16le",
        "-acodec",
        "pcm_s16le",
        "pipe:1",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mut out = Vec::new();
    let mut odd: Option<u8> = None;
    run(ffmpeg, &args, |chunk| {
        let mut bytes = chunk;
        if let Some(lo) = odd.take() {
            let Some((&hi, rest)) = bytes.split_first() else {
                odd = Some(lo);
                return;
            };
            out.push(i16::from_le_bytes([lo, hi]).unsigned_abs());
            bytes = rest;
        }
        let (pairs, rest) = bytes.as_chunks::<2>();
        for p in pairs {
            out.push(i16::from_le_bytes(*p).unsigned_abs());
        }
        if let [b] = rest {
            odd = Some(*b);
        }
    })?;
    Ok(out)
}
