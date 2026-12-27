use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Vec2};

use crate::config::AppSettings;
use crate::google_drive::GoogleDriveTokens;
use crate::ui::theme;

const STREAMING_REGIONS: &[(&str, &str)] = &[
    ("US", "United States (US)"),
    ("GB", "United Kingdom (GB)"),
    ("CA", "Canada (CA)"),
    ("AU", "Australia (AU)"),
    ("IN", "India (IN)"),
    ("JP", "Japan (JP)"),
    ("DE", "Germany (DE)"),
    ("FR", "France (FR)"),
];

const HERO_BADGE_BG: Color32 = Color32::from_rgb(26, 30, 41); // #1A1E29
const HERO_BADGE_BORDER: Color32 = Color32::from_rgb(42, 47, 61); // #2A2F3D
const PILL_SURFACE_BG: Color32 = Color32::from_rgb(21, 25, 35); // #151923
const PILL_SURFACE_HOVER: Color32 = Color32::from_rgb(30, 36, 50); // #1E2432
const PILL_SURFACE_BORDER: Color32 = Color32::from_rgb(45, 51, 66); // #2D3342
const DISC_PILL_BG: Color32 = Color32::from_rgb(25, 29, 40); // #191D28
const DISC_PILL_BORDER: Color32 = Color32::from_rgb(46, 52, 68); // #2E3444
const PLACEHOLDER_COLOR: Color32 = Color32::from_rgb(107, 114, 128); // #6B7280

#[derive(Debug, Clone)]
pub enum SettingsAction {
    GoBack,
    ConnectGoogleDrive,
    DisconnectGoogleDrive,
    SyncNow,
    ExportJsonSaf,
    ImportJsonSaf,
    RefreshImdbDataset,
    CheckForUpdates,
    SaveSettings,
}

