use std::path::PathBuf;

use serde::{Deserialize, Serialize};

mod bytes;
mod escapes;
pub use escapes::{EscapeError, decode_escapes};

pub const PROTOCOL_VERSION: u32 = 5;

pub const ENV_SOCKET: &str = "FUGUE_SOCKET";
pub const ENV_TERMINAL_ID: &str = "FUGUE_TERMINAL_ID";
pub const ENV_TERMINAL_NAME: &str = "FUGUE_TERMINAL_NAME";
pub const ENV_ROLE: &str = "FUGUE_ROLE";
pub const ENV_ROLE_FILE: &str = "FUGUE_ROLE_FILE";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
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
    Peers,
    Connections,
    Connect(Link),
    Disconnect(Link),
    SetConductor(ConductorParams),
    Ask(AskParams),
    Roles,
    RoleShow(RoleName),
    RoleCreate(RoleParams),
    RoleWrite(RoleParams),
    RoleEdit(RoleEditParams),
    RoleDelete(RoleDeleteParams),
    RoleAssign(RoleAssignParams),
    Notes,
    Stacks,
    NoteCreate(NoteCreateParams),
    NoteImport(NoteImportParams),
    NoteRead(NoteReadParams),
    NoteWrite(NoteWriteParams),
    NoteEdit(NoteEditParams),
    NoteStyle(NoteStyleParams),
    NoteStack(NoteStackParams),
    NoteUnstack(NoteName),
    NoteDelete(NoteDeleteParams),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteName {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteCreateParams {
    #[serde(default)]
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteImportParams {
    pub path: PathBuf,
    #[serde(default)]
    pub copy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteReadParams {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteWriteParams {
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteEditParams {
    pub name: String,
    pub old: String,
    pub new: String,
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteStyleParams {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteStackParams {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteDeleteParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteInfo {
    pub id: String,
    pub name: String,
    pub color: String,
    pub fixed_name: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_file: Option<PathBuf>,
    pub updated_at: u64,
    pub updated_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StackInfo {
    pub id: String,
    pub name: String,
    pub note_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteText {
    pub note: NoteInfo,
    pub content: String,
    pub numbered: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleName {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleParams {
    pub name: String,
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleEditParams {
    pub name: String,
    pub old: String,
    pub new: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleDeleteParams {
    pub name: String,
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleAssignParams {
    pub target: String,
    pub role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleInfo {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub a: String,
    pub b: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConductorParams {
    pub target: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AskParams {
    pub target: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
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
    #[serde(default)]
    pub is_conductor: bool,
    #[serde(default)]
    pub role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Peers {
    pub you: TerminalInfo,
    pub reachable: Vec<TerminalInfo>,
    #[serde(default)]
    pub notes: Vec<NoteInfo>,
    #[serde(default)]
    pub stacks: Vec<StackInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Connection {
    pub a: String,
    pub b: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub name: String,
    pub answer: String,
    pub screen: String,
    pub elapsed_ms: u64,
    pub timed_out: bool,
    pub exited: bool,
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
    Replaced,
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
    NotConnected,
    NotConductor,
    Locked,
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
            caller: None,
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
            caller: None,
            call: Call::List,
        })
        .unwrap();
        assert_eq!(v, json!({"id": 1, "method": "list"}));
    }

    #[test]
    fn caller_travels_beside_the_call() {
        let req = Request {
            id: 4,
            caller: Some("t1".into()),
            call: Call::Ask(AskParams {
                target: "Bach".into(),
                prompt: "hi".into(),
                quiet_ms: None,
                timeout_ms: Some(1000),
            }),
        };
        let v = serde_json::to_value(&req).unwrap();
        assert_eq!(
            v,
            json!({"id": 4, "caller": "t1", "method": "ask",
                   "params": {"target": "Bach", "prompt": "hi", "timeout_ms": 1000}})
        );
        assert_eq!(serde_json::from_value::<Request>(v).unwrap(), req);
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
                size: None,
                role: None,
            })
        );
    }

    #[test]
    fn note_calls_round_trip_on_protocol_v5() {
        assert_eq!(PROTOCOL_VERSION, 5);
        let call = Call::NoteEdit(NoteEditParams {
            name: "brief".into(),
            old: "a".into(),
            new: "b".into(),
            all: true,
        });
        let v = serde_json::to_value(&call).unwrap();
        assert_eq!(
            v,
            json!({"method": "note_edit", "params": {"name": "brief", "old": "a", "new": "b", "all": true}})
        );
        assert_eq!(serde_json::from_value::<Call>(v).unwrap(), call);
    }
}
