//! Seed-sovereign identity: a 12-word BIP-39 mnemonic deterministically derives every key.
//!
//! There is no server-side account. Losing both the mnemonic and the local vault
//! password makes the identity (and every guild it owns) permanently unrecoverable.

use std::fmt;
use std::str::FromStr;

use bip39::{Language, Mnemonic};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey as XPublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::crypto::{derive_key32, random_array};

/// Number of words in a RustMesh recovery phrase.
pub const MNEMONIC_WORDS: usize = 12;

const KDF_SALT: &[u8] = b"rustmesh identity v1";

/// Errors raised while creating or using an identity.
#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("invalid recovery phrase: {0}")]
    InvalidMnemonic(String),
    #[error("recovery phrase must contain exactly {MNEMONIC_WORDS} words, got {0}")]
    WrongWordCount(usize),
    #[error("invalid public key")]
    InvalidPublicKey,
    #[error("invalid signature")]
    InvalidSignature,
    #[error("invalid display name: {0}")]
    InvalidNickname(&'static str),
    #[error("invalid username: use 3–32 characters a–z, 0–9, _ and .")]
    InvalidHandle,
}

/// An Ed25519 public key that identifies a user (and their iroh endpoint) on the network.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PublicId(pub [u8; 32]);

impl PublicId {
    /// Parse from raw bytes, rejecting points that are not valid Ed25519 keys.
    pub fn from_bytes(bytes: [u8; 32]) -> Result<Self, IdentityError> {
        VerifyingKey::from_bytes(&bytes).map_err(|_| IdentityError::InvalidPublicKey)?;
        Ok(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Human-comparable key fingerprint (`ab12 cd34 ef56 7890`), for verifying a friend in person.
    pub fn fingerprint(&self) -> String {
        let h = hex::encode(&blake3::hash(&self.0).as_bytes()[..8]);
        h.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join(" ")
    }

    /// Lowercase hex encoding.
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    /// First 8 hex characters; used in IPC socket names and logs.
    pub fn short(&self) -> String {
        hex::encode(&self.0[..4])
    }

    /// Verify an Ed25519 signature produced by the owner of this key.
    pub fn verify(&self, message: &[u8], signature: &[u8; 64]) -> Result<(), IdentityError> {
        let vk = VerifyingKey::from_bytes(&self.0).map_err(|_| IdentityError::InvalidPublicKey)?;
        vk.verify(message, &Signature::from_bytes(signature)).map_err(|_| IdentityError::InvalidSignature)
    }
}

impl fmt::Debug for PublicId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicId({})", self.short())
    }
}

impl fmt::Display for PublicId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl FromStr for PublicId {
    type Err = IdentityError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = hex::decode(s.trim()).map_err(|_| IdentityError::InvalidPublicKey)?;
        let arr: [u8; 32] = bytes.try_into().map_err(|_| IdentityError::InvalidPublicKey)?;
        Self::from_bytes(arr)
    }
}

impl Serialize for PublicId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() { s.serialize_str(&self.to_hex()) } else { s.serialize_bytes(&self.0) }
    }
}

impl<'de> Deserialize<'de> for PublicId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if d.is_human_readable() {
            let s = String::deserialize(d)?;
            s.parse().map_err(serde::de::Error::custom)
        } else {
            let bytes: Vec<u8> = serde::Deserialize::deserialize(d)?;
            let arr: [u8; 32] = bytes.try_into().map_err(|_| serde::de::Error::custom("public key must be 32 bytes"))?;
            Ok(PublicId(arr))
        }
    }
}

/// Validate a display name: 1–32 UTF-8 characters, no control characters, no leading or
/// trailing whitespace. Display names are free-form and not unique.
pub fn validate_display_name(name: &str) -> Result<(), IdentityError> {
    let count = name.chars().count();
    if count == 0 {
        return Err(IdentityError::InvalidNickname("empty"));
    }
    if count > 32 {
        return Err(IdentityError::InvalidNickname("longer than 32 characters"));
    }
    if name.trim() != name {
        return Err(IdentityError::InvalidNickname("leading or trailing whitespace"));
    }
    if name.chars().any(char::is_control) {
        return Err(IdentityError::InvalidNickname("control characters"));
    }
    Ok(())
}

