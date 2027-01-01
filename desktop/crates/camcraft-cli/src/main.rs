//! Headless CLI entrypoint for CamCraft desktop receiver.
//!
//! Provides the `connect` sub-command for USB (AOA/ADB) and TCP Wi-Fi connections,
//! displaying discovered device cameras, real-time FPS, bitrate, and RTT latency.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tracing::{info, warn};

use camcraft_core::AudioOutputSink;
use camcraft_core::adb;
use camcraft_core::client::{
    self, ClientConfig, ClientError, ClientEvent, ClientSender, ReconnectConfig, StreamStats,
};
use camcraft_core::decoder::{
    DecoderOptions, DecoderSender, KEYFRAME_REQUEST_COOLDOWN, KeyframeRequestReason,
    LIVE_DECODER_QUEUE_CAPACITY, LowLatencyWorkerOptions, PreviewRuntimeControl,
    spawn_decoder_worker_optimized,
};
use camcraft_core::discovery::{DiscoveredDevice, DiscoveryEvent, MdnsScanner};
use camcraft_core::latency::LatencyTracker;
use camcraft_core::updater::{self, InstallAction, UpdateCheckOutcome, UpdateConfig};
use camcraft_core::usb_aoa::UsbAoaError;
use camcraft_core::vcam::{VcamBackendMode, VirtualCameraSink, open_virtual_camera};
#[cfg(target_os = "windows")]
use camcraft_core::vcam::{
    is_camcraft_dshow_registered, is_obs_vcam_installed, register_camcraft_dshow_via_uac,
    unregister_camcraft_dshow_via_uac,
};
#[cfg(not(target_os = "windows"))]
use camcraft_core::vmic::ensure_virtual_mic;
use camcraft_core::vmic::{AudioWorkerSender, VirtualMicSink, spawn_audio_worker};
#[cfg(target_os = "windows")]
use camcraft_core::vmic::{ensure_virtual_mic_for_device, list_audio_output_devices};
use camcraft_protocol::{ControlCmd, ControlHello};

#[derive(Debug, Parser)]
#[command(
    name = "camcraft-cli",
    version,
    about = "CamCraft headless desktop receiver (Linux & Windows)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Connect to an Android CamCraft sender over USB (AOA/ADB) or Wi-Fi TCP.
    Connect(ConnectArgs),

    /// Discover CamCraft Android senders advertised on the local network via mDNS.
    Discover {
        /// How many seconds to scan for mDNS advertisements.
        #[arg(long, default_value_t = 5)]
        timeout: u64,
    },

    /// Check GitHub Releases and optionally install desktop updates.
    Update {
        /// Only check if a newer release exists without downloading or installing.
        #[arg(long)]
        check: bool,
    },

    /// Register the CamCraft DirectShow Virtual Camera COM DLL (Windows, prompts Admin UAC).
    #[cfg(target_os = "windows")]
    RegisterVcam,

    /// Unregister the CamCraft DirectShow Virtual Camera COM DLL (Windows, prompts Admin UAC).
    #[cfg(target_os = "windows")]
    UnregisterVcam,

    /// Print compiled CamCraft protocol and host virtual device status.
    Status,
}

/// Arguments for the `connect` subcommand.
#[derive(Debug, Parser)]
struct ConnectArgs {
    /// Connect via USB (USB AOA on Linux by default; ADB tunnel on Windows or with --adb).
    #[arg(long)]
    usb: bool,

    /// Force ADB port forwarding (`adb forward`).
    #[arg(long)]
    adb: bool,

    /// Target host IP or IP:PORT (e.g. 192.168.1.100 or 127.0.0.1:9876).
    #[arg(long)]
    host: Option<String>,

    /// Connect directly to a Wi-Fi IP address (alias for --host).
    #[arg(long)]
    wifi: Option<String>,

    /// Specific Android device serial for ADB (optional when multiple devices are connected).
    #[arg(long)]
    serial: Option<String>,

