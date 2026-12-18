// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The pure part of `selftest sync`: where the helper window lands in the encoded picture, onset
//! detection on the decoded brightness series and the Game track envelope, the per-event errors,
//! their statistics, the pass rule and the JSON summary.

use serde_json::{Value, json};
use yoink_capture::geometry::{Rect, dest_rect};

/// Pixels taken off every side of the mapped window before averaging (edge pixels mix with the
/// desktop through scaling and chroma subsampling).
pub const CROP_MARGIN: u32 = 4;
/// Smallest brightness range (0..255 scale) that counts as a visible flash. Black to white is
/// about 220 in limited-range video; a desktop dimmed by a system dialog halves that at worst.
pub const MIN_FLASH_RANGE: f64 = 20.0;
/// The click detector fires at this fraction of the track's peak.
pub const CLICK_FRACTION: f64 = 0.25;
/// No second click within this many seconds of one.
pub const CLICK_HOLDOFF_S: f64 = 0.5;
/// Pass: |median av_error| below this.
pub const MAX_MEDIAN_MS: f64 = 25.0;
/// Pass: spread of av_error at most this many frame intervals.
pub const MAX_SPREAD_FRAMES: f64 = 1.5;

/// A rectangle in source pixels; may extend past the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceRect {
    /// Left.
    pub x: i32,
    /// Top.
    pub y: i32,
    /// Width.
    pub w: i32,
    /// Height.
    pub h: i32,
}

/// Where `win` (source pixels of a `src` picture) lands in an encoded picture of size `out`,
/// using the capture's letterbox geometry, shrunk by `margin` output pixels on every side and
/// rounded inwards. `None` when nothing is left.
pub fn map_rect(win: SourceRect, src: (u32, u32), out: (u32, u32), margin: u32) -> Option<Rect> {
    let (sw, sh) = (src.0.max(1) as i64, src.1.max(1) as i64);
    // Clip to the source.
    let x0 = (win.x as i64).clamp(0, sw);
    let y0 = (win.y as i64).clamp(0, sh);
    let x1 = (win.x as i64 + win.w.max(0) as i64).clamp(0, sw);
    let y1 = (win.y as i64 + win.h.max(0) as i64).clamp(0, sh);
    let d = dest_rect(src, out);
    let (dw, dh) = (d.w as i64, d.h as i64);
    let ceil = |a: i64, b: i64| (a + b - 1).div_euclid(b);
    // Inwards: left/top rounded up, right/bottom down.
    let ox0 = d.x as i64 + ceil(x0 * dw, sw) + margin as i64;
    let oy0 = d.y as i64 + ceil(y0 * dh, sh) + margin as i64;
    let ox1 = d.x as i64 + (x1 * dw).div_euclid(sw) - margin as i64;
    let oy1 = d.y as i64 + (y1 * dh).div_euclid(sh) - margin as i64;
    (ox1 > ox0 && oy1 > oy0).then(|| Rect {
        x: ox0 as u32,
        y: oy0 as u32,
        w: (ox1 - ox0) as u32,
        h: (oy1 - oy0) as u32,
    })
}

/// Rising edges of a brightness series: the first frame at or above the midpoint of the series'
/// minimum and maximum after a frame below it. `Err(range)` when the range is under `min_range`.
pub fn flash_onsets(series: &[f64], min_range: f64) -> Result<Vec<usize>, f64> {
    let min = series.iter().copied().fold(f64::INFINITY, f64::min);
    let max = series.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let range = if series.is_empty() { 0.0 } else { max - min };
    if range < min_range {
        return Err(range);
    }
    let mid = (min + max) / 2.0;
    let mut out = Vec::new();
    let mut was_below = false;
    for (i, &b) in series.iter().enumerate() {
        if b >= mid {
            if was_below {
                out.push(i);
            }
            was_below = false;
        } else {
            was_below = true;
        }
    }
    Ok(out)
}

