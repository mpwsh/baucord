//! The `SQLite` side of persistence: opening, migrating, the handful of
//! statements the persistence thread runs, and the offline operations
//! (`backup`, `check`) the CLI runs against a database file.
//!
//! Everything here is called from the persistence thread or from a CLI
//! subcommand — never from the relay tick (spec §0, rule 1).

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use log::{info, warn};
use protocol::permissions::BUILTIN_ROLES;
use protocol::UserId;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use super::{
    AuditRow, BlobRecord, ConvKey, MessageRow, PersistError, ProgressDelta, ReportRow,
    ReportedMessage, TelemetryEventRow, TelemetryRow,
};
use crate::clock::WallMs;
use crate::policy::{
    BlobMeta, InviteRecord, KeyRecord, Policy, Restriction, RestrictionKind, RoleRecord,
    UserChannelRecord, UserRecord,
};

/// The general chat is conversation 1 (spec §6).
pub const GENERAL_CONV: u64 = 1;

/// Forward-only migrations; index + 1 is the schema version they
/// produce. A database newer than this list refuses to open. A file
/// any build has run is never edited: that build's databases are past
/// it. What it missed is a new one.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_foundation.sql"),
    include_str!("migrations/0002_message_edits.sql"),
    include_str!("migrations/0003_role_style.sql"),
    include_str!("migrations/0004_safety.sql"),
    include_str!("migrations/0005_message_counter.sql"),
    include_str!("migrations/0006_file_references.sql"),
    include_str!("migrations/0007_drop_unused.sql"),
    include_str!("migrations/0008_recordings.sql"),
    include_str!("migrations/0009_transcripts.sql"),
    include_str!("migrations/0010_repairs.sql"),
];

/// The schema version this build produces.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

/// Tables `check` counts, in the order they are printed.
const COUNTED_TABLES: &[&str] = &[
    "users",
    "user_keys",
    "roles",
    "invites",
    "restrictions",
    "channels",
    "messages",
    "blobs",
    "audit",
    "user_progress",
    "telemetry_samples",
    "telemetry_events",
    "blocks",
    "reports",
];

/// Wait this long on a locked database (a CLI command mid-backup)
/// before giving up on a statement.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Retention windows, in days. Zero keeps rows forever.
#[derive(Debug, Clone, Copy)]
pub struct Retention {
    pub history_days: u32,
    pub telemetry_days: u32,
    /// Unreferenced blobs older than this go (spec §7).
    pub file_days: u32,
    /// Recordings older than this go, file and all (1.5); 0 keeps them.
    pub recording_days: u32,
}

/// What one retention pass did ([`Sqlite::prune_with_files`]).
#[derive(Debug, Default)]
pub struct Pruned {
    /// Rows removed, files included.
    pub removed: u64,
    /// Messages older than this left the store, when history has a
    /// window: the tick's replay ring drops them too.
    pub history_cutoff: Option<WallMs>,
    /// File references the pruned messages held, per file — already
    /// taken off the stored counts; the tick takes them off its own.
    pub released: Vec<([u8; 32], u32)>,
    /// Files deleted. The tick keeps an unreferenced file's metadata
    /// to answer a re-announce with "already here", which for a
    /// deleted file left the poster's picture missing for good: it forgets these.
    pub files: Vec<[u8; 32]>,
}

/// The transaction of one store operation — or nothing, when a
/// group's is already open ([`Sqlite::begin`]): that one covers the
/// operation, and `SQLite` has no transactions inside transactions. So
/// every operation here can sit in a group. Dropped without
/// [`Scope::commit`], its own transaction rolls back.
struct Scope<'a> {
    conn: &'a Connection,
    /// This scope opened the transaction, and still has to end it.
    open: bool,
}

impl Scope<'_> {
    fn commit(mut self) -> Result<(), rusqlite::Error> {
        if self.open {
            self.open = false;
            self.conn.execute_batch("COMMIT")?;
        }
        Ok(())
    }
}

impl Drop for Scope<'_> {
    fn drop(&mut self) {
        if self.open {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

impl std::ops::Deref for Scope<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.conn
    }
}

/// An open database and the connection-local `data_version` used to
/// notice other processes writing to it.
pub struct Sqlite {
    conn: Connection,
    data_version: i64,
    /// Where blob bytes live: `blobs/` next to the database (spec §2),
    /// a per-process temp dir for an in-memory database.
    blobs: PathBuf,
    /// Where recordings are spooled while they run (1.5): `recordings/`
    /// beside `blobs/`.
    spool: PathBuf,
    /// Opened with `SQLITE_OPEN_READ_ONLY` ([`Sqlite::open_read_only`]):
    /// no checkpoint on close.
    read_only: bool,
    /// Declared after `conn`, so it runs once the connection is closed.
    _tidy: Option<WalTidy>,
}

/// Removes the `-wal` and `-shm` a read-only connection leaves behind
/// on a stopped server: it cannot delete them itself, and `db prune` and
/// `restore` take a `-wal` file for a running server. A read-write
/// connection that reads once and closes last makes `SQLite` remove
/// them; while a server holds the file it is not last, and nothing is
/// written either way.
struct WalTidy {
    db_path: PathBuf,
}

impl Drop for WalTidy {
    fn drop(&mut self) {
        // A running server's log usually holds frames; an empty one is
        // what a read-only open of a closed database creates.
        if !fs::metadata(sidecar(&self.db_path, "-wal")).is_ok_and(|m| m.len() == 0) {
            return;
        }
        if let Ok(conn) = Connection::open(&self.db_path) {
            let _ = conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            });
            let _ = conn.close();
        }
    }
}

/// What `prune_recordings` let go of: the blobs whose last reference
/// went (released), and those deleted with them (gone).
pub type PrunedRecordings = (Vec<[u8; 32]>, Vec<[u8; 32]>);

