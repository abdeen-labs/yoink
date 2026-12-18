// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! `yoinkd`, the Yoink recorder daemon: pipeline wiring, hotkey, saver, stats and self-tests
//! (tray, toast, IPC server and game detection come in later tasks).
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
//! - [`stats`]: the 1 Hz stats publisher, shared status and console readout;
//! - [`daemon`]: start-up, main window, message loop, hotkey, shutdown;
//! - [`selftest`]: `selftest clip`;
//! - [`selftest_sync`]: `selftest sync`, with [`sync_helper`] (the flash/click helper process),
//!   [`sync_proto`] (what the two share), [`sync_decode`] (FFmpeg into memory),
//!   [`sync_analysis`] (onsets, errors, verdict) and [`ffmpeg_find`];
//! - [`bench`]: `bench`, with the animated window of [`helper_window`];
//! - [`helper_proc`]: the parent side of a helper process;
//! - [`error`], [`wintime`]: small helpers.
//!
//! The self-tests, the bench and their helpers are separate entry points: nothing of them runs
//! during normal daemon operation.

#![windows_subsystem = "windows"]

mod args;
mod audio_sink;
mod bench;
mod config;
mod console;
mod daemon;
mod error;
mod ffmpeg_find;
mod frameclock;
mod helper_proc;
mod helper_window;
mod logger;
mod pipeline;
mod saver;
mod selftest;
mod selftest_sync;
mod stats;
mod supervisor;
mod sync_analysis;
mod sync_decode;
mod sync_helper;
mod sync_proto;
mod video;
mod wintime;

use std::process::ExitCode;
use std::time::Duration;

use args::Command;

fn main() -> ExitCode {
    let cmd = args::parse(std::env::args().skip(1));
    let code = match cmd {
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
        // Helpers: started by the two commands above with piped standard handles; they never
        // attach to a console.
        Ok(Command::SyncHelper { events }) => sync_helper::run(events),
        Ok(Command::AnimateHelper) => helper_window::run_animate(),
    };
    ExitCode::from(code as u8)
}
