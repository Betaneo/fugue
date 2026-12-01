use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fugue_protocol::{
    Call, CheckParams, ENV_SOCKET, ENV_TERMINAL_ID, ENV_TERMINAL_NAME, ErrorBody, ErrorCode, Hello,
    PROTOCOL_VERSION, ResizeParams, SendParams, SpawnParams, Target,
};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::store::{Store, TerminalRecord};
use crate::terminal::{Snapshot, SpawnSpec, TermEvent, Terminal};

pub struct Daemon {
    socket_path: PathBuf,
    cli_dir: Option<PathBuf>,
    store: Mutex<Store>,
    terminals: Mutex<Vec<Arc<Terminal>>>,
}

type CallResult = Result<Value, ErrorBody>;

fn error_body(code: ErrorCode, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code,
        message: message.into(),
    }
}

fn expand_home(path: PathBuf) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match (path.strip_prefix("~"), home) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path,
    }
}

fn encode_result<T: serde::Serialize>(v: T) -> CallResult {
    serde_json::to_value(v).map_err(|e| error_body(ErrorCode::Internal, e.to_string()))
}

impl Daemon {
    pub fn new(socket_path: PathBuf, cli_dir: Option<PathBuf>, store: Store) -> Self {
        Self {
            socket_path,
            cli_dir,
            store: Mutex::new(store),
            terminals: Mutex::new(Vec::new()),
        }
    }

    pub fn handle(&self, call: Call) -> CallResult {
        match call {
            Call::Hello => encode_result(Hello {
                protocol_version: PROTOCOL_VERSION,
                daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
            }),
            Call::List => {
                let infos: Vec<_> = self
                    .terminals
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|t| t.info())
                    .collect();
                encode_result(infos)
            }
            Call::Spawn(p) => self.spawn(p),
            Call::Check(CheckParams { target, lines }) => {
                encode_result(self.find_terminal(&target)?.screen(lines))
            }
            Call::Send(SendParams { target, data }) => {
                self.find_terminal(&target)?
                    .write(&data)
                    .map_err(|e| error_body(ErrorCode::Io, e.to_string()))?;
                Ok(Value::Null)
            }
            Call::Kill(Target { target }) => self.kill(&target),
            Call::Resize(ResizeParams { target, size }) => {
                if size.rows == 0 || size.cols == 0 {
                    return Err(error_body(
                        ErrorCode::BadRequest,
                        "size must be at least 1x1",
                    ));
                }
                self.find_terminal(&target)?
                    .resize(size)
                    .map_err(|e| error_body(ErrorCode::Io, e.to_string()))?;
                Ok(Value::Null)
            }
            Call::Attach(_) | Call::Detach(_) => Err(error_body(
                ErrorCode::BadRequest,
                "attach and detach need a streaming connection",
            )),
        }
    }

    pub fn attach(
        &self,
        target: &str,
    ) -> Result<(Arc<Terminal>, Snapshot, broadcast::Receiver<TermEvent>), ErrorBody> {
        let term = self.find_terminal(target)?;
        let (snapshot, events) = term.subscribe();
        Ok((term, snapshot, events))
    }

    pub fn find_terminal(&self, target: &str) -> Result<Arc<Terminal>, ErrorBody> {
        let terms = self.terminals.lock().unwrap();
        terms
            .iter()
            .find(|t| t.id == target)
            .or_else(|| terms.iter().find(|t| t.name == target))
            .cloned()
            .ok_or_else(|| {
                error_body(
                    ErrorCode::NotFound,
                    format!("no terminal named or with id `{target}`"),
                )
            })
    }

    fn unique_name(terms: &[Arc<Terminal>], name: &str) -> String {
        let taken = |n: &str| terms.iter().any(|t| t.name == n);
        if !taken(name) {
            return name.to_owned();
        }
        (2..)
            .map(|i| format!("{name} ({i})"))
            .find(|n| !taken(n))
            .expect("infinite range")
    }

    fn spawn(&self, p: SpawnParams) -> CallResult {
        let name = p.name.trim();
        if name.is_empty() {
            return Err(error_body(
                ErrorCode::BadRequest,
                "terminal name must not be empty",
            ));
        }
        let cwd = match p.cwd.map(expand_home) {
            Some(dir) if dir.is_dir() => dir,
            Some(dir) => {
                return Err(error_body(
                    ErrorCode::BadRequest,
                    format!("cwd `{}` is not a directory", dir.display()),
                ));
            }
            None => {
                std::env::current_dir().map_err(|e| error_body(ErrorCode::Io, e.to_string()))?
            }
        };

        // held across naming and insertion so concurrent spawns never share a name
        let mut terms = self.terminals.lock().unwrap();
        let name = Self::unique_name(&terms, name);
        let id = uuid::Uuid::new_v4().to_string();

        let mut env = vec![
            (
                ENV_SOCKET.to_owned(),
                self.socket_path.to_string_lossy().into_owned(),
            ),
            (ENV_TERMINAL_ID.to_owned(), id.clone()),
            (ENV_TERMINAL_NAME.to_owned(), name.clone()),
        ];
        if let Some(dir) = &self.cli_dir {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut parts = vec![dir.clone()];
            parts.extend(std::env::split_paths(&path));
            if let Ok(joined) = std::env::join_paths(parts) {
                env.push(("PATH".to_owned(), joined.to_string_lossy().into_owned()));
            }
        }

        let term = Terminal::spawn(SpawnSpec {
            id,
            name,
            command: p.command,
            cwd,
            size: p.size.unwrap_or_default(),
            env,
        })
        .map_err(|e| error_body(ErrorCode::SpawnFailed, format!("{e:#}")))?;

        if let Err(e) = self.store.lock().unwrap().insert_terminal(&TerminalRecord {
            id: term.id.clone(),
            name: term.name.clone(),
            command: term.command.clone(),
            cwd: term.cwd.clone(),
        }) {
            tracing::warn!(error = %e, "could not persist terminal");
        }

        let info = term.info();
        terms.push(term);
        tracing::info!(id = %info.id, name = %info.name, "terminal spawned");
        encode_result(info)
    }

    fn kill(&self, target: &str) -> CallResult {
        let term = self.find_terminal(target)?;
        term.kill()
            .map_err(|e| error_body(ErrorCode::Io, e.to_string()))?;
        self.terminals.lock().unwrap().retain(|t| t.id != term.id);
        if let Err(e) = self.store.lock().unwrap().mark_removed(&term.id) {
            tracing::warn!(error = %e, "could not persist terminal removal");
        }
        Ok(Value::Null)
    }

    pub fn shutdown(&self) {
        for t in self.terminals.lock().unwrap().drain(..) {
            let _ = t.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_home_only_touches_a_leading_tilde() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(expand_home("~".into()), home);
        assert_eq!(expand_home("~/dev".into()), home.join("dev"));
        assert_eq!(expand_home("/tmp/~x".into()), PathBuf::from("/tmp/~x"));
        assert_eq!(expand_home("~other".into()), PathBuf::from("~other"));
    }
}
