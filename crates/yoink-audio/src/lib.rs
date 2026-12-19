// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Audio for Yoink: WASAPI feeds (mic, process loopback and endpoint loopback on an output
//! device), audio session scan, routing and the per-track timeline mixer.
//!
//! [`AudioEngine`] runs two threads:
//!
//! - the **audio thread** (`THREAD_PRIORITY_HIGHEST`, 10 ms absolute schedule) polls every open
//!   capture client, places packets on one [`Timeline`](timeline::Timeline) per track, and emits
//!   1024-frame `i16` blocks to the [`PcmSink`]. It does not allocate in steady state;
//! - the **supervisor thread** wakes every 2 s (or at once after [`AudioEngine::set_policy`] or a
//!   feed error) to scan processes and audio sessions, compute the [`router::plan`], activate and
//!   close feeds, and follow the default microphone. Every slow or blocking call happens here.

mod com;
pub mod devices;
mod engine;
mod error;
mod feed;
pub mod resample;
pub mod router;
pub mod sessions;
pub mod timeline;

#[cfg(test)]
mod hw_tests;
/// Judging test tones on outputs in use; tests only (also included by `yoink-daemon`'s hardware
/// test).
#[cfg(test)]
mod tone_check;

pub use engine::{AudioEngine, ThreadTimes};
pub use error::AudioError;
pub use router::{OutputDevice, RenderEndpoint, RenderEndpoints};

use yoink_media::{Hns, TrackId};

/// What the engine records, set by the daemon. All exe names are lower-case file names
/// (`"discord.exe"`).
#[derive(Clone, Debug, PartialEq)]
pub struct RoutingPolicy {
    /// Whether the Comms track gets feeds. Comms processes are still classified as comms when
    /// this is false, so they never leak into Game.
    pub comms_enabled: bool,
    /// Exe names of voice chat applications.
    pub comms_apps: Vec<String>,
    /// Whether the Game track gets feeds.
    pub game_enabled: bool,
    /// The detected game's root process, if any.
    pub game_pid: Option<u32>,
    /// Record every other audio-playing process on the Game track, game or not.
    pub game_all_other: bool,
    /// Exe names never recorded as "other" apps (audio routers and the like). A process is also
    /// excluded when one of its ancestors' exe names is listed.
    pub exclude: Vec<String>,
    /// Pids never recorded (the daemon and the UI), together with their descendants.
    pub own_pids: Vec<u32>,
    /// `Some`: the Game track records this output device (endpoint loopback, D-50) and gets no
    /// process feeds. `None`: app mode (`game_pid` / `game_all_other`).
    pub game_device: Option<OutputDevice>,
    /// `Some`: the Comms track records this output device and gets no process feeds. `None`: app
    /// mode (`comms_apps`). Comms apps are still classified as comms either way.
    pub comms_device: Option<OutputDevice>,
    /// Whether the Mic track records.
    pub mic_enabled: bool,
    /// Capture endpoint id; `None` follows the default capture endpoint (`eCapture`, `eConsole`).
    pub mic_device: Option<String>,
    /// Gain applied to the Mic track before the soft knee, in dB.
    pub mic_gain_db: f32,
}

impl Default for RoutingPolicy {
    /// Everything enabled, no comms apps, no game (so Game records "all other apps"), the known
    /// audio routers excluded ([`router::KNOWN_AUDIO_ROUTERS`]), default mic at 0 dB.
    fn default() -> Self {
        Self {
            comms_enabled: true,
            comms_apps: Vec::new(),
            game_enabled: true,
            game_pid: None,
            game_all_other: false,
            exclude: router::KNOWN_AUDIO_ROUTERS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            own_pids: Vec::new(),
            game_device: None,
            comms_device: None,
            mic_enabled: true,
            mic_device: None,
            mic_gain_db: 0.0,
        }
    }
}

impl RoutingPolicy {
    /// Whether an enabled track records the Windows default output (so the supervisor has to
    /// look the default up on every plan).
    pub fn records_default_output(&self) -> bool {
        let default = Some(OutputDevice::Default);
        (self.game_enabled && self.game_device == default)
            || (self.comms_enabled && self.comms_device == default)
    }

    /// Whether at least one enabled track uses app mode (process loopback) and therefore needs
    /// a process-tree snapshot.
    pub fn uses_app_mode(&self) -> bool {
        (self.game_enabled && self.game_device.is_none())
            || (self.comms_enabled && self.comms_device.is_none())
    }
}

/// Receives the engine's output.
pub trait PcmSink: Send {
    /// One block of exactly 1024 stereo frames (2048 i16 values, interleaved L R). `pts` is the
    /// time of the first frame. Blocks of a track arrive in order with no gaps. Called on the
    /// audio thread.
    ///
    /// The first block of every track has the same `pts`, and block boundaries are multiples of
    /// 1024 on the absolute sample index of the clock (`pts == sample_pts(k * 1024)`).
    fn on_block(&mut self, track: TrackId, pts: Hns, pcm: &[i16]);
}

/// Per-track counters and levels, from [`AudioEngine::stats`].
#[derive(Clone, Debug, PartialEq)]
pub struct TrackStats {
    /// Open capture clients feeding the track.
    pub feeds: u32,
    /// What the track records, for display: the game's exe name, `All other apps (N)`, the comms
    /// apps, the microphone's name, the output's name (device mode), `Not running`,
    /// `No microphone`, `Output not connected` or `Disabled`.
    pub description: String,
    /// Packets that started more than 10 ms after where the previous one ended (silence filled).
    pub gaps: u64,
    /// Packets that started more than 10 ms before where the previous one ended (start trimmed).
    pub overlaps: u64,
    /// Packets (partly) dropped because their region had already been emitted.
    pub late: u64,
    /// Whether any feed of the track is being resampled to follow clock drift.
    pub resample_active: bool,
    /// Peak of the blocks emitted since the previous `stats()` call, per channel, in dBFS;
    /// -120.0 = silence.
    pub peak_dbfs: [f32; 2],
    /// Packets whose device timestamp was not trusted (0, flagged, or more than 2 s from now) and
    /// that were placed at `now - duration` instead. Addition to the contract.
    pub untrusted_stamps: u64,
}
