use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2, epaint};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{
    AppEvent, LibraryEntry, MediaCategory, MediaGenre, MediaItem, SimilarGenreSet,
    format_duration_seconds,
};
use crate::ui::poster_card;
use crate::ui::theme;

/// UI-only primary category filter pills on Discover Home (keeps canonical `MediaCategory` untouched).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiscoverCategoryTab {
    #[default]
    All,
    Movies,
    WebSeries,
    Anime,
    Documentaries,
}

impl DiscoverCategoryTab {
    pub const ALL: [DiscoverCategoryTab; 5] = [
        DiscoverCategoryTab::All,
        DiscoverCategoryTab::Movies,
        DiscoverCategoryTab::WebSeries,
        DiscoverCategoryTab::Anime,
        DiscoverCategoryTab::Documentaries,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DiscoverCategoryTab::All => "All",
            DiscoverCategoryTab::Movies => "Movies",
            DiscoverCategoryTab::WebSeries => "Web Series",
            DiscoverCategoryTab::Anime => "Anime",
            DiscoverCategoryTab::Documentaries => "Documentaries",
        }
    }

    pub fn to_media_category(self) -> MediaCategory {
        match self {
            DiscoverCategoryTab::All | DiscoverCategoryTab::Documentaries => MediaCategory::All,
            DiscoverCategoryTab::Movies => MediaCategory::Movie,
            DiscoverCategoryTab::WebSeries => MediaCategory::WebSeries,
            DiscoverCategoryTab::Anime => MediaCategory::Anime,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BecauseWatchingBucket {
    #[default]
    All,
    Movies,
    WebSeries,
    Anime,
}

impl BecauseWatchingBucket {
    pub const ALL: [BecauseWatchingBucket; 4] = [
        BecauseWatchingBucket::All,
        BecauseWatchingBucket::Movies,
        BecauseWatchingBucket::WebSeries,
        BecauseWatchingBucket::Anime,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BecauseWatchingBucket::All => "All",
            BecauseWatchingBucket::Movies => "Movies",
            BecauseWatchingBucket::WebSeries => "Web Series",
            BecauseWatchingBucket::Anime => "Anime",
        }
    }
}

pub struct DiscoverState {
    pub selected_tab: DiscoverCategoryTab,
    pub selected_category: MediaCategory,
    pub selected_genre: MediaGenre,
    pub items: Vec<MediaItem>,
    pub page: u32,
    pub is_loading: bool,
    pub error_message: Option<String>,
    pub hero_index: usize,
    pub hero_drag_accum: f32,
    pub last_auto_fetch_len: usize,
    pub because_watching_seed_title: String,
    pub because_watching_seed_key: String,
    pub because_watching_genre: Option<MediaGenre>,
    pub because_watching_set: SimilarGenreSet,
    pub because_watching_bucket: BecauseWatchingBucket,
    pub because_watching_loading: bool,
}

impl Default for DiscoverState {
    fn default() -> Self {
        Self {
            selected_tab: DiscoverCategoryTab::All,
            selected_category: MediaCategory::All,
            selected_genre: MediaGenre::All,
            items: Vec::new(),
            page: 1,
            is_loading: false,
            error_message: None,
            hero_index: 0,
            hero_drag_accum: 0.0,
            last_auto_fetch_len: usize::MAX,
            because_watching_seed_title: String::new(),
            because_watching_seed_key: String::new(),
            because_watching_genre: None,
            because_watching_set: SimilarGenreSet::default(),
            because_watching_bucket: BecauseWatchingBucket::All,
            because_watching_loading: false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum DiscoverAction {
    SwitchFilter(MediaCategory, MediaGenre),
    Retry,
    LoadNextPage,
    OpenTrendingList,
    OpenGenreDiscover(MediaGenre),
    OpenDetails(MediaItem),
    OpenStatusSheet(MediaItem),
    QuickAddWatchLater(MediaItem),
    IncrementEpisode(LibraryEntry),
}

pub fn render_discover_view(
    ui: &mut egui::Ui,
    state: &mut DiscoverState,
    continue_watching: &[LibraryEntry],
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<DiscoverAction> {
    let mut action: Option<DiscoverAction> = None;

    // 1. Row 1: Primary Category Tabs (~29dp compact capsule pills)
    egui::ScrollArea::horizontal()
        .id_salt("discover_category_pills")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                for tab in DiscoverCategoryTab::ALL {
                    let active = state.selected_tab == tab;
                    if paint_category_pill(ui, tab.label(), active).clicked() && !active {
                        state.selected_tab = tab;
                        state.selected_category = tab.to_media_category();
                        state.hero_index = 0;
                        action = Some(DiscoverAction::SwitchFilter(
                            state.selected_category,
                            state.selected_genre,
                        ));
                    }
                }
            });
        });

    ui.add_space(5.0);

    // 2. Row 2: Secondary Genre Chips (~24dp sleek compact capsule chips, translucent active state)
    egui::ScrollArea::horizontal()
        .id_salt("discover_genre_chips")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for genre in MediaGenre::ALL {
                    let active = state.selected_genre == genre;
                    if paint_genre_chip(ui, genre.label(), active).clicked() && !active {
                        state.selected_genre = genre;
                        state.hero_index = 0;
                        action = Some(DiscoverAction::SwitchFilter(
                            state.selected_category,
                            genre,
                        ));
                    }
                }
            });
        });

    ui.add_space(9.0);

    // Filter out Completed items + optional UI-only Documentaries filter
    let visible_items: Vec<MediaItem> = state
        .items
        .iter()
        .filter(|item| !status_index.is_completed(item.tmdb_id, &item.media_type, &item.imdb_id))
        .filter(|item| {
            if state.selected_tab == DiscoverCategoryTab::Documentaries {
                item.genres
                    .iter()
                    .any(|g| g.to_lowercase().contains("documentary"))
                    || item.overview.to_lowercase().contains("documentary")
            } else {
                true
            }
        })
        .cloned()
        .collect();

    // Auto-fetch next page when visible items drop below 12
    if !state.is_loading
        && !state.items.is_empty()
        && visible_items.len() < 12
        && state.last_auto_fetch_len != visible_items.len()
        && action.is_none()
    {
        state.last_auto_fetch_len = visible_items.len();
        action = Some(DiscoverAction::LoadNextPage);
    }

    // 3. Featured Spotlight Hero Deck (top 5 non-completed trending items)
    let hero_items: Vec<&MediaItem> = visible_items.iter().take(5).collect();
    if !hero_items.is_empty() {
        if state.hero_index >= hero_items.len() {
            state.hero_index = 0;
        }
        let rank = state.hero_index + 1;
        let hero_item = hero_items[state.hero_index];
        if let Some(hero_act) = render_hero_spotlight(
            ui,
            hero_item,
            rank,
            hero_items.len(),
            state,
            status_index,
            image_cache,
            rt,
            client,
            tx,
        ) {
            action = Some(hero_act);
        }
        ui.add_space(12.0);
    }

    // 4. "Trending & Popular" Section Header + "See All ->" Link
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Trending & Popular")
                .color(theme::TEXT_PRIMARY)
                .strong()
                .size(16.0),
        );
        if state.is_loading {
            ui.add_space(4.0);
            ui.spinner();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if paint_see_all_link(ui).clicked() {
                action = Some(DiscoverAction::OpenTrendingList);
            }
        });
    });
    ui.add_space(6.0);

    if let Some(err) = &state.error_message
        && !visible_items.is_empty()
        && !state.is_loading
    {
        egui::Frame::NONE
            .fill(Color32::from_rgb(56, 20, 24))
            .stroke(Stroke::new(1.0, theme::TEXT_DANGER))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("Refresh failed: {err}"))
                            .color(theme::TEXT_DANGER)
                            .size(11.5),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let retry_chip = egui::Button::new(
                            egui::RichText::new("Retry")
                                .color(theme::PRIMARY_TEXT)
                                .strong()
                                .size(11.5),
                        )
                        .fill(theme::PRIMARY)
                        .corner_radius(CornerRadius::same(255))
                        .min_size(Vec2::new(60.0, 28.0));
                        if ui.add(retry_chip).clicked() {
                            action = Some(DiscoverAction::Retry);
                        }
                    });
                });
            });
        ui.add_space(8.0);
    }

    if visible_items.is_empty() && state.is_loading {
        ui.vertical_centered(|ui| {
            ui.add_space(28.0);
            ui.spinner();
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("Loading titles from keyless metadata sources...")
                    .color(theme::TEXT_MUTED)
                    .size(12.5),
            );
        });
    } else if visible_items.is_empty() {
        let is_error = state.error_message.is_some();
        egui::Frame::NONE
            .fill(theme::BG_CARD)
            .stroke(Stroke::new(
                1.0,
                if is_error {
                    theme::TEXT_DANGER
                } else {
                    theme::BORDER_SUBTLE
                },
            ))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    let heading = if is_error {
                        "Unable to load Discover titles"
                    } else {
                        "No titles matched this filter"
                    };
                    ui.label(
                        egui::RichText::new(heading)
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(15.0),
                    );
                    ui.add_space(6.0);
                    if let Some(err) = &state.error_message {
                        ui.label(
                            egui::RichText::new(err)
                                .color(theme::TEXT_DANGER)
                                .size(12.5),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new("Try another filter or tap Retry.")
                                .color(theme::TEXT_MUTED)
                                .size(12.5),
                        );
                    }
                    ui.add_space(10.0);
                    let retry_btn = egui::Button::new(
                        egui::RichText::new("Retry")
                            .color(theme::PRIMARY_TEXT)
                            .strong()
                            .size(13.5),
                    )
                    .fill(theme::PRIMARY)
                    .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                    .corner_radius(CornerRadius::same(255))
                    .min_size(Vec2::new(136.0, 38.0));
                    if ui.add(retry_btn).clicked() {
                        action = Some(DiscoverAction::Retry);
                    }
                });
            });
    } else {
        // Horizontal scrolling shelf: ~3 full cards + ~25% peek of the 4th card in portrait
        let avail_w = ui.available_width();
        let gap = 10.0;
        let card_w = ((avail_w - 3.0 * gap) / 3.25).clamp(96.0, 140.0);

        egui::ScrollArea::horizontal()
            .id_salt("trending_popular_shelf")
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for item in visible_items.iter().take(20) {
                        if let Some(clicked_item) = poster_card::render_shelf_poster_card(
                            ui,
                            item,
                            card_w,
                            image_cache,
                            rt,
                            client,
                            tx,
                        ) {
                            action = Some(DiscoverAction::OpenDetails(clicked_item));
                        }
                    }
                });
            });
    }

    // 5. Continue Watching Shelf (neatly below Trending & Popular when scrolling down)
    if !continue_watching.is_empty() {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Continue Watching")
                    .color(theme::TEXT_PRIMARY)
                    .strong()
                    .size(15.5),
            );
            ui.label(
                egui::RichText::new(format!("({})", continue_watching.len()))
                    .color(theme::PRIMARY)
                    .strong()
                    .size(13.0),
            );
        });
        ui.add_space(6.0);

        egui::ScrollArea::horizontal()
            .id_salt("continue_watching_shelf")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for entry in continue_watching {
                        if let Some(cw_act) = render_continue_watching_card(
                            ui,
                            entry,
                            image_cache,
                            rt,
                            client,
                            tx,
                        ) {
                            action = Some(cw_act);
                        }
                    }
                });
            });
    }

    // 6. "Because You're Watching {Title} ({Genre})" Curated Genre Shelf
    if let Some(bw_genre) = state.because_watching_genre {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let heading = format!(
                "Because You're Watching {} ({})",
                state.because_watching_seed_title,
                bw_genre.label()
            );
            let title_max_w = (ui.available_width() - 80.0).max(140.0);
            ui.allocate_ui(Vec2::new(title_max_w, 24.0), |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(heading)
                                .color(theme::TEXT_PRIMARY)
                                .strong()
                                .size(15.5),
                        )
                        .truncate(),
                    );
                    if state.because_watching_loading {
                        ui.spinner();
                    }
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if paint_see_all_link(ui).clicked() {
                    action = Some(DiscoverAction::OpenGenreDiscover(bw_genre));
                }
            });
        });

        ui.add_space(4.0);

        // Compact filter chips: All, Movies, Web Series, Anime
        egui::ScrollArea::horizontal()
            .id_salt("because_watching_filter_chips")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for bucket in BecauseWatchingBucket::ALL {
                        let active = state.because_watching_bucket == bucket;
                        if paint_genre_chip(ui, bucket.label(), active).clicked() {
                            state.because_watching_bucket = bucket;
                        }
                    }
                });
            });

        ui.add_space(6.0);

        let bucket_items: &[MediaItem] = match state.because_watching_bucket {
            BecauseWatchingBucket::All => &state.because_watching_set.all,
            BecauseWatchingBucket::Movies => &state.because_watching_set.movies,
            BecauseWatchingBucket::WebSeries => &state.because_watching_set.web_series,
            BecauseWatchingBucket::Anime => &state.because_watching_set.anime,
        };
        let filtered_bucket: Vec<&MediaItem> = bucket_items
            .iter()
            .filter(|i| !status_index.is_completed(i.tmdb_id, &i.media_type, &i.imdb_id))
            .collect();

        if filtered_bucket.is_empty() && state.because_watching_loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new(format!("Finding {} titles...", bw_genre.label()))
                        .color(theme::TEXT_MUTED)
                        .size(12.0),
                );
            });
        } else if filtered_bucket.is_empty() {
            ui.label(
                egui::RichText::new(format!(
                    "No {} recommendations found in {} right now.",
                    state.because_watching_bucket.label(),
                    bw_genre.label()
                ))
                .color(theme::TEXT_MUTED)
                .size(12.0),
            );
        } else {
            let avail_w = ui.available_width();
            let gap = 10.0;
            let card_w = ((avail_w - 3.0 * gap) / 3.25).clamp(96.0, 140.0);

            egui::ScrollArea::horizontal()
                .id_salt("because_watching_shelf")
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for item in filtered_bucket {
                            if let Some(clicked_item) = poster_card::render_shelf_poster_card(
                                ui,
                                item,
                                card_w,
                                image_cache,
                                rt,
                                client,
                                tx,
                            ) {
                                action = Some(DiscoverAction::OpenDetails(clicked_item));
                            }
                        }
                    });
                });
        }
    }

    ui.add_space(8.0);
    action
}

