// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The parent side of a helper process (`yoinkd` started again with a hidden command): its
//! stdout arrives line by line on a channel, a line can be sent to its stdin, and dropping it
//! closes stdin (the helper's signal to end), waits for it and, only if it is still running after
//! that, kills that one process.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// How long a helper gets to exit after its stdin closed.
const EXIT_WAIT: Duration = Duration::from_secs(3);

/// A running helper.
pub struct HelperProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl HelperProcess {
    /// Starts this executable with `args`.
    pub fn spawn(args: &[&str]) -> Result<HelperProcess, String> {
        let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let mut child = Command::new(exe)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("could not start the helper: {e}"))?;
        let stdin = child.stdin.take();
        let out = child.stdout.take().ok_or("helper has no stdout")?;
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new()
            .name("helper-stdout".into())
            .spawn(move || {
                for l in BufReader::new(out).lines().map_while(Result::ok) {
                    if tx.send(l).is_err() {
                        break;
                    }
                }
            });
        Ok(HelperProcess {
            child,
            stdin,
            lines: rx,
        })
    }

    /// The helper's process id.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The next stdout line within `timeout`; `Err` on timeout or when the helper's stdout ended.
    pub fn next_line(&self, timeout: Duration) -> Result<String, String> {
        match self.lines.recv_timeout(timeout) {
            Ok(l) => Ok(l),
            Err(RecvTimeoutError::Timeout) => Err(format!(
                "the helper said nothing for {:.1} s",
                timeout.as_secs_f64()
            )),
            Err(RecvTimeoutError::Disconnected) => Err("the helper exited".into()),
        }
    }

    /// Waits for a line for which `f` returns a value, up to `timeout` in total; other lines are
    /// skipped.
    pub fn wait_for<T>(
        &self,
        timeout: Duration,
        mut f: impl FnMut(&str) -> Option<T>,
    ) -> Result<T, String> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let l = self.next_line(left.max(Duration::from_millis(1)))?;
            if let Some(v) = f(&l) {
                return Ok(v);
            }
        }
    }

    /// Sends one line to the helper's stdin.
    pub fn send(&mut self, line: &str) -> Result<(), String> {
        let s = self.stdin.as_mut().ok_or("helper stdin closed")?;
        writeln!(s, "{line}")
            .and_then(|()| s.flush())
            .map_err(|e| format!("helper stdin: {e}"))
    }

    /// Closes stdin and waits for the helper to exit; kills it (by its handle, this one process
    /// only) if it does not within 3 s. Returns its exit code if it exited by itself.
    pub fn finish(mut self) -> Option<i32> {
        self.end()
    }

    fn end(&mut self) -> Option<i32> {
        drop(self.stdin.take());
        let deadline = Instant::now() + EXIT_WAIT;
        loop {
            match self.child.try_wait() {
                Ok(Some(s)) => return s.code(),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => break,
            }
        }
        log::warn!("helper {} did not exit; terminating it", self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
        None
    }
}

impl Drop for HelperProcess {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            self.end();
        }
    }
}
