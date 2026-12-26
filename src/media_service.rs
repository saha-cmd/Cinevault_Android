use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::config::AppSettings;
use crate::db::{Database, LibraryStatusIndex};
use crate::google_drive::url_encode_component;
use crate::imdb;
use crate::models::{
    CastMember, MediaCategory, MediaGenre, MediaItem, SimilarGenreSet, WatchProvider,
    WatchProvidersResult, detect_is_anime,
};
use crate::tmdb;

const DISCOVER_CACHE_TTL_SECS: i64 = 30 * 60;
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
            ("tt0245429", "Spirited Away"),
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
            let Ok(mut results) = imdb::search_suggestions(&client, Some(&db), title).await else {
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
pub fn build_similar_genre_set(
    priority_items: Vec<MediaItem>,
    generic_items: Vec<MediaItem>,
    genre: MediaGenre,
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
        if is_excluded(&item) {
            continue;
        }
        if genre != MediaGenre::All && !item.genres.is_empty() && !genre.matches(&item.genres) {
            continue;
        }
        if seen.insert(dedup_key(&item)) {
            ordered.push(item);
        }
    }

    // 2. Generic pool filtered by `MediaGenre::matches` and sorted by rating descending
    let mut generic_filtered: Vec<MediaItem> = generic_items
        .into_iter()
        .filter_map(|mut item| {
            item.ensure_stable_id();
            if is_excluded(&item) {
                return None;
            }
            if genre != MediaGenre::All && !genre.matches(&item.genres) {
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
pub async fn fetch_similar_by_genre(
    client: &Client,
    db: &Database,
    settings: &AppSettings,
    status_index: &LibraryStatusIndex,
    genre: MediaGenre,
    exclude_imdb: &str,
    exclude_tmdb: i64,
    seed_media_type: &str,
    limit: usize,
) -> Result<SimilarGenreSet, String> {
    let tmdb_key = settings.tmdb_api_key.trim();
    let priority_fut = async {
        if !tmdb_key.is_empty() && exclude_tmdb > 0 && exclude_tmdb < 100_000_000 {
            match tmdb::fetch_tmdb_recommendations(client, tmdb_key, exclude_tmdb, seed_media_type)
                .await
            {
                Ok(items) => items,
                Err(err) => {
                    log::warn!("[TMDB] Recommendations failed: {err}");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        }
    };

    // Gather any already-cached Discover pools from SQLite first
    let mut cached_pool = Vec::new();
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

    // Fetch keyless genre pools concurrently across IMDb movies, TVMaze series, and Jikan/AniList anime
    let movies_fut = fetch_keyless_genre_movies(client, db, genre);
    let tvmaze_page_fut = fetch_tvmaze_shows_page(client, db, 1);
    let tvmaze_search_fut = async {
        if genre != MediaGenre::All {
            search_tvmaze(client, db, genre.label()).await
        } else {
            Vec::new()
        }
    };
    let anime_fut = async {
        match fetch_jikan_top_anime(client, 1, genre).await {
            Ok(v) if !v.is_empty() => v,
            _ => fetch_anilist_trending(client, 1).await.unwrap_or_default(),
        }
    };

    let (priority_items, genre_movies, tv_page, tv_search, anime_items) = tokio::join!(
        priority_fut,
        movies_fut,
        tvmaze_page_fut,
        tvmaze_search_fut,
        anime_fut
    );

    let mut generic_pool = cached_pool;
    generic_pool.extend(genre_movies);
    if let Ok(tv_list) = tv_page {
        generic_pool.extend(tv_list);
    }
    generic_pool.extend(tv_search);
    generic_pool.extend(anime_items);

    for item in &mut generic_pool {
        item.ensure_stable_id();
        if item.imdb_rating <= 0.0
            && !item.imdb_id.is_empty()
            && let Ok(Some((avg, _))) = db.get_imdb_rating(&item.imdb_id)
        {
            item.imdb_rating = avg;
        }
    }

    Ok(build_similar_genre_set(
        priority_items,
        generic_pool,
        genre,
        exclude_imdb,
        exclude_tmdb,
        status_index,
        limit,
    ))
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

/// Enrich full details + cast + trailer + regional/keyless watch providers for a selected item.
pub async fn fetch_full_details(
    client: &Client,
    db: &Database,
    settings: &AppSettings,
    seed: &MediaItem,
) -> (MediaItem, WatchProvidersResult) {
    let mut item = seed.clone();
    item.ensure_stable_id();
    let mut providers = build_fallback_providers(&item, &settings.streaming_region);

    // 1. Optional TMDB enrichment when API key is configured and ID is a real TMDB ID (< 100M)
    if !settings.tmdb_api_key.trim().is_empty()
        && item.tmdb_id > 0
        && item.tmdb_id < 100_000_000
        && let Ok(Some((tmdb_item, tmdb_providers))) = tmdb::fetch_tmdb_details(
            client,
            settings.tmdb_api_key.trim(),
            item.tmdb_id,
            &item.media_type,
            &settings.streaming_region,
        )
        .await
    {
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
    // 4. Keyless TV series enrichment (TVMaze episodes/runtimes/cast)
    else if item.media_type.eq_ignore_ascii_case("tv") {
        enrich_from_tvmaze(client, &mut item).await;
    }

    // 5. Keyless Wikidata (P345) + Wikipedia synopsis & runtime fallback
    if (item.overview.is_empty()
        || item.overview.starts_with("Starring:")
        || item.runtime <= 0)
        && !item.imdb_id.is_empty()
    {
        enrich_from_wikidata_wikipedia(client, &mut item).await;
    }

    // 6. Optional OMDb enrichment (RT / Metacritic / plot / IMDb rating)
    if !settings.omdb_api_key.trim().is_empty() && !item.imdb_id.is_empty() {
        enrich_from_omdb(client, settings.omdb_api_key.trim(), &mut item).await;
    }

    // 7. Keyless YouTube trailer fallback link if no direct video was returned
    if item.trailer_url.is_empty() && !item.title.is_empty() {
        let q = format!("{} {} official trailer", item.title, item.release_year);
        item.trailer_url = format!(
            "https://www.youtube.com/results?search_query={}",
            url_encode_component(q.trim())
        );
    }

    // Refresh fallback provider links in case imdb_id or category was updated during enrichment
    let extra_links = build_fallback_providers(&item, &settings.streaming_region);
    for link in extra_links.flatrate {
        if !providers
            .flatrate
            .iter()
            .any(|p| p.provider_name == link.provider_name)
        {
            providers.flatrate.push(link);
        }
    }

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
}

pub fn build_fallback_providers(item: &MediaItem, region: &str) -> WatchProvidersResult {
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
    character: TvMazeCharacter,
}

#[derive(Debug, Deserialize)]
struct TvMazePerson {
    name: String,
    image: Option<TvMazeImage>,
}

#[derive(Debug, Deserialize)]
struct TvMazeCharacter {
    name: String,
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
                "https://api.tvmaze.com/singlesearch/shows?q={}&embed=episodes",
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
    let full_show = if base_show.embedded.is_none() {
        let full_url = format!("https://api.tvmaze.com/shows/{show_id}?embed=episodes");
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
            item.cast = entries
                .into_iter()
                .take(14)
                .map(|c| CastMember {
                    name: c.person.name,
                    character: c.character.name,
                    profile_path: c
                        .person
                        .image
                        .and_then(|i| i.medium.or(i.original))
                        .unwrap_or_default(),
                })
                .collect();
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
        search_jikan_anime(client, &item.title)
            .await
            .into_iter()
            .next()
            .and_then(|a| a.jikan_id)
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
            if let Ok(chars) =
                get_json_with_retry::<JikanCharactersResponse>(client, &chars_url, 1).await
            {
                item.cast = chars
                    .data
                    .into_iter()
                    .take(12)
                    .map(|c| CastMember {
                        name: c.character.name,
                        character: c.role,
                        profile_path: c
                            .character
                            .images
                            .and_then(|i| i.jpg)
                            .and_then(|j| j.image_url)
                            .unwrap_or_default(),
                    })
                    .collect();
            }
        }
    }

    // AniList GraphQL fallback if overview or backdrop is still empty
    if item.overview.is_empty() && !item.title.is_empty() {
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

#[derive(Debug, Deserialize)]
struct WikidataSparqlResponse {
    results: WikidataResults,
}

#[derive(Debug, Deserialize)]
struct WikidataResults {
    #[serde(default)]
    bindings: Vec<WikidataBinding>,
}

#[derive(Debug, Deserialize)]
struct WikidataBinding {
    article: Option<WikidataValue>,
    runtime: Option<WikidataValue>,
}

#[derive(Debug, Deserialize)]
struct WikidataValue {
    value: String,
}

#[derive(Debug, Deserialize)]
struct WikipediaSummary {
    #[serde(default)]
    extract: String,
    #[serde(default)]
    description: String,
}

async fn enrich_from_wikidata_wikipedia(client: &Client, item: &mut MediaItem) {
    let sparql = format!(
        "SELECT ?article ?runtime WHERE {{ \
         ?item wdt:P345 \"{}\" . \
         OPTIONAL {{ ?item wdt:P2047 ?runtime . }} \
         OPTIONAL {{ ?article schema:about ?item ; schema:isPartOf <https://en.wikipedia.org/> . }} \
         }} LIMIT 1",
        item.imdb_id
    );
    let url = format!(
        "https://query.wikidata.org/sparql?format=json&query={}",
        url_encode_component(&sparql)
    );
    log::info!("[Wikidata] GET {url}");
    let resp = match client
        .get(&url)
        .header("Accept", "application/sparql-results+json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            log::warn!("[Wikidata] Request failed for {url}: {err}");
            return;
        }
    };
    if !resp.status().is_success() {
        log::warn!("[Wikidata] HTTP {} for {url}", resp.status());
        return;
    }
    let parsed = match resp.json::<WikidataSparqlResponse>().await {
        Ok(p) => p,
        Err(err) => {
            log::warn!("[Wikidata] JSON parse error for {url}: {err}");
            return;
        }
    };
    let Some(binding) = parsed.results.bindings.into_iter().next() else {
        return;
    };

    if item.runtime <= 0
        && let Some(rt) = binding.runtime
        && let Ok(mins) = rt.value.parse::<f64>()
    {
        item.runtime = mins.round() as i64;
    }

    if let Some(article) = binding.article
        && let Some(wiki_slug) = article.value.rsplit('/').next()
    {
        let summary_url = format!("https://en.wikipedia.org/api/rest_v1/page/summary/{wiki_slug}");
        if let Ok(sum) = get_json_with_retry::<WikipediaSummary>(client, &summary_url, 1).await {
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

        let set = build_similar_genre_set(
            vec![tmdb_priority_arrival.clone()],
            vec![
                seed_item,
                completed_matrix,
                duplicate_arrival,
                series_severance.clone(),
                anime_steins.clone(),
                non_scifi_comedy,
            ],
            MediaGenre::SciFi,
            "tt0816692",
            157336,
            &status_index,
            12,
        );

        // Priority TMDB match stays first, followed by rating-sorted generic matches
        assert_eq!(set.all.len(), 3);
        assert_eq!(set.all[0].title, "Arrival");
        assert_eq!(set.all[1].title, "Steins;Gate");
        assert_eq!(set.all[2].title, "Severance");

        // Grouped buckets match categories cleanly
        assert_eq!(set.movies.len(), 1);
        assert_eq!(set.movies[0].title, "Arrival");
        assert_eq!(set.web_series.len(), 1);
        assert_eq!(set.web_series[0].title, "Severance");
        assert_eq!(set.anime.len(), 1);
        assert_eq!(set.anime[0].title, "Steins;Gate");
    }
}
