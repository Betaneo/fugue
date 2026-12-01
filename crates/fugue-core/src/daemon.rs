use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fugue_protocol::{
    Call, CheckParams, ConductorParams, Connection, ENV_SOCKET, ENV_TERMINAL_ID, ENV_TERMINAL_NAME,
    ErrorBody, ErrorCode, Hello, Link, PROTOCOL_VERSION, Peers, ResizeParams, RoleAssignParams,
    RoleDeleteParams, RoleEditParams, RoleInfo, RoleName, RoleParams, SendParams, SpawnParams,
    Target, TermSize, TerminalInfo,
};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::roles::{Role, RoleBook};
use crate::shell::wrap_in_shell;
use crate::store::{Store, TerminalRecord, order_pair};
use crate::terminal::{Snapshot, SpawnSpec, TermEvent, Terminal};

pub struct DaemonConfig {
    pub socket_path: PathBuf,
    pub cli_dir: Option<PathBuf>,
    pub shell: PathBuf,
}

pub struct Daemon {
    socket_path: PathBuf,
    cli_dir: Option<PathBuf>,
    shell: PathBuf,
    store: Mutex<Store>,
    terminals: Mutex<Vec<Arc<Terminal>>>,
    connections: Mutex<BTreeSet<(String, String)>>,
    roles: RoleBook,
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

fn role_error(e: anyhow::Error) -> ErrorBody {
    let message = format!("{e:#}");
    let code = if message.starts_with("no role named") {
        ErrorCode::NotFound
    } else {
        ErrorCode::BadRequest
    };
    error_body(code, message)
}

fn require_conductor_if_agent(caller: Option<&Terminal>) -> Result<(), ErrorBody> {
    caller.map_or(Ok(()), require_conductor)
}

fn require_conductor(caller: &Terminal) -> Result<(), ErrorBody> {
    if caller.is_conductor() {
        return Ok(());
    }
    Err(error_body(
        ErrorCode::NotConductor,
        format!(
            "`{}` is not the conductor; promote it on the canvas to use this command",
            caller.name
        ),
    ))
}

impl Daemon {
    pub fn new(config: DaemonConfig, store: Store, roles: RoleBook) -> Self {
        Self {
            socket_path: config.socket_path,
            cli_dir: config.cli_dir,
            shell: config.shell,
            store: Mutex::new(store),
            terminals: Mutex::new(Vec::new()),
            connections: Mutex::new(BTreeSet::new()),
            roles,
        }
    }

    pub fn restore(&self) -> usize {
        let saved = self.store.lock().unwrap().live_terminals();
        let saved = match saved {
            Ok(saved) => saved,
            Err(e) => {
                tracing::warn!(error = %e, "could not read saved terminals");
                return 0;
            }
        };

        let mut restored = Vec::new();
        for terminal in saved {
            let record = terminal.record;
            if !record.cwd.is_dir() {
                tracing::warn!(name = %record.name, cwd = %record.cwd.display(), "not restoring a terminal whose directory is gone");
                if let Err(e) = self.store.lock().unwrap().mark_removed(&record.id) {
                    tracing::warn!(error = %e, "could not persist terminal removal");
                }
                continue;
            }
            let role = terminal.role.as_deref().and_then(|name| match self.roles.find(name) {
                Ok(role) => Some(role),
                Err(_) => {
                    tracing::warn!(name = %record.name, role = name, "restoring without a role that no longer exists");
                    self.persist_role(&record.id, None);
                    None
                }
            });
            match self.launch(
                record.id.clone(),
                record.name.clone(),
                record.command,
                record.cwd,
                TermSize::default(),
                role.as_ref(),
            ) {
                Ok(term) => {
                    term.set_conductor(terminal.is_conductor);
                    restored.push(term);
                }
                Err(e) => {
                    tracing::warn!(name = %record.name, error = e.message, "could not restore terminal")
                }
            }
        }

        let ids: HashSet<&str> = restored.iter().map(|t| t.id.as_str()).collect();
        let links = self.store.lock().unwrap().connections().unwrap_or_default();
        {
            let mut connections = self.connections.lock().unwrap();
            for (a, b) in links {
                if ids.contains(a.as_str()) && ids.contains(b.as_str()) {
                    connections.insert((a, b));
                } else if let Err(e) = self.store.lock().unwrap().delete_connection(&a, &b) {
                    tracing::warn!(error = %e, "could not drop a stale connection");
                }
            }
        }

        let count = restored.len();
        self.terminals.lock().unwrap().extend(restored);
        count
    }

