use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, Vec2};

use crate::theme::{self, ButtonKind, COLOR_PANEL, COLOR_STAGE, COLOR_TEXT_SECONDARY, StudioIcon};
use crate::{CamCraftApp, ConnectionStatus};

use super::fit_aspect;

/// Space below the video for the row of quick actions.
const DOCK_AREA_HEIGHT: f32 = 68.0;

/// Shows the video of the connected phone with the quick actions below it.
pub(crate) fn render_stage(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    let stage = ui.max_rect();
    ui.painter().rect_filled(stage, 0.0, COLOR_STAGE);

    if let ConnectionStatus::Reconnecting { attempt, .. } = app.status {
        let mut hint = app.reconnect_hint(attempt);
        if app.vcam_active {
            hint.push_str("\nYour apps show a standby picture until the phone is back.");
        }
        stage_message(ui, stage, "Reconnecting", &hint, |ui| {
            ui.spinner();
        });
        return;
    }

    let (video_area, dock_area) = stage.split_top_bottom_at_y(stage.bottom() - DOCK_AREA_HEIGHT);
    if !app.preview_enabled {
        let hint = if app.vcam_active {
            "The virtual camera keeps running."
        } else {
            "The virtual camera is off."
        };
        stage_message(ui, video_area, "Preview paused", hint, |ui| {
            if theme::button(ui, "Show preview", ButtonKind::Primary).clicked() {
                app.set_preview_enabled(true);
            }
        });
    } else if let Some(texture) = &app.preview_texture {
        let video = paint_video(
            ui,
            video_area,
            texture,
            app.rotation_deg,
            app.mirror_horizontal,
        );
        if app.show_grid {
            paint_rule_of_thirds(ui.painter(), video);
        }
    } else {
        stage_message(
            ui,
            video_area,
            "Starting the video",
            "This usually takes a second or two.",
            |ui| {
                ui.spinner();
            },
        );
    }
    render_dock(app, ui, dock_area);
}

/// Paints the frame as large as fits in `area` and returns the space that it covers.
fn paint_video(
    ui: &egui::Ui,
    area: Rect,
    texture: &egui::TextureHandle,
    rotation_deg: i32,
    mirrored: bool,
) -> Rect {
    let size = texture.resolution_vec2();
    let sideways = rotation_deg == 90 || rotation_deg == 270;
    let aspect = if size.x <= 0.0 || size.y <= 0.0 {
        16.0 / 9.0
    } else if sideways {
        size.y / size.x
    } else {
        size.x / size.y
    };
    let (w, h) = fit_aspect(area.width(), area.height(), aspect);
    let video = Rect::from_center_size(area.center(), Vec2::new(w, h));

    // The image is rotated around its center, so its own size is still the unrotated one.
    let image_size = if sideways {
        Vec2::new(h, w)
    } else {
        Vec2::new(w, h)
    };
    let uv = if mirrored {
        Rect::from_min_max(Pos2::new(1.0, 0.0), Pos2::new(0.0, 1.0))
    } else {
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
    };
    let mut image = egui::Image::new((texture.id(), image_size)).uv(uv);
    if rotation_deg != 0 {
        image = image.rotate((rotation_deg as f32).to_radians(), Vec2::splat(0.5));
    }
    image.paint_at(ui, Rect::from_center_size(video.center(), image_size));
    video
}

fn paint_rule_of_thirds(painter: &egui::Painter, rect: Rect) {
    let stroke = Stroke::new(1.0, Color32::from_white_alpha(68));
    for frac in [1.0 / 3.0, 2.0 / 3.0] {
        let x = egui::lerp(rect.x_range(), frac);
        let y = egui::lerp(rect.y_range(), frac);
        painter.vline(x, rect.y_range(), stroke);
        painter.hline(rect.x_range(), y, stroke);
    }
}

/// Shows a title, one line of explanation, and an action or spinner in the middle of `area`.
fn stage_message(
    ui: &mut egui::Ui,
    area: Rect,
    title: &str,
    hint: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let rect = Rect::from_center_size(
        area.center(),
        Vec2::new((area.width() - 48.0).clamp(120.0, 480.0), 160.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.vertical_centered(|ui| {
            ui.label(theme::strong(title, 18.0));
            ui.label(RichText::new(hint).color(COLOR_TEXT_SECONDARY));
            ui.add_space(8.0);
            add_contents(ui);
        });
    });
}

fn render_dock(app: &mut CamCraftApp, ui: &mut egui::Ui, area: Rect) {
    const PADDING: f32 = 4.0;
    const GAP: f32 = 4.0;
    const BUTTONS: f32 = 6.0;
    let size = Vec2::new(
        BUTTONS * 40.0 + (BUTTONS - 1.0) * GAP + 2.0 * PADDING,
        36.0 + 2.0 * PADDING,
    );
    let rect = Rect::from_center_size(area.center(), size);
    ui.painter().rect_filled(rect, 10.0, COLOR_PANEL);

    let builder = egui::UiBuilder::new()
        .max_rect(rect.shrink(PADDING))
        .layout(egui::Layout::left_to_right(egui::Align::Center));
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = GAP;

        ui.add_enabled_ui(app.audio_enabled, |ui| {
            let (icon, label) = if app.audio_muted {
                (StudioIcon::MicOff, "Unmute the microphone (M)")
            } else {
                (StudioIcon::Mic, "Mute the microphone (M)")
            };
            if theme::icon_button(ui, icon, label, Some(app.audio_muted)).clicked() {
                app.toggle_mute();
            }
        });
        let mirrored = Some(app.mirror_horizontal);
        if theme::icon_button(ui, StudioIcon::Mirror, "Mirror (H)", mirrored).clicked() {
            app.toggle_mirror();
        }
        let rotated = Some(app.rotation_deg != 0);
        if theme::icon_button(ui, StudioIcon::Rotate, "Rotate by 90° (R)", rotated).clicked() {
            app.rotate_cw_90();
        }
        ui.add_enabled_ui(app.camera_has_flash(), |ui| {
            if theme::icon_button(ui, StudioIcon::Torch, "Torch", Some(app.torch_on)).clicked() {
                app.torch_on = !app.torch_on;
                app.mark_params_dirty();
            }
        });
        if theme::icon_button(ui, StudioIcon::Grid, "Grid", Some(app.show_grid)).clicked() {
            app.show_grid = !app.show_grid;
        }
        let (icon, label) = if app.preview_enabled {
            (StudioIcon::Pause, "Pause the preview (P)")
        } else {
            (StudioIcon::Play, "Show the preview (P)")
        };
        if theme::icon_button(ui, icon, label, None).clicked() {
            app.toggle_preview();
        }
    });
}
