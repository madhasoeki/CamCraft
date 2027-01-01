use eframe::egui::{self, Pos2, RichText, Stroke, Vec2};

use crate::session::{ConnectionMode, GuiCommand, UsbTransportMode};
use crate::theme::{
    self, ButtonKind, COLOR_DANGER, COLOR_DIVIDER, COLOR_LIVE, COLOR_PANEL, COLOR_TEXT,
    COLOR_TEXT_SECONDARY, StudioIcon,
};
use crate::{CamCraftApp, ConnectionStatus};

const COLUMN_WIDTH: f32 = 480.0;

/// Shows the ways to connect a phone.
pub(crate) fn render_connect_screen(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    theme::centered_column(ui, "connect_screen", COLUMN_WIDTH, true, |ui| {
        theme::icon_widget(ui, 96.0, StudioIcon::BrandMark, COLOR_TEXT);
        ui.add_space(16.0);
        theme::screen_title(
            ui,
            "Connect your phone",
            "Open CamCraft on your phone and tap Start.",
        );
        ui.add_space(16.0);

        let usb_hint = match app.usb_transport {
            UsbTransportMode::DirectAoa => "Fastest. Tap Allow on the phone.",
            UsbTransportMode::LegacyAdb => "Fastest. Needs USB debugging on the phone.",
        };
        if device_row(
            ui,
            StudioIcon::Usb,
            "USB cable",
            usb_hint,
            ButtonKind::Primary,
        ) {
            app.connect_usb();
        }
        if cfg!(target_os = "linux") {
            render_usb_access(app, ui);
        }

        let mut chosen = None;
        for device in &app.discovered_devices {
            divider(ui);
            let endpoint = device.endpoint();
            if device_row(
                ui,
                StudioIcon::Wifi,
                &device.device_name,
                &format!("Wi-Fi, {}", device.ip),
                ButtonKind::Secondary,
            ) {
                chosen = Some(endpoint);
            }
        }
        divider(ui);
        render_wifi_footer(app, ui, &mut chosen);
        if let Some(endpoint) = chosen {
            app.connect_wifi(endpoint);
        }
    });
}

/// Shows one way to connect. Returns true when its Connect button was clicked.
fn device_row(
    ui: &mut egui::Ui,
    icon: StudioIcon,
    name: &str,
    hint: &str,
    kind: ButtonKind,
) -> bool {
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        theme::icon_widget(ui, 18.0, icon, COLOR_TEXT);
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = theme::button(ui, "Connect", kind);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(7.0);
                let name = ui.add(egui::Label::new(theme::strong(name, 13.0)).truncate());
                ui.label(RichText::new(hint).color(COLOR_TEXT_SECONDARY));
                button.labelled_by(name.id).clicked()
            })
            .inner
        })
        .inner
    })
    .inner
}

fn divider(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, COLOR_DIVIDER),
    );
}

fn render_wifi_footer(app: &mut CamCraftApp, ui: &mut egui::Ui, chosen: &mut Option<String>) {
    if !app.show_address_entry {
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui.label(
                RichText::new("Looking for phones on this Wi-Fi...").color(COLOR_TEXT_SECONDARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, "Enter address", ButtonKind::Quiet).clicked() {
                    app.show_address_entry = true;
                    app.focus_address_entry = true;
                }
                if theme::button(ui, "Search again", ButtonKind::Quiet).clicked() {
                    app.session.send(GuiCommand::RefreshWifiDiscovery);
                }
            });
        });
        return;
    }

    ui.label("Address shown on the phone");
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let clicked = ui
                .add_enabled_ui(!app.wifi_endpoint.trim().is_empty(), |ui| {
                    theme::button(ui, "Connect", ButtonKind::Secondary).clicked()
                })
                .inner;
            if theme::button(ui, "Cancel", ButtonKind::Quiet).clicked() {
                app.show_address_entry = false;
            }
            let edit = ui.add(
                egui::TextEdit::singleline(&mut app.wifi_endpoint)
                    .hint_text("192.168.1.12:9876")
                    .margin(egui::Margin::symmetric(10, 8))
                    .desired_width(ui.available_width()),
            );
            if std::mem::take(&mut app.focus_address_entry) {
                edit.request_focus();
            }
            let entered = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            // Read after the field, which may have changed in this frame.
            let address = app.wifi_endpoint.trim();
            if (clicked || entered) && !address.is_empty() {
                *chosen = Some(address.to_owned());
            }
        });
    });
}

