//! Engine side of [`crate::backup`]: periodic encrypted uploads, custody republishing and
//! restore on a fresh device.

use std::collections::BTreeMap;
use std::sync::Arc;

use core_guild::{GuildState, Permissions, Relationship, SignedGuildOp};
use core_identity::{PublicId, now_ms};

use super::handlers::{ingest_ops, persist_social};
use super::{DmInfo, GuildRuntime, Inner, NodeEvent};
use crate::backup::{self, AccountBackup, BackupCustody, BackupKeys};
use crate::wire::WireMessage;

/// Maximum backup custody records kept for other people (each < 1.2 KiB).
const BACKUP_CUSTODY_CAP: usize = 2000;
/// Non-moderators only upload a guild backup when the newest one is older than this.
const MEMBER_UPLOAD_AFTER_MS: i64 = 6 * 60 * 60 * 1000;

fn custody_key(c: &BackupCustody) -> String {
    format!("bcustody:{}", hex::encode(c.slot()))
}

/// Keep the newest custody record per slot. Returns `true` if it replaced an older one.
pub(super) fn store_backup_custody(inner: &Inner, c: &BackupCustody) -> bool {
    if !c.is_valid() {
        return false;
    }
    let key = custody_key(c);
    if let Ok(Some(old)) = inner.db.kv_get_json::<BackupCustody>(&key)
        && old.seq >= c.seq
    {
        return false;
    }
    inner.db.kv_put_json(&key, c).is_ok()
}

pub(super) fn backup_custody_all(inner: &Inner) -> Vec<BackupCustody> {
    let mut v: Vec<BackupCustody> =
        inner.db.kv_scan("bcustody:").unwrap_or_default().into_iter().filter_map(|(_, b)| serde_json::from_slice(&b).ok()).collect();
    if v.len() > BACKUP_CUSTODY_CAP {
        v.sort_by_key(|c| std::cmp::Reverse(c.seq));
        for c in v.drain(BACKUP_CUSTODY_CAP..) {
            let _ = inner.db.kv_delete(&custody_key(&c));
        }
    }
    v
}

/// Records worth handing to `peer`: our own account backup (friends only) and the backups
/// of guilds we share with them.
pub(super) fn backup_custody_for(inner: &Inner, peer: &PublicId) -> Vec<BackupCustody> {
    let (friend, shared): (bool, Vec<(String, [u8; 32])>) = {
        let st = inner.st();
        let friend = st.friends.entries.get(peer).is_some_and(|e| e.relationship == Relationship::Friend);
        let shared = st
            .guilds
            .iter()
            .filter(|(_, g)| g.state.as_ref().is_some_and(|s| s.is_member(peer)))
            .map(|(id, g)| (id.clone(), g.secret))
            .collect();
        (friend, shared)
    };
    let mut want: Vec<[u8; 32]> = shared.iter().map(|(gid, s)| BackupKeys::for_guild(gid, s).slot()).collect();
    if friend {
        want.push(BackupKeys::for_account(&inner.identity).slot());
    }
    backup_custody_all(inner).into_iter().filter(|c| want.contains(&c.slot())).collect()
}

/// Republish every backup pointer we hold.
pub(super) async fn republish_backups(inner: &Arc<Inner>) -> usize {
    let mut n = 0;
    for c in backup_custody_all(inner) {
        if c.republish(inner.dht.as_ref()).await.is_ok() {
            n += 1;
        }
    }
    n
}

fn account_snapshot(inner: &Inner) -> AccountBackup {
    let st = inner.st();
    AccountBackup {
        profile: Some(st.profile.clone()),
        friends: st.friends.clone(),
        guilds: st.guilds.iter().filter(|(_, g)| g.state.is_some()).map(|(id, g)| (id.clone(), hex::encode(g.secret))).collect(),
        dms: serde_json::to_value(&st.dms).unwrap_or_default(),
        tickets: st.tickets.iter().map(|(k, v)| (*k, v.clone())).collect(),
        profiles: st.profiles.values().cloned().collect(),
        guild_pointers: st.guilds.keys().filter_map(|gid| Some((gid.clone(), saved_pointer(inner, gid)?))).collect(),
    }
}

fn saved_pointer(inner: &Inner, gid: &str) -> Option<backup::BackupPointer> {
    inner.db.kv_get_json(&format!("backup:ptr:{gid}")).ok().flatten()
}

