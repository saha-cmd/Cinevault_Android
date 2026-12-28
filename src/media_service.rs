use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::config::AppSettings;
use crate::db::{Database, LibraryStatusIndex};
use crate::google_drive::url_encode_component;
use crate::imdb;
use crate::models::{
    AppEvent, CastMember, LibraryEntry, MediaCategory, MediaGenre, MediaItem, SimilarGenreSet,
    WatchProvider, WatchProvidersResult, detect_is_anime,
};
use crate::tmdb;

const DISCOVER_CACHE_TTL_SECS: i64 = 30 * 60;
const SIM_POOL_CACHE_TTL_SECS: i64 = 6 * 60 * 60;
const USER_AGENT: &str = concat!(
    "CineVault-Android/",
    env!("CARGO_PKG_VERSION"),
    " (Android; https://cinevault.app)"
);

/// Build a shared `reqwest::Client` configured with `rustls` (`ring` + `webpki-roots`),
/// explicit mobile timeouts, and a valid `User-Agent` header.
pub fn build_http_client() -> Client {
    crate::init_crypto_provider();
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| {
            #[allow(deprecated)]
            std::sync::Arc::new(rustls::crypto::ring::default_provider())
        });

    let root_store = rustls::RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    );

    let mut tls_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("valid rustls protocol versions")
        .with_root_certificates(root_store)
        .with_no_client_auth();
    tls_config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    Client::builder()
        .tls_backend_preconfigured(tls_config)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .user_agent(USER_AGENT)
        .build()
        .expect("failed to build reqwest HTTP client")
}

/// Execute an HTTP GET with exponential backoff retry on HTTP 429 or 5xx responses.
async fn get_json_with_retry<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    max_retries: usize,
) -> Result<T, String> {
    let mut delay_ms = 300u64;
    let mut last_err = String::new();

    for attempt in 0..=max_retries {
        log::info!(
            "[HTTP] GET {url} (attempt {}/{})",
            attempt + 1,
            max_retries + 1
        );
        match client.get(url).send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return resp.json::<T>().await.map_err(|e| {
                        let msg = format!("JSON parse error for {url}: {e}");
                        log::warn!("[HTTP] {msg}");
                        msg
                    });
                }
                last_err = format!("HTTP {status} for {url}");
                log::warn!("[HTTP] {last_err}");
                if !(status.as_u16() == 429 || status.is_server_error()) || attempt == max_retries
                {
                    return Err(last_err);
                }
            }
            Err(e) => {
                if e.is_timeout() {
                    last_err = format!("Timeout requesting {url}: {e}");
                } else {
                    last_err = format!("Request error for {url}: {e}");
                }
                log::warn!("[HTTP] {last_err}");
                if attempt == max_retries {
                    return Err(last_err);
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        delay_ms *= 3;
    }

    Err(last_err)
}

/// Strip simple HTML tags (`<p>`, `<b>`, `<i>`, `<br>`) returned by TVMaze summaries.
pub fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

/// Curated keyless seed titles for Movies & Web Series trending discovery when TMDB key is absent.
const KEYLESS_MOVIE_SEEDS: &[(&str, &str)] = &[
    ("tt15239678", "Dune: Part Two"),
    ("tt15398776", "Oppenheimer"),
    ("tt0468569", "The Dark Knight"),
    ("tt0816692", "Interstellar"),
    ("tt1375666", "Inception"),
    ("tt6751668", "Parasite"),
    ("tt9362722", "Spider-Man: Across the Spider-Verse"),
    ("tt0111161", "The Shawshank Redemption"),
    ("tt0133093", "The Matrix"),
    ("tt0167260", "The Lord of the Rings: The Return of the King"),
    ("tt0110912", "Pulp Fiction"),
    ("tt0120737", "The Lord of the Rings: The Fellowship of the Ring"),
    ("tt1745960", "Top Gun: Maverick"),
    ("tt1877830", "The Batman"),
    ("tt1160419", "Dune"),
    ("tt4154796", "Avengers: Endgame"),
    ("tt2582802", "Whiplash"),
    ("tt7286456", "Joker"),
    ("tt2267998", "Gone Girl"),
    ("tt1392190", "Mad Max: Fury Road"),
    ("tt0407887", "The Departed"),
    ("tt0482571", "The Prestige"),
    ("tt0114369", "Se7en"),
    ("tt0109830", "Forrest Gump"),
];

pub fn discover_cache_key(
    settings: &AppSettings,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
) -> String {
    let tmdb_active = !settings.tmdb_api_key.trim().is_empty();
    format!(
        "discover:{:?}:{:?}:p{}:tmdb{}",
        category,
        genre,
        page,
        if tmdb_active { 1 } else { 0 }
    )
}

/// Load any cached Discover items from SQLite (ignoring TTL) for immediate display while refreshing.
pub fn load_cached_discover(
    db: &Database,
    settings: &AppSettings,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
) -> Option<Vec<MediaItem>> {
    let cache_key = discover_cache_key(settings, category, genre, page);
    let cached_json = db.get_discover_cache(&cache_key, i64::MAX / 2).ok()??;
    let mut items = serde_json::from_str::<Vec<MediaItem>>(&cached_json).ok()?;
    if items.is_empty() {
        return None;
    }
    for item in &mut items {
        item.ensure_stable_id();
        if item.imdb_rating <= 0.0
            && !item.imdb_id.is_empty()
            && let Ok(Some((avg, _))) = db.get_imdb_rating(&item.imdb_id)
        {
            item.imdb_rating = avg;
        }
    }
    Some(items)
}

/// Fetch Discover feed for `(category, genre, page)` using SQLite `discover_cache` + keyless-first sources.
pub async fn fetch_discover_feed(
    client: &Client,
    db: &Database,
    settings: &AppSettings,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
    force_refresh: bool,
) -> Result<Vec<MediaItem>, String> {
    let tmdb_active = !settings.tmdb_api_key.trim().is_empty();
    let cache_key = discover_cache_key(settings, category, genre, page);

    if !force_refresh
        && let Ok(Some(cached_json)) = db.get_discover_cache(&cache_key, DISCOVER_CACHE_TTL_SECS)
        && let Ok(items) = serde_json::from_str::<Vec<MediaItem>>(&cached_json)
        && !items.is_empty()
    {
        log::info!("[Discover] Serving {} cached items for {cache_key}", items.len());
        return Ok(items);
    }

    let mut items = if tmdb_active {
        match tmdb::discover_tmdb(
            client,
            settings.tmdb_api_key.trim(),
            category,
            genre,
            page,
        )
        .await
        {
            Ok(list) => list,
            Err(err) => {
                log::warn!("[TMDB] Discover request failed, falling back to keyless sources: {err}");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };

    if items.is_empty() {
        items = fetch_keyless_discover(client, db, category, genre, page).await?;
    }

    // Hydrate cached IMDb ratings and stable IDs
    for item in &mut items {
        item.ensure_stable_id();
        if item.imdb_rating <= 0.0
            && !item.imdb_id.is_empty()
            && let Ok(Some((avg, _))) = db.get_imdb_rating(&item.imdb_id)
        {
            item.imdb_rating = avg;
        }
    }

    if genre != MediaGenre::All {
        let filtered: Vec<MediaItem> = items
            .iter()
            .filter(|i| genre.matches_genres(&i.genres) || i.genres.is_empty())
            .cloned()
            .collect();
        if !filtered.is_empty() {
            items = filtered;
        }
    }

    if !items.is_empty()
        && let Ok(json) = serde_json::to_string(&items)
    {
        let _ = db.set_discover_cache(&cache_key, &json);
    }

    Ok(items)
}

async fn fetch_keyless_discover(
    client: &Client,
    db: &Database,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
) -> Result<Vec<MediaItem>, String> {
    let mut combined = Vec::new();
    let mut seen_keys = HashSet::new();
    let mut errors = Vec::new();

    match category {
        MediaCategory::Anime => {
            match fetch_jikan_top_anime(client, page, genre).await {
                Ok(jikan) if !jikan.is_empty() => {
                    push_unique(&mut combined, &mut seen_keys, jikan);
                }
                Ok(_) => {
                    log::warn!("[Discover] Jikan returned 0 items, trying AniList fallback");
                    match fetch_anilist_trending(client, page).await {
                        Ok(ani) => push_unique(&mut combined, &mut seen_keys, ani),
                        Err(err) => errors.push(format!("AniList: {err}")),
                    }
                }
                Err(j_err) => {
                    log::warn!("[Discover] Jikan failed ({j_err}), trying AniList fallback");
                    errors.push(format!("Jikan: {j_err}"));
                    match fetch_anilist_trending(client, page).await {
                        Ok(ani) => push_unique(&mut combined, &mut seen_keys, ani),
                        Err(a_err) => errors.push(format!("AniList: {a_err}")),
                    }
                }
            }
        }
        MediaCategory::WebSeries => match fetch_tvmaze_shows_page(client, db, page).await {
            Ok(shows) => push_unique(&mut combined, &mut seen_keys, shows),
            Err(err) => errors.push(format!("TVMaze: {err}")),
        },
        MediaCategory::Movie => match fetch_keyless_movies_page(client, db, page).await {
            Ok(movies) => push_unique(&mut combined, &mut seen_keys, movies),
            Err(err) => errors.push(format!("IMDb: {err}")),
        },
        MediaCategory::All => {
            let (movies_res, shows_res, jikan_res) = tokio::join!(
                fetch_keyless_movies_page(client, db, page),
                fetch_tvmaze_shows_page(client, db, page),
                fetch_jikan_top_anime(client, page, genre),
            );

            let movies = match movies_res {
                Ok(v) => v,
                Err(err) => {
                    log::warn!("[Discover] IMDb movies source failed: {err}");
                    errors.push(format!("IMDb: {err}"));
                    Vec::new()
                }
            };
            let shows = match shows_res {
                Ok(v) => v,
                Err(err) => {
                    log::warn!("[Discover] TVMaze source failed: {err}");
                    errors.push(format!("TVMaze: {err}"));
                    Vec::new()
                }
            };
            let anime = match jikan_res {
                Ok(v) if !v.is_empty() => v,
                Ok(_) => {
                    log::warn!("[Discover] Jikan returned 0 items, trying AniList fallback");
                    match fetch_anilist_trending(client, page).await {
                        Ok(ani) => ani,
                        Err(a_err) => {
                            errors.push(format!("AniList: {a_err}"));
                            Vec::new()
                        }
                    }
                }
                Err(j_err) => {
                    log::warn!("[Discover] Jikan failed ({j_err}), trying AniList fallback");
                    errors.push(format!("Jikan: {j_err}"));
                    match fetch_anilist_trending(client, page).await {
                        Ok(ani) => ani,
                        Err(a_err) => {
                            errors.push(format!("AniList: {a_err}"));
                            Vec::new()
                        }
                    }
                }
            };

            // Interleave categories so All tab feels balanced and diverse
            let max_len = movies.len().max(shows.len()).max(anime.len());
            for idx in 0..max_len {
                if let Some(m) = movies.get(idx).cloned() {
                    push_unique(&mut combined, &mut seen_keys, vec![m]);
                }
                if let Some(s) = shows.get(idx).cloned() {
                    push_unique(&mut combined, &mut seen_keys, vec![s]);
                }
                if let Some(a) = anime.get(idx).cloned() {
                    push_unique(&mut combined, &mut seen_keys, vec![a]);
                }
            }
        }
    }

    if combined.is_empty() && !errors.is_empty() {
        return Err(errors.join(" | "));
    }

    Ok(combined)
}

fn push_unique(dest: &mut Vec<MediaItem>, seen: &mut HashSet<String>, incoming: Vec<MediaItem>) {
    for mut item in incoming {
        item.ensure_stable_id();
        let key = if !item.imdb_id.is_empty() {
            format!("imdb:{}", item.imdb_id)
        } else {
            format!("{}:{}", item.media_type, item.title.to_lowercase())
        };
        if seen.insert(key) {
            dest.push(item);
        }
    }
}

async fn fetch_keyless_movies_page(
    client: &Client,
    db: &Database,
    page: u32,
) -> Result<Vec<MediaItem>, String> {
    let page_idx = page.saturating_sub(1) as usize;
    let chunk_size = 8usize;
    let start = page_idx * chunk_size;
    if start >= KEYLESS_MOVIE_SEEDS.len() {
        // Beyond curated seed list, query IMDb suggestions by popular year/keyword
        let query = match page % 4 {
            0 => "marvel",
            1 => "batman",
            2 => "star wars",
            _ => "mission",
        };
        let items = imdb::search_suggestions(client, Some(db), query)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(items
            .into_iter()
            .filter(|i| i.media_type == "movie")
            .collect());
    }

    let slice = &KEYLESS_MOVIE_SEEDS[start..(start + chunk_size).min(KEYLESS_MOVIE_SEEDS.len())];
    let mut join_set = tokio::task::JoinSet::new();
    for (idx, &(imdb_id, title)) in slice.iter().enumerate() {
        let client = client.clone();
        let db = db.clone();
        join_set.spawn(async move {
            match imdb::search_suggestions(&client, Some(&db), title).await {
                Ok(mut results) => {
                    let found = results
                        .iter()
                        .find(|r| r.imdb_id == imdb_id)
                        .cloned()
                        .or_else(|| results.drain(..).find(|r| r.media_type == "movie"));
                    (idx, Ok(found))
                }
                Err(err) => (idx, Err(format!("{title}: {err}"))),
            }
        });
    }

    let mut ordered: Vec<(usize, MediaItem)> = Vec::new();
    let mut first_err: Option<String> = None;
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok((idx, Ok(Some(item)))) => ordered.push((idx, item)),
            Ok((_, Ok(None))) => {}
            Ok((_, Err(err))) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
            Err(join_err) => {
                log::warn!("[IMDb] Seed lookup task panicked: {join_err}");
                if first_err.is_none() {
                    first_err = Some(join_err.to_string());
                }
            }
        }
    }

    ordered.sort_by_key(|(idx, _)| *idx);
    let out: Vec<MediaItem> = ordered.into_iter().map(|(_, item)| item).collect();
    if out.is_empty()
        && let Some(err) = first_err
    {
        return Err(err);
    }
    Ok(out)
}

fn keyless_genre_movie_seeds(genre: MediaGenre) -> &'static [(&'static str, &'static str)] {
    match genre {
        MediaGenre::SciFi => &[
            ("tt0816692", "Interstellar"),
            ("tt1375666", "Inception"),
            ("tt15239678", "Dune: Part Two"),
            ("tt0133093", "The Matrix"),
            ("tt2543164", "Arrival"),
            ("tt1856101", "Blade Runner 2049"),
        ],
        MediaGenre::Action => &[
            ("tt0468569", "The Dark Knight"),
            ("tt1392190", "Mad Max: Fury Road"),
            ("tt1745960", "Top Gun: Maverick"),
            ("tt2911666", "John Wick"),
            ("tt4154796", "Avengers: Endgame"),
        ],
        MediaGenre::Adventure => &[
            ("tt0120737", "The Lord of the Rings: The Fellowship of the Ring"),
            ("tt1160419", "Dune"),
            ("tt9362722", "Spider-Man: Across the Spider-Verse"),
            ("tt0325980", "Pirates of the Caribbean"),
        ],
        MediaGenre::Animation => &[
            ("tt9362722", "Spider-Man: Across the Spider-Verse"),
            ("tt2096673", "Inside Out"),
            ("tt0910970", "WALL-E"),
            ("tt2380307", "Coco"),
        ],
        MediaGenre::Comedy => &[
            ("tt2278388", "The Grand Budapest Hotel"),
            ("tt8946378", "Knives Out"),
            ("tt0829482", "Superbad"),
            ("tt6751668", "Parasite"),
        ],
        MediaGenre::Crime => &[
            ("tt0110912", "Pulp Fiction"),
            ("tt0407887", "The Departed"),
            ("tt0114369", "Se7en"),
            ("tt1877830", "The Batman"),
        ],
        MediaGenre::Drama => &[
            ("tt15398776", "Oppenheimer"),
            ("tt0111161", "The Shawshank Redemption"),
            ("tt2582802", "Whiplash"),
            ("tt0109830", "Forrest Gump"),
        ],
        MediaGenre::Fantasy => &[
            ("tt0167260", "The Lord of the Rings: The Return of the King"),
            ("tt0457430", "Pan's Labyrinth"),
            ("tt0241527", "Harry Potter"),
        ],
        MediaGenre::Horror => &[
            ("tt5052448", "Get Out"),
            ("tt7784604", "Hereditary"),
            ("tt6644200", "A Quiet Place"),
            ("tt1457767", "The Conjuring"),
        ],
        MediaGenre::Mystery => &[
            ("tt2267998", "Gone Girl"),
            ("tt0482571", "The Prestige"),
            ("tt1130884", "Shutter Island"),
            ("tt8946378", "Knives Out"),
        ],
        MediaGenre::Romance => &[
            ("tt3783958", "La La Land"),
            ("tt0338013", "Eternal Sunshine of the Spotless Mind"),
            ("tt2194499", "About Time"),
        ],
        MediaGenre::Thriller => &[
            ("tt6751668", "Parasite"),
            ("tt7286456", "Joker"),
            ("tt0114369", "Se7en"),
            ("tt1392214", "Prisoners"),
        ],
        MediaGenre::All => &KEYLESS_MOVIE_SEEDS[..6],
    }
}

/// Deterministic SQLite `discover_cache` key for a cached genre recommendation pool.
pub fn sim_pool_cache_key(genre: MediaGenre, seed_is_anime: bool) -> String {
    format!(
        "sim_pool:{genre:?}:anime{}",
        if seed_is_anime { 1 } else { 0 }
    )
}

/// Reverse-lookup movie genres from `keyless_genre_movie_seeds` by IMDb ID or normalized title.
/// Handles IMDb suggestion movies (like `tt15239678` "Dune: Part Two") whose `genres` are empty.
pub fn infer_movie_genres_from_seeds(imdb_id: &str, title: &str) -> Vec<String> {
    let target_imdb = imdb_id.trim();
    let target_title = title.trim();
    let mut found = Vec::new();
    for genre in MediaGenre::ALL {
        if genre == MediaGenre::All {
            continue;
        }
        let matched = keyless_genre_movie_seeds(genre).iter().any(|(seed_id, seed_title)| {
            (!target_imdb.is_empty() && seed_id.eq_ignore_ascii_case(target_imdb))
                || (!target_title.is_empty() && seed_title.eq_ignore_ascii_case(target_title))
        });
        if matched {
            let label = genre.label().to_string();
            if !found.contains(&label) {
                found.push(label);
            }
        }
    }
    found
}

async fn fetch_keyless_genre_movies(
    client: &Client,
    db: &Database,
    genre: MediaGenre,
) -> Vec<MediaItem> {
    let seeds = keyless_genre_movie_seeds(genre);
    let mut join_set = tokio::task::JoinSet::new();
    for (idx, &(imdb_id, title)) in seeds.iter().enumerate() {
        let client = client.clone();
        let db = db.clone();
        let genre_label = genre.label().to_string();
        join_set.spawn(async move {
            let res = tokio::time::timeout(
                Duration::from_secs(5),
                imdb::search_suggestions(&client, Some(&db), title),
            )
            .await;
            let Ok(Ok(mut results)) = res else {
                return (idx, None);
            };
            let found = results
                .iter()
                .find(|r| r.imdb_id == imdb_id)
                .cloned()
                .or_else(|| results.drain(..).find(|r| r.media_type == "movie"));
            if let Some(mut item) = found {
                if item.genres.is_empty() && genre != MediaGenre::All {
                    item.genres.push(genre_label);
                }
                item.ensure_stable_id();
                return (idx, Some(item));
            }
            (idx, None)
        });
    }

    let mut ordered = Vec::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok((idx, Some(item))) = res {
            ordered.push((idx, item));
        }
    }
    ordered.sort_by_key(|(idx, _)| *idx);
    ordered.into_iter().map(|(_, item)| item).collect()
}

