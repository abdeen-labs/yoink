// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Audio sessions on the active render endpoints: which processes play (or have played) audio.

use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::{
    AudioSessionStateExpired, DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, eConsole, eRender,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::core::Interface;
use yoink_win::ProcessTable;

use crate::com::{com_scope, device_id, enumerator, friendly_name, take_pwstr};
use crate::error::{AudioError, Ctx};
use crate::router::{RenderEndpoint, RenderEndpoints};

/// A process holding an audio session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionProcess {
    /// Process id.
    pub pid: u32,
    /// Lower-case exe file name; empty when the process is gone.
    pub exe: String,
    /// The session's display name (often empty; applications rarely set one).
    pub display_name: String,
}

/// Every process that holds a non-expired audio session on an active render endpoint, except the
/// system-sounds session and pid 0, sorted by pid.
pub fn list_session_processes() -> Result<Vec<SessionProcess>, AudioError> {
    let _com = com_scope()?;
    let mut scanner = SessionScanner::new()?;
    let raw = scanner.scan(false)?;
    let table = ProcessTable::snapshot()?;
    Ok(raw.with_exe(&table))
}

/// Raw scan result: (pid, display name), sorted by pid, one entry per pid.
#[derive(Clone, Debug, Default)]
pub(crate) struct SessionList(pub Vec<(u32, String)>);

impl SessionList {
    pub(crate) fn pids(&self) -> Vec<u32> {
        self.0.iter().map(|(p, _)| *p).collect()
    }

    pub(crate) fn with_exe(&self, table: &ProcessTable) -> Vec<SessionProcess> {
        self.0
            .iter()
            .map(|(pid, name)| SessionProcess {
                pid: *pid,
                exe: table.get(*pid).map(|e| e.exe.clone()).unwrap_or_default(),
                display_name: name.clone(),
            })
            .collect()
    }
}

/// Enumerates sessions, keeping one session manager per render endpoint between scans. The same
/// enumeration also yields the active render endpoints and the default one, for the tracks in
/// device mode (D-50); friendly names are read once per endpoint and kept.
pub(crate) struct SessionScanner {
    en: IMMDeviceEnumerator,
    managers: Vec<(String, IAudioSessionManager2)>,
    outputs: RenderEndpoints,
}

impl SessionScanner {
    pub(crate) fn new() -> Result<Self, AudioError> {
        Ok(Self {
            en: enumerator()?,
            managers: Vec::new(),
            outputs: RenderEndpoints::default(),
        })
    }

    /// The active render endpoints and the default one as of the last successful scan (the
    /// previous list is kept when a scan fails).
    pub(crate) fn outputs(&self) -> &RenderEndpoints {
        &self.outputs
    }

    /// One scan over all active render endpoints. The default output is looked up only when
    /// `resolve_default` is set (a track records the default output): the lookup is a call into
    /// the audio service that costs about 2 ms on the dev machine; without it `default_id` is
    /// `None`.
    pub(crate) fn scan(&mut self, resolve_default: bool) -> Result<SessionList, AudioError> {
        // SAFETY: plain COM calls on live objects.
        let coll = unsafe { self.en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
            .ctx("EnumAudioEndpoints(eRender)")?;
        // SAFETY: as above.
        let n = unsafe { coll.GetCount() }.ctx("IMMDeviceCollection::GetCount")?;
        let default_id = if resolve_default {
            // SAFETY: plain COM call on a live enumerator; no default output is not an error.
            unsafe { self.en.GetDefaultAudioEndpoint(eRender, eConsole) }
                .ok()
                .and_then(|d| device_id(&d).ok())
        } else {
            None
        };
        let mut keep: Vec<(String, IAudioSessionManager2)> = Vec::with_capacity(n as usize);
        let mut active: Vec<RenderEndpoint> = Vec::with_capacity(n as usize);
        for i in 0..n {
            // SAFETY: `i` is below the collection's count.
            let Ok(dev) = (unsafe { coll.Item(i) }) else {
                continue;
            };
            let Ok(id) = device_id(&dev) else { continue };
            let name = match self.outputs.active.iter().find(|e| e.id == id) {
                Some(e) => e.name.clone(),
                None => friendly_name(&dev).unwrap_or_else(|| id.clone()),
            };
            active.push(RenderEndpoint {
                id: id.clone(),
                name,
            });
            if let Some(pos) = self.managers.iter().position(|(k, _)| *k == id) {
                keep.push(self.managers.swap_remove(pos));
                continue;
            }
            // SAFETY: plain COM activation on a live device.
            match unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) } {
                Ok(m) => keep.push((id, m)),
                Err(e) => log::debug!("IAudioSessionManager2 activation failed: {e}"),
            }
        }
        self.managers = keep;
        self.outputs = RenderEndpoints { active, default_id };

        let mut out: Vec<(u32, String)> = Vec::new();
        for (_, m) in &self.managers {
            // SAFETY: plain COM calls on live objects.
            let Ok(se) = (unsafe { m.GetSessionEnumerator() }) else {
                continue;
            };
            // SAFETY: as above.
            let count = unsafe { se.GetCount() }.unwrap_or(0);
            for i in 0..count {
                // SAFETY: `i` is below the enumerator's count.
                let Ok(ctl) = (unsafe { se.GetSession(i) }) else {
                    continue;
                };
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                // SAFETY: plain COM calls on a live session control.
                unsafe {
                    if ctl2.IsSystemSoundsSession() == S_OK {
                        continue;
                    }
                    if ctl.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                        continue;
                    }
                    let Ok(pid) = ctl2.GetProcessId() else {
                        continue;
                    };
                    if pid == 0 || out.iter().any(|(p, _)| *p == pid) {
                        continue;
                    }
                    let name = ctl.GetDisplayName().map(take_pwstr).unwrap_or_default();
                    out.push((pid, name));
                }
            }
        }
        out.sort_by_key(|(p, _)| *p);
        Ok(SessionList(out))
    }
}
