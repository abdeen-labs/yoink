// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Request routing on the main thread, without side effects: the `hello` rule, method names,
//! params. [`route`] turns a request into a typed [`Call`] (or the error to answer with); the
//! daemon then executes the call.

use serde::Deserialize;
use serde_json::Value;
use yoink_proto::ipc::{
    BufferSetPausedParams, ClipSaveParams, ErrorCode, HelloParams, HotkeySuspendParams, IpcError,
    PROTOCOL_VERSION, Request, SettingsSetParams, SoundPreviewParams, Topic, method,
};
use yoink_proto::settings::{SaveSoundKind, Settings};

use super::subs::Topics;

/// Per-connection state kept by the main thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// `hello` succeeded.
    pub hello: bool,
    /// The client name from `hello`.
    pub client: String,
}

/// A parsed method call.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    /// `status.get`.
    StatusGet,
    /// `stats.get`.
    StatsGet,
    /// `settings.get`.
    SettingsGet,
    /// `settings.set`.
    SettingsSet(Box<Settings>),
    /// `hotkey.suspend`.
    HotkeySuspend(bool),
    /// `clip.save`.
    ClipSave(Option<u32>),
    /// `buffer.set_paused`.
    SetPaused(bool),
    /// `recorder.restart`.
    RecorderRestart,
    /// `audio.capture_devices`.
    AudioDevices,
    /// `audio.render_devices`.
    AudioRenderDevices,
    /// `audio.sessions`.
    AudioSessions,
    /// `displays.list`.
    Displays,
    /// `encoders.list`.
    Encoders,
    /// `sound.preview`.
    SoundPreview(SaveSoundKind),
    /// `events.subscribe`.
    Subscribe(Topics),
    /// `daemon.shutdown`.
    Shutdown,
}

/// What to do with a request.
#[derive(Clone, Debug, PartialEq)]
pub enum Routed {
    /// A successful `hello`: answer with the hello result.
    Hello,
    /// Execute the call.
    Call(Call),
    /// Answer with this error.
    Reject(IpcError),
    /// Answer with this error, then close the connection.
    RejectAndClose(IpcError),
}

fn bad(message: impl Into<String>) -> IpcError {
    IpcError::new(ErrorCode::BadRequest, message)
}

/// Routes one request of a connection in state `session` (updated on a successful `hello`).
pub fn route(session: &mut Session, req: &Request) -> Routed {
    if req.method == method::HELLO {
        let p: HelloParams = match req.params_as() {
            Ok(p) => p,
            Err(e) => return Routed::Reject(e),
        };
        if p.protocol != PROTOCOL_VERSION {
            return Routed::RejectAndClose(bad(format!(
                "protocol mismatch: the client speaks protocol {}, this daemon speaks protocol \
                 {PROTOCOL_VERSION}",
                p.protocol
            )));
        }
        session.hello = true;
        session.client = p.client;
        return Routed::Hello;
    }
    if !session.hello {
        return Routed::Reject(bad("say hello first"));
    }
    match parse_call(req) {
        Ok(c) => Routed::Call(c),
        Err(e) => Routed::Reject(e),
    }
}

/// The typed call of a request (any method but `hello`): `unknown_method` or `bad_request`
/// (with the serde message) on failure.
pub fn parse_call(req: &Request) -> Result<Call, IpcError> {
    Ok(match req.method.as_str() {
        method::STATUS_GET => Call::StatusGet,
        method::STATS_GET => Call::StatsGet,
        method::SETTINGS_GET => Call::SettingsGet,
        method::SETTINGS_SET => {
            Call::SettingsSet(Box::new(req.params_as::<SettingsSetParams>()?.settings))
        }
        method::HOTKEY_SUSPEND => {
            Call::HotkeySuspend(req.params_as::<HotkeySuspendParams>()?.suspended)
        }
        method::CLIP_SAVE => Call::ClipSave(req.params_as::<ClipSaveParams>()?.seconds),
        method::BUFFER_SET_PAUSED => {
            Call::SetPaused(req.params_as::<BufferSetPausedParams>()?.paused)
        }
        method::RECORDER_RESTART => Call::RecorderRestart,
        method::AUDIO_CAPTURE_DEVICES => Call::AudioDevices,
        method::AUDIO_RENDER_DEVICES => Call::AudioRenderDevices,
        method::AUDIO_SESSIONS => Call::AudioSessions,
        method::DISPLAYS_LIST => Call::Displays,
        method::ENCODERS_LIST => Call::Encoders,
        method::SOUND_PREVIEW => Call::SoundPreview(req.params_as::<SoundPreviewParams>()?.kind),
        method::EVENTS_SUBSCRIBE => Call::Subscribe(parse_topics(&req.params)?),
        method::DAEMON_SHUTDOWN => Call::Shutdown,
        other => {
            return Err(IpcError::new(
                ErrorCode::UnknownMethod,
                format!("unknown method {other:?}"),
            ));
        }
    })
}

