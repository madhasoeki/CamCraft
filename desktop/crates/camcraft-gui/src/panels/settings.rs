use camcraft_core::vcam::VcamBackendMode;
use eframe::egui::{self, RichText};

use crate::CamCraftApp;
use crate::session::{GuiCommand, PerformanceProfile, UpdateUiState, UsbTransportMode};
use crate::theme::{self, ButtonKind, COLOR_TEXT_SECONDARY, COLOR_WARNING};

use super::connect::render_feedback;

/// Shows the settings that are not needed while filming.
pub(crate) fn render_settings_screen(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    theme::centered_column(ui, "settings_screen", 560.0, false, |ui| {
        if app.is_busy() {
            theme::caption(
                ui,
                "Disconnect the phone to change the connection, camera and microphone settings.",
                COLOR_TEXT_SECONDARY,
            );
            ui.add_space(8.0);
        }
        ui.add_enabled_ui(!app.is_busy(), |ui| {
            section(ui, "Connection", |ui| render_connection(app, ui));
            section(ui, "Virtual camera", |ui| {
                if cfg!(target_os = "windows") {
                    render_windows_camera(app, ui);
                } else {
                    render_linux_camera(app, ui);
                }
            });
            if cfg!(target_os = "windows") {
                section(ui, "Virtual microphone", |ui| render_windows_mic(app, ui));
            }
        });
        section(ui, "Preview", |ui| render_preview_quality(app, ui));
        section(ui, "Updates", |ui| render_updates(app, ui));
        section(ui, "Keyboard shortcuts", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (key, action) in [
                    ("M", "mute"),
                    ("P", "pause preview"),
                    ("H", "mirror"),
                    ("R", "rotate"),
                ] {
                    ui.label(theme::strong(key, 13.0));
                    ui.label(RichText::new(action).color(COLOR_TEXT_SECONDARY));
                    ui.add_space(12.0);
                }
            });
        });
        section(ui, "Licenses", render_font_license);
    });
}

/// Shows the license from inside the app. Older versions of the updater only install the programs
/// and leave out the license file next to them.
fn render_font_license(ui: &mut egui::Ui) {
    const LICENSE: &str = include_str!("../../assets/fonts/OFL-Inter.txt");
    let id = egui::Id::unique("show_font_license");
    let mut show = ui.data(|data| data.get_temp(id).unwrap_or(false));
    let action = if show { "Hide" } else { "Show" };
    if action_row(ui, "Inter font, SIL Open Font License 1.1", action, false) {
        show = !show;
        ui.data_mut(|data| data.insert_temp(id, show));
    }
    if show {
        theme::caption(ui, LICENSE, COLOR_TEXT_SECONDARY);
    }
}

fn section(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    theme::section_title(ui, title);
    add_contents(ui);
    ui.add_space(24.0);
}

fn render_connection(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    if cfg!(target_os = "linux") {
        let modes = [UsbTransportMode::DirectAoa, UsbTransportMode::LegacyAdb]
            .map(|mode| (mode, mode.label().to_owned()));
        let current = app.usb_transport.label();
        theme::select_row(ui, "USB mode", current, &mut app.usb_transport, &modes);
    }
    theme::toggle_row(ui, "Reconnect automatically", &mut app.auto_reconnect);
}

fn backend_label(mode: VcamBackendMode) -> &'static str {
    match mode {
        VcamBackendMode::Auto => "Automatic",
        VcamBackendMode::PipeWire => "PipeWire",
        VcamBackendMode::V4l2 => "V4L2",
        VcamBackendMode::DirectShow => "CamCraft",
        VcamBackendMode::ObsVirtualCam => "OBS",
    }
}

fn render_backend_select(app: &mut CamCraftApp, ui: &mut egui::Ui, modes: [VcamBackendMode; 3]) {
    let options = modes.map(|mode| (mode, backend_label(mode).to_owned()));
    let current = backend_label(app.vcam_backend);
    theme::select_row(ui, "Output", current, &mut app.vcam_backend, &options);
}

fn render_linux_camera(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    render_backend_select(
        app,
        ui,
        [
            VcamBackendMode::Auto,
            VcamBackendMode::PipeWire,
            VcamBackendMode::V4l2,
        ],
    );
    if app.pipewire_unavailable && app.vcam_backend != VcamBackendMode::V4l2 {
        theme::caption(
            ui,
            "PipeWire is not available on this PC. Set up V4L2 below.",
            COLOR_WARNING,
        );
    }
    if !app.should_show_legacy_v4l2_controls() {
        return;
    }

    theme::control_row(ui, "V4L2 device", |ui| {
        ui.add(
            egui::TextEdit::singleline(&mut app.vcam_device)
                .margin(egui::Margin::symmetric(10, 7))
                .desired_width(132.0),
        )
    });
    let enabling = app.enabling_v4l2;
    if action_row(ui, "Load the V4L2 kernel module", "Set up", enabling) {
        app.enable_legacy_v4l2();
    }
    render_feedback(ui, app.v4l2_enable_feedback.as_ref());
}