/// Pure grouping/filtering/dedup helper for same-genre recommendation sets.
/// Enforces strict anime vs. non-anime parity against `seed_is_anime`.
pub fn build_similar_genre_set(
    priority_items: Vec<MediaItem>,
    generic_items: Vec<MediaItem>,
    genre: MediaGenre,
    seed_is_anime: bool,
    exclude_imdb: &str,
    exclude_tmdb: i64,
    status_index: &LibraryStatusIndex,
    limit: usize,
) -> SimilarGenreSet {
    let cap = limit.max(1);
    let exclude_imdb_clean = exclude_imdb.trim();

    let is_excluded = |item: &MediaItem| -> bool {
        let matches_imdb = !exclude_imdb_clean.is_empty()
            && !item.imdb_id.trim().is_empty()
            && item.imdb_id.trim().eq_ignore_ascii_case(exclude_imdb_clean);
        let matches_tmdb = exclude_tmdb > 0 && item.tmdb_id == exclude_tmdb;
        let is_completed = status_index.is_completed(item.tmdb_id, &item.media_type, &item.imdb_id);
        matches_imdb || matches_tmdb || is_completed
    };

    let matches_anime_parity = |item: &MediaItem| -> bool {
        let item_is_anime = item.is_anime || item.category() == MediaCategory::Anime;
        item_is_anime == seed_is_anime
    };

    let dedup_key = |item: &MediaItem| -> String {
        if !item.imdb_id.trim().is_empty() {
            format!("imdb:{}", item.imdb_id.trim().to_lowercase())
        } else if item.tmdb_id > 0 {
            format!("tmdb:{}:{}", item.media_type.to_lowercase(), item.tmdb_id)
        } else {
            format!(
                "title:{}:{}",
                item.media_type.to_lowercase(),
                item.title.trim().to_lowercase()
            )
        }
    };

    let mut seen = HashSet::new();
    let mut ordered: Vec<MediaItem> = Vec::new();

    // 1. Priority items (e.g., TMDB /recommendations or /similar) ahead of generic pool
    for mut item in priority_items {
        item.ensure_stable_id();
        if !matches_anime_parity(&item) || is_excluded(&item) {
            continue;
        }
        if genre != MediaGenre::All && !item.genres.is_empty() && !genre.matches(&item.genres) {
            continue;
        }
        if seen.insert(dedup_key(&item)) {
            ordered.push(item);
        }
    }

    // 2. Generic pool filtered by anime parity + `MediaGenre::matches` and sorted by rating descending
    let mut generic_filtered: Vec<MediaItem> = generic_items
        .into_iter()
        .filter_map(|mut item| {
            item.ensure_stable_id();
            if !matches_anime_parity(&item) || is_excluded(&item) {
                return None;
            }
            if genre != MediaGenre::All && !item.genres.is_empty() && !genre.matches(&item.genres) {
                return None;
            }
            if genre != MediaGenre::All && item.genres.is_empty() {
                return None;
            }
            Some(item)
        })
        .collect();

    generic_filtered.sort_by(|a, b| {
        b.display_rating()
            .partial_cmp(&a.display_rating())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.title.cmp(&b.title))
    });

    for item in generic_filtered {
        if seen.insert(dedup_key(&item)) {
            ordered.push(item);
        }
    }

    let mut movies = Vec::new();
    let mut web_series = Vec::new();
    let mut anime = Vec::new();

    for item in &ordered {
        match item.category() {
            MediaCategory::Movie | MediaCategory::All => {
                if movies.len() < cap {
                    movies.push(item.clone());
                }
            }
            MediaCategory::WebSeries => {
                if web_series.len() < cap {
                    web_series.push(item.clone());
                }
            }
            MediaCategory::Anime => {
                if anime.len() < cap {
                    anime.push(item.clone());
                }
            }
        }
    }

    let all: Vec<MediaItem> = ordered.into_iter().take(cap).collect();

    SimilarGenreSet {
        all,
        movies,
        web_series,
        anime,
    }
}

/// Fetch same-genre recommendations grouped into `All`, `Movies`, `Web Series`, and `Anime`.
/// Checks SQLite `sim_pool:*` (6h TTL) first, wraps every source in a 6s timeout, reuses cached
/// TVMaze page 1, and enforces strict anime parity.
pub async fn fetch_similar_by_genre(
    client: &Client,
    db: &Database,
    settings: &AppSettings,
    status_index: &LibraryStatusIndex,
    genre: MediaGenre,
    seed_is_anime: bool,
    exclude_imdb: &str,
    exclude_tmdb: i64,
    seed_media_type: &str,
    limit: usize,
) -> Result<SimilarGenreSet, String> {
    let start_all = std::time::Instant::now();
    let pool_key = sim_pool_cache_key(genre, seed_is_anime);

    // 1. Check fresh 6h SQLite recommendation pool cache first (only skip when no TMDB key priority needed)
    let tmdb_key = settings.tmdb_api_key.trim();
    let has_tmdb_seed = !tmdb_key.is_empty() && exclude_tmdb > 0 && exclude_tmdb < 100_000_000;
    if !has_tmdb_seed
        && let Ok(Some(cached_json)) = db.get_discover_cache(&pool_key, SIM_POOL_CACHE_TTL_SECS)
        && let Ok(cached_items) = serde_json::from_str::<Vec<MediaItem>>(&cached_json)
        && !cached_items.is_empty()
    {
        let mut pool = cached_items;
        for item in &mut pool {
            if item.genres.is_empty() && item.media_type.eq_ignore_ascii_case("movie") {
                item.genres = infer_movie_genres_from_seeds(&item.imdb_id, &item.title);
            }
        }
        let set = build_similar_genre_set(
            Vec::new(),
            pool,
            genre,
            seed_is_anime,
            exclude_imdb,
            exclude_tmdb,
            status_index,
            limit,
        );
        log::info!(
            "[BecauseWatching] cache HIT {pool_key} in {}ms (all={} anime={})",
            start_all.elapsed().as_millis(),
            set.all.len(),
            set.anime.len()
        );
        return Ok(set);
    }

    let priority_fut = async {
        let t0 = std::time::Instant::now();
        if has_tmdb_seed {
            let res = tokio::time::timeout(
                Duration::from_secs(6),
                tmdb::fetch_tmdb_recommendations(client, tmdb_key, exclude_tmdb, seed_media_type),
            )
            .await;
            let items = match res {
                Ok(Ok(v)) => v,
                Ok(Err(err)) => {
                    log::warn!("[TMDB] Recommendations failed: {err}");
                    Vec::new()
                }
                Err(_) => {
                    log::warn!("[BecauseWatching] TMDB recs timed out after 6s");
                    Vec::new()
                }
            };
            (items, t0.elapsed().as_millis())
        } else {
            (Vec::new(), 0)
        }
    };

    // Gather any already-cached Discover pools from SQLite first
    let mut cached_pool = Vec::new();
    let cached_tv_page1 = load_cached_discover(db, settings, MediaCategory::WebSeries, MediaGenre::All, 1);
    let has_cached_tv = cached_tv_page1.is_some();
    for cat in MediaCategory::ALL {
        if let Some(items) = load_cached_discover(db, settings, cat, genre, 1) {
            cached_pool.extend(items);
        }
        if genre != MediaGenre::All
            && let Some(items) = load_cached_discover(db, settings, cat, MediaGenre::All, 1)
        {
            cached_pool.extend(items);
        }
    }

    // Fetch keyless genre pools concurrently with strict 6s per-source timeouts & anime parity
    let movies_fut = async {
        let t0 = std::time::Instant::now();
        if seed_is_anime {
            (Vec::new(), 0)
        } else {
            let items = tokio::time::timeout(
                Duration::from_secs(6),
                fetch_keyless_genre_movies(client, db, genre),
            )
            .await
            .unwrap_or_else(|_| {
                log::warn!("[BecauseWatching] IMDb movies timed out for {genre:?}");
                Vec::new()
            });
            (items, t0.elapsed().as_millis())
        }
    };
    let tvmaze_page_fut = async {
        let t0 = std::time::Instant::now();
        if seed_is_anime || has_cached_tv {
            (Vec::new(), 0)
        } else {
            let items = tokio::time::timeout(
                Duration::from_secs(6),
                fetch_tvmaze_shows_page(client, db, 1),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
            (items, t0.elapsed().as_millis())
        }
    };
    let tvmaze_search_fut = async {
        let t0 = std::time::Instant::now();
        if !seed_is_anime && genre != MediaGenre::All {
            let items = tokio::time::timeout(
                Duration::from_secs(6),
                search_tvmaze(client, db, genre.label()),
            )
            .await
            .unwrap_or_else(|_| {
                log::warn!("[BecauseWatching] TVMaze search timed out for {genre:?}");
                Vec::new()
            });
            (items, t0.elapsed().as_millis())
        } else {
            (Vec::new(), 0)
        }
    };
    let anime_fut = async {
        let t0 = std::time::Instant::now();
        if !seed_is_anime {
            (Vec::new(), 0)
        } else {
            let items = tokio::time::timeout(Duration::from_secs(6), async {
                match fetch_jikan_top_anime(client, 1, genre).await {
                    Ok(v) if !v.is_empty() => v,
                    _ => fetch_anilist_trending(client, 1).await.unwrap_or_default(),
                }
            })
            .await
            .unwrap_or_else(|_| {
                log::warn!("[BecauseWatching] Anime fetch timed out for {genre:?}");
                Vec::new()
            });
            (items, t0.elapsed().as_millis())
        }
    };

    let (
        (priority_items, tmdb_ms),
        (genre_movies, imdb_ms),
        (tv_page, tv_page_ms),
        (tv_search, tv_search_ms),
        (anime_items, anime_ms),
    ) = tokio::join!(
        priority_fut,
        movies_fut,
        tvmaze_page_fut,
        tvmaze_search_fut,
        anime_fut
    );

    let mut generic_pool = cached_pool;
    generic_pool.extend(genre_movies);
    generic_pool.extend(tv_page);
    generic_pool.extend(tv_search);
    generic_pool.extend(anime_items);

    for item in &mut generic_pool {
        item.ensure_stable_id();
        if item.genres.is_empty() && item.media_type.eq_ignore_ascii_case("movie") {
            item.genres = infer_movie_genres_from_seeds(&item.imdb_id, &item.title);
        }
        if item.imdb_rating <= 0.0
            && !item.imdb_id.is_empty()
            && let Ok(Some((avg, _))) = db.get_imdb_rating(&item.imdb_id)
        {
            item.imdb_rating = avg;
        }
    }

    // Cache the unfiltered (no seed exclusion) parity-enforced pool for 6h instant loads
    let cacheable = build_similar_genre_set(
        Vec::new(),
        generic_pool.clone(),
        genre,
        seed_is_anime,
        "",
        0,
        &LibraryStatusIndex::default(),
        24,
    );
    let to_cache = if seed_is_anime {
        &cacheable.anime
    } else {
        &cacheable.all
    };
    if !to_cache.is_empty()
        && let Ok(json) = serde_json::to_string(to_cache)
    {
        let _ = db.set_discover_cache(&pool_key, &json);
    }

    let set = build_similar_genre_set(
        priority_items,
        generic_pool,
        genre,
        seed_is_anime,
        exclude_imdb,
        exclude_tmdb,
        status_index,
        limit,
    );
    log::info!(
        "[BecauseWatching] fetched {pool_key} in {}ms (tmdb={}ms imdb={}ms tv_p1={}ms tv_q={}ms anime={}ms tv_cached={} -> all={} anime={})",
        start_all.elapsed().as_millis(),
        tmdb_ms,
        imdb_ms,
        tv_page_ms,
        tv_search_ms,
        anime_ms,
        has_cached_tv,
        set.all.len(),
        set.anime.len()
    );
    Ok(set)
}

/// Fast synchronous genre fallback when `entry.genres` is empty (e.g., IMDb suggestion items
/// added directly to Watching before opening Details):
/// 1. Cached Discover items in SQLite matching `entry.imdb_id` or normalized `(media_type, title)`.
/// 2. Reverse lookup across `keyless_genre_movie_seeds` by `entry.imdb_id`.
pub fn infer_genres_from_local_sources(
    entry: &LibraryEntry,
    db: &Database,
    _settings: &AppSettings,
) -> Vec<String> {
    let target_imdb = entry.imdb_id.trim();
    let target_type = entry.media_type.trim();
    let target_title = entry.title.trim();

    if let Ok(payloads) = db.list_discover_cache_payloads() {
        let mut title_match_genres: Option<Vec<String>> = None;
        for payload in payloads {
            let Ok(items) = serde_json::from_str::<Vec<MediaItem>>(&payload) else {
                continue;
            };
            for item in items {
                if item.genres.is_empty() {
                    continue;
                }
                if !target_imdb.is_empty()
                    && !item.imdb_id.trim().is_empty()
                    && item.imdb_id.trim().eq_ignore_ascii_case(target_imdb)
                {
                    return item.genres;
                }
                if title_match_genres.is_none()
                    && !target_title.is_empty()
                    && item.media_type.trim().eq_ignore_ascii_case(target_type)
                    && item.title.trim().eq_ignore_ascii_case(target_title)
                {
                    title_match_genres = Some(item.genres);
                }
            }
        }
        if let Some(genres) = title_match_genres {
            return genres;
        }
    }

    infer_movie_genres_from_seeds(&entry.imdb_id, &entry.title)
}

/// Build cross-shelf exclusion sets from ALL active Watching entries so no Watching show
/// ever appears as a recommendation in any shelf.
pub fn build_watching_exclusion_sets(
    entries: &[LibraryEntry],
) -> (HashSet<String>, HashSet<String>) {
    let mut exclude_keys = HashSet::new();
    let mut exclude_titles = HashSet::new();
    for entry in entries {
        let imdb = entry.imdb_id.trim().to_lowercase();
        if !imdb.is_empty() {
            exclude_keys.insert(format!("imdb:{imdb}"));
        }
        let mtype = entry.media_type.trim().to_lowercase();
        if entry.tmdb_id > 0 {
            exclude_keys.insert(format!("tmdb:{mtype}:{}", entry.tmdb_id));
        }
        let key = entry.item_key();
        if !key.is_empty() {
            exclude_keys.insert(key);
        }
        let title = entry.title.trim().to_lowercase();
        if !title.is_empty() {
            exclude_titles.insert(format!("{mtype}:{title}"));
        }
    }
    (exclude_keys, exclude_titles)
}

/// Pure multi-seed interleaving, deduplication, exclusion, and anime-parity merger.
/// Round-robins `priority_per_seed` first, then rating-sorted `pools_per_genre`.
pub fn merge_interleaved_recommendations(
    priority_per_seed: Vec<Vec<MediaItem>>,
    pools_per_genre: Vec<Vec<MediaItem>>,
    target_is_anime: bool,
    exclude_keys: &HashSet<String>,
    exclude_titles: &HashSet<String>,
    status_index: &LibraryStatusIndex,
    limit: usize,
) -> Vec<MediaItem> {
    let cap = limit.max(1);

    let dedup_key = |item: &MediaItem| -> String {
        if !item.imdb_id.trim().is_empty() {
            format!("imdb:{}", item.imdb_id.trim().to_lowercase())
        } else if item.tmdb_id > 0 {
            format!("tmdb:{}:{}", item.media_type.trim().to_lowercase(), item.tmdb_id)
        } else {
            format!(
                "title:{}:{}",
                item.media_type.trim().to_lowercase(),
                item.title.trim().to_lowercase()
            )
        }
    };

    let is_excluded = |item: &MediaItem| -> bool {
        let item_is_anime = item.is_anime || item.category() == MediaCategory::Anime;
        if item_is_anime != target_is_anime {
            return true;
        }
        if status_index.is_completed(item.tmdb_id, &item.media_type, &item.imdb_id) {
            return true;
        }
        let imdb = item.imdb_id.trim().to_lowercase();
        if !imdb.is_empty() && exclude_keys.contains(&format!("imdb:{imdb}")) {
            return true;
        }
        let mtype = item.media_type.trim().to_lowercase();
        if item.tmdb_id > 0 && exclude_keys.contains(&format!("tmdb:{mtype}:{}", item.tmdb_id)) {
            return true;
        }
        let item_key = crate::models::compute_item_key(item.tmdb_id, &item.media_type, &item.imdb_id);
        if exclude_keys.contains(&item_key) {
            return true;
        }
        let title = item.title.trim().to_lowercase();
        if !title.is_empty()
            && (exclude_titles.contains(&format!("{mtype}:{title}"))
                || exclude_titles.contains(&title))
        {
            return true;
        }
        false
    };

    // 1. Filter priority lists first, then round-robin interleave so excluded entries never skip a slot
    let filtered_priority: Vec<Vec<MediaItem>> = priority_per_seed
        .into_iter()
        .map(|list| {
            list.into_iter()
                .filter_map(|mut item| {
                    item.ensure_stable_id();
                    if is_excluded(&item) {
                        None
                    } else {
                        Some(item)
                    }
                })
                .collect()
        })
        .collect();

    let mut seen = HashSet::new();
    let mut out = Vec::new();

    let max_priority_len = filtered_priority.iter().map(Vec::len).max().unwrap_or(0);
    for round in 0..max_priority_len {
        if out.len() >= cap {
            break;
        }
        for list in &filtered_priority {
            if let Some(item) = list.get(round)
                && seen.insert(dedup_key(item))
            {
                out.push(item.clone());
                if out.len() >= cap {
                    return out;
                }
            }
        }
    }

    // 2. Filter out excluded & already-seen items, sort each genre pool by rating desc, and round-robin interleave
    let filtered_pools: Vec<Vec<MediaItem>> = pools_per_genre
        .into_iter()
        .map(|pool| {
            let mut valid: Vec<MediaItem> = pool
                .into_iter()
                .filter_map(|mut item| {
                    item.ensure_stable_id();
                    if is_excluded(&item) || seen.contains(&dedup_key(&item)) {
                        None
                    } else {
                        Some(item)
                    }
                })
                .collect();
            valid.sort_by(|a, b| {
                b.display_rating()
                    .partial_cmp(&a.display_rating())
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.title.cmp(&b.title))
            });
            valid
        })
        .collect();

    let max_pool_len = filtered_pools.iter().map(Vec::len).max().unwrap_or(0);
    for round in 0..max_pool_len {
        if out.len() >= cap {
            break;
        }
        for pool in &filtered_pools {
            if let Some(item) = pool.get(round)
                && seen.insert(dedup_key(item))
            {
                out.push(item.clone());
                if out.len() >= cap {
                    return out;
                }
            }
        }
    }

    out
}

/// Synchronously build initial recommendations from cached Discover feeds + in-memory items
/// so category shelves display immediately before network fetches finish.
pub fn build_cached_group_recommendations(
    db: &Database,
    settings: &AppSettings,
    status_index: &LibraryStatusIndex,
    category: MediaCategory,
    group_entries: &[LibraryEntry],
    all_watching_entries: &[LibraryEntry],
    discover_items: &[MediaItem],
    limit: usize,
) -> (Vec<MediaGenre>, Vec<MediaItem>) {
    let target_is_anime = category == MediaCategory::Anime;
    let mut primary_genres = Vec::new();
    for entry in group_entries {
        let g = MediaGenre::from_genres(&entry.genres).or_else(|| {
            let inferred = infer_genres_from_local_sources(entry, db, settings);
            MediaGenre::from_genres(&inferred)
        });
        if let Some(genre) = g
            && genre != MediaGenre::All
            && !primary_genres.contains(&genre)
        {
            primary_genres.push(genre);
        }
    }

    let fetch_genres: Vec<MediaGenre> = if primary_genres.is_empty() {
        vec![MediaGenre::All]
    } else {
        primary_genres.clone()
    };

    let mut base_cache: Vec<MediaItem> = discover_items.to_vec();
    for cat in MediaCategory::ALL {
        if let Some(items) = load_cached_discover(db, settings, cat, MediaGenre::All, 1) {
            base_cache.extend(items);
        }
    }
    // Backfill empty movie genres from seed lookup so IMDb suggestion movies show instantly
    for item in &mut base_cache {
        if item.genres.is_empty() && item.media_type.eq_ignore_ascii_case("movie") {
            item.genres = infer_movie_genres_from_seeds(&item.imdb_id, &item.title);
        }
    }

    let mut pools_per_genre = Vec::with_capacity(fetch_genres.len());
    for g in &fetch_genres {
        let mut pool: Vec<MediaItem> = Vec::new();
        // 1. Check 6h sim_pool cache FIRST for instant render on subsequent loads
        let sim_key = sim_pool_cache_key(*g, target_is_anime);
        if let Ok(Some(json)) = db.get_discover_cache(&sim_key, i64::MAX / 2)
            && let Ok(sim_items) = serde_json::from_str::<Vec<MediaItem>>(&json)
        {
            pool.extend(sim_items);
        }
        // 2. Also include cached Discover feeds with movie genre backfill
        for cat in MediaCategory::ALL {
            if let Some(mut items) = load_cached_discover(db, settings, cat, *g, 1) {
                for item in &mut items {
                    if item.genres.is_empty() && item.media_type.eq_ignore_ascii_case("movie") {
                        item.genres = infer_movie_genres_from_seeds(&item.imdb_id, &item.title);
                    }
                }
                pool.extend(items);
            }
        }
        for item in &base_cache {
            if *g == MediaGenre::All || g.matches(&item.genres) {
                pool.push(item.clone());
            }
        }
        pools_per_genre.push(pool);
    }

    let (exclude_keys, exclude_titles) = build_watching_exclusion_sets(all_watching_entries);
    let items = merge_interleaved_recommendations(
        Vec::new(),
        pools_per_genre,
        target_is_anime,
        &exclude_keys,
        &exclude_titles,
        status_index,
        limit,
    );
    (primary_genres, items)
}