/// `{"topics": [...]}`. Topic names this daemon does not know are ignored, so a newer UI can
/// subscribe to more without being refused; a missing list subscribes to nothing.
fn parse_topics(params: &Value) -> Result<Topics, IpcError> {
    #[derive(Deserialize)]
    struct P {
        #[serde(default)]
        topics: Vec<String>,
    }
    let p = P::deserialize(params).map_err(|e| bad(format!("invalid params: {e}")))?;
    let mut t = Topics::default();
    for name in &p.topics {
        match serde_json::from_value::<Topic>(Value::String(name.clone())) {
            Ok(topic) => t.insert(topic),
            Err(_) => log::debug!("events.subscribe: unknown topic {name:?} ignored"),
        }
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn req(id: u64, m: &str, params: Value) -> Request {
        Request::new(id, m, params)
    }

    fn hello(protocol: u32) -> Request {
        req(
            1,
            method::HELLO,
            json!({"client": "test 1.0", "protocol": protocol}),
        )
    }

    #[test]
    fn hello_must_come_first() {
        let mut s = Session::default();
        let r = route(&mut s, &req(1, method::STATUS_GET, json!({})));
        let Routed::Reject(e) = r else {
            panic!("{r:?}")
        };
        assert_eq!(e.code, ErrorCode::BadRequest);
        assert!(e.message.contains("hello"), "{}", e.message);
        assert!(!s.hello);
        // Unknown methods are also refused before hello, with the same error.
        assert!(matches!(
            route(&mut s, &req(2, "no.such", json!({}))),
            Routed::Reject(IpcError {
                code: ErrorCode::BadRequest,
                ..
            })
        ));
        assert_eq!(route(&mut s, &hello(PROTOCOL_VERSION)), Routed::Hello);
        assert!(s.hello);
        assert_eq!(s.client, "test 1.0");
        assert_eq!(
            route(&mut s, &req(3, method::STATUS_GET, json!({}))),
            Routed::Call(Call::StatusGet)
        );
        // A second hello is fine.
        assert_eq!(route(&mut s, &hello(PROTOCOL_VERSION)), Routed::Hello);
    }

    #[test]
    fn protocol_mismatch_closes() {
        let mut s = Session::default();
        let r = route(&mut s, &hello(PROTOCOL_VERSION + 1));
        let Routed::RejectAndClose(e) = r else {
            panic!("{r:?}")
        };
        assert_eq!(e.code, ErrorCode::BadRequest);
        assert!(
            e.message
                .contains(&format!("protocol {}", PROTOCOL_VERSION + 1))
        );
        assert!(e.message.contains(&format!("protocol {PROTOCOL_VERSION}")));
        assert!(!s.hello);
        // Bad hello params are a plain bad_request.
        let r = route(&mut s, &req(1, method::HELLO, json!({"protocol": "one"})));
        assert!(matches!(
            r,
            Routed::Reject(IpcError {
                code: ErrorCode::BadRequest,
                ..
            })
        ));
    }

    #[test]
    fn unknown_method_and_bad_params() {
        let mut s = Session {
            hello: true,
            ..Default::default()
        };
        let Routed::Reject(e) = route(&mut s, &req(1, "status.gett", json!({}))) else {
            panic!()
        };
        assert_eq!(e.code, ErrorCode::UnknownMethod);
        for (m, p) in [
            (method::HOTKEY_SUSPEND, json!({})),
            (method::HOTKEY_SUSPEND, json!({"suspended": "yes"})),
            (method::BUFFER_SET_PAUSED, json!({"paused": 1})),
            (method::CLIP_SAVE, json!({"seconds": -3})),
            (method::SOUND_PREVIEW, json!({})),
            (method::SOUND_PREVIEW, json!({"kind": "gong"})),
            (method::SETTINGS_SET, json!({})),
            (method::EVENTS_SUBSCRIBE, json!({"topics": "status"})),
        ] {
            let Routed::Reject(e) = route(&mut s, &req(1, m, p.clone())) else {
                panic!("{m} {p}")
            };
            assert_eq!(e.code, ErrorCode::BadRequest, "{m} {p}");
            assert!(e.message.starts_with("invalid params"), "{}", e.message);
        }
    }

    #[test]
    fn calls_are_typed() {
        let mut s = Session {
            hello: true,
            ..Default::default()
        };
        let mut call = |m: &str, p: Value| match route(&mut s, &req(1, m, p)) {
            Routed::Call(c) => c,
            other => panic!("{m}: {other:?}"),
        };
        assert_eq!(call(method::CLIP_SAVE, json!({})), Call::ClipSave(None));
        assert_eq!(
            call(method::CLIP_SAVE, json!({"seconds": 3})),
            Call::ClipSave(Some(3))
        );
        assert_eq!(
            call(method::HOTKEY_SUSPEND, json!({"suspended": true})),
            Call::HotkeySuspend(true)
        );
        assert_eq!(
            call(method::BUFFER_SET_PAUSED, json!({"paused": false})),
            Call::SetPaused(false)
        );
        assert_eq!(
            call(method::RECORDER_RESTART, json!({})),
            Call::RecorderRestart
        );
        assert_eq!(
            call(method::SOUND_PREVIEW, json!({"kind": "marimba"})),
            Call::SoundPreview(SaveSoundKind::Marimba)
        );
        assert_eq!(call(method::DAEMON_SHUTDOWN, Value::Null), Call::Shutdown);
        let Call::SettingsSet(st) = call(method::SETTINGS_SET, json!({"settings": {}})) else {
            panic!()
        };
        assert_eq!(*st, Settings::default());
        let Call::Subscribe(t) = call(
            method::EVENTS_SUBSCRIBE,
            json!({"topics": ["stats", "meters", "future_topic", "status"]}),
        ) else {
            panic!()
        };
        assert!(t.has(Topic::Stats) && t.has(Topic::Meters) && t.has(Topic::Status));
        assert!(!t.has(Topic::Clips));
        let Call::Subscribe(t) = call(method::EVENTS_SUBSCRIBE, json!({})) else {
            panic!()
        };
        assert!(t.is_empty());
        for m in [
            method::STATUS_GET,
            method::STATS_GET,
            method::SETTINGS_GET,
            method::AUDIO_CAPTURE_DEVICES,
            method::AUDIO_RENDER_DEVICES,
            method::AUDIO_SESSIONS,
            method::DISPLAYS_LIST,
            method::ENCODERS_LIST,
        ] {
            call(m, json!({}));
        }
    }
}
