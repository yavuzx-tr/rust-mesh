//! Short human-readable guild invite codes (`RM-XXXX-XXXX`) backed by an encrypted manifest.
//!
//! The code is the *only* secret. From it we derive (after Argon2id stretching, which makes
//! offline enumeration of the 40-bit code space from scraped DHT data expensive):
//!
//! * `dht_slot_seed` — seed of the Ed25519 key that signs the BEP-44 DHT record,
//! * `manifest_key`  — XChaCha20-Poly1305 key for the ~600 B encrypted [`InviteManifest`].
//!
//! The opaque ciphertext is uploaded anonymously (Catbox.moe for permanent codes,
//! Litterbox/0x0.st for expiring ones) and its URL published in the DHT slot.

use std::fmt;
use std::str::FromStr;

use argon2::{Algorithm, Argon2, Params, Version};
use core_identity::crypto::{hkdf_blake3, open, random_array, seal};
use core_identity::{Identity, PublicId, Signed};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::guild::{GuildState, SignedGuildOp};
use crate::permissions::Permissions;

/// Signature domain for invite manifests.
pub const INVITE_DOMAIN: &str = "invite-manifest-v1";
/// Alphabet without ambiguous characters (no 0/O, 1/I).
pub const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const MANIFEST_AAD: &[u8] = b"rustmesh-invite-manifest-v1";

/// Max-uses choices offered in the UI (`None` = unlimited).
pub const MAX_USES_CHOICES: [Option<u32>; 5] = [None, Some(1), Some(5), Some(25), Some(100)];
/// Expiry choices in seconds (`None` = never).
pub const EXPIRY_CHOICES: [Option<i64>; 4] = [None, Some(3600), Some(86_400), Some(7 * 86_400)];

/// Errors in invite handling.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InviteError {
    #[error("malformed invite code, expected RM-XXXX-XXXX")]
    Malformed,
    #[error("invite manifest could not be decrypted (wrong code?)")]
    Decrypt,
    #[error("invite signature is invalid")]
    BadSignature,
    #[error("invite has expired")]
    Expired,
    #[error("invite has been revoked")]
    Revoked,
    #[error("invite has reached its maximum number of uses")]
    Exhausted,
    #[error("inviter is not allowed to create invites")]
    Forbidden,
}

/// A parsed invite code. Displayed as `RM-XXXX-XXXX`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct InviteCode(String);

impl InviteCode {
    /// A fresh random code (40 bits).
    pub fn generate() -> Self {
        let bytes = random_array::<8>();
        let s: String = bytes.iter().map(|b| ALPHABET[(*b & 31) as usize] as char).collect();
        InviteCode(s)
    }

    /// The 8 code characters without prefix or dashes.
    pub fn raw(&self) -> &str {
        &self.0
    }

    /// Argon2id-stretched secret from which slot and manifest keys are derived.
    fn stretched(&self) -> Zeroizing<[u8; 32]> {
        let params = Params::new(19 * 1024, 2, 1, Some(32)).expect("static params");
        let mut out = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(self.0.as_bytes(), b"rustmesh-invite-salt-v1", out.as_mut())
            .expect("argon2 with static params");
        out
    }

    /// Derive `(dht_slot_seed, manifest_key)`.
    pub fn derive_keys(&self) -> (Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>) {
        let s = self.stretched();
        let mut slot = Zeroizing::new([0u8; 32]);
        let mut key = Zeroizing::new([0u8; 32]);
        hkdf_blake3(b"rustmesh invite", s.as_ref(), b"dht slot seed", slot.as_mut());
        hkdf_blake3(b"rustmesh invite", s.as_ref(), b"manifest key", key.as_mut());
        (slot, key)
    }
}

impl fmt::Display for InviteCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RM-{}-{}", &self.0[..4], &self.0[4..])
    }
}

impl fmt::Debug for InviteCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InviteCode(RM-****-****)")
    }
}

impl FromStr for InviteCode {
    type Err = InviteError;
    /// Accepts `RM-8F9A-2K7P`, `rm8f9a2k7p`, or a `rustmesh://invite/RM-…` link.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        let s = s.rsplit('/').next().unwrap_or(s);
        let cleaned: String = s.chars().filter(|c| *c != '-' && !c.is_whitespace()).collect::<String>().to_ascii_uppercase();
        let body = cleaned.strip_prefix("RM").ok_or(InviteError::Malformed)?;
        if body.len() != 8 || !body.bytes().all(|b| ALPHABET.contains(&b)) {
            return Err(InviteError::Malformed);
        }
        Ok(InviteCode(body.to_string()))
    }
}

/// The decrypted invite manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteManifest {
    pub invite_id: String,
    pub guild_id: String,
    pub guild_name: String,
    pub guild_icon_url: Option<String>,
    /// Guild secret used to derive public-channel keys. Hex.
    pub guild_secret: String,
    pub inviter: PublicId,
    /// The `CreateInvite` op, so joiners and peers can count uses and check revocation.
    pub create_op: SignedGuildOp,
    /// Optional proof that the inviter may create invites (a GrantRole certificate).
    pub inviter_role_cert: Option<SignedGuildOp>,
    /// iroh endpoint tickets / ids of peers to dial first.
    pub bootstrap_peers: Vec<String>,
    pub max_uses: Option<u32>,
    pub expires_at: Option<i64>,
    pub created_at: i64,
}

