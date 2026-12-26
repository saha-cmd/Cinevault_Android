use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use chrono::{Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

use crate::models::{
    DeletedLibraryItem, ExportEnvelope, LibraryEntry, SyncMergeSummary, WatchStatus,
    compute_item_key, now_timestamp, parse_timestamp,
};

const TOMBSTONE_RETENTION_DAYS: i64 = 90;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Database mutex poisoned")]
    LockPoisoned,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StatusCounts {
    pub all: usize,
    pub watching: usize,
    pub completed: usize,
    pub watch_later: usize,
    pub on_hold: usize,
    pub dropped: usize,
}

/// Fast in-memory index of library statuses and counts for Discover filtering & cards.
#[derive(Debug, Clone, Default)]
pub struct LibraryStatusIndex {
    pub by_key: HashMap<String, WatchStatus>,
    pub by_imdb: HashMap<String, WatchStatus>,
    pub counts: StatusCounts,
}

impl LibraryStatusIndex {
    pub fn status_for(&self, tmdb_id: i64, media_type: &str, imdb_id: &str) -> Option<WatchStatus> {
        if tmdb_id > 0 {
            let key = compute_item_key(tmdb_id, media_type, imdb_id);
            if let Some(&st) = self.by_key.get(&key) {
                return Some(st);
            }
        }
        if !imdb_id.trim().is_empty()
            && let Some(&st) = self.by_imdb.get(imdb_id.trim())
        {
            return Some(st);
        }
        None
    }

    pub fn is_completed(&self, tmdb_id: i64, media_type: &str, imdb_id: &str) -> bool {
        self.status_for(tmdb_id, media_type, imdb_id) == Some(WatchStatus::Completed)
    }

    pub fn count_for(&self, status: Option<WatchStatus>) -> usize {
        match status {
            None => self.counts.all,
            Some(WatchStatus::Watching) => self.counts.watching,
            Some(WatchStatus::Completed) => self.counts.completed,
            Some(WatchStatus::WatchLater) => self.counts.watch_later,
            Some(WatchStatus::OnHold) => self.counts.on_hold,
            Some(WatchStatus::Dropped) => self.counts.dropped,
        }
    }
}

/// Thread-safe embedded SQLite wrapper (`rusqlite` bundled).
#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    /// Open or create the SQLite database at `path` and run schema migrations.
    pub fn open(path: &Path) -> Result<Self, DbError> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;",
        )?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init_schema()?;
        Ok(db)
    }

    /// Create an in-memory SQLite database for tests.
    pub fn open_in_memory() -> Result<Self, DbError> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<(), DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS library (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                tmdb_id INTEGER NOT NULL,
                media_type TEXT NOT NULL,
                is_anime INTEGER NOT NULL DEFAULT 0,
                title TEXT NOT NULL,
                original_title TEXT NOT NULL DEFAULT '',
                tagline TEXT NOT NULL DEFAULT '',
                overview TEXT NOT NULL DEFAULT '',
                release_year TEXT NOT NULL DEFAULT '',
                poster_path TEXT NOT NULL DEFAULT '',
                backdrop_path TEXT NOT NULL DEFAULT '',
                tmdb_rating REAL NOT NULL DEFAULT 0.0,
                imdb_id TEXT NOT NULL DEFAULT '',
                imdb_rating REAL NOT NULL DEFAULT 0.0,
                genres TEXT NOT NULL DEFAULT '[]',
                runtime INTEGER NOT NULL DEFAULT 0,
                total_seasons INTEGER NOT NULL DEFAULT 0,
                total_episodes INTEGER NOT NULL DEFAULT 0,
                season_episode_counts TEXT NOT NULL DEFAULT '[]',
                season_episode_runtimes TEXT NOT NULL DEFAULT '[]',
                status TEXT NOT NULL DEFAULT 'Watch Later',
                personal_rating INTEGER NOT NULL DEFAULT 0,
                personal_notes TEXT NOT NULL DEFAULT '',
                current_season INTEGER NOT NULL DEFAULT 1,
                current_episode INTEGER NOT NULL DEFAULT 0,
                paused_at_seconds INTEGER NOT NULL DEFAULT 0,
                date_added TEXT NOT NULL,
                date_updated TEXT NOT NULL,
                UNIQUE(tmdb_id, media_type)
            );

            CREATE TABLE IF NOT EXISTS library_tombstones (
                item_key TEXT PRIMARY KEY,
                imdb_id TEXT NOT NULL DEFAULT '',
                tmdb_id INTEGER NOT NULL DEFAULT 0,
                media_type TEXT NOT NULL,
                deleted_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS discover_cache (
                cache_key TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                fetched_at_epoch INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS imdb_ratings (
                tconst TEXT PRIMARY KEY,
                average_rating REAL NOT NULL,
                num_votes INTEGER NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_library_status ON library(status);
            CREATE INDEX IF NOT EXISTS idx_library_updated ON library(date_updated);
            CREATE INDEX IF NOT EXISTS idx_library_imdb ON library(imdb_id);",
        )?;
        Ok(())
    }

    /// Insert or update a library entry, clamping progress and clearing any matching tombstone.
    pub fn upsert_library_entry(&self, entry: &mut LibraryEntry) -> Result<i64, DbError> {
        entry.clamp_progress();
        if entry.date_added.trim().is_empty() {
            entry.date_added = now_timestamp();
        }
        if entry.date_updated.trim().is_empty() {
            entry.date_updated = now_timestamp();
        }

        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        upsert_entry_inner(&conn, entry)
    }

    /// Fetch a single entry by `(tmdb_id, media_type)`.
    pub fn get_entry(&self, tmdb_id: i64, media_type: &str) -> Result<Option<LibraryEntry>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        get_entry_inner(&conn, tmdb_id, media_type)
    }

    /// Fetch a single entry by IMDb ID (`tt...`).
    pub fn get_entry_by_imdb(&self, imdb_id: &str) -> Result<Option<LibraryEntry>, DbError> {
        let trimmed = imdb_id.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.query_row(
            &format!("{SELECT_LIBRARY_COLUMNS} FROM library WHERE imdb_id = ?1 LIMIT 1"),
            params![trimmed],
            row_to_library_entry,
        )
        .optional()
        .map_err(DbError::from)
    }

    /// Return all library entries ordered by `date_updated DESC`.
    pub fn list_library(&self) -> Result<Vec<LibraryEntry>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        list_library_inner(&conn)
    }

    /// Return Continue Watching entries (`status = 'Watching'`) ordered by `date_updated DESC`.
    pub fn list_continue_watching(&self) -> Result<Vec<LibraryEntry>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(&format!(
            "{SELECT_LIBRARY_COLUMNS} FROM library WHERE status = 'Watching' ORDER BY date_updated DESC, id DESC"
        ))?;
        let rows = stmt.query_map([], row_to_library_entry)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    /// Alias for `list_continue_watching` returning active `Watching` rows ordered by `date_updated DESC`.
    pub fn get_continue_watching(&self) -> Result<Vec<LibraryEntry>, DbError> {
        self.list_continue_watching()
    }

    /// Build the fast status lookup index and status counts.
    pub fn build_status_index(&self) -> Result<LibraryStatusIndex, DbError> {
        let entries = self.list_library()?;
        let mut index = LibraryStatusIndex::default();
        index.counts.all = entries.len();
        for e in entries {
            match e.status {
                WatchStatus::Watching => index.counts.watching += 1,
                WatchStatus::Completed => index.counts.completed += 1,
                WatchStatus::WatchLater => index.counts.watch_later += 1,
                WatchStatus::OnHold => index.counts.on_hold += 1,
                WatchStatus::Dropped => index.counts.dropped += 1,
            }
            index.by_key.insert(e.item_key(), e.status);
            if !e.imdb_id.trim().is_empty() {
                index.by_imdb.insert(e.imdb_id.trim().to_string(), e.status);
            }
        }
        Ok(index)
    }

    /// Update status for an existing library entry (returns updated entry if present).
    pub fn update_status(
        &self,
        tmdb_id: i64,
        media_type: &str,
        status: WatchStatus,
    ) -> Result<Option<LibraryEntry>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let Some(mut entry) = get_entry_inner(&conn, tmdb_id, media_type)? else {
            return Ok(None);
        };
        entry.status = status;
        if status == WatchStatus::Watching && entry.current_episode == 0 {
            entry.current_episode = 1;
        }
        entry.date_updated = now_timestamp();
        entry.clamp_progress();
        upsert_entry_inner(&conn, &mut entry)?;
        Ok(Some(entry))
    }

    /// Advance an entry by +1 episode (with season rollover / auto-complete) and persist.
    pub fn increment_episode(
        &self,
        tmdb_id: i64,
        media_type: &str,
    ) -> Result<Option<LibraryEntry>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let Some(mut entry) = get_entry_inner(&conn, tmdb_id, media_type)? else {
            return Ok(None);
        };
        entry.increment_episode();
        upsert_entry_inner(&conn, &mut entry)?;
        Ok(Some(entry))
    }

    /// Delete an entry and write a 90-day tombstone for bidirectional Drive sync.
    pub fn remove_library_entry(&self, tmdb_id: i64, media_type: &str) -> Result<bool, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let existing = get_entry_inner(&conn, tmdb_id, media_type)?;
        let imdb_id = existing.as_ref().map(|e| e.imdb_id.clone()).unwrap_or_default();
        let rows = conn.execute(
            "DELETE FROM library WHERE tmdb_id = ?1 AND media_type = ?2",
            params![tmdb_id, media_type],
        )?;
        if rows > 0 || existing.is_some() {
            let key = compute_item_key(tmdb_id, media_type, &imdb_id);
            let deleted_at = now_timestamp();
            conn.execute(
                "INSERT INTO library_tombstones (item_key, imdb_id, tmdb_id, media_type, deleted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(item_key) DO UPDATE SET
                    imdb_id = excluded.imdb_id,
                    tmdb_id = excluded.tmdb_id,
                    media_type = excluded.media_type,
                    deleted_at = excluded.deleted_at",
                params![key, imdb_id, tmdb_id, media_type, deleted_at],
            )?;
            prune_expired_tombstones_inner(&conn)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// List active (non-expired) tombstones.
    pub fn list_tombstones(&self) -> Result<Vec<DeletedLibraryItem>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        prune_expired_tombstones_inner(&conn)?;
        list_tombstones_inner(&conn)
    }

    /// Export canonical CineVault `ExportEnvelope` `version: 2` JSON string.
    pub fn export_v2_json_string(&self) -> Result<String, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        prune_expired_tombstones_inner(&conn)?;
        let items = list_library_inner(&conn)?;
        let deleted_items = list_tombstones_inner(&conn)?;
        let envelope = ExportEnvelope {
            app: "CineVault".to_string(),
            version: 2,
            exported_at: now_timestamp(),
            count: items.len(),
            items,
            deleted_items,
        };
        Ok(serde_json::to_string_pretty(&envelope)?)
    }

    /// Merge remote Drive / backup JSON payload (`v2`, `v1`, raw `LibraryEntry[]`, or `{}`).
    pub fn merge_remote_sync(&self, raw_json: &str) -> Result<SyncMergeSummary, DbError> {
        let payload = parse_sync_payload(raw_json)?;
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        prune_expired_tombstones_inner(&conn)?;

        let tx = conn.transaction()?;
        let mut summary = SyncMergeSummary::default();

        // 1. Apply remote deletions
        for del in payload.deleted_items {
            if !is_tombstone_fresh(&del.deleted_at) {
                continue;
            }
            let key = if del.item_key.trim().is_empty() {
                compute_item_key(del.tmdb_id, &del.media_type, &del.imdb_id)
            } else {
                del.item_key.clone()
            };

            let local = find_matching_local(&tx, del.tmdb_id, &del.media_type, &del.imdb_id)?;
            if let Some(local_entry) = local {
                let remote_del_ts = parse_timestamp(&del.deleted_at);
                let local_upd_ts = parse_timestamp(&local_entry.date_updated);
                let remote_is_newer = match (remote_del_ts, local_upd_ts) {
                    (Some(rd), Some(lu)) => rd > lu,
                    (Some(_), None) => true,
                    _ => false,
                };
                if remote_is_newer {
                    tx.execute(
                        "DELETE FROM library WHERE tmdb_id = ?1 AND media_type = ?2",
                        params![local_entry.tmdb_id, local_entry.media_type],
                    )?;
                    upsert_tombstone_inner(
                        &tx,
                        &DeletedLibraryItem {
                            item_key: key,
                            imdb_id: if del.imdb_id.is_empty() {
                                local_entry.imdb_id
                            } else {
                                del.imdb_id
                            },
                            tmdb_id: if del.tmdb_id == 0 {
                                local_entry.tmdb_id
                            } else {
                                del.tmdb_id
                            },
                            media_type: if del.media_type.is_empty() {
                                local_entry.media_type
                            } else {
                                del.media_type
                            },
                            deleted_at: del.deleted_at,
                        },
                    )?;
                    summary.deleted += 1;
                }
            } else {
                upsert_tombstone_inner(
                    &tx,
                    &DeletedLibraryItem {
                        item_key: key,
                        imdb_id: del.imdb_id,
                        tmdb_id: del.tmdb_id,
                        media_type: del.media_type,
                        deleted_at: del.deleted_at,
                    },
                )?;
            }
        }

        // 2. Apply remote items
        for mut remote in payload.items {
            if remote.media_type.trim().is_empty() {
                remote.media_type = if remote.is_anime {
                    "tv".to_string()
                } else {
                    "movie".to_string()
                };
            }
            remote.clamp_progress();
            let remote_key = remote.item_key();

            // Check local tombstone before inserting
            if let Some(tomb) = find_tombstone(&tx, &remote_key, remote.tmdb_id, &remote.media_type, &remote.imdb_id)?
                && is_tombstone_fresh(&tomb.deleted_at)
            {
                let tomb_ts = parse_timestamp(&tomb.deleted_at);
                let rem_ts = parse_timestamp(&remote.date_updated);
                let remote_resurrects = match (rem_ts, tomb_ts) {
                    (Some(r), Some(t)) => r > t,
                    _ => false,
                };
                if !remote_resurrects {
                    summary.unchanged += 1;
                    continue;
                }
                tx.execute(
                    "DELETE FROM library_tombstones WHERE item_key = ?1",
                    params![tomb.item_key],
                )?;
            }

            if let Some(local) = find_matching_local(&tx, remote.tmdb_id, &remote.media_type, &remote.imdb_id)? {
                let remote_wins = should_remote_win(&local, &remote);
                if remote_wins {
                    let merged = merge_preserving_local_metadata(&local, &remote);
                    let mut to_save = merged;
                    upsert_entry_inner(&tx, &mut to_save)?;
                    summary.updated += 1;
                } else {
                    // Keep local progress/status, but backfill any missing metadata from remote
                    let backfilled = merge_preserving_local_metadata(&remote, &local);
                    if backfilled != local {
                        let mut to_save = backfilled;
                        upsert_entry_inner(&tx, &mut to_save)?;
                        summary.updated += 1;
                    } else {
                        summary.unchanged += 1;
                    }
                }
            } else {
                // Prevent UNIQUE(tmdb_id, media_type) collisions when Desktop exports tmdb_id == 0
                // or colliding negative IDs for distinct titles.
                if remote.tmdb_id == 0 {
                    let mut helper = remote.to_media_item();
                    helper.ensure_stable_id();
                    remote.tmdb_id = helper.tmdb_id;
                } else if remote.tmdb_id < 0
                    && get_entry_inner(&tx, remote.tmdb_id, &remote.media_type)?.is_some()
                {
                    let mut helper = remote.to_media_item();
                    helper.tmdb_id = 0;
                    helper.ensure_stable_id();
                    remote.tmdb_id = helper.tmdb_id;
                }
                if remote.date_added.trim().is_empty() {
                    remote.date_added = now_timestamp();
                }
                if remote.date_updated.trim().is_empty() {
                    remote.date_updated = remote.date_added.clone();
                }
                upsert_entry_inner(&tx, &mut remote)?;
                summary.inserted += 1;
            }
        }

        tx.commit()?;
        Ok(summary)
    }

    /// Retrieve cached JSON from `discover_cache` if younger than `max_age_secs`.
    pub fn get_discover_cache(&self, cache_key: &str, max_age_secs: i64) -> Result<Option<String>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let row: Option<(String, i64)> = conn
            .query_row(
                "SELECT payload_json, fetched_at_epoch FROM discover_cache WHERE cache_key = ?1",
                params![cache_key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((payload, fetched_at)) = row {
            let now = Utc::now().timestamp();
            if now - fetched_at <= max_age_secs {
                return Ok(Some(payload));
            }
        }
        Ok(None)
    }

    /// Store JSON payload into `discover_cache`.
    pub fn set_discover_cache(&self, cache_key: &str, payload_json: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let now = Utc::now().timestamp();
        conn.execute(
            "INSERT INTO discover_cache (cache_key, payload_json, fetched_at_epoch)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(cache_key) DO UPDATE SET
                payload_json = excluded.payload_json,
                fetched_at_epoch = excluded.fetched_at_epoch",
            params![cache_key, payload_json, now],
        )?;
        Ok(())
    }

    /// Bulk insert/update IMDb ratings rows inside a single transaction.
    pub fn upsert_imdb_ratings_batch(&self, rows: &[(String, f64, i64)]) -> Result<usize, DbError> {
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO imdb_ratings (tconst, average_rating, num_votes)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(tconst) DO UPDATE SET
                    average_rating = excluded.average_rating,
                    num_votes = excluded.num_votes",
            )?;
            for (tconst, avg, votes) in rows {
                stmt.execute(params![tconst, avg, votes])?;
            }
        }
        tx.commit()?;
        Ok(rows.len())
    }

    /// Look up IMDb rating and vote count for a `tt...` ID.
    pub fn get_imdb_rating(&self, tconst: &str) -> Result<Option<(f64, i64)>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.query_row(
            "SELECT average_rating, num_votes FROM imdb_ratings WHERE tconst = ?1",
            params![tconst.trim()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(DbError::from)
    }

    /// Return number of cached IMDb rating rows.
    pub fn imdb_ratings_count(&self) -> Result<usize, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM imdb_ratings", [], |r| r.get(0))?;
        Ok(count.max(0) as usize)
    }

    /// Last time IMDb dataset was refreshed (stored via `discover_cache` metadata key).
    pub fn get_imdb_last_refresh_epoch(&self) -> Result<Option<i64>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.query_row(
            "SELECT fetched_at_epoch FROM discover_cache WHERE cache_key = '__imdb_ratings_meta__'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(DbError::from)
    }

    pub fn mark_imdb_refreshed_now(&self, row_count: usize) -> Result<(), DbError> {
        self.set_discover_cache("__imdb_ratings_meta__", &row_count.to_string())
    }
}

