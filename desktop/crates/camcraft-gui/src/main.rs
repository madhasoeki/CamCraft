//! Native desktop GUI for CamCraft.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod panels;
mod session;
mod theme;

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use camcraft_core::client::StreamStats;
use camcraft_core::discovery::{DiscoveredDevice, DiscoveryEvent};
use camcraft_core::vcam::VcamBackendMode;
use camcraft_core::vmic::{AudioLevelMetrics, AudioOutputDeviceInfo, DEFAULT_SOURCE_DESCRIPTION};
use camcraft_protocol::{
    ActiveCameraState, CameraInfo, ControlAck, ControlCmd, ControlHello, DEFAULT_PORT,
};
use eframe::egui;
use session::{
    ConnectionMode, GuiCommand, GuiSession, GuiUpdate, PerformanceProfile, UpdateUiState,
    UsbTransportMode,
};
use tracing::info;

pub(crate) const DEBOUNCE_DURATION: Duration = Duration::from_millis(50);

/// How long a video setting must stay the same before it is sent. Each change restarts the camera.
const STREAM_SETTLE_DURATION: Duration = Duration::from_millis(300);
/// How long the app waits for the phone to answer changed video settings.
const STREAM_ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) const STANDARD_RESOLUTIONS: &[(u32, u32)] = &[(1280, 720), (1920, 1080), (3840, 2160)];

fn app_window_icon() -> std::sync::Arc<egui::IconData> {
    std::sync::Arc::new(egui::IconData {
        rgba: include_bytes!("../assets/icon-64.rgba").to_vec(),
        width: 64,
        height: 64,
    })
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    info!(
        protocol_version = camcraft_protocol::PROTOCOL_VERSION,
        "Launching CamCraft GUI"
    );

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("CamCraft")
            .with_app_id("org.artcraft.camcraft")
            .with_icon(app_window_icon())
            .with_inner_size([1240.0, 760.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "CamCraft",
        options,
        Box::new(|cc| Ok(Box::new(CamCraftApp::new(&cc.egui_ctx)))),
    )
    .map_err(|err| anyhow!("failed to run CamCraft GUI: {err}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppView {
    Main,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InspectorTab {
    Camera,
    Audio,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConnectionStatus {
    Disconnected,
    Connecting(ConnectionMode),
    Connected(ConnectionMode),
    Reconnecting { mode: ConnectionMode, attempt: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamPresetSnapshot {
    camera_id: String,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_mbps: u32,
}

impl StreamPresetSnapshot {
    fn from_state(state: &ActiveCameraState) -> Self {
        Self {
            camera_id: state.camera_id.clone(),
            width: state.width,
            height: state.height,
            fps: state.fps,
            bitrate_mbps: (state.bitrate_kbps / 1000).clamp(4, 40),
        }
    }
}

/// What to do about the video settings in this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
enum StreamEditStep {
    Nothing,
    /// Look again after this time.
    Wait(Duration),
    /// Send the settings on screen to the phone.
    Send,
    /// The phone never answered. Show the settings it uses.
    Revert(StreamPresetSnapshot),
}

/// Follows video settings from the user's choice until the phone uses them.
///
/// Answers do not say which command they belong to, so only one command is open at a time.
#[derive(Debug, Default)]
struct StreamEdits {
    /// What the phone uses, as far as it has told us.
    applied: Option<StreamPresetSnapshot>,
    /// What was sent and not answered yet.
    in_flight: Option<(StreamPresetSnapshot, Instant)>,
    /// What the user picked after that, and when it last changed.
    edit: Option<(StreamPresetSnapshot, Instant)>,
    /// The phone never answered the last command, so nobody knows whether it uses `applied`.
    /// The next choice is sent even if it looks unchanged.
    unconfirmed: bool,
}

impl StreamEdits {
    fn reset(&mut self, applied: Option<StreamPresetSnapshot>) {
        *self = Self {
            applied,
            ..Self::default()
        };
    }

    /// Whether the user has picked something that was not sent yet.
    fn has_newer_choice(&self, current: &StreamPresetSnapshot) -> bool {
        if self.unconfirmed {
            return true;
        }
        let known = self.in_flight.as_ref().map(|(preset, _)| preset);
        known
            .or(self.applied.as_ref())
            .is_some_and(|known| known != current)
    }

    /// Decides when to send `current`, the settings on screen. A slider that is still held down
    /// is never sent.
    fn step(
        &mut self,
        current: &StreamPresetSnapshot,
        pointer_down: bool,
        now: Instant,
    ) -> StreamEditStep {
        let newer = self.has_newer_choice(current);
        if !newer {
            self.edit = None;
        } else if self
            .edit
            .as_ref()
            .is_none_or(|(preset, _)| preset != current)
        {
            self.edit = Some((current.clone(), now));
        }

        if let Some((_, sent_at)) = &self.in_flight {
            let waited = now.saturating_duration_since(*sent_at);
            if waited < STREAM_ANSWER_TIMEOUT {
                return StreamEditStep::Wait(STREAM_ANSWER_TIMEOUT - waited);
            }
            self.in_flight = None;
            if !newer {
                return self
                    .applied
                    .clone()
                    .map_or(StreamEditStep::Nothing, StreamEditStep::Revert);
            }
            self.unconfirmed = true;
        }

        let Some((_, changed_at)) = &self.edit else {
            return StreamEditStep::Nothing;
        };
        if pointer_down {
            return StreamEditStep::Nothing;
        }
        let settled = now.saturating_duration_since(*changed_at);
        if settled < STREAM_SETTLE_DURATION {
            return StreamEditStep::Wait(STREAM_SETTLE_DURATION - settled);
        }
        self.edit = None;
        self.unconfirmed = false;
        self.in_flight = Some((current.clone(), now));
        StreamEditStep::Send
    }

    /// Handles an answer and returns the settings to show, or `None` to keep those on screen.
    fn answer(
        &mut self,
        ok: bool,
        reported: Option<StreamPresetSnapshot>,
        current: &StreamPresetSnapshot,
    ) -> Option<StreamPresetSnapshot> {
        let newer = self.has_newer_choice(current);
        // The old settings in a good answer belong to an earlier command, such as zoom.
        let sent = self.in_flight.as_ref().map(|(preset, _)| preset);
        let about_older_command =
            ok && (reported.is_none() || (reported == self.applied && reported.as_ref() != sent));
        if reported.is_some() {
            self.applied = reported;
        }
        if (self.in_flight.is_some() || self.unconfirmed) && about_older_command {
            return None;
        }
        self.in_flight = None;
        self.unconfirmed = false;
        if newer { None } else { self.applied.clone() }
    }
}

pub(crate) struct CamCraftApp {
    pub(crate) session: GuiSession,
    pub(crate) view: AppView,
    pub(crate) active_tab: InspectorTab,
    pub(crate) perf_profile: PerformanceProfile,
    pub(crate) show_grid: bool,

    pub(crate) status: ConnectionStatus,
    pub(crate) status_message: Option<String>,
    /// Code to compare with the phone while it waits for approval.
    pub(crate) pairing_code: Option<String>,
    /// Name of the connected phone. `None` until the phone introduces itself.
    pub(crate) device_name: Option<String>,
    /// Name or address of the phone that the user chose on the connect screen.
    pub(crate) connect_target: Option<String>,
    pub(crate) cameras: Vec<CameraInfo>,

    // Connection settings
    pub(crate) usb_transport: UsbTransportMode,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) udev_rules_installed: bool,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) usb_permission_denied: bool,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) installing_udev_rules: bool,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) udev_install_feedback: Option<(bool, String)>,
    pub(crate) vcam_backend: VcamBackendMode,
    pub(crate) vcam_active_backend: Option<VcamBackendMode>,
    pub(crate) vcam_active_label: Option<String>,
    pub(crate) pipewire_unavailable: bool,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) enabling_v4l2: bool,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) v4l2_enable_feedback: Option<(bool, String)>,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) dshow_registered: bool,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) obs_vcam_installed: bool,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) registering_dshow: bool,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) dshow_register_feedback: Option<(bool, String)>,
    pub(crate) vcam_device: String,
    pub(crate) vcam_active: bool,
    pub(crate) vcam_standby: bool,
    pub(crate) vcam_error: Option<String>,
    pub(crate) auto_reconnect: bool,
    pub(crate) wifi_endpoint: String,
    pub(crate) show_address_entry: bool,
    pub(crate) focus_address_entry: bool,
    pub(crate) discovered_devices: Vec<DiscoveredDevice>,

    // Stream & camera controls (synchronized with ActiveCameraState)
    pub(crate) selected_camera_id: String,
    pub(crate) selected_width: u32,
    pub(crate) selected_height: u32,
    pub(crate) selected_fps: u32,
    pub(crate) bitrate_mbps: u32,
    stream_edits: StreamEdits,

    pub(crate) zoom_ratio: f32,
    pub(crate) exposure_ev: f32,
    pub(crate) autofocus: bool,
    pub(crate) focus_distance: f32,
    pub(crate) torch_on: bool,
    pub(crate) mirror_horizontal: bool,
    pub(crate) rotation_deg: i32,

    // Audio forwarding & virtual microphone state
    pub(crate) audio_enabled: bool,
    pub(crate) audio_muted: bool,
    pub(crate) audio_channels: u16,
    pub(crate) audio_codec: String,
    pub(crate) audio_bitrate_kbps: u32,
    pub(crate) vmic_active: bool,
    pub(crate) vmic_name: String,
    pub(crate) vmic_error: Option<String>,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) audio_output_devices: Vec<AudioOutputDeviceInfo>,
    pub(crate) selected_vmic_device: String,
    pub(crate) audio_level: AudioLevelMetrics,
    pub(crate) smoothed_level_norm: f32,
    pub(crate) peak_hold_norm: f32,
    pub(crate) audio_level_updated_this_frame: bool,

    // 50ms debounce tracking for live image adjustments
    pub(crate) params_dirty: bool,
    pub(crate) last_params_edit: Instant,

    // Live preview & telemetry
    pub(crate) preview_enabled: bool,
    pub(crate) preview_texture: Option<egui::TextureHandle>,
    pub(crate) frame_width: u32,
    pub(crate) frame_height: u32,
    pub(crate) decode_time_ms: f32,
    pub(crate) stats: StreamStats,

    // In-app updater state
    pub(crate) update_state: UpdateUiState,
    pub(crate) update_banner_dismissed: bool,
}

