// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Running one FFmpeg child: no console window, below-normal priority, inside a kill-on-close
//! job object, with both pipes drained on their own threads, progress parsing, cancellation, a
//! stall watchdog and a wall-clock limit.

use std::io::{BufRead, BufReader, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::{ChildExt, CommandExt};
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread,
    WaitForSingleObject,
};
use windows::core::PCWSTR;

use crate::ExportError;

/// How much of stderr is kept for error messages.
pub(crate) const STDERR_TAIL_BYTES: usize = 4096;
/// How often the main loop wakes to poll cancel, exit and the watchdogs.
const POLL: Duration = Duration::from_millis(50);

/// What to do with the child's stdout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StdoutMode {
    /// `-progress pipe:1` key=value lines; `out_time_us` is reported.
    Progress,
    /// Keep everything (small outputs such as `-version`).
    Capture,
    /// Mono s16le PCM reduced to peaks of 80 samples.
    Peaks,
    /// Discard stdout (`Stdio::null()`, no drain thread).
    Null,
}

/// Limits of one run.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Limits {
    /// Wall-clock limit.
    pub timeout: Option<Duration>,
    /// Longest time without `out_time_us` increasing.
    pub stall: Option<Duration>,
}

/// What a successful run returns.
#[derive(Debug, Default)]
pub(crate) struct Finished {
    /// Captured stdout ([`StdoutMode::Capture`]).
    pub stdout: Vec<u8>,
    /// Peaks ([`StdoutMode::Peaks`]).
    pub peaks: Vec<u16>,
    /// Last 4 KiB of stderr.
    #[allow(dead_code)]
    pub stderr_tail: String,
}

/// Samples per peak bucket (8 kHz / 100 per second).
pub(crate) const PEAK_BUCKET: usize = 80;

#[cfg(test)]
thread_local! {
    /// Pids of the children spawned on this thread (test-only, for "the process is gone" checks).
    pub(crate) static SPAWNED_PIDS: std::cell::RefCell<Vec<u32>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// A value from FFmpeg's `-progress` output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tick {
    /// `out_time_us`: output time reached, in microseconds.
    Time(u64),
    /// `frame`: video frames written so far.
    Frames(u64),
}