const SELECT_LIBRARY_COLUMNS: &str = "SELECT
    id, tmdb_id, media_type, is_anime, title, original_title, tagline, overview,
    release_year, poster_path, backdrop_path, tmdb_rating, imdb_id, imdb_rating,
    genres, runtime, total_seasons, total_episodes, season_episode_counts,
    season_episode_runtimes, status, personal_rating, personal_notes,
    current_season, current_episode, paused_at_seconds, date_added, date_updated";

fn row_to_library_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<LibraryEntry> {
    let genres_json: String = row.get(14)?;
    let counts_json: String = row.get(18)?;
    let runtimes_json: String = row.get(19)?;
    let status_raw: String = row.get(20)?;

    Ok(LibraryEntry {
        id: row.get(0)?,
        tmdb_id: row.get(1)?,
        media_type: row.get(2)?,
        is_anime: row.get::<_, i64>(3)? != 0,
        title: row.get(4)?,
        original_title: row.get(5)?,
        tagline: row.get(6)?,
        overview: row.get(7)?,
        release_year: row.get(8)?,
        poster_path: row.get(9)?,
        backdrop_path: row.get(10)?,
        tmdb_rating: row.get(11)?,
        imdb_id: row.get(12)?,
        imdb_rating: row.get(13)?,
        genres: serde_json::from_str(&genres_json).unwrap_or_default(),
        runtime: row.get(15)?,
        total_seasons: row.get(16)?,
        total_episodes: row.get(17)?,
        season_episode_counts: serde_json::from_str(&counts_json).unwrap_or_default(),
        season_episode_runtimes: serde_json::from_str(&runtimes_json).unwrap_or_default(),
        status: WatchStatus::from_str_normalized(&status_raw),
        personal_rating: row.get(21)?,
        personal_notes: row.get(22)?,
        current_season: row.get(23)?,
        current_episode: row.get(24)?,
        paused_at_seconds: row.get(25)?,
        date_added: row.get(26)?,
        date_updated: row.get(27)?,
    })
}