/// Fetch blended, interleaved, strictly parity-enforced recommendations for a category group
/// of active Watching entries (Movie, WebSeries, or Anime).
pub async fn fetch_similar_for_group(
    client: &Client,
    db: &Database,
    settings: &AppSettings,
    status_index: &LibraryStatusIndex,
    category: MediaCategory,
    group_entries: Vec<LibraryEntry>,
    all_watching_entries: Vec<LibraryEntry>,
    limit: usize,
) -> Result<(Vec<MediaGenre>, Vec<MediaItem>), String> {
    let start_group = std::time::Instant::now();
    let target_is_anime = category == MediaCategory::Anime;
    let tmdb_key = settings.tmdb_api_key.trim().to_string();

    let mut primary_genres: Vec<MediaGenre> = Vec::new();
    let mut fetch_genres: Vec<MediaGenre> = Vec::new();
    let mut priority_per_seed: Vec<Vec<MediaItem>> = Vec::new();

    for entry in &group_entries {
        let mut resolved_genre = MediaGenre::from_genres(&entry.genres);

        // Local-only fast genre fallback (SQLite discover_cache + seed reverse lookup).
        // Do NOT block shelf loading on slow multi-API fetch_full_details (Wikidata/Wikipedia).
        if resolved_genre.is_none() {
            let inferred = infer_genres_from_local_sources(entry, db, settings);
            if !inferred.is_empty() {
                let _ = db.update_entry_genres_if_empty(
                    entry.tmdb_id,
                    &entry.media_type,
                    &entry.imdb_id,
                    &inferred,
                );
                resolved_genre = MediaGenre::from_genres(&inferred);
            }
        }

        match resolved_genre {
            Some(g) if g != MediaGenre::All => {
                if !primary_genres.contains(&g) {
                    primary_genres.push(g);
                }
                if !fetch_genres.contains(&g) {
                    fetch_genres.push(g);
                }
            }
            _ => {
                if !fetch_genres.contains(&MediaGenre::All) {
                    fetch_genres.push(MediaGenre::All);
                }
            }
        }

        // Collect TMDB priority recommendations per seed with a tight 6s timeout when configured
        if !tmdb_key.is_empty() && entry.tmdb_id > 0 && entry.tmdb_id < 100_000_000 {
            match tokio::time::timeout(
                Duration::from_secs(6),
                tmdb::fetch_tmdb_recommendations(
                    client,
                    &tmdb_key,
                    entry.tmdb_id,
                    &entry.media_type,
                ),
            )
            .await
            {
                Ok(Ok(recs)) if !recs.is_empty() => priority_per_seed.push(recs),
                Ok(Ok(_)) => {}
                Ok(Err(err)) => log::warn!("[TMDB] Group recs failed for {}: {err}", entry.title),
                Err(_) => log::warn!("[BecauseWatching] TMDB recs timed out for {}", entry.title),
            }
        }
    }

    if fetch_genres.is_empty() {
        fetch_genres.push(MediaGenre::All);
    }

    // Fetch each unique genre pool once across the group
    let mut pools_per_genre: Vec<Vec<MediaItem>> = Vec::new();
    for g in &fetch_genres {
        if let Ok(set) = fetch_similar_by_genre(
            client,
            db,
            settings,
            status_index,
            *g,
            target_is_anime,
            "",
            0,
            "",
            limit,
        )
        .await
        {
            let pool = if target_is_anime { set.anime } else { set.all };
            pools_per_genre.push(pool);
        }
    }

    let (exclude_keys, exclude_titles) = build_watching_exclusion_sets(&all_watching_entries);
    let items = merge_interleaved_recommendations(
        priority_per_seed,
        pools_per_genre,
        target_is_anime,
        &exclude_keys,
        &exclude_titles,
        status_index,
        limit,
    );

    log::info!(
        "[BecauseWatching] group {category:?} resolved={fetch_genres:?} finished in {}ms with {} items",
        start_group.elapsed().as_millis(),
        items.len()
    );
    Ok((primary_genres, items))
}

/// Execute a single fast HTTP GET with an explicit per-request timeout and zero retries.
/// Used exclusively by interactive live Search so stalled sources fail fast.
async fn get_json_fast<T: DeserializeOwned>(
    client: &Client,
    url: &str,
    timeout: Duration,
) -> Result<T, String> {
    let resp = client
        .get(url)
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| {
            let msg = if e.is_timeout() {
                format!("Search timeout for {url}: {e}")
            } else {
                format!("Search request error for {url}: {e}")
            };
            log::warn!("[Search HTTP] {msg}");
            msg
        })?;
    let status = resp.status();
    if !status.is_success() {
        let msg = format!("Search HTTP {status} for {url}");
        log::warn!("[Search HTTP] {msg}");
        return Err(msg);
    }
    resp.json::<T>().await.map_err(|e| {
        let msg = format!("Search JSON parse error for {url}: {e}");
        log::warn!("[Search HTTP] {msg}");
        msg
    })
}

/// Split a string into lowercase ASCII alphanumeric search tokens.
pub fn normalize_search_tokens(raw: &str) -> Vec<String> {
    raw.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| !tok.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// Richness score used to choose the better record when deduplicating search results.
fn search_item_richness(item: &MediaItem) -> (u8, u8, i64, i64, u8) {
    (
        u8::from(!item.poster_path.trim().is_empty()),
        u8::from(!item.release_year.trim().is_empty()),
        (item.display_rating() * 100.0).round() as i64,
        (item.popularity * 100.0).round() as i64,
        u8::from(!item.overview.trim().is_empty()),
    )
}

/// Compute relevance `(tier, score)` for a single candidate title against normalized query tokens.
fn score_search_title(q_norm: &str, q_tokens: &[String], candidate: &str) -> (u8, i32) {
    let t_tokens = normalize_search_tokens(candidate);
    if t_tokens.is_empty() || q_tokens.is_empty() {
        return (0, -100);
    }
    let t_norm = t_tokens.join(" ");
    if t_norm == q_norm {
        return (4, 1000);
    }
    if t_norm.starts_with(q_norm) {
        return (3, 800);
    }

    // Check whether every query token matches the START of a title word
    let all_word_prefix = q_tokens
        .iter()
        .all(|qt| t_tokens.iter().any(|tw| tw.starts_with(qt.as_str())));
    if all_word_prefix {
        let mut cursor = 0usize;
        let mut ordered = true;
        for qt in q_tokens {
            if let Some(pos) = t_tokens[cursor..]
                .iter()
                .position(|tw| tw.starts_with(qt.as_str()))
            {
                cursor += pos + 1;
            } else {
                ordered = false;
                break;
            }
        }
        return (2, 600 + if ordered { 40 } else { 0 });
    }

    // Lower tier: every query token appears as a substring somewhere in normalized title
    let all_substring = q_tokens.iter().all(|qt| t_norm.contains(qt.as_str()));
    if all_substring {
        return (1, 350);
    }

    // Loose fuzzy hit (e.g. "The Odd Couple" missing "ody" or unrelated TVMaze hit)
    (0, -100)
}

/// Merge missing identity and metadata fields from `donor` into `winner` during deduplication.
/// Preserves non-empty `imdb_id`, real `tmdb_id`, `is_anime`, and richer metadata fields so saved
/// library entries remain linked to their SQLite record even when a remote hit wins on richness.
fn merge_search_item_identity(winner: &mut MediaItem, donor: &MediaItem) {
    if winner.imdb_id.trim().is_empty() && !donor.imdb_id.trim().is_empty() {
        winner.imdb_id = donor.imdb_id.trim().to_string();
    }
    if !crate::models::is_real_tmdb_id(winner.tmdb_id)
        && crate::models::is_real_tmdb_id(donor.tmdb_id)
    {
        winner.tmdb_id = donor.tmdb_id;
    }
    if !winner.is_anime && donor.is_anime {
        winner.is_anime = true;
    }
    if winner.poster_path.trim().is_empty() && !donor.poster_path.trim().is_empty() {
        winner.poster_path = donor.poster_path.clone();
    }
    if winner.backdrop_path.trim().is_empty() && !donor.backdrop_path.trim().is_empty() {
        winner.backdrop_path = donor.backdrop_path.clone();
    }
    if winner.release_year.trim().is_empty() && !donor.release_year.trim().is_empty() {
        winner.release_year = donor.release_year.clone();
    }
    if winner.overview.trim().is_empty() && !donor.overview.trim().is_empty() {
        winner.overview = donor.overview.clone();
    }
    if winner.genres.is_empty() && !donor.genres.is_empty() {
        winner.genres = donor.genres.clone();
    }
    if winner.original_title.trim().is_empty() && !donor.original_title.trim().is_empty() {
        winner.original_title = donor.original_title.clone();
    }
    if winner.tagline.trim().is_empty() && !donor.tagline.trim().is_empty() {
        winner.tagline = donor.tagline.clone();
    }
    if donor.imdb_rating > winner.imdb_rating {
        winner.imdb_rating = donor.imdb_rating;
    }
    if donor.tmdb_rating > winner.tmdb_rating {
        winner.tmdb_rating = donor.tmdb_rating;
    }
}

/// Rank, deduplicate, and filter fuzzy noise from combined search results.
/// Excludes weak fuzzy hits whenever at least one strong match (tier >= 2) exists.
/// Does NOT filter out `WatchStatus::Completed` items.
pub fn rank_and_filter_search_results(query: &str, items: Vec<MediaItem>) -> Vec<MediaItem> {
    let q_tokens = normalize_search_tokens(query);
    if q_tokens.is_empty() {
        return Vec::new();
    }
    let q_norm = q_tokens.join(" ");

    // Deduplicate by (normalized_title, release_year, category), keeping richest metadata
    // while preserving non-empty imdb_id, real tmdb_id, and is_anime from either duplicate.
    let mut best_by_key: HashMap<(String, String, MediaCategory), MediaItem> = HashMap::new();
    for item in items {
        let title_norm = normalize_search_tokens(&item.title).join(" ");
        if title_norm.is_empty() {
            continue;
        }
        let key = (title_norm, item.release_year.trim().to_string(), item.category());
        match best_by_key.get_mut(&key) {
            Some(existing) => {
                if search_item_richness(&item) > search_item_richness(existing) {
                    let mut winner = item;
                    merge_search_item_identity(&mut winner, existing);
                    *existing = winner;
                } else {
                    merge_search_item_identity(existing, &item);
                }
            }
            None => {
                best_by_key.insert(key, item);
            }
        }
    }

    let mut scored: Vec<(u8, i32, MediaItem)> = best_by_key
        .into_values()
        .map(|item| {
            let main = score_search_title(&q_norm, &q_tokens, &item.title);
            let best = if !item.original_title.trim().is_empty()
                && !item
                    .original_title
                    .eq_ignore_ascii_case(item.title.trim())
            {
                let orig = score_search_title(&q_norm, &q_tokens, &item.original_title);
                if orig > main { orig } else { main }
            } else {
                main
            };
            (best.0, best.1, item)
        })
        .collect();

    let has_strong = scored.iter().any(|(tier, _, _)| *tier >= 2);
    if has_strong {
        scored.retain(|(tier, _, _)| *tier >= 2);
    }

    scored.sort_by(|a, b| {
        let (_, sa, ia) = a;
        let (_, sb, ib) = b;
        sb.cmp(sa)
            .then_with(|| {
                let ra = search_item_richness(ia);
                let rb = search_item_richness(ib);
                rb.0.cmp(&ra.0)
                    .then_with(|| rb.1.cmp(&ra.1))
                    .then_with(|| rb.2.cmp(&ra.2))
                    .then_with(|| rb.3.cmp(&ra.3))
            })
            .then_with(|| ia.title.len().cmp(&ib.title.len()))
    });

    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// Instant synchronous local search over cached Discover items and the user's Library.
pub fn search_local_instant(
    query: &str,
    discover_items: &[MediaItem],
    library_entries: &[LibraryEntry],
) -> Vec<MediaItem> {
    let q_tokens = normalize_search_tokens(query);
    if q_tokens.is_empty() {
        return Vec::new();
    }
    let q_norm = q_tokens.join(" ");
    let mut candidates = Vec::new();
    for item in discover_items {
        candidates.push(item.clone());
    }
    for entry in library_entries {
        candidates.push(entry.to_media_item());
    }
    let ranked = rank_and_filter_search_results(query, candidates);
    ranked
        .into_iter()
        .filter(|item| {
            score_search_title(&q_norm, &q_tokens, &item.title).0 >= 2
                || (!item.original_title.is_empty()
                    && score_search_title(&q_norm, &q_tokens, &item.original_title).0 >= 2)
        })
        .collect()
}

/// Progressive concurrent search across IMDb, TVMaze, Jikan, and optional TMDB.
/// Emits partial ranked results immediately as each fast source resolves, and finishes
/// with a final merged event within a 5s hard total cap.
pub async fn search_media_progressive(
    client: Client,
    db: Database,
    settings: AppSettings,
    query: String,
    tx: tokio::sync::mpsc::UnboundedSender<AppEvent>,
    seq: u64,
    egui_ctx: Option<egui::Context>,
) {
    let trimmed = query.trim().to_string();
    if trimmed.is_empty() {
        let _ = tx.send(AppEvent::SearchResults {
            seq,
            query: trimmed,
            items: Vec::new(),
            is_partial: false,
            is_done: true,
        });
        if let Some(ctx) = egui_ctx {
            ctx.request_repaint();
        }
        return;
    }

    let per_source = Duration::from_secs(4);
    let total_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let (res_tx, mut res_rx) =
        tokio::sync::mpsc::unbounded_channel::<(&'static str, Vec<MediaItem>)>();
    let mut expected_sources = 3usize;

    // 1. Optional TMDB multi-search
    if !settings.tmdb_api_key.trim().is_empty() {
        expected_sources += 1;
        let c = client.clone();
        let key = settings.tmdb_api_key.trim().to_string();
        let q = trimmed.clone();
        let rtx = res_tx.clone();
        tokio::spawn(async move {
            let items = tokio::time::timeout(per_source, tmdb::search_tmdb(&c, &key, &q))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            let _ = rtx.send(("TMDB", items));
        });
    }

    // 2. IMDb public suggestion JSON (usually fastest ~300-1200ms)
    {
        let c = client.clone();
        let d = db.clone();
        let q = trimmed.clone();
        let rtx = res_tx.clone();
        tokio::spawn(async move {
            let items = imdb::search_suggestions_with_timeout(&c, Some(&d), &q, per_source)
                .await
                .unwrap_or_default();
            let _ = rtx.send(("IMDb", items));
        });
    }

    // 3. TVMaze fast show search (zero retries)
    {
        let c = client.clone();
        let d = db.clone();
        let q = trimmed.clone();
        let rtx = res_tx.clone();
        tokio::spawn(async move {
            let url = format!(
                "https://api.tvmaze.com/search/shows?q={}",
                url_encode_component(&q)
            );
            let items = get_json_fast::<Vec<TvMazeSearchResult>>(&c, &url, per_source)
                .await
                .map(|v| {
                    v.into_iter()
                        .take(10)
                        .map(|r| tvmaze_show_to_item(r.show, Some(&d)))
                        .collect()
                })
                .unwrap_or_default();
            let _ = rtx.send(("TVMaze", items));
        });
    }

    // 4. Jikan fast anime search (zero retries)
    {
        let c = client.clone();
        let q = trimmed.clone();
        let rtx = res_tx.clone();
        tokio::spawn(async move {
            let url = format!(
                "https://api.jikan.moe/v4/anime?q={}&limit=8",
                url_encode_component(&q)
            );
            let items = get_json_fast::<JikanListResponse>(&c, &url, per_source)
                .await
                .map(|r| r.data.into_iter().map(jikan_to_item).collect())
                .unwrap_or_default();
            let _ = rtx.send(("Jikan", items));
        });
    }
    drop(res_tx);

    let mut accumulated: Vec<MediaItem> = Vec::new();
    let mut received = 0usize;
    while received < expected_sources {
        match tokio::time::timeout_at(total_deadline, res_rx.recv()).await {
            Ok(Some((_source, batch))) => {
                received += 1;
                if !batch.is_empty() {
                    accumulated.extend(batch);
                    if received < expected_sources {
                        let ranked = rank_and_filter_search_results(&trimmed, accumulated.clone());
                        let _ = tx.send(AppEvent::SearchResults {
                            seq,
                            query: trimmed.clone(),
                            items: ranked,
                            is_partial: true,
                            is_done: false,
                        });
                        if let Some(ctx) = &egui_ctx {
                            ctx.request_repaint();
                        }
                    }
                }
            }
            Ok(None) => break,
            Err(_) => {
                log::warn!(
                    "[Search] Hard deadline reached after {received}/{expected_sources} sources for '{trimmed}'"
                );
                break;
            }
        }
    }

    let final_items = rank_and_filter_search_results(&trimmed, accumulated);
    let _ = tx.send(AppEvent::SearchResults {
        seq,
        query: trimmed,
        items: final_items,
        is_partial: false,
        is_done: true,
    });
    if let Some(ctx) = egui_ctx {
        ctx.request_repaint();
    }
}

/// Keyless search across IMDb Suggestions + TVMaze + Jikan (plus optional TMDB).
pub async fn search_media(
    client: &Client,
    db: &Database,
    settings: &AppSettings,
    query: &str,
) -> Vec<MediaItem> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let tmdb_fut = async {
        if !settings.tmdb_api_key.trim().is_empty() {
            tmdb::search_tmdb(client, settings.tmdb_api_key.trim(), trimmed)
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    };
    let imdb_fut = imdb::search_suggestions(client, Some(db), trimmed);
    let tvmaze_fut = search_tvmaze(client, db, trimmed);
    let jikan_fut = search_jikan_anime(client, trimmed);

    let (tmdb_res, imdb_res, tvmaze_res, jikan_res) =
        tokio::join!(tmdb_fut, imdb_fut, tvmaze_fut, jikan_fut);

    let mut merged = Vec::new();
    let mut seen = HashSet::new();
    push_unique(&mut merged, &mut seen, tmdb_res);
    push_unique(
        &mut merged,
        &mut seen,
        imdb_res.unwrap_or_default(),
    );
    push_unique(&mut merged, &mut seen, tvmaze_res);
    push_unique(&mut merged, &mut seen, jikan_res);
    merged
}

/// Upgrade `http://` image URLs to `https://` without modifying already-secure URLs.
fn upgrade_http_to_https(url: &str) -> String {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        trimmed.to_string()
    }
}

/// Extract deduplicated actor names from an IMDb suggestion `"Starring: A, B, C"` string.
/// Returns empty for normal synopsis prose.
fn extract_starring_names(overview: &str) -> Vec<String> {
    let trimmed = overview.trim();
    let Some(prefix) = trimmed.get(..9) else {
        return Vec::new();
    };
    if !prefix.eq_ignore_ascii_case("starring:") {
        return Vec::new();
    }
    let rest = &trimmed[9..];
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in rest.split(',') {
        let name = raw.trim();
        if name.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if seen.insert(lower) {
            out.push(name.to_string());
        }
    }
    out
}

/// Deduplicate cast members case-insensitively by `name`, keeping non-empty `character`
/// and non-empty `profile_path` when duplicates exist, and dropping empty names.
fn dedup_cast_members(cast: Vec<CastMember>) -> Vec<CastMember> {
    let mut out: Vec<CastMember> = Vec::new();
    let mut index_by_name: HashMap<String, usize> = HashMap::new();
    for member in cast {
        let name = member.name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let character = member.character.trim().to_string();
        let profile_path = upgrade_http_to_https(&member.profile_path);
        let imdb_id = if crate::models::is_valid_imdb_name_id(&member.imdb_id) {
            member.imdb_id.trim().to_string()
        } else {
            String::new()
        };
        let key = name.to_ascii_lowercase();
        if let Some(&idx) = index_by_name.get(&key) {
            let existing = &mut out[idx];
            if existing.character.trim().is_empty() && !character.is_empty() {
                existing.character = character;
            }
            if existing.profile_path.trim().is_empty() && !profile_path.is_empty() {
                existing.profile_path = profile_path;
            }
            if existing.imdb_id.trim().is_empty() && !imdb_id.is_empty() {
                existing.imdb_id = imdb_id;
            }
        } else {
            index_by_name.insert(key, out.len());
            out.push(CastMember {
                name,
                character,
                profile_path,
                imdb_id,
            });
        }
    }
    out
}

/// Stable-sort cast members matching `lead_names` to the front in the exact order listed.
fn prioritize_cast_by_names(cast: &mut [CastMember], lead_names: &[String]) {
    if lead_names.is_empty() || cast.len() <= 1 {
        return;
    }
    let rank_map: HashMap<String, usize> = lead_names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.trim().to_ascii_lowercase(), i))
        .collect();
    cast.sort_by_key(|m| {
        rank_map
            .get(&m.name.trim().to_ascii_lowercase())
            .copied()
            .unwrap_or(usize::MAX)
    });
}

