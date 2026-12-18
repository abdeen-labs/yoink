// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Media Foundation helpers shared by the video and audio encoders.

use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, MFT_ENUM_FLAG, MFT_REGISTER_TYPE_INFO, MFTEnumEx,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{GUID, PWSTR};

use crate::error::{Ctx, EncodeError};

/// `MFTEnumEx` for one category and output type; returns owned activation objects in the order
/// Media Foundation sorted them.
pub(crate) fn enum_activates(
    category: GUID,
    flags: MFT_ENUM_FLAG,
    output: MFT_REGISTER_TYPE_INFO,
) -> Result<Vec<IMFActivate>, EncodeError> {
    let mut array: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: `output` outlives the call; the out-pointers point to locals. On success
    // `array` is a CoTaskMem array of `count` owned interface pointers.
    unsafe { MFTEnumEx(category, flags, None, Some(&output), &mut array, &mut count) }
        .ctx("MFTEnumEx")?;
    let mut out = Vec::with_capacity(count as usize);
    if !array.is_null() {
        for i in 0..count as usize {
            // SAFETY: `i < count`, so the element is inside the array. `read` moves the owned
            // reference out; the array itself is freed below without releasing elements.
            if let Some(a) = unsafe { std::ptr::read(array.add(i)) } {
                out.push(a);
            }
        }
        // SAFETY: `array` was allocated by MFTEnumEx with CoTaskMemAlloc and every element
        // has been moved out.
        unsafe { CoTaskMemFree(Some(array as *const _)) };
    }
    Ok(out)
}

/// A string attribute (`GetAllocatedString`), or `None` when it is missing.
pub(crate) fn get_string(attrs: &IMFAttributes, key: &GUID) -> Option<String> {
    let mut p = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: `key` and the out-pointers are valid; on success `p` is a CoTaskMem string that is
    // freed below.
    unsafe { attrs.GetAllocatedString(key, &mut p, &mut len) }.ok()?;
    if p.is_null() {
        return None;
    }
    // SAFETY: `p` points to `len` UTF-16 units followed by a NUL, as GetAllocatedString returns.
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.0, len as usize) });
    // SAFETY: `p` was allocated with CoTaskMemAlloc by GetAllocatedString.
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    Some(s)
}

/// A blob attribute, or `None` when it is missing.
pub(crate) fn get_blob(attrs: &IMFAttributes, key: &GUID) -> Option<Vec<u8>> {
    // SAFETY: `key` is a valid GUID.
    let size = unsafe { attrs.GetBlobSize(key) }.ok()?;
    let mut v = vec![0u8; size as usize];
    let mut got = 0u32;
    // SAFETY: `v` has room for `size` bytes; `got` receives the copied length.
    unsafe { attrs.GetBlob(key, &mut v, Some(&mut got)) }.ok()?;
    v.truncate(got as usize);
    Some(v)
}

/// Packs two `u32`s the way `MFSetAttributeSize` / `MFSetAttributeRatio` do.
#[inline]
pub(crate) fn pack2(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

/// Maps `MFT_ENUM_HARDWARE_VENDOR_ID_Attribute` (for example `"VEN_10DE"`) to a vendor name:
/// `NVIDIA`, `AMD`, `Intel`, or the raw string.
pub fn vendor_name(raw: &str) -> String {
    let id = raw
        .trim()
        .strip_prefix("VEN_")
        .or_else(|| raw.trim().strip_prefix("ven_"))
        .and_then(|h| u32::from_str_radix(h, 16).ok());
    match id {
        Some(0x10DE) => "NVIDIA".into(),
        Some(0x1002) | Some(0x1022) => "AMD".into(),
        Some(0x8086) => "Intel".into(),
        _ => raw.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_ids() {
        assert_eq!(vendor_name("VEN_10DE"), "NVIDIA");
        assert_eq!(vendor_name("VEN_1002"), "AMD");
        assert_eq!(vendor_name("VEN_1022"), "AMD");
        assert_eq!(vendor_name("VEN_8086"), "Intel");
        assert_eq!(vendor_name("ven_10de"), "NVIDIA");
        assert_eq!(vendor_name("VEN_5143"), "VEN_5143");
        assert_eq!(vendor_name(""), "");
        assert_eq!(vendor_name("garbage"), "garbage");
    }

    #[test]
    fn packing() {
        assert_eq!(pack2(1920, 1080), (1920u64 << 32) | 1080);
        assert_eq!(pack2(60, 1), (60u64 << 32) | 1);
    }
}
