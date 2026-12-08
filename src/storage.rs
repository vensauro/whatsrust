//! whatsrust's own SQLite tables: outbound queue, inbound history (search,
//! media paths, transcripts), poll keys and labels.
//!
//! The Signal Protocol and device state (identity, sessions, pre-keys, app
//! state, LID/PN mappings) is not kept here: it lives in upstream
//! whatsapp-rust's own SQLite backend, in a separate file next to this one
//! (see [`signal_db_path`]). [`Store::signal`] gives read access to it once the
//! bridge has opened it.
//!
//!   - One Mutex<Connection> + spawn_blocking
//!   - WAL mode + NORMAL sync
//!   - Schema versioned with `PRAGMA user_version` (see `run_schema_migrations`)

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use wacore::store::traits::{LidPnMappingEntry, ProtocolStore};
use whatsapp_rust::store::SqliteStore;

/// Errors from whatsrust's own tables.
#[derive(Debug)]
pub enum StoreError {
    Database(String),
    Serialization(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Database(e) => write!(f, "database error: {e}"),
            StoreError::Serialization(e) => write!(f, "serialization error: {e}"),
        }
    }
}

impl std::error::Error for StoreError {}

pub type Result<T> = std::result::Result<T, StoreError>;

fn db_err<E: fmt::Display>(e: E) -> StoreError {
    StoreError::Database(e.to_string())
}

/// Path of the upstream whatsapp-rust SQLite store (Signal/device state) that
/// belongs to the whatsrust database at `db_path`: `whatsapp.db` →
/// `whatsapp.signal.db`, in the same directory.
pub fn signal_db_path(db_path: &Path) -> PathBuf {
    let stem = db_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("whatsapp");
    db_path.with_file_name(format!("{stem}.signal.db"))
}

// ---------------------------------------------------------------------------
// Schema (whatsrust tables only)
// ---------------------------------------------------------------------------

const SCHEMA: &str = "
-- Persistent outbound job queue (crash-safe, typed operations)
CREATE TABLE IF NOT EXISTS outbound_queue (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    jid TEXT NOT NULL,
    payload TEXT NOT NULL DEFAULT '',
    op_kind TEXT NOT NULL DEFAULT 'text',
    payload_json TEXT NOT NULL DEFAULT '{}',
    payload_blob BLOB,
    wa_message_id TEXT,
    delivery_status TEXT,
    last_error TEXT,
    status TEXT NOT NULL DEFAULT 'queued',
    retries INTEGER NOT NULL DEFAULT 0,
    retry_after INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

-- Poll encryption keys (for decrypting incoming votes)
CREATE TABLE IF NOT EXISTS poll_keys (
    chat_jid TEXT NOT NULL,
    poll_id TEXT NOT NULL,
    enc_key BLOB NOT NULL,
    options_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (chat_jid, poll_id)
);

-- Inbound message history (searchable, prunable)
CREATE TABLE IF NOT EXISTS inbound_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_jid TEXT NOT NULL,
    sender_jid TEXT NOT NULL,
    message_id TEXT NOT NULL UNIQUE,
    content_kind TEXT NOT NULL,
    body_text TEXT,
    media_path TEXT,
    transcript TEXT,
    timestamp INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

-- WhatsApp & local labels/tags
CREATE TABLE IF NOT EXISTS whatsapp_labels (
    label_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    color INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL DEFAULT 'whatsapp',
    updated_at INTEGER NOT NULL
);

-- Chat-to-label associations
CREATE TABLE IF NOT EXISTS chat_labels (
    chat_jid TEXT NOT NULL,
    label_id TEXT NOT NULL,
    assigned_at INTEGER NOT NULL,
    PRIMARY KEY (chat_jid, label_id)
);

-- Indexes for non-PK lookups
CREATE INDEX IF NOT EXISTS idx_outbound_status ON outbound_queue(status, retry_after, id);
CREATE INDEX IF NOT EXISTS idx_outbound_wa_id ON outbound_queue(wa_message_id);
CREATE INDEX IF NOT EXISTS idx_inbound_chat_ts ON inbound_messages(chat_jid, timestamp);
CREATE INDEX IF NOT EXISTS idx_inbound_msg_id ON inbound_messages(message_id);
CREATE INDEX IF NOT EXISTS idx_chat_labels_jid ON chat_labels(chat_jid);
";

const CURRENT_SCHEMA_VERSION: i64 = 12;

#[cfg(unix)]
fn secure_backup_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let meta = std::fs::metadata(path)
        .map_err(|e| StoreError::Database(format!("stat {}: {e}", path.display())))?;
    let mut perms = meta.permissions();
    let mode = if meta.is_dir() { 0o700 } else { 0o600 };
    perms.set_mode(mode);
    std::fs::set_permissions(path, perms)
        .map_err(|e| StoreError::Database(format!("chmod {}: {e}", path.display())))?;
    Ok(())
}

#[cfg(not(unix))]
fn secure_backup_permissions(_path: &Path) -> Result<()> {
    Ok(())
}

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    /// Path of the upstream Signal/device store, see [`signal_db_path`].
    signal_path: PathBuf,
    /// The upstream Signal/device store, opened by [`Store::open_signal`].
    signal: Arc<OnceLock<SqliteStore>>,
}

