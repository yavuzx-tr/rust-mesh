//! Encrypted, serverless backups on the anonymous blob hosts.
//!
//! Two kinds of backup exist:
//!
//! * **Guild backups**: the full signed guild op log (channels, roles, members, **bans**,
//!   invites). It is encrypted with a key derived from the guild secret, so only members can
//!   read it. Every op is still signature-checked on restore, so a malicious member cannot
//!   forge state, and a ban can never be "forgotten" while any copy of the log survives.
//! * **Account backups**: your signed profile, friend book, DM list and guild memberships
//!   (including guild secrets). They are encrypted with a key derived from your recovery
//!   phrase, so restoring the 12 words on a new device brings everything back.
//!
//! The ciphertext goes to a permanent anonymous host. A BEP-44 pointer (itself encrypted)
//! lives in a DHT slot whose signing seed is derived from the same secret. DHT nodes drop
//! items after about two hours, so the owner, the guild's members and (for account backups)
//! your friends keep republishing the pointer as a [`BackupCustody`] record.

use core_guild::{FriendBook, SignedGuildOp};
use core_identity::crypto::{derive_key32, open, seal};
use core_identity::{Identity, PublicId, SignedProfile};
use serde::{Deserialize, Serialize};
use storage_vault::{BlobHost, Retention};

use crate::dht::{DhtStore, slot_public};

/// DHT salt shared by every backup slot.
pub const BACKUP_SALT: &[u8] = b"rustmesh-backup-v1";
/// Largest backup blob we will download (8 MiB).
pub const BACKUP_MAX_BYTES: u64 = 8 * 1024 * 1024;
const KDF_SALT: &[u8] = b"rustmesh-backup-kdf-v1";

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("storage: {0}")]
    Storage(#[from] storage_vault::StorageError),
    #[error("dht: {0}")]
    Dht(#[from] crate::dht::DhtError),
    #[error("backup is unreadable (wrong key or corrupt)")]
    Corrupt,
    #[error("encode: {0}")]
    Encode(String),
}

/// Keys for one backup slot.
#[derive(Clone)]
pub struct BackupKeys {
    /// Seed of the ed25519 key that signs the DHT slot.
    pub slot_seed: [u8; 32],
    /// XChaCha20-Poly1305 key for the blob and the pointer.
    pub key: [u8; 32],
}

impl BackupKeys {
    pub fn for_guild(guild_id: &str, secret: &[u8; 32]) -> Self {
        let info = |p: &str| format!("{p}:{guild_id}");
        Self {
            slot_seed: *derive_key32(KDF_SALT, secret, info("guild-backup-slot").as_bytes()),
            key: *derive_key32(KDF_SALT, secret, info("guild-backup-key").as_bytes()),
        }
    }

    pub fn for_account(identity: &Identity) -> Self {
        Self { slot_seed: *identity.derive_subkey("account backup slot v1"), key: *identity.derive_subkey("account backup key v1") }
    }

    /// Public key of the DHT slot (where the pointer is looked up).
    pub fn slot(&self) -> [u8; 32] {
        slot_public(&self.slot_seed)
    }
}

/// Where the newest backup lives (stored encrypted in the DHT).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupPointer {
    pub url: String,
    pub created_at: i64,
    /// Number of items (ops, friends…) — lets peers pick the most complete backup.
    pub items: u32,
}

/// A republishable copy of a backup pointer. Holding it lets a peer keep the slot alive;
/// it reveals nothing without the backup key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupCustody {
    pub slot_seed: [u8; 32],
    /// Encrypted [`BackupPointer`].
    pub value: Vec<u8>,
    pub seq: i64,
}

impl BackupCustody {
    pub fn slot(&self) -> [u8; 32] {
        slot_public(&self.slot_seed)
    }

    pub fn is_valid(&self) -> bool {
        self.value.len() <= crate::dht::MAX_VALUE && self.seq > 0
    }

    pub async fn republish(&self, dht: &dyn DhtStore) -> Result<(), BackupError> {
        dht.put(self.slot_seed, BACKUP_SALT, self.value.clone(), self.seq).await?;
        Ok(())
    }
}

/// Everything needed to rebuild an account on a new device.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AccountBackup {
    pub profile: Option<SignedProfile>,
    #[serde(default)]
    pub friends: FriendBook,
    /// `(guild id, hex guild secret)`.
    #[serde(default)]
    pub guilds: Vec<(String, String)>,
    #[serde(default)]
    pub dms: serde_json::Value,
    #[serde(default)]
    pub tickets: Vec<(PublicId, String)>,
    #[serde(default)]
    pub profiles: Vec<SignedProfile>,
    /// Newest known guild backup pointers, so guilds restore even when no member is online
    /// to keep the DHT slot alive.
    #[serde(default)]
    pub guild_pointers: Vec<(String, BackupPointer)>,
}

