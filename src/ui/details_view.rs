use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2, epaint};

use crate::android_bridge;
use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{
    AppEvent, LibraryEntry, MediaGenre, MediaItem, WatchProvider, WatchProvidersResult,
    WatchStatus, format_duration_seconds, now_timestamp, parse_duration_seconds,
};
use crate::ui::poster_card;
use crate::ui::theme;

const PAD_X: f32 = 14.0;
const INPUT_BG: Color32 = Color32::from_rgb(12, 15, 22); // #0C0F16
const SYNOPSIS_COLLAPSE_CHARS: usize = 220;

/// Orientation-aware backdrop rendering mode for the Details 16:9 hero banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeroBackdropMode {
    LandscapeFill,
    PanoramicFitWithAmbient,
    PortraitAmbientBlur,
}

/// Classify a decoded texture's aspect ratio into one of the three hero backdrop modes.
pub fn classify_hero_backdrop_mode(tex_size: Vec2) -> HeroBackdropMode {
    if !tex_size.x.is_finite()
        || !tex_size.y.is_finite()
        || tex_size.x <= 0.0
        || tex_size.y <= 0.0
    {
        return HeroBackdropMode::PortraitAmbientBlur;
    }
    let ratio = tex_size.x / tex_size.y;
    if ratio > 2.25 {
        HeroBackdropMode::PanoramicFitWithAmbient
    } else if ratio >= 1.35 {
        HeroBackdropMode::LandscapeFill
    } else {
        HeroBackdropMode::PortraitAmbientBlur
    }
}

/// Computed Option A hero geometry (16:9 banner + overlapping 2:3 poster + right header block).
#[derive(Debug, Clone, Copy)]
pub struct HeroLayoutMetrics {
    pub banner_rect: Rect,
    pub poster_rect: Rect,
    pub info_origin: Pos2,
    pub info_w: f32,
}

/// Compute Option 1 right-column vertical alignment relative to `poster_rect`.
/// Returns `(col_top, btn_top, btn_bottom)`.
/// - When `top_stack_h + 8.0 + btn_h <= poster_rect.height()`, `btn_bottom == poster_rect.max.y`.
/// - Otherwise, `btn_top == poster_rect.min.y + top_stack_h + 8.0` to avoid overlapping text.
pub fn compute_option1_right_column_layout(
    poster_rect: Rect,
    top_stack_h: f32,
    btn_h: f32,
) -> (f32, f32, f32) {
    let min_btn_gap = 8.0;
    let col_top = poster_rect.min.y;
    let top_stack_bottom = col_top + top_stack_h.max(0.0);
    let btn_top = (poster_rect.max.y - btn_h).max(top_stack_bottom + min_btn_gap);
    let btn_bottom = btn_top + btn_h;
    (col_top, btn_top, btn_bottom)
}

/// Compute Option A overlapping-poster hero metrics with Option 1 top/bottom flush right column.
pub fn compute_hero_layout_metrics(origin: Pos2, avail_w: f32, top_pad: f32) -> HeroLayoutMetrics {
    let visible_16_9 = (avail_w * 9.0 / 16.0).round().clamp(195.0, 255.0);
    let banner_h = visible_16_9 + (top_pad * 0.45).round();
    let banner_rect = Rect::from_min_size(origin, Vec2::new(avail_w, banner_h));

    let poster_w = (avail_w * 0.265).round().clamp(100.0, 118.0);
    let poster_h = (poster_w * 1.5).round();
    let poster_overlap = (poster_h * 0.34).round();
    let poster_top = banner_rect.max.y - poster_overlap;
    let poster_rect = Rect::from_min_size(
        Pos2::new(origin.x + PAD_X, poster_top),
        Vec2::new(poster_w, poster_h),
    );

    let info_x = poster_rect.max.x + 14.0;
    let info_w = (avail_w - (info_x - origin.x) - PAD_X).max(120.0);
    // Option 1: right column starts flush with the top of the overlapping poster.
    let info_y = poster_rect.min.y;
    HeroLayoutMetrics {
        banner_rect,
        poster_rect,
        info_origin: Pos2::new(info_x, info_y),
        info_w,
    }
}

pub struct DetailsState {
    pub item: MediaItem,
    pub providers: WatchProvidersResult,
    pub is_loading: bool,
    pub in_library: bool,
    pub draft: LibraryEntry,
    pub paused_input: String,
    pub primary_genre: Option<MediaGenre>,
    pub similar_items: Vec<MediaItem>,
    pub similar_loading: bool,
    pub synopsis_expanded: bool,
    pub resolving_cast_key: Option<String>,
    pub copied_title_until: Option<std::time::Instant>,
}

impl DetailsState {
    pub fn open(
        item: MediaItem,
        existing: Option<LibraryEntry>,
        providers: WatchProvidersResult,
    ) -> Self {
        let in_library = existing.is_some();
        let draft = existing.unwrap_or_else(|| item.to_library_entry(WatchStatus::WatchLater));
        let paused_input = if draft.paused_at_seconds > 0 {
            format_duration_seconds(draft.paused_at_seconds)
        } else {
            String::new()
        };
        let primary_genre = MediaGenre::from_genres(&item.genres);

        Self {
            item,
            providers,
            is_loading: true,
            in_library,
            draft,
            paused_input,
            primary_genre,
            similar_items: Vec::new(),
            similar_loading: true,
            synopsis_expanded: false,
            resolving_cast_key: None,
            copied_title_until: None,
        }
    }

    /// Merge enriched metadata from background workers into `item` and `draft` without clobbering user edits.
    pub fn apply_enriched(&mut self, enriched: MediaItem, providers: WatchProvidersResult) {
        self.item = enriched.clone();
        self.providers = providers;
        self.is_loading = false;

        self.draft.tmdb_id = enriched.tmdb_id;
        if self.draft.overview.is_empty() || self.draft.overview.starts_with("Starring:") {
            self.draft.overview = enriched.overview;
        }
        if self.draft.tagline.is_empty() {
            self.draft.tagline = enriched.tagline;
        }
        if self.draft.poster_path.is_empty() {
            self.draft.poster_path = enriched.poster_path;
        }
        if self.draft.backdrop_path.is_empty() {
            self.draft.backdrop_path = enriched.backdrop_path;
        }
        if self.draft.imdb_id.is_empty() {
            self.draft.imdb_id = enriched.imdb_id;
        }
        if enriched.imdb_rating > 0.0 {
            self.draft.imdb_rating = enriched.imdb_rating;
        }
        if enriched.tmdb_rating > 0.0 {
            self.draft.tmdb_rating = enriched.tmdb_rating;
        }
        if self.draft.genres.is_empty() {
            self.draft.genres = enriched.genres;
        }
        if enriched.runtime > 0 {
            self.draft.runtime = enriched.runtime;
        }
        if enriched.total_seasons > 0 {
            self.draft.total_seasons = enriched.total_seasons;
        }
        if enriched.total_episodes > 0 {
            self.draft.total_episodes = enriched.total_episodes;
        }
        if !enriched.season_episode_counts.is_empty() {
            self.draft.season_episode_counts = enriched.season_episode_counts;
        }
        if !enriched.season_episode_runtimes.is_empty() {
            self.draft.season_episode_runtimes = enriched.season_episode_runtimes;
        }
        self.primary_genre = MediaGenre::from_genres(&self.item.genres)
            .or_else(|| MediaGenre::from_genres(&self.draft.genres));
        if self.primary_genre.is_none() {
            self.similar_loading = false;
        }
        self.draft.clamp_progress();
    }
}

#[derive(Debug, Clone)]
pub enum DetailsAction {
    Back,
    OpenDetails(MediaItem, Option<(Rect, f32)>),
    OpenCastImdb(crate::models::CastMember),
    OpenCinejoy,
    CopyTitle(String),
    SaveEntry(LibraryEntry),
    RemoveEntry(LibraryEntry),
}

/// True for reference/review links (IMDb Reference, Rotten Tomatoes Reviews) that belong
/// under `"References & Reviews"` rather than direct video streaming `"Where to Watch"`.
pub(crate) fn is_reference_provider(prov: &WatchProvider) -> bool {
    let name = prov.provider_name.to_ascii_lowercase();
    let kind = prov.provider_type.to_ascii_lowercase();
    name == "imdb"
        || name.starts_with("imdb ")
        || name.contains("rotten tomatoes")
        || kind.contains("reference")
        || kind.contains("review")
}

