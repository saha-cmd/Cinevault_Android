use std::io::{BufRead, BufReader, Cursor};

use flate2::read::GzDecoder;
use reqwest::Client;
use serde::Deserialize;
use thiserror::Error;

use crate::db::{Database, DbError};
use crate::models::MediaItem;

const RATINGS_DATASET_URL: &str = "https://datasets.imdbws.com/title.ratings.tsv.gz";
const SEVEN_DAYS_SECS: i64 = 7 * 24 * 60 * 60;

#[derive(Debug, Error)]
pub enum ImdbError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("HTTP status {0} for {1}")]
    HttpStatus(u16, String),
    #[error("JSON parse error for {0}: {1}")]
    Json(String, String),
    #[error("Database error: {0}")]
    Db(#[from] DbError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Deserialize)]
struct SuggestionResponse {
    #[serde(default)]
    d: Vec<SuggestionEntry>,
}

#[derive(Debug, Deserialize)]
struct SuggestionEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    l: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    qid: String,
    #[serde(default)]
    y: Option<i64>,
    #[serde(default)]
    s: String,
    #[serde(default)]
    i: Option<SuggestionImage>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SuggestionImage {
    #[serde(default)]
    image_url: String,
}

/// Resize IMDb `_V1_.jpg` poster URLs to `_V1_SX500.jpg` for crisp mobile cards without multi-MB payloads.
pub fn resize_imdb_poster_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(prefix) = trimmed.strip_suffix("_V1_.jpg") {
        return format!("{prefix}_V1_SX500.jpg");
    }
    if let Some(idx) = trimmed.find("_V1_")
        && trimmed.ends_with(".jpg")
    {
        return format!("{}_V1_SX500.jpg", &trimmed[..idx]);
    }
    trimmed.to_string()
}

/// Build the IMDb public suggestion JSON URL for `query`.
pub fn build_suggestion_url(query: &str) -> Option<String> {
    let cleaned = query.trim().to_lowercase();
    let first_char = cleaned
        .chars()
        .find(|c| c.is_ascii_alphanumeric())?;
    let slug: String = cleaned
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c
            } else {
                '_'
            }
        })
        .collect();
    let slug = slug.trim_matches('_');
    if slug.is_empty() {
        return None;
    }
    Some(format!(
        "https://v3.sg.media-imdb.com/suggestion/{first_char}/{slug}.json"
    ))
}

/// Query the keyless IMDb Public Suggestion JSON endpoint with an explicit request timeout,
/// filtering to `tt*` titles and hydrating cached SQLite IMDb ratings when present.
pub async fn search_suggestions_with_timeout(
    client: &Client,
    db: Option<&Database>,
    query: &str,
    timeout: std::time::Duration,
) -> Result<Vec<MediaItem>, ImdbError> {
    let Some(url) = build_suggestion_url(query) else {
        return Ok(Vec::new());
    };

    log::info!("[IMDb] GET {url}");
    let resp = match client.get(&url).timeout(timeout).send().await {
        Ok(r) => r,
        Err(err) => {
            if err.is_timeout() {
                log::warn!("[IMDb] Timeout for {url}: {err}");
            } else {
                log::warn!("[IMDb] Request error for {url}: {err}");
            }
            return Err(ImdbError::Http(err));
        }
    };

    let status = resp.status();
    if !status.is_success() {
        log::warn!("[IMDb] HTTP {status} for {url}");
        return Err(ImdbError::HttpStatus(status.as_u16(), url));
    }

    let parsed: SuggestionResponse = match resp.json().await {
        Ok(p) => p,
        Err(err) => {
            log::warn!("[IMDb] JSON parse error for {url}: {err}");
            return Err(ImdbError::Json(url, err.to_string()));
        }
    };
    let mut results = Vec::new();

    for entry in parsed.d {
        if !entry.id.starts_with("tt") || entry.l.trim().is_empty() {
            continue;
        }
        let q_lower = format!("{} {}", entry.q, entry.qid).to_lowercase();
        if q_lower.contains("videogame") || q_lower.contains("musicvideo") || q_lower.contains("podcast") {
            continue;
        }
        let media_type = if q_lower.contains("tv") || q_lower.contains("series") || q_lower.contains("mini") {
            "tv"
        } else {
            "movie"
        };
        let poster_path = entry
            .i
            .map(|img| resize_imdb_poster_url(&img.image_url))
            .unwrap_or_default();

        let imdb_rating = db
            .and_then(|d| d.get_imdb_rating(&entry.id).ok().flatten())
            .map(|(avg, _)| avg)
            .unwrap_or(0.0);

        let mut item = MediaItem {
            tmdb_id: 0,
            media_type: media_type.to_string(),
            is_anime: false,
            title: entry.l,
            release_year: entry.y.map(|y| y.to_string()).unwrap_or_default(),
            poster_path,
            imdb_id: entry.id,
            imdb_rating,
            overview: if entry.s.is_empty() {
                String::new()
            } else {
                format!("Starring: {}", entry.s)
            },
            ..Default::default()
        };
        item.ensure_stable_id();
        results.push(item);
    }

    Ok(results)
}

/// Query the keyless IMDb Public Suggestion JSON endpoint using the client's default timeout.
pub async fn search_suggestions(
    client: &Client,
    db: Option<&Database>,
    query: &str,
) -> Result<Vec<MediaItem>, ImdbError> {
    search_suggestions_with_timeout(client, db, query, std::time::Duration::from_secs(15)).await
}

