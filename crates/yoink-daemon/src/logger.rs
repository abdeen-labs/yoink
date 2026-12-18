// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The daemon's logger: a size-capped file (`logs\yoinkd.log`, one `.old` generation) and
//! optionally stderr, behind one mutex. Also the panic hook.

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::wintime;

/// Size cap of the log file.
pub const LOG_CAP_BYTES: u64 = 1024 * 1024;
/// File name of the log.
pub const LOG_FILE_NAME: &str = "yoinkd.log";

/// A log file that is renamed to `<name>.old` (replacing the previous one) when a write would
/// pass the cap.
pub struct RotatingFile {
    path: PathBuf,
    old_path: PathBuf,
    cap: u64,
    size: u64,
    writer: Option<BufWriter<File>>,
}

impl RotatingFile {
    /// Opens (appends to) `path`, which rotates at `cap` bytes.
    pub fn open(path: &Path, cap: u64) -> io::Result<Self> {
        let mut old = path.as_os_str().to_owned();
        old.push(".old");
        let mut f = RotatingFile {
            path: path.to_owned(),
            old_path: PathBuf::from(old),
            cap,
            size: 0,
            writer: None,
        };
        f.reopen()?;
        Ok(f)
    }

    fn reopen(&mut self) -> io::Result<()> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.size = file.metadata().map(|m| m.len()).unwrap_or(0);
        self.writer = Some(BufWriter::with_capacity(16 * 1024, file));
        Ok(())
    }

    /// Writes one line (already terminated), rotating first if it would pass the cap.
    pub fn write_line(&mut self, line: &[u8]) -> io::Result<()> {
        if self.size > 0 && self.size + line.len() as u64 > self.cap {
            self.rotate()?;
        }
        let Some(w) = self.writer.as_mut() else {
            return Ok(());
        };
        w.write_all(line)?;
        self.size += line.len() as u64;
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        if let Some(mut w) = self.writer.take() {
            let _ = w.flush();
        }
        // `fs::rename` replaces an existing `.old` (MoveFileEx with REPLACE_EXISTING).
        let renamed = fs::rename(&self.path, &self.old_path);
        if renamed.is_err() {
            // Could not rotate (file locked by a viewer): start over in place rather than grow.
            let _ = fs::remove_file(&self.path);
        }
        self.reopen()
    }

    /// Flushes buffered lines to the file.
    pub fn flush(&mut self) -> io::Result<()> {
        match self.writer.as_mut() {
            Some(w) => w.flush(),
            None => Ok(()),
        }
    }
}

struct Inner {
    file: Option<RotatingFile>,
    line: String,
}

/// The `log::Log` implementation.
pub struct DaemonLogger {
    level: LevelFilter,
    stderr: bool,
    /// Lines were buffered since the last flush.
    dirty: AtomicBool,
    inner: Mutex<Inner>,
}

static LOGGER: OnceLock<DaemonLogger> = OnceLock::new();

impl DaemonLogger {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// `info`, or `debug` when `YOINK_LOG=debug`.
pub fn level_from_env() -> LevelFilter {
    match std::env::var("YOINK_LOG").ok().as_deref().map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("debug") => LevelFilter::Debug,
        Some(v) if v.eq_ignore_ascii_case("trace") => LevelFilter::Trace,
        _ => LevelFilter::Info,
    }
}

/// Installs the logger. `dir` = folder of `yoinkd.log` (None: no file), `stderr` = also write
/// to stderr. Returns the file error, if the file could not be opened (logging then goes to
/// stderr only, if enabled). Only the first call has an effect.
pub fn install(dir: Option<&Path>, stderr: bool) -> io::Result<()> {
    let mut err = Ok(());
    let file = dir.and_then(|d| {
        let r = fs::create_dir_all(d)
            .and_then(|()| RotatingFile::open(&d.join(LOG_FILE_NAME), LOG_CAP_BYTES));
        match r {
            Ok(f) => Some(f),
            Err(e) => {
                err = Err(e);
                None
            }
        }
    });
    let level = level_from_env();
    let logger = LOGGER.get_or_init(|| DaemonLogger {
        level,
        stderr,
        dirty: AtomicBool::new(false),
        inner: Mutex::new(Inner {
            file,
            line: String::with_capacity(512),
        }),
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(level);
    }
    err
}

impl Log for DaemonLogger {
    fn enabled(&self, m: &Metadata) -> bool {
        m.level() <= self.level
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let t = wintime::local_now();
        let mut g = self.lock();
        let inner = &mut *g;
        inner.line.clear();
        let _ = writeln!(
            inner.line,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} {:<5} {}: {}",
            t.dt.year,
            t.dt.month,
            t.dt.day,
            t.dt.hour,
            t.dt.minute,
            t.dt.second,
            t.millis,
            r.level(),
            r.target(),
            r.args()
        );
        if let Some(f) = inner.file.as_mut() {
            let _ = f.write_line(inner.line.as_bytes());
            if r.level() <= Level::Warn {
                let _ = f.flush();
            } else {
                self.dirty.store(true, Ordering::Relaxed);
            }
        }
        if self.stderr {
            let _ = io::stderr().write_all(inner.line.as_bytes());
        }
    }

    /// Flushes buffered lines; does nothing (not even take the lock) when nothing was written
    /// since the last flush, so the 1 Hz call costs nothing while the daemon is quiet.
    fn flush(&self) {
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return;
        }
        if let Some(f) = self.lock().file.as_mut() {
            let _ = f.flush();
        }
    }
}

/// Writes panics (message, location, thread and a backtrace) to the log and flushes it before
/// the default hook runs (release builds then abort).
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let thread = std::thread::current();
        log::error!(
            "panic on thread {}: {info}\nbacktrace:\n{bt}",
            thread.name().unwrap_or("<unnamed>")
        );
        log::logger().flush();
        default(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_keeps_one_old_generation() {
        let dir = std::env::temp_dir().join(format!("yoinkd-logtest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.log");
        let old = dir.join("t.log.old");
        {
            let mut f = RotatingFile::open(&path, 100).unwrap();
            let line = [b'a'; 39]; // plus newline = 40 bytes
            let mut l = line.to_vec();
            l.push(b'\n');
            f.write_line(&l).unwrap();
            f.write_line(&l).unwrap(); // 80
            f.flush().unwrap();
            assert_eq!(fs::metadata(&path).unwrap().len(), 80);
            assert!(!old.exists());
            f.write_line(&l).unwrap(); // would be 120: rotate first
            f.flush().unwrap();
            assert_eq!(fs::metadata(&old).unwrap().len(), 80);
            assert_eq!(fs::metadata(&path).unwrap().len(), 40);
            let b = vec![b'b'; 70];
            f.write_line(&b).unwrap(); // 110 > 100: rotate again, replacing .old
            f.flush().unwrap();
            assert_eq!(fs::metadata(&old).unwrap().len(), 40);
            assert_eq!(fs::metadata(&path).unwrap().len(), 70);
            // A single line larger than the cap goes into a fresh file.
            let big = vec![b'c'; 150];
            f.write_line(&big).unwrap();
            f.flush().unwrap();
            assert_eq!(fs::metadata(&old).unwrap().len(), 70);
            assert_eq!(fs::metadata(&path).unwrap().len(), 150);
        }
        // Reopening appends and counts the existing size.
        {
            let mut f = RotatingFile::open(&path, 200).unwrap();
            f.write_line(&[b'd'; 49]).unwrap(); // 199
            f.flush().unwrap();
            assert_eq!(fs::metadata(&path).unwrap().len(), 199);
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