/// Partition combined `flatrate + rent + buy` providers into `(streaming, references)`.
pub(crate) fn partition_providers(
    providers: &WatchProvidersResult,
) -> (Vec<&WatchProvider>, Vec<&WatchProvider>) {
    let mut streaming = Vec::new();
    let mut references = Vec::new();
    for prov in providers
        .flatrate
        .iter()
        .chain(providers.rent.iter())
        .chain(providers.buy.iter())
    {
        if is_reference_provider(prov) {
            references.push(prov);
        } else {
            streaming.push(prov);
        }
    }
    if let Some(pos) = streaming
        .iter()
        .position(|p| p.provider_name.eq_ignore_ascii_case("cinejoy"))
        && pos > 0
    {
        let cj = streaming.remove(pos);
        streaming.insert(0, cj);
    }
    (streaming, references)
}

#[allow(clippy::too_many_arguments)]
pub fn render_details_view(
    ui: &mut egui::Ui,
    state: &mut DetailsState,
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
    top_inset: f32,
) -> Option<DetailsAction> {
    let mut action: Option<DetailsAction> = None;
    let avail_w = ui.available_width();
    let hero_origin = ui.cursor().min;
    let metrics = compute_hero_layout_metrics(hero_origin, avail_w, top_inset);
    let banner_rect = metrics.banner_rect;
    let poster_rect = metrics.poster_rect;
    let info_w = metrics.info_w;
    let trailer_btn_h = 33.0;
    let has_trailer = !state.item.trailer_url.is_empty();
    let top_stack_est_h = estimate_info_column_height(ui.painter(), &state.item, info_w);
    let (_col_top_est, _btn_top_est, est_col_bottom) = compute_option1_right_column_layout(
        poster_rect,
        top_stack_est_h,
        if has_trailer { trailer_btn_h } else { 0.0 },
    );
    let hero_total_h = (poster_rect.max.y.max(est_col_bottom) - hero_origin.y)
        .max(banner_rect.height())
        + 16.0;

    // 1. Cinematic Full-Bleed 16:9 Hero Stage (Option A: Overlapping Poster Layout)
    let (_allocated_hero, _) =
        ui.allocate_exact_size(Vec2::new(avail_w, hero_total_h), Sense::hover());

    let hero_url: &str = if let Some(clean) = state
        .item
        .hero_backdrop_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        clean
    } else if !state.item.backdrop_path.trim().is_empty()
        && state.item.backdrop_path.trim() != state.item.poster_path.trim()
    {
        state.item.backdrop_path.trim()
    } else {
        state.item.poster_path.trim()
    };
    let same_as_poster = !state.item.poster_path.trim().is_empty()
        && hero_url == state.item.poster_path.trim();

    let backdrop_painter = ui.painter_at(banner_rect);
    let banner_tint_pano = Color32::from_rgba_unmultiplied(8, 10, 15, 110);
    let banner_tint_portrait = Color32::from_rgba_unmultiplied(8, 10, 15, 95);

    if let Some((tex, tex_size)) =
        image_cache.get_or_request_sized(hero_url, rt, client, tx, ui.ctx())
    {
        let mode = if same_as_poster {
            HeroBackdropMode::PortraitAmbientBlur
        } else {
            classify_hero_backdrop_mode(tex_size)
        };
        match mode {
            HeroBackdropMode::LandscapeFill => {
                theme::paint_image_aspect_fill_aligned(
                    &backdrop_painter,
                    banner_rect,
                    tex,
                    tex_size,
                    0.28,
                    Color32::WHITE,
                );
            }
            HeroBackdropMode::PanoramicFitWithAmbient => {
                if let Some((btex, bsize)) =
                    image_cache.get_or_request_blurred(hero_url, rt, client, tx, ui.ctx())
                {
                    theme::paint_image_aspect_fill_aligned(
                        &backdrop_painter,
                        banner_rect,
                        btex,
                        bsize,
                        0.5,
                        Color32::WHITE,
                    );
                    backdrop_painter.rect_filled(banner_rect, CornerRadius::ZERO, banner_tint_pano);
                } else {
                    theme::paint_placeholder_gradient(
                        &backdrop_painter,
                        banner_rect,
                        CornerRadius::ZERO,
                    );
                }
                let ratio = (tex_size.x / tex_size.y.max(1.0)).max(0.01);
                let fit_w = avail_w;
                let fit_h = (avail_w / ratio).clamp(72.0, banner_rect.height() * 0.85);
                let fit_cy = banner_rect.min.y + banner_rect.height() * 0.40;
                let fit_min_y = (fit_cy - fit_h * 0.5)
                    .clamp(banner_rect.min.y, (banner_rect.max.y - fit_h).max(banner_rect.min.y));
                let fit_rect = Rect::from_min_size(
                    Pos2::new(banner_rect.min.x, fit_min_y),
                    Vec2::new(fit_w, fit_h),
                );
                backdrop_painter.image(
                    tex,
                    fit_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                // Soft top/bottom fades blending panoramic banner into ambient wash
                let fade_h = (fit_h * 0.22).clamp(10.0, 26.0);
                paint_vertical_alpha_strip(
                    &backdrop_painter,
                    Rect::from_min_size(fit_rect.min, Vec2::new(fit_w, fade_h)),
                    170,
                    0,
                );
                paint_vertical_alpha_strip(
                    &backdrop_painter,
                    Rect::from_min_size(
                        Pos2::new(fit_rect.min.x, fit_rect.max.y - fade_h),
                        Vec2::new(fit_w, fade_h),
                    ),
                    0,
                    185,
                );
            }
            HeroBackdropMode::PortraitAmbientBlur => {
                if let Some((btex, bsize)) =
                    image_cache.get_or_request_blurred(hero_url, rt, client, tx, ui.ctx())
                {
                    theme::paint_image_aspect_fill_aligned(
                        &backdrop_painter,
                        banner_rect,
                        btex,
                        bsize,
                        0.35,
                        Color32::WHITE,
                    );
                    backdrop_painter.rect_filled(
                        banner_rect,
                        CornerRadius::ZERO,
                        banner_tint_portrait,
                    );
                } else {
                    theme::paint_placeholder_gradient(
                        &backdrop_painter,
                        banner_rect,
                        CornerRadius::ZERO,
                    );
                }
            }
        }
    } else {
        theme::paint_placeholder_gradient(&backdrop_painter, banner_rect, CornerRadius::ZERO);
    }
    paint_details_backdrop_scrim(&backdrop_painter, banner_rect);

    // Floating translucent circular Back button (clears Android status bar / cutout)
    let back_center = Pos2::new(
        banner_rect.min.x + PAD_X + 18.0,
        banner_rect.min.y + top_inset + 28.0,
    );
    let back_hit = Rect::from_center_size(back_center, Vec2::splat(42.0));
    let back_resp = ui
        .interact(back_hit, ui.scope_id().with("details_floating_back"), Sense::click())
        .on_hover_text("Back");
    let back_bg = if back_resp.hovered() {
        Color32::from_rgba_unmultiplied(24, 29, 42, 220)
    } else {
        Color32::from_rgba_unmultiplied(12, 15, 22, 185)
    };
    ui.painter().circle_filled(back_center, 18.0, back_bg);
    ui.painter().circle_stroke(
        back_center,
        18.0,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 38)),
    );
    theme::paint_back_arrow_icon(
        ui.painter(),
        Rect::from_center_size(back_center, Vec2::splat(17.0)),
        theme::TEXT_PRIMARY,
    );
    if back_resp.clicked() {
        action = Some(DetailsAction::Back);
    }

    // Subtle enriching indicator in top-right corner when loading metadata
    if state.is_loading {
        let spin_rect = Rect::from_center_size(
            Pos2::new(banner_rect.max.x - PAD_X - 14.0, back_center.y),
            Vec2::splat(18.0),
        );
        let mut spin_ui = ui.new_child(egui::UiBuilder::new().max_rect(spin_rect));
        spin_ui.add(egui::Spinner::new().size(15.0));
    }

    // Subtle drop shadow behind the overlapping 2:3 poster for elevation over the banner
    let poster_rounding = CornerRadius::same(10);
    let shadow_rect = Rect::from_min_max(
        Pos2::new(poster_rect.min.x - 1.0, poster_rect.min.y + 4.0),
        Pos2::new(poster_rect.max.x + 1.0, poster_rect.max.y + 6.0),
    );
    ui.painter().rect_filled(
        shadow_rect,
        poster_rounding,
        Color32::from_rgba_unmultiplied(0, 0, 0, 125),
    );

    let p_url = if !state.item.poster_path.is_empty() {
        &state.item.poster_path
    } else {
        &state.item.backdrop_path
    };
    if let Some((ptex, ptex_size)) =
        image_cache.get_or_request_sized(p_url, rt, client, tx, ui.ctx())
    {
        theme::paint_rounded_image_aspect_fill(ui, poster_rect, poster_rounding, ptex, ptex_size);
    } else {
        let poster_painter = ui.painter_at(poster_rect);
        theme::paint_placeholder_gradient(&poster_painter, poster_rect, poster_rounding);
    }
    ui.painter().rect_stroke(
        poster_rect,
        poster_rounding,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(232, 176, 75, 115)),
        egui::StrokeKind::Inside,
    );

    // Right-side header block: Option 1 (top flush with poster_rect.min.y, button flush with poster_rect.max.y)
    let info_rect = Rect::from_min_max(
        Pos2::new(metrics.info_origin.x, poster_rect.min.y),
        Pos2::new(
            banner_rect.max.x - PAD_X,
            poster_rect.max.y.max(est_col_bottom) + 60.0,
        ),
    );
    let mut info_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(info_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    info_ui.set_max_width(info_w);
    info_ui.spacing_mut().item_spacing.y = 0.0;

    // Uppercase category badge pill (top edge strictly at poster_rect.min.y)
    let cat = state.item.category();
    let (cat_bg, cat_fg) = theme::library_category_badge_colors(cat);
    paint_compact_pill(
        &mut info_ui,
        &cat.badge_label().to_uppercase(),
        cat_bg,
        cat_bg,
        cat_fg,
        9.5,
        4,
    );
    info_ui.add_space(5.5);

    // Title (crisp bold #F8FAFC, wraps cleanly up to 2 lines with ellipsis)
    let mut title_job = egui::text::LayoutJob::simple(
        state.item.title.clone(),
        egui::FontId::proportional(19.0),
        theme::TEXT_PRIMARY,
        info_w,
    );
    title_job.wrap = egui::text::TextWrapping {
        max_rows: 2,
        break_anywhere: false,
        overflow_character: Some('.'),
        ..Default::default()
    };
    info_ui.add(egui::Label::new(title_job).selectable(false));

    // Tagline / Byline (compact single line with ellipsis)
    if !state.item.tagline.is_empty() {
        info_ui.add_space(2.5);
        let mut tag_job = egui::text::LayoutJob::simple(
            state.item.tagline.clone(),
            egui::FontId::proportional(11.0),
            theme::TEXT_HERO_EYEBROW,
            info_w,
        );
        tag_job.wrap = egui::text::TextWrapping {
            max_rows: 1,
            break_anywhere: false,
            overflow_character: Some('.'),
            ..Default::default()
        };
        info_ui.add(egui::Label::new(tag_job).selectable(false));
    }

    // Compact metadata line separated by vector dots
    let mut meta_tokens: Vec<String> = Vec::new();
    if !state.item.release_year.is_empty() {
        meta_tokens.push(state.item.release_year.clone());
    }
    if state.item.category() == crate::models::MediaCategory::Movie {
        if state.item.runtime > 0 {
            meta_tokens.push(format!("{} min", state.item.runtime));
        }
    } else if state.item.total_seasons > 0 {
        let s = state.item.total_seasons;
        meta_tokens.push(if s == 1 {
            "1 Season".to_string()
        } else {
            format!("{s} Seasons")
        });
    } else if state.item.total_episodes > 0 {
        meta_tokens.push(format!("{} Ep", state.item.total_episodes));
    }
    for g in state.item.genres.iter().take(2) {
        if !g.trim().is_empty() {
            meta_tokens.push(g.trim().to_string());
        }
    }
    if !meta_tokens.is_empty() {
        info_ui.add_space(4.5);
        info_ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, tok) in meta_tokens.iter().enumerate() {
                if i > 0 {
                    theme::paint_dot_separator(ui, theme::TEXT_MUTED);
                }
                ui.label(
                    egui::RichText::new(tok)
                        .color(theme::TEXT_MUTED)
                        .size(11.5),
                );
            }
        });
    }

    // Unified Ratings Strip (compact inline, NO chunky bordered boxes)
    let has_any_rating = state.item.imdb_rating > 0.0
        || !state.item.rotten_tomatoes_rating.is_empty()
        || !state.item.metacritic_rating.is_empty()
        || state.item.tmdb_rating > 0.0;
    if has_any_rating {
        info_ui.add_space(5.5);
        info_ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 9.0;
            ui.spacing_mut().item_spacing.y = 3.0;

            if state.item.imdb_rating > 0.0 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let (sr, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    theme::paint_star_icon(ui.painter(), sr, theme::GOLD_RATING);
                    ui.label(
                        egui::RichText::new(format!("{:.1}", state.item.imdb_rating))
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(12.0),
                    );
                    ui.label(
                        egui::RichText::new("IMDb")
                            .color(theme::TEXT_MUTED)
                            .size(10.5),
                    );
                });
            }
            if !state.item.rotten_tomatoes_rating.is_empty() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let (tr, _) = ui.allocate_exact_size(Vec2::splat(12.5), Sense::hover());
                    theme::paint_tomato_dot_icon(ui.painter(), tr);
                    ui.label(
                        egui::RichText::new(&state.item.rotten_tomatoes_rating)
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(12.0),
                    );
                    ui.label(
                        egui::RichText::new("RT")
                            .color(theme::TEXT_MUTED)
                            .size(10.5),
                    );
                });
            }
            if !state.item.metacritic_rating.is_empty() {
                let mc_val = state
                    .item
                    .metacritic_rating
                    .trim_end_matches("/100")
                    .trim();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    paint_compact_pill(
                        ui,
                        "MC",
                        Color32::from_rgb(20, 74, 52),
                        Color32::from_rgb(38, 128, 86),
                        theme::TEXT_SUCCESS,
                        9.0,
                        4,
                    );
                    ui.label(
                        egui::RichText::new(mc_val)
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(12.0),
                    );
                });
            }
            if state.item.imdb_rating <= 0.0 && state.item.tmdb_rating > 0.0 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let (sr, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    theme::paint_star_icon(ui.painter(), sr, theme::GOLD_RATING);
                    ui.label(
                        egui::RichText::new(format!("{:.1}", state.item.tmdb_rating))
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(12.0),
                    );
                    ui.label(
                        egui::RichText::new("TMDB")
                            .color(theme::TEXT_MUTED)
                            .size(10.5),
                    );
                });
            }
        });
    }

    // Watch Trailer CTA pinned flush with poster_rect.max.y (or below text on overflow)
    let top_stack_h = (info_ui.cursor().min.y - poster_rect.min.y).max(0.0);
    let mut actual_right_bottom = poster_rect.min.y + top_stack_h;
    if has_trailer {
        let (_col_top, btn_top, btn_bottom) =
            compute_option1_right_column_layout(poster_rect, top_stack_h, trailer_btn_h);
        let btn_offset = (btn_top - info_ui.cursor().min.y).max(0.0);
        if btn_offset > 0.0 {
            info_ui.add_space(btn_offset);
        }
        if paint_watch_trailer_pill(&mut info_ui, trailer_btn_h).clicked() {
            android_bridge::open_external_url(&state.item.trailer_url);
        }
        actual_right_bottom = btn_bottom;
    }

    // Guarantee cursor clears both poster and right column before Synopsis
    let target_body_y = poster_rect.max.y.max(actual_right_bottom) + 16.0;
    if target_body_y > ui.cursor().min.y {
        ui.add_space(target_body_y - ui.cursor().min.y);
    }

    // 2. Padded Body Sections Below Hero
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: PAD_X as i8,
            right: PAD_X as i8,
            top: 4,
            bottom: 18,
        })
        .show(ui, |ui| {
            let body_w = ui.available_width();
            ui.set_width(body_w);

            // 2a. Synopsis (collapsible past ~220 chars)
            if !state.item.overview.is_empty() {
                ui.label(
                    egui::RichText::new("Synopsis")
                        .color(theme::TEXT_PRIMARY)
                        .strong()
                        .size(15.5),
                );
                ui.add_space(4.0);

                let long_overview = state.item.overview.chars().count() > SYNOPSIS_COLLAPSE_CHARS;
                if long_overview && !state.synopsis_expanded {
                    let mut job = egui::text::LayoutJob::simple(
                        state.item.overview.clone(),
                        egui::FontId::proportional(13.0),
                        theme::TEXT_HERO_EYEBROW,
                        body_w,
                    );
                    job.wrap = egui::text::TextWrapping {
                        max_rows: 4,
                        break_anywhere: false,
                        overflow_character: Some('.'),
                        ..Default::default()
                    };
                    ui.add(egui::Label::new(job).selectable(false));
                    let more_resp = ui.add(
                        egui::Label::new(
                            egui::RichText::new("Read more")
                                .color(theme::PRIMARY)
                                .strong()
                                .size(12.0),
                        )
                        .sense(Sense::click()),
                    );
                    if more_resp.clicked() {
                        state.synopsis_expanded = true;
                    }
                } else {
                    ui.label(
                        egui::RichText::new(&state.item.overview)
                            .color(theme::TEXT_HERO_EYEBROW)
                            .size(13.0),
                    );
                    if long_overview {
                        let less_resp = ui.add(
                            egui::Label::new(
                                egui::RichText::new("Show less")
                                    .color(theme::PRIMARY)
                                    .strong()
                                    .size(12.0),
                            )
                            .sense(Sense::click()),
                        );
                        if less_resp.clicked() {
                            state.synopsis_expanded = false;
                        }
                    }
                }

                // Show any extra genres beyond the first 2 so none are ever overlooked
                if state.item.genres.len() > 2 {
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().item_spacing.y = 6.0;
                        for g in &state.item.genres {
                            paint_compact_pill(
                                ui,
                                g,
                                theme::BG_CARD,
                                theme::BORDER_SUBTLE,
                                theme::TEXT_MUTED,
                                10.5,
                                255,
                            );
                        }
                    });
                }

                ui.add_space(16.0);
            }

            // 2b. Top Cast Strip (compact horizontal cards, hidden scrollbar)
            if !state.item.cast.is_empty() {
                ui.label(
                    egui::RichText::new("Top Cast")
                        .color(theme::TEXT_PRIMARY)
                        .strong()
                        .size(15.5),
                );
                ui.add_space(8.0);
                egui::ScrollArea::horizontal()
                    .id_salt("details_cast_strip")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            for member in &state.item.cast {
                                let is_resolving = state.resolving_cast_key.as_deref()
                                    == Some(member.name.trim().to_ascii_lowercase().as_str());
                                if render_cast_card(
                                    ui,
                                    member,
                                    is_resolving,
                                    image_cache,
                                    rt,
                                    client,
                                    tx,
                                ) {
                                    action = Some(DetailsAction::OpenCastImdb(member.clone()));
                                }
                            }
                        });
                    });
                ui.add_space(18.0);
            }

            // 2c. Where to Watch (NO region bracket; strictly streaming/rent/buy providers)
            let (streaming_providers, reference_providers) =
                partition_providers(&state.providers);

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Where to Watch")
                        .color(theme::TEXT_PRIMARY)
                        .strong()
                        .size(15.5),
                );
                if !state.item.title.trim().is_empty() {
                    let now = std::time::Instant::now();
                    let is_copied = match state.copied_title_until {
                        Some(until) if now < until => {
                            ui.ctx()
                                .request_repaint_after(until.saturating_duration_since(now));
                            true
                        }
                        Some(_) => {
                            state.copied_title_until = None;
                            false
                        }
                        None => false,
                    };
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let fg = if is_copied {
                            theme::TEXT_SUCCESS
                        } else {
                            theme::TEXT_HERO_EYEBROW
                        };
                        let btn_size = Vec2::splat(28.0);
                        let (btn_rect, btn_resp) =
                            ui.allocate_exact_size(btn_size, Sense::click());
                        let (bg, border) = if is_copied {
                            (
                                Color32::from_rgba_unmultiplied(34, 197, 94, 26),
                                Color32::from_rgba_unmultiplied(34, 197, 94, 120),
                            )
                        } else if btn_resp.hovered() || btn_resp.is_pointer_button_down_on() {
                            (theme::BG_CARD_HOVER, theme::BORDER_SUBTLE)
                        } else {
                            (theme::BG_CARD, theme::BORDER_SUBTLE)
                        };
                        ui.painter()
                            .rect_filled(btn_rect, CornerRadius::same(255), bg);
                        ui.painter().rect_stroke(
                            btn_rect,
                            CornerRadius::same(255),
                            Stroke::new(1.0, border),
                            egui::StrokeKind::Inside,
                        );
                        let icon_rect =
                            Rect::from_center_size(btn_rect.center(), Vec2::splat(14.0));
                        if is_copied {
                            theme::paint_check_icon(ui.painter(), icon_rect, fg);
                        } else {
                            theme::paint_copy_icon(ui.painter(), icon_rect, fg);
                        }
                        let tooltip = if is_copied {
                            "Copied"
                        } else {
                            "Copy title to clipboard"
                        };
                        if btn_resp.on_hover_text(tooltip).clicked() {
                            action = Some(DetailsAction::CopyTitle(
                                state.item.title.trim().to_string(),
                            ));
                        }
                    });
                }
            });
            ui.add_space(8.0);
            if streaming_providers.is_empty() {
                ui.label(
                    egui::RichText::new("No direct streaming links available.")
                        .color(theme::TEXT_MUTED)
                        .size(12.0),
                );
            } else {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.spacing_mut().item_spacing.y = 8.0;
                    for prov in &streaming_providers {
                        if paint_streaming_provider_pill(ui, prov).clicked() {
                            if prov.provider_name == "Cinejoy" {
                                action = Some(DetailsAction::OpenCinejoy);
                            } else if !prov.link.is_empty() {
                                android_bridge::open_external_url(&prov.link);
                            }
                        }
                    }
                });
            }

            // 2d. Decoupled References & Reviews row (IMDb Reference, Rotten Tomatoes Reviews)
            if !reference_providers.is_empty() {
                ui.add_space(14.0);
                ui.label(
                    egui::RichText::new("References & Reviews")
                        .color(theme::TEXT_HERO_EYEBROW)
                        .strong()
                        .size(12.5),
                );
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for prov in &reference_providers {
                        if paint_reference_pill(ui, prov).clicked() && !prov.link.is_empty() {
                            android_bridge::open_external_url(&prov.link);
                        }
                    }
                });
            }

            ui.add_space(18.0);

            // 2e. "More in {Genre}" Horizontal 2:3 Poster Shelf (matches Discover identically)
            if let Some(genre) = state.primary_genre {
                let filtered_similar: Vec<&MediaItem> = state
                    .similar_items
                    .iter()
                    .filter(|i| !status_index.is_completed(i.tmdb_id, &i.media_type, &i.imdb_id))
                    .take(12)
                    .collect();

                if state.similar_loading || !filtered_similar.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("More in {}", genre.label()))
                                .color(theme::TEXT_PRIMARY)
                                .strong()
                                .size(15.5),
                        );
                        if state.similar_loading {
                            ui.add_space(4.0);
                            ui.add(egui::Spinner::new().size(13.0));
                        }
                    });
                    ui.add_space(8.0);

                    if !filtered_similar.is_empty() {
                        let gap = 10.0;
                        let card_w = ((body_w - 3.0 * gap) / 3.25).clamp(96.0, 140.0);
                        egui::ScrollArea::horizontal()
                            .id_salt("details_more_in_genre_shelf")
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                            )
                            .show(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    for similar in filtered_similar {
                                        let lib_status = status_index.status_for(
                                            similar.tmdb_id,
                                            &similar.media_type,
                                            &similar.imdb_id,
                                        );
                                        if let Some((clicked_item, poster_rect)) =
                                            poster_card::render_shelf_poster_card(
                                                ui,
                                                similar,
                                                card_w,
                                                lib_status,
                                                None,
                                                image_cache,
                                                rt,
                                                client,
                                                tx,
                                            )
                                        {
                                            action = Some(DetailsAction::OpenDetails(
                                                clicked_item,
                                                Some((poster_rect, 10.0)),
                                            ));
                                        }
                                    }
                                });
                            });
                    }
                    ui.add_space(18.0);
                }
            }

            // 2f. Unified Library & Progress Editor Card (single minimal #12151D container)
            egui::Frame::NONE
                .fill(theme::BG_CARD)
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    let ed_w = ui.available_width();
                    ui.set_width(ed_w);

                    ui.label(
                        egui::RichText::new("Library & Progress Editor")
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(14.5),
                    );
                    ui.add_space(10.0);

                    // Status Pills (compact 28dp height with colored status dots)
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().item_spacing.y = 6.0;
                        for st in WatchStatus::ALL {
                            let active = state.draft.status == st;
                            if paint_editor_status_pill(ui, st, active).clicked() {
                                state.draft.status = st;
                                if st == WatchStatus::Completed {
                                    state.paused_input.clear();
                                }
                                state.draft.clamp_progress();
                            }
                        }
                    });

                    ui.add_space(12.0);

                    // Episode / Season Progress (Web Series & Anime only)
                    if state.draft.is_episodic() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.spacing_mut().item_spacing.y = 6.0;

                            ui.label(
                                egui::RichText::new("Season")
                                    .color(theme::TEXT_MUTED)
                                    .size(12.0),
                            );
                            if paint_stepper_btn(ui, "-").clicked()
                                && state.draft.current_season > 1
                            {
                                state.draft.current_season -= 1;
                                state.draft.clamp_progress();
                            }
                            ui.label(
                                egui::RichText::new(format!("S{}", state.draft.current_season))
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(13.0),
                            );
                            if paint_stepper_btn(ui, "+").clicked() {
                                state.draft.current_season += 1;
                                state.draft.clamp_progress();
                            }

                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new("Ep")
                                    .color(theme::TEXT_MUTED)
                                    .size(12.0),
                            );
                            if paint_stepper_btn(ui, "-").clicked()
                                && state.draft.current_episode > 0
                            {
                                state.draft.current_episode -= 1;
                                state.draft.clamp_progress();
                            }
                            let max_ep = state.draft.episodes_in_current_season();
                            let ep_txt = if max_ep > 0 {
                                format!("{}/{}", state.draft.current_episode, max_ep)
                            } else {
                                format!("{}", state.draft.current_episode)
                            };
                            ui.label(
                                egui::RichText::new(ep_txt)
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(13.0),
                            );
                            if paint_stepper_btn(ui, "+").clicked() {
                                state.draft.current_episode += 1;
                                state.draft.clamp_progress();
                            }

                            let plus_ep_btn = egui::Button::new(
                                egui::RichText::new("+1 Ep")
                                    .color(theme::PRIMARY_TEXT)
                                    .strong()
                                    .size(11.5),
                            )
                            .fill(theme::PRIMARY)
                            .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                            .corner_radius(CornerRadius::same(255))
                            .min_size(Vec2::new(50.0, 26.0));
                            if ui.add(plus_ep_btn).clicked() {
                                state.draft.increment_episode();
                                state.paused_input.clear();
                            }
                        });
                        ui.add_space(12.0);
                    }

                    // Personal Rating (0..=10) — single crisp row of 11 even mini tiles
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(
                            egui::RichText::new("Personal Rating:")
                                .color(theme::TEXT_MUTED)
                                .size(12.0),
                        );
                        ui.label(
                            egui::RichText::new(format!("{}/10", state.draft.personal_rating))
                                .color(theme::PRIMARY)
                                .strong()
                                .size(12.0),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let gap = 4.0;
                        ui.spacing_mut().item_spacing.x = gap;
                        let tile_w = ((ed_w - 10.0 * gap) / 11.0).floor().max(20.0);
                        let tile_h = 28.0;
                        for r in 0..=10i64 {
                            let selected = state.draft.personal_rating == r;
                            let (t_rect, t_resp) =
                                ui.allocate_exact_size(Vec2::new(tile_w, tile_h), Sense::click());
                            let bg = if selected {
                                theme::PRIMARY
                            } else if t_resp.hovered() {
                                theme::BG_CARD_HOVER
                            } else {
                                INPUT_BG
                            };
                            let border = if selected {
                                theme::PRIMARY_HOVER
                            } else {
                                theme::BORDER_SUBTLE
                            };
                            let fg = if selected {
                                theme::PRIMARY_TEXT
                            } else {
                                theme::TEXT_PRIMARY
                            };
                            ui.painter().rect_filled(t_rect, CornerRadius::same(6), bg);
                            ui.painter().rect_stroke(
                                t_rect,
                                CornerRadius::same(6),
                                Stroke::new(1.0, border),
                                egui::StrokeKind::Inside,
                            );
                            let txt = if r == 0 { "-".to_string() } else { r.to_string() };
                            ui.painter().text(
                                t_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                txt,
                                egui::FontId::proportional(11.5),
                                fg,
                            );
                            if t_resp.clicked() {
                                state.draft.personal_rating = r;
                            }
                        }
                    });

                    ui.add_space(12.0);

                    // Paused At Row (clock outline icon + label + input + Clear button)
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (clk_r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                        theme::paint_clock_outline_icon(ui.painter(), clk_r, theme::TEXT_MUTED);
                        ui.label(
                            egui::RichText::new("Paused At")
                                .color(theme::TEXT_MUTED)
                                .size(12.0),
                        );

                        let input_w = (ui.available_width() - 56.0).clamp(72.0, 140.0);
                        egui::Frame::NONE
                            .fill(INPUT_BG)
                            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut state.paused_input)
                                        .hint_text(
                                            egui::RichText::new("24:15")
                                                .color(theme::TEXT_MUTED)
                                                .size(12.0),
                                        )
                                        .text_color(theme::TEXT_PRIMARY)
                                        .frame(egui::Frame::NONE)
                                        .font(egui::FontId::proportional(12.0))
                                        .desired_width((input_w - 16.0).max(52.0)),
                                );
                            });

                        let clr_btn = egui::Button::new(
                            egui::RichText::new("Clear")
                                .color(theme::TEXT_MUTED)
                                .size(11.5),
                        )
                        .fill(INPUT_BG)
                        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(48.0, 26.0));
                        if ui.add(clr_btn).clicked() {
                            state.paused_input.clear();
                            state.draft.paused_at_seconds = 0;
                        }
                    });

                    ui.add_space(12.0);

                    // Notes Field
                    ui.label(
                        egui::RichText::new("Notes")
                            .color(theme::TEXT_MUTED)
                            .size(12.0),
                    );
                    ui.add_space(5.0);
                    egui::Frame::NONE
                        .fill(INPUT_BG)
                        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::multiline(&mut state.draft.personal_notes)
                                    .hint_text(
                                        egui::RichText::new(
                                            "Write personal thoughts, rewatch notes, or timestamps...",
                                        )
                                        .color(theme::TEXT_MUTED)
                                        .size(12.5),
                                    )
                                    .text_color(theme::TEXT_PRIMARY)
                                    .frame(egui::Frame::NONE)
                                    .desired_rows(3)
                                    .desired_width(ui.available_width()),
                            );
                        });

                    ui.add_space(14.0);

                    // Bottom Action Row
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let save_label = if state.in_library {
                            "Save Changes"
                        } else {
                            "Add to Library"
                        };
                        let save_btn = egui::Button::new(
                            egui::RichText::new(save_label)
                                .color(theme::PRIMARY_TEXT)
                                .strong()
                                .size(13.0),
                        )
                        .fill(theme::PRIMARY)
                        .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                        .corner_radius(CornerRadius::same(255))
                        .min_size(Vec2::new(136.0, 38.0));
                        if ui.add(save_btn).clicked() {
                            if let Some(secs) = parse_duration_seconds(&state.paused_input) {
                                state.draft.paused_at_seconds = secs;
                            }
                            state.draft.date_updated = now_timestamp();
                            state.draft.clamp_progress();
                            action = Some(DetailsAction::SaveEntry(state.draft.clone()));
                        }

                        if state.in_library {
                            let rem_btn = egui::Button::new(
                                egui::RichText::new("Remove")
                                    .color(theme::TEXT_DANGER)
                                    .strong()
                                    .size(13.0),
                            )
                            .fill(Color32::from_rgba_unmultiplied(56, 20, 24, 175))
                            .stroke(Stroke::new(1.0, theme::TEXT_DANGER))
                            .corner_radius(CornerRadius::same(255))
                            .min_size(Vec2::new(88.0, 38.0));
                            if ui.add(rem_btn).clicked() {
                                action = Some(DetailsAction::RemoveEntry(state.draft.clone()));
                            }
                        }
                    });
                });
        });

    action
}

