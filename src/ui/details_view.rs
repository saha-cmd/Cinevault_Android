use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};

use crate::android_bridge;
use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{
    AppEvent, LibraryEntry, MediaGenre, MediaItem, WatchProvidersResult, WatchStatus,
    format_duration_seconds, now_timestamp, parse_duration_seconds,
};
use crate::ui::poster_card;
use crate::ui::theme;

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
}

impl DetailsState {
    pub fn open(item: MediaItem, existing: Option<LibraryEntry>, providers: WatchProvidersResult) -> Self {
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
    OpenDetails(MediaItem),
    SaveEntry(LibraryEntry),
    RemoveEntry(LibraryEntry),
}

pub fn render_details_view(
    ui: &mut egui::Ui,
    state: &mut DetailsState,
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<DetailsAction> {
    let mut action: Option<DetailsAction> = None;

    ui.horizontal(|ui| {
        if theme::glass_button(ui, "Back").clicked() {
            action = Some(DetailsAction::Back);
        }
        if state.is_loading {
            ui.spinner();
            ui.label(
                egui::RichText::new("Enriching metadata...")
                    .color(theme::TEXT_MUTED)
                    .size(12.5),
            );
        }
    });

    ui.add_space(8.0);

    // 1. Hero Backdrop + Poster Header
    let avail_w = ui.available_width();
    let backdrop_h = 200.0;
    let (hero_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, backdrop_h), Sense::hover());
    let painter = ui.painter_at(hero_rect);
    painter.rect_filled(hero_rect, CornerRadius::same(14), theme::BG_CARD);

    let bg_url = if !state.item.backdrop_path.is_empty() {
        &state.item.backdrop_path
    } else {
        &state.item.poster_path
    };
    theme::paint_placeholder_gradient(&painter, hero_rect, CornerRadius::same(14));
    if let Some((tex, tex_size)) = image_cache.get_or_request_sized(bg_url, rt, client, tx, ui.ctx()) {
        theme::paint_image_aspect_fill(&painter, hero_rect, tex, tex_size, Color32::WHITE);
        painter.rect_filled(
            hero_rect,
            CornerRadius::same(14),
            Color32::from_rgba_unmultiplied(8, 10, 15, 165),
        );
    }

    let poster_w = 104.0;
    let poster_h = 156.0;
    let poster_rect = Rect::from_min_size(
        hero_rect.min + Vec2::new(14.0, 22.0),
        Vec2::new(poster_w, poster_h),
    );
    theme::paint_placeholder_gradient(&painter, poster_rect, CornerRadius::same(10));
    if let Some((ptex, ptex_size)) =
        image_cache.get_or_request_sized(&state.item.poster_path, rt, client, tx, ui.ctx())
    {
        theme::paint_image_aspect_fill(&painter, poster_rect, ptex, ptex_size, Color32::WHITE);
    }
    painter.rect_stroke(
        poster_rect,
        CornerRadius::same(10),
        Stroke::new(1.0, theme::GOLD_BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    // Title block right of poster
    let info_rect = Rect::from_min_max(
        Pos2::new(poster_rect.max.x + 14.0, hero_rect.min.y + 20.0),
        hero_rect.max - Vec2::new(14.0, 14.0),
    );
    let mut info_ui = ui.new_child(egui::UiBuilder::new().max_rect(info_rect));
    let cat = state.item.category();
    let (cat_bg, cat_fg) = theme::category_badge_colors(cat);
    theme::draw_badge(&mut info_ui, cat.badge_label(), cat_bg, cat_bg, cat_fg, 11.0);
    info_ui.add_space(4.0);
    info_ui.label(
        egui::RichText::new(&state.item.title)
            .color(theme::TEXT_PRIMARY)
            .strong()
            .size(19.0),
    );
    if !state.item.original_title.is_empty() && state.item.original_title != state.item.title {
        info_ui.label(
            egui::RichText::new(&state.item.original_title)
                .color(theme::TEXT_MUTED)
                .size(12.5),
        );
    }
    if !state.item.tagline.is_empty() {
        info_ui.label(
            egui::RichText::new(&state.item.tagline)
                .color(theme::TEXT_HERO_EYEBROW)
                .italics()
                .size(12.0),
        );
    }

    let mut meta_parts = Vec::new();
    if !state.item.release_year.is_empty() {
        meta_parts.push(state.item.release_year.clone());
    }
    if state.item.runtime > 0 {
        meta_parts.push(format!("{} min", state.item.runtime));
    }
    if state.item.total_seasons > 0 {
        meta_parts.push(format!("{}S", state.item.total_seasons));
    }
    if state.item.total_episodes > 0 {
        meta_parts.push(format!("{} Ep", state.item.total_episodes));
    }
    if !meta_parts.is_empty() {
        info_ui.label(
            egui::RichText::new(meta_parts.join(" | "))
                .color(theme::TEXT_MUTED)
                .size(12.5),
        );
    }

    ui.add_space(12.0);

    // 2. Ratings Strip
    ui.horizontal_wrapped(|ui| {
        if state.item.imdb_rating > 0.0 {
            theme::draw_badge(
                ui,
                &format!("IMDb {:.1}", state.item.imdb_rating),
                Color32::from_rgb(38, 29, 12),
                theme::GOLD_RATING,
                theme::GOLD_RATING,
                12.5,
            );
        }
        if !state.item.rotten_tomatoes_rating.is_empty() {
            theme::draw_badge(
                ui,
                &format!("RT {}", state.item.rotten_tomatoes_rating),
                Color32::from_rgb(56, 20, 24),
                theme::TEXT_DANGER,
                theme::TEXT_DANGER,
                12.5,
            );
        }
        if !state.item.metacritic_rating.is_empty() {
            theme::draw_badge(
                ui,
                &format!("MC {}", state.item.metacritic_rating),
                Color32::from_rgb(18, 45, 36),
                theme::TEXT_SUCCESS,
                theme::TEXT_SUCCESS,
                12.5,
            );
        }
        if state.item.tmdb_rating > 0.0 {
            theme::draw_badge(
                ui,
                &format!("TMDB {:.1}", state.item.tmdb_rating),
                theme::BG_CARD,
                theme::BORDER_CARD,
                theme::TEXT_NAV_INACTIVE,
                12.5,
            );
        }
    });

    ui.add_space(8.0);

    // 3. Genre Chips
    if !state.item.genres.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for g in &state.item.genres {
                theme::draw_badge(
                    ui,
                    g,
                    theme::BG_INPUT,
                    theme::BORDER_SUBTLE,
                    theme::TEXT_NAV_INACTIVE,
                    11.5,
                );
            }
        });
        ui.add_space(10.0);
    }

