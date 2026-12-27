use std::collections::HashMap;

use reqwest::Client;
use serde::Deserialize;

use crate::models::{
    CastMember, MediaCategory, MediaGenre, MediaItem, WatchProvider, WatchProvidersResult,
    detect_is_anime,
};

const TMDB_BASE: &str = "https://api.themoviedb.org/3";
const TMDB_IMG_POSTER: &str = "https://image.tmdb.org/t/p/w500";
const TMDB_IMG_BACKDROP: &str = "https://image.tmdb.org/t/p/w1280";
const TMDB_IMG_PROFILE: &str = "https://image.tmdb.org/t/p/w185";

pub fn tmdb_poster_url(path: &str) -> String {
    if path.starts_with("http") || path.is_empty() {
        path.to_string()
    } else {
        format!("{TMDB_IMG_POSTER}{path}")
    }
}

pub fn tmdb_backdrop_url(path: &str) -> String {
    if path.starts_with("http") || path.is_empty() {
        path.to_string()
    } else {
        format!("{TMDB_IMG_BACKDROP}{path}")
    }
}

pub fn tmdb_profile_url(path: &str) -> String {
    if path.starts_with("http") || path.is_empty() {
        path.to_string()
    } else {
        format!("{TMDB_IMG_PROFILE}{path}")
    }
}

