// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Asynchronous named-pipe client for the daemon (`docs/architecture.md` section 12).
//!
//! One connection task ([`DaemonClient::run`]) owns the pipe: it connects, performs the `hello`
//! handshake, re-sends the topic subscription, then reads lines, routing responses to waiting
//! requests by id and handing events to the [`EventSink`]. A spawned writer task drains the
//! outgoing line queue, so a pending read never blocks a write. When the pipe closes every
//! waiting request fails, the sink hears about the disconnect and the task retries.

mod start;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::sync::{mpsc, oneshot};
use yoink_proto::ipc::{
    self, HelloParams, HelloResult, IpcError, LineDecoder, PROTOCOL_VERSION, ServerMessage, method,
};

pub use start::start_daemon;

/// Client name sent in `hello`.
pub const CLIENT_NAME: &str = "yoink-ui";
/// Default timeout of one request.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Default delay between connection attempts.
pub const RETRY_INTERVAL: Duration = Duration::from_secs(1);

/// `ERROR_PIPE_BUSY`: every instance of the pipe is in use; retry shortly.
const ERROR_PIPE_BUSY: i32 = 231;
/// Read buffer size.
const READ_CHUNK: usize = 64 * 1024;

/// Error codes produced by the client itself (the daemon's codes are passed through).
pub mod code {
    /// No connection to the daemon.
    pub const NOT_CONNECTED: &str = "not_connected";
    /// The connection closed while the request was waiting.
    pub const DISCONNECTED: &str = "disconnected";
    /// No response within the request timeout.
    pub const TIMEOUT: &str = "timeout";
    /// The request could not be encoded.
    pub const BAD_REQUEST: &str = "bad_request";
}

/// A failed request, as the frontend receives it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct IpcErrorDto {
    /// Daemon error code (`hotkey_taken`, ...) or one of [`code`].
    pub code: String,
    /// Human-readable message.
    pub message: String,
}

impl IpcErrorDto {
    /// An error with a code and message. Also used by the UI backend's own commands (the
    /// library), so every error reaches the page in this one shape.
    pub(crate) fn new(code: &str, message: impl Into<String>) -> IpcErrorDto {
        IpcErrorDto {
            code: code.to_owned(),
            message: message.into(),
        }
    }

    fn not_connected() -> IpcErrorDto {
        IpcErrorDto::new(code::NOT_CONNECTED, "The recorder is not running.")
    }
}

impl From<IpcError> for IpcErrorDto {
    fn from(e: IpcError) -> IpcErrorDto {
        IpcErrorDto {
            code: e.code.as_str().to_owned(),
            message: e.message,
        }
    }
}

/// Connection state, the payload of `daemon://connection` and the result of
/// `daemon_connection()`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ConnectionInfo {
    /// True while the handshake has completed and the pipe is open.
    pub connected: bool,
    /// Daemon version from `hello`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daemon_version: Option<String>,
    /// Daemon profile from `hello`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// What the client reports to its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientEvent {
    /// The connection opened or closed.
    Connection(ConnectionInfo),
    /// The daemon pushed an event.
    Daemon {
        /// Event name, such as `clip.saved`.
        event: String,
        /// Event data.
        data: Value,
    },
}

/// Receives [`ClientEvent`]s. Called from the connection task; must not block.
pub type EventSink = Arc<dyn Fn(ClientEvent) + Send + Sync>;
/// Starts the daemon; called once when the first connection attempt finds no pipe.
pub type StartHook = Box<dyn Fn() -> Result<(), String> + Send + Sync>;

/// Client settings.
#[derive(Clone, Debug)]
pub struct ClientConfig {
    /// Full pipe name, `\\.\pipe\yoink-<profile>-<session>`.
    pub pipe_name: String,
    /// Timeout of each request (and of the handshake).
    pub request_timeout: Duration,
    /// Delay between connection attempts.
    pub retry_interval: Duration,
}

impl ClientConfig {
    /// Default timeouts for `pipe_name`.
    pub fn new(pipe_name: String) -> ClientConfig {
        ClientConfig {
            pipe_name,
            request_timeout: REQUEST_TIMEOUT,
            retry_interval: RETRY_INTERVAL,
        }
    }
}

type Reply = oneshot::Sender<Result<Value, IpcErrorDto>>;

