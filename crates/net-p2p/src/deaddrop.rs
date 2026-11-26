//! Zero-overlap offline store-and-forward "dead-drop" mailboxes.
//!
//! When a recipient (or a whole guild) is unreachable, the sender bundles every
//! unacknowledged envelope, encrypts the bundle, uploads the opaque blob anonymously
//! (Litterbox 72 h by default) and publishes a signed BEP-44 pointer into the target's
//! rotating, deterministic mailbox slot. The recipient later queries today's and
//! yesterday's slots — even if the sender has gone offline for good.
//!
//! * User targets: sealed-box encryption — an ephemeral X25519 key agrees with the
//!   recipient's static X25519 key, so even first-contact friend requests are private.
//! * Guild targets: a key derived from the guild secret.
//! * The bundle is signed by the sender's identity key inside the encryption.

use core_identity::crypto::{derive_key32, open, random_array, seal};
use core_identity::{Identity, PublicId, Signed};
use serde::{Deserialize, Serialize};
use storage_vault::{BlobHost, Retention};
use x25519_dalek::{PublicKey as XPublic, StaticSecret};
use zeroize::Zeroizing;

use crate::dht::{DhtStore, epoch_day, mailbox_seed, sender_hint, slot_public, stranger_salts};
use crate::wire::WireMessage;

const BUNDLE_DOMAIN: &str = "dead-drop-bundle-v1";
const MAX_BUNDLE: u64 = 64 * 1024 * 1024;

/// How long a dead-drop stays discoverable: custodians keep republishing its DHT pointer
/// for this long (the encrypted bundle itself lives 72 h on Litterbox).
pub const CUSTODY_TTL_MS: i64 = 48 * 60 * 60 * 1000;
/// Mailbox days a recipient checks (today and the two days before) — covers the 48 h window.
pub const POLL_DAYS: i64 = 3;

/// A self-contained, publicly republishable copy of a dead-drop pointer.
///
/// Mainline DHT nodes forget BEP-44 items after about two hours. Because a mailbox slot key is
/// derived from public data (target + day), *any* RustMesh peer holding this record can re-sign
/// and republish it, keeping the drop discoverable for [`CUSTODY_TTL_MS`] even after the sender
/// went offline. The pointer value is encrypted-bundle metadata only: custodians learn nothing
/// about the content and cannot forge it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustodyRecord {
    /// Slot material: the target's public key (users) or guild id bytes (guilds).
    pub material: Vec<u8>,
    pub day: i64,
    pub salt: Vec<u8>,
    /// The JSON-encoded [`DropPointer`].
    pub value: Vec<u8>,
    pub seq: i64,
    pub expires_at: i64,
}

impl CustodyRecord {
    /// Stable id (deduplication key).
    pub fn id(&self) -> String {
        let mut h = blake3::Hasher::new();
        h.update(&self.material);
        h.update(&self.day.to_be_bytes());
        h.update(&self.salt);
        h.update(&self.seq.to_be_bytes());
        h.finalize().to_hex()[..32].to_string()
    }

    /// Basic sanity limits for records received from peers.
    pub fn is_valid(&self, now_ms: i64) -> bool {
        self.material.len() <= 64
            && self.salt.len() <= 32
            && self.value.len() <= crate::dht::MAX_VALUE
            && self.expires_at > now_ms
            && self.expires_at <= now_ms + CUSTODY_TTL_MS + 3_600_000
            && serde_json::from_slice::<DropPointer>(&self.value).is_ok()
    }

    pub fn pointer(&self) -> Option<DropPointer> {
        serde_json::from_slice(&self.value).ok()
    }

    /// Re-sign and re-publish the pointer into its mailbox slot.
    pub async fn republish(&self, dht: &dyn DhtStore) -> Result<(), DeadDropError> {
        dht.put(mailbox_seed(&self.material, self.day), &self.salt, self.value.clone(), self.seq).await?;
        Ok(())
    }
}

/// Who a dead-drop is addressed to.
#[derive(Clone, Debug)]
pub enum DropTarget {
    User { pubkey: PublicId, x25519: [u8; 32] },
    Guild { guild_id: String, secret: [u8; 32] },
}

