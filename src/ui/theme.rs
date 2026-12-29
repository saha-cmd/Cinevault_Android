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
pub const GOLD_GLOW_SOFT: Color32 = Color32::from_rgba_premultiplied(35, 26, 11, 38); // rgba(232, 176, 75, 38)
pub const GOLD_BORDER_SUBTLE: Color32 = Color32::from_rgba_premultiplied(145, 110, 47, 160);

// Layout & Spacing (Noir Gold expansive layout)
pub const SECTION_SPACING: f32 = 26.0;
pub const HORIZONTAL_PAD: f32 = 16.0;
pub const CHIP_HEIGHT: f32 = 36.0;

// Text & Semantic
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(248, 250, 252); // #F8FAFC
pub const TEXT_NAV_INACTIVE: Color32 = Color32::from_rgb(226, 232, 240); // #E2E8F0
pub const TEXT_HERO_EYEBROW: Color32 = Color32::from_rgb(203, 213, 225); // #CBD5E1
pub const TEXT_MUTED: Color32 = Color32::from_rgb(156, 163, 175); // #9CA3AF
pub const TEXT_DANGER: Color32 = Color32::from_rgb(248, 113, 113); // #F87171
pub const TEXT_SUCCESS: Color32 = Color32::from_rgb(52, 211, 153); // #34D399
pub const PAUSED_BLUE: Color32 = Color32::from_rgb(147, 197, 253); // #93C5FD
pub const PAUSED_BG: Color32 = Color32::from_rgb(36, 56, 88); // #243858

/// `(background, foreground)` badge colors for a `MediaCategory` (Discover/legacy).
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

/// Solid vibrant `(background, foreground)` badge colors for Library framed cards.
pub fn library_category_badge_colors(cat: MediaCategory) -> (Color32, Color32) {
    match cat {
        MediaCategory::Movie | MediaCategory::All => (
            Color32::from_rgb(29, 78, 216),   // #1D4ED8
            Color32::from_rgb(219, 234, 254), // #DBEAFE
        ),
        MediaCategory::WebSeries => (
            Color32::from_rgb(26, 122, 112),  // #1A7A70
            Color32::from_rgb(230, 255, 250), // #E6FFFA
        ),
        MediaCategory::Anime => (
            Color32::from_rgb(157, 36, 91),   // #9D245B
            Color32::from_rgb(252, 231, 243), // #FCE7F3
        ),
    }
}