struct Session {
    tx: mpsc::UnboundedSender<Vec<u8>>,
    info: ConnectionInfo,
    /// The runtime the connection task runs on. Work started from a caller that may not be
    /// inside a runtime (a synchronous Tauri command runs on the main thread) is spawned here.
    runtime: tokio::runtime::Handle,
}

#[derive(Default)]
struct Shared {
    session: Option<Session>,
    pending: HashMap<u64, Reply>,
    topics: Vec<String>,
}

struct Inner {
    config: ClientConfig,
    next_id: AtomicU64,
    shared: Mutex<Shared>,
    sink: EventSink,
}

/// Handle to the daemon connection. Cheap to clone.
#[derive(Clone)]
pub struct DaemonClient {
    inner: Arc<Inner>,
}

#[derive(Debug, thiserror::Error)]
enum SessionError {
    #[error("pipe I/O: {0}")]
    Io(#[from] io::Error),
    #[error("the daemon closed the connection")]
    Closed,
    #[error("message too long")]
    TooLong,
    #[error("handshake timed out")]
    HelloTimeout,
    #[error("handshake failed: {0}")]
    Hello(IpcError),
    #[error("daemon speaks protocol {0}, this UI speaks {PROTOCOL_VERSION}")]
    Protocol(u32),
    #[error("could not encode a request: {0}")]
    Encode(ipc::FrameError),
}

impl DaemonClient {
    /// A client that is not connected yet; drive it with [`DaemonClient::run`].
    pub fn new(config: ClientConfig, sink: EventSink) -> DaemonClient {
        DaemonClient {
            inner: Arc::new(Inner {
                config,
                next_id: AtomicU64::new(1),
                shared: Mutex::new(Shared::default()),
                sink,
            }),
        }
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        // A panic while holding the lock leaves plain data behind; keep going with it.
        self.inner
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn next_id(&self) -> u64 {
        self.inner.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// The current connection state.
    pub fn connection(&self) -> ConnectionInfo {
        self.shared()
            .session
            .as_ref()
            .map(|s| s.info.clone())
            .unwrap_or_default()
    }

    /// Sends one request and waits for its response, at most the configured timeout.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, IpcErrorDto> {
        let (id, rx) = {
            let mut shared = self.shared();
            self.enqueue(&mut shared, method, &params)?
        };
        self.wait(id, rx).await
    }

    /// Queues a request on the current session and registers its reply slot.
    fn enqueue<P: Serialize + ?Sized>(
        &self,
        shared: &mut Shared,
        method: &str,
        params: &P,
    ) -> Result<(u64, oneshot::Receiver<Result<Value, IpcErrorDto>>), IpcErrorDto> {
        let Some(session) = shared.session.as_ref() else {
            return Err(IpcErrorDto::not_connected());
        };
        let id = self.next_id();
        let mut line = Vec::new();
        ipc::encode_request(id, method, params, &mut line)
            .map_err(|e| IpcErrorDto::new(code::BAD_REQUEST, e.to_string()))?;
        if session.tx.send(line).is_err() {
            return Err(IpcErrorDto::not_connected());
        }
        let (tx, rx) = oneshot::channel();
        shared.pending.insert(id, tx);
        Ok((id, rx))
    }

    async fn wait(
        &self,
        id: u64,
        rx: oneshot::Receiver<Result<Value, IpcErrorDto>>,
    ) -> Result<Value, IpcErrorDto> {
        match tokio::time::timeout(self.inner.config.request_timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(IpcErrorDto::new(
                code::DISCONNECTED,
                "The connection to the recorder closed.",
            )),
            Err(_) => {
                self.shared().pending.remove(&id);
                Err(IpcErrorDto::new(
                    code::TIMEOUT,
                    "The recorder did not answer in time.",
                ))
            }
        }
    }

    /// Sets the full set of topics this window wants. Sends `events.subscribe` when the set
    /// changes while connected; the connection task re-sends it after every reconnect.
    ///
    /// Safe to call from any thread, inside a Tokio runtime or not.
    pub fn set_topics(&self, topics: Vec<String>) {
        let mut topics = topics;
        topics.sort();
        topics.dedup();
        let mut shared = self.shared();
        if shared.topics == topics {
            return;
        }
        shared.topics = topics;
        if shared.session.is_some() {
            self.send_subscription(&mut shared);
        }
    }

    /// Queues `events.subscribe` with the current topics; the response is only logged. Does not
    /// need an ambient runtime: the wait runs on the session's runtime.
    fn send_subscription(&self, shared: &mut Shared) {
        let Some(runtime) = shared.session.as_ref().map(|s| s.runtime.clone()) else {
            return;
        };
        let topics = shared.topics.clone();
        let params = SubscribeTopics { topics: &topics };
        match self.enqueue(shared, method::EVENTS_SUBSCRIBE, &params) {
            Ok((id, rx)) => {
                let this = self.clone();
                runtime.spawn(async move {
                    if let Err(e) = this.wait(id, rx).await {
                        log::warn!("events.subscribe failed: {e}");
                    }
                });
            }
            Err(e) => log::warn!("events.subscribe not sent: {e}"),
        }
    }

    /// The connection loop. Runs until the runtime shuts down. If the first attempt finds no
    /// pipe, `start` is called once to launch the daemon.
    pub async fn run(self, mut start: Option<StartHook>) {
        let mut first = true;
        let mut quiet = false;
        let mut launch_backoff: Option<Duration> = None;
        loop {
            match ClientOptions::new().open(&self.inner.config.pipe_name) {
                Ok(pipe) => {
                    quiet = false;
                    launch_backoff = None;
                    match self.session(pipe).await {
                        Ok(()) => log::info!("daemon connection closed"),
                        Err(e) => log::warn!("daemon connection ended: {e}"),
                    }
                    log::info!(
                        "retrying the daemon connection every {} ms",
                        self.inner.config.retry_interval.as_millis()
                    );
                }
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
                Err(e) => {
                    if first
                        && e.kind() == io::ErrorKind::NotFound
                        && let Some(starter) = start.take()
                    {
                        log::info!("daemon pipe not found; starting the daemon");
                        match tokio::task::spawn_blocking(starter).await {
                            Ok(Ok(())) => {
                                // Daemon typically binds its pipe in 50-200 ms; poll quickly at
                                // first instead of waiting a full retry interval.
                                launch_backoff = Some(Duration::from_millis(50));
                            }
                            Ok(Err(e)) => log::warn!("could not start the daemon: {e}"),
                            Err(e) => log::warn!("daemon start task failed: {e}"),
                        }
                    }
                    if !quiet {
                        log::info!(
                            "daemon not reachable ({e}); retrying every {} ms",
                            self.inner.config.retry_interval.as_millis()
                        );
                        quiet = true;
                    } else {
                        log::trace!("daemon not reachable: {e}");
                    }
                }
            }
            first = false;
            let wait = if let Some(b) = launch_backoff {
                let next = (b * 2).min(self.inner.config.retry_interval);
                launch_backoff = (next < self.inner.config.retry_interval).then_some(next);
                b.min(self.inner.config.retry_interval)
            } else {
                self.inner.config.retry_interval
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// One connected session: handshake, then read until the pipe closes.
    async fn session(&self, pipe: NamedPipeClient) -> Result<(), SessionError> {
        let (mut rd, mut wr) = tokio::io::split(pipe);
        let mut dec = LineDecoder::with_capacity(READ_CHUNK);
        let mut buf = vec![0u8; READ_CHUNK];

        let hello_id = self.next_id();
        let mut line = Vec::new();
        ipc::encode_request(
            hello_id,
            method::HELLO,
            &HelloParams {
                client: CLIENT_NAME.to_owned(),
                protocol: PROTOCOL_VERSION,
            },
            &mut line,
        )
        .map_err(SessionError::Encode)?;
        wr.write_all(&line).await?;
        let hello = tokio::time::timeout(
            self.inner.config.request_timeout,
            read_hello(&mut rd, &mut dec, &mut buf, hello_id),
        )
        .await
        .map_err(|_| SessionError::HelloTimeout)??;
        if hello.protocol != PROTOCOL_VERSION {
            return Err(SessionError::Protocol(hello.protocol));
        }

        let info = ConnectionInfo {
            connected: true,
            daemon_version: Some(hello.daemon_version),
            profile: Some(hello.profile),
        };
        log::info!(
            "connected to daemon {} (pid {}, profile {})",
            info.daemon_version.as_deref().unwrap_or_default(),
            hello.pid,
            info.profile.as_deref().unwrap_or_default()
        );

        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let writer = tokio::spawn(async move {
            while let Some(line) = rx.recv().await {
                if let Err(e) = wr.write_all(&line).await {
                    log::warn!("daemon pipe write failed: {e}");
                    break;
                }
            }
        });
        {
            let mut shared = self.shared();
            shared.session = Some(Session {
                tx,
                info: info.clone(),
                // Inside the connection task, so a runtime is always current here.
                runtime: tokio::runtime::Handle::current(),
            });
            if !shared.topics.is_empty() {
                self.send_subscription(&mut shared);
            }
        }
        (self.inner.sink)(ClientEvent::Connection(info));

        let result = self.read_loop(&mut rd, &mut dec, &mut buf).await;

        let pending = {
            let mut shared = self.shared();
            shared.session = None;
            std::mem::take(&mut shared.pending)
        };
        writer.abort();
        for (_, reply) in pending {
            let _ = reply.send(Err(IpcErrorDto::new(
                code::DISCONNECTED,
                "The connection to the recorder closed.",
            )));
        }
        (self.inner.sink)(ClientEvent::Connection(ConnectionInfo::default()));
        match result {
            Err(SessionError::Closed) => Ok(()),
            other => other,
        }
    }

    async fn read_loop<R: AsyncRead + Unpin>(
        &self,
        rd: &mut R,
        dec: &mut LineDecoder,
        buf: &mut [u8],
    ) -> Result<(), SessionError> {
        loop {
            while let Some(line) = dec.next_line().map_err(|_| SessionError::TooLong)? {
                match ServerMessage::parse(line) {
                    Ok(msg) => self.route(msg),
                    Err(e) => log::warn!("ignoring a malformed daemon message: {}", e.message),
                }
            }
            let n = match rd.read(buf).await {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::BrokenPipe => 0,
                Err(e) => return Err(e.into()),
            };
            if n == 0 {
                return Err(SessionError::Closed);
            }
            dec.push(&buf[..n]);
        }
    }

    fn route(&self, msg: ServerMessage) {
        match msg {
            ServerMessage::Response(r) => {
                let reply = self.shared().pending.remove(&r.id);
                match reply {
                    Some(reply) => {
                        let _ = reply.send(r.result.map_err(IpcErrorDto::from));
                    }
                    None => log::debug!("response {} has no waiting request", r.id),
                }
            }
            ServerMessage::Event(e) => (self.inner.sink)(ClientEvent::Daemon {
                event: e.event,
                data: e.data,
            }),
        }
    }
}

/// Params of `events.subscribe` (the wire shape of `yoink_proto::ipc::SubscribeParams`). The
/// topic strings are sent as given, so a newer frontend can name topics this build does not know.
#[derive(Serialize)]
struct SubscribeTopics<'a> {
    topics: &'a [String],
}

async fn read_hello<R: AsyncRead + Unpin>(
    rd: &mut R,
    dec: &mut LineDecoder,
    buf: &mut [u8],
    hello_id: u64,
) -> Result<HelloResult, SessionError> {
    loop {
        while let Some(line) = dec.next_line().map_err(|_| SessionError::TooLong)? {
            match ServerMessage::parse(line) {
                Ok(ServerMessage::Response(r)) if r.id == hello_id => {
                    return r.result_as::<HelloResult>().map_err(SessionError::Hello);
                }
                Ok(_) => log::debug!("ignoring a message before the handshake"),
                Err(e) => log::warn!("ignoring a malformed daemon message: {}", e.message),
            }
        }
        let n = rd.read(buf).await?;
        if n == 0 {
            return Err(SessionError::Closed);
        }
        dec.push(&buf[..n]);
    }
}

/// Tauri event name for a daemon event: `daemon://<event>`. Tauri event names allow only
/// alphanumerics and `-/:_`, so other characters (the `.` in `clip.saved`) become `_`.
pub fn tauri_event_name(event: &str) -> String {
    let mut name = String::with_capacity(9 + event.len());
    name.push_str("daemon://");
    name.extend(event.chars().map(|c| {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '/' | ':' | '_') {
            c
        } else {
            '_'
        }
    }));
    name
}

/// Tauri event carrying [`ConnectionInfo`].
pub const CONNECTION_EVENT: &str = "daemon://connection";