fn get_entry_inner(
    conn: &Connection,
    tmdb_id: i64,
    media_type: &str,
) -> Result<Option<LibraryEntry>, DbError> {
    conn.query_row(
        &format!("{SELECT_LIBRARY_COLUMNS} FROM library WHERE tmdb_id = ?1 AND media_type = ?2"),
        params![tmdb_id, media_type],
        row_to_library_entry,
    )
    .optional()
    .map_err(DbError::from)
}

fn find_matching_local(
    conn: &Connection,
    tmdb_id: i64,
    media_type: &str,
    imdb_id: &str,
) -> Result<Option<LibraryEntry>, DbError> {
    if tmdb_id > 0
        && !media_type.trim().is_empty()
        && let Some(e) = get_entry_inner(conn, tmdb_id, media_type)?
    {
        return Ok(Some(e));
    }
    if !imdb_id.trim().is_empty() {
        return conn
            .query_row(
                &format!("{SELECT_LIBRARY_COLUMNS} FROM library WHERE imdb_id = ?1 LIMIT 1"),
                params![imdb_id.trim()],
                row_to_library_entry,
            )
            .optional()
            .map_err(DbError::from);
    }
    Ok(None)
}

fn list_library_inner(conn: &Connection) -> Result<Vec<LibraryEntry>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "{SELECT_LIBRARY_COLUMNS} FROM library ORDER BY date_updated DESC, id DESC"
    ))?;
    let rows = stmt.query_map([], row_to_library_entry)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn upsert_entry_inner(conn: &Connection, entry: &mut LibraryEntry) -> Result<i64, DbError> {
    entry.clamp_progress();
    let genres_json = serde_json::to_string(&entry.genres)?;
    let counts_json = serde_json::to_string(&entry.season_episode_counts)?;
    let runtimes_json = serde_json::to_string(&entry.season_episode_runtimes)?;

    conn.execute(
        "INSERT INTO library (
            tmdb_id, media_type, is_anime, title, original_title, tagline, overview,
            release_year, poster_path, backdrop_path, tmdb_rating, imdb_id, imdb_rating,
            genres, runtime, total_seasons, total_episodes, season_episode_counts,
            season_episode_runtimes, status, personal_rating, personal_notes,
            current_season, current_episode, paused_at_seconds, date_added, date_updated
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7,
            ?8, ?9, ?10, ?11, ?12, ?13,
            ?14, ?15, ?16, ?17, ?18,
            ?19, ?20, ?21, ?22,
            ?23, ?24, ?25, ?26, ?27
        )
        ON CONFLICT(tmdb_id, media_type) DO UPDATE SET
            is_anime = excluded.is_anime,
            title = excluded.title,
            original_title = excluded.original_title,
            tagline = excluded.tagline,
            overview = excluded.overview,
            release_year = excluded.release_year,
            poster_path = excluded.poster_path,
            backdrop_path = excluded.backdrop_path,
            tmdb_rating = excluded.tmdb_rating,
            imdb_id = excluded.imdb_id,
            imdb_rating = excluded.imdb_rating,
            genres = excluded.genres,
            runtime = excluded.runtime,
            total_seasons = excluded.total_seasons,
            total_episodes = excluded.total_episodes,
            season_episode_counts = excluded.season_episode_counts,
            season_episode_runtimes = excluded.season_episode_runtimes,
            status = excluded.status,
            personal_rating = excluded.personal_rating,
            personal_notes = excluded.personal_notes,
            current_season = excluded.current_season,
            current_episode = excluded.current_episode,
            paused_at_seconds = excluded.paused_at_seconds,
            date_updated = excluded.date_updated",
        params![
            entry.tmdb_id,
            entry.media_type,
            if entry.is_anime { 1 } else { 0 },
            entry.title,
            entry.original_title,
            entry.tagline,
            entry.overview,
            entry.release_year,
            entry.poster_path,
            entry.backdrop_path,
            entry.tmdb_rating,
            entry.imdb_id,
            entry.imdb_rating,
            genres_json,
            entry.runtime,
            entry.total_seasons,
            entry.total_episodes,
            counts_json,
            runtimes_json,
            entry.status.as_str(),
            entry.personal_rating,
            entry.personal_notes,
            entry.current_season,
            entry.current_episode,
            entry.paused_at_seconds,
            entry.date_added,
            entry.date_updated,
        ],
    )?;

    let key = entry.item_key();
    conn.execute(
        "DELETE FROM library_tombstones WHERE item_key = ?1",
        params![key],
    )?;

    let id: i64 = conn.query_row(
        "SELECT id FROM library WHERE tmdb_id = ?1 AND media_type = ?2",
        params![entry.tmdb_id, entry.media_type],
        |r| r.get(0),
    )?;
    entry.id = id;
    Ok(id)
}