    /// Virtual camera backend (`auto`, `pipewire`, `v4l2`, `dshow`, or `obs`).
    #[arg(
        long = "vcam-backend",
        value_name = "auto|pipewire|v4l2|dshow|obs",
        default_value = "auto"
    )]
    vcam_backend: VcamBackendMode,

    /// Target virtual camera device path/identifier (`auto` on Windows, `/dev/video10` on Linux).
    #[arg(long, default_value = if cfg!(target_os = "windows") { "auto" } else { "/dev/video10" })]
    vcam: String,

    /// Preferred Windows WASAPI audio playback output device name (e.g. VB-Audio Virtual Cable).
    #[arg(long = "vmic-device", value_name = "DEVICE")]
    vmic_device: Option<String>,

    /// Disable virtual camera output.
    #[arg(long)]
    no_vcam: bool,

    /// Disable virtual microphone output.
    #[arg(long)]
    no_vmic: bool,

    /// Start audio forwarding muted.
    #[arg(long)]
    mute_mic: bool,

    /// Disable automatic reconnection and standby keepalive on unexpected drop.
    #[arg(long)]
    no_reconnect: bool,

    /// Target TCP port.
    #[arg(long, default_value_t = camcraft_protocol::DEFAULT_PORT)]
    port: u16,

    /// Optional file path to dump raw received H.264 stream (testable with `ffplay <path.h264>`).
    #[arg(long = "dump-h264")]
    dump_h264: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        Command::Connect(args) => {
            run_connect(args).await?;
        }
        Command::Discover { timeout } => {
            run_discover(timeout).await?;
        }
        Command::Update { check } => {
            run_update(check).await?;
        }
        #[cfg(target_os = "windows")]
        Command::RegisterVcam => {
            let dll_path = register_camcraft_dshow_via_uac()
                .context("Failed to register CamCraft DirectShow Virtual Camera")?;
            println!(
                "Registered CamCraft DirectShow Virtual Camera COM DLL: {}",
                dll_path.display()
            );
        }
        #[cfg(target_os = "windows")]
        Command::UnregisterVcam => {
            unregister_camcraft_dshow_via_uac()
                .context("Failed to unregister CamCraft DirectShow Virtual Camera")?;
            println!("Unregistered CamCraft DirectShow Virtual Camera COM DLL.");
        }
        Command::Status => {
            run_status();
        }
    }

    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConnectTransport {
    UsbAoa,
    UsbAdb { endpoint: String },
    Wifi { endpoint: String },
}

fn resolve_connect_transport(args: &ConnectArgs) -> ConnectTransport {
    let has_wifi_target = args.host.is_some() || args.wifi.is_some();
    let is_usb = args.usb || args.adb || !has_wifi_target;

    if is_usb {
        if args.adb || cfg!(target_os = "windows") {
            ConnectTransport::UsbAdb {
                endpoint: format!("127.0.0.1:{}", args.port),
            }
        } else {
            ConnectTransport::UsbAoa
        }
    } else {
        let raw_addr = args
            .host
            .as_deref()
            .or(args.wifi.as_deref())
            .unwrap_or("127.0.0.1");
        let endpoint = if raw_addr.contains(':') {
            raw_addr.to_owned()
        } else {
            format!("{raw_addr}:{}", args.port)
        };
        ConnectTransport::Wifi { endpoint }
    }
}

