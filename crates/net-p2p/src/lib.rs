//! # net-p2p
//!
//! Zero-server, zero-port-forwarding networking for RustMesh:
//!
//! * [`ports`] — conflict-free port allocation and single-instance IPC.
//! * [`transport`] — iroh QUIC with hole punching, relay fallback and datagrams.
//! * [`wire`] — versioned ALPN, padded frames, join proof-of-work, rate limiting.
//! * [`dht`] — Mainline DHT BEP-44 records (addresses, `Nick#XXXX`, invites, mailboxes).
//! * [`deaddrop`] — offline store-and-forward mailboxes.
#![forbid(unsafe_code)]

pub mod backup;
pub mod deaddrop;
pub mod dht;
pub mod engine;
pub mod ports;
pub mod transport;
pub mod wire;

pub use dht::{DhtStore, MainlineDht, MemoryDht, SharedDht};
pub use engine::{DisplayMessage, DmInfo, NetInfo, NodeConfig, NodeError, NodeEvent, Notification, NotifyKind, RustMeshNode};
pub use ports::{PortSource, SmartPortAllocator};
pub use transport::{NetEvent, Transport, TransportConfig};
pub use wire::WireMessage;

/// Install the process-wide rustls crypto provider (ring).
pub fn ensure_crypto_provider() {
    storage_vault::ensure_tls_provider();
}