fn sanitize_imdb_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() < 3 || !trimmed.starts_with("tt") {
        return None;
    }
    if trimmed[2..].bytes().all(|b| b.is_ascii_digit()) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn is_wikidata_qid(s: &str) -> bool {
    let t = s.trim();
    t.len() >= 2 && t.starts_with('Q') && t[1..].bytes().all(|b| b.is_ascii_digit())
}

fn normalize_wikimedia_image_url(raw: &str) -> String {
    let upgraded = upgrade_http_to_https(raw);
    if upgraded.is_empty() {
        return String::new();
    }
    let lower = upgraded.to_ascii_lowercase();
    let base_no_query = lower.split('?').next().unwrap_or(&lower);
    for ext in [".svg", ".tif", ".tiff", ".pdf", ".webm", ".ogv"] {
        if base_no_query.ends_with(ext) {
            return String::new();
        }
    }
    if lower.contains("commons.wikimedia.org/wiki/special:filepath/") && !upgraded.contains('?') {
        format!("{upgraded}?width=200")
    } else {
        upgraded
    }
}

fn format_anime_role(role: &str) -> String {
    match role.trim().to_ascii_uppercase().as_str() {
        "MAIN" => "Main".to_string(),
        "SUPPORTING" => "Supporting".to_string(),
        "BACKGROUND" => "Background".to_string(),
        _ => role.trim().to_string(),
    }
}

fn strip_anime_season_suffix(title: &str) -> Option<String> {
    let trimmed = title.trim();
    let lower = trimmed.to_ascii_lowercase();
    for marker in [
        " 1st season",
        " 2nd season",
        " 3rd season",
        " 4th season",
        " 5th season",
        " 6th season",
        " season ",
        " part ",
    ] {
        if let Some(idx) = lower.rfind(marker) {
            let tail = lower[idx + marker.len()..].trim();
            let valid_tail = marker.ends_with("season") || (!tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()));
            if valid_tail && idx > 0 {
                let base = trimmed[..idx].trim().trim_end_matches(':').trim_end_matches('-').trim();
                if !base.is_empty() && base.len() < trimmed.len() {
                    return Some(base.to_string());
                }
            }
        }
    }
    None
}

/// Enrich full details + cast + trailer + regional/keyless watch providers for a selected item.
pub async fn fetch_full_details(
    client: &Client,
    db: &Database,
    settings: &AppSettings,
    seed: &MediaItem,
) -> (MediaItem, WatchProvidersResult) {
    let mut item = seed.clone();
    item.ensure_stable_id();
    let initial_starring = extract_starring_names(&item.overview);
    let mut providers = build_fallback_providers(&item, &settings.streaming_region);

    // 1. Optional TMDB enrichment when API key is configured and ID is a real TMDB ID (< 100M)
    let mut real_tmdb_id: Option<i64> = item
        .resolved_tmdb_id
        .filter(|&id| crate::models::is_real_tmdb_id(id))
        .or_else(|| crate::models::is_real_tmdb_id(item.tmdb_id).then_some(item.tmdb_id));
    if !settings.tmdb_api_key.trim().is_empty()
        && crate::models::is_real_tmdb_id(item.tmdb_id)
        && let Ok(Some((tmdb_item, tmdb_providers))) = tmdb::fetch_tmdb_details(
            client,
            settings.tmdb_api_key.trim(),
            item.tmdb_id,
            &item.media_type,
            &settings.streaming_region,
        )
        .await
    {
        real_tmdb_id = Some(item.tmdb_id);
        merge_media_item_fields(&mut item, &tmdb_item);
        if !tmdb_providers.flatrate.is_empty()
            || !tmdb_providers.rent.is_empty()
            || !tmdb_providers.buy.is_empty()
            || !tmdb_providers.tmdb_link.is_empty()
        {
            providers.tmdb_link = tmdb_providers.tmdb_link;
            providers.flatrate.splice(0..0, tmdb_providers.flatrate);
            providers.rent = tmdb_providers.rent;
            providers.buy = tmdb_providers.buy;
        }
    }

    // 2. Cached IMDb official rating lookup
    if item.imdb_rating <= 0.0
        && !item.imdb_id.is_empty()
        && let Ok(Some((avg, _))) = db.get_imdb_rating(&item.imdb_id)
    {
        item.imdb_rating = avg;
    }

    // 3. Keyless Anime enrichment (Jikan -> AniList fallback)
    if item.is_anime {
        enrich_from_jikan(client, &mut item).await;
    }
    // 4. Keyless TV series enrichment (TVMaze episodes/runtimes/cast; can backfill imdb_id)
    else if item.media_type.eq_ignore_ascii_case("tv") {
        enrich_from_tvmaze(client, &mut item).await;
    }

    // 5a. Keyless Wikidata (P345) + Wikipedia synopsis/runtime + TMDB ID (P4947/P4983)
    let needs_wiki_meta = item.overview.is_empty()
        || item.overview.starts_with("Starring:")
        || item.runtime <= 0;
    let needs_cinejoy_tmdb = real_tmdb_id.is_none()
        && matches!(item.category(), MediaCategory::Movie | MediaCategory::WebSeries);
    if (needs_wiki_meta || needs_cinejoy_tmdb) && !item.imdb_id.is_empty() {
        let resolved = enrich_from_wikidata_wikipedia(client, &mut item, needs_wiki_meta).await;
        if real_tmdb_id.is_none() {
            real_tmdb_id = resolved;
        }
    }

    // 5a-fallback. Dedicated lightweight Wikidata lookup if still unresolved
    if real_tmdb_id.is_none()
        && matches!(item.category(), MediaCategory::Movie | MediaCategory::WebSeries)
        && !item.imdb_id.trim().is_empty()
    {
        real_tmdb_id =
            resolve_real_tmdb_id_via_wikidata(client, &item.imdb_id, &item.media_type).await;
    }

    // 5b + 6 + Hero Backdrop concurrently (adds zero latency to details load)
    let hero_backdrop_fut = resolve_clean_hero_backdrop(
        client,
        &item,
        real_tmdb_id,
        settings.tmdb_api_key.trim(),
    );
    let mut cast_item = item.clone();
    let cast_fut = async {
        if cast_item.cast.is_empty() && !cast_item.imdb_id.is_empty() {
            enrich_cast_from_wikidata(client, &mut cast_item, &initial_starring).await;
            Some(cast_item.cast)
        } else {
            None
        }
    };
    let mut omdb_item = item.clone();
    let omdb_fut = async {
        if !settings.omdb_api_key.trim().is_empty() && !omdb_item.imdb_id.is_empty() {
            enrich_from_omdb(client, settings.omdb_api_key.trim(), &mut omdb_item).await;
            Some(omdb_item)
        } else {
            None
        }
    };
    let (resolved_hero_backdrop, cast_opt, omdb_opt) =
        tokio::join!(hero_backdrop_fut, cast_fut, omdb_fut);
    if let Some(hero_url) = resolved_hero_backdrop {
        item.hero_backdrop_url = Some(hero_url);
    }
    log::info!(
        "[HeroBackdrop] Resolved clean backdrop for \"{}\": {:?}",
        item.title,
        item.hero_backdrop_url
    );
    if let Some(new_cast) = cast_opt
        && !new_cast.is_empty()
    {
        item.cast = new_cast;
    }
    if let Some(enriched_omdb) = omdb_opt {
        merge_media_item_fields(&mut item, &enriched_omdb);
        if !enriched_omdb.rotten_tomatoes_rating.is_empty() {
            item.rotten_tomatoes_rating = enriched_omdb.rotten_tomatoes_rating;
        }
        if !enriched_omdb.metacritic_rating.is_empty() {
            item.metacritic_rating = enriched_omdb.metacritic_rating;
        }
    }

    // 6b. Optional TMDB /3/find fallback for Cinejoy direct URL when real TMDB ID is still unknown
    if real_tmdb_id.is_none()
        && matches!(item.category(), MediaCategory::Movie | MediaCategory::WebSeries)
        && !settings.tmdb_api_key.trim().is_empty()
        && !item.imdb_id.trim().is_empty()
        && let Ok(Ok(Some(found_id))) = tokio::time::timeout(
            Duration::from_secs(5),
            tmdb::find_tmdb_id_by_imdb(
                client,
                settings.tmdb_api_key.trim(),
                &item.imdb_id,
                &item.media_type,
            ),
        )
        .await
    {
        real_tmdb_id = Some(found_id);
        log::info!(
            "[Cinejoy] Resolved real TMDB ID {found_id} via TMDB /3/find for \"{}\" ({})",
            item.title,
            item.imdb_id
        );
    }

    // Persist ONLY in transient field (never overwrites `item.tmdb_id` primary key).
    item.resolved_tmdb_id = real_tmdb_id.filter(|&id| crate::models::is_real_tmdb_id(id));

    if matches!(item.category(), MediaCategory::Movie | MediaCategory::WebSeries) {
        if let Some(id) = item.resolved_tmdb_id {
            log::info!(
                "[Cinejoy] Using real TMDB ID {id} for \"{}\" ({})",
                item.title,
                item.imdb_id
            );
        } else {
            log::info!(
                "[Cinejoy] Falling back to homepage for \"{}\" (imdb_id=\"{}\", year=\"{}\")",
                item.title,
                item.imdb_id,
                item.release_year
            );
        }
    }

    // 6c. Final safety net: populate cast from initial IMDb "Starring:" names if still empty
    if item.cast.is_empty() && !initial_starring.is_empty() {
        item.cast = initial_starring
            .iter()
            .take(12)
            .map(|name| CastMember {
                name: name.clone(),
                character: String::new(),
                profile_path: String::new(),
                imdb_id: String::new(),
            })
            .collect();
    } else if !item.cast.is_empty() && !initial_starring.is_empty() {
        prioritize_cast_by_names(&mut item.cast, &initial_starring);
    }

    // 7. Keyless YouTube trailer fallback link if no direct video was returned
    if item.trailer_url.is_empty() && !item.title.is_empty() {
        let q = format!("{} {} official trailer", item.title, item.release_year);
        item.trailer_url = format!(
            "https://www.youtube.com/results?search_query={}",
            url_encode_component(q.trim())
        );
    }

    // Refresh fallback provider links in case imdb_id, category, or resolved Cinejoy URL updated
    let extra_links = build_fallback_providers_with_tmdb_id(
        &item,
        &settings.streaming_region,
        item.resolved_tmdb_id,
    );
    for link in extra_links.flatrate {
        if !providers
            .flatrate
            .iter()
            .any(|p| p.provider_name == link.provider_name)
        {
            providers.flatrate.push(link);
        }
    }
    apply_resolved_cinejoy_url(&mut providers, &item);

    (item, providers)
}

fn merge_media_item_fields(dst: &mut MediaItem, src: &MediaItem) {
    if dst.title.is_empty() {
        dst.title = src.title.clone();
    }
    if dst.original_title.is_empty() {
        dst.original_title = src.original_title.clone();
    }
    if dst.tagline.is_empty() {
        dst.tagline = src.tagline.clone();
    }
    if dst.overview.is_empty() || dst.overview.starts_with("Starring:") {
        if !src.overview.is_empty() {
            dst.overview = src.overview.clone();
        }
    }
    if dst.release_year.is_empty() {
        dst.release_year = src.release_year.clone();
    }
    if dst.poster_path.is_empty() {
        dst.poster_path = src.poster_path.clone();
    }
    if dst.backdrop_path.is_empty() {
        dst.backdrop_path = src.backdrop_path.clone();
    }
    if dst.tmdb_rating <= 0.0 {
        dst.tmdb_rating = src.tmdb_rating;
    }
    if dst.imdb_id.is_empty() {
        dst.imdb_id = src.imdb_id.clone();
    }
    if dst.imdb_rating <= 0.0 {
        dst.imdb_rating = src.imdb_rating;
    }
    if dst.genres.is_empty() {
        dst.genres = src.genres.clone();
    }
    if dst.runtime <= 0 {
        dst.runtime = src.runtime;
    }
    if dst.total_seasons <= 0 {
        dst.total_seasons = src.total_seasons;
    }
    if dst.total_episodes <= 0 {
        dst.total_episodes = src.total_episodes;
    }
    if dst.season_episode_counts.is_empty() {
        dst.season_episode_counts = src.season_episode_counts.clone();
    }
    if dst.season_episode_runtimes.is_empty() {
        dst.season_episode_runtimes = src.season_episode_runtimes.clone();
    }
    if dst.trailer_url.is_empty() {
        dst.trailer_url = src.trailer_url.clone();
    }
    if dst.cast.is_empty() {
        dst.cast = src.cast.clone();
    }
    if src.is_anime {
        dst.is_anime = true;
    }
    if dst
        .resolved_tmdb_id
        .is_none_or(|id| !crate::models::is_real_tmdb_id(id))
        && let Some(id) = src.resolved_tmdb_id
        && crate::models::is_real_tmdb_id(id)
    {
        dst.resolved_tmdb_id = Some(id);
    }
    if let Some(url) = src
        .hero_backdrop_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        dst.hero_backdrop_url = Some(url.to_string());
    }
}

#[derive(Debug, Deserialize)]
struct CinemetaMetaResponse {
    meta: Option<CinemetaMeta>,
}

#[derive(Debug, Deserialize)]
struct CinemetaMeta {
    #[serde(default)]
    background: String,
}

async fn check_image_url_usable(client: &Client, url: &str) -> bool {
    let head = client
        .head(url)
        .timeout(Duration::from_secs(4))
        .send()
        .await;
    let resp = match head {
        Ok(r) if r.status().as_u16() == 405 => match client
            .get(url)
            .header("Range", "bytes=0-0")
            .timeout(Duration::from_secs(4))
            .send()
            .await
        {
            Ok(g) => g,
            Err(_) => return false,
        },
        Ok(r) => r,
        Err(_) => return false,
    };
    if !resp.status().is_success() && resp.status().as_u16() != 206 {
        return false;
    }
    let is_image = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase().starts_with("image/"))
        .unwrap_or(false);
    if !is_image {
        return false;
    }
    if let Some(cl) = resp
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        && resp.status().as_u16() != 206
    {
        return cl >= 2048;
    }
    if let Some(cr) = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        && let Some(total) = cr.rsplit('/').next().and_then(|s| s.trim().parse::<u64>().ok())
    {
        return total >= 2048;
    }
    true
}

/// Resolve a clean 16:9 widescreen hero backdrop URL (never modifies `item.tmdb_id`):
/// 1. TMDB textless 16:9 backdrop (when API key + real TMDB ID exist)
/// 2. Keyless Metahub / Cinemeta background (when valid `tt[0-9]+` IMDb ID exists)
/// 3. `None` (caller falls back to distinct `item.backdrop_path` or blurred ambient poster)
pub async fn resolve_clean_hero_backdrop(
    client: &Client,
    item: &MediaItem,
    real_tmdb_id: Option<i64>,
    tmdb_api_key: &str,
) -> Option<String> {
    // Priority 1: TMDB textless 16:9
    let tmdb_key = tmdb_api_key.trim();
    let candidate_tmdb = real_tmdb_id
        .filter(|&id| crate::models::is_real_tmdb_id(id))
        .or_else(|| crate::models::is_real_tmdb_id(item.tmdb_id).then_some(item.tmdb_id));
    if !tmdb_key.is_empty()
        && let Some(id) = candidate_tmdb
        && let Ok(Some(url)) =
            tmdb::fetch_best_clean_backdrop(client, tmdb_key, id, &item.media_type).await
    {
        return Some(url);
    }

    // Priority 2: Keyless Metahub / Cinemeta by IMDb ID
    if let Some(clean_imdb) = sanitize_imdb_id(&item.imdb_id) {
        let metahub_url = format!("https://images.metahub.space/background/medium/{clean_imdb}/img");
        if check_image_url_usable(client, &metahub_url).await {
            return Some(metahub_url);
        }

        let kind = if item.media_type.trim().eq_ignore_ascii_case("tv")
            || item.category() == MediaCategory::WebSeries
        {
            "series"
        } else {
            "movie"
        };
        let cinemeta_url = format!("https://v3-cinemeta.strem.io/meta/{kind}/{clean_imdb}.json");
        if let Ok(resp) = client
            .get(&cinemeta_url)
            .timeout(Duration::from_secs(4))
            .send()
            .await
            && resp.status().is_success()
            && let Ok(parsed) = resp.json::<CinemetaMetaResponse>().await
            && let Some(bg) = parsed
                .meta
                .map(|m| upgrade_http_to_https(&m.background))
                .filter(|s| !s.is_empty())
        {
            return Some(bg);
        }
    }

    None
}

/// Update ONLY the `"Cinejoy"` provider link in place using `item.resolved_tmdb_id`.
pub fn apply_resolved_cinejoy_url(providers: &mut WatchProvidersResult, item: &MediaItem) {
    if !matches!(item.category(), MediaCategory::Movie | MediaCategory::WebSeries) {
        return;
    }
    let url = build_cinejoy_url(item, item.resolved_tmdb_id);
    if let Some(existing) = providers
        .flatrate
        .iter_mut()
        .find(|p| p.provider_name == "Cinejoy")
    {
        existing.link = url;
    }
}

/// Extract the first contiguous 4 ASCII digits from a year/date string.
pub fn extract_four_digit_year(raw: &str) -> Option<&str> {
    let bytes = raw.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    for i in 0..=bytes.len() - 4 {
        if bytes[i..i + 4].iter().all(|b| b.is_ascii_digit()) {
            return raw.get(i..i + 4);
        }
    }
    None
}

/// Build a lowercase hyphen-separated ASCII slug matching `cinejoy.pk` URL conventions.
pub fn slugify_cinejoy_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut pending_dash = false;
    for ch in title.chars() {
        if ch == '\'' || ch == '\u{2019}' {
            continue;
        }
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
            pending_dash = false;
        } else {
            pending_dash = true;
        }
    }
    out
}