/// Format an integer count with ASCII comma thousands separators (e.g. `1747641 -> "1,747,641"`).
pub fn format_with_commas(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn render_settings_view(
    ui: &mut egui::Ui,
    settings: &mut AppSettings,
    drive_tokens: Option<&GoogleDriveTokens>,
    is_syncing: bool,
    last_sync_error: Option<&str>,
    local_count: usize,
    imdb_count: usize,
) -> Option<SettingsAction> {
    let mut action: Option<SettingsAction> = None;

    let region_menu_id = egui::Id::unique("settings_region_menu_open");
    let omdb_reveal_id = egui::Id::unique("settings_omdb_revealed");
    let tmdb_reveal_id = egui::Id::unique("settings_tmdb_revealed");

    let mut region_menu_open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(region_menu_id))
        .unwrap_or(false);
    let mut omdb_revealed = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(omdb_reveal_id))
        .unwrap_or(false);
    let mut tmdb_revealed = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(tmdb_reveal_id))
        .unwrap_or(false);

    let mut region_pill_rect = Rect::NOTHING;
    let mut region_opened_this_frame = false;

    // 1. Page Header Row (Back Arrow + Bold "Settings")
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (back_rect, back_resp) =
            ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
        let back_color = if back_resp.hovered() {
            theme::TEXT_PRIMARY
        } else {
            theme::TEXT_HERO_EYEBROW
        };
        theme::paint_back_arrow_icon(
            ui.painter(),
            Rect::from_center_size(back_rect.center(), Vec2::splat(20.0)),
            back_color,
        );
        if back_resp.clicked() {
            action = Some(SettingsAction::GoBack);
        }

        ui.label(
            egui::RichText::new("Settings")
                .color(theme::TEXT_PRIMARY)
                .strong()
                .size(23.0),
        );
    });

    ui.add_space(12.0);

    // 2. Hero Google Drive Sync Hub Card (with signature top/bottom amber edge glow)
    render_drive_hero_card(
        ui,
        settings,
        drive_tokens,
        is_syncing,
        last_sync_error,
        local_count,
        &mut action,
    );

    ui.add_space(18.0);

    // 3. BACKUP & RESTORE 2-Column Bento Grid
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("BACKUP & RESTORE")
                .color(theme::TEXT_MUTED)
                .strong()
                .size(11.0),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new("JSON v2")
                    .color(theme::TEXT_MUTED)
                    .size(11.0),
            );
        });
    });
    ui.add_space(8.0);

    let gap = 10.0;
    let avail_w = ui.available_width();
    let tile_w = ((avail_w - gap) * 0.5).max(120.0);
    let tile_h = 114.0;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        if render_backup_tile(
            ui,
            "settings_export_tile",
            tile_w,
            tile_h,
            true,
            "Export Backup",
            Some(("Android SAF", "JSON v2")),
            None,
        ) {
            action = Some(SettingsAction::ExportJsonSaf);
        }
        if render_backup_tile(
            ui,
            "settings_import_tile",
            tile_w,
            tile_h,
            false,
            "Import Backup",
            None,
            Some("Restore backup file"),
        ) {
            action = Some(SettingsAction::ImportJsonSaf);
        }
    });

    ui.add_space(18.0);

    // 4. METADATA & STREAMING Grouped Card
    ui.label(
        egui::RichText::new("METADATA & STREAMING")
            .color(theme::TEXT_MUTED)
            .strong()
            .size(11.0),
    );
    ui.add_space(8.0);

    egui::Frame::NONE
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::ZERO)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Row 1: Streaming Region
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (well_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                        theme::paint_icon_well(ui.painter(), well_rect, false);
                        theme::paint_globe_icon(
                            ui.painter(),
                            Rect::from_center_size(well_rect.center(), Vec2::splat(20.0)),
                            theme::TEXT_HERO_EYEBROW,
                        );

                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                egui::RichText::new("Streaming Region")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(14.0),
                            );
                            ui.label(
                                egui::RichText::new("Regional watch providers")
                                    .color(theme::TEXT_MUTED)
                                    .size(11.5),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let code = settings.streaming_region.as_str();
                            let code_galley = ui.painter().layout_no_wrap(
                                code.to_string(),
                                egui::FontId::proportional(12.5),
                                theme::TEXT_PRIMARY,
                            );
                            let pill_w = (10.0 + 18.0 + 6.0 + code_galley.size().x + 6.0 + 10.0 + 10.0).max(74.0);
                            let pill_h = 32.0;
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(pill_w, pill_h), Sense::click());
                            region_pill_rect = rect;

                            let bg = if resp.hovered() || region_menu_open {
                                PILL_SURFACE_HOVER
                            } else {
                                PILL_SURFACE_BG
                            };
                            let border = if region_menu_open {
                                theme::PRIMARY
                            } else {
                                PILL_SURFACE_BORDER
                            };
                            ui.painter()
                                .rect_filled(rect, CornerRadius::same(255), bg);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(255),
                                Stroke::new(1.0, border),
                                egui::StrokeKind::Inside,
                            );

                            let flag_rect = Rect::from_center_size(
                                Pos2::new(rect.min.x + 19.0, rect.center().y),
                                Vec2::new(18.0, 12.0),
                            );
                            theme::paint_region_flag_icon(ui.painter(), flag_rect, code);

                            ui.painter().galley(
                                Pos2::new(
                                    flag_rect.max.x + 6.0,
                                    rect.center().y - code_galley.size().y * 0.5,
                                ),
                                code_galley,
                                theme::TEXT_PRIMARY,
                            );
                            let chev_rect = Rect::from_center_size(
                                Pos2::new(rect.max.x - 13.0, rect.center().y + 0.5),
                                Vec2::splat(9.0),
                            );
                            theme::paint_chevron_down_icon(
                                ui.painter(),
                                chev_rect,
                                theme::TEXT_MUTED,
                            );

                            if resp.clicked() {
                                region_menu_open = !region_menu_open;
                                if region_menu_open {
                                    region_opened_this_frame = true;
                                }
                            }
                        });
                    });
                });

            // Hairline divider between rows
            paint_full_divider(ui);

            // Row 2: IMDb Ratings Cache
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (well_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                        theme::paint_icon_well(ui.painter(), well_rect, true);
                        theme::paint_database_star_icon(
                            ui.painter(),
                            Rect::from_center_size(well_rect.center(), Vec2::splat(20.0)),
                            theme::PRIMARY,
                        );

                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                egui::RichText::new("IMDb Ratings Cache")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(14.0),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} titles cached",
                                    format_with_commas(imdb_count)
                                ))
                                .color(theme::TEXT_MUTED)
                                .size(11.5),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label_galley = ui.painter().layout_no_wrap(
                                "Refresh".to_string(),
                                egui::FontId::proportional(12.0),
                                theme::TEXT_PRIMARY,
                            );
                            let btn_w = (11.0 + 13.0 + 6.0 + label_galley.size().x + 12.0).max(84.0);
                            let btn_h = 31.0;
                            let (btn_rect, btn_resp) =
                                ui.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());
                            let bg = if btn_resp.hovered() {
                                PILL_SURFACE_HOVER
                            } else {
                                PILL_SURFACE_BG
                            };
                            ui.painter()
                                .rect_filled(btn_rect, CornerRadius::same(255), bg);
                            ui.painter().rect_stroke(
                                btn_rect,
                                CornerRadius::same(255),
                                Stroke::new(1.0, PILL_SURFACE_BORDER),
                                egui::StrokeKind::Inside,
                            );
                            let icon_rect = Rect::from_center_size(
                                Pos2::new(btn_rect.min.x + 17.5, btn_rect.center().y),
                                Vec2::splat(13.0),
                            );
                            theme::paint_refresh_icon(
                                ui.painter(),
                                icon_rect,
                                theme::TEXT_NAV_INACTIVE,
                            );
                            ui.painter().galley(
                                Pos2::new(
                                    icon_rect.max.x + 6.0,
                                    btn_rect.center().y - label_galley.size().y * 0.5,
                                ),
                                label_galley,
                                theme::TEXT_PRIMARY,
                            );
                            if btn_resp.clicked() {
                                action = Some(SettingsAction::RefreshImdbDataset);
                            }
                        });
                    });
                });

            // Hairline divider before App Updates row
            paint_full_divider(ui);

            // Row 3: App Version & Manual Update Check
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (well_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                        theme::paint_icon_well(ui.painter(), well_rect, false);
                        theme::paint_refresh_icon(
                            ui.painter(),
                            Rect::from_center_size(well_rect.center(), Vec2::splat(17.0)),
                            theme::PRIMARY,
                        );

                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                egui::RichText::new("App Updates")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(14.0),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "Current version v{}",
                                    crate::updater::CURRENT_APP_VERSION
                                ))
                                .color(theme::TEXT_MUTED)
                                .size(11.5),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label_galley = ui.painter().layout_no_wrap(
                                "Check for Updates".to_string(),
                                egui::FontId::proportional(12.0),
                                theme::TEXT_PRIMARY,
                            );
                            let btn_w = (12.0 + label_galley.size().x + 12.0).max(118.0);
                            let btn_h = 31.0;
                            let (btn_rect, btn_resp) =
                                ui.allocate_exact_size(Vec2::new(btn_w, btn_h), Sense::click());
                            let bg = if btn_resp.hovered() {
                                PILL_SURFACE_HOVER
                            } else {
                                PILL_SURFACE_BG
                            };
                            ui.painter()
                                .rect_filled(btn_rect, CornerRadius::same(255), bg);
                            ui.painter().rect_stroke(
                                btn_rect,
                                CornerRadius::same(255),
                                Stroke::new(1.0, PILL_SURFACE_BORDER),
                                egui::StrokeKind::Inside,
                            );
                            ui.painter().galley(
                                Pos2::new(
                                    btn_rect.center().x - label_galley.size().x * 0.5,
                                    btn_rect.center().y - label_galley.size().y * 0.5,
                                ),
                                label_galley,
                                theme::TEXT_PRIMARY,
                            );
                            if btn_resp.clicked() {
                                action = Some(SettingsAction::CheckForUpdates);
                            }
                        });
                    });
                });
        });

    ui.add_space(18.0);

    // 5. ADVANCED / Developer Options Grouped Card
    ui.label(
        egui::RichText::new("ADVANCED")
            .color(theme::TEXT_MUTED)
            .strong()
            .size(11.0),
    );
    ui.add_space(8.0);

    egui::Frame::NONE
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Top row: icon well + title/subtitle + gold toggle switch
            ui.horizontal(|ui| {
                let (well_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                theme::paint_icon_well(ui.painter(), well_rect, false);
                theme::paint_code_icon(
                    ui.painter(),
                    Rect::from_center_size(well_rect.center(), Vec2::splat(19.0)),
                    theme::TEXT_HERO_EYEBROW,
                );

                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        egui::RichText::new("Developer Options")
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(14.0),
                    );
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.label(
                            egui::RichText::new("Keyless by default")
                                .color(theme::TEXT_MUTED)
                                .size(11.5),
                        );
                        theme::paint_dot_separator(ui, theme::TEXT_MUTED);
                        ui.label(
                            egui::RichText::new("Optional API keys")
                                .color(theme::TEXT_MUTED)
                                .size(11.5),
                        );
                    });
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::gold_toggle_switch(ui, &mut settings.developer_options_enabled)
                        .changed()
                    {
                        action = Some(SettingsAction::SaveSettings);
                    }
                });
            });

            // Expanded API Key Fields
            if settings.developer_options_enabled {
                ui.add_space(12.0);
                paint_full_divider(ui);
                ui.add_space(12.0);

                if render_api_key_input(
                    ui,
                    "settings_omdb_key",
                    "OMDB_API_KEY",
                    "Optional OMDb key",
                    &mut settings.omdb_api_key,
                    Some(&mut omdb_revealed),
                ) {
                    action = Some(SettingsAction::SaveSettings);
                }

                ui.add_space(10.0);

                if render_api_key_input(
                    ui,
                    "settings_tmdb_key",
                    "TMDB_API_KEY",
                    "Optional TMDB v3 key",
                    &mut settings.tmdb_api_key,
                    Some(&mut tmdb_revealed),
                ) {
                    action = Some(SettingsAction::SaveSettings);
                }

                ui.add_space(10.0);

                if render_api_key_input(
                    ui,
                    "settings_oauth_client_id",
                    "OAuth Client ID",
                    "Android Google Client ID",
                    &mut settings.google_client_id,
                    None,
                ) {
                    action = Some(SettingsAction::SaveSettings);
                }
            }
        });

    // Bottom scroll padding so the lowest input clears the fixed bottom nav bar cleanly
    ui.add_space(20.0);

    // 6. Custom Dark Streaming Region Dropdown Popup
    if region_menu_open && region_pill_rect != Rect::NOTHING {
        let menu_w = 210.0;
        let screen = ui.ctx().content_rect();
        let x = (region_pill_rect.max.x - menu_w)
            .clamp(screen.min.x + 8.0, (screen.max.x - menu_w - 8.0).max(screen.min.x + 8.0));
        let y = (region_pill_rect.max.y + 4.0).min(screen.max.y - 260.0);

        let area_resp = egui::Area::new(egui::Id::unique("settings_region_dropdown_popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(x, y))
            .show(ui.ctx(), |ui| {
                egui::Frame::NONE
                    .fill(PILL_SURFACE_BG)
                    .stroke(Stroke::new(1.0, PILL_SURFACE_BORDER))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(menu_w - 12.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for &(code, full_label) in STREAMING_REGIONS {
                            let selected = settings.streaming_region.eq_ignore_ascii_case(code);
                            let (row_rect, row_resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 34.0),
                                Sense::click(),
                            );
                            if row_resp.hovered() || selected {
                                ui.painter().rect_filled(
                                    row_rect,
                                    CornerRadius::same(6),
                                    if selected {
                                        Color32::from_rgba_unmultiplied(232, 176, 75, 28)
                                    } else {
                                        theme::BG_CARD_HOVER
                                    },
                                );
                            }
                            let flag_rect = Rect::from_center_size(
                                Pos2::new(row_rect.min.x + 17.0, row_rect.center().y),
                                Vec2::new(18.0, 12.0),
                            );
                            theme::paint_region_flag_icon(ui.painter(), flag_rect, code);
                            ui.painter().text(
                                Pos2::new(flag_rect.max.x + 8.0, row_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                full_label,
                                egui::FontId::proportional(12.5),
                                if selected {
                                    theme::PRIMARY
                                } else {
                                    theme::TEXT_NAV_INACTIVE
                                },
                            );
                            if selected {
                                let chk_rect = Rect::from_center_size(
                                    Pos2::new(row_rect.max.x - 14.0, row_rect.center().y),
                                    Vec2::splat(11.0),
                                );
                                theme::paint_check_icon(ui.painter(), chk_rect, theme::PRIMARY);
                            }
                            if row_resp.clicked() {
                                settings.streaming_region = code.to_string();
                                region_menu_open = false;
                                action = Some(SettingsAction::SaveSettings);
                            }
                        }
                    });
            });

        if !region_opened_this_frame && area_resp.response.clicked_elsewhere() {
            region_menu_open = false;
        }
    }

    // Persist transient UI flags in egui temp data
    ui.ctx().data_mut(|d| {
        d.insert_temp(region_menu_id, region_menu_open);
        d.insert_temp(omdb_reveal_id, omdb_revealed);
        d.insert_temp(tmdb_reveal_id, tmdb_revealed);
    });

    action
}

