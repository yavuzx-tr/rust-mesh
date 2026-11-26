//! # local-db
//!
//! Encrypted local persistence for RustMesh: Loro CRDT channel buckets stored as
//! snapshots in a SQLCipher database, with LRU pruning under a 2 GB disk cap, an outbox
//! queue for offline delivery and local "delete for me" markers.
#![forbid(unsafe_code)]

pub mod bucket;
pub mod db;

pub use bucket::{ApplyOutcome, BUCKET_WIDTH_MS, ChannelBucket, SYNC_WINDOW_MESSAGES, SyncPayload, bucket_for, doc_id};
pub use db::{DEFAULT_DISK_CAP, Database, DbError, DocInfo, OutboxItem};

impl Database {
    /// Load a bucket from disk or create an empty one.
    pub fn load_bucket(&self, scope: &str, bucket: i64) -> Result<ChannelBucket, DbError> {
        match self.load_doc(&doc_id(scope, bucket))? {
            Some(snap) => ChannelBucket::from_snapshot(scope, bucket, &snap),
            None => Ok(ChannelBucket::new(scope, bucket)),
        }
    }

    /// Persist a bucket snapshot.
    pub fn save_bucket(&self, b: &ChannelBucket) -> Result<(), DbError> {
        self.save_doc(&b.doc_id(), &b.scope, b.bucket, &b.snapshot()?, b.message_count() as i64)
    }

    /// Compact a bucket (drop CRDT history), persist it and VACUUM so deleted content is
    /// physically purged from disk.
    pub fn purge_bucket(&self, b: &mut ChannelBucket) -> Result<(), DbError> {
        b.compact()?;
        self.save_bucket(b)?;
        self.vacuum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_content_is_purged_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("purge.db");
        let db = Database::open(&path, &[3u8; 32]).unwrap();
        let mut b = db.load_bucket("chan", 1).unwrap();
        b.put_message("m1", r#"{"text":"PURGE-ME-123"}"#).unwrap();
        db.save_bucket(&b).unwrap();
        b.apply_tombstone("m1", "{}").unwrap();
        db.purge_bucket(&mut b).unwrap();
        let reloaded = db.load_bucket("chan", 1).unwrap();
        assert!(reloaded.get_message("m1").is_none());
        assert!(!reloaded.snapshot_contains(b"PURGE-ME-123"));
    }
}