impl Sqlite {
    /// Open (creating if needed), apply pending migrations, re-sync the
    /// built-in roles, and return the store with the message-id
    /// watermark to rebase the in-memory counter on.
    ///
    /// # Errors
    /// I/O or `SQLite` failure, or a database newer than this build.
    pub fn open(path: &Path) -> Result<(Self, u64), PersistError> {
        if !is_memory_path(path)
            && let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            fs::create_dir_all(dir).map_err(|e| PersistError::Io(dir.to_path_buf(), e))?;
        }
        let mut conn = connect(path)?;
        migrate(&mut conn)?;
        sync_builtin_roles(&conn)?;
        // The statements that run for every message, sample, login and
        // audit line are prepared once and kept; room
        // for all of them, with some to spare.
        conn.set_prepared_statement_cache_capacity(32);
        // The counter row, not MAX(msg_id) of what is still stored: the
        // retention prune can empty the table, and ids must never be
        // handed out twice. The messages are consulted
        // too, should the two ever disagree.
        let watermark: i64 = conn.query_row(
            "SELECT MAX(
                 COALESCE((SELECT value FROM counters WHERE name = 'msg_id'), 0),
                 COALESCE((SELECT MAX(msg_id) FROM messages), 0))",
            [],
            |row| row.get(0),
        )?;
        let next_message_id = u64::try_from(watermark).unwrap_or(0).saturating_add(1);
        let data_version = read_data_version(&conn)?;
        info!(
            "Database {} open (schema {SCHEMA_VERSION}, next message id {next_message_id})",
            path.display()
        );
        let blobs = if is_memory_path(path) {
            std::env::temp_dir().join(format!("baucord-blobs-{}", std::process::id()))
        } else {
            blobs_dir(path)
        };
        Ok((
            Self {
                conn,
                data_version,
                spool: spool_dir(&blobs),
                blobs,
                read_only: false,
                _tidy: None,
            },
            next_message_id,
        ))
    }

    /// Open an existing database for one of the CLI's writes: no
    /// migration, no built-in role sync. The file may be a running
    /// server's, and that server may be older than this build (an
    /// update that swapped the program under it): migrated here, its
    /// next start refuses it. An older schema is refused instead.
    ///
    /// # Errors
    /// `SQLite` failure, or a database this build's server has not
    /// migrated, or a newer one.
    fn open_current(path: &Path) -> Result<Self, PersistError> {
        // Through a read-only look, so that a refusal writes nothing.
        if read_only_at_this_schema(path)?.is_none() {
            return Ok(Self::open(path)?.0);
        }
        let conn = connect(path)?;
        let data_version = read_data_version(&conn)?;
        Ok(Self {
            conn,
            data_version,
            blobs: blobs_dir(path),
            spool: spool_dir(&blobs_dir(path)),
            read_only: false,
            _tidy: None,
        })
    }

    /// Open an existing database for reading only: no migration, no
    /// built-in role sync, no checkpoint on close. The CLI's listings
    /// use it, so a running server's `data_version` poll sees nothing:
    /// `server user list` used to reload every table and message every
    /// client. A database older than this build is
    /// refused, as in [`Sqlite::open_current`].
    ///
    /// # Errors
    /// `SQLite` failure, or a database this build's server has not
    /// migrated, or a newer one.
    pub fn open_read_only(path: &Path) -> Result<Self, PersistError> {
        let Some((conn, tidy)) = read_only_at_this_schema(path)? else {
            return Ok(Self::open(path)?.0);
        };
        let data_version = read_data_version(&conn)?;
        Ok(Self {
            conn,
            data_version,
            blobs: blobs_dir(path),
            spool: spool_dir(&blobs_dir(path)),
            read_only: true,
            _tidy: Some(tidy),
        })
    }

    // ── Profiles and blobs (spec §7) ─────────────────────────────────

    /// Write a user's profile columns.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn set_profile(
        &self,
        user_id: &[u8; 32],
        profile: &protocol::Profile,
        ts: WallMs,
    ) -> Result<(), rusqlite::Error> {
        let style: i64 = match profile.name_style {
            protocol::NameStyle::Normal => 0,
            protocol::NameStyle::Bold => 1,
            protocol::NameStyle::Italic => 2,
        };
        self.conn.execute(
            "UPDATE users SET name_color = ?2, name_style = ?3, avatar_blob = ?4,
                              profile_updated_at = ?5
             WHERE user_id = ?1",
            params![
                user_id,
                profile.name_color.map(i64::from),
                style,
                profile.avatar,
                ordered(ts)
            ],
        )?;
        Ok(())
    }

    /// Store a blob: bytes under `blobs/<hex>`, a row in `blobs`. A
    /// known hash only refreshes the row.
    ///
    /// # Errors
    /// I/O on the blob file, or `SQLite` failure.
    pub fn store_blob(&self, blob: &BlobRecord) -> Result<(), PersistError> {
        fs::create_dir_all(&self.blobs).map_err(|e| PersistError::Io(self.blobs.clone(), e))?;
        let path = self.blobs.join(hex(&blob.blob_id));
        if !path.exists() {
            let tmp = path.with_extension("part");
            fs::write(&tmp, &blob.bytes).map_err(|e| PersistError::Io(tmp.clone(), e))?;
            fs::rename(&tmp, &path).map_err(|e| PersistError::Io(path.clone(), e))?;
        }
        self.conn.execute(
            "INSERT INTO blobs
                 (blob_id, mime, size, name, created_by, created_at, refs)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)
             ON CONFLICT(blob_id) DO NOTHING",
            params![
                blob.blob_id,
                blob.mime,
                i64::from(blob.size),
                blob.name,
                blob.created_by,
                ordered(blob.created_at)
            ],
        )?;
        Ok(())
    }

    /// Remove a blob: its row and its bytes (a missing file is fine).
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn delete_blob(&self, blob_id: &[u8; 32]) -> Result<(), rusqlite::Error> {
        self.conn
            .execute("DELETE FROM blobs WHERE blob_id = ?1", params![blob_id])?;
        let path = self.blobs.join(hex(blob_id));
        if let Err(e) = fs::remove_file(&path)
            && e.kind() != io::ErrorKind::NotFound
        {
            warn!("blob file {} not removed: {e}", path.display());
        }
        Ok(())
    }

    /// Set a blob's reference count: the profiles and messages
    /// pointing at it, as the tick counts them.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn set_blob_refs(&self, blob_id: &[u8; 32], refs: u32) -> Result<(), rusqlite::Error> {
        self.conn
            .prepare_cached("UPDATE blobs SET refs = ?2 WHERE blob_id = ?1")?
            .execute(params![blob_id, i64::from(refs)])?;
        Ok(())
    }

    /// Count every file's references again from what points at it now
    /// — messages that were not deleted, and avatars — and write the
    /// counts that were off. Returns how many were.
    ///
    /// The tick keeps the counts as it goes, and they can drift from
    /// the rows: a write dropped by a full queue, a crash between a
    /// message and its count. A count too high keeps a file past its
    /// retention for good; too low lets one in use be deleted. Only
    /// for a database nothing else is writing to — at startup, before
    /// the policy is loaded — since the tick holds the counts in memory
    /// from then on.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn recount_blob_refs(&self) -> Result<usize, rusqlite::Error> {
        let off: Vec<([u8; 32], i64)> = {
            let mut stmt = self.conn.prepare(
                "SELECT blob_id, live FROM (
                     SELECT b.blob_id AS blob_id, b.refs AS refs,
                            (SELECT COUNT(*) FROM messages m
                             WHERE m.blob_id = b.blob_id AND m.deleted_at IS NULL)
                          + (SELECT COUNT(*) FROM users u
                             WHERE u.avatar_blob = b.blob_id)
                          + (SELECT COUNT(*) FROM recordings r
                             WHERE r.blob_id = b.blob_id)
                          + (SELECT COUNT(*) FROM recording_files f
                             WHERE f.blob_id = b.blob_id) AS live
                     FROM blobs b)
                 WHERE refs != live",
            )?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        for (blob, live) in &off {
            self.conn.execute(
                "UPDATE blobs SET refs = ?2 WHERE blob_id = ?1",
                params![blob, live],
            )?;
        }
        Ok(off.len())
    }

    /// The live rows pointing at one blob, as [`Self::recount_blob_refs`]
    /// counts them.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn count_blob_refs(&self, blob_id: &[u8; 32]) -> Result<u32, rusqlite::Error> {
        self.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM messages
                     WHERE blob_id = ?1 AND deleted_at IS NULL)
                  + (SELECT COUNT(*) FROM users WHERE avatar_blob = ?1)
                  + (SELECT COUNT(*) FROM recordings WHERE blob_id = ?1)
                  + (SELECT COUNT(*) FROM recording_files WHERE blob_id = ?1)",
            params![blob_id],
            |r| r.get(0),
        )
    }

    /// A blob's bytes from disk, verified against its hash; `None`
    /// when the file is missing or corrupt.
    #[must_use]
    pub fn read_blob(&self, blob_id: &[u8; 32]) -> Option<Vec<u8>> {
        let path = self.blobs.join(hex(blob_id));
        let bytes = fs::read(&path).ok()?;
        let digest = transport::sha256::digest(&bytes);
        if digest != *blob_id {
            warn!("blob {} on disk does not match its hash", path.display());
            return None;
        }
        Some(bytes)
    }

    fn load_blobs(&self, policy: &mut Policy) -> Result<(), rusqlite::Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT blob_id, mime, size, name, created_by, created_at, refs FROM blobs")?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, [u8; 32]>(0)?,
                BlobMeta {
                    mime: r.get(1)?,
                    size: u32::try_from(r.get::<_, i64>(2)?).unwrap_or(u32::MAX),
                    name: r.get(3)?,
                    created_by: r.get(4)?,
                    created_at: unordered(r.get(5)?),
                    refs: u32::try_from(r.get::<_, i64>(6)?).unwrap_or(0),
                },
            ))
        })? {
            let (id, meta) = row?;
            policy.blobs.insert(id, meta);
        }
        Ok(())
    }

    /// Insert one general-chat (or DM) message. A duplicate id is
    /// ignored: the tick's counter is the authority.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn insert_message(&self, m: &MessageRow) -> Result<(), rusqlite::Error> {
        // Both statements run for every message: prepared once, kept.
        self.conn
            .prepare_cached(
                "INSERT OR IGNORE INTO messages (msg_id, conv_id, ts, user_id, body, blob_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![
                ordered(m.msg_id),
                ordered(m.conv_id),
                ordered(m.ts),
                m.user_id,
                m.body,
                m.blob_id
            ])?;
        // The highest id ever used, kept apart from the rows the prune
        // removes.
        self.conn
            .prepare_cached("UPDATE counters SET value = ?1 WHERE name = 'msg_id' AND value < ?1")?
            .execute(params![ordered(m.msg_id)])?;
        Ok(())
    }

    /// Insert a coalesced batch of telemetry samples in one transaction.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn insert_telemetry(&mut self, rows: &[TelemetryRow]) -> Result<(), rusqlite::Error> {
        let tx = self.scope()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO telemetry_samples
                 (ts, user_id, key_hash, rtt_ms, path_loss, voice_loss, groups_behind,
                  rung, input_device, output_device)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for r in rows {
                stmt.execute(params![
                    ordered(r.ts),
                    r.user_id,
                    r.key_hash,
                    r.rtt_ms,
                    r.path_loss,
                    r.voice_loss,
                    r.groups_behind.map(ordered),
                    r.rung,
                    r.input_device,
                    r.output_device,
                ])?;
            }
        }
        tx.commit()
    }

    /// Insert one telemetry event.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn insert_telemetry_event(&self, e: &TelemetryEventRow) -> Result<(), rusqlite::Error> {
        self.conn
            .prepare_cached(
                "INSERT INTO telemetry_events (ts, user_id, key_hash, kind)
             VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![ordered(e.ts), e.user_id, e.key_hash, e.kind])?;
        Ok(())
    }

    /// The last `limit` undeleted messages of `conv_id` before
    /// `before` (exclusive; `None` = the newest), oldest first.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn messages_before(
        &self,
        conv: ConvKey,
        before: Option<u64>,
        limit: u16,
    ) -> Result<Vec<MessageRow>, rusqlite::Error> {
        let Some(conv_id) = self.conv_id(conv, false)? else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            "SELECT m.msg_id, m.conv_id, m.ts, m.user_id, m.body, m.edited_at,
                    COALESCE(u.name, ''), m.blob_id
             FROM messages m LEFT JOIN users u ON u.user_id = m.user_id
             WHERE m.conv_id = ?1 AND m.deleted_at IS NULL AND (?2 IS NULL OR m.msg_id < ?2)
             ORDER BY m.msg_id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![ordered(conv_id), before.map(ordered), i64::from(limit)],
            |row| {
                Ok(MessageRow {
                    msg_id: unordered(row.get(0)?),
                    conv_id: unordered(row.get(1)?),
                    ts: unordered(row.get(2)?),
                    user_id: row.get(3)?,
                    body: row.get(4)?,
                    edited: row.get::<_, Option<i64>>(5)?.is_some(),
                    name: row.get(6)?,
                    blob_id: row.get(7)?,
                })
            },
        )?;
        let mut out: Vec<MessageRow> = rows.collect::<Result<_, _>>()?;
        out.reverse();
        Ok(out)
    }

    // ── Direct messages (spec §6) ──────────────────────────────────────

    /// The `conv_id` of a conversation; a DM's is created on demand
    /// when `create` is set (the first message between the two).
    fn conv_id(&self, conv: ConvKey, create: bool) -> Result<Option<u64>, rusqlite::Error> {
        let ConvKey::Dm(x, y) = conv else {
            return Ok(Some(GENERAL_CONV));
        };
        let (a, b) = if x <= y { (x, y) } else { (y, x) };
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT conv_id FROM conversations WHERE kind = 1 AND user_a = ?1 AND user_b = ?2",
                params![a, b],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = found {
            return Ok(Some(unordered(id)));
        }
        if !create {
            return Ok(None);
        }
        self.conn.execute(
            "INSERT INTO conversations (kind, user_a, user_b) VALUES (1, ?1, ?2)",
            params![a, b],
        )?;
        Ok(Some(unordered(self.conn.last_insert_rowid())))
    }

    /// Store a DM: find or create the conversation, then the row. The
    /// row's `conv_id` is ignored; the pair decides.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn store_dm(
        &self,
        row: &MessageRow,
        a: &UserId,
        b: &UserId,
    ) -> Result<(), rusqlite::Error> {
        let conv_id = self
            .conv_id(ConvKey::Dm(*a, *b), true)?
            .unwrap_or(GENERAL_CONV);
        let mut stored = row.clone();
        stored.conv_id = conv_id;
        self.insert_message(&stored)
    }

    /// Everything up to `msg_id` has been read by `user_id`; marks
    /// only move forward.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn mark_read(
        &self,
        conv: ConvKey,
        user_id: &UserId,
        msg_id: u64,
    ) -> Result<(), rusqlite::Error> {
        let Some(conv_id) = self.conv_id(conv, false)? else {
            return Ok(());
        };
        self.conn
            .prepare_cached(
                "INSERT INTO message_reads (conv_id, user_id, last_read_msg_id) VALUES (?1, ?2, ?3)
             ON CONFLICT(conv_id, user_id) DO UPDATE SET
                 last_read_msg_id = MAX(last_read_msg_id, excluded.last_read_msg_id)",
            )?
            .execute(params![ordered(conv_id), user_id, ordered(msg_id)])?;
        Ok(())
    }

    /// This user's DM conversations: the other party, how many of
    /// their messages are past the read mark, the newest message.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn conversations_of(
        &self,
        user_id: &UserId,
    ) -> Result<Vec<protocol::DmSummary>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT CASE WHEN c.user_a = ?1 THEN c.user_b ELSE c.user_a END AS other,
                    COALESCE((SELECT u.name FROM users u
                              WHERE u.user_id = CASE WHEN c.user_a = ?1 THEN c.user_b ELSE c.user_a END), ''),
                    (SELECT COUNT(*) FROM messages m
                     WHERE m.conv_id = c.conv_id AND m.deleted_at IS NULL AND m.user_id != ?1
                       AND m.msg_id > COALESCE((SELECT r.last_read_msg_id FROM message_reads r
                                                WHERE r.conv_id = c.conv_id AND r.user_id = ?1), 0)),
                    COALESCE((SELECT m.ts FROM messages m
                              WHERE m.conv_id = c.conv_id AND m.deleted_at IS NULL
                              ORDER BY m.msg_id DESC LIMIT 1), 0),
                    COALESCE((SELECT MAX(m.msg_id) FROM messages m
                              WHERE m.conv_id = c.conv_id AND m.deleted_at IS NULL), 0)
             FROM conversations c
             WHERE c.kind = 1 AND (c.user_a = ?1 OR c.user_b = ?1)
             ORDER BY 4 DESC",
        )?;
        let rows = stmt.query_map(params![user_id], |row| {
            Ok(protocol::DmSummary {
                user_id: row.get(0)?,
                name: row.get(1)?,
                unread: u32::try_from(row.get::<_, i64>(2)?).unwrap_or(u32::MAX),
                last_ts: unordered(row.get(3)?),
                last_msg_id: unordered(row.get(4)?),
            })
        })?;
        rows.collect()
    }

    /// The newest line of each of `user_id`'s DM conversations (1.5,
    /// the inbox): its text on one line and cut short, or a file's
    /// name, and whether `user_id` wrote it.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn conversation_previews_of(
        &self,
        user_id: &UserId,
    ) -> Result<Vec<protocol::DmPreview>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT CASE WHEN c.user_a = ?1 THEN c.user_b ELSE c.user_a END,
                    m.user_id = ?1,
                    CASE WHEN m.body != '' THEN m.body ELSE COALESCE(b.name, '') END
             FROM conversations c
             JOIN messages m ON m.msg_id = (SELECT MAX(n.msg_id) FROM messages n
                                            WHERE n.conv_id = c.conv_id AND n.deleted_at IS NULL)
             LEFT JOIN blobs b ON b.blob_id = m.blob_id
             WHERE c.kind = 1 AND (c.user_a = ?1 OR c.user_b = ?1)",
        )?;
        let rows = stmt.query_map(params![user_id], |row| {
            Ok(protocol::DmPreview {
                user_id: row.get(0)?,
                mine: row.get(1)?,
                text: preview_line(&row.get::<_, String>(2)?),
            })
        })?;
        rows.collect()
    }

    /// See [`Scope`].
    fn scope(&self) -> Result<Scope<'_>, rusqlite::Error> {
        let open = self.conn.is_autocommit();
        if open {
            self.conn.execute_batch("BEGIN")?;
        }
        Ok(Scope {
            conn: &self.conn,
            open,
        })
    }

    /// Start a transaction for a group of writes
    /// (`Command::Together`); [`Self::commit`] or [`Self::rollback`]
    /// ends it.
    ///
    /// # Errors
    /// `SQLite` failure, or a transaction already open.
    pub fn begin(&self) -> Result<(), rusqlite::Error> {
        self.conn.execute_batch("BEGIN IMMEDIATE")
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn commit(&self) -> Result<(), rusqlite::Error> {
        self.conn.execute_batch("COMMIT")
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn rollback(&self) -> Result<(), rusqlite::Error> {
        self.conn.execute_batch("ROLLBACK")
    }

    /// Fold the WAL back into the main file without blocking writers.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn checkpoint(&self) -> Result<(), rusqlite::Error> {
        self.conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);")
    }

    /// Recordings older than `recording.retain_days` (1.5): their rows,
    /// every recipient's access, and the reference each held on its
    /// file — a file nothing else points at goes now. Returns the files
    /// whose reference it released (one each), and those deleted.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn prune_recordings(&self, cutoff: WallMs) -> Result<PrunedRecordings, rusqlite::Error> {
        // The WAVs and the transcripts' files (1.7.0), which go with
        // their rows (ON DELETE CASCADE) and give their references up.
        let blobs: Vec<[u8; 32]> = {
            let mut stmt = self.conn.prepare(
                "SELECT blob_id FROM recordings WHERE started_at < ?1 AND blob_id IS NOT NULL
                   AND stop_reason IS NOT NULL
                 UNION ALL
                 SELECT f.blob_id FROM recording_files f
                   JOIN recordings r ON r.rec_id = f.rec_id
                 WHERE r.started_at < ?1 AND r.stop_reason IS NOT NULL",
            )?;
            stmt.query_map(params![ordered(cutoff)], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        let finished: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM recordings WHERE started_at < ?1 AND stop_reason IS NOT NULL",
            params![ordered(cutoff)],
            |r| r.get(0),
        )?;
        if finished == 0 {
            return Ok((Vec::new(), Vec::new()));
        }
        let tx = self.scope()?;
        tx.execute(
            "DELETE FROM recordings WHERE started_at < ?1 AND stop_reason IS NOT NULL",
            params![ordered(cutoff)],
        )?;
        for blob in &blobs {
            tx.execute(
                "UPDATE blobs SET refs = MAX(refs - 1, 0) WHERE blob_id = ?1",
                params![blob],
            )?;
        }
        tx.commit()?;
        let mut gone = Vec::new();
        for blob in blobs.iter().copied() {
            let refs: Option<i64> = self
                .conn
                .query_row(
                    "SELECT refs FROM blobs WHERE blob_id = ?1",
                    params![blob],
                    |r| r.get(0),
                )
                .optional()?;
            if refs == Some(0) {
                self.delete_blob(&blob)?;
                gone.push(blob);
            }
        }
        Ok((blobs, gone))
    }

    /// Unreferenced blobs older than the file window (spec §7): the
    /// rows go here, the bytes with them. Returns the ids removed.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn prune_blobs(&self, cutoff: WallMs) -> Result<Vec<[u8; 32]>, rusqlite::Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT blob_id FROM blobs WHERE refs = 0 AND created_at < ?1")?;
        let ids: Vec<[u8; 32]> = stmt
            .query_map(params![ordered(cutoff)], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in &ids {
            self.delete_blob(id)?;
        }
        Ok(ids)
    }

    /// Delete rows past their retention window. Returns rows removed.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn prune(&self, now: WallMs, retention: Retention) -> Result<u64, rusqlite::Error> {
        self.prune_with_files(now, retention).map(|p| p.removed)
    }

    /// [`Self::prune`], also saying what it did to files, so the tick's
    /// counts and tables follow (see [`Pruned`]).
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn prune_with_files(
        &self,
        now: WallMs,
        retention: Retention,
    ) -> Result<Pruned, rusqlite::Error> {
        let mut pruned = Pruned::default();
        if let Some(cutoff) = cutoff(now, retention.history_days) {
            pruned.history_cutoff = Some(cutoff);
            // The messages take their file references with them, in
            // the one transaction: nothing else ever released them, so
            // a file posted once was kept for good. A
            // deleted message gave its reference up when it was deleted.
            let tx = self.scope()?;
            {
                let mut stmt = tx.prepare(
                    "SELECT blob_id, COUNT(*) FROM messages
                     WHERE ts < ?1 AND blob_id IS NOT NULL AND deleted_at IS NULL
                     GROUP BY blob_id",
                )?;
                let rows = stmt.query_map(params![ordered(cutoff)], |r| {
                    Ok((r.get::<_, [u8; 32]>(0)?, r.get::<_, i64>(1)?))
                })?;
                for row in rows {
                    let (blob, count) = row?;
                    pruned
                        .released
                        .push((blob, u32::try_from(count).unwrap_or(u32::MAX)));
                }
            }
            for (blob, count) in &pruned.released {
                tx.execute(
                    "UPDATE blobs SET refs = MAX(refs - ?2, 0) WHERE blob_id = ?1",
                    params![blob, i64::from(*count)],
                )?;
            }
            pruned.removed += count(tx.execute(
                "DELETE FROM messages WHERE ts < ?1",
                params![ordered(cutoff)],
            )?);
            tx.commit()?;
            // Handled reports last as long as the messages they are
            // about would; open ones wait for a moderator.
            pruned.removed += count(self.conn.execute(
                "DELETE FROM reports WHERE resolved_at IS NOT NULL AND resolved_at < ?1",
                params![ordered(cutoff)],
            )?);
        }
        if let Some(cutoff) = cutoff(now, retention.telemetry_days) {
            // Rows go in in time order, so what is past the window is a
            // rowid range: the only index is `(user_id, ts)`, and `ts <`
            // read the whole table every hour on the thread every read
            // waits for (98 ms for 600,000 rows; this is ~1 ms, P2-56).
            for table in ["telemetry_samples", "telemetry_events"] {
                pruned.removed += count(self.conn.execute(
                    &format!(
                        "DELETE FROM {table} WHERE rowid < COALESCE(
                           (SELECT rowid FROM {table} WHERE ts >= ?1 ORDER BY rowid LIMIT 1),
                           (SELECT MAX(rowid) + 1 FROM {table}))"
                    ),
                    params![ordered(cutoff)],
                )?);
            }
        }
        if let Some(cut) = cutoff(now, retention.recording_days) {
            // The tick takes the recordings' references off its counts
            // too: they were left on, and every pruned WAV and
            // transcript was a false "pruned while 1 post(s) took it up
            // again" warning.
            let (released, gone) = self.prune_recordings(cut)?;
            pruned.removed += gone.len() as u64;
            pruned.released.extend(released.into_iter().map(|b| (b, 1)));
            pruned.files.extend(gone);
        }
        if let Some(cut) = cutoff(now, retention.file_days) {
            let files = self.prune_blobs(cut)?;
            pruned.removed += files.len() as u64;
            pruned.files.extend(files);
        }
        Ok(pruned)
    }

    /// Whether another connection committed to the database since the
    /// last call (the CLI, or an operator with `sqlite3`). Our own
    /// commits never change the value.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn changed_externally(&mut self) -> Result<bool, rusqlite::Error> {
        let version = read_data_version(&self.conn)?;
        let changed = version != self.data_version;
        self.data_version = version;
        Ok(changed)
    }

    // ── Policy (spec §0 rule 4: loaded once, consulted in RAM) ──────

    /// Read every policy table into a [`Policy`]. Run at startup and
    /// again after another process changed the file.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn load_policy(&self) -> Result<Policy, rusqlite::Error> {
        let mut policy = Policy::new();
        self.load_roles(&mut policy)?;
        self.load_users(&mut policy)?;
        self.load_keys(&mut policy)?;
        self.load_invites(&mut policy)?;
        self.load_restrictions(&mut policy)?;
        self.load_channels(&mut policy)?;
        self.load_progress(&mut policy)?;
        self.load_blobs(&mut policy)?;
        self.load_blocks(&mut policy)?;
        Ok(policy)
    }

    fn load_blocks(&self, policy: &mut Policy) -> Result<(), rusqlite::Error> {
        let mut stmt = self.conn.prepare("SELECT blocker, blocked FROM blocks")?;
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, [u8; 32]>(0)?, r.get::<_, [u8; 32]>(1)?))
        })? {
            let (blocker, blocked) = row?;
            policy.blocks.entry(blocker).or_default().insert(blocked);
        }
        Ok(())
    }

    // ── Blocks and reports (protocol::safety, 1.2) ─────────────────────

    /// # Errors
    /// `SQLite` failure.
    pub fn insert_block(
        &self,
        blocker: &UserId,
        blocked: &UserId,
        ts: WallMs,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT OR IGNORE INTO blocks (blocker, blocked, created_at) VALUES (?1, ?2, ?3)",
            params![blocker, blocked, ordered(ts)],
        )?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn delete_block(&self, blocker: &UserId, blocked: &UserId) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "DELETE FROM blocks WHERE blocker = ?1 AND blocked = ?2",
            params![blocker, blocked],
        )?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn insert_report(&self, r: &ReportRow) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO reports (ts, reporter, target_user, target_name, msg_id, in_dm, excerpt,
                                  reason, note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                ordered(r.ts),
                r.reporter,
                r.target_user,
                r.target_name,
                r.msg_id.map(ordered),
                i64::from(r.in_dm),
                r.excerpt,
                r.reason.to_db(),
                r.note,
            ],
        )?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn resolve_report(
        &self,
        id: u64,
        by: Option<&UserId>,
        ts: WallMs,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE reports SET resolved_at = ?2, resolved_by = ?3
             WHERE id = ?1 AND resolved_at IS NULL",
            params![ordered(id), ordered(ts), by],
        )?;
        Ok(())
    }

    /// Reports, newest first: the open ones, or every one with
    /// `resolved`.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn reports(
        &self,
        resolved: bool,
        limit: u16,
    ) -> Result<Vec<protocol::ReportSummary>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT r.id, r.ts, u.name, r.target_user, r.target_name, r.msg_id, r.in_dm,
                    r.excerpt, r.reason, r.note, r.resolved_at
             FROM reports r LEFT JOIN users u ON u.user_id = r.reporter
             WHERE ?1 OR r.resolved_at IS NULL
             ORDER BY r.id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![resolved, i64::from(limit)], |row| {
            Ok(protocol::ReportSummary {
                id: unordered(row.get(0)?),
                ts: unordered(row.get(1)?),
                reporter: row.get(2)?,
                target_user: row.get(3)?,
                target_name: row.get(4)?,
                msg_id: row.get::<_, Option<i64>>(5)?.map(unordered),
                in_dm: row.get::<_, i64>(6)? != 0,
                excerpt: row.get(7)?,
                reason: protocol::ReportReason::from_db(row.get(8)?)
                    .unwrap_or(protocol::ReportReason::Other),
                note: row.get(9)?,
                resolved: row.get::<_, Option<i64>>(10)?.is_some(),
            })
        })?;
        rows.collect()
    }

    /// A message to report, with the conversation it is in; `None` if
    /// there is no such message (or it was deleted).
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn message_for_report(
        &self,
        msg_id: u64,
    ) -> Result<Option<ReportedMessage>, rusqlite::Error> {
        self.conn
            .query_row(
                "SELECT m.msg_id, m.conv_id, m.ts, m.user_id, m.body, m.edited_at,
                        COALESCE(u.name, ''), m.blob_id, c.kind, c.user_a, c.user_b
                 FROM messages m
                 JOIN conversations c ON c.conv_id = m.conv_id
                 LEFT JOIN users u ON u.user_id = m.user_id
                 WHERE m.msg_id = ?1 AND m.deleted_at IS NULL",
                params![ordered(msg_id)],
                |row| {
                    let kind: i64 = row.get(8)?;
                    let a: Option<[u8; 32]> = row.get(9)?;
                    let b: Option<[u8; 32]> = row.get(10)?;
                    let conv = match (kind, a, b) {
                        (1, Some(a), Some(b)) => ConvKey::Dm(a, b),
                        _ => ConvKey::General,
                    };
                    Ok(ReportedMessage {
                        row: MessageRow {
                            msg_id: unordered(row.get(0)?),
                            conv_id: unordered(row.get(1)?),
                            ts: unordered(row.get(2)?),
                            user_id: row.get(3)?,
                            body: row.get(4)?,
                            edited: row.get::<_, Option<i64>>(5)?.is_some(),
                            name: row.get(6)?,
                            blob_id: row.get(7)?,
                        },
                        conv,
                    })
                },
            )
            .optional()
    }

    fn load_channels(&self, policy: &mut Policy) -> Result<(), rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT channel_id, name, password, user_limit, min_role, permanent, afk_after_min,
                    created_by, created_at, empty_since
             FROM channels WHERE source = 1 ORDER BY created_at, channel_id",
        )?;
        for row in stmt.query_map([], |r| {
            Ok(UserChannelRecord {
                stable_id: unordered(r.get(0)?),
                name: r.get(1)?,
                password: r.get(2)?,
                user_limit: r.get(3)?,
                min_role: r.get(4)?,
                permanent: r.get::<_, i64>(5)? != 0,
                afk_after_min: r.get(6)?,
                owner: r.get(7)?,
                created_at: unordered(r.get(8)?),
                empty_since: r.get::<_, Option<i64>>(9)?.map(unordered),
            })
        })? {
            let channel = row?;
            policy.next_channel_id = policy.next_channel_id.max(channel.stable_id + 1);
            policy.channels.push(channel);
        }
        Ok(())
    }

    fn load_progress(&self, policy: &mut Policy) -> Result<(), rusqlite::Error> {
        let mut stmt = self.conn.prepare("SELECT user_id, xp FROM user_progress")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, [u8; 32]>(0)?, unordered(r.get(1)?))))? {
            let (user, xp) = row?;
            policy.xp.insert(user, xp);
        }
        Ok(())
    }

    fn load_roles(&self, policy: &mut Policy) -> Result<(), rusqlite::Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT role_id, name, permissions, rank, builtin, icon, color FROM roles")?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, u32>(0)?,
                RoleRecord {
                    name: r.get(1)?,
                    permissions: bits_from_sql(r.get(2)?),
                    rank: r.get(3)?,
                    builtin: r.get::<_, i64>(4)? != 0,
                    icon: r.get(5)?,
                    color: u32::try_from(r.get::<_, i64>(6)?).unwrap_or(0),
                },
            ))
        })? {
            let (id, role) = row?;
            policy.roles.insert(id, role);
        }
        Ok(())
    }

    fn load_users(&self, policy: &mut Policy) -> Result<(), rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT user_id, name, created_at, last_seen, invited_with,
                        name_color, name_style, avatar_blob
                 FROM users",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, [u8; 32]>(0)?,
                UserRecord {
                    name: r.get(1)?,
                    created_at: unordered(r.get(2)?),
                    last_seen: unordered(r.get(3)?),
                    invited_with: r.get(4)?,
                    roles: BTreeSet::new(),
                    profile: protocol::Profile {
                        name_color: r
                            .get::<_, Option<i64>>(5)?
                            .and_then(|c| u32::try_from(c).ok()),
                        name_style: match r.get::<_, i64>(6)? {
                            1 => protocol::NameStyle::Bold,
                            2 => protocol::NameStyle::Italic,
                            _ => protocol::NameStyle::Normal,
                        },
                        avatar: r.get::<_, Option<[u8; 32]>>(7)?,
                    },
                },
            ))
        })? {
            let (id, user) = row?;
            policy.users.insert(id, user);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT user_id, role_id FROM user_roles")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, [u8; 32]>(0)?, r.get::<_, u32>(1)?)))? {
            let (user, role) = row?;
            if let Some(u) = policy.users.get_mut(&user) {
                u.roles.insert(role);
            }
        }
        Ok(())
    }

    fn load_keys(&self, policy: &mut Policy) -> Result<(), rusqlite::Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT key_hash, user_id, added_at, last_seen, retired_at FROM user_keys")?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, [u8; 32]>(0)?,
                KeyRecord {
                    user_id: r.get(1)?,
                    added_at: unordered(r.get(2)?),
                    last_seen: unordered(r.get(3)?),
                    retired_at: r.get::<_, Option<i64>>(4)?.map(unordered),
                },
            ))
        })? {
            let (hash, key) = row?;
            policy.keys.insert(hash, key);
        }
        Ok(())
    }

    fn load_invites(&self, policy: &mut Policy) -> Result<(), rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT code, created_by, created_at, expires_at, max_uses, uses, grants_role,
                    revoked_at
             FROM invites",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                InviteRecord {
                    created_by: r.get(1)?,
                    created_at: unordered(r.get(2)?),
                    expires_at: r.get::<_, Option<i64>>(3)?.map(unordered),
                    max_uses: r.get(4)?,
                    uses: r.get(5)?,
                    grants_role: r.get(6)?,
                    revoked_at: r.get::<_, Option<i64>>(7)?.map(unordered),
                },
            ))
        })? {
            let (code, invite) = row?;
            policy.invites.insert(code, invite);
        }
        Ok(())
    }

    fn load_restrictions(&self, policy: &mut Policy) -> Result<(), rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, user_id, key_hash, ip, kind, until, reason, by, created_at
             FROM restrictions ORDER BY id",
        )?;
        for row in stmt.query_map([], |r| {
            let kind: i64 = r.get(4)?;
            let ip: Option<String> = r.get(3)?;
            Ok((
                Restriction {
                    id: unordered(r.get(0)?),
                    user_id: r.get(1)?,
                    key_hash: r.get(2)?,
                    ip: None,
                    kind: RestrictionKind::Server,
                    until: r.get::<_, Option<i64>>(5)?.map(unordered),
                    reason: r.get(6)?,
                    by: r.get(7)?,
                    created_at: unordered(r.get(8)?),
                },
                kind,
                ip,
            ))
        })? {
            let (mut restriction, kind, ip) = row?;
            let id = restriction.id;
            let Some(kind) = RestrictionKind::from_db(kind) else {
                warn!("restriction {id} has unknown kind {kind}; ignoring it");
                continue;
            };
            restriction.kind = kind;
            restriction.ip = ip.and_then(|text| {
                let parsed = text.parse().ok();
                if parsed.is_none() {
                    warn!("restriction {id} has an unparsable address {text:?}; ignoring it");
                }
                parsed
            });
            policy.restrictions.push(restriction);
            policy.next_restriction_id = policy.next_restriction_id.max(id + 1);
        }
        Ok(())
    }

    /// Create or refresh a user row (name and last-seen).
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn upsert_user(
        &self,
        user_id: &[u8; 32],
        user: &UserRecord,
    ) -> Result<(), rusqlite::Error> {
        self.conn
            .prepare_cached(
                "INSERT INTO users (user_id, name, created_at, last_seen, invited_with)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(user_id) DO UPDATE SET
                 name = excluded.name,
                 last_seen = excluded.last_seen",
            )?
            .execute(params![
                user_id,
                user.name,
                ordered(user.created_at),
                ordered(user.last_seen),
                user.invited_with
            ])?;
        Ok(())
    }

    /// Link (or refresh) a key on a user.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn upsert_key(&self, key_hash: &[u8; 32], key: &KeyRecord) -> Result<(), rusqlite::Error> {
        self.conn
            .prepare_cached(
                "INSERT INTO user_keys (key_hash, user_id, added_at, last_seen, retired_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(key_hash) DO UPDATE SET
                 user_id = excluded.user_id,
                 last_seen = excluded.last_seen,
                 retired_at = excluded.retired_at",
            )?
            .execute(params![
                key_hash,
                key.user_id,
                ordered(key.added_at),
                ordered(key.last_seen),
                key.retired_at.map(ordered)
            ])?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn grant_role(
        &self,
        user_id: &[u8; 32],
        role_id: u32,
        granted_by: Option<&[u8; 32]>,
        now: WallMs,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT OR IGNORE INTO user_roles (user_id, role_id, granted_by, granted_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![user_id, role_id, granted_by, ordered(now)],
        )?;
        Ok(())
    }

    /// Add a custom role (spec §4). The id is `SQLite`'s next.
    ///
    /// # Errors
    /// `SQLite` failure (a duplicate name is the UNIQUE constraint).
    pub fn create_role(
        &self,
        name: &str,
        permissions: u64,
        rank: u16,
        icon: &str,
        color: u32,
    ) -> Result<u32, rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO roles (name, permissions, rank, builtin, icon, color)
             VALUES (?1, ?2, ?3, 0, ?4, ?5)",
            params![name, bits_to_sql(permissions), rank, icon, i64::from(color)],
        )?;
        u32::try_from(self.conn.last_insert_rowid())
            .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, self.conn.last_insert_rowid()))
    }

    /// A custom role with the id the tick picked (`role_id` is a plain
    /// INTEGER PRIMARY KEY, so explicit ids are fine).
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn insert_role(
        &self,
        role_id: u32,
        name: &str,
        permissions: u64,
        rank: u16,
        icon: &str,
        color: u32,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT OR IGNORE INTO roles (role_id, name, permissions, rank, builtin, icon, color)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)",
            params![
                role_id,
                name,
                bits_to_sql(permissions),
                rank,
                icon,
                i64::from(color)
            ],
        )?;
        Ok(())
    }

    /// Rewrite a custom role's name, permissions and rank.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn update_role(
        &self,
        role_id: u32,
        name: &str,
        permissions: u64,
        rank: u16,
        icon: &str,
        color: u32,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE roles SET name = ?2, permissions = ?3, rank = ?4, icon = ?5, color = ?6
             WHERE role_id = ?1 AND builtin = 0",
            params![
                role_id,
                name,
                bits_to_sql(permissions),
                rank,
                icon,
                i64::from(color)
            ],
        )?;
        Ok(())
    }

    /// Remove a custom role; `user_roles` rows cascade, so whoever
    /// held it simply loses it. Invites and channels reference roles
    /// without a cascade, so in the same transaction the invites that
    /// grant it are revoked (and point at guest, the column being NOT
    /// NULL) and the channels gated on it open up. Without that the
    /// delete failed on the foreign keys whenever any invite — revoked
    /// and expired ones too — or channel named the role, and the role
    /// came back with every holder at the next load.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn delete_role(&self, role_id: u32, now: WallMs) -> Result<(), rusqlite::Error> {
        let tx = self.scope()?;
        tx.execute(
            "UPDATE invites SET revoked_at = COALESCE(revoked_at, ?2), grants_role = ?3
             WHERE grants_role = ?1",
            params![role_id, ordered(now), protocol::permissions::ROLE_GUEST],
        )?;
        tx.execute(
            "UPDATE channels SET min_role = NULL WHERE min_role = ?1",
            params![role_id],
        )?;
        tx.execute(
            "DELETE FROM roles WHERE role_id = ?1 AND builtin = 0",
            params![role_id],
        )?;
        tx.commit()
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn revoke_role(&self, user_id: &[u8; 32], role_id: u32) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "DELETE FROM user_roles WHERE user_id = ?1 AND role_id = ?2",
            params![user_id, role_id],
        )?;
        Ok(())
    }

    /// Forget every device key of a user.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn delete_user_keys(&self, user_id: &[u8; 32]) -> Result<(), rusqlite::Error> {
        self.conn
            .execute("DELETE FROM user_keys WHERE user_id = ?1", params![user_id])?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn insert_invite(&self, code: &str, invite: &InviteRecord) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT OR IGNORE INTO invites
             (code, created_by, created_at, expires_at, max_uses, uses, grants_role, revoked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                code,
                invite.created_by,
                ordered(invite.created_at),
                invite.expires_at.map(ordered),
                invite.max_uses,
                invite.uses,
                invite.grants_role,
                invite.revoked_at.map(ordered)
            ],
        )?;
        Ok(())
    }

    /// Count one admission through `code`.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn use_invite(&self, code: &str) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE invites SET uses = uses + 1 WHERE code = ?1",
            params![code],
        )?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn revoke_invite(&self, code: &str, now: WallMs) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE invites SET revoked_at = ?2 WHERE code = ?1 AND revoked_at IS NULL",
            params![code, ordered(now)],
        )?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn insert_restriction(&self, r: &Restriction) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT OR IGNORE INTO restrictions
             (id, user_id, key_hash, ip, kind, until, reason, by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                ordered(r.id),
                r.user_id,
                r.key_hash,
                r.ip.map(|ip| ip.to_string()),
                r.kind.to_db(),
                r.until.map(ordered),
                r.reason,
                r.by,
                ordered(r.created_at)
            ],
        )?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn delete_restriction(&self, id: u64) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "DELETE FROM restrictions WHERE id = ?1",
            params![ordered(id)],
        )?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn insert_audit(&self, a: &AuditRow) -> Result<(), rusqlite::Error> {
        self.conn
            .prepare_cached(
                "INSERT INTO audit (ts, actor_user_id, action, target, detail)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                ordered(a.ts),
                a.actor,
                a.action,
                a.target,
                a.detail
            ])?;
        Ok(())
    }

    /// The audit log, newest first, `limit` entries before id `before`.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn audit_before(
        &self,
        before: Option<u64>,
        limit: u16,
    ) -> Result<Vec<(u64, AuditRow)>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, ts, actor_user_id, action, target, detail FROM audit
             WHERE (?1 IS NULL OR id < ?1) ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![before.map(ordered), i64::from(limit)], |row| {
            Ok((
                unordered(row.get(0)?),
                AuditRow {
                    ts: unordered(row.get(1)?),
                    actor: row.get(2)?,
                    action: row.get(3)?,
                    target: row.get(4)?,
                    detail: row.get(5)?,
                },
            ))
        })?;
        rows.collect()
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn edit_message(&self, msg_id: u64, body: &str, ts: WallMs) -> Result<(), rusqlite::Error> {
        self.conn
            .prepare_cached("UPDATE messages SET body = ?2, edited_at = ?3 WHERE msg_id = ?1")?
            .execute(params![ordered(msg_id), body, ordered(ts)])?;
        Ok(())
    }

    /// Soft delete: the row stays, history skips it.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn delete_message(&self, msg_id: u64, ts: WallMs) -> Result<(), rusqlite::Error> {
        self.conn
            .prepare_cached("UPDATE messages SET deleted_at = ?2 WHERE msg_id = ?1")?
            .execute(params![ordered(msg_id), ordered(ts)])?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn upsert_channel(&self, c: &UserChannelRecord) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO channels (channel_id, name, password, user_limit, min_role, permanent,
                                   afk_after_min, source, created_by, created_at, empty_since)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?9, ?10)
             ON CONFLICT(channel_id) DO UPDATE SET
                 name = excluded.name, password = excluded.password,
                 user_limit = excluded.user_limit, min_role = excluded.min_role,
                 permanent = excluded.permanent, afk_after_min = excluded.afk_after_min,
                 empty_since = excluded.empty_since",
            params![
                ordered(c.stable_id),
                c.name,
                c.password,
                c.user_limit,
                c.min_role,
                i64::from(c.permanent),
                c.afk_after_min,
                c.owner,
                ordered(c.created_at),
                c.empty_since.map(ordered)
            ],
        )?;
        Ok(())
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn delete_channel(&self, stable_id: u64) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "DELETE FROM channels WHERE channel_id = ?1",
            params![ordered(stable_id)],
        )?;
        Ok(())
    }

    /// Add to a user's progress counters (spec §9.1).
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn add_progress(&self, p: &ProgressDelta) -> Result<(), rusqlite::Error> {
        self.conn
            .prepare_cached("INSERT INTO user_progress (user_id, xp, talk_seconds, share_seconds, watch_seconds,
                                        online_seconds, messages, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(user_id) DO UPDATE SET
                 xp = xp + excluded.xp,
                 talk_seconds = talk_seconds + excluded.talk_seconds,
                 share_seconds = share_seconds + excluded.share_seconds,
                 watch_seconds = watch_seconds + excluded.watch_seconds,
                 online_seconds = online_seconds + excluded.online_seconds,
                 messages = messages + excluded.messages,
                 updated_at = excluded.updated_at")?
            .execute(params![
                p.user_id,
                ordered(p.xp),
                ordered(p.talk_seconds),
                ordered(p.share_seconds),
                ordered(p.watch_seconds),
                ordered(p.online_seconds),
                ordered(p.messages),
                ordered(p.ts)
            ])?;
        Ok(())
    }

    /// Delete a person (spec §8; an admin's purge, the CLI's, or their
    /// own `DeleteAccount`): everything the account posted or left
    /// behind, in one transaction. The user row cascades to keys,
    /// roles, restrictions, progress and their blocks; besides it go
    /// their messages, their DM conversations whole (the other side's
    /// messages in them too) with the read marks, the invites they
    /// made, their telemetry, the blocks on them, the reports about
    /// them, and their files (rows and bytes). Reports they filed stay,
    /// without them. Only the audit keeps a line.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn purge_user(&self, user_id: &[u8; 32]) -> Result<Vec<([u8; 32], u32)>, rusqlite::Error> {
        let tx = self.scope()?;
        let dm_convs = "SELECT conv_id FROM conversations
                        WHERE kind = 1 AND (user_a = ?1 OR user_b = ?1)";
        // References this removes from files: the user's posts, every
        // file in their DM conversations (the other person's too: the
        // conversation goes whole), and their avatar. Files are shared
        // by content, so their own uploads count like anyone's. A
        // deleted post is not counted: it gave its reference up when it
        // was deleted, and counting it took a second one off a file
        // someone else may still be showing.
        let mut released: HashMap<[u8; 32], u32> = HashMap::new();
        {
            let mut stmt = tx.prepare(&format!(
                "SELECT blob_id, COUNT(*) FROM messages
                 WHERE blob_id IS NOT NULL AND deleted_at IS NULL
                   AND (user_id = ?1 OR conv_id IN ({dm_convs}))
                 GROUP BY blob_id"
            ))?;
            let rows = stmt.query_map(params![user_id], |r| {
                Ok((r.get::<_, [u8; 32]>(0)?, r.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (blob, count) = row?;
                *released.entry(blob).or_default() += u32::try_from(count).unwrap_or(u32::MAX);
            }
            let avatar: Option<[u8; 32]> = tx
                .query_row(
                    "SELECT avatar_blob FROM users WHERE user_id = ?1",
                    params![user_id],
                    |r| r.get(0),
                )
                .optional()?
                .flatten();
            if let Some(blob) = avatar {
                *released.entry(blob).or_default() += 1;
            }
        }
        for (blob, count) in &released {
            tx.execute(
                "UPDATE blobs SET refs = MAX(refs - ?2, 0) WHERE blob_id = ?1",
                params![blob, i64::from(*count)],
            )?;
        }
        tx.execute(
            &format!("DELETE FROM messages WHERE conv_id IN ({dm_convs})"),
            params![user_id],
        )?;
        tx.execute(
            &format!("DELETE FROM message_reads WHERE conv_id IN ({dm_convs})"),
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM conversations WHERE kind = 1 AND (user_a = ?1 OR user_b = ?1)",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM message_reads WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute("DELETE FROM messages WHERE user_id = ?1", params![user_id])?;
        tx.execute(
            "DELETE FROM invites WHERE created_by = ?1",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM telemetry_samples WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM telemetry_events WHERE user_id = ?1",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM blocks WHERE blocker = ?1 OR blocked = ?1",
            params![user_id],
        )?;
        tx.execute(
            "DELETE FROM reports WHERE target_user = ?1",
            params![user_id],
        )?;
        tx.execute(
            "UPDATE reports SET reporter = NULL WHERE reporter = ?1",
            params![user_id],
        )?;
        // What they did stays in the record, without who did it.
        tx.execute(
            "UPDATE audit SET actor_user_id = NULL WHERE actor_user_id = ?1",
            params![user_id],
        )?;
        // The recordings they were in: their id and name come
        // off the ones they started or stopped, and one nobody else may
        // fetch any more goes now, with its files, not at retention.
        let theirs: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT rec_id FROM recording_access WHERE user_id = ?1")?;
            stmt.query_map(params![user_id], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        tx.execute(
            "UPDATE recordings SET started_by = NULL, starter = '' WHERE started_by = ?1",
            params![user_id],
        )?;
        tx.execute(
            "UPDATE recordings SET stopped_by = NULL WHERE stopped_by = ?1",
            params![user_id],
        )?;
        tx.execute("DELETE FROM users WHERE user_id = ?1", params![user_id])?;
        let mut unreachable_files: Vec<[u8; 32]> = Vec::new();
        for rec_id in theirs {
            let orphan: bool = tx.query_row(
                "SELECT stop_reason IS NOT NULL
                        AND NOT EXISTS (SELECT 1 FROM recording_access WHERE rec_id = ?1)
                   FROM recordings WHERE rec_id = ?1",
                params![rec_id],
                |r| r.get(0),
            )?;
            if !orphan {
                continue;
            }
            {
                let mut stmt = tx.prepare(
                    "SELECT blob_id FROM recordings WHERE rec_id = ?1 AND blob_id IS NOT NULL
                     UNION ALL
                     SELECT blob_id FROM recording_files WHERE rec_id = ?1",
                )?;
                for blob in stmt.query_map(params![rec_id], |r| r.get(0))? {
                    unreachable_files.push(blob?);
                }
            }
            tx.execute("DELETE FROM recordings WHERE rec_id = ?1", params![rec_id])?;
        }
        for blob in &unreachable_files {
            tx.execute(
                "UPDATE blobs SET refs = MAX(refs - 1, 0) WHERE blob_id = ?1",
                params![blob],
            )?;
        }
        // Their uploads: gone when nothing points at them any more;
        // kept, without an uploader, when someone else's post or
        // avatar is the same file.
        let gone: Vec<[u8; 32]> = {
            let mut stmt =
                tx.prepare("SELECT blob_id FROM blobs WHERE created_by = ?1 AND refs = 0")?;
            stmt.query_map(params![user_id], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        tx.execute(
            "UPDATE blobs SET created_by = NULL WHERE created_by = ?1",
            params![user_id],
        )?;
        tx.commit()?;
        for blob in &gone {
            self.delete_blob(blob)?;
        }
        for blob in &unreachable_files {
            let refs: Option<i64> = self
                .conn
                .query_row(
                    "SELECT refs FROM blobs WHERE blob_id = ?1",
                    params![blob],
                    |r| r.get(0),
                )
                .optional()?;
            if refs == Some(0) {
                self.delete_blob(blob)?;
            }
        }
        Ok(released.into_iter().collect())
    }

    /// Final checkpoint on shutdown so the main file is complete on its
    /// own (a restore from a plain file copy then has nothing to
    /// recover). A read-only connection cannot, and must not: the
    /// truncate restarts the log, which a running server's
    /// `data_version` counts as a change.
    pub fn close(self) {
        if !self.read_only
            && let Err(e) = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        {
            log::warn!("Final WAL checkpoint failed: {e}");
        }
        if let Err((_, e)) = self.conn.close() {
            log::warn!("Closing the database: {e}");
        }
    }
}

/// `":memory:"` is `SQLite`'s private in-memory database — used by unit
/// tests; it has no directory to create.
fn is_memory_path(path: &Path) -> bool {
    path.to_str() == Some(":memory:")
}

/// The file beside a database that is its whole name and `suffix`:
/// `chat.sqlite-wal` for `chat.sqlite`. `SQLite` appends `-wal` and
/// `-shm` to the name whatever its extension.
fn sidecar(db_path: &Path, suffix: &str) -> PathBuf {
    let mut name = db_path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// A connection that reads and writes, as the server and the CLI's
/// writes use it.
fn connect(path: &Path) -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    // WAL so the CLI (and a backup) can read while the server
    // writes; NORMAL loses at most the last transactions on power
    // loss, never consistency — the right trade for chat history.
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;",
    )?;
    Ok(conn)
}

/// A connection that cannot write: the CLI's listings.
fn connect_read_only(path: &Path) -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// A read-only connection to a database at exactly this build's schema,
/// and what tidies up after it: keep it until the connection is closed.
/// `None` for an empty file, which [`Sqlite::open`] makes a database.
///
/// # Errors
/// `SQLite` failure, or a schema older or newer than this build's.
fn read_only_at_this_schema(path: &Path) -> Result<Option<(Connection, WalTidy)>, PersistError> {
    // Before `conn`: locals drop in reverse, so it runs after the
    // connection is closed.
    let tidy = WalTidy {
        db_path: path.to_path_buf(),
    };
    let conn = connect_read_only(path)?;
    // No table reads as version 0: an empty file.
    let has_version: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_version'",
        [],
        |row| row.get(0),
    )?;
    let version: u32 = if has_version == 0 {
        0
    } else {
        conn.query_row("SELECT version FROM schema_version", [], |row| row.get(0))
            .optional()?
            .unwrap_or(0)
    };
    match version {
        0 => Ok(None),
        SCHEMA_VERSION => Ok(Some((conn, tidy))),
        // An older schema is the server's to migrate, not the CLI's: a
        // 1.7.0 `server user list` migrated a database a 1.5.2 server
        // was still running on, which then refused it at its next start.
        found if found < SCHEMA_VERSION => Err(PersistError::Outdated {
            found,
            wanted: SCHEMA_VERSION,
        }),
        found => Err(PersistError::Downgrade {
            found,
            supported: SCHEMA_VERSION,
        }),
    }
}

fn read_data_version(conn: &Connection) -> Result<i64, rusqlite::Error> {
    conn.query_row("PRAGMA data_version", [], |row| row.get(0))
}

/// Apply every migration past the recorded version, each in its own
/// transaction. A database from a newer build is an error, not a guess.
fn migrate(conn: &mut Connection) -> Result<(), PersistError> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);")?;
    let current: u32 = conn
        .query_row("SELECT version FROM schema_version", [], |row| row.get(0))
        .optional()?
        .unwrap_or(0);
    if current > SCHEMA_VERSION {
        return Err(PersistError::Downgrade {
            found: current,
            supported: SCHEMA_VERSION,
        });
    }
    if current > 0 && current < SCHEMA_VERSION {
        keep_a_copy_before_migrating(conn, current);
    }
    let applied = usize::try_from(current).unwrap_or(usize::MAX);
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(applied) {
        let version = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.execute("DELETE FROM schema_version", [])?;
        tx.execute(
            "INSERT INTO schema_version (version) VALUES (?1)",
            params![version],
        )?;
        tx.commit()?;
        info!("Database migrated to schema version {version}");
    }
    Ok(())
}

/// A migration is one way: the build before it refuses the database
/// after (`PersistError::Downgrade`). So a file database is copied,
/// whole and consistent, to `<file>.schema-<version>` first: going back
/// to the last release is then putting that file back. A desktop's
/// Update replaces the companion server, whose next start migrates,
/// with nobody watching. A copy that cannot be written (a full
/// disk) is said in the log and the start goes on: refusing to start
/// would take the server down for a copy only a downgrade needs. An
/// existing copy is kept, not overwritten.
fn keep_a_copy_before_migrating(conn: &Connection, version: u32) {
    let Some(path) = conn.path().filter(|p| !p.is_empty()) else {
        return;
    };
    let copy = format!("{path}.schema-{version}");
    if Path::new(&copy).exists() {
        info!("A copy of the database before migrating is already at {copy}");
        return;
    }
    match conn.execute("VACUUM INTO ?1", params![copy]) {
        Ok(_) => info!(
            "Database is at schema version {version}; a copy is at {copy} \
             (the last release opens it, this one migrates the original)"
        ),
        Err(e) => warn!(
            "Could not copy the database to {copy} before migrating it ({e}); \
             migrating without a copy: going back to the last release will \
             need a backup"
        ),
    }
}

/// Write the built-in roles' current permission sets and ranks. Run at
/// every startup so a permission added in code reaches an existing
/// database without a migration; custom roles are untouched. A row
/// that already matches is left alone: an unchanged row rewritten is
/// still a commit, which a running server's `data_version` poll took for
/// a CLI change on every CLI open.
fn sync_builtin_roles(conn: &Connection) -> Result<(), rusqlite::Error> {
    let mut stmt = conn.prepare(
        "INSERT INTO roles (role_id, name, permissions, rank, builtin)
         VALUES (?1, ?2, ?3, ?4, 1)
         ON CONFLICT(role_id) DO UPDATE SET
             name = excluded.name,
             permissions = excluded.permissions,
             rank = excluded.rank,
             builtin = 1
         WHERE roles.name IS NOT excluded.name
            OR roles.permissions IS NOT excluded.permissions
            OR roles.rank IS NOT excluded.rank
            OR roles.builtin IS NOT 1",
    )?;
    for role in BUILTIN_ROLES {
        stmt.execute(params![
            role.id,
            role.name,
            bits_to_sql(role.permissions),
            role.rank
        ])?;
    }
    Ok(())
}

/// `now − days`, or `None` when `days` is zero (keep forever).
fn cutoff(now: WallMs, days: u32) -> Option<WallMs> {
    if days == 0 {
        return None;
    }
    let window = u64::from(days).saturating_mul(24 * 60 * 60 * 1000);
    Some(now.saturating_sub(window))
}

/// Ids and timestamps: unsigned in Rust, `INTEGER` (i64) in `SQLite`.
/// They never approach the sign bit; clamp rather than wrap so ordering
/// is preserved if they ever did.
fn ordered(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn unordered(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// Permission bitsets keep their bit pattern across the i64 column.
fn bits_to_sql(bits: u64) -> i64 {
    i64::from_ne_bytes(bits.to_ne_bytes())
}

fn bits_from_sql(value: i64) -> u64 {
    u64::from_ne_bytes(value.to_ne_bytes())
}

/// Rows affected, as a counter.
fn count(rows: usize) -> u64 {
    u64::try_from(rows).unwrap_or(u64::MAX)
}

// ── Offline operations (CLI) ────────────────────────────────────────────

/// `rest` as a path that stays inside the folder it is joined to: only
/// plain names, no root, no `..`, no `.`, nothing empty. A `..` check
/// alone let `blobs//etc/x` through — `Path::join` with an absolute
/// path replaces the base, and `restore` wrote wherever the archive
/// said.
fn plain_relative(rest: &str) -> Option<&Path> {
    let path = Path::new(rest);
    let mut parts = path.components().peekable();
    parts.peek()?;
    parts
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        .then_some(path)
}

/// `server restore`: unpack a `server backup` archive over the data
/// directory — the database and the blobs. Refuses while the server
/// holds the database (the `-wal` file exists) unless forced. The
/// current database, if any, is kept beside as `<file>.before-restore`.
///
/// # Errors
/// The archive is missing or not a backup, the server is running, or
/// an I/O failure.
pub fn restore_from_tar(
    db_path: &Path,
    archive: &Path,
    force: bool,
) -> Result<RestoreReport, PersistError> {
    if !archive.is_file() {
        return Err(PersistError::Missing(archive.to_path_buf()));
    }
    let io_err = |e: std::io::Error| PersistError::Io(db_path.to_path_buf(), e);
    if sidecar(db_path, "-wal").exists() && !force {
        return Err(PersistError::Locked(db_path.to_path_buf()));
    }
    let dir = db_path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(io_err)?;
    let file = File::open(archive).map_err(|e| PersistError::Io(archive.to_path_buf(), e))?;
    let mut tar = tar::Archive::new(file);
    let mut report = RestoreReport::default();
    // Unpack into a staging directory first: a bad archive must not
    // leave half a database behind.
    let staging = dir.join(format!(".restore-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(io_err)?;
    let result = (|| -> Result<(), PersistError> {
        for entry in tar
            .entries()
            .map_err(|e| PersistError::Io(archive.to_path_buf(), e))?
        {
            let mut entry = entry.map_err(|e| PersistError::Io(archive.to_path_buf(), e))?;
            let path = entry
                .path()
                .map_err(|e| PersistError::Io(archive.to_path_buf(), e))?
                .into_owned();
            let name = path.to_string_lossy().to_string();
            if name == "baucord.db" {
                entry.unpack(staging.join("baucord.db")).map_err(io_err)?;
                report.database = true;
            } else if let Some((folder, rest)) = name
                .strip_prefix("blobs/")
                .map(|r| ("blobs", r))
                .or_else(|| name.strip_prefix("recordings/").map(|r| ("recordings", r)))
                && let Some(rest) = plain_relative(rest)
            {
                let target = staging.join(folder).join(rest);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(io_err)?;
                }
                if entry.header().entry_type().is_file() {
                    entry.unpack(&target).map_err(io_err)?;
                    if folder == "blobs" {
                        report.blobs += 1;
                    }
                }
            }
        }
        if !report.database {
            return Err(PersistError::NotABackup(archive.to_path_buf()));
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    // Swap in: the old database is kept beside, blobs replaced whole.
    if db_path.is_file() {
        let kept = sidecar(db_path, ".before-restore");
        fs::rename(db_path, &kept).map_err(io_err)?;
        report.kept = Some(kept);
    }
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(sidecar(db_path, suffix));
    }
    fs::rename(staging.join("baucord.db"), db_path).map_err(io_err)?;
    let blobs = blobs_dir(db_path);
    let _ = fs::remove_dir_all(&blobs);
    if staging.join("blobs").is_dir() {
        fs::rename(staging.join("blobs"), &blobs).map_err(io_err)?;
    }
    let spool = spool_dir(&blobs);
    let _ = fs::remove_dir_all(&spool);
    if staging.join("recordings").is_dir() {
        fs::rename(staging.join("recordings"), &spool).map_err(io_err)?;
    }
    let _ = fs::remove_dir_all(&staging);
    Ok(report)
}

/// What `server restore` put in place.
#[derive(Debug, Default)]
pub struct RestoreReport {
    pub database: bool,
    pub blobs: usize,
    /// Where the previous database went.
    pub kept: Option<PathBuf>,
}

/// `server db prune`: the hourly retention pass, now. Refuses while
/// the server holds the database, so this one may migrate it first.
///
/// # Errors
/// No database, the server is running, or a `SQLite` failure.
pub fn cli_prune(db_path: &Path, retention: Retention) -> Result<u64, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    if sidecar(db_path, "-wal").exists() {
        return Err(PersistError::Locked(db_path.to_path_buf()));
    }
    let (db, _) = Sqlite::open(db_path)?;
    let removed = db.prune(super::wall_now(), retention)?;
    db.close();
    Ok(removed)
}

/// `server backup <file.tar>`: a consistent snapshot of the database
/// through `SQLite`'s online backup API (a plain copy of a WAL database
/// is not safe) plus the `blobs/` directory, in one archive — either
/// half alone restores to dangling references.
///
/// # Errors
/// No database at `db_path`, a `SQLite` failure, or an archive I/O error.
pub fn backup_to_tar(db_path: &Path, out: &Path) -> Result<BackupReport, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let src = Connection::open(db_path)?;
    src.busy_timeout(BUSY_TIMEOUT)?;
    let snapshot = out.with_extension(format!("snapshot-{}.db", std::process::id()));
    let _ = fs::remove_file(&snapshot);
    // One read transaction, whole: the online backup API copies in
    // steps and starts over whenever another connection commits, which
    // a running server does every few seconds.
    let copied = src.execute(
        "VACUUM INTO ?1",
        params![snapshot.to_string_lossy().into_owned()],
    );
    drop(src);

    let result = copied
        .map_err(PersistError::from)
        .and_then(|_| write_archive(db_path, &snapshot, out));
    // Best effort: the snapshot is scratch either way.
    let _ = fs::remove_file(&snapshot);
    result
}

/// The archive itself. On an error `out` is removed: half an archive
/// must not pass for a backup.
fn write_archive(
    db_path: &Path,
    snapshot: &Path,
    out: &Path,
) -> Result<BackupReport, PersistError> {
    let archive_err = |e: io::Error| PersistError::Archive(out.to_path_buf(), e);
    let file = File::create(out).map_err(archive_err)?;
    fill_archive(file, db_path, snapshot).map_err(|e| {
        // Only a file made here: `/dev/stdout` is a link, and stays.
        if fs::symlink_metadata(out).is_ok_and(|m| m.is_file()) {
            let _ = fs::remove_file(out);
        }
        archive_err(e)
    })
}

fn fill_archive(file: File, db_path: &Path, snapshot: &Path) -> io::Result<BackupReport> {
    let mut tar = tar::Builder::new(file);
    tar.append_path_with_name(snapshot, "baucord.db")?;
    let blobs = blobs_dir(db_path);
    // Recordings still being written (or parked by a stop): the next
    // start finishes them from these. Before the blobs, because a
    // recording that ends meanwhile moves there: the other order could
    // miss it in both.
    append_tree(
        &mut tar,
        &spool_dir(&blobs),
        Path::new("recordings"),
        |_| true,
    )?;
    // A `.part` here is an upload half written, which no row names. In
    // the spool every file is one, and wanted.
    let blob_files = append_tree(&mut tar, &blobs, Path::new("blobs"), |path| {
        path.extension().is_none_or(|e| e != "part")
    })?;
    tar.into_inner()?.sync_all()?;
    let db_bytes = fs::metadata(snapshot).map_or(0, |m| m.len());
    Ok(BackupReport {
        db_bytes,
        blob_files,
    })
}

/// Append the files under `dir`, at any depth, as `name/…`, and say how
/// many. A running server writes and removes files here meanwhile: one
/// that is gone by its turn is passed over, and so is a missing `dir`.
fn append_tree(
    tar: &mut tar::Builder<File>,
    dir: &Path,
    name: &Path,
    wanted: fn(&Path) -> bool,
) -> io::Result<usize> {
    let mut files = 0;
    let mut folders = vec![(dir.to_path_buf(), name.to_path_buf())];
    while let Some((dir, name)) = folders.pop() {
        let Some(entries) = unless_gone(fs::read_dir(&dir))? else {
            continue;
        };
        if unless_gone(tar.append_dir(&name, &dir))?.is_none() {
            continue;
        }
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let name = name.join(entry.file_name());
            // Through links, as an operator may have moved a folder to
            // another disk.
            let Some(meta) = unless_gone(fs::metadata(&path))? else {
                continue;
            };
            if meta.is_dir() {
                folders.push((path, name));
            } else if meta.is_file()
                && wanted(&path)
                && let Some(file) = unless_gone(File::open(&path))?
            {
                let meta = file.metadata()?;
                append_exact(tar, &name, &meta, file)?;
                files += 1;
            }
        }
    }
    Ok(files)
}

/// Append `data` as exactly the length its header says, whatever the
/// file does meanwhile: cut where it grew (a recording being written),
/// filled with zeros where it shrank. One byte more or less and every
/// entry after it is unreadable, and `restore` refuses the archive.
fn append_exact(
    tar: &mut tar::Builder<File>,
    name: &Path,
    meta: &fs::Metadata,
    data: impl Read,
) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_metadata(meta);
    tar.append_data(
        &mut header,
        name,
        data.chain(io::repeat(0)).take(meta.len()),
    )
}

/// `None` for something removed before it could be read.
fn unless_gone<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Where blobs live: `blobs/` next to the database file (spec §1).
#[must_use]
pub fn blobs_dir(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .map_or_else(|| PathBuf::from("blobs"), |dir| dir.join("blobs"))
}

/// What `backup_to_tar` archived.
#[derive(Debug, Clone, Copy)]
pub struct BackupReport {
    pub db_bytes: u64,
    pub blob_files: usize,
}

/// `server invite create`: mint a code straight into the database.
/// A running server notices within 2 s (`data_version`).
///
/// # Errors
/// No database at `db_path`, an unknown role, or a `SQLite` failure.
pub fn cli_create_invite(
    db_path: &Path,
    role: u32,
    ttl_ms: Option<u64>,
    max_uses: Option<u32>,
) -> Result<(String, InviteRecord), PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_current(db_path)?;
    let known_role: Option<i64> = db
        .conn
        .query_row(
            "SELECT role_id FROM roles WHERE role_id = ?1",
            params![role],
            |r| r.get(0),
        )
        .optional()?;
    if known_role.is_none() {
        return Err(PersistError::UnknownRole(role));
    }
    let now = super::wall_now();
    let code = crate::policy::generate_invite_code();
    let invite = InviteRecord {
        created_by: None,
        created_at: now,
        expires_at: ttl_ms.map(|ttl| now.saturating_add(ttl)),
        max_uses,
        uses: 0,
        grants_role: role,
        revoked_at: None,
    };
    db.insert_invite(&code, &invite)?;
    db.insert_audit(&AuditRow {
        ts: now,
        actor: None,
        action: "invite.create".to_string(),
        target: Some(code.clone()),
        detail: Some(format!(
            "cli: role {role}, max_uses {max_uses:?}, ttl_ms {ttl_ms:?}"
        )),
    })?;
    db.close();
    Ok((code, invite))
}

/// `server user list` and friends: the policy tables as they stand,
/// read without writing.
///
/// # Errors
/// No database at `db_path`, or a `SQLite` failure.
pub fn cli_load_policy(db_path: &Path) -> Result<Policy, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_read_only(db_path)?;
    let policy = db.load_policy()?;
    db.close();
    Ok(policy)
}

/// A user named on the command line: a name of record
/// (case-insensitive), or a user id in hex — the full 64 digits or a
/// prefix of at least 8 that matches exactly one user. Several people
/// with the same name are told apart by their ids.
///
/// # Errors
/// No database, no such user, or an ambiguous name.
pub fn cli_find_user(db_path: &Path, who: &str) -> Result<([u8; 32], Policy), PersistError> {
    let policy = cli_load_policy(db_path)?;
    let who = who.trim();
    let lower = who.to_ascii_lowercase();
    let looks_hex = lower.len() >= 8 && lower.bytes().all(|b| b.is_ascii_hexdigit());
    let mut matches: Vec<[u8; 32]> = if looks_hex {
        policy
            .users
            .keys()
            .filter(|id| hex(*id).starts_with(&lower))
            .copied()
            .collect()
    } else {
        Vec::new()
    };
    if matches.is_empty() {
        matches = policy
            .users
            .iter()
            .filter(|(_, u)| u.name.eq_ignore_ascii_case(who))
            .map(|(id, _)| *id)
            .collect();
    }
    match matches.as_slice() {
        [one] => Ok((*one, policy)),
        [] => Err(PersistError::NoSuchUser(who.to_string())),
        many => {
            let now = super::wall_now();
            let mut lines: Vec<String> = many
                .iter()
                .filter_map(|id| policy.users.get(id).map(|u| (id, u)))
                .map(|(id, u)| {
                    let roles: Vec<&str> = u
                        .roles
                        .iter()
                        .filter_map(|r| policy.roles.get(r))
                        .map(|r| r.name.as_str())
                        .collect();
                    let ago = now.saturating_sub(u.last_seen) / 60_000;
                    format!(
                        "{} ({}, last seen {} min ago)",
                        hex(&id[..8]),
                        if roles.is_empty() {
                            "no roles".to_string()
                        } else {
                            roles.join(",")
                        },
                        ago
                    )
                })
                .collect();
            lines.sort();
            Err(PersistError::Ambiguous(who.to_string(), lines))
        }
    }
}

pub use protocol::parse_hex_id;

/// Hex of a byte slice.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// `server user grant|revoke`: replace a user's role set. The last
/// admin keeps `admin`. A running server picks it up within 2 s.
///
/// # Errors
/// No database, an unknown role, or the last admin.
pub fn cli_set_roles(
    db_path: &Path,
    user_id: &[u8; 32],
    roles: &[u32],
) -> Result<(), PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_current(db_path)?;
    let policy = db.load_policy()?;
    for role in roles {
        if !policy.roles.contains_key(role) {
            return Err(PersistError::UnknownRole(*role));
        }
    }
    let admin_bit = protocol::permissions::ADMIN;
    let new_perms = roles
        .iter()
        .filter_map(|r| policy.roles.get(r))
        .fold(0, |acc, r| acc | r.permissions);
    let was_admin = protocol::permissions::has(policy.permissions_of(user_id), admin_bit);
    let others = policy
        .users
        .keys()
        .filter(|u| *u != user_id)
        .any(|u| protocol::permissions::has(policy.permissions_of(u), admin_bit));
    if was_admin && !protocol::permissions::has(new_perms, admin_bit) && !others {
        return Err(PersistError::LastAdmin);
    }
    let before: Vec<u32> = policy
        .users
        .get(user_id)
        .map(|u| u.roles.iter().copied().collect())
        .unwrap_or_default();
    let now = super::wall_now();
    for role in &before {
        if !roles.contains(role) {
            db.revoke_role(user_id, *role)?;
        }
    }
    for role in roles {
        if !before.contains(role) {
            db.grant_role(user_id, *role, None, now)?;
        }
    }
    db.insert_audit(&AuditRow {
        ts: now,
        actor: None,
        action: "user.roles".to_string(),
        target: Some(hex(&user_id[..8])),
        detail: Some(format!("cli: {roles:?}")),
    })?;
    db.close();
    Ok(())
}

