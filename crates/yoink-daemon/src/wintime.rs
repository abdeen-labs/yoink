// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Wall-clock time from Windows: local time for file names and log lines, UTC for metadata.

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use yoink_proto::DateTime;

/// A calendar time with milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WallTime {
    /// Date and time to the second.
    pub dt: DateTime,
    /// Milliseconds, 0..=999.
    pub millis: u16,
}

fn convert(st: SYSTEMTIME) -> WallTime {
    WallTime {
        dt: DateTime {
            year: st.wYear,
            month: st.wMonth as u8,
            day: st.wDay as u8,
            hour: st.wHour as u8,
            minute: st.wMinute as u8,
            second: st.wSecond as u8,
        },
        millis: st.wMilliseconds,
    }
}

/// Local time (`GetLocalTime`).
pub fn local_now() -> WallTime {
    // SAFETY: plain call that fills and returns a SYSTEMTIME by value.
    convert(unsafe { GetLocalTime() })
}

/// UTC (`GetSystemTime`).
pub fn utc_now() -> WallTime {
    // SAFETY: plain call that fills and returns a SYSTEMTIME by value.
    convert(unsafe { GetSystemTime() })
}
