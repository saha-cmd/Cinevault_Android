use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use egui::{Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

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

const NOTES_CARD_BG: Color32 = Color32::from_rgb(11, 14, 20); // #0B0E14
const NOTES_BODY_COLOR: Color32 = Color32::from_rgb(184, 192, 204); // #B8C0CC
const NOTES_CODE_BG: Color32 = Color32::from_rgb(24, 28, 38); // #181C26
const NOTES_CODE_FG: Color32 = Color32::from_rgb(226, 232, 240); // #E2E8F0
const NOTES_HEADING_RULE: Color32 = Color32::from_rgb(30, 34, 45); // #1E222D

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
    let max_notes_h = (screen.height() * 0.34).clamp(130.0, 260.0);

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
                            let raw_notes = if state.release.body.trim().is_empty() {
                                "A new version of CineVault is ready to install."
                            } else {
                                state.release.body.trim()
                            };
                            let (blocks, changelog_footer) =
                                extract_changelog_footer(parse_release_notes_markdown(raw_notes));
                            egui::Frame::NONE
                                .fill(NOTES_CARD_BG)
                                .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(egui::Margin::symmetric(14, 12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    egui::ScrollArea::vertical()
                                        .id_salt("update_release_notes_scroll")
                                        .max_height(max_notes_h)
                                        .show(ui, |ui| {
                                            if let Some(link_action) =
                                                render_markdown_blocks(ui, &blocks)
                                            {
                                                action = Some(link_action);
                                            }
                                        });
                                    if let Some((range_label, compare_url)) = changelog_footer {
                                        ui.add_space(8.0);
                                        let rule_w = ui.available_width();
                                        let (rule_rect, _) = ui.allocate_exact_size(
                                            Vec2::new(rule_w, 1.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().line_segment(
                                            [
                                                Pos2::new(rule_rect.min.x, rule_rect.center().y),
                                                Pos2::new(rule_rect.max.x, rule_rect.center().y),
                                            ],
                                            Stroke::new(1.0, theme::BORDER_SUBTLE),
                                        );
                                        ui.add_space(7.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("Full Changelog")
                                                    .color(theme::TEXT_MUTED)
                                                    .size(11.8),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let (arrow_rect, arrow_resp) = ui
                                                        .allocate_exact_size(
                                                            Vec2::splat(13.0),
                                                            Sense::click(),
                                                        );
                                                    theme::paint_right_arrow_icon(
                                                        ui.painter(),
                                                        arrow_rect,
                                                        theme::PRIMARY,
                                                    );
                                                    let link_resp = ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&range_label)
                                                                .font(theme::bold_font_id(11.8))
                                                                .color(theme::PRIMARY),
                                                        )
                                                        .selectable(false)
                                                        .sense(Sense::click()),
                                                    );
                                                    if link_resp.hovered() || arrow_resp.hovered() {
                                                        ui.ctx().set_cursor_icon(
                                                            egui::CursorIcon::PointingHand,
                                                        );
                                                    }
                                                    if link_resp.clicked() || arrow_resp.clicked() {
                                                        action = Some(
                                                            UpdateModalAction::OpenReleasePage(
                                                                compare_url,
                                                            ),
                                                        );
                                                    }
                                                },
                                            );
                                        });
                                    }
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdInline {
    Text {
        text: String,
        bold: bool,
        italic: bool,
        strike: bool,
        code: bool,
    },
    Link {
        label: String,
        url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdBlock {
    Heading {
        level: u8,
        spans: Vec<MdInline>,
    },
    UnorderedListItem {
        depth: usize,
        spans: Vec<MdInline>,
    },
    TaskListItem {
        depth: usize,
        checked: bool,
        spans: Vec<MdInline>,
    },
    OrderedListItem {
        depth: usize,
        number: String,
        spans: Vec<MdInline>,
    },
    Blockquote(Vec<Vec<MdInline>>),
    CodeBlock {
        lang: Option<String>,
        code: String,
    },
    HorizontalRule,
    Table {
        headers: Vec<Vec<MdInline>>,
        rows: Vec<Vec<Vec<MdInline>>>,
    },
    Paragraph(Vec<Vec<MdInline>>),
}

/// Normalize line endings, strip HTML comments, decode common HTML entities,
/// and sanitize unsupported non-ASCII characters so Android fonts never render tofu boxes.
pub fn preprocess_release_notes(raw: &str) -> String {
    let mut text = raw.replace("\r\n", "\n").replace('\r', "\n");
    if !text.contains('\n') && text.contains("\\n") {
        text = text.replace("\\n", "\n");
    }

    // Strip HTML comments (<!-- ... -->), including multiline comments.
    let mut without_comments = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(start) = rest.find("<!--") {
        without_comments.push_str(&rest[..start]);
        let after_open = &rest[start + 4..];
        if let Some(end) = after_open.find("-->") {
            rest = &after_open[end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    without_comments.push_str(rest);

    // Decode common HTML entities.
    let decoded = without_comments
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ");

    // Keep strictly ASCII printable characters, tabs, and newlines; map smart punctuation.
    let mut clean = String::with_capacity(decoded.len());
    for ch in decoded.chars() {
        match ch {
            '\n' | '\t' => clean.push(ch),
            c if c.is_ascii() => {
                if !c.is_ascii_control() {
                    clean.push(c);
                }
            }
            '\u{2018}' | '\u{2019}' => clean.push('\''),
            '\u{201C}' | '\u{201D}' => clean.push('"'),
            '\u{2013}' | '\u{2014}' | '\u{2212}' => clean.push('-'),
            '\u{2026}' => clean.push_str("..."),
            '\u{00A0}' => clean.push(' '),
            _ => {}
        }
    }
    clean
}

/// Parse preprocessed GitHub Flavored Markdown release notes into renderable blocks.
pub fn parse_release_notes_markdown(raw: &str) -> Vec<MdBlock> {
    let cleaned = preprocess_release_notes(raw);
    let lines: Vec<&str> = cleaned.lines().collect();
    let mut blocks: Vec<MdBlock> = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block (``` or ~~~)
        if let Some((fence_char, fence_len, lang)) = parse_fence_open(trimmed) {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                if is_fence_close(lines[i].trim(), fence_char, fence_len) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Heading (# through ######)
        if let Some((level, heading_text)) = parse_heading_line(trimmed) {
            blocks.push(MdBlock::Heading {
                level,
                spans: parse_inline_spans(heading_text),
            });
            i += 1;
            continue;
        }

        // Horizontal rule (---, ***, ___)
        if is_horizontal_rule(trimmed) {
            blocks.push(MdBlock::HorizontalRule);
            i += 1;
            continue;
        }

        // Blockquote (> ...)
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let qt = lines[i].trim();
                if let Some(after) = qt.strip_prefix('>') {
                    quote_lines.push(parse_inline_spans(after.trim_start()));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::Blockquote(quote_lines));
            continue;
        }

        // Pipe table (header row + separator row)
        if i + 1 < lines.len()
            && looks_like_table_row(trimmed)
            && is_table_separator_row(lines[i + 1].trim())
        {
            let headers = split_table_cells(trimmed)
                .into_iter()
                .map(|c| parse_inline_spans(&c))
                .collect::<Vec<_>>();
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let rt = lines[i].trim();
                if rt.is_empty() || !looks_like_table_row(rt) {
                    break;
                }
                let mut cells = split_table_cells(rt)
                    .into_iter()
                    .map(|c| parse_inline_spans(&c))
                    .collect::<Vec<_>>();
                cells.resize_with(headers.len(), Vec::new);
                cells.truncate(headers.len());
                rows.push(cells);
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }

        // Task list / Unordered list / Ordered list
        if let Some(list_block) = parse_list_item(line) {
            blocks.push(list_block);
            i += 1;
            continue;
        }

        // Paragraph: group consecutive non-blank lines that don't start another block,
        // preserving single newlines as separate line entries.
        let mut para_lines = Vec::new();
        while i < lines.len() {
            let cur = lines[i];
            let ct = cur.trim();
            if ct.is_empty()
                || parse_fence_open(ct).is_some()
                || parse_heading_line(ct).is_some()
                || is_horizontal_rule(ct)
                || ct.starts_with('>')
                || parse_list_item(cur).is_some()
                || (i + 1 < lines.len()
                    && looks_like_table_row(ct)
                    && is_table_separator_row(lines[i + 1].trim()))
            {
                break;
            }
            para_lines.push(parse_inline_spans(ct));
            i += 1;
        }
        if !para_lines.is_empty() {
            blocks.push(MdBlock::Paragraph(para_lines));
        }
    }

    blocks
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, Option<String>)> {
    let fence_char = if trimmed.starts_with("```") {
        '`'
    } else if trimmed.starts_with("~~~") {
        '~'
    } else {
        return None;
    };
    let fence_len = trimmed.chars().take_while(|&c| c == fence_char).count();
    if fence_len < 3 {
        return None;
    }
    let rest = trimmed[fence_len..].trim();
    if fence_char == '`' && rest.contains('`') {
        return None;
    }
    let lang = if rest.is_empty() {
        None
    } else {
        rest.split_whitespace().next().map(|s| s.to_string())
    };
    Some((fence_char, fence_len, lang))
}

fn is_fence_close(trimmed: &str, fence_char: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == fence_char).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn parse_heading_line(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed[hashes..].strip_prefix(' ')?;
    let content = rest.trim().trim_end_matches('#').trim_end();
    Some((hashes as u8, content))
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() < 3 {
        return false;
    }
    let first = compact.chars().next().unwrap_or(' ');
    matches!(first, '-' | '*' | '_') && compact.chars().all(|c| c == first)
}

fn count_indent_depth(line: &str) -> (usize, &str) {
    let mut spaces = 0usize;
    let mut byte_idx = 0usize;
    for (idx, ch) in line.char_indices() {
        match ch {
            ' ' => {
                spaces += 1;
                byte_idx = idx + 1;
            }
            '\t' => {
                spaces += 2;
                byte_idx = idx + 1;
            }
            _ => break,
        }
    }
    (spaces / 2, &line[byte_idx..])
}

fn parse_list_item(line: &str) -> Option<MdBlock> {
    let (depth, rest) = count_indent_depth(line);

    // Unordered or task list
    if let Some(after_bullet) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        let item_text = after_bullet.trim_start();
        if let Some(task_rest) = item_text
            .strip_prefix("[x] ")
            .or_else(|| item_text.strip_prefix("[X] "))
        {
            return Some(MdBlock::TaskListItem {
                depth,
                checked: true,
                spans: parse_inline_spans(task_rest.trim()),
            });
        }
        if let Some(task_rest) = item_text.strip_prefix("[ ] ") {
            return Some(MdBlock::TaskListItem {
                depth,
                checked: false,
                spans: parse_inline_spans(task_rest.trim()),
            });
        }
        return Some(MdBlock::UnorderedListItem {
            depth,
            spans: parse_inline_spans(item_text),
        });
    }

    // Ordered list (digits followed by ". " or ") ")
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len > 0 && digits_len <= 6 {
        let after_digits = &rest[digits_len..];
        if let Some(after_sep) = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))
        {
            return Some(MdBlock::OrderedListItem {
                depth,
                number: rest[..digits_len].to_string(),
                spans: parse_inline_spans(after_sep.trim_start()),
            });
        }
    }

    None
}

fn looks_like_table_row(trimmed: &str) -> bool {
    trimmed.contains('|') && trimmed.len() >= 3
}

fn split_table_cells(trimmed: &str) -> Vec<String> {
    let inner = trimmed.trim().trim_start_matches('|').trim_end_matches('|');
    inner
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

fn is_table_separator_row(trimmed: &str) -> bool {
    if !trimmed.contains('|') {
        return false;
    }
    let cells = split_table_cells(trimmed);
    !cells.is_empty()
        && cells.iter().all(|c| {
            let core = c.trim_start_matches(':').trim_end_matches(':');
            core.len() >= 3 && core.chars().all(|ch| ch == '-')
        })
}

/// Shorten common GitHub URLs into concise labels while preserving the full URL for click handling.
pub fn shorten_github_url(url: &str) -> String {
    let no_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    if let Some(rest) = no_scheme.strip_prefix("github.com/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() >= 4 {
            match parts[2] {
                "pull" | "issues" => {
                    let num = parts[3].split(['#', '?']).next().unwrap_or(parts[3]);
                    if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
                        return format!("#{num}");
                    }
                }
                "compare" => {
                    let cmp = parts[3].split(['#', '?']).next().unwrap_or(parts[3]);
                    if !cmp.is_empty() {
                        return cmp.to_string();
                    }
                }
                "commit" => {
                    let sha = parts[3].split(['#', '?']).next().unwrap_or(parts[3]);
                    if sha.len() >= 7 {
                        return sha[..7].to_string();
                    }
                }
                _ => {}
            }
        }
    }
    url.to_string()
}

#[derive(Debug, Clone, Copy, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strike: bool,
}

