use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};
use tokio::sync::mpsc;

use crate::android_bridge::{self, InstallLaunchStatus, LifecycleSignal, SafBridgeEvent};
use crate::config::{AppPaths, AppSettings};
use crate::db::{Database, LibraryStatusIndex};
use crate::google_drive::{self, GoogleDriveTokens, PkceSession};
use crate::image_cache::ImageCache;
use crate::imdb;
use crate::media_service;
use crate::models::{AppEvent, LibraryEntry, MediaCategory, MediaGenre, MediaItem, WatchStatus};
use crate::ui::details_view::{DetailsAction, DetailsState, render_details_view};
use crate::ui::discover::{
    BecauseWatchingShelfState, DiscoverAction, DiscoverState, format_watching_titles,
    group_continue_watching_entries, render_discover_view,
};
use crate::ui::library::{LibraryAction, LibraryState, render_library_view};
use crate::ui::poster_card::{StatusSheetAction, render_status_bottom_sheet};
use crate::ui::search_view::{
    RECENT_SEARCHES_CACHE_KEY, SearchPageAction, SearchPageState, record_recent_search,
    render_search_body, render_search_header,
};
use crate::ui::settings_view::{SettingsAction, render_settings_view};
use crate::ui::theme;
use crate::ui::trending_list::{
    TrendingListAction, TrendingListState, render_trending_list_view,
};
use crate::ui::update_modal::{
    UpdateModalAction, UpdateModalPhase, UpdateModalState, render_update_modal,
};
use crate::updater::{self, UpdateRelease};

const APP_LOGO_PNG: &[u8] = include_bytes!("../assets/cinevault_logo.png");
const DETAILS_OPEN_DURATION: Duration = Duration::from_millis(310);
const DETAILS_CLOSE_DURATION: Duration = Duration::from_millis(260);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DetailsTransitionPhase {
    Opening,
    Settled,
    Closing,
}

#[derive(Debug, Clone)]
struct DetailsTransition {
    phase: DetailsTransitionPhase,
    /// Anchor rect on the originating screen (used on Open and kept as return target on Close).
    return_anchor_rect: Rect,
    return_anchor_rounding: f32,
    /// Active animation anchor (matches `return_anchor_rect` normally; uses the clicked
    /// `More in {Genre}` poster rect when opening a nested item).
    active_anchor_rect: Rect,
    active_anchor_rounding: f32,
    /// Snapshot poster/backdrop URL for smooth crossfade during open/close.
    poster_url: String,
    /// `0.0` = collapsed inside anchor rect, `1.0` = full-screen Details view.
    start_progress: f32,
    started_at: Instant,
    has_real_anchor: bool,
}

#[derive(Debug, Clone, Copy)]
struct DetailsTransitionFrame {
    cur_rect: Rect,
    cur_rounding: f32,
    scale: f32,
    translation: Vec2,
    local_clip_h: f32,
    poster_alpha: u8,
    scrim_alpha: u8,
}

fn details_ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(3)
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(
            a.min.x + (b.min.x - a.min.x) * t,
            a.min.y + (b.min.y - a.min.y) * t,
        ),
        Pos2::new(
            a.max.x + (b.max.x - a.max.x) * t,
            a.max.y + (b.max.y - a.max.y) * t,
        ),
    )
}

fn fallback_details_anchor(screen: Rect) -> Rect {
    Rect::from_center_size(screen.center(), Vec2::new(120.0, 180.0))
}

fn is_valid_anchor_rect(rect: Rect, screen: Rect) -> bool {
    rect.width().is_finite()
        && rect.height().is_finite()
        && rect.min.x.is_finite()
        && rect.min.y.is_finite()
        && rect.width() >= 12.0
        && rect.height() >= 12.0
        && rect.intersects(screen.expand(40.0))
}

fn compute_details_transition_frame(
    anchor: Rect,
    screen: Rect,
    anchor_rounding: f32,
    progress: f32,
) -> DetailsTransitionFrame {
    let p = progress.clamp(0.0, 1.0);
    let safe_anchor = if is_valid_anchor_rect(anchor, screen) {
        anchor
    } else {
        fallback_details_anchor(screen)
    };
    let cur_rect = lerp_rect(safe_anchor, screen, p);
    let cur_rounding = (anchor_rounding * (1.0 - p)).max(0.0);
    let screen_w = screen.width().max(1.0);
    let screen_h = screen.height().max(1.0);
    let scale = (cur_rect.width() / screen_w).clamp(0.05, 1.0);
    let translation = Vec2::new(
        cur_rect.min.x - screen.min.x * scale,
        cur_rect.min.y - screen.min.y * scale,
    );
    let local_clip_h = (cur_rect.height() / scale).clamp(1.0, screen_h * 2.0);
    let poster_alpha = if p >= 0.45 {
        0
    } else {
        let fade = 1.0 - (p / 0.45);
        (255.0 * fade * fade).round().clamp(0.0, 255.0) as u8
    };
    let scrim_alpha = (215.0 * p).round().clamp(0.0, 215.0) as u8;
    DetailsTransitionFrame {
        cur_rect,
        cur_rounding,
        scale,
        translation,
        local_clip_h,
        poster_alpha,
        scrim_alpha,
    }
}

