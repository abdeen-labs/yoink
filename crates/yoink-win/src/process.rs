// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! A snapshot of the process tree with PID-reuse-safe parent links.

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::error::{Result, ResultExt};
use crate::util::from_wide;

/// Maximum number of steps [`ProcessTable::ancestors`] walks.
const MAX_ANCESTORS: usize = 64;
/// `SystemProcessInformation` class for `NtQuerySystemInformation`.
const SYSTEM_PROCESS_INFORMATION_CLASS: u32 = 5;
/// `STATUS_INFO_LENGTH_MISMATCH`.
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

/// Prefix of Windows' `SYSTEM_PROCESS_INFORMATION` up through `InheritedFromUniqueProcessId`.
#[repr(C)]
struct SystemProcessInformation {
    next_entry_offset: u32,
    number_of_threads: u32,
    _reserved1: [i64; 3],
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UnicodeString,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
}

const _: () = {
    assert!(std::mem::offset_of!(SystemProcessInformation, create_time) == 32);
    assert!(std::mem::offset_of!(SystemProcessInformation, image_name) == 56);
    assert!(std::mem::offset_of!(SystemProcessInformation, unique_process_id) == 80);
    assert!(std::mem::offset_of!(SystemProcessInformation, inherited_from_unique_process_id) == 88);
};

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(
        system_information_class: u32,
        system_information: *mut c_void,
        system_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

/// Decodes a UTF-16 slice directly into a lower-case `String` (single allocation for ASCII names).
fn wide_to_lowercase(w: &[u16]) -> String {
    if w.iter().all(|&c| c < 0x80) {
        let mut s = String::with_capacity(w.len());
        for &c in w {
            s.push((c as u8).to_ascii_lowercase() as char);
        }
        return s;
    }
    String::from_utf16_lossy(w).to_lowercase()
}

/// Cached byte size for `NtQuerySystemInformation` so calls after the first succeed in one
/// kernel transition instead of retrying after `STATUS_INFO_LENGTH_MISMATCH`.
static NT_BUF_HINT: AtomicUsize = AtomicUsize::new(512 * 1024);

/// Snapshots all processes in one kernel call via `NtQuerySystemInformation`.
fn snapshot_nt() -> Option<Vec<ProcessEntry>> {
    let mut len: usize = NT_BUF_HINT.load(Ordering::Relaxed);
    let mut buf: Vec<MaybeUninit<u64>> = Vec::new();
    for _ in 0..8 {
        let words = len.div_ceil(size_of::<u64>());
        buf.clear();
        buf.reserve(words);
        let byte_cap = (buf.capacity() * size_of::<u64>()).min(u32::MAX as usize) as u32;
        let mut needed: u32 = 0;
        // SAFETY: `buf.as_mut_ptr()` is 8-byte aligned and points to `byte_cap` writable bytes;
        // `needed` is a valid local out-pointer. We only read bytes within `0..total_bytes`
        // initialized by `NtQuerySystemInformation` upon success.
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION_CLASS,
                buf.as_mut_ptr().cast(),
                byte_cap,
                &mut needed,
            )
        };
        if status >= 0 {
            let total_bytes = if needed > 0 && (needed as usize) <= byte_cap as usize {
                needed as usize
            } else {
                byte_cap as usize
            };
            // Keep 64 KiB of headroom above the observed size for the next call.
            let next_hint = (total_bytes + 64 * 1024).max(256 * 1024);
            NT_BUF_HINT.store(next_hint, Ordering::Relaxed);
            let base = buf.as_ptr().cast::<u8>();
            let mut entries = Vec::with_capacity(512);
            let mut offset = 0usize;
            while offset + size_of::<SystemProcessInformation>() <= total_bytes {
                // SAFETY: `offset` is bounded within `buf` (which is 8-byte aligned; Windows
                // aligns every `SYSTEM_PROCESS_INFORMATION` entry to 8 bytes, and `read_unaligned`
                // handles any alignment safely).
                let info = unsafe {
                    base.add(offset)
                        .cast::<SystemProcessInformation>()
                        .read_unaligned()
                };
                let pid = info.unique_process_id as u32;
                let parent_pid = info.inherited_from_unique_process_id as u32;
                let created = if info.create_time > 0 {
                    info.create_time as u64
                } else {
                    0
                };
                let exe = if !info.image_name.buffer.is_null() && info.image_name.length >= 2 {
                    let units = (info.image_name.length / 2) as usize;
                    let start = info.image_name.buffer as usize;
                    let buf_start = base as usize;
                    let buf_end = buf_start + total_bytes;
                    let byte_len = units * 2;
                    if start >= buf_start && start.saturating_add(byte_len) <= buf_end {
                        // SAFETY: verified that `image_name.buffer[..units]` lies entirely within
                        // `buf[..total_bytes]`, and `UNICODE_STRING.Buffer` is 2-byte aligned.
                        let slice =
                            unsafe { std::slice::from_raw_parts(info.image_name.buffer, units) };
                        wide_to_lowercase(slice)
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };
                entries.push(ProcessEntry {
                    pid,
                    parent_pid,
                    exe,
                    created,
                });
                if info.next_entry_offset == 0 {
                    break;
                }
                let Some(next) = offset.checked_add(info.next_entry_offset as usize) else {
                    break;
                };
                if next <= offset {
                    break;
                }
                offset = next;
            }
            return Some(entries);
        }
        if status == STATUS_INFO_LENGTH_MISMATCH {
            len = (needed as usize).max(len.saturating_mul(2)) + 64 * 1024;
            continue;
        }
        return None;
    }
    None
}

