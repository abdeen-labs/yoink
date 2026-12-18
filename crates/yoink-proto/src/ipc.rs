// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! IPC messages and line framing (`docs/architecture.md` section 12).
//!
//! UTF-8 JSON, one message per line terminated by `\n`, at most [`MAX_MESSAGE_BYTES`] per
//! message:
//!
//! ```text
//! request   {"id": 7, "method": "status.get", "params": {}}
//! response  {"id": 7, "ok": true, "result": {...}}
//!           {"id": 7, "ok": false, "error": {"code": "hotkey_taken", "message": "..."}}
//! event     {"event": "clip.saved", "data": {...}}
//! ```
//!
//! Senders that emit often (events, responses) should use [`encode_event`],
//! [`encode_response_ok`] and [`encode_response_err`], which serialize typed data straight into a
//! reused buffer without building a `serde_json::Value`.

use std::fmt;

use serde::de::{DeserializeOwned, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::settings::{SaveSoundKind, Settings};

/// IPC protocol version.
pub const PROTOCOL_VERSION: u32 = 1;
/// Maximum size of one message in bytes, excluding the line terminator.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;

/// Method names.
pub mod method {
    /// `{client, protocol}` -> [`HelloResult`](super::HelloResult).
    pub const HELLO: &str = "hello";
    /// `{}` -> `RecorderStatus`.
    pub const STATUS_GET: &str = "status.get";
    /// `{}` -> `Stats`.
    pub const STATS_GET: &str = "stats.get";
    /// `{}` -> `Settings`.
    pub const SETTINGS_GET: &str = "settings.get";
    /// [`SettingsSetParams`](super::SettingsSetParams) ->
    /// [`SettingsSetResult`](super::SettingsSetResult).
    pub const SETTINGS_SET: &str = "settings.set";
    /// [`HotkeySuspendParams`](super::HotkeySuspendParams) -> `{}`.
    pub const HOTKEY_SUSPEND: &str = "hotkey.suspend";
    /// [`ClipSaveParams`](super::ClipSaveParams) -> `ClipSaved`.
    pub const CLIP_SAVE: &str = "clip.save";
    /// [`BufferSetPausedParams`](super::BufferSetPausedParams) -> `RecorderStatus`.
    pub const BUFFER_SET_PAUSED: &str = "buffer.set_paused";
    /// `{}` -> `RecorderStatus`: restarts the pipeline now, skipping any back-off wait.
    pub const RECORDER_RESTART: &str = "recorder.restart";
    /// `{}` -> `[CaptureDevice]`.
    pub const AUDIO_CAPTURE_DEVICES: &str = "audio.capture_devices";
    /// `{}` -> `[RenderDevice]`: the active output devices (D-50).
    pub const AUDIO_RENDER_DEVICES: &str = "audio.render_devices";
    /// `{}` -> `[AudioSession]`.
    pub const AUDIO_SESSIONS: &str = "audio.sessions";
    /// `{}` -> `[DisplayInfo]`.
    pub const DISPLAYS_LIST: &str = "displays.list";
    /// `{}` -> `[EncoderInfo]`.
    pub const ENCODERS_LIST: &str = "encoders.list";
    /// [`SoundPreviewParams`](super::SoundPreviewParams) -> `{}`: plays a save sound once.
    pub const SOUND_PREVIEW: &str = "sound.preview";
    /// [`SubscribeParams`](super::SubscribeParams) -> `{}`.
    pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";
    /// `{}` -> `{}`.
    pub const DAEMON_SHUTDOWN: &str = "daemon.shutdown";

    /// Every method name.
    pub const ALL: [&str; 17] = [
        HELLO,
        STATUS_GET,
        STATS_GET,
        SETTINGS_GET,
        SETTINGS_SET,
        HOTKEY_SUSPEND,
        CLIP_SAVE,
        BUFFER_SET_PAUSED,
        RECORDER_RESTART,
        AUDIO_CAPTURE_DEVICES,
        AUDIO_RENDER_DEVICES,
        AUDIO_SESSIONS,
        DISPLAYS_LIST,
        ENCODERS_LIST,
        SOUND_PREVIEW,
        EVENTS_SUBSCRIBE,
        DAEMON_SHUTDOWN,
    ];
}

/// Event names.
pub mod event {
    /// Data: `RecorderStatus`, on every change (topic `status`).
    pub const STATUS: &str = "status";
    /// Data: `Stats`, 1 Hz (topic `stats`).
    pub const STATS: &str = "stats";
    /// Data: `Meters`, 10 Hz (topic `meters`).
    pub const METERS: &str = "meters";
    /// Data: `ClipSaved` (topic `clips`).
    pub const CLIP_SAVED: &str = "clip.saved";
}

/// Error codes. Unknown codes read from the wire become [`ErrorCode::Internal`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    /// Malformed request or params.
    BadRequest,
    /// No such method.
    UnknownMethod,
    /// The recorder is not buffering.
    NotBuffering,
    /// Nothing to save yet.
    BufferEmpty,
    /// A save is already running.
    SaveInProgress,
    /// Writing the clip failed.
    SaveFailed,
    /// Another program holds the hotkey.
    HotkeyTaken,
    /// The settings were rejected.
    InvalidSettings,
    /// No usable hardware encoder.
    NoEncoder,
    /// The encoder failed after it opened (stall, device lost, Media Foundation error).
    EncoderFailed,
    /// Capture could not start.
    CaptureFailed,
    /// The encoder stopped producing keyframes while frames were submitted.
    NoKeyframes,
    /// Video stopped arriving while audio went on (audio ran more than 5 s ahead).
    VideoStalled,
    /// Anything else.
    #[default]
    Internal,
}

