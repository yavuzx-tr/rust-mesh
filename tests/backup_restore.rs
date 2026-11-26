//! Encrypted backups on the anonymous hosts.
//!
//! A owns a guild, B joins, becomes A's friend and gets banned from the guild. A uploads
//! encrypted backups, then loses the device. The DHT forgets the pointers; B (friend and
//! former co-member custodian) republishes them. A restores from the 12 words alone on a new
//! device and gets back the profile, the friend, the guild and the ban list.

use std::sync::Arc;
use std::time::Duration;

use core_identity::Identity;
use local_db::Database;
use net_p2p::{MemoryDht, NodeConfig, RustMeshNode};
use storage_vault::{LocalDirHost, SharedBlobHost};

const TIMEOUT: Duration = Duration::from_secs(30);

async fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let start = tokio::time::Instant::now();
    while !f() {
        assert!(start.elapsed() < TIMEOUT, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn start(dir: &std::path::Path, phrase: &str, name: &str, dht: &MemoryDht, blobs: &SharedBlobHost) -> RustMeshNode {
    std::fs::create_dir_all(dir).unwrap();
    let identity = Identity::from_phrase(phrase).unwrap();
    let key = identity.derive_subkey("sqlcipher database key v1");
    let db = Database::open(&dir.join("db"), &key).unwrap();
    RustMeshNode::start(identity, name, db, Arc::new(dht.clone()), blobs.clone(), NodeConfig::local()).await.unwrap().0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn account_and_guild_bans_survive_device_loss() {
    let root = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let blobs: SharedBlobHost = Arc::new(LocalDirHost::new(blob_dir.path()).unwrap());
    let dht = MemoryDht::default();
    let phrase_a = Identity::generate().phrase().to_string();
    let phrase_b = Identity::generate().phrase().to_string();

    let a = start(&root.path().join("a1"), &phrase_a, "ayse", &dht, &blobs).await;
    a.set_display_name("Ayşe ✦").unwrap();
    let gid = a.create_guild("Rust Club").unwrap();
    let code = a.create_invite(&gid, None, None).await.unwrap();
    let b = start(&root.path().join("b"), &phrase_b, "bora", &dht, &blobs).await;
    b.join_via_invite(&code).await.unwrap();
    wait_until("B joined", || a.guild(&gid).is_some_and(|g| g.is_member(&b.me()))).await;
    b.send_friend_request(&a.profile()).await.unwrap();
    wait_until("request", || a.relationship(&b.me()) == Some(core_guild::Relationship::IncomingRequest)).await;
    a.accept_friend(&b.me()).await.unwrap();
    wait_until("friends", || b.relationship(&a.me()) == Some(core_guild::Relationship::Friend)).await;
    a.ban(&gid, b.me()).unwrap();
    assert!(a.guild(&gid).unwrap().bans.contains(&b.me()));

    assert_eq!(a.backup_now().await, 2, "account + guild backups uploaded");
    assert_eq!(a.backup_now().await, 0, "unchanged data is not uploaded again");
    tokio::time::sleep(Duration::from_millis(500)).await;
    a.shutdown().await;
    drop(a);

    // Pointers expire from the DHT; B republishes what it holds.
    dht.clear();
    assert!(b.republish_backups().await >= 1, "B keeps A's backup alive");

    // New device, same 12 words.
    let a2 = start(&root.path().join("a2"), &phrase_a, "ayse", &dht, &blobs).await;
    assert!(a2.guilds().is_empty());
    assert!(a2.restore_from_backup().await, "restored from the encrypted backup");
    assert_eq!(a2.profile().profile.display_name, "Ayşe ✦");
    assert_eq!(a2.relationship(&b.me()), Some(core_guild::Relationship::Friend));
    let g = a2.guild(&gid).expect("guild restored");
    assert_eq!(g.name, "Rust Club");
    assert!(g.bans.contains(&b.me()), "ban list restored");
    assert_eq!(g.owner, Some(a2.me()));
}
