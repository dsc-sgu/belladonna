//! Банковские операции, чеки ФНС и локальные отчёты `DuckDB`.
pub mod finance;
pub use finance::Store;

#[cfg(not(feature = "legacy-sqlite"))]
pub use finance::{Error, Result};

#[cfg(feature = "legacy-sqlite")]
pub mod application;
#[cfg(feature = "legacy-sqlite")]
mod domain;
#[cfg(feature = "legacy-sqlite")]
mod integrations;
#[cfg(feature = "legacy-sqlite")]
mod legacy;
#[cfg(feature = "legacy-sqlite")]
mod platform;
#[cfg(feature = "legacy-sqlite")]
mod storage;
#[cfg(feature = "legacy-sqlite")]
pub use legacy::{Error, FnsDetailDiagnostic, Result};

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
