//! End-to-end test: two real RustMesh nodes on one machine.
//!
//! * Each node has its own temp directory, Argon2id vault and SQLCipher database.
//! * Nodes talk over real iroh QUIC on loopback, each on an OS-assigned port.
//! * A real local Mainline DHT testnet carries invite slots, `Nick#XXXX` lookups and
//!   dead-drop pointers; a shared local directory stands in for the anonymous file hosts.

use std::sync::Arc;
use std::time::Duration;

use core_guild::{ChannelKind, InviteCode, MessageBody, Permissions, Role};
use core_identity::{Identity, PresenceStatus, VaultParams, read_vault_file, write_vault_file};
use local_db::Database;
use net_p2p::{MainlineDht, NodeConfig, RustMeshNode, SharedDht};
use storage_vault::{LocalDirHost, SharedBlobHost};

const TIMEOUT: Duration = Duration::from_secs(30);

async fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let start = tokio::time::Instant::now();
    while !f() {
        assert!(start.elapsed() < TIMEOUT, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

struct Env {
    _testnet: mainline::Testnet,
    bootstrap: Vec<String>,
    blobs: SharedBlobHost,
    _blob_dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        let testnet = mainline::Testnet::new(6).expect("local DHT testnet");
        let blob_dir = tempfile::tempdir().unwrap();
        let blobs: SharedBlobHost = Arc::new(LocalDirHost::new(blob_dir.path()).unwrap());
        Self { bootstrap: testnet.bootstrap.clone(), _testnet: testnet, blobs, _blob_dir: blob_dir }
    }

    fn dht(&self) -> SharedDht {
        Arc::new(MainlineDht::with_bootstrap(&self.bootstrap).unwrap())
    }
}

/// Create (or unlock) a profile directory and start a node.
async fn start_node(env: &Env, dir: &std::path::Path, nickname: &str) -> RustMeshNode {
    let vault = dir.join("identity.vault");
    let identity = if vault.exists() {
        read_vault_file(&vault, "correct horse battery").unwrap().identity
    } else {
        let id = Identity::generate();
        write_vault_file(&vault, &id, nickname, "correct horse battery", VaultParams::fast_insecure()).unwrap();
        // Unlock again to prove the vault round-trips.
        read_vault_file(&vault, "correct horse battery").unwrap().identity
    };
    let key = identity.derive_subkey("sqlcipher database key v1");
    let db = Database::open(&dir.join(format!("rustmesh-{}.db", identity.public_id().short())), &key).unwrap();
    let (node, _rx) = RustMeshNode::start(identity, nickname, db, env.dht(), env.blobs.clone(), NodeConfig::local()).await.unwrap();
    node
}

fn texts(node: &RustMeshNode, scope: &str) -> Vec<String> {
    node.messages(scope, 500).unwrap().into_iter().filter_map(|m| m.body.map(|b| b.text)).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_peers_full_lifecycle() {
    let env = Env::new();
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------- identity
    let a = start_node(&env, dir_a.path(), "Ada").await;
    assert_eq!(a.username().to_string(), "@ada");
    a.set_display_name("Jace").unwrap();
    assert_eq!(a.profile().profile.display_name, "Jace");
    assert_eq!(a.username().as_str(), "ada", "the username survives a display-name change");
    assert_eq!(a.profile().profile.revision, 2);

    // ---------------------------------------------------------------- guild + hidden channel
    let gid = a.create_guild("Rust Club").unwrap();
    let state = a.guild(&gid).unwrap();
    let general = state.channels.values().find(|c| c.name == "general").unwrap().id.clone();
    a.upsert_role(
        &gid,
        Role {
            id: "mods".into(),
            name: "Moderators".into(),
            color: 0xD97757,
            permissions: Permissions::MANAGE_MESSAGES,
            hoist: true,
            position: 5,
        },
    )
    .unwrap();
    let hidden = a.create_channel(&gid, "mod-chat", ChannelKind::Text, None, Some("mods".into())).unwrap();
    assert!(a.has_mls_group(&hidden));

    // ---------------------------------------------------------------- invite
    let code = a.create_invite(&gid, None, None).await.unwrap();
    let code_str = code.to_string();
    assert!(code_str.starts_with("RM-") && code_str.len() == 12, "{code_str}");

    // ---------------------------------------------------------------- B joins via code
    let b = start_node(&env, dir_b.path(), "Bora").await;
    let (pa, pb) = (a.net_info().bound[0].port(), b.net_info().bound[0].port());
    assert!(pa != 0 && pb != 0 && pa != pb, "both nodes must get distinct OS-assigned ports");
    let parsed: InviteCode = code_str.to_lowercase().parse().unwrap();
    let joined = b.join_via_invite(&parsed).await.unwrap();
    assert_eq!(joined, gid);
    wait_until("A sees B as member", || a.guild(&gid).is_some_and(|s| s.is_member(&b.me()))).await;
    assert_eq!(a.guild(&gid).unwrap().invites.values().next().unwrap().uses, 1);

    // ---------------------------------------------------------------- presence
    for status in [PresenceStatus::Idle, PresenceStatus::DoNotDisturb, PresenceStatus::Online] {
        a.set_status(status);
        assert_eq!(a.status(), status);
        wait_until("B observes A's status", || b.presence_of(&a.me()) == status).await;
    }
    a.set_status(PresenceStatus::Invisible);
    wait_until("Invisible appears Offline to B", || b.presence_of(&a.me()) == PresenceStatus::Offline).await;
    a.set_status(PresenceStatus::Online);
    wait_until("A back online", || b.presence_of(&a.me()) == PresenceStatus::Online).await;
    wait_until("B learned A's new nickname", || b.display_name(&a.me()) == "Jace").await;

    // ---------------------------------------------------------------- CRDT messaging
    a.send_message(&general, MessageBody::text("hello from A")).await.unwrap();
    wait_until("B receives A's message", || texts(&b, &general).contains(&"hello from A".to_string())).await;
    b.send_message(&general, MessageBody::text("hi A, B here")).await.unwrap();
    wait_until("A receives B's reply", || texts(&a, &general).contains(&"hi A, B here".to_string())).await;
    let mid = a.messages(&general, 50).unwrap().into_iter().find(|m| m.author == a.me()).unwrap().id;
    a.edit_message(&general, &mid, "hello from A (edited)").await.unwrap();
    wait_until("B sees the edit", || {
        b.messages(&general, 50)
            .unwrap()
            .iter()
            .any(|m| m.id == mid && m.edited_at.is_some() && m.body.as_ref().is_some_and(|x| x.text.ends_with("(edited)")))
    })
    .await;

    // ---------------------------------------------------------------- delete for everyone
    let doomed = a.send_message(&general, MessageBody::text("TOP-SECRET-DELETE-ME")).await.unwrap();
    wait_until("B receives doomed message", || texts(&b, &general).contains(&"TOP-SECRET-DELETE-ME".to_string())).await;
    let bucket = b.db().list_docs(&general).unwrap()[0].bucket;
    let ciphertext = {
        let bk = b.db().load_bucket(&general, bucket).unwrap();
        let json = bk.get_message(&doomed).unwrap();
        let stored = core_guild::StoredMessage::from_json(&json).unwrap();
        stored.signed.payload[stored.signed.payload.len() - 60..stored.signed.payload.len() - 20].to_string()
    };
    a.delete_message(&general, &doomed).await.unwrap();
    wait_until("message purged on B", || !texts(&b, &general).contains(&"TOP-SECRET-DELETE-ME".to_string())).await;
    assert!(!texts(&a, &general).contains(&"TOP-SECRET-DELETE-ME".to_string()));
    for node in [&a, &b] {
        let bk = node.db().load_bucket(&general, bucket).unwrap();
        assert!(bk.is_tombstoned(&doomed));
        assert!(!bk.snapshot_contains(ciphertext.as_bytes()), "deleted ciphertext must be compacted out of CRDT history");
    }
    b.delete_for_me(&general, &mid).unwrap();
    assert!(!b.messages(&general, 50).unwrap().iter().any(|m| m.id == mid), "delete-for-me hides locally");
    assert!(a.messages(&general, 50).unwrap().iter().any(|m| m.id == mid), "delete-for-me is local only");

    // ---------------------------------------------------------------- encrypted attachment
    let payload: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    let att_id = a.send_attachment(&general, "Quarterly Report (final).pdf", &payload, "see attached").await.unwrap();
    wait_until("B receives attachment", || b.messages(&general, 50).unwrap().iter().any(|m| m.id == att_id)).await;
    let msg = b.messages(&general, 50).unwrap().into_iter().find(|m| m.id == att_id).unwrap();
    let meta = &msg.body.unwrap().attachments[0];
    assert_eq!(meta.filename, "Quarterly Report (final).pdf");
    assert!(meta.location.as_ref().unwrap().url.starts_with("rustmesh-local://"));
    assert_eq!(b.download_attachment(meta).await.unwrap(), payload);

    // ---------------------------------------------------------------- OpenMLS hidden channel
    a.send_message(&hidden, MessageBody::text("mods only #1")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!texts(&b, &hidden).contains(&"mods only #1".to_string()), "B lacks the role: cannot read");
    assert!(!b.has_mls_group(&hidden));
    a.grant_role(&gid, b.me(), "mods").unwrap();
    wait_until("B receives MLS Welcome", || b.has_mls_group(&hidden)).await;
    let epoch_with_b = a.mls_epoch(&hidden).unwrap();
    a.send_message(&hidden, MessageBody::text("mods only #2")).await.unwrap();
    wait_until("B decrypts hidden message", || texts(&b, &hidden).contains(&"mods only #2".to_string())).await;
    assert!(!texts(&b, &hidden).contains(&"mods only #1".to_string()), "pre-join messages stay sealed (forward secrecy)");
    b.send_message(&hidden, MessageBody::text("B in mod chat")).await.unwrap();
    wait_until("A decrypts B's hidden message", || texts(&a, &hidden).contains(&"B in mod chat".to_string())).await;
    a.revoke_role(&gid, b.me(), "mods").unwrap();
    wait_until("B removed from MLS group", || !b.has_mls_group(&hidden)).await;
    assert!(a.mls_epoch(&hidden).unwrap() > epoch_with_b, "removal must rotate the epoch");
    a.send_message(&hidden, MessageBody::text("after rotation")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!texts(&b, &hidden).contains(&"after rotation".to_string()));
    assert!(b.send_message(&hidden, MessageBody::text("should fail")).await.is_err());

    // ---------------------------------------------------------------- friends via @username (DHT)
    a.publish_to_dht().await;
    assert_eq!(b.username_owner(&a.username()).await, Some(a.me()), "username is claimed in the DHT");
    let found = b.lookup_username(&a.username()).await.unwrap().expect("@username resolves via DHT");
    assert_eq!(found.profile.pubkey, a.me());
    b.send_friend_request(&found).await.unwrap();
    wait_until("A gets friend request", || a.relationship(&b.me()) == Some(core_guild::Relationship::IncomingRequest)).await;
    a.accept_friend(&b.me()).await.unwrap();
    wait_until("friendship established", || b.relationship(&a.me()) == Some(core_guild::Relationship::Friend)).await;

    // ---------------------------------------------------------------- offline dead-drop delivery
    let b_profile = b.profile();
    let b_id = b.me();
    b.shutdown().await;
    drop(b);
    wait_until("A notices B left", || !a.is_connected(&b_id)).await;
    let dm = a.open_dm(&b_profile).unwrap();
    a.send_message(&dm, MessageBody::text("DM while you were offline")).await.unwrap();
    a.send_message(&general, MessageBody::text("guild news while you were offline")).await.unwrap();
    assert!(a.outbox_len() >= 2, "undelivered envelopes stay in the outbox");
    let published = a.flush_dead_drops().await.unwrap();
    assert!(published >= 2, "one DM bundle and one guild bundle");
    a.shutdown().await;
    drop(a);

    // B comes back while A is gone for good.
    let b = start_node(&env, dir_b.path(), "Bora").await;
    assert_eq!(b.me(), b_id, "vault restores the same identity");
    assert!(texts(&b, &general).contains(&"hi A, B here".to_string()), "history persisted in SQLCipher");
    let delivered = b.poll_dead_drops().await.unwrap();
    assert!(delivered >= 2, "expected DM + guild dead-drops, got {delivered}");
    assert!(texts(&b, &general).contains(&"guild news while you were offline".to_string()));
    assert!(texts(&b, &dm).contains(&"DM while you were offline".to_string()));
    b.shutdown().await;
}