fn upsert_tombstone_inner(conn: &Connection, del: &DeletedLibraryItem) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO library_tombstones (item_key, imdb_id, tmdb_id, media_type, deleted_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(item_key) DO UPDATE SET
            imdb_id = excluded.imdb_id,
            tmdb_id = excluded.tmdb_id,
            media_type = excluded.media_type,
            deleted_at = CASE
                WHEN excluded.deleted_at > library_tombstones.deleted_at THEN excluded.deleted_at
                ELSE library_tombstones.deleted_at
            END",
        params![
            del.item_key,
            del.imdb_id,
            del.tmdb_id,
            del.media_type,
            del.deleted_at
        ],
    )?;
    Ok(())
}

fn find_tombstone(
    conn: &Connection,
    item_key: &str,
    tmdb_id: i64,
    media_type: &str,
    imdb_id: &str,
) -> Result<Option<DeletedLibraryItem>, DbError> {
    if let Some(t) = conn
        .query_row(
            "SELECT item_key, imdb_id, tmdb_id, media_type, deleted_at
             FROM library_tombstones WHERE item_key = ?1 LIMIT 1",
            params![item_key],
            row_to_tombstone,
        )
        .optional()?
    {
        return Ok(Some(t));
    }
    if tmdb_id > 0 && !media_type.is_empty()
        && let Some(t) = conn
            .query_row(
                "SELECT item_key, imdb_id, tmdb_id, media_type, deleted_at
                 FROM library_tombstones WHERE tmdb_id = ?1 AND media_type = ?2 LIMIT 1",
                params![tmdb_id, media_type],
                row_to_tombstone,
            )
            .optional()?
    {
        return Ok(Some(t));
    }
    if !imdb_id.trim().is_empty() {
        return conn
            .query_row(
                "SELECT item_key, imdb_id, tmdb_id, media_type, deleted_at
                 FROM library_tombstones WHERE imdb_id = ?1 LIMIT 1",
                params![imdb_id.trim()],
                row_to_tombstone,
            )
            .optional()
            .map_err(DbError::from);
    }
    Ok(None)
}

