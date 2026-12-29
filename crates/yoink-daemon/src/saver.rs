// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Saving a clip (architecture 11.3): wait for the tracks to reach the hotkey time, snapshot the
//! ring, write `<name>.mp4.part`, sync, rename. One save at a time, on a `yoink-saver` thread.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use yoink_media::{HNS_PER_SEC, Hns, ReplayRing};
use yoink_proto::clip::{
    APP_NAME, ClipGame, ClipMetadata, ClipTrack, ClipVideo, DateTime, TrackRole,
    clip_relative_path, format_utc_iso, uuid_v4_from_bytes,
};
use yoink_proto::ipc::ErrorCode;
use yoink_proto::status::ClipSaved;
use yoink_win::QpcClock;

use crate::fullscreen_guard::{HiddenAt, picture_frozen};
use crate::wintime;

/// Longest wait for the tracks to reach the hotkey time.
const TRACK_WAIT: Duration = Duration::from_millis(400);
/// Poll interval of that wait.
const TRACK_POLL: Duration = Duration::from_millis(10);
/// Rename attempts (antivirus and indexers hold new files open) and their spacing.
const RENAME_TRIES: u32 = 20;
const RENAME_SPACING: Duration = Duration::from_millis(200);

/// What a save needs from the running pipeline. Set when a pipeline starts, cleared when it
/// stops. Holds `Arc`s only; nothing here blocks the video or audio thread.
#[derive(Clone)]
pub struct SaveSource {
    /// The pipeline's ring.
    pub ring: Arc<ReplayRing>,
    /// The pipeline's clock.
    pub clock: Arc<QpcClock>,
    /// Video description for the metadata.
    pub video: ClipVideo,
    /// Replay length requested.
    pub seconds: u32,
    /// The captured display's live HDR state: `video.hdr_tonemapped` is taken from it when the
    /// save is asked for (None: keep `video` as it is).
    pub hdr: Option<HdrNow>,
    /// The latest frame-slot time the picture was hidden by the fullscreen guard
    /// (`VideoShared::picture_hidden_at`): `video.picture_frozen` is decided from it and the
    /// clip's start (None: never frozen).
    pub picture_hidden_at: Option<Arc<HiddenAt>>,
}

/// The live HDR state of a pipeline and its tonemap setting.
#[derive(Clone)]
pub struct HdrNow {
    /// Set by the video thread (`VideoShared::hdr`).
    pub source: Arc<AtomicBool>,
    /// `video.hdr_tonemap` of the run.
    pub tonemap: bool,
}

impl HdrNow {
    /// `hdr_tonemapped` for a clip saved now.
    pub fn tonemapped(&self) -> bool {
        hdr_tonemapped(self.source.load(Ordering::Acquire), self.tonemap)
    }
}

/// A clip is tonemapped when the display was in HDR mode at the time of the save and tonemapping
/// is on. Pure.
pub fn hdr_tonemapped(source_hdr: bool, tonemap: bool) -> bool {
    source_hdr && tonemap
}

/// Why a save failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveError {
    /// `buffer_empty` or `save_failed`.
    pub code: ErrorCode,
    /// Details.
    pub message: String,
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

/// Why a save request was not started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveRejected {
    /// Another save is running.
    Busy,
    /// No pipeline is running.
    NotBuffering,
}

/// Result callback, called on the saver thread when a save ends.
pub type SaveDone = Box<dyn Fn(&Result<ClipSaved, SaveError>) + Send + Sync>;

