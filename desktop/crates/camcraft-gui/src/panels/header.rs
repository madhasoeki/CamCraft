use camcraft_core::latency::LatencyBreakdown;
use eframe::egui::{self, Stroke, Vec2};

use crate::session::{ConnectionMode, GuiCommand, PerformanceProfile, UpdateUiState};
use crate::theme::{
    self, COLOR_ACCENT_BLUE, COLOR_BG_STAGE, COLOR_BORDER_SUBTLE, COLOR_STATUS_AMBER,
    COLOR_STATUS_EMERALD, COLOR_STATUS_ROSE, COLOR_SURFACE_CARD, COLOR_SURFACE_ELEVATED,
    COLOR_TEXT_MUTED, COLOR_TEXT_PRIMARY, COLOR_TEXT_SECONDARY, StudioIcon,
};
use crate::{CamCraftApp, ConnectionStatus};

use super::separator_dot;

/// Explains the total latency stage by stage.
fn latency_details(latency: &LatencyBreakdown, rtt_ms: f64, target_ms: f64) -> String {
    let ms = |value: Option<f64>| value.map_or("unknown".to_owned(), |v| format!("{v:.1} ms"));
    let phone = latency.phone;
    let camera = match phone {
        Some(phone) if phone.camera_ms.is_none() => {
            format!("Camera and encoding  {:.1} ms", phone.encode_ms)
        }
        _ => format!(
            "Camera               {}\nEncoding             {}",
            ms(phone.and_then(|p| p.camera_ms)),
            ms(phone.map(|p| p.encode_ms)),
        ),
    };
    let added = match latency.added_ms() {
        Some(added) => format!("{added:.1} ms (target {target_ms:.0} ms)"),
        None => "unknown".to_owned(),
    };
    format!(
        "{camera}\n\
         Sending from phone   {}\n\
         Network              {}\n\
         Decoding             {:.1} ms\n\
         Virtual camera       {:.1} ms\n\
         Total without camera {added}\n\n\
         Slowest frame        {:.1} ms\n\
         Round trip (RTT)     {rtt_ms:.1} ms\n\n\
         Accurate to ±{:.1} ms. Does not include the app that shows the camera or your monitor.",
        ms(phone.map(|p| p.send_ms)),
        ms(phone.map(|p| p.network_ms)),
        latency.decode_ms,
        latency.output_ms,
        latency.max_total_ms,
        latency.clock_error_ms,
    )
}