fn row_to_tombstone(row: &rusqlite::Row<'_>) -> rusqlite::Result<DeletedLibraryItem> {
    Ok(DeletedLibraryItem {
        item_key: row.get(0)?,
        imdb_id: row.get(1)?,
        tmdb_id: row.get(2)?,
        media_type: row.get(3)?,
        deleted_at: row.get(4)?,
    })
}

fn list_tombstones_inner(conn: &Connection) -> Result<Vec<DeletedLibraryItem>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT item_key, imdb_id, tmdb_id, media_type, deleted_at
         FROM library_tombstones ORDER BY deleted_at DESC",
    )?;
    let rows = stmt.query_map([], row_to_tombstone)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn is_tombstone_fresh(deleted_at: &str) -> bool {
    let Some(dt) = parse_timestamp(deleted_at) else {
        return false;
    };
    Utc::now() - dt <= Duration::days(TOMBSTONE_RETENTION_DAYS)
}

fn prune_expired_tombstones_inner(conn: &Connection) -> Result<(), DbError> {
    let all = list_tombstones_inner(conn)?;
    for item in all {
        if !is_tombstone_fresh(&item.deleted_at) {
            conn.execute(
                "DELETE FROM library_tombstones WHERE item_key = ?1",
                params![item.item_key],
            )?;
        }
    }
    Ok(())
}