/// What `server role edit` changes; `None` keeps the current value.
/// The rank is never given: it follows the permissions
/// (`permissions::derived_rank`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RoleEdit {
    pub name: Option<String>,
    pub permissions: Option<u64>,
    pub icon: Option<String>,
    pub color: Option<u32>,
}

/// The rules a custom role obeys (spec §4): a strict name that is not
/// a built-in's, no `ADMIN` bit, a glyph from the list.
fn check_custom_role(name: &str, permissions: u64, icon: &str) -> Result<(), PersistError> {
    use protocol::permissions as p;
    if !p::valid_custom_role_name(name) {
        return Err(PersistError::BadRoleName(name.to_string()));
    }
    if p::has(permissions, p::ADMIN) {
        return Err(PersistError::AdminBit);
    }
    if !p::valid_role_icon(icon) {
        return Err(PersistError::BadIcon(icon.to_string()));
    }
    Ok(())
}

/// A role named on the command line: a name (case-insensitive) or an
/// id.
fn find_role(policy: &Policy, who: &str) -> Result<u32, PersistError> {
    let lower = who.trim().to_ascii_lowercase();
    if let Some((id, _)) = policy.roles.iter().find(|(_, r)| r.name == lower) {
        return Ok(*id);
    }
    lower
        .parse::<u32>()
        .ok()
        .filter(|id| policy.roles.contains_key(id))
        .ok_or_else(|| PersistError::NoSuchRole(who.trim().to_string()))
}