    pub fn handle(&self, caller: Option<&str>, call: Call) -> CallResult {
        let caller = self.resolve_caller(caller)?;
        let caller = caller.as_deref();
        match call {
            Call::Hello => encode_result(Hello {
                protocol_version: PROTOCOL_VERSION,
                daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
            }),
            Call::List => encode_result(self.infos()),
            Call::Peers => {
                let you = caller.ok_or_else(|| {
                    error_body(
                        ErrorCode::BadRequest,
                        "peers is asked from inside a fugue terminal",
                    )
                })?;
                encode_result(Peers {
                    you: you.info(),
                    reachable: self.reachable_from(&you.id),
                })
            }
            Call::Connections => encode_result(self.connection_list()),
            Call::Spawn(p) => {
                if let Some(c) = caller {
                    require_conductor(c)?;
                }
                let info = self.spawn(p)?;
                if let Some(c) = caller {
                    self.link(&c.id, &info.id);
                }
                encode_result(info)
            }
            Call::Check(CheckParams { target, lines }) => {
                encode_result(self.reach(caller, &target)?.screen(lines))
            }
            Call::Send(SendParams { target, data }) => {
                self.reach(caller, &target)?
                    .write(&data)
                    .map_err(|e| error_body(ErrorCode::Io, e.to_string()))?;
                Ok(Value::Null)
            }
            Call::Kill(Target { target }) => {
                let term = self.find_terminal(&target)?;
                if let Some(c) = caller {
                    require_conductor(c)?;
                    if c.id == term.id {
                        return Err(error_body(
                            ErrorCode::BadRequest,
                            "a conductor cannot dismiss itself",
                        ));
                    }
                }
                self.kill(&term)
            }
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
            Call::Connect(Link { a, b }) => {
                if let Some(c) = caller {
                    require_conductor(c)?;
                }
                let (a, b) = self.find_pair(&a, &b)?;
                self.link(&a.id, &b.id);
                Ok(Value::Null)
            }
            Call::Disconnect(Link { a, b }) => {
                if let Some(c) = caller {
                    require_conductor(c)?;
                }
                let (a, b) = self.find_pair(&a, &b)?;
                self.unlink(&a.id, &b.id);
                Ok(Value::Null)
            }
            Call::SetConductor(ConductorParams { target, enabled }) => {
                if caller.is_some() {
                    return Err(error_body(
                        ErrorCode::NotConductor,
                        "only a person can promote or demote a conductor, from the canvas",
                    ));
                }
                let term = self.find_terminal(&target)?;
                term.set_conductor(enabled);
                if let Err(e) = self.store.lock().unwrap().set_conductor(&term.id, enabled) {
                    tracing::warn!(error = %e, "could not persist conductor flag");
                }
                encode_result(term.info())
            }
            Call::Roles => {
                let roles = self.roles.list().map_err(role_error)?;
                encode_result(roles.iter().map(|r| self.role_info(r)).collect::<Vec<_>>())
            }
            Call::RoleShow(RoleName { name }) => {
                encode_result(self.role_info(&self.roles.find(&name).map_err(role_error)?))
            }
            Call::RoleCreate(RoleParams { name, prompt }) => {
                require_conductor_if_agent(caller)?;
                encode_result(
                    self.role_info(&self.roles.create(&name, &prompt).map_err(role_error)?),
                )
            }
            Call::RoleWrite(RoleParams { name, prompt }) => {
                require_conductor_if_agent(caller)?;
                encode_result(
                    self.role_info(&self.roles.write(&name, &prompt).map_err(role_error)?),
                )
            }
            Call::RoleEdit(RoleEditParams { name, old, new }) => {
                require_conductor_if_agent(caller)?;
                encode_result(
                    self.role_info(&self.roles.edit(&name, &old, &new).map_err(role_error)?),
                )
            }
            Call::RoleDelete(RoleDeleteParams { name, force }) => {
                require_conductor_if_agent(caller)?;
                self.delete_role(&name, force)
            }
            Call::RoleAssign(RoleAssignParams { target, role }) => {
                require_conductor_if_agent(caller)?;
                let term = self.find_terminal(&target)?;
                if caller.is_some_and(|c| c.id == term.id) {
                    return Err(error_body(
                        ErrorCode::BadRequest,
                        "a terminal cannot change its own role; it would restart mid-command",
                    ));
                }
                let role = role
                    .map(|name| self.roles.find(&name).map_err(role_error))
                    .transpose()?;
                encode_result(self.restart_with_role(&term, role)?)
            }
            Call::Attach(_) | Call::Detach(_) | Call::Ask(_) => Err(error_body(
                ErrorCode::BadRequest,
                "attach, detach and ask need a streaming connection",
            )),
        }
    }

