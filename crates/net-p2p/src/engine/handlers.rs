//! Network event handling, synchronization, MLS orchestration and background tasks.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use core_guild::message::verify_stored;
use core_guild::{
    GUILD_OP_DOMAIN, GuildOpKind, GuildState, MessageDeleteTombstone, MlsEvent, Permissions, Relationship, SealedBody, SignedGuildOp,
    StoredMessage, dm_id, heartbeat,
};
use core_identity::{PresenceStatus, PublicId, SignedProfile, Username, now_ms};
use local_db::{ApplyOutcome, SYNC_WINDOW_MESSAGES, bucket_for};
use tokio::sync::mpsc;

use super::{DmInfo, Inner, NodeError, NodeEvent, NodeResult, Notification, NotifyKind, ScopeKind, dm_target_for};
use crate::deaddrop::{self, DropTarget, SaltKind};
use crate::dht::ADDR_SALT;
use crate::transport::NetEvent;
use crate::wire::{JOIN_POW_BITS, WireMessage, solve_join_pow, verify_join_pow};

const PROFILE_SALT: &[u8] = b"profile";

fn lock_mls(inner: &Inner) -> std::sync::MutexGuard<'_, core_guild::MlsEngine> {
    inner.mls.lock().unwrap_or_else(|p| p.into_inner())
}

// ---------------------------------------------------------------------------- loops

pub(super) fn spawn_event_loop(inner: Arc<Inner>, mut rx: mpsc::UnboundedReceiver<NetEvent>) {
    tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            handle_net(&inner, ev).await;
        }
    });
}

