// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! RAII guards for COM apartment initialisation and Media Foundation startup.

use std::marker::PhantomData;

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use crate::error::{Error, Result, ResultExt};

/// Keeps the calling thread in the multithreaded apartment. Dropping it calls `CoUninitialize`
/// on the same thread, which is why it is `!Send`.
#[derive(Debug)]
pub struct ComGuard {
    _not_send: PhantomData<*const ()>,
}

impl ComGuard {
    /// `CoInitializeEx(COINIT_MULTITHREADED)`. `S_FALSE` (already initialised as MTA) is success
    /// and is still balanced by `CoUninitialize` on drop; `RPC_E_CHANGED_MODE` (the thread is an
    /// STA) is an error.
    pub fn init_mta() -> Result<Self> {
        // SAFETY: no reserved pointer is passed; the matching CoUninitialize runs in Drop on this
        // thread because the guard is !Send.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            return Err(Error::Windows {
                context: "CoInitializeEx(COINIT_MULTITHREADED): thread is already single-threaded",
                source: hr.into(),
            });
        }
        hr.ok().ctx("CoInitializeEx")?;
        Ok(Self {
            _not_send: PhantomData,
        })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: balances the successful CoInitializeEx in `init_mta`, on the same thread.
        unsafe { CoUninitialize() };
    }
}

/// Keeps Media Foundation started. Dropping it calls `MFShutdown`. Startup and shutdown are
/// reference counted per process, so several guards may coexist.
#[derive(Debug)]
pub struct MfGuard {
    _private: (),
}

impl MfGuard {
    /// `MFStartup(MF_VERSION, MFSTARTUP_FULL)`.
    pub fn start() -> Result<Self> {
        // SAFETY: plain call with constant arguments; balanced by MFShutdown in Drop.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.ctx("MFStartup")?;
        Ok(Self { _private: () })
    }
}

impl Drop for MfGuard {
    fn drop(&mut self) {
        // SAFETY: balances the successful MFStartup in `start`.
        if let Err(e) = unsafe { MFShutdown() } {
            log::warn!("MFShutdown failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn com_mta_nests_and_mf_starts() {
        std::thread::spawn(|| {
            let a = ComGuard::init_mta().expect("first init");
            let b = ComGuard::init_mta().expect("second init (S_FALSE)");
            let mf = MfGuard::start().expect("MFStartup");
            drop(mf);
            drop(b);
            drop(a);
        })
        .join()
        .unwrap();
    }
}
