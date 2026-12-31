use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::BytesMut;
use camcraft_core::client::{
    ClientConfig, ClientError, ClientEvent, DEFAULT_READ_TIMEOUT, ReconnectConfig, run_client_loop,
    run_client_with_reconnect,
};
use camcraft_core::vmic::{
    AudioWorkerSender, DEFAULT_FRAME_BYTES, DEFAULT_FRAME_SAMPLES, spawn_audio_worker,
};
use camcraft_core::{AudioOutputSink, CoreError};
use camcraft_protocol::{
    ActiveCameraState, AudioConfigPayload, CameraInfo, ControlHello, Packet, PacketType,
    ResolutionOption,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

#[tokio::test]
async fn test_client_receiver_end_to_end_mock_stream() {
    // Bind to an arbitrary available OS port
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local_addr = listener.local_addr().unwrap();
    let endpoint = format!("127.0.0.1:{}", local_addr.port());

    let server_shutdown = Arc::new(AtomicBool::new(false));
    let server_shutdown_clone = server_shutdown.clone();

    // Spawn mock Android sender
    let server_handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        socket.set_nodelay(true).unwrap();

        // 1. Send CONTROL_HELLO
        let hello = ControlHello {
            device_name: "Mock Pixel Phone".to_string(),
            protocol_version: 1,
            cameras: vec![CameraInfo {
                id: "0".to_string(),
                facing: "back".to_string(),
                label: "Rear Main Wide".to_string(),
                resolutions: vec![ResolutionOption {
                    width: 1920,
                    height: 1080,
                    max_fps: 60,
                }],
                max_zoom: 8.0,
                ev_range: (-4.0, 4.0),
                has_flash: true,
                min_focus_distance: 10.0,
            }],
            active_state: ActiveCameraState {
                camera_id: "0".to_string(),
                width: 1920,
                height: 1080,
                fps: 60,
                bitrate_kbps: 12000,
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
                audio_codec: "pcm_s16le".to_string(),
                audio_bitrate_kbps: 96,
            },
        };

        let mut out_buf = BytesMut::new();
        let hello_packet = Packet::control_hello(100_000, &hello).unwrap();
        hello_packet.encode(&mut out_buf);
        socket.write_all(&out_buf).await.unwrap();
        socket.flush().await.unwrap();

        // 2. Stream synthetic video frames and reply to pings
        let mut read_buf = BytesMut::with_capacity(1024);
        let dummy_frame_payload = vec![0xAA; 10_000];

        let mut frame_count = 0;
        while !server_shutdown_clone.load(Ordering::Relaxed) && frame_count < 30 {
            // Send synthetic video frame
            out_buf.clear();
            let frame_packet = Packet::video_frame(
                0,
                100_000 + frame_count * 16_666,
                bytes::Bytes::from(dummy_frame_payload.clone()),
            );
            frame_packet.encode(&mut out_buf);
            if socket.write_all(&out_buf).await.is_err() {
                break;
            }
            let _ = socket.flush().await;
            frame_count += 1;

            // Check if client sent any pings
            if let Ok(Ok(bytes_read)) =
                tokio::time::timeout(Duration::from_millis(15), socket.read_buf(&mut read_buf))
                    .await
                && bytes_read > 0
            {
                while let Ok(Some(pkt)) = Packet::decode(&mut read_buf) {
                    if pkt.header.packet_type == PacketType::HeartbeatPing {
                        out_buf.clear();
                        let pong = Packet::heartbeat_pong(pkt.header.pts_us);
                        pong.encode(&mut out_buf);
                        let _ = socket.write_all(&out_buf).await;
                        let _ = socket.flush().await;
                    }
                }
            }
        }
    });

    // Run client loop
    let config = ClientConfig {
        endpoint,
        interface: None,
        ping_interval: Duration::from_millis(50),
        read_timeout: DEFAULT_READ_TIMEOUT,
        read_buffer_capacity: 65536,
        identity_dir: None,
        latency: Default::default(),
    };
    let (event_tx, mut event_rx) = mpsc::channel(64);
    let client_shutdown = Arc::new(AtomicBool::new(false));

    let client_shutdown_clone = client_shutdown.clone();
    let client_task = tokio::spawn(async move {
        let _ = run_client_loop(config, event_tx, client_shutdown_clone).await;
    });

    let mut received_hello = false;
    let mut received_frames = 0;

    let timeout_dur = Duration::from_secs(3);
    let start = std::time::Instant::now();

    while start.elapsed() < timeout_dur {
        if let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(200), event_rx.recv()).await
        {
            match event {
                ClientEvent::Hello(hello) => {
                    assert_eq!(hello.device_name, "Mock Pixel Phone");
                    assert_eq!(hello.cameras.len(), 1);
                    received_hello = true;
                }
                ClientEvent::VideoFrame { payload_len, .. } => {
                    assert_eq!(payload_len, 10_000);
                    received_frames += 1;
                    if received_frames >= 10 {
                        break;
                    }
                }
                _ => {}
            }
        }
    }

    server_shutdown.store(true, Ordering::Relaxed);
    client_shutdown.store(true, Ordering::Relaxed);

    let _ = server_handle.await;
    let _ = client_task.await;

    assert!(received_hello, "Client should receive CONTROL_HELLO");
    assert!(
        received_frames >= 10,
        "Client should receive at least 10 video frames"
    );
}

