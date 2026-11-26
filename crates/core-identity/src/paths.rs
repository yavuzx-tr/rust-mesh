//! Platform data directories.
//!
//! * Linux:   `~/.local/share/rustmesh`
//! * Windows: `%LOCALAPPDATA%\RustMesh`
//! * Override with the `RUSTMESH_HOME` environment variable (multiple profiles, tests).

use std::path::PathBuf;

/// Root directory for all RustMesh data.
pub fn data_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("RUSTMESH_HOME") {
        return PathBuf::from(home);
    }
    let base = directories::BaseDirs::new().map(|b| b.data_local_dir().to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    if cfg!(windows) { base.join("RustMesh") } else { base.join("rustmesh") }
}

/// Location of the sealed identity vault.
pub fn vault_path() -> PathBuf {
    data_dir().join("identity.vault")
}

/// Location of the SQLCipher database for a given identity.
pub fn database_path(pubkey_short: &str) -> PathBuf {
    data_dir().join(format!("rustmesh-{pubkey_short}.db"))
}

/// Location of non-secret UI settings.
pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}
