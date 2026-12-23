// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Profile and path resolution (`docs/architecture.md` section 2.1), pipe and mutex names.
//!
//! Nothing here touches the file system; callers create directories when they need them.

use std::path::{Path, PathBuf};

use crate::settings::Settings;

/// Profile used by release builds when `YOINK_PROFILE` is not set.
pub const DEFAULT_PROFILE_RELEASE: &str = "default";
/// Profile used by debug builds when `YOINK_PROFILE` is not set.
pub const DEFAULT_PROFILE_DEBUG: &str = "dev";
/// Environment variable that selects the profile.
pub const ENV_PROFILE: &str = "YOINK_PROFILE";
/// Environment variable that replaces all three data roots (used by tests).
pub const ENV_DATA_DIR: &str = "YOINK_DATA_DIR";

/// Why [`Paths::resolve`] failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PathsError {
    /// `YOINK_PROFILE` does not match `[a-z0-9_-]{1,32}` after lower-casing.
    #[error("invalid profile name {0:?}: use 1 to 32 characters from a-z, 0-9, _ and -")]
    InvalidProfile(String),
    /// A required environment variable is missing or empty.
    #[error("environment variable {0} is not set")]
    MissingVar(&'static str),
}

/// Resolved directories for one profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    /// Profile name (lower case, `[a-z0-9_-]{1,32}`).
    pub profile: String,
    /// Roaming configuration: `settings.json`, `edits\`.
    pub config_dir: PathBuf,
    /// Local data: `cache\`, `logs\`.
    pub local_dir: PathBuf,
    /// Clips directory used when `general.clips_dir` is not set.
    pub default_clips_dir: PathBuf,
}

fn valid_profile(p: &str) -> bool {
    (1..=32).contains(&p.len())
        && p.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn non_empty(v: Option<String>) -> Option<String> {
    v.filter(|s| !s.trim().is_empty())
}

impl Paths {
    /// Resolves the profile and directories. `env` looks up an environment variable; pass
    /// `&|k| std::env::var(k).ok()` in production (or use [`Paths::from_process_env`]).
    ///
    /// The profile is `YOINK_PROFILE` lower-cased if set, else `default` (release) or `dev`
    /// (`debug_build`). For profile `default` the roots are `%APPDATA%\Yoink`,
    /// `%LOCALAPPDATA%\Yoink` and `%USERPROFILE%\Videos\Yoink`; for any other profile `x` the
    /// folder is `Yoink-x`. `YOINK_DATA_DIR` replaces all three with `<dir>\config`,
    /// `<dir>\local` and `<dir>\clips`.
    pub fn resolve(
        env: &dyn Fn(&str) -> Option<String>,
        debug_build: bool,
    ) -> Result<Paths, PathsError> {
        let profile = match env(ENV_PROFILE) {
            Some(p) => p.trim().to_ascii_lowercase(),
            None if debug_build => DEFAULT_PROFILE_DEBUG.to_owned(),
            None => DEFAULT_PROFILE_RELEASE.to_owned(),
        };
        if !valid_profile(&profile) {
            return Err(PathsError::InvalidProfile(profile));
        }

        if let Some(dir) = non_empty(env(ENV_DATA_DIR)) {
            let root = PathBuf::from(dir);
            return Ok(Paths {
                config_dir: root.join("config"),
                local_dir: root.join("local"),
                default_clips_dir: root.join("clips"),
                profile,
            });
        }

        let var = |name: &'static str| non_empty(env(name)).ok_or(PathsError::MissingVar(name));
        let appdata = var("APPDATA")?;
        let local = var("LOCALAPPDATA")?;
        let user = var("USERPROFILE")?;
        let folder = if profile == DEFAULT_PROFILE_RELEASE {
            "Yoink".to_owned()
        } else {
            format!("Yoink-{profile}")
        };
        Ok(Paths {
            config_dir: Path::new(&appdata).join(&folder),
            local_dir: Path::new(&local).join(&folder),
            default_clips_dir: Path::new(&user).join("Videos").join(&folder),
            profile,
        })
    }

    /// [`Paths::resolve`] with the process environment and `cfg!(debug_assertions)`.
    pub fn from_process_env() -> Result<Paths, PathsError> {
        Paths::resolve(&|k| std::env::var(k).ok(), cfg!(debug_assertions))
    }

    /// `config_dir\settings.json`.
    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    /// `config_dir\edits`.
    pub fn edits_dir(&self) -> PathBuf {
        self.config_dir.join("edits")
    }

    /// `config_dir\edits\<clip_id>.json`. Characters outside `[A-Za-z0-9_-]` in the id are
    /// replaced by `_` (and the id is cut to 128 characters), so the result always stays inside
    /// the edits directory.
    pub fn edit_file(&self, clip_id: &str) -> PathBuf {
        let mut name: String = clip_id
            .chars()
            .take(128)
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if name.is_empty() {
            name.push('_');
        }
        name.push_str(".json");
        self.edits_dir().join(name)
    }

    /// `local_dir\cache`.
    pub fn cache_dir(&self) -> PathBuf {
        self.local_dir.join("cache")
    }

    /// `local_dir\cache\thumbs` (library thumbnails).
    pub fn thumbs_dir(&self) -> PathBuf {
        self.cache_dir().join("thumbs")
    }

    /// `local_dir\cache\peaks` (waveform peaks).
    pub fn peaks_dir(&self) -> PathBuf {
        self.cache_dir().join("peaks")
    }

    /// `local_dir\cache\audio` (per-track preview audio).
    pub fn audio_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("audio")
    }

    /// `local_dir\cache\strips` (editor filmstrips).
    pub fn strips_dir(&self) -> PathBuf {
        self.cache_dir().join("strips")
    }

    /// `local_dir\cache\shared` (copies made for sharing, removed after a day).
    pub fn shared_dir(&self) -> PathBuf {
        self.cache_dir().join("shared")
    }

    /// `local_dir\logs`.
    pub fn logs_dir(&self) -> PathBuf {
        self.local_dir.join("logs")
    }

    /// `general.clips_dir` if set, else [`Paths::default_clips_dir`].
    pub fn clips_dir(&self, settings: &Settings) -> PathBuf {
        match settings.general.clips_dir.as_deref().map(str::trim) {
            Some(d) if !d.is_empty() => PathBuf::from(d),
            _ => self.default_clips_dir.clone(),
        }
    }

    /// `export.dir` if set, else `<clips_dir>\Exports`.
    pub fn export_dir(&self, settings: &Settings) -> PathBuf {
        match settings.export.dir.as_deref().map(str::trim) {
            Some(d) if !d.is_empty() => PathBuf::from(d),
            _ => self.clips_dir(settings).join("Exports"),
        }
    }
}