/// Parse inline Markdown formatting (bold, italic, strikethrough, inline code, links, bare URLs).
pub fn parse_inline_spans(input: &str) -> Vec<MdInline> {
    let mut out = Vec::new();
    parse_inline_with_style(input, InlineStyle::default(), &mut out);
    merge_adjacent_text_spans(out)
}

fn push_text_span(out: &mut Vec<MdInline>, text: &str, style: InlineStyle) {
    if text.is_empty() {
        return;
    }
    out.push(MdInline::Text {
        text: text.to_string(),
        bold: style.bold,
        italic: style.italic,
        strike: style.strike,
        code: false,
    });
}

fn merge_adjacent_text_spans(spans: Vec<MdInline>) -> Vec<MdInline> {
    let mut merged: Vec<MdInline> = Vec::with_capacity(spans.len());
    for span in spans {
        match (merged.last_mut(), &span) {
            (
                Some(MdInline::Text {
                    text: prev,
                    bold: pb,
                    italic: pi,
                    strike: ps,
                    code: pc,
                }),
                MdInline::Text {
                    text: cur,
                    bold: cb,
                    italic: ci,
                    strike: cs,
                    code: cc,
                },
            ) if *pb == *cb && *pi == *ci && *ps == *cs && *pc == *cc && !*pc => {
                prev.push_str(cur);
            }
            _ => merged.push(span),
        }
    }
    merged
}

