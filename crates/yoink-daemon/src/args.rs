// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Command-line parsing (pure; no I/O).

/// What the process was asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Run the daemon.
    Run {
        /// `--console`: attach to the parent console, log to stderr, print the readout.
        console: bool,
        /// Hidden `--exit-after <seconds>`: shut down cleanly after this long.
        exit_after_s: Option<f64>,
    },
    /// `selftest clip [--keep]`.
    SelftestClip {
        /// Keep the clip and print its path.
        keep: bool,
    },
    /// `selftest sync [--keep] [--events N]`.
    SelftestSync {
        /// Keep the clip (for container inspection) and print its path.
        keep: bool,
        /// Number of flash/click events.
        events: u32,
    },
    /// `bench [--seconds N] [--animate] [--fps F] [--height H] [--bitrate-kbps K]`.
    Bench(BenchArgs),
    /// Hidden: the flash/click helper process of `selftest sync`.
    SyncHelper {
        /// Number of events to produce.
        events: u32,
    },
    /// Hidden: the animated window of `bench --animate`.
    AnimateHelper,
    /// `quit [--wait N]`: ask the running recorder of this profile to shut down.
    Quit {
        /// Seconds to wait until it has gone.
        wait_s: u32,
    },
    /// `--help` / `-h`.
    Help,
}

/// Options of `bench`.
#[derive(Clone, Debug, PartialEq)]
pub struct BenchArgs {
    /// Measured seconds (after the warm-up).
    pub seconds: u32,
    /// Show an animated window so every captured frame is fresh.
    pub animate: bool,
    /// Frame-rate override.
    pub fps: Option<u32>,
    /// Output-height override: `Some(None)` = native, `Some(Some(h))` = at most `h` lines.
    pub height: Option<Option<u32>>,
    /// Video bitrate override, kbps.
    pub bitrate_kbps: Option<u32>,
}

impl Default for BenchArgs {
    fn default() -> Self {
        Self {
            seconds: BENCH_DEFAULT_SECONDS,
            animate: false,
            fps: None,
            height: None,
            bitrate_kbps: None,
        }
    }
}

/// Default `bench --seconds`.
pub const BENCH_DEFAULT_SECONDS: u32 = 20;
/// Smallest accepted `bench --seconds`.
pub const BENCH_MIN_SECONDS: u32 = 5;
/// Default `selftest sync --events`.
pub const SYNC_DEFAULT_EVENTS: u32 = 8;
/// Accepted `selftest sync --events` range.
pub const SYNC_EVENTS_RANGE: (u32, u32) = (3, 30);
/// Default `quit --wait`, seconds.
pub const QUIT_DEFAULT_WAIT_S: u32 = 10;
/// Largest accepted `quit --wait`, seconds.
pub const QUIT_MAX_WAIT_S: u32 = 600;
/// Hidden command of the sync helper process.
pub const SYNC_HELPER_CMD: &str = "selftest-sync-helper";
/// Hidden command of the bench animation helper process.
pub const ANIMATE_HELPER_CMD: &str = "bench-animate-helper";

/// Short usage text, printed for `--help` and for unknown arguments.
pub const USAGE: &str = "\
usage: yoinkd                      run the recorder daemon
       yoinkd --console            same, with log and overhead readout on the console
       yoinkd selftest clip [--keep]
                                   record and save a 5 s clip, validate it, delete it
       yoinkd selftest sync [--keep] [--events N]
                                   measure audio/video sync in a saved clip (needs FFmpeg)
       yoinkd bench [--seconds N] [--animate] [--fps F] [--height 720|1080|1440|2160|native]
                    [--bitrate-kbps K]
                                   run the pipeline and print its overhead
       yoinkd quit [--wait N]      ask the running recorder to shut down and wait up to N s
                                   (default 10) until it has gone; exit code 0 = gone or
                                   none was running, 1 = still running, 2 = bad arguments";

/// Parses a number in `lo..=hi` for option `name`.
fn number(name: &str, v: Option<&str>, lo: u32, hi: u32) -> Result<u32, String> {
    let v = v.ok_or_else(|| format!("{name} needs a value"))?;
    v.parse::<u32>()
        .ok()
        .filter(|n| (lo..=hi).contains(n))
        .ok_or_else(|| format!("{name}: invalid value {v:?} (allowed {lo}..{hi})"))
}

