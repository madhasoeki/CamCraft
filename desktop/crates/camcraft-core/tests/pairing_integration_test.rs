//! Drives the real client against a scripted phone over loopback TCP (`docs/PROTOCOL.md` §6).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use camcraft_core::client::{
    ClientConfig, ClientError, ClientEvent, ReconnectConfig, run_client_with_reconnect,
};
use camcraft_core::pairing::PairingError;
use camcraft_protocol::{
    ControlCmd, PAIR_NONCE_LEN, PAIRING_VERSION, Packet, PacketType, PairChallenge, PairResponse,
    PairReveal, PairState, PairStatus, pairing_code, pairing_commitment,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

const NONCE: [u8; PAIR_NONCE_LEN] = [9; PAIR_NONCE_LEN];
const TIMEOUT: Duration = Duration::from_secs(5);

struct Phone {
    stream: TcpStream,
    buffer: BytesMut,
}

impl Phone {
    async fn accept(listener: &TcpListener) -> Self {
        let (stream, _) = timeout(TIMEOUT, listener.accept()).await.unwrap().unwrap();
        Self {
            stream,
            buffer: BytesMut::new(),
        }
    }

    async fn send(&mut self, packet: Packet) {
        let mut out = BytesMut::new();
        packet.encode(&mut out);
        self.stream.write_all(&out).await.unwrap();
    }

    async fn send_status(&mut self, state: PairState) {
        self.send(Packet::pair_status(0, &PairStatus { state }).unwrap())
            .await;
    }

    /// Returns the next packet that is not a heartbeat, or `None` after `wait` or a disconnect.
    async fn next(&mut self, wait: Duration) -> Option<Packet> {
        timeout(wait, async {
            loop {
                while let Some(packet) = Packet::decode(&mut self.buffer).unwrap() {
                    if packet.header.packet_type != PacketType::HeartbeatPing {
                        return Some(packet);
                    }
                }
                if self.stream.read_buf(&mut self.buffer).await.unwrap_or(0) == 0 {
                    return None;
                }
            }
        })
        .await
        .ok()
        .flatten()
    }

    async fn challenge(&mut self) -> PairResponse {
        let challenge = PairChallenge {
            pairing_version: PAIRING_VERSION,
            commitment: pairing_commitment(&NONCE),
        };
        self.send(Packet::pair_challenge(0, &challenge).unwrap())
            .await;
        let packet = self.next(TIMEOUT).await.expect("no PAIR_RESPONSE");
        assert_eq!(packet.header.packet_type, PacketType::PairResponse);
        packet.decode_json().unwrap()
    }

    async fn open_session(&mut self) {
        self.send(Packet::video_config(0, Bytes::from_static(b"sps")))
            .await;
    }
}

struct Pc {
    task: JoinHandle<Result<(), ClientError>>,
    events: mpsc::Receiver<ClientEvent>,
    shutdown: Arc<AtomicBool>,
    identity_dir: PathBuf,
}

impl Pc {
    /// Starts a client that retries every failure it is allowed to retry.
    async fn start(name: &str) -> (Self, TcpListener) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let identity_dir =
            std::env::temp_dir().join(format!("camcraft-pair-it-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&identity_dir);
        let mut config = ClientConfig::new(listener.local_addr().unwrap().to_string());
        config.identity_dir = Some(identity_dir.clone());
        config.ping_interval = Duration::from_millis(20);
        let reconnect = ReconnectConfig {
            retry_interval: Duration::from_millis(20),
            reconnect_on_initial_failure: true,
        };
        let (event_tx, events) = mpsc::channel(64);
        let shutdown = Arc::new(AtomicBool::new(false));
        let task = tokio::spawn(run_client_with_reconnect(
            config,
            reconnect,
            event_tx,
            shutdown.clone(),
            |_| async { Ok(()) },
        ));
        let pc = Self {
            task,
            events,
            shutdown,
            identity_dir,
        };
        (pc, listener)
    }

    async fn wait_for<T>(&mut self, pick: impl Fn(ClientEvent) -> Option<T>) -> T {
        timeout(TIMEOUT, async {
            loop {
                if let Some(found) = pick(self.events.recv().await.expect("client stopped")) {
                    return found;
                }
            }
        })
        .await
        .expect("event did not arrive")
    }

    async fn final_error(mut self) -> ClientError {
        self.events.close();
        timeout(TIMEOUT, &mut self.task)
            .await
            .expect("client kept retrying")
            .unwrap()
            .unwrap_err()
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&self.identity_dir);
    }
}

#[tokio::test]
async fn shows_matching_code_and_holds_commands_until_the_session_opens() {
    let (mut pc, listener) = Pc::start("flow").await;
    let mut phone = Phone::accept(&listener).await;
    let sender = pc
        .wait_for(|e| match e {
            ClientEvent::Connected(sender) => Some(sender),
            _ => None,
        })
        .await;
    sender.send_cmd(ControlCmd::RequestKeyframe).await.unwrap();

    let response = phone.challenge().await;
    phone
        .send(Packet::pair_reveal(0, &PairReveal { nonce: NONCE }).unwrap())
        .await;
    let code = pc
        .wait_for(|e| match e {
            ClientEvent::PairingCode(code) => Some(code),
            _ => None,
        })
        .await;
    assert_eq!(
        code,
        pairing_code(&NONCE, &response.client_nonce, &response.public_key)
    );
    phone.send_status(PairState::Approved).await;
    assert!(phone.next(Duration::from_millis(150)).await.is_none());

    phone.open_session().await;
    let held = phone.next(TIMEOUT).await.expect("held command was lost");
    assert_eq!(held.header.packet_type, PacketType::ControlCmd);
}

#[tokio::test]
async fn many_early_commands_all_arrive_and_do_not_stop_heartbeats() {
    const COMMANDS: usize = 200;
    let (mut pc, listener) = Pc::start("many").await;
    let mut phone = Phone::accept(&listener).await;
    let sender = pc
        .wait_for(|e| match e {
            ClientEvent::Connected(sender) => Some(sender),
            _ => None,
        })
        .await;
    let command_sender = sender.clone();
    let sending = tokio::spawn(async move {
        for _ in 0..COMMANDS {
            command_sender
                .send_cmd(ControlCmd::RequestKeyframe)
                .await
                .unwrap();
        }
    });
    phone.challenge().await;
    // Long enough for the commands to fill every queue.
    assert!(phone.next(Duration::from_millis(200)).await.is_none());

    timeout(TIMEOUT, phone.stream.read_buf(&mut phone.buffer))
        .await
        .expect("heartbeats stopped")
        .unwrap();
    timeout(TIMEOUT, sender.send_ping())
        .await
        .expect("manual ping blocked behind queued commands")
        .unwrap();

    phone.send_status(PairState::Approved).await;
    phone.open_session().await;
    for i in 0..COMMANDS {
        let packet = phone.next(TIMEOUT).await;
        let packet = packet.unwrap_or_else(|| panic!("command {i} was lost"));
        assert_eq!(packet.header.packet_type, PacketType::ControlCmd);
    }
    sending.await.unwrap();
}

#[tokio::test]
async fn refusals_are_final_even_when_reconnect_is_enabled() {
    for (name, state) in [
        ("denied", PairState::Denied),
        ("expired", PairState::Expired),
        ("busy", PairState::Busy),
        ("invalid", PairState::Invalid),
    ] {
        let (pc, listener) = Pc::start(name).await;
        let mut phone = Phone::accept(&listener).await;
        phone.challenge().await;
        phone.send_status(state).await;
        let error = pc.final_error().await;
        assert!(
            matches!(
                error,
                ClientError::Pairing(
                    PairingError::Denied
                        | PairingError::Expired
                        | PairingError::PromptBusy
                        | PairingError::Rejected
                )
            ),
            "{name}: {error:?}"
        );
    }
}

#[tokio::test]
async fn drop_after_the_response_does_not_retry_silently() {
    let (pc, listener) = Pc::start("drop").await;
    let mut phone = Phone::accept(&listener).await;
    phone.challenge().await;
    drop(phone);
    assert!(matches!(
        pc.final_error().await,
        ClientError::Pairing(PairingError::Interrupted(_))
    ));
}

#[tokio::test]
async fn session_data_before_approval_is_a_violation() {
    let (pc, listener) = Pc::start("early").await;
    let mut phone = Phone::accept(&listener).await;
    phone.challenge().await;
    phone.open_session().await;
    assert!(matches!(
        pc.final_error().await,
        ClientError::Pairing(PairingError::Violation(_))
    ));
}

#[tokio::test]
async fn busy_phone_is_retried_with_the_same_identity() {
    let (mut pc, listener) = Pc::start("retry").await;
    let mut phone = Phone::accept(&listener).await;
    phone.send_status(PairState::Busy).await;

    let mut phone = Phone::accept(&listener).await;
    let first = phone.challenge().await;
    phone.send_status(PairState::Approved).await;
    phone.open_session().await;
    // Closing earlier could reset the connection and lose the approval on Windows.
    pc.wait_for(|e| matches!(e, ClientEvent::VideoConfig { .. }).then_some(()))
        .await;
    drop(phone);

    // An approved session that drops reconnects on its own and keeps its key.
    let mut phone = Phone::accept(&listener).await;
    let second = phone.challenge().await;
    assert_eq!(first.public_key, second.public_key);
    assert_ne!(first.client_nonce, second.client_nonce);
}