/// Named pipe of the daemon: `\\.\pipe\yoink-<profile>-<session id>`.
pub fn pipe_name(profile: &str, session_id: u32) -> String {
    format!(r"\\.\pipe\yoink-{profile}-{session_id}")
}

/// Single-instance mutex of the daemon: `Local\Yoink-<profile>-daemon`.
pub fn daemon_mutex_name(profile: &str) -> String {
    format!(r"Local\Yoink-{profile}-daemon")
}

/// Single-instance mutex of the UI: `Local\Yoink-<profile>-ui`.
pub fn ui_mutex_name(profile: &str) -> String {
    format!(r"Local\Yoink-{profile}-ui")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(vars: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    const WIN: &[(&str, &str)] = &[
        ("APPDATA", r"C:\Users\me\AppData\Roaming"),
        ("LOCALAPPDATA", r"C:\Users\me\AppData\Local"),
        ("USERPROFILE", r"C:\Users\me"),
    ];

    #[test]
    fn default_profile() {
        let p = Paths::resolve(&env_of(WIN), false).unwrap();
        assert_eq!(p.profile, "default");
        assert_eq!(
            p.config_dir,
            PathBuf::from(r"C:\Users\me\AppData\Roaming\Yoink")
        );
        assert_eq!(
            p.local_dir,
            PathBuf::from(r"C:\Users\me\AppData\Local\Yoink")
        );
        assert_eq!(
            p.default_clips_dir,
            PathBuf::from(r"C:\Users\me\Videos\Yoink")
        );
        assert_eq!(
            p.settings_file(),
            PathBuf::from(r"C:\Users\me\AppData\Roaming\Yoink\settings.json")
        );
        assert_eq!(
            p.edits_dir(),
            PathBuf::from(r"C:\Users\me\AppData\Roaming\Yoink\edits")
        );
        assert_eq!(
            p.edit_file("3f2a-9b_X"),
            PathBuf::from(r"C:\Users\me\AppData\Roaming\Yoink\edits\3f2a-9b_X.json")
        );
        assert_eq!(
            p.edit_file(r"..\..\evil"),
            PathBuf::from(r"C:\Users\me\AppData\Roaming\Yoink\edits\______evil.json")
        );
        assert_eq!(p.edit_file("").file_name().unwrap(), "_.json");
        assert_eq!(
            p.cache_dir(),
            PathBuf::from(r"C:\Users\me\AppData\Local\Yoink\cache")
        );
        assert_eq!(p.thumbs_dir(), p.cache_dir().join("thumbs"));
        assert_eq!(p.peaks_dir(), p.cache_dir().join("peaks"));
        assert_eq!(p.audio_cache_dir(), p.cache_dir().join("audio"));
        assert_eq!(p.strips_dir(), p.cache_dir().join("strips"));
        assert_eq!(p.shared_dir(), p.cache_dir().join("shared"));
        assert_eq!(
            p.logs_dir(),
            PathBuf::from(r"C:\Users\me\AppData\Local\Yoink\logs")
        );

        let mut s = Settings::default();
        assert_eq!(p.clips_dir(&s), PathBuf::from(r"C:\Users\me\Videos\Yoink"));
        assert_eq!(
            p.export_dir(&s),
            PathBuf::from(r"C:\Users\me\Videos\Yoink\Exports")
        );
        s.general.clips_dir = Some(r"D:\Clips".into());
        assert_eq!(p.clips_dir(&s), PathBuf::from(r"D:\Clips"));
        assert_eq!(p.export_dir(&s), PathBuf::from(r"D:\Clips\Exports"));
        s.export.dir = Some(r"E:\Out".into());
        assert_eq!(p.export_dir(&s), PathBuf::from(r"E:\Out"));
    }

    #[test]
    fn other_profile() {
        let env = |k: &str| {
            if k == "YOINK_PROFILE" {
                Some(" Test_2 ".to_owned())
            } else {
                env_of(WIN)(k)
            }
        };
        let p = Paths::resolve(&env, false).unwrap();
        assert_eq!(p.profile, "test_2");
        assert_eq!(
            p.config_dir,
            PathBuf::from(r"C:\Users\me\AppData\Roaming\Yoink-test_2")
        );
        assert_eq!(
            p.local_dir,
            PathBuf::from(r"C:\Users\me\AppData\Local\Yoink-test_2")
        );
        assert_eq!(
            p.default_clips_dir,
            PathBuf::from(r"C:\Users\me\Videos\Yoink-test_2")
        );
    }

    #[test]
    fn debug_default() {
        let p = Paths::resolve(&env_of(WIN), true).unwrap();
        assert_eq!(p.profile, "dev");
        assert_eq!(
            p.config_dir,
            PathBuf::from(r"C:\Users\me\AppData\Roaming\Yoink-dev")
        );
        assert_eq!(
            p.default_clips_dir,
            PathBuf::from(r"C:\Users\me\Videos\Yoink-dev")
        );
        // An explicit "default" profile in a debug build uses the plain folder names.
        let env = |k: &str| {
            (k == "YOINK_PROFILE")
                .then(|| "default".to_owned())
                .or_else(|| env_of(WIN)(k))
        };
        let p = Paths::resolve(&env, true).unwrap();
        assert_eq!(p.profile, "default");
        assert_eq!(
            p.config_dir,
            PathBuf::from(r"C:\Users\me\AppData\Roaming\Yoink")
        );
    }

    #[test]
    fn data_dir_override() {
        // No APPDATA etc. needed.
        let env = env_of(&[("YOINK_DATA_DIR", r"C:\tmp\yd"), ("YOINK_PROFILE", "ci")]);
        let p = Paths::resolve(&env, false).unwrap();
        assert_eq!(p.profile, "ci");
        assert_eq!(p.config_dir, PathBuf::from(r"C:\tmp\yd\config"));
        assert_eq!(p.local_dir, PathBuf::from(r"C:\tmp\yd\local"));
        assert_eq!(p.default_clips_dir, PathBuf::from(r"C:\tmp\yd\clips"));
        assert_eq!(pipe_name(&p.profile, 1), r"\\.\pipe\yoink-ci-1");
    }

    #[test]
    fn invalid_profile() {
        for bad in ["", "a b", "x/y", "é", "a.b", &"x".repeat(33)] {
            let bad = bad.to_owned();
            let env = move |k: &str| {
                (k == "YOINK_PROFILE")
                    .then(|| bad.clone())
                    .or_else(|| env_of(WIN)(k))
            };
            assert!(
                matches!(
                    Paths::resolve(&env, false),
                    Err(PathsError::InvalidProfile(_))
                ),
                "{:?}",
                env("YOINK_PROFILE")
            );
        }
        let env = |k: &str| {
            (k == "YOINK_PROFILE")
                .then(|| "x".repeat(32))
                .or_else(|| env_of(WIN)(k))
        };
        assert!(Paths::resolve(&env, false).is_ok());
    }

    #[test]
    fn missing_variables() {
        for missing in ["APPDATA", "LOCALAPPDATA", "USERPROFILE"] {
            let env = move |k: &str| if k == missing { None } else { env_of(WIN)(k) };
            assert_eq!(
                Paths::resolve(&env, false),
                Err(PathsError::MissingVar(missing))
            );
        }
    }

    #[test]
    fn pipe_and_mutex_names() {
        assert_eq!(pipe_name("default", 1), r"\\.\pipe\yoink-default-1");
        assert_eq!(pipe_name("dev", 42), r"\\.\pipe\yoink-dev-42");
        assert_eq!(daemon_mutex_name("default"), r"Local\Yoink-default-daemon");
        assert_eq!(ui_mutex_name("dev"), r"Local\Yoink-dev-ui");
    }

    #[test]
    fn process_env_resolves() {
        // The test runner has the usual Windows variables (or YOINK_DATA_DIR).
        if std::env::var(ENV_PROFILE).is_err() {
            assert!(Paths::from_process_env().is_ok());
        }
    }
}
