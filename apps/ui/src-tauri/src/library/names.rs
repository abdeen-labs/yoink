// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Pure naming rules of the library: the daemon's generated file names, clip titles, clip ids of
//! files without Yoink metadata, metadata times and the names of per-clip cache files.

use std::path::Path;

/// Title of a clip without a game (ui-spec 5.2).
pub const DESKTOP_TITLE: &str = "Desktop";

/// True if `stem` (a file name without extension) has the shape the daemon generates:
/// `<anything> YYYY-MM-DD HH-MM-SS`, optionally followed by ` (n)` (see
/// `yoink_proto::clip_relative_path`). `<anything>` must not be empty.
pub fn is_generated_stem(stem: &str) -> bool {
    let base = strip_collision_suffix(stem);
    // ` YYYY-MM-DD HH-MM-SS` is 20 ASCII bytes.
    let Some(split) = base.len().checked_sub(20) else {
        return false;
    };
    if split == 0 || !base.is_char_boundary(split) {
        return false;
    }
    let (prefix, tail) = base.split_at(split);
    if prefix.trim().is_empty() {
        return false;
    }
    let b = tail.as_bytes();
    let shape = b"_dddd-dd-dd_dd-dd-dd";
    let shape_ok = b.iter().zip(shape).all(|(&c, &s)| match s {
        b'd' => c.is_ascii_digit(),
        b'_' => c == b' ',
        _ => c == s,
    });
    if !shape_ok {
        return false;
    }
    let num = |r: std::ops::Range<usize>| -> u32 { tail[r].parse().unwrap_or(u32::MAX) };
    let (month, day) = (num(6..8), num(9..11));
    let (hour, minute, second) = (num(12..14), num(15..17), num(18..20));
    (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour <= 23
        && minute <= 59
        && second <= 59
}

/// `stem` without a trailing ` (n)` (n = one or more digits).
fn strip_collision_suffix(stem: &str) -> &str {
    let Some(inner) = stem.strip_suffix(')') else {
        return stem;
    };
    let Some(open) = inner.rfind(" (") else {
        return stem;
    };
    let digits = &inner[open + 2..];
    if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) {
        &inner[..open]
    } else {
        stem
    }
}

/// The title rule (ui-spec 5.2): a generated name shows the game's name, or `Desktop` without a
/// game; any other name is the user's and shows as is. Returns `(title, custom_name)`.
pub fn title_for(stem: &str, game: Option<&str>) -> (String, bool) {
    if is_generated_stem(stem) {
        let title = match game.map(str::trim) {
            Some(g) if !g.is_empty() => g.to_owned(),
            _ => DESKTOP_TITLE.to_owned(),
        };
        (title, false)
    } else {
        (stem.to_owned(), true)
    }
}

/// Parses the metadata time `2026-12-17T21:04:33Z` (see `yoink_proto::format_utc_iso`) into
/// Unix milliseconds. Fractional seconds are accepted and ignored.
pub fn parse_utc_iso_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    let s = s.strip_suffix('Z').or_else(|| s.strip_suffix('z'))?;
    let (date, time) = s.split_once(['T', 't', ' '])?;
    let mut d = date.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: u32 = d.next()?.parse().ok()?;
    let day: u32 = d.next()?.parse().ok()?;
    if d.next().is_some() {
        return None;
    }
    let time = time.split('.').next()?;
    let mut t = time.split(':');
    let hour: i64 = t.next()?.parse().ok()?;
    let minute: i64 = t.next()?.parse().ok()?;
    let second: i64 = t.next()?.parse().ok()?;
    if t.next().is_some()
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// FNV-1a, 64 bit: a hash that is the same in every build (unlike `DefaultHasher`).
fn fnv1a(bytes: &[u8], mut h: u64) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

/// The clip id of a file without Yoink metadata (architecture 14): a stable hash of the path
/// (case-insensitive, as Windows paths are), the size and the modification time.
pub fn hashed_clip_id(path: &Path, size: u64, mtime_ms: i64) -> String {
    let lower = path.to_string_lossy().to_lowercase();
    let mut h = fnv1a(lower.as_bytes(), 0xCBF2_9CE4_8422_2325);
    h = fnv1a(&size.to_le_bytes(), h);
    h = fnv1a(&mtime_ms.to_le_bytes(), h);
    format!("h{h:016x}")
}

/// `clip_id` reduced to `[A-Za-z0-9_-]` and at most 64 characters, so a cache file name built
/// from it always stays inside its directory (ids come from files and are not trusted).
pub fn safe_id(clip_id: &str) -> String {
    let mut s: String = clip_id
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        s.push('_');
    }
    s
}