fn current_transition_progress(tr: &DetailsTransition, now: Instant) -> f32 {
    let elapsed = now.saturating_duration_since(tr.started_at).as_secs_f32();
    match tr.phase {
        DetailsTransitionPhase::Settled => 1.0,
        DetailsTransitionPhase::Opening => {
            let raw_t = (elapsed / DETAILS_OPEN_DURATION.as_secs_f32()).clamp(0.0, 1.0);
            tr.start_progress + (1.0 - tr.start_progress) * details_ease_out_cubic(raw_t)
        }
        DetailsTransitionPhase::Closing => {
            let raw_t = (elapsed / DETAILS_CLOSE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
            tr.start_progress * (1.0 - details_ease_out_cubic(raw_t))
        }
    }
}

fn pick_transition_poster_url(item: &MediaItem) -> String {
    if !item.poster_path.trim().is_empty() {
        item.poster_path.clone()
    } else {
        item.backdrop_path.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Discover,
    Library,
    Settings,
}

struct ToastBanner {
    message: String,
    is_error: bool,
    expires_at: Instant,
}

pub struct CineVaultApp {
    rt: tokio::runtime::Runtime,
    paths: AppPaths,
    settings: AppSettings,
    db: Database,
    client: reqwest::Client,
    image_cache: ImageCache,

    event_tx: mpsc::UnboundedSender<AppEvent>,
    event_rx: mpsc::UnboundedReceiver<AppEvent>,
    oauth_rx: mpsc::UnboundedReceiver<String>,
    saf_rx: mpsc::UnboundedReceiver<SafBridgeEvent>,
    lifecycle_rx: mpsc::UnboundedReceiver<LifecycleSignal>,

    active_tab: ActiveTab,
    last_non_settings_tab: ActiveTab,
    trending_list_open: bool,
    background_enabled: bool,
    discover: DiscoverState,
    trending_list: TrendingListState,
    library_state: LibraryState,
    details: Option<DetailsState>,
    details_transition: Option<DetailsTransition>,
    details_history: Vec<MediaItem>,
    details_scroll_epoch: u64,
    details_scroll_to_top: bool,
    status_sheet_item: Option<MediaItem>,
    back_repaint_ctx_registered: bool,

    library_entries: Vec<LibraryEntry>,
    continue_watching: Vec<LibraryEntry>,
    status_index: LibraryStatusIndex,
    imdb_ratings_count: usize,

    // Dedicated Full-Screen Search Page (220ms debounced + progressive + abortable)
    search_page: SearchPageState,
    search_task: Option<tokio::task::JoinHandle<()>>,

    // Google Drive OAuth & Sync Scheduler
    drive_tokens: Option<GoogleDriveTokens>,
    pending_pkce: Option<PkceSession>,
    is_syncing: bool,
    sync_dirty: bool,
    last_drive_sync_error: Option<String>,
    pending_sync_deadline: Option<Instant>,

    // GitHub Release Auto-Updater
    latest_update_release: Option<UpdateRelease>,
    update_modal: Option<UpdateModalState>,
    update_check_in_flight: bool,

    // Embedded header brand logo texture
    app_logo_texture: Option<egui::TextureHandle>,
    app_logo_load_failed: bool,

    // Session cache for resolved actor IMDb nm* IDs (normalized_name -> nm_id)
    cast_imdb_cache: std::collections::HashMap<String, String>,

    // Session cache & in-flight guard for Discover hero clean 16:9 backdrops
    hero_backdrop_cache: std::collections::HashMap<String, Option<String>>,
    hero_backdrop_in_flight: std::collections::HashSet<String>,

    toast: Option<ToastBanner>,
}

impl CineVaultApp {
    /// Construct the production app backed by `<internal_data_path>`.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_noir_gold_theme(&cc.egui_ctx);
        let paths = AppPaths::resolve();
        let _ = paths.ensure_dirs();
        let db = Database::open(&paths.db_path).expect("failed to open CineVault SQLite database");
        Self::with_parts(paths, db, Some(cc.egui_ctx.clone()), true)
    }

    /// Construct with explicit `AppPaths` and `Database` (used by tests as well).
    pub fn with_parts(
        paths: AppPaths,
        db: Database,
        egui_ctx: Option<egui::Context>,
        start_background_tasks: bool,
    ) -> Self {
        crate::init_crypto_provider();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .enable_all()
            .build()
            .expect("failed to build tokio runtime");

        let settings = AppSettings::load(&paths.app_settings_path);
        let client = media_service::build_http_client();
        let image_cache = ImageCache::new(paths.image_cache_dir.clone());
        let drive_tokens = GoogleDriveTokens::load(&paths.google_drive_tokens_path);

        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (oauth_tx, oauth_rx) = mpsc::unbounded_channel();
        let (saf_tx, saf_rx) = mpsc::unbounded_channel();
        let (life_tx, lifecycle_rx) = mpsc::unbounded_channel();

        if start_background_tasks {
            android_bridge::register_oauth_redirect_channel(oauth_tx);
            android_bridge::register_saf_channel(saf_tx);
            android_bridge::register_lifecycle_channel(life_tx);
        }

        let initial_sync_error = drive_tokens
            .as_ref()
            .and_then(|t| t.last_sync_error.clone())
            .filter(|s| !s.trim().is_empty());

        let mut app = Self {
            rt,
            paths,
            settings,
            db,
            client,
            image_cache,
            event_tx,
            event_rx,
            oauth_rx,
            saf_rx,
            lifecycle_rx,
            active_tab: ActiveTab::Discover,
            last_non_settings_tab: ActiveTab::Discover,
            trending_list_open: false,
            background_enabled: start_background_tasks,
            discover: DiscoverState::default(),
            trending_list: TrendingListState::default(),
            library_state: LibraryState::default(),
            details: None,
            details_transition: None,
            details_history: Vec::new(),
            details_scroll_epoch: 0,
            details_scroll_to_top: false,
            status_sheet_item: None,
            back_repaint_ctx_registered: false,
            library_entries: Vec::new(),
            continue_watching: Vec::new(),
            status_index: LibraryStatusIndex::default(),
            imdb_ratings_count: 0,
            search_page: SearchPageState::default(),
            search_task: None,
            drive_tokens,
            pending_pkce: None,
            is_syncing: false,
            sync_dirty: false,
            last_drive_sync_error: initial_sync_error,
            pending_sync_deadline: None,
            latest_update_release: None,
            update_modal: None,
            update_check_in_flight: false,
            app_logo_texture: None,
            app_logo_load_failed: false,
            cast_imdb_cache: std::collections::HashMap::new(),
            hero_backdrop_cache: std::collections::HashMap::new(),
            hero_backdrop_in_flight: std::collections::HashSet::new(),
            toast: None,
        };

        app.reload_library_cache();

        if let Some(cached) = media_service::load_cached_discover(
            &app.db,
            &app.settings,
            MediaCategory::All,
            MediaGenre::All,
            1,
        ) {
            log::info!(
                "[Discover] Loaded {} cached items from SQLite on startup",
                cached.len()
            );
            app.discover.items = cached;
        }

        if start_background_tasks {
            app.spawn_missing_hero_backdrops(egui_ctx.clone());
            app.spawn_discover_fetch(
                MediaCategory::All,
                MediaGenre::All,
                1,
                false,
                true,
                egui_ctx.clone(),
            );
            app.refresh_because_watching_shelves(egui_ctx.clone());
            if imdb::needs_ratings_refresh(&app.db) {
                app.spawn_imdb_refresh(egui_ctx.clone());
            }
            if app.drive_tokens.is_some() && app.settings.google_drive_auto_sync {
                app.spawn_drive_sync(egui_ctx.clone());
            }
            app.spawn_update_check(false, egui_ctx);
        }

        app
    }

    fn hero_backdrop_cache_key(item: &MediaItem) -> String {
        let imdb = item.imdb_id.trim();
        if !imdb.is_empty() {
            format!("imdb:{}", imdb.to_ascii_lowercase())
        } else {
            format!(
                "{}:{}:{}:{}",
                item.media_type.trim().to_ascii_lowercase(),
                item.tmdb_id,
                item.title.trim().to_ascii_lowercase(),
                item.release_year.trim()
            )
        }
    }

    fn apply_cached_hero_backdrops(&mut self) {
        for item in &mut self.discover.items {
            if item
                .hero_backdrop_url
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                let key = Self::hero_backdrop_cache_key(item);
                if let Some(Some(url)) = self.hero_backdrop_cache.get(&key)
                    && !url.trim().is_empty()
                {
                    item.hero_backdrop_url = Some(url.clone());
                }
            }
        }
    }

    fn spawn_missing_hero_backdrops(&mut self, egui_ctx: Option<egui::Context>) {
        self.apply_cached_hero_backdrops();
        if !self.background_enabled {
            return;
        }
        let candidates: Vec<MediaItem> =
            crate::ui::discover::filter_visible_discover_items(&self.discover, &self.status_index)
                .into_iter()
                .take(5)
                .cloned()
                .collect();

        for item in candidates {
            if !item
                .hero_backdrop_url
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                continue;
            }
            let key = Self::hero_backdrop_cache_key(&item);
            if self.hero_backdrop_cache.contains_key(&key)
                || !self.hero_backdrop_in_flight.insert(key.clone())
            {
                continue;
            }

            let client = self.client.clone();
            let tmdb_api_key = self.settings.tmdb_api_key.trim().to_string();
            let tx = self.event_tx.clone();
            let ctx_clone = egui_ctx.clone();
            self.rt.spawn(async move {
                let mut real_tmdb_id = item
                    .resolved_tmdb_id
                    .filter(|&id| crate::models::is_real_tmdb_id(id))
                    .or_else(|| {
                        crate::models::is_real_tmdb_id(item.tmdb_id).then_some(item.tmdb_id)
                    });
                if real_tmdb_id.is_none()
                    && !tmdb_api_key.is_empty()
                    && !item.imdb_id.trim().is_empty()
                {
                    real_tmdb_id = media_service::resolve_real_tmdb_id_via_wikidata(
                        &client,
                        &item.imdb_id,
                        &item.media_type,
                    )
                    .await;
                }
                let backdrop_url = media_service::resolve_clean_hero_backdrop(
                    &client,
                    &item,
                    real_tmdb_id,
                    &tmdb_api_key,
                )
                .await;
                let _ = tx.send(AppEvent::HeroBackdropResolved {
                    key,
                    imdb_id: item.imdb_id,
                    tmdb_id: item.tmdb_id,
                    media_type: item.media_type,
                    backdrop_url,
                });
                if let Some(ctx) = ctx_clone {
                    ctx.request_repaint();
                }
            });
        }
    }

    fn reload_library_cache(&mut self) {
        self.library_entries = self.db.list_library().unwrap_or_default();
        self.continue_watching = self.db.get_continue_watching().unwrap_or_default();
        self.status_index = self.db.build_status_index().unwrap_or_default();
        self.imdb_ratings_count = self.db.imdb_ratings_count().unwrap_or(0);
        log::info!(
            "[Library] Reloaded {} library entries ({} watching)",
            self.library_entries.len(),
            self.continue_watching.len()
        );
        self.sync_because_watching_shelves();
    }

    fn build_shelf_group_key(
        &self,
        category: MediaCategory,
        entries: &[LibraryEntry],
    ) -> (String, String, Vec<MediaGenre>) {
        let titles: Vec<String> = entries.iter().map(|e| e.title.clone()).collect();
        let heading = format_watching_titles(&titles);
        let mut key_parts = Vec::with_capacity(entries.len() + 1);
        key_parts.push(format!("{category:?}"));
        let mut genres = Vec::new();

        for entry in entries {
            let g = MediaGenre::from_genres(&entry.genres).or_else(|| {
                let inferred =
                    media_service::infer_genres_from_local_sources(entry, &self.db, &self.settings);
                MediaGenre::from_genres(&inferred)
            });
            if let Some(genre) = g
                && genre != MediaGenre::All
                && !genres.contains(&genre)
            {
                genres.push(genre);
            }
            key_parts.push(format!(
                "{}:{}:{}:{:?}",
                entry.tmdb_id, entry.imdb_id, entry.title, g
            ));
        }

        (key_parts.join("|"), heading, genres)
    }

    /// Synchronize ordered category-grouped shelves (`Movie`, `WebSeries`, `Anime`).
    /// Preserves already-loaded items when a shelf's `group_key` has not changed so
    /// tab switches, `+1 Ep`, or opening Settings never flash empty shelves.
    /// Returns `(category, group_key, heading_titles, entries)` for shelves needing network refresh.
    fn sync_because_watching_shelves(
        &mut self,
    ) -> Vec<(MediaCategory, String, String, Vec<LibraryEntry>)> {
        let groups = group_continue_watching_entries(&self.continue_watching);
        let old_shelves = std::mem::take(&mut self.discover.because_watching_shelves);
        let mut new_shelves = Vec::with_capacity(groups.len());
        let mut needs_fetch = Vec::new();

        for (category, entries) in groups {
            let (group_key, heading_titles, local_genres) =
                self.build_shelf_group_key(category, &entries);

            if let Some(existing) = old_shelves
                .iter()
                .find(|s| s.category == category && s.group_key == group_key)
            {
                let mut kept = existing.clone();
                kept.heading_titles = heading_titles.clone();
                if kept.primary_genres.is_empty() && !local_genres.is_empty() {
                    kept.primary_genres = local_genres;
                }
                let should_refetch = kept.items.is_empty() && !kept.is_loading;
                if should_refetch && self.background_enabled {
                    kept.is_loading = true;
                    needs_fetch.push((category, group_key, heading_titles, entries));
                }
                new_shelves.push(kept);
            } else {
                let (cached_genres, cached_items) = media_service::build_cached_group_recommendations(
                    &self.db,
                    &self.settings,
                    &self.status_index,
                    category,
                    &entries,
                    &self.continue_watching,
                    &self.discover.items,
                    18,
                );
                let primary_genres = if cached_genres.is_empty() {
                    local_genres
                } else {
                    cached_genres
                };
                let is_loading = self.background_enabled;
                if self.background_enabled {
                    needs_fetch.push((category, group_key.clone(), heading_titles.clone(), entries));
                }
                new_shelves.push(BecauseWatchingShelfState {
                    category,
                    group_key,
                    heading_titles,
                    primary_genres,
                    items: cached_items,
                    is_loading,
                });
            }
        }

        self.discover.because_watching_shelves = new_shelves;
        needs_fetch
    }

    fn refresh_because_watching_shelves(&mut self, egui_ctx: Option<egui::Context>) {
        let to_fetch = self.sync_because_watching_shelves();
        if !self.background_enabled || to_fetch.is_empty() {
            return;
        }

        let all_watching = self.continue_watching.clone();
        for (category, group_key, heading_titles, entries) in to_fetch {
            let client = self.client.clone();
            let db = self.db.clone();
            let settings = self.settings.clone();
            let status_index = self.status_index.clone();
            let tx = self.event_tx.clone();
            let all_watching_clone = all_watching.clone();
            let ctx_clone = egui_ctx.clone();

            self.rt.spawn(async move {
                let handle = tokio::spawn(async move {
                    media_service::fetch_similar_for_group(
                        &client,
                        &db,
                        &settings,
                        &status_index,
                        category,
                        entries,
                        all_watching_clone,
                        18,
                    )
                    .await
                });
                match handle.await {
                    Ok(Ok((primary_genres, items))) => {
                        let _ = tx.send(AppEvent::BecauseWatchingLoaded {
                            category,
                            group_key,
                            heading_titles,
                            primary_genres,
                            items,
                        });
                    }
                    Ok(Err(err)) => {
                        log::warn!(
                            "[BecauseWatching] Failed to load {category:?} shelf recommendations: {err}"
                        );
                        let _ = tx.send(AppEvent::BecauseWatchingLoaded {
                            category,
                            group_key,
                            heading_titles,
                            primary_genres: Vec::new(),
                            items: Vec::new(),
                        });
                    }
                    Err(join_err) => {
                        log::error!(
                            "[BecauseWatching] Task panicked for {category:?} shelf: {join_err}"
                        );
                        let _ = tx.send(AppEvent::BecauseWatchingLoaded {
                            category,
                            group_key,
                            heading_titles,
                            primary_genres: Vec::new(),
                            items: Vec::new(),
                        });
                    }
                }
                if let Some(ctx) = ctx_clone {
                    ctx.request_repaint();
                }
            });
        }
    }

    fn show_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastBanner {
            message: message.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(4),
        });
    }

    fn schedule_debounced_sync(&mut self) {
        if self.drive_tokens.is_some() && self.settings.google_drive_auto_sync {
            if self.is_syncing {
                self.sync_dirty = true;
            }
            self.pending_sync_deadline = Some(Instant::now() + Duration::from_millis(3500));
        }
    }

    fn spawn_discover_fetch(
        &mut self,
        category: MediaCategory,
        genre: MediaGenre,
        page: u32,
        append: bool,
        force_refresh: bool,
        egui_ctx: Option<egui::Context>,
    ) {
        self.discover.is_loading = true;
        self.discover.error_message = None;
        let client = self.client.clone();
        let db = self.db.clone();
        let settings = self.settings.clone();
        let tx = self.event_tx.clone();

        self.rt.spawn(async move {
            let handle = tokio::spawn(async move {
                media_service::fetch_discover_feed(
                    &client,
                    &db,
                    &settings,
                    category,
                    genre,
                    page,
                    force_refresh,
                )
                .await
            });

            match handle.await {
                Ok(Ok(items)) => {
                    if items.is_empty() && !append {
                        let msg =
                            "No titles could be loaded from metadata sources.".to_string();
                        log::warn!("[Discover] {msg}");
                        let _ = tx.send(AppEvent::DiscoverError(msg));
                    } else {
                        log::info!(
                            "[Discover] Loaded {} items (category={:?}, genre={:?}, page={page}, append={append})",
                            items.len(),
                            category,
                            genre
                        );
                        let _ = tx.send(AppEvent::DiscoverLoaded {
                            category,
                            genre,
                            page,
                            items,
                            append,
                        });
                    }
                }
                Ok(Err(error)) => {
                    log::warn!("[Discover] Fetch failed: {error}");
                    let _ = tx.send(AppEvent::DiscoverError(error));
                }
                Err(join_err) => {
                    let msg = format!("Discover background task panicked: {join_err}");
                    log::error!("[Discover] {msg}");
                    let _ = tx.send(AppEvent::DiscoverError(msg));
                }
            }
            if let Some(ctx) = egui_ctx {
                ctx.request_repaint();
            }
        });
    }

    fn load_recent_searches(&mut self) {
        if self.search_page.recent_loaded {
            return;
        }
        self.search_page.recent_loaded = true;
        if let Ok(Some(raw)) = self
            .db
            .get_discover_cache(RECENT_SEARCHES_CACHE_KEY, i64::MAX / 2)
            && let Ok(list) = serde_json::from_str::<Vec<String>>(&raw)
        {
            self.search_page.recent_searches = list
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .take(8)
                .collect();
        }
    }

    fn persist_recent_searches(&self) {
        if let Ok(json) = serde_json::to_string(&self.search_page.recent_searches) {
            let _ = self
                .db
                .set_discover_cache(RECENT_SEARCHES_CACHE_KEY, &json);
        }
    }

    fn abort_and_bump_search_seq(&mut self) -> u64 {
        if let Some(handle) = self.search_task.take() {
            handle.abort();
        }
        self.search_page.active_seq = self.search_page.active_seq.wrapping_add(1);
        self.search_page.active_seq
    }

    fn launch_search_query(&mut self, query: String, egui_ctx: Option<egui::Context>) {
        let trimmed = query.trim().to_string();
        let seq = self.abort_and_bump_search_seq();
        if trimmed.is_empty() {
            self.search_page.local_results.clear();
            self.search_page.remote_results.clear();
            self.search_page.is_loading = false;
            self.search_page.error_message = None;
            return;
        }

        // Instant synchronous local results from Discover cache + Library
        self.search_page.local_results =
            media_service::search_local_instant(&trimmed, &self.discover.items, &self.library_entries);
        self.search_page.remote_results.clear();
        self.search_page.error_message = None;

        if trimmed.len() < 2 {
            self.search_page.is_loading = false;
            return;
        }

        self.search_page.is_loading = true;
        let client = self.client.clone();
        let db = self.db.clone();
        let settings = self.settings.clone();
        let tx = self.event_tx.clone();
        let handle = self.rt.spawn(async move {
            media_service::search_media_progressive(
                client,
                db,
                settings,
                trimmed,
                tx,
                seq,
                egui_ctx,
            )
            .await;
        });
        self.search_task = Some(handle);
    }

    fn handle_search_page_action(
        &mut self,
        act: SearchPageAction,
        ctx: &egui::Context,
    ) {
        match act {
            SearchPageAction::Back => {
                self.close_search_page();
                ctx.request_repaint();
            }
            SearchPageAction::QueryChanged => {
                self.search_page.dirty_at = Some(Instant::now());
                self.search_page.scroll_to_top = true;
                let trimmed = self.search_page.query.trim().to_string();
                if trimmed.is_empty() {
                    self.search_page.dirty_at = None;
                    self.search_page.local_results.clear();
                    self.search_page.remote_results.clear();
                    self.search_page.is_loading = false;
                    self.search_page.error_message = None;
                    self.abort_and_bump_search_seq();
                } else {
                    // Instant local matches immediately on every keystroke
                    self.search_page.local_results = media_service::search_local_instant(
                        &trimmed,
                        &self.discover.items,
                        &self.library_entries,
                    );
                    if trimmed.len() >= 2 {
                        self.search_page.is_loading = true;
                    }
                    ctx.request_repaint_after(Duration::from_millis(220));
                }
            }
            SearchPageAction::SubmitSearch(q) => {
                let trimmed = q.trim().to_string();
                self.search_page.query = trimmed.clone();
                self.search_page.dirty_at = None;
                self.search_page.scroll_to_top = true;
                if !trimmed.is_empty() {
                    record_recent_search(&mut self.search_page.recent_searches, &trimmed);
                    self.persist_recent_searches();
                    self.launch_search_query(trimmed, Some(ctx.clone()));
                }
            }
            SearchPageAction::ClearQuery => {
                self.search_page.query.clear();
                self.search_page.dirty_at = None;
                self.search_page.local_results.clear();
                self.search_page.remote_results.clear();
                self.search_page.is_loading = false;
                self.search_page.error_message = None;
                self.search_page.scroll_to_top = true;
                self.search_page.needs_focus = true;
                self.abort_and_bump_search_seq();
            }
            SearchPageAction::SelectRecent(q) => {
                self.search_page.query = q.clone();
                self.search_page.dirty_at = None;
                self.search_page.scroll_to_top = true;
                record_recent_search(&mut self.search_page.recent_searches, &q);
                self.persist_recent_searches();
                self.launch_search_query(q, Some(ctx.clone()));
            }
            SearchPageAction::ClearRecents => {
                self.search_page.recent_searches.clear();
                self.persist_recent_searches();
            }
            SearchPageAction::OpenDetails(item, origin) => {
                let q = self.search_page.query.trim().to_string();
                if !q.is_empty() {
                    record_recent_search(&mut self.search_page.recent_searches, &q);
                    self.persist_recent_searches();
                }
                let (rect, rounding) = match origin {
                    Some((r, rad)) => (Some(r), rad),
                    None => (None, 10.0),
                };
                self.open_details_from_rect(item, rect, rounding, Some(ctx.clone()));
            }
        }
    }

    fn close_search_page(&mut self) {
        self.search_page.open = false;
        self.search_page.dirty_at = None;
        self.search_page.is_loading = false;
        self.abort_and_bump_search_seq();
    }

    fn switch_to_discover_home(&mut self, egui_ctx: Option<&egui::Context>) {
        let changed = self.discover.selected_category != MediaCategory::All;
        self.active_tab = ActiveTab::Discover;
        self.last_non_settings_tab = ActiveTab::Discover;
        self.trending_list_open = false;
        self.discover.selected_category = MediaCategory::All;
        self.discover.exclude_anime_in_discover = false;
        self.discover.hero_index = 0;
        self.discover.error_message = None;
        self.discover.page = 1;
        if changed || self.discover.items.is_empty() {
            self.discover.items = media_service::load_cached_discover(
                &self.db,
                &self.settings,
                MediaCategory::All,
                self.discover.selected_genre,
                1,
            )
            .unwrap_or_default();
            if self.background_enabled {
                self.spawn_missing_hero_backdrops(egui_ctx.cloned());
                self.spawn_discover_fetch(
                    MediaCategory::All,
                    self.discover.selected_genre,
                    1,
                    false,
                    false,
                    egui_ctx.cloned(),
                );
            }
        }
        if let Some(ctx) = egui_ctx {
            ctx.request_repaint();
        }
    }

    fn reset_zoom_layer_transform(&self, ctx: &egui::Context, epoch: u64) {
        ctx.set_transform_layer(
            egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique(("details_zoom_layer", epoch)),
            ),
            egui::emath::TSTransform::IDENTITY,
        );
    }

    fn clear_details_and_transition(&mut self, ctx: &egui::Context) {
        self.reset_zoom_layer_transform(ctx, self.details_scroll_epoch);
        self.details = None;
        self.details_transition = None;
        self.details_history.clear();
    }

    fn spawn_details_fetch(&self, mut item: MediaItem, egui_ctx: Option<egui::Context>) {
        if item
            .hero_backdrop_url
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            let key = Self::hero_backdrop_cache_key(&item);
            if let Some(Some(url)) = self.hero_backdrop_cache.get(&key)
                && !url.trim().is_empty()
            {
                item.hero_backdrop_url = Some(url.clone());
            }
        }
        let client = self.client.clone();
        let db = self.db.clone();
        let settings = self.settings.clone();
        let status_index = self.status_index.clone();
        let tx = self.event_tx.clone();

        // Pre-resolve Cinejoy's real TMDB ID concurrently so tapping Cinejoy shortly after
        // opening Details does not get blocked behind slower WikidataCast / Wikipedia calls.
        if !crate::models::is_real_tmdb_id(item.tmdb_id)
            && item.resolved_tmdb_id.is_none()
            && matches!(item.category(), MediaCategory::Movie | MediaCategory::WebSeries)
            && !item.imdb_id.trim().is_empty()
        {
            let c = client.clone();
            let s = settings.clone();
            let tx_cj = tx.clone();
            let ctx_cj = egui_ctx.clone();
            let cj_item = item.clone();
            self.rt.spawn(async move {
                let mut resolved = media_service::resolve_real_tmdb_id_via_wikidata(
                    &c,
                    &cj_item.imdb_id,
                    &cj_item.media_type,
                )
                .await;
                if resolved.is_none() && !s.tmdb_api_key.trim().is_empty() {
                    resolved = tokio::time::timeout(
                        Duration::from_secs(4),
                        crate::tmdb::find_tmdb_id_by_imdb(
                            &c,
                            s.tmdb_api_key.trim(),
                            &cj_item.imdb_id,
                            &cj_item.media_type,
                        ),
                    )
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten();
                }
                if let Some(real_id) = resolved {
                    let url = media_service::build_cinejoy_url(&cj_item, Some(real_id));
                    let _ = tx_cj.send(AppEvent::CinejoyLinkResolved {
                        imdb_id: cj_item.imdb_id,
                        tmdb_id: cj_item.tmdb_id,
                        media_type: cj_item.media_type,
                        real_tmdb_id: Some(real_id),
                        url,
                        open_after_resolve: false,
                    });
                    if let Some(ctx) = &ctx_cj {
                        ctx.request_repaint();
                    }
                }
            });
        }

        self.rt.spawn(async move {
            let (enriched, providers) =
                media_service::fetch_full_details(&client, &db, &settings, &item).await;
            let genre = MediaGenre::from_genres(&enriched.genres)
                .or_else(|| MediaGenre::from_genres(&item.genres));
            let enriched_tmdb_id = enriched.tmdb_id;
            let enriched_imdb_id = enriched.imdb_id.clone();
            let enriched_title = enriched.title.clone();
            let enriched_media_type = enriched.media_type.clone();
            let enriched_is_anime =
                enriched.is_anime || enriched.category() == MediaCategory::Anime;

            let _ = tx.send(AppEvent::DetailsLoaded {
                item: Box::new(enriched),
                providers,
            });
            if let Some(ctx) = &egui_ctx {
                ctx.request_repaint();
            }

            if let Some(g) = genre {
                match media_service::fetch_similar_by_genre(
                    &client,
                    &db,
                    &settings,
                    &status_index,
                    g,
                    enriched_is_anime,
                    &enriched_imdb_id,
                    enriched_tmdb_id,
                    &enriched_media_type,
                    12,
                )
                .await
                {
                    Ok(set) => {
                        let _ = tx.send(AppEvent::DetailsSimilarLoaded {
                            seed_tmdb_id: enriched_tmdb_id,
                            seed_title: enriched_title,
                            genre: g,
                            items: set.all,
                        });
                    }
                    Err(err) => {
                        log::warn!("[DetailsSimilar] Failed to load similar titles: {err}");
                    }
                }
                if let Some(ctx) = &egui_ctx {
                    ctx.request_repaint();
                }
            }
        });
    }

    fn restore_details_from_history(
        &mut self,
        prev_item: MediaItem,
        egui_ctx: Option<&egui::Context>,
    ) {
        let prev_epoch = self.details_scroll_epoch;
        let screen = egui_ctx
            .map(egui::Context::content_rect)
            .unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0)));
        let (return_anchor_rect, return_anchor_rounding, has_real_anchor) = self
            .details_transition
            .as_ref()
            .map(|t| (t.return_anchor_rect, t.return_anchor_rounding, t.has_real_anchor))
            .unwrap_or_else(|| (fallback_details_anchor(screen), 10.0, false));

        if let Some(ctx) = egui_ctx {
            self.reset_zoom_layer_transform(ctx, prev_epoch);
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }

        self.details_scroll_epoch = self.details_scroll_epoch.wrapping_add(1);
        self.details_scroll_to_top = true;
        let existing = self
            .db
            .get_entry_by_identity(
                0,
                prev_item.tmdb_id,
                &prev_item.media_type,
                &prev_item.imdb_id,
                &prev_item.title,
                &prev_item.release_year,
            )
            .ok()
            .flatten();
        let fallback_providers =
            media_service::build_fallback_providers(&prev_item, &self.settings.streaming_region);
        let poster_url = pick_transition_poster_url(&prev_item);
        self.details = Some(DetailsState::open(
            prev_item.clone(),
            existing,
            fallback_providers,
        ));
        self.details_transition = Some(DetailsTransition {
            phase: DetailsTransitionPhase::Settled,
            return_anchor_rect,
            return_anchor_rounding,
            active_anchor_rect: return_anchor_rect,
            active_anchor_rounding: return_anchor_rounding,
            poster_url,
            start_progress: 1.0,
            started_at: Instant::now(),
            has_real_anchor,
        });
        if let Some(ctx) = egui_ctx {
            ctx.request_repaint();
        }
        if self.background_enabled {
            self.spawn_details_fetch(prev_item, egui_ctx.cloned());
        }
    }

    fn step_back_from_details(&mut self, egui_ctx: Option<&egui::Context>) {
        if self
            .details_transition
            .as_ref()
            .is_some_and(|t| t.phase == DetailsTransitionPhase::Closing)
        {
            return;
        }
        if let Some(prev_item) = self.details_history.pop() {
            self.restore_details_from_history(prev_item, egui_ctx);
        } else if let Some(ctx) = egui_ctx {
            self.begin_close_details(ctx);
        } else {
            self.details = None;
            self.details_transition = None;
            self.details_history.clear();
        }
    }

    /// True when pressing Android system Back should be intercepted inside CineVault.
    pub fn can_go_back(&self) -> bool {
        self.update_modal.is_some()
            || self.status_sheet_item.is_some()
            || self.library_state.sort_menu_open
            || self.details.is_some()
            || self.search_page.open
            || (self.active_tab == ActiveTab::Discover && self.trending_list_open)
            || self.active_tab == ActiveTab::Settings
            || self.active_tab == ActiveTab::Library
            || (self.active_tab == ActiveTab::Discover
                && self.discover.selected_category != MediaCategory::All)
    }

    fn has_transient_back_target(&self, ctx: &egui::Context) -> bool {
        let region_menu_open = self.active_tab == ActiveTab::Settings
            && ctx
                .data(|d| d.get_temp::<bool>(egui::Id::unique("settings_region_menu_open")))
                .unwrap_or(false);
        let has_focus = ctx.memory(|m| m.focused().is_some());
        region_menu_open || has_focus
    }

    /// Process one Back action in strict topmost-to-root order.
    /// Returns `true` if handled internally, or `false` when already at the Discover root.
    pub fn handle_back_navigation(&mut self, egui_ctx: Option<&egui::Context>) -> bool {
        // 1. Topmost modals, sheets, and popup menus
        if let Some(modal) = &mut self.update_modal {
            if matches!(modal.phase, UpdateModalPhase::Downloading { .. }) {
                if let Some(flag) = &modal.cancel_flag {
                    flag.store(true, AtomicOrdering::Relaxed);
                }
                modal.cancel_flag = None;
                modal.phase = UpdateModalPhase::Prompt;
            } else {
                self.update_modal = None;
            }
            if let Some(ctx) = egui_ctx {
                ctx.request_repaint();
            }
            return true;
        }
        if self.status_sheet_item.is_some() {
            self.status_sheet_item = None;
            if let Some(ctx) = egui_ctx {
                ctx.request_repaint();
            }
            return true;
        }
        if self.library_state.sort_menu_open {
            self.library_state.sort_menu_open = false;
            if let Some(ctx) = egui_ctx {
                ctx.request_repaint();
            }
            return true;
        }
        if let Some(ctx) = egui_ctx
            && self.active_tab == ActiveTab::Settings
        {
            let region_menu_id = egui::Id::unique("settings_region_menu_open");
            let open = ctx
                .data(|d| d.get_temp::<bool>(region_menu_id))
                .unwrap_or(false);
            if open {
                ctx.data_mut(|d| {
                    d.insert_temp(region_menu_id, false);
                });
                ctx.request_repaint();
                return true;
            }
        }

        // 2. Focused text input / IME keyboard
        if let Some(ctx) = egui_ctx {
            let focused_id = ctx.memory(|m| m.focused());
            if let Some(id) = focused_id {
                ctx.memory_mut(|m| m.surrender_focus(id));
                ctx.request_repaint();
                return true;
            }
        }

        // 3. DetailsView (nested history first, then smooth container-transform close)
        if self.details.is_some() {
            self.step_back_from_details(egui_ctx);
            return true;
        }

        // 4. Dedicated Search page
        if self.search_page.open {
            self.close_search_page();
            if let Some(ctx) = egui_ctx {
                ctx.request_repaint();
            }
            return true;
        }

        // 5. Trending & Popular / "See All" list
        if self.active_tab == ActiveTab::Discover && self.trending_list_open {
            self.trending_list_open = false;
            if let Some(ctx) = egui_ctx {
                ctx.request_repaint();
            }
            return true;
        }

        // 6. Settings (return to originating tab)
        if self.active_tab == ActiveTab::Settings {
            self.active_tab = self.last_non_settings_tab;
            if let Some(ctx) = egui_ctx {
                ctx.request_repaint();
            }
            return true;
        }

        // 7. Other bottom-nav tabs (My Library, Movies, Web Series, Anime) -> Discover (All)
        if self.active_tab == ActiveTab::Library
            || (self.active_tab == ActiveTab::Discover
                && self.discover.selected_category != MediaCategory::All)
        {
            self.switch_to_discover_home(egui_ctx);
            return true;
        }

        // 8. Root Discover screen
        false
    }

    #[cfg(test)]
    fn open_details_for(&mut self, item: MediaItem, egui_ctx: Option<egui::Context>) {
        self.open_details_from_rect(item, None, 10.0, egui_ctx);
    }

    fn open_details_from_origin(
        &mut self,
        item: MediaItem,
        origin: Option<(Rect, f32)>,
        egui_ctx: Option<egui::Context>,
    ) {
        let (rect, rounding) = match origin {
            Some((r, rad)) => (Some(r), rad),
            None => (None, 10.0),
        };
        self.open_details_from_rect(item, rect, rounding, egui_ctx);
    }

    fn open_details_from_rect(
        &mut self,
        item: MediaItem,
        source_rect: Option<Rect>,
        rounding: f32,
        egui_ctx: Option<egui::Context>,
    ) {
        let prev_epoch = self.details_scroll_epoch;
        let is_closing = self
            .details_transition
            .as_ref()
            .is_some_and(|t| t.phase == DetailsTransitionPhase::Closing);
        if !is_closing
            && let Some(cur_det) = &self.details
        {
            self.details_history.push(cur_det.item.clone());
        }
        let existing_return = if self.details.is_some() {
            self.details_transition
                .as_ref()
                .map(|t| (t.return_anchor_rect, t.return_anchor_rounding, t.has_real_anchor))
        } else {
            None
        };

        let screen = egui_ctx
            .as_ref()
            .map(egui::Context::content_rect)
            .unwrap_or_else(|| Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0)));
        let (active_anchor_rect, active_anchor_rounding, has_real_anchor) = match source_rect {
            Some(r) if is_valid_anchor_rect(r, screen) => (r, rounding.max(0.0), true),
            _ => (fallback_details_anchor(screen), rounding.max(0.0), false),
        };
        let (return_anchor_rect, return_anchor_rounding, ret_has_real) = existing_return
            .unwrap_or((active_anchor_rect, active_anchor_rounding, has_real_anchor));

        if let Some(ctx) = &egui_ctx {
            self.reset_zoom_layer_transform(ctx, prev_epoch);
        }

        self.details_scroll_epoch = self.details_scroll_epoch.wrapping_add(1);
        self.details_scroll_to_top = true;
        if let Some(ctx) = &egui_ctx {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        let existing = self
            .db
            .get_entry_by_identity(
                0,
                item.tmdb_id,
                &item.media_type,
                &item.imdb_id,
                &item.title,
                &item.release_year,
            )
            .ok()
            .flatten();
        let fallback_providers =
            media_service::build_fallback_providers(&item, &self.settings.streaming_region);
        let poster_url = pick_transition_poster_url(&item);
        self.details = Some(DetailsState::open(
            item.clone(),
            existing,
            fallback_providers,
        ));
        self.details_transition = Some(DetailsTransition {
            phase: DetailsTransitionPhase::Opening,
            return_anchor_rect,
            return_anchor_rounding,
            active_anchor_rect,
            active_anchor_rounding,
            poster_url,
            start_progress: 0.0,
            started_at: Instant::now(),
            has_real_anchor: ret_has_real || has_real_anchor,
        });
        if let Some(ctx) = &egui_ctx {
            ctx.request_repaint();
        }

        self.spawn_details_fetch(item, egui_ctx);
    }

    fn spawn_imdb_refresh(&self, egui_ctx: Option<egui::Context>) {
        let client = self.client.clone();
        let db = self.db.clone();
        let tx = self.event_tx.clone();
        self.rt.spawn(async move {
            // Yield briefly so startup Discover cache/queries never contend with bulk TSV import.
            tokio::time::sleep(Duration::from_secs(2)).await;
            match imdb::refresh_imdb_ratings_dataset(&client, db).await {
                Ok(row_count) => {
                    let _ = tx.send(AppEvent::ImdbDatasetRefreshed { row_count });
                    if let Some(ctx) = egui_ctx {
                        ctx.request_repaint();
                    }
                }
                Err(err) => {
                    log::warn!("[IMDb Dataset] Background refresh skipped/failed: {err}");
                }
            }
        });
    }

    fn updates_dir(&self) -> std::path::PathBuf {
        self.paths.base_dir.join("updates")
    }

    fn spawn_update_check(&mut self, manual: bool, egui_ctx: Option<egui::Context>) {
        if self.update_check_in_flight {
            return;
        }
        self.update_check_in_flight = true;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        self.rt.spawn(async move {
            match updater::check_latest_release(&client).await {
                Ok(release) => {
                    if updater::is_newer_version(updater::CURRENT_APP_VERSION, &release.version) {
                        let _ = tx.send(AppEvent::UpdateAvailable {
                            release: Box::new(release),
                            manual,
                        });
                    } else {
                        let _ = tx.send(AppEvent::UpdateUpToDate {
                            latest_version: release.version,
                            manual,
                        });
                    }
                }
                Err(err) => {
                    if !manual && err.is_silent_on_boot() {
                        log::warn!("[Updater] Silent boot check skipped: {}", err.message());
                    } else {
                        let _ = tx.send(AppEvent::UpdateCheckFailed {
                            error: err.message(),
                            manual,
                        });
                    }
                }
            }
            if let Some(ctx) = egui_ctx {
                ctx.request_repaint();
            }
        });
    }

    fn spawn_apk_download(&mut self, release: UpdateRelease, egui_ctx: Option<egui::Context>) {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let updates_dir = self.updates_dir();
        let version = release.version.clone();
        let tx = self.event_tx.clone();
        let cancel_for_task = Arc::clone(&cancel_flag);
        let ctx_for_task = egui_ctx.clone();

        if let Some(modal) = &mut self.update_modal {
            modal.phase = UpdateModalPhase::Downloading {
                downloaded: 0,
                total: (release.apk_size > 0).then_some(release.apk_size),
            };
            modal.cancel_flag = Some(cancel_flag);
        } else {
            let mut modal = UpdateModalState::new(release.clone(), None);
            modal.phase = UpdateModalPhase::Downloading {
                downloaded: 0,
                total: (release.apk_size > 0).then_some(release.apk_size),
            };
            modal.cancel_flag = Some(cancel_flag);
            self.update_modal = Some(modal);
        }

        self.rt.spawn(async move {
            let dl_client = updater::build_download_http_client();
            let tx_prog = tx.clone();
            let ctx_prog = ctx_for_task.clone();
            match updater::download_apk_streaming(
                &dl_client,
                &release,
                &updates_dir,
                cancel_for_task,
                move |downloaded, total| {
                    let _ = tx_prog.send(AppEvent::UpdateDownloadProgress { downloaded, total });
                    if let Some(ctx) = &ctx_prog {
                        ctx.request_repaint();
                    }
                },
            )
            .await
            {
                Ok(apk_path) => {
                    let _ = tx.send(AppEvent::UpdateDownloadFinished { version, apk_path });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::UpdateDownloadFailed { error });
                }
            }
            if let Some(ctx) = ctx_for_task {
                ctx.request_repaint();
            }
        });
    }

    fn maybe_reopen_update_modal(&mut self) {
        if self.update_modal.is_some() {
            return;
        }
        let Some(release) = self.latest_update_release.clone() else {
            return;
        };
        let now_epoch = chrono::Utc::now().timestamp();
        if updater::should_show_auto_prompt(
            updater::CURRENT_APP_VERSION,
            &release.version,
            &self.settings.skipped_update_version,
            self.settings.update_remind_after_epoch,
            now_epoch,
        ) {
            let cached = updater::existing_downloaded_apk(&self.updates_dir(), &release);
            self.update_modal = Some(UpdateModalState::new(release, cached));
        }
    }

    fn handle_install_apk(&mut self, apk_path: &std::path::Path) {
        match android_bridge::install_apk(apk_path) {
            Ok(InstallLaunchStatus::Launched) => {
                if let Some(modal) = &mut self.update_modal {
                    modal.phase = UpdateModalPhase::ReadyToInstall {
                        apk_path: apk_path.to_path_buf(),
                        status_note: Some(
                            "Installer opened. Tap Install Now if you need to reopen it."
                                .to_string(),
                        ),
                    };
                }
            }
            Ok(InstallLaunchStatus::PermissionRequired(msg)) => {
                if let Some(modal) = &mut self.update_modal {
                    modal.phase = UpdateModalPhase::ReadyToInstall {
                        apk_path: apk_path.to_path_buf(),
                        status_note: Some(msg),
                    };
                }
            }
            Err(err) => {
                if let Some(modal) = &mut self.update_modal {
                    modal.phase = UpdateModalPhase::ReadyToInstall {
                        apk_path: apk_path.to_path_buf(),
                        status_note: Some(err),
                    };
                } else {
                    self.show_toast(err, true);
                }
            }
        }
    }

    fn spawn_drive_sync(&mut self, egui_ctx: Option<egui::Context>) {
        if self.drive_tokens.is_none() {
            return;
        }
        if self.is_syncing {
            self.sync_dirty = true;
            return;
        }
        self.is_syncing = true;
        self.pending_sync_deadline = None;

        let client = self.client.clone();
        let db = self.db.clone();
        let tokens_path = self.paths.google_drive_tokens_path.clone();
        let tx = self.event_tx.clone();

        self.rt.spawn(async move {
            let _ = tx.send(AppEvent::DriveSyncStarted);
            match google_drive::sync_library_with_drive(&client, &db, &tokens_path).await {
                Ok((summary, synced_at)) => {
                    let _ = tx.send(AppEvent::DriveSyncCompleted { summary, synced_at });
                }
                Err(err) => {
                    let msg = err.to_string();
                    google_drive::record_sync_error(&tokens_path, &msg);
                    let _ = tx.send(AppEvent::DriveSyncFailed { error: msg });
                }
            }
            if let Some(ctx) = egui_ctx {
                ctx.request_repaint();
            }
        });
    }

    fn poll_async_channels(&mut self, ctx: &egui::Context) {
        // 1. Background AppEvents
        while let Ok(ev) = self.event_rx.try_recv() {
            match ev {
                AppEvent::DiscoverLoaded {
                    category,
                    genre,
                    page,
                    items,
                    append,
                } => {
                    self.discover.is_loading = false;
                    if category == self.discover.selected_category
                        && genre == self.discover.selected_genre
                    {
                        self.discover.error_message = None;
                        self.discover.page = page;
                        if append {
                            for mut item in items {
                                let key = Self::hero_backdrop_cache_key(&item);
                                if let Some(Some(url)) = self.hero_backdrop_cache.get(&key)
                                    && !url.trim().is_empty()
                                {
                                    item.hero_backdrop_url = Some(url.clone());
                                }
                                if !self.discover.items.iter().any(|existing| {
                                    existing.tmdb_id == item.tmdb_id
                                        && existing.media_type == item.media_type
                                }) {
                                    self.discover.items.push(item);
                                }
                            }
                        } else {
                            let prev_backdrops: std::collections::HashMap<String, String> = self
                                .discover
                                .items
                                .iter()
                                .filter_map(|it| {
                                    it.hero_backdrop_url
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(|u| (Self::hero_backdrop_cache_key(it), u.to_string()))
                                })
                                .collect();
                            let mut next_items = items;
                            for it in &mut next_items {
                                let key = Self::hero_backdrop_cache_key(it);
                                if let Some(Some(u)) = self.hero_backdrop_cache.get(&key)
                                    && !u.trim().is_empty()
                                {
                                    it.hero_backdrop_url = Some(u.clone());
                                } else if let Some(u) = prev_backdrops.get(&key) {
                                    it.hero_backdrop_url = Some(u.clone());
                                }
                            }
                            self.discover.items = next_items;
                            self.discover.last_auto_fetch_len = usize::MAX;
                        }
                        self.spawn_missing_hero_backdrops(Some(ctx.clone()));
                        if self
                            .discover
                            .because_watching_shelves
                            .iter()
                            .any(|s| s.items.is_empty())
                        {
                            let _ = self.sync_because_watching_shelves();
                        }
                    }
                }
                AppEvent::DiscoverError(error) => {
                    self.discover.is_loading = false;
                    self.discover.error_message = Some(error.clone());
                    let toast_msg = if self.discover.items.is_empty() {
                        format!("Discover load failed: {error}")
                    } else {
                        format!("Refresh failed (showing cached titles): {error}")
                    };
                    self.show_toast(toast_msg, true);
                }
                AppEvent::BecauseWatchingLoaded {
                    category,
                    group_key,
                    heading_titles,
                    primary_genres,
                    mut items,
                } => {
                    let target_is_anime = category == MediaCategory::Anime;
                    items.retain(|item| {
                        let item_is_anime =
                            item.is_anime || item.category() == MediaCategory::Anime;
                        item_is_anime == target_is_anime
                    });
                    if let Some(shelf) = self
                        .discover
                        .because_watching_shelves
                        .iter_mut()
                        .find(|s| s.category == category && s.group_key == group_key)
                    {
                        shelf.heading_titles = heading_titles;
                        if !primary_genres.is_empty() {
                            shelf.primary_genres = primary_genres;
                        }
                        if !items.is_empty() || shelf.items.is_empty() {
                            shelf.items = items;
                        }
                        shelf.is_loading = false;
                    }
                }
                AppEvent::DetailsSimilarLoaded {
                    seed_tmdb_id,
                    seed_title,
                    genre,
                    items,
                } => {
                    if let Some(det) = &mut self.details
                        && (det.item.tmdb_id == seed_tmdb_id || det.item.title == seed_title)
                    {
                        det.primary_genre = Some(genre);
                        det.similar_items = items;
                        det.similar_loading = false;
                    }
                }
                AppEvent::SearchResults {
                    seq,
                    query: _,
                    items,
                    is_partial,
                    is_done,
                } => {
                    if seq == self.search_page.active_seq {
                        self.search_page.remote_results = items;
                        self.search_page.error_message = None;
                        if is_done {
                            self.search_page.is_loading = false;
                            self.search_task = None;
                        } else if is_partial {
                            self.search_page.is_loading = true;
                        }
                    }
                }
                AppEvent::DetailsLoaded { item, mut providers } => {
                    if let Some(det) = &mut self.details
                        && (det.item.tmdb_id == item.tmdb_id
                            || (!det.item.imdb_id.is_empty()
                                && det.item.imdb_id == item.imdb_id)
                            || det.item.title == item.title)
                    {
                        let mut enriched = *item;
                        if enriched
                            .resolved_tmdb_id
                            .is_none_or(|id| !crate::models::is_real_tmdb_id(id))
                            && let Some(prev_id) = det.item.resolved_tmdb_id
                            && crate::models::is_real_tmdb_id(prev_id)
                        {
                            enriched.resolved_tmdb_id = Some(prev_id);
                        }
                        if enriched
                            .hero_backdrop_url
                            .as_deref()
                            .map(str::trim)
                            .unwrap_or("")
                            .is_empty()
                            && let Some(prev_bg) = det.item.hero_backdrop_url.clone()
                        {
                            enriched.hero_backdrop_url = Some(prev_bg);
                        }
                        let season = u32::try_from(det.draft.current_season.max(1)).ok();
                        let episode = u32::try_from(det.draft.current_episode.max(1)).ok();
                        media_service::apply_resolved_cinejoy_watch_url(
                            &mut providers,
                            &enriched,
                            season,
                            episode,
                        );
                        det.apply_enriched(enriched, providers);
                    }
                }
                AppEvent::CinejoyLinkResolved {
                    imdb_id,
                    tmdb_id,
                    media_type,
                    real_tmdb_id,
                    url,
                    open_after_resolve,
                } => {
                    let mut final_url = url;
                    let mut log_title = String::new();
                    let mut log_year = String::new();
                    let mut log_imdb = imdb_id.clone();
                    let mut log_stored = tmdb_id;
                    let mut log_resolved = real_tmdb_id;
                    if let Some(det) = &mut self.details {
                        let matches_open = (!imdb_id.is_empty() && det.item.imdb_id == imdb_id)
                            || (det.item.tmdb_id == tmdb_id
                                && det.item.media_type == media_type);
                        if matches_open {
                            if let Some(id) = real_tmdb_id
                                && crate::models::is_real_tmdb_id(id)
                            {
                                det.item.resolved_tmdb_id = Some(id);
                            }
                            let season = u32::try_from(det.draft.current_season.max(1)).ok();
                            let episode = u32::try_from(det.draft.current_episode.max(1)).ok();
                            media_service::apply_resolved_cinejoy_watch_url(
                                &mut det.providers,
                                &det.item,
                                season,
                                episode,
                            );
                            final_url = media_service::build_cinejoy_watch_url(
                                &det.item,
                                det.item.resolved_tmdb_id,
                                season,
                                episode,
                            );
                            log_title = det.item.title.clone();
                            log_year = det.item.release_year.clone();
                            log_imdb = det.item.imdb_id.clone();
                            log_stored = det.item.tmdb_id;
                            log_resolved = det.item.resolved_tmdb_id;
                        }
                    }
                    if open_after_resolve {
                        log::info!(
                            "[Cinejoy] Opening URL: {} | title=\"{}\" year=\"{}\" imdb=\"{}\" stored_tmdb={} resolved_tmdb={:?}",
                            final_url,
                            log_title,
                            log_year,
                            log_imdb,
                            log_stored,
                            log_resolved
                        );
                        android_bridge::open_external_url(&final_url);
                    }
                }
                AppEvent::HeroBackdropResolved {
                    key,
                    imdb_id,
                    tmdb_id,
                    media_type,
                    backdrop_url,
                } => {
                    self.hero_backdrop_in_flight.remove(&key);
                    self.hero_backdrop_cache.insert(key.clone(), backdrop_url.clone());
                    if let Some(url) = backdrop_url.filter(|s| !s.trim().is_empty()) {
                        for it in &mut self.discover.items {
                            let same = Self::hero_backdrop_cache_key(it) == key
                                || (!imdb_id.is_empty() && it.imdb_id == imdb_id)
                                || (it.tmdb_id == tmdb_id && it.media_type == media_type);
                            if same {
                                it.hero_backdrop_url = Some(url.clone());
                            }
                        }
                        if let Some(det) = &mut self.details {
                            let same = Self::hero_backdrop_cache_key(&det.item) == key
                                || (!imdb_id.is_empty() && det.item.imdb_id == imdb_id)
                                || (det.item.tmdb_id == tmdb_id
                                    && det.item.media_type == media_type);
                            if same {
                                det.item.hero_backdrop_url = Some(url);
                            }
                        }
                    }
                    ctx.request_repaint();
                }
                AppEvent::DetailsFailed { error } => {
                    if let Some(det) = &mut self.details {
                        det.is_loading = false;
                    }
                    self.show_toast(error, true);
                }
                AppEvent::CastImdbResolved {
                    name_key,
                    imdb_id,
                    url,
                } => {
                    if let Some(id) = imdb_id
                        && crate::models::is_valid_imdb_name_id(&id)
                    {
                        self.cast_imdb_cache.insert(name_key.clone(), id.clone());
                        if let Some(det) = &mut self.details {
                            for m in &mut det.item.cast {
                                if m.name.trim().to_ascii_lowercase() == name_key
                                    && m.imdb_id.is_empty()
                                {
                                    m.imdb_id = id.clone();
                                }
                            }
                        }
                    }
                    if let Some(det) = &mut self.details
                        && det.resolving_cast_key.as_deref() == Some(name_key.as_str())
                    {
                        det.resolving_cast_key = None;
                    }
                    android_bridge::open_external_url(&url);
                }
                AppEvent::ImageDecoded {
                    url,
                    width,
                    height,
                    rgba,
                } => {
                    self.image_cache.insert_decoded(ctx, url, width, height, rgba);
                }
                AppEvent::ImageFailed { url } => {
                    self.image_cache.mark_failed(&url);
                }
                AppEvent::OAuthCompleted { email } => {
                    self.drive_tokens =
                        GoogleDriveTokens::load(&self.paths.google_drive_tokens_path);
                    self.show_toast(format!("Connected Google Drive ({email})"), false);
                    self.spawn_drive_sync(Some(ctx.clone()));
                }
                AppEvent::OAuthFailed { error } => {
                    self.show_toast(format!("Google Sign-In failed: {error}"), true);
                }
                AppEvent::DriveSyncStarted => {
                    self.is_syncing = true;
                    self.last_drive_sync_error = None;
                }
                AppEvent::DriveSyncCompleted { summary, synced_at } => {
                    self.is_syncing = false;
                    self.last_drive_sync_error = None;
                    self.drive_tokens =
                        GoogleDriveTokens::load(&self.paths.google_drive_tokens_path);
                    self.reload_library_cache();
                    self.refresh_because_watching_shelves(Some(ctx.clone()));
                    self.show_toast(
                        format!(
                            "Drive synced (+{} / ~{} / -{}) at {}",
                            summary.inserted, summary.updated, summary.deleted, synced_at
                        ),
                        false,
                    );
                    if self.sync_dirty && self.drive_tokens.is_some() {
                        self.sync_dirty = false;
                        self.spawn_drive_sync(Some(ctx.clone()));
                    }
                }
                AppEvent::DriveSyncFailed { error } => {
                    self.is_syncing = false;
                    self.last_drive_sync_error = Some(error.clone());
                    self.drive_tokens =
                        GoogleDriveTokens::load(&self.paths.google_drive_tokens_path);
                    self.show_toast(format!("Drive sync error: {error}"), true);
                    if self.sync_dirty && self.drive_tokens.is_some() {
                        self.sync_dirty = false;
                        self.spawn_drive_sync(Some(ctx.clone()));
                    }
                }
                AppEvent::ImdbDatasetRefreshed { row_count } => {
                    self.imdb_ratings_count = row_count;
                    self.show_toast(
                        format!("IMDb dataset updated ({row_count} ratings)"),
                        false,
                    );
                }
                AppEvent::UpdateAvailable { release, manual } => {
                    self.update_check_in_flight = false;
                    let rel = *release;
                    self.latest_update_release = Some(rel.clone());
                    let now_epoch = chrono::Utc::now().timestamp();
                    let should_open = manual
                        || updater::should_show_auto_prompt(
                            updater::CURRENT_APP_VERSION,
                            &rel.version,
                            &self.settings.skipped_update_version,
                            self.settings.update_remind_after_epoch,
                            now_epoch,
                        );
                    if should_open {
                        let cached = updater::existing_downloaded_apk(&self.updates_dir(), &rel);
                        self.update_modal = Some(UpdateModalState::new(rel, cached));
                    }
                }
                AppEvent::UpdateUpToDate {
                    latest_version,
                    manual,
                } => {
                    self.update_check_in_flight = false;
                    // Clean up stale APKs when already on the latest version.
                    updater::cleanup_stale_apks(&self.updates_dir(), None);
                    if manual {
                        self.show_toast(
                            format!("You are up to date (v{latest_version})"),
                            false,
                        );
                    }
                }
                AppEvent::UpdateCheckFailed { error, manual } => {
                    self.update_check_in_flight = false;
                    if manual {
                        self.show_toast(format!("Update check failed: {error}"), true);
                    } else {
                        log::warn!("[Updater] Background check failed: {error}");
                    }
                }
                AppEvent::UpdateDownloadProgress { downloaded, total } => {
                    if let Some(modal) = &mut self.update_modal
                        && matches!(modal.phase, UpdateModalPhase::Downloading { .. })
                    {
                        modal.phase = UpdateModalPhase::Downloading { downloaded, total };
                    }
                }
                AppEvent::UpdateDownloadFinished { version: _, apk_path } => {
                    if let Some(modal) = &mut self.update_modal {
                        modal.cancel_flag = None;
                        modal.cached_apk_path = Some(apk_path.clone());
                        modal.phase = UpdateModalPhase::ReadyToInstall {
                            apk_path: apk_path.clone(),
                            status_note: None,
                        };
                    }
                    self.handle_install_apk(&apk_path);
                }
                AppEvent::UpdateDownloadFailed { error } => {
                    if let Some(modal) = &mut self.update_modal {
                        modal.cancel_flag = None;
                        if error == "Download cancelled." {
                            modal.phase = UpdateModalPhase::Prompt;
                        } else {
                            modal.phase = UpdateModalPhase::Error { message: error };
                        }
                    } else {
                        self.show_toast(error, true);
                    }
                }
                AppEvent::Toast { message, is_error } => {
                    self.show_toast(message, is_error);
                }
            }
        }

        // 2. Incoming Android OAuth Redirect URI
        while let Ok(redirect_uri) = self.oauth_rx.try_recv() {
            if let Some(session) = self.pending_pkce.take() {
                match google_drive::parse_oauth_redirect(&redirect_uri, &session.state) {
                    Ok(code) => {
                        let client = self.client.clone();
                        let tokens_path = self.paths.google_drive_tokens_path.clone();
                        let tx = self.event_tx.clone();
                        let ctx_clone = ctx.clone();
                        self.rt.spawn(async move {
                            match google_drive::exchange_code_for_tokens(
                                &client,
                                &session,
                                &code,
                                &tokens_path,
                            )
                            .await
                            {
                                Ok(tokens) => {
                                    let _ = tx.send(AppEvent::OAuthCompleted {
                                        email: tokens.account_email,
                                    });
                                }
                                Err(err) => {
                                    let _ = tx.send(AppEvent::OAuthFailed {
                                        error: err.to_string(),
                                    });
                                }
                            }
                            ctx_clone.request_repaint();
                        });
                    }
                    Err(err) => {
                        self.show_toast(err.to_string(), true);
                    }
                }
            }
        }

        // 3. Android SAF Export/Import results
        while let Ok(saf_ev) = self.saf_rx.try_recv() {
            match saf_ev {
                SafBridgeEvent::ExportCompleted { success, message } => {
                    self.show_toast(message, !success);
                }
                SafBridgeEvent::ImportCompleted {
                    json_content,
                    error,
                } => {
                    if let Some(raw) = json_content {
                        match self.db.merge_remote_sync(&raw) {
                            Ok(summary) => {
                                self.reload_library_cache();
                                self.schedule_debounced_sync();
                                self.show_toast(
                                    format!(
                                        "Imported backup: +{} added, ~{} updated, -{} deleted",
                                        summary.inserted, summary.updated, summary.deleted
                                    ),
                                    false,
                                );
                            }
                            Err(err) => {
                                self.show_toast(format!("Invalid backup JSON: {err}"), true);
                            }
                        }
                    } else if let Some(err) = error {
                        self.show_toast(err, true);
                    }
                }
            }
        }

        // 4. Android Lifecycle Signals (MainEvent::Resume / Pause)
        while let Ok(sig) = self.lifecycle_rx.try_recv() {
            match sig {
                LifecycleSignal::Resume => {
                    android_bridge::reset_back_intercept_cache();
                    if self.drive_tokens.is_some() && self.settings.google_drive_auto_sync {
                        self.spawn_drive_sync(Some(ctx.clone()));
                    }
                    self.maybe_reopen_update_modal();
                }
                LifecycleSignal::Pause => {
                    if self.pending_sync_deadline.is_some()
                        && self.drive_tokens.is_some()
                        && self.settings.google_drive_auto_sync
                    {
                        self.spawn_drive_sync(Some(ctx.clone()));
                    }
                }
            }
        }

        // 5. 220ms Debounced Dedicated Search Page (with request_repaint_after fix)
        const SEARCH_DEBOUNCE: Duration = Duration::from_millis(220);
        if let Some(dirty_at) = self.search_page.dirty_at {
            let elapsed = Instant::now().saturating_duration_since(dirty_at);
            if elapsed >= SEARCH_DEBOUNCE {
                self.search_page.dirty_at = None;
                let q = self.search_page.query.trim().to_string();
                self.launch_search_query(q, Some(ctx.clone()));
            } else {
                ctx.request_repaint_after(SEARCH_DEBOUNCE - elapsed);
            }
        }

        // 6. 3.5-Second Debounced Drive Sync Timer
        if let Some(deadline) = self.pending_sync_deadline {
            let now = Instant::now();
            if now >= deadline {
                self.spawn_drive_sync(Some(ctx.clone()));
            } else {
                ctx.request_repaint_after(deadline - now);
            }
        }

        if let Some(toast) = &self.toast
            && Instant::now() >= toast.expires_at
        {
            self.toast = None;
        }
    }

    fn apply_status_change(&mut self, item: &MediaItem, status: WatchStatus, egui_ctx: Option<egui::Context>) {
        let existing = self
            .db
            .get_entry_by_identity(
                0,
                item.tmdb_id,
                &item.media_type,
                &item.imdb_id,
                &item.title,
                &item.release_year,
            )
            .ok()
            .flatten();
        let mut entry = if let Some(mut e) = existing {
            e.status = status;
            if status == WatchStatus::Watching && e.current_episode == 0 {
                e.current_episode = 1;
            }
            e.date_updated = crate::models::now_timestamp();
            e
        } else {
            item.to_library_entry(status)
        };

        if let Err(err) = self.db.upsert_library_entry(&mut entry) {
            self.show_toast(format!("Failed to save entry: {err}"), true);
            return;
        }
        self.reload_library_cache();
        self.spawn_missing_hero_backdrops(egui_ctx.clone());
        self.refresh_because_watching_shelves(egui_ctx);
        self.schedule_debounced_sync();
        self.show_toast(
            format!("{} -> {}", entry.title, entry.status.as_str()),
            false,
        );
    }

    fn remove_entry_by_identity(
        &mut self,
        row_id: i64,
        tmdb_id: i64,
        media_type: &str,
        imdb_id: &str,
        title: &str,
        release_year: &str,
        egui_ctx: Option<egui::Context>,
    ) {
        match self.db.remove_library_entry_by_identity(
            row_id,
            tmdb_id,
            media_type,
            imdb_id,
            title,
            release_year,
        ) {
            Ok(_) => {
                self.reload_library_cache();
                self.spawn_missing_hero_backdrops(egui_ctx.clone());
                self.refresh_because_watching_shelves(egui_ctx);
                self.schedule_debounced_sync();
                self.show_toast("Removed from library", false);
            }
            Err(err) => self.show_toast(format!("Remove failed: {err}"), true),
        }
    }

    fn ensure_app_logo_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureId> {
        if let Some(tex) = &self.app_logo_texture {
            return Some(tex.id());
        }
        if self.app_logo_load_failed {
            return None;
        }
        match image::load_from_memory(APP_LOGO_PNG) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                let texture_opts = egui::TextureOptions::LINEAR
                    .with_mipmap_mode(Some(egui::TextureFilter::Linear));
                let handle = ctx.load_texture("cinevault_app_logo", color_image, texture_opts);
                let id = handle.id();
                self.app_logo_texture = Some(handle);
                Some(id)
            }
            Err(err) => {
                log::warn!("[App] Failed to decode embedded app logo PNG: {err}");
                self.app_logo_load_failed = true;
                None
            }
        }
    }

    fn render_top_search_bar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        top_inset_dp: f32,
    ) {
        let top_pad = top_inset_dp.round().clamp(0.0, 64.0) as i8;
        let logo_tex_id = self.ensure_app_logo_texture(ctx);

        let header_frame = egui::Frame::NONE
            .fill(theme::BG_WINDOW)
            .inner_margin(egui::Margin {
                left: theme::HORIZONTAL_PAD as i8,
                right: 6,
                top: top_pad,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (row_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 62.0), Sense::hover());

                // Left: Gold circular film-reel vault emblem (~24dp) + bold gold "CINEVAULT" wordmark (~18sp)
                let logo_rect = Rect::from_center_size(
                    Pos2::new(row_rect.min.x + 12.0, row_rect.center().y),
                    Vec2::splat(25.0),
                );
                if let Some(tex_id) = logo_tex_id {
                    ui.painter().image(
                        tex_id,
                        logo_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    theme::paint_vault_logo_icon(ui.painter(), logo_rect, theme::PRIMARY);
                }
                let mut wordmark_job = egui::text::LayoutJob::default();
                wordmark_job.append(
                    "CINE",
                    0.0,
                    egui::text::TextFormat {
                        font_id: egui::FontId::proportional(18.0),
                        color: theme::TEXT_PRIMARY,
                        extra_letter_spacing: 2.0,
                        ..Default::default()
                    },
                );
                wordmark_job.append(
                    "VAULT",
                    0.0,
                    egui::text::TextFormat {
                        font_id: egui::FontId::proportional(18.0),
                        color: theme::PRIMARY,
                        extra_letter_spacing: 2.0,
                        ..Default::default()
                    },
                );
                let wordmark_galley = ui.painter().layout_job(wordmark_job);
                let wordmark_pos = Pos2::new(
                    logo_rect.max.x + 10.0,
                    row_rect.center().y - wordmark_galley.size().y * 0.5,
                );
                ui.painter()
                    .galley(wordmark_pos, wordmark_galley.clone(), theme::PRIMARY);
                // Crisp subtle horizontal offset overdraw for bold display weight
                ui.painter().galley(
                    Pos2::new(wordmark_pos.x + 0.65, wordmark_pos.y),
                    wordmark_galley,
                    theme::PRIMARY,
                );

                // Right: 3 distinct gold-outlined vector icons with 44dp touch targets
                let icon_box = Vec2::new(44.0, 44.0);
                let icon_gap = 2.0;
                let cy = row_rect.center().y;

                let gear_rect = Rect::from_center_size(
                    Pos2::new(row_rect.max.x - icon_box.x * 0.5, cy),
                    icon_box,
                );
                let filter_rect = Rect::from_center_size(
                    Pos2::new(gear_rect.min.x - icon_gap - icon_box.x * 0.5, cy),
                    icon_box,
                );
                let search_rect = Rect::from_center_size(
                    Pos2::new(filter_rect.min.x - icon_gap - icon_box.x * 0.5, cy),
                    icon_box,
                );

                let search_resp = ui.interact(
                    search_rect,
                    ui.scope_id().with("top_hdr_search"),
                    Sense::click(),
                );
                let filter_resp = ui.interact(
                    filter_rect,
                    ui.scope_id().with("top_hdr_filter"),
                    Sense::click(),
                );
                let gear_resp = ui.interact(
                    gear_rect,
                    ui.scope_id().with("top_hdr_settings"),
                    Sense::click(),
                );

                let search_active = self.search_page.open;
                let search_fg = if search_active || search_resp.hovered() {
                    theme::PRIMARY_HOVER
                } else {
                    theme::PRIMARY
                };
                if search_active {
                    let pill_rect = Rect::from_center_size(search_rect.center(), Vec2::splat(36.0));
                    ui.painter().rect_filled(
                        pill_rect,
                        CornerRadius::same(10),
                        theme::GOLD_GLOW_SOFT,
                    );
                }
                theme::paint_search_icon(
                    ui.painter(),
                    Rect::from_center_size(search_rect.center(), Vec2::splat(20.5)),
                    search_fg,
                );

                let filter_active = match self.active_tab {
                    ActiveTab::Library => {
                        self.library_state.status_filter.is_some()
                            || !self.library_state.search_query.is_empty()
                    }
                    ActiveTab::Discover => {
                        self.discover.selected_genre != MediaGenre::All
                            || self.discover.selected_category != MediaCategory::All
                            || !self.discover.show_filter_rows
                    }
                    ActiveTab::Settings => false,
                };
                let filter_fg = if filter_active || filter_resp.hovered() {
                    theme::PRIMARY_HOVER
                } else {
                    theme::PRIMARY
                };
                theme::paint_filter_sliders_icon(
                    ui.painter(),
                    Rect::from_center_size(filter_rect.center(), Vec2::splat(21.0)),
                    filter_fg,
                );

                let settings_active = self.active_tab == ActiveTab::Settings && self.details.is_none();
                if settings_active {
                    let pill_rect = Rect::from_center_size(gear_rect.center(), Vec2::splat(36.0));
                    ui.painter().rect_filled(
                        pill_rect,
                        CornerRadius::same(10),
                        theme::GOLD_GLOW_SOFT,
                    );
                    ui.painter().rect_stroke(
                        pill_rect,
                        CornerRadius::same(10),
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(232, 176, 75, 70)),
                        egui::StrokeKind::Inside,
                    );
                }
                let gear_fg = if settings_active || gear_resp.hovered() {
                    theme::PRIMARY_HOVER
                } else {
                    theme::PRIMARY
                };
                theme::paint_settings_icon(
                    ui.painter(),
                    Rect::from_center_size(gear_rect.center(), Vec2::splat(20.5)),
                    gear_fg,
                    settings_active,
                );

                if search_resp.clicked() {
                    self.clear_details_and_transition(ctx);
                    self.search_page.open = true;
                    self.search_page.needs_focus = true;
                    self.search_page.scroll_to_top = true;
                    self.load_recent_searches();
                    ctx.request_repaint();
                }

                if filter_resp.clicked() {
                    self.clear_details_and_transition(ctx);
                    match self.active_tab {
                        ActiveTab::Library => {
                            if !self.library_state.show_filters {
                                self.library_state.show_filters = true;
                                self.library_state.focus_filter_input = true;
                            } else {
                                self.library_state.show_filters = false;
                            }
                        }
                        ActiveTab::Discover => {
                            self.discover.show_filter_rows = !self.discover.show_filter_rows;
                        }
                        ActiveTab::Settings => {
                            self.active_tab = self.last_non_settings_tab;
                        }
                    }
                    ctx.request_repaint();
                }

                if gear_resp.clicked() {
                    self.search_page.open = false;
                    self.abort_and_bump_search_seq();
                    self.clear_details_and_transition(ctx);
                    if self.active_tab == ActiveTab::Settings {
                        self.active_tab = self.last_non_settings_tab;
                    } else {
                        self.last_non_settings_tab = self.active_tab;
                        self.active_tab = ActiveTab::Settings;
                        self.trending_list_open = false;
                    }
                    ctx.request_repaint();
                }
            });

        // Crisp 1px #232631 bottom hairline divider
        let hdr_rect = header_frame.response.rect;
        ui.painter().line_segment(
            [
                Pos2::new(hdr_rect.min.x, hdr_rect.max.y),
                Pos2::new(hdr_rect.max.x, hdr_rect.max.y),
            ],
            Stroke::new(1.0, theme::BORDER_SUBTLE),
        );
    }

    fn render_bottom_nav(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, bottom_inset_dp: f32) {
        let bottom_pad = 4 + bottom_inset_dp.round().clamp(0.0, 96.0) as i8;
        let nav_bg = theme::BG_WINDOW; // #080A0F

        let mut switch_discover_cat: Option<MediaCategory> = None;

        let frame_resp = egui::Frame::NONE
            .fill(nav_bg)
            .inner_margin(egui::Margin {
                left: 4,
                right: 4,
                top: 2,
                bottom: bottom_pad,
            })
            .show(ui, |ui| {
                ui.columns(5, |cols| {
                    let is_discover = self.active_tab == ActiveTab::Discover && self.details.is_none();
                    let nav_items: [(usize, &str, bool); 5] = [
                        (0, "Discover", is_discover && self.discover.selected_category == MediaCategory::All),
                        (1, "My Library", self.active_tab == ActiveTab::Library && self.details.is_none()),
                        (2, "Movies", is_discover && self.discover.selected_category == MediaCategory::Movie),
                        (3, "Web Series", is_discover && self.discover.selected_category == MediaCategory::WebSeries),
                        (4, "Anime", is_discover && self.discover.selected_category == MediaCategory::Anime),
                    ];

                    for (idx, label, active) in nav_items {
                        let fg = if active {
                            theme::PRIMARY
                        } else {
                            theme::TEXT_MUTED
                        };
                        let col_w = cols[idx].available_width().max(52.0);
                        let (btn_rect, btn_resp) = cols[idx]
                            .allocate_exact_size(Vec2::new(col_w, 64.0), Sense::click());

                        let icon_rect = Rect::from_center_size(
                            Pos2::new(btn_rect.center().x, btn_rect.min.y + 22.0),
                            Vec2::splat(22.0),
                        );
                        match idx {
                            0 => {
                                theme::paint_discover_icon(cols[idx].painter(), icon_rect, fg, active);
                            }
                            1 => {
                                theme::paint_library_icon(cols[idx].painter(), icon_rect, fg, active);
                            }
                            2 => {
                                theme::paint_clapperboard_icon(cols[idx].painter(), icon_rect, fg, active);
                            }
                            3 => {
                                theme::paint_tv_play_icon(cols[idx].painter(), icon_rect, fg, active);
                            }
                            _ => {
                                theme::paint_anime_mask_icon(cols[idx].painter(), icon_rect, fg, active);
                            }
                        }

                        cols[idx].painter().text(
                            Pos2::new(btn_rect.center().x, btn_rect.min.y + 46.0),
                            egui::Align2::CENTER_CENTER,
                            label,
                            egui::FontId::proportional(10.5),
                            fg,
                        );

                        if btn_resp.clicked() {
                            self.clear_details_and_transition(ctx);
                            self.trending_list_open = false;
                            if self.search_page.open {
                                self.search_page.open = false;
                                self.search_page.dirty_at = None;
                                self.search_page.is_loading = false;
                                self.abort_and_bump_search_seq();
                            }
                            match idx {
                                0 => {
                                    self.active_tab = ActiveTab::Discover;
                                    self.last_non_settings_tab = ActiveTab::Discover;
                                    switch_discover_cat = Some(MediaCategory::All);
                                }
                                1 => {
                                    self.active_tab = ActiveTab::Library;
                                    self.last_non_settings_tab = ActiveTab::Library;
                                }
                                2 => {
                                    self.active_tab = ActiveTab::Discover;
                                    self.last_non_settings_tab = ActiveTab::Discover;
                                    switch_discover_cat = Some(MediaCategory::Movie);
                                }
                                3 => {
                                    self.active_tab = ActiveTab::Discover;
                                    self.last_non_settings_tab = ActiveTab::Discover;
                                    switch_discover_cat = Some(MediaCategory::WebSeries);
                                }
                                _ => {
                                    self.active_tab = ActiveTab::Discover;
                                    self.last_non_settings_tab = ActiveTab::Discover;
                                    switch_discover_cat = Some(MediaCategory::Anime);
                                }
                            }
                            ctx.request_repaint();
                        }
                    }
                });
            });

        // Subtle #232631 top border across the full bottom navigation bar
        let rect = frame_resp.response.rect;
        ui.painter().line_segment(
            [Pos2::new(rect.min.x, rect.min.y), Pos2::new(rect.max.x, rect.min.y)],
            Stroke::new(1.0, theme::BORDER_SUBTLE),
        );

        if let Some(cat) = switch_discover_cat {
            let changed = self.discover.selected_category != cat;
            self.discover.selected_category = cat;
            self.discover.exclude_anime_in_discover = false;
            self.discover.hero_index = 0;
            self.discover.error_message = None;
            self.discover.page = 1;
            if changed || self.discover.items.is_empty() {
                self.discover.items = media_service::load_cached_discover(
                    &self.db,
                    &self.settings,
                    cat,
                    self.discover.selected_genre,
                    1,
                )
                .unwrap_or_default();
                if self.background_enabled {
                    self.spawn_missing_hero_backdrops(Some(ctx.clone()));
                    self.spawn_discover_fetch(
                        cat,
                        self.discover.selected_genre,
                        1,
                        false,
                        false,
                        Some(ctx.clone()),
                    );
                }
            }
        }
    }
    fn begin_close_details(&mut self, ctx: &egui::Context) {
        if self.details.is_none() {
            return;
        }
        let now = Instant::now();
        let screen = ctx.content_rect();
        let updated_poster = self
            .details
            .as_ref()
            .map(|d| pick_transition_poster_url(&d.item))
            .unwrap_or_default();

        match self.details_transition.as_mut() {
            Some(tr) => {
                if tr.phase == DetailsTransitionPhase::Closing {
                    return;
                }
                let cur_progress = current_transition_progress(tr, now);
                tr.phase = DetailsTransitionPhase::Closing;
                tr.active_anchor_rect = tr.return_anchor_rect;
                tr.active_anchor_rounding = tr.return_anchor_rounding;
                tr.start_progress = cur_progress.clamp(0.0, 1.0);
                tr.started_at = now;
                if !updated_poster.is_empty() {
                    tr.poster_url = updated_poster;
                }
            }
            None => {
                let fallback = fallback_details_anchor(screen);
                self.details_transition = Some(DetailsTransition {
                    phase: DetailsTransitionPhase::Closing,
                    return_anchor_rect: fallback,
                    return_anchor_rounding: 10.0,
                    active_anchor_rect: fallback,
                    active_anchor_rounding: 10.0,
                    poster_url: updated_poster,
                    start_progress: 1.0,
                    started_at: now,
                    has_real_anchor: false,
                });
            }
        }
        ctx.request_repaint();
    }
}