fn estimate_info_column_height(painter: &egui::Painter, item: &MediaItem, info_w: f32) -> f32 {
    let mut h = 19.0 + 5.5; // category badge pill + gap
    let mut title_job = egui::text::LayoutJob::simple(
        item.title.clone(),
        egui::FontId::proportional(19.0),
        theme::TEXT_PRIMARY,
        info_w,
    );
    title_job.wrap = egui::text::TextWrapping {
        max_rows: 2,
        break_anywhere: false,
        overflow_character: Some('.'),
        ..Default::default()
    };
    h += painter.layout_job(title_job).size().y;

    if !item.tagline.is_empty() {
        let mut tag_job = egui::text::LayoutJob::simple(
            item.tagline.clone(),
            egui::FontId::proportional(11.0),
            theme::TEXT_HERO_EYEBROW,
            info_w,
        );
        tag_job.wrap = egui::text::TextWrapping {
            max_rows: 1,
            break_anywhere: false,
            overflow_character: Some('.'),
            ..Default::default()
        };
        h += 2.5 + painter.layout_job(tag_job).size().y;
    }

    h += 4.5 + 18.0; // metadata line
    if item.imdb_rating > 0.0
        || !item.rotten_tomatoes_rating.is_empty()
        || !item.metacritic_rating.is_empty()
        || item.tmdb_rating > 0.0
    {
        h += 5.5 + 18.0; // ratings strip
    }
    h
}

