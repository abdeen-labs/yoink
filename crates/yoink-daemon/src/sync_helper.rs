// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! `selftest-sync-helper`: the process that `selftest sync` records as the game. It shows a black
//! 160 x 160 window 64 px from the top-left corner of the primary display, keeps a shared-mode
//! WASAPI render stream running with silence, and on `go` produces the events: the window turns
//! white for 100 ms and a 20 ms click is queued. For each event it reports when the flash was
//! presented (DWM vblank after `DwmFlush`) and when the click's first sample reached the device
//! (stream position and `IAudioClock::GetPosition`), both as raw QPC ticks (protocol in
//! [`crate::sync_proto`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioClock, IAudioRenderClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use yoink_media::HNS_PER_SEC;
use yoink_win::ComGuard;

use crate::helper_window::{self, HelperWindow, Stdin};
use crate::sync_proto::{
    self, CLICK_RATE, EVENT_SPACING, FLASH_LENGTH, FlashSource, GO, HelperLine, LEAD_IN,
    WINDOW_OFFSET, WINDOW_SIZE,
};

/// Requested render buffer (100 ms): written every 5 ms, so it never runs dry.
const RENDER_BUFFER_HNS: i64 = 1_000_000;
/// Render thread period.
const RENDER_PERIOD: Duration = Duration::from_millis(5);
/// Position readings averaged for one click time.
const CLICK_READINGS: usize = 5;
/// Longest wait for `go`.
const GO_TIMEOUT: Duration = Duration::from_secs(60);
/// A vblank more than this far before `DwmFlush` returned is not trusted.
const VBLANK_MAX_AGE_TICKS_S: f64 = 0.1;

/// Raw QPC now.
fn qpc_now() -> i64 {
    let mut t = 0i64;
    // SAFETY: `t` is a writable i64; the call cannot fail on Windows 11.
    let _ = unsafe { QueryPerformanceCounter(&mut t) };
    t
}

/// QPC frequency.
fn qpc_freq() -> i64 {
    let mut f = 0i64;
    // SAFETY: `f` is a writable i64; the call cannot fail on Windows 11.
    let _ = unsafe { QueryPerformanceFrequency(&mut f) };
    f.max(1)
}

/// 100 ns units since boot (WASAPI's QPC positions) to raw QPC ticks.
pub fn boot_hns_to_ticks(hns: f64, freq: i64) -> i64 {
    (hns * freq as f64 / HNS_PER_SEC as f64).round() as i64
}

/// The device-arrival time of stream frame `frame`, in 100 ns since boot, from one clock
/// reading: `pos` played at `qpc_hns`, positions counted at `pos_freq` per second.
pub fn predict_play_hns(frame: u64, pos: u64, pos_freq: f64, qpc_hns: u64) -> f64 {
    qpc_hns as f64 + (frame as f64 / CLICK_RATE as f64 - pos as f64 / pos_freq) * HNS_PER_SEC as f64
}

/// The flash time after a repaint: waits for the composition with `DwmFlush` and takes the
/// vblank time; falls back to QPC after `DwmFlush` when the timing information is unusable.
fn flash_time(freq: i64) -> (i64, FlashSource) {
    // SAFETY: plain call; blocks until the next present.
    let flushed = unsafe { DwmFlush() }.is_ok();
    let after = qpc_now();
    let mut info = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is writable with cbSize set; a null HWND asks for the desktop's timing, the
    // only form Windows 8.1 and later accept.
    let ok = unsafe { DwmGetCompositionTimingInfo(Default::default(), &mut info) }.is_ok();
    let vblank = info.qpcVBlank as i64;
    let max_age = (VBLANK_MAX_AGE_TICKS_S * freq as f64) as i64;
    if flushed && ok && vblank > 0 && vblank <= after + max_age && after - vblank <= max_age {
        (vblank, FlashSource::VBlank)
    } else {
        (after, FlashSource::Flush)
    }
}

/// The render thread: silence, and a click when asked.
struct Render {
    stop: Arc<AtomicBool>,
    request: Sender<()>,
    clicks: Receiver<Result<i64, String>>,
    thread: Option<JoinHandle<()>>,
}

