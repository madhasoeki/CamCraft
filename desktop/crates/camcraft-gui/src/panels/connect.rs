use camcraft_core::vcam::VcamBackendMode;
use eframe::egui::{self, Stroke, Vec2};

use crate::CamCraftApp;
#[cfg(target_os = "linux")]
use crate::session::UsbTransportMode;
use crate::session::{GuiCommand, PerformanceProfile, UpdateUiState};
use crate::theme::{
    self, COLOR_ACCENT_BLUE, COLOR_BG_STAGE, COLOR_BORDER_SUBTLE, COLOR_STATUS_AMBER,
    COLOR_STATUS_EMERALD, COLOR_STATUS_ROSE, COLOR_SURFACE_ELEVATED, COLOR_TEXT_MUTED,
    COLOR_TEXT_PRIMARY, COLOR_TEXT_SECONDARY, StudioIcon,
};

fn render_pairing_code(ui: &mut egui::Ui, code: &str) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        theme::section_title(ui, "Approve This PC on Your Phone");
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(code)
                    .color(COLOR_TEXT_PRIMARY)
                    .monospace()
                    .strong()
                    .size(36.0),
            );
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                "Tap Allow only if the phone shows the same code. If the codes differ, tap Deny.",
            )
            .color(COLOR_TEXT_SECONDARY),
        );
    });
    ui.add_space(10.0);
}

