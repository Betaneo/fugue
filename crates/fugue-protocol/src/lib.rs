use std::path::PathBuf;

use serde::{Deserialize, Serialize};

mod bytes;
mod escapes;
pub use escapes::{EscapeError, decode_escapes};

pub const PROTOCOL_VERSION: u32 = 2;

pub const ENV_SOCKET: &str = "FUGUE_SOCKET";
pub const ENV_TERMINAL_ID: &str = "FUGUE_TERMINAL_ID";
pub const ENV_TERMINAL_NAME: &str = "FUGUE_TERMINAL_NAME";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(flatten)]
    pub call: Call,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Call {
    Hello,
    List,
    Spawn(SpawnParams),
    Check(CheckParams),
    Send(SendParams),
    Kill(Target),
    Attach(Target),
    Detach(Target),
    Resize(ResizeParams),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpawnParams {
    pub name: String,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub size: Option<TermSize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckParams {
    pub target: String,
    #[serde(default)]
    pub lines: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SendParams {
    pub target: String,
    #[serde(with = "bytes::base64")]
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResizeParams {
    pub target: String,
    pub size: TermSize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSize {
    pub rows: u16,
    pub cols: u16,
}

impl Default for TermSize {
    fn default() -> Self {
        Self {
            rows: 40,
            cols: 120,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol_version: u32,
    pub daemon_version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalInfo {
    pub id: String,
    pub name: String,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub status: TerminalStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TerminalStatus {
    Running,
    Exited { code: Option<u32> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub rows: u16,
    pub cols: u16,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attached {
    pub info: TerminalInfo,
    pub size: TermSize,
    #[serde(with = "bytes::base64")]
    pub snapshot: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub terminal: String,
    #[serde(flatten)]
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum EventKind {
    Output {
        #[serde(with = "bytes::base64")]
        data: Vec<u8>,
    },
    Exited {
        code: Option<u32>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServerMessage {
    Response(Response),
    Event(Event),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    #[serde(flatten)]
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Result(serde_json::Value),
    Error(ErrorBody),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    NotFound,
    SpawnFailed,
    Io,
    Internal,
}

pub fn default_socket_path() -> PathBuf {
    let dir = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(runtime) if !runtime.is_empty() => PathBuf::from(runtime).join("fugue"),
        // safety: getuid has no preconditions and cannot fail
        _ => std::env::temp_dir().join(format!("fugue-{}", unsafe { libc::getuid() })),
    };
    dir.join("fugue.sock")
}

pub fn socket_path_from_env() -> PathBuf {
    std::env::var_os(ENV_SOCKET)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_socket_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_wire_shape() {
        let req = Request {
            id: 7,
            call: Call::Check(CheckParams {
                target: "Bach".into(),
                lines: Some(5),
            }),
        };
        let v = serde_json::to_value(&req).unwrap();
        assert_eq!(
            v,
            json!({"id": 7, "method": "check", "params": {"target": "Bach", "lines": 5}})
        );
        assert_eq!(serde_json::from_value::<Request>(v).unwrap(), req);
    }

    #[test]
    fn unit_call_has_no_params() {
        let v = serde_json::to_value(Request {
            id: 1,
            call: Call::List,
        })
        .unwrap();
        assert_eq!(v, json!({"id": 1, "method": "list"}));
    }

    #[test]
    fn response_wire_shape() {
        let ok = Response {
            id: 1,
            outcome: Outcome::Result(json!(null)),
        };
        assert_eq!(
            serde_json::to_value(&ok).unwrap(),
            json!({"id": 1, "result": null})
        );

        let err = Response {
            id: 2,
            outcome: Outcome::Error(ErrorBody {
                code: ErrorCode::NotFound,
                message: "no terminal named X".into(),
            }),
        };
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(
            v,
            json!({"id": 2, "error": {"code": "not_found", "message": "no terminal named X"}})
        );
        assert_eq!(serde_json::from_value::<Response>(v).unwrap(), err);
    }

    #[test]
    fn bytes_travel_as_base64() {
        let call = Call::Send(SendParams {
            target: "a".into(),
            data: vec![0x1b, b'[', b'A'],
        });
        let v = serde_json::to_value(&call).unwrap();
        assert_eq!(
            v,
            json!({"method": "send", "params": {"target": "a", "data": "G1tB"}})
        );
        assert_eq!(serde_json::from_value::<Call>(v).unwrap(), call);
    }

    #[test]
    fn server_messages_are_told_apart() {
        let event: ServerMessage =
            serde_json::from_value(json!({"terminal": "t1", "event": "output", "data": "aGk="}))
                .unwrap();
        assert_eq!(
            event,
            ServerMessage::Event(Event {
                terminal: "t1".into(),
                kind: EventKind::Output {
                    data: b"hi".to_vec()
                }
            })
        );
        let exited: ServerMessage =
            serde_json::from_value(json!({"terminal": "t1", "event": "exited", "code": 0}))
                .unwrap();
        assert!(matches!(
            exited,
            ServerMessage::Event(Event {
                kind: EventKind::Exited { code: Some(0) },
                ..
            })
        ));
        let response: ServerMessage =
            serde_json::from_value(json!({"id": 3, "result": null})).unwrap();
        assert!(matches!(
            response,
            ServerMessage::Response(Response { id: 3, .. })
        ));
    }

    #[test]
    fn spawn_params_defaults() {
        let call: Call =
            serde_json::from_value(json!({"method": "spawn", "params": {"name": "a"}})).unwrap();
        assert_eq!(
            call,
            Call::Spawn(SpawnParams {
                name: "a".into(),
                command: vec![],
                cwd: None,
                size: None
            })
        );
    }
}