/// Click onsets in an amplitude envelope (absolute sample values): the first sample reaching
/// `fraction` of the envelope's maximum, then nothing for `holdoff` samples. Empty for silence.
pub fn click_onsets(envelope: &[u16], fraction: f64, holdoff: usize) -> Vec<usize> {
    let max = envelope.iter().copied().max().unwrap_or(0);
    if max == 0 {
        return Vec::new();
    }
    let thr = fraction * max as f64;
    let mut out = Vec::new();
    let mut i = 0;
    while i < envelope.len() {
        if envelope[i] as f64 >= thr {
            out.push(i);
            i += holdoff.max(1);
        } else {
            i += 1;
        }
    }
    out
}

/// Statistics of one error series, milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    /// Median (mean of the two middle values for an even count).
    pub median: f64,
    /// Mean.
    pub mean: f64,
    /// Minimum.
    pub min: f64,
    /// Maximum.
    pub max: f64,
    /// `max - min`.
    pub spread: f64,
}

/// Summary of `v`; `None` when empty.
pub fn summarize(v: &[f64]) -> Option<Summary> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    let median = if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    };
    Some(Summary {
        median,
        mean: s.iter().sum::<f64>() / n as f64,
        min: s[0],
        max: s[n - 1],
        spread: s[n - 1] - s[0],
    })
}

/// One event, every time in seconds on the clip's time line (0 = first video sample).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EventTimes {
    /// Flash onset found in the clip.
    pub flash_clip: f64,
    /// Click onset found in the clip.
    pub click_clip: f64,
    /// When the helper presented the flash.
    pub flash_helper: f64,
    /// When the helper's click reached the device.
    pub click_helper: f64,
}

/// The errors of one event, milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EventErrors {
    /// `(click - flash in the clip) - (click - flash as produced)`; positive = audio late.
    pub av: f64,
    /// Flash in the clip minus flash as produced.
    pub video: f64,
    /// Click in the clip minus click as produced.
    pub audio: f64,
    /// Click minus flash as produced (diagnostic).
    pub produced_gap: f64,
}

/// Errors of one event.
pub fn event_errors(e: &EventTimes) -> EventErrors {
    let ms = 1000.0;
    EventErrors {
        av: ((e.click_clip - e.flash_clip) - (e.click_helper - e.flash_helper)) * ms,
        video: (e.flash_clip - e.flash_helper) * ms,
        audio: (e.click_clip - e.click_helper) * ms,
        produced_gap: (e.click_helper - e.flash_helper) * ms,
    }
}

/// The pass rule: |median av| under 25 ms and spread at most 1.5 frame intervals.
pub fn verdict(av: &Summary, frame_interval_ms: f64) -> Result<(), String> {
    if av.median.abs() >= MAX_MEDIAN_MS {
        return Err(format!(
            "median av_error {:+.1} ms is not under {MAX_MEDIAN_MS} ms",
            av.median
        ));
    }
    let limit = MAX_SPREAD_FRAMES * frame_interval_ms;
    if av.spread > limit {
        return Err(format!(
            "av_error spread {:.1} ms is over {MAX_SPREAD_FRAMES} frame intervals ({limit:.1} ms)",
            av.spread
        ));
    }
    Ok(())
}

/// The three summaries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summaries {
    /// Of `av`.
    pub av: Summary,
    /// Of `video`.
    pub video: Summary,
    /// Of `audio`.
    pub audio: Summary,
}

/// Summaries of a non-empty list of event errors.
pub fn summaries(errors: &[EventErrors]) -> Option<Summaries> {
    let col = |f: fn(&EventErrors) -> f64| errors.iter().map(f).collect::<Vec<_>>();
    Some(Summaries {
        av: summarize(&col(|e| e.av))?,
        video: summarize(&col(|e| e.video))?,
        audio: summarize(&col(|e| e.audio))?,
    })
}

