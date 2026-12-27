use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{
    AppEvent, LibraryEntry, MediaCategory, MediaGenre, MediaItem, format_duration_seconds,
};
use crate::ui::poster_card;
use crate::ui::theme;

#[derive(Debug, Clone, Default)]
pub struct BecauseWatchingShelfState {
    pub category: MediaCategory,          // Movie, WebSeries, or Anime (never All)
    pub group_key: String,                // Stable key from category + ordered seed keys + genres
    pub heading_titles: String,           // e.g. "Dune: Part Two" or "X & Y" or "X, Y & Z"
    pub primary_genres: Vec<MediaGenre>,  // Deduplicated genres across seeds in this group
    pub items: Vec<MediaItem>,            // Combined, interleaved, deduplicated recs
    pub is_loading: bool,
}

/// Map an active Watching entry to its shelf category (`Movie`, `WebSeries`, or `Anime`).
pub fn watching_shelf_category(entry: &LibraryEntry) -> MediaCategory {
    if entry.is_anime || entry.category() == MediaCategory::Anime {
        MediaCategory::Anime
    } else if entry.media_type.eq_ignore_ascii_case("tv") {
        MediaCategory::WebSeries
    } else {
        MediaCategory::Movie
    }
}

/// Format ordered Watching titles with case-insensitive deduplication:
/// 0 -> "", 1 -> "A", 2 -> "A & B", 3+ -> "A, B & C".
pub fn format_watching_titles(titles: &[String]) -> String {
    let mut unique: Vec<&str> = Vec::new();
    for t in titles {
        let trimmed = t.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !unique.iter().any(|u| u.eq_ignore_ascii_case(trimmed)) {
            unique.push(trimmed);
        }
    }
    match unique.len() {
        0 => String::new(),
        1 => unique[0].to_string(),
        2 => format!("{} & {}", unique[0], unique[1]),
        n => {
            let head = unique[..n - 1].join(", ");
            format!("{head} & {}", unique[n - 1])
        }
    }
}

/// Group `continue_watching` entries (ordered `date_updated DESC`) into ordered
/// `(MediaCategory, Vec<LibraryEntry>)` shelves preserving order of first appearance.
pub fn group_continue_watching_entries(
    entries: &[LibraryEntry],
) -> Vec<(MediaCategory, Vec<LibraryEntry>)> {
    let mut groups: Vec<(MediaCategory, Vec<LibraryEntry>)> = Vec::new();
    for entry in entries {
        let cat = watching_shelf_category(entry);
        if let Some((_, list)) = groups.iter_mut().find(|(c, _)| *c == cat) {
            list.push(entry.clone());
        } else {
            groups.push((cat, vec![entry.clone()]));
        }
    }
    groups
}

pub struct DiscoverState {
    pub selected_category: MediaCategory,
    pub selected_genre: MediaGenre,
    pub items: Vec<MediaItem>,
    pub page: u32,
    pub is_loading: bool,
    pub error_message: Option<String>,
    pub hero_index: usize,
    pub hero_drag_accum: f32,
    pub last_auto_fetch_len: usize,
    pub because_watching_shelves: Vec<BecauseWatchingShelfState>,
    pub exclude_anime_in_discover: bool,
    pub show_filter_rows: bool,
}

impl Default for DiscoverState {
    fn default() -> Self {
        Self {
            selected_category: MediaCategory::All,
            selected_genre: MediaGenre::All,
            items: Vec::new(),
            page: 1,
            is_loading: false,
            error_message: None,
            hero_index: 0,
            hero_drag_accum: 0.0,
            last_auto_fetch_len: usize::MAX,
            because_watching_shelves: Vec::new(),
            exclude_anime_in_discover: false,
            show_filter_rows: true,
        }
    }
}

#[derive(Debug, Clone)]
pub enum DiscoverAction {
    SwitchFilter(MediaCategory, MediaGenre),
    Retry,
    LoadNextPage,
    OpenTrendingList,
    OpenGenreDiscover {
        category: MediaCategory,
        genre: MediaGenre,
    },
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

    if state.show_filter_rows {
        // Generous top clearance beneath top header divider (~14dp total with CentralPanel top margin)
        ui.add_space(4.0);

        // Spacious horizontal scrolling genre capsule chips (~36dp height, radius 18)
        egui::ScrollArea::horizontal()
            .id_salt("discover_genre_chips")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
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

        ui.add_space(18.0);
    }

