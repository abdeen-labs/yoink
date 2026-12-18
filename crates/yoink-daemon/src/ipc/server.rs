// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The named-pipe server (architecture 12): one thread, `yoink-ipc`, owns up to [`SLOTS`] pipe
//! instances and does all pipe I/O with overlapped calls. It waits on events only: stop,
//! "outgoing work queued", and per instance one event for connect/read and one for write. It
//! never polls and never sleeps on a timer.
//!
//! Incoming lines are split and parsed here; valid requests go to the main thread through the
//! inbox plus one posted window message ([`super::IpcServer::take_inbound`]); malformed lines are
//! answered here. Outgoing lines come from any thread through [`super::IpcHandle`] and wait in a
//! bounded per-client queue ([`OutQueue`]); a client that falls too far behind is dropped.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
    WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_FLAGS_AND_ATTRIBUTES,
    PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{INFINITE, WaitForMultipleObjects};
use windows::core::HSTRING;
use yoink_proto::ipc::{
    ErrorCode, IpcError, LineDecoder, MAX_MESSAGE_BYTES, Request, encode_response_err,
};

use super::handle::{ClientId, Event, Inbound, Outbound, Shared, lock};
use super::queue::{MAX_PENDING_BYTES, MAX_PENDING_MESSAGES, OutQueue};
use super::security::PipeSecurity;

/// Simultaneous clients. A further client finds every instance busy (`ERROR_PIPE_BUSY`).
pub const SLOTS: usize = 4;
/// Read size and pipe buffer size.
const CHUNK: usize = 64 * 1024;
/// How long `stop` lets pending responses drain.
const STOP_FLUSH: Duration = Duration::from_millis(500);

/// An owned pipe handle.
struct Pipe(HANDLE);

impl Drop for Pipe {
    fn drop(&mut self) {
        // SAFETY: the handle is owned, has no I/O pending (callers cancel and wait first) and is
        // closed once. Closing without DisconnectNamedPipe lets the client still read what was
        // written.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn is(e: &windows::core::Error, code: windows::Win32::Foundation::WIN32_ERROR) -> bool {
    e.code() == code.to_hresult()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Listening,
    Connected(ClientId),
    /// The instance could not be recreated; the slot is out of service.
    Dead,
}

struct Slot {
    pipe: Option<Pipe>,
    /// Connect and read share this OVERLAPPED and its event (never both at once).
    read_ov: Box<OVERLAPPED>,
    write_ov: Box<OVERLAPPED>,
    read_ev: Event,
    write_ev: Event,
    phase: Phase,
    read_pending: bool,
    write_pending: bool,
    buf: Vec<u8>,
    dec: LineDecoder,
    out: OutQueue,
    /// Close once `out` is empty.
    closing: bool,
}

pub(super) struct Server {
    name: HSTRING,
    security: PipeSecurity,
    shared: Arc<Shared>,
    slots: Vec<Slot>,
    next_id: ClientId,
    inbound: Vec<Inbound>,
}

impl Server {
    pub(super) fn new(name: HSTRING, shared: Arc<Shared>) -> Result<Server, String> {
        let security = PipeSecurity::current_user()?;
        let mut server = Server {
            name,
            security,
            shared,
            slots: Vec::with_capacity(SLOTS),
            next_id: 1,
            inbound: Vec::new(),
        };
        for i in 0..SLOTS {
            let pipe = server.create_instance(i == 0)?;
            server.slots.push(Slot {
                pipe: Some(pipe),
                read_ov: Box::default(),
                write_ov: Box::default(),
                read_ev: Event::new(true)?,
                write_ev: Event::new(true)?,
                phase: Phase::Listening,
                read_pending: false,
                write_pending: false,
                buf: vec![0; CHUNK],
                dec: LineDecoder::new(),
                out: OutQueue::new(),
                closing: false,
            });
        }
        for i in 0..SLOTS {
            server.listen(i);
        }
        log::info!(
            "IPC: listening on {} ({SLOTS} instances)",
            server.name.to_string_lossy()
        );
        Ok(server)
    }

