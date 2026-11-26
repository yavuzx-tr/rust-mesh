//! BitTorrent Mainline DHT (BEP-44 mutable items) for address records, `Nick#XXXX`
//! lookup, invite slots and offline dead-drop mailboxes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ed25519_dalek::SigningKey;
use futures::future::BoxFuture;

/// BEP-44 values are limited to 1000 bytes.
pub const MAX_VALUE: usize = 1000;

/// Errors from the DHT layer.
#[derive(Debug, thiserror::Error)]
pub enum DhtError {
    #[error("value too large for BEP-44 ({0} > 1000 bytes)")]
    TooLarge(usize),
    #[error("DHT put failed: {0}")]
    Put(String),
    #[error("DHT I/O: {0}")]
    Io(#[from] std::io::Error),
}

/// A BEP-44 mutable record fetched from the DHT.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DhtRecord {
    pub value: Vec<u8>,
    pub seq: i64,
}

/// Storage for signed mutable records. `signer_seed` is the Ed25519 seed of the slot key.
pub trait DhtStore: Send + Sync {
    fn put<'a>(&'a self, signer_seed: [u8; 32], salt: &'a [u8], value: Vec<u8>, seq: i64) -> BoxFuture<'a, Result<(), DhtError>>;
    fn get<'a>(&'a self, public_key: [u8; 32], salt: &'a [u8]) -> BoxFuture<'a, Result<Option<DhtRecord>, DhtError>>;
}

pub type SharedDht = Arc<dyn DhtStore>;

/// Public key of a slot seed.
pub fn slot_public(seed: &[u8; 32]) -> [u8; 32] {
    SigningKey::from_bytes(seed).verifying_key().to_bytes()
}

/// The real Mainline DHT client.
pub struct MainlineDht {
    dht: mainline::async_dht::AsyncDht,
}

impl MainlineDht {
    /// Join the public BitTorrent DHT.
    pub fn public() -> Result<Self, DhtError> {
        Ok(Self { dht: mainline::Dht::client()?.as_async() })
    }

    /// Join a specific network (e.g. a local `mainline::Testnet`).
    pub fn with_bootstrap(bootstrap: &[String]) -> Result<Self, DhtError> {
        let dht = mainline::Dht::builder().bootstrap(bootstrap).build()?;
        Ok(Self { dht: dht.as_async() })
    }

    pub async fn bootstrapped(&self) -> bool {
        self.dht.bootstrapped().await
    }
}

impl DhtStore for MainlineDht {
    fn put<'a>(&'a self, signer_seed: [u8; 32], salt: &'a [u8], value: Vec<u8>, seq: i64) -> BoxFuture<'a, Result<(), DhtError>> {
        Box::pin(async move {
            if value.len() > MAX_VALUE {
                return Err(DhtError::TooLarge(value.len()));
            }
            let salt = (!salt.is_empty()).then_some(salt);
            let item = mainline::MutableItem::new(SigningKey::from_bytes(&signer_seed), &value, seq, salt);
            self.dht.put_mutable(item, None).await.map_err(|e| DhtError::Put(e.to_string()))?;
            Ok(())
        })
    }

    fn get<'a>(&'a self, public_key: [u8; 32], salt: &'a [u8]) -> BoxFuture<'a, Result<Option<DhtRecord>, DhtError>> {
        Box::pin(async move {
            let salt = (!salt.is_empty()).then_some(salt);
            Ok(self
                .dht
                .get_mutable_most_recent(&public_key, salt)
                .await
                .map(|item| DhtRecord { value: item.value().to_vec(), seq: item.seq() }))
        })
    }
}

/// In-process DHT for unit tests and offline sandboxes. Keeps the highest `seq` per slot.
/// (slot public key, salt) → record.
type SlotMap = HashMap<([u8; 32], Vec<u8>), DhtRecord>;

#[derive(Default, Clone)]
pub struct MemoryDht {
    map: Arc<Mutex<SlotMap>>,
}