/// One process in a [`ProcessTable`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessEntry {
    /// Process id.
    pub pid: u32,
    /// Process id of the creator, as recorded at creation (it may since have exited or been
    /// reused).
    pub parent_pid: u32,
    /// Executable file name only, lower-case, e.g. `"discord.exe"`.
    pub exe: String,
    /// Process creation FILETIME as u64; 0 when it could not be read.
    pub created: u64,
}

/// A snapshot of all processes, indexed by pid.
#[derive(Clone, Debug, Default)]
pub struct ProcessTable {
    entries: Vec<ProcessEntry>,
    by_pid: HashMap<u32, usize>,
}

impl ProcessTable {
    /// Captures all running processes with their parent PID, executable name and creation time.
    /// Uses a single `NtQuerySystemInformation(SystemProcessInformation)` call, falling back to
    /// `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` plus `GetProcessTimes` if unavailable.
    pub fn snapshot() -> Result<Self> {
        if let Some(entries) = snapshot_nt() {
            return Ok(Self::from_entries(entries));
        }
        Self::snapshot_toolhelp()
    }

    fn snapshot_toolhelp() -> Result<Self> {
        // SAFETY: plain call; the returned handle is owned by `snap` and closed on drop.
        let snap = OwnedHandle(
            unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
                .ctx("CreateToolhelp32Snapshot")?,
        );
        let mut entries = Vec::with_capacity(512);
        let mut pe = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: `snap` is a live process snapshot and `pe` has `dwSize` set.
        let mut ok = unsafe { Process32FirstW(snap.0, &mut pe) }.is_ok();
        while ok {
            let pid = pe.th32ProcessID;
            entries.push(ProcessEntry {
                pid,
                parent_pid: pe.th32ParentProcessID,
                exe: from_wide(&pe.szExeFile).to_lowercase(),
                created: process_creation_time(pid).unwrap_or(0),
            });
            // SAFETY: as above.
            ok = unsafe { Process32NextW(snap.0, &mut pe) }.is_ok();
        }
        Ok(Self::from_entries(entries))
    }

    /// Builds a table from entries (for tests and pure callers). A later entry with a pid that is
    /// already present replaces the index of the earlier one.
    pub fn from_entries(entries: Vec<ProcessEntry>) -> Self {
        let by_pid = entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.pid, i))
            .collect();
        Self { entries, by_pid }
    }

    /// All entries, in snapshot order.
    pub fn entries(&self) -> &[ProcessEntry] {
        &self.entries
    }

    /// The entry with `pid`.
    pub fn get(&self, pid: u32) -> Option<&ProcessEntry> {
        self.by_pid.get(&pid).map(|&i| &self.entries[i])
    }

    /// The parent entry, or None when there is none, when `pid == parent_pid`, or when both
    /// creation times are known and the parent was created after the child (PID reuse).
    pub fn parent(&self, pid: u32) -> Option<&ProcessEntry> {
        let child = self.get(pid)?;
        self.valid_parent_of(child)
    }

    /// Ancestors, nearest first, at most 64 steps, stopping on a cycle.
    pub fn ancestors(&self, pid: u32) -> Vec<&ProcessEntry> {
        let mut out: Vec<&ProcessEntry> = Vec::new();
        let mut cur = pid;
        while out.len() < MAX_ANCESTORS {
            let Some(p) = self.parent(cur) else { break };
            if p.pid == pid || out.iter().any(|e| e.pid == p.pid) {
                break;
            }
            out.push(p);
            cur = p.pid;
        }
        out
    }

    /// Direct children (using the same validity rule as [`parent`](Self::parent)).
    pub fn children(&self, pid: u32) -> Vec<&ProcessEntry> {
        self.entries
            .iter()
            .filter(|c| {
                c.parent_pid == pid && self.valid_parent_of(c).is_some_and(|p| p.pid == pid)
            })
            .collect()
    }

    fn valid_parent_of(&self, child: &ProcessEntry) -> Option<&ProcessEntry> {
        if child.parent_pid == child.pid {
            return None;
        }
        let parent = self.get(child.parent_pid)?;
        if child.created != 0 && parent.created != 0 && parent.created > child.created {
            return None;
        }
        Some(parent)
    }
}

