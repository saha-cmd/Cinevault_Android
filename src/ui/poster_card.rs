use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{AppEvent, MediaItem, WatchStatus};
use crate::ui::theme;

#[derive(Debug, Clone)]
pub enum PosterCardAction {
    OpenDetails(MediaItem),
    OpenStatusSheet(MediaItem),
}

/// Clean borderless 2:3 Noir Gold poster card used by horizontal shelves
/// (`Trending & Popular`, `Because You're Watching`, and `More in {Genre}`).
pub fn render_shelf_poster_card(
    ui: &mut egui::Ui,
    item: &MediaItem,
    card_w: f32,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<MediaItem> {
    let mut clicked: Option<MediaItem> = None;
    let poster_h = (card_w * 1.5).round();
    let rounding = CornerRadius::same(8);

    let inner_resp = ui.vertical(|ui| {
        ui.set_width(card_w);
        ui.spacing_mut().item_spacing.y = 3.0;

        // 2:3 Poster artwork (no badges stamped over artwork)
        let (poster_rect, poster_resp) =
            ui.allocate_exact_size(Vec2::new(card_w, poster_h), Sense::click());
        let painter = ui.painter_at(poster_rect);
        theme::paint_placeholder_gradient(&painter, poster_rect, rounding);

        if let Some((tex_id, tex_size)) =
            image_cache.get_or_request_sized(&item.poster_path, rt, client, tx, ui.ctx())
        {
            theme::paint_rounded_image_aspect_fill(ui, poster_rect, rounding, tex_id, tex_size);
        } else {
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
            clicked = Some(item.clone());
        }

        ui.add_space(2.0);

        // 1. Title: bold #F8FAFC, strictly 1 line with ellipsis truncation
        let title_resp = ui.add(
            egui::Label::new(
                egui::RichText::new(&item.title)
                    .color(theme::TEXT_PRIMARY)
                    .strong()
                    .size(12.0),
            )
            .truncate()
            .sense(Sense::click()),
        );
        if title_resp.clicked() {
            clicked = Some(item.clone());
        }

        // 2. Category & Rating: "{Category} • " + gold vector star + "{rating:.1} IMDb"
        let cat = item.category();
        let rating = item.display_rating();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.label(
                egui::RichText::new(cat.badge_label())
                    .color(theme::TEXT_MUTED)
                    .size(10.0),
            );
            if rating > 0.0 {
                theme::paint_dot_separator(ui, theme::TEXT_MUTED);
                let (star_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                theme::paint_star_icon(ui.painter(), star_rect, theme::GOLD_RATING);
                let rating_lbl = if card_w < 108.0 {
                    format!("{rating:.1}")
                } else {
                    format!("{rating:.1} IMDb")
                };
                ui.label(
                    egui::RichText::new(rating_lbl)
                        .color(theme::GOLD_RATING)
                        .size(10.0),
                );
            }
        });

        // 3. Release year
        if !item.release_year.is_empty() {
            ui.label(
                egui::RichText::new(&item.release_year)
                    .color(theme::TEXT_MUTED)
                    .size(10.0),
            );
        }
    });

    if inner_resp.response.clicked() && clicked.is_none() {
        clicked = Some(item.clone());
    }

    clicked
}