    fn create_instance(&self, first: bool) -> Result<Pipe, String> {
        let mut open: FILE_FLAGS_AND_ATTRIBUTES = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        // SAFETY: `name` is a valid string; the security attributes live in `self` for the
        // whole call. The returned handle is owned by `Pipe`.
        let h = unsafe {
            CreateNamedPipeW(
                &self.name,
                open,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                CHUNK as u32,
                CHUNK as u32,
                0,
                Some(self.security.attributes()),
            )
        };
        if h.is_invalid() {
            // SAFETY: plain call, reads the error of CreateNamedPipeW.
            let e = unsafe { GetLastError() };
            return Err(format!(
                "CreateNamedPipeW({}): {}",
                self.name.to_string_lossy(),
                windows::core::Error::from(e.to_hresult())
            ));
        }
        Ok(Pipe(h))
    }

    /// Starts an overlapped connect on slot `i`.
    fn listen(&mut self, i: usize) {
        let s = &mut self.slots[i];
        let Some(pipe) = &s.pipe else { return };
        s.phase = Phase::Listening;
        s.read_ev.reset();
        *s.read_ov = OVERLAPPED {
            hEvent: s.read_ev.0,
            ..Default::default()
        };
        // SAFETY: the pipe is live; `read_ov` is boxed (it does not move) and stays alive and
        // unused until the connect completes or is cancelled and waited for.
        match unsafe { ConnectNamedPipe(pipe.0, Some(&mut *s.read_ov)) } {
            Ok(()) => s.read_pending = true,
            Err(e) if is(&e, ERROR_IO_PENDING) => s.read_pending = true,
            Err(e) if is(&e, ERROR_PIPE_CONNECTED) => {
                // A client connected between creation and this call; no completion follows.
                s.read_pending = false;
                self.on_connected(i);
            }
            Err(e) => {
                log::error!("IPC: ConnectNamedPipe failed: {e}; one client slot is out of service");
                s.read_pending = false;
                s.pipe = None;
                s.phase = Phase::Dead;
                s.read_ev.reset();
                s.write_ev.reset();
            }
        }
    }

    fn on_connected(&mut self, i: usize) {
        let id = self.next_id;
        self.next_id += 1;
        let s = &mut self.slots[i];
        s.phase = Phase::Connected(id);
        s.dec = LineDecoder::new();
        s.out.clear();
        s.closing = false;
        log::info!("IPC: client {id} connected");
        self.start_read(i);
    }

    fn start_read(&mut self, i: usize) {
        let s = &mut self.slots[i];
        let Some(pipe) = &s.pipe else { return };
        s.read_ev.reset();
        *s.read_ov = OVERLAPPED {
            hEvent: s.read_ev.0,
            ..Default::default()
        };
        // SAFETY: the pipe is live; `buf` and the boxed `read_ov` do not move and stay untouched
        // until the read completes or is cancelled and waited for.
        let r = unsafe { ReadFile(pipe.0, Some(&mut s.buf), None, Some(&mut *s.read_ov)) };
        match r {
            // Completed at once: the event is set, the result is collected on the next pass.
            Ok(()) => s.read_pending = true,
            Err(e) if is(&e, ERROR_IO_PENDING) => s.read_pending = true,
            Err(e) => {
                log::debug!("IPC: ReadFile: {e}");
                self.recycle(i);
            }
        }
    }

    /// Drops whatever the slot was doing and puts a fresh instance in its place, listening. The
    /// new instance is created before the old handle is closed, so the name is never free.
    fn recycle(&mut self, i: usize) {
        let s = &mut self.slots[i];
        if let Phase::Connected(id) = s.phase {
            log::info!("IPC: client {id} disconnected");
            self.inbound.push(Inbound::Disconnected(id));
        }
        cancel_and_wait(s);
        s.dec = LineDecoder::new();
        s.out.clear();
        s.closing = false;
        let fresh = self.create_instance(false);
        let s = &mut self.slots[i];
        match fresh {
            Ok(p) => {
                s.pipe = Some(p);
                self.listen(i);
            }
            Err(e) => {
                log::error!("IPC: {e}; one client slot is out of service");
                s.pipe = None;
                s.phase = Phase::Dead;
                s.read_ev.reset();
                s.write_ev.reset();
            }
        }
    }