/// Creation time of one process as a FILETIME u64, None if it cannot be opened.
pub fn process_creation_time(pid: u32) -> Option<u64> {
    // SAFETY: plain call; the returned handle is owned by `h` and closed on drop.
    let h =
        OwnedHandle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: `h` is a live process handle with PROCESS_QUERY_LIMITED_INFORMATION access and all
    // four out-pointers point to writable locals.
    unsafe { GetProcessTimes(h.0, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    Some(((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64)
}

/// Closes a kernel handle on drop.
struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by a successful Win32 call, is owned by this wrapper and
        // is closed exactly once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(pid: u32, parent_pid: u32, created: u64) -> ProcessEntry {
        ProcessEntry {
            pid,
            parent_pid,
            exe: format!("p{pid}.exe"),
            created,
        }
    }

    fn pids(v: &[&ProcessEntry]) -> Vec<u32> {
        v.iter().map(|e| e.pid).collect()
    }

    #[test]
    fn normal_chain() {
        let t = ProcessTable::from_entries(vec![
            e(4, 0, 1),
            e(100, 4, 10),
            e(200, 100, 20),
            e(300, 200, 30),
            e(301, 200, 31),
        ]);
        assert_eq!(t.parent(300).unwrap().pid, 200);
        assert_eq!(pids(&t.ancestors(300)), [200, 100, 4]);
        assert_eq!(pids(&t.children(200)), [300, 301]);
        assert!(t.children(300).is_empty());
        assert!(t.parent(4).is_none()); // pid 0 not in table
        assert!(t.parent(999).is_none());
        assert_eq!(t.get(100).unwrap().exe, "p100.exe");
        assert_eq!(t.entries().len(), 5);
    }

    #[test]
    fn pid_reuse_rejected() {
        // 200's original parent 100 exited and pid 100 was reused by a later process.
        let t = ProcessTable::from_entries(vec![e(100, 4, 50), e(200, 100, 20), e(4, 0, 1)]);
        assert!(t.parent(200).is_none());
        assert!(t.ancestors(200).is_empty());
        assert!(t.children(100).is_empty());
        assert_eq!(pids(&t.children(4)), [100]);
    }

    #[test]
    fn unknown_creation_time_keeps_link() {
        let t = ProcessTable::from_entries(vec![e(100, 4, 0), e(200, 100, 20), e(300, 200, 0)]);
        assert_eq!(t.parent(200).unwrap().pid, 100);
        assert_eq!(t.parent(300).unwrap().pid, 200);
        assert_eq!(pids(&t.ancestors(300)), [200, 100]);
        assert_eq!(pids(&t.children(100)), [200]);
    }

    #[test]
    fn self_parent_and_cycle() {
        let t = ProcessTable::from_entries(vec![e(7, 7, 0), e(1, 2, 0), e(2, 1, 0)]);
        assert!(t.parent(7).is_none());
        assert!(t.children(7).is_empty());
        assert!(t.ancestors(7).is_empty());
        assert_eq!(pids(&t.ancestors(1)), [2]);
        assert_eq!(pids(&t.ancestors(2)), [1]);
        assert_eq!(pids(&t.children(1)), [2]);
    }

    #[test]
    fn long_chain_capped_at_64() {
        // 1 <- 2 <- ... <- 200, all with unknown or increasing creation times.
        let entries = (1..=200u32).map(|p| e(p, p - 1, p as u64)).collect();
        let t = ProcessTable::from_entries(entries);
        let a = t.ancestors(200);
        assert_eq!(a.len(), 64);
        assert_eq!(a[0].pid, 199);
        assert_eq!(a[63].pid, 136);
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_snapshot_contains_self() {
        let t = ProcessTable::snapshot().expect("snapshot");
        let me = std::process::id();
        let entry = t.get(me).expect("current process in table");
        println!("{} processes; self = {entry:?}", t.entries().len());
        assert_ne!(entry.created, 0);
        assert_eq!(process_creation_time(me), Some(entry.created));
        let parent = t.parent(me).expect("parent of current process");
        println!(
            "parent = {parent:?}; ancestors = {:?}",
            t.ancestors(me).iter().map(|e| &e.exe).collect::<Vec<_>>()
        );
    }
}
