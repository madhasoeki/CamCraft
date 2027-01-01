use eframe::egui;

use crate::CamCraftApp;
use crate::theme::{self, COLOR_WARNING, SliderFormat};

use super::{frame_rates, resolution_label, resolution_options_for_camera};

pub(super) fn render_camera_tab(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    theme::section_title(ui, "Video");
    render_video_settings(app, ui);
    super::section_divider(ui);
    theme::section_title(ui, "Image");
    render_image_settings(app, ui);
}

/// Shows the settings that restart the camera. `CamCraftApp::flush_stream_settings` sends them.
fn render_video_settings(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    let lenses: Vec<(String, String)> = app
        .cameras
        .iter()
        .map(|cam| (cam.id.clone(), cam.label.replace(" Camera", "")))
        .collect();
    let lens = lenses
        .iter()
        .find(|(id, _)| *id == app.selected_camera_id)
        .map_or_else(
            || format!("Camera {}", app.selected_camera_id),
            |(_, label)| label.clone(),
        );
    if theme::select_row(ui, "Lens", &lens, &mut app.selected_camera_id, &lenses) {
        app.fit_stream_to_camera();
    }

    let mut size = (app.selected_width, app.selected_height);
    let max_fps = app.selected_max_fps();
    let sizes = resolution_options_for_camera(app.active_camera_info());
    let size_label = resolution_label(size.0, size.1, max_fps);
    if theme::select_row(ui, "Resolution", &size_label, &mut size, &sizes) {
        (app.selected_width, app.selected_height) = size;
        app.fit_stream_to_camera();
    }

    let rates: Vec<(u32, String)> = frame_rates(app.selected_max_fps())
        .iter()
        .map(|&fps| (fps, format!("{fps} fps")))
        .collect();
    let rate = format!("{} fps", app.selected_fps);
    theme::select_row(ui, "Frame rate", &rate, &mut app.selected_fps, &rates);
    if let Some(max_fps) = app.selected_max_fps()
        && max_fps < app.selected_fps
    {
        let warning = format!("This lens reaches {max_fps} fps at this resolution.");
        theme::caption(ui, &warning, COLOR_WARNING);
    }

    let format = SliderFormat {
        suffix: " Mbps",
        decimals: 0,
        step: 1.0,
    };
    theme::slider_row(ui, "Bitrate", &mut app.bitrate_mbps, 4..=40, &format);
}

/// Shows the settings that change the picture without restarting the camera.
fn render_image_settings(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    let (max_zoom, ev_range, min_focus_distance) = match app.active_camera_info() {
        Some(cam) => (
            cam.max_zoom.max(1.0),
            cam.ev_range,
            cam.min_focus_distance.max(0.0),
        ),
        None => (5.0, (-2.0, 2.0), 0.0),
    };
    let mut changed = false;

    let format = SliderFormat {
        suffix: "×",
        decimals: 1,
        step: 0.1,
    };
    ui.add_enabled_ui(max_zoom > 1.0, |ui| {
        changed |= theme::slider_row(ui, "Zoom", &mut app.zoom_ratio, 1.0..=max_zoom, &format);
    });

    let ev_supported = ev_range.1 > ev_range.0;
    let ev_range = if ev_supported { ev_range } else { (-2.0, 2.0) };
    let format = SliderFormat {
        suffix: " EV",
        decimals: 1,
        step: 0.1,
    };
    ui.add_enabled_ui(ev_supported, |ui| {
        changed |= theme::slider_row(
            ui,
            "Exposure",
            &mut app.exposure_ev,
            ev_range.0..=ev_range.1,
            &format,
        );
    });

    changed |= theme::toggle_row(ui, "Autofocus", &mut app.autofocus);
    if !app.autofocus && min_focus_distance > 0.0 {
        let format = SliderFormat {
            suffix: " D",
            decimals: 1,
            step: 0.1,
        };
        changed |= theme::slider_row(
            ui,
            "Focus",
            &mut app.focus_distance,
            0.0..=min_focus_distance,
            &format,
        );
        let distance = crate::format_focus_distance_label(app.focus_distance);
        theme::caption(ui, &distance, theme::COLOR_TEXT_SECONDARY);
    }

    ui.add_enabled_ui(app.camera_has_flash(), |ui| {
        changed |= theme::toggle_row(ui, "Torch", &mut app.torch_on);
    });
    changed |= theme::toggle_row(ui, "Mirror", &mut app.mirror_horizontal);
    let angles = [0, 90, 180, 270].map(|deg| (deg, format!("{deg}°")));
    let angle = format!("{}°", app.rotation_deg);
    changed |= theme::select_row(ui, "Rotation", &angle, &mut app.rotation_deg, &angles);

    if changed {
        app.mark_params_dirty();
    }
}