impl Render {
    /// Opens the default render device and starts the stream; returns once it runs.
    fn start() -> Result<Render, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (req_tx, req_rx) = channel::<()>();
        let (click_tx, click_rx) = channel::<Result<i64, String>>();
        let (ready_tx, ready_rx) = channel::<Result<(), String>>();
        let s = stop.clone();
        let thread = std::thread::Builder::new()
            .name("helper-render".into())
            .spawn(move || {
                if let Err(e) = render_main(&s, &req_rx, &click_tx, &ready_tx) {
                    let _ = ready_tx.send(Err(e.clone()));
                    let _ = click_tx.send(Err(e));
                }
            })
            .map_err(|e| format!("render thread: {e}"))?;
        let mut r = Render {
            stop,
            request: req_tx,
            clicks: click_rx,
            thread: Some(thread),
        };
        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(r),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                r.stop_now();
                Err("the render stream did not start within 10 s".into())
            }
        }
    }

    fn stop_now(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        self.stop_now();
    }
}

fn render_main(
    stop: &AtomicBool,
    requests: &Receiver<()>,
    clicks: &Sender<Result<i64, String>>,
    ready: &Sender<Result<(), String>>,
) -> Result<(), String> {
    let _com = ComGuard::init_mta().map_err(|e| format!("COM: {e}"))?;
    let freq = qpc_freq();
    let err = |what: &str| {
        let what = what.to_owned();
        move |e: windows::core::Error| format!("{what}: {e}")
    };
    // 48 kHz stereo float; the audio engine converts to the device format.
    let fmt = WAVEFORMATEX {
        wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
        nChannels: 2,
        nSamplesPerSec: CLICK_RATE,
        nAvgBytesPerSec: CLICK_RATE * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    // SAFETY: plain COM calls on live objects created here (COM is initialized on this thread);
    // `fmt` outlives Initialize; every buffer from GetBuffer is written within the requested
    // frame count (2 floats per frame) before ReleaseBuffer.
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(err("MMDeviceEnumerator"))?;
        let dev = en
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(err("GetDefaultAudioEndpoint"))?;
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(err("Activate"))?;
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                RENDER_BUFFER_HNS,
                0,
                &fmt,
                None,
            )
            .map_err(err("IAudioClient::Initialize"))?;
        let size = client.GetBufferSize().map_err(err("GetBufferSize"))?;
        let rc: IAudioRenderClient = client.GetService().map_err(err("IAudioRenderClient"))?;
        let ac: IAudioClock = client.GetService().map_err(err("IAudioClock"))?;
        let pos_freq = ac.GetFrequency().map_err(err("GetFrequency"))? as f64;

        let mut written: u64 = 0;
        let mut click_at: Option<u64> = None;
        let mut readings: Vec<f64> = Vec::with_capacity(CLICK_READINGS);
        let write = |count: u32, written: &mut u64, click_at: Option<u64>| -> Result<(), String> {
            if count == 0 {
                return Ok(());
            }
            let p = rc.GetBuffer(count).map_err(err("GetBuffer"))? as *mut f32;
            for i in 0..count as usize {
                let n = *written + i as u64;
                let v = match click_at {
                    Some(c) if n >= c => sync_proto::click_sample((n - c) as usize),
                    _ => 0.0,
                };
                *p.add(2 * i) = v;
                *p.add(2 * i + 1) = v;
            }
            *written += count as u64;
            rc.ReleaseBuffer(count, 0).map_err(err("ReleaseBuffer"))
        };
        write(size, &mut written, None)?;
        client.Start().map_err(err("IAudioClient::Start"))?;
        let _ = ready.send(Ok(()));

        while !stop.load(Ordering::Acquire) {
            std::thread::sleep(RENDER_PERIOD);
            if requests.try_recv().is_ok() {
                // The next frame written is the click's first sample.
                click_at = Some(written);
                readings.clear();
            }
            let pad = client
                .GetCurrentPadding()
                .map_err(err("GetCurrentPadding"))?;
            write(size.saturating_sub(pad), &mut written, click_at)?;
            if let Some(c) = click_at
                && written > c
                && readings.len() < CLICK_READINGS
            {
                let (mut pos, mut qpc) = (0u64, 0u64);
                ac.GetPosition(&mut pos, Some(&mut qpc))
                    .map_err(err("GetPosition"))?;
                if pos > 0 && qpc > 0 {
                    readings.push(predict_play_hns(c, pos, pos_freq, qpc));
                }
                if readings.len() == CLICK_READINGS {
                    let avg = readings.iter().sum::<f64>() / readings.len() as f64;
                    let _ = clicks.send(Ok(boot_hns_to_ticks(avg, freq)));
                }
            }
        }
        let _ = client.Stop();
    }
    Ok(())
}