/// Renders the Top Studio Header & Telemetry Strip.
pub(crate) fn render_telemetry_bar(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    egui::Frame::new()
        .fill(COLOR_SURFACE_CARD)
        .stroke(Stroke::new(1.0, COLOR_BORDER_SUBTLE))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                // Brand mark: CamCraft + STUDIO tag
                theme::icon_widget(ui, 18.0, StudioIcon::BrandMark, COLOR_ACCENT_BLUE);
                ui.label(
                    egui::RichText::new("CamCraft")
                        .color(COLOR_TEXT_PRIMARY)
                        .size(15.0)
                        .strong(),
                );
                theme::pill_badge(
                    ui,
                    "STUDIO",
                    COLOR_ACCENT_BLUE,
                    COLOR_ACCENT_BLUE.gamma_multiply(0.14),
                );

                separator_dot(ui);

                // Connection status pill
                let (conn_dot, conn_text) = match app.status {
                    ConnectionStatus::Connected(mode) => (
                        COLOR_STATUS_EMERALD,
                        format!("Connected ({})", mode.label()),
                    ),
                    ConnectionStatus::Connecting(mode) => (
                        COLOR_STATUS_AMBER,
                        format!("Connecting ({})...", mode.label()),
                    ),
                    ConnectionStatus::Reconnecting { mode, attempt } => (
                        COLOR_STATUS_AMBER,
                        format!("Reconnecting ({} #{attempt})", mode.label()),
                    ),
                    ConnectionStatus::Disconnected => (COLOR_TEXT_MUTED, "Standby".to_owned()),
                };
                theme::pill_badge_dot(
                    ui,
                    &conn_text,
                    conn_dot,
                    if app.is_connected() {
                        COLOR_TEXT_PRIMARY
                    } else {
                        COLOR_TEXT_SECONDARY
                    },
                    COLOR_BG_STAGE,
                );

                let dev = app.device_name.as_deref().unwrap_or("No Device");
                ui.label(egui::RichText::new(dev).color(COLOR_TEXT_PRIMARY).strong());

                separator_dot(ui);

                // Tabular monospace stream telemetry
                let (w, h) = if app.frame_width > 0 && app.frame_height > 0 {
                    (app.frame_width, app.frame_height)
                } else {
                    (app.selected_width, app.selected_height)
                };
                ui.label(
                    egui::RichText::new(format!("{w}x{h} • {:.1} FPS", app.stats.fps))
                        .color(COLOR_TEXT_PRIMARY)
                        .monospace(),
                );

                separator_dot(ui);

                ui.label(
                    egui::RichText::new(format!("{:.2} Mbps", app.stats.bitrate_mbps))
                        .color(COLOR_ACCENT_BLUE)
                        .monospace(),
                );

                separator_dot(ui);

                let decode_color = theme::decode_latency_color(app.decode_time_ms);
                ui.label(
                    egui::RichText::new(format!("Decode {:.1} ms", app.decode_time_ms))
                        .color(decode_color)
                        .monospace(),
                );

                separator_dot(ui);

                if let Some(latency) = &app.stats.latency {
                    let wifi = app.status == ConnectionStatus::Connected(ConnectionMode::Wifi);
                    let target_ms = theme::latency_target_ms(wifi);
                    // Without the camera's share there is nothing to compare with the target.
                    let color = latency.added_ms().map_or(COLOR_TEXT_PRIMARY, |added_ms| {
                        theme::added_latency_color(added_ms, target_ms)
                    });
                    ui.label(
                        egui::RichText::new(format!("Latency {:.0} ms", latency.total_ms))
                            .color(color)
                            .monospace(),
                    )
                    .on_hover_text(
                        egui::RichText::new(latency_details(latency, app.stats.rtt_ms, target_ms)).monospace(),
                    );
                } else {
                    ui.label(
                        egui::RichText::new(format!("RTT {:.1} ms", app.stats.rtt_ms))
                            .color(COLOR_TEXT_SECONDARY)
                            .monospace(),
                    );
                }

                separator_dot(ui);

                let vcam_target = app.vcam_status_target_label();
                let (vcam_label, vcam_dot) = if app.vcam_active && app.vcam_standby {
                    (format!("{vcam_target} Standby"), COLOR_STATUS_AMBER)
                } else if app.vcam_active {
                    (format!("{vcam_target} Active"), COLOR_STATUS_EMERALD)
                } else {
                    (format!("{vcam_target} Inactive"), COLOR_TEXT_MUTED)
                };
                theme::pill_badge_dot(
                    ui,
                    &vcam_label,
                    vcam_dot,
                    COLOR_TEXT_SECONDARY,
                    COLOR_BG_STAGE,
                );

                let (mic_label, mic_dot) = if !app.is_connected() || !app.vmic_active {
                    ("Mic Standby", COLOR_TEXT_MUTED)
                } else if !app.audio_enabled {
                    ("Mic OFF", COLOR_TEXT_MUTED)
                } else if app.audio_muted {
                    ("Mic Muted", COLOR_STATUS_ROSE)
                } else {
                    ("Mic Active", COLOR_STATUS_EMERALD)
                };
                theme::pill_badge_dot(ui, mic_label, mic_dot, COLOR_TEXT_SECONDARY, COLOR_BG_STAGE);

                // Right-aligned quick Performance Mode pill
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (perf_label, perf_color) = if !app.preview_enabled {
                        ("Preview Off", COLOR_STATUS_AMBER)
                    } else {
                        (app.perf_profile.label(), COLOR_STATUS_EMERALD)
                    };
                    let perf_resp = theme::icon_action_button(
                        ui,
                        StudioIcon::Bolt,
                        perf_label,
                        COLOR_SURFACE_ELEVATED,
                        perf_color,
                        Vec2::new(108.0, 26.0),
                    )
                    .on_hover_text(
                        "Preview performance profile (does not affect virtual camera output quality)",
                    );

                    egui::Popup::menu(&perf_resp).show(|ui| {
                        ui.set_min_width(195.0);
                        for profile in [
                            PerformanceProfile::Eco,
                            PerformanceProfile::Balanced,
                            PerformanceProfile::Crisp,
                        ] {
                            let selected = app.preview_enabled && app.perf_profile == profile;
                            let label = format!("{} — {}", profile.label(), profile.description());
                            if ui.selectable_label(selected, label).clicked() {
                                app.set_performance_profile(profile);
                                if !app.preview_enabled {
                                    app.set_preview_enabled(true);
                                }
                            }
                        }
                        ui.separator();
                        let toggle_label = if app.preview_enabled {
                            "Preview Off (Pause [P])"
                        } else {
                            "Resume Live Preview [P]"
                        };
                        if ui
                            .selectable_label(!app.preview_enabled, toggle_label)
                            .clicked()
                        {
                            app.toggle_preview();
                        }
                    });
                });
            });

            if let Some(ref msg) = app.status_message {
                ui.add_space(4.0);
                let msg_color = if msg.to_ascii_lowercase().contains("error") {
                    COLOR_STATUS_ROSE
                } else {
                    COLOR_STATUS_AMBER
                };
                ui.label(egui::RichText::new(msg).color(msg_color).small());
            }
        });
}