/// Colored status dot used inside Library card status dropdown pills.
pub fn status_dot_color(status: WatchStatus) -> Color32 {
    match status {
        WatchStatus::Watching => Color32::from_rgb(34, 197, 94),   // #22C55E
        WatchStatus::Completed => Color32::from_rgb(59, 130, 246), // #3B82F6
        WatchStatus::WatchLater => Color32::from_rgb(139, 92, 246), // #8B5CF6
        WatchStatus::OnHold => Color32::from_rgb(245, 158, 11),    // #F59E0B
        WatchStatus::Dropped => Color32::from_rgb(239, 68, 68),    // #EF4444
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

static HAS_CUSTOM_BOLD_FONT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static LOADED_BOLD_FONT: std::sync::OnceLock<Option<(&'static str, std::sync::Arc<egui::FontData>)>> =
    std::sync::OnceLock::new();

/// Returns `true` if a dedicated bold system font was loaded into `FontFamily::Name("bold")`.
pub fn has_custom_bold_font() -> bool {
    HAS_CUSTOM_BOLD_FONT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Returns a bold `FontId` backed by the registered `"bold"` family (falling back cleanly to proportional).
pub fn bold_font_id(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("bold".into()))
}

fn load_system_bold_font() -> &'static Option<(&'static str, std::sync::Arc<egui::FontData>)> {
    LOADED_BOLD_FONT.get_or_init(|| {
        #[cfg(target_os = "android")]
        {
            const CANDIDATES: &[(&str, &str)] = &[
                ("/system/fonts/Roboto-Bold.ttf", "roboto_bold"),
                ("/system/fonts/Roboto-Medium.ttf", "roboto_medium"),
                ("/system/fonts/DroidSans-Bold.ttf", "droidsans_bold"),
            ];
            for &(path, name) in CANDIDATES {
                if let Ok(bytes) = std::fs::read(path)
                    && !bytes.is_empty()
                {
                    HAS_CUSTOM_BOLD_FONT.store(true, std::sync::atomic::Ordering::Relaxed);
                    log::info!("[Theme] Registered custom bold font from {path}");
                    return Some((name, std::sync::Arc::new(egui::FontData::from_owned(bytes))));
                }
            }
        }
        None
    })
}

fn ensure_bold_font_registered(ctx: &egui::Context) {
    let init_id = egui::Id::unique("noir_bold_fonts_init");
    let already = ctx.data(|d| d.get_temp::<bool>(init_id).unwrap_or(false));
    if already {
        return;
    }
    let mut fonts = egui::FontDefinitions::default();
    let mut bold_family = Vec::new();
    if let Some((name, data)) = load_system_bold_font() {
        fonts.font_data.insert((*name).to_owned(), data.clone());
        bold_family.push((*name).to_owned());
    }
    if let Some(prop) = fonts.families.get(&egui::FontFamily::Proportional) {
        bold_family.extend(prop.iter().cloned());
    }
    fonts
        .families
        .insert(egui::FontFamily::Name("bold".into()), bold_family);
    ctx.set_fonts(fonts);
    ctx.data_mut(|d| d.insert_temp(init_id, true));
}

pub fn apply_noir_gold_theme(ctx: &egui::Context) {
    ensure_bold_font_registered(ctx);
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
    style.spacing.item_spacing = egui::vec2(12.0, 10.0);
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

fn clamp_corner_radius(rect: Rect, rounding: CornerRadius) -> CornerRadius {
    let max_r = (rect.width().min(rect.height()) * 0.5).max(0.0).floor().clamp(0.0, 255.0) as u8;
    CornerRadius {
        nw: rounding.nw.min(max_r),
        ne: rounding.ne.min(max_r),
        sw: rounding.sw.min(max_r),
        se: rounding.se.min(max_r),
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let k = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * k).round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        ch(a.r(), b.r()),
        ch(a.g(), b.g()),
        ch(a.b(), b.b()),
        ch(a.a(), b.a()),
    )
}

/// Paint a subtle obsidian-to-slate vertical placeholder gradient for loading/missing artwork.
/// Strictly obeys `rounding: CornerRadius` using smooth quarter-circle corner arcs so zero
/// rectangular mesh vertices protrude past rounded corners.
pub fn paint_placeholder_gradient(painter: &egui::Painter, rect: Rect, rounding: CornerRadius) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let top_c = Color32::from_rgb(24, 29, 42);
    let bot_c = Color32::from_rgb(11, 14, 21);
    let r = clamp_corner_radius(rect, rounding);

    if r == CornerRadius::ZERO {
        let mut mesh = epaint::Mesh::default();
        mesh.colored_vertex(Pos2::new(rect.min.x, rect.min.y), top_c);
        mesh.colored_vertex(Pos2::new(rect.max.x, rect.min.y), top_c);
        mesh.colored_vertex(Pos2::new(rect.min.x, rect.max.y), bot_c);
        mesh.colored_vertex(Pos2::new(rect.max.x, rect.max.y), bot_c);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        painter.add(egui::Shape::mesh(mesh));
        return;
    }

    let h = rect.height().max(1.0);
    let color_at = |y: f32| lerp_color(top_c, bot_c, (y - rect.min.y) / h);
    let segments = 12usize;
    let mut ring: Vec<Pos2> = Vec::with_capacity((segments + 1) * 4);

    let push_arc = |pts: &mut Vec<Pos2>, center: Pos2, rad: f32, start_angle: f32, end_angle: f32| {
        if rad <= 0.0 {
            pts.push(center);
            return;
        }
        for i in 0..=segments {
            let t = i as f32 / segments as f32;
            let angle = start_angle + (end_angle - start_angle) * t;
            pts.push(Pos2::new(
                center.x + rad * angle.cos(),
                center.y + rad * angle.sin(),
            ));
        }
    };

    let pi = std::f32::consts::PI;
    let frac_pi_2 = std::f32::consts::FRAC_PI_2;
    let r_nw = r.nw as f32;
    let r_ne = r.ne as f32;
    let r_se = r.se as f32;
    let r_sw = r.sw as f32;

    // Clockwise perimeter: NE -> SE -> SW -> NW
    push_arc(
        &mut ring,
        Pos2::new(rect.max.x - r_ne, rect.min.y + r_ne),
        r_ne,
        -frac_pi_2,
        0.0,
    );
    push_arc(
        &mut ring,
        Pos2::new(rect.max.x - r_se, rect.max.y - r_se),
        r_se,
        0.0,
        frac_pi_2,
    );
    push_arc(
        &mut ring,
        Pos2::new(rect.min.x + r_sw, rect.max.y - r_sw),
        r_sw,
        frac_pi_2,
        pi,
    );
    push_arc(
        &mut ring,
        Pos2::new(rect.min.x + r_nw, rect.min.y + r_nw),
        r_nw,
        pi,
        3.0 * frac_pi_2,
    );

    if ring.len() < 3 {
        return;
    }

    let center = rect.center();
    let mut mesh = epaint::Mesh::default();
    mesh.colored_vertex(center, color_at(center.y));
    for p in &ring {
        mesh.colored_vertex(*p, color_at(p.y));
    }
    let count = ring.len() as u32;
    for i in 0..count {
        let a = 1 + i;
        let b = 1 + ((i + 1) % count);
        mesh.add_triangle(0, a, b);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Compute center-cropped UV rect with a configurable vertical crop bias (`0.0` = top, `0.5` = center).
pub fn aspect_fill_uv_aligned(target_rect: Rect, tex_size: Vec2, y_bias: f32) -> Rect {
    if !tex_size.x.is_finite()
        || !tex_size.y.is_finite()
        || !target_rect.width().is_finite()
        || !target_rect.height().is_finite()
        || tex_size.x <= 0.0
        || tex_size.y <= 0.0
        || target_rect.width() <= 0.0
        || target_rect.height() <= 0.0
    {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let rect_aspect = target_rect.width() / target_rect.height();
    let tex_aspect = tex_size.x / tex_size.y;
    if (rect_aspect - tex_aspect).abs() < 0.01 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    if tex_aspect > rect_aspect {
        let u_span = rect_aspect / tex_aspect;
        let u_pad = (1.0 - u_span) * 0.5;
        Rect::from_min_max(Pos2::new(u_pad, 0.0), Pos2::new(1.0 - u_pad, 1.0))
    } else {
        let v_span = tex_aspect / rect_aspect;
        let v_pad = (1.0 - v_span) * y_bias.clamp(0.0, 1.0);
        Rect::from_min_max(Pos2::new(0.0, v_pad), Pos2::new(1.0, (v_pad + v_span).min(1.0)))
    }
}

/// Compute symmetric center-cropped UV rect so an image of `tex_size` aspect-fills `rect_size`.
pub fn aspect_fill_uv(tex_size: Vec2, rect_size: Vec2) -> Rect {
    aspect_fill_uv_aligned(Rect::from_min_size(Pos2::ZERO, rect_size), tex_size, 0.5)
}

/// Paint a texture using aspect-fill with rounded corners and a configurable vertical crop bias.
pub fn paint_rounded_image_aspect_fill_aligned(
    ui: &egui::Ui,
    rect: Rect,
    corner_radius: CornerRadius,
    tex_id: egui::TextureId,
    tex_size: Vec2,
    y_bias: f32,
) {
    let clamped = clamp_corner_radius(rect, corner_radius);
    let uv = aspect_fill_uv_aligned(rect, tex_size, y_bias);
    egui::Image::new(egui::load::SizedTexture::new(tex_id, tex_size))
        .uv(uv)
        .corner_radius(clamped)
        .paint_at(ui, rect);
}

/// Paint a texture using symmetric center-crop aspect-fill with rounded corners.
pub fn paint_rounded_image_aspect_fill(
    ui: &egui::Ui,
    rect: Rect,
    corner_radius: CornerRadius,
    tex_id: egui::TextureId,
    tex_size: Vec2,
) {
    let clamped = clamp_corner_radius(rect, corner_radius);
    let uv = aspect_fill_uv(tex_size, rect.size());
    egui::Image::new(egui::load::SizedTexture::new(tex_id, tex_size))
        .uv(uv)
        .corner_radius(clamped)
        .paint_at(ui, rect);
}

/// Paint a texture using full uncropped UVs `(0,0) -> (1,1)` with rounded corners.
pub fn paint_rounded_image_full(
    ui: &egui::Ui,
    rect: Rect,
    corner_radius: CornerRadius,
    tex_id: egui::TextureId,
    tex_size: Vec2,
) {
    egui::Image::new(egui::load::SizedTexture::new(tex_id, tex_size))
        .uv(Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)))
        .corner_radius(corner_radius)
        .paint_at(ui, rect);
}

/// Paint a texture using symmetric center-crop aspect-fill onto a specific `Painter`.
pub fn paint_image_aspect_fill(
    painter: &egui::Painter,
    rect: Rect,
    tex_id: egui::TextureId,
    tex_size: Vec2,
    tint: Color32,
) {
    let uv = aspect_fill_uv(tex_size, rect.size());
    painter.image(tex_id, rect, uv, tint);
}

/// Paint a texture using aspect-fill with configurable vertical crop bias (`0.0` = top, `0.5` = center).
pub fn paint_image_aspect_fill_aligned(
    painter: &egui::Painter,
    rect: Rect,
    tex_id: egui::TextureId,
    tex_size: Vec2,
    y_bias: f32,
    tint: Color32,
) {
    let uv = aspect_fill_uv_aligned(rect, tex_size, y_bias);
    painter.image(tex_id, rect, uv, tint);
}

/// Paint the CineVault circular film-reel logo mark inside `rect`.
pub fn paint_vault_logo_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let outer_r = s * 0.44;
    let ring_color = color;
    painter.circle_filled(c, outer_r, ring_color);
    // Center spindle cutout
    painter.circle_filled(c, outer_r * 0.22, BG_WINDOW);
    // 5 evenly spaced circular film-reel holes
    let hole_orbit = outer_r * 0.56;
    let hole_r = outer_r * 0.19;
    for i in 0..5 {
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * (std::f32::consts::TAU / 5.0);
        let pos = Pos2::new(c.x + hole_orbit * angle.cos(), c.y + hole_orbit * angle.sin());
        painter.circle_filled(pos, hole_r, BG_WINDOW);
    }
    // Small film tail extending horizontally from the bottom-right rim
    painter.line_segment(
        [
            Pos2::new(c.x + outer_r * 0.25, c.y + outer_r * 0.90),
            Pos2::new(c.x + outer_r * 1.02, c.y + outer_r * 0.90),
        ],
        Stroke::new(1.8, ring_color),
    );
}

/// Paint a crisp magnifying glass icon.
pub fn paint_search_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let center = Pos2::new(rect.center().x - s * 0.08, rect.center().y - s * 0.08);
    let radius = s * 0.28;
    painter.circle_stroke(center, radius, Stroke::new(1.7, color));
    let dir = Vec2::new(0.707, 0.707);
    let start = center + dir * radius;
    let end = center + dir * (radius + s * 0.28);
    painter.line_segment([start, end], Stroke::new(1.8, color));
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

/// Paint a crisp outlined circle info (`i`) icon inside `rect`.
pub fn paint_info_circle_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let r = s * 0.44;
    painter.circle_stroke(c, r, Stroke::new(1.5, color));
    // Dot above stem
    painter.circle_filled(Pos2::new(c.x, c.y - r * 0.42), (s * 0.068).max(1.2), color);
    // Crisp vertical stem
    painter.line_segment(
        [
            Pos2::new(c.x, c.y - r * 0.10),
            Pos2::new(c.x, c.y + r * 0.48),
        ],
        Stroke::new(1.65, color),
    );
}