pub(super) fn render_connect_tab(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    if let Some(code) = app.pairing_code.as_deref() {
        render_pairing_code(ui, code);
    }

    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        theme::section_title(ui, "Device Connection");
        ui.add_space(8.0);

        ui.add_enabled_ui(!app.is_busy(), |ui| {
            #[cfg(target_os = "linux")]
            {
                theme::field_label(ui, "USB Transport");
                theme::segmented_tab_proportional(
                    ui,
                    &mut app.usb_transport,
                    &[
                        (
                            UsbTransportMode::DirectAoa,
                            UsbTransportMode::DirectAoa.label(),
                        ),
                        (
                            UsbTransportMode::LegacyAdb,
                            UsbTransportMode::LegacyAdb.label(),
                        ),
                    ],
                );
                ui.add_space(8.0);

                let (usb_label, usb_tooltip) = match app.usb_transport {
                    UsbTransportMode::DirectAoa => (
                        "Connect via USB (Plug & Play)",
                        "Connects directly over USB AOA (no Developer Options or USB Debugging needed)",
                    ),
                    UsbTransportMode::LegacyAdb => (
                        "Connect via USB (ADB)",
                        "Runs adb forward tcp:9876 tcp:9876 and connects",
                    ),
                };
                let usb_resp = theme::icon_action_button(
                    ui,
                    StudioIcon::Usb,
                    usb_label,
                    COLOR_ACCENT_BLUE,
                    COLOR_TEXT_PRIMARY,
                    Vec2::new(ui.available_width(), 32.0),
                )
                .on_hover_text(usb_tooltip);
                if usb_resp.clicked() {
                    app.connect_usb();
                }
            }

            #[cfg(target_os = "windows")]
            {
                theme::field_label(ui, "USB Transport (ADB Tunnel)");
                let usb_resp = theme::icon_action_button(
                    ui,
                    StudioIcon::Usb,
                    "Connect USB (ADB)",
                    COLOR_ACCENT_BLUE,
                    COLOR_TEXT_PRIMARY,
                    Vec2::new(ui.available_width(), 32.0),
                )
                .on_hover_text(
                    "Runs adb forward tcp:9876 tcp:9876 and connects (enable USB Debugging on Android)",
                );
                if usb_resp.clicked() {
                    app.connect_usb();
                }
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("Enable USB Debugging on Android when connecting via USB.")
                        .color(COLOR_TEXT_MUTED)
                        .small(),
                );
            }
        });

        #[cfg(target_os = "linux")]
        render_usb_access_callout(app, ui);

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            theme::icon_widget(ui, 13.0, StudioIcon::Wifi, COLOR_TEXT_MUTED);
            theme::field_label(ui, "Wi-Fi Discovered Devices (mDNS)");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if theme::icon_action_button(
                    ui,
                    StudioIcon::Refresh,
                    "Refresh",
                    COLOR_SURFACE_ELEVATED,
                    COLOR_TEXT_PRIMARY,
                    Vec2::new(78.0, 24.0),
                )
                .on_hover_text("Send mDNS _camcraft._tcp scan query")
                .clicked()
                {
                    app.session.send(GuiCommand::RefreshWifiDiscovery);
                }
            });
        });
        ui.add_space(4.0);

        let mut connect_discovered_endpoint: Option<String> = None;
        egui::Frame::new()
            .fill(COLOR_BG_STAGE)
            .stroke(Stroke::new(1.0, COLOR_BORDER_SUBTLE))
            .corner_radius(6.0)
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if app.discovered_devices.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "No phone detected yet.\nTap 'Start Server' on CamCraft Android (same Wi-Fi).",
                        )
                        .color(COLOR_TEXT_MUTED)
                        .small(),
                    );
                } else {
                    for (idx, device) in app.discovered_devices.iter().enumerate() {
                        let endpoint = device.endpoint();
                        egui::Frame::new()
                            .fill(COLOR_SURFACE_ELEVATED)
                            .stroke(Stroke::new(1.0, COLOR_BORDER_SUBTLE))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (rect, _) = ui.allocate_exact_size(
                                        Vec2::splat(8.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        rect.center(),
                                        3.5,
                                        COLOR_STATUS_EMERALD,
                                    );

                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new(&device.device_name)
                                                .color(COLOR_TEXT_PRIMARY)
                                                .strong(),
                                        );
                                        ui.label(
                                            egui::RichText::new(&endpoint)
                                                .color(COLOR_TEXT_MUTED)
                                                .monospace()
                                                .small(),
                                        );
                                    });

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let connect_btn = egui::Button::new(
                                                egui::RichText::new("Connect")
                                                    .color(COLOR_TEXT_PRIMARY),
                                            )
                                            .fill(COLOR_ACCENT_BLUE);
                                            if ui
                                                .add_enabled(!app.is_busy(), connect_btn)
                                                .clicked()
                                            {
                                                connect_discovered_endpoint =
                                                    Some(endpoint.clone());
                                            }
                                        },
                                    );
                                });
                            });
                        if idx + 1 < app.discovered_devices.len() {
                            ui.add_space(4.0);
                        }
                    }
                }
            });

        if let Some(endpoint) = connect_discovered_endpoint {
            app.connect_wifi(endpoint);
        }

        ui.add_space(10.0);
        theme::field_label(ui, "Manual Phone IP:Port or Pairing URI (Enter to connect)");
        let can_connect_wifi = !app.is_busy() && !app.wifi_endpoint.trim().is_empty();
        let mut submit_manual_wifi = false;
        ui.add_enabled_ui(!app.is_busy(), |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled_ui(can_connect_wifi, |ui| {
                        theme::icon_action_button(
                            ui,
                            StudioIcon::Wifi,
                            "Connect",
                            COLOR_SURFACE_ELEVATED,
                            COLOR_TEXT_PRIMARY,
                            Vec2::new(86.0, 28.0),
                        )
                    })
                    .inner
                    .clicked()
                {
                    submit_manual_wifi = true;
                }
                let edit_resp = ui.add(
                    egui::TextEdit::singleline(&mut app.wifi_endpoint)
                        .hint_text("e.g. 192.168.1.7:9876 or camcraft://...")
                        .desired_width(ui.available_width()),
                );
                if edit_resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && can_connect_wifi
                {
                    submit_manual_wifi = true;
                }
            });
        });

        if submit_manual_wifi {
            let endpoint = app.wifi_endpoint.clone();
            app.connect_wifi(endpoint);
        }

        ui.add_space(10.0);
        ui.add_enabled_ui(app.is_busy(), |ui| {
            let disconnect_label = if app.is_reconnecting() {
                "Cancel Reconnect"
            } else {
                "Disconnect"
            };
            let disconnect_btn = egui::Button::new(
                egui::RichText::new(disconnect_label)
                    .color(COLOR_TEXT_PRIMARY)
                    .strong(),
            )
            .fill(if app.is_busy() {
                COLOR_STATUS_ROSE
            } else {
                COLOR_SURFACE_ELEVATED
            });
            if ui
                .add_sized([ui.available_width(), 30.0], disconnect_btn)
                .clicked()
            {
                app.session.send(GuiCommand::Disconnect);
            }
        });
    });

    ui.add_space(10.0);
    render_vcam_section(app, ui);

    ui.add_space(10.0);
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            theme::icon_widget(ui, 14.0, StudioIcon::Bolt, COLOR_ACCENT_BLUE);
            theme::section_title(ui, "Laptop Performance Profile");
        });
        ui.add_space(6.0);

        let mut profile = app.perf_profile;
        if theme::segmented_tab(
            ui,
            &mut profile,
            &[
                (PerformanceProfile::Eco, "Eco"),
                (PerformanceProfile::Balanced, "Balanced"),
                (PerformanceProfile::Crisp, "Crisp"),
            ],
        ) {
            app.set_performance_profile(profile);
        }
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(app.perf_profile.description())
                .color(COLOR_TEXT_MUTED)
                .small(),
        );
        ui.add_space(8.0);

        let mut pause_preview = !app.preview_enabled;
        if ui
            .checkbox(
                &mut pause_preview,
                "Pause Preview (OBS / Lowest CPU Latency) [P]",
            )
            .changed()
        {
            app.set_preview_enabled(!pause_preview);
        }
    });

    ui.add_space(10.0);
    render_updates_card(app, ui);
}