    // Filter out Completed items (and anime when scoped from non-anime "See All ->")
    let visible_items: Vec<MediaItem> = state
        .items
        .iter()
        .filter(|item| !status_index.is_completed(item.tmdb_id, &item.media_type, &item.imdb_id))
        .filter(|item| {
            !state.exclude_anime_in_discover
                || (!item.is_anime && item.category() != MediaCategory::Anime)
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
        ui.add_space(theme::SECTION_SPACING);
    }

    // 3. Continue Watching Shelf (directly below Hero Spotlight when non-empty)
    if !continue_watching.is_empty() {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Continue Watching")
                    .color(theme::TEXT_PRIMARY)
                    .strong()
                    .size(16.0),
            );
            ui.label(
                egui::RichText::new(format!("({})", continue_watching.len()))
                    .color(theme::PRIMARY)
                    .strong()
                    .size(13.5),
            );
        });
        ui.add_space(10.0);

        egui::ScrollArea::horizontal()
            .id_salt("continue_watching_shelf")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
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
        ui.add_space(theme::SECTION_SPACING);
    }

    // 4. "Because You're Watching" Category-Grouped Recommendation Shelves (Movie / WebSeries / Anime)
    for shelf in &state.because_watching_shelves {
        let target_is_anime = shelf.category == MediaCategory::Anime;
        let primary_genre = shelf
            .primary_genres
            .first()
            .copied()
            .unwrap_or(MediaGenre::All);

        ui.horizontal(|ui| {
            let spinner_reserve = if shelf.is_loading { 20.0 } else { 0.0 };
            let right_reserve = 78.0 + spinner_reserve;
            let left_w = (ui.available_width() - right_reserve).max(120.0);
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_max_width(left_w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        egui::RichText::new("Because You're Watching")
                            .color(theme::TEXT_MUTED)
                            .size(11.0),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&shelf.heading_titles)
                                .color(theme::TEXT_PRIMARY)
                                .strong()
                                .size(17.0),
                        )
                        .wrap(),
                    );
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if paint_see_all_link(ui).clicked() {
                    action = Some(DiscoverAction::OpenGenreDiscover {
                        category: shelf.category,
                        genre: primary_genre,
                    });
                }
                if shelf.is_loading {
                    ui.add_space(4.0);
                    ui.add(egui::Spinner::new().size(13.0));
                }
            });
        });

        ui.add_space(10.0);

        let filtered_items: Vec<&MediaItem> = shelf
            .items
            .iter()
            .filter(|i| {
                let item_is_anime = i.is_anime || i.category() == MediaCategory::Anime;
                item_is_anime == target_is_anime
                    && !status_index.is_completed(i.tmdb_id, &i.media_type, &i.imdb_id)
            })
            .collect();

        if filtered_items.is_empty() && shelf.is_loading {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(13.0));
                ui.label(
                    egui::RichText::new(if target_is_anime {
                        "Finding anime recommendations..."
                    } else {
                        "Finding recommendations..."
                    })
                    .color(theme::TEXT_MUTED)
                    .size(12.0),
                );
            });
        } else if filtered_items.is_empty() {
            ui.label(
                egui::RichText::new(if target_is_anime {
                    "No anime recommendations found right now."
                } else {
                    "No recommendations found right now."
                })
                .color(theme::TEXT_MUTED)
                .size(12.0),
            );
        } else {
            // Taller, expanded 2:3 vertical portrait poster cards (118dp x 177dp)
            let gap = 12.0;
            let card_w = 118.0;

            egui::ScrollArea::horizontal()
                .id_salt(("because_watching_shelf", format!("{:?}", shelf.category)))
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for item in filtered_items {
                            let lib_status = status_index.status_for(
                                item.tmdb_id,
                                &item.media_type,
                                &item.imdb_id,
                            );
                            if let Some(clicked_item) = poster_card::render_shelf_poster_card(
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
                                action = Some(DiscoverAction::OpenDetails(clicked_item));
                            }
                        }
                    });
                });
        }
        ui.add_space(theme::SECTION_SPACING);
    }

    // 5. "Trending & Popular" Section Header + "See All ->" Link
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
    ui.add_space(10.0);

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
        // Matching taller 2:3 vertical portrait poster cards (118dp x 177dp)
        let gap = 12.0;
        let card_w = 118.0;

        egui::ScrollArea::horizontal()
            .id_salt("trending_popular_shelf")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for item in visible_items.iter().take(20) {
                        let lib_status = status_index.status_for(
                            item.tmdb_id,
                            &item.media_type,
                            &item.imdb_id,
                        );
                        if let Some(clicked_item) = poster_card::render_shelf_poster_card(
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
                            action = Some(DiscoverAction::OpenDetails(clicked_item));
                        }
                    }
                });
            });
    }

    ui.add_space(theme::SECTION_SPACING * 0.5);
    action
}