/// Paint a clean open clock arc (bottom-right gap) with two hands and a small `+` badge.
pub fn paint_clock_plus_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let r = s * 0.42;
    let st = Stroke::new(1.5, color);

    // Arc leaving a clean gap in the bottom-right quadrant (~0.06*PI to ~0.44*PI)
    let start_a = 0.44 * std::f32::consts::PI;
    let end_a = 2.06 * std::f32::consts::PI;
    let segs = 28;
    let pts: Vec<Pos2> = (0..=segs)
        .map(|i| {
            let t = i as f32 / segs as f32;
            let a = start_a + (end_a - start_a) * t;
            Pos2::new(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(pts, st));

    // Clock hands: vertical up + angled right-down
    painter.line_segment([c, Pos2::new(c.x, c.y - r * 0.54)], st);
    painter.line_segment([c, Pos2::new(c.x + r * 0.34, c.y + r * 0.22)], st);

    // Small `+` neatly centered inside the bottom-right gap
    let pc = Pos2::new(c.x + r * 0.68, c.y + r * 0.68);
    let arm = (r * 0.30).max(2.2);
    let plus_st = Stroke::new(1.5, color);
    painter.line_segment([Pos2::new(pc.x - arm, pc.y), Pos2::new(pc.x + arm, pc.y)], plus_st);
    painter.line_segment([Pos2::new(pc.x, pc.y - arm), Pos2::new(pc.x, pc.y + arm)], plus_st);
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

/// Paint a crisp rising trend arrow icon inside `rect`.
pub fn paint_trend_arrow_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let st = Stroke::new(1.5, color);
    let p0 = Pos2::new(c.x - s * 0.36, c.y + s * 0.22);
    let p1 = Pos2::new(c.x - s * 0.08, c.y - s * 0.06);
    let p2 = Pos2::new(c.x + s * 0.08, c.y + s * 0.08);
    let p3 = Pos2::new(c.x + s * 0.36, c.y - s * 0.24);
    painter.line_segment([p0, p1], st);
    painter.line_segment([p1, p2], st);
    painter.line_segment([p2, p3], st);
    let arm = s * 0.22;
    painter.line_segment([p3, Pos2::new(p3.x - arm, p3.y)], st);
    painter.line_segment([p3, Pos2::new(p3.x, p3.y + arm)], st);
}

/// Paint a crisp external-link diagonal arrow (up-right) inside `rect`.
pub fn paint_external_link_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let h = rect.width().min(rect.height()) * 0.30;
    let bl = Pos2::new(c.x - h, c.y + h);
    let tr = Pos2::new(c.x + h, c.y - h);
    let arm = rect.width().min(rect.height()) * 0.28;
    let st = Stroke::new(1.45, color);
    painter.line_segment([bl, tr], st);
    painter.line_segment([tr, Pos2::new(tr.x - arm, tr.y)], st);
    painter.line_segment([tr, Pos2::new(tr.x, tr.y + arm)], st);
}

/// Paint a crisp small clock outline icon inside `rect`.
pub fn paint_clock_outline_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.42;
    painter.circle_stroke(c, r, Stroke::new(1.4, color));
    let hand_st = Stroke::new(1.35, color);
    painter.line_segment([c, Pos2::new(c.x, c.y - r * 0.56)], hand_st);
    painter.line_segment([c, Pos2::new(c.x + r * 0.36, c.y + r * 0.20)], hand_st);
}

