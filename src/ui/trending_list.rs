use egui::{Color32, CornerRadius, Rect, Sense, Stroke, Vec2};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{AppEvent, MediaCategory, MediaGenre, MediaItem};
use crate::ui::discover::DiscoverState;
use crate::ui::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrendingSort {
    #[default]
    RatingDesc,
    PopularityDesc,
    YearDesc,
    TitleAz,
}

impl TrendingSort {
    pub const ALL: [TrendingSort; 4] = [
        TrendingSort::RatingDesc,
        TrendingSort::PopularityDesc,
        TrendingSort::YearDesc,
        TrendingSort::TitleAz,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TrendingSort::RatingDesc => "Sort: Rating (High)",
            TrendingSort::PopularityDesc => "Sort: Popularity",
            TrendingSort::YearDesc => "Sort: Year (New)",
            TrendingSort::TitleAz => "Sort: Title (A-Z)",
        }
    }

    pub fn next(self) -> Self {
        match self {
            TrendingSort::RatingDesc => TrendingSort::PopularityDesc,
            TrendingSort::PopularityDesc => TrendingSort::YearDesc,
            TrendingSort::YearDesc => TrendingSort::TitleAz,
            TrendingSort::TitleAz => TrendingSort::RatingDesc,
        }
    }
}

pub struct TrendingListState {
    pub sort: TrendingSort,
    pub sort_menu_open: bool,
    pub search_open: bool,
    pub search_filter: String,
}

impl Default for TrendingListState {
    fn default() -> Self {
        Self {
            sort: TrendingSort::RatingDesc,
            sort_menu_open: false,
            search_open: false,
            search_filter: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum TrendingListAction {
    Back,
    SwitchCategory(MediaCategory, MediaGenre),
    Retry,
    LoadNextPage,
    OpenDetails(MediaItem, Option<(Rect, f32)>),
    OpenStatusSheet(MediaItem),
    QuickAddWatchLater(MediaItem),
}

/// Render Screen 2: Categorized "Trending & Popular" vertical list view.
pub fn render_trending_list_view(
    ui: &mut egui::Ui,
    discover: &mut DiscoverState,
    list_state: &mut TrendingListState,
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<TrendingListAction> {
    let mut action: Option<TrendingListAction> = None;

    // 1. Header Bar: Left back arrow, centered bold "Trending & Popular", right search & filter icons
    let header_h = 46.0;
    let avail_w = ui.available_width();
    let (header_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, header_h), Sense::hover());

    // Back button (44x44dp)
    let back_rect = egui::Rect::from_min_size(header_rect.min, Vec2::new(44.0, 44.0));
    let back_resp = ui.interact(back_rect, ui.scope_id().with("trending_back"), Sense::click());
    let back_bg = if back_resp.hovered() {
        theme::BG_CARD_HOVER
    } else {
        theme::BG_CARD
    };
    ui.painter().rect_filled(back_rect, CornerRadius::same(255), back_bg);
    ui.painter().rect_stroke(
        back_rect,
        CornerRadius::same(255),
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );
    theme::paint_back_arrow_icon(
        ui.painter(),
        back_rect.shrink(12.0),
        theme::TEXT_PRIMARY,
    );
    if back_resp.clicked() {
        action = Some(TrendingListAction::Back);
    }

    // Centered bold title
    ui.painter().text(
        header_rect.center(),
        egui::Align2::CENTER_CENTER,
        "Trending & Popular",
        egui::FontId::proportional(18.0),
        theme::TEXT_PRIMARY,
    );

    // Right icons: filter/sort (far right) + search (left of filter)
    let filter_rect = egui::Rect::from_min_size(
        egui::Pos2::new(header_rect.max.x - 44.0, header_rect.min.y),
        Vec2::new(44.0, 44.0),
    );
    let filter_resp = ui.interact(filter_rect, ui.scope_id().with("trending_filter_icon"), Sense::click());
    ui.painter().rect_filled(
        filter_rect,
        CornerRadius::same(255),
        if list_state.sort_menu_open {
            theme::PRIMARY
        } else {
            theme::BG_CARD
        },
    );
    ui.painter().rect_stroke(
        filter_rect,
        CornerRadius::same(255),
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );
    theme::paint_filter_sliders_icon(
        ui.painter(),
        filter_rect.shrink(12.0),
        if list_state.sort_menu_open {
            theme::PRIMARY_TEXT
        } else {
            theme::TEXT_PRIMARY
        },
    );
    if filter_resp.clicked() {
        list_state.sort_menu_open = !list_state.sort_menu_open;
    }

    let search_rect = egui::Rect::from_min_size(
        egui::Pos2::new(filter_rect.min.x - 50.0, header_rect.min.y),
        Vec2::new(44.0, 44.0),
    );
    let search_resp = ui.interact(search_rect, ui.scope_id().with("trending_search_icon"), Sense::click());
    ui.painter().rect_filled(
        search_rect,
        CornerRadius::same(255),
        if list_state.search_open {
            theme::PRIMARY
        } else {
            theme::BG_CARD
        },
    );
    ui.painter().rect_stroke(
        search_rect,
        CornerRadius::same(255),
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );
    theme::paint_search_icon(
        ui.painter(),
        search_rect.shrink(12.0),
        if list_state.search_open {
            theme::PRIMARY_TEXT
        } else {
            theme::TEXT_PRIMARY
        },
    );
    if search_resp.clicked() {
        list_state.search_open = !list_state.search_open;
        if !list_state.search_open {
            list_state.search_filter.clear();
        }
    }

    ui.add_space(10.0);

    // Optional inline quick search bar when search icon toggled
    if list_state.search_open {
        egui::Frame::NONE
            .fill(theme::BG_INPUT)
            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (icon_r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    theme::paint_search_icon(ui.painter(), icon_r, theme::TEXT_MUTED);
                    ui.add(
                        egui::TextEdit::singleline(&mut list_state.search_filter)
                            .hint_text("Filter trending titles...")
                            .frame(egui::Frame::NONE)
                            .desired_width((ui.available_width() - 44.0).max(100.0)),
                    );
                });
            });
        ui.add_space(8.0);
    }