fn paint_vertical_alpha_strip(painter: &egui::Painter, rect: Rect, top_a: u8, bot_a: u8) {
    if rect.height() <= 0.0 || rect.width() <= 0.0 {
        return;
    }
    let mut mesh = epaint::Mesh::default();
    let top_c = Color32::from_rgba_unmultiplied(8, 10, 15, top_a);
    let bot_c = Color32::from_rgba_unmultiplied(8, 10, 15, bot_a);
    mesh.colored_vertex(Pos2::new(rect.min.x, rect.min.y), top_c);
    mesh.colored_vertex(Pos2::new(rect.max.x, rect.min.y), top_c);
    mesh.colored_vertex(Pos2::new(rect.min.x, rect.max.y), bot_c);
    mesh.colored_vertex(Pos2::new(rect.max.x, rect.max.y), bot_c);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(egui::Shape::mesh(mesh));
}

fn paint_details_backdrop_scrim(painter: &egui::Painter, rect: Rect) {
    // Top subtle vignette (0..24%) -> bright unobstructed upper scene (24..50%) ->
    // darker contrast ramp behind Option 1 raised badge/title (~148 at 76%) -> solid #080A0F at 100%.
    let stops: &[(f32, u8)] = &[
        (0.00, 120),
        (0.24, 0),
        (0.50, 0),
        (0.64, 72),
        (0.76, 148),
        (0.88, 224),
        (1.00, 255),
    ];
    let mut mesh = epaint::Mesh::default();
    for &(t, a) in stops {
        let y = rect.min.y + rect.height() * t;
        let c = Color32::from_rgba_unmultiplied(8, 10, 15, a);
        mesh.colored_vertex(Pos2::new(rect.min.x, y), c);
        mesh.colored_vertex(Pos2::new(rect.max.x, y), c);
    }
    for i in 0..(stops.len().saturating_sub(1) as u32) {
        let base = i * 2;
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base + 1, base + 3, base + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn paint_compact_pill(
    ui: &mut egui::Ui,
    text: &str,
    bg: Color32,
    border: Color32,
    fg: Color32,
    font_size: f32,
    rounding: u8,
) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), egui::FontId::proportional(font_size), fg);
    let size = Vec2::new(galley.size().x + 12.0, (galley.size().y + 5.0).max(17.0));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(rounding), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(rounding),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
}

