//! The RustMesh node engine: identity + encrypted storage + guild state + OpenMLS +
//! iroh transport + dead-drops, behind one async API shared by the desktop app, the
//! headless daemon and the end-to-end tests.

mod backups;
mod handlers;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use core_guild::social::{FriendBook, PRESENCE_DOMAIN, PresenceTracker};
use core_guild::{
    Channel, ChannelKind, GuildOpKind, GuildState, InviteCode, InviteManifest, MessageBody, MessageDeleteTombstone, MessageEnvelope,
    MlsEngine, Permissions, Relationship, Role, SealedBody, SignedGuildOp, StoredMessage, channel_key, compose, dm_id, dm_key, edit,
    open_body, parse_mentions, seal_body, sign_op, verify_stored,
};
use core_identity::{Identity, PresenceStatus, PublicId, Signed, SignedProfile, Username, now_ms};
use local_db::Database;
use serde::{Deserialize, Serialize};
use storage_vault::{Retention, SharedBlobHost};
use tokio::sync::broadcast;

use crate::deaddrop::DropTarget;
use crate::dht::SharedDht;
use crate::transport::{Transport, TransportConfig};
use crate::wire::WireMessage;

/// Salt of the DHT slot that holds an invite pointer.
pub const INVITE_SALT: &[u8] = b"invite";

