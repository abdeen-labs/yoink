// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware test of device mode (D-50): a track that records an output device.
//!
//! The test tone (at most -30 dBFS, 2 s) is rendered by this test process through its own
//! shared-mode render client on the default output; no system setting changes. The saved clip
//! stays in the test's data folder, which is deleted at the end; its audio tracks are decoded by
//! FFmpeg into memory, and only the level at the test tone's frequency is computed and printed.
//! The Mic track is off.

use std::io::Read;
use std::process::{Command, Stdio};

use serde_json::json;
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator,
    MMDeviceEnumerator, WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::HSTRING;
use yoink_proto::ipc::RenderDevice;
use yoink_proto::settings::{CommsAudioSource, GameAudioSource, Settings, store};
use yoink_proto::status::{ClipSaved, RecorderState, RecorderStatus};

use super::ipc::{settings_file, shutdown, test_settings};
use super::pipe_client::*;
use super::*;

/// The test tone's frequency.
const FREQ: f64 = 1187.0;

/// The driver part of an output's name: the text in its last parentheses.
fn driver_of(name: &str) -> &str {
    match (name.rfind('('), name.rfind(')')) {
        (Some(a), Some(b)) if b > a => &name[a + 1..b],
        _ => "",
    }
}

/// The second output for the Comms track, by the rule of `yoink-audio`'s isolation test: another
/// output of the same driver as the default (separate endpoints of one virtual driver, which an
/// audio router reads one by one), preferring one whose name contains "chat"; without one, the
/// first other output. A physical output may carry a router's monitor mix of the virtual ones,
/// so it is only the last resort.
fn second_output<'a>(devs: &'a [RenderDevice], default: &RenderDevice) -> Option<&'a RenderDevice> {
    let others: Vec<&RenderDevice> = devs.iter().filter(|d| d.id != default.id).collect();
    let drv = driver_of(&default.name);
    let siblings: Vec<&RenderDevice> = others
        .iter()
        .copied()
        .filter(|d| !drv.is_empty() && driver_of(&d.name) == drv)
        .collect();
    siblings
        .iter()
        .find(|d| d.name.to_lowercase().contains("chat"))
        .or(siblings.first())
        .or(others.first())
        .copied()
}

/// Renders a sine of `freq` at `dbfs` (at most -30) for `secs` (at most 2) on the output
/// `endpoint`, from a thread of this process. Returns when the tone has ended.
fn play_tone(endpoint: &str, freq: f64, dbfs: f64, secs: f64) {
    assert!(
        dbfs <= -30.0 && secs <= 2.0,
        "test tones stay quiet and short"
    );
    let endpoint = endpoint.to_owned();
    std::thread::spawn(move || {
        // SAFETY: COM is initialised for this thread and uninitialised at the end; every object
        // is released before that. `fmt` outlives Initialize; buffers from GetBuffer are written
        // within the requested frame count before ReleaseBuffer.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            {
                let en: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
                let dev = en.GetDevice(&HSTRING::from(endpoint.as_str())).unwrap();
                let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).unwrap();
                let fmt = WAVEFORMATEX {
                    wFormatTag: 3,
                    nChannels: 2,
                    nSamplesPerSec: 48_000,
                    nAvgBytesPerSec: 48_000 * 8,
                    nBlockAlign: 8,
                    wBitsPerSample: 32,
                    cbSize: 0,
                };
                client
                    .Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                        2_000_000,
                        0,
                        &fmt,
                        None,
                    )
                    .unwrap();
                let size = client.GetBufferSize().unwrap();
                let rc: IAudioRenderClient = client.GetService().unwrap();
                let amp = 10f64.powf(dbfs / 20.0);
                let total = (secs * 48_000.0) as u64;
                let mut n: u64 = 0;
                let write = |count: u32, n: &mut u64| {
                    let p = rc.GetBuffer(count).unwrap() as *mut f32;
                    for i in 0..count as usize {
                        let k = *n + i as u64;
                        let v = if k < total {
                            (amp * (2.0 * std::f64::consts::PI * freq * k as f64 / 48_000.0).sin())
                                as f32
                        } else {
                            0.0
                        };
                        *p.add(2 * i) = v;
                        *p.add(2 * i + 1) = v;
                    }
                    *n += count as u64;
                    rc.ReleaseBuffer(count, 0).unwrap();
                };
                write(size, &mut n);
                client.Start().unwrap();
                while n < total + u64::from(size) {
                    std::thread::sleep(Duration::from_millis(5));
                    let pad = client.GetCurrentPadding().unwrap();
                    if size > pad {
                        write(size - pad, &mut n);
                    }
                }
                client.Stop().unwrap();
            }
            CoUninitialize();
        }
    })
    .join()
    .expect("tone thread");
}

