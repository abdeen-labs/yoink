// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! `yoink.exe`: the Yoink window (clip library, editor, settings). Started on demand; talks to
//! the daemon over its named pipe and exits when the window closes.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chrome;
mod commands;
mod daemon;
mod editor;
mod export;
mod launch;
mod library;
mod logger;
mod settings;
mod test_port;
mod update;
mod window_state;

use std::sync::{Arc, OnceLock};

use tauri::utils::config::Color;
use tauri::{Emitter, Manager, Theme, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use yoink_proto::Paths;

use crate::commands::AppInfo;
use crate::daemon::{ClientConfig, ClientEvent, DaemonClient};
use crate::launch::{LAUNCH_EVENT, LaunchArgs};
use crate::window_state::{MIN_SIZE, WindowState};

/// Label of the one window.
const MAIN_WINDOW: &str = "main";
/// `--bg-0` (`#14121F`), painted before the page loads so the window never flashes white.
const WINDOW_BACKGROUND: Color = Color(0x14, 0x12, 0x1F, 0xFF);

fn main() {
    let paths = match Paths::from_process_env() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("yoink: {e}");
            std::process::exit(2);
        }
    };
    logger::init(&paths.logs_dir());
    log::info!(
        "yoink {} starting (profile {}, {} build)",
        env!("CARGO_PKG_VERSION"),
        paths.profile,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );

    match run(paths) {
        Ok(code) => {
            log::info!("yoink exiting (code {code})");
            log::logger().flush();
            std::process::exit(code);
        }
        Err(e) => {
            log::error!("fatal: {e:#}");
            log::logger().flush();
            std::process::exit(1);
        }
    }
}

