use camcraft_core::latency::LatencyBreakdown;
use eframe::egui::{self, Color32, RichText};

use crate::session::ConnectionMode;
use crate::theme::{self, COLOR_DANGER, COLOR_TEXT, COLOR_TEXT_SECONDARY, COLOR_WARNING};
use crate::{CamCraftApp, ConnectionStatus};

use super::resolution_name;

/// Shows the connection state, and the live numbers while the phone is connected.
pub(crate) fn render_status_bar(app: &CamCraftApp, ui: &mut egui::Ui) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 20.0;
        let connected = app.is_connected() && app.device_name.is_some();
        if connected {
            render_stream_numbers(app, ui);
        } else {
            item(ui, &idle_text(app), COLOR_TEXT_SECONDARY);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if connected {
                let (mic, color) = microphone_text(app);
                item(ui, mic, color);
                let (camera, color) = virtual_camera_text(app);
                item(ui, camera, color).on_hover_text(app.vcam_status_target_label());
            } else {
                let version = concat!("CamCraft ", env!("CARGO_PKG_VERSION"));
                item(ui, version, COLOR_TEXT_SECONDARY);
            }
        });
    });
}

fn item(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    ui.label(RichText::new(text).color(color).small())
}

/// Shows a changing number in a slot as wide as `widest`, so that nothing next to it moves.
fn number(ui: &mut egui::Ui, text: String, widest: &str, color: Color32) -> egui::Response {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let slot = ui
        .painter()
        .layout_no_wrap(widest.to_owned(), font, color)
        .size();
    ui.allocate_ui_with_layout(
        slot,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(slot.x);
            item(ui, &text, color)
        },
    )
    .inner
}

fn idle_text(app: &CamCraftApp) -> String {
    let phone = app.phone_name();
    match app.status {
        ConnectionStatus::Disconnected => "Not connected".to_owned(),
        ConnectionStatus::Connecting(mode) | ConnectionStatus::Connected(mode) => {
            format!("Connecting to {phone} {}", mode.phrase())
        }
        ConnectionStatus::Reconnecting { mode, .. } => {
            format!("Reconnecting to {phone} {}", mode.phrase())
        }
    }
}

fn render_stream_numbers(app: &CamCraftApp, ui: &mut egui::Ui) {
    let (w, h) = app.stream_size();
    let size = resolution_name(w, h);
    number(
        ui,
        format!("{size} at {:.0} fps", app.stats.fps),
        &format!("{size} at 000 fps"),
        COLOR_TEXT,
    );
    number(
        ui,
        format!("{:.1} Mbps", app.stats.bitrate_mbps),
        "00.0 Mbps",
        COLOR_TEXT,
    );

    if let Some(latency) = &app.stats.latency {
        let wifi = app.status == ConnectionStatus::Connected(ConnectionMode::Wifi);
        let target_ms = theme::latency_target_ms(wifi);
        // Without the camera's share there is nothing to compare with the target.
        let color = latency.added_ms().map_or(COLOR_TEXT, |added_ms| {
            theme::added_latency_color(added_ms, target_ms)
        });
        number(
            ui,
            format!("Latency {:.0} ms", latency.total_ms),
            "Latency 000 ms",
            color,
        )
        .on_hover_text(
            RichText::new(latency_details(latency, app.stats.rtt_ms, target_ms)).monospace(),
        );
    } else {
        number(
            ui,
            format!("Round trip {:.0} ms", app.stats.rtt_ms),
            "Round trip 000 ms",
            COLOR_TEXT_SECONDARY,
        )
        .on_hover_text(format!(
            "Time for a message to the phone and back. Decoding takes {:.1} ms.",
            app.decode_time_ms
        ));
    }
}

fn virtual_camera_text(app: &CamCraftApp) -> (&'static str, Color32) {
    if app.vcam_active && app.vcam_standby {
        ("Virtual camera on standby", COLOR_WARNING)
    } else if app.vcam_active {
        ("Virtual camera on", COLOR_TEXT_SECONDARY)
    } else {
        ("Virtual camera off", COLOR_WARNING)
    }
}

fn microphone_text(app: &CamCraftApp) -> (&'static str, Color32) {
    if !app.audio_enabled || !app.vmic_active {
        ("Microphone off", COLOR_TEXT_SECONDARY)
    } else if app.audio_muted {
        ("Microphone muted", COLOR_DANGER)
    } else {
        ("Microphone on", COLOR_TEXT_SECONDARY)
    }
}

/// Explains the total latency stage by stage.
fn latency_details(latency: &LatencyBreakdown, rtt_ms: f64, target_ms: f64) -> String {
    let ms = |value: Option<f64>| value.map_or("unknown".to_owned(), |v| format!("{v:.1} ms"));
    let phone = latency.phone;
    let camera = match phone {
        Some(phone) if phone.camera_ms.is_none() => {
            format!("Camera and encoding  {:.1} ms", phone.encode_ms)
        }
        _ => format!(
            "Camera               {}\nEncoding             {}",
            ms(phone.and_then(|p| p.camera_ms)),
            ms(phone.map(|p| p.encode_ms)),
        ),
    };
    let added = match latency.added_ms() {
        Some(added) => format!("{added:.1} ms (target {target_ms:.0} ms)"),
        None => "unknown".to_owned(),
    };
    format!(
        "{camera}\n\
         Sending from phone   {}\n\
         Network              {}\n\
         Decoding             {:.1} ms\n\
         Virtual camera       {:.1} ms\n\
         Total without camera {added}\n\n\
         Slowest frame        {:.1} ms\n\
         Round trip (RTT)     {rtt_ms:.1} ms\n\n\
         Accurate to ±{:.1} ms. Does not include the app that shows the camera or your monitor.",
        ms(phone.map(|p| p.send_ms)),
        ms(phone.map(|p| p.network_ms)),
        latency.decode_ms,
        latency.output_ms,
        latency.max_total_ms,
        latency.clock_error_ms,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use camcraft_core::latency::PhoneStages;

    fn details(phone: Option<PhoneStages>) -> String {
        let latency = LatencyBreakdown {
            phone,
            decode_ms: 4.0,
            output_ms: 0.5,
            total_ms: 97.0,
            max_total_ms: 130.0,
            clock_error_ms: 1.4,
        };
        latency_details(&latency, 3.0, 35.0)
    }

    #[test]
    fn latency_details_compare_with_the_target_only_if_the_camera_time_is_known() {
        let mut phone = PhoneStages {
            camera_ms: Some(58.0),
            encode_ms: 29.0,
            send_ms: 1.0,
            network_ms: 4.5,
        };
        let known = details(Some(phone));
        assert!(known.contains("Camera               58.0 ms\nEncoding             29.0 ms"));
        assert!(known.contains("Total without camera 39.0 ms (target 35 ms)"));

        phone.camera_ms = None;
        phone.encode_ms = 87.0;
        let no_camera = details(Some(phone));
        assert!(no_camera.starts_with("Camera and encoding  87.0 ms\n"));
        assert!(no_camera.contains("Total without camera unknown\n"));

        let no_phone = details(None);
        assert!(no_phone.contains("Network              unknown\n"));
        assert!(no_phone.contains("Decoding             4.0 ms\n"));
        assert!(!no_phone.contains("target"));
    }
}