/// `server role create`: a custom role with a permission set; its rank
/// follows from the set. A running server picks it up within 2 s and
/// tells every client the new table.
///
/// # Errors
/// No database, a bad name or permission set, a name in use, or a
/// `SQLite` failure.
pub fn cli_role_create(
    db_path: &Path,
    name: &str,
    permissions: u64,
    icon: &str,
    color: u32,
) -> Result<u32, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    check_custom_role(name, permissions, icon)?;
    let rank = protocol::permissions::derived_rank(permissions);
    let db = Sqlite::open_current(db_path)?;
    let policy = db.load_policy()?;
    if policy.roles.values().any(|r| r.name == name) {
        db.close();
        return Err(PersistError::RoleNameTaken(name.to_string()));
    }
    // The panel's cap, kept here too.
    if policy.roles.len() >= crate::policy::MAX_ROLES {
        db.close();
        return Err(PersistError::TooManyRoles(crate::policy::MAX_ROLES));
    }
    let id = db.create_role(name, permissions, rank, icon, color)?;
    db.insert_audit(&AuditRow {
        ts: super::wall_now(),
        actor: None,
        action: "role.create".to_string(),
        target: Some(id.to_string()),
        detail: Some(format!(
            "cli: {name} rank {rank} permissions {permissions:#x}"
        )),
    })?;
    db.close();
    Ok(id)
}

