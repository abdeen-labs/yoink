// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Tests on the real machine (`#[ignore = "hardware"]`, run with `--test-threads=1`).
//!
//! Tone sources are this test binary re-executed with `YOINK_AUDIO_HELPER` set, which turns the
//! `audio_helper` test into a tone player: it renders a quiet sine (at most -30 dBFS) through a
//! shared-mode WASAPI render client on the default output, optionally after spawning a child of
//! itself. Helpers run inside a kill-on-close job object, so they are killed and reaped at the end
//! of every test, also on failure. One role adds a quiet stand-in for other sound to the tone
//! (noise around the tone's frequency and three unrelated sines, every part at or below
//! -45 dBFS, -42.6 dBFS in all, 2 s).
//!
//! Captured audio is analyzed in memory only; only levels at the test frequencies and their
//! neighbors are printed.
//!
//! # Outputs in use
//!
//! The per-app tests (process loopback) hear only the helpers. The device-mode tests
//! (`hw_endpoint_*`) record an output through endpoint loopback, which carries everything played
//! there, and the person at the machine may be using it while they run: these tests assume
//! nothing about other sound on the outputs. Every level and isolation check reads the tone as
//! the median over 0.5 s windows wholly inside it, estimates the other sound at the tone's
//! frequency from neighboring frequencies in the same windows and from the tone's frequency
//! in windows before and after it, and widens its tolerance by the largest error sound of that
//! level can cause; see [`crate::tone_check`] for the arithmetic. When the other sound is too
//! strong for a check to mean anything, the test tries again after 3 s, at most 3 tries, then
//! prints `SKIPPED the <check> check ...` with the measured level and does not fail; on a quiet
//! output a check always runs and asserts. `hw_endpoint_default_level_other_sound` plays its own
//! other sound with the tone to exercise that path on the real hardware.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::{BufRead, BufReader};
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioClock, IAudioRenderClient,
    eConsole, eRender,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::core::PCWSTR;
use yoink_media::{HNS_PER_SEC, Hns, TRACK_COUNT, TrackId, pts_to_sample, sample_pts};
use yoink_win::{ComGuard, QpcClock};

use crate::com::{enumerator, friendly_name};
use crate::feed::{Capture, float_format};
use crate::router::{TREE_REACH, TreeReach};
use crate::timeline::LAG;
use crate::tone_check::{self, Interference, Verdict};
use crate::{AudioEngine, PcmSink, RoutingPolicy, devices, sessions};

// ---------------------------------------------------------------------------------------------
// Allocation counting on the audio thread
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// Set on the audio thread by the test sink's first call.
    static COUNT_HERE: Cell<bool> = const { Cell::new(false) };
}
static AUDIO_ALLOCS: AtomicU64 = AtomicU64::new(0);

struct CountingAlloc;

impl CountingAlloc {
    #[inline]
    fn note(&self) {
        if COUNT_HERE.with(|c| c.get()) {
            AUDIO_ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
    }
}

// SAFETY: every method forwards to the system allocator with the same arguments; counting has no
// effect on the memory returned.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.note();
        // SAFETY: forwarded unchanged.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        self.note();
        // SAFETY: forwarded unchanged.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        self.note();
        // SAFETY: forwarded unchanged.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: forwarded unchanged.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

/// Hardware tests share the machine's audio devices; never run two at once.
static HW_LOCK: Mutex<()> = Mutex::new(());

fn hw_lock() -> MutexGuard<'static, ()> {
    HW_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------------------------
// Collecting sink and analysis
// ---------------------------------------------------------------------------------------------

struct Collected {
    pts: [Vec<Hns>; TRACK_COUNT],
    pcm: [Vec<i16>; TRACK_COUNT],
    overflow: u64,
}

impl Collected {
    fn with_seconds(secs: usize) -> Self {
        let blocks = secs * 48_000 / 1024 + 16;
        Self {
            pts: std::array::from_fn(|_| Vec::with_capacity(blocks)),
            pcm: std::array::from_fn(|_| Vec::with_capacity(blocks * 2048)),
            overflow: 0,
        }
    }

    /// Interleaved samples of `track` from `from` (inclusive) to `to` (exclusive), clipped to what
    /// was collected.
    fn window(&self, track: TrackId, from: Hns, to: Hns) -> &[i16] {
        let t = track.index();
        let Some(&p0) = self.pts[t].first() else {
            return &[];
        };
        let s0 = pts_to_sample(p0);
        let n = (self.pcm[t].len() / 2) as i64;
        let a = (pts_to_sample(from) - s0).clamp(0, n) as usize;
        let b = (pts_to_sample(to) - s0).clamp(0, n) as usize;
        &self.pcm[t][2 * a..2 * b.max(a)]
    }

