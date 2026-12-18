// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Small COM and MMDevice helpers.

use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE};
use windows::Win32::Media::Audio::{IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, PWSTR};
use yoink_win::ComGuard;

use crate::error::{AudioError, Ctx};

/// `PKEY_Device_FriendlyName` (functiondiscoverykeys_devpkey.h), defined here to avoid pulling in
/// a whole `windows` feature for one constant.
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

/// Joins the MTA for the current thread if COM is not initialized yet. Returns `None` (and does
/// nothing) when the thread is already in a single-threaded apartment, which works for every
/// call made here.
pub(crate) fn com_scope() -> Result<Option<ComGuard>, AudioError> {
    match ComGuard::init_mta() {
        Ok(g) => Ok(Some(g)),
        Err(e) if e.hresult() == Some(RPC_E_CHANGED_MODE) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// A new `IMMDeviceEnumerator`.
pub(crate) fn enumerator() -> Result<IMMDeviceEnumerator, AudioError> {
    // SAFETY: plain COM activation of an in-box class; COM is initialized on this thread.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .ctx("CoCreateInstance(MMDeviceEnumerator)")
}

/// Takes ownership of a COM-allocated wide string, converting it and freeing it.
pub(crate) fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: `p` is a valid NUL-terminated string allocated with CoTaskMemAlloc by the callee
    // that returned it; it is read once and then freed exactly once.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// The endpoint id string of a device.
pub(crate) fn device_id(dev: &IMMDevice) -> Result<String, AudioError> {
    // SAFETY: plain COM call on a live device.
    let p = unsafe { dev.GetId() }.ctx("IMMDevice::GetId")?;
    Ok(take_pwstr(p))
}

/// The friendly name of a device ("Microphone (USB Audio)"), if it can be read.
pub(crate) fn friendly_name(dev: &IMMDevice) -> Option<String> {
    // SAFETY: plain COM calls on a live device. The PROPVARIANT returned by GetValue is owned
    // here and cleared exactly once; the string from PropVariantToStringAlloc is freed by
    // `take_pwstr`.
    unsafe {
        let store = dev.OpenPropertyStore(STGM_READ).ok()?;
        let mut pv = store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME).ok()?;
        let s = PropVariantToStringAlloc(&pv).ok().map(take_pwstr);
        let _ = PropVariantClear(&mut pv);
        s.filter(|s| !s.is_empty())
    }
}