/// `server role edit`: change a custom role's name or permissions (the
/// rank follows). Built-ins are refused: their sets come from the
/// binary and are rewritten at every start.
///
/// # Errors
/// No database or role, a built-in, a bad value, or a `SQLite` failure.
pub fn cli_role_edit(db_path: &Path, who: &str, edit: &RoleEdit) -> Result<u32, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_current(db_path)?;
    let policy = db.load_policy()?;
    let id = find_role(&policy, who)?;
    let current = &policy.roles[&id];
    if current.builtin {
        db.close();
        return Err(PersistError::BuiltinRole(current.name.clone()));
    }
    let name = edit.name.clone().unwrap_or_else(|| current.name.clone());
    let permissions = edit.permissions.unwrap_or(current.permissions);
    let icon = edit.icon.clone().unwrap_or_else(|| current.icon.clone());
    let color = edit.color.unwrap_or(current.color);
    check_custom_role(&name, permissions, &icon)?;
    let rank = protocol::permissions::derived_rank(permissions);
    if name != current.name && policy.roles.values().any(|r| r.name == name) {
        db.close();
        return Err(PersistError::RoleNameTaken(name));
    }
    db.update_role(id, &name, permissions, rank, &icon, color)?;
    db.insert_audit(&AuditRow {
        ts: super::wall_now(),
        actor: None,
        action: "role.edit".to_string(),
        target: Some(id.to_string()),
        detail: Some(format!(
            "cli: {name} rank {rank} permissions {permissions:#x}"
        )),
    })?;
    db.close();
    Ok(id)
}

/// `server role delete`: remove a custom role; whoever held it loses
/// it (their session's permissions refresh within 2 s).
///
/// # Errors
/// No database or role, a built-in, or a `SQLite` failure.
pub fn cli_role_delete(db_path: &Path, who: &str) -> Result<(u32, String), PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_current(db_path)?;
    let policy = db.load_policy()?;
    let id = find_role(&policy, who)?;
    let role = &policy.roles[&id];
    if role.builtin {
        db.close();
        return Err(PersistError::BuiltinRole(role.name.clone()));
    }
    let name = role.name.clone();
    db.delete_role(id, super::wall_now())?;
    db.insert_audit(&AuditRow {
        ts: super::wall_now(),
        actor: None,
        action: "role.delete".to_string(),
        target: Some(id.to_string()),
        detail: Some(format!("cli: {name}")),
    })?;
    db.close();
    Ok((id, name))
}

/// `server user kick`: forget a user's device keys and roles, so they
/// need a new invite. A running server closes the session within 2 s.
///
/// # Errors
/// No database, or a `SQLite` failure.
pub fn cli_kick(db_path: &Path, user_id: &[u8; 32], reason: &str) -> Result<(), PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_current(db_path)?;
    let policy = db.load_policy()?;
    db.delete_user_keys(user_id)?;
    if let Some(u) = policy.users.get(user_id) {
        for role in &u.roles {
            db.revoke_role(user_id, *role)?;
        }
    }
    db.insert_audit(&AuditRow {
        ts: super::wall_now(),
        actor: None,
        action: "user.kick".to_string(),
        target: Some(hex(&user_id[..8])),
        detail: Some(format!("cli: {reason}")),
    })?;
    db.close();
    Ok(())
}

/// `server user purge`: delete a person and their messages; one audit
/// line remains (spec §8).
///
/// # Errors
/// No database, or a `SQLite` failure.
pub fn cli_purge(db_path: &Path, user_id: &[u8; 32]) -> Result<(), PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_current(db_path)?;
    // Other people's files only their conversations with this user
    // pointed at go too (the running server does the same on its
    // `Notice::RefsReleased`).
    for (blob, _) in db.purge_user(user_id)? {
        let refs: Option<i64> = db
            .conn
            .query_row(
                "SELECT refs FROM blobs WHERE blob_id = ?1",
                params![blob],
                |r| r.get(0),
            )
            .optional()?;
        if refs == Some(0) {
            db.delete_blob(&blob)?;
        }
    }
    db.insert_audit(&AuditRow {
        ts: super::wall_now(),
        actor: None,
        action: "user.purge".to_string(),
        target: Some(hex(&user_id[..8])),
        detail: Some("cli".to_string()),
    })?;
    db.close();
    Ok(())
}

/// One stored telemetry sample, the queryable columns (spec §9).
#[derive(Debug, Clone)]
pub struct TelemetryLine {
    pub ts: WallMs,
    pub rtt_ms: u32,
    pub path_loss: f32,
    pub voice_loss: Option<f32>,
    pub groups_behind: Option<u64>,
    pub rung: Option<u32>,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
}

/// `server telemetry <who>`: the newest `limit` samples of a user
/// since `since` (ms since the epoch), newest last.
///
/// # Errors
/// No database, or a `SQLite` failure.
pub fn cli_telemetry(
    db_path: &Path,
    user_id: &[u8; 32],
    since: WallMs,
    limit: u32,
) -> Result<Vec<TelemetryLine>, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_read_only(db_path)?;
    let mut stmt = db.conn.prepare(
        "SELECT ts, rtt_ms, path_loss, voice_loss, groups_behind, rung, input_device,
                output_device
         FROM telemetry_samples WHERE user_id = ?1 AND ts >= ?2
         ORDER BY ts DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![user_id, ordered(since), i64::from(limit)], |r| {
        Ok(TelemetryLine {
            ts: unordered(r.get(0)?),
            rtt_ms: r.get(1)?,
            path_loss: r.get(2)?,
            voice_loss: r.get(3)?,
            groups_behind: r.get::<_, Option<i64>>(4)?.map(unordered),
            rung: r.get(5)?,
            input_device: r.get(6)?,
            output_device: r.get(7)?,
        })
    })?;
    let mut lines: Vec<TelemetryLine> = rows.collect::<Result<_, _>>()?;
    drop(stmt);
    db.close();
    lines.reverse();
    Ok(lines)
}

/// `server user ban`, `server user mute`: add a restriction. The
/// id is assigned here; a running server picks the row up within 2 s
/// and removes a live session if it is a `server` one.
///
/// # Errors
/// No database, or a `SQLite` failure.
pub fn cli_restrict(db_path: &Path, mut restriction: Restriction) -> Result<u64, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    // The panel's cap on the reason, kept here too: it rides in every restriction list.
    if restriction.reason.len() > protocol::MAX_ADMIN_REASON_BYTES {
        restriction.reason = protocol::truncate_on_char_boundary(
            &restriction.reason,
            protocol::MAX_ADMIN_REASON_BYTES,
        );
    }
    let db = Sqlite::open_current(db_path)?;
    let policy = db.load_policy()?;
    restriction.id = policy.next_restriction_id;
    restriction.created_at = super::wall_now();
    db.insert_restriction(&restriction)?;
    db.insert_audit(&AuditRow {
        ts: restriction.created_at,
        actor: None,
        action: "restrict".to_string(),
        target: restriction
            .user_id
            .map(|u| hex(&u[..8]))
            .or_else(|| restriction.key_hash.map(|k| hex(&k[..8]))),
        detail: Some(format!(
            "cli: {} until {:?}: {}",
            restriction.kind.name(),
            restriction.until,
            restriction.reason
        )),
    })?;
    db.close();
    Ok(restriction.id)
}

/// `server restriction lift ID`. Returns whether it existed.
///
/// # Errors
/// No database, or a `SQLite` failure.
pub fn cli_lift_restriction(db_path: &Path, id: u64) -> Result<bool, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_current(db_path)?;
    let changed = db.conn.execute(
        "DELETE FROM restrictions WHERE id = ?1",
        params![ordered(id)],
    )?;
    if changed > 0 {
        db.insert_audit(&AuditRow {
            ts: super::wall_now(),
            actor: None,
            action: "restriction.lift".to_string(),
            target: Some(id.to_string()),
            detail: Some("cli".to_string()),
        })?;
    }
    db.close();
    Ok(changed > 0)
}

/// `server key link|unlink`: attach a key to a user, or retire it.
///
/// # Errors
/// No database, or a `SQLite` failure.
pub fn cli_set_key(
    db_path: &Path,
    key_hash: &[u8; 32],
    link_to: Option<&[u8; 32]>,
) -> Result<bool, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_current(db_path)?;
    let policy = db.load_policy()?;
    let now = super::wall_now();
    let existing = policy.keys.get(key_hash).cloned();
    let (record, action) = if let Some(user) = link_to {
        (
            KeyRecord {
                user_id: *user,
                added_at: existing.as_ref().map_or(now, |k| k.added_at),
                last_seen: now,
                retired_at: None,
            },
            "key.link",
        )
    } else {
        let Some(mut key) = existing else {
            db.close();
            return Ok(false);
        };
        key.retired_at = Some(now);
        (key, "key.unlink")
    };
    db.upsert_key(key_hash, &record)?;
    db.insert_audit(&AuditRow {
        ts: now,
        actor: None,
        action: action.to_string(),
        target: Some(hex(&key_hash[..8])),
        detail: Some("cli".to_string()),
    })?;
    db.close();
    Ok(true)
}

/// `server invite list`: every code, newest first.
///
/// # Errors
/// No database at `db_path`, or a `SQLite` failure.
pub fn cli_list_invites(db_path: &Path) -> Result<Vec<(String, InviteRecord)>, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_read_only(db_path)?;
    let policy = db.load_policy()?;
    db.close();
    let mut invites: Vec<(String, InviteRecord)> = policy.invites.into_iter().collect();
    invites.sort_by(|a, b| {
        b.1.created_at
            .cmp(&a.1.created_at)
            .then_with(|| a.0.cmp(&b.0))
    });
    Ok(invites)
}

/// `server invite revoke CODE`. Returns whether the code existed and
/// was not already revoked.
///
/// # Errors
/// No database at `db_path`, or a `SQLite` failure.
pub fn cli_revoke_invite(db_path: &Path, code: &str) -> Result<bool, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    let db = Sqlite::open_current(db_path)?;
    let now = super::wall_now();
    let changed = db.conn.execute(
        "UPDATE invites SET revoked_at = ?2 WHERE code = ?1 AND revoked_at IS NULL",
        params![code, ordered(now)],
    )?;
    if changed > 0 {
        db.insert_audit(&AuditRow {
            ts: now,
            actor: None,
            action: "invite.revoke".to_string(),
            target: Some(code.to_string()),
            detail: Some("cli".to_string()),
        })?;
    }
    db.close();
    Ok(changed > 0)
}

/// `server db check`: integrity, schema version and row counts. Opens
/// the file as-is and read-only — no migration is applied.
///
/// # Errors
/// No database at `db_path`, or a `SQLite` failure.
pub fn check(db_path: &Path) -> Result<CheckReport, PersistError> {
    if !db_path.is_file() {
        return Err(PersistError::Missing(db_path.to_path_buf()));
    }
    // Before `conn`, so it runs after the connection closed.
    let _tidy = WalTidy {
        db_path: db_path.to_path_buf(),
    };
    let conn = connect_read_only(db_path)?;
    let mut integrity_stmt = conn.prepare("PRAGMA integrity_check")?;
    let integrity: Vec<String> = integrity_stmt
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    drop(integrity_stmt);
    let schema_version: Option<u32> = conn
        .query_row("SELECT version FROM schema_version", [], |row| row.get(0))
        .optional()
        .unwrap_or(None);
    let mut counts = Vec::with_capacity(COUNTED_TABLES.len());
    for table in COUNTED_TABLES {
        // Table names come from our own constant list, never from input.
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap_or(-1);
        counts.push((*table, count));
    }
    let file_bytes = fs::metadata(db_path).map_or(0, |m| m.len());
    let unlisted = unlisted_blob_files(&conn, &blobs_dir(db_path));
    Ok(CheckReport {
        integrity,
        schema_version,
        supported_version: SCHEMA_VERSION,
        counts,
        file_bytes,
        unlisted,
    })
}

/// Files in `blobs/` no row names: what a crash between the file and
/// its row leaves, which nothing else ever finds. Listed, not
/// removed: the admin decides.
fn unlisted_blob_files(conn: &Connection, blobs: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(blobs) else {
        return Vec::new();
    };
    let Ok(mut known) = conn.prepare("SELECT 1 FROM blobs WHERE blob_id = ?1") else {
        return Vec::new();
    };
    let mut unlisted: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| {
            let id: Option<[u8; 32]> = (name.len() == 64)
                .then(|| {
                    let mut id = [0u8; 32];
                    for (i, byte) in id.iter_mut().enumerate() {
                        *byte = u8::from_str_radix(name.get(2 * i..2 * i + 2)?, 16).ok()?;
                    }
                    Some(id)
                })
                .flatten();
            id.is_none_or(|id| !known.exists(params![id]).unwrap_or(true))
        })
        .collect();
    unlisted.sort();
    unlisted
}

/// What `check` found.
#[derive(Debug, Clone)]
pub struct CheckReport {
    /// `["ok"]` when `SQLite` found nothing wrong; otherwise one line per
    /// problem.
    pub integrity: Vec<String>,
    /// `None` if the file has no `schema_version` table (not a baucord
    /// database, or an empty file).
    pub schema_version: Option<u32>,
    pub supported_version: u32,
    /// Rows per table; `-1` where the table does not exist.
    pub counts: Vec<(&'static str, i64)>,
    pub file_bytes: u64,
    /// Files in `blobs/` that no row names.
    pub unlisted: Vec<String>,
}

impl CheckReport {
    /// Integrity passed and the schema is one this build can open.
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.integrity.as_slice() == ["ok"]
            && self
                .schema_version
                .is_some_and(|v| v <= self.supported_version)
    }
}

// ── Recordings (1.5, migration 8) ───────────────────────────────────────

/// A recording as it starts: its row before it has a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingRow {
    pub rec_id: u64,
    pub channel: String,
    pub started_at: WallMs,
    pub started_by: Option<UserId>,
    pub starter: String,
    pub sample_rate: u32,
}

/// A recording as it ends: the file the recorder made, moved into the
/// blob store already, and why it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingEnd {
    pub rec_id: u64,
    pub duration_ms: u64,
    pub stopped_by: Option<UserId>,
    pub reason: protocol::recording::RecordingStopReason,
    /// `None`: the recorder made no file (a write failed); the row is
    /// closed with nothing to list.
    pub file: Option<RecordingFile>,
}

/// A finished recording's file in the blob store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingFile {
    pub blob_id: [u8; 32],
    pub size: u64,
    pub name: String,
    pub created_at: WallMs,
}

/// What the tick needs about recordings at startup.
#[derive(Debug, Clone, Default)]
pub struct RecordingState {
    /// One past the highest recording id ever used.
    pub next_rec_id: u64,
    /// Who may fetch each recording's file.
    pub access: HashMap<[u8; 32], std::collections::HashSet<UserId>>,
    /// Each finished recording's file.
    pub blob_of: HashMap<u64, [u8; 32]>,
    /// Each transcribed recording's transcript files (1.7.0).
    pub files_of: HashMap<u64, Vec<protocol::recording::TranscriptFile>>,
}

/// Where recordings are spooled while they run: `recordings/` beside
/// `blobs/`; for an in-memory database's temporary blob folder, a
/// folder of its own per open, so tests in one process never share
/// a spool.
fn spool_dir(blobs: &Path) -> PathBuf {
    if blobs.file_name().is_some_and(|n| n == "blobs") {
        blobs.with_file_name("recordings")
    } else {
        let n: u64 = rand::random();
        blobs.with_file_name(format!(
            "{}-recordings-{n:x}",
            blobs
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or("baucord")
        ))
    }
}

impl Sqlite {
    /// The blob store's directory.
    #[must_use]
    pub fn blobs_path(&self) -> &Path {
        &self.blobs
    }

