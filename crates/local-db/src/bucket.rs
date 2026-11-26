//! Loro CRDT documents holding one time-bucket of a channel's history.
//!
//! A channel's history is partitioned into weekly buckets, each an independent Loro
//! document. This gives:
//!
//! * **Shallow windowed sync** — joiners pull the newest buckets until they hold at least
//!   [`SYNC_WINDOW_MESSAGES`] messages; older buckets are fetched on scroll-up.
//! * **Snapshot compaction** — a bucket can be rebuilt from a shallow snapshot, discarding
//!   its operation history (used after deletions so purged content leaves the disk).
//! * **LRU pruning** — whole buckets of inactive channels can be evicted under the disk cap.
//!
//! Document layout:
//! * `msgs`   — map `message_id → JSON envelope` (last-writer-wins per message)
//! * `tombs`  — map `message_id → JSON tombstone` (a tombstone permanently wins over a message)
//! * `reacts` — map `"{message_id}|{emoji}|{pubkey_hex}" → true`

use std::collections::BTreeMap;

use loro::{ExportMode, LoroDoc, LoroValue, ValueOrContainer, VersionVector};

use crate::db::DbError;

/// Width of a history bucket: 7 days in milliseconds.
pub const BUCKET_WIDTH_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Initial sync window per channel.
pub const SYNC_WINDOW_MESSAGES: usize = 5_000;

const MSGS: &str = "msgs";
const TOMBS: &str = "tombs";
const REACTS: &str = "reacts";

/// The bucket index for a timestamp.
pub fn bucket_for(timestamp_ms: i64) -> i64 {
    timestamp_ms.div_euclid(BUCKET_WIDTH_MS)
}

/// Storage id of a bucket document.
pub fn doc_id(scope: &str, bucket: i64) -> String {
    format!("{scope}#{bucket}")
}

/// A synchronization payload for one bucket.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SyncPayload {
    /// Loro updates since the requester's version vector.
    Updates(Vec<u8>),
    /// A full (possibly shallow) snapshot.
    Snapshot(Vec<u8>),
}

/// Result of applying a sync payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Imported natively by Loro.
    Applied,
    /// Merged at the application level from a snapshot.
    Merged,
    /// The delta depends on history we no longer have; request a snapshot.
    NeedSnapshot,
}

/// One bucket of one channel.
pub struct ChannelBucket {
    doc: LoroDoc,
    pub scope: String,
    pub bucket: i64,
}

fn crdt_err(e: impl std::fmt::Display) -> DbError {
    DbError::Crdt(e.to_string())
}

fn random_peer_id() -> u64 {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("OS RNG");
    // Loro reserves the top of the u64 range; keep peer ids comfortably below it.
    u64::from_le_bytes(b) >> 1
}

fn value_to_string(v: ValueOrContainer) -> Option<String> {
    match v {
        ValueOrContainer::Value(LoroValue::String(s)) => Some(s.to_string()),
        _ => None,
    }
}

impl ChannelBucket {
    /// A new empty bucket.
    pub fn new(scope: &str, bucket: i64) -> Self {
        let doc = LoroDoc::new();
        let _ = doc.set_peer_id(random_peer_id());
        Self { doc, scope: scope.to_string(), bucket }
    }

    /// Restore a bucket from a stored snapshot.
    pub fn from_snapshot(scope: &str, bucket: i64, snapshot: &[u8]) -> Result<Self, DbError> {
        let b = Self::new(scope, bucket);
        b.doc.import(snapshot).map_err(crdt_err)?;
        let _ = b.doc.set_peer_id(random_peer_id());
        Ok(b)
    }

    pub fn doc_id(&self) -> String {
        doc_id(&self.scope, self.bucket)
    }

    /// Insert or replace a message envelope. Ignored if the message was tombstoned.
    pub fn put_message(&self, id: &str, envelope_json: &str) -> Result<bool, DbError> {
        if self.is_tombstoned(id) {
            return Ok(false);
        }
        self.doc.get_map(MSGS).insert(id, envelope_json).map_err(crdt_err)?;
        self.doc.commit();
        Ok(true)
    }