impl eframe::App for CineVaultApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_async_channels(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.back_repaint_ctx_registered {
            android_bridge::register_back_repaint_ctx(&ctx);
            self.back_repaint_ctx_registered = true;
        }
        if android_bridge::take_pending_back_press() {
            if !self.handle_back_navigation(Some(&ctx)) {
                android_bridge::move_task_to_back();
            }
        } else {
            #[cfg(not(target_os = "android"))]
            {
                let back_key = ctx.input(|i| i.key_pressed(egui::Key::BrowserBack));
                let esc_key = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                if back_key || esc_key {
                    let _ = self.handle_back_navigation(Some(&ctx));
                }
            }
        }
        let insets = android_bridge::safe_area_insets();
        let ppp = ctx.pixels_per_point();
        let top_pad = insets.top_dp(ppp);
        let bottom_pad = insets.bottom_dp(ppp);
        let screen_rect = ctx.content_rect();

        // Determine current container-transform transition state
        let now = Instant::now();
        let mut active_transition_frame: Option<(DetailsTransitionFrame, String, u64)> = None;
        let mut should_request_anim_repaint = false;

        if self.details.is_some()
            && let Some(tr) = self.details_transition.as_mut()
        {
            match tr.phase {
                DetailsTransitionPhase::Opening => {
                    let elapsed = now.saturating_duration_since(tr.started_at).as_secs_f32();
                    let raw_t = (elapsed / DETAILS_OPEN_DURATION.as_secs_f32()).clamp(0.0, 1.0);
                    let progress = tr.start_progress
                        + (1.0 - tr.start_progress) * details_ease_out_cubic(raw_t);
                    if raw_t >= 1.0 {
                        tr.phase = DetailsTransitionPhase::Settled;
                        self.reset_zoom_layer_transform(&ctx, self.details_scroll_epoch);
                    } else {
                        let frame = compute_details_transition_frame(
                            tr.active_anchor_rect,
                            screen_rect,
                            tr.active_anchor_rounding,
                            progress,
                        );
                        active_transition_frame =
                            Some((frame, tr.poster_url.clone(), self.details_scroll_epoch));
                        should_request_anim_repaint = true;
                    }
                }
                DetailsTransitionPhase::Closing => {
                    let elapsed = now.saturating_duration_since(tr.started_at).as_secs_f32();
                    let raw_t = (elapsed / DETAILS_CLOSE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
                    let progress = tr.start_progress * (1.0 - details_ease_out_cubic(raw_t));
                    if raw_t >= 1.0 {
                        let epoch = self.details_scroll_epoch;
                        self.details = None;
                        self.details_transition = None;
                        self.details_history.clear();
                        self.reset_zoom_layer_transform(&ctx, epoch);
                    } else {
                        let frame = compute_details_transition_frame(
                            tr.active_anchor_rect,
                            screen_rect,
                            tr.active_anchor_rounding,
                            progress,
                        );
                        active_transition_frame =
                            Some((frame, tr.poster_url.clone(), self.details_scroll_epoch));
                        should_request_anim_repaint = true;
                    }
                }
                DetailsTransitionPhase::Settled => {
                    self.reset_zoom_layer_transform(&ctx, self.details_scroll_epoch);
                }
            }
        }

        let details_animating = active_transition_frame.is_some();
        let details_settled = self.details.is_some() && !details_animating;
        let search_open = self.search_page.open && !details_settled;
        let show_home_top_bar = !details_settled
            && !search_open
            && !(self.active_tab == ActiveTab::Discover && self.trending_list_open);

        // Bottom Navigation Bar (Fixed at bottom of underlying screens & settled Details view)
        egui::Panel::bottom("mobile_bottom_nav")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                if details_animating {
                    ui.disable();
                }
                self.render_bottom_nav(ui, &ctx, bottom_pad);
            });

        // Global Top Header Bar (replaced by Search header on Search page, hidden on Details/Trending)
        let mut pending_search_action: Option<SearchPageAction> = None;
        if search_open {
            egui::Panel::top("dedicated_search_top_header")
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    if details_animating {
                        ui.disable();
                    }
                    pending_search_action =
                        render_search_header(ui, &mut self.search_page, top_pad);
                });
        } else if show_home_top_bar {
            egui::Panel::top("global_top_header")
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    if details_animating {
                        ui.disable();
                    }
                    self.render_top_search_bar(ui, &ctx, top_pad);
                });
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::central_panel(ui.style())
                    .fill(theme::BG_WINDOW)
                    .inner_margin(if details_settled {
                        egui::Margin::ZERO
                    } else {
                        egui::Margin {
                            left: theme::HORIZONTAL_PAD as i8,
                            right: theme::HORIZONTAL_PAD as i8,
                            top: if show_home_top_bar {
                                10
                            } else {
                                6 + top_pad.round().clamp(0.0, 64.0) as i8
                            },
                            bottom: 4,
                        }
                    }),
            )
            .show(ui, |ui| {
                if details_animating {
                    ui.disable();
                }

                // Optional inline toast notification banner (Details uses floating Area below)
                if !details_settled
                    && let Some(toast) = &self.toast
                {
                    let (bg, fg) = if toast.is_error {
                        (Color32::from_rgb(56, 20, 24), theme::TEXT_DANGER)
                    } else {
                        (Color32::from_rgb(20, 48, 38), theme::TEXT_SUCCESS)
                    };
                    egui::Frame::NONE
                        .fill(bg)
                        .stroke(Stroke::new(1.0, fg))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(egui::RichText::new(&toast.message).color(fg).size(12.5));
                        });
                    ui.add_space(8.0);
                }

                let scroll_salt = if details_settled {
                    egui::Id::unique(("details_scroll", self.details_scroll_epoch))
                } else if search_open {
                    egui::Id::unique("search_page_scroll")
                } else if self.active_tab == ActiveTab::Discover && self.trending_list_open {
                    egui::Id::unique("trending_list_scroll")
                } else if self.active_tab == ActiveTab::Discover {
                    egui::Id::unique("discover_scroll")
                } else if self.active_tab == ActiveTab::Library {
                    egui::Id::unique("library_scroll")
                } else {
                    egui::Id::unique("settings_scroll")
                };
                let mut scroll_area = egui::ScrollArea::vertical().id_salt(scroll_salt);
                if details_settled && self.details_scroll_to_top {
                    scroll_area = scroll_area.vertical_scroll_offset(0.0);
                    self.details_scroll_to_top = false;
                } else if search_open && self.search_page.scroll_to_top {
                    scroll_area = scroll_area.vertical_scroll_offset(0.0);
                    self.search_page.scroll_to_top = false;
                }
                scroll_area.show(ui, |ui| {
                        let rt_handle = self.rt.handle().clone();
                        let client = self.client.clone();
                        let tx = self.event_tx.clone();

                        if search_open {
                            if let Some(s_act) = render_search_body(
                                ui,
                                &mut self.search_page,
                                &self.discover.items,
                                &self.status_index,
                                &mut self.image_cache,
                                &rt_handle,
                                &client,
                                &tx,
                            ) {
                                pending_search_action = Some(s_act);
                            }
                            return;
                        }

                        if details_settled
                            && let Some(det_state) = &mut self.details
                        {
                            if let Some(det_act) = render_details_view(
                                ui,
                                det_state,
                                &self.status_index,
                                &mut self.image_cache,
                                &rt_handle,
                                &client,
                                &tx,
                                top_pad,
                            ) {
                                match det_act {
                                    DetailsAction::Back => {
                                        self.step_back_from_details(Some(&ctx));
                                    }
                                    DetailsAction::OpenDetails(next_item, origin) => {
                                        self.open_details_from_origin(
                                            next_item,
                                            origin,
                                            Some(ctx.clone()),
                                        );
                                    }
                                    DetailsAction::OpenCastImdb(member) => {
                                        let name = member.name.trim().to_string();
                                        let name_key = name.to_ascii_lowercase();
                                        if crate::models::is_valid_imdb_name_id(&member.imdb_id) {
                                            android_bridge::open_external_url(
                                                &imdb::imdb_name_url(&member.imdb_id),
                                            );
                                        } else if let Some(cached) = self
                                            .cast_imdb_cache
                                            .get(&name_key)
                                            .filter(|id| crate::models::is_valid_imdb_name_id(id))
                                        {
                                            android_bridge::open_external_url(
                                                &imdb::imdb_name_url(cached),
                                            );
                                        } else if !self.background_enabled {
                                            android_bridge::open_external_url(
                                                &imdb::imdb_name_search_url(&name),
                                            );
                                        } else if !name.is_empty() {
                                            if let Some(det) = &mut self.details {
                                                det.resolving_cast_key = Some(name_key.clone());
                                            }
                                            let c = self.client.clone();
                                            let tx = self.event_tx.clone();
                                            let ctx_clone = ctx.clone();
                                            self.rt.spawn(async move {
                                                let resolved = imdb::search_person_imdb_id(
                                                    &c,
                                                    &name,
                                                    Duration::from_secs(4),
                                                )
                                                .await
                                                .ok()
                                                .flatten();
                                                let url = resolved
                                                    .as_deref()
                                                    .map(imdb::imdb_name_url)
                                                    .unwrap_or_else(|| {
                                                        imdb::imdb_name_search_url(&name)
                                                    });
                                                let _ = tx.send(AppEvent::CastImdbResolved {
                                                    name_key,
                                                    imdb_id: resolved,
                                                    url,
                                                });
                                                ctx_clone.request_repaint();
                                            });
                                        }
                                    }
                                    DetailsAction::OpenCinejoy => {
                                        if let Some(det) = &mut self.details {
                                            let season =
                                                u32::try_from(det.draft.current_season.max(1)).ok();
                                            let episode =
                                                u32::try_from(det.draft.current_episode.max(1))
                                                    .ok();
                                            let url = media_service::build_cinejoy_watch_url(
                                                &det.item,
                                                det.item.resolved_tmdb_id,
                                                season,
                                                episode,
                                            );
                                            if url != "https://cinejoy.pk/" {
                                                media_service::apply_resolved_cinejoy_watch_url(
                                                    &mut det.providers,
                                                    &det.item,
                                                    season,
                                                    episode,
                                                );
                                                log::info!(
                                                    "[Cinejoy] Opening URL: {} | title=\"{}\" year=\"{}\" imdb=\"{}\" stored_tmdb={} resolved_tmdb={:?}",
                                                    url,
                                                    det.item.title,
                                                    det.item.release_year,
                                                    det.item.imdb_id,
                                                    det.item.tmdb_id,
                                                    det.item.resolved_tmdb_id
                                                );
                                                android_bridge::open_external_url(&url);
                                            } else if !det.item.imdb_id.trim().is_empty() {
                                                let cj_item = det.item.clone();
                                                let c = self.client.clone();
                                                let s = self.settings.clone();
                                                let tx_cj = self.event_tx.clone();
                                                let ctx_cj = ctx.clone();
                                                self.show_toast("Resolving Cinejoy link...", false);
                                                self.rt.spawn(async move {
                                                    let mut resolved =
                                                        media_service::resolve_real_tmdb_id_via_wikidata(
                                                            &c,
                                                            &cj_item.imdb_id,
                                                            &cj_item.media_type,
                                                        )
                                                        .await;
                                                    if resolved.is_none()
                                                        && !s.tmdb_api_key.trim().is_empty()
                                                    {
                                                        resolved = tokio::time::timeout(
                                                            Duration::from_secs(4),
                                                            crate::tmdb::find_tmdb_id_by_imdb(
                                                                &c,
                                                                s.tmdb_api_key.trim(),
                                                                &cj_item.imdb_id,
                                                                &cj_item.media_type,
                                                            ),
                                                        )
                                                        .await
                                                        .ok()
                                                        .and_then(Result::ok)
                                                        .flatten();
                                                    }
                                                    let final_url =
                                                        media_service::build_cinejoy_watch_url(
                                                            &cj_item, resolved, season, episode,
                                                        );
                                                    let _ = tx_cj.send(
                                                        AppEvent::CinejoyLinkResolved {
                                                            imdb_id: cj_item.imdb_id,
                                                            tmdb_id: cj_item.tmdb_id,
                                                            media_type: cj_item.media_type,
                                                            real_tmdb_id: resolved,
                                                            url: final_url,
                                                            open_after_resolve: true,
                                                        },
                                                    );
                                                    ctx_cj.request_repaint();
                                                });
                                            } else {
                                                log::info!(
                                                    "[Cinejoy] Opening URL: {} | title=\"{}\" year=\"{}\" imdb=\"{}\" stored_tmdb={} resolved_tmdb={:?}",
                                                    url,
                                                    det.item.title,
                                                    det.item.release_year,
                                                    det.item.imdb_id,
                                                    det.item.tmdb_id,
                                                    det.item.resolved_tmdb_id
                                                );
                                                android_bridge::open_external_url(&url);
                                            }
                                        }
                                    }
                                    DetailsAction::CopyTitle(title) => {
                                        let trimmed = title.trim();
                                        if !trimmed.is_empty() {
                                            #[cfg(not(target_os = "android"))]
                                            ctx.copy_text(trimmed.to_string());
                                            match android_bridge::copy_to_clipboard(trimmed) {
                                                Ok(()) => {
                                                    if let Some(det) = &mut self.details {
                                                        let deadline = Instant::now()
                                                            + Duration::from_secs(2);
                                                        det.copied_title_until = Some(deadline);
                                                    }
                                                    ctx.request_repaint_after(Duration::from_secs(
                                                        2,
                                                    ));
                                                    self.show_toast(
                                                        format!("Copied \"{}\"", trimmed),
                                                        false,
                                                    );
                                                }
                                                Err(err) => {
                                                    self.show_toast(
                                                        format!("Copy failed: {err}"),
                                                        true,
                                                    );
                                                }
                                            }
                                        }
                                    }
                                    DetailsAction::SaveEntry(mut entry) => {
                                        if let Err(err) = self.db.upsert_library_entry(&mut entry) {
                                            self.show_toast(format!("Save failed: {err}"), true);
                                        } else {
                                            if let Some(d) = &mut self.details {
                                                d.in_library = true;
                                                d.draft = entry;
                                            }
                                            self.reload_library_cache();
                                            self.refresh_because_watching_shelves(Some(
                                                ctx.clone(),
                                            ));
                                            self.schedule_debounced_sync();
                                            self.show_toast("Saved to Library", false);
                                        }
                                    }
                                    DetailsAction::RemoveEntry(entry) => {
                                        self.remove_entry_by_identity(
                                            entry.id,
                                            entry.tmdb_id,
                                            &entry.media_type,
                                            &entry.imdb_id,
                                            &entry.title,
                                            &entry.release_year,
                                            Some(ctx.clone()),
                                        );
                                        self.clear_details_and_transition(&ctx);
                                    }
                                }
                            }
                            return;
                        }

                        match self.active_tab {
                            ActiveTab::Discover if self.trending_list_open => {
                                if let Some(act) = render_trending_list_view(
                                    ui,
                                    &mut self.discover,
                                    &mut self.trending_list,
                                    &self.status_index,
                                    &mut self.image_cache,
                                    &rt_handle,
                                    &client,
                                    &tx,
                                ) {
                                    match act {
                                        TrendingListAction::Back => {
                                            self.trending_list_open = false;
                                            ctx.request_repaint();
                                        }
                                        TrendingListAction::SwitchCategory(cat, genre) => {
                                            self.discover.exclude_anime_in_discover = false;
                                            self.discover.items =
                                                media_service::load_cached_discover(
                                                    &self.db,
                                                    &self.settings,
                                                    cat,
                                                    genre,
                                                    1,
                                                )
                                                .unwrap_or_default();
                                            self.discover.error_message = None;
                                            self.discover.page = 1;
                                            self.spawn_discover_fetch(
                                                cat,
                                                genre,
                                                1,
                                                false,
                                                false,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        TrendingListAction::Retry => {
                                            self.discover.error_message = None;
                                            self.discover.page = 1;
                                            self.spawn_discover_fetch(
                                                self.discover.selected_category,
                                                self.discover.selected_genre,
                                                1,
                                                false,
                                                true,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        TrendingListAction::LoadNextPage => {
                                            let next_page = self.discover.page + 1;
                                            self.spawn_discover_fetch(
                                                self.discover.selected_category,
                                                self.discover.selected_genre,
                                                next_page,
                                                true,
                                                false,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        TrendingListAction::OpenDetails(item, origin) => {
                                            self.open_details_from_origin(
                                                item,
                                                origin,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        TrendingListAction::OpenStatusSheet(item) => {
                                            self.status_sheet_item = Some(item);
                                        }
                                        TrendingListAction::QuickAddWatchLater(item) => {
                                            self.apply_status_change(
                                                &item,
                                                WatchStatus::WatchLater,
                                                Some(ctx.clone()),
                                            );
                                        }
                                    }
                                }
                            }
                            ActiveTab::Discover => {
                                if let Some(act) = render_discover_view(
                                    ui,
                                    &mut self.discover,
                                    &self.continue_watching,
                                    &self.status_index,
                                    &mut self.image_cache,
                                    &rt_handle,
                                    &client,
                                    &tx,
                                ) {
                                    match act {
                                        DiscoverAction::SwitchFilter(cat, genre) => {
                                            self.discover.exclude_anime_in_discover = false;
                                            self.discover.items =
                                                media_service::load_cached_discover(
                                                    &self.db,
                                                    &self.settings,
                                                    cat,
                                                    genre,
                                                    1,
                                                )
                                                .unwrap_or_default();
                                            self.discover.error_message = None;
                                            self.discover.page = 1;
                                            self.spawn_missing_hero_backdrops(Some(ctx.clone()));
                                            self.spawn_discover_fetch(
                                                cat,
                                                genre,
                                                1,
                                                false,
                                                false,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        DiscoverAction::Retry => {
                                            self.discover.error_message = None;
                                            self.discover.page = 1;
                                            self.spawn_discover_fetch(
                                                self.discover.selected_category,
                                                self.discover.selected_genre,
                                                1,
                                                false,
                                                true,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        DiscoverAction::LoadNextPage => {
                                            let next_page = self.discover.page + 1;
                                            self.spawn_discover_fetch(
                                                self.discover.selected_category,
                                                self.discover.selected_genre,
                                                next_page,
                                                true,
                                                false,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        DiscoverAction::OpenTrendingList => {
                                            self.trending_list_open = true;
                                            ctx.request_repaint();
                                        }
                                        DiscoverAction::OpenGenreDiscover { category, genre } => {
                                            let (target_category, exclude_anime) =
                                                if category == MediaCategory::Anime {
                                                    (MediaCategory::Anime, false)
                                                } else {
                                                    (MediaCategory::All, true)
                                                };
                                            self.discover.selected_category = target_category;
                                            self.discover.selected_genre = genre;
                                            self.discover.exclude_anime_in_discover = exclude_anime;
                                            self.discover.hero_index = 0;
                                            self.discover.error_message = None;
                                            self.discover.page = 1;
                                            self.discover.items =
                                                media_service::load_cached_discover(
                                                    &self.db,
                                                    &self.settings,
                                                    target_category,
                                                    genre,
                                                    1,
                                                )
                                                .unwrap_or_default();
                                            self.trending_list_open = true;
                                            self.spawn_discover_fetch(
                                                target_category,
                                                genre,
                                                1,
                                                false,
                                                false,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        DiscoverAction::OpenDetails(item, origin) => {
                                            self.open_details_from_origin(
                                                item,
                                                origin,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        DiscoverAction::OpenStatusSheet(item) => {
                                            self.status_sheet_item = Some(item);
                                        }
                                        DiscoverAction::QuickAddWatchLater(item) => {
                                            self.apply_status_change(
                                                &item,
                                                WatchStatus::WatchLater,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        DiscoverAction::IncrementEpisode(entry) => {
                                            if self
                                                .db
                                                .increment_episode_by_identity(
                                                    entry.id,
                                                    entry.tmdb_id,
                                                    &entry.media_type,
                                                    &entry.imdb_id,
                                                    &entry.title,
                                                    &entry.release_year,
                                                )
                                                .is_ok()
                                            {
                                                self.reload_library_cache();
                                                self.refresh_because_watching_shelves(Some(
                                                    ctx.clone(),
                                                ));
                                                self.schedule_debounced_sync();
                                            }
                                        }
                                    }
                                }
                            }
                            ActiveTab::Library => {
                                if let Some(act) = render_library_view(
                                    ui,
                                    &mut self.library_state,
                                    &self.library_entries,
                                    &self.status_index,
                                    &mut self.image_cache,
                                    &rt_handle,
                                    &client,
                                    &tx,
                                ) {
                                    match act {
                                        LibraryAction::OpenDetails(item, origin) => {
                                            self.open_details_from_origin(
                                                item,
                                                origin,
                                                Some(ctx.clone()),
                                            );
                                        }
                                        LibraryAction::GoToDiscover => {
                                            self.active_tab = ActiveTab::Discover;
                                            self.last_non_settings_tab = ActiveTab::Discover;
                                            self.trending_list_open = false;
                                        }
                                    }
                                }
                            }
                            ActiveTab::Settings => {
                                if let Some(act) = render_settings_view(
                                    ui,
                                    &mut self.settings,
                                    self.drive_tokens.as_ref(),
                                    self.is_syncing,
                                    self.last_drive_sync_error.as_deref(),
                                    self.library_entries.len(),
                                    self.imdb_ratings_count,
                                ) {
                                    match act {
                                        SettingsAction::GoBack => {
                                            self.active_tab = self.last_non_settings_tab;
                                            self.trending_list_open = false;
                                            ctx.request_repaint();
                                        }
                                        SettingsAction::ConnectGoogleDrive => {
                                            let session = google_drive::create_pkce_session(
                                                &self.settings.google_client_id,
                                            );
                                            let auth_url =
                                                google_drive::build_oauth_authorize_url(&session);
                                            self.pending_pkce = Some(session);
                                            if let Err(err) = android_bridge::open_custom_tab(&auth_url) {
                                                self.show_toast(
                                                    format!("Browser launch failed: {err}"),
                                                    true,
                                                );
                                            }
                                        }
                                        SettingsAction::DisconnectGoogleDrive => {
                                            let _ = GoogleDriveTokens::clear(
                                                &self.paths.google_drive_tokens_path,
                                            );
                                            self.drive_tokens = None;
                                            self.last_drive_sync_error = None;
                                            self.pending_sync_deadline = None;
                                            self.show_toast("Google Drive disconnected", false);
                                        }
                                        SettingsAction::SyncNow => {
                                            self.spawn_drive_sync(Some(ctx.clone()));
                                        }
                                        SettingsAction::ExportJsonSaf => {
                                            match self.db.export_v2_json_string() {
                                                Ok(json) => {
                                                    if let Err(err) =
                                                        android_bridge::launch_saf_export(
                                                            "cinevault_backup.json",
                                                            &json,
                                                        )
                                                    {
                                                        self.show_toast(err, true);
                                                    }
                                                }
                                                Err(err) => {
                                                    self.show_toast(err.to_string(), true);
                                                }
                                            }
                                        }
                                        SettingsAction::ImportJsonSaf => {
                                            if let Err(err) = android_bridge::launch_saf_import() {
                                                self.show_toast(err, true);
                                            }
                                        }
                                        SettingsAction::RefreshImdbDataset => {
                                            self.spawn_imdb_refresh(Some(ctx.clone()));
                                            self.show_toast(
                                                "Refreshing IMDb ratings dataset in background...",
                                                false,
                                            );
                                        }
                                        SettingsAction::CheckForUpdates => {
                                            self.spawn_update_check(true, Some(ctx.clone()));
                                            self.show_toast("Checking for updates...", false);
                                        }
                                        SettingsAction::SaveSettings => {
                                            if let Err(err) =
                                                self.settings.save(&self.paths.app_settings_path)
                                            {
                                                self.show_toast(
                                                    format!("Settings save error: {err}"),
                                                    true,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    });
            });

        // Animated two-way container-transform overlay layers (Opening / Closing)
        if let Some((frame, poster_url, zoom_epoch)) = active_transition_frame
            && self.details.is_some()
        {
            let rt_handle = self.rt.handle().clone();
            let client = self.client.clone();
            let tx = self.event_tx.clone();
            let mut cancel_open_requested = false;

            // Layer 1: Full-screen dimming obsidian scrim eating taps beneath Details
            let scrim_resp = egui::Area::new(egui::Id::unique("details_zoom_scrim"))
                .order(egui::Order::Foreground)
                .fixed_pos(screen_rect.min)
                .constrain(false)
                .show(&ctx, |ui| {
                    let (rect, resp) =
                        ui.allocate_exact_size(screen_rect.size(), Sense::click());
                    ui.painter().rect_filled(
                        rect,
                        CornerRadius::ZERO,
                        Color32::from_rgba_unmultiplied(8, 10, 15, frame.scrim_alpha),
                    );
                    resp
                });

            if scrim_resp.inner.clicked() {
                let is_opening = self
                    .details_transition
                    .as_ref()
                    .is_some_and(|t| t.phase == DetailsTransitionPhase::Opening);
                if is_opening
                    && let Some(pos) = scrim_resp.inner.interact_pointer_pos()
                {
                    let local_back = Rect::from_center_size(
                        Pos2::new(screen_rect.min.x + 14.0 + 18.0, screen_rect.min.y + top_pad + 28.0),
                        Vec2::splat(48.0),
                    );
                    let scaled_back = Rect::from_min_size(
                        Pos2::new(
                            frame.cur_rect.min.x + (local_back.min.x - screen_rect.min.x) * frame.scale,
                            frame.cur_rect.min.y + (local_back.min.y - screen_rect.min.y) * frame.scale,
                        ),
                        local_back.size() * frame.scale,
                    );
                    if scaled_back.expand(12.0).contains(pos) || !frame.cur_rect.contains(pos) {
                        cancel_open_requested = true;
                    }
                }
            }

            // Layer 2: Scaled & clipped Details container (uniform scale, zero warping)
            let local_clip_rect = Rect::from_min_size(
                screen_rect.min,
                Vec2::new(screen_rect.width(), frame.local_clip_h),
            );
            let local_rounding = CornerRadius::same(
                (frame.cur_rounding / frame.scale).round().clamp(0.0, 48.0) as u8,
            );
            let zoom_area_resp =
                egui::Area::new(egui::Id::unique(("details_zoom_layer", zoom_epoch)))
                    .order(egui::Order::Foreground)
                    .fixed_pos(screen_rect.min)
                    .constrain(false)
                    .interactable(false)
                    .show(&ctx, |ui| {
                        ui.set_min_size(screen_rect.size());
                        ui.set_max_size(screen_rect.size());
                        ui.set_clip_rect(local_clip_rect);
                        ui.painter()
                            .rect_filled(local_clip_rect, local_rounding, theme::BG_WINDOW);

                        let mut scroll_area = egui::ScrollArea::vertical()
                            .id_salt(egui::Id::unique(("details_scroll", zoom_epoch)));
                        if self.details_scroll_to_top {
                            scroll_area = scroll_area.vertical_scroll_offset(0.0);
                            self.details_scroll_to_top = false;
                        }
                        if let Some(det_state) = &mut self.details {
                            scroll_area.show(ui, |ui| {
                                let _ = render_details_view(
                                    ui,
                                    det_state,
                                    &self.status_index,
                                    &mut self.image_cache,
                                    &rt_handle,
                                    &client,
                                    &tx,
                                    top_pad,
                                );
                            });
                        }
                    });
            ctx.move_to_top(zoom_area_resp.response.layer_id);
            ctx.set_transform_layer(
                zoom_area_resp.response.layer_id,
                egui::emath::TSTransform::new(frame.translation, frame.scale),
            );

            // Layer 3: Crossfade poster artwork overlay in screen space (first ~45% open / last ~45% close)
            if frame.poster_alpha > 0 {
                let overlay_resp =
                    egui::Area::new(egui::Id::unique("details_zoom_poster_overlay"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(frame.cur_rect.min)
                        .constrain(false)
                        .interactable(false)
                        .show(&ctx, |ui| {
                            let rounding = CornerRadius::same(
                                frame.cur_rounding.round().clamp(0.0, 48.0) as u8,
                            );
                            let r = frame.cur_rect;
                            let tint = Color32::from_rgba_unmultiplied(
                                255,
                                255,
                                255,
                                frame.poster_alpha,
                            );
                            let tex_opt = if !poster_url.is_empty() {
                                self.image_cache.get_or_request_sized(
                                    &poster_url,
                                    &rt_handle,
                                    &client,
                                    &tx,
                                    &ctx,
                                )
                            } else {
                                None
                            };
                            if let Some((tex_id, tex_size)) = tex_opt {
                                let uv = theme::aspect_fill_uv(tex_size, r.size());
                                egui::Image::new(egui::load::SizedTexture::new(tex_id, tex_size))
                                    .uv(uv)
                                    .corner_radius(rounding)
                                    .tint(tint)
                                    .paint_at(ui, r);
                            } else {
                                ui.painter().rect_filled(
                                    r,
                                    rounding,
                                    Color32::from_rgba_unmultiplied(
                                        theme::BG_CARD.r(),
                                        theme::BG_CARD.g(),
                                        theme::BG_CARD.b(),
                                        frame.poster_alpha,
                                    ),
                                );
                            }
                        });
                ctx.move_to_top(overlay_resp.response.layer_id);
            }

            if cancel_open_requested {
                self.begin_close_details(&ctx);
            }
        }

        if should_request_anim_repaint {
            ctx.request_repaint();
        }

        // Floating toast overlay when Details View is open so the full-bleed backdrop stays flush
        if details_settled
            && let Some(toast) = &self.toast
        {
            let (bg, fg) = if toast.is_error {
                (Color32::from_rgb(56, 20, 24), theme::TEXT_DANGER)
            } else {
                (Color32::from_rgb(20, 48, 38), theme::TEXT_SUCCESS)
            };
            let max_w = (ctx.content_rect().width() - 28.0).clamp(200.0, 420.0);
            egui::Area::new(egui::Id::unique("details_floating_toast"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -(76.0 + bottom_pad)))
                .show(&ctx, |ui| {
                    egui::Frame::NONE
                        .fill(bg)
                        .stroke(Stroke::new(1.0, fg))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_max_width(max_w);
                            ui.label(egui::RichText::new(&toast.message).color(fg).size(12.5));
                        });
                });
        }

        if let Some(s_act) = pending_search_action {
            self.handle_search_page_action(s_act, &ctx);
        }

        // Touch-friendly 5-status bottom sheet popup
        if let Some(sheet_item) = self.status_sheet_item.clone() {
            let current = self.status_index.status_for(
                sheet_item.tmdb_id,
                &sheet_item.media_type,
                &sheet_item.imdb_id,
            );
            if let Some(sheet_act) = render_status_bottom_sheet(&ctx, &sheet_item, current) {
                match sheet_act {
                    StatusSheetAction::SetStatus(item, status) => {
                        self.apply_status_change(&item, status, Some(ctx.clone()));
                        self.status_sheet_item = None;
                    }
                    StatusSheetAction::Remove(item) => {
                        self.remove_entry_by_identity(
                            0,
                            item.tmdb_id,
                            &item.media_type,
                            &item.imdb_id,
                            &item.title,
                            &item.release_year,
                            Some(ctx.clone()),
                        );
                        self.status_sheet_item = None;
                    }
                    StatusSheetAction::Close => {
                        self.status_sheet_item = None;
                    }
                }
            }
        }

        // Noir Gold GitHub Release Update Modal
        if let Some(modal_action) = self
            .update_modal
            .as_ref()
            .and_then(|state| render_update_modal(&ctx, state))
        {
            match modal_action {
                UpdateModalAction::StartDownload => {
                    if let Some(release) = self.update_modal.as_ref().map(|m| m.release.clone()) {
                        self.spawn_apk_download(release, Some(ctx.clone()));
                    }
                }
                UpdateModalAction::CancelDownload => {
                    if let Some(flag) = self
                        .update_modal
                        .as_ref()
                        .and_then(|m| m.cancel_flag.as_ref())
                    {
                        flag.store(true, AtomicOrdering::Relaxed);
                    }
                }
                UpdateModalAction::InstallNow(apk_path) => {
                    self.handle_install_apk(&apk_path);
                }
                UpdateModalAction::OpenReleasePage(url) => {
                    if !url.is_empty() {
                        android_bridge::open_external_url(&url);
                    }
                }
                UpdateModalAction::RemindLater => {
                    self.settings.update_remind_after_epoch =
                        chrono::Utc::now().timestamp() + updater::REMIND_LATER_SECONDS;
                    if let Err(err) = self.settings.save(&self.paths.app_settings_path) {
                        self.show_toast(format!("Settings save error: {err}"), true);
                    }
                    self.update_modal = None;
                }
                UpdateModalAction::SkipVersion => {
                    if let Some(ver) = self
                        .update_modal
                        .as_ref()
                        .map(|m| m.release.version.clone())
                    {
                        self.settings.skipped_update_version = ver;
                        if let Err(err) = self.settings.save(&self.paths.app_settings_path) {
                            self.show_toast(format!("Settings save error: {err}"), true);
                        }
                    }
                    self.update_modal = None;
                }
                UpdateModalAction::Close => {
                    self.update_modal = None;
                }
            }
        }

        let intercept_back = self.can_go_back() || self.has_transient_back_target(&ctx);
        android_bridge::set_back_intercept_enabled(intercept_back);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::WatchStatus;

    #[test]
    fn headless_egui_renders_discover_library_details_and_settings() {
        let dir = std::env::temp_dir().join("cinevault_ui_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();

        let mut entry = LibraryEntry {
            tmdb_id: 42,
            media_type: "tv".into(),
            title: "Severance".into(),
            status: WatchStatus::Watching,
            current_season: 1,
            current_episode: 4,
            paused_at_seconds: 615,
            total_seasons: 2,
            season_episode_counts: vec![9, 10],
            date_added: "2026-10-01T00:00:00Z".into(),
            date_updated: "2026-10-02T00:00:00Z".into(),
            ..Default::default()
        };
        db.upsert_library_entry(&mut entry).unwrap();

        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);
        let mut app = CineVaultApp::with_parts(paths, db, Some(ctx.clone()), false);
        app.discover.items = vec![entry.to_media_item()];

        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };

        // Pass 1: Discover
        let mut out = ctx.run_ui(raw_input.clone(), |ui| {
            let _ = render_discover_view(
                ui,
                &mut app.discover,
                &app.continue_watching,
                &app.status_index,
                &mut app.image_cache,
                app.rt.handle(),
                &app.client,
                &app.event_tx,
            );
        });
        out.textures_delta.clear();

        // Pass 2: Library
        let mut out = ctx.run_ui(raw_input.clone(), |ui| {
            let _ = render_library_view(
                ui,
                &mut app.library_state,
                &app.library_entries,
                &app.status_index,
                &mut app.image_cache,
                app.rt.handle(),
                &app.client,
                &app.event_tx,
            );
        });
        out.textures_delta.clear();

        // Pass 3: Details + Status Bottom Sheet
        app.open_details_for(entry.to_media_item(), None);
        let mut out = ctx.run_ui(raw_input.clone(), |ui| {
            if let Some(det) = &mut app.details {
                let _ = render_details_view(
                    ui,
                    det,
                    &app.status_index,
                    &mut app.image_cache,
                    app.rt.handle(),
                    &app.client,
                    &app.event_tx,
                    0.0,
                );
            }
            let _ = render_status_bottom_sheet(
                ui.ctx(),
                &entry.to_media_item(),
                Some(WatchStatus::Watching),
            );
        });
        out.textures_delta.clear();

        // Pass 4: Settings + Top Bar + Bottom Nav
        let mut out = ctx.run_ui(raw_input.clone(), |ui| {
            let _ = app.render_top_search_bar(ui, &ctx, 0.0);
            let _ = render_settings_view(
                ui,
                &mut app.settings,
                app.drive_tokens.as_ref(),
                app.is_syncing,
                app.last_drive_sync_error.as_deref(),
                app.library_entries.len(),
                app.imdb_ratings_count,
            );
            app.render_bottom_nav(ui, &ctx, 0.0);
        });
        out.textures_delta.clear();

        // Pass 5: Screen 2 Trending & Popular List View + Discover error fallback UI
        let mut out = ctx.run_ui(raw_input.clone(), |ui| {
            let _ = render_trending_list_view(
                ui,
                &mut app.discover,
                &mut app.trending_list,
                &app.status_index,
                &mut app.image_cache,
                app.rt.handle(),
                &app.client,
                &app.event_tx,
            );
        });
        out.textures_delta.clear();

        app.discover.items.clear();
        app.discover.is_loading = false;
        app.discover.error_message = Some("Test network error".into());
        let mut out = ctx.run_ui(raw_input, |ui| {
            let _ = render_discover_view(
                ui,
                &mut app.discover,
                &app.continue_watching,
                &app.status_index,
                &mut app.image_cache,
                app.rt.handle(),
                &app.client,
                &app.event_tx,
            );
        });
        out.textures_delta.clear();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_loads_cached_items_from_sqlite_immediately() {
        let dir = std::env::temp_dir().join("cinevault_discover_cache_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();
        let settings = AppSettings::default();

        let cached_item = MediaItem {
            tmdb_id: 10015239678,
            media_type: "movie".into(),
            title: "Dune: Part Two".into(),
            imdb_id: "tt15239678".into(),
            ..Default::default()
        };
        let key = media_service::discover_cache_key(
            &settings,
            MediaCategory::All,
            MediaGenre::All,
            1,
        );
        db.set_discover_cache(&key, &serde_json::to_string(&vec![cached_item]).unwrap())
            .unwrap();

        let app = CineVaultApp::with_parts(paths, db, None, false);
        assert_eq!(app.discover.items.len(), 1);
        assert_eq!(app.discover.items[0].title, "Dune: Part Two");
        assert!(!app.discover.is_loading);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn library_filter_matches_title_genre_and_notes_and_increments_episode() {
        let dir = std::env::temp_dir().join("cinevault_library_filter_ep_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();

        let mut known_anime = LibraryEntry {
            tmdb_id: 1001,
            media_type: "tv".into(),
            is_anime: true,
            title: "Long Sample Anime Title That Wraps Across Two Lines Easily".into(),
            original_title: "Original JP Name".into(),
            genres: vec!["Action".into(), "Fantasy".into()],
            personal_notes: "Watch with friends on Friday".into(),
            release_year: "2024".into(),
            imdb_rating: 8.6,
            status: WatchStatus::Watching,
            current_season: 1,
            current_episode: 3,
            total_seasons: 1,
            season_episode_counts: vec![12],
            date_added: "2026-10-03T00:00:00Z".into(),
            date_updated: "2026-10-03T00:00:00Z".into(),
            ..Default::default()
        };
        let mut unknown_series = LibraryEntry {
            tmdb_id: 1002,
            media_type: "tv".into(),
            is_anime: false,
            title: "Ongoing Mystery Show".into(),
            genres: vec!["Mystery".into(), "Drama".into()],
            personal_notes: "Great cinematography".into(),
            release_year: "2025".into(),
            imdb_rating: 8.1,
            status: WatchStatus::WatchLater,
            current_season: 1,
            current_episode: 0,
            total_seasons: 1,
            total_episodes: 0,
            date_added: "2026-10-02T00:00:00Z".into(),
            date_updated: "2026-10-02T00:00:00Z".into(),
            ..Default::default()
        };
        let mut movie_entry = LibraryEntry {
            tmdb_id: 1003,
            media_type: "movie".into(),
            is_anime: false,
            title: "Midnight Heist".into(),
            genres: vec!["Thriller".into()],
            personal_notes: "Rewatch director cut".into(),
            release_year: "2023".into(),
            runtime: 135,
            imdb_rating: 7.9,
            status: WatchStatus::Completed,
            date_added: "2026-10-01T00:00:00Z".into(),
            date_updated: "2026-10-01T00:00:00Z".into(),
            ..Default::default()
        };

        db.upsert_library_entry(&mut known_anime).unwrap();
        db.upsert_library_entry(&mut unknown_series).unwrap();
        db.upsert_library_entry(&mut movie_entry).unwrap();

        // Filter matching: title, original_title, genre, personal_notes
        assert!(crate::ui::library::entry_matches_filter(&known_anime, None, "long sample"));
        assert!(crate::ui::library::entry_matches_filter(&known_anime, None, "original jp"));
        assert!(crate::ui::library::entry_matches_filter(&known_anime, None, "fantasy"));
        assert!(crate::ui::library::entry_matches_filter(&known_anime, None, "friday"));
        assert!(!crate::ui::library::entry_matches_filter(&known_anime, None, "thriller"));
        assert!(crate::ui::library::entry_matches_filter(
            &movie_entry,
            Some(WatchStatus::Completed),
            "director cut"
        ));
        assert!(!crate::ui::library::entry_matches_filter(
            &movie_entry,
            Some(WatchStatus::Watching),
            "director cut"
        ));

        // +1 Ep persistence: known total episodes
        let mut updated = known_anime.clone();
        updated.increment_episode();
        assert_eq!(updated.current_episode, 4);
        db.upsert_library_entry(&mut updated).unwrap();
        let persisted = db.get_entry(1001, "tv").unwrap().unwrap();
        assert_eq!(persisted.current_episode, 4);

        // +1 Ep persistence: unknown total episodes (0)
        let mut updated_unknown = unknown_series.clone();
        updated_unknown.increment_episode();
        assert_eq!(updated_unknown.current_episode, 1);
        db.upsert_library_entry(&mut updated_unknown).unwrap();
        let persisted_unknown = db.get_entry(1002, "tv").unwrap().unwrap();
        assert_eq!(persisted_unknown.current_episode, 1);
        assert_eq!(persisted_unknown.episodes_in_current_season(), 0);

        // Headless 3-column Library poster grid render with all 3 entry types + sort menu
        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);
        let mut app = CineVaultApp::with_parts(paths, db, Some(ctx.clone()), false);
        app.library_state.sort_menu_open = true;
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw_input, |ui| {
            let _ = render_library_view(
                ui,
                &mut app.library_state,
                &app.library_entries,
                &app.status_index,
                &mut app.image_cache,
                app.rt.handle(),
                &app.client,
                &app.event_tx,
            );
        });
        out.textures_delta.clear();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_comma_format_states_and_zero_non_ascii_icons() {
        assert_eq!(crate::ui::settings_view::format_with_commas(0), "0");
        assert_eq!(crate::ui::settings_view::format_with_commas(999), "999");
        assert_eq!(crate::ui::settings_view::format_with_commas(1000), "1,000");
        assert_eq!(
            crate::ui::settings_view::format_with_commas(1747641),
            "1,747,641"
        );

        let dir = std::env::temp_dir().join("cinevault_settings_redesign_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();
        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);
        let mut app = CineVaultApp::with_parts(paths, db, Some(ctx.clone()), false);
        app.active_tab = ActiveTab::Settings;
        app.last_non_settings_tab = ActiveTab::Library;
        app.settings.streaming_region = "IN".into();
        app.imdb_ratings_count = 1747641;

        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };

        // Pass 1: Disconnected + Developer Options OFF
        let mut out = ctx.run_ui(raw_input.clone(), |ui| {
            let _ = app.render_top_search_bar(ui, &ctx, 0.0);
            let _ = render_settings_view(
                ui,
                &mut app.settings,
                None,
                false,
                Some("HTTP 401 unauthorized"),
                app.library_entries.len(),
                app.imdb_ratings_count,
            );
            app.render_bottom_nav(ui, &ctx, 0.0);
        });
        out.textures_delta.clear();

        // Pass 2: Connected + Developer Options ON + open region menu
        let tokens = GoogleDriveTokens {
            account_email: "test@example.com".into(),
            last_synced_at: "2026-12-26T15:00:00Z".into(),
            access_token: "tok".into(),
            ..Default::default()
        };
        app.settings.developer_options_enabled = true;
        app.settings.google_drive_auto_sync = false;
        app.settings.omdb_api_key = "omdb_secret".into();
        app.settings.tmdb_api_key = "tmdb_secret".into();
        app.settings.google_client_id = "client-id.apps.googleusercontent.com".into();
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::unique("settings_region_menu_open"), true);
        });
        let mut out = ctx.run_ui(raw_input, |ui| {
            let _ = render_settings_view(
                ui,
                &mut app.settings,
                Some(&tokens),
                false,
                Some("Network timeout"),
                app.library_entries.len(),
                app.imdb_ratings_count,
            );
        });
        out.textures_delta.clear();

        // Confirm zero non-ASCII icon characters in settings_view.rs, search_view.rs, and app.rs code
        for path in [
            "src/ui/settings_view.rs",
            "src/ui/search_view.rs",
            "src/ui/app.rs",
        ] {
            let src = std::fs::read_to_string(path).unwrap();
            for (idx, line) in src.lines().enumerate() {
                let code = line.split("//").next().unwrap_or("");
                for ch in code.chars() {
                    assert!(
                        ch.is_ascii(),
                        "Non-ASCII char U+{:04X} found in {}:{}",
                        ch as u32,
                        path,
                        idx + 1
                    );
                }
            }
        }
        // Confirm zero non-ASCII icon characters in theme.rs code (outside doc comments)
        let theme_src = std::fs::read_to_string("src/ui/theme.rs").unwrap();
        for (idx, line) in theme_src.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for ch in code.chars() {
                assert!(
                    ch.is_ascii(),
                    "Non-ASCII char U+{:04X} found in src/ui/theme.rs:{}",
                    ch as u32,
                    idx + 1
                );
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_watching_titles_dedups_and_joins_cleanly() {
        assert_eq!(format_watching_titles(&[]), "");
        assert_eq!(format_watching_titles(&["Dune: Part Two".into()]), "Dune: Part Two");
        assert_eq!(
            format_watching_titles(&["X".into(), "Y".into()]),
            "X & Y"
        );
        assert_eq!(
            format_watching_titles(&["X".into(), "Y".into(), "Z".into()]),
            "X, Y & Z"
        );
        assert_eq!(
            format_watching_titles(&["A".into(), "b".into(), "B".into(), "C".into(), "D".into()]),
            "A, b, C & D"
        );
    }

    #[test]
    fn because_watching_shelves_group_by_category_order_and_render_headless() {
        let dir = std::env::temp_dir().join("cinevault_bw_groups_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();

        let make_watching = |tmdb: i64, mt: &str, anime: bool, title: &str, imdb: &str, ts: &str| {
            LibraryEntry {
                tmdb_id: tmdb,
                media_type: mt.into(),
                is_anime: anime,
                title: title.into(),
                imdb_id: imdb.into(),
                status: WatchStatus::Watching,
                date_added: ts.into(),
                date_updated: ts.into(),
                ..Default::default()
            }
        };

        // Case 1: Dune (Movie, newer) + The Mentalist (WebSeries, older) -> 2 shelves ordered by date_updated DESC
        let mut dune = make_watching(1, "movie", false, "Dune: Part Two", "tt15239678", "2026-12-20T10:00:00Z");
        let mut mentalist = make_watching(2, "tv", false, "The Mentalist", "tt1196946", "2026-12-19T10:00:00Z");
        mentalist.genres = vec!["Crime".into(), "Mystery".into()];
        db.upsert_library_entry(&mut dune).unwrap();
        db.upsert_library_entry(&mut mentalist).unwrap();

        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);
        let mut app = CineVaultApp::with_parts(paths, db.clone(), Some(ctx.clone()), false);
        assert_eq!(app.discover.because_watching_shelves.len(), 2);
        assert_eq!(app.discover.because_watching_shelves[0].category, MediaCategory::Movie);
        assert_eq!(app.discover.because_watching_shelves[0].heading_titles, "Dune: Part Two");
        assert_eq!(app.discover.because_watching_shelves[1].category, MediaCategory::WebSeries);
        assert_eq!(app.discover.because_watching_shelves[1].heading_titles, "The Mentalist");

        // Headless render with 2 active shelves (one loading, one with items) must not panic
        app.discover.because_watching_shelves[0].is_loading = true;
        app.discover.because_watching_shelves[1].items = vec![MediaItem {
            tmdb_id: 99,
            media_type: "tv".into(),
            title: "Sherlock".into(),
            imdb_id: "tt1475582".into(),
            genres: vec!["Crime".into()],
            ..Default::default()
        }];
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw_input, |ui| {
            let _ = render_discover_view(
                ui,
                &mut app.discover,
                &app.continue_watching,
                &app.status_index,
                &mut app.image_cache,
                app.rt.handle(),
                &app.client,
                &app.event_tx,
            );
        });
        out.textures_delta.clear();

        // Case 2: Adding a 2nd Web Series X (newest) keeps 2 shelves with X & The Mentalist first
        let mut show_x = make_watching(3, "tv", false, "Show X", "tt1111111", "2026-12-21T10:00:00Z");
        db.upsert_library_entry(&mut show_x).unwrap();
        app.reload_library_cache();
        assert_eq!(app.discover.because_watching_shelves.len(), 2);
        assert_eq!(app.discover.because_watching_shelves[0].category, MediaCategory::WebSeries);
        assert_eq!(
            app.discover.because_watching_shelves[0].heading_titles,
            "Show X & The Mentalist"
        );
        assert_eq!(app.discover.because_watching_shelves[1].category, MediaCategory::Movie);

        // Case 3: Adding Anime A + Anime movie B creates a 3rd Anime shelf (A & B)
        let mut anime_a = make_watching(4, "tv", true, "Anime A", "tt2222222", "2026-12-22T10:00:00Z");
        let mut anime_b = make_watching(5, "movie", true, "Anime B", "tt3333333", "2026-12-21T15:00:00Z");
        db.upsert_library_entry(&mut anime_a).unwrap();
        db.upsert_library_entry(&mut anime_b).unwrap();
        app.reload_library_cache();
        assert_eq!(app.discover.because_watching_shelves.len(), 3);
        assert_eq!(app.discover.because_watching_shelves[0].category, MediaCategory::Anime);
        assert_eq!(app.discover.because_watching_shelves[0].heading_titles, "Anime A & Anime B");
        assert_eq!(app.discover.because_watching_shelves[1].category, MediaCategory::WebSeries);
        assert_eq!(app.discover.because_watching_shelves[2].category, MediaCategory::Movie);

        // Empty/failed BecauseWatchingLoaded event must still clear is_loading = false
        app.discover.because_watching_shelves[2].is_loading = true;
        let movie_key = app.discover.because_watching_shelves[2].group_key.clone();
        let _ = app.event_tx.send(AppEvent::BecauseWatchingLoaded {
            category: MediaCategory::Movie,
            group_key: movie_key,
            heading_titles: "Dune: Part Two".into(),
            primary_genres: Vec::new(),
            items: Vec::new(),
        });
        app.poll_async_channels(&ctx);
        assert!(!app.discover.because_watching_shelves[2].is_loading);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_details_isolates_scroll_and_resets_to_top_once() {
        let dir = std::env::temp_dir().join("cinevault_details_scroll_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();

        let item1 = MediaItem {
            tmdb_id: 101,
            media_type: "movie".into(),
            title: "First Movie".into(),
            ..Default::default()
        };
        let item2 = MediaItem {
            tmdb_id: 102,
            media_type: "tv".into(),
            title: "Second Series".into(),
            ..Default::default()
        };

        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);
        let mut app = CineVaultApp::with_parts(paths, db, Some(ctx.clone()), false);
        assert_eq!(app.details_scroll_epoch, 0);
        assert!(!app.details_scroll_to_top);

        // Simulate Discover previously scrolled down, then open first Details item
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };
        app.open_details_for(item1, Some(ctx.clone()));
        assert_eq!(app.details_scroll_epoch, 1);
        assert!(app.details_scroll_to_top);

        // Simulate the exact CentralPanel ScrollArea selection & one-shot reset
        let mut out = ctx.run_ui(raw_input.clone(), |ui| {
            let mut scroll_area = egui::ScrollArea::vertical()
                .id_salt(egui::Id::unique(("details_scroll", app.details_scroll_epoch)));
            if app.details.is_some() && app.details_scroll_to_top {
                scroll_area = scroll_area.vertical_scroll_offset(0.0);
                app.details_scroll_to_top = false;
            }
            let scroll_out = scroll_area.show(ui, |ui| {
                if let Some(det) = &mut app.details {
                    let _ = render_details_view(
                        ui,
                        det,
                        &app.status_index,
                        &mut app.image_cache,
                        app.rt.handle(),
                        &app.client,
                        &app.event_tx,
                        0.0,
                    );
                }
            });
            assert_eq!(scroll_out.state.clamped_offset().y, 0.0);
        });
        out.textures_delta.clear();
        assert!(!app.details_scroll_to_top);

        // Opening a second item from inside Details ("More in {Genre}") bumps epoch & resets again
        app.open_details_for(item2, Some(ctx.clone()));
        assert_eq!(app.details_scroll_epoch, 2);
        assert!(app.details_scroll_to_top);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn details_transition_frame_math_and_fallback_anchor() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0));
        let anchor = Rect::from_min_size(Pos2::new(20.0, 300.0), Vec2::new(110.0, 165.0));

        // Start (progress = 0.0)
        let f0 = compute_details_transition_frame(anchor, screen, 10.0, 0.0);
        assert_eq!(f0.cur_rect, anchor);
        assert_eq!(f0.cur_rounding, 10.0);
        assert_eq!(f0.scrim_alpha, 0);
        assert_eq!(f0.poster_alpha, 255);

        // End (progress = 1.0)
        let f1 = compute_details_transition_frame(anchor, screen, 10.0, 1.0);
        assert_eq!(f1.cur_rect, screen);
        assert_eq!(f1.scale, 1.0);
        assert_eq!(f1.translation, Vec2::ZERO);
        assert_eq!(f1.cur_rounding, 0.0);
        assert_eq!(f1.poster_alpha, 0);

        // Mid-transition (progress = 0.5)
        let fm = compute_details_transition_frame(anchor, screen, 10.0, 0.5);
        assert!(fm.cur_rect.width() > anchor.width() && fm.cur_rect.width() < screen.width());
        assert!(fm.cur_rect.height() > anchor.height() && fm.cur_rect.height() < screen.height());
        assert!(fm.scale > 0.0 && fm.scale < 1.0);
        assert!((fm.local_clip_h * fm.scale - fm.cur_rect.height()).abs() < 0.01);

        // Fallback anchor when given zero-sized / off-screen rect
        let bad = Rect::from_min_size(Pos2::new(-5000.0, -5000.0), Vec2::ZERO);
        let ff = compute_details_transition_frame(bad, screen, 10.0, 0.0);
        assert!(ff.cur_rect.width().is_finite() && ff.cur_rect.width() > 0.0);
        assert!((ff.cur_rect.center().x - screen.center().x).abs() < 0.01);
        assert!((ff.cur_rect.center().y - screen.center().y).abs() < 0.01);
    }

    #[test]
    fn details_open_close_reversal_and_headless_anim_render() {
        let dir = std::env::temp_dir().join("cinevault_details_zoom_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();

        let item = MediaItem {
            tmdb_id: 202,
            media_type: "movie".into(),
            title: "Zoom Movie".into(),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);
        let mut app = CineVaultApp::with_parts(paths, db, Some(ctx.clone()), false);

        // Prime screen_rect via one initial frame
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };
        let mut init_out = ctx.run_ui(raw_input.clone(), |ui| {
            eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest());
        });
        init_out.textures_delta.clear();

        // Open with real anchor rect
        let anchor = Rect::from_min_size(Pos2::new(16.0, 260.0), Vec2::new(112.0, 168.0));
        app.open_details_from_rect(item, Some(anchor), 10.0, Some(ctx.clone()));
        assert!(app.details.is_some());
        assert_eq!(
            app.details_transition.as_ref().map(|t| t.phase),
            Some(DetailsTransitionPhase::Opening)
        );

        // Render one frame mid-opening without panicking
        if let Some(tr) = app.details_transition.as_mut() {
            tr.started_at = Instant::now() - Duration::from_millis(120);
        }
        let mut open_out = ctx.run_ui(raw_input.clone(), |ui| {
            eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest());
        });
        open_out.textures_delta.clear();

        // Interrupt mid-flight with Back -> switches smoothly to Closing with 0 < start_progress <= 1
        app.begin_close_details(&ctx);
        let tr = app.details_transition.as_ref().unwrap();
        assert_eq!(tr.phase, DetailsTransitionPhase::Closing);
        assert!(tr.start_progress > 0.0 && tr.start_progress <= 1.0);

        // Finish closing -> clears details and details_transition
        if let Some(tr_mut) = app.details_transition.as_mut() {
            tr_mut.started_at = Instant::now() - Duration::from_millis(400);
        }
        let mut close_out = ctx.run_ui(raw_input, |ui| {
            eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest());
        });
        close_out.textures_delta.clear();
        assert!(app.details.is_none());
        assert!(app.details_transition.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn back_navigation_priority_order_reaches_root_cleanly() {
        let dir = std::env::temp_dir().join("cinevault_back_priority_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();
        let mut app = CineVaultApp::with_parts(paths, db, None, false);

        let item = MediaItem {
            tmdb_id: 501,
            media_type: "movie".into(),
            title: "Priority Movie".into(),
            ..Default::default()
        };
        let release = UpdateRelease {
            tag_name: "v9.9.9".into(),
            version: "9.9.9".into(),
            name: "CineVault 9.9.9".into(),
            body: "Test update".into(),
            published_at: "2026-12-28T00:00:00Z".into(),
            html_url: "https://example.com".into(),
            apk_download_url: None,
            apk_asset_name: None,
            apk_size: 0,
            apk_sha256: None,
        };

        app.active_tab = ActiveTab::Library;
        app.last_non_settings_tab = ActiveTab::Library;
        app.trending_list_open = true;
        app.search_page.open = true;
        app.open_details_for(item.clone(), None);
        app.library_state.sort_menu_open = true;
        app.status_sheet_item = Some(item);
        app.update_modal = Some(UpdateModalState::new(release, None));

        assert!(app.can_go_back());

        // 1. Dismiss update_modal
        assert!(app.handle_back_navigation(None));
        assert!(app.update_modal.is_none());
        assert!(app.status_sheet_item.is_some());

        // 2. Dismiss status_sheet_item
        assert!(app.handle_back_navigation(None));
        assert!(app.status_sheet_item.is_none());
        assert!(app.library_state.sort_menu_open);

        // 3. Dismiss library sort menu
        assert!(app.handle_back_navigation(None));
        assert!(!app.library_state.sort_menu_open);
        assert!(app.details.is_some());

        // 4. Close Details
        assert!(app.handle_back_navigation(None));
        assert!(app.details.is_none());
        assert!(app.search_page.open);

        // 5. Close Search page
        assert!(app.handle_back_navigation(None));
        assert!(!app.search_page.open);
        assert_eq!(app.active_tab, ActiveTab::Library);

        // 6. From Library -> Discover (All) (clears trending_list_open as well)
        assert!(app.handle_back_navigation(None));
        assert_eq!(app.active_tab, ActiveTab::Discover);
        assert_eq!(app.discover.selected_category, MediaCategory::All);
        assert!(!app.trending_list_open);

        // 7. Trending list open on Discover -> closes trending_list_open before root
        app.trending_list_open = true;
        assert!(app.can_go_back());
        assert!(app.handle_back_navigation(None));
        assert!(!app.trending_list_open);

        // 8. At root Discover -> returns false and can_go_back() == false
        assert!(!app.can_go_back());
        assert!(!app.handle_back_navigation(None));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn back_navigation_nested_details_history_and_anchor_preservation() {
        let dir = std::env::temp_dir().join("cinevault_back_nested_details_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();
        let mut app = CineVaultApp::with_parts(paths, db, None, false);

        let item_a = MediaItem {
            tmdb_id: 601,
            media_type: "movie".into(),
            title: "Item A".into(),
            ..Default::default()
        };
        let item_b = MediaItem {
            tmdb_id: 602,
            media_type: "movie".into(),
            title: "Item B".into(),
            ..Default::default()
        };

        let anchor_a = Rect::from_min_size(Pos2::new(20.0, 200.0), Vec2::new(110.0, 165.0));
        let anchor_b = Rect::from_min_size(Pos2::new(180.0, 500.0), Vec2::new(100.0, 150.0));

        app.open_details_from_rect(item_a, Some(anchor_a), 10.0, None);
        assert!(app.details_history.is_empty());

        app.open_details_from_rect(item_b, Some(anchor_b), 10.0, None);
        assert_eq!(app.details_history.len(), 1);
        assert_eq!(app.details.as_ref().unwrap().item.title, "Item B");
        assert_eq!(
            app.details_transition.as_ref().unwrap().return_anchor_rect,
            anchor_a
        );

        let epoch_before_back = app.details_scroll_epoch;
        // Back pops Item B and restores Item A preserving return_anchor_rect
        assert!(app.handle_back_navigation(None));
        assert!(app.details_history.is_empty());
        assert_eq!(app.details.as_ref().unwrap().item.title, "Item A");
        assert_eq!(
            app.details_transition.as_ref().unwrap().return_anchor_rect,
            anchor_a
        );
        assert!(app.details_scroll_to_top);
        assert_eq!(app.details_scroll_epoch, epoch_before_back.wrapping_add(1));

        // Second Back closes Details cleanly
        assert!(app.handle_back_navigation(None));
        assert!(app.details.is_none());
        assert!(!app.can_go_back());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn back_navigation_settings_tabs_and_search_return() {
        let dir = std::env::temp_dir().join("cinevault_back_settings_tabs_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();
        let mut app = CineVaultApp::with_parts(paths, db, None, false);

        // Library -> Settings -> Back -> Library -> Back -> Discover (All)
        app.active_tab = ActiveTab::Library;
        app.last_non_settings_tab = ActiveTab::Library;
        app.active_tab = ActiveTab::Settings;
        assert!(app.can_go_back());
        assert!(app.handle_back_navigation(None));
        assert_eq!(app.active_tab, ActiveTab::Library);
        assert!(app.handle_back_navigation(None));
        assert_eq!(app.active_tab, ActiveTab::Discover);
        assert_eq!(app.discover.selected_category, MediaCategory::All);
        assert!(!app.can_go_back());

        // Movies, Web Series, Anime tabs -> Back -> Discover (All)
        for cat in [MediaCategory::Movie, MediaCategory::WebSeries, MediaCategory::Anime] {
            app.active_tab = ActiveTab::Discover;
            app.discover.selected_category = cat;
            assert!(app.can_go_back());
            assert!(app.handle_back_navigation(None));
            assert_eq!(app.active_tab, ActiveTab::Discover);
            assert_eq!(app.discover.selected_category, MediaCategory::All);
            assert!(!app.can_go_back());
        }

        // Search page opened from Library -> Back closes Search and stays on Library
        app.active_tab = ActiveTab::Library;
        app.search_page.open = true;
        assert!(app.can_go_back());
        assert!(app.handle_back_navigation(None));
        assert!(!app.search_page.open);
        assert_eq!(app.active_tab, ActiveTab::Library);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn android_back_queue_and_focus_dismissal() {
        while android_bridge::take_pending_back_press() {}
        android_bridge::push_pending_back_press();
        android_bridge::push_pending_back_press();
        assert!(android_bridge::take_pending_back_press());
        assert!(android_bridge::take_pending_back_press());
        assert!(!android_bridge::take_pending_back_press());

        let dir = std::env::temp_dir().join("cinevault_back_focus_test");
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_base_dir(&dir);
        paths.ensure_dirs().unwrap();
        let db = Database::open_in_memory().unwrap();
        let ctx = egui::Context::default();
        let mut app = CineVaultApp::with_parts(paths, db, Some(ctx.clone()), false);

        // With Search open and input focused, first Back only surrenders focus
        app.search_page.open = true;
        let input_id = egui::Id::unique("dedicated_search_page_input");
        ctx.memory_mut(|m| m.request_focus(input_id));
        assert!(ctx.memory(|m| m.focused().is_some()));
        assert!(app.handle_back_navigation(Some(&ctx)));
        assert!(app.search_page.open);
        assert!(ctx.memory(|m| m.focused().is_none()));

        // Second Back closes Search
        assert!(app.handle_back_navigation(Some(&ctx)));
        assert!(!app.search_page.open);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
