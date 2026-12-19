// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware test of device mode (D-50): a track that records an output device.
//!
//! The test tone (at most -30 dBFS, 2 s) is rendered by this test process through its own
//! shared-mode render client on the default output; no system setting changes. The saved clip
//! stays in the test's data folder and is deleted once read (the folder at the end); its audio
//! tracks are decoded by FFmpeg into memory, and only levels at the test tone's frequency and its
//! neighbors are computed and printed. The Mic track is off.
//!
//! # Outputs in use
//!
//! The tracks record the outputs through endpoint loopback, which carries everything played
//! there, and the person at the machine may be using them (music, a game, a call) while the test
//! runs; the test assumes nothing about other sound on them. The tone is found in the Game track
//! (the 2 s stretch with the most of its frequency) and read as the median over the 0.5 s
//! windows wholly inside it; the other sound on each track is estimated from neighboring
//! frequencies in the same windows and from the tone's frequency in windows up to 3 s before
//! and after it. The level check (1 dB) widens by the largest error sound of that level can
//! cause; Comms passes isolation when it reads 40 dB below the tone or no more than 3 dB above
//! its own sound; the arithmetic is in `yoink-audio`'s `tone_check` module. When other sound is
//! too strong for a check to mean anything, the test plays the tone again after 5 s, at most 3
//! times, then prints `SKIPPED the <check> check ...` with the measured level instead of
//! failing; on a quiet output every check runs and asserts.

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
use super::tone_check::{self, Interference};
use super::*;

/// The test tone's frequency.
const FREQ: f64 = 1187.0;
/// The test tone's level.
const TONE_DBFS: f64 = -30.0;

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
        // SAFETY: COM is initialized for this thread and uninitialized at the end; every object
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

/// Level of `freq` and of its neighbors in every 0.5 s window of `x` (48 kHz mono), in steps of
/// 0.1 s.
fn series(x: &[i16], freq: f64) -> Vec<(f64, f64)> {
    if x.len() < WIN {
        return Vec::new();
    }
    (0..=(x.len() - WIN) / STEP)
        .map(|k| {
            let w = &x[k * STEP..k * STEP + WIN];
            let s = |i: usize| w[i] as f64 / 32767.0;
            (
                tone_check::level_db(WIN, s, freq),
                tone_check::neighbors_db(WIN, s, freq),
            )
        })
        .collect()
}

/// Window of the level series: 0.5 s.
const WIN: usize = tone_check::WINDOW;
/// Step of the level series: 0.1 s.
const STEP: usize = tone_check::STEP;
/// Windows of one step wholly inside a 2 s tone.
const RUN: usize = (96_000 - WIN) / STEP + 1;

/// Where the 2 s tone is in a track: the first of the [`RUN`] consecutive windows whose
/// amplitudes at the tone's frequency add up to the most.
fn locate(levels: &[(f64, f64)]) -> Option<usize> {
    let amp: Vec<f64> = levels.iter().map(|l| 10f64.powf(l.0 / 20.0)).collect();
    (0..=amp.len().checked_sub(RUN)?).max_by(|&a, &b| {
        let s = |k: usize| amp[k..k + RUN].iter().sum::<f64>();
        s(a).total_cmp(&s(b))
    })
}

/// Windows (indices) wholly inside the tone that starts with window `k0`, 0.2 s spare at either
/// end, and windows without it: wholly 0.25 s to 3 s before its start or after its end.
fn split(k0: usize, n: usize) -> (Vec<usize>, Vec<usize>) {
    let inside = (k0 + 2..k0 + RUN - 2).collect();
    let start = k0 * STEP;
    let end = start + 96_000;
    let without = (0..n)
        .filter(|&k| {
            let (a, b) = (k * STEP, k * STEP + WIN);
            (b + 12_000 <= start && a + 144_000 >= start)
                || (a >= end + 12_000 && b <= end + 144_000)
        })
        .collect();
    (inside, without)
}

