mod client;

use fugue_protocol::Event;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::ipc::Channel;
use tauri::{Manager, State};

use tokio::sync::Mutex;

use client::DaemonClient;

#[derive(Default)]
struct AppState {
    client: Mutex<Option<Arc<DaemonClient>>>,
    session: AtomicU64,
}

impl AppState {
    async fn client(&self) -> Result<Arc<DaemonClient>, String> {
        let mut current = self.client.lock().await;
        if let Some(client) = current.as_ref().filter(|c| c.is_alive()) {
            return Ok(Arc::clone(client));
        }
        let client = DaemonClient::connect_or_launch(fugue_protocol::socket_path_from_env())
            .await
            .map(Arc::new)
            .map_err(|e| format!("{e:#}"))?;
        self.session.fetch_add(1, Ordering::Relaxed);
        *current = Some(Arc::clone(&client));
        Ok(client)
    }
}

#[tauri::command]
async fn daemon_call(
    state: State<'_, AppState>,
    method: String,
    params: Option<Value>,
) -> Result<Value, String> {
    let client = state.client().await?;
    client
        .call(&method, params)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn attach_terminal(
    state: State<'_, AppState>,
    terminal_id: String,
    on_event: Channel<Event>,
) -> Result<Value, String> {
    let client = state.client().await?;
    client
        .attach(&terminal_id, on_event)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn detach_terminal(state: State<'_, AppState>, terminal_id: String) -> Result<(), String> {
    let client = state.client().await?;
    client
        .detach(&terminal_id)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn daemon_session(state: State<'_, AppState>) -> Result<u64, String> {
    state.client().await?;
    Ok(state.session.load(Ordering::Relaxed))
}

#[tauri::command]
async fn daemon_socket(state: State<'_, AppState>) -> Result<String, String> {
    Ok(state.client().await?.socket.display().to_string())
}

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            app.manage(AppState::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            daemon_call,
            attach_terminal,
            detach_terminal,
            daemon_session,
            daemon_socket
        ])
        .run(tauri::generate_context!())
        .expect("running fugue desktop");
}