impl ErrorCode {
    /// Every code.
    pub const ALL: [ErrorCode; 14] = [
        ErrorCode::BadRequest,
        ErrorCode::UnknownMethod,
        ErrorCode::NotBuffering,
        ErrorCode::BufferEmpty,
        ErrorCode::SaveInProgress,
        ErrorCode::SaveFailed,
        ErrorCode::HotkeyTaken,
        ErrorCode::InvalidSettings,
        ErrorCode::NoEncoder,
        ErrorCode::EncoderFailed,
        ErrorCode::CaptureFailed,
        ErrorCode::NoKeyframes,
        ErrorCode::VideoStalled,
        ErrorCode::Internal,
    ];

    /// Wire name, such as `"hotkey_taken"`.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::BadRequest => "bad_request",
            ErrorCode::UnknownMethod => "unknown_method",
            ErrorCode::NotBuffering => "not_buffering",
            ErrorCode::BufferEmpty => "buffer_empty",
            ErrorCode::SaveInProgress => "save_in_progress",
            ErrorCode::SaveFailed => "save_failed",
            ErrorCode::HotkeyTaken => "hotkey_taken",
            ErrorCode::InvalidSettings => "invalid_settings",
            ErrorCode::NoEncoder => "no_encoder",
            ErrorCode::EncoderFailed => "encoder_failed",
            ErrorCode::CaptureFailed => "capture_failed",
            ErrorCode::NoKeyframes => "no_keyframes",
            ErrorCode::VideoStalled => "video_stalled",
            ErrorCode::Internal => "internal",
        }
    }

    /// Parses a wire name; unknown names give [`ErrorCode::Internal`].
    pub fn from_wire(s: &str) -> ErrorCode {
        ErrorCode::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .unwrap_or(ErrorCode::Internal)
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for ErrorCode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ErrorCode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = ErrorCode;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an error code string")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<ErrorCode, E> {
                Ok(ErrorCode::from_wire(v))
            }
        }
        d.deserialize_str(V)
    }
}

/// An error carried in a failed response (and in `RecorderStatus::error`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(default)]
#[error("{code}: {message}")]
pub struct IpcError {
    /// Machine-readable code.
    pub code: ErrorCode,
    /// Human-readable message.
    pub message: String,
}

impl IpcError {
    /// Builds an error.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> IpcError {
        IpcError {
            code,
            message: message.into(),
        }
    }
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

/// A request from the UI to the daemon.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Correlation id, echoed in the response.
    pub id: u64,
    /// Method name, see [`method`].
    pub method: String,
    /// Parameters; `{}` when absent.
    #[serde(default = "empty_object")]
    pub params: Value,
}

/// A request line the server could not accept. `id` is set when the line carried a usable id,
/// so the server can still answer with `error`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{error}")]
pub struct RequestError {
    /// The request id, if one could be read.
    pub id: Option<u64>,
    /// A `bad_request` error describing the problem.
    pub error: IpcError,
}

impl Request {
    /// Builds a request.
    pub fn new(id: u64, method: &str, params: Value) -> Request {
        Request {
            id,
            method: method.to_owned(),
            params,
        }
    }

    /// Parses one request line (without the terminator). A `null` or missing `params` becomes
    /// `{}`.
    pub fn parse(line: &[u8]) -> Result<Request, RequestError> {
        #[derive(Deserialize)]
        struct Raw {
            id: Option<Value>,
            method: Option<Value>,
            params: Option<Value>,
        }
        let bad = |id, msg: String| RequestError {
            id,
            error: IpcError::new(ErrorCode::BadRequest, msg),
        };
        let raw: Raw =
            serde_json::from_slice(line).map_err(|e| bad(None, format!("malformed JSON: {e}")))?;
        let id = match raw.id {
            Some(Value::Number(n)) => n.as_u64(),
            _ => None,
        }
        .ok_or_else(|| bad(None, "missing or invalid \"id\"".to_owned()))?;
        let method = match raw.method {
            Some(Value::String(m)) => m,
            _ => return Err(bad(Some(id), "missing or invalid \"method\"".to_owned())),
        };
        let params = match raw.params {
            None | Some(Value::Null) => empty_object(),
            Some(p) => p,
        };
        Ok(Request { id, method, params })
    }