#[cfg(target_os = "linux")]
fn render_usb_access_callout(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    let show_callout = app.should_show_grant_usb_access() || app.udev_install_feedback.is_some();
    if !show_callout {
        return;
    }

    ui.add_space(8.0);
    let border_color = if app.usb_permission_denied {
        COLOR_STATUS_ROSE.gamma_multiply(0.6)
    } else if !app.udev_rules_installed {
        COLOR_STATUS_AMBER.gamma_multiply(0.55)
    } else {
        COLOR_STATUS_EMERALD.gamma_multiply(0.5)
    };

    egui::Frame::new()
        .fill(COLOR_BG_STAGE)
        .stroke(Stroke::new(1.0, border_color))
        .corner_radius(6.0)
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if app.should_show_grant_usb_access() {
                let prompt = if app.usb_permission_denied {
                    "USB access was denied by the OS. Grant udev permissions once for Plug & Play USB."
                } else {
                    "USB udev rules are not installed (e.g. AppImage). Grant access once for Plug & Play USB."
                };
                ui.label(
                    egui::RichText::new(prompt)
                        .color(if app.usb_permission_denied {
                            COLOR_STATUS_ROSE
                        } else {
                            COLOR_STATUS_AMBER
                        })
                        .small(),
                );
                ui.add_space(6.0);

                ui.add_enabled_ui(!app.installing_udev_rules, |ui| {
                    let btn_label = if app.installing_udev_rules {
                        "Granting USB Access..."
                    } else {
                        "Grant USB Access"
                    };
                    if theme::icon_action_button(
                        ui,
                        StudioIcon::Usb,
                        btn_label,
                        COLOR_SURFACE_ELEVATED,
                        COLOR_TEXT_PRIMARY,
                        Vec2::new(ui.available_width(), 28.0),
                    )
                    .on_hover_text("Installs 70-camcraft-aoa.rules via Polkit (pkexec)")
                    .clicked()
                    {
                        app.install_usb_udev_rules();
                    }
                });
            }

            if let Some((ok, ref msg)) = app.udev_install_feedback {
                if app.should_show_grant_usb_access() {
                    ui.add_space(4.0);
                }
                ui.label(
                    egui::RichText::new(msg)
                        .color(if ok {
                            COLOR_STATUS_EMERALD
                        } else {
                            COLOR_STATUS_ROSE
                        })
                        .small(),
                );
            }
        });
}

