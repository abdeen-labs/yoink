// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Cache upkeep tests: the pure decision with made-up sizes and times, and the disk side in a
//! temporary folder of the `t37` test profile (never the real cache).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use yoink_proto::Paths;

use super::*;
use crate::library::names::cache_stem;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const MIB: u64 = 1 << 20;

/// A temporary folder under `%TEMP%`, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "yoink-ui-t37-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn paths(&self) -> Paths {
        Paths {
            profile: "t37".into(),
            config_dir: self.0.join("config"),
            local_dir: self.0.join("local"),
            default_clips_dir: self.0.join("clips"),
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

fn file(rel: &str, size: u64, age: Duration) -> CacheFile {
    CacheFile {
        rel: PathBuf::from(rel),
        size,
        modified: now() - age,
        is_dir: false,
    }
}

fn rels(d: &Decision) -> Vec<String> {
    d.delete
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect()
}

fn live(stems: &[&str]) -> HashSet<String> {
    stems.iter().map(|s| (*s).to_owned()).collect()
}

const A: &str = "clipa-100-5";
const B: &str = "clipb-200-6";
const GONE: &str = "gone-300-7";

#[test]
fn orphans_go_after_a_day_and_listed_clips_stay() {
    let files = [
        file(
            &format!("thumbs/{GONE}.jpg"),
            10,
            DAY + Duration::from_secs(1),
        ),
        file(&format!("strips/{GONE}.json"), 1, 3 * DAY),
        file(&format!("audio/{GONE}-a0.m4a"), 2 * MIB, 40 * DAY),
        file(&format!("peaks/{GONE}-a2.peaks"), 3, 2 * DAY),
        // Younger than a day: the clip may only be moving.
        file(
            &format!("thumbs/{}.jpg", "young-1-2"),
            10,
            DAY - Duration::from_secs(1),
        ),
        file(
            &format!("peaks/{}-a0.peaks", "young-1-2"),
            10,
            Duration::ZERO,
        ),
        // A file dated in the future is not old.
        file(&format!("thumbs/{}.jpg", "future-1-2"), 10, Duration::ZERO),
        // Listed clips stay however old.
        file(&format!("thumbs/{A}.jpg"), 10, 400 * DAY),
        file(&format!("audio/{B}-a1.m4a"), 10, 400 * DAY),
    ];
    let mut files = files.to_vec();
    files[6].modified = now() + DAY;
    let d = decide(&files, &live(&[A, B]), now(), LIMITS);
    assert_eq!(
        rels(&d),
        [
            format!("thumbs/{GONE}.jpg"),
            format!("strips/{GONE}.json"),
            format!("audio/{GONE}-a0.m4a"),
            format!("peaks/{GONE}-a2.peaks"),
        ]
    );
    assert_eq!(d.bytes, 10 + 1 + 2 * MIB + 3);
    assert_eq!(d.left, 10 + 10 + 10 + 10 + 10);
}

#[test]
fn files_that_are_not_cache_files_are_left_alone() {
    let old = 100 * DAY;
    let mut sub = file("thumbs/folder", 0, old);
    sub.is_dir = true;
    let files = vec![
        sub,
        file(&format!("thumbs/{GONE}.part.jpg"), 5, old),
        file(&format!("strips/{GONE}.json.tmp"), 5, old),
        file(&format!("peaks/{GONE}-a0.peaks.tmp"), 5, old),
        file(&format!("audio/{GONE}-a0.part.m4a"), 5, old),
        file(&format!("audio/{GONE}.m4a"), 5, old),
        file(&format!("thumbs/{GONE}.png"), 5, old),
        file(&format!("thumbs/{GONE}-a0.jpg"), 5, old),
        file("thumbs/desktop.ini", 5, old),
        file("thumbs/notes.txt", 5, old),
        file(&format!("thumbs/folder/{GONE}.jpg"), 5, old),
        file(&format!("other/{GONE}.jpg"), 5, old),
        file(&format!("{GONE}.jpg"), 5, old),
        file(&format!("../edits/{GONE}.jpg"), 5, old),
    ];
    let d = decide(&files, &HashSet::new(), now(), LIMITS);
    assert!(d.delete.is_empty(), "{:?}", d.delete);
    assert_eq!(d.left, 0, "only cache files count towards the cap");
}

#[test]
fn an_empty_cache_needs_nothing() {
    let d = decide(&[], &live(&[A]), now(), LIMITS);
    assert_eq!(d, Decision::default());
}

#[test]
fn above_the_cap_the_least_recently_used_go_down_to_the_target() {
    // 12 listed audio files of 100 MiB = 1200 MiB, used 1..=12 days ago.
    let files: Vec<CacheFile> = (1..=12u64)
        .map(|i| {
            file(
                &format!("audio/clip{i}-1-1-a0.m4a"),
                100 * MIB,
                Duration::from_secs(i * 3600),
            )
        })
        .collect();
    let stems: Vec<String> = (1..=12).map(|i| format!("clip{i}-1-1")).collect();
    let live: HashSet<String> = stems.into_iter().collect();
    let d = decide(&files, &live, now(), LIMITS);
    // Oldest first, until below 800 MiB: 1200 -> ... -> 700 (5 files).
    assert_eq!(
        rels(&d),
        (8..=12)
            .rev()
            .map(|i| format!("audio/clip{i}-1-1-a0.m4a"))
            .collect::<Vec<_>>()
    );
    assert_eq!(d.left, 700 * MIB);
    assert!(d.left < LIMITS.target);

    // At the cap exactly nothing goes; orphans count before the cap is looked at.
    let at_cap = vec![
        file(&format!("audio/{A}-a0.m4a"), LIMITS.cap, Duration::ZERO),
        file(&format!("audio/{GONE}-a0.m4a"), 50 * MIB, 2 * DAY),
    ];
    let d = decide(&at_cap, &live_of(A), now(), LIMITS);
    assert_eq!(rels(&d), [format!("audio/{GONE}-a0.m4a")]);
    assert_eq!(d.left, LIMITS.cap);
}

fn live_of(stem: &str) -> HashSet<String> {
    live(&[stem])
}

#[test]
fn the_pass_is_claimed_once_and_only_after_a_readable_listing() {
    let u = Upkeep::default();
    assert!(!u.claim(DirState::Unreadable));
    assert!(!u.claim(DirState::Missing));
    assert!(u.claim(DirState::Ok));
    assert!(!u.claim(DirState::Ok));
}

#[test]
fn an_unreadable_listing_starts_no_pass() {
    let t = TempDir::new("guard");
    let paths = t.paths();
    // An orphan that a pass would delete at once.
    let cache = paths.cache_dir();
    let orphan = cache.join("thumbs").join(format!("{GONE}.jpg"));
    write_aged(&orphan, b"x", 3 * DAY);
    let lib = Library::new(paths);
    let never: BusyCheck = Arc::new(|| false);
    // The clips folder is a file: the listing says unreadable.
    std::fs::write(t.0.join("clips"), b"").unwrap();
    let (listing, keys) = lib.list_keyed();
    assert_eq!(listing.state, DirState::Unreadable);
    assert!(keys.is_empty());
    assert!(!after_listing(
        &lib,
        listing.state,
        keys,
        Arc::clone(&never)
    ));
    assert!(!after_listing(
        &lib,
        DirState::Missing,
        HashSet::new(),
        never
    ));
    assert!(orphan.is_file());
    // Nothing was claimed: a later readable listing still gets its pass.
    assert!(lib.upkeep.claim(DirState::Ok));
}

#[test]
fn a_listing_gives_the_cache_stems_of_its_clips() {
    let t = TempDir::new("keys");
    let paths = t.paths();
    let clip = paths.default_clips_dir.join("x.mp4");
    std::fs::create_dir_all(clip.parent().unwrap()).unwrap();
    std::fs::write(&clip, b"not a clip").unwrap();
    let lib = Library::new(paths);
    let (listing, keys) = lib.list_keyed();
    assert_eq!(listing.state, DirState::Ok);
    let c = &listing.clips[0];
    let meta = std::fs::metadata(&clip).unwrap();
    let stem = cache_stem(
        &c.clip_id,
        meta.len(),
        crate::library::scan::mtime_ms(&meta),
    );
    assert_eq!(keys, live_of(&stem));
}

/// Writes `bytes` to `path` and dates it `age` ago.
fn write_aged(path: &Path, bytes: &[u8], age: Duration) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() - age).unwrap();
}