/// Determine whether `title.ratings.tsv.gz` should be refreshed (empty table or older than 7 days).
pub fn needs_ratings_refresh(db: &Database) -> bool {
    let count = db.imdb_ratings_count().unwrap_or(0);
    if count == 0 {
        return true;
    }
    match db.get_imdb_last_refresh_epoch().ok().flatten() {
        Some(ts) => chrono::Utc::now().timestamp() - ts >= SEVEN_DAYS_SECS,
        None => true,
    }
}

/// Parse a `title.ratings.tsv` stream into `imdb_ratings` in batches of 10,000 rows.
pub fn import_ratings_tsv_reader<R: BufRead>(reader: R, db: &Database) -> Result<usize, ImdbError> {
    let mut batch: Vec<(String, f64, i64)> = Vec::with_capacity(10_000);
    let mut total = 0usize;

    for (idx, line_res) in reader.lines().enumerate() {
        let line = line_res?;
        if idx == 0 && line.starts_with("tconst\t") {
            continue;
        }
        let mut cols = line.split('\t');
        let Some(tconst) = cols.next() else { continue };
        let Some(avg_str) = cols.next() else { continue };
        let Some(votes_str) = cols.next() else { continue };

        if !tconst.starts_with("tt") {
            continue;
        }
        let Ok(avg) = avg_str.parse::<f64>() else { continue };
        let Ok(votes) = votes_str.parse::<i64>() else { continue };

        batch.push((tconst.to_string(), avg, votes));
        if batch.len() >= 10_000 {
            total += db.upsert_imdb_ratings_batch(&batch)?;
            batch.clear();
        }
    }

    if !batch.is_empty() {
        total += db.upsert_imdb_ratings_batch(&batch)?;
    }
    db.mark_imdb_refreshed_now(total)?;
    Ok(total)
}

/// Download and GZIP-stream `https://datasets.imdbws.com/title.ratings.tsv.gz` into SQLite.
pub async fn refresh_imdb_ratings_dataset(
    client: &Client,
    db: Database,
) -> Result<usize, ImdbError> {
    log::info!("[IMDb Dataset] GET {RATINGS_DATASET_URL}");
    let resp = match client
        .get(RATINGS_DATASET_URL)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            if err.is_timeout() {
                log::warn!("[IMDb Dataset] Timeout downloading {RATINGS_DATASET_URL}: {err}");
            } else {
                log::warn!("[IMDb Dataset] Request error for {RATINGS_DATASET_URL}: {err}");
            }
            return Err(ImdbError::Http(err));
        }
    };
    let status = resp.status();
    if !status.is_success() {
        log::warn!("[IMDb Dataset] HTTP {status} for {RATINGS_DATASET_URL}");
        return Err(ImdbError::HttpStatus(
            status.as_u16(),
            RATINGS_DATASET_URL.to_string(),
        ));
    }
    let bytes = resp.bytes().await.map_err(|err| {
        log::warn!("[IMDb Dataset] Body download error: {err}");
        ImdbError::Http(err)
    })?;
    log::info!(
        "[IMDb Dataset] Downloaded {} bytes, importing into SQLite",
        bytes.len()
    );

    let imported = tokio::task::spawn_blocking(move || -> Result<usize, ImdbError> {
        let gz = GzDecoder::new(Cursor::new(bytes));
        let reader = BufReader::new(gz);
        import_ratings_tsv_reader(reader, &db)
    })
    .await
    .map_err(|e| ImdbError::Io(std::io::Error::other(e.to_string())))??;

    log::info!("[IMDb Dataset] Imported {imported} ratings rows");
    Ok(imported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    #[test]
    fn resizes_imdb_poster_url_to_sx500() {
        assert_eq!(
            resize_imdb_poster_url("https://m.media-amazon.com/images/M/MV5BMTk_V1_.jpg"),
            "https://m.media-amazon.com/images/M/MV5BMTk_V1_SX500.jpg"
        );
        assert_eq!(
            resize_imdb_poster_url("https://m.media-amazon.com/images/M/MV5B_V1_UY1200_CR90,0,630,1200_AL_.jpg"),
            "https://m.media-amazon.com/images/M/MV5B_V1_SX500.jpg"
        );
    }

    #[test]
    fn builds_imdb_suggestion_url_cleanly() {
        assert_eq!(
            build_suggestion_url("The Dark Knight").as_deref(),
            Some("https://v3.sg.media-imdb.com/suggestion/t/the_dark_knight.json")
        );
        assert_eq!(build_suggestion_url("   "), None);
    }

    #[test]
    fn gzip_tsv_ratings_importer_parses_into_sqlite() {
        let tsv = "tconst\taverageRating\tnumVotes\ntt0468569\t9.0\t2900000\ntt0903747\t9.5\t2200000\nbadrow\t1.0\t2\n";
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(tsv.as_bytes()).unwrap();
        let gz_bytes = encoder.finish().unwrap();

        let db = Database::open_in_memory().unwrap();
        assert!(needs_ratings_refresh(&db));

        let gz = GzDecoder::new(Cursor::new(gz_bytes));
        let count = import_ratings_tsv_reader(BufReader::new(gz), &db).unwrap();
        assert_eq!(count, 2);
        assert!(!needs_ratings_refresh(&db));

        let (rating, votes) = db.get_imdb_rating("tt0903747").unwrap().unwrap();
        assert!((rating - 9.5).abs() < f64::EPSILON);
        assert_eq!(votes, 2_200_000);
    }
}
