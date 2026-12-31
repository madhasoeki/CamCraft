//! Asynchronous TCP receiver client for CamCraft desktop.
//!
//! Handles connection to the Android sender over USB ADB tunnel or Wi-Fi LAN,
//! decodes CCFT v1 packet frames, sends periodic heartbeat pings, measures RTT latency,
//! and tracks real-time video frame rate and network bitrate metrics.

use std::collections::VecDeque;
use std::future::Future;
use std::net::{SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::{Bytes, BytesMut};
use camcraft_protocol::{
    AudioConfigPayload, ControlAck, ControlCmd, ControlHello, Packet, PacketHeader, PacketType,
    PairChallenge, PairReveal, PairStatus, ProtocolError,
};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
#[cfg(target_os = "linux")]
use tokio::net::TcpSocket;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tracing::{debug, error, info, warn};

use crate::latency::{LatencyBreakdown, LatencyTracker};
use crate::pairing::{self, PairingError, PairingHandshake};
use crate::usb_aoa::UsbAoaError;

/// Commands kept while the phone has not opened the session yet. Senders wait once this and the
/// command channel are full.
const MAX_HELD_COMMANDS: usize = 32;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Default read inactivity / heartbeat timeout before considering a connection dead.
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// How long to wait for the phone's first data over USB AOA. Android asks the user which app may use
/// the accessory, and nothing arrives until they answer.
#[cfg(target_os = "linux")]
const AOA_FIRST_DATA_TIMEOUT: Duration = Duration::from_secs(30);

/// Default interval between automatic reconnection attempts after unexpected drops.
pub const DEFAULT_RECONNECT_INTERVAL: Duration = Duration::from_secs(2);

/// Errors encountered in client networking and packet processing.
#[derive(Debug, Error)]
pub enum ClientError {
    /// Network I/O failure.
    #[error("Network I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Protocol framing or serialization violation.
    #[error("Protocol error: {0}")]
    Protocol(#[from] ProtocolError),

    /// JSON serialization/deserialization failure.
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    /// Connection was terminated by the remote peer.
    #[error("Connection closed by remote sender")]
    ConnectionClosed,

    /// No packets or heartbeats were received within the read timeout window.
    #[error("Connection timed out (no data received for {:.1}s)", .0.as_secs_f64())]
    HeartbeatTimeout(Duration),

    /// Channel send failure (internal pipeline issue).
    #[error("Internal pipeline channel error: {0}")]
    Channel(String),

    /// USB AOA v1 transport failure.
    #[error("USB AOA error: {0}")]
    UsbAoa(#[from] crate::usb_aoa::UsbAoaError),

    /// Wi-Fi pairing did not complete.
    #[error(transparent)]
    Pairing(#[from] PairingError),
}

impl ClientError {
    /// True when retrying needs the user, so the reconnect loop must stop (`docs/PROTOCOL.md` §6.5).
    const fn stops_reconnect(&self) -> bool {
        matches!(self, Self::Pairing(e) if !matches!(e, PairingError::PhoneBusy))
    }
}

/// Real-time streaming metrics aggregated over a 1-second sliding window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StreamStats {
    /// Instantaneous frame rate (frames per second).
    pub fps: f64,
    /// Instantaneous network throughput (Megabits per second).
    pub bitrate_mbps: f64,
    /// Round-Trip Time latency measured via HEARTBEAT_PING/PONG in milliseconds.
    pub rtt_ms: f64,
    /// Cumulative count of received video frames.
    pub total_frames: u64,
    /// Cumulative payload bytes received for video frames.
    pub total_video_bytes: u64,
    /// Count of received IDR keyframes.
    pub keyframe_count: u64,
    /// Latency per stage; `None` until measured or if the phone does not report its timing.
    pub latency: Option<LatencyBreakdown>,
}

impl Default for StreamStats {
    fn default() -> Self {
        Self {
            fps: 0.0,
            bitrate_mbps: 0.0,
            rtt_ms: 0.0,
            total_frames: 0,
            total_video_bytes: 0,
            keyframe_count: 0,
            latency: None,
        }
    }
}

/// Events dispatched by the client receiver loop.
#[derive(Debug, Clone)]
pub enum ClientEvent {
    /// TCP connection established with an outbound command sender handle.
    Connected(ClientSender),
    /// The phone asks its user to approve this PC; show this code so they can compare it.
    PairingCode(String),
    /// Initial device discovery message containing camera sensors and current state.
    Hello(ControlHello),
    /// Video frame packet received.
    VideoFrame {
        header: PacketHeader,
        payload_len: usize,
        payload: Bytes,
    },
    /// Video codec configuration (SPS/PPS parameter sets).
    VideoConfig {
        header: PacketHeader,
        payload_len: usize,
        payload: Bytes,
    },
    /// Audio stream configuration (`0x03`).
    AudioConfig {
        header: PacketHeader,
        payload_len: usize,
        config: AudioConfigPayload,
    },
    /// Audio sample packet (`0x04`).
    AudioFrame {
        header: PacketHeader,
        payload_len: usize,
        payload: Bytes,
    },
    /// Control command acknowledgment.
    ControlAck(ControlAck),
    /// Periodic 1-second streaming metrics update.
    Stats(StreamStats),
    /// Unexpected drop detected; automatic reconnect scheduled.
    Reconnecting {
        attempt: u32,
        reason: String,
        retry_in: Duration,
    },
    /// Disconnection event with reason description.
    Disconnected(String),
}

/// Computes the current Unix timestamp in microseconds.
#[must_use]
pub fn current_time_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

/// Configuration options for the TCP receiver client.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// Remote address (e.g. `127.0.0.1:9876` or `192.168.1.100:9876`).
    pub endpoint: String,
    /// Optional network interface name (e.g. `"wlp2s0"`) to bind outbound TCP connection.
    pub interface: Option<String>,
    /// Heartbeat ping interval (defaults to 1 second).
    pub ping_interval: Duration,
    /// Read inactivity timeout before considering a silent link dropped (defaults to 5 seconds).
    pub read_timeout: Duration,
    /// Initial read buffer capacity in bytes (defaults to 256 KiB).
    pub read_buffer_capacity: usize,
    /// Directory of this PC's pairing key (defaults to the per-user data directory).
    pub identity_dir: Option<PathBuf>,
    /// Latency samples; give the decoder worker a clone to complete the measurement.
    pub latency: LatencyTracker,
}

impl ClientConfig {
    /// Creates configuration for the default loopback USB tunnel endpoint.
    #[must_use]
    pub fn usb_default() -> Self {
        Self {
            endpoint: format!("127.0.0.1:{}", camcraft_protocol::DEFAULT_PORT),
            interface: None,
            ping_interval: Duration::from_secs(1),
            read_timeout: DEFAULT_READ_TIMEOUT,
            read_buffer_capacity: 262_144,
            identity_dir: None,
            latency: LatencyTracker::default(),
        }
    }

    /// Creates configuration for a custom endpoint string.
    #[must_use]
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            interface: None,
            ping_interval: Duration::from_secs(1),
            read_timeout: DEFAULT_READ_TIMEOUT,
            read_buffer_capacity: 262_144,
            identity_dir: None,
            latency: LatencyTracker::default(),
        }
    }

    /// Pins outbound TCP connection attempts to a specific OS network interface (`SO_BINDTODEVICE`).
    #[must_use]
    pub fn with_interface(mut self, iface: impl Into<String>) -> Self {
        let trimmed = iface.into().trim().to_owned();
        self.interface = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        self
    }
}

