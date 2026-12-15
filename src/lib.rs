//! Банковские операции, чеки ФНС и локальные отчёты `DuckDB`.
pub mod finance;
pub use finance::{Error, Result, Store};

use std::path::PathBuf;

#[must_use]
pub fn default_data_directory() -> Option<PathBuf> {
    for name in ["XDG_DATA_HOME", "LOCALAPPDATA"] {
        if let Some(path) = std::env::var_os(name).filter(|path| !path.is_empty()) {
            return Some(PathBuf::from(path).join("belladonna"));
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let directory = if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        ".local/share"
    };
    Some(home.join(directory).join("belladonna"))
}
