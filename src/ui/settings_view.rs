use egui::{CornerRadius, Stroke};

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

#[derive(Debug, Clone)]
pub enum SettingsAction {
    ConnectGoogleDrive,
    DisconnectGoogleDrive,
    SyncNow,
    ExportJsonSaf,
    ImportJsonSaf,
    RefreshImdbDataset,
    SaveSettings,
}

pub fn render_settings_view(
    ui: &mut egui::Ui,
    settings: &mut AppSettings,
    drive_tokens: Option<&GoogleDriveTokens>,
    is_syncing: bool,
    imdb_count: usize,
) -> Option<SettingsAction> {
    let mut action: Option<SettingsAction> = None;

    // 1. Google Drive Bidirectional Sync Card
    section_card(ui, "Google Drive Cloud Sync", |ui| {
        if let Some(tokens) = drive_tokens {
            let email = if tokens.account_email.is_empty() {
                "Connected Google Account".to_string()
            } else {
                tokens.account_email.clone()
            };
            ui.horizontal(|ui| {
                theme::draw_badge(
                    ui,
                    "Connected",
                    theme::status_pill_colors(crate::models::WatchStatus::Completed).0,
                    theme::TEXT_SUCCESS,
                    theme::TEXT_SUCCESS,
                    11.5,
                );
                ui.label(
                    egui::RichText::new(email)
                        .color(theme::TEXT_PRIMARY)
                        .strong(),
                );
            });
            let synced_txt = if tokens.last_synced_at.is_empty() {
                "Not synced yet".to_string()
            } else {
                format!("Last synced: {}", tokens.last_synced_at)
            };
            ui.label(egui::RichText::new(synced_txt).color(theme::TEXT_MUTED).size(12.5));

            ui.add_space(6.0);
            if ui
                .checkbox(&mut settings.google_drive_auto_sync, "Auto-Sync on startup, resume & edits")
                .changed()
            {
                action = Some(SettingsAction::SaveSettings);
            }

            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if is_syncing {
                    ui.spinner();
                    ui.label(egui::RichText::new("Syncing...").color(theme::PRIMARY));
                } else if theme::gold_button(ui, "Sync Now").clicked() {
                    action = Some(SettingsAction::SyncNow);
                }
                if theme::glass_button(ui, "Disconnect").clicked() {
                    action = Some(SettingsAction::DisconnectGoogleDrive);
                }
            });
        } else {
            ui.label(
                egui::RichText::new(
                    "Connect Google Drive to sync CineVault's `cinevault_library.json` (v2) bidirectionally with desktop CineVault.",
                )
                .color(theme::TEXT_MUTED)
                .size(13.0),
            );
            ui.add_space(8.0);
            if theme::gold_button(ui, "Connect Google Drive").clicked() {
                action = Some(SettingsAction::ConnectGoogleDrive);
            }
        }
    });

    ui.add_space(12.0);

    // 2. Manual JSON Backup via Android Storage Access Framework (SAF)
    section_card(ui, "Backup & Restore (JSON v2)", |ui| {
        ui.label(
            egui::RichText::new("Export or import `ExportEnvelope` v2 JSON backups using Android Storage Access Framework.")
                .color(theme::TEXT_MUTED)
                .size(13.0),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if theme::gold_button(ui, "Export JSON Backup").clicked() {
                action = Some(SettingsAction::ExportJsonSaf);
            }
            if theme::glass_button(ui, "Import JSON Backup").clicked() {
                action = Some(SettingsAction::ImportJsonSaf);
            }
        });
    });

    ui.add_space(12.0);

    // 3. Streaming Region & IMDb Offline Ratings Dataset
    section_card(ui, "Metadata & Streaming Preferences", |ui| {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Streaming Region:")
                    .color(theme::TEXT_PRIMARY)
                    .size(13.5),
            );
            let before = settings.streaming_region.clone();
            egui::ComboBox::from_id_salt("streaming_region_combo")
                .selected_text(&settings.streaming_region)
                .width(180.0)
                .show_ui(ui, |ui| {
                    for &(code, label) in STREAMING_REGIONS {
                        ui.selectable_value(
                            &mut settings.streaming_region,
                            code.to_string(),
                            label,
                        );
                    }
                });
            if settings.streaming_region != before {
                action = Some(SettingsAction::SaveSettings);
            }
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!("IMDb Ratings Cache: {imdb_count} titles"))
                    .color(theme::TEXT_MUTED)
                    .size(13.0),
            );
            if theme::glass_button(ui, "Refresh IMDb Dataset").clicked() {
                action = Some(SettingsAction::RefreshImdbDataset);
            }
        });
    });

    ui.add_space(12.0);

    // 4. Developer Options (OFF by default)
    section_card(ui, "Developer Options", |ui| {
        if ui
            .checkbox(
                &mut settings.developer_options_enabled,
                "Enable Developer Options (Custom API Keys & OAuth Client ID)",
            )
            .changed()
        {
            action = Some(SettingsAction::SaveSettings);
        }

        if settings.developer_options_enabled {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("CineVault works 100% keyless by default. Optional keys unlock extra RT/Metacritic/TMDB enrichment.")
                    .color(theme::TEXT_MUTED)
                    .size(12.0),
            );
            ui.add_space(6.0);

            ui.label(egui::RichText::new("OMDB_API_KEY").color(theme::TEXT_NAV_INACTIVE).size(12.5));
            ui.add(
                egui::TextEdit::singleline(&mut settings.omdb_api_key)
                    .password(true)
                    .hint_text("Optional OMDb key")
                    .desired_width(ui.available_width()),
            );

            ui.add_space(6.0);
            ui.label(egui::RichText::new("TMDB_API_KEY").color(theme::TEXT_NAV_INACTIVE).size(12.5));
            ui.add(
                egui::TextEdit::singleline(&mut settings.tmdb_api_key)
                    .password(true)
                    .hint_text("Optional TMDB v3 key")
                    .desired_width(ui.available_width()),
            );

            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("Android Google OAuth Client ID")
                    .color(theme::TEXT_NAV_INACTIVE)
                    .size(12.5),
            );
            ui.add(
                egui::TextEdit::singleline(&mut settings.google_client_id)
                    .hint_text("xxxx.apps.googleusercontent.com")
                    .desired_width(ui.available_width()),
            );

            ui.add_space(8.0);
            if theme::gold_button(ui, "Save Developer Settings").clicked() {
                action = Some(SettingsAction::SaveSettings);
            }
        }
    });

    action
}

fn section_card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(theme::BG_CARD)
        .stroke(Stroke::new(1.0, theme::BORDER_CARD))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(title)
                    .color(theme::PRIMARY)
                    .strong()
                    .size(15.5),
            );
            ui.add_space(8.0);
            add_contents(ui);
        });
}