struct MockTcpAudioSink {
    captured_pcm: Arc<Mutex<Vec<u8>>>,
    captured_formats: Arc<Mutex<Vec<(u32, u16)>>>,
}

impl AudioOutputSink for MockTcpAudioSink {
    fn write_samples(
        &mut self,
        sample_rate: u32,
        channels: u16,
        pcm_s16le: &[u8],
    ) -> Result<(), CoreError> {
        self.captured_formats
            .lock()
            .expect("lock formats")
            .push((sample_rate, channels));
        self.captured_pcm
            .lock()
            .expect("lock pcm")
            .extend_from_slice(pcm_s16le);
        Ok(())
    }
}

#[tokio::test]
async fn test_client_receiver_audio_stream_to_worker_sink() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local_addr = listener.local_addr().unwrap();
    let endpoint = format!("127.0.0.1:{}", local_addr.port());

    let mut expected_frame = Vec::with_capacity(DEFAULT_FRAME_BYTES);
    for i in 0..DEFAULT_FRAME_SAMPLES {
        let sample: i16 = if i % 2 == 0 { 6_000 } else { -6_000 };
        expected_frame.extend_from_slice(&sample.to_le_bytes());
    }
    let server_frame = expected_frame.clone();

    let server_handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        socket.set_nodelay(true).unwrap();

        let hello = ControlHello {
            device_name: "Mock Pixel Audio".to_string(),
            protocol_version: 1,
            cameras: vec![],
            active_state: ActiveCameraState {
                camera_id: "0".to_string(),
                width: 1920,
                height: 1080,
                fps: 60,
                bitrate_kbps: 12000,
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
                audio_codec: "pcm_s16le".to_string(),
                audio_bitrate_kbps: 96,
            },
        };

        let mut out_buf = BytesMut::new();
        Packet::control_hello(1_000, &hello)
            .unwrap()
            .encode(&mut out_buf);

        let audio_cfg = AudioConfigPayload {
            sample_rate: 48_000,
            channels: 1,
            codec: "pcm_s16le".to_owned(),
            bitrate_kbps: None,
        };
        Packet::audio_config(2_000, &audio_cfg)
            .unwrap()
            .encode(&mut out_buf);

        socket.write_all(&out_buf).await.unwrap();
        socket.flush().await.unwrap();

        for idx in 0..5_u64 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            out_buf.clear();
            Packet::audio_frame(
                10_000 + idx * 20_000,
                bytes::Bytes::from(server_frame.clone()),
            )
            .encode(&mut out_buf);
            socket.write_all(&out_buf).await.unwrap();
            socket.flush().await.unwrap();
        }

        tokio::time::sleep(Duration::from_millis(150)).await;
    });

    let captured_pcm = Arc::new(Mutex::new(Vec::new()));
    let captured_formats = Arc::new(Mutex::new(Vec::new()));
    let mock_sink = MockTcpAudioSink {
        captured_pcm: captured_pcm.clone(),
        captured_formats: captured_formats.clone(),
    };

    let audio_running = Arc::new(AtomicBool::new(true));
    let audio_enabled = Arc::new(AtomicBool::new(true));
    let audio_muted = Arc::new(AtomicBool::new(false));
    let (audio_sender, audio_rx) =
        AudioWorkerSender::new_bounded(audio_enabled.clone(), audio_muted.clone());
    let (level_tx, level_rx) = crossbeam_channel::bounded(16);
    let audio_handle = spawn_audio_worker(
        audio_rx,
        Some(Box::new(mock_sink)),
        Some(level_tx),
        audio_running.clone(),
        audio_enabled,
        audio_muted,
    )
    .unwrap();

    let config = ClientConfig::new(endpoint);
    let (event_tx, mut event_rx) = mpsc::channel(64);
    let client_shutdown = Arc::new(AtomicBool::new(false));
    let client_shutdown_c = client_shutdown.clone();

    let client_task = tokio::spawn(async move {
        let _ = run_client_loop(config, event_tx, client_shutdown_c).await;
    });

    let mut received_config = false;
    let mut received_audio_frames = 0;

    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < deadline && received_audio_frames < 5 {
        if let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(200), event_rx.recv()).await
        {
            match event {
                ClientEvent::Hello(hello) => {
                    audio_sender.set_state(
                        hello.active_state.audio_enabled,
                        hello.active_state.audio_muted,
                    );
                }
                ClientEvent::AudioConfig { config, .. } => {
                    assert_eq!(config.codec, "pcm_s16le");
                    assert_eq!(config.sample_rate, 48_000);
                    assert_eq!(config.channels, 1);
                    audio_sender.push_config(config).unwrap();
                    received_config = true;
                }
                ClientEvent::AudioFrame {
                    header,
                    payload_len,
                    payload,
                } => {
                    assert_eq!(payload_len, DEFAULT_FRAME_BYTES);
                    assert!(audio_sender.push_frame(header.pts_us, payload).unwrap());
                    received_audio_frames += 1;
                }
                _ => {}
            }
        }
    }

    client_shutdown.store(true, Ordering::Relaxed);
    audio_sender.stop();

    let _ = client_task.await;
    let _ = server_handle.await;
    audio_handle.join().unwrap();
    audio_running.store(false, Ordering::Relaxed);

    assert!(received_config, "Client should receive AUDIO_CONFIG");
    assert_eq!(received_audio_frames, 5);

    let pcm = captured_pcm.lock().unwrap();
    assert_eq!(pcm.len(), DEFAULT_FRAME_BYTES * 5);
    for chunk in pcm.as_chunks::<DEFAULT_FRAME_BYTES>().0 {
        assert_eq!(chunk.as_slice(), expected_frame.as_slice());
    }

    let formats = captured_formats.lock().unwrap();
    assert_eq!(formats.as_slice(), &[(48_000, 1); 5]);

    let level = level_rx
        .try_recv()
        .expect("should emit non-silent meter level");
    assert!(!level.muted);
    assert!(level.rms_db > -30.0);
}

