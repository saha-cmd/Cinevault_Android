use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use chrono::{Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

use crate::models::{
    DeletedLibraryItem, ExportEnvelope, LibraryEntry, MediaItem, SyncMergeReport, SyncMergeSummary,
    WatchStatus, compute_canonical_item_key, compute_item_key, is_real_tmdb_id,
    normalize_media_type, now_timestamp, parse_timestamp,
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
    pub by_title: HashMap<(String, String, String), WatchStatus>,
    pub counts: StatusCounts,
}

impl LibraryStatusIndex {
    pub fn status_for(&self, tmdb_id: i64, media_type: &str, imdb_id: &str) -> Option<WatchStatus> {
        let trimmed_imdb = imdb_id.trim();
        if !trimmed_imdb.is_empty()
            && let Some(&st) = self.by_imdb.get(&trimmed_imdb.to_ascii_lowercase())
        {
            return Some(st);
        }
        if is_real_tmdb_id(tmdb_id) {
            let key = compute_item_key(tmdb_id, media_type, "");
            if let Some(&st) = self.by_key.get(&key) {
                return Some(st);
            }
        }
        None
    }

    /// Resolve watch status for a `MediaItem`, falling back to normalized
    /// `(media_type, title, release_year)` when IDs are synthetic or missing.
    pub fn status_for_item(&self, item: &MediaItem) -> Option<WatchStatus> {
        if let Some(st) = self.status_for(item.tmdb_id, &item.media_type, &item.imdb_id) {
            return Some(st);
        }
        let norm_title = item.title.trim().to_ascii_lowercase();
        if !norm_title.is_empty() {
            let key = (
                normalize_media_type(&item.media_type),
                norm_title,
                item.release_year.trim().to_string(),
            );
            if let Some(&st) = self.by_title.get(&key) {
                return Some(st);
            }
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
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS library (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                tmdb_id INTEGER NOT NULL DEFAULT 0,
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
                extra_json TEXT NOT NULL DEFAULT '{}'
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
            );",
        )?;

        migrate_library_table_if_needed(&mut conn)?;

        conn.execute_batch(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_library_tmdb_pos
                ON library(tmdb_id, media_type)
                WHERE tmdb_id > 0 AND tmdb_id < 100000000;
             CREATE UNIQUE INDEX IF NOT EXISTS idx_library_imdb_fallback
                ON library(imdb_id, media_type)
                WHERE imdb_id != '';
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

    /// Fetch a single entry by primary-key row `id`.
    pub fn get_entry_by_id(&self, id: i64) -> Result<Option<LibraryEntry>, DbError> {
        if id <= 0 {
            return Ok(None);
        }
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        get_entry_by_id_inner(&conn, id)
    }

    /// Fetch a single entry using canonical identity matching (row `id`, `imdb_id`, real `tmdb_id`, or `title+year`).
    pub fn get_entry_by_identity(
        &self,
        row_id: i64,
        tmdb_id: i64,
        media_type: &str,
        imdb_id: &str,
        title: &str,
        release_year: &str,
    ) -> Result<Option<LibraryEntry>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        if row_id > 0
            && let Some(e) = get_entry_by_id_inner(&conn, row_id)?
        {
            return Ok(Some(e));
        }
        find_matching_local(&conn, tmdb_id, media_type, imdb_id, title, release_year)
    }

    /// Fetch a single entry by positive `(tmdb_id, media_type)`.
    pub fn get_entry(&self, tmdb_id: i64, media_type: &str) -> Result<Option<LibraryEntry>, DbError> {
        if tmdb_id <= 0 {
            return Ok(None);
        }
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        get_entry_inner(&conn, tmdb_id, media_type)
    }

    /// Fetch a single entry by IMDb ID (`tt...`, case-insensitive).
    pub fn get_entry_by_imdb(&self, imdb_id: &str) -> Result<Option<LibraryEntry>, DbError> {
        let trimmed = imdb_id.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        conn.query_row(
            &format!("{SELECT_LIBRARY_COLUMNS} FROM library WHERE LOWER(TRIM(imdb_id)) = LOWER(?1) LIMIT 1"),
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
            if is_real_tmdb_id(e.tmdb_id) {
                index
                    .by_key
                    .insert(compute_item_key(e.tmdb_id, &e.media_type, ""), e.status);
            }
            if !e.imdb_id.trim().is_empty() {
                index
                    .by_imdb
                    .insert(e.imdb_id.trim().to_ascii_lowercase(), e.status);
            }
            let norm_title = e.title.trim().to_ascii_lowercase();
            if !norm_title.is_empty() {
                index.by_title.insert(
                    (
                        normalize_media_type(&e.media_type),
                        norm_title,
                        e.release_year.trim().to_string(),
                    ),
                    e.status,
                );
            }
        }
        Ok(index)
    }

    /// Persist inferred `genres` onto an existing library row ONLY when its current `genres`
    /// column is empty (`''` or `'[]'`). Does NOT modify `date_updated`, `status`, or trigger sync.
    pub fn update_entry_genres_if_empty(
        &self,
        tmdb_id: i64,
        media_type: &str,
        imdb_id: &str,
        genres: &[String],
    ) -> Result<bool, DbError> {
        let cleaned: Vec<String> = genres
            .iter()
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty())
            .collect();
        if cleaned.is_empty() {
            return Ok(false);
        }
        let genres_json = serde_json::to_string(&cleaned)?;
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let updated = if tmdb_id > 0 {
            conn.execute(
                "UPDATE library SET genres = ?1
                 WHERE tmdb_id = ?2 AND media_type = ?3
                   AND (genres IS NULL OR TRIM(genres) = '' OR TRIM(genres) = '[]')",
                params![genres_json, tmdb_id, media_type],
            )?
        } else {
            0
        };
        if updated > 0 {
            return Ok(true);
        }
        let trimmed_imdb = imdb_id.trim();
        if !trimmed_imdb.is_empty() {
            let by_imdb = conn.execute(
                "UPDATE library SET genres = ?1
                 WHERE LOWER(imdb_id) = LOWER(?2)
                   AND (genres IS NULL OR TRIM(genres) = '' OR TRIM(genres) = '[]')",
                params![genres_json, trimmed_imdb],
            )?;
            return Ok(by_imdb > 0);
        }
        Ok(false)
    }

    /// Update status for an existing library entry (matches positive `tmdb_id` safely).
    pub fn update_status(
        &self,
        tmdb_id: i64,
        media_type: &str,
        status: WatchStatus,
    ) -> Result<Option<LibraryEntry>, DbError> {
        if tmdb_id <= 0 {
            return Ok(None);
        }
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

    /// Advance an entry by +1 episode using canonical row identity and persist.
    pub fn increment_episode_by_identity(
        &self,
        row_id: i64,
        tmdb_id: i64,
        media_type: &str,
        imdb_id: &str,
        title: &str,
        release_year: &str,
    ) -> Result<Option<LibraryEntry>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let existing = if row_id > 0 {
            get_entry_by_id_inner(&conn, row_id)?
        } else {
            None
        }
        .or(find_matching_local(&conn, tmdb_id, media_type, imdb_id, title, release_year)?);
        let Some(mut entry) = existing else {
            return Ok(None);
        };
        entry.increment_episode();
        upsert_entry_inner(&conn, &mut entry)?;
        Ok(Some(entry))
    }

    /// Advance an entry by +1 episode (with season rollover / auto-complete) and persist.
    pub fn increment_episode(
        &self,
        tmdb_id: i64,
        media_type: &str,
    ) -> Result<Option<LibraryEntry>, DbError> {
        if tmdb_id <= 0 {
            return Ok(None);
        }
        self.increment_episode_by_identity(0, tmdb_id, media_type, "", "", "")
    }

    /// Delete an entry by canonical identity (`id`, `imdb_id`, real `tmdb_id`, or `title+year`)
    /// and write a 90-day tombstone for bidirectional Drive sync.
    pub fn remove_library_entry_by_identity(
        &self,
        row_id: i64,
        tmdb_id: i64,
        media_type: &str,
        imdb_id: &str,
        title: &str,
        release_year: &str,
    ) -> Result<bool, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let existing = if row_id > 0 {
            get_entry_by_id_inner(&conn, row_id)?
        } else {
            None
        }
        .or(find_matching_local(&conn, tmdb_id, media_type, imdb_id, title, release_year)?);

        let Some(target) = existing else {
            return Ok(false);
        };
        let rows = conn.execute("DELETE FROM library WHERE id = ?1", params![target.id])?;
        if rows > 0 {
            let key = target.item_key();
            let deleted_at = now_timestamp();
            upsert_tombstone_inner(
                &conn,
                &DeletedLibraryItem {
                    item_key: key,
                    imdb_id: target.imdb_id.trim().to_ascii_lowercase(),
                    tmdb_id: target.tmdb_id,
                    media_type: normalize_media_type(&target.media_type),
                    deleted_at,
                },
            )?;
            prune_expired_tombstones_inner(&conn)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Delete an entry by positive `(tmdb_id, media_type)` and write a 90-day tombstone.
    pub fn remove_library_entry(&self, tmdb_id: i64, media_type: &str) -> Result<bool, DbError> {
        if tmdb_id <= 0 {
            return Ok(false);
        }
        self.remove_library_entry_by_identity(0, tmdb_id, media_type, "", "", "")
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
        Ok(self.merge_remote_sync_detailed(raw_json)?.summary)
    }

    /// Merge remote Drive / backup JSON payload returning honest before/after/remote counts.
    pub fn merge_remote_sync_detailed(&self, raw_json: &str) -> Result<SyncMergeReport, DbError> {
        let payload = parse_sync_payload(raw_json)?;
        let remote_count = payload.items.len();
        let remote_deleted_count = payload.deleted_items.len();
        let mut conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        prune_expired_tombstones_inner(&conn)?;

        let tx = conn.transaction()?;
        let before_count = count_library_rows(&tx)?;
        let mut summary = SyncMergeSummary::default();
        let mut blocked_by_tombstone = 0usize;

        // 1. Apply remote deletions using canonical matching and delete by row `id`
        for del in payload.deleted_items {
            if !is_tombstone_fresh(&del.deleted_at) {
                continue;
            }
            let norm_mt = normalize_media_type(&del.media_type);
            let norm_imdb = del.imdb_id.trim().to_ascii_lowercase();
            let key = if del.item_key.trim().is_empty() {
                compute_item_key(del.tmdb_id, &norm_mt, &norm_imdb)
            } else {
                del.item_key.trim().to_string()
            };

            let local = find_matching_local(&tx, del.tmdb_id, &norm_mt, &norm_imdb, "", "")?;
            if let Some(local_entry) = local {
                let remote_del_ts = parse_timestamp(&del.deleted_at);
                let local_upd_ts = parse_timestamp(&local_entry.date_updated);
                let remote_is_newer = match (remote_del_ts, local_upd_ts) {
                    (Some(rd), Some(lu)) => rd > lu,
                    (Some(_), None) => true,
                    _ => false,
                };
                if remote_is_newer {
                    tx.execute("DELETE FROM library WHERE id = ?1", params![local_entry.id])?;
                    upsert_tombstone_inner(
                        &tx,
                        &DeletedLibraryItem {
                            item_key: if !local_entry.imdb_id.trim().is_empty()
                                || is_real_tmdb_id(local_entry.tmdb_id)
                            {
                                local_entry.item_key()
                            } else {
                                key
                            },
                            imdb_id: if norm_imdb.is_empty() {
                                local_entry.imdb_id.trim().to_ascii_lowercase()
                            } else {
                                norm_imdb
                            },
                            tmdb_id: if del.tmdb_id == 0 {
                                local_entry.tmdb_id
                            } else {
                                del.tmdb_id
                            },
                            media_type: norm_mt,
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
                        imdb_id: norm_imdb,
                        tmdb_id: del.tmdb_id,
                        media_type: norm_mt,
                        deleted_at: del.deleted_at,
                    },
                )?;
            }
        }

        // 2. Apply remote items
        for mut remote in payload.items {
            remote.imdb_id = remote.imdb_id.trim().to_string();
            if remote.media_type.trim().is_empty() {
                remote.media_type = if remote.is_anime {
                    "tv".to_string()
                } else {
                    "movie".to_string()
                };
            } else {
                remote.media_type = normalize_media_type(&remote.media_type);
            }
            remote.clamp_progress();
            let remote_key = remote.item_key();

            // Check local tombstone before inserting
            if let Some(tomb) = find_tombstone(
                &tx,
                &remote_key,
                remote.tmdb_id,
                &remote.media_type,
                &remote.imdb_id,
                &remote.title,
                &remote.release_year,
            )? && is_tombstone_fresh(&tomb.deleted_at)
            {
                let tomb_ts = parse_timestamp(&tomb.deleted_at);
                let rem_ts = parse_timestamp(&remote.date_updated);
                let remote_resurrects = match (rem_ts, tomb_ts) {
                    (Some(r), Some(t)) => r > t,
                    _ => false,
                };
                if !remote_resurrects {
                    summary.unchanged += 1;
                    blocked_by_tombstone += 1;
                    continue;
                }
                tx.execute(
                    "DELETE FROM library_tombstones WHERE item_key = ?1",
                    params![tomb.item_key],
                )?;
            }

            if let Some(local) = find_matching_local(
                &tx,
                remote.tmdb_id,
                &remote.media_type,
                &remote.imdb_id,
                &remote.title,
                &remote.release_year,
            )? {
                let remote_wins = should_remote_win(&local, &remote);
                if remote_wins {
                    let mut to_save = merge_preserving_local_metadata(&local, &remote);
                    to_save.id = local.id;
                    upsert_entry_inner(&tx, &mut to_save)?;
                    summary.updated += 1;
                } else {
                    // Keep local progress/status, but backfill any missing metadata/extras from remote
                    let mut backfilled = merge_preserving_local_metadata(&remote, &local);
                    backfilled.id = local.id;
                    if backfilled != local {
                        upsert_entry_inner(&tx, &mut backfilled)?;
                        summary.updated += 1;
                    } else {
                        summary.unchanged += 1;
                    }
                }
            } else {
                // Keep tmdb_id as-is (including 0 and synthetic IDs >= 100M); partial unique indexes
                // safely allow distinct imdb_id or keyless title+year entries to coexist.
                remote.id = 0;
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

        let after_count = count_library_rows(&tx)?;
        tx.commit()?;

        let net_delta = after_count as i64 - before_count as i64;
        log::info!(
            "[DriveSync] Merge complete: remote_count={} remote_deleted={} before_count={} after_count={} net_delta={:+} inserted={} updated={} deleted={} unchanged={} blocked_by_tombstone={}",
            remote_count,
            remote_deleted_count,
            before_count,
            after_count,
            net_delta,
            summary.inserted,
            summary.updated,
            summary.deleted,
            summary.unchanged,
            blocked_by_tombstone
        );

        let valid_tombstone_deletes = summary.deleted + blocked_by_tombstone;
        Ok(SyncMergeReport {
            summary,
            before_count,
            after_count,
            remote_count,
            remote_deleted_count,
            valid_tombstone_deletes,
        })
    }

    /// Return raw JSON payloads for all cached Discover feeds (`cache_key LIKE 'discover:%'`).
    pub fn list_discover_cache_payloads(&self) -> Result<Vec<String>, DbError> {
        let conn = self.conn.lock().map_err(|_| DbError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM discover_cache WHERE cache_key LIKE 'discover:%'",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut payloads = Vec::new();
        for row in rows {
            payloads.push(row?);
        }
        Ok(payloads)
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

/// Safety guard preventing a partial local library from shrinking a larger Drive file.
pub fn check_shrink_guard(
    remote_count: usize,
    after_count: usize,
    valid_tombstone_deletes: usize,
) -> Result<(), String> {
    if remote_count > 10 {
        let min_allowed = remote_count.saturating_sub(valid_tombstone_deletes);
        if after_count < min_allowed {
            return Err(format!(
                "Shrink protection aborted Drive upload: remote had {remote_count} items, local has {after_count} after {valid_tombstone_deletes} valid deletion(s)."
            ));
        }
    }
    Ok(())
}

fn migrate_library_table_if_needed(conn: &mut Connection) -> Result<(), DbError> {
    let table_sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'library'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(ddl) = table_sql else {
        return Ok(());
    };

    let normalized_ddl: String = ddl
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    let has_blanket_unique = normalized_ddl.contains("unique(tmdb_id,media_type)");

    let mut has_extra_col = false;
    {
        let mut stmt = conn.prepare("PRAGMA table_info(library)")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(1)?;
            if name.eq_ignore_ascii_case("extra_json") {
                has_extra_col = true;
                break;
            }
        }
    }

    if has_blanket_unique {
        log::info!("[DB] Rebuilding legacy library table without UNIQUE(tmdb_id, media_type)");
        conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
        let tx = conn.transaction()?;
        tx.execute_batch(
            "CREATE TABLE library_new (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                tmdb_id INTEGER NOT NULL DEFAULT 0,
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
                extra_json TEXT NOT NULL DEFAULT '{}'
            );",
        )?;
        let extra_expr = if has_extra_col { "COALESCE(extra_json, '{}')" } else { "'{}'" };
        tx.execute(
            &format!(
                "INSERT INTO library_new (
                    id, tmdb_id, media_type, is_anime, title, original_title, tagline, overview,
                    release_year, poster_path, backdrop_path, tmdb_rating, imdb_id, imdb_rating,
                    genres, runtime, total_seasons, total_episodes, season_episode_counts,
                    season_episode_runtimes, status, personal_rating, personal_notes,
                    current_season, current_episode, paused_at_seconds, date_added, date_updated,
                    extra_json
                ) SELECT
                    id, tmdb_id, media_type, is_anime, title, original_title, tagline, overview,
                    release_year, poster_path, backdrop_path, tmdb_rating, imdb_id, imdb_rating,
                    genres, runtime, total_seasons, total_episodes, season_episode_counts,
                    season_episode_runtimes, status, personal_rating, personal_notes,
                    current_season, current_episode, paused_at_seconds, date_added, date_updated,
                    {extra_expr}
                 FROM library"
            ),
            [],
        )?;
        tx.execute_batch(
            "DROP TABLE library;
             ALTER TABLE library_new RENAME TO library;",
        )?;
        tx.commit()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    } else if !has_extra_col {
        conn.execute(
            "ALTER TABLE library ADD COLUMN extra_json TEXT NOT NULL DEFAULT '{}'",
            [],
        )?;
    }

    Ok(())
}

fn count_library_rows(conn: &Connection) -> Result<usize, DbError> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM library", [], |r| r.get(0))?;
    Ok(count.max(0) as usize)
}

const SELECT_LIBRARY_COLUMNS: &str = "SELECT
    id, tmdb_id, media_type, is_anime, title, original_title, tagline, overview,
    release_year, poster_path, backdrop_path, tmdb_rating, imdb_id, imdb_rating,
    genres, runtime, total_seasons, total_episodes, season_episode_counts,
    season_episode_runtimes, status, personal_rating, personal_notes,
    current_season, current_episode, paused_at_seconds, date_added, date_updated, extra_json";

fn row_to_library_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<LibraryEntry> {
    let genres_json: String = row.get(14)?;
    let counts_json: String = row.get(18)?;
    let runtimes_json: String = row.get(19)?;
    let status_raw: String = row.get(20)?;
    let extra_raw: String = row.get(28).unwrap_or_else(|_| "{}".to_string());
    let extra: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&extra_raw).unwrap_or_default();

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
        extra,
    })
}

fn get_entry_by_id_inner(conn: &Connection, id: i64) -> Result<Option<LibraryEntry>, DbError> {
    conn.query_row(
        &format!("{SELECT_LIBRARY_COLUMNS} FROM library WHERE id = ?1 LIMIT 1"),
        params![id],
        row_to_library_entry,
    )
    .optional()
    .map_err(DbError::from)
}

fn get_entry_inner(
    conn: &Connection,
    tmdb_id: i64,
    media_type: &str,
) -> Result<Option<LibraryEntry>, DbError> {
    if tmdb_id <= 0 {
        return Ok(None);
    }
    let mt = normalize_media_type(media_type);
    conn.query_row(
        &format!("{SELECT_LIBRARY_COLUMNS} FROM library WHERE tmdb_id = ?1 AND LOWER(TRIM(media_type)) = ?2 LIMIT 1"),
        params![tmdb_id, mt],
        row_to_library_entry,
    )
    .optional()
    .map_err(DbError::from)
}

/// Canonical cross-platform matcher:
/// 1. Non-empty trimmed lowercase `imdb_id` (preferring matching `media_type` to avoid movie/tv collisions).
/// 2. Real positive `tmdb_id` (`> 0 && < 100_000_000`) + normalized `media_type`.
/// 3. Normalized `(media_type, trim(lower(title)), trim(release_year))` fallback when keyless/synthetic.
fn find_matching_local(
    conn: &Connection,
    tmdb_id: i64,
    media_type: &str,
    imdb_id: &str,
    title: &str,
    release_year: &str,
) -> Result<Option<LibraryEntry>, DbError> {
    let norm_imdb = imdb_id.trim().to_ascii_lowercase();
    let norm_mt = normalize_media_type(media_type);

    if !norm_imdb.is_empty() {
        if let Some(e) = conn
            .query_row(
                &format!(
                    "{SELECT_LIBRARY_COLUMNS} FROM library
                     WHERE LOWER(TRIM(imdb_id)) = ?1 AND LOWER(TRIM(media_type)) = ?2
                     LIMIT 1"
                ),
                params![norm_imdb, norm_mt],
                row_to_library_entry,
            )
            .optional()?
        {
            return Ok(Some(e));
        }
        if let Some(e) = conn
            .query_row(
                &format!(
                    "{SELECT_LIBRARY_COLUMNS} FROM library
                     WHERE LOWER(TRIM(imdb_id)) = ?1
                     LIMIT 1"
                ),
                params![norm_imdb],
                row_to_library_entry,
            )
            .optional()?
        {
            return Ok(Some(e));
        }
    }

    if is_real_tmdb_id(tmdb_id)
        && let Some(e) = get_entry_inner(conn, tmdb_id, &norm_mt)?
    {
        return Ok(Some(e));
    }

    let norm_title = title.trim().to_lowercase();
    let norm_year = release_year.trim();
    if norm_imdb.is_empty() && !is_real_tmdb_id(tmdb_id) && !norm_title.is_empty() {
        return conn
            .query_row(
                &format!(
                    "{SELECT_LIBRARY_COLUMNS} FROM library
                     WHERE LOWER(TRIM(media_type)) = ?1
                       AND LOWER(TRIM(title)) = ?2
                       AND TRIM(release_year) = ?3
                     LIMIT 1"
                ),
                params![norm_mt, norm_title, norm_year],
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
    let norm_mt = normalize_media_type(&entry.media_type);
    entry.media_type = norm_mt;
    entry.imdb_id = entry.imdb_id.trim().to_string();

    let genres_json = serde_json::to_string(&entry.genres)?;
    let counts_json = serde_json::to_string(&entry.season_episode_counts)?;
    let runtimes_json = serde_json::to_string(&entry.season_episode_runtimes)?;
    let extra_json = serde_json::to_string(&entry.extra)?;

    let existing_id = if entry.id > 0 && get_entry_by_id_inner(conn, entry.id)?.is_some() {
        Some(entry.id)
    } else {
        find_matching_local(
            conn,
            entry.tmdb_id,
            &entry.media_type,
            &entry.imdb_id,
            &entry.title,
            &entry.release_year,
        )?
        .map(|e| e.id)
    };

    let row_id = if let Some(id) = existing_id {
        conn.execute(
            "UPDATE library SET
                tmdb_id = ?1,
                media_type = ?2,
                is_anime = ?3,
                title = ?4,
                original_title = ?5,
                tagline = ?6,
                overview = ?7,
                release_year = ?8,
                poster_path = ?9,
                backdrop_path = ?10,
                tmdb_rating = ?11,
                imdb_id = ?12,
                imdb_rating = ?13,
                genres = ?14,
                runtime = ?15,
                total_seasons = ?16,
                total_episodes = ?17,
                season_episode_counts = ?18,
                season_episode_runtimes = ?19,
                status = ?20,
                personal_rating = ?21,
                personal_notes = ?22,
                current_season = ?23,
                current_episode = ?24,
                paused_at_seconds = ?25,
                date_updated = ?26,
                extra_json = ?27
            WHERE id = ?28",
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
                entry.date_updated,
                extra_json,
                id,
            ],
        )?;
        id
    } else {
        conn.execute(
            "INSERT INTO library (
                tmdb_id, media_type, is_anime, title, original_title, tagline, overview,
                release_year, poster_path, backdrop_path, tmdb_rating, imdb_id, imdb_rating,
                genres, runtime, total_seasons, total_episodes, season_episode_counts,
                season_episode_runtimes, status, personal_rating, personal_notes,
                current_season, current_episode, paused_at_seconds, date_added, date_updated,
                extra_json
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, ?15, ?16, ?17, ?18,
                ?19, ?20, ?21, ?22,
                ?23, ?24, ?25, ?26, ?27,
                ?28
            )",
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
                extra_json,
            ],
        )?;
        conn.last_insert_rowid()
    };

    entry.id = row_id;
    let key = entry.item_key();
    conn.execute(
        "DELETE FROM library_tombstones WHERE item_key = ?1",
        params![key],
    )?;
    if !entry.imdb_id.is_empty() {
        conn.execute(
            "DELETE FROM library_tombstones WHERE LOWER(TRIM(imdb_id)) = LOWER(?1)",
            params![entry.imdb_id],
        )?;
    }
    if is_real_tmdb_id(entry.tmdb_id) {
        conn.execute(
            "DELETE FROM library_tombstones WHERE tmdb_id = ?1 AND LOWER(TRIM(media_type)) = ?2",
            params![entry.tmdb_id, entry.media_type],
        )?;
    }
    Ok(row_id)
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
    title: &str,
    release_year: &str,
) -> Result<Option<DeletedLibraryItem>, DbError> {
    if !item_key.trim().is_empty()
        && let Some(t) = conn
            .query_row(
                "SELECT item_key, imdb_id, tmdb_id, media_type, deleted_at
                 FROM library_tombstones WHERE item_key = ?1 LIMIT 1",
                params![item_key.trim()],
                row_to_tombstone,
            )
            .optional()?
    {
        return Ok(Some(t));
    }

    let norm_imdb = imdb_id.trim().to_ascii_lowercase();
    let norm_mt = normalize_media_type(media_type);

    if !norm_imdb.is_empty() {
        if let Some(t) = conn
            .query_row(
                "SELECT item_key, imdb_id, tmdb_id, media_type, deleted_at
                 FROM library_tombstones
                 WHERE LOWER(TRIM(imdb_id)) = ?1 AND LOWER(TRIM(media_type)) = ?2
                 LIMIT 1",
                params![norm_imdb, norm_mt],
                row_to_tombstone,
            )
            .optional()?
        {
            return Ok(Some(t));
        }
        if let Some(t) = conn
            .query_row(
                "SELECT item_key, imdb_id, tmdb_id, media_type, deleted_at
                 FROM library_tombstones
                 WHERE LOWER(TRIM(imdb_id)) = ?1
                 LIMIT 1",
                params![norm_imdb],
                row_to_tombstone,
            )
            .optional()?
        {
            return Ok(Some(t));
        }
    }

    if is_real_tmdb_id(tmdb_id)
        && let Some(t) = conn
            .query_row(
                "SELECT item_key, imdb_id, tmdb_id, media_type, deleted_at
                 FROM library_tombstones
                 WHERE tmdb_id = ?1 AND LOWER(TRIM(media_type)) = ?2
                 LIMIT 1",
                params![tmdb_id, norm_mt],
                row_to_tombstone,
            )
            .optional()?
    {
        return Ok(Some(t));
    }

    if norm_imdb.is_empty() && !is_real_tmdb_id(tmdb_id) && !title.trim().is_empty() {
        let title_key = compute_canonical_item_key(tmdb_id, &norm_mt, "", title, release_year);
        return conn
            .query_row(
                "SELECT item_key, imdb_id, tmdb_id, media_type, deleted_at
                 FROM library_tombstones WHERE item_key = ?1 LIMIT 1",
                params![title_key],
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
    for (k, v) in &fallback.extra {
        out.extra.entry(k.clone()).or_insert_with(|| v.clone());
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
        assert!(stored
            .iter()
            .all(|e| e.extra.get("priority").and_then(|v| v.as_str()) == Some("High")));

        // Re-merging the same payload must match existing entries via imdb_id and not duplicate.
        let second = db
            .merge_remote_sync(&serde_json::to_string(&payload).unwrap())
            .unwrap();
        assert_eq!(second.inserted, 0);
        assert_eq!(db.list_library().unwrap().len(), 68);
    }

    #[test]
    fn legacy_unique_constraint_migration_preserves_rows_and_allows_multiple_zero_tmdb() {
        let dir = std::env::temp_dir().join("cinevault_legacy_unique_migration_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("legacy.db");

        // Create legacy table WITH table-level UNIQUE(tmdb_id, media_type) and WITHOUT extra_json
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE library (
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
                INSERT INTO library (tmdb_id, media_type, title, imdb_id, date_added, date_updated)
                VALUES (0, 'movie', 'Existing Zero ID', 'tt0000001', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )
            .unwrap();
        }

        let db = Database::open(&db_path).unwrap();
        assert_eq!(db.list_library().unwrap().len(), 1);

        let mut second = LibraryEntry {
            tmdb_id: 0,
            media_type: "movie".into(),
            title: "Second Zero ID".into(),
            imdb_id: "tt0000002".into(),
            date_added: "2026-01-02T00:00:00Z".into(),
            date_updated: "2026-01-02T00:00:00Z".into(),
            ..Default::default()
        };
        db.upsert_library_entry(&mut second).unwrap();
        assert_eq!(db.list_library().unwrap().len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keyless_zero_tmdb_entries_coexist_and_delete_independently() {
        let db = Database::open_in_memory().unwrap();
        let payload = serde_json::json!({
            "app": "CineVault",
            "version": 2,
            "items": [
                {
                    "tmdb_id": 0,
                    "media_type": "movie",
                    "imdb_id": "",
                    "title": "Indie Film Alpha",
                    "release_year": "2021",
                    "status": "Watch Later",
                    "date_added": "2026-01-01T00:00:00Z",
                    "date_updated": "2026-01-01T00:00:00Z"
                },
                {
                    "tmdb_id": 0,
                    "media_type": "movie",
                    "imdb_id": "",
                    "title": "Indie Film Beta",
                    "release_year": "2022",
                    "status": "Watching",
                    "date_added": "2026-01-02T00:00:00Z",
                    "date_updated": "2026-01-02T00:00:00Z"
                }
            ]
        });

        let report = db
            .merge_remote_sync_detailed(&serde_json::to_string(&payload).unwrap())
            .unwrap();
        assert_eq!(report.summary.inserted, 2);
        assert_eq!(report.after_count, 2);

        let entries = db.list_library().unwrap();
        assert_eq!(entries.len(), 2);
        let alpha = entries.iter().find(|e| e.title == "Indie Film Alpha").unwrap();
        assert!(
            db.remove_library_entry_by_identity(
                alpha.id,
                alpha.tmdb_id,
                &alpha.media_type,
                &alpha.imdb_id,
                &alpha.title,
                &alpha.release_year,
            )
            .unwrap()
        );
        let remaining = db.list_library().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].title, "Indie Film Beta");
    }

    #[test]
    fn unknown_desktop_fields_survive_deserialize_merge_and_export_v2() {
        let db = Database::open_in_memory().unwrap();
        let raw = r#"{
            "app": "CineVault",
            "version": 2,
            "items": [{
                "tmdb_id": 0,
                "media_type": "movie",
                "imdb_id": "tt1234567",
                "title": "Priority Test Film",
                "status": "Watch Later",
                "priority": "High",
                "watch_priority": 2,
                "custom_future_flag": true,
                "date_added": "2026-10-01T00:00:00Z",
                "date_updated": "2026-10-02T00:00:00Z"
            }]
        }"#;
        db.merge_remote_sync(raw).unwrap();

        let exported = db.export_v2_json_string().unwrap();
        let val: serde_json::Value = serde_json::from_str(&exported).unwrap();
        let first = &val["items"][0];
        assert_eq!(first["priority"], "High");
        assert_eq!(first["watch_priority"], 2);
        assert_eq!(first["custom_future_flag"], true);
    }

    #[test]
    fn shrink_guard_blocks_unexplained_drive_shrinkage() {
        assert!(check_shrink_guard(68, 7, 0).is_err());
        assert!(check_shrink_guard(68, 66, 2).is_ok());
        assert!(check_shrink_guard(68, 68, 0).is_ok());
        assert!(check_shrink_guard(5, 2, 0).is_ok());
    }

    fn format_timestamp_offset(days: i64) -> String {
        crate::models::format_timestamp(Utc::now() + Duration::days(days))
    }
}
