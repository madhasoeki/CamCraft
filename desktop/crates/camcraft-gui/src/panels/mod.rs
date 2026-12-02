//! ArtCraft Studio v2 UI panels for `camcraft-gui`:
//! - Top Studio Header & Telemetry Strip (`header`)
//! - Left 70% Cinema Preview Canvas (`preview`)
//! - Right 30% Tabbed Inspector (`connect` | `camera` | `audio`)

mod audio;
mod camera;
mod connect;
mod header;
mod preview;

use camcraft_protocol::CameraInfo;
use eframe::egui;

use crate::{CamCraftApp, InspectorTab, STANDARD_RESOLUTIONS};

pub(crate) use header::{render_telemetry_bar, render_update_banner};
pub(crate) use preview::render_preview_canvas;

/// Formats a resolution label cleanly for dropdown display.
#[must_use]
pub(crate) fn format_resolution_label(width: u32, height: u32, max_fps: Option<u32>) -> String {
    let tag = match (width, height) {
        (1280, 720) => "720p",
        (1920, 1080) => "1080p",
        (2560, 1440) => "1440p",
        (3840, 2160) => "4K UHD",
        _ => "",
    };
    match (tag.is_empty(), max_fps) {
        (false, Some(fps)) => format!("{width}x{height} ({tag} • max {fps}fps)"),
        (false, None) => format!("{width}x{height} ({tag})"),
        (true, Some(fps)) => format!("{width}x{height} (max {fps}fps)"),
        (true, None) => format!("{width}x{height}"),
    }
}

/// Returns deduplicated, sorted `(width, height, label)` resolution choices for `cam`,
/// falling back to [`STANDARD_RESOLUTIONS`] when capabilities are unavailable.
#[must_use]
pub(crate) fn resolution_options_for_camera(cam: Option<&CameraInfo>) -> Vec<(u32, u32, String)> {
    let Some(info) = cam else {
        return STANDARD_RESOLUTIONS
            .iter()
            .map(|&(w, h, label)| (w, h, label.to_owned()))
            .collect();
    };

    if info.resolutions.is_empty() {
        return STANDARD_RESOLUTIONS
            .iter()
            .map(|&(w, h, label)| (w, h, label.to_owned()))
            .collect();
    }

    let mut deduped: Vec<(u32, u32, u32)> = Vec::new();
    for opt in &info.resolutions {
        if opt.width == 0 || opt.height == 0 {
            continue;
        }
        if let Some(existing) = deduped
            .iter_mut()
            .find(|(w, h, _)| *w == opt.width && *h == opt.height)
        {
            existing.2 = existing.2.max(opt.max_fps);
        } else {
            deduped.push((opt.width, opt.height, opt.max_fps));
        }
    }

    if deduped.is_empty() {
        return STANDARD_RESOLUTIONS
            .iter()
            .map(|&(w, h, label)| (w, h, label.to_owned()))
            .collect();
    }

    deduped.sort_by_key(|&(w, h, _)| (w.saturating_mul(h), w));
    deduped
        .into_iter()
        .map(|(w, h, max_fps)| (w, h, format_resolution_label(w, h, Some(max_fps))))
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

/// Renders the Right 30% Tabbed Inspector (`Connect` | `Camera` | `Audio`).
pub(crate) fn render_inspector_tabs(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    crate::theme::segmented_tab(
        ui,
        &mut app.active_tab,
        &[
            (InspectorTab::Connect, "Connect"),
            (InspectorTab::Camera, "Camera"),
            (InspectorTab::Audio, "Audio"),
        ],
    );
    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match app.active_tab {
            InspectorTab::Connect => connect::render_connect_tab(app, ui),
            InspectorTab::Camera => camera::render_camera_tab(app, ui),
            InspectorTab::Audio => audio::render_audio_tab(app, ui),
        });
}

pub(super) fn separator_dot(ui: &mut egui::Ui) {
    ui.label(egui::RichText::new("•").color(crate::theme::COLOR_TEXT_MUTED));
}