/// Render a touch-first 2:3 edge-to-edge poster card with top-right gold rating pill,
/// title & year, and a persistent touch bottom status pill (no hover-only controls).
pub fn render_poster_card(
    ui: &mut egui::Ui,
    item: &MediaItem,
    card_width: f32,
    status_index: &LibraryStatusIndex,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<PosterCardAction> {
    let mut action: Option<PosterCardAction> = None;
    let current_status = status_index.status_for(item.tmdb_id, &item.media_type, &item.imdb_id);
    let poster_height = (card_width * 1.5).round();

    let card_frame = egui::Frame::NONE
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_CARD))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::ZERO);

    card_frame.show(ui, |ui| {
        ui.set_width(card_width);

        // 1. 2:3 Poster artwork + overlays
        let (poster_rect, poster_resp) =
            ui.allocate_exact_size(Vec2::new(card_width, poster_height), Sense::click());

        let painter = ui.painter_at(poster_rect);
        theme::paint_placeholder_gradient(&painter, poster_rect, CornerRadius::same(12));

        if let Some((tex_id, tex_size)) =
            image_cache.get_or_request_sized(&item.poster_path, rt, client, tx, ui.ctx())
        {
            theme::paint_image_aspect_fill(
                &painter,
                poster_rect,
                tex_id,
                tex_size,
                Color32::WHITE,
            );
        } else {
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
                egui::FontId::proportional(26.0),
                theme::TEXT_MUTED,
            );
        }

        // Top-left Category badge
        let cat = item.category();
        let (cat_bg, cat_fg) = theme::category_badge_colors(cat);
        let cat_galley = painter.layout_no_wrap(
            cat.badge_label().to_string(),
            egui::FontId::proportional(10.5),
            cat_fg,
        );
        let cat_pad = Vec2::new(12.0, 6.0);
        let cat_rect = Rect::from_min_size(
            poster_rect.min + Vec2::new(8.0, 8.0),
            cat_galley.size() + cat_pad,
        );
        painter.rect_filled(cat_rect, CornerRadius::same(255), cat_bg);
        painter.galley(cat_rect.min + Vec2::new(6.0, 3.0), cat_galley, cat_fg);

        // Top-right Gold Rating pill (vector star + score)
        let rating = item.display_rating();
        if rating > 0.0 {
            let rating_text = format!("{rating:.1}");
            let r_galley = painter.layout_no_wrap(
                rating_text,
                egui::FontId::proportional(11.0),
                theme::GOLD_RATING,
            );
            let star_sz = 10.0;
            let r_size = Vec2::new(star_sz + 4.0 + r_galley.size().x + 12.0, r_galley.size().y + 6.0);
            let r_rect = Rect::from_min_size(
                Pos2::new(poster_rect.max.x - r_size.x - 8.0, poster_rect.min.y + 8.0),
                r_size,
            );
            painter.rect_filled(
                r_rect,
                CornerRadius::same(255),
                Color32::from_rgba_unmultiplied(8, 10, 15, 220),
            );
            painter.rect_stroke(
                r_rect,
                CornerRadius::same(255),
                Stroke::new(1.0, theme::GOLD_BORDER_SUBTLE),
                egui::StrokeKind::Inside,
            );
            let star_rect = Rect::from_min_size(
                Pos2::new(r_rect.min.x + 6.0, r_rect.center().y - star_sz * 0.5),
                Vec2::splat(star_sz),
            );
            theme::paint_star_icon(&painter, star_rect, theme::GOLD_RATING);
            painter.galley(
                Pos2::new(star_rect.max.x + 4.0, r_rect.min.y + 3.0),
                r_galley,
                theme::GOLD_RATING,
            );
        }

        if poster_resp.clicked() {
            action = Some(PosterCardAction::OpenDetails(item.clone()));
        }

        // 2. Card footer: title, year, and persistent touch status pill
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width((card_width - 20.0).max(40.0));

                let title_resp = ui.add(
                    egui::Label::new(
                        egui::RichText::new(&item.title)
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(13.5),
                    )
                    .truncate()
                    .sense(Sense::click()),
                );
                if title_resp.clicked() {
                    action = Some(PosterCardAction::OpenDetails(item.clone()));
                }

                let year_text = if item.release_year.is_empty() {
                    cat.badge_label().to_string()
                } else {
                    item.release_year.clone()
                };
                ui.label(
                    egui::RichText::new(year_text)
                        .color(theme::TEXT_MUTED)
                        .size(11.5),
                );
                ui.add_space(4.0);

                // Persistent touch bottom status pill
                let (label, bg, border, fg) = if let Some(st) = current_status {
                    let (b, br, f) = theme::status_pill_colors(st);
                    (st.as_str().to_string(), b, br, f)
                } else {
                    (
                        "+ Add to Library".to_string(),
                        theme::BG_CW_CARD,
                        theme::GOLD_BORDER_SUBTLE,
                        theme::PRIMARY,
                    )
                };

                let pill = egui::Button::new(
                    egui::RichText::new(label).color(fg).strong().size(12.0),
                )
                .fill(bg)
                .stroke(Stroke::new(1.0, border))
                .corner_radius(CornerRadius::same(255))
                .min_size(Vec2::new((card_width - 20.0).max(80.0), 44.0));

                if ui.add(pill).clicked() {
                    action = Some(PosterCardAction::OpenStatusSheet(item.clone()));
                }
            });
    });

    action
}