/// Compare two entries to determine whether `remote` supersedes `local`.
/// Resolves by newer ISO-8601 `date_updated`, tie-breaking on `(current_season, current_episode, paused_at_seconds)`.
fn should_remote_win(local: &LibraryEntry, remote: &LibraryEntry) -> bool {
    let local_ts = parse_timestamp(&local.date_updated);
    let remote_ts = parse_timestamp(&remote.date_updated);

    match (remote_ts, local_ts) {
        (Some(rt), Some(lt)) if rt != lt => rt > lt,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        _ => {
            let remote_prog = (
                remote.current_season,
                remote.current_episode,
                remote.paused_at_seconds,
            );
            let local_prog = (
                local.current_season,
                local.current_episode,
                local.paused_at_seconds,
            );
            remote_prog > local_prog
        }
    }
}

/// Prefer `winner`'s tracking & non-empty fields, preserving non-empty metadata from `fallback`.
fn merge_preserving_local_metadata(
    fallback: &LibraryEntry,
    winner: &LibraryEntry,
) -> LibraryEntry {
    let mut out = winner.clone();
    out.id = fallback.id;

    if out.tmdb_id == 0 && fallback.tmdb_id != 0 {
        out.tmdb_id = fallback.tmdb_id;
    }
    if out.title.trim().is_empty() {
        out.title = fallback.title.clone();
    }
    if out.original_title.trim().is_empty() {
        out.original_title = fallback.original_title.clone();
    }
    if out.tagline.trim().is_empty() {
        out.tagline = fallback.tagline.clone();
    }
    if out.overview.trim().is_empty() {
        out.overview = fallback.overview.clone();
    }
    if out.release_year.trim().is_empty() {
        out.release_year = fallback.release_year.clone();
    }
    if out.poster_path.trim().is_empty() {
        out.poster_path = fallback.poster_path.clone();
    }
    if out.backdrop_path.trim().is_empty() {
        out.backdrop_path = fallback.backdrop_path.clone();
    }
    if out.imdb_id.trim().is_empty() {
        out.imdb_id = fallback.imdb_id.clone();
    }
    if out.tmdb_rating <= 0.0 && fallback.tmdb_rating > 0.0 {
        out.tmdb_rating = fallback.tmdb_rating;
    }
    if out.imdb_rating <= 0.0 && fallback.imdb_rating > 0.0 {
        out.imdb_rating = fallback.imdb_rating;
    }
    if out.genres.is_empty() && !fallback.genres.is_empty() {
        out.genres = fallback.genres.clone();
    }
    if out.runtime <= 0 && fallback.runtime > 0 {
        out.runtime = fallback.runtime;
    }
    if out.total_seasons <= 0 && fallback.total_seasons > 0 {
        out.total_seasons = fallback.total_seasons;
    }
    if out.total_episodes <= 0 && fallback.total_episodes > 0 {
        out.total_episodes = fallback.total_episodes;
    }
    if out.season_episode_counts.is_empty() && !fallback.season_episode_counts.is_empty() {
        out.season_episode_counts = fallback.season_episode_counts.clone();
    }
    if out.season_episode_runtimes.is_empty() && !fallback.season_episode_runtimes.is_empty() {
        out.season_episode_runtimes = fallback.season_episode_runtimes.clone();
    }
    if out.date_added.trim().is_empty() {
        out.date_added = fallback.date_added.clone();
    }
    out.clamp_progress();
    out
}

#[derive(Debug, Default)]
struct ParsedSyncPayload {
    items: Vec<LibraryEntry>,
    deleted_items: Vec<DeletedLibraryItem>,
}

/// Remove `null` object fields and coerce common string/number/bool mismatches so optional
/// or slightly loosely-typed fields from Desktop never abort a full sync.
fn sanitize_entry_value(val: &mut serde_json::Value) {
    let Some(map) = val.as_object_mut() else {
        return;
    };
    map.retain(|_, v| !v.is_null());

    const INT_FIELDS: &[&str] = &[
        "id",
        "tmdb_id",
        "runtime",
        "total_seasons",
        "total_episodes",
        "personal_rating",
        "current_season",
        "current_episode",
        "paused_at_seconds",
    ];
    for &field in INT_FIELDS {
        if let Some(v) = map.get_mut(field) {
            if let Some(s) = v.as_str() {
                let parsed = s
                    .trim()
                    .parse::<i64>()
                    .or_else(|_| s.trim().parse::<f64>().map(|f| f.round() as i64));
                if let Ok(n) = parsed {
                    *v = serde_json::json!(n);
                }
            } else if let Some(f) = v.as_f64()
                && !v.is_i64()
                && !v.is_u64()
            {
                *v = serde_json::json!(f.round() as i64);
            }
        }
    }

    const FLOAT_FIELDS: &[&str] = &["tmdb_rating", "imdb_rating"];
    for &field in FLOAT_FIELDS {
        if let Some(v) = map.get_mut(field)
            && let Some(s) = v.as_str()
            && let Ok(f) = s.trim().parse::<f64>()
        {
            *v = serde_json::json!(f);
        }
    }

    if let Some(v) = map.get_mut("is_anime") {
        if let Some(n) = v.as_i64() {
            *v = serde_json::json!(n != 0);
        } else if let Some(s) = v.as_str() {
            let lower = s.trim().to_ascii_lowercase();
            if lower == "true" || lower == "1" {
                *v = serde_json::json!(true);
            } else if lower == "false" || lower == "0" {
                *v = serde_json::json!(false);
            }
        }
    }

    if let Some(v) = map.get_mut("release_year")
        && let Some(n) = v.as_i64()
    {
        *v = serde_json::json!(n.to_string());
    }
}

fn sanitize_deleted_value(val: &mut serde_json::Value) {
    let Some(map) = val.as_object_mut() else {
        return;
    };
    map.retain(|_, v| !v.is_null());
    if let Some(v) = map.get_mut("tmdb_id")
        && let Some(s) = v.as_str()
        && let Ok(n) = s.trim().parse::<i64>()
    {
        *v = serde_json::json!(n);
    }
}

