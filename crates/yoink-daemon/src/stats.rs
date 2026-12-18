// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The 1 Hz stats publisher (architecture 11.6), the shared status snapshot other threads read,
//! and the console overhead readout.

use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use yoink_audio::TrackStats;
use yoink_media::TRACK_COUNT;
use yoink_proto::status::{
    BufferStatus, ClipSaved, Meters, RecorderState, SILENCE_DBFS, Stats, VideoStatus,
};
use yoink_win::perf::{GpuSample, GpuSampler, ProcessSampler};

use crate::error::PipelineError;
use crate::pipeline::Pipeline;
use crate::saver::SaveError;

/// What the 1 Hz publisher and the save callback leave for the main thread and other threads.
#[derive(Clone, Debug, Default)]
pub struct StatusSnapshot {
    /// Pipeline state.
    pub state: RecorderState,
    /// The last pipeline error (kept while restarting).
    pub error: Option<PipelineError>,
    /// The latest 1 Hz stats (process and GPU figures zero while nobody watches).
    pub stats: Stats,
    /// The latest audio track stats of the running pipeline, from the single
    /// `AudioEngine::stats` caller.
    pub tracks: Option<[TrackStats; TRACK_COUNT]>,
    /// The running video pipeline.
    pub video: Option<VideoStatus>,
    /// Buffer fill.
    pub buffer: BufferStatus,
    /// The last saved clip.
    pub last_clip: Option<ClipSaved>,
    /// The last failed save.
    pub last_save_error: Option<SaveError>,
}

/// The shared status, behind one mutex.
#[derive(Default)]
pub struct SharedStatus {
    inner: Mutex<StatusSnapshot>,
}

impl SharedStatus {
    /// Locks the snapshot.
    pub fn lock(&self) -> MutexGuard<'_, StatusSnapshot> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A copy of the snapshot.
    #[allow(dead_code)] // Seam for the IPC server (task T2.1).
    pub fn get(&self) -> StatusSnapshot {
        self.lock().clone()
    }
}

/// One line of the console readout, as numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Readout {
    /// Pipeline state.
    pub state: RecorderState,
    /// Frames encoded per second over the last interval.
    pub fps: f64,
    /// Repeated frames in the last interval.
    pub repeated: u64,
    /// Dropped frames since the daemon started.
    pub dropped: u64,
    /// Encoder latency average / maximum, ms.
    pub enc_ms: (f64, f64),
    /// CPU as a share of one core / of the machine, percent.
    pub cpu: (f64, f64),
    /// Working set, bytes.
    pub working_set: u64,
    /// Ring bytes / ring ceiling.
    pub ring: (u64, u64),
    /// Seconds in the ring.
    pub ring_seconds: f64,
    /// GPU video-encode / 3D engine use, percent.
    pub gpu: (f64, f64),
    /// Audio gaps / late packets, summed over tracks, since the pipeline started.
    pub audio: (u64, u64),
    /// Peak per track (max of left and right), dBFS.
    pub levels: [f64; TRACK_COUNT],
}

fn state_name(s: RecorderState) -> &'static str {
    match s {
        RecorderState::Starting => "starting",
        RecorderState::Buffering => "buffering",
        RecorderState::Paused => "paused",
        RecorderState::Waiting => "waiting",
        RecorderState::Error => "error",
    }
}

/// Formats the readout as one fixed-width line.
pub fn format_readout(r: &Readout) -> String {
    format!(
        "{:<9}  {:5.1} fps  rep {:3}  drop {}  enc {:.1}/{:.1} ms  cpu {:.1}% core ({:.2}% total)  \
         ws {} MiB  ring {:.1}/{:.1} MB {:.1} s  gpu enc {:.0}% 3d {:.0}%  audio gaps {} late {}  \
         G {:.0} C {:.0} M {:.0} dBFS",
        state_name(r.state),
        r.fps,
        r.repeated,
        r.dropped,
        r.enc_ms.0,
        r.enc_ms.1,
        r.cpu.0,
        r.cpu.1,
        r.working_set / (1024 * 1024),
        r.ring.0 as f64 / 1e6,
        r.ring.1 as f64 / 1e6,
        r.ring_seconds,
        r.gpu.0,
        r.gpu.1,
        r.audio.0,
        r.audio.1,
        r.levels[0],
        r.levels[1],
        r.levels[2],
    )
}

/// Counters seen at the previous tick, per pipeline run.
#[derive(Default)]
struct Prev {
    run: Option<Instant>,
    encoded: u64,
    repeated: u64,
    dropped: u64,
}