impl CamCraftApp {
    fn new(ctx: &egui::Context) -> Self {
        theme::apply_theme(ctx);
        let session = GuiSession::start(ctx.clone());

        Self {
            session,
            view: AppView::Main,
            active_tab: InspectorTab::Camera,
            perf_profile: PerformanceProfile::default(),
            show_grid: false,
            status: ConnectionStatus::Disconnected,
            status_message: None,
            pairing_code: None,
            device_name: None,
            connect_target: None,
            cameras: Vec::new(),
            usb_transport: UsbTransportMode::default(),
            udev_rules_installed: true,
            usb_permission_denied: false,
            installing_udev_rules: false,
            udev_install_feedback: None,
            vcam_backend: VcamBackendMode::default(),
            vcam_active_backend: None,
            vcam_active_label: None,
            pipewire_unavailable: false,
            enabling_v4l2: false,
            v4l2_enable_feedback: None,
            dshow_registered: false,
            obs_vcam_installed: false,
            registering_dshow: false,
            dshow_register_feedback: None,
            vcam_device: if cfg!(target_os = "windows") {
                "auto".to_owned()
            } else {
                "/dev/video10".to_owned()
            },
            vcam_active: false,
            vcam_standby: false,
            vcam_error: None,
            auto_reconnect: true,
            wifi_endpoint: String::new(),
            show_address_entry: false,
            focus_address_entry: false,
            discovered_devices: Vec::new(),
            selected_camera_id: "0".to_owned(),
            selected_width: 1920,
            selected_height: 1080,
            selected_fps: 60,
            bitrate_mbps: 12,
            stream_edits: StreamEdits::default(),
            zoom_ratio: 1.0,
            exposure_ev: 0.0,
            autofocus: true,
            focus_distance: 0.0,
            torch_on: false,
            mirror_horizontal: false,
            rotation_deg: 0,
            audio_enabled: true,
            audio_muted: false,
            audio_channels: 1,
            audio_codec: "pcm_s16le".to_owned(),
            audio_bitrate_kbps: 96,
            vmic_active: false,
            vmic_name: DEFAULT_SOURCE_DESCRIPTION.to_owned(),
            vmic_error: None,
            audio_output_devices: Vec::new(),
            selected_vmic_device: String::new(),
            audio_level: AudioLevelMetrics::silence(false),
            smoothed_level_norm: 0.0,
            peak_hold_norm: 0.0,
            audio_level_updated_this_frame: false,
            params_dirty: false,
            last_params_edit: Instant::now(),
            preview_enabled: true,
            preview_texture: None,
            frame_width: 0,
            frame_height: 0,
            decode_time_ms: 0.0,
            stats: StreamStats::default(),
            update_state: UpdateUiState::Idle,
            update_banner_dismissed: false,
        }
    }