/// Build the direct `cinejoy.pk` title URL when a real TMDB ID, slug, and 4-digit year are known.
/// Never leaks synthetic (`>= 100_000_000`) IDs; falls back cleanly to `"https://cinejoy.pk/"`.
pub fn build_cinejoy_url(item: &MediaItem, real_tmdb_id: Option<i64>) -> String {
    let resolved_id = real_tmdb_id
        .filter(|&id| crate::models::is_real_tmdb_id(id))
        .or_else(|| crate::models::is_real_tmdb_id(item.tmdb_id).then_some(item.tmdb_id));
    let kind = if item.media_type.trim().eq_ignore_ascii_case("tv")
        || item.category() == MediaCategory::WebSeries
    {
        "series"
    } else {
        "movie"
    };
    let slug = slugify_cinejoy_title(&item.title);
    let year = extract_four_digit_year(&item.release_year);

    if let (Some(id), false, Some(yr)) = (resolved_id, slug.is_empty(), year) {
        format!("https://cinejoy.pk/{kind}/{id}-{slug}-{yr}")
    } else {
        "https://cinejoy.pk/".to_string()
    }
}

pub fn build_fallback_providers(item: &MediaItem, region: &str) -> WatchProvidersResult {
    build_fallback_providers_with_tmdb_id(item, region, item.resolved_tmdb_id)
}

pub fn build_fallback_providers_with_tmdb_id(
    item: &MediaItem,
    region: &str,
    real_tmdb_id: Option<i64>,
) -> WatchProvidersResult {
    let encoded_title = url_encode_component(&item.title);
    let mut flatrate = Vec::new();

    if item.is_anime {
        flatrate.push(WatchProvider {
            provider_name: "Anikoto".to_string(),
            logo_path: String::new(),
            provider_type: "Free Anime".to_string(),
            link: format!("https://anikoto.to/filter?keyword={encoded_title}"),
        });
        flatrate.push(WatchProvider {
            provider_name: "AniWatch".to_string(),
            logo_path: String::new(),
            provider_type: "Free Anime".to_string(),
            link: format!("https://aniwatchtv.to/search?keyword={encoded_title}"),
        });
    } else {
        if matches!(item.category(), MediaCategory::Movie | MediaCategory::WebSeries) {
            flatrate.push(WatchProvider {
                provider_name: "Cinejoy".to_string(),
                logo_path: String::new(),
                provider_type: "Web Stream".to_string(),
                link: build_cinejoy_url(item, real_tmdb_id),
            });
        }
        flatrate.push(WatchProvider {
            provider_name: "Net11".to_string(),
            logo_path: String::new(),
            provider_type: "Web Stream".to_string(),
            link: format!("https://netmirror.app/?s={encoded_title}"),
        });
        flatrate.push(WatchProvider {
            provider_name: "Vidbox".to_string(),
            logo_path: String::new(),
            provider_type: "Web Stream".to_string(),
            link: format!("https://vidbox.to/search?q={encoded_title}"),
        });
    }

    let imdb_link = if !item.imdb_id.is_empty() {
        format!("https://www.imdb.com/title/{}/", item.imdb_id)
    } else {
        format!("https://www.imdb.com/find/?q={encoded_title}")
    };
    flatrate.push(WatchProvider {
        provider_name: "IMDb".to_string(),
        logo_path: String::new(),
        provider_type: "Reference".to_string(),
        link: imdb_link,
    });
    flatrate.push(WatchProvider {
        provider_name: "Rotten Tomatoes".to_string(),
        logo_path: String::new(),
        provider_type: "Reviews".to_string(),
        link: format!("https://www.rottentomatoes.com/search?search={encoded_title}"),
    });

    WatchProvidersResult {
        region: region.trim().to_uppercase(),
        tmdb_link: String::new(),
        flatrate,
        rent: Vec::new(),
        buy: Vec::new(),
    }
}

// ============================================================================
// TVMaze Enricher
// ============================================================================

#[derive(Debug, Deserialize)]
struct TvMazeShow {
    id: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default)]
    premiered: Option<String>,
    #[serde(default)]
    runtime: Option<i64>,
    #[serde(rename = "averageRuntime", default)]
    average_runtime: Option<i64>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    network: Option<TvMazeNetwork>,
    #[serde(default)]
    rating: Option<TvMazeRating>,
    #[serde(default)]
    image: Option<TvMazeImage>,
    #[serde(default)]
    externals: Option<TvMazeExternals>,
    #[serde(rename = "_embedded", default)]
    embedded: Option<TvMazeEmbedded>,
}

#[derive(Debug, Deserialize)]
struct TvMazeNetwork {
    country: Option<TvMazeCountry>,
}

