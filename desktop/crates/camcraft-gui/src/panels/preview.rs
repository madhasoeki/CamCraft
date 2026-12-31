use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2};

use crate::session::{ConnectionMode, UsbTransportMode};
use crate::theme::{
    self, COLOR_ACCENT_BLUE, COLOR_BG_STAGE, COLOR_BORDER_SUBTLE, COLOR_STATUS_AMBER,
    COLOR_STATUS_EMERALD, COLOR_TEXT_MUTED, COLOR_TEXT_PRIMARY, COLOR_TEXT_SECONDARY, StudioIcon,
};
use crate::{CamCraftApp, ConnectionStatus};

use super::fit_aspect;

/// Renders the Left 70% Cinema Preview Canvas.
pub(crate) fn render_preview_canvas(app: &mut CamCraftApp, ui: &mut egui::Ui, size: Vec2) {
    let inner_w = (size.x - 4.0).max(160.0);
    let inner_h = (size.y - 4.0).max(140.0);

    theme::stage_frame().show(ui, |ui| {
        ui.set_min_size(Vec2::new(inner_w, inner_h));
        ui.set_max_size(Vec2::new(inner_w, inner_h));

        let stage_rect = ui.available_rect_before_wrap();
        let _ = ui.allocate_rect(stage_rect, egui::Sense::hover());

        if app.is_connected() && !app.preview_enabled {
            render_paused_preview_card(app, ui, stage_rect);
        } else if app.is_connected()
            && let Some(ref tex) = app.preview_texture
        {
            let tex_size = tex.resolution_vec2();
            let swapped = app.rotation_deg == 90 || app.rotation_deg == 270;
            let logical_aspect = if tex_size.y > 0.0 {
                if swapped {
                    tex_size.y / tex_size.x
                } else {
                    tex_size.x / tex_size.y
                }
            } else {
                16.0 / 9.0
            };

            let padded_w = (stage_rect.width() - 16.0).max(80.0);
            let padded_h = (stage_rect.height() - 16.0).max(80.0);
            let (draw_w, draw_h) = fit_aspect(padded_w, padded_h, logical_aspect);
            let center = stage_rect.center();

            let uv = if app.mirror_horizontal {
                Rect::from_min_max(Pos2::new(1.0, 0.0), Pos2::new(0.0, 1.0))
            } else {
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0))
            };

            let (img_w, img_h) = if swapped {
                (draw_h, draw_w)
            } else {
                (draw_w, draw_h)
            };
            let img_rect = Rect::from_center_size(center, Vec2::new(img_w, img_h));

            let mut image = egui::Image::new((tex.id(), Vec2::new(img_w, img_h))).uv(uv);
            if app.rotation_deg != 0 {
                let radians = (app.rotation_deg as f32).to_radians();
                image = image.rotate(radians, Vec2::splat(0.5));
            }
            image.paint_at(ui, img_rect);

            if app.show_grid {
                let visual_rect = Rect::from_center_size(center, Vec2::new(draw_w, draw_h));
                paint_rule_of_thirds(ui.painter(), visual_rect);
            }

            render_live_canvas_overlays(app, ui, stage_rect);
        } else if let ConnectionStatus::Reconnecting { mode, attempt } = app.status {
            render_reconnecting_stage_card(app, ui, stage_rect, mode.label(), attempt);
        } else if app.is_connected() {
            let waiting_for_phone = app.status
                == ConnectionStatus::Connected(ConnectionMode::UsbAoa)
                && app.stats.total_frames == 0;
            let (title, hint) = if waiting_for_phone {
                (
                    "Waiting for Your Phone",
                    "If the phone asks about the USB accessory, choose CamCraft and confirm.",
                )
            } else {
                (
                    "Connected — Waiting for H.264 Keyframe",
                    "Video will appear as soon as the first IDR frame arrives.",
                )
            };
            render_centered_stage_card(ui, stage_rect, |ui| {
                ui.vertical_centered(|ui| {
                    theme::icon_widget(ui, 26.0, StudioIcon::Camera, COLOR_ACCENT_BLUE);
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(title)
                            .color(COLOR_TEXT_PRIMARY)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(hint).color(COLOR_TEXT_MUTED).small());
                });
            });
        } else {
            render_disconnected_quickstart_card(app, ui, stage_rect);
        }
    });
}

fn paint_rule_of_thirds(painter: &egui::Painter, rect: Rect) {
    let stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(248, 250, 252, 68));
    for frac in [1.0 / 3.0, 2.0 / 3.0] {
        let x = rect.min.x + rect.width() * frac;
        let y = rect.min.y + rect.height() * frac;
        painter.line_segment([Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)], stroke);
        painter.line_segment([Pos2::new(rect.min.x, y), Pos2::new(rect.max.x, y)], stroke);
    }
}

