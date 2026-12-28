use std::path::PathBuf;

use chrono::{DateTime, NaiveDateTime, SecondsFormat, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::updater::UpdateRelease;

/// User tracking status for a library entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WatchStatus {
    Watching,
    Completed,
    #[default]
    WatchLater,
    OnHold,
    Dropped,
}

impl WatchStatus {
    pub const ALL: [WatchStatus; 5] = [
        WatchStatus::Watching,
        WatchStatus::Completed,
        WatchStatus::WatchLater,
        WatchStatus::OnHold,
        WatchStatus::Dropped,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            WatchStatus::Watching => "Watching",
            WatchStatus::Completed => "Completed",
            WatchStatus::WatchLater => "Watch Later",
            WatchStatus::OnHold => "On Hold",
            WatchStatus::Dropped => "Dropped",
        }
    }

    /// Normalize status strings, mapping legacy `"Plan to Watch"` / `"plantowatch"` to `WatchLater`.
    pub fn from_str_normalized(raw: &str) -> Self {
        let compact: String = raw
            .trim()
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
            .flat_map(|c| c.to_lowercase())
            .collect();

        match compact.as_str() {
            "watching" | "currentlywatching" => WatchStatus::Watching,
            "completed" | "finished" | "watched" => WatchStatus::Completed,
            "watchlater" | "plantowatch" | "plan" | "towatch" => WatchStatus::WatchLater,
            "onhold" | "paused" | "hold" => WatchStatus::OnHold,
            "dropped" | "abandoned" => WatchStatus::Dropped,
            _ => WatchStatus::WatchLater,
        }
    }
}

impl std::fmt::Display for WatchStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for WatchStatus {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for WatchStatus {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Self::from_str_normalized(&s))
    }
}

/// Top-level media category tabs in Discover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum MediaCategory {
    #[default]
    All,
    Movie,
    WebSeries,
    Anime,
}

impl MediaCategory {
    pub const ALL: [MediaCategory; 4] = [
        MediaCategory::All,
        MediaCategory::Movie,
        MediaCategory::WebSeries,
        MediaCategory::Anime,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MediaCategory::All => "All",
            MediaCategory::Movie => "Movies",
            MediaCategory::WebSeries => "Web Series",
            MediaCategory::Anime => "Anime",
        }
    }

    pub fn badge_label(self) -> &'static str {
        match self {
            MediaCategory::All => "All",
            MediaCategory::Movie => "Movie",
            MediaCategory::WebSeries => "Web Series",
            MediaCategory::Anime => "Anime",
        }
    }

    pub fn from_item(media_type: &str, is_anime: bool) -> Self {
        if is_anime || media_type.eq_ignore_ascii_case("anime") {
            MediaCategory::Anime
        } else if media_type.eq_ignore_ascii_case("movie") {
            MediaCategory::Movie
        } else {
            MediaCategory::WebSeries
        }
    }
}

/// 13 genre filters displayed as horizontal chips in Discover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum MediaGenre {
    #[default]
    All,
    Action,
    Adventure,
    Animation,
    Comedy,
    Crime,
    Drama,
    Fantasy,
    Horror,
    Mystery,
    Romance,
    SciFi,
    Thriller,
}

