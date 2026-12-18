// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The `PATH` Windows holds now (D-45): the machine's and the user's `Path` values from the
//! registry, environment references expanded. A running process keeps the `PATH` it started
//! with; these values are what a newly started program would get.
//!
//! Read-only, read only when FFmpeg detection runs and found nothing earlier. Any failure means
//! "no entries from there". The values are never logged: they describe the user's machine.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, REG_EXPAND_SZ, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows::core::{PCWSTR, w};

/// Longest value accepted, in UTF-16 units (the limit of an environment variable).
pub(crate) const MAX_UNITS: usize = 32_767;

/// The two raw-but-expanded registry `Path` values: machine first, then user.
#[derive(Debug, Default)]
pub(crate) struct RegistryPath {
    pub machine: Option<OsString>,
    pub user: Option<OsString>,
}

/// Reads both `Path` values and expands `%NAME%` references against this process's
/// environment. Never fails: a missing key or value, a wrong type or any error gives `None`.
pub(crate) fn registry_path() -> RegistryPath {
    RegistryPath {
        machine: read_path(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
            "machine",
        ),
        user: read_path(HKEY_CURRENT_USER, w!("Environment"), "user"),
    }
}

fn read_path(root: HKEY, subkey: PCWSTR, which: &str) -> Option<OsString> {
    let (units, ty) = match query(root, subkey) {
        Ok(v) => v,
        Err(e) => {
            log::debug!("ffmpeg detection: no {which} Path from the registry ({e})");
            return None;
        }
    };
    let Some(units) = decode(&units, ty) else {
        log::debug!(
            "ffmpeg detection: {which} Path in the registry ignored (type {}, {} bytes)",
            ty.0,
            units.len()
        );
        return None;
    };
    if ty == REG_EXPAND_SZ {
        let expanded = expand(&units);
        if expanded.is_none() {
            log::debug!("ffmpeg detection: {which} Path from the registry could not be expanded");
        }
        expanded
    } else {
        Some(OsString::from_wide(&units))
    }
}

/// Reads `Path` under `root\subkey` as raw bytes and its type.
fn query(root: HKEY, subkey: PCWSTR) -> Result<(Vec<u8>, REG_VALUE_TYPE), String> {
    let mut key = HKEY::default();
    // SAFETY: `subkey` is a static NUL-terminated wide string; `key` is a valid out pointer.
    // The key is opened for reading values only.
    let rc = unsafe { RegOpenKeyExW(root, subkey, None, KEY_QUERY_VALUE, &mut key) };
    check(rc, "open")?;
    let result = query_value(key);
    // SAFETY: `key` was opened successfully above and is closed exactly once.
    let _ = unsafe { RegCloseKey(key) };
    result
}

fn query_value(key: HKEY) -> Result<(Vec<u8>, REG_VALUE_TYPE), String> {
    // Room for the longest accepted value plus its terminator; anything longer reports
    // ERROR_MORE_DATA and is ignored.
    let mut buf = vec![0u8; (MAX_UNITS + 1) * 2];
    let mut len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
    let mut ty = REG_VALUE_TYPE::default();
    // SAFETY: `key` is an open key; `ty` and `len` are valid out pointers; `buf` is writable for
    // `len` bytes, which the call does not exceed.
    let rc = unsafe {
        RegQueryValueExW(
            key,
            w!("Path"),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        )
    };
    check(rc, "query")?;
    buf.truncate((len as usize).min(buf.len()));
    Ok((buf, ty))
}

fn check(rc: WIN32_ERROR, what: &str) -> Result<(), String> {
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("{what}: error {}", rc.0))
    }
}

/// Decodes registry string data: `REG_SZ` or `REG_EXPAND_SZ` only. An odd trailing byte is
/// dropped, the text ends at the first NUL (or at the end when there is none), and a value
/// longer than [`MAX_UNITS`] is refused.
pub(crate) fn decode(data: &[u8], ty: REG_VALUE_TYPE) -> Option<Vec<u16>> {
    if ty != REG_SZ && ty != REG_EXPAND_SZ {
        return None;
    }
    let mut units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    if let Some(nul) = units.iter().position(|&u| u == 0) {
        units.truncate(nul);
    }
    (units.len() <= MAX_UNITS).then_some(units)
}