fn paint_watch_trailer_pill(ui: &mut egui::Ui, h: f32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        "Watch Trailer".to_string(),
        egui::FontId::proportional(12.5),
        theme::PRIMARY_TEXT,
    );
    let icon_w = 10.0;
    let gap = 6.0;
    let w = galley.size().x + icon_w + gap + 28.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let bg = if resp.hovered() {
        theme::PRIMARY_HOVER
    } else {
        theme::PRIMARY
    };
    let rounding = CornerRadius::same(255);
    ui.painter().rect_filled(rect, rounding, bg);
    ui.painter().rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0, theme::PRIMARY_HOVER),
        egui::StrokeKind::Inside,
    );
    let start_x = rect.center().x - (icon_w + gap + galley.size().x) * 0.5;
    let tri_rect = Rect::from_center_size(
        Pos2::new(start_x + icon_w * 0.5, rect.center().y),
        Vec2::splat(icon_w),
    );
    theme::paint_play_triangle(ui.painter(), tri_rect, theme::PRIMARY_TEXT);
    ui.painter().galley(
        Pos2::new(start_x + icon_w + gap, rect.center().y - galley.size().y * 0.5),
        galley,
        theme::PRIMARY_TEXT,
    );
    resp
}

fn render_cast_card(
    ui: &mut egui::Ui,
    member: &crate::models::CastMember,
    is_resolving: bool,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> bool {
    let card_w = 148.0;
    let card_h = 54.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
    let hovered = resp.hovered() || resp.is_pointer_button_down_on();
    let fill = if hovered {
        theme::BG_CARD_HOVER
    } else {
        theme::BG_CARD
    };
    let border = if hovered {
        theme::GOLD_BORDER_SUBTLE
    } else {
        theme::BORDER_SUBTLE
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let portrait_rect = Rect::from_min_size(rect.min + Vec2::new(7.0, 7.0), Vec2::splat(40.0));
    let p_rounding = CornerRadius::same(8);
    if !member.profile_path.is_empty()
        && let Some((tex, tex_size)) =
            image_cache.get_or_request_sized(&member.profile_path, rt, client, tx, ui.ctx())
    {
        theme::paint_rounded_image_aspect_fill(ui, portrait_rect, p_rounding, tex, tex_size);
    } else {
        let pp = ui.painter_at(portrait_rect);
        theme::paint_placeholder_gradient(&pp, portrait_rect, p_rounding);
        let initials: String = member
            .name
            .split_whitespace()
            .take(2)
            .filter_map(|w| w.chars().next())
            .collect();
        pp.text(
            portrait_rect.center(),
            egui::Align2::CENTER_CENTER,
            if initials.is_empty() { "?" } else { &initials },
            egui::FontId::proportional(13.0),
            theme::TEXT_MUTED,
        );
    }

    let spinner_reserve = if is_resolving { 18.0 } else { 0.0 };
    let text_left = portrait_rect.max.x + 8.0;
    let text_w = (rect.max.x - 8.0 - spinner_reserve - text_left).max(32.0);
    let mut name_job = egui::text::LayoutJob::simple(
        member.name.clone(),
        egui::FontId::proportional(12.0),
        theme::TEXT_PRIMARY,
        text_w,
    );
    name_job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
    let name_g = ui.painter().layout_job(name_job);
    let text_cy = rect.center().y;

    if member.character.is_empty() {
        ui.painter().galley(
            Pos2::new(text_left, text_cy - name_g.size().y * 0.5),
            name_g,
            theme::TEXT_PRIMARY,
        );
    } else {
        let mut char_job = egui::text::LayoutJob::simple(
            member.character.clone(),
            egui::FontId::proportional(10.5),
            theme::TEXT_MUTED,
            text_w,
        );
        char_job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
        let char_g = ui.painter().layout_job(char_job);
        let total_h = name_g.size().y + 2.0 + char_g.size().y;
        let top_y = text_cy - total_h * 0.5;
        ui.painter()
            .galley(Pos2::new(text_left, top_y), name_g.clone(), theme::TEXT_PRIMARY);
        ui.painter().galley(
            Pos2::new(text_left, top_y + name_g.size().y + 2.0),
            char_g,
            theme::TEXT_MUTED,
        );
    }

    if is_resolving {
        let spin_rect = Rect::from_center_size(
            Pos2::new(rect.max.x - 14.0, rect.center().y),
            Vec2::splat(12.0),
        );
        let mut spin_ui = ui.new_child(egui::UiBuilder::new().max_rect(spin_rect));
        spin_ui.add(egui::Spinner::new().size(12.0));
    }

    let resp = resp.on_hover_text("Open IMDb profile");
    resp.clicked() && !is_resolving && !member.name.trim().is_empty()
}

fn streaming_monogram_colors(name: &str) -> (Color32, Color32) {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("net") {
        (Color32::from_rgb(92, 24, 30), Color32::from_rgb(252, 165, 165))
    } else if lower.starts_with("vid") {
        (Color32::from_rgb(22, 52, 96), Color32::from_rgb(147, 197, 253))
    } else {
        let hash = lower
            .bytes()
            .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(u32::from(b)));
        match hash % 3 {
            0 => (Color32::from_rgb(56, 32, 92), Color32::from_rgb(216, 180, 254)),
            1 => (Color32::from_rgb(19, 72, 68), Color32::from_rgb(94, 234, 212)),
            _ => (Color32::from_rgb(38, 44, 88), Color32::from_rgb(165, 180, 252)),
        }
    }
}

fn paint_streaming_provider_pill(ui: &mut egui::Ui, prov: &WatchProvider) -> egui::Response {
    let name_g = ui.painter().layout_no_wrap(
        prov.provider_name.clone(),
        egui::FontId::proportional(12.0),
        theme::TEXT_PRIMARY,
    );
    let has_type = !prov.provider_type.is_empty();
    let type_g = has_type.then(|| {
        ui.painter().layout_no_wrap(
            prov.provider_type.clone(),
            egui::FontId::proportional(11.0),
            theme::TEXT_MUTED,
        )
    });
    let mono_sz = 20.0;
    let extra_w = type_g.as_ref().map_or(0.0, |g| 10.0 + g.size().x);
    let w = 8.0 + mono_sz + 8.0 + name_g.size().x + extra_w + 10.0;
    let h = 34.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

    let border = if resp.hovered() {
        theme::GOLD_BORDER_SUBTLE
    } else {
        theme::BORDER_SUBTLE
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), theme::BG_CARD);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let mono_rect = Rect::from_center_size(
        Pos2::new(rect.min.x + 8.0 + mono_sz * 0.5, rect.center().y),
        Vec2::splat(mono_sz),
    );
    let (mbg, mfg) = streaming_monogram_colors(&prov.provider_name);
    ui.painter()
        .rect_filled(mono_rect, CornerRadius::same(5), mbg);
    let ch = prov
        .provider_name
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string());
    ui.painter().text(
        mono_rect.center(),
        egui::Align2::CENTER_CENTER,
        ch,
        egui::FontId::proportional(11.0),
        mfg,
    );

    let mut x = mono_rect.max.x + 8.0;
    let name_w = name_g.size().x;
    ui.painter().galley(
        Pos2::new(x, rect.center().y - name_g.size().y * 0.5),
        name_g,
        theme::TEXT_PRIMARY,
    );
    x += name_w;
    if let Some(tg) = type_g {
        ui.painter()
            .circle_filled(Pos2::new(x + 5.0, rect.center().y + 0.5), 1.3, theme::TEXT_MUTED);
        ui.painter().galley(
            Pos2::new(x + 10.0, rect.center().y - tg.size().y * 0.5),
            tg,
            theme::TEXT_MUTED,
        );
    }
    resp
}

