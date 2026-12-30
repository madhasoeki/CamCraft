//! Feeds arbitrary bytes, split at arbitrary points, to the CCFT packet decoder
//! and every JSON payload type a peer can send.
#![no_main]

use bytes::BytesMut;
use camcraft_protocol::{
    AudioConfigPayload, ControlAck, ControlCmd, ControlHello, Packet, PairChallenge, PairResponse,
    PairReveal, PairStatus, ProtocolError,
};
use libfuzzer_sys::fuzz_target;

fn decode_all(buffer: &mut BytesMut, out: &mut Vec<Packet>) -> Result<(), ProtocolError> {
    while let Some(packet) = Packet::decode(buffer)? {
        out.push(packet);
    }
    Ok(())
}

fuzz_target!(|input: &[u8]| {
    // The first byte picks the chunk size, the rest is the TCP stream.
    let Some((&split, data)) = input.split_first() else {
        return;
    };

    let mut whole = BytesMut::from(data);
    let mut packets = Vec::new();
    let result = decode_all(&mut whole, &mut packets);

    // TCP may split the stream anywhere; the decoded packets must not change.
    let mut buffer = BytesMut::new();
    let mut chunked = Vec::new();
    let mut chunked_result = Ok(());
    for chunk in data.chunks(usize::from(split) + 1) {
        buffer.extend_from_slice(chunk);
        chunked_result = decode_all(&mut buffer, &mut chunked);
        if chunked_result.is_err() {
            break;
        }
    }
    assert_eq!(packets, chunked);
    assert_eq!(result.is_ok(), chunked_result.is_ok());

    // Decoded packets re-encode to exactly the bytes that were consumed.
    let mut encoded = BytesMut::new();
    for packet in &packets {
        packet.encode(&mut encoded);
        let _ = packet.decode_json::<ControlHello>();
        let _ = packet.decode_json::<ControlCmd>();
        let _ = packet.decode_json::<ControlAck>();
        let _ = packet.decode_json::<AudioConfigPayload>();
        let _ = packet.decode_json::<PairChallenge>();
        let _ = packet.decode_json::<PairResponse>();
        let _ = packet.decode_json::<PairReveal>();
        let _ = packet.decode_json::<PairStatus>();
    }
    assert_eq!(encoded[..], data[..encoded.len()]);
});