fn paint_category_pill(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let fg = if active {
        theme::PRIMARY_TEXT
    } else {
        theme::TEXT_NAV_INACTIVE
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let width = (galley.size().x + 24.0).max(46.0);
    let height = 29.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());

    let painter = ui.painter();
    let rounding = CornerRadius::same(255);
    if active {
        // Subtle soft gold outer rim glow
        painter.rect_stroke(
            rect.expand(1.5),
            rounding,
            Stroke::new(2.0, Color32::from_rgba_premultiplied(36, 28, 12, 42)),
            egui::StrokeKind::Outside,
        );
        painter.rect_filled(rect, rounding, theme::PRIMARY);
        painter.rect_stroke(
            rect,
            rounding,
            Stroke::new(1.0, theme::PRIMARY_HOVER),
            egui::StrokeKind::Inside,
        );
    } else {
        let bg = if resp.hovered() {
            theme::BG_CARD_HOVER
        } else {
            theme::BG_CARD
        };
        painter.rect_filled(rect, rounding, bg);
        painter.rect_stroke(
            rect,
            rounding,
            Stroke::new(1.0, theme::BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );
    }

    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, fg);
    resp
}

fn paint_genre_chip(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let font = egui::FontId::proportional(11.0);
    let fg = if active {
        theme::PRIMARY
    } else {
        theme::TEXT_MUTED
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let width = (galley.size().x + 20.0).max(42.0);
    let height = 24.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());

    let painter = ui.painter();
    let rounding = CornerRadius::same(255);
    if active {
        painter.rect_filled(rect, rounding, theme::GOLD_GLOW_SOFT);
        painter.rect_stroke(
            rect,
            rounding,
            Stroke::new(1.0, theme::PRIMARY),
            egui::StrokeKind::Inside,
        );
    } else {
        let bg = if resp.hovered() {
            theme::BG_CARD
        } else {
            theme::BG_CHIP_INACTIVE
        };
        painter.rect_filled(rect, rounding, bg);
        painter.rect_stroke(
            rect,
            rounding,
            Stroke::new(1.0, theme::BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );
    }

    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(text_pos, galley, fg);
    resp
}

fn paint_see_all_link(ui: &mut egui::Ui) -> egui::Response {
    let font = egui::FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap("See All".to_string(), font, theme::PRIMARY);
    let arrow_w = 14.0;
    let gap = 4.0;
    let w = galley.size().x + gap + arrow_w + 8.0;
    let h = 28.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

    let color = if resp.hovered() {
        theme::PRIMARY_HOVER
    } else {
        theme::PRIMARY
    };
    let text_pos = Pos2::new(rect.min.x + 4.0, rect.center().y - galley.size().y * 0.5);
    let arrow_x = text_pos.x + galley.size().x + gap;
    ui.painter().galley(text_pos, galley, color);
    let arrow_rect = Rect::from_center_size(
        Pos2::new(arrow_x + arrow_w * 0.5, rect.center().y + 0.5),
        Vec2::splat(13.0),
    );
    theme::paint_right_arrow_icon(ui.painter(), arrow_rect, color);
    resp
}

fn render_hero_spotlight(
    ui: &mut egui::Ui,
    item: &MediaItem,
    rank: usize,
    total_heroes: usize,
    state: &mut DiscoverState,
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<DiscoverAction> {
    let mut action = None;
    let avail_w = ui.available_width();
    let hero_h = if avail_w < 600.0 {
        (avail_w * 0.68).clamp(248.0, 282.0)
    } else {
        310.0
    };

    let (hero_rect, hero_resp) =
        ui.allocate_exact_size(Vec2::new(avail_w, hero_h), Sense::click_and_drag());

    // Pointer swipe navigation
    if hero_resp.dragged() {
        state.hero_drag_accum += hero_resp.drag_delta().x;
    }
    if hero_resp.drag_stopped() {
        if state.hero_drag_accum <= -40.0 {
            state.hero_index = (state.hero_index + 1) % total_heroes;
        } else if state.hero_drag_accum >= 40.0 {
            state.hero_index = (state.hero_index + total_heroes - 1) % total_heroes;
        }
        state.hero_drag_accum = 0.0;
    }

    let rounding = CornerRadius::same(14);
    theme::paint_placeholder_gradient(ui.painter(), hero_rect, rounding);

    let bg_url = if !item.backdrop_path.is_empty() {
        &item.backdrop_path
    } else {
        &item.poster_path
    };
    if let Some((tex_id, tex_size)) =
        image_cache.get_or_request_sized(bg_url, rt, client, tx, ui.ctx())
    {
        theme::paint_rounded_image_aspect_fill(ui, hero_rect, rounding, tex_id, tex_size);
    }

    // Smooth multi-stop gradient scrim + subtle #232631 border
    paint_hero_scrim(ui.painter(), hero_rect);
    ui.painter().rect_stroke(
        hero_rect,
        rounding,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    // Overlay content anchored inside lower hero area (with room at very bottom for indicator dots)
    let dots_band_h = if total_heroes > 1 { 18.0 } else { 8.0 };
    let content_rect = Rect::from_min_max(
        hero_rect.min + Vec2::new(14.0, 12.0),
        Pos2::new(hero_rect.max.x - 14.0, hero_rect.max.y - dots_band_h),
    );
    let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));

    child_ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;

        // Dual CTAs side-by-side (~33dp height, capsule corners)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if paint_view_details_pill(ui).clicked() {
                action = Some(DiscoverAction::OpenDetails(item.clone()));
            }
            let current = status_index.status_for(item.tmdb_id, &item.media_type, &item.imdb_id);
            let add_label = match current {
                Some(st) => st.as_str().to_string(),
                None => "+ Add to Library".to_string(),
            };
            if paint_hero_add_pill(ui, &add_label, current.is_some()).clicked() {
                if current.is_some() {
                    action = Some(DiscoverAction::OpenStatusSheet(item.clone()));
                } else {
                    action = Some(DiscoverAction::QuickAddWatchLater(item.clone()));
                }
            }
        });

        ui.add_space(2.0);

        // Synopsis: strictly 2 lines max with clean word wrapping and ellipsis
        let overview = if item.overview.is_empty() {
            "Tap View Details to load synopsis, cast, trailer, and streaming links."
        } else {
            &item.overview
        };
        let mut job = egui::text::LayoutJob::simple(
            overview.to_string(),
            egui::FontId::proportional(11.5),
            theme::TEXT_HERO_EYEBROW,
            content_rect.width(),
        );
        job.wrap = egui::text::TextWrapping {
            max_rows: 2,
            break_anywhere: false,
            overflow_character: Some('.'),
            ..Default::default()
        };
        ui.add(egui::Label::new(job).selectable(false));

        // Title: bold #F8FAFC (~21sp), 1 line truncated cleanly
        ui.add(
            egui::Label::new(
                egui::RichText::new(&item.title)
                    .color(theme::TEXT_PRIMARY)
                    .strong()
                    .size(21.0),
            )
            .truncate()
            .selectable(false),
        );

        // Eyebrow line: "#{rank} TRENDING • {CAT} • {year} • " + gold vector star + "{rating:.1} IMDb"
        let cat = item.category();
        let rating = item.display_rating();
        let year = if item.release_year.is_empty() {
            "-".to_string()
        } else {
            item.release_year.clone()
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.label(
                egui::RichText::new(format!("#{rank} TRENDING"))
                    .color(theme::TEXT_HERO_EYEBROW)
                    .strong()
                    .size(10.0),
            );
            theme::paint_dot_separator(ui, theme::TEXT_HERO_EYEBROW);
            ui.label(
                egui::RichText::new(cat.badge_label().to_uppercase())
                    .color(theme::TEXT_HERO_EYEBROW)
                    .strong()
                    .size(10.0),
            );
            theme::paint_dot_separator(ui, theme::TEXT_HERO_EYEBROW);
            ui.label(
                egui::RichText::new(&year)
                    .color(theme::TEXT_HERO_EYEBROW)
                    .strong()
                    .size(10.0),
            );
            if rating > 0.0 {
                theme::paint_dot_separator(ui, theme::TEXT_HERO_EYEBROW);
                let (star_rect, _) = ui.allocate_exact_size(Vec2::splat(10.5), Sense::hover());
                theme::paint_star_icon(ui.painter(), star_rect, theme::GOLD_RATING);
                ui.label(
                    egui::RichText::new(format!("{rating:.1} IMDb"))
                        .color(theme::GOLD_RATING)
                        .strong()
                        .size(10.0),
                );
            }
        });
    });

    // Centered carousel indicator dots near the very bottom inside the hero card
    if total_heroes > 1 {
        let dot_gap = 5.0;
        let active_w = 14.0;
        let inactive_w = 4.0;
        let dot_h = 4.0;
        let total_w = active_w
            + (total_heroes.saturating_sub(1) as f32) * inactive_w
            + (total_heroes.saturating_sub(1) as f32) * dot_gap;
        let mut x = hero_rect.center().x - total_w * 0.5;
        let y = hero_rect.max.y - 10.0;
        for i in 0..total_heroes {
            let active = i == state.hero_index;
            let w = if active { active_w } else { inactive_w };
            let dot_rect = Rect::from_min_size(Pos2::new(x, y - dot_h * 0.5), Vec2::new(w, dot_h));
            let hit_rect = dot_rect.expand2(Vec2::new(4.0, 8.0));
            let dot_resp = ui.interact(
                hit_rect,
                ui.scope_id().with(("hero_dot", i)),
                Sense::click(),
            );
            let color = if active {
                theme::PRIMARY
            } else {
                Color32::from_rgb(107, 114, 128)
            };
            ui.painter()
                .rect_filled(dot_rect, CornerRadius::same(255), color);
            if dot_resp.clicked() {
                state.hero_index = i;
                action = None;
            }
            x += w + dot_gap;
        }
    }

    if hero_resp.clicked() && action.is_none() {
        action = Some(DiscoverAction::OpenDetails(item.clone()));
    }

    action
}

