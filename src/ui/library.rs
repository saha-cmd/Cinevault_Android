use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{AppEvent, LibraryEntry, MediaItem, WatchStatus};
use crate::ui::theme;

const CARD_BG: Color32 = Color32::from_rgb(19, 22, 32); // #131620
const CARD_PLACEHOLDER_BG: Color32 = Color32::from_rgb(24, 28, 40); // #181C28
const INPUT_BG: Color32 = Color32::from_rgb(15, 18, 25); // #0F1219
const INPUT_BORDER: Color32 = Color32::from_rgb(37, 42, 54); // #252A36
const INPUT_PLACEHOLDER: Color32 = Color32::from_rgb(107, 114, 128); // #6B7280
const SORT_BG: Color32 = Color32::from_rgb(21, 25, 35); // #151923
const SORT_BORDER: Color32 = Color32::from_rgb(42, 47, 61); // #2A2F3D
const PILL_INACTIVE_BORDER: Color32 = Color32::from_rgb(44, 49, 63); // #2C313F
const STATUS_PILL_BG: Color32 = Color32::from_rgb(27, 31, 43); // #1B1F2B
const STATUS_PILL_BORDER: Color32 = Color32::from_rgb(43, 49, 64); // #2B3140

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
    pub overflow_menu_key: Option<String>,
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
            overflow_menu_key: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum LibraryAction {
    OpenDetails(MediaItem),
    OpenStatusSheet(MediaItem),
    IncrementEpisode(LibraryEntry),
    RemoveEntry(i64, String),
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

fn format_movie_runtime(minutes: i64) -> String {
    if minutes <= 0 {
        return "Movie".to_string();
    }
    let h = minutes / 60;
    let m = minutes % 60;
    if h > 0 && m > 0 {
        format!("{h}h {m}m")
    } else if h > 0 {
        format!("{h}h")
    } else {
        format!("{m}m")
    }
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
                    state.overflow_menu_key = None;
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

    // Track anchor for any open card overflow menu
    let mut overflow_anchor: Option<(Rect, LibraryEntry)> = None;
    let mut overflow_opened_this_frame = false;

    // 5. Empty state or Framed Landscape Card Grid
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
            2
        } else if avail_w < 920.0 {
            3
        } else {
            4
        };
        let col_gap = 10.0;
        let row_gap = 12.0;
        let card_w = ((avail_w - col_gap * (cols as f32 - 1.0)) / cols as f32).max(120.0);
        let img_h = (card_w / 1.65).round();
        let title_font = egui::FontId::proportional(13.0);
        let title_line_h = ui
            .painter()
            .layout_no_wrap("Ag".to_string(), title_font.clone(), theme::TEXT_PRIMARY)
            .size()
            .y;
        let title_box_h = (title_line_h * 2.0 + 3.0).ceil();
        let body_top_pad = 8.0;
        let row1_h = 18.0;
        let gap_1_2 = 6.0;
        let gap_2_3 = 8.0;
        let row3_h = 24.0;
        let gap_3_4 = 7.0;
        let row4_h = 25.0;
        let body_bottom_pad = 9.0;
        let card_h = (img_h
            + body_top_pad
            + row1_h
            + gap_1_2
            + title_box_h
            + gap_2_3
            + row3_h
            + gap_3_4
            + row4_h
            + body_bottom_pad)
            .round();

        for row in filtered.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = col_gap;
                for entry in row {
                    let (card_act, kebab_rect, toggled_overflow) = render_library_card(
                        ui,
                        entry,
                        card_w,
                        card_h,
                        img_h,
                        title_box_h,
                        title_font.clone(),
                        state.overflow_menu_key.as_deref(),
                        image_cache,
                        rt,
                        client,
                        tx,
                    );
                    if let Some(a) = card_act {
                        action = Some(a);
                        state.overflow_menu_key = None;
                        state.sort_menu_open = false;
                    }
                    if toggled_overflow {
                        let key = entry.item_key();
                        if state.overflow_menu_key.as_deref() == Some(key.as_str()) {
                            state.overflow_menu_key = None;
                        } else {
                            state.overflow_menu_key = Some(key);
                            state.sort_menu_open = false;
                            overflow_opened_this_frame = true;
                        }
                    }
                    if state.overflow_menu_key.as_deref() == Some(entry.item_key().as_str()) {
                        overflow_anchor = Some((kebab_rect, (*entry).clone()));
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

    // 7. Custom dark Card Overflow Menu Popup
    if let Some((kebab_rect, entry)) = overflow_anchor {
        let menu_w = 176.0;
        let menu_h_est = 122.0;
        let screen = ui.ctx().content_rect();
        let x = (kebab_rect.max.x - menu_w)
            .clamp(screen.min.x + 8.0, (screen.max.x - menu_w - 8.0).max(screen.min.x + 8.0));
        let y = if kebab_rect.max.y + 4.0 + menu_h_est <= screen.max.y - 60.0 {
            kebab_rect.max.y + 4.0
        } else {
            (kebab_rect.min.y - menu_h_est - 4.0).max(screen.min.y + 8.0)
        };

        let area_resp = egui::Area::new(egui::Id::unique("library_card_overflow_popup"))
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

                        let items: [(&str, Color32); 3] = [
                            ("View Details", theme::TEXT_NAV_INACTIVE),
                            ("Change Status", theme::TEXT_NAV_INACTIVE),
                            ("Remove from Library", theme::TEXT_DANGER),
                        ];
                        for (idx, (label, fg)) in items.into_iter().enumerate() {
                            let (r, resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 34.0),
                                Sense::click(),
                            );
                            if resp.hovered() {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::same(6),
                                    if idx == 2 {
                                        Color32::from_rgb(56, 20, 24)
                                    } else {
                                        theme::BG_CARD_HOVER
                                    },
                                );
                            }
                            ui.painter().text(
                                Pos2::new(r.min.x + 10.0, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                label,
                                egui::FontId::proportional(12.5),
                                fg,
                            );
                            if resp.clicked() {
                                action = Some(match idx {
                                    0 => LibraryAction::OpenDetails(entry.to_media_item()),
                                    1 => LibraryAction::OpenStatusSheet(entry.to_media_item()),
                                    _ => LibraryAction::RemoveEntry(
                                        entry.tmdb_id,
                                        entry.media_type.clone(),
                                    ),
                                });
                                state.overflow_menu_key = None;
                            }
                        }
                    });
            });

        if !overflow_opened_this_frame && area_resp.response.clicked_elsewhere() {
            state.overflow_menu_key = None;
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

#[allow(clippy::too_many_arguments)]
fn render_library_card(
    ui: &mut egui::Ui,
    entry: &LibraryEntry,
    card_w: f32,
    card_h: f32,
    img_h: f32,
    title_box_h: f32,
    title_font: egui::FontId,
    open_overflow_key: Option<&str>,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> (Option<LibraryAction>, Rect, bool) {
    let mut action: Option<LibraryAction> = None;
    let mut toggled_overflow = false;

    let (card_rect, _) = ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::hover());
    let card_rounding = CornerRadius::same(10);
    let img_rounding = CornerRadius {
        nw: 10,
        ne: 10,
        sw: 0,
        se: 0,
    };

    // Card background
    ui.painter().rect_filled(card_rect, card_rounding, CARD_BG);

    // --- Top Landscape Image Block (edge-to-edge top/left/right) ---
    let img_rect = Rect::from_min_size(card_rect.min, Vec2::new(card_w, img_h));
    let img_id = ui.scope_id().with(("lib_img", entry.tmdb_id, &entry.media_type));
    let img_resp = ui.interact(img_rect, img_id, Sense::click());

    let img_url = if !entry.backdrop_path.is_empty() {
        &entry.backdrop_path
    } else {
        &entry.poster_path
    };

    ui.painter()
        .rect_filled(img_rect, img_rounding, CARD_PLACEHOLDER_BG);
    if !img_url.is_empty()
        && let Some((tex_id, tex_size)) =
            image_cache.get_or_request_sized(img_url, rt, client, tx, ui.ctx())
    {
        theme::paint_rounded_image_aspect_fill(ui, img_rect, img_rounding, tex_id, tex_size);
    } else {
        let initials: String = entry
            .title
            .split_whitespace()
            .take(2)
            .filter_map(|w| w.chars().next())
            .collect();
        ui.painter().text(
            img_rect.center(),
            egui::Align2::CENTER_CENTER,
            if initials.is_empty() { "CV" } else { &initials },
            egui::FontId::proportional(20.0),
            theme::TEXT_MUTED,
        );
    }

    // Floating Top-Right Rating Badge (only if rating > 0.0; NO "IMDb" suffix)
    let rating = entry.display_rating();
    if rating > 0.0 {
        let r_galley = ui.painter().layout_no_wrap(
            format!("{rating:.1}"),
            egui::FontId::proportional(10.5),
            theme::GOLD_RATING,
        );
        let star_sz = 9.5;
        let badge_w = star_sz + 3.5 + r_galley.size().x + 11.0;
        let badge_h = 19.0;
        let badge_rect = Rect::from_min_size(
            Pos2::new(img_rect.max.x - badge_w - 6.0, img_rect.min.y + 6.0),
            Vec2::new(badge_w, badge_h),
        );
        let rating_badge_bg = Color32::from_rgba_unmultiplied(15, 18, 25, 215);
        ui.painter()
            .rect_filled(badge_rect, CornerRadius::same(255), rating_badge_bg);
        ui.painter().rect_stroke(
            badge_rect,
            CornerRadius::same(255),
            Stroke::new(1.0, SORT_BORDER),
            egui::StrokeKind::Inside,
        );
        let star_rect = Rect::from_center_size(
            Pos2::new(badge_rect.min.x + 5.5 + star_sz * 0.5, badge_rect.center().y),
            Vec2::splat(star_sz),
        );
        theme::paint_star_icon(ui.painter(), star_rect, theme::GOLD_RATING);
        ui.painter().galley(
            Pos2::new(
                star_rect.max.x + 3.5,
                badge_rect.center().y - r_galley.size().y * 0.5,
            ),
            r_galley,
            theme::GOLD_RATING,
        );
    }

    if img_resp.clicked() {
        action = Some(LibraryAction::OpenDetails(entry.to_media_item()));
    }

    // --- Card Body ---
    let pad_x = 9.0;
    let body_left = card_rect.min.x + pad_x;
    let body_right = card_rect.max.x - pad_x;
    let body_w = (body_right - body_left).max(40.0);
    let mut y = img_rect.max.y + 8.0;

    // Row 1: Category Tag + Release Year
    let cat = entry.category();
    let (cat_bg, cat_fg) = theme::library_category_badge_colors(cat);
    let cat_galley = ui.painter().layout_no_wrap(
        cat.badge_label().to_string(),
        egui::FontId::proportional(10.0),
        cat_fg,
    );
    let badge_w = cat_galley.size().x + 14.0;
    let badge_h = 18.0;
    let cat_rect = Rect::from_min_size(Pos2::new(body_left, y), Vec2::new(badge_w, badge_h));
    ui.painter()
        .rect_filled(cat_rect, CornerRadius::same(4), cat_bg);
    ui.painter().galley(
        Pos2::new(
            cat_rect.center().x - cat_galley.size().x * 0.5,
            cat_rect.center().y - cat_galley.size().y * 0.5,
        ),
        cat_galley,
        cat_fg,
    );
    if !entry.release_year.is_empty() {
        ui.painter().text(
            Pos2::new(cat_rect.max.x + 6.5, cat_rect.center().y),
            egui::Align2::LEFT_CENTER,
            &entry.release_year,
            egui::FontId::proportional(11.0),
            theme::TEXT_MUTED,
        );
    }
    y += 18.0 + 6.0;

    // Row 2: Title (2-line max, consistent reserved box height)
    let title_rect = Rect::from_min_size(Pos2::new(body_left, y), Vec2::new(body_w, title_box_h));
    let title_id = ui
        .scope_id()
        .with(("lib_title", entry.tmdb_id, &entry.media_type));
    let title_resp = ui.interact(title_rect, title_id, Sense::click());
    paint_two_line_title(ui.painter(), title_rect, &entry.title, title_font, theme::TEXT_PRIMARY);
    if title_resp.clicked() {
        action = Some(LibraryAction::OpenDetails(entry.to_media_item()));
    }

    // Bottom-aligned rows 3 & 4
    let row4_h = 25.0;
    let row4_y = card_rect.max.y - 9.0 - row4_h;
    let row3_h = 24.0;
    let row3_y = row4_y - 7.0 - row3_h;
    let row3_cy = row3_y + row3_h * 0.5;

    // Row 3: Episode Progress + "+1 Ep" button (episodic) or Runtime/"Movie" (non-episodic)
    if entry.is_episodic() {
        let max_ep = entry.episodes_in_current_season();
        let season_txt = format!("S{}", entry.current_season.max(1));
        let ep_txt = if max_ep > 0 {
            format!("Ep {}/{}", entry.current_episode.max(0), max_ep)
        } else {
            format!("Ep {}", entry.current_episode.max(0))
        };
        let meta_font = egui::FontId::proportional(11.0);
        let s_galley = ui
            .painter()
            .layout_no_wrap(season_txt, meta_font.clone(), theme::TEXT_MUTED);
        let s_w = s_galley.size().x;
        let s_h = s_galley.size().y;
        ui.painter()
            .galley(Pos2::new(body_left, row3_cy - s_h * 0.5), s_galley, theme::TEXT_MUTED);
        let dot_x = body_left + s_w + 5.0;
        ui.painter()
            .circle_filled(Pos2::new(dot_x, row3_cy + 0.5), 1.4, theme::TEXT_MUTED);
        let ep_galley = ui
            .painter()
            .layout_no_wrap(ep_txt, meta_font, theme::TEXT_MUTED);
        let ep_h = ep_galley.size().y;
        ui.painter().galley(
            Pos2::new(dot_x + 5.0, row3_cy - ep_h * 0.5),
            ep_galley,
            theme::TEXT_MUTED,
        );

        // Compact solid gold "+1 Ep" button on right
        let btn_galley = ui.painter().layout_no_wrap(
            "+1 Ep".to_string(),
            egui::FontId::proportional(10.5),
            theme::PRIMARY_TEXT,
        );
        let btn_w = (btn_galley.size().x + 16.0).max(46.0);
        let btn_h = 22.0;
        let btn_rect = Rect::from_min_size(
            Pos2::new(body_right - btn_w, row3_cy - btn_h * 0.5),
            Vec2::new(btn_w, btn_h),
        );
        let hit_rect = btn_rect.expand2(Vec2::new(4.0, 5.0));
        let btn_id = ui
            .scope_id()
            .with(("lib_plus_ep", entry.tmdb_id, &entry.media_type));
        let btn_resp = ui.interact(hit_rect, btn_id, Sense::click());
        let btn_bg = if btn_resp.hovered() || btn_resp.is_pointer_button_down_on() {
            theme::PRIMARY_HOVER
        } else {
            theme::PRIMARY
        };
        ui.painter()
            .rect_filled(btn_rect, CornerRadius::same(5), btn_bg);
        ui.painter().galley(
            Pos2::new(
                btn_rect.center().x - btn_galley.size().x * 0.5,
                btn_rect.center().y - btn_galley.size().y * 0.5,
            ),
            btn_galley,
            theme::PRIMARY_TEXT,
        );
        if btn_resp.clicked() {
            action = Some(LibraryAction::IncrementEpisode(entry.clone()));
        }
    } else {
        let rt_label = format_movie_runtime(entry.runtime);
        ui.painter().text(
            Pos2::new(body_left, row3_cy),
            egui::Align2::LEFT_CENTER,
            rt_label,
            egui::FontId::proportional(11.0),
            theme::TEXT_MUTED,
        );
    }

    // Row 4: Status Dropdown Pill + Kebab Overflow Menu ("⋮")
    let row4_cy = row4_y + row4_h * 0.5;
    let kebab_size = Vec2::new(26.0, 26.0);
    let kebab_rect = Rect::from_center_size(
        Pos2::new(body_right - 8.0, row4_cy),
        kebab_size,
    );
    let kebab_id = ui
        .scope_id()
        .with(("lib_kebab", entry.tmdb_id, &entry.media_type));
    let kebab_resp = ui.interact(kebab_rect, kebab_id, Sense::click());
    let is_kebab_open = open_overflow_key == Some(entry.item_key().as_str());
    let kebab_color = if is_kebab_open || kebab_resp.hovered() {
        theme::TEXT_PRIMARY
    } else {
        theme::TEXT_MUTED
    };
    theme::paint_kebab_icon(
        ui.painter(),
        Rect::from_center_size(kebab_rect.center(), Vec2::new(12.0, 15.0)),
        kebab_color,
    );
    if kebab_resp.clicked() {
        toggled_overflow = true;
    }

    // Status Dropdown Pill
    let dot_color = theme::status_dot_color(entry.status);
    let status_galley = ui.painter().layout_no_wrap(
        entry.status.as_str().to_string(),
        egui::FontId::proportional(10.5),
        theme::TEXT_NAV_INACTIVE,
    );
    let max_pill_w = (kebab_rect.min.x - body_left - 2.0).max(60.0);
    let natural_pill_w = 7.0 + 6.0 + 6.0 + status_galley.size().x + 6.0 + 8.0 + 7.0;
    let status_pill_w = natural_pill_w.min(max_pill_w);
    let status_pill_h = 23.0;
    let status_rect = Rect::from_min_size(
        Pos2::new(body_left, row4_cy - status_pill_h * 0.5),
        Vec2::new(status_pill_w, status_pill_h),
    );
    let status_id = ui
        .scope_id()
        .with(("lib_status", entry.tmdb_id, &entry.media_type));
    let status_resp = ui.interact(status_rect, status_id, Sense::click());

    let pill_bg = if status_resp.hovered() {
        theme::BG_CARD_HOVER
    } else {
        STATUS_PILL_BG
    };
    ui.painter()
        .rect_filled(status_rect, CornerRadius::same(5), pill_bg);
    ui.painter().rect_stroke(
        status_rect,
        CornerRadius::same(5),
        Stroke::new(1.0, STATUS_PILL_BORDER),
        egui::StrokeKind::Inside,
    );

    let dot_center = Pos2::new(status_rect.min.x + 10.0, status_rect.center().y);
    ui.painter().circle_filled(dot_center, 3.0, dot_color);

    let text_x = dot_center.x + 8.0;
    let chev_rect = Rect::from_center_size(
        Pos2::new(status_rect.max.x - 10.0, status_rect.center().y + 0.5),
        Vec2::new(8.0, 8.0),
    );
    let text_clip = Rect::from_min_max(
        Pos2::new(text_x, status_rect.min.y),
        Pos2::new((chev_rect.min.x - 3.0).max(text_x + 4.0), status_rect.max.y),
    );
    ui.painter().with_clip_rect(text_clip).galley(
        Pos2::new(text_x, status_rect.center().y - status_galley.size().y * 0.5),
        status_galley,
        theme::TEXT_NAV_INACTIVE,
    );
    theme::paint_filled_chevron_down_icon(ui.painter(), chev_rect, theme::TEXT_MUTED);

    if status_resp.clicked() {
        action = Some(LibraryAction::OpenStatusSheet(entry.to_media_item()));
    }

    // Card outer 1px border drawn on top so image edges sit cleanly framed
    ui.painter().rect_stroke(
        card_rect,
        card_rounding,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    (action, kebab_rect, toggled_overflow)
}

/// Draw a bold title wrapped up to 2 lines with clean ASCII `"..."` ellipsis truncation.
fn paint_two_line_title(
    painter: &egui::Painter,
    rect: Rect,
    title: &str,
    font: egui::FontId,
    color: Color32,
) {
    let make_job = |text: &str| {
        let mut job = egui::text::LayoutJob::simple(text.to_string(), font.clone(), color, rect.width());
        job.wrap = egui::text::TextWrapping {
            max_rows: 2,
            break_anywhere: false,
            overflow_character: None,
            ..Default::default()
        };
        job
    };

    let full_check = {
        let mut job = egui::text::LayoutJob::simple(title.to_string(), font.clone(), color, rect.width());
        job.wrap = egui::text::TextWrapping {
            max_rows: usize::MAX,
            break_anywhere: false,
            overflow_character: None,
            ..Default::default()
        };
        painter.layout_job(job)
    };

    if full_check.rows.len() <= 2 {
        painter.with_clip_rect(rect).galley(rect.min, full_check, color);
        return;
    }

    // Truncate cleanly at char boundary to fit within 2 lines including "..."
    let chars: Vec<(usize, char)> = title.char_indices().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    let mut best = "...".to_string();
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let end = if mid == chars.len() {
            title.len()
        } else {
            chars[mid].0
        };
        let candidate = format!("{}...", title[..end].trim_end());
        let g = painter.layout_job(make_job(&candidate));
        if g.rows.len() <= 2 && g.size().y <= rect.height() + 2.0 {
            best = candidate;
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }

    let galley = painter.layout_job(make_job(&best));
    painter.with_clip_rect(rect).galley(rect.min, galley, color);
}
