// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! A small size-capped file logger behind the `log` facade, and the panic hook.
//!
//! Writes `<logs_dir>\yoink-ui.log`. When a write would take the file past [`MAX_BYTES`], the
//! file is renamed to `yoink-ui.log.old` (replacing the previous generation) and a new one is
//! started.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};

/// Size cap of the log file.
pub const MAX_BYTES: u64 = 1024 * 1024;

struct FileState {
    file: Option<File>,
    len: u64,
}

struct FileLogger {
    path: PathBuf,
    old_path: PathBuf,
    max_bytes: u64,
    level: LevelFilter,
    state: Mutex<FileState>,
}

fn open_append(path: &Path) -> Option<(File, u64)> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    Some((file, len))
}

/// UTC wall-clock time as `YYYY-MM-DD HH:MM:SS.mmm`.
fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let millis = now.subsec_millis();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3600,
        (rem / 60) % 60,
        rem % 60
    )
}

/// Days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

impl FileLogger {
    fn write_line(&self, line: &str) {
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        let bytes = line.len() as u64;
        if st.file.is_some() && st.len + bytes > self.max_bytes {
            st.file = None;
            let _ = fs::remove_file(&self.old_path);
            let _ = fs::rename(&self.path, &self.old_path);
            st.len = 0;
        }
        if st.file.is_none()
            && let Some((f, len)) = open_append(&self.path)
        {
            st.file = Some(f);
            st.len = len;
        }
        if let Some(f) = st.file.as_mut()
            && f.write_all(line.as_bytes()).is_ok()
        {
            st.len += bytes;
        }
    }
}

impl Log for FileLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.level
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        // Dependencies (WebView, windowing) are only interesting from warnings up.
        let ours = record.target().starts_with("yoink");
        if !ours && record.level() > log::Level::Warn {
            return;
        }
        let line = format!(
            "{} {:<5} [{}] {}\n",
            timestamp(),
            record.level(),
            record.target(),
            record.args()
        );
        if cfg!(debug_assertions) {
            eprint!("{line}");
        }
        self.write_line(&line);
    }

    fn flush(&self) {
        if let Ok(mut st) = self.state.lock()
            && let Some(f) = st.file.as_mut()
        {
            let _ = f.flush();
        }
    }
}

/// Installs the file logger writing `<logs_dir>\yoink-ui.log` and the panic hook. Failing to
/// create the directory is not fatal: the logger then retries opening the file on each line.
pub fn init(logs_dir: &Path) {
    let _ = fs::create_dir_all(logs_dir);
    let path = logs_dir.join("yoink-ui.log");
    let old_path = logs_dir.join("yoink-ui.log.old");
    let level = if cfg!(debug_assertions) {
        LevelFilter::Debug
    } else {
        LevelFilter::Info
    };
    let (file, len) = match open_append(&path) {
        Some((f, len)) => (Some(f), len),
        None => (None, 0),
    };
    let logger = FileLogger {
        path,
        old_path,
        max_bytes: MAX_BYTES,
        level,
        state: Mutex::new(FileState { file, len }),
    };
    // The logger lives for the rest of the process.
    if log::set_logger(Box::leak(Box::new(logger))).is_ok() {
        log::set_max_level(level);
    }
    install_panic_hook();
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        log::error!(target: "yoink_ui::panic", "{info}\n{backtrace}");
        log::logger().flush();
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_804), (2026, 12, 17));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    #[test]
    fn rotates_at_cap() {
        let dir = std::env::temp_dir().join(format!("yoink-ui-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let logger = FileLogger {
            path: dir.join("a.log"),
            old_path: dir.join("a.log.old"),
            max_bytes: 100,
            level: LevelFilter::Info,
            state: Mutex::new(FileState { file: None, len: 0 }),
        };
        let line = "x".repeat(39) + "\n";
        logger.write_line(&line);
        logger.write_line(&line);
        assert_eq!(fs::metadata(dir.join("a.log")).unwrap().len(), 80);
        assert!(!dir.join("a.log.old").exists());
        logger.write_line(&line);
        assert_eq!(fs::metadata(dir.join("a.log")).unwrap().len(), 40);
        assert_eq!(fs::metadata(dir.join("a.log.old")).unwrap().len(), 80);
        logger.write_line(&line);
        logger.write_line(&line);
        assert_eq!(fs::metadata(dir.join("a.log.old")).unwrap().len(), 80);
        assert_eq!(fs::metadata(dir.join("a.log")).unwrap().len(), 40);
        drop(logger);
        let _ = fs::remove_dir_all(&dir);
    }
}
