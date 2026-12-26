use egui::{Color32, CornerRadius, Pos2, Rect, Stroke, Style, Vec2, Visuals, epaint};

use crate::models::{MediaCategory, WatchStatus};

// Surfaces
pub const BG_WINDOW: Color32 = Color32::from_rgb(8, 10, 15); // #080A0F
pub const BG_ELEVATED: Color32 = Color32::from_rgb(18, 21, 29); // #12151D
pub const BG_PANEL: Color32 = Color32::from_rgb(18, 21, 29); // #12151D
pub const BG_CARD: Color32 = Color32::from_rgb(18, 21, 29); // #12151D
pub const BG_CARD_HOVER: Color32 = Color32::from_rgb(25, 29, 40); // #191D28
pub const BG_CW_CARD: Color32 = Color32::from_rgb(20, 24, 34); // #141822
pub const BG_CW_CARD_HOVER: Color32 = Color32::from_rgb(28, 33, 46); // #1C212E
pub const BG_INPUT: Color32 = Color32::from_rgb(12, 15, 22); // #0C0F16
pub const BG_CHIP_INACTIVE: Color32 = Color32::from_rgb(14, 17, 23); // #0E1117

// Gold Accents
pub const PRIMARY: Color32 = Color32::from_rgb(232, 176, 75); // #E8B04B
pub const PRIMARY_HOVER: Color32 = Color32::from_rgb(243, 195, 104); // #F3C368
pub const PRIMARY_TEXT: Color32 = Color32::from_rgb(11, 13, 18); // #0B0D12
pub const INDIGO_PROGRESS: Color32 = Color32::from_rgb(232, 176, 75); // #E8B04B
pub const GOLD_RATING: Color32 = Color32::from_rgb(245, 196, 81); // #F5C451
pub const BORDER_HOVER: Color32 = Color32::from_rgb(232, 176, 75); // #E8B04B
pub const BORDER_CARD: Color32 = Color32::from_rgb(35, 38, 49); // #232631
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(35, 38, 49); // #232631
pub const BORDER_CW_CARD: Color32 = Color32::from_rgb(41, 45, 58); // #292D3A
pub const GOLD_GLOW_SOFT: Color32 = Color32::from_rgba_premultiplied(36, 28, 12, 40);
pub const GOLD_BORDER_SUBTLE: Color32 = Color32::from_rgba_premultiplied(145, 110, 47, 160);

// Text & Semantic
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(248, 250, 252); // #F8FAFC
pub const TEXT_NAV_INACTIVE: Color32 = Color32::from_rgb(226, 232, 240); // #E2E8F0
pub const TEXT_HERO_EYEBROW: Color32 = Color32::from_rgb(203, 213, 225); // #CBD5E1
pub const TEXT_MUTED: Color32 = Color32::from_rgb(156, 163, 175); // #9CA3AF
pub const TEXT_DANGER: Color32 = Color32::from_rgb(248, 113, 113); // #F87171
pub const TEXT_SUCCESS: Color32 = Color32::from_rgb(52, 211, 153); // #34D399
pub const PAUSED_BLUE: Color32 = Color32::from_rgb(147, 197, 253); // #93C5FD
pub const PAUSED_BG: Color32 = Color32::from_rgb(36, 56, 88); // #243858

/// `(background, foreground)` badge colors for a `MediaCategory`.
pub fn category_badge_colors(cat: MediaCategory) -> (Color32, Color32) {
    match cat {
        MediaCategory::Movie | MediaCategory::All => (
            Color32::from_rgb(30, 58, 138),  // #1E3A8A
            Color32::from_rgb(147, 197, 253), // #93C5FD
        ),
        MediaCategory::WebSeries => (
            Color32::from_rgb(19, 78, 74),   // #134E4A
            Color32::from_rgb(94, 234, 212), // #5EEAD4
        ),
        MediaCategory::Anime => (
            Color32::from_rgb(131, 24, 67),  // #831843
            Color32::from_rgb(249, 168, 212), // #F9A8D4
        ),
    }
}