/// Expands `%NAME%` references against this process's environment. Unknown names stay as
/// they are (the caller skips entries that still hold a `%`).
fn expand(units: &[u16]) -> Option<OsString> {
    let mut src = Vec::with_capacity(units.len() + 1);
    src.extend_from_slice(units);
    src.push(0);
    let mut dst = vec![0u16; MAX_UNITS + 1];
    // SAFETY: `src` is NUL-terminated and outlives the call; `dst` is a writable slice whose
    // length the binding passes as the buffer size.
    let n = unsafe { ExpandEnvironmentStringsW(PCWSTR(src.as_ptr()), Some(&mut dst)) } as usize;
    // 0 is an error; a result larger than the buffer means it did not fit.
    if n == 0 || n > dst.len() {
        return None;
    }
    // `n` counts the terminating NUL.
    let text = &dst[..n - 1];
    let text = text
        .iter()
        .position(|&u| u == 0)
        .map_or(text, |nul| &text[..nul]);
    Some(OsString::from_wide(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{REG_BINARY, REG_DWORD, REG_MULTI_SZ};

    fn bytes(s: &str, nul: bool) -> Vec<u8> {
        let mut b: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
        if nul {
            b.extend_from_slice(&[0, 0]);
        }
        b
    }

    fn text(u: Option<Vec<u16>>) -> Option<String> {
        u.map(|u| String::from_utf16(&u).unwrap())
    }

    #[test]
    fn decode_accepts_both_string_types() {
        let b = bytes(r"C:\a;%X%\b", true);
        assert_eq!(text(decode(&b, REG_SZ)).as_deref(), Some(r"C:\a;%X%\b"));
        assert_eq!(
            text(decode(&b, REG_EXPAND_SZ)).as_deref(),
            Some(r"C:\a;%X%\b")
        );
    }

    #[test]
    fn decode_with_and_without_terminator() {
        assert_eq!(
            text(decode(&bytes(r"C:\a", false), REG_SZ)).as_deref(),
            Some(r"C:\a")
        );
        assert_eq!(
            text(decode(&bytes(r"C:\a", true), REG_SZ)).as_deref(),
            Some(r"C:\a")
        );
    }

    #[test]
    fn decode_odd_byte_count() {
        let mut b = bytes(r"C:\a", false);
        b.push(b'x');
        assert_eq!(text(decode(&b, REG_EXPAND_SZ)).as_deref(), Some(r"C:\a"));
        assert_eq!(text(decode(&[0x41], REG_SZ)).as_deref(), Some(""));
    }

    #[test]
    fn decode_cuts_at_embedded_nul() {
        let mut b = bytes(r"C:\a", true);
        b.extend(bytes(r"D:\hidden", true));
        assert_eq!(text(decode(&b, REG_SZ)).as_deref(), Some(r"C:\a"));
    }

    #[test]
    fn decode_refuses_other_types() {
        let b = bytes(r"C:\a", true);
        assert_eq!(decode(&b, REG_MULTI_SZ), None);
        assert_eq!(decode(&b, REG_BINARY), None);
        assert_eq!(decode(&[1, 0, 0, 0], REG_DWORD), None);
    }

    #[test]
    fn decode_empty_value() {
        assert_eq!(text(decode(&[], REG_EXPAND_SZ)).as_deref(), Some(""));
        assert_eq!(text(decode(&[0, 0], REG_SZ)).as_deref(), Some(""));
    }

    #[test]
    fn decode_length_cap() {
        let at_cap = "a".repeat(MAX_UNITS);
        assert_eq!(
            decode(&bytes(&at_cap, true), REG_SZ).map(|u| u.len()),
            Some(MAX_UNITS)
        );
        let over = "a".repeat(MAX_UNITS + 1);
        assert_eq!(decode(&bytes(&over, false), REG_SZ), None);
        assert_eq!(decode(&bytes(&over, true), REG_EXPAND_SZ), None);
        // A long tail after a NUL does not count.
        let mut b = bytes(r"C:\a", true);
        b.extend(bytes(&over, false));
        assert_eq!(text(decode(&b, REG_SZ)).as_deref(), Some(r"C:\a"));
    }

    #[test]
    fn expand_keeps_unknown_names() {
        // A name no environment defines stays as written.
        let src: Vec<u16> = r"C:\x\%YOINK_TEST_SURELY_UNSET_9F2C%\y"
            .encode_utf16()
            .collect();
        assert_eq!(
            expand(&src)
                .map(|s| s.to_string_lossy().into_owned())
                .as_deref(),
            Some(r"C:\x\%YOINK_TEST_SURELY_UNSET_9F2C%\y")
        );
        assert_eq!(expand(&[]).map(|s| s.len()), Some(0));
    }

    #[test]
    fn real_registry_read_returns() {
        // Only that it returns; the values describe this machine and are not printed.
        let r = registry_path();
        let _ = (r.machine.is_some(), r.user.is_some());
    }
}