impl MediaGenre {
    pub const ALL: [MediaGenre; 13] = [
        MediaGenre::All,
        MediaGenre::Action,
        MediaGenre::Adventure,
        MediaGenre::Animation,
        MediaGenre::Comedy,
        MediaGenre::SciFi,
        MediaGenre::Thriller,
        MediaGenre::Crime,
        MediaGenre::Drama,
        MediaGenre::Fantasy,
        MediaGenre::Horror,
        MediaGenre::Mystery,
        MediaGenre::Romance,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MediaGenre::All => "All Genres",
            MediaGenre::Action => "Action",
            MediaGenre::Adventure => "Adventure",
            MediaGenre::Animation => "Animation",
            MediaGenre::Comedy => "Comedy",
            MediaGenre::Crime => "Crime",
            MediaGenre::Drama => "Drama",
            MediaGenre::Fantasy => "Fantasy",
            MediaGenre::Horror => "Horror",
            MediaGenre::Mystery => "Mystery",
            MediaGenre::Romance => "Romance",
            MediaGenre::SciFi => "Sci-Fi",
            MediaGenre::Thriller => "Thriller",
        }
    }

    pub fn tmdb_id(self) -> Option<u32> {
        match self {
            MediaGenre::All => None,
            MediaGenre::Action => Some(28),
            MediaGenre::Adventure => Some(12),
            MediaGenre::Animation => Some(16),
            MediaGenre::Comedy => Some(35),
            MediaGenre::Crime => Some(80),
            MediaGenre::Drama => Some(18),
            MediaGenre::Fantasy => Some(14),
            MediaGenre::Horror => Some(27),
            MediaGenre::Mystery => Some(9648),
            MediaGenre::Romance => Some(10749),
            MediaGenre::SciFi => Some(878),
            MediaGenre::Thriller => Some(53),
        }
    }

    /// Check if a list of genre strings matches this filter.
    pub fn matches_genres(self, genres: &[String]) -> bool {
        if self == MediaGenre::All {
            return true;
        }
        let target = self.label().to_lowercase();
        genres.iter().any(|g| {
            let gl = g.to_lowercase();
            if self == MediaGenre::SciFi {
                gl.contains("sci-fi")
                    || gl.contains("science fiction")
                    || gl.contains("science-fiction")
                    || gl.contains("scifi")
                    || gl.contains("sci fi")
            } else if self == MediaGenre::Action {
                gl.contains("action")
            } else if self == MediaGenre::Adventure {
                gl.contains("adventure")
            } else {
                gl.contains(&target)
            }
        })
    }

    /// Alias for `matches_genres` matching a title's genre list.
    pub fn matches(self, genres: &[String]) -> bool {
        self.matches_genres(genres)
    }

    /// Extract the first recognized non-`All` `MediaGenre` from a title's `genres` list.
    pub fn from_genres(genres: &[String]) -> Option<MediaGenre> {
        for raw in genres {
            let single = [raw.clone()];
            for &candidate in MediaGenre::ALL.iter().skip(1) {
                if candidate.matches(&single) {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

/// Smart Anime Detection:
/// Classify as Anime when sourced from Jikan/AniList OR when genres contain `"Animation"`
/// (or TMDB genre ID `16`) AND origin/production country is `"JP"` or original language is `"ja"`.
pub fn detect_is_anime(
    from_anime_source: bool,
    genres: &[String],
    genre_ids: &[u32],
    origin_countries: &[String],
    original_language: &str,
) -> bool {
    if from_anime_source {
        return true;
    }
    let has_animation = genre_ids.contains(&16)
        || genres
            .iter()
            .any(|g| g.trim().eq_ignore_ascii_case("Animation"));
    if !has_animation {
        return false;
    }
    let is_jp = origin_countries
        .iter()
        .any(|c| c.trim().eq_ignore_ascii_case("JP") || c.trim().eq_ignore_ascii_case("Japan"));
    let is_ja = original_language.trim().eq_ignore_ascii_case("ja");
    is_jp || is_ja
}

/// Format a UTC `DateTime` into canonical ISO-8601 string.
pub fn format_timestamp(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Current UTC timestamp formatted as ISO-8601 string.
pub fn now_timestamp() -> String {
    format_timestamp(Utc::now())
}

/// Parse an ISO-8601 / RFC3339 timestamp into `DateTime<Utc>`.
pub fn parse_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc));
        }
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
        && let Some(naive) = date.and_hms_opt(0, 0, 0)
    {
        return Some(DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc));
    }
    None
}

/// Format seconds into `MM:SS` or `HH:MM:SS`.
pub fn format_duration_seconds(total_secs: i64) -> String {
    let secs = total_secs.max(0);
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    let rem = secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{rem:02}")
    } else {
        format!("{mins:02}:{rem:02}")
    }
}

