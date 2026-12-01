pub mod ask;
pub mod daemon;
pub mod notes;
pub mod roles;
pub mod server;
pub mod shell;
pub mod slug;
pub mod store;
pub mod terminal;

pub use daemon::{Daemon, DaemonConfig};

pub fn default_data_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share"))
        })
        .unwrap_or_else(std::env::temp_dir)
        .join("fugue")
}