/// A row from the inbound message history table.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InboundRow {
    pub id: i64,
    pub chat_jid: String,
    pub sender_jid: String,
    pub message_id: String,
    pub content_kind: String,
    pub body_text: Option<String>,
    pub timestamp: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_path: Option<String>,
    /// Whisper transcript of an audio message, once transcribed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
}

/// A WhatsApp or locally defined chat label/tag.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct LabelRow {
    pub label_id: String,
    pub name: String,
    pub color: i32,
    pub source: String,
    pub updated_at: i64,
}

/// Statistics from a prune operation.
#[derive(Debug, Clone)]
pub struct PruneStats {
    pub sent_deleted: u32,
    pub inbound_deleted: u32,
}

impl Store {
    /// Open (or create) the database at `path` and initialize the schema.
    pub fn new(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).map_err(db_err)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -2000;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA fullfsync = ON;
             PRAGMA journal_size_limit = 67108864;
             PRAGMA mmap_size = 268435456;
             PRAGMA wal_autocheckpoint = 1000;
             PRAGMA auto_vacuum = INCREMENTAL;",
        )
        .map_err(db_err)?;
        conn.execute_batch(SCHEMA).map_err(db_err)?;
        let schema_version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(db_err)?;
        run_schema_migrations(&conn, schema_version)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            signal_path: signal_db_path(path),
            signal: Arc::new(OnceLock::new()),
        })
    }

    /// Run a blocking database operation on a dedicated thread.
    async fn run<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock();
            f(&guard)
        })
        .await
        .map_err(db_err)?
    }

    /// Create a hot backup of the database using SQLite's backup API.
    pub fn snapshot_db(&self, dest_path: &Path) -> Result<()> {
        let guard = self.conn.lock();
        let mut dest = Connection::open(dest_path).map_err(db_err)?;
        let backup = rusqlite::backup::Backup::new(&guard, &mut dest).map_err(db_err)?;
        backup
            .run_to_completion(100, std::time::Duration::from_millis(10), None)
            .map_err(db_err)?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Upstream Signal/device store (whatsapp-rust's SQLite backend)
    // -----------------------------------------------------------------------

    /// Path of the upstream Signal/device store file.
    pub fn signal_path(&self) -> &Path {
        &self.signal_path
    }

    /// Open the upstream Signal/device store (once) and return a handle to it.
    /// This is the backend handed to the WhatsApp client.
    pub async fn open_signal(&self) -> Result<SqliteStore> {
        if let Some(store) = self.signal.get() {
            return Ok(store.clone());
        }
        let url = self.signal_path.to_string_lossy().into_owned();
        let store = SqliteStore::open(&url).await.map_err(db_err)?;
        // A concurrent caller may have won the race; keep the first handle.
        let _ = self.signal.set(store);
        Ok(self.signal.get().expect("signal store just set").clone())
    }

    /// The upstream Signal/device store, if it has been opened.
    pub fn signal(&self) -> Option<&SqliteStore> {
        self.signal.get()
    }

    /// Forget the paired device after a logout: purge its Signal/device state and
    /// recreate it with fresh keys, so the next connection shows a QR code.
    /// Call it only when no client is running on the store.
    pub async fn clear_device(&self) -> Result<()> {
        let store = self.open_signal().await?;
        let database = store.database();
        if database
            .device_exists(store.device_id())
            .await
            .map_err(db_err)?
        {
            database
                .reset_device(store.device_id())
                .await
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// LID → phone number mapping learned by the WhatsApp client (bare LID user).
    pub async fn get_lid_mapping(&self, lid: &str) -> Result<Option<LidPnMappingEntry>> {
        match self.signal() {
            Some(s) => s.get_lid_mapping(lid).await.map_err(db_err),
            None => Ok(None),
        }
    }

    /// Phone number → LID mapping learned by the WhatsApp client (bare phone user).
    pub async fn get_pn_mapping(&self, phone: &str) -> Result<Option<LidPnMappingEntry>> {
        match self.signal() {
            Some(s) => s.get_pn_mapping(phone).await.map_err(db_err),
            None => Ok(None),
        }
    }

    // -----------------------------------------------------------------------
    // Outbound queue — persistent message queue (crash-safe)
    // -----------------------------------------------------------------------

    /// Mark an outbound message as successfully sent.
    /// Atomically mark a job as sent AND record its WA message ID in one write.
    /// Prevents the race where a receipt arrives between separate sent/wa_id updates.
    pub async fn mark_outbound_sent_with_id(
        &self,
        id: i64,
        wa_message_id: Option<&str>,
    ) -> Result<()> {
        let ts = now_secs();
        let wa = wa_message_id.map(|s| s.to_owned());
        self.run(move |c| {
            c.execute(
                "UPDATE outbound_queue SET status = 'sent', wa_message_id = COALESCE(?1, wa_message_id), updated_at = ?2 WHERE id = ?3",
                params![wa, ts, id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    /// Mark an outbound message as failed (increment retries).
    /// If retries >= max_retries, status becomes 'failed'; otherwise back to 'queued'
    /// with exponential backoff via `retry_after` (1s, 2s, 4s, 8s, ...).
    /// This prevents head-of-line blocking: newer messages flow while failed ones wait.
    pub async fn mark_outbound_failed(&self, id: i64, max_retries: i32) -> Result<()> {
        let ts = now_secs();
        self.run(move |c| {
            // Read current retry count to compute backoff
            let retries: i32 = c
                .query_row(
                    "SELECT retries FROM outbound_queue WHERE id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(db_err)?
                .unwrap_or(0);
            let backoff_secs = 1i64 << retries.min(6); // 1, 2, 4, 8, 16, 32, 64 max
            c.execute(
                "UPDATE outbound_queue SET
                    retries = retries + 1,
                    status = CASE WHEN retries + 1 >= ?1 THEN 'failed' ELSE 'queued' END,
                    retry_after = CASE WHEN retries + 1 >= ?1 THEN 0 ELSE ?4 END,
                    updated_at = ?2
                 WHERE id = ?3",
                params![max_retries, ts, id, ts + backoff_secs],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    /// Requeue messages stuck in 'inflight' for longer than the given threshold.
    /// This handles process crashes where inflight messages were never completed.
    pub async fn requeue_stale_inflight(&self, older_than_secs: i64) -> Result<u32> {
        let cutoff = now_secs() - older_than_secs;
        self.run(move |c| {
            let count = c
                .execute(
                    "UPDATE outbound_queue SET status = 'queued', updated_at = ?1
                     WHERE status = 'inflight' AND updated_at < ?2",
                    params![now_secs(), cutoff],
                )
                .map_err(db_err)?;
            u32::try_from(count).map_err(|_| {
                StoreError::Database(format!("requeue count {count} out of u32 range"))
            })
        })
        .await
    }

    /// Requeue a specific outbound message without incrementing retries.
    /// Used when the message can't be sent due to connection issues (not send failures).
    pub async fn requeue_outbound(&self, id: i64) -> Result<()> {
        self.run(move |c| {
            c.execute(
                "UPDATE outbound_queue SET status = 'queued', updated_at = ?1 WHERE id = ?2",
                params![now_secs(), id],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    /// Get the number of messages in queued or inflight status.
    pub async fn outbound_queue_depth(&self) -> Result<i64> {
        self.run(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM outbound_queue WHERE status IN ('queued', 'inflight')",
                [],
                |row| row.get(0),
            )
            .map_err(db_err)
        })
        .await
    }

    // -----------------------------------------------------------------------
    // Typed outbound job queue (v5+)
    // -----------------------------------------------------------------------

    /// Enqueue a typed outbound job. Returns the row ID (job_id).
    pub async fn enqueue_job(
        &self,
        jid: &str,
        op_kind: &str,
        payload_json: &str,
        payload_blob: Option<Vec<u8>>,
    ) -> Result<i64> {
        let j = jid.to_owned();
        let ok = op_kind.to_owned();
        let pj = payload_json.to_owned();
        let ts = now_secs();
        self.run(move |c| {
            c.execute(
                "INSERT INTO outbound_queue (jid, payload, op_kind, payload_json, payload_blob, status, retries, created_at, updated_at)
                 VALUES (?1, '', ?2, ?3, ?4, 'queued', 0, ?5, ?5)",
                params![j, ok, pj, payload_blob, ts],
            )
            .map_err(db_err)?;
            Ok(c.last_insert_rowid())
        })
        .await
    }

    /// Enqueue a typed outbound job scheduled for a future time. Returns the row ID.
    /// The job will not be claimed until `execute_at` (unix epoch seconds).
    pub async fn enqueue_job_at(
        &self,
        jid: &str,
        op_kind: &str,
        payload_json: &str,
        payload_blob: Option<Vec<u8>>,
        execute_at: i64,
    ) -> Result<i64> {
        let j = jid.to_owned();
        let ok = op_kind.to_owned();
        let pj = payload_json.to_owned();
        let ts = now_secs();
        self.run(move |c| {
            c.execute(
                "INSERT INTO outbound_queue (jid, payload, op_kind, payload_json, payload_blob, status, retries, retry_after, created_at, updated_at)
                 VALUES (?1, '', ?2, ?3, ?4, 'queued', 0, ?5, ?6, ?6)",
                params![j, ok, pj, payload_blob, execute_at, ts],
            )
            .map_err(db_err)?;
            Ok(c.last_insert_rowid())
        })
        .await
    }

    /// Atomically claim the next queued job for processing. Returns the full job row.
    pub async fn claim_next_job(&self) -> Result<Option<crate::outbound::OutboundJobRow>> {
        let ts = now_secs();
        self.run(move |c| {
            let tx = c.unchecked_transaction().map_err(db_err)?;
            let row = tx
                .query_row(
                    "SELECT id, jid, op_kind, payload_json, payload_blob, retries
                     FROM outbound_queue
                     WHERE status = 'queued' AND retry_after <= ?1
                     ORDER BY id LIMIT 1",
                    params![ts],
                    |row| {
                        Ok(crate::outbound::OutboundJobRow {
                            id: row.get(0)?,
                            jid: row.get(1)?,
                            op_kind: row.get(2)?,
                            payload_json: row.get(3)?,
                            payload_blob: row.get(4)?,
                            retries: row.get(5)?,
                        })
                    },
                )
                .optional()
                .map_err(db_err)?;
            if let Some(ref r) = row {
                tx.execute(
                    "UPDATE outbound_queue SET status = 'inflight', updated_at = ?1 WHERE id = ?2",
                    params![ts, r.id],
                )
                .map_err(db_err)?;
            }
            tx.commit().map_err(db_err)?;
            Ok(row)
        })
        .await
    }

    /// Update delivery status for a job identified by its WhatsApp message ID.
    pub async fn update_delivery_status(&self, wa_message_id: &str, status: &str) -> Result<()> {
        let wa = wa_message_id.to_owned();
        let st = status.to_owned();
        let ts = now_secs();
        self.run(move |c| {
            c.execute(
                "UPDATE outbound_queue SET delivery_status = ?1, updated_at = ?2 WHERE wa_message_id = ?3",
                params![st, ts, wa],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    // -----------------------------------------------------------------------
    // Inbound message history
    // -----------------------------------------------------------------------

    /// Insert an inbound message into the history table. Duplicates (by message_id) are ignored.
    pub async fn insert_inbound(
        &self,
        chat_jid: &str,
        sender_jid: &str,
        message_id: &str,
        content_kind: &str,
        body_text: Option<&str>,
        timestamp: i64,
        media_path: Option<&str>,
    ) -> Result<()> {
        let cj = chat_jid.to_owned();
        let sj = sender_jid.to_owned();
        let mid = message_id.to_owned();
        let ck = content_kind.to_owned();
        let bt = body_text.map(|s| s.to_owned());
        let mp = media_path.map(|s| s.to_owned());
        let ts = now_secs();
        self.run(move |c| {
            c.execute(
                "INSERT OR IGNORE INTO inbound_messages (chat_jid, sender_jid, message_id, content_kind, body_text, timestamp, media_path, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![cj, sj, mid, ck, bt, timestamp, mp, ts],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    /// Search inbound message history. Returns recent messages matching filters.
    pub async fn search_inbound(
        &self,
        chat_jid: Option<&str>,
        query: Option<&str>,
        limit: i64,
        before_ts: Option<i64>,
    ) -> Result<Vec<InboundRow>> {
        let cj = chat_jid.map(|s| s.to_owned());
        let q = query.map(|s| {
            format!(
                "%{}%",
                s.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
        });
        let before = before_ts.unwrap_or(i64::MAX);
        self.run(move |c| {
            let mut sql = String::from(
                "SELECT id, chat_jid, sender_jid, message_id, content_kind, body_text, timestamp, media_path, transcript
                 FROM inbound_messages WHERE timestamp < ?1"
            );
            let mut params_vec: Vec<Box<dyn rusqlite::types::ToSql>> = vec![Box::new(before)];
            if let Some(ref jid) = cj {
                sql.push_str(&format!(" AND chat_jid = ?{}", params_vec.len() + 1));
                params_vec.push(Box::new(jid.clone()));
            }
            if let Some(ref search) = q {
                let n = params_vec.len() + 1;
                sql.push_str(&format!(" AND (body_text LIKE ?{n} ESCAPE '\\' OR transcript LIKE ?{n} ESCAPE '\\')"));
                params_vec.push(Box::new(search.clone()));
            }
            sql.push_str(&format!(" ORDER BY timestamp DESC LIMIT ?{}", params_vec.len() + 1));
            params_vec.push(Box::new(limit));

            let params_refs: Vec<&dyn rusqlite::types::ToSql> = params_vec.iter().map(|p| p.as_ref()).collect();
            let mut stmt = c.prepare(&sql).map_err(db_err)?;
            let rows = stmt.query_map(params_refs.as_slice(), |row| {
                Ok(InboundRow {
                    id: row.get(0)?,
                    chat_jid: row.get(1)?,
                    sender_jid: row.get(2)?,
                    message_id: row.get(3)?,
                    content_kind: row.get(4)?,
                    body_text: row.get(5)?,
                    timestamp: row.get(6)?,
                    media_path: row.get(7)?,
                    transcript: row.get(8)?,
                })
            }).map_err(db_err)?;
            rows.collect::<std::result::Result<Vec<_>, _>>().map_err(db_err)
        })
        .await
    }

    /// Store the Whisper transcript of an inbound audio message. Returns `false` if the
    /// message is not in the history table.
    pub async fn set_inbound_transcript(&self, message_id: &str, transcript: &str) -> Result<bool> {
        let mid = message_id.to_owned();
        let text = transcript.to_owned();
        self.run(move |c| {
            let n = c
                .execute(
                    "UPDATE inbound_messages SET transcript = ?2 WHERE message_id = ?1",
                    params![mid, text],
                )
                .map_err(db_err)?;
            Ok(n > 0)
        })
        .await
    }

    /// Chat JID of a message in the history table, if it is there.
    pub async fn inbound_chat_jid(&self, message_id: &str) -> Result<Option<String>> {
        let mid = message_id.to_owned();
        self.run(move |c| {
            c.query_row(
                "SELECT chat_jid FROM inbound_messages WHERE message_id = ?1",
                params![mid],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)
        })
        .await
    }

    /// Delete all inbound messages for a chat (e.g. when the chat is deleted).
    pub async fn delete_inbound_chat(&self, chat_jid: &str) -> Result<u32> {
        let jid = chat_jid.to_owned();
        self.run(move |c| {
            let n = c
                .execute(
                    "DELETE FROM inbound_messages WHERE chat_jid = ?1",
                    params![jid],
                )
                .map_err(db_err)? as u32;
            Ok(n)
        })
        .await
    }

    /// Delete a single inbound message by its message ID.
    pub async fn delete_inbound_message(&self, message_id: &str) -> Result<u32> {
        let mid = message_id.to_owned();
        self.run(move |c| {
            let n = c
                .execute(
                    "DELETE FROM inbound_messages WHERE message_id = ?1",
                    params![mid],
                )
                .map_err(db_err)? as u32;
            Ok(n)
        })
        .await
    }

    // -----------------------------------------------------------------------
    // Database pruning — prevent unbounded growth
    // -----------------------------------------------------------------------

    /// Prune old data from the database. Returns counts of deleted rows.
    pub async fn prune_old_data(
        &self,
        sent_retention_secs: i64,
        inbound_retention_secs: i64,
    ) -> Result<PruneStats> {
        let sent_cutoff = now_secs() - sent_retention_secs;
        let inbound_cutoff = now_secs() - inbound_retention_secs;
        self.run(move |c| {
            let tx = c.unchecked_transaction().map_err(db_err)?;

            // 1. Delete completed outbound messages older than retention period
            let sent_deleted = tx
                .execute(
                    "DELETE FROM outbound_queue WHERE status IN ('sent', 'failed') AND updated_at < ?1",
                    params![sent_cutoff],
                )
                .map_err(db_err)? as u32;

            // 2. Delete old inbound history
            let inbound_deleted = tx
                .execute(
                    "DELETE FROM inbound_messages WHERE created_at < ?1",
                    params![inbound_cutoff],
                )
                .map_err(db_err)? as u32;

            tx.commit().map_err(db_err)?;

            // 3. Reclaim disk space progressively (no-op if auto_vacuum != INCREMENTAL)
            let _ = c.execute_batch("PRAGMA incremental_vacuum(500);");

            Ok(PruneStats { sent_deleted, inbound_deleted })
        })
        .await
    }

    // -----------------------------------------------------------------------
    // Backup — timestamped snapshots with rotation
    // -----------------------------------------------------------------------

    /// Create a timestamped backup in `backup_dir`, keeping at most `max_backups`.
    /// Returns the path to the new backup file.
    pub fn perform_backup(&self, backup_dir: &Path, max_backups: usize) -> Result<PathBuf> {
        // Ensure backup directory exists
        std::fs::create_dir_all(backup_dir)
            .map_err(|e| StoreError::Database(format!("create backup dir: {e}")))?;
        secure_backup_permissions(backup_dir)?;

        // Generate timestamped filename
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let filename = format!("whatsapp_backup_{ts}.db");
        let dest_path = backup_dir.join(&filename);

        // Perform the hot backup
        self.snapshot_db(&dest_path)?;
        secure_backup_permissions(&dest_path)?;

        // The upstream Signal/device store (keys and sessions) lives in its own file.
        if self.signal_path.exists() {
            let signal_dest = backup_dir.join(format!("whatsapp_signal_backup_{ts}.db"));
            self.snapshot_signal_db(&signal_dest)?;
            secure_backup_permissions(&signal_dest)?;
        }

        rotate_backups(backup_dir, "whatsapp_backup_", max_backups);
        rotate_backups(backup_dir, "whatsapp_signal_backup_", max_backups);

        Ok(dest_path)
    }

    /// Hot backup of the upstream Signal/device store file (SQLite backup API on
    /// a separate read-only connection; safe while the client writes to it).
    pub fn snapshot_signal_db(&self, dest_path: &Path) -> Result<()> {
        let src = Connection::open_with_flags(
            &self.signal_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(db_err)?;
        src.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(db_err)?;
        let mut dest = Connection::open(dest_path).map_err(db_err)?;
        let backup = rusqlite::backup::Backup::new(&src, &mut dest).map_err(db_err)?;
        backup
            .run_to_completion(100, std::time::Duration::from_millis(10), None)
            .map_err(db_err)?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Poll key storage
    // -----------------------------------------------------------------------

    /// Store a poll's encryption key and option names for later vote decryption.
    pub async fn store_poll_key(
        &self,
        chat_jid: &str,
        poll_id: &str,
        enc_key: &[u8],
        options: &[String],
    ) -> Result<()> {
        let chat_jid = chat_jid.to_string();
        let poll_id = poll_id.to_string();
        let enc_key = enc_key.to_vec();
        let options_json = serde_json::to_string(options)
            .map_err(|e| StoreError::Serialization(format!("poll options: {e}")))?;
        self.run(move |c| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            c.execute(
                "INSERT OR REPLACE INTO poll_keys (chat_jid, poll_id, enc_key, options_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![chat_jid, poll_id, enc_key, options_json, now],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    /// Retrieve a poll's encryption key and option names.
    pub async fn get_poll_key(
        &self,
        chat_jid: &str,
        poll_id: &str,
    ) -> Result<Option<(Vec<u8>, Vec<String>)>> {
        let chat_jid = chat_jid.to_string();
        let poll_id = poll_id.to_string();
        self.run(move |c| {
            let result: Option<(Vec<u8>, String)> = c
                .query_row(
                    "SELECT enc_key, options_json FROM poll_keys WHERE chat_jid = ?1 AND poll_id = ?2",
                    params![chat_jid, poll_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(db_err)?;
            match result {
                Some((enc_key, options_json)) => {
                    let options: Vec<String> = serde_json::from_str(&options_json)
                        .map_err(|e| StoreError::Serialization(format!("poll options: {e}")))?;
                    Ok(Some((enc_key, options)))
                }
                None => Ok(None),
            }
        })
        .await
    }

    // -----------------------------------------------------------------------
    // Labels / Tags storage
    // -----------------------------------------------------------------------

    /// Insert or update a WhatsApp or local label definition.
    pub async fn upsert_label(
        &self,
        label_id: &str,
        name: &str,
        color: i32,
        source: &str,
    ) -> Result<LabelRow> {
        let lid = label_id.to_owned();
        let nm = name.to_owned();
        let src = source.to_owned();
        let ts = now_secs();
        self.run(move |c| {
            c.execute(
                "INSERT INTO whatsapp_labels (label_id, name, color, source, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(label_id) DO UPDATE SET
                    name = excluded.name,
                    color = excluded.color,
                    source = excluded.source,
                    updated_at = excluded.updated_at",
                params![lid, nm, color, src, ts],
            )
            .map_err(db_err)?;
            Ok(LabelRow {
                label_id: lid,
                name: nm,
                color,
                source: src,
                updated_at: ts,
            })
        })
        .await
    }

    /// Delete a label definition and all of its chat associations.
    pub async fn delete_label(&self, label_id: &str) -> Result<()> {
        let lid = label_id.to_owned();
        self.run(move |c| {
            c.execute("DELETE FROM chat_labels WHERE label_id = ?1", params![lid])
                .map_err(db_err)?;
            c.execute(
                "DELETE FROM whatsapp_labels WHERE label_id = ?1",
                params![lid],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    /// Associate or disassociate a label with a chat JID.
    pub async fn set_chat_label(
        &self,
        chat_jid: &str,
        label_id: &str,
        labeled: bool,
    ) -> Result<()> {
        let jid = chat_jid.to_owned();
        let lid = label_id.to_owned();
        let ts = now_secs();
        self.run(move |c| {
            if labeled {
                c.execute(
                    "INSERT OR IGNORE INTO whatsapp_labels (label_id, name, color, source, updated_at)
                     VALUES (?1, ?2, 0, 'whatsapp', ?3)",
                    params![lid, lid, ts],
                )
                .map_err(db_err)?;
                c.execute(
                    "INSERT OR REPLACE INTO chat_labels (chat_jid, label_id, assigned_at)
                     VALUES (?1, ?2, ?3)",
                    params![jid, lid, ts],
                )
                .map_err(db_err)?;
            } else {
                c.execute(
                    "DELETE FROM chat_labels WHERE chat_jid = ?1 AND label_id = ?2",
                    params![jid, lid],
                )
                .map_err(db_err)?;
            }
            Ok(())
        })
        .await
    }

    /// Get all labels currently assigned to a chat.
    pub async fn get_chat_labels(&self, chat_jid: &str) -> Result<Vec<LabelRow>> {
        let jid = chat_jid.to_owned();
        self.run(move |c| get_chat_labels_sync(c, &jid)).await
    }

    /// List all known labels (WhatsApp synced + local).
    pub async fn list_all_labels(&self) -> Result<Vec<LabelRow>> {
        self.run(|c| {
            let mut stmt = c
                .prepare(
                    "SELECT label_id, name, color, source, updated_at
                     FROM whatsapp_labels
                     ORDER BY name ASC",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(LabelRow {
                        label_id: r.get(0)?,
                        name: r.get(1)?,
                        color: r.get(2)?,
                        source: r.get(3)?,
                        updated_at: r.get(4)?,
                    })
                })
                .map_err(db_err)?;
            rows.collect::<std::result::Result<Vec<_>, _>>()
                .map_err(db_err)
        })
        .await
    }
}

fn get_chat_labels_sync(conn: &Connection, chat_jid: &str) -> Result<Vec<LabelRow>> {
    let mut stmt = conn
        .prepare(
            "SELECT l.label_id, l.name, l.color, l.source, l.updated_at
             FROM chat_labels cl
             JOIN whatsapp_labels l ON l.label_id = cl.label_id
             WHERE cl.chat_jid = ?1
             ORDER BY l.name ASC",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![chat_jid], |r| {
            Ok(LabelRow {
                label_id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                source: r.get(3)?,
                updated_at: r.get(4)?,
            })
        })
        .map_err(db_err)?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db_err)
}

fn run_schema_migrations(conn: &Connection, from_version: i64) -> Result<()> {
    if from_version > CURRENT_SCHEMA_VERSION {
        return Err(StoreError::Database(format!(
            "database schema version {from_version} is newer than supported {CURRENT_SCHEMA_VERSION}"
        )));
    }

    if from_version >= CURRENT_SCHEMA_VERSION {
        return Ok(());
    }

    // Run all migrations inside a single transaction — partial migrations
    // leave the DB in a consistent pre-migration state on failure.
    conn.execute_batch("BEGIN IMMEDIATE;").map_err(db_err)?;

    let result = (|| -> Result<()> {
        if from_version < 1 {
            // v0→v1: initial schema (tables created by SCHEMA execute_batch above).
        }

        if from_version < 2 {
            // v1→v2: outbound_queue table (idempotent — CREATE IF NOT EXISTS in SCHEMA).
        }

        if from_version < 3 {
            // v2→v3: add retry_after column for per-message exponential backoff.
            // Check if column already exists (fresh DBs have it in the initial schema).
            let has_col: bool = conn
                .prepare("SELECT COUNT(*) FROM pragma_table_info('outbound_queue') WHERE name='retry_after'")
                .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)))
                .unwrap_or(0)
                > 0;
            if !has_col {
                conn.execute_batch(
                    "ALTER TABLE outbound_queue ADD COLUMN retry_after INTEGER NOT NULL DEFAULT 0;",
                )
                .map_err(db_err)?;
            }
        }

        if from_version < 4 {
            // v3→v4: poll_keys table for decrypting incoming poll votes.
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS poll_keys (
                    chat_jid TEXT NOT NULL,
                    poll_id TEXT NOT NULL,
                    enc_key BLOB NOT NULL,
                    options_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    PRIMARY KEY (chat_jid, poll_id)
                );",
            )
            .map_err(db_err)?;
        }

        if from_version < 5 {
            // v4→v5: typed outbound job queue — add columns for op_kind, structured
            // payload, WA message ID tracking, and delivery status.
            let add_col = |col: &str, def: &str| -> std::result::Result<(), StoreError> {
                // Check if column exists first (fresh DBs already have it).
                let exists: bool = conn
                    .prepare(&format!(
                        "SELECT COUNT(*) FROM pragma_table_info('outbound_queue') WHERE name='{col}'"
                    ))
                    .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)))
                    .unwrap_or(0)
                    > 0;
                if !exists {
                    conn.execute_batch(&format!(
                        "ALTER TABLE outbound_queue ADD COLUMN {col} {def};"
                    ))
                    .map_err(db_err)?;
                }
                Ok(())
            };
            add_col("op_kind", "TEXT NOT NULL DEFAULT 'text'")?;
            add_col("payload_json", "TEXT NOT NULL DEFAULT '{}'")?;
            add_col("payload_blob", "BLOB")?;
            add_col("wa_message_id", "TEXT")?;
            add_col("delivery_status", "TEXT")?;
            add_col("last_error", "TEXT")?;

            // Migrate existing text rows: copy payload into payload_json
            conn.execute_batch(
                "UPDATE outbound_queue SET payload_json = json_object('text', payload)
                 WHERE op_kind = 'text' AND payload_json = '{}'
                 AND payload != '';",
            )
            .map_err(db_err)?;

            // Add better index for the typed queue
            conn.execute_batch(
                "CREATE INDEX IF NOT EXISTS idx_outbound_retry ON outbound_queue(status, retry_after, id);
                 CREATE INDEX IF NOT EXISTS idx_outbound_wa_id ON outbound_queue(wa_message_id);"
            ).map_err(db_err)?;
        }

        if from_version < 6 {
            // v5→v6: inbound message history for search and context
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS inbound_messages (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    chat_jid TEXT NOT NULL,
                    sender_jid TEXT NOT NULL,
                    message_id TEXT NOT NULL UNIQUE,
                    content_kind TEXT NOT NULL,
                    body_text TEXT,
    media_path TEXT,
                    timestamp INTEGER NOT NULL,
                    created_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_inbound_chat_ts ON inbound_messages(chat_jid, timestamp);
                CREATE INDEX IF NOT EXISTS idx_inbound_msg_id ON inbound_messages(message_id);"
            ).map_err(db_err)?;
        }

        // v6→v7 changed the Signal/device tables (wa-rs v0.5.0). Those are no
        // longer managed here (see v12), so there is nothing left to do.

        if from_version < 8 {
            let col_exists: bool = conn
                .prepare("SELECT COUNT(*) FROM pragma_table_info('inbound_messages') WHERE name='media_path'")
                .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)))
                .unwrap_or(0) > 0;
            if !col_exists {
                conn.execute_batch("ALTER TABLE inbound_messages ADD COLUMN media_path TEXT;")
                    .map_err(db_err)?;
            }
        }

        if from_version < 9 {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS whatsapp_labels (
                    label_id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    color INTEGER NOT NULL DEFAULT 0,
                    source TEXT NOT NULL DEFAULT 'whatsapp',
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS chat_labels (
                    chat_jid TEXT NOT NULL,
                    label_id TEXT NOT NULL,
                    assigned_at INTEGER NOT NULL,
                    PRIMARY KEY (chat_jid, label_id)
                );
                CREATE INDEX IF NOT EXISTS idx_chat_labels_jid ON chat_labels(chat_jid);",
            )
            .map_err(db_err)?;
        }

        if from_version < 10 {
            // v10: AI triage moved out of the bridge into whatsrust-pilot (own database).
            conn.execute_batch(
                "DROP INDEX IF EXISTS idx_chat_triage_updated;
                 DROP TABLE IF EXISTS chat_triage;",
            )
            .map_err(db_err)?;
        }

        if from_version < 11 {
            // v11: Whisper transcripts of inbound audio.
            let col_exists: bool = conn
                .prepare("SELECT COUNT(*) FROM pragma_table_info('inbound_messages') WHERE name='transcript'")
                .and_then(|mut s| s.query_row([], |r| r.get::<_, i64>(0)))
                .unwrap_or(0) > 0;
            if !col_exists {
                conn.execute_batch("ALTER TABLE inbound_messages ADD COLUMN transcript TEXT;")
                    .map_err(db_err)?;
            }
        }

        // v12: the Signal Protocol and device state moved to upstream whatsapp-rust's own
        // SQLite store, in a separate file (`<name>.signal.db`, see `signal_db_path`); the
        // device is paired again. The old tables (device, identities, sessions, prekeys,
        // signed_prekeys, sender_keys, app_state_*, sender_key_devices, sent_messages,
        // lid_pn_mapping, base_keys, device_registry, tc_tokens) are left untouched in
        // databases that have them and are no longer read; new databases do not create them.

        conn.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)
            .map_err(db_err)?;
        Ok(())
    })();

    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT;").map_err(db_err)?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

/// Keep at most `max` files in `dir` whose names start with `prefix` and end
/// with `.db`, deleting the oldest (names carry a sortable timestamp).
fn rotate_backups(dir: &Path, prefix: &str, max: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut backups: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(prefix) && n.ends_with(".db"))
                .unwrap_or(false)
        })
        .collect();
    backups.sort();
    while backups.len() > max {
        let oldest = backups.remove(0);
        let _ = std::fs::remove_file(oldest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_test_dir(name: &str) -> PathBuf {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("whatsrust-{name}-{ts}"))
    }

    #[tokio::test]
    async fn test_inbound_transcript_is_stored_and_searchable() {
        let root = unique_test_dir("transcript");
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::new(&root.join("whatsapp.db")).unwrap();
        store
            .insert_inbound(
                "c@s.whatsapp.net",
                "c@s.whatsapp.net",
                "V1",
                "audio",
                Some("[voice 12s]"),
                100,
                Some("d/V1.ogg"),
            )
            .await
            .unwrap();

        assert_eq!(
            store.inbound_chat_jid("V1").await.unwrap().as_deref(),
            Some("c@s.whatsapp.net")
        );
        assert!(store
            .set_inbound_transcript("V1", "as provas são dia 15")
            .await
            .unwrap());
        assert!(!store.set_inbound_transcript("missing", "x").await.unwrap());

        let rows = store
            .search_inbound(None, Some("provas"), 10, None)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].transcript.as_deref(), Some("as provas são dia 15"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_signal_db_path_is_next_to_the_db() {
        let p = signal_db_path(Path::new("/data/whatsapp.db"));
        assert_eq!(p, Path::new("/data/whatsapp.signal.db"));
        let p = signal_db_path(Path::new("bridge.db"));
        assert_eq!(p, Path::new("bridge.signal.db"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_signal_store_opens_resets_and_is_backed_up() {
        let root = unique_test_dir("signal");
        std::fs::create_dir_all(&root).unwrap();
        let store = Store::new(&root.join("whatsapp.db")).unwrap();
        assert!(store.signal().is_none());
        // No mapping is known before the Signal store is open, or on a new one.
        assert!(store
            .get_lid_mapping("100000000000001")
            .await
            .unwrap()
            .is_none());

        store.open_signal().await.unwrap();
        assert!(store.signal_path().exists());
        assert!(store
            .get_pn_mapping("5511999999999")
            .await
            .unwrap()
            .is_none());
        // Resetting a store that was never paired is a no-op, not an error.
        store.clear_device().await.unwrap();

        let backup_dir = root.join("backups");
        store.perform_backup(&backup_dir, 3).unwrap();
        let names: Vec<String> = std::fs::read_dir(&backup_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().any(|n| n.starts_with("whatsapp_backup_")),
            "{names:?}"
        );
        assert!(
            names
                .iter()
                .any(|n| n.starts_with("whatsapp_signal_backup_")),
            "{names:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_rotate_backups_keeps_newest() {
        let root = unique_test_dir("rotate");
        std::fs::create_dir_all(&root).unwrap();
        for ts in [1, 2, 3, 4] {
            std::fs::write(root.join(format!("whatsapp_backup_{ts}.db")), b"x").unwrap();
            std::fs::write(root.join(format!("whatsapp_signal_backup_{ts}.db")), b"x").unwrap();
        }
        rotate_backups(&root, "whatsapp_backup_", 2);
        assert!(!root.join("whatsapp_backup_1.db").exists());
        assert!(!root.join("whatsapp_backup_2.db").exists());
        assert!(root.join("whatsapp_backup_4.db").exists());
        // Other prefixes are left alone.
        assert!(root.join("whatsapp_signal_backup_1.db").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_perform_backup_creates_backup_file() {
        let root = unique_test_dir("backup");
        let db_path = root.join("whatsapp.db");
        let backup_dir = root.join("backups");
        std::fs::create_dir_all(&root).unwrap();

        let store = Store::new(&db_path).unwrap();
        let backup_path = store.perform_backup(&backup_dir, 3).unwrap();

        assert!(backup_path.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn test_labels_crud() {
        let root = unique_test_dir("labels-crud");
        let db_path = root.join("whatsapp.db");
        std::fs::create_dir_all(&root).unwrap();

        let store = Store::new(&db_path).unwrap();

        let lbl = store
            .upsert_label("lbl_1", "Work", 2, "whatsapp")
            .await
            .unwrap();
        assert_eq!(lbl.name, "Work");
        assert_eq!(lbl.color, 2);

        store
            .set_chat_label("5511999999999@s.whatsapp.net", "lbl_1", true)
            .await
            .unwrap();

        let chat_labels = store
            .get_chat_labels("5511999999999@s.whatsapp.net")
            .await
            .unwrap();
        assert_eq!(chat_labels.len(), 1);
        assert_eq!(chat_labels[0].name, "Work");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn test_perform_backup_hardens_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let root = unique_test_dir("backup-perms");
        let db_path = root.join("whatsapp.db");
        let backup_dir = root.join("backups");
        std::fs::create_dir_all(&root).unwrap();

        let store = Store::new(&db_path).unwrap();
        let backup_path = store.perform_backup(&backup_dir, 3).unwrap();

        let dir_mode = std::fs::metadata(&backup_dir).unwrap().permissions().mode() & 0o777;
        let file_mode = std::fs::metadata(&backup_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);

        let _ = std::fs::remove_dir_all(&root);
    }
}