    /// Deserializes the params as `T`, or a `bad_request` error.
    pub fn params_as<T: DeserializeOwned>(&self) -> Result<T, IpcError> {
        T::deserialize(&self.params)
            .map_err(|e| IpcError::new(ErrorCode::BadRequest, format!("invalid params: {e}")))
    }
}

/// A response from the daemon.
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    /// The request id.
    pub id: u64,
    /// `Ok(result)` serializes as `"ok": true, "result": ...`; `Err(error)` as
    /// `"ok": false, "error": {...}`.
    pub result: Result<Value, IpcError>,
}

impl Response {
    /// A successful response.
    pub fn success(id: u64, result: Value) -> Response {
        Response {
            id,
            result: Ok(result),
        }
    }

    /// A failed response.
    pub fn failure(id: u64, error: IpcError) -> Response {
        Response {
            id,
            result: Err(error),
        }
    }

    /// Deserializes a successful result as `T`. A failed response returns its error; a result of
    /// the wrong shape returns an `internal` error.
    pub fn result_as<T: DeserializeOwned>(&self) -> Result<T, IpcError> {
        match &self.result {
            Ok(v) => T::deserialize(v)
                .map_err(|e| IpcError::new(ErrorCode::Internal, format!("unexpected result: {e}"))),
            Err(e) => Err(e.clone()),
        }
    }
}

#[derive(Serialize)]
struct OkRef<'a, T: ?Sized> {
    id: u64,
    ok: bool,
    result: &'a T,
}

#[derive(Serialize)]
struct ErrRef<'a> {
    id: u64,
    ok: bool,
    error: &'a IpcError,
}

#[derive(Serialize)]
struct EventRef<'a, T: ?Sized> {
    event: &'a str,
    data: &'a T,
}

#[derive(Serialize)]
struct RequestRef<'a, T: ?Sized> {
    id: u64,
    method: &'a str,
    params: &'a T,
}

impl Serialize for Response {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match &self.result {
            Ok(result) => OkRef {
                id: self.id,
                ok: true,
                result,
            }
            .serialize(s),
            Err(error) => ErrRef {
                id: self.id,
                ok: false,
                error,
            }
            .serialize(s),
        }
    }
}

#[derive(Deserialize)]
struct RawServer {
    id: Option<u64>,
    ok: Option<bool>,
    result: Option<Value>,
    error: Option<IpcError>,
    event: Option<String>,
    data: Option<Value>,
}

fn malformed(msg: impl Into<String>) -> IpcError {
    IpcError::new(ErrorCode::BadRequest, msg)
}

impl RawServer {
    fn into_response(self) -> Result<Response, IpcError> {
        let id = self
            .id
            .ok_or_else(|| malformed("response without \"id\""))?;
        let result = match (self.ok, self.error) {
            (Some(false), error) | (None, error @ Some(_)) => Err(error.unwrap_or_else(|| {
                IpcError::new(ErrorCode::Internal, "failed response without an error")
            })),
            _ => Ok(self.result.unwrap_or(Value::Null)),
        };
        Ok(Response { id, result })
    }
}

impl<'de> Deserialize<'de> for Response {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        RawServer::deserialize(d)?
            .into_response()
            .map_err(|e| serde::de::Error::custom(e.message))
    }
}

/// An event pushed by the daemon to subscribed clients.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Event name, see [`event`].
    pub event: String,
    /// Payload.
    #[serde(default)]
    pub data: Value,
}

impl Event {
    /// Deserializes the payload as `T`.
    pub fn data_as<T: DeserializeOwned>(&self) -> Result<T, IpcError> {
        T::deserialize(&self.data)
            .map_err(|e| IpcError::new(ErrorCode::Internal, format!("unexpected event data: {e}")))
    }
}

/// What a client reads from the pipe.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerMessage {
    /// Reply to a request (has `id`).
    Response(Response),
    /// Pushed event (has `event`).
    Event(Event),
}

impl ServerMessage {
    /// Parses one line (without the terminator). Lines with `event` are events, lines with `id`
    /// are responses; anything else is an error (code `bad_request`).
    pub fn parse(line: &[u8]) -> Result<ServerMessage, IpcError> {
        let raw: RawServer = serde_json::from_slice(line)
            .map_err(|e| malformed(format!("malformed message: {e}")))?;
        if let Some(event) = raw.event {
            return Ok(ServerMessage::Event(Event {
                event,
                data: raw.data.unwrap_or(Value::Null),
            }));
        }
        if raw.id.is_some() {
            return raw.into_response().map(ServerMessage::Response);
        }
        Err(malformed("message has neither \"id\" nor \"event\""))
    }
}

