//! Wi-Fi pairing messages and helpers (`docs/PROTOCOL.md` §6).

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{FrameFlags, Packet, PacketType, ProtocolError};

/// Pairing handshake version carried in [`PairChallenge`].
pub const PAIRING_VERSION: u8 = 1;

/// Length of each side's random nonce in bytes.
pub const PAIR_NONCE_LEN: usize = 32;

/// Length of the SHA-256 commitment to the phone nonce.
pub const PAIR_COMMITMENT_LEN: usize = 32;

/// Length of an uncompressed SEC1 P-256 public key (`0x04 || X || Y`).
pub const PAIR_PUBLIC_KEY_LEN: usize = 65;

/// Maximum payload accepted from a peer that has not been approved yet.
pub const PAIR_MAX_PAYLOAD_LEN: u32 = 4096;

const COMMITMENT_DOMAIN: &[u8] = b"CCFT-PAIR-COMMIT-v1\0";
const SIGNATURE_DOMAIN: &[u8] = b"CCFT-PAIR-v1\0";
const CODE_DOMAIN: &[u8] = b"CCFT-PAIR-CODE-v1\0";

/// Commitment to a fresh phone nonce, sent by Android as the first packet of a
/// LAN session (`0x20`). The nonce itself stays secret until [`PairReveal`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairChallenge {
    pub pairing_version: u8,
    #[serde(with = "hex::serde")]
    pub commitment: [u8; PAIR_COMMITMENT_LEN],
}

/// Desktop identity and proof of key ownership (`0x21`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponse {
    pub client_name: String,
    #[serde(with = "hex::serde")]
    pub public_key: [u8; PAIR_PUBLIC_KEY_LEN],
    /// Fresh random nonce chosen by the desktop for this connection.
    #[serde(with = "hex::serde")]
    pub client_nonce: [u8; PAIR_NONCE_LEN],
    /// ASN.1 DER ECDSA P-256/SHA-256 signature over [`pairing_message`].
    #[serde(with = "hex::serde")]
    pub signature: Vec<u8>,
}

/// Opens the commitment once the desktop key is fixed (`0x22`). It also tells the
/// desktop that the phone is waiting for the user's approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairReveal {
    #[serde(with = "hex::serde")]
    pub nonce: [u8; PAIR_NONCE_LEN],
}

impl PairReveal {
    /// Returns true only if this nonce is the one committed to in the challenge.
    /// The desktop must disconnect without showing a code when this is false.
    #[must_use]
    pub fn opens(&self, commitment: &[u8; PAIR_COMMITMENT_LEN]) -> bool {
        pairing_commitment(&self.nonce) == *commitment
    }
}

/// Outcome of the pairing request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairState {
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

/// Pairing outcome reported by Android (`0x23`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairStatus {
    pub state: PairState,
}

/// Returns the commitment Android sends before revealing `nonce`.
#[must_use]
pub fn pairing_commitment(nonce: &[u8; PAIR_NONCE_LEN]) -> [u8; PAIR_COMMITMENT_LEN] {
    Sha256::new()
        .chain_update(COMMITMENT_DOMAIN)
        .chain_update(nonce)
        .finalize()
        .into()
}

/// Returns the exact bytes the desktop signs for a challenge.
#[must_use]
pub fn pairing_message(
    commitment: &[u8; PAIR_COMMITMENT_LEN],
    client_nonce: &[u8; PAIR_NONCE_LEN],
    public_key: &[u8; PAIR_PUBLIC_KEY_LEN],
) -> Vec<u8> {
    [SIGNATURE_DOMAIN, commitment, client_nonce, public_key].concat()
}