    fn resolve_caller(&self, caller: Option<&str>) -> Result<Option<Arc<Terminal>>, ErrorBody> {
        let Some(id) = caller else {
            return Ok(None);
        };
        let terms = self.terminals.lock().unwrap();
        terms
            .iter()
            .find(|t| t.id == id)
            .cloned()
            .map(Some)
            .ok_or_else(|| {
                error_body(
                    ErrorCode::NotFound,
                    format!("your terminal `{id}` is not known to this daemon"),
                )
            })
    }

    pub fn reach(
        &self,
        caller: Option<&Terminal>,
        target: &str,
    ) -> Result<Arc<Terminal>, ErrorBody> {
        let term = self.find_terminal(target)?;
        match caller {
            Some(c) if c.id != term.id && !self.is_linked(&c.id, &term.id) => Err(error_body(
                ErrorCode::NotConnected,
                format!(
                    "no connection to `{}`; connect the terminals first",
                    term.name
                ),
            )),
            _ => Ok(term),
        }
    }

    pub fn reach_for(
        &self,
        caller: Option<&str>,
        target: &str,
    ) -> Result<Arc<Terminal>, ErrorBody> {
        let caller = self.resolve_caller(caller)?;
        self.reach(caller.as_deref(), target)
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

    fn find_pair(&self, a: &str, b: &str) -> Result<(Arc<Terminal>, Arc<Terminal>), ErrorBody> {
        let (a, b) = (self.find_terminal(a)?, self.find_terminal(b)?);
        if a.id == b.id {
            return Err(error_body(
                ErrorCode::BadRequest,
                "a terminal cannot be connected to itself",
            ));
        }
        Ok((a, b))
    }

    fn role_info(&self, role: &Role) -> RoleInfo {
        let used_by = self
            .terminals
            .lock()
            .unwrap()
            .iter()
            .filter(|t| t.role().as_deref() == Some(role.name.as_str()))
            .map(|t| t.name.clone())
            .collect();
        RoleInfo {
            id: role.id.clone(),
            name: role.name.clone(),
            prompt: role.prompt.clone(),
            used_by,
        }
    }

    fn delete_role(&self, name: &str, force: bool) -> CallResult {
        let role = self.roles.find(name).map_err(role_error)?;
        let users: Vec<Arc<Terminal>> = self
            .terminals
            .lock()
            .unwrap()
            .iter()
            .filter(|t| t.role().as_deref() == Some(role.name.as_str()))
            .cloned()
            .collect();
        if !users.is_empty() && !force {
            let names: Vec<&str> = users.iter().map(|t| t.name.as_str()).collect();
            return Err(error_body(
                ErrorCode::BadRequest,
                format!(
                    "role `{}` is used by {}; pass --force to delete it anyway",
                    role.name,
                    names.join(", ")
                ),
            ));
        }
        for term in &users {
            term.clear_role();
            self.roles.clear_run(&term.id);
            self.persist_role(&term.id, None);
        }
        self.roles.delete(&role.name).map_err(role_error)?;
        Ok(Value::Null)
    }

    fn persist_role(&self, id: &str, role: Option<&str>) {
        if let Err(e) = self.store.lock().unwrap().set_role(id, role) {
            tracing::warn!(error = %e, "could not persist role");
        }
    }

    fn restart_with_role(
        &self,
        old: &Arc<Terminal>,
        role: Option<Role>,
    ) -> Result<TerminalInfo, ErrorBody> {
        let size = old.size();
        // held for the whole swap so a client re-attaching on `replaced` finds the new process
        let mut terms = self.terminals.lock().unwrap();
        old.announce_replacement();
        old.kill()
            .map_err(|e| error_body(ErrorCode::Io, e.to_string()))?;
        self.roles.clear_run(&old.id);

        let fresh = self.launch(
            old.id.clone(),
            old.name.clone(),
            old.command.clone(),
            old.cwd.clone(),
            size,
            role.as_ref(),
        )?;
        fresh.set_conductor(old.is_conductor());
        match terms.iter().position(|t| t.id == old.id) {
            Some(index) => terms[index] = Arc::clone(&fresh),
            None => terms.push(Arc::clone(&fresh)),
        }
        self.persist_role(&fresh.id, role.as_ref().map(|r| r.name.as_str()));
        tracing::info!(id = %fresh.id, role = ?fresh.role(), "terminal restarted with a new role");
        Ok(fresh.info())
    }

    fn infos(&self) -> Vec<TerminalInfo> {
        self.terminals
            .lock()
            .unwrap()
            .iter()
            .map(|t| t.info())
            .collect()
    }

    fn is_linked(&self, a: &str, b: &str) -> bool {
        let (a, b) = order_pair(a, b);
        self.connections
            .lock()
            .unwrap()
            .contains(&(a.to_owned(), b.to_owned()))
    }

    fn link(&self, a: &str, b: &str) {
        let (a, b) = order_pair(a, b);
        self.connections
            .lock()
            .unwrap()
            .insert((a.to_owned(), b.to_owned()));
        if let Err(e) = self.store.lock().unwrap().insert_connection(a, b) {
            tracing::warn!(error = %e, "could not persist connection");
        }
    }

    fn unlink(&self, a: &str, b: &str) {
        let (a, b) = order_pair(a, b);
        self.connections
            .lock()
            .unwrap()
            .remove(&(a.to_owned(), b.to_owned()));
        if let Err(e) = self.store.lock().unwrap().delete_connection(a, b) {
            tracing::warn!(error = %e, "could not persist disconnection");
        }
    }

    fn connection_list(&self) -> Vec<Connection> {
        self.connections
            .lock()
            .unwrap()
            .iter()
            .map(|(a, b)| Connection {
                a: a.clone(),
                b: b.clone(),
            })
            .collect()
    }

    fn reachable_from(&self, id: &str) -> Vec<TerminalInfo> {
        self.terminals
            .lock()
            .unwrap()
            .iter()
            .filter(|t| t.id != id && self.is_linked(id, &t.id))
            .map(|t| t.info())
            .collect()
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

    fn spawn(&self, p: SpawnParams) -> Result<TerminalInfo, ErrorBody> {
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

        let role = p
            .role
            .map(|name| self.roles.find(&name).map_err(role_error))
            .transpose()?;
        let term = self.launch(
            id,
            name,
            p.command,
            cwd,
            p.size.unwrap_or_default(),
            role.as_ref(),
        )?;

        if let Err(e) = self.store.lock().unwrap().insert_terminal(&TerminalRecord {
            id: term.id.clone(),
            name: term.name.clone(),
            command: term.command.clone(),
            cwd: term.cwd.clone(),
        }) {
            tracing::warn!(error = %e, "could not persist terminal");
        }
        self.persist_role(&term.id, term.role().as_deref());

        let info = term.info();
        terms.push(term);
        tracing::info!(id = %info.id, name = %info.name, "terminal spawned");
        Ok(info)
    }

    fn launch(
        &self,
        id: String,
        name: String,
        command: Vec<String>,
        cwd: PathBuf,
        size: TermSize,
        role: Option<&Role>,
    ) -> Result<Arc<Terminal>, ErrorBody> {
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

        let (program, workdir) = match role {
            Some(role) => {
                let launch = self
                    .roles
                    .prepare_launch(role, &id, &command, &cwd)
                    .map_err(|e| error_body(ErrorCode::SpawnFailed, format!("{e:#}")))?;
                env.extend(launch.env);
                (launch.program, launch.workdir)
            }
            None => (command.clone(), cwd.clone()),
        };
        let program = wrap_in_shell(&self.shell, &program);
        Terminal::spawn(SpawnSpec {
            id,
            name,
            command,
            cwd,
            program,
            workdir,
            role: role.map(|r| r.name.clone()),
            size,
            env,
        })
        .map_err(|e| error_body(ErrorCode::SpawnFailed, format!("{e:#}")))
    }

    fn kill(&self, term: &Terminal) -> CallResult {
        self.roles.clear_run(&term.id);
        term.kill()
            .map_err(|e| error_body(ErrorCode::Io, e.to_string()))?;
        self.terminals.lock().unwrap().retain(|t| t.id != term.id);
        self.connections
            .lock()
            .unwrap()
            .retain(|(a, b)| *a != term.id && *b != term.id);
        let store = self.store.lock().unwrap();
        if let Err(e) = store
            .mark_removed(&term.id)
            .and_then(|()| store.delete_connections_of(&term.id))
        {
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
