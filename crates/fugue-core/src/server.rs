use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use fugue_protocol::{ErrorBody, ErrorCode, Outcome, Request, Response};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

use crate::daemon::Daemon;

const MAX_LINE: usize = 16 * 1024 * 1024;

pub async fn bind(path: &Path) -> Result<UnixListener> {
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .with_context(|| format!("creating {}", dir.display()))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    if path.exists() {
        if UnixStream::connect(path).await.is_ok() {
            bail!("another fugued is already listening on {}", path.display());
        }
        std::fs::remove_file(path).with_context(|| format!("removing stale {}", path.display()))?;
    }
    UnixListener::bind(path).with_context(|| format!("binding {}", path.display()))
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
    let (read, mut write) = stream.into_split();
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
            Ok(Request { id, call }) => {
                let daemon = Arc::clone(&daemon);
                let outcome = tokio::task::spawn_blocking(move || daemon.handle(call))
                    .await
                    .unwrap_or_else(|e| {
                        Err(ErrorBody {
                            code: ErrorCode::Internal,
                            message: format!("handler panicked: {e}"),
                        })
                    });
                Response {
                    id,
                    outcome: match outcome {
                        Ok(v) => Outcome::Result(v),
                        Err(e) => Outcome::Error(e),
                    },
                }
            }
            Err(e) => Response {
                id: guess_request_id(&line),
                outcome: Outcome::Error(ErrorBody {
                    code: ErrorCode::BadRequest,
                    message: e.to_string(),
                }),
            },
        };

        let mut out = serde_json::to_vec(&response).expect("responses always serialize");
        out.push(b'\n');
        write.write_all(&out).await?;
    }
}

fn guess_request_id(line: &str) -> u64 {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|v| v.get("id")?.as_u64())
        .unwrap_or(0)
}
