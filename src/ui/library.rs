use egui::{CornerRadius, Stroke, Vec2};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{AppEvent, LibraryEntry, MediaItem, WatchStatus};
use crate::ui::poster_card::{PosterCardAction, render_poster_card};
use crate::ui::theme;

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

#[derive(Default)]
pub struct LibraryState {
    pub status_filter: Option<WatchStatus>,
    pub search_query: String,
    pub sort: LibrarySort,
}

#[derive(Debug, Clone)]
pub enum LibraryAction {
    OpenDetails(MediaItem),
    OpenStatusSheet(MediaItem),
    GoToDiscover,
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

    // 1. Horizontally scrollable status filter pills with live counts
    egui::ScrollArea::horizontal()
        .id_salt("library_status_pills")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;

                let all_active = state.status_filter.is_none();
                let all_label = format!("All ({})", status_index.count_for(None));
                let all_btn = egui::Button::new(
                    egui::RichText::new(all_label)
                        .color(if all_active {
                            theme::PRIMARY_TEXT
                        } else {
                            theme::TEXT_NAV_INACTIVE
                        })
                        .strong()
                        .size(13.0),
                )
                .fill(if all_active {
                    theme::PRIMARY
                } else {
                    theme::BG_CARD
                })
                .stroke(Stroke::new(
                    1.0,
                    if all_active {
                        theme::PRIMARY_HOVER
                    } else {
                        theme::BORDER_CARD
                    },
                ))
                .corner_radius(CornerRadius::same(255))
                .min_size(Vec2::new(64.0, 36.0));
                if ui.add(all_btn).clicked() {
                    state.status_filter = None;
                }

                for st in WatchStatus::ALL {
                    let active = state.status_filter == Some(st);
                    let count = status_index.count_for(Some(st));
                    let (pill_bg, pill_border, pill_fg) = theme::status_pill_colors(st);
                    let btn = egui::Button::new(
                        egui::RichText::new(format!("{} ({count})", st.as_str()))
                            .color(if active { theme::TEXT_PRIMARY } else { pill_fg })
                            .strong()
                            .size(13.0),
                    )
                    .fill(if active { pill_bg } else { theme::BG_CARD })
                    .stroke(Stroke::new(
                        if active { 1.5 } else { 1.0 },
                        if active { theme::PRIMARY } else { pill_border },
                    ))
                    .corner_radius(CornerRadius::same(255))
                    .min_size(Vec2::new(64.0, 36.0));
                    if ui.add(btn).clicked() {
                        state.status_filter = Some(st);
                    }
                }
            });
        });

    ui.add_space(10.0);

    // 2. Local search & Sort selector
    ui.horizontal(|ui| {
        let search_w = (ui.available_width() - 160.0).max(120.0);
        egui::Frame::NONE
            .fill(theme::BG_INPUT)
            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.set_width(search_w);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut state.search_query)
                            .hint_text("Filter library...")
                            .frame(egui::Frame::NONE)
                            .desired_width((search_w - 40.0).max(60.0)),
                    );
                    if !state.search_query.is_empty()
                        && ui
                            .add(
                                egui::Button::new("X")
                                    .fill(theme::BG_CARD)
                                    .min_size(Vec2::new(26.0, 26.0)),
                            )
                            .clicked()
                    {
                        state.search_query.clear();
                    }
                });
            });

        egui::ComboBox::from_id_salt("library_sort_combo")
            .selected_text(state.sort.label())
            .width(142.0)
            .show_ui(ui, |ui| {
                for opt in LibrarySort::ALL {
                    ui.selectable_value(&mut state.sort, opt, opt.label());
                }
            });
    });

    ui.add_space(12.0);

    // 3. Filter & Sort entries
    let q_lower = state.search_query.trim().to_lowercase();
    let mut filtered: Vec<&LibraryEntry> = entries
        .iter()
        .filter(|e| {
            if let Some(st) = state.status_filter
                && e.status != st
            {
                return false;
            }
            if !q_lower.is_empty() {
                return e.title.to_lowercase().contains(&q_lower)
                    || e.original_title.to_lowercase().contains(&q_lower);
            }
            true
        })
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

    // 4. Empty state or Poster Grid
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
        let spacing = 12.0;
        let card_w = ((avail_w - spacing * (cols as f32 - 1.0)) / cols as f32).max(120.0);

        for row in filtered.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = spacing;
                for entry in row {
                    let media = entry.to_media_item();
                    if let Some(card_act) = render_poster_card(
                        ui,
                        &media,
                        card_w,
                        status_index,
                        image_cache,
                        rt,
                        client,
                        tx,
                    ) {
                        action = Some(match card_act {
                            PosterCardAction::OpenDetails(m) => LibraryAction::OpenDetails(m),
                            PosterCardAction::OpenStatusSheet(m) => {
                                LibraryAction::OpenStatusSheet(m)
                            }
                        });
                    }
                }
            });
            ui.add_space(12.0);
        }
    }

    action
}
