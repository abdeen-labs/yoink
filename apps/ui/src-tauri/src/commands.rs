// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Tauri commands of the foundation: the daemon connection, app info and launch arguments.

use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::daemon::{self, ConnectionInfo, DaemonClient, IpcErrorDto};
use crate::launch::LaunchArgs;

/// Result of `app_info()`.
#[derive(Clone, Debug, Serialize)]
pub struct AppInfo {
    /// Version of the UI (the workspace version).
    pub version: String,
    /// Active profile.
    pub profile: String,
    /// True in debug builds.
    pub debug: bool,
}

/// Forwards one request to the daemon (10 s timeout). Errors keep the daemon's `code` and
/// `message`; without a connection the code is `not_connected`.
#[tauri::command]
pub async fn daemon_request(
    client: State<'_, DaemonClient>,
    method: String,
    params: Option<Value>,
) -> Result<Value, IpcErrorDto> {
    let params = match params {
        None | Some(Value::Null) => Value::Object(serde_json::Map::new()),
        Some(p) => p,
    };
    client.request(&method, params).await
}

/// Sets the full set of daemon event topics this window wants.
#[tauri::command]
pub fn daemon_subscribe(client: State<'_, DaemonClient>, topics: Vec<String>) {
    client.set_topics(topics);
}

/// The current connection state.
#[tauri::command]
pub fn daemon_connection(client: State<'_, DaemonClient>) -> ConnectionInfo {
    client.connection()
}

/// Starts `yoinkd.exe` from the directory of this executable (off the UI thread).
#[tauri::command]
pub async fn daemon_start() -> Result<(), String> {
    tokio::task::spawn_blocking(daemon::start_daemon)
        .await
        .map_err(|e| format!("daemon start task failed: {e}"))?
        .inspect_err(|e| log::warn!("daemon_start: {e}"))
}

/// Version, profile and build type.
#[tauri::command]
pub fn app_info(info: State<'_, AppInfo>) -> AppInfo {
    info.inner().clone()
}

/// The arguments this instance was started with.
#[tauri::command]
pub fn launch_args(args: State<'_, LaunchArgs>) -> LaunchArgs {
    args.inner().clone()
}