/// The per-event table and the statistics block, as lines.
pub fn report_lines(errors: &[EventErrors], s: &Summaries, frame_interval_ms: f64) -> Vec<String> {
    let mut out = vec![format!(
        "{:>5}  {:>10}  {:>12}  {:>12}  {:>18}",
        "event", "av_error", "video_error", "audio_error", "helper click-flash"
    )];
    for (i, e) in errors.iter().enumerate() {
        out.push(format!(
            "{:>5}  {:>+7.1} ms  {:>+9.1} ms  {:>+9.1} ms  {:>+15.1} ms",
            i + 1,
            e.av,
            e.video,
            e.audio,
            e.produced_gap
        ));
    }
    out.push(format!(
        "{:>12}  {:>8}  {:>8}  {:>8}  {:>8}  {:>8}   (ms)",
        "", "median", "mean", "min", "max", "spread"
    ));
    for (name, m) in [
        ("av_error", s.av),
        ("video_error", s.video),
        ("audio_error", s.audio),
    ] {
        out.push(format!(
            "{name:>12}  {:>+8.1}  {:>+8.1}  {:>+8.1}  {:>+8.1}  {:>8.1}",
            m.median, m.mean, m.min, m.max, m.spread
        ));
    }
    out.push(format!("frame interval {frame_interval_ms:.2} ms"));
    out
}

fn summary_json(s: &Summary, values: impl Iterator<Item = f64>) -> Value {
    let r = |x: f64| (x * 100.0).round() / 100.0;
    json!({
        "median": r(s.median),
        "mean": r(s.mean),
        "min": r(s.min),
        "max": r(s.max),
        "spread": r(s.spread),
        "values": values.map(r).collect::<Vec<_>>(),
    })
}

