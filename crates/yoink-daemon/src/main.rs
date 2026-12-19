// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! `yoinkd`, the Yoink recorder daemon: pipeline wiring, hotkey, saver, stats, the IPC server,
//! the tray icon and save toast, and self-tests (game detection comes in a later task).
//!
//! Module map:
//! - [`args`]: command-line parsing;
//! - [`console`]: console attachment for this `windows`-subsystem binary, Ctrl+C;
//! - [`logger`]: size-capped file logger and panic hook;
//! - [`config`]: settings to capture/encoder/routing/ring configurations;
//! - [`frameclock`]: constant-frame-rate slot arithmetic;
//! - [`video`]: the video thread;
//! - [`audio_sink`]: the `PcmSink` with the three AAC encoders;
//! - [`pipeline`]: one pipeline run (clock, GPU, ring, video thread, audio engine);
//! - [`supervisor`]: restart back-off and health guards;
//! - [`saver`]: the save path (wait, snapshot, write, rename) and clip naming;
//! - [`stats`]: the stats publisher (cheap 1 Hz part, watched samplers, meters), shared status
//!   and console readout;
//! - [`daemon`]: start-up, main window, message loop, shutdown;
//! - [`app`]: the main thread's state and periodic work; [`handlers`]: IPC method calls;
//! - [`ipc`]: the named-pipe server thread, routing, subscriptions, per-client queues;
//! - [`status_view`]: `RecorderStatus` assembly and change detection;
//! - [`changes`]: which appliers a settings change needs;
//! - [`hotkey`]: the hotkey (registered or hooked) and its suspension;
//! - [`shell_ui`]: the tray icon and menu, the main-thread state cell; [`tray_view`]: what the
//!   tray shows (pure); [`feedback`]: toast, save sound and beep; [`launch`]: starting
//!   `yoink.exe` and opening the clips folder;
//! - [`listing`]: devices, sessions, displays, encoders;
//! - [`autostart`]: the `Run` registry value;
//! - [`selftest`]: `selftest clip`;
//! - [`selftest_sync`]: `selftest sync`, with [`sync_helper`] (the flash/click helper process),
//!   [`sync_proto`] (what the two share), [`sync_decode`] (FFmpeg into memory),
//!   [`sync_analysis`] (onsets, errors, verdict) and [`ffmpeg_find`];
//! - [`bench`]: `bench`, with the animated window of [`helper_window`];
//! - [`quit`]: `quit`, which asks the running recorder to shut down (for the installer);
//! - [`helper_proc`]: the parent side of a helper process;
//! - [`error`], [`wintime`]: small helpers.
//!
//! The self-tests, the bench, `quit` and the helpers are separate entry points: nothing of them runs
//! during normal daemon operation.

#![windows_subsystem = "windows"]

mod app;
mod args;
mod audio_retry;
mod audio_sink;
mod autostart;
mod away;
mod away_watch;
mod bench;
mod changes;
mod config;
mod console;
mod daemon;
mod display_change;
mod error;
mod feedback;
mod ffmpeg_find;
mod frameclock;
mod fullscreen_guard;
mod game_state;
mod game_watch;
mod handlers;
mod helper_proc;
mod helper_window;
mod hotkey;
mod ipc;
mod launch;
mod listing;
mod logger;
mod pipeline;
mod quit;
mod saver;
mod selftest;
mod selftest_sync;
mod shell_ui;
mod stats;
mod status_view;
mod supervisor;
mod sync_analysis;
mod sync_decode;
mod sync_helper;
mod sync_proto;
mod tray_view;
mod video;
mod wintime;

use std::process::ExitCode;
use std::time::Duration;

use args::Command;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args::parse(&argv);
    let code = match cmd {
        // `quit` is run by the installer and by scripts: one line, no usage text.
        Err(e) if argv.first().map(String::as_str) == Some("quit") => {
            console::setup();
            eprintln!("yoinkd quit: {e}");
            2
        }
        Err(e) => {
            console::setup();
            eprintln!("yoinkd: {e}\n{}", args::USAGE);
            2
        }
        Ok(Command::Help) => {
            console::setup();
            println!("{}", args::USAGE);
            0
        }
        Ok(Command::Run {
            console: con,
            exit_after_s,
        }) => {
            if con {
                console::setup();
            }
            daemon::run(daemon::RunOptions {
                console: con,
                exit_after: exit_after_s.map(Duration::from_secs_f64),
            })
        }
        Ok(Command::SelftestClip { keep }) => {
            console::setup();
            selftest::run(keep)
        }
        Ok(Command::SelftestSync { keep, events }) => {
            console::setup();
            selftest_sync::run(keep, events)
        }
        Ok(Command::Bench(b)) => {
            console::setup();
            bench::run(&b)
        }
        // No console unless it has something to say (it attaches only to print an error).
        Ok(Command::Quit { wait_s }) => quit::run(wait_s),
        // Helpers: started by the two commands above with piped standard handles; they never
        // attach to a console.
        Ok(Command::SyncHelper { events }) => sync_helper::run(events),
        Ok(Command::AnimateHelper) => helper_window::run_animate(),
    };
    // The process exit code, which a parent sees whatever the subsystem (NSIS `nsExec`,
    // PowerShell `Start-Process -Wait -PassThru`).
    ExitCode::from(code as u8)
}