fn render_live_canvas_overlays(app: &mut CamCraftApp, ui: &mut egui::Ui, stage_rect: Rect) {
    // Top-left LIVE pill
    let top_left_rect = Rect::from_min_size(
        Pos2::new(stage_rect.min.x + 12.0, stage_rect.min.y + 12.0),
        Vec2::new(220.0, 30.0),
    );
    let mut tl_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("canvas_tl_overlay")
            .max_rect(top_left_rect),
    );
    tl_ui.horizontal(|ui| {
        let (w, h) = if app.frame_width > 0 && app.frame_height > 0 {
            (app.frame_width, app.frame_height)
        } else {
            (app.selected_width, app.selected_height)
        };
        let pill_bg = Color32::from_rgba_unmultiplied(0x0D, 0x0F, 0x14, 215);
        theme::pill_badge_dot(
            ui,
            &format!("LIVE • {w}x{h}"),
            COLOR_STATUS_EMERALD,
            COLOR_TEXT_PRIMARY,
            pill_bg,
        );
    });

    // Top-right Rule-of-Thirds Grid toggle
    let top_right_rect = Rect::from_min_size(
        Pos2::new(stage_rect.max.x - 94.0, stage_rect.min.y + 12.0),
        Vec2::new(82.0, 30.0),
    );
    let mut tr_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("canvas_tr_overlay")
            .max_rect(top_right_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    if theme::pill_toggle_chip(&mut tr_ui, app.show_grid, Some(StudioIcon::Grid), "Grid")
        .on_hover_text("Toggle Rule-of-Thirds composition grid")
        .clicked()
    {
        app.show_grid = !app.show_grid;
    }

    // Bottom-right compact floating quick-action bar
    let bar_rect = Rect::from_min_max(
        Pos2::new(stage_rect.min.x + 12.0, stage_rect.max.y - 46.0),
        Pos2::new(stage_rect.max.x - 12.0, stage_rect.max.y - 12.0),
    );
    let mut br_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("canvas_br_overlay")
            .max_rect(bar_rect)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(0x16, 0x1A, 0x22, 228))
        .stroke(Stroke::new(1.0, COLOR_BORDER_SUBTLE))
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(&mut br_ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                let pause_resp = theme::pill_toggle_chip(
                    ui,
                    false,
                    Some(StudioIcon::Pause),
                    "Pause Preview [P]",
                )
                .on_hover_text("Pause GPU preview for lowest CPU/GPU usage (P)");
                if pause_resp.clicked() {
                    app.toggle_preview();
                }

                let mirror_resp = theme::pill_toggle_chip(
                    ui,
                    app.mirror_horizontal,
                    Some(StudioIcon::Mirror),
                    "Mirror [H]",
                )
                .on_hover_text("Flip video horizontally on preview & virtual camera (H)");
                if mirror_resp.clicked() {
                    app.toggle_mirror();
                }

                let rot_resp = theme::pill_toggle_chip(
                    ui,
                    app.rotation_deg != 0,
                    Some(StudioIcon::Rotate),
                    &format!("Rotate {}° [R]", app.rotation_deg),
                )
                .on_hover_text("Rotate +90° clockwise on preview & virtual camera (R)");
                if rot_resp.clicked() {
                    app.rotate_cw_90();
                }

                ui.add_enabled_ui(app.audio_enabled, |ui| {
                    let mute_icon = if app.audio_muted {
                        StudioIcon::MicOff
                    } else {
                        StudioIcon::Mic
                    };
                    let mute_label = if app.audio_muted {
                        "Unmute [M]"
                    } else {
                        "Mute [M]"
                    };
                    let mute_resp =
                        theme::pill_toggle_chip(ui, app.audio_muted, Some(mute_icon), mute_label)
                            .on_hover_text("Mute / unmute virtual microphone (M)");
                    if mute_resp.clicked() {
                        app.toggle_mute();
                    }
                });
            });
        });
}

