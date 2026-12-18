// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Autostart at login (architecture 13.1): `general.start_with_windows` writes or removes
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Yoink = "<path to yoinkd.exe>"`.
//!
//! Applied only for the `default` profile and only when `YOINK_DATA_DIR` is not set; any other
//! run (development, test profile, isolated test) stores the setting but never touches the Run
//! key. Tests of the registry code use a throw-away key of their own.

use std::path::Path;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::core::{HSTRING, PCWSTR};
use yoink_proto::paths::{DEFAULT_PROFILE_RELEASE, ENV_DATA_DIR};

/// The real Run key, under `HKEY_CURRENT_USER`.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The value name in it.
pub const VALUE_NAME: &str = "Yoink";

/// What [`apply`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    /// The value was written (it was missing or different).
    Written,
    /// The value was removed.
    Removed,
    /// Nothing had to change.
    Unchanged,
}

/// Whether this run may touch the Run key: profile `default` and no `YOINK_DATA_DIR`.
pub fn gate_open(profile: &str, data_dir_set: bool) -> bool {
    profile == DEFAULT_PROFILE_RELEASE && !data_dir_set
}

/// The value for `exe`: its full path in quotes (paths may contain spaces).
pub fn command_value(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Makes `HKCU\<key_path>\<value_name>` hold `value` (`enabled`) or not exist (`!enabled`).
pub fn apply(
    key_path: &str,
    value_name: &str,
    enabled: bool,
    value: &str,
) -> Result<Changed, String> {
    let key = Key::open(key_path)?;
    let name = HSTRING::from(value_name);
    let current = key.query(&name)?;
    if enabled {
        if current.as_deref() == Some(value) {
            return Ok(Changed::Unchanged);
        }
        key.set(&name, value)?;
        Ok(Changed::Written)
    } else {
        if current.is_none() {
            return Ok(Changed::Unchanged);
        }
        // SAFETY: `key.0` is an open key with KEY_SET_VALUE; `name` is a valid string.
        let r = unsafe { RegDeleteValueW(key.0, &name) };
        check(r, "RegDeleteValueW")?;
        Ok(Changed::Removed)
    }
}

/// Applies `enabled` for the running daemon, if the gate is open; logs what happened.
pub fn sync(profile: &str, enabled: bool) {
    let data_dir_set = std::env::var_os(ENV_DATA_DIR).is_some_and(|v| !v.is_empty());
    if !gate_open(profile, data_dir_set) {
        log::info!(
            "autostart is not applied for profile {profile}{} (start_with_windows = {enabled} is \
             stored only; the Run key is left alone)",
            if data_dir_set {
                " with YOINK_DATA_DIR set"
            } else {
                ""
            }
        );
        return;
    }
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            log::warn!("autostart: cannot find the executable path: {e}");
            return;
        }
    };
    let value = command_value(&exe);
    match apply(RUN_KEY, VALUE_NAME, enabled, &value) {
        Ok(Changed::Written) => log::info!("autostart: Run\\{VALUE_NAME} = {value}"),
        Ok(Changed::Removed) => log::info!("autostart: Run\\{VALUE_NAME} removed"),
        Ok(Changed::Unchanged) => log::info!("autostart: up to date (enabled = {enabled})"),
        Err(e) => log::warn!("autostart: {e}"),
    }
}

fn check(r: WIN32_ERROR, what: &str) -> Result<(), String> {
    if r == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!(
            "{what}: {}",
            windows::core::Error::from(r.to_hresult())
        ))
    }
}

/// An open `HKCU` subkey (created if missing), closed on drop.
struct Key(HKEY);

impl Key {
    fn open(path: &str) -> Result<Key, String> {
        let mut h = HKEY::default();
        // SAFETY: `path` is a valid string; `h` receives a key handle that `Drop` closes.
        let r = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(path),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                None,
                &mut h,
                None,
            )
        };
        check(r, "RegCreateKeyExW")?;
        Ok(Key(h))
    }

    /// The string value `name`, or None when it does not exist.
    fn query(&self, name: &HSTRING) -> Result<Option<String>, String> {
        let mut ty = REG_VALUE_TYPE::default();
        let mut len = 0u32;
        // SAFETY: size query on an open key; out-pointers are locals.
        let r =
            unsafe { RegQueryValueExW(self.0, name, None, Some(&mut ty), None, Some(&mut len)) };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(r, "RegQueryValueExW")?;
        let mut buf = vec![0u16; (len as usize).div_ceil(2) + 1];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: `buf` is writable for `bytes` bytes.
        let r = unsafe {
            RegQueryValueExW(
                self.0,
                name,
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        check(r, "RegQueryValueExW")?;
        if ty != REG_SZ {
            // Another type: treat as different, it gets rewritten.
            return Ok(Some(String::new()));
        }
        Ok(Some(yoink_win::util::from_wide(
            &buf[..(bytes as usize / 2).min(buf.len())],
        )))
    }

    fn set(&self, name: &HSTRING, value: &str) -> Result<(), String> {
        let wide = yoink_win::util::to_wide(value);
        let bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();
        // SAFETY: open key with KEY_SET_VALUE; `bytes` is a NUL-terminated UTF-16 string.
        let r = unsafe { RegSetValueExW(self.0, name, None, REG_SZ, Some(&bytes)) };
        check(r, "RegSetValueExW")
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by `Key::open` and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn gate() {
        assert!(gate_open("default", false));
        assert!(!gate_open("default", true));
        assert!(!gate_open("dev", false));
        assert!(!gate_open("t21", false));
        assert!(!gate_open("t21", true));
    }

    #[test]
    fn value_is_the_quoted_path() {
        assert_eq!(
            command_value(Path::new(r"C:\Program Files\Yoink\yoinkd.exe")),
            r#""C:\Program Files\Yoink\yoinkd.exe""#
        );
    }

    /// Deletes the test key on drop, whatever the test did.
    struct TestKey(String);

    impl Drop for TestKey {
        fn drop(&mut self) {
            // SAFETY: deletes only our own throw-away key under HKCU\Software.
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(self.0.as_str())) };
        }
    }

    #[test]
    fn registry_round_trip_on_a_test_key() {
        // Never the real Run key: a key of this test process only.
        let path = format!(r"Software\Yoink-test-{}", std::process::id());
        assert_ne!(path, RUN_KEY);
        let guard = TestKey(path.clone());
        let a = r#""C:\a b\yoinkd.exe""#;
        let b = r#""D:\other\yoinkd.exe""#;
        assert_eq!(apply(&path, VALUE_NAME, true, a), Ok(Changed::Written));
        assert_eq!(
            Key::open(&path).unwrap().query(&HSTRING::from(VALUE_NAME)),
            Ok(Some(a.into()))
        );
        assert_eq!(apply(&path, VALUE_NAME, true, a), Ok(Changed::Unchanged));
        assert_eq!(apply(&path, VALUE_NAME, true, b), Ok(Changed::Written));
        assert_eq!(
            Key::open(&path).unwrap().query(&HSTRING::from(VALUE_NAME)),
            Ok(Some(b.into()))
        );
        assert_eq!(apply(&path, VALUE_NAME, false, b), Ok(Changed::Removed));
        assert_eq!(
            Key::open(&path).unwrap().query(&HSTRING::from(VALUE_NAME)),
            Ok(None)
        );
        assert_eq!(apply(&path, VALUE_NAME, false, b), Ok(Changed::Unchanged));
        drop(guard);
        // The whole test key is gone.
        let mut h = HKEY::default();
        // SAFETY: plain open of a key that should not exist; closed if it does.
        let r = unsafe {
            windows::Win32::System::Registry::RegOpenKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(path.as_str()),
                None,
                KEY_QUERY_VALUE,
                &mut h,
            )
        };
        if r == ERROR_SUCCESS {
            // SAFETY: opened just above.
            let _ = unsafe { RegCloseKey(h) };
        }
        assert_eq!(r, ERROR_FILE_NOT_FOUND);
    }
}
