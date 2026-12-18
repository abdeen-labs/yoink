// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! What `selftest sync` and its helper process share: the event schedule, the click waveform and
//! the line protocol on the helper's stdout. Pure.
//!
//! Helper to parent, one line each: `rect <x> <y> <w> <h>` (physical pixels, relative to the
//! primary display), `ready`, then per event `event <i> <flash_qpc> <click_qpc> <vblank|flush>`
//! (raw `QueryPerformanceCounter` ticks; the last word says where the flash time came from), then
//! `done`. Parent to helper: [`GO`] starts the events; closing stdin ends the helper.

use std::time::Duration;

/// Edge of the helper window, physical pixels.
pub const WINDOW_SIZE: i32 = 160;
/// Distance of the helper window from the top-left corner of the primary display.
pub const WINDOW_OFFSET: i32 = 64;
/// From `go` to the first event.
pub const LEAD_IN: Duration = Duration::from_millis(1500);
/// From one event to the next.
pub const EVENT_SPACING: Duration = Duration::from_secs(1);
/// How long the window stays white.
pub const FLASH_LENGTH: Duration = Duration::from_millis(100);
/// The line that starts the events.
pub const GO: &str = "go";

/// Click: sample rate of the render stream.
pub const CLICK_RATE: u32 = 48_000;
/// Click: 20 ms.
pub const CLICK_SAMPLES: usize = 960;
/// Click: raised-cosine edges of 1 ms.
pub const CLICK_EDGE_SAMPLES: usize = 48;
/// Click: 1 kHz.
pub const CLICK_FREQ_HZ: f64 = 1000.0;
/// Click: peak level.
pub const CLICK_PEAK_DBFS: f64 = -30.0;

/// Sample `k` of the click (0 outside it).
pub fn click_sample(k: usize) -> f32 {
    if k >= CLICK_SAMPLES {
        return 0.0;
    }
    let edge =
        |j: usize| 0.5 - 0.5 * (std::f64::consts::PI * j as f64 / CLICK_EDGE_SAMPLES as f64).cos();
    let env = if k < CLICK_EDGE_SAMPLES {
        edge(k)
    } else if k >= CLICK_SAMPLES - CLICK_EDGE_SAMPLES {
        edge(CLICK_SAMPLES - k)
    } else {
        1.0
    };
    let amp = 10f64.powf(CLICK_PEAK_DBFS / 20.0);
    let phase = 2.0 * std::f64::consts::PI * CLICK_FREQ_HZ * k as f64 / CLICK_RATE as f64;
    (amp * env * phase.sin()) as f32
}

/// Where in the click an onset detector that fires at `fraction` of the peak fires, in samples
/// from the click's first sample. The analysis subtracts this.
pub fn click_detection_offset(fraction: f64) -> usize {
    let peak = (0..CLICK_SAMPLES)
        .map(|k| click_sample(k).abs())
        .fold(0.0f32, f32::max);
    (0..CLICK_SAMPLES)
        .find(|&k| click_sample(k).abs() >= fraction as f32 * peak)
        .unwrap_or(0)
}

/// Where a flash time came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashSource {
    /// `DWM_TIMING_INFO::qpcVBlank` after `DwmFlush`.
    VBlank,
    /// Fallback: QPC right after `DwmFlush` returned.
    Flush,
}

impl FlashSource {
    fn word(self) -> &'static str {
        match self {
            FlashSource::VBlank => "vblank",
            FlashSource::Flush => "flush",
        }
    }
}

/// One line from the helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelperLine {
    /// The window rectangle, physical pixels relative to the primary display.
    Rect {
        /// Left.
        x: i32,
        /// Top.
        y: i32,
        /// Width.
        w: i32,
        /// Height.
        h: i32,
    },
    /// Window shown, render stream running; waiting for [`GO`].
    Ready,
    /// One event.
    Event {
        /// 0-based index.
        index: u32,
        /// When the white picture was presented, QPC ticks.
        flash_qpc: i64,
        /// When the click's first sample reached the device, QPC ticks.
        click_qpc: i64,
        /// Where `flash_qpc` came from.
        source: FlashSource,
    },
    /// All events produced.
    Done,
}