/// Configuration for automatic client reconnection after unexpected drops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectConfig {
    /// Delay between reconnection attempts (defaults to 2 seconds).
    pub retry_interval: Duration,
    /// Whether to retry if the initial connection fails before `CONTROL_HELLO`.
    pub reconnect_on_initial_failure: bool,
}

impl Default for ReconnectConfig {
    fn default() -> Self {
        Self {
            retry_interval: DEFAULT_RECONNECT_INTERVAL,
            reconnect_on_initial_failure: false,
        }
    }
}

/// Asynchronous handle to send commands to the connected Android device.
#[derive(Debug, Clone)]
pub struct ClientSender {
    tx: mpsc::Sender<Packet>,
    ping_tx: mpsc::Sender<Packet>,
}

impl ClientSender {
    /// Queues a [`ControlCmd`] for the Android sender, waiting if the command queue is full.
    pub async fn send_cmd(&self, cmd: ControlCmd) -> Result<(), ClientError> {
        let packet = Packet::control_cmd(current_time_us(), &cmd)?;
        self.tx
            .send(packet)
            .await
            .map_err(|e| ClientError::Channel(e.to_string()))
    }

    /// Queues a manual heartbeat ping independently of pending commands.
    pub async fn send_ping(&self) -> Result<(), ClientError> {
        let packet = Packet::heartbeat_ping(current_time_us());
        self.ping_tx
            .send(packet)
            .await
            .map_err(|e| ClientError::Channel(e.to_string()))
    }
}

/// Connects to the Android device, establishes bidirectional CCFT v1 streaming,
/// runs heartbeat and stats loops, and forwards events to `event_tx`.
pub async fn run_client_loop(
    config: ClientConfig,
    event_tx: mpsc::Sender<ClientEvent>,
    shutdown: Arc<AtomicBool>,
) -> Result<(), ClientError> {
    run_client_loop_inner(&config, event_tx, shutdown, None, true).await
}

/// Runs [`run_client_loop`] with an automatic reconnect loop on unexpected disconnections.
///
/// Invokes `before_reconnect(attempt)` before each retry attempt (e.g. to refresh `adb forward`
/// on USB connections) and emits [`ClientEvent::Reconnecting`] until the device reconnects or
/// `shutdown` is signaled.
pub async fn run_client_with_reconnect<F, Fut>(
    config: ClientConfig,
    reconnect: ReconnectConfig,
    event_tx: mpsc::Sender<ClientEvent>,
    shutdown: Arc<AtomicBool>,
    before_reconnect: F,
) -> Result<(), ClientError>
where
    F: FnMut(u32) -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    run_reconnect_loop(
        reconnect,
        &event_tx,
        &shutdown,
        before_reconnect,
        |hello_seen| {
            let config = config.clone();
            let event_tx = event_tx.clone();
            let shutdown = shutdown.clone();
            async move {
                run_client_loop_inner(
                    &config,
                    event_tx,
                    shutdown,
                    Some(hello_seen.as_ref()),
                    false,
                )
                .await
            }
        },
    )
    .await
}

/// Connects to the Android device directly over USB AOA v1 (no ADB required),
/// establishes bidirectional CCFT v1 streaming, and forwards events to `event_tx`.
pub async fn run_aoa_client_loop(
    config: ClientConfig,
    event_tx: mpsc::Sender<ClientEvent>,
    shutdown: Arc<AtomicBool>,
) -> Result<(), ClientError> {
    run_aoa_client_loop_inner(&config, event_tx, shutdown, None, true).await
}

/// Runs [`run_aoa_client_loop`] with an automatic reconnect loop on unexpected disconnections.
pub async fn run_aoa_client_with_reconnect(
    config: ClientConfig,
    reconnect: ReconnectConfig,
    event_tx: mpsc::Sender<ClientEvent>,
    shutdown: Arc<AtomicBool>,
) -> Result<(), ClientError> {
    run_reconnect_loop(
        reconnect,
        &event_tx,
        &shutdown,
        |_| async { Ok(()) },
        |hello_seen| {
            let config = config.clone();
            let event_tx = event_tx.clone();
            let shutdown = shutdown.clone();
            async move {
                run_aoa_client_loop_inner(
                    &config,
                    event_tx,
                    shutdown,
                    Some(hello_seen.as_ref()),
                    false,
                )
                .await
            }
        },
    )
    .await
}

async fn run_reconnect_loop<B, BFut, C, CFut>(
    reconnect: ReconnectConfig,
    event_tx: &mpsc::Sender<ClientEvent>,
    shutdown: &Arc<AtomicBool>,
    mut before_reconnect: B,
    mut run_once: C,
) -> Result<(), ClientError>
where
    B: FnMut(u32) -> BFut,
    BFut: Future<Output = Result<(), String>>,
    C: FnMut(Arc<AtomicBool>) -> CFut,
    CFut: Future<Output = Result<(), ClientError>>,
{
    let mut established_once = false;
    let mut attempt: u32 = 0;

    loop {
        if shutdown.load(Ordering::Relaxed) {
            return Ok(());
        }

        if attempt > 0 {
            if !sleep_until_retry_or_shutdown(reconnect.retry_interval, shutdown).await {
                return Ok(());
            }

            if let Err(reason) = before_reconnect(attempt).await {
                if shutdown.load(Ordering::Relaxed) {
                    return Ok(());
                }
                attempt = attempt.saturating_add(1);
                let _ = event_tx
                    .send(ClientEvent::Reconnecting {
                        attempt,
                        reason,
                        retry_in: reconnect.retry_interval,
                    })
                    .await;
                continue;
            }
        }

        let hello_seen = Arc::new(AtomicBool::new(false));
        let res = run_once(hello_seen.clone()).await;

        match res {
            Ok(()) => return Ok(()),
            Err(err) => {
                if shutdown.load(Ordering::Relaxed) {
                    return Ok(());
                }

                if hello_seen.load(Ordering::Relaxed) {
                    established_once = true;
                    attempt = 1;
                } else if !err.stops_reconnect()
                    && (established_once || reconnect.reconnect_on_initial_failure)
                {
                    attempt = attempt.saturating_add(1).max(1);
                } else {
                    let _ = event_tx
                        .send(ClientEvent::Disconnected(err.to_string()))
                        .await;
                    return Err(err);
                }

                let _ = event_tx
                    .send(ClientEvent::Reconnecting {
                        attempt,
                        reason: err.to_string(),
                        retry_in: reconnect.retry_interval,
                    })
                    .await;
            }
        }
    }
}

async fn sleep_until_retry_or_shutdown(duration: Duration, shutdown: &AtomicBool) -> bool {
    let deadline = Instant::now() + duration;
    while !shutdown.load(Ordering::Relaxed) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return true;
        }
        tokio::time::sleep(remaining.min(Duration::from_millis(50))).await;
    }
    false
}

