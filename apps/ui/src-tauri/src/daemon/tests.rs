// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Client tests against an in-test named-pipe server that speaks the protocol with
//! `yoink_proto` types. No real daemon is involved.

use std::future::Future;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::mpsc;
use tokio::time::timeout;
use yoink_proto::ipc::{
    self, ErrorCode, HelloParams, HelloResult, IpcError, LineDecoder, PROTOCOL_VERSION, Request,
    SubscribeParams, Topic, method,
};
use yoink_proto::status::{ClipSaved, RecorderState, RecorderStatus};

use super::*;

/// Generous bound for anything that should happen promptly.
const WAIT: Duration = Duration::from_secs(5);

fn unique_pipe() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        r"\\.\pipe\yoink-ui-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

fn block_on<F: Future<Output = ()>>(f: F) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(f);
}

/// The server end of one connection.
struct TestServer {
    pipe: NamedPipeServer,
    dec: LineDecoder,
}

impl TestServer {
    /// Creates the pipe (first instance) and waits for the client to connect.
    async fn accept(name: &str) -> TestServer {
        // The previous instance may take a moment to close on the client side.
        let mut attempts = 0;
        let pipe = loop {
            match ServerOptions::new().first_pipe_instance(true).create(name) {
                Ok(p) => break p,
                Err(e) if attempts < 100 => {
                    attempts += 1;
                    let _ = e;
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(e) => panic!("create pipe: {e}"),
            }
        };
        timeout(WAIT, pipe.connect())
            .await
            .expect("client did not connect")
            .expect("connect");
        TestServer {
            pipe,
            dec: LineDecoder::new(),
        }
    }

    /// Accepts and answers the handshake.
    async fn accept_hello(name: &str) -> TestServer {
        let mut s = TestServer::accept(name).await;
        let hello = s.read_request().await;
        assert_eq!(hello.method, method::HELLO);
        let p: HelloParams = hello.params_as().unwrap();
        assert_eq!(p.client, "yoink-ui");
        assert_eq!(p.protocol, PROTOCOL_VERSION);
        s.respond(hello.id, &hello_result(PROTOCOL_VERSION)).await;
        s
    }

    async fn read_request(&mut self) -> Request {
        let mut buf = [0u8; 4096];
        loop {
            if let Some(line) = self.dec.next_line().unwrap() {
                return Request::parse(line).expect("valid request");
            }
            let n = timeout(WAIT, self.pipe.read(&mut buf))
                .await
                .expect("no request arrived")
                .expect("read");
            assert!(n > 0, "client closed the pipe");
            self.dec.push(&buf[..n]);
        }
    }

    async fn write(&mut self, bytes: &[u8]) {
        self.pipe.write_all(bytes).await.expect("write");
    }

    async fn respond<T: serde::Serialize>(&mut self, id: u64, result: &T) {
        let mut out = Vec::new();
        ipc::encode_response_ok(id, result, &mut out).unwrap();
        self.write(&out).await;
    }

    async fn respond_err(&mut self, id: u64, error: &IpcError) {
        let mut out = Vec::new();
        ipc::encode_response_err(id, error, &mut out).unwrap();
        self.write(&out).await;
    }

    async fn event<T: serde::Serialize>(&mut self, name: &str, data: &T) {
        let mut out = Vec::new();
        ipc::encode_event(name, data, &mut out).unwrap();
        self.write(&out).await;
    }

    /// Waits until the client closes its end.
    async fn expect_eof(&mut self) {
        let mut buf = [0u8; 256];
        let n = timeout(WAIT, self.pipe.read(&mut buf))
            .await
            .expect("client kept the pipe open");
        assert!(
            matches!(n, Ok(0) | Err(_)),
            "unexpected bytes from the client"
        );
    }
}

fn hello_result(protocol: u32) -> HelloResult {
    HelloResult {
        daemon_version: "0.1.0-test".into(),
        protocol,
        pid: 4242,
        profile: "uitest".into(),
    }
}

/// A client wired to a channel of its events, plus the receiving end.
fn client(
    name: &str,
    request_timeout: Duration,
) -> (DaemonClient, mpsc::UnboundedReceiver<ClientEvent>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let sink: EventSink = Arc::new(move |ev| {
        let _ = tx.send(ev);
    });
    let config = ClientConfig {
        pipe_name: name.to_owned(),
        request_timeout,
        retry_interval: Duration::from_millis(50),
    };
    (DaemonClient::new(config, sink), rx)
}

async fn next_event(rx: &mut mpsc::UnboundedReceiver<ClientEvent>) -> ClientEvent {
    timeout(WAIT, rx.recv())
        .await
        .expect("no client event")
        .expect("sink closed")
}

async fn expect_connected(rx: &mut mpsc::UnboundedReceiver<ClientEvent>) {
    match next_event(rx).await {
        ClientEvent::Connection(info) => {
            assert!(info.connected);
            assert_eq!(info.daemon_version.as_deref(), Some("0.1.0-test"));
            assert_eq!(info.profile.as_deref(), Some("uitest"));
        }
        other => panic!("expected a connection event, got {other:?}"),
    }
}

/// Starts the client, accepts it and completes the handshake.
async fn connected(
    request_timeout: Duration,
) -> (
    DaemonClient,
    mpsc::UnboundedReceiver<ClientEvent>,
    TestServer,
    String,
) {
    let name = unique_pipe();
    let (c, mut rx) = client(&name, request_timeout);
    let server = tokio::spawn({
        let name = name.clone();
        async move { TestServer::accept_hello(&name).await }
    });
    tokio::spawn(c.clone().run(None));
    let server = server.await.unwrap();
    expect_connected(&mut rx).await;
    (c, rx, server, name)
}

fn buffering_status() -> RecorderStatus {
    RecorderStatus {
        state: RecorderState::Buffering,
        ..Default::default()
    }
}

#[test]
fn hello_handshake() {
    block_on(async {
        let (c, _rx, _server, _) = connected(REQUEST_TIMEOUT).await;
        let info = c.connection();
        assert!(info.connected);
        assert_eq!(info.daemon_version.as_deref(), Some("0.1.0-test"));
        assert_eq!(
            serde_json::to_value(&info).unwrap(),
            json!({"connected": true, "daemon_version": "0.1.0-test", "profile": "uitest"})
        );
        assert_eq!(
            serde_json::to_value(ConnectionInfo::default()).unwrap(),
            json!({"connected": false})
        );
    });
}

#[test]
fn protocol_mismatch_is_rejected() {
    block_on(async {
        let name = unique_pipe();
        let (c, mut rx) = client(&name, REQUEST_TIMEOUT);
        let server = tokio::spawn({
            let name = name.clone();
            async move {
                let mut s = TestServer::accept(&name).await;
                let hello = s.read_request().await;
                s.respond(hello.id, &hello_result(PROTOCOL_VERSION + 1))
                    .await;
                s.expect_eof().await;
            }
        });
        tokio::spawn(c.clone().run(None));
        server.await.unwrap();
        assert!(!c.connection().connected);
        assert!(rx.try_recv().is_err(), "no connection event expected");
    });
}

#[test]
fn request_and_response() {
    block_on(async {
        let (c, _rx, mut server, _) = connected(REQUEST_TIMEOUT).await;
        let pending = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::STATUS_GET, json!({})).await }
        });
        let req = server.read_request().await;
        assert_eq!(req.method, method::STATUS_GET);
        assert_eq!(req.params, json!({}));
        server.respond(req.id, &buffering_status()).await;
        let result = pending.await.unwrap().unwrap();
        let status: RecorderStatus = serde_json::from_value(result).unwrap();
        assert_eq!(status.state, RecorderState::Buffering);
    });
}

