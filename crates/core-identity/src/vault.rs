//! Password-sealed identity vault: Argon2id key stretching + XChaCha20-Poly1305.
//!
//! File layout (`identity.vault`):
//! ```text
//! magic "RMVAULT1" (8) | m_cost u32 LE | t_cost u32 LE | p_cost u32 LE | salt (16) | sealed payload
//! ```
//! The sealed payload is `nonce(24) || ciphertext || tag(16)` with the header as AAD,
//! so tampering with the KDF parameters is detected.

use std::fs;
use std::io::Write;
use std::path::Path;

use argon2::{Algorithm, Argon2, Params, Version};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::{open, random_array, seal};
use crate::identity::Identity;

const MAGIC: &[u8; 8] = b"RMVAULT1";
const HEADER_LEN: usize = 8 + 12 + 16;

/// Argon2id cost parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VaultParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for VaultParams {
    /// 64 MiB, 3 passes, 1 lane (OWASP-recommended Argon2id profile).
    fn default() -> Self {
        Self { m_cost_kib: 64 * 1024, t_cost: 3, p_cost: 1 }
    }
}

impl VaultParams {
    /// Very cheap parameters for unit tests and the self-check sandbox. Never use for real vaults.
    pub fn fast_insecure() -> Self {
        Self { m_cost_kib: 256, t_cost: 1, p_cost: 1 }
    }
}

/// Errors from sealing or unsealing a vault.
#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("vault I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a RustMesh vault file")]
    BadMagic,
    #[error("wrong password or corrupted vault")]
    WrongPassword,
    #[error("vault password must be at least 8 characters")]
    WeakPassword,
    #[error("key derivation failed: {0}")]
    Kdf(String),
    #[error("vault payload is invalid: {0}")]
    Payload(String),
}

/// What is stored inside the vault.
#[derive(Serialize, Deserialize, Zeroize)]
#[zeroize(drop)]
struct VaultPayload {
    mnemonic: String,
    nickname: String,
}

/// Result of unlocking a vault.
pub struct UnlockedVault {
    pub identity: Identity,
    pub nickname: String,
}

fn stretch(password: &str, salt: &[u8; 16], params: VaultParams) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    let p = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(32)).map_err(|e| VaultError::Kdf(e.to_string()))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, p);
    let mut key = Zeroizing::new([0u8; 32]);
    argon.hash_password_into(password.as_bytes(), salt, key.as_mut()).map_err(|e| VaultError::Kdf(e.to_string()))?;
    Ok(key)
}

/// Seal an identity with a password into an in-memory vault blob.
pub fn seal_identity(identity: &Identity, nickname: &str, password: &str, params: VaultParams) -> Result<Vec<u8>, VaultError> {
    if password.chars().count() < 8 {
        return Err(VaultError::WeakPassword);
    }
    let salt: [u8; 16] = random_array();
    let key = stretch(password, &salt, params)?;
    let mut header = Vec::with_capacity(HEADER_LEN);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&params.m_cost_kib.to_le_bytes());
    header.extend_from_slice(&params.t_cost.to_le_bytes());
    header.extend_from_slice(&params.p_cost.to_le_bytes());
    header.extend_from_slice(&salt);
    let payload = VaultPayload { mnemonic: identity.phrase().to_string(), nickname: nickname.to_string() };
    let plain = Zeroizing::new(serde_json::to_vec(&payload).map_err(|e| VaultError::Payload(e.to_string()))?);
    let sealed = seal(&key, &plain, &header);
    header.extend_from_slice(&sealed);
    Ok(header)
}

/// Unseal a vault blob with a password.
pub fn unseal_identity(blob: &[u8], password: &str) -> Result<UnlockedVault, VaultError> {
    if blob.len() < HEADER_LEN || &blob[..8] != MAGIC {
        return Err(VaultError::BadMagic);
    }
    let u32_at = |i: usize| u32::from_le_bytes(blob[i..i + 4].try_into().expect("4 bytes"));
    let params = VaultParams { m_cost_kib: u32_at(8), t_cost: u32_at(12), p_cost: u32_at(16) };
    let salt: [u8; 16] = blob[20..36].try_into().expect("16 bytes");
    let key = stretch(password, &salt, params)?;
    let plain = Zeroizing::new(open(&key, &blob[HEADER_LEN..], &blob[..HEADER_LEN]).map_err(|_| VaultError::WrongPassword)?);
    let payload: VaultPayload = serde_json::from_slice(&plain).map_err(|e| VaultError::Payload(e.to_string()))?;
    let identity = Identity::from_phrase(&payload.mnemonic).map_err(|e| VaultError::Payload(e.to_string()))?;
    Ok(UnlockedVault { identity, nickname: payload.nickname.clone() })
}

