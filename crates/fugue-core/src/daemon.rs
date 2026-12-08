use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use fugue_protocol::{
    Call, CheckParams, ConductorParams, Connection, ENV_SOCKET, ENV_TERMINAL_ID, ENV_TERMINAL_NAME,
    ErrorBody, ErrorCode, Hello, Link, NoteCreateParams, NoteDeleteParams, NoteEditParams,
    NoteImportParams, NoteName, NoteReadParams, NoteStackParams, NoteStyleParams, NoteText,
    NoteWriteParams, PROTOCOL_VERSION, Peers, ResizeParams, RoleAssignParams, RoleDeleteParams,
    RoleEditParams, RoleInfo, RoleName, RoleParams, SendParams, SpawnParams, Target, TermSize,
    TerminalInfo,
};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::notes::{NoteBook, NoteMeta, StackMeta, number_lines};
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
    notes: NoteBook,
}

type CallResult = Result<Value, ErrorBody>;

const MAX_TERM_SIDE: u16 = 1_000;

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

fn note_error(e: anyhow::Error) -> ErrorBody {
    let message = format!("{e:#}");
    let code = if message.starts_with("no note named") || message.starts_with("no stack named") {
        ErrorCode::NotFound
    } else if message.starts_with("note is locked") {
        ErrorCode::Locked
    } else {
        ErrorCode::BadRequest
    };
    error_body(code, message)
}

