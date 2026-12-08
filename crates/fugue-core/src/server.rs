use std::collections::HashMap;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use std::time::Duration;

use fugue_protocol::{
    AskParams, Attached, Call, ErrorBody, ErrorCode, Event, EventKind, Outcome, Request, Response,
    Target,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;

use crate::ask::{AskOptions, DEFAULT_QUIET, ask_terminal};
use crate::daemon::Daemon;
use crate::terminal::{TermEvent, Terminal};

const MAX_LINE: usize = 16 * 1024 * 1024;
const OUTBOX: usize = 256;
const FULL_RESET: &[u8] = b"\x1bc";

pub async fn bind(path: &Path) -> Result<UnixListener> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("creating {}", dir.display()))?;
    }
    if path.exists() {
        if UnixStream::connect(path).await.is_ok() {
            bail!("another fugued is already listening on {}", path.display());
        }
        std::fs::remove_file(path).with_context(|| format!("removing stale {}", path.display()))?;
    }
    let listener =
        UnixListener::bind(path).with_context(|| format!("binding {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("restricting {} to its owner", path.display()))?;
    Ok(listener)
}

pub async fn serve(listener: UnixListener, daemon: Arc<Daemon>) -> Result<()> {
    loop {
        let (stream, _) = listener.accept().await?;
        let daemon = Arc::clone(&daemon);
        tokio::spawn(async move {
            if let Err(e) = handle_connection(stream, daemon).await {
                tracing::debug!(error = %e, "client connection ended with error");
            }
        });
    }
}

async fn handle_connection(stream: UnixStream, daemon: Arc<Daemon>) -> io::Result<()> {
    let (read, write) = stream.into_split();
    let (outbox, inbox) = mpsc::channel::<Vec<u8>>(OUTBOX);
    let writer = tokio::spawn(drain_outbox(write, inbox));
    let mut attachments: HashMap<String, JoinHandle<()>> = HashMap::new();

    let result = read_requests(read, &daemon, &outbox, &mut attachments).await;

    for (_, task) in attachments.drain() {
        task.abort();
    }
    drop(outbox);
    let _ = writer.await;
    result
}

async fn drain_outbox(
    mut write: tokio::net::unix::OwnedWriteHalf,
    mut inbox: mpsc::Receiver<Vec<u8>>,
) -> io::Result<()> {
    while let Some(line) = inbox.recv().await {
        write.write_all(&line).await?;
    }
    Ok(())
}

async fn read_requests(
    read: tokio::net::unix::OwnedReadHalf,
    daemon: &Arc<Daemon>,
    outbox: &mpsc::Sender<Vec<u8>>,
    attachments: &mut HashMap<String, JoinHandle<()>>,
) -> io::Result<()> {
    let mut reader = BufReader::new(read);
    let mut line = String::new();
    loop {
        line.clear();
        let n = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_line(&mut line)
            .await?;
        if n == 0 {
            return Ok(());
        }
        if n > MAX_LINE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "request too large",
            ));
        }
        if line.trim().is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<Request>(&line) {
            Ok(Request {
                id,
                caller,
                call: Call::Ask(params),
            }) => {
                tokio::spawn(answer_ask(
                    Arc::clone(daemon),
                    outbox.clone(),
                    id,
                    caller,
                    params,
                ));
                continue;
            }
            Ok(Request {
                id,
                call: Call::Attach(Target { target }),
                ..
            }) => match daemon.attach(&target) {
                Ok((term, snapshot, events)) => {
                    let terminal_id = term.id.clone();
                    let attached = Attached {
                        info: snapshot.info,
                        size: snapshot.size,
                        snapshot: snapshot.screen,
                    };
                    send_line(outbox, &respond(id, Ok(to_json(&attached)))).await?;
                    let task = tokio::spawn(forward_events(term, events, outbox.clone()));
                    if let Some(previous) = attachments.insert(terminal_id, task) {
                        previous.abort();
                    }
                    continue;
                }
                Err(e) => respond(id, Err(e)),
            },
            Ok(Request {
                id,
                call: Call::Detach(Target { target }),
                ..
            }) => {
                let key = daemon
                    .find_terminal(&target)
                    .map(|term| term.id.clone())
                    .unwrap_or(target);
                if let Some(task) = attachments.remove(&key) {
                    task.abort();
                }
                respond(id, Ok(serde_json::Value::Null))
            }
            Ok(Request { id, caller, call }) => {
                let daemon = Arc::clone(daemon);
                let outcome =
                    tokio::task::spawn_blocking(move || daemon.handle(caller.as_deref(), call))
                        .await
                        .unwrap_or_else(|e| {
                            Err(ErrorBody {
                                code: ErrorCode::Internal,
                                message: format!("handler panicked: {e}"),
                            })
                        });
                respond(id, outcome)
            }
            Err(e) => respond(
                guess_request_id(&line),
                Err(ErrorBody {
                    code: ErrorCode::BadRequest,
                    message: e.to_string(),
                }),
            ),
        };
        send_line(outbox, &response).await?;
    }
}

