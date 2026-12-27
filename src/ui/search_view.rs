use std::time::Instant;

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::media_service;
use crate::models::{AppEvent, MediaCategory, MediaItem};
use crate::ui::poster_card;
use crate::ui::theme;

pub const RECENT_SEARCHES_CACHE_KEY: &str = "__recent_searches__";
pub const MAX_RECENT_SEARCHES: usize = 8;

/// Record a query in `recent_searches` with case-insensitive deduplication,
/// newest first, capped at `MAX_RECENT_SEARCHES` (8).
pub fn record_recent_search(list: &mut Vec<String>, query: &str) {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return;
    }
    list.retain(|existing| !existing.eq_ignore_ascii_case(trimmed));
    list.insert(0, trimmed.to_string());
    list.truncate(MAX_RECENT_SEARCHES);
}

pub struct SearchPageState {
    pub open: bool,
    pub query: String,
    pub needs_focus: bool,
    pub selected_category: MediaCategory,
    pub local_results: Vec<MediaItem>,
    pub remote_results: Vec<MediaItem>,
    pub is_loading: bool,
    pub error_message: Option<String>,
    pub recent_searches: Vec<String>,
    pub recent_loaded: bool,
    pub active_seq: u64,
    pub dirty_at: Option<Instant>,
    pub scroll_to_top: bool,
}