/// The stats publisher. Main thread only.
///
/// Once a second ([`tick`](Self::tick)) it refreshes the cheap figures: frame counters, ring,
/// and the audio track feeds and descriptions (the status needs them). The expensive samplers,
/// process CPU and memory and the PDH GPU engine counters, run only while sampling is on
/// ([`set_sampling`](Self::set_sampling): `--console`, a `stats` subscriber or the bench);
/// turning it off closes the PDH query. Meters ([`meters`](Self::meters), 10 Hz) are read only
/// while a client subscribes to them.
///
/// The publisher is the only caller of `AudioEngine::stats` (which resets the peak hold): at
/// 10 Hz while meters are on, otherwise once a second; the per-second figures are derived from
/// the same reads (the per-second peak is the maximum of the ten).
pub struct StatsPublisher {
    process: ProcessSampler,
    gpu: Option<GpuSampler>,
    gpu_warned: bool,
    sampling: bool,
    meters_on: bool,
    /// The latest 10 Hz audio read since the last tick.
    meter_tracks: Option<[TrackStats; TRACK_COUNT]>,
    /// Maximum peak of the 10 Hz reads since the last tick.
    meter_peaks: [[f32; 2]; TRACK_COUNT],
    started: Instant,
    last: Instant,
    prev: Prev,
    /// Repeats and drops of earlier pipeline runs.
    carried_repeated: u64,
    carried_dropped: u64,
}

const SILENT: [[f32; 2]; TRACK_COUNT] = [[SILENCE_DBFS as f32; 2]; TRACK_COUNT];

