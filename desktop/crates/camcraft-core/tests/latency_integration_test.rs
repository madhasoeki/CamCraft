//! Measures latency through a real socket and decoder against a phone with an unrelated clock.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use camcraft_core::client::{
    ClientConfig, ClientEvent, StreamStats, current_time_us, run_client_loop,
};
use camcraft_core::decoder::{
    DecoderOptions, DecoderSender, LIVE_DECODER_QUEUE_CAPACITY, LowLatencyWorkerOptions,
    PreviewRuntimeControl, spawn_decoder_worker_optimized,
};
use camcraft_core::vcam::{VcamError, VirtualCameraSink};
use camcraft_protocol::{Packet, PacketType, PongTiming};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

const SPS_PPS_64X64: &[u8] = &[
    0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0xc0, 0x0a, 0xda, 0x10, 0x9b, 0x01, 0x10, 0x00, 0x00, 0x03,
    0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0x20, 0xf1, 0x22, 0x6a, 0x00, 0x00, 0x00, 0x01, 0x68, 0xce,
    0x0f, 0x2c, 0x80,
];
const IDR_64X64: &[u8] = &[
    0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x04, 0xbc, 0x46, 0x28, 0x00, 0x0a, 0x8b, 0xc7, 0x00, 0x01,
    0x28, 0xd8, 0xe0, 0x00, 0x2f, 0xad, 0x27, 0x27, 0x27, 0x5d, 0x75, 0xd7, 0x5d, 0x75, 0xd7, 0x5d,
    0x75, 0xd7, 0x80,
];

const ENCODE_US: u64 = 20_000;

/// Virtual camera that accepts or refuses every frame.
struct TestCamera {
    works: bool,
}

impl VirtualCameraSink for TestCamera {
    fn open(&mut self) -> Result<(), VcamError> {
        Ok(())
    }

    fn write_frame(&mut self, _: u32, _: u32, _: &[u8]) -> Result<(), VcamError> {
        if self.works {
            Ok(())
        } else {
            Err(std::io::Error::other("camera is gone").into())
        }
    }

    fn close(&mut self) -> Result<(), VcamError> {
        Ok(())
    }

    fn is_open(&self) -> bool {
        true
    }

    fn device_path(&self) -> &Path {
        Path::new("/dev/test_camera")
    }
}

/// The phone counts from its last boot, not from 1970.
fn phone_clock_us() -> u64 {
    current_time_us() - 1_700_000_000_000_000
}

/// Streams frames captured 20 ms before they are sent, and answers pings like the Android app.
async fn run_phone(listener: TcpListener, reports_timing: bool) {
    let (socket, _) = listener.accept().await.unwrap();
    socket.set_nodelay(true).unwrap();
    let (mut reader, mut writer) = socket.into_split();
    let (ping_tx, mut ping_rx) = mpsc::channel::<u64>(8);
    tokio::spawn(async move {
        let mut buffer = BytesMut::new();
        while reader.read_buf(&mut buffer).await.is_ok_and(|n| n > 0) {
            while let Ok(Some(packet)) = Packet::decode(&mut buffer) {
                if packet.header.packet_type == PacketType::HeartbeatPing {
                    let _ = ping_tx.send(packet.header.pts_us).await;
                }
            }
        }
    });

    let config = Packet::video_config(phone_clock_us(), Bytes::from_static(SPS_PPS_64X64));
    let mut out = BytesMut::new();
    config.encode(&mut out);
    let (mut first_pts_us, mut last_pts_us, mut sent_frames) = (0, 0, 0);
    let mut frames = tokio::time::interval(Duration::from_millis(16));
    loop {
        tokio::select! {
            _ = frames.tick() => {
                let captured_us = phone_clock_us() - ENCODE_US;
                if sent_frames == 0 {
                    first_pts_us = captured_us;
                }
                last_pts_us = captured_us;
                sent_frames += 1;
                Packet::video_frame(1, captured_us, Bytes::from_static(IDR_64X64)).encode(&mut out);
            }
            Some(ping_pts) = ping_rx.recv() => {
                let pong = if reports_timing && sent_frames > 0 {
                    let timing = PongTiming {
                        clock_us: phone_clock_us(),
                        first_pts_us,
                        last_pts_us,
                        frames: std::mem::take(&mut sent_frames),
                        camera_us: 15_000,
                        encode_us: ENCODE_US as u32 - 15_000,
                        send_us: 0,
                    };
                    Packet::heartbeat_pong_with_timing(ping_pts, timing)
                } else {
                    Packet::heartbeat_pong(ping_pts)
                };
                pong.encode(&mut out);
            }
        }
        if writer.write_all(&out).await.is_err() {
            return;
        }
        out.clear();
    }
}