fn paint_genre_chip(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let font = egui::FontId::proportional(12.5);
    let fg = if active {
        theme::PRIMARY
    } else {
        theme::TEXT_MUTED
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let width = (galley.size().x + 28.0).max(52.0);
    let height = theme::CHIP_HEIGHT;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());

    let painter = ui.painter();
    let rounding = CornerRadius::same(18);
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

const HERO_PAD_X: f32 = 14.0;
const HERO_PAD_TOP: f32 = 10.0;
const HERO_ROW1_H: f32 = 18.0;
const HERO_GAP_1_2: f32 = 4.0;
const HERO_GAP_2_3: f32 = 8.0;
const HERO_PAD_BOTTOM: f32 = 12.0;
const HERO_BTN_DIAMETER: f32 = 36.0;
const HERO_CROP_Y_BIAS: f32 = 0.15;

/// Strictly fixed landscape hero image height across ALL titles (never shifts between slides).
pub(crate) fn hero_fixed_image_height(avail_w: f32) -> f32 {
    (avail_w / 1.85).round().clamp(190.0, 210.0)
}

/// Compute strictly fixed `(img_h, footer_h)` for the Option B minimal landscape hero card.
pub(crate) fn hero_panel_heights(avail_w: f32, title_line_h: f32, btn_diameter: f32) -> (f32, f32) {
    let img_h = hero_fixed_image_height(avail_w);
    let row2_h = title_line_h.ceil().max(20.0);
    let controls_h = btn_diameter.max(36.0);
    let footer_h = (HERO_PAD_TOP
        + HERO_ROW1_H
        + HERO_GAP_1_2
        + row2_h
        + HERO_GAP_2_3
        + controls_h
        + HERO_PAD_BOTTOM)
        .ceil();
    (img_h, footer_h)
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
    let mut consumed_click = false;
    let avail_w = ui.available_width();
    let radius: u8 = 14;
    let card_rounding = CornerRadius::same(radius);
    let img_rounding = CornerRadius {
        nw: radius,
        ne: radius,
        sw: 0,
        se: 0,
    };
    let footer_rounding = CornerRadius {
        nw: 0,
        ne: 0,
        sw: radius,
        se: radius,
    };

    let bg_url = if !item.backdrop_path.is_empty() {
        &item.backdrop_path
    } else {
        &item.poster_path
    };
    let tex_opt = image_cache.get_or_request_sized(bg_url, rt, client, tx, ui.ctx());

    let title_font = egui::FontId::proportional(16.5);
    let title_line_h = ui
        .painter()
        .layout_no_wrap("Ag".to_string(), title_font.clone(), theme::TEXT_PRIMARY)
        .size()
        .y;
    let (img_h, footer_h) = hero_panel_heights(avail_w, title_line_h, HERO_BTN_DIAMETER);
    let card_h = img_h + footer_h;

    let (card_rect, hero_resp) =
        ui.allocate_exact_size(Vec2::new(avail_w, card_h), Sense::click_and_drag());

    // Pointer swipe navigation across either zone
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

    // Card background fill
    ui.painter()
        .rect_filled(card_rect, card_rounding, theme::BG_CARD);

    // --- Top Zone: Fixed Full-Bleed Top-Weighted Smart Crop (zero letterboxing/borders) ---
    let img_rect = Rect::from_min_size(card_rect.min, Vec2::new(avail_w, img_h));
    if let Some((tex_id, tex_size)) = tex_opt {
        theme::paint_rounded_image_aspect_fill_aligned(
            ui,
            img_rect,
            img_rounding,
            tex_id,
            tex_size,
            HERO_CROP_Y_BIAS,
        );
    } else {
        theme::paint_placeholder_gradient(ui.painter(), img_rect, img_rounding);
    }

    // --- Bottom Zone: Compact Dark Info Panel ---
    let footer_rect = Rect::from_min_size(
        Pos2::new(card_rect.min.x, img_rect.max.y),
        Vec2::new(avail_w, footer_h),
    );
    ui.painter()
        .rect_filled(footer_rect, footer_rounding, theme::BG_CARD);

    // Subtle 1px seam divider separating artwork from the dark info panel
    ui.painter().line_segment(
        [
            Pos2::new(card_rect.min.x, img_rect.max.y),
            Pos2::new(card_rect.max.x, img_rect.max.y),
        ],
        Stroke::new(1.0, theme::BORDER_SUBTLE),
    );

    let inner_left = footer_rect.min.x + HERO_PAD_X;
    let inner_right = footer_rect.max.x - HERO_PAD_X;
    let inner_w = (inner_right - inner_left).max(100.0);

    // Row 1: Eyebrow metadata row (gold `#N TRENDING` pill + inline metadata)
    let row1_top = footer_rect.min.y + HERO_PAD_TOP;
    let row1_rect = Rect::from_min_size(
        Pos2::new(inner_left, row1_top),
        Vec2::new(inner_w, HERO_ROW1_H),
    );
    let mut row1_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row1_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row1_ui.spacing_mut().item_spacing.x = 3.0;
    let cat = item.category();
    let rating = item.display_rating();
    let year = if item.release_year.is_empty() {
        "-".to_string()
    } else {
        item.release_year.clone()
    };
    egui::Frame::NONE
        .fill(theme::PRIMARY)
        .corner_radius(CornerRadius::same(255))
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(&mut row1_ui, |ui| {
            ui.label(
                egui::RichText::new(format!("#{rank} TRENDING"))
                    .color(theme::PRIMARY_TEXT)
                    .strong()
                    .size(9.5),
            );
        });
    row1_ui.add_space(2.0);
    theme::paint_dot_separator(&mut row1_ui, theme::TEXT_MUTED);
    row1_ui.label(
        egui::RichText::new(cat.badge_label().to_uppercase())
            .color(theme::TEXT_MUTED)
            .strong()
            .size(10.5),
    );
    theme::paint_dot_separator(&mut row1_ui, theme::TEXT_MUTED);
    row1_ui.label(
        egui::RichText::new(&year)
            .color(theme::TEXT_MUTED)
            .strong()
            .size(10.5),
    );
    if rating > 0.0 {
        theme::paint_dot_separator(&mut row1_ui, theme::TEXT_MUTED);
        let (star_rect, _) = row1_ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
        theme::paint_star_icon(row1_ui.painter(), star_rect, theme::GOLD_RATING);
        row1_ui.label(
            egui::RichText::new(format!("{rating:.1} IMDb"))
                .color(theme::GOLD_RATING)
                .strong()
                .size(10.5),
        );
    }

    // Row 2: Title (bold #F8FAFC, 16.5sp, strictly 1 line with clean ellipsis truncation)
    let row2_h = title_line_h.ceil().max(20.0);
    let row2_top = row1_rect.max.y + HERO_GAP_1_2;
    let mut title_job = egui::text::LayoutJob::simple(
        item.title.clone(),
        title_font,
        theme::TEXT_PRIMARY,
        inner_w,
    );
    title_job.wrap = egui::text::TextWrapping::truncate_at_width(inner_w);
    let title_galley = ui.painter().layout_job(title_job);
    let title_pos = Pos2::new(
        inner_left,
        row2_top + (row2_h - title_galley.size().y) * 0.5,
    );
    ui.painter()
        .galley(title_pos, title_galley.clone(), theme::TEXT_PRIMARY);
    ui.painter().galley(
        Pos2::new(title_pos.x + 0.5, title_pos.y),
        title_galley,
        theme::TEXT_PRIMARY,
    );

    // Row 3: Circular Icon Buttons (left, 36dp) + Carousel Dots (right)
    let controls_h = HERO_BTN_DIAMETER.max(36.0);
    let row3_top = row2_top + row2_h + HERO_GAP_2_3;
    let row3_cy = row3_top + controls_h * 0.5;
    let circle_r = HERO_BTN_DIAMETER * 0.5;
    let hit_size = Vec2::splat(40.0);

    // A1. View Details circular gold `(i)` button
    let info_center = Pos2::new(inner_left + circle_r, row3_cy);
    let info_hit = Rect::from_center_size(info_center, hit_size);
    let info_resp = ui
        .interact(info_hit, ui.scope_id().with("hero_info_btn"), Sense::click())
        .on_hover_text("View Details");
    let info_bg = if info_resp.hovered() {
        theme::PRIMARY_HOVER
    } else {
        theme::PRIMARY
    };
    ui.painter().circle_filled(info_center, circle_r, info_bg);
    ui.painter().circle_stroke(
        info_center,
        circle_r,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(245, 196, 81, 140)),
    );
    theme::paint_info_circle_icon(
        ui.painter(),
        Rect::from_center_size(info_center, Vec2::splat(18.0)),
        theme::PRIMARY_TEXT,
    );
    if info_resp.clicked() {
        consumed_click = true;
        action = Some(DiscoverAction::OpenDetails(item.clone()));
    }

    // A2. Add to Library / Status circular button (8dp visual gap)
    let add_center = Pos2::new(info_center.x + HERO_BTN_DIAMETER + 8.0, row3_cy);
    let add_hit = Rect::from_center_size(add_center, hit_size);
    let current = status_index.status_for(item.tmdb_id, &item.media_type, &item.imdb_id);
    let add_resp = ui.interact(add_hit, ui.scope_id().with("hero_add_btn"), Sense::click());
    let add_bg = if add_resp.hovered() {
        Color32::from_rgba_unmultiplied(26, 31, 44, 225)
    } else {
        Color32::from_rgba_unmultiplied(14, 17, 24, 195)
    };
    if let Some(st) = current {
        let (_s_bg, s_border, s_fg) = theme::status_pill_colors(st);
        ui.painter().circle_filled(add_center, circle_r, add_bg);
        ui.painter()
            .circle_stroke(add_center, circle_r, Stroke::new(1.2, s_border));
        theme::paint_check_icon(
            ui.painter(),
            Rect::from_center_size(add_center, Vec2::splat(16.0)),
            s_fg,
        );
        if add_resp.on_hover_text(st.as_str()).clicked() {
            consumed_click = true;
            action = Some(DiscoverAction::OpenStatusSheet(item.clone()));
        }
    } else {
        ui.painter().circle_filled(add_center, circle_r, add_bg);
        ui.painter().circle_stroke(
            add_center,
            circle_r,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(232, 176, 75, 110)),
        );
        theme::paint_clock_plus_icon(
            ui.painter(),
            Rect::from_center_size(add_center, Vec2::splat(18.5)),
            Color32::from_rgb(240, 220, 176),
        );
        if add_resp.on_hover_text("Add to Library").clicked() {
            consumed_click = true;
            action = Some(DiscoverAction::QuickAddWatchLater(item.clone()));
        }
    }

    // B. Right-aligned carousel indicator dots vertically centered on `row3_cy`
    if total_heroes > 1 {
        let dot_gap = 6.0;
        let active_w = 16.0;
        let inactive_w = 4.5;
        let dot_h = 4.5;
        let total_w = active_w
            + (total_heroes.saturating_sub(1) as f32) * inactive_w
            + (total_heroes.saturating_sub(1) as f32) * dot_gap;
        let mut x = inner_right - total_w;
        for i in 0..total_heroes {
            let active = i == state.hero_index;
            let w = if active { active_w } else { inactive_w };
            let dot_rect = Rect::from_min_size(
                Pos2::new(x, row3_cy - dot_h * 0.5),
                Vec2::new(w, dot_h),
            );
            let hit_rect = dot_rect.expand2(Vec2::new(4.0, 10.0));
            let dot_resp = ui.interact(
                hit_rect,
                ui.scope_id().with(("hero_dot", i)),
                Sense::click(),
            );
            let color = if active {
                theme::PRIMARY
            } else {
                Color32::from_rgba_unmultiplied(203, 213, 225, 105)
            };
            ui.painter()
                .rect_filled(dot_rect, CornerRadius::same(255), color);
            if dot_resp.clicked() {
                state.hero_index = i;
                consumed_click = true;
                action = None;
            }
            x += w + dot_gap;
        }
    }

    // Outer card border drawn last on top of both zones
    ui.painter().rect_stroke(
        card_rect,
        card_rounding,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    if hero_resp.clicked() && !consumed_click && action.is_none() {
        action = Some(DiscoverAction::OpenDetails(item.clone()));
    }

    action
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hero_fixed_image_height_is_clamped_minimal_landscape() {
        let (img_h, footer_h) = hero_panel_heights(380.0, 20.0, HERO_BTN_DIAMETER);
        assert_eq!(img_h, 205.0);
        assert!(img_h >= 190.0 && img_h <= 210.0);
        let controls_bottom =
            HERO_PAD_TOP + HERO_ROW1_H + HERO_GAP_1_2 + 20.0 + HERO_GAP_2_3 + HERO_BTN_DIAMETER;
        assert!(
            footer_h - controls_bottom >= HERO_PAD_BOTTOM,
            "bottom clearance must be >= {HERO_PAD_BOTTOM}, got {}",
            footer_h - controls_bottom
        );

        assert_eq!(hero_fixed_image_height(320.0), 190.0);
        assert_eq!(hero_fixed_image_height(640.0), 210.0);
    }
}