fn paint_view_details_pill(ui: &mut egui::Ui) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap("View Details".to_string(), font, theme::PRIMARY_TEXT);
    let icon_w = 10.0;
    let gap = 6.0;
    let width = galley.size().x + icon_w + gap + 26.0;
    let height = 33.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());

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

fn paint_hero_add_pill(ui: &mut egui::Ui, label: &str, has_status: bool) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, theme::TEXT_PRIMARY);
    let icon_extra = if has_status { 16.0 } else { 0.0 };
    let width = galley.size().x + icon_extra + 26.0;
    let height = 33.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());

    let bg = if resp.hovered() {
        Color32::from_rgba_unmultiplied(28, 33, 46, 215)
    } else {
        Color32::from_rgba_unmultiplied(15, 18, 25, 190)
    };
    let rounding = CornerRadius::same(255);
    ui.painter().rect_filled(rect, rounding, bg);
    ui.painter().rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0, theme::GOLD_BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    if has_status {
        let start_x = rect.center().x - (14.0 + galley.size().x) * 0.5;
        let chk_rect = Rect::from_center_size(
            Pos2::new(start_x + 5.0, rect.center().y),
            Vec2::splat(10.0),
        );
        theme::paint_check_icon(ui.painter(), chk_rect, theme::PRIMARY);
        ui.painter().galley(
            Pos2::new(start_x + 14.0, rect.center().y - galley.size().y * 0.5),
            galley,
            theme::TEXT_PRIMARY,
        );
    } else {
        ui.painter().galley(
            Pos2::new(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            theme::TEXT_PRIMARY,
        );
    }
    resp
}

