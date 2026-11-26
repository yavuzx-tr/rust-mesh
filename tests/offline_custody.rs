//! Offline delivery beyond the Mainline DHT's ~2 hour record lifetime.
//!
//! X writes to Y while Y is offline, then X goes offline too. Afterwards the DHT forgets the
//! mailbox pointer (simulated with `MemoryDht::clear`). A third peer, Z, received a custody copy
//! of the pointer from X and keeps it alive, so Y still gets the message:
//!   1. through the DHT after Z republishes, and
//!   2. directly from Z when Y connects to it, without asking the DHT at all.

use std::sync::Arc;
use std::time::Duration;

use core_guild::MessageBody;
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

struct Peer {
    dir: std::path::PathBuf,
    phrase: String,
    nick: &'static str,
}

impl Peer {
    fn new(root: &std::path::Path, nick: &'static str) -> Self {
        let dir = root.join(nick);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir, phrase: Identity::generate().phrase().to_string(), nick }
    }

    async fn start(&self, dht: &MemoryDht, blobs: &SharedBlobHost) -> RustMeshNode {
        let identity = Identity::from_phrase(&self.phrase).unwrap();
        let key = identity.derive_subkey("sqlcipher database key v1");
        let db = Database::open(&self.dir.join("db"), &key).unwrap();
        let (node, _) =
            RustMeshNode::start(identity, self.nick, db, Arc::new(dht.clone()), blobs.clone(), NodeConfig::local()).await.unwrap();
        node
    }
}

fn texts(node: &RustMeshNode, scope: &str) -> Vec<String> {
    node.messages(scope, 100).unwrap().into_iter().filter_map(|m| m.body.map(|b| b.text)).collect()
}

async fn connect(a: &RustMeshNode, b: &RustMeshNode) {
    a.connect_peer(b.me(), Some(&b.ticket())).await.unwrap();
    wait_until("connection", || a.is_connected(&b.me()) && b.is_connected(&a.me())).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dead_drop_survives_dht_expiry_via_custody() {
    let root = tempfile::tempdir().unwrap();
    let blob_dir = tempfile::tempdir().unwrap();
    let blobs: SharedBlobHost = Arc::new(LocalDirHost::new(blob_dir.path()).unwrap());
    let dht = MemoryDht::default();
    let (px, py, pz) = (Peer::new(root.path(), "Xena"), Peer::new(root.path(), "Yusuf"), Peer::new(root.path(), "Zeynep"));

    let x = px.start(&dht, &blobs).await;
    let y = py.start(&dht, &blobs).await;
    let z = pz.start(&dht, &blobs).await;
    // X and Y know each other (profiles exchanged on connect); Z is a friend of X only.
    connect(&x, &y).await;
    connect(&x, &z).await;
    let y_profile = y.profile();
    let y_id = y.me();
    let z_ticket = z.ticket();
    let z_id = z.me();

    // Y goes offline; X writes a DM and publishes a dead-drop, then goes offline as well.
    y.shutdown().await;
    drop(y);
    wait_until("X notices Y left", || !x.is_connected(&y_id)).await;
    let dm = x.open_dm(&y_profile).unwrap();
    x.send_message(&dm, MessageBody::text("hello from two days ago")).await.unwrap();
    assert!(x.flush_dead_drops().await.unwrap() >= 1);
    wait_until("Z holds a custody copy", || z.custody_len() >= 1).await;
    x.shutdown().await;
    drop(x);

    // Hours pass: the Mainline DHT forgets the pointer.
    dht.clear();

    // Y comes back. The DHT alone no longer knows the drop…
    let y = py.start(&dht, &blobs).await;
    assert_eq!(y.poll_dead_drops().await.unwrap(), 0, "the DHT record has expired");
    // …but Z, who kept a custody copy, republishes it every 30 minutes for 48 hours,
    assert!(z.republish_custody().await >= 1);
    assert!(!dht.is_empty(), "custodian restored the mailbox pointer");
    // and also hands it to Y directly when they connect.
    y.connect_peer(z_id, Some(&z_ticket)).await.unwrap();
    wait_until("Y receives the DM via Z's custody copy", || texts(&y, &dm).contains(&"hello from two days ago".to_string())).await;
    y.shutdown().await;
    z.shutdown().await;
}