/// Parse `MM:SS` or `HH:MM:SS` or integer seconds into `i64`.
pub fn parse_duration_seconds(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    if let Ok(plain) = trimmed.parse::<i64>() {
        return Some(plain.max(0));
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    match parts.as_slice() {
        [mm, ss] => {
            let m = mm.trim().parse::<i64>().ok()?;
            let s = ss.trim().parse::<i64>().ok()?;
            if m < 0 || !(0..60).contains(&s) {
                return None;
            }
            Some(m * 60 + s)
        }
        [hh, mm, ss] => {
            let h = hh.trim().parse::<i64>().ok()?;
            let m = mm.trim().parse::<i64>().ok()?;
            let s = ss.trim().parse::<i64>().ok()?;
            if h < 0 || !(0..60).contains(&m) || !(0..60).contains(&s) {
                return None;
            }
            Some(h * 3600 + m * 60 + s)
        }
        _ => None,
    }
}

/// True only for real upstream TMDB numeric IDs (excludes 0, negatives, and synthetic >= 100M IDs).
pub fn is_real_tmdb_id(tmdb_id: i64) -> bool {
    tmdb_id > 0 && tmdb_id < 100_000_000
}

/// Normalize media type string to lowercase `"tv"` or `"movie"`.
pub fn normalize_media_type(media_type: &str) -> String {
    if media_type.trim().eq_ignore_ascii_case("tv") {
        "tv".to_string()
    } else {
        "movie".to_string()
    }
}

/// Canonical cross-platform key matching Desktop CineVault:
/// 1. `imdb:{lower_imdb}` when non-empty
/// 2. `tmdb:{media_type}:{tmdb_id}` for real positive TMDB IDs (< 100_000_000)
/// 3. `title:{media_type}:{norm_title}:{year}` fallback for keyless/synthetic items
pub fn compute_canonical_item_key(
    tmdb_id: i64,
    media_type: &str,
    imdb_id: &str,
    title: &str,
    release_year: &str,
) -> String {
    let trimmed_imdb = imdb_id.trim();
    if !trimmed_imdb.is_empty() {
        return format!("imdb:{}", trimmed_imdb.to_ascii_lowercase());
    }
    let mt = normalize_media_type(media_type);
    if is_real_tmdb_id(tmdb_id) {
        return format!("tmdb:{mt}:{tmdb_id}");
    }
    format!(
        "title:{mt}:{}:{}",
        title.trim().to_lowercase(),
        release_year.trim()
    )
}

/// Deterministic key for tombstones and cross-source matching.
pub fn compute_item_key(tmdb_id: i64, media_type: &str, imdb_id: &str) -> String {
    compute_canonical_item_key(tmdb_id, media_type, imdb_id, "", "")
}

/// Validate that an IMDb person identifier matches `nm` followed by one or more ASCII digits.
pub fn is_valid_imdb_name_id(id: &str) -> bool {
    let trimmed = id.trim();
    trimmed.len() >= 3
        && trimmed.starts_with("nm")
        && trimmed[2..].bytes().all(|b| b.is_ascii_digit())
}

/// Cast member displayed in the Details horizontal strip.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CastMember {
    pub name: String,
    pub character: String,
    pub profile_path: String,
    #[serde(default)]
    pub imdb_id: String,
}

/// Streaming / rent / buy provider item.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WatchProvider {
    pub provider_name: String,
    pub logo_path: String,
    pub provider_type: String,
    pub link: String,
}

/// Regional watch providers + fallback links for a title.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WatchProvidersResult {
    pub region: String,
    pub tmdb_link: String,
    pub flatrate: Vec<WatchProvider>,
    pub rent: Vec<WatchProvider>,
    pub buy: Vec<WatchProvider>,
}

/// Rich metadata item discovered from IMDb / TVMaze / Jikan / AniList / Wikidata / OMDb / TMDB.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MediaItem {
    pub tmdb_id: i64,
    pub media_type: String,
    pub is_anime: bool,
    pub title: String,
    pub original_title: String,
    pub tagline: String,
    pub overview: String,
    pub release_year: String,
    pub poster_path: String,
    pub backdrop_path: String,
    pub tmdb_rating: f64,
    pub imdb_id: String,
    pub imdb_rating: f64,
    pub rotten_tomatoes_rating: String,
    pub metacritic_rating: String,
    pub genres: Vec<String>,
    pub runtime: i64,
    pub total_seasons: i64,
    pub total_episodes: i64,
    pub season_episode_counts: Vec<i64>,
    pub season_episode_runtimes: Vec<Vec<i64>>,
    pub trailer_url: String,
    pub cast: Vec<CastMember>,
    pub popularity: f64,
    pub original_language: String,
    pub origin_countries: Vec<String>,
    pub jikan_id: Option<i64>,
    pub anilist_id: Option<i64>,
    /// Transient real TMDB ID resolved for external links (e.g. Cinejoy).
    /// Never persisted to SQLite or ExportEnvelope v2, and never mutates `tmdb_id`.
    #[serde(default, skip)]
    pub resolved_tmdb_id: Option<i64>,
    /// Transient clean 16:9 hero backdrop URL resolved for the Details banner.
    /// Never persisted to SQLite or ExportEnvelope v2.
    #[serde(default, skip)]
    pub hero_backdrop_url: Option<String>,
}