    // 4. Watch Trailer CTA
    if !state.item.trailer_url.is_empty() {
        if theme::gold_button(ui, "Watch Trailer").clicked() {
            android_bridge::open_external_url(&state.item.trailer_url);
        }
        ui.add_space(10.0);
    }

    // 5. Synopsis
    if !state.item.overview.is_empty() {
        ui.label(
            egui::RichText::new("Synopsis")
                .color(theme::TEXT_PRIMARY)
                .strong()
                .size(16.0),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(&state.item.overview)
                .color(theme::TEXT_NAV_INACTIVE)
                .size(13.5),
        );
        ui.add_space(12.0);
    }

    // 6. Top Cast Strip
    if !state.item.cast.is_empty() {
        ui.label(
            egui::RichText::new("Top Cast")
                .color(theme::TEXT_PRIMARY)
                .strong()
                .size(16.0),
        );
        ui.add_space(6.0);
        egui::ScrollArea::horizontal()
            .id_salt("details_cast_strip")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for member in &state.item.cast {
                        egui::Frame::NONE
                            .fill(theme::BG_CARD)
                            .stroke(Stroke::new(1.0, theme::BORDER_CARD))
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_width(110.0);
                                let (p_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(94.0, 94.0),
                                    Sense::hover(),
                                );
                                let p = ui.painter_at(p_rect);
                                p.rect_filled(p_rect, CornerRadius::same(8), theme::BG_CW_CARD);
                                if let Some(tex) = image_cache.get_or_request(
                                    &member.profile_path,
                                    rt,
                                    client,
                                    tx,
                                    ui.ctx(),
                                ) {
                                    p.image(
                                        tex,
                                        p_rect,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                }
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&member.name)
                                            .color(theme::TEXT_PRIMARY)
                                            .strong()
                                            .size(12.0),
                                    )
                                    .truncate(),
                                );
                                if !member.character.is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&member.character)
                                                .color(theme::TEXT_MUTED)
                                                .size(11.0),
                                        )
                                        .truncate(),
                                    );
                                }
                            });
                    }
                });
            });
        ui.add_space(12.0);
    }

    // 7. Where to Watch
    ui.label(
        egui::RichText::new(format!("Where to Watch ({})", state.providers.region))
            .color(theme::TEXT_PRIMARY)
            .strong()
            .size(16.0),
    );
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for prov in state
            .providers
            .flatrate
            .iter()
            .chain(state.providers.rent.iter())
            .chain(state.providers.buy.iter())
        {
            let label = if prov.provider_type.is_empty() {
                prov.provider_name.clone()
            } else {
                format!("{} - {}", prov.provider_name, prov.provider_type)
            };
            if theme::glass_button(ui, &label).clicked() && !prov.link.is_empty() {
                android_bridge::open_external_url(&prov.link);
            }
        }
    });

    ui.add_space(16.0);

    // 7b. "More in {Genre}" Horizontal 2:3 Poster Shelf (up to 12 non-completed titles)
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
                        .size(16.0),
                );
                if state.similar_loading {
                    ui.add_space(4.0);
                    ui.spinner();
                }
            });
            ui.add_space(6.0);

            if !filtered_similar.is_empty() {
                let avail_w = ui.available_width();
                let gap = 10.0;
                let card_w = ((avail_w - 3.0 * gap) / 3.25).clamp(96.0, 140.0);
                egui::ScrollArea::horizontal()
                    .id_salt("details_more_in_genre_shelf")
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for similar in filtered_similar {
                                let lib_status = status_index.status_for(
                                    similar.tmdb_id,
                                    &similar.media_type,
                                    &similar.imdb_id,
                                );
                                if let Some(clicked_item) = poster_card::render_shelf_poster_card(
                                    ui,
                                    similar,
                                    card_w,
                                    lib_status,
                                    None,
                                    image_cache,
                                    rt,
                                    client,
                                    tx,
                                ) {
                                    action = Some(DetailsAction::OpenDetails(clicked_item));
                                }
                            }
                        });
                    });
            }
            ui.add_space(14.0);
        }
    }

    // 8. Full Library Editor Card
    egui::Frame::NONE
        .fill(theme::BG_ELEVATED)
        .stroke(Stroke::new(1.0, theme::GOLD_BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new("Library & Progress Editor")
                    .color(theme::PRIMARY)
                    .strong()
                    .size(16.0),
            );
            ui.add_space(8.0);

            // Status pills
            ui.label(egui::RichText::new("Status").color(theme::TEXT_MUTED).size(12.5));
            ui.horizontal_wrapped(|ui| {
                for st in WatchStatus::ALL {
                    let (bg, border, fg) = theme::status_pill_colors(st);
                    let active = state.draft.status == st;
                    let btn = egui::Button::new(
                        egui::RichText::new(st.as_str())
                            .color(if active { theme::TEXT_PRIMARY } else { fg })
                            .strong()
                            .size(12.5),
                    )
                    .fill(if active { bg } else { theme::BG_INPUT })
                    .stroke(Stroke::new(
                        if active { 2.0 } else { 1.0 },
                        if active { theme::PRIMARY } else { border },
                    ))
                    .corner_radius(CornerRadius::same(255))
                    .min_size(Vec2::new(64.0, 36.0));
                    if ui.add(btn).clicked() {
                        state.draft.status = st;
                        if st == WatchStatus::Completed {
                            state.paused_input.clear();
                        }
                        state.draft.clamp_progress();
                    }
                }
            });

            ui.add_space(10.0);

            // Personal rating (0..=10)
            ui.label(
                egui::RichText::new(format!("Personal Rating: {}/10", state.draft.personal_rating))
                    .color(theme::TEXT_MUTED)
                    .size(12.5),
            );
            ui.horizontal_wrapped(|ui| {
                for r in 0..=10i64 {
                    let selected = state.draft.personal_rating == r;
                    let btn = egui::Button::new(
                        egui::RichText::new(if r == 0 { "-".into() } else { r.to_string() })
                            .color(if selected {
                                theme::PRIMARY_TEXT
                            } else {
                                theme::TEXT_PRIMARY
                            })
                            .strong()
                            .size(12.0),
                    )
                    .fill(if selected {
                        theme::PRIMARY
                    } else {
                        theme::BG_INPUT
                    })
                    .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(34.0, 34.0));
                    if ui.add(btn).clicked() {
                        state.draft.personal_rating = r;
                    }
                }
            });

            ui.add_space(10.0);

            // Season & Episode steppers (for episodic items)
            if state.draft.is_episodic() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Season").color(theme::TEXT_MUTED));
                    if ui.button(" - ").clicked() && state.draft.current_season > 1 {
                        state.draft.current_season -= 1;
                        state.draft.clamp_progress();
                    }
                    ui.label(
                        egui::RichText::new(format!("S{}", state.draft.current_season))
                            .strong()
                            .size(15.0),
                    );
                    if ui.button(" + ").clicked() {
                        state.draft.current_season += 1;
                        state.draft.clamp_progress();
                    }

                    ui.add_space(12.0);
                    ui.label(egui::RichText::new("Episode").color(theme::TEXT_MUTED));
                    if ui.button(" - ").clicked() && state.draft.current_episode > 0 {
                        state.draft.current_episode -= 1;
                        state.draft.clamp_progress();
                    }
                    let max_ep = state.draft.episodes_in_current_season();
                    let ep_txt = if max_ep > 0 {
                        format!("Ep {}/{}", state.draft.current_episode, max_ep)
                    } else {
                        format!("Ep {}", state.draft.current_episode)
                    };
                    ui.label(egui::RichText::new(ep_txt).strong().size(15.0));
                    if ui.button(" + ").clicked() {
                        state.draft.current_episode += 1;
                        state.draft.clamp_progress();
                    }

                    if theme::gold_button(ui, "+1 Ep").clicked() {
                        state.draft.increment_episode();
                        state.paused_input.clear();
                    }
                });
                ui.add_space(8.0);
            }

            // Pause timestamp input (MM:SS or HH:MM:SS)
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Paused At (MM:SS / HH:MM:SS):")
                        .color(theme::TEXT_MUTED)
                        .size(12.5),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut state.paused_input)
                        .hint_text("e.g. 24:15")
                        .desired_width(110.0),
                );
                if ui.button("Clear").clicked() {
                    state.paused_input.clear();
                    state.draft.paused_at_seconds = 0;
                }
            });

            ui.add_space(8.0);
            ui.label(egui::RichText::new("Notes").color(theme::TEXT_MUTED).size(12.5));
            ui.add(
                egui::TextEdit::multiline(&mut state.draft.personal_notes)
                    .hint_text("Write personal thoughts, rewatch notes, or timestamps...")
                    .desired_rows(3)
                    .desired_width(ui.available_width()),
            );

            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                let save_label = if state.in_library {
                    "Save Changes"
                } else {
                    "Add to Library"
                };
                if theme::gold_button(ui, save_label).clicked() {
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
                            .size(14.0),
                    )
                    .fill(Color32::from_rgb(45, 20, 26))
                    .stroke(Stroke::new(1.0, theme::TEXT_DANGER))
                    .corner_radius(CornerRadius::same(255))
                    .min_size(Vec2::new(96.0, 40.0));
                    if ui.add(rem_btn).clicked() {
                        action = Some(DetailsAction::RemoveEntry(state.draft.clone()));
                    }
                }
            });
        });

    action
}