/// Paint a tiny crisp red tomato circle with a green leaf notch on top.
pub fn paint_tomato_dot_icon(painter: &egui::Painter, rect: Rect) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let tomato_red = Color32::from_rgb(225, 73, 73); // #E14949
    let leaf_green = Color32::from_rgb(52, 211, 153); // #34D399
    let body_c = Pos2::new(c.x, c.y + s * 0.08);
    let r = s * 0.36;
    painter.circle_filled(body_c, r, tomato_red);
    // Tiny green leaf notch sitting at top of the tomato
    let leaf_base = Pos2::new(c.x, body_c.y - r * 0.88);
    let st = Stroke::new((s * 0.14).max(1.2), leaf_green);
    painter.line_segment(
        [leaf_base, Pos2::new(c.x - s * 0.20, leaf_base.y - s * 0.14)],
        st,
    );
    painter.line_segment(
        [leaf_base, Pos2::new(c.x + s * 0.20, leaf_base.y - s * 0.14)],
        st,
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

/// Paint a crisp filled downward triangle (`▾`) for sort dropdown & status pills.
pub fn paint_filled_chevron_down_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let hw = rect.width() * 0.34;
    let hh = rect.height() * 0.22;
    let pts = vec![
        Pos2::new(c.x - hw, c.y - hh),
        Pos2::new(c.x + hw, c.y - hh),
        Pos2::new(c.x, c.y + hh),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Paint a vertical 3-dot kebab overflow menu icon (`⋮`).
pub fn paint_kebab_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let offset_y = rect.height() * 0.28;
    let r = (rect.width().min(rect.height()) * 0.105).clamp(1.3, 2.0);
    painter.circle_filled(Pos2::new(c.x, c.y - offset_y), r, color);
    painter.circle_filled(c, r, color);
    painter.circle_filled(Pos2::new(c.x, c.y + offset_y), r, color);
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

/// Paint a crisp overlapping-sheets copy icon.
pub fn paint_copy_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let stroke = Stroke::new(1.35, color);
    let front_w = s * 0.52;
    let front_h = s * 0.62;
    let front = Rect::from_min_size(
        Pos2::new(c.x - front_w * 0.32, c.y - front_h * 0.32),
        Vec2::new(front_w, front_h),
    );
    painter.rect_stroke(
        front,
        CornerRadius::same(2),
        stroke,
        egui::StrokeKind::Inside,
    );
    // Back sheet: top and left edges offset up-left for clean non-muddy overlap
    let dx = s * 0.18;
    let dy = s * 0.18;
    let back_tl = Pos2::new(front.min.x - dx, front.min.y - dy);
    let back_tr = Pos2::new(front.max.x - dx, back_tl.y);
    let back_bl = Pos2::new(back_tl.x, front.max.y - dy);
    painter.line_segment([back_tl, back_tr], stroke);
    painter.line_segment([back_tl, back_bl], stroke);
    painter.line_segment([back_tr, Pos2::new(back_tr.x, front.min.y)], stroke);
    painter.line_segment([back_bl, Pos2::new(front.min.x, back_bl.y)], stroke);
}

/// Paint a 3-row filter/sliders icon (3 horizontal bars with small offset slider knobs).
pub fn paint_filter_sliders_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let l = rect.center().x - s * 0.38;
    let r = rect.center().x + s * 0.38;
    let y1 = rect.center().y - s * 0.26;
    let y2 = rect.center().y;
    let y3 = rect.center().y + s * 0.26;
    let stroke = Stroke::new(1.6, color);
    painter.line_segment([Pos2::new(l, y1), Pos2::new(r, y1)], stroke);
    painter.line_segment([Pos2::new(l, y2), Pos2::new(r, y2)], stroke);
    painter.line_segment([Pos2::new(l, y3), Pos2::new(r, y3)], stroke);
    let kx1 = l + (r - l) * 0.30;
    let kx2 = l + (r - l) * 0.72;
    let kx3 = l + (r - l) * 0.44;
    let kr = (s * 0.105).max(2.0);
    for (kx, ky) in [(kx1, y1), (kx2, y2), (kx3, y3)] {
        painter.circle_filled(Pos2::new(kx, ky), kr, BG_WINDOW);
        painter.circle_stroke(Pos2::new(kx, ky), kr, Stroke::new(1.6, color));
    }
}

/// Paint the Discover compass icon (circle + diagonal needle).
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

/// Paint the Library rounded book/folder icon with horizontal bookmark lines.
/// Solid filled with dark lines when active; clean outline when inactive.
pub fn paint_library_icon(painter: &egui::Painter, rect: Rect, color: Color32, active: bool) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let box_rect = Rect::from_center_size(c, Vec2::new(s * 0.72, s * 0.80));
    let rounding = CornerRadius::same(3);
    let line_x1 = box_rect.min.x + box_rect.width() * 0.24;
    let line_x2 = box_rect.max.x - box_rect.width() * 0.24;
    let y1 = box_rect.min.y + box_rect.height() * 0.30;
    let y2 = box_rect.min.y + box_rect.height() * 0.50;
    let y3 = box_rect.min.y + box_rect.height() * 0.70;
    let short_x2 = box_rect.min.x + box_rect.width() * 0.62;

    if active {
        painter.rect_filled(box_rect, rounding, color);
        let cut = Stroke::new(1.6, BG_WINDOW);
        painter.line_segment([Pos2::new(line_x1, y1), Pos2::new(line_x2, y1)], cut);
        painter.line_segment([Pos2::new(line_x1, y2), Pos2::new(line_x2, y2)], cut);
        painter.line_segment([Pos2::new(line_x1, y3), Pos2::new(short_x2, y3)], cut);
    } else {
        painter.rect_stroke(
            box_rect,
            rounding,
            Stroke::new(1.5, color),
            egui::StrokeKind::Inside,
        );
        let st = Stroke::new(1.4, color);
        painter.line_segment([Pos2::new(line_x1, y1), Pos2::new(line_x2, y1)], st);
        painter.line_segment([Pos2::new(line_x1, y2), Pos2::new(line_x2, y2)], st);
        painter.line_segment([Pos2::new(line_x1, y3), Pos2::new(short_x2, y3)], st);
    }
}

/// Paint the Movies film clapperboard outline icon.
pub fn paint_clapperboard_icon(painter: &egui::Painter, rect: Rect, color: Color32, active: bool) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let sw = if active { 1.7 } else { 1.45 };
    let st = Stroke::new(sw, color);

    let full = Rect::from_center_size(c, Vec2::new(s * 0.84, s * 0.72));
    let bar_h = full.height() * 0.30;
    let bar_y = full.min.y + bar_h;

    if active {
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(full.min.x, bar_y), full.max),
            CornerRadius {
                nw: 0,
                ne: 0,
                sw: 3,
                se: 3,
            },
            color,
        );
        painter.rect_stroke(full, CornerRadius::same(3), st, egui::StrokeKind::Inside);
        // Clapper diagonal stripes on top band
        for frac in [0.22, 0.50, 0.78] {
            let x = full.min.x + full.width() * frac;
            painter.line_segment(
                [Pos2::new(x - 2.0, bar_y), Pos2::new(x + 2.2, full.min.y + 0.5)],
                st,
            );
        }
    } else {
        painter.rect_stroke(full, CornerRadius::same(3), st, egui::StrokeKind::Inside);
        painter.line_segment([Pos2::new(full.min.x, bar_y), Pos2::new(full.max.x, bar_y)], st);
        for frac in [0.22, 0.50, 0.78] {
            let x = full.min.x + full.width() * frac;
            painter.line_segment(
                [Pos2::new(x - 2.0, bar_y), Pos2::new(x + 2.2, full.min.y + 0.5)],
                st,
            );
        }
    }
}

/// Paint the Web Series TV monitor outline with inner play triangle and top V-antenna.
pub fn paint_tv_play_icon(painter: &egui::Painter, rect: Rect, color: Color32, active: bool) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let sw = if active { 1.7 } else { 1.45 };
    let st = Stroke::new(sw, color);

    let screen = Rect::from_center_size(
        Pos2::new(c.x, c.y + s * 0.10),
        Vec2::new(s * 0.86, s * 0.60),
    );
    // Top V-antenna
    let ant_base = Pos2::new(c.x, screen.min.y);
    painter.line_segment(
        [ant_base, Pos2::new(c.x - s * 0.20, screen.min.y - s * 0.22)],
        st,
    );
    painter.line_segment(
        [ant_base, Pos2::new(c.x + s * 0.20, screen.min.y - s * 0.22)],
        st,
    );

    if active {
        painter.rect_filled(screen, CornerRadius::same(3), color);
        let tri = Rect::from_center_size(screen.center(), Vec2::splat(s * 0.28));
        paint_play_triangle(painter, tri, BG_WINDOW);
    } else {
        painter.rect_stroke(screen, CornerRadius::same(3), st, egui::StrokeKind::Inside);
        let tri = Rect::from_center_size(screen.center(), Vec2::splat(s * 0.28));
        paint_play_triangle(painter, tri, color);
    }
}