    /// A live message envelope; tombstoned messages always read as absent.
    pub fn get_message(&self, id: &str) -> Option<String> {
        if self.is_tombstoned(id) {
            return None;
        }
        self.raw_message(id)
    }

    fn raw_message(&self, id: &str) -> Option<String> {
        self.doc.get_map(MSGS).get(id).and_then(value_to_string)
    }

    pub fn is_tombstoned(&self, id: &str) -> bool {
        self.doc.get_map(TOMBS).get(id).is_some()
    }

    /// All live messages (id → envelope JSON), excluding tombstoned ones.
    pub fn messages(&self) -> BTreeMap<String, String> {
        let tombs = self.tombstone_ids();
        let mut out = BTreeMap::new();
        if let LoroValue::Map(m) = self.doc.get_map(MSGS).get_value() {
            for (k, v) in m.iter() {
                if tombs.contains(k) {
                    continue;
                }
                if let LoroValue::String(s) = v {
                    out.insert(k.clone(), s.to_string());
                }
            }
        }
        out
    }

    pub fn message_count(&self) -> usize {
        self.messages().len()
    }

    fn tombstone_ids(&self) -> std::collections::HashSet<String> {
        match self.doc.get_map(TOMBS).get_value() {
            LoroValue::Map(m) => m.keys().cloned().collect(),
            _ => Default::default(),
        }
    }

    /// All tombstones (id → tombstone JSON).
    pub fn tombstones(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        if let LoroValue::Map(m) = self.doc.get_map(TOMBS).get_value() {
            for (k, v) in m.iter() {
                if let LoroValue::String(s) = v {
                    out.insert(k.clone(), s.to_string());
                }
            }
        }
        out
    }

    /// Delete a message for everyone: remove its content and record the tombstone.
    /// Callers must verify authorization first and should call [`Self::compact`] afterwards.
    pub fn apply_tombstone(&self, id: &str, tombstone_json: &str) -> Result<(), DbError> {
        let msgs = self.doc.get_map(MSGS);
        if msgs.get(id).is_some() {
            msgs.delete(id).map_err(crdt_err)?;
        }
        let reacts = self.doc.get_map(REACTS);
        let prefix = format!("{id}|");
        let keys: Vec<String> = reacts.keys().map(|k| k.to_string()).filter(|k| k.starts_with(&prefix)).collect();
        for k in keys {
            reacts.delete(&k).map_err(crdt_err)?;
        }
        self.doc.get_map(TOMBS).insert(id, tombstone_json).map_err(crdt_err)?;
        self.doc.commit();
        Ok(())
    }

    /// Add or remove a reaction.
    pub fn set_reaction(&self, message_id: &str, emoji: &str, pubkey_hex: &str, on: bool) -> Result<(), DbError> {
        let key = format!("{message_id}|{emoji}|{pubkey_hex}");
        let reacts = self.doc.get_map(REACTS);
        if on {
            reacts.insert(&key, true).map_err(crdt_err)?;
        } else if reacts.get(&key).is_some() {
            reacts.delete(&key).map_err(crdt_err)?;
        }
        self.doc.commit();
        Ok(())
    }