/// Level of `freq` in dBFS of a sine's amplitude, Hann window (Goertzel), mono samples.
fn tone_db(x: &[i16], freq: f64) -> f64 {
    let n = x.len();
    if n < 2 {
        return -200.0;
    }
    let w = 2.0 * std::f64::consts::PI * freq / 48_000.0;
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2, mut wsum) = (0.0f64, 0.0f64, 0.0f64);
    for (i, &v) in x.iter().enumerate() {
        let win = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
        let s0 = v as f64 / 32767.0 * win + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
        wsum += win;
    }
    let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
    20.0 * (2.0 * power.sqrt() / wsum).max(1e-10).log10()
}

/// Window of the level series: 0.5 s.
const WIN: usize = 24_000;
/// Step of the level series: 0.1 s.
const STEP: usize = 4_800;

/// The level of `freq` in every 0.5 s window of `x`, in steps of 0.1 s.
fn levels(x: &[i16], freq: f64) -> Vec<f64> {
    if x.len() < WIN {
        return vec![tone_db(x, freq)];
    }
    (0..=(x.len() - WIN) / STEP)
        .map(|k| tone_db(&x[k * STEP..k * STEP + WIN], freq))
        .collect()
}

/// Audio stream `index` of `clip` as 48 kHz mono 16-bit samples, decoded by FFmpeg into memory.
/// `None` when FFmpeg is not on `PATH`.
fn decode_track(clip: &Path, index: usize) -> Option<Vec<i16>> {
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-i"])
        .arg(clip)
        .args([
            "-map",
            &format!("0:a:{index}"),
            "-vn",
            "-ac",
            "1",
            "-ar",
            "48000",
            "-f",
            "s16le",
            "-acodec",
            "pcm_s16le",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    child.stdout.take()?.read_to_end(&mut bytes).ok()?;
    let ok = child.wait().ok()?.success();
    assert!(ok, "FFmpeg could not decode audio stream {index}");
    Some(
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect(),
    )
}

/// Polls the status until `f` holds, up to `timeout`.
fn poll_status(
    c: &mut Client,
    timeout: Duration,
    f: impl Fn(&RecorderStatus) -> bool,
) -> (RecorderStatus, Option<Duration>) {
    let t = Instant::now();
    loop {
        let s = c.status();
        if f(&s) {
            return (s, Some(t.elapsed()));
        }
        if t.elapsed() > timeout {
            return (s, None);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Game on the default output and Comms on a second output (when there is one), both set live
/// through `settings.set`; `audio.render_devices` answers; the status names the outputs; a tone
/// on the default output is in the Game track of a saved clip at its level and not in Comms;
/// switching both tracks back to app mode takes effect without restarting the buffer.
#[test]
#[ignore = "hardware"]
fn hw_device_mode_tracks() {
    let dir = DataDir::new("device-mode");
    let mut s: Settings = test_settings();
    s.audio.mic.enabled = false;
    s.audio.game.source = GameAudioSource::Device;
    s.audio.game.device = None;
    store::save(&settings_file(&dir), &s).unwrap();
    let mut d = Daemon::start(&dir, &[], &[]);
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));

    // The outputs.
    let devs: Vec<RenderDevice> =
        serde_json::from_value(c.call("audio.render_devices", json!({})).unwrap()).unwrap();
    for x in &devs {
        println!(
            "output \"{}\"{}",
            x.name,
            if x.is_default { " (default)" } else { "" }
        );
    }
    assert_eq!(devs.iter().filter(|x| x.is_default).count(), 1);
    assert!(devs.iter().all(|x| !x.id.is_empty() && !x.name.is_empty()));
    let a = devs.iter().find(|x| x.is_default).unwrap().clone();
    let b = second_output(&devs, &a).cloned();

    // Comms on the second output, live.
    if let Some(b) = &b {
        s.audio.comms.source = CommsAudioSource::Device;
        s.audio.comms.device = Some(b.id.clone());
        let r = c.call("settings.set", json!({"settings": s})).unwrap();
        assert_eq!(r["restarted"], false);
        println!("Game on \"{}\", Comms on \"{}\"", a.name, b.name);
    } else {
        println!("one output only: Game on \"{}\", Comms on its apps", a.name);
    }
    let (st, took) = poll_status(&mut c, Duration::from_secs(5), |st| {
        st.audio.game.description == a.name
            && st.audio.game.feeds == 1
            && b.as_ref()
                .is_none_or(|b| st.audio.comms.description == b.name && st.audio.comms.feeds == 1)
    });
    println!(
        "status: game {:?} ({} feed), comms {:?} ({} feed), after {took:?}",
        st.audio.game.description,
        st.audio.game.feeds,
        st.audio.comms.description,
        st.audio.comms.feeds
    );
    assert!(took.is_some(), "the status does not show the outputs");

    // The tone on the default output, then a clip.
    std::thread::sleep(Duration::from_secs(2));
    play_tone(&a.id, FREQ, -30.0, 2.0);
    std::thread::sleep(Duration::from_secs(2));
    let clip: ClipSaved =
        serde_json::from_value(c.call("clip.save", json!({"seconds": 8})).unwrap()).unwrap();
    println!("clip.save: {:.2} s", clip.duration_s);
    let clip_path = PathBuf::from(&clip.path);
    match (decode_track(&clip_path, 0), decode_track(&clip_path, 1)) {
        (Some(game), Some(comms)) => {
            let (gl, cl) = (levels(&game, FREQ), levels(&comms, FREQ));
            let n = gl.len().min(cl.len());
            let g = gl[..n].iter().copied().fold(-200.0, f64::max);
            // Windows wholly inside the tone, and windows without it.
            let inside: Vec<usize> = (0..n).filter(|&k| gl[k] > g - 1.0).collect();
            let outside: Vec<usize> = (0..n).filter(|&k| gl[k] < -70.0).collect();
            let stat = |idx: &[usize]| {
                let mut v: Vec<f64> = idx.iter().map(|&k| cl[k]).collect();
                v.sort_by(f64::total_cmp);
                match v.len() {
                    0 => (-200.0, -200.0, -200.0),
                    m => (v[0], v[m / 2], v[m - 1]),
                }
            };
            let (in_min, in_med, in_max) = stat(&inside);
            let (out_min, out_med, out_max) = stat(&outside);
            println!(
                "tone at -30.00 dBFS on \"{}\": Game track {g:.2} dBFS at {FREQ} Hz; Comms track \
                 at {FREQ} Hz while the tone plays ({} windows of 0.5 s): min {in_min:.1}, median \
                 {in_med:.1}, max {in_max:.1} dBFS; without the tone ({} windows): min \
                 {out_min:.1}, median {out_med:.1}, max {out_max:.1} dBFS",
                a.name,
                inside.len(),
                outside.len()
            );
            assert!((g + 30.0).abs() <= 1.0, "Game level {g}");
            assert!(!inside.is_empty());
            // A leak would be a steady copy of the tone in every window while it plays.
            assert!(g - in_min >= 40.0, "the tone is in Comms too: {in_min}");
        }
        _ => println!("SKIPPED the clip levels: FFmpeg is not on PATH"),
    }
    let _ = std::fs::remove_file(&clip_path);

    // Back to app mode, live: the buffer keeps filling.
    let before = c.status();
    s.audio.game.source = GameAudioSource::AllOther;
    s.audio.comms.source = CommsAudioSource::Apps;
    let r = c.call("settings.set", json!({"settings": s})).unwrap();
    assert_eq!(r["restarted"], false);
    let (st, took) = poll_status(&mut c, Duration::from_secs(5), |st| {
        st.audio.game.description.starts_with("All other apps")
            && st.audio.comms.description != b.as_ref().map_or("", |b| b.name.as_str())
    });
    println!(
        "back to app mode after {took:?}: game {:?} ({} feeds), comms {:?} ({} feeds); buffer \
         {:.1} s -> {:.1} s",
        st.audio.game.description,
        st.audio.game.feeds,
        st.audio.comms.description,
        st.audio.comms.feeds,
        before.buffer.seconds_filled,
        st.buffer.seconds_filled
    );
    assert!(took.is_some(), "app mode not applied");
    assert_eq!(st.state, RecorderState::Buffering);
    assert!(
        st.buffer.seconds_filled >= before.buffer.seconds_filled,
        "the buffer was restarted"
    );
    let on_disk = store::load(&settings_file(&dir)).settings;
    assert_eq!(on_disk.audio.game.source, GameAudioSource::AllOther);
    assert_eq!(on_disk.audio.comms.device, b.as_ref().map(|b| b.id.clone()));
    shutdown(&mut d, &mut c);
}