#[test]
fn error_response_keeps_code_and_message() {
    block_on(async {
        let (c, _rx, mut server, _) = connected(REQUEST_TIMEOUT).await;
        let pending = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::CLIP_SAVE, json!({})).await }
        });
        let req = server.read_request().await;
        server
            .respond_err(
                req.id,
                &IpcError::new(ErrorCode::NotBuffering, "The recorder is paused."),
            )
            .await;
        let err = pending.await.unwrap().unwrap_err();
        assert_eq!(
            err,
            IpcErrorDto {
                code: "not_buffering".into(),
                message: "The recorder is paused.".into()
            }
        );
        assert_eq!(
            serde_json::to_value(&err).unwrap(),
            json!({"code": "not_buffering", "message": "The recorder is paused."})
        );
    });
}

#[test]
fn concurrent_requests_answered_out_of_order() {
    block_on(async {
        let (c, _rx, mut server, _) = connected(REQUEST_TIMEOUT).await;
        let first = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::STATUS_GET, json!({})).await }
        });
        let a = server.read_request().await;
        let second = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::STATS_GET, json!({})).await }
        });
        let b = server.read_request().await;
        assert_ne!(a.id, b.id);
        assert_eq!(a.method, method::STATUS_GET);
        assert_eq!(b.method, method::STATS_GET);
        server.respond(b.id, &json!({"which": "stats"})).await;
        server.respond(a.id, &json!({"which": "status"})).await;
        assert_eq!(first.await.unwrap().unwrap(), json!({"which": "status"}));
        assert_eq!(second.await.unwrap().unwrap(), json!({"which": "stats"}));
    });
}

