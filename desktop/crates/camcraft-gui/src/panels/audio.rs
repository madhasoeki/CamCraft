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
            theme::section_title(ui, "PipeWire Virtual Microphone");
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
                theme::field_label(ui, "PipeWire Source");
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
                "Tip: Select \"CamCraft Virtual Mic\" as input in Discord, Vesktop, OBS, or Google Meet.",
            );
        });
}