fn save_pointer(inner: &Inner, gid: &str, p: &backup::BackupPointer) {
    if saved_pointer(inner, gid).is_none_or(|old| old.created_at < p.created_at) {
        let _ = inner.db.kv_put_json(&format!("backup:ptr:{gid}"), p);
    }
}

fn mark(inner: &Inner, name: &str) -> Option<String> {
    inner.db.kv_get(&format!("backup:mark:{name}")).ok().flatten().map(|b| String::from_utf8_lossy(&b).to_string())
}

fn set_mark(inner: &Inner, name: &str, hash: &str) {
    let _ = inner.db.kv_put(&format!("backup:mark:{name}"), hash.as_bytes());
}

fn send_custody(inner: &Inner, peers: impl IntoIterator<Item = PublicId>, c: &BackupCustody) {
    let connected = inner.transport.connected_peers();
    for p in peers {
        if connected.contains(&p) {
            inner.transport.send(&p, WireMessage::BackupCustody { records: vec![c.clone()] });
        }
    }
}

/// Upload changed backups (account + guilds). Safe to call often: unchanged data is skipped.
pub(super) async fn run_backups(inner: &Arc<Inner>) -> usize {
    let now = now_ms();
    let mut uploaded = 0;

    // Guild backups.
    let me = inner.me();
    let guilds: Vec<(String, [u8; 32], GuildState, Vec<SignedGuildOp>)> = inner
        .st()
        .guilds
        .iter()
        .filter_map(|(id, g)| {
            let s = g.state.clone()?;
            s.is_member(&me).then(|| (id.clone(), g.secret, s, g.ops.values().cloned().collect()))
        })
        .collect();
    for (gid, secret, state, ops) in guilds {
        let Ok(bytes) = backup::encode_guild(&ops) else { continue };
        let hash = blake3::hash(&bytes).to_hex().to_string();
        if mark(inner, &gid).as_deref() == Some(hash.as_str()) {
            continue;
        }
        let keys = BackupKeys::for_guild(&gid, &secret);
        let moderator = state.owner == Some(me)
            || state.has_permission(&me, Permissions::MANAGE_GUILD)
            || state.has_permission(&me, Permissions::BAN_MEMBERS);
        if !moderator {
            // Avoid every member uploading the same log: only fill in when the newest
            // backup is missing, stale or less complete than ours.
            match backup::fetch_pointer(inner.dht.as_ref(), &keys).await {
                Ok(Some(p)) if p.items as usize >= ops.len() || now - p.created_at < MEMBER_UPLOAD_AFTER_MS => {
                    save_pointer(inner, &gid, &p);
                    set_mark(inner, &gid, &hash);
                    continue;
                }
                _ => {}
            }
        }
        match backup::publish(inner.dht.as_ref(), inner.blobs.as_ref(), &keys, &bytes, ops.len() as u32, now).await {
            Ok((ptr, custody)) => {
                store_backup_custody(inner, &custody);
                save_pointer(inner, &gid, &ptr);
                set_mark(inner, &gid, &hash);
                send_custody(inner, state.members.keys().copied().filter(|p| *p != me), &custody);
                uploaded += 1;
            }
            Err(e) => tracing::debug!(guild = %gid, error = %e, "guild backup upload failed"),
        }
    }
    // Account backup.
    let snap = account_snapshot(inner);
    if let Ok(bytes) = serde_json::to_vec(&snap) {
        // The profile's `updated_at` changes on every heartbeat-free edit only, so the hash is stable.
        let hash = blake3::hash(&bytes).to_hex().to_string();
        if mark(inner, "account").as_deref() != Some(hash.as_str()) {
            let keys = BackupKeys::for_account(&inner.identity);
            match backup::publish(inner.dht.as_ref(), inner.blobs.as_ref(), &keys, &bytes, snap.items(), now).await {
                Ok((_, custody)) => {
                    store_backup_custody(inner, &custody);
                    set_mark(inner, "account", &hash);
                    let friends: Vec<PublicId> =
                        snap.friends.entries.iter().filter(|(_, e)| e.relationship == Relationship::Friend).map(|(k, _)| *k).collect();
                    send_custody(inner, friends, &custody);
                    uploaded += 1;
                }
                Err(e) => tracing::debug!(error = %e, "account backup upload failed"),
            }
        }
    }

    uploaded
}