impl InviteManifest {
    pub fn guild_secret_bytes(&self) -> Option<[u8; 32]> {
        hex::decode(&self.guild_secret).ok()?.try_into().ok()
    }

    /// Check expiry and, if the local guild state is available, revocation and use counts.
    pub fn check_usable(&self, now: i64, state: Option<&GuildState>) -> Result<(), InviteError> {
        if self.expires_at.is_some_and(|e| now > e) {
            return Err(InviteError::Expired);
        }
        if let Some(state) = state {
            if let Some(rec) = state.invites.get(&self.invite_id) {
                if rec.revoked {
                    return Err(InviteError::Revoked);
                }
                if rec.max_uses.is_some_and(|m| rec.uses >= m) {
                    return Err(InviteError::Exhausted);
                }
            }
            if !state.has_permission(&self.inviter, Permissions::CREATE_INVITE) {
                return Err(InviteError::Forbidden);
            }
        }
        Ok(())
    }
}

/// Seal a signed manifest under the code-derived key.
pub fn seal_manifest(identity: &Identity, code: &InviteCode, manifest: &InviteManifest) -> Vec<u8> {
    let signed = Signed::sign(identity, INVITE_DOMAIN, manifest);
    let (_, key) = code.derive_keys();
    let plain = serde_json::to_vec(&signed).expect("serializable");
    seal(&key, &plain, MANIFEST_AAD)
}

/// Decrypt and verify a sealed manifest.
pub fn open_manifest(code: &InviteCode, sealed: &[u8]) -> Result<InviteManifest, InviteError> {
    let (_, key) = code.derive_keys();
    let plain = open(&key, sealed, MANIFEST_AAD).map_err(|_| InviteError::Decrypt)?;
    let signed: Signed<InviteManifest> = serde_json::from_slice(&plain).map_err(|_| InviteError::Decrypt)?;
    let manifest = signed.verify(INVITE_DOMAIN).map_err(|_| InviteError::BadSignature)?;
    if manifest.inviter != signed.signer {
        return Err(InviteError::BadSignature);
    }
    let op = manifest.create_op.verify(crate::guild::GUILD_OP_DOMAIN).map_err(|_| InviteError::BadSignature)?;
    if op.guild_id != manifest.guild_id || manifest.create_op.signer != manifest.inviter {
        return Err(InviteError::BadSignature);
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guild::{GuildOpKind, genesis_ops, sign_op};

    #[test]
    fn code_format_and_parsing() {
        let c = InviteCode::generate();
        let s = c.to_string();
        assert!(s.starts_with("RM-") && s.len() == 12);
        assert_eq!(s.parse::<InviteCode>().unwrap(), c);
        assert_eq!(s.to_lowercase().replace('-', "").parse::<InviteCode>().unwrap(), c);
        assert_eq!(format!("rustmesh://invite/{s}").parse::<InviteCode>().unwrap(), c);
        assert!("RM-0000-1111".parse::<InviteCode>().is_err());
        assert!("XX-ABCD-EFGH".parse::<InviteCode>().is_err());
        assert_eq!("RM-8F9A-2K7P".parse::<InviteCode>().unwrap().raw(), "8F9A2K7P");
    }

    #[test]
    fn manifest_roundtrip_and_wrong_code() {
        let owner = Identity::generate();
        let (gid, ops) = genesis_ops(&owner, "Guild", 1);
        let create =
            sign_op(&owner, &gid, 5, GuildOpKind::CreateInvite { invite_id: "inv".into(), max_uses: Some(5), expires_at: Some(1000) });
        let manifest = InviteManifest {
            invite_id: "inv".into(),
            guild_id: gid.clone(),
            guild_name: "Guild".into(),
            guild_icon_url: None,
            guild_secret: hex::encode([1u8; 32]),
            inviter: owner.public_id(),
            create_op: create.clone(),
            inviter_role_cert: None,
            bootstrap_peers: vec!["node-a".into()],
            max_uses: Some(5),
            expires_at: Some(1000),
            created_at: 5,
        };
        let code = InviteCode::generate();
        let sealed = seal_manifest(&owner, &code, &manifest);
        assert!(sealed.len() < 4096);
        let opened = open_manifest(&code, &sealed).unwrap();
        assert_eq!(opened, manifest);
        assert_eq!(open_manifest(&InviteCode::generate(), &sealed).unwrap_err(), InviteError::Decrypt);

        let mut all = ops.clone();
        all.push(create);
        let state = GuildState::from_ops(&gid, &all).unwrap();
        assert!(opened.check_usable(10, Some(&state)).is_ok());
        assert_eq!(opened.check_usable(2000, Some(&state)).unwrap_err(), InviteError::Expired);
        all.push(sign_op(&owner, &gid, 6, GuildOpKind::RevokeInvite { invite_id: "inv".into() }));
        let revoked = GuildState::from_ops(&gid, &all).unwrap();
        assert_eq!(opened.check_usable(10, Some(&revoked)).unwrap_err(), InviteError::Revoked);
    }

    #[test]
    fn key_derivation_is_deterministic() {
        let c: InviteCode = "RM-8F9A-2K7P".parse().unwrap();
        let (s1, k1) = c.derive_keys();
        let (s2, k2) = c.derive_keys();
        assert_eq!(*s1, *s2);
        assert_eq!(*k1, *k2);
        assert_ne!(*s1, *k1);
    }
}