/// Paint the Anime symmetrical stylized kitsune/anime mask outline icon.
pub fn paint_anime_mask_icon(painter: &egui::Painter, rect: Rect, color: Color32, active: bool) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let sw = if active { 1.65 } else { 1.45 };
    let st = Stroke::new(sw, color);

    // Symmetrical pointed-ear mask silhouette
    let outline = vec![
        Pos2::new(c.x, c.y + s * 0.40),              // chin
        Pos2::new(c.x - s * 0.28, c.y + s * 0.16),   // left jaw
        Pos2::new(c.x - s * 0.36, c.y - s * 0.10),   // left cheek
        Pos2::new(c.x - s * 0.34, c.y - s * 0.40),   // left ear tip
        Pos2::new(c.x - s * 0.12, c.y - s * 0.24),   // left ear inner
        Pos2::new(c.x, c.y - s * 0.28),              // forehead top
        Pos2::new(c.x + s * 0.12, c.y - s * 0.24),   // right ear inner
        Pos2::new(c.x + s * 0.34, c.y - s * 0.40),   // right ear tip
        Pos2::new(c.x + s * 0.36, c.y - s * 0.10),   // right cheek
        Pos2::new(c.x + s * 0.28, c.y + s * 0.16),   // right jaw
    ];

    painter.add(egui::Shape::closed_line(outline, st));
    let feature_color = color;

    // Slanted almond eyes
    painter.line_segment(
        [
            Pos2::new(c.x - s * 0.22, c.y - s * 0.04),
            Pos2::new(c.x - s * 0.08, c.y + s * 0.03),
        ],
        Stroke::new(sw, feature_color),
    );
    painter.line_segment(
        [
            Pos2::new(c.x + s * 0.22, c.y - s * 0.04),
            Pos2::new(c.x + s * 0.08, c.y + s * 0.03),
        ],
        Stroke::new(sw, feature_color),
    );
    // Tiny forehead mark & nose triangle dot
    painter.circle_filled(Pos2::new(c.x, c.y - s * 0.13), (s * 0.045).max(1.0), feature_color);
    painter.line_segment(
        [
            Pos2::new(c.x - s * 0.05, c.y + s * 0.18),
            Pos2::new(c.x + s * 0.05, c.y + s * 0.18),
        ],
        Stroke::new(1.3, feature_color),
    );
}

/// Paint the Settings gear/cog outline icon.
pub fn paint_settings_icon(painter: &egui::Painter, rect: Rect, color: Color32, active: bool) {
    let c = rect.center();
    let outer = rect.width().min(rect.height()) * 0.40;
    let inner = outer * 0.44;
    let stroke_w = if active { 1.8 } else { 1.55 };
    painter.circle_stroke(c, outer * 0.74, Stroke::new(stroke_w, color));
    painter.circle_stroke(c, inner * 0.78, Stroke::new(stroke_w, color));
    for i in 0..8 {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment(
            [c + dir * (outer * 0.72), c + dir * (outer * 1.04)],
            Stroke::new(stroke_w, color),
        );
    }
}

/// Custom-painted Noir Gold capsule toggle switch (`~46x26dp`).
pub fn gold_toggle_switch(ui: &mut egui::Ui, value: &mut bool) -> egui::Response {
    let size = Vec2::new(46.0, 26.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if resp.clicked() {
        *value = !*value;
        resp.mark_changed();
    }

    let rounding = CornerRadius::same(255);
    let (track_bg, track_border, thumb_color, thumb_x) = if *value {
        let bg = if resp.hovered() { PRIMARY_HOVER } else { PRIMARY };
        (bg, PRIMARY_HOVER, TEXT_PRIMARY, rect.max.x - 13.0)
    } else {
        let bg = if resp.hovered() {
            Color32::from_rgb(44, 50, 66)
        } else {
            Color32::from_rgb(35, 40, 54) // #232836
        };
        (
            bg,
            Color32::from_rgb(49, 55, 72),
            TEXT_HERO_EYEBROW, // #CBD5E1
            rect.min.x + 13.0,
        )
    };

    let painter = ui.painter();
    painter.rect_filled(rect, rounding, track_bg);
    painter.rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0, track_border),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(Pos2::new(thumb_x, rect.center().y), 10.0, thumb_color);
    resp
}

/// Paint a rounded square icon well (`~36x36dp`, radius `9px`).
/// Gold-tinted uses subtle amber fill/border; slate uses `#1C202B` / `#2B3040`.
pub fn paint_icon_well(painter: &egui::Painter, rect: Rect, gold_tinted: bool) {
    let rounding = CornerRadius::same(9);
    let (bg, border) = if gold_tinted {
        (
            Color32::from_rgba_unmultiplied(232, 176, 75, 28),
            Color32::from_rgba_unmultiplied(232, 176, 75, 70),
        )
    } else {
        (
            Color32::from_rgb(28, 32, 43), // #1C202B
            Color32::from_rgb(43, 48, 64), // #2B3040
        )
    };
    painter.rect_filled(rect, rounding, bg);
    painter.rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
}

/// Paint the multicolor Google Drive vector triangle (`#4285F4` bottom, `#34A853` left, `#FBBC05` right).
pub fn paint_google_drive_icon(painter: &egui::Painter, rect: Rect) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let blue = Color32::from_rgb(66, 133, 244);   // #4285F4
    let green = Color32::from_rgb(52, 168, 83);   // #34A853
    let amber = Color32::from_rgb(251, 188, 5);   // #FBBC05

    let top = Pos2::new(c.x, c.y - s * 0.42);
    let bl = Pos2::new(c.x - s * 0.46, c.y + s * 0.36);
    let br = Pos2::new(c.x + s * 0.46, c.y + s * 0.36);
    let t = s * 0.25;

    // Green left diagonal bar
    let green_pts = vec![
        Pos2::new(top.x - s * 0.14, top.y),
        Pos2::new(top.x + s * 0.01, top.y + s * 0.25),
        Pos2::new(bl.x + s * 0.14, br.y),
        Pos2::new(bl.x, bl.y - s * 0.22),
    ];
    painter.add(egui::Shape::convex_polygon(green_pts, green, Stroke::NONE));

    // Amber right diagonal bar
    let amber_pts = vec![
        Pos2::new(top.x - s * 0.14, top.y),
        Pos2::new(top.x + s * 0.14, top.y),
        Pos2::new(br.x, br.y - s * 0.22),
        Pos2::new(br.x - s * 0.26, br.y - s * 0.22),
    ];
    painter.add(egui::Shape::convex_polygon(amber_pts, amber, Stroke::NONE));

    // Blue bottom horizontal bar
    let blue_pts = vec![
        Pos2::new(bl.x + s * 0.14, br.y),
        Pos2::new(bl.x + s * 0.27, br.y - t),
        Pos2::new(br.x, br.y - t),
        Pos2::new(br.x - s * 0.12, br.y),
    ];
    painter.add(egui::Shape::convex_polygon(blue_pts, blue, Stroke::NONE));
}