/// Errors surfaced by the node API.
#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    #[error("database: {0}")]
    Db(#[from] local_db::DbError),
    #[error("transport: {0}")]
    Transport(#[from] crate::transport::TransportError),
    #[error("guild: {0}")]
    Guild(#[from] core_guild::GuildError),
    #[error("message: {0}")]
    Message(#[from] core_guild::MessageError),
    #[error("invite: {0}")]
    Invite(#[from] core_guild::InviteError),
    #[error("MLS: {0}")]
    Mls(#[from] core_guild::MlsError),
    #[error("identity: {0}")]
    Identity(#[from] core_identity::IdentityError),
    #[error("storage: {0}")]
    Storage(#[from] storage_vault::StorageError),
    #[error("DHT: {0}")]
    Dht(#[from] crate::dht::DhtError),
    #[error("{0}")]
    Other(String),
}

pub type NodeResult<T> = Result<T, NodeError>;

/// Notification categories handled by the desktop notification engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotifyKind {
    DirectMessage,
    Mention,
    FriendRequest,
    IncomingCall,
}

#[derive(Clone, Debug)]
pub struct Notification {
    pub kind: NotifyKind,
    pub from: PublicId,
    pub title: String,
    pub body: String,
    pub scope: Option<String>,
}

/// Events emitted to the UI / daemon.
#[derive(Clone, Debug)]
pub enum NodeEvent {
    PeerConnected(PublicId),
    PeerDisconnected(PublicId),
    ProfileUpdated(PublicId),
    PresenceChanged(PublicId),
    GuildUpdated(String),
    GuildJoined(String),
    MessagesChanged { scope: String },
    MessageDeleted { scope: String, id: String },
    FriendsChanged,
    VoiceChanged { channel: String },
    MediaDatagram { peer: PublicId, data: Bytes },
    IncomingCall { dm_id: String, from: PublicId, video: bool },
    DeadDropDelivered { bundles: usize },
    Notify(Notification),
    UpgradeRequired { peer: PublicId, their_major: u16 },
}

/// A message prepared for display.
#[derive(Clone, Debug)]
pub struct DisplayMessage {
    pub id: String,
    pub scope: String,
    pub author: PublicId,
    pub created_at: i64,
    pub edited_at: Option<i64>,
    /// `None` when the body cannot be decrypted (e.g. hidden channel before key grant).
    pub body: Option<MessageBody>,
    pub reactions: BTreeMap<String, Vec<String>>,
}

/// DM conversation metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DmInfo {
    pub id: String,
    pub peers: Vec<PublicId>,
    pub name: Option<String>,
    /// Group DM symmetric key (hex); `None` for 1-on-1 DMs.
    pub group_key: Option<String>,
    pub last_activity: i64,
}

/// Network telemetry for Settings → Network.
#[derive(Clone, Debug)]
pub struct NetInfo {
    pub node_id: PublicId,
    pub bound: Vec<std::net::SocketAddr>,
    pub port_source: crate::ports::PortSource,
    pub connected: usize,
}

/// Node configuration.
#[derive(Clone, Debug)]
pub struct NodeConfig {
    pub transport: TransportConfig,
    /// Run periodic tasks (heartbeats, dead-drop flush/poll, DHT republish).
    pub background_tasks: bool,
    pub heartbeat_every: Duration,
    /// Headless relay mode: never emits UI notifications.
    pub headless: bool,
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self { transport: TransportConfig::default(), background_tasks: true, heartbeat_every: Duration::from_secs(30), headless: false }
    }
}

impl NodeConfig {
    /// Loopback-only configuration for tests and the self-check.
    pub fn local() -> Self {
        Self { transport: TransportConfig::local(), background_tasks: false, ..Default::default() }
    }
}

pub(crate) struct GuildRuntime {
    pub ops: BTreeMap<String, SignedGuildOp>,
    pub state: Option<GuildState>,
    pub secret: [u8; 32],
    /// Bootstrap tickets for guilds we are still joining.
    pub pending_join: Option<(SignedGuildOp, Vec<String>)>,
}

impl GuildRuntime {
    pub fn recompute(&mut self, guild_id: &str) {
        self.state = GuildState::from_ops(guild_id, self.ops.values()).ok();
    }
}

pub(crate) struct State {
    pub profile: SignedProfile,
    pub status: PresenceStatus,
    pub guilds: BTreeMap<String, GuildRuntime>,
    pub friends: FriendBook,
    pub presence: PresenceTracker,
    pub profiles: HashMap<PublicId, SignedProfile>,
    pub tickets: HashMap<PublicId, String>,
    pub dms: BTreeMap<String, DmInfo>,
    /// Voice channel → participants.
    pub voice: HashMap<String, BTreeSet<PublicId>>,
    pub my_voice: Option<String>,
    /// Per-peer (camera on, screen share on) in voice channels.
    pub voice_media: HashMap<PublicId, (bool, bool)>,
    pub typing_in: Option<String>,
    /// Buckets advertised by peers per scope (for scroll-up history fetches).
    pub remote_buckets: HashMap<String, BTreeMap<i64, i64>>,
    /// Pending MLS KeyPackage requests (channel → peers), committer side.
    pub mls_pending: HashMap<String, BTreeSet<PublicId>>,
}

pub(crate) struct Inner {
    pub identity: Identity,
    pub db: Database,
    pub transport: Transport,
    pub dht: SharedDht,
    pub blobs: SharedBlobHost,
    pub state: Mutex<State>,
    pub mls: Mutex<MlsEngine>,
    pub events: broadcast::Sender<NodeEvent>,
    pub config: NodeConfig,
}

/// Scope context: what a scope id refers to.
#[derive(Clone, Debug)]
pub(crate) enum ScopeKind {
    Guild { guild_id: String, channel: Channel },
    Dm(DmInfo),
}

/// Encrypts a message body for its scope: `(message_id, scope, body) -> sealed`.
type Sealer<'a> = Box<dyn FnOnce(&str, &str, &MessageBody) -> SealedBody + Send + 'a>;

/// Handle to a running node. Cheap to clone.
#[derive(Clone)]
pub struct RustMeshNode {
    pub(crate) inner: Arc<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Inner {
    pub(crate) fn st(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub(crate) fn emit(&self, ev: NodeEvent) {
        let _ = self.events.send(ev);
    }

    pub(crate) fn me(&self) -> PublicId {
        self.identity.public_id()
    }

    pub(crate) fn persist_mls(&self) {
        let bytes = lock(&self.mls).export_state();
        match bytes {
            Ok(b) => {
                if let Err(e) = self.db.kv_put("mls", &b) {
                    tracing::warn!(error = %e, "failed to persist MLS state");
                }
            }
            Err(e) => tracing::warn!(error = %e, "failed to export MLS state"),
        }
    }

    pub(crate) fn persist_op(&self, guild_id: &str, op: &SignedGuildOp) {
        if let Some(body) = op.body_unverified() {
            let _ = self.db.kv_put_json(&format!("guild:{guild_id}:op:{}", body.op_id), op);
        }
    }

    pub(crate) fn scope_kind(&self, scope: &str) -> Option<ScopeKind> {
        let st = self.st();
        if let Some(dm) = st.dms.get(scope) {
            return Some(ScopeKind::Dm(dm.clone()));
        }
        for (gid, g) in &st.guilds {
            if let Some(ch) = g.state.as_ref().and_then(|s| s.channels.get(scope)) {
                return Some(ScopeKind::Guild { guild_id: gid.clone(), channel: ch.clone() });
            }
        }
        None
    }

    pub(crate) fn guild_secret(&self, guild_id: &str) -> Option<[u8; 32]> {
        self.st().guilds.get(guild_id).map(|g| g.secret)
    }

    pub(crate) fn guild_state(&self, guild_id: &str) -> Option<GuildState> {
        self.st().guilds.get(guild_id).and_then(|g| g.state.clone())
    }

    /// Peers that should receive traffic for a scope (excluding ourselves).
    pub(crate) fn audience(&self, kind: &ScopeKind) -> Vec<PublicId> {
        let me = self.me();
        match kind {
            ScopeKind::Guild { guild_id, channel } => self
                .guild_state(guild_id)
                .map(|s| s.members.keys().filter(|m| **m != me && s.can_view_channel(m, &channel.id)).copied().collect())
                .unwrap_or_default(),
            ScopeKind::Dm(dm) => dm.peers.iter().filter(|p| **p != me).copied().collect(),
        }
    }

    /// Decrypt a verified envelope.
    pub(crate) fn decrypt(&self, kind: &ScopeKind, env: &MessageEnvelope) -> Option<MessageBody> {
        match (&env.body, kind) {
            (SealedBody::GuildKey(_), ScopeKind::Guild { guild_id, channel }) => {
                let secret = self.guild_secret(guild_id)?;
                open_body(&channel_key(&secret, &channel.id), env).ok()
            }
            (SealedBody::Mls(_), ScopeKind::Guild { .. }) => {
                self.db.kv_get_json::<MessageBody>(&format!("pt:{}:{}", env.id, env.revision)).ok().flatten()
            }
            (SealedBody::Direct(_), ScopeKind::Dm(dm)) => {
                let key = self.dm_key_for(dm)?;
                open_body(&key, env).ok()
            }
            _ => None,
        }
    }

    pub(crate) fn dm_key_for(&self, dm: &DmInfo) -> Option<zeroize::Zeroizing<[u8; 32]>> {
        if let Some(k) = &dm.group_key {
            let arr: [u8; 32] = hex::decode(k).ok()?.try_into().ok()?;
            return Some(zeroize::Zeroizing::new(arr));
        }
        let me = self.me();
        let peer = dm.peers.iter().find(|p| **p != me)?;
        let profile = self.st().profiles.get(peer).cloned()?;
        Some(dm_key(&self.identity, &profile))
    }

    pub(crate) fn display_name(&self, who: &PublicId) -> String {
        if *who == self.me() {
            return self.st().profile.profile.display_name.clone();
        }
        self.st().profiles.get(who).map(|p| p.profile.display_name.clone()).unwrap_or_else(|| format!("{}…", who.short()))
    }
}

impl RustMeshNode {
    /// Start a node. `name` seeds the username (and display name) when no profile exists yet.
    pub async fn start(
        identity: Identity,
        name: &str,
        db: Database,
        dht: SharedDht,
        blobs: SharedBlobHost,
        config: NodeConfig,
    ) -> NodeResult<(Self, broadcast::Receiver<NodeEvent>)> {
        let now = now_ms();
        let profile: SignedProfile = match db.kv_get_json::<SignedProfile>("profile").ok().flatten() {
            Some(p) if p.verify().is_ok() && p.profile.pubkey == identity.public_id() => p,
            _ => {
                let username: Username =
                    name.parse().unwrap_or_else(|_| Username::suggest(name).parse().expect("suggested username is valid"));
                let display =
                    if core_identity::validate_display_name(name).is_ok() { name.to_string() } else { username.as_str().to_string() };
                let p = SignedProfile::new(&identity, &username, &display, now)?;
                db.kv_put_json("profile", &p)?;
                p
            }
        };
        let mut guilds: BTreeMap<String, GuildRuntime> = BTreeMap::new();
        for (key, value) in db.kv_scan("guild:")? {
            let mut parts = key.splitn(4, ':');
            let (_, Some(gid), Some(kind)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let rt = guilds.entry(gid.to_string()).or_insert_with(|| GuildRuntime {
                ops: BTreeMap::new(),
                state: None,
                secret: [0u8; 32],
                pending_join: None,
            });
            match kind {
                "secret" => {
                    if let Some(arr) = hex::decode(&value).ok().and_then(|v| v.try_into().ok()) {
                        rt.secret = arr;
                    }
                }
                "op" => {
                    if let Ok(op) = serde_json::from_slice::<SignedGuildOp>(&value)
                        && let Some(b) = op.body_unverified()
                    {
                        rt.ops.insert(b.op_id, op);
                    }
                }
                "pending" => {
                    if let Ok(p) = serde_json::from_slice::<(SignedGuildOp, Vec<String>)>(&value) {
                        rt.pending_join = Some(p);
                    }
                }
                _ => {}
            }
        }
        for (gid, rt) in guilds.iter_mut() {
            rt.recompute(gid);
        }
        let friends: FriendBook = db.kv_get_json("friends").ok().flatten().unwrap_or_default();
        let profiles: HashMap<PublicId, SignedProfile> = db
            .kv_get_json::<Vec<SignedProfile>>("profiles")
            .ok()
            .flatten()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.verify().is_ok())
            .map(|p| (p.profile.pubkey, p))
            .collect();
        let tickets: HashMap<PublicId, String> =
            db.kv_get_json::<Vec<(PublicId, String)>>("tickets")?.unwrap_or_default().into_iter().collect();
        let dms: BTreeMap<String, DmInfo> = db.kv_get_json("dms")?.unwrap_or_default();
        let mls = match db.kv_get("mls")? {
            Some(bytes) => MlsEngine::restore(&identity, &bytes).or_else(|e| {
                tracing::warn!(error = %e, "MLS state unreadable; starting fresh");
                MlsEngine::new(&identity)
            })?,
            None => MlsEngine::new(&identity)?,
        };
        let (transport, net_rx) = Transport::bind(&identity.node_secret_bytes(), &config.transport, Some(profile.clone())).await?;
        let (events, events_rx) = broadcast::channel(4096);
        let inner = Arc::new(Inner {
            identity,
            db,
            transport,
            dht,
            blobs,
            state: Mutex::new(State {
                profile,
                status: PresenceStatus::Online,
                guilds,
                friends,
                presence: PresenceTracker::default(),
                profiles,
                tickets,
                dms,
                voice: HashMap::new(),
                my_voice: None,
                voice_media: HashMap::new(),
                typing_in: None,
                remote_buckets: HashMap::new(),
                mls_pending: HashMap::new(),
            }),
            mls: Mutex::new(mls),
            events,
            config,
        });
        inner.persist_mls();
        handlers::spawn_event_loop(inner.clone(), net_rx);
        if inner.config.background_tasks {
            handlers::spawn_background(inner.clone());
        }
        Ok((Self { inner }, events_rx))
    }

    /// Subscribe to node events.
    pub fn subscribe(&self) -> broadcast::Receiver<NodeEvent> {
        self.inner.events.subscribe()
    }

    pub fn identity(&self) -> &Identity {
        &self.inner.identity
    }

    pub fn me(&self) -> PublicId {
        self.inner.me()
    }

    pub fn db(&self) -> &Database {
        &self.inner.db
    }

    pub fn profile(&self) -> SignedProfile {
        self.inner.st().profile.clone()
    }

    pub fn username(&self) -> Username {
        self.profile().profile.username
    }

    /// Our dialable address ticket.
    pub fn ticket(&self) -> String {
        self.inner.transport.ticket()
    }

    pub fn net_info(&self) -> NetInfo {
        NetInfo {
            node_id: self.me(),
            bound: self.inner.transport.bound_sockets(),
            port_source: self.inner.transport.port_source(),
            connected: self.inner.transport.connected_peers().len(),
        }
    }

    pub fn connected_peers(&self) -> Vec<PublicId> {
        self.inner.transport.connected_peers()
    }

    pub fn is_connected(&self, peer: &PublicId) -> bool {
        self.inner.transport.is_connected(peer)
    }

    /// Dial a peer (ticket optional; falls back to DHT address record and address lookup).
    pub async fn connect_peer(&self, peer: PublicId, ticket: Option<&str>) -> NodeResult<()> {
        handlers::dial(&self.inner, peer, ticket.map(str::to_string)).await
    }

    pub fn disconnect_peer(&self, peer: &PublicId) {
        self.inner.transport.disconnect(peer);
    }

    // ------------------------------------------------------------------ profile & presence

    fn update_profile(&self, edit: impl FnOnce(&mut core_identity::Profile)) -> NodeResult<SignedProfile> {
        let new = {
            let st = self.inner.st();
            st.profile.update(&self.inner.identity, now_ms(), edit)?
        };
        self.inner.db.kv_put_json("profile", &new)?;
        self.inner.st().profile = new.clone();
        self.inner.transport.set_hello_profile(new.clone());
        for p in self.inner.transport.connected_peers() {
            self.inner.transport.send(&p, WireMessage::Profile(new.clone()));
        }
        self.inner.emit(NodeEvent::ProfileUpdated(self.me()));
        let inner = self.inner.clone();
        tokio::spawn(async move { handlers::publish_lookup(&inner).await });
        Ok(new)
    }

    /// Change the display name (free-form, not unique).
    /// Upload changed encrypted backups (account + guild logs) right now.
    pub async fn backup_now(&self) -> usize {
        backups::run_backups(&self.inner).await
    }

    /// Pull encrypted backups: account data on a fresh device, then every guild's op log.
    pub async fn restore_from_backup(&self) -> bool {
        let restored = backups::restore_account(&self.inner).await;
        let merged = backups::restore_guilds(&self.inner).await;
        restored || merged > 0
    }

    /// Republish every backup pointer we hold as custodian.
    pub async fn republish_backups(&self) -> usize {
        backups::republish_backups(&self.inner).await
    }

    pub fn set_display_name(&self, name: &str) -> NodeResult<SignedProfile> {
        let n = name.to_string();
        self.update_profile(move |p| p.display_name = n)
    }

    /// Change the username after checking nobody else holds it in the DHT.
    pub async fn change_username(&self, username: Username) -> NodeResult<SignedProfile> {
        if let Some(owner) = crate::dht::username_owner(self.inner.dht.as_ref(), &username).await
            && owner.profile.pubkey != self.me()
        {
            return Err(NodeError::Other(format!("{username} is already taken")));
        }
        self.update_profile(move |p| p.username = username)
    }

    /// Who holds a username in the DHT, if anyone (verified).
    pub async fn username_owner(&self, username: &Username) -> Option<PublicId> {
        crate::dht::username_owner(self.inner.dht.as_ref(), username).await.map(|p| p.profile.pubkey)
    }

    pub fn set_pronouns(&self, pronouns: Option<String>) -> NodeResult<SignedProfile> {
        self.update_profile(move |p| p.pronouns = pronouns)
    }

    pub fn set_accent_color(&self, color: Option<u32>) -> NodeResult<SignedProfile> {
        self.update_profile(move |p| p.accent_color = color)
    }

    pub fn set_banner_url(&self, url: Option<String>) -> NodeResult<SignedProfile> {
        self.update_profile(move |p| p.banner_url = url)
    }

    /// Process (crop to 5:2, 960×384 WebP) and upload a public profile banner.
    pub async fn upload_banner(&self, image_bytes: &[u8]) -> NodeResult<String> {
        let webp = core_identity::avatar::process_banner(image_bytes).map_err(|e| NodeError::Other(e.to_string()))?;
        let loc = self.inner.blobs.put(webp, Retention::Permanent).await?;
        self.set_banner_url(Some(loc.url.clone()))?;
        Ok(loc.url)
    }

    pub fn set_avatar_url(&self, url: Option<String>) -> NodeResult<SignedProfile> {
        self.update_profile(move |p| p.avatar_url = url)
    }

    pub fn set_custom_status(&self, s: Option<String>) -> NodeResult<SignedProfile> {
        self.update_profile(move |p| p.custom_status = s)
    }

    pub fn set_bio(&self, s: Option<String>) -> NodeResult<SignedProfile> {
        self.update_profile(move |p| p.bio = s)
    }

    /// Upload a processed 128×128 WebP avatar publicly and set it on the profile.
    pub async fn upload_avatar(&self, image_bytes: &[u8]) -> NodeResult<String> {
        let webp = core_identity::avatar::process_avatar(image_bytes).map_err(|e| NodeError::Other(e.to_string()))?;
        let loc = self.inner.blobs.put(webp, Retention::Permanent).await?;
        self.set_avatar_url(Some(loc.url.clone()))?;
        Ok(loc.url)
    }

    pub fn status(&self) -> PresenceStatus {
        self.inner.st().status
    }

    /// Set presence. Invisible stops all heartbeats and typing indicators and tells peers
    /// we went offline.
    pub fn set_status(&self, status: PresenceStatus) {
        let was = {
            let mut st = self.inner.st();
            std::mem::replace(&mut st.status, status)
        };
        if status == PresenceStatus::Invisible && was != PresenceStatus::Invisible {
            let profile_rev = self.profile().profile.revision;
            let hb = Signed::sign(
                &self.inner.identity,
                PRESENCE_DOMAIN,
                &core_guild::PresenceHeartbeat {
                    status: PresenceStatus::Offline,
                    custom_status: None,
                    profile_revision: profile_rev,
                    at: now_ms(),
                    typing_in: None,
                    voice_channel: None,
                },
            );
            for p in self.inner.transport.connected_peers() {
                self.inner.transport.send(&p, WireMessage::Presence(hb.clone()));
            }
        } else {
            handlers::send_heartbeat(&self.inner);
        }
        self.inner.emit(NodeEvent::PresenceChanged(self.me()));
    }

    /// Broadcast a typing indicator for a scope (suppressed while Invisible).
    pub fn set_typing(&self, scope: Option<String>) {
        self.inner.st().typing_in = scope;
        handlers::send_heartbeat(&self.inner);
    }

    /// Presence of another user as we see it.
    pub fn presence_of(&self, who: &PublicId) -> PresenceStatus {
        if *who == self.me() {
            return self.status();
        }
        self.inner.st().presence.status_of(who, now_ms())
    }

    pub fn is_typing(&self, who: &PublicId, scope: &str) -> bool {
        self.inner.st().presence.is_typing(who, scope, now_ms())
    }

    pub fn known_profile(&self, who: &PublicId) -> Option<SignedProfile> {
        if *who == self.me() {
            return Some(self.profile());
        }
        self.inner.st().profiles.get(who).cloned()
    }

    pub fn display_name(&self, who: &PublicId) -> String {
        self.inner.display_name(who)
    }

    // ------------------------------------------------------------------ guilds

    pub fn guilds(&self) -> Vec<GuildState> {
        self.inner.st().guilds.values().filter_map(|g| g.state.clone()).collect()
    }

    pub fn guild(&self, guild_id: &str) -> Option<GuildState> {
        self.inner.guild_state(guild_id)
    }

    /// Guild that owns a channel id.
    pub fn guild_of_channel(&self, channel_id: &str) -> Option<String> {
        match self.inner.scope_kind(channel_id)? {
            ScopeKind::Guild { guild_id, .. } => Some(guild_id),
            ScopeKind::Dm(_) => None,
        }
    }

    /// Create a guild with default channels.
    pub fn create_guild(&self, name: &str) -> NodeResult<String> {
        let (gid, ops) = core_guild::genesis_ops(&self.inner.identity, name, now_ms());
        let secret = core_identity::crypto::random_array::<32>();
        self.inner.db.kv_put(&format!("guild:{gid}:secret"), hex::encode(secret).as_bytes())?;
        for op in &ops {
            self.inner.persist_op(&gid, op);
        }
        let mut rt = GuildRuntime {
            ops: ops.iter().filter_map(|o| o.body_unverified().map(|b| (b.op_id, o.clone()))).collect(),
            state: None,
            secret,
            pending_join: None,
        };
        rt.recompute(&gid);
        self.inner.st().guilds.insert(gid.clone(), rt);
        self.inner.emit(NodeEvent::GuildUpdated(gid.clone()));
        Ok(gid)
    }

    /// Sign, apply locally and broadcast a guild operation.
    pub fn guild_op(&self, guild_id: &str, kind: GuildOpKind) -> NodeResult<()> {
        let op = sign_op(&self.inner.identity, guild_id, now_ms(), kind);
        handlers::ingest_ops(&self.inner, guild_id, vec![op.clone()], None)?;
        let applied =
            self.inner.guild_state(guild_id).is_some_and(|s| op.body_unverified().is_some_and(|b| s.applied_ops.contains(&b.op_id)));
        if !applied {
            return Err(NodeError::Other("operation rejected: missing permission".into()));
        }
        handlers::broadcast_guild(&self.inner, guild_id, WireMessage::GuildOps { guild_id: guild_id.into(), ops: vec![op] });
        handlers::reconcile_mls(&self.inner, guild_id);
        Ok(())
    }

    pub fn create_category(&self, guild_id: &str, name: &str) -> NodeResult<String> {
        let id = core_guild::new_id();
        let pos = self.guild(guild_id).map(|g| g.categories.len() as i32).unwrap_or(0);
        self.guild_op(guild_id, GuildOpKind::CreateCategory { id: id.clone(), name: name.into(), position: pos })?;
        Ok(id)
    }

    /// Create a channel. `hidden_role` makes it an OpenMLS-encrypted role-gated channel.
    pub fn create_channel(
        &self,
        guild_id: &str,
        name: &str,
        kind: ChannelKind,
        category_id: Option<String>,
        hidden_role: Option<String>,
    ) -> NodeResult<String> {
        let id = core_guild::new_id();
        let hidden = hidden_role.is_some();
        let channel = Channel {
            id: id.clone(),
            name: name.into(),
            kind,
            category_id,
            topic: None,
            required_role: hidden_role,
            position: 100,
            bitrate: None,
            user_limit: None,
            slow_mode_secs: 0,
            content: core_guild::ChannelContent::Default,
            video_720: false,
        };
        self.guild_op(guild_id, GuildOpKind::CreateChannel { channel })?;
        if hidden {
            // `guild_op` already reconciled MLS (creating the group on the committer);
            // make sure it exists even if reconciliation was skipped.
            let mut mls = lock(&self.inner.mls);
            if !mls.has_group(&id) {
                mls.create_group(&id)?;
            }
            drop(mls);
            self.inner.persist_mls();
        }
        Ok(id)
    }

    pub fn upsert_role(&self, guild_id: &str, role: Role) -> NodeResult<()> {
        self.guild_op(guild_id, GuildOpKind::UpsertRole { role })
    }

    pub fn grant_role(&self, guild_id: &str, member: PublicId, role_id: &str) -> NodeResult<()> {
        self.guild_op(guild_id, GuildOpKind::GrantRole { member, role_id: role_id.into() })
    }

    pub fn revoke_role(&self, guild_id: &str, member: PublicId, role_id: &str) -> NodeResult<()> {
        self.guild_op(guild_id, GuildOpKind::RevokeRole { member, role_id: role_id.into() })
    }

    pub fn kick(&self, guild_id: &str, member: PublicId) -> NodeResult<()> {
        self.guild_op(guild_id, GuildOpKind::Kick { member })
    }

    pub fn ban(&self, guild_id: &str, member: PublicId) -> NodeResult<()> {
        self.guild_op(guild_id, GuildOpKind::Ban { member })
    }

    pub fn rename_guild(&self, guild_id: &str, name: &str) -> NodeResult<()> {
        self.guild_op(guild_id, GuildOpKind::Rename { name: name.into() })
    }

    pub async fn set_guild_icon(&self, guild_id: &str, image_bytes: &[u8]) -> NodeResult<String> {
        let webp = core_identity::avatar::process_avatar(image_bytes).map_err(|e| NodeError::Other(e.to_string()))?;
        let loc = self.inner.blobs.put(webp, Retention::Permanent).await?;
        self.guild_op(guild_id, GuildOpKind::SetIcon { url: Some(loc.url.clone()) })?;
        Ok(loc.url)
    }

    /// Leave a guild (owners cannot leave; transfer is not supported).
    pub fn leave_guild(&self, guild_id: &str) -> NodeResult<()> {
        self.guild_op(guild_id, GuildOpKind::Leave)?;
        let prefix = format!("guild:{guild_id}:");
        for (k, _) in self.inner.db.kv_scan(&prefix)? {
            self.inner.db.kv_delete(&k)?;
        }
        self.inner.st().guilds.remove(guild_id);
        self.inner.emit(NodeEvent::GuildUpdated(guild_id.into()));
        Ok(())
    }

    // ------------------------------------------------------------------ invites

    /// Generate an `RM-XXXX-XXXX` invite: records a `CreateInvite` op, encrypts the manifest,
    /// uploads it anonymously and publishes the pointer to the code's DHT slot.
    pub async fn create_invite(&self, guild_id: &str, max_uses: Option<u32>, expires_in_secs: Option<i64>) -> NodeResult<InviteCode> {
        let now = now_ms();
        let state = self.guild(guild_id).ok_or_else(|| NodeError::Other("unknown guild".into()))?;
        if !state.has_permission(&self.me(), Permissions::CREATE_INVITE) {
            return Err(NodeError::Guild(core_guild::GuildError::Forbidden(Permissions::CREATE_INVITE)));
        }
        let invite_id = core_guild::new_id();
        let expires_at = expires_in_secs.map(|s| now + s * 1000);
        let create_op =
            sign_op(&self.inner.identity, guild_id, now, GuildOpKind::CreateInvite { invite_id: invite_id.clone(), max_uses, expires_at });
        handlers::ingest_ops(&self.inner, guild_id, vec![create_op.clone()], None)?;
        handlers::broadcast_guild(&self.inner, guild_id, WireMessage::GuildOps { guild_id: guild_id.into(), ops: vec![create_op.clone()] });
        let mut bootstrap = vec![self.ticket()];
        {
            let st = self.inner.st();
            for m in state.members.keys().filter(|m| **m != self.me()) {
                if let Some(t) = st.tickets.get(m)
                    && bootstrap.len() < 5
                {
                    bootstrap.push(t.clone());
                }
            }
        }
        let secret = self.inner.guild_secret(guild_id).ok_or_else(|| NodeError::Other("missing guild secret".into()))?;
        let manifest = InviteManifest {
            invite_id,
            guild_id: guild_id.into(),
            guild_name: state.name.clone(),
            guild_icon_url: state.icon_url.clone(),
            guild_secret: hex::encode(secret),
            inviter: self.me(),
            create_op,
            inviter_role_cert: None,
            bootstrap_peers: bootstrap,
            max_uses,
            expires_at,
            created_at: now,
        };
        let code = InviteCode::generate();
        let sealed = core_guild::seal_manifest(&self.inner.identity, &code, &manifest);
        let retention = match expires_in_secs {
            Some(s) if s <= 72 * 3600 => Retention::Ephemeral72h,
            _ => Retention::Permanent,
        };
        let loc = self.inner.blobs.put(sealed, retention).await?;
        let (slot_seed, _) = code.derive_keys();
        let pointer = serde_json::json!({ "v": 1, "url": loc.url }).to_string().into_bytes();
        self.inner.dht.put(*slot_seed, INVITE_SALT, pointer.clone(), now).await?;
        // Remember it so we keep republishing the pointer while online (BEP-44 items expire).
        self.inner.db.kv_put(&format!("myinvite:{}", code.raw()), &pointer)?;
        Ok(code)
    }

    /// Revoke an invite by id (the CRDT `RevokedInvites` set).
    pub fn revoke_invite(&self, guild_id: &str, invite_id: &str) -> NodeResult<()> {
        self.guild_op(guild_id, GuildOpKind::RevokeInvite { invite_id: invite_id.into() })
    }

    /// Resolve an invite code: DHT → blob host → decrypt + verify manifest.
    pub async fn resolve_invite(&self, code: &InviteCode) -> NodeResult<InviteManifest> {
        let (slot_seed, _) = code.derive_keys();
        let rec = self
            .inner
            .dht
            .get(crate::dht::slot_public(&slot_seed), INVITE_SALT)
            .await?
            .ok_or_else(|| NodeError::Other("invite not found".into()))?;
        let v: serde_json::Value = serde_json::from_slice(&rec.value).map_err(|e| NodeError::Other(e.to_string()))?;
        let url = v.get("url").and_then(|u| u.as_str()).ok_or_else(|| NodeError::Other("bad invite pointer".into()))?;
        let sealed = self.inner.blobs.get(url, 64 * 1024).await?;
        let manifest = core_guild::open_manifest(code, &sealed)?;
        manifest.check_usable(now_ms(), None)?;
        Ok(manifest)
    }

    /// Join a guild with an invite code. Solves the join proof-of-work and contacts the
    /// bootstrap peers; returns once a member accepted us (or errors if none reachable).
    pub async fn join_via_invite(&self, code: &InviteCode) -> NodeResult<String> {
        let manifest = self.resolve_invite(code).await?;
        let gid = manifest.guild_id.clone();
        if self.guild(&gid).is_some_and(|s| s.is_member(&self.me())) {
            return Ok(gid);
        }
        let secret = manifest.guild_secret_bytes().ok_or_else(|| NodeError::Other("bad guild secret".into()))?;
        let join_op = sign_op(&self.inner.identity, &gid, now_ms(), GuildOpKind::Join { invite_id: Some(manifest.invite_id.clone()) });
        self.inner.db.kv_put(&format!("guild:{gid}:secret"), hex::encode(secret).as_bytes())?;
        self.inner.db.kv_put_json(&format!("guild:{gid}:pending"), &(join_op.clone(), manifest.bootstrap_peers.clone()))?;
        self.inner.persist_op(&gid, &manifest.create_op);
        self.inner.persist_op(&gid, &join_op);
        {
            let mut st = self.inner.st();
            let rt = st.guilds.entry(gid.clone()).or_insert_with(|| GuildRuntime {
                ops: BTreeMap::new(),
                state: None,
                secret,
                pending_join: None,
            });
            rt.secret = secret;
            for op in [&manifest.create_op, &join_op] {
                if let Some(b) = op.body_unverified() {
                    rt.ops.insert(b.op_id, op.clone());
                }
            }
            rt.pending_join = Some((join_op.clone(), manifest.bootstrap_peers.clone()));
        }
        let mut rx = self.subscribe();
        handlers::attempt_join(&self.inner, &gid).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            if self.guild(&gid).is_some_and(|s| s.is_member(&self.me())) {
                return Ok(gid);
            }
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                _ => return Err(NodeError::Other("no guild member reachable yet; will retry in the background".into())),
            }
        }
    }

    // ------------------------------------------------------------------ messaging

    /// Open (or create) a 1-on-1 DM with a known profile.
    pub fn open_dm(&self, peer: &SignedProfile) -> NodeResult<String> {
        peer.verify()?;
        let id = dm_id(&self.me(), &peer.profile.pubkey);
        let mut st = self.inner.st();
        st.profiles.entry(peer.profile.pubkey).or_insert_with(|| peer.clone());
        st.dms.entry(id.clone()).or_insert_with(|| DmInfo {
            id: id.clone(),
            peers: vec![self.inner.me(), peer.profile.pubkey],
            name: None,
            group_key: None,
            last_activity: now_ms(),
        });
        let dms = st.dms.clone();
        drop(st);
        self.inner.db.kv_put_json("dms", &dms)?;
        Ok(id)
    }

    pub fn dms(&self) -> Vec<DmInfo> {
        let mut v: Vec<DmInfo> = self.inner.st().dms.values().cloned().collect();
        v.sort_by_key(|d| std::cmp::Reverse(d.last_activity));
        v
    }

    fn resolve_mentions(&self, kind: &ScopeKind, text: &str) -> (Vec<PublicId>, bool) {
        let candidates: Vec<PublicId> = match kind {
            ScopeKind::Guild { guild_id, .. } => self.guild(guild_id).map(|s| s.members.keys().copied().collect()).unwrap_or_default(),
            ScopeKind::Dm(dm) => dm.peers.clone(),
        };
        let names: Vec<(String, PublicId)> = candidates.iter().map(|pk| (self.display_name(pk), *pk)).collect();
        parse_mentions(text, |name| {
            names
                .iter()
                .find(|(n, pk)| {
                    n.eq_ignore_ascii_case(name)
                        || self
                            .known_profile(pk)
                            .is_some_and(|p| p.profile.username.as_str().eq_ignore_ascii_case(name.trim_start_matches('@')))
                })
                .map(|(_, pk)| *pk)
        })
    }

    fn sealer(&self, kind: &ScopeKind) -> NodeResult<Sealer<'_>> {
        match kind {
            ScopeKind::Guild { guild_id, channel } if channel.is_hidden() => {
                let channel_id = channel.id.clone();
                let _ = guild_id;
                Ok(Box::new(move |_id: &str, _scope: &str, body: &MessageBody| {
                    let plain = serde_json::to_vec(body).expect("serializable");
                    let ct = lock(&self.inner.mls).encrypt(&channel_id, &plain).unwrap_or_default();
                    SealedBody::Mls(data_encoding::BASE64.encode(&ct))
                }))
            }
            ScopeKind::Guild { guild_id, channel } => {
                let secret = self.inner.guild_secret(guild_id).ok_or_else(|| NodeError::Other("missing guild secret".into()))?;
                let key = channel_key(&secret, &channel.id);
                Ok(Box::new(move |id: &str, scope: &str, body: &MessageBody| SealedBody::GuildKey(seal_body(&key, id, scope, body))))
            }
            ScopeKind::Dm(dm) => {
                let key = self.inner.dm_key_for(dm).ok_or_else(|| NodeError::Other("peer profile unknown; cannot derive DM key".into()))?;
                Ok(Box::new(move |id: &str, scope: &str, body: &MessageBody| SealedBody::Direct(seal_body(&key, id, scope, body))))
            }
        }
    }

    fn check_can_send(&self, kind: &ScopeKind) -> NodeResult<()> {
        if let ScopeKind::Guild { guild_id, channel } = kind {
            let state = self.guild(guild_id).ok_or_else(|| NodeError::Other("unknown guild".into()))?;
            if !state.can_view_channel(&self.me(), &channel.id) || !state.has_permission(&self.me(), Permissions::SEND_MESSAGES) {
                return Err(NodeError::Guild(core_guild::GuildError::Forbidden(Permissions::SEND_MESSAGES)));
            }
            if channel.is_hidden() && !lock(&self.inner.mls).has_group(&channel.id) {
                return Err(NodeError::Other("hidden channel keys not received yet".into()));
            }
        }
        Ok(())
    }

    /// Send a message to a channel or DM. Returns the message id.
    pub async fn send_message(&self, scope: &str, mut body: MessageBody) -> NodeResult<String> {
        let kind = self.inner.scope_kind(scope).ok_or_else(|| NodeError::Other("unknown channel or DM".into()))?;
        self.check_can_send(&kind)?;
        let (mentions, everyone) = self.resolve_mentions(&kind, &body.text);
        body.mentions = mentions;
        body.mention_everyone = everyone;
        let guild_id = match &kind {
            ScopeKind::Guild { guild_id, .. } => Some(guild_id.clone()),
            ScopeKind::Dm(_) => None,
        };
        let sealer = self.sealer(&kind)?;
        let stored = compose(&self.inner.identity, scope, guild_id.as_deref(), now_ms(), &body, sealer)?;
        let env = verify_stored(&stored, None)?;
        if matches!(env.body, SealedBody::Mls(_)) {
            self.inner.db.kv_put_json(&format!("pt:{}:{}", env.id, env.revision), &body)?;
        }
        handlers::store_and_fanout(&self.inner, &kind, &env, &stored, None)?;
        Ok(env.id)
    }

    /// Upload an attachment (encrypted) and send it with optional text.
    pub async fn send_attachment(&self, scope: &str, filename: &str, data: &[u8], text: &str) -> NodeResult<String> {
        let meta = storage_vault::upload_attachment(self.inner.blobs.as_ref(), filename, data)
            .await
            .map_err(|e| NodeError::Other(e.to_string()))?;
        self.send_message(scope, MessageBody { text: text.into(), attachments: vec![meta], ..Default::default() }).await
    }

    /// Download and decrypt an attachment.
    pub async fn download_attachment(&self, meta: &storage_vault::AttachmentMeta) -> NodeResult<Vec<u8>> {
        storage_vault::download_attachment(self.inner.blobs.as_ref(), meta).await.map_err(|e| NodeError::Other(e.to_string()))
    }

    fn find_stored(&self, scope: &str, id: &str) -> NodeResult<Option<(i64, StoredMessage)>> {
        for doc in self.inner.db.list_docs(scope)? {
            let b = self.inner.db.load_bucket(scope, doc.bucket)?;
            if let Some(json) = b.get_message(id)
                && let Some(s) = StoredMessage::from_json(&json)
            {
                return Ok(Some((doc.bucket, s)));
            }
        }
        Ok(None)
    }

    /// Edit one of our own messages.
    pub async fn edit_message(&self, scope: &str, id: &str, new_text: &str) -> NodeResult<()> {
        let kind = self.inner.scope_kind(scope).ok_or_else(|| NodeError::Other("unknown scope".into()))?;
        let (_, original) = self.find_stored(scope, id)?.ok_or_else(|| NodeError::Other("message not found".into()))?;
        let old_env = verify_stored(&original, Some(id))?;
        let mut body = self.inner.decrypt(&kind, &old_env).unwrap_or_default();
        body.text = new_text.to_string();
        let (m, e) = self.resolve_mentions(&kind, new_text);
        body.mentions = m;
        body.mention_everyone = e;
        let sealer = self.sealer(&kind)?;
        let stored = edit(&self.inner.identity, &original, now_ms(), &body, sealer)?;
        let env = verify_stored(&stored, Some(id))?;
        if matches!(env.body, SealedBody::Mls(_)) {
            self.inner.db.kv_put_json(&format!("pt:{}:{}", env.id, env.revision), &body)?;
        }
        handlers::store_and_fanout(&self.inner, &kind, &env, &stored, None)?;
        Ok(())
    }

    /// Delete a message for everyone (author or MANAGE_MESSAGES/ADMINISTRATOR).
    /// All peers wipe it from their CRDT, compact history and VACUUM the database.
    pub async fn delete_message(&self, scope: &str, id: &str) -> NodeResult<()> {
        let kind = self.inner.scope_kind(scope).ok_or_else(|| NodeError::Other("unknown scope".into()))?;
        let (bucket, original) = self.find_stored(scope, id)?.ok_or_else(|| NodeError::Other("message not found".into()))?;
        let env = verify_stored(&original, Some(id))?;
        let guild_id = match &kind {
            ScopeKind::Guild { guild_id, .. } => Some(guild_id.clone()),
            ScopeKind::Dm(_) => None,
        };
        let role_cert = guild_id.as_ref().and_then(|g| handlers::my_manage_messages_cert(&self.inner, g));
        let tomb = MessageDeleteTombstone::create(&self.inner.identity, id, scope, guild_id.as_deref(), now_ms(), role_cert);
        let gstate = guild_id.as_ref().and_then(|g| self.guild(g));
        tomb.verify(Some(&env.author), gstate.as_ref())?;
        handlers::apply_tombstone(&self.inner, scope, bucket, &tomb)?;
        let frame = WireMessage::Tombstone { scope: scope.into(), bucket, tombstone: tomb.to_json(), outbox_id: format!("del-{id}") };
        handlers::fanout_frame(&self.inner, &kind, frame, &format!("del-{id}"), None);
        Ok(())
    }

    /// "Delete for me": hide locally only.
    pub fn delete_for_me(&self, scope: &str, id: &str) -> NodeResult<()> {
        self.inner.db.hide_locally(id)?;
        self.inner.emit(NodeEvent::MessagesChanged { scope: scope.into() });
        Ok(())
    }

    /// Toggle a reaction.
    pub fn react(&self, scope: &str, id: &str, emoji: &str, on: bool) -> NodeResult<()> {
        let kind = self.inner.scope_kind(scope).ok_or_else(|| NodeError::Other("unknown scope".into()))?;
        let (bucket, _) = self.find_stored(scope, id)?.ok_or_else(|| NodeError::Other("message not found".into()))?;
        let b = self.inner.db.load_bucket(scope, bucket)?;
        b.set_reaction(id, emoji, &self.me().to_hex(), on)?;
        self.inner.db.save_bucket(&b)?;
        let frame = WireMessage::Reaction { scope: scope.into(), bucket, message_id: id.into(), emoji: emoji.into(), on };
        for p in self.inner.audience(&kind) {
            self.inner.transport.send(&p, frame.clone());
        }
        self.inner.emit(NodeEvent::MessagesChanged { scope: scope.into() });
        Ok(())
    }

    /// The newest `limit` visible messages of a scope, oldest first.
    pub fn messages(&self, scope: &str, limit: usize) -> NodeResult<Vec<DisplayMessage>> {
        let Some(kind) = self.inner.scope_kind(scope) else { return Ok(vec![]) };
        let hidden = self.inner.db.hidden_ids()?;
        let mut out: Vec<DisplayMessage> = Vec::new();
        for doc in self.inner.db.list_docs(scope)? {
            let b = self.inner.db.load_bucket(scope, doc.bucket)?;
            for (id, json) in b.messages() {
                if hidden.contains(&id) {
                    continue;
                }
                let Some(stored) = StoredMessage::from_json(&json) else { continue };
                let Ok(env) = verify_stored(&stored, Some(&id)) else { continue };
                if env.scope != scope {
                    continue;
                }
                let body = self.inner.decrypt(&kind, &env);
                out.push(DisplayMessage {
                    id: env.id.clone(),
                    scope: scope.into(),
                    author: env.author,
                    created_at: env.created_at,
                    edited_at: env.edited_at,
                    body,
                    reactions: b.reactions(&id),
                });
            }
            if out.len() >= limit {
                break;
            }
        }
        out.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        if out.len() > limit {
            out.drain(..out.len() - limit);
        }
        Ok(out)
    }

    /// Request the next older history bucket from peers (scroll-up).
    pub fn load_older(&self, scope: &str) -> NodeResult<bool> {
        handlers::request_older(&self.inner, scope)
    }

    // ------------------------------------------------------------------ friends

    pub fn friends(&self) -> FriendBook {
        self.inner.st().friends.clone()
    }

    /// Look up `Nick#XXXX` in the DHT.
    /// Resolve a `@username` (known contacts first, then the DHT).
    pub async fn lookup_username(&self, username: &Username) -> NodeResult<Option<SignedProfile>> {
        handlers::lookup_username(&self.inner, username).await
    }

    /// Send a friend request to a known profile (live if connected, dead-drop otherwise).
    pub async fn send_friend_request(&self, target: &SignedProfile) -> NodeResult<()> {
        target.verify()?;
        let msg = {
            let mut st = self.inner.st();
            let me_profile = st.profile.clone();
            st.profiles.insert(target.profile.pubkey, target.clone());
            st.friends.send_request(&self.inner.identity, &me_profile, target, now_ms()).map_err(|e| NodeError::Other(e.to_string()))?
        };
        handlers::persist_social(&self.inner);
        handlers::deliver_friend(&self.inner, target, msg).await;
        self.inner.emit(NodeEvent::FriendsChanged);
        Ok(())
    }

    /// Resolve a handle and send a friend request.
    pub async fn add_friend_by_username(&self, username: &Username) -> NodeResult<SignedProfile> {
        let p = self.lookup_username(username).await?.ok_or_else(|| NodeError::Other(format!("{username} not found")))?;
        self.send_friend_request(&p).await?;
        Ok(p)
    }

    pub async fn accept_friend(&self, who: &PublicId) -> NodeResult<()> {
        let (msg, target) = {
            let mut st = self.inner.st();
            let me_profile = st.profile.clone();
            let target = st.friends.entries.get(who).map(|e| e.profile.clone());
            (st.friends.accept(&self.inner.identity, &me_profile, who, now_ms()), target)
        };
        handlers::persist_social(&self.inner);
        if let (Some(msg), Some(target)) = (msg, target) {
            handlers::deliver_friend(&self.inner, &target, msg).await;
        }
        self.inner.emit(NodeEvent::FriendsChanged);
        Ok(())
    }

    pub async fn remove_friend(&self, who: &PublicId) -> NodeResult<()> {
        let (msg, target) = {
            let mut st = self.inner.st();
            let me_profile = st.profile.clone();
            let target = st.friends.entries.get(who).map(|e| e.profile.clone());
            (st.friends.remove(&self.inner.identity, &me_profile, who, now_ms()), target)
        };
        handlers::persist_social(&self.inner);
        if let (Some(msg), Some(target)) = (msg, target) {
            handlers::deliver_friend(&self.inner, &target, msg).await;
        }
        self.inner.emit(NodeEvent::FriendsChanged);
        Ok(())
    }

    pub fn block(&self, who: &PublicId) -> NodeResult<()> {
        let profile = self.known_profile(who).ok_or_else(|| NodeError::Other("unknown user".into()))?;
        self.inner.st().friends.block(&profile, now_ms());
        handlers::persist_social(&self.inner);
        self.inner.emit(NodeEvent::FriendsChanged);
        Ok(())
    }

    pub fn unblock(&self, who: &PublicId) {
        self.inner.st().friends.unblock(who);
        handlers::persist_social(&self.inner);
        self.inner.emit(NodeEvent::FriendsChanged);
    }

    pub fn relationship(&self, who: &PublicId) -> Option<Relationship> {
        self.inner.st().friends.entries.get(who).map(|e| e.relationship)
    }

    // ------------------------------------------------------------------ voice & media

    /// Join a voice channel (announces membership; media flows as QUIC datagrams).
    pub fn join_voice(&self, channel_id: &str, video: bool, screen: bool) {
        let previous = self.inner.st().my_voice.replace(channel_id.to_string());
        if let Some(prev) = previous
            && prev != channel_id
        {
            self.leave_voice();
            self.inner.st().my_voice = Some(channel_id.to_string());
        }
        self.inner.st().voice.entry(channel_id.into()).or_default().insert(self.me());
        if let Some(kind) = self.inner.scope_kind(channel_id) {
            for p in self.inner.audience(&kind) {
                self.inner.transport.send(&p, WireMessage::Voice { channel_id: channel_id.into(), joined: true, video, screen });
            }
        }
        self.inner.emit(NodeEvent::VoiceChanged { channel: channel_id.into() });
    }

    pub fn leave_voice(&self) {
        let Some(ch) = self.inner.st().my_voice.take() else { return };
        if let Some(set) = self.inner.st().voice.get_mut(&ch) {
            set.remove(&self.me());
        }
        if let Some(kind) = self.inner.scope_kind(&ch) {
            for p in self.inner.audience(&kind) {
                self.inner.transport.send(&p, WireMessage::Voice { channel_id: ch.clone(), joined: false, video: false, screen: false });
            }
        }
        self.inner.emit(NodeEvent::VoiceChanged { channel: ch });
    }

    /// Announce whether our camera / screen share is on to the voice channel.
    pub fn set_voice_media(&self, video: bool, screen: bool) {
        let Some(ch) = self.voice_channel() else { return };
        self.inner.st().voice_media.insert(self.me(), (video, screen));
        if let Some(kind) = self.inner.scope_kind(&ch) {
            for p in self.inner.audience(&kind) {
                self.inner.transport.send(&p, WireMessage::Voice { channel_id: ch.clone(), joined: true, video, screen });
            }
        }
        self.inner.emit(NodeEvent::VoiceChanged { channel: ch });
    }

    /// (camera on, screen share on) of a voice participant.
    pub fn voice_media(&self, who: &PublicId) -> (bool, bool) {
        self.inner.st().voice_media.get(who).copied().unwrap_or((false, false))
    }

    pub fn voice_channel(&self) -> Option<String> {
        self.inner.st().my_voice.clone()
    }

    pub fn voice_members(&self, channel_id: &str) -> Vec<PublicId> {
        self.inner.st().voice.get(channel_id).map(|s| s.iter().copied().collect()).unwrap_or_default()
    }

    /// Send a media datagram to the other participants of our voice channel.
    pub fn send_media(&self, data: Bytes) -> usize {
        let Some(ch) = self.voice_channel() else { return 0 };
        let me = self.me();
        let peers: Vec<PublicId> = self.voice_members(&ch).into_iter().filter(|p| *p != me).collect();
        peers.iter().filter(|p| self.inner.transport.send_datagram(p, data.clone())).count()
    }

    /// Ring a DM peer.
    pub fn ring(&self, dm: &str, video: bool) {
        if let Some(ScopeKind::Dm(info)) = self.inner.scope_kind(dm) {
            for p in info.peers.iter().filter(|p| **p != self.me()) {
                self.inner.transport.send(p, WireMessage::CallRing { dm_id: dm.into(), video });
            }
        }
    }

    // ------------------------------------------------------------------ offline delivery

    /// Publish dead-drop bundles for every target with unacknowledged outbox items.
    pub async fn flush_dead_drops(&self) -> NodeResult<usize> {
        handlers::flush_dead_drops(&self.inner).await
    }

    /// Poll our mailbox slots (and those of our guilds) and ingest any bundles found.
    pub async fn poll_dead_drops(&self) -> NodeResult<usize> {
        handlers::poll_dead_drops(&self.inner).await
    }

    /// Republish every dead-drop custody record we hold (runs automatically every 30 min).
    pub async fn republish_custody(&self) -> usize {
        handlers::republish_custody(&self.inner).await
    }

    /// Number of live dead-drop custody records this node keeps republishing.
    pub fn custody_len(&self) -> usize {
        handlers::custody_records(&self.inner).len()
    }

    /// Number of unacknowledged outbox items.
    pub fn outbox_len(&self) -> usize {
        self.inner.db.outbox_all().map(|v| v.len()).unwrap_or(0)
    }

    /// Publish our address record and `Nick#XXXX` lookup record to the DHT.
    pub async fn publish_to_dht(&self) {
        handlers::publish_lookup(&self.inner).await;
    }

    /// MLS epoch of a hidden channel on this device (diagnostics / tests).
    pub fn mls_epoch(&self, channel_id: &str) -> Option<u64> {
        lock(&self.inner.mls).epoch(channel_id)
    }

    pub fn has_mls_group(&self, channel_id: &str) -> bool {
        lock(&self.inner.mls).has_group(channel_id)
    }

    /// Graceful shutdown: flush dead-drops, say goodbye, close the endpoint.
    pub async fn shutdown(&self) {
        if self.outbox_len() > 0
            && let Err(e) = self.flush_dead_drops().await
        {
            tracing::warn!(error = %e, "dead-drop flush on exit failed");
        }
        self.leave_voice();
        self.inner.transport.shutdown().await;
    }
}

pub(crate) fn dm_target_for(inner: &Inner, peer: &PublicId) -> Option<DropTarget> {
    let p = inner.st().profiles.get(peer).cloned()?;
    Some(DropTarget::User { pubkey: *peer, x25519: p.profile.x25519 })
}
