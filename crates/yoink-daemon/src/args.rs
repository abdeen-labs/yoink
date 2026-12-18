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
    /// `selftest sync` (task T1.9).
    SelftestSync,
    /// `bench [--seconds N]` (task T1.9).
    Bench {
        /// Run length in seconds.
        seconds: u32,
    },
    /// `--help` / `-h`.
    Help,
}

/// Short usage text, printed for `--help` and for unknown arguments.
pub const USAGE: &str = "\
usage: yoinkd                      run the recorder daemon
       yoinkd --console            same, with log and overhead readout on the console
       yoinkd selftest clip [--keep]
                                   record and save a 5 s clip, validate it, delete it
       yoinkd selftest sync        (not implemented yet)
       yoinkd bench [--seconds N]  (not implemented yet)";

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
                Some("sync") => match it.next() {
                    None => Ok(Command::SelftestSync),
                    Some(other) => Err(format!("unknown argument {other:?}")),
                },
                Some(other) => Err(format!("unknown self-test {other:?}")),
                None => Err("selftest needs a name (clip or sync)".into()),
            }
        }
        Some("bench") => {
            it.next();
            let mut seconds = 20;
            while let Some(a) = it.next() {
                match a {
                    "--seconds" => {
                        let v = it.next().ok_or("--seconds needs a value")?;
                        seconds = v
                            .parse::<u32>()
                            .ok()
                            .filter(|&s| s > 0)
                            .ok_or_else(|| format!("--seconds: invalid value {v:?}"))?;
                    }
                    other => return Err(format!("unknown argument {other:?}")),
                }
            }
            Ok(Command::Bench { seconds })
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
        assert_eq!(p(&["selftest", "sync"]), Ok(Command::SelftestSync));
        assert_eq!(p(&["bench"]), Ok(Command::Bench { seconds: 20 }));
        assert_eq!(
            p(&["bench", "--seconds", "7"]),
            Ok(Command::Bench { seconds: 7 })
        );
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
            &["bench", "--seconds"],
            &["bench", "--seconds", "0"],
            &["bench", "x"],
            &["--console", "clip"],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }
}