/// The save entry point shared by everything that can trigger a save.
pub struct Saver {
    busy: AtomicBool,
    /// Pipeline-clock pts of the first video sample of the last saved clip (`i64::MIN` = none).
    /// Internal, for `selftest sync`; not part of the IPC result.
    last_start_pts: AtomicI64,
    source: Mutex<Option<SaveSource>>,
    /// Pipeline-clock end of the last saved clip (`i64::MIN` = none from this pipeline).
    last_end_pts: AtomicI64,
    /// `replay.only_new`: a clip starts no earlier than the end of the last one (D-64).
    only_new: AtomicBool,
    /// Where the next save writes (changed live by `general.clips_dir`).
    clips_dir: Mutex<PathBuf>,
    done: SaveDone,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Saver {
    /// A saver writing under `clips_dir`, reporting every finished save to `done`.
    pub fn new(clips_dir: PathBuf, done: SaveDone) -> Arc<Self> {
        Arc::new(Self {
            busy: AtomicBool::new(false),
            last_start_pts: AtomicI64::new(i64::MIN),
            source: Mutex::new(None),
            last_end_pts: AtomicI64::new(i64::MIN),
            only_new: AtomicBool::new(false),
            clips_dir: Mutex::new(clips_dir),
            done,
        })
    }

    /// Changes the clips folder; the next save writes there.
    pub fn set_clips_dir(&self, dir: PathBuf) {
        *lock(&self.clips_dir) = dir;
    }

    /// Applies `replay.only_new`; the next save follows it.
    pub fn set_only_new(&self, on: bool) {
        self.only_new.store(on, Ordering::Release);
    }

    /// Sets (or clears) what saves read from. A new pipeline has a clock of its own and an empty
    /// ring, so the end of the last clip means nothing to it.
    pub fn set_source(&self, source: Option<SaveSource>) {
        let mut current = lock(&self.source);
        self.last_end_pts.store(i64::MIN, Ordering::Release);
        *current = source;
    }

    /// The pipeline-clock time of the last saved clip's first video sample (its time zero).
    pub fn last_clip_start_pts(&self) -> Option<Hns> {
        Some(self.last_start_pts.load(Ordering::Acquire)).filter(|&p| p != i64::MIN)
    }

    /// Starts a save, callable from any thread. The hotkey time is taken here, before the
    /// thread is spawned. Returns the saver thread's handle; a request while a save runs is
    /// rejected (`Busy`).
    pub fn save(
        self: &Arc<Self>,
        reason: &str,
    ) -> Result<JoinHandle<Result<ClipSaved, SaveError>>, SaveRejected> {
        self.save_seconds(reason, None, None)
    }

    /// [`save`](Self::save) of the last `seconds` seconds: `None`, or more than the configured
    /// replay length, saves the configured length. `game` is the game the clip is named after,
    /// taken by the caller when the save is asked for (None: a `Desktop` clip).
    pub fn save_seconds(
        self: &Arc<Self>,
        reason: &str,
        seconds: Option<u32>,
        game: Option<ClipGame>,
    ) -> Result<JoinHandle<Result<ClipSaved, SaveError>>, SaveRejected> {
        let Some(mut src) = lock(&self.source).clone() else {
            log::warn!("save ({reason}) ignored: not buffering");
            return Err(SaveRejected::NotBuffering);
        };
        let t_hot = src.clock.now();
        if let Some(h) = &src.hdr {
            src.video.hdr_tonemapped = h.tonemapped();
        }
        // As it is at the hotkey time, the clip's end.
        let hidden_at = src.picture_hidden_at.as_ref().and_then(|h| h.get());
        src.seconds = clip_seconds(src.seconds, seconds);
        if self.busy.swap(true, Ordering::AcqRel) {
            log::info!("save ({reason}) ignored: a save is already running");
            return Err(SaveRejected::Busy);
        }
        match &game {
            Some(g) => log::info!("save requested ({reason}; game {} / {})", g.name, g.exe),
            None => log::info!("save requested ({reason})"),
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("yoink-saver".into())
            .spawn(move || {
                let r = me.run(&src, t_hot, hidden_at, game.as_ref());
                match &r {
                    Ok(c) => log::info!("clip saved: {}", c.path),
                    Err(e) => log::error!("save failed: {e}"),
                }
                (me.done)(&r);
                me.busy.store(false, Ordering::Release);
                r
            });
        spawned.map_err(|e| {
            log::error!("could not start the saver thread: {e}");
            self.busy.store(false, Ordering::Release);
            SaveRejected::Busy
        })
    }

    fn run(
        &self,
        src: &SaveSource,
        t_hot: Hns,
        hidden_at: Option<Hns>,
        game: Option<&ClipGame>,
    ) -> Result<ClipSaved, SaveError> {
        let t0 = Instant::now();
        let reached = wait_for_tracks(&src.ring, t_hot);
        let wait_ms = t0.elapsed().as_millis();
        if !reached {
            log::warn!("save: tracks did not reach the hotkey time within 400 ms; saving anyway");
        }
        let last_end = Some(self.last_end_pts.load(Ordering::Acquire))
            .filter(|&p| p != i64::MIN && self.only_new.load(Ordering::Acquire));
        let from = clip_from(t_hot, src.seconds, last_end);
        let snap = src
            .ring
            .snapshot_from(from, t_hot)
            .ok_or_else(|| SaveError {
                code: ErrorCode::BufferEmpty,
                message: "nothing has been recorded yet".into(),
            })?;
        let utc = wintime::utc_now();
        let local = wintime::local_now();
        let clip_id = new_clip_id();
        let video = ClipVideo {
            picture_frozen: picture_frozen(hidden_at, snap.start_pts),
            ..src.video.clone()
        };
        if video.picture_frozen {
            log::info!("save: the clip includes a time the fullscreen guard hid the picture");
        }
        let meta = build_metadata(&clip_id, &utc.dt, src.seconds, &video, game);
        let json = serde_json::to_string(&meta).map_err(|e| failed(format!("metadata: {e}")))?;
        let dir = lock(&self.clips_dir).clone();
        let path = free_clip_path(&dir, game.map(|g| g.name.as_str()), &local.dt, |p| {
            p.exists()
        })
        .ok_or_else(|| failed("no free file name".into()))?;
        let t_write = Instant::now();
        let report = write_atomically(&path, |f| {
            yoink_mp4::write_clip(&snap, &json, &mut *f)
                .map_err(|e| io::Error::other(e.to_string()))
        })
        .map_err(|e| failed(format!("{}: {e}", path.display())))?;
        let write_ms = t_write.elapsed().as_millis();
        self.last_start_pts.store(snap.start_pts, Ordering::Release);
        self.note_end(&src.ring, t_hot.min(snap.start_pts + report.duration));
        drop(snap);
        let saved = clip_saved(
            &path,
            clip_id,
            report.duration,
            report.bytes,
            &meta,
            t0.elapsed().as_millis() as u64,
        );
        log::info!(
            "save: {} ({:.2} s, {} bytes, {} video samples, audio frames {:?}); wait {wait_ms} ms, \
             write {write_ms} ms",
            saved.path,
            saved.duration_s,
            saved.bytes,
            report.video_samples,
            report.audio_frames
        );
        notify_saved(&saved);
        Ok(saved)
    }

    /// Remembers where the clip just saved from `ring` ended, unless that pipeline has been
    /// replaced while the clip was written: the time would be of another clock.
    fn note_end(&self, ring: &Arc<ReplayRing>, end: Hns) {
        let current = lock(&self.source);
        if current.as_ref().is_some_and(|s| Arc::ptr_eq(&s.ring, ring)) {
            self.last_end_pts.store(end, Ordering::Release);
        }
    }
}

/// Saver-thread hook after a successful write. The `clip.saved` event, and later the toast and
/// the sound, are driven from the main thread instead (`App::on_saved`, through the `done`
/// callback). Nothing to do here.
fn notify_saved(_saved: &ClipSaved) {}

/// The `clip.saved` result: the game's name comes from the clip's metadata (None for Desktop).
pub fn clip_saved(
    path: &Path,
    clip_id: String,
    duration: Hns,
    bytes: u64,
    meta: &ClipMetadata,
    save_ms: u64,
) -> ClipSaved {
    ClipSaved {
        path: path.display().to_string(),
        clip_id,
        duration_s: duration as f64 / HNS_PER_SEC as f64,
        bytes,
        game: meta.game.as_ref().map(|g| g.name.clone()),
        created_utc: meta.created_utc.clone(),
        save_ms,
    }
}

/// Seconds to save: the request, capped at the configured length (at least 1).
pub fn clip_seconds(configured: u32, requested: Option<u32>) -> u32 {
    requested.map_or(configured, |r| r.clamp(1, configured.max(1)))
}

/// Where a clip of the last `seconds` before `t_hot` starts: not before `last_end`, the end of the
/// clip saved before it, when there is one to respect. Pure.
pub fn clip_from(t_hot: Hns, seconds: u32, last_end: Option<Hns>) -> Hns {
    let from = t_hot.saturating_sub(Hns::from(seconds) * HNS_PER_SEC);
    last_end.map_or(from, |e| from.max(e.min(t_hot)))
}

fn failed(message: String) -> SaveError {
    SaveError {
        code: ErrorCode::SaveFailed,
        message,
    }
}

/// Polls the ring every 10 ms, at most 400 ms, until the video and every audio track that holds
/// data end at or after `t_hot`. Returns whether they did.
pub fn wait_for_tracks(ring: &ReplayRing, t_hot: Hns) -> bool {
    let deadline = Instant::now() + TRACK_WAIT;
    loop {
        let s = ring.stats();
        let video_ok = s.video_end_pts >= t_hot;
        let audio_ok = s.audio_end_pts.iter().all(|&e| e == 0 || e >= t_hot);
        if video_ok && audio_ok {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(TRACK_POLL);
    }
}

/// A new random v4 clip id.
pub fn new_clip_id() -> String {
    let mut b = [0u8; 16];
    if let Err(e) = yoink_win::util::random_bytes(&mut b) {
        log::warn!("random_bytes failed: {e}; using a time-based id");
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        b = (t ^ (std::process::id() as u128) << 64).to_le_bytes();
    }
    uuid_v4_from_bytes(b)
}

/// The metadata stored in the clip.
pub fn build_metadata(
    clip_id: &str,
    utc: &DateTime,
    requested_seconds: u32,
    video: &ClipVideo,
    game: Option<&ClipGame>,
) -> ClipMetadata {
    ClipMetadata {
        app: APP_NAME.to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        clip_id: clip_id.to_owned(),
        created_utc: format_utc_iso(utc),
        game: game.cloned(),
        requested_seconds,
        video: video.clone(),
        tracks: TrackRole::ALL
            .into_iter()
            .map(ClipTrack::standard)
            .collect(),
    }
}

/// `<name>.part` next to `path`.
pub fn part_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

/// The first free clip path for `local` under `dir`, in the game's folder (`None`: Desktop):
/// no suffix, then ` (2)`, ` (3)`, ... A name is free when neither it nor its `.part` exists.
pub fn free_clip_path(
    dir: &Path,
    game: Option<&str>,
    local: &DateTime,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    for collision in std::iter::once(0).chain(2..10_000) {
        let p = dir.join(clip_relative_path(game, local, collision));
        if !exists(&p) && !exists(&part_path(&p)) {
            return Some(p);
        }
    }
    None
}

/// Writes `path` through `<path>.part`: `write` fills the file, then it is synced and renamed
/// (retried, then copy + delete). The `.part` file never survives an error.
pub fn write_atomically<T>(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<T>,
) -> io::Result<T> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let part = part_path(path);
    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)?;
        let v = write(&mut f)?;
        f.sync_all()?;
        drop(f);
        rename_with_retry(&part, path)?;
        Ok(v)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn rename_with_retry(from: &Path, to: &Path) -> io::Result<()> {
    let mut last = None;
    for i in 0..RENAME_TRIES {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if i == 0 {
                    log::warn!("rename {} failed: {e}; retrying", from.display());
                }
                last = Some(e);
                std::thread::sleep(RENAME_SPACING);
            }
        }
    }
    log::warn!(
        "rename failed {RENAME_TRIES} times ({:?}); copying instead",
        last.map(|e| e.to_string())
    );
    fs::copy(from, to)?;
    fs::remove_file(from)
}

