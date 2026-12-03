use eframe::egui::{self, Stroke, Vec2};

use crate::CamCraftApp;
use crate::theme::{
    self, COLOR_BG_CANVAS, COLOR_BG_STAGE, COLOR_BORDER_SUBTLE, COLOR_STATUS_AMBER,
    COLOR_STATUS_EMERALD, COLOR_STATUS_ROSE, COLOR_SURFACE_ELEVATED, COLOR_TEXT_MUTED,
    COLOR_TEXT_PRIMARY, COLOR_TEXT_SECONDARY, StudioIcon,
};

pub(super) fn render_audio_tab(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    let connected = app.is_connected();

    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            theme::icon_widget(
                ui,
                15.0,
                if app.audio_muted {
                    StudioIcon::MicOff
                } else {
                    StudioIcon::Mic
                },
                if connected && app.vmic_active && !app.audio_muted {
                    COLOR_STATUS_EMERALD
                } else {
                    COLOR_TEXT_MUTED
                },
            );
            theme::section_title(
                ui,
                if cfg!(target_os = "windows") {
                    "Virtual Microphone (WASAPI)"
                } else {
                    "PipeWire Virtual Microphone"
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (badge_text, badge_dot) = if connected && app.vmic_active {
                    ("Active", COLOR_STATUS_EMERALD)
                } else {
                    ("Standby", COLOR_TEXT_MUTED)
                };
                theme::pill_badge_dot(
                    ui,
                    badge_text,
                    badge_dot,
                    COLOR_TEXT_SECONDARY,
                    COLOR_BG_STAGE,
                );
            });
        });

        ui.add_space(6.0);
        egui::Frame::new()
            .fill(COLOR_BG_STAGE)
            .stroke(Stroke::new(1.0, COLOR_BORDER_SUBTLE))
            .corner_radius(6.0)
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                theme::field_label(
                    ui,
                    if cfg!(target_os = "windows") {
                        "WASAPI Output Device"
                    } else {
                        "PipeWire Source"
                    },
                );
                ui.label(
                    egui::RichText::new(&app.vmic_name)
                        .color(COLOR_TEXT_PRIMARY)
                        .monospace()
                        .small(),
                );
                let ch_label = if app.audio_channels == 2 {
                    "Stereo (2ch)"
                } else {
                    "Mono (1ch)"
                };
                let codec_label = if app.audio_codec.eq_ignore_ascii_case("opus") {
                    format!("OPUS {} kbps", app.audio_bitrate_kbps)
                } else {
                    "PCM S16LE".to_owned()
                };
                ui.label(
                    egui::RichText::new(format!("48 kHz • {ch_label} • {codec_label}"))
                        .color(COLOR_TEXT_SECONDARY)
                        .small(),
                );
            });

        if let Some(ref err) = app.vmic_error {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!("Virtual mic unavailable: {err}"))
                    .color(COLOR_STATUS_AMBER)
                    .small(),
            );
        }

        #[cfg(target_os = "windows")]
        render_windows_audio_device_selector(app, ui);

        ui.add_space(10.0);
        ui.add_enabled_ui(connected, |ui| {
            if ui
                .checkbox(&mut app.audio_enabled, "Enable Audio Forwarding")
                .changed()
            {
                app.send_audio_state();
            }

            ui.add_space(8.0);
            theme::field_label(ui, "Channels");
            if theme::segmented_tab(
                ui,
                &mut app.audio_channels,
                &[(1, "Mono (1ch)"), (2, "Stereo (2ch)")],
            ) {
                app.send_audio_state();
            }

            ui.add_space(8.0);
            theme::field_label(ui, "Audio Codec");
            let mut use_opus = app.audio_codec.eq_ignore_ascii_case("opus");
            if theme::segmented_tab(
                ui,
                &mut use_opus,
                &[(false, "PCM (Lossless)"), (true, "Opus (Low BW)")],
            ) {
                app.audio_codec = if use_opus {
                    "opus".to_owned()
                } else {
                    "pcm_s16le".to_owned()
                };
                app.send_audio_state();
            }

            if use_opus {
                ui.add_space(6.0);
                theme::field_label(ui, "Opus Bitrate");
                ui.horizontal(|ui| {
                    for kbps in [64_u32, 96, 128, 192] {
                        if theme::pill_toggle_chip(
                            ui,
                            app.audio_bitrate_kbps == kbps,
                            None,
                            &format!("{kbps}k"),
                        )
                        .clicked()
                        {
                            app.audio_bitrate_kbps = kbps;
                            app.send_audio_state();
                        }
                    }
                });
            }

            ui.add_space(8.0);
            let can_mute = connected && app.audio_enabled;
            let (mute_icon, mute_text, mute_fill) = if app.audio_muted {
                (StudioIcon::MicOff, "Unmute Mic (M)", COLOR_STATUS_ROSE)
            } else {
                (StudioIcon::Mic, "Mute Mic (M)", COLOR_SURFACE_ELEVATED)
            };

            if ui
                .add_enabled_ui(can_mute, |ui| {
                    theme::icon_action_button(
                        ui,
                        mute_icon,
                        mute_text,
                        mute_fill,
                        COLOR_TEXT_PRIMARY,
                        Vec2::new(ui.available_width(), 34.0),
                    )
                })
                .inner
                .clicked()
            {
                app.toggle_mute();
            }
        });

        ui.add_space(12.0);
        theme::render_led_vu_meter(
            ui,
            app.smoothed_level_norm,
            app.peak_hold_norm,
            app.audio_level.rms_db,
            connected && app.audio_enabled,
            app.audio_muted,
            app.audio_level.clipping,
        );
    });

    ui.add_space(10.0);
    egui::Frame::new()
        .fill(COLOR_BG_CANVAS)
        .stroke(Stroke::new(1.0, COLOR_BORDER_SUBTLE))
        .corner_radius(8.0)
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            theme::field_label(
                ui,
                if cfg!(target_os = "windows") {
                    "Tip: Select \"CABLE Input (VB-Audio Virtual Cable)\" above, then pick \"CABLE Output\" as your microphone in Discord, Zoom, OBS, or Google Meet."
                } else {
                    "Tip: Select \"CamCraft Virtual Mic\" as input in Discord, Vesktop, OBS, or Google Meet."
                },
            );
        });
}