/// Runs FFmpeg to completion. `on_tick` gets each increase of `out_time_us` or `frame`; either
/// resets the stall watchdog.
pub(crate) fn run_ffmpeg(
    program: &Path,
    args: &[String],
    mode: StdoutMode,
    limits: Limits,
    cancel: Option<&AtomicBool>,
    on_tick: &mut dyn FnMut(Tick),
) -> Result<Finished, ExportError> {
    log::debug!("ffmpeg {}", args.join(" "));
    let job = Job::new()?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(if mode == StdoutMode::Null {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stderr(Stdio::piped())
        .creation_flags((CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS | CREATE_SUSPENDED).0);
    let mut child = cmd.spawn()?;
    #[cfg(test)]
    SPAWNED_PIDS.with(|p| p.borrow_mut().push(child.id()));
    // The child is suspended until it is in the job, so it can never run outside of it.
    if let Err(e) = job.assign(&child).and_then(|()| resume(&child)) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }

    let (tx, rx) = mpsc::channel::<Tick>();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_thread = stdout.map(|s| std::thread::spawn(move || drain_stdout(s, mode, tx)));
    let err_thread = stderr.map(|s| std::thread::spawn(move || drain_stderr(s)));

    let started = Instant::now();
    let mut last_progress = started;
    let mut last_time: Option<u64> = None;
    let mut last_frames: Option<u64> = None;
    let mut handle = |tick: Tick, last_progress: &mut Instant| {
        let (last, v) = match tick {
            Tick::Time(v) => (&mut last_time, v),
            Tick::Frames(v) => (&mut last_frames, v),
        };
        if last.is_none_or(|l| v > l) {
            *last = Some(v);
            *last_progress = Instant::now();
            on_tick(tick);
        }
    };
    let mut stdout_open = out_thread.is_some();
    let child_handle = HANDLE(child.as_raw_handle());
    let poll_ms = POLL.as_millis() as u32;
    let outcome: Result<std::process::ExitStatus, ExportError> = loop {
        if stdout_open {
            match rx.recv_timeout(POLL) {
                Ok(t) => {
                    handle(t, &mut last_progress);
                    // Drain whatever else is queued without waiting.
                    while let Ok(t) = rx.try_recv() {
                        handle(t, &mut last_progress);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => stdout_open = false,
            }
        } else {
            // Wake immediately when the child exits instead of sleeping a full POLL interval,
            // while still re-checking cancel/stall/timeout every POLL ms.
            // SAFETY: `child_handle` is a live process handle owned by `child` for the loop.
            let _ = unsafe { WaitForSingleObject(child_handle, poll_ms) };
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break Err(ExportError::Canceled);
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(e) => break Err(ExportError::Io(e)),
        }
        if let Some(stall) = limits.stall
            && last_progress.elapsed() > stall
        {
            break Err(ExportError::Stalled);
        }
        if let Some(limit) = limits.timeout
            && started.elapsed() > limit
        {
            break Err(ExportError::TimedOut {
                limit_s: limit.as_secs().min(u64::from(u32::MAX)) as u32,
            });
        }
    };

    // Whatever happened, nothing of the job may survive this function.
    job.terminate();
    let _ = child.wait();
    drop(job);
    let stdout_result = out_thread.and_then(|t| t.join().ok()).unwrap_or_default();
    let stderr_tail = err_thread.and_then(|t| t.join().ok()).unwrap_or_default();

    let status = outcome?;
    if !status.success() {
        return Err(ExportError::Ffmpeg {
            code: status.code(),
            stderr_tail,
        });
    }
    let (stdout, peaks) = stdout_result;
    Ok(Finished {
        stdout,
        peaks,
        stderr_tail,
    })
}

/// Reads stdout until EOF. Returns `(captured bytes, peaks)`.
fn drain_stdout(s: ChildStdout, mode: StdoutMode, tx: mpsc::Sender<Tick>) -> (Vec<u8>, Vec<u16>) {
    match mode {
        StdoutMode::Progress => {
            let mut r = BufReader::new(s);
            let mut line = Vec::new();
            loop {
                line.clear();
                match r.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if let Some(t) = parse_progress_line(&String::from_utf8_lossy(&line)) {
                            let _ = tx.send(t);
                        }
                    }
                }
            }
            (Vec::new(), Vec::new())
        }
        StdoutMode::Capture => {
            let mut buf = Vec::new();
            let mut s = s;
            let _ = s.read_to_end(&mut buf);
            (buf, Vec::new())
        }
        StdoutMode::Peaks => {
            let mut acc = PeakAccumulator::default();
            let mut s = s;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => acc.push(&buf[..n]),
                }
            }
            (Vec::new(), acc.finish())
        }
        StdoutMode::Null => (Vec::new(), Vec::new()),
    }
}

/// Keeps the last [`STDERR_TAIL_BYTES`] of stderr.
fn drain_stderr(mut s: ChildStderr) -> String {
    let mut tail: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 8192];
    loop {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > 2 * STDERR_TAIL_BYTES {
                    tail.drain(..tail.len() - STDERR_TAIL_BYTES);
                }
            }
        }
    }
    if tail.len() > STDERR_TAIL_BYTES {
        tail.drain(..tail.len() - STDERR_TAIL_BYTES);
    }
    String::from_utf8_lossy(&tail).trim().to_owned()
}

/// `out_time_us` (or the misnamed `out_time_ms`, also microseconds) or `frame` from one
/// `-progress` line.
pub(crate) fn parse_progress_line(line: &str) -> Option<Tick> {
    let (key, value) = line.trim().split_once('=')?;
    let num = || -> Option<u64> { u64::try_from(value.trim().parse::<i64>().ok()?).ok() };
    match key.trim() {
        "out_time_us" | "out_time_ms" => num().map(Tick::Time),
        "frame" => num().map(Tick::Frames),
        _ => None,
    }
}

/// Reduces a stream of s16le bytes to the maximum absolute value of each 80-sample bucket.
#[derive(Default)]
pub(crate) struct PeakAccumulator {
    odd: Option<u8>,
    in_bucket: usize,
    peak: u16,
    out: Vec<u16>,
}