#[tokio::test]
async fn test_client_heartbeat_timeout_triggers_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());

    let hold_open = Arc::new(AtomicBool::new(true));
    let hold_open_c = hold_open.clone();
    let server_handle = tokio::spawn(async move {
        let (_socket, _) = listener.accept().await.unwrap();
        while hold_open_c.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    });

    let mut config = ClientConfig::new(endpoint);
    config.ping_interval = Duration::from_millis(50);
    config.read_timeout = Duration::from_millis(250);

    let (event_tx, mut event_rx) = mpsc::channel(16);
    let shutdown = Arc::new(AtomicBool::new(false));
    let res = run_client_loop(config, event_tx, shutdown).await;

    hold_open.store(false, Ordering::Relaxed);
    let _ = server_handle.await;

    assert!(
        matches!(res, Err(ClientError::HeartbeatTimeout(_))),
        "Expected HeartbeatTimeout error, got: {res:?}"
    );

    let mut saw_disconnected = false;
    while let Ok(ev) = event_rx.try_recv() {
        if matches!(ev, ClientEvent::Disconnected(_)) {
            saw_disconnected = true;
        }
    }
    assert!(saw_disconnected);
}

#[tokio::test]
async fn test_client_auto_reconnect_recovers_after_abrupt_drop() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());

    let server_handle = tokio::spawn(async move {
        let make_hello = |name: &str| ControlHello {
            device_name: name.to_string(),
            protocol_version: 1,
            cameras: vec![],
            active_state: ActiveCameraState {
                camera_id: "0".to_string(),
                width: 1920,
                height: 1080,
                fps: 60,
                bitrate_kbps: 12000,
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
                audio_codec: "pcm_s16le".to_string(),
                audio_bitrate_kbps: 96,
            },
        };

        // Session 1: send Hello + 2 frames, then drop TCP socket abruptly
        {
            let (mut sock1, _) = listener.accept().await.unwrap();
            sock1.set_nodelay(true).unwrap();
            let mut out = BytesMut::new();
            Packet::control_hello(100, &make_hello("Phone-Session-1"))
                .unwrap()
                .encode(&mut out);
            Packet::video_frame(0, 200, bytes::Bytes::from_static(&[1, 2, 3, 4])).encode(&mut out);
            sock1.write_all(&out).await.unwrap();
            sock1.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // Session 2: accept reconnected client and send Hello + frame
        {
            let (mut sock2, _) = listener.accept().await.unwrap();
            sock2.set_nodelay(true).unwrap();
            let mut out = BytesMut::new();
            Packet::control_hello(300, &make_hello("Phone-Session-2"))
                .unwrap()
                .encode(&mut out);
            Packet::video_frame(0, 400, bytes::Bytes::from_static(&[5, 6, 7, 8])).encode(&mut out);
            sock2.write_all(&out).await.unwrap();
            sock2.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });

    let config = ClientConfig::new(endpoint);
    let reconnect = ReconnectConfig {
        retry_interval: Duration::from_millis(100),
        reconnect_on_initial_failure: false,
    };
    let (event_tx, mut event_rx) = mpsc::channel(64);
    let shutdown = Arc::new(AtomicBool::new(false));
    let hook_calls = Arc::new(AtomicUsize::new(0));
    let hook_calls_c = hook_calls.clone();
    let shutdown_c = shutdown.clone();

    let client_task = tokio::spawn(async move {
        run_client_with_reconnect(config, reconnect, event_tx, shutdown_c, move |attempt| {
            let counter = hook_calls_c.clone();
            async move {
                assert_eq!(attempt, 1);
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        })
        .await
    });

    let mut hellos = Vec::new();
    let mut reconnecting_attempts = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);

    while std::time::Instant::now() < deadline && hellos.len() < 2 {
        if let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_millis(200), event_rx.recv()).await
        {
            match ev {
                ClientEvent::Hello(hello) => hellos.push(hello.device_name),
                ClientEvent::Reconnecting { attempt, .. } => reconnecting_attempts.push(attempt),
                _ => {}
            }
        }
    }

    shutdown.store(true, Ordering::Relaxed);
    let client_res = client_task.await.unwrap();
    let _ = server_handle.await;

    assert!(
        client_res.is_ok(),
        "Expected clean shutdown: {client_res:?}"
    );
    assert_eq!(hellos, vec!["Phone-Session-1", "Phone-Session-2"]);
    assert_eq!(reconnecting_attempts, vec![1]);
    assert_eq!(hook_calls.load(Ordering::SeqCst), 1);
}
