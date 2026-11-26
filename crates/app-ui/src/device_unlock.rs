//! "Remember me on this device": unlock without typing the vault password.
//!
//! A random 256-bit device key seals a copy of the identity into `device.vault`. The key is kept
//! in the operating system's keychain (Secret Service: KWallet / GNOME Keyring on Linux). When no
//! keychain is available it falls back to a `device.key` file readable only by the current user.
//! The vault password itself is never stored.

use std::path::PathBuf;

use anyhow::{Context, Result};
use core_identity::{Identity, UnlockedVault};
use zeroize::Zeroizing;

fn device_vault() -> PathBuf {
    core_identity::paths::data_dir().join("device.vault")
}

fn device_key_file() -> PathBuf {
    core_identity::paths::data_dir().join("device.key")
}

/// Keychain attributes, scoped to this data directory so several profiles do not collide.
fn attrs() -> [(&'static str, String); 2] {
    let profile = blake3::hash(core_identity::paths::data_dir().to_string_lossy().as_bytes()).to_hex()[..16].to_string();
    [("application", "rustmesh".to_string()), ("profile", profile)]
}

#[cfg(target_os = "linux")]
async fn keychain_store(key: &[u8; 32]) -> Result<()> {
    let kr = oo7::Keyring::new().await.context("keychain unavailable")?;
    let a = attrs();
    let map: std::collections::HashMap<&str, &str> = a.iter().map(|(k, v)| (*k, v.as_str())).collect();
    kr.create_item("RustMesh device key", &map, key.to_vec(), true).await.context("keychain write failed")?;
    Ok(())
}

#[cfg(target_os = "linux")]
async fn keychain_load() -> Option<Zeroizing<[u8; 32]>> {
    let kr = oo7::Keyring::new().await.ok()?;
    let a = attrs();
    let map: std::collections::HashMap<&str, &str> = a.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let items = kr.search_items(&map).await.ok()?;
    let item = items.first()?;
    let _ = item.unlock().await;
    let secret = item.secret().await.ok()?;
    let arr: [u8; 32] = secret.as_bytes().try_into().ok()?;
    Some(Zeroizing::new(arr))
}

#[cfg(target_os = "linux")]
async fn keychain_delete() {
    if let Ok(kr) = oo7::Keyring::new().await {
        let a = attrs();
        let map: std::collections::HashMap<&str, &str> = a.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let _ = kr.delete(&map).await;
    }
}

#[cfg(not(target_os = "linux"))]
async fn keychain_store(_key: &[u8; 32]) -> Result<()> {
    anyhow::bail!("no keychain backend on this platform")
}

#[cfg(not(target_os = "linux"))]
async fn keychain_load() -> Option<Zeroizing<[u8; 32]>> {
    None
}

#[cfg(not(target_os = "linux"))]
async fn keychain_delete() {}

fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Remember this identity on this device.
pub async fn remember(identity: &Identity, nickname: &str) -> Result<()> {
    let key = Zeroizing::new(core_identity::crypto::random_array::<32>());
    let blob = core_identity::seal_identity_with_key(identity, nickname, &key)?;
    write_private(&device_vault(), &blob)?;
    match keychain_store(&key).await {
        Ok(()) => {
            let _ = std::fs::remove_file(device_key_file());
        }
        Err(e) => {
            tracing::info!(error = %e, "no OS keychain; keeping the device key in a private file");
            write_private(&device_key_file(), key.as_ref())?;
        }
    }
    Ok(())
}

/// Try to unlock silently with the remembered device key.
pub async fn try_unlock() -> Option<UnlockedVault> {
    let blob = std::fs::read(device_vault()).ok()?;
    let key = match keychain_load().await {
        Some(k) => k,
        None => {
            let bytes = std::fs::read(device_key_file()).ok()?;
            Zeroizing::new(bytes.try_into().ok()?)
        }
    };
    core_identity::unseal_identity_with_key(&blob, &key).ok()
}

/// Whether this device currently remembers the identity.
pub fn is_remembered() -> bool {
    device_vault().exists()
}

/// Forget the remembered identity (the password is required again next time).
pub async fn forget() {
    keychain_delete().await;
    let _ = std::fs::remove_file(device_vault());
    let _ = std::fs::remove_file(device_key_file());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn remember_unlock_forget() {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: test-only; no other threads read RUSTMESH_HOME in this test binary concurrently.
        unsafe { std::env::set_var("RUSTMESH_HOME", dir.path()) };
        let id = Identity::generate();
        remember(&id, "ada").await.unwrap();
        assert!(is_remembered());
        let un = try_unlock().await.expect("silent unlock");
        assert_eq!(un.identity.public_id(), id.public_id());
        forget().await;
        assert!(!is_remembered());
        assert!(try_unlock().await.is_none());
    }
}
