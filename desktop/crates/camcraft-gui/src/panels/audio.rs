use eframe::egui;

use crate::CamCraftApp;
use crate::theme::{self, COLOR_TEXT_SECONDARY, COLOR_WARNING};

const OPUS: &str = "opus";
const PCM: &str = "pcm_s16le";

pub(super) fn render_audio_tab(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    theme::section_title(ui, "Microphone");
    let mut changed = theme::toggle_row(ui, "Use the phone's microphone", &mut app.audio_enabled);
    ui.add_enabled_ui(app.audio_enabled, |ui| {
        changed |= theme::toggle_row(ui, "Mute", &mut app.audio_muted);
    });
    ui.add_space(4.0);
    theme::render_led_vu_meter(
        ui,
        app.smoothed_level_norm,
        app.peak_hold_norm,
        app.audio_level.rms_db,
        app.is_connected() && app.audio_enabled,
        app.audio_muted,
        app.audio_level.clipping,
    );

    if let Some(err) = &app.vmic_error {
        let warning = format!("The virtual microphone does not work: {err}");
        theme::caption(ui, &warning, COLOR_WARNING);
    } else {
        let hint = if cfg!(target_os = "windows") {
            "In your call app, choose \"CABLE Output\" as the microphone."
        } else {
            "In your call app, choose \"CamCraft Virtual Mic\" as the microphone."
        };
        theme::caption(ui, hint, COLOR_TEXT_SECONDARY).on_hover_text(&app.vmic_name);
    }

    super::section_divider(ui);
    theme::section_title(ui, "Quality");
    ui.add_enabled_ui(app.audio_enabled, |ui| {
        let channels = [(1, "Mono".to_owned()), (2, "Stereo".to_owned())];
        let current = if app.audio_channels == 2 {
            "Stereo"
        } else {
            "Mono"
        };
        changed |= theme::select_row(ui, "Channels", current, &mut app.audio_channels, &channels);

        let mut opus = app.audio_codec.eq_ignore_ascii_case(OPUS);
        let formats = [
            (false, "Uncompressed".to_owned()),
            (true, "Opus".to_owned()),
        ];
        let current = if opus { "Opus" } else { "Uncompressed" };
        if theme::select_row(ui, "Format", current, &mut opus, &formats) {
            app.audio_codec = if opus { OPUS } else { PCM }.to_owned();
            changed = true;
        }
        if opus {
            let rates = [64, 96, 128, 192].map(|kbps| (kbps, format!("{kbps} kbps")));
            let current = format!("{} kbps", app.audio_bitrate_kbps);
            changed |=
                theme::select_row(ui, "Bitrate", &current, &mut app.audio_bitrate_kbps, &rates);
        }
    });

    if changed {
        app.send_audio_state();
    }
}