async fn wait_for_shutdown(shutdown: &AtomicBool) {
    while !shutdown.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn run_client_loop_inner(
    config: &ClientConfig,
    event_tx: mpsc::Sender<ClientEvent>,
    shutdown: Arc<AtomicBool>,
    hello_seen: Option<&AtomicBool>,
    emit_disconnected: bool,
) -> Result<(), ClientError> {
    info!(
        endpoint = %config.endpoint,
        interface = ?config.interface,
        "Connecting to CamCraft Android sender"
    );
    let dial_res = tokio::select! {
        res = connect_tcp(
            &config.endpoint,
            config.interface.as_deref(),
            CONNECT_TIMEOUT,
        ) => res,
        () = wait_for_shutdown(&shutdown) => return Ok(()),
    };
    if shutdown.load(Ordering::Relaxed) {
        return Ok(());
    }
    let stream = dial_res?;
    stream.set_nodelay(true)?;
    info!(endpoint = %config.endpoint, "TCP connection established (TCP_NODELAY enabled)");

    let (reader, writer) = stream.into_split();
    run_client_stream_loop(
        reader,
        writer,
        config,
        event_tx,
        shutdown,
        hello_seen,
        emit_disconnected,
    )
    .await
}

#[cfg(target_os = "linux")]
async fn run_aoa_client_loop_inner(
    config: &ClientConfig,
    event_tx: mpsc::Sender<ClientEvent>,
    shutdown: Arc<AtomicBool>,
    hello_seen: Option<&AtomicBool>,
    emit_disconnected: bool,
) -> Result<(), ClientError> {
    info!("Connecting to CamCraft Android sender over USB AOA");
    let connect_shutdown = shutdown.clone();
    let conn_res = tokio::task::spawn_blocking(move || {
        crate::usb_aoa::connect_aoa_device_with_shutdown(&connect_shutdown)
    })
    .await
    .map_err(|e| ClientError::Channel(format!("USB AOA connect task failed: {e}")))?;

    if shutdown.load(Ordering::Relaxed) {
        return Ok(());
    }
    let conn = conn_res?;

    let dev_info = conn.device_info();
    info!(
        vid = %format!("{:04x}", dev_info.vid),
        pid = %format!("{:04x}", dev_info.pid),
        bus = dev_info.busnum,
        dev = dev_info.devnum,
        product = ?dev_info.product,
        "USB AOA device connected"
    );

    info!("Waiting for the phone; if it asks about the USB accessory, choose CamCraft");

    let (stream, aoa_handle) = conn.into_tokio_stream_with_handle(shutdown.clone())?;
    let (reader, writer) = stream.into_split();
    let loop_res = run_stream_loop(
        reader,
        writer,
        config,
        event_tx,
        shutdown,
        hello_seen,
        emit_disconnected,
        Some(AOA_FIRST_DATA_TIMEOUT),
    )
    .await;

    let _ = tokio::task::spawn_blocking(move || aoa_handle.stop_and_join()).await;
    loop_res
}

#[cfg(not(target_os = "linux"))]
async fn run_aoa_client_loop_inner(
    _config: &ClientConfig,
    event_tx: mpsc::Sender<ClientEvent>,
    _shutdown: Arc<AtomicBool>,
    _hello_seen: Option<&AtomicBool>,
    emit_disconnected: bool,
) -> Result<(), ClientError> {
    let err = ClientError::UsbAoa(crate::usb_aoa::UsbAoaError::UnsupportedPlatform);
    if emit_disconnected {
        let _ = event_tx
            .send(ClientEvent::Disconnected(err.to_string()))
            .await;
    }
    Err(err)
}

/// Packets that Android only sends once a session is open.
const fn opens_session(packet_type: PacketType) -> bool {
    !matches!(
        packet_type,
        PacketType::PairChallenge
            | PacketType::PairResponse
            | PacketType::PairReveal
            | PacketType::PairStatus
            | PacketType::HeartbeatPing
            | PacketType::HeartbeatPong
    )
}

/// Runs the bidirectional CCFT v1 read/write/heartbeat/stats session over an arbitrary
/// `AsyncRead` + `AsyncWrite` stream pair (TCP socket or USB AOA `UnixStream`).
pub async fn run_client_stream_loop<R, W>(
    reader: R,
    writer: W,
    config: &ClientConfig,
    event_tx: mpsc::Sender<ClientEvent>,
    shutdown: Arc<AtomicBool>,
    hello_seen: Option<&AtomicBool>,
    emit_disconnected: bool,
) -> Result<(), ClientError>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    run_stream_loop(
        reader,
        writer,
        config,
        event_tx,
        shutdown,
        hello_seen,
        emit_disconnected,
        None,
    )
    .await
}