#[derive(Debug, Deserialize)]
struct TvMazeCountry {
    code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvMazeRating {
    average: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct TvMazeImage {
    medium: Option<String>,
    original: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvMazeExternals {
    imdb: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TvMazeEmbedded {
    #[serde(default)]
    episodes: Vec<TvMazeEpisode>,
    #[serde(default)]
    cast: Vec<TvMazeCastEntry>,
}

#[derive(Debug, Deserialize)]
struct TvMazeEpisode {
    season: i64,
    runtime: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct TvMazeSearchResult {
    show: TvMazeShow,
}

#[derive(Debug, Deserialize)]
struct TvMazeCastEntry {
    person: TvMazePerson,
    #[serde(default)]
    character: Option<TvMazeCharacter>,
}

#[derive(Debug, Deserialize)]
struct TvMazePerson {
    name: String,
    image: Option<TvMazeImage>,
}

#[derive(Debug, Deserialize)]
struct TvMazeCharacter {
    #[serde(default)]
    name: String,
}

fn tvmaze_cast_to_members(entries: Vec<TvMazeCastEntry>) -> Vec<CastMember> {
    let raw = entries
        .into_iter()
        .map(|c| CastMember {
            name: c.person.name,
            character: c.character.map(|ch| ch.name).unwrap_or_default(),
            profile_path: c
                .person
                .image
                .and_then(|i| i.medium.or(i.original))
                .map(|u| upgrade_http_to_https(&u))
                .unwrap_or_default(),
            imdb_id: String::new(),
        })
        .collect();
    let mut deduped = dedup_cast_members(raw);
    deduped.truncate(16);
    deduped
}

fn tvmaze_show_to_item(show: TvMazeShow, db: Option<&Database>) -> MediaItem {
    let imdb_id = show
        .externals
        .as_ref()
        .and_then(|e| e.imdb.clone())
        .unwrap_or_default();
    let db_rating = db
        .and_then(|d| {
            if !imdb_id.is_empty() {
                d.get_imdb_rating(&imdb_id).ok().flatten().map(|(r, _)| r)
            } else {
                None
            }
        })
        .unwrap_or(0.0);
    let rating = if db_rating > 0.0 {
        db_rating
    } else {
        show.rating.and_then(|r| r.average).unwrap_or(0.0)
    };

    let countries: Vec<String> = show
        .network
        .and_then(|n| n.country)
        .and_then(|c| c.code)
        .into_iter()
        .collect();
    let lang = show.language.unwrap_or_default();
    let is_anime = detect_is_anime(
        false,
        &show.genres,
        &[],
        &countries,
        if lang.eq_ignore_ascii_case("Japanese") {
            "ja"
        } else {
            &lang
        },
    );

    let mut season_counts: BTreeMap<i64, i64> = BTreeMap::new();
    let mut season_runtimes: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut cast_members: Vec<CastMember> = Vec::new();
    if let Some(emb) = show.embedded {
        for ep in emb.episodes {
            if ep.season > 0 {
                *season_counts.entry(ep.season).or_insert(0) += 1;
                season_runtimes
                    .entry(ep.season)
                    .or_default()
                    .push(ep.runtime.unwrap_or(0));
            }
        }
        if !emb.cast.is_empty() {
            cast_members = tvmaze_cast_to_members(emb.cast);
        }
    }

    let counts_vec: Vec<i64> = season_counts.values().copied().collect();
    let runtimes_vec: Vec<Vec<i64>> = season_runtimes.into_values().collect();
    let total_episodes: i64 = counts_vec.iter().sum();

    let mut item = MediaItem {
        tmdb_id: 0,
        media_type: "tv".to_string(),
        is_anime,
        title: show.name,
        overview: strip_html_tags(show.summary.as_deref().unwrap_or("")),
        release_year: show
            .premiered
            .unwrap_or_default()
            .chars()
            .take(4)
            .collect(),
        poster_path: show
            .image
            .as_ref()
            .and_then(|i| i.medium.clone().or_else(|| i.original.clone()))
            .unwrap_or_default(),
        backdrop_path: show
            .image
            .and_then(|i| i.original)
            .unwrap_or_default(),
        imdb_id,
        imdb_rating: rating,
        genres: show.genres,
        runtime: show.average_runtime.or(show.runtime).unwrap_or(0),
        total_seasons: counts_vec.len() as i64,
        total_episodes,
        season_episode_counts: counts_vec,
        season_episode_runtimes: runtimes_vec,
        origin_countries: countries,
        cast: cast_members,
        ..Default::default()
    };
    item.ensure_stable_id();
    item
}

async fn fetch_tvmaze_shows_page(
    client: &Client,
    db: &Database,
    page: u32,
) -> Result<Vec<MediaItem>, String> {
    let tv_page = page.saturating_sub(1);
    let url = format!("https://api.tvmaze.com/shows?page={tv_page}");
    let shows = get_json_with_retry::<Vec<TvMazeShow>>(client, &url, 1).await?;
    Ok(shows
        .into_iter()
        .filter(|s| s.image.is_some())
        .take(24)
        .map(|s| tvmaze_show_to_item(s, Some(db)))
        .collect())
}

async fn search_tvmaze(client: &Client, db: &Database, query: &str) -> Vec<MediaItem> {
    let url = format!(
        "https://api.tvmaze.com/search/shows?q={}",
        url_encode_component(query)
    );
    let Ok(results) = get_json_with_retry::<Vec<TvMazeSearchResult>>(client, &url, 1).await else {
        return Vec::new();
    };
    results
        .into_iter()
        .take(8)
        .map(|r| tvmaze_show_to_item(r.show, Some(db)))
        .collect()
}

async fn enrich_from_tvmaze(client: &Client, item: &mut MediaItem) {
    let show: Option<TvMazeShow> = if !item.imdb_id.is_empty() {
        let lookup_url = format!(
            "https://api.tvmaze.com/lookup/shows?imdb={}",
            url_encode_component(&item.imdb_id)
        );
        get_json_with_retry::<TvMazeShow>(client, &lookup_url, 1)
            .await
            .ok()
    } else {
        None
    };

    let show = match show {
        Some(s) => Some(s),
        None if !item.title.is_empty() => {
            let single_url = format!(
                "https://api.tvmaze.com/singlesearch/shows?q={}&embed[]=episodes&embed[]=cast",
                url_encode_component(&item.title)
            );
            get_json_with_retry::<TvMazeShow>(client, &single_url, 1)
                .await
                .ok()
        }
        None => None,
    };

    let Some(base_show) = show else { return };
    let show_id = base_show.id;
    let has_embedded_cast = base_show
        .embedded
        .as_ref()
        .is_some_and(|e| !e.cast.is_empty());
    let full_show = if base_show.embedded.is_none() || !has_embedded_cast {
        let full_url =
            format!("https://api.tvmaze.com/shows/{show_id}?embed[]=episodes&embed[]=cast");
        get_json_with_retry::<TvMazeShow>(client, &full_url, 1)
            .await
            .unwrap_or(base_show)
    } else {
        base_show
    };

    let converted = tvmaze_show_to_item(full_show, None);
    merge_media_item_fields(item, &converted);

    if item.cast.is_empty() {
        let cast_url = format!("https://api.tvmaze.com/shows/{show_id}/cast");
        if let Ok(entries) = get_json_with_retry::<Vec<TvMazeCastEntry>>(client, &cast_url, 1).await {
            item.cast = tvmaze_cast_to_members(entries);
        }
    }
}

// ============================================================================
// Jikan v4 & AniList Anime Enrichers
// ============================================================================

#[derive(Debug, Deserialize)]
struct JikanListResponse {
    #[serde(default)]
    data: Vec<JikanAnime>,
}

#[derive(Debug, Deserialize)]
struct JikanSingleResponse {
    data: JikanAnime,
}

#[derive(Debug, Deserialize)]
struct JikanAnime {
    mal_id: i64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    title_english: Option<String>,
    #[serde(default)]
    title_japanese: Option<String>,
    #[serde(default)]
    synopsis: Option<String>,
    #[serde(default)]
    episodes: Option<i64>,
    #[serde(default)]
    score: Option<f64>,
    #[serde(default)]
    year: Option<i64>,
    #[serde(default)]
    duration: Option<String>,
    #[serde(default)]
    genres: Vec<JikanGenre>,
    #[serde(default)]
    images: Option<JikanImages>,
    #[serde(default)]
    trailer: Option<JikanTrailer>,
}

#[derive(Debug, Deserialize)]
struct JikanGenre {
    name: String,
}

#[derive(Debug, Deserialize)]
struct JikanImages {
    jpg: Option<JikanImageUrls>,
}

#[derive(Debug, Deserialize)]
struct JikanImageUrls {
    large_image_url: Option<String>,
    image_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JikanTrailer {
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JikanCharactersResponse {
    #[serde(default)]
    data: Vec<JikanCharacterEntry>,
}

#[derive(Debug, Deserialize)]
struct JikanCharacterEntry {
    character: JikanCharacterInfo,
    #[serde(default)]
    role: String,
    #[serde(default)]
    favorites: i64,
}

#[derive(Debug, Deserialize)]
struct JikanCharacterInfo {
    name: String,
    images: Option<JikanImages>,
}

fn parse_jikan_duration_mins(raw: &str) -> i64 {
    raw.split_whitespace()
        .next()
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or(24)
}

fn jikan_to_item(a: JikanAnime) -> MediaItem {
    let title = a
        .title_english
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| a.title.clone());
    let poster = a
        .images
        .and_then(|i| i.jpg)
        .and_then(|j| j.large_image_url.or(j.image_url))
        .unwrap_or_default();
    let ep_count = a.episodes.unwrap_or(0);
    let mut item = MediaItem {
        tmdb_id: 0,
        media_type: "tv".to_string(),
        is_anime: true,
        title,
        original_title: a.title_japanese.unwrap_or_default(),
        overview: a.synopsis.unwrap_or_default(),
        release_year: a.year.map(|y| y.to_string()).unwrap_or_default(),
        poster_path: poster.clone(),
        backdrop_path: poster,
        imdb_rating: a.score.unwrap_or(0.0),
        genres: a.genres.into_iter().map(|g| g.name).collect(),
        runtime: a
            .duration
            .as_deref()
            .map(parse_jikan_duration_mins)
            .unwrap_or(24),
        total_seasons: 1,
        total_episodes: ep_count,
        season_episode_counts: if ep_count > 0 { vec![ep_count] } else { vec![] },
        trailer_url: a.trailer.and_then(|t| t.url).unwrap_or_default(),
        jikan_id: Some(a.mal_id),
        ..Default::default()
    };
    item.ensure_stable_id();
    item
}

async fn fetch_jikan_top_anime(
    client: &Client,
    page: u32,
    genre: MediaGenre,
) -> Result<Vec<MediaItem>, String> {
    let url = if genre == MediaGenre::All {
        format!("https://api.jikan.moe/v4/top/anime?page={}", page.max(1))
    } else {
        format!(
            "https://api.jikan.moe/v4/anime?order_by=score&sort=desc&page={}&q={}",
            page.max(1),
            url_encode_component(genre.label())
        )
    };
    let resp = get_json_with_retry::<JikanListResponse>(client, &url, 1).await?;
    Ok(resp.data.into_iter().map(jikan_to_item).collect())
}

async fn search_jikan_anime(client: &Client, query: &str) -> Vec<MediaItem> {
    let url = format!(
        "https://api.jikan.moe/v4/anime?q={}&limit=8",
        url_encode_component(query)
    );
    let Ok(resp) = get_json_with_retry::<JikanListResponse>(client, &url, 1).await else {
        return Vec::new();
    };
    resp.data.into_iter().map(jikan_to_item).collect()
}

async fn enrich_from_jikan(client: &Client, item: &mut MediaItem) {
    let mal_id = if let Some(id) = item.jikan_id {
        Some(id)
    } else if !item.title.is_empty() {
        let mut results = search_jikan_anime(client, &item.title).await;
        if results.is_empty()
            && let Some(stripped) = strip_anime_season_suffix(&item.title)
        {
            results = search_jikan_anime(client, &stripped).await;
        }
        results.into_iter().next().and_then(|a| a.jikan_id)
    } else {
        None
    };

    if let Some(id) = mal_id {
        let url = format!("https://api.jikan.moe/v4/anime/{id}/full");
        if let Ok(full) = get_json_with_retry::<JikanSingleResponse>(client, &url, 1).await {
            let converted = jikan_to_item(full.data);
            merge_media_item_fields(item, &converted);
        }
        if item.cast.is_empty() {
            let chars_url = format!("https://api.jikan.moe/v4/anime/{id}/characters");
            if let Ok(mut chars) =
                get_json_with_retry::<JikanCharactersResponse>(client, &chars_url, 1).await
            {
                chars.data.sort_by(|a, b| {
                    let ra = if a.role.eq_ignore_ascii_case("main") { 0 } else { 1 };
                    let rb = if b.role.eq_ignore_ascii_case("main") { 0 } else { 1 };
                    ra.cmp(&rb).then_with(|| b.favorites.cmp(&a.favorites))
                });
                let raw = chars
                    .data
                    .into_iter()
                    .map(|c| CastMember {
                        name: c.character.name,
                        character: format_anime_role(&c.role),
                        profile_path: c
                            .character
                            .images
                            .and_then(|i| i.jpg)
                            .and_then(|j| j.image_url.or(j.large_image_url))
                            .map(|u| upgrade_http_to_https(&u))
                            .unwrap_or_default(),
                        imdb_id: String::new(),
                    })
                    .collect();
                let mut deduped = dedup_cast_members(raw);
                deduped.truncate(16);
                item.cast = deduped;
            }
        }
    }

    // AniList GraphQL fallback if overview, backdrop, or cast is still empty
    if (item.overview.is_empty() || item.backdrop_path.is_empty() || item.cast.is_empty())
        && !item.title.is_empty()
    {
        let anilist_results = search_anilist_anime(client, &item.title).await;
        if let Some(first) = anilist_results.into_iter().next() {
            merge_media_item_fields(item, &first);
        }
    }
}

#[derive(Debug, Deserialize)]
struct AniListResponse {
    data: Option<AniListData>,
}

#[derive(Debug, Deserialize)]
struct AniListData {
    #[serde(rename = "Page")]
    page: Option<AniListPage>,
}

#[derive(Debug, Deserialize)]
struct AniListPage {
    #[serde(default)]
    media: Vec<AniListMedia>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AniListMedia {
    id: i64,
    title: Option<AniListTitle>,
    description: Option<String>,
    episodes: Option<i64>,
    duration: Option<i64>,
    average_score: Option<i64>,
    season_year: Option<i64>,
    genres: Option<Vec<String>>,
    cover_image: Option<AniListCover>,
    banner_image: Option<String>,
    trailer: Option<AniListTrailer>,
    characters: Option<AniListCharacterConnection>,
}

#[derive(Debug, Deserialize)]
struct AniListCharacterConnection {
    #[serde(default)]
    edges: Vec<AniListCharacterEdge>,
}

#[derive(Debug, Deserialize)]
struct AniListCharacterEdge {
    #[serde(default)]
    role: String,
    node: Option<AniListCharacterNode>,
}

#[derive(Debug, Deserialize)]
struct AniListCharacterNode {
    name: Option<AniListCharacterName>,
    image: Option<AniListCharacterImage>,
}

#[derive(Debug, Deserialize)]
struct AniListCharacterName {
    full: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AniListCharacterImage {
    large: Option<String>,
    medium: Option<String>,
}

fn parse_anilist_characters(conn: Option<AniListCharacterConnection>) -> Vec<CastMember> {
    let Some(c) = conn else {
        return Vec::new();
    };
    let mut edges = c.edges;
    edges.sort_by_key(|e| match e.role.trim().to_ascii_uppercase().as_str() {
        "MAIN" => 0,
        "SUPPORTING" => 1,
        _ => 2,
    });
    let raw = edges
        .into_iter()
        .filter_map(|e| {
            let node = e.node?;
            let name = node.name.and_then(|n| n.full).unwrap_or_default();
            let profile_path = node
                .image
                .and_then(|img| img.large.or(img.medium))
                .map(|u| upgrade_http_to_https(&u))
                .unwrap_or_default();
            Some(CastMember {
                name,
                character: format_anime_role(&e.role),
                profile_path,
                imdb_id: String::new(),
            })
        })
        .collect();
    let mut deduped = dedup_cast_members(raw);
    deduped.truncate(16);
    deduped
}

#[derive(Debug, Deserialize)]
struct AniListTitle {
    english: Option<String>,
    romaji: Option<String>,
    native: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AniListCover {
    extra_large: Option<String>,
    large: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AniListTrailer {
    id: Option<String>,
    site: Option<String>,
}

fn anilist_to_item(m: AniListMedia) -> MediaItem {
    let title = m
        .title
        .as_ref()
        .and_then(|t| t.english.clone().or_else(|| t.romaji.clone()))
        .unwrap_or_default();
    let original_title = m
        .title
        .and_then(|t| t.native)
        .unwrap_or_default();
    let poster = m
        .cover_image
        .and_then(|c| c.extra_large.or(c.large))
        .unwrap_or_default();
    let ep = m.episodes.unwrap_or(0);
    let cast = parse_anilist_characters(m.characters);
    let trailer_url = m
        .trailer
        .and_then(|t| {
            if t.site.as_deref() == Some("youtube") {
                t.id.map(|id| format!("https://www.youtube.com/watch?v={id}"))
            } else {
                None
            }
        })
        .unwrap_or_default();

    let mut item = MediaItem {
        tmdb_id: 0,
        media_type: "tv".to_string(),
        is_anime: true,
        title,
        original_title,
        overview: strip_html_tags(m.description.as_deref().unwrap_or("")),
        release_year: m.season_year.map(|y| y.to_string()).unwrap_or_default(),
        poster_path: poster.clone(),
        backdrop_path: m.banner_image.unwrap_or(poster),
        imdb_rating: m.average_score.map(|s| s as f64 / 10.0).unwrap_or(0.0),
        genres: m.genres.unwrap_or_default(),
        runtime: m.duration.unwrap_or(24),
        total_seasons: 1,
        total_episodes: ep,
        season_episode_counts: if ep > 0 { vec![ep] } else { vec![] },
        trailer_url,
        anilist_id: Some(m.id),
        cast,
        ..Default::default()
    };
    item.ensure_stable_id();
    item
}

async fn fetch_anilist_trending(client: &Client, page: u32) -> Result<Vec<MediaItem>, String> {
    let query = r#"
    query ($page: Int) {
      Page(page: $page, perPage: 20) {
        media(type: ANIME, sort: TRENDING_DESC) {
          id
          title { english romaji native }
          description(asHtml: false)
          episodes
          duration
          averageScore
          seasonYear
          genres
          coverImage { extraLarge large }
          bannerImage
          trailer { id site }
        }
      }
    }"#;
    let body = serde_json::json!({
        "query": query,
        "variables": { "page": page.max(1) }
    });
    let url = "https://graphql.anilist.co";
    log::info!("[AniList] POST {url} (page={page})");
    let resp = client.post(url).json(&body).send().await.map_err(|e| {
        let msg = if e.is_timeout() {
            format!("Timeout requesting {url}: {e}")
        } else {
            format!("Request error for {url}: {e}")
        };
        log::warn!("[AniList] {msg}");
        msg
    })?;
    let status = resp.status();
    if !status.is_success() {
        let msg = format!("HTTP {status} for {url}");
        log::warn!("[AniList] {msg}");
        return Err(msg);
    }
    let parsed = resp.json::<AniListResponse>().await.map_err(|e| {
        let msg = format!("JSON parse error for {url}: {e}");
        log::warn!("[AniList] {msg}");
        msg
    })?;
    Ok(parsed
        .data
        .and_then(|d| d.page)
        .map(|p| p.media.into_iter().map(anilist_to_item).collect())
        .unwrap_or_default())
}

async fn search_anilist_anime(client: &Client, search: &str) -> Vec<MediaItem> {
    let query = r#"
    query ($search: String) {
      Page(page: 1, perPage: 5) {
        media(type: ANIME, search: $search) {
          id
          title { english romaji native }
          description(asHtml: false)
          episodes
          duration
          averageScore
          seasonYear
          genres
          coverImage { extraLarge large }
          bannerImage
          trailer { id site }
          characters(perPage: 16, sort: [ROLE, RELEVANCE, ID]) {
            edges {
              role
              node {
                name { full }
                image { large medium }
              }
            }
          }
        }
      }
    }"#;
    let body = serde_json::json!({
        "query": query,
        "variables": { "search": search }
    });
    let url = "https://graphql.anilist.co";
    log::info!("[AniList] POST {url} (search={search})");
    let resp = match client.post(url).json(&body).send().await {
        Ok(r) => r,
        Err(e) => {
            log::warn!("[AniList] Request error for {url}: {e}");
            return Vec::new();
        }
    };
    if !resp.status().is_success() {
        log::warn!("[AniList] HTTP {} for {url}", resp.status());
        return Vec::new();
    }
    let parsed = match resp.json::<AniListResponse>().await {
        Ok(p) => p,
        Err(e) => {
            log::warn!("[AniList] JSON parse error for {url}: {e}");
            return Vec::new();
        }
    };
    parsed
        .data
        .and_then(|d| d.page)
        .map(|p| p.media.into_iter().map(anilist_to_item).collect())
        .unwrap_or_default()
}

// ============================================================================
// Wikidata (P345) + Wikipedia Keyless Synopsis & Runtime Enricher
// ============================================================================

/// Parse a real numeric TMDB ID from a Wikidata SPARQL JSON payload across ALL bindings.
/// Prefers `tmdb_tv_id` (`P4983`) for `"tv"`/series and `tmdb_movie_id` (`P4947`) for movies.
pub fn parse_wikidata_tmdb_id(json: &serde_json::Value, media_type: &str) -> Option<i64> {
    let bindings = json
        .get("results")
        .and_then(|r| r.get("bindings"))
        .and_then(|b| b.as_array())?;
    let key = if media_type.trim().eq_ignore_ascii_case("tv")
        || media_type.trim().eq_ignore_ascii_case("series")
    {
        "tmdb_tv_id"
    } else {
        "tmdb_movie_id"
    };
    for binding in bindings {
        let Some(val) = binding.get(key).and_then(|entry| entry.get("value")) else {
            continue;
        };
        let parsed = match val {
            serde_json::Value::String(s) => {
                let tail = s.trim().rsplit('/').next().unwrap_or(s.trim());
                tail.trim().parse::<i64>().ok()
            }
            serde_json::Value::Number(n) => n.as_i64(),
            _ => None,
        };
        if let Some(id) = parsed
            && crate::models::is_real_tmdb_id(id)
        {
            return Some(id);
        }
    }
    None
}

/// Lightweight keyless Wikidata SPARQL lookup returning a real TMDB ID for an IMDb ID.
pub async fn resolve_real_tmdb_id_via_wikidata(
    client: &Client,
    imdb_id: &str,
    media_type: &str,
) -> Option<i64> {
    let clean_imdb = sanitize_imdb_id(imdb_id)?;
    let sparql = format!(
        "SELECT ?tmdb_movie_id ?tmdb_tv_id WHERE {{ \
         ?item wdt:P345 \"{clean_imdb}\" . \
         OPTIONAL {{ ?item wdt:P4947 ?tmdb_movie_id . }} \
         OPTIONAL {{ ?item wdt:P4983 ?tmdb_tv_id . }} \
         }} LIMIT 10"
    );
    let url = format!(
        "https://query.wikidata.org/sparql?format=json&query={}",
        url_encode_component(&sparql)
    );
    log::info!("[Cinejoy] Resolving TMDB ID via Wikidata for {clean_imdb} ({media_type})");
    let resp = match client
        .get(&url)
        .header("Accept", "application/sparql-results+json")
        .header("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(5))
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            log::warn!("[Cinejoy] Wikidata request failed for {clean_imdb}: {err}");
            return None;
        }
    };
    if !resp.status().is_success() {
        log::warn!(
            "[Cinejoy] Wikidata HTTP {} for {clean_imdb}",
            resp.status()
        );
        return None;
    }
    let json: serde_json::Value = match resp.json().await {
        Ok(v) => v,
        Err(err) => {
            log::warn!("[Cinejoy] Wikidata JSON parse error for {clean_imdb}: {err}");
            return None;
        }
    };
    let resolved = parse_wikidata_tmdb_id(&json, media_type);
    if let Some(id) = resolved {
        log::info!("[Cinejoy] Resolved real TMDB ID {id} for {clean_imdb} via Wikidata");
    }
    resolved
}

#[derive(Debug, Deserialize)]
struct WikipediaSummary {
    #[serde(default)]
    extract: String,
    #[serde(default)]
    description: String,
}

async fn enrich_from_wikidata_wikipedia(
    client: &Client,
    item: &mut MediaItem,
    fetch_wikipedia_summary: bool,
) -> Option<i64> {
    let clean_imdb = sanitize_imdb_id(&item.imdb_id)?;
    let sparql = format!(
        "SELECT ?article ?runtime ?tmdb_movie_id ?tmdb_tv_id WHERE {{ \
         ?item wdt:P345 \"{clean_imdb}\" . \
         OPTIONAL {{ ?item wdt:P2047 ?runtime . }} \
         OPTIONAL {{ ?item wdt:P4947 ?tmdb_movie_id . }} \
         OPTIONAL {{ ?item wdt:P4983 ?tmdb_tv_id . }} \
         OPTIONAL {{ ?article schema:about ?item ; schema:isPartOf <https://en.wikipedia.org/> . }} \
         }} LIMIT 10"
    );
    let url = format!(
        "https://query.wikidata.org/sparql?format=json&query={}",
        url_encode_component(&sparql)
    );
    log::info!("[Wikidata] GET {url}");
    let resp = match client
        .get(&url)
        .header("Accept", "application/sparql-results+json")
        .header("User-Agent", USER_AGENT)
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            log::warn!("[Wikidata] Request failed for {url}: {err}");
            return None;
        }
    };
    if !resp.status().is_success() {
        log::warn!("[Wikidata] HTTP {} for {url}", resp.status());
        return None;
    }
    let json: serde_json::Value = match resp.json().await {
        Ok(v) => v,
        Err(err) => {
            log::warn!("[Wikidata] JSON parse error for {url}: {err}");
            return None;
        }
    };
    let mt = if item.media_type.trim().eq_ignore_ascii_case("tv")
        || item.category() == MediaCategory::WebSeries
    {
        "tv"
    } else {
        "movie"
    };
    let resolved_tmdb_id = parse_wikidata_tmdb_id(&json, mt);
    if let Some(id) = resolved_tmdb_id {
        log::info!(
            "[Cinejoy] Resolved real TMDB ID {id} for \"{}\" ({clean_imdb}) via Wikidata",
            item.title
        );
    }

    let bindings = json
        .get("results")
        .and_then(|r| r.get("bindings"))
        .and_then(|b| b.as_array());
    if let Some(rows) = bindings {
        if item.runtime <= 0 {
            for row in rows {
                if let Some(rt) = row
                    .get("runtime")
                    .and_then(|v| v.get("value"))
                    .and_then(|v| v.as_str())
                    && let Ok(mins) = rt.parse::<f64>()
                {
                    item.runtime = mins.round() as i64;
                    break;
                }
            }
        }
        if fetch_wikipedia_summary {
            let wiki_slug = rows.iter().find_map(|row| {
                row.get("article")
                    .and_then(|v| v.get("value"))
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.rsplit('/').next())
            });
            if let Some(slug) = wiki_slug {
                let summary_url =
                    format!("https://en.wikipedia.org/api/rest_v1/page/summary/{slug}");
                if let Ok(sum) =
                    get_json_with_retry::<WikipediaSummary>(client, &summary_url, 1).await
                {
                    if (item.overview.is_empty() || item.overview.starts_with("Starring:"))
                        && !sum.extract.is_empty()
                    {
                        item.overview = sum.extract;
                    }
                    if item.tagline.is_empty() && !sum.description.is_empty() {
                        item.tagline = sum.description;
                    }
                }
            }
        }
    }

    resolved_tmdb_id
}

#[derive(Debug, Deserialize)]
struct WikidataValue {
    value: String,
}

#[derive(Debug, Deserialize)]
struct WikidataCastResponse {
    results: WikidataCastResults,
}

#[derive(Debug, Deserialize)]
struct WikidataCastResults {
    #[serde(default)]
    bindings: Vec<WikidataCastBinding>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WikidataCastBinding {
    actor_label: Option<WikidataValue>,
    char_label: Option<WikidataValue>,
    role_name: Option<WikidataValue>,
    image: Option<WikidataValue>,
    actor_imdb_id: Option<WikidataValue>,
}

fn parse_wikidata_cast_json(resp: &WikidataCastResponse, lead_names: &[String]) -> Vec<CastMember> {
    let raw: Vec<CastMember> = resp
        .results
        .bindings
        .iter()
        .filter_map(|b| {
            let name = b.actor_label.as_ref()?.value.trim();
            if name.is_empty() || is_wikidata_qid(name) {
                return None;
            }
            let character = b
                .role_name
                .as_ref()
                .map(|v| v.value.trim())
                .filter(|s| !s.is_empty() && !is_wikidata_qid(s))
                .or_else(|| {
                    b.char_label
                        .as_ref()
                        .map(|v| v.value.trim())
                        .filter(|s| !s.is_empty() && !is_wikidata_qid(s))
                })
                .unwrap_or("")
                .to_string();
            let profile_path = b
                .image
                .as_ref()
                .map(|v| normalize_wikimedia_image_url(&v.value))
                .unwrap_or_default();
            let imdb_id = b
                .actor_imdb_id
                .as_ref()
                .map(|v| v.value.trim())
                .filter(|s| crate::models::is_valid_imdb_name_id(s))
                .unwrap_or("")
                .to_string();
            Some(CastMember {
                name: name.to_string(),
                character,
                profile_path,
                imdb_id,
            })
        })
        .collect();

    let mut deduped = dedup_cast_members(raw);
    prioritize_cast_by_names(&mut deduped, lead_names);
    deduped.truncate(16);
    deduped
}

async fn query_wikidata_cast_prop(
    client: &Client,
    imdb_id: &str,
    prop: &str,
    lead_names: &[String],
) -> Vec<CastMember> {
    let sparql = format!(
        "SELECT ?actorLabel ?charLabel ?roleName ?image ?actorImdbId WHERE {{ \
         ?work wdt:P345 \"{imdb_id}\" . \
         ?work p:{prop} ?stmt . \
         ?stmt ps:{prop} ?actor . \
         OPTIONAL {{ ?stmt pq:P453 ?char . }} \
         OPTIONAL {{ ?stmt pq:P4633 ?roleName . }} \
         OPTIONAL {{ ?actor wdt:P18 ?image . }} \
         OPTIONAL {{ ?actor wdt:P345 ?actorImdbId . }} \
         SERVICE wikibase:label {{ bd:serviceParam wikibase:language \"en\". }} \
         }} LIMIT 60"
    );
    let url = format!(
        "https://query.wikidata.org/sparql?format=json&query={}",
        url_encode_component(&sparql)
    );
    log::info!("[WikidataCast] GET {url} (prop={prop})");
    let resp = match client
        .get(&url)
        .header("Accept", "application/sparql-results+json")
        .header("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(8))
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            log::warn!("[WikidataCast] Request failed for {imdb_id} ({prop}): {err}");
            return Vec::new();
        }
    };
    if !resp.status().is_success() {
        log::warn!("[WikidataCast] HTTP {} for {imdb_id} ({prop})", resp.status());
        return Vec::new();
    }
    let parsed = match resp.json::<WikidataCastResponse>().await {
        Ok(p) => p,
        Err(err) => {
            log::warn!("[WikidataCast] JSON parse error for {imdb_id} ({prop}): {err}");
            return Vec::new();
        }
    };
    parse_wikidata_cast_json(&parsed, lead_names)
}

async fn enrich_cast_from_wikidata(client: &Client, item: &mut MediaItem, lead_names: &[String]) {
    let Some(clean_imdb) = sanitize_imdb_id(&item.imdb_id) else {
        return;
    };
    let mut cast = query_wikidata_cast_prop(client, &clean_imdb, "P161", lead_names).await;
    if cast.is_empty() && item.is_anime {
        cast = query_wikidata_cast_prop(client, &clean_imdb, "P725", lead_names).await;
    }
    if !cast.is_empty() {
        item.cast = cast;
    }
}

// ============================================================================
// Optional OMDb Enricher
// ============================================================================

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct OmdbResponse {
    #[serde(default)]
    response: String,
    #[serde(default)]
    plot: String,
    #[serde(default)]
    genre: String,
    #[serde(default)]
    runtime: String,
    #[serde(default)]
    actors: String,
    #[serde(rename = "imdbRating", default)]
    imdb_rating: String,
    #[serde(default)]
    metascore: String,
    #[serde(default)]
    ratings: Vec<OmdbRating>,
    #[serde(default)]
    poster: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct OmdbRating {
    source: String,
    value: String,
}

async fn enrich_from_omdb(client: &Client, api_key: &str, item: &mut MediaItem) {
    let url = format!(
        "https://www.omdbapi.com/?i={}&apikey={}&plot=full",
        url_encode_component(&item.imdb_id),
        url_encode_component(api_key),
    );
    let Ok(omdb) = get_json_with_retry::<OmdbResponse>(client, &url, 1).await else {
        return;
    };
    if !omdb.response.eq_ignore_ascii_case("True") {
        return;
    }
    if (item.overview.is_empty() || item.overview.starts_with("Starring:"))
        && omdb.plot != "N/A"
        && !omdb.plot.is_empty()
    {
        item.overview = omdb.plot;
    }
    if item.genres.is_empty() && omdb.genre != "N/A" {
        item.genres = omdb
            .genre
            .split(',')
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty())
            .collect();
    }
    if item.runtime <= 0
        && let Some(num) = omdb.runtime.split_whitespace().next()
        && let Ok(mins) = num.parse::<i64>()
    {
        item.runtime = mins;
    }
    if item.imdb_rating <= 0.0
        && let Ok(r) = omdb.imdb_rating.parse::<f64>()
    {
        item.imdb_rating = r;
    }
    if omdb.metascore != "N/A" && !omdb.metascore.is_empty() {
        item.metacritic_rating = format!("{}/100", omdb.metascore);
    }
    if let Some(rt) = omdb
        .ratings
        .into_iter()
        .find(|r| r.source.eq_ignore_ascii_case("Rotten Tomatoes"))
    {
        item.rotten_tomatoes_rating = rt.value;
    }
    if item.poster_path.is_empty() && omdb.poster != "N/A" && omdb.poster.starts_with("http") {
        item.poster_path = omdb.poster;
    }
    if item.cast.is_empty() && omdb.actors != "N/A" && !omdb.actors.is_empty() {
        item.cast = omdb
            .actors
            .split(',')
            .map(|name| CastMember {
                name: name.trim().to_string(),
                character: String::new(),
                profile_path: String::new(),
                imdb_id: String::new(),
            })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_html_tags_cleans_tvmaze_summary() {
        let html = "<p>A <b>gripping</b> story &amp; mystery.</p>";
        assert_eq!(strip_html_tags(html), "A gripping story & mystery.");
    }

    #[test]
    fn fallback_providers_adapt_for_anime_vs_live_action() {
        let anime = MediaItem {
            title: "Frieren".into(),
            is_anime: true,
            ..Default::default()
        };
        let anime_prov = build_fallback_providers(&anime, "us");
        assert_eq!(anime_prov.region, "US");
        assert!(anime_prov.flatrate.iter().any(|p| p.provider_name == "Anikoto"));
        assert!(anime_prov.flatrate.iter().any(|p| p.provider_name == "AniWatch"));

        let movie = MediaItem {
            title: "Dune".into(),
            imdb_id: "tt15239678".into(),
            is_anime: false,
            ..Default::default()
        };
        let movie_prov = build_fallback_providers(&movie, "gb");
        assert!(movie_prov.flatrate.iter().any(|p| p.provider_name == "Net11"));
        assert!(movie_prov.flatrate.iter().any(|p| p.provider_name == "Vidbox"));
        assert!(movie_prov
            .flatrate
            .iter()
            .any(|p| p.provider_name == "IMDb" && p.link.contains("tt15239678")));
    }

    #[test]
    fn cinejoy_added_only_for_movies_and_web_series_and_deduplicates() {
        let movie = MediaItem {
            title: "Inception".into(),
            media_type: "movie".into(),
            is_anime: false,
            ..Default::default()
        };
        let mut movie_prov = build_fallback_providers(&movie, "us");
        let movie_cj = movie_prov
            .flatrate
            .iter()
            .find(|p| p.provider_name == "Cinejoy")
            .expect("Movie should include Cinejoy");
        assert_eq!(movie_cj.provider_type, "Web Stream");
        assert_eq!(movie_cj.link, "https://cinejoy.pk/");

        let series = MediaItem {
            title: "The Mentalist".into(),
            media_type: "tv".into(),
            is_anime: false,
            ..Default::default()
        };
        let series_prov = build_fallback_providers(&series, "us");
        let series_cj = series_prov
            .flatrate
            .iter()
            .find(|p| p.provider_name == "Cinejoy")
            .expect("Web Series should include Cinejoy");
        assert_eq!(series_cj.provider_type, "Web Stream");
        assert_eq!(series_cj.link, "https://cinejoy.pk/");

        for media_type in ["tv", "movie"] {
            let anime = MediaItem {
                title: "Frieren".into(),
                media_type: media_type.into(),
                is_anime: true,
                ..Default::default()
            };
            let anime_prov = build_fallback_providers(&anime, "us");
            assert!(
                !anime_prov.flatrate.iter().any(|p| p.provider_name == "Cinejoy"),
                "Anime ({media_type}) must not include Cinejoy"
            );
        }

        // Merging fallback providers twice must not duplicate Cinejoy
        let extra = build_fallback_providers(&movie, "us");
        for link in extra.flatrate {
            if !movie_prov
                .flatrate
                .iter()
                .any(|p| p.provider_name == link.provider_name)
            {
                movie_prov.flatrate.push(link);
            }
        }
        assert_eq!(
            movie_prov
                .flatrate
                .iter()
                .filter(|p| p.provider_name == "Cinejoy")
                .count(),
            1
        );
    }

    #[test]
    fn rank_and_filter_search_results_prioritizes_prefix_and_drops_fuzzy_noise() {
        let items = vec![
            MediaItem {
                title: "The Body".into(),
                media_type: "movie".into(),
                release_year: "2001".into(),
                ..Default::default()
            },
            MediaItem {
                title: "The Odd Couple".into(),
                media_type: "tv".into(),
                release_year: "1970".into(),
                ..Default::default()
            },
            MediaItem {
                title: "The Body Farm".into(),
                media_type: "tv".into(),
                release_year: "2011".into(),
                ..Default::default()
            },
            MediaItem {
                title: "The Odyssey".into(),
                media_type: "movie".into(),
                release_year: "2026".into(),
                poster_path: "https://example.com/odyssey.jpg".into(),
                imdb_rating: 8.1,
                ..Default::default()
            },
            MediaItem {
                title: "The Odyssey".into(),
                media_type: "movie".into(),
                release_year: "2026".into(),
                poster_path: String::new(),
                ..Default::default()
            },
        ];

        let ranked = rank_and_filter_search_results("the ody", items);
        assert_eq!(ranked.len(), 1, "noisy hits and blank duplicate must be filtered out");
        assert_eq!(ranked[0].title, "The Odyssey");
        assert_eq!(ranked[0].poster_path, "https://example.com/odyssey.jpg");

        // Fallback retains fuzzy matches ONLY when zero strong prefix/word-prefix matches exist
        let only_fuzzy = vec![MediaItem {
            title: "The Body".into(),
            media_type: "movie".into(),
            ..Default::default()
        }];
        let fallback = rank_and_filter_search_results("the ody", only_fuzzy);
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].title, "The Body");
    }

    #[test]
    fn http_client_builds_with_webpki_roots() {
        assert!(!webpki_roots::TLS_SERVER_ROOTS.is_empty());
        let _client = build_http_client();
    }

    #[test]
    fn similar_genre_set_matches_scifi_variants_dedups_and_excludes_seed_and_completed() {
        use crate::models::{WatchStatus, compute_item_key};

        assert_eq!(
            MediaGenre::from_genres(&["Science Fiction".into(), "Adventure".into()]),
            Some(MediaGenre::SciFi)
        );
        assert_eq!(
            MediaGenre::from_genres(&["Sci-Fi & Fantasy".into(), "Drama".into()]),
            Some(MediaGenre::SciFi)
        );
        assert!(MediaGenre::SciFi.matches(&["Science Fiction".into()]));
        assert!(MediaGenre::SciFi.matches(&["Sci-Fi & Fantasy".into()]));

        let mut status_index = LibraryStatusIndex::default();
        // Mark "tt0133093" (The Matrix) as Completed -> must be excluded
        status_index.by_key.insert(
            compute_item_key(603, "movie", "tt0133093"),
            WatchStatus::Completed,
        );
        status_index
            .by_imdb
            .insert("tt0133093".into(), WatchStatus::Completed);

        // Seed item (Interstellar) -> must be excluded by exclude_imdb / exclude_tmdb
        let seed_item = MediaItem {
            tmdb_id: 157336,
            media_type: "movie".into(),
            title: "Interstellar".into(),
            imdb_id: "tt0816692".into(),
            imdb_rating: 8.7,
            genres: vec!["Science Fiction".into()],
            ..Default::default()
        };
        let completed_matrix = MediaItem {
            tmdb_id: 603,
            media_type: "movie".into(),
            title: "The Matrix".into(),
            imdb_id: "tt0133093".into(),
            imdb_rating: 8.7,
            genres: vec!["Science Fiction".into()],
            ..Default::default()
        };
        let tmdb_priority_arrival = MediaItem {
            tmdb_id: 329865,
            media_type: "movie".into(),
            title: "Arrival".into(),
            imdb_id: "tt2543164".into(),
            imdb_rating: 7.9,
            genres: vec!["Science Fiction".into()],
            ..Default::default()
        };
        let duplicate_arrival = MediaItem {
            tmdb_id: 0,
            media_type: "movie".into(),
            title: "Arrival (Dup)".into(),
            imdb_id: "tt2543164".into(),
            imdb_rating: 9.5,
            genres: vec!["Sci-Fi".into()],
            ..Default::default()
        };
        let series_severance = MediaItem {
            tmdb_id: 95396,
            media_type: "tv".into(),
            title: "Severance".into(),
            imdb_id: "tt11280740".into(),
            imdb_rating: 8.7,
            genres: vec!["Sci-Fi & Fantasy".into(), "Mystery".into()],
            ..Default::default()
        };
        let anime_steins = MediaItem {
            tmdb_id: 42509,
            media_type: "tv".into(),
            is_anime: true,
            title: "Steins;Gate".into(),
            imdb_id: "tt1910272".into(),
            imdb_rating: 8.8,
            genres: vec!["Sci-Fi".into(), "Thriller".into()],
            ..Default::default()
        };
        let non_scifi_comedy = MediaItem {
            tmdb_id: 120,
            media_type: "movie".into(),
            title: "Superbad".into(),
            imdb_id: "tt0829482".into(),
            imdb_rating: 7.6,
            genres: vec!["Comedy".into()],
            ..Default::default()
        };

        let tmdb_priority_anime = MediaItem {
            tmdb_id: 99999,
            media_type: "tv".into(),
            is_anime: true,
            title: "Anime Priority Leak".into(),
            imdb_id: "tt9999991".into(),
            imdb_rating: 9.2,
            genres: vec!["Sci-Fi".into()],
            ..Default::default()
        };

        let set = build_similar_genre_set(
            vec![tmdb_priority_arrival.clone(), tmdb_priority_anime],
            vec![
                seed_item,
                completed_matrix,
                duplicate_arrival,
                series_severance.clone(),
                anime_steins.clone(),
                non_scifi_comedy,
            ],
            MediaGenre::SciFi,
            false,
            "tt0816692",
            157336,
            &status_index,
            12,
        );

        // Non-anime seed: strictly excludes anime from both priority & generic pools
        assert_eq!(set.all.len(), 2);
        assert_eq!(set.all[0].title, "Arrival");
        assert_eq!(set.all[1].title, "Severance");
        assert!(set.all.iter().all(|i| !i.is_anime && i.category() != MediaCategory::Anime));

        // Grouped buckets match categories cleanly and anime bucket is empty
        assert_eq!(set.movies.len(), 1);
        assert_eq!(set.movies[0].title, "Arrival");
        assert_eq!(set.web_series.len(), 1);
        assert_eq!(set.web_series[0].title, "Severance");
        assert!(set.anime.is_empty());
    }

    #[test]
    fn similar_genre_set_anime_seed_returns_only_anime_including_anime_movies() {
        let status_index = LibraryStatusIndex::default();

        let priority_live_action = MediaItem {
            tmdb_id: 329865,
            media_type: "movie".into(),
            is_anime: false,
            title: "Arrival".into(),
            imdb_id: "tt2543164".into(),
            imdb_rating: 7.9,
            genres: vec!["Sci-Fi".into()],
            ..Default::default()
        };
        let priority_anime_movie = MediaItem {
            tmdb_id: 372058,
            media_type: "movie".into(),
            is_anime: true,
            title: "Your Name.".into(),
            imdb_id: "tt5311514".into(),
            imdb_rating: 8.4,
            genres: vec!["Sci-Fi".into(), "Animation".into()],
            ..Default::default()
        };
        let generic_web_series = MediaItem {
            tmdb_id: 95396,
            media_type: "tv".into(),
            is_anime: false,
            title: "Severance".into(),
            imdb_id: "tt11280740".into(),
            imdb_rating: 8.7,
            genres: vec!["Sci-Fi".into()],
            ..Default::default()
        };
        let generic_anime_series = MediaItem {
            tmdb_id: 42509,
            media_type: "tv".into(),
            is_anime: true,
            title: "Steins;Gate".into(),
            imdb_id: "tt1910272".into(),
            imdb_rating: 8.8,
            genres: vec!["Sci-Fi".into(), "Thriller".into()],
            ..Default::default()
        };

        let set = build_similar_genre_set(
            vec![priority_live_action, priority_anime_movie],
            vec![generic_web_series, generic_anime_series],
            MediaGenre::SciFi,
            true,
            "tt9999999",
            55555,
            &status_index,
            12,
        );

        assert!(set.movies.is_empty());
        assert!(set.web_series.is_empty());
        assert_eq!(set.all.len(), 2);
        assert_eq!(set.all[0].title, "Your Name.");
        assert_eq!(set.all[1].title, "Steins;Gate");
        assert_eq!(set.anime.len(), 2);
        assert!(set.all.iter().all(|i| i.is_anime || i.category() == MediaCategory::Anime));
        assert!(set.anime.iter().all(|i| i.is_anime || i.category() == MediaCategory::Anime));
    }

    #[test]
    fn infer_genres_recovers_dune_from_seed_and_updates_db_only_when_empty() {
        let db = Database::open_in_memory().unwrap();
        let settings = AppSettings::default();

        // Reverse lookup across keyless_genre_movie_seeds when genres are empty
        let mut dune = LibraryEntry {
            tmdb_id: 10015239678,
            media_type: "movie".into(),
            title: "Dune: Part Two".into(),
            imdb_id: "tt15239678".into(),
            genres: Vec::new(),
            date_updated: "2026-10-01T00:00:00Z".into(),
            ..Default::default()
        };
        db.upsert_library_entry(&mut dune).unwrap();
        let original_updated = dune.date_updated.clone();

        let inferred = infer_genres_from_local_sources(&dune, &db, &settings);
        assert_eq!(MediaGenre::from_genres(&inferred), Some(MediaGenre::SciFi));

        // Persist inferred genres only when DB row is empty; date_updated must not change
        assert!(
            db.update_entry_genres_if_empty(dune.tmdb_id, &dune.media_type, &dune.imdb_id, &inferred)
                .unwrap()
        );
        let reloaded = db.get_entry(dune.tmdb_id, "movie").unwrap().unwrap();
        assert_eq!(MediaGenre::from_genres(&reloaded.genres), Some(MediaGenre::SciFi));
        assert_eq!(reloaded.date_updated, original_updated);

        // Second call must NOT overwrite already populated genres
        assert!(
            !db.update_entry_genres_if_empty(
                dune.tmdb_id,
                &dune.media_type,
                &dune.imdb_id,
                &["Comedy".to_string()]
            )
            .unwrap()
        );
        let reloaded_again = db.get_entry(dune.tmdb_id, "movie").unwrap().unwrap();
        assert_eq!(reloaded_again.genres, reloaded.genres);

        // Also verify SQLite discover_cache match fallback works by IMDb ID
        let cached = vec![MediaItem {
            tmdb_id: 999,
            media_type: "tv".into(),
            title: "Cached Mystery".into(),
            imdb_id: "tt7777777".into(),
            genres: vec!["Mystery".into(), "Crime".into()],
            ..Default::default()
        }];
        db.set_discover_cache(
            "discover:WebSeries:All:p1:tmdb0",
            &serde_json::to_string(&cached).unwrap(),
        )
        .unwrap();
        let mystery_entry = LibraryEntry {
            tmdb_id: 999,
            media_type: "tv".into(),
            title: "Cached Mystery".into(),
            imdb_id: "tt7777777".into(),
            genres: Vec::new(),
            ..Default::default()
        };
        let from_cache = infer_genres_from_local_sources(&mystery_entry, &db, &settings);
        assert_eq!(from_cache, vec!["Mystery".to_string(), "Crime".to_string()]);
    }

    #[test]
    fn merge_interleaved_recommendations_dedups_excludes_watching_and_enforces_parity() {
        use crate::models::WatchStatus;

        let watching_a = LibraryEntry {
            tmdb_id: 10,
            media_type: "tv".into(),
            title: "The Mentalist".into(),
            imdb_id: "tt1196946".into(),
            status: WatchStatus::Watching,
            ..Default::default()
        };
        let watching_b = LibraryEntry {
            tmdb_id: 20,
            media_type: "movie".into(),
            title: "Dune: Part Two".into(),
            imdb_id: "tt15239678".into(),
            status: WatchStatus::Watching,
            ..Default::default()
        };
        let (exclude_keys, exclude_titles) =
            build_watching_exclusion_sets(&[watching_a.clone(), watching_b.clone()]);

        let mut status_index = LibraryStatusIndex::default();
        status_index.by_imdb.insert("tt9000001".into(), WatchStatus::Completed);

        let make = |tmdb: i64, mt: &str, anime: bool, title: &str, imdb: &str, rating: f64| {
            MediaItem {
                tmdb_id: tmdb,
                media_type: mt.into(),
                is_anime: anime,
                title: title.into(),
                imdb_id: imdb.into(),
                imdb_rating: rating,
                ..Default::default()
            }
        };

        let priority_per_seed = vec![
            vec![
                make(1, "tv", false, "Priority A1", "tt1000001", 8.0),
                make(2, "tv", true, "Priority Anime Leak", "tt1000002", 9.9),
                make(3, "tv", false, "Priority A2", "tt1000003", 7.9),
            ],
            vec![
                make(4, "tv", false, "Priority B1", "tt2000001", 8.1),
                make(10, "tv", false, "The Mentalist", "tt1196946", 8.2),
            ],
        ];
        let pools_per_genre = vec![
            vec![
                make(5, "movie", false, "Pool1 Low", "tt3000001", 7.5),
                make(6, "movie", false, "Pool1 High", "tt3000002", 9.0),
                make(7, "movie", false, "Completed Show", "tt9000001", 9.5),
            ],
            vec![
                make(8, "tv", false, "Pool2 Dup", "tt1000001", 9.8),
                make(9, "tv", false, "Pool2 Best", "tt4000001", 8.9),
                make(20, "movie", false, "Dune: Part Two", "tt15239678", 8.8),
                make(11, "tv", true, "Pool2 Anime Leak", "tt4000002", 9.2),
            ],
        ];

        let merged = merge_interleaved_recommendations(
            priority_per_seed,
            pools_per_genre,
            false,
            &exclude_keys,
            &exclude_titles,
            &status_index,
            18,
        );

        let titles: Vec<&str> = merged.iter().map(|i| i.title.as_str()).collect();
        // Priority round-robin (A1, B1, A2), then rating-sorted pool round-robin (Pool1 High, Pool2 Best, Pool1 Low)
        assert_eq!(
            titles,
            vec!["Priority A1", "Priority B1", "Priority A2", "Pool1 High", "Pool2 Best", "Pool1 Low"]
        );
        assert!(merged.iter().all(|i| !i.is_anime && i.category() != MediaCategory::Anime));
    }

    #[test]
    fn scifi_matches_hyphenated_tvmaze_and_backfills_cached_imdb_movies() {
        use crate::models::WatchStatus;

        assert!(MediaGenre::SciFi.matches(&["Science-Fiction".into()]));
        assert!(MediaGenre::SciFi.matches(&["Science Fiction".into()]));
        assert!(MediaGenre::SciFi.matches(&["Sci-Fi & Fantasy".into()]));

        let db = Database::open_in_memory().unwrap();
        let settings = AppSettings::default();
        let status_index = LibraryStatusIndex::default();

        let dune_watching = LibraryEntry {
            tmdb_id: 10015239678,
            media_type: "movie".into(),
            title: "Dune: Part Two".into(),
            imdb_id: "tt15239678".into(),
            status: WatchStatus::Watching,
            genres: Vec::new(),
            ..Default::default()
        };

        // Cached IMDb suggestion movies with EMPTY genres
        let cached_movies = vec![
            MediaItem {
                tmdb_id: 10015239678,
                media_type: "movie".into(),
                title: "Dune: Part Two".into(),
                imdb_id: "tt15239678".into(),
                genres: Vec::new(),
                ..Default::default()
            },
            MediaItem {
                tmdb_id: 1000816692,
                media_type: "movie".into(),
                title: "Interstellar".into(),
                imdb_id: "tt0816692".into(),
                genres: Vec::new(),
                ..Default::default()
            },
            MediaItem {
                tmdb_id: 1001375666,
                media_type: "movie".into(),
                title: "Inception".into(),
                imdb_id: "tt1375666".into(),
                genres: Vec::new(),
                ..Default::default()
            },
        ];

        let (genres, items) = build_cached_group_recommendations(
            &db,
            &settings,
            &status_index,
            MediaCategory::Movie,
            &[dune_watching.clone()],
            &[dune_watching],
            &cached_movies,
            18,
        );

        assert_eq!(genres, vec![MediaGenre::SciFi]);
        let titles: Vec<&str> = items.iter().map(|i| i.title.as_str()).collect();
        assert!(titles.contains(&"Interstellar"));
        assert!(titles.contains(&"Inception"));
        assert!(!titles.contains(&"Dune: Part Two"));
    }

    #[test]
    fn completed_titles_appear_in_search_preserve_identity_and_stay_hidden_in_discover() {
        use crate::models::WatchStatus;

        let dir = std::env::temp_dir().join("cinevault_completed_search_test");
        let _ = std::fs::remove_dir_all(&dir);
        let db = Database::open(&dir.join("test.db")).unwrap();

        let completed_series = LibraryEntry {
            tmdb_id: 66732,
            media_type: "tv".into(),
            title: "Stranger Things".into(),
            imdb_id: "tt4574334".into(),
            release_year: "2016".into(),
            poster_path: "https://img/st.jpg".into(),
            genres: vec!["Sci-Fi".into(), "Drama".into()],
            status: WatchStatus::Completed,
            ..Default::default()
        };
        let completed_movie = LibraryEntry {
            tmdb_id: 157336,
            media_type: "movie".into(),
            title: "Interstellar".into(),
            imdb_id: "tt0816692".into(),
            release_year: "2014".into(),
            poster_path: "https://img/inter.jpg".into(),
            genres: vec!["Sci-Fi".into()],
            status: WatchStatus::Completed,
            ..Default::default()
        };
        let completed_anime = LibraryEntry {
            tmdb_id: 0,
            media_type: "tv".into(),
            title: "Death Note".into(),
            imdb_id: String::new(),
            release_year: "2006".into(),
            poster_path: "https://img/dn.jpg".into(),
            genres: vec!["Animation".into(), "Mystery".into()],
            is_anime: true,
            status: WatchStatus::Completed,
            ..Default::default()
        };
        let library = vec![
            completed_series.clone(),
            completed_movie.clone(),
            completed_anime.clone(),
        ];
        for e in &library {
            let mut copy = e.clone();
            db.upsert_library_entry(&mut copy).unwrap();
        }
        let status_index = db.build_status_index().unwrap();

        // 1. Local instant search returns Completed Movie, Web Series, and Anime by name/prefix
        let st_local = search_local_instant("stranger", &[], &library);
        assert!(st_local.iter().any(|i| i.title == "Stranger Things"));
        let mv_local = search_local_instant("interstel", &[], &library);
        assert!(mv_local.iter().any(|i| i.title == "Interstellar"));
        let an_local = search_local_instant("death n", &[], &library);
        assert!(an_local.iter().any(|i| i.title == "Death Note"));

        // 2. Deduplication with a richer remote hit preserves imdb_id / real tmdb_id
        let remote_stranger = MediaItem {
            tmdb_id: 200000001, // synthetic remote id
            media_type: "tv".into(),
            title: "Stranger Things".into(),
            imdb_id: String::new(),
            release_year: "2016".into(),
            poster_path: "https://img/st_hd.jpg".into(),
            overview: "A richer remote overview that wins richness comparison.".into(),
            imdb_rating: 8.7,
            popularity: 95.0,
            ..Default::default()
        };
        let merged = rank_and_filter_search_results(
            "stranger things",
            vec![completed_series.to_media_item(), remote_stranger],
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].title, "Stranger Things");
        assert_eq!(merged[0].imdb_id, "tt4574334");
        assert_eq!(merged[0].tmdb_id, 66732);
        assert_eq!(
            status_index.status_for(merged[0].tmdb_id, &merged[0].media_type, &merged[0].imdb_id),
            Some(WatchStatus::Completed)
        );
        assert_eq!(merged[0].category(), MediaCategory::WebSeries);

        // 3. Keyless/synthetic completed entry resolves via status_for_item title/year fallback
        let remote_death_note = MediaItem {
            tmdb_id: 999999999,
            media_type: "tv".into(),
            title: "Death Note".into(),
            imdb_id: String::new(),
            release_year: "2006".into(),
            is_anime: true,
            ..Default::default()
        };
        assert_eq!(
            status_index.status_for_item(&remote_death_note),
            Some(WatchStatus::Completed)
        );

        // 4. Discover / similar-genre set still hides Completed titles
        let sim = build_similar_genre_set(
            vec![completed_series.to_media_item()],
            Vec::new(),
            MediaGenre::SciFi,
            false,
            "",
            0,
            &status_index,
            10,
        );
        assert!(sim.all.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_starring_names_parses_dedups_and_ignores_prose() {
        assert_eq!(
            extract_starring_names(
                "Starring: Matthew McConaughey, Anne Hathaway, Matthew McConaughey,  "
            ),
            vec!["Matthew McConaughey", "Anne Hathaway"]
        );
        assert!(extract_starring_names("A team of explorers travel through a wormhole.").is_empty());
        assert!(extract_starring_names("").is_empty());
    }

    #[test]
    fn dedup_cast_members_keeps_richest_duplicate() {
        let out = dedup_cast_members(vec![
            CastMember {
                name: "Anne Hathaway".into(),
                character: String::new(),
                profile_path: String::new(),
                imdb_id: String::new(),
            },
            CastMember {
                name: "anne hathaway".into(),
                character: "Amelia Brand".into(),
                profile_path: "http://example.com/anne.jpg".into(),
                imdb_id: "nm0004266".into(),
            },
            CastMember {
                name: "   ".into(),
                character: "Ghost".into(),
                profile_path: String::new(),
                imdb_id: String::new(),
            },
        ]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "Anne Hathaway");
        assert_eq!(out[0].character, "Amelia Brand");
        assert_eq!(out[0].profile_path, "https://example.com/anne.jpg");
        assert_eq!(out[0].imdb_id, "nm0004266");
    }

    #[test]
    fn prioritize_cast_by_names_puts_leads_first_preserving_rest() {
        let mut cast = vec![
            CastMember { name: "Actor D".into(), ..Default::default() },
            CastMember { name: "Jessica Chastain".into(), ..Default::default() },
            CastMember { name: "Actor E".into(), ..Default::default() },
            CastMember { name: "Matthew McConaughey".into(), ..Default::default() },
        ];
        prioritize_cast_by_names(
            &mut cast,
            &["Matthew McConaughey".into(), "Jessica Chastain".into()],
        );
        let names: Vec<&str> = cast.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Matthew McConaughey", "Jessica Chastain", "Actor D", "Actor E"]
        );
    }

    #[test]
    fn wikidata_cast_parser_skips_qids_drops_svg_and_rewrites_filepath() {
        let json = r#"{
            "results": {
                "bindings": [
                    {
                        "actorLabel": { "value": "Q12345" },
                        "charLabel": { "value": "John Brand" }
                    },
                    {
                        "actorLabel": { "value": "Anne Hathaway" },
                        "charLabel": { "value": "Amelia Brand" },
                        "image": { "value": "http://commons.wikimedia.org/wiki/Special:FilePath/Anne.jpg" },
                        "actorImdbId": { "value": "nm0004266" }
                    },
                    {
                        "actorLabel": { "value": "Matt Damon" },
                        "roleName": { "value": "Dr. Mann" },
                        "charLabel": { "value": "Q9999" },
                        "image": { "value": "http://commons.wikimedia.org/wiki/Special:FilePath/Logo.svg" },
                        "actorImdbId": { "value": "tt0816692" }
                    }
                ]
            }
        }"#;
        let resp: WikidataCastResponse = serde_json::from_str(json).unwrap();
        let cast = parse_wikidata_cast_json(&resp, &[]);
        assert_eq!(cast.len(), 2);
        assert_eq!(cast[0].name, "Anne Hathaway");
        assert_eq!(cast[0].character, "Amelia Brand");
        assert_eq!(cast[0].imdb_id, "nm0004266");
        assert_eq!(
            cast[0].profile_path,
            "https://commons.wikimedia.org/wiki/Special:FilePath/Anne.jpg?width=200"
        );
        assert_eq!(cast[1].name, "Matt Damon");
        assert_eq!(cast[1].character, "Dr. Mann");
        assert!(cast[1].imdb_id.is_empty());
        assert!(cast[1].profile_path.is_empty());
    }

    #[test]
    fn anilist_characters_parser_maps_roles_and_falls_back_to_medium() {
        let json = r#"{
            "edges": [
                {
                    "role": "SUPPORTING",
                    "node": {
                        "name": { "full": "Misa Amane" },
                        "image": { "large": null, "medium": "http://img.anilist.co/misa_m.jpg" }
                    }
                },
                {
                    "role": "MAIN",
                    "node": {
                        "name": { "full": "Light Yagami" },
                        "image": { "large": "https://img.anilist.co/light_l.jpg", "medium": "https://img.anilist.co/light_m.jpg" }
                    }
                }
            ]
        }"#;
        let conn: AniListCharacterConnection = serde_json::from_str(json).unwrap();
        let cast = parse_anilist_characters(Some(conn));
        assert_eq!(cast.len(), 2);
        assert_eq!(cast[0].name, "Light Yagami");
        assert_eq!(cast[0].character, "Main");
        assert_eq!(cast[0].profile_path, "https://img.anilist.co/light_l.jpg");
        assert_eq!(cast[1].name, "Misa Amane");
        assert_eq!(cast[1].character, "Supporting");
        assert_eq!(cast[1].profile_path, "https://img.anilist.co/misa_m.jpg");
    }

    #[test]
    fn http_to_https_upgrade_is_idempotent() {
        assert_eq!(
            upgrade_http_to_https("http://static.tvmaze.com/uploads/images/medium_portrait/1.jpg"),
            "https://static.tvmaze.com/uploads/images/medium_portrait/1.jpg"
        );
        assert_eq!(
            upgrade_http_to_https("https://static.tvmaze.com/uploads/images/medium_portrait/1.jpg"),
            "https://static.tvmaze.com/uploads/images/medium_portrait/1.jpg"
        );
        assert_eq!(upgrade_http_to_https(""), "");
    }

    #[test]
    fn cinejoy_slug_and_year_extraction_match_live_urls() {
        assert_eq!(slugify_cinejoy_title("Extraction"), "extraction");
        assert_eq!(
            slugify_cinejoy_title("Spider-Man: Across the Spider-Verse"),
            "spider-man-across-the-spider-verse"
        );
        assert_eq!(
            slugify_cinejoy_title("The Lord of the Rings: The Rings of Power"),
            "the-lord-of-the-rings-the-rings-of-power"
        );
        assert_eq!(slugify_cinejoy_title("12 12 12"), "12-12-12");
        assert_eq!(
            slugify_cinejoy_title("Chor Nikal Ke Bhaga 2"),
            "chor-nikal-ke-bhaga-2"
        );
        assert_eq!(slugify_cinejoy_title("Schindler's List"), "schindlers-list");
        assert_eq!(
            slugify_cinejoy_title("Schindler\u{2019}s List"),
            "schindlers-list"
        );
        assert_eq!(extract_four_digit_year("2020-04-24"), Some("2020"));
        assert_eq!(extract_four_digit_year("2026"), Some("2026"));
        assert_eq!(extract_four_digit_year("TBA"), None);
        assert_eq!(extract_four_digit_year(""), None);
    }

    #[test]
    fn cinejoy_url_builder_handles_real_synthetic_series_and_fallbacks() {
        let extraction = MediaItem {
            tmdb_id: 545609,
            media_type: "movie".into(),
            title: "Extraction".into(),
            release_year: "2020-04-24".into(),
            ..Default::default()
        };
        assert_eq!(
            build_cinejoy_url(&extraction, Some(545609)),
            "https://cinejoy.pk/movie/545609-extraction-2020"
        );

        let synthetic_extraction = MediaItem {
            tmdb_id: 100545609,
            media_type: "movie".into(),
            title: "Extraction".into(),
            release_year: "2020".into(),
            ..Default::default()
        };
        assert_eq!(
            build_cinejoy_url(&synthetic_extraction, Some(545609)),
            "https://cinejoy.pk/movie/545609-extraction-2020"
        );
        // Never leak synthetic ID when real_tmdb_id is unknown
        assert_eq!(
            build_cinejoy_url(&synthetic_extraction, None),
            "https://cinejoy.pk/"
        );
        // Stored item.tmdb_id remains synthetic and untouched
        assert_eq!(synthetic_extraction.tmdb_id, 100545609);

        let raised = MediaItem {
            tmdb_id: 100999999,
            media_type: "tv".into(),
            title: "Raised by Wolves".into(),
            release_year: "2020".into(),
            ..Default::default()
        };
        assert_eq!(
            build_cinejoy_url(&raised, Some(85723)),
            "https://cinejoy.pk/series/85723-raised-by-wolves-2020"
        );

        let missing_year = MediaItem {
            tmdb_id: 545609,
            media_type: "movie".into(),
            title: "Extraction".into(),
            release_year: String::new(),
            ..Default::default()
        };
        assert_eq!(
            build_cinejoy_url(&missing_year, Some(545609)),
            "https://cinejoy.pk/"
        );
    }

    #[test]
    fn fallback_providers_update_only_cinejoy_link() {
        let movie = MediaItem {
            tmdb_id: 100545609,
            media_type: "movie".into(),
            title: "Extraction".into(),
            release_year: "2020".into(),
            imdb_id: "tt8936646".into(),
            ..Default::default()
        };
        let prov = build_fallback_providers_with_tmdb_id(&movie, "us", Some(545609));
        let find_link = |name: &str| {
            prov.flatrate
                .iter()
                .find(|p| p.provider_name == name)
                .map(|p| p.link.as_str())
                .unwrap()
        };
        assert_eq!(find_link("Net11"), "https://netmirror.app/?s=Extraction");
        assert_eq!(find_link("Vidbox"), "https://vidbox.to/search?q=Extraction");
        assert_eq!(
            find_link("Cinejoy"),
            "https://cinejoy.pk/movie/545609-extraction-2020"
        );
        assert_eq!(find_link("IMDb"), "https://www.imdb.com/title/tt8936646/");
        assert_eq!(
            find_link("Rotten Tomatoes"),
            "https://www.rottentomatoes.com/search?search=Extraction"
        );

        let anime = MediaItem {
            tmdb_id: 100001,
            media_type: "tv".into(),
            is_anime: true,
            title: "Frieren".into(),
            release_year: "2023".into(),
            ..Default::default()
        };
        let anime_prov = build_fallback_providers_with_tmdb_id(&anime, "us", Some(209867));
        assert!(
            anime_prov
                .flatrate
                .iter()
                .any(|p| p.provider_name == "Anikoto" && p.link == "https://anikoto.to/filter?keyword=Frieren")
        );
        assert!(
            anime_prov
                .flatrate
                .iter()
                .any(|p| p.provider_name == "AniWatch" && p.link == "https://aniwatchtv.to/search?keyword=Frieren")
        );
        assert!(!anime_prov.flatrate.iter().any(|p| p.provider_name == "Cinejoy"));
    }

    #[test]
    fn wikidata_tmdb_id_parser_handles_movie_tv_and_invalid_ids() {
        let multi_row_json: serde_json::Value = serde_json::from_str(
            r#"{
                "results": {
                    "bindings": [
                        {
                            "article": { "value": "https://en.wikipedia.org/wiki/Extraction_(2020_film)" }
                        },
                        {
                            "tmdb_movie_id": { "type": "literal", "value": "545609" },
                            "tmdb_tv_id": { "type": "literal", "value": "85723" }
                        }
                    ]
                }
            }"#,
        )
        .unwrap();
        assert_eq!(parse_wikidata_tmdb_id(&multi_row_json, "movie"), Some(545609));
        assert_eq!(parse_wikidata_tmdb_id(&multi_row_json, "tv"), Some(85723));

        let num_json: serde_json::Value = serde_json::from_str(
            r#"{
                "results": {
                    "bindings": [
                        { "tmdb_movie_id": { "value": 545609 } }
                    ]
                }
            }"#,
        )
        .unwrap();
        assert_eq!(parse_wikidata_tmdb_id(&num_json, "movie"), Some(545609));

        let bad_json: serde_json::Value = serde_json::from_str(
            r#"{
                "results": {
                    "bindings": [
                        {
                            "tmdb_movie_id": { "value": "100545609" },
                            "tmdb_tv_id": { "value": "0" }
                        },
                        {
                            "tmdb_movie_id": { "value": "-42" },
                            "tmdb_tv_id": { "value": "not-a-number" }
                        }
                    ]
                }
            }"#,
        )
        .unwrap();
        assert_eq!(parse_wikidata_tmdb_id(&bad_json, "movie"), None);
        assert_eq!(parse_wikidata_tmdb_id(&bad_json, "tv"), None);
    }