/// A username: the unique handle friends use to add you (shown as `@name`).
///
/// 3–32 characters from `a–z`, `0–9`, `_` and `.`; no leading/trailing `.` and no `..`.
/// Input is case-insensitive and may start with `@`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, PartialOrd, Ord)]
pub struct Username(String);

impl Username {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Deterministic DHT lookup slot: `BLAKE3("user-lookup:" + username)`.
    pub fn lookup_slot(&self) -> [u8; 32] {
        *blake3::hash(format!("user-lookup:{}", self.0).as_bytes()).as_bytes()
    }

    /// A suggested username derived from a display name (`"Ömer Çağrı"` → `"omer.cagri"`).
    pub fn suggest(display_name: &str) -> String {
        let map = |c: char| match c {
            'ç' | 'Ç' => 'c',
            'ğ' | 'Ğ' => 'g',
            'ı' | 'İ' | 'I' => 'i',
            'ö' | 'Ö' => 'o',
            'ş' | 'Ş' => 's',
            'ü' | 'Ü' => 'u',
            c => c.to_ascii_lowercase(),
        };
        let mut out = String::new();
        for c in display_name.chars().map(map) {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
                out.push(c);
            } else if (c == ' ' || c == '.' || c == '-') && !out.is_empty() && !out.ends_with('.') {
                out.push('.');
            }
        }
        let mut out = out.trim_matches('.').chars().take(32).collect::<String>();
        while out.len() < 3 {
            out.push('_');
        }
        out
    }
}

impl fmt::Display for Username {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "@{}", self.0)
    }
}

impl FromStr for Username {
    type Err = IdentityError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim().trim_start_matches('@').to_lowercase();
        let n = s.chars().count();
        let ok_chars = s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
        if !(3..=32).contains(&n) || !ok_chars || s.starts_with('.') || s.ends_with('.') || s.contains("..") {
            return Err(IdentityError::InvalidHandle);
        }
        Ok(Username(s))
    }
}

/// The full secret identity. All secret material is zeroized on drop.
pub struct Identity {
    mnemonic: Zeroizing<String>,
    master_seed: Zeroizing<[u8; 64]>,
    signing: SigningKey,
    dh_secret: StaticSecret,
}

impl Identity {
    /// Generate a fresh identity with 128 bits of OS entropy (12 words).
    pub fn generate() -> Self {
        let entropy = Zeroizing::new(random_array::<16>());
        let mnemonic =
            Mnemonic::from_entropy_in(Language::English, entropy.as_ref()).expect("16 bytes of entropy is always a valid 12-word mnemonic");
        Self::from_mnemonic(&mnemonic)
    }

    /// Restore from a recovery phrase (case and whitespace insensitive).
    pub fn from_phrase(phrase: &str) -> Result<Self, IdentityError> {
        let normalized = Zeroizing::new(phrase.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>().join(" "));
        let words = normalized.split(' ').filter(|w| !w.is_empty()).count();
        if words != MNEMONIC_WORDS {
            return Err(IdentityError::WrongWordCount(words));
        }
        let mnemonic =
            Mnemonic::parse_in_normalized(Language::English, &normalized).map_err(|e| IdentityError::InvalidMnemonic(e.to_string()))?;
        Ok(Self::from_mnemonic(&mnemonic))
    }

    fn from_mnemonic(mnemonic: &Mnemonic) -> Self {
        let master_seed = Zeroizing::new(mnemonic.to_seed_normalized(""));
        let ed_bytes = derive_key32(KDF_SALT, master_seed.as_ref(), b"ed25519 signing key");
        let x_bytes = derive_key32(KDF_SALT, master_seed.as_ref(), b"x25519 dm key");
        Self {
            mnemonic: Zeroizing::new(mnemonic.to_string()),
            master_seed,
            signing: SigningKey::from_bytes(&ed_bytes),
            dh_secret: StaticSecret::from(*x_bytes),
        }
    }

    /// Whether `phrase` is a structurally valid 12-word English BIP-39 phrase.
    pub fn is_valid_phrase(phrase: &str) -> bool {
        Self::from_phrase(phrase).is_ok()
    }

    /// The recovery phrase. Handle with extreme care.
    pub fn phrase(&self) -> &str {
        &self.mnemonic
    }

    /// The recovery phrase split into words.
    pub fn words(&self) -> Vec<&str> {
        self.mnemonic.split(' ').collect()
    }

