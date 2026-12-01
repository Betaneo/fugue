mod client;

use fugue_protocol::Event;
use serde_json::Value;
use tauri::ipc::Channel;
use tauri::{Manager, State};
use tokio::sync::OnceCell;

use client::DaemonClient;

#[derive(Default)]
struct AppState {
    client: OnceCell<DaemonClient>,
}

impl AppState {
    async fn client(&self) -> Result<&DaemonClient, String> {
        self.client
            .get_or_try_init(|| {
                DaemonClient::connect_or_launch(fugue_protocol::socket_path_from_env())
            })
            .await
            .map_err(|e| format!("{e:#}"))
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
            daemon_socket
        ])
        .run(tauri::generate_context!())
        .expect("running fugue desktop");
}