    #[test]
    fn extraction_zero_tmdb_id_and_merge_preserve_resolved_tmdb_id() {
        let mut item = MediaItem {
            tmdb_id: 0,
            media_type: "movie".into(),
            title: "Extraction".into(),
            imdb_id: "tt8936646".into(),
            release_year: "2020".into(),
            resolved_tmdb_id: Some(545609),
            ..Default::default()
        };
        assert_eq!(
            build_cinejoy_url(&item, item.resolved_tmdb_id),
            "https://cinejoy.pk/movie/545609-extraction-2020"
        );
        assert_eq!(item.tmdb_id, 0);

        // Merging an incoming item with resolved_tmdb_id = None must not erase Some(545609)
        let incoming = MediaItem {
            tmdb_id: 0,
            media_type: "movie".into(),
            title: "Extraction".into(),
            imdb_id: "tt8936646".into(),
            release_year: "2020".into(),
            resolved_tmdb_id: None,
            ..Default::default()
        };
        merge_media_item_fields(&mut item, &incoming);
        assert_eq!(item.resolved_tmdb_id, Some(545609));

        // hero_backdrop_url must not be cleared when merged with None
        item.hero_backdrop_url =
            Some("https://images.metahub.space/background/medium/tt8936646/img".into());
        merge_media_item_fields(&mut item, &incoming);
        assert_eq!(
            item.hero_backdrop_url.as_deref(),
            Some("https://images.metahub.space/background/medium/tt8936646/img")
        );

        // apply_resolved_cinejoy_url updates ONLY Cinejoy
        let mut prov = build_fallback_providers(&item, "us");
        assert_eq!(
            prov.flatrate
                .iter()
                .find(|p| p.provider_name == "Cinejoy")
                .unwrap()
                .link,
            "https://cinejoy.pk/movie/545609-extraction-2020"
        );
        assert_eq!(
            prov.flatrate
                .iter()
                .find(|p| p.provider_name == "Net11")
                .unwrap()
                .link,
            "https://netmirror.app/?s=Extraction"
        );
        item.resolved_tmdb_id = Some(545609);
        apply_resolved_cinejoy_url(&mut prov, &item);
        assert_eq!(
            prov.flatrate
                .iter()
                .find(|p| p.provider_name == "Cinejoy")
                .unwrap()
                .link,
            "https://cinejoy.pk/movie/545609-extraction-2020"
        );
        assert_eq!(
            prov.flatrate
                .iter()
                .find(|p| p.provider_name == "Vidbox")
                .unwrap()
                .link,
            "https://vidbox.to/search?q=Extraction"
        );
    }