impl Default for SearchPageState {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
            needs_focus: false,
            selected_category: MediaCategory::All,
            local_results: Vec::new(),
            remote_results: Vec::new(),
            is_loading: false,
            error_message: None,
            recent_searches: Vec::new(),
            recent_loaded: false,
            active_seq: 0,
            dirty_at: None,
            scroll_to_top: false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum SearchPageAction {
    Back,
    QueryChanged,
    SubmitSearch(String),
    ClearQuery,
    SelectRecent(String),
    ClearRecents,
    OpenDetails(MediaItem, Option<(Rect, f32)>),
}

/// Dedicated full-screen Search header replacing the global `CINEVAULT` top bar while open.
pub fn render_search_header(
    ui: &mut egui::Ui,
    state: &mut SearchPageState,
    top_inset: f32,
) -> Option<SearchPageAction> {
    let mut action: Option<SearchPageAction> = None;
    let top_pad = (top_inset.round().clamp(0.0, 64.0) as i8).saturating_add(6);

    let frame_resp = egui::Frame::NONE
        .fill(theme::BG_WINDOW)
        .inner_margin(egui::Margin {
            left: 10,
            right: theme::HORIZONTAL_PAD as i8,
            top: top_pad,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Row 1: Back arrow + Capsule search input
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                let (back_rect, back_resp) =
                    ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                if back_resp.hovered() {
                    ui.painter()
                        .circle_filled(back_rect.center(), 18.0, theme::BG_CARD_HOVER);
                }
                theme::paint_back_arrow_icon(
                    ui.painter(),
                    Rect::from_center_size(back_rect.center(), Vec2::splat(19.0)),
                    theme::TEXT_PRIMARY,
                );
                if back_resp.clicked() {
                    action = Some(SearchPageAction::Back);
                }

                let input_w = ui.available_width().max(120.0);
                let input_h = 38.0;
                let (input_rect, _) =
                    ui.allocate_exact_size(Vec2::new(input_w, input_h), Sense::hover());
                let input_id = egui::Id::unique("dedicated_search_page_input");
                let has_focus = ui.ctx().memory(|m| m.has_focus(input_id));
                let border_color = if has_focus {
                    theme::GOLD_BORDER_SUBTLE
                } else {
                    theme::BORDER_SUBTLE
                };
                ui.painter()
                    .rect_filled(input_rect, CornerRadius::same(255), theme::BG_INPUT);
                ui.painter().rect_stroke(
                    input_rect,
                    CornerRadius::same(255),
                    Stroke::new(1.0, border_color),
                    egui::StrokeKind::Inside,
                );

                let inner_rect = input_rect.shrink2(Vec2::new(12.0, 0.0));
                let mid_y = input_rect.center().y;

                // Magnifying glass icon centered on exact pill midline
                let mag_rect = Rect::from_center_size(
                    Pos2::new(inner_rect.min.x + 8.0, mid_y),
                    Vec2::splat(16.0),
                );
                theme::paint_search_icon(ui.painter(), mag_rect, theme::TEXT_MUTED);

                // Right-side clear X button centered on exact pill midline
                let clear_reserve = if state.query.is_empty() { 0.0 } else { 30.0 };
                let edit_left = mag_rect.max.x + 8.0;
                let edit_right = (inner_rect.max.x - clear_reserve).max(edit_left + 40.0);
                let edit_w = edit_right - edit_left;
                let edit_h = 28.0;
                let edit_rect = Rect::from_min_size(
                    Pos2::new(edit_left, mid_y - edit_h * 0.5),
                    Vec2::new(edit_w, edit_h),
                );
                let mut edit_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(edit_rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                let edit_resp = edit_ui.add_sized(
                    Vec2::new(edit_w, edit_h),
                    egui::TextEdit::singleline(&mut state.query)
                        .id(input_id)
                        .hint_text(
                            egui::RichText::new("Search movies, series, anime...")
                                .color(theme::TEXT_MUTED)
                                .size(13.5),
                        )
                        .text_color(theme::TEXT_PRIMARY)
                        .frame(egui::Frame::NONE)
                        .margin(egui::Margin::ZERO)
                        .align(egui::Align2::LEFT_CENTER)
                        .font(egui::FontId::proportional(13.5))
                        .desired_width(edit_w),
                );
                if state.needs_focus {
                    edit_resp.request_focus();
                    state.needs_focus = false;
                }
                if edit_resp.changed() {
                    action = Some(SearchPageAction::QueryChanged);
                }
                if edit_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !state.query.trim().is_empty()
                {
                    action = Some(SearchPageAction::SubmitSearch(state.query.trim().to_string()));
                }

                if !state.query.is_empty() {
                    let clr_rect = Rect::from_center_size(
                        Pos2::new(inner_rect.max.x - 10.0, mid_y),
                        Vec2::splat(24.0),
                    );
                    let clr_resp = ui.interact(
                        clr_rect,
                        ui.scope_id().with("dedicated_search_clear_btn"),
                        Sense::click(),
                    );
                    if clr_resp.hovered() {
                        ui.painter()
                            .circle_filled(clr_rect.center(), 10.0, theme::BG_CARD_HOVER);
                    }
                    theme::paint_close_icon(
                        ui.painter(),
                        Rect::from_center_size(clr_rect.center(), Vec2::splat(13.0)),
                        theme::TEXT_MUTED,
                    );
                    if clr_resp.clicked() {
                        action = Some(SearchPageAction::ClearQuery);
                    }
                }
            });

            ui.add_space(10.0);

            // Row 2: Category filter pills (All / Movies / Web Series / Anime)
            egui::ScrollArea::horizontal()
                .id_salt("search_category_pills")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(6.0);
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for cat in MediaCategory::ALL {
                            let active = state.selected_category == cat;
                            if paint_category_pill(ui, cat.label(), active).clicked() && !active {
                                state.selected_category = cat;
                                state.scroll_to_top = true;
                            }
                        }
                    });
                });
        });

    let r = frame_resp.response.rect;
    ui.painter().line_segment(
        [Pos2::new(r.min.x, r.max.y), Pos2::new(r.max.x, r.max.y)],
        Stroke::new(1.0, theme::BORDER_SUBTLE),
    );

    action
}

