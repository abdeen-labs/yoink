// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Tauri commands of the updater (architecture 17): all the page can do about updates. Errors
//! reach the page as `{ code, message }`.

use std::sync::Arc;

use tauri::State;

use super::{UpdateStatus, Updater, open_releases_page};
use crate::daemon::IpcErrorDto;
use crate::library::media::join_error;
use crate::library::{code, err, shell};

/// The update status now.
#[tauri::command]
pub fn update_status(updater: State<'_, Arc<Updater>>) -> UpdateStatus {
    updater.status()
}

/// A check the user asked for. A failed request is not an error of the command: it comes back
/// as `error` in the status. `update_off` on a copy that never checks, `busy` while a check or
/// an install runs.
#[tauri::command]
pub async fn update_check(updater: State<'_, Arc<Updater>>) -> Result<UpdateStatus, IpcErrorDto> {
    let updater = Arc::clone(&updater);
    updater.check().await
}

/// Starts downloading and installing the available update; progress and the outcome arrive as
/// `update://status` events, and on success the window exits. `update_none`, `update_portable`,
/// `update_off`, or `busy` (an export is running, or an update already is).
#[tauri::command]
pub fn update_install(updater: State<'_, Arc<Updater>>) -> Result<(), IpcErrorDto> {
    updater.install()
}

/// Opens the releases page in the default browser.
#[tauri::command]
pub async fn update_open_download_page() -> Result<(), IpcErrorDto> {
    tokio::task::spawn_blocking(|| {
        shell::on_sta_thread(open_releases_page)
            .and_then(|r| r)
            .map_err(|m| err(code::IO, m))
    })
    .await
    .map_err(join_error)?
}
