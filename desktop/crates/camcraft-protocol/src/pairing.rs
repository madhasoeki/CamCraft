//! Wi-Fi pairing messages and helpers (`docs/PROTOCOL.md` §6).

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{FrameFlags, Packet, PacketType, ProtocolError};

/// Pairing handshake version carried in [`PairChallenge`].
pub const PAIRING_VERSION: u8 = 1;

/// Length of the random challenge nonce in bytes.
pub const PAIR_NONCE_LEN: usize = 32;

/// Length of an uncompressed SEC1 P-256 public key (`0x04 || X || Y`).
pub const PAIR_PUBLIC_KEY_LEN: usize = 65;

/// Maximum payload accepted from a peer that has not been approved yet.
pub const PAIR_MAX_PAYLOAD_LEN: u32 = 4096;

const SIGNATURE_DOMAIN: &[u8] = b"CCFT-PAIR-v1\0";
const CODE_DOMAIN: &[u8] = b"CCFT-PAIR-CODE-v1\0";

/// Fresh challenge sent by Android as the first packet of a LAN session (`0x20`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairChallenge {
    pub pairing_version: u8,
    #[serde(with = "hex::serde")]
    pub nonce: [u8; PAIR_NONCE_LEN],
}

/// Desktop identity and proof of key ownership (`0x21`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponse {
    pub client_name: String,
    #[serde(with = "hex::serde")]
    pub public_key: [u8; PAIR_PUBLIC_KEY_LEN],
    /// ASN.1 DER ECDSA P-256/SHA-256 signature over [`pairing_message`].
    #[serde(with = "hex::serde")]
    pub signature: Vec<u8>,
}

/// Outcome of the pairing request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairState {
    /// Waiting for the user to approve this desktop on the phone.
    Pending,
    /// Approved; `CONTROL_HELLO` follows.
    Approved,
    /// The user declined the request.
    Denied,
    /// The user did not answer in time.
    Expired,
    /// Another session or pairing request is active.
    Busy,
    /// The response was malformed or its signature did not verify.
    Invalid,
    /// A state added by a newer sender; must never be treated as approval.
    #[serde(other)]
    Unknown,
}

/// Pairing progress reported by Android (`0x22`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairStatus {
    pub state: PairState,
}

/// Returns the exact bytes the desktop signs for a challenge.
#[must_use]
pub fn pairing_message(
    nonce: &[u8; PAIR_NONCE_LEN],
    public_key: &[u8; PAIR_PUBLIC_KEY_LEN],
) -> Vec<u8> {
    [SIGNATURE_DOMAIN, nonce, public_key].concat()
}

/// Returns the 4-digit code shown on both devices so the user can match them.
#[must_use]
pub fn pairing_code(
    nonce: &[u8; PAIR_NONCE_LEN],
    public_key: &[u8; PAIR_PUBLIC_KEY_LEN],
) -> String {
    let digest = Sha256::new()
        .chain_update(CODE_DOMAIN)
        .chain_update(nonce)
        .chain_update(public_key)
        .finalize();
    let value = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    format!("{:04}", value % 10_000)
}

impl Packet {
    /// Encodes a [`PairChallenge`] into a `0x20` packet.
    pub fn pair_challenge(pts_us: u64, message: &PairChallenge) -> Result<Self, ProtocolError> {
        Self::pairing_json(PacketType::PairChallenge, pts_us, message)
    }

    /// Encodes a [`PairResponse`] into a `0x21` packet.
    pub fn pair_response(pts_us: u64, message: &PairResponse) -> Result<Self, ProtocolError> {
        Self::pairing_json(PacketType::PairResponse, pts_us, message)
    }

    /// Encodes a [`PairStatus`] into a `0x22` packet.
    pub fn pair_status(pts_us: u64, message: &PairStatus) -> Result<Self, ProtocolError> {
        Self::pairing_json(PacketType::PairStatus, pts_us, message)
    }