const DEVICE_MAGIC: &[u8; 8] = b"RMDEVIC1";

/// Seal an identity with a random 256-bit device key (no password, no Argon2): used for
/// "remember me on this device", where the key lives in the OS keychain.
pub fn seal_identity_with_key(identity: &Identity, nickname: &str, key: &[u8; 32]) -> Result<Vec<u8>, VaultError> {
    let payload = VaultPayload { mnemonic: identity.phrase().to_string(), nickname: nickname.to_string() };
    let plain = Zeroizing::new(serde_json::to_vec(&payload).map_err(|e| VaultError::Payload(e.to_string()))?);
    let mut out = DEVICE_MAGIC.to_vec();
    out.extend_from_slice(&seal(key, &plain, DEVICE_MAGIC));
    Ok(out)
}

/// Open a blob produced by [`seal_identity_with_key`].
pub fn unseal_identity_with_key(blob: &[u8], key: &[u8; 32]) -> Result<UnlockedVault, VaultError> {
    if blob.len() < 8 || &blob[..8] != DEVICE_MAGIC {
        return Err(VaultError::BadMagic);
    }
    let plain = Zeroizing::new(open(key, &blob[8..], DEVICE_MAGIC).map_err(|_| VaultError::WrongPassword)?);
    let payload: VaultPayload = serde_json::from_slice(&plain).map_err(|e| VaultError::Payload(e.to_string()))?;
    let identity = Identity::from_phrase(&payload.mnemonic).map_err(|e| VaultError::Payload(e.to_string()))?;
    Ok(UnlockedVault { identity, nickname: payload.nickname.clone() })
}

/// Seal and atomically write the vault file (0600 on Unix).
pub fn write_vault_file(path: &Path, identity: &Identity, nickname: &str, password: &str, params: VaultParams) -> Result<(), VaultError> {
    let blob = seal_identity(identity, nickname, password, params)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("vault.tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(&blob)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Read and unseal the vault file.
pub fn read_vault_file(path: &Path, password: &str) -> Result<UnlockedVault, VaultError> {
    let blob = fs::read(path)?;
    unseal_identity(&blob, password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_roundtrip_and_wrong_password() {
        let id = Identity::generate();
        let blob = seal_identity(&id, "Ada", "correct horse", VaultParams::fast_insecure()).unwrap();
        let un = unseal_identity(&blob, "correct horse").unwrap();
        assert_eq!(un.identity.public_id(), id.public_id());
        assert_eq!(un.nickname, "Ada");
        assert!(matches!(unseal_identity(&blob, "wrong password"), Err(VaultError::WrongPassword)));
    }

    #[test]
    fn header_tampering_is_detected() {
        let id = Identity::generate();
        let mut blob = seal_identity(&id, "Ada", "correct horse", VaultParams::fast_insecure()).unwrap();
        blob[12] ^= 0x01; // flip t_cost
        assert!(unseal_identity(&blob, "correct horse").is_err());
    }

    #[test]
    fn device_key_roundtrip() {
        let id = Identity::generate();
        let key = crate::crypto::random_array::<32>();
        let blob = seal_identity_with_key(&id, "ada", &key).unwrap();
        assert_eq!(unseal_identity_with_key(&blob, &key).unwrap().identity.public_id(), id.public_id());
        assert!(unseal_identity_with_key(&blob, &[0u8; 32]).is_err());
    }

    #[test]
    fn weak_password_rejected() {
        let id = Identity::generate();
        assert!(matches!(seal_identity(&id, "x", "short", VaultParams::fast_insecure()), Err(VaultError::WeakPassword)));
    }

    #[test]
    fn file_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.vault");
        let id = Identity::generate();
        write_vault_file(&path, &id, "Ada", "password123", VaultParams::fast_insecure()).unwrap();
        let un = read_vault_file(&path, "password123").unwrap();
        assert_eq!(un.identity.public_id(), id.public_id());
    }
}