/// `(background, border, foreground)` pill colors for a `WatchStatus`.
pub fn status_pill_colors(status: WatchStatus) -> (Color32, Color32, Color32) {
    match status {
        WatchStatus::Watching => (
            Color32::from_rgb(35, 78, 66),   // #234E42
            Color32::from_rgb(47, 103, 87),  // #2F6757
            Color32::from_rgb(134, 239, 172), // #86EFAC
        ),
        WatchStatus::Completed => (
            Color32::from_rgb(25, 62, 55),   // #193E37
            Color32::from_rgb(39, 91, 81),   // #275B51
            Color32::from_rgb(94, 234, 212), // #5EEAD4
        ),
        WatchStatus::WatchLater => (
            Color32::from_rgb(30, 51, 77),   // #1E334D
            Color32::from_rgb(46, 79, 117),  // #2E4F75
            Color32::from_rgb(125, 211, 252), // #7DD3FC
        ),
        WatchStatus::OnHold => (
            Color32::from_rgb(62, 38, 23),   // #3E2617
            Color32::from_rgb(94, 59, 35),   // #5E3B23
            Color32::from_rgb(253, 186, 116), // #FDBA74
        ),
        WatchStatus::Dropped => (
            Color32::from_rgb(63, 29, 36),   // #3F1D24
            Color32::from_rgb(97, 43, 54),   // #612B36
            Color32::from_rgb(252, 165, 165), // #FCA5A5
        ),
    }
}

pub fn apply_noir_gold_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_WINDOW;
    visuals.window_fill = BG_ELEVATED;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_CARD;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = PRIMARY;
    visuals.selection.stroke = Stroke::new(1.0, PRIMARY_TEXT);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);

    visuals.widgets.inactive.bg_fill = BG_CARD;
    visuals.widgets.inactive.weak_bg_fill = BG_CARD;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_CARD);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);

    visuals.widgets.hovered.bg_fill = BG_CARD_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_CARD_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_HOVER);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);

    visuals.widgets.active.bg_fill = BG_CW_CARD_HOVER;
    visuals.widgets.active.weak_bg_fill = BG_CW_CARD_HOVER;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, PRIMARY);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);

    let mut style = Style::default();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size = egui::vec2(28.0, 28.0);
    ctx.set_global_style(style);
}

/// Draw a small rounded pill badge (category or status).
pub fn draw_badge(
    ui: &mut egui::Ui,
    text: &str,
    bg: Color32,
    border: Color32,
    fg: Color32,
    font_size: f32,
) -> egui::Response {
    let frame = egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(egui::Margin::symmetric(9, 3));
    frame
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(font_size)
                    .strong()
                    .color(fg),
            );
        })
        .response
}

/// Render a primary Noir Gold CTA button (`#E8B04B` fill, `#0B0D12` text).
pub fn gold_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .color(PRIMARY_TEXT)
            .strong()
            .size(13.0),
    )
    .fill(PRIMARY)
    .stroke(Stroke::new(1.0, PRIMARY_HOVER))
    .corner_radius(CornerRadius::same(255))
    .min_size(egui::vec2(44.0, 34.0));
    ui.add(btn)
}

/// Render a frosted secondary glass button.
pub fn glass_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .color(TEXT_PRIMARY)
            .strong()
            .size(13.0),
    )
    .fill(Color32::from_rgba_unmultiplied(15, 18, 25, 195))
    .stroke(Stroke::new(1.0, GOLD_BORDER_SUBTLE))
    .corner_radius(CornerRadius::same(255))
    .min_size(egui::vec2(44.0, 34.0));
    ui.add(btn)
}

/// Paint a subtle obsidian-to-slate vertical placeholder gradient for loading/missing artwork.
pub fn paint_placeholder_gradient(painter: &egui::Painter, rect: Rect, rounding: CornerRadius) {
    painter.rect_filled(rect, rounding, BG_CARD);
    let mut mesh = epaint::Mesh::default();
    let top_c = Color32::from_rgb(24, 29, 42);
    let bot_c = Color32::from_rgb(11, 14, 21);
    mesh.colored_vertex(Pos2::new(rect.min.x, rect.min.y), top_c);
    mesh.colored_vertex(Pos2::new(rect.max.x, rect.min.y), top_c);
    mesh.colored_vertex(Pos2::new(rect.min.x, rect.max.y), bot_c);
    mesh.colored_vertex(Pos2::new(rect.max.x, rect.max.y), bot_c);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(egui::Shape::mesh(mesh));
}