fn render_vcam_section(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        theme::section_title(ui, "Virtual Camera & Resilience");
        ui.add_space(6.0);

        #[cfg(target_os = "linux")]
        {
            theme::field_label(ui, "Virtual Camera Backend");
            ui.add_enabled_ui(!app.is_busy(), |ui| {
                theme::segmented_tab_proportional(
                    ui,
                    &mut app.vcam_backend,
                    &[
                        (VcamBackendMode::Auto, "Auto (PipeWire)"),
                        (VcamBackendMode::PipeWire, "PipeWire"),
                        (VcamBackendMode::V4l2, "Legacy V4L2"),
                    ],
                );
            });
            ui.add_space(4.0);

            let hint_text = match app.vcam_backend {
                VcamBackendMode::Auto if !app.pipewire_unavailable => {
                    "Zero-setup PipeWire virtual camera enabled (falls back to V4L2 if needed)."
                }
                VcamBackendMode::PipeWire if !app.pipewire_unavailable => {
                    "Uses native PipeWire Video/Source sink (no kernel module needed)."
                }
                VcamBackendMode::Auto | VcamBackendMode::PipeWire => {
                    "PipeWire virtual camera unavailable on this host — configure Legacy V4L2 below."
                }
                VcamBackendMode::V4l2 => "Uses legacy v4l2loopback kernel device (/dev/video*).",
                VcamBackendMode::DirectShow | VcamBackendMode::ObsVirtualCam => {
                    "Windows virtual camera backend selected."
                }
            };
            ui.label(
                egui::RichText::new(hint_text)
                    .color(
                        if app.pipewire_unavailable && app.vcam_backend != VcamBackendMode::V4l2 {
                            COLOR_STATUS_AMBER
                        } else {
                            COLOR_TEXT_MUTED
                        },
                    )
                    .small(),
            );

            if app.should_show_legacy_v4l2_controls() {
                ui.add_space(8.0);
                theme::field_label(ui, "V4L2 Loopback Device");
                ui.add_enabled_ui(!app.is_busy(), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.vcam_device)
                            .desired_width(f32::INFINITY),
                    );
                });
                ui.add_space(6.0);
                ui.add_enabled_ui(!app.is_busy() && !app.enabling_v4l2, |ui| {
                    let btn_label = if app.enabling_v4l2 {
                        "Enabling Legacy V4L2..."
                    } else {
                        "Enable Legacy V4L2 (Polkit)"
                    };
                    if theme::icon_action_button(
                        ui,
                        StudioIcon::Camera,
                        btn_label,
                        COLOR_SURFACE_ELEVATED,
                        COLOR_TEXT_PRIMARY,
                        Vec2::new(ui.available_width(), 28.0),
                    )
                    .on_hover_text("Runs pkexec modprobe v4l2loopback on /dev/video10")
                    .clicked()
                    {
                        app.enable_legacy_v4l2();
                    }
                });
                if let Some((ok, ref msg)) = app.v4l2_enable_feedback {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(msg)
                            .color(if ok {
                                COLOR_STATUS_EMERALD
                            } else {
                                COLOR_STATUS_ROSE
                            })
                            .small(),
                    );
                }
            }
        }

        #[cfg(target_os = "windows")]
        {
            theme::field_label(ui, "Virtual Camera Backend");
            ui.add_enabled_ui(!app.is_busy(), |ui| {
                theme::segmented_tab_proportional(
                    ui,
                    &mut app.vcam_backend,
                    &[
                        (VcamBackendMode::Auto, "Auto"),
                        (VcamBackendMode::DirectShow, "DirectShow"),
                        (VcamBackendMode::ObsVirtualCam, "OBS Virtual Cam"),
                    ],
                );
            });
            ui.add_space(4.0);

            let hint_text = match app.vcam_backend {
                VcamBackendMode::Auto => {
                    "Prefers standalone CamCraft DirectShow camera; falls back to OBS Virtual Camera."
                }
                VcamBackendMode::DirectShow => {
                    "Uses standalone CamCraft Virtual Camera COM filter (no OBS needed)."
                }
                VcamBackendMode::ObsVirtualCam => {
                    "Outputs to OBS Virtual Camera shared memory (requires OBS 30+ installed)."
                }
                _ => "Select Auto, DirectShow, or OBS Virtual Cam.",
            };
            ui.label(
                egui::RichText::new(hint_text)
                    .color(COLOR_TEXT_MUTED)
                    .small(),
            );

            ui.add_space(6.0);
            egui::Frame::new()
                .fill(COLOR_BG_STAGE)
                .stroke(Stroke::new(1.0, COLOR_BORDER_SUBTLE))
                .corner_radius(6.0)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        theme::field_label(ui, "CamCraft Virtual Camera");
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let (txt, dot) = if app.dshow_registered {
                                    ("Registered", COLOR_STATUS_EMERALD)
                                } else {
                                    ("Not Registered", COLOR_STATUS_AMBER)
                                };
                                theme::pill_badge_dot(
                                    ui,
                                    txt,
                                    dot,
                                    COLOR_TEXT_SECONDARY,
                                    COLOR_SURFACE_ELEVATED,
                                );
                            },
                        );
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        theme::field_label(ui, "OBS Virtual Camera");
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let (txt, dot) = if app.obs_vcam_installed {
                                    ("Installed", COLOR_STATUS_EMERALD)
                                } else {
                                    ("Not Found", COLOR_TEXT_MUTED)
                                };
                                theme::pill_badge_dot(
                                    ui,
                                    txt,
                                    dot,
                                    COLOR_TEXT_SECONDARY,
                                    COLOR_SURFACE_ELEVATED,
                                );
                            },
                        );
                    });
                });

            ui.add_space(6.0);
            ui.add_enabled_ui(!app.is_busy() && !app.registering_dshow, |ui| {
                let btn_label = if app.registering_dshow {
                    "Registering Virtual Camera..."
                } else if app.dshow_registered {
                    "Re-register CamCraft Virtual Camera (Admin)"
                } else {
                    "Register CamCraft Virtual Camera (Admin)"
                };
                if theme::icon_action_button(
                    ui,
                    StudioIcon::Camera,
                    btn_label,
                    if app.dshow_registered {
                        COLOR_SURFACE_ELEVATED
                    } else {
                        COLOR_ACCENT_BLUE
                    },
                    COLOR_TEXT_PRIMARY,
                    Vec2::new(ui.available_width(), 28.0),
                )
                .on_hover_text("Registers camcraft_vcam_dshow.dll via elevated regsvr32")
                .clicked()
                {
                    app.register_windows_vcam();
                }
            });
            if let Some((ok, ref msg)) = app.dshow_register_feedback {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(msg)
                        .color(if ok {
                            COLOR_STATUS_EMERALD
                        } else {
                            COLOR_STATUS_ROSE
                        })
                        .small(),
                );
            }
        }

        ui.add_space(6.0);
        ui.add_enabled_ui(!app.is_busy(), |ui| {
            ui.checkbox(&mut app.auto_reconnect, "Auto-Reconnect on Drop (2s)");
        });
    });
}