/// Executes the connection workflow: setup transport (USB AOA, ADB forward, or Wi-Fi TCP),
/// initialize virtual camera/mic sinks, and display incoming stream stats.
async fn run_connect(args: ConnectArgs) -> Result<()> {
    let transport = resolve_connect_transport(&args);

    match &transport {
        ConnectTransport::UsbAoa => {
            info!(
                vcam_backend = %args.vcam_backend,
                "Connecting to CamCraft stream sender via USB AOA (Plug & Play, no ADB required)"
            );
        }
        ConnectTransport::UsbAdb { endpoint } => {
            info!(
                "Setting up USB tunnel via legacy ADB port forwarding (port {})...",
                args.port
            );
            let device = adb::setup_adb_forward(args.serial.as_deref(), args.port, args.port)
                .context("Failed to configure ADB port forwarding")?;
            info!(
                serial = %device.serial,
                model = ?device.model,
                %endpoint,
                "Android USB ADB tunnel established successfully"
            );
        }
        ConnectTransport::Wifi { endpoint } => {
            info!(
                %endpoint,
                vcam_backend = %args.vcam_backend,
                "Connecting to CamCraft stream sender over Wi-Fi"
            );
        }
    }

    // Initialize virtual camera sink (Auto = PipeWire first with V4L2 fallback) unless disabled
    let sink: Option<Box<dyn VirtualCameraSink>> = if args.no_vcam {
        info!("Virtual camera output disabled via --no-vcam");
        None
    } else {
        match open_virtual_camera(args.vcam_backend, &args.vcam) {
            Ok(mut opened) => {
                info!(
                    backend = %opened.backend,
                    device = %opened.display_name,
                    "Initialized virtual camera sink"
                );
                // Emit initial standby frame (1920x1080) matching default CamCraft stream resolution
                // so the virtual camera is immediately queryable and active in OBS/Discord
                if let Err(e) = opened.sink.write_standby_frame(1920, 1080) {
                    warn!(
                        error = %e,
                        "Failed to write initial standby frame to virtual camera"
                    );
                }
                Some(opened.sink)
            }
            Err(e) => {
                warn!(
                    backend = %args.vcam_backend,
                    vcam = %args.vcam,
                    error = %e,
                    "Failed to open virtual camera sink; continuing in headless mode without virtual camera injection"
                );
                None
            }
        }
    };

    // Initialize H.264 decoder worker with bounded channel & direct keyframe recovery callback
    let (decoder_sender, decoder_rx) =
        DecoderSender::new_with_capacity(LIVE_DECODER_QUEUE_CAPACITY);
    let decoder_running = Arc::new(AtomicBool::new(true));
    let (kf_async_tx, mut kf_async_rx) = mpsc::channel::<KeyframeRequestReason>(8);
    let latency = LatencyTracker::default();
    let decoder_handle = spawn_decoder_worker_optimized(
        decoder_rx,
        sink,
        LowLatencyWorkerOptions {
            preview_tx: None,
            preview_recycle_rx: None,
            preview_ctrl: PreviewRuntimeControl::new(false, 0, 0),
            on_preview_pushed: None,
            on_keyframe_request: Some(Arc::new(move |reason| {
                let _ = kf_async_tx.try_send(reason);
            })),
            decoder_options: DecoderOptions::default(),
            latency: Some(latency.clone()),
        },
        decoder_running.clone(),
    )
    .context("Failed to spawn video decoder worker thread")?;

    // Initialize virtual microphone sink and worker (unless disabled)
    let audio_sink: Option<Box<dyn AudioOutputSink>> = if args.no_vmic {
        info!("Virtual microphone output disabled via --no-vmic");
        None
    } else {
        #[cfg(target_os = "windows")]
        let vmic_res = ensure_virtual_mic_for_device(args.vmic_device.as_deref(), 1);
        #[cfg(not(target_os = "windows"))]
        let vmic_res = {
            if let Some(ref dev) = args.vmic_device {
                warn!(
                    device = %dev,
                    "--vmic-device is only used on Windows; using PipeWire virtual mic on Linux"
                );
            }
            ensure_virtual_mic()
        };

        match vmic_res {
            Ok(info) => {
                info!(
                    sink = %info.sink_name,
                    source = %info.source_name,
                    description = %info.description,
                    "Initialized virtual microphone sink"
                );
                Some(Box::new(VirtualMicSink::from_info(&info)))
            }
            Err(e) => {
                warn!(
                    error = %e,
                    "Virtual microphone unavailable; continuing without virtual mic output"
                );
                None
            }
        }
    };

    let audio_running = Arc::new(AtomicBool::new(true));
    let audio_enabled = Arc::new(AtomicBool::new(!args.no_vmic));
    let audio_muted = Arc::new(AtomicBool::new(args.mute_mic));
    let (audio_sender, audio_rx) =
        AudioWorkerSender::new_bounded(audio_enabled.clone(), audio_muted.clone());
    let audio_handle = spawn_audio_worker(
        audio_rx,
        audio_sink,
        None,
        audio_running.clone(),
        audio_enabled,
        audio_muted,
    )
    .context("Failed to spawn audio worker thread")?;

    let mut config = match &transport {
        ConnectTransport::UsbAoa => ClientConfig::usb_default(),
        ConnectTransport::UsbAdb { endpoint } | ConnectTransport::Wifi { endpoint } => {
            ClientConfig::new(endpoint)
        }
    };
    config.latency = latency;
    let (event_tx, mut event_rx) = mpsc::channel::<ClientEvent>(64);
    let shutdown = Arc::new(AtomicBool::new(false));

    let mut dump_file =
        if let Some(ref path) = args.dump_h264 {
            info!(path = %path.display(), "Opening file to dump raw H.264 stream");
            Some(tokio::fs::File::create(path).await.with_context(|| {
                format!("Failed to create H.264 dump file at {}", path.display())
            })?)
        } else {
            None
        };
    let mut dumped_bytes: u64 = 0;

    // Spawn client network loop in background
    let client_shutdown = shutdown.clone();
    let auto_reconnect = !args.no_reconnect;
    let reconnect_serial = args.serial.clone();
    let reconnect_port = args.port;
    let spawn_transport = transport.clone();
    let client_handle = tokio::spawn(async move {
        match (spawn_transport, auto_reconnect) {
            (ConnectTransport::UsbAoa, true) => {
                client::run_aoa_client_with_reconnect(
                    config,
                    ReconnectConfig::default(),
                    event_tx,
                    client_shutdown,
                )
                .await
            }
            (ConnectTransport::UsbAoa, false) => {
                client::run_aoa_client_loop(config, event_tx, client_shutdown).await
            }
            (ConnectTransport::UsbAdb { .. }, true) => {
                client::run_client_with_reconnect(
                    config,
                    ReconnectConfig::default(),
                    event_tx,
                    client_shutdown,
                    move |_attempt| {
                        let serial = reconnect_serial.clone();
                        async move {
                            tokio::task::spawn_blocking(move || {
                                adb::setup_adb_forward(
                                    serial.as_deref(),
                                    reconnect_port,
                                    reconnect_port,
                                )
                            })
                            .await
                            .map_err(|e| format!("ADB forward task failed: {e}"))?
                            .map(|_| ())
                            .map_err(|e| format!("ADB error: {e}"))
                        }
                    },
                )
                .await
            }
            (ConnectTransport::Wifi { .. }, true) => {
                client::run_client_with_reconnect(
                    config,
                    ReconnectConfig::default(),
                    event_tx,
                    client_shutdown,
                    |_attempt| async { Ok(()) },
                )
                .await
            }
            (ConnectTransport::UsbAdb { .. } | ConnectTransport::Wifi { .. }, false) => {
                client::run_client_loop(config, event_tx, client_shutdown).await
            }
        }
    });

    // Handle Ctrl+C for clean shutdown
    let sig_shutdown = shutdown.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            info!("Received Ctrl+C interrupt, shutting down connection...");
            sig_shutdown.store(true, Ordering::Relaxed);
        }
    });

    // Event consumption loop
    let mut active_sender: Option<ClientSender> = None;
    let mut last_keyframe_req: Option<Instant> = None;

    loop {
        tokio::select! {
            maybe_event = event_rx.recv() => {
                let Some(event) = maybe_event else {
                    break;
                };
                match event {
                    ClientEvent::Connected(sender) => {
                        if args.mute_mic {
                            let s = sender.clone();
                            let enabled = !args.no_vmic;
                            tokio::spawn(async move {
                                if let Err(e) = s
                                    .send_cmd(ControlCmd::set_audio_state(enabled, true))
                                    .await
                                {
                                    warn!(error = %e, "Failed to send initial mute state command");
                                }
                            });
                        }
                        active_sender = Some(sender);
                    }
                    ClientEvent::PairingCode(code) => {
                        println!(
                            "\nApprove this PC on your phone. Tap Allow only if it shows code {code}.\n"
                        );
                    }
                    ClientEvent::Hello(hello) => {
                        if !args.no_vmic {
                            let muted = args.mute_mic || hello.active_state.audio_muted;
                            audio_sender.set_state(hello.active_state.audio_enabled, muted);
                        }
                        print_device_banner(&hello);
                    }
                    ClientEvent::Stats(stats) => {
                        print_stats(&stats);
                    }
                    ClientEvent::VideoConfig {
                        payload_len,
                        payload,
                        header,
                    } => {
                        info!(payload_len, "Received VIDEO_CONFIG SPS/PPS parameters");
                        if let Some(ref mut file) = dump_file {
                            file.write_all(&payload)
                                .await
                                .context("Failed to write VIDEO_CONFIG to dump file")?;
                            dumped_bytes += payload.len() as u64;
                        }
                        if let Err(e) = decoder_sender.push_config(header.pts_us, payload) {
                            warn!(error = %e, "Failed to push VIDEO_CONFIG to decoder worker");
                        }
                    }
                    ClientEvent::VideoFrame {
                        header, payload, ..
                    } => {
                        if let Some(ref mut file) = dump_file {
                            file.write_all(&payload)
                                .await
                                .context("Failed to write VIDEO_FRAME to dump file")?;
                            dumped_bytes += payload.len() as u64;
                        }
                        match decoder_sender.push_frame_with_flags(
                            header.pts_us,
                            header.flags,
                            payload,
                        ) {
                            Ok(true) => {}
                            Ok(false) => {
                                maybe_request_keyframe(
                                    active_sender.as_ref(),
                                    &mut last_keyframe_req,
                                    KeyframeRequestReason::FrameDropped,
                                );
                            }
                            Err(e) => {
                                warn!(error = %e, "Failed to push VIDEO_FRAME to decoder worker");
                            }
                        }
                    }
                    ClientEvent::AudioConfig { config, .. } => {
                        if let Err(e) = audio_sender.push_config(config) {
                            warn!(error = %e, "Failed to push AUDIO_CONFIG to audio worker");
                        }
                    }
                    ClientEvent::AudioFrame {
                        header, payload, ..
                    } => {
                        if let Err(e) = audio_sender.push_frame(header.pts_us, payload) {
                            warn!(error = %e, "Failed to push AUDIO_FRAME to audio worker");
                        }
                    }
                    ClientEvent::ControlAck(ack) => {
                        if let Some(ref st) = ack.active_state
                            && !args.no_vmic
                        {
                            audio_sender.set_state(st.audio_enabled, st.audio_muted);
                        }
                        if ack.ok {
                            info!("Camera control acknowledged by device");
                        } else {
                            warn!(error = ?ack.error, "Camera control rejected by device");
                        }
                    }
                    ClientEvent::Reconnecting {
                        attempt,
                        reason,
                        retry_in,
                    } => {
                        active_sender = None;
                        decoder_sender.enter_standby();
                        warn!(
                            attempt,
                            retry_secs = retry_in.as_secs_f64(),
                            reason = %reason,
                            "Connection lost; switched virtual camera to Standby Frame mode and retrying"
                        );
                    }
                    ClientEvent::Disconnected(reason) => {
                        warn!(reason = %reason, "Disconnected from CamCraft sender");
                        break;
                    }
                }
            }
            Some(reason) = kf_async_rx.recv() => {
                maybe_request_keyframe(
                    active_sender.as_ref(),
                    &mut last_keyframe_req,
                    reason,
                );
            }
        }
    }

    shutdown.store(true, Ordering::Relaxed);
    let client_result = client_handle.await;

    // Gracefully terminate decoder and audio worker threads
    decoder_sender.stop();
    decoder_running.store(false, Ordering::Relaxed);
    if let Err(e) = decoder_handle.join() {
        warn!("Decoder worker thread join error: {:?}", e);
    }
    audio_running.store(false, Ordering::Relaxed);
    audio_sender.stop();
    if let Err(e) = audio_handle.join() {
        warn!("Audio worker thread join error: {:?}", e);
    }

    if let (Some(mut file), Some(path)) = (dump_file, args.dump_h264.as_ref()) {
        file.flush()
            .await
            .context("Failed to flush H.264 dump file")?;
        info!(
            dumped_bytes,
            path = %path.display(),
            "H.264 stream dumped successfully (playable with `ffplay <path>`)"
        );
    }

    if matches!(transport, ConnectTransport::UsbAdb { .. }) {
        let _ = adb::remove_adb_forward(args.serial.as_deref(), args.port);
    }

    if let Ok(Err(ClientError::UsbAoa(UsbAoaError::PermissionDenied(path)))) = client_result {
        eprintln!(
            "USB permission denied on '{}'. Install `packaging/linux/70-camcraft-aoa.rules` into /etc/udev/rules.d/ or choose 'Allow USB access' in `camcraft-gui`.",
            path.display()
        );
    }

    info!("CamCraft CLI connection session ended");
    Ok(())
}