/// The JSON summary printed after `selftest sync: `. `stats` is `None` when the test stopped
/// before the analysis.
pub fn result_json(
    pass: bool,
    reason: Option<&str>,
    fps: u32,
    flash_source: &str,
    stats: Option<(&[EventErrors], &Summaries)>,
) -> Value {
    let mut v = json!({
        "pass": pass,
        "reason": reason,
        "fps": fps,
        "frame_interval_ms": if fps > 0 { (100_000.0 / fps as f64).round() / 100.0 } else { 0.0 },
        "flash_source": flash_source,
        "events": stats.map(|(e, _)| e.len()).unwrap_or(0),
    });
    if let Some((e, s)) = stats {
        v["av_error_ms"] = summary_json(&s.av, e.iter().map(|x| x.av));
        v["video_error_ms"] = summary_json(&s.video, e.iter().map(|x| x.video));
        v["audio_error_ms"] = summary_json(&s.audio, e.iter().map(|x| x.audio));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_mapping_full_frame() {
        // 4K display scaled to 1080p: the 160 px window at 64,64 becomes 80 px at 32,32.
        let w = SourceRect {
            x: 64,
            y: 64,
            w: 160,
            h: 160,
        };
        assert_eq!(
            map_rect(w, (3840, 2160), (1920, 1080), 0),
            Some(Rect {
                x: 32,
                y: 32,
                w: 80,
                h: 80
            })
        );
        assert_eq!(
            map_rect(w, (3840, 2160), (1920, 1080), 4),
            Some(Rect {
                x: 36,
                y: 36,
                w: 72,
                h: 72
            })
        );
        // Native size: identity.
        assert_eq!(
            map_rect(w, (3840, 2160), (3840, 2160), 0),
            Some(Rect {
                x: 64,
                y: 64,
                w: 160,
                h: 160
            })
        );
        // Odd scale: rounded inwards.
        let r = map_rect(
            SourceRect {
                x: 1,
                y: 1,
                w: 3,
                h: 3,
            },
            (3840, 2160),
            (1920, 1080),
            0,
        );
        assert_eq!(
            r,
            Some(Rect {
                x: 1,
                y: 1,
                w: 1,
                h: 1
            })
        );
    }

    #[test]
    fn rect_mapping_letterboxed() {
        // A 2:1 source in a 16:9 picture: bars of 60 px top and bottom.
        let w = SourceRect {
            x: 0,
            y: 0,
            w: 640,
            h: 320,
        };
        assert_eq!(
            map_rect(w, (640, 320), (1920, 1080), 0),
            Some(Rect {
                x: 0,
                y: 60,
                w: 1920,
                h: 960
            })
        );
        let w = SourceRect {
            x: 64,
            y: 64,
            w: 160,
            h: 160,
        };
        assert_eq!(
            map_rect(w, (640, 320), (1920, 1080), 2),
            Some(Rect {
                x: 194,
                y: 254,
                w: 476,
                h: 476
            })
        );
        // 4:3 pillarbox: 240 px bars left and right.
        assert_eq!(
            map_rect(
                SourceRect {
                    x: 0,
                    y: 0,
                    w: 1024,
                    h: 768
                },
                (1024, 768),
                (1920, 1080),
                0
            ),
            Some(Rect {
                x: 240,
                y: 0,
                w: 1440,
                h: 1080
            })
        );
    }

    #[test]
    fn rect_mapping_clipped_and_empty() {
        // Partly off-screen: clipped to the source.
        assert_eq!(
            map_rect(
                SourceRect {
                    x: -100,
                    y: -100,
                    w: 200,
                    h: 200
                },
                (3840, 2160),
                (1920, 1080),
                0
            ),
            Some(Rect {
                x: 0,
                y: 0,
                w: 50,
                h: 50
            })
        );
        // Entirely off-screen or eaten by the margin.
        assert_eq!(
            map_rect(
                SourceRect {
                    x: 4000,
                    y: 0,
                    w: 160,
                    h: 160
                },
                (3840, 2160),
                (1920, 1080),
                0
            ),
            None
        );
        assert_eq!(
            map_rect(
                SourceRect {
                    x: 0,
                    y: 0,
                    w: 16,
                    h: 16
                },
                (3840, 2160),
                (1920, 1080),
                4
            ),
            None
        );
    }

    /// A brightness series: `base` with flashes of `level` for 6 frames at the given frames.
    fn series(n: usize, base: f64, level: f64, at: &[usize]) -> Vec<f64> {
        let mut s = vec![base; n];
        for &a in at {
            for x in s.iter_mut().skip(a).take(6) {
                *x = level;
            }
        }
        s
    }

    #[test]
    fn flash_onsets_found() {
        let s = series(600, 16.0, 235.0, &[90, 150, 210]);
        assert_eq!(flash_onsets(&s, MIN_FLASH_RANGE), Ok(vec![90, 150, 210]));
        // Dimmed by a system dialog: same onsets.
        let s = series(600, 8.0, 118.0, &[90, 150, 210]);
        assert_eq!(flash_onsets(&s, MIN_FLASH_RANGE), Ok(vec![90, 150, 210]));
        // A frame caught mid-transition below the midpoint does not move the onset.
        let mut s = series(600, 16.0, 235.0, &[90]);
        s[89] = 100.0;
        assert_eq!(flash_onsets(&s, MIN_FLASH_RANGE), Ok(vec![90]));
        // Starting bright does not count as an onset.
        let s = series(300, 16.0, 235.0, &[0, 100]);
        assert_eq!(flash_onsets(&s, MIN_FLASH_RANGE), Ok(vec![100]));
    }

    #[test]
    fn flash_not_visible() {
        let s = series(600, 16.0, 30.0, &[90, 150]);
        assert_eq!(flash_onsets(&s, MIN_FLASH_RANGE), Err(14.0));
        assert_eq!(flash_onsets(&[], MIN_FLASH_RANGE), Err(0.0));
    }

    fn track(n: usize, noise: u16, clicks: &[(usize, u16)]) -> Vec<u16> {
        // Deterministic "noise": a small saw.
        let mut t: Vec<u16> = (0..n).map(|i| (i as u16 % 7) * noise / 7).collect();
        for &(at, peak) in clicks {
            for k in 0..960 {
                let env = (k.min(959 - k) as f64 / 48.0).min(1.0);
                t[at + k] = (peak as f64 * env * ((k % 48) as f64 / 47.0)) as u16;
            }
        }
        t
    }

    #[test]
    fn click_onsets_found() {
        let hold = 24_000;
        let t = track(
            200_000,
            0,
            &[(48_000, 1000), (96_000, 1000), (144_000, 1000)],
        );
        let on = click_onsets(&t, CLICK_FRACTION, hold);
        assert_eq!(on.len(), 3);
        for (o, want) in on.iter().zip([48_000, 96_000, 144_000]) {
            assert!(*o >= want && *o < want + 48, "{o} vs {want}");
        }
        // A noise floor under 25 % of the peak does not trigger.
        let t = track(200_000, 200, &[(48_000, 1000), (96_000, 1000)]);
        assert_eq!(click_onsets(&t, CLICK_FRACTION, hold).len(), 2);
        // Silence: nothing.
        assert!(click_onsets(&vec![0u16; 1000], CLICK_FRACTION, hold).is_empty());
    }

    #[test]
    fn click_missing_and_holdoff() {
        let hold = 24_000;
        // One event missing: two found.
        let t = track(200_000, 0, &[(48_000, 1000), (144_000, 1000)]);
        assert_eq!(click_onsets(&t, CLICK_FRACTION, hold).len(), 2);
        // A track that was not routed: silence, nothing found.
        assert!(click_onsets(&track(200_000, 0, &[]), CLICK_FRACTION, hold).is_empty());
        // An extra spike 100 ms after a click is inside the hold-off.
        let mut t = track(200_000, 0, &[(48_000, 1000), (144_000, 1000)]);
        t[48_000 + 4_800] = 1000;
        assert_eq!(click_onsets(&t, CLICK_FRACTION, hold).len(), 2);
        // The same spike 600 ms later is a separate onset.
        t[48_000 + 28_800] = 1000;
        assert_eq!(click_onsets(&t, CLICK_FRACTION, hold).len(), 3);
    }

    #[test]
    fn statistics() {
        let s = summarize(&[3.0, -1.0, 2.0, 10.0]).unwrap();
        assert_eq!(s.median, 2.5);
        assert_eq!(s.mean, 3.5);
        assert_eq!((s.min, s.max, s.spread), (-1.0, 10.0, 11.0));
        let s = summarize(&[5.0, 1.0, 3.0]).unwrap();
        assert_eq!(s.median, 3.0);
        assert_eq!(summarize(&[]), None);
    }

    #[test]
    fn errors_and_verdict() {
        // Audio 10 ms late in the clip, video exact.
        let e = event_errors(&EventTimes {
            flash_clip: 2.0,
            click_clip: 2.06,
            flash_helper: 2.0,
            click_helper: 2.05,
        });
        assert!((e.av - 10.0).abs() < 1e-9);
        assert!(e.video.abs() < 1e-9);
        assert!((e.audio - 10.0).abs() < 1e-9);
        assert!((e.produced_gap - 50.0).abs() < 1e-9);

        let ok = summarize(&[1.0, 5.0, 12.0]).unwrap();
        assert!(verdict(&ok, 16.667).is_ok());
        let late = summarize(&[25.0, 26.0, 27.0]).unwrap();
        assert!(verdict(&late, 16.667).unwrap_err().contains("median"));
        let wide = summarize(&[-13.0, 0.0, 13.0]).unwrap();
        assert!(verdict(&wide, 16.667).unwrap_err().contains("spread"));
        // Exactly 1.5 frames passes.
        let edge = summarize(&[0.0, 25.0]).unwrap();
        assert!(verdict(&edge, 16.666_666_7).is_ok());
    }

    #[test]
    fn json_shape() {
        let errs = vec![
            EventErrors {
                av: 1.0,
                video: -2.0,
                audio: -1.0,
                produced_gap: 40.0,
            },
            EventErrors {
                av: 3.0,
                video: 0.0,
                audio: 3.0,
                produced_gap: 41.0,
            },
        ];
        let s = summaries(&errs).unwrap();
        let v = result_json(true, None, 60, "vblank", Some((&errs, &s)));
        let text = v.to_string();
        let back: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(back["pass"], true);
        assert!(back["reason"].is_null());
        assert_eq!(back["events"], 2);
        assert_eq!(back["frame_interval_ms"], 16.67);
        assert_eq!(back["av_error_ms"]["median"], 2.0);
        assert_eq!(back["video_error_ms"]["values"], json!([-2.0, 0.0]));
        assert_eq!(back["audio_error_ms"]["spread"], 4.0);
        let v = result_json(false, Some("no click"), 60, "vblank", None);
        assert_eq!(v["reason"], "no click");
        assert!(v.get("av_error_ms").is_none());
        let lines = report_lines(&errs, &s, 16.67);
        assert_eq!(lines.len(), 1 + 2 + 1 + 3 + 1);
    }
}
