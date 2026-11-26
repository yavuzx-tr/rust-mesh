//! SQLCipher-encrypted persistence for CRDT snapshots, key-value state and the outbox.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};

/// Default hard cap on the local database size (2 GiB).
pub const DEFAULT_DISK_CAP: u64 = 2 * 1024 * 1024 * 1024;

/// Errors from the local database.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("wrong database key or corrupted database")]
    WrongKey,
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("CRDT error: {0}")]
    Crdt(String),
}

/// Metadata about a persisted CRDT document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocInfo {
    pub doc_id: String,
    pub scope: String,
    pub bucket: i64,
    pub message_count: i64,
    pub size: i64,
    pub last_access: i64,
}

/// A queued outgoing envelope waiting for acknowledgement or dead-drop publication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxItem {
    pub id: String,
    pub target: String,
    pub payload: Vec<u8>,
    pub created_at: i64,
    pub attempts: i64,
}

/// Encrypted local database.
pub struct Database {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
    disk_cap: u64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS kv (
    key TEXT PRIMARY KEY,
    value BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS crdt_docs (
    doc_id TEXT PRIMARY KEY,
    scope TEXT NOT NULL,
    bucket INTEGER NOT NULL,
    snapshot BLOB NOT NULL,
    message_count INTEGER NOT NULL DEFAULT 0,
    size INTEGER NOT NULL,
    last_access INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS crdt_docs_scope ON crdt_docs(scope, bucket);
CREATE TABLE IF NOT EXISTS outbox (
    id TEXT PRIMARY KEY,
    target TEXT NOT NULL,
    payload BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS local_hidden (
    message_id TEXT PRIMARY KEY,
    hidden_at INTEGER NOT NULL
);
"#;

impl Database {
    /// Open (or create) an encrypted database file with a 256-bit raw key.
    pub fn open(path: &Path, key: &[u8; 32]) -> Result<Self, DbError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| DbError::Crdt(e.to_string()))?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn, key, Some(path.to_path_buf()))
    }

    /// Open an encrypted in-memory database (tests, self-check).
    pub fn open_in_memory(key: &[u8; 32]) -> Result<Self, DbError> {
        Self::init(Connection::open_in_memory()?, key, None)
    }

    fn init(conn: Connection, key: &[u8; 32], path: Option<PathBuf>) -> Result<Self, DbError> {
        // Raw-key form skips SQLCipher's internal PBKDF2: the key is already a uniformly
        // random 256-bit value derived from the identity seed via HKDF-BLAKE3.
        // SQLCipher logs decryption failures itself; we report them as `DbError::WrongKey`.
        let _ = conn.execute_batch("PRAGMA cipher_log_level = NONE;");
        conn.execute_batch(&format!("PRAGMA key = \"x'{}'\";", hex::encode(key)))?;
        let ok: Result<i64, _> = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0));
        if ok.is_err() {
            return Err(DbError::WrongKey);
        }
        conn.execute_batch(
            "PRAGMA secure_delete = ON;
             PRAGMA foreign_keys = ON;
             PRAGMA auto_vacuum = INCREMENTAL;",
        )?;
        if path.is_some() {
            let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        }
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn), path, disk_cap: DEFAULT_DISK_CAP })
    }

    /// Change the hard disk cap (bytes).
    pub fn set_disk_cap(&mut self, cap: u64) {
        self.disk_cap = cap;
    }

    pub fn disk_cap(&self) -> u64 {
        self.disk_cap
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The SQLCipher library version (empty if SQLCipher is not active).
    pub fn cipher_version(&self) -> Result<String, DbError> {
        Ok(self.conn().query_row("PRAGMA cipher_version", [], |r| r.get::<_, String>(0)).optional()?.unwrap_or_default())
    }

    // ---------------------------------------------------------------- key-value

    pub fn kv_put(&self, key: &str, value: &[u8]) -> Result<(), DbError> {
        self.conn().execute(
            "INSERT INTO kv(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn kv_get(&self, key: &str) -> Result<Option<Vec<u8>>, DbError> {
        Ok(self.conn().query_row("SELECT value FROM kv WHERE key = ?1", params![key], |r| r.get(0)).optional()?)
    }

    pub fn kv_delete(&self, key: &str) -> Result<(), DbError> {
        self.conn().execute("DELETE FROM kv WHERE key = ?1", params![key])?;
        Ok(())
    }

    /// All key-value pairs whose key starts with `prefix`.
    pub fn kv_scan(&self, prefix: &str) -> Result<Vec<(String, Vec<u8>)>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT key, value FROM kv WHERE substr(key, 1, ?2) = ?1 ORDER BY key")?;
        let rows = stmt
            .query_map(params![prefix, prefix.chars().count() as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn kv_put_json<T: serde::Serialize>(&self, key: &str, value: &T) -> Result<(), DbError> {
        self.kv_put(key, &serde_json::to_vec(value)?)
    }

    pub fn kv_get_json<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>, DbError> {
        match self.kv_get(key)? {
            Some(v) => Ok(Some(serde_json::from_slice(&v)?)),
            None => Ok(None),
        }
    }

    // ---------------------------------------------------------------- CRDT documents

    /// Persist a CRDT snapshot (replacing the previous one).
    pub fn save_doc(&self, doc_id: &str, scope: &str, bucket: i64, snapshot: &[u8], message_count: i64) -> Result<(), DbError> {
        let now = now_ms();
        self.conn().execute(
            "INSERT INTO crdt_docs(doc_id, scope, bucket, snapshot, message_count, size, last_access, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
             ON CONFLICT(doc_id) DO UPDATE SET snapshot = excluded.snapshot, message_count = excluded.message_count,
                 size = excluded.size, last_access = excluded.last_access, updated_at = excluded.updated_at",
            params![doc_id, scope, bucket, snapshot, message_count, snapshot.len() as i64, now],
        )?;
        Ok(())
    }

    /// Load a CRDT snapshot and mark it as recently used (LRU).
    pub fn load_doc(&self, doc_id: &str) -> Result<Option<Vec<u8>>, DbError> {
        let conn = self.conn();
        let snap: Option<Vec<u8>> =
            conn.query_row("SELECT snapshot FROM crdt_docs WHERE doc_id = ?1", params![doc_id], |r| r.get(0)).optional()?;
        if snap.is_some() {
            conn.execute("UPDATE crdt_docs SET last_access = ?2 WHERE doc_id = ?1", params![doc_id, now_ms()])?;
        }
        Ok(snap)
    }

    pub fn delete_doc(&self, doc_id: &str) -> Result<(), DbError> {
        self.conn().execute("DELETE FROM crdt_docs WHERE doc_id = ?1", params![doc_id])?;
        Ok(())
    }

    /// All documents in a scope (e.g. one channel), newest bucket first.
    pub fn list_docs(&self, scope: &str) -> Result<Vec<DocInfo>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT doc_id, scope, bucket, message_count, size, last_access FROM crdt_docs WHERE scope = ?1 ORDER BY bucket DESC",
        )?;
        let rows = stmt.query_map(params![scope], Self::doc_info)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn doc_info(r: &rusqlite::Row<'_>) -> rusqlite::Result<DocInfo> {
        Ok(DocInfo {
            doc_id: r.get(0)?,
            scope: r.get(1)?,
            bucket: r.get(2)?,
            message_count: r.get(3)?,
            size: r.get(4)?,
            last_access: r.get(5)?,
        })
    }

    /// Sum of all stored CRDT snapshot sizes.
    pub fn crdt_bytes(&self) -> Result<u64, DbError> {
        let n: i64 = self.conn().query_row("SELECT COALESCE(SUM(size), 0) FROM crdt_docs", [], |r| r.get(0))?;
        Ok(n as u64)
    }

    /// Approximate on-disk size of the database (page_count × page_size).
    pub fn disk_usage(&self) -> Result<u64, DbError> {
        let conn = self.conn();
        let pages: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        let size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        Ok((pages * size) as u64)
    }

    /// Enforce the disk cap by pruning least-recently-used documents that are not in
    /// `protected_scopes` (e.g. the currently open channel). Pruned buckets can be
    /// re-fetched from guild peers later. Returns the pruned document ids.
    pub fn enforce_disk_cap(&self, protected_scopes: &[&str]) -> Result<Vec<String>, DbError> {
        let mut pruned = Vec::new();
        let mut usage = self.crdt_bytes()?;
        if usage <= self.disk_cap {
            return Ok(pruned);
        }
        let candidates: Vec<DocInfo> = {
            let conn = self.conn();
            let mut stmt =
                conn.prepare("SELECT doc_id, scope, bucket, message_count, size, last_access FROM crdt_docs ORDER BY last_access ASC")?;
            stmt.query_map([], Self::doc_info)?.collect::<Result<Vec<_>, _>>()?
        };
        for doc in candidates {
            if usage <= self.disk_cap {
                break;
            }
            if protected_scopes.contains(&doc.scope.as_str()) {
                continue;
            }
            self.delete_doc(&doc.doc_id)?;
            usage = usage.saturating_sub(doc.size as u64);
            pruned.push(doc.doc_id);
        }
        if !pruned.is_empty() {
            self.vacuum()?;
        }
        Ok(pruned)
    }

    /// Physically purge freed pages (with `secure_delete` already zeroing them).
    pub fn vacuum(&self) -> Result<(), DbError> {
        let conn = self.conn();
        conn.execute_batch("VACUUM;")?;
        if self.path.is_some() {
            let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        }
        Ok(())
    }

    // ---------------------------------------------------------------- outbox

    pub fn outbox_push(&self, id: &str, target: &str, payload: &[u8]) -> Result<(), DbError> {
        self.conn().execute(
            "INSERT OR IGNORE INTO outbox(id, target, payload, created_at, attempts) VALUES (?1, ?2, ?3, ?4, 0)",
            params![id, target, payload, now_ms()],
        )?;
        Ok(())
    }

    pub fn outbox_for(&self, target: &str) -> Result<Vec<OutboxItem>, DbError> {
        self.outbox_query(
            "SELECT id, target, payload, created_at, attempts FROM outbox WHERE target = ?1 ORDER BY created_at",
            Some(target),
        )
    }

    pub fn outbox_all(&self) -> Result<Vec<OutboxItem>, DbError> {
        self.outbox_query("SELECT id, target, payload, created_at, attempts FROM outbox ORDER BY created_at", None)
    }

    fn outbox_query(&self, sql: &str, target: Option<&str>) -> Result<Vec<OutboxItem>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(sql)?;
        let map = |r: &rusqlite::Row<'_>| {
            Ok(OutboxItem { id: r.get(0)?, target: r.get(1)?, payload: r.get(2)?, created_at: r.get(3)?, attempts: r.get(4)? })
        };
        let rows = match target {
            Some(t) => stmt.query_map(params![t], map)?.collect::<Result<Vec<_>, _>>()?,
            None => stmt.query_map([], map)?.collect::<Result<Vec<_>, _>>()?,
        };
        Ok(rows)
    }

    pub fn outbox_mark_attempt(&self, id: &str) -> Result<(), DbError> {
        self.conn().execute("UPDATE outbox SET attempts = attempts + 1 WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn outbox_ack(&self, id: &str) -> Result<(), DbError> {
        self.conn().execute("DELETE FROM outbox WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---------------------------------------------------------------- delete-for-me

    pub fn hide_locally(&self, message_id: &str) -> Result<(), DbError> {
        self.conn().execute("INSERT OR REPLACE INTO local_hidden(message_id, hidden_at) VALUES (?1, ?2)", params![message_id, now_ms()])?;
        Ok(())
    }

    pub fn is_hidden_locally(&self, message_id: &str) -> Result<bool, DbError> {
        Ok(self.conn().query_row("SELECT 1 FROM local_hidden WHERE message_id = ?1", params![message_id], |_| Ok(())).optional()?.is_some())
    }

    pub fn hidden_ids(&self) -> Result<std::collections::HashSet<String>, DbError> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT message_id FROM local_hidden")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_file_rejects_wrong_key_and_hides_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        {
            let db = Database::open(&path, &[7u8; 32]).unwrap();
            assert!(!db.cipher_version().unwrap().is_empty(), "SQLCipher must be active");
            db.kv_put("greeting", b"super secret plaintext marker").unwrap();
            db.vacuum().unwrap();
        }
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(13).any(|w| w == b"super secret "), "plaintext leaked to disk");
        assert!(matches!(Database::open(&path, &[8u8; 32]), Err(DbError::WrongKey)));
        let db = Database::open(&path, &[7u8; 32]).unwrap();
        assert_eq!(db.kv_get("greeting").unwrap().unwrap(), b"super secret plaintext marker");
    }

    #[test]
    fn lru_cap_prunes_oldest_unprotected() {
        let mut db = Database::open_in_memory(&[1u8; 32]).unwrap();
        db.set_disk_cap(2500);
        db.save_doc("a:1", "a", 1, &[0u8; 1000], 1).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        db.save_doc("b:1", "b", 1, &[0u8; 1000], 1).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        db.save_doc("c:1", "c", 1, &[0u8; 1000], 1).unwrap();
        let pruned = db.enforce_disk_cap(&["a"]).unwrap();
        assert_eq!(pruned, vec!["b:1".to_string()]);
        assert!(db.load_doc("a:1").unwrap().is_some());
    }

    #[test]
    fn outbox_and_hidden() {
        let db = Database::open_in_memory(&[2u8; 32]).unwrap();
        db.outbox_push("m1", "peerY", b"env").unwrap();
        db.outbox_push("m1", "peerY", b"dup").unwrap();
        assert_eq!(db.outbox_for("peerY").unwrap().len(), 1);
        db.outbox_ack("m1").unwrap();
        assert!(db.outbox_all().unwrap().is_empty());
        db.hide_locally("x").unwrap();
        assert!(db.is_hidden_locally("x").unwrap());
        db.kv_put("p:1", b"1").unwrap();
        db.kv_put("p:2", b"2").unwrap();
        db.kv_put("q:1", b"3").unwrap();
        assert_eq!(db.kv_scan("p:").unwrap().len(), 2);
    }
}