fn maybe_request_keyframe(
    sender: Option<&ClientSender>,
    last_req: &mut Option<Instant>,
    reason: KeyframeRequestReason,
) {
    let Some(sender) = sender else {
        return;
    };
    let now = Instant::now();
    if last_req.is_some_and(|prev| now.saturating_duration_since(prev) < KEYFRAME_REQUEST_COOLDOWN)
    {
        return;
    }
    *last_req = Some(now);
    let sender = sender.clone();
    info!(?reason, "Requesting IDR keyframe from Android sender");
    tokio::spawn(async move {
        if let Err(e) = sender.send_cmd(ControlCmd::RequestKeyframe).await {
            warn!(error = %e, "Failed to send RequestKeyframe command");
        }
    });
}

async fn run_discover(timeout_secs: u64) -> Result<()> {
    println!(
        "Scanning local network for CamCraft devices (_camcraft._tcp.local.) for {timeout_secs}s..."
    );
    let (async_tx, mut async_rx) = mpsc::unbounded_channel::<DiscoveryEvent>();
    let mut scanner = MdnsScanner::start_with_handler(move |ev| {
        let _ = async_tx.send(ev);
    })
    .context("Failed to start mDNS scanner")?;

    let mut known: BTreeMap<String, DiscoveredDevice> = BTreeMap::new();
    let deadline = tokio::time::sleep(Duration::from_secs(timeout_secs));
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            _ = &mut deadline => break,
            _ = tokio::signal::ctrl_c() => {
                info!("mDNS discovery interrupted via Ctrl+C");
                break;
            }
            maybe_ev = async_rx.recv() => {
                let Some(ev) = maybe_ev else {
                    break;
                };
                match ev {
                    DiscoveryEvent::Found(dev) => {
                        let ver = dev
                            .protocol_version
                            .map_or_else(|| "?".to_owned(), |v| format!("v{v}"));
                        println!(
                            "  [+] {} -> {} (host: {}, protocol: {})",
                            dev.device_name,
                            dev.endpoint(),
                            dev.hostname,
                            ver
                        );
                        known.insert(dev.service_fullname.clone(), dev);
                    }
                    DiscoveryEvent::Removed { service_fullname } => {
                        println!("  [-] Removed: {service_fullname}");
                        known.remove(&service_fullname);
                    }
                }
            }
        }
    }

    scanner.stop();

    if known.is_empty() {
        println!("No CamCraft devices discovered on the local network.");
    } else {
        println!("\nDiscovered {} CamCraft device(s):", known.len());
        for dev in known.values() {
            println!(
                "  • {} — {} (connect via: camcraft-cli connect --wifi {})",
                dev.device_name,
                dev.endpoint(),
                dev.endpoint()
            );
        }
    }

    Ok(())
}

