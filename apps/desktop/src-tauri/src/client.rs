use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use fugue_protocol::{Event, Outcome, ServerMessage};
use serde_json::{Value, json};
use tauri::ipc::Channel;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Mutex, oneshot};

const DAEMON_BOOT_TIMEOUT: Duration = Duration::from_secs(5);

type Pending = Mutex<HashMap<u64, oneshot::Sender<Outcome>>>;
type Subscribers = Mutex<HashMap<String, Channel<Event>>>;

pub struct DaemonClient {
    writer: Mutex<OwnedWriteHalf>,
    pending: Arc<Pending>,
    subscribers: Arc<Subscribers>,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
    pub socket: PathBuf,
}

impl DaemonClient {
    pub async fn connect_or_launch(socket: PathBuf) -> Result<Self> {
        let stream = match UnixStream::connect(&socket).await {
            Ok(stream) => stream,
            Err(_) => {
                launch_daemon(&socket)?;
                wait_for_socket(&socket).await?
            }
        };
        let (read, write) = stream.into_split();
        let client = Self {
            writer: Mutex::new(write),
            pending: Arc::default(),
            subscribers: Arc::default(),
            next_id: AtomicU64::new(1),
            alive: Arc::new(AtomicBool::new(true)),
            socket,
        };
        tokio::spawn(route_messages(
            read,
            Arc::clone(&client.pending),
            Arc::clone(&client.subscribers),
            Arc::clone(&client.alive),
        ));
        Ok(client)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    pub async fn call(&self, method: &str, params: Option<Value>) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut request = json!({ "id": id, "method": method });
        if let Some(params) = params {
            request["params"] = params;
        }
        let mut line = serde_json::to_vec(&request)?;
        line.push(b'\n');

        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        if let Err(e) = self.writer.lock().await.write_all(&line).await {
            self.pending.lock().await.remove(&id);
            return Err(e).context("writing to fugued");
        }
        match rx.await.context("fugued closed the connection")? {
            Outcome::Result(value) => Ok(value),
            Outcome::Error(e) => Err(anyhow!(e.message)),
        }
    }

    // subscribing before the request means no event after the snapshot can slip past
    pub async fn attach(&self, terminal_id: &str, channel: Channel<Event>) -> Result<Value> {
        self.subscribers
            .lock()
            .await
            .insert(terminal_id.to_owned(), channel);
        let attached = self
            .call("attach", Some(json!({ "target": terminal_id })))
            .await;
        if attached.is_err() {
            self.subscribers.lock().await.remove(terminal_id);
        }
        attached
    }

    pub async fn detach(&self, terminal_id: &str) -> Result<()> {
        self.subscribers.lock().await.remove(terminal_id);
        self.call("detach", Some(json!({ "target": terminal_id })))
            .await?;
        Ok(())
    }
}

async fn route_messages(
    read: OwnedReadHalf,
    pending: Arc<Pending>,
    subscribers: Arc<Subscribers>,
    alive: Arc<AtomicBool>,
) {
    let mut lines = BufReader::new(read).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        match serde_json::from_str::<ServerMessage>(&line) {
            Ok(ServerMessage::Response(response)) => {
                if let Some(tx) = pending.lock().await.remove(&response.id) {
                    let _ = tx.send(response.outcome);
                }
            }
            Ok(ServerMessage::Event(event)) => {
                if let Some(channel) = subscribers.lock().await.get(&event.terminal) {
                    let _ = channel.send(event);
                }
            }
            Err(e) => eprintln!("fugue-desktop: unreadable line from fugued: {e}"),
        }
    }
    alive.store(false, Ordering::Relaxed);
    pending.lock().await.clear();
    subscribers.lock().await.clear();
}

fn locate_daemon() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("fugued")))
        .filter(|candidate| candidate.is_file())
        .unwrap_or_else(|| PathBuf::from("fugued"))
}

fn launch_daemon(socket: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt;

    let program = locate_daemon();
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let mut command = Command::new(&program);
    for (key, _) in std::env::vars_os() {
        if is_launcher_noise(&key.to_string_lossy()) {
            command.env_remove(&key);
        }
    }
    command
        .arg("--socket")
        .arg(socket)
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .with_context(|| format!("starting {}", program.display()))?;
    Ok(())
}

// the daemon's environment becomes every terminal's, so tooling that launched the app must not leak in
fn is_launcher_noise(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key.starts_with("npm_") || key == "init_cwd" || key.starts_with("tauri_") || key == "node_env"
}

async fn wait_for_socket(socket: &Path) -> Result<UnixStream> {
    let deadline = tokio::time::Instant::now() + DAEMON_BOOT_TIMEOUT;
    loop {
        if let Ok(stream) = UnixStream::connect(socket).await {
            return Ok(stream);
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("fugued did not open {} in time", socket.display());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::is_launcher_noise;

    #[test]
    fn launcher_noise_is_recognised() {
        for key in [
            "npm_config_prefix",
            "NPM_CONFIG_PREFIX",
            "npm_lifecycle_event",
            "INIT_CWD",
            "TAURI_ENV_DEBUG",
        ] {
            assert!(is_launcher_noise(key), "{key}");
        }
        for key in ["PATH", "HOME", "NODE_OPTIONS", "SHELL"] {
            assert!(!is_launcher_noise(key), "{key}");
        }
    }
}
