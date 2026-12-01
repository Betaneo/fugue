use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use fugue_core::{
    Daemon, DaemonConfig, notes::NoteBook, roles::RoleBook, server, shell, store::Store,
};

struct Args {
    socket: PathBuf,
    data_dir: PathBuf,
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        socket: fugue_protocol::socket_path_from_env(),
        data_dir: fugue_core::default_data_dir(),
    };
    let mut it = std::env::args_os().skip(1);
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("--socket") => args.socket = it.next().context("--socket needs a path")?.into(),
            Some("--data-dir") => {
                args.data_dir = it.next().context("--data-dir needs a path")?.into()
            }
            Some("-h" | "--help") => {
                println!("usage: fugued [--socket PATH] [--data-dir DIR]");
                std::process::exit(0);
            }
            _ => bail!("unexpected argument {arg:?} (see --help)"),
        }
    }
    Ok(args)
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("FUGUE_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let args = parse_args()?;
    let store = Store::open(&args.data_dir.join("state.db"))?;
    let cli_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from));
    let roles = RoleBook::open(&args.data_dir)?;
    let notes = NoteBook::open(&args.data_dir)?;
    let config = DaemonConfig {
        socket_path: args.socket.clone(),
        cli_dir,
        shell: shell::user_shell(),
    };
    let daemon = Arc::new(Daemon::new(config, store, roles, notes));
    let restored = daemon.restore();
    if restored > 0 {
        tracing::info!(count = restored, "restored terminals");
    }

    let listener = server::bind(&args.socket).await?;
    tracing::info!(socket = %args.socket.display(), data = %args.data_dir.display(), "fugued listening");

    tokio::select! {
        r = server::serve(listener, Arc::clone(&daemon)) => r?,
        _ = wait_for_shutdown() => tracing::info!("shutting down"),
    }
    daemon.shutdown();
    let _ = std::fs::remove_file(&args.socket);
    Ok(())
}

async fn wait_for_shutdown() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).expect("installing SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