fn deserialize_items_resilient(raw: Option<serde_json::Value>) -> Vec<LibraryEntry> {
    let Some(serde_json::Value::Array(arr)) = raw else {
        return Vec::new();
    };
    let mut items = Vec::with_capacity(arr.len());
    let mut skipped = 0usize;
    for (idx, mut entry_val) in arr.into_iter().enumerate() {
        sanitize_entry_value(&mut entry_val);
        match serde_json::from_value::<LibraryEntry>(entry_val) {
            Ok(entry) => items.push(entry),
            Err(err) => {
                skipped += 1;
                log::warn!("[DriveSync] Skipped malformed library entry at index {idx}: {err}");
            }
        }
    }
    if skipped > 0 {
        log::warn!(
            "[DriveSync] Parsed {} entries, skipped {} malformed entries",
            items.len(),
            skipped
        );
    }
    items
}

fn deserialize_deleted_resilient(raw: Option<serde_json::Value>) -> Vec<DeletedLibraryItem> {
    let Some(serde_json::Value::Array(arr)) = raw else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for (idx, mut del_val) in arr.into_iter().enumerate() {
        sanitize_deleted_value(&mut del_val);
        match serde_json::from_value::<DeletedLibraryItem>(del_val) {
            Ok(item) => out.push(item),
            Err(err) => {
                log::warn!("[DriveSync] Skipped malformed tombstone at index {idx}: {err}");
            }
        }
    }
    out
}