fn parse_inline_with_style(input: &str, style: InlineStyle, out: &mut Vec<MdInline>) {
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut buf = String::new();

    while i < bytes.len() {
        // Backslash escape
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next_ch = bytes[i + 1] as char;
            if next_ch.is_ascii_punctuation() {
                buf.push(next_ch);
                i += 2;
                continue;
            }
        }

        // Inline code: `...`
        if bytes[i] == b'`' {
            if let Some(end_rel) = input[i + 1..].find('`') {
                push_text_span(out, &buf, style);
                buf.clear();
                let code_text = &input[i + 1..i + 1 + end_rel];
                if !code_text.is_empty() {
                    out.push(MdInline::Text {
                        text: code_text.to_string(),
                        bold: false,
                        italic: false,
                        strike: false,
                        code: true,
                    });
                }
                i += 1 + end_rel + 1;
                continue;
            }
        }

        // Markdown link: [label](https://...)
        if bytes[i] == b'[' {
            if let Some((label, url, total_len)) = parse_markdown_link(&input[i..]) {
                push_text_span(out, &buf, style);
                buf.clear();
                out.push(MdInline::Link { label, url });
                i += total_len;
                continue;
            }
        }

        // Bare URL: https://... or http://...
        if input[i..].starts_with("https://") || input[i..].starts_with("http://") {
            let at_boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if at_boundary {
                let (url, consumed) = consume_bare_url(&input[i..]);
                if consumed > 0 {
                    push_text_span(out, &buf, style);
                    buf.clear();
                    out.push(MdInline::Link {
                        label: shorten_github_url(&url),
                        url,
                    });
                    i += consumed;
                    continue;
                }
            }
        }

        // Strikethrough: ~~text~~
        if input[i..].starts_with("~~") {
            if let Some(end_rel) = find_closing_delim(&input[i + 2..], "~~") {
                push_text_span(out, &buf, style);
                buf.clear();
                let mut inner_style = style;
                inner_style.strike = true;
                parse_inline_with_style(&input[i + 2..i + 2 + end_rel], inner_style, out);
                i += 2 + end_rel + 2;
                continue;
            }
        }

        // Bold + Italic: ***text*** or ___text___
        if input[i..].starts_with("***") || input[i..].starts_with("___") {
            let delim = &input[i..i + 3];
            let word_ok = delim != "___" || (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
            if word_ok {
                if let Some(end_rel) = find_closing_delim(&input[i + 3..], delim) {
                    let after_idx = i + 3 + end_rel + 3;
                    let close_ok = delim != "___"
                        || after_idx >= bytes.len()
                        || !bytes[after_idx].is_ascii_alphanumeric();
                    if close_ok {
                        push_text_span(out, &buf, style);
                        buf.clear();
                        let mut inner_style = style;
                        inner_style.bold = true;
                        inner_style.italic = true;
                        parse_inline_with_style(&input[i + 3..i + 3 + end_rel], inner_style, out);
                        i = after_idx;
                        continue;
                    }
                }
            }
        }

        // Bold: **text** or __text__
        if input[i..].starts_with("**") || input[i..].starts_with("__") {
            let delim = &input[i..i + 2];
            let word_ok = delim != "__" || (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
            if word_ok {
                if let Some(end_rel) = find_closing_delim(&input[i + 2..], delim) {
                    let after_idx = i + 2 + end_rel + 2;
                    let close_ok = delim != "__"
                        || after_idx >= bytes.len()
                        || !bytes[after_idx].is_ascii_alphanumeric();
                    if close_ok {
                        push_text_span(out, &buf, style);
                        buf.clear();
                        let mut inner_style = style;
                        inner_style.bold = true;
                        parse_inline_with_style(&input[i + 2..i + 2 + end_rel], inner_style, out);
                        i = after_idx;
                        continue;
                    }
                }
            }
        }

        // Italic: *text* or _text_ (never treat snake_case underscores as italics)
        if bytes[i] == b'*' || bytes[i] == b'_' {
            let ch = bytes[i] as char;
            let delim = if ch == '*' { "*" } else { "_" };
            let next_non_ws = i + 1 < bytes.len() && !bytes[i + 1].is_ascii_whitespace();
            let open_boundary =
                ch == '*' || (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
            if next_non_ws && open_boundary {
                if let Some(end_rel) = find_single_closing_delim(&input[i + 1..], ch) {
                    let after_idx = i + 1 + end_rel + 1;
                    let close_boundary = ch == '*'
                        || after_idx >= bytes.len()
                        || !bytes[after_idx].is_ascii_alphanumeric();
                    if close_boundary {
                        push_text_span(out, &buf, style);
                        buf.clear();
                        let mut inner_style = style;
                        inner_style.italic = true;
                        parse_inline_with_style(&input[i + 1..i + 1 + end_rel], inner_style, out);
                        i = after_idx;
                        continue;
                    }
                }
            }
            let _ = delim;
        }

        let ch = input[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }

    push_text_span(out, &buf, style);
}

fn find_closing_delim(haystack: &str, delim: &str) -> Option<usize> {
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(delim) {
        let abs = start + pos;
        if abs > 0 && !haystack[..abs].ends_with('\\') {
            return Some(abs);
        }
        start = abs + delim.len();
    }
    None
}

fn find_single_closing_delim(haystack: &str, delim: char) -> Option<usize> {
    let bytes = haystack.as_bytes();
    let d = delim as u8;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == d {
            // Skip doubled delimiters like ** inside *...*
            if i + 1 < bytes.len() && bytes[i + 1] == d {
                i += 2;
                continue;
            }
            if i > 0 && !bytes[i - 1].is_ascii_whitespace() {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn parse_markdown_link(slice: &str) -> Option<(String, String, usize)> {
    let close_bracket = slice.find("](")?;
    let label = slice[1..close_bracket].trim();
    if label.is_empty() {
        return None;
    }
    let after_open_paren = &slice[close_bracket + 2..];
    let mut depth = 1usize;
    let mut url_end = None;
    for (idx, ch) in after_open_paren.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    url_end = Some(idx);
                    break;
                }
            }
            c if c.is_whitespace() => return None,
            _ => {}
        }
    }
    let end = url_end?;
    let url = after_open_paren[..end].trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let total_len = close_bracket + 2 + end + 1;
    Some((label.to_string(), url.to_string(), total_len))
}

fn consume_bare_url(slice: &str) -> (String, usize) {
    let raw_end = slice
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
        .unwrap_or(slice.len());
    let mut trimmed = &slice[..raw_end];
    while let Some(last) = trimmed.chars().last() {
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | ']') {
            trimmed = &trimmed[..trimmed.len() - last.len_utf8()];
        } else if last == ')' {
            let opens = trimmed.chars().filter(|&c| c == '(').count();
            let closes = trimmed.chars().filter(|&c| c == ')').count();
            if closes > opens {
                trimmed = &trimmed[..trimmed.len() - 1];
            } else {
                break;
            }
        } else {
            break;
        }
    }
    (trimmed.to_string(), trimmed.len())
}

fn format_compare_range(url: &str) -> Option<String> {
    let idx = url.find("/compare/")?;
    let after = &url[idx + "/compare/".len()..];
    let range = after.split(['#', '?']).next().unwrap_or(after).trim();
    if range.is_empty() {
        return None;
    }
    Some(range.replace("...", " -> "))
}

fn is_full_changelog_label(spans: &[MdInline]) -> bool {
    if spans.is_empty() {
        return false;
    }
    let mut text = String::new();
    for s in spans {
        match s {
            MdInline::Text { text: t, .. } => text.push_str(t),
            MdInline::Link { .. } => return false,
        }
    }
    let normalized = text
        .trim()
        .trim_end_matches(':')
        .trim()
        .to_ascii_lowercase();
    normalized == "full changelog"
}

fn extract_compare_link_from_line(spans: &[MdInline]) -> Option<(String, String)> {
    let mut has_label_or_empty = true;
    let mut found_link: Option<(String, String)> = None;
    for s in spans {
        match s {
            MdInline::Text { text, .. } => {
                let t = text
                    .trim()
                    .trim_end_matches(':')
                    .trim()
                    .to_ascii_lowercase();
                if !t.is_empty() && t != "full changelog" {
                    has_label_or_empty = false;
                }
            }
            MdInline::Link { url, .. } => {
                if let Some(range_label) = format_compare_range(url) {
                    found_link = Some((range_label, url.clone()));
                } else {
                    has_label_or_empty = false;
                }
            }
        }
    }
    if has_label_or_empty { found_link } else { None }
}

/// Detect and strip a trailing GitHub `Full Changelog` compare block (single-line or two-line)
/// so it can be rendered as a clean minimal footer row without raw wrapped URLs.
pub fn extract_changelog_footer(mut blocks: Vec<MdBlock>) -> (Vec<MdBlock>, Option<(String, String)>) {
    // Case 1: last block is a Paragraph whose last 1 or 2 lines form the Full Changelog entry.
    if let Some(MdBlock::Paragraph(lines)) = blocks.last_mut() {
        if let Some(last_line) = lines.last()
            && let Some((range_label, url)) = extract_compare_link_from_line(last_line)
        {
            // Check if last_line already had "Full Changelog" or if the preceding line did.
            let same_line_has_label = last_line.iter().any(|s| {
                matches!(s, MdInline::Text { text, .. } if text.to_ascii_lowercase().contains("full changelog"))
            });
            let prev_line_has_label = lines.len() >= 2
                && is_full_changelog_label(&lines[lines.len() - 2]);

            if same_line_has_label || prev_line_has_label {
                lines.pop();
                if prev_line_has_label {
                    lines.pop();
                }
                if lines.is_empty() {
                    blocks.pop();
                }
                return (blocks, Some((range_label, url)));
            }
        }
    }

    // Case 2: two consecutive Paragraph blocks ("**Full Changelog**:" followed by compare URL).
    if blocks.len() >= 2 {
        let len = blocks.len();
        let prev_is_label = matches!(
            &blocks[len - 2],
            MdBlock::Paragraph(lines) if lines.len() == 1 && is_full_changelog_label(&lines[0])
        );
        let last_link = match &blocks[len - 1] {
            MdBlock::Paragraph(lines) if lines.len() == 1 => {
                extract_compare_link_from_line(&lines[0])
            }
            _ => None,
        };
        if prev_is_label && let Some(footer) = last_link {
            blocks.pop();
            blocks.pop();
            return (blocks, Some(footer));
        }
    }

    (blocks, None)
}

fn make_text_format(span: &MdInline, base_size: f32, base_color: Color32) -> egui::text::TextFormat {
    match span {
        MdInline::Text {
            bold,
            italic,
            strike,
            code,
            ..
        } => {
            if *code {
                egui::text::TextFormat {
                    font_id: FontId::monospace(11.0),
                    color: NOTES_CODE_FG,
                    background: NOTES_CODE_BG,
                    ..Default::default()
                }
            } else {
                let color = if *strike {
                    theme::TEXT_MUTED
                } else if *bold {
                    if base_color == theme::PRIMARY {
                        theme::PRIMARY
                    } else {
                        theme::TEXT_PRIMARY
                    }
                } else {
                    base_color
                };
                let font_id = if *bold {
                    theme::bold_font_id(base_size)
                } else {
                    FontId::proportional(base_size)
                };
                let strikethrough = if *strike {
                    Stroke::new(1.0, theme::TEXT_MUTED)
                } else {
                    Stroke::NONE
                };
                egui::text::TextFormat {
                    font_id,
                    color,
                    italics: *italic,
                    strikethrough,
                    ..Default::default()
                }
            }
        }
        MdInline::Link { .. } => egui::text::TextFormat {
            font_id: FontId::proportional(base_size),
            color: theme::PRIMARY,
            underline: Stroke::new(1.0, theme::PRIMARY),
            ..Default::default()
        },
    }
}

fn render_inline_spans(
    ui: &mut egui::Ui,
    spans: &[MdInline],
    base_size: f32,
    base_color: Color32,
    force_bold: bool,
    action: &mut Option<UpdateModalAction>,
) {
    let has_links = spans.iter().any(|s| matches!(s, MdInline::Link { .. }));
    if !has_links {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = ui.available_width().max(40.0);
        for span in spans {
            if let MdInline::Text {
                text,
                bold,
                italic,
                strike,
                code,
            } = span
            {
                let effective = MdInline::Text {
                    text: text.clone(),
                    bold: *bold || force_bold,
                    italic: *italic,
                    strike: *strike,
                    code: *code,
                };
                let fmt = make_text_format(&effective, base_size, base_color);
                job.append(text, 0.0, fmt);
            }
        }
        if force_bold && !theme::has_custom_bold_font() {
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
            ui.painter().galley(rect.min, galley.clone(), base_color);
            ui.painter()
                .galley(rect.min + Vec2::new(0.45, 0.0), galley, base_color);
        } else {
            ui.add(egui::Label::new(job).selectable(false));
        }
        return;
    }

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().item_spacing.y = 2.0;
        for span in spans {
            match span {
                MdInline::Text {
                    text,
                    bold,
                    italic,
                    strike,
                    code,
                } => {
                    let effective = MdInline::Text {
                        text: text.clone(),
                        bold: *bold || force_bold,
                        italic: *italic,
                        strike: *strike,
                        code: *code,
                    };
                    let fmt = make_text_format(&effective, base_size, base_color);
                    if *code {
                        let mut job = egui::text::LayoutJob::default();
                        job.append(text, 0.0, fmt);
                        ui.add(egui::Label::new(job).selectable(false));
                    } else {
                        for token in split_preserving_trailing_spaces(text) {
                            let mut job = egui::text::LayoutJob::default();
                            job.append(token, 0.0, fmt.clone());
                            ui.add(egui::Label::new(job).selectable(false));
                        }
                    }
                }
                MdInline::Link { label, url } => {
                    let fmt = make_text_format(span, base_size, base_color);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(label, 0.0, fmt);
                    let resp = ui.add(
                        egui::Label::new(job)
                            .selectable(false)
                            .sense(Sense::click()),
                    );
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        *action = Some(UpdateModalAction::OpenReleasePage(url.clone()));
                    }
                }
            }
        }
    });
}

