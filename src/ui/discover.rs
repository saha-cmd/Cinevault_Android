use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2, epaint};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{
    AppEvent, LibraryEntry, MediaCategory, MediaGenre, MediaItem, format_duration_seconds,
};
use crate::ui::details_view::{HeroBackdropMode, classify_hero_backdrop_mode};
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

const HERO_AUTO_ADVANCE_INTERVAL: Duration = Duration::from_secs(5);
const HERO_SLIDE_DURATION: Duration = Duration::from_millis(360);
const HERO_SLIDE_GAP: f32 = 12.0;
const HERO_SWIPE_THRESHOLD: f32 = 40.0;
const HERO_STALE_FRAME_RESET: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy)]
pub struct HeroSlideTransition {
    pub from_index: usize,
    pub to_index: usize,
    /// `+1.0` = slide forward (current exits left, next enters from right)
    /// `-1.0` = slide backward (current exits right, prev enters from left)
    pub direction: f32,
    /// Normalized start progress in `0.0..1.0` (non-zero when continuing a manual drag release)
    pub start_t: f32,
    pub started_at: Instant,
}

fn ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(3)
}

fn next_hero_index(current: usize, total: usize, step: isize) -> usize {
    if total == 0 {
        return 0;
    }
    ((current as isize) + step).rem_euclid(total as isize) as usize
}

fn hero_slide_offsets(stride: f32, eased_t: f32, direction: f32) -> (f32, f32) {
    (
        -direction * eased_t * stride,
        direction * (1.0 - eased_t) * stride,
    )
}