    pub fn public_id(&self) -> PublicId {
        PublicId(self.signing.verifying_key().to_bytes())
    }

    /// The X25519 public key used for 1-on-1 DM key agreement.
    pub fn x25519_public(&self) -> [u8; 32] {
        XPublicKey::from(&self.dh_secret).to_bytes()
    }

    /// Raw X25519 Diffie-Hellman with a peer's public key.
    pub fn diffie_hellman(&self, peer_x25519: &[u8; 32]) -> Zeroizing<[u8; 32]> {
        let shared = self.dh_secret.diffie_hellman(&XPublicKey::from(*peer_x25519));
        Zeroizing::new(shared.to_bytes())
    }

    /// Sign arbitrary bytes with the identity key.
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing.sign(message).to_bytes()
    }

    /// The Ed25519 secret scalar seed; this directly becomes the iroh node secret key.
    pub fn node_secret_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.signing.to_bytes())
    }

    /// Derive an application-specific 32-byte key from the master seed
    /// (e.g. the SQLCipher database key). Domain-separated by `purpose`.
    pub fn derive_subkey(&self, purpose: &str) -> Zeroizing<[u8; 32]> {
        derive_key32(KDF_SALT, self.master_seed.as_ref(), purpose.as_bytes())
    }
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity").field("public_id", &self.public_id()).finish_non_exhaustive()
    }
}

/// Derive a DM conversation key between two identities (symmetric in the two parties).
pub fn dm_conversation_key(me: &Identity, peer: &PublicId, peer_x25519: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let shared = me.diffie_hellman(peer_x25519);
    let (a, b) = if me.public_id() < *peer { (me.public_id(), *peer) } else { (*peer, me.public_id()) };
    let mut info = Vec::with_capacity(64 + 16);
    info.extend_from_slice(b"rustmesh dm v1");
    info.extend_from_slice(a.as_bytes());
    info.extend_from_slice(b.as_bytes());
    derive_key32(b"rustmesh dm", shared.as_ref(), &info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_and_restore_is_deterministic() {
        let a = Identity::generate();
        assert_eq!(a.words().len(), 12);
        let b = Identity::from_phrase(&a.phrase().to_uppercase()).unwrap();
        assert_eq!(a.public_id(), b.public_id());
        assert_eq!(a.x25519_public(), b.x25519_public());
    }

    #[test]
    fn rejects_bad_phrases() {
        assert!(matches!(Identity::from_phrase("abandon abandon"), Err(IdentityError::WrongWordCount(2))));
        let bad = "abandon ".repeat(12);
        assert!(Identity::from_phrase(&bad).is_err(), "checksum must fail");
    }

    #[test]
    fn signatures_verify() {
        let id = Identity::generate();
        let sig = id.sign(b"msg");
        id.public_id().verify(b"msg", &sig).unwrap();
        assert!(id.public_id().verify(b"other", &sig).is_err());
    }

    #[test]
    fn usernames() {
        let u: Username = "@Ada_K.Dev".parse().unwrap();
        assert_eq!(u.as_str(), "ada_k.dev");
        assert_eq!(u.to_string(), "@ada_k.dev");
        assert_ne!(u.lookup_slot(), "@other".parse::<Username>().unwrap().lookup_slot());
        for bad in ["ab", ".dot", "dot.", "a..b", "has space", "ümit", &"x".repeat(33)] {
            assert!(bad.parse::<Username>().is_err(), "{bad} should be rejected");
        }
        assert_eq!(Username::suggest("Ömer Çağrı"), "omer.cagri");
        assert!(Username::suggest("Ö").parse::<Username>().is_ok());
    }

    #[test]
    fn dm_key_is_symmetric() {
        let a = Identity::generate();
        let b = Identity::generate();
        let k1 = dm_conversation_key(&a, &b.public_id(), &b.x25519_public());
        let k2 = dm_conversation_key(&b, &a.public_id(), &a.x25519_public());
        assert_eq!(*k1, *k2);
    }

    #[test]
    fn display_name_rules() {
        assert!(validate_display_name("Ada").is_ok());
        assert!(validate_display_name("Ömer Çağrı 🦀").is_ok());
        assert!(validate_display_name("").is_err());
        assert!(validate_display_name(&"x".repeat(33)).is_err());
        assert!(validate_display_name(" pad").is_err());
    }
}