// the screen allocates rows * cols cells up front, so a huge size could take the whole daemon down
fn check_size(size: TermSize) -> Result<TermSize, ErrorBody> {
    let fits = |n: u16| (1..=MAX_TERM_SIDE).contains(&n);
    if fits(size.rows) && fits(size.cols) {
        return Ok(size);
    }
    Err(error_body(
        ErrorCode::BadRequest,
        format!(
            "size {}x{} is out of range; rows and columns go from 1 to {MAX_TERM_SIDE}",
            size.rows, size.cols
        ),
    ))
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
    pub fn new(config: DaemonConfig, store: Store, roles: RoleBook, notes: NoteBook) -> Self {
        Self {
            socket_path: config.socket_path,
            cli_dir: config.cli_dir,
            shell: config.shell,
            store: Mutex::new(store),
            terminals: Mutex::new(Vec::new()),
            connections: Mutex::new(BTreeSet::new()),
            roles,
            notes,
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

        // a terminal that is not launched now (its directory is missing, say) keeps its record and connections for next time
        let mut known: HashSet<String> = saved.iter().map(|t| t.record.id.clone()).collect();
        let mut restored = Vec::new();
        for terminal in saved {
            let record = terminal.record;
            if !record.cwd.is_dir() {
                tracing::warn!(name = %record.name, cwd = %record.cwd.display(), "not restoring a terminal whose directory is missing; it comes back once the directory does");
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

        let mut ids: HashSet<String> = restored.iter().map(|t| t.id.clone()).collect();
        if let Ok(notes) = self.notes.list() {
            ids.extend(notes.into_iter().map(|n| n.id));
        }
        if let Ok(stacks) = self.notes.stacks() {
            ids.extend(stacks.into_iter().map(|s| s.id));
        }
        known.extend(ids.iter().cloned());
        let links = self.store.lock().unwrap().connections().unwrap_or_default();
        {
            let mut connections = self.connections.lock().unwrap();
            for (a, b) in links {
                if ids.contains(&a) && ids.contains(&b) {
                    connections.insert((a, b));
                } else if !(known.contains(&a) && known.contains(&b))
                    && let Err(e) = self.store.lock().unwrap().delete_connection(&a, &b)
                {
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
                let (note_ids, _) = self.reachable_notes_and_stacks(&you.id);
                let notes = self
                    .notes
                    .list()
                    .map_err(note_error)?
                    .into_iter()
                    .filter(|n| note_ids.contains(&n.id))
                    .collect::<Vec<_>>();
                let notes = self.notes.infos(&notes).map_err(note_error)?;
                let stacks = self
                    .notes
                    .stack_infos(Some(&note_ids))
                    .map_err(note_error)?;
                encode_result(Peers {
                    you: you.info(),
                    reachable: self.reachable_from(&you.id),
                    notes,
                    stacks,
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
                self.reach(caller, &target)?
                    .resize(check_size(size)?)
                    .map_err(|e| error_body(ErrorCode::Io, e.to_string()))?;
                Ok(Value::Null)
            }
            Call::Connect(Link { a, b }) => {
                if let Some(c) = caller {
                    require_conductor(c)?;
                }
                let (a, b) = self.find_pair(&a, &b)?;
                self.link(&a, &b);
                Ok(Value::Null)
            }
            Call::Disconnect(Link { a, b }) => {
                if let Some(c) = caller {
                    require_conductor(c)?;
                }
                let (a, b) = self.find_pair(&a, &b)?;
                self.unlink(&a, &b);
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
            Call::Notes => {
                let all = self.notes.list().map_err(note_error)?;
                let visible = match caller {
                    Some(c) => {
                        let (ids, _) = self.reachable_notes_and_stacks(&c.id);
                        all.into_iter().filter(|n| ids.contains(&n.id)).collect()
                    }
                    None => all,
                };
                encode_result(self.notes.infos(&visible).map_err(note_error)?)
            }
            Call::Stacks => {
                let stacks = match caller {
                    Some(c) => {
                        let (ids, _) = self.reachable_notes_and_stacks(&c.id);
                        self.notes.stack_infos(Some(&ids)).map_err(note_error)?
                    }
                    None => self.notes.stack_infos(None).map_err(note_error)?,
                };
                encode_result(stacks)
            }
            Call::NoteCreate(NoteCreateParams {
                content,
                name,
                color,
                stack,
            }) => {
                self.reach_stack_if_exists(caller, stack.as_deref())?;
                let by = caller.map(|c| c.name.as_str()).unwrap_or("person");
                let meta = self
                    .notes
                    .create(
                        &content,
                        name.as_deref(),
                        color.as_deref(),
                        stack.as_deref(),
                        Some(by),
                    )
                    .map_err(note_error)?;
                if let Some(c) = caller {
                    let target = meta.stack_id.as_deref().unwrap_or(&meta.id);
                    self.link(&c.id, target);
                }
                encode_result(self.notes.info(&meta))
            }
            Call::NoteImport(NoteImportParams {
                path,
                copy,
                name,
                color,
                stack,
            }) => {
                self.reach_stack_if_exists(caller, stack.as_deref())?;
                let by = caller.map(|c| c.name.as_str()).unwrap_or("person");
                let path = expand_home(path);
                let meta = self
                    .notes
                    .import(
                        &path,
                        copy,
                        name.as_deref(),
                        color.as_deref(),
                        stack.as_deref(),
                        Some(by),
                    )
                    .map_err(note_error)?;
                if let Some(c) = caller {
                    let target = meta.stack_id.as_deref().unwrap_or(&meta.id);
                    self.link(&c.id, target);
                }
                encode_result(self.notes.info(&meta))
            }
            Call::NoteRead(NoteReadParams {
                name,
                offset,
                limit,
            }) => {
                let meta = self.reach_note(caller, &name)?;
                let content = self.notes.content(&meta).map_err(note_error)?;
                let numbered = number_lines(&content, offset, limit);
                encode_result(NoteText {
                    note: self.notes.info(&meta),
                    content,
                    numbered,
                })
            }
            Call::NoteWrite(NoteWriteParams { name, content }) => {
                let meta = self.reach_note(caller, &name)?;
                let by = caller.map(|c| c.name.as_str()).unwrap_or("person");
                let updated = self
                    .notes
                    .write(&meta.id, &content, Some(by))
                    .map_err(note_error)?;
                encode_result(self.notes.info(&updated))
            }
            Call::NoteEdit(NoteEditParams {
                name,
                old,
                new,
                all,
            }) => {
                let meta = self.reach_note(caller, &name)?;
                let by = caller.map(|c| c.name.as_str()).unwrap_or("person");
                let updated = self
                    .notes
                    .edit(&meta.id, &old, &new, all, Some(by))
                    .map_err(note_error)?;
                encode_result(self.notes.info(&updated))
            }
            Call::NoteStyle(NoteStyleParams {
                name,
                rename,
                color,
                locked,
            }) => {
                let meta = self.reach_note(caller, &name)?;
                if locked.is_some() && caller.is_some() {
                    return Err(error_body(
                        ErrorCode::BadRequest,
                        "only a person can lock or unlock a note",
                    ));
                }
                let updated = self
                    .notes
                    .style(&meta.id, rename.as_deref(), color.as_deref(), locked)
                    .map_err(note_error)?;
                encode_result(self.notes.info(&updated))
            }
            Call::NoteStack(NoteStackParams { name, stack }) => {
                let meta = self.reach_note(caller, &name)?;
                let stack = stack
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| meta.name.clone());
                self.reach_stack_if_exists(caller, Some(&stack))?;
                let (updated, target_stack, removed) = self
                    .notes
                    .stack(&meta.id, Some(&stack))
                    .map_err(note_error)?;
                self.rewire_connections(&updated.id, &target_stack.id);
                if let Some(old_stack) = removed {
                    self.drop_connections_of(&old_stack.id);
                }
                encode_result(self.notes.info(&updated))
            }
            Call::NoteUnstack(NoteName { name }) => {
                let meta = self.reach_note(caller, &name)?;
                let (updated, removed) = self.notes.unstack(&meta.id).map_err(note_error)?;
                if let Some(old_stack) = removed {
                    self.rewire_connections(&old_stack.id, &updated.id);
                } else if let Some(c) = caller {
                    self.link(&c.id, &updated.id);
                }
                encode_result(self.notes.info(&updated))
            }
            Call::NoteDelete(NoteDeleteParams { name, stack }) => match (name, stack) {
                (Some(name), None) => {
                    let meta = self.reach_note(caller, &name)?;
                    let (deleted, removed_stack) =
                        self.notes.delete(&meta.id).map_err(note_error)?;
                    self.drop_connections_of(&deleted.id);
                    if let Some(stack) = removed_stack {
                        self.drop_connections_of(&stack.id);
                    }
                    encode_result(vec![deleted.name])
                }
                (None, Some(stack_name)) => {
                    let stack = self.reach_stack(caller, &stack_name)?;
                    let (deleted_stack, members) =
                        self.notes.delete_stack(&stack.id).map_err(note_error)?;
                    self.drop_connections_of(&deleted_stack.id);
                    for member in &members {
                        self.drop_connections_of(&member.id);
                    }
                    let names: Vec<String> = members.into_iter().map(|m| m.name).collect();
                    encode_result(names)
                }
                _ => Err(error_body(
                    ErrorCode::BadRequest,
                    "pass either a note name or --stack",
                )),
            },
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

    fn find_node(&self, target: &str) -> Result<String, ErrorBody> {
        {
            let terms = self.terminals.lock().unwrap();
            if let Some(t) = terms.iter().find(|t| t.id == target) {
                return Ok(t.id.clone());
            }
        }
        let notes = self.notes.list().unwrap_or_default();
        if let Some(n) = notes.iter().find(|n| n.id == target) {
            return Ok(n.stack_id.clone().unwrap_or_else(|| n.id.clone()));
        }
        let stacks = self.notes.stacks().unwrap_or_default();
        if let Some(s) = stacks.iter().find(|s| s.id == target) {
            return Ok(s.id.clone());
        }
        {
            let terms = self.terminals.lock().unwrap();
            if let Some(t) = terms.iter().find(|t| t.name == target) {
                return Ok(t.id.clone());
            }
        }
        if let Some(n) = notes.iter().find(|n| n.name == target) {
            return Ok(n.stack_id.clone().unwrap_or_else(|| n.id.clone()));
        }
        if let Some(s) = stacks.iter().find(|s| s.name == target) {
            return Ok(s.id.clone());
        }
        Err(error_body(
            ErrorCode::NotFound,
            format!("no terminal, note or stack named or with id `{target}`"),
        ))
    }

    fn find_pair(&self, a: &str, b: &str) -> Result<(String, String), ErrorBody> {
        let (a, b) = (self.find_node(a)?, self.find_node(b)?);
        if a == b {
            return Err(error_body(
                ErrorCode::BadRequest,
                "a node cannot be connected to itself",
            ));
        }
        Ok((a, b))
    }

    fn reachable_notes_and_stacks(&self, caller_id: &str) -> (HashSet<String>, HashSet<String>) {
        let notes = self.notes.list().unwrap_or_default();
        let stacks = self.notes.stacks().unwrap_or_default();
        let note_ids: HashSet<String> = notes.iter().map(|n| n.id.clone()).collect();
        let stack_ids: HashSet<String> = stacks.iter().map(|s| s.id.clone()).collect();
        let mut notes_by_stack: HashMap<String, Vec<String>> = HashMap::new();
        let mut stack_of_note: HashMap<String, String> = HashMap::new();
        for note in &notes {
            if let Some(sid) = &note.stack_id {
                notes_by_stack
                    .entry(sid.clone())
                    .or_default()
                    .push(note.id.clone());
                stack_of_note.insert(note.id.clone(), sid.clone());
            }
        }

        let mut adj: HashMap<String, Vec<String>> = HashMap::new();
        for (a, b) in self.connections.lock().unwrap().iter() {
            adj.entry(a.clone()).or_default().push(b.clone());
            adj.entry(b.clone()).or_default().push(a.clone());
        }

        let is_note_or_stack = |id: &str| note_ids.contains(id) || stack_ids.contains(id);
        let mut visited: HashSet<String> = HashSet::new();
        let mut queue: VecDeque<String> = VecDeque::new();
        if let Some(neighbours) = adj.get(caller_id) {
            for next in neighbours {
                if is_note_or_stack(next) && visited.insert(next.clone()) {
                    queue.push_back(next.clone());
                }
            }
        }

        let mut reachable_notes = HashSet::new();
        let mut reachable_stacks = HashSet::new();
        while let Some(node) = queue.pop_front() {
            if note_ids.contains(&node) {
                reachable_notes.insert(node.clone());
                if let Some(sid) = stack_of_note.get(&node)
                    && visited.insert(sid.clone())
                {
                    queue.push_back(sid.clone());
                }
            } else if stack_ids.contains(&node) {
                reachable_stacks.insert(node.clone());
                if let Some(members) = notes_by_stack.get(&node) {
                    for member in members {
                        if visited.insert(member.clone()) {
                            queue.push_back(member.clone());
                        }
                    }
                }
            }
            if let Some(neighbours) = adj.get(&node) {
                for next in neighbours {
                    if is_note_or_stack(next) && visited.insert(next.clone()) {
                        queue.push_back(next.clone());
                    }
                }
            }
        }
        (reachable_notes, reachable_stacks)
    }

    fn reach_note(&self, caller: Option<&Terminal>, name: &str) -> Result<NoteMeta, ErrorBody> {
        let note = self.notes.find(name).map_err(note_error)?;
        if let Some(c) = caller {
            let (reachable, _) = self.reachable_notes_and_stacks(&c.id);
            if !reachable.contains(&note.id) {
                return Err(error_body(
                    ErrorCode::NotConnected,
                    format!("no connection to note `{}`; connect to it first", note.name),
                ));
            }
        }
        Ok(note)
    }

    fn reach_stack(&self, caller: Option<&Terminal>, name: &str) -> Result<StackMeta, ErrorBody> {
        let stack = self.notes.find_stack(name).map_err(note_error)?;
        if let Some(c) = caller {
            let (_, reachable) = self.reachable_notes_and_stacks(&c.id);
            if !reachable.contains(&stack.id) {
                return Err(error_body(
                    ErrorCode::NotConnected,
                    format!(
                        "no connection to stack `{}`; connect to it first",
                        stack.name
                    ),
                ));
            }
        }
        Ok(stack)
    }

    fn reach_stack_if_exists(
        &self,
        caller: Option<&Terminal>,
        stack: Option<&str>,
    ) -> Result<(), ErrorBody> {
        match stack.map(str::trim) {
            Some(name) if self.notes.find_stack(name).is_ok() => {
                self.reach_stack(caller, name).map(drop)
            }
            _ => Ok(()),
        }
    }

    fn rewire_connections(&self, from_id: &str, to_id: &str) {
        let peers: Vec<String> = {
            let connections = self.connections.lock().unwrap();
            connections
                .iter()
                .filter_map(|(a, b)| {
                    if a == from_id {
                        Some(b.clone())
                    } else if b == from_id {
                        Some(a.clone())
                    } else {
                        None
                    }
                })
                .collect()
        };
        for peer in peers {
            self.unlink(from_id, &peer);
            if peer != to_id {
                self.link(&peer, to_id);
            }
        }
    }

    fn drop_connections_of(&self, id: &str) {
        self.connections
            .lock()
            .unwrap()
            .retain(|(a, b)| a != id && b != id);
        if let Err(e) = self.store.lock().unwrap().delete_connections_of(id) {
            tracing::warn!(error = %e, "could not delete connections");
        }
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
        let size = p.size.map(check_size).transpose()?.unwrap_or_default();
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
        let term = self.launch(id, name, p.command, cwd, size, role.as_ref())?;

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
