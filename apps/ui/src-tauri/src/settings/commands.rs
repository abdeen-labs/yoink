// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Tauri commands of the settings page (architecture 14.3). Errors reach the page as
//! `{ code, message }`. None of them talks to the recorder.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::{State, WebviewWindow};
use yoink_proto::Settings;

use super::dialog::{self, DialogKind, DialogRequest, FileFilter};
use super::{
    Estimate, HotkeyChecked, OpenAction, SettingsInfo, check_hotkey, estimate, find_notices,
    program_dir,
};
use crate::daemon::IpcErrorDto;
use crate::library::media::join_error;
use crate::library::{FfmpegStatus, Library, code, err, shell};

fn hwnd(window: &WebviewWindow) -> Result<isize, IpcErrorDto> {
    window
        .hwnd()
        .map(|h| h.0 as isize)
        .map_err(|e| err(code::INTERNAL, e.to_string()))
}

/// Shows a dialog owned by `window` on a thread of its own (the shell needs an STA).
pub(crate) async fn show_dialog(
    window: &WebviewWindow,
    request: DialogRequest,
) -> Result<Option<String>, IpcErrorDto> {
    let owner = hwnd(window)?;
    tokio::task::spawn_blocking(move || {
        dialog::pick(&request, |r| {
            let r = r.clone();
            shell::on_sta_thread(move || dialog::show(owner, &r)).and_then(|x| x)
        })
    })
    .await
    .map_err(join_error)?
}

/// The recorder's buffer figures for the settings as edited.
#[tauri::command]
pub fn settings_estimate(settings: Settings) -> Estimate {
    estimate(settings)
}

/// Checks a captured combination with the recorder's rules.
#[tauri::command]
pub fn hotkey_check(text: String) -> Result<HotkeyChecked, IpcErrorDto> {
    check_hotkey(&text)
}

/// The folder dialog, opened at `start` (or its nearest existing parent); `null` when
/// cancelled.
#[tauri::command]
pub async fn pick_folder(
    window: WebviewWindow,
    library: State<'_, Arc<Library>>,
    start: Option<String>,
    title: Option<String>,
) -> Result<Option<String>, IpcErrorDto> {
    let fallback = library.paths.default_clips_dir.clone();
    let request = DialogRequest {
        kind: DialogKind::Folder,
        title: title.unwrap_or_else(|| "Choose a folder".to_owned()),
        start: dialog::start_folder(start.as_deref(), Some(&fallback)),
    };
    show_dialog(&window, request).await
}

/// The file dialog for one kind of file, such as `ffmpeg.exe`; `null` when cancelled.
#[tauri::command]
pub async fn pick_file(
    window: WebviewWindow,
    start: Option<String>,
    filter: FileFilter,
    title: Option<String>,
) -> Result<Option<String>, IpcErrorDto> {
    let request = DialogRequest {
        title: title.unwrap_or_else(|| format!("Locate {}", filter.pattern)),
        kind: DialogKind::File(vec![filter]),
        start: dialog::start_folder(start.as_deref(), None),
    };
    show_dialog(&window, request).await
}

/// Forgets the detected FFmpeg (also a failure), reads the settings again and detects anew.
#[tauri::command]
pub async fn ffmpeg_recheck(library: State<'_, Arc<Library>>) -> Result<FfmpegStatus, IpcErrorDto> {
    let lib = Arc::clone(&library);
    lib.forget_ffmpeg();
    Ok(lib.ffmpeg_status().await)
}

/// Default clips folder, logs folder, and whether a licence file is next to the program.
#[tauri::command]
pub fn settings_info(library: State<'_, Arc<Library>>) -> SettingsInfo {
    let notices = program_dir().and_then(|d| find_notices(&d)).is_some();
    SettingsInfo {
        default_clips_dir: library
            .paths
            .default_clips_dir
            .to_string_lossy()
            .into_owned(),
        logs_dir: library.paths.logs_dir().to_string_lossy().into_owned(),
        notices,
    }
}

/// Opens a folder in Explorer (`missing` when it does not exist; nothing is created).
fn open_dir(dir: PathBuf) -> Result<(), IpcErrorDto> {
    if !dir.is_dir() {
        return Err(err(
            code::MISSING,
            format!("{} does not exist yet.", dir.display()),
        ));
    }
    shell::on_sta_thread(move || shell::open_folder(&dir))
        .and_then(|r| r)
        .map_err(|m| err(code::IO, m))
}

/// Opens the log folder in Explorer.
#[tauri::command]
pub async fn open_logs_folder(library: State<'_, Arc<Library>>) -> Result<(), IpcErrorDto> {
    let dir = library.paths.logs_dir();
    tokio::task::spawn_blocking(move || open_dir(dir))
        .await
        .map_err(join_error)?
}

/// Opens the export folder of the settings in Explorer.
#[tauri::command]
pub async fn export_open_folder(library: State<'_, Arc<Library>>) -> Result<(), IpcErrorDto> {
    let lib = Arc::clone(&library);
    tokio::task::spawn_blocking(move || open_dir(lib.paths.export_dir(&lib.settings())))
        .await
        .map_err(join_error)?
}

/// `%SystemRoot%\System32\notepad.exe`, so no `notepad.exe` in another folder is started.
fn notepad() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join("System32").join("notepad.exe"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("notepad.exe"))
}

/// Carries out an [`OpenAction`] (the real shell; tests use their own runner).
fn run_open(action: &OpenAction) -> Result<(), String> {
    match action {
        OpenAction::Shell(path) => {
            let p = path.clone();
            shell::on_sta_thread(move || shell::open_folder(&p)).and_then(|r| r)
        }
        OpenAction::Notepad(path) => std::process::Command::new(notepad())
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Notepad could not be started ({e})")),
    }
}

/// Finds the licence file in `dir` and opens it with `run`; `not_found` when there is none.
pub(crate) fn open_notices_in(
    dir: Option<&Path>,
    run: impl FnOnce(&OpenAction) -> Result<(), String>,
) -> Result<(), IpcErrorDto> {
    let Some(action) = dir.and_then(find_notices) else {
        return Err(err(
            code::NOT_FOUND,
            "The licence file is not next to the program (a development build).",
        ));
    };
    run(&action).map_err(|m| err(code::IO, m))
}

/// Opens `THIRD_PARTY_LICENSES.txt` (or `THIRD_PARTY_NOTICES`) from the program's folder.
#[tauri::command]
pub async fn open_notices() -> Result<(), IpcErrorDto> {
    tokio::task::spawn_blocking(|| open_notices_in(program_dir().as_deref(), run_open))
        .await
        .map_err(join_error)?
}
