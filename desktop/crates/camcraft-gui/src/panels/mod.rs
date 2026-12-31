//! Screens and bars of `camcraft-gui`: the top bar and message strips (`header`), the status bar,
//! the screens for connecting and settings, the video stage (`preview`), and the inspector with
//! its `camera` and `audio` tabs.

mod audio;
mod camera;
mod connect;
mod header;
mod preview;
mod settings;
mod status_bar;

use camcraft_protocol::CameraInfo;
use eframe::egui;

use crate::{CamCraftApp, InspectorTab, STANDARD_RESOLUTIONS, theme};

pub(crate) use connect::{render_connect_screen, render_waiting_screen};
pub(crate) use header::{render_problem_strip, render_top_bar, render_update_strip};
pub(crate) use preview::render_stage;
pub(crate) use settings::render_settings_screen;
pub(crate) use status_bar::render_status_bar;

/// Returns the usual name of a video size, such as `1080p`.
#[must_use]
pub(crate) fn resolution_name(width: u32, height: u32) -> String {
    match (width, height) {
        (1280, 720) => "720p".to_owned(),
        (1920, 1080) => "1080p".to_owned(),
        (2560, 1440) => "1440p".to_owned(),
        (3840, 2160) => "4K".to_owned(),
        _ => format!("{width} × {height}"),
    }
}

/// Names a video size, and its highest frame rate when that is below 60 fps.
#[must_use]
pub(crate) fn resolution_label(width: u32, height: u32, max_fps: Option<u32>) -> String {
    let name = resolution_name(width, height);
    match max_fps {
        Some(fps) if fps < 60 => format!("{name} (max {fps} fps)"),
        _ => name,
    }
}

/// Returns the frame rates to offer for a video size that reaches `max_fps`.
#[must_use]
pub(crate) const fn frame_rates(max_fps: Option<u32>) -> &'static [u32] {
    match max_fps {
        Some(fps) if fps < 60 => &[30],
        _ => &[30, 60],
    }
}

/// Returns the video sizes of `cam` with their labels, smallest first and without duplicates.
/// Falls back to [`STANDARD_RESOLUTIONS`] when the phone reports none.
#[must_use]
pub(crate) fn resolution_options_for_camera(cam: Option<&CameraInfo>) -> Vec<((u32, u32), String)> {
    let mut sizes: Vec<(u32, u32, u32)> = Vec::new();
    for option in cam.map_or(&[][..], |cam| &cam.resolutions) {
        if option.width == 0 || option.height == 0 {
            continue;
        }
        match sizes
            .iter_mut()
            .find(|(w, h, _)| *w == option.width && *h == option.height)
        {
            Some(existing) => existing.2 = existing.2.max(option.max_fps),
            None => sizes.push((option.width, option.height, option.max_fps)),
        }
    }
    if sizes.is_empty() {
        return STANDARD_RESOLUTIONS
            .iter()
            .map(|&(w, h)| ((w, h), resolution_name(w, h)))
            .collect();
    }

    sizes.sort_by_key(|&(w, h, _)| (w.saturating_mul(h), w));
    sizes
        .into_iter()
        .map(|(w, h, max_fps)| ((w, h), resolution_label(w, h, Some(max_fps))))
        .collect()
}

/// Computes `(width, height)` fitted within `avail_w x avail_h` preserving `aspect`.
#[must_use]
pub(crate) fn fit_aspect(avail_w: f32, avail_h: f32, aspect: f32) -> (f32, f32) {
    if avail_w <= 0.0 || avail_h <= 0.0 || aspect <= 0.0 {
        return (avail_w.max(1.0), avail_h.max(1.0));
    }
    let avail_aspect = avail_w / avail_h;
    if avail_aspect > aspect {
        let h = avail_h;
        (h * aspect, h)
    } else {
        let w = avail_w;
        (w, w / aspect)
    }
}

/// Shows the `Camera` and `Audio` tabs next to the video.
pub(crate) fn render_inspector(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(16, 0))
        .show(ui, |ui| {
            theme::tabs(
                ui,
                &mut app.active_tab,
                &[
                    (InspectorTab::Camera, "Camera"),
                    (InspectorTab::Audio, "Audio"),
                ],
            );
        });
    full_width_line(ui);

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new().inner_margin(16.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add_enabled_ui(app.is_connected(), |ui| match app.active_tab {
                    InspectorTab::Camera => camera::render_camera_tab(app, ui),
                    InspectorTab::Audio => audio::render_audio_tab(app, ui),
                });
            });
        });
}

/// Separates two groups in the inspector.
fn section_divider(ui: &mut egui::Ui) {
    ui.add_space(12.0);
    full_width_line(ui);
    ui.add_space(12.0);
}

fn full_width_line(ui: &mut egui::Ui) {
    let y = ui.cursor().top();
    ui.painter().hline(
        ui.clip_rect().x_range(),
        y,
        egui::Stroke::new(1.0, theme::COLOR_DIVIDER),
    );
    ui.add_space(1.0);
}