    /// # Errors
    /// `SQLite` failure.
    pub fn insert_recording(&self, row: &RecordingRow) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO recordings (rec_id, channel, started_at, started_by, starter, sample_rate)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                ordered(row.rec_id),
                row.channel,
                ordered(row.started_at),
                row.started_by,
                row.starter,
                i64::from(row.sample_rate)
            ],
        )?;
        // The highest id ever used, kept apart from the rows retention
        // removes: an emptied table started again at 1.
        self.conn.execute(
            "INSERT INTO counters (name, value) VALUES ('rec_id', ?1)
             ON CONFLICT(name) DO UPDATE SET value = MAX(value, excluded.value)",
            params![ordered(row.rec_id)],
        )?;
        Ok(())
    }

    /// These users were recorded: they may fetch the file once it is
    /// there.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn grant_recording(&self, rec_id: u64, users: &[UserId]) -> Result<(), rusqlite::Error> {
        let mut stmt = self.conn.prepare_cached(
            "INSERT OR IGNORE INTO recording_access (rec_id, user_id) VALUES (?1, ?2)",
        )?;
        for user in users {
            stmt.execute(params![ordered(rec_id), user])?;
        }
        Ok(())
    }

    /// Close a recording: its file joins the blob store (one reference,
    /// the recording's own) and the row says how it ended.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn finish_recording(&self, end: &RecordingEnd) -> Result<(), rusqlite::Error> {
        let tx = self.scope()?;
        if let Some(file) = &end.file {
            tx.execute(
                "INSERT INTO blobs (blob_id, mime, size, name, created_by, created_at, refs)
                 VALUES (?1, 'audio/wav', ?2, ?3, NULL, ?4, 1)
                 ON CONFLICT(blob_id) DO UPDATE SET refs = refs + 1",
                params![
                    file.blob_id,
                    i64::try_from(file.size).unwrap_or(i64::MAX),
                    file.name,
                    ordered(file.created_at)
                ],
            )?;
        }
        tx.execute(
            "UPDATE recordings SET duration_ms = ?2, stopped_by = ?3, stop_reason = ?4,
                                   size = ?5, blob_id = ?6
             WHERE rec_id = ?1",
            params![
                ordered(end.rec_id),
                ordered(end.duration_ms),
                end.stopped_by,
                i64::from(end.reason.code()),
                end.file
                    .as_ref()
                    .map_or(0, |f| i64::try_from(f.size).unwrap_or(i64::MAX)),
                end.file.as_ref().map(|f| f.blob_id)
            ],
        )?;
        tx.commit()
    }

    /// A recording's transcript (1.7.0): its files join the blob store,
    /// one reference each, the row here.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn add_recording_files(
        &self,
        rec_id: u64,
        files: &[protocol::recording::TranscriptFile],
        created_at: WallMs,
    ) -> Result<(), rusqlite::Error> {
        let tx = self.scope()?;
        for file in files {
            let size = i64::try_from(file.size).unwrap_or(i64::MAX);
            // A row already there holds its reference already.
            let added = tx.execute(
                "INSERT OR IGNORE INTO recording_files (rec_id, blob_id, name, mime, size)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    ordered(rec_id),
                    file.blob_id,
                    file.file_name,
                    file.mime,
                    size
                ],
            )?;
            if added == 0 {
                continue;
            }
            tx.execute(
                "INSERT INTO blobs (blob_id, mime, size, name, created_by, created_at, refs)
                 VALUES (?1, ?2, ?3, ?4, NULL, ?5, 1)
                 ON CONFLICT(blob_id) DO UPDATE SET refs = refs + 1",
                params![
                    file.blob_id,
                    file.mime,
                    size,
                    file.file_name,
                    ordered(created_at)
                ],
            )?;
        }
        tx.commit()
    }

    /// Take a recording off one user's list.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn remove_recording_access(
        &self,
        rec_id: u64,
        user: &UserId,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "DELETE FROM recording_access WHERE rec_id = ?1 AND user_id = ?2",
            params![ordered(rec_id), user],
        )?;
        // The last person who could fetch it let it go: it goes now,
        // with its files, not at retention, nor never at `retain_days:
        // 0`. The tick forgets it on the same rule.
        let unreachable: bool = self
            .conn
            .query_row(
                "SELECT stop_reason IS NOT NULL
                        AND NOT EXISTS (SELECT 1 FROM recording_access WHERE rec_id = ?1)
                   FROM recordings WHERE rec_id = ?1",
                params![ordered(rec_id)],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false);
        if !unreachable {
            return Ok(());
        }
        let files: Vec<[u8; 32]> = {
            let mut stmt = self.conn.prepare(
                "SELECT blob_id FROM recordings WHERE rec_id = ?1 AND blob_id IS NOT NULL
                 UNION ALL
                 SELECT blob_id FROM recording_files WHERE rec_id = ?1",
            )?;
            stmt.query_map(params![ordered(rec_id)], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        let tx = self.scope()?;
        tx.execute(
            "DELETE FROM recordings WHERE rec_id = ?1",
            params![ordered(rec_id)],
        )?;
        for blob in &files {
            tx.execute(
                "UPDATE blobs SET refs = MAX(refs - 1, 0) WHERE blob_id = ?1",
                params![blob],
            )?;
        }
        tx.commit()?;
        for blob in &files {
            let refs: Option<i64> = self
                .conn
                .query_row(
                    "SELECT refs FROM blobs WHERE blob_id = ?1",
                    params![blob],
                    |r| r.get(0),
                )
                .optional()?;
            if refs == Some(0) {
                self.delete_blob(blob)?;
            }
        }
        Ok(())
    }

    /// Every recording up to `up_to` has been seen by `user`.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn mark_recordings_seen(&self, user: &UserId, up_to: u64) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "UPDATE recording_access SET seen = 1 WHERE user_id = ?1 AND rec_id <= ?2",
            params![user, ordered(up_to)],
        )?;
        Ok(())
    }

    /// One user's finished recordings, newest first: at most `limit`
    /// below `before`, and whether older ones exist.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn recordings_of(
        &self,
        user: &UserId,
        before: Option<u64>,
        limit: u16,
    ) -> Result<(Vec<protocol::recording::RecordingItem>, bool), rusqlite::Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT r.rec_id, r.channel, r.started_at, r.duration_ms, r.starter, r.stop_reason,
                    r.blob_id, r.size, r.sample_rate, a.seen
             FROM recording_access a JOIN recordings r ON r.rec_id = a.rec_id
             WHERE a.user_id = ?1 AND r.blob_id IS NOT NULL AND r.rec_id < ?2
             ORDER BY r.rec_id DESC LIMIT ?3",
        )?;
        let below = before.map_or(i64::MAX, ordered);
        let mut items: Vec<protocol::recording::RecordingItem> = stmt
            .query_map(params![user, below, i64::from(limit) + 1], |r| {
                let rec_id = unordered(r.get(0)?);
                let channel: String = r.get(1)?;
                let started_at = unordered(r.get(2)?);
                let duration_ms = unordered(r.get(3)?);
                Ok(protocol::recording::RecordingItem {
                    rec_id,
                    file_name: protocol::recording::file_name(&channel, started_at, duration_ms),
                    channel,
                    started_at,
                    duration_ms,
                    started_by: r.get(4)?,
                    reason: protocol::recording::RecordingStopReason::from_code(
                        u8::try_from(r.get::<_, i64>(5)?).unwrap_or(u8::MAX),
                    ),
                    blob_id: r.get(6)?,
                    size: u64::try_from(r.get::<_, i64>(7)?).unwrap_or(0),
                    sample_rate: u32::try_from(r.get::<_, i64>(8)?).unwrap_or(0),
                    seen: r.get::<_, i64>(9)? != 0,
                })
            })?
            .collect::<Result<_, _>>()?;
        let more = items.len() > usize::from(limit);
        items.truncate(usize::from(limit));
        Ok((items, more))
    }

    /// The highest recording id and who may fetch which file.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn recording_state(&self) -> Result<RecordingState, rusqlite::Error> {
        let max: i64 = self.conn.query_row(
            "SELECT MAX(
                 COALESCE((SELECT value FROM counters WHERE name = 'rec_id'), 0),
                 COALESCE((SELECT MAX(rec_id) FROM recordings), 0))",
            [],
            |r| r.get(0),
        )?;
        let mut state = RecordingState {
            next_rec_id: unordered(max).saturating_add(1),
            ..RecordingState::default()
        };
        {
            let mut stmt = self
                .conn
                .prepare("SELECT rec_id, blob_id FROM recordings WHERE blob_id IS NOT NULL")?;
            for row in
                stmt.query_map([], |r| Ok((unordered(r.get(0)?), r.get::<_, [u8; 32]>(1)?)))?
            {
                let (rec, blob) = row?;
                state.blob_of.insert(rec, blob);
                state.access.entry(blob).or_default();
            }
        }
        {
            let mut stmt = self.conn.prepare(
                "SELECT rec_id, blob_id, name, mime, size FROM recording_files
                 ORDER BY rec_id, name",
            )?;
            for row in stmt.query_map([], |r| {
                Ok((
                    unordered(r.get(0)?),
                    protocol::recording::TranscriptFile {
                        blob_id: r.get(1)?,
                        file_name: r.get(2)?,
                        mime: r.get(3)?,
                        size: u64::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
                    },
                ))
            })? {
                let (rec, file) = row?;
                state.access.entry(file.blob_id).or_default();
                state.files_of.entry(rec).or_default().push(file);
            }
        }
        // Who may fetch: a recording's people, for its WAV and for its
        // transcript's files.
        let mut stmt = self.conn.prepare(
            "SELECT r.blob_id, a.user_id FROM recording_access a
             JOIN recordings r ON r.rec_id = a.rec_id
             WHERE r.blob_id IS NOT NULL
             UNION ALL
             SELECT f.blob_id, a.user_id FROM recording_access a
             JOIN recording_files f ON f.rec_id = a.rec_id",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, [u8; 32]>(0)?, r.get::<_, UserId>(1)?))
        })? {
            let (blob, user) = row?;
            state.access.entry(blob).or_default().insert(user);
        }
        Ok(state)
    }

    /// The spool folder.
    #[must_use]
    pub fn spool_path(&self) -> &Path {
        &self.spool
    }

    /// Recordings a shutdown or a crash left without their file: each
    /// spool in `recordings/` whose row has no file yet is finished
    /// from what was written (the WAV header patched to the data's
    /// length), hashed and moved into the blob store, and its row
    /// closed — `Interrupted` unless the server had said why it
    /// stopped — so its people find it. A row with no spool is closed
    /// with nothing to list. Run at startup, before the tick.
    ///
    /// # Errors
    /// `SQLite` failure.
    pub fn repair_recordings(&self) -> Result<usize, rusqlite::Error> {
        let open: Vec<(u64, String, u64, u32, Option<i64>, u64)> = {
            let mut stmt = self.conn.prepare(
                "SELECT rec_id, channel, started_at, sample_rate, stop_reason, duration_ms
                 FROM recordings WHERE blob_id IS NULL AND (stop_reason IS NULL OR size = 0)",
            )?;
            stmt.query_map([], |r| {
                Ok((
                    unordered(r.get(0)?),
                    r.get(1)?,
                    unordered(r.get(2)?),
                    u32::try_from(r.get::<_, i64>(3)?).unwrap_or(48_000),
                    r.get(4)?,
                    unordered(r.get(5)?),
                ))
            })?
            .collect::<Result<_, _>>()?
        };
        let mut repaired = 0;
        for (rec_id, channel, started_at, rate, reason, said_ms) in &open {
            let part = crate::recorder::spool_path(&self.spool, *rec_id);
            let finished = match crate::recorder::wav::finish_spool(&part, *rate, &self.blobs) {
                Ok(found) => found,
                Err(e) => {
                    warn!("recording {rec_id} could not be repaired: {e}");
                    None
                }
            };
            if finished.is_none() && reason.is_some() {
                // Closed by the server with nothing written: leave it.
                continue;
            }
            let reason = reason
                .and_then(|r| u8::try_from(r).ok())
                .map_or(protocol::recording::RecordingStopReason::Interrupted, |r| {
                    protocol::recording::RecordingStopReason::from_code(r)
                });
            let file = finished.map(|(blob_id, size, ms)| {
                let ms = if *said_ms > 0 { *said_ms } else { ms };
                RecordingFile {
                    blob_id,
                    size,
                    name: protocol::recording::file_name(channel, *started_at, ms),
                    created_at: started_at.saturating_add(ms),
                }
            });
            let duration_ms = if *said_ms > 0 {
                *said_ms
            } else {
                file.as_ref().map_or(0, |f| {
                    (f.size.saturating_sub(44)) / 2 * 1000 / u64::from((*rate).max(1))
                })
            };
            self.finish_recording(&RecordingEnd {
                rec_id: *rec_id,
                duration_ms,
                stopped_by: None,
                reason,
                file,
            })?;
            repaired += 1;
            info!(
                "recording {rec_id} of '{channel}' finished at startup ({})",
                reason.describe()
            );
        }
        Ok(repaired)
    }

    /// `len` bytes of a blob from `offset`, and its whole size; `None`
    /// when the file is missing. Not verified against the hash — the
    /// receiver checks the whole file at the end.
    #[must_use]
    pub fn read_blob_range(
        &self,
        blob_id: &[u8; 32],
        offset: u64,
        len: usize,
    ) -> Option<(Vec<u8>, u64)> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = File::open(self.blobs.join(hex(blob_id))).ok()?;
        let total = file.metadata().ok()?.len();
        if offset > total {
            return None;
        }
        file.seek(SeekFrom::Start(offset)).ok()?;
        let take = usize::try_from((total - offset).min(len as u64)).unwrap_or(len);
        let mut buf = vec![0u8; take];
        file.read_exact(&mut buf).ok()?;
        Some((buf, total))
    }
}