/// Paint an export tray icon (upward arrow emerging from an open bottom tray).
pub fn paint_export_tray_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let st = Stroke::new(1.6, color);

    // Open bottom tray
    let l = c.x - s * 0.36;
    let r = c.x + s * 0.36;
    let by = c.y + s * 0.34;
    let ty = c.y + s * 0.10;
    painter.line_segment([Pos2::new(l, ty), Pos2::new(l, by)], st);
    painter.line_segment([Pos2::new(l, by), Pos2::new(r, by)], st);
    painter.line_segment([Pos2::new(r, by), Pos2::new(r, ty)], st);

    // Upward arrow
    let top = Pos2::new(c.x, c.y - s * 0.34);
    let shaft_bot = Pos2::new(c.x, c.y + s * 0.14);
    painter.line_segment([shaft_bot, top], st);
    painter.line_segment(
        [top, Pos2::new(c.x - s * 0.18, c.y - s * 0.14)],
        st,
    );
    painter.line_segment(
        [top, Pos2::new(c.x + s * 0.18, c.y - s * 0.14)],
        st,
    );
}

/// Paint an import tray icon (downward arrow entering an open bottom tray).
pub fn paint_import_tray_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let st = Stroke::new(1.6, color);

    // Open bottom tray
    let l = c.x - s * 0.36;
    let r = c.x + s * 0.36;
    let by = c.y + s * 0.34;
    let ty = c.y + s * 0.10;
    painter.line_segment([Pos2::new(l, ty), Pos2::new(l, by)], st);
    painter.line_segment([Pos2::new(l, by), Pos2::new(r, by)], st);
    painter.line_segment([Pos2::new(r, by), Pos2::new(r, ty)], st);

    // Downward arrow
    let shaft_top = Pos2::new(c.x, c.y - s * 0.34);
    let tip = Pos2::new(c.x, c.y + s * 0.16);
    painter.line_segment([shaft_top, tip], st);
    painter.line_segment(
        [tip, Pos2::new(c.x - s * 0.18, c.y - s * 0.04)],
        st,
    );
    painter.line_segment(
        [tip, Pos2::new(c.x + s * 0.18, c.y - s * 0.04)],
        st,
    );
}

/// Paint a crisp globe outline icon (circle + vertical meridian ellipse + equator).
pub fn paint_globe_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.40;
    let st = Stroke::new(1.4, color);

    painter.circle_stroke(c, r, st);
    // Horizontal equator
    painter.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], st);
    // Vertical meridian ellipse approximated smoothly
    let rx = r * 0.46;
    let segs = 24;
    let pts: Vec<Pos2> = (0..segs)
        .map(|i| {
            let a = (i as f32) * std::f32::consts::TAU / (segs as f32);
            Pos2::new(c.x + rx * a.cos(), c.y + r * a.sin())
        })
        .collect();
    painter.add(egui::Shape::closed_line(pts, Stroke::new(1.25, color)));
    // Subtle upper & lower latitude chords
    let dy = r * 0.50;
    let dx = (r * r - dy * dy).sqrt();
    painter.line_segment(
        [Pos2::new(c.x - dx, c.y - dy), Pos2::new(c.x + dx, c.y - dy)],
        Stroke::new(1.0, color),
    );
    painter.line_segment(
        [Pos2::new(c.x - dx, c.y + dy), Pos2::new(c.x + dx, c.y + dy)],
        Stroke::new(1.0, color),
    );
}

/// Paint stacked database cylinder discs with a small filled 5-point star badge bottom-right.
pub fn paint_database_star_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let rx = s * 0.34;
    let ry = s * 0.11;
    let top_y = c.y - s * 0.26;
    let mid_y = c.y;
    let bot_y = c.y + s * 0.24;
    let st = Stroke::new(1.35, color);

    let draw_ellipse = |cy: f32, full: bool| {
        let segs = if full { 20 } else { 10 };
        let pts: Vec<Pos2> = (0..=segs)
            .map(|i| {
                let a = if full {
                    (i as f32) * std::f32::consts::TAU / (segs as f32)
                } else {
                    (i as f32) * std::f32::consts::PI / (segs as f32)
                };
                Pos2::new(c.x + rx * a.cos(), cy + ry * a.sin())
            })
            .collect();
        if full {
            painter.add(egui::Shape::closed_line(pts, st));
        } else {
            painter.add(egui::Shape::line(pts, st));
        }
    };

    // Cylinder side walls
    painter.line_segment([Pos2::new(c.x - rx, top_y), Pos2::new(c.x - rx, bot_y)], st);
    painter.line_segment([Pos2::new(c.x + rx, top_y), Pos2::new(c.x + rx, bot_y)], st);
    draw_ellipse(top_y, true);
    draw_ellipse(mid_y, false);
    draw_ellipse(bot_y, false);

    // Bottom-right filled 5-point star badge with tiny dark backing circle
    let star_c = Pos2::new(c.x + s * 0.26, c.y + s * 0.22);
    painter.circle_filled(star_c, s * 0.22, Color32::from_rgb(25, 22, 16));
    paint_star_icon(painter, Rect::from_center_size(star_c, Vec2::splat(s * 0.34)), color);
}

/// Paint a crisp circular clockwise refresh arrow icon.
pub fn paint_refresh_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.36;
    let st = Stroke::new(1.5, color);

    let start_a = -std::f32::consts::FRAC_PI_4;
    let end_a = start_a + std::f32::consts::TAU * 0.78;
    let segs = 20;
    let pts: Vec<Pos2> = (0..=segs)
        .map(|i| {
            let t = i as f32 / segs as f32;
            let a = start_a + (end_a - start_a) * t;
            Pos2::new(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(pts, st));

    // Arrowhead at `start_a` pointing clockwise
    let tip = Pos2::new(c.x + r * start_a.cos(), c.y + r * start_a.sin());
    let dir = Vec2::new(-start_a.sin(), start_a.cos());
    let perp = Vec2::new(start_a.cos(), start_a.sin());
    let back = tip - dir * (r * 0.62);
    let head = vec![
        tip + dir * (r * 0.14),
        back + perp * (r * 0.42),
        back - perp * (r * 0.38),
    ];
    painter.add(egui::Shape::convex_polygon(head, color, Stroke::NONE));
}

/// Paint a crisp `</>` code icon.
pub fn paint_code_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let st = Stroke::new(1.55, color);

    // Left `<`
    painter.line_segment(
        [Pos2::new(c.x - s * 0.22, c.y - s * 0.20), Pos2::new(c.x - s * 0.40, c.y)],
        st,
    );
    painter.line_segment(
        [Pos2::new(c.x - s * 0.40, c.y), Pos2::new(c.x - s * 0.22, c.y + s * 0.20)],
        st,
    );
    // Right `>`
    painter.line_segment(
        [Pos2::new(c.x + s * 0.22, c.y - s * 0.20), Pos2::new(c.x + s * 0.40, c.y)],
        st,
    );
    painter.line_segment(
        [Pos2::new(c.x + s * 0.40, c.y), Pos2::new(c.x + s * 0.22, c.y + s * 0.20)],
        st,
    );
    // Center `/`
    painter.line_segment(
        [Pos2::new(c.x + s * 0.08, c.y - s * 0.28), Pos2::new(c.x - s * 0.08, c.y + s * 0.28)],
        st,
    );
}