impl MediaItem {
    pub fn category(&self) -> MediaCategory {
        MediaCategory::from_item(&self.media_type, self.is_anime)
    }

    pub fn display_rating(&self) -> f64 {
        if self.imdb_rating > 0.0 {
            self.imdb_rating
        } else {
            self.tmdb_rating
        }
    }

    /// Generate a deterministic synthetic `tmdb_id` when an item originates from keyless IMDb/Jikan/TVMaze without TMDB.
    pub fn ensure_stable_id(&mut self) {
        if self.tmdb_id != 0 {
            return;
        }
        if !self.imdb_id.trim().is_empty() {
            let digits: String = self.imdb_id.chars().filter(|c| c.is_ascii_digit()).collect();
            if let Ok(num) = digits.parse::<i64>()
                && num > 0
            {
                // Offset by 100_000_000 so keyless IMDb IDs never collide with real TMDB IDs.
                self.tmdb_id = 100_000_000 + num;
                return;
            }
        }
        if let Some(jikan) = self.jikan_id
            && jikan > 0
        {
            self.tmdb_id = 200_000_000 + jikan;
            return;
        }
        if let Some(anilist) = self.anilist_id
            && anilist > 0
        {
            self.tmdb_id = 300_000_000 + anilist;
            return;
        }
        // Fallback deterministic FNV-1a hash of title + year + media_type
        let mut hash: u64 = 0xcbf29ce484222325;
        for b in format!("{}:{}:{}", self.media_type, self.title, self.release_year).bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        self.tmdb_id = 400_000_000 + (hash % 500_000_000) as i64;
    }

    /// Convert to a `LibraryEntry` with the provided `WatchStatus`.
    pub fn to_library_entry(&self, status: WatchStatus) -> LibraryEntry {
        let mut copy = self.clone();
        copy.ensure_stable_id();
        let now = now_timestamp();
        let media_type = if copy.media_type.is_empty() {
            if copy.is_anime {
                "tv".to_string()
            } else {
                "movie".to_string()
            }
        } else {
            copy.media_type.clone()
        };

        let mut entry = LibraryEntry {
            id: 0,
            tmdb_id: copy.tmdb_id,
            media_type,
            is_anime: copy.is_anime,
            title: copy.title,
            original_title: copy.original_title,
            tagline: copy.tagline,
            overview: copy.overview,
            release_year: copy.release_year,
            poster_path: copy.poster_path,
            backdrop_path: copy.backdrop_path,
            tmdb_rating: copy.tmdb_rating,
            imdb_id: copy.imdb_id,
            imdb_rating: copy.imdb_rating,
            genres: copy.genres,
            runtime: copy.runtime,
            total_seasons: copy.total_seasons,
            total_episodes: copy.total_episodes,
            season_episode_counts: copy.season_episode_counts,
            season_episode_runtimes: copy.season_episode_runtimes,
            status,
            personal_rating: 0,
            personal_notes: String::new(),
            current_season: 1,
            current_episode: if status == WatchStatus::Watching { 1 } else { 0 },
            paused_at_seconds: 0,
            date_added: now.clone(),
            date_updated: now,
            extra: serde_json::Map::new(),
        };
        entry.clamp_progress();
        entry
    }
}