/// Renders a compact non-intrusive update notification/progress banner below the telemetry header.
pub(crate) fn render_update_banner(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    if app.update_banner_dismissed {
        return;
    }

    let state = app.update_state.clone();
    let should_render = matches!(
        state,
        UpdateUiState::Available(_)
            | UpdateUiState::Downloading { .. }
            | UpdateUiState::Installing { .. }
            | UpdateUiState::RestartRequired { .. }
            | UpdateUiState::PackageDownloaded { .. }
            | UpdateUiState::Failed { .. }
    );
    if !should_render {
        return;
    }

    let accent_border = match &state {
        UpdateUiState::RestartRequired { .. } | UpdateUiState::PackageDownloaded { .. } => {
            COLOR_STATUS_EMERALD.gamma_multiply(0.5)
        }
        UpdateUiState::Failed { .. } => COLOR_STATUS_ROSE.gamma_multiply(0.55),
        _ => COLOR_ACCENT_BLUE.gamma_multiply(0.5),
    };

    ui.add_space(6.0);
    egui::Frame::new()
        .fill(COLOR_SURFACE_CARD)
        .stroke(Stroke::new(1.0, accent_border))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            match state {
                UpdateUiState::Available(release) => {
                    ui.horizontal(|ui| {
                        theme::icon_widget(ui, 15.0, StudioIcon::Download, COLOR_ACCENT_BLUE);
                        theme::pill_badge(
                            ui,
                            &format!("Update v{}", release.version),
                            COLOR_ACCENT_BLUE,
                            COLOR_ACCENT_BLUE.gamma_multiply(0.16),
                        );
                        let summary = summarize_release_notes(&release.release_notes);
                        if !summary.is_empty() {
                            ui.label(
                                egui::RichText::new(summary)
                                    .color(COLOR_TEXT_SECONDARY)
                                    .small(),
                            );
                        } else {
                            ui.label(
                                egui::RichText::new(
                                    "A newer CamCraft release is ready to install.",
                                )
                                .color(COLOR_TEXT_SECONDARY)
                                .small(),
                            );
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let update_btn = egui::Button::new(
                                egui::RichText::new("Update Now")
                                    .color(COLOR_TEXT_PRIMARY)
                                    .strong(),
                            )
                            .fill(COLOR_ACCENT_BLUE);
                            if ui.add_sized([102.0, 24.0], update_btn).clicked() {
                                app.session.send(GuiCommand::InstallUpdate(release));
                            }
                            if ui
                                .add_sized(
                                    [56.0, 24.0],
                                    egui::Button::new(
                                        egui::RichText::new("Later")
                                            .color(COLOR_TEXT_SECONDARY)
                                            .small(),
                                    )
                                    .fill(COLOR_SURFACE_ELEVATED),
                                )
                                .clicked()
                            {
                                app.update_banner_dismissed = true;
                            }
                        });
                    });
                }
                UpdateUiState::Downloading {
                    version,
                    progress,
                    downloaded_bytes,
                    total_bytes,
                } => {
                    ui.horizontal(|ui| {
                        theme::icon_widget(ui, 15.0, StudioIcon::Download, COLOR_ACCENT_BLUE);
                        ui.label(
                            egui::RichText::new(format!("Downloading CamCraft v{version}..."))
                                .color(COLOR_TEXT_PRIMARY)
                                .strong(),
                        );
                        let dl_mb = downloaded_bytes as f64 / (1024.0 * 1024.0);
                        let total_mb = total_bytes as f64 / (1024.0 * 1024.0);
                        ui.label(
                            egui::RichText::new(format!("{dl_mb:.1} / {total_mb:.1} MB"))
                                .color(COLOR_TEXT_SECONDARY)
                                .monospace()
                                .small(),
                        );
                        ui.add_space(6.0);
                        ui.add(
                            egui::ProgressBar::new(progress)
                                .desired_width(ui.available_width().max(120.0))
                                .fill(COLOR_ACCENT_BLUE)
                                .show_percentage(),
                        );
                    });
                }
                UpdateUiState::Installing { version } => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            egui::RichText::new(format!(
                                "Verifying SHA-256 & installing v{version}..."
                            ))
                            .color(COLOR_TEXT_PRIMARY)
                            .strong(),
                        );
                    });
                }
                UpdateUiState::RestartRequired { version, .. } => {
                    ui.horizontal(|ui| {
                        theme::pill_badge(
                            ui,
                            &format!("Updated to v{version}"),
                            COLOR_STATUS_EMERALD,
                            COLOR_STATUS_EMERALD.gamma_multiply(0.16),
                        );
                        ui.label(
                            egui::RichText::new(
                                "Restart CamCraft to switch to the updated binary.",
                            )
                            .color(COLOR_TEXT_PRIMARY)
                            .small(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let restart_btn = egui::Button::new(
                                egui::RichText::new("Restart Now")
                                    .color(COLOR_BG_STAGE)
                                    .strong(),
                            )
                            .fill(COLOR_STATUS_EMERALD);
                            if ui.add_sized([104.0, 24.0], restart_btn).clicked() {
                                app.restart_after_update(ui.ctx());
                            }
                            if ui
                                .add_sized(
                                    [56.0, 24.0],
                                    egui::Button::new(
                                        egui::RichText::new("Later")
                                            .color(COLOR_TEXT_SECONDARY)
                                            .small(),
                                    )
                                    .fill(COLOR_SURFACE_ELEVATED),
                                )
                                .clicked()
                            {
                                app.update_banner_dismissed = true;
                            }
                        });
                    });
                }
                UpdateUiState::PackageDownloaded {
                    version,
                    path,
                    install_command,
                } => {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            theme::pill_badge(
                                ui,
                                &format!("Package v{version} Ready"),
                                COLOR_STATUS_EMERALD,
                                COLOR_STATUS_EMERALD.gamma_multiply(0.16),
                            );
                            ui.label(
                                egui::RichText::new(
                                    "Installer opened — or install in terminal (no restart needed until installed):",
                                )
                                .color(COLOR_TEXT_PRIMARY)
                                .small(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_sized(
                                            [62.0, 24.0],
                                            egui::Button::new(
                                                egui::RichText::new("Dismiss")
                                                    .color(COLOR_TEXT_SECONDARY)
                                                    .small(),
                                            )
                                            .fill(COLOR_SURFACE_ELEVATED),
                                        )
                                        .clicked()
                                    {
                                        app.update_banner_dismissed = true;
                                    }
                                    if ui
                                        .add_sized(
                                            [104.0, 24.0],
                                            egui::Button::new(
                                                egui::RichText::new("Copy Command")
                                                    .color(COLOR_BG_STAGE)
                                                    .strong()
                                                    .small(),
                                            )
                                            .fill(COLOR_STATUS_EMERALD),
                                        )
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(install_command.clone());
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(&install_command)
                                    .color(COLOR_TEXT_PRIMARY)
                                    .monospace()
                                    .small(),
                            );
                            ui.label(
                                egui::RichText::new(format!("({})", path.display()))
                                    .color(COLOR_TEXT_MUTED)
                                    .small(),
                            );
                        });
                    });
                }
                UpdateUiState::Failed {
                    message,
                    retry_release,
                } => {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("Update failed: {message}"))
                                .color(COLOR_STATUS_ROSE)
                                .small(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_sized(
                                    [62.0, 24.0],
                                    egui::Button::new(
                                        egui::RichText::new("Dismiss")
                                            .color(COLOR_TEXT_SECONDARY)
                                            .small(),
                                    )
                                    .fill(COLOR_SURFACE_ELEVATED),
                                )
                                .clicked()
                            {
                                app.update_banner_dismissed = true;
                            }
                            if ui
                                .add_sized(
                                    [62.0, 24.0],
                                    egui::Button::new(
                                        egui::RichText::new("Retry")
                                            .color(COLOR_TEXT_PRIMARY)
                                            .small(),
                                    )
                                    .fill(COLOR_ACCENT_BLUE),
                                )
                                .clicked()
                            {
                                if let Some(rel) = retry_release {
                                    app.session.send(GuiCommand::InstallUpdate(rel));
                                } else {
                                    app.session
                                        .send(GuiCommand::CheckForUpdates { silent: false });
                                }
                            }
                        });
                    });
                }
                UpdateUiState::Idle | UpdateUiState::Checking | UpdateUiState::UpToDate => {}
            }
        });
}

