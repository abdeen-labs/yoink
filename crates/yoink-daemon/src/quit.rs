// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! `yoinkd quit [--wait N]` (architecture 11.1, D-46): asks the running recorder of this profile
//! to shut down and waits until it has gone. For the installer and for scripts.
//!
//! - No recorder: the single-instance mutex `Local\Yoink-<profile>-daemon` does not exist.
//!   `quit` then exits with 0 at once; it creates no pipe, no mutex, no folder and no log.
//! - Otherwise it connects to the recorder's pipe (retrying while the recorder starts or every
//!   pipe instance is busy), sends `hello` and `daemon.shutdown`, and polls the mutex every
//!   50 ms. The mutex is only opened for the moment of the check and closed again, so `quit`
//!   never keeps it alive. Once it is free, `quit` also waits for the recorder's process (its
//!   id comes from the `hello` answer) to end, because the recorder closes the mutex just
//!   before it exits and an installer must not copy files while the process still holds them.
//! - Exit code 0: no recorder was running, or it has gone; 1: still running after `N` seconds;
//!   2: bad arguments (handled in `main`).
//!
//! It takes no mutex itself, reads and writes no settings, does not touch the autostart entry,
//! starts nothing and shows nothing. It prints nothing on success and one line on stderr when the
//! recorder is still running at the end.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::json;
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    OpenMutexW, OpenProcess, PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};
use windows::core::HSTRING;
use yoink_proto::ipc::{HelloResult, PROTOCOL_VERSION, ServerMessage, method};
use yoink_proto::paths::{Paths, daemon_mutex_name, pipe_name};

/// How often the mutex is checked while waiting.
const POLL: Duration = Duration::from_millis(50);
/// Request id of `hello`.
const HELLO_ID: u64 = 1;
/// Request id of `daemon.shutdown`.
const SHUTDOWN_ID: u64 = 2;