/// Event subscription topics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    /// `status` events.
    Status,
    /// `stats` events.
    Stats,
    /// `meters` events.
    Meters,
    /// `clip.saved` events.
    Clips,
}

/// Params or result `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Empty {}

/// Params of `hello`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HelloParams {
    /// Client name and version, such as `yoink-ui 0.1.0`.
    pub client: String,
    /// The client's [`PROTOCOL_VERSION`].
    pub protocol: u32,
}

/// Result of `hello`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HelloResult {
    /// Daemon version, such as `0.1.0`.
    pub daemon_version: String,
    /// The daemon's [`PROTOCOL_VERSION`].
    pub protocol: u32,
    /// Daemon process id.
    pub pid: u32,
    /// Profile the daemon runs under.
    pub profile: String,
}

/// Params of `settings.set`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingsSetParams {
    /// The new settings (sanitized by the daemon).
    pub settings: Settings,
}

/// Result of `settings.set`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsSetResult {
    /// The sanitized settings now in effect.
    pub settings: Settings,
    /// True if the pipeline was restarted.
    pub restarted: bool,
}

/// Params of `hotkey.suspend`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeySuspendParams {
    /// True to unregister the hotkey while the UI captures a new combination.
    pub suspended: bool,
}

/// Params of `clip.save`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipSaveParams {
    /// Seconds to save; `None` saves the configured replay length.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
}

/// Params of `buffer.set_paused`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BufferSetPausedParams {
    /// True to pause buffering.
    pub paused: bool,
}

/// Params of `sound.preview`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoundPreviewParams {
    /// The save sound to play.
    pub kind: SaveSoundKind,
}

/// Params of `events.subscribe`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubscribeParams {
    /// Topics to receive (replaces the previous subscription).
    pub topics: Vec<Topic>,
}

/// One entry of `audio.capture_devices`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureDevice {
    /// Endpoint id (stored in `audio.mic.device`).
    pub id: String,
    /// Friendly name.
    pub name: String,
    /// True for the default capture device.
    pub is_default: bool,
}

/// One entry of `audio.render_devices`: an active output device, for the *Output* choice of a
/// track in device mode (D-50).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderDevice {
    /// Render endpoint id (stored in `audio.game.device` / `audio.comms.device`).
    pub id: String,
    /// Friendly name as Windows shows it ("Voice Chat (Elgato Virtual Audio)").
    pub name: String,
    /// True for the Windows default output.
    pub is_default: bool,
}

/// Track an audio session is routed to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionTrack {
    /// Game track.
    Game,
    /// Comms track.
    Comms,
    /// Not recorded.
    #[default]
    None,
}

/// One entry of `audio.sessions`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSession {
    /// Process id.
    pub pid: u32,
    /// Executable name (lower case).
    pub exe: String,
    /// Display name.
    pub name: String,
    /// Where its audio goes.
    pub track: SessionTrack,
}

/// One entry of `displays.list`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayInfo {
    /// Stable display id (stored in `capture.display`).
    pub id: String,
    /// Friendly name.
    pub name: String,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Refresh rate in Hz (may be fractional, such as 59.94).
    pub refresh_hz: f64,
    /// HDR is on.
    pub hdr: bool,
    /// Primary display.
    pub primary: bool,
}

/// One entry of `encoders.list`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EncoderInfo {
    /// Friendly name, such as `NVIDIA H.264 Encoder MFT`.
    pub name: String,
    /// Vendor: `nvidia`, `amd`, `intel` or another lower-case name.
    pub vendor: String,
    /// True for hardware encoders.
    pub hardware: bool,
}

/// Framing errors.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// A message is larger than [`MAX_MESSAGE_BYTES`].
    #[error("message exceeds {MAX_MESSAGE_BYTES} bytes")]
    TooLong,
    /// The message could not be serialized.
    #[error("message could not be serialized: {0}")]
    Serialize(String),
}

/// Appends `msg` as compact JSON plus `\n` to `out`. On error `out` is left unchanged.
/// Compact JSON never contains a raw newline (newlines inside strings are escaped).
pub fn encode_line<T: Serialize + ?Sized>(msg: &T, out: &mut Vec<u8>) -> Result<(), FrameError> {
    let start = out.len();
    if let Err(e) = serde_json::to_writer(&mut *out, msg) {
        out.truncate(start);
        return Err(FrameError::Serialize(e.to_string()));
    }
    if out.len() - start > MAX_MESSAGE_BYTES {
        out.truncate(start);
        return Err(FrameError::TooLong);
    }
    debug_assert!(!out[start..].contains(&b'\n'));
    out.push(b'\n');
    Ok(())
}

