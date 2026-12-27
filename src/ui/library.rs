use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{AppEvent, LibraryEntry, MediaItem, WatchStatus};
use crate::ui::poster_card;
use crate::ui::theme;

const INPUT_BG: Color32 = Color32::from_rgb(15, 18, 25); // #0F1219
const INPUT_BORDER: Color32 = Color32::from_rgb(37, 42, 54); // #252A36
const INPUT_PLACEHOLDER: Color32 = Color32::from_rgb(107, 114, 128); // #6B7280
const SORT_BG: Color32 = Color32::from_rgb(21, 25, 35); // #151923
const SORT_BORDER: Color32 = Color32::from_rgb(42, 47, 61); // #2A2F3D
const PILL_INACTIVE_BORDER: Color32 = Color32::from_rgb(44, 49, 63); // #2C313F

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibrarySort {
    #[default]
    RecentlyAdded,
    ImdbRating,
    PersonalRating,
    TitleAz,
}

impl LibrarySort {
    pub const ALL: [LibrarySort; 4] = [
        LibrarySort::RecentlyAdded,
        LibrarySort::ImdbRating,
        LibrarySort::PersonalRating,
        LibrarySort::TitleAz,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LibrarySort::RecentlyAdded => "Recently Added",
            LibrarySort::ImdbRating => "IMDb Rating",
            LibrarySort::PersonalRating => "Personal Rating",
            LibrarySort::TitleAz => "Title (A-Z)",
        }
    }
}

pub struct LibraryState {
    pub status_filter: Option<WatchStatus>,
    pub search_query: String,
    pub sort: LibrarySort,
    pub show_filters: bool,
    pub focus_filter_input: bool,
    pub sort_menu_open: bool,
}

impl Default for LibraryState {
    fn default() -> Self {
        Self {
            status_filter: None,
            search_query: String::new(),
            sort: LibrarySort::RecentlyAdded,
            show_filters: true,
            focus_filter_input: false,
            sort_menu_open: false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum LibraryAction {
    OpenDetails(MediaItem, Option<(Rect, f32)>),
    GoToDiscover,
}

/// Filter predicate matching status plus case-insensitive query across
/// `title`, `original_title`, any entry in `genres`, and `personal_notes`.
pub fn entry_matches_filter(
    e: &LibraryEntry,
    status_filter: Option<WatchStatus>,
    query_lower: &str,
) -> bool {
    if let Some(st) = status_filter
        && e.status != st
    {
        return false;
    }
    if query_lower.is_empty() {
        return true;
    }
    e.title.to_lowercase().contains(query_lower)
        || e.original_title.to_lowercase().contains(query_lower)
        || e.genres
            .iter()
            .any(|g| g.to_lowercase().contains(query_lower))
        || e.personal_notes.to_lowercase().contains(query_lower)
}

pub fn render_library_view(
    ui: &mut egui::Ui,
    state: &mut LibraryState,
    entries: &[LibraryEntry],
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<LibraryAction> {
    let mut action: Option<LibraryAction> = None;
    let total_count = status_index.count_for(None);
    let mut sort_pill_rect = Rect::NOTHING;
    let mut sort_opened_this_frame = false;

    // 1. Title Row: "My Library ({total})" + sleek dark sort dropdown pill
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("My Library ({total_count})"))
                .color(theme::TEXT_PRIMARY)
                .strong()
                .size(19.5),
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = state.sort.label();
            let font = egui::FontId::proportional(12.0);
            let galley = ui
                .painter()
                .layout_no_wrap(label.to_string(), font, theme::TEXT_NAV_INACTIVE);
            let pill_w = (galley.size().x + 34.0).max(118.0);
            let pill_h = 32.0;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(pill_w, pill_h), Sense::click());
            sort_pill_rect = rect;

            let bg = if resp.hovered() || state.sort_menu_open {
                theme::BG_CARD_HOVER
            } else {
                SORT_BG
            };
            let border = if state.sort_menu_open {
                theme::PRIMARY
            } else {
                SORT_BORDER
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same(8), bg);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, border),
                egui::StrokeKind::Inside,
            );
            ui.painter().galley(
                Pos2::new(rect.min.x + 11.0, rect.center().y - galley.size().y * 0.5),
                galley,
                theme::TEXT_NAV_INACTIVE,
            );
            let chev_rect = Rect::from_center_size(
                Pos2::new(rect.max.x - 13.0, rect.center().y + 0.5),
                Vec2::new(10.0, 10.0),
            );
            theme::paint_filled_chevron_down_icon(ui.painter(), chev_rect, theme::TEXT_MUTED);