impl HelperLine {
    /// The line, without newline.
    pub fn format(&self) -> String {
        match self {
            HelperLine::Rect { x, y, w, h } => format!("rect {x} {y} {w} {h}"),
            HelperLine::Ready => "ready".into(),
            HelperLine::Event {
                index,
                flash_qpc,
                click_qpc,
                source,
            } => format!("event {index} {flash_qpc} {click_qpc} {}", source.word()),
            HelperLine::Done => "done".into(),
        }
    }

    /// Parses one line; `None` for anything else.
    pub fn parse(line: &str) -> Option<HelperLine> {
        let t: Vec<&str> = line.split_whitespace().collect();
        match t.as_slice() {
            ["rect", x, y, w, h] => Some(HelperLine::Rect {
                x: x.parse().ok()?,
                y: y.parse().ok()?,
                w: w.parse().ok()?,
                h: h.parse().ok()?,
            }),
            ["ready"] => Some(HelperLine::Ready),
            ["done"] => Some(HelperLine::Done),
            ["event", i, f, c, s] => Some(HelperLine::Event {
                index: i.parse().ok()?,
                flash_qpc: f.parse().ok()?,
                click_qpc: c.parse().ok()?,
                source: match *s {
                    "vblank" => FlashSource::VBlank,
                    "flush" => FlashSource::Flush,
                    _ => return None,
                },
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_round_trip() {
        let lines = [
            HelperLine::Rect {
                x: 64,
                y: -10,
                w: 160,
                h: 160,
            },
            HelperLine::Ready,
            HelperLine::Event {
                index: 3,
                flash_qpc: 123_456_789_012,
                click_qpc: 123_456_999_999,
                source: FlashSource::VBlank,
            },
            HelperLine::Event {
                index: 0,
                flash_qpc: -1,
                click_qpc: 0,
                source: FlashSource::Flush,
            },
            HelperLine::Done,
        ];
        for l in lines {
            assert_eq!(HelperLine::parse(&l.format()), Some(l.clone()), "{l:?}");
        }
        assert_eq!(
            HelperLine::parse("event 1 2 3 vblank"),
            Some(HelperLine::Event {
                index: 1,
                flash_qpc: 2,
                click_qpc: 3,
                source: FlashSource::VBlank
            })
        );
        assert_eq!(HelperLine::format(&HelperLine::Ready), "ready");
        assert_eq!(HelperLine::parse("  done \r"), Some(HelperLine::Done));
    }

    #[test]
    fn bad_lines() {
        for l in [
            "",
            "rect 1 2 3",
            "rect a 2 3 4",
            "event 1 2 3",
            "event 1 2 3 later",
            "event x 2 3 vblank",
            "readyy",
            "done 1",
        ] {
            assert_eq!(HelperLine::parse(l), None, "{l:?}");
        }
    }

    #[test]
    fn click_shape() {
        let peak = (0..CLICK_SAMPLES)
            .map(|k| click_sample(k).abs())
            .fold(0.0f32, f32::max);
        let want = 10f32.powf(-30.0 / 20.0);
        assert!((peak - want).abs() < want * 0.01, "peak {peak}");
        assert_eq!(click_sample(0), 0.0);
        assert_eq!(click_sample(CLICK_SAMPLES), 0.0);
        assert!(click_sample(CLICK_SAMPLES - 1).abs() < 1e-4);
        // The 25 % detector fires within the first 1 ms edge.
        let off = click_detection_offset(0.25);
        assert!(off > 0 && off < CLICK_EDGE_SAMPLES, "{off}");
        assert_eq!(click_detection_offset(0.0), 0);
    }
}
