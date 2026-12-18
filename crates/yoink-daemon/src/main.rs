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
//! - [`error`], [`wintime`]: small helpers.

#![windows_subsystem = "windows"]

mod args;
mod audio_sink;
mod config;
mod console;
mod daemon;
mod error;
mod frameclock;
mod logger;
mod pipeline;
mod saver;
mod selftest;
mod stats;
mod supervisor;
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
        Ok(Command::SelftestSync) | Ok(Command::Bench { .. }) => {
            console::setup();
            eprintln!("yoinkd: not implemented yet");
            2
        }
    };
    ExitCode::from(code as u8)
}
