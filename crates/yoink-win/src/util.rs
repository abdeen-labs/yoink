// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Small Win32 helpers: system RNG, UTF-16 strings, session id.

use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::GetCurrentProcessId;

use crate::error::{Result, ResultExt};

/// Fills `buf` from the system-preferred RNG (`BCryptGenRandom`).
pub fn random_bytes(buf: &mut [u8]) -> Result<()> {
    for chunk in buf.chunks_mut(u32::MAX as usize) {
        // SAFETY: `chunk` is a valid writable slice of at most u32::MAX bytes; no algorithm handle
        // is passed, as BCRYPT_USE_SYSTEM_PREFERRED_RNG requires.
        unsafe { BCryptGenRandom(None, chunk, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
            .ok()
            .ctx("BCryptGenRandom")?;
    }
    Ok(())
}

/// `s` as NUL-terminated UTF-16.
pub fn to_wide(s: &str) -> Vec<u16> {
    let mut v = Vec::with_capacity(s.len() + 1);
    v.extend(s.encode_utf16());
    v.push(0);
    v
}

/// UTF-16 to `String`, stopping at the first NUL (or the end of `buf`). Invalid surrogates become
/// U+FFFD.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Terminal Services session id of the current process (0 if it cannot be read, which does not
/// happen for the calling process in practice).
pub fn current_session_id() -> u32 {
    let mut id = 0u32;
    // SAFETY: `id` is a valid, writable u32; GetCurrentProcessId cannot fail.
    if let Err(e) = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut id) } {
        log::warn!("ProcessIdToSessionId failed: {e}");
        return 0;
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_round_trip() {
        for s in [
            "",
            "discord.exe",
            "Ünïcödé ✓ 🎮",
            "C:\\Users\\x\\Videos\\Yoink",
        ] {
            let w = to_wide(s);
            assert_eq!(*w.last().unwrap(), 0);
            assert_eq!(w.iter().filter(|&&c| c == 0).count(), 1);
            assert_eq!(from_wide(&w), s);
        }
        let mut fixed = [0u16; 16];
        for (d, c) in fixed.iter_mut().zip("abc".encode_utf16()) {
            *d = c;
        }
        assert_eq!(from_wide(&fixed), "abc");
        assert_eq!(from_wide(&[0x61, 0x62]), "ab"); // no terminator
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_random_and_session() {
        let mut b = [0u8; 32];
        random_bytes(&mut b).expect("random");
        assert!(b.iter().any(|&x| x != 0));
        random_bytes(&mut []).expect("empty");
        println!("session id {}", current_session_id());
    }
}