fn tmdb_genre_name(id: u32) -> Option<&'static str> {
    match id {
        28 => Some("Action"),
        12 => Some("Adventure"),
        16 => Some("Animation"),
        35 => Some("Comedy"),
        80 => Some("Crime"),
        99 => Some("Documentary"),
        18 => Some("Drama"),
        10751 => Some("Family"),
        14 => Some("Fantasy"),
        36 => Some("History"),
        27 => Some("Horror"),
        10402 => Some("Music"),
        9648 => Some("Mystery"),
        10749 => Some("Romance"),
        878 => Some("Sci-Fi"),
        53 => Some("Thriller"),
        10752 => Some("War"),
        37 => Some("Western"),
        10759 => Some("Action & Adventure"),
        10765 => Some("Sci-Fi & Fantasy"),
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
struct TmdbPageResponse {
    #[serde(default)]
    results: Vec<TmdbListItem>,
}

#[derive(Debug, Deserialize)]
struct TmdbListItem {
    id: i64,
    #[serde(default)]
    media_type: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    original_title: Option<String>,
    #[serde(default)]
    original_name: Option<String>,
    #[serde(default)]
    overview: String,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    vote_average: f64,
    #[serde(default)]
    popularity: f64,
    #[serde(default)]
    genre_ids: Vec<u32>,
    #[serde(default)]
    original_language: String,
    #[serde(default)]
    origin_country: Vec<String>,
}

impl TmdbListItem {
    fn into_media_item(self, forced_media_type: Option<&str>) -> Option<MediaItem> {
        let mt = if !self.media_type.is_empty() {
            self.media_type.clone()
        } else {
            forced_media_type.unwrap_or("movie").to_string()
        };
        if mt == "person" {
            return None;
        }
        let title = self.title.or(self.name)?;
        let original_title = self
            .original_title
            .or(self.original_name)
            .unwrap_or_default();
        let release_year = self
            .release_date
            .or(self.first_air_date)
            .unwrap_or_default()
            .chars()
            .take(4)
            .collect();
        let genres: Vec<String> = self
            .genre_ids
            .iter()
            .filter_map(|id| tmdb_genre_name(*id).map(str::to_string))
            .collect();
        let is_anime = detect_is_anime(
            false,
            &genres,
            &self.genre_ids,
            &self.origin_country,
            &self.original_language,
        );

        Some(MediaItem {
            tmdb_id: self.id,
            media_type: mt,
            is_anime,
            title,
            original_title,
            overview: self.overview,
            release_year,
            poster_path: tmdb_poster_url(self.poster_path.as_deref().unwrap_or("")),
            backdrop_path: tmdb_backdrop_url(self.backdrop_path.as_deref().unwrap_or("")),
            tmdb_rating: self.vote_average,
            genres,
            popularity: self.popularity,
            original_language: self.original_language,
            origin_countries: self.origin_country,
            ..Default::default()
        })
    }
}

#[derive(Debug, Deserialize)]
struct TmdbDetailsResponse {
    id: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    original_title: Option<String>,
    #[serde(default)]
    original_name: Option<String>,
    #[serde(default)]
    tagline: String,
    #[serde(default)]
    overview: String,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    first_air_date: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
    #[serde(default)]
    vote_average: f64,
    #[serde(default)]
    popularity: f64,
    #[serde(default)]
    genres: Vec<TmdbNamedEntity>,
    #[serde(default)]
    runtime: Option<i64>,
    #[serde(default)]
    episode_run_time: Vec<i64>,
    #[serde(default)]
    number_of_seasons: Option<i64>,
    #[serde(default)]
    number_of_episodes: Option<i64>,
    #[serde(default)]
    seasons: Vec<TmdbSeasonSummary>,
    #[serde(default)]
    original_language: String,
    #[serde(default)]
    origin_country: Vec<String>,
    #[serde(default)]
    production_countries: Vec<TmdbCountry>,
    #[serde(default)]
    external_ids: Option<TmdbExternalIds>,
    #[serde(default)]
    credits: Option<TmdbCredits>,
    #[serde(default)]
    videos: Option<TmdbVideos>,
    #[serde(rename = "watch/providers", default)]
    watch_providers: Option<TmdbWatchProvidersWrap>,
}

#[derive(Debug, Deserialize)]
struct TmdbNamedEntity {
    id: u32,
    name: String,
}

#[derive(Debug, Deserialize)]
struct TmdbCountry {
    iso_3166_1: String,
}

#[derive(Debug, Deserialize)]
struct TmdbSeasonSummary {
    season_number: i64,
    episode_count: i64,
}

#[derive(Debug, Deserialize)]
struct TmdbExternalIds {
    imdb_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TmdbCredits {
    #[serde(default)]
    cast: Vec<TmdbCast>,
}

#[derive(Debug, Deserialize)]
struct TmdbCast {
    name: String,
    #[serde(default)]
    character: String,
    profile_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TmdbVideos {
    #[serde(default)]
    results: Vec<TmdbVideo>,
}

#[derive(Debug, Deserialize)]
struct TmdbVideo {
    key: String,
    site: String,
    #[serde(rename = "type")]
    video_type: String,
}

#[derive(Debug, Deserialize)]
struct TmdbWatchProvidersWrap {
    #[serde(default)]
    results: HashMap<String, TmdbRegionProviders>,
}

#[derive(Debug, Deserialize)]
struct TmdbRegionProviders {
    #[serde(default)]
    link: String,
    #[serde(default)]
    flatrate: Vec<TmdbProviderEntry>,
    #[serde(default)]
    rent: Vec<TmdbProviderEntry>,
    #[serde(default)]
    buy: Vec<TmdbProviderEntry>,
}

#[derive(Debug, Deserialize)]
struct TmdbProviderEntry {
    provider_name: String,
    #[serde(default)]
    logo_path: String,
}

/// Discover trending/filtered items using a user-supplied TMDB API key.
pub async fn discover_tmdb(
    client: &Client,
    api_key: &str,
    category: MediaCategory,
    genre: MediaGenre,
    page: u32,
) -> Result<Vec<MediaItem>, reqwest::Error> {
    let page_str = page.max(1).to_string();
    let genre_str = genre.tmdb_id().map(|id| id.to_string());

    let (url, forced_type, extra_params): (String, Option<&str>, Vec<(&str, String)>) = match category {
        MediaCategory::All => {
            if let Some(gid) = genre_str {
                (
                    format!("{TMDB_BASE}/discover/movie"),
                    Some("movie"),
                    vec![("with_genres", gid), ("sort_by", "popularity.desc".into())],
                )
            } else {
                (
                    format!("{TMDB_BASE}/trending/all/week"),
                    None,
                    vec![],
                )
            }
        }
        MediaCategory::Movie => {
            let mut extra = vec![("sort_by", "popularity.desc".to_string())];
            if let Some(gid) = genre_str {
                extra.push(("with_genres", gid));
            }
            (format!("{TMDB_BASE}/discover/movie"), Some("movie"), extra)
        }
        MediaCategory::WebSeries => {
            let mut extra = vec![("sort_by", "popularity.desc".to_string())];
            if let Some(gid) = genre_str {
                extra.push(("with_genres", gid));
            }
            (format!("{TMDB_BASE}/discover/tv"), Some("tv"), extra)
        }
        MediaCategory::Anime => {
            let mut gids = vec!["16".to_string()];
            if let Some(gid) = genre_str
                && gid != "16"
            {
                gids.push(gid);
            }
            (
                format!("{TMDB_BASE}/discover/tv"),
                Some("tv"),
                vec![
                    ("with_genres", gids.join(",")),
                    ("with_original_language", "ja".into()),
                    ("sort_by", "popularity.desc".into()),
                ],
            )
        }
    };

    let mut req = client
        .get(&url)
        .query(&[("api_key", api_key), ("page", page_str.as_str())]);
    for (k, v) in &extra_params {
        req = req.query(&[(k, v.as_str())]);
    }

    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Ok(Vec::new());
    }
    let body: TmdbPageResponse = resp.json().await?;
    Ok(body
        .results
        .into_iter()
        .filter_map(|item| item.into_media_item(forced_type))
        .collect())
}

/// Multi-search using user's TMDB API key.
pub async fn search_tmdb(
    client: &Client,
    api_key: &str,
    query: &str,
) -> Result<Vec<MediaItem>, reqwest::Error> {
    let resp = client
        .get(format!("{TMDB_BASE}/search/multi"))
        .query(&[("api_key", api_key), ("query", query)])
        .send()
        .await?;
    if !resp.status().is_success() {
        return Ok(Vec::new());
    }
    let body: TmdbPageResponse = resp.json().await?;
    Ok(body
        .results
        .into_iter()
        .filter_map(|item| item.into_media_item(None))
        .collect())
}

/// Fetch TMDB `/recommendations` (falling back to `/similar`) for a seed item.
pub async fn fetch_tmdb_recommendations(
    client: &Client,
    api_key: &str,
    tmdb_id: i64,
    media_type: &str,
) -> Result<Vec<MediaItem>, reqwest::Error> {
    let mt = if media_type.eq_ignore_ascii_case("tv") {
        "tv"
    } else {
        "movie"
    };
    for endpoint in ["recommendations", "similar"] {
        let resp = client
            .get(format!("{TMDB_BASE}/{mt}/{tmdb_id}/{endpoint}"))
            .query(&[("api_key", api_key), ("page", "1")])
            .send()
            .await?;
        if !resp.status().is_success() {
            continue;
        }
        let body: TmdbPageResponse = resp.json().await?;
        let items: Vec<MediaItem> = body
            .results
            .into_iter()
            .filter_map(|item| item.into_media_item(Some(mt)))
            .collect();
        if !items.is_empty() {
            return Ok(items);
        }
    }
    Ok(Vec::new())
}

/// Fetch full TMDB details + credits + videos + external IDs + regional watch providers.
pub async fn fetch_tmdb_details(
    client: &Client,
    api_key: &str,
    tmdb_id: i64,
    media_type: &str,
    region: &str,
) -> Result<Option<(MediaItem, WatchProvidersResult)>, reqwest::Error> {
    let mt = if media_type.eq_ignore_ascii_case("tv") {
        "tv"
    } else {
        "movie"
    };
    let resp = client
        .get(format!("{TMDB_BASE}/{mt}/{tmdb_id}"))
        .query(&[
            ("api_key", api_key),
            (
                "append_to_response",
                "credits,videos,external_ids,watch/providers",
            ),
        ])
        .send()
        .await?;
    if !resp.status().is_success() {
        return Ok(None);
    }

    let det: TmdbDetailsResponse = resp.json().await?;
    let genre_ids: Vec<u32> = det.genres.iter().map(|g| g.id).collect();
    let genres: Vec<String> = det.genres.iter().map(|g| g.name.clone()).collect();
    let mut countries = det.origin_country.clone();
    for c in &det.production_countries {
        countries.push(c.iso_3166_1.clone());
    }
    let is_anime = detect_is_anime(false, &genres, &genre_ids, &countries, &det.original_language);

    let season_episode_counts: Vec<i64> = det
        .seasons
        .iter()
        .filter(|s| s.season_number > 0)
        .map(|s| s.episode_count)
        .collect();

    let runtime = det
        .runtime
        .or_else(|| det.episode_run_time.first().copied())
        .unwrap_or(0);

    let imdb_id = det
        .external_ids
        .and_then(|e| e.imdb_id)
        .unwrap_or_default();

    let trailer_url = det
        .videos
        .and_then(|v| {
            v.results
                .into_iter()
                .find(|vid| {
                    vid.site.eq_ignore_ascii_case("YouTube")
                        && vid.video_type.eq_ignore_ascii_case("Trailer")
                })
                .map(|vid| format!("https://www.youtube.com/watch?v={}", vid.key))
        })
        .unwrap_or_default();

    let cast = det
        .credits
        .map(|c| {
            c.cast
                .into_iter()
                .take(16)
                .map(|m| CastMember {
                    name: m.name,
                    character: m.character,
                    profile_path: tmdb_profile_url(m.profile_path.as_deref().unwrap_or("")),
                    imdb_id: String::new(),
                })
                .collect()
        })
        .unwrap_or_default();

    let reg_upper = region.trim().to_uppercase();
    let mut providers = WatchProvidersResult {
        region: reg_upper.clone(),
        ..Default::default()
    };
    if let Some(wrap) = det.watch_providers
        && let Some(reg_data) = wrap.results.get(&reg_upper).or_else(|| wrap.results.get("US"))
    {
        providers.tmdb_link = reg_data.link.clone();
        providers.flatrate = reg_data
            .flatrate
            .iter()
            .map(|p| WatchProvider {
                provider_name: p.provider_name.clone(),
                logo_path: tmdb_profile_url(&p.logo_path),
                provider_type: "Stream".to_string(),
                link: reg_data.link.clone(),
            })
            .collect();
        providers.rent = reg_data
            .rent
            .iter()
            .map(|p| WatchProvider {
                provider_name: p.provider_name.clone(),
                logo_path: tmdb_profile_url(&p.logo_path),
                provider_type: "Rent".to_string(),
                link: reg_data.link.clone(),
            })
            .collect();
        providers.buy = reg_data
            .buy
            .iter()
            .map(|p| WatchProvider {
                provider_name: p.provider_name.clone(),
                logo_path: tmdb_profile_url(&p.logo_path),
                provider_type: "Buy".to_string(),
                link: reg_data.link.clone(),
            })
            .collect();
    }

    let item = MediaItem {
        tmdb_id: det.id,
        media_type: mt.to_string(),
        is_anime,
        title: det.title.or(det.name).unwrap_or_default(),
        original_title: det.original_title.or(det.original_name).unwrap_or_default(),
        tagline: det.tagline,
        overview: det.overview,
        release_year: det
            .release_date
            .or(det.first_air_date)
            .unwrap_or_default()
            .chars()
            .take(4)
            .collect(),
        poster_path: tmdb_poster_url(det.poster_path.as_deref().unwrap_or("")),
        backdrop_path: tmdb_backdrop_url(det.backdrop_path.as_deref().unwrap_or("")),
        tmdb_rating: det.vote_average,
        imdb_id,
        genres,
        runtime,
        total_seasons: det.number_of_seasons.unwrap_or(season_episode_counts.len() as i64),
        total_episodes: det.number_of_episodes.unwrap_or(0),
        season_episode_counts,
        trailer_url,
        cast,
        popularity: det.popularity,
        original_language: det.original_language,
        origin_countries: countries,
        ..Default::default()
    };

    Ok(Some((item, providers)))
}