/// Runs the helper; returns the exit code.
pub fn run(events: u32) -> i32 {
    match run_inner(events) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("sync helper: {e}");
            1
        }
    }
}

fn say(line: &HelperLine) {
    println!("{}", line.format());
}

fn run_inner(events: u32) -> Result<(), String> {
    helper_window::set_dpi_aware();
    let freq = qpc_freq();
    let win = HelperWindow::create(WINDOW_OFFSET, WINDOW_OFFSET, WINDOW_SIZE, WINDOW_SIZE)?;
    let render = Render::start()?;
    let (x, y, w, h) = win.rect()?;
    let stdin = helper_window::watch_stdin();
    say(&HelperLine::Rect { x, y, w, h });
    say(&HelperLine::Ready);

    // Wait for `go`, keeping the window responsive.
    let mut closed = false;
    let mut go = false;
    helper_window::pump_until(Instant::now() + GO_TIMEOUT, || {
        match stdin.try_recv() {
            Ok(Stdin::Line(l)) if l == GO => go = true,
            Ok(Stdin::Closed) | Err(std::sync::mpsc::TryRecvError::Disconnected) => closed = true,
            _ => {}
        }
        go || closed
    });
    if !go {
        return Err(if closed {
            "stdin closed before go"
        } else {
            "no go within 60 s"
        }
        .into());
    }

    let t0 = Instant::now();
    let closed_now = |closed: &mut bool| {
        if matches!(
            stdin.try_recv(),
            Ok(Stdin::Closed) | Err(std::sync::mpsc::TryRecvError::Disconnected)
        ) {
            *closed = true;
        }
        *closed
    };
    for k in 0..events {
        let at = t0 + LEAD_IN + EVENT_SPACING * k;
        if helper_window::pump_until(at, || closed_now(&mut closed)) {
            return Err("stdin closed during the events".into());
        }
        // Drop a stale click result (none expected).
        while render.clicks.try_recv().is_ok() {}
        render
            .request
            .send(())
            .map_err(|_| "the render thread has stopped".to_string())?;
        let shown = Instant::now();
        win.show(1);
        let (flash_qpc, source) = flash_time(freq);
        helper_window::pump_until(shown + FLASH_LENGTH, || false);
        win.show(0);
        let click_qpc = loop {
            helper_window::pump();
            match render.clicks.recv_timeout(Duration::from_millis(5)) {
                Ok(Ok(t)) => break t,
                Ok(Err(e)) => return Err(format!("render: {e}")),
                Err(RecvTimeoutError::Timeout) if shown.elapsed() < Duration::from_secs(2) => {}
                Err(_) => return Err("no click time within 2 s".into()),
            }
        };
        say(&HelperLine::Event {
            index: k,
            flash_qpc,
            click_qpc,
            source,
        });
    }
    say(&HelperLine::Done);
    // Linger up to 1 s (the parent is still recording), or until stdin closes.
    helper_window::pump_until(Instant::now() + Duration::from_secs(1), || {
        closed_now(&mut closed)
    });
    drop(render);
    drop(win);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_time_prediction() {
        // Position 0.5 s played at boot time 100 s; frame 48_000 (1.0 s) plays at 100.5 s.
        let t = predict_play_hns(48_000, 24_000, 48_000.0, 1_000_000_000);
        assert_eq!(t, 1_005_000_000.0);
        // Byte-based positions (384000 per second) give the same answer.
        let t = predict_play_hns(48_000, 192_000, 384_000.0, 1_000_000_000);
        assert_eq!(t, 1_005_000_000.0);
        // 100 s since boot at a 10 MHz and a 24 MHz QPC.
        assert_eq!(
            boot_hns_to_ticks(1_000_000_000.0, 10_000_000),
            1_000_000_000
        );
        assert_eq!(
            boot_hns_to_ticks(1_000_000_000.0, 24_000_000),
            2_400_000_000
        );
    }
}