/// Paint an eye / eye-off outline icon for API key visibility toggle.
pub fn paint_eye_icon(painter: &egui::Painter, rect: Rect, color: Color32, revealed: bool) {
    let c = rect.center();
    let w = rect.width() * 0.42;
    let h = rect.height() * 0.26;
    let st = Stroke::new(1.4, color);

    let segs = 12;
    let top_pts: Vec<Pos2> = (0..=segs)
        .map(|i| {
            let t = i as f32 / segs as f32;
            let x = c.x - w + 2.0 * w * t;
            let y = c.y - h * (t * std::f32::consts::PI).sin();
            Pos2::new(x, y)
        })
        .collect();
    let bot_pts: Vec<Pos2> = (0..=segs)
        .map(|i| {
            let t = i as f32 / segs as f32;
            let x = c.x - w + 2.0 * w * t;
            let y = c.y + h * (t * std::f32::consts::PI).sin();
            Pos2::new(x, y)
        })
        .collect();
    painter.add(egui::Shape::line(top_pts, st));
    painter.add(egui::Shape::line(bot_pts, st));
    painter.circle_stroke(c, h * 0.62, Stroke::new(1.3, color));

    if revealed {
        painter.line_segment(
            [Pos2::new(c.x - w * 0.85, c.y + h * 1.15), Pos2::new(c.x + w * 0.85, c.y - h * 1.15)],
            Stroke::new(1.5, color),
        );
    }
}