/// Persisted user library record matching the canonical SQLite `library` table and `ExportEnvelope` v2.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LibraryEntry {
    pub id: i64,
    pub tmdb_id: i64,
    pub media_type: String,
    pub is_anime: bool,
    pub title: String,
    pub original_title: String,
    pub tagline: String,
    pub overview: String,
    pub release_year: String,
    pub poster_path: String,
    pub backdrop_path: String,
    pub tmdb_rating: f64,
    pub imdb_id: String,
    pub imdb_rating: f64,
    pub genres: Vec<String>,
    pub runtime: i64,
    pub total_seasons: i64,
    pub total_episodes: i64,
    pub season_episode_counts: Vec<i64>,
    pub season_episode_runtimes: Vec<Vec<i64>>,
    pub status: WatchStatus,
    pub personal_rating: i64,
    pub personal_notes: String,
    pub current_season: i64,
    pub current_episode: i64,
    pub paused_at_seconds: i64,
    pub date_added: String,
    pub date_updated: String,
    /// Unknown Desktop/future fields (e.g. `watch_priority`, `priority`, `data_source`)
    /// preserved transparently across deserialization, SQLite persistence, and v2 re-export.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl LibraryEntry {
    pub fn category(&self) -> MediaCategory {
        MediaCategory::from_item(&self.media_type, self.is_anime)
    }

    pub fn is_episodic(&self) -> bool {
        self.is_anime
            || self.media_type.eq_ignore_ascii_case("tv")
            || self.total_episodes > 1
            || !self.season_episode_counts.is_empty()
    }

    pub fn item_key(&self) -> String {
        compute_canonical_item_key(
            self.tmdb_id,
            &self.media_type,
            &self.imdb_id,
            &self.title,
            &self.release_year,
        )
    }

    pub fn display_rating(&self) -> f64 {
        if self.imdb_rating > 0.0 {
            self.imdb_rating
        } else {
            self.tmdb_rating
        }
    }

    /// Maximum episodes in `current_season`, falling back to `total_episodes`.
    pub fn episodes_in_current_season(&self) -> i64 {
        if !self.season_episode_counts.is_empty() {
            let idx = (self.current_season.max(1) - 1) as usize;
            if let Some(&count) = self.season_episode_counts.get(idx)
                && count > 0
            {
                return count;
            }
        }
        if self.total_episodes > 0 {
            self.total_episodes
        } else {
            0
        }
    }

    /// Normalized progress ratio in `[0.0, 1.0]` for Continue Watching cards.
    pub fn progress_fraction(&self) -> f32 {
        if self.status == WatchStatus::Completed {
            return 1.0;
        }
        let max_ep = self.episodes_in_current_season();
        if max_ep > 0 {
            (self.current_episode.max(0) as f32 / max_ep as f32).clamp(0.0, 1.0)
        } else if self.current_episode > 0 {
            0.35
        } else {
            0.05
        }
    }

    /// Clamp `current_season`, `current_episode`, `personal_rating`, and auto-reset `paused_at_seconds` when `Completed`.
    pub fn clamp_progress(&mut self) {
        self.personal_rating = self.personal_rating.clamp(0, 10);
        self.paused_at_seconds = self.paused_at_seconds.max(0);

        let max_season = if !self.season_episode_counts.is_empty() {
            self.season_episode_counts.len() as i64
        } else {
            self.total_seasons.max(1)
        };
        self.current_season = self.current_season.clamp(1, max_season.max(1));

        let max_ep = self.episodes_in_current_season();
        if max_ep > 0 {
            self.current_episode = self.current_episode.clamp(0, max_ep);
        } else {
            self.current_episode = self.current_episode.max(0);
        }

        if self.status == WatchStatus::Completed {
            self.paused_at_seconds = 0;
            if max_ep > 0 && self.current_episode < max_ep {
                self.current_episode = max_ep;
            }
        }
    }

    /// Advance by +1 episode, rolling over to the next season if `season_episode_counts` allows,
    /// or marking `Completed` if at the final episode of the final season.
    pub fn increment_episode(&mut self) {
        let now = now_timestamp();
        self.paused_at_seconds = 0;
        let max_ep = self.episodes_in_current_season();
        let max_seasons = if !self.season_episode_counts.is_empty() {
            self.season_episode_counts.len() as i64
        } else {
            self.total_seasons.max(1)
        };

        if max_ep > 0 && self.current_episode + 1 > max_ep {
            if self.current_season < max_seasons {
                self.current_season += 1;
                self.current_episode = 1;
            } else {
                self.current_episode = max_ep;
                self.status = WatchStatus::Completed;
            }
        } else {
            self.current_episode += 1;
            if max_ep > 0 && self.current_episode >= max_ep && self.current_season >= max_seasons {
                self.status = WatchStatus::Completed;
            }
        }
        self.date_updated = now;
        self.clamp_progress();
    }

    pub fn to_media_item(&self) -> MediaItem {
        MediaItem {
            tmdb_id: self.tmdb_id,
            media_type: self.media_type.clone(),
            is_anime: self.is_anime,
            title: self.title.clone(),
            original_title: self.original_title.clone(),
            tagline: self.tagline.clone(),
            overview: self.overview.clone(),
            release_year: self.release_year.clone(),
            poster_path: self.poster_path.clone(),
            backdrop_path: self.backdrop_path.clone(),
            tmdb_rating: self.tmdb_rating,
            imdb_id: self.imdb_id.clone(),
            imdb_rating: self.imdb_rating,
            rotten_tomatoes_rating: String::new(),
            metacritic_rating: String::new(),
            genres: self.genres.clone(),
            runtime: self.runtime,
            total_seasons: self.total_seasons,
            total_episodes: self.total_episodes,
            season_episode_counts: self.season_episode_counts.clone(),
            season_episode_runtimes: self.season_episode_runtimes.clone(),
            trailer_url: String::new(),
            cast: Vec::new(),
            popularity: 0.0,
            original_language: String::new(),
            origin_countries: Vec::new(),
            jikan_id: None,
            anilist_id: None,
            resolved_tmdb_id: None,
            hero_backdrop_url: None,
        }
    }
}