impl AccountBackup {
    pub fn items(&self) -> u32 {
        (self.friends.entries.len() + self.guilds.len() + self.profiles.len()) as u32
    }
}

/// Encrypt and upload `payload`, then publish its pointer. Returns the custody record that
/// peers can republish.
pub async fn publish(
    dht: &dyn DhtStore,
    blobs: &dyn BlobHost,
    keys: &BackupKeys,
    payload: &[u8],
    items: u32,
    now_ms: i64,
) -> Result<(BackupPointer, BackupCustody), BackupError> {
    let blob = seal(&keys.key, payload, b"rustmesh-backup-blob");
    let loc = blobs.put(blob, Retention::Permanent).await?;
    let ptr = BackupPointer { url: loc.url, created_at: now_ms, items };
    let json = serde_json::to_vec(&ptr).map_err(|e| BackupError::Encode(e.to_string()))?;
    let value = seal(&keys.key, &json, b"rustmesh-backup-ptr");
    let custody = BackupCustody { slot_seed: keys.slot_seed, value, seq: now_ms / 1000 };
    custody.republish(dht).await?;
    Ok((ptr, custody))
}

/// Read and decrypt the pointer in a slot.
pub async fn fetch_pointer(dht: &dyn DhtStore, keys: &BackupKeys) -> Result<Option<BackupPointer>, BackupError> {
    let Some(rec) = dht.get(keys.slot(), BACKUP_SALT).await? else { return Ok(None) };
    Ok(decode_pointer(keys, &rec.value))
}

pub fn decode_pointer(keys: &BackupKeys, value: &[u8]) -> Option<BackupPointer> {
    let json = open(&keys.key, value, b"rustmesh-backup-ptr").ok()?;
    serde_json::from_slice(&json).ok()
}

/// Download and decrypt the newest backup in a slot.
pub async fn fetch(dht: &dyn DhtStore, blobs: &dyn BlobHost, keys: &BackupKeys) -> Result<Option<(BackupPointer, Vec<u8>)>, BackupError> {
    let Some(ptr) = fetch_pointer(dht, keys).await? else { return Ok(None) };
    let plain = fetch_blob(blobs, keys, &ptr).await?;
    Ok(Some((ptr, plain)))
}

/// Download and decrypt the blob a pointer refers to.
pub async fn fetch_blob(blobs: &dyn BlobHost, keys: &BackupKeys, ptr: &BackupPointer) -> Result<Vec<u8>, BackupError> {
    let blob = blobs.get(&ptr.url, BACKUP_MAX_BYTES).await?;
    open(&keys.key, &blob, b"rustmesh-backup-blob").map_err(|_| BackupError::Corrupt)
}

/// Encode a guild op log.
pub fn encode_guild(ops: &[SignedGuildOp]) -> Result<Vec<u8>, BackupError> {
    serde_json::to_vec(ops).map_err(|e| BackupError::Encode(e.to_string()))
}

pub fn decode_guild(bytes: &[u8]) -> Option<Vec<SignedGuildOp>> {
    serde_json::from_slice(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dht::MemoryDht;
    use storage_vault::LocalDirHost;

    #[tokio::test]
    async fn round_trip_and_custody_revives_slot() {
        let dht = MemoryDht::default();
        let tmp = tempfile::tempdir().unwrap();
        let blobs = LocalDirHost::new(tmp.path()).unwrap();
        let id = Identity::generate();
        let keys = BackupKeys::for_account(&id);
        let backup = AccountBackup { guilds: vec![("g1".into(), "00".repeat(32))], ..Default::default() };
        let bytes = serde_json::to_vec(&backup).unwrap();
        let (_, custody) = publish(&dht, &blobs, &keys, &bytes, backup.items(), 1_000_000).await.unwrap();
        let (_, got) = fetch(&dht, &blobs, &keys).await.unwrap().unwrap();
        assert_eq!(serde_json::from_slice::<AccountBackup>(&got).unwrap().guilds.len(), 1);

        // DHT forgets; a custodian republishes the opaque record and the backup is back.
        dht.clear();
        assert!(fetch_pointer(&dht, &keys).await.unwrap().is_none());
        custody.republish(&dht).await.unwrap();
        assert!(fetch(&dht, &blobs, &keys).await.unwrap().is_some());

        // Another identity's keys cannot read it.
        let other = BackupKeys { slot_seed: keys.slot_seed, key: BackupKeys::for_account(&Identity::generate()).key };
        assert!(fetch_pointer(&dht, &other).await.unwrap().is_none());
    }

    #[test]
    fn guild_keys_differ_per_guild() {
        let s = [7u8; 32];
        assert_ne!(BackupKeys::for_guild("a", &s).slot(), BackupKeys::for_guild("b", &s).slot());
    }
}