async fn run_update(check_only: bool) -> Result<()> {
    let config = UpdateConfig::default();
    println!(
        "Checking {} for updates (installed: v{})...",
        config.repo, config.current_version
    );

    let outcome = tokio::task::spawn_blocking(move || updater::check_for_update(&config))
        .await
        .context("Update check task panicked")?
        .context("Failed to check for updates")?;

    let release = match outcome {
        UpdateCheckOutcome::UpToDate {
            current_version,
            latest_version,
        } => {
            println!(
                "CamCraft v{current_version} is already up to date (latest: {latest_version})."
            );
            return Ok(());
        }
        UpdateCheckOutcome::UpdateAvailable(info) => info,
    };

    println!(
        "Update available: v{} ({})",
        release.version, release.asset_name
    );
    if !release.release_notes.trim().is_empty() {
        println!("\nRelease Notes:\n{}\n", release.release_notes.trim());
    }

    if check_only {
        println!(
            "Run `camcraft-cli update` without `--check` to download and install v{}.",
            release.version
        );
        return Ok(());
    }

    let install_outcome = tokio::task::spawn_blocking(move || {
        let mut last_pct: u32 = 0;
        let bin_name = if cfg!(target_os = "windows") {
            "camcraft-cli.exe"
        } else {
            "camcraft-cli"
        };
        updater::download_and_install_update(&release, bin_name, |prog| {
            let total = prog.total_bytes.max(1);
            let pct = ((prog.downloaded_bytes.saturating_mul(100)) / total) as u32;
            if pct >= last_pct + 10 || pct == 100 {
                last_pct = pct;
                println!(
                    "  Downloading... {pct}% ({:.1} / {:.1} MB)",
                    prog.downloaded_bytes as f64 / (1024.0 * 1024.0),
                    total as f64 / (1024.0 * 1024.0)
                );
            }
        })
    })
    .await
    .context("Update install task panicked")?
    .context("Failed to install update")?;

    println!("{}", format_update_outcome(&install_outcome));

    Ok(())
}

