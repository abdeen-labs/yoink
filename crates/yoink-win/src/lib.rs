// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Windows glue shared by several Yoink crates: the QPC clock, the precise timer, COM and Media
//! Foundation guards, the D3D11 device, the process table, and small Win32 utilities.

pub mod clock;
pub mod com;
pub mod display_owner;
pub mod error;
pub mod gpu;
pub mod perf;
pub mod process;
pub mod timer;
pub mod util;

pub use clock::QpcClock;
pub use com::{ComGuard, MfGuard};
pub use display_owner::DisplayOwner;
pub use error::{Error, Result, ResultExt};
pub use gpu::GpuDevice;
pub use process::{ProcessEntry, ProcessTable};
pub use timer::PreciseTimer;