    pub(super) fn run(&mut self) {
        let mut handles = vec![self.shared.stop.0, self.shared.work.0];
        for s in &self.slots {
            handles.push(s.read_ev.0);
            handles.push(s.write_ev.0);
        }
        loop {
            // SAFETY: every handle in `handles` is a live event owned by `self` or `shared`.
            let r = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
            if r == WAIT_OBJECT_0 {
                break;
            }
            self.drain_outbox();
            for i in 0..self.slots.len() {
                self.service(i, true);
            }
            self.deliver();
        }
        self.flush_and_close();
    }

    /// Moves queued outgoing lines into the client queues.
    fn drain_outbox(&mut self) {
        let work = std::mem::take(&mut *lock(&self.shared.outbox));
        for w in work {
            let id = match &w {
                Outbound::Send(id, _) | Outbound::Close(id) => *id,
            };
            let Some(i) = self
                .slots
                .iter()
                .position(|s| s.phase == Phase::Connected(id))
            else {
                continue; // the client has gone
            };
            match w {
                Outbound::Send(_, line) => {
                    if self.slots[i].out.push(line).is_err() {
                        log::warn!(
                            "IPC: client {id} dropped: it fell behind (more than \
                             {MAX_PENDING_MESSAGES} messages or {MAX_PENDING_BYTES} bytes pending)"
                        );
                        self.recycle(i);
                    }
                }
                Outbound::Close(_) => self.slots[i].closing = true,
            }
        }
    }

    /// Collects completions of slot `i` and starts its next I/O. `reads` is false while
    /// stopping.
    fn service(&mut self, i: usize, reads: bool) {
        if self.slots[i].phase == Phase::Dead {
            return;
        }
        // Read side (or connect).
        if self.slots[i].read_pending {
            match overlapped_result(&self.slots[i], true) {
                Some(Ok(n)) => {
                    self.slots[i].read_pending = false;
                    match self.slots[i].phase {
                        Phase::Listening => self.on_connected(i),
                        Phase::Connected(id) => {
                            self.on_bytes(i, id, n as usize);
                            if reads && !self.slots[i].closing {
                                self.start_read(i);
                            }
                        }
                        Phase::Dead => {}
                    }
                }
                Some(Err(e)) => {
                    self.slots[i].read_pending = false;
                    log::debug!("IPC: read/connect ended: {e}");
                    self.recycle(i);
                    return;
                }
                None => {}
            }
        }
        // Write side.
        if self.slots[i].write_pending {
            match overlapped_result(&self.slots[i], false) {
                Some(Ok(n)) => {
                    let s = &mut self.slots[i];
                    s.write_pending = false;
                    s.out.consume(n as usize);
                }
                Some(Err(e)) => {
                    self.slots[i].write_pending = false;
                    log::debug!("IPC: write ended: {e}");
                    self.recycle(i);
                    return;
                }
                None => {}
            }
        }
        let s = &mut self.slots[i];
        if matches!(s.phase, Phase::Connected(_)) && !s.write_pending {
            if let (Some(front), Some(pipe)) = (s.out.front(), &s.pipe) {
                s.write_ev.reset();
                *s.write_ov = OVERLAPPED {
                    hEvent: s.write_ev.0,
                    ..Default::default()
                };
                // SAFETY: the pipe is live; `front` points into an `Arc<[u8]>` held by `out`
                // until `consume` after completion (or `clear` after a cancel and wait); the
                // boxed `write_ov` does not move.
                match unsafe { WriteFile(pipe.0, Some(front), None, Some(&mut *s.write_ov)) } {
                    Ok(()) => s.write_pending = true,
                    Err(e) if is(&e, ERROR_IO_PENDING) => s.write_pending = true,
                    Err(e) => {
                        log::debug!("IPC: WriteFile: {e}");
                        self.recycle(i);
                        return;
                    }
                }
            } else if s.closing {
                self.recycle(i);
                return;
            }
        }
        let s = &self.slots[i];
        // An event left signalled with nothing pending would wake the wait forever.
        if !s.write_pending {
            s.write_ev.reset();
        }
        if !s.read_pending {
            s.read_ev.reset();
        }
    }

