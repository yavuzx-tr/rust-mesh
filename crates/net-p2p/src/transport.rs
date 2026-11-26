//! iroh QUIC transport: hole punching, encrypted relay fallback, one control stream per
//! peer for padded frames, and QUIC datagrams for real-time media.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use bytes::Bytes;
use core_identity::{PublicId, SignedProfile};
use iroh::address_lookup::AddrFilter;
use iroh::endpoint::{BindOpts, Connection, presets};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayMode, SecretKey, TransportAddr};
use tokio::sync::mpsc;

use crate::ports::{PortSource, SmartPortAllocator};
use crate::wire::{ALPN_V1, PROTOCOL_MAJOR, PROTOCOL_MINOR, TokenBucket, WireMessage, read_frame, write_frame};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

/// Transport configuration.
#[derive(Clone, Debug)]
pub struct TransportConfig {
    /// Bind to 127.0.0.1 only, no relays, no address lookup (tests, `--self-check`).
    pub local_only: bool,
    /// Use the public encrypted relay network as fallback when hole punching fails.
    pub use_relays: bool,
    /// Publish/resolve addresses via iroh's pkarr/DNS address lookup.
    pub address_lookup: bool,
    /// Do not publish LAN/private IP addresses (the "Hide Local IP" privacy toggle).
    pub hide_local_ip: bool,
    pub ports: SmartPortAllocator,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self { local_only: false, use_relays: true, address_lookup: true, hide_local_ip: false, ports: SmartPortAllocator::default() }
    }
}

impl TransportConfig {
    pub fn local() -> Self {
        Self {
            local_only: true,
            use_relays: false,
            address_lookup: false,
            hide_local_ip: false,
            ports: SmartPortAllocator::default().with_ip(Ipv4Addr::LOCALHOST),
        }
    }
}

/// Events delivered to the node engine.
#[derive(Debug)]
pub enum NetEvent {
    Connected { peer: PublicId, profile: Option<SignedProfile> },
    Disconnected { peer: PublicId },
    Message { peer: PublicId, msg: WireMessage },
    Datagram { peer: PublicId, data: Bytes },
    UpgradeRequired { peer: PublicId, their_major: u16 },
}

/// Errors from the transport.
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("failed to bind endpoint: {0}")]
    Bind(String),
    #[error("connection failed: {0}")]
    Connect(String),
    #[error("handshake failed: {0}")]
    Handshake(String),
    #[error("peer requires protocol major version {0}")]
    UpgradeRequired(u16),
    #[error("invalid peer id")]
    BadPeer,
}

struct PeerConn {
    conn: Connection,
    tx: mpsc::UnboundedSender<WireMessage>,
    initiator: PublicId,
    serial: u64,
}

struct Shared {
    me: PublicId,
    peers: Mutex<HashMap<PublicId, PeerConn>>,
    events: mpsc::UnboundedSender<NetEvent>,
    hello_profile: RwLock<Option<SignedProfile>>,
    serial: AtomicU64,
}

/// The QUIC transport.
#[derive(Clone)]
pub struct Transport {
    endpoint: Endpoint,
    shared: Arc<Shared>,
    port_source: PortSource,
}

fn to_public_id(pk: &PublicKey) -> Result<PublicId, TransportError> {
    PublicId::from_bytes(*pk.as_bytes()).map_err(|_| TransportError::BadPeer)
}