#[test]
fn prune_deletes_on_disk_and_touches_nothing_else() {
    let t = TempDir::new("prune");
    let paths = t.paths();
    let cache = paths.cache_dir();
    let old = 3 * DAY;
    let orphans = [
        cache.join("thumbs").join(format!("{GONE}.jpg")),
        cache.join("strips").join(format!("{GONE}.jpg")),
        cache.join("strips").join(format!("{GONE}.json")),
        cache.join("peaks").join(format!("{GONE}-a1.peaks")),
        cache.join("audio").join(format!("{GONE}-a0.m4a")),
    ];
    let kept = [
        cache.join("thumbs").join(format!("{A}.jpg")),
        cache.join("audio").join(format!("{GONE}-a0.part.m4a")),
        cache.join("thumbs").join("sub").join(format!("{GONE}.jpg")),
        cache.join(format!("{GONE}.jpg")),
        paths.local_dir.join("edits").join(format!("{GONE}.json")),
        paths.local_dir.join("logs").join("yoink-ui.log"),
        paths.settings_file(),
    ];
    for p in orphans.iter().chain(&kept) {
        write_aged(p, b"12345", old);
    }
    let idle: BusyCheck = Arc::new(|| false);
    let (r, finished) = prune(&cache, &live_of(A), SystemTime::now(), LIMITS, &idle);
    assert!(finished);
    assert_eq!(r.files, 5);
    assert_eq!(r.bytes, 25);
    // Left: the listed thumbnail and the part file (the sub-folder and the root are not
    // scanned).
    assert_eq!(r.left, 10);
    for p in &orphans {
        assert!(!p.exists(), "{} was kept", p.display());
    }
    for p in &kept {
        assert!(p.is_file(), "{} was deleted", p.display());
    }

    // While FFmpeg runs nothing is deleted and the pass reports that it stopped.
    write_aged(&orphans[0], b"1", old);
    let busy: BusyCheck = Arc::new(|| true);
    let (r, finished) = prune(&cache, &HashSet::new(), SystemTime::now(), LIMITS, &busy);
    assert!(!finished);
    assert_eq!(r.files, 0);
    assert!(orphans[0].is_file());

    // An empty or absent cache is fine.
    let empty = t.0.join("nothing");
    assert_eq!(
        prune(&empty, &HashSet::new(), SystemTime::now(), LIMITS, &idle),
        (Report::default(), true)
    );
}