/// Tombstone entry propagated across devices for 90 days.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DeletedLibraryItem {
    pub item_key: String,
    pub imdb_id: String,
    pub tmdb_id: i64,
    pub media_type: String,
    pub deleted_at: String,
}

/// Canonical v2 JSON export / Google Drive sync envelope shared with desktop CineVault.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ExportEnvelope {
    pub app: String,
    pub version: u32,
    pub exported_at: String,
    pub count: usize,
    pub items: Vec<LibraryEntry>,
    pub deleted_items: Vec<DeletedLibraryItem>,
}

impl Default for ExportEnvelope {
    fn default() -> Self {
        Self {
            app: "CineVault".to_string(),
            version: 2,
            exported_at: now_timestamp(),
            count: 0,
            items: Vec::new(),
            deleted_items: Vec::new(),
        }
    }
}

/// Summary of a completed two-way sync or backup merge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncMergeSummary {
    pub inserted: usize,
    pub updated: usize,
    pub deleted: usize,
    pub unchanged: usize,
}

/// Detailed counts returned from `Database::merge_remote_sync_detailed`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncMergeReport {
    pub summary: SyncMergeSummary,
    pub before_count: usize,
    pub after_count: usize,
    pub remote_count: usize,
    pub remote_deleted_count: usize,
    pub valid_tombstone_deletes: usize,
}

/// Grouped same-genre recommendations split across All, Movies, Web Series, and Anime.
#[derive(Debug, Clone, Default)]
pub struct SimilarGenreSet {
    pub all: Vec<MediaItem>,
    pub movies: Vec<MediaItem>,
    pub web_series: Vec<MediaItem>,
    pub anime: Vec<MediaItem>,
}

