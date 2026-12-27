//! Wire format for out-of-process clients (named pipe on Windows, Unix domain socket elsewhere).
//! Newline-delimited JSON: one [`ClientMessage`] or [`ServerMessage`] per line, capped at
//! [`MAX_FRAME_BYTES`].

use crate::{ApiError, Command, Event, Query, Response};
use serde::{Deserialize, Serialize};

/// Local endpoint used by the runtime and the CLI: a named pipe path on Windows, elsewhere the
/// name `zerorgb_pipe` turns into a Unix socket path (`$XDG_RUNTIME_DIR/zerorgb.sock`).
#[cfg(windows)]
pub const PIPE_NAME: &str = r"\\.\pipe\zerorgb";
#[cfg(not(windows))]
pub const PIPE_NAME: &str = "zerorgb";

/// Bumped on breaking wire changes.
pub const WIRE_VERSION: u32 = 2;

/// Maximum size in bytes of a single newline-delimited JSON frame (64 MiB).
pub const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// Opaque service-level event frame emitted after `SubscribeAppEvents`.
/// Matches the `{ "event": "...", "data": ... }` JSON shape produced by `zerorgb_service::AppEvent`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppEventFrame {
    pub event: String,
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientMessage {
    /// Client-chosen correlation id, echoed in the reply.
    pub id: u64,
    pub body: ClientBody,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum ClientBody {
    Hello {
        wire_version: u32,
        client: String,
    },
    Execute(Command),
    Query(Query),
    /// After this, the server streams `ServerMessage::Event` lines on this connection.
    Subscribe,
    /// Invoke a daemon RPC method with JSON parameters; replies with `CallResult` or `Error`.
    Call {
        method: String,
        #[serde(default)]
        params: serde_json::Value,
    },
    /// After this, the server streams `ServerMessage::AppEvent` lines on this connection.
    SubscribeAppEvents,
    /// Ask the server to signal its owner to shut down cleanly after acknowledging with `Ok`.
    Shutdown,
}

// Short-lived per-line messages; boxing `Event` would only complicate adapters.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum ServerMessage {
    Hello {
        wire_version: u32,
        server_version: String,
    },
    Ok {
        id: u64,
    },
    Response {
        id: u64,
        response: Response,
    },
    CallResult {
        id: u64,
        value: serde_json::Value,
    },
    Error {
        id: u64,
        error: ApiError,
    },
    Event(Event),
    AppEvent(AppEventFrame),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorCode;
    use serde_json::json;

    #[test]
    fn wire_v2_messages_round_trip_json() {
        assert_eq!(WIRE_VERSION, 2);
        assert_eq!(MAX_FRAME_BYTES, 64 * 1024 * 1024);

        let call = ClientMessage {
            id: 7,
            body: ClientBody::Call {
                method: "profile_list".into(),
                params: json!({ "include_empty": true }),
            },
        };
        let encoded = serde_json::to_string(&call).unwrap();
        assert_eq!(
            serde_json::from_str::<ClientMessage>(&encoded).unwrap(),
            call
        );

        let default_params: ClientMessage = serde_json::from_str(
            r#"{"id":8,"body":{"type":"call","payload":{"method":"get_http_api"}}}"#,
        )
        .unwrap();
        assert_eq!(
            default_params.body,
            ClientBody::Call {
                method: "get_http_api".into(),
                params: serde_json::Value::Null,
            }
        );

        for body in [ClientBody::SubscribeAppEvents, ClientBody::Shutdown] {
            let msg = ClientMessage { id: 9, body };
            let raw = serde_json::to_string(&msg).unwrap();
            assert_eq!(serde_json::from_str::<ClientMessage>(&raw).unwrap(), msg);
        }

        let call_result = ServerMessage::CallResult {
            id: 7,
            value: json!([{ "id": "p1", "name": "Night" }]),
        };
        let raw = serde_json::to_string(&call_result).unwrap();
        assert_eq!(
            serde_json::from_str::<ServerMessage>(&raw).unwrap(),
            call_result
        );

        let app_event = ServerMessage::AppEvent(AppEventFrame {
            event: "profiles_changed".into(),
            data: json!({ "active": "p1", "profiles": [] }),
        });
        let raw = serde_json::to_string(&app_event).unwrap();
        assert_eq!(
            serde_json::from_str::<ServerMessage>(&raw).unwrap(),
            app_event
        );

        let err = ServerMessage::Error {
            id: 10,
            error: ApiError::with_key(ErrorCode::NotFound, "errors.profile.notFound", "missing")
                .with_param("id", "p1"),
        };
        let raw = serde_json::to_string(&err).unwrap();
        assert_eq!(serde_json::from_str::<ServerMessage>(&raw).unwrap(), err);
    }
}