impl DropTarget {
    pub fn slot_material(&self) -> Vec<u8> {
        match self {
            DropTarget::User { pubkey, .. } => pubkey.as_bytes().to_vec(),
            DropTarget::Guild { guild_id, .. } => guild_id.as_bytes().to_vec(),
        }
    }
}

/// The BEP-44 pointer value (≤ 1000 bytes).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropPointer {
    pub v: u8,
    pub url: String,
    /// Ephemeral X25519 public key (user targets only), hex.
    pub eph: Option<String>,
    pub seq: i64,
}

#[derive(Serialize, Deserialize)]
struct BundleBody {
    target: String,
    created_at: i64,
    /// Postcard-encoded [`WireMessage`] frames, base64.
    frames: Vec<String>,
}

/// Errors from dead-drop operations.
#[derive(Debug, thiserror::Error)]
pub enum DeadDropError {
    #[error("DHT: {0}")]
    Dht(#[from] crate::dht::DhtError),
    #[error("storage: {0}")]
    Storage(#[from] storage_vault::StorageError),
    #[error("bundle could not be decrypted or verified")]
    Invalid,
    #[error("encoding: {0}")]
    Encoding(String),
}

/// How the pointer salt is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaltKind {
    /// Per-sender salt: used when the recipient knows us.
    Sender,
    /// One of the shared stranger salts: first-contact friend requests.
    Stranger,
}

fn bundle_key_user(shared: &[u8; 32], eph_pub: &[u8; 32], target: &PublicId) -> Zeroizing<[u8; 32]> {
    let mut info = b"rustmesh dead-drop user v1".to_vec();
    info.extend_from_slice(eph_pub);
    info.extend_from_slice(target.as_bytes());
    derive_key32(b"rustmesh dead-drop", shared, &info)
}

fn bundle_key_guild(secret: &[u8; 32], guild_id: &str) -> Zeroizing<[u8; 32]> {
    derive_key32(b"rustmesh dead-drop", secret, format!("guild {guild_id}").as_bytes())
}

fn target_label(t: &DropTarget) -> String {
    match t {
        DropTarget::User { pubkey, .. } => format!("user:{}", pubkey.to_hex()),
        DropTarget::Guild { guild_id, .. } => format!("guild:{guild_id}"),
    }
}

/// Encrypt and upload a bundle of frames, then publish the pointer. Returns the pointer.
pub async fn publish(
    dht: &dyn DhtStore,
    host: &dyn BlobHost,
    sender: &Identity,
    target: &DropTarget,
    frames: &[WireMessage],
    salt_kind: SaltKind,
    now_ms: i64,
) -> Result<(DropPointer, CustodyRecord), DeadDropError> {
    let encoded: Vec<String> = frames
        .iter()
        .map(|f| postcard::to_stdvec(f).map(|b| data_encoding::BASE64.encode(&b)))
        .collect::<Result<_, _>>()
        .map_err(|e| DeadDropError::Encoding(e.to_string()))?;
    let body = BundleBody { target: target_label(target), created_at: now_ms, frames: encoded };
    let signed = Signed::sign(sender, BUNDLE_DOMAIN, &body);
    let plain = serde_json::to_vec(&signed).map_err(|e| DeadDropError::Encoding(e.to_string()))?;
    let (blob, eph) = match target {
        DropTarget::User { pubkey, x25519 } => {
            let eph_secret = StaticSecret::from(random_array::<32>());
            let eph_pub = XPublic::from(&eph_secret).to_bytes();
            let shared = Zeroizing::new(eph_secret.diffie_hellman(&XPublic::from(*x25519)).to_bytes());
            let key = bundle_key_user(&shared, &eph_pub, pubkey);
            (seal(&key, &plain, BUNDLE_DOMAIN.as_bytes()), Some(hex::encode(eph_pub)))
        }
        DropTarget::Guild { guild_id, secret } => {
            let key = bundle_key_guild(secret, guild_id);
            (seal(&key, &plain, BUNDLE_DOMAIN.as_bytes()), None)
        }
    };
    let location = host.put(blob, Retention::Ephemeral72h).await?;
    let pointer = DropPointer { v: 1, url: location.url, eph, seq: now_ms };
    let value = serde_json::to_vec(&pointer).map_err(|e| DeadDropError::Encoding(e.to_string()))?;
    let material = target.slot_material();
    let seed = mailbox_seed(&material, epoch_day(now_ms));
    let salt: Vec<u8> = match salt_kind {
        SaltKind::Sender => sender_hint(sender.public_id().as_bytes(), &material).to_vec(),
        SaltKind::Stranger => {
            let salts = stranger_salts();
            salts[(random_array::<1>()[0] as usize) % salts.len()].clone()
        }
    };
    dht.put(seed, &salt, value.clone(), now_ms).await?;
    let record = CustodyRecord { material, day: epoch_day(now_ms), salt, value, seq: now_ms, expires_at: now_ms + CUSTODY_TTL_MS };
    Ok((pointer, record))
}

/// A decrypted, verified bundle.
#[derive(Debug)]
pub struct ReceivedBundle {
    pub sender: PublicId,
    pub url: String,
    pub frames: Vec<WireMessage>,
}

/// Fetch, decrypt and verify the bundle a pointer refers to.
pub async fn fetch_pointer(
    host: &dyn BlobHost,
    me: &Identity,
    target: &DropTarget,
    pointer: &DropPointer,
) -> Result<ReceivedBundle, DeadDropError> {
    let blob = host.get(&pointer.url, MAX_BUNDLE).await?;
    let plain = match target {
        DropTarget::User { pubkey, .. } => {
            let eph: [u8; 32] = hex::decode(pointer.eph.as_deref().ok_or(DeadDropError::Invalid)?)
                .ok()
                .and_then(|v| v.try_into().ok())
                .ok_or(DeadDropError::Invalid)?;
            let shared = me.diffie_hellman(&eph);
            let key = bundle_key_user(&shared, &eph, pubkey);
            open(&key, &blob, BUNDLE_DOMAIN.as_bytes()).map_err(|_| DeadDropError::Invalid)?
        }
        DropTarget::Guild { guild_id, secret } => {
            let key = bundle_key_guild(secret, guild_id);
            open(&key, &blob, BUNDLE_DOMAIN.as_bytes()).map_err(|_| DeadDropError::Invalid)?
        }
    };
    let signed: Signed<BundleBody> = serde_json::from_slice(&plain).map_err(|_| DeadDropError::Invalid)?;
    let body = signed.verify(BUNDLE_DOMAIN).map_err(|_| DeadDropError::Invalid)?;
    if body.target != target_label(target) {
        return Err(DeadDropError::Invalid);
    }
    let frames = body
        .frames
        .iter()
        .filter_map(|f| data_encoding::BASE64.decode(f.as_bytes()).ok())
        .filter_map(|b| postcard::from_bytes::<WireMessage>(&b).ok())
        .collect();
    Ok(ReceivedBundle { sender: signed.signer, url: pointer.url.clone(), frames })
}

/// Query today's and yesterday's mailbox slots for the given senders (plus the stranger
/// salts for user targets) and return every bundle that decrypts and verifies.
pub async fn collect(
    dht: &dyn DhtStore,
    host: &dyn BlobHost,
    me: &Identity,
    target: &DropTarget,
    known_senders: &[PublicId],
    now_ms: i64,
) -> Vec<ReceivedBundle> {
    let material = target.slot_material();
    let mut salts: Vec<Vec<u8>> = known_senders.iter().map(|s| sender_hint(s.as_bytes(), &material).to_vec()).collect();
    if matches!(target, DropTarget::User { .. }) {
        salts.extend(stranger_salts());
    }
    let today = epoch_day(now_ms);
    // Query every (day, salt) slot concurrently; DHT lookups dominate latency.
    let lookups = (0..POLL_DAYS).map(|d| today - d).flat_map(|day| {
        let slot = slot_public(&mailbox_seed(&material, day));
        salts.iter().map(move |salt| async move { dht.get(slot, salt).await.ok().flatten() })
    });
    let records = futures::future::join_all(lookups).await;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for rec in records.into_iter().flatten() {
        let Ok(pointer) = serde_json::from_slice::<DropPointer>(&rec.value) else { continue };
        if !seen.insert(pointer.url.clone()) {
            continue;
        }
        match fetch_pointer(host, me, target, &pointer).await {
            Ok(b) => out.push(b),
            Err(e) => tracing::debug!(error = %e, url = %pointer.url, "ignoring dead-drop bundle"),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dht::MemoryDht;
    use storage_vault::LocalDirHost;

    #[tokio::test]
    async fn user_dead_drop_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let host = LocalDirHost::new(dir.path()).unwrap();
        let dht = MemoryDht::default();
        let alice = Identity::generate();
        let bob = Identity::generate();
        let target = DropTarget::User { pubkey: bob.public_id(), x25519: bob.x25519_public() };
        publish(&dht, &host, &alice, &target, &[WireMessage::Ping(9)], SaltKind::Sender, 1_000_000).await.unwrap();
        // Bob polls the next day (yesterday's slot still checked).
        let got = collect(&dht, &host, &bob, &target, &[alice.public_id()], 1_000_000 + 86_400_000).await;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].sender, alice.public_id());
        assert!(matches!(got[0].frames[0], WireMessage::Ping(9)));
        // Mallory, holding the same pointer, cannot decrypt.
        let mallory = Identity::generate();
        assert!(collect(&dht, &host, &mallory, &target, &[alice.public_id()], 1_000_000).await.is_empty());
    }