/// Appends a request line without building a `Value` for the params.
pub fn encode_request<T: Serialize + ?Sized>(
    id: u64,
    method: &str,
    params: &T,
    out: &mut Vec<u8>,
) -> Result<(), FrameError> {
    encode_line(&RequestRef { id, method, params }, out)
}

/// Appends a successful response line (`{"id":..,"ok":true,"result":..}`).
pub fn encode_response_ok<T: Serialize + ?Sized>(
    id: u64,
    result: &T,
    out: &mut Vec<u8>,
) -> Result<(), FrameError> {
    encode_line(
        &OkRef {
            id,
            ok: true,
            result,
        },
        out,
    )
}

/// Appends a failed response line (`{"id":..,"ok":false,"error":{..}}`).
pub fn encode_response_err(id: u64, error: &IpcError, out: &mut Vec<u8>) -> Result<(), FrameError> {
    encode_line(
        &ErrRef {
            id,
            ok: false,
            error,
        },
        out,
    )
}

/// Appends an event line (`{"event":..,"data":..}`).
pub fn encode_event<T: Serialize + ?Sized>(
    event: &str,
    data: &T,
    out: &mut Vec<u8>,
) -> Result<(), FrameError> {
    encode_line(&EventRef { event, data }, out)
}

/// Splits a byte stream into lines.
///
/// Feed bytes with [`push`](LineDecoder::push) and take complete lines with
/// [`next_line`](LineDecoder::next_line) until it returns `Ok(None)`. Lines are returned without
/// the `\n` or `\r\n` terminator; empty lines are skipped. Once a line exceeds
/// [`MAX_MESSAGE_BYTES`] the decoder fails with [`FrameError::TooLong`] and stays failed (the
/// connection should be dropped). The internal buffer is reused, so steady-state decoding does
/// not allocate.
#[derive(Debug, Default)]
pub struct LineDecoder {
    buf: Vec<u8>,
    /// Start of the first unconsumed byte.
    start: usize,
    /// Bytes before this offset (and at or after `start`) contain no `\n`.
    scanned: usize,
    failed: bool,
}

impl LineDecoder {
    /// An empty decoder.
    pub fn new() -> LineDecoder {
        LineDecoder::default()
    }

    /// An empty decoder with `capacity` bytes preallocated.
    pub fn with_capacity(capacity: usize) -> LineDecoder {
        LineDecoder {
            buf: Vec::with_capacity(capacity),
            ..LineDecoder::default()
        }
    }

    /// True once the decoder has failed.
    pub fn is_failed(&self) -> bool {
        self.failed
    }

