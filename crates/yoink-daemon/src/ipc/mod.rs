// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The IPC server (architecture 12): [`handle`] is its public side, [`server`] owns the pipe
//! and its thread, [`queue`] bounds
//! what waits for each client, [`security`] restricts the pipe to the current user, [`dispatch`]
//! routes requests and [`subs`] keeps the event subscriptions.

pub mod dispatch;
pub mod handle;
pub mod queue;
pub mod security;
pub mod server;
pub mod subs;

pub use handle::{ClientId, Inbound, IpcHandle, IpcServer};