fn render_drive_hero_card(
    ui: &mut egui::Ui,
    settings: &mut AppSettings,
    drive_tokens: Option<&GoogleDriveTokens>,
    is_syncing: bool,
    last_sync_error: Option<&str>,
    local_count: usize,
    action: &mut Option<SettingsAction>,
) {
    let rounding = CornerRadius::same(16);
    let inner = egui::Frame::NONE
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(232, 176, 75, 45)))
        .corner_radius(rounding)
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Top Row: Drive Icon Badge + Title/Subtitle + Status Pill
            ui.horizontal(|ui| {
                let (badge_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter()
                    .rect_filled(badge_rect, CornerRadius::same(10), HERO_BADGE_BG);
                ui.painter().rect_stroke(
                    badge_rect,
                    CornerRadius::same(10),
                    Stroke::new(1.0, HERO_BADGE_BORDER),
                    egui::StrokeKind::Inside,
                );
                theme::paint_google_drive_icon(
                    ui.painter(),
                    Rect::from_center_size(badge_rect.center(), Vec2::splat(22.0)),
                );

                ui.add_space(4.0);

                let connected = drive_tokens.is_some();
                let pill_text = if connected { "Connected" } else { "Disconnected" };
                let pill_fg = if connected {
                    Color32::from_rgb(134, 239, 172) // #86EFAC
                } else {
                    theme::TEXT_HERO_EYEBROW // #CBD5E1
                };
                let pill_galley = ui.painter().layout_no_wrap(
                    pill_text.to_string(),
                    egui::FontId::proportional(11.0),
                    pill_fg,
                );
                let pill_w = 10.0 + 6.0 + 6.0 + pill_galley.size().x + 10.0;
                let pill_h = 25.0;

                // Middle flex column
                let mid_w = (ui.available_width() - pill_w - 8.0).max(90.0);
                ui.allocate_ui(Vec2::new(mid_w, 40.0), |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            egui::RichText::new("Google Drive Sync")
                                .color(theme::TEXT_PRIMARY)
                                .strong()
                                .size(15.5),
                        );
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            ui.label(
                                egui::RichText::new("Bidirectional sync")
                                    .color(theme::TEXT_MUTED)
                                    .size(11.0),
                            );
                            theme::paint_dot_separator(ui, theme::TEXT_MUTED);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new("cinevault_library.json (v2)")
                                        .color(theme::TEXT_MUTED)
                                        .size(11.0),
                                )
                                .truncate(),
                            );
                        });
                    });
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (pill_rect, _) =
                        ui.allocate_exact_size(Vec2::new(pill_w, pill_h), Sense::hover());
                    let (p_bg, p_border, dot_c) = if connected {
                        (
                            Color32::from_rgba_unmultiplied(34, 197, 94, 24),
                            Color32::from_rgba_unmultiplied(34, 197, 94, 70),
                            Color32::from_rgb(34, 197, 94),
                        )
                    } else {
                        (DISC_PILL_BG, DISC_PILL_BORDER, theme::TEXT_MUTED)
                    };
                    ui.painter()
                        .rect_filled(pill_rect, CornerRadius::same(255), p_bg);
                    ui.painter().rect_stroke(
                        pill_rect,
                        CornerRadius::same(255),
                        Stroke::new(1.0, p_border),
                        egui::StrokeKind::Inside,
                    );
                    let dot_pos = Pos2::new(pill_rect.min.x + 12.0, pill_rect.center().y);
                    ui.painter().circle_filled(dot_pos, 3.0, dot_c);
                    ui.painter().galley(
                        Pos2::new(
                            dot_pos.x + 7.5,
                            pill_rect.center().y - pill_galley.size().y * 0.5,
                        ),
                        pill_galley,
                        pill_fg,
                    );
                });
            });

            ui.add_space(14.0);

            // Action Area
            if let Some(tokens) = drive_tokens {
                let email = if tokens.account_email.is_empty() {
                    "Connected Google Account"
                } else {
                    tokens.account_email.as_str()
                };
                ui.label(
                    egui::RichText::new(email)
                        .color(theme::TEXT_PRIMARY)
                        .strong()
                        .size(12.5),
                );
                let synced_txt = if tokens.last_synced_at.is_empty() {
                    "Not synced yet".to_string()
                } else {
                    format!("Last synced: {}", tokens.last_synced_at)
                };
                ui.label(
                    egui::RichText::new(synced_txt)
                        .color(theme::TEXT_MUTED)
                        .size(11.5),
                );
                let counts_txt = match tokens.last_remote_count {
                    Some(remote) => format!("Local: {local_count} | Last remote: {remote}"),
                    None => format!("Local: {local_count} | Last remote: -"),
                };
                ui.label(
                    egui::RichText::new(counts_txt)
                        .color(theme::TEXT_MUTED)
                        .size(11.5),
                );
                let persisted_err = last_sync_error
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        tokens
                            .last_sync_error
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                    });
                if let Some(err) = persisted_err {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!("Sync error: {err}"))
                            .color(theme::TEXT_DANGER)
                            .size(11.5),
                    );
                }
                ui.add_space(10.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if is_syncing {
                        ui.spinner();
                        ui.label(
                            egui::RichText::new("Syncing...")
                                .color(theme::PRIMARY)
                                .strong()
                                .size(13.0),
                        );
                    } else {
                        let sync_btn = egui::Button::new(
                            egui::RichText::new("Sync Now")
                                .color(theme::PRIMARY_TEXT)
                                .strong()
                                .size(13.5),
                        )
                        .fill(theme::PRIMARY)
                        .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                        .corner_radius(CornerRadius::same(255))
                        .min_size(Vec2::new(124.0, 38.0));
                        if ui.add(sync_btn).clicked() {
                            *action = Some(SettingsAction::SyncNow);
                        }
                    }

                    let disc_btn = egui::Button::new(
                        egui::RichText::new("Disconnect")
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(13.0),
                    )
                    .fill(PILL_SURFACE_BG)
                    .stroke(Stroke::new(1.0, PILL_SURFACE_BORDER))
                    .corner_radius(CornerRadius::same(255))
                    .min_size(Vec2::new(112.0, 38.0));
                    if ui.add(disc_btn).clicked() {
                        *action = Some(SettingsAction::DisconnectGoogleDrive);
                    }
                });
            } else {
                let cta_w = ui.available_width();
                let cta_h = 43.0;
                let (cta_rect, cta_resp) =
                    ui.allocate_exact_size(Vec2::new(cta_w, cta_h), Sense::click());
                let bg = if cta_resp.hovered() || cta_resp.is_pointer_button_down_on() {
                    theme::PRIMARY_HOVER
                } else {
                    theme::PRIMARY
                };
                ui.painter()
                    .rect_filled(cta_rect, CornerRadius::same(255), bg);
                ui.painter().text(
                    cta_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Connect Google Drive",
                    egui::FontId::proportional(14.0),
                    theme::PRIMARY_TEXT,
                );
                if cta_resp.clicked() {
                    *action = Some(SettingsAction::ConnectGoogleDrive);
                }
            }

            ui.add_space(14.0);
            paint_full_divider(ui);
            ui.add_space(12.0);

            // Auto-sync Toggle Row (always visible in both Connected & Disconnected states)
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        egui::RichText::new("Auto-sync library")
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(13.5),
                    );
                    ui.label(
                        egui::RichText::new("Startup, resume & edits")
                            .color(theme::TEXT_MUTED)
                            .size(11.5),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::gold_toggle_switch(ui, &mut settings.google_drive_auto_sync)
                        .changed()
                    {
                        *action = Some(SettingsAction::SaveSettings);
                    }
                });
            });
        });

    // Paint subtle signature amber-gold edge glow along top-center and bottom-center rim
    let r = inner.response.rect;
    let p = ui.painter();
    let mid_x = r.center().x;
    for (i, alpha) in [(0.0f32, 130u8), (0.06, 95), (0.14, 52), (0.24, 22)] {
        let half_w = (r.width() * (0.14 + i * 1.15)).min(r.width() * 0.44);
        let st = Stroke::new(1.2, Color32::from_rgba_unmultiplied(232, 176, 75, alpha));
        p.line_segment(
            [Pos2::new(mid_x - half_w, r.min.y + 0.5), Pos2::new(mid_x + half_w, r.min.y + 0.5)],
            st,
        );
        p.line_segment(
            [Pos2::new(mid_x - half_w, r.max.y - 0.5), Pos2::new(mid_x + half_w, r.max.y - 0.5)],
            st,
        );
    }
    // Soft inward translucent amber atmospheric bands directly inside top & bottom center
    for layer in 0..3 {
        let y_off = 1.5 + layer as f32 * 4.5;
        let half_w = r.width() * (0.34 - layer as f32 * 0.05);
        let alpha = 16u8.saturating_sub(layer as u8 * 5);
        let st = Stroke::new(4.0, Color32::from_rgba_unmultiplied(232, 176, 75, alpha));
        p.line_segment(
            [Pos2::new(mid_x - half_w, r.min.y + y_off), Pos2::new(mid_x + half_w, r.min.y + y_off)],
            st,
        );
        p.line_segment(
            [Pos2::new(mid_x - half_w, r.max.y - y_off), Pos2::new(mid_x + half_w, r.max.y - y_off)],
            st,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_backup_tile(
    ui: &mut egui::Ui,
    id_salt: &str,
    width: f32,
    height: f32,
    is_export: bool,
    title: &str,
    dotted_subtitle: Option<(&str, &str)>,
    plain_subtitle: Option<&str>,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let _ = id_salt;
    let bg = if resp.hovered() {
        theme::BG_CARD_HOVER
    } else {
        theme::BG_CARD
    };
    let rounding = CornerRadius::same(14);
    ui.painter().rect_filled(rect, rounding, bg);
    ui.painter().rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    let pad = 14.0;
    let well_rect = Rect::from_min_size(Pos2::new(rect.min.x + pad, rect.min.y + pad), Vec2::splat(36.0));
    theme::paint_icon_well(ui.painter(), well_rect, is_export);
    let icon_rect = Rect::from_center_size(well_rect.center(), Vec2::splat(19.0));
    if is_export {
        theme::paint_export_tray_icon(ui.painter(), icon_rect, theme::PRIMARY);
    } else {
        theme::paint_import_tray_icon(ui.painter(), icon_rect, theme::TEXT_HERO_EYEBROW);
    }

    let title_y = well_rect.max.y + 12.0;
    let title_galley = ui.painter().layout_no_wrap(
        title.to_string(),
        egui::FontId::proportional(14.0),
        theme::TEXT_PRIMARY,
    );
    ui.painter()
        .galley(Pos2::new(rect.min.x + pad, title_y), title_galley, theme::TEXT_PRIMARY);

    let sub_y = title_y + 21.0;
    let sub_font = egui::FontId::proportional(11.0);
    if let Some((left, right)) = dotted_subtitle {
        let g1 = ui
            .painter()
            .layout_no_wrap(left.to_string(), sub_font.clone(), theme::TEXT_MUTED);
        let g1_w = g1.size().x;
        let g1_h = g1.size().y;
        ui.painter()
            .galley(Pos2::new(rect.min.x + pad, sub_y), g1, theme::TEXT_MUTED);
        let dot_x = rect.min.x + pad + g1_w + 5.5;
        ui.painter()
            .circle_filled(Pos2::new(dot_x, sub_y + g1_h * 0.5 + 0.5), 1.3, theme::TEXT_MUTED);
        let g2 = ui
            .painter()
            .layout_no_wrap(right.to_string(), sub_font, theme::TEXT_MUTED);
        ui.painter()
            .galley(Pos2::new(dot_x + 5.5, sub_y), g2, theme::TEXT_MUTED);
    } else if let Some(sub) = plain_subtitle {
        ui.painter().text(
            Pos2::new(rect.min.x + pad, sub_y),
            egui::Align2::LEFT_TOP,
            sub,
            sub_font,
            theme::TEXT_MUTED,
        );
    }

    resp.clicked()
}

fn render_api_key_input(
    ui: &mut egui::Ui,
    id_key: &str,
    label: &str,
    placeholder: &str,
    value: &mut String,
    revealed_opt: Option<&mut bool>,
) -> bool {
    let mut changed_or_blurred = false;

    ui.label(
        egui::RichText::new(label)
            .color(theme::TEXT_MUTED)
            .size(11.0),
    );
    ui.add_space(4.0);

    let input_w = ui.available_width();
    let input_h = 39.0;
    let (input_rect, _) = ui.allocate_exact_size(Vec2::new(input_w, input_h), Sense::hover());
    ui.painter()
        .rect_filled(input_rect, CornerRadius::same(9), theme::BG_INPUT);
    ui.painter().rect_stroke(
        input_rect,
        CornerRadius::same(9),
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    let inner_rect = input_rect.shrink2(Vec2::new(12.0, 4.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );

    let is_password = revealed_opt.as_ref().is_some_and(|r| !**r);
    let eye_reserve = if revealed_opt.is_some() { 30.0 } else { 2.0 };
    let text_w = (inner_rect.width() - eye_reserve).max(60.0);

    let resp = child.add(
        egui::TextEdit::singleline(value)
            .id(egui::Id::unique(id_key))
            .password(is_password)
            .hint_text(
                egui::RichText::new(placeholder)
                    .color(PLACEHOLDER_COLOR)
                    .size(12.5),
            )
            .text_color(theme::TEXT_PRIMARY)
            .frame(egui::Frame::NONE)
            .font(egui::FontId::proportional(12.5))
            .desired_width(text_w),
    );

    if resp.changed() || resp.lost_focus() {
        changed_or_blurred = true;
    }

    if let Some(revealed) = revealed_opt {
        let (eye_rect, eye_resp) =
            child.allocate_exact_size(Vec2::new(26.0, 26.0), Sense::click());
        let eye_color = if eye_resp.hovered() {
            theme::TEXT_PRIMARY
        } else {
            theme::TEXT_MUTED
        };
        theme::paint_eye_icon(
            child.painter(),
            Rect::from_center_size(eye_rect.center(), Vec2::new(18.0, 14.0)),
            eye_color,
            *revealed,
        );
        if eye_resp.clicked() {
            *revealed = !*revealed;
        }
    }

    changed_or_blurred
}

fn paint_full_divider(ui: &mut egui::Ui) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(rect.min.x, rect.center().y), Pos2::new(rect.max.x, rect.center().y)],
        Stroke::new(1.0, theme::BORDER_SUBTLE),
    );
}
