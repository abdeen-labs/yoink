// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! `yoinkd selftest sync`: records a helper process that flashes a small window and plays a click
//! at known times (architecture 11.6), saves the clip through the normal save path, decodes the
//! window's region and the Game track with FFmpeg into memory, and compares where flash and click
//! are in the clip with when the helper produced them.
//!
//! The helper is this process's child, so the routing policy has an empty own-process list (the
//! recorder never records its own descendants), the helper as the game, "game only", and only
//! the known audio routers excluded. Settings are defaults in memory; nothing is read from or
//! written to the profile. The clip lives in `%TEMP%\yoink-selftest-<pid>\` and is deleted.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use yoink_audio::router::KNOWN_AUDIO_ROUTERS;
use yoink_media::{HNS_PER_SEC, Hns, TrackId};
use yoink_proto::settings::{GameAudioSource, Settings};
use yoink_proto::status::RecorderState;

use crate::helper_proc::HelperProcess;
use crate::pipeline::Pipeline;
use crate::saver::Saver;
use crate::supervisor::save_source;
use crate::sync_analysis::{self as an, EventTimes, SourceRect};
use crate::sync_proto::{self, FlashSource, GO, HelperLine};
use crate::{args, config, ffmpeg_find, logger, sync_decode};

/// Exit code when FFmpeg is missing.
pub const EXIT_SKIPPED: i32 = 3;
/// Longest wait for the pipeline to buffer.
const BUFFER_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest wait for the helper to be routed to Game.
const ROUTE_TIMEOUT: Duration = Duration::from_secs(10);
/// Recording continues this long after the helper's `done`.
const AFTER_DONE: Duration = Duration::from_millis(700);

/// What the helper reported for one event, on the pipeline clock.
struct Produced {
    flash: Hns,
    click: Hns,
    source: FlashSource,
}

/// Everything the analysis needs from the recording phase.
struct Recording {
    clip: PathBuf,
    clip_start: Hns,
    produced: Vec<Produced>,
    rect: SourceRect,
    source_size: (u32, u32),
    out_size: (u32, u32),
    fps: u32,
    routing: String,
}

/// Why the test failed, with what is known for the JSON line.
struct Failure {
    reason: String,
    fps: u32,
    source: &'static str,
}

impl From<String> for Failure {
    fn from(reason: String) -> Self {
        Failure {
            reason,
            fps: 0,
            source: "none",
        }
    }
}

/// Runs the self-test; returns the exit code (0 pass, 1 fail, 3 skipped).
pub fn run(keep: bool, events: u32) -> i32 {
    let _ = logger::install(None, true);
    logger::install_panic_hook();
    let ffmpeg = match ffmpeg_find::find_ffmpeg() {
        Ok(p) => p,
        Err(looked) => {
            let list: Vec<String> = looked.iter().map(|p| p.display().to_string()).collect();
            println!(
                "selftest sync: SKIPPED (FFmpeg not found; looked in {})",
                if list.is_empty() {
                    "no place (YOINK_FFMPEG and PATH unset)".to_string()
                } else {
                    list.join(", ")
                }
            );
            return EXIT_SKIPPED;
        }
    };
    println!("ffmpeg: {}", ffmpeg.display());
    let dir = std::env::temp_dir().join(format!("yoink-selftest-{}", std::process::id()));
    let result = record(&dir, events).and_then(|rec| analyse(&ffmpeg, &rec, keep));
    let code = match result {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(Failure {
            reason,
            fps,
            source,
        }) => {
            let v = an::result_json(false, Some(&reason), fps, source, None);
            println!("selftest sync: {v}");
            println!("selftest sync: FAIL: {reason}");
            1
        }
    };
    if keep {
        println!("clip kept in {}", dir.display());
    } else if let Err(e) = remove_dir(&dir) {
        println!("warning: could not delete {}: {e}", dir.display());
    }
    log::logger().flush();
    code
}