/// Paint a crisp tiny rounded rectangular vector flag icon for the 8 supported streaming regions.
pub fn paint_region_flag_icon(painter: &egui::Painter, rect: Rect, code: &str) {
    let r = CornerRadius::same(2);
    let w = rect.width();
    let h = rect.height();
    let white = Color32::from_rgb(245, 247, 250);
    let red = Color32::from_rgb(220, 38, 38);
    let navy = Color32::from_rgb(1, 33, 105);

    match code.to_ascii_uppercase().as_str() {
        "IN" => {
            let h3 = h / 3.0;
            painter.rect_filled(
                Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + h3)),
                CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 },
                Color32::from_rgb(255, 153, 51),
            );
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.min.x, rect.min.y + h3), Pos2::new(rect.max.x, rect.min.y + 2.0 * h3)),
                CornerRadius::ZERO,
                white,
            );
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.min.x, rect.min.y + 2.0 * h3), rect.max),
                CornerRadius { nw: 0, ne: 0, sw: 2, se: 2 },
                Color32::from_rgb(19, 136, 8),
            );
            painter.circle_filled(rect.center(), (h * 0.12).max(1.2), Color32::from_rgb(0, 0, 128));
        }
        "US" => {
            painter.rect_filled(rect, r, white);
            let stripe_h = h / 7.0;
            for i in 0..4 {
                let y = rect.min.y + (i * 2) as f32 * stripe_h;
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(rect.min.x, y), Vec2::new(w, stripe_h)),
                    CornerRadius::ZERO,
                    Color32::from_rgb(185, 28, 44),
                );
            }
            painter.rect_filled(
                Rect::from_min_size(rect.min, Vec2::new(w * 0.45, h * 0.56)),
                CornerRadius { nw: 2, ne: 0, sw: 0, se: 0 },
                Color32::from_rgb(30, 58, 138),
            );
            painter.circle_filled(Pos2::new(rect.min.x + w * 0.22, rect.min.y + h * 0.28), 1.0, white);
        }
        "GB" => {
            painter.rect_filled(rect, r, navy);
            let c = rect.center();
            painter.line_segment([rect.left_top(), rect.right_bottom()], Stroke::new(2.0, white));
            painter.line_segment([rect.right_top(), rect.left_bottom()], Stroke::new(2.0, white));
            painter.rect_filled(
                Rect::from_center_size(c, Vec2::new(w, h * 0.28)),
                CornerRadius::ZERO,
                white,
            );
            painter.rect_filled(
                Rect::from_center_size(c, Vec2::new(w * 0.24, h)),
                CornerRadius::ZERO,
                white,
            );
            painter.rect_filled(
                Rect::from_center_size(c, Vec2::new(w, h * 0.16)),
                CornerRadius::ZERO,
                red,
            );
            painter.rect_filled(
                Rect::from_center_size(c, Vec2::new(w * 0.14, h)),
                CornerRadius::ZERO,
                red,
            );
        }
        "CA" => {
            let bw = w * 0.26;
            painter.rect_filled(rect, r, white);
            painter.rect_filled(
                Rect::from_min_size(rect.min, Vec2::new(bw, h)),
                CornerRadius { nw: 2, ne: 0, sw: 2, se: 0 },
                red,
            );
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(rect.max.x - bw, rect.min.y), Vec2::new(bw, h)),
                CornerRadius { nw: 0, ne: 2, sw: 0, se: 2 },
                red,
            );
            let c = rect.center();
            let leaf = vec![
                Pos2::new(c.x, c.y - h * 0.22),
                Pos2::new(c.x + w * 0.10, c.y),
                Pos2::new(c.x, c.y + h * 0.20),
                Pos2::new(c.x - w * 0.10, c.y),
            ];
            painter.add(egui::Shape::convex_polygon(leaf, red, Stroke::NONE));
        }
        "AU" => {
            painter.rect_filled(rect, r, navy);
            let cw = w * 0.44;
            let ch = h * 0.48;
            let canton = Rect::from_min_size(rect.min, Vec2::new(cw, ch));
            painter.rect_filled(
                Rect::from_center_size(canton.center(), Vec2::new(cw, ch * 0.30)),
                CornerRadius::ZERO,
                white,
            );
            painter.rect_filled(
                Rect::from_center_size(canton.center(), Vec2::new(cw * 0.26, ch)),
                CornerRadius::ZERO,
                white,
            );
            painter.rect_filled(
                Rect::from_center_size(canton.center(), Vec2::new(cw, ch * 0.16)),
                CornerRadius::ZERO,
                red,
            );
            painter.rect_filled(
                Rect::from_center_size(canton.center(), Vec2::new(cw * 0.14, ch)),
                CornerRadius::ZERO,
                red,
            );
            painter.circle_filled(Pos2::new(rect.min.x + w * 0.72, rect.min.y + h * 0.32), 0.9, white);
            painter.circle_filled(Pos2::new(rect.min.x + w * 0.80, rect.min.y + h * 0.62), 0.9, white);
            painter.circle_filled(Pos2::new(rect.min.x + w * 0.64, rect.min.y + h * 0.70), 0.9, white);
        }
        "JP" => {
            painter.rect_filled(rect, r, white);
            painter.circle_filled(rect.center(), h * 0.27, Color32::from_rgb(188, 0, 45));
        }
        "DE" => {
            let h3 = h / 3.0;
            painter.rect_filled(
                Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + h3)),
                CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 },
                Color32::from_rgb(18, 18, 22),
            );
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.min.x, rect.min.y + h3), Pos2::new(rect.max.x, rect.min.y + 2.0 * h3)),
                CornerRadius::ZERO,
                Color32::from_rgb(221, 0, 0),
            );
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.min.x, rect.min.y + 2.0 * h3), rect.max),
                CornerRadius { nw: 0, ne: 0, sw: 2, se: 2 },
                Color32::from_rgb(255, 206, 0),
            );
        }
        "FR" => {
            let w3 = w / 3.0;
            painter.rect_filled(
                Rect::from_min_size(rect.min, Vec2::new(w3, h)),
                CornerRadius { nw: 2, ne: 0, sw: 2, se: 0 },
                Color32::from_rgb(0, 85, 164),
            );
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(rect.min.x + w3, rect.min.y), Vec2::new(w3, h)),
                CornerRadius::ZERO,
                white,
            );
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(rect.min.x + 2.0 * w3, rect.min.y), Vec2::new(w3, h)),
                CornerRadius { nw: 0, ne: 2, sw: 0, se: 2 },
                Color32::from_rgb(239, 65, 53),
            );
        }
        _ => {
            painter.rect_filled(rect, r, Color32::from_rgb(55, 65, 81));
        }
    }

    painter.rect_stroke(
        rect,
        r,
        Stroke::new(0.6, Color32::from_rgba_unmultiplied(255, 255, 255, 42)),
        egui::StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_fill_uv_matching_2_to_3_returns_full_range() {
        let uv = aspect_fill_uv(Vec2::new(200.0, 300.0), Vec2::new(118.0, 177.0));
        assert_eq!(uv, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)));
    }

    #[test]
    fn aspect_fill_uv_wide_texture_crops_x_symmetrically() {
        let uv = aspect_fill_uv(Vec2::new(1600.0, 900.0), Vec2::new(200.0, 300.0));
        assert!((uv.min.y - 0.0).abs() < 1e-5);
        assert!((uv.max.y - 1.0).abs() < 1e-5);
        let expected_span = (2.0 / 3.0) / (16.0 / 9.0);
        let expected_pad = (1.0 - expected_span) * 0.5;
        assert!((uv.min.x - expected_pad).abs() < 1e-4);
        assert!((uv.max.x - (1.0 - expected_pad)).abs() < 1e-4);
    }

    #[test]
    fn aspect_fill_uv_tall_texture_crops_y_symmetrically() {
        let uv = aspect_fill_uv(Vec2::new(500.0, 1000.0), Vec2::new(200.0, 300.0));
        assert!((uv.min.x - 0.0).abs() < 1e-5);
        assert!((uv.max.x - 1.0).abs() < 1e-5);
        let expected_span = 0.5 / (2.0 / 3.0);
        let expected_pad = (1.0 - expected_span) * 0.5;
        assert!((uv.min.y - expected_pad).abs() < 1e-4);
        assert!((uv.max.y - (1.0 - expected_pad)).abs() < 1e-4);
    }

    #[test]
    fn aspect_fill_uv_zero_dimensions_fall_back_safely() {
        let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        assert_eq!(aspect_fill_uv(Vec2::ZERO, Vec2::new(118.0, 177.0)), full);
        assert_eq!(aspect_fill_uv(Vec2::new(200.0, 300.0), Vec2::ZERO), full);
        assert_eq!(aspect_fill_uv(Vec2::new(-10.0, 300.0), Vec2::new(118.0, 177.0)), full);
    }

    #[test]
    fn status_dot_colors_are_distinct_and_opaque() {
        let colors: Vec<Color32> = WatchStatus::ALL.into_iter().map(status_dot_color).collect();
        for (i, c) in colors.iter().enumerate() {
            assert_eq!(c.a(), 255, "status dot color must be fully opaque");
            for other in &colors[i + 1..] {
                assert_ne!(c, other, "each WatchStatus must have a distinct dot color");
            }
        }
    }

    #[test]
    fn placeholder_gradient_obeys_corner_radius_and_zero_radius() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(104.0, 156.0));
        let radius = 10.0;
        let ctx = egui::Context::default();
        let raw_input = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };

        // Rounded corners: zero vertices may lie in the outer corner triangles
        let mut out_rounded = ctx.run_ui(raw_input.clone(), |ui| {
            paint_placeholder_gradient(ui.painter(), rect, CornerRadius::same(10));
        });
        out_rounded.textures_delta.clear();
        let mut found_rounded_mesh = false;
        let corners = [
            (Pos2::new(rect.min.x + radius, rect.min.y + radius), true, true),
            (Pos2::new(rect.max.x - radius, rect.min.y + radius), false, true),
            (Pos2::new(rect.min.x + radius, rect.max.y - radius), true, false),
            (Pos2::new(rect.max.x - radius, rect.max.y - radius), false, false),
        ];
        for clipped in &out_rounded.shapes {
            if let egui::Shape::Mesh(mesh) = &clipped.shape {
                found_rounded_mesh = true;
                for v in &mesh.vertices {
                    for &(c, is_left, is_top) in &corners {
                        let in_x = if is_left { v.pos.x < c.x } else { v.pos.x > c.x };
                        let in_y = if is_top { v.pos.y < c.y } else { v.pos.y > c.y };
                        if in_x && in_y {
                            let dist = (v.pos - c).length();
                            assert!(
                                dist <= radius + 0.5,
                                "vertex {:?} protrudes outside rounded corner center {:?} (dist={dist})",
                                v.pos,
                                c
                            );
                        }
                    }
                }
            }
        }
        assert!(found_rounded_mesh, "expected rounded placeholder mesh");

        // Zero radius: exact rectangular corners (0,0) and (104,156) preserved
        let mut out_zero = ctx.run_ui(raw_input, |ui| {
            paint_placeholder_gradient(ui.painter(), rect, CornerRadius::ZERO);
        });
        out_zero.textures_delta.clear();
        let mut has_tl = false;
        let mut has_br = false;
        for clipped in &out_zero.shapes {
            if let egui::Shape::Mesh(mesh) = &clipped.shape {
                for v in &mesh.vertices {
                    if v.pos == rect.min {
                        has_tl = true;
                    }
                    if v.pos == rect.max {
                        has_br = true;
                    }
                }
            }
        }
        assert!(has_tl && has_br, "zero-radius gradient must keep exact corners");
    }
}