/// Offers to install the udev rules when Linux does not let CamCraft open the phone.
fn render_usb_access(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    let needs_access = app.should_show_grant_usb_access();
    if !needs_access && app.udev_install_feedback.is_none() {
        return;
    }
    ui.horizontal(|ui| {
        ui.add_space(34.0);
        ui.vertical(|ui| {
            if needs_access {
                theme::caption(
                    ui,
                    "Linux needs your permission once before CamCraft can use the USB cable.",
                    COLOR_TEXT_SECONDARY,
                );
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!app.installing_udev_rules, |ui| {
                        if theme::button(ui, "Allow USB access", ButtonKind::Secondary).clicked() {
                            app.install_usb_udev_rules();
                        }
                    });
                    if app.installing_udev_rules {
                        ui.spinner();
                    }
                });
            }
            render_feedback(ui, app.udev_install_feedback.as_ref());
        });
    });
    ui.add_space(8.0);
}

/// Shows whether a one-time setup step worked.
pub(super) fn render_feedback(ui: &mut egui::Ui, feedback: Option<&(bool, String)>) {
    if let Some((ok, message)) = feedback {
        theme::caption(ui, message, if *ok { COLOR_LIVE } else { COLOR_DANGER });
    }
}

/// Shows what the app is waiting for until the phone answers.
pub(crate) fn render_waiting_screen(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    let phone = app.phone_name().to_owned();
    theme::centered_column(ui, "waiting_screen", COLUMN_WIDTH, true, |ui| {
        if let Some(code) = &app.pairing_code {
            theme::screen_title(
                ui,
                "Approve this PC on your phone",
                &format!("Tap Allow if {phone} shows the same code."),
            );
            ui.add_space(8.0);
            render_code(ui, code);
            ui.add_space(8.0);
        } else {
            let hint = match app.status {
                ConnectionStatus::Reconnecting { attempt, .. } => app.reconnect_hint(attempt),
                ConnectionStatus::Connecting(ConnectionMode::UsbAoa)
                | ConnectionStatus::Connected(ConnectionMode::UsbAoa) => {
                    "If the phone asks about the USB accessory, choose CamCraft and confirm."
                        .to_owned()
                }
                _ => "Keep CamCraft open on the phone.".to_owned(),
            };
            theme::screen_title(ui, &format!("Connecting to {phone}"), &hint);
            ui.add_space(8.0);
        }

        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            if app.pairing_code.is_some() {
                ui.label(
                    RichText::new("Codes differ? Tap Deny on the phone.")
                        .color(COLOR_TEXT_SECONDARY),
                );
            } else {
                ui.add(egui::Spinner::new().color(COLOR_TEXT_SECONDARY));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::button(ui, "Cancel", ButtonKind::Secondary).clicked() {
                    app.session.send(GuiCommand::Disconnect);
                }
            });
        });
    });
}

fn render_code(ui: &mut egui::Ui, code: &str) {
    let size = Vec2::new(ui.available_width(), 120.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, code));
    ui.painter().rect_filled(rect, 12.0, COLOR_PANEL);

    let digits: Vec<_> = code
        .chars()
        .map(|digit| theme::strong(digit, 48.0))
        .map(|text| {
            egui::WidgetText::from(text).into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Heading,
            )
        })
        .collect();
    let step = 40.0;
    let mut x = rect.center().x - step * (digits.len() as f32 - 1.0) * 0.5;
    for galley in digits {
        let pos = Pos2::new(x, rect.center().y) - galley.size() * 0.5;
        ui.painter().galley(pos, galley, COLOR_TEXT);
        x += step;
    }
}