#[test]
fn event_while_request_pending() {
    block_on(async {
        let (c, mut rx, mut server, _) = connected(REQUEST_TIMEOUT).await;
        let pending = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::CLIP_SAVE, json!({})).await }
        });
        let req = server.read_request().await;
        let saved = ClipSaved {
            path: r"C:\clips\a.mp4".into(),
            duration_s: 30.6,
            ..Default::default()
        };
        server.event(ipc::event::CLIP_SAVED, &saved).await;
        match next_event(&mut rx).await {
            ClientEvent::Daemon { event, data } => {
                assert_eq!(event, "clip.saved");
                assert_eq!(data["path"], json!(r"C:\clips\a.mp4"));
            }
            other => panic!("expected a daemon event, got {other:?}"),
        }
        assert!(!pending.is_finished());
        server.respond(req.id, &saved).await;
        let got: ClipSaved = serde_json::from_value(pending.await.unwrap().unwrap()).unwrap();
        assert_eq!(got, saved);
    });
}

#[test]
fn server_close_fails_pending_then_reconnects_and_resubscribes() {
    block_on(async {
        let (c, mut rx, mut server, name) = connected(REQUEST_TIMEOUT).await;

        // Subscribing while connected sends events.subscribe at once.
        c.set_topics(vec!["status".into(), "meters".into(), "status".into()]);
        let sub = server.read_request().await;
        assert_eq!(sub.method, method::EVENTS_SUBSCRIBE);
        let p: SubscribeParams = sub.params_as().unwrap();
        assert_eq!(p.topics, [Topic::Meters, Topic::Status]);
        server.respond(sub.id, &json!({})).await;
        // Setting the same set again sends nothing.
        c.set_topics(vec!["meters".into(), "status".into()]);

        let pending = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::STATUS_GET, json!({})).await }
        });
        let req = server.read_request().await;
        assert_eq!(req.method, method::STATUS_GET, "no duplicate subscribe");
        drop(server);

        let err = pending.await.unwrap().unwrap_err();
        assert_eq!(err.code, code::DISCONNECTED);
        assert_eq!(
            next_event(&mut rx).await,
            ClientEvent::Connection(ConnectionInfo::default())
        );
        assert!(!c.connection().connected);
        let err = c.request(method::STATUS_GET, json!({})).await.unwrap_err();
        assert_eq!(err.code, code::NOT_CONNECTED);

        // A new server instance: the client reconnects, says hello and re-subscribes.
        let mut server = TestServer::accept_hello(&name).await;
        expect_connected(&mut rx).await;
        let sub = server.read_request().await;
        assert_eq!(sub.method, method::EVENTS_SUBSCRIBE);
        let p: SubscribeParams = sub.params_as().unwrap();
        assert_eq!(p.topics, [Topic::Meters, Topic::Status]);
        server.respond(sub.id, &json!({})).await;

        let pending = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::STATUS_GET, json!({})).await }
        });
        let req = server.read_request().await;
        server.respond(req.id, &buffering_status()).await;
        assert!(pending.await.unwrap().is_ok());
    });
}

/// Tauri runs a synchronous command (`daemon_subscribe`) on the main thread, which is not
/// inside a Tokio runtime. `set_topics` must work there while connected.
#[test]
fn set_topics_from_a_thread_without_a_runtime_while_connected() {
    block_on(async {
        let (c, _rx, mut server, _) = connected(REQUEST_TIMEOUT).await;
        let joined = std::thread::spawn({
            let c = c.clone();
            move || c.set_topics(vec!["stats".into(), "meters".into()])
        })
        .join();
        assert!(joined.is_ok(), "set_topics panicked outside a runtime");
        let sub = server.read_request().await;
        assert_eq!(sub.method, method::EVENTS_SUBSCRIBE);
        let p: SubscribeParams = sub.params_as().unwrap();
        assert_eq!(p.topics, [Topic::Meters, Topic::Stats]);
        server.respond(sub.id, &json!({})).await;
        // The connection is still usable afterwards.
        let pending = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::STATUS_GET, json!({})).await }
        });
        let req = server.read_request().await;
        assert_eq!(req.method, method::STATUS_GET);
        server.respond(req.id, &buffering_status()).await;
        assert!(pending.await.unwrap().is_ok());
    });
}