    fn process_updates(&mut self, ctx: &egui::Context) {
        for update in self.session.drain_updates() {
            match update {
                GuiUpdate::Connecting(mode) => {
                    self.status = ConnectionStatus::Connecting(mode);
                    self.vcam_standby = false;
                    self.status_message = None;
                }
                GuiUpdate::Connected(mode) => {
                    self.status = ConnectionStatus::Connected(mode);
                    self.pairing_code = None;
                    self.vcam_standby = false;
                    if mode == ConnectionMode::UsbAoa {
                        self.usb_permission_denied = false;
                    }
                    self.status_message = None;
                }
                GuiUpdate::PairingCode { mode, code } => {
                    self.status = ConnectionStatus::Connecting(mode);
                    self.status_message = None;
                    self.pairing_code = Some(code);
                }
                GuiUpdate::Reconnecting {
                    mode,
                    attempt,
                    reason,
                } => {
                    self.status = ConnectionStatus::Reconnecting { mode, attempt };
                    self.pairing_code = None;
                    self.stats = StreamStats::default();
                    self.decode_time_ms = 0.0;
                    self.audio_level = AudioLevelMetrics::silence(self.audio_muted);
                    self.smoothed_level_norm = 0.0;
                    self.peak_hold_norm = 0.0;
                    self.stream_edits.reset(None);
                    self.status_message = Some(reason);
                }
                GuiUpdate::Hello(hello) => {
                    self.apply_hello(hello);
                }
                GuiUpdate::ControlAck(ack) => self.apply_ack(ack),
                GuiUpdate::Stats(stats) => {
                    self.stats = stats;
                }
                GuiUpdate::Discovery(DiscoveryEvent::Found(device)) => {
                    upsert_discovered_device(&mut self.discovered_devices, device);
                }
                GuiUpdate::Discovery(DiscoveryEvent::Removed { service_fullname }) => {
                    self.discovered_devices
                        .retain(|d| d.service_fullname != service_fullname);
                }
                GuiUpdate::VcamStatus {
                    backend,
                    display_label,
                    v4l2_path,
                    active,
                    standby,
                    pipewire_unavailable,
                    error,
                } => {
                    if let Some(path) = v4l2_path
                        && !path.is_empty()
                    {
                        self.vcam_device = path;
                    }
                    self.vcam_active_backend = backend;
                    self.vcam_active_label = if active && !display_label.is_empty() {
                        Some(display_label)
                    } else {
                        None
                    };
                    self.vcam_active = active;
                    self.vcam_standby = standby;
                    if let Some(unavail) = pipewire_unavailable {
                        self.pipewire_unavailable = unavail;
                    }
                    if active {
                        self.vcam_error = None;
                    } else if let Some(err) = error {
                        self.vcam_error = Some(format!("The virtual camera does not work: {err}"));
                    }
                }
                GuiUpdate::VmicStatus {
                    source_name,
                    description,
                    active,
                    error,
                } => {
                    if !description.is_empty() && !source_name.is_empty() {
                        self.vmic_name = format!("{description} ({source_name})");
                    } else if !description.is_empty() {
                        self.vmic_name = description;
                    }
                    self.vmic_active = active;
                    self.vmic_error = error;
                }
                GuiUpdate::EnvironmentProbe {
                    pipewire_available,
                    udev_rules_installed,
                } => {
                    self.pipewire_unavailable = !pipewire_available;
                    self.udev_rules_installed = udev_rules_installed;
                }
                GuiUpdate::WindowsProbe {
                    dshow_registered,
                    obs_vcam_installed,
                    audio_devices,
                } => {
                    self.dshow_registered = dshow_registered;
                    self.obs_vcam_installed = obs_vcam_installed;
                    self.audio_output_devices = audio_devices;
                }
                GuiUpdate::WindowsVcamRegisterResult { ok, message } => {
                    self.registering_dshow = false;
                    if ok {
                        self.dshow_registered = true;
                    }
                    self.dshow_register_feedback = Some((ok, message));
                }
                GuiUpdate::AudioDevicesUpdated(devices) => {
                    self.audio_output_devices = devices;
                }
                GuiUpdate::V4l2EnableResult {
                    ok,
                    device_path,
                    message,
                } => {
                    self.enabling_v4l2 = false;
                    if ok && let Some(path) = device_path {
                        self.vcam_device = path;
                    }
                    self.v4l2_enable_feedback = Some((ok, message));
                }
                GuiUpdate::UdevInstallResult {
                    ok,
                    udev_rules_installed,
                    message,
                } => {
                    self.installing_udev_rules = false;
                    self.udev_rules_installed = udev_rules_installed;
                    if ok {
                        self.usb_permission_denied = false;
                    }
                    self.udev_install_feedback = Some((ok, message));
                }
                GuiUpdate::UsbPermissionDenied => {
                    self.usb_permission_denied = true;
                    self.udev_install_feedback = None;
                }
                GuiUpdate::UpdateState(next) => {
                    if matches!(
                        next,
                        UpdateUiState::Available(_)
                            | UpdateUiState::Downloading { .. }
                            | UpdateUiState::Installing { .. }
                            | UpdateUiState::RestartRequired { .. }
                            | UpdateUiState::PackageDownloaded { .. }
                            | UpdateUiState::Failed { .. }
                    ) {
                        self.update_banner_dismissed = false;
                    }
                    self.update_state = next;
                }
                GuiUpdate::Disconnected(reason) => {
                    self.reset_disconnected_state(
                        (reason != session::USER_DISCONNECT_REASON).then_some(reason),
                    );
                }
                GuiUpdate::Error(err) => {
                    if matches!(
                        self.status,
                        ConnectionStatus::Connecting(_) | ConnectionStatus::Reconnecting { .. }
                    ) {
                        self.reset_disconnected_state(Some(err));
                    } else {
                        self.status_message = Some(err);
                    }
                }
            }
        }

        if let Some(frame) = self.session.take_latest_frame() {
            self.frame_width = frame.source_width;
            self.frame_height = frame.source_height;
            self.decode_time_ms = frame.decode_time_ms;

            if self.preview_enabled {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [frame.preview_width as usize, frame.preview_height as usize],
                    &frame.rgba,
                );
                match self.preview_texture {
                    Some(ref mut tex) => {
                        tex.set(image, egui::TextureOptions::LINEAR);
                    }
                    None => {
                        self.preview_texture = Some(ctx.load_texture(
                            "camcraft-preview",
                            image,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                }
            }
            self.session.recycle_frame_buffer(frame.rgba);
        }

        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);
        self.audio_level_updated_this_frame = false;
        if let Some(level) = self.session.take_latest_audio_level() {
            self.audio_level_updated_this_frame = true;
            self.audio_level = level;
            let target = if self.audio_enabled && !self.audio_muted {
                level.normalized
            } else {
                0.0
            };
            if target >= self.smoothed_level_norm {
                self.smoothed_level_norm = target;
            } else {
                let decay = (dt * 6.0).min(1.0);
                self.smoothed_level_norm = (self.smoothed_level_norm - decay * 0.5).max(target);
            }
            if target >= self.peak_hold_norm {
                self.peak_hold_norm = target;
            } else {
                self.peak_hold_norm =
                    (self.peak_hold_norm - dt * 0.35).max(self.smoothed_level_norm);
            }
        } else if !self.is_connected() || !self.audio_enabled || self.audio_muted {
            self.audio_level = AudioLevelMetrics::silence(self.audio_muted);
            self.smoothed_level_norm = 0.0;
            self.peak_hold_norm = 0.0;
        } else {
            self.smoothed_level_norm = (self.smoothed_level_norm - dt * 1.5).max(0.0);
            self.peak_hold_norm = (self.peak_hold_norm - dt * 0.4).max(self.smoothed_level_norm);
        }
    }

    fn reset_disconnected_state(&mut self, message: Option<String>) {
        self.status = ConnectionStatus::Disconnected;
        self.pairing_code = None;
        self.vcam_active = false;
        self.vcam_standby = false;
        self.vcam_error = None;
        self.vcam_active_backend = None;
        self.vcam_active_label = None;
        self.preview_texture = None;
        self.device_name = None;
        self.vmic_active = false;
        self.vmic_error = None;
        self.stream_edits.reset(None);
        self.audio_level = AudioLevelMetrics::silence(false);
        self.smoothed_level_norm = 0.0;
        self.peak_hold_norm = 0.0;
        self.stats = StreamStats::default();
        self.decode_time_ms = 0.0;
        self.status_message = message;
    }

    fn apply_hello(&mut self, hello: ControlHello) {
        self.device_name = Some(hello.device_name);
        self.cameras = hello.cameras;
        self.show_address_entry = false;
        let preset = StreamPresetSnapshot::from_state(&hello.active_state);
        self.show_stream_preset(preset.clone());
        self.stream_edits.reset(Some(preset));
        self.sync_image_settings(&hello.active_state);
        self.sync_audio_settings(&hello.active_state);
    }

    fn apply_ack(&mut self, ack: ControlAck) {
        let reported = ack
            .active_state
            .as_ref()
            .map(StreamPresetSnapshot::from_state);
        let current = self.current_stream_preset();
        if let Some(preset) = self.stream_edits.answer(ack.ok, reported, &current) {
            self.show_stream_preset(preset);
        }
        if let Some(state) = &ack.active_state {
            self.sync_audio_settings(state);
            if ack.ok && !self.params_dirty {
                self.sync_image_settings(state);
            }
        }

        if ack.ok {
            self.status_message = None;
        } else if let Some(err) = ack.error {
            self.status_message = Some(format!("The phone could not do that: {err}"));
        }
    }

    fn show_stream_preset(&mut self, preset: StreamPresetSnapshot) {
        self.selected_camera_id = preset.camera_id;
        self.selected_width = preset.width;
        self.selected_height = preset.height;
        self.selected_fps = preset.fps;
        self.bitrate_mbps = preset.bitrate_mbps;
    }

    fn sync_image_settings(&mut self, state: &ActiveCameraState) {
        self.zoom_ratio = state.zoom_ratio;
        self.exposure_ev = state.exposure_ev;
        self.autofocus = state.autofocus;
        self.focus_distance = state.focus_distance;
        self.torch_on = state.torch_on;
        self.mirror_horizontal = state.mirror_horizontal;
        self.rotation_deg = state.rotation_deg;
    }

    fn sync_audio_settings(&mut self, state: &ActiveCameraState) {
        self.audio_enabled = state.audio_enabled;
        self.audio_muted = state.audio_muted;
        self.audio_channels = state.audio_channels;
        self.audio_codec = state.audio_codec.clone();
        self.audio_bitrate_kbps = state.audio_bitrate_kbps;
    }

    pub(crate) fn current_stream_preset(&self) -> StreamPresetSnapshot {
        StreamPresetSnapshot {
            camera_id: self.selected_camera_id.clone(),
            width: self.selected_width,
            height: self.selected_height,
            fps: self.selected_fps,
            bitrate_mbps: self.bitrate_mbps,
        }
    }

    pub(crate) fn active_camera_info(&self) -> Option<&CameraInfo> {
        self.cameras
            .iter()
            .find(|c| c.id == self.selected_camera_id)
            .or_else(|| self.cameras.first())
    }

    pub(crate) fn camera_has_flash(&self) -> bool {
        self.active_camera_info().is_none_or(|cam| cam.has_flash)
    }

    /// Highest frame rate of the selected lens at the selected resolution, if the phone reports it.
    pub(crate) fn selected_max_fps(&self) -> Option<u32> {
        self.active_camera_info()?
            .resolutions
            .iter()
            .filter(|r| r.width == self.selected_width && r.height == self.selected_height)
            .map(|r| r.max_fps)
            .max()
    }

    /// Changes the resolution and frame rate to ones that the selected lens has.
    pub(crate) fn fit_stream_to_camera(&mut self) {
        if self.selected_max_fps().is_none()
            && let Some(cam) = self.active_camera_info()
            && let Some(size) = cam
                .resolutions
                .iter()
                .find(|r| r.width == 1920 && r.height == 1080)
                .or_else(|| cam.resolutions.last())
                .copied()
        {
            self.selected_width = size.width;
            self.selected_height = size.height;
        }
        let rates = panels::frame_rates(self.selected_max_fps());
        if !rates.contains(&self.selected_fps) {
            self.selected_fps = rates[0];
        }
    }

    /// Size of the incoming video, or the selected size until the first frame arrives.
    pub(crate) fn stream_size(&self) -> (u32, u32) {
        if self.frame_width > 0 && self.frame_height > 0 {
            (self.frame_width, self.frame_height)
        } else {
            (self.selected_width, self.selected_height)
        }
    }

    /// Name of the phone for texts such as "Connecting to ...".
    pub(crate) fn phone_name(&self) -> &str {
        self.device_name
            .as_deref()
            .or(self.connect_target.as_deref())
            .unwrap_or("your phone")
    }

    /// Says why the connection was lost and how often the app has tried to restore it.
    pub(crate) fn reconnect_hint(&self, attempt: u32) -> String {
        let reason = self.status_message.as_deref().unwrap_or_default();
        format!("{reason}\nAttempt {attempt}")
            .trim_start()
            .to_owned()
    }

    pub(crate) const fn connection_mode(&self) -> Option<ConnectionMode> {
        match self.status {
            ConnectionStatus::Disconnected => None,
            ConnectionStatus::Connecting(mode)
            | ConnectionStatus::Connected(mode)
            | ConnectionStatus::Reconnecting { mode, .. } => Some(mode),
        }
    }

    pub(crate) fn mark_params_dirty(&mut self) {
        self.params_dirty = true;
        self.last_params_edit = Instant::now();
    }

    fn flush_debounced_params(&mut self, ctx: &egui::Context) {
        if !self.params_dirty {
            return;
        }
        let elapsed = self.last_params_edit.elapsed();
        if elapsed >= DEBOUNCE_DURATION {
            self.params_dirty = false;
            if matches!(self.status, ConnectionStatus::Connected(_)) {
                self.session
                    .send(GuiCommand::SendControlCmd(ControlCmd::SetCameraParams {
                        zoom_ratio: Some(self.zoom_ratio),
                        exposure_ev: Some(self.exposure_ev),
                        autofocus: Some(self.autofocus),
                        focus_distance: Some(self.focus_distance),
                        torch_on: Some(self.torch_on),
                        mirror_horizontal: Some(self.mirror_horizontal),
                        rotation_deg: Some(self.rotation_deg),
                    }));
            }
        } else {
            ctx.request_repaint_after(DEBOUNCE_DURATION - elapsed);
        }
    }

    /// Sends changed video settings once the user stops changing them.
    fn flush_stream_settings(&mut self, ctx: &egui::Context) {
        if !self.is_connected() {
            return;
        }
        let current = self.current_stream_preset();
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        match self
            .stream_edits
            .step(&current, pointer_down, Instant::now())
        {
            StreamEditStep::Nothing => {}
            StreamEditStep::Wait(time) => ctx.request_repaint_after(time),
            StreamEditStep::Revert(preset) => self.show_stream_preset(preset),
            StreamEditStep::Send => {
                self.session
                    .send(GuiCommand::SendControlCmd(ControlCmd::ConfigureStream {
                        camera_id: self.selected_camera_id.clone(),
                        width: self.selected_width,
                        height: self.selected_height,
                        fps: self.selected_fps,
                        bitrate_kbps: self.bitrate_mbps * 1000,
                    }));
            }
        }
    }

    pub(crate) fn connect_usb(&mut self) {
        self.connect_target = None;
        self.session.send(GuiCommand::ConnectUsb {
            transport: self.usb_transport,
            port: DEFAULT_PORT,
            vcam_backend: self.vcam_backend,
            vcam_device: self.vcam_device.clone(),
            vmic_device: (!self.selected_vmic_device.trim().is_empty())
                .then(|| self.selected_vmic_device.clone()),
            auto_reconnect: self.auto_reconnect,
        });
    }

    pub(crate) fn connect_wifi(&mut self, endpoint: String) {
        self.connect_target = Some(
            self.discovered_devices
                .iter()
                .find(|device| device.endpoint() == endpoint)
                .map_or_else(|| endpoint.clone(), |device| device.device_name.clone()),
        );
        self.wifi_endpoint = endpoint.clone();
        self.session.send(GuiCommand::ConnectWifi {
            endpoint,
            vcam_backend: self.vcam_backend,
            vcam_device: self.vcam_device.clone(),
            vmic_device: (!self.selected_vmic_device.trim().is_empty())
                .then(|| self.selected_vmic_device.clone()),
            auto_reconnect: self.auto_reconnect,
        });
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn enable_legacy_v4l2(&mut self) {
        if self.enabling_v4l2 {
            return;
        }
        self.enabling_v4l2 = true;
        self.v4l2_enable_feedback = None;
        self.session.send(GuiCommand::EnableLegacyV4l2);
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn install_usb_udev_rules(&mut self) {
        if self.installing_udev_rules {
            return;
        }
        self.installing_udev_rules = true;
        self.udev_install_feedback = None;
        self.session.send(GuiCommand::InstallUsbUdevRules);
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn register_windows_vcam(&mut self) {
        if self.registering_dshow {
            return;
        }
        self.registering_dshow = true;
        self.dshow_register_feedback = None;
        self.session.send(GuiCommand::RegisterWindowsVcam);
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(crate) fn refresh_audio_devices(&self) {
        self.session.send(GuiCommand::RefreshAudioDevices);
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn should_show_legacy_v4l2_controls(&self) -> bool {
        should_show_legacy_v4l2_controls_for(self.vcam_backend, self.pipewire_unavailable)
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn should_show_grant_usb_access(&self) -> bool {
        should_show_grant_usb_access_for(
            self.usb_transport,
            self.usb_permission_denied,
            self.udev_rules_installed,
        )
    }

    pub(crate) fn vcam_status_target_label(&self) -> &str {
        vcam_status_target_label_for(
            self.vcam_active,
            self.vcam_active_label.as_deref(),
            self.vcam_active_backend,
            self.vcam_backend,
            self.pipewire_unavailable,
            &self.vcam_device,
        )
    }

    pub(crate) fn set_performance_profile(&mut self, profile: PerformanceProfile) {
        self.perf_profile = profile;
        self.session.set_performance_profile(profile);
    }

    pub(crate) fn set_preview_enabled(&mut self, enabled: bool) {
        self.preview_enabled = enabled;
        self.session.set_preview_enabled(enabled);
        if !enabled {
            self.preview_texture = None;
        }
    }

    pub(crate) fn toggle_preview(&mut self) {
        self.set_preview_enabled(!self.preview_enabled);
    }

    pub(crate) fn send_audio_state(&self) {
        self.session.send(GuiCommand::SetAudioState {
            enabled: self.audio_enabled,
            muted: self.audio_muted,
            channels: Some(self.audio_channels),
            codec: Some(self.audio_codec.clone()),
            bitrate_kbps: Some(self.audio_bitrate_kbps),
        });
    }

    pub(crate) fn toggle_mute(&mut self) {
        if self.is_connected() && self.audio_enabled {
            self.audio_muted = !self.audio_muted;
            self.send_audio_state();
        }
    }

    pub(crate) fn toggle_mirror(&mut self) {
        if self.is_connected() {
            self.mirror_horizontal = !self.mirror_horizontal;
            self.mark_params_dirty();
        }
    }

    pub(crate) fn rotate_cw_90(&mut self) {
        if self.is_connected() {
            self.rotation_deg = next_rotation_cw(self.rotation_deg);
            self.mark_params_dirty();
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || ctx.any_popup_open() {
            return;
        }

        let (m, p, h, r) = ctx.input(|i| {
            if i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command {
                return (false, false, false, false);
            }
            (
                i.key_pressed(egui::Key::M),
                i.key_pressed(egui::Key::P),
                i.key_pressed(egui::Key::H),
                i.key_pressed(egui::Key::R),
            )
        });

        if m {
            self.toggle_mute();
        }
        if p {
            self.toggle_preview();
        }
        if h {
            self.toggle_mirror();
        }
        if r {
            self.rotate_cw_90();
        }
    }

    pub(crate) fn is_connected(&self) -> bool {
        matches!(self.status, ConnectionStatus::Connected(_))
    }

    pub(crate) fn is_reconnecting(&self) -> bool {
        matches!(self.status, ConnectionStatus::Reconnecting { .. })
    }

    pub(crate) fn is_busy(&self) -> bool {
        !matches!(self.status, ConnectionStatus::Disconnected)
    }

    pub(crate) fn restart_after_update(&mut self, ctx: &egui::Context) {
        self.session.send(GuiCommand::Disconnect);
        let spawn_target = match restart_target_for_state(&self.update_state) {
            Some(path) => Ok(path.to_path_buf()),
            None => std::env::current_exe(),
        };
        match spawn_target.and_then(|exe| std::process::Command::new(exe).spawn()) {
            Ok(_) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(err) => {
                self.status_message = Some(format!(
                    "Updated successfully, but failed to auto-restart ({err}). Please reopen CamCraft manually."
                ));
            }
        }
    }
}

fn restart_target_for_state(state: &UpdateUiState) -> Option<&std::path::Path> {
    match state {
        UpdateUiState::RestartRequired { binary_path, .. } => Some(binary_path.as_path()),
        _ => None,
    }
}

pub(crate) fn format_focus_distance_label(diopters: f32) -> String {
    if !diopters.is_finite() || diopters < 0.05 {
        "Focused far away".to_owned()
    } else {
        format!("Focused at {:.2} m", 1.0 / diopters)
    }
}

impl eframe::App for CamCraftApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.session.set_window_hidden(minimized);

        self.process_updates(&ctx);
        self.handle_shortcuts(&ctx);
        self.flush_debounced_params(&ctx);
        self.flush_stream_settings(&ctx);

        let audio_meter_visible = self.is_connected()
            && !minimized
            && self.view == AppView::Main
            && self.active_tab == InspectorTab::Audio
            && self.audio_enabled
            && !self.audio_muted;
        self.session.set_audio_meter_active(audio_meter_visible);
        if audio_meter_visible
            && (self.audio_level_updated_this_frame
                || self.smoothed_level_norm > 0.005
                || self.peak_hold_norm > 0.005)
        {
            ctx.request_repaint_after(Duration::from_millis(66));
        }

        self.render(ui);
    }
}

impl CamCraftApp {
    fn render(&mut self, ui: &mut egui::Ui) {
        let bar = |margin| {
            egui::Frame::new()
                .fill(theme::COLOR_PANEL)
                .inner_margin(egui::Margin::symmetric(margin, 0))
        };
        egui::Panel::top("top_bar")
            .exact_size(48.0)
            .frame(bar(12))
            .show(ui, |ui| panels::render_top_bar(self, ui));
        egui::Panel::bottom("status_bar")
            .exact_size(32.0)
            .frame(bar(16))
            .show(ui, |ui| panels::render_status_bar(self, ui));
        panels::render_update_strip(self, ui);
        panels::render_problem_strip(self, ui);

        // The phone is only ready after it has introduced itself. After a lost connection it can
        // ask for pairing again, and then the code matters more than the last picture.
        let live = self.view == AppView::Main
            && self.is_busy()
            && self.device_name.is_some()
            && self.pairing_code.is_none();
        if live {
            egui::Panel::right("inspector")
                .resizable(true)
                .default_size(300.0)
                .size_range(280.0..=420.0)
                .frame(egui::Frame::new().fill(theme::COLOR_PANEL))
                .show(ui, |ui| panels::render_inspector(self, ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::COLOR_STAGE))
            .show(ui, |ui| match self.view {
                AppView::Settings => panels::render_settings_screen(self, ui),
                AppView::Main if live => panels::render_stage(self, ui),
                AppView::Main if self.is_busy() => panels::render_waiting_screen(self, ui),
                AppView::Main => panels::render_connect_screen(self, ui),
            });
    }
}

#[must_use]
pub(crate) const fn should_show_legacy_v4l2_controls_for(
    vcam_backend: VcamBackendMode,
    pipewire_unavailable: bool,
) -> bool {
    matches!(vcam_backend, VcamBackendMode::V4l2) || pipewire_unavailable
}

#[must_use]
pub(crate) const fn should_show_grant_usb_access_for(
    usb_transport: UsbTransportMode,
    usb_permission_denied: bool,
    udev_rules_installed: bool,
) -> bool {
    usb_permission_denied
        || (matches!(usb_transport, UsbTransportMode::DirectAoa) && !udev_rules_installed)
}

#[must_use]
pub(crate) fn vcam_status_target_label_for<'a>(
    vcam_active: bool,
    vcam_active_label: Option<&'a str>,
    vcam_active_backend: Option<VcamBackendMode>,
    vcam_backend: VcamBackendMode,
    pipewire_unavailable: bool,
    vcam_device: &'a str,
) -> &'a str {
    if vcam_active {
        if let Some(label) = vcam_active_label
            && !label.is_empty()
        {
            return label;
        }
        if matches!(vcam_active_backend, Some(VcamBackendMode::PipeWire)) {
            return "PipeWire";
        }
        if matches!(vcam_active_backend, Some(VcamBackendMode::DirectShow)) {
            return "CamCraft Virtual Camera";
        }
        if matches!(vcam_active_backend, Some(VcamBackendMode::ObsVirtualCam)) {
            return "OBS Virtual Camera";
        }
    }

    match vcam_backend {
        VcamBackendMode::Auto if cfg!(target_os = "windows") => "CamCraft Virtual Camera",
        VcamBackendMode::Auto if !pipewire_unavailable => "PipeWire",
        VcamBackendMode::PipeWire => "PipeWire",
        VcamBackendMode::DirectShow => "CamCraft Virtual Camera",
        VcamBackendMode::ObsVirtualCam => "OBS Virtual Camera",
        _ => {
            let trimmed = vcam_device.trim();
            if trimmed.is_empty() || trimmed == "auto" {
                "/dev/video10"
            } else {
                trimmed
            }
        }
    }
}

#[must_use]
pub(crate) const fn next_rotation_cw(deg: i32) -> i32 {
    match deg {
        0 => 90,
        90 => 180,
        180 => 270,
        _ => 0,
    }
}

fn upsert_discovered_device(list: &mut Vec<DiscoveredDevice>, device: DiscoveredDevice) {
    if let Some(existing) = list
        .iter_mut()
        .find(|d| d.service_fullname == device.service_fullname)
    {
        *existing = device;
    } else {
        list.push(device);
    }
    list.sort_by(|a, b| {
        a.device_name
            .cmp(&b.device_name)
            .then_with(|| a.endpoint().cmp(&b.endpoint()))
    });
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use camcraft_protocol::ResolutionOption;

    use super::*;

    fn make_dev(fullname: &str, name: &str, ip: [u8; 4], port: u16) -> DiscoveredDevice {
        DiscoveredDevice {
            service_fullname: fullname.to_owned(),
            device_name: name.to_owned(),
            ip: Ipv4Addr::from(ip),
            port,
            hostname: "android.local.".to_owned(),
            protocol_version: Some(1),
        }
    }

    #[test]
    fn upsert_discovered_device_updates_in_place_and_sorts_stably() {
        let mut devices = Vec::new();
        upsert_discovered_device(
            &mut devices,
            make_dev(
                "z._camcraft._tcp.local.",
                "Zeta Phone",
                [192, 168, 1, 20],
                9876,
            ),
        );
        upsert_discovered_device(
            &mut devices,
            make_dev(
                "a._camcraft._tcp.local.",
                "Alpha Phone",
                [192, 168, 1, 10],
                9876,
            ),
        );
        assert_eq!(devices[0].device_name, "Alpha Phone");
        assert_eq!(devices[1].device_name, "Zeta Phone");

        // Update existing device IP by service_fullname without duplicating
        upsert_discovered_device(
            &mut devices,
            make_dev(
                "a._camcraft._tcp.local.",
                "Alpha Phone",
                [192, 168, 1, 99],
                9876,
            ),
        );
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].endpoint(), "192.168.1.99:9876");
    }

    #[test]
    fn next_rotation_cw_cycles_90_degrees() {
        assert_eq!(next_rotation_cw(0), 90);
        assert_eq!(next_rotation_cw(90), 180);
        assert_eq!(next_rotation_cw(180), 270);
        assert_eq!(next_rotation_cw(270), 0);
        assert_eq!(next_rotation_cw(45), 0);
    }

    #[test]
    fn resolution_options_for_camera_uses_capabilities_and_falls_back() {
        let fallback = panels::resolution_options_for_camera(None);
        assert_eq!(fallback.len(), STANDARD_RESOLUTIONS.len());
        assert_eq!(fallback[1], ((1920, 1080), "1080p".to_owned()));

        let cam = CameraInfo {
            id: "1".to_owned(),
            facing: "front".to_owned(),
            label: "Front".to_owned(),
            resolutions: vec![
                ResolutionOption {
                    width: 1920,
                    height: 1080,
                    max_fps: 30,
                },
                ResolutionOption {
                    width: 1280,
                    height: 720,
                    max_fps: 60,
                },
                ResolutionOption {
                    width: 1920,
                    height: 1080,
                    max_fps: 60,
                },
            ],
            max_zoom: 2.0,
            ev_range: (-2.0, 2.0),
            has_flash: false,
            min_focus_distance: 0.0,
        };
        let options = panels::resolution_options_for_camera(Some(&cam));
        assert_eq!(
            options,
            [
                ((1280, 720), "720p".to_owned()),
                ((1920, 1080), "1080p".to_owned())
            ]
        );
        assert_eq!(
            panels::resolution_label(3840, 2160, Some(30)),
            "4K (max 30 fps)"
        );
        assert_eq!(panels::frame_rates(Some(30)), [30]);
        assert_eq!(panels::frame_rates(None), [30, 60]);
    }

    fn preset(bitrate_mbps: u32) -> StreamPresetSnapshot {
        StreamPresetSnapshot {
            camera_id: "0".to_owned(),
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_mbps,
        }
    }

    fn edits_with_applied(bitrate_mbps: u32) -> StreamEdits {
        let mut edits = StreamEdits::default();
        edits.reset(Some(preset(bitrate_mbps)));
        edits
    }

    #[test]
    fn stream_edit_is_sent_once_after_it_settles() {
        let start = Instant::now();
        let mut edits = edits_with_applied(12);
        let mut step = |mbps, pointer_down, ms| {
            edits.step(
                &preset(mbps),
                pointer_down,
                start + Duration::from_millis(ms),
            )
        };

        assert_eq!(step(12, false, 0), StreamEditStep::Nothing);
        // Held slider: never sent, however long it takes.
        assert_eq!(step(20, true, 0), StreamEditStep::Nothing);
        assert_eq!(step(20, true, 900), StreamEditStep::Nothing);
        // A new value starts the wait again.
        assert_eq!(
            step(24, false, 1_000),
            StreamEditStep::Wait(STREAM_SETTLE_DURATION)
        );
        assert_eq!(step(24, false, 1_300), StreamEditStep::Send);
        assert!(matches!(step(24, false, 2_000), StreamEditStep::Wait(_)));
        assert_eq!(
            edits.answer(true, Some(preset(24)), &preset(24)),
            Some(preset(24))
        );
        assert_eq!(
            edits.step(&preset(24), false, start + Duration::from_secs(60)),
            StreamEditStep::Nothing
        );
    }

    #[test]
    fn choice_made_while_waiting_for_the_phone_is_sent_afterwards() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for ok in [true, false] {
            let mut edits = edits_with_applied(12);
            edits.step(&preset(20), false, at(0));
            assert_eq!(
                edits.step(&preset(20), false, at(300)),
                StreamEditStep::Send
            );

            // Another value, or back to the old one, before the phone answers.
            let choice = preset(if ok { 12 } else { 8 });
            assert!(matches!(
                edits.step(&choice, false, at(400)),
                StreamEditStep::Wait(_)
            ));
            let reported = preset(if ok { 20 } else { 12 });
            assert_eq!(edits.answer(ok, Some(reported), &choice), None);
            assert_eq!(edits.step(&choice, false, at(800)), StreamEditStep::Send);
        }
    }

    #[test]
    fn answer_in_the_same_frame_keeps_a_choice_that_was_not_stepped_yet() {
        let start = Instant::now();
        let mut edits = edits_with_applied(12);
        edits.step(&preset(20), false, start);
        edits.step(&preset(20), false, start + STREAM_SETTLE_DURATION);
        assert_eq!(edits.answer(true, Some(preset(20)), &preset(30)), None);
        assert!(edits.has_newer_choice(&preset(30)));
    }

    #[test]
    fn answer_to_an_earlier_command_does_not_end_the_wait() {
        let start = Instant::now();
        let mut edits = edits_with_applied(12);
        edits.step(&preset(20), false, start);
        edits.step(&preset(20), false, start + STREAM_SETTLE_DURATION);
        // A zoom command from before still reports the old bitrate.
        assert_eq!(edits.answer(true, Some(preset(12)), &preset(20)), None);
        assert!(edits.in_flight.is_some());
        assert_eq!(
            edits.answer(true, Some(preset(20)), &preset(20)),
            Some(preset(20))
        );
        assert!(edits.in_flight.is_none());
    }

    #[test]
    fn refused_or_unanswered_settings_go_back_to_the_ones_in_use() {
        let start = Instant::now();
        let sent_at = start + STREAM_SETTLE_DURATION;
        let send = || {
            let mut edits = edits_with_applied(12);
            edits.step(&preset(20), false, start);
            assert_eq!(
                edits.step(&preset(20), false, sent_at),
                StreamEditStep::Send
            );
            edits
        };
        assert_eq!(send().answer(false, None, &preset(20)), Some(preset(12)));
        assert_eq!(
            send().step(&preset(20), false, sent_at + STREAM_ANSWER_TIMEOUT),
            StreamEditStep::Revert(preset(12))
        );
    }

    #[test]
    fn choice_that_outlives_the_timeout_is_sent_even_if_it_was_in_use_before() {
        let start = Instant::now();
        let sent_at = start + STREAM_SETTLE_DURATION;
        let timeout = sent_at + STREAM_ANSWER_TIMEOUT;
        let hold_until_timeout = || {
            let mut edits = edits_with_applied(12);
            edits.step(&preset(20), false, start);
            edits.step(&preset(20), false, sent_at);
            // Back to the old value, with the slider still held when the wait ends.
            assert_eq!(
                edits.step(&preset(12), true, timeout),
                StreamEditStep::Nothing
            );
            edits
        };

        let mut edits = hold_until_timeout();
        let released = timeout + STREAM_SETTLE_DURATION;
        assert_eq!(
            edits.step(&preset(12), false, released),
            StreamEditStep::Send
        );
        assert_eq!(
            edits.answer(true, Some(preset(12)), &preset(12)),
            Some(preset(12))
        );
        assert!(edits.in_flight.is_none());

        // A late answer settles what the phone uses, and the choice still goes out.
        let mut edits = hold_until_timeout();
        assert_eq!(edits.answer(true, Some(preset(20)), &preset(12)), None);
        assert_eq!(
            edits.step(&preset(12), false, released),
            StreamEditStep::Send
        );
    }

    #[test]
    fn stream_edit_is_not_sent_before_the_phone_reports_its_settings() {
        let mut edits = StreamEdits::default();
        let step = edits.step(&preset(20), false, Instant::now());
        assert_eq!(step, StreamEditStep::Nothing);
    }

    #[test]
    fn fit_aspect_preserves_ratio_without_overflow() {
        let (w, h) = panels::fit_aspect(800.0, 600.0, 16.0 / 9.0);
        assert!((w - 800.0).abs() < 0.01);
        assert!((h - 450.0).abs() < 0.01);

        let (w2, h2) = panels::fit_aspect(400.0, 600.0, 16.0 / 9.0);
        assert!((w2 - 400.0).abs() < 0.01);
        assert!((h2 - 225.0).abs() < 0.01);

        let (w3, h3) = panels::fit_aspect(1000.0, 500.0, 9.0 / 16.0);
        assert!((h3 - 500.0).abs() < 0.01);
        assert!((w3 - 281.25).abs() < 0.01);
    }

    #[test]
    fn legacy_v4l2_controls_only_shown_when_selected_or_pipewire_unavailable() {
        assert!(!should_show_legacy_v4l2_controls_for(
            VcamBackendMode::Auto,
            false
        ));
        assert!(!should_show_legacy_v4l2_controls_for(
            VcamBackendMode::PipeWire,
            false
        ));
        assert!(should_show_legacy_v4l2_controls_for(
            VcamBackendMode::Auto,
            true
        ));
        assert!(should_show_legacy_v4l2_controls_for(
            VcamBackendMode::PipeWire,
            true
        ));
        assert!(should_show_legacy_v4l2_controls_for(
            VcamBackendMode::V4l2,
            false
        ));
    }

    #[test]
    fn grant_usb_access_visibility_covers_missing_udev_and_permission_denied() {
        assert!(!should_show_grant_usb_access_for(
            UsbTransportMode::DirectAoa,
            false,
            true
        ));
        assert!(should_show_grant_usb_access_for(
            UsbTransportMode::DirectAoa,
            false,
            false
        ));
        assert!(should_show_grant_usb_access_for(
            UsbTransportMode::DirectAoa,
            true,
            true
        ));
        assert!(!should_show_grant_usb_access_for(
            UsbTransportMode::LegacyAdb,
            false,
            false
        ));
        assert!(should_show_grant_usb_access_for(
            UsbTransportMode::LegacyAdb,
            true,
            false
        ));
    }

    #[test]
    fn vcam_status_target_label_prefers_active_backend_label() {
        assert_eq!(
            vcam_status_target_label_for(
                true,
                Some("PipeWire"),
                Some(VcamBackendMode::PipeWire),
                VcamBackendMode::Auto,
                false,
                "/dev/video10"
            ),
            "PipeWire"
        );
        assert_eq!(
            vcam_status_target_label_for(
                true,
                Some("/dev/video10"),
                Some(VcamBackendMode::V4l2),
                VcamBackendMode::Auto,
                true,
                "/dev/video10"
            ),
            "/dev/video10"
        );
        let expected_auto_label = if cfg!(target_os = "windows") {
            "CamCraft Virtual Camera"
        } else {
            "PipeWire"
        };
        assert_eq!(
            vcam_status_target_label_for(
                false,
                None,
                None,
                VcamBackendMode::Auto,
                false,
                "/dev/video10"
            ),
            expected_auto_label
        );
        assert_eq!(
            vcam_status_target_label_for(
                false,
                None,
                None,
                VcamBackendMode::DirectShow,
                false,
                "auto"
            ),
            "CamCraft Virtual Camera"
        );
        assert_eq!(
            vcam_status_target_label_for(
                false,
                None,
                None,
                VcamBackendMode::ObsVirtualCam,
                false,
                "auto"
            ),
            "OBS Virtual Camera"
        );
        assert_eq!(
            vcam_status_target_label_for(
                false,
                None,
                None,
                VcamBackendMode::V4l2,
                false,
                "/dev/video12"
            ),
            "/dev/video12"
        );
    }

    #[test]
    fn restart_target_for_state_preserves_appimage_and_portable_paths() {
        let appimage_path = std::path::PathBuf::from("/home/user/Applications/CamCraft.AppImage");
        let appimage_state = UpdateUiState::RestartRequired {
            version: "0.2.0".to_owned(),
            binary_path: appimage_path.clone(),
        };
        assert_eq!(
            restart_target_for_state(&appimage_state),
            Some(appimage_path.as_path())
        );

        let portable_path = std::path::PathBuf::from("/opt/camcraft/camcraft-gui");
        let portable_state = UpdateUiState::RestartRequired {
            version: "0.2.1".to_owned(),
            binary_path: portable_path.clone(),
        };
        assert_eq!(
            restart_target_for_state(&portable_state),
            Some(portable_path.as_path())
        );

        assert_eq!(restart_target_for_state(&UpdateUiState::Idle), None);
    }

    #[test]
    fn format_focus_distance_label_renders_far_and_meters() {
        assert_eq!(format_focus_distance_label(0.0), "Focused far away");
        assert_eq!(format_focus_distance_label(0.02), "Focused far away");
        assert_eq!(format_focus_distance_label(2.0), "Focused at 0.50 m");
        assert_eq!(format_focus_distance_label(10.0), "Focused at 0.10 m");
    }
}
