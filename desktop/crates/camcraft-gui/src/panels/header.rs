use eframe::egui::{self, Color32, RichText};

use crate::session::{GuiCommand, UpdateUiState};
use crate::theme::{
    self, ButtonKind, COLOR_ACCENT, COLOR_DANGER_SURFACE, COLOR_LIVE, COLOR_PANEL,
    COLOR_TEXT_SECONDARY, COLOR_WARNING, StudioIcon,
};
use crate::{AppView, CamCraftApp};

/// Shows the logo, the connected phone, and the buttons for Settings and Disconnect.
pub(crate) fn render_top_bar(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    ui.horizontal_centered(|ui| {
        if app.view == AppView::Settings {
            if theme::icon_button(ui, StudioIcon::Back, "Back", None).clicked() {
                app.view = AppView::Main;
            }
            ui.label(theme::strong("Settings", 14.0));
            return;
        }

        theme::icon_widget(ui, 36.0, StudioIcon::BrandMark, Color32::WHITE);
        ui.add_space(4.0);
        // The phone is known before it approves this PC, but it is not connected yet.
        let approved = app.pairing_code.is_none();
        match (&app.device_name, app.connection_mode()) {
            (Some(name), Some(mode)) if approved => {
                let reconnecting = app.is_reconnecting();
                theme::status_dot(
                    ui,
                    if reconnecting {
                        COLOR_WARNING
                    } else {
                        COLOR_LIVE
                    },
                );
                ui.label(theme::strong(name, 14.0));
                let state = if reconnecting {
                    "Connection lost".to_owned()
                } else {
                    format!("Connected {}", mode.phrase())
                };
                ui.label(RichText::new(state).color(COLOR_TEXT_SECONDARY));
            }
            _ => {
                ui.label(theme::strong("CamCraft", 14.0));
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.is_busy() && app.device_name.is_some() && approved {
                let label = if app.is_reconnecting() {
                    "Stop trying"
                } else {
                    "Disconnect"
                };
                if theme::button(ui, label, ButtonKind::Secondary).clicked() {
                    app.session.send(GuiCommand::Disconnect);
                }
            }
            if theme::icon_button(ui, StudioIcon::Settings, "Settings", None).clicked() {
                app.view = AppView::Settings;
            }
        });
    });
}

/// Shows a full-width message below the top bar, with its buttons on the right.
fn strip(ui: &mut egui::Ui, id: &str, fill: Color32, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Panel::top(id)
        .frame(
            egui::Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(16, 6)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(32.0);
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    add_contents,
                );
            });
        });
}

/// Shows text in the space that the buttons of a [`strip`] leave, cut off when it is too long.
fn strip_text(ui: &mut egui::Ui, title: &str, detail: &str) {
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.label(theme::strong(title, 13.0));
        if !detail.is_empty() {
            ui.add(egui::Label::new(RichText::new(detail).color(COLOR_TEXT_SECONDARY)).truncate());
        }
    });
}

/// Shows the last problem until it is solved or the user closes the message.
pub(crate) fn render_problem_strip(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    if app.is_reconnecting() {
        return; // The screen itself says why the connection was lost.
    }
    let Some(message) = app
        .status_message
        .clone()
        .or_else(|| app.vcam_error.clone())
    else {
        return;
    };
    strip(ui, "problem_strip", COLOR_DANGER_SURFACE, |ui| {
        if theme::button(ui, "Close", ButtonKind::Quiet).clicked()
            && app.status_message.take().is_none()
        {
            app.vcam_error = None;
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(message).wrap());
        });
    });
}

/// Shows a new release, its download progress, or how to finish the update.
pub(crate) fn render_update_strip(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    if app.update_banner_dismissed {
        return;
    }
    let state = app.update_state.clone();
    let fill = match state {
        UpdateUiState::Idle | UpdateUiState::Checking | UpdateUiState::UpToDate => return,
        UpdateUiState::Failed { .. } => COLOR_DANGER_SURFACE,
        _ => COLOR_PANEL,
    };
    strip(ui, "update_strip", fill, |ui| match state {
        UpdateUiState::Available(release) => {
            if theme::button(ui, "Update", ButtonKind::Secondary).clicked() {
                app.session.send(GuiCommand::InstallUpdate(release.clone()));
            }
            later_button(app, ui);
            strip_text(
                ui,
                &format!("CamCraft {} is available", release.version),
                &summarize_release_notes(&release.release_notes),
            );
        }
        UpdateUiState::Downloading {
            version,
            progress,
            downloaded_bytes,
            total_bytes,
        } => {
            ui.add(
                egui::ProgressBar::new(progress)
                    .desired_width(200.0)
                    .desired_height(4.0)
                    .fill(COLOR_ACCENT),
            );
            const MB: f64 = 1024.0 * 1024.0;
            let done = downloaded_bytes as f64 / MB;
            let total = total_bytes as f64 / MB;
            strip_text(
                ui,
                &format!("Downloading CamCraft {version}"),
                &format!("{done:.0} of {total:.0} MB"),
            );
        }
        UpdateUiState::Installing { version } => {
            ui.spinner();
            strip_text(ui, &format!("Installing CamCraft {version}"), "");
        }
        UpdateUiState::RestartRequired { version, .. } => {
            if theme::button(ui, "Restart", ButtonKind::Secondary).clicked() {
                app.restart_after_update(ui.ctx());
            }
            later_button(app, ui);
            strip_text(
                ui,
                &format!("CamCraft {version} is installed"),
                "Restart to use it.",
            );
        }
        UpdateUiState::PackageDownloaded {
            version,
            install_command,
            ..
        } => {
            if theme::button(ui, "Copy command", ButtonKind::Secondary).clicked() {
                ui.ctx().copy_text(install_command.clone());
            }
            later_button(app, ui);
            strip_text(
                ui,
                &format!("CamCraft {version} is downloaded"),
                &format!("Finish in the installer, or run: {install_command}"),
            );
        }
        UpdateUiState::Failed {
            message,
            retry_release,
        } => {
            if theme::button(ui, "Try again", ButtonKind::Secondary).clicked() {
                app.session.send(match retry_release {
                    Some(release) => GuiCommand::InstallUpdate(release),
                    None => GuiCommand::CheckForUpdates { silent: false },
                });
            }
            later_button(app, ui);
            strip_text(ui, "The update did not work", &message);
        }
        UpdateUiState::Idle | UpdateUiState::Checking | UpdateUiState::UpToDate => {}
    });
}

fn later_button(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    if theme::button(ui, "Later", ButtonKind::Quiet).clicked() {
        app.update_banner_dismissed = true;
    }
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