/// Events emitted from background `tokio` workers back to the UI thread.
#[derive(Debug, Clone)]
pub enum AppEvent {
    DiscoverLoaded {
        category: MediaCategory,
        genre: MediaGenre,
        page: u32,
        items: Vec<MediaItem>,
        append: bool,
    },
    DiscoverError(String),
    BecauseWatchingLoaded {
        category: MediaCategory,
        group_key: String,
        heading_titles: String,
        primary_genres: Vec<MediaGenre>,
        items: Vec<MediaItem>,
    },
    DetailsSimilarLoaded {
        seed_tmdb_id: i64,
        seed_title: String,
        genre: MediaGenre,
        items: Vec<MediaItem>,
    },
    SearchResults {
        seq: u64,
        query: String,
        items: Vec<MediaItem>,
        is_partial: bool,
        is_done: bool,
    },
    DetailsLoaded {
        item: Box<MediaItem>,
        providers: WatchProvidersResult,
    },
    DetailsFailed {
        error: String,
    },
    CastImdbResolved {
        name_key: String,
        imdb_id: Option<String>,
        url: String,
    },
    CinejoyLinkResolved {
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
        real_tmdb_id: Option<i64>,
        url: String,
        open_after_resolve: bool,
    },
    HeroBackdropResolved {
        key: String,
        imdb_id: String,
        tmdb_id: i64,
        media_type: String,
        backdrop_url: Option<String>,
    },
    ImageDecoded {
        url: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    ImageFailed {
        url: String,
    },
    OAuthCompleted {
        email: String,
    },
    OAuthFailed {
        error: String,
    },
    DriveSyncStarted,
    DriveSyncCompleted {
        summary: SyncMergeSummary,
        synced_at: String,
    },
    DriveSyncFailed {
        error: String,
    },
    ImdbDatasetRefreshed {
        row_count: usize,
    },
    UpdateAvailable {
        release: Box<UpdateRelease>,
        manual: bool,
    },
    UpdateUpToDate {
        latest_version: String,
        manual: bool,
    },
    UpdateCheckFailed {
        error: String,
        manual: bool,
    },
    UpdateDownloadProgress {
        downloaded: u64,
        total: Option<u64>,
    },
    UpdateDownloadFinished {
        version: String,
        apk_path: PathBuf,
    },
    UpdateDownloadFailed {
        error: String,
    },
    Toast {
        message: String,
        is_error: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_plan_to_watch_normalizes_to_watch_later() {
        assert_eq!(
            WatchStatus::from_str_normalized("Plan to Watch"),
            WatchStatus::WatchLater
        );
        assert_eq!(
            WatchStatus::from_str_normalized("plantowatch"),
            WatchStatus::WatchLater
        );
        assert_eq!(
            WatchStatus::from_str_normalized("on_hold"),
            WatchStatus::OnHold
        );
        let json = r#""Plan to Watch""#;
        let decoded: WatchStatus = serde_json::from_str(json).unwrap();
        assert_eq!(decoded, WatchStatus::WatchLater);
        assert_eq!(serde_json::to_string(&decoded).unwrap(), r#""Watch Later""#);
    }

    #[test]
    fn smart_anime_detection_rules() {
        assert!(detect_is_anime(true, &[], &[], &[], ""));
        assert!(detect_is_anime(
            false,
            &["Action".into(), "Animation".into()],
            &[],
            &["JP".into()],
            "en"
        ));
        assert!(detect_is_anime(
            false,
            &[],
            &[16, 18],
            &[],
            "ja"
        ));
        // Western animation must NOT be marked as anime
        assert!(!detect_is_anime(
            false,
            &["Animation".into(), "Comedy".into()],
            &[16],
            &["US".into()],
            "en"
        ));
        // Japanese live action without Animation genre must NOT be marked as anime
        assert!(!detect_is_anime(
            false,
            &["Drama".into()],
            &[18],
            &["JP".into()],
            "ja"
        ));
    }

    #[test]
    fn timestamps_and_durations_roundtrip() {
        let now = Utc::now();
        let formatted = format_timestamp(now);
        let parsed = parse_timestamp(&formatted).expect("should parse formatted timestamp");
        assert_eq!(parsed.timestamp(), now.timestamp());

        assert_eq!(format_duration_seconds(125), "02:05");
        assert_eq!(format_duration_seconds(3661), "01:01:01");
        assert_eq!(parse_duration_seconds("02:05"), Some(125));
        assert_eq!(parse_duration_seconds("1:01:01"), Some(3661));
    }

    #[test]
    fn episode_clamping_and_completed_pause_reset() {
        let mut entry = LibraryEntry {
            tmdb_id: 1,
            media_type: "tv".into(),
            total_seasons: 2,
            season_episode_counts: vec![12, 10],
            status: WatchStatus::Watching,
            current_season: 5,
            current_episode: 99,
            paused_at_seconds: 420,
            ..Default::default()
        };
        entry.clamp_progress();
        assert_eq!(entry.current_season, 2);
        assert_eq!(entry.current_episode, 10);
        assert_eq!(entry.paused_at_seconds, 420);

        entry.status = WatchStatus::Completed;
        entry.current_episode = 3;
        entry.clamp_progress();
        assert_eq!(entry.paused_at_seconds, 0);
        assert_eq!(entry.current_episode, 10);
    }

    #[test]
    fn increment_episode_rolls_over_seasons_and_autocompletes() {
        let mut entry = LibraryEntry {
            tmdb_id: 2,
            media_type: "tv".into(),
            total_seasons: 2,
            season_episode_counts: vec![2, 2],
            status: WatchStatus::Watching,
            current_season: 1,
            current_episode: 2,
            paused_at_seconds: 95,
            ..Default::default()
        };

        // End of S1 -> rolls to S2 Ep 1 and clears pause
        entry.increment_episode();
        assert_eq!(entry.current_season, 2);
        assert_eq!(entry.current_episode, 1);
        assert_eq!(entry.paused_at_seconds, 0);
        assert_eq!(entry.status, WatchStatus::Watching);

        // End of S2 -> marks Completed
        entry.increment_episode();
        assert_eq!(entry.current_season, 2);
        assert_eq!(entry.current_episode, 2);
        assert_eq!(entry.status, WatchStatus::Completed);
    }
}