fn paint_reference_pill(ui: &mut egui::Ui, prov: &WatchProvider) -> egui::Response {
    let lower = prov.provider_name.to_ascii_lowercase();
    let is_imdb = lower == "imdb" || lower.starts_with("imdb ");
    let is_rt = lower.contains("rotten tomatoes");
    let display = if is_imdb {
        "IMDb Reference".to_string()
    } else if is_rt {
        "Rotten Tomatoes Reviews".to_string()
    } else {
        prov.provider_name.clone()
    };
    let galley = ui.painter().layout_no_wrap(
        display,
        egui::FontId::proportional(11.5),
        theme::TEXT_HERO_EYEBROW,
    );
    let lead_w = if is_imdb { 28.0 } else if is_rt { 14.0 } else { 0.0 };
    let lead_gap = if lead_w > 0.0 { 6.0 } else { 0.0 };
    let link_w = 11.0;
    let w = 9.0 + lead_w + lead_gap + galley.size().x + 6.0 + link_w + 9.0;
    let h = 30.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

    let border = if resp.hovered() {
        theme::GOLD_BORDER_SUBTLE
    } else {
        theme::BORDER_SUBTLE
    };
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(8),
        Color32::from_rgb(14, 17, 23),
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let mut x = rect.min.x + 9.0;
    if is_imdb {
        let badge_r = Rect::from_center_size(
            Pos2::new(x + 14.0, rect.center().y),
            Vec2::new(28.0, 15.0),
        );
        ui.painter()
            .rect_filled(badge_r, CornerRadius::same(4), theme::PRIMARY);
        ui.painter().text(
            badge_r.center(),
            egui::Align2::CENTER_CENTER,
            "IMDb",
            egui::FontId::proportional(8.5),
            theme::PRIMARY_TEXT,
        );
        x += lead_w + lead_gap;
    } else if is_rt {
        let tr = Rect::from_center_size(
            Pos2::new(x + 7.0, rect.center().y),
            Vec2::splat(13.0),
        );
        theme::paint_tomato_dot_icon(ui.painter(), tr);
        x += lead_w + lead_gap;
    }

    let gw = galley.size().x;
    ui.painter().galley(
        Pos2::new(x, rect.center().y - galley.size().y * 0.5),
        galley,
        theme::TEXT_HERO_EYEBROW,
    );
    let icon_r = Rect::from_center_size(
        Pos2::new(x + gw + 6.0 + link_w * 0.5, rect.center().y),
        Vec2::splat(link_w),
    );
    theme::paint_external_link_icon(ui.painter(), icon_r, theme::TEXT_MUTED);
    resp
}