/// Stem of a clip's cache files: `<safe id>-<size>-<mtime ms>`. A replaced file (new size or
/// time) gets new names, so stale images are simply never used again.
pub fn cache_stem(clip_id: &str, size: u64, mtime_ms: i64) -> String {
    format!("{}-{size}-{mtime_ms}", safe_id(clip_id))
}

/// The folders under `cache\` and what each holds (architecture 14, 14.1):
///
/// - `thumbs\<stem>.jpg` (library thumbnail),
/// - `strips\<stem>.jpg` and `strips\<stem>.json` (filmstrip sprite and its geometry),
/// - `peaks\<stem>-a<N>.peaks` (waveform peaks of audio track N),
/// - `audio\<stem>-a<N>.m4a` (preview audio of audio track N),
///
/// where `<stem>` is [`cache_stem`]. Anything else in these folders (the tools' `*.part.*` and
/// `*.tmp` files of a job in progress, unknown names, sub-folders) is not a cache file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheKind {
    /// `cache\thumbs`.
    Thumbs,
    /// `cache\strips`.
    Strips,
    /// `cache\peaks`.
    Peaks,
    /// `cache\audio`.
    Audio,
}

impl CacheKind {
    /// Every kind.
    pub const ALL: [CacheKind; 4] = [
        CacheKind::Thumbs,
        CacheKind::Strips,
        CacheKind::Peaks,
        CacheKind::Audio,
    ];

    /// The folder's name under `cache\` (as `yoink_proto::Paths` names it).
    pub fn dir_name(self) -> &'static str {
        match self {
            CacheKind::Thumbs => "thumbs",
            CacheKind::Strips => "strips",
            CacheKind::Peaks => "peaks",
            CacheKind::Audio => "audio",
        }
    }

    /// The kind whose folder is called `name`.
    pub fn from_dir_name(name: &str) -> Option<CacheKind> {
        CacheKind::ALL
            .into_iter()
            .find(|k| k.dir_name().eq_ignore_ascii_case(name))
    }

    fn extensions(self) -> &'static [&'static str] {
        match self {
            CacheKind::Thumbs => &["jpg"],
            CacheKind::Strips => &["jpg", "json"],
            CacheKind::Peaks => &["peaks"],
            CacheKind::Audio => &["m4a"],
        }
    }

    /// Per-track files carry `-a<N>` after the stem.
    fn per_track(self) -> bool {
        matches!(self, CacheKind::Peaks | CacheKind::Audio)
    }
}

/// A cache file name taken apart: its [`cache_stem`] and the safe clip id the stem starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheName<'a> {
    /// `<safe id>-<size>-<mtime ms>`.
    pub stem: &'a str,
    /// `<safe id>`.
    pub id: &'a str,
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

/// The safe id of a [`cache_stem`] (`<safe id>-<digits>-<digits>`, the time possibly negative),
/// read from the right because the id may itself contain `-` and digits.
fn id_of_stem(stem: &str) -> Option<&str> {
    let (rest, time) = stem.rsplit_once('-')?;
    if !all_digits(time) {
        return None;
    }
    // A negative time leaves the separator of the size at the end: `<id>-<size>--<time>`.
    let rest = rest.strip_suffix('-').unwrap_or(rest);
    let (id, size) = rest.rsplit_once('-')?;
    let safe = id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    (all_digits(size) && !id.is_empty() && id.len() <= 64 && safe).then_some(id)
}

/// Takes apart the name of a file in the `kind` folder of the cache; `None` when the name is not
/// one the window writes there as a finished cache file.
pub fn parse_cache_name(kind: CacheKind, file_name: &str) -> Option<CacheName<'_>> {
    let (base, ext) = file_name.rsplit_once('.')?;
    if !kind
        .extensions()
        .iter()
        .any(|e| ext.eq_ignore_ascii_case(e))
    {
        return None;
    }
    let stem = if kind.per_track() {
        let (stem, track) = base.rsplit_once("-a")?;
        if !all_digits(track) {
            return None;
        }
        stem
    } else {
        base
    };
    let id = id_of_stem(stem)?;
    Some(CacheName { stem, id })
}

/// True if `file_name` in the `kind` folder is a cache file of `clip_id` (any size and time).
/// Used to remove a deleted clip's cache files.
pub fn is_cache_file_of(kind: CacheKind, file_name: &str, clip_id: &str) -> bool {
    parse_cache_name(kind, file_name).is_some_and(|n| n.id == safe_id(clip_id))
}

/// True if `name` consists only of characters `sanitize_file_component` removes (forbidden
/// characters, controls, spaces and dots), so nothing of the user's text would survive.
pub fn is_blank_name(name: &str) -> bool {
    name.chars().all(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '.' | '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            )
    })
}
