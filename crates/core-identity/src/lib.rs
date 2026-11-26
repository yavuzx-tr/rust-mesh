//! # core-identity
//!
//! Seed-sovereign identity for RustMesh.
//!
//! * 12-word BIP-39 recovery phrase → HKDF-BLAKE3 → Ed25519 (signing, iroh node id) + X25519 (DMs).
//! * Mutable display nickname, immutable `#XXXX` tag bound to the public key.
//! * Signed, monotonically revisioned public profiles.
//! * Argon2id + XChaCha20-Poly1305 password vault on disk.
//! * Public 128×128 WebP avatar processing.
#![forbid(unsafe_code)]

pub mod avatar;
pub mod crypto;
pub mod identity;
pub mod paths;
pub mod profile;
pub mod signed;
pub mod vault;

pub use identity::{Identity, IdentityError, PublicId, Username, dm_conversation_key, validate_display_name};
pub use profile::{PresenceStatus, Profile, SignedProfile};
pub use signed::Signed;
pub use vault::{
    UnlockedVault, VaultError, VaultParams, read_vault_file, seal_identity, seal_identity_with_key, unseal_identity,
    unseal_identity_with_key, write_vault_file,
};

/// Current Unix time in milliseconds.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Serde helper for `[u8; 64]` signatures (hex in human-readable formats, bytes otherwise).
pub mod serde_bytes64 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8; 64], s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() { s.serialize_str(&hex::encode(v)) } else { s.serialize_bytes(v) }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 64], D::Error> {
        let bytes: Vec<u8> = if d.is_human_readable() {
            hex::decode(String::deserialize(d)?).map_err(serde::de::Error::custom)?
        } else {
            Deserialize::deserialize(d)?
        };
        bytes.try_into().map_err(|_| serde::de::Error::custom("expected 64 bytes"))
    }
}
