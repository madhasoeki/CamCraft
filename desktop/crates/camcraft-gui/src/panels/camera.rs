use camcraft_protocol::ControlCmd;
use eframe::egui::{self, Stroke};

use crate::CamCraftApp;
use crate::session::GuiCommand;
use crate::theme::{
    self, COLOR_ACCENT_BLUE, COLOR_BORDER_SUBTLE, COLOR_STATUS_AMBER, COLOR_SURFACE_ELEVATED,
    COLOR_TEXT_MUTED, COLOR_TEXT_PRIMARY, COLOR_TEXT_SECONDARY, StudioIcon,
};

use super::{format_resolution_label, resolution_options_for_camera};

pub(super) fn render_camera_tab(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    let connected = app.is_connected();

    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        theme::section_title(ui, "Stream Configuration");
        ui.add_space(8.0);

        ui.add_enabled_ui(connected, |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 95.0).max(110.0);

            theme::field_label(ui, "Camera Lens");
            let selected_label = app
                .cameras
                .iter()
                .find(|c| c.id == app.selected_camera_id)
                .map(|c| format!("{} ({})", c.label, c.facing))
                .unwrap_or_else(|| format!("Camera {}", app.selected_camera_id));

            let prev_cam_id = app.selected_camera_id.clone();
            egui::ComboBox::from_id_salt("camera_lens_combo")
                .selected_text(selected_label)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for cam in &app.cameras {
                        let label = format!("{} ({})", cam.label, cam.facing);
                        ui.selectable_value(&mut app.selected_camera_id, cam.id.clone(), label);
                    }
                });

            if app.selected_camera_id != prev_cam_id {
                let next_res = app.active_camera_info().and_then(|cam| {
                    if cam.resolutions.is_empty()
                        || cam.resolutions.iter().any(|r| {
                            r.width == app.selected_width && r.height == app.selected_height
                        })
                    {
                        None
                    } else {
                        cam.resolutions
                            .iter()
                            .find(|r| r.width == 1920 && r.height == 1080)
                            .or_else(|| cam.resolutions.last())
                            .copied()
                    }
                });
                if let Some(res) = next_res {
                    app.selected_width = res.width;
                    app.selected_height = res.height;
                    if res.max_fps < 60 && app.selected_fps > 30 {
                        app.selected_fps = 30;
                    }
                }
            }

            ui.add_space(8.0);

            theme::field_label(ui, "Resolution");
            let resolution_options = resolution_options_for_camera(app.active_camera_info());
            let selected_res_max_fps = app.active_camera_info().and_then(|cam| {
                cam.resolutions
                    .iter()
                    .find(|r| r.width == app.selected_width && r.height == app.selected_height)
                    .map(|r| r.max_fps)
            });
            let res_label = format_resolution_label(
                app.selected_width,
                app.selected_height,
                selected_res_max_fps,
            );

            egui::ComboBox::from_id_salt("resolution_combo")
                .selected_text(res_label)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (w, h, label) in &resolution_options {
                        let is_sel = app.selected_width == *w && app.selected_height == *h;
                        if ui.selectable_label(is_sel, label).clicked() {
                            app.selected_width = *w;
                            app.selected_height = *h;
                        }
                    }
                });

            ui.add_space(8.0);

            theme::field_label(ui, "Frame Rate");
            theme::segmented_tab(ui, &mut app.selected_fps, &[(30, "30 FPS"), (60, "60 FPS")]);
            if let Some(max_fps) = selected_res_max_fps
                && max_fps < app.selected_fps
            {
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Sensor reports max {max_fps} FPS at {}x{}",
                        app.selected_width, app.selected_height
                    ))
                    .color(COLOR_STATUS_AMBER)
                    .small(),
                );
            }

            ui.add_space(8.0);

            ui.horizontal(|ui| {
                theme::field_label(ui, "Bitrate");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("{} Mbps", app.bitrate_mbps))
                            .color(COLOR_TEXT_PRIMARY)
                            .monospace()
                            .small()
                            .strong(),
                    );
                });
            });
            ui.add(
                egui::Slider::new(&mut app.bitrate_mbps, 4..=40)
                    .suffix(" Mbps")
                    .step_by(1.0),
            );
            ui.horizontal(|ui| {
                for preset_mbps in [6_u32, 12, 20] {
                    if theme::pill_toggle_chip(
                        ui,
                        app.bitrate_mbps == preset_mbps,
                        None,
                        &format!("{preset_mbps}M"),
                    )
                    .clicked()
                    {
                        app.bitrate_mbps = preset_mbps;
                    }
                }
            });

            ui.add_space(10.0);

            let has_pending = app.has_pending_stream_changes();
            let apply_label = if has_pending {
                "Apply Stream Settings • Pending"
            } else {
                "Apply Stream Settings"
            };
            let apply_fill = if has_pending {
                COLOR_ACCENT_BLUE
            } else {
                COLOR_SURFACE_ELEVATED
            };
            let apply_btn = egui::Button::new(
                egui::RichText::new(apply_label)
                    .color(COLOR_TEXT_PRIMARY)
                    .strong(),
            )
            .fill(apply_fill)
            .stroke(Stroke::new(
                1.0,
                if has_pending {
                    COLOR_ACCENT_BLUE
                } else {
                    COLOR_BORDER_SUBTLE
                },
            ));
            if ui
                .add_sized([ui.available_width(), 32.0], apply_btn)
                .clicked()
            {
                app.session
                    .send(GuiCommand::SendControlCmd(ControlCmd::ConfigureStream {
                        camera_id: app.selected_camera_id.clone(),
                        width: app.selected_width,
                        height: app.selected_height,
                        fps: app.selected_fps,
                        bitrate_kbps: app.bitrate_mbps * 1000,
                    }));
            }
        });
    });

    ui.add_space(10.0);

    let (max_zoom, min_ev, max_ev, has_flash, min_focus_distance) = match app.active_camera_info() {
        Some(cam) => (
            cam.max_zoom.max(1.0),
            cam.ev_range.0,
            cam.ev_range.1,
            cam.has_flash,
            cam.min_focus_distance.max(0.0),
        ),
        None => (5.0, -2.0, 2.0, true, 0.0),
    };

    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        theme::section_title(ui, "Live Image Adjustments");
        ui.add_space(8.0);

        ui.add_enabled_ui(connected, |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 95.0).max(110.0);

            ui.horizontal(|ui| {
                theme::field_label(ui, "Zoom");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("{:.2}x", app.zoom_ratio))
                            .color(COLOR_TEXT_PRIMARY)
                            .monospace()
                            .small()
                            .strong(),
                    );
                });
            });
            if ui
                .add(
                    egui::Slider::new(&mut app.zoom_ratio, 1.0..=max_zoom)
                        .suffix("x")
                        .fixed_decimals(2),
                )
                .changed()
            {
                app.mark_params_dirty();
            }
            ui.horizontal(|ui| {
                for z in [1.0_f32, 2.0, 3.0] {
                    let allowed = z <= max_zoom + 0.01;
                    ui.add_enabled_ui(allowed, |ui| {
                        let active = (app.zoom_ratio - z).abs() < 0.05;
                        if theme::pill_toggle_chip(ui, active, None, &format!("{z:.0}x")).clicked()
                        {
                            app.zoom_ratio = z.min(max_zoom);
                            app.mark_params_dirty();
                        }
                    });
                }
            });

            ui.add_space(8.0);

            let ev_range_valid = max_ev > min_ev;
            ui.horizontal(|ui| {
                theme::field_label(ui, "Exposure (EV)");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            ev_range_valid && app.exposure_ev.abs() > 0.01,
                            egui::Button::new(
                                egui::RichText::new("Reset 0.0")
                                    .color(COLOR_TEXT_SECONDARY)
                                    .small(),
                            )
                            .fill(COLOR_SURFACE_ELEVATED),
                        )
                        .clicked()
                    {
                        app.exposure_ev = 0.0;
                        app.mark_params_dirty();
                    }
                    ui.label(
                        egui::RichText::new(format!("{:+.1} EV", app.exposure_ev))
                            .color(COLOR_TEXT_PRIMARY)
                            .monospace()
                            .small()
                            .strong(),
                    );
                });
            });
            let ev_min = if ev_range_valid { min_ev } else { -2.0 };
            let ev_max = if ev_range_valid { max_ev } else { 2.0 };
            if ui
                .add_enabled(
                    ev_range_valid,
                    egui::Slider::new(&mut app.exposure_ev, ev_min..=ev_max)
                        .suffix(" EV")
                        .fixed_decimals(1),
                )
                .changed()
            {
                app.mark_params_dirty();
            }

            ui.add_space(8.0);
            theme::field_label(ui, "Optics & Transform");
            ui.horizontal_wrapped(|ui| {
                if theme::pill_toggle_chip(ui, app.autofocus, None, "Autofocus").clicked() {
                    app.autofocus = !app.autofocus;
                    app.mark_params_dirty();
                }

                ui.add_enabled_ui(has_flash, |ui| {
                    if theme::pill_toggle_chip(ui, app.torch_on, Some(StudioIcon::Torch), "Torch")
                        .clicked()
                    {
                        app.torch_on = !app.torch_on;
                        app.mark_params_dirty();
                    }
                });

                if theme::pill_toggle_chip(
                    ui,
                    app.mirror_horizontal,
                    Some(StudioIcon::Mirror),
                    "Mirror Horizontal [H]",
                )
                .clicked()
                {
                    app.toggle_mirror();
                }
            });

            if min_focus_distance > 0.0 {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    theme::field_label(ui, "Manual Focus");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(!app.autofocus, |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("∞")
                                            .color(COLOR_TEXT_SECONDARY)
                                            .small(),
                                    )
                                    .fill(COLOR_SURFACE_ELEVATED),
                                )
                                .clicked()
                            {
                                app.focus_distance = 0.0;
                                app.mark_params_dirty();
                            }
                        });
                        ui.label(
                            egui::RichText::new(crate::format_focus_distance_label(
                                app.focus_distance,
                            ))
                            .color(COLOR_TEXT_PRIMARY)
                            .monospace()
                            .small()
                            .strong(),
                        );
                    });
                });
                if ui
                    .add_enabled(
                        !app.autofocus,
                        egui::Slider::new(&mut app.focus_distance, 0.0..=min_focus_distance)
                            .step_by(0.1)
                            .show_value(false),
                    )
                    .changed()
                {
                    app.mark_params_dirty();
                }
                if app.autofocus {
                    ui.label(
                        egui::RichText::new("Turn off Autofocus to adjust manual focus distance")
                            .color(COLOR_TEXT_MUTED)
                            .small(),
                    );
                }
            }

            ui.add_space(8.0);
            theme::field_label(ui, "Rotation [R]");
            if theme::segmented_tab(
                ui,
                &mut app.rotation_deg,
                &[(0, "0°"), (90, "90°"), (180, "180°"), (270, "270°")],
            ) {
                app.mark_params_dirty();
            }
        });
    });
}
