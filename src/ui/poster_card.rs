use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};

use crate::db::LibraryStatusIndex;
use crate::image_cache::ImageCache;
use crate::models::{AppEvent, MediaCategory, MediaItem, WatchStatus};
use crate::ui::theme;

#[derive(Debug, Clone)]
pub enum PosterCardAction {
    OpenDetails(MediaItem),
    OpenStatusSheet(MediaItem),
}

/// Format the top-left cut-out watching badge (`"S{season}:E{episode}"`) for
/// `WatchStatus::Watching` Web Series and Anime entries only.
pub fn format_watching_badge(
    status: WatchStatus,
    category: MediaCategory,
    current_season: i64,
    current_episode: i64,
) -> Option<String> {
    if status == WatchStatus::Watching
        && matches!(category, MediaCategory::WebSeries | MediaCategory::Anime)
    {
        Some(format!(
            "S{}:E{}",
            current_season.max(1),
            current_episode.max(0)
        ))
    } else {
        None
    }
}

/// Compact 2:3 vertical poster card used by horizontal shelves & My Library grid.
/// Always shows rating pill (top-right), optional top-left watching notch (`corner_badge`)
/// OR status dot (`library_status`), 1-line truncated title with ellipsis, and category pill + year.
#[allow(clippy::too_many_arguments)]
pub fn render_shelf_poster_card(
    ui: &mut egui::Ui,
    item: &MediaItem,
    card_w: f32,
    library_status: Option<WatchStatus>,
    corner_badge: Option<&str>,
    image_cache: &mut ImageCache,
    rt: &tokio::runtime::Handle,
    client: &reqwest::Client,
    tx: &tokio::sync::mpsc::UnboundedSender<AppEvent>,
) -> Option<(MediaItem, Rect)> {
    let poster_h = (card_w * 1.5).round();
    let pad_x = 8.0;
    let inner_w = (card_w - pad_x * 2.0).max(36.0);
    let top_pad = 7.0;
    let title_to_meta_gap = 5.0;
    let badge_h = 17.0;
    let bottom_pad = 7.0;

    let title_font = egui::FontId::proportional(12.0);
    let title_line_h = ui
        .painter()
        .layout_no_wrap("Ag".to_string(), title_font.clone(), theme::TEXT_PRIMARY)
        .size()
        .y;
    let footer_h = (top_pad + title_line_h + title_to_meta_gap + badge_h + bottom_pad).ceil();
    let card_h = poster_h + footer_h;

    let card_rounding = CornerRadius::same(10);
    let img_rounding = CornerRadius {
        nw: 10,
        ne: 10,
        sw: 0,
        se: 0,
    };

    let (card_rect, card_resp) =
        ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());

    // Card background
    ui.painter()
        .rect_filled(card_rect, card_rounding, theme::BG_CARD);

    // 1. Exact 2:3 vertical portrait poster artwork (prefer poster_path over backdrop_path)
    let poster_rect = Rect::from_min_size(card_rect.min, Vec2::new(card_w, poster_h));
    let img_url = if !item.poster_path.is_empty() {
        &item.poster_path
    } else {
        &item.backdrop_path
    };
    if let Some((tex_id, tex_size)) =
        image_cache.get_or_request_sized(img_url, rt, client, tx, ui.ctx())
    {
        theme::paint_rounded_image_aspect_fill(ui, poster_rect, img_rounding, tex_id, tex_size);
    } else {
        let poster_painter = ui.painter_at(poster_rect);
        theme::paint_placeholder_gradient(&poster_painter, poster_rect, img_rounding);
        let initials: String = item
            .title
            .split_whitespace()
            .take(2)
            .filter_map(|w| w.chars().next())
            .collect();
        poster_painter.text(
            poster_rect.center(),
            egui::Align2::CENTER_CENTER,
            if initials.is_empty() { "CV" } else { &initials },
            egui::FontId::proportional(20.0),
            theme::TEXT_MUTED,
        );
    }

    // Optional top-left library status dot (only when no cut-out corner_badge is shown)
    if corner_badge.is_none()
        && let Some(status) = library_status
    {
        let dot_painter = ui.painter_at(poster_rect);
        let dot_center = Pos2::new(poster_rect.min.x + 12.0, poster_rect.min.y + 12.0);
        dot_painter.circle_filled(
            dot_center,
            5.8,
            Color32::from_rgba_unmultiplied(15, 18, 25, 220),
        );
        dot_painter.circle_stroke(
            dot_center,
            5.8,
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
        );
        dot_painter.circle_filled(dot_center, 3.6, theme::status_dot_color(status));
    }

    // Floating top-right rating pill (only when rating > 0.0; NO "IMDb" suffix)
    let mut rating_min_x: Option<f32> = None;
    let rating = item.display_rating();
    if rating > 0.0 {
        let badge_painter = ui.painter_at(poster_rect);
        let r_galley = badge_painter.layout_no_wrap(
            format!("{rating:.1}"),
            egui::FontId::proportional(10.5),
            theme::GOLD_RATING,
        );
        let star_sz = 9.5;
        let r_w = star_sz + 3.5 + r_galley.size().x + 11.0;
        let r_h = 19.0;
        let r_rect = Rect::from_min_size(
            Pos2::new(poster_rect.max.x - r_w - 6.0, poster_rect.min.y + 6.0),
            Vec2::new(r_w, r_h),
        );
        rating_min_x = Some(r_rect.min.x);
        badge_painter.rect_filled(
            r_rect,
            CornerRadius::same(255),
            Color32::from_rgba_unmultiplied(15, 18, 25, 215),
        );
        badge_painter.rect_stroke(
            r_rect,
            CornerRadius::same(255),
            Stroke::new(1.0, theme::BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );
        let star_rect = Rect::from_center_size(
            Pos2::new(r_rect.min.x + 5.5 + star_sz * 0.5, r_rect.center().y),
            Vec2::splat(star_sz),
        );
        theme::paint_star_icon(&badge_painter, star_rect, theme::GOLD_RATING);
        badge_painter.galley(
            Pos2::new(
                star_rect.max.x + 3.5,
                r_rect.center().y - r_galley.size().y * 0.5,
            ),
            r_galley,
            theme::GOLD_RATING,
        );
    }

    // 2. Compact explicit-coordinate footer (zero dead vertical gap)
    let body_left = card_rect.min.x + pad_x;
    let body_right = body_left + inner_w;
    let title_y = poster_rect.max.y + top_pad;

    // Row 1: Title (strictly 1 line with clean ellipsis truncation)
    let mut title_job = egui::text::LayoutJob::simple(
        item.title.clone(),
        title_font,
        theme::TEXT_PRIMARY,
        inner_w,
    );
    title_job.wrap = egui::text::TextWrapping::truncate_at_width(inner_w);
    let title_galley = ui.painter().layout_job(title_job);
    ui.painter()
        .galley(Pos2::new(body_left, title_y), title_galley.clone(), theme::TEXT_PRIMARY);
    // Subtle +0.45px offset overdraw for crisp bold title weight
    ui.painter().galley(
        Pos2::new(body_left + 0.45, title_y),
        title_galley,
        theme::TEXT_PRIMARY,
    );

    // Row 2: Compact category pill + release year
    let row2_y = title_y + title_line_h + title_to_meta_gap;
    let cat = item.category();
    let (cat_bg, cat_fg) = theme::library_category_badge_colors(cat);
    let cat_galley = ui.painter().layout_no_wrap(
        cat.badge_label().to_string(),
        egui::FontId::proportional(9.5),
        cat_fg,
    );
    let cat_w = (cat_galley.size().x + 12.0).min(inner_w);
    let cat_rect = Rect::from_min_size(Pos2::new(body_left, row2_y), Vec2::new(cat_w, badge_h));
    ui.painter()
        .rect_filled(cat_rect, CornerRadius::same(4), cat_bg);
    ui.painter().with_clip_rect(cat_rect).galley(
        Pos2::new(
            cat_rect.center().x - cat_galley.size().x * 0.5,
            cat_rect.center().y - cat_galley.size().y * 0.5,
        ),
        cat_galley,
        cat_fg,
    );

    if !item.release_year.is_empty() {
        let year_x = cat_rect.max.x + 5.0;
        let year_clip = Rect::from_min_max(
            Pos2::new(year_x, row2_y),
            Pos2::new(body_right, row2_y + badge_h),
        );
        if year_clip.width() > 6.0 {
            ui.painter().with_clip_rect(year_clip).text(
                Pos2::new(year_x, cat_rect.center().y),
                egui::Align2::LEFT_CENTER,
                &item.release_year,
                egui::FontId::proportional(10.0),
                theme::TEXT_MUTED,
            );
        }
    }

    // Outer hairline border drawn cleanly on top of image edges
    ui.painter().rect_stroke(
        card_rect,
        card_rounding,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    // Optional smooth top-left cut-out corner notch (`S{season}:E{episode}`),
    // drawn AFTER outer stroke so the top-left border corner is cleanly punched out into BG_WINDOW.
    if let Some(label) = corner_badge {
        paint_top_left_cutout_notch(ui.painter(), poster_rect, label, card_w, rating_min_x);
    }

    if card_resp.clicked() {
        Some((item.clone(), poster_rect))
    } else {
        None
    }
}

/// Paint a smooth top-left cut-out corner notch in `theme::BG_WINDOW` with concave
/// quarter-circle fillets (`egui::Mesh` triangle fans) and overlap guard against `rating_min_x`.
fn paint_top_left_cutout_notch(
    painter: &egui::Painter,
    poster_rect: Rect,
    label: &str,
    card_w: f32,
    rating_min_x: Option<f32>,
) {
    let x0 = poster_rect.min.x;
    let y0 = poster_rect.min.y;
    let mut font_size = (card_w * 0.085).clamp(8.5, 10.0);
    let mut pad_l = 6.0;
    let mut pad_r = 7.0;

    let max_tab_w = rating_min_x.map(|rx| (rx - 4.0 - x0).max(24.0));
    let mut galley = painter.layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(font_size),
        theme::TEXT_PRIMARY,
    );
    if let Some(limit) = max_tab_w {
        while galley.size().x + pad_l + pad_r > limit && font_size > 7.5 {
            font_size = (font_size - 0.25).max(7.5);
            galley = painter.layout_no_wrap(
                label.to_string(),
                egui::FontId::proportional(font_size),
                theme::TEXT_PRIMARY,
            );
        }
        if galley.size().x + pad_l + pad_r > limit {
            pad_l = 4.5;
            pad_r = 5.0;
        }
    }

    let tab_w = (galley.size().x + pad_l + pad_r).round();
    let tab_h = (galley.size().y + 6.5).round();
    let r_br: f32 = 7.0;
    let r_f: f32 = 6.0;
    let bg = theme::BG_WINDOW;

    // Main notch body extending -1.5px past min.x/min.y to cleanly erase outer corner & stroke
    let notch_rect = Rect::from_min_max(
        Pos2::new(x0 - 1.5, y0 - 1.5),
        Pos2::new(x0 + tab_w, y0 + tab_h),
    );
    painter.rect_filled(
        notch_rect,
        CornerRadius {
            nw: 0,
            ne: 0,
            sw: 0,
            se: r_br.round() as u8,
        },
        bg,
    );

    // Top-right concave fillet (curves top poster edge into right edge of tab)
    let arc_steps = 12usize;
    let tr_center = Pos2::new(x0 + tab_w + r_f, y0 + r_f);
    let mut tr_mesh = egui::epaint::Mesh::default();
    tr_mesh.colored_vertex(Pos2::new(x0 + tab_w - 0.5, y0 - 1.5), bg);
    tr_mesh.colored_vertex(Pos2::new(x0 + tab_w + r_f, y0 - 1.5), bg);
    for i in 0..=arc_steps {
        let t = i as f32 / arc_steps as f32;
        let angle = 3.0 * std::f32::consts::FRAC_PI_2 - t * std::f32::consts::FRAC_PI_2;
        tr_mesh.colored_vertex(
            Pos2::new(tr_center.x + r_f * angle.cos(), tr_center.y + r_f * angle.sin()),
            bg,
        );
    }
    let tr_count = tr_mesh.vertices.len() as u32;
    for k in 1..(tr_count - 1) {
        tr_mesh.add_triangle(0, k, k + 1);
    }
    painter.add(egui::Shape::mesh(tr_mesh));

    // Bottom-left concave fillet (curves left poster edge into bottom edge of tab)
    let bl_center = Pos2::new(x0 + r_f, y0 + tab_h + r_f);
    let mut bl_mesh = egui::epaint::Mesh::default();
    bl_mesh.colored_vertex(Pos2::new(x0 - 1.5, y0 + tab_h - 0.5), bg);
    bl_mesh.colored_vertex(Pos2::new(x0 - 1.5, y0 + tab_h + r_f), bg);
    for i in 0..=arc_steps {
        let t = i as f32 / arc_steps as f32;
        let angle = std::f32::consts::PI + t * std::f32::consts::FRAC_PI_2;
        bl_mesh.colored_vertex(
            Pos2::new(bl_center.x + r_f * angle.cos(), bl_center.y + r_f * angle.sin()),
            bg,
        );
    }
    let bl_count = bl_mesh.vertices.len() as u32;
    for k in 1..(bl_count - 1) {
        bl_mesh.add_triangle(0, k, k + 1);
    }
    painter.add(egui::Shape::mesh(bl_mesh));

    // Centered bold label inside the notch with subtle optical nudge (-0.5, -0.5)
    let text_box = Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x0 + tab_w, y0 + tab_h));
    let text_pos = Pos2::new(
        text_box.center().x - galley.size().x * 0.5 - 0.5,
        text_box.center().y - galley.size().y * 0.5 - 0.5,
    );
    painter.galley(text_pos, galley.clone(), theme::TEXT_PRIMARY);
    painter.galley(
        Pos2::new(text_pos.x + 0.45, text_pos.y),
        galley,
        theme::TEXT_PRIMARY,
    );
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

        let img_rounding = CornerRadius {
            nw: 12,
            ne: 12,
            sw: 0,
            se: 0,
        };
        let painter = ui.painter_at(poster_rect);

        if let Some((tex_id, tex_size)) =
            image_cache.get_or_request_sized(&item.poster_path, rt, client, tx, ui.ctx())
        {
            theme::paint_rounded_image_aspect_fill(ui, poster_rect, img_rounding, tex_id, tex_size);
        } else {
            theme::paint_placeholder_gradient(&painter, poster_rect, img_rounding);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_watching_badge_matches_eligibility_and_clamps() {
        assert_eq!(
            format_watching_badge(WatchStatus::Watching, MediaCategory::WebSeries, 4, 13),
            Some("S4:E13".to_string())
        );
        assert_eq!(
            format_watching_badge(WatchStatus::Watching, MediaCategory::Anime, 1, 0),
            Some("S1:E0".to_string())
        );
        assert_eq!(
            format_watching_badge(WatchStatus::Watching, MediaCategory::Movie, 1, 0),
            None
        );
        for status in [
            WatchStatus::Completed,
            WatchStatus::WatchLater,
            WatchStatus::OnHold,
            WatchStatus::Dropped,
        ] {
            assert_eq!(
                format_watching_badge(status, MediaCategory::WebSeries, 2, 5),
                None
            );
            assert_eq!(
                format_watching_badge(status, MediaCategory::Anime, 2, 5),
                None
            );
        }
        assert_eq!(
            format_watching_badge(WatchStatus::Watching, MediaCategory::WebSeries, 0, -1),
            Some("S1:E0".to_string())
        );
    }
}