    /// Splits received bytes into lines and parses them.
    fn on_bytes(&mut self, i: usize, id: ClientId, n: usize) {
        let s = &mut self.slots[i];
        s.dec.push(&s.buf[..n]);
        loop {
            match s.dec.next_line() {
                Ok(Some(line)) => match Request::parse(line) {
                    Ok(req) => self.inbound.push(Inbound::Request(id, req)),
                    Err(e) => {
                        log::debug!("IPC: client {id}: {e}");
                        let _ = queue_error(&mut s.out, e.id.unwrap_or(0), &e.error);
                    }
                },
                Ok(None) => break,
                Err(_) => {
                    log::warn!("IPC: client {id} sent a line over {MAX_MESSAGE_BYTES} bytes");
                    let e = IpcError::new(
                        ErrorCode::BadRequest,
                        format!("message exceeds {MAX_MESSAGE_BYTES} bytes"),
                    );
                    let _ = queue_error(&mut s.out, 0, &e);
                    s.closing = true;
                    break;
                }
            }
        }
    }

    /// Hands collected inbound messages to the main thread.
    fn deliver(&mut self) {
        if self.inbound.is_empty() {
            return;
        }
        lock(&self.shared.inbox).append(&mut self.inbound);
        if !self.shared.notified.swap(true, Ordering::SeqCst) {
            (self.shared.notify)();
        }
    }

    /// Stop: write out what is queued (at most [`STOP_FLUSH`]), then cancel and close all.
    fn flush_and_close(&mut self) {
        self.drain_outbox();
        let deadline = Instant::now() + STOP_FLUSH;
        loop {
            for i in 0..self.slots.len() {
                self.service(i, false);
            }
            let busy: Vec<HANDLE> = self
                .slots
                .iter()
                .filter(|s| s.write_pending)
                .map(|s| s.write_ev.0)
                .collect();
            let left = deadline.saturating_duration_since(Instant::now());
            if busy.is_empty() || left.is_zero() {
                break;
            }
            // SAFETY: the handles are live events owned by the slots.
            let _ = unsafe { WaitForMultipleObjects(&busy, false, left.as_millis() as u32) };
        }
        for s in &mut self.slots {
            cancel_and_wait(s);
            s.pipe = None;
        }
        log::info!("IPC: stopped");
    }
}

/// The result of the pending read (`read == true`) or write of `s`: `None` while it is still
/// running.
fn overlapped_result(s: &Slot, read: bool) -> Option<Result<u32, windows::core::Error>> {
    let pipe = s.pipe.as_ref()?;
    let ov: &OVERLAPPED = if read { &s.read_ov } else { &s.write_ov };
    let mut n = 0u32;
    // SAFETY: `ov` is the OVERLAPPED of an operation started on this pipe; no wait.
    match unsafe { GetOverlappedResult(pipe.0, ov, &mut n, false) } {
        Ok(()) => Some(Ok(n)),
        Err(e) if is(&e, ERROR_IO_INCOMPLETE) => None,
        Err(e) => Some(Err(e)),
    }
}

/// Cancels the slot's I/O and waits until the system no longer uses its buffers.
fn cancel_and_wait(s: &mut Slot) {
    let Some(pipe) = &s.pipe else {
        s.read_pending = false;
        s.write_pending = false;
        return;
    };
    if s.read_pending || s.write_pending {
        // SAFETY: the pipe is live; cancels every operation of this thread's on it.
        let _ = unsafe { CancelIoEx(pipe.0, None) };
        let mut n = 0u32;
        if s.read_pending {
            // SAFETY: waits for the cancelled read/connect on this pipe to complete.
            let _ = unsafe { GetOverlappedResult(pipe.0, &*s.read_ov, &mut n, true) };
        }
        if s.write_pending {
            // SAFETY: as above, for the write.
            let _ = unsafe { GetOverlappedResult(pipe.0, &*s.write_ov, &mut n, true) };
        }
    }
    s.read_pending = false;
    s.write_pending = false;
}

/// Queues a failed response.
fn queue_error(out: &mut OutQueue, id: u64, e: &IpcError) -> Result<(), ()> {
    let mut line = Vec::new();
    encode_response_err(id, e, &mut line).map_err(|_| ())?;
    out.push(line.into()).map_err(|_| ())
}