/// Receives the stream like the CLI does and returns the statistics of the second full second.
/// If `wait_for_phone`, it waits longer for one in which this PC dropped no frame.
async fn receive(
    reports_timing: bool,
    camera: Option<TestCamera>,
    wait_for_phone: bool,
) -> StreamStats {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = ClientConfig::new(listener.local_addr().unwrap().to_string());
    config.ping_interval = Duration::from_millis(50);
    let phone = tokio::spawn(run_phone(listener, reports_timing));

    let (decoder, decoder_rx) = DecoderSender::new_with_capacity(LIVE_DECODER_QUEUE_CAPACITY);
    let worker = spawn_decoder_worker_optimized(
        decoder_rx,
        camera.map(|c| Box::new(c) as Box<dyn VirtualCameraSink>),
        LowLatencyWorkerOptions {
            preview_tx: None,
            preview_recycle_rx: None,
            preview_ctrl: PreviewRuntimeControl::new(false, 0, 0),
            on_preview_pushed: None,
            on_keyframe_request: None,
            decoder_options: DecoderOptions::default(),
            latency: Some(config.latency.clone()),
        },
        Arc::new(AtomicBool::new(true)),
    )
    .unwrap();

    let shutdown = Arc::new(AtomicBool::new(false));
    let (event_tx, mut event_rx) = mpsc::channel(64);
    let client = tokio::spawn(run_client_loop(config, event_tx, shutdown.clone()));

    let stats = tokio::time::timeout(Duration::from_secs(10), async {
        let mut reports = 0;
        loop {
            match event_rx.recv().await.expect("client stopped early") {
                ClientEvent::VideoConfig {
                    header, payload, ..
                } => decoder.push_config(header.pts_us, payload).unwrap(),
                ClientEvent::VideoFrame {
                    header, payload, ..
                } => {
                    let _ = decoder.push_frame_with_flags(header.pts_us, header.flags, payload);
                }
                ClientEvent::Stats(stats) if stats.total_frames > 0 => {
                    reports += 1;
                    let has_phone = stats.latency.is_some_and(|l| l.phone.is_some());
                    if reports >= 2 && (has_phone || !wait_for_phone) {
                        return stats;
                    }
                }
                _ => {}
            }
        }
    })
    .await
    .expect("statistics should arrive");

    shutdown.store(true, Ordering::Relaxed);
    drop(event_rx);
    phone.abort();
    let _ = client.await;
    decoder.stop();
    worker.join().unwrap().unwrap();
    stats
}

#[tokio::test(flavor = "multi_thread")]
async fn measures_latency_across_unrelated_clocks() {
    let latency = receive(true, Some(TestCamera { works: true }), true)
        .await
        .latency
        .expect("latency is measured");
    let phone = latency.phone.expect("waited for the phone's stages");
    let stages = phone.camera_ms.expect("camera time is known")
        + phone.encode_ms
        + phone.send_ms
        + phone.network_ms
        + latency.decode_ms
        + latency.output_ms;
    assert!(
        latency.total_ms >= 20.0 - latency.clock_error_ms && latency.total_ms < 500.0,
        "{latency:?}"
    );
    assert!(latency.max_total_ms >= latency.total_ms, "{latency:?}");
    assert!(
        (stages - latency.total_ms).abs() <= latency.clock_error_ms + 1.0,
        "{latency:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_without_timing_streams_with_unknown_latency() {
    let stats = receive(false, Some(TestCamera { works: true }), false).await;
    assert!(stats.total_frames > 0);
    assert_eq!(stats.latency, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn latency_is_unknown_when_no_frame_reaches_a_virtual_camera() {
    assert_eq!(receive(true, None, false).await.latency, None);
    let broken = Some(TestCamera { works: false });
    assert_eq!(receive(true, broken, false).await.latency, None);
}