    /// Appends received bytes. Ignored once the decoder has failed.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.failed {
            return;
        }
        if self.start > 0 {
            // Drop consumed bytes; this only moves the incomplete tail, never reallocates.
            let len = self.buf.len();
            self.buf.copy_within(self.start..len, 0);
            self.buf.truncate(len - self.start);
            self.scanned -= self.start;
            self.start = 0;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// Returns the next complete line, `Ok(None)` if more bytes are needed, or
    /// `Err(FrameError::TooLong)` once a line exceeds the limit.
    pub fn next_line(&mut self) -> Result<Option<&[u8]>, FrameError> {
        if self.failed {
            return Err(FrameError::TooLong);
        }
        loop {
            let Some(pos) = self.buf[self.scanned..].iter().position(|&b| b == b'\n') else {
                self.scanned = self.buf.len();
                // An incomplete line may still end in '\r' before its '\n'.
                if self.buf.len() - self.start > MAX_MESSAGE_BYTES + 1 {
                    return self.fail();
                }
                return Ok(None);
            };
            let nl = self.scanned + pos;
            let line_start = self.start;
            let mut line_end = nl;
            if line_end > line_start && self.buf[line_end - 1] == b'\r' {
                line_end -= 1;
            }
            self.start = nl + 1;
            self.scanned = self.start;
            if line_end - line_start > MAX_MESSAGE_BYTES {
                return self.fail();
            }
            if line_end > line_start {
                return Ok(Some(&self.buf[line_start..line_end]));
            }
        }
    }

    fn fail(&mut self) -> Result<Option<&[u8]>, FrameError> {
        self.failed = true;
        self.buf = Vec::new();
        self.start = 0;
        self.scanned = 0;
        Err(FrameError::TooLong)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::{Meters, RecorderStatus};
    use serde_json::json;

    fn lines(dec: &mut LineDecoder) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while let Some(l) = dec.next_line().unwrap() {
            out.push(l.to_vec());
        }
        out
    }

    #[test]
    fn request_round_trip() {
        let line = br#"{"id": 7, "method": "status.get", "params": {}}"#;
        let r = Request::parse(line).unwrap();
        assert_eq!(r, Request::new(7, method::STATUS_GET, json!({})));
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            json!({"id": 7, "method": "status.get", "params": {}})
        );
        // params defaults to {}.
        let r = Request::parse(br#"{"id":1,"method":"stats.get"}"#).unwrap();
        assert_eq!(r.params, json!({}));
        let r: Request = serde_json::from_str(r#"{"id":1,"method":"stats.get"}"#).unwrap();
        assert_eq!(r.params, json!({}));
        // Typed params.
        let r =
            Request::parse(br#"{"id":2,"method":"clip.save","params":{"seconds":15}}"#).unwrap();
        assert_eq!(
            r.params_as::<ClipSaveParams>().unwrap(),
            ClipSaveParams { seconds: Some(15) }
        );
        assert_eq!(
            Request::new(3, method::CLIP_SAVE, json!({}))
                .params_as::<ClipSaveParams>()
                .unwrap(),
            ClipSaveParams { seconds: None }
        );
        let e = Request::new(3, method::HOTKEY_SUSPEND, json!({}))
            .params_as::<HotkeySuspendParams>()
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::BadRequest);
        // encode_request matches.
        let mut out = Vec::new();
        encode_request(
            9,
            method::BUFFER_SET_PAUSED,
            &BufferSetPausedParams { paused: true },
            &mut out,
        )
        .unwrap();
        assert_eq!(
            out,
            b"{\"id\":9,\"method\":\"buffer.set_paused\",\"params\":{\"paused\":true}}\n"
        );
    }

    #[test]
    fn bad_requests() {
        let e = Request::parse(b"not json").unwrap_err();
        assert_eq!((e.id, e.error.code), (None, ErrorCode::BadRequest));
        let e = Request::parse(br#"{"method":"x"}"#).unwrap_err();
        assert_eq!(e.id, None);
        let e = Request::parse(br#"{"id":-1,"method":"x"}"#).unwrap_err();
        assert_eq!(e.id, None);
        let e = Request::parse(br#"{"id":4,"method":5}"#).unwrap_err();
        assert_eq!(e.id, Some(4));
        assert_eq!(e.error.code, ErrorCode::BadRequest);
    }

    #[test]
    fn response_wire_shapes() {
        let ok = Response::success(7, json!({"state": "buffering"}));
        let v = json!({"id": 7, "ok": true, "result": {"state": "buffering"}});
        assert_eq!(serde_json::to_value(&ok).unwrap(), v);
        assert_eq!(serde_json::from_value::<Response>(v).unwrap(), ok);

        let err = Response::failure(7, IpcError::new(ErrorCode::HotkeyTaken, "taken"));
        let v =
            json!({"id": 7, "ok": false, "error": {"code": "hotkey_taken", "message": "taken"}});
        assert_eq!(serde_json::to_value(&err).unwrap(), v);
        assert_eq!(serde_json::from_value::<Response>(v).unwrap(), err);
        assert_eq!(
            err.result_as::<Empty>().unwrap_err().code,
            ErrorCode::HotkeyTaken
        );

        // Borrowing encoders produce the same bytes.
        let mut a = Vec::new();
        let mut b = Vec::new();
        encode_line(&ok, &mut a).unwrap();
        encode_response_ok(7, &json!({"state": "buffering"}), &mut b).unwrap();
        assert_eq!(a, b);
        a.clear();
        b.clear();
        encode_line(&err, &mut a).unwrap();
        encode_response_err(7, err.result.as_ref().unwrap_err(), &mut b).unwrap();
        assert_eq!(a, b);

        // Typed result.
        let mut out = Vec::new();
        encode_response_ok(1, &RecorderStatus::default(), &mut out).unwrap();
        let ServerMessage::Response(r) = ServerMessage::parse(&out[..out.len() - 1]).unwrap()
        else {
            panic!("not a response")
        };
        assert_eq!(
            r.result_as::<RecorderStatus>().unwrap(),
            RecorderStatus::default()
        );
        let ok_empty = Response::success(2, json!({}));
        assert_eq!(ok_empty.result_as::<Empty>().unwrap(), Empty {});
        assert_eq!(serde_json::to_string(&Empty {}).unwrap(), "{}");
    }

    #[test]
    fn event_wire_shape() {
        let mut out = Vec::new();
        encode_event(event::METERS, &Meters::default(), &mut out).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(
            v,
            json!({"event": "meters", "data": {"game": [-120.0, -120.0],
                   "comms": [-120.0, -120.0], "mic": [-120.0, -120.0]}})
        );
        let ServerMessage::Event(e) = ServerMessage::parse(&out[..out.len() - 1]).unwrap() else {
            panic!("not an event")
        };
        assert_eq!(e.event, "meters");
        assert_eq!(e.data_as::<Meters>().unwrap(), Meters::default());
        let ev = Event {
            event: event::CLIP_SAVED.into(),
            data: json!({"path": "x"}),
        };
        assert_eq!(
            serde_json::to_value(&ev).unwrap(),
            json!({"event": "clip.saved", "data": {"path": "x"}})
        );
    }

    #[test]
    fn server_message_parse() {
        assert!(matches!(
            ServerMessage::parse(br#"{"id":1,"ok":true,"result":null}"#),
            Ok(ServerMessage::Response(Response {
                id: 1,
                result: Ok(Value::Null)
            }))
        ));
        assert!(matches!(
            ServerMessage::parse(br#"{"event":"status","data":{}}"#),
            Ok(ServerMessage::Event(_))
        ));
        assert!(ServerMessage::parse(br#"{"x":1}"#).is_err());
        assert!(ServerMessage::parse(b"[").is_err());
    }

    #[test]
    fn unknown_error_code() {
        let r = ServerMessage::parse(
            br#"{"id":3,"ok":false,"error":{"code":"brand_new_code","message":"m"}}"#,
        )
        .unwrap();
        let ServerMessage::Response(r) = r else {
            panic!()
        };
        assert_eq!(
            r.result.unwrap_err(),
            IpcError::new(ErrorCode::Internal, "m")
        );
        for c in ErrorCode::ALL {
            let v = serde_json::to_value(c).unwrap();
            assert_eq!(v, json!(c.as_str()));
            assert_eq!(serde_json::from_value::<ErrorCode>(v).unwrap(), c);
        }
        let names: Vec<_> = ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(
            names,
            [
                "bad_request",
                "unknown_method",
                "not_buffering",
                "buffer_empty",
                "save_in_progress",
                "save_failed",
                "hotkey_taken",
                "invalid_settings",
                "no_encoder",
                "encoder_failed",
                "capture_failed",
                "no_keyframes",
                "video_stalled",
                "internal"
            ]
        );
    }

    #[test]
    fn typed_payloads() {
        let s: Vec<AudioSession> = serde_json::from_value(json!([
            {"pid": 1, "exe": "cs2.exe", "name": "Counter-Strike 2", "track": "game"},
            {"pid": 2, "exe": "discord.exe", "name": "Discord", "track": "comms"},
            {"pid": 3, "exe": "x.exe", "name": "X", "track": "none"}
        ]))
        .unwrap();
        assert_eq!(s[2].track, SessionTrack::None);
        let p: SubscribeParams =
            serde_json::from_value(json!({"topics": ["status", "stats", "meters", "clips"]}))
                .unwrap();
        assert_eq!(
            p.topics,
            [Topic::Status, Topic::Stats, Topic::Meters, Topic::Clips]
        );
        let d: DisplayInfo = serde_json::from_value(json!({"id": "a", "name": "DELL",
            "width": 2560, "height": 1440, "refresh_hz": 143.98, "hdr": true, "primary": true}))
        .unwrap();
        assert_eq!(d.height, 1440);
        let h = HelloResult {
            daemon_version: "0.1.0".into(),
            protocol: PROTOCOL_VERSION,
            pid: 4,
            profile: "dev".into(),
        };
        assert_eq!(
            serde_json::to_value(&h).unwrap(),
            json!({"daemon_version": "0.1.0", "protocol": 1, "pid": 4, "profile": "dev"})
        );
        assert_eq!(
            serde_json::to_value(ClipSaveParams::default()).unwrap(),
            json!({})
        );
        let set: SettingsSetParams = serde_json::from_value(json!({"settings": {}})).unwrap();
        assert_eq!(set.settings, Settings::default());
        assert_eq!(method::ALL.len(), 17);
        assert!(method::ALL.contains(&method::SOUND_PREVIEW));
        let p: SoundPreviewParams = serde_json::from_value(json!({"kind": "bloop"})).unwrap();
        assert_eq!(p.kind, SaveSoundKind::Bloop);
        assert_eq!(serde_json::to_value(p).unwrap(), json!({"kind": "bloop"}));
        assert!(method::ALL.contains(&"recorder.restart"));
    }

    #[test]
    fn render_devices_payload() {
        assert_eq!(method::AUDIO_RENDER_DEVICES, "audio.render_devices");
        assert!(method::ALL.contains(&method::AUDIO_RENDER_DEVICES));
        let d = RenderDevice {
            id: "{0.0.0.00000000}.{chat}".into(),
            name: "Voice Chat (Elgato Virtual Audio)".into(),
            is_default: false,
        };
        let v = serde_json::to_value(vec![d.clone()]).unwrap();
        assert_eq!(
            v,
            json!([{"id": "{0.0.0.00000000}.{chat}",
                    "name": "Voice Chat (Elgato Virtual Audio)", "is_default": false}])
        );
        let back: Vec<RenderDevice> = serde_json::from_value(v).unwrap();
        assert_eq!(back, [d]);
        // Same shape as audio.capture_devices; missing fields default.
        let r: RenderDevice = serde_json::from_value(json!({"id": "x"})).unwrap();
        assert_eq!((r.name.as_str(), r.is_default), ("", false));
    }

    #[test]
    fn decoder_every_split() {
        let msgs = [
            r#"{"id":1,"method":"status.get","params":{}}"#,
            r#"{"event":"meters","data":{"text":"héllo"}}"#,
            r#"{"id":2,"ok":true,"result":{}}"#,
        ];
        let mut stream = Vec::new();
        for m in &msgs {
            stream.extend_from_slice(m.as_bytes());
            stream.push(b'\n');
        }
        for split in 0..=stream.len() {
            let mut dec = LineDecoder::new();
            let mut got = Vec::new();
            dec.push(&stream[..split]);
            got.extend(lines(&mut dec));
            dec.push(&stream[split..]);
            got.extend(lines(&mut dec));
            assert_eq!(got.len(), 3, "split {split}");
            for (g, m) in got.iter().zip(msgs) {
                assert_eq!(g, m.as_bytes());
            }
        }
        // Byte at a time.
        let mut dec = LineDecoder::new();
        let mut got = Vec::new();
        for b in &stream {
            dec.push(std::slice::from_ref(b));
            got.extend(lines(&mut dec));
        }
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn decoder_multi_crlf_empty() {
        let mut dec = LineDecoder::new();
        dec.push(b"a\r\n\nb\n\r\nc\r");
        assert_eq!(lines(&mut dec), vec![b"a".to_vec(), b"b".to_vec()]);
        dec.push(b"\nd");
        assert_eq!(lines(&mut dec), vec![b"c".to_vec()]);
        dec.push(b"\n");
        assert_eq!(lines(&mut dec), vec![b"d".to_vec()]);
        assert_eq!(dec.next_line().unwrap(), None);
    }

    #[test]
    fn decoder_steady_state_does_not_reallocate() {
        let mut dec = LineDecoder::with_capacity(4096);
        let line = b"{\"event\":\"stats\",\"data\":{}}\n";
        dec.push(line);
        lines(&mut dec);
        let cap = dec.buf.capacity();
        let ptr = dec.buf.as_ptr();
        for _ in 0..1000 {
            dec.push(&line[..10]);
            assert!(lines(&mut dec).is_empty());
            dec.push(&line[10..]);
            assert_eq!(lines(&mut dec).len(), 1);
        }
        assert_eq!(dec.buf.capacity(), cap);
        assert_eq!(dec.buf.as_ptr(), ptr);
    }

    #[test]
    fn decoder_too_long() {
        // A complete over-long line.
        let mut dec = LineDecoder::new();
        let mut big = vec![b'x'; MAX_MESSAGE_BYTES + 1];
        big.push(b'\n');
        dec.push(b"ok\n");
        dec.push(&big);
        assert_eq!(dec.next_line().unwrap(), Some(&b"ok"[..]));
        assert_eq!(dec.next_line(), Err(FrameError::TooLong));
        dec.push(b"more\n");
        assert_eq!(dec.next_line(), Err(FrameError::TooLong));
        assert!(dec.is_failed());

        // An incomplete over-long line fails before its terminator arrives.
        let mut dec = LineDecoder::new();
        dec.push(&vec![b'x'; MAX_MESSAGE_BYTES + 2]);
        assert_eq!(dec.next_line(), Err(FrameError::TooLong));

        // Exactly the limit is fine, with or without \r.
        let mut dec = LineDecoder::new();
        let mut max = vec![b'y'; MAX_MESSAGE_BYTES];
        max.extend_from_slice(b"\r\n");
        dec.push(&max);
        assert_eq!(
            dec.next_line().unwrap().map(<[u8]>::len),
            Some(MAX_MESSAGE_BYTES)
        );
    }

    #[test]
    fn encode_line_limits() {
        let mut out = b"prefix".to_vec();
        let big = "x".repeat(MAX_MESSAGE_BYTES);
        assert_eq!(encode_line(&big, &mut out), Err(FrameError::TooLong));
        assert_eq!(out, b"prefix");
        let fits = "x".repeat(MAX_MESSAGE_BYTES - 2);
        encode_line(&fits, &mut out).unwrap();
        assert_eq!(out.len(), 6 + MAX_MESSAGE_BYTES + 1);
        // Newlines in strings are escaped.
        let mut out = Vec::new();
        encode_line(&json!({"m": "a\nb"}), &mut out).unwrap();
        assert_eq!(out, b"{\"m\":\"a\\nb\"}\n");
    }
}