/// Compute center-cropped UV rect so an image of `tex_size` aspect-fills `target_rect`.
pub fn aspect_fill_uv(target_rect: Rect, tex_size: Vec2) -> Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 || target_rect.width() <= 0.0 || target_rect.height() <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let target_aspect = target_rect.width() / target_rect.height();
    let tex_aspect = tex_size.x / tex_size.y;
    if (target_aspect - tex_aspect).abs() < 0.01 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    if tex_aspect > target_aspect {
        let visible_w = target_aspect / tex_aspect;
        let pad_x = (1.0 - visible_w) * 0.5;
        Rect::from_min_max(Pos2::new(pad_x, 0.0), Pos2::new(1.0 - pad_x, 1.0))
    } else {
        let visible_h = tex_aspect / target_aspect;
        let pad_y = (1.0 - visible_h) * 0.30;
        Rect::from_min_max(Pos2::new(0.0, pad_y), Pos2::new(1.0, (pad_y + visible_h).min(1.0)))
    }
}

/// Paint a texture using center-crop aspect-fill with rounded corners.
pub fn paint_rounded_image_aspect_fill(
    ui: &egui::Ui,
    rect: Rect,
    corner_radius: CornerRadius,
    tex_id: egui::TextureId,
    tex_size: Vec2,
) {
    let uv = aspect_fill_uv(rect, tex_size);
    egui::Image::new(egui::load::SizedTexture::new(tex_id, tex_size))
        .uv(uv)
        .corner_radius(corner_radius)
        .paint_at(ui, rect);
}

/// Paint a texture using center-crop aspect-fill onto a specific `Painter`.
pub fn paint_image_aspect_fill(
    painter: &egui::Painter,
    rect: Rect,
    tex_id: egui::TextureId,
    tex_size: Vec2,
    tint: Color32,
) {
    let uv = aspect_fill_uv(rect, tex_size);
    painter.image(tex_id, rect, uv, tint);
}

/// Paint the CineVault cinematic film/vault logo mark inside `rect`.
pub fn paint_vault_logo_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let r = rect.shrink(1.0);
    painter.rect_stroke(
        r,
        CornerRadius::same(4),
        Stroke::new(1.5, color),
        egui::StrokeKind::Inside,
    );
    let c = r.center();
    let radius = (r.width().min(r.height()) * 0.22).max(2.6);
    painter.circle_stroke(c, radius, Stroke::new(1.3, color));
    let dot_r = 1.1;
    painter.circle_filled(Pos2::new(r.min.x + 3.0, r.min.y + 3.2), dot_r, color);
    painter.circle_filled(Pos2::new(r.max.x - 3.0, r.min.y + 3.2), dot_r, color);
    painter.circle_filled(Pos2::new(r.min.x + 3.0, r.max.y - 3.2), dot_r, color);
    painter.circle_filled(Pos2::new(r.max.x - 3.0, r.max.y - 3.2), dot_r, color);
}

/// Paint a crisp magnifying glass icon.
pub fn paint_search_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let center = Pos2::new(rect.min.x + s * 0.42, rect.min.y + s * 0.42);
    let radius = s * 0.28;
    painter.circle_stroke(center, radius, Stroke::new(1.5, color));
    let dir = Vec2::new(0.707, 0.707);
    let start = center + dir * radius;
    let end = center + dir * (radius + s * 0.28);
    painter.line_segment([start, end], Stroke::new(1.6, color));
}