/// What one track shows of the tone: its median reading over `inside`, and its other sound.
fn readings(levels: &[(f64, f64)], inside: &[usize], without: &[usize]) -> (f64, Interference) {
    let at = |idx: &[usize]| idx.iter().map(|&k| levels[k].0).collect::<Vec<f64>>();
    let around: Vec<f64> = inside.iter().map(|&k| levels[k].1).collect();
    (
        tone_check::median(&at(inside)),
        Interference {
            neighbors_db: tone_check::max(&around),
            without_tone_db: tone_check::max(&at(without)),
        },
    )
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

    // The tone on the default output, then a clip; again after a wait while other sound on the
    // outputs is too strong to judge (see the module notes).
    std::thread::sleep(Duration::from_secs(2));
    let mut checks = tone_check::Checks::new(&["Game level", "Comms isolation"]);
    let mut ffmpeg = true;
    for attempt in 1..=tone_check::MAX_TRIES {
        if attempt > 1 {
            std::thread::sleep(Duration::from_secs(5));
        }
        play_tone(&a.id, FREQ, TONE_DBFS, 2.0);
        std::thread::sleep(Duration::from_secs(2));
        let clip: ClipSaved =
            serde_json::from_value(c.call("clip.save", json!({"seconds": 8})).unwrap()).unwrap();
        println!("try {attempt}: clip.save: {:.2} s", clip.duration_s);
        let clip_path = PathBuf::from(&clip.path);
        let tracks = (decode_track(&clip_path, 0), decode_track(&clip_path, 1));
        let _ = std::fs::remove_file(&clip_path);
        let (Some(game), Some(comms)) = tracks else {
            println!("SKIPPED the clip levels: FFmpeg is not on PATH");
            ffmpeg = false;
            break;
        };
        let (gl, cl) = (series(&game, FREQ), series(&comms, FREQ));
        let n = gl.len().min(cl.len());
        let k0 = locate(&gl[..n]).expect("the clip is shorter than the tone");
        let (inside, without) = split(k0, n);
        assert!(
            without.len() >= 3,
            "only {} windows without the tone in the clip",
            without.len()
        );
        let (g, gi) = readings(&gl, &inside, &without);
        let (cm, ci) = readings(&cl, &inside, &without);
        let level = tone_check::judge_level(TONE_DBFS, g, &gi, 1.0);
        let iso = tone_check::judge_isolation(TONE_DBFS, cm, &ci, 40.0);
        let show = |i: &Interference| {
            format!(
                "neighbors up to {:.1}, without the tone up to {:.1}, estimate {:.1} dBFS{}",
                i.neighbors_db,
                i.without_tone_db,
                i.level_db(),
                if i.quiet(TONE_DBFS) { " (quiet)" } else { "" }
            )
        };
        println!(
            "try {attempt}: tone at -30.00 dBFS on \"{}\", found at {:.1} s of the clip: Game \
             track {g:.2} dBFS at {FREQ} Hz (median of {} windows of 0.5 s; {} windows without \
             the tone); Game's other sound: {}; level check {level:?}. Comms track at {FREQ} Hz \
             while the tone plays: {cm:.1} dBFS ({:.1} dB below the tone); Comms' other sound: \
             {}; isolation check (40 dB, or within {} dB of its own sound) {iso:?}",
            a.name,
            (k0 * STEP) as f64 / 48_000.0,
            inside.len(),
            without.len(),
            show(&gi),
            TONE_DBFS - cm,
            show(&ci),
            tone_check::ISOLATION_MARGIN_DB
        );
        if gi.quiet(TONE_DBFS) {
            // Nothing else on the output: the tone stands well above what surrounds it.
            assert!(
                g - gi.without_tone_db >= 20.0,
                "the tone's frequency without the tone: {}",
                gi.without_tone_db
            );
        }
        checks.record("Game level", &level);
        checks.record("Comms isolation", &iso);
        if checks.done() {
            break;
        }
    }
    if ffmpeg {
        checks.finish();
    }

    // Back to app mode, live: the buffer keeps filling.
    let before = c.status();
    s.audio.game.source = GameAudioSource::AllOther;
    s.audio.comms.source = CommsAudioSource::Apps;
    let r = c.call("settings.set", json!({"settings": s})).unwrap();
    assert_eq!(r["restarted"], false);
    let (st, took) = poll_status(&mut c, Duration::from_secs(5), |st| {
        st.audio
            .game
            .description
            .starts_with("All apps except Comms")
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

/// The tone is found in a synthetic track and read at its level; the windows without it lie
/// outside it.
#[test]
fn locate_a_tone_in_a_track() {
    let a = 10f64.powf(TONE_DBFS / 20.0) * 32767.0;
    let start = 150_000; // 3.125 s
    let x: Vec<i16> = (0..8 * 48_000)
        .map(|i| {
            let other = 30.0 * ((i * 7919 % 1000) as f64 / 500.0 - 1.0);
            let tone = if (start..start + 96_000).contains(&i) {
                a * (2.0 * std::f64::consts::PI * FREQ * i as f64 / 48_000.0).sin()
            } else {
                0.0
            };
            (tone + other) as i16
        })
        .collect();
    let l = series(&x, FREQ);
    let k0 = locate(&l).unwrap();
    assert!((k0 * STEP).abs_diff(start) <= STEP, "{k0}");
    let (inside, without) = split(k0, l.len());
    assert_eq!(inside.len(), 12);
    assert!(without.len() >= 20, "{}", without.len());
    for &k in &without {
        let (a, b) = (k * STEP, k * STEP + WIN);
        assert!(
            b <= start || a >= start + 96_000,
            "window {k} overlaps the tone"
        );
    }
    let (g, i) = readings(&l, &inside, &without);
    assert!((g - TONE_DBFS).abs() < 0.05, "{g}");
    assert!(i.level_db() < TONE_DBFS - 40.0, "{i:?}");
    assert!(tone_check::judge_level(TONE_DBFS, g, &i, 1.0).is_pass());
}