/// [`run_client_stream_loop`] that can wait longer than `read_timeout` for the first data, because
/// over USB the user may still have to confirm a dialog on the phone.
#[allow(clippy::too_many_arguments)]
async fn run_stream_loop<R, W>(
    mut reader: R,
    mut writer: W,
    config: &ClientConfig,
    event_tx: mpsc::Sender<ClientEvent>,
    shutdown: Arc<AtomicBool>,
    hello_seen: Option<&AtomicBool>,
    emit_disconnected: bool,
    usb_first_data_timeout: Option<Duration>,
) -> Result<(), ClientError>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    config.latency.reset();

    // Session-scoped stop flag so a single connection drop does not mutate caller's `shutdown`.
    let session_stop = Arc::new(AtomicBool::new(false));

    // Outbound packet channels: bounded priority channels for heartbeats plus main command queue.
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<Packet>(32);
    let (pong_tx, mut pong_rx) = mpsc::channel::<Packet>(4);
    // Separate from commands: pings must continue while commands wait for the session to open.
    let (ping_tx, mut ping_rx) = mpsc::channel::<Packet>(1);
    let sender_handle = ClientSender {
        tx: cmd_tx.clone(),
        ping_tx: ping_tx.clone(),
    };
    let _ = event_tx.send(ClientEvent::Connected(sender_handle)).await;

    // Spawn outbound writer task
    let shutdown_writer = shutdown.clone();
    let stop_writer = session_stop.clone();
    // Before the phone opens the session it accepts only pairing and heartbeat packets, so
    // commands wait until its first session packet arrives.
    let (session_open_tx, mut session_open_rx) = watch::channel(false);
    let writer_task = tokio::spawn(async move {
        let mut encode_buf = BytesMut::with_capacity(1024);
        let mut session_open = false;
        let mut held = VecDeque::new();
        while !shutdown_writer.load(Ordering::Relaxed) && !stop_writer.load(Ordering::Relaxed) {
            let next_pkt = tokio::select! {
                biased;
                Some(p) = pong_rx.recv() => Some(p),
                Some(p) = ping_rx.recv() => Some(p),
                _ = session_open_rx.changed(), if !session_open => {
                    session_open = true;
                    continue;
                }
                () = std::future::ready(()), if session_open && !held.is_empty() => {
                    held.pop_front()
                }
                p = cmd_rx.recv(), if session_open || held.len() < MAX_HELD_COMMANDS => p,
            };
            let Some(packet) = next_pkt else {
                break;
            };
            if !session_open && packet.header.packet_type == PacketType::ControlCmd {
                held.push_back(packet);
                continue;
            }
            encode_buf.clear();
            packet.encode(&mut encode_buf);
            if let Err(e) = writer.write_all(&encode_buf).await {
                error!(error = %e, "Failed to write packet to network socket");
                break;
            }
            if let Err(e) = writer.flush().await {
                error!(error = %e, "Failed to flush network socket");
                break;
            }
        }
    });

    // Spawn periodic 1-second heartbeat ping task
    let ping_shutdown = shutdown.clone();
    let ping_stop = session_stop.clone();
    let ping_interval = config.ping_interval;
    let ping_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(ping_interval);
        // First tick completes immediately, skip it to avoid zero-interval ping at connect
        interval.tick().await;

        while !ping_shutdown.load(Ordering::Relaxed) && !ping_stop.load(Ordering::Relaxed) {
            interval.tick().await;
            let ping = Packet::heartbeat_ping(current_time_us());
            if ping_tx.send(ping).await.is_err() {
                break;
            }
            debug!("Sent HEARTBEAT_PING (0xFE)");
        }
    });

    // Receiver loop state
    let mut read_buf = BytesMut::with_capacity(config.read_buffer_capacity);

    let mut handshake = PairingHandshake::new();
    let mut stats = StreamStats::default();
    let mut interval_frames: u64 = 0;
    let mut interval_bytes: u64 = 0;
    let mut last_stats_tick = Instant::now();
    let mut last_activity = Instant::now();
    let mut first_data_timeout = usb_first_data_timeout;
    let mut last_rtt_ms: f64 = 0.0;
    let idle_poll = Duration::from_millis(100)
        .min(config.read_timeout)
        .max(Duration::from_millis(1));
    let mut idle_tick = tokio::time::interval(idle_poll);
    idle_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    idle_tick.tick().await;

    let loop_result: Result<(), ClientError> = async {
        loop {
            if shutdown.load(Ordering::Relaxed) {
                info!("Client shutdown requested, exiting receiver loop");
                break;
            }

            if let Some(timeout) = first_data_timeout {
                if last_activity.elapsed() >= timeout {
                    warn!(
                        timeout_secs = timeout.as_secs_f64(),
                        "Phone sent nothing over USB"
                    );
                    return Err(UsbAoaError::PhoneSilent.into());
                }
            } else if last_activity.elapsed() >= config.read_timeout {
                warn!(
                    timeout_secs = config.read_timeout.as_secs_f64(),
                    "Connection read inactivity timeout reached"
                );
                return Err(ClientError::HeartbeatTimeout(config.read_timeout));
            }

            // Check if 1-second sliding window has elapsed for stats
            let elapsed = last_stats_tick.elapsed();
            if elapsed >= Duration::from_secs(1) {
                let secs = elapsed.as_secs_f64();
                stats.fps = interval_frames as f64 / secs;
                stats.bitrate_mbps = (interval_bytes as f64 * 8.0) / (secs * 1_000_000.0);
                stats.rtt_ms = last_rtt_ms;
                stats.latency = config.latency.take_report();

                let _ = event_tx.send(ClientEvent::Stats(stats)).await;

                interval_frames = 0;
                interval_bytes = 0;
                last_stats_tick = Instant::now();
            }

            // Read available bytes from TCP socket
            tokio::select! {
                biased;
                read_res = reader.read_buf(&mut read_buf) => {
                    let n = read_res?;
                    if n == 0 {
                        info!("Remote sender closed the TCP connection");
                        return Err(ClientError::ConnectionClosed);
                    }
                    last_activity = Instant::now();
                    first_data_timeout = None;
                }
                _ = idle_tick.tick() => {
                    // Periodic wake-up to allow stats update, timeout check, and shutdown check
                    continue;
                }
            }

            // Decode all complete CCFT packets in read_buf
            while let Some(packet) = Packet::decode(&mut read_buf)? {
                if !*session_open_tx.borrow() && opens_session(packet.header.packet_type) {
                    handshake.on_session_packet()?;
                    session_open_tx.send_replace(true);
                }
                match packet.header.packet_type {
                    PacketType::ControlHello => {
                        let hello: ControlHello = packet.decode_json()?;
                        if let Some(flag) = hello_seen {
                            flag.store(true, Ordering::Relaxed);
                        }
                        info!(
                            device_name = %hello.device_name,
                            protocol_version = hello.protocol_version,
                            cameras = hello.cameras.len(),
                            "Received CONTROL_HELLO from Android device"
                        );
                        let _ = event_tx.send(ClientEvent::Hello(hello)).await;
                    }
                    PacketType::HeartbeatPong => {
                        let now_us = current_time_us();
                        let ping_pts = packet.header.pts_us;
                        let rtt_us = now_us.saturating_sub(ping_pts);
                        last_rtt_ms = rtt_us as f64 / 1000.0;
                        stats.rtt_ms = last_rtt_ms;
                        if let Some(timing) = packet.pong_timing() {
                            config.latency.on_pong(ping_pts, now_us, timing);
                        }
                        debug!(rtt_ms = %format!("{:.2}", last_rtt_ms), "Received HEARTBEAT_PONG (0xFF)");
                    }
                    PacketType::HeartbeatPing => {
                        // Respond via dedicated bounded reply path without blocking the receiver
                        // loop if outbound writes are stalled or the main command queue is full.
                        let pong = Packet::heartbeat_pong(packet.header.pts_us);
                        if let Err(err) = pong_tx.try_send(pong) {
                            debug!(
                                error = %err,
                                "Dropped HEARTBEAT_PONG because pong reply queue is full"
                            );
                        }
                    }
                    PacketType::VideoFrame => {
                        let payload_len = packet.payload.len();
                        stats.total_frames += 1;
                        stats.total_video_bytes += payload_len as u64;
                        interval_frames += 1;
                        interval_bytes += payload_len as u64;

                        if packet.header.flags.is_keyframe() {
                            stats.keyframe_count += 1;
                        }

                        let _ = event_tx
                            .send(ClientEvent::VideoFrame {
                                header: packet.header,
                                payload_len,
                                payload: packet.payload,
                            })
                            .await;
                    }
                    PacketType::VideoConfig => {
                        let payload_len = packet.payload.len();
                        info!(
                            payload_len,
                            "Received VIDEO_CONFIG (SPS/PPS parameter sets)"
                        );
                        let _ = event_tx
                            .send(ClientEvent::VideoConfig {
                                header: packet.header,
                                payload_len,
                                payload: packet.payload,
                            })
                            .await;
                    }
                    PacketType::AudioConfig => {
                        let config: AudioConfigPayload = packet.decode_json()?;
                        info!(
                            payload_len = packet.payload.len(),
                            codec = %config.codec,
                            sample_rate = config.sample_rate,
                            channels = config.channels,
                            "Received AUDIO_CONFIG"
                        );
                        let _ = event_tx
                            .send(ClientEvent::AudioConfig {
                                header: packet.header,
                                payload_len: packet.payload.len(),
                                config,
                            })
                            .await;
                    }
                    PacketType::AudioFrame => {
                        let payload_len = packet.payload.len();
                        interval_bytes += payload_len as u64;
                        let _ = event_tx
                            .send(ClientEvent::AudioFrame {
                                header: packet.header,
                                payload_len,
                                payload: packet.payload,
                            })
                            .await;
                    }
                    PacketType::ControlAck => {
                        let ack: ControlAck = packet.decode_json()?;
                        info!(ok = ack.ok, error = ?ack.error, "Received CONTROL_ACK");
                        let _ = event_tx.send(ClientEvent::ControlAck(ack)).await;
                    }
                    PacketType::ControlCmd => {
                        warn!("Received unexpected CONTROL_CMD from sender peer");
                    }
                    PacketType::PairChallenge => {
                        let challenge: PairChallenge = packet.decode_json()?;
                        let dir = config
                            .identity_dir
                            .clone()
                            .or_else(pairing::default_identity_dir);
                        let response = handshake.on_challenge(&challenge, dir.as_deref())?;
                        let response = Packet::pair_response(current_time_us(), &response)?;
                        pong_tx
                            .try_send(response)
                            .map_err(|e| ClientError::Channel(e.to_string()))?;
                        info!("Answered Wi-Fi pairing challenge");
                    }
                    PacketType::PairReveal => {
                        let reveal: PairReveal = packet.decode_json()?;
                        let code = handshake.on_reveal(&reveal)?;
                        info!("Waiting for approval on the phone");
                        let _ = event_tx.send(ClientEvent::PairingCode(code)).await;
                    }
                    PacketType::PairStatus => {
                        let status: PairStatus = packet.decode_json()?;
                        handshake.on_status(status)?;
                        info!("This PC is approved by the phone");
                    }
                    PacketType::PairResponse => {
                        warn!("Received unexpected PAIR_RESPONSE from sender peer");
                    }
                }
            }
        }

        Ok(())
    }
    .await;

    // Any other failure while the phone decides must not trigger a silent retry (§6.5).
    let loop_result = loop_result.map_err(|e| match e {
        ClientError::Pairing(_) => e,
        _ if handshake.awaiting_approval() => PairingError::Interrupted(e.to_string()).into(),
        _ => e,
    });

    // Cleanup session background tasks without modifying caller's `shutdown` flag
    session_stop.store(true, Ordering::Relaxed);
    ping_task.abort();
    writer_task.abort();
    let _ = ping_task.await;
    let _ = writer_task.await;

    if emit_disconnected && let Err(ref e) = loop_result {
        let _ = event_tx
            .send(ClientEvent::Disconnected(e.to_string()))
            .await;
    }

    loop_result
}