fn remove_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Waits until the helper holds a session routed to Game and the Game track has a feed. Returns
/// a description of the routing state; the error carries it too.
fn wait_routed(pipeline: &Pipeline, hpid: u32) -> Result<String, String> {
    let t = Instant::now();
    loop {
        let routes = pipeline.audio_routes();
        let helper = routes.iter().find(|(p, _)| p.pid == hpid).map(|(_, t)| *t);
        // The only caller of the engine's stats in this process.
        let game = pipeline
            .audio_stats_resetting_peaks()
            .map(|ts| ts[TrackId::Game.index()].clone());
        let (feeds, desc) = game
            .as_ref()
            .map(|g| (g.feeds, g.description.clone()))
            .unwrap_or((0, "no audio engine".into()));
        let state = format!(
            "helper session {}; Game track: {feeds} feed(s), \"{desc}\"; {} audio processes seen",
            match helper {
                None => "not seen".to_string(),
                Some(None) => "seen, not recorded".to_string(),
                Some(Some(t)) => format!("routed to {}", t.name()),
            },
            routes.len()
        );
        if helper == Some(Some(TrackId::Game)) && feeds >= 1 {
            return Ok(state);
        }
        if t.elapsed() > ROUTE_TIMEOUT {
            return Err(format!(
                "the helper was not routed to the Game track within {} s ({state})",
                ROUTE_TIMEOUT.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Runs the helper and the pipeline, produces the events, saves the clip. Always stops the
/// pipeline and ends the helper before returning.
fn record(dir: &Path, events: u32) -> Result<Recording, Failure> {
    let mut settings = Settings::default();
    settings.replay.seconds = events + 4;
    settings.general.clips_dir = Some(dir.display().to_string());
    settings.audio.game.source = GameAudioSource::GameOnly;

    let mut helper =
        HelperProcess::spawn(&[args::SYNC_HELPER_CMD, "--events", &events.to_string()])?;
    let rect = helper.wait_for(Duration::from_secs(10), |l| match HelperLine::parse(l) {
        Some(HelperLine::Rect { x, y, w, h }) => Some(SourceRect { x, y, w, h }),
        _ => None,
    })?;
    helper.wait_for(Duration::from_secs(10), |l| {
        (HelperLine::parse(l) == Some(HelperLine::Ready)).then_some(())
    })?;
    let hpid = helper.pid();
    println!(
        "helper: pid {hpid}, window {}x{} at {},{} (physical pixels)",
        rect.w, rect.h, rect.x, rect.y
    );

    let mut policy = config::routing_policy(&settings, Some(hpid), std::process::id());
    policy.own_pids.clear();
    policy.game_all_other = false;
    policy.exclude = KNOWN_AUDIO_ROUTERS.iter().map(|s| s.to_string()).collect();
    let pipeline =
        Pipeline::start_with_policy(&settings, policy).map_err(|e| format!("pipeline: {e}"))?;
    let info = pipeline.info().clone();
    println!(
        "pipeline: {}x{} @ {} fps, {} kbps, encoder \"{}\"",
        info.width, info.height, info.fps, info.bitrate_kbps, info.encoder
    );
    let fail = |pipeline: Pipeline, reason: String| -> Failure {
        pipeline.stop();
        Failure {
            reason,
            fps: info.fps,
            source: "none",
        }
    };

    // Buffering, then the helper on Game.
    let t = Instant::now();
    while pipeline.state() != RecorderState::Buffering {
        if let Some(e) = pipeline.failure() {
            return Err(fail(pipeline, format!("pipeline failed: {e}")));
        }
        if t.elapsed() > BUFFER_TIMEOUT {
            let reason = "the pipeline did not start buffering within 15 s".to_string();
            return Err(fail(pipeline, reason));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let routing = match wait_routed(&pipeline, hpid) {
        Ok(r) => r,
        Err(e) => return Err(fail(pipeline, e)),
    };
    println!("routing: {routing}");

    // The events.
    if let Err(e) = helper.send(GO) {
        return Err(fail(pipeline, e));
    }
    let clock = **pipeline.clock();
    let mut produced = Vec::new();
    let timeout = sync_proto::LEAD_IN + sync_proto::EVENT_SPACING * events + Duration::from_secs(5);
    let got = helper.wait_for(timeout, |l| match HelperLine::parse(l) {
        Some(HelperLine::Event {
            flash_qpc,
            click_qpc,
            source,
            ..
        }) => {
            produced.push(Produced {
                flash: clock.qpc_to_hns(flash_qpc),
                click: clock.qpc_to_hns(click_qpc),
                source,
            });
            None
        }
        Some(HelperLine::Done) => Some(()),
        _ => None,
    });
    if let Err(e) = got {
        let reason = format!("helper: {e} ({} events reported)", produced.len());
        return Err(fail(pipeline, reason));
    }
    std::thread::sleep(AFTER_DONE);

    // Save through the normal path.
    let saver = Saver::new(dir.to_owned(), Box::new(|_| {}));
    saver.set_source(Some(save_source(&pipeline)));
    let saved = match saver.save("selftest sync") {
        Ok(h) => h
            .join()
            .map_err(|_| "the saver thread panicked".to_string()),
        Err(e) => Err(format!("save not started: {e:?}")),
    };
    saver.set_source(None);
    let v = pipeline.video();
    let (repeated, dropped) = (
        v.repeated.load(Ordering::Relaxed),
        v.dropped.load(Ordering::Relaxed),
    );
    let capture = v.snapshot().capture;
    let tracks = pipeline.audio_stats_resetting_peaks();
    pipeline.stop();
    let helper_exit = helper.finish();
    if let Some(ts) = &tracks {
        let g = &ts[TrackId::Game.index()];
        println!(
            "during the run: frames repeated {repeated}, dropped {dropped}; Game track gaps {}, \
             overlaps {}, late {}, untrusted stamps {}; helper exit code {helper_exit:?}",
            g.gaps, g.overlaps, g.late, g.untrusted_stamps
        );
    }
    let saved = saved?.map_err(|e| format!("save: {e}"))?;
    let clip_start = saver
        .last_clip_start_pts()
        .ok_or_else(|| "the saver did not record the clip start".to_string())?;
    println!(
        "saved {:.3} s, {} bytes; clip starts at {:.3} s on the pipeline clock",
        saved.duration_s,
        saved.bytes,
        clip_start as f64 / HNS_PER_SEC as f64
    );
    if capture.source_width == 0 || capture.source_height == 0 {
        return Err(Failure {
            reason: "the capture did not report its source size".into(),
            fps: info.fps,
            source: "none",
        });
    }
    Ok(Recording {
        clip: PathBuf::from(&saved.path),
        clip_start,
        produced,
        rect,
        source_size: (capture.source_width, capture.source_height),
        out_size: (info.width, info.height),
        fps: info.fps,
        routing,
    })
}

/// Decodes, finds the onsets, prints the table and the verdict (`Ok(pass)`).
fn analyse(ffmpeg: &Path, rec: &Recording, keep: bool) -> Result<bool, Failure> {
    let fps = rec.fps.max(1);
    let source = if rec.produced.iter().any(|p| p.source == FlashSource::Flush) {
        "flush"
    } else {
        "vblank"
    };
    let failure = |reason: String| Failure {
        reason,
        fps,
        source,
    };
    if source == "flush" {
        println!(
            "note: DwmGetCompositionTimingInfo was not usable for at least one event; flash times \
             are the QPC time right after DwmFlush returned"
        );
    }
    let crop = an::map_rect(rec.rect, rec.source_size, rec.out_size, an::CROP_MARGIN).ok_or_else(
        || failure("the flash window is not visible in the recording (off-screen?)".into()),
    )?;
    println!(
        "decoding: window region {}x{} at {},{} of the {}x{} picture (source {}x{})",
        crop.w,
        crop.h,
        crop.x,
        crop.y,
        rec.out_size.0,
        rec.out_size.1,
        rec.source_size.0,
        rec.source_size.1
    );
    let series = sync_decode::brightness_series(ffmpeg, &rec.clip, crop, fps).map_err(&failure);
    let envelope = series
        .as_ref()
        .ok()
        .map(|_| sync_decode::game_envelope(ffmpeg, &rec.clip).map_err(&failure));
    if !keep {
        let _ = std::fs::remove_file(&rec.clip);
    } else {
        println!("clip: {}", rec.clip.display());
    }
    let series = series?;
    let envelope = envelope.expect("decoded after the video")?;

    let flashes = an::flash_onsets(&series, an::MIN_FLASH_RANGE).map_err(|range| {
        failure(format!(
            "the flash window is not visible in the recording (covered or off-screen?): \
             brightness range {range:.1}, at least {} needed",
            an::MIN_FLASH_RANGE
        ))
    })?;
    let holdoff = (an::CLICK_HOLDOFF_S * sync_proto::CLICK_RATE as f64) as usize;
    let clicks = an::click_onsets(&envelope, an::CLICK_FRACTION, holdoff);
    if clicks.is_empty() {
        return Err(failure(format!(
            "the Game track does not contain the click (routing: {})",
            rec.routing
        )));
    }
    let n = rec.produced.len();
    if flashes.len() != n || clicks.len() != n {
        return Err(failure(format!(
            "found {} flashes and {} clicks in the clip, the helper produced {n} events",
            flashes.len(),
            clicks.len()
        )));
    }
    let detect = sync_proto::click_detection_offset(an::CLICK_FRACTION) as f64
        / sync_proto::CLICK_RATE as f64;
    let to_s = |t: Hns| (t - rec.clip_start) as f64 / HNS_PER_SEC as f64;
    let errors: Vec<an::EventErrors> = rec
        .produced
        .iter()
        .zip(flashes.iter().zip(&clicks))
        .map(|(p, (&f, &c))| {
            an::event_errors(&EventTimes {
                flash_clip: f as f64 / fps as f64,
                click_clip: c as f64 / sync_proto::CLICK_RATE as f64 - detect,
                flash_helper: to_s(p.flash),
                click_helper: to_s(p.click),
            })
        })
        .collect();
    let s = an::summaries(&errors).ok_or_else(|| failure("no events".into()))?;
    let interval_ms = 1000.0 / fps as f64;
    for l in an::report_lines(&errors, &s, interval_ms) {
        println!("{l}");
    }
    let verdict = an::verdict(&s.av, interval_ms);
    let v = an::result_json(
        verdict.is_ok(),
        verdict.as_ref().err().map(String::as_str),
        fps,
        source,
        Some((&errors, &s)),
    );
    println!("selftest sync: {v}");
    match verdict {
        Ok(()) => {
            println!("selftest sync: PASS");
            Ok(true)
        }
        Err(reason) => {
            println!("selftest sync: FAIL: {reason}");
            Ok(false)
        }
    }
}