fn paint_editor_status_pill(
    ui: &mut egui::Ui,
    status: WatchStatus,
    active: bool,
) -> egui::Response {
    let (pill_bg, pill_border, pill_fg) = theme::status_pill_colors(status);
    let dot_c = theme::status_dot_color(status);
    let fg = if active {
        pill_fg
    } else {
        theme::TEXT_MUTED
    };
    let galley = ui.painter().layout_no_wrap(
        status.as_str().to_string(),
        egui::FontId::proportional(11.5),
        fg,
    );
    let w = 10.0 + 7.0 + 5.0 + galley.size().x + 11.0;
    let h = 28.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

    let bg = if active {
        pill_bg
    } else if resp.hovered() {
        theme::BG_CARD_HOVER
    } else {
        INPUT_BG
    };
    let border = if active {
        pill_border
    } else {
        theme::BORDER_SUBTLE
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(255), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(if active { 1.4 } else { 1.0 }, border),
        egui::StrokeKind::Inside,
    );
    let dot_center = Pos2::new(rect.min.x + 13.0, rect.center().y);
    ui.painter().circle_filled(dot_center, 3.2, dot_c);
    ui.painter().galley(
        Pos2::new(dot_center.x + 8.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp
}

fn paint_stepper_btn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(26.0, 26.0), Sense::click());
    let bg = if resp.hovered() {
        theme::BG_CARD_HOVER
    } else {
        INPUT_BG
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.0),
        theme::TEXT_PRIMARY,
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_prov(name: &str, kind: &str) -> WatchProvider {
        WatchProvider {
            provider_name: name.to_string(),
            logo_path: String::new(),
            provider_type: kind.to_string(),
            link: "https://example.com".to_string(),
        }
    }

    #[test]
    fn is_reference_provider_classifies_links_accurately() {
        assert!(is_reference_provider(&mk_prov("IMDb", "Reference")));
        assert!(is_reference_provider(&mk_prov("IMDb Page", "Info")));
        assert!(is_reference_provider(&mk_prov("Rotten Tomatoes", "Reviews")));
        assert!(!is_reference_provider(&mk_prov("Net11", "Web Stream")));
        assert!(!is_reference_provider(&mk_prov("Vidbox", "Web Stream")));
        assert!(!is_reference_provider(&mk_prov("Netflix", "Subscription")));
        assert!(!is_reference_provider(&mk_prov("Anikoto", "Web Stream")));
    }

    #[test]
    fn partition_providers_keeps_streaming_and_references_disjoint() {
        let providers = WatchProvidersResult {
            region: "US".to_string(),
            tmdb_link: String::new(),
            flatrate: vec![
                mk_prov("Net11", "Web Stream"),
                mk_prov("IMDb", "Reference"),
            ],
            rent: vec![mk_prov("Vidbox", "Web Stream")],
            buy: vec![mk_prov("Rotten Tomatoes", "Reviews")],
        };
        let (streaming, refs) = partition_providers(&providers);
        assert_eq!(streaming.len(), 2);
        assert_eq!(refs.len(), 2);
        assert_eq!(streaming[0].provider_name, "Net11");
        assert_eq!(streaming[1].provider_name, "Vidbox");
        assert_eq!(refs[0].provider_name, "IMDb");
        assert_eq!(refs[1].provider_name, "Rotten Tomatoes");
    }

    #[test]
    fn partition_providers_moves_cinejoy_to_index_zero() {
        let providers = WatchProvidersResult {
            flatrate: vec![
                WatchProvider {
                    provider_name: "Net11".into(),
                    provider_type: "Web Stream".into(),
                    link: "https://netmirror.app/?s=Extraction".into(),
                    ..Default::default()
                },
                WatchProvider {
                    provider_name: "Vidbox".into(),
                    provider_type: "Web Stream".into(),
                    link: "https://vidbox.to/search?q=Extraction".into(),
                    ..Default::default()
                },
                WatchProvider {
                    provider_name: "Cinejoy".into(),
                    provider_type: "Web Stream".into(),
                    link: "https://cinejoy.pk/movie/545609-extraction-2020".into(),
                    ..Default::default()
                },
                WatchProvider {
                    provider_name: "IMDb".into(),
                    provider_type: "Reference".into(),
                    link: "https://www.imdb.com/title/tt8936646/".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let (streaming, refs) = partition_providers(&providers);
        let names: Vec<&str> = streaming.iter().map(|p| p.provider_name.as_str()).collect();
        assert_eq!(names, vec!["Cinejoy", "Net11", "Vidbox"]);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].provider_name, "IMDb");
    }

    #[test]
    fn details_state_initializes_copied_title_until_none_and_renders_pill() {
        let dir = std::env::temp_dir().join("cinevault_copy_title_test");
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = reqwest::Client::new();
        let mut image_cache = ImageCache::new(dir.clone());
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let status_index = LibraryStatusIndex::default();
        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);

        let samples = vec![
            MediaItem {
                tmdb_id: 157336,
                media_type: "movie".into(),
                title: "Interstellar".into(),
                ..Default::default()
            },
            MediaItem {
                tmdb_id: 66732,
                media_type: "tv".into(),
                title: "Stranger Things".into(),
                ..Default::default()
            },
            MediaItem {
                tmdb_id: 0,
                media_type: "tv".into(),
                is_anime: true,
                title: "Death Note".into(),
                ..Default::default()
            },
        ];

        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };

        for item in samples {
            let mut state = DetailsState::open(item, None, WatchProvidersResult::default());
            assert!(state.copied_title_until.is_none());

            // Idle ("Copy Title")
            let mut out = ctx.run_ui(raw_input.clone(), |ui| {
                let _ = render_details_view(
                    ui,
                    &mut state,
                    &status_index,
                    &mut image_cache,
                    rt.handle(),
                    &client,
                    &tx,
                    0.0,
                );
            });
            out.textures_delta.clear();

            // Active ("Copied")
            state.copied_title_until =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
            let mut out2 = ctx.run_ui(raw_input.clone(), |ui| {
                let _ = render_details_view(
                    ui,
                    &mut state,
                    &status_index,
                    &mut image_cache,
                    rt.handle(),
                    &client,
                    &tx,
                    0.0,
                );
            });
            out2.textures_delta.clear();
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn details_view_loaded_white_poster_has_no_dark_placeholder_mesh() {
        let dir = std::env::temp_dir().join("cinevault_white_poster_corner_test");
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = reqwest::Client::new();
        let mut image_cache = ImageCache::new(dir.clone());
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let status_index = LibraryStatusIndex::default();
        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);

        let poster_url = "https://example.com/forrest_gump_white.png";
        let backdrop_url = "https://example.com/forrest_gump_bg.png";
        let white_poster = vec![255u8; 4 * 6 * 4];
        let white_backdrop = vec![255u8; 16 * 9 * 4];
        image_cache.insert_decoded(&ctx, poster_url.to_string(), 4, 6, white_poster);
        image_cache.insert_decoded(&ctx, backdrop_url.to_string(), 16, 9, white_backdrop);

        let item = MediaItem {
            tmdb_id: 13,
            media_type: "movie".into(),
            title: "Forrest Gump".into(),
            poster_path: poster_url.into(),
            backdrop_path: backdrop_url.into(),
            ..Default::default()
        };
        let mut state = DetailsState::open(item, None, WatchProvidersResult::default());
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };

        let mut out = ctx.run_ui(raw_input, |ui| {
            let _ = render_details_view(
                ui,
                &mut state,
                &status_index,
                &mut image_cache,
                rt.handle(),
                &client,
                &tx,
                0.0,
            );
        });
        out.textures_delta.clear();

        // Confirm no placeholder gradient dark vertex (24, 29, 42) is emitted in poster area
        let top_placeholder = Color32::from_rgb(24, 29, 42);
        for clipped in &out.shapes {
            if let egui::Shape::Mesh(mesh) = &clipped.shape {
                let has_placeholder_color = mesh.vertices.iter().any(|v| v.color == top_placeholder);
                assert!(
                    !has_placeholder_color,
                    "loaded poster must not paint placeholder gradient mesh underneath"
                );
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn classify_hero_backdrop_mode_handles_landscape_panoramic_and_portrait() {
        assert_eq!(
            classify_hero_backdrop_mode(Vec2::new(1920.0, 1080.0)),
            HeroBackdropMode::LandscapeFill
        );
        assert_eq!(
            classify_hero_backdrop_mode(Vec2::new(1600.0, 400.0)),
            HeroBackdropMode::PanoramicFitWithAmbient
        );
        assert_eq!(
            classify_hero_backdrop_mode(Vec2::new(1000.0, 1500.0)),
            HeroBackdropMode::PortraitAmbientBlur
        );
        assert_eq!(
            classify_hero_backdrop_mode(Vec2::ZERO),
            HeroBackdropMode::PortraitAmbientBlur
        );
    }

    #[test]
    fn option_a_hero_metrics_leave_upper_banner_unobstructed() {
        let m = compute_hero_layout_metrics(Pos2::ZERO, 412.0, 32.0);
        let unobstructed_ratio = (m.poster_rect.min.y - m.banner_rect.min.y) / m.banner_rect.height();
        assert!(
            unobstructed_ratio >= 0.60,
            "expected >= 60% unobstructed banner above poster, got {unobstructed_ratio:.2}"
        );
        // Option 1: right column starts strictly flush with the top of the poster
        assert_eq!(m.info_origin.y, m.poster_rect.min.y);
        assert!(m.info_origin.x > m.poster_rect.max.x);
        assert!(m.info_w >= 120.0);
    }

    #[test]
    fn option1_right_column_flush_and_overflow_safety() {
        let poster = Rect::from_min_size(Pos2::new(14.0, 190.0), Vec2::new(109.0, 164.0));
        let btn_h = 33.0;

        // Normal 1-2 line title (True Detective, Extraction, etc.): top & bottom flush
        let (col_top, btn_top, btn_bottom) =
            compute_option1_right_column_layout(poster, 96.0, btn_h);
        assert_eq!(col_top, poster.min.y);
        assert_eq!(btn_bottom, poster.max.y);
        assert!(btn_top >= poster.min.y + 96.0 + 8.0);

        // Overflow safety (extra-tall metadata): never overlaps text
        let (col_top_ov, btn_top_ov, btn_bottom_ov) =
            compute_option1_right_column_layout(poster, 140.0, btn_h);
        assert_eq!(col_top_ov, poster.min.y);
        assert_eq!(btn_top_ov, poster.min.y + 140.0 + 8.0);
        assert_eq!(btn_bottom_ov, btn_top_ov + btn_h);
    }

    #[test]
    fn details_view_renders_all_three_hero_backdrop_modes_headless() {
        let dir = std::env::temp_dir().join("cinevault_hero_modes_test");
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let client = reqwest::Client::new();
        let mut image_cache = ImageCache::new(dir.clone());
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let status_index = LibraryStatusIndex::default();
        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);

        let cases = [
            ("https://example.com/land.png", 16u32, 9u32, "Landscape"),
            ("https://example.com/pano.png", 24u32, 6u32, "Panoramic"),
            ("https://example.com/port.png", 6u32, 9u32, "Portrait"),
        ];
        for (url, w, h, title) in cases {
            let rgba = vec![200u8; (w * h * 4) as usize];
            image_cache.insert_decoded(&ctx, url.to_string(), w, h, rgba);
            let blur_rgba = vec![120u8; 4 * 4 * 4];
            image_cache.insert_decoded(&ctx, format!("__blur__::{url}"), 4, 4, blur_rgba);

            let item = MediaItem {
                tmdb_id: 77,
                media_type: "movie".into(),
                title: title.into(),
                hero_backdrop_url: Some(url.to_string()),
                poster_path: "https://example.com/port.png".into(),
                ..Default::default()
            };
            let mut state = DetailsState::open(item, None, WatchProvidersResult::default());
            let raw_input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw_input, |ui| {
                let _ = render_details_view(
                    ui,
                    &mut state,
                    &status_index,
                    &mut image_cache,
                    rt.handle(),
                    &client,
                    &tx,
                    32.0,
                );
            });
            out.textures_delta.clear();
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