fn render_windows_camera(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    render_backend_select(
        app,
        ui,
        [
            VcamBackendMode::Auto,
            VcamBackendMode::DirectShow,
            VcamBackendMode::ObsVirtualCam,
        ],
    );
    let (state, action) = if app.dshow_registered {
        ("CamCraft camera is installed", "Reinstall")
    } else {
        ("CamCraft camera is not installed", "Install")
    };
    if action_row(ui, state, action, app.registering_dshow) {
        app.register_windows_vcam();
    }
    render_feedback(ui, app.dshow_register_feedback.as_ref());
    if app.vcam_backend == VcamBackendMode::ObsVirtualCam && !app.obs_vcam_installed {
        theme::caption(
            ui,
            "OBS Virtual Camera was not found. Install OBS 30 or later.",
            COLOR_WARNING,
        );
    }
}

fn render_windows_mic(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    const AUTOMATIC: &str = "Automatic";
    let mut options = vec![(String::new(), AUTOMATIC.to_owned())];
    options.extend(app.audio_output_devices.iter().map(|device| {
        let mut label = device.name.clone();
        if device.is_virtual_cable {
            label.push_str(" (virtual cable)");
        } else if device.is_default {
            label.push_str(" (default)");
        }
        (device.name.clone(), label)
    }));
    let current = match app.selected_vmic_device.trim() {
        "" => AUTOMATIC.to_owned(),
        name => name.to_owned(),
    };
    theme::select_row(
        ui,
        "Output",
        &current,
        &mut app.selected_vmic_device,
        &options,
    );
    if action_row(ui, "Device missing from the list?", "Search again", false) {
        app.refresh_audio_devices();
    }
    if !app.audio_output_devices.iter().any(|d| d.is_virtual_cable) {
        theme::caption(
            ui,
            "No virtual audio cable was found. Install VB-Audio Virtual Cable or VoiceMeeter \
             to use the phone's microphone.",
            COLOR_WARNING,
        );
    }
}

/// Shows text with a button on the right. Returns true when the button was clicked.
fn action_row(ui: &mut egui::Ui, text: &str, action: &str, busy: bool) -> bool {
    theme::control_row(ui, text, |ui| {
        let resp = ui
            .add_enabled_ui(!busy, |ui| theme::button(ui, action, ButtonKind::Secondary))
            .inner;
        if busy {
            ui.spinner();
        }
        resp
    })
    .clicked()
}

fn render_preview_quality(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    let options = [
        PerformanceProfile::Eco,
        PerformanceProfile::Balanced,
        PerformanceProfile::Crisp,
    ]
    .map(|profile| (profile, profile.label().to_owned()));
    let mut profile = app.perf_profile;
    let current = profile.label();
    if theme::select_row(ui, "Quality", current, &mut profile, &options) {
        app.set_performance_profile(profile);
    }
    theme::caption(ui, app.perf_profile.description(), COLOR_TEXT_SECONDARY);
}

fn render_updates(app: &mut CamCraftApp, ui: &mut egui::Ui) {
    const VERSION: &str = env!("CARGO_PKG_VERSION");
    let busy = matches!(
        app.update_state,
        UpdateUiState::Checking
            | UpdateUiState::Downloading { .. }
            | UpdateUiState::Installing { .. }
    );
    let text = match &app.update_state {
        UpdateUiState::Idle => format!("You have version {VERSION}"),
        UpdateUiState::Checking => "Checking for updates".to_owned(),
        UpdateUiState::UpToDate => format!("Version {VERSION} is up to date"),
        UpdateUiState::Available(release) => format!("Version {} is available", release.version),
        UpdateUiState::Downloading { version, .. } => format!("Downloading version {version}"),
        UpdateUiState::Installing { version } => format!("Installing version {version}"),
        UpdateUiState::RestartRequired { version, .. } => {
            format!("Restart to use version {version}")
        }
        UpdateUiState::PackageDownloaded { version, .. } => {
            format!("Version {version} is downloaded")
        }
        UpdateUiState::Failed { .. } => "The last update did not work".to_owned(),
    };
    if action_row(ui, &text, "Check now", busy) {
        app.update_banner_dismissed = false;
        app.session
            .send(GuiCommand::CheckForUpdates { silent: false });
    }
    if let UpdateUiState::PackageDownloaded {
        path,
        install_command,
        ..
    } = &app.update_state
    {
        theme::caption(ui, &path.display().to_string(), COLOR_TEXT_SECONDARY);
        ui.add(egui::Label::new(RichText::new(install_command).monospace()).wrap());
        if theme::button(ui, "Copy command", ButtonKind::Secondary).clicked() {
            ui.ctx().copy_text(install_command.clone());
        }
    }
}