/// Parse `v2`, `v1`, raw `LibraryEntry[]`, or empty `{}` payloads resiliently.
fn parse_sync_payload(raw_json: &str) -> Result<ParsedSyncPayload, DbError> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return Ok(ParsedSyncPayload::default());
    }

    let val: serde_json::Value = serde_json::from_str(trimmed)?;
    match val {
        serde_json::Value::Array(_) => Ok(ParsedSyncPayload {
            items: deserialize_items_resilient(Some(val)),
            deleted_items: Vec::new(),
        }),
        serde_json::Value::Object(mut map) => {
            if map.is_empty() {
                return Ok(ParsedSyncPayload::default());
            }
            let version = map.get("version").and_then(|v| v.as_u64()).unwrap_or(1);
            let raw_items = map.remove("items").filter(|v| !v.is_null());
            let raw_legacy_library = map.remove("library").filter(|v| !v.is_null());
            let raw_deleted = map.remove("deleted_items").filter(|v| !v.is_null());

            let items = if version >= 2 {
                deserialize_items_resilient(raw_items.or(raw_legacy_library))
            } else {
                let primary = deserialize_items_resilient(raw_items);
                if !primary.is_empty() {
                    primary
                } else {
                    deserialize_items_resilient(raw_legacy_library)
                }
            };
            let deleted_items = deserialize_deleted_resilient(raw_deleted);
            Ok(ParsedSyncPayload {
                items,
                deleted_items,
            })
        }
        _ => Ok(ParsedSyncPayload::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(tmdb_id: i64, title: &str, updated: &str) -> LibraryEntry {
        LibraryEntry {
            tmdb_id,
            media_type: "tv".into(),
            title: title.into(),
            overview: "A gripping series.".into(),
            poster_path: "https://example.com/poster.jpg".into(),
            imdb_id: format!("tt{tmdb_id:07}"),
            imdb_rating: 8.7,
            total_seasons: 2,
            total_episodes: 20,
            season_episode_counts: vec![10, 10],
            status: WatchStatus::Watching,
            current_season: 1,
            current_episode: 3,
            paused_at_seconds: 120,
            date_added: "2026-01-01T00:00:00Z".into(),
            date_updated: updated.into(),
            ..Default::default()
        }
    }

    #[test]
    fn export_v2_roundtrip_and_status_index() {
        let db = Database::open_in_memory().unwrap();
        let mut e1 = sample_entry(101, "Severance", "2026-10-01T12:00:00Z");
        let mut e2 = sample_entry(102, "Dark", "2026-10-02T12:00:00Z");
        e2.status = WatchStatus::Completed;
        db.upsert_library_entry(&mut e1).unwrap();
        db.upsert_library_entry(&mut e2).unwrap();

        let idx = db.build_status_index().unwrap();
        assert_eq!(idx.counts.all, 2);
        assert_eq!(idx.counts.watching, 1);
        assert_eq!(idx.counts.completed, 1);
        assert!(idx.is_completed(102, "tv", ""));
        assert!(!idx.is_completed(101, "tv", ""));

        let json = db.export_v2_json_string().unwrap();
        let env: ExportEnvelope = serde_json::from_str(&json).unwrap();
        assert_eq!(env.app, "CineVault");
        assert_eq!(env.version, 2);
        assert_eq!(env.count, 2);

        let db2 = Database::open_in_memory().unwrap();
        let summary = db2.merge_remote_sync(&json).unwrap();
        assert_eq!(summary.inserted, 2);
        assert_eq!(db2.list_library().unwrap().len(), 2);
    }

    #[test]
    fn merge_conflict_resolution_and_metadata_preservation() {
        let db = Database::open_in_memory().unwrap();
        let mut local = sample_entry(500, "Andor", "2026-10-05T10:00:00Z");
        local.overview = "Detailed local overview".into();
        local.poster_path = "https://img/local.jpg".into();
        db.upsert_library_entry(&mut local).unwrap();

        // Newer remote with omitted overview & poster_path must win tracking state while preserving local metadata
        let remote = LibraryEntry {
            tmdb_id: 500,
            media_type: "tv".into(),
            title: "Andor".into(),
            status: WatchStatus::Watching,
            current_season: 1,
            current_episode: 8,
            paused_at_seconds: 55,
            date_updated: "2026-10-06T10:00:00Z".into(),
            ..Default::default()
        };
        let env = ExportEnvelope {
            items: vec![remote],
            ..Default::default()
        };
        let summary = db
            .merge_remote_sync(&serde_json::to_string(&env).unwrap())
            .unwrap();
        assert_eq!(summary.updated, 1);

        let merged = db.get_entry(500, "tv").unwrap().unwrap();
        assert_eq!(merged.current_episode, 8);
        assert_eq!(merged.paused_at_seconds, 55);
        assert_eq!(merged.overview, "Detailed local overview");
        assert_eq!(merged.poster_path, "https://img/local.jpg");
    }

    #[test]
    fn merge_tie_breaks_on_progress_and_supports_legacy_payloads() {
        let db = Database::open_in_memory().unwrap();
        let mut local = sample_entry(700, "Frieren", "2026-10-05T10:00:00Z");
        local.is_anime = true;
        local.current_episode = 4;
        db.upsert_library_entry(&mut local).unwrap();

        // Raw LibraryEntry[] with identical timestamp but higher episode count
        let mut remote = local.clone();
        remote.current_episode = 9;
        let raw_array = serde_json::to_string(&vec![remote]).unwrap();
        let summary = db.merge_remote_sync(&raw_array).unwrap();
        assert_eq!(summary.updated, 1);
        assert_eq!(db.get_entry(700, "tv").unwrap().unwrap().current_episode, 9);

        // Empty {} should be a clean no-op
        let empty = db.merge_remote_sync("{}").unwrap();
        assert_eq!(empty, SyncMergeSummary::default());
    }

    #[test]
    fn tombstone_propagates_deletion_and_prevents_stale_resurrection() {
        let db = Database::open_in_memory().unwrap();
        let mut local = sample_entry(888, "Deleted Show", "2026-10-01T00:00:00Z");
        db.upsert_library_entry(&mut local).unwrap();

        let deleted_at = format_timestamp_offset(-1);
        let env = ExportEnvelope {
            deleted_items: vec![DeletedLibraryItem {
                item_key: "tv:888".into(),
                imdb_id: "tt0000888".into(),
                tmdb_id: 888,
                media_type: "tv".into(),
                deleted_at,
            }],
            ..Default::default()
        };
        let summary = db
            .merge_remote_sync(&serde_json::to_string(&env).unwrap())
            .unwrap();
        assert_eq!(summary.deleted, 1);
        assert!(db.get_entry(888, "tv").unwrap().is_none());

        // Stale remote item older than tombstone must not resurrect
        let stale_env = ExportEnvelope {
            items: vec![sample_entry(888, "Deleted Show", "2026-10-01T00:00:00Z")],
            ..Default::default()
        };
        let stale_summary = db
            .merge_remote_sync(&serde_json::to_string(&stale_env).unwrap())
            .unwrap();
        assert_eq!(stale_summary.inserted, 0);
        assert!(db.get_entry(888, "tv").unwrap().is_none());
    }

    #[test]
    fn remove_entry_creates_tombstone_and_v1_import_normalizes_legacy_status() {
        let db = Database::open_in_memory().unwrap();
        let mut e = sample_entry(901, "Fallout", "2026-10-01T00:00:00Z");
        db.upsert_library_entry(&mut e).unwrap();
        assert!(db.remove_library_entry(901, "tv").unwrap());
        assert_eq!(db.list_tombstones().unwrap().len(), 1);

        let v1_json = r#"{
            "version": 1,
            "items": [{
                "tmdb_id": 902,
                "media_type": "movie",
                "title": "Interstellar",
                "status": "Plan to Watch",
                "date_added": "2026-10-01T00:00:00Z",
                "date_updated": "2026-10-01T00:00:00Z"
            }]
        }"#;
        let summary = db.merge_remote_sync(v1_json).unwrap();
        assert_eq!(summary.inserted, 1);
        let imported = db.get_entry(902, "movie").unwrap().unwrap();
        assert_eq!(imported.status, WatchStatus::WatchLater);
    }

    #[test]
    fn merge_desktop_payload_with_zero_tmdb_ids_nulls_and_extra_fields_preserves_all() {
        let db = Database::open_in_memory().unwrap();
        let mut items = Vec::new();
        for i in 1..=68 {
            let media_type = if i % 2 == 0 { "movie" } else { "tv" };
            let imdb_id = format!("tt{i:07}");
            items.push(serde_json::json!({
                "tmdb_id": 0,
                "media_type": media_type,
                "is_anime": if i % 5 == 0 { 1 } else { 0 },
                "title": format!("Desktop Title {i}"),
                "original_title": null,
                "tagline": null,
                "overview": null,
                "release_year": 2024,
                "poster_path": null,
                "imdb_id": imdb_id,
                "imdb_rating": "8.4",
                "genres": null,
                "runtime": "115",
                "status": if i % 3 == 0 { "Plan to Watch" } else { "Watching" },
                "priority": "High",
                "personal_notes": null,
                "current_season": "1",
                "current_episode": "2",
                "date_added": "2026-10-01T00:00:00Z",
                "date_updated": "2026-10-02T00:00:00Z"
            }));
        }
        let payload = serde_json::json!({
            "app": "CineVault",
            "version": 2,
            "exported_at": "2026-12-26T12:00:00Z",
            "count": 68,
            "items": items,
            "deleted_items": null
        });

        let summary = db
            .merge_remote_sync(&serde_json::to_string(&payload).unwrap())
            .unwrap();
        assert_eq!(summary.inserted, 68);
        let stored = db.list_library().unwrap();
        assert_eq!(stored.len(), 68);
        assert!(stored.iter().all(|e| e.tmdb_id != 0));

        // Re-merging the same payload must match existing entries via imdb_id and not duplicate.
        let second = db
            .merge_remote_sync(&serde_json::to_string(&payload).unwrap())
            .unwrap();
        assert_eq!(second.inserted, 0);
        assert_eq!(db.list_library().unwrap().len(), 68);
    }

    fn format_timestamp_offset(days: i64) -> String {
        crate::models::format_timestamp(Utc::now() + Duration::days(days))
    }
}