impl StatsPublisher {
    /// A publisher with sampling and meters off; the daemon's uptime counts from here.
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            process: ProcessSampler::new(),
            gpu: None,
            gpu_warned: false,
            sampling: false,
            meters_on: false,
            meter_tracks: None,
            meter_peaks: SILENT,
            started: now,
            last: now,
            prev: Prev::default(),
            carried_repeated: 0,
            carried_dropped: 0,
        }
    }

    /// Turns the expensive samplers on or off. Off drops the GPU sampler, which closes its PDH
    /// query.
    pub fn set_sampling(&mut self, on: bool) {
        if on == self.sampling {
            return;
        }
        self.sampling = on;
        self.process = ProcessSampler::new();
        if on {
            let _ = self.process.sample();
            log::info!("stats samplers started");
        } else {
            self.gpu = None;
            log::info!("stats samplers stopped (GPU counter query closed)");
        }
    }

    /// Whether the expensive samplers run.
    pub fn sampling(&self) -> bool {
        self.sampling
    }

    /// Turns the 10 Hz meter reads on or off.
    pub fn set_meters(&mut self, on: bool) {
        if on == self.meters_on {
            return;
        }
        self.meters_on = on;
        self.meter_tracks = None;
        self.meter_peaks = SILENT;
        log::info!("meters {}", if on { "started" } else { "stopped" });
    }

    fn gpu_sample(&mut self) -> GpuSample {
        let gpu = self
            .gpu
            .get_or_insert_with(|| GpuSampler::new(std::process::id()));
        match gpu.sample() {
            Ok(g) => g,
            Err(e) => {
                if !self.gpu_warned {
                    self.gpu_warned = true;
                    log::warn!("GPU engine counters unavailable: {e}; reporting zeros");
                }
                Default::default()
            }
        }
    }

    /// The audio track stats for this tick: the 10 Hz reads (with the maximum peak) while
    /// meters run, else one read now.
    fn tick_tracks(&mut self, pl: &Pipeline) -> Option<[TrackStats; TRACK_COUNT]> {
        if self.meters_on
            && let Some(mut ts) = self.meter_tracks.take()
        {
            for (t, p) in ts.iter_mut().zip(self.meter_peaks) {
                t.peak_dbfs = p;
            }
            self.meter_peaks = SILENT;
            return Some(ts);
        }
        pl.audio_stats_resetting_peaks()
    }

    /// The 1 Hz step: writes the figures into `shared` and returns the readout. Process and GPU
    /// figures are zero while sampling is off.
    pub fn tick(
        &mut self,
        state: RecorderState,
        pipeline: Option<&Pipeline>,
        shared: &SharedStatus,
    ) -> Readout {
        let (p, g) = if self.sampling {
            (self.process.sample(), self.gpu_sample())
        } else {
            Default::default()
        };

        let mut r = Readout {
            state,
            cpu: (p.cpu_core_percent as f64, p.cpu_total_percent as f64),
            working_set: p.working_set_bytes,
            gpu: (g.video_encode_percent as f64, g.d3d_percent as f64),
            levels: [SILENCE_DBFS; TRACK_COUNT],
            ..Default::default()
        };
        let mut tracks = None;
        let mut buffer = BufferStatus::default();
        let mut video = None;
        let (mut repeated_total, mut dropped_total) = (
            self.carried_repeated + self.prev.repeated,
            self.carried_dropped + self.prev.dropped,
        );
        // The rate window ends here, right before the counters are read (the GPU sampler can
        // block for a while when it opens its PDH query).
        let now = Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64().max(1e-3);
        self.last = now;
        if let Some(pl) = pipeline {
            let v = pl.video();
            let encoded = v.encoded.load(Ordering::Relaxed);
            let repeated = v.repeated.load(Ordering::Relaxed);
            let dropped = v.dropped.load(Ordering::Relaxed);
            if self.prev.run != Some(pl.started()) {
                // A new pipeline run: fold the previous run's totals in.
                self.carried_repeated += self.prev.repeated;
                self.carried_dropped += self.prev.dropped;
                self.prev = Prev {
                    run: Some(pl.started()),
                    ..Default::default()
                };
            }
            r.fps = (encoded - self.prev.encoded) as f64 / elapsed;
            r.repeated = repeated - self.prev.repeated;
            self.prev.encoded = encoded;
            self.prev.repeated = repeated;
            self.prev.dropped = dropped;
            repeated_total = self.carried_repeated + repeated;
            dropped_total = self.carried_dropped + dropped;

            let snap = v.snapshot();
            r.enc_ms = (
                snap.encoder.latency_avg_us as f64 / 1000.0,
                snap.encoder.latency_max_us as f64 / 1000.0,
            );
            let rs = pl.ring().stats();
            r.ring = (rs.bytes, rs.max_bytes);
            r.ring_seconds = rs.seconds_filled as f64;
            let info = pl.info();
            buffer = BufferStatus {
                seconds: info.seconds,
                seconds_filled: rs.seconds_filled as f64,
                bytes: rs.bytes,
                max_bytes: rs.max_bytes,
            };
            video = Some(VideoStatus {
                width: info.width,
                height: info.height,
                fps: info.fps,
                bitrate_kbps: info.bitrate_kbps,
                encoder: info.encoder.clone(),
                source_hdr: snap.capture.hdr || info.source_hdr,
            });
            if let Some(ts) = self.tick_tracks(pl) {
                r.audio = (
                    ts.iter().map(|t| t.gaps).sum(),
                    ts.iter().map(|t| t.late).sum(),
                );
                for (l, t) in r.levels.iter_mut().zip(ts.iter()) {
                    *l = t.peak_dbfs[0].max(t.peak_dbfs[1]) as f64;
                }
                tracks = Some(ts);
            }
        }
        r.dropped = dropped_total;

        let stats = Stats {
            cpu_core_percent: r.cpu.0,
            cpu_total_percent: r.cpu.1,
            working_set_bytes: p.working_set_bytes,
            private_bytes: p.private_bytes,
            ring_bytes: r.ring.0,
            gpu_encode_percent: r.gpu.0,
            gpu_3d_percent: r.gpu.1,
            fps_encoded: r.fps.round() as u32,
            frames_repeated: repeated_total,
            frames_dropped: dropped_total,
            encode_ms_avg: r.enc_ms.0,
            encode_ms_max: r.enc_ms.1,
            audio_gaps: r.audio.0,
            audio_late: r.audio.1,
            uptime_s: self.started.elapsed().as_secs(),
        };
        let mut s = shared.lock();
        s.stats = stats;
        s.buffer = buffer;
        s.video = video;
        s.tracks = tracks;
        r
    }

    /// The 10 Hz meter step: peak of the last 100 ms per track, silence without audio.
    pub fn meters(&mut self, pipeline: Option<&Pipeline>) -> Meters {
        let Some(ts) = pipeline.and_then(Pipeline::audio_stats_resetting_peaks) else {
            return Meters::default();
        };
        for (acc, t) in self.meter_peaks.iter_mut().zip(ts.iter()) {
            acc[0] = acc[0].max(t.peak_dbfs[0]);
            acc[1] = acc[1].max(t.peak_dbfs[1]);
        }
        let pk = |i: usize| ts[i].peak_dbfs.map(|p| (p as f64).max(SILENCE_DBFS));
        let m = Meters {
            game: pk(0),
            comms: pk(1),
            mic: pk(2),
        };
        self.meter_tracks = Some(ts);
        m
    }

    /// `stats.get` while nobody watches: the last tick's figures with a process sample taken
    /// now. CPU is the average since the previous such call (0 % for the first one after the
    /// samplers were off); the GPU figures stay 0 because the PDH query only runs while
    /// sampling is on.
    pub fn sample_now(&mut self, shared: &SharedStatus) -> Stats {
        let p = self.process.sample();
        let mut s = shared.lock().stats.clone();
        s.cpu_core_percent = p.cpu_core_percent as f64;
        s.cpu_total_percent = p.cpu_total_percent as f64;
        s.working_set_bytes = p.working_set_bytes;
        s.private_bytes = p.private_bytes;
        s.uptime_s = self.started.elapsed().as_secs();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readout_line() {
        let r = Readout {
            state: RecorderState::Buffering,
            fps: 60.0,
            repeated: 12,
            dropped: 0,
            enc_ms: (4.1, 6.3),
            cpu: (1.4, 0.06),
            working_set: 212 * 1024 * 1024,
            ring: (71_200_000, 131_000_000),
            ring_seconds: 30.0,
            gpu: (3.0, 1.0),
            audio: (0, 0),
            levels: [-31.0, -120.0, -44.0],
        };
        assert_eq!(
            format_readout(&r),
            "buffering   60.0 fps  rep  12  drop 0  enc 4.1/6.3 ms  cpu 1.4% core (0.06% total)  \
             ws 212 MiB  ring 71.2/131.0 MB 30.0 s  gpu enc 3% 3d 1%  audio gaps 0 late 0  \
             G -31 C -120 M -44 dBFS"
        );
        let s = format_readout(&Readout {
            state: RecorderState::Starting,
            ..r
        });
        assert!(s.starts_with("starting "));
    }
}