pub(super) fn spawn_background(inner: Arc<Inner>) {
    let weak = Arc::downgrade(&inner);
    drop(inner);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut tick: u64 = 0;
        loop {
            let Some(inner) = weak.upgrade() else { break };
            let hb_every = inner.config.heartbeat_every.as_secs().max(5);
            if tick.is_multiple_of(hb_every) {
                send_heartbeat(&inner);
            }
            if tick % 60 == 5 {
                retry_pending_joins(&inner).await;
                reconnect_known(&inner).await;
                let stale = inner.db.outbox_all().map(|v| v.iter().any(|i| now_ms() - i.created_at > 15_000)).unwrap_or(false);
                if stale && let Err(e) = flush_dead_drops(&inner).await {
                    tracing::debug!(error = %e, "dead-drop flush failed");
                }
            }
            if tick % 120 == 10
                && let Err(e) = poll_dead_drops(&inner).await
            {
                tracing::debug!(error = %e, "dead-drop poll failed");
            }
            if tick % 1800 == 3 {
                publish_lookup(&inner).await;
            }
            if tick % 1800 == 900 {
                let n = republish_custody(&inner).await;
                tracing::debug!(records = n, "republished dead-drop custody records");
            }
            if tick == 25 {
                if super::backups::restore_account(&inner).await {
                    tracing::info!("account restored from encrypted backup");
                }
            } else if tick % 21600 == 60 {
                let n = super::backups::restore_guilds(&inner).await;
                tracing::debug!(ops = n, "merged guild backups");
            }
            if tick % 1800 == 1500 || tick == 120 {
                let n = super::backups::run_backups(&inner).await;
                tracing::debug!(uploaded = n, "encrypted backups");
            }
            if tick % 1800 == 1200 {
                let n = super::backups::republish_backups(&inner).await;
                tracing::debug!(records = n, "republished backup pointers");
            }
            if tick % 600 == 30 {
                let _ = inner.db.enforce_disk_cap(&[]);
            }
            drop(inner);
            tick += 1;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

async fn retry_pending_joins(inner: &Arc<Inner>) {
    let pending: Vec<String> = inner.st().guilds.iter().filter(|(_, g)| g.pending_join.is_some()).map(|(id, _)| id.clone()).collect();
    for gid in pending {
        attempt_join(inner, &gid).await;
    }
}

async fn reconnect_known(inner: &Arc<Inner>) {
    let me = inner.me();
    let candidates: Vec<PublicId> = {
        let st = inner.st();
        let mut set: BTreeSet<PublicId> = st.friends.with(Relationship::Friend).map(|(pk, _)| *pk).collect();
        for g in st.guilds.values() {
            if let Some(s) = &g.state {
                set.extend(s.members.keys().copied());
            }
        }
        set.into_iter().filter(|p| *p != me && st.tickets.contains_key(p)).collect()
    };
    for p in candidates.into_iter().filter(|p| !inner.transport.is_connected(p)).take(8) {
        let _ = tokio::time::timeout(Duration::from_secs(10), dial(inner, p, None)).await;
    }
}

// ---------------------------------------------------------------------------- dialing & DHT

pub(super) async fn dial(inner: &Arc<Inner>, peer: PublicId, ticket: Option<String>) -> NodeResult<()> {
    if inner.transport.is_connected(&peer) {
        return Ok(());
    }
    let mut ticket = ticket.or_else(|| inner.st().tickets.get(&peer).cloned());
    if ticket.is_none()
        && let Ok(Some(rec)) = inner.dht.get(*peer.as_bytes(), ADDR_SALT).await
    {
        ticket = String::from_utf8(rec.value).ok();
    }
    inner.transport.connect(peer, ticket.as_deref()).await?;
    Ok(())
}

pub(super) async fn publish_lookup(inner: &Arc<Inner>) {
    let profile = inner.st().profile.clone();
    let now = now_ms();
    if let Ok(bytes) = postcard::to_stdvec(&profile)
        && bytes.len() <= crate::dht::MAX_VALUE
    {
        let seed = profile.profile.username.lookup_slot();
        if let Err(e) = inner.dht.put(seed, PROFILE_SALT, bytes, now).await {
            tracing::debug!(error = %e, "profile lookup publish failed");
        }
    }
    let ticket = inner.transport.ticket();
    if ticket.len() <= crate::dht::MAX_VALUE {
        let secret = inner.identity.node_secret_bytes();
        if let Err(e) = inner.dht.put(*secret, ADDR_SALT, ticket.into_bytes(), now).await {
            tracing::debug!(error = %e, "address record publish failed");
        }
    }
    if let Ok(invites) = inner.db.kv_scan("myinvite:") {
        for (key, pointer) in invites {
            let raw = key.trim_start_matches("myinvite:");
            if let Ok(code) = format!("RM{raw}").parse::<core_guild::InviteCode>() {
                let (seed, _) = code.derive_keys();
                let _ = inner.dht.put(*seed, super::INVITE_SALT, pointer, now).await;
            }
        }
    }
}

pub(super) async fn lookup_username(inner: &Arc<Inner>, username: &Username) -> NodeResult<Option<SignedProfile>> {
    if let Some(p) = inner.st().profiles.values().find(|p| &p.profile.username == username).cloned() {
        return Ok(Some(p));
    }
    let Some(p) = crate::dht::username_owner(inner.dht.as_ref(), username).await else { return Ok(None) };
    inner.st().profiles.insert(p.profile.pubkey, p.clone());
    persist_social(inner);
    Ok(Some(p))
}

pub(super) fn persist_social(inner: &Inner) {
    let (friends, profiles, tickets, dms) = {
        let st = inner.st();
        (
            st.friends.clone(),
            st.profiles.values().cloned().collect::<Vec<_>>(),
            st.tickets.iter().map(|(k, v)| (*k, v.clone())).collect::<Vec<_>>(),
            st.dms.clone(),
        )
    };
    let _ = inner.db.kv_put_json("friends", &friends);
    let _ = inner.db.kv_put_json("profiles", &profiles);
    let _ = inner.db.kv_put_json("tickets", &tickets);
    let _ = inner.db.kv_put_json("dms", &dms);
}

// ---------------------------------------------------------------------------- presence

pub(super) fn send_heartbeat(inner: &Inner) {
    let (status, custom, rev, typing, voice) = {
        let st = inner.st();
        (st.status, st.profile.profile.custom_status.clone(), st.profile.profile.revision, st.typing_in.clone(), st.my_voice.clone())
    };
    let Some(hb) = heartbeat(&inner.identity, status, custom, rev, now_ms(), typing, voice) else { return };
    for p in inner.transport.connected_peers() {
        inner.transport.send(&p, WireMessage::Presence(hb.clone()));
    }
}

// ---------------------------------------------------------------------------- guild ops

/// Ingest ops for a guild we know (member or joining). Returns Ok even if nothing changed.
pub(super) fn ingest_ops(inner: &Inner, guild_id: &str, ops: Vec<SignedGuildOp>, from: Option<PublicId>) -> NodeResult<()> {
    let me = inner.me();
    let mut fresh = Vec::new();
    let (changed, joined) = {
        let mut st = inner.st();
        let Some(rt) = st.guilds.get_mut(guild_id) else { return Ok(()) };
        for op in ops {
            let Ok(body) = op.verify(GUILD_OP_DOMAIN) else { continue };
            if body.guild_id != guild_id || rt.ops.contains_key(&body.op_id) {
                continue;
            }
            rt.ops.insert(body.op_id.clone(), op.clone());
            fresh.push(op);
        }
        if fresh.is_empty() {
            return Ok(());
        }
        let before = rt.state.clone();
        rt.recompute(guild_id);
        let was_member = before.as_ref().is_some_and(|s| s.is_member(&me));
        let is_member = rt.state.as_ref().is_some_and(|s| s.is_member(&me));
        let joined = !was_member && is_member;
        if joined {
            rt.pending_join = None;
        }
        (before != rt.state, joined)
    };
    for op in &fresh {
        inner.persist_op(guild_id, op);
    }
    if joined {
        let _ = inner.db.kv_delete(&format!("guild:{guild_id}:pending"));
        inner.emit(NodeEvent::GuildJoined(guild_id.into()));
    }
    if changed {
        inner.emit(NodeEvent::GuildUpdated(guild_id.into()));
    }
    // Gossip fresh ops to other connected members.
    if from.is_some()
        && let Some(state) = inner.guild_state(guild_id)
    {
        for p in inner.transport.connected_peers() {
            if Some(p) != from && state.is_member(&p) {
                inner.transport.send(&p, WireMessage::GuildOps { guild_id: guild_id.into(), ops: fresh.clone() });
            }
        }
    }
    Ok(())
}

pub(super) fn broadcast_guild(inner: &Inner, guild_id: &str, frame: WireMessage) {
    let Some(state) = inner.guild_state(guild_id) else { return };
    let me = inner.me();
    for p in inner.transport.connected_peers() {
        if p != me && state.is_member(&p) {
            inner.transport.send(&p, frame.clone());
        }
    }
}

pub(super) fn my_manage_messages_cert(inner: &Inner, guild_id: &str) -> Option<SignedGuildOp> {
    let me = inner.me();
    let st = inner.st();
    let rt = st.guilds.get(guild_id)?;
    let state = rt.state.as_ref()?;
    rt.ops
        .values()
        .find(|op| {
            op.body_unverified().is_some_and(|b| match b.kind {
                GuildOpKind::GrantRole { member, role_id } => {
                    member == me && state.roles.get(&role_id).is_some_and(|r| r.permissions.allows(Permissions::MANAGE_MESSAGES))
                }
                _ => false,
            })
        })
        .cloned()
}

pub(super) async fn attempt_join(inner: &Arc<Inner>, guild_id: &str) {
    let Some((join_op, tickets)) = inner.st().guilds.get(guild_id).and_then(|g| g.pending_join.clone()) else { return };
    let me_bytes = *inner.me().as_bytes();
    let gid = guild_id.to_string();
    let nonce = tokio::task::spawn_blocking(move || solve_join_pow(&gid, &me_bytes, JOIN_POW_BITS)).await.unwrap_or(0);
    for t in tickets {
        let Ok(addr) = serde_json::from_str::<iroh::EndpointAddr>(&t) else { continue };
        let Ok(peer) = PublicId::from_bytes(*addr.id.as_bytes()) else { continue };
        if peer == inner.me() {
            continue;
        }
        if dial(inner, peer, Some(t.clone())).await.is_ok() {
            inner.transport.send(&peer, WireMessage::JoinRequest { guild_id: guild_id.into(), join_op: join_op.clone(), pow_nonce: nonce });
        }
    }
}

// ---------------------------------------------------------------------------- MLS

fn committer_of(inner: &Inner, guild_id: &str) -> Option<PublicId> {
    inner.guild_state(guild_id).and_then(|s| s.owner)
}

/// Committer side: bring every hidden channel's MLS membership in line with the guild's
/// role-based audience. Missing members are asked for KeyPackages; extra members are
/// removed with an epoch-advancing commit.
pub(super) fn reconcile_mls(inner: &Inner, guild_id: &str) {
    let me = inner.me();
    let Some(state) = inner.guild_state(guild_id) else { return };
    if state.owner != Some(me) {
        return;
    }
    let mut dirty = false;
    for ch in state.channels.values().filter(|c| c.is_hidden()) {
        if !lock_mls(inner).has_group(&ch.id) {
            if lock_mls(inner).create_group(&ch.id).is_err() {
                continue;
            }
            dirty = true;
        }
        let audience: BTreeSet<PublicId> = state.hidden_channel_audience(&ch.id).into_iter().filter(|p| *p != me).collect();
        let members: BTreeSet<PublicId> = lock_mls(inner).members(&ch.id).into_iter().filter(|p| *p != me).collect();
        for extra in members.difference(&audience) {
            let epoch_before = lock_mls(inner).epoch(&ch.id).unwrap_or(0);
            let commit = lock_mls(inner).remove_member(&ch.id, extra);
            match commit {
                Ok(commit) => {
                    dirty = true;
                    let _ = inner.db.kv_put(&format!("mlslog:{}:{:020}", ch.id, epoch_before), &commit);
                    let frame = WireMessage::MlsCommit { channel_id: ch.id.clone(), epoch: epoch_before, commit };
                    for p in audience.iter().chain(std::iter::once(extra)) {
                        inner.transport.send(p, frame.clone());
                    }
                }
                Err(e) => tracing::warn!(error = %e, "MLS removal failed"),
            }
        }
        let mut st = inner.st();
        let pending = st.mls_pending.entry(ch.id.clone()).or_default();
        for missing in audience.difference(&members) {
            if !pending.contains(missing) && inner.transport.send(missing, WireMessage::MlsKeyPackageRequest { channel_id: ch.id.clone() })
            {
                pending.insert(*missing);
            }
        }
    }
    if dirty {
        inner.persist_mls();
    }
}

/// Decrypt MLS envelopes in a scope that have no cached plaintext yet (oldest first).
fn process_pending_mls(inner: &Inner, scope: &str) -> bool {
    if !lock_mls(inner).has_group(scope) {
        return false;
    }
    let Ok(docs) = inner.db.list_docs(scope) else { return false };
    let mut envs = Vec::new();
    for d in docs {
        let Ok(b) = inner.db.load_bucket(scope, d.bucket) else { continue };
        for (id, json) in b.messages() {
            let Some(stored) = StoredMessage::from_json(&json) else { continue };
            let Ok(env) = verify_stored(&stored, Some(&id)) else { continue };
            if matches!(env.body, SealedBody::Mls(_)) && env.author != inner.me() {
                envs.push(env);
            }
        }
    }
    envs.sort_by_key(|e| (e.created_at, e.revision));
    let mut any = false;
    for env in envs {
        let key = format!("pt:{}:{}", env.id, env.revision);
        if inner.db.kv_get(&key).ok().flatten().is_some() || inner.db.kv_get(&format!("mlsfail:{key}")).ok().flatten().is_some() {
            continue;
        }
        any |= decrypt_mls_envelope(inner, scope, &env);
    }
    any
}

fn decrypt_mls_envelope(inner: &Inner, scope: &str, env: &core_guild::MessageEnvelope) -> bool {
    let SealedBody::Mls(ct) = &env.body else { return false };
    let Ok(raw) = data_encoding::BASE64.decode(ct.as_bytes()) else { return false };
    let key = format!("pt:{}:{}", env.id, env.revision);
    let result = lock_mls(inner).process(scope, &raw);
    match result {
        Ok(MlsEvent::Application(bytes)) => {
            if let Ok(body) = serde_json::from_slice::<core_guild::MessageBody>(&bytes) {
                let _ = inner.db.kv_put_json(&key, &body);
                inner.persist_mls();
                return true;
            }
        }
        Ok(_) => {}
        Err(e) => {
            tracing::debug!(error = %e, "MLS application message not decryptable");
            // Messages from epochs we were never part of stay locked; remember not to retry.
            if lock_mls(inner).has_group(scope) {
                let _ = inner.db.kv_put(&format!("mlsfail:{key}"), b"1");
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------- messages

/// Store a verified envelope and fan it out. Returns true if it was new or a newer edit.
pub(super) fn store_and_fanout(
    inner: &Inner,
    kind: &ScopeKind,
    env: &core_guild::MessageEnvelope,
    stored: &StoredMessage,
    from: Option<PublicId>,
) -> NodeResult<bool> {
    let bucket = bucket_for(env.created_at);
    let b = inner.db.load_bucket(&env.scope, bucket)?;
    if b.is_tombstoned(&env.id) {
        return Ok(false);
    }
    if let Some(existing) = b.get_message(&env.id).and_then(|j| StoredMessage::from_json(&j)) {
        match verify_stored(&existing, Some(&env.id)) {
            Ok(old) if !core_guild::message::is_valid_edit(&old, env) => return Ok(false),
            _ => {}
        }
    }
    b.put_message(&env.id, &stored.to_json())?;
    inner.db.save_bucket(&b)?;
    if let ScopeKind::Dm(dm) = kind {
        let mut st = inner.st();
        if let Some(d) = st.dms.get_mut(&dm.id) {
            d.last_activity = now_ms();
        }
    }
    inner.emit(NodeEvent::MessagesChanged { scope: env.scope.clone() });
    let outbox_id = format!("{}@{}", env.id, env.revision);
    let frame = WireMessage::MessagePush { scope: env.scope.clone(), bucket, stored: stored.to_json(), outbox_id: outbox_id.clone() };
    fanout_frame(inner, kind, frame, &outbox_id, from);
    Ok(true)
}

/// Send a frame to the connected audience. When we originated it (`exclude == None`),
/// also record it in the outbox until a peer acknowledges it.
pub(super) fn fanout_frame(inner: &Inner, kind: &ScopeKind, frame: WireMessage, outbox_id: &str, exclude: Option<PublicId>) {
    let audience = inner.audience(kind);
    let author_hint = match &frame {
        WireMessage::MessagePush { stored, .. } => StoredMessage::from_json(stored).map(|s| s.signed.signer),
        _ => None,
    };
    for p in &audience {
        // When relaying, never echo back to the sender or the author.
        if Some(*p) == exclude || (exclude.is_some() && Some(*p) == author_hint) {
            continue;
        }
        inner.transport.send(p, frame.clone());
    }
    if exclude.is_none() {
        let payload = postcard::to_stdvec(&frame).unwrap_or_default();
        match kind {
            ScopeKind::Guild { guild_id, .. } => {
                let target = format!("guild:{guild_id}");
                let _ = inner.db.outbox_push(&format!("{target}|{outbox_id}"), &target, &payload);
            }
            ScopeKind::Dm(_) => {
                for p in &audience {
                    let target = format!("dm:{}", p.to_hex());
                    let _ = inner.db.outbox_push(&format!("{target}|{outbox_id}"), &target, &payload);
                }
            }
        }
    }
}

pub(super) fn apply_tombstone(inner: &Inner, scope: &str, bucket: i64, tomb: &MessageDeleteTombstone) -> NodeResult<()> {
    let id = tomb.signed.body_unverified().map(|b| b.message_id).ok_or_else(|| NodeError::Other("bad tombstone".into()))?;
    let mut b = inner.db.load_bucket(scope, bucket)?;
    b.apply_tombstone(&id, &tomb.to_json())?;
    inner.db.purge_bucket(&mut b)?;
    for (k, _) in inner.db.kv_scan(&format!("pt:{id}:"))? {
        inner.db.kv_delete(&k)?;
    }
    inner.emit(NodeEvent::MessageDeleted { scope: scope.into(), id });
    inner.emit(NodeEvent::MessagesChanged { scope: scope.into() });
    Ok(())
}

pub(super) fn request_older(inner: &Inner, scope: &str) -> NodeResult<bool> {
    let local: BTreeSet<i64> = inner.db.list_docs(scope)?.into_iter().map(|d| d.bucket).collect();
    let oldest = local.iter().next().copied().unwrap_or(i64::MAX);
    let remote = inner.st().remote_buckets.get(scope).cloned().unwrap_or_default();
    let Some(target) = remote.keys().rev().find(|b| **b < oldest && !local.contains(b)).copied() else { return Ok(false) };
    let Some(kind) = inner.scope_kind(scope) else { return Ok(false) };
    for p in inner.audience(&kind) {
        if inner.transport.send(&p, WireMessage::BucketSyncRequest { scope: scope.into(), bucket: target, version: vec![] }) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Can `peer` read `scope`?
fn peer_can_view(inner: &Inner, kind: &ScopeKind, peer: &PublicId) -> bool {
    match kind {
        ScopeKind::Guild { guild_id, channel } => inner.guild_state(guild_id).is_some_and(|s| s.can_view_channel(peer, &channel.id)),
        ScopeKind::Dm(dm) => dm.peers.contains(peer),
    }
}

/// Resolve a scope, auto-creating 1-on-1 DM entries for incoming DMs.
fn scope_for_incoming(inner: &Inner, scope: &str, author: &PublicId) -> Option<ScopeKind> {
    if let Some(k) = inner.scope_kind(scope) {
        return Some(k);
    }
    if scope.starts_with("dm-") && dm_id(&inner.me(), author) == scope {
        if inner.st().friends.is_blocked(author) {
            return None;
        }
        let info = DmInfo { id: scope.into(), peers: vec![inner.me(), *author], name: None, group_key: None, last_activity: now_ms() };
        inner.st().dms.insert(scope.into(), info.clone());
        persist_social(inner);
        return Some(ScopeKind::Dm(info));
    }
    None
}

fn notify_for(inner: &Inner, kind: &ScopeKind, env: &core_guild::MessageEnvelope) {
    if env.author == inner.me() || inner.config.headless || env.edited_at.is_some() {
        return;
    }
    let Some(body) = inner.decrypt(kind, env) else { return };
    let name = inner.display_name(&env.author);
    let preview: String = body.text.chars().take(140).collect();
    let (notify, title) = match kind {
        ScopeKind::Dm(_) => (Some(NotifyKind::DirectMessage), name.clone()),
        ScopeKind::Guild { guild_id, channel } if body.mentions_user(&inner.me()) => {
            let gname = inner.guild_state(guild_id).map(|s| s.name).unwrap_or_default();
            (Some(NotifyKind::Mention), format!("{name} (#{} · {gname})", channel.name))
        }
        _ => (None, String::new()),
    };
    if let Some(kind_) = notify {
        inner.emit(NodeEvent::Notify(Notification { kind: kind_, from: env.author, title, body: preview, scope: Some(env.scope.clone()) }));
    }
}

// ---------------------------------------------------------------------------- friends

pub(super) async fn deliver_friend(inner: &Arc<Inner>, target: &SignedProfile, msg: core_guild::SignedFriendMessage) {
    let peer = target.profile.pubkey;
    if !inner.transport.is_connected(&peer) {
        let _ = tokio::time::timeout(Duration::from_secs(8), dial(inner, peer, None)).await;
    }
    if inner.transport.send(&peer, WireMessage::Friend(msg.clone())) {
        return;
    }
    let target_key = format!("friend:{}", peer.to_hex());
    let payload = postcard::to_stdvec(&WireMessage::Friend(msg.clone())).unwrap_or_default();
    let _ = inner.db.outbox_push(&format!("{target_key}|{}", msg.content_id()), &target_key, &payload);
}

// ---------------------------------------------------------------------------- dead-drops

pub(super) async fn flush_dead_drops(inner: &Arc<Inner>) -> NodeResult<usize> {
    let items = inner.db.outbox_all()?;
    let mut by_target: std::collections::BTreeMap<String, Vec<WireMessage>> = Default::default();
    let mut ids: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for item in items {
        if let Ok(frame) = postcard::from_bytes::<WireMessage>(&item.payload) {
            by_target.entry(item.target.clone()).or_default().push(frame);
            ids.entry(item.target.clone()).or_default().push(item.id.clone());
        }
    }
    let mut published = 0;
    for (target, frames) in by_target {
        let (drop_target, salt) = if let Some(hex) = target.strip_prefix("dm:") {
            let Ok(pk) = hex.parse::<PublicId>() else { continue };
            let Some(t) = dm_target_for(inner, &pk) else { continue };
            (t, SaltKind::Sender)
        } else if let Some(hex) = target.strip_prefix("friend:") {
            let Ok(pk) = hex.parse::<PublicId>() else { continue };
            let Some(t) = dm_target_for(inner, &pk) else { continue };
            (t, SaltKind::Stranger)
        } else if let Some(gid) = target.strip_prefix("guild:") {
            let Some(secret) = inner.guild_secret(gid) else { continue };
            (DropTarget::Guild { guild_id: gid.into(), secret }, SaltKind::Sender)
        } else {
            continue;
        };
        match deaddrop::publish(inner.dht.as_ref(), inner.blobs.as_ref(), &inner.identity, &drop_target, &frames, salt, now_ms()).await {
            Ok((_, record)) => {
                published += 1;
                store_custody(inner, &record);
                spread_custody(inner, vec![record], CUSTODY_HOPS, None);
                for id in ids.get(&target).into_iter().flatten() {
                    let _ = inner.db.outbox_mark_attempt(id);
                }
            }
            Err(e) => tracing::warn!(error = %e, target = %target, "dead-drop publish failed"),
        }
    }
    Ok(published)
}

pub(super) async fn poll_dead_drops(inner: &Arc<Inner>) -> NodeResult<usize> {
    let me = inner.me();
    let (contacts, guild_targets) = {
        let st = inner.st();
        let mut c: BTreeSet<PublicId> = st.profiles.keys().copied().collect();
        c.extend(st.friends.entries.keys().copied());
        for dm in st.dms.values() {
            c.extend(dm.peers.iter().copied());
        }
        let mut g = Vec::new();
        for (gid, rt) in &st.guilds {
            if let Some(s) = &rt.state {
                c.extend(s.members.keys().copied());
                g.push((gid.clone(), rt.secret, s.members.keys().copied().filter(|m| *m != me).collect::<Vec<_>>()));
            }
        }
        c.remove(&me);
        (c.into_iter().collect::<Vec<_>>(), g)
    };
    let now = now_ms();
    let mut bundles = deaddrop::collect(
        inner.dht.as_ref(),
        inner.blobs.as_ref(),
        &inner.identity,
        &DropTarget::User { pubkey: me, x25519: inner.identity.x25519_public() },
        &contacts,
        now,
    )
    .await;
    for (gid, secret, members) in guild_targets {
        let t = DropTarget::Guild { guild_id: gid, secret };
        bundles.extend(deaddrop::collect(inner.dht.as_ref(), inner.blobs.as_ref(), &inner.identity, &t, &members, now).await);
    }
    bundles.extend(custody_bundles_for_me(inner).await);
    ingest_bundles(inner, bundles).await
}

/// How far custody records spread from the sender (sender → peers → their peers → …).
const CUSTODY_HOPS: u8 = 3;
/// Maximum custody records a node keeps (each is well under 1 KiB).
const CUSTODY_CAP: usize = 4000;

/// Persist a custody record. Returns `true` if it was new.
pub(super) fn store_custody(inner: &Inner, rec: &deaddrop::CustodyRecord) -> bool {
    let key = format!("custody:{}", rec.id());
    if inner.db.kv_get(&key).ok().flatten().is_some() {
        return false;
    }
    inner.db.kv_put_json(&key, rec).is_ok()
}

/// All live custody records; expired ones are deleted and the store is capped.
pub(super) fn custody_records(inner: &Inner) -> Vec<deaddrop::CustodyRecord> {
    let now = now_ms();
    let mut live = Vec::new();
    for (key, value) in inner.db.kv_scan("custody:").unwrap_or_default() {
        match serde_json::from_slice::<deaddrop::CustodyRecord>(&value) {
            Ok(r) if r.expires_at > now => live.push((key, r)),
            _ => {
                let _ = inner.db.kv_delete(&key);
            }
        }
    }
    if live.len() > CUSTODY_CAP {
        live.sort_by_key(|(_, r)| std::cmp::Reverse(r.expires_at));
        for (key, _) in live.drain(CUSTODY_CAP..) {
            let _ = inner.db.kv_delete(&key);
        }
    }
    live.into_iter().map(|(_, r)| r).collect()
}

/// Send custody records to connected peers (except `except`).
pub(super) fn spread_custody(inner: &Inner, records: Vec<deaddrop::CustodyRecord>, hops: u8, except: Option<PublicId>) {
    if records.is_empty() {
        return;
    }
    for p in inner.transport.connected_peers() {
        if Some(p) != except {
            inner.transport.send(&p, WireMessage::Custody { records: records.clone(), hops });
        }
    }
}

/// Re-sign and republish every live custody record into the DHT.
pub(super) async fn republish_custody(inner: &Arc<Inner>) -> usize {
    let mut n = 0;
    for rec in custody_records(inner) {
        if rec.republish(inner.dht.as_ref()).await.is_ok() {
            n += 1;
        }
    }
    n
}

/// Bundles addressed to us (or our guilds) found directly in our custody store — no DHT needed.
async fn custody_bundles_for_me(inner: &Arc<Inner>) -> Vec<deaddrop::ReceivedBundle> {
    let me = inner.me();
    let guilds: Vec<(String, [u8; 32])> =
        inner.st().guilds.iter().filter(|(_, g)| g.state.is_some()).map(|(id, g)| (id.clone(), g.secret)).collect();
    let mut out = Vec::new();
    for rec in custody_records(inner) {
        let target = if rec.material == me.as_bytes() {
            DropTarget::User { pubkey: me, x25519: inner.identity.x25519_public() }
        } else if let Some((gid, secret)) = guilds.iter().find(|(gid, _)| gid.as_bytes() == rec.material.as_slice()) {
            DropTarget::Guild { guild_id: gid.clone(), secret: *secret }
        } else {
            continue;
        };
        let Some(pointer) = rec.pointer() else { continue };
        let seen_key = format!("ddseen:{}", blake3::hash(pointer.url.as_bytes()).to_hex());
        if inner.db.kv_get(&seen_key).ok().flatten().is_some() {
            continue;
        }
        match deaddrop::fetch_pointer(inner.blobs.as_ref(), &inner.identity, &target, &pointer).await {
            Ok(b) => out.push(b),
            Err(e) => tracing::debug!(error = %e, "custody pointer not usable"),
        }
    }
    out
}

/// Apply every not-yet-seen bundle's frames as if they arrived from the sender.
async fn ingest_bundles(inner: &Arc<Inner>, bundles: Vec<deaddrop::ReceivedBundle>) -> NodeResult<usize> {
    let me = inner.me();
    let mut delivered = 0;
    for b in bundles {
        if b.sender == me {
            continue;
        }
        let seen_key = format!("ddseen:{}", blake3::hash(b.url.as_bytes()).to_hex());
        if inner.db.kv_get(&seen_key)?.is_some() {
            continue;
        }
        inner.db.kv_put(&seen_key, b"1")?;
        for frame in b.frames {
            // Boxed: frames from a bundle re-enter the dispatcher, which can itself ingest bundles.
            Box::pin(handle_wire(inner, b.sender, frame)).await;
        }
        delivered += 1;
    }
    if delivered > 0 {
        inner.emit(NodeEvent::DeadDropDelivered { bundles: delivered });
    }
    Ok(delivered)
}

// ---------------------------------------------------------------------------- dispatch

async fn handle_net(inner: &Arc<Inner>, ev: NetEvent) {
    match ev {
        NetEvent::Connected { peer, profile } => on_connected(inner, peer, profile),
        NetEvent::Disconnected { peer } => {
            {
                let mut st = inner.st();
                st.presence.forget(&peer);
                for set in st.voice.values_mut() {
                    set.remove(&peer);
                }
            }
            inner.emit(NodeEvent::PresenceChanged(peer));
            inner.emit(NodeEvent::PeerDisconnected(peer));
        }
        NetEvent::Message { peer, msg } => handle_wire(inner, peer, msg).await,
        NetEvent::Datagram { peer, data } => inner.emit(NodeEvent::MediaDatagram { peer, data }),
        NetEvent::UpgradeRequired { peer, their_major } => inner.emit(NodeEvent::UpgradeRequired { peer, their_major }),
    }
}

fn store_profile(inner: &Inner, p: &SignedProfile) -> bool {
    if p.verify().is_err() || p.profile.pubkey == inner.me() {
        return false;
    }
    let updated = {
        let mut st = inner.st();
        let newer = st.profiles.get(&p.profile.pubkey).is_none_or(|old| old.is_superseded_by(p));
        if newer {
            st.profiles.insert(p.profile.pubkey, p.clone());
            st.friends.update_profile(p);
        }
        newer
    };
    if updated {
        persist_social(inner);
        inner.emit(NodeEvent::ProfileUpdated(p.profile.pubkey));
    }
    updated
}

fn on_connected(inner: &Arc<Inner>, peer: PublicId, profile: Option<SignedProfile>) {
    if let Some(p) = &profile
        && p.profile.pubkey == peer
    {
        store_profile(inner, p);
    }
    inner.emit(NodeEvent::PeerConnected(peer));
    let t = &inner.transport;
    t.send(&peer, WireMessage::AddressHint(t.ticket()));
    // Hand our dead-drop custody records to the new peer so drops outlive our presence.
    let mut custody = custody_records(inner);
    custody.sort_by_key(|r| std::cmp::Reverse(r.expires_at));
    custody.truncate(400);
    if !custody.is_empty() {
        t.send(&peer, WireMessage::Custody { records: custody, hops: 1 });
    }
    let backups = super::backups::backup_custody_for(inner, &peer);
    if !backups.is_empty() {
        t.send(&peer, WireMessage::BackupCustody { records: backups });
    }
    send_heartbeat(inner);
    let me = inner.me();
    // Guild sync.
    let guilds: Vec<(String, GuildState, Vec<SignedGuildOp>)> = inner
        .st()
        .guilds
        .iter()
        .filter_map(|(gid, rt)| rt.state.clone().map(|s| (gid.clone(), s, rt.ops.values().cloned().collect())))
        .filter(|(_, s, _)| s.is_member(&peer) && s.is_member(&me))
        .collect();
    for (gid, state, ops) in guilds {
        t.send(&peer, WireMessage::GuildOps { guild_id: gid.clone(), ops });
        let profiles: Vec<SignedProfile> = {
            let st = inner.st();
            state.members.keys().filter_map(|m| st.profiles.get(m).cloned()).collect()
        };
        for p in profiles {
            t.send(&peer, WireMessage::Profile(p));
        }
        for ch in state.channels.values() {
            if state.can_view_channel(&peer, &ch.id) && state.can_view_channel(&me, &ch.id) {
                send_bucket_list(inner, &peer, &ch.id);
                if ch.is_hidden() && state.owner != Some(me) {
                    let epoch = lock_mls(inner).epoch(&ch.id);
                    if state.owner == Some(peer) {
                        t.send(&peer, WireMessage::MlsSyncRequest { channel_id: ch.id.clone(), epoch });
                    }
                }
            }
        }
        if state.owner == Some(me) {
            inner.st().mls_pending.values_mut().for_each(|s| {
                s.remove(&peer);
            });
            reconcile_mls(inner, &gid);
        }
    }
    // DM sync.
    let dms: Vec<String> = inner.st().dms.values().filter(|d| d.peers.contains(&peer)).map(|d| d.id.clone()).collect();
    for d in dms {
        send_bucket_list(inner, &peer, &d);
    }
    // Pending joins whose bootstrap peer just connected.
    let joins: Vec<(String, SignedGuildOp)> =
        inner.st().guilds.iter().filter_map(|(gid, g)| g.pending_join.as_ref().map(|(op, _)| (gid.clone(), op.clone()))).collect();
    for (gid, op) in joins {
        let inner = inner.clone();
        tokio::spawn(async move {
            let me_bytes = *inner.me().as_bytes();
            let g = gid.clone();
            let nonce = tokio::task::spawn_blocking(move || solve_join_pow(&g, &me_bytes, JOIN_POW_BITS)).await.unwrap_or(0);
            inner.transport.send(&peer, WireMessage::JoinRequest { guild_id: gid, join_op: op, pow_nonce: nonce });
        });
    }
    // Flush outbox items addressed to this peer (or to guilds they custody).
    if let Ok(items) = inner.db.outbox_all() {
        let state_of = |gid: &str| inner.guild_state(gid);
        for item in items {
            let deliver = if let Some(hex) = item.target.strip_prefix("dm:").or_else(|| item.target.strip_prefix("friend:")) {
                hex == peer.to_hex()
            } else if let Some(gid) = item.target.strip_prefix("guild:") {
                state_of(gid).is_some_and(|s| s.is_member(&peer))
            } else {
                false
            };
            if deliver
                && let Ok(frame) = postcard::from_bytes::<WireMessage>(&item.payload)
                && t.send(&peer, frame)
                && item.target.starts_with("friend:")
            {
                let _ = inner.db.outbox_ack(&item.id);
            }
        }
    }
}

fn send_bucket_list(inner: &Inner, peer: &PublicId, scope: &str) {
    let buckets: Vec<(i64, i64)> = inner.db.list_docs(scope).unwrap_or_default().into_iter().map(|d| (d.bucket, d.message_count)).collect();
    inner.transport.send(peer, WireMessage::BucketList { scope: scope.into(), buckets });
}

pub(super) async fn handle_wire(inner: &Arc<Inner>, peer: PublicId, msg: WireMessage) {
    if let Err(e) = handle_wire_inner(inner, peer, msg).await {
        tracing::debug!(?peer, error = %e, "ignored frame");
    }
}

async fn handle_wire_inner(inner: &Arc<Inner>, peer: PublicId, msg: WireMessage) -> NodeResult<()> {
    let me = inner.me();
    let t = &inner.transport;
    match msg {
        WireMessage::Hello { .. } | WireMessage::UpgradeRequired { .. } | WireMessage::Goodbye | WireMessage::Pong(_) => {}
        WireMessage::BackupCustody { records } => {
            // Only keep pointers from friends and guild co-members (bounded either way).
            let trusted = {
                let st = inner.st();
                st.friends.entries.get(&peer).is_some_and(|e| e.relationship == Relationship::Friend)
                    || st.guilds.values().any(|g| g.state.as_ref().is_some_and(|s| s.is_member(&peer) && s.is_member(&me)))
            };
            if trusted {
                for r in records.iter().take(200) {
                    super::backups::store_backup_custody(inner, r);
                }
            }
        }
        WireMessage::Custody { records, hops } => {
            let now = now_ms();
            let fresh: Vec<deaddrop::CustodyRecord> =
                records.into_iter().take(500).filter(|r| r.is_valid(now)).filter(|r| store_custody(inner, r)).collect();
            if fresh.is_empty() {
                return Ok(());
            }
            let me_bytes = me.as_bytes().to_vec();
            let mine =
                fresh.iter().any(|r| r.material == me_bytes || inner.st().guilds.keys().any(|g| g.as_bytes() == r.material.as_slice()));
            if hops > 0 {
                spread_custody(inner, fresh, hops - 1, Some(peer));
            }
            if mine {
                let bundles = custody_bundles_for_me(inner).await;
                ingest_bundles(inner, bundles).await?;
            }
        }
        WireMessage::Ping(n) => {
            t.send(&peer, WireMessage::Pong(n));
        }
        WireMessage::Profile(p) => {
            store_profile(inner, &p);
        }
        WireMessage::ProfileRequest => {
            let p = inner.st().profile.clone();
            t.send(&peer, WireMessage::Profile(p));
        }
        WireMessage::AddressHint(ticket) => {
            if let Ok(addr) = serde_json::from_str::<iroh::EndpointAddr>(&ticket)
                && addr.id.as_bytes() == peer.as_bytes()
            {
                inner.st().tickets.insert(peer, ticket);
                persist_social(inner);
            }
        }
        WireMessage::Presence(hb) => {
            let ok = inner.st().presence.ingest(&hb, now_ms());
            if ok {
                if let Some(body) = hb.body_unverified() {
                    let mut st = inner.st();
                    for set in st.voice.values_mut() {
                        set.remove(&hb.signer);
                    }
                    if let Some(vc) = body.voice_channel.filter(|_| body.status != PresenceStatus::Offline) {
                        st.voice.entry(vc).or_default().insert(hb.signer);
                    }
                }
                inner.emit(NodeEvent::PresenceChanged(hb.signer));
            }
        }
        WireMessage::Friend(fm) => {
            let rel = inner.st().friends.receive(&me, &fm).map_err(|e| NodeError::Other(e.to_string()))?;
            if let Some(body) = fm.body_unverified() {
                store_profile(inner, &body.profile);
                inner.st().profiles.insert(body.profile.profile.pubkey, body.profile.clone());
            }
            persist_social(inner);
            inner.emit(NodeEvent::FriendsChanged);
            if rel == Some(Relationship::IncomingRequest) && !inner.config.headless {
                let name = inner.display_name(&fm.signer);
                inner.emit(NodeEvent::Notify(Notification {
                    kind: NotifyKind::FriendRequest,
                    from: fm.signer,
                    title: inner.st().profiles.get(&fm.signer).map(|p| format!("{name} ({})", p.profile.username)).unwrap_or(name),
                    body: String::new(),
                    scope: None,
                }));
            }
        }
        WireMessage::GuildOps { guild_id, ops } => {
            let known = inner.st().guilds.contains_key(&guild_id);
            if known {
                ingest_ops(inner, &guild_id, ops, Some(peer))?;
                reconcile_mls(inner, &guild_id);
                // Fresh membership: pull channel history from this peer.
                if let Some(state) = inner.guild_state(&guild_id)
                    && state.is_member(&me)
                    && state.is_member(&peer)
                {
                    for ch in state.channels.values() {
                        if state.can_view_channel(&me, &ch.id) && inner.db.list_docs(&ch.id).map(|d| d.is_empty()).unwrap_or(true) {
                            send_bucket_list(inner, &peer, &ch.id);
                        }
                    }
                }
            }
        }
        WireMessage::GuildOpsRequest { guild_id, known } => {
            let ops: Vec<SignedGuildOp> = {
                let st = inner.st();
                let Some(rt) = st.guilds.get(&guild_id) else { return Ok(()) };
                if !rt.state.as_ref().is_some_and(|s| s.is_member(&peer)) {
                    return Ok(());
                }
                let known: BTreeSet<String> = known.into_iter().collect();
                rt.ops.iter().filter(|(id, _)| !known.contains(*id)).map(|(_, op)| op.clone()).collect()
            };
            t.send(&peer, WireMessage::GuildOps { guild_id, ops });
        }
        WireMessage::JoinRequest { guild_id, join_op, pow_nonce } => {
            if !verify_join_pow(&guild_id, peer.as_bytes(), pow_nonce, JOIN_POW_BITS) || join_op.signer != peer {
                return Err(NodeError::Other("invalid join request".into()));
            }
            let accepted = {
                let st = inner.st();
                let Some(rt) = st.guilds.get(&guild_id) else { return Ok(()) };
                if !rt.state.as_ref().is_some_and(|s| s.is_member(&me)) {
                    return Ok(());
                }
                let mut ops: Vec<SignedGuildOp> = rt.ops.values().cloned().collect();
                ops.push(join_op.clone());
                GuildState::from_ops(&guild_id, &ops).is_ok_and(|s| s.is_member(&peer))
            };
            if accepted {
                ingest_ops(inner, &guild_id, vec![join_op.clone()], None)?;
                broadcast_guild(inner, &guild_id, WireMessage::GuildOps { guild_id: guild_id.clone(), ops: vec![join_op] });
                t.send(&peer, WireMessage::JoinAccepted { guild_id: guild_id.clone() });
                on_connected(inner, peer, None);
            }
        }
        WireMessage::JoinAccepted { .. } => {}
        WireMessage::BucketList { scope, buckets } => {
            let Some(kind) = inner.scope_kind(&scope) else { return Ok(()) };
            if !peer_can_view(inner, &kind, &peer) {
                return Ok(());
            }
            inner.st().remote_buckets.insert(scope.clone(), buckets.iter().copied().collect());
            let local: std::collections::BTreeMap<i64, i64> =
                inner.db.list_docs(&scope)?.into_iter().map(|d| (d.bucket, d.message_count)).collect();
            let mut sorted = buckets.clone();
            sorted.sort_by_key(|(b, _)| std::cmp::Reverse(*b));
            let mut wanted = Vec::new();
            if local.is_empty() {
                let mut total = 0i64;
                for (b, count) in sorted {
                    wanted.push(b);
                    total += count;
                    if total >= SYNC_WINDOW_MESSAGES as i64 {
                        break;
                    }
                }
            } else {
                let oldest = *local.keys().next().expect("non-empty");
                wanted.extend(sorted.into_iter().map(|(b, _)| b).filter(|b| *b >= oldest));
            }
            for b in wanted {
                let version = if local.contains_key(&b) { inner.db.load_bucket(&scope, b)?.version() } else { vec![] };
                t.send(&peer, WireMessage::BucketSyncRequest { scope: scope.clone(), bucket: b, version });
            }
            // Also offer our buckets back so the peer can pull what it lacks.
            if !local.is_empty() && local.keys().any(|b| !buckets.iter().any(|(rb, _)| rb == b)) {
                send_bucket_list(inner, &peer, &scope);
            }
        }
        WireMessage::BucketSyncRequest { scope, bucket, version } => {
            let Some(kind) = inner.scope_kind(&scope) else { return Ok(()) };
            if !peer_can_view(inner, &kind, &peer) {
                return Ok(());
            }
            if inner.db.load_doc(&local_db::doc_id(&scope, bucket))?.is_none() {
                return Ok(());
            }
            let b = inner.db.load_bucket(&scope, bucket)?;
            let payload = b.sync_payload_for(&version)?;
            t.send(&peer, WireMessage::BucketSync { scope, bucket, payload });
        }
        WireMessage::BucketSync { scope, bucket, payload } => {
            let Some(kind) = inner.scope_kind(&scope) else { return Ok(()) };
            if !peer_can_view(inner, &kind, &peer) {
                return Ok(());
            }
            let mut b = inner.db.load_bucket(&scope, bucket)?;
            let tombs_before = b.tombstones().len();
            match b.apply(&payload)? {
                ApplyOutcome::NeedSnapshot => {
                    t.send(&peer, WireMessage::BucketSyncRequest { scope, bucket, version: vec![] });
                    return Ok(());
                }
                ApplyOutcome::Applied | ApplyOutcome::Merged => {}
            }
            let tombs = b.tombstones();
            if tombs.len() != tombs_before {
                inner.db.purge_bucket(&mut b)?;
                for id in tombs.keys() {
                    for (k, _) in inner.db.kv_scan(&format!("pt:{id}:"))? {
                        inner.db.kv_delete(&k)?;
                    }
                }
            } else {
                inner.db.save_bucket(&b)?;
            }
            if let ScopeKind::Guild { channel, .. } = &kind
                && channel.is_hidden()
            {
                process_pending_mls(inner, &scope);
            }
            inner.emit(NodeEvent::MessagesChanged { scope });
        }
        WireMessage::MessagePush { scope, bucket, stored, outbox_id } => {
            let stored = StoredMessage::from_json(&stored).ok_or_else(|| NodeError::Other("bad message".into()))?;
            let env = verify_stored(&stored, None)?;
            if env.scope != scope || bucket != bucket_for(env.created_at) {
                return Err(NodeError::Other("scope/bucket mismatch".into()));
            }
            let kind = scope_for_incoming(inner, &scope, &env.author).ok_or_else(|| NodeError::Other("unknown scope".into()))?;
            // Authorization: author may post here; relaying peer may read here.
            let allowed = match &kind {
                ScopeKind::Guild { guild_id, channel } => inner.guild_state(guild_id).is_some_and(|s| {
                    s.can_view_channel(&env.author, &channel.id)
                        && s.has_permission(&env.author, Permissions::SEND_MESSAGES)
                        && (s.can_view_channel(&peer, &channel.id) || peer == env.author)
                }),
                ScopeKind::Dm(dm) => dm.peers.contains(&env.author) && dm.peers.contains(&peer),
            };
            if !allowed {
                return Err(NodeError::Other("unauthorized message".into()));
            }
            if matches!(env.body, SealedBody::Mls(_)) && env.author != me {
                decrypt_mls_envelope(inner, &scope, &env);
            }
            let is_new = store_and_fanout(inner, &kind, &env, &stored, Some(peer))?;
            t.send(&peer, WireMessage::Ack { outbox_ids: vec![outbox_id] });
            if is_new {
                notify_for(inner, &kind, &env);
            }
        }
        WireMessage::Tombstone { scope, bucket, tombstone, outbox_id } => {
            let tomb = MessageDeleteTombstone::from_json(&tombstone).ok_or_else(|| NodeError::Other("bad tombstone".into()))?;
            let kind = inner.scope_kind(&scope).ok_or_else(|| NodeError::Other("unknown scope".into()))?;
            let body = tomb.signed.body_unverified().ok_or_else(|| NodeError::Other("bad tombstone".into()))?;
            if body.scope != scope {
                return Err(NodeError::Other("tombstone scope mismatch".into()));
            }
            let b = inner.db.load_bucket(&scope, bucket)?;
            if b.is_tombstoned(&body.message_id) {
                t.send(&peer, WireMessage::Ack { outbox_ids: vec![outbox_id] });
                return Ok(());
            }
            let author = b.get_message(&body.message_id).and_then(|j| StoredMessage::from_json(&j)).map(|s| s.signed.signer);
            let ok = match &kind {
                ScopeKind::Guild { guild_id, .. } => {
                    let gs = inner.guild_state(guild_id);
                    tomb.verify(author.as_ref(), gs.as_ref()).is_ok()
                }
                ScopeKind::Dm(dm) => match author {
                    Some(a) => tomb.verify(Some(&a), None).is_ok(),
                    None => dm.peers.contains(&tomb.deleter()) && tomb.signed.verify(core_guild::message::TOMBSTONE_DOMAIN).is_ok(),
                },
            };
            if !ok {
                return Err(NodeError::Other("unauthorized deletion".into()));
            }
            drop(b);
            apply_tombstone(inner, &scope, bucket, &tomb)?;
            let frame = WireMessage::Tombstone { scope, bucket, tombstone, outbox_id: outbox_id.clone() };
            for p in inner.audience(&kind) {
                if p != peer {
                    t.send(&p, frame.clone());
                }
            }
            t.send(&peer, WireMessage::Ack { outbox_ids: vec![outbox_id] });
        }
        WireMessage::Reaction { scope, bucket, message_id, emoji, on } => {
            let Some(kind) = inner.scope_kind(&scope) else { return Ok(()) };
            if !peer_can_view(inner, &kind, &peer) || emoji.chars().count() > 16 {
                return Ok(());
            }
            let b = inner.db.load_bucket(&scope, bucket)?;
            if b.get_message(&message_id).is_some() {
                b.set_reaction(&message_id, &emoji, &peer.to_hex(), on)?;
                inner.db.save_bucket(&b)?;
                inner.emit(NodeEvent::MessagesChanged { scope });
            }
        }
        WireMessage::Ack { outbox_ids } => {
            let items = inner.db.outbox_all()?;
            for item in items {
                let Some((_, oid)) = item.id.rsplit_once('|') else { continue };
                if !outbox_ids.iter().any(|a| a == oid) {
                    continue;
                }
                let matches = if let Some(hex) = item.target.strip_prefix("dm:") {
                    hex == peer.to_hex()
                } else if let Some(gid) = item.target.strip_prefix("guild:") {
                    inner.guild_state(gid).is_some_and(|s| s.is_member(&peer))
                } else {
                    false
                };
                if matches {
                    inner.db.outbox_ack(&item.id)?;
                }
            }
        }
        WireMessage::MlsKeyPackageRequest { channel_id } => {
            let Some(gid) = inner.scope_kind(&channel_id).and_then(|k| match k {
                ScopeKind::Guild { guild_id, .. } => Some(guild_id),
                _ => None,
            }) else {
                return Ok(());
            };
            if committer_of(inner, &gid) != Some(peer) {
                return Ok(());
            }
            let kp = lock_mls(inner).key_package()?;
            inner.persist_mls();
            t.send(&peer, WireMessage::MlsKeyPackage { channel_id, key_package: kp });
        }
        WireMessage::MlsKeyPackage { channel_id, key_package } => {
            let Some(ScopeKind::Guild { guild_id, .. }) = inner.scope_kind(&channel_id) else { return Ok(()) };
            let Some(state) = inner.guild_state(&guild_id) else { return Ok(()) };
            if state.owner != Some(me) || !state.can_view_channel(&peer, &channel_id) {
                return Ok(());
            }
            if lock_mls(inner).members(&channel_id).contains(&peer) {
                return Ok(());
            }
            let epoch_before = lock_mls(inner).epoch(&channel_id).unwrap_or(0);
            let (commit, welcome) = lock_mls(inner).add_member(&channel_id, &key_package)?;
            inner.persist_mls();
            inner.db.kv_put(&format!("mlslog:{channel_id}:{epoch_before:020}"), &commit)?;
            if let Some(s) = inner.st().mls_pending.get_mut(&channel_id) {
                s.remove(&peer);
            }
            let others: Vec<PublicId> = lock_mls(inner).members(&channel_id).into_iter().filter(|p| *p != me && *p != peer).collect();
            for p in others {
                t.send(&p, WireMessage::MlsCommit { channel_id: channel_id.clone(), epoch: epoch_before, commit: commit.clone() });
            }
            t.send(&peer, WireMessage::MlsWelcome { channel_id, welcome });
        }
        WireMessage::MlsWelcome { channel_id, welcome } => {
            let Some(ScopeKind::Guild { guild_id, .. }) = inner.scope_kind(&channel_id) else { return Ok(()) };
            if committer_of(inner, &guild_id) != Some(peer) {
                return Ok(());
            }
            let joined = lock_mls(inner).join_from_welcome(&welcome)?;
            inner.persist_mls();
            if joined == channel_id {
                // Messages from epochs before our join stay locked by design (forward secrecy).
                process_pending_mls(inner, &channel_id);
                inner.emit(NodeEvent::MessagesChanged { scope: channel_id });
            }
        }
        WireMessage::MlsCommit { channel_id, epoch, commit } => {
            let Some(ScopeKind::Guild { guild_id, .. }) = inner.scope_kind(&channel_id) else { return Ok(()) };
            if committer_of(inner, &guild_id) != Some(peer) {
                return Ok(());
            }
            let ours = lock_mls(inner).epoch(&channel_id);
            match ours {
                Some(e) if e == epoch => {
                    let ev = lock_mls(inner).process(&channel_id, &commit)?;
                    inner.persist_mls();
                    if ev == MlsEvent::Removed {
                        tracing::info!(channel = %channel_id, "removed from hidden channel; keys rotated away");
                    }
                    inner.emit(NodeEvent::MessagesChanged { scope: channel_id });
                }
                Some(e) if e < epoch => {
                    t.send(&peer, WireMessage::MlsSyncRequest { channel_id, epoch: Some(e) });
                }
                _ => {}
            }
        }
        WireMessage::MlsSyncRequest { channel_id, epoch } => {
            let Some(ScopeKind::Guild { guild_id, .. }) = inner.scope_kind(&channel_id) else { return Ok(()) };
            let Some(state) = inner.guild_state(&guild_id) else { return Ok(()) };
            if state.owner != Some(me) {
                return Ok(());
            }
            match epoch {
                Some(e) => {
                    let mut logs = inner.db.kv_scan(&format!("mlslog:{channel_id}:"))?;
                    logs.sort_by(|a, b| a.0.cmp(&b.0));
                    for (k, commit) in logs {
                        let ep: u64 = k.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(0);
                        if ep >= e {
                            t.send(&peer, WireMessage::MlsCommit { channel_id: channel_id.clone(), epoch: ep, commit });
                        }
                    }
                }
                None => reconcile_mls(inner, &guild_id),
            }
        }
        WireMessage::Voice { channel_id, joined, video, screen } => {
            let Some(kind) = inner.scope_kind(&channel_id) else { return Ok(()) };
            if !peer_can_view(inner, &kind, &peer) {
                return Ok(());
            }
            {
                let mut st = inner.st();
                for set in st.voice.values_mut() {
                    set.remove(&peer);
                }
                if joined {
                    st.voice.entry(channel_id.clone()).or_default().insert(peer);
                    st.voice_media.insert(peer, (video, screen));
                } else {
                    st.voice_media.remove(&peer);
                }
            }
            inner.emit(NodeEvent::VoiceChanged { channel: channel_id });
        }
        WireMessage::CallRing { dm_id, video } => {
            if let Some(ScopeKind::Dm(dm)) = inner.scope_kind(&dm_id)
                && dm.peers.contains(&peer)
            {
                inner.emit(NodeEvent::IncomingCall { dm_id: dm_id.clone(), from: peer, video });
                if !inner.config.headless {
                    inner.emit(NodeEvent::Notify(Notification {
                        kind: NotifyKind::IncomingCall,
                        from: peer,
                        title: inner.display_name(&peer),
                        body: String::new(),
                        scope: Some(dm_id),
                    }));
                }
            }
        }
    }
    Ok(())
}