fn paint_hero_scrim(painter: &egui::Painter, rect: Rect) {
    // Smooth multi-stop vertical scrim: transparent upper 25% -> 80% dark at ~52% -> 97% solid #0D1017 lower 40%
    let mut v_mesh = epaint::Mesh::default();
    let y0 = rect.min.y;
    let y1 = rect.min.y + rect.height() * 0.25;
    let y2 = rect.min.y + rect.height() * 0.52;
    let y3 = rect.min.y + rect.height() * 0.66;
    let y4 = rect.max.y;

    let c0 = Color32::from_rgba_unmultiplied(13, 16, 23, 0);
    let c1 = Color32::from_rgba_unmultiplied(13, 16, 23, 22);
    let c2 = Color32::from_rgba_unmultiplied(13, 16, 23, 200);
    let c3 = Color32::from_rgba_unmultiplied(13, 16, 23, 245);
    let c4 = Color32::from_rgba_unmultiplied(13, 16, 23, 252);

    let rows = [(y0, c0), (y1, c1), (y2, c2), (y3, c3), (y4, c4)];
    for (y, c) in rows {
        v_mesh.colored_vertex(Pos2::new(rect.min.x, y), c);
        v_mesh.colored_vertex(Pos2::new(rect.max.x, y), c);
    }
    for i in 0..4u32 {
        let base = i * 2;
        v_mesh.add_triangle(base, base + 1, base + 2);
        v_mesh.add_triangle(base + 1, base + 3, base + 2);
    }
    painter.add(egui::Shape::mesh(v_mesh));

    // Subtle left gradient for crisp left-aligned text
    let mut h_mesh = epaint::Mesh::default();
    let left_c = Color32::from_rgba_unmultiplied(13, 16, 23, 160);
    let right_c = Color32::from_rgba_unmultiplied(13, 16, 23, 0);
    let x_mid = rect.min.x + rect.width() * 0.55;
    h_mesh.colored_vertex(Pos2::new(rect.min.x, rect.min.y), left_c);
    h_mesh.colored_vertex(Pos2::new(x_mid, rect.min.y), right_c);
    h_mesh.colored_vertex(Pos2::new(rect.min.x, rect.max.y), left_c);
    h_mesh.colored_vertex(Pos2::new(x_mid, rect.max.y), right_c);
    h_mesh.add_triangle(0, 1, 2);
    h_mesh.add_triangle(1, 3, 2);
    painter.add(egui::Shape::mesh(h_mesh));
}