/// Full-screen Search body: Empty state (Recent Searches + Popular Now) OR 3-col 2:3 poster grid.
#[allow(clippy::too_many_arguments)]
pub fn render_search_body(
    ui: &mut egui::Ui,
    state: &mut SearchPageState,
    discover_items: &[MediaItem],
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<SearchPageAction> {
    let mut action: Option<SearchPageAction> = None;
    let trimmed = state.query.trim();

    if trimmed.is_empty() {
        // Empty Query State
        ui.add_space(18.0);
        ui.vertical_centered(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            theme::paint_search_icon(
                ui.painter(),
                icon_rect,
                Color32::from_rgba_unmultiplied(232, 176, 75, 190),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("Search CineVault")
                    .color(theme::TEXT_PRIMARY)
                    .strong()
                    .size(18.0),
            );
            ui.add_space(3.0);
            ui.label(
                egui::RichText::new("Find movies, web series, and anime")
                    .color(theme::TEXT_MUTED)
                    .size(12.5),
            );
        });

        // Recent Searches
        if !state.recent_searches.is_empty() {
            ui.add_space(24.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("RECENT SEARCHES")
                        .color(theme::TEXT_MUTED)
                        .strong()
                        .size(11.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let clr = ui.add(
                        egui::Label::new(
                            egui::RichText::new("Clear")
                                .color(theme::PRIMARY)
                                .size(11.5),
                        )
                        .sense(Sense::click()),
                    );
                    if clr.clicked() {
                        action = Some(SearchPageAction::ClearRecents);
                    }
                });
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.spacing_mut().item_spacing.y = 8.0;
                for recent in &state.recent_searches {
                    if paint_recent_chip(ui, recent).clicked() {
                        action = Some(SearchPageAction::SelectRecent(recent.clone()));
                    }
                }
            });
        }

        // Popular Now (up to 6 unique non-completed titles from Discover)
        let mut popular: Vec<&MediaItem> = Vec::new();
        for item in discover_items {
            if popular.len() >= 6 {
                break;
            }
            if status_index.is_completed(item.tmdb_id, &item.media_type, &item.imdb_id) {
                continue;
            }
            if !popular
                .iter()
                .any(|p| p.title.eq_ignore_ascii_case(&item.title))
            {
                popular.push(item);
            }
        }
        if !popular.is_empty() {
            ui.add_space(24.0);
            ui.label(
                egui::RichText::new("POPULAR NOW")
                    .color(theme::TEXT_MUTED)
                    .strong()
                    .size(11.0),
            );
            ui.add_space(8.0);
            for item in popular {
                let row_resp = paint_popular_row(ui, item);
                if row_resp.clicked() {
                    action = Some(SearchPageAction::OpenDetails(
                        item.clone(),
                        Some((row_resp.rect, 10.0)),
                    ));
                }
                ui.add_space(4.0);
            }
        }

        return action;
    }

    // Active Query State: Merge local + remote via relevance ranker, then filter by category
    let mut combined = Vec::with_capacity(state.local_results.len() + state.remote_results.len());
    combined.extend(state.local_results.iter().cloned());
    combined.extend(state.remote_results.iter().cloned());
    let ranked = media_service::rank_and_filter_search_results(trimmed, combined);
    let filtered: Vec<MediaItem> = ranked
        .into_iter()
        .filter(|item| {
            state.selected_category == MediaCategory::All
                || item.category() == state.selected_category
        })
        .collect();

    // Compact status row
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if state.is_loading {
            ui.add(egui::Spinner::new().size(13.0));
            let msg = if filtered.is_empty() {
                "Searching...".to_string()
            } else {
                format!("{} results - updating...", filtered.len())
            };
            ui.label(egui::RichText::new(msg).color(theme::TEXT_MUTED).size(12.0));
        } else {
            let msg = if state.selected_category == MediaCategory::All {
                if filtered.len() == 1 {
                    "1 result".to_string()
                } else {
                    format!("{} results", filtered.len())
                }
            } else {
                format!(
                    "{} results - {} found",
                    state.selected_category.label(),
                    filtered.len()
                )
            };
            ui.label(egui::RichText::new(msg).color(theme::TEXT_MUTED).size(12.0));
        }
    });
    ui.add_space(10.0);

    if filtered.is_empty() && !state.is_loading {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            egui::Frame::NONE
                .fill(theme::BG_CARD)
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(egui::Margin::same(22))
                .show(ui, |ui| {
                    ui.set_max_width(340.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("No matches found")
                                .color(theme::TEXT_PRIMARY)
                                .strong()
                                .size(16.0),
                        );
                        ui.add_space(6.0);
                        let msg = state
                            .error_message
                            .as_deref()
                            .unwrap_or("Try a shorter title or switch the filter to All.");
                        ui.label(
                            egui::RichText::new(msg)
                                .color(theme::TEXT_MUTED)
                                .size(12.5),
                        );
                        if state.error_message.is_some() {
                            ui.add_space(12.0);
                            if theme::gold_button(ui, "Retry").clicked() {
                                action = Some(SearchPageAction::SubmitSearch(trimmed.to_string()));
                            }
                        }
                    });
                });
        });
        return action;
    }

    // Responsive 3-column 2:3 poster grid (matches Discover & My Library identically)
    let avail_w = ui.available_width();
    let cols: usize = if avail_w < 600.0 {
        3
    } else if avail_w < 920.0 {
        4
    } else {
        5
    };
    let col_gap = 9.0;
    let row_gap = 10.0;
    let card_w = ((avail_w - (cols - 1) as f32 * col_gap) / cols as f32)
        .floor()
        .max(88.0);

    for row in filtered.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = col_gap;
            for item in row {
                let lib_status = status_index.status_for_item(item);
                if let Some((clicked_item, poster_rect)) = poster_card::render_shelf_poster_card(
                    ui,
                    item,
                    card_w,
                    lib_status,
                    None,
                    image_cache,
                    rt,
                    client,
                    tx,
                ) {
                    action = Some(SearchPageAction::OpenDetails(
                        clicked_item,
                        Some((poster_rect, 10.0)),
                    ));
                }
            }
        });
        ui.add_space(row_gap);
    }

    action
}