fn format_update_outcome(install_outcome: &updater::InstallOutcome) -> String {
    match &install_outcome.action {
        InstallAction::ReplacedInPlace => {
            let mut msg = format!(
                "Successfully updated {} to v{}.",
                install_outcome.binary_path.display(),
                install_outcome.version
            );
            if install_outcome.sibling_updated {
                msg.push_str(
                    "\nSibling `camcraft-gui` binary in the same folder was also updated.",
                );
            }
            msg
        }
        InstallAction::DownloadedPackage {
            package_path,
            install_command,
        } => format!(
            "Downloaded verified v{} package to: {}\nInstall it by running:\n  {}",
            install_outcome.version,
            package_path.display(),
            install_command
        ),
    }
}

/// Formats and logs the device capability banner upon receiving `CONTROL_HELLO`.
fn print_device_banner(hello: &ControlHello) {
    println!("\n╔════════════════════════════════════════════════════════════════╗");
    println!("║                 CamCraft Android Connected                     ║");
    println!("╠════════════════════════════════════════════════════════════════╣");
    println!("  Device Name      : {}", hello.device_name);
    println!("  Protocol Version : v{}", hello.protocol_version);
    println!("  Available Cameras: {}", hello.cameras.len());
    for cam in &hello.cameras {
        println!("    ├─ [{}] {} (facing: {})", cam.id, cam.label, cam.facing);
        let res_strs: Vec<String> = cam
            .resolutions
            .iter()
            .map(|r| format!("{}x{}@{}fps", r.width, r.height, r.max_fps))
            .collect();
        println!("    │    Resolutions : {}", res_strs.join(", "));
        println!(
            "    │    Max Zoom    : {:.1}x | EV: [{:.1}, {:.1}] | Flash: {}",
            cam.max_zoom,
            cam.ev_range.0,
            cam.ev_range.1,
            if cam.has_flash { "Yes" } else { "No" }
        );
    }
    println!("  Active State:");
    println!(
        "    Camera {} | {}x{} @ {} FPS | Bitrate: {} kbps",
        hello.active_state.camera_id,
        hello.active_state.width,
        hello.active_state.height,
        hello.active_state.fps,
        hello.active_state.bitrate_kbps
    );
    println!(
        "    Zoom: {:.1}x | EV: {:.1} | Torch: {} | Audio: {}",
        hello.active_state.zoom_ratio,
        hello.active_state.exposure_ev,
        if hello.active_state.torch_on {
            "ON"
        } else {
            "OFF"
        },
        if hello.active_state.audio_enabled {
            "Enabled"
        } else {
            "Disabled"
        }
    );
    println!("╚════════════════════════════════════════════════════════════════╝\n");
}