impl PeakAccumulator {
    /// Adds bytes (any split, including an odd byte at the end).
    pub(crate) fn push(&mut self, mut bytes: &[u8]) {
        if let Some(lo) = self.odd.take() {
            let Some((&hi, rest)) = bytes.split_first() else {
                self.odd = Some(lo);
                return;
            };
            self.sample(i16::from_le_bytes([lo, hi]));
            bytes = rest;
        }
        let (pairs, rest) = bytes.as_chunks::<2>();
        for c in pairs {
            self.sample(i16::from_le_bytes(*c));
        }
        if let [b] = rest {
            self.odd = Some(*b);
        }
    }

    fn sample(&mut self, s: i16) {
        let a = s.unsigned_abs().min(32767);
        self.peak = self.peak.max(a);
        self.in_bucket += 1;
        if self.in_bucket == PEAK_BUCKET {
            self.out.push(self.peak);
            self.peak = 0;
            self.in_bucket = 0;
        }
    }

    /// The peaks, including a final partial bucket.
    pub(crate) fn finish(mut self) -> Vec<u16> {
        if self.in_bucket > 0 {
            self.out.push(self.peak);
        }
        self.out
    }
}

/// A job object that kills its processes when closed.
struct Job(HANDLE);

impl Job {
    fn new() -> Result<Self, ExportError> {
        // SAFETY: plain call with no security attributes and no name; the handle is owned by
        // the returned `Job` and closed on drop.
        let h = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(win_err)?;
        let job = Job(h);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `job.0` is a live job handle; `info` is a fully initialized
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION and the length passed is its size.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(win_err)?;
        Ok(job)
    }

    fn assign(&self, child: &Child) -> Result<(), ExportError> {
        let process = HANDLE(child.as_raw_handle());
        // SAFETY: both handles are live: the job is owned by `self` and the process handle is
        // borrowed from `child`, which outlives this call.
        unsafe { AssignProcessToJobObject(self.0, process) }.map_err(win_err)
    }

    fn terminate(&self) {
        // SAFETY: `self.0` is a live job handle. Terminating an empty job is harmless.
        let _ = unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateJobObjectW, is owned by this wrapper and is closed
        // exactly once. Closing it kills any process still in the job.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Resumes the main thread of a child created with `CREATE_SUSPENDED`.
fn resume(child: &Child) -> Result<(), ExportError> {
    let thread = HANDLE(child.main_thread_handle().as_raw_handle());
    // SAFETY: the thread handle is borrowed from `child` and live for this call; it was opened
    // by CreateProcess with full access, which includes THREAD_SUSPEND_RESUME.
    let r = unsafe { ResumeThread(thread) };
    if r == u32::MAX {
        return Err(ExportError::Io(std::io::Error::last_os_error()));
    }
    Ok(())
}

fn win_err(e: windows::core::Error) -> ExportError {
    ExportError::Io(std::io::Error::other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines() {
        let sample = "frame=120\nfps=0.00\nstream_0_0_q=28.0\nbitrate=N/A\ntotal_size=48\n\
                      out_time_us=2000000\nout_time_ms=2000000\nout_time=00:00:02.000000\n\
                      dup_frames=0\ndrop_frames=0\nspeed=3.9x\nprogress=continue\n\
                      out_time_us=N/A\nout_time_us=-23000\nprogress=end\n";
        let ticks: Vec<Tick> = sample.lines().filter_map(parse_progress_line).collect();
        assert_eq!(
            ticks,
            [
                Tick::Frames(120),
                Tick::Time(2_000_000),
                Tick::Time(2_000_000)
            ]
        );
        assert_eq!(
            parse_progress_line("out_time_us=5\r\n"),
            Some(Tick::Time(5))
        );
        assert_eq!(parse_progress_line("frame=N/A"), None);
        assert_eq!(parse_progress_line("garbage"), None);
    }

    #[test]
    fn peaks_from_split_pcm() {
        // 200 samples: bucket 0 holds -32768 (clamped to 32767), bucket 1 holds 1000, a partial
        // bucket of 40 samples holds 7.
        let mut samples = vec![0i16; 200];
        samples[5] = i16::MIN;
        samples[80 + 10] = -1000;
        samples[80 + 11] = 999;
        samples[199] = 7;
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        for split in [1usize, 3, 7, 64, 401] {
            let mut acc = PeakAccumulator::default();
            for c in bytes.chunks(split) {
                acc.push(c);
            }
            assert_eq!(acc.finish(), [32767, 1000, 7], "split {split}");
        }
        assert!(PeakAccumulator::default().finish().is_empty());
    }
}