fn should_auto_advance(
    total: usize,
    is_dragging: bool,
    is_animating: bool,
    now: Instant,
    last_change: Instant,
    last_seen: Option<Instant>,
) -> (bool, bool) {
    if total <= 1 {
        return (false, false);
    }
    if last_seen.is_some_and(|prev| now.saturating_duration_since(prev) > HERO_STALE_FRAME_RESET) {
        return (false, true);
    }
    if is_dragging || is_animating {
        return (false, false);
    }
    if now.saturating_duration_since(last_change) >= HERO_AUTO_ADVANCE_INTERVAL {
        (true, false)
    } else {
        (false, false)
    }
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
    pub hero_transition: Option<HeroSlideTransition>,
    pub hero_is_dragging: bool,
    pub hero_drag_horizontal_lock: bool,
    pub hero_last_change_at: Option<Instant>,
    pub hero_last_seen_at: Option<Instant>,
    pub hero_last_scope: Option<(MediaCategory, MediaGenre)>,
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
            hero_transition: None,
            hero_is_dragging: false,
            hero_drag_horizontal_lock: false,
            hero_last_change_at: None,
            hero_last_seen_at: None,
            hero_last_scope: None,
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
    OpenDetails(MediaItem, Option<(Rect, f32)>),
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
        if let Some(hero_act) = render_hero_spotlight(
            ui,
            &hero_items,
            state,
            status_index,
            image_cache,
            rt,
            client,
            tx,
        ) {
            action = Some(hero_act);
        }
        let hero_bottom_gap = if !continue_watching.is_empty() {
            16.0
        } else {
            theme::SECTION_SPACING
        };
        ui.add_space(hero_bottom_gap);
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
        ui.add_space(8.0);

        egui::ScrollArea::horizontal()
            .id_salt("continue_watching_shelf")
            .auto_shrink([false, true])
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
        ui.add_space(16.0);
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
                            if let Some((clicked_item, poster_rect)) =
                                poster_card::render_shelf_poster_card(
                                    ui,
                                    item,
                                    card_w,
                                    lib_status,
                                    None,
                                    image_cache,
                                    rt,
                                    client,
                                    tx,
                                )
                            {
                                action = Some(DiscoverAction::OpenDetails(
                                    clicked_item,
                                    Some((poster_rect, 10.0)),
                                ));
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
                        if let Some((clicked_item, poster_rect)) =
                            poster_card::render_shelf_poster_card(
                                ui,
                                item,
                                card_w,
                                lib_status,
                                None,
                                image_cache,
                                rt,
                                client,
                                tx,
                            )
                        {
                            action = Some(DiscoverAction::OpenDetails(
                                clicked_item,
                                Some((poster_rect, 10.0)),
                            ));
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

/// Compute the active visible non-completed items matching Discover's hero/grid filter.
pub fn filter_visible_discover_items<'a>(
    state: &'a DiscoverState,
    status_index: &LibraryStatusIndex,
) -> Vec<&'a MediaItem> {
    state
        .items
        .iter()
        .filter(|item| !status_index.is_completed(item.tmdb_id, &item.media_type, &item.imdb_id))
        .filter(|item| {
            !state.exclude_anime_in_discover
                || (!item.is_anime && item.category() != MediaCategory::Anime)
        })
        .collect()
}

/// Strictly fixed widescreen 16:9 hero image height across ALL titles (never shifts between slides).
pub(crate) fn hero_fixed_image_height(avail_w: f32) -> f32 {
    (avail_w * 9.0 / 16.0).round().clamp(188.0, 224.0)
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

pub(crate) fn hero_artwork_url(item: &MediaItem) -> &str {
    if let Some(clean) = item
        .hero_backdrop_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return clean;
    }
    let backdrop = item.backdrop_path.trim();
    let poster = item.poster_path.trim();
    if !backdrop.is_empty() && backdrop != poster {
        backdrop
    } else {
        poster
    }
}

fn paint_hero_vertical_alpha_strip(painter: &egui::Painter, rect: Rect, top_a: u8, bot_a: u8) {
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

fn paint_hero_bottom_fade(painter: &egui::Painter, rect: Rect, target_rgb: Color32) {
    if rect.height() <= 0.0 || rect.width() <= 0.0 {
        return;
    }
    let stops: &[(f32, u8)] = &[(0.70, 0), (0.82, 90), (0.93, 215), (1.00, 255)];
    let mut mesh = epaint::Mesh::default();
    for &(t, a) in stops {
        let y = rect.min.y + rect.height() * t;
        let c = Color32::from_rgba_unmultiplied(target_rgb.r(), target_rgb.g(), target_rgb.b(), a);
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

#[allow(clippy::too_many_arguments)]
fn render_hero_spotlight(
    ui: &mut egui::Ui,
    hero_items: &[&MediaItem],
    state: &mut DiscoverState,
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<DiscoverAction> {
    let total_heroes = hero_items.len();
    if total_heroes == 0 {
        return None;
    }

    let now = Instant::now();
    let scope = (state.selected_category, state.selected_genre);
    if state.hero_last_scope != Some(scope) || state.hero_index >= total_heroes {
        state.hero_last_scope = Some(scope);
        state.hero_index = 0;
        state.hero_transition = None;
        state.hero_drag_accum = 0.0;
        state.hero_is_dragging = false;
        state.hero_drag_horizontal_lock = false;
        state.hero_last_change_at = Some(now);
    }
    if let Some(tr) = state.hero_transition
        && (tr.from_index >= total_heroes || tr.to_index >= total_heroes)
    {
        state.hero_transition = None;
    }

    // Pre-warm the upcoming slide's image (plus ambient blur fallback if poster-only)
    if total_heroes > 1 {
        let next_idx = next_hero_index(state.hero_index, total_heroes, 1);
        let next_item = hero_items[next_idx];
        let next_url = hero_artwork_url(next_item);
        let _ = image_cache.get_or_request_sized(next_url, rt, client, tx, ui.ctx());
        if next_item.hero_backdrop_url.is_none()
            && (next_item.backdrop_path.trim().is_empty()
                || next_item.backdrop_path.trim() == next_item.poster_path.trim())
        {
            let _ = image_cache.get_or_request_blurred(next_url, rt, client, tx, ui.ctx());
        }
    }

    let mut action = None;
    let mut consumed_click = false;
    let avail_w = ui.available_width();
    let radius: u8 = 14;
    let card_rounding = CornerRadius::same(radius);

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
    let stride = card_rect.width() + HERO_SLIDE_GAP;

    // Interactive horizontal swipe (vertical-scroll safe)
    if total_heroes > 1 {
        if hero_resp.drag_started() {
            state.hero_transition = None;
            state.hero_is_dragging = true;
            state.hero_drag_horizontal_lock = false;
            state.hero_drag_accum = 0.0;
        }
        if hero_resp.dragged() && state.hero_is_dragging {
            let delta = hero_resp.drag_delta();
            if !state.hero_drag_horizontal_lock && delta.x.abs() > delta.y.abs() * 1.1 {
                state.hero_drag_horizontal_lock = true;
            }
            if state.hero_drag_horizontal_lock {
                state.hero_drag_accum = (state.hero_drag_accum + delta.x).clamp(-stride, stride);
                state.hero_last_change_at = Some(now);
            }
        }
        if hero_resp.drag_stopped() {
            if state.hero_drag_horizontal_lock {
                consumed_click = true;
                let from = state.hero_index;
                if state.hero_drag_accum <= -HERO_SWIPE_THRESHOLD {
                    let to = next_hero_index(from, total_heroes, 1);
                    let start_t = (-state.hero_drag_accum / stride).clamp(0.0, 0.95);
                    state.hero_index = to;
                    state.hero_transition = Some(HeroSlideTransition {
                        from_index: from,
                        to_index: to,
                        direction: 1.0,
                        start_t,
                        started_at: now,
                    });
                    state.hero_last_change_at = Some(now);
                } else if state.hero_drag_accum >= HERO_SWIPE_THRESHOLD {
                    let to = next_hero_index(from, total_heroes, -1);
                    let start_t = (state.hero_drag_accum / stride).clamp(0.0, 0.95);
                    state.hero_index = to;
                    state.hero_transition = Some(HeroSlideTransition {
                        from_index: from,
                        to_index: to,
                        direction: -1.0,
                        start_t,
                        started_at: now,
                    });
                    state.hero_last_change_at = Some(now);
                } else if state.hero_drag_accum.abs() > 0.5 {
                    let dir = if state.hero_drag_accum >= 0.0 {
                        1.0
                    } else {
                        -1.0
                    };
                    let start_t = (state.hero_drag_accum.abs() / stride).clamp(0.0, 0.95);
                    state.hero_transition = Some(HeroSlideTransition {
                        from_index: from,
                        to_index: from,
                        direction: dir,
                        start_t,
                        started_at: now,
                    });
                    state.hero_last_change_at = Some(now);
                }
            }
            state.hero_is_dragging = false;
            state.hero_drag_horizontal_lock = false;
            state.hero_drag_accum = 0.0;
        }
    }

    // 5-second automatic advance timer with stale-frame guard
    let last_change = state.hero_last_change_at.unwrap_or(now);
    if state.hero_last_change_at.is_none() {
        state.hero_last_change_at = Some(now);
    }
    let (trigger_advance, reset_timer_stale) = should_auto_advance(
        total_heroes,
        state.hero_is_dragging && state.hero_drag_horizontal_lock,
        state.hero_transition.is_some(),
        now,
        last_change,
        state.hero_last_seen_at,
    );
    if reset_timer_stale {
        state.hero_last_change_at = Some(now);
    } else if trigger_advance {
        let from = state.hero_index;
        let to = next_hero_index(from, total_heroes, 1);
        state.hero_index = to;
        state.hero_transition = Some(HeroSlideTransition {
            from_index: from,
            to_index: to,
            direction: 1.0,
            start_t: 0.0,
            started_at: now,
        });
        state.hero_last_change_at = Some(now);
    }
    state.hero_last_seen_at = Some(now);

    // Clip horizontally to the viewport/panel edge while strictly clipping top/bottom to hero row
    let viewport_clip = Rect::from_min_max(
        Pos2::new(ui.clip_rect().min.x, card_rect.min.y - 1.0),
        Pos2::new(ui.clip_rect().max.x, card_rect.max.y + 1.0),
    );
    let mut slide_ui = ui.new_child(egui::UiBuilder::new().max_rect(viewport_clip));
    slide_ui.set_clip_rect(viewport_clip);

    let mut is_animating_or_dragging = false;
    if let Some(tr) = state.hero_transition {
        is_animating_or_dragging = true;
        let frac = (now.saturating_duration_since(tr.started_at).as_secs_f32()
            / HERO_SLIDE_DURATION.as_secs_f32())
        .clamp(0.0, 1.0);
        let raw_t = tr.start_t + (1.0 - tr.start_t) * frac;
        let eased = ease_out_cubic(raw_t);

        if tr.from_index == tr.to_index {
            // Smooth snap-back toward resting position
            let cur_dx = tr.direction * tr.start_t * (1.0 - eased) * stride;
            let neighbor_step = if tr.direction > 0.0 { -1 } else { 1 };
            let neighbor_idx = next_hero_index(tr.from_index, total_heroes, neighbor_step);
            let neighbor_dx = cur_dx - tr.direction * stride;
            let _ = render_hero_slide_card(
                &mut slide_ui,
                card_rect.translate(Vec2::new(cur_dx, 0.0)),
                img_h,
                footer_h,
                radius,
                &title_font,
                title_line_h,
                hero_items[tr.from_index],
                tr.from_index + 1,
                status_index,
                image_cache,
                rt,
                client,
                tx,
                false,
            );
            let _ = render_hero_slide_card(
                &mut slide_ui,
                card_rect.translate(Vec2::new(neighbor_dx, 0.0)),
                img_h,
                footer_h,
                radius,
                &title_font,
                title_line_h,
                hero_items[neighbor_idx],
                neighbor_idx + 1,
                status_index,
                image_cache,
                rt,
                client,
                tx,
                false,
            );
        } else {
            let (out_dx, in_dx) = hero_slide_offsets(stride, eased, tr.direction);
            let _ = render_hero_slide_card(
                &mut slide_ui,
                card_rect.translate(Vec2::new(out_dx, 0.0)),
                img_h,
                footer_h,
                radius,
                &title_font,
                title_line_h,
                hero_items[tr.from_index],
                tr.from_index + 1,
                status_index,
                image_cache,
                rt,
                client,
                tx,
                false,
            );
            let _ = render_hero_slide_card(
                &mut slide_ui,
                card_rect.translate(Vec2::new(in_dx, 0.0)),
                img_h,
                footer_h,
                radius,
                &title_font,
                title_line_h,
                hero_items[tr.to_index],
                tr.to_index + 1,
                status_index,
                image_cache,
                rt,
                client,
                tx,
                false,
            );
        }

        if raw_t >= 1.0 {
            state.hero_transition = None;
            state.hero_last_change_at = Some(now);
            ui.ctx().request_repaint_after(HERO_AUTO_ADVANCE_INTERVAL);
        } else {
            ui.ctx().request_repaint();
        }
    } else if state.hero_is_dragging
        && state.hero_drag_horizontal_lock
        && state.hero_drag_accum.abs() > 0.5
    {
        is_animating_or_dragging = true;
        let drag_x = state.hero_drag_accum;
        let (neighbor_idx, neighbor_dx) = if drag_x < 0.0 {
            (
                next_hero_index(state.hero_index, total_heroes, 1),
                drag_x + stride,
            )
        } else {
            (
                next_hero_index(state.hero_index, total_heroes, -1),
                drag_x - stride,
            )
        };
        let _ = render_hero_slide_card(
            &mut slide_ui,
            card_rect.translate(Vec2::new(drag_x, 0.0)),
            img_h,
            footer_h,
            radius,
            &title_font,
            title_line_h,
            hero_items[state.hero_index],
            state.hero_index + 1,
            status_index,
            image_cache,
            rt,
            client,
            tx,
            false,
        );
        let _ = render_hero_slide_card(
            &mut slide_ui,
            card_rect.translate(Vec2::new(neighbor_dx, 0.0)),
            img_h,
            footer_h,
            radius,
            &title_font,
            title_line_h,
            hero_items[neighbor_idx],
            neighbor_idx + 1,
            status_index,
            image_cache,
            rt,
            client,
            tx,
            false,
        );
        ui.ctx().request_repaint();
    } else {
        let active_item = hero_items[state.hero_index];
        let (slide_act, slide_consumed) = render_hero_slide_card(
            ui,
            card_rect,
            img_h,
            footer_h,
            radius,
            &title_font,
            title_line_h,
            active_item,
            state.hero_index + 1,
            status_index,
            image_cache,
            rt,
            client,
            tx,
            true,
        );
        if slide_consumed {
            consumed_click = true;
        }
        if slide_act.is_some() {
            action = slide_act;
        }
        if total_heroes > 1 {
            let elapsed = now.saturating_duration_since(state.hero_last_change_at.unwrap_or(now));
            if elapsed < HERO_AUTO_ADVANCE_INTERVAL {
                ui.ctx()
                    .request_repaint_after(HERO_AUTO_ADVANCE_INTERVAL - elapsed);
            }
        }
    }

    // Stationary Carousel Indicator Dots (drawn last, anchored on top of card_rect)
    if total_heroes > 1 {
        let row2_h = title_line_h.ceil().max(20.0);
        let controls_h = HERO_BTN_DIAMETER.max(36.0);
        let row3_top = card_rect.min.y + img_h + HERO_PAD_TOP + HERO_ROW1_H + HERO_GAP_1_2 + row2_h + HERO_GAP_2_3;
        let row3_cy = row3_top + controls_h * 0.5;
        let inner_right = card_rect.max.x - HERO_PAD_X;
        let dot_gap = 6.0;
        let active_w = 16.0;
        let inactive_w = 4.5;
        let dot_h = 4.5;
        let total_w = active_w
            + (total_heroes.saturating_sub(1) as f32) * inactive_w
            + (total_heroes.saturating_sub(1) as f32) * dot_gap;
        let dots_left = inner_right - total_w;

        if is_animating_or_dragging {
            let backing = Rect::from_min_max(
                Pos2::new(dots_left - 8.0, row3_cy - 10.0),
                Pos2::new(inner_right + 8.0, row3_cy + 10.0),
            );
            ui.painter()
                .rect_filled(backing, CornerRadius::same(255), Color32::from_rgba_unmultiplied(18, 21, 29, 220));
        }

        let mut x = dots_left;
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
            if dot_resp.clicked() && i != state.hero_index {
                let from = state.hero_index;
                let dir = if i > from { 1.0 } else { -1.0 };
                state.hero_index = i;
                state.hero_transition = Some(HeroSlideTransition {
                    from_index: from,
                    to_index: i,
                    direction: dir,
                    start_t: 0.0,
                    started_at: now,
                });
                state.hero_last_change_at = Some(now);
                consumed_click = true;
                action = None;
                ui.ctx().request_repaint();
            } else if dot_resp.clicked() {
                consumed_click = true;
                action = None;
            }
            x += w + dot_gap;
        }
    }

    // Keep resting border crisp on top when stationary
    if !is_animating_or_dragging {
        ui.painter().rect_stroke(
            card_rect,
            card_rounding,
            Stroke::new(1.0, theme::BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );
    }

    if !is_animating_or_dragging && hero_resp.clicked() && !consumed_click && action.is_none() {
        action = Some(DiscoverAction::OpenDetails(
            hero_items[state.hero_index].clone(),
            Some((card_rect, f32::from(radius))),
        ));
    }

    action
}

#[allow(clippy::too_many_arguments)]
fn render_hero_slide_card(
    ui: &mut egui::Ui,
    card_rect: Rect,
    img_h: f32,
    footer_h: f32,
    radius: u8,
    title_font: &egui::FontId,
    title_line_h: f32,
    item: &MediaItem,
    rank: usize,
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
    interactive: bool,
) -> (Option<DiscoverAction>, bool) {
    let mut action = None;
    let mut consumed_click = false;
    let avail_w = card_rect.width();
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

    let bg_url = hero_artwork_url(item);
    let tex_opt = image_cache.get_or_request_sized(bg_url, rt, client, tx, ui.ctx());
    let is_poster_only = !item.poster_path.trim().is_empty()
        && bg_url == item.poster_path.trim();

    // Card background fill
    ui.painter()
        .rect_filled(card_rect, card_rounding, theme::BG_CARD);

    // --- Top Zone: Clip-Safe 3-Mode 16:9 Artwork Stage + Smooth Bottom Fade Melt ---
    let img_rect = Rect::from_min_size(card_rect.min, Vec2::new(avail_w, img_h));
    let img_clip = img_rect.intersect(ui.clip_rect());
    let mut img_ui = ui.new_child(egui::UiBuilder::new().max_rect(img_rect));
    img_ui.set_clip_rect(img_clip);

    if let Some((tex_id, tex_size)) = tex_opt {
        let mode = if is_poster_only {
            HeroBackdropMode::PortraitAmbientBlur
        } else {
            classify_hero_backdrop_mode(tex_size)
        };
        match mode {
            HeroBackdropMode::LandscapeFill => {
                let ratio = (tex_size.x / tex_size.y.max(1.0)).max(0.01);
                let align_y = if (1.65..=1.90).contains(&ratio) {
                    0.5
                } else {
                    0.32
                };
                theme::paint_rounded_image_aspect_fill_aligned(
                    &img_ui,
                    img_rect,
                    img_rounding,
                    tex_id,
                    tex_size,
                    align_y,
                );
            }
            HeroBackdropMode::PanoramicFitWithAmbient => {
                if let Some((btex, bsize)) =
                    image_cache.get_or_request_blurred(bg_url, rt, client, tx, ui.ctx())
                {
                    theme::paint_rounded_image_aspect_fill_aligned(
                        &img_ui,
                        img_rect,
                        img_rounding,
                        btex,
                        bsize,
                        0.5,
                    );
                    img_ui.painter().rect_filled(
                        img_rect,
                        img_rounding,
                        Color32::from_rgba_unmultiplied(8, 10, 15, 115),
                    );
                } else {
                    theme::paint_placeholder_gradient(img_ui.painter(), img_rect, img_rounding);
                }
                let ratio = (tex_size.x / tex_size.y.max(1.0)).max(0.01);
                let fit_w = img_rect.width();
                let fit_h = (fit_w / ratio).clamp(72.0, img_h * 0.88);
                let fit_cy = img_rect.min.y + img_h * 0.42;
                let fit_min_y = (fit_cy - fit_h * 0.5)
                    .clamp(img_rect.min.y, (img_rect.max.y - fit_h).max(img_rect.min.y));
                let fit_rect = Rect::from_min_size(
                    Pos2::new(img_rect.min.x, fit_min_y),
                    Vec2::new(fit_w, fit_h),
                );
                img_ui.painter().image(
                    tex_id,
                    fit_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                let fade_h = (fit_h * 0.22).clamp(10.0, 24.0);
                paint_hero_vertical_alpha_strip(
                    img_ui.painter(),
                    Rect::from_min_size(fit_rect.min, Vec2::new(fit_w, fade_h)),
                    160,
                    0,
                );
                paint_hero_vertical_alpha_strip(
                    img_ui.painter(),
                    Rect::from_min_size(
                        Pos2::new(fit_rect.min.x, fit_rect.max.y - fade_h),
                        Vec2::new(fit_w, fade_h),
                    ),
                    0,
                    175,
                );
            }
            HeroBackdropMode::PortraitAmbientBlur => {
                if let Some((btex, bsize)) =
                    image_cache.get_or_request_blurred(bg_url, rt, client, tx, ui.ctx())
                {
                    theme::paint_rounded_image_aspect_fill_aligned(
                        &img_ui,
                        img_rect,
                        img_rounding,
                        btex,
                        bsize,
                        0.35,
                    );
                    img_ui.painter().rect_filled(
                        img_rect,
                        img_rounding,
                        Color32::from_rgba_unmultiplied(8, 10, 15, 95),
                    );
                } else {
                    theme::paint_placeholder_gradient(img_ui.painter(), img_rect, img_rounding);
                }
                // Centered complete 2:3 mini poster so portrait-only items never get sliced sideways
                let mini_h = (img_h - 32.0).round().clamp(112.0, 166.0);
                let mini_w = (mini_h * 2.0 / 3.0).round();
                let mini_cy = img_rect.min.y + (img_h * 0.47).round();
                let mini_rect = Rect::from_center_size(
                    Pos2::new(img_rect.center().x, mini_cy),
                    Vec2::new(mini_w, mini_h),
                );
                let mini_rounding = CornerRadius::same(8);
                let shadow_rect = Rect::from_min_max(
                    Pos2::new(mini_rect.min.x - 1.0, mini_rect.min.y + 3.0),
                    Pos2::new(mini_rect.max.x + 1.0, mini_rect.max.y + 5.0),
                );
                img_ui.painter().rect_filled(
                    shadow_rect,
                    mini_rounding,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 120),
                );
                theme::paint_rounded_image_aspect_fill(
                    &img_ui,
                    mini_rect,
                    mini_rounding,
                    tex_id,
                    tex_size,
                );
                img_ui.painter().rect_stroke(
                    mini_rect,
                    mini_rounding,
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 38)),
                    egui::StrokeKind::Inside,
                );
            }
        }
    } else {
        theme::paint_placeholder_gradient(img_ui.painter(), img_rect, img_rounding);
    }

    // Smooth multi-stop melt from artwork into footer BG_CARD (no harsh 1px divider line)
    paint_hero_bottom_fade(img_ui.painter(), img_rect, theme::BG_CARD);

    // --- Bottom Zone: Compact Dark Info Panel ---
    let footer_rect = Rect::from_min_size(
        Pos2::new(card_rect.min.x, img_rect.max.y),
        Vec2::new(avail_w, footer_h),
    );
    ui.painter()
        .rect_filled(footer_rect, footer_rounding, theme::BG_CARD);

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
        title_font.clone(),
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

    // Row 3: Circular Icon Buttons (left, 36dp)
    let controls_h = HERO_BTN_DIAMETER.max(36.0);
    let row3_top = row2_top + row2_h + HERO_GAP_2_3;
    let row3_cy = row3_top + controls_h * 0.5;
    let circle_r = HERO_BTN_DIAMETER * 0.5;
    let hit_size = Vec2::splat(40.0);

    // A1. View Details circular gold `(i)` button
    let info_center = Pos2::new(inner_left + circle_r, row3_cy);
    let info_hovered = if interactive {
        let info_hit = Rect::from_center_size(info_center, hit_size);
        let info_resp = ui
            .interact(info_hit, ui.scope_id().with("hero_info_btn"), Sense::click())
            .on_hover_text("View Details");
        if info_resp.clicked() {
            consumed_click = true;
            action = Some(DiscoverAction::OpenDetails(
                item.clone(),
                Some((card_rect, f32::from(radius))),
            ));
        }
        info_resp.hovered()
    } else {
        false
    };
    let info_bg = if info_hovered {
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

    // A2. Add to Library / Status circular button (8dp visual gap)
    let add_center = Pos2::new(info_center.x + HERO_BTN_DIAMETER + 8.0, row3_cy);
    let current = status_index.status_for(item.tmdb_id, &item.media_type, &item.imdb_id);
    let add_resp_opt = if interactive {
        let add_hit = Rect::from_center_size(add_center, hit_size);
        Some(ui.interact(add_hit, ui.scope_id().with("hero_add_btn"), Sense::click()))
    } else {
        None
    };
    let add_hovered = add_resp_opt.as_ref().is_some_and(egui::Response::hovered);
    let add_bg = if add_hovered {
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
        if let Some(r) = add_resp_opt
            && r.on_hover_text(st.as_str()).clicked()
        {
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
        if let Some(r) = add_resp_opt
            && r.on_hover_text("Add to Library").clicked()
        {
            consumed_click = true;
            action = Some(DiscoverAction::QuickAddWatchLater(item.clone()));
        }
    }

    // Outer card border drawn last on top of both zones
    ui.painter().rect_stroke(
        card_rect,
        card_rounding,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    (action, consumed_click)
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
    let card_w: f32 = 276.0;
    let pad_x: f32 = 10.0;
    let pad_y: f32 = 10.0;
    let thumb_w: f32 = 48.0;
    let thumb_h: f32 = (thumb_w * 1.5).round(); // 72.0 (exact 2:3)
    let btn_diameter: f32 = 42.0;
    let bar_h: f32 = 4.5;
    let inner_gap: f32 = 10.0;

    let title_font = egui::FontId::proportional(13.0);
    let sub_font = egui::FontId::proportional(11.5);
    let title_line_h = ui
        .painter()
        .layout_no_wrap("Ag".to_string(), title_font.clone(), theme::TEXT_PRIMARY)
        .size()
        .y;
    let sub_line_h = ui
        .painter()
        .layout_no_wrap("Ag".to_string(), sub_font.clone(), theme::TEXT_MUTED)
        .size()
        .y;

    let paused_h = if entry.paused_at_seconds > 0 {
        19.0
    } else {
        0.0
    };
    let text_block_h = title_line_h + 3.0 + sub_line_h + paused_h + 7.0 + bar_h;
    let card_h = (thumb_h.max(btn_diameter).max(text_block_h) + pad_y * 2.0).ceil();

    let (card_rect, _) =
        ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::hover());
    let cy = card_rect.center().y;

    // Card background & border
    let card_rounding = CornerRadius::same(12);
    ui.painter()
        .rect_filled(card_rect, card_rounding, theme::BG_CARD);
    ui.painter().rect_stroke(
        card_rect,
        card_rounding,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    // Left: 2:3 Poster Thumbnail, vertically centered on `card_rect.center().y`
    let thumb_rect = Rect::from_min_size(
        Pos2::new(card_rect.min.x + pad_x, cy - thumb_h * 0.5),
        Vec2::new(thumb_w, thumb_h),
    );
    let thumb_resp = ui.interact(
        thumb_rect,
        ui.scope_id().with(("cw_thumb", entry.id, &entry.title)),
        Sense::click(),
    );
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
    } else {
        let thumb_painter = ui.painter_at(thumb_rect);
        theme::paint_placeholder_gradient(&thumb_painter, thumb_rect, CornerRadius::same(8));
    }
    if thumb_resp.clicked() {
        action = Some(DiscoverAction::OpenDetails(
            entry.to_media_item(),
            Some((thumb_rect, 8.0)),
        ));
    }

    // Right: Circular "+1 Ep" / "Done" button, vertically centered on `card_rect.center().y`
    let btn_r = btn_diameter * 0.5;
    let btn_center = Pos2::new(card_rect.max.x - pad_x - btn_r, cy);
    let btn_rect = Rect::from_center_size(btn_center, Vec2::splat(btn_diameter));
    let btn_resp = ui.interact(
        btn_rect,
        ui.scope_id().with(("cw_btn", entry.id, &entry.title)),
        Sense::click(),
    );
    let btn_fill = if btn_resp.hovered() {
        theme::PRIMARY_HOVER
    } else {
        theme::PRIMARY
    };
    ui.painter().circle_filled(btn_center, btn_r, btn_fill);
    ui.painter().circle_stroke(
        btn_center,
        btn_r,
        Stroke::new(1.0, theme::PRIMARY_HOVER),
    );
    let btn_label = if entry.is_episodic() { "+1 Ep" } else { "Done" };
    let btn_galley = ui.painter().layout_no_wrap(
        btn_label.to_string(),
        egui::FontId::proportional(11.0),
        theme::PRIMARY_TEXT,
    );
    let btn_text_pos = Pos2::new(
        btn_center.x - btn_galley.size().x * 0.5,
        btn_center.y - btn_galley.size().y * 0.5,
    );
    ui.painter()
        .galley(btn_text_pos, btn_galley.clone(), theme::PRIMARY_TEXT);
    ui.painter().galley(
        Pos2::new(btn_text_pos.x + 0.4, btn_text_pos.y),
        btn_galley,
        theme::PRIMARY_TEXT,
    );
    if btn_resp.clicked() {
        action = Some(DiscoverAction::IncrementEpisode(entry.clone()));
    }

    // Center: Title, Subtitle, optional Paused badge, and Progress bar (explicit top-down from center)
    let text_left = thumb_rect.max.x + inner_gap;
    let text_right = btn_rect.min.x - inner_gap;
    let text_w = (text_right - text_left).max(40.0);
    let mut y = cy - text_block_h * 0.5;

    // Row 1: Title (single line with clean ellipsis truncation)
    let mut title_job = egui::text::LayoutJob::simple(
        entry.title.clone(),
        title_font,
        theme::TEXT_PRIMARY,
        text_w,
    );
    title_job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
    let title_galley = ui.painter().layout_job(title_job);
    let title_rect = Rect::from_min_size(Pos2::new(text_left, y), Vec2::new(text_w, title_line_h));
    let title_resp = ui.interact(
        title_rect,
        ui.scope_id().with(("cw_title", entry.id, &entry.title)),
        Sense::click(),
    );
    ui.painter()
        .galley(Pos2::new(text_left, y), title_galley.clone(), theme::TEXT_PRIMARY);
    ui.painter().galley(
        Pos2::new(text_left + 0.4, y),
        title_galley,
        theme::TEXT_PRIMARY,
    );
    if title_resp.clicked() {
        action = Some(DiscoverAction::OpenDetails(
            entry.to_media_item(),
            Some((thumb_rect, 8.0)),
        ));
    }
    y += title_line_h + 3.0;

    // Row 2: Subtitle
    let ep_label = if entry.is_episodic() {
        format!("S{} - Ep {}", entry.current_season, entry.current_episode)
    } else {
        "Movie - Watching".to_string()
    };
    let sub_galley = ui.painter().layout_no_wrap(ep_label, sub_font, theme::TEXT_MUTED);
    ui.painter().galley(Pos2::new(text_left, y), sub_galley, theme::TEXT_MUTED);
    y += sub_line_h;

    // Optional Paused badge
    if entry.paused_at_seconds > 0 {
        y += 3.0;
        let paused_txt = format!(
            "Paused {}",
            format_duration_seconds(entry.paused_at_seconds)
        );
        let p_galley = ui.painter().layout_no_wrap(
            paused_txt,
            egui::FontId::proportional(10.0),
            theme::PAUSED_BLUE,
        );
        let p_rect = Rect::from_min_size(
            Pos2::new(text_left, y),
            Vec2::new((p_galley.size().x + 10.0).min(text_w), 16.0),
        );
        ui.painter()
            .rect_filled(p_rect, CornerRadius::same(4), theme::PAUSED_BG);
        ui.painter().galley(
            Pos2::new(
                p_rect.min.x + 5.0,
                p_rect.center().y - p_galley.size().y * 0.5,
            ),
            p_galley,
            theme::PAUSED_BLUE,
        );
        y += 16.0;
    }

    // Row 3: Progress bar
    y += 7.0;
    let bar_rect = Rect::from_min_size(Pos2::new(text_left, y), Vec2::new(text_w, bar_h));
    ui.painter()
        .rect_filled(bar_rect, CornerRadius::same(255), theme::BORDER_CARD);
    let fill_w = (bar_rect.width() * entry.progress_fraction()).max(6.0);
    let fill_rect = Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, bar_rect.height()));
    ui.painter()
        .rect_filled(fill_rect, CornerRadius::same(255), theme::INDIGO_PROGRESS);

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hero_fixed_image_height_is_clamped_minimal_landscape() {
        let (img_h, footer_h) = hero_panel_heights(384.0, 20.0, HERO_BTN_DIAMETER);
        assert!(
            (214.0..=218.0).contains(&img_h),
            "expected true 16:9 height 214..=218 for 384dp width, got {img_h}"
        );
        let controls_bottom =
            HERO_PAD_TOP + HERO_ROW1_H + HERO_GAP_1_2 + 20.0 + HERO_GAP_2_3 + HERO_BTN_DIAMETER;
        assert!(
            footer_h - controls_bottom >= HERO_PAD_BOTTOM,
            "bottom clearance must be >= {HERO_PAD_BOTTOM}, got {}",
            footer_h - controls_bottom
        );

        assert_eq!(hero_fixed_image_height(320.0), 188.0);
        assert_eq!(hero_fixed_image_height(640.0), 224.0);
    }

    #[test]
    fn hero_artwork_url_prefers_clean_backdrop_over_raw_backdrop_and_poster() {
        let mut item = MediaItem {
            title: "Under the Dome".into(),
            poster_path: "https://example.com/poster.jpg".into(),
            backdrop_path: "https://example.com/promo_banner.jpg".into(),
            ..Default::default()
        };
        assert_eq!(hero_artwork_url(&item), "https://example.com/promo_banner.jpg");

        item.hero_backdrop_url =
            Some("https://images.metahub.space/background/medium/tt1553656/img".into());
        assert_eq!(
            hero_artwork_url(&item),
            "https://images.metahub.space/background/medium/tt1553656/img"
        );

        // If raw backdrop equals poster and hero_backdrop_url is None, falls back to poster
        item.hero_backdrop_url = None;
        item.backdrop_path = "https://example.com/poster.jpg".into();
        assert_eq!(hero_artwork_url(&item), "https://example.com/poster.jpg");
    }

    #[test]
    fn discover_hero_spotlight_renders_all_three_modes_and_slide_transition_headless() {
        let dir = std::env::temp_dir().join("cinevault_discover_hero_modes_test");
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

        let land_url = "https://example.com/land_16_9.png";
        let pano_url = "https://example.com/pano_4_1.png";
        let port_url = "https://example.com/port_2_3.png";

        image_cache.insert_decoded(&ctx, land_url.into(), 16, 9, vec![210u8; 16 * 9 * 4]);
        image_cache.insert_decoded(&ctx, pano_url.into(), 24, 6, vec![190u8; 24 * 6 * 4]);
        image_cache.insert_decoded(&ctx, port_url.into(), 6, 9, vec![230u8; 6 * 9 * 4]);
        image_cache.insert_decoded(
            &ctx,
            format!("__blur__::{pano_url}"),
            4,
            4,
            vec![90u8; 4 * 4 * 4],
        );
        image_cache.insert_decoded(
            &ctx,
            format!("__blur__::{port_url}"),
            4,
            4,
            vec![100u8; 4 * 4 * 4],
        );

        let items = vec![
            MediaItem {
                tmdb_id: 1,
                media_type: "movie".into(),
                title: "Landscape Title".into(),
                release_year: "2024".into(),
                hero_backdrop_url: Some(land_url.into()),
                poster_path: port_url.into(),
                ..Default::default()
            },
            MediaItem {
                tmdb_id: 2,
                media_type: "tv".into(),
                is_anime: true,
                title: "Panoramic Anime".into(),
                release_year: "2025".into(),
                backdrop_path: pano_url.into(),
                poster_path: port_url.into(),
                ..Default::default()
            },
            MediaItem {
                tmdb_id: 3,
                media_type: "movie".into(),
                title: "Poster Only Movie".into(),
                release_year: "1994".into(),
                poster_path: port_url.into(),
                ..Default::default()
            },
        ];

        let mut state = DiscoverState::default();
        state.items = items;
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };

        // Stationary frames for all 3 modes
        for idx in 0..3 {
            let mut out = ctx.run_ui(raw_input.clone(), |ui| {
                let refs: Vec<&MediaItem> = state.items.iter().collect();
                let mut st = DiscoverState::default();
                st.hero_index = idx;
                st.hero_last_scope = Some((st.selected_category, st.selected_genre));
                let _ = render_hero_spotlight(
                    ui,
                    &refs,
                    &mut st,
                    &status_index,
                    &mut image_cache,
                    rt.handle(),
                    &client,
                    &tx,
                );
            });
            out.textures_delta.clear();
        }

        // Mid-slide transition frame between Landscape and Panoramic
        let mut out_slide = ctx.run_ui(raw_input, |ui| {
            let refs: Vec<&MediaItem> = state.items.iter().collect();
            let mut st = DiscoverState::default();
            st.hero_index = 1;
            st.hero_last_scope = Some((st.selected_category, st.selected_genre));
            st.hero_transition = Some(HeroSlideTransition {
                from_index: 0,
                to_index: 1,
                direction: 1.0,
                start_t: 0.0,
                started_at: Instant::now() - Duration::from_millis(120),
            });
            let _ = render_hero_spotlight(
                ui,
                &refs,
                &mut st,
                &status_index,
                &mut image_cache,
                rt.handle(),
                &client,
                &tx,
            );
        });
        out_slide.textures_delta.clear();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hero_ease_out_cubic_bounds_and_curve() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(-0.5), 0.0);
        assert_eq!(ease_out_cubic(1.5), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5);
    }

    #[test]
    fn next_hero_index_wraps_both_ways_and_handles_empty() {
        assert_eq!(next_hero_index(4, 5, 1), 0);
        assert_eq!(next_hero_index(0, 5, -1), 4);
        assert_eq!(next_hero_index(2, 5, 1), 3);
        assert_eq!(next_hero_index(2, 5, -1), 1);
        assert_eq!(next_hero_index(0, 0, 1), 0);
    }

    #[test]
    fn hero_slide_offsets_move_forward_and_backward() {
        let stride = 400.0;
        let (out_f, in_f) = hero_slide_offsets(stride, 0.25, 1.0);
        assert_eq!(out_f, -100.0);
        assert_eq!(in_f, 300.0);

        let (out_b, in_b) = hero_slide_offsets(stride, 0.25, -1.0);
        assert_eq!(out_b, 100.0);
        assert_eq!(in_b, -300.0);
    }

    #[test]
    fn should_auto_advance_guards_timer_drag_anim_and_stale_gap() {
        let t0 = Instant::now();
        let t4 = t0 + Duration::from_secs(4);
        let t5 = t0 + Duration::from_secs(5);
        let t_stale_seen = t0 + Duration::from_secs(3);

        // Before 5s
        assert_eq!(should_auto_advance(5, false, false, t4, t0, Some(t4)), (false, false));
        // At >= 5s
        assert_eq!(should_auto_advance(5, false, false, t5, t0, Some(t4)), (true, false));
        // Stale frame gap > 1s resets timer instead of jumping
        assert_eq!(should_auto_advance(5, false, false, t5, t0, Some(t_stale_seen)), (false, true));
        // Dragging / animating / single item
        assert_eq!(should_auto_advance(5, true, false, t5, t0, Some(t4)), (false, false));
        assert_eq!(should_auto_advance(5, false, true, t5, t0, Some(t4)), (false, false));
        assert_eq!(should_auto_advance(1, false, false, t5, t0, Some(t4)), (false, false));
    }
}