    /// Reactions for a message: emoji → list of reacting pubkeys (hex).
    pub fn reactions(&self, message_id: &str) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        if let LoroValue::Map(m) = self.doc.get_map(REACTS).get_value() {
            for k in m.keys() {
                let mut parts = k.splitn(3, '|');
                if let (Some(mid), Some(emoji), Some(pk)) = (parts.next(), parts.next(), parts.next())
                    && mid == message_id
                {
                    out.entry(emoji.to_string()).or_default().push(pk.to_string());
                }
            }
        }
        out
    }

    /// Encoded version vector, sent to peers to request a delta.
    pub fn version(&self) -> Vec<u8> {
        self.doc.oplog_vv().encode()
    }

    /// Build the payload a peer needs given its encoded version vector.
    pub fn sync_payload_for(&self, peer_version: &[u8]) -> Result<SyncPayload, DbError> {
        if peer_version.is_empty() {
            return Ok(SyncPayload::Snapshot(self.snapshot()?));
        }
        let vv = VersionVector::decode(peer_version).map_err(crdt_err)?;
        match self.doc.export(ExportMode::updates(&vv)) {
            Ok(bytes) => Ok(SyncPayload::Updates(bytes)),
            // The peer is behind our shallow root: fall back to the full state.
            Err(_) => Ok(SyncPayload::Snapshot(self.snapshot()?)),
        }
    }

    /// Apply a payload from a peer.
    ///
    /// A delta whose dependencies are missing locally (both sides compacted their history
    /// independently) yields [`ApplyOutcome::NeedSnapshot`]; the caller then requests a
    /// snapshot. A snapshot that Loro cannot import natively is merged semantically.
    pub fn apply(&mut self, payload: &SyncPayload) -> Result<ApplyOutcome, DbError> {
        match payload {
            SyncPayload::Updates(bytes) => match self.doc.import(bytes) {
                Ok(status) if status.pending.is_none() => {
                    self.enforce_tombstones()?;
                    Ok(ApplyOutcome::Applied)
                }
                _ => Ok(ApplyOutcome::NeedSnapshot),
            },
            SyncPayload::Snapshot(bytes) => {
                if let Ok(status) = self.doc.import(bytes)
                    && status.pending.is_none()
                {
                    self.enforce_tombstones()?;
                    return Ok(ApplyOutcome::Applied);
                }
                let remote = LoroDoc::new();
                remote.import(bytes).map_err(crdt_err)?;
                let remote = ChannelBucket { doc: remote, scope: self.scope.clone(), bucket: self.bucket };
                self.merge_semantic(&remote)?;
                Ok(ApplyOutcome::Merged)
            }
        }
    }

    /// Convenience for in-process sync: pull everything `from` has into `self`.
    pub fn pull_from(&mut self, from: &ChannelBucket) -> Result<(), DbError> {
        if self.apply(&from.sync_payload_for(&self.version())?)? == ApplyOutcome::NeedSnapshot {
            self.apply(&SyncPayload::Snapshot(from.snapshot()?))?;
        }
        Ok(())
    }

    /// Remove any message body or reaction that a tombstone covers (tombstones always win,
    /// even if a concurrent edit was merged after the delete).
    fn enforce_tombstones(&mut self) -> Result<(), DbError> {
        let tombs = self.tombstones();
        let msgs = self.doc.get_map(MSGS);
        let mut changed = false;
        for id in tombs.keys() {
            if msgs.get(id).is_some() {
                msgs.delete(id).map_err(crdt_err)?;
                changed = true;
            }
        }
        if changed {
            self.doc.commit();
        }
        Ok(())
    }

    /// Application-level merge: union of messages, tombstones always win, reactions union.
    pub fn merge_semantic(&mut self, other: &ChannelBucket) -> Result<(), DbError> {
        for (id, tomb) in other.tombstones() {
            if !self.is_tombstoned(&id) {
                self.apply_tombstone(&id, &tomb)?;
            }
        }
        for (id, env) in other.messages() {
            if self.is_tombstoned(&id) {
                continue;
            }
            if self.get_message(&id).as_deref() != Some(env.as_str()) {
                // Envelopes carry their own revision; the higher (lexicographically later JSON
                // with greater `edited_at`) wins. Callers re-validate on read.
                let replace = match self.get_message(&id) {
                    None => true,
                    Some(local) => envelope_revision(&env) > envelope_revision(&local),
                };
                if replace {
                    self.doc.get_map(MSGS).insert(&id, env.as_str()).map_err(crdt_err)?;
                }
            }
        }
        if let LoroValue::Map(m) = other.doc.get_map(REACTS).get_value() {
            let reacts = self.doc.get_map(REACTS);
            for k in m.keys() {
                let mid = k.split('|').next().unwrap_or_default();
                if !self.is_tombstoned(mid) && reacts.get(k).is_none() {
                    reacts.insert(k, true).map_err(crdt_err)?;
                }
            }
        }
        self.doc.commit();
        Ok(())
    }

    /// Full snapshot (history + state).
    pub fn snapshot(&self) -> Result<Vec<u8>, DbError> {
        self.doc.export(ExportMode::Snapshot).map_err(crdt_err)
    }

    /// Discard operation history: rebuild this document from a shallow snapshot taken at
    /// the current frontiers. Deleted message bodies no longer exist anywhere in the doc.
    pub fn compact(&mut self) -> Result<(), DbError> {
        let frontiers = self.doc.oplog_frontiers();
        if frontiers.is_empty() {
            return Ok(());
        }
        let shallow = self.doc.export(ExportMode::shallow_snapshot(&frontiers)).map_err(crdt_err)?;
        let fresh = LoroDoc::new();
        fresh.import(&shallow).map_err(crdt_err)?;
        let _ = fresh.set_peer_id(random_peer_id());
        self.doc = fresh;
        Ok(())
    }

    /// Whether the given bytes appear anywhere in the full exported snapshot (purge checks).
    pub fn snapshot_contains(&self, needle: &[u8]) -> bool {
        self.snapshot().map(|s| s.windows(needle.len()).any(|w| w == needle)).unwrap_or(false)
    }
}