    // 2. Filter Tabs + Right-aligned Sort Pill
    ui.horizontal(|ui| {
        let sort_w = 132.0;
        let pills_w = (ui.available_width() - sort_w - 8.0).max(140.0);

        ui.allocate_ui(Vec2::new(pills_w, 46.0), |ui| {
            egui::ScrollArea::horizontal()
                .id_salt("trending_list_category_pills")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for cat in MediaCategory::ALL {
                            let active = discover.selected_category == cat;
                            let (bg, border, fg) = if active {
                                (theme::PRIMARY, theme::PRIMARY_HOVER, theme::PRIMARY_TEXT)
                            } else {
                                (theme::BG_CARD, theme::BORDER_SUBTLE, theme::TEXT_MUTED)
                            };
                            let pill = egui::Button::new(
                                egui::RichText::new(cat.label())
                                    .color(fg)
                                    .strong()
                                    .size(13.0),
                            )
                            .fill(bg)
                            .stroke(Stroke::new(1.0, border))
                            .corner_radius(CornerRadius::same(255))
                            .min_size(Vec2::new(56.0, 44.0));
                            if ui.add(pill).clicked() && !active {
                                discover.selected_category = cat;
                                action = Some(TrendingListAction::SwitchCategory(
                                    cat,
                                    discover.selected_genre,
                                ));
                            }
                        }
                    });
                });
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let sort_btn = egui::Button::new(
                egui::RichText::new(list_state.sort.label())
                    .color(theme::TEXT_PRIMARY)
                    .strong()
                    .size(11.5),
            )
            .fill(theme::BG_CARD)
            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(255))
            .min_size(Vec2::new(124.0, 32.0));
            if ui.add(sort_btn).clicked() {
                list_state.sort = list_state.sort.next();
            }
        });
    });

    if list_state.sort_menu_open {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for opt in TrendingSort::ALL {
                let active = list_state.sort == opt;
                let btn = egui::Button::new(
                    egui::RichText::new(opt.label())
                        .color(if active {
                            theme::PRIMARY_TEXT
                        } else {
                            theme::TEXT_MUTED
                        })
                        .strong()
                        .size(12.0),
                )
                .fill(if active { theme::PRIMARY } else { theme::BG_CARD })
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(255))
                .min_size(Vec2::new(92.0, 40.0));
                if ui.add(btn).clicked() {
                    list_state.sort = opt;
                    list_state.sort_menu_open = false;
                }
            }
        });
    }

    ui.add_space(10.0);

    // Filter & sort items
    let q_lower = list_state.search_filter.trim().to_lowercase();
    let mut visible: Vec<MediaItem> = discover
        .items
        .iter()
        .filter(|item| !status_index.is_completed(item.tmdb_id, &item.media_type, &item.imdb_id))
        .filter(|item| {
            !discover.exclude_anime_in_discover
                || (!item.is_anime && item.category() != MediaCategory::Anime)
        })
        .filter(|item| {
            if q_lower.is_empty() {
                true
            } else {
                item.title.to_lowercase().contains(&q_lower)
                    || item.genres.iter().any(|g| g.to_lowercase().contains(&q_lower))
            }
        })
        .cloned()
        .collect();

    match list_state.sort {
        TrendingSort::RatingDesc => {
            visible.sort_by(|a, b| {
                b.display_rating()
                    .partial_cmp(&a.display_rating())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        TrendingSort::PopularityDesc => {
            visible.sort_by(|a, b| {
                b.popularity
                    .partial_cmp(&a.popularity)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        TrendingSort::YearDesc => {
            visible.sort_by(|a, b| b.release_year.cmp(&a.release_year));
        }
        TrendingSort::TitleAz => {
            visible.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
        }
    }

    // 3. Vertical List Cards
    if visible.is_empty() && discover.is_loading {
        ui.vertical_centered(|ui| {
            ui.add_space(32.0);
            ui.spinner();
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("Loading trending titles...")
                    .color(theme::TEXT_MUTED),
            );
        });
    } else if visible.is_empty() {
        egui::Frame::NONE
            .fill(theme::BG_CARD)
            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(
                            discover
                                .error_message
                                .as_deref()
                                .unwrap_or("No titles found for this filter"),
                        )
                        .color(if discover.error_message.is_some() {
                            theme::TEXT_DANGER
                        } else {
                            theme::TEXT_PRIMARY
                        })
                        .strong()
                        .size(15.0),
                    );
                    ui.add_space(10.0);
                    if theme::gold_button(ui, "Retry").clicked() {
                        action = Some(TrendingListAction::Retry);
                    }
                });
            });
    } else {
        for item in &visible {
            if let Some(card_act) = render_trending_list_card(
                ui,
                item,
                status_index,
                image_cache,
                rt,
                client,
                tx,
            ) {
                action = Some(card_act);
            }
            ui.add_space(10.0);
        }

        ui.vertical_centered(|ui| {
            ui.add_space(4.0);
            if discover.is_loading {
                ui.spinner();
            } else if theme::glass_button(ui, "Load More Titles").clicked() {
                action = Some(TrendingListAction::LoadNextPage);
            }
        });
    }

    action
}