/// Parses `bench` options.
fn parse_bench<'a>(mut it: impl Iterator<Item = &'a str>) -> Result<BenchArgs, String> {
    let mut b = BenchArgs::default();
    while let Some(a) = it.next() {
        match a {
            "--seconds" => b.seconds = number(a, it.next(), BENCH_MIN_SECONDS, 3600)?,
            "--animate" => b.animate = true,
            "--fps" => b.fps = Some(number(a, it.next(), 10, 240)?),
            "--bitrate-kbps" => b.bitrate_kbps = Some(number(a, it.next(), 2000, 150_000)?),
            "--height" => {
                let v = it.next().ok_or("--height needs a value")?;
                b.height = Some(match v {
                    "native" => None,
                    "720" | "1080" | "1440" | "2160" => Some(v.parse().expect("digits")),
                    _ => {
                        return Err(format!(
                            "--height: invalid value {v:?} (720, 1080, 1440, 2160 or native)"
                        ));
                    }
                });
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(b)
}

/// Parses the arguments after the program name.
pub fn parse<I, S>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
    let mut it = args.iter().map(String::as_str).peekable();
    match it.peek().copied() {
        Some("selftest") => {
            it.next();
            match it.next() {
                Some("clip") => {
                    let mut keep = false;
                    for a in it {
                        match a {
                            "--keep" => keep = true,
                            other => return Err(format!("unknown argument {other:?}")),
                        }
                    }
                    Ok(Command::SelftestClip { keep })
                }
                Some("sync") => {
                    let (mut keep, mut events) = (false, SYNC_DEFAULT_EVENTS);
                    while let Some(a) = it.next() {
                        match a {
                            "--keep" => keep = true,
                            "--events" => {
                                events =
                                    number(a, it.next(), SYNC_EVENTS_RANGE.0, SYNC_EVENTS_RANGE.1)?
                            }
                            other => return Err(format!("unknown argument {other:?}")),
                        }
                    }
                    Ok(Command::SelftestSync { keep, events })
                }
                Some(other) => Err(format!("unknown self-test {other:?}")),
                None => Err("selftest needs a name (clip or sync)".into()),
            }
        }
        Some("bench") => {
            it.next();
            Ok(Command::Bench(parse_bench(it)?))
        }
        Some("quit") => {
            it.next();
            let mut wait_s = QUIT_DEFAULT_WAIT_S;
            while let Some(a) = it.next() {
                match a {
                    "--wait" => wait_s = number(a, it.next(), 0, QUIT_MAX_WAIT_S)?,
                    other => return Err(format!("unknown argument {other:?}")),
                }
            }
            Ok(Command::Quit { wait_s })
        }
        Some(SYNC_HELPER_CMD) => {
            it.next();
            let mut events = SYNC_DEFAULT_EVENTS;
            while let Some(a) = it.next() {
                match a {
                    "--events" => {
                        events = number(a, it.next(), SYNC_EVENTS_RANGE.0, SYNC_EVENTS_RANGE.1)?
                    }
                    other => return Err(format!("unknown argument {other:?}")),
                }
            }
            Ok(Command::SyncHelper { events })
        }
        Some(ANIMATE_HELPER_CMD) => {
            it.next();
            match it.next() {
                None => Ok(Command::AnimateHelper),
                Some(other) => Err(format!("unknown argument {other:?}")),
            }
        }
        _ => {
            let mut console = false;
            let mut exit_after_s = None;
            while let Some(a) = it.next() {
                match a {
                    "--console" => console = true,
                    "--exit-after" => {
                        let v = it.next().ok_or("--exit-after needs a value")?;
                        let s = v
                            .parse::<f64>()
                            .ok()
                            .filter(|s| s.is_finite() && *s > 0.0)
                            .ok_or_else(|| format!("--exit-after: invalid value {v:?}"))?;
                        exit_after_s = Some(s);
                    }
                    "-h" | "--help" | "/?" => return Ok(Command::Help),
                    other => return Err(format!("unknown argument {other:?}")),
                }
            }
            Ok(Command::Run {
                console,
                exit_after_s,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Result<Command, String> {
        parse(a.iter().copied())
    }

    #[test]
    fn run_variants() {
        assert_eq!(
            p(&[]),
            Ok(Command::Run {
                console: false,
                exit_after_s: None
            })
        );
        assert_eq!(
            p(&["--console"]),
            Ok(Command::Run {
                console: true,
                exit_after_s: None
            })
        );
        assert_eq!(
            p(&["--console", "--exit-after", "12"]),
            Ok(Command::Run {
                console: true,
                exit_after_s: Some(12.0)
            })
        );
        assert_eq!(
            p(&["--exit-after", "0.5"]),
            Ok(Command::Run {
                console: false,
                exit_after_s: Some(0.5)
            })
        );
        assert_eq!(p(&["--help"]), Ok(Command::Help));
    }

    #[test]
    fn selftests_and_bench() {
        assert_eq!(
            p(&["selftest", "clip"]),
            Ok(Command::SelftestClip { keep: false })
        );
        assert_eq!(
            p(&["selftest", "clip", "--keep"]),
            Ok(Command::SelftestClip { keep: true })
        );
        assert_eq!(
            p(&["selftest", "sync"]),
            Ok(Command::SelftestSync {
                keep: false,
                events: 8
            })
        );
        assert_eq!(
            p(&["selftest", "sync", "--events", "5", "--keep"]),
            Ok(Command::SelftestSync {
                keep: true,
                events: 5
            })
        );
        assert_eq!(p(&["bench"]), Ok(Command::Bench(BenchArgs::default())));
        assert_eq!(
            p(&["bench", "--seconds", "7"]),
            Ok(Command::Bench(BenchArgs {
                seconds: 7,
                ..Default::default()
            }))
        );
    }

    #[test]
    fn bench_overrides() {
        assert_eq!(
            p(&[
                "bench",
                "--animate",
                "--fps",
                "120",
                "--height",
                "1440",
                "--bitrate-kbps",
                "50000",
                "--seconds",
                "5"
            ]),
            Ok(Command::Bench(BenchArgs {
                seconds: 5,
                animate: true,
                fps: Some(120),
                height: Some(Some(1440)),
                bitrate_kbps: Some(50_000),
            }))
        );
        assert_eq!(
            p(&["bench", "--height", "native"]),
            Ok(Command::Bench(BenchArgs {
                height: Some(None),
                ..Default::default()
            }))
        );
    }

    #[test]
    fn quit() {
        assert_eq!(p(&["quit"]), Ok(Command::Quit { wait_s: 10 }));
        assert_eq!(
            p(&["quit", "--wait", "15"]),
            Ok(Command::Quit { wait_s: 15 })
        );
        assert_eq!(p(&["quit", "--wait", "0"]), Ok(Command::Quit { wait_s: 0 }));
        assert_eq!(
            p(&["quit", "--wait", "600"]),
            Ok(Command::Quit { wait_s: 600 })
        );
        for bad in [
            &["quit", "--wait"][..],
            &["quit", "--wait", "x"],
            &["quit", "--wait", "-1"],
            &["quit", "--wait", "601"],
            &["quit", "--wait", "1.5"],
            &["quit", "--wait", ""],
            &["quit", "--bogus"],
            &["quit", "now"],
            &["--console", "quit"],
        ] {
            let e = p(bad).expect_err(&format!("{bad:?}"));
            assert!(!e.contains('\n'), "one line: {e:?}");
        }
        assert!(USAGE.contains("yoinkd quit [--wait N]"));
    }

    #[test]
    fn hidden_helpers() {
        assert_eq!(
            p(&[SYNC_HELPER_CMD, "--events", "4"]),
            Ok(Command::SyncHelper { events: 4 })
        );
        assert_eq!(p(&[SYNC_HELPER_CMD]), Ok(Command::SyncHelper { events: 8 }));
        assert_eq!(p(&[ANIMATE_HELPER_CMD]), Ok(Command::AnimateHelper));
        assert!(!USAGE.contains(SYNC_HELPER_CMD) && !USAGE.contains(ANIMATE_HELPER_CMD));
    }

    #[test]
    fn errors() {
        for bad in [
            &["--bogus"][..],
            &["--exit-after"],
            &["--exit-after", "x"],
            &["--exit-after", "-1"],
            &["--exit-after", "0"],
            &["selftest"],
            &["selftest", "nope"],
            &["selftest", "clip", "--bogus"],
            &["selftest", "sync", "x"],
            &["selftest", "sync", "--events"],
            &["selftest", "sync", "--events", "2"],
            &["selftest", "sync", "--events", "31"],
            &["bench", "--seconds"],
            &["bench", "--seconds", "0"],
            &["bench", "--seconds", "4"],
            &["bench", "--fps", "9"],
            &["bench", "--fps", "241"],
            &["bench", "--height", "1000"],
            &["bench", "--height"],
            &["bench", "--bitrate-kbps", "1999"],
            &["bench", "--bitrate-kbps", "x"],
            &["bench", "x"],
            &[SYNC_HELPER_CMD, "--events", "0"],
            &[ANIMATE_HELPER_CMD, "x"],
            &["--console", "clip"],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }
}