fn render_continue_watching_card(
    ui: &mut egui::Ui,
    entry: &LibraryEntry,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<DiscoverAction> {
    let mut action = None;
    let card_w = 276.0;
    let card_min_h = 84.0;

    let frame = egui::Frame::NONE
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(10));

    frame.show(ui, |ui| {
        ui.set_min_size(Vec2::new(card_w, card_min_h));
        ui.set_max_width(card_w);

        ui.horizontal(|ui| {
            let (thumb_rect, thumb_resp) =
                ui.allocate_exact_size(Vec2::new(50.0, 72.0), Sense::click());
            let painter = ui.painter_at(thumb_rect);
            theme::paint_placeholder_gradient(&painter, thumb_rect, CornerRadius::same(8));
            if let Some((tex_id, tex_size)) =
                image_cache.get_or_request_sized(&entry.poster_path, rt, client, tx, ui.ctx())
            {
                theme::paint_rounded_image_aspect_fill(
                    ui,
                    thumb_rect,
                    CornerRadius::same(8),
                    tex_id,
                    tex_size,
                );
            }
            if thumb_resp.clicked() {
                action = Some(DiscoverAction::OpenDetails(entry.to_media_item()));
            }

            ui.vertical(|ui| {
                ui.set_width(148.0);
                let title_resp = ui.add(
                    egui::Label::new(
                        egui::RichText::new(&entry.title)
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(13.0),
                    )
                    .truncate()
                    .sense(Sense::click()),
                );
                if title_resp.clicked() {
                    action = Some(DiscoverAction::OpenDetails(entry.to_media_item()));
                }

                let ep_label = if entry.is_episodic() {
                    format!("S{} - Ep {}", entry.current_season, entry.current_episode)
                } else {
                    "Movie - Watching".to_string()
                };
                ui.label(
                    egui::RichText::new(ep_label)
                        .color(theme::TEXT_MUTED)
                        .size(11.5),
                );

                if entry.paused_at_seconds > 0 {
                    let paused_txt = format!(
                        "Paused {}",
                        format_duration_seconds(entry.paused_at_seconds)
                    );
                    theme::draw_badge(
                        ui,
                        &paused_txt,
                        theme::PAUSED_BG,
                        theme::PAUSED_BLUE,
                        theme::PAUSED_BLUE,
                        10.0,
                    );
                }

                ui.add_space(4.0);
                let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(142.0, 4.5), Sense::hover());
                let p = ui.painter();
                p.rect_filled(bar_rect, CornerRadius::same(255), theme::BORDER_CARD);
                let fill_w = (bar_rect.width() * entry.progress_fraction()).max(6.0);
                let fill_rect =
                    Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, bar_rect.height()));
                p.rect_filled(fill_rect, CornerRadius::same(255), theme::INDIGO_PROGRESS);
            });

            let btn_label = if entry.is_episodic() { "+1 Ep" } else { "Done" };
            let ep_btn = egui::Button::new(
                egui::RichText::new(btn_label)
                    .color(theme::PRIMARY_TEXT)
                    .strong()
                    .size(11.0),
            )
            .fill(theme::PRIMARY)
            .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
            .corner_radius(CornerRadius::same(255))
            .min_size(Vec2::new(42.0, 42.0));

            if ui.add(ep_btn).clicked() {
                action = Some(DiscoverAction::IncrementEpisode(entry.clone()));
            }
        });
    });

    action
}
