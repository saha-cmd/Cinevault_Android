use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use egui::{Color32, CornerRadius, Rect, Sense, Stroke, Vec2};

use crate::ui::theme;
use crate::updater::{CURRENT_APP_VERSION, UpdateRelease};

#[derive(Debug, Clone)]
pub enum UpdateModalPhase {
    Prompt,
    Downloading {
        downloaded: u64,
        total: Option<u64>,
    },
    ReadyToInstall {
        apk_path: PathBuf,
        status_note: Option<String>,
    },
    Error {
        message: String,
    },
}

pub struct UpdateModalState {
    pub release: UpdateRelease,
    pub phase: UpdateModalPhase,
    pub cancel_flag: Option<Arc<AtomicBool>>,
    pub cached_apk_path: Option<PathBuf>,
}

impl UpdateModalState {
    pub fn new(release: UpdateRelease, cached_apk_path: Option<PathBuf>) -> Self {
        Self {
            release,
            phase: UpdateModalPhase::Prompt,
            cancel_flag: None,
            cached_apk_path,
        }
    }
}

#[derive(Debug, Clone)]
pub enum UpdateModalAction {
    StartDownload,
    CancelDownload,
    InstallNow(PathBuf),
    OpenReleasePage(String),
    RemindLater,
    SkipVersion,
    Close,
}

fn format_mb(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    format!("{mb:.1} MB")
}

fn format_date_short(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 10 {
        trimmed[..10].to_string()
    } else {
        String::new()
    }
}

