// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! [`SystemProbe`]: the real [`ProcessProbe`].

use std::ffi::c_void;

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, FILETIME};
use windows::Win32::Storage::FileSystem::{
    FILE_VER_GET_LOCALISED, GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VerQueryValueW,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::PCWSTR;
use yoink_win::ProcessTable;
use yoink_win::util::to_wide;

use crate::tracker::ProcessProbe;
use crate::window::Handle;

/// The real [`ProcessProbe`].
///
/// Cost: [`is_alive`](ProcessProbe::is_alive) is one `OpenProcess` plus `GetProcessTimes`
/// (microseconds). [`is_descendant_of`](ProcessProbe::is_descendant_of) takes a process snapshot
/// (a few milliseconds) and [`file_description`](ProcessProbe::file_description) reads the
/// exe's version resource from disk (milliseconds; slow storage makes it slower); the tracker
/// calls those two only when a candidate settles.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemProbe;

impl ProcessProbe for SystemProbe {
    /// True while the process with `pid` and creation time `created` (0: not checked) runs. A
    /// process that cannot be opened because access is denied is assumed alive.
    fn is_alive(&self, pid: u32, created: u64) -> bool {
        // SAFETY: plain call; the handle is owned by `Handle` and closed on drop.
        let h = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
            Ok(h) => Handle(h),
            Err(e) => return e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        };
        let (mut c, mut x, mut k, mut u) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
        // SAFETY: `h` has PROCESS_QUERY_LIMITED_INFORMATION access; the out-pointers are locals.
        if unsafe { GetProcessTimes(h.0, &mut c, &mut x, &mut k, &mut u) }.is_err() {
            return true;
        }
        let c = ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64;
        let exited = x.dwHighDateTime != 0 || x.dwLowDateTime != 0;
        !exited && (created == 0 || c == created)
    }

    fn is_descendant_of(&self, pid: u32, own: &[u32]) -> bool {
        if own.contains(&pid) {
            return true;
        }
        match ProcessTable::snapshot() {
            Ok(t) => t.ancestors(pid).iter().any(|a| own.contains(&a.pid)),
            Err(e) => {
                log::warn!("game: process snapshot failed: {e}");
                false
            }
        }
    }

    fn file_description(&self, exe_path: &str) -> Option<String> {
        file_description(exe_path)
    }
}

/// The `FileDescription` string of a file's version resource, trimmed; None when the file has
/// none, it is empty, or the file cannot be read.
pub fn file_description(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let wpath = to_wide(path);
    let mut ignored = 0u32;
    // SAFETY: `wpath` is NUL-terminated; `ignored` is writable.
    let size = unsafe {
        GetFileVersionInfoSizeExW(FILE_VER_GET_LOCALISED, PCWSTR(wpath.as_ptr()), &mut ignored)
    };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` holds `size` writable bytes.
    unsafe {
        GetFileVersionInfoExW(
            FILE_VER_GET_LOCALISED,
            PCWSTR(wpath.as_ptr()),
            None,
            size,
            data.as_mut_ptr() as *mut c_void,
        )
    }
    .ok()?;

    // Language/code-page pairs from \VarFileInfo\Translation, then common fallbacks.
    let mut pairs: Vec<(u16, u16)> = Vec::new();
    if let Some(bytes) = query(&data, r"\VarFileInfo\Translation") {
        pairs.extend(bytes.as_chunks::<4>().0.iter().map(|c| {
            (
                u16::from_le_bytes([c[0], c[1]]),
                u16::from_le_bytes([c[2], c[3]]),
            )
        }));
    }
    pairs.extend([(0x0409, 0x04B0), (0x0409, 0x04E4), (0x0000, 0x04B0)]);
    for (lang, cp) in pairs {
        let key = format!(r"\StringFileInfo\{lang:04x}{cp:04x}\FileDescription");
        let Some(bytes) = query(&data, &key) else {
            continue;
        };
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .take_while(|&u| u != 0)
            .collect();
        let s = String::from_utf16_lossy(&units);
        let s = s.trim();
        if !s.is_empty() {
            return Some(s.to_owned());
        }
    }
    None
}

/// `VerQueryValueW` into `data`: the bytes of the value, copied out. For string values the
/// length the API reports is in characters, so this returns `len * 2` bytes capped to the end of
/// the block.
fn query<'a>(data: &'a [u8], sub_block: &str) -> Option<&'a [u8]> {
    let wsub = to_wide(sub_block);
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `data` is a version-info block filled by GetFileVersionInfoExW and outlives the
    // returned pointer's use below; `ptr` and `len` are writable locals.
    let ok = unsafe {
        VerQueryValueW(
            data.as_ptr() as *const c_void,
            PCWSTR(wsub.as_ptr()),
            &mut ptr,
            &mut len,
        )
    };
    if !ok.as_bool() || ptr.is_null() || len == 0 {
        return None;
    }
    let base = data.as_ptr() as usize;
    let start = (ptr as usize).checked_sub(base)?;
    if start >= data.len() {
        return None;
    }
    let is_string = sub_block.starts_with(r"\StringFileInfo");
    let want = if is_string {
        len as usize * 2
    } else {
        len as usize
    };
    let end = start.saturating_add(want).min(data.len());
    Some(&data[start..end])
}