#[test]
fn deletion_outside_the_cache_is_refused() {
    let t = TempDir::new("escape");
    let paths = t.paths();
    let cache = paths.cache_dir();
    std::fs::create_dir_all(cache.join("thumbs")).unwrap();
    let edit = paths.local_dir.join("edits").join(format!("{GONE}.jpg"));
    write_aged(&edit, b"keep", DAY);
    let settings = paths.settings_file();
    write_aged(&settings, b"{}", DAY);

    // `..` out of the cache, with a cache-like name.
    let escape = cache
        .join("thumbs")
        .join("..")
        .join("..")
        .join("edits")
        .join(format!("{GONE}.jpg"));
    assert!(remove_in_cache(&cache, &escape).is_err());
    let escape2 = cache.join("..").join("edits").join(format!("{GONE}.jpg"));
    assert!(remove_in_cache(&cache, &escape2).is_err());
    assert!(remove_in_cache(&cache, &settings).is_err());
    assert!(edit.is_file() && settings.is_file());

    // A name that is not a cache file, a file in the cache root, a relative path.
    let odd = cache.join("thumbs").join("desktop.ini");
    write_aged(&odd, b"x", DAY);
    assert!(remove_in_cache(&cache, &odd).is_err());
    let root = cache.join(format!("{GONE}.jpg"));
    write_aged(&root, b"x", DAY);
    assert!(remove_in_cache(&cache, &root).is_err());
    assert!(remove_in_cache(&cache, Path::new(r"thumbs\gone-300-7.jpg")).is_err());
    // An alternate data stream of a cache-like name.
    let ads = cache.join("thumbs").join(format!("{GONE}.jpg:zone.jpg"));
    assert!(remove_in_cache(&cache, &ads).is_err());
    assert!(odd.is_file() && root.is_file());

    // A cache folder that is a junction to a folder outside the cache.
    let outside = t.0.join("outside");
    let victim = outside.join(format!("{GONE}-a0.peaks"));
    write_aged(&victim, b"keep", 3 * DAY);
    let link = cache.join("peaks");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&outside)
        .output()
        .is_ok_and(|o| o.status.success());
    if made {
        assert!(remove_in_cache(&cache, &link.join(format!("{GONE}-a0.peaks"))).is_err());
        // The pass lists the junction's files but deletes none of them.
        let idle: BusyCheck = Arc::new(|| false);
        let (r, _) = prune(&cache, &HashSet::new(), SystemTime::now(), LIMITS, &idle);
        assert_eq!(r.files, 0);
        assert!(victim.is_file());
        std::fs::remove_dir(&link).unwrap();
    } else {
        eprintln!("mklink /J failed; junction case skipped");
    }
    assert!(victim.is_file());

    // A real cache file goes.
    let ok = cache.join("thumbs").join(format!("{GONE}.jpg"));
    write_aged(&ok, b"abc", DAY);
    assert_eq!(remove_in_cache(&cache, &ok).unwrap(), 3);
    assert!(!ok.exists());
}