async fn answer_ask(
    daemon: Arc<Daemon>,
    outbox: mpsc::Sender<Vec<u8>>,
    id: u64,
    caller: Option<String>,
    params: AskParams,
) {
    let outcome = match daemon.reach_for(caller.as_deref(), &params.target) {
        Ok(term) if caller.as_deref() == Some(term.id.as_str()) => Err(ErrorBody {
            code: ErrorCode::BadRequest,
            message: "a terminal cannot ask itself; it would wait on its own answer".into(),
        }),
        Ok(term) => {
            let options = AskOptions {
                quiet: params.quiet_ms.map_or(DEFAULT_QUIET, Duration::from_millis),
                timeout: params.timeout_ms.map(Duration::from_millis),
            };
            ask_terminal(term, &params.prompt, options)
                .await
                .map(|answer| to_json(&answer))
                .map_err(|e| ErrorBody {
                    code: ErrorCode::Io,
                    message: format!("{e:#}"),
                })
        }
        Err(e) => Err(e),
    };
    let _ = send_line(&outbox, &respond(id, outcome)).await;
}

async fn forward_events(
    term: Arc<Terminal>,
    mut events: broadcast::Receiver<TermEvent>,
    outbox: mpsc::Sender<Vec<u8>>,
) {
    loop {
        let kind = match events.recv().await {
            Ok(TermEvent::Output(data)) => EventKind::Output {
                data: data.to_vec(),
            },
            Ok(TermEvent::Exited(code)) => EventKind::Exited { code },
            Ok(TermEvent::Replaced) => EventKind::Replaced,
            Err(broadcast::error::RecvError::Lagged(_)) => {
                let (snapshot, fresh) = term.subscribe();
                events = fresh;
                let mut data = FULL_RESET.to_vec();
                data.extend_from_slice(&snapshot.screen);
                EventKind::Output { data }
            }
            Err(broadcast::error::RecvError::Closed) => return,
        };
        let exited = matches!(kind, EventKind::Exited { .. } | EventKind::Replaced);
        let event = Event {
            terminal: term.id.clone(),
            kind,
        };
        if send_line(&outbox, &event).await.is_err() || exited {
            return;
        }
    }
}

fn respond(id: u64, outcome: Result<serde_json::Value, ErrorBody>) -> Response {
    Response {
        id,
        outcome: match outcome {
            Ok(v) => Outcome::Result(v),
            Err(e) => Outcome::Error(e),
        },
    }
}

fn to_json<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).expect("protocol types always serialize")
}

async fn send_line<T: serde::Serialize>(
    outbox: &mpsc::Sender<Vec<u8>>,
    message: &T,
) -> io::Result<()> {
    let mut line = serde_json::to_vec(message).expect("protocol types always serialize");
    line.push(b'\n');
    outbox
        .send(line)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "client went away"))
}

fn guess_request_id(line: &str) -> u64 {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|v| v.get("id")?.as_u64())
        .unwrap_or(0)
}
