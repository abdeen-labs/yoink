// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! What the updater keeps between runs: `update.json` in the local data folder holds when the
//! last check succeeded and the newer version it found, so a window opened again within the
//! day shows the update without asking GitHub again. Also the clean-up of installers that
//! earlier updates left in the temporary folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

/// Name of the state file in the local data folder (the uninstaller removes it with the rest
/// of the application data, `installer/hooks.nsh`).
const FILE: &str = "update.json";
/// Release notes longer than this are cut: they come from the network.
pub const NOTES_LIMIT: usize = 16 * 1024;
/// An installer in the temporary folder is left alone until it is this old, so the installer
/// that is just finishing is never touched.
const INSTALLER_KEEP: Duration = Duration::from_secs(10 * 60);

/// Path of the state file.
pub fn file(local_dir: &Path) -> PathBuf {
    local_dir.join(FILE)
}

/// A newer version, as the page shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Available {
    /// The version, for example `0.2.0`.
    pub version: String,
    /// Its section of the changelog; empty when the manifest had none.
    #[serde(default)]
    pub notes: String,
    /// When it was published, as the manifest gave it.
    #[serde(default)]
    pub published: Option<String>,
}

impl Available {
    /// From the plugin's update.
    pub fn of(update: &tauri_plugin_updater::Update) -> Available {
        Available::from_parts(
            &update.version,
            update.body.as_deref(),
            update.raw_json.get("pub_date").and_then(|v| v.as_str()),
        )
    }

    /// From the manifest's fields, which are text from the network: the notes are cut to
    /// [`NOTES_LIMIT`] and a date that does not look like one is dropped.
    pub fn from_parts(version: &str, notes: Option<&str>, published: Option<&str>) -> Available {
        Available {
            version: version.to_owned(),
            notes: limited_notes(notes.unwrap_or_default()),
            published: published
                .filter(|p| looks_like_a_date(p))
                .map(str::to_owned),
        }
    }
}

/// Line ends as `\n`, no control characters besides line ends and tabs, at most
/// [`NOTES_LIMIT`] bytes (cut at a character, with an ellipsis).
fn limited_notes(notes: &str) -> String {
    let clean: String = notes
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    let clean = clean.trim();
    if clean.len() <= NOTES_LIMIT {
        return clean.to_owned();
    }
    let mut end = NOTES_LIMIT;
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n…", clean[..end].trim_end())
}

/// `2026-12-18T21:04:33Z` and its variants: digits and the punctuation of an RFC 3339 time.
fn looks_like_a_date(text: &str) -> bool {
    (10..=40).contains(&text.len())
        && text.as_bytes()[..4].iter().all(u8::is_ascii_digit)
        && text.chars().all(|c| {
            c.is_ascii_digit() || matches!(c, '-' | ':' | '.' | '+' | 'T' | 't' | 'Z' | 'z' | ' ')
        })
}

/// The content of `update.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stored {
    /// When the last check succeeded, in seconds since 1970 (UTC).
    pub checked_unix: Option<u64>,
    /// The newer version that check found.
    pub available: Option<Available>,
}

impl Stored {
    /// Forgets a stored version that is not newer than the running one: the update was
    /// installed since, by Yoink or by hand, or the file holds nonsense.
    pub fn kept_for(mut self, current: &semver::Version) -> Stored {
        let newer = self
            .available
            .as_ref()
            .and_then(|a| semver::Version::parse(a.version.trim_start_matches('v')).ok())
            .is_some_and(|v| v > *current);
        if !newer {
            self.available = None;
        }
        self
    }
}

/// Reads the state file; a missing or unreadable one is an empty state.
pub fn load(file: &Path) -> Stored {
    match fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            log::warn!(
                "update: {} is not valid ({e}); starting over",
                file.display()
            );
            Stored::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::default(),
        Err(e) => {
            log::warn!("update: cannot read {} ({e})", file.display());
            Stored::default()
        }
    }
}

/// Writes the state file (to a temporary name first, so a crash leaves the old one).
pub fn save(file: &Path, stored: &Stored) {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let bytes = serde_json::to_vec_pretty(stored).map_err(std::io::Error::other)?;
        let tmp = file.with_extension("json.tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, file)
    };
    if let Err(e) = write() {
        log::warn!("update: could not write {}: {e}", file.display());
    }
}

/// Seconds since 1970 as `2026-12-18T21:04:33Z`.
pub fn utc_iso(unix: u64) -> String {
    let days = unix / 86_400;
    let rest = unix % 86_400;
    // Civil date from a day count (Howard Hinnant's `civil_from_days`), for days since 1970.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// The folder name the updater plugin gives an installer it runs, split into the version:
/// `<app>-<version>-updater-<random>`.
fn installer_dir_version<'a>(name: &'a str, app: &str) -> Option<&'a str> {
    let rest = name.strip_prefix(app)?.strip_prefix('-')?;
    let (version, random) = rest.split_once("-updater-")?;
    (!random.is_empty() && semver::Version::parse(version).is_ok()).then_some(version)
}

/// Removes the installers that earlier updates left in `temp`: the plugin writes each to
/// `<app>-<version>-updater-<random>\<app>-<version>-installer.exe` and never deletes it.
/// Only that one file is deleted, and the folder only when it is then empty; anything younger
/// than [`INSTALLER_KEEP`] is left alone. Returns how many folders went.
pub fn remove_old_installers(temp: &Path, app: &str, now: SystemTime) -> usize {
    let Ok(entries) = fs::read_dir(temp) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(version) = installer_dir_version(name, app) else {
            continue;
        };
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_dir() {
            continue;
        }
        let old = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age >= INSTALLER_KEEP);
        if !old {
            continue;
        }
        let dir = entry.path();
        let installer = dir.join(format!("{app}-{version}-installer.exe"));
        if installer.is_file() {
            let _ = fs::remove_file(&installer);
        }
        // Fails, as it should, when anything else is in the folder.
        if fs::remove_dir(&dir).is_ok() {
            removed += 1;
        }
    }
    if removed > 0 {
        log::info!("update: removed {removed} installer folder(s) of earlier updates");
    }
    removed
}