/// The same call before any connection: no panic, nothing sent, and the set goes out once the
/// connection is made.
#[test]
fn set_topics_from_a_thread_without_a_runtime_before_connecting() {
    let name = unique_pipe();
    let (c, mut rx) = client(&name, REQUEST_TIMEOUT);
    let joined = std::thread::spawn({
        let c = c.clone();
        move || c.set_topics(vec!["status".into(), "clips".into()])
    })
    .join();
    assert!(joined.is_ok(), "set_topics panicked outside a runtime");
    assert!(!c.connection().connected);
    block_on(async move {
        let server = tokio::spawn({
            let name = name.clone();
            async move { TestServer::accept_hello(&name).await }
        });
        tokio::spawn(c.clone().run(None));
        let mut server = server.await.unwrap();
        expect_connected(&mut rx).await;
        // The first request after hello is the subscription with the set made earlier.
        let sub = server.read_request().await;
        assert_eq!(sub.method, method::EVENTS_SUBSCRIBE);
        let p: SubscribeParams = sub.params_as().unwrap();
        assert_eq!(p.topics, [Topic::Clips, Topic::Status]);
        server.respond(sub.id, &json!({})).await;
    });
}

/// A subscription that is never answered times out, is only logged and leaves no entry in the
/// pending map.
#[test]
fn unanswered_subscription_times_out_without_leaking() {
    block_on(async {
        let (c, _rx, mut server, _) = connected(Duration::from_millis(100)).await;
        std::thread::spawn({
            let c = c.clone();
            move || c.set_topics(vec!["status".into()])
        })
        .join()
        .expect("set_topics panicked outside a runtime");
        let sub = server.read_request().await;
        assert_eq!(sub.method, method::EVENTS_SUBSCRIBE);
        timeout(WAIT, async {
            while !c.shared().pending.is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the timed-out subscription stayed in the pending map");
        assert!(c.connection().connected);
    });
}

#[test]
fn response_split_across_writes() {
    block_on(async {
        let (c, mut rx, mut server, _) = connected(REQUEST_TIMEOUT).await;
        let pending = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::STATUS_GET, json!({})).await }
        });
        let req = server.read_request().await;
        let mut line = Vec::new();
        ipc::encode_response_ok(req.id, &buffering_status(), &mut line).unwrap();
        // An event and the response, cut at awkward places (inside a key, before the newline).
        ipc::encode_event(ipc::event::STATUS, &buffering_status(), &mut line).unwrap();
        let cuts = [7, line.len() / 2, line.len() - 1];
        let mut start = 0;
        for end in cuts {
            server.write(&line[start..end]).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            start = end;
        }
        server.write(&line[start..]).await;
        let status: RecorderStatus =
            serde_json::from_value(pending.await.unwrap().unwrap()).unwrap();
        assert_eq!(status.state, RecorderState::Buffering);
        match next_event(&mut rx).await {
            ClientEvent::Daemon { event, data } => {
                assert_eq!(event, "status");
                assert_eq!(data["state"], json!("buffering"));
            }
            other => panic!("expected a status event, got {other:?}"),
        }
    });
}

#[test]
fn request_times_out() {
    block_on(async {
        let (c, _rx, mut server, _) = connected(Duration::from_millis(200)).await;
        let started = tokio::time::Instant::now();
        let pending = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::STATS_GET, json!({})).await }
        });
        let req = server.read_request().await;
        let err = pending.await.unwrap().unwrap_err();
        assert_eq!(err.code, code::TIMEOUT);
        assert!(started.elapsed() >= Duration::from_millis(200));
        // A late answer is dropped and the connection stays usable.
        server.respond(req.id, &json!({})).await;
        let next = tokio::spawn({
            let c = c.clone();
            async move { c.request(method::STATUS_GET, json!({})).await }
        });
        let req = server.read_request().await;
        server.respond(req.id, &json!({"ok": 1})).await;
        assert_eq!(next.await.unwrap().unwrap(), json!({"ok": 1}));
        assert!(c.connection().connected);
    });
}

#[test]
fn not_connected_without_a_server() {
    block_on(async {
        let (c, _rx) = client(&unique_pipe(), REQUEST_TIMEOUT);
        let err = c.request(method::STATUS_GET, json!({})).await.unwrap_err();
        assert_eq!(err.code, code::NOT_CONNECTED);
        assert_eq!(c.connection(), ConnectionInfo::default());
    });
}

#[test]
fn start_hook_runs_once_when_the_pipe_is_missing() {
    block_on(async {
        let name = unique_pipe();
        let (c, mut rx) = client(&name, REQUEST_TIMEOUT);
        let (tx, mut started) = mpsc::unbounded_channel();
        let hook: StartHook = Box::new(move || {
            let _ = tx.send(());
            Err("stub".into())
        });
        tokio::spawn(c.clone().run(Some(hook)));
        timeout(WAIT, started.recv()).await.unwrap().unwrap();
        // Several retries later the hook has not run again, and a server is still picked up.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(started.try_recv().is_err());
        let _server = TestServer::accept_hello(&name).await;
        expect_connected(&mut rx).await;
    });
}

#[test]
fn event_names_are_valid_tauri_names() {
    assert_eq!(tauri_event_name("status"), "daemon://status");
    assert_eq!(tauri_event_name("clip.saved"), "daemon://clip_saved");
}
