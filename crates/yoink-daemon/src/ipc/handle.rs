// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The IPC server's public side: [IpcServer] (start, inbox, stop) and [IpcHandle] (queue a
//! line or a close from any thread), and what they share with the server thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};
use windows::core::{HSTRING, PCWSTR};
use yoink_proto::ipc::Request;

use super::server::Server;
/// A connection, unique for the life of the daemon (a reused pipe instance gets a new id).
pub type ClientId = u64;

/// What the server hands to the main thread.
#[derive(Debug)]
pub enum Inbound {
    /// A well-formed request.
    Request(ClientId, Request),
    /// The client is gone; its pending work has been dropped.
    Disconnected(ClientId),
}

pub(super) enum Outbound {
    Send(ClientId, Arc<[u8]>),
    Close(ClientId),
}

/// An owned Win32 event.
pub(super) struct Event(pub(super) HANDLE);

// SAFETY: an event handle may be used from any thread; the value is only closed in `Drop`.
unsafe impl Send for Event {}
// SAFETY: as above; SetEvent/ResetEvent/waits are thread-safe.
unsafe impl Sync for Event {}

impl Event {
    pub(super) fn new(manual_reset: bool) -> Result<Event, String> {
        // SAFETY: plain call; an unnamed event with default security.
        unsafe { CreateEventW(None, manual_reset, false, PCWSTR::null()) }
            .map(Event)
            .map_err(|e| format!("CreateEventW: {e}"))
    }

    pub(super) fn set(&self) {
        // SAFETY: `self.0` is a live event handle.
        let _ = unsafe { SetEvent(self.0) };
    }

    pub(super) fn reset(&self) {
        // SAFETY: `self.0` is a live event handle.
        let _ = unsafe { ResetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is owned and closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(super) struct Shared {
    pub(super) inbox: Mutex<Vec<Inbound>>,
    pub(super) outbox: Mutex<Vec<Outbound>>,
    /// Auto-reset: outgoing work was queued.
    pub(super) work: Event,
    /// Manual-reset: stop.
    pub(super) stop: Event,
    /// Tells the main thread that the inbox holds something.
    pub(super) notify: Box<dyn Fn() + Send + Sync>,
    /// The main thread was notified and has not taken the inbox yet.
    pub(super) notified: AtomicBool,
}

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Queues outgoing lines from any thread. Cheap to clone.
#[derive(Clone)]
pub struct IpcHandle(Arc<Shared>);

impl IpcHandle {
    /// Queues one encoded line (with its `\n`) for `client`. Dropped silently if the client has
    /// gone.
    pub fn send(&self, client: ClientId, line: Arc<[u8]>) {
        lock(&self.0.outbox).push(Outbound::Send(client, line));
        self.0.work.set();
    }

    /// Closes `client`'s connection once everything queued for it has been written.
    pub fn close(&self, client: ClientId) {
        lock(&self.0.outbox).push(Outbound::Close(client));
        self.0.work.set();
    }
}

/// The running server.
pub struct IpcServer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl IpcServer {
    /// Creates the pipe instances and starts the thread. `notify` is called (on the IPC thread)
    /// when the inbox goes from empty-and-seen to holding something; it must not block.
    /// Fails if the pipe cannot be created (for example another process owns the name).
    pub fn start(pipe_name: &str, notify: Box<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            inbox: Mutex::new(Vec::new()),
            outbox: Mutex::new(Vec::new()),
            work: Event::new(false)?,
            stop: Event::new(true)?,
            notify,
            notified: AtomicBool::new(false),
        });
        let (tx, rx) = sync_channel::<Result<(), String>>(1);
        let name = HSTRING::from(pipe_name);
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("yoink-ipc".into())
            .spawn(move || {
                yoink_win::perf::set_current_thread_name("yoink-ipc");
                match Server::new(name, s) {
                    Ok(mut server) => {
                        let _ = tx.send(Ok(()));
                        server.run();
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| format!("IPC thread: {e}"))?;
        match rx.recv() {
            Ok(Ok(())) => Ok(IpcServer {
                shared,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err("IPC thread ended during start".into())
            }
        }
    }

    /// A sender for outgoing lines.
    pub fn handle(&self) -> IpcHandle {
        IpcHandle(self.shared.clone())
    }

    /// Everything received since the last call. Call it when the notification arrives.
    pub fn take_inbound(&self) -> Vec<Inbound> {
        self.shared.notified.store(false, Ordering::SeqCst);
        std::mem::take(&mut *lock(&self.shared.inbox))
    }

    /// Stops the thread after letting queued responses drain (at most 500 ms).
    pub fn stop(mut self) {
        self.shared.stop.set();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.shared.stop.set();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