#[cfg(target_os = "windows")]
fn render_windows_audio_device_selector(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        theme::field_label(ui, "Output Target Device");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_action_button(
                ui,
                StudioIcon::Refresh,
                "Refresh",
                COLOR_SURFACE_ELEVATED,
                COLOR_TEXT_PRIMARY,
                Vec2::new(78.0, 22.0),
            )
            .on_hover_text("Re-scan Windows WASAPI playback devices")
            .clicked()
            {
                app.refresh_audio_devices();
            }
        });
    });

    ui.add_enabled_ui(!app.is_busy(), |ui| {
        let selected_label = if app.selected_vmic_device.trim().is_empty() {
            "Auto (Virtual Cable)".to_owned()
        } else {
            app.selected_vmic_device.clone()
        };

        egui::ComboBox::from_id_salt("windows_vmic_device_combo")
            .width(ui.available_width())
            .selected_text(selected_label)
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut app.selected_vmic_device,
                    String::new(),
                    "Auto (Virtual Cable)",
                );
                for dev in &app.audio_output_devices {
                    let mut label = dev.name.clone();
                    if dev.is_virtual_cable {
                        label.push_str(" [Virtual Cable]");
                    } else if dev.is_default {
                        label.push_str(" [Default]");
                    }
                    ui.selectable_value(&mut app.selected_vmic_device, dev.name.clone(), label);
                }
            });
    });

    let has_virtual_cable = app.audio_output_devices.iter().any(|d| d.is_virtual_cable);
    if !has_virtual_cable {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "No virtual audio cable detected. Install VB-Audio Virtual Cable or VoiceMeeter for microphone routing.",
            )
            .color(COLOR_STATUS_AMBER)
            .small(),
        );
    }
}