pub fn render_update_modal(
    ctx: &egui::Context,
    state: &UpdateModalState,
) -> Option<UpdateModalAction> {
    let mut action: Option<UpdateModalAction> = None;
    let screen = ctx.content_rect();

    // Dimmed backdrop scrim on Foreground layer
    egui::Area::new(egui::Id::unique("update_modal_scrim"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(rect, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 175));
            let _ = resp;
        });

    let modal_w = (screen.width() - 32.0).clamp(280.0, 400.0);
    let max_notes_h = (screen.height() * 0.30).clamp(110.0, 220.0);

    egui::Area::new(egui::Id::unique("update_modal_card"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(theme::BG_ELEVATED)
                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width(modal_w - 36.0);

                    // Top title row
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Update Available")
                                .color(theme::TEXT_PRIMARY)
                                .strong()
                                .size(19.0),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !matches!(state.phase, UpdateModalPhase::Downloading { .. }) {
                                let (x_rect, x_resp) =
                                    ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                                let x_color = if x_resp.hovered() {
                                    theme::TEXT_PRIMARY
                                } else {
                                    theme::TEXT_MUTED
                                };
                                theme::paint_close_icon(
                                    ui.painter(),
                                    Rect::from_center_size(x_rect.center(), Vec2::splat(16.0)),
                                    x_color,
                                );
                                if x_resp.clicked() {
                                    action = Some(UpdateModalAction::Close);
                                }
                            }
                        });
                    });

                    ui.add_space(4.0);

                    // Subtitle: version transition + size + date
                    let mut meta_parts = vec![format!(
                        "CineVault v{} -> v{}",
                        CURRENT_APP_VERSION, state.release.version
                    )];
                    if state.release.apk_size > 0 {
                        meta_parts.push(format_mb(state.release.apk_size));
                    }
                    let date_short = format_date_short(&state.release.published_at);
                    if !date_short.is_empty() {
                        meta_parts.push(date_short);
                    }
                    ui.label(
                        egui::RichText::new(meta_parts.join("  |  "))
                            .color(theme::PRIMARY)
                            .size(12.5),
                    );

                    ui.add_space(12.0);

                    match &state.phase {
                        UpdateModalPhase::Prompt => {
                            let notes = if state.release.body.trim().is_empty() {
                                "A new version of CineVault is ready to install."
                            } else {
                                state.release.body.trim()
                            };
                            egui::Frame::NONE
                                .fill(theme::BG_INPUT)
                                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(egui::Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    egui::ScrollArea::vertical()
                                        .max_height(max_notes_h)
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(notes)
                                                    .color(theme::TEXT_NAV_INACTIVE)
                                                    .size(12.5),
                                            );
                                        });
                                });

                            if state.release.apk_download_url.is_none() {
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(
                                        "No APK asset is attached to this release yet. You can open the release page in your browser.",
                                    )
                                    .color(theme::TEXT_MUTED)
                                    .size(12.0),
                                );
                            } else if state.cached_apk_path.is_some() {
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(
                                        "This update APK is already downloaded and ready to install.",
                                    )
                                    .color(theme::TEXT_SUCCESS)
                                    .size(12.0),
                                );
                            }

                            ui.add_space(14.0);

                            // Primary action button
                            let btn_w = ui.available_width();
                            if let Some(cached_path) = &state.cached_apk_path {
                                let install_btn = egui::Button::new(
                                    egui::RichText::new("Install Now")
                                        .color(theme::PRIMARY_TEXT)
                                        .strong()
                                        .size(14.0),
                                )
                                .fill(theme::PRIMARY)
                                .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(btn_w, 42.0));
                                if ui.add(install_btn).clicked() {
                                    action = Some(UpdateModalAction::InstallNow(cached_path.clone()));
                                }
                            } else if state.release.apk_download_url.is_some() {
                                let dl_btn = egui::Button::new(
                                    egui::RichText::new("Download")
                                        .color(theme::PRIMARY_TEXT)
                                        .strong()
                                        .size(14.0),
                                )
                                .fill(theme::PRIMARY)
                                .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(btn_w, 42.0));
                                if ui.add(dl_btn).clicked() {
                                    action = Some(UpdateModalAction::StartDownload);
                                }
                            } else {
                                let open_btn = egui::Button::new(
                                    egui::RichText::new("Open Release Page")
                                        .color(theme::PRIMARY_TEXT)
                                        .strong()
                                        .size(14.0),
                                )
                                .fill(theme::PRIMARY)
                                .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                                .corner_radius(CornerRadius::same(10))
                                .min_size(Vec2::new(btn_w, 42.0));
                                if ui.add(open_btn).clicked() {
                                    action = Some(UpdateModalAction::OpenReleasePage(
                                        state.release.html_url.clone(),
                                    ));
                                }
                            }

                            ui.add_space(8.0);

                            // Remind Me Later (outlined)
                            let remind_btn = egui::Button::new(
                                egui::RichText::new("Remind Me Later")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(13.5),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(btn_w, 40.0));
                            if ui.add(remind_btn).clicked() {
                                action = Some(UpdateModalAction::RemindLater);
                            }

                            ui.add_space(6.0);

                            // Skip This Version (muted)
                            let skip_btn = egui::Button::new(
                                egui::RichText::new("Skip This Version")
                                    .color(theme::TEXT_MUTED)
                                    .size(13.0),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(btn_w, 36.0));
                            if ui.add(skip_btn).clicked() {
                                action = Some(UpdateModalAction::SkipVersion);
                            }
                        }
                        UpdateModalPhase::Downloading { downloaded, total } => {
                            let fraction = match total {
                                Some(t) if *t > 0 => (*downloaded as f32 / *t as f32).clamp(0.0, 1.0),
                                _ => 0.0,
                            };
                            let bar_w = ui.available_width();
                            let bar_h = 10.0;
                            let (bar_rect, _) =
                                ui.allocate_exact_size(Vec2::new(bar_w, bar_h), Sense::hover());
                            ui.painter().rect_filled(
                                bar_rect,
                                CornerRadius::same(255),
                                theme::BORDER_SUBTLE,
                            );
                            let fill_w = (bar_rect.width() * fraction).max(if *downloaded > 0 { 6.0 } else { 0.0 });
                            if fill_w > 0.0 {
                                let fill_rect = Rect::from_min_size(
                                    bar_rect.min,
                                    Vec2::new(fill_w.min(bar_rect.width()), bar_h),
                                );
                                ui.painter().rect_filled(
                                    fill_rect,
                                    CornerRadius::same(255),
                                    theme::PRIMARY,
                                );
                            }

                            ui.add_space(8.0);
                            let progress_text = match total {
                                Some(t) if *t > 0 => {
                                    let pct = (fraction * 100.0).round() as u32;
                                    format!(
                                        "{} / {} ({}%)",
                                        format_mb(*downloaded),
                                        format_mb(*t),
                                        pct
                                    )
                                }
                                _ => format!("{} downloaded...", format_mb(*downloaded)),
                            };
                            ui.label(
                                egui::RichText::new(progress_text)
                                    .color(theme::TEXT_MUTED)
                                    .size(12.5),
                            );

                            ui.add_space(14.0);
                            let cancel_btn = egui::Button::new(
                                egui::RichText::new("Cancel")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(13.5),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(bar_w, 40.0));
                            if ui.add(cancel_btn).clicked() {
                                action = Some(UpdateModalAction::CancelDownload);
                            }
                        }
                        UpdateModalPhase::ReadyToInstall {
                            apk_path,
                            status_note,
                        } => {
                            let note = status_note
                                .as_deref()
                                .unwrap_or("Download complete. Tap Install Now to update CineVault.");
                            ui.label(
                                egui::RichText::new(note)
                                    .color(theme::TEXT_NAV_INACTIVE)
                                    .size(13.0),
                            );
                            ui.add_space(14.0);
                            let btn_w = ui.available_width();
                            let install_btn = egui::Button::new(
                                egui::RichText::new("Install Now")
                                    .color(theme::PRIMARY_TEXT)
                                    .strong()
                                    .size(14.0),
                            )
                            .fill(theme::PRIMARY)
                            .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(btn_w, 42.0));
                            if ui.add(install_btn).clicked() {
                                action = Some(UpdateModalAction::InstallNow(apk_path.clone()));
                            }
                            ui.add_space(8.0);
                            let close_btn = egui::Button::new(
                                egui::RichText::new("Close")
                                    .color(theme::TEXT_PRIMARY)
                                    .size(13.5),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(btn_w, 40.0));
                            if ui.add(close_btn).clicked() {
                                action = Some(UpdateModalAction::Close);
                            }
                        }
                        UpdateModalPhase::Error { message } => {
                            ui.label(
                                egui::RichText::new(message)
                                    .color(theme::TEXT_DANGER)
                                    .size(12.5),
                            );
                            ui.add_space(14.0);
                            let btn_w = ui.available_width();
                            let retry_btn = egui::Button::new(
                                egui::RichText::new("Retry")
                                    .color(theme::PRIMARY_TEXT)
                                    .strong()
                                    .size(14.0),
                            )
                            .fill(theme::PRIMARY)
                            .stroke(Stroke::new(1.0, theme::PRIMARY_HOVER))
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(btn_w, 42.0));
                            if ui.add(retry_btn).clicked() {
                                action = Some(UpdateModalAction::StartDownload);
                            }
                            ui.add_space(8.0);
                            let close_btn = egui::Button::new(
                                egui::RichText::new("Close")
                                    .color(theme::TEXT_PRIMARY)
                                    .size(13.5),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                            .corner_radius(CornerRadius::same(10))
                            .min_size(Vec2::new(btn_w, 40.0));
                            if ui.add(close_btn).clicked() {
                                action = Some(UpdateModalAction::Close);
                            }
                        }
                    }
                });
        });

    action
}