/// Paint a crisp notification bell outline icon with optional unread gold dot.
pub fn paint_bell_icon(painter: &egui::Painter, rect: Rect, color: Color32, has_badge: bool) {
    let c = rect.center();
    let w = rect.width();
    let h = rect.height();
    let dome_top = Pos2::new(c.x, c.y - h * 0.30);
    let left_base = Pos2::new(c.x - w * 0.28, c.y + h * 0.16);
    let right_base = Pos2::new(c.x + w * 0.28, c.y + h * 0.16);
    let left_shoulder = Pos2::new(c.x - w * 0.20, c.y - h * 0.14);
    let right_shoulder = Pos2::new(c.x + w * 0.20, c.y - h * 0.14);

    painter.line_segment([left_base, right_base], Stroke::new(1.5, color));
    painter.line_segment([left_base, left_shoulder], Stroke::new(1.5, color));
    painter.line_segment([right_base, right_shoulder], Stroke::new(1.5, color));
    painter.line_segment([left_shoulder, dome_top], Stroke::new(1.5, color));
    painter.line_segment([right_shoulder, dome_top], Stroke::new(1.5, color));
    painter.circle_filled(Pos2::new(c.x, c.y + h * 0.28), 1.6, color);

    if has_badge {
        painter.circle_filled(
            Pos2::new(c.x + w * 0.24, c.y - h * 0.26),
            2.6,
            PRIMARY,
        );
    }
}

/// Paint a crisp 2.4px circular bullet dot separator (`•`) without relying on font glyphs.
pub fn paint_dot_separator(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(6.0, 12.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 1.3, color);
}

/// Paint a crisp 5-point filled star icon inside `rect`.
pub fn paint_star_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let outer_r = rect.width().min(rect.height()) * 0.48;
    let inner_r = outer_r * 0.40;
    let mut mesh = epaint::Mesh::default();
    mesh.colored_vertex(c, color);

    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * (std::f32::consts::PI / 5.0);
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        mesh.colored_vertex(Pos2::new(c.x + r * angle.cos(), c.y + r * angle.sin()), color);
    }
    for i in 0..10 {
        let next = (i + 1) % 10;
        mesh.add_triangle(0, 1 + i as u32, 1 + next as u32);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Paint a crisp filled right-pointing play triangle inside `rect`.
pub fn paint_play_triangle(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let hw = rect.width() * 0.34;
    let hh = rect.height() * 0.40;
    let pts = vec![
        Pos2::new(c.x - hw * 0.85, c.y - hh),
        Pos2::new(c.x + hw, c.y),
        Pos2::new(c.x - hw * 0.85, c.y + hh),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Paint a crisp right arrow (`->`) inside `rect`.
pub fn paint_right_arrow_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let half = rect.width().min(rect.height()) * 0.34;
    let tail = Pos2::new(c.x - half, c.y);
    let tip = Pos2::new(c.x + half, c.y);
    painter.line_segment([tail, tip], Stroke::new(1.5, color));
    painter.line_segment(
        [tip, Pos2::new(c.x + half * 0.20, c.y - half * 0.68)],
        Stroke::new(1.5, color),
    );
    painter.line_segment(
        [tip, Pos2::new(c.x + half * 0.20, c.y + half * 0.68)],
        Stroke::new(1.5, color),
    );
}

/// Paint a crisp left arrow icon inside `rect`.
pub fn paint_back_arrow_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let half = rect.width().min(rect.height()) * 0.34;
    let tip = Pos2::new(c.x - half, c.y);
    let tail = Pos2::new(c.x + half, c.y);
    painter.line_segment([tip, tail], Stroke::new(1.7, color));
    painter.line_segment(
        [tip, Pos2::new(c.x - half * 0.15, c.y - half * 0.72)],
        Stroke::new(1.7, color),
    );
    painter.line_segment(
        [tip, Pos2::new(c.x - half * 0.15, c.y + half * 0.72)],
        Stroke::new(1.7, color),
    );
}

/// Paint a crisp `X` close icon.
pub fn paint_close_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let r = rect.shrink(rect.width().min(rect.height()) * 0.26);
    painter.line_segment([r.left_top(), r.right_bottom()], Stroke::new(1.6, color));
    painter.line_segment([r.right_top(), r.left_bottom()], Stroke::new(1.6, color));
}

/// Paint a crisp downward chevron icon.
pub fn paint_chevron_down_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let hw = rect.width() * 0.30;
    let hh = rect.height() * 0.18;
    painter.line_segment(
        [Pos2::new(c.x - hw, c.y - hh), Pos2::new(c.x, c.y + hh)],
        Stroke::new(1.5, color),
    );
    painter.line_segment(
        [Pos2::new(c.x, c.y + hh), Pos2::new(c.x + hw, c.y - hh)],
        Stroke::new(1.5, color),
    );
}