/// Deletes `*.mp4.part` files older than `min_age` in `clips_dir` and its direct subfolders
/// (leftovers of a crash during a save; architecture 10). Returns how many were deleted.
pub fn remove_stale_parts(clips_dir: &Path, min_age: Duration) -> usize {
    let mut removed = 0;
    let Ok(top) = fs::read_dir(clips_dir) else {
        return 0;
    };
    let mut dirs = vec![clips_dir.to_owned()];
    dirs.extend(top.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    for d in dirs {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let stale = p.to_string_lossy().ends_with(".mp4.part")
                && e.metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age >= min_age);
            if stale {
                match fs::remove_file(&p) {
                    Ok(()) => {
                        log::info!("removed leftover {}", p.display());
                        removed += 1;
                    }
                    Err(err) => log::warn!("could not remove leftover {}: {err}", p.display()),
                }
            }
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("yoinkd-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn when() -> DateTime {
        DateTime {
            year: 2026,
            month: 12,
            day: 17,
            hour: 21,
            minute: 4,
            second: 33,
        }
    }

    #[test]
    fn collision_free_names() {
        let dir = temp_dir("names");
        let t = when();
        let p1 = free_clip_path(&dir, None, &t, |p| p.exists()).unwrap();
        assert_eq!(
            p1,
            dir.join("Desktop").join("Desktop 2026-12-17 21-04-33.mp4")
        );
        fs::create_dir_all(p1.parent().unwrap()).unwrap();
        fs::write(&p1, b"x").unwrap();
        let p2 = free_clip_path(&dir, None, &t, |p| p.exists()).unwrap();
        assert_eq!(
            p2.file_name().unwrap(),
            "Desktop 2026-12-17 21-04-33 (2).mp4"
        );
        // A pending .part also blocks its name.
        fs::write(part_path(&p2), b"x").unwrap();
        let p3 = free_clip_path(&dir, None, &t, |p| p.exists()).unwrap();
        assert_eq!(
            p3.file_name().unwrap(),
            "Desktop 2026-12-17 21-04-33 (3).mp4"
        );
        assert_eq!(free_clip_path(&dir, None, &t, |_| true), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atomic_write_leaves_no_part() {
        let dir = temp_dir("write");
        let path = dir.join("Desktop").join("a.mp4");
        let n = write_atomically(&path, |f| f.write_all(b"hello").map(|()| 5)).unwrap();
        assert_eq!(n, 5);
        assert_eq!(fs::read(&path).unwrap(), b"hello");
        assert!(!part_path(&path).exists());

        let bad = dir.join("Desktop").join("b.mp4");
        let r: io::Result<()> = write_atomically(&bad, |f| {
            f.write_all(b"partial")?;
            Err(io::Error::other("boom"))
        });
        assert!(r.is_err());
        assert!(!bad.exists());
        assert!(!part_path(&bad).exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stale_parts_are_removed() {
        let dir = temp_dir("parts");
        let sub = dir.join("Desktop");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a.mp4.part"), b"x").unwrap();
        fs::write(dir.join("b.mp4.part"), b"x").unwrap();
        fs::write(sub.join("c.mp4"), b"x").unwrap();
        // Too young to delete.
        assert_eq!(remove_stale_parts(&dir, Duration::from_secs(120)), 0);
        assert_eq!(remove_stale_parts(&dir, Duration::ZERO), 2);
        assert!(sub.join("c.mp4").exists());
        assert!(!sub.join("a.mp4.part").exists());
        assert_eq!(remove_stale_parts(&dir.join("missing"), Duration::ZERO), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hdr_tonemapped_follows_the_display_at_save_time() {
        assert!(hdr_tonemapped(true, true));
        assert!(!hdr_tonemapped(true, false));
        assert!(!hdr_tonemapped(false, true));
        assert!(!hdr_tonemapped(false, false));
        let live = Arc::new(AtomicBool::new(true));
        let h = HdrNow {
            source: live.clone(),
            tonemap: true,
        };
        assert!(h.tonemapped());
        // HDR switched off on the display while the pipeline keeps running.
        live.store(false, Ordering::Release);
        assert!(!h.tonemapped());
    }

    #[test]
    fn metadata_fields() {
        let video = ClipVideo {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 20_000,
            encoder: "NVIDIA H.264 Encoder MFT".into(),
            hdr_tonemapped: false,
            picture_frozen: false,
        };
        let m = build_metadata("id-1", &when(), 30, &video, None);
        assert_eq!(m.app, "Yoink");
        assert_eq!(m.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(m.clip_id, "id-1");
        assert_eq!(m.created_utc, "2026-12-17T21:04:33Z");
        assert_eq!(m.game, None);
        assert_eq!(m.requested_seconds, 30);
        assert_eq!(m.video, video);
        let roles: Vec<_> = m
            .tracks
            .iter()
            .map(|t| (t.index, t.role, t.name.as_str()))
            .collect();
        assert_eq!(
            roles,
            vec![
                (0, TrackRole::Game, "Game"),
                (1, TrackRole::Comms, "Comms"),
                (2, TrackRole::Mic, "Mic")
            ]
        );
        let json = serde_json::to_string(&m).unwrap();
        let back: ClipMetadata = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(v["game"].is_null());
    }

    #[test]
    fn game_clip_paths_and_metadata() {
        let dir = temp_dir("game-names");
        let t = when();
        let cs = ClipGame {
            name: "Counter-Strike 2".into(),
            exe: "cs2.exe".into(),
        };
        let folder = cs.name.as_str();
        let p = free_clip_path(&dir, Some(folder), &t, |p| p.exists()).unwrap();
        assert_eq!(
            p,
            dir.join("Counter-Strike 2")
                .join("Counter-Strike 2 2026-12-17 21-04-33.mp4")
        );
        // The folder is created on write; collisions get a suffix as for Desktop.
        write_atomically(&p, |f| f.write_all(b"x")).unwrap();
        let p2 = free_clip_path(&dir, Some(folder), &t, |p| p.exists()).unwrap();
        assert_eq!(
            p2.file_name().unwrap(),
            "Counter-Strike 2 2026-12-17 21-04-33 (2).mp4"
        );
        // Characters Windows forbids go through the existing sanitizing.
        let p = free_clip_path(&dir, Some("Half-Life: Alyx?"), &t, |p| p.exists()).unwrap();
        assert_eq!(
            p,
            dir.join("Half-Life Alyx")
                .join("Half-Life Alyx 2026-12-17 21-04-33.mp4")
        );
        // A name nothing survives of becomes the sanitizer's "Clip".
        let p = free_clip_path(&dir, Some("???"), &t, |p| p.exists()).unwrap();
        assert_eq!(p, dir.join("Clip").join("Clip 2026-12-17 21-04-33.mp4"));

        // Metadata carries name and exe.
        let m = build_metadata("id-2", &t, 30, &ClipVideo::default(), Some(&cs));
        assert_eq!(m.game, Some(cs.clone()));
        let v: serde_json::Value = serde_json::to_value(&m).unwrap();
        assert_eq!(v["game"]["name"], "Counter-Strike 2");
        assert_eq!(v["game"]["exe"], "cs2.exe");
        // clip.saved carries the name, or nothing for Desktop.
        let s = clip_saved(&p, "id-2".into(), 3 * HNS_PER_SEC, 10, &m, 5);
        assert_eq!(s.game.as_deref(), Some("Counter-Strike 2"));
        assert_eq!(s.duration_s, 3.0);
        assert_eq!(s.created_utc, "2026-12-17T21:04:33Z");
        let desktop = build_metadata("id-3", &t, 30, &ClipVideo::default(), None);
        assert_eq!(desktop.game, None);
        let s = clip_saved(&p, "id-3".into(), 0, 0, &desktop, 0);
        assert_eq!(s.game, None);
        assert!(serde_json::to_value(&s).unwrap()["game"].is_null());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn requested_seconds() {
        assert_eq!(clip_seconds(30, None), 30);
        assert_eq!(clip_seconds(30, Some(3)), 3);
        assert_eq!(clip_seconds(30, Some(30)), 30);
        assert_eq!(clip_seconds(30, Some(31)), 30);
        assert_eq!(clip_seconds(30, Some(0)), 1);
    }

    #[test]
    fn a_clip_starts_where_the_last_one_ended() {
        let s = HNS_PER_SEC;
        // Off, or the first clip: the whole length.
        assert_eq!(clip_from(100 * s, 60, None), 40 * s);
        // 10 seconds after the last clip: those 10 seconds.
        assert_eq!(clip_from(100 * s, 60, Some(90 * s)), 90 * s);
        // Longer ago than the replay length: the whole length again.
        assert_eq!(clip_from(100 * s, 60, Some(20 * s)), 40 * s);
        // Never past the clip's own end.
        assert_eq!(clip_from(100 * s, 60, Some(101 * s)), 100 * s);
    }

    /// A ring with `seconds` one-second GOPs of made-up video, on a clock of its own.
    fn source(seconds: i64) -> SaveSource {
        const SPS: &[u8] = &[
            0x67, 0x64, 0x00, 0x28, 0xac, 0xd9, 0x40, 0x78, 0x02, 0x27, 0xe5, 0xc0, 0x44, 0x00,
            0x00, 0x03, 0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xf0, 0x3c, 0x60, 0xc6, 0x58,
        ];
        const PPS: &[u8] = &[0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0];
        let ring = ReplayRing::new(
            yoink_media::RingConfig {
                seconds: 60,
                max_bytes: 1 << 30,
            },
            10,
        );
        for i in 0..seconds * 10 {
            let key = i % 10 == 0;
            let mut au = Vec::new();
            if key {
                for nal in [SPS, PPS] {
                    au.extend_from_slice(&[0, 0, 0, 1]);
                    au.extend_from_slice(nal);
                }
            }
            au.extend_from_slice(&[0, 0, 0, 1, if key { 0x65 } else { 0x41 }, 0x88, 1, 2, 3]);
            ring.push_video(i * HNS_PER_SEC / 10, key, &au);
        }
        SaveSource {
            ring: Arc::new(ring),
            clock: Arc::new(QpcClock::new()),
            video: ClipVideo::default(),
            seconds: 60,
            hdr: None,
            picture_hidden_at: None,
        }
    }

    #[test]
    fn only_new_leaves_out_what_the_last_clip_holds() {
        let dir = temp_dir("only-new");
        let saver = Saver::new(dir.clone(), Box::new(|_| {}));
        let src = source(50);
        saver.set_source(Some(src.clone()));
        let save = |src: &SaveSource, at: i64| {
            let c = saver.run(src, at * HNS_PER_SEC, None, None).unwrap();
            c.duration_s.round() as i64
        };
        // Off: every clip goes back the whole length.
        assert_eq!(save(&src, 30), 30);
        assert_eq!(save(&src, 40), 40);
        // On: only what came after the last clip. A clip saved while it was off counts too.
        saver.set_only_new(true);
        assert_eq!(save(&src, 45), 5);
        assert_eq!(save(&src, 50), 5);
        // A new pipeline starts over, and a save of the old one that ends late says nothing
        // about it.
        let next = source(50);
        saver.set_source(Some(next.clone()));
        assert_eq!(save(&src, 50), 50);
        assert_eq!(save(&next, 20), 20);
        assert_eq!(save(&next, 23), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clip_ids_are_v4() {
        let a = new_clip_id();
        let b = new_clip_id();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"));
    }
}