/// Builds and runs the app; returns the exit code once the window has closed.
fn run(paths: Paths) -> anyhow::Result<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().ok();
    let launch_args = LaunchArgs::parse(&args, cwd.as_deref());

    let mut context = tauri::generate_context!();
    // The single-instance lock is keyed by the identifier; give every non-default profile its
    // own so a development UI and an installed one do not capture each other's launches.
    if paths.profile != yoink_proto::DEFAULT_PROFILE_RELEASE {
        let id = format!("{}.{}", context.config().identifier, paths.profile);
        context.config_mut().identifier = id;
    }
    // Test hook (non-default profiles only): the update check asks a local server (D-57). It
    // rewrites the updater's configuration, so it comes before the plugin reads it.
    let update_hook = update::test_hook::from_env(&paths.profile, context.config_mut());

    let app_info = AppInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        profile: paths.profile.clone(),
        debug: cfg!(debug_assertions),
    };

    // The exporter is made in setup, which runs once the event loop starts; the exit below
    // waits for its job.
    let exporter_cell: Arc<OnceLock<Arc<export::Exporter>>> = Arc::new(OnceLock::new());
    let setup_cell = Arc::clone(&exporter_cell);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            let args: Vec<String> = argv.into_iter().skip(1).collect();
            let launch = LaunchArgs::parse(&args, Some(std::path::Path::new(&cwd)));
            log::info!("second launch forwarded: {launch:?}");
            if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
            if let Err(e) = app.emit(LAUNCH_EVENT, launch) {
                log::warn!("could not emit {LAUNCH_EVENT}: {e}");
            }
        }))
        // In-app updates (update/). The plugin's own commands are not granted to the page.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(app_info)
        .manage(launch_args)
        .invoke_handler(tauri::generate_handler![
            // Daemon connection, app info, launch arguments (commands.rs).
            commands::daemon_request,
            commands::daemon_subscribe,
            commands::daemon_connection,
            commands::daemon_start,
            commands::app_info,
            commands::launch_args,
            // The clip library (library/commands.rs).
            library::commands::library_list,
            library::commands::library_thumbnail,
            library::commands::library_filmstrip,
            library::commands::clip_rename,
            library::commands::clip_delete,
            library::commands::clip_reveal,
            library::commands::clip_reveal_many,
            library::commands::clip_copy_to_clipboard,
            library::commands::library_open_folder,
            library::commands::ffmpeg_status,
            // The clip editor (editor/commands.rs).
            editor::commands::clip_open,
            editor::commands::clip_audio,
            editor::commands::clip_peaks,
            editor::commands::edit_save,
            editor::commands::clip_trim_plan,
            editor::commands::clip_trim_save,
            editor::commands::ui_log,
            // Export from the editor (export/commands.rs).
            export::commands::export_defaults,
            export::commands::export_plans,
            export::commands::export_pick_folder,
            export::commands::export_start,
            export::commands::export_start_batch,
            export::commands::export_cancel,
            // The settings page (settings/commands.rs).
            settings::commands::settings_estimate,
            settings::commands::hotkey_check,
            settings::commands::pick_folder,
            settings::commands::pick_file,
            settings::commands::ffmpeg_recheck,
            settings::commands::settings_info,
            settings::commands::open_logs_folder,
            settings::commands::export_open_folder,
            settings::commands::open_notices,
            // Updates (update/commands.rs).
            update::commands::update_status,
            update::commands::update_check,
            update::commands::update_install,
            update::commands::update_open_download_page,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            // The library: its state and the asset protocol scope.
            library::setup(app, paths.clone());
            // The editor (shares the library's FFmpeg detection and permits).
            editor::setup(app);
            // Export (shares the library's FFmpeg detection, not its permits).
            let _ = setup_cell.set(export::setup(app));
            // Updates: the daily check, and the state the page shows (after the library, whose
            // settings say whether the check is on, and export, which an install must not cut).
            update::setup(app, &paths, update_hook);

            // Daemon connection.
            let session = yoink_win::util::current_session_id();
            let pipe = yoink_proto::pipe_name(&paths.profile, session);
            log::info!("daemon pipe {pipe}");
            let sink_handle = handle.clone();
            let sink = Arc::new(move |ev: ClientEvent| {
                let res = match ev {
                    ClientEvent::Connection(info) => {
                        sink_handle.emit(daemon::CONNECTION_EVENT, info)
                    }
                    ClientEvent::Daemon { event, data } => {
                        sink_handle.emit(&daemon::tauri_event_name(&event), data)
                    }
                };
                if let Err(e) = res {
                    log::warn!("could not emit a daemon event: {e}");
                }
            });
            let client = DaemonClient::new(ClientConfig::new(pipe), sink);
            app.manage(client.clone());
            tauri::async_runtime::spawn(
                client.run(Some(Box::new(daemon::start_daemon) as daemon::StartHook)),
            );

            // The window.
            let state = WindowState::load(&paths.local_dir);
            let monitors = app.available_monitors().unwrap_or_default();
            let geometry = state.initial(&monitors);
            let mut builder = WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::default());
            // Test hook (non-default profiles only): the WebView2 debugging port.
            if let Some(args) = test_port::from_env(&paths.profile) {
                builder = builder.additional_browser_args(&args);
            }
            // Frameless (D-49): the page's top bar is the title bar. The shadow keeps Windows'
            // own shadow, rounded corners and resizing edges; the title stays for the taskbar
            // and Alt+Tab.
            let window = builder
                .title("Yoink")
                .decorations(false)
                .shadow(true)
                .inner_size(geometry.width, geometry.height)
                .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
                .theme(Some(Theme::Dark))
                .background_color(WINDOW_BACKGROUND)
                // The browser's own shortcuts (reload, print, find) do nothing in the window.
                .browser_accelerator_keys(cfg!(debug_assertions))
                .data_directory(paths.local_dir.join("webview"))
                .visible(false)
                .build()?;
            chrome::set_border_color(&window);
            window_state::apply_position(&window, &geometry);
            if geometry.maximized {
                let _ = window.maximize();
            }
            window.show()?;
            let _ = window.set_focus();
            state.track(&window);
            log::info!(
                "window created ({} x {}{})",
                geometry.width,
                geometry.height,
                if geometry.maximized {
                    ", maximized"
                } else {
                    ""
                }
            );

            let state = Arc::new(state);
            // An update saves the window's place before the installer ends the process.
            app.manage(Arc::clone(&state));
            let tracked = window.clone();
            let exporter = Arc::clone(app.state::<Arc<export::Exporter>>().inner());
            window.on_window_event(move |event| match event {
                WindowEvent::Moved(_) | WindowEvent::Resized(_) => state.track(&tracked),
                WindowEvent::CloseRequested { .. } => {
                    state.save(&tracked);
                    // A running export stops now; its cleanup is awaited before the exit.
                    exporter.cancel_all();
                    log::info!("window closing");
                }
                _ => {}
            });
            Ok(())
        })
        .build(context)?;

    let code = app.run_return(|_, _| {});
    // Closing during an export: the job removes its partial file before the process exits
    // (architecture 14.2).
    if let Some(exporter) = exporter_cell.get() {
        exporter.shutdown(export::SHUTDOWN_WAIT);
    }
    Ok(code)
}
