// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The pipe's security descriptor: a protected DACL with one entry, full access for the current
//! user's SID. Nobody else (not even administrators or SYSTEM) may open the pipe.

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{HSTRING, PWSTR};

/// SDDL of the pipe's descriptor for the user `sid` (`S-1-5-21-...`): `D:` DACL, `P` protected
/// (nothing inherited), one ACE allowing (`A`) generic all (`GA`) to `sid`.
pub fn pipe_sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

/// The current user's SID as a string.
pub fn current_user_sid() -> Result<String, String> {
    let mut token = HANDLE::default();
    // SAFETY: the pseudo handle of the current process is valid; `token` receives a handle we
    // close below.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .map_err(|e| format!("OpenProcessToken: {e}"))?;
    let result = (|| {
        let mut len = 0u32;
        // SAFETY: a size query with no buffer; it fails with ERROR_INSUFFICIENT_BUFFER and sets
        // `len`.
        let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut len) };
        if len == 0 {
            return Err("GetTokenInformation(TokenUser) returned no size".to_owned());
        }
        // u64 elements keep the TOKEN_USER (which holds pointers) 8-byte aligned.
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        // SAFETY: `buf` is writable and at least `len` bytes long.
        unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                len,
                &mut len,
            )
        }
        .map_err(|e| format!("GetTokenInformation(TokenUser): {e}"))?;
        // SAFETY: the call above filled `buf` with a TOKEN_USER at its (aligned) start; its SID
        // pointer points into `buf`, which lives until the end of this closure.
        let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
        let mut s = PWSTR::null();
        // SAFETY: `user.User.Sid` is a valid SID (see above); `s` receives a LocalAlloc'd string.
        unsafe { ConvertSidToStringSidW(user.User.Sid, &mut s) }
            .map_err(|e| format!("ConvertSidToStringSidW: {e}"))?;
        // SAFETY: `s` is the NUL-terminated string just returned.
        let text = unsafe { s.to_string() }.map_err(|e| format!("SID string: {e}"));
        // SAFETY: `s` was allocated by ConvertSidToStringSidW with LocalAlloc; freed once.
        unsafe { LocalFree(Some(HLOCAL(s.0.cast()))) };
        text
    })();
    // SAFETY: `token` was opened above and is closed once.
    let _ = unsafe { CloseHandle(token) };
    result
}

/// A self-relative security descriptor allocated by Windows, freed on drop, and the
/// `SECURITY_ATTRIBUTES` that point to it.
pub struct PipeSecurity {
    sd: PSECURITY_DESCRIPTOR,
    attrs: SECURITY_ATTRIBUTES,
}

impl PipeSecurity {
    /// The descriptor for the current user.
    pub fn current_user() -> Result<PipeSecurity, String> {
        let sid = current_user_sid()?;
        let sddl = HSTRING::from(pipe_sddl(&sid));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sddl` is a valid NUL-terminated string; `sd` receives a LocalAlloc'd
        // descriptor that `Drop` frees.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &sddl,
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .map_err(|e| format!("ConvertStringSecurityDescriptorToSecurityDescriptorW: {e}"))?;
        Ok(PipeSecurity {
            sd,
            attrs: SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            },
        })
    }

    /// The attributes to pass to `CreateNamedPipeW`. Valid while `self` lives.
    pub fn attributes(&self) -> *const SECURITY_ATTRIBUTES {
        &self.attrs
    }
}

impl Drop for PipeSecurity {
    fn drop(&mut self) {
        // SAFETY: `sd` was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW
        // with LocalAlloc and is freed once; nothing uses `attrs` after this.
        unsafe { LocalFree(Some(HLOCAL(self.sd.0))) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sddl_grants_only_the_user() {
        assert_eq!(
            pipe_sddl("S-1-5-21-1-2-3-1001"),
            "D:P(A;;GA;;;S-1-5-21-1-2-3-1001)"
        );
    }

    #[test]
    fn current_user_descriptor() {
        let sid = current_user_sid().expect("sid");
        assert!(sid.starts_with("S-1-"), "{sid}");
        let sec = PipeSecurity::current_user().expect("descriptor");
        // SAFETY: the pointer refers to `sec.attrs`, alive for this borrow.
        let a = unsafe { &*sec.attributes() };
        assert!(!a.lpSecurityDescriptor.is_null());
        assert_eq!(a.nLength as usize, size_of::<SECURITY_ATTRIBUTES>());
    }
}