/// Runs `quit`; returns the process exit code (0 or 1; 2 only for an invalid profile name).
pub fn run(wait_s: u32) -> i32 {
    let paths = match Paths::from_process_env() {
        Ok(p) => p,
        Err(e) => {
            crate::console::setup();
            eprintln!("yoinkd quit: {e}");
            return 2;
        }
    };
    let mutex = daemon_mutex_name(&paths.profile);
    if !mutex_exists(&mutex) {
        return 0;
    }
    let deadline = Instant::now() + Duration::from_secs(u64::from(wait_s));
    let pipe = pipe_name(&paths.profile, yoink_win::util::current_session_id());
    let pid = ask_to_quit(&pipe, &mutex, deadline);

    let mut process: Option<OwnedHandle> = None;
    let mut pid_known = false;
    loop {
        if !pid_known && let Some(Ok(p)) = pid.as_ref().map(Receiver::try_recv) {
            pid_known = true;
            process = open_process(p);
        }
        if !mutex_exists(&mutex) {
            // The recorder closes the mutex just before its process ends: wait for that too.
            // The answer to `hello` came long before the shutdown, so it is read by now or in a
            // moment.
            if !pid_known
                && let Some(Ok(p)) = pid
                    .as_ref()
                    .map(|rx| rx.recv_timeout(Duration::from_millis(500)))
            {
                process = open_process(p);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if process.as_ref().is_none_or(|h| h.wait(left)) {
                return 0;
            }
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(POLL.min(deadline.saturating_duration_since(Instant::now())));
    }
    crate::console::setup();
    eprintln!(
        "yoinkd quit: the recorder of profile {} is still running after {wait_s} s",
        paths.profile
    );
    1
}

/// Whether the named mutex exists. The handle is closed at once, so the check never keeps the
/// mutex alive. A mutex that exists but cannot be opened (access denied) counts as existing.
fn mutex_exists(name: &str) -> bool {
    let name = HSTRING::from(name);
    // SAFETY: plain call with a valid name; the handle is closed right below.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) } {
        Ok(h) => {
            // SAFETY: `h` was just opened by this function and is closed once.
            let _ = unsafe { CloseHandle(h) };
            true
        }
        Err(e) => e.code() != ERROR_FILE_NOT_FOUND.to_hresult(),
    }
}

/// A process handle opened with `SYNCHRONIZE`, closed on drop.
struct OwnedHandle(HANDLE);

impl OwnedHandle {
    /// Waits up to `d` for the process to end; true when it has.
    fn wait(&self, d: Duration) -> bool {
        let ms = u32::try_from(d.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: `self.0` is a live process handle with SYNCHRONIZE access.
        unsafe { WaitForSingleObject(self.0, ms) == WAIT_OBJECT_0 }
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Opens the recorder's process for waiting; `None` when it has already gone (or `pid` is 0).
fn open_process(pid: u32) -> Option<OwnedHandle> {
    if pid == 0 {
        return None;
    }
    // SAFETY: plain call; the handle is owned by the returned value.
    unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
        .ok()
        .map(OwnedHandle)
}

/// The two request lines `quit` sends: `hello`, then `daemon.shutdown`.
pub fn requests() -> Vec<u8> {
    let mut out = Vec::new();
    for (id, method, params) in [
        (
            HELLO_ID,
            method::HELLO,
            json!({"client": format!("yoinkd-quit {}", env!("CARGO_PKG_VERSION")), "protocol": PROTOCOL_VERSION}),
        ),
        (SHUTDOWN_ID, method::DAEMON_SHUTDOWN, json!({})),
    ] {
        let line = json!({"id": id, "method": method, "params": params});
        out.extend_from_slice(line.to_string().as_bytes());
        out.push(b'\n');
    }
    out
}

/// The recorder's process id from a line of the server, when the line is the successful answer
/// to `hello`.
pub fn hello_pid(line: &[u8]) -> Option<u32> {
    match ServerMessage::parse(line).ok()? {
        ServerMessage::Response(r) if r.id == HELLO_ID => {
            let h: HelloResult = serde_json::from_value(r.result.ok()?).ok()?;
            Some(h.pid)
        }
        _ => None,
    }
}

/// Connects to the pipe (retrying until the deadline, or until the mutex is gone, at least
/// once) and sends the two requests. A reader thread then reports the recorder's process id
/// from the `hello` answer and reads on until the recorder closes the connection; it is never
/// joined (the process ends when `quit` has its answer). `None` when no connection was made.
fn ask_to_quit(pipe: &str, mutex: &str, deadline: Instant) -> Option<Receiver<u32>> {
    let mut f = loop {
        match OpenOptions::new().read(true).write(true).open(pipe) {
            Ok(f) => break f,
            // Not created yet (the recorder is starting) or every instance busy: try again.
            Err(_) if Instant::now() < deadline && mutex_exists(mutex) => {
                std::thread::sleep(POLL);
            }
            Err(_) => return None,
        }
    };
    if f.write_all(&requests()).is_err() {
        return None;
    }
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("yoink-quit".into())
        .spawn(move || {
            let mut sent = false;
            for line in BufReader::new(f).split(b'\n').map_while(Result::ok) {
                if !sent && let Some(pid) = hello_pid(&line) {
                    let _ = tx.send(pid);
                    sent = true;
                }
            }
        })
        .ok()?;
    Some(rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_proto::ipc::Request;

    #[test]
    fn the_requests_are_hello_then_shutdown() {
        let bytes = requests();
        let lines: Vec<&[u8]> = bytes
            .split(|&b| b == b'\n')
            .filter(|l| !l.is_empty())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(*bytes.last().unwrap(), b'\n');
        let hello = Request::parse(lines[0]).unwrap();
        assert_eq!(hello.method, method::HELLO);
        assert_eq!(hello.id, HELLO_ID);
        assert_eq!(hello.params["protocol"], PROTOCOL_VERSION);
        assert!(
            hello.params["client"]
                .as_str()
                .unwrap()
                .starts_with("yoinkd-quit ")
        );
        let shutdown = Request::parse(lines[1]).unwrap();
        assert_eq!(shutdown.method, method::DAEMON_SHUTDOWN);
        assert_eq!(shutdown.id, SHUTDOWN_ID);
    }

    #[test]
    fn the_pid_comes_from_the_hello_answer_only() {
        let ok = br#"{"id":1,"ok":true,"result":{"daemon_version":"0.1.0","protocol":1,"pid":4242,"profile":"t41b"}}"#;
        assert_eq!(hello_pid(ok), Some(4242));
        // The shutdown answer, an event, an error and garbage carry no pid.
        assert_eq!(hello_pid(br#"{"id":2,"ok":true,"result":{}}"#), None);
        assert_eq!(hello_pid(br#"{"event":"status","data":{}}"#), None);
        assert_eq!(
            hello_pid(br#"{"id":1,"ok":false,"error":{"code":"bad_request","message":"x"}}"#),
            None
        );
        assert_eq!(hello_pid(b"not json"), None);
    }

    #[test]
    fn a_missing_mutex_does_not_exist() {
        let name = format!(r"Local\Yoink-quit-test-{}-none", std::process::id());
        assert!(!mutex_exists(&name));
    }

    #[test]
    fn an_existing_mutex_exists_and_the_check_keeps_it_alive_no_longer() {
        use windows::Win32::System::Threading::CreateMutexW;
        let name = format!(r"Local\Yoink-quit-test-{}-some", std::process::id());
        let h = HSTRING::from(name.as_str());
        // SAFETY: plain call with a valid name; closed below.
        let m = unsafe { CreateMutexW(None, false, &h) }.unwrap();
        assert!(mutex_exists(&name));
        assert!(mutex_exists(&name));
        // SAFETY: `m` was created above and is closed once.
        unsafe { CloseHandle(m) }.unwrap();
        // The checks closed their handles, so the mutex is gone with the last one.
        assert!(!mutex_exists(&name));
    }
}
