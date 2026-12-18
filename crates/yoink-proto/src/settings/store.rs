// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Loading and saving `settings.json`.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::Settings;

/// What [`load`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadOutcome {
    /// The file was read (individual bad fields may have been replaced by defaults).
    Loaded,
    /// There was no file; defaults are used.
    Missing,
    /// The file was not a JSON object. It was copied to `backup` (`settings.json.bad`) and
    /// defaults are used.
    Corrupt {
        /// Where the unreadable file was copied.
        backup: PathBuf,
    },
    /// The file exists but could not be read (for example access denied), or it was corrupt and
    /// the backup copy failed. Defaults are used; the caller should not overwrite the file
    /// without telling the user.
    ReadFailed {
        /// The I/O error, as text.
        error: String,
    },
}

/// Result of [`load`]: the settings to use (always sanitized) and what happened.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadResult {
    /// Sanitized settings.
    pub settings: Settings,
    /// What happened.
    pub outcome: LoadOutcome,
}

/// `<file name><suffix>` next to `path`.
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

/// Path of the backup copy made for a corrupt settings file (`settings.json.bad`).
pub fn backup_path(path: &Path) -> PathBuf {
    sibling(path, ".bad")
}

/// Loads settings from `path`. Never fails: a missing or unreadable file yields defaults, and
/// the outcome says why. A corrupt file is copied to `settings.json.bad` first.
pub fn load(path: &Path) -> LoadResult {
    let defaults = |outcome| LoadResult {
        settings: Settings::default(),
        outcome,
    };
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return defaults(LoadOutcome::Missing),
        Err(e) => {
            return defaults(LoadOutcome::ReadFailed {
                error: e.to_string(),
            });
        }
    };
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    match serde_json::from_slice::<Settings>(text) {
        Ok(s) => LoadResult {
            settings: s.sanitized(),
            outcome: LoadOutcome::Loaded,
        },
        Err(_) => {
            let backup = backup_path(path);
            match fs::write(&backup, &bytes) {
                Ok(()) => defaults(LoadOutcome::Corrupt { backup }),
                Err(e) => defaults(LoadOutcome::ReadFailed {
                    error: format!("settings file is corrupt and the backup failed: {e}"),
                }),
            }
        }
    }
}

/// Saves `settings` to `path` atomically: pretty JSON is written to a sibling temp file, flushed
/// and synced, then renamed over the target. The parent directory is created if missing.
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut json = serde_json::to_vec_pretty(settings).map_err(io::Error::other)?;
    json.push(b'\n');
    let tmp = sibling(path, ".tmp");
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.flush()?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::RateControl;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "yoink-proto-test-{}-{}-{}",
                std::process::id(),
                tag,
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_file() {
        let dir = TempDir::new("missing");
        let r = load(&dir.0.join("settings.json"));
        assert_eq!(r.outcome, LoadOutcome::Missing);
        assert_eq!(r.settings, Settings::default());
    }

    #[test]
    fn good_file_is_loaded_and_sanitized() {
        let dir = TempDir::new("good");
        let path = dir.0.join("settings.json");
        fs::write(
            &path,
            "\u{feff}{\"replay\": {\"seconds\": 9000, \"hotkey\": \"ctrl+f9\"}, \"video\": {\"rate_control\": \"cbr\"}}",
        )
        .unwrap();
        let r = load(&path);
        assert_eq!(r.outcome, LoadOutcome::Loaded);
        assert_eq!(r.settings.replay.seconds, 600);
        assert_eq!(r.settings.replay.hotkey, "Ctrl+F9");
        assert_eq!(r.settings.video.rate_control, RateControl::Cbr);
    }

    #[test]
    fn corrupt_file_is_backed_up() {
        let dir = TempDir::new("corrupt");
        let path = dir.0.join("settings.json");
        fs::write(&path, b"{ this is not json").unwrap();
        let r = load(&path);
        let backup = dir.0.join("settings.json.bad");
        assert_eq!(
            r.outcome,
            LoadOutcome::Corrupt {
                backup: backup.clone()
            }
        );
        assert_eq!(r.settings, Settings::default());
        assert_eq!(fs::read(&backup).unwrap(), b"{ this is not json");

        fs::write(&path, b"[1, 2, 3]").unwrap();
        assert!(matches!(load(&path).outcome, LoadOutcome::Corrupt { .. }));
    }

    #[test]
    fn save_then_load() {
        let dir = TempDir::new("roundtrip");
        let path = dir.0.join("settings.json");
        let mut s = Settings::default();
        s.replay.seconds = 90;
        s.general.clips_dir = Some(r"D:\Clips".into());
        save(&path, &s).unwrap();
        // Overwrite an existing file.
        s.video.fps = 120;
        save(&path, &s).unwrap();
        let r = load(&path);
        assert_eq!(r.outcome, LoadOutcome::Loaded);
        assert_eq!(r.settings, s);
        assert!(!dir.0.join("settings.json.tmp").exists());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\n  \"version\": 1"));
    }

    #[test]
    fn save_creates_directory() {
        let dir = TempDir::new("mkdir");
        let path = dir.0.join("a").join("b").join("settings.json");
        save(&path, &Settings::default()).unwrap();
        let r = load(&path);
        assert_eq!(r.outcome, LoadOutcome::Loaded);
        assert_eq!(r.settings, Settings::default());
    }
}