    #[test]
    fn fallback_providers_place_cinejoy_first_for_movies_and_series() {
        let movie = MediaItem {
            tmdb_id: 100545609,
            media_type: "movie".into(),
            title: "Extraction".into(),
            release_year: "2020".into(),
            resolved_tmdb_id: Some(545609),
            ..Default::default()
        };
        let movie_prov = build_fallback_providers(&movie, "us");
        let movie_names: Vec<&str> = movie_prov
            .flatrate
            .iter()
            .take(3)
            .map(|p| p.provider_name.as_str())
            .collect();
        assert_eq!(movie_names, vec!["Cinejoy", "Net11", "Vidbox"]);
        assert_eq!(
            movie_prov.flatrate[0].link,
            "https://cinejoy.pk/movie/545609-extraction-2020"
        );

        let series = MediaItem {
            tmdb_id: 10085723,
            media_type: "tv".into(),
            title: "Raised by Wolves".into(),
            release_year: "2020".into(),
            resolved_tmdb_id: Some(85723),
            ..Default::default()
        };
        let series_prov = build_fallback_providers(&series, "us");
        let series_names: Vec<&str> = series_prov
            .flatrate
            .iter()
            .take(3)
            .map(|p| p.provider_name.as_str())
            .collect();
        assert_eq!(series_names, vec!["Cinejoy", "Net11", "Vidbox"]);
        assert_eq!(
            series_prov.flatrate[0].link,
            "https://cinejoy.pk/series/85723-raised-by-wolves-2020"
        );

        let anime = MediaItem {
            title: "Frieren".into(),
            media_type: "tv".into(),
            is_anime: true,
            ..Default::default()
        };
        let anime_prov = build_fallback_providers(&anime, "us");
        let anime_names: Vec<&str> = anime_prov
            .flatrate
            .iter()
            .take(2)
            .map(|p| p.provider_name.as_str())
            .collect();
        assert_eq!(anime_names, vec!["Anikoto", "AniWatch"]);
        assert!(!anime_prov.flatrate.iter().any(|p| p.provider_name == "Cinejoy"));
    }
}
