// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Locating `ffmpeg.exe` for `selftest sync` without `yoink-export` (architecture 13.2, with the
//! self-test's environment override in place of the settings path): `YOINK_FFMPEG` if set and
//! present, then `ffmpeg.exe` next to the running executable, then `ffmpeg.exe` in each absolute
//! `PATH` entry, in order. The running daemon never calls this.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Environment variable naming an `ffmpeg.exe` to use.
pub const ENV_FFMPEG: &str = "YOINK_FFMPEG";
/// File name searched for.
const EXE_NAME: &str = "ffmpeg.exe";

/// Where to look, as read from the process (separated from the search so it can be tested).
pub struct SearchInput<'a> {
    /// Value of `YOINK_FFMPEG`, if set.
    pub env_override: Option<&'a OsStr>,
    /// Folder of the running executable.
    pub exe_dir: Option<&'a Path>,
    /// Value of `PATH`, if set.
    pub path_var: Option<&'a OsStr>,
}

/// The first candidate for which `exists` is true, or every place looked at, in order.
pub fn find(
    input: &SearchInput<'_>,
    exists: impl Fn(&Path) -> bool,
) -> Result<PathBuf, Vec<PathBuf>> {
    let mut looked = Vec::new();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(v) = input.env_override.filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(v));
    }
    if let Some(d) = input.exe_dir {
        candidates.push(d.join(EXE_NAME));
    }
    if let Some(p) = input.path_var {
        for dir in std::env::split_paths(p) {
            // Relative entries (".", "bin") would depend on the current directory: skipped.
            if dir.is_absolute() {
                candidates.push(dir.join(EXE_NAME));
            }
        }
    }
    for c in candidates {
        if exists(&c) {
            return Ok(c);
        }
        if !looked.contains(&c) {
            looked.push(c);
        }
    }
    Err(looked)
}

/// [`find`] with this process's environment and the file system.
pub fn find_ffmpeg() -> Result<PathBuf, Vec<PathBuf>> {
    let env_override = std::env::var_os(ENV_FFMPEG);
    let path_var = std::env::var_os("PATH");
    let exe = std::env::current_exe().ok();
    let input = SearchInput {
        env_override: env_override.as_deref(),
        exe_dir: exe.as_deref().and_then(Path::parent),
        path_var: path_var.as_deref(),
    };
    find(&input, |p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn input<'a>(
        env: Option<&'a OsStr>,
        exe: Option<&'a Path>,
        path: Option<&'a OsStr>,
    ) -> SearchInput<'a> {
        SearchInput {
            env_override: env,
            exe_dir: exe,
            path_var: path,
        }
    }

    #[test]
    fn search_order() {
        let env = OsString::from(r"D:\tools\my-ffmpeg.exe");
        let exe = Path::new(r"C:\Program Files\Yoink");
        let path = OsString::from(r"C:\a;relative\bin;C:\b;;C:\c");
        let all = [
            PathBuf::from(r"D:\tools\my-ffmpeg.exe"),
            PathBuf::from(r"C:\Program Files\Yoink\ffmpeg.exe"),
            PathBuf::from(r"C:\a\ffmpeg.exe"),
            PathBuf::from(r"C:\b\ffmpeg.exe"),
            PathBuf::from(r"C:\c\ffmpeg.exe"),
        ];
        let i = input(Some(&env), Some(exe), Some(&path));
        // Nothing exists: every place, in order, relative PATH entries skipped.
        assert_eq!(find(&i, |_| false), Err(all.to_vec()));
        // Each candidate wins over everything after it.
        for (k, want) in all.iter().enumerate() {
            let present: Vec<PathBuf> = all[k..].to_vec();
            assert_eq!(
                find(&i, |p| present.iter().any(|x| x == p)),
                Ok(want.clone())
            );
        }
        // An override that does not exist falls through to the next places.
        assert_eq!(find(&i, |p| p == all[3]), Ok(all[3].clone()));
    }

    #[test]
    fn missing_inputs() {
        assert_eq!(find(&input(None, None, None), |_| true), Err(vec![]));
        let empty = OsString::new();
        let path = OsString::from(r"C:\x");
        assert_eq!(
            find(&input(Some(&empty), None, Some(&path)), |_| true),
            Ok(PathBuf::from(r"C:\x\ffmpeg.exe"))
        );
    }

    #[test]
    fn fake_directory_layout() {
        let root = std::env::temp_dir().join(format!("yoinkd-ffmpeg-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let app = root.join("app");
        let bin1 = root.join("bin1");
        let bin2 = root.join("bin2");
        for d in [&app, &bin1, &bin2] {
            std::fs::create_dir_all(d).unwrap();
        }
        // A folder named ffmpeg.exe is not a program.
        std::fs::create_dir_all(bin1.join(EXE_NAME)).unwrap();
        std::fs::write(bin2.join(EXE_NAME), b"").unwrap();
        let path = std::env::join_paths([&bin1, &bin2]).unwrap();
        let i = input(None, Some(&app), Some(&path));
        assert_eq!(find(&i, |p| p.is_file()), Ok(bin2.join(EXE_NAME)));
        std::fs::write(app.join(EXE_NAME), b"").unwrap();
        assert_eq!(find(&i, |p| p.is_file()), Ok(app.join(EXE_NAME)));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