            if resp.clicked() {
                state.sort_menu_open = !state.sort_menu_open;
                if state.sort_menu_open {
                    sort_opened_this_frame = true;
                }
            }
        });
    });

    if state.show_filters {
        ui.add_space(10.0);

        // 2. Full-Width Filter Input
        let input_w = ui.available_width();
        let input_h = 38.0;
        let (input_rect, _) = ui.allocate_exact_size(Vec2::new(input_w, input_h), Sense::hover());
        ui.painter()
            .rect_filled(input_rect, CornerRadius::same(8), INPUT_BG);
        ui.painter().rect_stroke(
            input_rect,
            CornerRadius::same(8),
            Stroke::new(1.0, INPUT_BORDER),
            egui::StrokeKind::Inside,
        );

        let inner_rect = input_rect.shrink2(Vec2::new(10.0, 4.0));
        let mut search_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        search_ui.spacing_mut().item_spacing.x = 7.0;

        let (mag_rect, _) = search_ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
        theme::paint_search_icon(search_ui.painter(), mag_rect, INPUT_PLACEHOLDER);

        let has_query = !state.search_query.is_empty();
        let clear_reserve = if has_query { 26.0 } else { 2.0 };
        let text_w = (inner_rect.width() - 24.0 - clear_reserve).max(60.0);
        let edit_resp = search_ui.add(
            egui::TextEdit::singleline(&mut state.search_query)
                .id(egui::Id::unique("library_filter_input"))
                .hint_text(
                    egui::RichText::new("Filter library by title, genre, note...")
                        .color(INPUT_PLACEHOLDER)
                        .size(13.0),
                )
                .text_color(theme::TEXT_PRIMARY)
                .frame(egui::Frame::NONE)
                .font(egui::FontId::proportional(13.0))
                .desired_width(text_w),
        );
        if state.focus_filter_input {
            edit_resp.request_focus();
            state.focus_filter_input = false;
        }

        if has_query {
            let (clr_rect, clr_resp) =
                search_ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
            theme::paint_close_icon(
                search_ui.painter(),
                Rect::from_center_size(clr_rect.center(), Vec2::splat(14.0)),
                theme::TEXT_MUTED,
            );
            if clr_resp.clicked() {
                state.search_query.clear();
            }
        }

        ui.add_space(10.0);

        // 3. Horizontally Scrollable Status Filter Pills (uniform dark inactive style)
        egui::ScrollArea::horizontal()
            .id_salt("library_status_pills")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    let all_active = state.status_filter.is_none();
                    let all_label = format!("All ({total_count})");
                    if paint_status_filter_pill(ui, &all_label, all_active).clicked() {
                        state.status_filter = None;
                    }

                    for st in WatchStatus::ALL {
                        let active = state.status_filter == Some(st);
                        let count = status_index.count_for(Some(st));
                        let label = format!("{} ({count})", st.as_str());
                        if paint_status_filter_pill(ui, &label, active).clicked() {
                            state.status_filter = Some(st);
                        }
                    }
                });
            });
    }

    ui.add_space(12.0);

    // 4. Filter & Sort entries
    let q_lower = state.search_query.trim().to_lowercase();
    let mut filtered: Vec<&LibraryEntry> = entries
        .iter()
        .filter(|e| entry_matches_filter(e, state.status_filter, &q_lower))
        .collect();

    match state.sort {
        LibrarySort::RecentlyAdded => {
            filtered.sort_by(|a, b| b.date_added.cmp(&a.date_added));
        }
        LibrarySort::ImdbRating => {
            filtered.sort_by(|a, b| {
                b.display_rating()
                    .partial_cmp(&a.display_rating())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        LibrarySort::PersonalRating => {
            filtered.sort_by(|a, b| b.personal_rating.cmp(&a.personal_rating));
        }
        LibrarySort::TitleAz => {
            filtered.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
        }
    }

    // 5. Empty state or Responsive 2:3 Poster Card Grid (matches Discover shelves)
    if filtered.is_empty() {
        ui.add_space(36.0);
        ui.vertical_centered(|ui| {
            egui::Frame::NONE
                .fill(theme::BG_CARD)
                .stroke(Stroke::new(1.0, theme::GOLD_BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(egui::Margin::same(24))
                .show(ui, |ui| {
                    ui.set_max_width(360.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("Your Library Is Empty Here")
                                .color(theme::TEXT_PRIMARY)
                                .strong()
                                .size(17.0),
                        );
                        ui.add_space(6.0);
                        let hint = if entries.is_empty() {
                            "Discover movies, web series, and anime to start tracking episodes and ratings."
                        } else {
                            "No saved items match the active status or search filter."
                        };
                        ui.label(
                            egui::RichText::new(hint)
                                .color(theme::TEXT_MUTED)
                                .size(13.0),
                        );
                        ui.add_space(12.0);
                        if theme::gold_button(ui, "Explore Discover").clicked() {
                            action = Some(LibraryAction::GoToDiscover);
                        }
                    });
                });
        });
    } else {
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
                for entry in row {
                    let media_item = entry.to_media_item();
                    let corner_badge = poster_card::format_watching_badge(
                        entry.status,
                        entry.category(),
                        entry.current_season,
                        entry.current_episode,
                    );
                    if let Some((clicked_item, poster_rect)) = poster_card::render_shelf_poster_card(
                        ui,
                        &media_item,
                        card_w,
                        Some(entry.status),
                        corner_badge.as_deref(),
                        image_cache,
                        rt,
                        client,
                        tx,
                    ) {
                        action = Some(LibraryAction::OpenDetails(
                            clicked_item,
                            Some((poster_rect, 10.0)),
                        ));
                        state.sort_menu_open = false;
                    }
                }
            });
            ui.add_space(row_gap);
        }
    }

    // 6. Custom dark Sort Dropdown Overlay
    if state.sort_menu_open && sort_pill_rect != Rect::NOTHING {
        let menu_w = 166.0;
        let screen = ui.ctx().content_rect();
        let x = (sort_pill_rect.max.x - menu_w).clamp(screen.min.x + 8.0, (screen.max.x - menu_w - 8.0).max(screen.min.x + 8.0));
        let y = (sort_pill_rect.max.y + 4.0).min(screen.max.y - 160.0);
        let area_resp = egui::Area::new(egui::Id::unique("library_sort_menu_popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(x, y))
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(SORT_BG)
                    .stroke(Stroke::new(1.0, SORT_BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(6, 6))
                    .show(ui, |ui| {
                        ui.set_width(menu_w - 12.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for opt in LibrarySort::ALL {
                            let selected = state.sort == opt;
                            let row_h = 34.0;
                            let (r, resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), row_h),
                                Sense::click(),
                            );
                            if resp.hovered() || selected {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::same(6),
                                    if selected {
                                        Color32::from_rgba_unmultiplied(232, 176, 75, 28)
                                    } else {
                                        theme::BG_CARD_HOVER
                                    },
                                );
                            }
                            let fg = if selected {
                                theme::PRIMARY
                            } else {
                                theme::TEXT_NAV_INACTIVE
                            };
                            ui.painter().text(
                                Pos2::new(r.min.x + 10.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                opt.label(),
                                egui::FontId::proportional(12.5),
                                fg,
                            );
                            if selected {
                                let chk_rect = Rect::from_center_size(
                                    Pos2::new(r.max.x - 14.0, r.center().y),
                                    Vec2::splat(11.0),
                                );
                                theme::paint_check_icon(ui.painter(), chk_rect, theme::PRIMARY);
                            }
                            if resp.clicked() {
                                state.sort = opt;
                                state.sort_menu_open = false;
                            }
                        }
                    });
            });

        if !sort_opened_this_frame && area_resp.response.clicked_elsewhere() {
            state.sort_menu_open = false;
        }
    }

    action
}

fn paint_status_filter_pill(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let fg = if active {
        theme::PRIMARY_TEXT
    } else {
        theme::TEXT_NAV_INACTIVE
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let h = 32.0;
    let w = (galley.size().x + 26.0).max(56.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());

    let rounding = CornerRadius::same(255);
    let (bg, border) = if active {
        (theme::PRIMARY, theme::PRIMARY_HOVER)
    } else if resp.hovered() {
        (theme::BG_CARD_HOVER, PILL_INACTIVE_BORDER)
    } else {
        (theme::BG_CARD, PILL_INACTIVE_BORDER)
    };
    ui.painter().rect_filled(rect, rounding, bg);
    ui.painter().rect_stroke(
        rect,
        rounding,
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