fn is_private(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

impl Transport {
    /// Bind the endpoint with the identity's Ed25519 secret as the iroh node key.
    pub async fn bind(
        secret: &[u8; 32],
        cfg: &TransportConfig,
        profile: Option<SignedProfile>,
    ) -> Result<(Self, mpsc::UnboundedReceiver<NetEvent>), TransportError> {
        crate::ensure_crypto_provider();
        let secret_key = SecretKey::from_bytes(secret);
        let me = to_public_id(&secret_key.public())?;
        let mut builder =
            if cfg.local_only || !cfg.address_lookup { Endpoint::builder(presets::Minimal) } else { Endpoint::builder(presets::N0) };
        builder = builder.secret_key(secret_key).alpns(vec![ALPN_V1.to_vec()]);
        builder = builder.relay_mode(if cfg.use_relays && !cfg.local_only { RelayMode::Default } else { RelayMode::Disabled });
        let choice = cfg.ports.allocate();
        if cfg.local_only || choice.source == PortSource::Preferred || cfg.ports.ip.is_some() {
            builder = builder
                .clear_ip_transports()
                .bind_addr_with_opts(SocketAddr::V4(choice.addr), BindOpts::default())
                .map_err(|e| TransportError::Bind(e.to_string()))?;
            if !cfg.local_only {
                builder = builder
                    .bind_addr_with_opts("[::]:0", BindOpts::default().set_is_required(false))
                    .map_err(|e| TransportError::Bind(e.to_string()))?;
            }
        }
        if cfg.hide_local_ip {
            builder = builder.addr_filter(AddrFilter::new(|addrs: &Vec<TransportAddr>| {
                std::borrow::Cow::Owned(
                    addrs
                        .iter()
                        .filter(|a| match a {
                            TransportAddr::Ip(sa) => !is_private(&sa.ip()),
                            _ => true,
                        })
                        .cloned()
                        .collect(),
                )
            }));
        }
        let endpoint = match builder.bind().await {
            Ok(ep) => ep,
            Err(e) if choice.source == PortSource::Preferred => {
                tracing::warn!(error = %e, "preferred port bind raced; falling back to ephemeral");
                let mut cfg2 = cfg.clone();
                cfg2.ports.preferred = None;
                return Box::pin(Self::bind(secret, &cfg2, profile)).await;
            }
            Err(e) => return Err(TransportError::Bind(e.to_string())),
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            me,
            peers: Mutex::new(HashMap::new()),
            events: tx,
            hello_profile: RwLock::new(profile),
            serial: AtomicU64::new(1),
        });
        let t = Transport { endpoint, shared, port_source: choice.source };
        t.spawn_accept_loop();
        Ok((t, rx))
    }

    pub fn me(&self) -> PublicId {
        self.shared.me
    }

    pub fn port_source(&self) -> PortSource {
        self.port_source
    }

    /// Locally bound UDP sockets (shown in Settings → Network).
    pub fn bound_sockets(&self) -> Vec<SocketAddr> {
        self.endpoint.bound_sockets()
    }

    /// Our current dialable address (id + relay + direct addresses).
    pub fn endpoint_addr(&self) -> EndpointAddr {
        let mut addr = self.endpoint.addr();
        if addr.ip_addrs().next().is_none() {
            for s in self.bound_sockets() {
                if s.ip().is_unspecified() {
                    addr.addrs.insert(TransportAddr::Ip(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), s.port())));
                } else {
                    addr.addrs.insert(TransportAddr::Ip(s));
                }
            }
        }
        addr
    }

    /// Serialized endpoint address used as an invite bootstrap "ticket".
    pub fn ticket(&self) -> String {
        serde_json::to_string(&self.endpoint_addr()).unwrap_or_default()
    }

    pub fn set_hello_profile(&self, p: SignedProfile) {
        *self.shared.hello_profile.write().unwrap_or_else(|e| e.into_inner()) = Some(p);
    }

    pub fn connected_peers(&self) -> Vec<PublicId> {
        self.shared.peers.lock().unwrap_or_else(|e| e.into_inner()).keys().copied().collect()
    }

    pub fn is_connected(&self, peer: &PublicId) -> bool {
        self.shared.peers.lock().unwrap_or_else(|e| e.into_inner()).contains_key(peer)
    }

    /// Queue a frame to a connected peer. Returns false if not connected.
    pub fn send(&self, peer: &PublicId, msg: WireMessage) -> bool {
        let peers = self.shared.peers.lock().unwrap_or_else(|e| e.into_inner());
        peers.get(peer).is_some_and(|p| p.tx.send(msg).is_ok())
    }

    /// Send a QUIC datagram (unreliable, for media).
    pub fn send_datagram(&self, peer: &PublicId, data: Bytes) -> bool {
        let peers = self.shared.peers.lock().unwrap_or_else(|e| e.into_inner());
        peers.get(peer).is_some_and(|p| p.conn.send_datagram(data).is_ok())
    }

    /// Round-trip time of the connection to a peer, if connected.
    pub fn max_datagram_size(&self, peer: &PublicId) -> Option<usize> {
        let peers = self.shared.peers.lock().unwrap_or_else(|e| e.into_inner());
        peers.get(peer).and_then(|p| p.conn.max_datagram_size())
    }

    /// Dial a peer. `ticket` may be a serialized [`EndpointAddr`]; otherwise address lookup is used.
    pub async fn connect(&self, peer: PublicId, ticket: Option<&str>) -> Result<(), TransportError> {
        if self.is_connected(&peer) || peer == self.shared.me {
            return Ok(());
        }
        let pk = PublicKey::from_bytes(peer.as_bytes()).map_err(|_| TransportError::BadPeer)?;
        let addr = ticket
            .and_then(|t| serde_json::from_str::<EndpointAddr>(t).ok())
            .filter(|a| a.id == pk)
            .unwrap_or_else(|| EndpointAddr::new(pk));
        let conn = tokio::time::timeout(HANDSHAKE_TIMEOUT, self.endpoint.connect(addr, ALPN_V1))
            .await
            .map_err(|_| TransportError::Connect("timed out".into()))?
            .map_err(|e| TransportError::Connect(e.to_string()))?;
        let (mut send, mut recv) = conn.open_bi().await.map_err(|e| TransportError::Handshake(e.to_string()))?;
        write_frame(&mut send, &self.hello()).await.map_err(|e| TransportError::Handshake(e.to_string()))?;
        let reply = tokio::time::timeout(HANDSHAKE_TIMEOUT, read_frame(&mut recv))
            .await
            .map_err(|_| TransportError::Handshake("timed out".into()))?
            .map_err(|e| TransportError::Handshake(e.to_string()))?;
        let profile = match reply {
            WireMessage::Hello { major, profile, .. } if major == PROTOCOL_MAJOR => profile,
            WireMessage::Hello { major, .. } | WireMessage::UpgradeRequired { our_major: major } => {
                let _ = self.shared.events.send(NetEvent::UpgradeRequired { peer, their_major: major });
                conn.close(1u32.into(), b"upgrade required");
                return Err(TransportError::UpgradeRequired(major));
            }
            _ => return Err(TransportError::Handshake("expected Hello".into())),
        };
        Self::register(&self.shared, peer, self.shared.me, conn, send, recv, profile);
        Ok(())
    }

    fn hello(&self) -> WireMessage {
        WireMessage::Hello {
            major: PROTOCOL_MAJOR,
            minor: PROTOCOL_MINOR,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            profile: self.shared.hello_profile.read().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }

    fn spawn_accept_loop(&self) {
        let endpoint = self.endpoint.clone();
        let this = self.clone();
        tokio::spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                let this = this.clone();
                tokio::spawn(async move {
                    if let Err(e) = this.handle_incoming(incoming).await {
                        tracing::debug!(error = %e, "incoming connection failed");
                    }
                });
            }
        });
    }

    async fn handle_incoming(&self, incoming: iroh::endpoint::Incoming) -> Result<(), TransportError> {
        let accepting = incoming.accept().map_err(|e| TransportError::Connect(e.to_string()))?;
        let conn = tokio::time::timeout(HANDSHAKE_TIMEOUT, accepting)
            .await
            .map_err(|_| TransportError::Connect("timed out".into()))?
            .map_err(|e| TransportError::Connect(e.to_string()))?;
        let peer = to_public_id(&conn.remote_id())?;
        let (mut send, mut recv) = tokio::time::timeout(HANDSHAKE_TIMEOUT, conn.accept_bi())
            .await
            .map_err(|_| TransportError::Handshake("timed out".into()))?
            .map_err(|e| TransportError::Handshake(e.to_string()))?;
        let hello = read_frame(&mut recv).await.map_err(|e| TransportError::Handshake(e.to_string()))?;
        let profile = match hello {
            WireMessage::Hello { major, profile, .. } if major == PROTOCOL_MAJOR => profile,
            WireMessage::Hello { major, .. } => {
                let _ = write_frame(&mut send, &WireMessage::UpgradeRequired { our_major: PROTOCOL_MAJOR }).await;
                let _ = self.shared.events.send(NetEvent::UpgradeRequired { peer, their_major: major });
                return Err(TransportError::UpgradeRequired(major));
            }
            _ => return Err(TransportError::Handshake("expected Hello".into())),
        };
        write_frame(&mut send, &self.hello()).await.map_err(|e| TransportError::Handshake(e.to_string()))?;
        Self::register(&self.shared, peer, peer, conn, send, recv, profile);
        Ok(())
    }

    /// Register a handshaken connection. Duplicate connections (both sides dialing at once)
    /// are resolved deterministically: the one initiated by the smaller public key wins.
    fn register(
        shared: &Arc<Shared>,
        peer: PublicId,
        initiator: PublicId,
        conn: Connection,
        mut send: iroh::endpoint::SendStream,
        mut recv: iroh::endpoint::RecvStream,
        profile: Option<SignedProfile>,
    ) {
        let preferred_initiator = shared.me.min(peer);
        let serial = shared.serial.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::unbounded_channel::<WireMessage>();
        {
            let mut peers = shared.peers.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = peers.get(&peer) {
                if existing.initiator == preferred_initiator && initiator != preferred_initiator {
                    conn.close(2u32.into(), b"duplicate");
                    return;
                }
                existing.conn.close(2u32.into(), b"replaced");
            }
            peers.insert(peer, PeerConn { conn: conn.clone(), tx, initiator, serial });
        }
        let _ = shared.events.send(NetEvent::Connected { peer, profile });

        // Writer.
        tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                let goodbye = matches!(msg, WireMessage::Goodbye);
                if write_frame(&mut send, &msg).await.is_err() {
                    break;
                }
                if goodbye {
                    let _ = send.finish();
                    break;
                }
            }
        });
        // Datagrams.
        {
            let shared = shared.clone();
            let conn = conn.clone();
            tokio::spawn(async move {
                let mut limiter = TokenBucket::new(4000, 2000);
                while let Ok(data) = conn.read_datagram().await {
                    if limiter.try_take() {
                        let _ = shared.events.send(NetEvent::Datagram { peer, data });
                    }
                }
            });
        }
        // Reader.
        let shared = shared.clone();
        tokio::spawn(async move {
            let mut limiter = TokenBucket::per_peer();
            let mut dropped = 0u32;
            loop {
                match read_frame(&mut recv).await {
                    Ok(WireMessage::Goodbye) => break,
                    Ok(msg) => {
                        if limiter.try_take() {
                            let _ = shared.events.send(NetEvent::Message { peer, msg });
                        } else {
                            dropped += 1;
                            if dropped > 2000 {
                                tracing::warn!(?peer, "peer exceeded rate limit; disconnecting");
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            let removed = {
                let mut peers = shared.peers.lock().unwrap_or_else(|e| e.into_inner());
                if peers.get(&peer).is_some_and(|p| p.serial == serial) { peers.remove(&peer).map(|p| p.conn) } else { None }
            };
            if let Some(c) = removed {
                c.close(0u32.into(), b"bye");
                let _ = shared.events.send(NetEvent::Disconnected { peer });
            }
        });
    }

    /// Gracefully disconnect one peer.
    pub fn disconnect(&self, peer: &PublicId) {
        let removed = self.shared.peers.lock().unwrap_or_else(|e| e.into_inner()).remove(peer);
        if let Some(p) = removed {
            let _ = p.tx.send(WireMessage::Goodbye);
            let conn = p.conn;
            let events = self.shared.events.clone();
            let peer = *peer;
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                conn.close(0u32.into(), b"bye");
                let _ = events.send(NetEvent::Disconnected { peer });
            });
        }
    }

    /// Close all connections and the endpoint.
    pub async fn shutdown(&self) {
        let peers: Vec<PublicId> = self.connected_peers();
        for p in peers {
            self.disconnect(&p);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        self.endpoint.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_identity::Identity;

    async fn next_matching(rx: &mut mpsc::UnboundedReceiver<NetEvent>, f: impl Fn(&NetEvent) -> bool) -> NetEvent {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let ev = rx.recv().await.expect("event channel open");
                if f(&ev) {
                    return ev;
                }
            }
        })
        .await
        .expect("timed out waiting for event")
    }

    #[tokio::test]
    async fn two_local_endpoints_exchange_frames_and_datagrams() {
        let a = Identity::generate();
        let b = Identity::generate();
        let (ta, mut ra) = Transport::bind(&a.node_secret_bytes(), &TransportConfig::local(), None).await.unwrap();
        let (tb, mut rb) = Transport::bind(&b.node_secret_bytes(), &TransportConfig::local(), None).await.unwrap();
        // Both bound to distinct OS-assigned ports on the same machine.
        let pa = ta.bound_sockets()[0].port();
        let pb = tb.bound_sockets()[0].port();
        assert_ne!(pa, 0);
        assert_ne!(pa, pb);
        ta.connect(b.public_id(), Some(&tb.ticket())).await.unwrap();
        next_matching(&mut rb, |e| matches!(e, NetEvent::Connected { .. })).await;
        next_matching(&mut ra, |e| matches!(e, NetEvent::Connected { .. })).await;
        assert!(ta.send(&b.public_id(), WireMessage::Ping(77)));
        match next_matching(&mut rb, |e| matches!(e, NetEvent::Message { .. })).await {
            NetEvent::Message { peer, msg: WireMessage::Ping(77) } => assert_eq!(peer, a.public_id()),
            other => panic!("unexpected {other:?}"),
        }
        assert!(tb.send_datagram(&a.public_id(), Bytes::from_static(b"voice-frame")));
        match next_matching(&mut ra, |e| matches!(e, NetEvent::Datagram { .. })).await {
            NetEvent::Datagram { data, .. } => assert_eq!(&data[..], b"voice-frame"),
            other => panic!("unexpected {other:?}"),
        }
        ta.disconnect(&b.public_id());
        next_matching(&mut rb, |e| matches!(e, NetEvent::Disconnected { .. })).await;
        ta.shutdown().await;
        tb.shutdown().await;
    }
}