/// Formats and logs the periodic 1-second streaming metrics.
fn print_stats(stats: &StreamStats) {
    let mb = stats.total_video_bytes as f64 / (1024.0 * 1024.0);
    println!(
        "[STATS] FPS: {:>5.1} | Bitrate: {:>6.2} Mbps | RTT: {:>5.2} ms | Total: {:>6} frames ({:.2} MB) | Keyframes: {}",
        stats.fps, stats.bitrate_mbps, stats.rtt_ms, stats.total_frames, mb, stats.keyframe_count
    );
    if let Some(l) = &stats.latency {
        let ms = |value: Option<f64>| value.map_or("unknown".to_owned(), |v| format!("{v:.1}"));
        let camera_ms = l.phone.and_then(|p| p.camera_ms);
        let encode_label = if l.phone.is_some() && camera_ms.is_none() {
            "Camera+encode"
        } else {
            "Encode"
        };
        println!(
            "[LATENCY] Total: {:.1} ms (±{:.1}, max {:.1}) | Without camera: {} | Camera: {} | {encode_label}: {} | Phone send: {} | Network: {} | Decode: {:.1} | Virtual camera: {:.1}",
            l.total_ms,
            l.clock_error_ms,
            l.max_total_ms,
            ms(l.added_ms()),
            ms(camera_ms),
            ms(l.phone.map(|p| p.encode_ms)),
            ms(l.phone.map(|p| p.send_ms)),
            ms(l.phone.map(|p| p.network_ms)),
            l.decode_ms,
            l.output_ms
        );
    }
}