impl MemoryDht {
    /// Forget every record (tests use this to simulate Mainline's ~2 h expiry).
    pub fn clear(&self) {
        self.map.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    /// Number of stored records.
    pub fn len(&self) -> usize {
        self.map.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl DhtStore for MemoryDht {
    fn put<'a>(&'a self, signer_seed: [u8; 32], salt: &'a [u8], value: Vec<u8>, seq: i64) -> BoxFuture<'a, Result<(), DhtError>> {
        Box::pin(async move {
            if value.len() > MAX_VALUE {
                return Err(DhtError::TooLarge(value.len()));
            }
            let key = (slot_public(&signer_seed), salt.to_vec());
            let mut m = self.map.lock().unwrap_or_else(|p| p.into_inner());
            if m.get(&key).is_none_or(|r| r.seq < seq) {
                m.insert(key, DhtRecord { value, seq });
            }
            Ok(())
        })
    }

    fn get<'a>(&'a self, public_key: [u8; 32], salt: &'a [u8]) -> BoxFuture<'a, Result<Option<DhtRecord>, DhtError>> {
        Box::pin(async move { Ok(self.map.lock().unwrap_or_else(|p| p.into_inner()).get(&(public_key, salt.to_vec())).cloned()) })
    }
}

/// Days since the Unix epoch (UTC), used to rotate mailbox slots.
pub fn epoch_day(now_ms: i64) -> i64 {
    now_ms.div_euclid(86_400_000)
}

/// Rotating dead-drop mailbox slot seed: `BLAKE3(target || epoch_day || "dead-drop-v1")`.
pub fn mailbox_seed(target: &[u8], day: i64) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(target);
    h.update(&day.to_be_bytes());
    h.update(b"dead-drop-v1");
    *h.finalize().as_bytes()
}

/// Per-sender salt inside a mailbox slot, so senders never overwrite each other.
pub fn sender_hint(sender: &[u8; 32], target: &[u8]) -> [u8; 8] {
    let mut h = blake3::Hasher::new();
    h.update(b"rustmesh-sender-hint");
    h.update(sender);
    h.update(target);
    h.finalize().as_bytes()[..8].try_into().expect("8 bytes")
}

/// Shared salts for senders the recipient does not know yet (friend requests).
pub fn stranger_salts() -> Vec<Vec<u8>> {
    (0..8u8).map(|i| format!("req-{i}").into_bytes()).collect()
}

/// Seed of the slot that maps a `@username` to a signed profile.
pub fn user_lookup_seed(username: &core_identity::Username) -> [u8; 32] {
    username.lookup_slot()
}

/// Look up who currently holds a username in the DHT (verified profile), if anyone.
pub async fn username_owner(dht: &dyn DhtStore, username: &core_identity::Username) -> Option<core_identity::SignedProfile> {
    let rec = dht.get(slot_public(&username.lookup_slot()), b"profile").await.ok()??;
    let p = postcard::from_bytes::<core_identity::SignedProfile>(&rec.value).ok()?;
    (p.verify().is_ok() && &p.profile.username == username).then_some(p)
}

/// Salt for a node's own address record (signed with the identity key itself).
pub const ADDR_SALT: &[u8] = b"rustmesh-addr-v1";

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn memory_dht_keeps_latest() {
        let dht = MemoryDht::default();
        let seed = [1u8; 32];
        dht.put(seed, b"s", b"one".to_vec(), 1).await.unwrap();
        dht.put(seed, b"s", b"two".to_vec(), 2).await.unwrap();
        dht.put(seed, b"s", b"old".to_vec(), 1).await.unwrap();
        let r = dht.get(slot_public(&seed), b"s").await.unwrap().unwrap();
        assert_eq!(r.value, b"two");
        assert!(dht.put(seed, b"s", vec![0; 1001], 3).await.is_err());
    }

    #[test]
    fn mailbox_rotation() {
        assert_ne!(mailbox_seed(b"t", 1), mailbox_seed(b"t", 2));
        assert_eq!(epoch_day(86_400_000 * 3 + 5), 3);
        assert_ne!(sender_hint(&[1; 32], b"t"), sender_hint(&[2; 32], b"t"));
    }

    #[tokio::test]
    async fn mainline_testnet_bep44_roundtrip() {
        let testnet = mainline::Testnet::new(5).unwrap();
        let a = MainlineDht::with_bootstrap(&testnet.bootstrap).unwrap();
        let b = MainlineDht::with_bootstrap(&testnet.bootstrap).unwrap();
        let seed = mailbox_seed(b"target", 100);
        a.put(seed, b"hint", b"pointer".to_vec(), 7).await.unwrap();
        let got = b.get(slot_public(&seed), b"hint").await.unwrap().unwrap();
        assert_eq!(got, DhtRecord { value: b"pointer".to_vec(), seq: 7 });
    }
}
