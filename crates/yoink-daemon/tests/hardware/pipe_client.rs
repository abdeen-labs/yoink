// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! A small synchronous client of the daemon's pipe for the hardware tests (std and the windows
//! crate only), plus status helpers.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::PeekNamedPipe;
use yoink_proto::ipc::{IpcError, ServerMessage};
use yoink_proto::status::{RecorderState, RecorderStatus};

use super::PROFILE;
pub fn pipe() -> String {
    yoink_proto::paths::pipe_name(PROFILE, yoink_win::util::current_session_id())
}

pub type CallResult = Result<Value, IpcError>;

/// A synchronous client: writes block, reads only take what `PeekNamedPipe` says is there, so
/// one thread can do both.
pub struct Client {
    f: File,
    buf: Vec<u8>,
    next_id: u64,
    events: VecDeque<(String, Value)>,
    responses: Vec<(u64, CallResult)>,
    closed: bool,
}

impl Client {
    pub fn try_connect() -> std::io::Result<Client> {
        let f = OpenOptions::new().read(true).write(true).open(pipe())?;
        Ok(Client {
            f,
            buf: Vec::new(),
            next_id: 1,
            events: VecDeque::new(),
            responses: Vec::new(),
            closed: false,
        })
    }

    /// Connects (retrying while the daemon starts or all instances are busy).
    pub fn connect() -> Client {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match Client::try_connect() {
                Ok(c) => return c,
                Err(e) if Instant::now() < deadline => {
                    let _ = e;
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => panic!("cannot connect to {}: {e}", pipe()),
            }
        }
    }

    pub fn hello() -> Client {
        let mut c = Client::connect();
        let r = c
            .call("hello", json!({"client": "hw-test", "protocol": 1}))
            .expect("hello");
        assert_eq!(r["protocol"], 1);
        assert_eq!(r["profile"], PROFILE);
        c
    }

    pub fn send_raw(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.f.write_all(bytes)
    }

    pub fn send(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let mut line =
            serde_json::to_vec(&json!({"id": id, "method": method, "params": params})).unwrap();
        line.push(b'\n');
        self.send_raw(&line).expect("write request");
        id
    }

    /// Reads what is available; false once the server closed the connection.
    pub fn pump(&mut self) -> bool {
        if self.closed {
            return false;
        }
        loop {
            let mut avail = 0u32;
            let h = HANDLE(self.f.as_raw_handle());
            // SAFETY: `h` is the open pipe handle owned by `self.f`; only `avail` is written.
            if unsafe { PeekNamedPipe(h, None, 0, None, Some(&mut avail), None) }.is_err() {
                self.closed = true;
                return false;
            }
            if avail == 0 {
                return true;
            }
            let mut chunk = vec![0u8; avail as usize];
            match self.f.read(&mut chunk) {
                Ok(0) | Err(_) => {
                    self.closed = true;
                    return false;
                }
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
            }
            while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                match ServerMessage::parse(&line[..line.len() - 1]).expect("server line") {
                    ServerMessage::Response(r) => self.responses.push((r.id, r.result)),
                    ServerMessage::Event(e) => self.events.push_back((e.event, e.data)),
                }
            }
        }
    }

    pub fn wait_response(&mut self, id: u64, timeout: Duration) -> CallResult {
        let deadline = Instant::now() + timeout;
        loop {
            let open = self.pump();
            if let Some(i) = self.responses.iter().position(|(r, _)| *r == id) {
                return self.responses.remove(i).1;
            }
            assert!(open, "connection closed while waiting for response {id}");
            assert!(Instant::now() < deadline, "no response to request {id}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn call(&mut self, method: &str, params: Value) -> CallResult {
        let id = self.send(method, params);
        self.wait_response(id, Duration::from_secs(20))
    }

    pub fn status(&mut self) -> RecorderStatus {
        serde_json::from_value(self.call("status.get", json!({})).unwrap()).unwrap()
    }

    /// The next event matching `f`, up to `timeout` (events before it are dropped).
    pub fn wait_event(
        &mut self,
        timeout: Duration,
        mut f: impl FnMut(&str, &Value) -> bool,
    ) -> Option<Value> {
        let deadline = Instant::now() + timeout;
        loop {
            self.pump();
            while let Some((name, data)) = self.events.pop_front() {
                if f(&name, &data) {
                    return Some(data);
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Counts events by name over `d`.
    pub fn count_events(&mut self, d: Duration) -> (usize, usize, Vec<Value>) {
        // Drop what arrived before the window, including bytes still in the pipe.
        self.pump();
        self.events.clear();
        let deadline = Instant::now() + d;
        let (mut stats, mut meters, mut all_stats) = (0, 0, Vec::new());
        while Instant::now() < deadline {
            self.pump();
            while let Some((name, data)) = self.events.pop_front() {
                match name.as_str() {
                    "stats" => {
                        stats += 1;
                        all_stats.push(data);
                    }
                    "meters" => meters += 1,
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        (stats, meters, all_stats)
    }

    pub fn wait_closed(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !self.pump() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

pub fn status_of(v: &Value) -> RecorderStatus {
    serde_json::from_value(v.clone()).expect("status event")
}

/// Waits for a status event matching `f` (subscribe to `status` first).
pub fn wait_status(
    c: &mut Client,
    timeout: Duration,
    mut f: impl FnMut(&RecorderStatus) -> bool,
) -> RecorderStatus {
    let v = c
        .wait_event(timeout, |n, d| n == "status" && f(&status_of(d)))
        .unwrap_or_else(|| panic!("no matching status event; now {:?}", c.status()));
    status_of(&v)
}

pub fn wait_buffering(c: &mut Client, timeout: Duration) -> RecorderStatus {
    let deadline = Instant::now() + timeout;
    loop {
        let s = c.status();
        if s.state == RecorderState::Buffering {
            return s;
        }
        assert!(Instant::now() < deadline, "not buffering: {s:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn error_code(r: CallResult) -> String {
    r.expect_err("expected an error").code.as_str().to_owned()
}