/// A message as the inbox's one line: whitespace runs (newlines too)
/// as one space, cut to [`protocol::DM_PREVIEW_CHARS`] characters with
/// an ellipsis.
fn preview_line(body: &str) -> String {
    let words: Vec<&str> = body.split_whitespace().collect();
    let line = words.join(" ");
    if line.chars().count() <= protocol::DM_PREVIEW_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(protocol::DM_PREVIEW_CHARS - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_is_one_line_cut_short() {
        assert_eq!(
            super::preview_line("hello\n  there\tyou"),
            "hello there you"
        );
        let long = "x".repeat(protocol::DM_PREVIEW_CHARS + 20);
        let cut = super::preview_line(&long);
        assert_eq!(cut.chars().count(), protocol::DM_PREVIEW_CHARS);
        assert!(cut.ends_with('…'));
        assert_eq!(super::preview_line(""), "");
    }

    #[test]
    fn a_restored_blob_path_stays_in_its_folder() {
        assert!(plain_relative("ab/abcdef").is_some());
        assert!(plain_relative("abcdef").is_some());
        for bad in ["", "/etc/x", "/", "../x", "ab/../../x", "./x", "ab//"] {
            let ok = plain_relative(bad).is_some_and(|p| !p.as_os_str().is_empty());
            // "ab//" normalises to "ab": still inside, still fine.
            if bad == "ab//" {
                assert!(ok);
            } else {
                assert!(!ok, "{bad:?} must be refused");
            }
        }
    }

    fn memory() -> Sqlite {
        Sqlite::open(Path::new(":memory:")).expect("open").0
    }

    fn row(msg_id: u64, body: &str) -> MessageRow {
        MessageRow {
            msg_id,
            conv_id: GENERAL_CONV,
            ts: 1_000 + msg_id,
            user_id: [7u8; 32],
            body: body.to_string(),
            name: String::new(),
            edited: false,
            blob_id: None,
        }
    }

    /// Every role as `(id, name, built in, glyph)`, by id.
    fn roles_in(conn: &Connection) -> Vec<(i64, String, bool, String)> {
        conn.prepare("SELECT role_id, name, builtin, icon FROM roles ORDER BY role_id")
            .expect("prepare")
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows")
    }

    /// A database as a server that stopped at schema `version` left it:
    /// those migrations, then the built-in roles written at its start.
    fn database_at(version: usize) -> Connection {
        let conn = Connection::open_in_memory().expect("open");
        conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
            .expect("version table");
        for sql in &MIGRATIONS[..version] {
            conn.execute_batch(sql).expect("migration");
        }
        conn.execute(
            "INSERT INTO schema_version (version) VALUES (?1)",
            params![u32::try_from(version).expect("a few")],
        )
        .expect("version");
        sync_builtin_roles(&conn).expect("built-ins");
        conn
    }

    #[test]
    fn a_file_database_is_copied_before_it_migrates_and_the_copy_is_kept() {
        let dir = std::env::temp_dir().join(format!("baucord-migrate-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("baucord.db");
        {
            let conn = Connection::open(&path).expect("open");
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .expect("version table");
            for sql in &MIGRATIONS[..8] {
                conn.execute_batch(sql).expect("migration");
            }
            conn.execute("INSERT INTO schema_version (version) VALUES (8)", [])
                .expect("version");
        }
        let mut conn = Connection::open(&path).expect("open");
        migrate(&mut conn).expect("migrate");
        let copy = dir.join("baucord.db.schema-8");
        let version_in = |p: &Path| -> u32 {
            Connection::open(p)
                .expect("open")
                .query_row("SELECT version FROM schema_version", [], |r| r.get(0))
                .expect("version")
        };
        assert_eq!(version_in(&copy), 8, "the copy is the database as it was");
        assert_eq!(version_in(&path), SCHEMA_VERSION);
        // Up to date: nothing is copied again.
        let before = fs::metadata(&copy)
            .expect("copy")
            .modified()
            .expect("mtime");
        migrate(&mut conn).expect("again");
        assert_eq!(
            fs::metadata(&copy)
                .expect("copy")
                .modified()
                .expect("mtime"),
            before
        );
        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_backup_holds_the_database_the_files_and_the_recordings_being_written() {
        let dir = std::env::temp_dir().join(format!("baucord-backup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let db_path = dir.join("data").join("baucord.db");
        {
            let (db, _) = Sqlite::open(&db_path).expect("open");
            db.close();
        }
        let blobs = blobs_dir(&db_path);
        fs::create_dir_all(&blobs).expect("blobs");
        fs::write(blobs.join("aa"), b"file").expect("blob");
        let spool = spool_dir(&blobs);
        fs::create_dir_all(&spool).expect("spool");
        fs::write(spool.join("7.wav"), b"RIFF").expect("spool file");
        let archive = dir.join("backup.tar");
        let report = backup_to_tar(&db_path, &archive).expect("backup");
        assert_eq!(report.blob_files, 1);

        // Lost, then put back.
        fs::remove_dir_all(dir.join("data")).expect("lose it");
        let restored = restore_from_tar(&db_path, &archive, false).expect("restore");
        assert!(restored.database);
        assert_eq!(restored.blobs, 1);
        assert_eq!(fs::read(blobs.join("aa")).expect("blob back"), b"file");
        assert_eq!(fs::read(spool.join("7.wav")).expect("spool back"), b"RIFF");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A stopped database with an empty `blobs/` and `recordings/`
    /// beside it, and a snapshot of it: `(dir, db, snapshot)`.
    fn data_dir(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let (dir, _) = scratch_db(tag);
        let db_path = dir.join("data").join("baucord.db");
        let (db, _) = Sqlite::open(&db_path).expect("open");
        db.close();
        let blobs = blobs_dir(&db_path);
        fs::create_dir_all(&blobs).expect("blobs");
        fs::create_dir_all(spool_dir(&blobs)).expect("spool");
        let snapshot = dir.join("snapshot.db");
        fs::copy(&db_path, &snapshot).expect("snapshot");
        (dir, db_path, snapshot)
    }

    #[test]
    fn a_backup_taken_while_a_recording_grows_restores() {
        use std::io::Write;
        use std::sync::atomic::{AtomicBool, Ordering};

        let (dir, db_path, snapshot) = data_dir("growing");
        let blobs = blobs_dir(&db_path);
        fs::write(blobs.join("aa"), b"file").expect("blob");
        let part = spool_dir(&blobs).join("7.wav.part");
        // Long enough to copy that the appends land in the middle.
        let start = 16 * 1024 * 1024;
        fs::write(&part, vec![1u8; start]).expect("spool");

        let archive = dir.join("backup.tar");
        let done = AtomicBool::new(false);
        let appended = std::sync::Barrier::new(2);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                let mut spool = fs::OpenOptions::new()
                    .append(true)
                    .open(&part)
                    .expect("append");
                spool.write_all(&[2u8; 4096]).expect("first append");
                appended.wait();
                // Bounded, so that a copy to the end of the file ends.
                for _ in 0..16_384 {
                    if done.load(Ordering::Relaxed) {
                        break;
                    }
                    spool.write_all(&[2u8; 4096]).expect("append");
                }
            });
            appended.wait();
            let written = write_archive(&db_path, &snapshot, &archive);
            done.store(true, Ordering::Relaxed);
            written.expect("backup");
        });

        fs::remove_dir_all(dir.join("data")).expect("lose it");
        let restored = restore_from_tar(&db_path, &archive, false).expect("restore");
        assert!(restored.database);
        assert_eq!(restored.blobs, 1, "what follows the spool is readable");
        assert_eq!(fs::read(blobs.join("aa")).expect("blob back"), b"file");
        let spool = fs::read(&part).expect("spool back");
        assert!(spool.len() > start);
        assert!(spool[..start].iter().all(|b| *b == 1));
        assert!(spool[start..].iter().all(|b| *b == 2));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_shrinks_during_a_backup_is_filled_to_its_header() {
        let (dir, _) = scratch_db("shrinking");
        fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("file");
        fs::write(&path, [1u8; 5_000]).expect("file");
        let file = File::open(&path).expect("open");
        let meta = file.metadata().expect("metadata");
        fs::write(&path, [1u8; 10]).expect("shrink");

        let archive = dir.join("a.tar");
        let mut tar = tar::Builder::new(File::create(&archive).expect("create"));
        append_exact(&mut tar, Path::new("first"), &meta, file).expect("append");
        let after = File::open(&path).expect("open");
        let meta = after.metadata().expect("metadata");
        append_exact(&mut tar, Path::new("second"), &meta, after).expect("append");
        tar.into_inner().expect("finish");

        let mut read = tar::Archive::new(File::open(&archive).expect("open"));
        let entries: Vec<(String, Vec<u8>)> = read
            .entries()
            .expect("entries")
            .map(|entry| {
                let mut entry = entry.expect("a readable header");
                let name = entry.path().expect("name").display().to_string();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).expect("bytes");
                (name, bytes)
            })
            .collect();
        let mut filled = vec![1u8; 10];
        filled.resize(5_000, 0);
        assert_eq!(
            entries,
            [
                ("first".to_string(), filled),
                ("second".to_string(), vec![1u8; 10])
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_backup_takes_nested_folders_and_leaves_half_written_blobs() {
        let (dir, db_path, snapshot) = data_dir("nested");
        let blobs = blobs_dir(&db_path);
        fs::create_dir_all(blobs.join("ab").join("cd")).expect("nested");
        fs::write(blobs.join("aa"), b"one").expect("blob");
        fs::write(blobs.join("ab").join("cd").join("ee"), b"two").expect("nested blob");
        fs::write(blobs.join("ab").join("ff.part"), b"half").expect("half a blob");
        let part = spool_dir(&blobs).join("7.wav.part");
        fs::write(&part, b"RIFF").expect("spool");

        let archive = dir.join("backup.tar");
        let report = write_archive(&db_path, &snapshot, &archive).expect("backup");
        assert_eq!(report.blob_files, 2);
        fs::remove_dir_all(dir.join("data")).expect("lose it");
        restore_from_tar(&db_path, &archive, false).expect("restore");
        assert_eq!(fs::read(blobs.join("aa")).expect("blob"), b"one");
        assert_eq!(
            fs::read(blobs.join("ab").join("cd").join("ee")).expect("nested blob"),
            b"two"
        );
        assert!(!blobs.join("ab").join("ff.part").exists());
        assert_eq!(fs::read(&part).expect("a spool is kept"), b"RIFF");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_backup_that_fails_leaves_no_archive() {
        let (dir, db_path, snapshot) = data_dir("failing");
        fs::remove_file(&snapshot).expect("no snapshot to read");
        let archive = dir.join("backup.tar");
        assert!(matches!(
            write_archive(&db_path, &snapshot, &archive),
            Err(PersistError::Archive(..))
        ));
        assert!(!archive.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    fn built_ins() -> Vec<(i64, String, bool, String)> {
        ["guest", "member", "organizer", "admin"]
            .iter()
            .zip(1..)
            .map(|(name, id)| (id, (*name).to_string(), true, String::new()))
            .collect()
    }

    fn with_recorder_at(id: i64) -> Vec<(i64, String, bool, String)> {
        let mut roles = built_ins();
        roles.push((
            id,
            protocol::permissions::RECORDER_ROLE_NAME.to_string(),
            false,
            "mic".to_string(),
        ));
        roles
    }

    /// Migration 8 seeds `recorder` without an id. On a new database it
    /// took id 1, the guest's, and the built-in was written over it: no
    /// such role, and every guest wearing its mic. Migration 10 puts it
    /// right from every history.
    #[test]
    fn the_recorder_role_exists_on_a_new_database_and_the_guest_wears_no_glyph() {
        let db = memory();
        assert_eq!(roles_in(&db.conn), with_recorder_at(5));
        let policy = db.load_policy().expect("policy");
        let recorder = policy
            .roles
            .values()
            .find(|r| r.name == protocol::permissions::RECORDER_ROLE_NAME)
            .expect("the role the changelog promises");
        assert_eq!(recorder.permissions, protocol::permissions::RECORD);
    }

    #[test]
    fn migration_10_repairs_the_recorder_role_of_a_database_1_5_made() {
        // As 1.5.x left a new database: the guest with the recorder's
        // glyph, and no recorder.
        let mut made_by_1_5 = database_at(8);
        let mut broken = built_ins();
        broken[0].3 = "mic".to_string();
        assert_eq!(roles_in(&made_by_1_5), broken);
        // A custom role made since keeps its id; the recorder takes the next.
        made_by_1_5
            .execute(
                "INSERT INTO roles (name, permissions, rank, builtin, icon, color)
                 VALUES ('dj', 2, 15, 0, 'music', 0)",
                [],
            )
            .expect("a custom role");
        migrate(&mut made_by_1_5).expect("migrate");
        let mut repaired = with_recorder_at(6);
        repaired.insert(4, (5, "dj".to_string(), false, "music".to_string()));
        assert_eq!(roles_in(&made_by_1_5), repaired);
    }

    #[test]
    fn migration_10_leaves_an_upgraded_database_as_its_admin_has_it() {
        // Upgraded from before 1.5: the role came in at the first
        // custom id, and stays.
        let mut upgraded = database_at(7);
        migrate(&mut upgraded).expect("migrate");
        assert_eq!(roles_in(&upgraded), with_recorder_at(5));
        // An admin who deleted it under 1.5 does not get it back.
        let mut deleted = database_at(7);
        deleted.execute_batch(MIGRATIONS[7]).expect("migration 8");
        deleted
            .execute_batch(
                "UPDATE schema_version SET version = 8; DELETE FROM roles WHERE name = 'recorder';",
            )
            .expect("deleted");
        migrate(&mut deleted).expect("migrate");
        assert_eq!(roles_in(&deleted), built_ins());
    }

    /// The schema as `(name, SQL)`, and the roles as [`roles_in`] has them.
    type Shape = (Vec<(String, String)>, Vec<(i64, String, bool, String)>);

    /// Every table, index and column as declared, and every role.
    fn shape(conn: &Connection) -> Shape {
        let schema = conn
            .prepare("SELECT name, COALESCE(sql, '') FROM sqlite_master ORDER BY type, name")
            .expect("prepare")
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        (schema, roles_in(conn))
    }

    /// A new database, one a 1.5.x server made, and one from a build
    /// that stopped at schema 9, whether its migration 9 still held the
    /// repairs or not.
    #[test]
    fn every_history_ends_in_the_same_schema_and_roles() {
        let fresh = memory();
        let expected = shape(&fresh.conn);
        assert_eq!(expected.1, with_recorder_at(5));
        assert!(expected.0.iter().any(|(name, _)| name == "users_avatar"));

        let mut from_1_5 = database_at(8);
        let mut from_9 = database_at(9);
        assert!(shape(&from_9)
            .0
            .iter()
            .any(|(name, _)| name == "recording_files"));
        assert!(!shape(&from_9)
            .0
            .iter()
            .any(|(name, _)| name == "users_avatar"));
        let mut from_9_repaired = database_at(9);
        from_9_repaired
            .execute_batch(MIGRATIONS[9])
            .expect("the repairs, as migration 9 once ran them");
        for (from, conn) in [
            ("schema 8", &mut from_1_5),
            ("schema 9", &mut from_9),
            ("schema 9 with the repairs", &mut from_9_repaired),
        ] {
            migrate(conn).expect("migrate");
            sync_builtin_roles(conn).expect("built-ins");
            assert_eq!(shape(conn), expected, "from {from}");
            let version: u32 = conn
                .query_row("SELECT version FROM schema_version", [], |r| r.get(0))
                .expect("version");
            assert_eq!(version, SCHEMA_VERSION, "from {from}");
        }
    }

    #[test]
    fn open_creates_schema_and_starts_ids_at_one() {
        let (_, next) = Sqlite::open(Path::new(":memory:")).expect("open");
        assert_eq!(next, 1);
    }

    /// Ids are never handed out twice: with every
    /// message pruned, a restart used to begin again at 1, under the
    /// read marks left from before.
    #[test]
    fn the_message_counter_survives_an_emptied_table() {
        let dir = std::env::temp_dir().join(format!(
            "baucord-counter-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let path = dir.join("baucord.db");
        {
            let (db, _) = Sqlite::open(&path).expect("open");
            db.insert_message(&row(41, "a")).expect("insert");
            db.insert_message(&row(42, "b")).expect("insert");
            db.conn.execute("DELETE FROM messages", []).expect("prune");
            db.close();
        }
        let (db, next) = Sqlite::open(&path).expect("reopen");
        assert_eq!(next, 43);
        db.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_rebases_the_message_counter_on_the_watermark() {
        let dir = std::env::temp_dir().join(format!(
            "baucord-store-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let path = dir.join("baucord.db");
        {
            let (db, _) = Sqlite::open(&path).expect("open");
            db.insert_message(&row(41, "a")).expect("insert");
            db.insert_message(&row(42, "b")).expect("insert");
            db.close();
        }
        let (db, next) = Sqlite::open(&path).expect("reopen");
        assert_eq!(next, 43);
        db.close();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_roles_are_present_after_open() {
        let db = memory();
        let n: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM roles WHERE builtin = 1", [], |r| {
                r.get(0)
            })
            .expect("count");
        assert_eq!(n, 4);
    }

    #[test]
    fn messages_before_pages_backwards_and_returns_oldest_first() {
        let db = memory();
        for id in 1..=5 {
            db.insert_message(&row(id, "x")).expect("insert");
        }
        let page = db.messages_before(ConvKey::General, None, 2).expect("read");
        assert_eq!(
            page.iter().map(|m| m.msg_id).collect::<Vec<_>>(),
            vec![4, 5]
        );
        let older = db
            .messages_before(ConvKey::General, Some(4), 10)
            .expect("read");
        assert_eq!(
            older.iter().map(|m| m.msg_id).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn duplicate_message_ids_are_ignored_not_errors() {
        let db = memory();
        db.insert_message(&row(1, "first")).expect("insert");
        db.insert_message(&row(1, "again")).expect("dup insert");
        let page = db
            .messages_before(ConvKey::General, None, 10)
            .expect("read");
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].body, "first");
    }

    #[test]
    fn prune_removes_only_rows_past_the_window() {
        let db = memory();
        let day = 24 * 60 * 60 * 1000;
        db.insert_message(&MessageRow {
            ts: 10 * day,
            ..row(1, "old")
        })
        .expect("insert");
        db.insert_message(&MessageRow {
            ts: 95 * day,
            ..row(2, "new")
        })
        .expect("insert");
        let removed = db
            .prune(
                100 * day,
                Retention {
                    history_days: 30,
                    telemetry_days: 0,
                    file_days: 0,
                    recording_days: 0,
                },
            )
            .expect("prune");
        assert_eq!(removed, 1);
        let left = db
            .messages_before(ConvKey::General, None, 10)
            .expect("read");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].body, "new");
    }

    /// A stored file of `fill` bytes, created at `created_at`.
    fn file(db: &Sqlite, fill: u8, created_at: WallMs) -> [u8; 32] {
        let bytes = vec![fill; 64];
        let blob_id = transport::sha256::digest(&bytes);
        db.store_blob(&BlobRecord {
            blob_id,
            mime: "image/png".into(),
            size: 64,
            name: format!("{fill}.png"),
            created_by: Some([7u8; 32]),
            created_at,
            bytes,
        })
        .expect("blob");
        blob_id
    }

    fn refs_of(db: &Sqlite, blob: &[u8; 32]) -> Option<i64> {
        db.conn
            .query_row(
                "SELECT refs FROM blobs WHERE blob_id = ?1",
                params![blob],
                |r| r.get(0),
            )
            .optional()
            .expect("refs")
    }

    fn person(db: &Sqlite, id: [u8; 32], name: &str) {
        db.upsert_user(
            &id,
            &UserRecord {
                name: name.into(),
                created_at: 1,
                last_seen: 1,
                invited_with: None,
                roles: BTreeSet::new(),
                profile: protocol::Profile::default(),
            },
        )
        .expect("user");
    }

    #[test]
    fn a_recount_sets_every_file_to_what_points_at_it() {
        let db = memory();
        person(&db, [7u8; 32], "alice");
        let (posted, avatar, unused, deleted) = (
            file(&db, 1, 10),
            file(&db, 2, 10),
            file(&db, 3, 10),
            file(&db, 4, 10),
        );
        // Two live posts of one file; an avatar; a post since deleted.
        for msg_id in [1, 2] {
            db.insert_message(&MessageRow {
                blob_id: Some(posted),
                ..row(msg_id, "")
            })
            .expect("insert");
        }
        db.insert_message(&MessageRow {
            blob_id: Some(deleted),
            ..row(3, "")
        })
        .expect("insert");
        db.delete_message(3, 2_000).expect("delete");
        db.conn
            .execute(
                "UPDATE users SET avatar_blob = ?1 WHERE user_id = ?2",
                params![avatar, [7u8; 32]],
            )
            .expect("avatar");
        // The counts as a drifted tick left them: one too low, one
        // missing, two too high.
        db.set_blob_refs(&posted, 1).expect("refs");
        db.set_blob_refs(&unused, 5).expect("refs");
        db.set_blob_refs(&deleted, 1).expect("refs");

        assert_eq!(db.recount_blob_refs().expect("recount"), 4);
        assert_eq!(refs_of(&db, &posted), Some(2));
        assert_eq!(refs_of(&db, &avatar), Some(1));
        assert_eq!(refs_of(&db, &unused), Some(0));
        assert_eq!(refs_of(&db, &deleted), Some(0));
        assert_eq!(db.recount_blob_refs().expect("recount"), 0, "now exact");
        for blob in [posted, avatar, unused, deleted] {
            db.delete_blob(&blob).expect("tidy");
        }
    }

    /// A pruned message gives its file back, and a file nothing points
    /// at any more goes in the same pass once it is old enough. The
    /// count was never touched, so a file posted once stayed for good.
    #[test]
    fn a_pruned_message_releases_its_file() {
        let db = memory();
        let day = 24 * 60 * 60 * 1000;
        let (old_only, still_used) = (file(&db, 11, 10 * day), file(&db, 12, 10 * day));
        for (msg_id, ts, blob) in [
            (1, 10 * day, old_only),
            (2, 10 * day, still_used),
            (3, 95 * day, still_used),
        ] {
            db.insert_message(&MessageRow {
                ts,
                blob_id: Some(blob),
                ..row(msg_id, "")
            })
            .expect("insert");
        }
        db.set_blob_refs(&old_only, 1).expect("refs");
        db.set_blob_refs(&still_used, 2).expect("refs");

        let pruned = db
            .prune_with_files(
                100 * day,
                Retention {
                    history_days: 30,
                    telemetry_days: 0,
                    file_days: 30,
                    recording_days: 0,
                },
            )
            .expect("prune");
        assert_eq!(pruned.history_cutoff, Some(70 * day));
        let mut released = pruned.released.clone();
        released.sort_unstable();
        let mut expected = vec![(old_only, 1), (still_used, 1)];
        expected.sort_unstable();
        assert_eq!(released, expected);
        assert_eq!(pruned.files, vec![old_only], "unreferenced and old");
        assert_eq!(pruned.removed, 3, "two messages and a file");
        assert_eq!(refs_of(&db, &old_only), None);
        assert_eq!(refs_of(&db, &still_used), Some(1));
        db.delete_blob(&still_used).expect("tidy");
    }

    /// A post deleted before its author was purged had already given
    /// its reference up: the purge took a second one, off a file
    /// someone else's post still showed.
    #[test]
    fn a_purge_does_not_release_a_deleted_post_twice() {
        let db = memory();
        let (alice, bob) = ([7u8; 32], [8u8; 32]);
        person(&db, alice, "alice");
        person(&db, bob, "bob");
        let shared = file(&db, 21, 10);
        db.insert_message(&MessageRow {
            blob_id: Some(shared),
            ..row(1, "")
        })
        .expect("alice posts it");
        db.insert_message(&MessageRow {
            user_id: bob,
            blob_id: Some(shared),
            ..row(2, "")
        })
        .expect("bob posts it");
        // Alice deletes hers: one reference left, bob's.
        db.delete_message(1, 2_000).expect("delete");
        db.set_blob_refs(&shared, 1).expect("refs");

        let released = db.purge_user(&alice).expect("purge");
        assert!(released.is_empty(), "{released:?}");
        assert_eq!(refs_of(&db, &shared), Some(1), "bob's post keeps it");
        db.delete_blob(&shared).expect("tidy");
    }

    #[test]
    fn zero_retention_keeps_everything() {
        let db = memory();
        db.insert_message(&row(1, "keep")).expect("insert");
        let removed = db
            .prune(
                u64::MAX / 2,
                Retention {
                    history_days: 0,
                    telemetry_days: 0,
                    file_days: 0,
                    recording_days: 0,
                },
            )
            .expect("prune");
        assert_eq!(removed, 0);
    }

    /// A transcript's files (1.7.0) are the recording's: its people may
    /// fetch them, they count as references, and they go with it.
    #[test]
    fn a_transcript_belongs_to_its_recording() {
        let db = memory();
        let (ana, bo) = ([3u8; 32], [4u8; 32]);
        for (user, name) in [(ana, "ana"), (bo, "bo")] {
            db.conn
                .execute(
                    "INSERT INTO users (user_id, name, created_at, last_seen) VALUES (?1, ?2, 0, 0)",
                    params![user, name],
                )
                .expect("user");
        }
        db.insert_recording(&RecordingRow {
            rec_id: 9,
            channel: "Faceit".into(),
            started_at: 1_000,
            started_by: Some(ana),
            starter: "ana".into(),
            sample_rate: 48_000,
        })
        .expect("recording");
        db.grant_recording(9, &[ana, bo]).expect("grant");
        let wav = [0xAA; 32];
        db.finish_recording(&RecordingEnd {
            rec_id: 9,
            duration_ms: 60_000,
            stopped_by: Some(ana),
            reason: protocol::recording::RecordingStopReason::Stopped,
            file: Some(RecordingFile {
                blob_id: wav,
                size: 100,
                name: "Faceit.wav".into(),
                created_at: 2_000,
            }),
        })
        .expect("finish");
        let files: Vec<protocol::recording::TranscriptFile> = [(0xB1, "txt"), (0xB2, "json")]
            .iter()
            .map(|(b, ext)| protocol::recording::TranscriptFile {
                blob_id: [*b; 32],
                file_name: format!("Faceit.{ext}"),
                mime: "text/plain".into(),
                size: 10,
            })
            .collect();
        db.add_recording_files(9, &files, 3_000).expect("files");
        // Twice is once.
        db.add_recording_files(9, &files[..1], 3_000)
            .expect("again");

        let state = db.recording_state().expect("state");
        assert_eq!(state.files_of[&9].len(), 2);
        for f in &files {
            assert_eq!(state.access[&f.blob_id], [ana, bo].into_iter().collect());
            assert_eq!(db.count_blob_refs(&f.blob_id).expect("count"), 1);
        }
        assert_eq!(
            db.recount_blob_refs().expect("recount"),
            0,
            "every count right"
        );

        // Past retention, the recording and its transcript go together.
        let (released, gone) = db.prune_recordings(10_000).expect("prune");
        assert_eq!(released.len(), 3, "{released:?}");
        assert_eq!(gone.len(), 3, "{gone:?}");
        let state = db.recording_state().expect("state");
        assert!(state.files_of.is_empty());
        assert!(state.access.is_empty());
    }

    #[test]
    fn an_erased_account_leaves_no_name_on_recordings_and_takes_its_own_along() {
        let db = memory();
        let (ana, bo) = ([3u8; 32], [4u8; 32]);
        for (user, name) in [(ana, "ana"), (bo, "bo")] {
            db.conn
                .execute(
                    "INSERT INTO users (user_id, name, created_at, last_seen) VALUES (?1, ?2, 0, 0)",
                    params![user, name],
                )
                .expect("user");
        }
        // 1: ana and bo were in it. 2: ana alone.
        for (rec_id, users, wav) in [
            (1u64, vec![ana, bo], [0xA1; 32]),
            (2, vec![ana], [0xA2; 32]),
        ] {
            db.insert_recording(&RecordingRow {
                rec_id,
                channel: "Faceit".into(),
                started_at: 1_000,
                started_by: Some(ana),
                starter: "ana".into(),
                sample_rate: 48_000,
            })
            .expect("recording");
            db.grant_recording(rec_id, &users).expect("grant");
            db.finish_recording(&RecordingEnd {
                rec_id,
                duration_ms: 60_000,
                stopped_by: Some(ana),
                reason: protocol::recording::RecordingStopReason::Stopped,
                file: Some(RecordingFile {
                    blob_id: wav,
                    size: 100,
                    name: "Faceit.wav".into(),
                    created_at: 2_000,
                }),
            })
            .expect("finish");
        }

        db.purge_user(&ana).expect("purge");

        #[allow(clippy::type_complexity)] // one test's rows, as the query reads them
        let left: Vec<(i64, Option<[u8; 32]>, String, Option<[u8; 32]>)> = {
            let mut stmt = db
                .conn
                .prepare("SELECT rec_id, started_by, starter, stopped_by FROM recordings")
                .expect("select");
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .expect("rows")
                .collect::<Result<_, _>>()
                .expect("rows")
        };
        assert_eq!(
            left,
            [(1, None, String::new(), None)],
            "bo's stays, without ana"
        );
        assert_eq!(db.count_blob_refs(&[0xA1; 32]).expect("count"), 1);
        let ana_alone: Option<i64> = db
            .conn
            .query_row(
                "SELECT refs FROM blobs WHERE blob_id = ?1",
                params![[0xA2u8; 32]],
                |r| r.get(0),
            )
            .optional()
            .expect("query");
        assert_eq!(ana_alone, None, "the file nobody may fetch is gone");
    }

    #[test]
    fn a_recording_its_last_listener_removes_is_deleted_with_its_file() {
        let db = memory();
        let (ana, bo) = ([3u8; 32], [4u8; 32]);
        for (user, name) in [(ana, "ana"), (bo, "bo")] {
            db.conn
                .execute(
                    "INSERT INTO users (user_id, name, created_at, last_seen) VALUES (?1, ?2, 0, 0)",
                    params![user, name],
                )
                .expect("user");
        }
        db.insert_recording(&RecordingRow {
            rec_id: 4,
            channel: "Faceit".into(),
            started_at: 1_000,
            started_by: Some(ana),
            starter: "ana".into(),
            sample_rate: 48_000,
        })
        .expect("recording");
        db.grant_recording(4, &[ana, bo]).expect("grant");
        let wav = [0xC4; 32];
        db.finish_recording(&RecordingEnd {
            rec_id: 4,
            duration_ms: 60_000,
            stopped_by: Some(ana),
            reason: protocol::recording::RecordingStopReason::Stopped,
            file: Some(RecordingFile {
                blob_id: wav,
                size: 100,
                name: "Faceit.wav".into(),
                created_at: 2_000,
            }),
        })
        .expect("finish");
        let rows = |db: &Sqlite| -> i64 {
            db.conn
                .query_row("SELECT COUNT(*) FROM recordings", [], |r| r.get(0))
                .expect("count")
        };
        db.remove_recording_access(4, &ana).expect("ana lets go");
        assert_eq!(rows(&db), 1, "bo may still fetch it");
        db.remove_recording_access(4, &bo).expect("bo lets go");
        assert_eq!(rows(&db), 0, "nobody may: it goes");
        let file: Option<i64> = db
            .conn
            .query_row(
                "SELECT refs FROM blobs WHERE blob_id = ?1",
                params![wav],
                |r| r.get(0),
            )
            .optional()
            .expect("query");
        assert_eq!(file, None, "and its file");
        let next = db.recording_state().expect("state").next_rec_id;
        assert_eq!(
            next, 5,
            "the emptied table does not start the ids again (P3-8)"
        );
    }

    #[test]
    fn deleting_a_role_releases_its_invites_and_channels() {
        // Review P0-3: an invite (even a revoked one) or a channel naming
        // the role made the delete fail on the foreign keys, and the role
        // came back with its holders at the next load.
        let db = memory();
        let user = [3u8; 32];
        db.conn
            .execute(
                "INSERT INTO users (user_id, name, created_at, last_seen) VALUES (?1, 'ana', 0, 0)",
                params![user],
            )
            .expect("user");
        db.insert_role(100, "helpers", 0, 5, "", 0).expect("role");
        db.grant_role(&user, 100, None, 1).expect("grant");
        for (code, revoked_at) in [("LIVE", None), ("OLD", Some(5))] {
            db.insert_invite(
                code,
                &InviteRecord {
                    created_by: None,
                    created_at: 1,
                    expires_at: None,
                    max_uses: None,
                    uses: 0,
                    grants_role: 100,
                    revoked_at,
                },
            )
            .expect("invite");
        }
        db.conn
            .execute(
                "INSERT INTO channels (channel_id, name, min_role, source, created_at)
                 VALUES (1, 'staff', 100, 1, 0)",
                [],
            )
            .expect("channel");

        db.delete_role(100, 9).expect("delete");

        let roles: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM roles WHERE role_id = 100", [], |r| {
                r.get(0)
            })
            .expect("count");
        assert_eq!(roles, 0);
        let holders: i64 = db
            .conn
            .query_row(
                "SELECT COUNT(*) FROM user_roles WHERE role_id = 100",
                [],
                |r| r.get(0),
            )
            .expect("count");
        assert_eq!(holders, 0);
        let live: (i64, Option<i64>) = db
            .conn
            .query_row(
                "SELECT grants_role, revoked_at FROM invites WHERE code = 'LIVE'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("invite");
        assert_eq!(
            live,
            (i64::from(protocol::permissions::ROLE_GUEST), Some(9))
        );
        let old_revoked: Option<i64> = db
            .conn
            .query_row(
                "SELECT revoked_at FROM invites WHERE code = 'OLD'",
                [],
                |r| r.get(0),
            )
            .expect("invite");
        assert_eq!(old_revoked, Some(5), "an earlier revocation keeps its time");
        let gate: Option<i64> = db
            .conn
            .query_row(
                "SELECT min_role FROM channels WHERE channel_id = 1",
                [],
                |r| r.get(0),
            )
            .expect("channel");
        assert_eq!(gate, None);
    }

    #[test]
    fn own_writes_do_not_count_as_external_changes() {
        let mut db = memory();
        db.insert_message(&row(1, "x")).expect("insert");
        assert!(!db.changed_externally().expect("poll"));
    }

    /// `<tmp>/baucord-store-<tag>-…/baucord.db`, not created yet.
    fn scratch_db(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "baucord-store-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let path = dir.join("baucord.db");
        (dir, path)
    }

    #[test]
    fn a_second_open_with_nothing_to_sync_is_not_an_external_change() {
        // Every CLI open re-synced the built-in roles, and the rewrite of
        // unchanged rows made the server reload everything.
        let (dir, path) = scratch_db("sync");
        let (mut server, _) = Sqlite::open(&path).expect("server");
        let _ = server.changed_externally().expect("poll");
        let (cli, _) = Sqlite::open(&path).expect("cli");
        assert!(!server.changed_externally().expect("poll"));
        drop(cli);
        assert!(!server.changed_externally().expect("poll"));

        // A built-in that drifted is still put back, and that is a change.
        let hand = Connection::open(&path).expect("sqlite3");
        hand.execute(
            "UPDATE roles SET permissions = 0 WHERE role_id = ?1",
            params![protocol::permissions::ROLE_MEMBER],
        )
        .expect("edit");
        drop(hand);
        assert!(server.changed_externally().expect("poll"));
        let (cli, _) = Sqlite::open(&path).expect("cli");
        assert!(server.changed_externally().expect("poll"));
        assert_eq!(
            cli.load_policy().expect("policy").roles[&protocol::permissions::ROLE_MEMBER]
                .permissions,
            protocol::permissions::MEMBER_PERMISSIONS
        );
        drop(cli);
        server.close();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_cli_listings_never_count_as_external_changes() {
        let (dir, path) = scratch_db("listings");
        let (mut server, _) = Sqlite::open(&path).expect("server");
        server
            .insert_invite(
                "CODE",
                &InviteRecord {
                    created_by: None,
                    created_at: 1,
                    expires_at: None,
                    max_uses: None,
                    uses: 0,
                    grants_role: protocol::permissions::ROLE_GUEST,
                    revoked_at: None,
                },
            )
            .expect("invite");
        let _ = server.changed_externally().expect("poll");

        let policy = cli_load_policy(&path).expect("user list");
        assert_eq!(policy.invites.len(), 1);
        assert_eq!(cli_list_invites(&path).expect("invite list").len(), 1);
        assert!(cli_telemetry(&path, &[1; 32], 0, 10)
            .expect("telemetry")
            .is_empty());
        assert!(check(&path).expect("db check").is_ok());
        assert!(!server.changed_externally().expect("poll"));
        server.close();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_listing_of_a_stopped_server_leaves_no_wal_behind() {
        // `db prune` and `restore` read a `-wal` file as a running server.
        let (dir, path) = scratch_db("tidy");
        let (db, _) = Sqlite::open(&path).expect("create");
        db.close();
        assert!(!sidecar(&path, "-wal").exists());
        cli_load_policy(&path).expect("user list");
        check(&path).expect("db check");
        assert!(!sidecar(&path, "-wal").exists());
        assert!(!sidecar(&path, "-shm").exists());
        cli_prune(
            &path,
            Retention {
                history_days: 1,
                telemetry_days: 1,
                file_days: 1,
                recording_days: 0,
            },
        )
        .expect("prune runs on a stopped server");
        let _ = fs::remove_dir_all(&dir);
    }

    /// `persistence.path` may name the file anything.
    #[test]
    fn a_running_server_is_noticed_whatever_its_database_is_called() {
        let (dir, _) = scratch_db("named");
        let path = dir.join("chat.sqlite");
        let keep_all = Retention {
            history_days: 0,
            telemetry_days: 0,
            file_days: 0,
            recording_days: 0,
        };
        let (server, _) = Sqlite::open(&path).expect("server");
        let archive = dir.join("backup.tar");
        backup_to_tar(&path, &archive).expect("backup");
        assert!(matches!(
            restore_from_tar(&path, &archive, false),
            Err(PersistError::Locked(_))
        ));
        assert!(matches!(
            cli_prune(&path, keep_all),
            Err(PersistError::Locked(_))
        ));
        server.close();
        cli_load_policy(&path).expect("user list");
        assert!(
            !sidecar(&path, "-wal").exists(),
            "a listing leaves no log behind"
        );
        cli_prune(&path, keep_all).expect("prune runs on a stopped server");

        // What a crashed server left must not be replayed into the
        // restored file.
        fs::write(sidecar(&path, "-wal"), b"an old log").expect("wal");
        fs::write(sidecar(&path, "-shm"), b"its index").expect("shm");
        let report = restore_from_tar(&path, &archive, true).expect("restore");
        assert!(!sidecar(&path, "-wal").exists());
        assert!(!sidecar(&path, "-shm").exists());
        assert_eq!(report.kept, Some(dir.join("chat.sqlite.before-restore")));
        assert!(dir.join("chat.sqlite.before-restore").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    /// An update can swap the program under a running server of the
    /// version before; the CLI is then the new build on its database.
    #[test]
    fn a_cli_write_leaves_an_older_database_as_it_is() {
        type Write = fn(&Path) -> Result<(), PersistError>;
        let writes: [(&str, Write); 11] = [
            ("invite create", |p| {
                cli_create_invite(p, 1, None, None).map(|_| ())
            }),
            ("invite revoke", |p| cli_revoke_invite(p, "X").map(|_| ())),
            ("user grant", |p| cli_set_roles(p, &[1; 32], &[1])),
            ("user kick", |p| cli_kick(p, &[1; 32], "")),
            ("user purge", |p| cli_purge(p, &[1; 32])),
            ("role create", |p| {
                cli_role_create(p, "dj", 0, "", 0).map(|_| ())
            }),
            ("role edit", |p| {
                cli_role_edit(p, "dj", &RoleEdit::default()).map(|_| ())
            }),
            ("role delete", |p| cli_role_delete(p, "dj").map(|_| ())),
            ("restriction add", |p| {
                let mute = Restriction {
                    id: 0,
                    user_id: Some([1; 32]),
                    key_hash: None,
                    ip: None,
                    kind: RestrictionKind::Voice,
                    until: None,
                    reason: String::new(),
                    by: None,
                    created_at: 0,
                };
                cli_restrict(p, mute).map(|_| ())
            }),
            ("restriction lift", |p| {
                cli_lift_restriction(p, 1).map(|_| ())
            }),
            ("key link", |p| cli_set_key(p, &[1; 32], None).map(|_| ())),
        ];
        let (dir, path) = scratch_db("outdated");
        fs::create_dir_all(&dir).expect("dir");
        let server = Connection::open(&path).expect("open");
        server
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE schema_version (version INTEGER NOT NULL);
                 INSERT INTO schema_version (version) VALUES (8);",
            )
            .expect("version table");
        for sql in &MIGRATIONS[..8] {
            server.execute_batch(sql).expect("migration");
        }
        for (name, write) in writes {
            let refused = write(&path);
            assert!(
                matches!(refused, Err(PersistError::Outdated { found: 8, .. })),
                "{name}: {refused:?}"
            );
        }
        let version: u32 = server
            .query_row("SELECT version FROM schema_version", [], |r| r.get(0))
            .expect("version");
        assert_eq!(version, 8);
        assert!(!sidecar(&path, ".schema-8").exists());
        drop(server);

        // Once this build's server has migrated it, they work.
        Sqlite::open(&path).expect("the server's start").0.close();
        cli_create_invite(&path, 1, None, None).expect("invite create");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_read_only_open_refuses_a_newer_schema() {
        let (dir, path) = scratch_db("ro-newer");
        let (db, _) = Sqlite::open(&path).expect("open");
        db.conn
            .execute("UPDATE schema_version SET version = 999", [])
            .expect("bump");
        db.close();
        assert!(matches!(
            Sqlite::open_read_only(&path),
            Err(PersistError::Downgrade { found: 999, .. })
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_schema_refuses_to_open() {
        let dir = std::env::temp_dir().join(format!(
            "baucord-store-newer-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let path = dir.join("baucord.db");
        {
            let (db, _) = Sqlite::open(&path).expect("open");
            db.conn
                .execute("UPDATE schema_version SET version = 999", [])
                .expect("bump");
            db.close();
        }
        match Sqlite::open(&path) {
            Err(PersistError::Downgrade { found: 999, .. }) => {}
            Err(other) => panic!("unexpected error: {other}"),
            Ok(_) => panic!("a newer schema must refuse to open"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn telemetry_batches_land_in_one_transaction() {
        let mut db = memory();
        let rows: Vec<TelemetryRow> = (0..3)
            .map(|i| TelemetryRow {
                ts: 1_000 + i,
                user_id: [1u8; 32],
                key_hash: [1u8; 32],
                rtt_ms: 40,
                path_loss: 0.5,
                voice_loss: Some(1.0),
                groups_behind: None,
                rung: None,
                input_device: Some("mic".to_string()),
                output_device: None,
            })
            .collect();
        db.insert_telemetry(&rows).expect("insert");
        let n: i64 = db
            .conn
            .query_row("SELECT COUNT(*) FROM telemetry_samples", [], |r| r.get(0))
            .expect("count");
        assert_eq!(n, 3);
    }

    #[test]
    fn policy_round_trips_through_the_tables() {
        let db = memory();
        let alice = [1u8; 32];
        let key = [7u8; 32];
        let mut user = UserRecord {
            name: "alice".into(),
            created_at: 10,
            last_seen: 10,
            invited_with: Some("K7FQ2MX9ABCD".into()),
            roles: BTreeSet::new(),
            profile: protocol::Profile::default(),
        };
        db.upsert_user(&alice, &user).expect("user");
        db.upsert_key(
            &key,
            &KeyRecord {
                user_id: alice,
                added_at: 10,
                last_seen: 10,
                retired_at: None,
            },
        )
        .expect("key");
        db.grant_role(&alice, protocol::permissions::ROLE_MEMBER, None, 10)
            .expect("role");
        db.grant_role(&alice, protocol::permissions::ROLE_MEMBER, None, 11)
            .expect("duplicate grant is ignored");
        db.insert_invite(
            "K7FQ2MX9ABCD",
            &InviteRecord {
                created_by: Some(alice),
                created_at: 10,
                expires_at: Some(99),
                max_uses: Some(3),
                uses: 0,
                grants_role: protocol::permissions::ROLE_GUEST,
                revoked_at: None,
            },
        )
        .expect("invite");
        db.use_invite("K7FQ2MX9ABCD").expect("use");
        let ban = Restriction {
            id: 5,
            user_id: Some(alice),
            key_hash: None,
            ip: Some("10.0.0.9".parse().unwrap()),
            kind: RestrictionKind::Server,
            until: None,
            reason: "spam".into(),
            by: None,
            created_at: 12,
        };
        db.insert_restriction(&ban).expect("restriction");
        user.name = "Alice".into();
        user.last_seen = 20;
        db.upsert_user(&alice, &user).expect("refresh");

        let policy = db.load_policy().expect("load");
        let loaded = &policy.users[&alice];
        assert_eq!(loaded.name, "Alice");
        assert_eq!(loaded.last_seen, 20);
        assert_eq!(loaded.created_at, 10, "created_at is never refreshed");
        assert!(loaded.roles.contains(&protocol::permissions::ROLE_MEMBER));
        assert_eq!(policy.keys[&key].user_id, alice);
        assert_eq!(policy.invites["K7FQ2MX9ABCD"].uses, 1);
        assert_eq!(policy.restrictions, vec![ban]);
        assert_eq!(policy.next_restriction_id, 6);
        assert_eq!(
            policy.roles.len(),
            5,
            "the four built-ins and `recorder` (it was four: migration 8's role was lost)"
        );
    }

    #[test]
    fn check_reports_ok_on_a_fresh_database() {
        let dir = std::env::temp_dir().join(format!(
            "baucord-store-check-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let path = dir.join("baucord.db");
        Sqlite::open(&path).expect("open").0.close();
        let report = check(&path).expect("check");
        assert!(report.is_ok(), "{report:?}");
        assert_eq!(report.schema_version, Some(SCHEMA_VERSION));
        let _ = fs::remove_dir_all(&dir);
    }
}