    /// End time of the last block of `track`.
    fn end(&self, track: TrackId) -> Hns {
        self.pts[track.index()]
            .last()
            .map(|&p| sample_pts(pts_to_sample(p) + 1024))
            .unwrap_or(0)
    }
}

#[derive(Clone)]
struct Collector(Arc<Mutex<Collected>>);

impl Collector {
    fn new(secs: usize) -> Self {
        Self(Arc::new(Mutex::new(Collected::with_seconds(secs))))
    }
    fn lock(&self) -> MutexGuard<'_, Collected> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl PcmSink for Collector {
    fn on_block(&mut self, track: TrackId, pts: Hns, pcm: &[i16]) {
        COUNT_HERE.with(|c| c.set(true));
        assert_eq!(pcm.len(), 2048);
        let mut c = self.lock();
        let t = track.index();
        if c.pts[t].len() < c.pts[t].capacity() && c.pcm[t].len() + 2048 <= c.pcm[t].capacity() {
            c.pts[t].push(pts);
            c.pcm[t].extend_from_slice(pcm);
        } else {
            c.overflow += 1;
        }
    }
}

/// Level of `freq` in the left channel, in dBFS of a sine's amplitude (a full-scale sine reads
/// 0 dB), with a Hann window (Goertzel).
fn tone_db(pcm: &[i16], freq: f64) -> f64 {
    tone_check::level_db(pcm.len() / 2, |i| pcm[2 * i] as f64 / 32767.0, freq)
}

fn peak_db(pcm: &[i16]) -> f64 {
    let p = pcm.iter().map(|&x| (x as i32).abs()).max().unwrap_or(0);
    if p == 0 {
        -120.0
    } else {
        20.0 * (p as f64 / 32767.0).log10()
    }
}

/// Checks the blocks of every track are contiguous, block-aligned on the absolute sample index,
/// and cover the same block range. Returns (first block number, block count).
fn check_aligned(c: &Collected) -> (i64, usize) {
    let mut first = None;
    for t in TrackId::ALL {
        let pts = &c.pts[t.index()];
        assert!(!pts.is_empty(), "{} track has no blocks", t.name());
        let s0 = pts_to_sample(pts[0]);
        assert_eq!(s0 % 1024, 0, "{} track not block aligned", t.name());
        let k0 = s0 / 1024;
        for (j, &p) in pts.iter().enumerate() {
            assert_eq!(
                p,
                sample_pts((k0 + j as i64) * 1024),
                "{} block {j}",
                t.name()
            );
        }
        match first {
            None => first = Some((k0, pts.len())),
            Some(f) => assert_eq!(f, (k0, pts.len()), "{} track differs", t.name()),
        }
    }
    first.unwrap()
}

fn wait_until(timeout: Duration, mut f: impl FnMut() -> bool) -> Option<Duration> {
    let t0 = Instant::now();
    while t0.elapsed() < timeout {
        if f() {
            return Some(t0.elapsed());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

fn sleep_s(s: f64) {
    std::thread::sleep(Duration::from_secs_f64(s));
}

fn quiet_policy() -> RoutingPolicy {
    RoutingPolicy {
        comms_enabled: false,
        game_enabled: false,
        mic_enabled: false,
        ..RoutingPolicy::default()
    }
}

fn print_stats(engine: &AudioEngine) {
    for (t, s) in TrackId::ALL.iter().zip(engine.stats()) {
        println!(
            "  {:5}: feeds {}, gaps {}, overlaps {}, late {}, untrusted stamps {}, resampling {}, \
             peak {:.1}/{:.1} dBFS",
            t.name(),
            s.feeds,
            s.gaps,
            s.overlaps,
            s.late,
            s.untrusted_stamps,
            s.resample_active,
            s.peak_dbfs[0],
            s.peak_dbfs[1]
        );
    }
}

fn own_exe_name() -> String {
    std::env::current_exe()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_lowercase()
}

// ---------------------------------------------------------------------------------------------
// Helper processes
// ---------------------------------------------------------------------------------------------

const HELPER_ENV: &str = "YOINK_AUDIO_HELPER";
/// Render endpoint id the helper plays on (the default output when unset).
const HELPER_DEVICE_ENV: &str = "YOINK_HELPER_DEVICE";
const HELPER_ARGS: [&str; 6] = [
    "--exact",
    "hw_tests::audio_helper",
    "--ignored",
    "--nocapture",
    "--test-threads=1",
    "-q",
];

/// Owns a kill-on-close job object; every helper (and every process a helper starts) is in it.
struct Helpers {
    job: HANDLE,
    children: Vec<Child>,
    /// Lines the helpers printed (when started with `capture`).
    lines: Arc<Mutex<Vec<String>>>,
}

impl Helpers {
    fn new() -> Self {
        // SAFETY: no security attributes and no name; the handle is owned by `Helpers` and closed
        // in Drop.
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.expect("CreateJobObjectW");
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` is a valid JOBOBJECT_EXTENDED_LIMIT_INFORMATION and the size matches.
        unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .expect("SetInformationJobObject");
        Self {
            job,
            children: Vec::new(),
            lines: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Starts a helper. `chain` lists roles from the started process down ("silent,silent,tone").
    /// Returns the pid.
    fn spawn(
        &mut self,
        exe: Option<&PathBuf>,
        chain: &str,
        freq: f64,
        dbfs: f64,
        secs: f64,
        capture: bool,
    ) -> u32 {
        self.spawn_on(None, exe, chain, freq, dbfs, secs, capture)
    }

    /// [`spawn`](Self::spawn), rendering on the output `device` (an endpoint id) instead of the
    /// default output. The helper opens its own render client there; no system setting changes.
    #[allow(clippy::too_many_arguments)]
    fn spawn_on(
        &mut self,
        device: Option<&str>,
        exe: Option<&PathBuf>,
        chain: &str,
        freq: f64,
        dbfs: f64,
        secs: f64,
        capture: bool,
    ) -> u32 {
        assert!(dbfs <= -30.0, "test tones stay at or below -30 dBFS");
        let exe = exe
            .cloned()
            .unwrap_or_else(|| std::env::current_exe().unwrap());
        let mut cmd = Command::new(exe);
        cmd.args(HELPER_ARGS)
            .env(HELPER_ENV, chain)
            .env("YOINK_HELPER_FREQ", freq.to_string())
            .env("YOINK_HELPER_DBFS", dbfs.to_string())
            .env("YOINK_HELPER_SECS", secs.to_string())
            .env_remove(HELPER_DEVICE_ENV)
            .stdin(Stdio::null());
        if let Some(d) = device {
            cmd.env(HELPER_DEVICE_ENV, d);
        }
        if capture {
            cmd.stdout(Stdio::piped());
        } else {
            cmd.stdout(Stdio::null());
        }
        let mut child = cmd.spawn().expect("spawn helper");
        // SAFETY: the job handle is live; the process handle belongs to `child`, which is alive.
        unsafe { AssignProcessToJobObject(self.job, HANDLE(child.as_raw_handle())) }
            .expect("AssignProcessToJobObject");
        if let Some(out) = child.stdout.take() {
            let lines = self.lines.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(out).lines().map_while(Result::ok) {
                    lines.lock().unwrap().push(l);
                }
            });
        }
        let pid = child.id();
        self.children.push(child);
        pid
    }

    fn kill(&mut self, pid: u32) {
        if let Some(pos) = self.children.iter().position(|c| c.id() == pid) {
            let mut c = self.children.swap_remove(pos);
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Values of lines `"<tag> <i64>"`.
    fn values(&self, tag: &str) -> Vec<i64> {
        self.lines
            .lock()
            .unwrap()
            .iter()
            .filter_map(|l| l.strip_prefix(tag)?.trim().parse().ok())
            .collect()
    }
}

impl Drop for Helpers {
    fn drop(&mut self) {
        // SAFETY: the job handle is owned by `self` and live; terminating kills every helper and
        // every process they started.
        let _ = unsafe { TerminateJobObject(self.job, 1) };
        for c in &mut self.children {
            let _ = c.kill();
            let _ = c.wait();
        }
        // SAFETY: closed exactly once.
        let _ = unsafe { CloseHandle(self.job) };
    }
}

/// 100 ns units since boot, now (the unit of WASAPI QPC positions).
fn boot_hns_now() -> i64 {
    let c = QpcClock::new();
    let epoch = (c.epoch_qpc() as i128 * HNS_PER_SEC as i128).div_euclid(c.frequency() as i128);
    c.now() + epoch as i64
}

/// The tone player. Does nothing unless the binary was started as a helper.
#[test]
#[ignore = "hardware"]
fn audio_helper() {
    let Ok(chain) = std::env::var(HELPER_ENV) else {
        return;
    };
    let num = |k: &str, d: f64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let freq = num("YOINK_HELPER_FREQ", 440.0);
    let dbfs = num("YOINK_HELPER_DBFS", -30.0).min(-30.0);
    let secs = num("YOINK_HELPER_SECS", 10.0).min(120.0);
    let mut roles = chain.split(',');
    let role = roles.next().unwrap_or("silent").to_string();
    let rest: Vec<&str> = roles.collect();
    let mut child = None;
    if !rest.is_empty() {
        // Give the test time to put this process into its job before it has children.
        sleep_s(0.3);
        child = Command::new(std::env::current_exe().unwrap())
            .args(HELPER_ARGS)
            .env(HELPER_ENV, rest.join(","))
            .stdin(Stdio::null())
            .spawn()
            .ok();
    }
    match role.as_str() {
        "tone" => render(Sound::Tone, freq, dbfs, secs).expect("render"),
        "burst" => render(Sound::Bursts, freq, dbfs, secs).expect("render"),
        "tone+other" => render(Sound::ToneAndOther, freq, dbfs, secs.min(2.0)).expect("render"),
        _ => sleep_s(secs),
    }
    if let Some(mut c) = child {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// What a helper renders.
#[derive(Clone, Copy, PartialEq)]
enum Sound {
    /// A steady sine.
    Tone,
    /// 20 ms bursts of the sine every 400 ms.
    Bursts,
    /// The sine plus [`other_sound`], standing in for someone's music on the same output.
    ToneAndOther,
}

/// Level of the noise band of [`other_sound`], as the amplitude of a sine of the same power.
const OTHER_NOISE_DBFS: f64 = -46.0;
/// The unrelated sines of [`other_sound`] and their level each.
const OTHER_SINES_HZ: [f64; 3] = [523.0, 1871.0, 2311.0];
const OTHER_SINE_DBFS: f64 = -50.0;

/// A quiet, broadband-ish stand-in for other sound on an output: noise in a band around `freq`
/// (white noise through a band-pass of Q 4, about 300 Hz wide, so it is as strong at the tone's
/// frequency as at its neighbors) at -46 dBFS, plus sines at 523, 1871 and 2311 Hz at -50 dBFS
/// each: every component at or below -45 dBFS, -42.6 dBFS in all. `n` samples (mono, the same
/// on both channels).
fn other_sound(freq: f64, n: usize) -> Vec<f64> {
    const { assert!(OTHER_NOISE_DBFS <= -45.0 && OTHER_SINE_DBFS <= -45.0) };
    // Deterministic white noise (xorshift64*), uniform in [-1, 1).
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut white = || {
        s ^= s >> 12;
        s ^= s << 25;
        s ^= s >> 27;
        (s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    };
    // RBJ band-pass (constant 0 dB peak gain).
    let w0 = 2.0 * std::f64::consts::PI * freq / 48_000.0;
    let alpha = w0.sin() / (2.0 * 4.0);
    let a0 = 1.0 + alpha;
    let (b0, b2, a1, a2) = (
        alpha / a0,
        -alpha / a0,
        -2.0 * w0.cos() / a0,
        (1.0 - alpha) / a0,
    );
    let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
    let mut band: Vec<f64> = (0..n + 4_800)
        .map(|_| {
            let x = white();
            let y = b0 * x + b2 * x2 - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, x, y1, y);
            y
        })
        .skip(4_800)
        .collect();
    let rms = (band.iter().map(|v| v * v).sum::<f64>() / n.max(1) as f64).sqrt();
    let target = 10f64.powf(OTHER_NOISE_DBFS / 20.0) / 2f64.sqrt();
    let a = 10f64.powf(OTHER_SINE_DBFS / 20.0);
    for (i, v) in band.iter_mut().enumerate() {
        *v *= target / rms.max(1e-12);
        for f in OTHER_SINES_HZ {
            *v += a * (2.0 * std::f64::consts::PI * f * i as f64 / 48_000.0).sin();
        }
    }
    band
}

/// Renders a sine (or 20 ms bursts of one every 400 ms, or a sine with [`other_sound`]) for
/// `secs` on the output named by `YOINK_HELPER_DEVICE`, or on the default output.
fn render(sound: Sound, freq: f64, dbfs: f64, secs: f64) -> windows::core::Result<()> {
    let bursts = sound == Sound::Bursts;
    let other = if sound == Sound::ToneAndOther {
        other_sound(freq, ((secs + 0.5) * 48_000.0) as usize)
    } else {
        Vec::new()
    };
    let _com = ComGuard::init_mta().expect("COM");
    let en = enumerator().expect("enumerator");
    let device = std::env::var(HELPER_DEVICE_ENV).ok();
    // SAFETY: plain COM calls on live objects; `fmt` outlives Initialize; buffers returned by
    // GetBuffer are written within the requested frame count before ReleaseBuffer.
    unsafe {
        let dev = match &device {
            Some(id) => en.GetDevice(&windows::core::HSTRING::from(id.as_str()))?,
            None => en.GetDefaultAudioEndpoint(eRender, eConsole)?,
        };
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let fmt = float_format();
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            2_000_000,
            0,
            &fmt,
            None,
        )?;
        let size = client.GetBufferSize()?;
        let rc: IAudioRenderClient = client.GetService()?;
        let ac: IAudioClock = client.GetService()?;
        let cf = ac.GetFrequency()? as f64;
        let amp = 10f64.powf(dbfs / 20.0);
        const FIRST: u64 = 24_000; // first burst after 0.5 s
        const EVERY: u64 = 19_200; // every 400 ms
        const LEN: u64 = 960; // 20 ms
        let sample = |n: u64| -> f32 {
            if bursts {
                if n < FIRST || (n - FIRST) % EVERY >= LEN {
                    return 0.0;
                }
                let k = (n - FIRST) % EVERY;
                (amp * (2.0 * std::f64::consts::PI * freq * k as f64 / 48_000.0).sin()) as f32
            } else {
                let o = other.get(n as usize).copied().unwrap_or(0.0);
                (amp * (2.0 * std::f64::consts::PI * freq * n as f64 / 48_000.0).sin() + o) as f32
            }
        };
        let mut n: u64 = 0;
        let write = |count: u32, n: &mut u64| -> windows::core::Result<()> {
            let p = rc.GetBuffer(count)? as *mut f32;
            for i in 0..count as usize {
                let v = sample(*n + i as u64);
                *p.add(2 * i) = v;
                *p.add(2 * i + 1) = v;
            }
            *n += count as u64;
            rc.ReleaseBuffer(count, 0)
        };
        write(size, &mut n)?;
        client.Start()?;
        println!("PLAYING {}", boot_hns_now());
        let end = Instant::now() + Duration::from_secs_f64(secs);
        let mut next_burst = FIRST;
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
            let pad = client.GetCurrentPadding()?;
            if size > pad {
                write(size - pad, &mut n)?;
            }
            if bursts {
                while next_burst < n {
                    let mut pos = 0u64;
                    let mut qpc = 0u64;
                    ac.GetPosition(&mut pos, Some(&mut qpc))?;
                    let played = pos as f64 / cf;
                    let t = qpc as f64 + (next_burst as f64 / 48_000.0 - played) * 1e7;
                    println!("BURST {}", t as i64);
                    next_burst += EVERY;
                }
            }
        }
        client.Stop()?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "hardware"]
fn hw_devices_and_sessions() {
    let _g = hw_lock();
    let devs = devices::list_capture_devices().expect("list_capture_devices");
    println!(
        "capture devices: {} (default present: {})",
        devs.len(),
        devs.iter().any(|d| d.is_default)
    );
    let s = sessions::list_session_processes().expect("list_session_processes");
    let mut exes: Vec<&str> = s.iter().map(|p| p.exe.as_str()).collect();
    exes.sort_unstable();
    exes.dedup();
    println!(
        "session processes: {} ({} distinct exe names)",
        s.len(),
        exes.len()
    );
    let _com = ComGuard::init_mta().unwrap();
    let en = enumerator().unwrap();
    // SAFETY: plain COM call.
    if let Ok(d) = unsafe { en.GetDefaultAudioEndpoint(eRender, eConsole) } {
        println!(
            "default render endpoint: {}",
            friendly_name(&d).unwrap_or_default()
        );
    }
}

#[test]
#[ignore = "hardware"]
fn hw_mic_blocks_aligned() {
    let _g = hw_lock();
    let have_mic = devices::list_capture_devices()
        .map(|d| d.iter().any(|x| x.is_default))
        .unwrap_or(false);
    let clock = Arc::new(QpcClock::new());
    let col = Collector::new(10);
    let policy = RoutingPolicy {
        mic_enabled: true,
        ..quiet_policy()
    };
    let engine = AudioEngine::start(clock.clone(), policy, Box::new(col.clone())).unwrap();
    sleep_s(3.0);
    let (lag_ms, mic_peak) = {
        let c = col.lock();
        let now = clock.now();
        let lag = (now - c.end(TrackId::Mic)) as f64 / 10_000.0;
        (lag, peak_db(&c.pcm[TrackId::Mic.index()]))
    };
    let stats = engine.stats();
    print_stats(&engine);
    engine.stop();
    let c = col.lock();
    let (k0, n) = check_aligned(&c);
    println!(
        "blocks per track {n} from block {k0}; last block ended {lag_ms:.1} ms before now; \
         mic description '{}' (default mic present: {have_mic}); mic peak {mic_peak:.1} dBFS",
        if have_mic {
            "<endpoint name>"
        } else {
            &stats[2].description
        }
    );
    assert!(n >= 100, "only {n} blocks in 3 s");
    let lag_hns = sample_pts(LAG);
    assert!(lag_ms * 10_000.0 >= lag_hns as f64 - 1.0, "{lag_ms} ms");
    assert!(lag_ms <= (lag_hns as f64 / 10_000.0) + 60.0, "{lag_ms} ms");
    if have_mic {
        assert_eq!(stats[2].feeds, 1, "mic feed open");
    } else {
        println!("no capture device: the Mic track is silence");
        assert!(c.pcm[2].iter().all(|&x| x == 0));
    }
    assert_eq!(c.overflow, 0);
}

/// Starts the engine with `policy` and returns it with its collector.
fn start(policy: RoutingPolicy, secs: usize) -> (Arc<QpcClock>, Collector, AudioEngine) {
    let clock = Arc::new(QpcClock::new());
    let col = Collector::new(secs);
    let engine = AudioEngine::start(clock.clone(), policy, Box::new(col.clone())).unwrap();
    (clock, col, engine)
}

/// Last `secs` seconds of `track`.
fn last(col: &Collector, track: TrackId, secs: f64) -> Vec<i16> {
    let c = col.lock();
    let end = c.end(track);
    c.window(track, end - (secs * HNS_PER_SEC as f64) as Hns, end)
        .to_vec()
}

#[test]
#[ignore = "hardware"]
fn hw_isolation() {
    let _g = hw_lock();
    let mut h = Helpers::new();
    let a = h.spawn(None, "tone", 440.0, -30.0, 40.0, false);
    let b = h.spawn(None, "tone", 1000.0, -30.0, 40.0, false);
    sleep_s(1.0);
    // The process that is not the game is left out (as the recorder's own processes are), so
    // the Game track holds one tone and the other measures the isolation.
    let policy = RoutingPolicy {
        game_pid: Some(a),
        own_pids: vec![b],
        comms_apps: vec![],
        mic_enabled: false,
        ..RoutingPolicy::default()
    };
    let (clock, col, engine) = start(policy.clone(), 30);
    sleep_s(3.5);
    let x = last(&col, TrackId::Game, 2.0);
    let (a440, a1000) = (tone_db(&x, 440.0), tone_db(&x, 1000.0));
    println!("game = A (440 Hz): 440 Hz at {a440:.2} dBFS, 1000 Hz at {a1000:.2} dBFS");
    print_stats(&engine);

    let switch = clock.now();
    engine.set_policy(RoutingPolicy {
        game_pid: Some(b),
        own_pids: vec![a],
        ..policy
    });
    sleep_s(3.0 + 0.15);
    let x = {
        let c = col.lock();
        c.window(
            TrackId::Game,
            switch + HNS_PER_SEC,
            switch + 3 * HNS_PER_SEC,
        )
        .to_vec()
    };
    let (b440, b1000) = (tone_db(&x, 440.0), tone_db(&x, 1000.0));
    println!(
        "game = B (1000 Hz), window 1-3 s after set_policy: 1000 Hz at {b1000:.2} dBFS, \
         440 Hz at {b440:.2} dBFS ({} samples)",
        x.len() / 2
    );
    print_stats(&engine);
    engine.stop();
    drop(h);
    assert!((a440 + 30.0).abs() <= 2.0, "440 Hz level {a440}");
    assert!(a440 - a1000 >= 50.0, "isolation {a440} vs {a1000}");
    assert!((b1000 + 30.0).abs() <= 2.0, "1000 Hz level {b1000}");
    assert!(b1000 - b440 >= 50.0, "isolation {b1000} vs {b440}");
}

#[test]
#[ignore = "hardware"]
fn hw_comms_split() {
    let _g = hw_lock();
    let mut h = Helpers::new();
    h.spawn(None, "tone", 700.0, -30.0, 20.0, false);
    sleep_s(1.0);
    let policy = RoutingPolicy {
        comms_apps: vec![own_exe_name()],
        mic_enabled: false,
        ..RoutingPolicy::default()
    };
    let (_clock, col, engine) = start(policy, 20);
    sleep_s(4.0);
    let comms = tone_db(&last(&col, TrackId::Comms, 2.0), 700.0);
    let game = tone_db(&last(&col, TrackId::Game, 2.0), 700.0);
    let st = engine.stats();
    println!(
        "700 Hz: Comms {comms:.2} dBFS, Game {game:.2} dBFS; comms feeds {}, game feeds {}",
        st[1].feeds, st[0].feeds
    );
    print_stats(&engine);
    engine.stop();
    assert!((comms + 30.0).abs() <= 2.0, "comms level {comms}");
    assert!(comms - game >= 40.0, "tone leaked into Game: {game}");
}

/// Captures process loopback on `pid` directly for `secs` and returns the left channel level of
/// `freq`.
fn capture_direct(pid: u32, freq: f64, secs: f64) -> f64 {
    let _com = ComGuard::init_mta().unwrap();
    let mut cap = Capture::open_process_loopback(pid).expect("process loopback");
    let mut pcm: Vec<i16> = Vec::new();
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
        cap.poll(&mut |pk| match pk.data {
            Some(d) => pcm.extend(d.iter().map(|&x| (x * 32767.0) as i16)),
            None => pcm.extend(std::iter::repeat_n(0i16, 2 * pk.frames)),
        })
        .expect("poll");
    }
    cap.stop();
    let skip = (pcm.len() / 4) & !1;
    tone_db(&pcm[skip..], freq)
}

#[test]
#[ignore = "hardware"]
fn hw_tree_reach() {
    let _g = hw_lock();
    // Tone in the grandchild.
    let mut h = Helpers::new();
    let p = h.spawn(None, "silent,silent,tone", 523.0, -30.0, 10.0, false);
    sleep_s(1.5);
    let g_level = capture_direct(p, 523.0, 2.5);
    // Control: the grandchild really plays (a feed on G itself hears it).
    let table = yoink_win::ProcessTable::snapshot().unwrap();
    let c_pid = table.children(p).first().map(|e| e.pid).expect("child C");
    let g_pid = table
        .children(c_pid)
        .first()
        .map(|e| e.pid)
        .expect("grandchild G");
    let g_self = capture_direct(g_pid, 523.0, 2.0);
    println!("control: feed on G itself hears its tone at {g_self:.1} dBFS");
    assert!((g_self + 30.0).abs() <= 2.0, "grandchild not playing");
    drop(h);
    // Tone in the child.
    let mut h = Helpers::new();
    let p = h.spawn(None, "silent,tone", 523.0, -30.0, 8.0, false);
    sleep_s(1.2);
    let c_level = capture_direct(p, 523.0, 2.5);
    drop(h);
    let g = g_level > -50.0;
    let c = c_level > -50.0;
    println!(
        "feed on P: child's tone {c_level:.1} dBFS (captured: {c}), grandchild's tone \
         {g_level:.1} dBFS (captured: {g})"
    );
    let measured = match (c, g) {
        (true, true) => TreeReach::AllDescendants,
        (true, false) => TreeReach::DirectChildren,
        _ => panic!("process loopback did not capture the child's tone"),
    };
    println!("measured tree reach: {measured:?}; TREE_REACH = {TREE_REACH:?}");
    assert_eq!(
        measured, TREE_REACH,
        "router::TREE_REACH does not match this build"
    );
}

#[test]
#[ignore = "hardware"]
fn hw_level_other_apps() {
    let _g = hw_lock();
    let mut h = Helpers::new();
    // The tone plays in a grandchild of this process: this process holds a render session too
    // (process-loopback capture clients register one), so it gets a feed of its own as an other
    // app that reaches its direct children; the grandchild needs its own feed, and the two must
    // not record the tone twice.
    h.spawn(None, "silent,tone", 600.0, -30.0, 20.0, false);
    sleep_s(1.5);
    let policy = RoutingPolicy {
        mic_enabled: false,
        comms_enabled: false,
        ..RoutingPolicy::default()
    };
    let (_clock, col, engine) = start(policy, 20);
    sleep_s(4.5);
    let lvl = tone_db(&last(&col, TrackId::Game, 2.0), 600.0);
    let routes = engine.routes();
    let recorded = routes.iter().filter(|r| r.1 == Some(TrackId::Game)).count();
    println!(
        "other apps, one helper at -30 dBFS: Game shows 600 Hz at {lvl:.2} dBFS; {} audio \
         processes, {recorded} recorded on Game",
        routes.len()
    );
    print_stats(&engine);
    engine.stop();
    assert!(
        (lvl + 30.0).abs() <= 2.0,
        "level {lvl} (doubled capture would read about -24)"
    );
}

#[test]
#[ignore = "hardware"]
fn hw_timing() {
    let _g = hw_lock();
    let mut h = Helpers::new();
    let pid = h.spawn(None, "burst", 1000.0, -30.0, 9.0, true);
    let policy = RoutingPolicy {
        game_pid: Some(pid),
        mic_enabled: false,
        comms_enabled: false,
        ..RoutingPolicy::default()
    };
    let (clock, col, engine) = start(policy, 20);
    let t_start = clock.now();
    sleep_s(8.0);
    print_stats(&engine);
    let untrusted = engine.stats()[0].untrusted_stamps;
    engine.stop();
    h_stdout_wait(&h);
    let bursts: Vec<Hns> = h
        .values("BURST ")
        .into_iter()
        .map(|b| clock.boot_hns_to_hns(b))
        .collect();
    let c = col.lock();
    let end = c.end(TrackId::Game);
    let mut offsets = Vec::new();
    let mut missing = 0;
    for &t in &bursts {
        if t < t_start + 15 * HNS_PER_SEC / 10 || t > end - 2 * HNS_PER_SEC / 10 {
            continue;
        }
        let from = t - HNS_PER_SEC / 10;
        let x = c.window(TrackId::Game, from, t + HNS_PER_SEC / 10);
        match x.chunks(2).position(|f| (f[0] as i32).abs() > 300) {
            Some(i) => offsets.push((sample_pts(i as i64) + from - t) as f64 / 10_000.0),
            None => missing += 1,
        }
    }
    let list: Vec<String> = offsets.iter().map(|o| format!("{o:+.1}")).collect();
    println!(
        "burst onset in Game minus the helper's predicted play time (ms): [{}]; {missing} not \
         found; untrusted stamps {untrusted}",
        list.join(", ")
    );
    assert!(!offsets.is_empty(), "no bursts analyzed");
    assert_eq!(missing, 0);
    for o in &offsets {
        assert!(o.abs() <= 30.0, "burst offset {o} ms");
    }
}

/// The current thread's cycle rate, measured over a 300 ms busy loop.
fn cycles_per_second() -> f64 {
    use windows::Win32::System::Threading::GetCurrentThread;
    use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
    let cyc = || {
        let mut c = 0u64;
        // SAFETY: pseudo handle of the current thread; `c` is a writable local.
        let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
        c
    };
    let (c0, t0) = (cyc(), Instant::now());
    let mut x = 0u64;
    while t0.elapsed() < Duration::from_millis(300) {
        x = std::hint::black_box(x.wrapping_add(1));
    }
    (cyc() - c0) as f64 / t0.elapsed().as_secs_f64()
}

/// Gives the stdout reader threads a moment to collect the last lines.
fn h_stdout_wait(_h: &Helpers) {
    sleep_s(0.2);
}

#[test]
#[ignore = "hardware"]
fn hw_cost() {
    let _g = hw_lock();
    let mut h = Helpers::new();
    let pid = h.spawn(None, "tone", 440.0, -30.0, 30.0, false);
    sleep_s(0.5);
    let policy = RoutingPolicy {
        game_pid: Some(pid),
        mic_enabled: true,
        comms_enabled: false,
        ..RoutingPolicy::default()
    };
    let (_clock, _col, engine) = start(policy, 25);
    sleep_s(10.0);
    let t1 = engine.thread_times();
    let a1 = AUDIO_ALLOCS.load(Ordering::Relaxed);
    let w1 = Instant::now();
    sleep_s(10.0);
    let t2 = engine.thread_times();
    let a2 = AUDIO_ALLOCS.load(Ordering::Relaxed);
    let wall = w1.elapsed().as_secs_f64() * 1e7;
    print_stats(&engine);
    engine.stop();
    let hz = cycles_per_second();
    let audio_q = (t2.audio - t1.audio) as f64 / wall * 100.0;
    let sup_q = (t2.supervisor - t1.supervisor) as f64 / wall * 100.0;
    let audio = (t2.audio_cycles - t1.audio_cycles) as f64 / hz / (wall / 1e7) * 100.0;
    let sup = (t2.supervisor_cycles - t1.supervisor_cycles) as f64 / hz / (wall / 1e7) * 100.0;
    println!(
        "last 10 s, from cycle counts ({:.2} GHz): audio thread {audio:.3} % of one core, \
         supervisor {sup:.3} %; from GetThreadTimes (15.6 ms quanta): audio {audio_q:.3} %, \
         supervisor {sup_q:.3} %; allocations on the audio thread: {} in the last 10 s ({a2} \
         since the start of the test binary)",
        hz / 1e9,
        a2 - a1
    );
    assert_eq!(
        a2 - a1,
        0,
        "allocations on the audio thread in steady state"
    );
    assert!(audio < 2.0, "audio thread {audio} %");
}

#[test]
#[ignore = "hardware"]
fn hw_lifecycle() {
    let _g = hw_lock();
    // 1. Start and stop five times.
    for i in 0..5 {
        let col = Collector::new(5);
        let engine = AudioEngine::start(
            Arc::new(QpcClock::new()),
            RoutingPolicy {
                mic_enabled: true,
                ..RoutingPolicy::default()
            },
            Box::new(col.clone()),
        )
        .unwrap();
        let got = wait_until(Duration::from_secs(3), || {
            col.lock().pts.iter().all(|p| !p.is_empty())
        });
        let t1 = Instant::now();
        engine.stop();
        println!(
            "cycle {i}: first blocks after {:?}, stop took {:?}",
            got,
            t1.elapsed()
        );
        assert!(got.is_some());
        check_aligned(&col.lock());
    }

    // 2. Kill a helper while its feed is open. The helper runs as a copy of this binary with
    // its own exe name, so it is a comms root and the only process on the Comms track.
    let exe = std::env::current_exe().unwrap();
    let copy = exe.with_file_name("yoink-tone-helper.exe");
    std::fs::copy(&exe, &copy).expect("copy helper exe");
    let mut h = Helpers::new();
    let pid = h.spawn(Some(&copy), "tone", 800.0, -30.0, 30.0, false);
    sleep_s(0.5);
    let policy = RoutingPolicy {
        comms_apps: vec!["yoink-tone-helper.exe".into()],
        game_enabled: false,
        mic_enabled: false,
        ..RoutingPolicy::default()
    };
    let (clock, col, engine) = start(policy, 30);
    let open = wait_until(Duration::from_secs(5), || engine.stats()[1].feeds == 1);
    assert!(open.is_some(), "comms feed never opened");
    sleep_s(2.0);
    let before = tone_db(&last(&col, TrackId::Comms, 1.0), 800.0);
    let killed_at = clock.now();
    h.kill(pid);
    let gone = wait_until(Duration::from_secs(8), || engine.stats()[1].feeds == 0);
    sleep_s(0.5);
    let after = {
        let c = col.lock();
        let end = c.end(TrackId::Comms);
        peak_db(c.window(TrackId::Comms, killed_at + HNS_PER_SEC / 2, end))
    };
    let st = engine.stats();
    println!(
        "helper killed: tone before {before:.1} dBFS; feed gone after {gone:?}; Comms peak \
         after the kill {after:.1} dBFS; description '{}'",
        st[1].description
    );
    let blocks_before = col.lock().pts[1].len();
    sleep_s(0.5);
    assert!(col.lock().pts[1].len() > blocks_before, "engine stopped");
    engine.stop();
    drop(h);
    let _ = std::fs::remove_file(&copy);
    assert!((before + 30.0).abs() <= 2.0, "{before}");
    assert!(gone.is_some(), "feed still open");
    assert_eq!(after, -120.0, "Comms not silent after the kill");

    // 3. A helper started after the engine, as an other app, is picked up.
    let policy = RoutingPolicy {
        comms_enabled: false,
        mic_enabled: false,
        ..RoutingPolicy::default()
    };
    let (clock, col, engine) = start(policy, 30);
    sleep_s(2.5);
    let mut h = Helpers::new();
    // A grandchild, so that the feed this process gets on itself (see hw_level_other_apps) does
    // not reach it and the new-session path is what is measured.
    h.spawn(None, "silent,tone", 880.0, -30.0, 15.0, true);
    let found = wait_until(Duration::from_secs(8), || {
        let c = col.lock();
        let end = c.end(TrackId::Game);
        let x = c.window(TrackId::Game, end - sample_pts(4096), end);
        tone_db(x, 880.0) > -36.0
    });
    sleep_s(0.3);
    let started = h.values("PLAYING ");
    let first_sound = started.first().map(|&b| clock.boot_hns_to_hns(b));
    // Find when the tone first appears in the track, block by block.
    let c = col.lock();
    let t = TrackId::Game.index();
    let appear = c.pts[t].iter().enumerate().find_map(|(j, &p)| {
        let x = &c.pcm[t][2048 * j..2048 * (j + 1)];
        (tone_db(x, 880.0) > -40.0).then_some(p)
    });
    let latency = match (first_sound, appear) {
        (Some(s), Some(a)) => Some((a - s) as f64 / 1e7),
        _ => None,
    };
    println!(
        "new app picked up: detected {found:?} after spawn; tone in the track {latency:?} s after \
         its first sound"
    );
    drop(c);
    print_stats(&engine);
    engine.stop();
    drop(h);
    assert!(found.is_some(), "new helper never recorded");
    assert!(latency.is_some_and(|l| l <= 4.0), "{latency:?}");
}

// ---------------------------------------------------------------------------------------------
// Device mode: endpoint loopback on an output (D-50)
// ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "hardware"]
fn hw_endpoint_render_devices() {
    let _g = hw_lock();
    let devs = devices::list_render_devices().expect("list_render_devices");
    for d in &devs {
        println!(
            "output: \"{}\"{}",
            d.name,
            if d.is_default { " (default)" } else { "" }
        );
    }
    assert!(!devs.is_empty(), "no active output");
    assert_eq!(
        devs.iter().filter(|d| d.is_default).count(),
        1,
        "exactly one default output"
    );
    assert!(devs[0].is_default, "the default comes first");
    let mut ids: Vec<&str> = devs.iter().map(|d| d.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), devs.len(), "ids are unique");
    assert!(devs.iter().all(|d| !d.name.is_empty()));
    // The supervisor's scan sees the same outputs and the same default.
    let _com = ComGuard::init_mta().unwrap();
    let mut sc = sessions::SessionScanner::new().unwrap();
    sc.scan(true).unwrap();
    let outs = sc.outputs();
    let mut scanned: Vec<&str> = outs.active.iter().map(|e| e.id.as_str()).collect();
    scanned.sort_unstable();
    assert_eq!(scanned, ids);
    assert_eq!(outs.default_id.as_deref(), Some(devs[0].id.as_str()));
    for e in &outs.active {
        let d = devs.iter().find(|d| d.id == e.id).unwrap();
        assert_eq!(d.name, e.name);
    }
    println!(
        "{} active outputs, one default; the scan agrees",
        devs.len()
    );
}

/// Whether every active output accepts endpoint loopback with the 48 kHz stereo float format
/// and `AUTOCONVERTPCM` (the measurement that decides whether a mix-format fallback is needed).
/// Opens and stops a client on each output; no audio is read.
#[test]
#[ignore = "hardware"]
fn hw_endpoint_format() {
    let _g = hw_lock();
    let devs = devices::list_render_devices().expect("list_render_devices");
    let _com = ComGuard::init_mta().unwrap();
    let en = enumerator().unwrap();
    let mut refused = Vec::new();
    for d in &devs {
        // SAFETY: plain COM calls on live objects; the mix format is freed once.
        let mix = unsafe {
            let dev = en
                .GetDevice(&windows::core::HSTRING::from(d.id.as_str()))
                .unwrap();
            let c: IAudioClient = dev.Activate(CLSCTX_ALL, None).unwrap();
            let p = c.GetMixFormat().unwrap();
            let m = (*p).nChannels;
            let r = (*p).nSamplesPerSec;
            let b = (*p).wBitsPerSample;
            windows::Win32::System::Com::CoTaskMemFree(Some(p as *const _));
            (m, r, b)
        };
        // SAFETY: plain COM call on a live enumerator.
        let dev = unsafe { en.GetDevice(&windows::core::HSTRING::from(d.id.as_str())) }.unwrap();
        let r = Capture::open_endpoint_loopback(&dev);
        println!(
            "output \"{}\" (mix format {} ch, {} Hz, {} bit): endpoint loopback at 48 kHz stereo \
             float with AUTOCONVERTPCM {}",
            d.name,
            mix.0,
            mix.1,
            mix.2,
            match &r {
                Ok(_) => "accepted".to_string(),
                Err(e) => format!("REFUSED: {e}"),
            }
        );
        match r {
            Ok(c) => c.stop(),
            Err(e) => refused.push(format!("{}: {e}", d.name)),
        }
    }
    assert!(refused.is_empty(), "refused: {refused:?}");
}

/// The driver part of an output's name: the text in its last parentheses
/// ("Voice chat (Elgato Virtual Audio)" -> "Elgato Virtual Audio").
fn driver_of(name: &str) -> &str {
    match (name.rfind('('), name.rfind(')')) {
        (Some(a), Some(b)) if b > a => &name[a + 1..b],
        _ => "",
    }
}

/// The pair of outputs (A, B) for the isolation tests. Rule: A is the default output; B is
/// another output of the same driver as A (the text in the last parentheses of the name),
/// preferring one whose name contains "chat". Outputs of one virtual driver are separate
/// endpoints that an audio router (Wave Link, Sonar) reads one by one, so a tone on one must not
/// appear on another; a physical output, by contrast, may carry the router's monitor mix of the
/// virtual outputs by design, so a (virtual, physical) pair is not independent. Without a
/// same-driver sibling of the default, B is the first other output.
fn isolation_pair(
    devs: &[devices::RenderDevice],
) -> Option<(&devices::RenderDevice, &devices::RenderDevice)> {
    let a = devs.iter().find(|d| d.is_default)?;
    let others: Vec<&devices::RenderDevice> = devs.iter().filter(|d| d.id != a.id).collect();
    let drv = driver_of(&a.name);
    let siblings: Vec<&devices::RenderDevice> = others
        .iter()
        .copied()
        .filter(|d| !drv.is_empty() && driver_of(&d.name) == drv)
        .collect();
    let b = siblings
        .iter()
        .find(|d| d.name.to_lowercase().contains("chat"))
        .or(siblings.first())
        .or(others.first())?;
    Some((a, *b))
}

/// Waits for the helper's `PLAYING <boot hns>` line and returns it on the engine's clock.
fn playing_at(h: &Helpers, clock: &QpcClock) -> Hns {
    let t = wait_until(Duration::from_secs(5), || !h.values("PLAYING ").is_empty());
    assert!(t.is_some(), "the helper never started playing");
    clock.boot_hns_to_hns(h.values("PLAYING ")[0])
}

/// `s` seconds after `t0`.
fn at(t0: Hns, s: f64) -> Hns {
    t0 + (s * HNS_PER_SEC as f64) as Hns
}

/// Expected level of every test tone.
const TONE_DBFS: f64 = -30.0;
/// Length of every test tone, s.
const TONE_S: f64 = 2.0;
/// Starts and ends (s after the helper's start) of the reading windows wholly inside the tone,
/// with 0.25 s to spare at either end for its onset (within +-100 ms) and end.
const INSIDE: (f64, f64) = (0.25, 1.75);
/// The same for the windows without the tone, before and after it.
const BEFORE: (f64, f64) = (-1.0, -0.25);
const AFTER: (f64, f64) = (2.25, 3.25);
/// Wait before another try when the other sound was too strong.
const RETRY_WAIT_S: f64 = 3.0;

/// Starts of the 0.5 s windows, in steps of 0.1 s, that lie wholly in `span`.
fn starts(span: (f64, f64)) -> Vec<f64> {
    let win = tone_check::WINDOW as f64 / 48_000.0;
    let step = tone_check::STEP as f64 / 48_000.0;
    (0..)
        .map(|k| span.0 + k as f64 * step)
        .take_while(|s| s + win <= span.1 + 1e-9)
        .collect()
}

/// Levels of `freq` and of its neighbors in the 0.5 s window of `track` from `from`; `None`
/// when that window was not wholly collected.
fn window_levels(c: &Collected, track: TrackId, from: Hns, freq: f64) -> Option<(f64, f64)> {
    let t = track.index();
    let s0 = pts_to_sample(*c.pts[t].first()?);
    let a = usize::try_from(pts_to_sample(from) - s0).ok()?;
    let x = c.pcm[t].get(2 * a..2 * (a + tone_check::WINDOW))?;
    let s = |i: usize| x[2 * i] as f64 / 32767.0;
    Some((
        tone_check::level_db(tone_check::WINDOW, s, freq),
        tone_check::neighbors_db(tone_check::WINDOW, s, freq),
    ))
}

/// What one track shows of one tone.
struct Readings {
    /// Median level of the tone's frequency over the windows inside the tone.
    tone_db: f64,
    /// Lowest and highest of those.
    spread: (f64, f64),
    /// Number of windows inside and without the tone.
    windows: (usize, usize),
    interference: Interference,
}

/// Reads `track` around the tone at `freq` that the helper started at `t0`.
fn read(col: &Collector, track: TrackId, t0: Hns, freq: f64) -> Readings {
    let c = col.lock();
    let (mut inside, mut around) = (Vec::new(), Vec::new());
    for s in starts(INSIDE) {
        let (l, n) = window_levels(&c, track, at(t0, s), freq)
            .unwrap_or_else(|| panic!("{} track: window at {s:.2} s not collected", track.name()));
        inside.push(l);
        around.push(n);
    }
    let without: Vec<f64> = starts(BEFORE)
        .into_iter()
        .chain(starts(AFTER))
        .map(|s| {
            window_levels(&c, track, at(t0, s), freq)
                .unwrap_or_else(|| {
                    panic!("{} track: window at {s:.2} s not collected", track.name())
                })
                .0
        })
        .collect();
    Readings {
        tone_db: tone_check::median(&inside),
        spread: (
            inside.iter().copied().fold(200.0, f64::min),
            tone_check::max(&inside),
        ),
        windows: (inside.len(), without.len()),
        interference: Interference {
            neighbors_db: tone_check::max(&around),
            without_tone_db: tone_check::max(&without),
        },
    }
}

/// Waits until `tracks` hold everything [`read`] needs of the tone started at `t0`.
fn wait_for_after(col: &Collector, tracks: &[TrackId], t0: Hns) {
    let end = at(t0, AFTER.1 + 0.05);
    let ok = wait_until(Duration::from_secs(8), || {
        let c = col.lock();
        tracks.iter().all(|&t| c.end(t) >= end)
    });
    assert!(ok.is_some(), "the tracks stopped filling");
}

impl std::fmt::Display for Readings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let i = &self.interference;
        write!(
            f,
            "{:.2} dBFS (median of {} windows of 0.5 s, {:.2} to {:.2}); other sound: \
             neighbors up to {:.1}, without the tone up to {:.1} ({} windows), estimate {:.1} \
             dBFS{}",
            self.tone_db,
            self.windows.0,
            self.spread.0,
            self.spread.1,
            i.neighbors_db,
            i.without_tone_db,
            self.windows.1,
            i.level_db(),
            if i.quiet(TONE_DBFS) { " (quiet)" } else { "" }
        )
    }
}

/// Time of the tone's onset in `track` relative to `t0`, in ms: the start of the first 10 ms
/// step whose next 20 ms hold `freq` above -40 dBFS, searched from 300 ms before `t0`.
fn onset_ms(col: &Collector, track: TrackId, t0: Hns, freq: f64) -> Option<f64> {
    let c = col.lock();
    let step = HNS_PER_SEC / 100;
    (-30..100).find_map(|k| {
        let from = t0 + k * step;
        (tone_db(c.window(track, from, from + 2 * step), freq) > -40.0)
            .then_some((from - t0) as f64 / 10_000.0)
    })
}

/// Highest level of `freq` in the 20 ms windows (10 ms steps) of `track` from `from` to `to`
/// seconds after `t0`: what the onset search would see of other sound.
fn short_max(col: &Collector, track: TrackId, t0: Hns, from: f64, to: f64, freq: f64) -> f64 {
    let c = col.lock();
    let step = HNS_PER_SEC / 100;
    let (a, b) = ((from * 100.0) as i64, (to * 100.0) as i64 - 2);
    (a..=b)
        .map(|k| tone_db(c.window(track, t0 + k * step, t0 + (k + 2) * step), freq))
        .fold(-200.0, f64::max)
}

/// The onset check: the tone appears within 100 ms of the helper's start. The search (20 ms
/// windows above -40 dBFS) only means something when other sound before the tone stays 6 dB
/// under its threshold; on a quiet output, sound there is the tone itself, too early.
fn judge_onset(onset: Option<f64>, before_db: f64, quiet: bool) -> Verdict {
    const LIMIT: f64 = -46.0;
    if before_db >= LIMIT {
        return if quiet {
            Verdict::Fail(format!(
                "the tone's frequency at {before_db:.1} dBFS before the tone was played"
            ))
        } else {
            Verdict::NotJudgeable(format!(
                "other sound at {before_db:.1} dBFS in 20 ms windows before the tone, above \
                 {LIMIT} dBFS"
            ))
        };
    }
    match onset {
        Some(o) if o.abs() <= 100.0 => Verdict::Pass(o),
        Some(o) => Verdict::Fail(format!("onset {o} ms")),
        None => Verdict::Fail("tone onset not found".into()),
    }
}

/// A tone (and with `with_other`, the helper's stand-in for someone's music, see
/// [`other_sound`]) on the default output, recorded by Game in device mode: level, onset and
/// time stamps.
fn endpoint_default_level(with_other: bool) {
    const FREQ: f64 = 1187.0;
    let devs = devices::list_render_devices().expect("list_render_devices");
    let def = devs
        .iter()
        .find(|d| d.is_default)
        .expect("a default output");
    let policy = RoutingPolicy {
        game_device: Some(crate::OutputDevice::Default),
        comms_enabled: false,
        mic_enabled: false,
        ..RoutingPolicy::default()
    };
    let (clock, col, engine) = start(policy, 45);
    let open = wait_until(Duration::from_secs(5), || engine.stats()[0].feeds == 1);
    let desc = engine.stats()[0].description.clone();
    println!(
        "Game in device mode on the default output: feed open after {open:?}, description \
         \"{desc}\""
    );
    assert!(open.is_some(), "the endpoint feed never opened");
    assert_eq!(desc, def.name);
    sleep_s(1.5);
    let role = if with_other { "tone+other" } else { "tone" };
    let mut checks = tone_check::Checks::new(&["level", "onset"]);
    for attempt in 1..=tone_check::MAX_TRIES {
        if attempt > 1 {
            sleep_s(RETRY_WAIT_S);
        }
        let mut h = Helpers::new();
        h.spawn_on(Some(&def.id), None, role, FREQ, TONE_DBFS, TONE_S, true);
        let t0 = playing_at(&h, &clock);
        wait_for_after(&col, &[TrackId::Game], t0);
        drop(h);
        let r = read(&col, TrackId::Game, t0, FREQ);
        let onset = onset_ms(&col, TrackId::Game, t0, FREQ);
        let before = short_max(&col, TrackId::Game, t0, -1.0, -0.15, FREQ);
        let quiet = r.interference.quiet(TONE_DBFS);
        let level = tone_check::judge_level(TONE_DBFS, r.tone_db, &r.interference, 0.5);
        let on = judge_onset(onset, before, quiet);
        println!(
            "try {attempt}: tone at -30.00 dBFS{} on \"{}\": captured {r}; level check {level:?}; \
             onset {onset:?} ms after the helper's start (20 ms windows before it up to \
             {before:.1} dBFS): {on:?}",
            if with_other {
                " with the helper's other sound (-42.6 dBFS)"
            } else {
                ""
            },
            def.name
        );
        if with_other {
            assert!(
                !quiet,
                "the helper's other sound is not in the neighbor readings"
            );
        }
        if quiet {
            // Nothing else on the output: the tone stands 20 dB above what came before it.
            assert!(
                r.tone_db - r.interference.without_tone_db >= 20.0,
                "the tone's frequency without the tone: {}",
                r.interference.without_tone_db
            );
        }
        checks.record("level", &level);
        checks.record("onset", &on);
        if checks.done() {
            break;
        }
    }
    checks.finish();
    let st = engine.stats();
    print_stats(&engine);
    engine.stop();
    println!("untrusted stamps {}", st[0].untrusted_stamps);
    assert_eq!(st[0].untrusted_stamps, 0, "untrusted time stamps");
}

#[test]
#[ignore = "hardware"]
fn hw_endpoint_default_level() {
    let _g = hw_lock();
    endpoint_default_level(false);
}

/// [`hw_endpoint_default_level`] with other sound on the output that the test plays itself, so
/// the path for an output in use runs whatever the person at the machine is listening to.
#[test]
#[ignore = "hardware"]
fn hw_endpoint_default_level_other_sound() {
    let _g = hw_lock();
    endpoint_default_level(true);
}

#[test]
#[ignore = "hardware"]
fn hw_endpoint_isolation() {
    let _g = hw_lock();
    const FREQ: f64 = 1433.0;
    let devs = devices::list_render_devices().expect("list_render_devices");
    let names: Vec<&str> = devs.iter().map(|d| d.name.as_str()).collect();
    println!("outputs: {names:?}");
    if devs.len() < 2 {
        println!("SKIPPED: only one active output; isolation needs two");
        return;
    }
    let (a, b) = isolation_pair(&devs).expect("a default output");
    println!(
        "pair: A = \"{}\" (Game), B = \"{}\" (Comms)",
        a.name, b.name
    );
    let policy = RoutingPolicy {
        game_device: Some(crate::OutputDevice::Id(a.id.clone())),
        comms_device: Some(crate::OutputDevice::Id(b.id.clone())),
        mic_enabled: false,
        ..RoutingPolicy::default()
    };
    let (clock, col, engine) = start(policy, 45);
    let open = wait_until(Duration::from_secs(5), || {
        let s = engine.stats();
        s[0].feeds == 1 && s[1].feeds == 1
    });
    assert!(open.is_some(), "endpoint feeds never opened");
    let st = engine.stats();
    assert_eq!(st[0].description, a.name);
    assert_eq!(st[1].description, b.name);
    sleep_s(1.5);
    let mut checks = tone_check::Checks::new(&["level on B", "isolation of A"]);
    for attempt in 1..=tone_check::MAX_TRIES {
        if attempt > 1 {
            sleep_s(RETRY_WAIT_S);
        }
        let mut h = Helpers::new();
        h.spawn_on(Some(&b.id), None, "tone", FREQ, TONE_DBFS, TONE_S, true);
        let t0 = playing_at(&h, &clock);
        wait_for_after(&col, &[TrackId::Game, TrackId::Comms], t0);
        drop(h);
        let on_b = read(&col, TrackId::Comms, t0, FREQ);
        let on_a = read(&col, TrackId::Game, t0, FREQ);
        let level = tone_check::judge_level(TONE_DBFS, on_b.tone_db, &on_b.interference, 0.5);
        let iso = tone_check::judge_isolation(TONE_DBFS, on_a.tone_db, &on_a.interference, 60.0);
        println!(
            "try {attempt}: tone at -30 dBFS on B: feed on B {on_b}; level check {level:?}. Feed \
             on A at {FREQ} Hz: {on_a}; {:.1} dB below the tone; isolation check (60 dB, or \
             within {} dB of A's own sound) {iso:?}",
            TONE_DBFS - on_a.tone_db,
            tone_check::ISOLATION_MARGIN_DB
        );
        checks.record("level on B", &level);
        checks.record("isolation of A", &iso);
        if checks.done() {
            break;
        }
    }
    checks.finish();
    print_stats(&engine);
    engine.stop();
}

#[test]
#[ignore = "hardware"]
fn hw_endpoint_cost() {
    let _g = hw_lock();
    // The cost of resolving the default output, as the supervisor does on every plan.
    {
        let _com = ComGuard::init_mta().unwrap();
        let mut sc = sessions::SessionScanner::new().unwrap();
        sc.scan(true).unwrap();
        let en = enumerator().unwrap();
        let n = 200;
        let t = Instant::now();
        for _ in 0..n {
            // SAFETY: plain COM calls on a live enumerator.
            let d = unsafe { en.GetDefaultAudioEndpoint(eRender, eConsole) }.unwrap();
            let _ = crate::com::device_id(&d).unwrap();
        }
        let resolve_us = t.elapsed().as_secs_f64() / n as f64 * 1e6;
        let mut scan_ms = [0.0; 2];
        for (i, with_default) in [false, true].into_iter().enumerate() {
            let t = Instant::now();
            for _ in 0..20 {
                sc.scan(with_default).unwrap();
            }
            scan_ms[i] = t.elapsed().as_secs_f64() / 20.0 * 1e3;
        }
        println!(
            "default output lookup: {resolve_us:.1} us; session and output scan (every 2 s on the \
             supervisor thread): {:.2} ms without the default lookup, {:.2} ms with it",
            scan_ms[0], scan_ms[1]
        );
    }
    let policy = RoutingPolicy {
        game_device: Some(crate::OutputDevice::Default),
        comms_enabled: false,
        mic_enabled: false,
        ..RoutingPolicy::default()
    };
    let (_clock, _col, engine) = start(policy, 25);
    let open = wait_until(Duration::from_secs(5), || engine.stats()[0].feeds == 1);
    assert!(open.is_some(), "the endpoint feed never opened");
    sleep_s(5.0);
    let t1 = engine.thread_times();
    let a1 = AUDIO_ALLOCS.load(Ordering::Relaxed);
    let w1 = Instant::now();
    sleep_s(10.0);
    let t2 = engine.thread_times();
    let a2 = AUDIO_ALLOCS.load(Ordering::Relaxed);
    let wall = w1.elapsed().as_secs_f64();
    print_stats(&engine);
    engine.stop();
    let hz = cycles_per_second();
    let audio = (t2.audio_cycles - t1.audio_cycles) as f64 / hz / wall * 100.0;
    let sup = (t2.supervisor_cycles - t1.supervisor_cycles) as f64 / hz / wall * 100.0;
    println!(
        "one endpoint feed on the default output, last 10 s ({:.2} GHz): audio thread {audio:.3} \
         % of one core, supervisor {sup:.3} %; allocations on the audio thread: {}",
        hz / 1e9,
        a2 - a1
    );
    assert_eq!(
        a2 - a1,
        0,
        "allocations on the audio thread in steady state"
    );
    assert!(audio < 2.0, "audio thread {audio} %");
}