fn split_preserving_trailing_spaces(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i > start {
            tokens.push(&text[start..i]);
            start = i;
        }
    }
    tokens
}

fn render_markdown_blocks(ui: &mut egui::Ui, blocks: &[MdBlock]) -> Option<UpdateModalAction> {
    let mut action: Option<UpdateModalAction> = None;
    ui.spacing_mut().item_spacing.y = 4.0;

    for (idx, block) in blocks.iter().enumerate() {
        match block {
            MdBlock::Heading { level, spans } => {
                if idx > 0 {
                    ui.add_space(6.0);
                }
                let size = match *level {
                    1 => 14.0,
                    2 => 13.5,
                    _ => 12.5,
                };
                let color = if *level <= 2 {
                    theme::TEXT_PRIMARY
                } else {
                    theme::PRIMARY
                };
                render_inline_spans(ui, spans, size, color, true, &mut action);
                if *level <= 2 {
                    let rule_w = ui.available_width();
                    let (rule_rect, _) =
                        ui.allocate_exact_size(Vec2::new(rule_w, 2.0), Sense::hover());
                    let y = rule_rect.center().y;
                    ui.painter().line_segment(
                        [
                            Pos2::new(rule_rect.min.x, y),
                            Pos2::new(rule_rect.max.x, y),
                        ],
                        Stroke::new(1.0, NOTES_HEADING_RULE),
                    );
                } else {
                    ui.add_space(3.0);
                }
            }
            MdBlock::UnorderedListItem { depth, spans } => {
                let indent = (*depth.min(&3) as f32) * 12.0;
                let gutter = 12.0;
                let row_resp = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(indent + gutter);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().max(40.0));
                        render_inline_spans(
                            ui,
                            spans,
                            12.2,
                            NOTES_BODY_COLOR,
                            false,
                            &mut action,
                        );
                    });
                });
                let dot_center = Pos2::new(
                    row_resp.response.rect.min.x + indent + 4.5,
                    row_resp.response.rect.min.y + 7.5,
                );
                if *depth == 0 {
                    ui.painter().circle_filled(dot_center, 2.0, theme::PRIMARY);
                } else {
                    ui.painter().circle_stroke(
                        dot_center,
                        2.0,
                        Stroke::new(1.0, theme::TEXT_MUTED),
                    );
                }
                ui.add_space(2.0);
            }
            MdBlock::TaskListItem {
                depth,
                checked,
                spans,
            } => {
                let indent = (*depth.min(&3) as f32) * 14.0;
                let gutter = 18.0;
                let row_resp = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(indent + gutter);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().max(40.0));
                        render_inline_spans(
                            ui,
                            spans,
                            12.5,
                            theme::TEXT_NAV_INACTIVE,
                            false,
                            &mut action,
                        );
                    });
                });
                let box_rect = Rect::from_min_size(
                    Pos2::new(
                        row_resp.response.rect.min.x + indent + 1.0,
                        row_resp.response.rect.min.y + 2.5,
                    ),
                    Vec2::splat(12.0),
                );
                if *checked {
                    ui.painter()
                        .rect_filled(box_rect, CornerRadius::same(3), theme::PRIMARY);
                    theme::paint_check_icon(ui.painter(), box_rect, theme::PRIMARY_TEXT);
                } else {
                    ui.painter().rect_stroke(
                        box_rect,
                        CornerRadius::same(3),
                        Stroke::new(1.1, theme::TEXT_MUTED),
                        StrokeKind::Inside,
                    );
                }
            }
            MdBlock::OrderedListItem {
                depth,
                number,
                spans,
            } => {
                let indent = (*depth.min(&3) as f32) * 14.0;
                let gutter = 22.0;
                let row_resp = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(indent + gutter);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().max(40.0));
                        render_inline_spans(
                            ui,
                            spans,
                            12.5,
                            theme::TEXT_NAV_INACTIVE,
                            false,
                            &mut action,
                        );
                    });
                });
                let marker_pos = Pos2::new(
                    row_resp.response.rect.min.x + indent + gutter - 5.0,
                    row_resp.response.rect.min.y + 1.0,
                );
                ui.painter().text(
                    marker_pos,
                    egui::Align2::RIGHT_TOP,
                    format!("{number}."),
                    FontId::proportional(12.5),
                    theme::PRIMARY,
                );
            }
            MdBlock::Blockquote(quote_lines) => {
                let resp = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().max(40.0));
                        for q_line in quote_lines {
                            if q_line.is_empty() {
                                ui.add_space(4.0);
                            } else {
                                render_inline_spans(
                                    ui,
                                    q_line,
                                    12.2,
                                    theme::TEXT_HERO_EYEBROW,
                                    false,
                                    &mut action,
                                );
                            }
                        }
                    });
                });
                let bar_rect = Rect::from_min_max(
                    Pos2::new(resp.response.rect.min.x + 1.0, resp.response.rect.min.y + 1.0),
                    Pos2::new(resp.response.rect.min.x + 3.5, resp.response.rect.max.y - 1.0),
                );
                ui.painter().rect_filled(
                    bar_rect,
                    CornerRadius::same(2),
                    theme::GOLD_BORDER_SUBTLE,
                );
            }
            MdBlock::CodeBlock { lang, code } => {
                egui::Frame::NONE
                    .fill(theme::BG_CARD)
                    .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some(lang_name) = lang {
                            ui.label(
                                egui::RichText::new(lang_name)
                                    .color(theme::TEXT_MUTED)
                                    .size(10.0),
                            );
                            ui.add_space(2.0);
                        }
                        egui::ScrollArea::horizontal()
                            .id_salt(("update_notes_code", idx))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(code)
                                            .font(FontId::monospace(11.5))
                                            .color(theme::TEXT_NAV_INACTIVE),
                                    )
                                    .selectable(false),
                                );
                            });
                    });
            }
            MdBlock::HorizontalRule => {
                ui.add_space(4.0);
                let rule_w = ui.available_width();
                let (rule_rect, _) =
                    ui.allocate_exact_size(Vec2::new(rule_w, 2.0), Sense::hover());
                let y = rule_rect.center().y;
                ui.painter().line_segment(
                    [
                        Pos2::new(rule_rect.min.x, y),
                        Pos2::new(rule_rect.max.x, y),
                    ],
                    Stroke::new(1.0, theme::BORDER_SUBTLE),
                );
                ui.add_space(4.0);
            }
            MdBlock::Table { headers, rows } => {
                egui::Frame::NONE
                    .fill(theme::BG_CARD)
                    .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::horizontal()
                            .id_salt(("update_notes_table", idx))
                            .show(ui, |ui| {
                                egui::Grid::new(egui::Id::unique(("update_notes_table_grid", idx)))
                                    .striped(true)
                                    .spacing([12.0, 6.0])
                                    .show(ui, |ui| {
                                        for cell in headers {
                                            render_inline_spans(
                                                ui,
                                                cell,
                                                12.0,
                                                theme::TEXT_PRIMARY,
                                                true,
                                                &mut action,
                                            );
                                        }
                                        ui.end_row();
                                        for row in rows {
                                            for cell in row {
                                                render_inline_spans(
                                                    ui,
                                                    cell,
                                                    12.0,
                                                    theme::TEXT_NAV_INACTIVE,
                                                    false,
                                                    &mut action,
                                                );
                                            }
                                            ui.end_row();
                                        }
                                    });
                            });
                    });
            }
            MdBlock::Paragraph(lines) => {
                for line_spans in lines {
                    render_inline_spans(
                        ui,
                        line_spans,
                        12.2,
                        NOTES_BODY_COLOR,
                        false,
                        &mut action,
                    );
                }
                ui.add_space(2.0);
            }
        }
    }

    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preprocess_normalizes_newlines_comments_entities_and_tofu_chars() {
        let raw = "Hello\\nWorld";
        assert_eq!(preprocess_release_notes(raw), "Hello\nWorld");

        let complex = "Line 1\r\n<!-- hidden\nmultiline comment -->&amp; &lt;tag&gt; &quot;hi&quot; &#39;ok&#39;&nbsp;\u{2014} \u{201C}smart\u{201D} \u{1F680}";
        let cleaned = preprocess_release_notes(complex);
        assert_eq!(cleaned, "Line 1\n& <tag> \"hi\" 'ok' - \"smart\" ");
    }

    #[test]
    fn parses_blocks_headings_lists_tasks_quotes_code_hr_and_tables() {
        let md = "\
# Main Title
## What's Changed
### Installation Notes
- **Item 1**
  * Nested item
+ Plus item
- [x] Done task
- [ ] Open task
1. First ordered
2. Second ordered
> Quoted line
```rust
let x = *not_italic* + _not_italic_;
```
---
| Arch | Min OS |
| --- | --- |
| `arm64-v8a` | Android 8.0+ |
Line A
Line B";
        let blocks = parse_release_notes_markdown(md);
        assert!(matches!(blocks[0], MdBlock::Heading { level: 1, .. }));
        assert!(matches!(blocks[1], MdBlock::Heading { level: 2, .. }));
        assert!(matches!(blocks[2], MdBlock::Heading { level: 3, .. }));
        assert!(matches!(blocks[3], MdBlock::UnorderedListItem { depth: 0, .. }));
        assert!(matches!(blocks[4], MdBlock::UnorderedListItem { depth: 1, .. }));
        assert!(matches!(blocks[5], MdBlock::UnorderedListItem { depth: 0, .. }));
        assert!(matches!(
            blocks[6],
            MdBlock::TaskListItem {
                depth: 0,
                checked: true,
                ..
            }
        ));
        assert!(matches!(
            blocks[7],
            MdBlock::TaskListItem {
                depth: 0,
                checked: false,
                ..
            }
        ));
        assert!(matches!(
            &blocks[8],
            MdBlock::OrderedListItem { depth: 0, number, .. } if number == "1"
        ));
        assert!(matches!(
            &blocks[9],
            MdBlock::OrderedListItem { depth: 0, number, .. } if number == "2"
        ));
        assert!(matches!(blocks[10], MdBlock::Blockquote(_)));
        match &blocks[11] {
            MdBlock::CodeBlock { lang, code } => {
                assert_eq!(lang.as_deref(), Some("rust"));
                assert_eq!(code, "let x = *not_italic* + _not_italic_;");
            }
            other => panic!("expected CodeBlock, got {other:?}"),
        }
        assert!(matches!(blocks[12], MdBlock::HorizontalRule));
        match &blocks[13] {
            MdBlock::Table { headers, rows } => {
                assert_eq!(headers.len(), 2);
                assert_eq!(rows.len(), 1);
            }
            other => panic!("expected Table, got {other:?}"),
        }
        match &blocks[14] {
            MdBlock::Paragraph(lines) => assert_eq!(lines.len(), 2),
            other => panic!("expected Paragraph, got {other:?}"),
        }
    }

    #[test]
    fn parses_inline_formatting_links_escapes_and_ignores_snake_case() {
        let spans = parse_inline_spans(
            "Use `cargo_ndk` and app_settings_path with **bold**, *italic*, ***both***, ~~old~~, \\*escaped\\*, [docs](https://example.com/a(b)), and https://github.com/saha-cmd/CineVault_Android/pull/12.",
        );
        assert!(spans.iter().any(|s| matches!(
            s,
            MdInline::Text { text, code: true, .. } if text == "cargo_ndk"
        )));
        assert!(spans.iter().any(|s| matches!(
            s,
            MdInline::Text { text, italic: false, .. } if text.contains("app_settings_path")
        )));
        assert!(spans.iter().any(|s| matches!(
            s,
            MdInline::Text { text, bold: true, italic: false, .. } if text == "bold"
        )));
        assert!(spans.iter().any(|s| matches!(
            s,
            MdInline::Text { text, bold: false, italic: true, .. } if text == "italic"
        )));
        assert!(spans.iter().any(|s| matches!(
            s,
            MdInline::Text { text, bold: true, italic: true, .. } if text == "both"
        )));
        assert!(spans.iter().any(|s| matches!(
            s,
            MdInline::Text { text, strike: true, .. } if text == "old"
        )));
        assert!(spans.iter().any(|s| matches!(
            s,
            MdInline::Text { text, .. } if text.contains("*escaped*")
        )));
        assert!(spans.iter().any(|s| matches!(
            s,
            MdInline::Link { label, url } if label == "docs" && url == "https://example.com/a(b)"
        )));
        assert!(spans.iter().any(|s| matches!(
            s,
            MdInline::Link { label, url } if label == "#12" && url == "https://github.com/saha-cmd/CineVault_Android/pull/12"
        )));
    }

    #[test]
    fn headless_render_update_modal_with_realistic_github_notes() {
        let release = UpdateRelease {
            tag_name: "v0.6.3".into(),
            version: "0.6.3".into(),
            name: "CineVault Android v0.6.3".into(),
            body: "## What's Changed\n\n* **Cinejoy**: Direct `/watch/` route by @saha-cmd in https://github.com/saha-cmd/CineVault_Android/pull/14\n  - Nested detail with _emphasis_ and `app_settings_path`\n- [x] Verified `cargo test`\n- [ ] Optional extras\n\n### Installation Notes\n1. Install `arm64-v8a` APK\n> Note: export backup before switching from debug.\n\n```sh\ncargo ndk -t arm64-v8a build\n```\n\n| Build | Target |\n| --- | --- |\n| Release | API 26+ |\n\n**Full Changelog**: https://github.com/saha-cmd/CineVault_Android/compare/v0.6.2...v0.6.3\n\u{1F680}".into(),
            published_at: "2026-12-29T10:00:00Z".into(),
            html_url: "https://github.com/saha-cmd/CineVault_Android/releases/tag/v0.6.3".into(),
            apk_download_url: Some("https://example.com/app.apk".into()),
            apk_asset_name: Some("CineVault.apk".into()),
            apk_size: 18_500_000,
            apk_sha256: None,
        };
        let state = UpdateModalState::new(release, None);
        let ctx = egui::Context::default();
        theme::apply_noir_gold_theme(&ctx);
        let raw_input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(412.0, 915.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw_input, |ui| {
            let _ = render_update_modal(ui.ctx(), &state);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn parses_v063_release_notes_and_extracts_two_line_changelog_footer() {
        let body = "\
### Installation Notes
- **Architecture / OS:** `arm64-v8a` APK for **Android 8.0+ (API 26+)**.
- **Upgrading from a debug build:** Debug and release APKs use different signing keys. Please export your library backup (`Settings -> Export Backup`) and uninstall the debug app before installing this signed release APK.
- Verify integrity using the attached `.sha256` checksum file.

**Full Changelog**:
https://github.com/saha-cmd/CineVault_Android/compare/v0.6.2...v0.6.3";

        let parsed = parse_release_notes_markdown(body);
        let (blocks, footer) = extract_changelog_footer(parsed);
        assert_eq!(blocks.len(), 4);

        match &blocks[0] {
            MdBlock::Heading { level, spans } => {
                assert_eq!(*level, 3);
                assert!(matches!(
                    spans.as_slice(),
                    [MdInline::Text { text, .. }] if text == "Installation Notes"
                ));
            }
            other => panic!("expected Heading, got {other:?}"),
        }

        for b in &blocks[1..4] {
            match b {
                MdBlock::UnorderedListItem { depth, spans } => {
                    assert_eq!(*depth, 0);
                    for s in spans {
                        if let MdInline::Text { text, .. } = s {
                            assert!(!text.contains('*'), "stray * in {text:?}");
                            assert!(!text.contains('`'), "stray ` in {text:?}");
                        }
                    }
                }
                other => panic!("expected UnorderedListItem, got {other:?}"),
            }
        }

        if let MdBlock::UnorderedListItem { spans, .. } = &blocks[1] {
            assert!(spans.iter().any(|s| matches!(
                s,
                MdInline::Text { text, bold: true, .. } if text == "Architecture / OS:"
            )));
            assert!(spans.iter().any(|s| matches!(
                s,
                MdInline::Text { text, code: true, .. } if text == "arm64-v8a"
            )));
            assert!(spans.iter().any(|s| matches!(
                s,
                MdInline::Text { text, bold: true, .. } if text == "Android 8.0+ (API 26+)"
            )));
        }

        if let MdBlock::UnorderedListItem { spans, .. } = &blocks[2] {
            assert!(spans.iter().any(|s| matches!(
                s,
                MdInline::Text { text, bold: true, .. } if text == "Upgrading from a debug build:"
            )));
            assert!(spans.iter().any(|s| matches!(
                s,
                MdInline::Text { text, code: true, .. } if text == "Settings -> Export Backup"
            )));
        }

        if let MdBlock::UnorderedListItem { spans, .. } = &blocks[3] {
            assert!(spans.iter().any(|s| matches!(
                s,
                MdInline::Text { text, code: true, .. } if text == ".sha256"
            )));
        }

        assert_eq!(
            footer,
            Some((
                "v0.6.2 -> v0.6.3".to_string(),
                "https://github.com/saha-cmd/CineVault_Android/compare/v0.6.2...v0.6.3"
                    .to_string()
            ))
        );
    }

    #[test]
    fn update_modal_non_comment_code_is_strictly_ascii() {
        let src = include_str!("update_modal.rs");
        for (idx, line) in src.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            assert!(
                line.is_ascii(),
                "Non-ASCII character in update_modal.rs line {}: {}",
                idx + 1,
                line
            );
        }
    }
}