fn paint_category_pill(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let fg = if active {
        theme::PRIMARY_TEXT
    } else {
        theme::TEXT_HERO_EYEBROW
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(12.0),
        fg,
    );
    let w = (galley.size().x + 24.0).max(52.0);
    let h = 30.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let (bg, border) = if active {
        (theme::PRIMARY, theme::PRIMARY_HOVER)
    } else if resp.hovered() {
        (theme::BG_CARD_HOVER, theme::BORDER_SUBTLE)
    } else {
        (theme::BG_CARD, theme::BORDER_SUBTLE)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(255), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(255),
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
    resp
}

fn paint_recent_chip(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(12.0),
        theme::TEXT_HERO_EYEBROW,
    );
    let w = 10.0 + 13.0 + 6.0 + galley.size().x + 12.0;
    let h = 32.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let bg = if resp.hovered() {
        theme::BG_CARD_HOVER
    } else {
        theme::BG_CARD
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(255), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );
    let clk_rect = Rect::from_center_size(
        Pos2::new(rect.min.x + 16.5, rect.center().y),
        Vec2::splat(13.0),
    );
    theme::paint_clock_outline_icon(ui.painter(), clk_rect, theme::TEXT_MUTED);
    ui.painter().galley(
        Pos2::new(clk_rect.max.x + 6.0, rect.center().y - galley.size().y * 0.5),
        galley,
        theme::TEXT_HERO_EYEBROW,
    );
    resp
}

fn paint_popular_row(ui: &mut egui::Ui, item: &MediaItem) -> egui::Response {
    let w = ui.available_width();
    let h = 38.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let bg = if resp.hovered() {
        theme::BG_CARD_HOVER
    } else {
        theme::BG_CARD
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.min.x + 18.0, rect.center().y),
        Vec2::splat(15.0),
    );
    theme::paint_trend_arrow_icon(ui.painter(), icon_rect, theme::PRIMARY);

    let cat_label = item.category().badge_label();
    let cat_g = ui.painter().layout_no_wrap(
        cat_label.to_string(),
        egui::FontId::proportional(10.5),
        theme::TEXT_MUTED,
    );
    let right_edge = rect.max.x - 12.0;
    let cat_x = right_edge - cat_g.size().x;
    ui.painter().galley(
        Pos2::new(cat_x, rect.center().y - cat_g.size().y * 0.5),
        cat_g,
        theme::TEXT_MUTED,
    );

    let title_left = icon_rect.max.x + 10.0;
    let title_max_w = (cat_x - 10.0 - title_left).max(40.0);
    let display = if item.release_year.is_empty() {
        item.title.clone()
    } else {
        format!("{} ({})", item.title, item.release_year)
    };
    let mut job = egui::text::LayoutJob::simple(
        display,
        egui::FontId::proportional(13.0),
        theme::TEXT_PRIMARY,
        title_max_w,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(title_max_w);
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(
        Pos2::new(title_left, rect.center().y - galley.size().y * 0.5),
        galley,
        theme::TEXT_PRIMARY,
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_searches_deduplicates_moves_to_front_and_caps_at_8() {
        let mut list = Vec::new();
        for i in 1..=10 {
            record_recent_search(&mut list, &format!("Movie {i}"));
        }
        assert_eq!(list.len(), 8);
        assert_eq!(list[0], "Movie 10");
        assert_eq!(list[7], "Movie 3");

        // Re-searching case-insensitively moves it to front without increasing length
        record_recent_search(&mut list, "  movie 5  ");
        assert_eq!(list.len(), 8);
        assert_eq!(list[0], "movie 5");
        assert_eq!(
            list.iter().filter(|q| q.eq_ignore_ascii_case("movie 5")).count(),
            1
        );

        // Blank strings are ignored
        record_recent_search(&mut list, "   ");
        assert_eq!(list.len(), 8);
    }
}