fn render_paused_preview_card(app: &mut CamCraftApp, ui: &mut egui::Ui, stage_rect: Rect) {
    render_centered_stage_card(ui, stage_rect, |ui| {
        ui.vertical_centered(|ui| {
            ui.horizontal(|ui| {
                theme::icon_widget(ui, 18.0, StudioIcon::Bolt, COLOR_STATUS_EMERALD);
                ui.label(
                    egui::RichText::new("Preview Paused — Eco / OBS Low-Latency Mode")
                        .color(COLOR_TEXT_PRIMARY)
                        .size(15.0)
                        .strong(),
                );
            });
            ui.add_space(8.0);

            let (w, h) = if app.frame_width > 0 && app.frame_height > 0 {
                (app.frame_width, app.frame_height)
            } else {
                (app.selected_width, app.selected_height)
            };
            ui.label(
                egui::RichText::new(format!(
                    "{w}x{h} • {:.1} FPS • {:.2} Mbps",
                    app.stats.fps, app.stats.bitrate_mbps
                ))
                .color(COLOR_ACCENT_BLUE)
                .monospace()
                .strong(),
            );
            ui.add_space(4.0);

            let vcam_target = app.vcam_status_target_label();
            let vcam_status = if app.vcam_active {
                format!("{vcam_target} Active (OBS / Browser / Discord Ready)")
            } else {
                format!("{vcam_target} Inactive")
            };
            ui.label(
                egui::RichText::new(vcam_status)
                    .color(if app.vcam_active {
                        COLOR_STATUS_EMERALD
                    } else {
                        COLOR_TEXT_MUTED
                    })
                    .small(),
            );
            ui.add_space(12.0);
            if theme::icon_action_button(
                ui,
                StudioIcon::Play,
                "Resume Preview [P]",
                COLOR_ACCENT_BLUE,
                COLOR_TEXT_PRIMARY,
                Vec2::new(175.0, 30.0),
            )
            .clicked()
            {
                app.set_preview_enabled(true);
            }
        });
    });
}

fn render_reconnecting_stage_card(
    app: &CamCraftApp,
    ui: &mut egui::Ui,
    stage_rect: Rect,
    mode_label: &str,
    attempt: u32,
) {
    render_centered_stage_card(ui, stage_rect, |ui| {
        ui.vertical_centered(|ui| {
            theme::pill_badge_dot(
                ui,
                "Reconnecting",
                COLOR_STATUS_AMBER,
                COLOR_STATUS_AMBER,
                COLOR_BG_STAGE,
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!(
                    "Retrying {mode_label} connection every 2s (attempt #{attempt})"
                ))
                .color(COLOR_TEXT_PRIMARY)
                .strong(),
            );
            if app.vcam_active {
                let vcam_target = app.vcam_status_target_label();
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!(
                        "{vcam_target} remains active in Standby Frame mode (OBS/Discord safe)"
                    ))
                    .color(COLOR_TEXT_MUTED)
                    .small(),
                );
            }
        });
    });
}

fn render_disconnected_quickstart_card(app: &mut CamCraftApp, ui: &mut egui::Ui, stage_rect: Rect) {
    render_centered_stage_card(ui, stage_rect, |ui| {
        ui.set_max_width(420.0);
        ui.horizontal(|ui| {
            theme::icon_widget(ui, 22.0, StudioIcon::BrandMark, COLOR_ACCENT_BLUE);
            ui.label(
                egui::RichText::new("CamCraft Studio Preview")
                    .color(COLOR_TEXT_PRIMARY)
                    .size(16.0)
                    .strong(),
            );
        });
        ui.add_space(8.0);

        step_row(ui, "1", "Open CamCraft on your Android phone.");
        ui.add_space(6.0);
        step_row(
            ui,
            "2",
            "Plug in USB & tap Allow, or pick Wi-Fi in the Connect tab.",
        );
        ui.add_space(12.0);

        let cta_label = match app.usb_transport {
            UsbTransportMode::DirectAoa => "Connect via USB (Plug & Play)",
            UsbTransportMode::LegacyAdb => "Connect via USB (ADB)",
        };
        ui.add_enabled_ui(!app.is_busy(), |ui| {
            if theme::icon_action_button(
                ui,
                StudioIcon::Usb,
                cta_label,
                COLOR_ACCENT_BLUE,
                COLOR_TEXT_PRIMARY,
                Vec2::new(ui.available_width().min(250.0), 32.0),
            )
            .clicked()
            {
                app.connect_usb();
            }
        });
    });
}

fn step_row(ui: &mut egui::Ui, num: &str, text: &str) {
    ui.horizontal(|ui| {
        theme::pill_badge(
            ui,
            num,
            COLOR_ACCENT_BLUE,
            COLOR_ACCENT_BLUE.gamma_multiply(0.16),
        );
        ui.label(egui::RichText::new(text).color(COLOR_TEXT_SECONDARY));
    });
}

fn render_centered_stage_card(
    ui: &mut egui::Ui,
    stage_rect: Rect,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let card_w = 450.0_f32.min((stage_rect.width() - 32.0).max(200.0));
    let card_h = 204.0_f32.min((stage_rect.height() - 32.0).max(120.0));
    let card_rect = Rect::from_center_size(stage_rect.center(), Vec2::new(card_w, card_h));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("stage_centered_card")
            .max_rect(card_rect),
    );
    theme::card_frame().show(&mut child, |ui| {
        ui.set_min_width(ui.available_width());
        add_contents(ui);
    });
}