/// Paint a crisp checkmark icon.
pub fn paint_check_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let w = rect.width() * 0.34;
    let h = rect.height() * 0.28;
    let p1 = Pos2::new(c.x - w, c.y);
    let p2 = Pos2::new(c.x - w * 0.25, c.y + h);
    let p3 = Pos2::new(c.x + w, c.y - h);
    painter.line_segment([p1, p2], Stroke::new(1.7, color));
    painter.line_segment([p2, p3], Stroke::new(1.7, color));
}

/// Paint a 3-row filter/sliders icon.
pub fn paint_filter_sliders_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let l = rect.center().x - rect.width() * 0.32;
    let r = rect.center().x + rect.width() * 0.32;
    let y1 = rect.center().y - rect.height() * 0.24;
    let y2 = rect.center().y;
    let y3 = rect.center().y + rect.height() * 0.24;
    painter.line_segment([Pos2::new(l, y1), Pos2::new(r, y1)], Stroke::new(1.5, color));
    painter.line_segment([Pos2::new(l, y2), Pos2::new(r, y2)], Stroke::new(1.5, color));
    painter.line_segment([Pos2::new(l, y3), Pos2::new(r, y3)], Stroke::new(1.5, color));
    painter.circle_filled(Pos2::new(l + (r - l) * 0.3, y1), 2.2, color);
    painter.circle_filled(Pos2::new(l + (r - l) * 0.72, y2), 2.2, color);
    painter.circle_filled(Pos2::new(l + (r - l) * 0.42, y3), 2.2, color);
}

/// Paint the Discover compass icon (filled circle with diagonal needle cutout when active).
pub fn paint_discover_icon(painter: &egui::Painter, rect: Rect, color: Color32, active: bool) {
    let c = rect.center();
    let rad = rect.width().min(rect.height()) * 0.42;
    let tip_ne = Pos2::new(c.x + rad * 0.48, c.y - rad * 0.48);
    let tip_sw = Pos2::new(c.x - rad * 0.48, c.y + rad * 0.48);
    let side_nw = Pos2::new(c.x - rad * 0.20, c.y - rad * 0.20);
    let side_se = Pos2::new(c.x + rad * 0.20, c.y + rad * 0.20);
    let needle = vec![tip_ne, side_se, tip_sw, side_nw];

    if active {
        painter.circle_filled(c, rad, color);
        painter.add(egui::Shape::convex_polygon(needle, BG_WINDOW, Stroke::NONE));
        painter.circle_filled(c, rad * 0.12, color);
    } else {
        painter.circle_stroke(c, rad, Stroke::new(1.5, color));
        painter.add(egui::Shape::closed_line(needle, Stroke::new(1.3, color)));
    }
}

/// Paint the Library bookmark outline icon.
pub fn paint_library_icon(painter: &egui::Painter, rect: Rect, color: Color32, active: bool) {
    let c = rect.center();
    let hw = rect.width() * 0.27;
    let hh = rect.height() * 0.36;
    let pts = vec![
        Pos2::new(c.x - hw, c.y - hh),
        Pos2::new(c.x + hw, c.y - hh),
        Pos2::new(c.x + hw, c.y + hh),
        Pos2::new(c.x, c.y + hh * 0.32),
        Pos2::new(c.x - hw, c.y + hh),
    ];
    let stroke_w = if active { 1.8 } else { 1.5 };
    painter.add(egui::Shape::closed_line(pts, Stroke::new(stroke_w, color)));
}

/// Paint the Settings gear/cog outline icon.
pub fn paint_settings_icon(painter: &egui::Painter, rect: Rect, color: Color32, active: bool) {
    let c = rect.center();
    let outer = rect.width().min(rect.height()) * 0.38;
    let inner = outer * 0.44;
    let stroke_w = if active { 1.8 } else { 1.5 };
    painter.circle_stroke(c, outer * 0.74, Stroke::new(stroke_w, color));
    painter.circle_stroke(c, inner * 0.76, Stroke::new(stroke_w, color));
    for i in 0..8 {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment(
            [c + dir * (outer * 0.72), c + dir * (outer * 1.05)],
            Stroke::new(stroke_w, color),
        );
    }
}
