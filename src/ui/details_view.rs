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
const POSTER_W: f32 = 104.0;
const POSTER_H: f32 = 156.0;
const INPUT_BG: Color32 = Color32::from_rgb(12, 15, 22); // #0C0F16
const SYNOPSIS_COLLAPSE_CHARS: usize = 220;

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
    let info_w = (avail_w - PAD_X * 2.0 - POSTER_W - 14.0).max(120.0);

    // Pre-estimate right info column height so the hero container expands cleanly with zero clipping
    let info_est_h = estimate_info_column_height(ui.painter(), &state.item, info_w);
    let content_h = POSTER_H.max(info_est_h);
    let top_bar_clear = top_inset + 58.0;
    let hero_h = (265.0 + top_inset).max(top_bar_clear + content_h + 14.0);

    // 1. Cinematic Full-Bleed Hero Header (zero horizontal margin, flush at top under status bar)
    let (hero_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, hero_h), Sense::hover());
    let bg_url = if !state.item.backdrop_path.is_empty() {
        &state.item.backdrop_path
    } else {
        &state.item.poster_path
    };
    let backdrop_painter = ui.painter_at(hero_rect);
    theme::paint_placeholder_gradient(&backdrop_painter, hero_rect, CornerRadius::ZERO);
    if let Some((tex, tex_size)) =
        image_cache.get_or_request_sized(bg_url, rt, client, tx, ui.ctx())
    {
        theme::paint_image_aspect_fill_aligned(
            &backdrop_painter,
            hero_rect,
            tex,
            tex_size,
            0.18,
            Color32::WHITE,
        );
    }
    paint_details_backdrop_scrim(&backdrop_painter, hero_rect);

    // Floating translucent circular Back button (clears Android status bar / cutout)
    let back_center = Pos2::new(hero_rect.min.x + PAD_X + 18.0, hero_rect.min.y + top_inset + 28.0);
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
            Pos2::new(hero_rect.max.x - PAD_X - 14.0, back_center.y),
            Vec2::splat(18.0),
        );
        let mut spin_ui = ui.new_child(egui::UiBuilder::new().max_rect(spin_rect));
        spin_ui.add(egui::Spinner::new().size(15.0));
    }

    // Overlapping 2:3 Poster (left) + Metadata Stack (right) bottom-aligned near hero base
    let bottom_y = hero_rect.max.y - 12.0;
    let poster_rect = Rect::from_min_size(
        Pos2::new(hero_rect.min.x + PAD_X, bottom_y - POSTER_H),
        Vec2::new(POSTER_W, POSTER_H),
    );
    let poster_rounding = CornerRadius::same(10);
    let poster_painter = ui.painter_at(poster_rect);
    theme::paint_placeholder_gradient(&poster_painter, poster_rect, poster_rounding);
    let p_url = if !state.item.poster_path.is_empty() {
        &state.item.poster_path
    } else {
        &state.item.backdrop_path
    };
    if let Some((ptex, ptex_size)) =
        image_cache.get_or_request_sized(p_url, rt, client, tx, ui.ctx())
    {
        theme::paint_rounded_image_aspect_fill(ui, poster_rect, poster_rounding, ptex, ptex_size);
    }
    ui.painter().rect_stroke(
        poster_rect,
        poster_rounding,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(232, 176, 75, 115)),
        egui::StrokeKind::Inside,
    );

    // Right Info Column anchored bottom-up inside the scrim for tight visual balance
    let info_rect = Rect::from_min_max(
        Pos2::new(poster_rect.max.x + 14.0, hero_rect.min.y + top_bar_clear),
        Pos2::new(hero_rect.max.x - PAD_X, bottom_y),
    );
    let mut info_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(info_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    info_ui.set_max_width(info_w);
    info_ui.spacing_mut().item_spacing.y = 4.0;

    // Push info stack softly toward bottom if poster is taller than text
    let vertical_slack = (info_rect.height() - info_est_h).max(0.0);
    if vertical_slack > 4.0 {
        info_ui.add_space(vertical_slack);
    }

    // Uppercase category badge pill
    let cat = state.item.category();
    let (cat_bg, cat_fg) = theme::library_category_badge_colors(cat);
    paint_compact_pill(&mut info_ui, &cat.badge_label().to_uppercase(), cat_bg, cat_bg, cat_fg, 9.5, 4);

    // Title (crisp bold #F8FAFC, wraps cleanly up to 3 lines)
    let mut title_job = egui::text::LayoutJob::simple(
        state.item.title.clone(),
        egui::FontId::proportional(19.5),
        theme::TEXT_PRIMARY,
        info_w,
    );
    title_job.wrap = egui::text::TextWrapping {
        max_rows: 3,
        break_anywhere: false,
        overflow_character: Some('.'),
        ..Default::default()
    };
    info_ui.add(egui::Label::new(title_job).selectable(false));

    // Tagline / Byline (up to 2 lines)
    if !state.item.tagline.is_empty() {
        let mut tag_job = egui::text::LayoutJob::simple(
            state.item.tagline.clone(),
            egui::FontId::proportional(11.5),
            theme::TEXT_HERO_EYEBROW,
            info_w,
        );
        tag_job.wrap = egui::text::TextWrapping {
            max_rows: 2,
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
                        .size(11.0),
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
                            .size(12.5),
                    );
                    ui.label(
                        egui::RichText::new("IMDb")
                            .color(theme::TEXT_MUTED)
                            .size(10.0),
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
                            .size(12.5),
                    );
                    ui.label(
                        egui::RichText::new("RT")
                            .color(theme::TEXT_MUTED)
                            .size(10.0),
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
                            .size(12.5),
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
                            .size(12.5),
                    );
                    ui.label(
                        egui::RichText::new("TMDB")
                            .color(theme::TEXT_MUTED)
                            .size(10.0),
                    );
                });
            }
        });
    }

    // Watch Trailer CTA (compact gold capsule with vector play triangle)
    if !state.item.trailer_url.is_empty() {
        info_ui.add_space(2.0);
        if paint_watch_trailer_pill(&mut info_ui).clicked() {
            android_bridge::open_external_url(&state.item.trailer_url);
        }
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
                        if paint_streaming_provider_pill(ui, prov).clicked()
                            && !prov.link.is_empty()
                        {
                            android_bridge::open_external_url(&prov.link);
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
    let mut h = 18.0 + 4.0; // category badge pill + gap
    let mut title_job = egui::text::LayoutJob::simple(
        item.title.clone(),
        egui::FontId::proportional(19.5),
        theme::TEXT_PRIMARY,
        info_w,
    );
    title_job.wrap = egui::text::TextWrapping {
        max_rows: 3,
        break_anywhere: false,
        overflow_character: Some('.'),
        ..Default::default()
    };
    h += painter.layout_job(title_job).size().y + 4.0;

    if !item.tagline.is_empty() {
        let mut tag_job = egui::text::LayoutJob::simple(
            item.tagline.clone(),
            egui::FontId::proportional(11.5),
            theme::TEXT_HERO_EYEBROW,
            info_w,
        );
        tag_job.wrap = egui::text::TextWrapping {
            max_rows: 2,
            break_anywhere: false,
            overflow_character: Some('.'),
            ..Default::default()
        };
        h += painter.layout_job(tag_job).size().y + 4.0;
    }

    h += 18.0; // metadata line
    if item.imdb_rating > 0.0
        || !item.rotten_tomatoes_rating.is_empty()
        || !item.metacritic_rating.is_empty()
        || item.tmdb_rating > 0.0
    {
        h += 22.0; // ratings strip
    }
    if !item.trailer_url.is_empty() {
        h += 40.0; // Watch Trailer CTA
    }
    h
}

fn paint_details_backdrop_scrim(painter: &egui::Painter, rect: Rect) {
    // Top subtle vignette -> vivid upper-mid scene -> smooth ramp into solid #080A0F at bottom
    let stops: &[(f32, u8)] = &[
        (0.00, 95),
        (0.22, 20),
        (0.48, 65),
        (0.72, 200),
        (0.90, 245),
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

fn paint_watch_trailer_pill(ui: &mut egui::Ui) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        "Watch Trailer".to_string(),
        egui::FontId::proportional(12.5),
        theme::PRIMARY_TEXT,
    );
    let icon_w = 10.0;
    let gap = 6.0;
    let w = galley.size().x + icon_w + gap + 28.0;
    let h = 34.0;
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
    let pp = ui.painter_at(portrait_rect);
    theme::paint_placeholder_gradient(&pp, portrait_rect, p_rounding);
    if !member.profile_path.is_empty()
        && let Some((tex, tex_size)) =
            image_cache.get_or_request_sized(&member.profile_path, rt, client, tx, ui.ctx())
    {
        theme::paint_rounded_image_aspect_fill(ui, portrait_rect, p_rounding, tex, tex_size);
    } else {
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
}