fn render_trending_list_card(
    ui: &mut egui::Ui,
    item: &MediaItem,
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<TrendingListAction> {
    let mut action: Option<TrendingListAction> = None;
    let current = status_index.status_for(item.tmdb_id, &item.media_type, &item.imdb_id);

    egui::Frame::NONE
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                // Left: 2:3 Poster artwork (90x135)
                let poster_size = Vec2::new(90.0, 135.0);
                let (poster_rect, poster_resp) =
                    ui.allocate_exact_size(poster_size, Sense::click());
                let poster_round = CornerRadius::same(10);
                if let Some((tex_id, tex_size)) =
                    image_cache.get_or_request_sized(&item.poster_path, rt, client, tx, ui.ctx())
                {
                    theme::paint_rounded_image_aspect_fill(
                        ui,
                        poster_rect,
                        poster_round,
                        tex_id,
                        tex_size,
                    );
                } else {
                    let painter = ui.painter_at(poster_rect);
                    theme::paint_placeholder_gradient(&painter, poster_rect, poster_round);
                    let initials: String = item
                        .title
                        .split_whitespace()
                        .take(2)
                        .filter_map(|w| w.chars().next())
                        .collect();
                    painter.text(
                        poster_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        if initials.is_empty() { "CV" } else { &initials },
                        egui::FontId::proportional(20.0),
                        theme::TEXT_MUTED,
                    );
                }
                if poster_resp.clicked() {
                    action = Some(TrendingListAction::OpenDetails(
                        item.clone(),
                        Some((poster_rect, 10.0)),
                    ));
                }

                ui.add_space(6.0);

                // Right content block
                let content_w = (ui.available_width() - 4.0).max(140.0);
                ui.vertical(|ui| {
                    ui.set_width(content_w);

                    // Title (bold white)
                    let title_resp = ui.add(
                        egui::Label::new(
                            egui::RichText::new(&item.title)
                                .color(theme::TEXT_PRIMARY)
                                .strong()
                                .size(15.5),
                        )
                        .truncate()
                        .sense(Sense::click()),
                    );
                    if title_resp.clicked() {
                        action = Some(TrendingListAction::OpenDetails(
                            item.clone(),
                            Some((poster_rect, 10.0)),
                        ));
                    }

                    // Metadata line: e.g. "2024 • Sci-Fi, Adventure • 2h 46m"
                    let mut meta_parts = Vec::new();
                    if !item.release_year.is_empty() {
                        meta_parts.push(item.release_year.clone());
                    }
                    if !item.genres.is_empty() {
                        let genres_str: String = item
                            .genres
                            .iter()
                            .take(2)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        if !genres_str.is_empty() {
                            meta_parts.push(genres_str);
                        }
                    }
                    if item.runtime > 0 {
                        meta_parts.push(format_runtime_hm(item.runtime));
                    }
                    if !meta_parts.is_empty() {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(meta_parts.join(" | "))
                                    .color(theme::TEXT_MUTED)
                                    .size(12.0),
                            )
                            .truncate(),
                        );
                    }

                    ui.add_space(4.0);

                    // Category Tag (MOVIE / ANIME / WEB SERIES) + Rating Badge (star icon + "8.4 IMDb")
                    ui.horizontal_wrapped(|ui| {
                        let cat = item.category();
                        let (cat_bg, cat_fg) = theme::category_badge_colors(cat);
                        theme::draw_badge(
                            ui,
                            &cat.badge_label().to_uppercase(),
                            cat_bg,
                            cat_bg,
                            cat_fg,
                            10.0,
                        );
                        let rating = item.display_rating();
                        if rating > 0.0 {
                            egui::Frame::NONE
                                .fill(Color32::from_rgb(38, 29, 12))
                                .stroke(Stroke::new(1.0, theme::GOLD_BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(255))
                                .inner_margin(egui::Margin::symmetric(8, 3))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 3.0;
                                        let (sr, _) = ui.allocate_exact_size(
                                            Vec2::splat(10.0),
                                            Sense::hover(),
                                        );
                                        theme::paint_star_icon(
                                            ui.painter(),
                                            sr,
                                            theme::GOLD_RATING,
                                        );
                                        ui.label(
                                            egui::RichText::new(format!("{rating:.1} IMDb"))
                                                .color(theme::GOLD_RATING)
                                                .strong()
                                                .size(10.5),
                                        );
                                    });
                                });
                        }
                    });

                    ui.add_space(4.0);

                    // Synopsis (2-3 lines muted grey)
                    let synopsis = if item.overview.is_empty() {
                        "Tap to view full synopsis, cast, trailer, and streaming links."
                    } else {
                        &item.overview
                    };
                    ui.label(
                        egui::RichText::new(truncate_chars(synopsis, 130))
                            .color(theme::TEXT_MUTED)
                            .size(12.0),
                    );

                    ui.add_space(8.0);

                    // 44dp touch-friendly "+ Add to Library" pill button with gold border/accent
                    let (btn_label, btn_bg, btn_border, btn_fg) = if let Some(st) = current {
                        let (b, br, f) = theme::status_pill_colors(st);
                        (format!("Saved: {}", st.as_str()), b, br, f)
                    } else {
                        (
                            "+ Add to Library".to_string(),
                            theme::BG_INPUT,
                            theme::GOLD_BORDER_SUBTLE,
                            theme::PRIMARY,
                        )
                    };
                    let add_btn = egui::Button::new(
                        egui::RichText::new(btn_label)
                            .color(btn_fg)
                            .strong()
                            .size(13.0),
                    )
                    .fill(btn_bg)
                    .stroke(Stroke::new(1.0, btn_border))
                    .corner_radius(CornerRadius::same(255))
                    .min_size(Vec2::new(content_w.min(200.0), 44.0));
                    if ui.add(add_btn).clicked() {
                        if current.is_some() {
                            action = Some(TrendingListAction::OpenStatusSheet(item.clone()));
                        } else {
                            action = Some(TrendingListAction::QuickAddWatchLater(item.clone()));
                        }
                    }
                });
            });
        });

    action
}

fn format_runtime_hm(mins: i64) -> String {
    if mins <= 0 {
        return String::new();
    }
    let hours = mins / 60;
    let rem = mins % 60;
    if hours > 0 && rem > 0 {
        format!("{hours}h {rem}m")
    } else if hours > 0 {
        format!("{hours}h")
    } else {
        format!("{rem}m")
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut iter = s.chars();
    let collected: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        format!("{}...", collected.trim_end())
    } else {
        collected
    }
}