    fn pairing_json<T: Serialize>(
        packet_type: PacketType,
        pts_us: u64,
        message: &T,
    ) -> Result<Self, ProtocolError> {
        let payload = Bytes::from(serde_json::to_vec(message)?);
        Ok(Self::from_parts(
            packet_type,
            FrameFlags::empty(),
            pts_us,
            payload,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shared with `PairingProtocolTest.kt`; key and signature generated with OpenSSL.
    const NONCE_HEX: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const PUBLIC_KEY_HEX: &str = "04f1ab5ac52b70e764b826117283721ffaa069ab943e6d06f488781535da97e1f36285c97358b90d797d8d6f22e012886cef956deee031fcd2a27b2f0b1a4bc056";
    const SIGNATURE_HEX: &str = "304402204e01de72422068942c66e58e90cadd5ff97a75aa2bbb53a1f0605782a264bcd702203044f20394e364d3cc1cbf52891c627fa3997af1df4d5bbe4d6a2495ac49de88";
    const CODE: &str = "8718";

    fn nonce() -> [u8; PAIR_NONCE_LEN] {
        hex::decode(NONCE_HEX).unwrap().try_into().unwrap()
    }

    fn public_key() -> [u8; PAIR_PUBLIC_KEY_LEN] {
        hex::decode(PUBLIC_KEY_HEX).unwrap().try_into().unwrap()
    }

    #[test]
    fn signed_message_layout_matches_spec() {
        let message = pairing_message(&nonce(), &public_key());
        assert_eq!(message.len(), 13 + 32 + 65);
        assert_eq!(&message[..13], b"CCFT-PAIR-v1\0");
        assert_eq!(message[13..45], nonce());
        assert_eq!(message[45..], public_key());
    }

    #[test]
    fn code_matches_shared_vector_and_depends_on_both_inputs() {
        assert_eq!(pairing_code(&nonce(), &public_key()), CODE);
        let mut other_nonce = nonce();
        other_nonce[0] ^= 1;
        assert_ne!(pairing_code(&other_nonce, &public_key()), CODE);
        let mut other_key = public_key();
        other_key[64] ^= 1;
        assert_ne!(pairing_code(&nonce(), &other_key), CODE);
    }

    #[test]
    fn messages_match_spec_json() {
        let challenge = PairChallenge {
            pairing_version: PAIRING_VERSION,
            nonce: nonce(),
        };
        let packet = Packet::pair_challenge(7, &challenge).unwrap();
        assert_eq!(packet.header.packet_type, PacketType::PairChallenge);
        assert_eq!(
            packet.payload,
            format!(r#"{{"pairing_version":1,"nonce":"{NONCE_HEX}"}}"#)
        );
        assert_eq!(packet.decode_json::<PairChallenge>().unwrap(), challenge);

        let response = PairResponse {
            client_name: "fedora".to_owned(),
            public_key: public_key(),
            signature: hex::decode(SIGNATURE_HEX).unwrap(),
        };
        let packet = Packet::pair_response(7, &response).unwrap();
        assert_eq!(packet.header.packet_type, PacketType::PairResponse);
        assert!(packet.header.payload_len <= PAIR_MAX_PAYLOAD_LEN);
        assert_eq!(
            packet.payload,
            format!(
                r#"{{"client_name":"fedora","public_key":"{PUBLIC_KEY_HEX}","signature":"{SIGNATURE_HEX}"}}"#
            )
        );
        assert_eq!(packet.decode_json::<PairResponse>().unwrap(), response);

        let status = PairStatus {
            state: PairState::Pending,
        };
        let packet = Packet::pair_status(7, &status).unwrap();
        assert_eq!(packet.header.packet_type, PacketType::PairStatus);
        assert_eq!(packet.payload, r#"{"state":"pending"}"#);
        assert_eq!(packet.decode_json::<PairStatus>().unwrap(), status);
    }

    #[test]
    fn wrong_field_lengths_are_rejected() {
        for nonce in ["", "00", &NONCE_HEX[2..], "zz"] {
            let json = format!(r#"{{"pairing_version":1,"nonce":"{nonce}"}}"#);
            assert!(serde_json::from_str::<PairChallenge>(&json).is_err());
        }
        let json = format!(
            r#"{{"client_name":"x","public_key":"{}","signature":"00"}}"#,
            &PUBLIC_KEY_HEX[2..]
        );
        assert!(serde_json::from_str::<PairResponse>(&json).is_err());
    }

    #[test]
    fn unrecognized_state_is_not_approval() {
        let status: PairStatus = serde_json::from_str(r#"{"state":"later"}"#).unwrap();
        assert_eq!(status.state, PairState::Unknown);
    }
}