async fn connect_plain(endpoint: &str, timeout: Duration) -> Result<TcpStream, ClientError> {
    tokio::time::timeout(timeout, TcpStream::connect(endpoint))
        .await
        .map_err(|_| {
            ClientError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!(
                    "Connection to {endpoint} timed out after {}s",
                    timeout.as_secs()
                ),
            ))
        })?
        .map_err(ClientError::from)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
async fn connect_via_device(
    dest: SocketAddrV4,
    iface_name: &str,
    timeout: Duration,
) -> Result<TcpStream, std::io::Error> {
    let socket = TcpSocket::new_v4()?;
    socket.bind_device(Some(iface_name.as_bytes()))?;
    tokio::time::timeout(timeout, socket.connect(SocketAddr::V4(dest)))
        .await
        .map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("Connection to {dest} on {iface_name} timed out"),
            )
        })?
}

async fn connect_tcp(
    endpoint: &str,
    preferred_interface: Option<&str>,
    connect_timeout: Duration,
) -> Result<TcpStream, ClientError> {
    let addrs: Vec<SocketAddr> =
        tokio::time::timeout(connect_timeout, tokio::net::lookup_host(endpoint))
            .await
            .map_err(|_| {
                ClientError::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("DNS lookup for {endpoint} timed out"),
                ))
            })??
            .collect();

    if addrs.is_empty() {
        return Err(ClientError::Io(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!("No addresses resolved for {endpoint}"),
        )));
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Some(SocketAddr::V4(dest_v4)) = addrs.iter().copied().find(|addr| match addr {
        SocketAddr::V4(v4) => !v4.ip().is_loopback() && !v4.ip().is_unspecified(),
        SocketAddr::V6(_) => false,
    }) {
        if let Some(iface) = preferred_interface.map(str::trim).filter(|s| !s.is_empty()) {
            match connect_via_device(dest_v4, iface, connect_timeout).await {
                Ok(stream) => {
                    info!(endpoint = %endpoint, interface = %iface, "TCP connected via pinned interface");
                    return Ok(stream);
                }
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                    warn!(
                        interface = %iface,
                        error = %err,
                        "SO_BINDTODEVICE denied; falling back to default OS routing"
                    );
                    return connect_plain(endpoint, connect_timeout).await;
                }
                Err(err) => return Err(ClientError::Io(err)),
            }
        }

        let matching = crate::net::matching_interfaces_for_target(
            &crate::net::list_active_ipv4_interfaces(),
            *dest_v4.ip(),
        );
        if matching.len() >= 2 {
            let iface_names: Vec<&str> = matching.iter().map(|i| i.name.as_str()).collect();
            debug!(
                endpoint = %endpoint,
                interfaces = ?iface_names,
                "Multiple local interfaces match target subnet; racing outbound TCP connections"
            );

            let mut join_set = tokio::task::JoinSet::new();
            for iface in matching {
                let name = iface.name;
                join_set.spawn(async move {
                    let res = connect_via_device(dest_v4, &name, connect_timeout).await;
                    (name, res)
                });
            }

            let mut errors = Vec::new();
            while let Some(joined) = join_set.join_next().await {
                match joined {
                    Ok((iface_name, Ok(stream))) => {
                        info!(
                            endpoint = %endpoint,
                            interface = %iface_name,
                            "TCP connected via interface (dual-NIC auto-routing)"
                        );
                        join_set.abort_all();
                        return Ok(stream);
                    }
                    Ok((iface_name, Err(err))) => {
                        debug!(
                            endpoint = %endpoint,
                            interface = %iface_name,
                            error = %err,
                            "Interface connect attempt failed"
                        );
                        errors.push(err);
                    }
                    Err(join_err) => {
                        debug!(error = %join_err, "Dual-NIC connect task failed");
                    }
                }
            }

            if !errors.is_empty() {
                if errors
                    .iter()
                    .all(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
                {
                    warn!(
                        "SO_BINDTODEVICE denied on all matching interfaces; falling back to default OS routing"
                    );
                    return connect_plain(endpoint, connect_timeout).await;
                }
                return Err(ClientError::Io(pick_most_informative_connect_error(errors)));
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let _ = (preferred_interface, SocketAddrV4::new);

    connect_plain(endpoint, connect_timeout).await
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn error_informativeness_rank(err: &std::io::Error) -> u8 {
    let is_unreachable = matches!(
        err.kind(),
        std::io::ErrorKind::HostUnreachable | std::io::ErrorKind::NetworkUnreachable
    ) || {
        #[cfg(unix)]
        {
            matches!(
                err.raw_os_error(),
                Some(libc::EHOSTUNREACH | libc::ENETUNREACH)
            )
        }
        #[cfg(not(unix))]
        {
            false
        }
    };

    if err.kind() == std::io::ErrorKind::ConnectionRefused {
        3
    } else if err.kind() == std::io::ErrorKind::TimedOut {
        2
    } else if is_unreachable {
        0
    } else {
        1
    }
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn pick_most_informative_connect_error(errors: Vec<std::io::Error>) -> std::io::Error {
    errors
        .into_iter()
        .max_by_key(error_informativeness_rank)
        .unwrap_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotConnected,
                "Failed to connect on all matching interfaces",
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_time_us_is_strictly_positive() {
        let t1 = current_time_us();
        assert!(t1 > 0);
    }

    #[test]
    fn stream_stats_default_is_zeroed() {
        let stats = StreamStats::default();
        assert_eq!(stats.fps, 0.0);
        assert_eq!(stats.bitrate_mbps, 0.0);
        assert_eq!(stats.rtt_ms, 0.0);
        assert_eq!(stats.total_frames, 0);
    }

    #[test]
    fn pick_most_informative_connect_error_prefers_refused_over_unreachable_and_timeout() {
        #[cfg(unix)]
        let unreachable = std::io::Error::from_raw_os_error(libc::EHOSTUNREACH);
        #[cfg(not(unix))]
        let unreachable = std::io::Error::new(std::io::ErrorKind::HostUnreachable, "no route");

        let timed_out = std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out");
        let refused = std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "refused");

        let chosen = pick_most_informative_connect_error(vec![unreachable, timed_out, refused]);
        assert_eq!(chosen.kind(), std::io::ErrorKind::ConnectionRefused);

        #[cfg(unix)]
        let unreachable_only = std::io::Error::from_raw_os_error(libc::EHOSTUNREACH);
        #[cfg(not(unix))]
        let unreachable_only = std::io::Error::new(std::io::ErrorKind::HostUnreachable, "no route");

        let timed_out_2 = std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out");
        let chosen_timeout =
            pick_most_informative_connect_error(vec![unreachable_only, timed_out_2]);
        assert_eq!(chosen_timeout.kind(), std::io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    async fn usb_waits_longer_for_the_first_data_only() {
        const READ_TIMEOUT: Duration = Duration::from_millis(100);
        const FIRST_DATA_TIMEOUT: Duration = Duration::from_millis(600);

        for phone_answers in [false, true] {
            let (client_stream, mut phone) = tokio::io::duplex(4096);
            let (reader, writer) = tokio::io::split(client_stream);
            let mut config = ClientConfig::new("aoa://usb");
            config.read_timeout = READ_TIMEOUT;
            let (event_tx, _event_rx) = mpsc::channel(32);
            let started = Instant::now();
            let client = tokio::spawn(async move {
                run_stream_loop(
                    reader,
                    writer,
                    &config,
                    event_tx,
                    Arc::new(AtomicBool::new(false)),
                    None,
                    false,
                    Some(FIRST_DATA_TIMEOUT),
                )
                .await
            });

            if phone_answers {
                // Later than the read timeout, as when the user takes a moment to confirm.
                tokio::time::sleep(READ_TIMEOUT * 3).await;
                assert!(!client.is_finished(), "gave up before the phone answered");
                let mut out = BytesMut::new();
                Packet::heartbeat_ping(1).encode(&mut out);
                phone.write_all(&out).await.expect("write ping");
            }

            let result = tokio::time::timeout(Duration::from_secs(5), client)
                .await
                .expect("session must end")
                .expect("join");
            if phone_answers {
                assert!(
                    matches!(result, Err(ClientError::HeartbeatTimeout(READ_TIMEOUT))),
                    "{result:?}"
                );
            } else {
                assert!(
                    matches!(result, Err(ClientError::UsbAoa(UsbAoaError::PhoneSilent))),
                    "{result:?}"
                );
                assert!(started.elapsed() >= FIRST_DATA_TIMEOUT);
            }
        }
    }

    #[tokio::test]
    async fn run_client_stream_loop_end_to_end_over_duplex() {
        use camcraft_protocol::{ActiveCameraState, CameraInfo, FrameFlags, ResolutionOption};

        let (client_stream, peer_stream) = tokio::io::duplex(64 * 1024);
        let (client_reader, client_writer) = tokio::io::split(client_stream);
        let (mut peer_reader, mut peer_writer) = tokio::io::split(peer_stream);

        let config = ClientConfig {
            endpoint: "aoa://usb".to_owned(),
            interface: None,
            ping_interval: Duration::from_millis(25),
            read_timeout: Duration::from_secs(3),
            read_buffer_capacity: 64 * 1024,
            identity_dir: None,
            latency: LatencyTracker::default(),
        };

        let (event_tx, mut event_rx) = mpsc::channel(32);
        let shutdown = Arc::new(AtomicBool::new(false));
        let hello_seen = Arc::new(AtomicBool::new(false));

        let loop_shutdown = shutdown.clone();
        let loop_hello_seen = hello_seen.clone();
        let client_task = tokio::spawn(async move {
            run_client_stream_loop(
                client_reader,
                client_writer,
                &config,
                event_tx,
                loop_shutdown,
                Some(loop_hello_seen.as_ref()),
                true,
            )
            .await
        });

        let peer_task = tokio::spawn(async move {
            let hello = ControlHello {
                device_name: "AOA Duplex Pixel".to_owned(),
                protocol_version: 1,
                cameras: vec![CameraInfo {
                    id: "0".to_owned(),
                    facing: "back".to_owned(),
                    label: "Main".to_owned(),
                    resolutions: vec![ResolutionOption {
                        width: 1920,
                        height: 1080,
                        max_fps: 60,
                    }],
                    max_zoom: 4.0,
                    ev_range: (-2.0, 2.0),
                    has_flash: true,
                    min_focus_distance: 10.0,
                }],
                active_state: ActiveCameraState {
                    camera_id: "0".to_owned(),
                    width: 1920,
                    height: 1080,
                    fps: 60,
                    bitrate_kbps: 12_000,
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
                },
            };

            let mut out = BytesMut::new();
            Packet::control_hello(100, &hello)
                .expect("encode hello")
                .encode(&mut out);
            peer_writer.write_all(&out).await.expect("write hello");
            peer_writer.flush().await.expect("flush hello");

            // Wait for HEARTBEAT_PING from client and reply with HEARTBEAT_PONG.
            let mut in_buf = BytesMut::with_capacity(1024);
            let mut pong_sent = false;
            let deadline = Instant::now() + Duration::from_secs(2);
            while !pong_sent && Instant::now() < deadline {
                let n = tokio::time::timeout(
                    Duration::from_millis(200),
                    peer_reader.read_buf(&mut in_buf),
                )
                .await
                .expect("ping read timeout")
                .expect("ping read io");
                if n == 0 {
                    break;
                }
                while let Some(pkt) = Packet::decode(&mut in_buf).expect("decode ping") {
                    if pkt.header.packet_type == PacketType::HeartbeatPing {
                        out.clear();
                        Packet::heartbeat_pong(pkt.header.pts_us).encode(&mut out);
                        peer_writer.write_all(&out).await.expect("write pong");
                        peer_writer.flush().await.expect("flush pong");
                        pong_sent = true;
                    }
                }
            }
            assert!(
                pong_sent,
                "client should send HEARTBEAT_PING and receive PONG"
            );

            // Send VIDEO_CONFIG (SPS/PPS) and VIDEO_FRAME with keyframe flag.
            out.clear();
            Packet::video_config(
                41_000,
                Bytes::from_static(&[0x00, 0x00, 0x00, 0x01, 0x67, 0x42]),
            )
            .encode(&mut out);
            Packet::video_frame(
                FrameFlags::KEYFRAME,
                42_000,
                Bytes::from_static(&[0x00, 0x00, 0x00, 0x01, 0x65, 0x88]),
            )
            .encode(&mut out);
            peer_writer
                .write_all(&out)
                .await
                .expect("write video packets");
            peer_writer.flush().await.expect("flush video packets");

            // Keep writer alive briefly until client processes frame and requests shutdown.
            tokio::time::sleep(Duration::from_millis(200)).await;
        });

        let mut got_connected = false;
        let mut got_hello = false;
        let mut got_config = false;
        let mut got_frame = false;
        let deadline = Instant::now() + Duration::from_secs(3);

        while Instant::now() < deadline && !(got_connected && got_hello && got_config && got_frame)
        {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(200), event_rx.recv()).await
            {
                match ev {
                    ClientEvent::Connected(_) => got_connected = true,
                    ClientEvent::Hello(h) => {
                        assert_eq!(h.device_name, "AOA Duplex Pixel");
                        got_hello = true;
                    }
                    ClientEvent::VideoConfig {
                        header,
                        payload_len,
                        payload,
                    } => {
                        assert_eq!(header.pts_us, 41_000);
                        assert_eq!(payload_len, 6);
                        assert_eq!(&payload[..], &[0x00, 0x00, 0x00, 0x01, 0x67, 0x42]);
                        got_config = true;
                    }
                    ClientEvent::VideoFrame {
                        header,
                        payload_len,
                        payload,
                    } => {
                        assert!(header.flags.is_keyframe());
                        assert_eq!(header.pts_us, 42_000);
                        assert_eq!(payload_len, 6);
                        assert_eq!(&payload[..], &[0x00, 0x00, 0x00, 0x01, 0x65, 0x88]);
                        got_frame = true;
                    }
                    _ => {}
                }
            }
        }

        assert!(got_connected);
        assert!(got_hello);
        assert!(got_config);
        assert!(got_frame);
        assert!(hello_seen.load(Ordering::Relaxed));

        shutdown.store(true, Ordering::Relaxed);
        let client_res = client_task.await.expect("join client task");
        peer_task.await.expect("join peer task");
        assert!(
            client_res.is_ok(),
            "expected clean shutdown: {client_res:?}"
        );
    }

    #[tokio::test]
    async fn run_client_stream_loop_emits_disconnected_on_eof() {
        let (client_stream, peer_stream) = tokio::io::duplex(4096);
        let (client_reader, client_writer) = tokio::io::split(client_stream);
        drop(peer_stream);

        let config = ClientConfig::usb_default();
        let (event_tx, mut event_rx) = mpsc::channel(8);
        let shutdown = Arc::new(AtomicBool::new(false));

        let res = run_client_stream_loop(
            client_reader,
            client_writer,
            &config,
            event_tx,
            shutdown,
            None,
            true,
        )
        .await;
        assert!(matches!(res, Err(ClientError::ConnectionClosed)));

        let mut saw_disconnected = false;
        while let Ok(ev) = event_rx.try_recv() {
            if matches!(ev, ClientEvent::Disconnected(_)) {
                saw_disconnected = true;
            }
        }
        assert!(saw_disconnected);
    }

    async fn fill_stalled_command_queue(
        peer: &mut tokio::io::DuplexStream,
        events: &mut mpsc::Receiver<ClientEvent>,
        sender: &ClientSender,
    ) {
        // Open the session so commands go to the writer directly.
        let mut data = BytesMut::new();
        Packet::video_config(0, Bytes::from_static(&[0, 0, 0, 1, 0x67])).encode(&mut data);
        peer.write_all(&data).await.expect("write initial config");
        let event = tokio::time::timeout(Duration::from_secs(1), events.recv())
            .await
            .expect("initial config timed out");
        assert!(matches!(event, Some(ClientEvent::VideoConfig { .. })));

        // The stalled writer takes one command; the next 32 fill the channel.
        for _ in 0..33 {
            tokio::time::timeout(
                Duration::from_millis(200),
                sender.send_cmd(ControlCmd::RequestKeyframe),
            )
            .await
            .expect("send_cmd fill timeout")
            .expect("send_cmd error");
        }
    }

    #[tokio::test]
    async fn heartbeat_ping_does_not_block_receiver_when_writer_stalled_and_cmd_tx_full() {
        use std::pin::Pin;
        use std::task::{Context, Poll};

        struct StalledWriter;
        impl AsyncWrite for StalledWriter {
            fn poll_write(
                self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
                _buf: &[u8],
            ) -> Poll<Result<usize, std::io::Error>> {
                Poll::Pending
            }

            fn poll_flush(
                self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<Result<(), std::io::Error>> {
                Poll::Pending
            }

            fn poll_shutdown(
                self: Pin<&mut Self>,
                _cx: &mut Context<'_>,
            ) -> Poll<Result<(), std::io::Error>> {
                Poll::Ready(Ok(()))
            }
        }

        let (client_reader, mut peer_writer) = tokio::io::duplex(4096);
        let config = ClientConfig {
            endpoint: "127.0.0.1:9876".to_owned(),
            interface: None,
            ping_interval: Duration::from_secs(60),
            read_timeout: Duration::from_millis(120),
            read_buffer_capacity: 4096,
            identity_dir: None,
            latency: LatencyTracker::default(),
        };
        let (event_tx, mut event_rx) = mpsc::channel(32);
        let shutdown = Arc::new(AtomicBool::new(false));
        let loop_shutdown = shutdown.clone();

        let client_task = tokio::spawn(async move {
            run_client_stream_loop(
                client_reader,
                StalledWriter,
                &config,
                event_tx,
                loop_shutdown,
                None,
                true,
            )
            .await
        });

        let sender = match tokio::time::timeout(Duration::from_secs(1), event_rx.recv())
            .await
            .expect("connected event timeout")
            .expect("connected event channel closed")
        {
            ClientEvent::Connected(s) => s,
            other => panic!("expected ClientEvent::Connected, got {other:?}"),
        };

        fill_stalled_command_queue(&mut peer_writer, &mut event_rx, &sender).await;

        // Send 5 HeartbeatPings (exceeding pong_tx capacity 4) followed by VideoConfig while
        // cmd_tx is full and writer is stalled, then wait for ClientEvent::VideoConfig to prove
        // the receiver processed all pings without blocking before triggering shutdown.
        let mut inbound_bytes = BytesMut::new();
        for seq in 0u64..5 {
            Packet::heartbeat_ping(12345 + seq).encode(&mut inbound_bytes);
        }
        Packet::video_config(999, Bytes::from_static(&[0, 0, 0, 1, 0x67]))
            .encode(&mut inbound_bytes);
        peer_writer
            .write_all(&inbound_bytes)
            .await
            .expect("write pings and config");
        peer_writer.flush().await.expect("flush pings and config");

        let config_ev = tokio::time::timeout(Duration::from_secs(1), event_rx.recv())
            .await
            .expect("receiver must process pings and deliver subsequent VideoConfig event")
            .expect("event channel closed");
        assert!(
            matches!(config_ev, ClientEvent::VideoConfig { .. }),
            "expected ClientEvent::VideoConfig after pings, got {config_ev:?}"
        );

        // Receiver loop must stay responsive and honor shutdown without deadlocking on cmd_tx.
        shutdown.store(true, Ordering::Relaxed);
        let res = tokio::time::timeout(Duration::from_secs(1), client_task)
            .await
            .expect("client_task must not hang when writer stalled and cmd_tx full")
            .expect("client_task join error");
        assert!(res.is_ok(), "expected clean shutdown exit, got {res:?}");

        // Verify read_timeout also fires promptly if shutdown is false.
        let (client_reader_2, mut peer_writer_2) = tokio::io::duplex(4096);
        let config_2 = ClientConfig {
            endpoint: "127.0.0.1:9876".to_owned(),
            interface: None,
            ping_interval: Duration::from_secs(60),
            read_timeout: Duration::from_millis(80),
            read_buffer_capacity: 4096,
            identity_dir: None,
            latency: LatencyTracker::default(),
        };
        let (event_tx_2, mut event_rx_2) = mpsc::channel(32);
        let shutdown_2 = Arc::new(AtomicBool::new(false));
        let client_task_2 = tokio::spawn(async move {
            run_client_stream_loop(
                client_reader_2,
                StalledWriter,
                &config_2,
                event_tx_2,
                shutdown_2,
                None,
                true,
            )
            .await
        });
        let sender_2 = match tokio::time::timeout(Duration::from_secs(1), event_rx_2.recv())
            .await
            .expect("connected event timeout")
            .expect("connected event closed")
        {
            ClientEvent::Connected(s) => s,
            other => panic!("expected Connected, got {other:?}"),
        };
        fill_stalled_command_queue(&mut peer_writer_2, &mut event_rx_2, &sender_2).await;

        let mut ping_bytes = BytesMut::new();
        Packet::heartbeat_ping(12345).encode(&mut ping_bytes);
        peer_writer_2
            .write_all(&ping_bytes)
            .await
            .expect("write ping 2");
        peer_writer_2.flush().await.expect("flush ping 2");

        let res_2 = tokio::time::timeout(Duration::from_secs(1), client_task_2)
            .await
            .expect("read_timeout must not hang when cmd_tx full")
            .expect("client_task_2 join");
        assert!(matches!(res_2, Err(ClientError::HeartbeatTimeout(_))));
    }

    #[tokio::test]
    async fn heartbeat_pong_delivered_when_cmd_tx_full_and_writer_resumes() {
        use std::pin::Pin;
        use std::sync::Mutex;
        use std::task::{Context, Poll, Waker};

        struct GatedWriter {
            unblocked: Arc<AtomicBool>,
            waker: Arc<Mutex<Option<Waker>>>,
            inner: tokio::io::DuplexStream,
        }

        impl AsyncWrite for GatedWriter {
            fn poll_write(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                buf: &[u8],
            ) -> Poll<Result<usize, std::io::Error>> {
                if !self.unblocked.load(Ordering::Acquire) {
                    *self.waker.lock().expect("lock waker") = Some(cx.waker().clone());
                    if !self.unblocked.load(Ordering::Acquire) {
                        return Poll::Pending;
                    }
                }
                Pin::new(&mut self.inner).poll_write(cx, buf)
            }

            fn poll_flush(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<Result<(), std::io::Error>> {
                if !self.unblocked.load(Ordering::Acquire) {
                    *self.waker.lock().expect("lock waker") = Some(cx.waker().clone());
                    if !self.unblocked.load(Ordering::Acquire) {
                        return Poll::Pending;
                    }
                }
                Pin::new(&mut self.inner).poll_flush(cx)
            }

            fn poll_shutdown(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
            ) -> Poll<Result<(), std::io::Error>> {
                Pin::new(&mut self.inner).poll_shutdown(cx)
            }
        }

        let (client_reader, mut peer_writer) = tokio::io::duplex(4096);
        let (writer_half, mut peer_reader) = tokio::io::duplex(8192);
        let unblocked = Arc::new(AtomicBool::new(false));
        let waker = Arc::new(Mutex::new(None::<Waker>));
        let gated = GatedWriter {
            unblocked: unblocked.clone(),
            waker: waker.clone(),
            inner: writer_half,
        };

        let config = ClientConfig {
            endpoint: "127.0.0.1:9876".to_owned(),
            interface: None,
            ping_interval: Duration::from_secs(60),
            read_timeout: Duration::from_secs(5),
            read_buffer_capacity: 4096,
            identity_dir: None,
            latency: LatencyTracker::default(),
        };
        let (event_tx, mut event_rx) = mpsc::channel(32);
        let shutdown = Arc::new(AtomicBool::new(false));
        let loop_shutdown = shutdown.clone();

        let client_task = tokio::spawn(async move {
            run_client_stream_loop(
                client_reader,
                gated,
                &config,
                event_tx,
                loop_shutdown,
                None,
                true,
            )
            .await
        });

        let sender = match tokio::time::timeout(Duration::from_secs(1), event_rx.recv())
            .await
            .expect("connected event timeout")
            .expect("connected event closed")
        {
            ClientEvent::Connected(s) => s,
            other => panic!("expected Connected, got {other:?}"),
        };

        fill_stalled_command_queue(&mut peer_writer, &mut event_rx, &sender).await;

        let mut inbound = BytesMut::new();
        Packet::heartbeat_ping(77_777).encode(&mut inbound);
        Packet::video_config(1, Bytes::from_static(&[0, 0, 0, 1, 0x67])).encode(&mut inbound);
        peer_writer.write_all(&inbound).await.expect("write ping");
        peer_writer.flush().await.expect("flush ping");

        // Wait until receiver processed the ping + following VideoConfig before unblocking writer.
        let ev = tokio::time::timeout(Duration::from_secs(1), event_rx.recv())
            .await
            .expect("VideoConfig timeout")
            .expect("event_rx closed");
        assert!(matches!(ev, ClientEvent::VideoConfig { .. }));

        unblocked.store(true, Ordering::Release);
        if let Some(w) = waker.lock().expect("lock waker").take() {
            w.wake();
        }

        // Read packets from peer_reader until we observe the echoed PONG(77_777).
        let mut read_buf = BytesMut::with_capacity(4096);
        let mut found_pong = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < deadline && !found_pong {
            let mut tmp = [0u8; 1024];
            let n = tokio::time::timeout(Duration::from_millis(500), peer_reader.read(&mut tmp))
                .await
                .expect("peer_reader timeout")
                .expect("peer_reader error");
            assert!(n > 0, "peer_reader closed before receiving PONG");
            read_buf.extend_from_slice(&tmp[..n]);
            while let Some(pkt) = Packet::decode(&mut read_buf).expect("decode packet") {
                if pkt.header.packet_type == PacketType::HeartbeatPong
                    && pkt.header.pts_us == 77_777
                {
                    found_pong = true;
                    break;
                }
            }
        }
        assert!(
            found_pong,
            "HeartbeatPong(77777) must not be dropped when cmd_tx is full"
        );

        shutdown.store(true, Ordering::Relaxed);
        let res = tokio::time::timeout(Duration::from_secs(1), client_task)
            .await
            .expect("client_task shutdown timeout")
            .expect("client_task join");
        assert!(res.is_ok());
    }
}