    #[tokio::test]
    async fn stranger_and_guild_drops() {
        let dir = tempfile::tempdir().unwrap();
        let host = LocalDirHost::new(dir.path()).unwrap();
        let dht = MemoryDht::default();
        let alice = Identity::generate();
        let bob = Identity::generate();
        let user = DropTarget::User { pubkey: bob.public_id(), x25519: bob.x25519_public() };
        publish(&dht, &host, &alice, &user, &[WireMessage::ProfileRequest], SaltKind::Stranger, 5).await.unwrap();
        assert_eq!(collect(&dht, &host, &bob, &user, &[], 5).await.len(), 1, "stranger salts are always polled");
        let guild = DropTarget::Guild { guild_id: "g1".into(), secret: [4u8; 32] };
        publish(&dht, &host, &alice, &guild, &[WireMessage::Ping(1)], SaltKind::Sender, 5).await.unwrap();
        assert_eq!(collect(&dht, &host, &bob, &guild, &[alice.public_id()], 5).await.len(), 1);
        let wrong = DropTarget::Guild { guild_id: "g1".into(), secret: [5u8; 32] };
        assert!(collect(&dht, &host, &bob, &wrong, &[alice.public_id()], 5).await.is_empty());
    }

    #[tokio::test]
    async fn custody_keeps_drop_alive_for_two_days() {
        let dir = tempfile::tempdir().unwrap();
        let host = LocalDirHost::new(dir.path()).unwrap();
        let dht = MemoryDht::default();
        let alice = Identity::generate();
        let bob = Identity::generate();
        let target = DropTarget::User { pubkey: bob.public_id(), x25519: bob.x25519_public() };
        let t0 = 10 * 86_400_000;
        let (_, record) = publish(&dht, &host, &alice, &target, &[WireMessage::Ping(3)], SaltKind::Sender, t0).await.unwrap();
        assert_eq!(record.expires_at - t0, CUSTODY_TTL_MS);
        // ~47 hours later the DHT has long forgotten the pointer.
        dht.clear();
        let later = t0 + 47 * 3_600_000;
        assert!(collect(&dht, &host, &bob, &target, &[alice.public_id()], later).await.is_empty());
        // A custodian republishes it; Bob (checking the last three mailbox days) finds it.
        assert!(record.is_valid(later));
        record.republish(&dht).await.unwrap();
        let got = collect(&dht, &host, &bob, &target, &[alice.public_id()], later).await;
        assert_eq!(got.len(), 1);
        // After the 48 h window the record is refused by peers.
        assert!(!record.is_valid(t0 + CUSTODY_TTL_MS + 1));
    }
}
