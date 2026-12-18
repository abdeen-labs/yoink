// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! A snapshot of the process tree with PID-reuse-safe parent links.

use std::collections::HashMap;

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
    /// `CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS)` plus `GetProcessTimes` per process
    /// (`OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION`; failures leave `created` at 0).
    pub fn snapshot() -> Result<Self> {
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