/// Merge the encrypted guild op logs from the backup hosts (restores bans, roles, channels).
pub(super) async fn restore_guilds(inner: &Arc<Inner>) -> usize {
    let guilds: Vec<(String, [u8; 32])> = inner.st().guilds.iter().map(|(id, g)| (id.clone(), g.secret)).collect();
    let mut merged = 0;
    for (gid, secret) in guilds {
        if secret == [0u8; 32] {
            continue;
        }
        let keys = BackupKeys::for_guild(&gid, &secret);
        // Newest of: the DHT slot, or the pointer remembered locally / from the account backup.
        let dht_ptr = backup::fetch_pointer(inner.dht.as_ref(), &keys).await.ok().flatten();
        let ptr = match (dht_ptr, saved_pointer(inner, &gid)) {
            (Some(a), Some(b)) => Some(if a.created_at >= b.created_at { a } else { b }),
            (a, b) => a.or(b),
        };
        let Some(ptr) = ptr else { continue };
        let Ok(bytes) = backup::fetch_blob(inner.blobs.as_ref(), &keys, &ptr).await else { continue };
        let Some(ops) = backup::decode_guild(&bytes) else { continue };
        save_pointer(inner, &gid, &ptr);
        let before = inner.st().guilds.get(&gid).map(|g| g.ops.len()).unwrap_or(0);
        if ingest_ops(inner, &gid, ops, None).is_ok() {
            let after = inner.st().guilds.get(&gid).map(|g| g.ops.len()).unwrap_or(0);
            merged += after.saturating_sub(before);
        }
    }
    merged
}

/// On a fresh device (no friends, no guilds), pull the account backup and rebuild from it.
/// Returns `true` when something was restored.
pub(super) async fn restore_account(inner: &Arc<Inner>) -> bool {
    let empty = {
        let st = inner.st();
        st.friends.entries.is_empty() && st.guilds.is_empty()
    };
    let keys = BackupKeys::for_account(&inner.identity);
    let Ok(Some((_, bytes))) = backup::fetch(inner.dht.as_ref(), inner.blobs.as_ref(), &keys).await else { return false };
    let Ok(b) = serde_json::from_slice::<AccountBackup>(&bytes) else { return false };
    let me = inner.me();
    let mut changed = false;
    {
        let mut st = inner.st();
        // Profile: adopt a newer revision (username, display name, banner…).
        if let Some(p) = b.profile.filter(|p| p.profile.pubkey == me && p.verify().is_ok())
            && p.profile.revision > st.profile.profile.revision
        {
            st.profile = p;
            changed = true;
        }
        if empty {
            st.friends = b.friends;
            if let Ok(dms) = serde_json::from_value::<BTreeMap<String, DmInfo>>(b.dms) {
                st.dms = dms;
            }
            st.tickets.extend(b.tickets);
            for p in b.profiles.into_iter().filter(|p| p.verify().is_ok()) {
                st.profiles.entry(p.profile.pubkey).or_insert(p);
            }
            changed = true;
        }
        for (gid, p) in &b.guild_pointers {
            save_pointer(inner, gid, p);
        }
        for (gid, hex_secret) in &b.guilds {
            let Some(secret) = hex::decode(hex_secret).ok().and_then(|v| <[u8; 32]>::try_from(v).ok()) else { continue };
            if !st.guilds.contains_key(gid) {
                st.guilds.insert(gid.clone(), GuildRuntime { ops: BTreeMap::new(), state: None, secret, pending_join: None });
                let _ = inner.db.kv_put(&format!("guild:{gid}:secret"), hex_secret.as_bytes());
                changed = true;
            }
        }
    }
    if changed {
        let p = inner.st().profile.clone();
        let _ = inner.db.kv_put_json("profile", &p);
        persist_social(inner);
        inner.emit(NodeEvent::FriendsChanged);
        inner.emit(NodeEvent::ProfileUpdated(me));
        let n = restore_guilds(inner).await;
        let gids: Vec<String> = inner.st().guilds.keys().cloned().collect();
        for g in gids {
            inner.emit(NodeEvent::GuildUpdated(g));
        }
        tracing::info!(guild_ops = n, "restored account from encrypted backup");
    }
    changed
}