/// Returns the 4-digit code shown on both devices so the user can match them.
///
/// The desktop must check [`PairReveal::opens`] first; the code is only
/// meaningful for a nonce that was committed to before the key was sent.
#[must_use]
pub fn pairing_code(
    nonce: &[u8; PAIR_NONCE_LEN],
    client_nonce: &[u8; PAIR_NONCE_LEN],
    public_key: &[u8; PAIR_PUBLIC_KEY_LEN],
) -> String {
    let digest = Sha256::new()
        .chain_update(CODE_DOMAIN)
        .chain_update(nonce)
        .chain_update(client_nonce)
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

    /// Encodes a [`PairReveal`] into a `0x22` packet.
    pub fn pair_reveal(pts_us: u64, message: &PairReveal) -> Result<Self, ProtocolError> {
        Self::pairing_json(PacketType::PairReveal, pts_us, message)
    }

    /// Encodes a [`PairStatus`] into a `0x23` packet.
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
    const CLIENT_NONCE_HEX: &str =
        "202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f";
    const COMMITMENT_HEX: &str = "be52416a2112deaafbcd82e76efaabbc29c336f9c930fa0e3b594a75b06e3b1e";
    const PUBLIC_KEY_HEX: &str = "04475d39041aa0da681916b0774794be03694c302b0e9252bb850e86b284870aadf67dcdf12032de31cc265655574b71454be7d324e1ad104012a18a692ca14c69";
    const SIGNATURE_HEX: &str = "304402202a010537d05ceee3b3640786b164ff663e1a6a90e34090fb2f136226d435ab2a022013e43087c78427c160207695b8ec367d2e275cf8718f8a1cae009c5f874669b2";
    const CODE: &str = "6792";

    fn bytes<const N: usize>(hex: &str) -> [u8; N] {
        hex::decode(hex).unwrap().try_into().unwrap()
    }

    fn flip<const N: usize>(mut value: [u8; N]) -> [u8; N] {
        value[N - 1] ^= 1;
        value
    }

    #[test]
    fn signed_message_layout_matches_spec() {
        let message = pairing_message(
            &bytes(COMMITMENT_HEX),
            &bytes(CLIENT_NONCE_HEX),
            &bytes(PUBLIC_KEY_HEX),
        );
        assert_eq!(message.len(), 13 + 32 + 32 + 65);
        assert_eq!(&message[..13], b"CCFT-PAIR-v1\0");
        assert_eq!(message[13..45], bytes::<32>(COMMITMENT_HEX));
        assert_eq!(message[45..77], bytes::<32>(CLIENT_NONCE_HEX));
        assert_eq!(message[77..], bytes::<65>(PUBLIC_KEY_HEX));
    }

    #[test]
    fn reveal_opens_only_its_own_commitment() {
        let commitment = bytes(COMMITMENT_HEX);
        let nonce = bytes(NONCE_HEX);
        assert_eq!(pairing_commitment(&nonce), commitment);
        assert!(PairReveal { nonce }.opens(&commitment));
        assert!(!PairReveal { nonce: flip(nonce) }.opens(&commitment));
        assert!(!PairReveal { nonce }.opens(&flip(commitment)));
    }

    #[test]
    fn code_matches_shared_vector_and_depends_on_every_input() {
        let nonce = bytes(NONCE_HEX);
        let client_nonce = bytes(CLIENT_NONCE_HEX);
        let key = bytes(PUBLIC_KEY_HEX);
        assert_eq!(pairing_code(&nonce, &client_nonce, &key), CODE);
        assert_ne!(pairing_code(&flip(nonce), &client_nonce, &key), CODE);
        assert_ne!(pairing_code(&nonce, &flip(client_nonce), &key), CODE);
        assert_ne!(pairing_code(&nonce, &client_nonce, &flip(key)), CODE);
    }

    #[test]
    fn messages_match_spec_json() {
        let challenge = PairChallenge {
            pairing_version: PAIRING_VERSION,
            commitment: bytes(COMMITMENT_HEX),
        };
        let packet = Packet::pair_challenge(7, &challenge).unwrap();
        assert_eq!(packet.header.packet_type, PacketType::PairChallenge);
        assert_eq!(
            packet.payload,
            format!(r#"{{"pairing_version":1,"commitment":"{COMMITMENT_HEX}"}}"#)
        );
        assert_eq!(packet.decode_json::<PairChallenge>().unwrap(), challenge);

        let response = PairResponse {
            client_name: "fedora".to_owned(),
            public_key: bytes(PUBLIC_KEY_HEX),
            client_nonce: bytes(CLIENT_NONCE_HEX),
            signature: hex::decode(SIGNATURE_HEX).unwrap(),
        };
        let packet = Packet::pair_response(7, &response).unwrap();
        assert_eq!(packet.header.packet_type, PacketType::PairResponse);
        assert!(packet.header.payload_len <= PAIR_MAX_PAYLOAD_LEN);
        assert_eq!(
            packet.payload,
            format!(
                r#"{{"client_name":"fedora","public_key":"{PUBLIC_KEY_HEX}","client_nonce":"{CLIENT_NONCE_HEX}","signature":"{SIGNATURE_HEX}"}}"#
            )
        );
        assert_eq!(packet.decode_json::<PairResponse>().unwrap(), response);

        let reveal = PairReveal {
            nonce: bytes(NONCE_HEX),
        };
        let packet = Packet::pair_reveal(7, &reveal).unwrap();
        assert_eq!(packet.header.packet_type, PacketType::PairReveal);
        assert_eq!(packet.payload, format!(r#"{{"nonce":"{NONCE_HEX}"}}"#));
        assert_eq!(packet.decode_json::<PairReveal>().unwrap(), reveal);

        let status = PairStatus {
            state: PairState::Approved,
        };
        let packet = Packet::pair_status(7, &status).unwrap();
        assert_eq!(packet.header.packet_type, PacketType::PairStatus);
        assert_eq!(packet.payload, r#"{"state":"approved"}"#);
        assert_eq!(packet.decode_json::<PairStatus>().unwrap(), status);
    }

    #[test]
    fn wrong_field_lengths_are_rejected() {
        for bad in ["", "00", &NONCE_HEX[2..], "zz"] {
            let json = format!(r#"{{"pairing_version":1,"commitment":"{bad}"}}"#);
            assert!(serde_json::from_str::<PairChallenge>(&json).is_err());
            let json = format!(r#"{{"nonce":"{bad}"}}"#);
            assert!(serde_json::from_str::<PairReveal>(&json).is_err());
        }
        for (key, client_nonce) in [
            (&PUBLIC_KEY_HEX[2..], CLIENT_NONCE_HEX),
            (PUBLIC_KEY_HEX, &CLIENT_NONCE_HEX[2..]),
        ] {
            let json = format!(
                r#"{{"client_name":"x","public_key":"{key}","client_nonce":"{client_nonce}","signature":"00"}}"#
            );
            assert!(serde_json::from_str::<PairResponse>(&json).is_err());
        }
    }

    #[test]
    fn unrecognized_state_is_not_approval() {
        let status: PairStatus = serde_json::from_str(r#"{"state":"later"}"#).unwrap();
        assert_eq!(status.state, PairState::Unknown);
    }
}