fn render_updates_card(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            theme::icon_widget(ui, 14.0, StudioIcon::Download, COLOR_ACCENT_BLUE);
            theme::section_title(ui, "App Version & Updates");
        });
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("CamCraft v{}", env!("CARGO_PKG_VERSION")))
                    .color(COLOR_TEXT_PRIMARY)
                    .monospace()
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (badge_text, badge_color) = match &app.update_state {
                    UpdateUiState::Checking => ("Checking...", COLOR_STATUS_AMBER),
                    UpdateUiState::UpToDate => ("Up to date", COLOR_STATUS_EMERALD),
                    UpdateUiState::Available(r) => {
                        return theme::pill_badge(
                            ui,
                            &format!("v{} available", r.version),
                            COLOR_ACCENT_BLUE,
                            COLOR_ACCENT_BLUE.gamma_multiply(0.16),
                        );
                    }
                    UpdateUiState::Downloading { .. } | UpdateUiState::Installing { .. } => {
                        ("Updating...", COLOR_ACCENT_BLUE)
                    }
                    UpdateUiState::RestartRequired { .. } => {
                        ("Restart ready", COLOR_STATUS_EMERALD)
                    }
                    UpdateUiState::PackageDownloaded { .. } => {
                        ("Package ready", COLOR_STATUS_EMERALD)
                    }
                    UpdateUiState::Failed { .. } => ("Check failed", COLOR_STATUS_ROSE),
                    UpdateUiState::Idle => ("Ready", COLOR_TEXT_MUTED),
                };
                theme::pill_badge(
                    ui,
                    badge_text,
                    badge_color,
                    badge_color.gamma_multiply(0.14),
                )
            });
        });

        if let UpdateUiState::PackageDownloaded {
            version,
            path,
            install_command,
        } = &app.update_state
        {
            ui.add_space(6.0);
            let cmd = install_command.clone();
            egui::Frame::new()
                .fill(COLOR_BG_STAGE)
                .stroke(Stroke::new(1.0, COLOR_STATUS_EMERALD.gamma_multiply(0.45)))
                .corner_radius(6.0)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        egui::RichText::new(format!(
                            "Downloaded v{version} package to {}:",
                            path.display()
                        ))
                        .color(COLOR_TEXT_SECONDARY)
                        .small(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(&cmd)
                            .color(COLOR_TEXT_PRIMARY)
                            .monospace()
                            .small(),
                    );
                    ui.add_space(4.0);
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("Copy Install Command")
                                    .color(COLOR_TEXT_PRIMARY)
                                    .small(),
                            )
                            .fill(COLOR_SURFACE_ELEVATED),
                        )
                        .clicked()
                    {
                        ui.ctx().copy_text(cmd);
                    }
                });
        }

        ui.add_space(8.0);
        let check_busy = matches!(
            app.update_state,
            UpdateUiState::Checking
                | UpdateUiState::Downloading { .. }
                | UpdateUiState::Installing { .. }
        );
        ui.add_enabled_ui(!check_busy, |ui| {
            if theme::icon_action_button(
                ui,
                StudioIcon::Refresh,
                "Check for Updates",
                COLOR_SURFACE_ELEVATED,
                COLOR_TEXT_PRIMARY,
                Vec2::new(ui.available_width(), 28.0),
            )
            .on_hover_text("Check GitHub Releases for a newer CamCraft version")
            .clicked()
            {
                app.update_banner_dismissed = false;
                app.session
                    .send(GuiCommand::CheckForUpdates { silent: false });
            }
        });
    });
}