#[test]
fn deleting_a_clip_removes_all_its_cache_files() {
    let t = TempDir::new("delete");
    let cache = t.paths().cache_dir();
    let id = "4b0c7f2e-1d3a";
    let mine = [
        format!("thumbs/{}.jpg", cache_stem(id, 1, 2)),
        format!("strips/{}.jpg", cache_stem(id, 1, 2)),
        format!("strips/{}.json", cache_stem(id, 1, 2)),
        format!("peaks/{}-a0.peaks", cache_stem(id, 1, 2)),
        format!("peaks/{}-a2.peaks", cache_stem(id, 3, -4)),
        format!("audio/{}-a1.m4a", cache_stem(id, 1, 2)),
    ];
    let others = [
        format!("thumbs/{}.jpg", cache_stem("4b0c7f2e", 1, 2)),
        format!("audio/{}-a1.m4a", cache_stem("other", 1, 2)),
        format!("audio/{}-a1.part.m4a", cache_stem(id, 1, 2)),
    ];
    for rel in mine.iter().chain(&others) {
        write_aged(&cache.join(rel), b"x", Duration::ZERO);
    }
    assert_eq!(remove_clip_files(&cache, id), mine.len());
    for rel in &mine {
        assert!(!cache.join(rel).exists(), "{rel} was kept");
    }
    for rel in &others {
        assert!(cache.join(rel).is_file(), "{rel} was deleted");
    }
}

#[test]
fn use_sets_the_time_and_keeps_the_bytes() {
    let t = TempDir::new("touch");
    let p = t
        .paths()
        .cache_dir()
        .join("audio")
        .join(format!("{A}-a0.m4a"));
    write_aged(&p, b"payload", 10 * DAY);
    mark_used(&p);
    let m = std::fs::metadata(&p).unwrap();
    let age = SystemTime::now()
        .duration_since(m.modified().unwrap())
        .unwrap_or_default();
    assert!(age < Duration::from_secs(60), "age {age:?}");
    assert_eq!(std::fs::read(&p).unwrap(), b"payload");

    // The listing's touch only refreshes files not used for a while.
    write_aged(&p, b"payload", 10 * DAY);
    let recent = Some(SystemTime::now());
    mark_used_if_older(&p, recent, LISTED_TOUCH_AGE);
    let before = std::fs::metadata(&p).unwrap().modified().unwrap();
    assert!(SystemTime::now().duration_since(before).unwrap() > 9 * DAY);
    mark_used_if_older(&p, Some(before), LISTED_TOUCH_AGE);
    let after = std::fs::metadata(&p).unwrap().modified().unwrap();
    assert!(SystemTime::now().duration_since(after).unwrap_or_default() < DAY);
    // A missing file is not an error.
    mark_used(&t.0.join("missing.jpg"));
}

#[test]
fn remove_clips_files_batches_multiple_ids_and_keeps_others() {
    let t = TempDir::new("delbatch");
    let cache = t.paths().cache_dir();
    let keep_id = "keep-clip-999";
    let del_ids = ["del-clip-1", "del-clip-2"];
    let mut del_files = Vec::new();
    for id in del_ids {
        let stem = cache_stem(id, 100, 1000);
        del_files.push(format!("thumbs\\{stem}.jpg"));
        del_files.push(format!("audio\\{stem}-a0.m4a"));
    }
    let keep_stem = cache_stem(keep_id, 100, 1000);
    let keep_file = format!("thumbs\\{keep_stem}.jpg");
    for rel in del_files.iter().chain(std::iter::once(&keep_file)) {
        write_aged(&cache.join(rel), b"x", Duration::ZERO);
    }
    assert_eq!(remove_clips_files(&cache, &del_ids), del_files.len());
    for rel in &del_files {
        assert!(!cache.join(rel).exists(), "{rel} was kept");
    }
    assert!(cache.join(&keep_file).is_file(), "other clip was deleted");
}