fn summarize_release_notes(notes: &str) -> String {
    let first_line = notes
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("---"))
        .unwrap_or("")
        .trim_start_matches(['-', '*', ' ']);
    let mut out: String = first_line.chars().take(76).collect();
    if first_line.chars().count() > 76 {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use camcraft_core::latency::PhoneStages;

    fn details(phone: Option<PhoneStages>) -> String {
        let latency = LatencyBreakdown {
            phone,
            decode_ms: 4.0,
            output_ms: 0.5,
            total_ms: 97.0,
            max_total_ms: 130.0,
            clock_error_ms: 1.4,
        };
        latency_details(&latency, 3.0, 35.0)
    }

    #[test]
    fn latency_details_compare_with_the_target_only_if_the_camera_time_is_known() {
        let mut phone = PhoneStages {
            camera_ms: Some(58.0),
            encode_ms: 29.0,
            send_ms: 1.0,
            network_ms: 4.5,
        };
        let known = details(Some(phone));
        assert!(known.contains("Camera               58.0 ms\nEncoding             29.0 ms"));
        assert!(known.contains("Total without camera 39.0 ms (target 35 ms)"));

        phone.camera_ms = None;
        phone.encode_ms = 87.0;
        let no_camera = details(Some(phone));
        assert!(no_camera.starts_with("Camera and encoding  87.0 ms\n"));
        assert!(no_camera.contains("Total without camera unknown\n"));

        let no_phone = details(None);
        assert!(no_phone.contains("Network              unknown\n"));
        assert!(no_phone.contains("Decoding             4.0 ms\n"));
        assert!(!no_phone.contains("target"));
    }
}