/// Touch-friendly bottom sheet popup for picking one of the 5 WatchStatus values or removing.
#[derive(Debug, Clone)]
pub enum StatusSheetAction {
    SetStatus(MediaItem, WatchStatus),
    Remove(MediaItem),
    Close,
}

pub fn render_status_bottom_sheet(
    ctx: &egui::Context,
    item: &MediaItem,
    current_status: Option<WatchStatus>,
) -> Option<StatusSheetAction> {
    let mut result = None;

    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("status_sheet_scrim"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_response(screen.size(), Sense::click());
            ui.painter().rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 175),
            );
            if resp.clicked() {
                result = Some(StatusSheetAction::Close);
            }
        });

    let sheet_width = screen.width().min(480.0);
    let sheet_x = screen.center().x - sheet_width * 0.5;
    egui::Area::new(egui::Id::unique("status_bottom_sheet"))
        .order(egui::Order::Tooltip)
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -12.0))
        .show(ctx, |ui| {
            ui.set_max_width(sheet_width);
            let _ = sheet_x;
            egui::Frame::NONE
                .fill(theme::BG_ELEVATED)
                .stroke(Stroke::new(1.0, theme::GOLD_BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(18))
                .inner_margin(egui::Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width((sheet_width - 32.0).max(240.0));
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                egui::RichText::new(&item.title)
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(16.0),
                            );
                            ui.label(
                                egui::RichText::new("Select tracking status")
                                    .color(theme::TEXT_MUTED)
                                    .size(12.5),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("X").size(15.0).color(theme::TEXT_MUTED),
                                    )
                                    .fill(theme::BG_CARD)
                                    .min_size(Vec2::new(36.0, 36.0)),
                                )
                                .clicked()
                            {
                                result = Some(StatusSheetAction::Close);
                            }
                        });
                    });

                    ui.add_space(10.0);

                    for st in WatchStatus::ALL {
                        let (bg, border, fg) = theme::status_pill_colors(st);
                        let is_selected = current_status == Some(st);
                        let prefix = if is_selected { "[Active] " } else { "" };
                        let btn = egui::Button::new(
                            egui::RichText::new(format!("{prefix}{}", st.as_str()))
                                .color(fg)
                                .strong()
                                .size(14.5),
                        )
                        .fill(bg)
                        .stroke(Stroke::new(if is_selected { 2.0 } else { 1.0 }, if is_selected { theme::PRIMARY } else { border }))
                        .corner_radius(CornerRadius::same(12))
                        .min_size(Vec2::new(ui.available_width(), 44.0));

                        if ui.add(btn).clicked() {
                            result = Some(StatusSheetAction::SetStatus(item.clone(), st));
                        }
                    }

                    if current_status.is_some() {
                        ui.add_space(6.0);
                        let rem = egui::Button::new(
                            egui::RichText::new("Remove from Library")
                                .color(theme::TEXT_DANGER)
                                .strong()
                                .size(14.0),
                        )
                        .fill(Color32::from_rgb(45, 20, 26))
                        .stroke(Stroke::new(1.0, theme::TEXT_DANGER))
                        .corner_radius(CornerRadius::same(12))
                        .min_size(Vec2::new(ui.available_width(), 42.0));
                        if ui.add(rem).clicked() {
                            result = Some(StatusSheetAction::Remove(item.clone()));
                        }
                    }
                });
        });

    result
}