fn envelope_revision(json: &str) -> (i64, String) {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let edited = v.get("edited_at").and_then(|e| e.as_i64()).unwrap_or(0);
    (edited, json.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_sync_converges() {
        let a = ChannelBucket::new("chan", 1);
        let mut b = ChannelBucket::new("chan", 1);
        a.put_message("m1", r#"{"text":"hi"}"#).unwrap();
        let p = a.sync_payload_for(&b.version()).unwrap();
        assert_eq!(b.apply(&p).unwrap(), ApplyOutcome::Applied);
        assert_eq!(b.get_message("m1").unwrap(), r#"{"text":"hi"}"#);
        b.put_message("m2", r#"{"text":"yo"}"#).unwrap();
        let mut a = a;
        let p = b.sync_payload_for(&a.version()).unwrap();
        assert!(matches!(p, SyncPayload::Updates(_)));
        a.apply(&p).unwrap();
        assert_eq!(a.messages(), b.messages());
    }

    #[test]
    fn tombstone_purges_history_after_compaction() {
        let mut a = ChannelBucket::new("chan", 1);
        a.put_message("m1", r#"{"text":"TOP-SECRET-PHRASE"}"#).unwrap();
        a.set_reaction("m1", "👍", "aa", true).unwrap();
        assert!(a.snapshot_contains(b"TOP-SECRET-PHRASE"));
        a.apply_tombstone("m1", r#"{"deleted":true}"#).unwrap();
        assert!(a.get_message("m1").is_none());
        assert!(a.snapshot_contains(b"TOP-SECRET-PHRASE"), "history still holds it before compaction");
        a.compact().unwrap();
        assert!(!a.snapshot_contains(b"TOP-SECRET-PHRASE"), "compaction must purge history");
        assert!(a.is_tombstoned("m1"));
        assert!(a.reactions("m1").is_empty());
        assert!(!a.put_message("m1", r#"{"text":"resurrect"}"#).unwrap());
    }

    #[test]
    fn compacted_peers_still_converge() {
        let mut a = ChannelBucket::new("c", 0);
        let mut b = ChannelBucket::new("c", 0);
        a.put_message("x", r#"{"text":"1"}"#).unwrap();
        b.pull_from(&a).unwrap();
        a.apply_tombstone("x", "{}").unwrap();
        a.compact().unwrap();
        b.put_message("y", r#"{"text":"2"}"#).unwrap();
        b.compact().unwrap();
        b.pull_from(&a).unwrap();
        a.pull_from(&b).unwrap();
        assert!(b.get_message("x").is_none());
        assert!(a.get_message("y").is_some());
        assert_eq!(a.messages().keys().collect::<Vec<_>>(), b.messages().keys().collect::<Vec<_>>());
    }

    #[test]
    fn snapshot_roundtrip_and_buckets() {
        let a = ChannelBucket::new("c", 3);
        a.put_message("m", "{}").unwrap();
        let b = ChannelBucket::from_snapshot("c", 3, &a.snapshot().unwrap()).unwrap();
        assert_eq!(b.message_count(), 1);
        assert_eq!(bucket_for(0), 0);
        assert_eq!(bucket_for(BUCKET_WIDTH_MS + 1), 1);
        assert_eq!(bucket_for(-1), -1);
    }
}