fn run_status() {
    info!(
        version = env!("CARGO_PKG_VERSION"),
        protocol_version = camcraft_protocol::PROTOCOL_VERSION,
        default_port = camcraft_protocol::DEFAULT_PORT,
        os = std::env::consts::OS,
        "CamCraft CLI receiver ready"
    );

    #[cfg(target_os = "windows")]
    {
        println!("CamCraft v{} (Windows)", env!("CARGO_PKG_VERSION"));
        println!(
            "  Protocol Version : v{} (default port {})",
            camcraft_protocol::PROTOCOL_VERSION,
            camcraft_protocol::DEFAULT_PORT
        );
        let dshow_ok = is_camcraft_dshow_registered();
        let obs_ok = is_obs_vcam_installed();
        println!(
            "  Virtual Camera   : CamCraft DirectShow = {} | OBS Virtual Camera = {}",
            if dshow_ok {
                "Registered"
            } else {
                "Not registered (run `camcraft-cli register-vcam`)"
            },
            if obs_ok { "Installed" } else { "Not found" }
        );

        match adb::list_devices() {
            Ok(devices) => {
                if devices.is_empty() {
                    println!("  ADB Devices      : None connected");
                } else {
                    let list: Vec<String> = devices
                        .iter()
                        .map(|d| format!("{} ({:?})", d.serial, d.state))
                        .collect();
                    println!("  ADB Devices      : {}", list.join(", "));
                }
            }
            Err(err) => {
                println!("  ADB Devices      : Unavailable ({err})");
            }
        }

        let audio_devices = list_audio_output_devices();
        println!("  WASAPI Audio Out : {} device(s)", audio_devices.len());
        for dev in audio_devices {
            let mut tags = Vec::new();
            if dev.is_virtual_cable {
                tags.push("Virtual Cable");
            }
            if dev.is_default {
                tags.push("Default");
            }
            if tags.is_empty() {
                println!("    - {}", dev.name);
            } else {
                println!("    - {} [{}]", dev.name, tags.join(", "));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_connect_defaults_to_usb_aoa_and_auto_vcam_backend() {
        let cli = Cli::try_parse_from(["camcraft-cli", "connect"]).expect("parse defaults");
        let Command::Connect(args) = cli.command else {
            panic!("expected Connect command");
        };
        assert_eq!(args.vcam_backend, VcamBackendMode::Auto);
        let expected_default = if cfg!(target_os = "windows") {
            ConnectTransport::UsbAdb {
                endpoint: format!("127.0.0.1:{}", camcraft_protocol::DEFAULT_PORT),
            }
        } else {
            ConnectTransport::UsbAoa
        };
        assert_eq!(resolve_connect_transport(&args), expected_default);

        let cli_usb =
            Cli::try_parse_from(["camcraft-cli", "connect", "--usb"]).expect("parse --usb");
        let Command::Connect(args_usb) = cli_usb.command else {
            panic!("expected Connect command");
        };
        assert_eq!(resolve_connect_transport(&args_usb), expected_default);
    }

    #[test]
    fn cli_connect_adb_flag_selects_legacy_adb_transport() {
        let cli_usb_adb = Cli::try_parse_from([
            "camcraft-cli",
            "connect",
            "--usb",
            "--adb",
            "--port",
            "9877",
        ])
        .expect("parse --usb --adb");
        let Command::Connect(args) = cli_usb_adb.command else {
            panic!("expected Connect command");
        };
        assert_eq!(
            resolve_connect_transport(&args),
            ConnectTransport::UsbAdb {
                endpoint: "127.0.0.1:9877".to_owned(),
            }
        );

        let cli_adb_only =
            Cli::try_parse_from(["camcraft-cli", "connect", "--adb"]).expect("parse --adb");
        let Command::Connect(args_only) = cli_adb_only.command else {
            panic!("expected Connect command");
        };
        assert_eq!(
            resolve_connect_transport(&args_only),
            ConnectTransport::UsbAdb {
                endpoint: "127.0.0.1:9876".to_owned(),
            }
        );
    }

    #[test]
    fn cli_connect_wifi_and_vcam_backend_flags_parse_properly() {
        let cli = Cli::try_parse_from([
            "camcraft-cli",
            "connect",
            "--wifi",
            "192.168.1.42",
            "--vcam-backend",
            "pipewire",
        ])
        .expect("parse --wifi + --vcam-backend");
        let Command::Connect(args) = cli.command else {
            panic!("expected Connect command");
        };
        assert_eq!(args.vcam_backend, VcamBackendMode::PipeWire);
        assert_eq!(
            resolve_connect_transport(&args),
            ConnectTransport::Wifi {
                endpoint: "192.168.1.42:9876".to_owned(),
            }
        );

        let cli_v4l2 = Cli::try_parse_from([
            "camcraft-cli",
            "connect",
            "--host",
            "10.0.0.5:9000",
            "--vcam-backend",
            "v4l2",
        ])
        .expect("parse --host + v4l2");
        let Command::Connect(args_v4l2) = cli_v4l2.command else {
            panic!("expected Connect command");
        };
        assert_eq!(args_v4l2.vcam_backend, VcamBackendMode::V4l2);
        assert_eq!(
            resolve_connect_transport(&args_v4l2),
            ConnectTransport::Wifi {
                endpoint: "10.0.0.5:9000".to_owned(),
            }
        );

        assert!(
            Cli::try_parse_from(["camcraft-cli", "connect", "--vcam-backend", "invalid"]).is_err()
        );

        let cli_win = Cli::try_parse_from([
            "camcraft-cli",
            "connect",
            "--vcam-backend",
            "dshow",
            "--vmic-device",
            "CABLE Input (VB-Audio Virtual Cable)",
        ])
        .expect("parse --vcam-backend dshow + --vmic-device");
        let Command::Connect(args_win) = cli_win.command else {
            panic!("expected Connect command");
        };
        assert_eq!(args_win.vcam_backend, VcamBackendMode::DirectShow);
        assert_eq!(
            args_win.vmic_device.as_deref(),
            Some("CABLE Input (VB-Audio Virtual Cable)")
        );

        let cli_obs = Cli::try_parse_from(["camcraft-cli", "connect", "--vcam-backend", "obs"])
            .expect("parse --vcam-backend obs");
        let Command::Connect(args_obs) = cli_obs.command else {
            panic!("expected Connect command");
        };
        assert_eq!(args_obs.vcam_backend, VcamBackendMode::ObsVirtualCam);
    }

    #[test]
    fn format_update_outcome_handles_downloaded_package_cleanly() {
        let pkg = updater::InstallOutcome {
            version: "0.2.0".to_owned(),
            binary_path: PathBuf::from("/home/user/.cache/camcraft/updates/camcraft-0.2.0-1.x86_64.rpm"),
            sibling_updated: false,
            action: InstallAction::DownloadedPackage {
                package_path: PathBuf::from("/home/user/.cache/camcraft/updates/camcraft-0.2.0-1.x86_64.rpm"),
                install_command: "sudo dnf install -y /home/user/.cache/camcraft/updates/camcraft-0.2.0-1.x86_64.rpm".to_owned(),
            },
        };
        let rendered = format_update_outcome(&pkg);
        assert!(rendered.contains("Downloaded verified v0.2.0 package"));
        assert!(rendered.contains("sudo dnf install -y"));
        assert!(!rendered.contains("Successfully updated"));
    }
}
